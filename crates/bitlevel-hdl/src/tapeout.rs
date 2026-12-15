//! Tiny Tapeout IHP 130nm ASIC bundle exporter.
//!
//! Generates a complete, submission-ready Tiny Tapeout package from any synthesized [`Netlist`]:
//! - `tt_um_bitlevel_asic.v`: Standard Tiny Tapeout top-level wrapper (`ui_in`, `uo_out`,
//!   `uio_in`, `uio_out`, `uio_oe`, `ena`, `clk`, `rst_n`) + synthesized user module
//! - `test.py`: Ready-to-run `cocotb` verification testbench
//! - `info.yaml`: Strictly sanitized Tiny Tapeout v6 metadata (zero PII)

use crate::emit::{emit_verilog_from_netlist, sanitize_ident};
use bitlevel_core::{
    CellMetrics, Diagnostic, Netlist, NetlistHash, PortDir, SourceKind, TINY_TAPEOUT_CELL_BUDGET,
};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

/// Configuration for exporting a Tiny Tapeout IHP 130nm ASIC bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TinyTapeoutConfig {
    /// Top-level Verilog module name (must begin with `tt_um_`).
    pub top_module: String,
    /// Short project title for `info.yaml`.
    pub title: String,
    /// Public handle for `info.yaml` (sanitized; never include real names/emails).
    pub author: String,
    /// Short project description for `info.yaml`.
    pub description: String,
    /// Target ASIC clock frequency in Hz (default 50 MHz).
    pub clock_hz: u32,
    /// Optional explicit tile size (`"1x1"`, `"1x2"`, `"2x2"`, `"4x2"`, `"4x4"`, `"8x4"`).
    /// When `None`, auto-selected from [`CellMetrics::standard_cells`].
    pub tiles: Option<String>,
}

impl Default for TinyTapeoutConfig {
    fn default() -> Self {
        Self {
            top_module: "tt_um_bitlevel_asic".into(),
            title: "BitLevel Synthesized ASIC".into(),
            author: "bitlevel_builder".into(),
            description: "Synthesizable digital logic ASIC designed in BitLevel".into(),
            clock_hz: 50_000_000,
            tiles: None,
        }
    }
}

/// Pin-by-pin mapping onto the 24 Tiny Tapeout user I/O pins.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TinyTapeoutPinMap {
    pub ui: [String; 8],
    pub uo: [String; 8],
    pub uio: [String; 8],
}

/// Complete exported Tiny Tapeout IHP 130nm ASIC bundle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinyTapeoutBundle {
    pub verilog_filename: String,
    pub verilog_source: String,
    pub testbench_filename: String,
    pub testbench_source: String,
    pub info_yaml_filename: String,
    pub info_yaml_source: String,
    pub tiles: String,
    pub pin_map: TinyTapeoutPinMap,
    pub metrics: CellMetrics,
    pub netlist_hash: NetlistHash,
    pub warnings: Vec<Diagnostic>,
}

/// Export a canonical [`Netlist`] as a complete Tiny Tapeout IHP 130nm bundle.
pub fn export_tiny_tapeout_bundle(
    netlist: &Netlist,
    config: &TinyTapeoutConfig,
) -> TinyTapeoutBundle {
    let metrics = CellMetrics::estimate_from_netlist(netlist);
    let netlist_hash = netlist.structural_hash();
    let mut warnings = Vec::new();

    if !metrics.fits_budget() {
        warnings.push(
            Diagnostic::warning(
                SourceKind::Verilog,
                "TT-W001",
                format!(
                    "Design uses {} standard cells, exceeding the Tiny Tapeout 8x4 ceiling of {} cells",
                    metrics.standard_cells, TINY_TAPEOUT_CELL_BUDGET
                ),
            )
            .with_hint("Reduce register/LUT footprint or optimize arithmetic width to fit within 32,000 standard cells."),
        );
    }

    let raw_top = sanitize_ident(&config.top_module);
    let top_module = if raw_top.starts_with("tt_um_") {
        raw_top
    } else {
        format!("tt_um_{raw_top}")
    };

    let tiles = config
        .tiles
        .clone()
        .unwrap_or_else(|| choose_tile_footprint(metrics.standard_cells).to_string());

    // Emit user inner module with a guaranteed distinct name
    let mut inner_netlist = netlist.clone();
    let mut inner_mod_name = sanitize_ident(if netlist.module_name.is_empty() {
        "bitlevel_core_design"
    } else {
        &netlist.module_name
    });
    if inner_mod_name == top_module {
        inner_mod_name = format!("{inner_mod_name}_core");
    }
    inner_netlist.module_name = inner_mod_name.clone();
    let inner_verilog = emit_verilog_from_netlist(&inner_netlist);

    let mut pin_map = TinyTapeoutPinMap::default();
    let mut ui_used = 0usize;
    let mut uo_used = 0usize;
    let mut uio_used = 0usize;
    let mut uio_oe_bits = [false; 8];
    let mut uio_out_exprs: [Option<String>; 8] = Default::default();
    let mut uo_out_exprs: [Option<String>; 8] = Default::default();

    let mut wrapper_wires = Vec::new();
    let mut wrapper_assigns = Vec::new();
    let mut port_bindings = Vec::new();

    // Detect if the user module already uses the native Tiny Tapeout pinout
    let is_native_tt = has_native_tt_ports(netlist);

    if is_native_tt {
        for i in 0..8 {
            pin_map.ui[i] = format!("ui_in[{i}]");
            pin_map.uo[i] = format!("uo_out[{i}]");
            pin_map.uio[i] = format!("uio[{i}]");
        }
        for p in &netlist.ports {
            let pname = sanitize_ident(&p.name);
            port_bindings.push(format!(".{pname}({pname})"));
        }
    } else {
        for p in &netlist.ports {
            let pname = sanitize_ident(&p.name);
            let lower = pname.to_ascii_lowercase();

            // Bind standard clock & reset pins automatically
            if p.dir == PortDir::Input && p.width == 1 && matches!(lower.as_str(), "clk" | "clock")
            {
                port_bindings.push(format!(".{pname}(clk)"));
                continue;
            }
            if p.dir == PortDir::Input
                && p.width == 1
                && matches!(lower.as_str(), "rst_n" | "reset_n" | "nreset")
            {
                port_bindings.push(format!(".{pname}(rst_n)"));
                continue;
            }
            if p.dir == PortDir::Input
                && p.width == 1
                && matches!(lower.as_str(), "rst" | "reset")
            {
                let rst_hi = format!("_tt_rst_{pname}");
                wrapper_wires.push(format!("    wire {rst_hi} = ~rst_n;"));
                port_bindings.push(format!(".{pname}({rst_hi})"));
                continue;
            }
            if p.dir == PortDir::Input && p.width == 1 && lower == "ena" {
                port_bindings.push(format!(".{pname}(ena)"));
                continue;
            }

            let w = p.width.max(1);
            let wire_name = format!("_tt_sig_{pname}");
            if w == 1 {
                wrapper_wires.push(format!("    wire {wire_name};"));
            } else {
                wrapper_wires.push(format!("    wire [{}:0] {wire_name};", w - 1));
            }
            port_bindings.push(format!(".{pname}({wire_name})"));

            match p.dir {
                PortDir::Input => {
                    let mut bit_sources = Vec::with_capacity(w);
                    for bit in 0..w {
                        let label = if w == 1 {
                            pname.clone()
                        } else {
                            format!("{pname}[{bit}]")
                        };
                        if ui_used < 8 {
                            pin_map.ui[ui_used] = label;
                            bit_sources.push(format!("ui_in[{ui_used}]"));
                            ui_used += 1;
                        } else if uio_used < 8 {
                            pin_map.uio[uio_used] = label;
                            uio_oe_bits[uio_used] = false;
                            bit_sources.push(format!("uio_in[{uio_used}]"));
                            uio_used += 1;
                        } else {
                            bit_sources.push("1'b0".into());
                            warnings.push(
                                Diagnostic::warning(
                                    SourceKind::Verilog,
                                    "TT-W002",
                                    format!("Input bit `{label}` exceeded Tiny Tapeout pin capacity and was tied to 1'b0"),
                                )
                                .with_hint("Tiny Tapeout provides 8 dedicated inputs (`ui_in`) and 8 bidirectional pins (`uio`)."),
                            );
                        }
                    }
                    bit_sources.reverse(); // MSB-first
                    if w == 1 {
                        wrapper_assigns
                            .push(format!("    assign {wire_name} = {};", bit_sources[0]));
                    } else {
                        wrapper_assigns.push(format!(
                            "    assign {wire_name} = {{{}}};",
                            bit_sources.join(", ")
                        ));
                    }
                }
                PortDir::Output => {
                    for bit in 0..w {
                        let label = if w == 1 {
                            pname.clone()
                        } else {
                            format!("{pname}[{bit}]")
                        };
                        let src_expr = if w == 1 {
                            wire_name.clone()
                        } else {
                            format!("{wire_name}[{bit}]")
                        };
                        if uo_used < 8 {
                            pin_map.uo[uo_used] = label;
                            uo_out_exprs[uo_used] = Some(src_expr);
                            uo_used += 1;
                        } else if uio_used < 8 {
                            pin_map.uio[uio_used] = label;
                            uio_oe_bits[uio_used] = true;
                            uio_out_exprs[uio_used] = Some(src_expr);
                            uio_used += 1;
                        } else {
                            warnings.push(
                                Diagnostic::warning(
                                    SourceKind::Verilog,
                                    "TT-W003",
                                    format!("Output bit `{label}` exceeded Tiny Tapeout pin capacity and was left unconnected"),
                                )
                                .with_hint("Tiny Tapeout provides 8 dedicated outputs (`uo_out`) and 8 bidirectional pins (`uio`)."),
                            );
                        }
                    }
                }
                PortDir::InOut => {
                    for bit in 0..w {
                        let label = if w == 1 {
                            pname.clone()
                        } else {
                            format!("{pname}[{bit}]")
                        };
                        if uio_used < 8 {
                            pin_map.uio[uio_used] = label;
                            uio_oe_bits[uio_used] = true;
                            let src_expr = if w == 1 {
                                wire_name.clone()
                            } else {
                                format!("{wire_name}[{bit}]")
                            };
                            uio_out_exprs[uio_used] = Some(src_expr);
                            uio_used += 1;
                        } else {
                            warnings.push(
                                Diagnostic::warning(
                                    SourceKind::Verilog,
                                    "TT-W003",
                                    format!("InOut bit `{label}` exceeded Tiny Tapeout `uio` pin capacity"),
                                ),
                            );
                        }
                    }
                }
            }
        }
    }

    // Build top-level wrapper Verilog
    let mut verilog = String::new();
    let _ = writeln!(verilog, "`default_nettype none");
    let _ = writeln!(verilog);
    let _ = writeln!(
        verilog,
        "// ============================================================================"
    );
    let _ = writeln!(
        verilog,
        "// Tiny Tapeout IHP 130nm ASIC Wrapper (Generated by BitLevel)"
    );
    let _ = writeln!(
        verilog,
        "// Top Module: {top_module} | Tiles: {tiles} | StdCells: {} / {}",
        metrics.standard_cells, metrics.budget_limit
    );
    let _ = writeln!(verilog, "// Hardware Structural Hash: {netlist_hash}");
    let _ = writeln!(
        verilog,
        "// ============================================================================"
    );
    let _ = writeln!(verilog);
    let _ = writeln!(verilog, "module {top_module} (");
    let _ = writeln!(verilog, "    input  wire [7:0] ui_in,    // Dedicated inputs");
    let _ = writeln!(verilog, "    output wire [7:0] uo_out,   // Dedicated outputs");
    let _ = writeln!(verilog, "    input  wire [7:0] uio_in,   // IOs: Input path");
    let _ = writeln!(verilog, "    output wire [7:0] uio_out,  // IOs: Output path");
    let _ = writeln!(
        verilog,
        "    output wire [7:0] uio_oe,   // IOs: Enable path (active high: 0=input, 1=output)"
    );
    let _ = writeln!(
        verilog,
        "    input  wire       ena,      // Always 1 when the design is powered"
    );
    let _ = writeln!(verilog, "    input  wire       clk,      // Clock");
    let _ = writeln!(
        verilog,
        "    input  wire       rst_n     // Active-low reset"
    );
    let _ = writeln!(verilog, ");");
    let _ = writeln!(verilog);

    for w in &wrapper_wires {
        let _ = writeln!(verilog, "{w}");
    }
    if !wrapper_wires.is_empty() {
        let _ = writeln!(verilog);
    }

    for a in &wrapper_assigns {
        let _ = writeln!(verilog, "{a}");
    }

    if !is_native_tt {
        // Drive uo_out[7:0], uio_out[7:0], and uio_oe[7:0]
        let uo_parts: Vec<String> = (0..8)
            .rev()
            .map(|i| uo_out_exprs[i].clone().unwrap_or_else(|| "1'b0".into()))
            .collect();
        let uio_parts: Vec<String> = (0..8)
            .rev()
            .map(|i| uio_out_exprs[i].clone().unwrap_or_else(|| "1'b0".into()))
            .collect();
        let oe_bits: String = (0..8)
            .rev()
            .map(|i| if uio_oe_bits[i] { '1' } else { '0' })
            .collect();
        let _ = writeln!(verilog, "    assign uo_out  = {{{}}};", uo_parts.join(", "));
        let _ = writeln!(verilog, "    assign uio_out = {{{}}};", uio_parts.join(", "));
        let _ = writeln!(verilog, "    assign uio_oe  = 8'b{oe_bits};");
        let _ = writeln!(verilog);
    }

    // Instantiate inner synthesized module
    let _ = writeln!(
        verilog,
        "    {inner_mod_name} u_design ({});",
        port_bindings.join(", ")
    );
    let _ = writeln!(verilog);
    let _ = writeln!(
        verilog,
        "    // Tie off unused signals to keep synthesis/lint clean"
    );
    let _ = writeln!(
        verilog,
        "    wire _unused = &{{ena, ui_in, uio_in, 1'b0}};"
    );
    let _ = writeln!(verilog);
    let _ = writeln!(verilog, "endmodule");
    let _ = writeln!(verilog);
    verilog.push_str(&inner_verilog);

    // Build cocotb `test.py`
    let verilog_filename = format!("{top_module}.v");
    let testbench_source = generate_cocotb_testbench(&top_module, config.clock_hz, &pin_map);
    let info_yaml_source = generate_info_yaml(
        config,
        &top_module,
        &verilog_filename,
        &tiles,
        &pin_map,
    );

    TinyTapeoutBundle {
        verilog_filename,
        verilog_source: verilog,
        testbench_filename: "test.py".into(),
        testbench_source,
        info_yaml_filename: "info.yaml".into(),
        info_yaml_source,
        tiles,
        pin_map,
        metrics,
        netlist_hash,
        warnings,
    }
}

fn has_native_tt_ports(netlist: &Netlist) -> bool {
    const REQUIRED: &[&str] = &[
        "ui_in", "uo_out", "uio_in", "uio_out", "uio_oe", "ena", "clk", "rst_n",
    ];
    REQUIRED
        .iter()
        .all(|req| netlist.ports.iter().any(|p| p.name == *req))
}

fn choose_tile_footprint(standard_cells: u32) -> &'static str {
    match standard_cells {
        0..=1_000 => "1x1",
        1_001..=2_000 => "1x2",
        2_001..=4_000 => "2x2",
        4_001..=8_000 => "4x2",
        8_001..=16_000 => "4x4",
        _ => "8x4",
    }
}

fn generate_cocotb_testbench(
    top_module: &str,
    clock_hz: u32,
    pin_map: &TinyTapeoutPinMap,
) -> String {
    let period_ns = if clock_hz == 0 {
        20
    } else {
        (1_000_000_000u64 / clock_hz as u64).max(2)
    };
    let mut py = String::new();
    let _ = writeln!(py, "# Cocotb testbench for Tiny Tapeout IHP 130nm project `{top_module}`");
    let _ = writeln!(py, "# Generated by BitLevel");
    let _ = writeln!(py);
    let _ = writeln!(py, "import cocotb");
    let _ = writeln!(py, "from cocotb.clock import Clock");
    let _ = writeln!(py, "from cocotb.triggers import ClockCycles");
    let _ = writeln!(py);
    let _ = writeln!(py);
    let _ = writeln!(py, "@cocotb.test()");
    let _ = writeln!(py, "async def test_project(dut):");
    let _ = writeln!(py, "    dut._log.info(\"Starting {top_module} smoke test\")");
    let _ = writeln!(py);
    let _ = writeln!(py, "    clock = Clock(dut.clk, {period_ns}, units=\"ns\")");
    let _ = writeln!(py, "    cocotb.start_soon(clock.start())");
    let _ = writeln!(py);
    let _ = writeln!(py, "    # Reset sequence");
    let _ = writeln!(py, "    dut.ena.value = 1");
    let _ = writeln!(py, "    dut.ui_in.value = 0");
    let _ = writeln!(py, "    dut.uio_in.value = 0");
    let _ = writeln!(py, "    dut.rst_n.value = 0");
    let _ = writeln!(py, "    await ClockCycles(dut.clk, 5)");
    let _ = writeln!(py, "    dut.rst_n.value = 1");
    let _ = writeln!(py, "    await ClockCycles(dut.clk, 2)");
    let _ = writeln!(py);
    let _ = writeln!(py, "    # Verify outputs are driven without X/Z contention");
    let _ = writeln!(py, "    assert dut.uo_out.value.is_resolvable, \"uo_out contains X/Z after reset\"");
    let _ = writeln!(py, "    assert dut.uio_oe.value.is_resolvable, \"uio_oe contains X/Z after reset\"");
    let _ = writeln!(py);
    let _ = writeln!(py, "    # Exercise input stimulus patterns");
    let active_inputs: Vec<_> = pin_map.ui.iter().filter(|s| !s.is_empty()).collect();
    if !active_inputs.is_empty() {
        let _ = writeln!(
            py,
            "    # Mapped ui_in signals: {}",
            active_inputs
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let _ = writeln!(py, "    for pattern in (0x00, 0x01, 0x55, 0xAA, 0xFF):");
    let _ = writeln!(py, "        dut.ui_in.value = pattern");
    let _ = writeln!(py, "        await ClockCycles(dut.clk, 2)");
    let _ = writeln!(py, "        assert dut.uo_out.value.is_resolvable");
    py
}

fn generate_info_yaml(
    config: &TinyTapeoutConfig,
    top_module: &str,
    verilog_filename: &str,
    tiles: &str,
    pin_map: &TinyTapeoutPinMap,
) -> String {
    let title = sanitize_yaml_field(&config.title, "BitLevel ASIC");
    let author = sanitize_yaml_field(&config.author, "bitlevel_builder");
    let description = sanitize_yaml_field(
        &config.description,
        "Synthesizable digital logic ASIC designed in BitLevel",
    );

    let mut yaml = String::new();
    let _ = writeln!(yaml, "# Tiny Tapeout project metadata (IHP 130nm)");
    let _ = writeln!(yaml, "project:");
    let _ = writeln!(yaml, "  title: \"{title}\"");
    let _ = writeln!(yaml, "  author: \"{author}\"");
    let _ = writeln!(yaml, "  description: \"{description}\"");
    let _ = writeln!(yaml, "  language: \"Verilog\"");
    let _ = writeln!(yaml, "  clock_hz: {}", config.clock_hz);
    let _ = writeln!(yaml, "  tiles: \"{tiles}\"");
    let _ = writeln!(yaml, "  top_module: \"{top_module}\"");
    let _ = writeln!(yaml, "  source_files:");
    let _ = writeln!(yaml, "    - \"{verilog_filename}\"");
    let _ = writeln!(yaml);
    let _ = writeln!(yaml, "pinout:");
    for (i, name) in pin_map.ui.iter().enumerate() {
        let _ = writeln!(yaml, "  ui[{i}]: \"{}\"", sanitize_yaml_field(name, ""));
    }
    for (i, name) in pin_map.uo.iter().enumerate() {
        let _ = writeln!(yaml, "  uo[{i}]: \"{}\"", sanitize_yaml_field(name, ""));
    }
    for (i, name) in pin_map.uio.iter().enumerate() {
        let _ = writeln!(yaml, "  uio[{i}]: \"{}\"", sanitize_yaml_field(name, ""));
    }
    let _ = writeln!(yaml);
    let _ = writeln!(yaml, "yaml_version: 6");
    yaml
}

/// Strictly sanitize user-supplied YAML metadata fields to prevent YAML injection and PII leaks
/// (redacts email-like tokens, filesystem paths, control characters, and quotes).
fn sanitize_yaml_field(raw: &str, fallback: &str) -> String {
    let mut cleaned_tokens = Vec::new();
    for token in raw.split_whitespace() {
        // Strip email addresses or local home paths
        if token.contains('@')
            || token.starts_with('/')
            || token.starts_with("~/")
            || token.contains(":\\")
        {
            continue;
        }
        let safe: String = token
            .chars()
            .filter(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '`' | '$'))
            .collect();
        if !safe.is_empty() {
            cleaned_tokens.push(safe);
        }
    }
    let joined = cleaned_tokens.join(" ");
    if joined.is_empty() {
        fallback.to_string()
    } else {
        joined
    }
}
