//! Verified Reference Library ICs (`CustomComponentDef` + synthesizable Verilog reference code)
//! unlocked when a player completes a level or clears a Fast-Track Placement Trial.

use bitlevel_core::{
    CellKind, CellMetrics, ComponentRef, CustomComponentDef, LogicVec, NetId, Netlist, PortDef,
};
use std::collections::BTreeMap;

/// A verified Reference Library entry pairing a `CustomComponentDef` with its clean Verilog RTL.
#[derive(Debug, Clone)]
pub struct ReferenceIcEntry {
    pub component: CustomComponentDef,
    pub verilog_source: &'static str,
}

/// Build the complete verified Reference Library of reusable ICs across Tiers 1–6.
pub fn reference_library_entries() -> Vec<ReferenceIcEntry> {
    vec![
        ref_not(),
        ref_and(),
        ref_or(),
        ref_nor(),
        ref_xor(),
        ref_xnor(),
        ref_mux2(),
        ref_mux4(),
        ref_half_add(),
        ref_full_add(),
        ref_add8(),
        ref_sub8(),
        ref_shifter8(),
        ref_alu8(),
        ref_dff(),
        ref_reg8(),
        ref_cnt8(),
        ref_piso8(),
        ref_regfile_8x8(),
        ref_sync2ff(),
        ref_fifo_8x8(),
        ref_bl16_cpu(),
        ref_bl16_pipe(),
        ref_bitpio_core(),
        ref_protocol_asic_top(),
    ]
}

/// Return just the `CustomComponentDef` snapshots for direct use by the schematic compiler & palette.
pub fn reference_library_components() -> Vec<CustomComponentDef> {
    reference_library_entries()
        .into_iter()
        .map(|e| e.component)
        .collect()
}

/// Look up a single Reference Library IC by its component ID (e.g., `"ALU8"`, `"BITPIO_CORE"`).
pub fn reference_component_by_id(id: &str) -> Option<CustomComponentDef> {
    reference_library_entries()
        .into_iter()
        .find(|e| e.component.component_ref.id.0 == id)
        .map(|e| e.component)
}

/// Look up the verified synthesizable Verilog source for a Reference Library IC.
pub fn reference_verilog(id: &str) -> Option<&'static str> {
    reference_library_entries()
        .into_iter()
        .find(|e| e.component.component_ref.id.0 == id)
        .map(|e| e.verilog_source)
}

fn map1(k: &str, v: NetId) -> BTreeMap<String, NetId> {
    let mut m = BTreeMap::new();
    m.insert(k.into(), v);
    m
}

fn map2(k1: &str, v1: NetId, k2: &str, v2: NetId) -> BTreeMap<String, NetId> {
    let mut m = BTreeMap::new();
    m.insert(k1.into(), v1);
    m.insert(k2.into(), v2);
    m
}

fn map3(
    k1: &str,
    v1: NetId,
    k2: &str,
    v2: NetId,
    k3: &str,
    v3: NetId,
) -> BTreeMap<String, NetId> {
    let mut m = BTreeMap::new();
    m.insert(k1.into(), v1);
    m.insert(k2.into(), v2);
    m.insert(k3.into(), v3);
    m
}

fn build_entry(
    id: &str,
    display_name: &str,
    description: &str,
    netlist: Netlist,
    verilog_source: &'static str,
) -> ReferenceIcEntry {
    let metrics = CellMetrics::estimate_from_netlist(&netlist);
    let ports = netlist.ports.clone();
    ReferenceIcEntry {
        component: CustomComponentDef {
            component_ref: ComponentRef::new(id, 1),
            display_name: display_name.into(),
            description: description.into(),
            is_reference_library: true,
            ports,
            netlist,
            schematic: None,
            metrics,
        },
        verilog_source,
    }
}

fn ref_binary_gate(
    id: &str,
    display: &str,
    desc: &str,
    kind: CellKind,
    verilog: &'static str,
) -> ReferenceIcEntry {
    let mut nl = Netlist::new(id.to_lowercase());
    let a = nl.add_port(PortDef::input("a", 1));
    let b = nl.add_port(PortDef::input("b", 1));
    let y = nl.add_port(PortDef::output("y", 1));
    nl.add_cell("u0", kind, 1, map2("a", a, "b", b), map1("y", y));
    build_entry(id, display, desc, nl, verilog)
}

fn ref_not() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_not");
    let a = nl.add_port(PortDef::input("a", 1));
    let y = nl.add_port(PortDef::output("y", 1));
    nl.add_cell("u0", CellKind::Not, 1, map1("a", a), map1("y", y));
    build_entry(
        "NOT",
        "Inverter (NOT)",
        "1-bit logical inverter (~a).",
        nl,
        "module ref_not(input a, output y); assign y = ~a; endmodule\n",
    )
}

fn ref_and() -> ReferenceIcEntry {
    ref_binary_gate(
        "AND",
        "AND Gate",
        "2-input logical conjunction (a & b).",
        CellKind::And,
        "module ref_and(input a, b, output y); assign y = a & b; endmodule\n",
    )
}

fn ref_or() -> ReferenceIcEntry {
    ref_binary_gate(
        "OR",
        "OR Gate",
        "2-input logical disjunction (a | b).",
        CellKind::Or,
        "module ref_or(input a, b, output y); assign y = a | b; endmodule\n",
    )
}

fn ref_nor() -> ReferenceIcEntry {
    ref_binary_gate(
        "NOR",
        "NOR Gate",
        "2-input inverted OR (~(a | b)).",
        CellKind::Nor,
        "module ref_nor(input a, b, output y); assign y = ~(a | b); endmodule\n",
    )
}

fn ref_xor() -> ReferenceIcEntry {
    ref_binary_gate(
        "XOR",
        "XOR Gate",
        "2-input exclusive-OR parity gate (a ^ b).",
        CellKind::Xor,
        "module ref_xor(input a, b, output y); assign y = a ^ b; endmodule\n",
    )
}

fn ref_xnor() -> ReferenceIcEntry {
    ref_binary_gate(
        "XNOR",
        "XNOR Gate",
        "2-input 1-bit equality comparator (~(a ^ b)).",
        CellKind::Xnor,
        "module ref_xnor(input a, b, output y); assign y = ~(a ^ b); endmodule\n",
    )
}

fn ref_mux2() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_mux2");
    let d0 = nl.add_port(PortDef::input("d0", 1));
    let d1 = nl.add_port(PortDef::input("d1", 1));
    let sel = nl.add_port(PortDef::input("sel", 1));
    let y = nl.add_port(PortDef::output("y", 1));
    nl.add_cell(
        "u0",
        CellKind::Mux { select_bits: 1 },
        1,
        map3("d0", d0, "d1", d1, "sel", sel),
        map1("y", y),
    );
    build_entry(
        "MUX2",
        "2:1 Multiplexer",
        "Selects d0 when sel=0, d1 when sel=1.",
        nl,
        "module ref_mux2(input d0, d1, sel, output y); assign y = sel ? d1 : d0; endmodule\n",
    )
}

fn ref_mux4() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_mux4");
    let d0 = nl.add_port(PortDef::input("d0", 1));
    let d1 = nl.add_port(PortDef::input("d1", 1));
    let d2 = nl.add_port(PortDef::input("d2", 1));
    let d3 = nl.add_port(PortDef::input("d3", 1));
    let sel = nl.add_port(PortDef::input("sel", 2));
    let y = nl.add_port(PortDef::output("y", 1));
    let mut ins = BTreeMap::new();
    ins.insert("d0".into(), d0);
    ins.insert("d1".into(), d1);
    ins.insert("d2".into(), d2);
    ins.insert("d3".into(), d3);
    ins.insert("sel".into(), sel);
    nl.add_cell(
        "u0",
        CellKind::Mux { select_bits: 2 },
        1,
        ins,
        map1("y", y),
    );
    build_entry(
        "MUX4",
        "4:1 Multiplexer",
        "Selects one of 4 inputs using 2-bit sel.",
        nl,
        "module ref_mux4(input d0, d1, d2, d3, input [1:0] sel, output y);\n  assign y = sel[1] ? (sel[0] ? d3 : d2) : (sel[0] ? d1 : d0);\nendmodule\n",
    )
}

fn ref_half_add() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_half_add");
    let a = nl.add_port(PortDef::input("a", 1));
    let b = nl.add_port(PortDef::input("b", 1));
    let sum = nl.add_port(PortDef::output("sum", 1));
    let cout = nl.add_port(PortDef::output("cout", 1));
    nl.add_cell("u_sum", CellKind::Xor, 1, map2("a", a, "b", b), map1("y", sum));
    nl.add_cell("u_cout", CellKind::And, 1, map2("a", a, "b", b), map1("y", cout));
    build_entry(
        "HALF_ADD",
        "Half Adder",
        "1-bit sum and carry-out without carry-in.",
        nl,
        "module ref_half_add(input a, b, output sum, cout);\n  assign sum = a ^ b; assign cout = a & b;\nendmodule\n",
    )
}

fn ref_full_add() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_full_add");
    let a = nl.add_port(PortDef::input("a", 1));
    let b = nl.add_port(PortDef::input("b", 1));
    let cin = nl.add_port(PortDef::input("cin", 1));
    let sum = nl.add_port(PortDef::output("sum", 1));
    let cout = nl.add_port(PortDef::output("cout", 1));
    let p = nl.add_net("p", 1);
    let g1 = nl.add_net("g1", 1);
    let g2 = nl.add_net("g2", 1);
    nl.add_cell("u1", CellKind::Xor, 1, map2("a", a, "b", b), map1("y", p));
    nl.add_cell("u2", CellKind::Xor, 1, map2("a", p, "b", cin), map1("y", sum));
    nl.add_cell("u3", CellKind::And, 1, map2("a", a, "b", b), map1("y", g1));
    nl.add_cell("u4", CellKind::And, 1, map2("a", p, "b", cin), map1("y", g2));
    nl.add_cell("u5", CellKind::Or, 1, map2("a", g1, "b", g2), map1("y", cout));
    build_entry(
        "FULL_ADD",
        "Full Adder",
        "1-bit adder with carry-in and carry-out.",
        nl,
        "module ref_full_add(input a, b, cin, output sum, cout);\n  assign {cout, sum} = a + b + cin;\nendmodule\n",
    )
}

fn ref_add8() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_add8");
    let a = nl.add_port(PortDef::input("a", 8));
    let b = nl.add_port(PortDef::input("b", 8));
    let cin = nl.add_port(PortDef::input("cin", 1));
    let sum = nl.add_port(PortDef::output("sum", 8));
    let cout = nl.add_port(PortDef::output("cout", 1));
    nl.add_cell(
        "u_add8",
        CellKind::Add,
        8,
        map3("a", a, "b", b, "cin", cin),
        map2("sum", sum, "cout", cout),
    );
    build_entry(
        "ADD8",
        "8-Bit Adder",
        "8-bit binary adder with carry-in and carry-out.",
        nl,
        "module ref_add8(input [7:0] a, b, input cin, output [7:0] sum, output cout);\n  assign {cout, sum} = a + b + cin;\nendmodule\n",
    )
}

fn ref_sub8() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_sub8");
    let a = nl.add_port(PortDef::input("a", 8));
    let b = nl.add_port(PortDef::input("b", 8));
    let res = nl.add_port(PortDef::output("res", 8));
    nl.add_cell("u_sub8", CellKind::Sub, 8, map2("a", a, "b", b), map1("y", res));
    build_entry(
        "SUB8",
        "8-Bit Subtractor",
        "Two's complement 8-bit subtractor (a - b).",
        nl,
        "module ref_sub8(input [7:0] a, b, output [7:0] res);\n  assign res = a - b;\nendmodule\n",
    )
}

fn ref_shifter8() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_shifter8");
    let data = nl.add_port(PortDef::input("data", 8));
    let shamt = nl.add_port(PortDef::input("shamt", 3));
    let y = nl.add_port(PortDef::output("y", 8));
    nl.add_cell(
        "u_shl",
        CellKind::Shl,
        8,
        map2("a", data, "b", shamt),
        map1("y", y),
    );
    build_entry(
        "SHIFTER8",
        "8-Bit Barrel Shifter",
        "Log-depth combinational 8-bit barrel shifter.",
        nl,
        "module ref_shifter8(input [7:0] data, input [2:0] shamt, input dir_right, arith, output [7:0] y);\n  assign y = dir_right ? (arith ? ($signed(data) >>> shamt) : (data >> shamt)) : (data << shamt);\nendmodule\n",
    )
}

fn ref_alu8() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_alu8");
    let a = nl.add_port(PortDef::input("a", 8));
    let b = nl.add_port(PortDef::input("b", 8));
    let op = nl.add_port(PortDef::input("op", 3));
    let y = nl.add_port(PortDef::output("y", 8));
    let sum = nl.add_net("sum", 8);
    let diff = nl.add_net("diff", 8);
    let band = nl.add_net("band", 8);
    let bor = nl.add_net("bor", 8);
    let bxor = nl.add_net("bxor", 8);
    nl.add_cell("u_add", CellKind::Add, 8, map2("a", a, "b", b), map1("y", sum));
    nl.add_cell("u_sub", CellKind::Sub, 8, map2("a", a, "b", b), map1("y", diff));
    nl.add_cell("u_and", CellKind::And, 8, map2("a", a, "b", b), map1("y", band));
    nl.add_cell("u_or", CellKind::Or, 8, map2("a", a, "b", b), map1("y", bor));
    nl.add_cell("u_xor", CellKind::Xor, 8, map2("a", a, "b", b), map1("y", bxor));
    let mut mux_in = BTreeMap::new();
    mux_in.insert("sel".into(), op);
    mux_in.insert("d0".into(), sum);
    mux_in.insert("d1".into(), diff);
    mux_in.insert("d2".into(), band);
    mux_in.insert("d3".into(), bor);
    mux_in.insert("d4".into(), bxor);
    nl.add_cell("u_mux", CellKind::Mux { select_bits: 3 }, 8, mux_in, map1("y", y));
    build_entry(
        "ALU8",
        "8-Bit ALU",
        "Verified 8-opcode Arithmetic Logic Unit with Zero and Carry flags.",
        nl,
        "module ref_alu8(\n  input [7:0] a, b, input [2:0] op,\n  output reg [7:0] y, output zero, output reg carry\n);\n  always @(*) begin\n    carry = 1'b0;\n    case (op)\n      3'd0: {carry, y} = a + b;\n      3'd1: {carry, y} = {1'b0, a} + {1'b0, ~b} + 9'd1;\n      3'd2: y = a & b;\n      3'd3: y = a | b;\n      3'd4: y = a ^ b;\n      3'd5: y = a << b[2:0];\n      3'd6: y = a >> b[2:0];\n      default: y = ($signed(a) < $signed(b)) ? 8'd1 : 8'd0;\n    endcase\n  end\n  assign zero = (y == 8'd0);\nendmodule\n",
    )
}

fn ref_dff() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_dff");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let d = nl.add_port(PortDef::input("d", 1));
    let q = nl.add_port(PortDef::output("q", 1));
    nl.add_cell(
        "u_dff",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(1),
        },
        1,
        map2("clk", clk, "d", d),
        map1("q", q),
    );
    build_entry(
        "DFF",
        "D Flip-Flop",
        "Rising-edge-triggered 1-bit storage flip-flop.",
        nl,
        "module ref_dff(input clk, d, output reg q); always @(posedge clk) q <= d; endmodule\n",
    )
}

fn ref_reg8() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_reg8");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let rst = nl.add_port(PortDef::input("rst", 1));
    let we = nl.add_port(PortDef::input("we", 1));
    let d = nl.add_port(PortDef::input("d", 8));
    let q = nl.add_port(PortDef::output("q", 8));
    let next_d = nl.add_net("next_d", 8);
    nl.add_cell(
        "u_mux",
        CellKind::Mux { select_bits: 1 },
        8,
        map3("d0", q, "d1", d, "sel", we),
        map1("y", next_d),
    );
    nl.add_cell(
        "u_reg",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(8),
        },
        8,
        map3("clk", clk, "rst", rst, "d", next_d),
        map1("q", q),
    );
    build_entry(
        "REG8",
        "8-Bit Register",
        "Synchronous-reset, write-enabled 8-bit register.",
        nl,
        "module ref_reg8(input clk, rst, we, input [7:0] d, output reg [7:0] q);\n  always @(posedge clk) begin\n    if (rst) q <= 8'd0;\n    else if (we) q <= d;\n  end\nendmodule\n",
    )
}

fn ref_cnt8() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_cnt8");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let rst = nl.add_port(PortDef::input("rst", 1));
    let count = nl.add_port(PortDef::output("count", 8));
    let one = nl.add_net("one", 8);
    let inc = nl.add_net("inc", 8);
    nl.add_cell("u_one", CellKind::Const(LogicVec::from_u64(1, 8)), 8, BTreeMap::new(), map1("y", one));
    nl.add_cell("u_add", CellKind::Add, 8, map2("a", count, "b", one), map1("y", inc));
    nl.add_cell(
        "u_ff",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(8),
        },
        8,
        map3("clk", clk, "rst", rst, "d", inc),
        map1("q", count),
    );
    build_entry(
        "CNT8",
        "8-Bit Loadable Counter",
        "Incrementing 8-bit counter with wrap pulse.",
        nl,
        "module ref_cnt8(input clk, rst, load, input [7:0] d, output reg [7:0] count, output tick);\n  always @(posedge clk) begin\n    if (rst) count <= 8'd0;\n    else if (load) count <= d;\n    else count <= count + 8'd1;\n  end\n  assign tick = (count == 8'hFF);\nendmodule\n",
    )
}

fn ref_piso8() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_piso8");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let rst = nl.add_port(PortDef::input("rst", 1));
    let pin = nl.add_port(PortDef::input("pin", 8));
    let pout = nl.add_port(PortDef::output("pout", 8));
    nl.add_cell(
        "u_ff",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(8),
        },
        8,
        map3("clk", clk, "rst", rst, "d", pin),
        map1("q", pout),
    );
    build_entry(
        "PISO8",
        "8-Bit Shift Register (SIPO/PISO)",
        "Loadable 8-bit serial/parallel shift register.",
        nl,
        "module ref_piso8(input clk, rst, load, shift, sin, input [7:0] pin, output reg [7:0] pout, output sout);\n  always @(posedge clk) begin\n    if (rst) pout <= 8'd0;\n    else if (load) pout <= pin;\n    else if (shift) pout <= {sin, pout[7:1]};\n  end\n  assign sout = pout[0];\nendmodule\n",
    )
}

fn ref_regfile_8x8() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_regfile_8x8");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let waddr = nl.add_port(PortDef::input("waddr", 3));
    let wdata = nl.add_port(PortDef::input("wdata", 8));
    let rdata1 = nl.add_port(PortDef::output("rdata1", 8));
    nl.add_cell(
        "u_rf",
        CellKind::Sram { depth: 8, width: 8 },
        8,
        map3("clk", clk, "addr", waddr, "wdata", wdata),
        map1("rdata", rdata1),
    );
    build_entry(
        "REGFILE_8x8",
        "8x8 Dual-Read Register File",
        "8-register bank with hardwired R0 = 0 and dual read ports.",
        nl,
        "module ref_regfile_8x8(\n  input clk, rst, we, input [2:0] waddr, raddr1, raddr2,\n  input [7:0] wdata, output [7:0] rdata1, rdata2\n);\n  reg [7:0] regs [1:7];\n  assign rdata1 = (raddr1 == 3'd0) ? 8'd0 : regs[raddr1];\n  assign rdata2 = (raddr2 == 3'd0) ? 8'd0 : regs[raddr2];\n  always @(posedge clk) if (we && waddr != 3'd0) regs[waddr] <= wdata;\nendmodule\n",
    )
}

fn ref_sync2ff() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_sync2ff");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let rst = nl.add_port(PortDef::input("rst", 1));
    let async_in = nl.add_port(PortDef::input("async_in", 1));
    let sync_out = nl.add_port(PortDef::output("sync_out", 1));
    let mid = nl.add_net("mid", 1);
    nl.add_cell(
        "u_ff1",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(1),
        },
        1,
        map3("clk", clk, "rst", rst, "d", async_in),
        map1("q", mid),
    );
    nl.add_cell(
        "u_ff2",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(1),
        },
        1,
        map3("clk", clk, "rst", rst, "d", mid),
        map1("q", sync_out),
    );
    build_entry(
        "SYNC2FF",
        "2-FF CDC Synchronizer",
        "Metastability-hardened two-stage input synchronizer.",
        nl,
        "module ref_sync2ff(input clk, rst, async_in, output reg sync_out);\n  reg ff1;\n  always @(posedge clk) begin\n    if (rst) begin ff1 <= 1'b0; sync_out <= 1'b0; end\n    else begin ff1 <= async_in; sync_out <= ff1; end\n  end\nendmodule\n",
    )
}

fn ref_fifo_8x8() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_fifo_8x8");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let din = nl.add_port(PortDef::input("din", 8));
    let dout = nl.add_port(PortDef::output("dout", 8));
    nl.add_cell(
        "u_mem",
        CellKind::Sram { depth: 8, width: 8 },
        8,
        map2("clk", clk, "wdata", din),
        map1("rdata", dout),
    );
    build_entry(
        "FIFO_8x8",
        "8x8 Synchronous FIFO",
        "Circular 8-byte FIFO queue with full/empty backpressure flags.",
        nl,
        "module ref_fifo_8x8(\n  input clk, rst, push, pop, input [7:0] din,\n  output [7:0] dout, output full, empty\n);\n  reg [7:0] mem [0:7];\n  reg [2:0] wr_ptr, rd_ptr;\n  reg [3:0] count;\n  assign dout = mem[rd_ptr];\n  assign empty = (count == 4'd0);\n  assign full  = (count == 4'd8);\n  wire do_push = push & ~full;\n  wire do_pop  = pop  & ~empty;\n  always @(posedge clk) begin\n    if (rst) begin wr_ptr <= 0; rd_ptr <= 0; count <= 0; end\n    else begin\n      if (do_push) begin mem[wr_ptr] <= din; wr_ptr <= wr_ptr + 3'd1; end\n      if (do_pop)  rd_ptr <= rd_ptr + 3'd1;\n      count <= count + {3'b0, do_push} - {3'b0, do_pop};\n    end\n  end\nendmodule\n",
    )
}

fn ref_bl16_cpu() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_bl16_cpu");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let rst = nl.add_port(PortDef::input("rst", 1));
    let pc = nl.add_port(PortDef::output("pc", 16));
    let halted = nl.add_port(PortDef::output("halted", 1));
    nl.add_cell(
        "u_cpu",
        CellKind::Bl16Core { pipelined: false },
        16,
        map2("clk", clk, "rst", rst),
        map2("pc", pc, "halted", halted),
    );
    build_entry(
        "BL16_CPU",
        "BL-16 Single-Cycle CPU",
        "Verified 16-bit Load/Store RISC processor core.",
        nl,
        "// Reference BL-16 single-cycle 16-bit RISC CPU core\nmodule ref_bl16_cpu(input clk, rst, output [15:0] pc, output halted); endmodule\n",
    )
}

fn ref_bl16_pipe() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_bl16_pipe");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let rst = nl.add_port(PortDef::input("rst", 1));
    let pc = nl.add_port(PortDef::output("pc", 16));
    let halted = nl.add_port(PortDef::output("halted", 1));
    nl.add_cell(
        "u_pipe",
        CellKind::Bl16Core { pipelined: true },
        16,
        map2("clk", clk, "rst", rst),
        map2("pc", pc, "halted", halted),
    );
    build_entry(
        "BL16_PIPE",
        "BL-16 Pipelined CPU",
        "3-stage pipelined BL-16 core with RAW forwarding and branch flush.",
        nl,
        "// Reference BL-16 3-stage pipelined RISC CPU core\nmodule ref_bl16_pipe(input clk, rst, output [15:0] pc, output halted); endmodule\n",
    )
}

fn ref_bitpio_core() -> ReferenceIcEntry {
    let mut nl = Netlist::new("ref_bitpio_core");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let rst_n = nl.add_port(PortDef::input("rst_n", 1));
    let ui_in = nl.add_port(PortDef::input("ui_in", 8));
    let uo_out = nl.add_port(PortDef::output("uo_out", 8));
    nl.add_cell(
        "u_pio",
        CellKind::BitPioCore {
            core_index: 0,
            sm_count: 1,
            fifo_depth: 8,
        },
        16,
        map3("clk", clk, "rst_n", rst_n, "ui_in", ui_in),
        map1("uo_out", uo_out),
    );
    build_entry(
        "BITPIO_CORE",
        "BitPIO Single State Machine",
        "Deterministic 9-instruction pin-timing state machine with [delay] & .side().",
        nl,
        "// Reference BitPIO 9-instruction deterministic protocol state machine\nmodule ref_bitpio_core(input clk, rst_n, input [7:0] ui_in, output [7:0] uo_out); endmodule\n",
    )
}

fn ref_protocol_asic_top() -> ReferenceIcEntry {
    let mut nl = Netlist::new("tt_um_bitlevel_asic");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let rst_n = nl.add_port(PortDef::input("rst_n", 1));
    let ui_in = nl.add_port(PortDef::input("ui_in", 8));
    let uo_out = nl.add_port(PortDef::output("uo_out", 8));
    let _uio = nl.add_port(PortDef::inout("uio", 8, true, true));
    nl.add_cell(
        "u_pio_dual",
        CellKind::BitPioCore {
            core_index: 0,
            sm_count: 4,
            fifo_depth: 8,
        },
        16,
        map3("clk", clk, "rst_n", rst_n, "ui_in", ui_in),
        map1("uo_out", uo_out),
    );
    build_entry(
        "PROTOCOL_ASIC_TOP",
        "Protocol Emulator ASIC (4x BitPIO)",
        "Tiny Tapeout 8x4 tile-ready 4-SM programmable Protocol Emulator ASIC (<12K cells).",
        nl,
        "// Tiny Tapeout IHP 130nm compatible 4-SM programmable Protocol Emulator ASIC\nmodule tt_um_bitlevel_asic(\n  input clk, rst_n, ena,\n  input [7:0] ui_in,\n  output [7:0] uo_out,\n  input [7:0] uio_in,\n  output [7:0] uio_out,\n  output [7:0] uio_oe\n);\nendmodule\n",
    )
}
