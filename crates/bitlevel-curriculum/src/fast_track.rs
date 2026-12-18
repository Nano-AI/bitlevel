//! Fast-Track Placement Trial evaluation, tier skip-ahead unlocks, and Sandbox presets.

use crate::catalog::{default_campaign_levels, level_by_id};
use crate::model::{CurriculumError, StarterTemplates};
use crate::reference_lib::reference_component_by_id;
use bitlevel_core::{
    CustomComponentDef, DeviceKind, EditorLanguage, LAYER_ID_BASE, MEMORY_BUS_CPU_PINS, PinId,
    SchematicGraph, SchematicNodeKind, Vec2, LevelId, LevelMode, LevelTrack, PlayMode, PlayerProgress, PortDef, TierId,
    TINY_TAPEOUT_CELL_BUDGET,
};
use serde::{Deserialize, Serialize};

/// Outcome of passing a Fast-Track Placement Trial (`T1-SKIP` .. `T7-SKIP`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastTrackOutcome {
    pub trial_id: LevelId,
    pub cleared_tier: TierId,
    pub unlocked_levels: Vec<LevelId>,
    pub granted_reference_ics: Vec<String>,
    pub granted_tools: Vec<String>,
}

/// Return the Placement Trial `LevelId` associated with a given tier.
pub fn placement_trial_for_tier(tier: TierId) -> LevelId {
    match tier {
        TierId::Tier1Logic => LevelId::new("T1-SKIP"),
        TierId::Tier2Sequential => LevelId::new("T2-SKIP"),
        TierId::Tier3HdlBridge => LevelId::new("T3-SKIP"),
        TierId::Tier4CpuArch => LevelId::new("T4-SKIP"),
        TierId::Tier5AssemblyC => LevelId::new("T5-SKIP"),
        TierId::Tier6ProtocolAsic => LevelId::new("T6-SKIP"),
        TierId::Tier7Machine32 => LevelId::new("T7-SKIP"),
    }
}

/// Return the first core level and next placement trial unlocked when skipping past `tier`.
pub fn next_tier_gate_levels(cleared_tier: TierId) -> Vec<LevelId> {
    match cleared_tier {
        TierId::Tier1Logic => vec![LevelId::new("2.01"), LevelId::new("T2-SKIP")],
        TierId::Tier2Sequential => vec![LevelId::new("3.01"), LevelId::new("T3-SKIP")],
        TierId::Tier3HdlBridge => vec![LevelId::new("4.01"), LevelId::new("T4-SKIP")],
        TierId::Tier4CpuArch => vec![LevelId::new("5.01"), LevelId::new("T5-SKIP")],
        TierId::Tier5AssemblyC => vec![LevelId::new("6.01"), LevelId::new("T6-SKIP")],
        TierId::Tier6ProtocolAsic => vec![
            LevelId::new("6.S1"),
            LevelId::new("6.S2"),
            LevelId::new("6.S3"),
            LevelId::new("6.S4"),
            LevelId::new("6.S5"),
            LevelId::new("7.01"),
            LevelId::new("T7-SKIP"),
        ],
        TierId::Tier7Machine32 => Vec::new(),
    }
}

/// Apply a verified Fast-Track Placement Trial pass to `progress`, unlocking all levels of the
/// skipped tier, the next tier's entry gate + next placement trial, and all verified Reference
/// Library ICs & tools for that tier.
pub fn apply_fast_track_pass(
    progress: &mut PlayerProgress,
    trial_id: &LevelId,
) -> Result<FastTrackOutcome, CurriculumError> {
    let spec = level_by_id(trial_id)
        .ok_or_else(|| CurriculumError::LevelNotFound(trial_id.0.clone()))?;
    if spec.track != LevelTrack::PlacementTrial {
        return Err(CurriculumError::InvalidDag(format!(
            "`{}` is not a Fast-Track Placement Trial",
            trial_id
        )));
    }

    let mut unlocked_levels = Vec::new();
    let mut granted_reference_ics = Vec::new();
    let mut granted_tools = Vec::new();

    // Unlock every level in the cleared tier so the player can revisit or medal-hunt freely
    for lvl in default_campaign_levels()
        .into_iter()
        .filter(|l| l.tier == spec.tier)
    {
        if progress.unlocked_levels.insert(lvl.id.clone()) {
            unlocked_levels.push(lvl.id);
        }
    }

    // Unlock next tier entry gate + next placement trial (or Tier 6 stretch bosses)
    for gate in next_tier_gate_levels(spec.tier) {
        if progress.unlocked_levels.insert(gate.clone()) {
            unlocked_levels.push(gate);
        }
    }

    // Grant verified Reference Library ICs and tools declared by the trial
    for comp in &spec.unlocks_components {
        if progress.unlocked_components.insert(comp.clone()) {
            granted_reference_ics.push(comp.clone());
        }
    }
    for tool in &spec.unlocks_tools {
        if progress.unlocked_tools.insert(tool.clone()) {
            granted_tools.push(tool.clone());
        }
    }

    // Ensure progress mode reflects FastTrack if still default Guided
    if progress.play_mode == PlayMode::Guided {
        progress.play_mode = PlayMode::FastTrack;
    }

    Ok(FastTrackOutcome {
        trial_id: spec.id,
        cleared_tier: spec.tier,
        unlocked_levels,
        granted_reference_ics,
        granted_tools,
    })
}

/// Resolve all verified Reference Library [`CustomComponentDef`]s currently unlocked in `progress`.
pub fn unlocked_reference_ics(progress: &PlayerProgress) -> Vec<CustomComponentDef> {
    if progress.play_mode == PlayMode::Sandbox {
        return crate::reference_lib::reference_library_components();
    }
    progress
        .unlocked_components
        .iter()
        .filter_map(|id| reference_component_by_id(id))
        .collect()
}

/// Pre-configured open-ended Sandbox workspace preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SandboxPreset {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub description: String,
    pub mode: LevelMode,
    pub cell_budget: Option<u32>,
    pub ports: Vec<PortDef>,
    pub starters: StarterTemplates,
    pub included_reference_ics: Vec<String>,
}

/// Built-in open-ended Sandbox presets available from the main launcher.
pub fn sandbox_presets() -> Vec<SandboxPreset> {
    let logic_ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("in_a", 8),
        PortDef::input("in_b", 8),
        PortDef::output("out_y", 8),
    ];
    let cpu_ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("mmio_in", 16),
        PortDef::output("mmio_out", 16),
        PortDef::output("halted", 1),
    ];
    let asic_ports = crate::catalog::tiny_tapeout_ports();

    vec![
        SandboxPreset {
            id: "sandbox_logic".into(),
            title: "Digital Logic & RTL Sandbox".into(),
            subtitle: "Unrestricted Schematic + Verilog Playground".into(),
            description: "Experiment freely with every gate, bus, register, FSM, and Verilog module with live waveforms and area metrics.".into(),
            mode: LevelMode::DualMirror,
            cell_budget: None,
            ports: logic_ports.clone(),
            starters: StarterTemplates {
                starter_schematic: Some(crate::catalog::starter_schematic_from_ports("logic_sandbox", &logic_ports)),
                starter_verilog: Some(
                    "module sandbox_top(\n  input clk, rst,\n  input [7:0] in_a, in_b,\n  output [7:0] out_y\n);\n  assign out_y = in_a + in_b;\nendmodule\n"
                        .into(),
                ),
                ..Default::default()
            },
            included_reference_ics: vec![
                "NOT".into(), "AND".into(), "OR".into(), "XOR".into(),
                "MUX2".into(), "MUX4".into(), "ADD8".into(), "ALU8".into(),
                "DFF".into(), "REG8".into(), "CNT8".into(), "FIFO_8x8".into(),
            ],
        },
        SandboxPreset {
            id: "sandbox_bl16".into(),
            title: "BL-16 Computer & Compiler Sandbox".into(),
            subtitle: "Assembly, Tiny-C, Custom Opcodes & Pipeline Profiler".into(),
            description: "Write BL-16 Assembly or Tiny-C programs, inspect live 3-address IR and pipeline forwarding, and benchmark custom ISA extensions.".into(),
            mode: LevelMode::TinyC,
            cell_budget: None,
            ports: cpu_ports,
            starters: StarterTemplates {
                starter_tiny_c: Some(
                    "int fib(int n) {\n  if (n < 2) return n;\n  return fib(n - 1) + fib(n - 2);\n}\n\nint main() {\n  return fib(8);\n}\n"
                        .into(),
                ),
                starter_asm: Some(
                    "; BL-16 Sandbox starter\n  addi r1, r0, 21\n  add  r1, r1, r1\n  halt\n".into(),
                ),
                ..Default::default()
            },
            included_reference_ics: vec!["BL16_CPU".into(), "BL16_PIPE".into()],
        },
        SandboxPreset {
            id: "sandbox_asic_protocol".into(),
            title: "Tiny Tapeout ASIC Protocol Sandbox".into(),
            subtitle: "IHP 130nm 8x4 Tile (32K-Cell) Protocol Emulator Workbench".into(),
            description: "Prototype custom programmable protocol-emulator ASICs and BitPIO firmwares against live UART, SPI, I2C, CAN, USB-LS, and Ethernet decoders with 1-click Tiny Tapeout export.".into(),
            mode: LevelMode::AsicProtocol,
            cell_budget: Some(TINY_TAPEOUT_CELL_BUDGET),
            ports: asic_ports,
            starters: StarterTemplates {
                starter_verilog: Some(
                    "module tt_um_bitlevel_sandbox(\n  input clk, rst_n, ena,\n  input [7:0] ui_in,\n  output [7:0] uo_out,\n  input [7:0] uio_in,\n  output [7:0] uio_out,\n  output [7:0] uio_oe\n);\n  assign uo_out = ui_in;\n  assign uio_out = 8'd0;\n  assign uio_oe = 8'd0;\nendmodule\n"
                        .into(),
                ),
                starter_pio: Some(
                    ".program uart_tx\n.side_set 1 opt\n.wrap_target\n  pull           side 1 [7]\n  set x, 7       side 0 [7]\nbitloop:\n  out pins, 1\n  jmp x-- bitloop       [6]\n.wrap\n"
                        .into(),
                ),
                ..Default::default()
            },
            included_reference_ics: vec!["BITPIO_CORE".into(), "PROTOCOL_ASIC_TOP".into()],
        },
    ]
}

/// Dedicated **Verilog Studio** sandbox preset (`Verilog -> Hardware` split mode).
///
/// Wires switches (`sw[7:0]`, `btn[3:0]`), 8 output lamps (`led[7:0]`), a 2-digit 7-seg readout
/// (`hex[7:0]`), and the 16x16 RGB pixel screen (`px_x`, `px_y`, `px_color`, `px_we`) to a ready
/// starter Verilog module that synthesizes onto the board immediately.
pub fn verilog_studio_preset() -> SandboxPreset {
    let studio_ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("sw", 8),
        PortDef::input("btn", 4),
        PortDef::output("led", 8),
        PortDef::output("hex", 8),
        PortDef::output("px_x", 4),
        PortDef::output("px_y", 4),
        PortDef::output("px_color", 4),
        PortDef::output("px_we", 1),
    ];

    let starter_verilog = "\
// VERILOG STUDIO · Live Hardware Bench
// Edit any assign or always block and watch real hardware update on the board.
module verilog_studio(
  input clk,
  input rst,
  input [7:0] sw,
  input [3:0] btn,
  output [7:0] led,
  output [7:0] hex,
  output [3:0] px_x,
  output [3:0] px_y,
  output [3:0] px_color,
  output px_we
);
  wire [7:0] offset = {4'h0, btn};
  assign led = sw ^ offset;
  assign hex = sw + offset;
  assign px_x = sw[3:0];
  assign px_y = sw[7:4];
  assign px_color = btn;
  assign px_we = |btn;
endmodule
";

    SandboxPreset {
        id: "sandbox_verilog_studio".into(),
        title: "Verilog Studio".into(),
        subtitle: "Live Verilog to Hardware Bench".into(),
        description: "Write any Verilog module and watch gates, adders, and registers render onto the live board with 8 switches, 8 lamps, a 7-seg readout, and a 16x16 pixel screen.".into(),
        mode: LevelMode::Verilog,
        cell_budget: None,
        ports: studio_ports.clone(),
        starters: StarterTemplates {
            starter_schematic: Some(crate::catalog::starter_schematic_from_ports(
                "verilog_studio",
                &studio_ports,
            )),
            starter_verilog: Some(starter_verilog.into()),
            ..Default::default()
        },
        included_reference_ics: vec![
            "NOT".into(),
            "AND".into(),
            "OR".into(),
            "XOR".into(),
            "MUX2".into(),
            "MUX4".into(),
            "ADD8".into(),
            "ALU8".into(),
            "DFF".into(),
            "REG8".into(),
            "CNT8".into(),
            "FIFO_8x8".into(),
        ],
    }
}

/// **Run Doom** sandbox: the player's RV32IM CPU drives the Doom machine over the bus ports.
pub fn doom_preset() -> SandboxPreset {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("imem_data", 32),
        PortDef::input("dmem_rdata", 32),
        PortDef::output("imem_addr", 32),
        PortDef::output("dmem_addr", 32),
        PortDef::output("dmem_wdata", 32),
        PortDef::output("dmem_wmask", 4),
        PortDef::output("dmem_we", 1),
    ];
    let starter_verilog = "\
// RUN DOOM · build an RV32IM CPU and plug it into the Doom machine.
// Bus and memory map: docs/superpowers/specs/2026-12-15-doom-on-your-cpu-design.md, sections 2-3.
// Reads are combinational (imem_data / dmem_rdata answer in the same cycle); stores happen on
// the rising clock edge. dmem_addr is word aligned; dmem_wmask bit i stores byte i.
// RAM 0x0000_0000 (16 MB, program at 0) · framebuffer 0x2000_0000 · console 0x3000_0000.
module rv32_core(
  input         clk,
  input         rst,
  input  [31:0] imem_data,
  input  [31:0] dmem_rdata,
  output [31:0] imem_addr,
  output [31:0] dmem_addr,
  output [31:0] dmem_wdata,
  output [3:0]  dmem_wmask,
  output        dmem_we
);
  assign imem_addr = 32'd0;
  assign dmem_addr = 32'd0;
  assign dmem_wdata = 32'd0;
  assign dmem_wmask = 4'd0;
  assign dmem_we = 1'b0;
endmodule
";
    SandboxPreset {
        id: "sandbox_doom".into(),
        title: "Run Doom".into(),
        subtitle: "Your RISC-V CPU vs. the 1993 classic".into(),
        description: "Design a 32-bit RV32IM CPU, check it against the RISC-V test kit, then plug it into the Doom machine and play.".into(),
        mode: LevelMode::Verilog,
        cell_budget: None,
        ports: ports.clone(),
        starters: StarterTemplates {
            starter_schematic: Some(doom_system_layer()),
            starter_verilog: Some(starter_verilog.into()),
            ..Default::default()
        },
        included_reference_ics: Vec::new(),
    }
}

/// The Run Doom board around the synthesized CPU, which the bench draws right of the Editor and
/// which grows right and down from there. The machine sits where that growth never reaches:
/// the Memory bus hub and the small devices under the Editor, Screen / Terminal / Control left
/// of it. Every CPU bus port is linked into the hub by name (tunnels); every device is wired to
/// the hub. Ids start at [`LAYER_ID_BASE`].
pub fn doom_system_layer() -> SchematicGraph {
    let mut g = SchematicGraph::with_id_base("sandbox_doom", LAYER_ID_BASE);
    let place = |g: &mut SchematicGraph, label: &str, kind: SchematicNodeKind, x: f32, y: f32| {
        let (size, pins) = match &kind {
            SchematicNodeKind::Device(d) => d.geometry(),
            _ => (Vec2::new(448.0, 432.0), Vec::new()),
        };
        g.add_node(label, kind, Vec2::new(x, y), size, pins)
    };
    use DeviceKind as D;
    place(&mut g, "ED1", SchematicNodeKind::Editor { language: EditorLanguage::Verilog }, 0.0, 0.0);
    // Wires run left to right (device `bus` pin → hub, hub → CPU). The hub's `devices` pin is at
    // (288, 512): every wire reaches it along y = 512, above the small devices; the big ones'
    // wires turn at x = -48, between the two columns.
    let hub = place(&mut g, "BUS1", SchematicNodeKind::Device(D::MemoryBus), 288.0, 480.0);
    let devices = [
        ("SCR1", D::Screen { base: 0x2000_0000, flip: 0x3000_000C }, -736.0, 0.0),
        ("TERM1", D::Terminal { base: 0x3000_0000 }, -736.0, 288.0),
        ("CTRL1", D::Control { halt: 0x3000_0014 }, -736.0, 496.0),
        ("RAM1", D::Ram { base: 0 }, -16.0, 544.0),
        ("CART1", D::Cartridge { base: 0x1000_0000, size_reg: 0x3000_0010 }, -16.0, 656.0),
        ("TMR1", D::Timer { base: 0x3000_0008 }, 32.0, 768.0),
        ("KBD1", D::Keyboard { base: 0x3000_0004 }, -16.0, 864.0),
        ("SPK1", D::Speaker { base: 0x3000_0100 }, 32.0, 976.0),
    ];
    let pin = |g: &SchematicGraph, node, name: &str| {
        let index = g.node(node)?.pins.iter().position(|p| p.name == name)? as u16;
        Some(PinId { node, index })
    };
    let hub_devices = pin(&g, hub, "devices").expect("hub devices pin");
    for (label, kind, x, y) in devices {
        let id = place(&mut g, label, SchematicNodeKind::Device(kind), x, y);
        let bus = pin(&g, id, "bus").expect("device bus pin");
        g.add_wire(bus, hub_devices, 32, Vec::new()); // device → hub: routes run left to right
    }
    for (name, _, width) in MEMORY_BUS_CPU_PINS {
        let at = pin(&g, hub, name).expect("hub cpu pin");
        let pos = g.pin_world_pos(at).unwrap_or_default();
        g.add_tunnel(name, width, pos, Some(at));
    }
    g
}

/// All open-ended sandbox presets: [`verilog_studio_preset`] at index `3`, [`doom_preset`] at `4`.
pub fn all_sandbox_presets() -> Vec<SandboxPreset> {
    let mut presets = sandbox_presets();
    presets.push(verilog_studio_preset());
    presets.push(doom_preset());
    presets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verilog_studio_preset_has_expected_ports_and_starter() {
        let studio = verilog_studio_preset();
        assert_eq!(studio.id, "sandbox_verilog_studio");
        assert_eq!(studio.mode, LevelMode::Verilog);
        for required in ["clk", "rst", "sw", "btn", "led", "hex", "px_x", "px_y", "px_color", "px_we"]
        {
            assert!(
                studio.ports.iter().any(|p| p.name == required),
                "missing port {required}"
            );
        }
        let verilog = studio
            .starters
            .starter_verilog
            .as_deref()
            .expect("starter_verilog");
        assert!(verilog.contains("module verilog_studio"));
        assert_eq!(all_sandbox_presets().len(), 5);
    }

    #[test]
    fn doom_preset_has_the_bus_ports_and_starter() {
        let doom = &all_sandbox_presets()[4];
        assert_eq!(doom.id, "sandbox_doom");
        assert_eq!(doom.title, "Run Doom");
        assert_eq!(doom.subtitle, "Your RISC-V CPU vs. the 1993 classic");
        assert_eq!(doom.mode, LevelMode::Verilog);
        for (name, width) in [
            ("clk", 1),
            ("rst", 1),
            ("imem_data", 32),
            ("dmem_rdata", 32),
            ("imem_addr", 32),
            ("dmem_addr", 32),
            ("dmem_wdata", 32),
            ("dmem_wmask", 4),
            ("dmem_we", 1),
        ] {
            assert!(
                doom.ports.iter().any(|p| p.name == name && p.width == width),
                "port {name}[{width}]"
            );
        }
        let v = doom.starters.starter_verilog.as_deref().unwrap();
        assert!(v.contains("module rv32_core"));
        assert!(v.contains("docs/superpowers/specs/2026-12-15-doom-on-your-cpu-design.md"));
    }
}
