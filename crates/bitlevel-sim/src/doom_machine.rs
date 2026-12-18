//! Native computer around the player's CPU: RAM, cartridge ROM (WAD), framebuffer, console,
//! keyboard, timer, frame flip, halt and sound. It only stores bytes and does I/O; it never
//! executes code.

use std::collections::VecDeque;
use std::sync::Arc;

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
pub const CONSOLE_ADDR: u32 = 0x3000_0000;
pub const KEYBOARD_ADDR: u32 = 0x3000_0004;
pub const TIMER_MS_ADDR: u32 = 0x3000_0008;
pub const FRAME_FLIP_ADDR: u32 = 0x3000_000C;
pub const WAD_SIZE_ADDR: u32 = 0x3000_0010;
pub const HALT_ADDR: u32 = 0x3000_0014;
/// Sound device: [`SOUND_CHANNELS`] channels of [`SOUND_CHANNEL_BYTES`] registers each:
/// `+0` sample address, `+4` sample count, `+8` rate (Hz), `+12` control. Writing control sets
/// `vol_l | vol_r << 8`, plus [`SOUND_START`] (copy the 8-bit unsigned samples and play) or
/// [`SOUND_STOP`]; reading it gives 1 while the sound is still playing (in virtual time).
pub const SOUND_ADDR: u32 = 0x3000_0100;
pub const SOUND_CHANNELS: usize = 8;
pub const SOUND_CHANNEL_BYTES: u32 = 16;
pub const SOUND_START: u32 = 1 << 16;
pub const SOUND_STOP: u32 = 1 << 17;
/// Longest sample a START copies (Doom's longest effect is ~1 s at 11 kHz).
const SOUND_MAX_SAMPLES: u32 = 1 << 20;
/// Undrained sound events kept (oldest dropped), so a machine nobody listens to stays bounded.
const SOUND_EVENT_CAP: usize = 256;
pub const NOMINAL_HZ: u64 = 1_000_000;
pub const FB_PIXELS: usize = 320 * 200;
const KEY_QUEUE_CAP: usize = 64;
const CONSOLE_KEEP: usize = 64 * 1024;

/// True when `bytes` starts with a Doom WAD header (`IWAD` or `PWAD`).
pub fn is_wad(bytes: &[u8]) -> bool {
    matches!(bytes.get(..4), Some(b"IWAD" | b"PWAD"))
}

/// Where each device lives. `None` leaves the device out; its addresses then read 0 and count
/// as unmapped writes. All bases must be word-aligned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceMap {
    pub ram: Option<u32>,
    /// (cartridge base, size register)
    pub cartridge: Option<(u32, u32)>,
    pub screen: Option<u32>,
    pub terminal: Option<u32>,
    pub keyboard: Option<u32>,
    pub timer: Option<u32>,
    pub frame_flip: Option<u32>,
    pub halt: Option<u32>,
    pub sound: Option<u32>,
}

/// Cartridge window (bytes); reads past the file are 0, so this only matters for overlap checks.
const CART_WINDOW: u64 = 0x1000_0000;

impl DeviceMap {
    /// The reference memory map (Global Constraints).
    pub fn reference() -> Self {
        Self {
            ram: Some(0),
            cartridge: Some((ROM_BASE, WAD_SIZE_ADDR)),
            screen: Some(FB_BASE),
            terminal: Some(CONSOLE_ADDR),
            keyboard: Some(KEYBOARD_ADDR),
            timer: Some(TIMER_MS_ADDR),
            frame_flip: Some(FRAME_FLIP_ADDR),
            halt: Some(HALT_ADDR),
            sound: Some(SOUND_ADDR),
        }
    }

    /// Every present device must be word-aligned and no two may overlap; the error names both.
    pub fn validate(&self) -> Result<(), String> {
        let mut r: Vec<(&str, u64, u64)> = Vec::new();
        let mut add = |n: &'static str, base: Option<u32>, len: u64| {
            if let Some(b) = base {
                r.push((n, b as u64, len));
            }
        };
        add("RAM", self.ram, RAM_BYTES as u64);
        add("cartridge", self.cartridge.map(|c| c.0), CART_WINDOW);
        add("cartridge size", self.cartridge.map(|c| c.1), 4);
        add("screen", self.screen, FB_PIXELS as u64 * 4);
        add("terminal", self.terminal, 4);
        add("keyboard", self.keyboard, 4);
        add("timer", self.timer, 4);
        add("frame flip", self.frame_flip, 4);
        add("halt", self.halt, 4);
        add("sound", self.sound, SOUND_CHANNELS as u64 * SOUND_CHANNEL_BYTES as u64);
        for (n, b, _) in &r {
            if b % 4 != 0 {
                return Err(format!("{n} address {b:#x} is not word-aligned"));
            }
        }
        for (i, (na, ba, la)) in r.iter().enumerate() {
            if ba + la > 1 << 32 {
                return Err(format!("{na} runs past the end of the address space"));
            }
            for (nb, bb, lb) in &r[i + 1..] {
                if ba < &(bb + lb) && bb < &(ba + la) {
                    return Err(format!("{na} and {nb} overlap"));
                }
            }
        }
        Ok(())
    }
}

/// What the Sound device did, for the host to play in real time (see [`DoomMachine::take_sound_events`]).
#[derive(Clone, Debug, PartialEq)]
pub enum SoundEvent {
    /// 8-bit unsigned samples at `rate` Hz; volumes 0..=255.
    Start { channel: usize, samples: Arc<[u8]>, rate: u32, vol_l: u8, vol_r: u8 },
    Volume { channel: usize, vol_l: u8, vol_r: u8 },
    Stop { channel: usize },
}

#[derive(Clone, Copy, Default)]
struct SoundChannel {
    addr: u32,
    len: u32,
    rate: u32,
    /// Machine cycle the current sound ends at.
    until: u64,
}

pub struct DoomMachine {
    map: DeviceMap,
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
    sound: [SoundChannel; SOUND_CHANNELS],
    sound_events: VecDeque<SoundEvent>,
}

impl DoomMachine {
    /// Reference memory map.
    pub fn new(program: &[u8]) -> Self {
        Self::with_map(program, DeviceMap::reference())
    }

    /// Construct a machine with a custom device layout.
    ///
    /// # Errors
    /// Returns an error if [`DeviceMap::validate`] fails.
    pub fn try_with_map(program: &[u8], map: DeviceMap) -> Result<Self, String> {
        map.validate()?;
        let mut m = Self {
            ram: vec![0u8; if map.ram.is_some() { RAM_BYTES } else { 0 }],
            map,
            wad: Vec::new(),
            fb: vec![0; FB_PIXELS],
            console: String::new(),
            keys: VecDeque::with_capacity(KEY_QUEUE_CAP + 1),
            cycles: 0,
            frames: 0,
            unmapped: 0,
            halt: None,
            nominal_hz: NOMINAL_HZ,
            sound: [SoundChannel::default(); SOUND_CHANNELS],
            sound_events: VecDeque::new(),
        };
        m.load_program(program);
        Ok(m)
    }

    /// Panics if `map` is invalid; prefer [`Self::try_with_map`] when validating user input.
    pub fn with_map(program: &[u8], map: DeviceMap) -> Self {
        Self::try_with_map(program, map).expect("invalid DeviceMap")
    }

    /// Zero RAM, then place `bytes` at the RAM base (no-op without RAM; extra bytes are dropped).
    pub fn load_program(&mut self, bytes: &[u8]) {
        self.ram.fill(0);
        let n = bytes.len().min(self.ram.len());
        self.ram[..n].copy_from_slice(&bytes[..n]);
    }

    /// Virtual clock for the timer (default [`NOMINAL_HZ`]); clamped to at least 1 kHz.
    pub fn set_nominal_hz(&mut self, hz: u64) {
        self.nominal_hz = hz.max(1000);
    }

    /// Any file becomes the cartridge.
    pub fn load_cartridge(&mut self, bytes: Vec<u8>) {
        self.wad = bytes;
    }

    /// On error the previous cartridge is kept.
    pub fn load_wad(&mut self, wad: Vec<u8>) -> Result<(), String> {
        if !is_wad(&wad) {
            return Err("not a WAD file (header must be IWAD or PWAD)".into());
        }
        self.load_cartridge(wad);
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

    /// Sound events since the last call, oldest first.
    pub fn take_sound_events(&mut self) -> Vec<SoundEvent> {
        self.sound_events.drain(..).collect()
    }

    fn push_sound_event(&mut self, e: SoundEvent) {
        if self.sound_events.len() == SOUND_EVENT_CAP {
            self.sound_events.pop_front();
        }
        self.sound_events.push_back(e);
    }

    /// One byte of RAM or cartridge (0 elsewhere): where a START copies samples from.
    fn mem_byte(&self, addr: u32) -> u8 {
        let o = addr.wrapping_sub(self.map.ram.unwrap_or(0)) as usize;
        if o < self.ram.len() {
            return self.ram[o];
        }
        match self.map.cartridge {
            Some((b, _)) => self.wad.get(addr.wrapping_sub(b) as usize).copied().unwrap_or(0),
            None => 0,
        }
    }

    /// `(channel, register offset)` if `addr` is a Sound register.
    fn sound_reg(&self, addr: u32) -> Option<(usize, u32)> {
        let o = addr.wrapping_sub(self.map.sound?);
        let ch = (o / SOUND_CHANNEL_BYTES) as usize;
        (ch < SOUND_CHANNELS).then_some((ch, o % SOUND_CHANNEL_BYTES))
    }

    fn sound_write(&mut self, ch: usize, reg: u32, data: u32) {
        let c = &mut self.sound[ch];
        match reg {
            0 => c.addr = data,
            4 => c.len = data.min(SOUND_MAX_SAMPLES),
            8 => c.rate = data,
            _ => {
                let (vol_l, vol_r) = (data as u8, (data >> 8) as u8);
                if data & SOUND_STOP != 0 {
                    c.until = 0;
                    self.push_sound_event(SoundEvent::Stop { channel: ch });
                } else if data & SOUND_START != 0 {
                    let SoundChannel { addr, len, rate, .. } = *c;
                    let samples: Arc<[u8]> =
                        (0..len).map(|i| self.mem_byte(addr.wrapping_add(i))).collect();
                    self.sound[ch].until = self.cycles
                        + (len as u64 * self.nominal_hz).checked_div(rate as u64).unwrap_or(0);
                    self.push_sound_event(SoundEvent::Start { channel: ch, samples, rate, vol_l, vol_r });
                } else {
                    self.push_sound_event(SoundEvent::Volume { channel: ch, vol_l, vol_r });
                }
            }
        }
    }

    fn sound_read(&self, ch: usize, reg: u32) -> u32 {
        let c = &self.sound[ch];
        match reg {
            0 => c.addr,
            4 => c.len,
            8 => c.rate,
            _ => (self.cycles < c.until) as u32,
        }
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
        let m = &self.map;
        // RAM first (hot); an absent RAM has an empty vec, so the compare fails.
        let o = addr.wrapping_sub(m.ram.unwrap_or(0)) as usize;
        if o < self.ram.len() {
            return u32::from_le_bytes(self.ram[o..o + 4].try_into().unwrap());
        }
        if let Some(b) = m.screen {
            let o = addr.wrapping_sub(b) as usize / 4;
            if o < FB_PIXELS {
                return self.fb[o];
            }
        }
        if let Some((b, sz)) = m.cartridge {
            let o = addr.wrapping_sub(b) as u64;
            if o < CART_WINDOW {
                let o = o as usize;
                let mut v = [0u8; 4];
                for (i, x) in v.iter_mut().enumerate() {
                    *x = self.wad.get(o + i).copied().unwrap_or(0);
                }
                return u32::from_le_bytes(v);
            }
            if addr == sz {
                return self.wad.len() as u32;
            }
        }
        if Some(addr) == m.keyboard {
            return self.keys.front().copied().unwrap_or(0);
        }
        if Some(addr) == m.timer {
            return (self.cycles / (self.nominal_hz / 1000)) as u32;
        }
        if let Some((ch, reg)) = self.sound_reg(addr) {
            return self.sound_read(ch, reg);
        }
        0
    }

    fn write32(&mut self, addr: u32, data: u32, mask: u8) {
        let addr = addr & !3;
        let bytes = data.to_le_bytes();
        let m = &self.map;
        let o = addr.wrapping_sub(m.ram.unwrap_or(0)) as usize;
        if o < self.ram.len() {
            for (i, &byte) in bytes.iter().enumerate() {
                if (mask >> i) & 1 != 0 {
                    self.ram[o + i] = byte;
                }
            }
            return;
        }
        if let Some(b) = m.screen {
            let o = addr.wrapping_sub(b) as usize / 4;
            if o < FB_PIXELS {
                let mut fb_bytes = self.fb[o].to_le_bytes();
                for (i, (dst, &src)) in fb_bytes.iter_mut().zip(bytes.iter()).enumerate() {
                    if (mask >> i) & 1 != 0 {
                        *dst = src;
                    }
                }
                self.fb[o] = u32::from_le_bytes(fb_bytes);
                return;
            }
        }
        let a = Some(addr);
        if a == m.terminal && mask & 1 != 0 {
            self.console_put(bytes[0]);
        } else if a == m.keyboard {
            self.keys.pop_front();
        } else if a == m.frame_flip {
            self.frames += 1;
        } else if a == m.halt {
            self.halt = Some(data);
        } else if let Some((ch, reg)) = self.sound_reg(addr) {
            // A partial store merges into the stored value (control has none: it's a command).
            let old = if reg < 12 { self.sound_read(ch, reg) } else { 0 };
            let mut v = old.to_le_bytes();
            for (i, b) in v.iter_mut().enumerate() {
                if (mask >> i) & 1 != 0 {
                    *b = bytes[i];
                }
            }
            self.sound_write(ch, reg, u32::from_le_bytes(v));
        } else {
            self.unmapped += 1;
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
    fn sound_start_copies_samples_and_plays_for_their_length() {
        let mut m = m(); // 1 MHz virtual clock
        m.write32(0x200, 0x8040_2010, 0xF); // samples 10 20 40 80 in RAM
        let ch = SOUND_ADDR + 2 * 16;
        m.write32(ch, 0x200, 0xF);
        m.write32(ch + 4, 4, 0xF);
        m.write32(ch + 8, 1000, 0xF); // 4 samples at 1 kHz = 4 ms = 4000 cycles
        m.write32(ch + 12, 0x40 | 0x80 << 8 | SOUND_START, 0xF);
        m.write32(0x200, 0, 0xF); // the lump may be freed: the device already copied it
        assert_eq!(m.read32(ch + 12), 1);
        for _ in 0..4000 {
            m.tick();
        }
        assert_eq!(m.read32(ch + 12), 0, "done after its length in virtual time");
        m.write32(ch + 12, 0x10, 0xF);
        m.write32(ch + 12, SOUND_STOP, 0xF);
        assert_eq!(
            m.take_sound_events(),
            vec![
                SoundEvent::Start {
                    channel: 2,
                    samples: Arc::from(&[0x10u8, 0x20, 0x40, 0x80][..]),
                    rate: 1000,
                    vol_l: 0x40,
                    vol_r: 0x80,
                },
                SoundEvent::Volume { channel: 2, vol_l: 0x10, vol_r: 0 },
                SoundEvent::Stop { channel: 2 },
            ]
        );
        assert!(m.take_sound_events().is_empty());
        assert_eq!(m.unmapped_writes(), 0);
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

    #[test]
    fn reference_map_matches_constants() {
        let map = DeviceMap::reference();
        assert!(map.validate().is_ok());
        assert_eq!(map.ram, Some(0));
        assert_eq!(map.cartridge, Some((ROM_BASE, WAD_SIZE_ADDR)));
        assert_eq!(map.screen, Some(FB_BASE));
        assert_eq!(map.terminal, Some(CONSOLE_ADDR));
        assert_eq!(map.keyboard, Some(KEYBOARD_ADDR));
        assert_eq!(map.timer, Some(TIMER_MS_ADDR));
        assert_eq!(map.frame_flip, Some(FRAME_FLIP_ADDR));
        assert_eq!(map.halt, Some(HALT_ADDR));
        let mut a = m();
        let mut b = DoomMachine::with_map(&[], map);
        for x in [&mut a, &mut b] {
            x.write32(0xFFFFFC, 5, 0xF);
            x.write32(FB_BASE, 7, 0xF);
            x.write32(0x0100_0000, 1, 0xF);
        }
        assert_eq!(a.read32(0xFFFFFC), b.read32(0xFFFFFC));
        assert_eq!(a.framebuffer(), b.framebuffer());
        assert_eq!(a.unmapped_writes(), b.unmapped_writes());
    }

    #[test]
    fn moved_screen_maps_at_new_base() {
        let map = DeviceMap { screen: Some(0x4000_0000), ..DeviceMap::reference() };
        let mut m = DoomMachine::with_map(&[], map);
        m.write32(0x4000_0004, 0xABCD, 0xF);
        assert_eq!(m.framebuffer()[1], 0xABCD);
        assert_eq!(m.read32(0x4000_0004), 0xABCD);
        m.write32(FB_BASE, 1, 0xF); // old base is now unmapped
        assert_eq!(m.unmapped_writes(), 1);
        assert_eq!(m.read32(FB_BASE), 0);
    }

    #[test]
    fn overlapping_devices_rejected() {
        let map = DeviceMap { screen: Some(0x1000_0000), ..DeviceMap::reference() };
        let e = map.validate().unwrap_err();
        assert!(e.contains("cartridge") && e.contains("screen"), "{e}");
        let map = DeviceMap { halt: Some(KEYBOARD_ADDR), ..DeviceMap::reference() };
        assert!(map.validate().unwrap_err().contains("keyboard"));
        let map = DeviceMap { timer: Some(0x3000_0009), ..DeviceMap::reference() };
        assert!(map.validate().unwrap_err().contains("aligned"));
    }

    #[test]
    fn cartridge_loads_any_file() {
        let mut m = m();
        m.load_cartridge(b"not a wad!".to_vec());
        assert_eq!(m.read32(WAD_SIZE_ADDR), 10);
        assert_eq!(m.read32(ROM_BASE), u32::from_le_bytes(*b"not "));
        assert_eq!(m.read32(ROM_BASE + 8), u32::from_le_bytes([b'd', b'!', 0, 0]));
    }

    #[test]
    fn load_program_places_bytes_at_ram_base() {
        let map = DeviceMap { ram: Some(0x8000_0000), ..DeviceMap::reference() };
        let mut m = DoomMachine::with_map(&[1, 2, 3, 4], map);
        assert_eq!(m.read32(0x8000_0000), 0x0403_0201);
        assert_eq!(m.read32(0), 0);
        m.write32(0x8000_0010, 9, 0xF);
        m.load_program(&[5]);
        assert_eq!(m.read32(0x8000_0000), 5);
        assert_eq!(m.read32(0x8000_0010), 0);
    }

    #[test]
    fn absent_devices_are_unmapped() {
        let mut m = DoomMachine::with_map(&[], DeviceMap { screen: None, ..DeviceMap::reference() });
        m.write32(FB_BASE, 0x00FF_FFFF, 0xF);
        assert_eq!(m.unmapped_writes(), 1);
        assert_eq!(m.read32(FB_BASE), 0);
        assert!(m.framebuffer().iter().all(|&p| p == 0));
    }

    #[test]
    fn try_with_map_returns_error_on_invalid_map() {
        let bad = DeviceMap {
            screen: Some(0x1000_0000),
            ..DeviceMap::reference()
        };
        let err = DoomMachine::try_with_map(&[], bad).err().unwrap();
        assert!(err.contains("cartridge") && err.contains("screen"), "{err}");
        let unaligned = DeviceMap {
            timer: Some(0x3000_0002),
            ..DeviceMap::reference()
        };
        assert!(DoomMachine::try_with_map(&[], unaligned).is_err());
        assert!(DoomMachine::try_with_map(&[1, 2, 3, 4], DeviceMap::reference()).is_ok());
    }
}
