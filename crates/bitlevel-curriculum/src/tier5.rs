//! Tier 5: Assembly & High-Level Abstraction (`BL-16` ASM + Tiny-C Compiler)
//! (10 Core Spine + 3 Side-Quests + 1 Fast-Track Trial = 14 levels).

use crate::model::{
    four_hints, CpuProgramExpectation, LevelSpec, MedalThresholds, StarterTemplates, TechTreePos,
    VerificationSpec,
};
use bitlevel_core::{LevelId, LevelMode, LevelTrack, PortDef, TierId};
use std::collections::BTreeMap;

const TIER_X: f32 = 1840.0;

pub fn levels() -> Vec<LevelSpec> {
    vec![
        level_5_01_first_asm(),
        level_5_02_bit_fu(),
        level_5_03_stack_frames(),
        level_5_04_recursion(),
        level_5_05_sorting_arena(),
        level_5_06_polling_ringbuf(),
        level_5_07_tiny_c_control(),
        level_5_08_tiny_c_pointers_mmio(),
        level_5_09_hotspot_opt(),
        level_5_10_mini_os_boss(),
        side_5_s1_heap_allocator(),
        side_5_s2_multi_module_linker(),
        side_5_s3_dsp_fir(),
        trial_t5_skip(),
    ]
}

fn cpu_ports() -> Vec<PortDef> {
    vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("mmio_in", 16),
        PortDef::output("mmio_out", 16),
        PortDef::output("halted", 1),
    ]
}

fn reg_expect(
    name: &str,
    init_ram: &[(u16, u16)],
    exp_regs: &[(u8, u16)],
    exp_ram: &[(u16, u16)],
    exp_mmio: &[(u16, u16)],
    max_cycles: u64,
) -> CpuProgramExpectation {
    CpuProgramExpectation {
        name: name.into(),
        initial_ram: init_ram.iter().copied().collect(),
        initial_mmio: BTreeMap::new(),
        expected_regs: exp_regs.iter().copied().collect(),
        expected_ram: exp_ram.iter().copied().collect(),
        expected_mmio_writes: exp_mmio.to_vec(),
        max_cycles,
    }
}

fn level_5_01_first_asm() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.01"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Assembly,
        allowed_modes: vec![LevelMode::Assembly],
        title: "First Assembly (BL-16 Machine Code)".into(),
        subtitle: "Mnemonics, Labels & Live Hardware Tracing".into(),
        summary: "Write your first BL-16 assembly program summing an array in RAM and emitting the result to MMIO.".into(),
        lesson_markdown: "\
# Programming the Computer You Built

Every line of `BL-16` assembly translates 1-to-1 into the 16-bit machine words your Tier 4 decoder fetches:
- `addi r1, r0, 5` -> `0x1205`
- `load r2, 0(r1)` -> reads `RAM[r1 + 0]`
- `out  r3, 0(r0)` -> writes `r3` to MMIO output port `0xFF00`

## Your Task
Sum the 4 unsigned 16-bit words stored at `RAM[0x0010..0x0013]`, leave the total in `R1`, write it to MMIO port `0xFF00`, and `halt`."
            .into(),
        concepts: vec!["Assembly Language".into(), "Machine Code Encoding".into(), "Memory Indexing".into()],
        prerequisites: vec![LevelId::new("4.10")],
        unlocks_components: vec![],
        unlocks_tools: vec!["Bl16Assembler".into(), "LiveHardwareDebugger".into()],
        ports: cpu_ports(),
        hints: four_hints(
            ("Pointer Loop", "Keep `r2` as the base pointer (`0x0010`), `r3` as the remaining count (`4`), and `r1` as the accumulator (`0`)."),
            ("Flags Before Branch", "Execute `addi r3, r3, -1` followed by `sub r4, r3, r0` before `bne loop`."),
            ("Ghost Blueprint", "Init `r1=0, r2=0x10, r3=4`; loop: `load r4, 0(r2); add r1, r1, r4; addi r2, r2, 1; addi r3, r3, -1; bne loop`; `store r1 -> 0xFF00; halt`."),
            ("Worked Assembly", "Clean 10-instruction array sum.", Some("  addi r1, r0, 0\n  addi r2, r0, 16\n  addi r3, r0, 4\nloop:\n  load r4, 0(r2)\n  add  r1, r1, r4\n  addi r2, r2, 1\n  addi r3, r3, -1\n  sub  r5, r3, r0\n  bne  loop\n  halt\n")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect(
                "sum_4_words",
                &[(0x10, 10), (0x11, 20), (0x12, 30), (0x13, 40)],
                &[(1, 100)],
                &[],
                &[],
                120,
            )],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_asm: Some(
                "; Sum RAM[0x10..0x13] into R1 and halt\n  addi r1, r0, 0\n  addi r2, r0, 16\n  addi r3, r0, 4\nloop:\n  ; TODO: load, accumulate, increment pointer, decrement count\n  halt\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(36),
            par_code_words: Some(12),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 80.0),
        xp_reward: 170,
    }
}

fn level_5_02_bit_fu() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.02"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Assembly,
        allowed_modes: vec![LevelMode::Assembly],
        title: "Bit-Fu (Bitwise Algorithms & Parity)".into(),
        subtitle: "Masks, Shifts, Bit-Reversal & Endianness".into(),
        summary: "Reverse the lower 8 bits of `RAM[0x0010]` (MSB <-> LSB) and store the reversed byte in `R1`.".into(),
        lesson_markdown: "\
# Bit Manipulation on Bare Metal

Serial protocols constantly flip between **LSB-first** (UART) and **MSB-first** (SPI/I2C) bit order!

## Loop Algorithm (8 Iterations)
```text
out = 0; src = input_byte;
for (i = 0; i < 8; i++) {
  out = (out << 1) | (src & 1);
  src = src >> 1;
}
```
Notice how this software loop mirrors the Tier 2 shift register—and foreshadows `MOV ::` bit-reversal in Tier 6 `BitPIO`!"
            .into(),
        concepts: vec!["Bitwise Masking".into(), "Bit Reversal".into(), "MSB vs LSB Ordering".into()],
        prerequisites: vec![LevelId::new("5.01")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: cpu_ports(),
        hints: four_hints(
            ("Extract LSB", "`addi r5, r0, 1; and r4, r2, r5` isolates bit 0 of `r2`."),
            ("Shift Out Left, Src Right", "`shl r1, r1, r5; or r1, r1, r4; shr r2, r2, r5`."),
            ("Ghost Blueprint", "Load `r2 = RAM[0x10]`, `r1 = 0`, `r3 = 8`, `r5 = 1`; repeat shift-extract 8 times."),
            ("Worked Assembly", "8-bit reversal loop.", Some("  addi r2, r0, 16\n  load r2, 0(r2)\n  addi r1, r0, 0\n  addi r3, r0, 8\n  addi r5, r0, 1\nrev:\n  shl  r1, r1, r5\n  and  r4, r2, r5\n  or   r1, r1, r4\n  shr  r2, r2, r5\n  addi r3, r3, -1\n  sub  r4, r3, r0\n  bne  rev\n  halt\n")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![
                reg_expect("rev_0xB4", &[(0x10, 0xB4)], &[(1, 0x2D)], &[], &[], 120),
                reg_expect("rev_0x81", &[(0x10, 0x81)], &[(1, 0x81)], &[], &[], 120),
            ],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_asm: Some(
                "; Reverse lower 8 bits of RAM[0x10] into R1\n  addi r2, r0, 16\n  load r2, 0(r2)\n  addi r1, r0, 0\n  addi r3, r0, 8\n  ; TODO: shift and mask 8 times\n  halt\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(68),
            par_code_words: Some(15),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 200.0),
        xp_reward: 180,
    }
}

fn level_5_03_stack_frames() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.03"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Assembly,
        allowed_modes: vec![LevelMode::Assembly],
        title: "The Stack & Calling Conventions".into(),
        subtitle: "Prologue, Epilogue, SP (R6) & Link Register (R7)".into(),
        summary: "Implement nested subroutines saving `LR (R7)` on the descending stack without clobbering caller state.".into(),
        lesson_markdown: "\
# Calling Conventions & Stack Frames

On `BL-16`, `JAL r7, fn` jumps to `fn` and stores the return address in **Link Register `R7`**. If `fn` calls *another* subroutine `helper`, `helper`'s `JAL` will overwrite `R7` unless `fn` first pushes `R7` onto the **Stack (`R6 = SP`)**!

## Standard BL-16 Prologue / Epilogue
```asm
fn:
  addi r6, r6, -1    ; allocate 1 stack slot
  store r7, 0(r6)    ; save return address (LR)
  ...
  load r7, 0(r6)     ; restore LR
  addi r6, r6, 1     ; deallocate stack slot
  jalr r0, 0(r7)     ; return!
```
Verify `square_sum(a, b) = 2*a + 3*b` using two nested helper calls."
            .into(),
        concepts: vec!["Stack Frames".into(), "Calling Conventions".into(), "Subroutine Linkage".into()],
        prerequisites: vec![LevelId::new("5.02")],
        unlocks_components: vec![],
        unlocks_tools: vec!["StackFrameVisualizer".into()],
        ports: cpu_ports(),
        hints: four_hints(
            ("Initialize SP First", "Start `main` by setting `R6` (SP) to top of scratch RAM (e.g., `0x00F0`)."),
            ("Preserve `R7` Across Calls", "Any non-leaf function MUST push `R7` on entry and pop `R7` before `jalr r0, 0(r7)`."),
            ("Ghost Blueprint", "`main -> call compute -> call double_x -> return -> return -> halt` with `R1 = 2*a + 3*b`."),
            ("Worked Skeleton", "Save/restore `R7` around nested `JAL`.", Some("; Init SP = 0x00F0, compute 2*RAM[0x10] + 3*RAM[0x11] -> R1\n  addi r6, r0, 30\n  add  r6, r6, r6\n  ; call nested helper saving r7 on stack\n  halt\n")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect(
                "nested_call_5_7",
                &[(0x10, 5), (0x11, 7)],
                &[(1, 31)],
                &[],
                &[],
                200,
            )],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_asm: Some(
                "; Compute 2*RAM[0x10] + 3*RAM[0x11] into R1 using nested subroutines\n  addi r6, r0, 30\n  ; TODO: call outer_fn -> inner_fn preserving R7 on stack\n  halt\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(50),
            par_code_words: Some(26),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 320.0),
        xp_reward: 190,
    }
}

fn level_5_04_recursion() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.04"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Assembly,
        allowed_modes: vec![LevelMode::Assembly],
        title: "Recursion on Bare Metal (Fibonacci)".into(),
        subtitle: "Recursive Stack Activation Records & Base Cases".into(),
        summary: "Compute `fib(n)` recursively on `BL-16` by saving both `LR` and intermediate `n` / `fib(n-1)` on the stack.".into(),
        lesson_markdown: "\
# Recursion on Bare Metal

Recursion is not a magical high-level feature—it is simply a function pushing a fresh **activation record** (`LR`, local `n`, partial sum) onto the stack before calling itself!

## Contract
Read `n = RAM[0x0010]` (`0 <= n <= 10`), compute `fib(n)` (`fib(0)=0, fib(1)=1, fib(7)=13`), and halt with `R1 = fib(n)`."
            .into(),
        concepts: vec!["Activation Records".into(), "Recursion".into(), "Stack Discipline".into()],
        prerequisites: vec![LevelId::new("5.03")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: cpu_ports(),
        hints: four_hints(
            ("Base Case First", "If `n < 2`, return `n` immediately without pushing anything to the stack!"),
            ("3-Word Stack Frame", "Push `R7` (LR), `n`, and after computing `fib(n-1)`, save `fib(n-1)` before recursing on `n-2`."),
            ("Ghost Blueprint", "Frame: `[SP+0]=saved_val, [SP+1]=n, [SP+2]=LR`. Pop in exact reverse order."),
            ("Verify Base + Recursive Cases", "Test `fib(0)=0`, `fib(1)=1`, `fib(7)=13`.", Some("; Recursive fib(n): base case n < 2 returns n; else fib(n-1)+fib(n-2)")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![
                reg_expect("fib_7", &[(0x10, 7)], &[(1, 13)], &[], &[], 1500),
                reg_expect("fib_9", &[(0x10, 9)], &[(1, 34)], &[], &[], 4000),
            ],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_asm: Some(
                "; Recursive fib(RAM[0x10]) -> R1\n  addi r6, r0, 30\n  add  r6, r6, r6\n  addi r1, r0, 16\n  load r1, 0(r1)\n  jal  r7, fib\n  halt\nfib:\n  ; TODO: base case n < 2, else save frame & recurse\n  jalr r0, 0(r7)\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(600),
            par_code_words: Some(32),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 440.0),
        xp_reward: 210,
    }
}

fn level_5_05_sorting_arena() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.05"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Assembly,
        allowed_modes: vec![LevelMode::Assembly],
        title: "Algorithmic Arena: In-Place Sort".into(),
        subtitle: "Pointer Arithmetic, Swaps & Cycle Profiling".into(),
        summary: "Sort an array of 6 integers at `RAM[0x0020..0x0025]` in ascending order in-place under the Gold cycle par.".into(),
        lesson_markdown: "\
# In-Place Sorting & Cycle Profiling

Asymptotic Big-O matters, and on real hardware **constant factors** (memory loads, branch mispredicts, register spills) matter just as much!

## Your Task
Sort the 6 unsigned integers at `RAM[0x0020..0x0025]` in ascending order in-place (insertion sort or selection sort beats bubble sort cleanly on small arrays!)."
            .into(),
        concepts: vec!["In-Place Sorting".into(), "Pointer Arithmetic".into(), "Cycle Profiling".into()],
        prerequisites: vec![LevelId::new("5.04")],
        unlocks_components: vec![],
        unlocks_tools: vec!["CycleProfiler".into()],
        ports: cpu_ports(),
        hints: four_hints(
            ("Insertion Sort Shines Here", "For `N=6`, insertion sort keeps the key in a register and avoids redundant swaps."),
            ("Signed vs Unsigned Compare", "Use `slt` or `sub` + `blt`/`bge` consistently across every comparison."),
            ("Ghost Blueprint", "Outer loop `i = 1..5`; inner loop shifts elements `> key` right by 1 slot."),
            ("Verification Check", "`[42, 7, 19, 3, 25, 11]` must end as `[3, 7, 11, 19, 25, 42]` at `RAM[0x20..0x25]`.", Some("; Insertion sort in-place on RAM[0x20..0x25]")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect(
                "sort_6",
                &[(0x20, 42), (0x21, 7), (0x22, 19), (0x23, 3), (0x24, 25), (0x25, 11)],
                &[],
                &[(0x20, 3), (0x21, 7), (0x22, 11), (0x23, 19), (0x24, 25), (0x25, 42)],
                &[],
                600,
            )],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_asm: Some(
                "; Sort 6 integers at RAM[0x20..0x25] ascending in-place\n  addi r1, r0, 31\n  addi r1, r1, 1   ; r1 = 0x20\n  ; TODO: insertion / selection / bubble sort\n  halt\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(240),
            par_code_words: Some(36),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 560.0),
        xp_reward: 220,
    }
}

fn level_5_06_polling_ringbuf() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.06"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Assembly,
        allowed_modes: vec![LevelMode::Assembly],
        title: "Polling I/O & Software Ring Buffer".into(),
        subtitle: "MMIO Status Registers & Circular Queue Pointers".into(),
        summary: "Read incoming bytes from MMIO, buffer them in a power-of-two ring buffer (`idx & 7`), and echo uppercase ASCII.".into(),
        lesson_markdown: "\
# Software Ring Buffers & MMIO Polling

Embedded drivers buffer bursty serial I/O in a **power-of-two ring buffer** so wrap-around is a single bitwise `AND` (`ptr = (ptr + 1) & 7`) instead of expensive modulo division!

## Your Task
Transform each lowercase ASCII byte (`'a'..'z'`) read from `RAM[0x0010..0x0013]` into uppercase (`ch - 32`) via a ring buffer and store the result at `RAM[0x0020..0x0023]`."
            .into(),
        concepts: vec!["Ring Buffers".into(), "Bitmask Wrap-Around".into(), "ASCII / I/O Framing".into()],
        prerequisites: vec![LevelId::new("5.05")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: cpu_ports(),
        hints: four_hints(
            ("ASCII Case Bit", "Lowercase `'a'` (`0x61`) and uppercase `'A'` (`0x41`) differ by a single bit (`0x20` = 32)!"),
            ("Power-of-Two Wrap", "Mask index with `7` (`0b111`) using `and` for instant modulo-8 wrap."),
            ("Ghost Blueprint", "Read byte -> check `'a' <= c <= 'z'` -> clear bit 5 (`& ~0x20` or `- 32`) -> write destination."),
            ("Worked Check", "`\"bit!\"` (`0x62, 0x69, 0x74, 0x21`) becomes `\"BIT!\"` (`0x42, 0x49, 0x54, 0x21`).", Some("; Uppercase ASCII filter via circular buffer")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect(
                "uppercase_stream",
                &[(0x10, b'b' as u16), (0x11, b'i' as u16), (0x12, b't' as u16), (0x13, b'!' as u16)],
                &[],
                &[(0x20, b'B' as u16), (0x21, b'I' as u16), (0x22, b'T' as u16), (0x23, b'!' as u16)],
                &[],
                300,
            )],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_asm: Some(
                "; Convert lowercase ASCII in RAM[0x10..0x13] to uppercase at RAM[0x20..0x23]\n  ; TODO: loop 4 bytes, subtract 32 only for 'a'..'z'\n  halt\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(140),
            par_code_words: Some(28),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 680.0),
        xp_reward: 220,
    }
}

fn level_5_07_tiny_c_control() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.07"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::TinyC,
        allowed_modes: vec![LevelMode::TinyC, LevelMode::Assembly],
        title: "Inside the Compiler I: Tiny-C -> IR -> ASM".into(),
        subtitle: "Lowering Structured Loops & Conditionals to BL-16".into(),
        summary: "Write GCD (Euclid's algorithm) in Tiny-C and watch the compiler lower it live into 3-Address IR and BL-16 Assembly.".into(),
        lesson_markdown: "\
# Inside the Compiler: Tiny-C -> 3-Address IR -> BL-16 ASM

High-level languages are not magic—every `if`, `while`, and `return` compiles down to basic blocks, temporaries (`t0, t1`), and conditional branches on your `BL-16` CPU!

Click any line of your **Tiny-C** code in the split view to highlight the exact **Three-Address IR** and **BL-16 Assembly** instructions it emits.

## Your Task
Implement `gcd(a, b)` using subtraction-based Euclid's algorithm in Tiny-C (`while (a != b)`), returning `gcd(48, 18) == 6` in `R1`."
            .into(),
        concepts: vec!["Compiler Lowering".into(), "Three-Address IR".into(), "Control-Flow Graphs".into()],
        prerequisites: vec![LevelId::new("5.06")],
        unlocks_components: vec![],
        unlocks_tools: vec!["TinyCCompiler".into()],
        ports: cpu_ports(),
        hints: four_hints(
            ("Subtraction Euclid", "`while (a != b) { if (a > b) a = a - b; else b = b - a; } return a;`—no division hardware needed!"),
            ("Inspect the IR Panel", "Notice how `while` compiles into a loop header label, condition branch, body, and unconditional jump back."),
            ("Ghost Blueprint", "`int gcd(int a, int b)` called by `int main() { return gcd(48, 18); }`."),
            ("Complete Tiny-C", "Clean 10-line Tiny-C program.", Some("int gcd(int a, int b) {\n  while (a != b) {\n    if (a > b) {\n      a = a - b;\n    } else {\n      b = b - a;\n    }\n  }\n  return a;\n}\n\nint main() {\n  return gcd(48, 18);\n}\n")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect("gcd_48_18", &[], &[(1, 6)], &[], &[], 400)],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_tiny_c: Some(
                "int gcd(int a, int b) {\n  // TODO: subtraction-based Euclid's algorithm\n  return a;\n}\n\nint main() {\n  return gcd(48, 18);\n}\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(120),
            par_code_words: Some(40),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 800.0),
        xp_reward: 230,
    }
}

fn level_5_08_tiny_c_pointers_mmio() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.08"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::TinyC,
        allowed_modes: vec![LevelMode::TinyC],
        title: "Inside the Compiler II: Pointers & MMIO".into(),
        subtitle: "Dereferencing Addresses, Arrays & Packet Checksums".into(),
        summary: "Use Tiny-C pointers and arrays to compute an XOR-and-sum packet checksum from RAM and write it to MMIO.".into(),
        lesson_markdown: "\
# Pointers, Arrays & Memory-Mapped Peripherals in C

In C, a pointer is simply a **16-bit hardware address** held in a register:
- `int *mmio = 0xFF00; *mmio = checksum;` lowers directly to a `STORE` instruction targeting `0xFF00`!
- `arr[i]` lowers directly to `*(arr + i)` (`ADD` base + index, then `LOAD`).

## Your Task
Read 4 packet bytes from address `0x0010`, compute `checksum = (b0 ^ b1 ^ b2 ^ b3) + (b0 + b1 + b2 + b3)`, write it to `*mmio`, and return it in `R1`."
            .into(),
        concepts: vec!["Pointers & Dereferencing".into(), "Array Indexing Lowering".into(), "MMIO in C".into()],
        prerequisites: vec![LevelId::new("5.07")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: cpu_ports(),
        hints: four_hints(
            ("Pointer Traversal", "Set `int *buf = 16;` and iterate `i = 0..4` reading `buf[i]`."),
            ("Dual Accumulators", "Track `int xr = 0; int sm = 0;` inside the same loop."),
            ("Ghost Blueprint", "Loop 4 words: `xr = xr ^ v; sm = sm + v;`, return `xr + sm`."),
            ("Complete Tiny-C", "Clean pointer checksum.", Some("int main() {\n  int *buf = 16;\n  int xr = 0;\n  int sm = 0;\n  int i = 0;\n  while (i < 4) {\n    int v = buf[i];\n    xr = xr ^ v;\n    sm = sm + v;\n    i = i + 1;\n  }\n  return xr + sm;\n}\n")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect(
                "packet_checksum",
                &[(0x10, 0x12), (0x11, 0x34), (0x12, 0x56), (0x13, 0x78)],
                &[(1, (0x12 ^ 0x34 ^ 0x56 ^ 0x78) + (0x12 + 0x34 + 0x56 + 0x78))],
                &[],
                &[],
                400,
            )],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_tiny_c: Some(
                "int main() {\n  int *buf = 16;\n  // TODO: compute (xor_sum) + (arith_sum) of buf[0..3]\n  return 0;\n}\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(150),
            par_code_words: Some(48),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 920.0),
        xp_reward: 230,
    }
}

fn level_5_09_hotspot_opt() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.09"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Assembly,
        allowed_modes: vec![LevelMode::Assembly, LevelMode::TinyC],
        title: "Profile-Guided Hotspot Optimization".into(),
        subtitle: "Loop Unrolling, Strength Reduction & Register Allocation".into(),
        summary: "Take compiler-generated dot-product assembly and beat its cycle count by 2x via strength reduction and unrolling.".into(),
        lesson_markdown: "\
# Beating the Unoptimized Compiler

Unoptimized compilers spill locals to the stack and re-compute loop bounds every iteration. Using the **Cycle Profiler**, apply three classic systems optimizations:
1. **Register Promotion:** Keep accumulators strictly in `R1..R5` (zero stack traffic!).
2. **Strength Reduction:** Replace multiply-by-2 with `add x, x, x` or `shl`.
3. **Loop Unrolling:** Unroll a 4-element weighted sum (`w = [1, 2, 4, 8]`) to eliminate loop-branch overhead completely!"
            .into(),
        concepts: vec!["Loop Unrolling".into(), "Strength Reduction".into(), "Register Allocation".into()],
        prerequisites: vec![LevelId::new("5.08")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: cpu_ports(),
        hints: four_hints(
            ("Power-of-Two Weights", "Multiply by `1, 2, 4, 8` is just shifting left by `0, 1, 2, 3` (or repeated `add`)!"),
            ("Horner's Method!", "`v0 + 2*v1 + 4*v2 + 8*v3 = (((v3*2 + v2)*2 + v1)*2 + v0)`—just 3 doublings and 3 adds!"),
            ("Ghost Blueprint", "Load `v3, v2, v1, v0` from `RAM[0x13..0x10]` and apply Horner's scheme with zero branches!"),
            ("Optimal Branchless ASM", "11 instructions, 11 cycles!", Some("  addi r2, r0, 16\n  load r1, 3(r2)\n  add  r1, r1, r1\n  load r3, 2(r2)\n  add  r1, r1, r3\n  add  r1, r1, r1\n  load r3, 1(r2)\n  add  r1, r1, r3\n  add  r1, r1, r1\n  load r3, 0(r2)\n  add  r1, r1, r3\n  halt\n")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect(
                "weighted_sum",
                &[(0x10, 3), (0x11, 5), (0x12, 7), (0x13, 2)],
                &[(1, 3 + 2 * 5 + 4 * 7 + 8 * 2)],
                &[],
                &[],
                40,
            )],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_asm: Some(
                "; Compute RAM[0x10]*1 + RAM[0x11]*2 + RAM[0x12]*4 + RAM[0x13]*8 into R1\n; Beat 20 cycles using Horner's method & zero branches!\n  halt\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(16),
            par_code_words: Some(14),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1040.0),
        xp_reward: 240,
    }
}

fn level_5_10_mini_os_boss() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.10"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::TinyC,
        allowed_modes: vec![LevelMode::TinyC, LevelMode::Assembly],
        title: "Tier 5 Boss: Cooperative Mini-OS Scheduler".into(),
        subtitle: "Context Switching, Task Control Blocks & Console Dispatch".into(),
        summary: "Run two cooperating tasks (a counter task and a command-dispatch task) via round-robin yields to unlock Tier 6 ASIC Track.".into(),
        lesson_markdown: "\
# Tier 5 Boss: Cooperative Mini-OS Kernel

Even a tiny operating system does two magical things:
1. **Task Control Blocks (TCBs):** Maintain per-task state (`step`, `accum`, `status`) in RAM.
2. **Round-Robin Cooperative Scheduling:** Alternate between Task A (incrementing telemetry counter) and Task B (processing command opcodes in `RAM[0x0010..0x0013]`) until both complete cleanly.

Clearing this boss completes the general-purpose computing stack and unlocks **Tier 6: Protocol Emulator ASIC Track**!"
            .into(),
        concepts: vec!["Cooperative Scheduling".into(), "Task Control Blocks".into(), "OS Dispatch Loop".into()],
        prerequisites: vec![LevelId::new("5.09")],
        unlocks_components: vec![],
        unlocks_tools: vec!["Tier6Gate".into()],
        ports: cpu_ports(),
        hints: four_hints(
            ("Two Interleaved Tasks", "Task A runs 4 ticks adding `10` per tick (`40`); Task B processes 4 command values summing them into `RAM[0x0021]`."),
            ("Shared Kernel Loop", "Run `for tick in 0..4 { task_a_step(); task_b_step(tick); }` storing both task outputs in RAM."),
            ("Ghost Blueprint", "Write Task A final result (`40`) to `RAM[0x0020]`, Task B result (`cmd_sum`) to `RAM[0x0021]`, return `RAM[0x0020] + RAM[0x0021]` in `R1`."),
            ("Complete Tiny-C Kernel", "Clean round-robin dispatcher.", Some("int main() {\n  int *cmds = 16;\n  int *out = 32;\n  int task_a = 0;\n  int task_b = 0;\n  int tick = 0;\n  while (tick < 4) {\n    task_a = task_a + 10;\n    task_b = task_b + cmds[tick];\n    tick = tick + 1;\n  }\n  out[0] = task_a;\n  out[1] = task_b;\n  return task_a + task_b;\n}\n")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect(
                "coop_scheduler",
                &[(0x10, 1), (0x11, 2), (0x12, 3), (0x13, 4)],
                &[(1, 50)],
                &[(0x20, 40), (0x21, 10)],
                &[],
                500,
            )],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_tiny_c: Some(
                "int main() {\n  int *cmds = 16;\n  int *out = 32;\n  // TODO: interleave Task A (+10/tick) and Task B (sum cmds[tick]) for 4 ticks\n  return 0;\n}\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(220),
            par_code_words: Some(64),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1160.0),
        xp_reward: 380,
    }
}

fn side_5_s1_heap_allocator() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.S1"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::SideQuest,
        mode: LevelMode::TinyC,
        allowed_modes: vec![LevelMode::TinyC, LevelMode::Assembly],
        title: "Dynamic Heap Allocator (malloc/free)".into(),
        subtitle: "Block Headers, First-Fit Allocation & Coalescing".into(),
        summary: "Implement a minimal bump-and-free-list heap allocator over a 256-word arena in Tiny-C.".into(),
        lesson_markdown: "\
# Dynamic Memory Management (`malloc` / `free`)

Every dynamic heap allocator embeds a tiny **header word** before each payload block recording `(size | alloc_bit)`. Freeing adjacent blocks and **coalescing** them prevents external fragmentation!"
            .into(),
        concepts: vec!["Heap Allocation".into(), "Block Headers".into(), "Coalescing & Fragmentation".into()],
        prerequisites: vec![LevelId::new("5.08")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: cpu_ports(),
        hints: four_hints(
            ("Header Encoding", "Store `size` in upper bits and `bit 0 = allocated (1) / free (0)`."),
            ("First-Fit Walk", "Walk blocks by jumping `ptr = ptr + (header >> 1)` until finding a free block large enough."),
            ("Ghost Blueprint", "Allocate 2 blocks, free block 1, reallocate into block 1's exact address, return reused pointer."),
            ("Worked Check", "Verify that freeing and re-allocating reuses the freed address (`0x0041`) without growing the heap.", Some("// Arena at 0x0040: header word + payload")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect("heap_reuse", &[], &[(1, 0x0041)], &[], &[], 600)],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_tiny_c: Some(
                "int main() {\n  // TODO: allocate two blocks at arena 0x40, free first, re-allocate and return its address (0x41)\n  return 0;\n}\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(300),
            par_code_words: Some(72),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 920.0),
        xp_reward: 250,
    }
}

fn side_5_s2_multi_module_linker() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.S2"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::SideQuest,
        mode: LevelMode::Assembly,
        allowed_modes: vec![LevelMode::Assembly],
        title: "Relocation & Symbol Resolution".into(),
        subtitle: "How Assemblers & Linkers Patch Jump Targets".into(),
        summary: "Patch a relocatable PC-relative jump table in RAM simulating how a real linker resolves external symbols.".into(),
        lesson_markdown: "\
# Assemblers, Object Files & Linker Relocation

When two source files are compiled separately, the compiler emits placeholder `0` offsets plus a **relocation table**. The **linker** computes `offset = target_addr - (call_site + 1)` and patches the instruction word in memory!"
            .into(),
        concepts: vec!["Symbol Resolution".into(), "PC-Relative Relocation".into(), "Object Linking".into()],
        prerequisites: vec![LevelId::new("5.03")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: cpu_ports(),
        hints: four_hints(
            ("Relocation Math", "`offset9 = (target - (site + 1)) & 0x01FF`, ORed into the base `JAL` opcode `0x6E00`."),
            ("Mask to 9 Bits", "Mask signed offset to 9 bits so negative offsets don't corrupt the opcode field!"),
            ("Ghost Blueprint", "Read `site = RAM[0x10]`, `target = RAM[0x11]`, compute patched `JAL` word into `R1`."),
            ("Verification Example", "`site=4, target=12` -> `offset = 7` -> `0x6E07`.", Some("; Compute patched JAL R7 instruction word")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect(
                "reloc_jal",
                &[(0x10, 4), (0x11, 12)],
                &[(1, 0x6E07)],
                &[],
                &[],
                120,
            )],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_asm: Some(
                "; Patch JAL R7 opcode (0x6E00) using site=RAM[0x10], target=RAM[0x11] -> R1\n  halt\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(30),
            par_code_words: Some(16),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 320.0),
        xp_reward: 210,
    }
}

fn side_5_s3_dsp_fir() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("5.S3"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::SideQuest,
        mode: LevelMode::TinyC,
        allowed_modes: vec![LevelMode::TinyC, LevelMode::Assembly],
        title: "Fixed-Point Moving-Average DSP Filter".into(),
        subtitle: "Shift-Divide Filtering Without Floating-Point Hardware".into(),
        summary: "Smooth a 4-sample noisy sensor stream using a power-of-two fixed-point FIR filter (`>> 2`).".into(),
        lesson_markdown: "\
# Fixed-Point Signal Processing

Small microcontrollers and ASICs rarely afford floating-point units. A **4-tap boxcar FIR filter** averages 4 samples with pure integer addition and a right-shift by 2 (`(x0 + x1 + x2 + x3) >> 2`)!"
            .into(),
        concepts: vec!["Fixed-Point Arithmetic".into(), "FIR Filtering".into(), "Shift-Divide".into()],
        prerequisites: vec![LevelId::new("5.07")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: cpu_ports(),
        hints: four_hints(
            ("Boxcar Average", "Add 4 consecutive samples and shift right by 2 bits (`>> 2`)."),
            ("No Division Needed", "Dividing by `2^k` is a single `SHR` instruction."),
            ("Ghost Blueprint", "Read `buf[0..3]` from `0x10`, return `(buf[0]+buf[1]+buf[2]+buf[3]) >> 2`."),
            ("Complete Tiny-C", "4-tap fixed-point filter.", Some("int main() {\n  int *x = 16;\n  return (x[0] + x[1] + x[2] + x[3]) >> 2;\n}\n")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect(
                "fir_avg",
                &[(0x10, 100), (0x11, 120), (0x12, 80), (0x13, 140)],
                &[(1, 110)],
                &[],
                &[],
                120,
            )],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_tiny_c: Some(
                "int main() {\n  int *x = 16;\n  // TODO: 4-tap moving average using >> 2\n  return 0;\n}\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(45),
            par_code_words: Some(24),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 740.0),
        xp_reward: 200,
    }
}

fn trial_t5_skip() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("T5-SKIP"),
        tier: TierId::Tier5AssemblyC,
        track: LevelTrack::PlacementTrial,
        mode: LevelMode::FastTrackTrial,
        allowed_modes: vec![LevelMode::Assembly, LevelMode::TinyC],
        title: "Fast-Track Trial: Bit-Stream Parity & Checksum".into(),
        subtitle: "Skip Ahead Directly to Tier 6 (Protocol Emulator ASIC)".into(),
        summary: "Already comfortable with assembly and C? Compute a 4-byte XOR parity checksum on BL-16 to unlock Tier 6 immediately.".into(),
        lesson_markdown: "\
# Tier 5 Fast-Track Placement Trial

Compute the XOR checksum of `RAM[0x0010..0x0013]` in either **BL-16 Assembly** or **Tiny-C** and return the result in `R1`.

Passing immediately unlocks **Tier 6: Protocol Emulator ASIC Track** and all assembler/compiler tools!"
            .into(),
        concepts: vec!["Systems Programming".into(), "Bitwise Checksums".into(), "Assembly / C Fluency".into()],
        prerequisites: vec![LevelId::new("T4-SKIP")],
        unlocks_components: vec![],
        unlocks_tools: vec![
            "Bl16Assembler".into(),
            "LiveHardwareDebugger".into(),
            "StackFrameVisualizer".into(),
            "CycleProfiler".into(),
            "TinyCCompiler".into(),
            "Tier6Gate".into(),
        ],
        ports: cpu_ports(),
        hints: four_hints(
            ("XOR Reduction", "Initialize `acc = 0` and XOR each of the 4 words at `RAM[0x10..0x13]`."),
            ("Fastest Path", "In Tiny-C this is a 3-line function!"),
            ("Ghost Blueprint", "`int *p = 16; return p[0] ^ p[1] ^ p[2] ^ p[3];`"),
            ("Complete Tiny-C", "Verified 4-word XOR checksum.", Some("int main() {\n  int *p = 16;\n  return p[0] ^ p[1] ^ p[2] ^ p[3];\n}\n")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![reg_expect(
                "xor4",
                &[(0x10, 0xAA), (0x11, 0x55), (0x12, 0x0F), (0x13, 0x33)],
                &[(1, 0xAA ^ 0x55 ^ 0x0F ^ 0x33)],
                &[],
                &[],
                100,
            )],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_tiny_c: Some(
                "int main() {\n  int *p = 16;\n  // TODO: return XOR of p[0..3]\n  return 0;\n}\n"
                    .into(),
            ),
            starter_asm: Some(
                "; Return XOR of RAM[0x10..0x13] in R1\n  halt\n".into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cycles: Some(30),
            par_code_words: Some(20),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 20.0),
        xp_reward: 340,
    }
}
