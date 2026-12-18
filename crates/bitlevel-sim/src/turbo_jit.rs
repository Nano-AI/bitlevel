//! Cranelift JIT backend for [`TurboSim`](crate::turbo::TurboSim).
//!
//! Compiles the optimized, levelized [`Op`](crate::turbo::Op) schedule, `Dff` commits,
//! `SramWrite`s, and the CPU `run_cpu` bus loop into native machine code.
//!
//! Safety model:
//! - Every slot index and SRAM index is validated at compile time before emitting any memory
//!   accesses, so slot loads/stores use fixed trusted offsets within `slots`.
//! - Dynamic table lookups (`Op::Mux`, `Op::Rom`) explicitly branch on `idx < len` before
//!   indexing immutable heap tables owned by [`JitProgram`].
//! - Division/remainder instructions explicitly branch around `divisor == 0` and signed
//!   `i64::MIN / -1` so native `udiv`/`sdiv` never trap.
//! - `slots` and `mems` pointers are passed as call arguments rather than baked into JIT code,
//!   preserving `TurboSim::clone()` and `Send` safety.

use crate::doom_machine::MemoryBus;
use crate::turbo::{BusSlots, DffCommit, FIRST_NET, ONE, Op, SINK, SramWrite, TurboSim, ZERO};
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types;
use cranelift_codegen::ir::{AbiParam, BlockArg, InstBuilder, MemFlagsData, Signature, Type, Value};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module};
use std::collections::HashSet;
use std::sync::Mutex;

type EvalFn = unsafe extern "C" fn(*mut u64, *mut *mut u64);
type CommitFn = unsafe extern "C" fn(*mut u64, *mut *mut u64);
type Read32Fn = unsafe extern "C" fn(*mut u8, u32) -> u32;
type EndCycleFn = unsafe extern "C" fn(*mut u8, u32, u32, u32, u32) -> u32;
type RunCpuFn =
    unsafe extern "C" fn(*mut u64, *mut *mut u64, *mut u8, u64, Read32Fn, EndCycleFn) -> u64;

/// Ensures partially compiled `JITModule` pages are freed if `compile()` returns `None` early.
struct ModuleGuard(Option<JITModule>);

impl Drop for ModuleGuard {
    fn drop(&mut self) {
        if let Some(module) = self.0.take() {
            // SAFETY: `compile()` failed before publishing any code pointers, so no calls
            // to this module's functions exist or can occur.
            unsafe { module.free_memory() };
        }
    }
}

/// Compiled native code and immutable lookup tables for a [`TurboSim`] instance.
///
/// Field order matters: `module` is dropped before `rom_tables`/`mux_tables` (via [`Drop`]) so
/// compiled code is freed before its read-only data tables are deallocated.
pub(crate) struct JitProgram {
    module: Mutex<Option<JITModule>>,
    eval_fn: EvalFn,
    commit_fn: CommitFn,
    run_cpu_fn: Option<RunCpuFn>,
    _rom_tables: Vec<Box<[u64]>>,
    _mux_tables: Vec<Box<[u32]>>,
}

// SAFETY: `eval_fn`, `commit_fn`, and `run_cpu_fn` are immutable code pointers into `JITModule`'s
// finalized memory, never mutated after construction; `JITModule` itself is `Send` and guarded
// by `Mutex` (only touched on `Drop`). Immutable `_rom_tables`/`_mux_tables` are read-only.
unsafe impl Send for JitProgram {}
unsafe impl Sync for JitProgram {}

impl Drop for JitProgram {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.module.lock()
            && let Some(module) = guard.take()
        {
            // SAFETY: `Arc<JitProgram>` is being dropped on its last reference, so no
            // `eval_fn`, `commit_fn`, or `run_cpu_fn` call is active or can occur afterwards.
            unsafe { module.free_memory() };
        }
    }
}

impl std::fmt::Debug for JitProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JitProgram")
            .field("has_run_cpu", &self.run_cpu_fn.is_some())
            .finish()
    }
}

impl JitProgram {
    /// Compile `sim` into native machine code, returning `None` if the host architecture is not
    /// supported by Cranelift or if any internal table/slot invariant cannot be satisfied.
    pub(crate) fn compile(sim: &TurboSim) -> Option<Self> {
        if !validate_bounds(sim) {
            return None;
        }
        // Probe host ISA before calling `JITBuilder::with_flags` (which panics on unsupported hosts).
        cranelift_native::builder().ok()?;

        let builder = JITBuilder::with_flags(
            &[("opt_level", "speed")],
            cranelift_module::default_libcall_names(),
        )
        .ok()?;
        let mut guard = ModuleGuard(Some(JITModule::new(builder)));
        let module = guard.0.as_mut()?;
        let target_cfg = module.target_config();
        let ptr_ty = target_cfg.pointer_type();
        let call_conv = target_cfg.default_call_conv;

        let mut rom_tables: Vec<Box<[u64]>> = Vec::new();
        let mut mux_tables: Vec<Box<[u32]>> = Vec::new();
        let mut op_rom_idx = vec![usize::MAX; sim.ops.len()];
        let mut op_mux_idx = vec![usize::MAX; sim.ops.len()];
        for (i, op) in sim.ops.iter().enumerate() {
            match op {
                Op::Rom { data, .. } => {
                    op_rom_idx[i] = rom_tables.len();
                    rom_tables.push(data.clone());
                }
                Op::Mux { table, .. } if table.len() > 4 => {
                    op_mux_idx[i] = mux_tables.len();
                    mux_tables.push(table.clone());
                }
                _ => {}
            }
        }
        let rom_ptrs: Vec<(*const u64, usize)> = rom_tables
            .iter()
            .map(|t| (t.as_ptr(), t.len()))
            .collect();
        let mux_ptrs: Vec<(*const u32, usize)> = mux_tables
            .iter()
            .map(|t| (t.as_ptr(), t.len()))
            .collect();
        let mem_lens: Vec<usize> = sim.mems.iter().map(Vec::len).collect();

        // Observable + stateful flush set for `eval()`.
        let eval_flush = collect_eval_flush_slots(sim);
        let cpu_flush = collect_cpu_flush_slots(sim);

        let mut ctx = module.make_context();
        let mut fb_ctx = FunctionBuilderContext::new();

        // 1. Compile `eval_fn(slots, mems)`
        let mut eval_sig = Signature::new(call_conv);
        eval_sig.params.push(AbiParam::new(ptr_ty));
        eval_sig.params.push(AbiParam::new(ptr_ty));
        let eval_id = module
            .declare_function("turbo_eval", Linkage::Local, &eval_sig)
            .ok()?;
        ctx.func.signature = eval_sig;
        {
            let mut bcx = FunctionBuilder::new(&mut ctx.func, &mut fb_ctx);
            let entry = bcx.create_block();
            bcx.append_block_params_for_function_params(entry);
            bcx.switch_to_block(entry);
            bcx.seal_block(entry);
            let slots_ptr = bcx.block_params(entry)[0];
            let mems_ptr = bcx.block_params(entry)[1];

            let mut emitter = Emitter {
                bcx: &mut bcx,
                ptr_ty,
                slots_ptr,
                mems_ptr,
                mem_lens: &mem_lens,
                rom_ptrs: &rom_ptrs,
                mux_ptrs: &mux_ptrs,
                ssa: vec![None; sim.slots.len()],
                dirty: vec![false; sim.slots.len()],
            };
            emitter.emit_ops(&sim.ops, &op_rom_idx, &op_mux_idx, None);
            emitter.flush_slots(&eval_flush);
            bcx.ins().return_(&[]);
            bcx.seal_all_blocks();
            bcx.finalize(target_cfg);
        }
        module.define_function(eval_id, &mut ctx).ok()?;
        module.clear_context(&mut ctx);

        // 2. Compile `commit_fn(slots, mems)`
        let mut commit_sig = Signature::new(call_conv);
        commit_sig.params.push(AbiParam::new(ptr_ty));
        commit_sig.params.push(AbiParam::new(ptr_ty));
        let commit_id = module
            .declare_function("turbo_commit", Linkage::Local, &commit_sig)
            .ok()?;
        ctx.func.signature = commit_sig;
        {
            let mut bcx = FunctionBuilder::new(&mut ctx.func, &mut fb_ctx);
            let entry = bcx.create_block();
            bcx.append_block_params_for_function_params(entry);
            bcx.switch_to_block(entry);
            bcx.seal_block(entry);
            let slots_ptr = bcx.block_params(entry)[0];
            let mems_ptr = bcx.block_params(entry)[1];

            let mut emitter = Emitter {
                bcx: &mut bcx,
                ptr_ty,
                slots_ptr,
                mems_ptr,
                mem_lens: &mem_lens,
                rom_ptrs: &rom_ptrs,
                mux_ptrs: &mux_ptrs,
                ssa: vec![None; sim.slots.len()],
                dirty: vec![false; sim.slots.len()],
            };
            emitter.emit_commit(&sim.sram_writes, &sim.dffs);
            bcx.ins().return_(&[]);
            bcx.seal_all_blocks();
            bcx.finalize(target_cfg);
        }
        module.define_function(commit_id, &mut ctx).ok()?;
        module.clear_context(&mut ctx);

        // 3. Compile `run_cpu_fn(...)` if CPU bus is attached.
        let run_cpu_id = if let Some(bus_slots) = sim.bus {
            let mut sig = Signature::new(call_conv);
            sig.params.push(AbiParam::new(ptr_ty)); // slots
            sig.params.push(AbiParam::new(ptr_ty)); // mems
            sig.params.push(AbiParam::new(ptr_ty)); // bus_ctx
            sig.params.push(AbiParam::new(types::I64)); // max_cycles
            sig.params.push(AbiParam::new(ptr_ty)); // read32_fn
            sig.params.push(AbiParam::new(ptr_ty)); // end_cycle_fn
            sig.returns.push(AbiParam::new(types::I64)); // cycles run
            let id = module
                .declare_function("turbo_run_cpu", Linkage::Local, &sig)
                .ok()?;
            ctx.func.signature = sig;
            {
                let mut bcx = FunctionBuilder::new(&mut ctx.func, &mut fb_ctx);
                emit_run_cpu(
                    &mut bcx,
                    ptr_ty,
                    call_conv,
                    sim,
                    bus_slots,
                    &mem_lens,
                    &rom_ptrs,
                    &mux_ptrs,
                    &op_rom_idx,
                    &op_mux_idx,
                    &cpu_flush,
                );
                bcx.seal_all_blocks();
                bcx.finalize(target_cfg);
            }
            module.define_function(id, &mut ctx).ok()?;
            module.clear_context(&mut ctx);
            Some(id)
        } else {
            None
        };

        module.finalize_definitions().ok()?;
        let module = guard.0.take()?;

        // SAFETY: Signatures match the exact `extern "C"` types defined at the top of this module,
        // and `module.finalize_definitions()` has finalized and relocated all code sections.
        let (eval_fn, commit_fn, run_cpu_fn) = unsafe {
            let eval_ptr = module.get_finalized_function(eval_id);
            let commit_ptr = module.get_finalized_function(commit_id);
            let run_cpu_ptr = run_cpu_id.map(|id| {
                std::mem::transmute::<*const u8, RunCpuFn>(module.get_finalized_function(id))
            });
            (
                std::mem::transmute::<*const u8, EvalFn>(eval_ptr),
                std::mem::transmute::<*const u8, CommitFn>(commit_ptr),
                run_cpu_ptr,
            )
        };

        Some(Self {
            module: Mutex::new(Some(module)),
            eval_fn,
            commit_fn,
            run_cpu_fn,
            _rom_tables: rom_tables,
            _mux_tables: mux_tables,
        })
    }

    pub(crate) fn eval(&self, slots: &mut [u64], mem_ptrs: &mut [*mut u64]) {
        // SAFETY: `slots` and `mem_ptrs` match the lengths validated during `compile()`.
        unsafe { (self.eval_fn)(slots.as_mut_ptr(), mem_ptrs.as_mut_ptr()) };
    }

    pub(crate) fn commit(&self, slots: &mut [u64], mem_ptrs: &mut [*mut u64]) {
        // SAFETY: `slots` and `mem_ptrs` match the lengths validated during `compile()`.
        unsafe { (self.commit_fn)(slots.as_mut_ptr(), mem_ptrs.as_mut_ptr()) };
    }

    pub(crate) fn run_cpu<B: MemoryBus>(
        &self,
        slots: &mut [u64],
        mem_ptrs: &mut [*mut u64],
        bus: &mut B,
        cycles: u64,
    ) -> u64 {
        let Some(run_fn) = self.run_cpu_fn else {
            return 0;
        };
        let bus_ptr = std::ptr::from_mut(bus).cast::<u8>();
        // SAFETY: `slots` and `mem_ptrs` match validated compile-time sizes, `bus_ptr` points to
        // an exclusive `&mut B` valid for the duration of this call, and the `extern "C"`
        // trampolines match `Read32Fn` / `EndCycleFn`.
        unsafe {
            run_fn(
                slots.as_mut_ptr(),
                mem_ptrs.as_mut_ptr(),
                bus_ptr,
                cycles,
                bus_read32::<B>,
                bus_end_cycle::<B>,
            )
        }
    }
}

unsafe extern "C" fn bus_read32<B: MemoryBus>(bus: *mut u8, addr: u32) -> u32 {
    // SAFETY: `bus` is a valid `&mut B` passed from `JitProgram::run_cpu`.
    let bus = unsafe { &mut *bus.cast::<B>() };
    bus.read32(addr & !3)
}

unsafe extern "C" fn bus_end_cycle<B: MemoryBus>(
    bus: *mut u8,
    we: u32,
    addr: u32,
    wdata: u32,
    wmask: u32,
) -> u32 {
    // SAFETY: `bus` is a valid `&mut B` passed from `JitProgram::run_cpu`.
    let bus = unsafe { &mut *bus.cast::<B>() };
    if we & 1 == 1 {
        bus.write32(addr & !3, wdata, wmask as u8);
    }
    bus.tick();
    u32::from(bus.halted().is_some())
}

fn validate_bounds(sim: &TurboSim) -> bool {
    let n_slots = sim.slots.len();
    if n_slots.saturating_mul(8) > i32::MAX as usize
        || sim.mems.len().saturating_mul(8) > i32::MAX as usize
    {
        return false;
    }
    let mut ok = true;
    // Check op slots + ROM/SRAM/Slice/Mux invariants without cloning heap tables.
    for op in &sim.ops {
        op.visit_slots_ref(&mut |s, _| ok &= (s as usize) < n_slots);
        match op {
            Op::DivRem { w, .. } | Op::Shl { w, .. } | Op::Shr { w, .. } | Op::Sar { w, .. }
            | Op::Lt { w, .. } | Op::Add { w, .. } => ok &= (1..=64).contains(w),
            Op::Slice { lo, .. } => ok &= *lo < 64,
            Op::SramRead { mem, .. } => {
                ok &= sim.mems.get(*mem as usize).is_some_and(|m| !m.is_empty());
            }
            _ => {}
        }
    }
    for d in &sim.dffs {
        ok &= [d.d, d.en, d.rst, d.rst_n, d.q]
            .into_iter()
            .all(|s| (s as usize) < n_slots);
    }
    for w in &sim.sram_writes {
        ok &= [w.we, w.addr, w.din]
            .into_iter()
            .all(|s| (s as usize) < n_slots);
        ok &= sim.mems.get(w.mem as usize).is_some_and(|m| !m.is_empty());
    }
    if let Some(p) = sim.bus {
        ok &= [
            p.imem_data,
            p.dmem_rdata,
            p.imem_addr,
            p.dmem_addr,
            p.dmem_wdata,
            p.dmem_wmask,
            p.dmem_we,
        ]
        .into_iter()
        .all(|s| (s as usize) < n_slots);
    }
    ok &= sim.names.values().all(|&s| (s as usize) < n_slots);
    ok
}

fn collect_eval_flush_slots(sim: &TurboSim) -> Vec<u32> {
    let mut seen = HashSet::new();
    let mut add = |s: u32, out: &mut Vec<u32>| {
        if s >= FIRST_NET && seen.insert(s) {
            out.push(s);
        }
    };
    let mut out = Vec::new();
    for &s in sim.names.values() {
        add(s, &mut out);
    }
    for d in &sim.dffs {
        for s in [d.d, d.en, d.rst, d.rst_n] {
            add(s, &mut out);
        }
    }
    for w in &sim.sram_writes {
        for s in [w.we, w.addr, w.din] {
            add(s, &mut out);
        }
    }
    for op in &sim.ops {
        if let Op::AsyncReset { q, .. } = *op {
            add(q, &mut out);
        }
    }
    if let Some(p) = sim.bus {
        for s in [
            p.imem_addr,
            p.dmem_addr,
            p.dmem_wdata,
            p.dmem_wmask,
            p.dmem_we,
        ] {
            add(s, &mut out);
        }
    }
    out
}

fn collect_cpu_flush_slots(sim: &TurboSim) -> Vec<u32> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for &s in sim.names.values() {
        if s >= FIRST_NET && seen.insert(s) {
            out.push(s);
        }
    }
    if let Some(p) = sim.bus {
        for s in [
            p.imem_addr,
            p.dmem_addr,
            p.dmem_wdata,
            p.dmem_wmask,
            p.dmem_we,
        ] {
            if s >= FIRST_NET && seen.insert(s) {
                out.push(s);
            }
        }
    }
    out
}

#[expect(clippy::too_many_arguments, reason = "internal Cranelift IR builder")]
fn emit_run_cpu(
    bcx: &mut FunctionBuilder<'_>,
    ptr_ty: Type,
    call_conv: cranelift_codegen::isa::CallConv,
    sim: &TurboSim,
    bus_slots: BusSlots,
    mem_lens: &[usize],
    rom_ptrs: &[(*const u64, usize)],
    mux_ptrs: &[(*const u32, usize)],
    op_rom_idx: &[usize],
    op_mux_idx: &[usize],
    cpu_flush: &[u32],
) {
    let entry = bcx.create_block();
    let loop_hdr = bcx.create_block();
    let loop_body = bcx.create_block();
    let flush_blk = bcx.create_block();
    let commit_blk = bcx.create_block();
    let exit_blk = bcx.create_block();

    bcx.append_block_params_for_function_params(entry);
    bcx.switch_to_block(entry);
    bcx.seal_block(entry);
    let params = bcx.block_params(entry);
    let slots_ptr = params[0];
    let mems_ptr = params[1];
    let bus_ctx = params[2];
    let max_cycles = params[3];
    let read32_fn = params[4];
    let end_cycle_fn = params[5];

    let mut read_sig = Signature::new(call_conv);
    read_sig.params.push(AbiParam::new(ptr_ty));
    read_sig.params.push(AbiParam::new(types::I32));
    read_sig.returns.push(AbiParam::new(types::I32));
    let read_sig_ref = bcx.func.import_signature(read_sig);

    let mut end_sig = Signature::new(call_conv);
    end_sig.params.push(AbiParam::new(ptr_ty));
    end_sig.params.push(AbiParam::new(types::I32));
    end_sig.params.push(AbiParam::new(types::I32));
    end_sig.params.push(AbiParam::new(types::I32));
    end_sig.params.push(AbiParam::new(types::I32));
    end_sig.returns.push(AbiParam::new(types::I32));
    let end_sig_ref = bcx.func.import_signature(end_sig);

    let n_var: Variable = bcx.declare_var(types::I64);
    let zero_i64 = bcx.ins().iconst(types::I64, 0);
    bcx.def_var(n_var, zero_i64);
    bcx.ins().jump(loop_hdr, &[]);

    bcx.switch_to_block(loop_hdr);
    let n_cur = bcx.use_var(n_var);
    let has_more = bcx.ins().icmp(IntCC::UnsignedLessThan, n_cur, max_cycles);
    bcx.ins().brif(has_more, loop_body, &[], exit_blk, &[]);

    bcx.switch_to_block(loop_body);
    let mut emitter = Emitter {
        bcx,
        ptr_ty,
        slots_ptr,
        mems_ptr,
        mem_lens,
        rom_ptrs,
        mux_ptrs,
        ssa: vec![None; sim.slots.len()],
        dirty: vec![false; sim.slots.len()],
    };
    emitter.emit_ops(&sim.ops, op_rom_idx, op_mux_idx, Some((bus_ctx, read32_fn, read_sig_ref)));

    let we64 = emitter.get(bus_slots.dmem_we);
    let we32 = emitter.bcx.ins().ireduce(types::I32, we64);
    let addr64 = emitter.get(bus_slots.dmem_addr);
    let addr32 = emitter.bcx.ins().ireduce(types::I32, addr64);
    let wdata64 = emitter.get(bus_slots.dmem_wdata);
    let wdata32 = emitter.bcx.ins().ireduce(types::I32, wdata64);
    let wmask64 = emitter.get(bus_slots.dmem_wmask);
    let wmask32 = emitter.bcx.ins().ireduce(types::I32, wmask64);
    let call = emitter.bcx.ins().call_indirect(
        end_sig_ref,
        end_cycle_fn,
        &[bus_ctx, we32, addr32, wdata32, wmask32],
    );
    let halted = emitter.bcx.inst_results(call)[0];
    let halted_bool = emitter.bcx.ins().icmp_imm_u(IntCC::NotEqual, halted, 0);
    let n_next = emitter.bcx.ins().iadd_imm_u(n_cur, 1);
    emitter.bcx.def_var(n_var, n_next);
    let at_budget = emitter.bcx.ins().icmp(IntCC::Equal, n_next, max_cycles);
    let is_last = emitter.bcx.ins().bor(halted_bool, at_budget);

    // Save SSA snapshot before branching to `flush_blk` / `commit_blk`: `loop_body` dominates both.
    let saved_ssa = emitter.ssa.clone();
    let saved_dirty = emitter.dirty.clone();
    emitter
        .bcx
        .ins()
        .brif(is_last, flush_blk, &[], commit_blk, &[]);

    emitter.bcx.switch_to_block(flush_blk);
    emitter.flush_slots(cpu_flush);
    emitter.bcx.ins().jump(commit_blk, &[]);

    emitter.bcx.switch_to_block(commit_blk);
    emitter.ssa = saved_ssa;
    emitter.dirty = saved_dirty;
    emitter.emit_commit(&sim.sram_writes, &sim.dffs);
    emitter
        .bcx
        .ins()
        .brif(is_last, exit_blk, &[], loop_hdr, &[]);

    emitter.bcx.switch_to_block(exit_blk);
    let done_n = emitter.bcx.use_var(n_var);
    emitter.bcx.ins().return_(&[done_n]);
}

struct Emitter<'a, 'b> {
    bcx: &'a mut FunctionBuilder<'b>,
    ptr_ty: Type,
    slots_ptr: Value,
    mems_ptr: Value,
    mem_lens: &'a [usize],
    rom_ptrs: &'a [(*const u64, usize)],
    mux_ptrs: &'a [(*const u32, usize)],
    ssa: Vec<Option<Value>>,
    dirty: Vec<bool>,
}

impl Emitter<'_, '_> {
    fn get(&mut self, slot: u32) -> Value {
        if slot == ZERO || slot == SINK {
            return self.bcx.ins().iconst(types::I64, 0);
        }
        if slot == ONE {
            return self.bcx.ins().iconst(types::I64, 1);
        }
        if let Some(v) = self.ssa[slot as usize] {
            return v;
        }
        let off = (slot as i32) * 8;
        let v = self
            .bcx
            .ins()
            .load(types::I64, MemFlagsData::trusted(), self.slots_ptr, off);
        self.ssa[slot as usize] = Some(v);
        v
    }

    fn set(&mut self, slot: u32, val: Value) {
        if slot < FIRST_NET {
            return;
        }
        self.ssa[slot as usize] = Some(val);
        self.dirty[slot as usize] = true;
    }

    fn store_slot(&mut self, slot: u32, val: Value) {
        if slot < FIRST_NET {
            return;
        }
        let off = (slot as i32) * 8;
        self.bcx
            .ins()
            .store(MemFlagsData::trusted(), val, self.slots_ptr, off);
        self.dirty[slot as usize] = false;
    }

    fn flush_slots(&mut self, slots: &[u32]) {
        for &s in slots {
            if let Some(val) = self.ssa[s as usize]
                && self.dirty[s as usize]
            {
                self.store_slot(s, val);
            }
        }
    }

    fn mask_val(&mut self, v: Value, om: u64) -> Value {
        if om == u64::MAX {
            v
        } else {
            let m = self.bcx.ins().iconst(types::I64, om as i64);
            self.bcx.ins().band(v, m)
        }
    }

    fn sign_extend(&mut self, v: Value, w: u32) -> Value {
        if w >= 64 {
            v
        } else {
            let sh = (64 - w) as i64;
            let s = self.bcx.ins().ishl_imm_u(v, sh);
            self.bcx.ins().sshr_imm_u(s, sh)
        }
    }

    fn sram_index(&mut self, addr: Value, len: usize) -> Value {
        let len_u64 = len as u64;
        let idx = if len_u64.is_power_of_two() {
            let m = self.bcx.ins().iconst(types::I64, (len_u64 - 1) as i64);
            self.bcx.ins().band(addr, m)
        } else {
            let d = self.bcx.ins().iconst(types::I64, len_u64 as i64);
            self.bcx.ins().urem(addr, d)
        };
        if self.ptr_ty == types::I32 {
            self.bcx.ins().ireduce(types::I32, idx)
        } else {
            idx
        }
    }

    fn load_mem_ptr(&mut self, mem: u32) -> Value {
        let ptr_bytes = if self.ptr_ty == types::I32 { 4 } else { 8 };
        let off = (mem as i32) * ptr_bytes;
        self.bcx
            .ins()
            .load(self.ptr_ty, MemFlagsData::trusted(), self.mems_ptr, off)
    }

    fn emit_ops(
        &mut self,
        ops: &[Op],
        op_rom_idx: &[usize],
        op_mux_idx: &[usize],
        bus: Option<(Value, Value, cranelift_codegen::ir::SigRef)>,
    ) {
        for (idx, op) in ops.iter().enumerate() {
            match op {
                Op::Buf { a, out, om } => {
                    let av = self.get(*a);
                    let res = self.mask_val(av, *om);
                    self.set(*out, res);
                }
                Op::Not { a, out, om } => {
                    let av = self.get(*a);
                    let nv = self.bcx.ins().bnot(av);
                    let res = self.mask_val(nv, *om);
                    self.set(*out, res);
                }
                Op::And { a, b, out, om } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let v = self.bcx.ins().band(av, bv);
                    let res = self.mask_val(v, *om);
                    self.set(*out, res);
                }
                Op::Or { a, b, out, om } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let v = self.bcx.ins().bor(av, bv);
                    let res = self.mask_val(v, *om);
                    self.set(*out, res);
                }
                Op::Xor { a, b, out, om } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let v = self.bcx.ins().bxor(av, bv);
                    let res = self.mask_val(v, *om);
                    self.set(*out, res);
                }
                Op::Nand { a, b, out, om } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let t = self.bcx.ins().band(av, bv);
                    let v = self.bcx.ins().bnot(t);
                    let res = self.mask_val(v, *om);
                    self.set(*out, res);
                }
                Op::Nor { a, b, out, om } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let t = self.bcx.ins().bor(av, bv);
                    let v = self.bcx.ins().bnot(t);
                    let res = self.mask_val(v, *om);
                    self.set(*out, res);
                }
                Op::Xnor { a, b, out, om } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let t = self.bcx.ins().bxor(av, bv);
                    let v = self.bcx.ins().bnot(t);
                    let res = self.mask_val(v, *om);
                    self.set(*out, res);
                }
                Op::TriBuf { a, en, out, om, off } => {
                    let av = self.get(*a);
                    let av = self.mask_val(av, *om);
                    let env = self.get(*en);
                    let en1 = self.bcx.ins().band_imm_u(env, 1);
                    let cond = self.bcx.ins().icmp_imm_u(IntCC::NotEqual, en1, 0);
                    let offv = self.bcx.ins().iconst(types::I64, *off as i64);
                    let res = self.bcx.ins().select(cond, av, offv);
                    self.set(*out, res);
                }
                Op::Mux2 { sel, a, b, out, om } => {
                    let selv = self.get(*sel);
                    let sel1 = self.bcx.ins().band_imm_u(selv, 1);
                    let cond = self.bcx.ins().icmp_imm_u(IntCC::NotEqual, sel1, 0);
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let picked = self.bcx.ins().select(cond, bv, av);
                    let res = self.mask_val(picked, *om);
                    self.set(*out, res);
                }
                Op::Mux { sel, table, out, om } => {
                    let selv = self.get(*sel);
                    if table.len() <= 4 {
                        let mut acc = self.bcx.ins().iconst(types::I64, 0);
                        for (i, &slot) in table.iter().enumerate() {
                            let tv = self.get(slot);
                            let tv = self.mask_val(tv, *om);
                            let eq = self.bcx.ins().icmp_imm_u(IntCC::Equal, selv, i as i64);
                            acc = self.bcx.ins().select(eq, tv, acc);
                        }
                        self.set(*out, acc);
                    } else {
                        for &t in table.iter() {
                            if let Some(val) = self.ssa[t as usize]
                                && self.dirty[t as usize]
                            {
                                self.store_slot(t, val);
                            }
                        }
                        let (tbl_ptr, tbl_len) = self.mux_ptrs[op_mux_idx[idx]];
                        let in_blk = self.bcx.create_block();
                        let oob_blk = self.bcx.create_block();
                        let merge_blk = self.bcx.create_block();
                        self.bcx.append_block_param(merge_blk, types::I64);
                        let in_bounds =
                            self.bcx
                                .ins()
                                .icmp_imm_u(IntCC::UnsignedLessThan, selv, tbl_len as i64);
                        self.bcx.ins().brif(in_bounds, in_blk, &[], oob_blk, &[]);

                        self.bcx.switch_to_block(in_blk);
                        let ptr_val = self.bcx.ins().iconst(self.ptr_ty, tbl_ptr as usize as i64);
                        let sel_ptr = if self.ptr_ty == types::I32 {
                            self.bcx.ins().ireduce(types::I32, selv)
                        } else {
                            selv
                        };
                        let byte_off = self.bcx.ins().ishl_imm_u(sel_ptr, 2);
                        let entry_addr = self.bcx.ins().iadd(ptr_val, byte_off);
                        let slot_idx =
                            self.bcx
                                .ins()
                                .load(types::I32, MemFlagsData::trusted(), entry_addr, 0);
                        let slot_ext = if self.ptr_ty == types::I32 {
                            slot_idx
                        } else {
                            self.bcx.ins().uextend(types::I64, slot_idx)
                        };
                        let slot_off = self.bcx.ins().ishl_imm_u(slot_ext, 3);
                        let slot_addr = self.bcx.ins().iadd(self.slots_ptr, slot_off);
                        let raw =
                            self.bcx
                                .ins()
                                .load(types::I64, MemFlagsData::trusted(), slot_addr, 0);
                        let masked = self.mask_val(raw, *om);
                        self.bcx.ins().jump(merge_blk, &[BlockArg::Value(masked)]);

                        self.bcx.switch_to_block(oob_blk);
                        let z = self.bcx.ins().iconst(types::I64, 0);
                        self.bcx.ins().jump(merge_blk, &[BlockArg::Value(z)]);

                        self.bcx.switch_to_block(merge_blk);
                        let res = self.bcx.block_params(merge_blk)[0];
                        self.set(*out, res);
                    }
                }
                Op::Add2 { a, b, out, om } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let v = self.bcx.ins().iadd(av, bv);
                    let res = self.mask_val(v, *om);
                    self.set(*out, res);
                }
                Op::Add {
                    a,
                    b,
                    cin,
                    w,
                    out,
                    om,
                    cout,
                } => {
                    let (av, bv, cv) = (self.get(*a), self.get(*b), self.get(*cin));
                    let c1 = self.bcx.ins().band_imm_u(cv, 1);
                    let (sum, carry) = if *w == 64 {
                        let a128 = self.bcx.ins().uextend(types::I128, av);
                        let b128 = self.bcx.ins().uextend(types::I128, bv);
                        let c128 = self.bcx.ins().uextend(types::I128, c1);
                        let ab = self.bcx.ins().iadd(a128, b128);
                        let s128 = self.bcx.ins().iadd(ab, c128);
                        let sum64 = self.bcx.ins().ireduce(types::I64, s128);
                        let hi = self.bcx.ins().ushr_imm_u(s128, 64);
                        let co64 = self.bcx.ins().ireduce(types::I64, hi);
                        let co = self.bcx.ins().band_imm_u(co64, 1);
                        (sum64, co)
                    } else {
                        let wm = (1u64 << *w) - 1;
                        let am = self.mask_val(av, wm);
                        let bm = self.mask_val(bv, wm);
                        let ab = self.bcx.ins().iadd(am, bm);
                        let sum = self.bcx.ins().iadd(ab, c1);
                        let sh = self.bcx.ins().ushr_imm_u(sum, *w as i64);
                        let co = self.bcx.ins().band_imm_u(sh, 1);
                        (sum, co)
                    };
                    let res = self.mask_val(sum, *om);
                    self.set(*out, res);
                    self.set(*cout, carry);
                }
                Op::Sub { a, b, out, om } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let v = self.bcx.ins().isub(av, bv);
                    let res = self.mask_val(v, *om);
                    self.set(*out, res);
                }
                Op::Mul { a, b, out, om } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let v = self.bcx.ins().imul(av, bv);
                    let res = self.mask_val(v, *om);
                    self.set(*out, res);
                }
                Op::DivRem {
                    a,
                    b,
                    w,
                    signed,
                    div,
                    out,
                    om,
                } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let wm = if *w >= 64 {
                        u64::MAX
                    } else {
                        (1u64 << *w) - 1
                    };
                    let (x, y) = if *signed {
                        (self.sign_extend(av, *w), self.sign_extend(bv, *w))
                    } else {
                        (self.mask_val(av, wm), self.mask_val(bv, wm))
                    };

                    let zero_blk = self.bcx.create_block();
                    let nz_blk = self.bcx.create_block();
                    let done_blk = self.bcx.create_block();
                    self.bcx.append_block_param(done_blk, types::I64);
                    let is_zero = self.bcx.ins().icmp_imm_u(IntCC::Equal, y, 0);
                    self.bcx.ins().brif(is_zero, zero_blk, &[], nz_blk, &[]);

                    self.bcx.switch_to_block(zero_blk);
                    let zres = if *div {
                        let val = if *signed { u64::MAX } else { wm };
                        self.bcx.ins().iconst(types::I64, val as i64)
                    } else {
                        x
                    };
                    self.bcx.ins().jump(done_blk, &[BlockArg::Value(zres)]);

                    self.bcx.switch_to_block(nz_blk);
                    if *signed && *w == 64 {
                        let ovf_blk = self.bcx.create_block();
                        let safe_blk = self.bcx.create_block();
                        let is_min = self.bcx.ins().icmp_imm_s(IntCC::Equal, x, i64::MIN);
                        let is_neg1 = self.bcx.ins().icmp_imm_s(IntCC::Equal, y, -1);
                        let is_ovf = self.bcx.ins().band(is_min, is_neg1);
                        self.bcx.ins().brif(is_ovf, ovf_blk, &[], safe_blk, &[]);

                        self.bcx.switch_to_block(ovf_blk);
                        let ores = if *div {
                            self.bcx.ins().iconst(types::I64, i64::MIN)
                        } else {
                            self.bcx.ins().iconst(types::I64, 0)
                        };
                        self.bcx.ins().jump(done_blk, &[BlockArg::Value(ores)]);

                        self.bcx.switch_to_block(safe_blk);
                        let q = if *div {
                            self.bcx.ins().sdiv(x, y)
                        } else {
                            self.bcx.ins().srem(x, y)
                        };
                        self.bcx.ins().jump(done_blk, &[BlockArg::Value(q)]);
                    } else {
                        let q = match (*signed, *div) {
                            (true, true) => self.bcx.ins().sdiv(x, y),
                            (true, false) => self.bcx.ins().srem(x, y),
                            (false, true) => self.bcx.ins().udiv(x, y),
                            (false, false) => self.bcx.ins().urem(x, y),
                        };
                        self.bcx.ins().jump(done_blk, &[BlockArg::Value(q)]);
                    }

                    self.bcx.switch_to_block(done_blk);
                    let raw = self.bcx.block_params(done_blk)[0];
                    let res = self.mask_val(raw, *om);
                    self.set(*out, res);
                }
                Op::Shl { a, b, w, out, om } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let in_range = self
                        .bcx
                        .ins()
                        .icmp_imm_u(IntCC::UnsignedLessThan, bv, *w as i64);
                    let shifted = self.bcx.ins().ishl(av, bv);
                    let masked = self.mask_val(shifted, *om);
                    let z = self.bcx.ins().iconst(types::I64, 0);
                    let res = self.bcx.ins().select(in_range, masked, z);
                    self.set(*out, res);
                }
                Op::Shr {
                    a,
                    b,
                    w,
                    m,
                    out,
                    om,
                } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let am = self.mask_val(av, *m);
                    let in_range = self
                        .bcx
                        .ins()
                        .icmp_imm_u(IntCC::UnsignedLessThan, bv, *w as i64);
                    let shifted = self.bcx.ins().ushr(am, bv);
                    let masked = self.mask_val(shifted, *om);
                    let z = self.bcx.ins().iconst(types::I64, 0);
                    let res = self.bcx.ins().select(in_range, masked, z);
                    self.set(*out, res);
                }
                Op::Sar { a, b, w, out, om } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let sx_a = self.sign_extend(av, *w);
                    let cap = self.bcx.ins().iconst(types::I64, 63);
                    let sh = self.bcx.ins().umin(bv, cap);
                    let shifted = self.bcx.ins().sshr(sx_a, sh);
                    let res = self.mask_val(shifted, *om);
                    self.set(*out, res);
                }
                Op::Eq { a, b, m, out } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let am = self.mask_val(av, *m);
                    let bm = self.mask_val(bv, *m);
                    let cmp = self.bcx.ins().icmp(IntCC::Equal, am, bm);
                    let res = self.bcx.ins().uextend(types::I64, cmp);
                    self.set(*out, res);
                }
                Op::Lt { a, b, w, out } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let sx_a = self.sign_extend(av, *w);
                    let sx_b = self.sign_extend(bv, *w);
                    let cmp = self.bcx.ins().icmp(IntCC::SignedLessThan, sx_a, sx_b);
                    let res = self.bcx.ins().uextend(types::I64, cmp);
                    self.set(*out, res);
                }
                Op::Ltu { a, b, m, out } => {
                    let (av, bv) = (self.get(*a), self.get(*b));
                    let am = self.mask_val(av, *m);
                    let bm = self.mask_val(bv, *m);
                    let cmp = self.bcx.ins().icmp(IntCC::UnsignedLessThan, am, bm);
                    let res = self.bcx.ins().uextend(types::I64, cmp);
                    self.set(*out, res);
                }
                Op::Slice { a, lo, out, om } => {
                    let av = self.get(*a);
                    let shifted = if *lo == 0 {
                        av
                    } else {
                        self.bcx.ins().ushr_imm_u(av, *lo as i64)
                    };
                    let res = self.mask_val(shifted, *om);
                    self.set(*out, res);
                }
                Op::Concat { parts, out, om } => {
                    let mut acc = self.bcx.ins().iconst(types::I64, 0);
                    for &(p, mul) in parts.iter() {
                        let pv = self.get(p);
                        let term = if mul == 1 {
                            pv
                        } else if mul.is_power_of_two() {
                            self.bcx.ins().ishl_imm_u(pv, mul.trailing_zeros() as i64)
                        } else {
                            self.bcx.ins().imul_imm_s(pv, mul as i64)
                        };
                        acc = self.bcx.ins().bor(acc, term);
                    }
                    let res = self.mask_val(acc, *om);
                    self.set(*out, res);
                }
                Op::Rom { addr, out, om, .. } => {
                    let av = self.get(*addr);
                    let (tbl_ptr, tbl_len) = self.rom_ptrs[op_rom_idx[idx]];
                    let in_blk = self.bcx.create_block();
                    let oob_blk = self.bcx.create_block();
                    let merge_blk = self.bcx.create_block();
                    self.bcx.append_block_param(merge_blk, types::I64);
                    let in_bounds =
                        self.bcx
                            .ins()
                            .icmp_imm_u(IntCC::UnsignedLessThan, av, tbl_len as i64);
                    self.bcx.ins().brif(in_bounds, in_blk, &[], oob_blk, &[]);

                    self.bcx.switch_to_block(in_blk);
                    let ptr_val = self.bcx.ins().iconst(self.ptr_ty, tbl_ptr as usize as i64);
                    let addr_ptr = if self.ptr_ty == types::I32 {
                        self.bcx.ins().ireduce(types::I32, av)
                    } else {
                        av
                    };
                    let byte_off = self.bcx.ins().ishl_imm_u(addr_ptr, 3);
                    let entry_addr = self.bcx.ins().iadd(ptr_val, byte_off);
                    let raw = self
                        .bcx
                        .ins()
                        .load(types::I64, MemFlagsData::trusted(), entry_addr, 0);
                    let masked = self.mask_val(raw, *om);
                    self.bcx.ins().jump(merge_blk, &[BlockArg::Value(masked)]);

                    self.bcx.switch_to_block(oob_blk);
                    let z = self.bcx.ins().iconst(types::I64, 0);
                    self.bcx.ins().jump(merge_blk, &[BlockArg::Value(z)]);

                    self.bcx.switch_to_block(merge_blk);
                    let res = self.bcx.block_params(merge_blk)[0];
                    self.set(*out, res);
                }
                Op::SramRead { addr, mem, out, om } => {
                    let av = self.get(*addr);
                    let len = self.mem_lens[*mem as usize];
                    let idx_val = self.sram_index(av, len);
                    let byte_off = self.bcx.ins().ishl_imm_u(idx_val, 3);
                    let base = self.load_mem_ptr(*mem);
                    let word_addr = self.bcx.ins().iadd(base, byte_off);
                    let raw = self
                        .bcx
                        .ins()
                        .load(types::I64, MemFlagsData::trusted(), word_addr, 0);
                    let res = self.mask_val(raw, *om);
                    self.set(*out, res);
                }
                Op::Latch { en, d, out, om } => {
                    let env = self.get(*en);
                    let en1 = self.bcx.ins().band_imm_u(env, 1);
                    let cond = self.bcx.ins().icmp_imm_u(IntCC::NotEqual, en1, 0);
                    let dv = self.get(*d);
                    let d_masked = self.mask_val(dv, *om);
                    let cur = self.get(*out);
                    let next = self.bcx.ins().select(cond, d_masked, cur);
                    self.set(*out, next);
                    // Persist latch state to `slots` every cycle across both `eval` and `run_cpu`.
                    self.store_slot(*out, next);
                }
                Op::AsyncReset {
                    rst,
                    rst_n,
                    q,
                    value,
                } => {
                    let rv = self.get(*rst);
                    let rnv = self.get(*rst_n);
                    let r1 = self.bcx.ins().band_imm_u(rv, 1);
                    let rn1 = self.bcx.ins().band_imm_u(rnv, 1);
                    let c1 = self.bcx.ins().icmp_imm_u(IntCC::NotEqual, r1, 0);
                    let c2 = self.bcx.ins().icmp_imm_u(IntCC::Equal, rn1, 0);
                    let cond = self.bcx.ins().bor(c1, c2);
                    let cur = self.get(*q);
                    let reset_val = self.bcx.ins().iconst(types::I64, *value as i64);
                    let next = self.bcx.ins().select(cond, reset_val, cur);
                    self.set(*q, next);
                }
                Op::Qn { q, out, om } => {
                    let qv = self.get(*q);
                    let nv = self.bcx.ins().bnot(qv);
                    let res = self.mask_val(nv, *om);
                    self.set(*out, res);
                }
                Op::BusRead { addr, out } => {
                    if let Some((bus_ctx, read32_fn, sig_ref)) = bus {
                        let av = self.get(*addr);
                        let a32 = self.bcx.ins().ireduce(types::I32, av);
                        let aligned = self.bcx.ins().band_imm_s(a32, !3i64);
                        let call = self
                            .bcx
                            .ins()
                            .call_indirect(sig_ref, read32_fn, &[bus_ctx, aligned]);
                        let ret32 = self.bcx.inst_results(call)[0];
                        let ret64 = self.bcx.ins().uextend(types::I64, ret32);
                        self.set(*out, ret64);
                    }
                }
            }
        }
    }

    fn emit_commit(&mut self, sram_writes: &[SramWrite], dffs: &[DffCommit]) {
        for w in sram_writes {
            let we = self.get(w.we);
            let we1 = self.bcx.ins().band_imm_u(we, 1);
            let do_write = self.bcx.ins().icmp_imm_u(IntCC::NotEqual, we1, 0);
            let write_blk = self.bcx.create_block();
            let skip_blk = self.bcx.create_block();
            let addr = self.get(w.addr);
            let din = self.get(w.din);
            self.bcx.ins().brif(do_write, write_blk, &[], skip_blk, &[]);

            self.bcx.switch_to_block(write_blk);
            let len = self.mem_lens[w.mem as usize];
            let idx_val = self.sram_index(addr, len);
            let byte_off = self.bcx.ins().ishl_imm_u(idx_val, 3);
            let base = self.load_mem_ptr(w.mem);
            let word_addr = self.bcx.ins().iadd(base, byte_off);
            let val = self.mask_val(din, w.wm);
            self.bcx
                .ins()
                .store(MemFlagsData::trusted(), val, word_addr, 0);
            self.bcx.ins().jump(skip_blk, &[]);

            self.bcx.switch_to_block(skip_blk);
        }

        // Sample all next-state values before storing any `q` (non-blocking `<=` semantics).
        let mut next_vals = Vec::with_capacity(dffs.len());
        for d in dffs {
            let cur_q = self.get(d.q);
            let d_val = self.get(d.d);
            let d_masked = self.mask_val(d_val, d.om);
            let en = self.get(d.en);
            let en1 = self.bcx.ins().band_imm_u(en, 1);
            let en_cond = self.bcx.ins().icmp_imm_u(IntCC::NotEqual, en1, 0);
            let after_en = self.bcx.ins().select(en_cond, d_masked, cur_q);

            let rst = self.get(d.rst);
            let rst_n = self.get(d.rst_n);
            let r1 = self.bcx.ins().band_imm_u(rst, 1);
            let rn1 = self.bcx.ins().band_imm_u(rst_n, 1);
            let c1 = self.bcx.ins().icmp_imm_u(IntCC::NotEqual, r1, 0);
            let c2 = self.bcx.ins().icmp_imm_u(IntCC::Equal, rn1, 0);
            let rst_cond = self.bcx.ins().bor(c1, c2);
            let reset_val = self.bcx.ins().iconst(types::I64, d.reset as i64);
            let next = self.bcx.ins().select(rst_cond, reset_val, after_en);
            next_vals.push((d.q, next));
        }

        for (q, next) in next_vals {
            self.store_slot(q, next);
        }
    }
}
