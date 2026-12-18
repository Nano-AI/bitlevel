//! Self-contained gate-level Verilog synthesizer compiling parsed AST -> [`bitlevel_core::Netlist`].
//!
//! Synthesizes structural gates, MUX trees from `if`/`case`/`?:`, ripple-carry adders and
//! subtractors from `+`/`-`, comparators from `==`/`!=`/`<`/`<=`/`>`/`>=`, logarithmic barrel
//! shifters, `Dff` register banks from `always @(posedge clk)` / `always_ff`, and `TriBuf`
//! tri-state drivers from `1'bz` ternary expressions — with zero external EDA binaries.

use crate::ast::*;
use crate::lint::lint_module;
use crate::parser::parse_verilog;
use bitlevel_core::{
    CellId, CellKind, CellMetrics, Diagnostic, LogicBit, LogicVec, NetId, Netlist, NetlistHash,
    PortDef, PortDir, SourceKind, Span,
};
use std::collections::{BTreeMap, HashMap};

/// Options controlling Verilog synthesis lowering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SynthOptions {
    /// When `true` (default), lowers `+`, `-`, comparators, and shifts into explicit gate-level
    /// ripple-carry adders/subtractors, comparator trees, and barrel-shifter MUX trees.
    /// When `false`, emits word-level `CellKind::Add`/`Sub`/`Eq`/`Ltu`/`Shl`/`Shr`/`Sar` cells.
    pub lower_arithmetic_to_gates: bool,
    /// When `true` (default), runs [`lint_module`] and includes lint warnings in diagnostics.
    pub run_linter: bool,
}

impl Default for SynthOptions {
    fn default() -> Self {
        Self {
            lower_arithmetic_to_gates: true,
            run_linter: true,
        }
    }
}

/// Complete output of parsing, linting, and synthesizing a Verilog module.
#[derive(Debug, Clone)]
pub struct SynthesisResult {
    pub netlist: Option<Netlist>,
    pub metrics: Option<CellMetrics>,
    pub hash: Option<NetlistHash>,
    pub diagnostics: Vec<Diagnostic>,
    /// Source span that produced each cell (flattened submodule cells map to their instantiation).
    /// Every cell of a successful synthesis has an entry; the innermost statement wins, so a gate
    /// built for `assign y = a & b;` points at that assign and the MUX merging an `if` points at
    /// the `if`.
    pub cell_spans: BTreeMap<CellId, Span>,
}

/// Parse, lint, and synthesize a Verilog source string targeting `module_name` (or the last
/// module in the file if `module_name` is empty or not found and only one module exists).
pub fn synthesize_verilog(module_name: &str, source: &str) -> SynthesisResult {
    synthesize_verilog_with_options(module_name, source, SynthOptions::default())
}

/// Parse, lint, and synthesize Verilog with explicit [`SynthOptions`].
pub fn synthesize_verilog_with_options(
    module_name: &str,
    source: &str,
    options: SynthOptions,
) -> SynthesisResult {
    let parsed = parse_verilog(source);
    let mut diagnostics = parsed.diagnostics;

    let has_parse_errors = diagnostics.iter().any(Diagnostic::is_error);
    if has_parse_errors || parsed.file.modules.is_empty() {
        if parsed.file.modules.is_empty() && !has_parse_errors {
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::Verilog,
                    "HDL-E200",
                    "No Verilog `module` definition found in source",
                )
                .with_hint("Define a module using `module top (...); ... endmodule`."),
            );
        }
        return SynthesisResult {
            netlist: None,
            metrics: None,
            hash: None,
            diagnostics,
            cell_spans: BTreeMap::new(),
        };
    }

    // Select target module
    let target_module = if !module_name.is_empty() {
        parsed
            .file
            .modules
            .iter()
            .find(|m| m.name == module_name)
            .or_else(|| {
                if parsed.file.modules.len() == 1 {
                    parsed.file.modules.first()
                } else {
                    None
                }
            })
    } else {
        parsed.file.modules.last()
    };

    let Some(top) = target_module else {
        diagnostics.push(
            Diagnostic::error(
                SourceKind::Verilog,
                "HDL-E201",
                format!("Module `{module_name}` not found in Verilog source"),
            )
            .with_hint(format!(
                "Available module(s): {}",
                parsed
                    .file
                    .modules
                    .iter()
                    .map(|m| m.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        );
        return SynthesisResult {
            netlist: None,
            metrics: None,
            hash: None,
            diagnostics,
            cell_spans: BTreeMap::new(),
        };
    };

    // Run static hardware linter on all modules (or top module)
    if options.run_linter {
        diagnostics.extend(lint_module(top));
    }

    let mut module_index: HashMap<String, &Module> = HashMap::new();
    for m in &parsed.file.modules {
        module_index.insert(m.name.clone(), m);
    }

    let mut ctx = SynthContext::new(top, &module_index, HashMap::new(), options);
    ctx.synthesize();
    diagnostics.extend(ctx.diagnostics);

    if diagnostics.iter().any(Diagnostic::is_error) {
        SynthesisResult {
            netlist: None,
            metrics: None,
            hash: None,
            diagnostics,
            cell_spans: BTreeMap::new(),
        }
    } else {
        let metrics = CellMetrics::estimate_from_netlist(&ctx.netlist);
        let hash = ctx.netlist.structural_hash();
        SynthesisResult {
            netlist: Some(ctx.netlist),
            metrics: Some(metrics),
            hash: Some(hash),
            diagnostics,
            cell_spans: ctx.cell_spans,
        }
    }
}

struct SynthContext<'a> {
    module: &'a Module,
    all_modules: &'a HashMap<String, &'a Module>,
    params: HashMap<String, i64>,
    options: SynthOptions,
    netlist: Netlist,
    /// Map from Verilog signal name -> canonical NetId in `self.netlist`.
    signals: BTreeMap<String, NetId>,
    /// Tracks signals whose bits are driven individually (e.g. `assign y[0] = ...; assign y[1] = ...;`).
    partial_drivers: BTreeMap<String, Vec<Option<NetId>>>,
    /// Unpacked arrays (`reg [W-1:0] name [LO:HI]` or `[HI:LO]`): name -> `(base_index, word_count)`.
    /// Word `k` (`base_index <= k < base_index + word_count`) is the signal `name[k]` (registered
    /// like any other reg), so env hold/merge logic covers arrays for free.
    arrays: BTreeMap<String, (usize, usize)>,
    /// Cache for deduplicated constant nets keyed by `(width, bin_string)`.
    const_cache: HashMap<(usize, String), NetId>,
    /// Deterministic cell / temp net counters.
    next_tmp: u32,
    next_cell: u32,
    diagnostics: Vec<Diagnostic>,
    /// Source span per created cell (innermost construct wins; see [`Self::claim_spans`]).
    cell_spans: BTreeMap<CellId, Span>,
}

impl<'a> SynthContext<'a> {
    fn new(
        module: &'a Module,
        all_modules: &'a HashMap<String, &'a Module>,
        param_overrides: HashMap<String, i64>,
        options: SynthOptions,
    ) -> Self {
        let params = collect_module_params(module, &param_overrides);
        Self {
            module,
            all_modules,
            params,
            options,
            netlist: Netlist::new(module.name.clone()),
            signals: BTreeMap::new(),
            partial_drivers: BTreeMap::new(),
            arrays: BTreeMap::new(),
            const_cache: HashMap::new(),
            next_tmp: 0,
            next_cell: 0,
            diagnostics: Vec::new(),
            cell_spans: BTreeMap::new(),
        }
    }

    /// Attribute every cell created since index `start` that has no span yet to `span`.
    ///
    /// Constructs call this after synthesizing their children, so nested statements claim their
    /// cells first and the enclosing `always` / `assign` only picks up what is left.
    fn claim_spans(&mut self, start: usize, span: Span) {
        if span.line == 0 {
            return;
        }
        for idx in start..self.netlist.cells.len() {
            self.cell_spans.entry(CellId(idx as u32)).or_insert(span);
        }
    }

    fn fresh_net(&mut self, prefix: &str, width: usize) -> NetId {
        let idx = self.next_tmp;
        self.next_tmp += 1;
        self.netlist.add_net(format!("__{prefix}_{idx}"), width.max(1))
    }

    fn fresh_cell_name(&mut self, prefix: &str) -> String {
        let idx = self.next_cell;
        self.next_cell += 1;
        format!("{prefix}_{idx}")
    }

    fn net_width(&self, id: NetId) -> usize {
        self.netlist.net(id).map(|n| n.width).unwrap_or(1)
    }

    fn add_const(&mut self, val: LogicVec) -> NetId {
        let key = (val.width(), val.to_bin_string());
        if let Some(&id) = self.const_cache.get(&key) {
            return id;
        }
        let width = val.width();
        let out = self.fresh_net("const", width);
        let cname = self.fresh_cell_name("const");
        let mut outs = BTreeMap::new();
        outs.insert("y".into(), out);
        self.netlist
            .add_cell(cname, CellKind::Const(val), width, BTreeMap::new(), outs);
        self.const_cache.insert(key, out);
        out
    }

    fn add_unary(&mut self, kind: CellKind, a: NetId, out: Option<NetId>) -> NetId {
        let w = self.net_width(a);
        let y = out.unwrap_or_else(|| self.fresh_net("u", w));
        let cname = self.fresh_cell_name(cell_prefix(&kind));
        let mut ins = BTreeMap::new();
        ins.insert("a".into(), a);
        let mut outs = BTreeMap::new();
        outs.insert("y".into(), y);
        self.netlist.add_cell(cname, kind, w, ins, outs);
        y
    }

    fn add_binary(&mut self, kind: CellKind, a: NetId, b: NetId, out: Option<NetId>) -> NetId {
        let w = self.net_width(a).max(self.net_width(b));
        let a_fit = self.resize_net(a, w);
        let b_fit = self.resize_net(b, w);
        let out_w = match kind {
            CellKind::Eq | CellKind::Lt | CellKind::Ltu => 1,
            _ => w,
        };
        let y = out.unwrap_or_else(|| self.fresh_net("b", out_w));
        let cname = self.fresh_cell_name(cell_prefix(&kind));
        let mut ins = BTreeMap::new();
        ins.insert("a".into(), a_fit);
        ins.insert("b".into(), b_fit);
        let mut outs = BTreeMap::new();
        outs.insert("y".into(), y);
        self.netlist.add_cell(cname, kind, w, ins, outs);
        y
    }

    fn add_mux2(&mut self, sel: NetId, d0: NetId, d1: NetId) -> NetId {
        let sel1 = self.as_1bit(sel);
        let w = self.net_width(d0).max(self.net_width(d1));
        let d0_fit = self.resize_net(d0, w);
        let d1_fit = self.resize_net(d1, w);
        if d0_fit == d1_fit {
            return d0_fit;
        }
        let y = self.fresh_net("mux", w);
        let cname = self.fresh_cell_name("mux");
        let mut ins = BTreeMap::new();
        ins.insert("sel".into(), sel1);
        ins.insert("d0".into(), d0_fit);
        ins.insert("d1".into(), d1_fit);
        let mut outs = BTreeMap::new();
        outs.insert("y".into(), y);
        self.netlist
            .add_cell(cname, CellKind::Mux { select_bits: 1 }, w, ins, outs);
        y
    }

    fn add_tribuf(&mut self, data: NetId, en: NetId, target: Option<NetId>) -> NetId {
        let en1 = self.as_1bit(en);
        let w = target
            .map(|t| self.net_width(t))
            .unwrap_or_else(|| self.net_width(data));
        let d_fit = self.resize_net(data, w);
        let y = target.unwrap_or_else(|| self.fresh_net("tri", w));
        let cname = self.fresh_cell_name("tribuf");
        let mut ins = BTreeMap::new();
        ins.insert("a".into(), d_fit);
        ins.insert("en".into(), en1);
        let mut outs = BTreeMap::new();
        outs.insert("y".into(), y);
        self.netlist
            .add_cell(cname, CellKind::TriBuf, w, ins, outs);
        y
    }

    /// Split a bus `src` into one slice `[msb:lsb]`.
    fn add_slice(&mut self, src: NetId, msb: usize, lsb: usize) -> NetId {
        let src_w = self.net_width(src);
        let (hi, lo) = if msb >= lsb { (msb, lsb) } else { (lsb, msb) };
        if lo == 0 && hi + 1 == src_w {
            return src;
        }
        let out_w = hi - lo + 1;
        // If completely out of range, return constant 0
        if lo >= src_w {
            return self.add_const(LogicVec::zeros(out_w));
        }
        let clamped_hi = hi.min(src_w - 1);
        let slice_w = clamped_hi - lo + 1;
        let sliced = self.fresh_net("slice", slice_w);
        let cname = self.fresh_cell_name("split");
        let mut ins = BTreeMap::new();
        ins.insert("a".into(), src);
        let mut outs = BTreeMap::new();
        outs.insert("y0".into(), sliced);
        self.netlist.add_cell(
            cname,
            CellKind::Split {
                ranges: vec![(clamped_hi, lo)],
            },
            src_w,
            ins,
            outs,
        );
        if slice_w < out_w {
            let pad = self.add_const(LogicVec::zeros(out_w - slice_w));
            self.add_concat(&[pad, sliced])
        } else {
            sliced
        }
    }

    /// Split a bus `src` into individual 1-bit nets `[bit_0, bit_1, ..., bit_{W-1}]` (LSB-first).
    fn split_all_bits(&mut self, src: NetId) -> Vec<NetId> {
        let w = self.net_width(src);
        if w == 1 {
            return vec![src];
        }
        let mut ranges = Vec::with_capacity(w);
        let mut outs = BTreeMap::new();
        let mut bit_nets = Vec::with_capacity(w);
        for i in 0..w {
            let b = self.fresh_net("bit", 1);
            ranges.push((i, i));
            outs.insert(format!("y{i}"), b);
            bit_nets.push(b);
        }
        let cname = self.fresh_cell_name("split");
        let mut ins = BTreeMap::new();
        ins.insert("a".into(), src);
        self.netlist
            .add_cell(cname, CellKind::Split { ranges }, w, ins, outs);
        bit_nets
    }

    /// Concatenate nets in MSB-to-LSB order `{parts[0], parts[1], ...}`.
    fn add_concat(&mut self, parts_msb_first: &[NetId]) -> NetId {
        if parts_msb_first.len() == 1 {
            return parts_msb_first[0];
        }
        let total_w: usize = parts_msb_first.iter().map(|&n| self.net_width(n)).sum();
        let y = self.fresh_net("cat", total_w);
        let cname = self.fresh_cell_name("concat");
        let mut ins = BTreeMap::new();
        for (idx, &net) in parts_msb_first.iter().enumerate() {
            // Zero-padded keys guarantee BTreeMap iteration order == MSB-to-LSB order
            ins.insert(format!("in{idx:03}"), net);
        }
        let mut outs = BTreeMap::new();
        outs.insert("y".into(), y);
        self.netlist
            .add_cell(cname, CellKind::Concat, total_w, ins, outs);
        y
    }

    /// Zero-extend or truncate `net` to `target_width`.
    fn resize_net(&mut self, net: NetId, target_width: usize) -> NetId {
        let w = self.net_width(net);
        let tw = target_width.max(1);
        if w == tw {
            net
        } else if w > tw {
            self.add_slice(net, tw - 1, 0)
        } else {
            let pad = self.add_const(LogicVec::zeros(tw - w));
            self.add_concat(&[pad, net])
        }
    }

    fn sign_extend_net(&mut self, net: NetId, target_width: usize) -> NetId {
        let w = self.net_width(net);
        if w >= target_width {
            return self.resize_net(net, target_width);
        }
        let msb = self.add_slice(net, w - 1, w - 1);
        let mut parts = vec![msb; target_width - w];
        parts.push(net);
        self.add_concat(&parts)
    }

    /// Conservative signedness detection matching Verilog's context-independent rules:
    /// - `$signed(..)` is signed; `$unsigned(..)` is unsigned;
    /// - identifiers declared `signed` (ports, `wire`, `reg`) are signed;
    /// - explicitly signed number literals (`'sd...`, `'sh...`) are signed;
    /// - unary `+`/`-` preserves the operand's signedness;
    /// - ternary `c ? a : b` is signed only when both branches are signed.
    ///
    /// Compound arithmetic expressions, bit/part-selects, concatenations, and plain unmarked
    /// literals conservatively return `false` (unsigned) unless wrapped in `$signed(..)`.
    fn expr_is_signed(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::SystemCall { name, .. } => name.trim_start_matches('$') == "signed",
            ExprKind::Ident(n) => {
                self.module.ports.iter().any(|p| &p.name == n && p.signed)
                    || self.module.items.iter().any(|i| matches!(i, ModuleItem::Net(d) if &d.name == n && d.signed))
            }
            ExprKind::Number(lit) => lit.signed,
            ExprKind::Unary {
                op: UnaryOp::Plus | UnaryOp::Neg,
                operand,
            } => self.expr_is_signed(operand),
            ExprKind::Ternary {
                then_expr,
                else_expr,
                ..
            } => self.expr_is_signed(then_expr) && self.expr_is_signed(else_expr),
            _ => false,
        }
    }

    /// Reduce a multi-bit net to 1-bit boolean truthiness (`|net`).
    fn as_1bit(&mut self, net: NetId) -> NetId {
        if self.net_width(net) == 1 {
            net
        } else {
            self.reduce_bits(CellKind::Or, net)
        }
    }

    /// Reduce all bits of `net` using a balanced binary tree of `gate` (`And`, `Or`, `Xor`).
    fn reduce_bits(&mut self, gate: CellKind, net: NetId) -> NetId {
        let mut layer = self.split_all_bits(net);
        while layer.len() > 1 {
            let mut next = Vec::with_capacity(layer.len().div_ceil(2));
            let mut iter = layer.into_iter();
            while let Some(a) = iter.next() {
                if let Some(b) = iter.next() {
                    next.push(self.add_binary(gate.clone(), a, b, None));
                } else {
                    next.push(a);
                }
            }
            layer = next;
        }
        layer[0]
    }

    /// Connect `src` to `dst` using a width-matched `Buf` cell.
    fn drive_net(&mut self, dst: NetId, src: NetId) {
        if dst == src {
            return;
        }
        let dst_w = self.net_width(dst);
        let src_fit = self.resize_net(src, dst_w);
        self.add_unary(CellKind::Buf, src_fit, Some(dst));
    }

    // -------------------------------------------------------------------------
    // Top-level module synthesis
    // -------------------------------------------------------------------------

    fn synthesize(&mut self) {
        // 1. Register ports
        for p in &self.module.ports {
            let width = p
                .range
                .as_ref()
                .and_then(|r| eval_range(r, &self.params))
                .map(|(_, _, w)| w)
                .unwrap_or(1);
            let port_def = match p.dir {
                PortDir::Input => PortDef::input(p.name.clone(), width),
                PortDir::Output => PortDef::output(p.name.clone(), width),
                PortDir::InOut => PortDef::inout(p.name.clone(), width, false, false),
            };
            let net_id = self.netlist.add_port(port_def);
            self.signals.insert(p.name.clone(), net_id);
        }

        // 2. Register internal nets / regs / logic
        for item in &self.module.items {
            if let ModuleItem::Net(n) = item {
                if let Some(ar) = &n.array_range {
                    if self.signals.contains_key(&n.name) {
                        self.diagnostics.push(
                            Diagnostic::error(
                                SourceKind::Verilog,
                                "HDL-E231",
                                format!("Array `{}` cannot be a port", n.name),
                            )
                            .with_span(n.span),
                        );
                        continue;
                    }
                    let width = n
                        .range
                        .as_ref()
                        .and_then(|r| eval_range(r, &self.params))
                        .map(|(_, _, w)| w)
                        .unwrap_or(1);
                    if let Some((_, lo, words)) = eval_range(ar, &self.params) {
                        for off in 0..words {
                            let k = lo + off;
                            let word = format!("{}[{k}]", n.name);
                            let id = self.netlist.add_net(word.clone(), width);
                            self.signals.insert(word, id);
                        }
                        self.arrays.insert(n.name.clone(), (lo, words));
                    } else {
                        self.diagnostics.push(
                            Diagnostic::error(
                                SourceKind::Verilog,
                                "HDL-E232",
                                format!("Array `{}` range must evaluate to non-negative compile-time constants", n.name),
                            )
                            .with_span(n.span),
                        );
                    }
                    continue;
                }
                if self.signals.contains_key(&n.name) || n.net_kind == NetKind::Integer {
                    continue;
                }
                let width = n
                    .range
                    .as_ref()
                    .and_then(|r| eval_range(r, &self.params))
                    .map(|(_, _, w)| w)
                    .unwrap_or(1);
                let net_id = self.netlist.add_net(n.name.clone(), width);
                self.signals.insert(n.name.clone(), net_id);
            }
        }

        // 3. Synthesize inline net initializers, continuous assigns, gates, submodules, always blocks
        let base_env = self.signals.clone();
        for item in &self.module.items {
            let start = self.netlist.cells.len();
            let item_span = match item {
                ModuleItem::Net(n) => Some(n.span),
                ModuleItem::Assign(ca) => Some(ca.span),
                ModuleItem::GateInst(gate) => Some(gate.span),
                ModuleItem::ModuleInst(inst) => Some(inst.span),
                ModuleItem::Always(ab) => Some(ab.span),
                ModuleItem::Param(_) | ModuleItem::Port(_) => None,
            };
            match item {
                ModuleItem::Net(n) => {
                    if let Some(init) = &n.init
                        && let Some(&dst) = self.signals.get(&n.name)
                    {
                        let dst_w = self.net_width(dst);
                        if !self.try_synth_tristate_to_target(init, dst, &base_env)
                            && let Some(val) = self.synth_expr(init, Some(dst_w), &base_env)
                        {
                            self.drive_net(dst, val);
                        }
                    }
                }
                ModuleItem::Assign(ca) => {
                    self.synth_continuous_assign(ca, &base_env);
                }
                ModuleItem::GateInst(gate) => {
                    self.synth_gate_inst(gate, &base_env);
                }
                ModuleItem::ModuleInst(inst) => {
                    self.synth_module_inst(inst, &base_env);
                }
                ModuleItem::Always(ab) => {
                    self.synth_always_block(ab);
                }
                ModuleItem::Param(_) | ModuleItem::Port(_) => {}
            }
            if let Some(span) = item_span {
                self.claim_spans(start, span);
            }
        }

        // 4. Finalize any partially-driven buses (`assign y[0] = ...; assign y[1] = ...;`)
        let partial_start = self.netlist.cells.len();
        let partials = std::mem::take(&mut self.partial_drivers);
        for (name, slots) in partials {
            if let Some(&dst) = self.signals.get(&name) {
                let mut msb_first = Vec::with_capacity(slots.len());
                for bit_opt in slots.into_iter().rev() {
                    let b = bit_opt.unwrap_or_else(|| self.add_const(LogicVec::zeros(1)));
                    msb_first.push(b);
                }
                let assembled = self.add_concat(&msb_first);
                self.drive_net(dst, assembled);
            }
        }
        // Bus assembly cells belong to no single statement; point them at the module header.
        let module_span = self.module.span;
        self.claim_spans(partial_start, module_span);
    }

    fn synth_continuous_assign(&mut self, ca: &ContinuousAssign, env: &BTreeMap<String, NetId>) {
        // Direct tri-state assignment to whole signal: bind TriBuf output straight to target net!
        if let LValue::Ident(name, _) = &ca.lhs
            && let Some(&dst) = self.signals.get(name)
            && self.try_synth_tristate_to_target(&ca.rhs, dst, env)
        {
            return;
        }

        let target_w = self.lvalue_width(&ca.lhs);
        let Some(rhs_net) = self.synth_expr(&ca.rhs, target_w, env) else {
            return;
        };
        self.bind_lvalue(&ca.lhs, rhs_net);
    }

    fn try_synth_tristate_to_target(
        &mut self,
        expr: &Expr,
        target: NetId,
        env: &BTreeMap<String, NetId>,
    ) -> bool {
        let ExprKind::Ternary {
            cond,
            then_expr,
            else_expr,
        } = &expr.kind
        else {
            return false;
        };
        let target_w = self.net_width(target);
        if is_all_high_z(else_expr) {
            if let (Some(c), Some(d)) = (
                self.synth_expr(cond, Some(1), env),
                self.synth_expr(then_expr, Some(target_w), env),
            ) {
                self.add_tribuf(d, c, Some(target));
                return true;
            }
        } else if is_all_high_z(then_expr)
            && let (Some(c), Some(d)) = (
                self.synth_expr(cond, Some(1), env),
                self.synth_expr(else_expr, Some(target_w), env),
            )
        {
            let c1 = self.as_1bit(c);
            let not_c = self.add_unary(CellKind::Not, c1, None);
            self.add_tribuf(d, not_c, Some(target));
            return true;
        }
        false
    }

    fn lvalue_width(&self, lv: &LValue) -> Option<usize> {
        match lv {
            LValue::Ident(name, _) => self.signals.get(name).map(|&id| self.net_width(id)),
            LValue::BitSelect { .. } => Some(1),
            LValue::PartSelect { msb, lsb, .. } => {
                let hi = eval_const_i64(msb, &self.params)?;
                let lo = eval_const_i64(lsb, &self.params)?;
                Some((hi - lo).unsigned_abs() as usize + 1)
            }
            LValue::Concat(parts, _) => {
                let mut sum = 0;
                for p in parts {
                    sum += self.lvalue_width(p)?;
                }
                Some(sum)
            }
        }
    }

    fn bind_lvalue(&mut self, lv: &LValue, src: NetId) {
        if let LValue::BitSelect { name, span, .. } = lv
            && self.arrays.contains_key(name)
        {
            self.array_write_error(*span);
            return;
        }
        match lv {
            LValue::Ident(name, span) => {
                if let Some(&dst) = self.signals.get(name) {
                    self.drive_net(dst, src);
                } else {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E202",
                            format!("Undeclared target signal `{name}` in assignment"),
                        )
                        .with_span(*span)
                        .with_hint(format!("Declare `wire {name};` or `reg {name};` before assigning to it.")),
                    );
                }
            }
            LValue::BitSelect { name, index, span } => {
                let Some(&dst) = self.signals.get(name) else {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E202",
                            format!("Undeclared target signal `{name}`"),
                        )
                        .with_span(*span),
                    );
                    return;
                };
                let dst_w = self.net_width(dst);
                if let Some(idx) = eval_const_i64(index, &self.params)
                    && idx >= 0
                    && (idx as usize) < dst_w
                {
                    let bit_src = self.resize_net(src, 1);
                    let slots = self
                        .partial_drivers
                        .entry(name.clone())
                        .or_insert_with(|| vec![None; dst_w]);
                    slots[idx as usize] = Some(bit_src);
                }
            }
            LValue::PartSelect {
                name,
                msb,
                lsb,
                span,
            } => {
                let Some(&dst) = self.signals.get(name) else {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E202",
                            format!("Undeclared target signal `{name}`"),
                        )
                        .with_span(*span),
                    );
                    return;
                };
                let dst_w = self.net_width(dst);
                if let (Some(h), Some(l)) = (
                    eval_const_i64(msb, &self.params),
                    eval_const_i64(lsb, &self.params),
                ) && h >= 0
                    && l >= 0
                {
                    let (hi, lo) = if h >= l {
                        (h as usize, l as usize)
                    } else {
                        (l as usize, h as usize)
                    };
                    let slice_w = hi - lo + 1;
                    let fit = self.resize_net(src, slice_w);
                    let bits = self.split_all_bits(fit);
                    let slots = self
                        .partial_drivers
                        .entry(name.clone())
                        .or_insert_with(|| vec![None; dst_w]);
                    for (offset, bit_net) in bits.into_iter().enumerate() {
                        if lo + offset < dst_w {
                            slots[lo + offset] = Some(bit_net);
                        }
                    }
                }
            }
            LValue::Concat(parts, _) => {
                let total_w = self.lvalue_width(lv).unwrap_or_else(|| self.net_width(src));
                let fit = self.resize_net(src, total_w);
                let mut bit_cursor = total_w;
                for part in parts {
                    let pw = self.lvalue_width(part).unwrap_or(1);
                    let lo = bit_cursor.saturating_sub(pw);
                    let hi = bit_cursor.saturating_sub(1);
                    bit_cursor = lo;
                    let slice = self.add_slice(fit, hi, lo);
                    self.bind_lvalue(part, slice);
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // Structural gate primitives & submodule instantiation
    // -------------------------------------------------------------------------

    fn synth_gate_inst(&mut self, gate: &GateInst, env: &BTreeMap<String, NetId>) {
        if gate.args.len() < 2 {
            self.diagnostics.push(
                Diagnostic::error(
                    SourceKind::Verilog,
                    "HDL-E203",
                    "Gate primitive requires at least one output and one input",
                )
                .with_span(gate.span)
                .with_hint("Example: `nand u1 (y, a, b);` or `not u2 (y, a);`."),
            );
            return;
        }

        let Some(out_lv) = expr_as_lvalue(&gate.args[0]) else {
            self.diagnostics.push(
                Diagnostic::error(
                    SourceKind::Verilog,
                    "HDL-E203",
                    "First port of a gate primitive must be an assignable output net",
                )
                .with_span(gate.args[0].span),
            );
            return;
        };

        // Tri-state gates: bufif1(out, in, ctrl), bufif0, notif1, notif0
        if matches!(
            gate.kind,
            GateKind::Bufif1 | GateKind::Bufif0 | GateKind::Notif1 | GateKind::Notif0
        ) {
            if gate.args.len() < 3 {
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::Verilog,
                        "HDL-E203",
                        "Tri-state primitive requires `(out, in, ctrl)`",
                    )
                    .with_span(gate.span)
                    .with_hint("Example: `bufif1 u1 (bus, data, oe);`."),
                );
                return;
            }
            let Some(mut data) = self.synth_expr(&gate.args[1], None, env) else {
                return;
            };
            let Some(mut ctrl) = self.synth_expr(&gate.args[2], Some(1), env) else {
                return;
            };
            if matches!(gate.kind, GateKind::Notif1 | GateKind::Notif0) {
                data = self.add_unary(CellKind::Not, data, None);
            }
            if matches!(gate.kind, GateKind::Bufif0 | GateKind::Notif0) {
                let c1 = self.as_1bit(ctrl);
                ctrl = self.add_unary(CellKind::Not, c1, None);
            }
            if let LValue::Ident(name, _) = &out_lv
                && let Some(&dst) = self.signals.get(name)
            {
                self.add_tribuf(data, ctrl, Some(dst));
                return;
            }
            let y = self.add_tribuf(data, ctrl, None);
            self.bind_lvalue(&out_lv, y);
            return;
        }

        // Unary gates: not(y, a), buf(y, a)
        if matches!(gate.kind, GateKind::Not | GateKind::Buf) {
            let Some(inp) = self.synth_expr(&gate.args[1], None, env) else {
                return;
            };
            let cell_kind = if gate.kind == GateKind::Not {
                CellKind::Not
            } else {
                CellKind::Buf
            };
            if let LValue::Ident(name, _) = &out_lv
                && let Some(&dst) = self.signals.get(name)
            {
                let w = self.net_width(dst);
                let inp_fit = self.resize_net(inp, w);
                self.add_unary(cell_kind, inp_fit, Some(dst));
                return;
            }
            let y = self.add_unary(cell_kind, inp, None);
            self.bind_lvalue(&out_lv, y);
            return;
        }

        // N-input binary gates: nand, and, or, nor, xor, xnor
        let mut ins = Vec::with_capacity(gate.args.len() - 1);
        for arg in &gate.args[1..] {
            let Some(n) = self.synth_expr(arg, None, env) else {
                return;
            };
            ins.push(n);
        }
        if ins.len() < 2 {
            self.diagnostics.push(
                Diagnostic::error(
                    SourceKind::Verilog,
                    "HDL-E203",
                    "Binary gate primitive requires at least 2 inputs",
                )
                .with_span(gate.span),
            );
            return;
        }

        let (base_kind, invert_final) = match gate.kind {
            GateKind::And => (CellKind::And, false),
            GateKind::Or => (CellKind::Or, false),
            GateKind::Xor => (CellKind::Xor, false),
            GateKind::Nand => {
                if ins.len() == 2 {
                    (CellKind::Nand, false)
                } else {
                    (CellKind::And, true)
                }
            }
            GateKind::Nor => {
                if ins.len() == 2 {
                    (CellKind::Nor, false)
                } else {
                    (CellKind::Or, true)
                }
            }
            GateKind::Xnor => {
                if ins.len() == 2 {
                    (CellKind::Xnor, false)
                } else {
                    (CellKind::Xor, true)
                }
            }
            _ => unreachable!(),
        };

        let mut acc = ins[0];
        for &rhs in &ins[1..] {
            acc = self.add_binary(base_kind.clone(), acc, rhs, None);
        }
        if invert_final {
            acc = self.add_unary(CellKind::Not, acc, None);
        }
        self.bind_lvalue(&out_lv, acc);
    }

    fn synth_module_inst(&mut self, inst: &ModuleInst, env: &BTreeMap<String, NetId>) {
        // If submodule is defined in the same source file, flatten/inline it!
        if let Some(&sub_mod) = self.all_modules.get(&inst.module_name) {
            if sub_mod.name == self.module.name {
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::Verilog,
                        "HDL-E204",
                        format!("Recursive instantiation of module `{}` is not synthesizable", inst.module_name),
                    )
                    .with_span(inst.span),
                );
                return;
            }
            let mut overrides = HashMap::new();
            for (idx, (pname_opt, expr)) in inst.param_overrides.iter().enumerate() {
                if let Some(val) = eval_const_i64(expr, &self.params) {
                    if let Some(pname) = pname_opt {
                        overrides.insert(pname.clone(), val);
                    } else if let Some(pdecl) = sub_mod.params.get(idx) {
                        overrides.insert(pdecl.name.clone(), val);
                    }
                }
            }

            let mut sub_ctx = SynthContext::new(sub_mod, self.all_modules, overrides, self.options);
            sub_ctx.synthesize();
            self.diagnostics.extend(sub_ctx.diagnostics);

            // Remap sub_ctx nets into parent netlist
            let mut net_remap: HashMap<NetId, NetId> = HashMap::new();
            for sub_net in &sub_ctx.netlist.nets {
                let new_id = self.netlist.add_net(
                    format!("{}_{}", inst.inst_name, sub_net.name),
                    sub_net.width,
                );
                if let Some(n) = self.netlist.nets.get_mut(new_id.0 as usize) {
                    n.is_clock = sub_net.is_clock;
                    n.pullup = sub_net.pullup;
                    n.pulldown = sub_net.pulldown;
                }
                net_remap.insert(sub_net.id, new_id);
            }

            // Copy sub_ctx cells with remapped nets
            for sub_cell in &sub_ctx.netlist.cells {
                let mut ins = BTreeMap::new();
                for (k, v) in &sub_cell.inputs {
                    ins.insert(k.clone(), net_remap[v]);
                }
                let mut outs = BTreeMap::new();
                for (k, v) in &sub_cell.outputs {
                    outs.insert(k.clone(), net_remap[v]);
                }
                self.netlist.add_cell(
                    format!("{}_{}", inst.inst_name, sub_cell.name),
                    sub_cell.kind.clone(),
                    sub_cell.width,
                    ins,
                    outs,
                );
            }

            // Bind parent connections to remapped sub_ctx port nets
            for (idx, conn) in inst.connections.iter().enumerate() {
                let (port_def_opt, expr_opt) = match conn {
                    PortConn::Named { port, expr, .. } => (
                        sub_ctx.netlist.ports.iter().find(|p| &p.name == port),
                        expr.as_ref(),
                    ),
                    PortConn::Positional { expr, .. } => {
                        (sub_ctx.netlist.ports.get(idx), Some(expr))
                    }
                };
                let (Some(pdef), Some(expr)) = (port_def_opt, expr_opt) else {
                    continue;
                };
                let Some(&sub_port_net) = sub_ctx.netlist.port_nets.get(&pdef.name) else {
                    continue;
                };
                let remapped_port = net_remap[&sub_port_net];
                match pdef.dir {
                    PortDir::Input => {
                        if let Some(src) = self.synth_expr(expr, Some(pdef.width), env) {
                            self.drive_net(remapped_port, src);
                        }
                    }
                    PortDir::Output | PortDir::InOut => {
                        if let Some(lv) = expr_as_lvalue(expr) {
                            self.bind_lvalue(&lv, remapped_port);
                        }
                    }
                }
            }
            return;
        }

        // External / library component -> emit `CellKind::CustomInst`
        let mut ins = BTreeMap::new();
        let mut outs = BTreeMap::new();
        let mut max_w = 1usize;
        for (idx, conn) in inst.connections.iter().enumerate() {
            let (pin_name, expr_opt) = match conn {
                PortConn::Named { port, expr, .. } => (port.clone(), expr.as_ref()),
                PortConn::Positional { expr, .. } => (format!("p{idx}"), Some(expr)),
            };
            let Some(expr) = expr_opt else { continue };
            // Heuristic: if expression is an undeclared output or matches an output port/wire,
            // bind appropriately; inputs bind into `ins`, outputs bind into `outs`.
            let is_parent_output = match &expr.kind {
                ExprKind::Ident(n) => self
                    .module
                    .ports
                    .iter()
                    .any(|p| &p.name == n && p.dir == PortDir::Output),
                _ => false,
            };
            let pin_looks_output = is_parent_output
                || matches!(
                    pin_name.as_str(),
                    "y" | "q" | "out" | "sum" | "cout" | "result" | "o"
                );
            if pin_looks_output {
                if let Some(lv) = expr_as_lvalue(expr) {
                    if let LValue::Ident(name, _) = &lv
                        && let Some(&net) = self.signals.get(name)
                    {
                        max_w = max_w.max(self.net_width(net));
                        outs.insert(pin_name, net);
                        continue;
                    }
                    let tmp = self.fresh_net("inst_out", self.lvalue_width(&lv).unwrap_or(1));
                    max_w = max_w.max(self.net_width(tmp));
                    outs.insert(pin_name, tmp);
                    self.bind_lvalue(&lv, tmp);
                }
            } else if let Some(net) = self.synth_expr(expr, None, env) {
                max_w = max_w.max(self.net_width(net));
                ins.insert(pin_name, net);
            }
        }
        self.netlist.add_cell(
            inst.inst_name.clone(),
            CellKind::CustomInst {
                component_id: inst.module_name.clone(),
                version: 1,
            },
            max_w,
            ins,
            outs,
        );
    }

    // -------------------------------------------------------------------------
    // Behavioral `always` block synthesis
    // -------------------------------------------------------------------------

    fn array_write_error(&mut self, span: Span) {
        self.diagnostics.push(
            Diagnostic::error(
                SourceKind::Verilog,
                "HDL-E230",
                "Arrays can only be written in a clocked always block",
            )
            .with_span(span),
        );
    }

    /// Read `name[idx]`: constant index picks the word, dynamic index builds a binary mux tree.
    ///
    /// Out-of-range constant indices read 0. Dynamic indices on 0-based arrays ignore bits above
    /// `ceil(log2(N))` (matching power-of-2 register files); non-zero-based arrays subtract the
    /// base offset and return 0 when out of range.
    fn synth_array_read(
        &mut self,
        name: &str,
        index: &Expr,
        env: &BTreeMap<String, NetId>,
        int_vars: &HashMap<String, i64>,
        merged_params: &HashMap<String, i64>,
    ) -> Option<NetId> {
        let Some(&(lo, words)) = self.arrays.get(name) else {
            self.diagnostics.push(
                Diagnostic::error(
                    SourceKind::Verilog,
                    "HDL-E232",
                    format!("Unknown array `{name}` in read"),
                )
                .with_span(index.span),
            );
            return None;
        };
        let mut nets = Vec::with_capacity(words);
        for off in 0..words {
            let key = format!("{name}[{}]", lo + off);
            let Some(&nid) = env.get(&key) else {
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::Verilog,
                        "HDL-E232",
                        format!("Missing element `{key}` in synthesis environment"),
                    )
                    .with_span(index.span),
                );
                return None;
            };
            nets.push(nid);
        }
        let word_w = self.net_width(nets[0]);
        if let Some(idx) = eval_const_i64(index, merged_params) {
            let off = i128::from(idx) - i128::from(lo as u64);
            return Some(if off >= 0 && off < words as i128 {
                nets[off as usize]
            } else {
                self.add_const(LogicVec::zeros(word_w))
            });
        }
        let diag_before = self.diagnostics.len();
        let Some(idx_net) = self.synth_expr_with_ints(index, None, env, int_vars) else {
            if self.diagnostics.len() == diag_before {
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::Verilog,
                        "HDL-E232",
                        format!("Failed to synthesize index expression for array `{name}`"),
                    )
                    .with_span(index.span),
                );
            }
            return None;
        };
        let zero = self.add_const(LogicVec::zeros(word_w));
        let (sel_net, needs_range_check) = if lo == 0 {
            (idx_net, false)
        } else {
            let hi = lo + words.saturating_sub(1);
            // +1 bit prevents `idx < lo` underflow from wrapping into `0..words`.
            let sub_w = self.net_width(idx_net).max(bits_needed(hi)) + 1;
            let idx_ext = self.resize_net(idx_net, sub_w);
            let lo_const = self.add_const(LogicVec::from_u64(lo as u64, sub_w));
            (self.synth_sub(idx_ext, lo_const).0, true)
        };
        let bits = self.split_all_bits(sel_net);
        let mut layer = nets;
        let mut b = 0;
        while layer.len() > 1 {
            let sel = bits
                .get(b)
                .copied()
                .unwrap_or_else(|| self.add_const(LogicVec::zeros(1)));
            layer = layer
                .chunks(2)
                .map(|p| self.add_mux2(sel, p[0], *p.get(1).unwrap_or(&zero)))
                .collect();
            b += 1;
        }
        if needs_range_check {
            let sub_w = self.net_width(sel_net);
            let words_const = self.add_const(LogicVec::from_u64(words as u64, sub_w));
            let in_range = self.synth_lt(sel_net, words_const, false);
            Some(self.add_mux2(in_range, zero, layer[0]))
        } else {
            Some(layer[0])
        }
    }

    fn synth_always_block(&mut self, ab: &AlwaysBlock) {
        let is_sequential = match &ab.kind {
            AlwaysKind::Ff(_) => true,
            AlwaysKind::Event(sens) => sens.iter().any(|s| s.edge.is_some()),
            AlwaysKind::Comb | AlwaysKind::Star | AlwaysKind::Latch => false,
        };

        if is_sequential {
            self.synth_sequential_always(ab);
        } else {
            self.synth_combinational_always(ab);
        }
    }

    fn synth_combinational_always(&mut self, ab: &AlwaysBlock) {
        let mut written = Vec::new();
        collect_stmt_targets(&ab.body, &mut written);
        if written.iter().any(|n| self.arrays.contains_key(n)) {
            self.array_write_error(ab.span);
            return;
        }

        let base_env = self.signals.clone();
        let mut env = base_env.clone();
        let mut int_vars = HashMap::new();
        self.exec_comb_stmt(&ab.body, &mut env, &mut int_vars);

        for name in written {
            let (Some(&dst), Some(&val)) = (self.signals.get(&name), env.get(&name)) else {
                continue;
            };
            if dst != val {
                self.drive_net(dst, val);
            }
        }
    }

    fn synth_sequential_always(&mut self, ab: &AlwaysBlock) {
        let sens = match &ab.kind {
            AlwaysKind::Ff(s) | AlwaysKind::Event(s) => s,
            _ => return,
        };

        // First edge item is clock; second edge item (if any) is async reset.
        let Some(clk_item) = sens.iter().find(|s| s.edge.is_some()) else {
            return;
        };
        let Some(&clk_net) = self.signals.get(&clk_item.signal) else {
            self.diagnostics.push(
                Diagnostic::error(
                    SourceKind::Verilog,
                    "HDL-E205",
                    format!("Clock signal `{}` is not declared", clk_item.signal),
                )
                .with_span(clk_item.span),
            );
            return;
        };
        if let Some(net) = self.netlist.nets.get_mut(clk_net.0 as usize) {
            net.is_clock = true;
        }
        let effective_clk = if clk_item.edge == Some(EdgeKind::Negedge) {
            self.add_unary(CellKind::Not, clk_net, None)
        } else {
            clk_net
        };

        let async_rst_item = sens
            .iter()
            .find(|s| s.edge.is_some() && s.signal != clk_item.signal);

        let mut written = Vec::new();
        collect_stmt_targets(&ab.body, &mut written);
        let written: Vec<String> = written
            .into_iter()
            .flat_map(|n| match self.arrays.get(&n) {
                Some(&(lo, words)) => (0..words).map(|off| format!("{n}[{}]", lo + off)).collect(),
                None => vec![n],
            })
            .collect();

        let mut async_rst_net: Option<NetId> = None;
        let mut reset_values: BTreeMap<String, LogicVec> = BTreeMap::new();
        let mut body_for_d: &Stmt = &ab.body;

        // Unwrap single-statement `begin ... end` wrapper for reset-pattern matching
        let unwrapped_body = unwrap_single_block(&ab.body);

        if let Some(rst_item) = async_rst_item
            && let Some(&raw_rst) = self.signals.get(&rst_item.signal)
        {
            let active_low = rst_item.edge == Some(EdgeKind::Negedge);
            let active_high_rst = if active_low {
                let r1 = self.as_1bit(raw_rst);
                self.add_unary(CellKind::Not, r1, None)
            } else {
                self.as_1bit(raw_rst)
            };
            async_rst_net = Some(active_high_rst);

            // Match `if (rst) <reset_branch> else <normal_branch>` or `if (!rst_n) ...`
            if let Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } = unwrapped_body
                && cond_matches_reset(cond, &rst_item.signal, active_low)
            {
                extract_const_reset_values(
                    then_branch,
                    &self.params,
                    &self.signals,
                    &self.netlist,
                    &mut reset_values,
                );
                if let Some(eb) = else_branch {
                    body_for_d = eb.as_ref();
                }
            }
        }

        // Execute next-state logic: `read_env` sees current flip-flop Q outputs; `next_env` starts
        // at current Q (so unassigned branches hold state!).
        let read_env = self.signals.clone();
        let mut next_env = read_env.clone();
        let mut int_vars = HashMap::new();
        self.exec_seq_stmt(body_for_d, &read_env, &mut next_env, &mut int_vars);

        for name in written {
            let (Some(&q_net), Some(&d_net)) = (self.signals.get(&name), next_env.get(&name))
            else {
                continue;
            };
            let w = self.net_width(q_net);
            let d_fit = self.resize_net(d_net, w);
            let reset_val = reset_values
                .get(&name)
                .cloned()
                .unwrap_or_else(|| LogicVec::zeros(w));

            let cname = self.fresh_cell_name(&format!("dff_{name}"));
            let mut ins = BTreeMap::new();
            ins.insert("clk".into(), effective_clk);
            ins.insert("d".into(), d_fit);
            if let Some(rst) = async_rst_net {
                ins.insert("rst".into(), rst);
            }
            let mut outs = BTreeMap::new();
            outs.insert("q".into(), q_net);

            self.netlist.add_cell(
                cname,
                CellKind::Dff {
                    async_reset: async_rst_net.is_some(),
                    reset_value: reset_val,
                },
                w,
                ins,
                outs,
            );
        }
    }

    fn exec_comb_stmt(
        &mut self,
        stmt: &Stmt,
        env: &mut BTreeMap<String, NetId>,
        int_vars: &mut HashMap<String, i64>,
    ) {
        let start = self.netlist.cells.len();
        self.exec_comb_stmt_inner(stmt, env, int_vars);
        self.claim_spans(start, stmt_span(stmt));
    }

    fn exec_comb_stmt_inner(
        &mut self,
        stmt: &Stmt,
        env: &mut BTreeMap<String, NetId>,
        int_vars: &mut HashMap<String, i64>,
    ) {
        match stmt {
            Stmt::Empty(_) => {}
            Stmt::Block { stmts, .. } => {
                for s in stmts {
                    self.exec_comb_stmt(s, env, int_vars);
                }
            }
            Stmt::Assign { lhs, rhs, .. } => {
                // Integer loop variable update?
                if let LValue::Ident(name, _) = lhs
                    && !self.signals.contains_key(name)
                {
                    let mut merged_params = self.params.clone();
                    merged_params.extend(int_vars.iter().map(|(k, v)| (k.clone(), *v)));
                    if let Some(val) = eval_const_i64(rhs, &merged_params) {
                        int_vars.insert(name.clone(), val);
                        return;
                    }
                }
                let target_w = self.lvalue_width(lhs);
                if let Some(val) = self.synth_expr_with_ints(rhs, target_w, env, int_vars) {
                    self.assign_env_lvalue(lhs, val, env, int_vars);
                }
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let Some(cond_net) = self.synth_expr_with_ints(cond, Some(1), env, int_vars) else {
                    return;
                };
                let mut then_env = env.clone();
                let mut then_ints = int_vars.clone();
                self.exec_comb_stmt(then_branch, &mut then_env, &mut then_ints);

                let mut else_env = env.clone();
                let mut else_ints = int_vars.clone();
                if let Some(eb) = else_branch {
                    self.exec_comb_stmt(eb, &mut else_env, &mut else_ints);
                }

                self.merge_envs(cond_net, &then_env, &else_env, env);
            }
            Stmt::Case {
                kind,
                expr,
                items,
                default,
                ..
            } => {
                let Some(sel_net) = self.synth_expr_with_ints(expr, None, env, int_vars) else {
                    return;
                };
                let sel_w = self.net_width(sel_net);

                // Start from `default` branch (or current env if no default)
                let mut acc_env = env.clone();
                if let Some(def) = default {
                    let mut def_ints = int_vars.clone();
                    self.exec_comb_stmt(def, &mut acc_env, &mut def_ints);
                }

                // Fold case items from last to first so earlier branches have priority
                for item in items.iter().rev() {
                    let item_start = self.netlist.cells.len();
                    let mut branch_env = env.clone();
                    let mut branch_ints = int_vars.clone();
                    self.exec_comb_stmt(&item.stmt, &mut branch_env, &mut branch_ints);

                    if let Some(match_cond) =
                        self.synth_case_match(*kind, sel_net, sel_w, &item.patterns, env, int_vars)
                    {
                        let prev = acc_env.clone();
                        self.merge_envs(match_cond, &branch_env, &prev, &mut acc_env);
                    }
                    self.claim_spans(item_start, item.span);
                }
                *env = acc_env;
            }
            Stmt::For {
                init_var,
                init_expr,
                cond,
                step_var,
                step_expr,
                body,
                ..
            } => {
                let mut merged = self.params.clone();
                merged.extend(int_vars.iter().map(|(k, v)| (k.clone(), *v)));
                let Some(mut iter_val) = eval_const_i64(init_expr, &merged) else {
                    return;
                };
                int_vars.insert(init_var.clone(), iter_val);
                let mut guard = 0usize;
                while guard < 1024 {
                    guard += 1;
                    let mut cur_params = self.params.clone();
                    cur_params.extend(int_vars.iter().map(|(k, v)| (k.clone(), *v)));
                    let Some(c) = eval_const_i64(cond, &cur_params) else {
                        break;
                    };
                    if c == 0 {
                        break;
                    }
                    self.exec_comb_stmt(body, env, int_vars);
                    let mut step_params = self.params.clone();
                    step_params.extend(int_vars.iter().map(|(k, v)| (k.clone(), *v)));
                    let Some(next_val) = eval_const_i64(step_expr, &step_params) else {
                        break;
                    };
                    iter_val = next_val;
                    int_vars.insert(step_var.clone(), iter_val);
                }
            }
        }
    }

    fn exec_seq_stmt(
        &mut self,
        stmt: &Stmt,
        read_env: &BTreeMap<String, NetId>,
        next_env: &mut BTreeMap<String, NetId>,
        int_vars: &mut HashMap<String, i64>,
    ) {
        let start = self.netlist.cells.len();
        self.exec_seq_stmt_inner(stmt, read_env, next_env, int_vars);
        self.claim_spans(start, stmt_span(stmt));
    }

    fn exec_seq_stmt_inner(
        &mut self,
        stmt: &Stmt,
        read_env: &BTreeMap<String, NetId>,
        next_env: &mut BTreeMap<String, NetId>,
        int_vars: &mut HashMap<String, i64>,
    ) {
        match stmt {
            Stmt::Empty(_) => {}
            Stmt::Block { stmts, .. } => {
                for s in stmts {
                    self.exec_seq_stmt(s, read_env, next_env, int_vars);
                }
            }
            Stmt::Assign {
                lhs,
                rhs,
                non_blocking,
                ..
            } => {
                let target_w = self.lvalue_width(lhs);
                let val_opt = if *non_blocking {
                    self.synth_expr_with_ints(rhs, target_w, read_env, int_vars)
                } else {
                    self.synth_expr_with_ints(rhs, target_w, next_env, int_vars)
                };
                if let Some(val) = val_opt {
                    self.assign_env_lvalue(lhs, val, next_env, int_vars);
                }
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let Some(cond_net) = self.synth_expr_with_ints(cond, Some(1), read_env, int_vars)
                else {
                    return;
                };
                let mut then_env = next_env.clone();
                let mut then_ints = int_vars.clone();
                self.exec_seq_stmt(then_branch, read_env, &mut then_env, &mut then_ints);

                let mut else_env = next_env.clone();
                let mut else_ints = int_vars.clone();
                if let Some(eb) = else_branch {
                    self.exec_seq_stmt(eb, read_env, &mut else_env, &mut else_ints);
                }

                self.merge_envs(cond_net, &then_env, &else_env, next_env);
            }
            Stmt::Case {
                kind,
                expr,
                items,
                default,
                ..
            } => {
                let Some(sel_net) = self.synth_expr_with_ints(expr, None, read_env, int_vars)
                else {
                    return;
                };
                let sel_w = self.net_width(sel_net);

                let mut acc_env = next_env.clone();
                if let Some(def) = default {
                    let mut def_ints = int_vars.clone();
                    self.exec_seq_stmt(def, read_env, &mut acc_env, &mut def_ints);
                }

                for item in items.iter().rev() {
                    let item_start = self.netlist.cells.len();
                    let mut branch_env = next_env.clone();
                    let mut branch_ints = int_vars.clone();
                    self.exec_seq_stmt(&item.stmt, read_env, &mut branch_env, &mut branch_ints);

                    if let Some(match_cond) = self.synth_case_match(
                        *kind,
                        sel_net,
                        sel_w,
                        &item.patterns,
                        read_env,
                        int_vars,
                    ) {
                        let prev = acc_env.clone();
                        self.merge_envs(match_cond, &branch_env, &prev, &mut acc_env);
                    }
                    self.claim_spans(item_start, item.span);
                }
                *next_env = acc_env;
            }
            Stmt::For {
                init_var,
                init_expr,
                cond,
                step_var,
                step_expr,
                body,
                ..
            } => {
                let mut merged = self.params.clone();
                merged.extend(int_vars.iter().map(|(k, v)| (k.clone(), *v)));
                let Some(mut iter_val) = eval_const_i64(init_expr, &merged) else {
                    return;
                };
                int_vars.insert(init_var.clone(), iter_val);
                let mut guard = 0usize;
                while guard < 1024 {
                    guard += 1;
                    let mut cur_params = self.params.clone();
                    cur_params.extend(int_vars.iter().map(|(k, v)| (k.clone(), *v)));
                    let Some(c) = eval_const_i64(cond, &cur_params) else {
                        break;
                    };
                    if c == 0 {
                        break;
                    }
                    self.exec_seq_stmt(body, read_env, next_env, int_vars);
                    let mut step_params = self.params.clone();
                    step_params.extend(int_vars.iter().map(|(k, v)| (k.clone(), *v)));
                    let Some(next_val) = eval_const_i64(step_expr, &step_params) else {
                        break;
                    };
                    iter_val = next_val;
                    int_vars.insert(step_var.clone(), iter_val);
                }
            }
        }
    }

    fn synth_case_match(
        &mut self,
        kind: CaseKind,
        sel_net: NetId,
        sel_w: usize,
        patterns: &[Expr],
        env: &BTreeMap<String, NetId>,
        int_vars: &HashMap<String, i64>,
    ) -> Option<NetId> {
        let mut combined: Option<NetId> = None;
        for pat in patterns {
            let eq = if matches!(kind, CaseKind::Casez | CaseKind::Casex) {
                if let ExprKind::Number(lit) = &pat.kind {
                    self.synth_wildcard_match(sel_net, sel_w, &lit.value, kind == CaseKind::Casex)
                } else {
                    let pv = self.synth_expr_with_ints(pat, Some(sel_w), env, int_vars)?;
                    self.synth_eq(sel_net, pv)
                }
            } else {
                let pv = self.synth_expr_with_ints(pat, Some(sel_w), env, int_vars)?;
                self.synth_eq(sel_net, pv)
            };
            combined = Some(match combined {
                None => eq,
                Some(prev) => self.add_binary(CellKind::Or, prev, eq, None),
            });
        }
        combined
    }

    fn synth_wildcard_match(
        &mut self,
        sel_net: NetId,
        sel_w: usize,
        pattern: &LogicVec,
        x_is_wildcard: bool,
    ) -> NetId {
        let sel_bits = self.split_all_bits(sel_net);
        let pat_fit = pattern.resize_zero(sel_w);
        let mut checks = Vec::new();
        for (i, &sbit) in sel_bits.iter().enumerate() {
            match pat_fit.get(i) {
                LogicBit::Z => continue,
                LogicBit::X if x_is_wildcard => continue,
                LogicBit::One => checks.push(sbit),
                LogicBit::Zero => checks.push(self.add_unary(CellKind::Not, sbit, None)),
                LogicBit::X => checks.push(self.add_const(LogicVec::zeros(1))),
            }
        }
        if checks.is_empty() {
            return self.add_const(LogicVec::ones(1));
        }
        let mut acc = checks[0];
        for c in &checks[1..] {
            acc = self.add_binary(CellKind::And, acc, *c, None);
        }
        acc
    }

    fn merge_envs(
        &mut self,
        cond: NetId,
        then_env: &BTreeMap<String, NetId>,
        else_env: &BTreeMap<String, NetId>,
        out_env: &mut BTreeMap<String, NetId>,
    ) {
        let keys: Vec<String> = out_env.keys().cloned().collect();
        for key in keys {
            let t = then_env.get(&key).copied();
            let e = else_env.get(&key).copied();
            if let (Some(tn), Some(en)) = (t, e) {
                if tn != en {
                    let muxed = self.add_mux2(cond, en, tn);
                    out_env.insert(key, muxed);
                } else {
                    out_env.insert(key, tn);
                }
            }
        }
    }

    fn assign_env_lvalue(
        &mut self,
        lv: &LValue,
        val: NetId,
        env: &mut BTreeMap<String, NetId>,
        int_vars: &HashMap<String, i64>,
    ) {
        let mut merged_params = self.params.clone();
        merged_params.extend(int_vars.iter().map(|(k, v)| (k.clone(), *v)));

        match lv {
            LValue::Ident(name, _) => {
                if let Some(&sig) = self.signals.get(name) {
                    let w = self.net_width(sig);
                    let fit = self.resize_net(val, w);
                    env.insert(name.clone(), fit);
                }
            }
            LValue::BitSelect { name, index, .. } if self.arrays.contains_key(name) => {
                let (lo, words) = self.arrays[name];
                let idx_const = eval_const_i64(index, &merged_params);
                let idx_net = if idx_const.is_some() {
                    None
                } else {
                    let diag_before = self.diagnostics.len();
                    match self.synth_expr_with_ints(index, None, &*env, int_vars) {
                        Some(n) => Some(n),
                        None => {
                            if self.diagnostics.len() == diag_before {
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        SourceKind::Verilog,
                                        "HDL-E232",
                                        format!("Failed to synthesize write index for array `{name}`"),
                                    )
                                    .with_span(index.span),
                                );
                            }
                            return;
                        }
                    }
                };
                let Some(word_w) = (0..words)
                    .find_map(|off| env.get(&format!("{name}[{}]", lo + off)))
                    .map(|&cur| self.net_width(cur))
                else {
                    return;
                };
                let fit = self.resize_net(val, word_w);
                let cmp_w = idx_net
                    .map(|n| self.net_width(n).max(bits_needed(lo + words.saturating_sub(1))))
                    .unwrap_or(1);
                let idx_cmp = idx_net.map(|n| self.resize_net(n, cmp_w));
                for off in 0..words {
                    let k = lo + off;
                    let key = format!("{name}[{k}]");
                    let Some(&cur) = env.get(&key) else { continue };
                    let new = match (idx_const, idx_cmp) {
                        (Some(i), _) => {
                            if i != k as i64 {
                                continue;
                            }
                            fit
                        }
                        (None, Some(n)) => {
                            let kc = self.add_const(LogicVec::from_u64(k as u64, cmp_w));
                            let hit = self.synth_eq(n, kc);
                            self.add_mux2(hit, cur, fit)
                        }
                        (None, None) => return,
                    };
                    env.insert(key, new);
                }
            }
            LValue::BitSelect { name, index, .. } => {
                if let (Some(cur), Some(idx)) =
                    (env.get(name).copied(), eval_const_i64(index, &merged_params))
                {
                    let w = self.net_width(cur);
                    if idx >= 0 && (idx as usize) < w {
                        let mut bits = self.split_all_bits(cur);
                        bits[idx as usize] = self.resize_net(val, 1);
                        bits.reverse(); // MSB-first for concat
                        let updated = self.add_concat(&bits);
                        env.insert(name.clone(), updated);
                    }
                }
            }
            LValue::PartSelect { name, msb, lsb, .. } => {
                if let (Some(cur), Some(h), Some(l)) = (
                    env.get(name).copied(),
                    eval_const_i64(msb, &merged_params),
                    eval_const_i64(lsb, &merged_params),
                ) && h >= 0
                    && l >= 0
                {
                    let (hi, lo) = if h >= l {
                        (h as usize, l as usize)
                    } else {
                        (l as usize, h as usize)
                    };
                    let w = self.net_width(cur);
                    let slice_w = hi - lo + 1;
                    let fit = self.resize_net(val, slice_w);
                    let new_bits = self.split_all_bits(fit);
                    let mut bits = self.split_all_bits(cur);
                    for (off, nb) in new_bits.into_iter().enumerate() {
                        if lo + off < w {
                            bits[lo + off] = nb;
                        }
                    }
                    bits.reverse();
                    let updated = self.add_concat(&bits);
                    env.insert(name.clone(), updated);
                }
            }
            LValue::Concat(parts, _) => {
                let total_w = self.lvalue_width(lv).unwrap_or_else(|| self.net_width(val));
                let fit = self.resize_net(val, total_w);
                let mut cursor = total_w;
                for p in parts {
                    let pw = self.lvalue_width(p).unwrap_or(1);
                    let lo = cursor.saturating_sub(pw);
                    let hi = cursor.saturating_sub(1);
                    cursor = lo;
                    let slice = self.add_slice(fit, hi, lo);
                    self.assign_env_lvalue(p, slice, env, int_vars);
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // Expression synthesis
    // -------------------------------------------------------------------------

    fn synth_expr(
        &mut self,
        expr: &Expr,
        width_hint: Option<usize>,
        env: &BTreeMap<String, NetId>,
    ) -> Option<NetId> {
        self.synth_expr_with_ints(expr, width_hint, env, &HashMap::new())
    }

    fn synth_expr_with_ints(
        &mut self,
        expr: &Expr,
        width_hint: Option<usize>,
        env: &BTreeMap<String, NetId>,
        int_vars: &HashMap<String, i64>,
    ) -> Option<NetId> {
        let start = self.netlist.cells.len();
        let res = self.synth_expr_with_ints_inner(expr, width_hint, env, int_vars);
        self.claim_spans(start, expr.span);
        res
    }

    fn synth_expr_with_ints_inner(
        &mut self,
        expr: &Expr,
        width_hint: Option<usize>,
        env: &BTreeMap<String, NetId>,
        int_vars: &HashMap<String, i64>,
    ) -> Option<NetId> {
        let mut merged_params = self.params.clone();
        merged_params.extend(int_vars.iter().map(|(k, v)| (k.clone(), *v)));

        match &expr.kind {
            ExprKind::Ident(name) => {
                if let Some(&net) = env.get(name) {
                    Some(net)
                } else if let Some(&val) = merged_params.get(name) {
                    let w = width_hint.unwrap_or_else(|| {
                        if val <= 0 {
                            1
                        } else {
                            (64 - (val as u64).leading_zeros()) as usize
                        }
                    });
                    Some(self.add_const(LogicVec::from_i64(val, w.max(1))))
                } else {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E206",
                            format!("Undeclared identifier `{name}` in expression"),
                        )
                        .with_span(expr.span)
                        .with_hint(format!(
                            "Declare `{name}` as a module port, `wire`, `reg`, or `localparam`."
                        )),
                    );
                    None
                }
            }
            ExprKind::Number(lit) => {
                let vec = if lit.is_fill {
                    let bit = lit.value.get(0);
                    let w = width_hint.unwrap_or(1).max(1);
                    LogicVec::from_bits_lsb(vec![bit; w])
                } else if lit.width.is_some() {
                    lit.value.clone()
                } else if let Some(hint_w) = width_hint {
                    lit.value.resize_zero(hint_w.max(lit.value.width()))
                } else {
                    lit.value.clone()
                };
                Some(self.add_const(vec))
            }
            ExprKind::SystemCall { name, args } => {
                if matches!(name.trim_start_matches('$'), "signed" | "unsigned") && args.len() == 1 {
                    self.synth_expr_with_ints(&args[0], width_hint, env, int_vars)
                } else if let Some(val) = eval_const_i64(expr, &merged_params) {
                    let w = width_hint.unwrap_or(32).max(1);
                    Some(self.add_const(LogicVec::from_i64(val, w)))
                } else {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E207",
                            "System function call could not be evaluated at synthesis time",
                        )
                        .with_span(expr.span)
                        .with_hint("Ensure `$clog2(...)` arguments are compile-time constants/parameters."),
                    );
                    None
                }
            }
            ExprKind::Unary { op, operand } => {
                let a = self.synth_expr_with_ints(operand, width_hint, env, int_vars)?;
                match op {
                    UnaryOp::Plus => Some(a),
                    UnaryOp::BitNot => Some(self.add_unary(CellKind::Not, a, None)),
                    UnaryOp::LogNot => {
                        let a1 = self.as_1bit(a);
                        Some(self.add_unary(CellKind::Not, a1, None))
                    }
                    UnaryOp::Neg => {
                        let w = self.net_width(a);
                        let zero = self.add_const(LogicVec::zeros(w));
                        Some(self.synth_sub(zero, a).0)
                    }
                    UnaryOp::RedAnd => Some(self.reduce_bits(CellKind::And, a)),
                    UnaryOp::RedNand => {
                        let r = self.reduce_bits(CellKind::And, a);
                        Some(self.add_unary(CellKind::Not, r, None))
                    }
                    UnaryOp::RedOr => Some(self.reduce_bits(CellKind::Or, a)),
                    UnaryOp::RedNor => {
                        let r = self.reduce_bits(CellKind::Or, a);
                        Some(self.add_unary(CellKind::Not, r, None))
                    }
                    UnaryOp::RedXor => Some(self.reduce_bits(CellKind::Xor, a)),
                    UnaryOp::RedXnor => {
                        let r = self.reduce_bits(CellKind::Xor, a);
                        Some(self.add_unary(CellKind::Not, r, None))
                    }
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                // Constant fold if both sides are compile-time constants
                if let (Some(lv), Some(rv)) = (
                    eval_const_i64(lhs, &merged_params),
                    eval_const_i64(rhs, &merged_params),
                ) && let Some(folded) = eval_const_i64(expr, &merged_params)
                {
                    let is_cmp = matches!(
                        op,
                        BinaryOp::Eq
                            | BinaryOp::Neq
                            | BinaryOp::CaseEq
                            | BinaryOp::CaseNeq
                            | BinaryOp::Lt
                            | BinaryOp::Le
                            | BinaryOp::Gt
                            | BinaryOp::Ge
                            | BinaryOp::LogAnd
                            | BinaryOp::LogOr
                    );
                    let _ = (lv, rv);
                    let w = if is_cmp {
                        1
                    } else {
                        width_hint.unwrap_or_else(|| {
                            if folded <= 0 {
                                1
                            } else {
                                (64 - (folded as u64).leading_zeros()) as usize
                            }
                        })
                    };
                    return Some(self.add_const(LogicVec::from_i64(folded, w.max(1))));
                }

                match op {
                    BinaryOp::LogAnd => {
                        let a = self.synth_expr_with_ints(lhs, None, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, None, env, int_vars)?;
                        let a1 = self.as_1bit(a);
                        let b1 = self.as_1bit(b);
                        Some(self.add_binary(CellKind::And, a1, b1, None))
                    }
                    BinaryOp::LogOr => {
                        let a = self.synth_expr_with_ints(lhs, None, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, None, env, int_vars)?;
                        let a1 = self.as_1bit(a);
                        let b1 = self.as_1bit(b);
                        Some(self.add_binary(CellKind::Or, a1, b1, None))
                    }
                    BinaryOp::BitAnd => {
                        let a = self.synth_expr_with_ints(lhs, width_hint, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, width_hint, env, int_vars)?;
                        Some(self.add_binary(CellKind::And, a, b, None))
                    }
                    BinaryOp::BitOr => {
                        let a = self.synth_expr_with_ints(lhs, width_hint, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, width_hint, env, int_vars)?;
                        Some(self.add_binary(CellKind::Or, a, b, None))
                    }
                    BinaryOp::BitXor => {
                        let a = self.synth_expr_with_ints(lhs, width_hint, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, width_hint, env, int_vars)?;
                        Some(self.add_binary(CellKind::Xor, a, b, None))
                    }
                    BinaryOp::BitXnor => {
                        let a = self.synth_expr_with_ints(lhs, width_hint, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, width_hint, env, int_vars)?;
                        Some(self.add_binary(CellKind::Xnor, a, b, None))
                    }
                    BinaryOp::Add => {
                        let a = self.synth_expr_with_ints(lhs, None, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, None, env, int_vars)?;
                        let w = self
                            .net_width(a)
                            .max(self.net_width(b))
                            .max(width_hint.unwrap_or(1));
                        let a_fit = self.resize_net(a, w);
                        let b_fit = self.resize_net(b, w);
                        Some(self.synth_add(a_fit, b_fit))
                    }
                    BinaryOp::Sub => {
                        let a = self.synth_expr_with_ints(lhs, None, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, None, env, int_vars)?;
                        let w = self
                            .net_width(a)
                            .max(self.net_width(b))
                            .max(width_hint.unwrap_or(1));
                        let a_fit = self.resize_net(a, w);
                        let b_fit = self.resize_net(b, w);
                        Some(self.synth_sub(a_fit, b_fit).0)
                    }
                    BinaryOp::Mul => {
                        let a = self.synth_expr_with_ints(lhs, None, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, None, env, int_vars)?;
                        let w = self
                            .net_width(a)
                            .max(self.net_width(b))
                            .max(width_hint.unwrap_or(1));
                        let a_fit = self.resize_net(a, w);
                        let b_fit = self.resize_net(b, w);
                        Some(self.add_binary(CellKind::Mul, a_fit, b_fit, None))
                    }
                    BinaryOp::Div | BinaryOp::Mod if !self.options.lower_arithmetic_to_gates => {
                        let signed = self.expr_is_signed(lhs) && self.expr_is_signed(rhs);
                        let a = self.synth_expr_with_ints(lhs, None, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, None, env, int_vars)?;
                        let w = self
                            .net_width(a)
                            .max(self.net_width(b))
                            .max(width_hint.unwrap_or(1));
                        let (a, b) = if signed {
                            (self.sign_extend_net(a, w), self.sign_extend_net(b, w))
                        } else {
                            (self.resize_net(a, w), self.resize_net(b, w))
                        };
                        let kind = match (op, signed) {
                            (BinaryOp::Div, false) => CellKind::DivU,
                            (BinaryOp::Div, true) => CellKind::Div,
                            (_, false) => CellKind::RemU,
                            (_, true) => CellKind::Rem,
                        };
                        Some(self.add_binary(kind, a, b, None))
                    }
                    BinaryOp::Div | BinaryOp::Mod => {
                        self.diagnostics.push(
                            Diagnostic::error(
                                SourceKind::Verilog,
                                "HDL-E208",
                                "Dynamic `/` and `%` operators are only synthesizable for compile-time constants or powers of two",
                            )
                            .with_span(expr.span)
                            .with_hint("Use right shift `>>` for power-of-two division or bit masking `&` for modulo. Division is word-level only: disable gate lowering (`lower_arithmetic_to_gates: false`) to use `/` and `%`."),
                        );
                        None
                    }
                    BinaryOp::Shl | BinaryOp::Ashl => {
                        let a = self.synth_expr_with_ints(lhs, width_hint, env, int_vars)?;
                        if let Some(k) = eval_const_i64(rhs, &merged_params) {
                            Some(self.synth_const_shl(a, k.max(0) as usize))
                        } else {
                            let b = self.synth_expr_with_ints(rhs, None, env, int_vars)?;
                            Some(self.synth_var_shift(a, b, ShiftDir::Left))
                        }
                    }
                    BinaryOp::Shr | BinaryOp::Ashr => {
                        let a = self.synth_expr_with_ints(lhs, width_hint, env, int_vars)?;
                        let dir = if *op == BinaryOp::Ashr {
                            ShiftDir::ArithRight
                        } else {
                            ShiftDir::LogicalRight
                        };
                        if let Some(k) = eval_const_i64(rhs, &merged_params) {
                            Some(self.synth_const_shr(a, k.max(0) as usize, dir == ShiftDir::ArithRight))
                        } else {
                            let b = self.synth_expr_with_ints(rhs, None, env, int_vars)?;
                            Some(self.synth_var_shift(a, b, dir))
                        }
                    }
                    BinaryOp::Eq | BinaryOp::CaseEq => {
                        let a = self.synth_expr_with_ints(lhs, None, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, None, env, int_vars)?;
                        Some(self.synth_eq(a, b))
                    }
                    BinaryOp::Neq | BinaryOp::CaseNeq => {
                        let a = self.synth_expr_with_ints(lhs, None, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, None, env, int_vars)?;
                        let eq = self.synth_eq(a, b);
                        Some(self.add_unary(CellKind::Not, eq, None))
                    }
                    BinaryOp::Lt | BinaryOp::Ge | BinaryOp::Gt | BinaryOp::Le => {
                        let signed = self.expr_is_signed(lhs) && self.expr_is_signed(rhs);
                        let a = self.synth_expr_with_ints(lhs, None, env, int_vars)?;
                        let b = self.synth_expr_with_ints(rhs, None, env, int_vars)?;
                        // a > b is b < a; >= and <= are the negations of < and >.
                        let (x, y) = if matches!(op, BinaryOp::Lt | BinaryOp::Ge) { (a, b) } else { (b, a) };
                        let lt = self.synth_lt(x, y, signed);
                        Some(if matches!(op, BinaryOp::Lt | BinaryOp::Gt) {
                            lt
                        } else {
                            self.add_unary(CellKind::Not, lt, None)
                        })
                    }
                }
            }
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                // Tri-state buffer inference (`en ? data : 1'bz`)
                if is_all_high_z(else_expr) {
                    let c = self.synth_expr_with_ints(cond, Some(1), env, int_vars)?;
                    let d = self.synth_expr_with_ints(then_expr, width_hint, env, int_vars)?;
                    return Some(self.add_tribuf(d, c, None));
                }
                if is_all_high_z(then_expr) {
                    let c = self.synth_expr_with_ints(cond, Some(1), env, int_vars)?;
                    let c1 = self.as_1bit(c);
                    let not_c = self.add_unary(CellKind::Not, c1, None);
                    let d = self.synth_expr_with_ints(else_expr, width_hint, env, int_vars)?;
                    return Some(self.add_tribuf(d, not_c, None));
                }
                let c = self.synth_expr_with_ints(cond, Some(1), env, int_vars)?;
                let t = self.synth_expr_with_ints(then_expr, width_hint, env, int_vars)?;
                let e = self.synth_expr_with_ints(else_expr, width_hint, env, int_vars)?;
                Some(self.add_mux2(c, e, t))
            }
            ExprKind::Concat(elems) => {
                let mut nets = Vec::with_capacity(elems.len());
                for e in elems {
                    nets.push(self.synth_expr_with_ints(e, None, env, int_vars)?);
                }
                Some(self.add_concat(&nets))
            }
            ExprKind::Repeat { count, exprs } => {
                let Some(n) = eval_const_i64(count, &merged_params) else {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E209",
                            "Replication count in `{N{expr}}` must be a compile-time constant",
                        )
                        .with_span(count.span),
                    );
                    return None;
                };
                if n <= 0 {
                    return Some(self.add_const(LogicVec::zeros(1)));
                }
                let mut inner = Vec::with_capacity(exprs.len());
                for e in exprs {
                    inner.push(self.synth_expr_with_ints(e, None, env, int_vars)?);
                }
                let unit = self.add_concat(&inner);
                let repeated = vec![unit; n as usize];
                Some(self.add_concat(&repeated))
            }
            ExprKind::BitSelect { target, index } => {
                if let ExprKind::Ident(n) = &target.kind
                    && self.arrays.contains_key(n)
                {
                    return self.synth_array_read(n, index, env, int_vars, &merged_params);
                }
                let bus = self.synth_expr_with_ints(target, None, env, int_vars)?;
                if let Some(idx) = eval_const_i64(index, &merged_params)
                    && idx >= 0
                {
                    return Some(self.add_slice(bus, idx as usize, idx as usize));
                }
                // Dynamic bit-select -> binary MUX tree
                let idx_net = self.synth_expr_with_ints(index, None, env, int_vars)?;
                Some(self.synth_dynamic_bit_select(bus, idx_net))
            }
            ExprKind::PartSelect { target, msb, lsb } => {
                let bus = self.synth_expr_with_ints(target, None, env, int_vars)?;
                let (Some(hi), Some(lo)) = (
                    eval_const_i64(msb, &merged_params),
                    eval_const_i64(lsb, &merged_params),
                ) else {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E210",
                            "Part-select `[msb:lsb]` bounds must be compile-time constants",
                        )
                        .with_span(expr.span),
                    );
                    return None;
                };
                Some(self.add_slice(bus, hi.max(0) as usize, lo.max(0) as usize))
            }
            ExprKind::IndexedPartSelect {
                target,
                base,
                width,
                ascending,
            } => {
                let bus = self.synth_expr_with_ints(target, None, env, int_vars)?;
                let (Some(b), Some(w)) = (
                    eval_const_i64(base, &merged_params),
                    eval_const_i64(width, &merged_params),
                ) else {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E210",
                            "Indexed part-select bounds must be compile-time constants",
                        )
                        .with_span(expr.span),
                    );
                    return None;
                };
                let w = w.max(1) as usize;
                let (hi, lo) = if *ascending {
                    ((b + w as i64 - 1).max(0) as usize, b.max(0) as usize)
                } else {
                    (b.max(0) as usize, (b - w as i64 + 1).max(0) as usize)
                };
                Some(self.add_slice(bus, hi, lo))
            }
        }
    }

    // -------------------------------------------------------------------------
    // Gate-level arithmetic, comparator, and shifter builders
    // -------------------------------------------------------------------------

    /// Synthesize `a + b` (equal widths) as a ripple-carry adder (or `CellKind::Add`).
    fn synth_add(&mut self, a: NetId, b: NetId) -> NetId {
        if !self.options.lower_arithmetic_to_gates {
            return self.add_binary(CellKind::Add, a, b, None);
        }
        let w = self.net_width(a);
        if w == 1 {
            return self.add_binary(CellKind::Xor, a, b, None);
        }
        let a_bits = self.split_all_bits(a);
        let b_bits = self.split_all_bits(b);
        let mut sum_bits = Vec::with_capacity(w);
        let mut carry = None;

        for i in 0..w {
            let ai = a_bits[i];
            let bi = b_bits[i];
            if let Some(cin) = carry {
                // Full adder
                let p = self.add_binary(CellKind::Xor, ai, bi, None);
                let s = self.add_binary(CellKind::Xor, p, cin, None);
                sum_bits.push(s);
                if i + 1 < w {
                    let g = self.add_binary(CellKind::And, ai, bi, None);
                    let cp = self.add_binary(CellKind::And, p, cin, None);
                    carry = Some(self.add_binary(CellKind::Or, g, cp, None));
                }
            } else {
                // Bit 0 half adder (cin = 0)
                let s = self.add_binary(CellKind::Xor, ai, bi, None);
                sum_bits.push(s);
                carry = Some(self.add_binary(CellKind::And, ai, bi, None));
            }
        }
        sum_bits.reverse(); // MSB-first
        self.add_concat(&sum_bits)
    }

    /// Synthesize `a - b` (equal widths) as a two's-complement ripple-carry subtractor
    /// (`a + ~b + 1`), returning `(diff, carry_out)` where `carry_out == 1` iff `a >= b` (unsigned).
    fn synth_sub(&mut self, a: NetId, b: NetId) -> (NetId, NetId) {
        let w = self.net_width(a).max(self.net_width(b));
        let a_fit = self.resize_net(a, w);
        let b_fit = self.resize_net(b, w);

        if !self.options.lower_arithmetic_to_gates {
            let diff = self.add_binary(CellKind::Sub, a_fit, b_fit, None);
            let lt = self.add_binary(CellKind::Ltu, a_fit, b_fit, None);
            let cout = self.add_unary(CellKind::Not, lt, None);
            return (diff, cout);
        }

        let b_inv = self.add_unary(CellKind::Not, b_fit, None);
        let a_bits = self.split_all_bits(a_fit);
        let bi_bits = self.split_all_bits(b_inv);
        let mut diff_bits = Vec::with_capacity(w);

        // Bit 0 with cin = 1: s0 = ~(a0 ^ ~b0), c1 = a0 | ~b0
        let p0 = self.add_binary(CellKind::Xor, a_bits[0], bi_bits[0], None);
        let s0 = self.add_unary(CellKind::Not, p0, None);
        diff_bits.push(s0);
        let mut carry = self.add_binary(CellKind::Or, a_bits[0], bi_bits[0], None);

        for i in 1..w {
            let ai = a_bits[i];
            let bi = bi_bits[i];
            let p = self.add_binary(CellKind::Xor, ai, bi, None);
            let s = self.add_binary(CellKind::Xor, p, carry, None);
            diff_bits.push(s);
            let g = self.add_binary(CellKind::And, ai, bi, None);
            let cp = self.add_binary(CellKind::And, p, carry, None);
            carry = self.add_binary(CellKind::Or, g, cp, None);
        }

        diff_bits.reverse();
        let diff = self.add_concat(&diff_bits);
        (diff, carry)
    }

    fn synth_eq(&mut self, a: NetId, b: NetId) -> NetId {
        let w = self.net_width(a).max(self.net_width(b));
        let a_fit = self.resize_net(a, w);
        let b_fit = self.resize_net(b, w);
        if !self.options.lower_arithmetic_to_gates {
            return self.add_binary(CellKind::Eq, a_fit, b_fit, None);
        }
        if w == 1 {
            return self.add_binary(CellKind::Xnor, a_fit, b_fit, None);
        }
        let xnor = self.add_binary(CellKind::Xnor, a_fit, b_fit, None);
        self.reduce_bits(CellKind::And, xnor)
    }

    /// `a < b`; signed (both operands sign-extended to a common width) when `signed`.
    fn synth_lt(&mut self, a: NetId, b: NetId, signed: bool) -> NetId {
        if !signed {
            return self.synth_ltu(a, b);
        }
        let w = self.net_width(a).max(self.net_width(b));
        let a = self.sign_extend_net(a, w);
        let b = self.sign_extend_net(b, w);
        if !self.options.lower_arithmetic_to_gates {
            return self.add_binary(CellKind::Lt, a, b, None);
        }
        // Flipping both sign bits maps signed order onto unsigned order.
        let mut msb = LogicVec::zeros(w);
        msb.set(w - 1, LogicBit::One);
        let msb = self.add_const(msb);
        let a = self.add_binary(CellKind::Xor, a, msb, None);
        let b = self.add_binary(CellKind::Xor, b, msb, None);
        self.synth_ltu(a, b)
    }

    fn synth_ltu(&mut self, a: NetId, b: NetId) -> NetId {
        let w = self.net_width(a).max(self.net_width(b));
        let a_fit = self.resize_net(a, w);
        let b_fit = self.resize_net(b, w);
        if !self.options.lower_arithmetic_to_gates {
            return self.add_binary(CellKind::Ltu, a_fit, b_fit, None);
        }
        let (_, cout) = self.synth_sub(a_fit, b_fit);
        // Unsigned a < b iff borrow occurred (cout == 0)
        self.add_unary(CellKind::Not, cout, None)
    }

    fn synth_const_shl(&mut self, a: NetId, amount: usize) -> NetId {
        let w = self.net_width(a);
        if amount == 0 {
            return a;
        }
        if amount >= w {
            return self.add_const(LogicVec::zeros(w));
        }
        let hi_part = self.add_slice(a, w - amount - 1, 0);
        let zeros = self.add_const(LogicVec::zeros(amount));
        self.add_concat(&[hi_part, zeros])
    }

    fn synth_const_shr(&mut self, a: NetId, amount: usize, arith: bool) -> NetId {
        let w = self.net_width(a);
        if amount == 0 {
            return a;
        }
        if amount >= w {
            if arith {
                let sign = self.add_slice(a, w - 1, w - 1);
                let fill = vec![sign; w];
                return self.add_concat(&fill);
            } else {
                return self.add_const(LogicVec::zeros(w));
            }
        }
        let lo_part = self.add_slice(a, w - 1, amount);
        if arith {
            let sign = self.add_slice(a, w - 1, w - 1);
            let mut parts = vec![sign; amount];
            parts.push(lo_part);
            self.add_concat(&parts)
        } else {
            let zeros = self.add_const(LogicVec::zeros(amount));
            self.add_concat(&[zeros, lo_part])
        }
    }

    fn synth_var_shift(&mut self, a: NetId, sh: NetId, dir: ShiftDir) -> NetId {
        if !self.options.lower_arithmetic_to_gates {
            let kind = match dir {
                ShiftDir::Left => CellKind::Shl,
                ShiftDir::LogicalRight => CellKind::Shr,
                ShiftDir::ArithRight => CellKind::Sar,
            };
            return self.add_binary(kind, a, sh, None);
        }
        let w = self.net_width(a);
        let sh_bits = self.split_all_bits(sh);
        let mut cur = a;
        for (bit_idx, &sbit) in sh_bits.iter().enumerate() {
            let step = 1usize.checked_shl(bit_idx as u32).unwrap_or(w);
            let shifted = match dir {
                ShiftDir::Left => self.synth_const_shl(cur, step),
                ShiftDir::LogicalRight => self.synth_const_shr(cur, step, false),
                ShiftDir::ArithRight => self.synth_const_shr(cur, step, true),
            };
            cur = self.add_mux2(sbit, cur, shifted);
            if step >= w {
                break;
            }
        }
        cur
    }

    fn synth_dynamic_bit_select(&mut self, bus: NetId, idx: NetId) -> NetId {
        let bits = self.split_all_bits(bus);
        let idx_bits = self.split_all_bits(idx);
        let mut layer = bits;
        for &sel in &idx_bits {
            if layer.len() <= 1 {
                break;
            }
            let mut next = Vec::with_capacity(layer.len().div_ceil(2));
            let mut iter = layer.into_iter();
            while let Some(b0) = iter.next() {
                let b1 = iter
                    .next()
                    .unwrap_or_else(|| self.add_const(LogicVec::zeros(1)));
                next.push(self.add_mux2(sel, b0, b1));
            }
            layer = next;
        }
        layer[0]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShiftDir {
    Left,
    LogicalRight,
    ArithRight,
}

fn cell_prefix(kind: &CellKind) -> &'static str {
    match kind {
        CellKind::Nand => "nand",
        CellKind::And => "and",
        CellKind::Or => "or",
        CellKind::Nor => "nor",
        CellKind::Xor => "xor",
        CellKind::Xnor => "xnor",
        CellKind::Not => "not",
        CellKind::Buf => "buf",
        CellKind::Add => "add",
        CellKind::Sub => "sub",
        CellKind::Mul => "mul",
        CellKind::Div => "div",
        CellKind::DivU => "divu",
        CellKind::Rem => "rem",
        CellKind::RemU => "remu",
        CellKind::Shl => "shl",
        CellKind::Shr => "shr",
        CellKind::Sar => "sar",
        CellKind::Eq => "eq",
        CellKind::Lt => "lt",
        CellKind::Ltu => "ltu",
        _ => "cell",
    }
}

fn bits_needed(max_val: usize) -> usize {
    if max_val == 0 {
        1
    } else {
        (usize::BITS - max_val.leading_zeros()) as usize
    }
}

/// Source span of a procedural statement.
fn stmt_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::Block { span, .. }
        | Stmt::Assign { span, .. }
        | Stmt::If { span, .. }
        | Stmt::Case { span, .. }
        | Stmt::For { span, .. } => *span,
        Stmt::Empty(span) => *span,
    }
}

fn is_all_high_z(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::Number(lit) if lit.value.bits_lsb().iter().all(|&b| b == LogicBit::Z))
}

fn expr_as_lvalue(expr: &Expr) -> Option<LValue> {
    match &expr.kind {
        ExprKind::Ident(n) => Some(LValue::Ident(n.clone(), expr.span)),
        ExprKind::BitSelect { target, index } => {
            if let ExprKind::Ident(n) = &target.kind {
                Some(LValue::BitSelect {
                    name: n.clone(),
                    index: index.clone(),
                    span: expr.span,
                })
            } else {
                None
            }
        }
        ExprKind::PartSelect { target, msb, lsb } => {
            if let ExprKind::Ident(n) = &target.kind {
                Some(LValue::PartSelect {
                    name: n.clone(),
                    msb: msb.clone(),
                    lsb: lsb.clone(),
                    span: expr.span,
                })
            } else {
                None
            }
        }
        ExprKind::Concat(parts) => {
            let mut out = Vec::new();
            for p in parts {
                out.push(expr_as_lvalue(p)?);
            }
            Some(LValue::Concat(out, expr.span))
        }
        _ => None,
    }
}

fn collect_stmt_targets(stmt: &Stmt, out: &mut Vec<String>) {
    match stmt {
        Stmt::Empty(_) => {}
        Stmt::Block { stmts, .. } => {
            for s in stmts {
                collect_stmt_targets(s, out);
            }
        }
        Stmt::Assign { lhs, .. } => lhs.target_names(out),
        Stmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            collect_stmt_targets(then_branch, out);
            if let Some(eb) = else_branch {
                collect_stmt_targets(eb, out);
            }
        }
        Stmt::Case { items, default, .. } => {
            for item in items {
                collect_stmt_targets(&item.stmt, out);
            }
            if let Some(def) = default {
                collect_stmt_targets(def, out);
            }
        }
        Stmt::For { body, .. } => collect_stmt_targets(body, out),
    }
}

fn unwrap_single_block(stmt: &Stmt) -> &Stmt {
    match stmt {
        Stmt::Block { stmts, .. } if stmts.len() == 1 => unwrap_single_block(&stmts[0]),
        other => other,
    }
}

fn cond_matches_reset(cond: &Expr, rst_name: &str, active_low: bool) -> bool {
    if !active_low {
        match &cond.kind {
            ExprKind::Ident(n) => n == rst_name,
            ExprKind::Binary {
                op: BinaryOp::Eq | BinaryOp::CaseEq,
                lhs,
                rhs,
            } => {
                (matches!(&lhs.kind, ExprKind::Ident(n) if n == rst_name)
                    && matches!(&rhs.kind, ExprKind::Number(l) if l.value.to_u64() == Some(1)))
                    || (matches!(&rhs.kind, ExprKind::Ident(n) if n == rst_name)
                        && matches!(&lhs.kind, ExprKind::Number(l) if l.value.to_u64() == Some(1)))
            }
            _ => false,
        }
    } else {
        match &cond.kind {
            ExprKind::Unary {
                op: UnaryOp::LogNot | UnaryOp::BitNot,
                operand,
            } => matches!(&operand.kind, ExprKind::Ident(n) if n == rst_name),
            ExprKind::Binary {
                op: BinaryOp::Eq | BinaryOp::CaseEq,
                lhs,
                rhs,
            } => {
                (matches!(&lhs.kind, ExprKind::Ident(n) if n == rst_name)
                    && matches!(&rhs.kind, ExprKind::Number(l) if l.value.to_u64() == Some(0)))
                    || (matches!(&rhs.kind, ExprKind::Ident(n) if n == rst_name)
                        && matches!(&lhs.kind, ExprKind::Number(l) if l.value.to_u64() == Some(0)))
            }
            _ => false,
        }
    }
}

fn extract_const_reset_values(
    stmt: &Stmt,
    params: &HashMap<String, i64>,
    signals: &BTreeMap<String, NetId>,
    netlist: &Netlist,
    out: &mut BTreeMap<String, LogicVec>,
) {
    match stmt {
        Stmt::Block { stmts, .. } => {
            for s in stmts {
                extract_const_reset_values(s, params, signals, netlist, out);
            }
        }
        Stmt::Assign {
            lhs: LValue::Ident(name, _),
            rhs,
            ..
        } => {
            if let Some(&net_id) = signals.get(name) {
                let w = netlist.net(net_id).map(|n| n.width).unwrap_or(1);
                if let Some(val) = eval_const_i64(rhs, params) {
                    out.insert(name.clone(), LogicVec::from_i64(val, w));
                } else if let ExprKind::Number(lit) = &rhs.kind {
                    out.insert(name.clone(), lit.value.resize_zero(w));
                }
            }
        }
        _ => {}
    }
}
