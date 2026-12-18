//! RV32IM reference model. Compared in lockstep against the player's CPU (the test kit), and
//! run in its place only in the app's opt-in Turbo mode, after that CPU passed the kit.
//!
//! Memory access goes through `read32`/`write32` on the aligned word with a byte mask, exactly
//! as a player CPU must. Misaligned halfword/word accesses are not supported: the low address
//! bits are ignored (the access is treated as aligned down to its natural size).

use crate::doom_machine::MemoryBus;

pub struct Rv32 {
    pub pc: u32,
    pub x: [u32; 32],
    pub retired: u64,
    #[cfg(test)]
    pub(crate) bug: Option<Bug>,
}

/// Deliberate model faults, to prove the test kit notices them.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum Bug {
    DivuByZero,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rv32Stop {
    Halted(u32),
    IllegalInstruction { pc: u32, word: u32 },
    MisalignedPc { pc: u32, target: u32 },
    Ecall { pc: u32 },
}

impl Default for Rv32 {
    fn default() -> Self {
        Self::new()
    }
}

impl Rv32 {
    pub fn new() -> Self {
        let mut x = [0; 32];
        x[2] = 0x0100_0000;
        Self {
            pc: 0,
            x,
            retired: 0,
            #[cfg(test)]
            bug: None,
        }
    }

    pub fn step<B: MemoryBus>(&mut self, bus: &mut B) -> Result<(), Rv32Stop> {
        let pc = self.pc;
        if pc & 3 != 0 {
            return Err(Rv32Stop::MisalignedPc { pc, target: pc });
        }
        let w = bus.read32(pc);
        let op = w & 0x7f;
        let rd = ((w >> 7) & 31) as usize;
        let f3 = (w >> 12) & 7;
        let f7 = w >> 25;
        let a = self.x[((w >> 15) & 31) as usize];
        let b = self.x[((w >> 20) & 31) as usize];
        let imm_i = ((w as i32) >> 20) as u32;
        let illegal = Rv32Stop::IllegalInstruction { pc, word: w };
        let mut next = pc.wrapping_add(4);
        let mut res: Option<u32> = None;

        match op {
            0x37 => res = Some(w & 0xffff_f000),
            0x17 => res = Some(pc.wrapping_add(w & 0xffff_f000)),
            0x6f => {
                let off = (((w as i32) >> 31) as u32) << 20
                    | (w & 0xff000)
                    | ((w >> 9) & 0x800)
                    | ((w >> 20) & 0x7fe);
                let target = pc.wrapping_add(off);
                if target & 3 != 0 {
                    return Err(Rv32Stop::MisalignedPc { pc, target });
                }
                res = Some(next);
                next = target;
            }
            0x67 if f3 == 0 => {
                let target = a.wrapping_add(imm_i) & !1;
                if target & 3 != 0 {
                    return Err(Rv32Stop::MisalignedPc { pc, target });
                }
                res = Some(next);
                next = target;
            }
            0x63 => {
                let off = (((w as i32) >> 31) as u32) << 12
                    | ((w << 4) & 0x800)
                    | ((w >> 20) & 0x7e0)
                    | ((w >> 7) & 0x1e);
                let take = match f3 {
                    0 => a == b,
                    1 => a != b,
                    4 => (a as i32) < (b as i32),
                    5 => (a as i32) >= (b as i32),
                    6 => a < b,
                    7 => a >= b,
                    _ => return Err(illegal),
                };
                if take {
                    let target = pc.wrapping_add(off);
                    if target & 3 != 0 {
                        return Err(Rv32Stop::MisalignedPc { pc, target });
                    }
                    next = target;
                }
            }
            0x03 => {
                let addr = a.wrapping_add(imm_i);
                let sh = (addr & 3) * 8;
                let word = bus.read32(addr & !3);
                res = Some(match f3 {
                    0 => ((word >> sh) as u8 as i8) as u32,
                    1 => ((word >> (sh & 16)) as u16 as i16) as u32,
                    2 => word,
                    4 => (word >> sh) & 0xff,
                    5 => (word >> (sh & 16)) & 0xffff,
                    _ => return Err(illegal),
                });
            }
            0x23 => {
                let off = (((w as i32) >> 25) as u32) << 5 | ((w >> 7) & 31);
                let addr = a.wrapping_add(off);
                let sh = addr & 3;
                match f3 {
                    0 => bus.write32(addr & !3, b << (sh * 8), 1 << sh),
                    1 => bus.write32(addr & !3, b << ((sh & 2) * 8), 3 << (sh & 2)),
                    2 => bus.write32(addr & !3, b, 0xf),
                    _ => return Err(illegal),
                }
            }
            0x13 => {
                let sh = imm_i & 31;
                res = Some(match f3 {
                    0 => a.wrapping_add(imm_i),
                    2 => ((a as i32) < (imm_i as i32)) as u32,
                    3 => (a < imm_i) as u32,
                    4 => a ^ imm_i,
                    6 => a | imm_i,
                    7 => a & imm_i,
                    1 if f7 == 0 => a << sh,
                    5 if f7 == 0 => a >> sh,
                    5 if f7 == 0x20 => ((a as i32) >> sh) as u32,
                    _ => return Err(illegal),
                });
            }
            0x33 => {
                res = Some(match (f7, f3) {
                    (0, 0) => a.wrapping_add(b),
                    (0x20, 0) => a.wrapping_sub(b),
                    (0, 1) => a << (b & 31),
                    (0, 2) => ((a as i32) < (b as i32)) as u32,
                    (0, 3) => (a < b) as u32,
                    (0, 4) => a ^ b,
                    (0, 5) => a >> (b & 31),
                    (0x20, 5) => ((a as i32) >> (b & 31)) as u32,
                    (0, 6) => a | b,
                    (0, 7) => a & b,
                    (1, 0) => a.wrapping_mul(b),
                    (1, 1) => ((a as i32 as i64 * b as i32 as i64) >> 32) as u32,
                    (1, 2) => ((a as i32 as i64 * b as i64) >> 32) as u32,
                    (1, 3) => ((a as u64 * b as u64) >> 32) as u32,
                    (1, 4) => {
                        if b == 0 {
                            u32::MAX
                        } else {
                            (a as i32).wrapping_div(b as i32) as u32
                        }
                    }
                    (1, 5) => {
                        let q = a.checked_div(b).unwrap_or(u32::MAX);
                        #[cfg(test)]
                        let q = if b == 0 && matches!(self.bug, Some(Bug::DivuByZero)) { 0 } else { q };
                        q
                    }
                    (1, 6) => {
                        if b == 0 {
                            a
                        } else {
                            (a as i32).wrapping_rem(b as i32) as u32
                        }
                    }
                    (1, 7) => a.checked_rem(b).unwrap_or(a),
                    _ => return Err(illegal),
                });
            }
            0x0f if f3 == 0 => {}
            0x73 if w == 0x73 || w == 0x0010_0073 => return Err(Rv32Stop::Ecall { pc }),
            _ => return Err(illegal),
        }
        if let Some(v) = res
            && rd != 0
        {
            self.x[rd] = v;
        }
        self.pc = next;
        self.retired += 1;
        bus.tick();
        match bus.halted() {
            Some(code) => Err(Rv32Stop::Halted(code)),
            None => Ok(()),
        }
    }

    /// Runs up to `max` instructions; `None` if the budget ran out without stopping.
    pub fn run<B: MemoryBus>(&mut self, bus: &mut B, max: u64) -> Option<Rv32Stop> {
        for _ in 0..max {
            if let Err(s) = self.step(bus) {
                return Some(s);
            }
        }
        None
    }
}

pub fn disassemble(w: u32) -> String {
    let r = |s: u32| format!("x{}", (w >> s) & 31);
    let (rd, rs1, rs2) = (r(7), r(15), r(20));
    let f3 = (w >> 12) & 7;
    let f7 = w >> 25;
    let imm_i = (w as i32) >> 20;
    let imm_s = ((w as i32) >> 25) << 5 | ((w >> 7) & 31) as i32;
    let imm_b = ((w as i32) >> 31) << 12
        | ((w << 4) & 0x800) as i32
        | ((w >> 20) & 0x7e0) as i32
        | ((w >> 7) & 0x1e) as i32;
    let imm_j = ((w as i32) >> 31) << 20
        | (w & 0xff000) as i32
        | ((w >> 9) & 0x800) as i32
        | ((w >> 20) & 0x7fe) as i32;
    let bad = || format!(".word 0x{w:08x}");
    match w & 0x7f {
        0x37 => format!("lui {rd}, 0x{:x}", w >> 12),
        0x17 => format!("auipc {rd}, 0x{:x}", w >> 12),
        0x6f => format!("jal {rd}, {imm_j}"),
        0x67 if f3 == 0 => format!("jalr {rd}, {imm_i}({rs1})"),
        0x63 => match ["beq", "bne", "", "", "blt", "bge", "bltu", "bgeu"][f3 as usize] {
            "" => bad(),
            n => format!("{n} {rs1}, {rs2}, {imm_b}"),
        },
        0x03 => match ["lb", "lh", "lw", "", "lbu", "lhu", "", ""][f3 as usize] {
            "" => bad(),
            n => format!("{n} {rd}, {imm_i}({rs1})"),
        },
        0x23 => match ["sb", "sh", "sw"].get(f3 as usize) {
            Some(n) => format!("{n} {rs2}, {imm_s}({rs1})"),
            None => bad(),
        },
        0x13 => match f3 {
            1 if f7 == 0 => format!("slli {rd}, {rs1}, {}", imm_i & 31),
            5 if f7 == 0 => format!("srli {rd}, {rs1}, {}", imm_i & 31),
            5 if f7 == 0x20 => format!("srai {rd}, {rs1}, {}", imm_i & 31),
            0 | 2 | 3 | 4 | 6 | 7 => format!(
                "{} {rd}, {rs1}, {imm_i}",
                ["addi", "", "slti", "sltiu", "xori", "", "ori", "andi"][f3 as usize]
            ),
            _ => bad(),
        },
        0x33 => {
            let n = match (f7, f3) {
                (0, 0) => "add",
                (0x20, 0) => "sub",
                (0, 1) => "sll",
                (0, 2) => "slt",
                (0, 3) => "sltu",
                (0, 4) => "xor",
                (0, 5) => "srl",
                (0x20, 5) => "sra",
                (0, 6) => "or",
                (0, 7) => "and",
                (1, 0) => "mul",
                (1, 1) => "mulh",
                (1, 2) => "mulhsu",
                (1, 3) => "mulhu",
                (1, 4) => "div",
                (1, 5) => "divu",
                (1, 6) => "rem",
                (1, 7) => "remu",
                _ => return bad(),
            };
            format!("{n} {rd}, {rs1}, {rs2}")
        }
        0x0f if f3 == 0 => "fence".into(),
        0x73 if w == 0x73 => "ecall".into(),
        0x73 if w == 0x0010_0073 => "ebreak".into(),
        _ => bad(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doom_machine::{DoomMachine, HALT_ADDR};

    fn r(f7: u32, rs2: u32, rs1: u32, f3: u32, rd: u32) -> u32 {
        f7 << 25 | rs2 << 20 | rs1 << 15 | f3 << 12 | rd << 7 | 0x33
    }
    fn i(op: u32, imm: i32, rs1: u32, f3: u32, rd: u32) -> u32 {
        (imm as u32 & 0xfff) << 20 | rs1 << 15 | f3 << 12 | rd << 7 | op
    }
    fn addi(rd: u32, rs1: u32, imm: i32) -> u32 {
        i(0x13, imm, rs1, 0, rd)
    }
    fn s(imm: i32, rs2: u32, rs1: u32, f3: u32) -> u32 {
        let im = imm as u32 & 0xfff;
        (im >> 5) << 25 | rs2 << 20 | rs1 << 15 | f3 << 12 | (im & 31) << 7 | 0x23
    }
    fn b(imm: i32, rs2: u32, rs1: u32, f3: u32) -> u32 {
        let im = imm as u32;
        (im >> 12 & 1) << 31 | (im >> 5 & 0x3f) << 25 | rs2 << 20 | rs1 << 15 | f3 << 12
            | (im >> 1 & 0xf) << 8 | (im >> 11 & 1) << 7 | 0x63
    }
    fn jal(rd: u32, imm: i32) -> u32 {
        let im = imm as u32;
        (im >> 20 & 1) << 31 | (im >> 1 & 0x3ff) << 21 | (im >> 11 & 1) << 20
            | (im >> 12 & 0xff) << 12 | rd << 7 | 0x6f
    }
    fn lui(rd: u32, up: u32) -> u32 {
        up << 12 | rd << 7 | 0x37
    }

    fn run(prog: &[u32]) -> (Rv32, DoomMachine, Option<Rv32Stop>) {
        let bytes: Vec<u8> = prog.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut m = DoomMachine::new(&bytes);
        let mut c = Rv32::new();
        let stop = c.run(&mut m, prog.len() as u64);
        (c, m, stop)
    }

    #[test]
    fn addi_and_x0() {
        let (c, ..) = run(&[addi(1, 0, -5), addi(0, 0, 7), addi(2, 1, 3)]);
        assert_eq!(c.x[1], -5i32 as u32);
        assert_eq!(c.x[0], 0);
        assert_eq!(c.x[2], -2i32 as u32);
    }

    #[test]
    fn branches_and_jal() {
        // beq taken skips the 99; jal links pc+4 and skips the 98.
        let (c, ..) = run(&[addi(1, 0, 1), b(8, 1, 1, 0), addi(7, 0, 99), jal(3, 8), addi(7, 0, 98), addi(4, 0, 4)]);
        assert_eq!((c.x[7], c.x[3], c.x[4]), (0, 16, 4));
        // blt (signed) -1 < 1 taken
        let (c, ..) = run(&[addi(1, 0, -1), addi(5, 0, 1), b(8, 5, 1, 4), addi(3, 0, 5), addi(4, 0, 6)]);
        assert_eq!((c.x[3], c.x[4]), (0, 6));
        // bltu (unsigned) 0xFFFFFFFF < 1 not taken
        let (c, ..) = run(&[addi(1, 0, -1), addi(5, 0, 1), b(8, 5, 1, 6), addi(3, 0, 5), addi(4, 0, 6)]);
        assert_eq!((c.x[3], c.x[4]), (5, 6));
    }

    #[test]
    fn lb_lbu_lh_lhu_sign_extend() {
        let (c, ..) = run(&[
            lui(1, 0x1),
            lui(7, 0x80810),
            addi(7, 7, -0x7ff), // 0x8080F801
            s(0, 7, 1, 2),
            i(0x03, 3, 1, 0, 3), // lb  +3
            i(0x03, 3, 1, 4, 4), // lbu +3
            i(0x03, 2, 1, 1, 5), // lh  +2
            i(0x03, 2, 1, 5, 6), // lhu +2
        ]);
        assert_eq!(c.x[3], 0xffff_ff80);
        assert_eq!(c.x[4], 0x80);
        assert_eq!(c.x[5], 0xffff_8080);
        assert_eq!(c.x[6], 0x8080);
    }

    #[test]
    fn sb_sh_use_masks() {
        let (_, mut m, _) = run(&[
            lui(1, 0x1),
            lui(7, 0x11223),
            addi(7, 7, 0x344), // 0x11223344
            s(0, 7, 1, 2),     // sw
            addi(3, 0, 0xaa),
            s(1, 3, 1, 0),     // sb +1
            lui(4, 0xbbbbb),   // low half 0xb000
            s(2, 4, 1, 1),     // sh +2
        ]);
        assert_eq!(m.read32(0x1000), 0xb000_aa44);
    }

    #[test]
    fn mul_mulh_mulhsu_mulhu() {
        let (c, ..) = run(&[
            addi(1, 0, -2),
            addi(2, 0, 3),
            r(1, 2, 1, 0, 3), // mul   -6
            r(1, 2, 1, 1, 4), // mulh  -1
            r(1, 2, 1, 2, 5), // mulhsu -1
            r(1, 2, 1, 3, 6), // mulhu: 0xFFFFFFFE*3 >> 32 = 2
        ]);
        assert_eq!(c.x[3], -6i32 as u32);
        assert_eq!(c.x[4], u32::MAX);
        assert_eq!(c.x[5], u32::MAX);
        assert_eq!(c.x[6], 2);
    }

    #[test]
    fn div_rem_edge_cases() {
        let (c, ..) = run(&[
            lui(1, 0x80000),   // MIN
            addi(2, 0, -1),
            addi(3, 0, 0),
            addi(4, 0, 7),
            r(1, 2, 1, 4, 5),  // div MIN/-1 = MIN
            r(1, 2, 1, 6, 6),  // rem = 0
            r(1, 3, 4, 4, 7),  // div 7/0 = -1
            r(1, 3, 4, 5, 8),  // divu 7/0 = MAX
            r(1, 3, 4, 6, 9),  // rem 7%0 = 7
            r(1, 3, 4, 7, 10), // remu 7%0 = 7
        ]);
        assert_eq!(c.x[5], 0x8000_0000);
        assert_eq!(c.x[6], 0);
        assert_eq!(c.x[7], u32::MAX);
        assert_eq!(c.x[8], u32::MAX);
        assert_eq!((c.x[9], c.x[10]), (7, 7));
    }

    #[test]
    fn halt_and_stops() {
        let (c, _, stop) = run(&[lui(1, 0x30000), addi(2, 0, 3), s(0x14, 2, 1, 2), addi(3, 0, 1)]);
        assert_eq!(stop, Some(Rv32Stop::Halted(3)));
        assert_eq!(c.retired, 3);
        assert_eq!(HALT_ADDR, 0x3000_0014);
        let (_, _, stop) = run(&[0x73]);
        assert_eq!(stop, Some(Rv32Stop::Ecall { pc: 0 }));
        let (_, _, stop) = run(&[0xffff_ffff]);
        assert!(matches!(stop, Some(Rv32Stop::IllegalInstruction { pc: 0, .. })));
    }

    #[test]
    fn disassemble_names_instructions() {
        assert_eq!(disassemble(0x00a28293), "addi x5, x5, 10");
        assert_eq!(disassemble(r(0, 7, 6, 3, 5)), "sltu x5, x6, x7");
        assert_eq!(disassemble(s(8, 2, 1, 2)), "sw x2, 8(x1)");
    }

    #[test]
    fn disassemble_rejects_illegal_encodings() {
        // jalr with f3 != 0
        assert!(disassemble(i(0x67, 0, 1, 1, 2)).starts_with(".word "));
        // slli with non-zero f7
        assert!(disassemble((1 << 25) | (1 << 15) | (1 << 12) | (2 << 7) | 0x13).starts_with(".word "));
        // srli/srai with invalid f7
        assert!(disassemble((1 << 25) | (1 << 15) | (5 << 12) | (2 << 7) | 0x13).starts_with(".word "));
        // fence with f3 != 0
        assert!(disassemble((2 << 12) | 0x0f).starts_with(".word "));
    }

    #[test]
    fn misaligned_pc_and_branch_targets_trap() {
        // Direct misaligned PC does not silently align down.
        let mut m = DoomMachine::new(&[]);
        let mut c = Rv32::new();
        c.pc = 2;
        assert_eq!(c.step(&mut m), Err(Rv32Stop::MisalignedPc { pc: 2, target: 2 }));

        // Misaligned jal target traps without writing link register.
        let (c, _, stop) = run(&[jal(1, 2)]);
        assert_eq!(stop, Some(Rv32Stop::MisalignedPc { pc: 0, target: 2 }));
        assert_eq!(c.x[1], 0);
        assert_eq!(c.pc, 0);

        // jalr clears bit 0 (target 8 is aligned -> ok), but bit 1 set (target 6) traps.
        let (c, _, stop) = run(&[addi(2, 0, 9), i(0x67, 0, 2, 0, 1), addi(3, 0, 7)]);
        assert_eq!(stop, None);
        assert_eq!(c.x[1], 8);
        assert_eq!(c.x[3], 7);

        let (c, _, stop) = run(&[addi(2, 0, 6), i(0x67, 0, 2, 0, 1)]);
        assert_eq!(stop, Some(Rv32Stop::MisalignedPc { pc: 4, target: 6 }));
        assert_eq!(c.x[1], 0);

        // Untaken branch with misaligned target does not trap; taken branch does.
        let (c, _, stop) = run(&[addi(1, 0, 1), b(2, 0, 1, 0), addi(3, 0, 9)]);
        assert_eq!(stop, None);
        assert_eq!(c.x[3], 9);

        let (_, _, stop) = run(&[b(2, 0, 0, 0)]);
        assert_eq!(stop, Some(Rv32Stop::MisalignedPc { pc: 0, target: 2 }));
    }
}
