//! Player-facing mission layer (codename, goal, machine, payoff script) keyed by level id.
//!
//! Supplies concrete avionics and flight-bench framing for all 99 campaign levels without
//! modifying the underlying `LevelSpec` catalog definitions.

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
    let key = id.0.as_str();
    tier1_mission(key)
        .or_else(|| tier2_mission(key))
        .or_else(|| tier3_mission(key))
        .or_else(|| tier4_mission(key))
        .or_else(|| tier5_mission(key))
        .or_else(|| tier6_mission(key))
        .or_else(|| tier7_mission(key))
}

fn pl(port: &str, label: &str, role: PortRole, lamp: Option<LampColor>) -> PortLabel {
    PortLabel {
        port: port.into(),
        label: label.into(),
        role,
        lamp,
    }
}

fn step(inputs: &[(&str, u64)], clock_edges: u32, hold_ms: u32, caption: &str) -> PayoffStep {
    PayoffStep {
        inputs: inputs.iter().map(|&(k, v)| (k.into(), v)).collect(),
        clock_edges,
        hold_ms,
        caption: caption.into(),
    }
}

#[allow(clippy::too_many_arguments)]
fn brief(
    level: &str,
    codename: &str,
    goal: &str,
    situation: &str,
    port_labels: Vec<PortLabel>,
    contraption: ContraptionKind,
    payoff: Vec<PayoffStep>,
    next_hook: Option<&str>,
) -> MissionBrief {
    MissionBrief {
        level: LevelId::new(level),
        codename: codename.into(),
        goal: goal.into(),
        situation: situation.into(),
        port_labels,
        contraption,
        payoff,
        next_hook: next_hook.map(str::to_string),
    }
}

fn cpu_std_ports(in_label: &str, out_label: &str) -> Vec<PortLabel> {
    vec![
        pl("clk", "CLOCK", PortRole::Clock, None),
        pl("rst", "RESET", PortRole::Button, None),
        pl("mmio_in", in_label, PortRole::DipBank, None),
        pl("mmio_out", out_label, PortRole::Display, None),
        pl("halted", "HALTED", PortRole::Lamp, Some(LampColor::Red)),
    ]
}

fn tt_asic_ports() -> Vec<PortLabel> {
    vec![
        pl("clk", "CLOCK", PortRole::Clock, None),
        pl("rst_n", "RESET N", PortRole::Button, None),
        pl("ena", "CHIP ENA", PortRole::Switch, None),
        pl("ui_in", "HOST IN", PortRole::DipBank, None),
        pl("uo_out", "HOST OUT", PortRole::Display, None),
        pl("uio", "PROTO PINS", PortRole::DipBank, None),
    ]
}

fn tier1_mission(id: &str) -> Option<MissionBrief> {
    use ContraptionKind::*;
    use LampColor::*;
    use PortRole::*;

    Some(match id {
        "1.01" => brief(
            "1.01",
            "LAUNCH INTERLOCK",
            "Keep the SAFE lamp lit unless both launch keys are turned.",
            "Silo 4 opens when its SAFE lamp goes dark. Two officers each hold one key, and one key alone must never open it.",
            vec![
                pl("a", "KEY 1", Key, None),
                pl("b", "KEY 2", Key, None),
                pl("y", "SAFE", Lamp, Some(Amber)),
            ],
            LaunchInterlock,
            vec![
                step(&[("a", 0), ("b", 0)], 0, 900, "Both keys out. SAFE lit."),
                step(&[("a", 1), ("b", 0)], 0, 900, "Key 1 turned. Still safe."),
                step(&[("a", 0), ("b", 1)], 0, 900, "Key 2 alone. Still safe."),
                step(&[("a", 1), ("b", 1)], 0, 900, "Both keys turned. Silo open."),
            ],
            Some("In 1.02 you build an inverter out of this NAND."),
        ),
        "1.02" => brief(
            "1.02",
            "CARGO HATCH",
            "Light the AJAR lamp whenever the hatch sensor does not read SHUT.",
            "The cargo hatch reports SHUT when it latches. The crew wants a lamp for the opposite case, and the parts bin only has NAND gates.",
            vec![
                pl("a", "HATCH SHUT", Switch, None),
                pl("y", "AJAR", Lamp, Some(Red)),
            ],
            HatchSensor,
            vec![
                step(&[("a", 1)], 0, 900, "Hatch latched. AJAR off."),
                step(&[("a", 0)], 0, 900, "Hatch swings open. AJAR on."),
                step(&[("a", 1)], 0, 900, "Latched again."),
            ],
            Some("1.02a uses your inverter to build OR."),
        ),
        "1.02a" => brief(
            "1.02a",
            "AIRLOCK PUMP",
            "Run the PUMP if the suit is sealed or cycle is pressed, using only NAND and NOT.",
            "The airlock pump starts filling the chamber the moment anyone begins the procedure. The parts bin still holds only NAND and NOT, so OR has to be built.",
            vec![
                pl("a", "SUIT SEALED", Switch, None),
                pl("b", "CYCLE", Button, None),
                pl("or_out", "PUMP", Lamp, Some(Amber)),
            ],
            Airlock,
            vec![
                step(&[("a", 0), ("b", 0)], 0, 900, "Nobody started. Pump off."),
                step(&[("a", 1), ("b", 0)], 0, 900, "Suit sealed. Pump spins up."),
                step(&[("a", 0), ("b", 1)], 0, 900, "Cycle pressed alone. Pump on."),
                step(&[("a", 1), ("b", 1)], 0, 900, "Both on. Pump keeps running."),
            ],
            Some("1.03 adds the outer door, which needs both."),
        ),
        "1.03" => brief(
            "1.03",
            "AIRLOCK",
            "Open the OUTER DOOR only with suit sealed and cycle pressed. Run the PUMP if either is on.",
            "The airlock pre-pressurizes as soon as anyone starts the procedure. The outer door waits for both checks.",
            vec![
                pl("a", "SUIT SEALED", Switch, None),
                pl("b", "CYCLE", Button, None),
                pl("and_out", "OUTER DOOR", Actuator, None),
                pl("or_out", "PUMP", Lamp, Some(Amber)),
            ],
            Airlock,
            vec![
                step(&[("a", 0), ("b", 0)], 0, 900, "Idle."),
                step(&[("a", 1), ("b", 0)], 0, 900, "Suit sealed. Pump spins up."),
                step(&[("a", 1), ("b", 1)], 0, 900, "Cycle pressed. Door opens."),
                step(&[("a", 1), ("b", 0)], 0, 900, "Cycle released. Door shuts."),
            ],
            Some("1.04 adds the gates that compare two latches."),
        ),
        "1.04" => brief(
            "1.04",
            "DOCKING LATCHES",
            "CLEAR when both latches are open, MISALIGNED when exactly one is shut, LEVEL when they match.",
            "A docking collar has a latch on each side. Undocking is safe only with both open, and a half-shut collar twists the hull.",
            vec![
                pl("a", "LATCH L", Switch, None),
                pl("b", "LATCH R", Switch, None),
                pl("nor_out", "CLEAR", Lamp, Some(Green)),
                pl("xor_out", "MISALIGNED", Lamp, Some(Red)),
                pl("xnor_out", "LEVEL", Lamp, Some(Green)),
            ],
            DockingLatches,
            vec![
                step(&[("a", 0), ("b", 0)], 0, 900, "Both open. Clear to undock."),
                step(&[("a", 1), ("b", 0)], 0, 900, "Left shut. Misaligned."),
                step(&[("a", 0), ("b", 1)], 0, 900, "Right shut. Misaligned."),
                step(&[("a", 1), ("b", 1)], 0, 900, "Both shut. Level and locked."),
            ],
            Some("1.05 hands you four sensors and a gate budget."),
        ),
        "1.05" => brief(
            "1.05",
            "REACTOR KLAXON",
            "Sound the klaxon when the core is hot with coolant low, or radiation reads with the shield down.",
            "Four sensors feed the reactor alarm. The panel has room for very few gates, so find the shortest expression.",
            vec![
                pl("a", "CORE HOT", Switch, None),
                pl("b", "COOLANT LOW", Switch, None),
                pl("c", "SHIELD UP", Switch, None),
                pl("d", "RADIATION", Switch, None),
                pl("alarm", "KLAXON", Lamp, Some(Red)),
            ],
            ReactorAlarm,
            vec![
                step(&[("a", 0), ("b", 0), ("c", 1), ("d", 0)], 0, 900, "All quiet."),
                step(&[("a", 1), ("b", 0), ("c", 1), ("d", 0)], 0, 900, "Core hot, coolant fine. Quiet."),
                step(&[("a", 1), ("b", 1), ("c", 1), ("d", 0)], 0, 900, "Hot and low on coolant. Klaxon."),
                step(&[("a", 0), ("b", 0), ("c", 1), ("d", 1)], 0, 900, "Shield up, radiation. Quiet."),
                step(&[("a", 0), ("b", 0), ("c", 0), ("d", 1)], 0, 900, "Shield down. Klaxon."),
            ],
            Some("1.05a switches one monitor between two cameras."),
        ),
        "1.05a" => brief(
            "1.05a",
            "CAMERA SWITCH",
            "Show CAM 0 on MONITOR when CHANNEL is 0, and CAM 1 when CHANNEL is 1.",
            "The bridge monitor shows one hull camera at a time. A single channel switch picks which of the two feeds gets through.",
            vec![
                pl("d0", "CAM 0", Switch, None),
                pl("d1", "CAM 1", Switch, None),
                pl("sel", "CHANNEL", Switch, None),
                pl("y", "MONITOR", Lamp, Some(Green)),
            ],
            CameraRouter,
            vec![
                step(&[("d0", 1), ("d1", 0), ("sel", 0)], 0, 900, "Channel 0. Cam 0 on screen."),
                step(&[("d0", 1), ("d1", 0), ("sel", 1)], 0, 900, "Channel 1. Cam 1 is dark, so is the screen."),
                step(&[("d0", 1), ("d1", 1), ("sel", 1)], 0, 900, "Cam 1 comes on. The screen follows."),
                step(&[("d0", 0), ("d1", 1), ("sel", 0)], 0, 900, "Back to channel 0. Cam 0 is off."),
            ],
            Some("1.06 stacks three choosers to pick from four cameras."),
        ),
        "1.06" => brief(
            "1.06",
            "CAMERA ROUTER",
            "Pass the camera input chosen by CHANNEL (0-3) straight onto MONITOR.",
            "Four hull cameras share one bridge monitor. Flip the 2-bit channel selector to switch which camera drives the screen.",
            vec![
                pl("d0", "CAM 0", Switch, None),
                pl("d1", "CAM 1", Switch, None),
                pl("d2", "CAM 2", Switch, None),
                pl("d3", "CAM 3", Switch, None),
                pl("sel", "CHANNEL", DipBank, None),
                pl("y", "MONITOR", Lamp, Some(Green)),
            ],
            CameraRouter,
            vec![
                step(&[("d0", 1), ("d1", 0), ("d2", 0), ("d3", 0), ("sel", 0)], 0, 900, "Channel 0 live. Monitor lit."),
                step(&[("d0", 0), ("d1", 1), ("d2", 0), ("d3", 0), ("sel", 1)], 0, 900, "Channel 1 selected. Feed active."),
                step(&[("d0", 0), ("d1", 0), ("d2", 1), ("d3", 0), ("sel", 2)], 0, 900, "Channel 2 selected. Feed active."),
                step(&[("d0", 0), ("d1", 0), ("d2", 0), ("d3", 1), ("sel", 3)], 0, 900, "Channel 3 selected. Feed active."),
            ],
            Some("1.07 decodes a 3-bit deck address into eight breaker lamps."),
        ),
        "1.07" => brief(
            "1.07",
            "DECK LIGHTS",
            "Light only the deck lamp numbered by DECK NUM when BREAKER is on, else keep all dark.",
            "The hull cross-section holds eight sealed decks. One master breaker gates power so the bridge can light a single compartment at a time.",
            vec![
                pl("addr", "DECK NUM", DipBank, None),
                pl("en", "BREAKER", Switch, None),
                pl("onehot", "DECK LAMPS", Display, None),
            ],
            DeckLights,
            vec![
                step(&[("en", 0), ("addr", 3)], 0, 900, "Master breaker off. All decks dark."),
                step(&[("en", 1), ("addr", 0)], 0, 900, "Breaker on. Deck 0 lit."),
                step(&[("en", 1), ("addr", 4)], 0, 900, "Address 4. Deck 4 lit."),
                step(&[("en", 1), ("addr", 7)], 0, 900, "Address 7. Top deck lit."),
            ],
            Some("1.08 adds three 1-bit rails on the mechanical bit abacus."),
        ),
        "1.08" => brief(
            "1.08",
            "BIT ABACUS",
            "Light SUM when an odd number of inputs are on, and trip CARRY at two or more.",
            "Each column of the flight-bench abacus totals two beads plus an incoming carry. The sum lamp holds the column bit while the carry lever flips into the next stage.",
            vec![
                pl("a", "BEAD A", Switch, None),
                pl("b", "BEAD B", Switch, None),
                pl("cin", "CARRY IN", Switch, None),
                pl("sum", "SUM", Lamp, Some(Amber)),
                pl("cout", "CARRY", Actuator, None),
            ],
            BitAbacus,
            vec![
                step(&[("a", 0), ("b", 0), ("cin", 0)], 0, 900, "Zero beads. Sum off, carry down."),
                step(&[("a", 1), ("b", 0), ("cin", 0)], 0, 900, "One bead. Sum lamp lit."),
                step(&[("a", 1), ("b", 1), ("cin", 0)], 0, 900, "Two beads. Carry lever trips."),
                step(&[("a", 1), ("b", 1), ("cin", 1)], 0, 900, "Three beads. Sum and carry high."),
            ],
            Some("1.09 chains eight adders to drive an 8-bit scoreboard."),
        ),
        "1.09" => brief(
            "1.09",
            "ARCADE SCOREBOARD",
            "Add SCORE A, SCORE B and BONUS BIT onto TOTAL, lighting OVERFLOW above 255.",
            "The crew lounge scoreboard adds two 8-bit point counters plus a carry-in bonus. Eight full adders ripple carries across the byte and trip OVERFLOW past 0xFF.",
            vec![
                pl("a", "SCORE A", DipBank, None),
                pl("b", "SCORE B", DipBank, None),
                pl("cin", "BONUS BIT", Switch, None),
                pl("sum", "TOTAL", Display, None),
                pl("cout", "OVERFLOW", Lamp, Some(Red)),
            ],
            ArcadeScoreboard,
            vec![
                step(&[("a", 0x10), ("b", 0x20), ("cin", 0)], 0, 900, "0x10 + 0x20 = 0x30. No overflow."),
                step(&[("a", 0x7F), ("b", 0x01), ("cin", 0)], 0, 900, "Carry ripples through 7 bits to 0x80."),
                step(&[("a", 0xFF), ("b", 0x01), ("cin", 0)], 0, 900, "0xFF + 0x01 wraps to 0x00. Overflow lit."),
                step(&[("a", 0xA5), ("b", 0x5A), ("cin", 1)], 0, 900, "0xA5 + 0x5A + 1 wraps. Overflow lit."),
            ],
            Some("1.10 adds subtraction and signed overflow detection."),
        ),
        "1.10" => brief(
            "1.10",
            "DEPTH GAUGE",
            "Compute TARGET +/- OFFSET on DEPTH using SUBTRACT; flag signed LIMIT and zero LEVEL.",
            "The ballast depth gauge tracks signed 8-bit readings between -128 and +127. Flipping SUBTRACT negates OFFSET in two's complement and flags LIMIT on signed wrap.",
            vec![
                pl("a", "TARGET", DipBank, None),
                pl("b", "OFFSET", DipBank, None),
                pl("sub", "SUBTRACT", Switch, None),
                pl("res", "DEPTH", Meter, None),
                pl("overflow", "LIMIT", Lamp, Some(Red)),
                pl("zero", "LEVEL", Lamp, Some(Green)),
            ],
            DepthGauge,
            vec![
                step(&[("a", 10), ("b", 5), ("sub", 0)], 0, 900, "10 + 5 = +15. Within limits."),
                step(&[("a", 10), ("b", 10), ("sub", 1)], 0, 900, "10 - 10 = 0. LEVEL lamp lit."),
                step(&[("a", 5), ("b", 10), ("sub", 1)], 0, 900, "5 - 10 = -5 (0xFB). Negative depth."),
                step(&[("a", 127), ("b", 1), ("sub", 0)], 0, 900, "+127 + 1 wraps signed. LIMIT trips."),
            ],
            Some("1.11 shifts 8-bit words in one pass across a marquee sign."),
        ),
        "1.11" => brief(
            "1.11",
            "MARQUEE SIGN",
            "Shift PATTERN by SHIFT bits on SIGN OUT; RIGHT reverses direction, SIGN FILL keeps bit 7.",
            "The hangar marquee shifts an 8-bit lamp pattern up to seven cells in a single pass. Three mux stages handle logical left, logical right and arithmetic right shifts.",
            vec![
                pl("data", "PATTERN", DipBank, None),
                pl("shamt", "SHIFT", DipBank, None),
                pl("dir_right", "RIGHT", Switch, None),
                pl("arith", "SIGN FILL", Switch, None),
                pl("y", "SIGN OUT", Display, None),
            ],
            MarqueeSign,
            vec![
                step(&[("data", 0x01), ("shamt", 3), ("dir_right", 0), ("arith", 0)], 0, 900, "0x01 shifted left 3 -> 0x08."),
                step(&[("data", 0x80), ("shamt", 1), ("dir_right", 1), ("arith", 0)], 0, 900, "Logical right 1 -> 0x40."),
                step(&[("data", 0x80), ("shamt", 4), ("dir_right", 1), ("arith", 1)], 0, 900, "Arithmetic right 4 keeps sign -> 0xF8."),
                step(&[("data", 0xF0), ("shamt", 7), ("dir_right", 1), ("arith", 0)], 0, 900, "Logical right 7 -> 0x01."),
            ],
            Some("1.12 merges your adder, shifter and logic gates into an 8-bit ALU."),
        ),
        "1.12" => brief(
            "1.12",
            "POCKET CALCULATOR",
            "Execute 8 ALU opcodes (ADD..SLT) on REG A and REG B, driving RESULT plus ZERO and CARRY.",
            "The flight-deck pocket calculator combines arithmetic, bitwise logic and shifts behind a 3-bit opcode switch. Every operation updates RESULT and the ZERO flag.",
            vec![
                pl("a", "REG A", DipBank, None),
                pl("b", "REG B", DipBank, None),
                pl("op", "OPCODE", DipBank, None),
                pl("y", "RESULT", Display, None),
                pl("zero", "ZERO", Lamp, Some(Green)),
                pl("carry", "CARRY", Lamp, Some(Amber)),
            ],
            PocketCalculator,
            vec![
                step(&[("op", 0), ("a", 0x12), ("b", 0x34)], 0, 900, "ADD: 0x12 + 0x34 = 0x46."),
                step(&[("op", 0), ("a", 0xFF), ("b", 0x01)], 0, 900, "ADD wrap: 0x00, ZERO and CARRY lit."),
                step(&[("op", 1), ("a", 0x55), ("b", 0x55)], 0, 900, "SUB equal: 0x00, ZERO lit."),
                step(&[("op", 4), ("a", 0x55), ("b", 0x55)], 0, 900, "XOR self: 0x00, ZERO lit."),
                step(&[("op", 7), ("a", 0x80), ("b", 0x7F)], 0, 900, "SLT signed: -128 < +127 -> 0x01."),
            ],
            None,
        ),
        "1.S1" => brief(
            "1.S1",
            "FAST ADDER BENCH",
            "Compute 4-bit SUM and CARRY OUT in flat lookahead stages without ripple delay.",
            "High-speed telemetry adders cannot wait for carries to crawl bit by bit. Precompute generate and propagate rails so all four carries settle in parallel.",
            vec![
                pl("a", "NIBBLE A", DipBank, None),
                pl("b", "NIBBLE B", DipBank, None),
                pl("cin", "CARRY IN", Switch, None),
                pl("sum", "SUM", Display, None),
                pl("cout", "CARRY OUT", Lamp, Some(Amber)),
            ],
            ArcadeScoreboard,
            vec![
                step(&[("a", 0x0), ("b", 0x0), ("cin", 0)], 0, 900, "0 + 0 = 0. Carry off."),
                step(&[("a", 0x7), ("b", 0x8), ("cin", 0)], 0, 900, "7 + 8 = 0xF. No carry."),
                step(&[("a", 0x7), ("b", 0x8), ("cin", 1)], 0, 900, "7 + 8 + 1 wraps to 0. Carry lit."),
                step(&[("a", 0xF), ("b", 0x1), ("cin", 0)], 0, 900, "0xF + 1 propagates across all 4 bits."),
            ],
            Some("1.S2 multiplies two 4-bit nibbles with partial-product rows."),
        ),
        "1.S2" => brief(
            "1.S2",
            "THRUST MULTIPLIER",
            "Multiply two unsigned 4-bit inputs into the 8-bit PRODUCT bus.",
            "The vernier thruster mixer scales a 4-bit burn duration by a 4-bit flow rate. Four AND rows form shifted partial products that sum into an 8-bit total.",
            vec![
                pl("a", "FACTOR A", DipBank, None),
                pl("b", "FACTOR B", DipBank, None),
                pl("prod", "PRODUCT", Display, None),
            ],
            Generic,
            vec![
                step(&[("a", 0), ("b", 0)], 0, 900, "0 x 0 = 0x00."),
                step(&[("a", 3), ("b", 5)], 0, 900, "3 x 5 = 15 (0x0F)."),
                step(&[("a", 12), ("b", 11)], 0, 900, "12 x 11 = 132 (0x84)."),
                step(&[("a", 15), ("b", 15)], 0, 900, "15 x 15 = 225 (0xE1)."),
            ],
            Some("1.S3 drives a 7-segment hex readout directly from a 4-bit nibble."),
        ),
        "1.S3" => brief(
            "1.S3",
            "HEX READOUT",
            "Drive active-high 7-segment lines {g..a} on SEGMENTS for hex digits 0 through F.",
            "Cockpit diagnostics print raw hex nibbles on seven-bar LED digits. Map all sixteen 4-bit codes onto segment bits a through g with minimal shared gates.",
            vec![
                pl("hex", "NIBBLE", DipBank, None),
                pl("seg", "SEGMENTS", Display, None),
            ],
            SevenSegBench,
            vec![
                step(&[("hex", 0x0)], 0, 900, "Hex 0 -> segments 0x3F."),
                step(&[("hex", 0x5)], 0, 900, "Hex 5 -> segments 0x6D."),
                step(&[("hex", 0xA)], 0, 900, "Hex A -> segments 0x77."),
                step(&[("hex", 0xF)], 0, 900, "Hex F -> segments 0x71."),
            ],
            None,
        ),
        "T1-SKIP" => brief(
            "T1-SKIP",
            "MINI ALU BENCH",
            "Compute ADD, SUB, AND or XOR on REG A and REG B by MODE, with ZERO and CARRY flags.",
            "This placement bench verifies combinational fluency in one pass. Build the 4-function 8-bit ALU to open Tier 2 and populate your reference library.",
            vec![
                pl("a", "REG A", DipBank, None),
                pl("b", "REG B", DipBank, None),
                pl("op", "MODE", DipBank, None),
                pl("y", "RESULT", Display, None),
                pl("zero", "ZERO", Lamp, Some(Green)),
                pl("carry", "CARRY", Lamp, Some(Amber)),
            ],
            PocketCalculator,
            vec![
                step(&[("op", 0), ("a", 0x20), ("b", 0x15)], 0, 900, "ADD: 0x20 + 0x15 = 0x35."),
                step(&[("op", 0), ("a", 0xFF), ("b", 0x01)], 0, 900, "ADD wrap: 0x00, ZERO and CARRY lit."),
                step(&[("op", 1), ("a", 0x10), ("b", 0x10)], 0, 900, "SUB equal: 0x00, ZERO lit."),
                step(&[("op", 3), ("a", 0xAA), ("b", 0xAA)], 0, 900, "XOR equal: 0x00, ZERO lit."),
            ],
            Some("Tier 2 opens in 2.01 with a bistable elevator call latch."),
        ),
        _ => return None,
    })
}

fn tier2_mission(id: &str) -> Option<MissionBrief> {
    use ContraptionKind::*;
    use LampColor::*;
    use PortRole::*;

    Some(match id {
        "2.01" => brief(
            "2.01",
            "ELEVATOR CALL",
            "Latch CALL LAMP on when CALL BTN presses, hold after release, and clear on ARRIVED.",
            "A cargo lift button only stays pressed for a moment, yet the call lamp must stay lit until the car reaches the deck. Cross-couple two NOR gates so the circuit holds one bit.",
            vec![
                pl("s", "CALL BTN", Button, None),
                pl("r", "ARRIVED", Button, None),
                pl("q", "CALL LAMP", Lamp, Some(Amber)),
                pl("q_n", "IDLE LAMP", Lamp, Some(Green)),
            ],
            ElevatorCall,
            vec![
                step(&[("s", 0), ("r", 1)], 0, 900, "Car arrives. CALL LAMP off."),
                step(&[("s", 0), ("r", 0)], 0, 900, "Buttons released. Stays idle."),
                step(&[("s", 1), ("r", 0)], 0, 900, "CALL BTN pressed. Lamp latches on."),
                step(&[("s", 0), ("r", 0)], 0, 900, "Button released. Lamp stays lit."),
                step(&[("s", 0), ("r", 1)], 0, 900, "Car arrives. Call cleared."),
            ],
            Some("2.02 adds a rising clock edge to freeze a single snapshot."),
        ),
        "2.02" => brief(
            "2.02",
            "PHOTO FINISH",
            "Sample TRACK SENSOR onto FROZEN BIT strictly on the rising edge of SHUTTER.",
            "A level-sensitive latch blurs whenever the track sensor flickers during a high clock. Cascade two opposite-phase latches so the shutter captures one clean bit per rising edge.",
            vec![
                pl("clk", "SHUTTER", Clock, None),
                pl("d", "TRACK SENSOR", Switch, None),
                pl("q", "FROZEN BIT", Lamp, Some(Green)),
            ],
            PhotoFinish,
            vec![
                step(&[("d", 1)], 1, 900, "Sensor high at shutter edge. Captured 1."),
                step(&[("d", 0)], 1, 900, "Sensor low at shutter edge. Captured 0."),
                step(&[("d", 1)], 1, 900, "Next rising edge latches 1 again."),
                step(&[("d", 1)], 1, 900, "Steady sensor holds 1 on next edge."),
            ],
            Some("2.03 widens this flip-flop into an 8-bit docking code latch."),
        ),
        "2.03" => brief(
            "2.03",
            "DOCKING CODE LATCH",
            "On each tick, store the dial code when STORE is held, clear on CLEAR, otherwise hold.",
            "The docking clamp reads its code from a register, so the pilot can spin the dials for the next approach without dropping the current lock.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "CLEAR", Button, None),
                pl("we", "STORE", Button, None),
                pl("d", "CODE DIALS", DipBank, None),
                pl("q", "CLAMP CODE", Display, None),
            ],
            DockingCodeLatch,
            vec![
                step(&[("rst", 0), ("we", 0), ("d", 0x5A)], 0, 900, "Dials set to 0x5A."),
                step(&[("rst", 0), ("we", 1), ("d", 0x5A)], 1, 900, "STORE + tick. Clamp holds 5A."),
                step(&[("rst", 0), ("we", 0), ("d", 0x3C)], 1, 900, "Dials spun to 0x3C. Clamp still 5A."),
                step(&[("rst", 0), ("we", 1), ("d", 0x3C)], 1, 900, "STORE + tick. Clamp now 3C."),
                step(&[("rst", 1), ("we", 0), ("d", 0x3C)], 1, 900, "CLEAR + tick. Clamp released."),
            ],
            Some("In 2.04 this register holds the count on the cargo conveyor."),
        ),
        "2.04" => brief(
            "2.04",
            "CONVEYOR COUNTER",
            "Count up on CRATE CNT each tick, load START NUM on PRESET, and light BATCH DONE at 0xFF.",
            "Every crate passing the bay sensor advances the counter by one. Operators can preset a batch number and watch the terminal beacon flash as the counter hits 0xFF.",
            vec![
                pl("clk", "BELT TICK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("load", "PRESET", Button, None),
                pl("d", "START NUM", DipBank, None),
                pl("count", "CRATE CNT", Display, None),
                pl("tick", "BATCH DONE", Lamp, Some(Amber)),
            ],
            ConveyorCounter,
            vec![
                step(&[("rst", 1), ("load", 0), ("d", 0)], 1, 900, "Reset clears CRATE CNT to 0x00."),
                step(&[("rst", 0), ("load", 0), ("d", 0)], 1, 900, "Next crate advances count to 0x01."),
                step(&[("rst", 0), ("load", 1), ("d", 0xFE)], 1, 900, "PRESET jumps counter to 0xFE."),
                step(&[("rst", 0), ("load", 0), ("d", 0)], 1, 900, "Count hits 0xFF. BATCH DONE lit."),
                step(&[("rst", 0), ("load", 0), ("d", 0)], 1, 900, "Counter wraps to 0x00. Beacon off."),
            ],
            Some("2.05 serializes bytes onto a single wire for a ticker tape."),
        ),
        "2.05" => brief(
            "2.05",
            "TICKER TAPE",
            "Load PARALLEL IN on LOAD, right-shift SERIAL IN on SHIFT, and echo bit 0 on SERIAL OUT.",
            "Telemetry printers run over a single serial wire while the flight bus moves whole bytes. Load an 8-bit character in parallel and clock it out one bit at a time.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "CLEAR", Button, None),
                pl("load", "LOAD BYTE", Button, None),
                pl("shift", "SHIFT", Button, None),
                pl("sin", "SERIAL IN", Switch, None),
                pl("pin", "PARALLEL IN", DipBank, None),
                pl("pout", "BYTE OUT", Display, None),
                pl("sout", "SERIAL OUT", Lamp, Some(Green)),
            ],
            TickerTape,
            vec![
                step(&[("rst", 1), ("load", 0), ("shift", 0), ("sin", 0), ("pin", 0)], 1, 900, "Cleared to 0x00. Serial out low."),
                step(&[("rst", 0), ("load", 1), ("shift", 0), ("sin", 0), ("pin", 0xA5)], 1, 900, "Loaded 0xA5. Bit 0 drives SERIAL OUT high."),
                step(&[("rst", 0), ("load", 0), ("shift", 1), ("sin", 1), ("pin", 0)], 1, 900, "Shift right with 1 -> 0xD2, bit 0 low."),
                step(&[("rst", 0), ("load", 0), ("shift", 1), ("sin", 0), ("pin", 0)], 1, 900, "Shift right with 0 -> 0x69, bit 0 high."),
            ],
            Some("2.06 stacks eight registers into a dual-read locker bank."),
        ),
        "2.06" => brief(
            "2.06",
            "CARGO LOCKERS",
            "Write CARGO BYTE to WRITE BAY (bay 0 stays 0x00) and read two bays on PORT A and B.",
            "The avionics bay keeps eight numbered byte lockers wired to two independent read cranes. Locker 0 is bolted to zero so constant-zero reads never waste a slot.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "CLEAR", Button, None),
                pl("we", "WRITE", Button, None),
                pl("waddr", "WRITE BAY", DipBank, None),
                pl("wdata", "CARGO BYTE", DipBank, None),
                pl("raddr1", "READ BAY A", DipBank, None),
                pl("raddr2", "READ BAY B", DipBank, None),
                pl("rdata1", "PORT A", Display, None),
                pl("rdata2", "PORT B", Display, None),
            ],
            CargoLockers,
            vec![
                step(&[("rst", 1), ("we", 0), ("waddr", 0), ("wdata", 0), ("raddr1", 0), ("raddr2", 1)], 1, 900, "All lockers cleared to 0x00."),
                step(&[("rst", 0), ("we", 1), ("waddr", 0), ("wdata", 0xFF), ("raddr1", 0), ("raddr2", 0)], 1, 900, "Write to bay 0 ignored. Stays 0x00."),
                step(&[("rst", 0), ("we", 1), ("waddr", 3), ("wdata", 0x42), ("raddr1", 3), ("raddr2", 0)], 1, 900, "Bay 3 stores 0x42. Port A reads 0x42."),
                step(&[("rst", 0), ("we", 1), ("waddr", 5), ("wdata", 0x99), ("raddr1", 3), ("raddr2", 5)], 1, 900, "Bay 5 stores 0x99. Both ports read live."),
            ],
            Some("2.07 cuts a slow adder chain in half with a pipeline stage."),
        ),
        "2.07" => brief(
            "2.07",
            "THRUST PIPELINE",
            "Compute (STAGE A + STAGE B) + STAGE C across two clocked stages within the delay budget.",
            "Chaining two 8-bit adders in one clock cycle violates the bench timing budget. Insert a midpoint register for A+B and align C by one cycle to double the clock rate.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("a", "STAGE A", DipBank, None),
                pl("b", "STAGE B", DipBank, None),
                pl("c", "STAGE C", DipBank, None),
                pl("y", "SUM OUT", Display, None),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("a", 0), ("b", 0), ("c", 0)], 1, 900, "Pipeline flushed to 0."),
                step(&[("rst", 0), ("a", 10), ("b", 20), ("c", 30)], 1, 900, "Stage 1 latches 10+20 and aligns 30."),
                step(&[("rst", 0), ("a", 1), ("b", 2), ("c", 3)], 1, 900, "First sum 60 exits while 1+2+3 enters."),
                step(&[("rst", 0), ("a", 0), ("b", 0), ("c", 0)], 1, 900, "Second sum 6 exits on next tick."),
            ],
            Some("2.08 tracks overlapping bit patterns to unlock a vault door."),
        ),
        "2.08" => brief(
            "2.08",
            "VAULT DOOR",
            "Retract BOLTS OPEN whenever the serial BIT STREAM ends in the overlapping sequence 1011.",
            "The vault tumbler reads one serial key bit per clock tick. A valid 1011 sequence retracts the bolts, and its trailing 1 can start the next overlapping open.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("din", "BIT STREAM", Switch, None),
                pl("match_out", "BOLTS OPEN", Actuator, None),
            ],
            VaultDoor,
            vec![
                step(&[("rst", 1), ("din", 0)], 1, 900, "Vault reset. Bolts locked."),
                step(&[("rst", 0), ("din", 1)], 1, 900, "Bit 1 seen (1)."),
                step(&[("rst", 0), ("din", 0)], 1, 900, "Bit 0 seen (10)."),
                step(&[("rst", 0), ("din", 1)], 1, 900, "Bit 1 seen (101)."),
                step(&[("rst", 0), ("din", 1)], 1, 900, "1011 matched. Vault bolts open."),
                step(&[("rst", 0), ("din", 0)], 1, 900, "Overlap bit 0 (10). Bolts close."),
                step(&[("rst", 0), ("din", 1)], 1, 900, "Overlap bit 1 (101)."),
                step(&[("rst", 0), ("din", 1)], 1, 900, "Second 1011 matched. Bolts open."),
            ],
            Some("2.09 safely synchronizes an external switch into the system clock."),
        ),
        "2.09" => brief(
            "2.09",
            "SENSOR SYNC",
            "Pass RAW SENSOR through two flip-flops to SYNCED and emit a 1-tick EDGE PULSE on rise.",
            "External hull switches change without obeying the flight-bench clock. Two series flip-flops settle metastability before a third stage extracts a single rising-edge pulse.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("async_in", "RAW SENSOR", Switch, None),
                pl("sync_out", "SYNCED", Lamp, Some(Green)),
                pl("rise_pulse", "EDGE PULSE", Lamp, Some(Amber)),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("async_in", 0)], 1, 900, "Synchronizer cleared."),
                step(&[("rst", 0), ("async_in", 1)], 1, 900, "RAW SENSOR high. Stage 1 captures."),
                step(&[("rst", 0), ("async_in", 1)], 1, 900, "SYNCED high. EDGE PULSE fires."),
                step(&[("rst", 0), ("async_in", 1)], 1, 900, "Still high. EDGE PULSE drops."),
                step(&[("rst", 0), ("async_in", 0)], 1, 900, "Sensor drops. Stage 1 clears."),
                step(&[("rst", 0), ("async_in", 0)], 1, 900, "SYNCED returns low."),
            ],
            Some("2.10 combines pointers and storage into an 8-slot baggage belt."),
        ),
        "2.10" => brief(
            "2.10",
            "BAGGAGE BELT",
            "Queue up to 8 bytes first-in first-out on FRONT BYTE, flagging FULL and EMPTY states.",
            "The transfer chute buffers up to eight telemetry bytes between a bursty radio and a steady parser. Circular write and read pointers keep order intact without losing data.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("push", "LOAD IN", Button, None),
                pl("pop", "UNLOAD", Button, None),
                pl("din", "BYTE IN", DipBank, None),
                pl("dout", "FRONT BYTE", Display, None),
                pl("full", "FULL", Lamp, Some(Red)),
                pl("empty", "EMPTY", Lamp, Some(Amber)),
            ],
            BaggageBelt,
            vec![
                step(&[("rst", 1), ("push", 0), ("pop", 0), ("din", 0)], 1, 900, "Belt cleared. EMPTY lamp lit."),
                step(&[("rst", 0), ("push", 1), ("pop", 0), ("din", 0x11)], 1, 900, "Pushed 0x11. Front shows 0x11."),
                step(&[("rst", 0), ("push", 1), ("pop", 0), ("din", 0x22)], 1, 900, "Pushed 0x22. Front stays 0x11."),
                step(&[("rst", 0), ("push", 0), ("pop", 1), ("din", 0)], 1, 900, "Popped 0x11. Front advances to 0x22."),
                step(&[("rst", 0), ("push", 0), ("pop", 1), ("din", 0)], 1, 900, "Popped 0x22. Belt EMPTY again."),
            ],
            None,
        ),
        "2.S1" => brief(
            "2.S1",
            "NOISE GENERATOR",
            "Seed RANDOM BYTE to 0x01 on RESEED and shift with XOR taps [7,5,4,3] every tick.",
            "Bench stress tests need repeatable pseudo-random byte streams without heavy math. Feedback taps across four shift bits visit all 255 non-zero states before repeating.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESEED", Button, None),
                pl("rnd", "RANDOM BYTE", Display, None),
            ],
            Generic,
            vec![
                step(&[("rst", 1)], 1, 900, "Seeded to 0x01."),
                step(&[("rst", 0)], 1, 900, "Tick 1 shifts to 0x02."),
                step(&[("rst", 0)], 1, 900, "Tick 2 shifts to 0x04."),
                step(&[("rst", 0)], 1, 900, "Tick 3 shifts to 0x08."),
                step(&[("rst", 0)], 1, 900, "Tick 4 taps feed back -> 0x11."),
            ],
            Some("2.S2 drives a hardware PWM signal from a counter and comparator."),
        ),
        "2.S2" => brief(
            "2.S2",
            "THRUSTER PWM",
            "Hold PULSE OUT high while a 4-bit free-running counter is below DUTY LEVEL.",
            "Cabin fans and attitude valves take variable drive from digital pins via pulse-width modulation. Compare a 4-bit counter against DUTY LEVEL to set the on-time fraction.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("duty", "DUTY LEVEL", DipBank, None),
                pl("pwm", "PULSE OUT", Lamp, Some(Amber)),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("duty", 3)], 1, 900, "Reset at count 0 (< 3). Pulse high."),
                step(&[("rst", 0), ("duty", 3)], 1, 900, "Count 1 (< 3). Pulse stays high."),
                step(&[("rst", 0), ("duty", 3)], 1, 900, "Count 2 (< 3). Last high cycle."),
                step(&[("rst", 0), ("duty", 3)], 1, 900, "Count 3 (>= 3). Pulse drops low."),
                step(&[("rst", 0), ("duty", 3)], 1, 900, "Count 4 (>= 3). Pulse stays low."),
            ],
            Some("2.S3 schedules four bus masters fairly with a rotating arbiter."),
        ),
        "2.S3" => brief(
            "2.S3",
            "BUS ARBITER",
            "Issue one-hot GRANT to active REQUESTS while rotating priority after every tick.",
            "Four telemetry subsystems share a single downlink bus. Rotating the priority pointer after each grant ensures no channel starves under full load.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("req", "REQUESTS", DipBank, None),
                pl("gnt", "GRANT", Display, None),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("req", 0xF)], 1, 900, "Reset grants channel 0 (0001)."),
                step(&[("rst", 0), ("req", 0xF)], 1, 900, "Priority rotates to channel 1 (0010)."),
                step(&[("rst", 0), ("req", 0xF)], 1, 900, "Priority rotates to channel 2 (0100)."),
                step(&[("rst", 0), ("req", 0xF)], 1, 900, "Priority rotates to channel 3 (1000)."),
            ],
            None,
        ),
        "T2-SKIP" => brief(
            "T2-SKIP",
            "EDGE COUNTER",
            "Synchronize PULSE PIN with 2 FFs and increment COUNT once per rising edge.",
            "This placement rig checks flip-flops, synchronization and counters in one module. Count clean rising edges on an asynchronous switch to open Tier 3.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("async_btn", "PULSE PIN", Button, None),
                pl("press_count", "COUNT", Display, None),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("async_btn", 0)], 1, 900, "Reset clears COUNT to 0."),
                step(&[("rst", 0), ("async_btn", 1)], 1, 900, "Edge enters stage 1. Count still 0."),
                step(&[("rst", 0), ("async_btn", 1)], 1, 900, "Stage 2 syncs high. Pulse armed."),
                step(&[("rst", 0), ("async_btn", 1)], 1, 900, "Rising edge counted -> 1."),
                step(&[("rst", 0), ("async_btn", 1)], 1, 900, "Held button does not double-count."),
            ],
            Some("Tier 3 opens in 3.01 with structural Verilog on the bit abacus."),
        ),
        _ => return None,
    })
}

fn tier3_mission(id: &str) -> Option<MissionBrief> {
    use ContraptionKind::*;
    use LampColor::*;
    use PortRole::*;

    Some(match id {
        "3.01" => brief(
            "3.01",
            "BIT ABACUS",
            "Write it in Verilog: SUM lights for an odd count of 1s, CARRY trips at two or more.",
            "The flight bench synthesizes your Verilog directly onto the solder-mask board. Describe one full-adder column in text and watch the carry lever respond.",
            vec![
                pl("a", "BEAD A", Switch, None),
                pl("b", "BEAD B", Switch, None),
                pl("cin", "CARRY IN", Switch, None),
                pl("sum", "SUM", Lamp, Some(Amber)),
                pl("cout", "CARRY", Actuator, None),
            ],
            BitAbacus,
            vec![
                step(&[("a", 0), ("b", 0), ("cin", 0)], 0, 900, "No beads active. Sum off, carry down."),
                step(&[("a", 1), ("b", 0), ("cin", 0)], 0, 900, "One bead active. SUM lamp lit."),
                step(&[("a", 1), ("b", 1), ("cin", 0)], 0, 900, "Two beads active. Carry lever trips."),
                step(&[("a", 1), ("b", 1), ("cin", 1)], 0, 900, "All three active. Sum and carry high."),
            ],
            Some("3.02 widens this to 8-bit buses."),
        ),
        "3.02" => brief(
            "3.02",
            "BUS SWITCHBOARD",
            "Route a+b, nibble-swapped a, a^b or max(a,b) onto BUS OUT according to MODE.",
            "Avionics dataflows reshape whole bytes in a single assign statement. Slice, swap and compare 8-bit telemetry words without wiring individual gates.",
            vec![
                pl("a", "BUS A", DipBank, None),
                pl("b", "BUS B", DipBank, None),
                pl("sel", "MODE", DipBank, None),
                pl("y", "BUS OUT", Display, None),
            ],
            Generic,
            vec![
                step(&[("a", 0x12), ("b", 0x34), ("sel", 0)], 0, 900, "Mode 0 adds: 0x12 + 0x34 = 0x46."),
                step(&[("a", 0xA5), ("b", 0x00), ("sel", 1)], 0, 900, "Mode 1 swaps nibbles: 0xA5 -> 0x5A."),
                step(&[("a", 0xF0), ("b", 0xAA), ("sel", 2)], 0, 900, "Mode 2 XORs: 0xF0 ^ 0xAA = 0x5A."),
                step(&[("a", 0x30), ("b", 0x70), ("sel", 3)], 0, 900, "Mode 3 picks max: 0x70."),
            ],
            Some("3.03 eliminates inferred latches from a 2-to-4 avionics decoder."),
        ),
        "3.03" => brief(
            "3.03",
            "LATCH GUARD",
            "Decode CHANNEL to 4-bit ONE-HOT when ENABLE is high, zero otherwise, with zero latches.",
            "An incomplete always block leaves outputs holding old charge when disabled. Assign defaults across every branch so the flight decoder synthesizes as pure combinational logic.",
            vec![
                pl("code", "CHANNEL", DipBank, None),
                pl("en", "ENABLE", Switch, None),
                pl("out_bus", "ONE-HOT", Display, None),
            ],
            Generic,
            vec![
                step(&[("en", 0), ("code", 2)], 0, 900, "Disabled. All four outputs dark."),
                step(&[("en", 1), ("code", 0)], 0, 900, "Channel 0 -> 0001."),
                step(&[("en", 1), ("code", 1)], 0, 900, "Channel 1 -> 0010."),
                step(&[("en", 1), ("code", 2)], 0, 900, "Channel 2 -> 0100."),
                step(&[("en", 1), ("code", 3)], 0, 900, "Channel 3 -> 1000."),
            ],
            Some("3.04 moves the 8-bit serial ticker into non-blocking Verilog."),
        ),
        "3.04" => brief(
            "3.04",
            "TELEMETRY SHIFTER",
            "Load FRAME IN or right-shift SERIAL IN with <= on CLOCK; drive bit 0 on SERIAL OUT.",
            "Downlink framing uses non-blocking flip-flop assignments so every stage samples pre-edge state together. Rewrite the 8-bit shift register in clean sequential RTL.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "CLEAR", Button, None),
                pl("load", "LOAD", Button, None),
                pl("shift", "SHIFT", Button, None),
                pl("sin", "SERIAL IN", Switch, None),
                pl("pin", "FRAME IN", DipBank, None),
                pl("pout", "SHIFT REG", Display, None),
                pl("sout", "SERIAL OUT", Lamp, Some(Green)),
            ],
            TickerTape,
            vec![
                step(&[("rst", 1), ("load", 0), ("shift", 0), ("sin", 0), ("pin", 0)], 1, 900, "Reset clears SHIFT REG to 0x00."),
                step(&[("rst", 0), ("load", 1), ("shift", 0), ("sin", 0), ("pin", 0x96)], 1, 900, "Loaded 0x96. Bit 0 is low."),
                step(&[("rst", 0), ("load", 0), ("shift", 1), ("sin", 1), ("pin", 0)], 1, 900, "Shifted right with 1 -> 0xCB, bit 0 high."),
            ],
            Some("3.05 builds a parameterized modulo counter for baud clocks."),
        ),
        "3.05" => brief(
            "3.05",
            "BAUD DIVIDER",
            "Count up while RUN is high, wrap to 0 after MODULUS, and pulse WRAP PULSE on the match.",
            "Flight transceivers divide one master oscillator into many baud rates using parameterized counters. Pulse WRAP PULSE on the exact terminal count so downstream logic stays locked.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("en", "RUN", Switch, None),
                pl("max_val", "MODULUS", DipBank, None),
                pl("count", "COUNTER", Display, None),
                pl("wrap", "WRAP PULSE", Lamp, Some(Amber)),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("en", 1), ("max_val", 2)], 1, 900, "Reset sets COUNTER to 0."),
                step(&[("rst", 0), ("en", 1), ("max_val", 2)], 1, 900, "Tick 1 advances COUNTER to 1."),
                step(&[("rst", 0), ("en", 1), ("max_val", 2)], 1, 900, "COUNTER hits 2. WRAP PULSE lights."),
                step(&[("rst", 0), ("en", 1), ("max_val", 2)], 1, 900, "COUNTER wraps to 0. Pulse off."),
            ],
            Some("3.06 splits a launch controller FSM into state and next-state blocks."),
        ),
        "3.06" => brief(
            "3.06",
            "IGNITION SEQUENCER",
            "Light FIRING after IGNITE until BURN END, then pulse COMPLETE for one tick before idle.",
            "The thruster controller tracks IDLE, RUN and DONE in a two-block Verilog FSM. Separate state storage from combinational next-state decoding so faults recover to IDLE.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "ABORT", Button, None),
                pl("start", "IGNITE", Button, None),
                pl("done_in", "BURN END", Button, None),
                pl("busy", "FIRING", Lamp, Some(Amber)),
                pl("complete", "COMPLETE", Lamp, Some(Green)),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("start", 0), ("done_in", 0)], 1, 900, "Abort holds sequencer IDLE."),
                step(&[("rst", 0), ("start", 1), ("done_in", 0)], 1, 900, "IGNITE asserted. Entering RUN next."),
                step(&[("rst", 0), ("start", 0), ("done_in", 1)], 1, 900, "FIRING active. BURN END received."),
                step(&[("rst", 0), ("start", 0), ("done_in", 0)], 1, 900, "COMPLETE pulses for one cycle."),
                step(&[("rst", 0), ("start", 0), ("done_in", 0)], 1, 900, "Sequencer returns to IDLE."),
            ],
            Some("3.07 adds valid/ready backpressure to a flight telemetry pipe."),
        ),
        "3.07" => brief(
            "3.07",
            "TELEMETRY PIPE",
            "Register IN BYTE under valid/ready handshaking without dropping or duplicating on stalls.",
            "A sensor stream feeds a radio modulator that occasionally stalls. Hold OUT VALID and OUT BYTE steady whenever OUT READY drops, and deassert IN READY to apply backpressure.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("in_valid", "IN VALID", Switch, None),
                pl("in_data", "IN BYTE", DipBank, None),
                pl("in_ready", "IN READY", Lamp, Some(Green)),
                pl("out_valid", "OUT VALID", Lamp, Some(Amber)),
                pl("out_data", "OUT BYTE", Display, None),
                pl("out_ready", "OUT READY", Switch, None),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("in_valid", 0), ("in_data", 0), ("out_ready", 1)], 1, 900, "Reset empty. IN READY high."),
                step(&[("rst", 0), ("in_valid", 1), ("in_data", 0xAB), ("out_ready", 0)], 1, 900, "Latched 0xAB. Downstream stalled."),
                step(&[("rst", 0), ("in_valid", 1), ("in_data", 0xCD), ("out_ready", 0)], 1, 900, "Backpressure holds 0xAB intact."),
                step(&[("rst", 0), ("in_valid", 1), ("in_data", 0xCD), ("out_ready", 1)], 1, 900, "Drained 0xAB and accepted 0xCD."),
            ],
            Some("3.08 hardens a comparator unit against five injected silicon faults."),
        ),
        "3.08" => brief(
            "3.08",
            "FAULT BENCH",
            "Compute DELTA = a - b, MATCH on a == b, and BELOW on unsigned a < b with zero faults.",
            "Flight-grade comparators undergo fault injection before tapeout. Compute exact unsigned difference, equality and less-than flags across every boundary value.",
            vec![
                pl("a", "CHANNEL A", DipBank, None),
                pl("b", "CHANNEL B", DipBank, None),
                pl("diff", "DELTA", Display, None),
                pl("eq", "MATCH", Lamp, Some(Green)),
                pl("lt", "BELOW", Lamp, Some(Amber)),
            ],
            Generic,
            vec![
                step(&[("a", 0x00), ("b", 0x00)], 0, 900, "0 == 0. MATCH lit, delta 0x00."),
                step(&[("a", 0xFF), ("b", 0xFF)], 0, 900, "0xFF == 0xFF. MATCH lit."),
                step(&[("a", 0x7F), ("b", 0x80)], 0, 900, "0x7F < 0x80. BELOW lit, delta 0xFF."),
                step(&[("a", 0x80), ("b", 0x7F)], 0, 900, "0x80 > 0x7F. Delta 0x01."),
                step(&[("a", 0x00), ("b", 0x01)], 0, 900, "0x00 < 0x01. Underflow 0xFF, BELOW lit."),
            ],
            Some("3.09 cuts silicon area by hoisting a mux ahead of a shared adder."),
        ),
        "3.09" => brief(
            "3.09",
            "AREA TRIMMER",
            "Compute BASE + (USE B ? TRIM B : TRIM C) using a single shared 8-bit adder.",
            "Every standard cell counts on a flight ASIC die. Factor the mux ahead of the addition so synthesis builds one 8-bit adder instead of two.",
            vec![
                pl("a", "BASE", DipBank, None),
                pl("b", "TRIM B", DipBank, None),
                pl("c", "TRIM C", DipBank, None),
                pl("sel", "USE B", Switch, None),
                pl("y", "SUM OUT", Display, None),
            ],
            Generic,
            vec![
                step(&[("a", 10), ("b", 25), ("c", 99), ("sel", 1)], 0, 900, "USE B high: 10 + 25 = 35."),
                step(&[("a", 10), ("b", 25), ("c", 99), ("sel", 0)], 0, 900, "USE B low: 10 + 99 = 109."),
                step(&[("a", 250), ("b", 10), ("c", 20), ("sel", 1)], 0, 900, "Wrap check: 250 + 10 -> 4."),
            ],
            Some("3.10 scales up to a 16-bit register file and ALU datapath."),
        ),
        "3.10" => brief(
            "3.10",
            "AVIONICS DATAPATH",
            "Pair an 8x16 regfile (R0=0) with a 16-bit ALU, writing ALU OUT to DEST REG when WRITE EN.",
            "This 16-bit datapath is the execution core of the BL-16 flight computer. Read two registers or an immediate, run the ALU, and commit the result on the clock edge.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("we", "WRITE EN", Switch, None),
                pl("rd", "DEST REG", DipBank, None),
                pl("rs1", "SRC 1", DipBank, None),
                pl("rs2", "SRC 2", DipBank, None),
                pl("alu_op", "ALU OP", DipBank, None),
                pl("imm", "IMMEDIATE", DipBank, None),
                pl("use_imm", "USE IMM", Switch, None),
                pl("alu_y", "ALU OUT", Display, None),
                pl("zero", "ZERO", Lamp, Some(Green)),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("we", 0), ("rd", 0), ("rs1", 0), ("rs2", 0), ("alu_op", 0), ("imm", 0), ("use_imm", 0)], 1, 900, "Reset clears registers. ZERO lit."),
                step(&[("rst", 0), ("we", 1), ("rd", 1), ("rs1", 0), ("rs2", 0), ("alu_op", 0), ("imm", 10), ("use_imm", 1)], 1, 900, "Load R1 = 10 via R0 + imm."),
                step(&[("rst", 0), ("we", 1), ("rd", 2), ("rs1", 0), ("rs2", 0), ("alu_op", 0), ("imm", 25), ("use_imm", 1)], 1, 900, "Load R2 = 25 via R0 + imm."),
                step(&[("rst", 0), ("we", 1), ("rd", 3), ("rs1", 1), ("rs2", 2), ("alu_op", 0), ("imm", 0), ("use_imm", 0)], 1, 900, "Add R3 = R1 + R2 -> 35."),
            ],
            None,
        ),
        "3.S1" => brief(
            "3.S1",
            "GRAY CODEC",
            "Encode 4-bit BIN PTR into 1-bit-step GRAY CODE and decode it back onto DECODED.",
            "Asynchronous FIFO pointers cross clock domains safely only when adjacent counts flip one bit at a time. Convert binary to Gray code and verify the round-trip decode.",
            vec![
                pl("bin_in", "BIN PTR", DipBank, None),
                pl("gray_out", "GRAY CODE", Display, None),
                pl("bin_back", "DECODED", Display, None),
            ],
            Generic,
            vec![
                step(&[("bin_in", 0)], 0, 900, "0000 -> Gray 0000 -> 0000."),
                step(&[("bin_in", 7)], 0, 900, "0111 -> Gray 0100 -> 0111."),
                step(&[("bin_in", 8)], 0, 900, "1000 -> Gray 1100 (1 bit flipped)."),
                step(&[("bin_in", 15)], 0, 900, "1111 -> Gray 1000 -> 1111."),
            ],
            Some("3.S2 computes bit-serial CRC-8 checksums for wire frames."),
        ),
        "3.S2" => brief(
            "3.S2",
            "CRC CHECKER",
            "Shift WIRE BIT into a bit-serial CRC-8 register with polynomial 0x07 whenever SHIFT EN.",
            "Telemetry frames pick up radiation bit flips over long harnesses. Divide incoming bits modulo polynomial 0x07 in hardware to catch corrupted packets on arrival.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("en", "SHIFT EN", Switch, None),
                pl("bit_in", "WIRE BIT", Switch, None),
                pl("crc", "CRC-8", Display, None),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("en", 0), ("bit_in", 0)], 1, 900, "Reset clears CRC-8 to 0x00."),
                step(&[("rst", 0), ("en", 1), ("bit_in", 1)], 1, 900, "Bit 1 shifts poly 0x07 into CRC."),
                step(&[("rst", 0), ("en", 1), ("bit_in", 0)], 1, 900, "Bit 0 updates CRC to 0x0E."),
                step(&[("rst", 0), ("en", 1), ("bit_in", 1)], 1, 900, "Bit 1 updates CRC to 0x1B."),
                step(&[("rst", 0), ("en", 1), ("bit_in", 1)], 1, 900, "Bit 1 updates CRC to 0x31."),
            ],
            None,
        ),
        "T3-SKIP" => brief(
            "T3-SKIP",
            "PARITY REGISTER",
            "Latch BYTE IN onto STORED on WRITE EN, clear on RESET, and drive ODD PARITY = ^STORED.",
            "This Verilog placement check verifies clean sequential RTL and reduction parity under fault injection. Pass it to open Tier 4 CPU architecture.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("we", "WRITE EN", Switch, None),
                pl("din", "BYTE IN", DipBank, None),
                pl("dout", "STORED", Display, None),
                pl("parity", "ODD PARITY", Lamp, Some(Amber)),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("we", 0), ("din", 0)], 1, 900, "Reset clears STORED to 0x00."),
                step(&[("rst", 0), ("we", 1), ("din", 0x07)], 1, 900, "Stored 0x07 (3 ones). PARITY lit."),
                step(&[("rst", 0), ("we", 1), ("din", 0x0F)], 1, 900, "Stored 0x0F (4 ones). PARITY off."),
                step(&[("rst", 0), ("we", 0), ("din", 0x01)], 1, 900, "WRITE EN low. Holds 0x0F."),
            ],
            Some("Tier 4 opens in 4.01 with the BL-16 program counter."),
        ),
        _ => return None,
    })
}

fn tier4_mission(id: &str) -> Option<MissionBrief> {
    use ContraptionKind::*;
    use LampColor::*;
    use PortRole::*;

    Some(match id {
        "4.01" => brief(
            "4.01",
            "FETCH UNIT",
            "Advance PC by 1 each tick, hold on STALL, jump to TARGET PC on BRANCH, and output PC+1.",
            "The BL-16 flight computer fetches one 16-bit instruction every cycle from the address in PC. Stalls freeze the counter while taken branches override it with TARGET PC.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("stall", "STALL", Switch, None),
                pl("take_branch", "BRANCH", Switch, None),
                pl("target_pc", "TARGET PC", DipBank, None),
                pl("pc", "PC", Display, None),
                pl("pc_plus1", "NEXT PC", Display, None),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("stall", 0), ("take_branch", 0), ("target_pc", 0)], 1, 900, "Reset sets PC=0x0000, NEXT=0x0001."),
                step(&[("rst", 0), ("stall", 0), ("take_branch", 0), ("target_pc", 0)], 1, 900, "Normal fetch advances PC to 0x0001."),
                step(&[("rst", 0), ("stall", 1), ("take_branch", 1), ("target_pc", 0x40)], 1, 900, "STALL holds PC at 0x0001."),
                step(&[("rst", 0), ("stall", 0), ("take_branch", 1), ("target_pc", 0x40)], 1, 900, "BRANCH jumps PC to 0x0040."),
            ],
            Some("4.02 decodes 16-bit BL-16 instruction words into control lines."),
        ),
        "4.02" => brief(
            "4.02",
            "OPCODE DECODER",
            "Decode INSTR WORD [15:12] into six control lamps and sign-extend bits [5:0] onto SIGN IMM.",
            "Every BL-16 machine word carries a 4-bit opcode in its top nibble and a 6-bit signed immediate at the bottom. Decode all six control lines with zero inferred latches.",
            vec![
                pl("instr", "INSTR WORD", DipBank, None),
                pl("reg_wr", "REG WRITE", Lamp, Some(Green)),
                pl("alu_src_imm", "IMM SRC", Lamp, Some(Amber)),
                pl("mem_rd", "MEM READ", Lamp, Some(Ice)),
                pl("mem_wr", "MEM WRITE", Lamp, Some(Red)),
                pl("is_branch", "BRANCH", Lamp, Some(Amber)),
                pl("is_halt", "HALT", Lamp, Some(Red)),
                pl("imm_ext", "SIGN IMM", Display, None),
            ],
            Generic,
            vec![
                step(&[("instr", 0x0248)], 0, 900, "Opcode 0x0 (ALU): REG WRITE lit."),
                step(&[("instr", 0x123F)], 0, 900, "ADDI -1: IMM SRC lit, SIGN IMM 0xFFFF."),
                step(&[("instr", 0x3244)], 0, 900, "LOAD +4: REG WRITE and MEM READ lit."),
                step(&[("instr", 0x4242)], 0, 900, "STORE +2: IMM SRC and MEM WRITE lit."),
                step(&[("instr", 0xA000)], 0, 900, "HALT word: HALT lamp lit."),
            ],
            Some("4.03 wires this decoder into the 16-bit execution datapath."),
        ),
        "4.03" => brief(
            "4.03",
            "EXECUTION CORE",
            "Decode and execute BL-16 ALU, ADDI and HALT words, driving WRITEBACK and HALTED.",
            "Connect the control decoder directly to the 16-bit register file and ALU. Feed raw machine instructions on INSTR WORD and verify each arithmetic writeback.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("instr", "INSTR WORD", DipBank, None),
                pl("wb_data", "WRITEBACK", Display, None),
                pl("halted", "HALTED", Lamp, Some(Red)),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("instr", 0)], 1, 900, "Reset clears core. HALTED off."),
                step(&[("rst", 0), ("instr", 0x1207)], 1, 900, "ADDI R1, R0, 7 -> WRITEBACK 0x0007."),
                step(&[("rst", 0), ("instr", 0x1445)], 1, 900, "ADDI R2, R1, 5 -> WRITEBACK 0x000C."),
                step(&[("rst", 0), ("instr", 0x0650)], 1, 900, "ADD R3, R1, R2 -> WRITEBACK 0x0013."),
                step(&[("rst", 0), ("instr", 0xA000)], 1, 900, "HALT decoded. HALTED lamp lit."),
            ],
            Some("4.04 adds SRAM and memory-mapped GPIO at address 0xFF00."),
        ),
        "4.04" => brief(
            "4.04",
            "MMIO BUS",
            "Route address 0xFF00 to GPIO IN/OUT and lower addresses to SRAM on READ DATA.",
            "The flight computer talks to hull panels by reserving address 0xFF00 for GPIO registers. All lower addresses read and write the 64-word data SRAM.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("addr", "ADDRESS", DipBank, None),
                pl("mem_wr", "MEM WRITE", Switch, None),
                pl("wdata", "WRITE DATA", DipBank, None),
                pl("gpio_in", "GPIO IN", DipBank, None),
                pl("rdata", "READ DATA", Display, None),
                pl("gpio_out", "GPIO OUT", Display, None),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("mem_wr", 0), ("addr", 0), ("wdata", 0), ("gpio_in", 0xBEEF)], 1, 900, "Reset clears GPIO OUT to 0x0000."),
                step(&[("rst", 0), ("mem_wr", 1), ("addr", 4), ("wdata", 0x1234), ("gpio_in", 0xBEEF)], 1, 900, "SRAM[4] stores 0x1234."),
                step(&[("rst", 0), ("mem_wr", 1), ("addr", 0xFF00), ("wdata", 0x00A5), ("gpio_in", 0xBEEF)], 1, 900, "0xFF00 writes GPIO OUT, reads 0xBEEF."),
                step(&[("rst", 0), ("mem_wr", 0), ("addr", 4), ("wdata", 0), ("gpio_in", 0xBEEF)], 1, 900, "Read SRAM[4] returns 0x1234."),
            ],
            Some("4.05 evaluates ALU flags to decide conditional branches."),
        ),
        "4.05" => brief(
            "4.05",
            "BRANCH UNIT",
            "Light TAKE BRANCH when ALU flags satisfy COND CODE (0=EQ, 1=NE, 2=LT, 3=GE, 4=LTU, 5=GEU).",
            "Loops and error checks depend on signed and unsigned comparisons. Combine the four ALU status flags so each branch condition resolves cleanly in one combinational step.",
            vec![
                pl("cond", "COND CODE", DipBank, None),
                pl("flag_z", "ZERO", Switch, None),
                pl("flag_n", "NEGATIVE", Switch, None),
                pl("flag_v", "OVERFLOW", Switch, None),
                pl("flag_c", "CARRY", Switch, None),
                pl("taken", "TAKE BRANCH", Lamp, Some(Amber)),
            ],
            Generic,
            vec![
                step(&[("cond", 0), ("flag_z", 1), ("flag_n", 0), ("flag_v", 0), ("flag_c", 1)], 0, 900, "EQ with Z=1 -> branch taken."),
                step(&[("cond", 1), ("flag_z", 0), ("flag_n", 0), ("flag_v", 0), ("flag_c", 1)], 0, 900, "NE with Z=0 -> branch taken."),
                step(&[("cond", 2), ("flag_z", 0), ("flag_n", 0), ("flag_v", 1), ("flag_c", 0)], 0, 900, "Signed LT (N^V=1) -> branch taken."),
                step(&[("cond", 4), ("flag_z", 0), ("flag_n", 1), ("flag_v", 0), ("flag_c", 0)], 0, 900, "Unsigned LTU (C=0) -> branch taken."),
                step(&[("cond", 5), ("flag_z", 0), ("flag_n", 0), ("flag_v", 0), ("flag_c", 1)], 0, 900, "Unsigned GEU (C=1) -> branch taken."),
            ],
            Some("4.06 boots your complete single-cycle BL-16 flight computer."),
        ),
        "4.06" => brief(
            "4.06",
            "FLIGHT COMPUTER",
            "Integrate BL-16 so the boot loop sums 1 through 10 into R1 (55) and lights HALTED.",
            "Every subsystem you built now snaps onto one backplane. Boot the stored-program test binary, trace the loop counter to zero, and halt with R1 holding 55.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("pc", "PC", Display, None),
                pl("halted", "HALTED", Lamp, Some(Red)),
            ],
            FlightComputer,
            vec![
                step(&[], 0, 900, "BL-16 runs sum 1..10 loop on your core."),
                step(&[], 0, 900, "CPU halts cleanly with R1 = 55."),
            ],
            Some("4.07 adds a single-cycle POPCNT instruction to the BL-16 ISA."),
        ),
        "4.07" => brief(
            "4.07",
            "POPCNT UNIT",
            "Count all set bits in WORD IN in one cycle so custom opcode 0xB returns 8 for 0xA55A.",
            "Counting set bits in a software loop burns forty cycles per telemetry word. Wire a balanced combinational adder tree into custom opcode slot 0xB to finish in a single tick.",
            vec![
                pl("rs1_val", "WORD IN", DipBank, None),
                pl("popcnt_out", "BIT COUNT", Display, None),
            ],
            FlightComputer,
            vec![
                step(&[], 0, 900, "Custom opcode 0xB inspects 0xA55A."),
                step(&[], 0, 900, "Single-cycle POPCNT writes R1 = 8."),
            ],
            Some("4.08 adds RAW hazard forwarding for a 3-stage pipeline."),
        ),
        "4.08" => brief(
            "4.08",
            "BYPASS MATRIX",
            "Assert BYPASS A or B when WB WRITE targets a non-zero register matching EX SRC 1 or 2.",
            "In a 3-stage pipeline, an instruction in EX often needs the value still retiring in WB. Detect register matches on R1..R7 and bypass the stale read without inserting NOPs.",
            vec![
                pl("ex_rs1", "EX SRC 1", DipBank, None),
                pl("ex_rs2", "EX SRC 2", DipBank, None),
                pl("wb_rd", "WB DEST", DipBank, None),
                pl("wb_reg_wr", "WB WRITE", Switch, None),
                pl("fwd_a", "BYPASS A", Lamp, Some(Amber)),
                pl("fwd_b", "BYPASS B", Lamp, Some(Amber)),
            ],
            Generic,
            vec![
                step(&[("ex_rs1", 3), ("ex_rs2", 2), ("wb_rd", 3), ("wb_reg_wr", 1)], 0, 900, "WB writes R3. BYPASS A active."),
                step(&[("ex_rs1", 4), ("ex_rs2", 4), ("wb_rd", 4), ("wb_reg_wr", 1)], 0, 900, "Both sources hit R4. A and B bypass."),
                step(&[("ex_rs1", 0), ("ex_rs2", 0), ("wb_rd", 0), ("wb_reg_wr", 1)], 0, 900, "R0 never forwards. Both lamps off."),
                step(&[("ex_rs1", 3), ("ex_rs2", 3), ("wb_rd", 3), ("wb_reg_wr", 0)], 0, 900, "WB WRITE low. No forwarding."),
            ],
            Some("4.09 handles taken-branch flushes and load-use stalls."),
        ),
        "4.09" => brief(
            "4.09",
            "HAZARD CONTROLLER",
            "Flush IF and bubble EX on BRANCH; stall PC and bubble EX on LOAD USE when no branch.",
            "Wrong-path instructions after a taken branch must be squashed before they touch memory. Prioritize branch flushes ahead of load-use stalls so the PC jumps immediately.",
            vec![
                pl("branch_taken", "BRANCH", Switch, None),
                pl("load_use_hazard", "LOAD USE", Switch, None),
                pl("pc_stall", "STALL PC", Lamp, Some(Amber)),
                pl("if_id_flush", "FLUSH IF", Lamp, Some(Red)),
                pl("id_ex_bubble", "EX BUBBLE", Lamp, Some(Amber)),
            ],
            Generic,
            vec![
                step(&[("branch_taken", 0), ("load_use_hazard", 0)], 0, 900, "Clear pipeline. All hazard lamps off."),
                step(&[("branch_taken", 0), ("load_use_hazard", 1)], 0, 900, "Load-use hazard: PC stalls, EX bubbles."),
                step(&[("branch_taken", 1), ("load_use_hazard", 0)], 0, 900, "Branch taken: IF flushes, EX bubbles."),
                step(&[("branch_taken", 1), ("load_use_hazard", 1)], 0, 900, "Branch overrides stall. PC redirects."),
            ],
            Some("4.10 builds a 16-line direct-mapped cache tag matcher."),
        ),
        "4.10" => brief(
            "4.10",
            "CACHE TAGGER",
            "Slice CPU ADDR into tag[15:6], index[5:2] and offset[1:0]; light CACHE HIT on valid match.",
            "External SRAM stalls the flight core for dozens of cycles per miss. Slice every 16-bit address into tag, line index and byte offset to verify cache hits in one pass.",
            vec![
                pl("addr", "CPU ADDR", DipBank, None),
                pl("stored_valid", "LINE VALID", Switch, None),
                pl("stored_tag", "LINE TAG", DipBank, None),
                pl("tag", "ADDR TAG", Display, None),
                pl("index", "LINE IDX", Display, None),
                pl("offset", "BYTE OFF", Display, None),
                pl("hit", "CACHE HIT", Lamp, Some(Green)),
            ],
            Generic,
            vec![
                step(&[("addr", 0xABCD), ("stored_valid", 1), ("stored_tag", 0x2AF)], 0, 900, "Valid tag 0x2AF matches. CACHE HIT."),
                step(&[("addr", 0xABCD), ("stored_valid", 0), ("stored_tag", 0x2AF)], 0, 900, "Line invalid. Cold miss."),
                step(&[("addr", 0x1234), ("stored_valid", 1), ("stored_tag", 0x001)], 0, 900, "Tag mismatch. Conflict miss."),
            ],
            None,
        ),
        "4.S1" => brief(
            "4.S1",
            "IRQ VECTOR",
            "Assert TAKE IRQ when IRQ LINE and IRQ ENABLE are high, latching CURR PC into SAVED EPC.",
            "Telemetry alarms cannot wait for a polling loop to notice them. Mask incoming interrupt lines with IRQ ENABLE and snapshot the return PC into EPC the moment an exception fires.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst", "RESET", Button, None),
                pl("irq_in", "IRQ LINE", Switch, None),
                pl("ie", "IRQ ENABLE", Switch, None),
                pl("pc_curr", "CURR PC", DipBank, None),
                pl("take_irq", "TAKE IRQ", Lamp, Some(Red)),
                pl("epc", "SAVED EPC", Display, None),
            ],
            Generic,
            vec![
                step(&[("rst", 1), ("irq_in", 0), ("ie", 0), ("pc_curr", 0)], 1, 900, "Reset clears EPC to 0x0000."),
                step(&[("rst", 0), ("irq_in", 1), ("ie", 0), ("pc_curr", 0x0042)], 1, 900, "IRQ masked by IE=0. EPC stays 0."),
                step(&[("rst", 0), ("irq_in", 1), ("ie", 1), ("pc_curr", 0x0042)], 1, 900, "IRQ fires. EPC latches 0x0042."),
            ],
            Some("4.S2 checks two cache tag ways in parallel to cut conflict misses."),
        ),
        "4.S2" => brief(
            "4.S2",
            "DUAL WAY CACHE",
            "Compare REQ TAG against both valid ways; light CACHE HIT and set HIT WAY for way 1.",
            "Direct-mapped caches thrash when two telemetry buffers collide on the same index. Compare two tag ways in parallel and report which slot matched.",
            vec![
                pl("req_tag", "REQ TAG", DipBank, None),
                pl("v0", "WAY 0 VAL", Switch, None),
                pl("t0", "WAY 0 TAG", DipBank, None),
                pl("v1", "WAY 1 VAL", Switch, None),
                pl("t1", "WAY 1 TAG", DipBank, None),
                pl("hit", "CACHE HIT", Lamp, Some(Green)),
                pl("hit_way", "HIT WAY", Lamp, Some(Ice)),
            ],
            Generic,
            vec![
                step(&[("req_tag", 0x155), ("v0", 1), ("t0", 0x155), ("v1", 1), ("t1", 0x2AA)], 0, 900, "Way 0 tag matches. HIT lit, way 0."),
                step(&[("req_tag", 0x2AA), ("v0", 1), ("t0", 0x155), ("v1", 1), ("t1", 0x2AA)], 0, 900, "Way 1 tag matches. HIT lit, way 1."),
                step(&[("req_tag", 0x333), ("v0", 1), ("t0", 0x155), ("v1", 1), ("t1", 0x2AA)], 0, 900, "Neither way matches. Cache miss."),
            ],
            None,
        ),
        "T4-SKIP" => brief(
            "T4-SKIP",
            "RISC BYPASS MUX",
            "Forward WB DATA on matching non-zero WB DEST, force 0 for R0, otherwise pass REG DATA.",
            "This CPU placement bench checks pipeline forwarding and the hardwired R0 invariant. Pass it to open Tier 5 and add the verified BL-16 cores.",
            vec![
                pl("ex_rs1", "EX SRC 1", DipBank, None),
                pl("wb_rd", "WB DEST", DipBank, None),
                pl("wb_we", "WB WRITE", Switch, None),
                pl("reg_val", "REG DATA", DipBank, None),
                pl("wb_val", "WB DATA", DipBank, None),
                pl("alu_a", "ALU A OUT", Display, None),
            ],
            Generic,
            vec![
                step(&[("ex_rs1", 0), ("wb_rd", 0), ("wb_we", 1), ("reg_val", 0x9999), ("wb_val", 0xAAAA)], 0, 900, "R0 source forced to 0x0000."),
                step(&[("ex_rs1", 2), ("wb_rd", 2), ("wb_we", 1), ("reg_val", 0x1111), ("wb_val", 0x2222)], 0, 900, "Match on R2. Bypass selects 0x2222."),
                step(&[("ex_rs1", 2), ("wb_rd", 3), ("wb_we", 1), ("reg_val", 0x1111), ("wb_val", 0x2222)], 0, 900, "No match. Passes REG DATA 0x1111."),
            ],
            Some("Tier 5 opens in 5.01 with your first BL-16 assembly program."),
        ),
        _ => return None,
    })
}

fn tier5_mission(id: &str) -> Option<MissionBrief> {
    use ContraptionKind::*;

    Some(match id {
        "5.01" => brief(
            "5.01",
            "FLIGHT MONITOR",
            "Sum the four 16-bit words at RAM[0x10..0x13] into R1 (100) and halt cleanly.",
            "Your BL-16 core now executes real machine code straight out of instruction memory. Write an indexed loop to total four sensor readings stored at 0x0010.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "BL-16 loops over RAM[0x10..0x13]."),
                step(&[], 0, 900, "Halts with R1 = 100 (10+20+30+40)."),
            ],
            Some("5.02 reverses bit order for serial telemetry frames."),
        ),
        "5.02" => brief(
            "5.02",
            "BIT REVERSER",
            "Reverse the lower 8 bits of RAM[0x10] into R1 (0xB4 -> 0x2D) and halt.",
            "Radio frames arrive LSB-first while onboard instruments expect MSB-first bytes. Mask and shift eight iterations in BL-16 assembly to flip every bit position.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "Reverses 0xB4 bit-by-bit in R1."),
                step(&[], 0, 900, "Halts with R1 = 0x2D and 0x81 intact."),
            ],
            Some("5.03 introduces stack frames and nested subroutine calls."),
        ),
        "5.03" => brief(
            "5.03",
            "CALL STACK",
            "Compute 2*RAM[0x10] + 3*RAM[0x11] into R1 (31) via nested calls saving R7 on R6.",
            "Nested flight-control routines overwrite link register R7 unless each caller saves it on the stack. Push and pop R7 around your helper call without corrupting caller state.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "Nested calls save and restore R7 via SP."),
                step(&[], 0, 900, "Halts with R1 = 31 (2*5 + 3*7)."),
            ],
            Some("5.04 runs recursive Fibonacci frames on the bare-metal stack."),
        ),
        "5.04" => brief(
            "5.04",
            "RECURSION STACK",
            "Compute recursive fib(RAM[0x10]) on the BL-16 stack, halting with R1 = 13 and 34.",
            "Every recursive call allocates its own activation record holding the return link, argument and partial sum. Unwind base cases cleanly so fib(7) and fib(9) both match.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "Stack unwinds fib(7) -> R1 = 13."),
                step(&[], 0, 900, "Deep recursion resolves fib(9) -> R1 = 34."),
            ],
            Some("5.05 sorts a 6-word telemetry buffer in-place under cycle par."),
        ),
        "5.05" => brief(
            "5.05",
            "SORT ARENA",
            "Sort the six integers at RAM[0x20..0x25] ascending in-place and halt under cycle par.",
            "Six telemetry priority codes sit scrambled in scratch RAM starting at 0x0020. Sort them in ascending order in-place while keeping memory traffic tight.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "Sorts [42,7,19,3,25,11] in RAM[0x20..0x25]."),
                step(&[], 0, 900, "Halts with [3,7,11,19,25,42] verified."),
            ],
            Some("5.06 filters ASCII text through a software ring buffer."),
        ),
        "5.06" => brief(
            "5.06",
            "CONSOLE RING",
            "Uppercase lowercase ASCII bytes at RAM[0x10..0x13] via a ring buffer into RAM[0x20..0x23].",
            "The ground-link terminal expects uppercase callsigns even when field units transmit mixed case. Mask index wrap-around with bitmask 7 and clear bit 5 only on letters a through z.",
            cpu_std_ports("CONSOLE IN", "CONSOLE OUT"),
            SerialTerminal,
            vec![
                step(&[], 0, 900, "Ring buffer reads \"bit!\" at RAM[0x10..0x13]."),
                step(&[], 0, 900, "Writes \"BIT!\" to RAM[0x20..0x23] and halts."),
            ],
            Some("5.07 compiles Tiny-C loops and branches straight to BL-16."),
        ),
        "5.07" => brief(
            "5.07",
            "COMPILER BENCH",
            "Implement Euclid's subtraction GCD in Tiny-C so main() halts with R1 = gcd(48, 18) = 6.",
            "The flight-bench compiler lowers Tiny-C control flow through 3-address IR into BL-16 assembly. Write subtraction-based GCD and inspect the lowered basic blocks.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "Tiny-C lowers while/if loop to BL-16 ASM."),
                step(&[], 0, 900, "Runs gcd(48, 18) and halts with R1 = 6."),
            ],
            Some("5.08 uses Tiny-C pointers to compute a packet checksum."),
        ),
        "5.08" => brief(
            "5.08",
            "PACKET CHECKSUM",
            "Compute (xor_sum + arith_sum) of the 4 bytes at RAM[0x10..0x13] in Tiny-C into R1.",
            "Each downlink packet carries four payload words starting at address 0x0010. Traverse the buffer with a Tiny-C pointer to combine its XOR parity and arithmetic sum.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "Pointer walk reads 0x12, 0x34, 0x56, 0x78."),
                step(&[], 0, 900, "Halts with checksum R1 = 0x11C."),
            ],
            Some("5.09 beats compiler output by hand-optimizing a weighted sum."),
        ),
        "5.09" => brief(
            "5.09",
            "HOTSPOT BENCH",
            "Compute weighted sum (1,2,4,8) of RAM[0x10..0x13] into R1 (57) inside 40 cycles.",
            "Unoptimized loop code burns cycles spilling counters to the stack. Apply Horner's method and shift-by-add in registers to cut the weighted sum to eleven branchless instructions.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "Branchless Horner pass loads RAM[0x13..0x10]."),
                step(&[], 0, 900, "Halts with R1 = 57 well under par."),
            ],
            Some("5.10 runs a cooperative two-task mini-OS kernel on BL-16."),
        ),
        "5.10" => brief(
            "5.10",
            "KERNEL CONSOLE",
            "Interleave Task A (+10/tick) and Task B (cmd sum) for 4 ticks, returning 50 in R1.",
            "Flight software shares one processor across telemetry sampling and command dispatch. Yield cooperatively across four ticks, saving Task A (40) at 0x20 and Task B (10) at 0x21.",
            cpu_std_ports("CONSOLE IN", "CONSOLE OUT"),
            SerialTerminal,
            vec![
                step(&[], 0, 900, "Tasks A and B interleave across 4 ticks."),
                step(&[], 0, 900, "RAM[0x20]=40, RAM[0x21]=10, R1=50."),
            ],
            None,
        ),
        "5.S1" => brief(
            "5.S1",
            "HEAP ARENA",
            "Allocate two blocks at 0x40, free the first, and reuse its payload address 0x0041 in R1.",
            "Long-running mission software recycles scratch buffers inside a fixed 256-word arena. Track block headers so freeing the first slot lets the next allocation reclaim 0x0041.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "Allocates and frees block 1 in arena 0x40."),
                step(&[], 0, 900, "Re-allocation reclaims 0x0041 in R1."),
            ],
            Some("5.S2 patches a PC-relative jump word like a real linker."),
        ),
        "5.S2" => brief(
            "5.S2",
            "SYMBOL LINKER",
            "Patch JAL opcode 0x6E00 with 9-bit PC-relative offset from RAM[0x10..0x11] into R1.",
            "Separately compiled flight modules leave zeroed jump placeholders until link time. Read call site 4 and target 12 in RAM, then emit patched instruction 0x6E07 in R1.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "Computes offset = 12 - (4 + 1) = 7."),
                step(&[], 0, 900, "Patches JAL word 0x6E07 into R1."),
            ],
            Some("5.S3 filters noisy sensor samples with a 4-tap shift average."),
        ),
        "5.S3" => brief(
            "5.S3",
            "DSP FILTER",
            "Average four sensor samples at RAM[0x10..0x13] via >> 2 and halt with R1 = 110.",
            "Raw gyro readings jitter without hardware floating-point units. Sum four consecutive integer samples and right-shift by two to output a clean fixed-point moving average.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "Sums 100 + 120 + 80 + 140 = 440."),
                step(&[], 0, 900, "Right-shift by 2 yields R1 = 110."),
            ],
            None,
        ),
        "T5-SKIP" => brief(
            "T5-SKIP",
            "PARITY KERNEL",
            "Compute the 4-word XOR checksum of RAM[0x10..0x13] in ASM or Tiny-C into R1 (0xC3).",
            "This systems placement trial verifies BL-16 assembly or Tiny-C fluency in one run. XOR four packet words into R1 to open Tier 6 Protocol Emulator ASIC.",
            cpu_std_ports("MMIO IN", "MMIO OUT"),
            FlightComputer,
            vec![
                step(&[], 0, 900, "Reads 0xAA, 0x55, 0x0F, 0x33 at RAM[0x10..]."),
                step(&[], 0, 900, "Halts with XOR checksum R1 = 0xC3."),
            ],
            Some("Tier 6 opens in 6.01 with the zero-jitter ASIC GPIO pad."),
        ),
        _ => return None,
    })
}

fn tier6_mission(id: &str) -> Option<MissionBrief> {
    use ContraptionKind::*;
    use LampColor::*;
    use PortRole::*;

    Some(match id {
        "6.01" => brief(
            "6.01",
            "GPIO PAD RING",
            "Register PAD OUT and PAD OE (Hi-Z on !RESET N) and 2-FF synchronize EXT WIRE to SYNC IN.",
            "External avionics pins need registered outputs and safe Hi-Z reset states so nothing shorts on boot. Pass incoming pin samples through two flip-flops to eliminate metastability.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst_n", "RESET N", Button, None),
                pl("pin_out_val", "OUT BIT", Switch, None),
                pl("pin_dir_oe", "DRIVE OE", Switch, None),
                pl("ext_pin_in", "EXT WIRE", Switch, None),
                pl("uio_out", "PAD OUT", Lamp, Some(Green)),
                pl("uio_oe", "PAD OE", Lamp, Some(Amber)),
                pl("sync_pin_in", "SYNC IN", Lamp, Some(Ice)),
            ],
            Generic,
            vec![
                step(&[("rst_n", 0), ("pin_out_val", 1), ("pin_dir_oe", 1), ("ext_pin_in", 1)], 1, 900, "Active-low reset forces safe Hi-Z."),
                step(&[("rst_n", 1), ("pin_out_val", 0), ("pin_dir_oe", 1), ("ext_pin_in", 1)], 1, 900, "Drives pad low; stage 1 samples EXT."),
                step(&[("rst_n", 1), ("pin_out_val", 0), ("pin_dir_oe", 0), ("ext_pin_in", 1)], 1, 900, "Releases pad; SYNC IN goes high."),
            ],
            Some("6.02 builds the bidirectional OSR shifter for serial frames."),
        ),
        "6.02" => brief(
            "6.02",
            "OUTPUT SHIFTER",
            "Load TX BYTE on PULL WORD, shift LSB or MSB first on SHIFT BIT, and flag OSR EMPTY at 0.",
            "UART streams LSB-first while SPI and I2C stream MSB-first on the same ASIC die. Track remaining bits in a 4-bit counter so firmware knows the exact cycle the shifter empties.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst_n", "RESET N", Button, None),
                pl("pull_en", "PULL WORD", Button, None),
                pl("shift_out", "SHIFT BIT", Button, None),
                pl("shift_right", "LSB FIRST", Switch, None),
                pl("tx_word", "TX BYTE", DipBank, None),
                pl("out_bit", "WIRE BIT", Lamp, Some(Green)),
                pl("osr_empty", "OSR EMPTY", Lamp, Some(Amber)),
            ],
            Generic,
            vec![
                step(&[("rst_n", 0), ("pull_en", 0), ("shift_out", 0), ("shift_right", 1), ("tx_word", 0)], 1, 900, "Reset leaves OSR EMPTY high."),
                step(&[("rst_n", 1), ("pull_en", 1), ("shift_out", 0), ("shift_right", 1), ("tx_word", 0xA5)], 1, 900, "Pulled 0xA5 (LSB). Bit 0 is 1."),
                step(&[("rst_n", 1), ("pull_en", 0), ("shift_out", 1), ("shift_right", 1), ("tx_word", 0)], 1, 900, "Shifted right. Next bit is 0."),
                step(&[("rst_n", 1), ("pull_en", 1), ("shift_out", 0), ("shift_right", 0), ("tx_word", 0x80)], 1, 900, "Pulled 0x80 (MSB). Bit 7 is 1."),
            ],
            Some("6.03 unpacks 16-bit BitPIO instructions into four zero-gate fields."),
        ),
        "6.03" => brief(
            "6.03",
            "BITPIO DECODER",
            "Slice PIO WORD into opcode[15:13], delay[12:8], arg_a[7:5] and arg_b[4:0] with zero delay.",
            "Every BitPIO instruction packs an opcode, inline stall count and two operands into 16 bits. Route fixed wire slices straight to the four outputs at zero standard-cell cost.",
            vec![
                pl("instr", "PIO WORD", DipBank, None),
                pl("opcode", "OPCODE", Display, None),
                pl("delay", "DELAY", Display, None),
                pl("arg_a", "ARG A", Display, None),
                pl("arg_b", "ARG B", Display, None),
            ],
            Generic,
            vec![
                step(&[("instr", 0xE327)], 0, 900, "SET X,7 [3]: op=7, d=3, a=1, b=7."),
                step(&[("instr", 0x6701)], 0, 900, "OUT PINS,1 [7]: op=3, d=7, a=0, b=1."),
                step(&[("instr", 0x0000)], 0, 900, "Zero word: all four fields 0."),
            ],
            Some("6.04 adds cycle-exact inline delays and zero-cycle PC wrapping."),
        ),
        "6.04" => brief(
            "6.04",
            "TIMING SEQUENCER",
            "Hold SM PC while counting down DELAY IN and wrap WRAP TOP to WRAP TGT in zero extra ticks.",
            "Bit-banging megahertz serial links leaves no cycles to spare for loop branches. Count inline delay stalls in hardware and snap PC back to WRAP TGT whenever it hits WRAP TOP.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst_n", "RESET N", Button, None),
                pl("exec_en", "RUN SM", Switch, None),
                pl("instr_delay", "DELAY IN", DipBank, None),
                pl("wrap_top", "WRAP TOP", DipBank, None),
                pl("wrap_target", "WRAP TGT", DipBank, None),
                pl("pc", "SM PC", Display, None),
                pl("stalled_delay", "STALLED", Lamp, Some(Amber)),
            ],
            Generic,
            vec![
                step(&[("rst_n", 0), ("exec_en", 1), ("instr_delay", 0), ("wrap_top", 2), ("wrap_target", 1)], 1, 900, "Reset sets SM PC = 0."),
                step(&[("rst_n", 1), ("exec_en", 1), ("instr_delay", 1), ("wrap_top", 2), ("wrap_target", 1)], 1, 900, "PC -> 1 and arms 1-cycle stall."),
                step(&[("rst_n", 1), ("exec_en", 1), ("instr_delay", 0), ("wrap_top", 2), ("wrap_target", 1)], 1, 900, "Delay expires. PC holds at 1."),
                step(&[("rst_n", 1), ("exec_en", 1), ("instr_delay", 0), ("wrap_top", 2), ("wrap_target", 1)], 1, 900, "PC advances to WRAP TOP (2)."),
                step(&[("rst_n", 1), ("exec_en", 1), ("instr_delay", 0), ("wrap_top", 2), ("wrap_target", 1)], 1, 900, "Zero-cycle wrap jumps PC to 1."),
            ],
            Some("6.05 links parallel protocol cores with a 4-flag IRQ matrix."),
        ),
        "6.05" => brief(
            "6.05",
            "IRQ SYNC MATRIX",
            "Update IRQ FLAGS = (IRQ FLAGS | SET MASK) & ~CLR MASK on CLOCK, clearing on !RESET N.",
            "Full-duplex serial protocols run transmit and receive state machines side by side on one die. Four shared IRQ flags coordinate lockstep handoffs in a single clock cycle.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("rst_n", "RESET N", Button, None),
                pl("irq_set", "SET MASK", DipBank, None),
                pl("irq_clr", "CLR MASK", DipBank, None),
                pl("irq_flags", "IRQ FLAGS", Display, None),
            ],
            Generic,
            vec![
                step(&[("rst_n", 0), ("irq_set", 0), ("irq_clr", 0)], 1, 900, "Reset clears all 4 IRQ flags."),
                step(&[("rst_n", 1), ("irq_set", 0b0101), ("irq_clr", 0)], 1, 900, "Sets flags 0 and 2 -> 0101."),
                step(&[("rst_n", 1), ("irq_set", 0b0010), ("irq_clr", 0b0001)], 1, 900, "Clears 0, sets 1 -> 0110."),
            ],
            Some("6.06 loads WS2812B LED pulse firmware onto your ASIC."),
        ),
        "6.06" => brief(
            "6.06",
            "LED PULSE STRIP",
            "Stream exact 10-cycle WS2812B RGB pulses for 0xFF, 0x00, 0xA5 with zero cycle jitter.",
            "Addressable cabin indicator strips decode 0 and 1 purely by high-pulse width on one wire. Use side-set pins and inline delays so every bit lands on the exact cycle.",
            tt_asic_ports(),
            LedStrip,
            vec![
                step(&[], 0, 900, "BitPIO drives T0H/T1H pulses at 800 kHz."),
                step(&[], 0, 900, "LED strip latches RGB frame 0xFF, 0x00, 0xA5."),
            ],
            Some("6.07 emulates full-duplex 8N1 UART on the same ASIC."),
        ),
        "6.07" => brief(
            "6.07",
            "UART CONSOLE",
            "Transmit and receive 8N1 UART frame \"BITLEVEL\" at 115200 baud under +/-2% clock drift.",
            "The avionics flight console talks over asynchronous 8N1 serial with no shared clock wire. Frame start and stop bits on TX while sampling RX dead-center after 1.5 bit periods.",
            tt_asic_ports(),
            SerialTerminal,
            vec![
                step(&[], 0, 900, "TX frames 8N1 bits; RX samples mid-bit."),
                step(&[], 0, 900, "Console receives \"BITLEVEL\" under +/-2% drift."),
            ],
            Some("6.08 runs full-duplex SPI on the exact same silicon netlist."),
        ),
        "6.08" => brief(
            "6.08",
            "SPI INSTRUMENT",
            "Exchange 4-byte SPI frame [9F EF 40 18] at 4 MHz using side-set SCLK on the same netlist.",
            "The cockpit OLED instrument reads flash IDs and pixel bursts over synchronous SPI. Shift MOSI out on the low phase and capture MISO on rising SCLK without modifying hardware.",
            tt_asic_ports(),
            OledPanel,
            vec![
                step(&[], 0, 900, "Side-set SCLK shifts MOSI/MISO at 4 MHz."),
                step(&[], 0, 900, "Instrument returns [9F EF 40 18] cleanly."),
            ],
            Some("6.09 masters open-drain I2C with slave clock stretching."),
        ),
        "6.09" => brief(
            "6.09",
            "I2C SENSOR BUS",
            "Transfer I2C frame [50 00 DE AD] at 400 kHz via open-drain pindirs with clock stretching.",
            "Hull barometers share a two-wire open-drain I2C bus pulled up by external resistors. Drive low only through pindirs and pause on wait 1 pin 1 whenever a slow sensor stretches SCL.",
            tt_asic_ports(),
            Generic,
            vec![
                step(&[], 0, 900, "Open-drain pindirs drive SDA/SCL cleanly."),
                step(&[], 0, 900, "Honors clock stretch; transfers [50 00 DE AD]."),
            ],
            Some("6.10 signs off tapeout across four protocols on one fixed netlist."),
        ),
        "6.10" => brief(
            "6.10",
            "TAPEOUT BENCH",
            "Pass UART, SPI, I2C and Manchester firmware on one <=32K-cell netlist for tapeout signoff.",
            "Final silicon signoff locks your synthesized netlist hash across four distinct wire protocols. Swap only BitPIO firmware to clear UART, SPI, I2C and the unseen Manchester link.",
            tt_asic_ports(),
            Generic,
            vec![
                step(&[], 0, 900, "Single netlist clears UART, SPI and I2C."),
                step(&[], 0, 900, "Manchester firmware passes. Tapeout signed."),
            ],
            None,
        ),
        "6.S1" => brief(
            "6.S1",
            "PS2 KEYBOARD",
            "Decode 11-bit falling-edge PS/2 scancodes [1C F0 1C] with odd parity in BitPIO firmware.",
            "Legacy ground-station keyboards drive open-drain CLK and DATA lines at 15 kHz. Sample eleven bits on falling CLK edges to capture make and break scancodes cleanly.",
            tt_asic_ports(),
            SerialTerminal,
            vec![
                step(&[], 0, 900, "Tracks falling CLK edges across 11-bit frame."),
                step(&[], 0, 900, "Decodes scancodes [1C F0 1C] with odd parity."),
            ],
            Some("6.S2 turns your ASIC into a JTAG TAP debug probe."),
        ),
        "6.S2" => brief(
            "6.S2",
            "JTAG PROBE",
            "Shift TMS/TDI out and TDO in at 2 MHz to read target IDCODE [BA 00 14 77].",
            "Silicon bring-up benches interrogate dead boards over IEEE 1149.1 JTAG. Pack two output bits per TCK cycle and shift the 32-bit target IDCODE back into the host FIFO.",
            tt_asic_ports(),
            Generic,
            vec![
                step(&[], 0, 900, "Drives TMS/TDI on falling TCK, samples TDO."),
                step(&[], 0, 900, "Reads target IDCODE [BA 00 14 77]."),
            ],
            Some("6.S3 arbitrates automotive CAN 2.0A frames on a wired-AND bus."),
        ),
        "6.S3" => brief(
            "6.S3",
            "CAN TRANSCEIVER",
            "Transmit and arbitrate 500 kbps CAN frame [12 34 56 78] with 5-bit stuff insertion.",
            "Vehicle flight buses use wired-AND arbitration where dominant 0 beats recessive 1. Monitor the bus every bit during arbitration and stuff an opposite bit after five identical ones.",
            tt_asic_ports(),
            Generic,
            vec![
                step(&[], 0, 900, "Arbitrates wired-AND ID with 5+1 stuffing."),
                step(&[], 0, 900, "Delivers CAN payload [12 34 56 78]."),
            ],
            Some("6.S4 synthesizes 1.5 Mbps USB 1.1 Low-Speed NRZI packets."),
        ),
        "6.S4" => brief(
            "6.S4",
            "USB LINK",
            "Emit 1.5 Mbps USB Low-Speed NRZI packet [80 2D 00 10] with exact 32-cycle bits and SE0.",
            "At 48 MHz, 1.5 Mbps USB Low-Speed divides cleanly into 32 clocks per bit. Toggle differential J/K states on zero bits and close the packet with two SE0 bit times.",
            tt_asic_ports(),
            Generic,
            vec![
                step(&[], 0, 900, "Holds exact 32-cycle J/K NRZI timing."),
                step(&[], 0, 900, "Closes packet [80 2D 00 10] with SE0 EOP."),
            ],
            Some("6.S5 pushes your ASIC to 10BASE-T Ethernet at 20 MHz half-bits."),
        ),
        "6.S5" => brief(
            "6.S5",
            "ETHERNET PHY",
            "Transmit 10 Mbps 10BASE-T Manchester frame [55 D5 FF FF] at 20 MHz half-bit edges.",
            "10BASE-T Ethernet leaves just two or three core clocks for each Manchester half-bit transition. Stream the 0x55 preamble, 0xD5 delimiter and payload with zero slack wasted.",
            tt_asic_ports(),
            Generic,
            vec![
                step(&[], 0, 900, "Streams 0x55 preamble and 0xD5 delimiter."),
                step(&[], 0, 900, "Completes 10 Mbps Manchester frame."),
            ],
            None,
        ),
        "T6-SKIP" => brief(
            "T6-SKIP",
            "SILICON CHECK",
            "Verify 8N1 UART TX firmware sending \"ASIC\" at 115200 baud on the reference BitPIO die.",
            "This ASIC placement bench checks cycle-exact BitPIO UART framing in one pass. Clear it to open all five stretch protocol bosses and the reference BitPIO core.",
            tt_asic_ports(),
            SerialTerminal,
            vec![
                step(&[], 0, 900, "Reference BitPIO clocks 8N1 TX at 8 cycles/bit."),
                step(&[], 0, 900, "Console verifies \"ASIC\" frame cleanly."),
            ],
            None,
        ),
        _ => return None,
    })
}

fn rv32_core_ports() -> Vec<PortLabel> {
    use LampColor::*;
    use PortRole::*;
    vec![
        pl("clk", "CLOCK", Clock, None),
        pl("rst", "RESET", Button, None),
        pl("imem_data", "INSTR IN", DipBank, None),
        pl("dmem_rdata", "DMEM IN", DipBank, None),
        pl("imem_addr", "PC ADDR", Display, None),
        pl("dmem_addr", "DMEM ADDR", Display, None),
        pl("dmem_wdata", "DMEM WDATA", Display, None),
        pl("dmem_wmask", "BYTE MASK", Display, None),
        pl("dmem_we", "MEM WRITE", Lamp, Some(Amber)),
    ]
}

fn tier7_mission(id: &str) -> Option<MissionBrief> {
    use ContraptionKind::*;
    use PortRole::*;
    Some(match id {
        "7.01" => brief(
            "7.01",
            "ALU 32",
            "Compute all ten 32-bit RV32I ALU operations selected by funct3 and sub_sra.",
            "A 32-bit RISC-V processor relies on one arithmetic logic unit for sums, shifts, bitwise masks, and signed/unsigned comparisons.",
            vec![
                pl("a", "OPERAND A", DipBank, None),
                pl("b", "OPERAND B", DipBank, None),
                pl("funct3", "FUNCT3", DipBank, None),
                pl("sub_sra", "SUB/SRA", Switch, None),
                pl("y", "RESULT", Display, None),
            ],
            PocketCalculator,
            vec![
                step(&[("a", 15), ("b", 27), ("funct3", 0), ("sub_sra", 0)], 0, 900, "ADD: 15 + 27 = 42."),
                step(&[("a", 0x8000_0000), ("b", 4), ("funct3", 5), ("sub_sra", 1)], 0, 900, "SRA preserves the sign bit."),
                step(&[("a", 0xFFFF_FFFF), ("b", 1), ("funct3", 2), ("sub_sra", 0)], 0, 900, "SLT treats 0xFFFFFFFF as -1 < 1."),
            ],
            Some("7.02 builds the 32x32-bit register bank with hardwired x0."),
        ),
        "7.02" => brief(
            "7.02",
            "REGISTER BANK",
            "Read rs1 and rs2 combinationally while ignoring all writes to register x0.",
            "RISC-V reads two 32-bit source registers every cycle and commits one destination on the rising clock, locking x0 permanently to zero.",
            vec![
                pl("clk", "CLOCK", Clock, None),
                pl("we", "WRITE EN", Switch, None),
                pl("rs1", "RS1 ADDR", DipBank, None),
                pl("rs2", "RS2 ADDR", DipBank, None),
                pl("rd", "RD ADDR", DipBank, None),
                pl("wdata", "WRITE DATA", DipBank, None),
                pl("rs1_val", "RS1 OUT", Display, None),
                pl("rs2_val", "RS2 OUT", Display, None),
            ],
            CargoLockers,
            vec![
                step(&[("we", 1), ("rd", 0), ("wdata", 0xDEAD_BEEF), ("rs1", 0), ("rs2", 0)], 1, 900, "Writes to x0 stay zero."),
                step(&[("we", 1), ("rd", 1), ("wdata", 0x1234_5678), ("rs1", 0), ("rs2", 0)], 1, 900, "Latches 0x12345678 into x1."),
                step(&[("we", 0), ("rs1", 1), ("rs2", 0)], 0, 900, "Reads x1 and x0 simultaneously."),
            ],
            Some("7.03 slices every RV32 instruction field and immediate format."),
        ),
        "7.03" => brief(
            "7.03",
            "RV32 DECODER",
            "Extract all RV32 instruction fields and reconstruct sign-extended I/S/B/U/J immediates.",
            "Every RV32 instruction keeps opcode, registers, and funct fields in fixed bit positions while scattering signed immediates across five layouts.",
            vec![
                pl("instr", "INSTRUCTION", DipBank, None),
                pl("opcode", "OPCODE", Display, None),
                pl("rd", "RD", Display, None),
                pl("funct3", "FUNCT3", Display, None),
                pl("rs1", "RS1", Display, None),
                pl("rs2", "RS2", Display, None),
                pl("funct7", "FUNCT7", Display, None),
                pl("imm_i", "IMM I", Display, None),
                pl("imm_s", "IMM S", Display, None),
                pl("imm_b", "IMM B", Display, None),
                pl("imm_u", "IMM U", Display, None),
                pl("imm_j", "IMM J", Display, None),
            ],
            Generic,
            vec![
                step(&[("instr", 0xFFF3_0293)], 0, 900, "ADDI x5, x6, -1 sign-extends imm_i."),
                step(&[("instr", 0x3000_02B7)], 0, 900, "LUI x5, 0x30000 builds upper 20 bits."),
                step(&[("instr", 0xFF1F_F0EF)], 0, 900, "JAL x1, -16 reconstructs imm_j."),
            ],
            Some("7.04 connects your parts onto the bus for First Light."),
        ),
        "7.04" => brief(
            "7.04",
            "FIRST LIGHT",
            "Boot your single-cycle RV32 core on LUI, ADDI, ADD, and SW in lockstep.",
            "Wire fetch, decode, and registers to the 9-port memory bus so your CPU adds constants, ignores writes to x0, prints OK, and halts cleanly.",
            rv32_core_ports(),
            FlightComputer,
            vec![
                step(&[("rst", 1)], 1, 900, "Reset anchors PC at 0x00000000."),
                step(&[("rst", 0)], 1, 900, "Executes ADDI/ADD/LUI/SW and halts."),
            ],
            Some("7.05 adds conditional branches and JAL/JALR control flow."),
        ),
        "7.05" => brief(
            "7.05",
            "BRANCH LOGIC",
            "Add full RV32I ALU ops, all six branches, AUIPC, JAL, and JALR.",
            "Loops and calls need signed and unsigned branch comparisons alongside PC-relative jumps and JALR bit-0 masking.",
            rv32_core_ports(),
            FlightComputer,
            vec![
                step(&[("rst", 1)], 1, 900, "Reset clears PC for compliance tests."),
                step(&[("rst", 0)], 1, 900, "Runs imm, alu, shift, branch, jump suites."),
            ],
            Some("7.06 wires sub-word byte lanes for loads and stores."),
        ),
        "7.06" => brief(
            "7.06",
            "MEMORY LANES",
            "Support LB, LH, LW, LBU, LHU, SB, SH, and SW across byte lanes.",
            "The 32-bit data bus transfers aligned words. Shift incoming reads by addr[1:0] and drive byte-lane write masks on stores.",
            rv32_core_ports(),
            FlightComputer,
            vec![
                step(&[("rst", 1)], 1, 900, "Reset prepares memory lane verification."),
                step(&[("rst", 0)], 1, 900, "Passes x0, load, and store test suites."),
            ],
            Some("7.07 adds RV32M multiply and hardware divide."),
        ),
        "7.07" => brief(
            "7.07",
            "MULDIV UNIT",
            "Compute MUL, MULH, MULHSU, MULHU, DIV, DIVU, REM, and REMU with RISC-V corner cases.",
            "Doom's fixed-point renderer depends on 64-bit upper products and non-trapping RISC-V divide-by-zero and overflow rules.",
            vec![
                pl("rs1_val", "OPERAND A", DipBank, None),
                pl("rs2_val", "OPERAND B", DipBank, None),
                pl("funct3", "FUNCT3", DipBank, None),
                pl("muldiv_out", "RESULT", Display, None),
            ],
            PocketCalculator,
            vec![
                step(&[("rs1_val", 0x8000_0000), ("rs2_val", 0x8000_0000), ("funct3", 1)], 0, 900, "MULH computes upper 32 bits."),
                step(&[("rs1_val", 0xFFFF_FFF9), ("rs2_val", 0), ("funct3", 4)], 0, 900, "DIV(-7, 0) yields -1 per RISC-V."),
                step(&[("rs1_val", 100), ("rs2_val", 7), ("funct3", 7)], 0, 900, "REMU: 100 % 7 = 2."),
            ],
            Some("7.08 certifies the full RV32IM CPU against all 10 kit suites."),
        ),
        "7.08" => brief(
            "7.08",
            "KIT CHECK",
            "Integrate RV32M and pass all ten RV32IM lockstep compliance programs.",
            "Every instruction in the RV32IM architecture is verified in lockstep against the reference ISA model, naming the exact PC on any divergence.",
            rv32_core_ports(),
            FlightComputer,
            vec![
                step(&[("rst", 1)], 1, 900, "Reset anchors PC before compliance run."),
                step(&[("rst", 0)], 1, 900, "Passes all 10 RV32IM lockstep tests."),
            ],
            Some("7.09 runs a compiled C program printing to the console."),
        ),
        "7.09" => brief(
            "7.09",
            "HELLO C",
            "Execute a compiled C-ABI program with stack frames and print Hello from C!.",
            "Real C code relies on stack frames, PC-relative string pointers, and byte-lane console stores. Watch your CPU execute compiled C and halt cleanly.",
            rv32_core_ports(),
            SerialTerminal,
            vec![
                step(&[("rst", 1)], 1, 900, "Reset initializes stack and PC."),
                step(&[("rst", 0)], 1, 900, "Prints \"Hello from C!\" and halts."),
            ],
            Some("7.10 boots 1993 DOOM on the processor you designed."),
        ),
        "7.10" => brief(
            "7.10",
            "DOOM CORE",
            "Pass the RV32IM kit and boot 1993 Doom on your CPU in the Cranelift JIT bench.",
            "The campaign finale: your 32-bit processor drives the Doom framebuffer, console, keyboard, and timer across hundreds of thousands of instructions.",
            rv32_core_ports(),
            FlightComputer,
            vec![
                step(&[("rst", 1)], 1, 900, "Reset powers on rv32_core on Doom bus."),
                step(&[("rst", 0)], 1, 900, "Boots doomgeneric through Turbo JIT."),
            ],
            None,
        ),
        "T7-SKIP" => brief(
            "T7-SKIP",
            "RV32IM TRIAL",
            "Pass all ten RV32IM compliance suites to unlock every Tier 7 level including DOOM.",
            "Already built a 32-bit RISC-V core? Clear the complete RV32IM compliance suite in lockstep to open all Tier 7 missions.",
            rv32_core_ports(),
            FlightComputer,
            vec![
                step(&[("rst", 1)], 1, 900, "Reset clears PC for RV32IM trial."),
                step(&[("rst", 0)], 1, 900, "Clears all 10 compliance binaries."),
            ],
            None,
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{default_campaign_levels, VerificationSpec};
    use bitlevel_core::PortDir;
    use std::collections::BTreeSet;

    #[::core::prelude::v1::test]
    fn every_campaign_level_has_an_authored_mission() {
        let levels = default_campaign_levels();
        assert_eq!(levels.len(), 99);
        for lvl in &levels {
            let m = mission_for(&lvl.id)
                .unwrap_or_else(|| panic!("missing mission for level {}", lvl.id));
            assert_eq!(m.level, lvl.id);
        }
        assert!(mission_for(&LevelId::new("9.99")).is_none());
    }

    #[::core::prelude::v1::test]
    fn port_labels_match_level_ports_and_roles() {
        for lvl in default_campaign_levels() {
            let m = mission_for(&lvl.id).expect("mission exists");
            let level_ports: BTreeSet<&str> = lvl.ports.iter().map(|p| p.name.as_str()).collect();
            let mut seen = BTreeSet::new();
            for pl in &m.port_labels {
                assert!(
                    level_ports.contains(pl.port.as_str()),
                    "level {} mission labels unknown port `{}`",
                    lvl.id,
                    pl.port
                );
                assert!(
                    seen.insert(pl.port.as_str()),
                    "level {} mission has duplicate port_label `{}`",
                    lvl.id,
                    pl.port
                );
                assert!(
                    !pl.label.is_empty() && pl.label.chars().count() <= 14,
                    "level {} port `{}` label `{}` must be 1..=14 chars",
                    lvl.id,
                    pl.port,
                    pl.label
                );
                assert_eq!(
                    pl.label,
                    pl.label.to_uppercase(),
                    "level {} port `{}` label `{}` must be uppercase",
                    lvl.id,
                    pl.port,
                    pl.label
                );
                if pl.role == PortRole::Lamp {
                    assert!(
                        pl.lamp.is_some(),
                        "level {} lamp port `{}` must specify LampColor",
                        lvl.id,
                        pl.port
                    );
                } else {
                    assert!(
                        pl.lamp.is_none(),
                        "level {} non-lamp port `{}` should not set LampColor",
                        lvl.id,
                        pl.port
                    );
                }
                assert_eq!(m.label_for(&pl.port), Some(pl));
            }
            for port_name in &level_ports {
                assert!(
                    seen.contains(port_name),
                    "level {} port `{}` is missing from mission port_labels",
                    lvl.id,
                    port_name
                );
            }
            assert!(m.label_for("zz_nonexistent").is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn goals_respect_length_caps() {
        for lvl in default_campaign_levels() {
            let m = mission_for(&lvl.id).expect("mission exists");
            let max_len = match lvl.id.0.as_str() {
                "1.04" | "1.05" => 96,
                _ => 90,
            };
            let len = m.goal.chars().count();
            assert!(
                len <= max_len,
                "level {} goal too long ({len} > {max_len}): {}",
                lvl.id,
                m.goal
            );
        }
    }

    #[::core::prelude::v1::test]
    fn payoff_scripts_are_well_formed() {
        for lvl in default_campaign_levels() {
            let m = mission_for(&lvl.id).expect("mission exists");
            let min_steps = match lvl.verification_spec {
                VerificationSpec::TruthTable { .. }
                | VerificationSpec::Sequential { .. }
                | VerificationSpec::VerilogRtl { .. } => 3,
                VerificationSpec::Bl16Program { .. }
                | VerificationSpec::ProtocolAsic { .. }
                | VerificationSpec::Rv32Core { .. } => 1,
            };
            assert!(
                (min_steps..=8).contains(&m.payoff.len()),
                "level {} payoff has {} steps (expected {}..=8)",
                lvl.id,
                m.payoff.len(),
                min_steps
            );
            for (idx, step) in m.payoff.iter().enumerate() {
                let cap_len = step.caption.chars().count();
                assert!(
                    cap_len > 0 && cap_len <= 48,
                    "level {} step {} caption length {cap_len} out of 1..=48: {}",
                    lvl.id,
                    idx,
                    step.caption
                );
                for (port_name, val) in &step.inputs {
                    let pdef = lvl
                        .ports
                        .iter()
                        .find(|p| p.name == *port_name)
                        .unwrap_or_else(|| {
                            panic!(
                                "level {} step {} references unknown port `{}`",
                                lvl.id, idx, port_name
                            )
                        });
                    assert_eq!(
                        pdef.dir,
                        PortDir::Input,
                        "level {} step {} drives non-input port `{}`",
                        lvl.id,
                        idx,
                        port_name
                    );
                    if pdef.width < 64 {
                        let max_val = (1u64 << pdef.width) - 1;
                        assert!(
                            *val <= max_val,
                            "level {} step {} port `{}` value {val} exceeds width {}",
                            lvl.id,
                            idx,
                            port_name,
                            pdef.width
                        );
                    }
                }
            }
        }
    }

    #[::core::prelude::v1::test]
    fn codenames_are_uppercase_one_to_three_words() {
        for lvl in default_campaign_levels() {
            let m = mission_for(&lvl.id).expect("mission exists");
            assert_eq!(
                m.codename,
                m.codename.to_uppercase(),
                "level {} codename `{}` must be uppercase",
                lvl.id,
                m.codename
            );
            let words = m.codename.split_whitespace().count();
            assert!(
                (1..=3).contains(&words),
                "level {} codename `{}` has {words} words (expected 1..=3)",
                lvl.id,
                m.codename
            );
        }
    }

    #[::core::prelude::v1::test]
    fn mission_text_has_no_em_dash_and_no_empty_strings() {
        for lvl in default_campaign_levels() {
            let m = mission_for(&lvl.id).expect("mission exists");
            let mut texts: Vec<&str> = vec![&m.codename, &m.goal, &m.situation];
            if let Some(ref hook) = m.next_hook {
                texts.push(hook.as_str());
            }
            for pl in &m.port_labels {
                texts.push(&pl.label);
            }
            for s in &m.payoff {
                texts.push(&s.caption);
            }
            for t in texts {
                assert!(
                    !t.trim().is_empty(),
                    "level {} contains an empty mission string",
                    lvl.id
                );
                assert!(
                    !t.contains('\u{2014}'),
                    "level {} contains an em dash in `{t}`",
                    lvl.id
                );
            }
        }
    }

    #[::core::prelude::v1::test]
    fn golden_missions_match_verbatim() {
        let m101 = mission_for(&LevelId::new("1.01")).expect("1.01");
        assert_eq!(m101.codename, "LAUNCH INTERLOCK");
        assert_eq!(
            m101.goal,
            "Keep the SAFE lamp lit unless both launch keys are turned."
        );
        assert_eq!(
            m101.situation,
            "Silo 4 opens when its SAFE lamp goes dark. Two officers each hold one key, and one key alone must never open it."
        );

        let m102 = mission_for(&LevelId::new("1.02")).expect("1.02");
        assert_eq!(
            m102.goal,
            "Light the AJAR lamp whenever the hatch sensor does not read SHUT."
        );

        let m103 = mission_for(&LevelId::new("1.03")).expect("1.03");
        assert_eq!(
            m103.goal,
            "Open the OUTER DOOR only with suit sealed and cycle pressed. Run the PUMP if either is on."
        );

        let m104 = mission_for(&LevelId::new("1.04")).expect("1.04");
        assert_eq!(
            m104.goal,
            "CLEAR when both latches are open, MISALIGNED when exactly one is shut, LEVEL when they match."
        );

        let m105 = mission_for(&LevelId::new("1.05")).expect("1.05");
        assert_eq!(
            m105.goal,
            "Sound the klaxon when the core is hot with coolant low, or radiation reads with the shield down."
        );

        let m203 = mission_for(&LevelId::new("2.03")).expect("2.03");
        assert_eq!(m203.codename, "DOCKING CODE LATCH");
        assert_eq!(
            m203.goal,
            "On each tick, store the dial code when STORE is held, clear on CLEAR, otherwise hold."
        );
        assert_eq!(
            m203.situation,
            "The docking clamp reads its code from a register, so the pilot can spin the dials for the next approach without dropping the current lock."
        );

        let m301 = mission_for(&LevelId::new("3.01")).expect("3.01");
        assert_eq!(m301.codename, "BIT ABACUS");
        assert_eq!(
            m301.goal,
            "Write it in Verilog: SUM lights for an odd count of 1s, CARRY trips at two or more."
        );
    }
}
