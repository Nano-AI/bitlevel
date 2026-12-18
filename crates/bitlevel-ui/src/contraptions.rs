//! Live machine state shared by the on-board device (`board_device.rs`).
//!
//! Collects the circuit's live port values every frame, remembers when each port last changed so
//! mechanisms can tween (event-driven, no idle loops), and picks which machine a mission drives.

use crate::controller::{AppScreen, GameController};
use crate::theme;
use bitlevel_core::{LevelId, LogicVec, PortDir, ProtocolKind, TierId};
use bitlevel_curriculum::ContraptionKind;
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Snapshot of live circuit values plus per-port change timestamps.
#[derive(Debug, Clone)]
pub struct ContraptionInputs {
    pub inputs: BTreeMap<String, LogicVec>,
    pub outputs: BTreeMap<String, LogicVec>,
    pub last_changed: BTreeMap<String, Instant>,
    pub now: Instant,
    pub reduce_motion: bool,
    /// Port values sampled once per simulated clock tick, oldest first (at most `MAX_TICKS`).
    pub ticks: Vec<Tick>,
}

/// Every port's value after one clock tick (`None` = undriven).
pub type Tick = BTreeMap<String, Option<u64>>;

/// Clock ticks remembered for sequential machines (tape, film strip, queue replay).
pub const MAX_TICKS: usize = 32;

impl Default for ContraptionInputs {
    fn default() -> Self {
        Self {
            inputs: BTreeMap::new(),
            outputs: BTreeMap::new(),
            last_changed: BTreeMap::new(),
            now: Instant::now(),
            reduce_motion: false,
            ticks: Vec::new(),
        }
    }
}

impl ContraptionInputs {
    /// Current value of input `port` (0 when absent).
    pub fn input(&self, port: &str) -> u64 {
        self.inputs
            .get(port)
            .and_then(|lv| lv.to_u128())
            .map(|v| v as u64)
            .unwrap_or(0)
    }

    /// Current value of output `port`, or `None` while nothing drives it (Z/X or no netlist).
    pub fn output(&self, port: &str) -> Option<u64> {
        self.outputs
            .get(port)
            .and_then(|lv| lv.to_u128())
            .map(|v| v as u64)
    }

    /// Bit width of output `port` (1 when unknown).
    pub fn output_width(&self, port: &str) -> usize {
        self.outputs.get(port).map(|lv| lv.width()).unwrap_or(1)
    }

    /// `true` while any port changed less than one mechanism tween ago.
    pub fn is_animating(&self) -> bool {
        !self.reduce_motion
            && self
                .last_changed
                .values()
                .any(|t| self.now.saturating_duration_since(*t) < theme::MOTION_MECH)
    }
}

#[derive(Default)]
struct TweenStore {
    scope: Option<LevelId>,
    values: BTreeMap<String, u64>,
    changed_at: BTreeMap<String, Instant>,
    cycle: Option<u64>,
    ticks: std::collections::VecDeque<Tick>,
}

impl TweenStore {
    /// Append `sample` once per new simulator `cycle`; a cycle that goes backwards (rebuild/reset)
    /// starts a fresh history.
    fn record_tick(&mut self, cycle: Option<u64>, sample: impl FnOnce() -> Tick) {
        let Some(c) = cycle else { return };
        if self.cycle.is_some_and(|prev| c < prev) {
            self.ticks.clear();
        }
        if self.cycle != Some(c) {
            if self.ticks.len() == MAX_TICKS {
                self.ticks.pop_front();
            }
            self.ticks.push_back(sample());
        }
        self.cycle = Some(c);
    }
}

static TWEEN_STORE: OnceLock<Mutex<TweenStore>> = OnceLock::new();

/// Eased `0.0..=1.0` position of a two-state mechanism keyed on `port`, moving toward `active`.
/// Starts from the opposite end when `port` changed less than `MOTION_MECH` ago, else rests.
pub fn tween_bool(inputs: &ContraptionInputs, port: &str, active: bool) -> f32 {
    let target = if active { 1.0 } else { 0.0 };
    if inputs.reduce_motion {
        return target;
    }
    let Some(changed_at) = inputs.last_changed.get(port) else {
        return target;
    };
    let dur = theme::MOTION_MECH.as_secs_f32();
    let elapsed = inputs.now.saturating_duration_since(*changed_at).as_secs_f32();
    if dur <= 0.0 || elapsed >= dur {
        return target;
    }
    let eased = theme::ease_out_cubic(elapsed / dur);
    if active { eased } else { 1.0 - eased }
}

/// Which machine the active mission (or sandbox) drives.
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
        "7.09" => ContraptionKind::SerialTerminal,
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
            Some(TierId::Tier7Machine32) => ContraptionKind::FlightComputer,
            _ => ContraptionKind::Generic,
        },
    }
}

/// Read every port of the active level, stamp changed ports, and return the live snapshot.
pub fn live_inputs(controller: &GameController) -> ContraptionInputs {
    let now = Instant::now();
    let (ports, scope) = if controller.screen == AppScreen::Sandbox {
        let preset = controller
            .active_sandbox_idx
            .and_then(|i| controller.sandbox_presets.get(i));
        (
            preset.map(|p| p.ports.clone()).unwrap_or_default(),
            preset
                .map(|p| LevelId::new(p.id.as_str()))
                .unwrap_or_else(|| controller.active_level_id.clone()),
        )
    } else {
        (
            controller
                .active_level()
                .map(|l| l.ports.clone())
                .unwrap_or_default(),
            controller.active_level_id.clone(),
        )
    };

    let mut inputs = controller.input_port_states.clone();
    let mut outputs = BTreeMap::new();
    for p in &ports {
        match p.dir {
            PortDir::Input => {
                inputs
                    .entry(p.name.clone())
                    .or_insert_with(|| LogicVec::from_u64(0, p.width));
            }
            PortDir::Output | PortDir::InOut => {
                let val = controller
                    .output_value(&p.name)
                    .unwrap_or_else(|| LogicVec::unknown(p.width));
                outputs.insert(p.name.clone(), val);
            }
        }
    }

    let cycle = controller.sim_engine.as_ref().map(|e| e.cycle());
    let (last_changed, ticks) = {
        let mut store = TWEEN_STORE
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if store.scope.as_ref() != Some(&scope) {
            store.scope = Some(scope);
            store.values.clear();
            store.changed_at.clear();
            store.cycle = None;
            store.ticks.clear();
        }
        for (k, v) in inputs.iter().chain(outputs.iter()) {
            // Undriven reads as u64::MAX so "nothing → 0" also counts as a change.
            let num = v.to_u128().map(|n| n as u64).unwrap_or(u64::MAX);
            if let Some(prev) = store.values.insert(k.clone(), num)
                && prev != num
            {
                store.changed_at.insert(k.clone(), now);
            }
        }
        store.record_tick(cycle, || {
            inputs
                .iter()
                .chain(outputs.iter())
                .map(|(k, v)| (k.clone(), v.to_u128().map(|n| n as u64)))
                .collect()
        });
        (store.changed_at.clone(), store.ticks.iter().cloned().collect())
    };

    ContraptionInputs {
        inputs,
        outputs,
        last_changed,
        now,
        reduce_motion: theme::reduce_motion(),
        ticks,
    }
}

/// "HATCH SHUT" → "Hatch shut". Mixed-case text, 1-letter words, words with digits and common
/// hardware acronyms are left alone.
pub(crate) fn sentence_case(s: &str) -> String {
    const KEEP: &[&str] = &[
        "ALU", "CPU", "LED", "LEDS", "OLED", "UART", "SPI", "PC", "RAM", "ROM", "MMIO", "IO", "XOR",
        "NAND", "NOR", "AND", "OR", "NOT", "ASIC",
    ];
    let mut out = String::with_capacity(s.len());
    let mut first = true;
    for (i, word) in s.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let shouty = word.len() > 1
            && word.chars().any(|c| c.is_ascii_uppercase())
            && !word.chars().any(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && !KEEP.contains(&word);
        if shouty {
            let lower = word.to_ascii_lowercase();
            if first {
                let mut cs = lower.chars();
                if let Some(c) = cs.next() {
                    out.push(c.to_ascii_uppercase());
                    out.push_str(cs.as_str());
                }
            } else {
                out.push_str(&lower);
            }
        } else {
            out.push_str(word);
        }
        if !word.is_empty() {
            first = false;
        }
    }
    out
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[::core::prelude::v1::test]
    fn tween_runs_for_one_mech_duration_then_rests() {
        let t0 = Instant::now();
        let mut inp = ContraptionInputs {
            now: t0 + Duration::from_millis(100),
            ..Default::default()
        };
        inp.last_changed.insert("y".into(), t0);
        let mid = tween_bool(&inp, "y", true);
        assert!(mid > 0.0 && mid < 1.0);
        assert!(inp.is_animating());

        inp.now = t0 + Duration::from_millis(500);
        assert_eq!(tween_bool(&inp, "y", true), 1.0);
        assert_eq!(tween_bool(&inp, "y", false), 0.0);
        assert!(!inp.is_animating());

        inp.reduce_motion = true;
        inp.now = t0;
        assert_eq!(tween_bool(&inp, "y", true), 1.0);
        assert!(!inp.is_animating());
    }

    #[::core::prelude::v1::test]
    fn ticks_append_once_per_cycle_and_reset_when_cycle_rewinds() {
        let mut store = TweenStore::default();
        let tick = |v: u64| -> Tick { [("q".to_string(), Some(v))].into() };
        store.record_tick(None, || tick(9));
        assert!(store.ticks.is_empty(), "no simulator, no history");
        store.record_tick(Some(1), || tick(1));
        store.record_tick(Some(1), || tick(99));
        store.record_tick(Some(2), || tick(2));
        assert_eq!(store.ticks.len(), 2, "repainting the same cycle does not append");
        assert_eq!(store.ticks[1]["q"], Some(2));
        for c in 3..100 {
            store.record_tick(Some(c), || tick(c));
        }
        assert_eq!(store.ticks.len(), MAX_TICKS);
        assert_eq!(store.ticks.back().unwrap()["q"], Some(99));
        store.record_tick(Some(1), || tick(7));
        assert_eq!(store.ticks.len(), 1, "a rebuilt simulator starts a fresh tape");
    }

    #[::core::prelude::v1::test]
    fn undriven_outputs_read_as_none() {
        let mut inp = ContraptionInputs::default();
        inp.outputs.insert("y".into(), LogicVec::unknown(1));
        inp.outputs.insert("z".into(), LogicVec::from_u64(1, 1));
        assert_eq!(inp.output("y"), None);
        assert_eq!(inp.output("z"), Some(1));
        assert_eq!(inp.input("missing"), 0);
    }

    #[::core::prelude::v1::test]
    fn sentence_case_softens_shouting_only() {
        assert_eq!(sentence_case("HATCH SHUT"), "Hatch shut");
        assert_eq!(sentence_case("KEY 1"), "Key 1");
        assert_eq!(sentence_case("REG A"), "Reg A");
        assert_eq!(sentence_case("Light the AJAR lamp"), "Light the ajar lamp");
        assert_eq!(sentence_case("FLIGHT ALU"), "Flight ALU");
        assert_eq!(sentence_case("0xFF wraps"), "0xFF wraps");
    }
}
