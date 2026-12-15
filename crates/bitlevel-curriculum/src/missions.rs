//! Player-facing mission layer (codename, goal, machine, payoff script) keyed by level id.
//!
//! Phase 6 contract stub: the data table is owned by the missions worktree. `mission_for`
//! returns `None` until authored missions land, and the UI falls back to `LevelSpec` text.

use bitlevel_core::LevelId;

/// How a port is presented to the player (decides board part + machine control).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortRole {
    Switch,
    Key,
    Button,
    DipBank,
    Clock,
    Lamp,
    Actuator,
    Display,
    Meter,
}

/// Annunciator lens color for a lamp port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LampColor {
    Amber,
    Green,
    Red,
    Ice,
}

/// Machine-facing name and role for one level port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortLabel {
    pub port: String,
    pub label: String,
    pub role: PortRole,
    pub lamp: Option<LampColor>,
}

/// Which live machine a mission drives in the machine bay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContraptionKind {
    LaunchInterlock,
    HatchSensor,
    Airlock,
    DockingLatches,
    ReactorAlarm,
    CameraRouter,
    DeckLights,
    BitAbacus,
    ArcadeScoreboard,
    DepthGauge,
    MarqueeSign,
    PocketCalculator,
    ElevatorCall,
    PhotoFinish,
    DockingCodeLatch,
    ConveyorCounter,
    TickerTape,
    CargoLockers,
    VaultDoor,
    BaggageBelt,
    SevenSegBench,
    FlightComputer,
    SerialTerminal,
    OledPanel,
    LedStrip,
    Generic,
}

/// One scripted step of the payoff run played on the player's passing circuit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayoffStep {
    pub inputs: Vec<(String, u64)>,
    pub clock_edges: u32,
    pub hold_ms: u32,
    pub caption: String,
}

/// Authored mission text and machine wiring for one level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionBrief {
    pub level: LevelId,
    pub codename: String,
    pub goal: String,
    pub situation: String,
    pub port_labels: Vec<PortLabel>,
    pub contraption: ContraptionKind,
    pub payoff: Vec<PayoffStep>,
    pub next_hook: Option<String>,
}

impl MissionBrief {
    /// Look up the machine label for a level port name.
    pub fn label_for(&self, port: &str) -> Option<&PortLabel> {
        self.port_labels.iter().find(|p| p.port == port)
    }
}

/// Return the authored mission for `id`, if one exists.
pub fn mission_for(id: &LevelId) -> Option<MissionBrief> {
    let _ = id;
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn stub_has_no_missions_and_label_lookup_works() {
        assert!(mission_for(&LevelId::new("1.01")).is_none());
        let brief = MissionBrief {
            level: LevelId::new("1.01"),
            codename: "LAUNCH INTERLOCK".into(),
            goal: "Keep the SAFE lamp lit unless both launch keys are turned.".into(),
            situation: String::new(),
            port_labels: vec![PortLabel {
                port: "a".into(),
                label: "KEY 1".into(),
                role: PortRole::Key,
                lamp: None,
            }],
            contraption: ContraptionKind::LaunchInterlock,
            payoff: Vec::new(),
            next_hook: None,
        };
        assert_eq!(brief.label_for("a").map(|p| p.label.as_str()), Some("KEY 1"));
        assert!(brief.label_for("zz").is_none());
    }
}
