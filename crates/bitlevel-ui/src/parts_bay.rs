//! KSP-style Hardware Parts Bay: 56px Category Rail + 240px 2-Column Tactile Card Bay.
//!
//! Every part card renders its live vector silhouette through `gate_shapes::paint_hardware_node_full`
//! inside a recessed well so the card matches what drops onto the solder-mask board. Includes
//! 400ms hover spec tooltips with mini annunciator truth tables, locked progression preview cards
//! (`OPENS IN 1.04`), hex-socket corner screws, a 14px collapse latch (`Tab`), responsive flyout
//! support below 1180px window width, and a Verilog `SNIPPETS` drawer in `VerilogHw` mode.

use crate::app::{BitLevelApp, DockDragState};
use crate::controller::{self, BenchMode, EditorTab};
use crate::gate_shapes::{self, HardwareNodeStyle, VectorPinStub};
use crate::materials::{self, Elevation, LampState};
use crate::schematic_canvas;
use crate::theme;
use bitlevel_core::{CellKind, ComponentRef, LogicVec, PortDir, SchematicNodeKind, Vec2};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeSet;
use std::time::Duration;

/// Part families shown on the left category rail (`Snippets` replaces `Chips` in Verilog mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PartCategory {
    Io,
    #[default]
    Gates,
    Chips,
    Memory,
    Displays,
    Custom,
    Snippets,
}

impl PartCategory {
    /// Short uppercase rail label.
    pub const fn rail_label(self) -> &'static str {
        match self {
            Self::Io => "I/O",
            Self::Gates => "GATES",
            Self::Chips => "CHIPS",
            Self::Memory => "MEM",
            Self::Displays => "DISP",
            Self::Custom => "CUST",
            Self::Snippets => "CODE",
        }
    }

    /// Full bay header title.
    pub const fn header_title(self) -> &'static str {
        match self {
            Self::Io => "I/O & RAILS",
            Self::Gates => "LOGIC GATES",
            Self::Chips => "CHIPS",
            Self::Memory => "MEMORY",
            Self::Displays => "DISPLAYS",
            Self::Custom => "CUSTOM ICS",
            Self::Snippets => "VERILOG SNIPPETS",
        }
    }

    /// Map number keys `1`..`6` to the visible category rail slots.
    pub fn from_shortcut_slot(slot: u8, verilog_mode: bool) -> Option<Self> {
        match slot {
            1 => Some(Self::Io),
            2 => Some(Self::Gates),
            3 => Some(if verilog_mode {
                Self::Snippets
            } else {
                Self::Chips
            }),
            4 => Some(Self::Memory),
            5 => Some(Self::Displays),
            6 => Some(Self::Custom),
            _ => None,
        }
    }
}

/// Width of the category rail.
pub const RAIL_W: f32 = 56.0;

/// Width of the bay panel next to the rail.
pub const BAY_W: f32 = 240.0;

/// Width of the vertical collapse latch handle.
pub const LATCH_W: f32 = 14.0;

/// Responsive window-width threshold below which the bay collapses to a flyout.
pub const FLYOUT_BREAKPOINT_PX: f32 = 1180.0;

/// Metadata for one part card and its hover spec tooltip.
#[derive(Debug, Clone)]
struct PartSpec {
    title: String,
    spec_line: String,
    delay_text: &'static str,
    usage: &'static str,
    truth_headers: &'static [&'static str],
    truth_rows: &'static [&'static [u8]],
}

/// A locked upcoming part preview shown at the end of a category grid.
#[derive(Debug, Clone)]
struct LockedPreview {
    kind: SchematicNodeKind,
    title: &'static str,
    opens_in: &'static str,
    spec_line: &'static str,
}

/// A static Verilog snippet card shown in `PartCategory::Snippets`.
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
        title: "NAND GATE",
        meta: "1 LINE · COMB",
        usage: "Assigns the inverted AND of two wires.",
        code: "  assign y = ~(a & b);",
    },
    VerilogSnippet {
        id: "snip-not",
        title: "INVERTER",
        meta: "1 LINE · COMB",
        usage: "Bitwise NOT on a wire or bus.",
        code: "  assign y = ~a;",
    },
    VerilogSnippet {
        id: "snip-and",
        title: "AND GATE",
        meta: "1 LINE · COMB",
        usage: "Outputs 1 only when both inputs are 1.",
        code: "  assign y = a & b;",
    },
    VerilogSnippet {
        id: "snip-mux2",
        title: "2:1 MUX",
        meta: "1 LINE · SEL",
        usage: "Selects b when sel is 1, otherwise a.",
        code: "  assign y = sel ? b : a;",
    },
    VerilogSnippet {
        id: "snip-adder",
        title: "FULL ADDER",
        meta: "2 LINES · ARITH",
        usage: "Computes 1-bit sum and carry-out.",
        code: "  assign sum  = a ^ b ^ cin;\n  assign cout = (a & b) | (cin & (a ^ b));",
    },
    VerilogSnippet {
        id: "snip-dff",
        title: "D FLIP-FLOP",
        meta: "6 LINES · SEQ",
        usage: "Captures d on each rising clock edge.",
        code: "  always @(posedge clk) begin\n    if (rst) q <= 1'b0;\n    else     q <= d;\n  end",
    },
    VerilogSnippet {
        id: "snip-reg8",
        title: "8-BIT REG",
        meta: "7 LINES · MEM",
        usage: "Stores an 8-bit bus when we is asserted.",
        code: "  always @(posedge clk) begin\n    if (rst)     q <= 8'h00;\n    else if (we) q <= d;\n  end",
    },
    VerilogSnippet {
        id: "snip-fsm",
        title: "2-BIT FSM",
        meta: "8 LINES · CTRL",
        usage: "State register skeleton with synchronous reset.",
        code: "  reg [1:0] state;\n  always @(posedge clk) begin\n    if (rst) state <= 2'd0;\n    else     state <= state + 2'd1;\n  end",
    },
];

/// Classify a [`SchematicNodeKind`] into its rail [`PartCategory`].
pub(crate) fn category_for_kind(kind: &SchematicNodeKind) -> PartCategory {
    match kind {
        SchematicNodeKind::InputPort { .. }
        | SchematicNodeKind::OutputPort { .. }
        | SchematicNodeKind::InOutPort { .. }
        | SchematicNodeKind::ClockSource { .. } => PartCategory::Io,
        SchematicNodeKind::Probe { .. } => PartCategory::Displays,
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

/// Build the spec metadata and optional mini truth table for a hardware part.
fn spec_for_kind(kind: &SchematicNodeKind) -> PartSpec {
    let title = gate_shapes::dock_tile_label(kind);
    match kind {
        SchematicNodeKind::Primitive(CellKind::Nand) => PartSpec {
            title,
            spec_line: "2 IN · 1 OUT · 4T".into(),
            delay_text: "65 ps",
            usage: "Outputs 0 only when both inputs are 1.",
            truth_headers: &["A", "B", "Y"],
            truth_rows: &[&[0, 0, 1], &[0, 1, 1], &[1, 0, 1], &[1, 1, 0]],
        },
        SchematicNodeKind::Primitive(CellKind::Not) => PartSpec {
            title,
            spec_line: "1 IN · 1 OUT · 2T".into(),
            delay_text: "45 ps",
            usage: "Inverts a single signal bit.",
            truth_headers: &["A", "Y"],
            truth_rows: &[&[0, 1], &[1, 0]],
        },
        SchematicNodeKind::Primitive(CellKind::And) => PartSpec {
            title,
            spec_line: "2 IN · 1 OUT · 6T".into(),
            delay_text: "110 ps",
            usage: "Outputs 1 only when both inputs are 1.",
            truth_headers: &["A", "B", "Y"],
            truth_rows: &[&[0, 0, 0], &[0, 1, 0], &[1, 0, 0], &[1, 1, 1]],
        },
        SchematicNodeKind::Primitive(CellKind::Or) => PartSpec {
            title,
            spec_line: "2 IN · 1 OUT · 6T".into(),
            delay_text: "110 ps",
            usage: "Outputs 1 when either input is 1.",
            truth_headers: &["A", "B", "Y"],
            truth_rows: &[&[0, 0, 0], &[0, 1, 1], &[1, 0, 1], &[1, 1, 1]],
        },
        SchematicNodeKind::Primitive(CellKind::Nor) => PartSpec {
            title,
            spec_line: "2 IN · 1 OUT · 4T".into(),
            delay_text: "65 ps",
            usage: "Outputs 1 only when both inputs are 0.",
            truth_headers: &["A", "B", "Y"],
            truth_rows: &[&[0, 0, 1], &[0, 1, 0], &[1, 0, 0], &[1, 1, 0]],
        },
        SchematicNodeKind::Primitive(CellKind::Xor) => PartSpec {
            title,
            spec_line: "2 IN · 1 OUT · 12T".into(),
            delay_text: "180 ps",
            usage: "Outputs 1 when inputs differ.",
            truth_headers: &["A", "B", "Y"],
            truth_rows: &[&[0, 0, 0], &[0, 1, 1], &[1, 0, 1], &[1, 1, 0]],
        },
        SchematicNodeKind::Primitive(CellKind::Xnor) => PartSpec {
            title,
            spec_line: "2 IN · 1 OUT · 12T".into(),
            delay_text: "180 ps",
            usage: "Outputs 1 when both inputs match.",
            truth_headers: &["A", "B", "Y"],
            truth_rows: &[&[0, 0, 1], &[0, 1, 0], &[1, 0, 0], &[1, 1, 1]],
        },
        SchematicNodeKind::Primitive(CellKind::Mux { .. }) => PartSpec {
            title,
            spec_line: "3 IN · 1 OUT · 10T".into(),
            delay_text: "150 ps",
            usage: "Routes input a (sel=0) or b (sel=1) to y.",
            truth_headers: &["S", "A", "B", "Y"],
            truth_rows: &[&[0, 0, 1, 0], &[0, 1, 0, 1], &[1, 0, 1, 1], &[1, 1, 0, 0]],
        },
        SchematicNodeKind::Primitive(CellKind::Dff { .. }) => PartSpec {
            title,
            spec_line: "D CLK · Q · 20T".into(),
            delay_text: "180 ps",
            usage: "Latches D onto Q on every rising clock edge.",
            truth_headers: &[],
            truth_rows: &[],
        },
        SchematicNodeKind::Primitive(CellKind::Sram { depth, width }) => PartSpec {
            title,
            spec_line: format!("{depth}x{width} SRAM"),
            delay_text: "950 ps",
            usage: "Addressable synchronous static memory bank.",
            truth_headers: &[],
            truth_rows: &[],
        },
        SchematicNodeKind::Primitive(CellKind::Const(v)) => {
            let high = v.to_u128() != Some(0);
            PartSpec {
                title: if high { "VCC" } else { "GND" }.into(),
                spec_line: if high {
                    "RAIL · LOGIC 1"
                } else {
                    "RAIL · LOGIC 0"
                }
                .into(),
                delay_text: "0 ps",
                usage: if high {
                    "Constant logic 1 power rail tie."
                } else {
                    "Constant logic 0 ground rail tie."
                },
                truth_headers: &[],
                truth_rows: &[],
            }
        }
        SchematicNodeKind::ClockSource { .. } => PartSpec {
            title: "CLK".into(),
            spec_line: "OSC · 1 OUT".into(),
            delay_text: "EDGE",
            usage: "Crystal oscillator driving sequential parts.",
            truth_headers: &[],
            truth_rows: &[],
        },
        SchematicNodeKind::Probe { .. } => PartSpec {
            title: "PROBE".into(),
            spec_line: "1 IN · TAP".into(),
            delay_text: "0 ps",
            usage: "Taps any wire for live inspection and waveforms.",
            truth_headers: &[],
            truth_rows: &[],
        },
        SchematicNodeKind::InputPort { width, .. } => PartSpec {
            title: "INPUT".into(),
            spec_line: format!("{width}B SWITCH"),
            delay_text: "0 ps",
            usage: "Interactive input switch port on the board.",
            truth_headers: &[],
            truth_rows: &[],
        },
        SchematicNodeKind::OutputPort { width, .. } => PartSpec {
            title: "OUTPUT".into(),
            spec_line: format!("{width}B LAMP"),
            delay_text: "0 ps",
            usage: "Output annunciator lamp driven by your logic.",
            truth_headers: &[],
            truth_rows: &[],
        },
        SchematicNodeKind::CustomComponent(cref) => PartSpec {
            title: cref.id.0.clone(),
            spec_line: format!("IC · V{}", cref.version),
            delay_text: "250 ps",
            usage: "Packaged DIP module with verified internal netlist.",
            truth_headers: &[],
            truth_rows: &[],
        },
        _ => PartSpec {
            title,
            spec_line: "HARDWARE PART".into(),
            delay_text: "100 ps",
            usage: "Hardware component ready to wire on the board.",
            truth_headers: &[],
            truth_rows: &[],
        },
    }
}

/// Return up to 2 locked progression preview cards for `category` based on currently unlocked kinds.
fn locked_previews_for_category(
    category: PartCategory,
    unlocked: &[SchematicNodeKind],
) -> Vec<LockedPreview> {
    let has_kind = |probe: &SchematicNodeKind| unlocked.iter().any(|k| k == probe);

    let candidates: Vec<LockedPreview> = match category {
        PartCategory::Gates => vec![
            LockedPreview {
                kind: SchematicNodeKind::Primitive(CellKind::Not),
                title: "NOT",
                opens_in: "1.03",
                spec_line: "1 IN · 1 OUT · 2T",
            },
            LockedPreview {
                kind: SchematicNodeKind::Primitive(CellKind::And),
                title: "AND",
                opens_in: "1.04",
                spec_line: "2 IN · 1 OUT · 6T",
            },
            LockedPreview {
                kind: SchematicNodeKind::Primitive(CellKind::Or),
                title: "OR",
                opens_in: "1.04",
                spec_line: "2 IN · 1 OUT · 6T",
            },
            LockedPreview {
                kind: SchematicNodeKind::Primitive(CellKind::Nor),
                title: "NOR",
                opens_in: "1.05",
                spec_line: "2 IN · 1 OUT · 4T",
            },
            LockedPreview {
                kind: SchematicNodeKind::Primitive(CellKind::Xor),
                title: "XOR",
                opens_in: "1.05",
                spec_line: "2 IN · 1 OUT · 12T",
            },
            LockedPreview {
                kind: SchematicNodeKind::Primitive(CellKind::Xnor),
                title: "XNOR",
                opens_in: "1.05",
                spec_line: "2 IN · 1 OUT · 12T",
            },
        ],
        PartCategory::Chips => vec![
            LockedPreview {
                kind: SchematicNodeKind::Primitive(CellKind::Mux { select_bits: 1 }),
                title: "MUX2",
                opens_in: "1.07",
                spec_line: "3 IN · 1 OUT · 10T",
            },
            LockedPreview {
                kind: SchematicNodeKind::CustomComponent(ComponentRef::new("ADD8", 1)),
                title: "ADD8",
                opens_in: "1.10",
                spec_line: "8B ADDER · IC",
            },
            LockedPreview {
                kind: SchematicNodeKind::CustomComponent(ComponentRef::new("ALU8", 1)),
                title: "ALU8",
                opens_in: "2.01",
                spec_line: "8B ALU · IC",
            },
        ],
        PartCategory::Memory => vec![
            LockedPreview {
                kind: SchematicNodeKind::Primitive(CellKind::Dff {
                    async_reset: true,
                    reset_value: LogicVec::zeros(1),
                }),
                title: "DFF",
                opens_in: "2.01",
                spec_line: "D CLK · Q · 20T",
            },
            LockedPreview {
                kind: SchematicNodeKind::CustomComponent(ComponentRef::new("REG8", 1)),
                title: "REG8",
                opens_in: "2.05",
                spec_line: "8B REG · IC",
            },
            LockedPreview {
                kind: SchematicNodeKind::Primitive(CellKind::Sram {
                    depth: 16,
                    width: 8,
                }),
                title: "SRAM",
                opens_in: "2.07",
                spec_line: "16x8 SRAM",
            },
        ],
        PartCategory::Io => vec![
            LockedPreview {
                kind: SchematicNodeKind::Primitive(CellKind::Const(LogicVec::ones(1))),
                title: "VCC",
                opens_in: "1.05",
                spec_line: "RAIL · LOGIC 1",
            },
            LockedPreview {
                kind: SchematicNodeKind::ClockSource { period_ticks: 2 },
                title: "CLK",
                opens_in: "2.01",
                spec_line: "OSC · 1 OUT",
            },
        ],
        PartCategory::Displays => vec![LockedPreview {
            kind: SchematicNodeKind::Probe { label: "P".into() },
            title: "PROBE",
            opens_in: "1.05",
            spec_line: "1 IN · TAP",
        }],
        PartCategory::Custom | PartCategory::Snippets => Vec::new(),
    };

    candidates
        .into_iter()
        .filter(|c| !has_kind(&c.kind))
        .take(2)
        .collect()
}

/// Paint a 24x24 path-drawn category glyph for the left rail (zero circles).
fn render_category_glyph(cat: PartCategory, color_hex: u32) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x = bounds.origin.x.as_f32();
            let y = bounds.origin.y.as_f32();
            let w = bounds.size.width.as_f32();
            let h = bounds.size.height.as_f32();
            let col = rgb(color_hex);

            match cat {
                PartCategory::Io => {
                    // Rocker switch silhouette inside rectangular housing
                    let box_b = Bounds::new(
                        point(px(x + 3.0), px(y + 5.0)),
                        size(px(w - 6.0), px(h - 10.0)),
                    );
                    window.paint_quad(quad(
                        box_b,
                        px(2.0),
                        rgba(0x0000_0000),
                        px(1.6),
                        col,
                        BorderStyle::Solid,
                    ));
                    let paddle = Bounds::new(
                        point(px(x + 6.0), px(y + 8.0)),
                        size(px((w - 12.0) * 0.5), px(h - 16.0)),
                    );
                    window.paint_quad(fill(paddle, col));
                }
                PartCategory::Gates => {
                    // D-shaped logic gate contour + leads
                    let mut p = PathBuilder::stroke(px(1.6));
                    p.move_to(point(px(x + 2.0), px(y + 8.0)));
                    p.line_to(point(px(x + 7.0), px(y + 8.0)));
                    p.move_to(point(px(x + 2.0), px(y + 16.0)));
                    p.line_to(point(px(x + 7.0), px(y + 16.0)));
                    p.move_to(point(px(x + 7.0), px(y + 4.0)));
                    p.line_to(point(px(x + 13.0), px(y + 4.0)));
                    p.line_to(point(px(x + 18.0), px(y + 9.0)));
                    p.line_to(point(px(x + 18.0), px(y + 15.0)));
                    p.line_to(point(px(x + 13.0), px(y + 20.0)));
                    p.line_to(point(px(x + 7.0), px(y + 20.0)));
                    p.line_to(point(px(x + 7.0), px(y + 4.0)));
                    p.move_to(point(px(x + 18.0), px(y + 12.0)));
                    p.line_to(point(px(x + 22.0), px(y + 12.0)));
                    if let Ok(path) = p.build() {
                        window.paint_path(path, col);
                    }
                }
                PartCategory::Chips => {
                    // DIP IC rectangle with 3 pins on each side
                    let body = Bounds::new(
                        point(px(x + 6.0), px(y + 4.0)),
                        size(px(w - 12.0), px(h - 8.0)),
                    );
                    window.paint_quad(quad(
                        body,
                        px(1.5),
                        rgba(0x0000_0000),
                        px(1.6),
                        col,
                        BorderStyle::Solid,
                    ));
                    for row in [7.0_f32, 12.0, 17.0] {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(x + 2.0), px(y + row - 1.0)),
                                size(px(4.0), px(2.0)),
                            ),
                            col,
                        ));
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(x + w - 6.0), px(y + row - 1.0)),
                                size(px(4.0), px(2.0)),
                            ),
                            col,
                        ));
                    }
                }
                PartCategory::Memory => {
                    // Register cell with clock chevron at bottom-left
                    let body = Bounds::new(
                        point(px(x + 4.0), px(y + 4.0)),
                        size(px(w - 8.0), px(h - 8.0)),
                    );
                    window.paint_quad(quad(
                        body,
                        px(1.5),
                        rgba(0x0000_0000),
                        px(1.6),
                        col,
                        BorderStyle::Solid,
                    ));
                    let mut clk = PathBuilder::stroke(px(1.5));
                    clk.move_to(point(px(x + 4.0), px(y + 14.0)));
                    clk.line_to(point(px(x + 9.0), px(y + 16.5)));
                    clk.line_to(point(px(x + 4.0), px(y + 19.0)));
                    clk.move_to(point(px(x + 12.0), px(y + 9.0)));
                    clk.line_to(point(px(x + 17.0), px(y + 9.0)));
                    clk.move_to(point(px(x + 12.0), px(y + 13.0)));
                    clk.line_to(point(px(x + 17.0), px(y + 13.0)));
                    if let Ok(path) = clk.build() {
                        window.paint_path(path, col);
                    }
                }
                PartCategory::Displays => {
                    // 7-segment display frame with 3 horizontal bars
                    let body = Bounds::new(
                        point(px(x + 5.0), px(y + 3.0)),
                        size(px(w - 10.0), px(h - 6.0)),
                    );
                    window.paint_quad(quad(
                        body,
                        px(1.5),
                        rgba(0x0000_0000),
                        px(1.6),
                        col,
                        BorderStyle::Solid,
                    ));
                    for row in [7.0_f32, 11.5, 16.0] {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(x + 8.5), px(y + row)),
                                size(px(w - 17.0), px(2.0)),
                            ),
                            col,
                        ));
                    }
                }
                PartCategory::Custom => {
                    // Chamfered package with inner bar
                    materials::paint_chamfer_rect(
                        window,
                        Bounds::new(
                            point(px(x + 4.0), px(y + 4.0)),
                            size(px(w - 8.0), px(h - 8.0)),
                        ),
                        4.0,
                        rgba(0x0000_0000).into(),
                        Some((1.6, col)),
                    );
                    window.paint_quad(fill(
                        Bounds::new(point(px(x + 9.0), px(y + 11.0)), size(px(6.0), px(2.0))),
                        col,
                    ));
                }
                PartCategory::Snippets => {
                    // Angle brackets `< />`
                    let mut p = PathBuilder::stroke(px(1.6));
                    p.move_to(point(px(x + 9.0), px(y + 6.0)));
                    p.line_to(point(px(x + 4.0), px(y + 12.0)));
                    p.line_to(point(px(x + 9.0), px(y + 18.0)));
                    p.move_to(point(px(x + 15.0), px(y + 6.0)));
                    p.line_to(point(px(x + 20.0), px(y + 12.0)));
                    p.line_to(point(px(x + 15.0), px(y + 18.0)));
                    p.move_to(point(px(x + 13.0), px(y + 5.0)));
                    p.line_to(point(px(x + 11.0), px(y + 19.0)));
                    if let Ok(path) = p.build() {
                        window.paint_path(path, col);
                    }
                }
            }
        },
    )
    .w(px(24.0))
    .h(px(24.0))
    .flex_shrink_0()
    .into_any_element()
}

/// Paint a part inside the 100x60 card illustration well using the real board renderer
/// (`gate_shapes::paint_hardware_node_full`) so the card matches the placed hardware.
fn render_card_illustration(
    kind: SchematicNodeKind,
    label: String,
    node_size: Vec2,
    pins: Vec<VectorPinStub>,
    alpha: f32,
) -> AnyElement {
    let accent = gate_shapes::dock_accent_hex(&kind);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let pad_x = 10.0;
            let pad_y = 8.0;
            let avail_w = (bounds.size.width.as_f32() - pad_x * 2.0).max(20.0);
            let avail_h = (bounds.size.height.as_f32() - pad_y * 2.0).max(20.0);
            let zoom = (avail_w / node_size.x.max(24.0))
                .min(avail_h / node_size.y.max(24.0))
                .clamp(0.38, 0.92);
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
                alpha,
            };
            gate_shapes::paint_hardware_node_full(
                &kind,
                &label,
                "0",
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

/// Build the 240px floating spec tooltip shown after hovering a part card for 400ms.
fn build_part_spec_tooltip(spec: PartSpec, _window: &mut Window, cx: &mut App) -> AnyView {
    struct PartSpecTooltip(PartSpec);
    impl Render for PartSpecTooltip {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let s = &self.0;
            let mut card = materials::panel(Elevation::Floating)
                .v_flex()
                .w(px(244.0))
                .p_3()
                .gap_2()
                .border_color(rgb(theme::STEEL_RIM_HI))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_family(theme::FONT_DISPLAY)
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(theme::T20))
                                .text_color(rgb(theme::INK))
                                .child(s.title.clone()),
                        )
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::AMBER))
                                .child(s.delay_text),
                        ),
                )
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::INK_3))
                        .child(s.spec_line.clone()),
                )
                .child(
                    div()
                        .text_size(px(theme::T13))
                        .line_height(px(18.0))
                        .text_color(rgb(theme::INK))
                        .child(s.usage),
                );

            if !s.truth_headers.is_empty() && !s.truth_rows.is_empty() {
                let mut hdr = div().h_flex().gap(px(4.0));
                for &h in s.truth_headers {
                    hdr = hdr.child(
                        div()
                            .w(px(26.0))
                            .h(px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(theme::FONT_MONO)
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(theme::T11))
                            .text_color(rgb(theme::INK_3))
                            .child(h),
                    );
                }

                let mut tbl = materials::well().v_flex().p_1p5().gap(px(3.0)).child(hdr);
                let out_idx = s.truth_headers.len().saturating_sub(1);
                for &row in s.truth_rows {
                    let mut r = div().h_flex().gap(px(4.0));
                    for (ci, &bit) in row.iter().enumerate() {
                        let lamp_state = if bit == 0 {
                            LampState::Off
                        } else if ci == out_idx {
                            LampState::Green
                        } else {
                            LampState::Amber
                        };
                        r = r.child(materials::annunciator(
                            if bit == 0 { "0" } else { "1" },
                            lamp_state,
                            26.0,
                            18.0,
                        ));
                    }
                    tbl = tbl.child(r);
                }
                card = card.child(tbl);
            }

            card.child(
                div()
                    .pt_1()
                    .border_t_1()
                    .border_color(rgb(theme::STEEL_500))
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .child("Drag onto board · double-click to drop"),
            )
        }
    }
    cx.new(|_| PartSpecTooltip(spec)).into()
}

/// Splice a Verilog snippet cleanly into the active module body right before `endmodule`.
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

/// Collect custom and reference ICs for `PartCategory::Custom`.
fn collect_custom_ics(app: &BitLevelApp) -> Vec<(ComponentRef, String)> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for versions in app.controller.save_bundle.user_components.versions.values() {
        for def in versions {
            if seen.insert(def.component_ref.display_tag()) {
                out.push((def.component_ref.clone(), def.display_name.clone()));
            }
        }
    }
    for def in app.controller.available_components() {
        if seen.insert(def.component_ref.display_tag()) {
            out.push((def.component_ref.clone(), def.display_name.clone()));
        }
    }
    for entry in &app.controller.reference_library {
        if seen.insert(entry.component.component_ref.display_tag()) {
            out.push((
                entry.component.component_ref.clone(),
                entry.component.display_name.clone(),
            ));
        }
    }
    out
}

/// Render the 56px vertical Category Rail.
fn render_category_rail(
    app: &mut BitLevelApp,
    narrow: bool,
    cx: &mut Context<BitLevelApp>,
) -> Stateful<Div> {
    let verilog_mode = app.controller.bench_mode == BenchMode::VerilogHw;
    let categories = [
        PartCategory::Io,
        PartCategory::Gates,
        if verilog_mode {
            PartCategory::Snippets
        } else {
            PartCategory::Chips
        },
        PartCategory::Memory,
        PartCategory::Displays,
        PartCategory::Custom,
    ];

    let mut rail = div()
        .id("parts-category-rail")
        .v_flex()
        .flex_shrink_0()
        .w(px(RAIL_W))
        .h_full()
        .bg(rgb(theme::STEEL_900))
        .border_r_1()
        .border_color(rgb(theme::STEEL_500));

    for (idx, cat) in categories.into_iter().enumerate() {
        let selected = app.parts_category == cat && (app.parts_bay_open || !narrow);
        let btn_id: SharedString = format!("parts-rail-{idx}").into();
        let glyph_col = if selected { theme::AMBER } else { theme::INK_2 };

        rail = rail.child(
            div()
                .id(btn_id)
                .relative()
                .v_flex()
                .items_center()
                .justify_center()
                .gap(px(3.0))
                .w(px(RAIL_W))
                .h(px(56.0))
                .flex_shrink_0()
                .cursor(CursorStyle::Arrow)
                .bg(if selected {
                    rgb(theme::STEEL_950)
                } else {
                    rgb(theme::STEEL_900)
                })
                .border_b_1()
                .border_color(rgb(theme::STEEL_800))
                .hover(move |s| {
                    if selected {
                        s.bg(rgb(theme::STEEL_950))
                    } else {
                        s.bg(rgb(theme::STEEL_800))
                    }
                })
                .when(selected, |el| {
                    // 3px amber vertical bar along the left edge
                    el.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3.0))
                            .bg(rgb(theme::AMBER)),
                    )
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |app, _, _, cx| {
                    if app.parts_category == cat && narrow && app.parts_bay_open {
                        app.parts_bay_open = false;
                    } else {
                        app.parts_category = cat;
                        app.parts_bay_open = true;
                    }
                    cx.notify();
                }))
                .child(render_category_glyph(cat, glyph_col))
                .child(
                    div()
                        .font_family(theme::FONT_DISPLAY)
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(theme::T11))
                        .text_color(if selected {
                            rgb(theme::INK)
                        } else {
                            rgb(theme::INK_3)
                        })
                        .whitespace_nowrap()
                        .child(cat.rail_label()),
                ),
        );
    }

    rail
}

/// Render the 14px vertical collapse latch handle with 3 engraved grip lines and chevron.
fn render_collapse_latch(open: bool, cx: &mut Context<BitLevelApp>) -> Stateful<Div> {
    div()
        .id("parts-bay-latch")
        .v_flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .flex_shrink_0()
        .w(px(LATCH_W))
        .h_full()
        .cursor(CursorStyle::Arrow)
        .bg(rgb(theme::STEEL_800))
        .border_r_1()
        .border_color(rgb(theme::STEEL_500))
        .hover(|s| s.bg(rgb(theme::STEEL_700)))
        .active(|s| s.bg(rgb(theme::STEEL_900)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|app, _, _, cx| {
            app.parts_bay_open = !app.parts_bay_open;
            cx.notify();
        }))
        .child(div().w(px(8.0)).h(px(1.5)).bg(rgb(theme::STEEL_500)))
        .child(div().w(px(8.0)).h(px(1.5)).bg(rgb(theme::STEEL_500)))
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .font_weight(FontWeight::BOLD)
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK_2))
                .child(if open { "◀" } else { "▶" }),
        )
        .child(div().w(px(8.0)).h(px(1.5)).bg(rgb(theme::STEEL_500)))
        .child(div().w(px(8.0)).h(px(1.5)).bg(rgb(theme::STEEL_500)))
}

/// Render the 240px Hardware Bay Panel (header, 2-column 104x116 card grid, locked previews, screws).
fn render_bay_panel(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
    is_flyout: bool,
) -> AnyElement {
    let ui_state = schematic_canvas::ui_state(window, cx);
    let dock_bounds_cell = ui_state.read(cx).dock_bounds.clone();
    let canvas_focus = ui_state.read(cx).canvas_focus.clone();

    let category = app.parts_category;
    let editable = app.controller.board_is_editable();
    let unlocked_all = app.controller.unlocked_dock_kinds();
    let lib = app.controller.build_component_library();

    // Compute remaining par gate budget if the active level specifies a par gate count
    let placed_gates = app.controller.cell_metrics.gate_count;
    let par_gates = app
        .controller
        .active_level()
        .and_then(|l| l.medals.par_gates)
        .filter(|&g| g > 0 && g < 10_000);

    let mut cards: Vec<AnyElement> = Vec::new();
    let item_count: usize;

    if category == PartCategory::Snippets {
        item_count = VERILOG_SNIPPETS.len();
        for snip in VERILOG_SNIPPETS {
            let snip_code = snip.code;
            let snip_title = snip.title;
            let tooltip_spec = PartSpec {
                title: snip.title.into(),
                spec_line: snip.meta.into(),
                delay_text: "VERILOG",
                usage: snip.usage,
                truth_headers: &[],
                truth_rows: &[],
            };

            let card = materials::panel(Elevation::Raised)
                .id(snip.id)
                .v_flex()
                .justify_between()
                .w(px(104.0))
                .h(px(116.0))
                .p(px(5.0))
                .cursor(CursorStyle::Arrow)
                .border_color(rgb(theme::STEEL_500))
                .hover(|s| s.bg(rgb(theme::STEEL_600)).border_color(rgb(theme::AMBER)))
                .active(|s| s.bg(rgb(theme::STEEL_900)))
                .tooltip(move |window, cx| {
                    build_part_spec_tooltip(tooltip_spec.clone(), window, cx)
                })
                .tooltip_show_delay(Duration::from_millis(400))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |app, _, window, cx| {
                    let current = app.verilog_editor.read(cx).value().to_string();
                    let updated = splice_verilog_snippet(&current, snip_code);
                    app.verilog_editor
                        .update(cx, |ed, cx| ed.set_value(updated.clone(), window, cx));
                    app.controller.set_code_for_tab(EditorTab::Verilog, updated);
                    app.controller.compile_code();
                    app.set_status(
                        format!("Inserted {snip_title} into Verilog module."),
                        false,
                        cx,
                    );
                }))
                .child(
                    materials::well()
                        .w_full()
                        .h(px(62.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(render_category_glyph(PartCategory::Snippets, theme::AMBER)),
                )
                .child(
                    div()
                        .v_flex()
                        .gap(px(1.0))
                        .child(
                            div()
                                .font_family(theme::FONT_DISPLAY)
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(theme::T15))
                                .text_color(rgb(theme::INK))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .child(snip.title),
                        )
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::INK_3))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .child(snip.meta),
                        ),
                );
            cards.push(card.into_any_element());
        }
    } else {
        let mut active_kinds: Vec<SchematicNodeKind> = if category == PartCategory::Custom {
            collect_custom_ics(app)
                .into_iter()
                .map(|(cref, _)| SchematicNodeKind::CustomComponent(cref))
                .collect()
        } else {
            unlocked_all
                .iter()
                .filter(|k| category_for_kind(k) == category)
                .cloned()
                .collect()
        };

        // Ensure level 1.01 always has NAND visible in Gates even if a custom test overrides dock
        if category == PartCategory::Gates && active_kinds.is_empty() {
            active_kinds.push(SchematicNodeKind::Primitive(CellKind::Nand));
        }

        item_count = active_kinds.len();

        for (idx, kind) in active_kinds.into_iter().enumerate() {
            let spec = spec_for_kind(&kind);
            let card_id: SharedString = format!("part-card-{idx}-{}", spec.title).into();
            let (node_size, pin_layouts) = controller::default_geometry_for_kind(&kind, &lib);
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

            let is_active_drag = app
                .dock_drag
                .as_ref()
                .is_some_and(|d| d.kind == kind && d.is_dragging);

            let (budget_text, budget_amber) = if matches!(category, PartCategory::Gates) {
                if let Some(par) = par_gates {
                    let rem = par.saturating_sub(placed_gates);
                    (format!("×{rem}"), rem <= 1)
                } else {
                    ("×∞".to_string(), false)
                }
            } else {
                ("×∞".to_string(), false)
            };

            let kind_drag = kind.clone();
            let label_drag: SharedString = spec.title.clone().into();
            let focus_clone = canvas_focus.clone();
            let tooltip_spec = spec.clone();

            let card = materials::panel(if is_active_drag {
                Elevation::Recessed
            } else {
                Elevation::Raised
            })
            .id(card_id)
            .relative()
            .v_flex()
            .justify_between()
            .w(px(104.0))
            .h(px(116.0))
            .p(px(5.0))
            .cursor(CursorStyle::Arrow)
            .opacity(if is_active_drag {
                0.40
            } else if editable {
                1.0
            } else {
                0.55
            })
            .border_color(if is_active_drag {
                rgb(theme::AMBER)
            } else {
                rgb(theme::STEEL_500)
            })
            .hover(|s| s.bg(rgb(theme::STEEL_600)).border_color(rgb(theme::INK_3)))
            .active(|s| s.bg(rgb(theme::STEEL_900)))
            .tooltip(move |window, cx| build_part_spec_tooltip(tooltip_spec.clone(), window, cx))
            .tooltip_show_delay(Duration::from_millis(400))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if !app.controller.board_is_editable() {
                        app.set_status("In Verilog mode the board follows your code.", true, cx);
                        return;
                    }
                    window.focus(&focus_clone, cx);
                    if ev.click_count >= 2 {
                        app.dock_drag = None;
                        let center = Vec2::new(288.0, 176.0);
                        app.controller.place_component_at(kind_drag.clone(), center);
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
            // Recessed illustration well (real hardware painter + top-right budget tag)
            .child(
                materials::well()
                    .relative()
                    .w_full()
                    .h(px(62.0))
                    .overflow_hidden()
                    .child(render_card_illustration(
                        kind,
                        spec.title.clone(),
                        node_size,
                        pins,
                        1.0,
                    ))
                    .child(
                        div()
                            .absolute()
                            .top(px(3.0))
                            .right(px(3.0))
                            .px(px(4.0))
                            .py(px(1.0))
                            .rounded(px(2.0))
                            .bg(rgb(theme::STEEL_950))
                            .border_1()
                            .border_color(if budget_amber {
                                rgb(theme::AMBER)
                            } else {
                                rgb(theme::STEEL_500)
                            })
                            .font_family(theme::FONT_MONO)
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(theme::T11))
                            .text_color(if budget_amber {
                                rgb(theme::AMBER)
                            } else {
                                rgb(theme::INK_3)
                            })
                            .whitespace_nowrap()
                            .child(budget_text),
                    ),
            )
            // Part title + spec line
            .child(
                div()
                    .v_flex()
                    .gap(px(1.0))
                    .child(
                        div()
                            .font_family(theme::FONT_DISPLAY)
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(theme::T15))
                            .line_height(px(17.0))
                            .text_color(rgb(theme::INK))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(spec.title),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .line_height(px(13.0))
                            .text_color(rgb(theme::INK_3))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(spec.spec_line),
                    ),
            );

            cards.push(card.into_any_element());
        }

        // Locked future-part preview cards at the end of the grid
        let locked = locked_previews_for_category(category, &unlocked_all);
        for (lidx, prev) in locked.into_iter().enumerate() {
            let (node_size, pin_layouts) = controller::default_geometry_for_kind(&prev.kind, &lib);
            let pins: Vec<VectorPinStub> = pin_layouts
                .into_iter()
                .map(|p| VectorPinStub {
                    name: p.name,
                    dir: p.dir,
                    offset: p.offset,
                    color_hex: theme::STEEL_500,
                })
                .collect();
            let lock_id: SharedString = format!("part-locked-{lidx}-{}", prev.title).into();
            let card = materials::panel(Elevation::Recessed)
                .id(lock_id)
                .v_flex()
                .justify_between()
                .w(px(104.0))
                .h(px(116.0))
                .p(px(5.0))
                .border_color(rgb(theme::STEEL_600))
                .child(
                    materials::well()
                        .relative()
                        .w_full()
                        .h(px(62.0))
                        .overflow_hidden()
                        .child(render_card_illustration(
                            prev.kind,
                            prev.title.into(),
                            node_size,
                            pins,
                            0.22,
                        ))
                        .child(
                            div()
                                .absolute()
                                .bottom(px(3.0))
                                .left(px(3.0))
                                .right(px(3.0))
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(2.0))
                                .bg(rgb(theme::STEEL_950))
                                .border_1()
                                .border_color(rgb(theme::STEEL_500))
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(theme::FONT_MONO)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::INK_3))
                                .whitespace_nowrap()
                                .child(format!("OPENS IN {}", prev.opens_in)),
                        ),
                )
                .child(
                    div()
                        .v_flex()
                        .gap(px(1.0))
                        .child(
                            div()
                                .font_family(theme::FONT_DISPLAY)
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(theme::T15))
                                .text_color(rgb(theme::INK_3))
                                .whitespace_nowrap()
                                .child(prev.title),
                        )
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::STEEL_RIM_HI))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .child(prev.spec_line),
                        ),
                );
            cards.push(card.into_any_element());
        }
    }

    // 2-column grid of 104x116 cards (12px padding, 8px gap -> 104 + 8 + 104 + 24 = 240px)
    let mut grid = div()
        .id("parts-bay-grid")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(12.0))
        .v_flex()
        .gap(px(8.0));

    if cards.is_empty() {
        grid = grid.child(
            materials::well()
                .p_3()
                .text_size(px(theme::T13))
                .text_color(rgb(theme::INK_3))
                .child("No parts in this bay yet. Clear missions or package an IC to add parts."),
        );
    } else {
        let mut iter = cards.into_iter();
        while let Some(first) = iter.next() {
            let mut row = div().h_flex().gap(px(8.0)).child(first);
            if let Some(second) = iter.next() {
                row = row.child(second);
            }
            grid = grid.child(row);
        }
    }

    let count_label = if category == PartCategory::Snippets {
        format!("{item_count} SNIPPETS")
    } else if item_count == 1 {
        "1 PART".to_string()
    } else {
        format!("{item_count} PARTS")
    };

    // Track bay screen bounds so dropping a dragged card back over the bay cancels cleanly
    let bounds_and_screws = canvas(
        move |bounds, _, _| {
            dock_bounds_cell.set(bounds);
        },
        |bounds, _, window, _| {
            let inset = 8.0;
            let x0 = bounds.origin.x.as_f32() + inset;
            let y0 = bounds.origin.y.as_f32() + inset;
            let x1 = bounds.origin.x.as_f32() + bounds.size.width.as_f32() - inset;
            let y1 = bounds.origin.y.as_f32() + bounds.size.height.as_f32() - inset;
            for (sx, sy) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
                materials::paint_hex_screw(window, point(px(sx), px(sy)), 7.0);
            }
        },
    )
    .absolute()
    .inset_0();

    materials::panel(if is_flyout {
        Elevation::Floating
    } else {
        Elevation::Raised
    })
    .id("parts-bay-panel")
    .relative()
    .v_flex()
    .flex_shrink_0()
    .w(px(BAY_W))
    .h_full()
    .rounded(px(0.0))
    .border_0()
    .border_r_1()
    .border_color(rgb(theme::STEEL_500))
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    .child(bounds_and_screws)
    // Header strip (36px)
    .child(
        div()
            .h_flex()
            .items_center()
            .justify_between()
            .h(px(36.0))
            .px_4()
            .bg(rgb(theme::STEEL_800))
            .border_b_1()
            .border_color(rgb(theme::STEEL_500))
            .child(
                div()
                    .font_family(theme::FONT_DISPLAY)
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(theme::T20))
                    .text_color(rgb(theme::INK))
                    .whitespace_nowrap()
                    .child(category.header_title()),
            )
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .whitespace_nowrap()
                    .child(count_label),
            ),
    )
    .when(!editable && category != PartCategory::Snippets, |bay| {
        bay.child(
            materials::hazard_bar("VERILOG MODE · USE CODE TAB")
                .border_0()
                .border_b_1()
                .border_color(rgb(theme::AMBER)),
        )
    })
    .child(grid)
    .into_any_element()
}

/// Render the docked left parts bay column: 56px rail, inline 240px bay when open on wide windows,
/// and 14px collapse latch. Below 1180px window width the bay collapses to the rail and mounts via
/// [`render_flyout`] over the board.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let narrow = window.viewport_size().width.as_f32() < FLYOUT_BREAKPOINT_PX;
    let show_inline = !narrow && app.parts_bay_open;

    let mut shell = div()
        .id("parts-bay")
        .h_flex()
        .flex_shrink_0()
        .h_full()
        .child(render_category_rail(app, narrow, cx));

    if show_inline {
        shell = shell.child(render_bay_panel(app, window, cx, false));
    }

    shell
        .child(render_collapse_latch(app.parts_bay_open, cx))
        .into_any_element()
}

/// Render the floating flyout bay panel when the window is narrower than 1180px and the bay is open.
pub fn render_flyout(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    let narrow = window.viewport_size().width.as_f32() < FLYOUT_BREAKPOINT_PX;
    if !narrow || !app.parts_bay_open {
        return None;
    }
    Some(
        div()
            .id("parts-bay-flyout")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(RAIL_W + LATCH_W))
            .shadow(vec![BoxShadow {
                inset: false,
                color: theme::rgba_hex(theme::SHADOW_INK, 0.70).into(),
                offset: point(px(6.0), px(0.0)),
                blur_radius: px(20.0),
                spread_radius: px(0.0),
            }])
            .child(render_bay_panel(app, window, cx, true))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn part_category_classification_and_shortcuts() {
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
            category_for_kind(&SchematicNodeKind::ClockSource { period_ticks: 2 }),
            PartCategory::Io
        );
        assert_eq!(
            PartCategory::from_shortcut_slot(3, false),
            Some(PartCategory::Chips)
        );
        assert_eq!(
            PartCategory::from_shortcut_slot(3, true),
            Some(PartCategory::Snippets)
        );
    }

    #[::core::prelude::v1::test]
    fn verilog_snippet_splices_before_endmodule() {
        let src = "module top(input a, input b, output y);\nendmodule\n";
        let out = splice_verilog_snippet(src, "  assign y = ~(a & b);");
        assert!(out.contains("assign y = ~(a & b);\nendmodule"));
    }

    #[::core::prelude::v1::test]
    fn locked_previews_hide_already_unlocked_parts() {
        let unlocked = vec![
            SchematicNodeKind::Primitive(CellKind::Nand),
            SchematicNodeKind::Primitive(CellKind::Not),
        ];
        let previews = locked_previews_for_category(PartCategory::Gates, &unlocked);
        assert_eq!(previews.len(), 2);
        assert_eq!(previews[0].title, "AND");
        assert_eq!(previews[1].title, "OR");
    }
}
