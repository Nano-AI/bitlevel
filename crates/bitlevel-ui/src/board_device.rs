//! The mission's machine drawn ON the board as a device you wire into (Turing Complete style).
//!
//! Contract between the board (schematic_canvas.rs calls this) and the machine (this file, owned by
//! the machine agent). The canvas paint closure is `'static`, so it receives an owned snapshot.
//!
//! - `snapshot(controller)` → `None` means "no device for this mission" (board falls back to plain lamps).
//! - `world_size()` is the device's footprint in board world units; the board places it to the right of
//!   the output ports and draws the output ports as terminals on the device's left edge.
//! - `paint(screen_bounds, zoom, window)` draws the device flat (no shadows, outlines or glow) into the
//!   given screen rect; every stroke width and text size must scale with `zoom`.
//! - `is_animating()` → the canvas requests another frame while true.
//!
//! Scenes are authored in world units (1 unit = 1 px at zoom 1). The left `TERMINAL_STRIP` units are
//! left empty for the board's terminals. Every scene is flat: 2–3 tones per object, state carried by
//! color + motion + a short sentence-case label, and an undriven output shows a neutral "–".

use crate::contraptions::{self, ContraptionInputs, Tick, sentence_case, tween_bool};
use crate::controller::GameController;
use crate::hardware_displays::seven_seg_bitmask;
use crate::theme;
use bitlevel_core::{ProtocolKind, WaveformTrace};
use bitlevel_curriculum::ContraptionKind;
use gpui_kit::*;

/// World units on the device's left edge reserved for the board's output terminals (12.5%).
const TERMINAL_STRIP: f32 = 16.0;
/// Device width in world units: 8 board grid cells.
const DEVICE_W: f32 = 128.0;
/// Board footprint multiplier over the 128-unit design space.
const DEVICE_SCALE: f32 = 2.0;
/// Horizontal centre of the scene area (right of the terminal strip).
const CX: f32 = (TERMINAL_STRIP + DEVICE_W) * 0.5;
/// Left edge and width of the scene area.
const SX: f32 = TERMINAL_STRIP + 4.0;
const SW: f32 = DEVICE_W - SX - 4.0;
/// Smallest text worth drawing, in screen pixels; below this the label is noise.
const MIN_TEXT_PX: f32 = 5.0;
const UI_FONT: &str = ".SystemUIFont";

/// Owned, paint-ready state of the mission's machine.
#[derive(Debug, Clone)]
pub struct DeviceSnapshot {
    kind: ContraptionKind,
    live: ContraptionInputs,
    /// `(port, sentence-case label)` for each output, in level order (used by the readout bench).
    outputs: Vec<(String, String)>,
    /// State the machine reads from outside the netlist ports (CPU, terminal, panels).
    extras: Extras,
}

impl Default for DeviceSnapshot {
    fn default() -> Self {
        Self {
            kind: ContraptionKind::Generic,
            live: ContraptionInputs::default(),
            outputs: Vec::new(),
            extras: Extras::default(),
        }
    }
}

/// Peripheral state copied per frame, only for the machine that shows it.
#[derive(Debug, Clone, Default)]
struct Extras {
    cpu: Option<CpuView>,
    /// Decoded serial text (UART frames + BL-16 stdout), at most ~1 KB.
    serial: String,
    /// 16×16 `0xRRGGBB` framebuffer (OLED panel).
    pixels: Vec<u32>,
    /// Decoded bytes on the wire (SPI frame, WS2812B stream).
    bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, Default)]
struct CpuView {
    pc: u16,
    regs: [u16; 8],
    halted: bool,
    cycles: u64,
}

/// Framebuffer value of a pixel nobody wrote (`HardwareDisplayState` default).
const PIXEL_OFF: u32 = 0x111316;

/// Every mission has a machine on the board (Generic missions get the readout bench).
pub fn snapshot(controller: &GameController) -> Option<DeviceSnapshot> {
    if controller.is_doom_sandbox() || controller.editing_component().is_some() {
        return None; // Run Doom and custom component definitions are built on the board itself
    }
    let kind = contraptions::infer_contraption_kind(controller);
    let live = contraptions::live_inputs(controller);
    let outputs = live
        .outputs
        .keys()
        .map(|p| (p.clone(), sentence_case(&controller.port_display_label(p))))
        .collect();
    let hw = &controller.hardware_displays;
    let extras = match kind {
        ContraptionKind::FlightComputer => Extras {
            cpu: controller.bl16_cpu.as_ref().map(|c| CpuView {
                pc: c.pc,
                regs: std::array::from_fn(|r| c.reg(r as u8)),
                halted: c.halted,
                cycles: c.stats.cycles,
            }),
            ..Default::default()
        },
        ContraptionKind::SerialTerminal => Extras {
            serial: hw.serial_crt.clone(),
            ..Default::default()
        },
        ContraptionKind::OledPanel => Extras {
            pixels: hw.pixel_fb.to_vec(),
            bytes: controller
                .protocol_frames
                .iter()
                .filter(|f| f.protocol == ProtocolKind::Spi && !f.is_error)
                .flat_map(|f| f.payload_bytes.iter().copied())
                .collect(),
            ..Default::default()
        },
        ContraptionKind::LedStrip => Extras {
            bytes: ws2812_bytes(&high_runs(&controller.waveform, "uo_out")),
            ..Default::default()
        },
        _ => Extras::default(),
    };
    Some(DeviceSnapshot {
        kind,
        live,
        outputs,
        extras,
    })
}

impl DeviceSnapshot {
    /// Scene design units (all scenes are authored in this space).
    fn design_size(&self) -> (f32, f32) {
        match self.kind {
            ContraptionKind::DeckLights => (DEVICE_W, 192.0),
            _ => (DEVICE_W, 160.0),
        }
    }

    /// Board footprint: the design scaled up so the machine reads as the hero of the board.
    pub fn world_size(&self) -> (f32, f32) {
        let (w, h) = self.design_size();
        (w * DEVICE_SCALE, h * DEVICE_SCALE)
    }

    pub fn paint(&self, screen_bounds: Bounds<Pixels>, zoom: f32, window: &mut Window) {
        let (ww, wh) = self.design_size();
        let s = if screen_bounds.size.width.as_f32() > 0.0 {
            screen_bounds.size.width.as_f32() / ww
        } else {
            zoom
        };
        let mut p = Pen {
            win: window,
            ox: screen_bounds.origin.x.as_f32(),
            oy: screen_bounds.origin.y.as_f32(),
            s,
        };
        p.rect(0.0, 0.0, ww, wh, 6.0, theme::STEEL_800);
        let label_y = wh - 13.0;
        let d = self;
        let label = match self.kind {
            ContraptionKind::LaunchInterlock => scene_launch(&mut p, d),
            ContraptionKind::HatchSensor => scene_hatch(&mut p, d),
            ContraptionKind::Airlock => scene_airlock(&mut p, d),
            ContraptionKind::DockingLatches => scene_docking(&mut p, d),
            ContraptionKind::ReactorAlarm => scene_reactor(&mut p, d),
            ContraptionKind::CameraRouter => scene_cameras(&mut p, d),
            ContraptionKind::DeckLights => scene_decks(&mut p, d),
            ContraptionKind::BitAbacus => scene_abacus(&mut p, d),
            ContraptionKind::ArcadeScoreboard => scene_scoreboard(&mut p, d),
            ContraptionKind::DepthGauge => scene_depth(&mut p, d),
            ContraptionKind::MarqueeSign => scene_marquee(&mut p, d),
            ContraptionKind::PocketCalculator => scene_calculator(&mut p, d),
            ContraptionKind::SevenSegBench => scene_hex_digit(&mut p, d),
            ContraptionKind::ElevatorCall => scene_elevator(&mut p, d),
            ContraptionKind::PhotoFinish => scene_photo_finish(&mut p, d),
            ContraptionKind::DockingCodeLatch => scene_code_latch(&mut p, d),
            ContraptionKind::ConveyorCounter => scene_conveyor(&mut p, d),
            ContraptionKind::TickerTape => scene_ticker(&mut p, d),
            ContraptionKind::CargoLockers => scene_lockers(&mut p, d),
            ContraptionKind::VaultDoor => scene_vault(&mut p, d),
            ContraptionKind::BaggageBelt => scene_baggage(&mut p, d),
            ContraptionKind::FlightComputer => scene_flight_computer(&mut p, d),
            ContraptionKind::SerialTerminal => scene_terminal(&mut p, d),
            ContraptionKind::OledPanel => scene_oled(&mut p, d),
            ContraptionKind::LedStrip => scene_led_strip(&mut p, d),
            ContraptionKind::Generic => scene_readouts(&mut p, d),
        };
        p.text(&label, CX, label_y, 11.0, theme::INK_2, Align::Center);
    }

    pub fn is_animating(&self) -> bool {
        self.live.is_animating()
    }

    fn i(&self, port: &str) -> u64 {
        self.live.input(port)
    }

    fn o(&self, port: &str) -> Option<u64> {
        self.live.output(port)
    }

    fn lit(&self, port: &str) -> Option<bool> {
        self.o(port).map(|v| v & 1 != 0)
    }

    /// Eased mechanism position keyed on `port` moving toward `active`.
    fn ease(&self, port: &str, active: bool) -> f32 {
        tween_bool(&self.live, port, active)
    }

    /// `1.0` right after `port` changed, easing to `0.0` (slides one slot on every new value).
    fn slide(&self, port: &str) -> f32 {
        1.0 - tween_bool(&self.live, port, true)
    }

    /// `port` after each of the last `n` clock ticks, oldest first.
    fn series(&self, port: &str, n: usize) -> Vec<Option<u64>> {
        let ticks = &self.live.ticks;
        ticks[ticks.len().saturating_sub(n)..]
            .iter()
            .map(|t| t.get(port).copied().flatten())
            .collect()
    }

    /// Every port's value right now, in the same shape as a recorded tick.
    fn current_tick(&self) -> Tick {
        let ins = self.live.inputs.keys().map(|k| (k.clone(), Some(self.i(k))));
        let outs = self.live.outputs.keys().map(|k| (k.clone(), self.o(k)));
        ins.chain(outs).collect()
    }
}

/// "on" / "off" / "–" for a 1-bit output.
fn on_off(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "on",
        Some(false) => "off",
        None => "–",
    }
}

fn bit_str(v: Option<u64>) -> String {
    v.map(|n| n.to_string()).unwrap_or_else(|| "–".into())
}

// ---------------------------------------------------------------------------
// Scenes (world units, device origin top-left). Each returns its one-line state label.
// ---------------------------------------------------------------------------

/// 1.01: missile silo cutaway. SAFE dark → blast doors slide apart and the rocket rises, flame lit.
fn scene_launch(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let safe = d.lit("y");
    let m = d.ease("y", safe == Some(false));

    p.lamp(104.0, 22.0, 7.0, safe, theme::LAMP_AMBER_BOT);

    // Ground, earth and the silo shaft.
    p.rect(SX, 96.0, SW, 40.0, 0.0, theme::STEEL_700);
    p.rect(SX, 92.0, SW, 4.0, 0.0, theme::STEEL_500);
    p.rect(CX - 16.0, 92.0, 32.0, 44.0, 0.0, theme::STEEL_950);

    let ty = 104.0 - 34.0 * m;
    if m > 0.02 {
        p.poly(
            &[(CX - 5.0, ty + 26.0), (CX + 5.0, ty + 26.0), (CX, ty + 26.0 + 12.0 * m)],
            theme::AMBER,
        );
    }
    p.poly(&[(CX - 7.0, ty + 14.0), (CX - 12.0, ty + 28.0), (CX - 7.0, ty + 26.0)], theme::STEEL_RIM_HI);
    p.poly(&[(CX + 7.0, ty + 14.0), (CX + 12.0, ty + 28.0), (CX + 7.0, ty + 26.0)], theme::STEEL_RIM_HI);
    p.rect(CX - 7.0, ty, 14.0, 26.0, 2.0, theme::INK_2);
    let nose = if m > 0.5 { theme::SIG_X } else { theme::INK_3 };
    p.poly(&[(CX - 7.0, ty + 0.5), (CX + 7.0, ty + 0.5), (CX, ty - 12.0)], nose);
    p.circle(CX, ty + 8.0, 3.0, theme::STEEL_700);

    // Blast doors slide outward as the rocket arms.
    let slide = 15.0 * m;
    p.rect(CX - 16.0 - slide, 89.0, 16.0, 6.0, 1.0, theme::STEEL_RIM_HI);
    p.rect(CX + slide, 89.0, 16.0, 6.0, 1.0, theme::STEEL_RIM_HI);

    match safe {
        Some(true) => "Locked".into(),
        Some(false) => "Armed, doors open".into(),
        None => "–".into(),
    }
}

/// 1.02: hull with a cargo hatch (driven by HATCH SHUT) and the AJAR beacon (the output).
fn scene_hatch(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let shut = d.i("a") & 1 != 0;
    let open = d.ease("a", !shut);
    let ajar = d.lit("y");

    p.rect(SX, 32.0, SW, 96.0, 4.0, theme::STEEL_600);
    let (ox, oy, ow, oh) = (CX - 30.0, 46.0, 60.0, 74.0);
    p.rect(ox, oy, ow, oh, 0.0, theme::STEEL_950);
    p.rect(CX - 15.0, 96.0, 30.0, 24.0, 1.0, theme::COPPER_DIM);
    p.rect(CX - 15.0, 104.0, 30.0, 4.0, 0.0, theme::COPPER);
    p.clip(ox, oy, ow, oh, |p| {
        let dy = oy - oh * open;
        p.rect(ox, dy, ow, oh, 0.0, theme::STEEL_RIM_HI);
        p.rect(ox, dy + 24.0, ow, 2.0, 0.0, theme::STEEL_500);
        p.rect(ox, dy + 48.0, ow, 2.0, 0.0, theme::STEEL_500);
        p.rect(CX - 7.0, dy + 62.0, 14.0, 4.0, 2.0, theme::INK_3);
    });

    beacon(p, CX, 26.0, ajar, d.ease("y", ajar == Some(true)), theme::LAMP_RED_BOT);

    format!("Ajar light {}", on_off(ajar))
}

/// 1.03: airlock chamber; OUTER DOOR slides up, PUMP fan spins up and turns amber.
fn scene_airlock(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let door = d.lit("and_out");
    let pump = d.lit("or_out");
    let door_m = d.ease("and_out", door == Some(true));
    let pump_m = d.ease("or_out", pump == Some(true));
    let sealed = d.i("a") & 1 != 0;

    p.rect(SX, 22.0, SW, 104.0, 4.0, theme::STEEL_600);
    p.rect(SX + 8.0, 30.0, SW - 26.0, 88.0, 2.0, theme::STEEL_900);
    let (dx, dy, dw, dh) = (DEVICE_W - 22.0, 52.0, 18.0, 66.0);
    p.rect(dx, dy, dw, dh, 0.0, theme::STEEL_950);
    p.clip(dx, dy, dw, dh, |p| {
        p.rect(dx + 2.0, dy - dh * door_m, dw - 4.0, dh, 0.0, theme::STEEL_RIM_HI);
    });

    // Astronaut: visor turns green once the suit is sealed.
    let ax = CX - 12.0;
    p.circle(ax, 66.0, 9.0, theme::INK_2);
    let visor = if sealed { theme::SIG_ONE } else { theme::STEEL_700 };
    p.rect(ax - 6.0, 62.0, 12.0, 7.0, 3.0, visor);
    p.rect(ax - 9.0, 76.0, 18.0, 26.0, 4.0, theme::INK_2);
    p.rect(ax - 8.0, 102.0, 7.0, 14.0, 2.0, theme::INK_3);
    p.rect(ax + 1.0, 102.0, 7.0, 14.0, 2.0, theme::INK_3);

    // Pump fan: three blades, a third of a turn while it spins up.
    let (fx, fy) = (CX + 22.0, 44.0);
    let blade = if pump == Some(true) { theme::AMBER } else { theme::STEEL_RIM_HI };
    let spin = 15.0 + 120.0 * pump_m;
    for k in 0..3 {
        let a = spin + 120.0 * k as f32;
        p.poly(
            &[
                rot((fx + 2.0, fy), (fx, fy), a),
                rot((fx + 9.0, fy - 3.5), (fx, fy), a),
                rot((fx + 9.0, fy + 3.5), (fx, fy), a),
            ],
            blade,
        );
    }
    p.circle(fx, fy, 2.5, theme::STEEL_500);

    let door_txt = match door {
        Some(true) => "Door open",
        Some(false) => "Door shut",
        None => "Door –",
    };
    format!("{door_txt} · pump {}", on_off(pump))
}

/// 1.04: docking collar. Latches clamp in; a misaligned collar visibly tilts the ship.
fn scene_docking(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let l = d.i("a") & 1 != 0;
    let r = d.i("b") & 1 != 0;
    let clear = d.lit("nor_out");
    let mis = d.lit("xor_out");
    let level = d.lit("xnor_out");
    let tilt = -9.0 * d.ease("xor_out", mis == Some(true));

    p.lamp(CX - 32.0, 18.0, 6.0, clear, theme::LAMP_GREEN_BOT);
    p.lamp(CX, 18.0, 6.0, mis, theme::LAMP_RED_BOT);
    p.lamp(CX + 32.0, 18.0, 6.0, level, theme::LAMP_GREEN_BOT);

    let pivot = (CX, 100.0);
    let hull: Vec<(f32, f32)> = [
        (CX - 16.0, 46.0),
        (CX + 16.0, 46.0),
        (CX + 22.0, 54.0),
        (CX + 22.0, 98.0),
        (CX - 22.0, 98.0),
        (CX - 22.0, 54.0),
    ]
    .iter()
    .map(|&pt| rot(pt, pivot, tilt))
    .collect();
    p.poly(&hull, theme::STEEL_RIM_HI);
    for k in 0..3 {
        let wx = CX - 13.0 + 10.0 * k as f32;
        let win: Vec<(f32, f32)> = [(wx, 62.0), (wx + 6.0, 62.0), (wx + 6.0, 68.0), (wx, 68.0)]
            .iter()
            .map(|&pt| rot(pt, pivot, tilt))
            .collect();
        p.poly(&win, theme::STEEL_700);
    }

    p.rect(CX - 40.0, 104.0, 80.0, 12.0, 2.0, theme::STEEL_600);
    p.rect(CX - 26.0, 100.0, 52.0, 4.0, 0.0, theme::STEEL_500);
    let lx = CX - 36.0 + 8.0 * d.ease("a", l);
    let rx = CX + 30.0 - 8.0 * d.ease("b", r);
    p.rect(lx, 84.0, 6.0, 20.0, 1.0, if l { theme::INK_2 } else { theme::STEEL_500 });
    p.rect(rx, 84.0, 6.0, 20.0, 1.0, if r { theme::INK_2 } else { theme::STEEL_500 });

    if clear.is_none() && mis.is_none() && level.is_none() {
        return "–".into();
    }
    let lit: Vec<&str> = [(clear, "Clear"), (mis, "Misaligned"), (level, "Level")]
        .iter()
        .filter(|(v, _)| *v == Some(true))
        .map(|(_, n)| *n)
        .collect();
    if lit.is_empty() {
        "All lamps off".into()
    } else {
        sentence_case(&lit.join(", ").to_uppercase())
    }
}

/// 1.05: reactor vessel. Core glows hot, coolant level drops, shield plates, radiation ticks; klaxon beacon.
fn scene_reactor(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let hot = d.i("a") & 1 != 0;
    let low = d.i("b") & 1 != 0;
    let shield = d.i("c") & 1 != 0;
    let rad = d.i("d") & 1 != 0;
    let alarm = d.lit("alarm");

    p.rect(CX - 22.0, 36.0, 44.0, 84.0, 6.0, theme::STEEL_600);
    p.rect(CX - 18.0, 40.0, 36.0, 76.0, 4.0, theme::STEEL_900);
    let lvl = if low { 14.0 } else { 46.0 };
    p.rect(CX - 18.0, 116.0 - lvl, 36.0, lvl, 0.0, theme::LAMP_ICE_BOT);
    p.circle(CX, 72.0, 10.0, if hot { theme::SIG_X } else { theme::COPPER });
    if shield {
        p.rect(CX - 32.0, 44.0, 5.0, 68.0, 2.0, theme::INK_3);
        p.rect(CX + 27.0, 44.0, 5.0, 68.0, 2.0, theme::INK_3);
    }
    if rad {
        for (x1, y1, x2, y2) in [(36.0, 0.0, 42.0, -6.0), (38.0, 10.0, 46.0, 8.0), (36.0, 20.0, 43.0, 24.0)] {
            p.line(CX + x1, 50.0 + y1, CX + x2, 50.0 + y2, 2.0, theme::AMBER);
        }
    }
    beacon(p, CX, 30.0, alarm, d.ease("alarm", alarm == Some(true)), theme::LAMP_RED_BOT);
    format!("Klaxon {}", on_off(alarm))
}

/// 1.06: four hull cameras, a channel knob, and the bridge monitor showing what MONITOR outputs.
fn scene_cameras(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let sel = (d.i("sel") & 3) as usize;
    let y = d.lit("y");
    let cams = [CX - 36.0, CX - 12.0, CX + 12.0, CX + 36.0];
    let knob = (CX, 66.0);

    for (k, &cx) in cams.iter().enumerate() {
        if k != sel {
            p.line(cx, 30.0, knob.0, knob.1, 1.5, theme::STEEL_600);
        }
    }
    p.line(cams[sel], 30.0, knob.0, knob.1, 2.0, theme::AMBER);
    p.line(knob.0, knob.1, CX, 82.0, 2.0, theme::STEEL_600);

    for (k, &cx) in cams.iter().enumerate() {
        let feed = d.i(&format!("d{k}")) & 1 != 0;
        p.rect(cx - 8.0, 14.0, 16.0, 10.0, 2.0, theme::STEEL_RIM_HI);
        p.rect(cx - 3.0, 24.0, 6.0, 3.0, 0.0, theme::STEEL_500);
        p.circle(cx + 5.0, 17.0, 1.8, if feed { theme::LAMP_RED_BOT } else { theme::STEEL_600 });
        p.text(&k.to_string(), cx, 36.0, 11.0, theme::INK_3, Align::Center);
    }

    p.circle(knob.0, knob.1, 8.0, theme::STEEL_RIM_HI);
    let (dx, dy) = (cams[sel] - knob.0, 30.0 - knob.1);
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    p.line(knob.0, knob.1, knob.0 + dx / len * 7.0, knob.1 + dy / len * 7.0, 2.0, theme::INK);

    p.rect(CX - 40.0, 82.0, 80.0, 52.0, 4.0, theme::STEEL_600);
    let (sx, sy, sw, sh) = (CX - 36.0, 86.0, 72.0, 44.0);
    if y == Some(true) {
        p.rect(sx, sy, sw, sh, 2.0, theme::STEEL_700);
        p.rect(sx, sy + 30.0, sw, 14.0, 0.0, theme::STEEL_500);
        p.circle(sx + 46.0, sy + 18.0, 7.0, theme::INK_3);
        p.text(&format!("Cam {sel}"), sx + 6.0, sy + 9.0, 11.0, theme::INK, Align::Left);
    } else {
        p.rect(sx, sy, sw, sh, 2.0, theme::STEEL_950);
    }
    match y {
        Some(true) => format!("Cam {sel} on screen"),
        Some(false) => format!("Cam {sel}, screen dark"),
        None => format!("Cam {sel}, –"),
    }
}

/// 1.07: eight-deck hull cross-section; windows light on the decks the decoder selects.
fn scene_decks(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let addr = d.i("addr") & 7;
    let en = d.i("en") & 1 != 0;
    let lamps = d.o("onehot");

    p.rect(CX - 34.0, 10.0, 72.0, 160.0, 6.0, theme::STEEL_600);
    for deck in 0..8u64 {
        let yy = 16.0 + (7 - deck) as f32 * 19.5;
        p.rect(CX - 30.0, yy, 64.0, 15.0, 2.0, theme::STEEL_700);
        let on = lamps.is_some_and(|v| v >> deck & 1 != 0);
        for k in 0..4 {
            let wx = CX - 24.0 + 14.0 * k as f32;
            p.rect(wx, yy + 4.0, 8.0, 7.0, 1.0, if on { theme::AMBER } else { theme::STEEL_800 });
        }
        let num = if en && deck == addr { theme::AMBER } else { theme::INK_3 };
        p.text(&deck.to_string(), SX + 1.0, yy + 7.5, 11.0, num, Align::Left);
    }
    match lamps {
        None => "–".into(),
        Some(0) if !en => "Breaker off".into(),
        Some(0) => "All dark".into(),
        Some(v) if v.count_ones() == 1 => format!("Deck {} lit", v.trailing_zeros()),
        Some(v) => format!("{} decks lit", v.count_ones()),
    }
}

/// 1.08: three-rod bead abacus; SUM lamp and a CARRY lever that flips up.
fn scene_abacus(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let sum = d.lit("sum");
    let cout = d.lit("cout");

    p.rect(SX + 2.0, 18.0, SW - 4.0, 78.0, 4.0, theme::STEEL_700);
    for (k, port) in ["a", "b", "cin"].iter().enumerate() {
        let ry = 34.0 + 22.0 * k as f32;
        let on = d.i(port) & 1 != 0;
        p.line(SX + 8.0, ry, SX + SW - 8.0, ry, 2.0, theme::STEEL_500);
        let bx = SX + 10.0 + (SW - 36.0) * d.ease(port, on);
        p.rect(bx, ry - 6.0, 16.0, 12.0, 4.0, if on { theme::AMBER } else { theme::INK_3 });
    }

    p.lamp(CX - 26.0, 114.0, 7.0, sum, theme::LAMP_AMBER_BOT);
    p.text("Sum", CX - 26.0, 130.0, 11.0, theme::INK_3, Align::Center);

    let (px0, py0) = (CX + 22.0, 120.0);
    let ang = 30.0 - 90.0 * d.ease("cout", cout == Some(true));
    let tip = rot((px0 + 16.0, py0), (px0, py0), ang);
    let lever = if cout == Some(true) { theme::AMBER } else { theme::STEEL_RIM_HI };
    p.line(px0, py0, tip.0, tip.1, 3.0, lever);
    p.circle(tip.0, tip.1, 3.5, lever);
    p.rect(px0 - 8.0, py0 - 2.0, 16.0, 6.0, 2.0, theme::STEEL_500);
    p.text("Carry", px0 + 4.0, 130.0, 11.0, theme::INK_3, Align::Center);

    format!("Sum {}, carry {}", bit_str(d.o("sum")), bit_str(d.o("cout")))
}

/// 1.09 / 1.S1: scoreboard; big decimal digits of TOTAL and an OVERFLOW lamp.
fn scene_scoreboard(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let sum = d.o("sum");
    let n = if d.live.output_width("sum") <= 4 { 2 } else { 3 };
    p.rect(SX + 2.0, 20.0, SW - 4.0, 62.0, 4.0, theme::STEEL_950);
    digits_dec(p, CX, 30.0, 22.0, 40.0, sum, n);

    p.lamp(SX + 14.0, 104.0, 6.0, d.lit("cout"), theme::LAMP_RED_BOT);
    p.text("Overflow", SX + 26.0, 104.0, 11.0, theme::INK_3, Align::Left);

    format!("{} + {} + {}", d.i("a"), d.i("b"), d.i("cin") & 1)
}

/// 1.10: signed depth dial (−128..+127) with LIMIT and LEVEL lamps.
fn scene_depth(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let res = d.o("res").map(|v| v as u8 as i8);
    let (cx, cy, r) = (CX, 60.0, 40.0);
    p.circle(cx, cy, r, theme::STEEL_950);
    for k in 0..=8 {
        let a = 135.0 + 270.0 * k as f32 / 8.0;
        let (c, s) = (a.to_radians().cos(), a.to_radians().sin());
        let hue = if k == 4 { theme::AMBER } else { theme::STEEL_RIM_HI };
        p.line(cx + c * (r - 7.0), cy + s * (r - 7.0), cx + c * (r - 2.0), cy + s * (r - 2.0), 1.5, hue);
    }
    if let Some(v) = res {
        let a = (135.0 + 270.0 * (f32::from(v) + 128.0) / 255.0).to_radians();
        p.line(cx, cy, cx + a.cos() * (r - 8.0), cy + a.sin() * (r - 8.0), 2.5, theme::INK);
    }
    p.circle(cx, cy, 4.0, theme::STEEL_RIM_HI);
    let reading = res.map(|v| format!("{v:+}")).unwrap_or_else(|| "–".into());
    p.mono(&reading, cx, cy + 22.0, 13.0, theme::INK, Align::Center);

    p.lamp(CX - 30.0, 114.0, 6.0, d.lit("overflow"), theme::LAMP_RED_BOT);
    p.text("Limit", CX - 30.0, 128.0, 11.0, theme::INK_3, Align::Center);
    p.lamp(CX + 30.0, 114.0, 6.0, d.lit("zero"), theme::LAMP_GREEN_BOT);
    p.text("Level", CX + 30.0, 128.0, 11.0, theme::INK_3, Align::Center);

    let op = if d.i("sub") & 1 != 0 { "−" } else { "+" };
    format!("{} {op} {}", d.i("a") as u8 as i8, d.i("b") as u8 as i8)
}

/// 1.11: eight-bulb marquee showing SIGN OUT, with the input pattern as dim dots below.
fn scene_marquee(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let y = d.o("y");
    let data = d.i("data");
    p.rect(SX + 2.0, 40.0, SW - 4.0, 30.0, 4.0, theme::STEEL_950);
    for k in 0..8u64 {
        let bit = 7 - k;
        let x = CX - 42.0 + 12.0 * k as f32;
        let on = y.is_some_and(|v| v >> bit & 1 != 0);
        p.circle(x, 55.0, 4.2, if on { theme::AMBER } else { theme::STEEL_700 });
        let src = data >> bit & 1 != 0;
        p.circle(x, 86.0, 2.2, if src { theme::INK_3 } else { theme::STEEL_600 });
    }
    p.text("Pattern", CX, 100.0, 11.0, theme::INK_3, Align::Center);

    let n = d.i("shamt") & 7;
    let right = d.i("dir_right") & 1 != 0;
    let fill = if right && d.i("arith") & 1 != 0 { ", sign kept" } else { "" };
    format!("{} {n}{fill}", if right { "Right" } else { "Left" })
}

/// 1.12: pocket calculator; LCD shows `a op b` and RESULT, opcode keys, ZERO and CARRY flags.
fn scene_calculator(p: &mut Pen, d: &DeviceSnapshot) -> String {
    const SYMS: [&str; 8] = ["+", "−", "&", "|", "^", "«", "»", "<"];
    const NAMES: [&str; 8] = [
        "Add", "Subtract", "And", "Or", "Xor", "Shift left", "Shift right", "Less than",
    ];
    let op = (d.i("op") & 7) as usize;

    p.rect(CX - 46.0, 8.0, 92.0, 132.0, 6.0, theme::STEEL_700);
    p.rect(CX - 40.0, 14.0, 80.0, 50.0, 3.0, theme::STEEL_950);
    p.mono(&format!("{} {} {}", d.i("a"), SYMS[op], d.i("b")), CX, 23.0, 11.0, theme::INK_3, Align::Center);
    digits_dec(p, CX, 32.0, 14.0, 24.0, d.o("y"), 3);

    let zero = if d.lit("zero") == Some(true) { theme::SIG_ONE } else { theme::STEEL_500 };
    let carry = if d.lit("carry") == Some(true) { theme::AMBER } else { theme::STEEL_500 };
    p.text("Zero", CX - 22.0, 73.0, 11.0, zero, Align::Center);
    p.text("Carry", CX + 22.0, 73.0, 11.0, carry, Align::Center);

    for (k, sym) in SYMS.iter().enumerate() {
        let kx = CX - 38.0 + 20.0 * (k % 4) as f32;
        let ky = 84.0 + 20.0 * (k / 4) as f32;
        let (bg, fg) = if k == op {
            (theme::AMBER, theme::STEEL_950)
        } else {
            (theme::STEEL_600, theme::INK_2)
        };
        p.rect(kx, ky, 16.0, 16.0, 3.0, bg);
        p.mono(sym, kx + 8.0, ky + 8.0, 11.0, fg, Align::Center);
    }
    NAMES[op].into()
}

/// 1.S3 (and 7-seg benches): one big digit lit straight from the SEGMENTS output bits.
fn scene_hex_digit(p: &mut Pen, d: &DeviceSnapshot) -> String {
    p.rect(SX + 2.0, 14.0, SW - 4.0, 108.0, 4.0, theme::STEEL_950);
    if d.live.outputs.contains_key("seg") {
        let mask = d.o("seg").map(|m| m as u8);
        seven_seg(p, CX - 22.0, 28.0, 44.0, 80.0, mask);
        format!("Nibble {:X}", d.i("hex") & 0xF)
    } else {
        let v = d.outputs.first().and_then(|(port, _)| d.o(port));
        seven_seg(p, CX - 48.0, 28.0, 44.0, 80.0, v.map(|v| seven_seg_bitmask((v >> 4 & 0xF) as u8)));
        seven_seg(p, CX + 4.0, 28.0, 44.0, 80.0, v.map(|v| seven_seg_bitmask((v & 0xF) as u8)));
        v.map(|v| format!("Value {v:02X}")).unwrap_or_else(|| "–".into())
    }
}

/// Fallback bench (1.S2 and other plain missions): each output as a lamp or a big number.
fn scene_readouts(p: &mut Pen, d: &DeviceSnapshot) -> String {
    for (k, (port, label)) in d.outputs.iter().take(4).enumerate() {
        let ry = 26.0 + 30.0 * k as f32;
        p.rect(SX + 2.0, ry - 12.0, SW - 4.0, 24.0, 3.0, theme::STEEL_700);
        p.text(label, SX + 8.0, ry, 11.0, theme::INK_2, Align::Left);
        if d.live.output_width(port) == 1 {
            p.lamp(SX + SW - 14.0, ry, 6.0, d.lit(port), theme::LAMP_GREEN_BOT);
        } else {
            p.mono(&bit_str(d.o(port)), SX + SW - 8.0, ry, 13.0, theme::INK, Align::Right);
        }
    }
    String::new()
}

/// 2.01: cargo lift. CALL BTN latches the call lamp and sends the car up; ARRIVED clears it.
fn scene_elevator(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let call = d.lit("q");
    let pressed = d.i("s") & 1 != 0;
    let arrived = d.i("r") & 1 != 0;
    let m = d.ease("q", call == Some(true));

    // Shaft with the deck floor on top and the cargo bay below.
    p.rect(CX - 20.0, 12.0, 40.0, 120.0, 2.0, theme::STEEL_950);
    p.rect(SX, 54.0, SW, 3.0, 0.0, theme::STEEL_500);
    p.rect(SX, 130.0, SW, 3.0, 0.0, theme::STEEL_500);
    let cy = 94.0 - 76.0 * m;
    p.rect(CX - 15.0, cy, 30.0, 36.0, 2.0, theme::STEEL_RIM_HI);
    p.rect(CX - 10.0, cy + 6.0, 20.0, 12.0, 1.0, theme::STEEL_700);
    p.line(CX, 12.0, CX, cy, 1.0, theme::STEEL_600);

    // Call panel on the deck: the button, and the lamp it latches.
    p.rect(CX + 26.0, 18.0, 22.0, 32.0, 3.0, theme::STEEL_700);
    p.circle(CX + 37.0, 27.0, 5.0, if pressed { theme::AMBER } else { theme::STEEL_500 });
    p.lamp(CX + 37.0, 42.0, 4.5, call, theme::LAMP_AMBER_BOT);
    p.text("Call", CX + 37.0, 62.0, 11.0, theme::INK_3, Align::Center);

    // Bay side: idle lamp and the arrival sensor.
    p.lamp(SX + 14.0, 112.0, 5.5, d.lit("q_n"), theme::LAMP_GREEN_BOT);
    p.text("Idle", SX + 14.0, 123.0, 11.0, theme::INK_3, Align::Center);
    p.circle(CX + 28.0, 122.0, 3.0, if arrived { theme::SIG_ONE } else { theme::STEEL_600 });

    match call {
        Some(true) if !pressed => "Button up, call held".into(),
        Some(true) => "Call pressed".into(),
        Some(false) => "Car idle".into(),
        None => "–".into(),
    }
}

/// 2.02: finish-line camera. The film strip shows FROZEN BIT after each shutter tick.
fn scene_photo_finish(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let frozen = d.lit("q");
    let sensor = d.i("d") & 1 != 0;
    let shutter = d.i("clk") & 1 != 0;

    // Camera above the line; the lens flashes while the shutter is high.
    p.rect(CX - 14.0, 14.0, 28.0, 18.0, 3.0, theme::STEEL_RIM_HI);
    p.circle(CX, 23.0, 5.5, if shutter { theme::AMBER } else { theme::STEEL_700 });

    // Track with the finish line; the runner reaches it while the sensor is high.
    p.rect(SX, 44.0, SW, 26.0, 2.0, theme::STEEL_700);
    p.rect(CX - 1.0, 44.0, 2.0, 26.0, 0.0, theme::INK_3);
    let rx = SX + 8.0 + (CX - SX - 14.0) * d.ease("d", sensor);
    runner(p, rx, 57.0, if sensor { theme::AMBER } else { theme::INK_3 });

    // Film strip: one frame per tick, newest on the right.
    let frames = d.series("q", 6);
    p.rect(SX + 2.0, 84.0, SW - 4.0, 30.0, 2.0, theme::STEEL_950);
    let fx0 = SX + SW - 2.0 - 16.0 * frames.len() as f32;
    for (k, f) in frames.iter().enumerate() {
        let fx = fx0 + 16.0 * k as f32 + 1.0;
        let caught = *f == Some(1);
        p.rect(fx, 89.0, 14.0, 20.0, 1.0, if caught { theme::STEEL_600 } else { theme::STEEL_800 });
        if caught {
            runner(p, fx + 7.0, 99.0, theme::SIG_ONE);
        }
    }

    match frozen {
        Some(v) => format!("Frozen bit {}", u8::from(v)),
        None => "–".into(),
    }
}

/// A runner glyph: head + body block, centred on `(x, y)`.
fn runner(p: &mut Pen, x: f32, y: f32, hex: u32) {
    p.circle(x, y - 5.0, 2.5, hex);
    p.rect(x - 2.5, y - 2.0, 5.0, 8.0, 1.5, hex);
}

/// 2.03: docking clamp. Dials show the input code; the clamp shows what the register holds.
fn scene_code_latch(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let code = d.o("q");
    let dials = d.i("d") & 0xFF;

    p.text("Dials", SX + 6.0, 24.0, 11.0, theme::INK_3, Align::Left);
    for (k, nib) in [dials >> 4, dials & 0xF].into_iter().enumerate() {
        let x = CX + 8.0 + 22.0 * k as f32;
        p.circle(x, 24.0, 9.0, theme::STEEL_600);
        p.mono(&format!("{nib:X}"), x, 24.0, 8.0, theme::INK_2, Align::Center);
    }

    p.rect(SX + 10.0, 42.0, SW - 20.0, 56.0, 4.0, theme::STEEL_950);
    digits(p, CX, 50.0, 24.0, 40.0, code, 2, 16);

    // Clamp jaws close on any held code and re-close when it changes.
    let held = code.is_some_and(|c| c != 0);
    let gap = 18.0 * (1.0 - d.ease("q", held));
    let jaw = if held { theme::INK_2 } else { theme::STEEL_RIM_HI };
    p.rect(CX - 30.0 - gap, 110.0, 28.0, 12.0, 2.0, jaw);
    p.rect(CX + 2.0 + gap, 110.0, 28.0, 12.0, 2.0, jaw);

    match code {
        Some(0) => "Clamp released".into(),
        Some(c) => format!("Clamp holds {c:02X}"),
        None => "–".into(),
    }
}

/// 2.04: crate counter. Two hex digits of CRATE CNT, crates slide one slot per count, beacon at 0xFF.
fn scene_conveyor(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let count = d.o("count");
    let done = d.lit("tick");

    p.rect(SX + 2.0, 14.0, 74.0, 56.0, 4.0, theme::STEEL_950);
    digits(p, SX + 39.0, 22.0, 24.0, 40.0, count, 2, 16);
    beacon(p, SX + SW - 16.0, 36.0, done, d.ease("tick", done == Some(true)), theme::LAMP_AMBER_BOT);

    // Belt: crates move right by one pitch whenever the count changes.
    let (by, pitch) = (100.0, 26.0);
    p.rect(SX, by, SW, 8.0, 2.0, theme::STEEL_600);
    for k in 0..5 {
        p.circle(SX + 10.0 + 20.0 * k as f32, by + 12.0, 3.0, theme::STEEL_500);
    }
    let shift = pitch * d.slide("count");
    p.clip(SX, by - 20.0, SW, 20.0, |p| {
        for k in 0..5 {
            let x = SX + 4.0 + pitch * k as f32 - shift;
            p.rect(x, by - 16.0, 18.0, 16.0, 1.0, theme::COPPER_DIM);
            p.rect(x, by - 10.0, 18.0, 3.0, 0.0, theme::COPPER);
        }
    });

    match count {
        Some(v) if done == Some(true) => format!("{v} crates, batch done"),
        Some(v) => format!("{v} crates"),
        None => "–".into(),
    }
}

/// 2.05 / 3.04: shift register over a paper tape. Bit 0 prints a dot per tick, the tape slides.
fn scene_ticker(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let byte = d.o("pout");
    let out = d.lit("sout");

    // Register cells, bit 7 on the left.
    let (cw, x0) = (11.0, CX - 47.5);
    for k in 0..8u64 {
        let bit = byte.map(|v| v >> (7 - k) & 1 != 0);
        let fill = match bit {
            Some(true) => theme::AMBER,
            Some(false) => theme::STEEL_700,
            None => theme::STEEL_900,
        };
        p.rect(x0 + 12.0 * k as f32, 26.0, cw, 16.0, 2.0, fill);
    }
    p.text("Byte", x0, 16.0, 11.0, theme::INK_3, Align::Left);
    p.mono(&byte.map(|v| format!("{v:02X}")).unwrap_or_else(|| "–".into()), x0 + 95.0, 16.0, 7.0, theme::INK, Align::Right);

    // Bit 0 feeds the print head at the right end of the tape.
    let head_x = x0 + 84.0 + cw * 0.5;
    p.line(head_x, 42.0, head_x, 70.0, 2.0, if out == Some(true) { theme::SIG_ONE } else { theme::COPPER_DIM });
    p.rect(SX + 2.0, 74.0, SW - 4.0, 22.0, 1.0, theme::INK_2);
    p.rect(head_x - 6.0, 68.0, 12.0, 6.0, 1.0, theme::STEEL_RIM_HI);

    let dots = d.series("sout", 12);
    let pitch = 8.0;
    let shift = pitch * d.slide("pout");
    p.clip(SX + 2.0, 74.0, SW - 4.0, 22.0, |p| {
        for (k, bit) in dots.iter().rev().enumerate() {
            let x = head_x - pitch * k as f32 - pitch + shift;
            match bit {
                Some(1) => p.circle(x, 85.0, 3.0, theme::STEEL_900),
                Some(_) => p.circle(x, 85.0, 1.2, theme::STEEL_600),
                None => {}
            }
        }
    });
    p.lamp(SX + 10.0, 112.0, 5.0, out, theme::LAMP_GREEN_BOT);
    p.text("Serial out", SX + 20.0, 112.0, 11.0, theme::INK_3, Align::Left);

    match byte {
        Some(v) => format!("Byte {v:02X}, out {}", v & 1),
        None => "–".into(),
    }
}

/// 2.06: eight byte lockers. Contents appear as the read ports reveal them; bay 0 is bolted to 0.
fn scene_lockers(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let cells = locker_values(d);
    let (r1, r2) = (d.i("raddr1") & 7, d.i("raddr2") & 7);
    let writing = (d.i("we") & 1 != 0).then_some(d.i("waddr") & 7);

    for (bay, val) in cells.iter().enumerate() {
        let bay = bay as u64;
        let x = SX + 3.0 + 24.5 * (bay % 4) as f32;
        let y = 14.0 + 36.0 * (bay / 4) as f32;
        let fill = if bay == 0 { theme::STEEL_900 } else { theme::STEEL_700 };
        p.rect(x, y, 22.0, 32.0, 2.0, fill);
        p.text(&bay.to_string(), x + 3.0, y + 6.0, 11.0, theme::INK_3, Align::Left);
        let txt = val.map(|v| format!("{v:02X}")).unwrap_or_else(|| "–".into());
        p.mono(&txt, x + 11.0, y + 19.0, 7.0, if val.is_some() { theme::INK } else { theme::INK_3 }, Align::Center);
        if writing == Some(bay) && bay != 0 {
            p.rect(x, y, 22.0, 3.0, 1.0, theme::AMBER);
        }
        if bay == r1 {
            p.rect(x, y + 29.0, if bay == r2 { 11.0 } else { 22.0 }, 3.0, 1.0, theme::SIG_ONE);
        }
        if bay == r2 {
            let half = if bay == r1 { 11.0 } else { 0.0 };
            p.rect(x + half, y + 29.0, 22.0 - half, 3.0, 1.0, theme::LAMP_ICE_BOT);
        }
    }

    for (k, (port, name, hue)) in [("rdata1", "A", theme::SIG_ONE), ("rdata2", "B", theme::LAMP_ICE_BOT)].into_iter().enumerate() {
        let x = SX + 3.0 + 50.0 * k as f32;
        p.rect(x, 94.0, 46.0, 26.0, 3.0, theme::STEEL_950);
        p.rect(x + 4.0, 104.0, 4.0, 6.0, 1.0, hue);
        p.text(name, x + 13.0, 107.0, 11.0, theme::INK_2, Align::Left);
        p.mono(&d.o(port).map(|v| format!("{v:02X}")).unwrap_or_else(|| "–".into()), x + 40.0, 107.0, 9.0, theme::INK, Align::Right);
    }

    match writing {
        Some(0) => "Bay 0 stays zero".into(),
        Some(w) => format!("Writing bay {w}"),
        None => format!("A reads bay {r1}, B reads bay {r2}"),
    }
}

/// Locker contents the read ports have shown since the last clear (bay 0 is always zero).
fn locker_values(d: &DeviceSnapshot) -> [Option<u64>; 8] {
    let mut cells = [None; 8];
    cells[0] = Some(0);
    let now = d.current_tick();
    for t in d.live.ticks.iter().chain(std::iter::once(&now)) {
        let get = |k: &str| t.get(k).copied().flatten();
        if get("rst") == Some(1) {
            cells = [None; 8];
            cells[0] = Some(0);
        }
        for (addr, data) in [("raddr1", "rdata1"), ("raddr2", "rdata2")] {
            if let (Some(a), Some(v)) = (get(addr), get(data)) {
                cells[(a & 7) as usize] = Some(v);
            }
        }
    }
    cells
}

/// 2.08: vault door. The tumbler shows the last four bits clocked in; 1011 retracts the bolts.
fn scene_vault(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let open = d.lit("match_out");
    let m = d.ease("match_out", open == Some(true));
    let (cx, cy) = (CX, 58.0);

    p.rect(SX + 2.0, 16.0, SW - 4.0, 84.0, 4.0, theme::STEEL_700);
    // Bolts slide into the frame while locked.
    for dir in [-1.0f32, 1.0] {
        let reach = 12.0 * (1.0 - m);
        let x = if dir < 0.0 { cx - 34.0 - reach } else { cx + 34.0 + reach - 12.0 };
        let hue = if open == Some(true) { theme::STEEL_500 } else { theme::INK_3 };
        p.rect(x, cy - 4.0, 12.0, 8.0, 2.0, hue);
    }
    p.circle(cx, cy, 34.0, theme::STEEL_600);
    p.circle(cx, cy, 26.0, theme::STEEL_RIM_HI);
    let spin = 60.0 * m;
    for k in 0..3 {
        let tip = rot((cx + 18.0, cy), (cx, cy), spin + 120.0 * k as f32);
        p.line(cx, cy, tip.0, tip.1, 3.0, theme::STEEL_700);
    }
    p.circle(cx, cy, 6.0, if open == Some(true) { theme::AMBER } else { theme::STEEL_700 });

    // Tumbler: last four bits in, newest on the right.
    let bits = d.series("din", 4);
    for k in 0..4 {
        let x = CX - 26.0 + 14.0 * k as f32;
        p.rect(x - 6.0, 106.0, 12.0, 16.0, 2.0, theme::STEEL_950);
        let slot = (k + bits.len()).checked_sub(4).and_then(|i| bits[i]);
        let (txt, hue) = match slot {
            Some(1) => ("1", theme::AMBER),
            Some(_) => ("0", theme::INK_2),
            None => ("–", theme::INK_3),
        };
        p.mono(txt, x, 114.0, 8.0, hue, Align::Center);
    }
    p.text("Key 1011", CX + 32.0, 114.0, 11.0, theme::INK_3, Align::Left);

    match open {
        Some(true) => "Bolts open".into(),
        Some(false) => "Bolts locked".into(),
        None => "–".into(),
    }
}

/// 2.10: baggage belt. Bags queue up from the left; the front bag waits at the chute.
fn scene_baggage(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let queue = belt_queue(d);
    let (full, empty) = (d.lit("full"), d.lit("empty"));

    p.lamp(SX + 10.0, 20.0, 5.5, full, theme::LAMP_RED_BOT);
    p.text("Full", SX + 20.0, 20.0, 11.0, theme::INK_3, Align::Left);
    p.lamp(CX + 6.0, 20.0, 5.5, empty, theme::LAMP_AMBER_BOT);
    p.text("Empty", CX + 16.0, 20.0, 11.0, theme::INK_3, Align::Left);

    // Eight slots; the front of the queue sits at the right end of the belt.
    let (by, pitch) = (66.0, 12.0);
    p.rect(SX, by, SW, 6.0, 2.0, theme::STEEL_600);
    for k in 0..5 {
        p.circle(SX + 10.0 + 20.0 * k as f32, by + 10.0, 3.0, theme::STEEL_500);
    }
    let shift = pitch * d.slide("dout");
    for (k, _) in queue.iter().enumerate() {
        let x = SX + SW - 12.0 - pitch * k as f32 + if k == 0 { 0.0 } else { shift };
        let hue = if k == 0 { theme::COPPER } else { theme::COPPER_DIM };
        p.rect(x, by - 14.0, 10.0, 14.0, 2.0, hue);
        p.rect(x + 3.0, by - 17.0, 4.0, 3.0, 1.0, theme::STEEL_500);
    }

    p.rect(SX + SW - 54.0, 92.0, 52.0, 28.0, 3.0, theme::STEEL_950);
    p.text("Front", SX + SW - 50.0, 106.0, 11.0, theme::INK_3, Align::Left);
    let front = if empty == Some(true) { None } else { d.o("dout") };
    p.mono(&front.map(|v| format!("{v:02X}")).unwrap_or_else(|| "–".into()), SX + SW - 7.0, 106.0, 9.0, theme::INK, Align::Right);

    match (full, empty) {
        (Some(true), _) => "Belt full".into(),
        (_, Some(true)) => "Belt empty".into(),
        (None, None) => "–".into(),
        _ => match queue.len() {
            1 => "1 bag queued".into(),
            n => format!("{n} bags queued"),
        },
    }
}

/// Bags on the belt, front first, replayed from the clocked LOAD IN / UNLOAD presses.
/// The circuit's own EMPTY lamp and RESET always win over the replay.
fn belt_queue(d: &DeviceSnapshot) -> Vec<u64> {
    let mut q = std::collections::VecDeque::new();
    for t in &d.live.ticks {
        let get = |k: &str| t.get(k).copied().flatten().unwrap_or(0);
        if get("rst") & 1 != 0 {
            q.clear();
            continue;
        }
        if get("pop") & 1 != 0 {
            q.pop_front();
        }
        if get("push") & 1 != 0 && q.len() < 8 {
            q.push_back(get("din"));
        }
        if t.get("empty") == Some(&Some(1)) {
            q.clear();
        }
    }
    if d.lit("empty") == Some(true) {
        q.clear();
    }
    q.into()
}

/// 4.06 / tier 5: the flight computer. PC as big hex digits, the register file and a halt lamp.
/// 4.07 (POPCNT unit) shows the input word's bits and the count instead.
fn scene_flight_computer(p: &mut Pen, d: &DeviceSnapshot) -> String {
    if d.live.outputs.contains_key("popcnt_out") {
        let word = d.i("rs1_val") & 0xFFFF;
        for k in 0..16u64 {
            let x = SX + 2.0 + 12.4 * (k % 8) as f32;
            let y = 16.0 + 14.0 * (k / 8) as f32;
            let on = word >> (15 - k) & 1 != 0;
            p.rect(x, y, 11.0, 11.0, 2.0, if on { theme::AMBER } else { theme::STEEL_700 });
        }
        let count = d.o("popcnt_out");
        p.rect(SX + 18.0, 52.0, SW - 36.0, 54.0, 4.0, theme::STEEL_950);
        digits_dec(p, CX, 60.0, 22.0, 38.0, count, 2);
        return match count {
            Some(1) => "1 bit set".into(),
            Some(n) => format!("{n} bits set"),
            None => "–".into(),
        };
    }

    let cpu = d.extras.cpu;
    let pc = cpu.map(|c| u64::from(c.pc)).or_else(|| d.o("pc"));
    let halted = cpu.map(|c| c.halted).or_else(|| d.lit("halted"));

    p.text("PC", SX + 4.0, 16.0, 11.0, theme::INK_3, Align::Left);
    p.rect(SX + 2.0, 24.0, SW - 4.0, 40.0, 4.0, theme::STEEL_950);
    digits(p, CX - 6.0, 30.0, 15.0, 28.0, pc, 4, 16);
    let lamp_hex = if halted == Some(true) { theme::LAMP_RED_BOT } else { theme::LAMP_GREEN_BOT };
    p.lamp(SX + SW - 9.0, 44.0, 5.0, halted.map(|_| true), lamp_hex);

    if let Some(c) = cpu {
        for (r, v) in c.regs.iter().enumerate() {
            let x = SX + 4.0 + 50.0 * (r / 4) as f32;
            let y = 76.0 + 13.0 * (r % 4) as f32;
            let hue = if r == 1 { theme::AMBER } else { theme::INK };
            p.text(&format!("R{r}"), x, y, 11.0, theme::INK_3, Align::Left);
            p.mono(&format!("{v:04X}"), x + 42.0, y, 6.5, hue, Align::Right);
        }
    }

    match (halted, cpu) {
        (Some(true), Some(c)) => format!("Halted, R1 = {}", c.regs[1]),
        (Some(true), None) => "Halted".into(),
        (Some(false), Some(c)) if c.cycles > 0 => format!("Running, cycle {}", c.cycles),
        (Some(false), _) => "Running".into(),
        (None, _) => "–".into(),
    }
}

/// Terminal geometry: columns and rows of the little serial screen.
const TERM_COLS: usize = 20;
const TERM_ROWS: usize = 7;

/// 5.06 / 5.10 / 6.07 / 6.S1: serial terminal. Received characters scroll up a small screen.
fn scene_terminal(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let text = &d.extras.serial;
    p.rect(SX, 12.0, SW, 108.0, 5.0, theme::STEEL_700);
    p.rect(SX + 6.0, 18.0, SW - 12.0, 90.0, 3.0, theme::STEEL_950);

    let lines = terminal_lines(text, TERM_COLS, TERM_ROWS);
    let (x0, y0, lh, cw) = (SX + 10.0, 26.0, 11.0, 3.6);
    for (k, line) in lines.iter().enumerate() {
        p.mono(line, x0, y0 + lh * k as f32, 6.0, theme::INK, Align::Left);
    }
    let (row, col) = match lines.last() {
        Some(l) => (lines.len() - 1, l.chars().count()),
        None => (0, 0),
    };
    let col = col.min(TERM_COLS - 1);
    p.rect(x0 + cw * col as f32, y0 + lh * row as f32 - 3.5, 3.4, 7.0, 0.0, theme::AMBER);

    let n = text.chars().filter(|c| *c != '\n').count();
    match n {
        0 => "Waiting for bytes".into(),
        1 => "1 character received".into(),
        _ => format!("{n} characters received"),
    }
}

/// The last `rows` screen lines of `text`, wrapped at `cols` (a trailing newline opens a fresh line).
fn terminal_lines(text: &str, cols: usize, rows: usize) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    for raw in text.split('\n') {
        let chars: Vec<char> = raw.chars().collect();
        if chars.is_empty() {
            lines.push(String::new());
        }
        lines.extend(chars.chunks(cols.max(1)).map(|c| c.iter().collect::<String>()));
    }
    lines.split_off(lines.len().saturating_sub(rows))
}

/// 6.08: 16×16 OLED instrument lit from the SPI pixel stream, received bytes underneath.
fn scene_oled(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let (cell, x0, y0) = (5.0, CX - 40.0, 18.0);
    p.rect(x0 - 5.0, y0 - 5.0, 90.0, 90.0, 4.0, theme::STEEL_700);
    p.rect(x0, y0, 80.0, 80.0, 1.0, theme::STEEL_950);
    let mut lit = 0;
    for (i, &px) in d.extras.pixels.iter().enumerate().take(256) {
        if px == PIXEL_OFF || px == 0 {
            continue;
        }
        lit += 1;
        let (x, y) = ((i % 16) as f32, (i / 16) as f32);
        p.rect(x0 + x * cell + 0.3, y0 + y * cell + 0.3, cell - 0.6, cell - 0.6, 0.5, px);
    }
    let bytes = hex_bytes(&d.extras.bytes, 6);
    p.mono(if bytes.is_empty() { "–" } else { &bytes }, CX, 113.0, 6.0, theme::INK_2, Align::Center);
    match lit {
        0 => "Screen blank".into(),
        n => format!("{n} pixels lit"),
    }
}

/// 6.06: eight WS2812B pixels colored from the decoded GRB stream; the data line shows bit 0 live.
fn scene_led_strip(p: &mut Pen, d: &DeviceSnapshot) -> String {
    let data_hi = d.o("uo_out").map(|v| v & 1 != 0);
    p.line(SX, 64.0, SX + 6.0, 64.0, 2.0, if data_hi == Some(true) { theme::SIG_ONE } else { theme::COPPER_DIM });
    p.rect(SX + 6.0, 50.0, SW - 8.0, 28.0, 3.0, theme::STEEL_600);
    let leds = ws2812_colors(&d.extras.bytes);
    for k in 0..8 {
        let x = SX + 11.0 + 11.5 * k as f32;
        p.rect(x, 58.0, 9.0, 12.0, 1.5, theme::STEEL_900);
        if let Some(&c) = leds.get(k).filter(|c| **c != 0) {
            p.rect(x + 1.0, 59.0, 7.0, 10.0, 1.0, c);
        }
    }
    let bytes = hex_bytes(&d.extras.bytes, 6);
    p.mono(if bytes.is_empty() { "–" } else { &bytes }, CX, 98.0, 6.0, theme::INK_2, Align::Center);
    match leds.iter().filter(|c| **c != 0).count() {
        0 => "Strip dark".into(),
        1 => "1 LED lit".into(),
        n => format!("{n} LEDs lit"),
    }
}

/// `"9F EF 40"`: the first `n` bytes in hex, `…` when there are more.
fn hex_bytes(bytes: &[u8], n: usize) -> String {
    let mut s: Vec<String> = bytes.iter().take(n).map(|b| format!("{b:02X}")).collect();
    if bytes.len() > n {
        s.push("…".into());
    }
    s.join(" ")
}

/// Lengths (in cycles) of every completed high pulse on bit 0 of `port` in `trace`.
fn high_runs(trace: &WaveformTrace, port: &str) -> Vec<u64> {
    let Some(&idx) = trace.signal_index.get(port) else {
        return Vec::new();
    };
    let mut runs = Vec::new();
    let mut cur: Option<(bool, u64)> = None;
    for t in &trace.signals[idx].transitions {
        let hi = t.value.to_u128().is_some_and(|v| v & 1 == 1);
        match cur {
            Some((was, _)) if was == hi => {}
            Some((was, since)) => {
                if was {
                    runs.push(t.cycle - since);
                }
                cur = Some((hi, t.cycle));
            }
            None => cur = Some((hi, t.cycle)),
        }
    }
    runs
}

/// WS2812B decode: a long high pulse is a 1, a short one a 0; bits pack MSB-first into bytes.
/// ponytail: threshold is the midpoint of the shortest and longest pulse seen (5 cycles if all match).
fn ws2812_bytes(runs: &[u64]) -> Vec<u8> {
    let (lo, hi) = (runs.iter().min().copied().unwrap_or(0), runs.iter().max().copied().unwrap_or(0));
    let is_one = |r: u64| if hi > lo { r * 2 > lo + hi } else { r >= 5 };
    runs.as_chunks::<8>()
        .0
        .iter()
        .map(|b| b.iter().fold(0u8, |acc, &r| acc << 1 | u8::from(is_one(r))))
        .collect()
}

/// GRB byte triples → `0xRRGGBB` per LED.
fn ws2812_colors(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| u32::from(c[1]) << 16 | u32::from(c[0]) << 8 | u32::from(c[2]))
        .collect()
}

// ---------------------------------------------------------------------------
// Shared parts
// ---------------------------------------------------------------------------

/// Rotating beacon dome: lit = red dome + four rays that extend as `m` eases in.
fn beacon(p: &mut Pen, cx: f32, cy: f32, lit: Option<bool>, m: f32, on_hex: u32) {
    let on = lit == Some(true);
    p.circle(cx, cy, 7.0, if on { on_hex } else { theme::STEEL_700 });
    p.rect(cx - 9.0, cy, 18.0, 6.0, 1.0, theme::STEEL_500);
    if on {
        let len = 6.0 * m;
        for a in [-160.0f32, -125.0, -55.0, -20.0] {
            let a = (a + 20.0 * (1.0 - m)).to_radians();
            let (c, s) = (a.cos(), a.sin());
            p.line(cx + c * 10.0, cy + s * 10.0, cx + c * (10.0 + len), cy + s * (10.0 + len), 2.0, on_hex);
        }
    }
}

/// `n` decimal seven-segment digits of `value`, centred on `cx`.
fn digits_dec(p: &mut Pen, cx: f32, y: f32, dw: f32, dh: f32, value: Option<u64>, n: u32) {
    digits(p, cx, y, dw, dh, value, n, 10);
}

/// `n` seven-segment digits of `value` in `base` (10 or 16), centred on `cx`.
#[allow(clippy::too_many_arguments)]
fn digits(p: &mut Pen, cx: f32, y: f32, dw: f32, dh: f32, value: Option<u64>, n: u32, base: u64) {
    let gap = dw * 0.3;
    let total = n as f32 * dw + (n - 1) as f32 * gap;
    let x0 = cx - total * 0.5;
    for (k, mask) in digit_masks(value, n, base).into_iter().enumerate() {
        seven_seg(p, x0 + k as f32 * (dw + gap), y, dw, dh, mask);
    }
}

/// Segment masks for the `n` low digits of `value` in `base`, most significant first.
fn digit_masks(value: Option<u64>, n: u32, base: u64) -> Vec<Option<u8>> {
    (0..n)
        .map(|k| value.map(|v| seven_seg_bitmask(((v / base.pow(n - 1 - k)) % base) as u8)))
        .collect()
}

/// Flat seven-segment digit. `mask` bit 0 = a … bit 6 = g; `None` lights only g in neutral grey ("–").
fn seven_seg(p: &mut Pen, x: f32, y: f32, w: f32, h: f32, mask: Option<u8>) {
    let t = (w * 0.18).max(2.0);
    let half = (h - 3.0 * t) * 0.5;
    let segs = [
        (x + t, y, w - 2.0 * t, t),
        (x + w - t, y + t, t, half),
        (x + w - t, y + 2.0 * t + half, t, half),
        (x + t, y + h - t, w - 2.0 * t, t),
        (x, y + 2.0 * t + half, t, half),
        (x, y + t, t, half),
        (x + t, y + t + half, w - 2.0 * t, t),
    ];
    for (k, &(sx, sy, sw, sh)) in segs.iter().enumerate() {
        let hue = match mask {
            Some(m) if m >> k & 1 != 0 => theme::AMBER,
            None if k == 6 => theme::INK_3,
            _ => theme::STEEL_800,
        };
        p.rect(sx, sy, sw, sh, t * 0.3, hue);
    }
}

/// Rotate `pt` around `c` by `deg` degrees (clockwise on screen).
fn rot(pt: (f32, f32), c: (f32, f32), deg: f32) -> (f32, f32) {
    let (s, co) = deg.to_radians().sin_cos();
    let (dx, dy) = (pt.0 - c.0, pt.1 - c.1);
    (c.0 + dx * co - dy * s, c.1 + dx * s + dy * co)
}

// ---------------------------------------------------------------------------
// Pen: world-unit drawing on a Window, flat fills only
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Left,
    Center,
    Right,
}

struct Pen<'a> {
    win: &'a mut Window,
    ox: f32,
    oy: f32,
    s: f32,
}

impl Pen<'_> {
    fn b(&self, x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.ox + x * self.s), px(self.oy + y * self.s)),
            size(px((w * self.s).max(0.0)), px((h * self.s).max(0.0))),
        )
    }

    fn pt(&self, x: f32, y: f32) -> Point<Pixels> {
        point(px(self.ox + x * self.s), px(self.oy + y * self.s))
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, hex: u32) {
        let b = self.b(x, y, w, h);
        self.win.paint_quad(quad(
            b,
            px(r * self.s),
            rgb(hex),
            px(0.0),
            transparent_black(),
            BorderStyle::Solid,
        ));
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32, hex: u32) {
        self.rect(cx - r, cy - r, r * 2.0, r * 2.0, r, hex);
    }

    fn poly(&mut self, pts: &[(f32, f32)], hex: u32) {
        let pts: Vec<Point<Pixels>> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        let mut pb = PathBuilder::fill();
        pb.add_polygon(&pts, true);
        if let Ok(path) = pb.build() {
            self.win.paint_path(path, rgb(hex));
        }
    }

    fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, w: f32, hex: u32) {
        let mut pb = PathBuilder::stroke(px((w * self.s).max(0.5)));
        pb.move_to(self.pt(x1, y1));
        pb.line_to(self.pt(x2, y2));
        if let Ok(path) = pb.build() {
            self.win.paint_path(path, rgb(hex));
        }
    }

    /// Round indicator lamp: lit = flat lens color with a lighter core, else dark lens.
    fn lamp(&mut self, cx: f32, cy: f32, r: f32, lit: Option<bool>, on_hex: u32) {
        if lit == Some(true) {
            self.circle(cx, cy, r, on_hex);
            self.circle(cx, cy, r * 0.45, theme::INK);
        } else {
            self.circle(cx, cy, r, theme::STEEL_700);
        }
    }

    fn clip(&mut self, x: f32, y: f32, w: f32, h: f32, f: impl FnOnce(&mut Pen<'_>)) {
        let bounds = self.b(x, y, w, h);
        let (ox, oy, s) = (self.ox, self.oy, self.s);
        self.win
            .with_content_mask(Some(ContentMask { bounds }), |win| {
                f(&mut Pen { win, ox, oy, s })
            });
    }

    /// UI labels scale with the board but not with DEVICE_SCALE, so captions stay ~13px at 100%.
    fn text(&mut self, s: &str, x: f32, y: f32, size: f32, hex: u32, align: Align) {
        self.glyphs(s, x, y, size * 1.2 / DEVICE_SCALE, hex, UI_FONT, align);
    }

    fn mono(&mut self, s: &str, x: f32, y: f32, size: f32, hex: u32, align: Align) {
        self.glyphs(s, x, y, size, hex, theme::FONT_MONO, align);
    }

    /// Shape and paint one line with its vertical centre at `y`. Paints glyph by glyph because the
    /// device paints with only a `Window` (the board's `'static` canvas closure has no `App`).
    #[allow(clippy::too_many_arguments)]
    fn glyphs(&mut self, s: &str, x: f32, y: f32, size: f32, hex: u32, family: &'static str, align: Align) {
        let font_px = size * self.s;
        if s.is_empty() || font_px < MIN_TEXT_PX {
            return;
        }
        let color: Hsla = rgb(hex).into();
        let run = TextRun {
            len: s.len(),
            font: Font {
                family: family.into(),
                features: FontFeatures::default(),
                fallbacks: None,
                weight: FontWeight::MEDIUM,
                style: FontStyle::Normal,
            },
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = self
            .win
            .text_system()
            .shape_line(SharedString::from(s.to_string()), px(font_px), &[run], None);
        let width = line.width.as_f32();
        let anchor = self.ox + x * self.s;
        let left = match align {
            Align::Left => anchor,
            Align::Center => anchor - width * 0.5,
            Align::Right => anchor - width,
        };
        let ascent = line.ascent.as_f32();
        let baseline = self.oy + y * self.s - (ascent + line.descent.as_f32()) * 0.5 + ascent;
        for run in line.runs.iter() {
            for g in &run.glyphs {
                let origin = point(px(left + g.position.x.as_f32()), px(baseline + g.position.y.as_f32()));
                let _ = self.win.paint_glyph(origin, run.font_id, g.id, px(font_px), color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::LogicVec;

    fn snap(kind: ContraptionKind) -> DeviceSnapshot {
        DeviceSnapshot {
            kind,
            ..Default::default()
        }
    }

    /// Every machine. `paint` matches exhaustively, so each one has a scene; none is excluded.
    const ALL_KINDS: [ContraptionKind; 26] = {
        use ContraptionKind::*;
        [
            LaunchInterlock, HatchSensor, Airlock, DockingLatches, ReactorAlarm, CameraRouter,
            DeckLights, BitAbacus, ArcadeScoreboard, DepthGauge, MarqueeSign, PocketCalculator,
            ElevatorCall, PhotoFinish, DockingCodeLatch, ConveyorCounter, TickerTape, CargoLockers,
            VaultDoor, BaggageBelt, SevenSegBench, FlightComputer, SerialTerminal, OledPanel,
            LedStrip, Generic,
        ]
    };

    #[::core::prelude::v1::test]
    fn every_machine_has_a_board_sized_footprint() {
        for kind in ALL_KINDS {
            let (w, h) = snap(kind).world_size();
            // Whole grid cells (16 units each); terminal strip ≈ 12% of the design width.
            assert_eq!(w, DEVICE_W * DEVICE_SCALE, "{kind:?}");
            assert_eq!(w % 16.0, 0.0, "{kind:?}");
            assert_eq!(h % 16.0, 0.0, "{kind:?}");
        }
        assert!((TERMINAL_STRIP / DEVICE_W - 0.125).abs() < 0.01);
    }

    fn tick(pairs: &[(&str, u64)]) -> Tick {
        pairs.iter().map(|&(k, v)| (k.to_string(), Some(v))).collect()
    }

    #[::core::prelude::v1::test]
    fn counter_digits_follow_the_count() {
        let masks = digit_masks(Some(0xFE), 2, 16);
        assert_eq!(masks, vec![Some(seven_seg_bitmask(0xF)), Some(seven_seg_bitmask(0xE))]);
        assert_eq!(digit_masks(Some(255), 3, 10)[0], Some(seven_seg_bitmask(2)));
        assert_eq!(digit_masks(None, 2, 16), vec![None, None], "undriven shows dashes");
    }

    #[::core::prelude::v1::test]
    fn terminal_scrolls_and_wraps_as_bytes_arrive() {
        assert!(terminal_lines("", 4, 2).is_empty());
        assert_eq!(terminal_lines("BIT", 4, 2), vec!["BIT"]);
        assert_eq!(terminal_lines("BITLEVEL", 4, 2), vec!["BITL", "EVEL"]);
        assert_eq!(terminal_lines("BITLEVEL!", 4, 2), vec!["EVEL", "!"], "oldest line scrolls off");
        assert_eq!(terminal_lines("OK\n", 4, 2), vec!["OK", ""], "newline opens a fresh line");
    }

    #[::core::prelude::v1::test]
    fn sequential_history_reads_ticks_oldest_first() {
        let mut d = snap(ContraptionKind::VaultDoor);
        d.live.ticks = [1, 0, 1, 1, 0].iter().map(|&b| tick(&[("din", b)])).collect();
        assert_eq!(d.series("din", 4), vec![Some(0), Some(1), Some(1), Some(0)]);
        assert_eq!(d.series("din", 9).len(), 5);
    }

    #[::core::prelude::v1::test]
    fn lockers_fill_from_reads_and_clear_on_reset() {
        let mut d = snap(ContraptionKind::CargoLockers);
        d.live.ticks = vec![
            tick(&[("raddr1", 3), ("rdata1", 0x42), ("raddr2", 0), ("rdata2", 0)]),
            tick(&[("raddr1", 3), ("rdata1", 0x42), ("raddr2", 5), ("rdata2", 0x99)]),
        ];
        let cells = locker_values(&d);
        assert_eq!((cells[0], cells[3], cells[5], cells[1]), (Some(0), Some(0x42), Some(0x99), None));
        d.live.ticks.push(tick(&[("rst", 1), ("raddr1", 1), ("rdata1", 0)]));
        let cells = locker_values(&d);
        assert_eq!((cells[1], cells[3]), (Some(0), None), "reset forgets what was seen");
    }

    #[::core::prelude::v1::test]
    fn baggage_belt_replays_pushes_and_pops() {
        let mut d = snap(ContraptionKind::BaggageBelt);
        d.live.ticks = vec![
            tick(&[("rst", 1)]),
            tick(&[("push", 1), ("din", 0x11), ("empty", 0)]),
            tick(&[("push", 1), ("din", 0x22), ("empty", 0)]),
            tick(&[("pop", 1), ("empty", 0)]),
        ];
        assert_eq!(belt_queue(&d), vec![0x22]);
        d.live.outputs.insert("empty".into(), LogicVec::from_u64(1, 1));
        assert!(belt_queue(&d).is_empty(), "the circuit's EMPTY lamp wins");
    }

    #[::core::prelude::v1::test]
    fn ws2812_pulse_widths_decode_to_grb_colors() {
        // 0xFF, 0x00, 0xA5 as long (7) / short (3) high pulses.
        let bits = |b: u8| (0..8).rev().map(move |i| if b >> i & 1 == 1 { 7 } else { 3 });
        let runs: Vec<u64> = [0xFF, 0x00, 0xA5].into_iter().flat_map(bits).collect();
        let bytes = ws2812_bytes(&runs);
        assert_eq!(bytes, vec![0xFF, 0x00, 0xA5]);
        assert_eq!(ws2812_colors(&bytes), vec![0x00FFA5]);
        assert_eq!(hex_bytes(&bytes, 2), "FF 00 …");
    }

    #[::core::prelude::v1::test]
    fn snapshot_tracks_live_output_and_undriven_state() {
        let mut d = snap(ContraptionKind::HatchSensor);
        d.live.inputs.insert("a".into(), LogicVec::from_u64(0, 1));
        d.live.outputs.insert("y".into(), LogicVec::unknown(1));
        assert_eq!(d.lit("y"), None);
        assert_eq!(on_off(d.lit("y")), "–");
        d.live.outputs.insert("y".into(), LogicVec::from_u64(1, 1));
        assert_eq!(d.lit("y"), Some(true));
        assert!(!d.is_animating());
    }

    #[::core::prelude::v1::test]
    fn rotation_is_clockwise_on_screen() {
        let (x, y) = rot((1.0, 0.0), (0.0, 0.0), 90.0);
        assert!(x.abs() < 1e-5 && (y - 1.0).abs() < 1e-5);
    }
}
