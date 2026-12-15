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

use crate::contraptions::{self, ContraptionInputs, sentence_case, tween_bool};
use crate::controller::GameController;
use crate::hardware_displays::seven_seg_bitmask;
use crate::theme;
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
}

impl Default for DeviceSnapshot {
    fn default() -> Self {
        Self {
            kind: ContraptionKind::Generic,
            live: ContraptionInputs::default(),
            outputs: Vec::new(),
        }
    }
}

/// Machines with a flat on-board scene. Later tiers return `None` until they get one.
fn has_scene(kind: ContraptionKind) -> bool {
    use ContraptionKind::*;
    matches!(
        kind,
        LaunchInterlock
            | HatchSensor
            | Airlock
            | DockingLatches
            | ReactorAlarm
            | CameraRouter
            | DeckLights
            | BitAbacus
            | ArcadeScoreboard
            | DepthGauge
            | MarqueeSign
            | PocketCalculator
            | SevenSegBench
            | Generic
    )
}

pub fn snapshot(controller: &GameController) -> Option<DeviceSnapshot> {
    let kind = contraptions::infer_contraption_kind(controller);
    if !has_scene(kind) {
        return None;
    }
    let live = contraptions::live_inputs(controller);
    let outputs = live
        .outputs
        .keys()
        .map(|p| (p.clone(), sentence_case(&controller.port_display_label(p))))
        .collect();
    Some(DeviceSnapshot {
        kind,
        live,
        outputs,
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
            _ => scene_readouts(&mut p, d),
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
    let gap = dw * 0.3;
    let total = n as f32 * dw + (n - 1) as f32 * gap;
    let x0 = cx - total * 0.5;
    for k in 0..n {
        let mask = value.map(|v| {
            let digit = (v / 10u64.pow(n - 1 - k)) % 10;
            seven_seg_bitmask(digit as u8)
        });
        seven_seg(p, x0 + k as f32 * (dw + gap), y, dw, dh, mask);
    }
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

    #[::core::prelude::v1::test]
    fn tier1_machines_have_scenes_and_board_sized_footprints() {
        use ContraptionKind::*;
        for kind in [
            LaunchInterlock, HatchSensor, Airlock, DockingLatches, ReactorAlarm, CameraRouter,
            DeckLights, BitAbacus, ArcadeScoreboard, DepthGauge, MarqueeSign, PocketCalculator,
            SevenSegBench, Generic,
        ] {
            assert!(has_scene(kind));
            let (w, h) = snap(kind).world_size();
            // Whole grid cells (16 units each); terminal strip ≈ 12% of the design width.
            assert_eq!(w, DEVICE_W * DEVICE_SCALE);
            assert_eq!(w % 16.0, 0.0);
            assert_eq!(h % 16.0, 0.0);
            assert!((TERMINAL_STRIP / DEVICE_W - 0.125).abs() < 0.01);
        }
        assert!(!has_scene(OledPanel));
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
