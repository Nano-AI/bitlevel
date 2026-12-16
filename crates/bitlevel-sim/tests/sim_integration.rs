//! Comprehensive unit and integration test suite for `bitlevel-sim`.
//!
//! Covers:
//! 1. Schematic compilation, named tunnels, versioned custom ICs, and DRC diagnostics
//! 2. 4-state combinational logic, 8-bit adder, tri-state/open-drain contention, and comb loop handling
//! 3. Sequential DFF/DLatch, 4-bit counter, synchronous SRAM FIFO, O(1) time-travel snapshots, and VCD export
//! 4. Static timing analysis (depth/ps, setup/hold violations) & CDC (naive vs 2-FF synchronizer)
//! 5. BL-16 CPU single-cycle vs 3-stage pipelined hazards (forwarding, load-use stall, branch flush),
//!    MMIO, custom ISA opcodes, and breakpoints
//! 6. BitPIO 9-instruction deterministic pin-timing execution: UART TX, UART RX, SPI Mode 0–3,
//!    I2C open-drain + clock stretching, multi-SM IRQ lockstep
//! 7. All wire-level protocol decoders: UART, SPI, I2C, PS/2, JTAG TAP, CAN (destuff + CRC-15),
//!    PWM, WS2812B, and Mystery Manchester protocol
//! 8. Unified verification harness including Tier 6 single-netlist multi-protocol anti-hardcoding check.

use bitlevel_core::{
    BitPioInSrc, BitPioInstruction, BitPioJmpCond, BitPioOp, BitPioOutDst, BitPioProgram,
    BitPioSetDst, BitPioWaitSrc, Bl16AluFunc, Bl16BranchCond, Bl16Instruction, CellKind,
    CellMetrics, ComponentRef, CustomComponentDef, CustomIsaEntry, CustomIsaTable, LevelId,
    LogicBit, LogicVec, Medal, Netlist, PinId, PinLayout, PortDef, PortDir, ProtocolKind,
    SchematicGraph, SchematicNodeKind, TestVector, Vec2,
};
use bitlevel_sim::*;
use std::collections::BTreeMap;

// ============================================================================
// Helper builders
// ============================================================================

fn build_full_adder_netlist() -> Netlist {
    let mut nl = Netlist::new("full_adder");
    let a = nl.add_port(PortDef::input("a", 1));
    let b = nl.add_port(PortDef::input("b", 1));
    let cin = nl.add_port(PortDef::input("cin", 1));
    let sum = nl.add_port(PortDef::output("sum", 1));
    let cout = nl.add_port(PortDef::output("cout", 1));

    let axorb = nl.add_net("a_xor_b", 1);
    let aandb = nl.add_net("a_and_b", 1);
    let cin_and = nl.add_net("cin_and_axb", 1);

    nl.add_cell(
        "u_xor1",
        CellKind::Xor,
        1,
        BTreeMap::from([("a".into(), a), ("b".into(), b)]),
        BTreeMap::from([("y".into(), axorb)]),
    );
    nl.add_cell(
        "u_xor2",
        CellKind::Xor,
        1,
        BTreeMap::from([("a".into(), axorb), ("b".into(), cin)]),
        BTreeMap::from([("y".into(), sum)]),
    );
    nl.add_cell(
        "u_and1",
        CellKind::And,
        1,
        BTreeMap::from([("a".into(), a), ("b".into(), b)]),
        BTreeMap::from([("y".into(), aandb)]),
    );
    nl.add_cell(
        "u_and2",
        CellKind::And,
        1,
        BTreeMap::from([("a".into(), axorb), ("b".into(), cin)]),
        BTreeMap::from([("y".into(), cin_and)]),
    );
    nl.add_cell(
        "u_or",
        CellKind::Or,
        1,
        BTreeMap::from([("a".into(), aandb), ("b".into(), cin_and)]),
        BTreeMap::from([("y".into(), cout)]),
    );
    nl
}

fn build_8bit_adder_netlist() -> Netlist {
    let mut nl = Netlist::new("adder8");
    let a = nl.add_port(PortDef::input("a", 8));
    let b = nl.add_port(PortDef::input("b", 8));
    let cin = nl.add_port(PortDef::input("cin", 1));
    let sum = nl.add_port(PortDef::output("sum", 8));
    let cout = nl.add_port(PortDef::output("cout", 1));

    nl.add_cell(
        "u_add8",
        CellKind::Add,
        8,
        BTreeMap::from([("a".into(), a), ("b".into(), b), ("cin".into(), cin)]),
        BTreeMap::from([("sum".into(), sum), ("cout".into(), cout)]),
    );
    nl
}

fn build_4bit_counter_netlist() -> Netlist {
    let mut nl = Netlist::new("counter4");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let rst = nl.add_port(PortDef::input("rst", 1));
    let en = nl.add_port(PortDef::input("en", 1));
    let q = nl.add_port(PortDef::output("q", 4));

    let one = nl.add_net("const_one", 4);
    let next_q = nl.add_net("next_q", 4);

    nl.add_cell(
        "c1",
        CellKind::Const(LogicVec::from_u64(1, 4)),
        4,
        BTreeMap::new(),
        BTreeMap::from([("y".into(), one)]),
    );
    nl.add_cell(
        "inc",
        CellKind::Add,
        4,
        BTreeMap::from([("a".into(), q), ("b".into(), one)]),
        BTreeMap::from([("sum".into(), next_q)]),
    );
    nl.add_cell(
        "reg_q",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(4),
        },
        4,
        BTreeMap::from([
            ("clk".into(), clk),
            ("rst".into(), rst),
            ("en".into(), en),
            ("d".into(), next_q),
        ]),
        BTreeMap::from([("q".into(), q)]),
    );
    nl
}

// ============================================================================
// 1. Schematic Compilation & DRC Tests
// ============================================================================

#[test]
fn schematic_compile_nand_not_with_tunnels_and_probes() {
    let mut graph = SchematicGraph::new("not_from_nand");
    let in_a = graph.add_node(
        "A",
        SchematicNodeKind::InputPort {
            name: "a".into(),
            width: 1,
            key: None,
        },
        Vec2::new(0.0, 0.0),
        Vec2::new(40.0, 24.0),
        vec![PinLayout {
            name: "out".into(),
            dir: PortDir::Output,
            width: 1,
            offset: Vec2::new(40.0, 12.0),
        }],
    );
    let nand = graph.add_node(
        "U1",
        SchematicNodeKind::Primitive(CellKind::Nand),
        Vec2::new(100.0, 0.0),
        Vec2::new(64.0, 48.0),
        vec![
            PinLayout {
                name: "a".into(),
                dir: PortDir::Input,
                width: 1,
                offset: Vec2::new(0.0, 12.0),
            },
            PinLayout {
                name: "b".into(),
                dir: PortDir::Input,
                width: 1,
                offset: Vec2::new(0.0, 36.0),
            },
            PinLayout {
                name: "y".into(),
                dir: PortDir::Output,
                width: 1,
                offset: Vec2::new(64.0, 24.0),
            },
        ],
    );
    let out_y = graph.add_node(
        "Y",
        SchematicNodeKind::OutputPort {
            name: "y".into(),
            width: 1,
        },
        Vec2::new(220.0, 0.0),
        Vec2::new(40.0, 24.0),
        vec![PinLayout {
            name: "in".into(),
            dir: PortDir::Input,
            width: 1,
            offset: Vec2::new(0.0, 12.0),
        }],
    );
    let probe = graph.add_node(
        "P1",
        SchematicNodeKind::Probe {
            label: "mid_probe".into(),
        },
        Vec2::new(180.0, 60.0),
        Vec2::new(24.0, 24.0),
        vec![PinLayout {
            name: "in".into(),
            dir: PortDir::Input,
            width: 1,
            offset: Vec2::new(0.0, 12.0),
        }],
    );

    // Connect A -> U1.a via wire, and A -> U1.b via named NetTunnels!
    graph.add_wire(
        PinId { node: in_a, index: 0 },
        PinId { node: nand, index: 0 },
        1,
        vec![],
    );
    graph.add_tunnel("sig_a", 1, Vec2::new(40.0, 12.0), Some(PinId { node: in_a, index: 0 }));
    graph.add_tunnel("sig_a", 1, Vec2::new(100.0, 36.0), Some(PinId { node: nand, index: 1 }));
    graph.add_wire(
        PinId { node: nand, index: 2 },
        PinId { node: out_y, index: 0 },
        1,
        vec![],
    );
    graph.add_wire(
        PinId { node: nand, index: 2 },
        PinId { node: probe, index: 0 },
        1,
        vec![],
    );

    let res = compile_schematic(&graph, &ComponentLibrary::new());
    assert!(!res.has_errors(), "unexpected diagnostics: {:?}", res.diagnostics);
    assert!(res.diagnostics.is_empty());
    assert!(res.probes.contains_key("mid_probe"));

    let mut engine = SimEngine::new(res.netlist);
    engine.set_probes(res.probes);
    engine.set_input("a", LogicVec::from_bit(LogicBit::Zero));
    engine.tick();
    assert_eq!(engine.get_output("y"), Some(&LogicVec::from_bit(LogicBit::One)));
    engine.set_input("a", LogicVec::from_bit(LogicBit::One));
    engine.tick();
    assert_eq!(engine.get_output("y"), Some(&LogicVec::from_bit(LogicBit::Zero)));
    assert_eq!(
        engine.trace().value_at("mid_probe", 0),
        Some(&LogicVec::from_bit(LogicBit::One))
    );
}

#[test]
fn schematic_compile_emits_drc_diagnostics() {
    let mut graph = SchematicGraph::new("broken_drc");
    let in8 = graph.add_node(
        "BUS",
        SchematicNodeKind::InputPort {
            name: "bus".into(),
            width: 8,
            key: None,
        },
        Vec2::default(),
        Vec2::new(40.0, 24.0),
        vec![PinLayout {
            name: "out".into(),
            dir: PortDir::Output,
            width: 8,
            offset: Vec2::default(),
        }],
    );
    let gate = graph.add_node(
        "U1",
        SchematicNodeKind::Primitive(CellKind::And),
        Vec2::default(),
        Vec2::new(40.0, 24.0),
        vec![
            PinLayout {
                name: "a".into(),
                dir: PortDir::Input,
                width: 1,
                offset: Vec2::default(),
            },
            PinLayout {
                name: "b".into(),
                dir: PortDir::Input,
                width: 1,
                offset: Vec2::default(),
            },
            PinLayout {
                name: "y".into(),
                dir: PortDir::Output,
                width: 1,
                offset: Vec2::default(),
            },
        ],
    );
    // Missing custom IC
    graph.add_node(
        "U_CUSTOM",
        SchematicNodeKind::CustomComponent(ComponentRef::new("NONEXISTENT", 1)),
        Vec2::default(),
        Vec2::new(40.0, 24.0),
        vec![],
    );
    // Width mismatch wire (8-bit -> 1-bit)
    graph.add_wire(
        PinId { node: in8, index: 0 },
        PinId { node: gate, index: 0 },
        1,
        vec![],
    );
    // Invalid pin reference
    graph.add_wire(
        PinId { node: in8, index: 99 },
        PinId { node: gate, index: 1 },
        1,
        vec![],
    );

    let res = compile_schematic(&graph, &ComponentLibrary::new());
    assert!(res.has_errors());
    let codes: Vec<&str> = res.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert!(codes.contains(&"SCH-E001"), "missing invalid-pin error: {codes:?}");
    assert!(codes.contains(&"SCH-E002"), "missing unknown custom IC error: {codes:?}");
    assert!(codes.contains(&"SCH-E003"), "missing width-mismatch error: {codes:?}");
    assert!(codes.contains(&"SCH-W001"), "missing unconnected-input warning: {codes:?}");
}

// ============================================================================
// 2. Combinational Logic, 8-Bit Adder, Hierarchical CustomInst, Tri-State & Loops
// ============================================================================

#[test]
fn eight_bit_adder_truth_table_verification_and_medals() {
    let nl = build_8bit_adder_netlist();
    let cases = [
        (0u64, 0u64, 0u64, 0u64, 0u64),
        (15, 27, 0, 42, 0),
        (255, 1, 0, 0, 1),
        (255, 255, 1, 255, 1),
        (0xA5, 0x5A, 1, 0x00, 1),
        (100, 55, 0, 155, 0),
    ];
    let vectors: Vec<TestVector> = cases
        .iter()
        .enumerate()
        .map(|(i, &(a, b, cin, sum, cout))| TestVector {
            label: format!("add_{a}_{b}_c{cin}"),
            cycle: i as u64,
            inputs: BTreeMap::from([
                ("a".into(), LogicVec::from_u64(a, 8)),
                ("b".into(), LogicVec::from_u64(b, 8)),
                ("cin".into(), LogicVec::from_u64(cin, 1)),
            ]),
            expected_outputs: BTreeMap::from([
                ("sum".into(), LogicVec::from_u64(sum, 8)),
                ("cout".into(), LogicVec::from_u64(cout, 1)),
            ]),
        })
        .collect();

    let report = verify_truth_table(
        LevelId::new("1.08"),
        &nl,
        &ComponentLibrary::new(),
        &vectors,
        MedalThresholds {
            par_gates: Some(64),
            par_standard_cells: None,
            par_delay: Some(20),
            par_cycles: Some(10),
            used_guided_hints: false,
        },
    );
    assert!(report.passed, "report failed: {:?}", report.results);
    assert_eq!(report.passed_tests, cases.len());
    assert!(report.earned_medals.contains(&Medal::Cleared));
    assert!(report.earned_medals.contains(&Medal::EfficiencyStar));
    assert!(report.earned_medals.contains(&Medal::SpeedStar));
    assert!(report.earned_medals.contains(&Medal::ArchitectCrown));
    assert!(report.netlist_hash.is_some());
}

#[test]
fn hierarchical_custom_component_full_adder_chain() {
    let fa_nl = build_full_adder_netlist();
    let mut lib = ComponentLibrary::new();
    lib.register(CustomComponentDef {
        component_ref: ComponentRef::new("FULL_ADD", 1),
        display_name: "Full Adder".into(),
        description: "1-bit full adder".into(),
        is_reference_library: true,
        ports: fa_nl.ports.clone(),
        netlist: fa_nl.clone(),
        schematic: None,
        metrics: CellMetrics::estimate_from_netlist(&fa_nl),
    });

    // Build a 2-bit ripple-carry adder using two FULL_ADD@v1 CustomInst cells
    let mut top = Netlist::new("adder2_hier");
    let a0 = top.add_port(PortDef::input("a0", 1));
    let b0 = top.add_port(PortDef::input("b0", 1));
    let a1 = top.add_port(PortDef::input("a1", 1));
    let b1 = top.add_port(PortDef::input("b1", 1));
    let cin = top.add_port(PortDef::input("cin", 1));
    let s0 = top.add_port(PortDef::output("s0", 1));
    let s1 = top.add_port(PortDef::output("s1", 1));
    let cout = top.add_port(PortDef::output("cout", 1));
    let c1 = top.add_net("c1", 1);

    top.add_cell(
        "fa0",
        CellKind::CustomInst {
            component_id: "FULL_ADD".into(),
            version: 1,
        },
        1,
        BTreeMap::from([("a".into(), a0), ("b".into(), b0), ("cin".into(), cin)]),
        BTreeMap::from([("sum".into(), s0), ("cout".into(), c1)]),
    );
    top.add_cell(
        "fa1",
        CellKind::CustomInst {
            component_id: "FULL_ADD".into(),
            version: 1,
        },
        1,
        BTreeMap::from([("a".into(), a1), ("b".into(), b1), ("cin".into(), c1)]),
        BTreeMap::from([("sum".into(), s1), ("cout".into(), cout)]),
    );

    let mut sim = SimEngine::with_library(top, &lib, SimConfig::default());
    // 0b11 (3) + 0b01 (1) + 0 = 0b100 (s0=0, s1=0, cout=1)
    sim.set_input("a0", LogicVec::from_bit(LogicBit::One));
    sim.set_input("a1", LogicVec::from_bit(LogicBit::One));
    sim.set_input("b0", LogicVec::from_bit(LogicBit::One));
    sim.set_input("b1", LogicVec::from_bit(LogicBit::Zero));
    sim.set_input("cin", LogicVec::from_bit(LogicBit::Zero));
    sim.tick();

    assert_eq!(sim.get_output("s0"), Some(&LogicVec::from_bit(LogicBit::Zero)));
    assert_eq!(sim.get_output("s1"), Some(&LogicVec::from_bit(LogicBit::Zero)));
    assert_eq!(sim.get_output("cout"), Some(&LogicVec::from_bit(LogicBit::One)));
}

#[test]
fn tristate_open_drain_pullup_and_contention_detection() {
    let mut nl = Netlist::new("bus_shared");
    let d0 = nl.add_port(PortDef::input("d0", 1));
    let en0 = nl.add_port(PortDef::input("en0", 1));
    let d1 = nl.add_port(PortDef::input("d1", 1));
    let en1 = nl.add_port(PortDef::input("en1", 1));
    let bus = nl.add_port(PortDef::inout("bus", 1, true, true)); // pull-up enabled

    nl.add_cell(
        "t0",
        CellKind::TriBuf,
        1,
        BTreeMap::from([("a".into(), d0), ("en".into(), en0)]),
        BTreeMap::from([("y".into(), bus)]),
    );
    nl.add_cell(
        "t1",
        CellKind::TriBuf,
        1,
        BTreeMap::from([("a".into(), d1), ("en".into(), en1)]),
        BTreeMap::from([("y".into(), bus)]),
    );

    let mut sim = SimEngine::new(nl);
    // Both disabled -> pull-up resolves Z to 1
    sim.set_input("d0", LogicVec::from_bit(LogicBit::Zero));
    sim.set_input("en0", LogicVec::from_bit(LogicBit::Zero));
    sim.set_input("d1", LogicVec::from_bit(LogicBit::One));
    sim.set_input("en1", LogicVec::from_bit(LogicBit::Zero));
    sim.tick();
    assert_eq!(sim.get_output("bus"), Some(&LogicVec::from_bit(LogicBit::One)));
    assert!(sim.contentions().is_empty());

    // Driver 0 pulls low -> 0 overrides pull-up
    sim.set_input("en0", LogicVec::from_bit(LogicBit::One));
    sim.tick();
    assert_eq!(sim.get_output("bus"), Some(&LogicVec::from_bit(LogicBit::Zero)));
    assert!(sim.contentions().is_empty());

    // Both drivers enabled with opposite values (0 vs 1) -> contention X!
    sim.set_input("en1", LogicVec::from_bit(LogicBit::One));
    sim.tick();
    assert_eq!(sim.get_output("bus"), Some(&LogicVec::from_bit(LogicBit::X)));
    assert!(!sim.contentions().is_empty());
}

#[test]
fn combinational_loop_is_detected_and_bounded_gracefully() {
    let mut nl = Netlist::new("ring_osc");
    let y = nl.add_port(PortDef::output("y", 1));
    nl.add_cell(
        "inv_loop",
        CellKind::Not,
        1,
        BTreeMap::from([("a".into(), y)]),
        BTreeMap::from([("y".into(), y)]),
    );
    let mut sim = SimEngine::new(nl);
    assert!(sim.has_comb_loop());
    // Must not hang; finishes within MAX_SETTLE_ITERS
    sim.tick();
    assert!(!sim.diagnostics().is_empty());
}

// ============================================================================
// 3. Sequential Counter, SRAM FIFO, Time-Travel Snapshots, and VCD Export
// ============================================================================

#[test]
fn sequential_counter_time_travel_and_vcd_export() {
    let nl = build_4bit_counter_netlist();
    let mut sim = SimEngine::new(nl.clone());

    // Helper: run one full clock cycle (clk 0 -> 1)
    let clock_cycle = |sim: &mut SimEngine, rst: bool, en: bool| {
        sim.set_input("rst", LogicVec::from_bit(LogicBit::from_bool(rst)));
        sim.set_input("en", LogicVec::from_bit(LogicBit::from_bool(en)));
        sim.set_input("clk", LogicVec::from_bit(LogicBit::Zero));
        sim.tick();
        sim.set_input("clk", LogicVec::from_bit(LogicBit::One));
        sim.tick();
    };

    clock_cycle(&mut sim, true, false); // q = 0
    assert_eq!(sim.get_output("q").unwrap().to_u64(), Some(0));

    let mut recorded_q = Vec::new();
    for expected in 1..=6u64 {
        clock_cycle(&mut sim, false, true);
        let q = sim.get_output("q").unwrap().to_u64().unwrap();
        assert_eq!(q, expected);
        recorded_q.push((sim.cycle() - 1, q));
    }

    // O(1) time-travel back to when counter == 3
    let (cycle_at_3, _) = recorded_q[2];
    assert!(sim.seek_cycle(cycle_at_3));
    assert_eq!(sim.get_output("q").unwrap().to_u64(), Some(3));

    // Time-travel forward to when counter == 6
    let (cycle_at_6, _) = recorded_q[5];
    assert!(sim.seek_cycle(cycle_at_6));
    assert_eq!(sim.get_output("q").unwrap().to_u64(), Some(6));

    // VCD export verification
    let vcd = sim.trace().to_vcd("counter4_tb");
    assert!(vcd.contains("$timescale 20ns $end"));
    assert!(vcd.contains("$scope module counter4_tb $end"));
    assert!(vcd.contains("q $end"));
    assert!(vcd.contains("$enddefinitions $end"));
    assert!(vcd.contains("#0\n"));
}

#[test]
fn sram_fifo_read_write_sequence() {
    let mut nl = Netlist::new("sram_fifo");
    let clk = nl.add_port(PortDef::input("clk", 1));
    let we = nl.add_port(PortDef::input("we", 1));
    let addr = nl.add_port(PortDef::input("addr", 4));
    let din = nl.add_port(PortDef::input("din", 8));
    let dout = nl.add_port(PortDef::output("dout", 8));

    nl.add_cell(
        "mem",
        CellKind::Sram {
            depth: 16,
            width: 8,
        },
        8,
        BTreeMap::from([
            ("clk".into(), clk),
            ("we".into(), we),
            ("addr".into(), addr),
            ("din".into(), din),
        ]),
        BTreeMap::from([("dout".into(), dout)]),
    );

    // Push 3 bytes into FIFO slots 0, 1, 2 and read them back in FIFO order via verify_sequential
    let mut vectors = Vec::new();
    let payload = [0x11u64, 0x22, 0x33];
    let mut cyc = 0u64;
    for (i, &val) in payload.iter().enumerate() {
        vectors.push(TestVector {
            label: format!("wr_low_{i}"),
            cycle: cyc,
            inputs: BTreeMap::from([
                ("clk".into(), LogicVec::from_bit(LogicBit::Zero)),
                ("we".into(), LogicVec::from_bit(LogicBit::One)),
                ("addr".into(), LogicVec::from_u64(i as u64, 4)),
                ("din".into(), LogicVec::from_u64(val, 8)),
            ]),
            expected_outputs: BTreeMap::new(),
        });
        cyc += 1;
        vectors.push(TestVector {
            label: format!("wr_rise_{i}"),
            cycle: cyc,
            inputs: BTreeMap::from([
                ("clk".into(), LogicVec::from_bit(LogicBit::One)),
                ("we".into(), LogicVec::from_bit(LogicBit::One)),
                ("addr".into(), LogicVec::from_u64(i as u64, 4)),
                ("din".into(), LogicVec::from_u64(val, 8)),
            ]),
            expected_outputs: BTreeMap::from([("dout".into(), LogicVec::from_u64(val, 8))]),
        });
        cyc += 1;
    }
    for (i, &val) in payload.iter().enumerate() {
        vectors.push(TestVector {
            label: format!("rd_{i}"),
            cycle: cyc,
            inputs: BTreeMap::from([
                ("clk".into(), LogicVec::from_bit(LogicBit::Zero)),
                ("we".into(), LogicVec::from_bit(LogicBit::Zero)),
                ("addr".into(), LogicVec::from_u64(i as u64, 4)),
                ("din".into(), LogicVec::from_u64(0, 8)),
            ]),
            expected_outputs: BTreeMap::from([("dout".into(), LogicVec::from_u64(val, 8))]),
        });
        cyc += 1;
    }

    let report = verify_sequential(
        LevelId::new("2.06"),
        &nl,
        &ComponentLibrary::new(),
        &vectors,
        MedalThresholds::default(),
    );
    assert!(report.passed, "FIFO verify failed: {:?}", report.results);
    assert_eq!(report.passed_tests, 6);
}

// ============================================================================
// 4. Static Timing Analysis & CDC Verification
// ============================================================================

#[test]
fn static_timing_setup_and_hold_violations() {
    let nl = build_4bit_counter_netlist();

    // Nominal 50 MHz (20_000 ps): must pass with large positive slack
    let nominal = analyze_timing(&nl, TimingConfig::default());
    assert!(!nominal.has_timing_violations());
    assert!(nominal.worst_setup_slack_ps > 0);
    assert!(nominal.critical_delay_ps > 0);
    assert!(nominal.critical_depth >= 8); // 4-bit adder depth

    // Unrealistically fast clock (200 ps): must trigger setup violation!
    let tight = analyze_timing(
        &nl,
        TimingConfig {
            clock_period_ps: 200,
            ..Default::default()
        },
    );
    assert!(tight.has_timing_violations());
    assert!(tight
        .violations
        .iter()
        .any(|v| v.kind == TimingViolationKind::Setup));

    // Hold violation check: direct DFF->DFF with abnormally high hold requirement (300 ps > clk_to_q 180 ps)
    let mut sr = Netlist::new("shift2");
    let clk = sr.add_port(PortDef::input("clk", 1));
    let d = sr.add_port(PortDef::input("d", 1));
    let q = sr.add_port(PortDef::output("q", 1));
    let mid = sr.add_net("mid", 1);
    sr.add_cell(
        "ff1",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(1),
        },
        1,
        BTreeMap::from([("clk".into(), clk), ("d".into(), d)]),
        BTreeMap::from([("q".into(), mid)]),
    );
    sr.add_cell(
        "ff2",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(1),
        },
        1,
        BTreeMap::from([("clk".into(), clk), ("d".into(), mid)]),
        BTreeMap::from([("q".into(), q)]),
    );
    let hold_rep = analyze_timing(
        &sr,
        TimingConfig {
            dff_hold_ps: 300,
            ..Default::default()
        },
    );
    assert!(hold_rep
        .violations
        .iter()
        .any(|v| v.kind == TimingViolationKind::Hold));
}

#[test]
fn cdc_distinguishes_naive_crossing_vs_two_ff_synchronizer() {
    // 1. Naive single-FF crossing from clk_a -> clk_b
    let mut naive = Netlist::new("cdc_naive");
    let clk_a = naive.add_port(PortDef::input("clk_a", 1));
    let clk_b = naive.add_port(PortDef::input("clk_b", 1));
    let din = naive.add_port(PortDef::input("din", 1));
    let dout = naive.add_port(PortDef::output("dout", 1));
    let cross = naive.add_net("cross", 1);

    naive.add_cell(
        "src_ff",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(1),
        },
        1,
        BTreeMap::from([("clk".into(), clk_a), ("d".into(), din)]),
        BTreeMap::from([("q".into(), cross)]),
    );
    naive.add_cell(
        "dst_ff",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(1),
        },
        1,
        BTreeMap::from([("clk".into(), clk_b), ("d".into(), cross)]),
        BTreeMap::from([("q".into(), dout)]),
    );

    let rep_naive = analyze_timing(&naive, TimingConfig::default());
    assert!(rep_naive.has_unsafe_cdc());
    assert_eq!(rep_naive.cdc_findings[0].status, CdcStatus::NaiveUnsafe);

    // 2. Proper 2-FF synchronizer in clk_b domain
    let mut synced = Netlist::new("cdc_2ff");
    let clk_a = synced.add_port(PortDef::input("clk_a", 1));
    let clk_b = synced.add_port(PortDef::input("clk_b", 1));
    let din = synced.add_port(PortDef::input("din", 1));
    let dout = synced.add_port(PortDef::output("dout", 1));
    let cross = synced.add_net("cross", 1);
    let sync1_q = synced.add_net("sync1_q", 1);

    synced.add_cell(
        "src_ff",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(1),
        },
        1,
        BTreeMap::from([("clk".into(), clk_a), ("d".into(), din)]),
        BTreeMap::from([("q".into(), cross)]),
    );
    synced.add_cell(
        "sync_ff1",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(1),
        },
        1,
        BTreeMap::from([("clk".into(), clk_b), ("d".into(), cross)]),
        BTreeMap::from([("q".into(), sync1_q)]),
    );
    synced.add_cell(
        "sync_ff2",
        CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::zeros(1),
        },
        1,
        BTreeMap::from([("clk".into(), clk_b), ("d".into(), sync1_q)]),
        BTreeMap::from([("q".into(), dout)]),
    );

    let rep_sync = analyze_timing(&synced, TimingConfig::default());
    assert!(!rep_sync.has_unsafe_cdc());
    assert_eq!(rep_sync.cdc_findings.len(), 1);
    assert_eq!(rep_sync.cdc_findings[0].status, CdcStatus::Synchronized2Ff);
    assert_eq!(rep_sync.cdc_findings[0].sync_stages, 2);
}

// ============================================================================
// 5. BL-16 CPU Tests (Single-Cycle, 3-Stage Pipeline, MMIO, Custom ISA, Breakpoints)
// ============================================================================

#[test]
fn bl16_single_cycle_and_pipelined_match_with_hazard_counters() {
    // Program:
    //   0: addi r1, r0, 10        ; counter = 10
    //   1: addi r2, r0, 0         ; sum = 0
    //   2: addi r3, r0, 1         ; step = 1
    //   3: add  r2, r2, r1        ; loop: sum += counter
    //   4: sub  r1, r1, r3        ; counter -= 1 (sets Z flag when 0)
    //   5: bne  -2                ; if !Z jump to PC 3
    //   6: addi r4, r0, 0x20      ; base RAM addr = 0x20
    //   7: store r2, [r4 + 0]     ; RAM[0x20] = 55
    //   8: load  r5, [r4 + 0]     ; r5 = RAM[0x20] (55)
    //   9: add   r5, r5, r3       ; LOAD-USE HAZARD in pipeline! r5 = 56
    //  10: out   r5, [r0 + 1]     ; MMIO port 1 = 56
    //  11: custom slot 0: MUL r3 = r5 * r3 (56 * 1 = 56) -> wait let's do r3 = 2 then MUL r3 = r5 * r3 = 112
    //  12: halt
    let mul_payload = (3u16 << 9) | (5u16 << 6) | (3u16 << 3); // rd=r3, rs1=r5, rs2=r3
    let prog = vec![
        Bl16Instruction::Addi { rd: 1, rs1: 0, imm6: 10 }.encode(),
        Bl16Instruction::Addi { rd: 2, rs1: 0, imm6: 0 }.encode(),
        Bl16Instruction::Addi { rd: 3, rs1: 0, imm6: 1 }.encode(),
        Bl16Instruction::Alu { rd: 2, rs1: 2, rs2: 1, func: Bl16AluFunc::Add }.encode(),
        Bl16Instruction::Alu { rd: 1, rs1: 1, rs2: 3, func: Bl16AluFunc::Sub }.encode(),
        Bl16Instruction::Branch { cond: Bl16BranchCond::Ne, offset9: -2 }.encode(),
        Bl16Instruction::Addi { rd: 4, rs1: 0, imm6: 16 }.encode(),
        Bl16Instruction::Store { rs2: 2, rs1: 4, imm6: 0 }.encode(),
        Bl16Instruction::Load { rd: 5, rs1: 4, imm6: 0 }.encode(),
        Bl16Instruction::Alu { rd: 5, rs1: 5, rs2: 3, func: Bl16AluFunc::Add }.encode(),
        Bl16Instruction::Out { rs2: 5, rs1: 0, imm6: 1 }.encode(),
        Bl16Instruction::Addi { rd: 3, rs1: 0, imm6: 2 }.encode(),
        Bl16Instruction::Custom { slot: 0, payload: mul_payload }.encode(),
        Bl16Instruction::Halt.encode(),
    ];

    let custom_isa = CustomIsaTable {
        entries: vec![CustomIsaEntry {
            mnemonic: "MUL".into(),
            opcode_slot: 0,
            format: "R".into(),
            description: "16-bit wrapping multiply".into(),
        }],
    };

    for mode in [CpuMode::SingleCycle, CpuMode::Pipelined3Stage] {
        let expect = Bl16Expectation {
            mode,
            max_cycles: 500,
            require_halt: true,
            expected_regs: BTreeMap::from([(1, 0), (2, 55), (3, 112), (5, 56)]),
            expected_mem_u16: BTreeMap::from([(16, 55)]),
            expected_mmio: BTreeMap::from([(1, 56)]),
            custom_isa: Some(custom_isa.clone()),
            ..Default::default()
        };
        let report = verify_bl16_program(
            LevelId::new("4.06"),
            &prog,
            &expect,
            MedalThresholds::default(),
        );
        assert!(report.passed, "BL-16 mode {mode:?} failed: {:?}", report.results);
    }

    // Directly inspect pipelined hazard counters and breakpoints
    let mut pipe = Bl16Cpu::new(CpuMode::Pipelined3Stage);
    pipe.load_program(&prog);
    pipe.add_breakpoint(6);
    let stop = pipe.run(200);
    assert_eq!(stop, CpuStopReason::Breakpoint(6));
    pipe.remove_breakpoint(6);
    assert_eq!(pipe.run(200), CpuStopReason::Halted);
    assert!(pipe.stats.forwarding_events > 0, "expected forwarding events");
    assert!(pipe.stats.stall_cycles >= 1, "expected load-use stall");
    assert!(pipe.stats.flush_cycles >= 9, "expected taken branch flushes");
    assert_eq!(pipe.stats.custom_ops_executed, 1);
}

// ============================================================================
// 6. BitPIO + Wire-Level Protocol Transmission & Decoding Tests
// ============================================================================

/// Helper: BitPIO UART TX program (8N1, 8 cycles/bit, TX on pin 0 via `out pins, 1` & `.side(1)`).
fn make_uart_tx_program() -> (BitPioProgram, PioSmConfig) {
    // 0: pull block         side 1 [7]   ; idle high while waiting for byte
    // 1: set x, 7           side 0 [7]   ; START bit low for 8 cycles (1 + 7)
    // 2: out pins, 1        side 0 [6]   ;Wait: side-set must NOT overwrite pin 0!
    // Use side-set on pin 0 with `side_set_opt = true`!
    // 0: pull block         side 1 [0]   ; idle high
    // 1: set x, 7           side 0 [7]   ; START bit (0) for 8 cycles! (1+7=8)
    // 2: out pins, 1               [6]   ; 7 cycles (1+6) -> + jmp = 8 cycles/bit!
    // 3: jmp x-- 2                 [0]   ; 1 cycle
    // 4: set pins, 1               [7]   ; STOP bit (1) for 8 cycles!
    // Note: with side_set_bits=1, side_set_opt=true -> reserved=2, delay_bits=3 (max delay 7)!
    let instrs = vec![
        BitPioInstruction::new(BitPioOp::Pull {
            if_empty: false,
            block: true,
        })
        .with_side_set(1)
        .with_delay(0),
        BitPioInstruction::new(BitPioOp::Set {
            dst: BitPioSetDst::X,
            value: 7,
        })
        .with_side_set(0)
        .with_delay(7),
        BitPioInstruction::new(BitPioOp::Out {
            dst: BitPioOutDst::Pins,
            bit_count: 1,
        })
        .with_delay(6),
        BitPioInstruction::new(BitPioOp::Jmp {
            cond: BitPioJmpCond::XDecNonZero,
            target: 2,
        })
        .with_delay(0),
        BitPioInstruction::new(BitPioOp::Set {
            dst: BitPioSetDst::Pins,
            value: 1,
        })
        .with_delay(7),
    ];
    let words: Vec<u16> = instrs
        .iter()
        .map(|i| i.encode(1, true).expect("encode UART TX"))
        .collect();
    let prog = BitPioProgram {
        name: "uart_tx".into(),
        side_set_bits: 1,
        side_set_opt: true,
        wrap_target: 0,
        wrap: (instrs.len() - 1) as u8,
        instructions: instrs,
        words,
    };
    let cfg = PioSmConfig {
        pins: PinMapping {
            out_base: 0,
            out_count: 1,
            set_base: 0,
            set_count: 1,
            sideset_base: 0,
            sideset_count: 1,
            ..Default::default()
        },
        out_shift_dir: ShiftDir::Right,
        ..Default::default()
    };
    (prog, cfg)
}

/// Helper: BitPIO UART RX program (8N1, 8 cycles/bit, RX on `ui_in[0]`).
fn make_uart_rx_program() -> (BitPioProgram, PioSmConfig) {
    // 0: wait 0 pin 0       [10] ; detect start falling edge, delay to middle of bit 0 (1 + 10 = 11 cycles)
    // 1: set x, 7           [0]  ; loop 8 data bits (total wait = 12 cycles = 1.5 bit periods!)
    // 2: in pins, 1         [6]  ; sample bit, delay 6 -> + jmp (1) = 8 cycles/bit
    // 3: jmp x-- 2          [0]
    // 4: push noblock       [0]  ; push shifted byte (in top 8 bits of ISR) to RX FIFO
    // 5: wait 1 pin 0       [0]  ; wait for stop bit high before next frame
    let instrs = vec![
        BitPioInstruction::new(BitPioOp::Wait {
            polarity: false,
            src: BitPioWaitSrc::Pin,
            index: 0,
        })
        .with_delay(10),
        BitPioInstruction::new(BitPioOp::Set {
            dst: BitPioSetDst::X,
            value: 7,
        }),
        BitPioInstruction::new(BitPioOp::In {
            src: BitPioInSrc::Pins,
            bit_count: 1,
        })
        .with_delay(6),
        BitPioInstruction::new(BitPioOp::Jmp {
            cond: BitPioJmpCond::XDecNonZero,
            target: 2,
        }),
        BitPioInstruction::new(BitPioOp::Push {
            if_full: false,
            block: false,
        }),
        BitPioInstruction::new(BitPioOp::Wait {
            polarity: true,
            src: BitPioWaitSrc::Pin,
            index: 0,
        }),
    ];
    let words: Vec<u16> = instrs
        .iter()
        .map(|i| i.encode(0, false).expect("encode UART RX"))
        .collect();
    let prog = BitPioProgram {
        name: "uart_rx".into(),
        side_set_bits: 0,
        side_set_opt: false,
        wrap_target: 0,
        wrap: (instrs.len() - 1) as u8,
        instructions: instrs,
        words,
    };
    let cfg = PioSmConfig {
        pins: PinMapping {
            in_base: 0,
            ..Default::default()
        },
        in_shift_dir: ShiftDir::Right,
        ..Default::default()
    };
    (prog, cfg)
}

/// Helper: BitPIO SPI Mode 0 Master (pin 0 = MOSI, pin 1 = SCLK via side-set bit 0, pin 2 = CS_N via side-set bit 1).
fn make_spi_mode0_program() -> (BitPioProgram, PioSmConfig) {
    // side-set 2 bits on pins [2:1] => bit0 = SCLK (pin 1), bit1 = CS_N (pin 2)
    // Idle: CS_N=1, SCLK=0 => side 0b10 (2)
    // Active low SCLK: CS_N=0, SCLK=0 => side 0b00 (0)
    // Active high SCLK: CS_N=0, SCLK=1 => side 0b01 (1)
    // 0: pull block         side 2 [1]  ; CS_N=1, SCLK=0
    // 1: set x, 7           side 0 [1]  ; assert CS_N=0, SCLK=0
    // 2: out pins, 1        side 0 [1]  ; drive MOSI while SCLK=0
    // 3: jmp x-- 2          side 1 [1]  ; rising edge SCLK=1 samples MOSI!
    // 4: set pins, 0        side 2 [1]  ; deassert CS_N=1, SCLK=0
    let instrs = vec![
        BitPioInstruction::new(BitPioOp::Pull {
            if_empty: false,
            block: true,
        })
        .with_side_set(0b10)
        .with_delay(1),
        BitPioInstruction::new(BitPioOp::Set {
            dst: BitPioSetDst::X,
            value: 7,
        })
        .with_side_set(0b00)
        .with_delay(1),
        BitPioInstruction::new(BitPioOp::Out {
            dst: BitPioOutDst::Pins,
            bit_count: 1,
        })
        .with_side_set(0b00)
        .with_delay(1),
        BitPioInstruction::new(BitPioOp::Jmp {
            cond: BitPioJmpCond::XDecNonZero,
            target: 2,
        })
        .with_side_set(0b01)
        .with_delay(1),
        BitPioInstruction::new(BitPioOp::Set {
            dst: BitPioSetDst::Pins,
            value: 0,
        })
        .with_side_set(0b10)
        .with_delay(1),
    ];
    let words: Vec<u16> = instrs
        .iter()
        .map(|i| i.encode(2, false).expect("encode SPI"))
        .collect();
    let prog = BitPioProgram {
        name: "spi_mode0".into(),
        side_set_bits: 2,
        side_set_opt: false,
        wrap_target: 0,
        wrap: (instrs.len() - 1) as u8,
        instructions: instrs,
        words,
    };
    let cfg = PioSmConfig {
        pins: PinMapping {
            out_base: 0,
            out_count: 1,
            set_base: 0,
            set_count: 1,
            sideset_base: 1, // pin 1 = SCLK, pin 2 = CS_N
            sideset_count: 2,
            ..Default::default()
        },
        out_shift_dir: ShiftDir::Left, // MSB first!
        ..Default::default()
    };
    (prog, cfg)
}

/// Helper: BitPIO I2C Open-Drain Master transmitting 1 address byte + 1 data byte!
/// Uses `uio` bus with pullups on bit 0 (SDA) and bit 1 (SCL).
/// Because `uio_out` stays 0, setting `pindirs` bit = 1 pulls line LOW (`0`) and `pindirs` bit = 0 releases to pull-up (`1`)!
fn make_i2c_tx_program() -> (BitPioProgram, PioSmConfig) {
    // side-set 1 bit in `sideset_pindirs` mode on pin 1 (SCL):
    //   side 0 => SCL pindir=0 (released HIGH via pull-up)
    //   side 1 => SCL pindir=1 (pulled LOW)
    // out/set pins target pin 0 (SDA) via `PinDirs` (out_pins stays 0):
    //   pindir 1 => SDA LOW, pindir 0 => SDA HIGH (so invert bit before shifting, or feed inverted OSR!)
    // Program sends 2 bytes from TX FIFO (each byte inverted in MSB [31:24] so 1-bit -> pindir 0 = HIGH, 0-bit -> pindir 1 = LOW):
    // 0: pull block                side 0 [1] ; idle: SDA=Z(1), SCL=Z(1)
    // 1: set pindirs, 1            side 0 [1] ; START: SDA=0 while SCL=1
    // 2: set y, 1                  side 1 [1] ; SCL=0; send 2 bytes (addr + data)
    // 3: set x, 7                  side 1 [0] ; 8 bits per byte
    // 4: out pindirs, 1            side 1 [1] ; drive SDA while SCL=0
    // 5: wait 1 pin 1              side 0 [1] ; release SCL=1 (handles slave clock stretching!)
    // 6: jmp x-- 4                 side 1 [1] ; SCL=0, next bit
    // 7: set pindirs, 0            side 1 [1] ; release SDA for 9th ACK clock
    // 8: wait 1 pin 1              side 0 [1] ; 9th clock HIGH (slave drives ACK=0)
    // 9: pull noblock              side 1 [1] ; SCL=0, load second byte into OSR
    // 10: jmp y-- 3                side 1 [0] ; loop for data byte
    // 11: set pindirs, 1           side 1 [1] ; prepare STOP: SDA=0 while SCL=0
    // 12: wait 1 pin 1             side 0 [1] ; SCL=1 while SDA=0
    // 13: set pindirs, 0           side 0 [3] ; STOP: SDA=1 while SCL=1!
    // 14: jmp 14                   side 0 [1] ; done park
    let instrs = vec![
        BitPioInstruction::new(BitPioOp::Pull { if_empty: false, block: true }).with_side_set(0).with_delay(1),
        BitPioInstruction::new(BitPioOp::Set { dst: BitPioSetDst::PinDirs, value: 1 }).with_side_set(0).with_delay(1),
        BitPioInstruction::new(BitPioOp::Set { dst: BitPioSetDst::Y, value: 1 }).with_side_set(1).with_delay(1),
        BitPioInstruction::new(BitPioOp::Set { dst: BitPioSetDst::X, value: 7 }).with_side_set(1).with_delay(0),
        BitPioInstruction::new(BitPioOp::Out { dst: BitPioOutDst::PinDirs, bit_count: 1 }).with_side_set(1).with_delay(1),
        BitPioInstruction::new(BitPioOp::Wait { polarity: true, src: BitPioWaitSrc::Pin, index: 1 }).with_side_set(0).with_delay(1),
        BitPioInstruction::new(BitPioOp::Jmp { cond: BitPioJmpCond::XDecNonZero, target: 4 }).with_side_set(1).with_delay(1),
        BitPioInstruction::new(BitPioOp::Set { dst: BitPioSetDst::PinDirs, value: 0 }).with_side_set(1).with_delay(1),
        BitPioInstruction::new(BitPioOp::Wait { polarity: true, src: BitPioWaitSrc::Pin, index: 1 }).with_side_set(0).with_delay(1),
        BitPioInstruction::new(BitPioOp::Pull { if_empty: false, block: false }).with_side_set(1).with_delay(1),
        BitPioInstruction::new(BitPioOp::Jmp { cond: BitPioJmpCond::YDecNonZero, target: 3 }).with_side_set(1).with_delay(0),
        BitPioInstruction::new(BitPioOp::Set { dst: BitPioSetDst::PinDirs, value: 1 }).with_side_set(1).with_delay(1),
        BitPioInstruction::new(BitPioOp::Wait { polarity: true, src: BitPioWaitSrc::Pin, index: 1 }).with_side_set(0).with_delay(1),
        BitPioInstruction::new(BitPioOp::Set { dst: BitPioSetDst::PinDirs, value: 0 }).with_side_set(0).with_delay(3),
        BitPioInstruction::new(BitPioOp::Jmp { cond: BitPioJmpCond::Always, target: 14 }).with_side_set(0).with_delay(1),
    ];
    let words: Vec<u16> = instrs
        .iter()
        .map(|i| i.encode(1, false).expect("encode I2C"))
        .collect();
    let prog = BitPioProgram {
        name: "i2c_master".into(),
        side_set_bits: 1,
        side_set_opt: false,
        wrap_target: 0,
        wrap: (instrs.len() - 1) as u8,
        instructions: instrs,
        words,
    };
    let cfg = PioSmConfig {
        pins: PinMapping {
            out_base: 0,
            out_count: 1,
            set_base: 0,
            set_count: 1,
            in_base: 0,
            sideset_base: 1,
            sideset_count: 1,
            sideset_pindirs: true,
            jmp_pin: 0,
        },
        out_shift_dir: ShiftDir::Left,
        use_uio_bus: true,
        read_from_uio: true,
        ..Default::default()
    };
    (prog, cfg)
}

#[test]
fn bitpio_uart_tx_and_rx_wire_level_verification() {
    // 1. UART TX: BitPIO transmits "Hi" (0x48, 0x69)
    let (tx_prog, tx_cfg) = make_uart_tx_program();
    let tx_spec = PioProtocolSpec {
        name: "uart_tx_hi".into(),
        protocol: ProtocolKind::Uart,
        program: tx_prog,
        sm_config: tx_cfg,
        uio_pullup_mask: 0,
        tx_fifo_words: vec![0x48, 0x69],
        run_cycles: 220,
        decoder: PioProtocolDecoder::Uart {
            signal: "uo_out".into(),
            bit: 0,
            config: UartConfig {
                cycles_per_bit: 8,
                data_bits: 8,
                parity: UartParity::None,
                stop_bits: 1,
            },
            rx_inject_bytes: vec![],
            rx_pin_bit: 0,
        },
        expected_wire_bytes: vec![0x48, 0x69],
        expected_rx_fifo: vec![],
    };
    let tx_rep = verify_pio_protocol(
        LevelId::new("6.02"),
        &tx_spec,
        CellMetrics::default(),
        MedalThresholds::default(),
    );
    assert!(tx_rep.passed, "UART TX failed: {:?}", tx_rep.results);
    let frames = &tx_rep.waveform.as_ref().unwrap().protocol_frames;
    assert_eq!(frames.len(), 2);
    assert!(frames[0].label.contains("0x48"));
    assert!(frames[1].label.contains("0x69"));

    // 2. UART RX: UartFixture injects 0x5A, 0xC3 onto ui_in[0] and BitPIO shifts them into RX FIFO!
    let (rx_prog, rx_cfg) = make_uart_rx_program();
    let rx_spec = PioProtocolSpec {
        name: "uart_rx_bytes".into(),
        protocol: ProtocolKind::Uart,
        program: rx_prog,
        sm_config: rx_cfg,
        uio_pullup_mask: 0,
        tx_fifo_words: vec![],
        run_cycles: 260,
        decoder: PioProtocolDecoder::Uart {
            signal: "ui_in".into(),
            bit: 0,
            config: UartConfig {
                cycles_per_bit: 8,
                data_bits: 8,
                parity: UartParity::None,
                stop_bits: 1,
            },
            rx_inject_bytes: vec![0x5A, 0xC3],
            rx_pin_bit: 0,
        },
        expected_wire_bytes: vec![0x5A, 0xC3],
        // Right-shifted 8 bits land in MSB byte [31:24] of 32-bit ISR
        expected_rx_fifo: vec![0x5A << 24, 0xC3 << 24],
    };
    let rx_rep = verify_pio_protocol(
        LevelId::new("6.03"),
        &rx_spec,
        CellMetrics::default(),
        MedalThresholds::default(),
    );
    assert!(rx_rep.passed, "UART RX failed: {:?}", rx_rep.results);
}

#[test]
fn bitpio_spi_mode0_and_i2c_open_drain_with_clock_stretching() {
    // 1. SPI Mode 0 Master transmitting 0xA5 and 0x3C
    let (spi_prog, spi_cfg) = make_spi_mode0_program();
    let spi_spec = PioProtocolSpec {
        name: "spi_m0".into(),
        protocol: ProtocolKind::Spi,
        program: spi_prog,
        sm_config: spi_cfg,
        uio_pullup_mask: 0,
        // ShiftDir::Left shifts from bit 31 downwards, so place byte in [31:24]
        tx_fifo_words: vec![0xA5u32 << 24, 0x3Cu32 << 24],
        run_cycles: 120,
        decoder: PioProtocolDecoder::Spi {
            signal: "uo_out".into(),
            cs_bit: 2,
            sclk_bit: 1,
            mosi_bit: 0,
            miso_in_bit: Some(0),
            config: SpiConfig::default(),
            slave_responses: vec![0xF0, 0x0F],
        },
        expected_wire_bytes: vec![0xA5, 0x3C],
        expected_rx_fifo: vec![],
    };
    let spi_rep = verify_pio_protocol(
        LevelId::new("6.04"),
        &spi_spec,
        CellMetrics::default(),
        MedalThresholds::default(),
    );
    assert!(spi_rep.passed, "SPI Mode 0 failed: {:?}", spi_rep.results);

    // 2. I2C Open-Drain Master -> Slave (addr 0x50 Write + data 0x42) WITH 4-cycle clock stretching!
    let (i2c_prog, i2c_cfg) = make_i2c_tx_program();
    let addr_write: u8 = 0x50 << 1; // 0xA0 (write bit = 0)
    let data_byte: u8 = 0x42;
    let i2c_spec = PioProtocolSpec {
        name: "i2c_stretch".into(),
        protocol: ProtocolKind::I2c,
        program: i2c_prog,
        sm_config: i2c_cfg,
        uio_pullup_mask: 0b11, // external pull-ups on SDA (bit 0) and SCL (bit 1)
        // Inverted bytes in [31:24] because `pindir=1` drives open-drain LOW (0)
        tx_fifo_words: vec![((!addr_write) as u32) << 24, ((!data_byte) as u32) << 24],
        run_cycles: 220,
        decoder: PioProtocolDecoder::I2c {
            signal: "uio_bus".into(),
            sda_bit: 0,
            scl_bit: 1,
            config: I2cConfig::open_drain(),
            slave_addr: Some(0x50),
            slave_stretch_cycles: 4, // slave actively stretches SCL low!
            slave_tx_bytes: vec![],
        },
        expected_wire_bytes: vec![addr_write, data_byte],
        expected_rx_fifo: vec![],
    };
    let i2c_rep = verify_pio_protocol(
        LevelId::new("6.05"),
        &i2c_spec,
        CellMetrics::default(),
        MedalThresholds::default(),
    );
    assert!(i2c_rep.passed, "I2C open-drain failed: {:?}", i2c_rep.results);
    let labels: Vec<&str> = i2c_rep
        .waveform
        .as_ref()
        .unwrap()
        .protocol_frames
        .iter()
        .map(|f| f.label.as_str())
        .collect();
    assert!(labels.contains(&"I2C START"), "labels: {labels:?}");
    assert!(
        labels.iter().any(|l| l.contains("ADDR 0x50 W ACK")),
        "missing slave ACK in {labels:?}"
    );
    assert!(
        labels.iter().any(|l| l.contains("DATA 0x42 ACK")),
        "missing data ACK in {labels:?}"
    );
    assert!(labels.contains(&"I2C STOP"), "labels: {labels:?}");
}

#[test]
fn bitpio_multi_sm_lockstep_irq_synchronization() {
    // SM0 waits 5 cycles, raises IRQ 2, then drives pin 0 high
    let sm0_prog = BitPioProgram {
        name: "sm0_tx".into(),
        side_set_bits: 0,
        side_set_opt: false,
        wrap_target: 2,
        wrap: 2,
        instructions: vec![
            BitPioInstruction::new(BitPioOp::Set { dst: BitPioSetDst::Pins, value: 0 }).with_delay(4),
            BitPioInstruction::new(BitPioOp::Irq { clear: false, wait: false, index: 2 }),
            BitPioInstruction::new(BitPioOp::Set { dst: BitPioSetDst::Pins, value: 1 }),
        ],
        words: vec![],
    };
    // SM1 waits on IRQ 2, then drives pin 1 high
    let sm1_prog = BitPioProgram {
        name: "sm1_rx".into(),
        side_set_bits: 0,
        side_set_opt: false,
        wrap_target: 1,
        wrap: 1,
        instructions: vec![
            BitPioInstruction::new(BitPioOp::Wait { polarity: true, src: BitPioWaitSrc::Irq, index: 2 }),
            BitPioInstruction::new(BitPioOp::Set { dst: BitPioSetDst::Pins, value: 1 }),
        ],
        words: vec![],
    };

    let mut block = BitPioBlock::new();
    block.add_sm(
        sm0_prog,
        PioSmConfig {
            pins: PinMapping { set_base: 0, set_count: 1, ..Default::default() },
            ..Default::default()
        },
    );
    block.add_sm(
        sm1_prog,
        PioSmConfig {
            pins: PinMapping { set_base: 1, set_count: 1, ..Default::default() },
            ..Default::default()
        },
    );
    // Restrict each SM's pindirs to its own output pin
    block.sms[0].pindirs = 0b01;
    block.sms[1].pindirs = 0b10;

    block.run_cycles(4);
    assert_eq!(block.bus.uo_out & 0b10, 0, "SM1 must remain stalled before IRQ 2");
    block.run_cycles(6);
    assert_eq!(block.bus.uo_out & 0b11, 0b11, "both SMs should drive pins high after IRQ sync");
}

// ============================================================================
// 7. Wire-Level Decoders: PS/2, JTAG TAP, CAN, PWM, WS2812B, Mystery Protocol
// ============================================================================

#[test]
fn decode_ps2_jtag_can_pwm_ws2812b_and_mystery_protocols() {
    // 1. PS/2: byte 0x1C ('A' scancode), odd parity -> 0x1C has 3 ones, so parity bit = 0
    let mut ps2_clk = vec![LogicBit::One; 4];
    let mut ps2_data = vec![LogicBit::One; 4];
    let ps2_bits = [
        false, // start
        false, false, true, true, true, false, false, false, // 0x1C LSB-first
        false, // odd parity (3 + 0 = 3 odd)
        true,  // stop
    ];
    for b in ps2_bits {
        ps2_clk.extend([LogicBit::One, LogicBit::Zero, LogicBit::Zero, LogicBit::One]);
        ps2_data.extend([LogicBit::from_bool(b); 4]);
    }
    let ps2_frames = decode_ps2(&ps2_clk, &ps2_data);
    assert_eq!(ps2_frames.len(), 1);
    assert!(!ps2_frames[0].is_error);
    assert_eq!(ps2_frames[0].payload_bytes, vec![0x1C]);

    // 2. JTAG TAP: Reset -> RTI -> SelectDR -> CaptureDR -> ShiftDR (8 bits 0xA5 LSB-first) -> Exit1DR -> UpdateDR
    let mut tck = Vec::new();
    let mut tms = Vec::new();
    let mut tdi = Vec::new();
    let mut push_jtag = |tms_b: bool, tdi_b: bool| {
        tck.extend([LogicBit::Zero, LogicBit::One]);
        tms.extend([LogicBit::from_bool(tms_b); 2]);
        tdi.extend([LogicBit::from_bool(tdi_b); 2]);
    };
    push_jtag(false, false); // TLR -> RTI
    push_jtag(true, false);  // RTI -> SelectDR
    push_jtag(false, false); // SelectDR -> CaptureDR
    push_jtag(false, false); // CaptureDR -> ShiftDR
    let dr_val = 0xA5u8;
    for bit in 0..8 {
        let is_last = bit == 7;
        push_jtag(is_last, ((dr_val >> bit) & 1) != 0); // last bit transitions ShiftDR -> Exit1DR
    }
    push_jtag(true, false); // Exit1DR -> UpdateDR
    let jtag_frames = decode_jtag(&tck, &tms, &tdi, None);
    assert_eq!(jtag_frames.len(), 1);
    assert_eq!(jtag_frames[0].payload_bytes, vec![0xA5]);
    assert!(jtag_frames[0].label.contains("DR(8b)"));

    // 3. CAN 2.0A with bit-stuffing & CRC-15: ID=0x123, DLC=2, payload=[0xBE, 0xEF]
    let mut raw_bits = Vec::new();
    raw_bits.push(false); // SOF
    for shift in (0..11).rev() {
        raw_bits.push(((0x123u16 >> shift) & 1) != 0);
    }
    raw_bits.extend([false, false, false]); // RTR=0, IDE=0, r0=0
    for shift in (0..4).rev() {
        raw_bits.push(((2u8 >> shift) & 1) != 0); // DLC=2
    }
    for byte in [0xBEu8, 0xEFu8] {
        for shift in (0..8).rev() {
            raw_bits.push(((byte >> shift) & 1) != 0);
        }
    }
    let crc = can_crc15(&raw_bits);
    for shift in (0..15).rev() {
        raw_bits.push(((crc >> shift) & 1) != 0);
    }
    // Apply ISO 11898 bit-stuffing
    let mut stuffed = Vec::new();
    let mut run = 0usize;
    let mut last = true;
    for b in raw_bits {
        stuffed.push(b);
        if stuffed.len() == 1 || b != last {
            last = b;
            run = 1;
        } else {
            run += 1;
        }
        if run == 5 {
            stuffed.push(!b);
            last = !b;
            run = 1;
        }
    }
    stuffed.extend([true; 12]); // CRC delim + ACK + EOF
    let mut can_bus = vec![LogicBit::One; 16]; // idle
    for b in stuffed {
        can_bus.extend(vec![LogicBit::from_bool(b); 4]);
    }
    let can_frames = decode_can(&can_bus, CanConfig { cycles_per_bit: 4 });
    assert_eq!(can_frames.len(), 1, "can frames: {can_frames:?}");
    assert!(!can_frames[0].is_error, "can error: {:?}", can_frames[0].error_reason);
    assert_eq!(can_frames[0].payload_bytes, vec![0xBE, 0xEF]);
    assert!(can_frames[0].label.contains("0x123"));

    // 4. PWM: 25% duty cycle (5 high, 15 low = period 20)
    let mut pwm_line = Vec::new();
    for _ in 0..3 {
        pwm_line.extend(vec![LogicBit::One; 5]);
        pwm_line.extend(vec![LogicBit::Zero; 15]);
    }
    pwm_line.push(LogicBit::One);
    let pwm_frames = decode_pwm(&pwm_line, PwmConfig::default());
    assert_eq!(pwm_frames.len(), 2);
    assert_eq!(pwm_frames[0].payload_bytes, vec![25]);

    // 5. WS2812B: 1 GRB pixel (G=0x12, R=0x34, B=0x56)
    let mut ws_line = vec![LogicBit::Zero; 4];
    for byte in [0x12u8, 0x34, 0x56] {
        for shift in (0..8).rev() {
            let bit = ((byte >> shift) & 1) != 0;
            let high_len = if bit { 8 } else { 3 };
            let low_len = 12 - high_len;
            ws_line.extend(vec![LogicBit::One; high_len]);
            ws_line.extend(vec![LogicBit::Zero; low_len]);
        }
    }
    ws_line.extend(vec![LogicBit::Zero; 50]); // reset latch
    let ws_frames = decode_ws2812b(&ws_line, Ws2812bConfig::default());
    assert_eq!(ws_frames.len(), 1);
    assert_eq!(ws_frames[0].payload_bytes, vec![0x12, 0x34, 0x56]);

    // 6. Mystery Protocol (Manchester IEEE 802.3 with sync 0xA5 + payload [0xDE, 0xAD] + XOR checksum)
    let mcfg = MysteryConfig {
        encoding: MysteryEncoding::ManchesterIeee,
        half_bit_cycles: 4,
        sync_byte: 0xA5,
        payload_len: 2,
        has_xor_checksum: true,
    };
    let mut mystery_line = vec![LogicBit::Zero; 8];
    mystery_line.extend(encode_mystery_packet(&[0xDE, 0xAD], mcfg));
    let m_frames = decode_mystery(&mystery_line, mcfg);
    assert_eq!(m_frames.len(), 1);
    assert!(!m_frames[0].is_error);
    assert_eq!(m_frames[0].payload_bytes, vec![0xDE, 0xAD]);
}

// ============================================================================
// 8. Tier 6 Single-Netlist Multi-Protocol Anti-Hardcoding Verification
// ============================================================================

#[test]
fn tier6_single_netlist_multi_protocol_verifies_hash_and_32k_budget() {
    // Build a single Tiny Tapeout BitPIO ASIC hardware netlist with fixed 32-word instruction ROM
    let build_asic_netlist = |rom_fw: &[u16]| {
        let mut rom_image = vec![0u64; 32];
        for (i, &w) in rom_fw.iter().take(32).enumerate() {
            rom_image[i] = w as u64;
        }
        let mut nl = Netlist::new("tt_um_bitlevel_asic");
        let clk = nl.add_port(PortDef::input("clk", 1));
        let ui_in = nl.add_port(PortDef::input("ui_in", 8));
        let uo_out = nl.add_port(PortDef::output("uo_out", 8));
        let uio_out = nl.add_port(PortDef::output("uio_out", 8));
        let uio_oe = nl.add_port(PortDef::output("uio_oe", 8));
        let fw_bus = nl.add_net("fw_bus", 16);

        nl.add_cell(
            "fw_rom",
            CellKind::Rom {
                width: 16,
                data: rom_image,
            },
            16,
            BTreeMap::from([("clk".into(), clk)]),
            BTreeMap::from([("q".into(), fw_bus)]),
        );
        nl.add_cell(
            "pio0",
            CellKind::BitPioCore {
                core_index: 0,
                sm_count: 4,
                fifo_depth: 8,
            },
            16,
            BTreeMap::from([("clk".into(), clk), ("ui_in".into(), ui_in), ("fw".into(), fw_bus)]),
            BTreeMap::from([
                ("uo_out".into(), uo_out),
                ("uio_out".into(), uio_out),
                ("uio_oe".into(), uio_oe),
            ]),
        );
        nl
    };

    let (uart_prog, uart_cfg) = make_uart_tx_program();
    let (spi_prog, spi_cfg) = make_spi_mode0_program();
    let (i2c_prog, i2c_cfg) = make_i2c_tx_program();

    let addr_w = 0x50u8 << 1;
    let data_b = 0x99u8;

    let runs = vec![
        MultiProtocolRun {
            netlist: build_asic_netlist(&uart_prog.words),
            spec: PioProtocolSpec {
                name: "uart".into(),
                protocol: ProtocolKind::Uart,
                program: uart_prog,
                sm_config: uart_cfg,
                uio_pullup_mask: 0,
                tx_fifo_words: vec![0x42],
                run_cycles: 140,
                decoder: PioProtocolDecoder::Uart {
                    signal: "uo_out".into(),
                    bit: 0,
                    config: UartConfig::default(),
                    rx_inject_bytes: vec![],
                    rx_pin_bit: 0,
                },
                expected_wire_bytes: vec![0x42],
                expected_rx_fifo: vec![],
            },
        },
        MultiProtocolRun {
            netlist: build_asic_netlist(&spi_prog.words),
            spec: PioProtocolSpec {
                name: "spi".into(),
                protocol: ProtocolKind::Spi,
                program: spi_prog,
                sm_config: spi_cfg,
                uio_pullup_mask: 0,
                tx_fifo_words: vec![0x7Eu32 << 24],
                run_cycles: 80,
                decoder: PioProtocolDecoder::Spi {
                    signal: "uo_out".into(),
                    cs_bit: 2,
                    sclk_bit: 1,
                    mosi_bit: 0,
                    miso_in_bit: None,
                    config: SpiConfig::default(),
                    slave_responses: vec![],
                },
                expected_wire_bytes: vec![0x7E],
                expected_rx_fifo: vec![],
            },
        },
        MultiProtocolRun {
            netlist: build_asic_netlist(&i2c_prog.words),
            spec: PioProtocolSpec {
                name: "i2c".into(),
                protocol: ProtocolKind::I2c,
                program: i2c_prog,
                sm_config: i2c_cfg,
                uio_pullup_mask: 0b11,
                tx_fifo_words: vec![((!addr_w) as u32) << 24, ((!data_b) as u32) << 24],
                run_cycles: 200,
                decoder: PioProtocolDecoder::I2c {
                    signal: "uio_bus".into(),
                    sda_bit: 0,
                    scl_bit: 1,
                    config: I2cConfig::open_drain(),
                    slave_addr: Some(0x50),
                    slave_stretch_cycles: 2,
                    slave_tx_bytes: vec![],
                },
                expected_wire_bytes: vec![addr_w, data_b],
                expected_rx_fifo: vec![],
            },
        },
    ];

    let report = verify_single_netlist_multi_protocol(
        LevelId::new("6.08"),
        &runs,
        MedalThresholds::default(),
    );
    assert!(report.passed, "Tier 6 capstone failed: {:?}", report.results);
    assert!(report.metrics.fits_budget());
    assert!(report.netlist_hash.is_some());

    // Now verify anti-hardcoding rejection: mutate hardware netlist on second run -> must fail with ASIC-E002!
    let mut cheated_runs = runs;
    cheated_runs[1].netlist.add_cell(
        "cheat_gate",
        CellKind::Not,
        1,
        BTreeMap::new(),
        BTreeMap::new(),
    );
    let cheat_report = verify_single_netlist_multi_protocol(
        LevelId::new("6.08"),
        &cheated_runs,
        MedalThresholds::default(),
    );
    assert!(!cheat_report.passed);
    assert!(cheat_report.diagnostics.iter().any(|d| d.code == "ASIC-E002"));
}

#[test]
fn spi_decoder_supports_all_four_modes() {
    for mode in [SpiMode::Mode0, SpiMode::Mode1, SpiMode::Mode2, SpiMode::Mode3] {
        let byte = 0xD3u8;
        let idle = LogicBit::from_bool(mode.cpol());
        let active_clk = LogicBit::from_bool(!mode.cpol());

        let mut cs = vec![LogicBit::One; 4];
        let mut sclk = vec![idle; 4];
        let mut mosi = vec![LogicBit::Zero; 4];

        for shift in (0..8).rev() {
            let bit = LogicBit::from_bool(((byte >> shift) & 1) != 0);
            if !mode.cpha() {
                // CPHA=0: data valid before leading edge (idle -> active_clk)
                cs.extend([LogicBit::Zero; 4]);
                sclk.extend([idle, active_clk, active_clk, idle]);
                mosi.extend([bit; 4]);
            } else {
                // CPHA=1: shift on leading edge, sample on trailing edge (active_clk -> idle)
                cs.extend([LogicBit::Zero; 4]);
                sclk.extend([active_clk, active_clk, idle, idle]);
                mosi.extend([bit; 4]);
            }
        }
        cs.extend([LogicBit::One; 4]);
        sclk.extend([idle; 4]);
        mosi.extend([LogicBit::Zero; 4]);

        let frames = decode_spi(
            &cs,
            &sclk,
            &mosi,
            None,
            SpiConfig {
                mode,
                ..Default::default()
            },
        );
        assert_eq!(frames.len(), 1, "mode {mode:?}");
        assert!(!frames[0].is_error, "mode {mode:?}");
        assert_eq!(frames[0].payload_bytes, vec![byte], "mode {mode:?}");
    }
}

#[test]
fn mux_split_concat_dlatch_and_rom_primitives() {
    let mut nl = Netlist::new("primitives_mix");
    let a = nl.add_port(PortDef::input("a", 8));
    let b = nl.add_port(PortDef::input("b", 8));
    let sel = nl.add_port(PortDef::input("sel", 1));
    let en = nl.add_port(PortDef::input("en", 1));
    let rom_addr = nl.add_port(PortDef::input("rom_addr", 2));
    let swapped = nl.add_port(PortDef::output("swapped", 8));
    let latched = nl.add_port(PortDef::output("latched", 8));
    let rom_q = nl.add_port(PortDef::output("rom_q", 8));

    let mux_y = nl.add_net("mux_y", 8);
    let hi = nl.add_net("hi", 4);
    let lo = nl.add_net("lo", 4);

    nl.add_cell(
        "m2",
        CellKind::Mux { select_bits: 1 },
        8,
        BTreeMap::from([("a".into(), a), ("b".into(), b), ("sel".into(), sel)]),
        BTreeMap::from([("y".into(), mux_y)]),
    );
    nl.add_cell(
        "sp",
        CellKind::Split {
            ranges: vec![(7, 4), (3, 0)],
        },
        8,
        BTreeMap::from([("a".into(), mux_y)]),
        BTreeMap::from([("out0".into(), hi), ("out1".into(), lo)]),
    );
    nl.add_cell(
        "cc",
        CellKind::Concat,
        8,
        BTreeMap::from([("hi".into(), lo), ("lo".into(), hi)]), // nibble swap!
        BTreeMap::from([("y".into(), swapped)]),
    );
    nl.add_cell(
        "dl",
        CellKind::Dlatch,
        8,
        BTreeMap::from([("d".into(), swapped), ("en".into(), en)]),
        BTreeMap::from([("q".into(), latched)]),
    );
    nl.add_cell(
        "r0",
        CellKind::Rom {
            width: 8,
            data: vec![0xAA, 0xBB, 0xCC, 0xDD],
        },
        8,
        BTreeMap::from([("addr".into(), rom_addr)]),
        BTreeMap::from([("y".into(), rom_q)]),
    );

    let mut sim = Simulator::new(nl);
    sim.set_input("a", LogicVec::from_u64(0x3F, 8));
    sim.set_input("b", LogicVec::from_u64(0x12, 8));
    sim.set_input("sel", LogicVec::from_bit(LogicBit::Zero));
    sim.set_input("en", LogicVec::from_bit(LogicBit::One));
    sim.set_input("rom_addr", LogicVec::from_u64(2, 2));
    sim.tick();

    assert_eq!(sim.get_output("swapped").unwrap().to_u64(), Some(0xF3));
    assert_eq!(sim.get_output("latched").unwrap().to_u64(), Some(0xF3));
    assert_eq!(sim.get_output("rom_q").unwrap().to_u64(), Some(0xCC));

    // Close latch (`en=0`) and switch mux to `b` (`0x12` -> swapped `0x21`); latch must hold `0xF3`!
    sim.set_input("en", LogicVec::from_bit(LogicBit::Zero));
    sim.set_input("sel", LogicVec::from_bit(LogicBit::One));
    sim.tick();
    assert_eq!(sim.get_output("swapped").unwrap().to_u64(), Some(0x21));
    assert_eq!(sim.get_output("latched").unwrap().to_u64(), Some(0xF3));
}

#[test]
fn embedded_bl16_and_bitpio_cores_inside_sim_engine_with_time_travel() {
    let mut nl = Netlist::new("soc_top");
    let pc = nl.add_port(PortDef::output("pc", 16));
    let r1 = nl.add_port(PortDef::output("r1", 16));
    let halted = nl.add_port(PortDef::output("halted", 1));
    let uo_out = nl.add_port(PortDef::output("uo_out", 8));

    let cpu_id = nl.add_cell(
        "cpu0",
        CellKind::Bl16Core { pipelined: false },
        16,
        BTreeMap::new(),
        BTreeMap::from([
            ("pc".into(), pc),
            ("r1".into(), r1),
            ("halted".into(), halted),
        ]),
    );
    let pio_id = nl.add_cell(
        "pio0",
        CellKind::BitPioCore {
            core_index: 0,
            sm_count: 1,
            fifo_depth: 4,
        },
        8,
        BTreeMap::new(),
        BTreeMap::from([("uo_out".into(), uo_out)]),
    );

    let mut sim = SimEngine::new(nl);
    sim.cpu_core_mut(cpu_id).unwrap().load_program(&[
        Bl16Instruction::Addi { rd: 1, rs1: 0, imm6: 7 }.encode(),
        Bl16Instruction::Addi { rd: 1, rs1: 1, imm6: 5 }.encode(),
        Bl16Instruction::Halt.encode(),
    ]);
    let (uart_prog, uart_cfg) = make_uart_tx_program();
    let sm = sim.load_pio_program(uart_prog, uart_cfg).unwrap();
    sim.pio_core_mut(pio_id).unwrap().sms[sm].push_tx(0x55);

    sim.tick(); // cycle 0: r1 = 7
    assert_eq!(sim.get_output("r1").unwrap().to_u64(), Some(7));
    sim.tick(); // cycle 1: r1 = 12
    assert_eq!(sim.get_output("r1").unwrap().to_u64(), Some(12));
    sim.tick(); // cycle 2: halted
    assert_eq!(sim.get_output("halted"), Some(&LogicVec::from_bit(LogicBit::One)));

    // Seek back to cycle 0: embedded BL-16 CPU state must rewind cleanly!
    assert!(sim.seek_cycle(0));
    assert_eq!(sim.get_output("r1").unwrap().to_u64(), Some(7));
    assert_eq!(sim.get_output("halted"), Some(&LogicVec::from_bit(LogicBit::Zero)));
}

#[test]
fn bitpio_word_encode_decode_roundtrip() {
    let samples = [
        BitPioInstruction::new(BitPioOp::Jmp {
            cond: BitPioJmpCond::XDecNonZero,
            target: 5,
        })
        .with_delay(3)
        .with_side_set(1),
        BitPioInstruction::new(BitPioOp::Wait {
            polarity: true,
            src: BitPioWaitSrc::Pin,
            index: 2,
        })
        .with_delay(2)
        .with_side_set(0),
        BitPioInstruction::new(BitPioOp::In {
            src: BitPioInSrc::Pins,
            bit_count: 8,
        })
        .with_side_set(1),
        BitPioInstruction::new(BitPioOp::Out {
            dst: BitPioOutDst::Pins,
            bit_count: 1,
        })
        .with_delay(7)
        .with_side_set(0),
        BitPioInstruction::new(BitPioOp::Push {
            if_full: true,
            block: true,
        })
        .with_side_set(1),
        BitPioInstruction::new(BitPioOp::Pull {
            if_empty: false,
            block: true,
        })
        .with_side_set(0),
        BitPioInstruction::new(BitPioOp::Irq {
            clear: false,
            wait: true,
            index: 3,
        })
        .with_side_set(1),
        BitPioInstruction::new(BitPioOp::Set {
            dst: BitPioSetDst::X,
            value: 15,
        })
        .with_delay(4)
        .with_side_set(1),
    ];

    for instr in samples {
        let word = instr.encode(1, false).expect("encode");
        let decoded = decode_bitpio_word(word, 1, false).expect("decode");
        assert_eq!(decoded, instr);
    }
}
