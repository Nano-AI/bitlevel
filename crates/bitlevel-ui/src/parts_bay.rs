//! Parts tray (200px): only the parts this mission has unlocked.
//!
//! Each card paints the real board part through `gate_shapes::paint_hardware_node_full`, so what
//! you drag is what lands on the board. Category tabs appear only when more than one category
//! has parts. One quiet footer line names the next unlock. In Verilog mode the tray holds code
//! snippets instead and starts collapsed (`Tab` toggles it).

use crate::app::{BitLevelApp, DockDragState};
use crate::controller::{self, BenchMode, EditorTab};
use crate::gate_shapes::{self, HardwareNodeStyle, VectorPinStub};
use crate::materials::{self, LampState};
use crate::mission_bar;
use crate::schematic_canvas;
use crate::theme::{self, FocusRing as _};
use bitlevel_core::{CellKind, ComponentRef, LogicVec, PortDir, SchematicNodeKind, Vec2};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeSet;
use std::time::Duration;

/// Part families (tabs). `Snippets` is the Verilog-mode tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PartCategory {
    Io,
    #[default]
    Gates,
    Chips,
    Memory,
    Displays,
    /// Machine parts (memory bus, RAM, screen, keyboard, …) and the code editor node.
    Devices,
    Custom,
    Snippets,
}

impl PartCategory {
    /// Sentence-case tab label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Io => "In/out",
            Self::Gates => "Gates",
            Self::Chips => "Chips",
            Self::Memory => "Memory",
            Self::Displays => "Probes",
            Self::Devices => "Devices",
            Self::Custom => "Custom ICs",
            Self::Snippets => "Snippets",
        }
    }
}

/// Width of the tray.
pub const TRAY_W: f32 = 200.0;

/// Width of the collapsed latch shown when the tray is hidden.
const LATCH_W: f32 = 14.0;

/// Tooltip metadata for a part card.
#[derive(Debug, Clone)]
struct PartSpec {
    title: String,
    usage: &'static str,
    truth_headers: &'static [&'static str],
    truth_rows: &'static [&'static [u8]],
}

/// A future part, used only for the single "Next: … unlocks in …" footer line.
#[derive(Debug, Clone)]
struct LockedPreview {
    kind: SchematicNodeKind,
    title: &'static str,
    opens_in: &'static str,
}

/// A Verilog snippet card shown in `PartCategory::Snippets`.
#[derive(Debug, Clone, Copy)]
struct VerilogSnippet {
    id: &'static str,
    title: &'static str,
    meta: &'static str,
    usage: &'static str,
    code: &'static str,
}

const VERILOG_SNIPPETS: &[VerilogSnippet] = &[
    VerilogSnippet {
        id: "snip-nand",
        title: "NAND gate",
        meta: "1 line",
        usage: "Assigns the inverted AND of two wires.",
        code: "  assign y = ~(a & b);",
    },
    VerilogSnippet {
        id: "snip-not",
        title: "Inverter",
        meta: "1 line",
        usage: "Bitwise NOT on a wire or bus.",
        code: "  assign y = ~a;",
    },
    VerilogSnippet {
        id: "snip-and",
        title: "AND gate",
        meta: "1 line",
        usage: "Outputs 1 only when both inputs are 1.",
        code: "  assign y = a & b;",
    },
    VerilogSnippet {
        id: "snip-mux2",
        title: "2:1 mux",
        meta: "1 line",
        usage: "Selects b when sel is 1, otherwise a.",
        code: "  assign y = sel ? b : a;",
    },
    VerilogSnippet {
        id: "snip-adder",
        title: "Full adder",
        meta: "2 lines",
        usage: "Computes a 1-bit sum and carry-out.",
        code: "  assign sum  = a ^ b ^ cin;\n  assign cout = (a & b) | (cin & (a ^ b));",
    },
    VerilogSnippet {
        id: "snip-dff",
        title: "D flip-flop",
        meta: "4 lines",
        usage: "Captures d on each rising clock edge.",
        code: "  always @(posedge clk) begin\n    if (rst) q <= 1'b0;\n    else     q <= d;\n  end",
    },
    VerilogSnippet {
        id: "snip-reg8",
        title: "8-bit register",
        meta: "4 lines",
        usage: "Stores an 8-bit bus when we is 1.",
        code: "  always @(posedge clk) begin\n    if (rst)     q <= 8'h00;\n    else if (we) q <= d;\n  end",
    },
    VerilogSnippet {
        id: "snip-fsm",
        title: "2-bit counter",
        meta: "5 lines",
        usage: "State register skeleton with synchronous reset.",
        code: "  reg [1:0] state;\n  always @(posedge clk) begin\n    if (rst) state <= 2'd0;\n    else     state <= state + 2'd1;\n  end",
    },
];

/// Classify a [`SchematicNodeKind`] into its [`PartCategory`].
pub(crate) fn category_for_kind(kind: &SchematicNodeKind) -> PartCategory {
    match kind {
        SchematicNodeKind::InputPort { .. }
        | SchematicNodeKind::OutputPort { .. }
        | SchematicNodeKind::InOutPort { .. }
        | SchematicNodeKind::ClockSource { .. } => PartCategory::Io,
        SchematicNodeKind::Probe { .. } => PartCategory::Displays,
        SchematicNodeKind::Device(_) | SchematicNodeKind::Editor { .. } => PartCategory::Devices,
        // Not a part family: `tray_contents` puts the Note at the end of every tab.
        SchematicNodeKind::Note { .. } => PartCategory::Io,
        SchematicNodeKind::CustomComponent(cref) => match cref.id.0.as_str() {
            "ADD8" | "ALU8" => PartCategory::Chips,
            "REG8" => PartCategory::Memory,
            _ => PartCategory::Custom,
        },
        SchematicNodeKind::Primitive(ck) => match ck {
            CellKind::Nand
            | CellKind::Not
            | CellKind::And
            | CellKind::Or
            | CellKind::Nor
            | CellKind::Xor
            | CellKind::Xnor
            | CellKind::Buf
            | CellKind::TriBuf => PartCategory::Gates,
            CellKind::Const(_) | CellKind::PullUp | CellKind::PullDown => PartCategory::Io,
            CellKind::Mux { .. }
            | CellKind::Add
            | CellKind::Sub
            | CellKind::Mul
            | CellKind::Div
            | CellKind::DivU
            | CellKind::Rem
            | CellKind::RemU
            | CellKind::Shl
            | CellKind::Shr
            | CellKind::Sar
            | CellKind::Eq
            | CellKind::Lt
            | CellKind::Ltu
            | CellKind::Split { .. }
            | CellKind::Concat
            | CellKind::CustomInst { .. }
            | CellKind::Bl16Core { .. }
            | CellKind::BitPioCore { .. } => PartCategory::Chips,
            CellKind::Dff { .. }
            | CellKind::Dlatch
            | CellKind::Sram { .. }
            | CellKind::Rom { .. } => PartCategory::Memory,
        },
    }
}

/// Plain-language card name (gate names keep their standard spelling).
fn part_name(kind: &SchematicNodeKind) -> String {
    match kind {
        SchematicNodeKind::Device(d) => return d.title().into(),
        SchematicNodeKind::Editor { .. } => return "Code editor".into(),
        SchematicNodeKind::Note { .. } => return "Note".into(),
        _ => {}
    }
    let tag = gate_shapes::dock_tile_label(kind);
    match tag.as_str() {
        "IN" => "Switch".into(),
        "OUT" => "Lamp".into(),
        "CLK" => "Clock".into(),
        "PROBE" => "Probe".into(),
        "VCC" => "Always 1".into(),
        "GND" => "Always 0".into(),
        "DFF" => "Flip-flop".into(),
        "MUX2" => "Mux".into(),
        "SRAM" => "Memory".into(),
        "ADD8" => "8-bit adder".into(),
        "ALU8" => "8-bit ALU".into(),
        "REG8" => "8-bit register".into(),
        "SPLIT" => "Splitter".into(),
        "JOIN" => "Joiner".into(),
        _ => tag,
    }
}

/// `2 in · 1 out` from a part's pin layout.
fn pin_summary(pins: &[VectorPinStub]) -> String {
    let outs = pins.iter().filter(|p| p.dir == PortDir::Output).count();
    let ins = pins.len() - outs;
    match (ins, outs) {
        (0, o) => format!("{o} out"),
        (i, 0) => format!("{i} in"),
        (i, o) => format!("{i} in · {o} out"),
    }
}

/// Tooltip text and optional mini truth table for a part.
fn spec_for_kind(kind: &SchematicNodeKind) -> PartSpec {
    let title = part_name(kind);
    let (usage, truth_headers, truth_rows): (
        &'static str,
        &'static [&'static str],
        &'static [&'static [u8]],
    ) = match kind {
        SchematicNodeKind::Primitive(CellKind::Nand) => (
            "Outputs 0 only when both inputs are 1.",
            &["A", "B", "Y"],
            &[&[0, 0, 1], &[0, 1, 1], &[1, 0, 1], &[1, 1, 0]],
        ),
        SchematicNodeKind::Primitive(CellKind::Not) => (
            "Flips its input: 0 becomes 1, 1 becomes 0.",
            &["A", "Y"],
            &[&[0, 1], &[1, 0]],
        ),
        SchematicNodeKind::Primitive(CellKind::And) => (
            "Outputs 1 only when both inputs are 1.",
            &["A", "B", "Y"],
            &[&[0, 0, 0], &[0, 1, 0], &[1, 0, 0], &[1, 1, 1]],
        ),
        SchematicNodeKind::Primitive(CellKind::Or) => (
            "Outputs 1 when either input is 1.",
            &["A", "B", "Y"],
            &[&[0, 0, 0], &[0, 1, 1], &[1, 0, 1], &[1, 1, 1]],
        ),
        SchematicNodeKind::Primitive(CellKind::Nor) => (
            "Outputs 1 only when both inputs are 0.",
            &["A", "B", "Y"],
            &[&[0, 0, 1], &[0, 1, 0], &[1, 0, 0], &[1, 1, 0]],
        ),
        SchematicNodeKind::Primitive(CellKind::Xor) => (
            "Outputs 1 when the inputs differ.",
            &["A", "B", "Y"],
            &[&[0, 0, 0], &[0, 1, 1], &[1, 0, 1], &[1, 1, 0]],
        ),
        SchematicNodeKind::Primitive(CellKind::Xnor) => (
            "Outputs 1 when the inputs match.",
            &["A", "B", "Y"],
            &[&[0, 0, 1], &[0, 1, 0], &[1, 0, 0], &[1, 1, 1]],
        ),
        SchematicNodeKind::Primitive(CellKind::Mux { .. }) => {
            ("Passes a through when sel is 0, b when sel is 1.", &[], &[])
        }
        SchematicNodeKind::Primitive(CellKind::Dff { .. }) => {
            ("Copies D to Q on every rising clock edge.", &[], &[])
        }
        SchematicNodeKind::Primitive(CellKind::Sram { .. }) => (
            "A small bank of memory you read and write by address.",
            &[],
            &[],
        ),
        SchematicNodeKind::Primitive(CellKind::Const(v)) => {
            if v.to_u128() != Some(0) {
                ("A wire that is always 1.", &[], &[])
            } else {
                ("A wire that is always 0.", &[], &[])
            }
        }
        SchematicNodeKind::ClockSource { .. } => {
            ("Ticks between 0 and 1 to step memory parts.", &[], &[])
        }
        SchematicNodeKind::Probe { .. } => ("Shows the value on any wire.", &[], &[]),
        SchematicNodeKind::Primitive(CellKind::Split { .. }) => (
            "Breaks a bus into one wire per bit. Bit 0 is the lowest.",
            &[],
            &[],
        ),
        SchematicNodeKind::Primitive(CellKind::Concat) => (
            "Joins one wire per bit into a bus. Bit 0 is the lowest.",
            &[],
            &[],
        ),
        SchematicNodeKind::InputPort { .. } => ("A switch you flip by hand.", &[], &[]),
        SchematicNodeKind::OutputPort { .. } => ("A lamp your circuit lights.", &[], &[]),
        SchematicNodeKind::CustomComponent(_) => {
            ("A packaged chip with a tested circuit inside.", &[], &[])
        }
        SchematicNodeKind::Note { .. } => ("Write a comment anywhere on the board.", &[], &[]),
        SchematicNodeKind::Editor { .. } => ("Your Verilog code, right on the board.", &[], &[]),
        SchematicNodeKind::Device(d) => (device_usage(d), &[], &[]),
        _ => ("Ready to wire on the board.", &[], &[]),
    };
    PartSpec {
        title,
        usage,
        truth_headers,
        truth_rows,
    }
}

/// One plain sentence per device part.
fn device_usage(d: &bitlevel_core::DeviceKind) -> &'static str {
    use bitlevel_core::DeviceKind as D;
    match d {
        D::MemoryBus => "Wire a CPU's bus ports in; every other device wires to it.",
        D::Ram { .. } => "16 MB of memory on the CPU's bus.",
        D::Cartridge { .. } => "Any file, readable by the CPU.",
        D::Screen { .. } => "A 320×200 picture the CPU draws.",
        D::Terminal { .. } => "Prints a character each clock while we is 1.",
        D::Keyboard { .. } => "Click it, then type: key holds that key's code.",
        D::Timer { .. } => "Milliseconds since the machine started.",
        D::Speaker { .. } => "Plays the sound samples the CPU sends it.",
        D::Control { .. } => "Run, pause and reset the machine.",
    }
}

/// Future parts in unlock order; the first one not yet unlocked feeds the footer line.
fn locked_previews(unlocked: &[SchematicNodeKind]) -> Vec<LockedPreview> {
    let prim = SchematicNodeKind::Primitive;
    let ic = |id: &str| SchematicNodeKind::CustomComponent(ComponentRef::new(id, 1));
    let all = vec![
        LockedPreview {
            kind: prim(CellKind::Not),
            title: "NOT",
            opens_in: "1.03",
        },
        LockedPreview {
            kind: prim(CellKind::And),
            title: "AND",
            opens_in: "1.04",
        },
        LockedPreview {
            kind: prim(CellKind::Or),
            title: "OR",
            opens_in: "1.04",
        },
        LockedPreview {
            kind: prim(CellKind::Nor),
            title: "NOR",
            opens_in: "1.05",
        },
        LockedPreview {
            kind: prim(CellKind::Xor),
            title: "XOR",
            opens_in: "1.05",
        },
        LockedPreview {
            kind: SchematicNodeKind::Probe { label: "P".into() },
            title: "Probe",
            opens_in: "1.05",
        },
        LockedPreview {
            kind: controller::splitter_kind(controller::TRAY_BUS_BITS),
            title: "Splitter",
            opens_in: "1.06",
        },
        LockedPreview {
            kind: controller::joiner_kind(),
            title: "Joiner",
            opens_in: "1.06",
        },
        LockedPreview {
            kind: prim(CellKind::Mux { select_bits: 1 }),
            title: "Mux",
            opens_in: "1.07",
        },
        LockedPreview {
            kind: ic("ADD8"),
            title: "8-bit adder",
            opens_in: "1.10",
        },
        LockedPreview {
            kind: prim(CellKind::Dff {
                async_reset: true,
                reset_value: LogicVec::zeros(1),
            }),
            title: "Flip-flop",
            opens_in: "2.01",
        },
        LockedPreview {
            kind: ic("REG8"),
            title: "8-bit register",
            opens_in: "2.05",
        },
        LockedPreview {
            kind: prim(CellKind::Sram {
                depth: 16,
                width: 8,
            }),
            title: "Memory",
            opens_in: "2.07",
        },
    ];
    all.into_iter()
        .filter(|c| !unlocked.contains(&c.kind))
        .collect()
}

/// A part's board glyph as a standalone icon (used by the guide's concept and step cards).
pub fn part_icon(kind: &SchematicNodeKind, icon_size: Size<Pixels>) -> AnyElement {
    let lib = bitlevel_sim::ComponentLibrary::new();
    let (node_size, pin_layouts) = controller::default_geometry_for_kind(kind, &lib);
    let pins = pin_layouts
        .into_iter()
        .map(|p| VectorPinStub {
            name: p.name,
            dir: p.dir,
            offset: p.offset,
            color_hex: if p.dir == PortDir::Output { theme::COPPER_HI } else { theme::PIN_GOLD },
        })
        .collect();
    div()
        .w(icon_size.width)
        .h(icon_size.height)
        .flex_shrink_0()
        .child(render_card_illustration(kind.clone(), gate_shapes::dock_tile_label(kind), node_size, pins))
        .into_any_element()
}

/// Paint a part inside its card well with the real board renderer.
fn render_card_illustration(
    kind: SchematicNodeKind,
    label: String,
    node_size: Vec2,
    pins: Vec<VectorPinStub>,
) -> AnyElement {
    let accent = gate_shapes::dock_accent_hex(&kind);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let pad = (bounds.size.width.as_f32().min(bounds.size.height.as_f32()) * 0.12).min(8.0);
            let avail_w = (bounds.size.width.as_f32() - pad * 2.0).max(20.0);
            let avail_h = (bounds.size.height.as_f32() - pad * 2.0).max(20.0);
            let zoom = (avail_w / node_size.x.max(24.0))
                .min(avail_h / node_size.y.max(24.0))
                .clamp(0.1, 1.1);
            let draw_w = node_size.x * zoom;
            let draw_h = node_size.y * zoom;
            let draw_bounds = Bounds::new(
                point(
                    px(bounds.origin.x.as_f32() + (bounds.size.width.as_f32() - draw_w) * 0.5),
                    px(bounds.origin.y.as_f32() + (bounds.size.height.as_f32() - draw_h) * 0.5),
                ),
                size(px(draw_w), px(draw_h)),
            );
            let style = HardwareNodeStyle {
                zoom,
                selected: false,
                hovered: false,
                live_color_hex: accent,
                live_is_high: false,
                alpha: 1.0,
            };
            let panel = gate_shapes::classify_silhouette(&kind)
                == gate_shapes::HardwareSilhouetteKind::Panel;
            gate_shapes::paint_hardware_node_full(
                &kind,
                &label,
                if panel { "" } else { "0" },
                draw_bounds,
                node_size,
                &pins,
                style,
                window,
                cx,
            );
        },
    )
    .size_full()
    .into_any_element()
}

/// Hover card: name, one plain sentence, and a mini truth table when the part has one.
fn build_part_spec_tooltip(spec: PartSpec, _window: &mut Window, cx: &mut App) -> AnyView {
    struct PartSpecTooltip(PartSpec);
    impl Render for PartSpecTooltip {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let s = &self.0;
            let mut card = div()
                .v_flex()
                .w(px(220.0))
                .p_3()
                .gap_2()
                .rounded(px(5.0))
                .bg(rgb(theme::STEEL_600))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::INK))
                        .child(s.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(theme::T13))
                        .line_height(px(18.0))
                        .text_color(rgb(theme::INK_2))
                        .child(s.usage),
                );

            if !s.truth_headers.is_empty() {
                let cell = |txt: &'static str, state: LampState| {
                    materials::annunciator(txt, state, 24.0, 16.0)
                };
                let mut tbl = div().v_flex().gap(px(3.0));
                let mut hdr = div().h_flex().gap(px(3.0));
                for &h in s.truth_headers {
                    hdr = hdr.child(
                        div()
                            .w(px(24.0))
                            .flex()
                            .justify_center()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .text_color(rgb(theme::INK_3))
                            .child(h),
                    );
                }
                tbl = tbl.child(hdr);
                let out_idx = s.truth_headers.len() - 1;
                for &row in s.truth_rows {
                    let mut r = div().h_flex().gap(px(3.0));
                    for (ci, &bit) in row.iter().enumerate() {
                        r = r.child(match (bit, ci == out_idx) {
                            (0, _) => cell("0", LampState::Off),
                            (_, true) => cell("1", LampState::Green),
                            _ => cell("1", LampState::Amber),
                        });
                    }
                    tbl = tbl.child(r);
                }
                card = card.child(tbl);
            }

            card.child(
                div()
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .child("Drag onto the board, or double-click"),
            )
        }
    }
    cx.new(|_| PartSpecTooltip(spec)).into()
}

/// Splice a Verilog snippet into the active module body right before `endmodule`.
pub(crate) fn splice_verilog_snippet(source: &str, snippet: &str) -> String {
    if let Some(pos) = source.rfind("endmodule") {
        let before = source[..pos].trim_end();
        let after = &source[pos..];
        format!("{before}\n{snippet}\n{after}")
    } else if source.trim().is_empty() {
        format!("{snippet}\n")
    } else {
        format!("{}\n{snippet}\n", source.trim_end())
    }
}

/// Player-made chips (plus unlocked reference library chips, zero per-frame clones).
fn collect_custom_ics(app: &BitLevelApp, free_mode: bool) -> Vec<ComponentRef> {
    let mut out = Vec::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut push = |cref: &ComponentRef| {
        if seen_ids.insert(cref.id.0.clone()) {
            out.push(cref.clone());
        }
    };
    for def in app.controller.user_reusable_components() {
        push(&def.component_ref);
    }
    let save = &app.controller.save_bundle;
    let unlocked_all = free_mode || save.progress.play_mode == bitlevel_core::PlayMode::Sandbox;
    let level_id = &app.controller.active_level_id.0;
    let is_tier6 = level_id.starts_with("6.") || level_id == "T6-SKIP";
    for entry in &app.controller.reference_library {
        let cref = &entry.component.component_ref;
        if unlocked_all
            || save.progress.unlocked_components.contains(&cref.id.0)
            || (save.progress.play_mode == bitlevel_core::PlayMode::AsicFocus && is_tier6)
        {
            push(cref);
        }
    }
    out
}

/// Parts per category for the current mission (only non-empty categories, beginner order).
fn tray_contents(app: &BitLevelApp) -> Vec<(PartCategory, Vec<SchematicNodeKind>)> {
    let editing_component = app.controller.editing_component().is_some();
    if app.controller.bench_mode == BenchMode::VerilogHw && !editing_component {
        // The circuit follows the code; around it a sandbox takes devices, the Editor and Notes.
        let mut out = vec![(PartCategory::Snippets, Vec::new())];
        if app.controller.is_free_build() {
            let mut parts: Vec<_> = app
                .controller
                .unlocked_dock_kinds()
                .into_iter()
                .filter(|k| category_for_kind(k) == PartCategory::Devices)
                .collect();
            parts.push(controller::note_kind());
            out.push((PartCategory::Devices, parts));
        }
        return out;
    }
    let unlocked = app.controller.unlocked_dock_kinds();
    let free_mode = app.controller.is_free_build();
    let mut out = Vec::new();
    for cat in [
        PartCategory::Gates,
        PartCategory::Io,
        PartCategory::Chips,
        PartCategory::Memory,
        PartCategory::Displays,
        PartCategory::Devices,
    ] {
        // Host devices & board Verilog editors cannot live inside a reusable subcircuit.
        if editing_component && cat == PartCategory::Devices {
            continue;
        }
        let mut kinds: Vec<_> = unlocked
            .iter()
            .filter(|k| category_for_kind(k) == cat)
            .cloned()
            .collect();
        if editing_component && cat == PartCategory::Io {
            let has_in = kinds
                .iter()
                .any(|k| matches!(k, SchematicNodeKind::InputPort { .. }));
            let has_out = kinds
                .iter()
                .any(|k| matches!(k, SchematicNodeKind::OutputPort { .. }));
            if !has_in {
                kinds.push(SchematicNodeKind::InputPort {
                    name: "in".into(),
                    width: 1,
                    key: None,
                });
            }
            if !has_out {
                kinds.push(SchematicNodeKind::OutputPort {
                    name: "out".into(),
                    width: 1,
                });
            }
        }
        if !kinds.is_empty() {
            out.push((cat, kinds));
        }
    }
    // Skip reference chips that duplicate a part already in the tray (e.g. a packaged NOT).
    let shown: BTreeSet<String> = unlocked.iter().map(gate_shapes::dock_tile_label).collect();
    let custom: Vec<_> = collect_custom_ics(app, free_mode || editing_component)
        .into_iter()
        .filter(|c| !shown.contains(&c.id.0))
        .map(SchematicNodeKind::CustomComponent)
        .collect();
    if !custom.is_empty() {
        out.push((PartCategory::Custom, custom));
    }
    // The Note is a tool, not a part family: last card of every tab, in every level.
    for (_, kinds) in &mut out {
        kinds.push(controller::note_kind());
    }
    if out.is_empty() {
        out.push((PartCategory::Gates, vec![controller::note_kind()]));
    }
    out
}

/// Tabs (only when 2+ categories have parts).
fn render_tabs(cats: &[PartCategory], active: PartCategory, cx: &mut Context<BitLevelApp>) -> Div {
    let mut row = div().h_flex().flex_wrap().gap_1().px_2().pt_2().pb_1();
    for &cat in cats {
        let selected = cat == active;
        let id: SharedString = format!("parts-tab-{}", cat.label()).into();
        row = row.child(
            div()
                .id(id)
                .h(px(24.0))
                .px_2()
                .flex()
                .items_center()
                .rounded(px(4.0))
                .text_size(px(theme::T13))
                .cursor(CursorStyle::PointingHand)
                .when(selected, |el| {
                    el.bg(rgb(theme::STEEL_600)).text_color(rgb(theme::INK))
                })
                .when(!selected, |el| {
                    el.text_color(rgb(theme::INK_3))
                        .hover(|s| s.text_color(rgb(theme::INK)).bg(rgb(theme::STEEL_700)))
                })
                .focus_ring()
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.parts_category = cat;
                    cx.notify();
                }))
                .child(cat.label()),
        );
    }
    row
}

/// One part card: big glyph well, name, and `2 in · 1 out`.
fn card_shell(id: SharedString, dimmed: bool) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .v_flex()
        .w_full()
        .flex_shrink_0()
        .p(px(6.0))
        .gap(px(6.0))
        .rounded(px(5.0))
        .bg(rgb(theme::STEEL_700))
        .cursor(CursorStyle::OpenHand)
        .opacity(if dimmed { 0.45 } else { 1.0 })
        .hover(|s| s.bg(rgb(theme::STEEL_600)))
        .active(|s| s.bg(rgb(theme::STEEL_900)))
        .focus_ring()
        .tooltip_show_delay(Duration::from_millis(500))
}

fn card_caption(name: impl Into<SharedString>, meta: impl Into<SharedString>) -> Div {
    div()
        .h_flex()
        .items_baseline()
        .justify_between()
        .gap_2()
        .px(px(2.0))
        .child(
            div()
                .min_w_0()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::INK))
                .whitespace_nowrap()
                .text_ellipsis()
                .child(name.into()),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK_3))
                .whitespace_nowrap()
                .child(meta.into()),
        )
}

fn snippet_cards(cx: &mut Context<BitLevelApp>) -> Vec<AnyElement> {
    VERILOG_SNIPPETS
        .iter()
        .map(|snip| {
            let code = snip.code;
            let title = snip.title;
            let spec = PartSpec {
                title: snip.title.into(),
                usage: snip.usage,
                truth_headers: &[],
                truth_rows: &[],
            };
            card_shell(snip.id.into(), false)
                .cursor(CursorStyle::PointingHand)
                .tooltip(move |w, cx| build_part_spec_tooltip(spec.clone(), w, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |app, _, window, cx| {
                    let current = app.verilog_editor.read(cx).value().to_string();
                    let updated = splice_verilog_snippet(&current, code);
                    app.verilog_editor
                        .update(cx, |ed, cx| ed.set_value(updated.clone(), window, cx));
                    app.controller.set_code_for_tab(EditorTab::Verilog, updated);
                    app.controller.compile_code();
                    app.set_status(format!("Added {title} to your module."), false, cx);
                }))
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .line_height(px(15.0))
                        .text_color(rgb(theme::SIG_ONE))
                        .px(px(2.0))
                        .overflow_hidden()
                        .max_h(px(30.0))
                        .child(code.lines().next().unwrap_or("").trim().to_string()),
                )
                .child(card_caption(snip.title, snip.meta))
                .into_any_element()
        })
        .collect()
}

/// Render the left parts tray, or a slim latch when it is collapsed.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    if !app.parts_bay_open {
        return div()
            .id("parts-bay-latch")
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .w(px(LATCH_W))
            .h_full()
            .bg(rgb(theme::STEEL_800))
            .cursor(CursorStyle::PointingHand)
            .hover(|s| s.bg(rgb(theme::STEEL_700)))
            .focus_ring()
            .tooltip(|w, cx| mission_bar::tooltip("Show parts", None, w, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|app, _, _, cx| {
                app.parts_bay_open = true;
                cx.notify();
            }))
            .child(
                div()
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .child("›"),
            )
            .into_any_element();
    }

    let ui_state = schematic_canvas::ui_state(window, cx);
    let dock_bounds_cell = ui_state.read(cx).dock_bounds.clone();
    let canvas_focus = ui_state.read(cx).canvas_focus.clone();
    let editable = app.controller.board_takes_edits();

    let contents = tray_contents(app);
    if !contents.iter().any(|(c, _)| *c == app.parts_category)
        && let Some((first, _)) = contents.first()
    {
        app.parts_category = *first;
    }
    let category = app.parts_category;
    let cats: Vec<PartCategory> = contents.iter().map(|(c, _)| *c).collect();
    let kinds: Vec<SchematicNodeKind> = contents
        .into_iter()
        .find(|(c, _)| *c == category)
        .map(|(_, k)| k)
        .unwrap_or_default();

    let cards: Vec<AnyElement> = if category == PartCategory::Snippets {
        snippet_cards(cx)
    } else {
        let lib = app.controller.component_library();
        kinds
            .into_iter()
            .map(|kind| {
                let mut spec = spec_for_kind(&kind);
                let mut tag = gate_shapes::dock_tile_label(&kind);
                let mut card_key = tag.clone();
                let mut cycle_blocked = false;
                if let SchematicNodeKind::CustomComponent(comp_ref) = &kind {
                    card_key = comp_ref.display_tag();
                    if let Some(def) = app.controller.custom_component_def(comp_ref) {
                        spec.title = def.display_name.clone();
                        tag = def.display_name.clone();
                    }
                    cycle_blocked = app.controller.would_component_create_cycle(comp_ref);
                    if cycle_blocked {
                        spec.usage = "Cannot place inside itself (would create a cycle).";
                    }
                }
                let (node_size, pin_layouts) = controller::default_geometry_for_kind(&kind, lib);
                let pins: Vec<VectorPinStub> = pin_layouts
                    .into_iter()
                    .map(|p| VectorPinStub {
                        name: p.name,
                        dir: p.dir,
                        offset: p.offset,
                        color_hex: if p.dir == PortDir::Output {
                            theme::COPPER_HI
                        } else {
                            theme::PIN_GOLD
                        },
                    })
                    .collect();
                let meta = if cycle_blocked {
                    "Cycle".to_string()
                } else {
                    pin_summary(&pins)
                };
                let dragging = app
                    .dock_drag
                    .as_ref()
                    .is_some_and(|d| d.kind == kind && d.is_dragging);
                let kind_drag = kind.clone();
                let kind_key = kind.clone();
                let label_drag: SharedString = tag.clone().into();
                let focus = canvas_focus.clone();
                let tip = spec.clone();

                card_shell(
                    format!("part-card-{card_key}").into(),
                    dragging || !editable || cycle_blocked,
                )
                    .tooltip(move |w, cx| build_part_spec_tooltip(tip.clone(), w, cx))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if !app.controller.board_takes_edits() {
                                app.set_status(
                                    "In Verilog mode the board follows your code.",
                                    true,
                                    cx,
                                );
                                return;
                            }
                            if let SchematicNodeKind::CustomComponent(comp_ref) = &kind_drag
                                && app.controller.would_component_create_cycle(comp_ref)
                            {
                                let name = app
                                    .controller
                                    .custom_component_def(comp_ref)
                                    .map(|d| d.display_name.as_str())
                                    .unwrap_or(&comp_ref.id.0);
                                app.set_status(
                                    format!(
                                        "Cannot place '{name}': recursive component instantiation would create a cycle."
                                    ),
                                    true,
                                    cx,
                                );
                                return;
                            }
                            window.focus(&focus, cx);
                            if ev.click_count >= 2 {
                                app.dock_drag = None;
                                if let SchematicNodeKind::CustomComponent(comp_ref) = &kind_drag {
                                    if let Err(err) = app.controller.place_custom_component(
                                        comp_ref.clone(),
                                        Vec2::new(288.0, 176.0),
                                    ) {
                                        app.set_status(err, true, cx);
                                    }
                                } else {
                                    app.controller
                                        .place_component_at(kind_drag.clone(), Vec2::new(288.0, 176.0));
                                }
                                cx.notify();
                                return;
                            }
                            app.dock_drag = Some(DockDragState {
                                kind: kind_drag.clone(),
                                label: label_drag.clone(),
                                screen_pos: ev.position,
                                start_pos: ev.position,
                                is_dragging: false,
                            });
                            cx.notify();
                        }),
                    )
                    // Enter/Space on a focused card = the double-click path: place it on the board.
                    .on_click(cx.listener(move |app, ev: &ClickEvent, _, cx| {
                        if !ev.is_keyboard() {
                            return;
                        }
                        if !app.controller.board_takes_edits() {
                            app.set_status("In Verilog mode the board follows your code.", true, cx);
                            return;
                        }
                        if let SchematicNodeKind::CustomComponent(comp_ref) = &kind_key {
                            if let Err(err) = app.controller.place_custom_component(
                                comp_ref.clone(),
                                Vec2::new(288.0, 176.0),
                            ) {
                                app.set_status(err, true, cx);
                            }
                        } else {
                            app.controller
                                .place_component_at(kind_key.clone(), Vec2::new(288.0, 176.0));
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(64.0))
                            .rounded(px(3.0))
                            .bg(rgb(theme::MASK_DEEP))
                            .overflow_hidden()
                            .child(render_card_illustration(kind, tag, node_size, pins)),
                    )
                    .child(card_caption(spec.title, meta))
                    .into_any_element()
            })
            .collect()
    };

    // Gate budget (the mission's par), shown once for the whole gate tray.
    let budget_line = (category == PartCategory::Gates)
        .then(|| {
            app.controller
                .active_level()
                .and_then(|l| l.medals.par_gates)
                .filter(|&g| g > 0 && g < 10_000)
        })
        .flatten()
        .map(|par| {
            let placed = app.controller.cell_metrics.gate_count;
            let (text, warn) = budget_copy(par, placed);
            div()
                .px_3()
                .pt_2()
                .text_size(px(theme::T13))
                .text_color(if warn {
                    rgb(theme::AMBER)
                } else {
                    rgb(theme::INK_3)
                })
                .child(text)
        });

    // One quiet line about the next unlock (campaign only).
    let next_line = (category != PartCategory::Snippets && app.controller.active_level().is_some())
        .then(|| {
            locked_previews(&app.controller.unlocked_dock_kinds())
                .into_iter()
                .next()
        })
        .flatten()
        .map(|p| {
            div()
                .flex_shrink_0()
                .px_3()
                .py_2p5()
                .text_size(px(theme::T13))
                .text_color(rgb(theme::INK_3))
                .child(format!("Next: {} unlocks in {}", p.title, p.opens_in))
        });

    let list = div()
        .id("parts-bay-grid")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_3()
        .v_flex()
        .gap_2()
        .children(cards);

    // Track tray bounds so dropping a dragged card back over the tray cancels cleanly.
    let bounds_tracker = canvas(
        move |bounds, _, _| dock_bounds_cell.set(bounds),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();

    div()
        .id("parts-bay-panel")
        .relative()
        .v_flex()
        .flex_shrink_0()
        .w(px(TRAY_W))
        .h_full()
        .bg(rgb(theme::STEEL_800))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(bounds_tracker)
        .when(cats.len() > 1, |el| {
            el.child(render_tabs(&cats, category, cx))
        })
        .children(budget_line)
        .child(list)
        .children(next_line)
        .into_any_element()
}

/// Copy for the gate budget line: `(text, is_warning)`.
fn budget_copy(par: u32, placed: u32) -> (String, bool) {
    if placed > par {
        (format!("{} over the gate budget", placed - par), true)
    } else {
        let left = par - placed;
        let noun = if left == 1 { "gate" } else { "gates" };
        (format!("{left} {noun} left in budget"), left == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn part_category_classification() {
        assert_eq!(
            category_for_kind(&SchematicNodeKind::Primitive(CellKind::Nand)),
            PartCategory::Gates
        );
        assert_eq!(
            category_for_kind(&SchematicNodeKind::Primitive(CellKind::Mux {
                select_bits: 1
            })),
            PartCategory::Chips
        );
        assert_eq!(
            category_for_kind(&SchematicNodeKind::CustomComponent(ComponentRef::new(
                "REG8", 1
            ))),
            PartCategory::Memory
        );
        assert_eq!(
            category_for_kind(&SchematicNodeKind::CustomComponent(ComponentRef::new(
                "Fn1", 1
            ))),
            PartCategory::Custom
        );
        assert_eq!(
            category_for_kind(&SchematicNodeKind::ClockSource { period_ticks: 2 }),
            PartCategory::Io
        );
    }

    #[::core::prelude::v1::test]
    fn verilog_snippet_splices_before_endmodule() {
        let src = "module top(input a, input b, output y);\nendmodule\n";
        let out = splice_verilog_snippet(src, "  assign y = ~(a & b);");
        assert!(out.contains("assign y = ~(a & b);\nendmodule"));
    }

    #[::core::prelude::v1::test]
    fn next_unlock_skips_already_unlocked_parts() {
        let unlocked = vec![
            SchematicNodeKind::Primitive(CellKind::Nand),
            SchematicNodeKind::Primitive(CellKind::Not),
        ];
        let next = locked_previews(&unlocked);
        assert_eq!(next[0].title, "AND");
        assert_eq!(next[0].opens_in, "1.04");
    }

    #[::core::prelude::v1::test]
    fn budget_copy_reads_as_parts_left() {
        assert_eq!(budget_copy(1, 0), ("1 gate left in budget".into(), false));
        assert_eq!(budget_copy(3, 1), ("2 gates left in budget".into(), false));
        assert_eq!(budget_copy(1, 1), ("0 gates left in budget".into(), true));
        assert_eq!(budget_copy(1, 3), ("2 over the gate budget".into(), true));
    }
}
