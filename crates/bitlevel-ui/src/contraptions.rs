//! Machine bay: live interactive hardware contraptions for every mission (Phase 6 missions slot).
//!
//! Renders a 300px gunmetal avionics bay on the right edge of the workbench. Every level,
//! starting from 1.01, drives a tactile vector machine painted with GPUI `canvas` and
//! `PathBuilder`. Flipping a switch on the machine or on the PCB updates both immediately.

use crate::app::BitLevelApp;
use crate::controller::{AppScreen, GameController, palette_color_4bit};
use crate::hardware_displays;
use crate::materials::{self, Elevation, LampState, PlateKind};
use crate::theme;
use bitlevel_core::{LevelId, LogicVec, PortDir, ProtocolKind, TierId};
use bitlevel_curriculum::{ContraptionKind, LampColor, PortRole};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Width of the machine bay column.
pub const BAY_W: f32 = 300.0;

/// Docking clamp target code used by the 2.03 register vault annunciator.
const DOCKING_TARGET_CODE: u64 = 0x5A;

// ---------------------------------------------------------------------------
// Pure Frame Model & Tween Tracking
// ---------------------------------------------------------------------------

/// Snapshot of live circuit values and timestamps fed into [`frame`].
#[derive(Debug, Clone)]
pub struct ContraptionInputs {
    pub inputs: BTreeMap<String, LogicVec>,
    pub outputs: BTreeMap<String, LogicVec>,
    pub cycle: u64,
    pub last_changed: BTreeMap<String, Instant>,
    pub now: Instant,
    pub reduce_motion: bool,
    pub seven_seg: Option<u8>,
    pub pixel_fb: [u32; 256],
    pub pixel_fb_dirty: bool,
    pub serial_crt: String,
    pub demo_step: u8,
}

impl Default for ContraptionInputs {
    fn default() -> Self {
        Self {
            inputs: BTreeMap::new(),
            outputs: BTreeMap::new(),
            cycle: 0,
            last_changed: BTreeMap::new(),
            now: Instant::now(),
            reduce_motion: false,
            seven_seg: None,
            pixel_fb: [theme::STEEL_950; 256],
            pixel_fb_dirty: false,
            serial_crt: String::new(),
            demo_step: 0,
        }
    }
}

/// Pure, unit-tested visual state for one contraption frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ContraptionFrame {
    pub kind: ContraptionKind,
    pub title: String,
    /// Primary mechanical actuator position in `0.0..=1.0` (door open, hatch swing, bolts).
    pub primary_mech: f32,
    /// Secondary mechanism value in `0.0..=1.0` (pump pressure, fan phase, alignment).
    pub secondary_mech: f32,
    /// Convenience snapshots of up to 8 key inputs.
    pub in_vals: [u64; 8],
    /// Convenience snapshots of up to 8 key outputs.
    pub out_vals: [u64; 8],
    /// Primary rectangular backlit lamps shown on the machine bezel.
    pub lamps: Vec<(String, LampState)>,
    /// Segmented bar meters `(label, 0..=1 fill, lamp state)`.
    pub meters: Vec<(String, f32, LampState)>,
    /// Optional hex readout for 7-segment or register plates.
    pub readout_hex: Option<u16>,
    /// Optional signed readout (depth gauge).
    pub readout_signed: Option<i16>,
    /// `true` only while a mechanism tween or active alert chase is running.
    pub animating: bool,
}

/// Interactive region registered during canvas paint and hit-tested on click.
#[derive(Debug, Clone)]
enum HotspotAction {
    ToggleBit {
        port: String,
        bit: usize,
        width: usize,
    },
    SetValue {
        port: String,
        value: u64,
        width: usize,
    },
    StepClock,
    StepOledDemo,
}

#[derive(Default)]
struct TweenStore {
    level_id: Option<LevelId>,
    values: BTreeMap<String, u64>,
    changed_at: BTreeMap<String, Instant>,
    oled_demo_step: u8,
}

static TWEEN_STORE: OnceLock<Mutex<TweenStore>> = OnceLock::new();

fn tween_store() -> &'static Mutex<TweenStore> {
    TWEEN_STORE.get_or_init(|| Mutex::new(TweenStore::default()))
}

fn reduce_motion_enabled() -> bool {
    std::env::var("BITLEVEL_REDUCE_MOTION")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

fn port_u64(map: &BTreeMap<String, LogicVec>, key: &str) -> u64 {
    map.get(key)
        .and_then(|lv| lv.to_u128())
        .map(|v| v as u64)
        .unwrap_or(0)
}

fn port_bit(map: &BTreeMap<String, LogicVec>, key: &str) -> bool {
    (port_u64(map, key) & 1) != 0
}

fn first_output_u64(map: &BTreeMap<String, LogicVec>) -> u64 {
    map.values()
        .find_map(|lv| lv.to_u128())
        .map(|v| v as u64)
        .unwrap_or(0)
}

/// Compute eased `0.0..=1.0` position for a boolean mechanism driven by `port`.
/// Returns `(eased_position, still_animating)`.
fn tween_bool(inputs: &ContraptionInputs, port: &str, active: bool) -> (f32, bool) {
    let target = if active { 1.0 } else { 0.0 };
    if inputs.reduce_motion {
        return (target, false);
    }
    let Some(changed_at) = inputs.last_changed.get(port) else {
        return (target, false);
    };
    let dur_ms = theme::MOTION_MECH.as_secs_f32() * 1000.0;
    let elapsed_ms = inputs
        .now
        .saturating_duration_since(*changed_at)
        .as_secs_f32()
        * 1000.0;
    if elapsed_ms >= dur_ms || dur_ms <= 0.0 {
        return (target, false);
    }
    let eased = theme::ease_out_cubic(elapsed_ms / dur_ms);
    let pos = if active { eased } else { 1.0 - eased };
    (pos, true)
}

/// Infer the machine kind when `active_mission` is not populated yet or in a sandbox.
pub fn infer_contraption_kind(controller: &GameController) -> ContraptionKind {
    if let Some(mission) = &controller.active_mission {
        return mission.contraption;
    }

    if controller.screen == AppScreen::Sandbox {
        return match controller.active_sandbox_idx {
            Some(1) => ContraptionKind::FlightComputer,
            Some(2) | Some(3) => ContraptionKind::OledPanel,
            _ => ContraptionKind::SevenSegBench,
        };
    }

    match controller.active_level_id.0.as_str() {
        "1.01" => ContraptionKind::LaunchInterlock,
        "1.02" => ContraptionKind::HatchSensor,
        "1.03" => ContraptionKind::Airlock,
        "1.04" => ContraptionKind::DockingLatches,
        "1.05" => ContraptionKind::ReactorAlarm,
        "1.06" => ContraptionKind::CameraRouter,
        "1.07" => ContraptionKind::DeckLights,
        "1.08" | "3.01" => ContraptionKind::BitAbacus,
        "1.09" | "1.S1" => ContraptionKind::ArcadeScoreboard,
        "1.10" => ContraptionKind::DepthGauge,
        "1.11" => ContraptionKind::MarqueeSign,
        "1.12" | "T1-SKIP" => ContraptionKind::PocketCalculator,
        "1.S2" | "1.S3" => ContraptionKind::SevenSegBench,
        "2.01" => ContraptionKind::ElevatorCall,
        "2.02" => ContraptionKind::PhotoFinish,
        "2.03" => ContraptionKind::DockingCodeLatch,
        "2.04" | "2.S1" | "2.S2" | "T2-SKIP" => ContraptionKind::ConveyorCounter,
        "2.05" => ContraptionKind::TickerTape,
        "2.06" => ContraptionKind::CargoLockers,
        "2.08" => ContraptionKind::VaultDoor,
        "2.10" => ContraptionKind::BaggageBelt,
        "6.06" => ContraptionKind::LedStrip,
        "6.07" => ContraptionKind::SerialTerminal,
        "6.08" => ContraptionKind::OledPanel,
        _ => match controller.active_level().map(|l| l.tier) {
            Some(TierId::Tier3HdlBridge) => ContraptionKind::SevenSegBench,
            Some(TierId::Tier4CpuArch) => ContraptionKind::FlightComputer,
            Some(TierId::Tier5AssemblyC) => ContraptionKind::SerialTerminal,
            Some(TierId::Tier6ProtocolAsic) => match controller.active_protocol_hint {
                ProtocolKind::Spi => ContraptionKind::OledPanel,
                ProtocolKind::Ws2812b => ContraptionKind::LedStrip,
                ProtocolKind::Uart => ContraptionKind::SerialTerminal,
                _ => ContraptionKind::Generic,
            },
            _ => ContraptionKind::Generic,
        },
    }
}

/// Pure function mapping circuit values + timestamps to a [`ContraptionFrame`].
pub fn frame(kind: ContraptionKind, inputs: &ContraptionInputs) -> ContraptionFrame {
    let mut f = ContraptionFrame {
        kind,
        title: machine_title(kind).to_string(),
        primary_mech: 0.0,
        secondary_mech: 0.0,
        in_vals: [0; 8],
        out_vals: [0; 8],
        lamps: Vec::new(),
        meters: Vec::new(),
        readout_hex: None,
        readout_signed: None,
        animating: false,
    };

    match kind {
        ContraptionKind::LaunchInterlock => {
            let k1 = port_bit(&inputs.inputs, "a");
            let k2 = port_bit(&inputs.inputs, "b");
            let safe = port_bit(&inputs.outputs, "y");
            let open = !safe;
            let (door_pos, anim) = tween_bool(inputs, "y", open);
            f.primary_mech = door_pos;
            f.secondary_mech = if k1 && k2 { 1.0 } else { 0.0 };
            f.in_vals[0] = u64::from(k1);
            f.in_vals[1] = u64::from(k2);
            f.out_vals[0] = u64::from(safe);
            f.lamps.push((
                "SAFE".into(),
                if safe {
                    LampState::Amber
                } else {
                    LampState::Off
                },
            ));
            f.lamps.push((
                if open { "ARMED".into() } else { "LOCKED".into() },
                if open {
                    LampState::Red
                } else {
                    LampState::Green
                },
            ));
            f.animating = anim;
        }
        ContraptionKind::HatchSensor => {
            let shut = port_bit(&inputs.inputs, "a");
            let ajar = port_bit(&inputs.outputs, "y");
            let (swing, anim) = tween_bool(inputs, "y", ajar);
            f.primary_mech = swing;
            f.in_vals[0] = u64::from(shut);
            f.out_vals[0] = u64::from(ajar);
            f.lamps.push((
                "AJAR".into(),
                if ajar { LampState::Red } else { LampState::Off },
            ));
            f.lamps.push((
                "SEAL".into(),
                if shut {
                    LampState::Green
                } else {
                    LampState::Off
                },
            ));
            f.animating = anim;
        }
        ContraptionKind::Airlock => {
            let suit = port_bit(&inputs.inputs, "a");
            let cycle_btn = port_bit(&inputs.inputs, "b");
            let door = port_bit(&inputs.outputs, "and_out");
            let pump = port_bit(&inputs.outputs, "or_out");
            let (door_pos, a1) = tween_bool(inputs, "and_out", door);
            let (pump_lvl, a2) = tween_bool(inputs, "or_out", pump);
            f.primary_mech = door_pos;
            f.secondary_mech = pump_lvl;
            f.in_vals[0] = u64::from(suit);
            f.in_vals[1] = u64::from(cycle_btn);
            f.out_vals[0] = u64::from(door);
            f.out_vals[1] = u64::from(pump);
            f.lamps.push((
                "OUTER DOOR".into(),
                if door {
                    LampState::Green
                } else {
                    LampState::Off
                },
            ));
            f.lamps.push((
                "PUMP".into(),
                if pump {
                    LampState::Amber
                } else {
                    LampState::Off
                },
            ));
            f.meters.push((
                "CHAMBER PSI".into(),
                if pump { 0.85 } else { 0.12 },
                if pump {
                    LampState::Amber
                } else {
                    LampState::Ice
                },
            ));
            f.animating = a1 || a2;
        }
        ContraptionKind::DockingLatches => {
            let l_shut = port_bit(&inputs.inputs, "a");
            let r_shut = port_bit(&inputs.inputs, "b");
            let clear = port_bit(&inputs.outputs, "nor_out");
            let mis = port_bit(&inputs.outputs, "xor_out");
            let level = port_bit(&inputs.outputs, "xnor_out");
            let (l_pos, a1) = tween_bool(inputs, "a", l_shut);
            let (r_pos, a2) = tween_bool(inputs, "b", r_shut);
            f.primary_mech = l_pos;
            f.secondary_mech = r_pos;
            f.in_vals[0] = u64::from(l_shut);
            f.in_vals[1] = u64::from(r_shut);
            f.out_vals[0] = u64::from(clear);
            f.out_vals[1] = u64::from(mis);
            f.out_vals[2] = u64::from(level);
            f.lamps.push((
                "CLEAR".into(),
                if clear {
                    LampState::Green
                } else {
                    LampState::Off
                },
            ));
            f.lamps.push((
                "MISALIGNED".into(),
                if mis { LampState::Red } else { LampState::Off },
            ));
            f.lamps.push((
                "LEVEL".into(),
                if level {
                    LampState::Green
                } else {
                    LampState::Off
                },
            ));
            f.animating = a1 || a2;
        }
        ContraptionKind::ReactorAlarm => {
            let hot = port_bit(&inputs.inputs, "a");
            let low_cool = port_bit(&inputs.inputs, "b");
            let shield = port_bit(&inputs.inputs, "c");
            let rad = port_bit(&inputs.inputs, "d");
            let alarm = port_bit(&inputs.outputs, "alarm");
            let (lvl, anim) = tween_bool(inputs, "alarm", alarm);
            f.primary_mech = lvl;
            f.in_vals[0] = u64::from(hot);
            f.in_vals[1] = u64::from(low_cool);
            f.in_vals[2] = u64::from(shield);
            f.in_vals[3] = u64::from(rad);
            f.out_vals[0] = u64::from(alarm);
            f.meters.push((
                "CORE".into(),
                if hot { 0.92 } else { 0.28 },
                if hot { LampState::Red } else { LampState::Green },
            ));
            f.meters.push((
                "COOL".into(),
                if low_cool { 0.15 } else { 0.85 },
                if low_cool {
                    LampState::Amber
                } else {
                    LampState::Ice
                },
            ));
            f.meters.push((
                "SHLD".into(),
                if shield { 0.95 } else { 0.10 },
                if shield {
                    LampState::Green
                } else {
                    LampState::Red
                },
            ));
            f.meters.push((
                "RAD".into(),
                if rad { 0.88 } else { 0.12 },
                if rad { LampState::Red } else { LampState::Green },
            ));
            f.lamps.push((
                "KLAXON".into(),
                if alarm { LampState::Red } else { LampState::Off },
            ));
            f.animating = anim;
        }
        ContraptionKind::CameraRouter => {
            let d0 = port_bit(&inputs.inputs, "d0");
            let d1 = port_bit(&inputs.inputs, "d1");
            let d2 = port_bit(&inputs.inputs, "d2");
            let d3 = port_bit(&inputs.inputs, "d3");
            let sel = port_u64(&inputs.inputs, "sel") & 0x3;
            let y = port_bit(&inputs.outputs, "y");
            f.in_vals[0] = u64::from(d0);
            f.in_vals[1] = u64::from(d1);
            f.in_vals[2] = u64::from(d2);
            f.in_vals[3] = u64::from(d3);
            f.in_vals[4] = sel;
            f.out_vals[0] = u64::from(y);
            f.lamps.push((
                format!("CAM {}", sel + 1),
                LampState::Amber,
            ));
            f.lamps.push((
                "SIGNAL".into(),
                if y {
                    LampState::Green
                } else {
                    LampState::Off
                },
            ));
        }
        ContraptionKind::DeckLights => {
            let addr = port_u64(&inputs.inputs, "addr") & 0x7;
            let en = port_bit(&inputs.inputs, "en");
            let onehot = port_u64(&inputs.outputs, "onehot") & 0xFF;
            f.in_vals[0] = addr;
            f.in_vals[1] = u64::from(en);
            f.out_vals[0] = onehot;
            f.lamps.push((
                "BREAKER".into(),
                if en {
                    LampState::Amber
                } else {
                    LampState::Off
                },
            ));
            f.lamps.push((
                format!("DECK {addr}"),
                if onehot != 0 {
                    LampState::Green
                } else {
                    LampState::Off
                },
            ));
        }
        ContraptionKind::BitAbacus => {
            let a = port_bit(&inputs.inputs, "a");
            let b = port_bit(&inputs.inputs, "b");
            let cin = port_bit(&inputs.inputs, "cin");
            let sum = port_bit(&inputs.outputs, "sum");
            let cout = port_bit(&inputs.outputs, "cout");
            let (lever, anim) = tween_bool(inputs, "cout", cout);
            f.primary_mech = lever;
            f.in_vals[0] = u64::from(a);
            f.in_vals[1] = u64::from(b);
            f.in_vals[2] = u64::from(cin);
            f.out_vals[0] = u64::from(sum);
            f.out_vals[1] = u64::from(cout);
            f.lamps.push((
                "SUM".into(),
                if sum {
                    LampState::Green
                } else {
                    LampState::Off
                },
            ));
            f.lamps.push((
                "CARRY".into(),
                if cout {
                    LampState::Amber
                } else {
                    LampState::Off
                },
            ));
            f.animating = anim;
        }
        ContraptionKind::ArcadeScoreboard => {
            let sum = port_u64(&inputs.outputs, "sum") & 0xFF;
            let cout = port_bit(&inputs.outputs, "cout");
            f.out_vals[0] = sum;
            f.out_vals[1] = u64::from(cout);
            f.readout_hex = Some(sum as u16);
            f.lamps.push((
                "OVERFLOW".into(),
                if cout {
                    LampState::Red
                } else {
                    LampState::Off
                },
            ));
        }
        ContraptionKind::DepthGauge => {
            let res = (port_u64(&inputs.outputs, "res") & 0xFF) as u8;
            let signed_val = res as i8;
            let ovf = port_bit(&inputs.outputs, "overflow");
            let zero = port_bit(&inputs.outputs, "zero");
            f.out_vals[0] = u64::from(res);
            f.readout_hex = Some(u16::from(res));
            f.readout_signed = Some(i16::from(signed_val));
            f.primary_mech = ((f32::from(signed_val) + 128.0) / 255.0).clamp(0.0, 1.0);
            f.lamps.push((
                "LIMIT".into(),
                if ovf { LampState::Red } else { LampState::Off },
            ));
            f.lamps.push((
                "ZERO".into(),
                if zero {
                    LampState::Ice
                } else {
                    LampState::Off
                },
            ));
        }
        ContraptionKind::MarqueeSign => {
            let data = port_u64(&inputs.inputs, "data") & 0xFF;
            let shamt = port_u64(&inputs.inputs, "shamt") & 0x7;
            let right = port_bit(&inputs.inputs, "dir_right");
            let arith = port_bit(&inputs.inputs, "arith");
            let y = port_u64(&inputs.outputs, "y") & 0xFF;
            f.in_vals[0] = data;
            f.in_vals[1] = shamt;
            f.in_vals[2] = u64::from(right);
            f.in_vals[3] = u64::from(arith);
            f.out_vals[0] = y;
            f.readout_hex = Some(y as u16);
            f.lamps.push((
                if right { "SHIFT R".into() } else { "SHIFT L".into() },
                LampState::Amber,
            ));
            f.lamps.push((
                if arith { "ARITH".into() } else { "LOGIC".into() },
                if arith {
                    LampState::Ice
                } else {
                    LampState::Off
                },
            ));
        }
        ContraptionKind::PocketCalculator => {
            let op = port_u64(&inputs.inputs, "op") & 0x7;
            let y = port_u64(&inputs.outputs, "y") & 0xFF;
            let zero = port_bit(&inputs.outputs, "zero");
            let carry = port_bit(&inputs.outputs, "carry");
            f.in_vals[0] = op;
            f.out_vals[0] = y;
            f.readout_hex = Some(y as u16);
            f.lamps.push((
                "ZERO".into(),
                if zero {
                    LampState::Ice
                } else {
                    LampState::Off
                },
            ));
            f.lamps.push((
                "CARRY".into(),
                if carry {
                    LampState::Amber
                } else {
                    LampState::Off
                },
            ));
        }
        ContraptionKind::ElevatorCall => {
            let set = port_bit(&inputs.inputs, "s");
            let reset = port_bit(&inputs.inputs, "r");
            let q = port_bit(&inputs.outputs, "q");
            let q_n = port_bit(&inputs.outputs, "q_n");
            let (car_pos, anim) = tween_bool(inputs, "q", q);
            f.primary_mech = car_pos;
            f.in_vals[0] = u64::from(set);
            f.in_vals[1] = u64::from(reset);
            f.out_vals[0] = u64::from(q);
            f.out_vals[1] = u64::from(q_n);
            f.lamps.push((
                "CALL LIT".into(),
                if q { LampState::Amber } else { LampState::Off },
            ));
            f.lamps.push((
                "IDLE".into(),
                if q_n {
                    LampState::Green
                } else {
                    LampState::Off
                },
            ));
            f.animating = anim;
        }
        ContraptionKind::PhotoFinish => {
            let d = port_bit(&inputs.inputs, "d");
            let q = port_bit(&inputs.outputs, "q");
            let (shutter, anim) = tween_bool(inputs, "q", q);
            f.primary_mech = shutter;
            f.in_vals[0] = u64::from(d);
            f.out_vals[0] = u64::from(q);
            f.lamps.push((
                "SENSOR".into(),
                if d { LampState::Amber } else { LampState::Off },
            ));
            f.lamps.push((
                "CAPTURED".into(),
                if q {
                    LampState::Green
                } else {
                    LampState::Off
                },
            ));
            f.animating = anim;
        }
        ContraptionKind::DockingCodeLatch => {
            let rst = port_bit(&inputs.inputs, "rst");
            let we = port_bit(&inputs.inputs, "we");
            let d = port_u64(&inputs.inputs, "d") & 0xFF;
            let q = port_u64(&inputs.outputs, "q") & 0xFF;
            let locked = q != 0;
            let target_match = q == DOCKING_TARGET_CODE;
            let (clamp, anim) = tween_bool(inputs, "q", locked);
            f.primary_mech = clamp;
            f.in_vals[0] = u64::from(rst);
            f.in_vals[1] = u64::from(we);
            f.in_vals[2] = d;
            f.out_vals[0] = q;
            f.readout_hex = Some(q as u16);
            f.lamps.push((
                if target_match {
                    "TARGET MATCH".into()
                } else if locked {
                    "CLAMP HELD".into()
                } else {
                    "RELEASED".into()
                },
                if target_match {
                    LampState::Green
                } else if locked {
                    LampState::Amber
                } else {
                    LampState::Off
                },
            ));
            f.lamps.push((
                "STORE".into(),
                if we {
                    LampState::Amber
                } else {
                    LampState::Off
                },
            ));
            f.animating = anim;
        }
        ContraptionKind::ConveyorCounter => {
            let count = if inputs.outputs.contains_key("count") {
                port_u64(&inputs.outputs, "count")
            } else if inputs.outputs.contains_key("rnd") {
                port_u64(&inputs.outputs, "rnd")
            } else if inputs.outputs.contains_key("press_count") {
                port_u64(&inputs.outputs, "press_count")
            } else {
                first_output_u64(&inputs.outputs)
            } & 0xFF;
            let tick = port_bit(&inputs.outputs, "tick") || port_bit(&inputs.outputs, "pwm");
            f.out_vals[0] = count;
            f.out_vals[1] = u64::from(tick);
            f.readout_hex = Some(count as u16);
            f.primary_mech = ((count % 8) as f32) / 8.0;
            f.lamps.push((
                "TICK".into(),
                if tick {
                    LampState::Amber
                } else {
                    LampState::Off
                },
            ));
        }
        ContraptionKind::TickerTape => {
            let pout = port_u64(&inputs.outputs, "pout") & 0xFF;
            let sout = port_bit(&inputs.outputs, "sout");
            f.out_vals[0] = pout;
            f.out_vals[1] = u64::from(sout);
            f.readout_hex = Some(pout as u16);
            f.lamps.push((
                "SOUT".into(),
                if sout {
                    LampState::Green
                } else {
                    LampState::Off
                },
            ));
        }
        ContraptionKind::CargoLockers => {
            let waddr = port_u64(&inputs.inputs, "waddr") & 0x7;
            let r1 = port_u64(&inputs.inputs, "raddr1") & 0x7;
            let r2 = port_u64(&inputs.inputs, "raddr2") & 0x7;
            let we = port_bit(&inputs.inputs, "we");
            let d1 = port_u64(&inputs.outputs, "rdata1") & 0xFF;
            let d2 = port_u64(&inputs.outputs, "rdata2") & 0xFF;
            f.in_vals[0] = waddr;
            f.in_vals[1] = r1;
            f.in_vals[2] = r2;
            f.in_vals[3] = u64::from(we);
            f.out_vals[0] = d1;
            f.out_vals[1] = d2;
            f.readout_hex = Some(d1 as u16);
            f.lamps.push((
                format!("R1:0x{d1:02X}"),
                LampState::Amber,
            ));
            f.lamps.push((
                format!("R2:0x{d2:02X}"),
                LampState::Ice,
            ));
        }
        ContraptionKind::VaultDoor => {
            let din = port_bit(&inputs.inputs, "din");
            let matched = port_bit(&inputs.outputs, "match_out");
            let (bolts, anim) = tween_bool(inputs, "match_out", matched);
            f.primary_mech = bolts;
            f.in_vals[0] = u64::from(din);
            f.out_vals[0] = u64::from(matched);
            f.lamps.push((
                if matched {
                    "VAULT OPEN".into()
                } else {
                    "LOCKED".into()
                },
                if matched {
                    LampState::Green
                } else {
                    LampState::Red
                },
            ));
            f.animating = anim;
        }
        ContraptionKind::BaggageBelt => {
            let dout = port_u64(&inputs.outputs, "dout") & 0xFF;
            let full = port_bit(&inputs.outputs, "full");
            let empty = port_bit(&inputs.outputs, "empty");
            f.out_vals[0] = dout;
            f.out_vals[1] = u64::from(full);
            f.out_vals[2] = u64::from(empty);
            f.readout_hex = Some(dout as u16);
            f.lamps.push((
                "FULL".into(),
                if full { LampState::Red } else { LampState::Off },
            ));
            f.lamps.push((
                "EMPTY".into(),
                if empty {
                    LampState::Amber
                } else {
                    LampState::Off
                },
            ));
        }
        ContraptionKind::SevenSegBench => {
            let val = inputs
                .seven_seg
                .map(u64::from)
                .unwrap_or_else(|| first_output_u64(&inputs.outputs) & 0xFF);
            f.out_vals[0] = val;
            f.readout_hex = Some(val as u16);
            f.lamps.push((
                "TELEMETRY".into(),
                if val != 0 {
                    LampState::Amber
                } else {
                    LampState::Off
                },
            ));
        }
        ContraptionKind::FlightComputer => {
            let halted = port_bit(&inputs.outputs, "halted");
            let pc = port_u64(&inputs.outputs, "pc") & 0xFFFF;
            let mmio = port_u64(&inputs.outputs, "mmio_out") & 0xFFFF;
            let display_val = if mmio != 0 { mmio } else { pc };
            f.out_vals[0] = display_val;
            f.readout_hex = Some(display_val as u16);
            f.lamps.push((
                if halted { "HALTED".into() } else { "RUN".into() },
                if halted {
                    LampState::Amber
                } else {
                    LampState::Green
                },
            ));
        }
        ContraptionKind::SerialTerminal => {
            let bytes = inputs.serial_crt.len();
            f.out_vals[0] = bytes as u64;
            f.lamps.push((
                "RX/TX".into(),
                if bytes > 0 {
                    LampState::Green
                } else {
                    LampState::Off
                },
            ));
        }
        ContraptionKind::OledPanel => {
            f.lamps.push((
                "OLED 16X16".into(),
                if inputs.pixel_fb_dirty {
                    LampState::Green
                } else {
                    LampState::Ice
                },
            ));
        }
        ContraptionKind::LedStrip => {
            let uo = port_u64(&inputs.outputs, "uo_out") & 0xFF;
            let uio = port_u64(&inputs.outputs, "uio") & 0xFF;
            let pattern = if uo != 0 { uo } else { uio };
            f.out_vals[0] = pattern;
            f.lamps.push((
                "WS2812B".into(),
                if pattern != 0 {
                    LampState::Green
                } else {
                    LampState::Amber
                },
            ));
        }
        ContraptionKind::Generic => {
            let val = inputs
                .seven_seg
                .map(u64::from)
                .unwrap_or_else(|| first_output_u64(&inputs.outputs));
            f.out_vals[0] = val;
            f.readout_hex = Some((val & 0xFF) as u16);
            for (name, lv) in inputs.outputs.iter().take(4) {
                let on = lv.to_u128().unwrap_or(0) != 0;
                f.lamps.push((
                    name.to_uppercase(),
                    if on {
                        LampState::Green
                    } else {
                        LampState::Off
                    },
                ));
            }
        }
    }

    f
}

fn machine_title(kind: ContraptionKind) -> &'static str {
    match kind {
        ContraptionKind::LaunchInterlock => "LAUNCH SILO 4",
        ContraptionKind::HatchSensor => "CARGO HATCH",
        ContraptionKind::Airlock => "AIRLOCK CHAMBER",
        ContraptionKind::DockingLatches => "DOCKING COLLAR",
        ContraptionKind::ReactorAlarm => "REACTOR MONITOR",
        ContraptionKind::CameraRouter => "SECURITY ROUTER",
        ContraptionKind::DeckLights => "DECK BREAKERS",
        ContraptionKind::BitAbacus => "BIT ABACUS",
        ContraptionKind::ArcadeScoreboard => "TELEMETRY COUNTER",
        ContraptionKind::DepthGauge => "DEPTH GAUGE",
        ContraptionKind::MarqueeSign => "LED MARQUEE",
        ContraptionKind::PocketCalculator => "FLIGHT ALU",
        ContraptionKind::ElevatorCall => "LIFT SHAFT",
        ContraptionKind::PhotoFinish => "OPTICAL SHUTTER",
        ContraptionKind::DockingCodeLatch => "DOCKING CLAMP",
        ContraptionKind::ConveyorCounter => "CARGO CONVEYOR",
        ContraptionKind::TickerTape => "SERIAL TICKER",
        ContraptionKind::CargoLockers => "CARGO LOCKERS",
        ContraptionKind::VaultDoor => "VAULT BULKHEAD",
        ContraptionKind::BaggageBelt => "BAGGAGE BELT",
        ContraptionKind::SevenSegBench => "7-SEG TELEMETRY",
        ContraptionKind::FlightComputer => "BL-16 FLIGHT UNIT",
        ContraptionKind::SerialTerminal => "FLIGHT CRT",
        ContraptionKind::OledPanel => "OLED INSTRUMENT",
        ContraptionKind::LedStrip => "WS2812B STRIP",
        ContraptionKind::Generic => "TEST FIXTURE",
    }
}

// ---------------------------------------------------------------------------
// Public Machine Bay Entry Point
// ---------------------------------------------------------------------------

/// Render the live 300px Machine Bay. Always visible on every active level including 1.01.
pub fn render_bay(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    let kind = infer_contraption_kind(&app.controller);
    let now = Instant::now();

    // Collect live input & output values and update transition timestamps.
    let mut in_map = app.controller.input_port_states.clone();
    let mut out_map: BTreeMap<String, LogicVec> = BTreeMap::new();
    let (ports, scope_id) = if app.controller.screen == AppScreen::Sandbox {
        let preset = app
            .controller
            .active_sandbox_idx
            .and_then(|i| app.controller.sandbox_presets.get(i));
        let ports = preset.map(|p| p.ports.clone()).unwrap_or_default();
        let scope = preset
            .map(|p| LevelId::new(p.id.as_str()))
            .unwrap_or_else(|| app.controller.active_level_id.clone());
        (ports, scope)
    } else {
        let ports = app
            .controller
            .active_level()
            .map(|l| l.ports.clone())
            .unwrap_or_default();
        (ports, app.controller.active_level_id.clone())
    };

    for p in &ports {
        match p.dir {
            PortDir::Input => {
                in_map
                    .entry(p.name.clone())
                    .or_insert_with(|| LogicVec::from_u64(0, p.width));
            }
            PortDir::Output | PortDir::InOut => {
                let val = app
                    .controller
                    .output_value(&p.name)
                    .unwrap_or_else(|| LogicVec::from_u64(0, p.width));
                out_map.insert(p.name.clone(), val);
            }
        }
    }

    let (last_changed, demo_step) = {
        let mut store = tween_store().lock().unwrap_or_else(|e| e.into_inner());
        if store.level_id.as_ref() != Some(&scope_id) {
            store.level_id = Some(scope_id);
            store.values.clear();
            store.changed_at.clear();
        }
        for (k, v) in in_map.iter().chain(out_map.iter()) {
            let num = v.to_u128().unwrap_or(0) as u64;
            match store.values.get(k) {
                Some(&prev) if prev == num => {}
                Some(_) => {
                    store.values.insert(k.clone(), num);
                    store.changed_at.insert(k.clone(), now);
                }
                None => {
                    store.values.insert(k.clone(), num);
                }
            }
        }
        (store.changed_at.clone(), store.oled_demo_step)
    };

    let c_inputs = ContraptionInputs {
        inputs: in_map.clone(),
        outputs: out_map.clone(),
        cycle: app.controller.waveform.total_cycles,
        last_changed,
        now,
        reduce_motion: reduce_motion_enabled(),
        seven_seg: app.controller.hardware_displays.seven_seg_value,
        pixel_fb: app.controller.hardware_displays.pixel_fb,
        pixel_fb_dirty: app.controller.hardware_displays.pixel_fb_dirty,
        serial_crt: app.controller.hardware_displays.serial_crt.clone(),
        demo_step,
    };

    let c_frame = frame(kind, &c_inputs);
    if c_frame.animating {
        window.request_animation_frame();
    }

type HotspotList = Rc<RefCell<Vec<(Bounds<Pixels>, HotspotAction)>>>;

    let hotspots: HotspotList = Rc::new(RefCell::new(Vec::new()));
    let hotspots_paint = hotspots.clone();
    let hotspots_click = hotspots.clone();

    let paint_frame = c_frame.clone();
    let paint_inputs = c_inputs.clone();

    let machine_canvas = canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let mut hs = hotspots_paint.borrow_mut();
            hs.clear();
            paint_contraption_scene(bounds, &paint_frame, &paint_inputs, &mut hs, window, cx);
        },
    )
    .size_full();

    // Corner mounting screws painted on the bay shell.
    let bay_screws = canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            let x0 = bounds.origin.x.as_f32();
            let y0 = bounds.origin.y.as_f32();
            let w = bounds.size.width.as_f32();
            let h = bounds.size.height.as_f32();
            let inset = 8.0;
            materials::paint_hex_screw(window, point(px(x0 + inset), px(y0 + inset)), 7.0);
            materials::paint_hex_screw(window, point(px(x0 + w - inset), px(y0 + inset)), 7.0);
            materials::paint_hex_screw(window, point(px(x0 + inset), px(y0 + h - inset)), 7.0);
            materials::paint_hex_screw(
                window,
                point(px(x0 + w - inset), px(y0 + h - inset)),
                7.0,
            );
        },
    )
    .absolute()
    .inset_0();

    let controls_section = render_hardware_controls(app, &ports, &in_map, cx);
    let port_map_footer = render_port_map_footer(app, &ports, &in_map, &out_map);

    let bay = materials::panel(Elevation::Raised)
        .id("machine-bay-shell")
        .relative()
        .v_flex()
        .w(px(BAY_W))
        .h_full()
        .overflow_hidden()
        .rounded(px(0.0))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::STEEL_800), 0.0),
            linear_color_stop(rgb(theme::STEEL_900), 1.0),
        ))
        .border_l_1()
        .border_color(rgb(theme::STEEL_500))
        .child(bay_screws)
        // Engraved header strip
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .h(px(36.0))
                .px_4()
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(rgb(theme::STEEL_700), 0.0),
                    linear_color_stop(rgb(theme::STEEL_800), 1.0),
                ))
                .border_b_1()
                .border_color(rgb(theme::STEEL_500))
                .child(
                    div()
                        .font_family(theme::FONT_DISPLAY)
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(theme::T13))
                        .text_color(rgb(theme::INK))
                        .child(format!("MACHINE · {}", c_frame.title)),
                )
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::COPPER_HI))
                        .child(app.controller.active_level_id.0.clone()),
                ),
        )
        // Recessed live contraption viewport (interactive canvas)
        .child(
            div()
                .id("machine-bay-canvas-well")
                .relative()
                .mx_3()
                .mt_3()
                .h(px(236.0))
                .flex_shrink_0()
                .rounded(px(3.0))
                .overflow_hidden()
                .bg(rgb(theme::STEEL_950))
                .border_1()
                .border_color(rgb(theme::STEEL_500))
                .cursor(CursorStyle::Arrow)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                        let action = {
                            let hs = hotspots_click.borrow();
                            hs.iter()
                                .find(|(b, _)| b.contains(&ev.position))
                                .map(|(_, a)| a.clone())
                        };
                        if let Some(act) = action {
                            apply_hotspot_action(app, act, cx);
                        }
                    }),
                )
                .child(machine_canvas),
        )
        // Backlit annunciator status strip
        .when(!c_frame.lamps.is_empty(), |col| {
            col.child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_1p5()
                    .px_3()
                    .pt_2p5()
                    .children(c_frame.lamps.iter().map(|(label, state)| {
                        materials::annunciator(label.clone(), *state, 86.0, 22.0)
                    })),
            )
        })
        // Tactile hardware controls bound directly to controller.set_input_value / step_clock
        .child(
            div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .px_3()
                .py_2p5()
                .gap_2()
                .child(controls_section)
                .child(port_map_footer),
        );

    Some(bay.into_any_element())
}

fn apply_hotspot_action(
    app: &mut BitLevelApp,
    action: HotspotAction,
    cx: &mut Context<BitLevelApp>,
) {
    match action {
        HotspotAction::ToggleBit { port, bit, width } => {
            let cur = app
                .controller
                .input_value(&port)
                .and_then(|v| v.to_u128())
                .unwrap_or(0) as u64;
            let mask = if width >= 64 {
                u64::MAX
            } else {
                (1u64 << width) - 1
            };
            let next = (cur ^ (1u64 << bit)) & mask;
            app.controller
                .set_input_value(&port, LogicVec::from_u64(next, width));
            cx.notify();
        }
        HotspotAction::SetValue { port, value, width } => {
            app.controller
                .set_input_value(&port, LogicVec::from_u64(value, width));
            cx.notify();
        }
        HotspotAction::StepClock => {
            app.controller.step_clock();
            cx.notify();
        }
        HotspotAction::StepOledDemo => {
            let next_step = {
                let mut store = tween_store().lock().unwrap_or_else(|e| e.into_inner());
                store.oled_demo_step = store.oled_demo_step.wrapping_add(1);
                store.oled_demo_step
            };
            hardware_displays::render_oled_demo_frame(
                &mut app.controller.hardware_displays.pixel_fb,
                next_step,
            );
            app.controller.hardware_displays.pixel_fb_dirty = true;
            cx.notify();
        }
    }
}

// ---------------------------------------------------------------------------
// Tactile Machine Bay Controls & Port Map Footer
// ---------------------------------------------------------------------------

fn render_hardware_controls(
    app: &BitLevelApp,
    ports: &[bitlevel_core::PortDef],
    in_map: &BTreeMap<String, LogicVec>,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let input_ports: Vec<&bitlevel_core::PortDef> =
        ports.iter().filter(|p| p.dir == PortDir::Input).collect();

    if input_ports.is_empty() {
        return div();
    }

    let mut panel = materials::well()
        .v_flex()
        .p_2()
        .gap_1p5()
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(materials::engraved("BENCH CONTROLS", theme::T11))
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::INK_3))
                        .child("LIVE SYNC"),
                ),
        );

    for port in input_ports.into_iter().take(6) {
        let p_name = port.name.clone();
        let width = port.width;
        let display_label = app.controller.port_display_label(&p_name);
        let cur_val = port_u64(in_map, &p_name);
        let is_clock = p_name == "clk"
            || app
                .controller
                .active_mission
                .as_ref()
                .and_then(|m| m.label_for(&p_name))
                .is_some_and(|pl| pl.role == PortRole::Clock);

        if is_clock {
            panel = panel.child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .text_color(rgb(theme::INK_2))
                            .child(format!("{display_label} ({p_name})")),
                    )
                    .child(
                        materials::plate_button(
                            SharedString::from(format!("bay-clk-{p_name}")),
                            "TICK CLK",
                            PlateKind::Primary,
                            false,
                        )
                        .h(px(24.0))
                        .px_2p5()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.step_clock();
                            cx.notify();
                        })),
                    ),
            );
        } else if width == 1 {
            let on = (cur_val & 1) != 0;
            let click_port = p_name.clone();
            panel = panel.child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .text_color(rgb(theme::INK_2))
                            .child(display_label),
                    )
                    .child(
                        materials::plate_button(
                            SharedString::from(format!("bay-sw-{p_name}")),
                            if on { "ON · 1" } else { "OFF · 0" },
                            if on {
                                PlateKind::Primary
                            } else {
                                PlateKind::Secondary
                            },
                            on,
                        )
                        .h(px(24.0))
                        .w(px(74.0))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let cur = app
                                .controller
                                .input_value(&click_port)
                                .and_then(|v| v.to_u128())
                                .unwrap_or(0) as u64;
                            let next = (cur ^ 1) & 1;
                            app.controller
                                .set_input_value(&click_port, LogicVec::from_u64(next, 1));
                            cx.notify();
                        })),
                    ),
            );
        } else if width <= 8 {
            // Tactile DIP switch bank row (up to 8 bits, MSB left to LSB right)
            let mut dip_row = div().h_flex().items_center().gap(px(3.0));
            for bit in (0..width).rev() {
                let bit_on = ((cur_val >> bit) & 1) != 0;
                let click_port = p_name.clone();
                dip_row = dip_row.child(
                    div()
                        .id(SharedString::from(format!("bay-dip-{p_name}-{bit}")))
                        .h_flex()
                        .items_center()
                        .justify_center()
                        .w(px(22.0))
                        .h(px(22.0))
                        .rounded(px(2.0))
                        .cursor(CursorStyle::Arrow)
                        .bg(rgb(if bit_on {
                            theme::LAMP_AMBER_TOP
                        } else {
                            theme::LAMP_OFF
                        }))
                        .border_1()
                        .border_color(rgb(if bit_on {
                            theme::AMBER
                        } else {
                            theme::STEEL_500
                        }))
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(if bit_on {
                            theme::STEEL_950
                        } else {
                            theme::INK_3
                        }))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let cur = app
                                .controller
                                .input_value(&click_port)
                                .and_then(|v| v.to_u128())
                                .unwrap_or(0) as u64;
                            let mask = (1u64 << width) - 1;
                            let next = (cur ^ (1u64 << bit)) & mask;
                            app.controller
                                .set_input_value(&click_port, LogicVec::from_u64(next, width));
                            cx.notify();
                        }))
                        .child(if bit_on { "1" } else { "0" }),
                );
            }
            panel = panel.child(
                div()
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(theme::T11))
                                    .text_color(rgb(theme::INK_2))
                                    .child(display_label),
                            )
                            .child(
                                div()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(theme::T11))
                                    .text_color(rgb(theme::AMBER))
                                    .child(format!("0x{cur_val:02X}")),
                            ),
                    )
                    .child(dip_row),
            );
        } else {
            // Wide bus (>8 bit): quick increment/zero buttons + hex plate
            let inc_port = p_name.clone();
            let clr_port = p_name.clone();
            panel = panel.child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .text_color(rgb(theme::INK_2))
                            .child(format!("{display_label} 0x{cur_val:04X}")),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                materials::plate_button(
                                    SharedString::from(format!("bay-inc-{p_name}")),
                                    "+1",
                                    PlateKind::Secondary,
                                    false,
                                )
                                .h(px(22.0))
                                .px_2()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    let cur = app
                                        .controller
                                        .input_value(&inc_port)
                                        .and_then(|v| v.to_u128())
                                        .unwrap_or(0)
                                        as u64;
                                    let mask = if width >= 64 {
                                        u64::MAX
                                    } else {
                                        (1u64 << width) - 1
                                    };
                                    app.controller.set_input_value(
                                        &inc_port,
                                        LogicVec::from_u64(cur.wrapping_add(1) & mask, width),
                                    );
                                    cx.notify();
                                })),
                            )
                            .child(
                                materials::plate_button(
                                    SharedString::from(format!("bay-clr-{p_name}")),
                                    "0",
                                    PlateKind::Ghost,
                                    false,
                                )
                                .h(px(22.0))
                                .px_2()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.controller
                                        .set_input_value(&clr_port, LogicVec::from_u64(0, width));
                                    cx.notify();
                                })),
                            ),
                    ),
            );
        }
    }

    panel
}

fn render_port_map_footer(
    app: &BitLevelApp,
    ports: &[bitlevel_core::PortDef],
    in_map: &BTreeMap<String, LogicVec>,
    out_map: &BTreeMap<String, LogicVec>,
) -> Div {
    let mut footer = div()
        .v_flex()
        .gap_1()
        .pt_1()
        .border_t_1()
        .border_color(rgb(theme::STEEL_500))
        .child(materials::engraved("SIGNAL MAP", theme::T11));

    for port in ports.iter().take(6) {
        let label = app.controller.port_display_label(&port.name);
        let (arrow, val_opt) = match port.dir {
            PortDir::Input => ("->", in_map.get(&port.name)),
            PortDir::Output | PortDir::InOut => ("<-", out_map.get(&port.name)),
        };
        let active = val_opt.and_then(|v| v.to_u128()).unwrap_or(0) != 0;
        let val_text = if port.width == 1 {
            if active { "1".to_string() } else { "0".to_string() }
        } else {
            let raw = val_opt.and_then(|v| v.to_u128()).unwrap_or(0);
            format!("0x{raw:02X}")
        };

        let lamp_hex = if active {
            match port.dir {
                PortDir::Input => theme::AMBER,
                PortDir::Output | PortDir::InOut => theme::SIG_ONE,
            }
        } else {
            theme::LAMP_OFF
        };

        footer = footer.child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T11))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .w(px(8.0))
                                .h(px(12.0))
                                .rounded(px(1.0))
                                .bg(rgb(lamp_hex))
                                .border_1()
                                .border_color(rgb(theme::STEEL_500)),
                        )
                        .child(
                            div()
                                .text_color(rgb(theme::INK_2))
                                .child(format!("{label} {arrow} {}", port.name)),
                        ),
                )
                .child(
                    div()
                        .text_color(rgb(if active {
                            theme::INK
                        } else {
                            theme::INK_3
                        }))
                        .child(val_text),
                ),
        );
    }

    footer
}

// ---------------------------------------------------------------------------
// Canvas Painters (All 26 Contraption Kinds, Zero Circles)
// ---------------------------------------------------------------------------

fn paint_contraption_scene(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    inputs: &ContraptionInputs,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    // Base dark steel bay interior + subtle upper specular bevel.
    window.paint_quad(fill(
        bounds,
        linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::STEEL_900), 0.0),
            linear_color_stop(rgb(theme::STEEL_950), 1.0),
        ),
    ));

    match frame.kind {
        ContraptionKind::LaunchInterlock => {
            paint_launch_interlock(bounds, frame, hotspots, window, cx)
        }
        ContraptionKind::HatchSensor => paint_hatch_sensor(bounds, frame, hotspots, window, cx),
        ContraptionKind::Airlock => paint_airlock(bounds, frame, hotspots, window, cx),
        ContraptionKind::DockingLatches => {
            paint_docking_latches(bounds, frame, hotspots, window, cx)
        }
        ContraptionKind::ReactorAlarm => paint_reactor_alarm(bounds, frame, hotspots, window, cx),
        ContraptionKind::CameraRouter => paint_camera_router(bounds, frame, hotspots, window, cx),
        ContraptionKind::DeckLights => paint_deck_lights(bounds, frame, window, cx),
        ContraptionKind::BitAbacus => paint_bit_abacus(bounds, frame, hotspots, window, cx),
        ContraptionKind::ArcadeScoreboard => paint_scoreboard(bounds, frame, window, cx),
        ContraptionKind::DepthGauge => paint_depth_gauge(bounds, frame, window, cx),
        ContraptionKind::MarqueeSign => paint_marquee_sign(bounds, frame, window, cx),
        ContraptionKind::PocketCalculator => {
            paint_pocket_calculator(bounds, frame, hotspots, window, cx)
        }
        ContraptionKind::ElevatorCall => paint_elevator_call(bounds, frame, hotspots, window, cx),
        ContraptionKind::PhotoFinish => paint_photo_finish(bounds, frame, hotspots, window, cx),
        ContraptionKind::DockingCodeLatch => {
            paint_docking_code_latch(bounds, frame, hotspots, window, cx)
        }
        ContraptionKind::ConveyorCounter => {
            paint_conveyor_counter(bounds, frame, hotspots, window, cx)
        }
        ContraptionKind::TickerTape => paint_ticker_tape(bounds, frame, window, cx),
        ContraptionKind::CargoLockers => paint_cargo_lockers(bounds, frame, window, cx),
        ContraptionKind::VaultDoor => paint_vault_door(bounds, frame, window, cx),
        ContraptionKind::BaggageBelt => paint_baggage_belt(bounds, frame, window, cx),
        ContraptionKind::SevenSegBench => paint_seven_seg_bench(bounds, frame, window, cx),
        ContraptionKind::FlightComputer => {
            paint_flight_computer(bounds, frame, inputs, hotspots, window, cx)
        }
        ContraptionKind::SerialTerminal => paint_serial_terminal(bounds, inputs, window, cx),
        ContraptionKind::OledPanel => paint_oled_panel(bounds, inputs, hotspots, window, cx),
        ContraptionKind::LedStrip => paint_led_strip(bounds, frame, window, cx),
        ContraptionKind::Generic => paint_generic_fixture(bounds, frame, window, cx),
    }
}

/// 1.01 Launch Interlock: sliding steel blast doors, hazard stripes, rotatable key switches, SAFE lamp.
fn paint_launch_interlock(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let safe = frame.out_vals[0] != 0;
    let k1 = frame.in_vals[0] != 0;
    let k2 = frame.in_vals[1] != 0;
    let open = frame.primary_mech;

    // Top hazard border strip
    let hazard_top = rect_px(x + 8.0, y + 8.0, w - 16.0, 12.0);
    paint_diagonal_hazard(window, hazard_top, theme::AMBER, theme::STEEL_950);

    // Recessed silo shaft chamber
    let shaft = rect_px(x + 14.0, y + 26.0, w - 28.0, 114.0);
    window.paint_quad(quad(
        shaft,
        px(2.0),
        rgb(if open > 0.2 { 0x1E120B } else { theme::STEEL_950 }),
        px(1.5),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));

    // Illuminated launch tube interior revealed as doors slide apart
    let inner_x = shaft.origin.x.as_f32() + 10.0;
    let inner_y = shaft.origin.y.as_f32() + 10.0;
    let inner_w = shaft.size.width.as_f32() - 20.0;
    let inner_h = shaft.size.height.as_f32() - 20.0;
    let glow_alpha = (0.12 + 0.55 * open).clamp(0.0, 1.0);
    window.paint_quad(fill(
        rect_px(inner_x, inner_y, inner_w, inner_h),
        linear_gradient(
            180.0,
            linear_color_stop(theme::rgba_hex(theme::SIG_X, glow_alpha), 0.0),
            linear_color_stop(theme::rgba_hex(theme::AMBER, glow_alpha * 0.6), 1.0),
        ),
    ));

    // Rocket nosecone silhouette inside shaft (visible when blast doors open)
    let cx_mid = x + w * 0.5;
    let mut nose = PathBuilder::fill();
    nose.add_polygon(
        &[
            point(px(cx_mid), px(inner_y + 8.0)),
            point(px(cx_mid + 16.0), px(inner_y + 38.0)),
            point(px(cx_mid + 16.0), px(inner_y + inner_h - 6.0)),
            point(px(cx_mid - 16.0), px(inner_y + inner_h - 6.0)),
            point(px(cx_mid - 16.0), px(inner_y + 38.0)),
        ],
        true,
    );
    if let Ok(path) = nose.build() {
        window.paint_path(path, rgb(theme::STEEL_600));
    }
    paint_canvas_text(
        window,
        cx,
        if safe { "SILO LOCKED" } else { "LAUNCH READY" },
        point(px(cx_mid), px(inner_y + inner_h * 0.55)),
        theme::T11,
        theme::FONT_DISPLAY,
        FontWeight::BOLD,
        rgb(if safe { theme::INK_3 } else { theme::INK }),
    );

    // Left and right sliding steel blast doors
    let half_w = shaft.size.width.as_f32() * 0.5;
    let travel = (half_w - 18.0) * open;
    let door_w = (half_w - travel).max(16.0);
    let left_door = rect_px(
        shaft.origin.x.as_f32() + 2.0,
        shaft.origin.y.as_f32() + 2.0,
        door_w - 2.0,
        shaft.size.height.as_f32() - 4.0,
    );
    let right_door = rect_px(
        shaft.origin.x.as_f32() + shaft.size.width.as_f32() - door_w,
        shaft.origin.y.as_f32() + 2.0,
        door_w - 2.0,
        shaft.size.height.as_f32() - 4.0,
    );

    for door in [left_door, right_door] {
        window.paint_quad(quad(
            door,
            px(1.0),
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_600), 0.0),
                linear_color_stop(rgb(theme::STEEL_800), 1.0),
            ),
            px(1.0),
            rgb(theme::STEEL_RIM_HI),
            BorderStyle::Solid,
        ));
        // Etched structural rib lines on blast doors
        let dy = door.origin.y.as_f32();
        let dh = door.size.height.as_f32();
        for frac in [0.28f32, 0.50, 0.72] {
            window.paint_quad(fill(
                rect_px(
                    door.origin.x.as_f32() + 4.0,
                    dy + dh * frac,
                    (door.size.width.as_f32() - 8.0).max(2.0),
                    2.0,
                ),
                rgb(theme::STEEL_900),
            ));
        }
    }

    // Interactive key switch plates + SAFE annunciator bar along the bottom deck
    let key_y = y + h - 82.0;
    let k1_bounds = rect_px(x + 14.0, key_y, 74.0, 68.0);
    let k2_bounds = rect_px(x + w - 88.0, key_y, 74.0, 68.0);
    paint_key_switch(window, cx, k1_bounds, "KEY 1", k1);
    paint_key_switch(window, cx, k2_bounds, "KEY 2", k2);
    hotspots.push((
        k1_bounds,
        HotspotAction::ToggleBit {
            port: "a".into(),
            bit: 0,
            width: 1,
        },
    ));
    hotspots.push((
        k2_bounds,
        HotspotAction::ToggleBit {
            port: "b".into(),
            bit: 0,
            width: 1,
        },
    ));

    // Center SAFE backlit annunciator lamp
    let safe_bounds = rect_px(x + 96.0, key_y + 12.0, w - 192.0, 44.0);
    paint_canvas_lamp(
        window,
        cx,
        safe_bounds,
        "SAFE",
        if safe {
            LampState::Amber
        } else {
            LampState::Off
        },
    );
}

/// 1.02 Cargo Hatch: twin hinged doors + AJAR red annunciator and chasing strobe bar.
fn paint_hatch_sensor(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let shut = frame.in_vals[0] != 0;
    let ajar = frame.out_vals[0] != 0;
    let swing = frame.primary_mech;

    // Hull bulkhead bay
    let frame_rect = rect_px(x + 16.0, y + 14.0, w - 32.0, 134.0);
    window.paint_quad(quad(
        frame_rect,
        px(2.0),
        rgb(theme::STEEL_950),
        px(1.5),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));

    // Hinged top & bottom hatch panels swinging outward
    let mid_y = frame_rect.origin.y.as_f32() + frame_rect.size.height.as_f32() * 0.5;
    let leaf_h = ((frame_rect.size.height.as_f32() * 0.5) * (1.0 - 0.65 * swing)).max(14.0);
    let top_leaf = rect_px(
        frame_rect.origin.x.as_f32() + 4.0,
        frame_rect.origin.y.as_f32() + 4.0,
        frame_rect.size.width.as_f32() - 8.0,
        leaf_h - 4.0,
    );
    let bot_leaf = rect_px(
        frame_rect.origin.x.as_f32() + 4.0,
        frame_rect.origin.y.as_f32() + frame_rect.size.height.as_f32() - leaf_h,
        frame_rect.size.width.as_f32() - 8.0,
        leaf_h - 4.0,
    );
    for leaf in [top_leaf, bot_leaf] {
        window.paint_quad(quad(
            leaf,
            px(1.0),
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_600), 0.0),
                linear_color_stop(rgb(theme::STEEL_700), 1.0),
            ),
            px(1.0),
            rgb(theme::STEEL_RIM_HI),
            BorderStyle::Solid,
        ));
    }

    // Clickable hatch latch sensor bar in center
    let sensor_rect = rect_px(x + w * 0.5 - 52.0, mid_y - 14.0, 104.0, 28.0);
    paint_canvas_lamp(
        window,
        cx,
        sensor_rect,
        if shut { "HATCH SHUT" } else { "HATCH OPEN" },
        if shut {
            LampState::Green
        } else {
            LampState::Off
        },
    );
    hotspots.push((
        frame_rect,
        HotspotAction::ToggleBit {
            port: "a".into(),
            bit: 0,
            width: 1,
        },
    ));

    // AJAR strobe lamp + segmented caution bar
    let lamp_rect = rect_px(x + 16.0, y + h - 72.0, w - 32.0, 32.0);
    paint_canvas_lamp(
        window,
        cx,
        lamp_rect,
        "AJAR",
        if ajar { LampState::Red } else { LampState::Off },
    );

    let strobe_rect = rect_px(x + 16.0, y + h - 30.0, w - 32.0, 16.0);
    paint_bar_meter(
        window,
        strobe_rect,
        8,
        if ajar { 8 } else { 0 },
        rgb(theme::LAMP_RED_TOP),
        false,
    );
}

/// 1.03 Airlock: dual-seal mechanical chamber, sliding outer door, rotating rectangular pump fan & pressure bar.
fn paint_airlock(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let suit = frame.in_vals[0] != 0;
    let cycle = frame.in_vals[1] != 0;
    let door_open = frame.primary_mech;
    let pump_on = frame.out_vals[1] != 0;

    // Chamber well on left
    let chamber = rect_px(x + 12.0, y + 14.0, w - 82.0, 134.0);
    window.paint_quad(quad(
        chamber,
        px(2.0),
        rgb(if door_open > 0.2 {
            theme::MASK_DEEP
        } else {
            theme::STEEL_950
        }),
        px(1.5),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));

    // Outer blast bulkhead sliding up on and_out
    let door_h = ((chamber.size.height.as_f32() - 8.0) * (1.0 - 0.78 * door_open)).max(16.0);
    let door_rect = rect_px(
        chamber.origin.x.as_f32() + 4.0,
        chamber.origin.y.as_f32() + 4.0,
        chamber.size.width.as_f32() - 8.0,
        door_h,
    );
    window.paint_quad(quad(
        door_rect,
        px(1.0),
        linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::STEEL_600), 0.0),
            linear_color_stop(rgb(theme::STEEL_800), 1.0),
        ),
        px(1.0),
        rgb(theme::STEEL_RIM_HI),
        BorderStyle::Solid,
    ));

    // Rectangular 3-blade pump impeller box inside chamber
    let fan_cx = chamber.origin.x.as_f32() + chamber.size.width.as_f32() * 0.5;
    let fan_cy = chamber.origin.y.as_f32() + chamber.size.height.as_f32() * 0.62;
    let base_angle = if pump_on { 0.55 } else { 0.0 };
    for idx in 0..3 {
        let ang = base_angle + (idx as f32) * (std::f32::consts::TAU / 3.0);
        let dx = ang.cos() * 20.0;
        let dy = ang.sin() * 20.0;
        let px_n = -ang.sin() * 4.0;
        let py_n = ang.cos() * 4.0;
        let mut blade = PathBuilder::fill();
        blade.add_polygon(
            &[
                point(px(fan_cx + px_n), px(fan_cy + py_n)),
                point(px(fan_cx + dx + px_n), px(fan_cy + dy + py_n)),
                point(px(fan_cx + dx - px_n), px(fan_cy + dy - py_n)),
                point(px(fan_cx - px_n), px(fan_cy - py_n)),
            ],
            true,
        );
        if let Ok(path) = blade.build() {
            window.paint_path(
                path,
                rgb(if pump_on {
                    theme::AMBER
                } else {
                    theme::STEEL_500
                }),
            );
        }
    }
    // Square impeller hub (zero circles)
    window.paint_quad(fill(
        rect_px(fan_cx - 5.0, fan_cy - 5.0, 10.0, 10.0),
        rgb(theme::STEEL_RIM_HI),
    ));

    // Right-hand vertical pressure bar-graph meter
    let meter_box = rect_px(x + w - 58.0, y + 14.0, 44.0, 134.0);
    window.paint_quad(quad(
        meter_box,
        px(2.0),
        rgb(theme::STEEL_950),
        px(1.0),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));
    paint_bar_meter(
        window,
        rect_px(
            meter_box.origin.x.as_f32() + 8.0,
            meter_box.origin.y.as_f32() + 24.0,
            28.0,
            meter_box.size.height.as_f32() - 32.0,
        ),
        8,
        if pump_on { 7 } else { 1 },
        rgb(if pump_on {
            theme::AMBER
        } else {
            theme::SIG_Z
        }),
        true,
    );
    paint_canvas_text(
        window,
        cx,
        "PSI",
        point(px(meter_box.origin.x.as_f32() + 22.0), px(y + 26.0)),
        theme::T11,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::INK_3),
    );

    // Interactive SUIT & CYCLE plate controls at bottom
    let btn_y = y + h - 72.0;
    let suit_rect = rect_px(x + 12.0, btn_y, (w - 32.0) * 0.5, 56.0);
    let cyc_rect = rect_px(x + 20.0 + (w - 32.0) * 0.5, btn_y, (w - 32.0) * 0.5, 56.0);
    paint_canvas_lamp(
        window,
        cx,
        suit_rect,
        "SUIT SEALED",
        if suit {
            LampState::Green
        } else {
            LampState::Off
        },
    );
    paint_canvas_lamp(
        window,
        cx,
        cyc_rect,
        "CYCLE",
        if cycle {
            LampState::Amber
        } else {
            LampState::Off
        },
    );
    hotspots.push((
        suit_rect,
        HotspotAction::ToggleBit {
            port: "a".into(),
            bit: 0,
            width: 1,
        },
    ));
    hotspots.push((
        cyc_rect,
        HotspotAction::ToggleBit {
            port: "b".into(),
            bit: 0,
            width: 1,
        },
    ));
}

/// 1.04 Docking Latches: symmetrical collar with sliding steel left/right bolts + 3 status lamps.
fn paint_docking_latches(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let l_pos = frame.primary_mech;
    let r_pos = frame.secondary_mech;
    let clear = frame.out_vals[0] != 0;
    let mis = frame.out_vals[1] != 0;
    let level = frame.out_vals[2] != 0;

    // Docking collar frame
    let collar = rect_px(x + 14.0, y + 18.0, w - 28.0, 126.0);
    window.paint_quad(quad(
        collar,
        px(2.0),
        rgb(theme::STEEL_950),
        px(1.5),
        rgb(if mis {
            theme::SIG_X
        } else if clear {
            theme::SIG_ONE
        } else {
            theme::STEEL_500
        }),
        BorderStyle::Solid,
    ));

    // Center mating ring (chamfered octagon)
    let center_box = rect_px(x + w * 0.5 - 38.0, y + 40.0, 76.0, 82.0);
    materials::paint_chamfer_rect(
        window,
        center_box,
        10.0,
        rgb(theme::STEEL_800).into(),
        Some((1.5, rgb(theme::STEEL_RIM_HI))),
    );
    paint_canvas_text(
        window,
        cx,
        if mis {
            "TILT"
        } else if level {
            "LEVEL"
        } else {
            "COLLAR"
        },
        point(px(x + w * 0.5), px(y + 82.0)),
        theme::T13,
        theme::FONT_DISPLAY,
        FontWeight::BOLD,
        rgb(if mis { theme::SIG_X } else { theme::INK }),
    );

    // Sliding steel bolts on left & right (click to toggle latches)
    let l_travel = 24.0 * l_pos;
    let r_travel = 24.0 * r_pos;
    let left_bolt = rect_px(x + 20.0 + l_travel, y + 66.0, 56.0, 28.0);
    let right_bolt = rect_px(x + w - 76.0 - r_travel, y + 66.0, 56.0, 28.0);
    paint_steel_bolt(window, left_bolt, l_pos > 0.5);
    paint_steel_bolt(window, right_bolt, r_pos > 0.5);

    hotspots.push((
        rect_px(x + 14.0, y + 44.0, 86.0, 72.0),
        HotspotAction::ToggleBit {
            port: "a".into(),
            bit: 0,
            width: 1,
        },
    ));
    hotspots.push((
        rect_px(x + w - 100.0, y + 44.0, 86.0, 72.0),
        HotspotAction::ToggleBit {
            port: "b".into(),
            bit: 0,
            width: 1,
        },
    ));

    // Three engraved annunciator lamps along bottom
    let lamp_w = (w - 36.0) / 3.0;
    let ly = y + h - 66.0;
    paint_canvas_lamp(
        window,
        cx,
        rect_px(x + 12.0, ly, lamp_w, 46.0),
        "CLEAR",
        if clear {
            LampState::Green
        } else {
            LampState::Off
        },
    );
    paint_canvas_lamp(
        window,
        cx,
        rect_px(x + 18.0 + lamp_w, ly, lamp_w, 46.0),
        "TILT",
        if mis { LampState::Red } else { LampState::Off },
    );
    paint_canvas_lamp(
        window,
        cx,
        rect_px(x + 24.0 + lamp_w * 2.0, ly, lamp_w, 46.0),
        "LEVEL",
        if level {
            LampState::Green
        } else {
            LampState::Off
        },
    );
}

/// 1.05 Reactor Alarm: four vertical sensor bar meters + vertical rectangular klaxon beacon stack.
fn paint_reactor_alarm(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let alarm = frame.out_vals[0] != 0;
    let ports = ["a", "b", "c", "d"];
    let labels = ["HOT", "COOL", "SHLD", "RAD"];

    let col_w = 40.0;
    let gap = 8.0;
    for i in 0..4 {
        let bx = x + 14.0 + (i as f32) * (col_w + gap);
        let col_rect = rect_px(bx, y + 14.0, col_w, h - 28.0);
        window.paint_quad(quad(
            col_rect,
            px(2.0),
            rgb(theme::STEEL_900),
            px(1.0),
            rgb(theme::STEEL_500),
            BorderStyle::Solid,
        ));

        let on = frame.in_vals[i] != 0;
        let fill_color = match i {
            0 | 3 => rgb(if on { theme::SIG_X } else { theme::SIG_ONE }),
            1 => rgb(if on { theme::AMBER } else { theme::SIG_Z }),
            _ => rgb(if on { theme::SIG_ONE } else { theme::SIG_X }),
        };
        let lit_segs = if on { 7 } else { 2 };
        paint_bar_meter(
            window,
            rect_px(bx + 6.0, y + 22.0, col_w - 12.0, h - 68.0),
            8,
            lit_segs,
            fill_color,
            true,
        );
        paint_canvas_text(
            window,
            cx,
            labels[i],
            point(px(bx + col_w * 0.5), px(y + h - 26.0)),
            theme::T11,
            theme::FONT_MONO,
            FontWeight::BOLD,
            rgb(if on { theme::INK } else { theme::INK_3 }),
        );
        hotspots.push((
            col_rect,
            HotspotAction::ToggleBit {
                port: ports[i].into(),
                bit: 0,
                width: 1,
            },
        ));
    }

    // Tall vertical stack of rectangular klaxon beacon segments (never a circle)
    let klaxon_x = x + w - 64.0;
    let klaxon_rect = rect_px(klaxon_x, y + 14.0, 50.0, h - 28.0);
    window.paint_quad(quad(
        klaxon_rect,
        px(2.0),
        rgb(theme::STEEL_950),
        px(1.5),
        rgb(if alarm {
            theme::SIG_X
        } else {
            theme::STEEL_500
        }),
        BorderStyle::Solid,
    ));
    paint_bar_meter(
        window,
        rect_px(klaxon_x + 7.0, y + 22.0, 36.0, h - 72.0),
        6,
        if alarm { 6 } else { 0 },
        rgb(theme::LAMP_RED_TOP),
        true,
    );
    paint_canvas_lamp(
        window,
        cx,
        rect_px(klaxon_x + 4.0, y + h - 44.0, 42.0, 24.0),
        "ALM",
        if alarm { LampState::Red } else { LampState::Off },
    );
}

/// 1.06 Camera Router: 4 selectable miniature feeds + large main live monitor.
fn paint_camera_router(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let sel = (frame.in_vals[4] & 0x3) as usize;
    let out_y = frame.out_vals[0] != 0;

    // 4 camera feed thumbnails across top
    let thumb_w = (w - 36.0) / 4.0;
    for i in 0..4 {
        let tx = x + 12.0 + (i as f32) * (thumb_w + 4.0);
        let tr = rect_px(tx, y + 12.0, thumb_w, 56.0);
        let selected = i == sel;
        let feed_on = frame.in_vals[i] != 0;
        window.paint_quad(quad(
            tr,
            px(2.0),
            rgb(if feed_on {
                theme::MASK
            } else {
                theme::STEEL_950
            }),
            px(if selected { 2.0 } else { 1.0 }),
            rgb(if selected {
                theme::AMBER
            } else {
                theme::STEEL_500
            }),
            BorderStyle::Solid,
        ));
        paint_canvas_text(
            window,
            cx,
            format!("C{}", i + 1),
            point(px(tx + thumb_w * 0.5), px(y + 40.0)),
            theme::T13,
            theme::FONT_DISPLAY,
            FontWeight::BOLD,
            rgb(if feed_on {
                theme::SIG_ONE
            } else {
                theme::INK_3
            }),
        );
        hotspots.push((
            tr,
            HotspotAction::SetValue {
                port: "sel".into(),
                value: i as u64,
                width: 2,
            },
        ));
    }

    // Main monitor showing routed signal
    let main_mon = rect_px(x + 12.0, y + 78.0, w - 24.0, h - 90.0);
    window.paint_quad(quad(
        main_mon,
        px(2.0),
        rgb(if out_y {
            theme::MASK
        } else {
            theme::STEEL_950
        }),
        px(1.5),
        rgb(if out_y {
            theme::SIG_ONE
        } else {
            theme::STEEL_500
        }),
        BorderStyle::Solid,
    ));
    // Scanlines
    let mut sy = main_mon.origin.y.as_f32() + 6.0;
    while sy < main_mon.origin.y.as_f32() + main_mon.size.height.as_f32() - 4.0 {
        window.paint_quad(fill(
            rect_px(
                main_mon.origin.x.as_f32() + 4.0,
                sy,
                main_mon.size.width.as_f32() - 8.0,
                1.0,
            ),
            theme::rgba_hex(theme::SHADOW_INK, 0.35),
        ));
        sy += 6.0;
    }
    paint_canvas_text(
        window,
        cx,
        format!("FEED {} · {}", sel + 1, if out_y { "LIVE" } else { "DARK" }),
        point(
            px(x + w * 0.5),
            px(main_mon.origin.y.as_f32() + main_mon.size.height.as_f32() * 0.5),
        ),
        theme::T20,
        theme::FONT_DISPLAY,
        FontWeight::BOLD,
        rgb(if out_y {
            theme::SIG_ONE
        } else {
            theme::INK_3
        }),
    );
}

/// 1.07 Deck Lights: spacecraft cross-section with 8 stacked compartments lit one-hot.
fn paint_deck_lights(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let onehot = frame.out_vals[0];
    let row_h = ((h - 28.0) / 8.0).max(16.0);
    for deck in 0..8usize {
        let bit_on = ((onehot >> (7 - deck)) & 1) != 0;
        let ry = y + 14.0 + (deck as f32) * row_h;
        let row_rect = rect_px(x + 18.0, ry + 1.0, w - 36.0, row_h - 3.0);
        paint_canvas_lamp(
            window,
            cx,
            row_rect,
            &format!("DECK {}", 7 - deck),
            if bit_on {
                LampState::Green
            } else {
                LampState::Off
            },
        );
    }
}

/// 1.08 / 3.01 Bit Abacus: 3 bead rails, SUM lamp, angled mechanical CARRY lever.
fn paint_bit_abacus(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let rail_labels = [("BEAD A", "a"), ("BEAD B", "b"), ("CARRY IN", "cin")];
    for (i, &(rail_label, rail_port)) in rail_labels.iter().enumerate() {
        let ry = y + 18.0 + (i as f32) * 44.0;
        let on = frame.in_vals[i] != 0;
        let rail = rect_px(x + 16.0, ry + 14.0, w - 92.0, 4.0);
        window.paint_quad(fill(rail, rgb(theme::COPPER)));

        let bead_x = if on {
            rail.origin.x.as_f32() + rail.size.width.as_f32() - 42.0
        } else {
            rail.origin.x.as_f32() + 4.0
        };
        let bead = rect_px(bead_x, ry + 4.0, 38.0, 24.0);
        paint_canvas_lamp(
            window,
            cx,
            bead,
            if on { "1" } else { "0" },
            if on { LampState::Amber } else { LampState::Off },
        );
        paint_canvas_text(
            window,
            cx,
            rail_label,
            point(px(x + w - 42.0), px(ry + 16.0)),
            theme::T11,
            theme::FONT_MONO,
            FontWeight::BOLD,
            rgb(theme::INK_3),
        );
        hotspots.push((
            rect_px(x + 12.0, ry, w - 24.0, 34.0),
            HotspotAction::ToggleBit {
                port: rail_port.into(),
                bit: 0,
                width: 1,
            },
        ));
    }

    // Bottom SUM lamp and mechanical CARRY lever
    let sum_on = frame.out_vals[0] != 0;
    let carry_on = frame.out_vals[1] != 0;
    paint_canvas_lamp(
        window,
        cx,
        rect_px(x + 16.0, y + h - 66.0, (w - 40.0) * 0.5, 48.0),
        "SUM",
        if sum_on {
            LampState::Green
        } else {
            LampState::Off
        },
    );
    paint_canvas_lamp(
        window,
        cx,
        rect_px(
            x + 24.0 + (w - 40.0) * 0.5,
            y + h - 66.0,
            (w - 40.0) * 0.5,
            48.0,
        ),
        "CARRY",
        if carry_on {
            LampState::Amber
        } else {
            LampState::Off
        },
    );
}

/// 1.09 Telemetry Scoreboard: 3-digit beveled decimal 7-seg + 8-bit binary bar-graph + OVERFLOW lamp.
fn paint_scoreboard(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let val = (frame.out_vals[0] & 0xFF) as u8;
    let cout = frame.out_vals[1] != 0;
    let hundreds = val / 100;
    let tens = (val / 10) % 10;
    let ones = val % 10;

    let bezel = rect_px(x + 14.0, y + 16.0, w - 28.0, 108.0);
    window.paint_quad(quad(
        bezel,
        px(3.0),
        rgb(theme::STEEL_950),
        px(1.5),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));

    let dw = 42.0;
    let dh = 74.0;
    let start_x = x + (w - (dw * 3.0 + 36.0)) * 0.5;
    paint_seven_seg_digit(window, start_x, y + 32.0, dw, dh, hundreds, false);
    paint_seven_seg_digit(window, start_x + dw + 18.0, y + 32.0, dw, dh, tens, false);
    paint_seven_seg_digit(
        window,
        start_x + (dw + 18.0) * 2.0,
        y + 32.0,
        dw,
        dh,
        ones,
        cout,
    );

    // 8-bit binary bar row + OVERFLOW indicator
    paint_bit_strip(window, rect_px(x + 14.0, y + 136.0, w - 28.0, 26.0), val);
    paint_canvas_lamp(
        window,
        cx,
        rect_px(x + 14.0, y + h - 54.0, w - 28.0, 36.0),
        if cout { "CARRY / OVERFLOW" } else { "IN RANGE" },
        if cout {
            LampState::Red
        } else {
            LampState::Green
        },
    );
}

/// 1.10 Depth Gauge: signed 7-seg with minus bar + vertical sliding altitude/depth needle.
fn paint_depth_gauge(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let signed = frame.readout_signed.unwrap_or(0);
    let neg = signed < 0;
    let mag = signed.unsigned_abs();

    // Left vertical depth scale with sliding needle bar
    let scale = rect_px(x + 14.0, y + 16.0, 56.0, h - 32.0);
    window.paint_quad(quad(
        scale,
        px(2.0),
        rgb(theme::STEEL_950),
        px(1.0),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));
    let mid_y = scale.origin.y.as_f32() + scale.size.height.as_f32() * 0.5;
    window.paint_quad(fill(
        rect_px(scale.origin.x.as_f32() + 4.0, mid_y, 48.0, 1.5),
        rgb(theme::COPPER),
    ));
    let needle_y = scale.origin.y.as_f32()
        + 10.0
        + (1.0 - frame.primary_mech) * (scale.size.height.as_f32() - 24.0);
    window.paint_quad(fill(
        rect_px(scale.origin.x.as_f32() + 6.0, needle_y, 44.0, 8.0),
        rgb(if neg { theme::SIG_Z } else { theme::AMBER }),
    ));

    // Right signed 7-segment display
    let rx = x + 80.0;
    let rw = w - 94.0;
    window.paint_quad(quad(
        rect_px(rx, y + 16.0, rw, 108.0),
        px(2.0),
        rgb(theme::STEEL_950),
        px(1.5),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));
    // Minus sign segment
    window.paint_quad(fill(
        rect_px(rx + 10.0, y + 68.0, 16.0, 5.0),
        rgb(if neg {
            theme::AMBER
        } else {
            theme::STEEL_800
        }),
    ));
    paint_seven_seg_digit(window, rx + 34.0, y + 32.0, 34.0, 74.0, ((mag / 100) % 10) as u8, false);
    paint_seven_seg_digit(window, rx + 76.0, y + 32.0, 34.0, 74.0, ((mag / 10) % 10) as u8, false);
    paint_seven_seg_digit(window, rx + 118.0, y + 32.0, 34.0, 74.0, (mag % 10) as u8, false);

    paint_canvas_text(
        window,
        cx,
        format!("SIGNED {signed:+}"),
        point(px(rx + rw * 0.5), px(y + 152.0)),
        theme::T15,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::INK),
    );
}

/// 1.11 Marquee Sign: 8-cell rectangular backlit LED marquee with direction chevrons.
fn paint_marquee_sign(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let inp = (frame.in_vals[0] & 0xFF) as u8;
    let shamt = frame.in_vals[1] & 0x7;
    let right = frame.in_vals[2] != 0;
    let out_y = (frame.out_vals[0] & 0xFF) as u8;

    paint_canvas_text(
        window,
        cx,
        "INPUT BUS",
        point(px(x + w * 0.5), px(y + 24.0)),
        theme::T11,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::INK_3),
    );
    paint_bit_strip(window, rect_px(x + 14.0, y + 36.0, w - 28.0, 34.0), inp);

    let dir_str = if right {
        format!(">> SHIFT {shamt} >>")
    } else {
        format!("<< SHIFT {shamt} <<")
    };
    paint_canvas_text(
        window,
        cx,
        dir_str,
        point(px(x + w * 0.5), px(y + 98.0)),
        theme::T15,
        theme::FONT_DISPLAY,
        FontWeight::BOLD,
        rgb(theme::AMBER),
    );

    paint_bit_strip(window, rect_px(x + 14.0, y + 120.0, w - 28.0, 52.0), out_y);
    paint_canvas_text(
        window,
        cx,
        format!("OUT 0x{out_y:02X}"),
        point(px(x + w * 0.5), px(y + h - 30.0)),
        theme::T15,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::SIG_ONE),
    );
}

/// 1.12 Pocket Calculator / Flight ALU: 2-digit hex 7-seg + 8 clickable OP keys.
fn paint_pocket_calculator(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();

    let op = (frame.in_vals[0] & 0x7) as usize;
    let val = (frame.out_vals[0] & 0xFF) as u8;

    // 2-digit hex 7-seg bezel
    let bezel = rect_px(x + 14.0, y + 12.0, w - 28.0, 88.0);
    window.paint_quad(quad(
        bezel,
        px(2.0),
        rgb(theme::STEEL_950),
        px(1.5),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));
    paint_seven_seg_digit(window, x + w * 0.5 - 56.0, y + 22.0, 42.0, 66.0, (val >> 4) & 0xF, false);
    paint_seven_seg_digit(window, x + w * 0.5 + 14.0, y + 22.0, 42.0, 66.0, val & 0xF, true);

    // 2x4 grid of tactile ALU OP keys
    let ops = ["ADD", "SUB", "AND", "OR", "XOR", "SHL", "SHR", "SLT"];
    let kw = (w - 40.0) / 4.0;
    for (idx, name) in ops.iter().enumerate() {
        let col = idx % 4;
        let row = idx / 4;
        let kx = x + 14.0 + (col as f32) * (kw + 4.0);
        let ky = y + 114.0 + (row as f32) * 52.0;
        let kr = rect_px(kx, ky, kw, 44.0);
        paint_canvas_lamp(
            window,
            cx,
            kr,
            name,
            if idx == op {
                LampState::Amber
            } else {
                LampState::Off
            },
        );
        hotspots.push((
            kr,
            HotspotAction::SetValue {
                port: "op".into(),
                value: idx as u64,
                width: 3,
            },
        ));
    }
}

/// 2.01 Elevator Call: vertical lift shaft with moving cabin + latching CALL annunciator.
fn paint_elevator_call(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let q = frame.out_vals[0] != 0;
    let shaft = rect_px(x + 18.0, y + 14.0, 88.0, h - 28.0);
    window.paint_quad(quad(
        shaft,
        px(2.0),
        rgb(theme::STEEL_950),
        px(1.5),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));

    // Cabin glides upward as primary_mech rises
    let car_y = shaft.origin.y.as_f32()
        + (shaft.size.height.as_f32() - 56.0) * (1.0 - frame.primary_mech)
        + 6.0;
    let car = rect_px(shaft.origin.x.as_f32() + 10.0, car_y, 68.0, 44.0);
    window.paint_quad(quad(
        car,
        px(2.0),
        rgb(theme::STEEL_700),
        px(1.5),
        rgb(if q { theme::AMBER } else { theme::STEEL_RIM_HI }),
        BorderStyle::Solid,
    ));
    paint_canvas_text(
        window,
        cx,
        "LIFT",
        point(px(car.origin.x.as_f32() + 34.0), px(car_y + 22.0)),
        theme::T13,
        theme::FONT_DISPLAY,
        FontWeight::BOLD,
        rgb(theme::INK),
    );

    // Call & Reset push-plates on right
    let rx = x + 120.0;
    let rw = w - 136.0;
    let call_btn = rect_px(rx, y + 24.0, rw, 56.0);
    let arr_btn = rect_px(rx, y + 96.0, rw, 56.0);
    paint_canvas_lamp(
        window,
        cx,
        call_btn,
        "CALL (S)",
        if frame.in_vals[0] != 0 || q {
            LampState::Amber
        } else {
            LampState::Off
        },
    );
    paint_canvas_lamp(
        window,
        cx,
        arr_btn,
        "ARRIVED (R)",
        if frame.in_vals[1] != 0 {
            LampState::Green
        } else {
            LampState::Off
        },
    );
    hotspots.push((
        call_btn,
        HotspotAction::ToggleBit {
            port: "s".into(),
            bit: 0,
            width: 1,
        },
    ));
    hotspots.push((
        arr_btn,
        HotspotAction::ToggleBit {
            port: "r".into(),
            bit: 0,
            width: 1,
        },
    ));
}

/// 2.02 Photo Finish: optical gate + clock shutter capture plate showing frozen Q.
fn paint_photo_finish(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let d = frame.in_vals[0] != 0;
    let q = frame.out_vals[0] != 0;

    // Live sensor track at top
    let track = rect_px(x + 14.0, y + 16.0, w - 28.0, 68.0);
    window.paint_quad(quad(
        track,
        px(2.0),
        rgb(theme::STEEL_950),
        px(1.0),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));
    // Vertical laser line
    window.paint_quad(fill(
        rect_px(x + w * 0.5 - 1.0, y + 20.0, 2.0, 60.0),
        rgb(if d { theme::SIG_X } else { theme::COPPER_DIM }),
    ));
    let runner_x = if d { x + w * 0.5 - 18.0 } else { x + 28.0 };
    window.paint_quad(quad(
        rect_px(runner_x, y + 32.0, 36.0, 36.0),
        px(2.0),
        rgb(if d { theme::AMBER } else { theme::STEEL_600 }),
        px(1.0),
        rgb(theme::STEEL_RIM_HI),
        BorderStyle::Solid,
    ));
    hotspots.push((
        track,
        HotspotAction::ToggleBit {
            port: "d".into(),
            bit: 0,
            width: 1,
        },
    ));

    // Frozen shutter plate at bottom + click to tick clock
    let plate = rect_px(x + 14.0, y + 102.0, w - 28.0, h - 118.0);
    paint_canvas_lamp(
        window,
        cx,
        plate,
        if q { "FROZEN: 1" } else { "FROZEN: 0" },
        if q {
            LampState::Green
        } else {
            LampState::Off
        },
    );
    hotspots.push((plate, HotspotAction::StepClock));
}

/// 2.03 Docking Code Latch: 8-bit register vault with clamp arms, 2-digit 7-seg Q readout,
/// live dial preview D, and click-to-tick clock so players spin dials and watch Q hold!
fn paint_docking_code_latch(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let d = (frame.in_vals[2] & 0xFF) as u8;
    let q = (frame.out_vals[0] & 0xFF) as u8;
    let clamped = frame.primary_mech;

    // Docking clamp jaws framing the 2-digit latched 7-seg readout
    let jaw_travel = 14.0 * clamped;
    paint_steel_bolt(
        window,
        rect_px(x + 10.0 + jaw_travel, y + 36.0, 26.0, 52.0),
        clamped > 0.5,
    );
    paint_steel_bolt(
        window,
        rect_px(x + w - 36.0 - jaw_travel, y + 36.0, 26.0, 52.0),
        clamped > 0.5,
    );

    // Center recessed 2-digit 7-segment CLAMP CODE bezel
    let disp = rect_px(x + 56.0, y + 14.0, w - 112.0, 96.0);
    window.paint_quad(quad(
        disp,
        px(3.0),
        rgb(theme::STEEL_950),
        px(1.5),
        rgb(if q == DOCKING_TARGET_CODE as u8 {
            theme::SIG_ONE
        } else if q != 0 {
            theme::AMBER
        } else {
            theme::STEEL_500
        }),
        BorderStyle::Solid,
    ));
    paint_seven_seg_digit(window, x + w * 0.5 - 46.0, y + 26.0, 38.0, 68.0, (q >> 4) & 0xF, false);
    paint_seven_seg_digit(
        window,
        x + w * 0.5 + 8.0,
        y + 26.0,
        38.0,
        68.0,
        q & 0xF,
        q != 0,
    );

    // Live dial preview strip vs latched register strip
    paint_canvas_text(
        window,
        cx,
        format!("DIALS 0x{d:02X}   CLAMP 0x{q:02X}"),
        point(px(x + w * 0.5), px(y + 126.0)),
        theme::T11,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::INK_2),
    );
    paint_bit_strip(window, rect_px(x + 14.0, y + 138.0, w - 28.0, 26.0), q);

    // Quick clickable STORE + CLOCK TICK plates right inside the canvas
    let btn_y = y + h - 56.0;
    let bw = (w - 36.0) / 3.0;
    let store_r = rect_px(x + 12.0, btn_y, bw, 42.0);
    let clk_r = rect_px(x + 18.0 + bw, btn_y, bw, 42.0);
    let clr_r = rect_px(x + 24.0 + bw * 2.0, btn_y, bw, 42.0);

    paint_canvas_lamp(
        window,
        cx,
        store_r,
        "STORE",
        if frame.in_vals[1] != 0 {
            LampState::Amber
        } else {
            LampState::Off
        },
    );
    paint_canvas_lamp(window, cx, clk_r, "TICK", LampState::Green);
    paint_canvas_lamp(
        window,
        cx,
        clr_r,
        "CLEAR",
        if frame.in_vals[0] != 0 {
            LampState::Red
        } else {
            LampState::Off
        },
    );
    hotspots.push((
        store_r,
        HotspotAction::ToggleBit {
            port: "we".into(),
            bit: 0,
            width: 1,
        },
    ));
    hotspots.push((clk_r, HotspotAction::StepClock));
    hotspots.push((
        clr_r,
        HotspotAction::ToggleBit {
            port: "rst".into(),
            bit: 0,
            width: 1,
        },
    ));
}

/// 2.04 Conveyor Counter: crates advancing per clock tick + beveled 7-seg counter readout.
fn paint_conveyor_counter(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let count = (frame.out_vals[0] & 0xFF) as u8;
    let tick = frame.out_vals[1] != 0;

    // 2-digit 7-seg readout at top
    let disp = rect_px(x + 14.0, y + 14.0, w - 28.0, 92.0);
    window.paint_quad(quad(
        disp,
        px(2.0),
        rgb(theme::STEEL_950),
        px(1.5),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));
    paint_seven_seg_digit(window, x + w * 0.5 - 52.0, y + 26.0, 40.0, 68.0, (count >> 4) & 0xF, false);
    paint_seven_seg_digit(window, x + w * 0.5 + 12.0, y + 26.0, 40.0, 68.0, count & 0xF, tick);

    // Belt rail + moving crate slots
    let belt_y = y + 126.0;
    window.paint_quad(fill(
        rect_px(x + 14.0, belt_y + 30.0, w - 28.0, 8.0),
        rgb(theme::STEEL_600),
    ));
    let slot_w = (w - 36.0) / 6.0;
    let active_slot = (count as usize) % 6;
    for i in 0..6 {
        let sx = x + 14.0 + (i as f32) * (slot_w + 1.5);
        let crate_r = rect_px(sx, belt_y, slot_w - 4.0, 28.0);
        window.paint_quad(quad(
            crate_r,
            px(2.0),
            rgb(if i == active_slot {
                theme::AMBER
            } else {
                theme::STEEL_800
            }),
            px(1.0),
            rgb(theme::STEEL_500),
            BorderStyle::Solid,
        ));
    }

    let step_btn = rect_px(x + 14.0, y + h - 50.0, w - 28.0, 36.0);
    paint_canvas_lamp(window, cx, step_btn, "ADVANCE BELT (CLK)", LampState::Green);
    hotspots.push((step_btn, HotspotAction::StepClock));
}

/// 2.05 Ticker Tape: 8-lamp serial shift tape + ASCII / hex byte plate.
fn paint_ticker_tape(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let byte = (frame.out_vals[0] & 0xFF) as u8;
    let ch = if byte.is_ascii_graphic() {
        (byte as char).to_string()
    } else {
        ".".to_string()
    };

    paint_bit_strip(window, rect_px(x + 14.0, y + 20.0, w - 28.0, 48.0), byte);
    let glyph_box = rect_px(x + 14.0, y + 84.0, w - 28.0, h - 102.0);
    window.paint_quad(quad(
        glyph_box,
        px(2.0),
        rgb(theme::MASK_DEEP),
        px(1.5),
        rgb(theme::COPPER),
        BorderStyle::Solid,
    ));
    paint_canvas_text(
        window,
        cx,
        format!("0x{byte:02X}  '{ch}'"),
        point(
            px(x + w * 0.5),
            px(glyph_box.origin.y.as_f32() + glyph_box.size.height.as_f32() * 0.5),
        ),
        theme::T28,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::SIG_ONE),
    );
}

/// 2.06 Cargo Lockers: 8-slot metallic grid highlighting dual read ports.
fn paint_cargo_lockers(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();

    let waddr = frame.in_vals[0] as usize;
    let r1 = frame.in_vals[1] as usize;
    let r2 = frame.in_vals[2] as usize;
    let we = frame.in_vals[3] != 0;

    let cw = (w - 40.0) / 4.0;
    for i in 0..8usize {
        let col = i % 4;
        let row = i / 4;
        let lx = x + 14.0 + (col as f32) * (cw + 4.0);
        let ly = y + 18.0 + (row as f32) * 76.0;
        let r = rect_px(lx, ly, cw, 66.0);
        let state = if i == r1 {
            LampState::Amber
        } else if i == r2 {
            LampState::Ice
        } else if we && i == waddr {
            LampState::Green
        } else {
            LampState::Off
        };
        paint_canvas_lamp(window, cx, r, &format!("R{i}"), state);
    }

    paint_canvas_text(
        window,
        cx,
        format!("R1=0x{:02X}   R2=0x{:02X}", frame.out_vals[0], frame.out_vals[1]),
        point(px(x + w * 0.5), px(y + 196.0)),
        theme::T15,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::INK),
    );
}

/// 2.08 Vault Door: armored steel bulkhead with 4 retracting locking bolts.
fn paint_vault_door(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let open = frame.primary_mech;
    let matched = frame.out_vals[0] != 0;

    // Armored vault plate
    let door = rect_px(x + 42.0, y + 20.0, w - 84.0, h - 40.0);
    materials::paint_chamfer_rect(
        window,
        door,
        14.0,
        rgb(theme::STEEL_700).into(),
        Some((
            2.0,
            rgb(if matched {
                theme::SIG_ONE
            } else {
                theme::STEEL_RIM_HI
            }),
        )),
    );

    // 4 sliding bolts (2 left, 2 right) retract inward when matched
    let retract = 20.0 * open;
    for by in [y + 58.0, y + h - 86.0] {
        paint_steel_bolt(window, rect_px(x + 14.0 + retract, by, 40.0, 20.0), !matched);
        paint_steel_bolt(
            window,
            rect_px(x + w - 54.0 - retract, by, 40.0, 20.0),
            !matched,
        );
    }

    paint_canvas_lamp(
        window,
        cx,
        rect_px(x + w * 0.5 - 52.0, y + h * 0.5 - 22.0, 104.0, 44.0),
        if matched { "UNLOCKED" } else { "SEALED" },
        if matched {
            LampState::Green
        } else {
            LampState::Red
        },
    );
}

/// 2.10 Baggage Belt: 8-slot FIFO queue strip + DOUT readout + FULL/EMPTY annunciators.
fn paint_baggage_belt(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let dout = (frame.out_vals[0] & 0xFF) as u8;
    let full = frame.out_vals[1] != 0;
    let empty = frame.out_vals[2] != 0;

    let slot_w = (w - 42.0) / 8.0;
    for i in 0..8usize {
        let sx = x + 14.0 + (i as f32) * (slot_w + 2.0);
        let active = full || (!empty && i < 3);
        window.paint_quad(quad(
            rect_px(sx, y + 22.0, slot_w, 42.0),
            px(2.0),
            rgb(if active {
                theme::AMBER
            } else {
                theme::STEEL_800
            }),
            px(1.0),
            rgb(theme::STEEL_500),
            BorderStyle::Solid,
        ));
    }

    // DOUT 7-seg readout
    paint_seven_seg_digit(window, x + w * 0.5 - 48.0, y + 84.0, 38.0, 68.0, (dout >> 4) & 0xF, false);
    paint_seven_seg_digit(window, x + w * 0.5 + 10.0, y + 84.0, 38.0, 68.0, dout & 0xF, !empty);

    paint_canvas_lamp(
        window,
        cx,
        rect_px(x + 14.0, y + h - 52.0, (w - 36.0) * 0.5, 36.0),
        "FULL",
        if full { LampState::Red } else { LampState::Off },
    );
    paint_canvas_lamp(
        window,
        cx,
        rect_px(
            x + 22.0 + (w - 36.0) * 0.5,
            y + h - 52.0,
            (w - 36.0) * 0.5,
            36.0,
        ),
        "EMPTY",
        if empty {
            LampState::Amber
        } else {
            LampState::Off
        },
    );
}

/// 7-Segment Avionics Telemetry Bench.
fn paint_seven_seg_bench(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let val = (frame.out_vals[0] & 0xFF) as u8;
    let bezel = rect_px(x + 16.0, y + 16.0, w - 32.0, 114.0);
    window.paint_quad(quad(
        bezel,
        px(3.0),
        rgb(theme::STEEL_950),
        px(1.5),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));
    paint_seven_seg_digit(window, x + w * 0.5 - 56.0, y + 28.0, 44.0, 82.0, (val >> 4) & 0xF, false);
    paint_seven_seg_digit(
        window,
        x + w * 0.5 + 12.0,
        y + 28.0,
        44.0,
        82.0,
        val & 0xF,
        val != 0,
    );

    paint_bit_strip(window, rect_px(x + 16.0, y + 144.0, w - 32.0, 30.0), val);
    paint_canvas_text(
        window,
        cx,
        format!("HEX 0x{val:02X}   DEC {val:03}"),
        point(px(x + w * 0.5), px(y + h - 26.0)),
        theme::T13,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::INK_2),
    );
}

/// BL-16 Flight Computer: live 16x16 RGB OLED screen + PC/MMIO hex readout.
fn paint_flight_computer(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    inputs: &ContraptionInputs,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();

    let oled_size = 160.0;
    let oled_rect = rect_px(x + (w - oled_size) * 0.5, y + 12.0, oled_size, oled_size);
    paint_pixel_matrix(window, oled_rect, &inputs.pixel_fb, inputs.pixel_fb_dirty, inputs.demo_step);
    hotspots.push((oled_rect, HotspotAction::StepOledDemo));

    let val = frame.readout_hex.unwrap_or(0);
    paint_canvas_text(
        window,
        cx,
        format!("MMIO/PC 0x{val:04X} · CLICK DEMO"),
        point(px(x + w * 0.5), px(y + 198.0)),
        theme::T11,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::INK_2),
    );
}

/// Phosphor Serial Flight CRT Terminal with scanlines and rectangular cursor.
fn paint_serial_terminal(
    bounds: Bounds<Pixels>,
    inputs: &ContraptionInputs,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let crt = rect_px(x + 12.0, y + 12.0, w - 24.0, h - 42.0);
    window.paint_quad(quad(
        crt,
        px(3.0),
        rgb(theme::MASK_DEEP),
        px(1.5),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));

    // Subtle scanlines
    let mut sy = crt.origin.y.as_f32() + 4.0;
    while sy < crt.origin.y.as_f32() + crt.size.height.as_f32() - 2.0 {
        window.paint_quad(fill(
            rect_px(crt.origin.x.as_f32() + 3.0, sy, crt.size.width.as_f32() - 6.0, 1.0),
            theme::rgba_hex(theme::SHADOW_INK, 0.30),
        ));
        sy += 4.0;
    }

    let lines = hardware_displays::format_crt_lines(&inputs.serial_crt, 24, 6);
    for (idx, line) in lines.iter().enumerate() {
        let display_line = if line.is_empty() && idx == 0 && inputs.serial_crt.is_empty() {
            "READY >".to_string()
        } else {
            line.clone()
        };
        paint_canvas_text_left(
            window,
            cx,
            display_line,
            point(
                px(crt.origin.x.as_f32() + 10.0),
                px(crt.origin.y.as_f32() + 14.0 + (idx as f32) * 22.0),
            ),
            theme::T11,
            theme::FONT_MONO,
            FontWeight::NORMAL,
            rgb(theme::SIG_ONE),
        );
    }

    // Rectangular phosphor block cursor
    let cursor_y = crt.origin.y.as_f32() + 16.0 + (lines.len().saturating_sub(1) as f32) * 22.0;
    window.paint_quad(fill(
        rect_px(crt.origin.x.as_f32() + crt.size.width.as_f32() - 20.0, cursor_y, 8.0, 12.0),
        rgb(theme::SIG_ONE),
    ));

    let bytes_lbl = hardware_displays::format_crt_byte_count(inputs.serial_crt.len());
    paint_canvas_text(
        window,
        cx,
        format!("UART 8N1 · {bytes_lbl}"),
        point(px(x + w * 0.5), px(y + h - 14.0)),
        theme::T11,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::INK_3),
    );
}

/// 16x16 Live RGB OLED Instrument Screen.
fn paint_oled_panel(
    bounds: Bounds<Pixels>,
    inputs: &ContraptionInputs,
    hotspots: &mut Vec<(Bounds<Pixels>, HotspotAction)>,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let sz = 176.0;
    let r = rect_px(x + (w - sz) * 0.5, y + 12.0, sz, sz);
    paint_pixel_matrix(window, r, &inputs.pixel_fb, inputs.pixel_fb_dirty, inputs.demo_step);
    hotspots.push((r, HotspotAction::StepOledDemo));

    paint_canvas_text(
        window,
        cx,
        "16X16 RGB OLED · CLICK STEP",
        point(px(x + w * 0.5), px(y + h - 18.0)),
        theme::T11,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::INK_3),
    );
}

/// 6.06 WS2812B LED Strip: 8 rectangular SMD LED packages on miniature solder-mask PCB.
fn paint_led_strip(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bounds.origin.x.as_f32();
    let y = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let pcb = rect_px(x + 12.0, y + 58.0, w - 24.0, 96.0);
    window.paint_quad(quad(
        pcb,
        px(2.0),
        rgb(theme::MASK_DEEP),
        px(1.5),
        rgb(theme::COPPER),
        BorderStyle::Solid,
    ));

    let pat = frame.out_vals[0];
    let pkg_w = (pcb.size.width.as_f32() - 30.0) / 8.0;
    for i in 0..8usize {
        let px_x = pcb.origin.x.as_f32() + 8.0 + (i as f32) * (pkg_w + 2.0);
        let on = ((pat >> i) & 1) != 0;
        let col_hex = if on {
            palette_color_4bit(((i % 7) + 1) as u8)
        } else {
            theme::LAMP_OFF
        };
        window.paint_quad(quad(
            rect_px(px_x, pcb.origin.y.as_f32() + 26.0, pkg_w, 42.0),
            px(2.0),
            rgb(col_hex),
            px(1.0),
            rgb(theme::PIN_GOLD),
            BorderStyle::Solid,
        ));
    }

    paint_canvas_text(
        window,
        cx,
        format!("DATA 0x{:02X}", pat & 0xFF),
        point(px(x + w * 0.5), px(y + h - 30.0)),
        theme::T13,
        theme::FONT_MONO,
        FontWeight::BOLD,
        rgb(theme::INK_2),
    );
}

/// Generic Avionics Test Fixture fallback: 7-seg readout + 8-bit binary bar + status lamps.
fn paint_generic_fixture(
    bounds: Bounds<Pixels>,
    frame: &ContraptionFrame,
    window: &mut Window,
    cx: &mut App,
) {
    paint_seven_seg_bench(bounds, frame, window, cx);
}

// ---------------------------------------------------------------------------
// Low-Level Canvas Primitives (Beveled 7-Seg, Meters, Lamps, Key Switches)
// ---------------------------------------------------------------------------

#[inline]
fn rect_px(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w.max(0.0)), px(h.max(0.0))))
}

fn paint_key_switch(
    window: &mut Window,
    cx: &mut App,
    b: Bounds<Pixels>,
    label: &str,
    turned: bool,
) {
    let x = b.origin.x.as_f32();
    let y = b.origin.y.as_f32();
    let w = b.size.width.as_f32();
    let h = b.size.height.as_f32();

    window.paint_quad(quad(
        b,
        px(2.0),
        linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::STEEL_700), 0.0),
            linear_color_stop(rgb(theme::STEEL_800), 1.0),
        ),
        px(1.0),
        rgb(if turned {
            theme::SIG_ONE
        } else {
            theme::STEEL_500
        }),
        BorderStyle::Solid,
    ));

    // Recessed octagonal key lock well + rectangular key blade rotated 0 deg (OFF) / 90 deg (ON)
    let well = rect_px(x + w * 0.5 - 16.0, y + 8.0, 32.0, 32.0);
    materials::paint_chamfer_rect(
        window,
        well,
        6.0,
        rgb(theme::STEEL_950).into(),
        Some((1.0, rgb(theme::STEEL_500))),
    );

    let blade = if turned {
        rect_px(x + w * 0.5 - 14.0, y + 20.0, 28.0, 8.0)
    } else {
        rect_px(x + w * 0.5 - 4.0, y + 10.0, 8.0, 28.0)
    };
    window.paint_quad(quad(
        blade,
        px(1.0),
        rgb(if turned {
            theme::SIG_ONE
        } else {
            theme::PIN_GOLD
        }),
        px(1.0),
        rgb(theme::SHADOW_INK),
        BorderStyle::Solid,
    ));

    paint_canvas_text(
        window,
        cx,
        label,
        point(px(x + w * 0.5), px(y + h - 12.0)),
        theme::T11,
        theme::FONT_DISPLAY,
        FontWeight::BOLD,
        rgb(if turned { theme::SIG_ONE } else { theme::INK_2 }),
    );
}

fn paint_steel_bolt(window: &mut Window, b: Bounds<Pixels>, engaged: bool) {
    window.paint_quad(quad(
        b,
        px(1.0),
        linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::STEEL_600), 0.0),
            linear_color_stop(rgb(theme::STEEL_800), 1.0),
        ),
        px(1.0),
        rgb(if engaged {
            theme::AMBER
        } else {
            theme::STEEL_RIM_HI
        }),
        BorderStyle::Solid,
    ));
}

fn paint_canvas_lamp(
    window: &mut Window,
    cx: &mut App,
    b: Bounds<Pixels>,
    legend: &str,
    state: LampState,
) {
    let (top_hex, bot_hex, border_hex) = match state {
        LampState::Off => (theme::LAMP_OFF, theme::STEEL_950, theme::STEEL_500),
        LampState::Amber => (theme::LAMP_AMBER_TOP, theme::LAMP_AMBER_BOT, theme::AMBER),
        LampState::Green => (theme::LAMP_GREEN_TOP, theme::LAMP_GREEN_BOT, theme::SIG_ONE),
        LampState::Red => (theme::LAMP_RED_TOP, theme::LAMP_RED_BOT, theme::SIG_X),
        LampState::Ice => (theme::LAMP_ICE_TOP, theme::LAMP_ICE_BOT, theme::SIG_Z),
    };
    let lit = state != LampState::Off;
    if lit {
        window.paint_drop_shadows(
            b,
            Corners::all(px(2.0)),
            &[BoxShadow {
                color: theme::rgba_hex(border_hex, 0.35).into(),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(10.0),
                spread_radius: px(0.0),
                inset: false,
            }],
        );
    }
    window.paint_quad(quad(
        b,
        px(2.0),
        linear_gradient(
            180.0,
            linear_color_stop(rgb(top_hex), 0.0),
            linear_color_stop(rgb(bot_hex), 1.0),
        ),
        px(1.0),
        rgb(border_hex),
        BorderStyle::Solid,
    ));
    let text_color = if lit {
        rgb(theme::STEEL_950)
    } else {
        theme::rgba_hex(theme::SILK, 0.36)
    };
    paint_canvas_text(
        window,
        cx,
        legend,
        point(
            px(b.origin.x.as_f32() + b.size.width.as_f32() * 0.5),
            px(b.origin.y.as_f32() + b.size.height.as_f32() * 0.5),
        ),
        theme::T11,
        theme::FONT_DISPLAY,
        FontWeight::BOLD,
        text_color,
    );
}

fn paint_diagonal_hazard(window: &mut Window, b: Bounds<Pixels>, stripe_hex: u32, bg_hex: u32) {
    window.paint_quad(fill(b, rgb(bg_hex)));
    let x0 = b.origin.x.as_f32();
    let y0 = b.origin.y.as_f32();
    let w = b.size.width.as_f32();
    let h = b.size.height.as_f32();
    let step = 14.0;
    let mut sx = -h;
    while sx < w + h {
        let p1 = point(px((x0 + sx).clamp(x0, x0 + w)), px(y0 + h));
        let p2 = point(px((x0 + sx + 6.0).clamp(x0, x0 + w)), px(y0 + h));
        let p3 = point(px((x0 + sx + h + 6.0).clamp(x0, x0 + w)), px(y0));
        let p4 = point(px((x0 + sx + h).clamp(x0, x0 + w)), px(y0));
        let mut pb = PathBuilder::fill();
        pb.add_polygon(&[p1, p2, p3, p4], true);
        if let Ok(path) = pb.build() {
            window.paint_path(path, rgb(stripe_hex));
        }
        sx += step;
    }
}

fn paint_bar_meter(
    window: &mut Window,
    b: Bounds<Pixels>,
    segments: usize,
    lit: usize,
    color: Rgba,
    vertical: bool,
) {
    let segs = segments.max(1);
    let x = b.origin.x.as_f32();
    let y = b.origin.y.as_f32();
    let w = b.size.width.as_f32();
    let h = b.size.height.as_f32();
    let gap = 3.0;

    if vertical {
        let seg_h = ((h - gap * (segs.saturating_sub(1) as f32)) / segs as f32).max(2.0);
        for i in 0..segs {
            let sy = y + h - (i as f32 + 1.0) * seg_h - (i as f32) * gap;
            let on = i < lit;
            window.paint_quad(quad(
                rect_px(x, sy, w, seg_h),
                px(1.0),
                if on { color } else { rgb(theme::LAMP_OFF) },
                px(0.5),
                rgb(theme::STEEL_500),
                BorderStyle::Solid,
            ));
        }
    } else {
        let seg_w = ((w - gap * (segs.saturating_sub(1) as f32)) / segs as f32).max(2.0);
        for i in 0..segs {
            let sx = x + (i as f32) * (seg_w + gap);
            let on = i < lit;
            window.paint_quad(quad(
                rect_px(sx, y, seg_w, h),
                px(1.0),
                if on { color } else { rgb(theme::LAMP_OFF) },
                px(0.5),
                rgb(theme::STEEL_500),
                BorderStyle::Solid,
            ));
        }
    }
}

fn paint_bit_strip(window: &mut Window, b: Bounds<Pixels>, byte: u8) {
    let x = b.origin.x.as_f32();
    let y = b.origin.y.as_f32();
    let w = b.size.width.as_f32();
    let h = b.size.height.as_f32();
    let gap = 3.0;
    let cell_w = ((w - gap * 7.0) / 8.0).max(4.0);
    for i in 0..8usize {
        let bit = 7 - i;
        let on = ((byte >> bit) & 1) != 0;
        let cx = x + (i as f32) * (cell_w + gap);
        window.paint_quad(quad(
            rect_px(cx, y, cell_w, h),
            px(2.0),
            rgb(if on {
                theme::LAMP_GREEN_TOP
            } else {
                theme::LAMP_OFF
            }),
            px(1.0),
            rgb(if on {
                theme::SIG_ONE
            } else {
                theme::STEEL_500
            }),
            BorderStyle::Solid,
        ));
    }
}

fn paint_pixel_matrix(
    window: &mut Window,
    b: Bounds<Pixels>,
    fb: &[u32; 256],
    dirty: bool,
    demo_step: u8,
) {
    let mut local_fb = *fb;
    if !dirty {
        hardware_displays::render_oled_demo_frame(&mut local_fb, demo_step);
    }

    window.paint_quad(quad(
        b,
        px(3.0),
        rgb(theme::STEEL_950),
        px(1.5),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));

    let pad = 6.0;
    let inner_w = (b.size.width.as_f32() - pad * 2.0).max(16.0);
    let inner_h = (b.size.height.as_f32() - pad * 2.0).max(16.0);
    let cell_w = inner_w / 16.0;
    let cell_h = inner_h / 16.0;
    let ox = b.origin.x.as_f32() + pad;
    let oy = b.origin.y.as_f32() + pad;

    for row in 0..16 {
        for col in 0..16 {
            let color = local_fb[row * 16 + col];
            window.paint_quad(fill(
                rect_px(
                    ox + col as f32 * cell_w + 0.6,
                    oy + row as f32 * cell_h + 0.6,
                    (cell_w - 1.2).max(1.0),
                    (cell_h - 1.2).max(1.0),
                ),
                rgb(color),
            ));
        }
    }
}

fn paint_seven_seg_digit(
    window: &mut Window,
    origin_x: f32,
    origin_y: f32,
    digit_w: f32,
    digit_h: f32,
    nibble: u8,
    dp_lit: bool,
) {
    let mask = hardware_displays::seven_seg_bitmask(nibble);
    let t = (digit_w * 0.165).clamp(3.2, 5.4);
    let gap = 1.6;
    let slant = 0.085;
    let y_ref = origin_y + digit_h * 0.5;

    let x_left = origin_x + t * 0.75;
    let x_right = origin_x + digit_w - t * 0.75;
    let y_top = origin_y + t * 0.65;
    let y_mid = origin_y + digit_h * 0.5;
    let y_bot = origin_y + digit_h - t * 0.65;

    paint_h_seg(window, x_left + gap, x_right - gap, y_top, t, slant, y_ref, (mask & 0x01) != 0);
    paint_v_seg(window, x_right, y_top + gap, y_mid - gap, t, slant, y_ref, (mask & 0x02) != 0);
    paint_v_seg(window, x_right, y_mid + gap, y_bot - gap, t, slant, y_ref, (mask & 0x04) != 0);
    paint_h_seg(window, x_left + gap, x_right - gap, y_bot, t, slant, y_ref, (mask & 0x08) != 0);
    paint_v_seg(window, x_left, y_mid + gap, y_bot - gap, t, slant, y_ref, (mask & 0x10) != 0);
    paint_v_seg(window, x_left, y_top + gap, y_mid - gap, t, slant, y_ref, (mask & 0x20) != 0);
    paint_h_seg(window, x_left + gap, x_right - gap, y_mid, t, slant, y_ref, (mask & 0x40) != 0);

    // Square decimal point (zero circles)
    let dp_sz = (t * 0.95).max(3.6);
    window.paint_quad(fill(
        rect_px(x_right + t * 0.95, y_bot - dp_sz * 0.5, dp_sz, dp_sz),
        rgb(if dp_lit {
            theme::AMBER
        } else {
            theme::LAMP_OFF
        }),
    ));
}

#[allow(clippy::too_many_arguments)]
fn paint_h_seg(
    window: &mut Window,
    x0: f32,
    x1: f32,
    y: f32,
    thickness: f32,
    slant: f32,
    y_ref: f32,
    lit: bool,
) {
    let half = thickness * 0.5;
    let tip = half * 0.95;
    let sx = |px_x: f32, px_y: f32| point(px(px_x + (y_ref - px_y) * slant), px(px_y));
    let poly = [
        sx(x0, y),
        sx(x0 + tip, y - half),
        sx(x1 - tip, y - half),
        sx(x1, y),
        sx(x1 - tip, y + half),
        sx(x0 + tip, y + half),
    ];
    let mut pb = PathBuilder::fill();
    pb.add_polygon(&poly, true);
    if let Ok(path) = pb.build() {
        window.paint_path(
            path,
            rgb(if lit { theme::AMBER } else { theme::LAMP_OFF }),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_v_seg(
    window: &mut Window,
    x: f32,
    y0: f32,
    y1: f32,
    thickness: f32,
    slant: f32,
    y_ref: f32,
    lit: bool,
) {
    let half = thickness * 0.5;
    let tip = half * 0.95;
    let sx = |px_x: f32, px_y: f32| point(px(px_x + (y_ref - px_y) * slant), px(px_y));
    let poly = [
        sx(x, y0),
        sx(x + half, y0 + tip),
        sx(x + half, y1 - tip),
        sx(x, y1),
        sx(x - half, y1 - tip),
        sx(x - half, y0 + tip),
    ];
    let mut pb = PathBuilder::fill();
    pb.add_polygon(&poly, true);
    if let Ok(path) = pb.build() {
        window.paint_path(
            path,
            rgb(if lit { theme::AMBER } else { theme::LAMP_OFF }),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_canvas_text(
    window: &mut Window,
    cx: &mut App,
    text: impl Into<SharedString>,
    center: Point<Pixels>,
    font_size: f32,
    family: &'static str,
    weight: FontWeight,
    color: Rgba,
) {
    let s: SharedString = text.into();
    if s.is_empty() {
        return;
    }
    let sz = font_size.max(theme::T11);
    let run = TextRun {
        len: s.len(),
        font: Font {
            family: family.into(),
            features: FontFeatures::default(),
            fallbacks: None,
            weight,
            style: FontStyle::Normal,
        },
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(s, px(sz), &[run], None);
    let origin = point(
        px(center.x.as_f32() - line.width.as_f32() * 0.5),
        px(center.y.as_f32() - sz * 0.60),
    );
    let _ = line.paint(origin, px(sz * 1.25), TextAlign::Left, None, window, cx);
}

#[allow(clippy::too_many_arguments)]
fn paint_canvas_text_left(
    window: &mut Window,
    cx: &mut App,
    text: impl Into<SharedString>,
    origin: Point<Pixels>,
    font_size: f32,
    family: &'static str,
    weight: FontWeight,
    color: Rgba,
) {
    let s: SharedString = text.into();
    if s.is_empty() {
        return;
    }
    let sz = font_size.max(theme::T11);
    let run = TextRun {
        len: s.len(),
        font: Font {
            family: family.into(),
            features: FontFeatures::default(),
            fallbacks: None,
            weight,
            style: FontStyle::Normal,
        },
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(s, px(sz), &[run], None);
    let _ = line.paint(origin, px(sz * 1.25), TextAlign::Left, None, window, cx);
}

#[allow(dead_code)]
fn lamp_state_from_color(color: Option<LampColor>, on: bool) -> LampState {
    if !on {
        return LampState::Off;
    }
    match color {
        Some(LampColor::Amber) => LampState::Amber,
        Some(LampColor::Red) => LampState::Red,
        Some(LampColor::Ice) => LampState::Ice,
        Some(LampColor::Green) | None => LampState::Green,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[::core::prelude::v1::test]
    fn launch_interlock_opens_only_when_safe_goes_dark() {
        let mut inp = ContraptionInputs {
            reduce_motion: true,
            ..Default::default()
        };
        inp.inputs.insert("a".into(), LogicVec::from_u64(1, 1));
        inp.inputs.insert("b".into(), LogicVec::from_u64(0, 1));
        inp.outputs.insert("y".into(), LogicVec::from_u64(1, 1));
        let f_safe = frame(ContraptionKind::LaunchInterlock, &inp);
        assert_eq!(f_safe.primary_mech, 0.0);
        assert_eq!(f_safe.lamps[0], ("SAFE".into(), LampState::Amber));
        assert!(!f_safe.animating);

        inp.inputs.insert("b".into(), LogicVec::from_u64(1, 1));
        inp.outputs.insert("y".into(), LogicVec::from_u64(0, 1));
        let f_open = frame(ContraptionKind::LaunchInterlock, &inp);
        assert_eq!(f_open.primary_mech, 1.0);
        assert_eq!(f_open.lamps[0], ("SAFE".into(), LampState::Off));
        assert_eq!(f_open.lamps[1], ("ARMED".into(), LampState::Red));
    }

    #[::core::prelude::v1::test]
    fn launch_interlock_tweens_during_motion_mech_and_stops_when_idle() {
        let t0 = Instant::now();
        let mut inp = ContraptionInputs {
            now: t0 + Duration::from_millis(100),
            reduce_motion: false,
            ..Default::default()
        };
        inp.outputs.insert("y".into(), LogicVec::from_u64(0, 1));
        inp.last_changed.insert("y".into(), t0);
        let mid = frame(ContraptionKind::LaunchInterlock, &inp);
        assert!(mid.animating);
        assert!(mid.primary_mech > 0.0 && mid.primary_mech < 1.0);

        inp.now = t0 + Duration::from_millis(500);
        let done = frame(ContraptionKind::LaunchInterlock, &inp);
        assert!(!done.animating);
        assert_eq!(done.primary_mech, 1.0);
    }

    #[::core::prelude::v1::test]
    fn docking_code_latch_holds_code_even_when_dials_change() {
        let mut inp = ContraptionInputs {
            reduce_motion: true,
            ..Default::default()
        };
        inp.inputs.insert("d".into(), LogicVec::from_u64(0x3C, 8));
        inp.outputs.insert("q".into(), LogicVec::from_u64(0x5A, 8));
        let f = frame(ContraptionKind::DockingCodeLatch, &inp);
        assert_eq!(f.readout_hex, Some(0x5A));
        assert_eq!(f.primary_mech, 1.0);
        assert_eq!(f.lamps[0], ("TARGET MATCH".into(), LampState::Green));
    }

    #[::core::prelude::v1::test]
    fn all_26_contraption_kinds_produce_valid_frames() {
        let all = [
            ContraptionKind::LaunchInterlock,
            ContraptionKind::HatchSensor,
            ContraptionKind::Airlock,
            ContraptionKind::DockingLatches,
            ContraptionKind::ReactorAlarm,
            ContraptionKind::CameraRouter,
            ContraptionKind::DeckLights,
            ContraptionKind::BitAbacus,
            ContraptionKind::ArcadeScoreboard,
            ContraptionKind::DepthGauge,
            ContraptionKind::MarqueeSign,
            ContraptionKind::PocketCalculator,
            ContraptionKind::ElevatorCall,
            ContraptionKind::PhotoFinish,
            ContraptionKind::DockingCodeLatch,
            ContraptionKind::ConveyorCounter,
            ContraptionKind::TickerTape,
            ContraptionKind::CargoLockers,
            ContraptionKind::VaultDoor,
            ContraptionKind::BaggageBelt,
            ContraptionKind::SevenSegBench,
            ContraptionKind::FlightComputer,
            ContraptionKind::SerialTerminal,
            ContraptionKind::OledPanel,
            ContraptionKind::LedStrip,
            ContraptionKind::Generic,
        ];
        let inp = ContraptionInputs::default();
        for kind in all {
            let f = frame(kind, &inp);
            assert!(!f.title.is_empty());
            assert!(f.primary_mech >= 0.0 && f.primary_mech <= 1.0);
        }
    }
}
