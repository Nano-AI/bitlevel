//! Native computer around the player's CPU: RAM, cartridge ROM (WAD), framebuffer, console,
//! keyboard, timer, frame flip and halt. It only stores bytes and does I/O; it never executes code.

use std::collections::VecDeque;

pub trait MemoryBus {
    /// `addr` is word-aligned by the caller. No side effects.
    fn read32(&mut self, addr: u32) -> u32;
    /// Byte lanes: bit i of `mask` enables byte i.
    fn write32(&mut self, addr: u32, data: u32, mask: u8);
    /// Once per CPU cycle.
    fn tick(&mut self) {}
    fn halted(&self) -> Option<u32> {
        None
    }
}

pub const RAM_BYTES: usize = 16 << 20;
pub const ROM_BASE: u32 = 0x1000_0000;
pub const FB_BASE: u32 = 0x2000_0000;
const FB_LAST: u32 = FB_BASE + (FB_PIXELS as u32 - 1) * 4;
pub const CONSOLE_ADDR: u32 = 0x3000_0000;
pub const KEYBOARD_ADDR: u32 = 0x3000_0004;
pub const TIMER_MS_ADDR: u32 = 0x3000_0008;
pub const FRAME_FLIP_ADDR: u32 = 0x3000_000C;
pub const WAD_SIZE_ADDR: u32 = 0x3000_0010;
pub const HALT_ADDR: u32 = 0x3000_0014;
pub const NOMINAL_HZ: u64 = 1_000_000;
pub const FB_PIXELS: usize = 320 * 200;
const KEY_QUEUE_CAP: usize = 64;
const CONSOLE_KEEP: usize = 64 * 1024;

/// True when `bytes` starts with a Doom WAD header (`IWAD` or `PWAD`).
pub fn is_wad(bytes: &[u8]) -> bool {
    matches!(bytes.get(..4), Some(b"IWAD" | b"PWAD"))
}

pub struct DoomMachine {
    ram: Vec<u8>,
    wad: Vec<u8>,
    fb: Vec<u32>,
    console: String,
    keys: VecDeque<u32>,
    cycles: u64,
    frames: u64,
    unmapped: u64,
    halt: Option<u32>,
    nominal_hz: u64,
}

impl DoomMachine {
    pub fn new(program: &[u8]) -> Self {
        let mut ram = vec![0u8; RAM_BYTES];
        let n = program.len().min(RAM_BYTES);
        ram[..n].copy_from_slice(&program[..n]);
        Self {
            ram,
            wad: Vec::new(),
            fb: vec![0; FB_PIXELS],
            console: String::new(),
            keys: VecDeque::with_capacity(KEY_QUEUE_CAP + 1),
            cycles: 0,
            frames: 0,
            unmapped: 0,
            halt: None,
            nominal_hz: NOMINAL_HZ,
        }
    }

    /// Virtual clock for the timer (default [`NOMINAL_HZ`]); clamped to at least 1 kHz.
    pub fn set_nominal_hz(&mut self, hz: u64) {
        self.nominal_hz = hz.max(1000);
    }

    /// On error the previous WAD is kept.
    pub fn load_wad(&mut self, wad: Vec<u8>) -> Result<(), String> {
        if !is_wad(&wad) {
            return Err("not a WAD file (header must be IWAD or PWAD)".into());
        }
        self.wad = wad;
        Ok(())
    }

    pub fn push_key(&mut self, doom_key: u8, pressed: bool) {
        if self.keys.len() == KEY_QUEUE_CAP {
            self.keys.pop_front();
        }
        self.keys.push_back(doom_key as u32 | ((pressed as u32) << 8));
    }

    pub fn framebuffer(&self) -> &[u32] {
        &self.fb
    }
    pub fn frames(&self) -> u64 {
        self.frames
    }
    pub fn cycles(&self) -> u64 {
        self.cycles
    }
    pub fn unmapped_writes(&self) -> u64 {
        self.unmapped
    }

    /// Last 64 KB of console output.
    pub fn console(&self) -> &str {
        let mut start = self.console.len().saturating_sub(CONSOLE_KEEP);
        while !self.console.is_char_boundary(start) {
            start += 1;
        }
        &self.console[start..]
    }

    fn console_put(&mut self, b: u8) {
        self.console.push(if b < 0x80 { b as char } else { '\u{FFFD}' });
        // ponytail: amortised trim at 2x so each byte isn't an O(n) memmove.
        if self.console.len() >= 2 * CONSOLE_KEEP {
            let mut cut = self.console.len() - CONSOLE_KEEP;
            while !self.console.is_char_boundary(cut) {
                cut += 1;
            }
            self.console.drain(..cut);
        }
    }
}

impl MemoryBus for DoomMachine {
    fn read32(&mut self, addr: u32) -> u32 {
        let addr = addr & !3; // never panic on a misaligned address
        let a = addr as usize;
        match addr {
            0..=0x00FF_FFFF => u32::from_le_bytes(self.ram[a..a + 4].try_into().unwrap()),
            ROM_BASE..=0x1FFF_FFFF => {
                let o = a - ROM_BASE as usize;
                let mut b = [0u8; 4];
                for (i, v) in b.iter_mut().enumerate() {
                    *v = self.wad.get(o + i).copied().unwrap_or(0);
                }
                u32::from_le_bytes(b)
            }
            FB_BASE..=FB_LAST => self.fb[(a - FB_BASE as usize) / 4],
            KEYBOARD_ADDR => self.keys.front().copied().unwrap_or(0),
            TIMER_MS_ADDR => (self.cycles / (self.nominal_hz / 1000)) as u32,
            WAD_SIZE_ADDR => self.wad.len() as u32,
            _ => 0,
        }
    }

    fn write32(&mut self, addr: u32, data: u32, mask: u8) {
        let a = (addr & !3) as usize;
        let bytes = data.to_le_bytes();
        match addr & !3 {
            0..=0x00FF_FFFF => {
                for i in 0..4 {
                    if mask >> i & 1 != 0 {
                        self.ram[a + i] = bytes[i];
                    }
                }
            }
            x @ FB_BASE..=FB_LAST => {
                let px = &mut self.fb[((x - FB_BASE) / 4) as usize];
                let mut b = px.to_le_bytes();
                for i in 0..4 {
                    if mask >> i & 1 != 0 {
                        b[i] = bytes[i];
                    }
                }
                *px = u32::from_le_bytes(b);
            }
            CONSOLE_ADDR if mask & 1 != 0 => self.console_put(bytes[0]),
            KEYBOARD_ADDR => {
                self.keys.pop_front();
            }
            FRAME_FLIP_ADDR => self.frames += 1,
            HALT_ADDR => self.halt = Some(data),
            _ => self.unmapped += 1,
        }
    }

    fn tick(&mut self) {
        self.cycles += 1;
    }

    fn halted(&self) -> Option<u32> {
        self.halt
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> DoomMachine {
        DoomMachine::new(&[])
    }

    #[test]
    fn byte_lanes_write_only_masked_bytes() {
        let mut m = m();
        m.write32(0x100, 0xAABB_CCDD, 0b1111);
        m.write32(0x100, 0x1122_3344, 0b0101);
        assert_eq!(m.read32(0x100), 0xAA22_CC44);
        m.write32(FB_BASE + 8, 0x00FF_0000, 0b1111);
        m.write32(FB_BASE + 8, 0x0000_00FF, 0b0001);
        assert_eq!(m.framebuffer()[2], 0x00FF_00FF);
    }

    #[test]
    fn framebuffer_last_pixel_is_mapped() {
        let mut m = m();
        let last = FB_BASE + 4 * (FB_PIXELS as u32 - 1);
        assert_eq!(last, 0x2003_E7FC);
        m.write32(last, 0xDEAD_BEEF, 0xF);
        assert_eq!(m.read32(last), 0xDEAD_BEEF);
        assert_eq!(m.framebuffer()[FB_PIXELS - 1], 0xDEAD_BEEF);
        assert_eq!(m.unmapped_writes(), 0);
        m.write32(last + 4, 1, 0xF);
        assert_eq!(m.unmapped_writes(), 1);
        assert_eq!(m.read32(last + 4), 0);
    }

    #[test]
    fn console_collects_bytes() {
        let mut m = m();
        for b in b"hi" {
            m.write32(CONSOLE_ADDR, *b as u32, 1);
        }
        assert_eq!(m.console(), "hi");
        for _ in 0..300_000 {
            m.write32(CONSOLE_ADDR, b'x' as u32, 1);
        }
        for b in b"END-MARKER" {
            m.write32(CONSOLE_ADDR, *b as u32, 1);
        }
        assert!(m.console().ends_with("xEND-MARKER"));
        assert!(m.console().len() <= CONSOLE_KEEP);
        assert!(m.console().len() >= CONSOLE_KEEP - 3);
    }

    #[test]
    fn keyboard_peek_then_pop() {
        let mut m = m();
        assert_eq!(m.read32(KEYBOARD_ADDR), 0);
        m.push_key(0x41, true);
        m.push_key(0x42, false);
        assert_eq!(m.read32(KEYBOARD_ADDR), 0x141);
        assert_eq!(m.read32(KEYBOARD_ADDR), 0x141);
        m.write32(KEYBOARD_ADDR, 0, 0xF);
        assert_eq!(m.read32(KEYBOARD_ADDR), 0x042);
        m.write32(KEYBOARD_ADDR, 0, 0xF);
        assert_eq!(m.read32(KEYBOARD_ADDR), 0);
    }

    #[test]
    fn key_queue_caps_at_64_dropping_oldest() {
        let mut m = m();
        for k in 0..100u8 {
            m.push_key(k, true);
        }
        assert_eq!(m.read32(KEYBOARD_ADDR), 0x100 | 36);
        for _ in 0..63 {
            m.write32(KEYBOARD_ADDR, 0, 0xF);
        }
        assert_eq!(m.read32(KEYBOARD_ADDR), 0x100 | 99);
        m.write32(KEYBOARD_ADDR, 0, 0xF);
        assert_eq!(m.read32(KEYBOARD_ADDR), 0);
    }

    #[test]
    fn timer_follows_cycles() {
        let mut m = m();
        for _ in 0..999 {
            m.tick();
        }
        assert_eq!(m.read32(TIMER_MS_ADDR), 0);
        m.tick();
        assert_eq!(m.read32(TIMER_MS_ADDR), 1);
        assert_eq!(m.cycles(), 1000);
    }

    #[test]
    fn nominal_hz_sets_the_timer_rate() {
        let mut m = m();
        m.set_nominal_hz(2_000_000);
        for _ in 0..3999 {
            m.tick();
        }
        assert_eq!(m.read32(TIMER_MS_ADDR), 1);
        m.tick();
        assert_eq!(m.read32(TIMER_MS_ADDR), 2);
    }

    #[test]
    fn frame_flip_counts_frames() {
        let mut m = m();
        m.write32(FRAME_FLIP_ADDR, 1, 0xF);
        m.write32(FRAME_FLIP_ADDR, 1, 0xF);
        assert_eq!(m.frames(), 2);
    }

    #[test]
    fn wad_header_is_checked() {
        let mut m = m();
        assert!(m.load_wad(b"IWADxyz".to_vec()).is_ok());
        assert!(m.load_wad(b"ZZZZ1234".to_vec()).is_err());
        assert!(m.load_wad(b"IW".to_vec()).is_err());
        assert_eq!(m.read32(WAD_SIZE_ADDR), 7);
        assert_eq!(m.read32(ROM_BASE), u32::from_le_bytes(*b"IWAD"));
        assert_eq!(m.read32(ROM_BASE + 4), u32::from_le_bytes([b'x', b'y', b'z', 0]));
        assert_eq!(m.read32(ROM_BASE + 0x100), 0);
    }

    #[test]
    fn rom_and_unmapped_writes_are_ignored_and_counted() {
        let mut m = m();
        m.load_wad(b"IWAD".to_vec()).unwrap();
        m.write32(ROM_BASE, 0, 0xF);
        m.write32(0x0100_0000, 1, 0xF);
        m.write32(0x4000_0000, 1, 0xF);
        assert_eq!(m.unmapped_writes(), 3);
        assert_eq!(m.read32(ROM_BASE), u32::from_le_bytes(*b"IWAD"));
        assert_eq!(m.read32(0x0100_0000), 0);
        assert_eq!(m.read32(0x4000_0000), 0);
        assert_eq!(m.read32(0xFFFF_FFFC), 0);
    }

    #[test]
    fn halt_reports_code() {
        let mut m = m();
        assert_eq!(m.halted(), None);
        m.write32(HALT_ADDR, 7, 0xF);
        assert_eq!(m.halted(), Some(7));
    }
}
