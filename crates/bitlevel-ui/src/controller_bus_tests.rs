//! Splitter / joiner tests: every Tier 1 mission with a multi-bit port is built on the board from
//! tray parts only (through `place_component_at` / `connect_pins`) and must pass its test.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A board for one level, built the way a player builds it: drag tray parts, draw wires.
struct Board {
    ctrl: GameController,
    dir: PathBuf,
    tray: Vec<SchematicNodeKind>,
    next_x: f32,
}

impl Board {
    fn new(level: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "bitlevel_bus_{level}_{}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        let mut ctrl = GameController::with_progress_store(ProgressStore::at_path(dir.join("p.json")));
        ctrl.select_level(LevelId::new(level));
        let tray = ctrl.unlocked_dock_kinds();
        Self { ctrl, dir, tray, next_x: 160.0 }
    }

    /// Drag `kind` from the tray (it must be in this mission's tray).
    fn place(&mut self, kind: SchematicNodeKind) -> NodeId {
        assert!(self.tray.contains(&kind), "{kind:?} is not in the tray");
        self.next_x += 16.0;
        self.ctrl.place_component_at(kind, Vec2::new(self.next_x, 320.0))
    }

    fn pin(&self, node: NodeId, name: &str) -> PinId {
        let n = self.ctrl.schematic.node(node).expect("node");
        let index = n.pins.iter().position(|p| p.name == name).expect("pin name") as u16;
        PinId { node, index }
    }

    /// The single pin of level port `name`.
    fn port(&self, name: &str) -> PinId {
        let node = self
            .ctrl
            .schematic
            .nodes
            .iter()
            .find(|n| match &n.kind {
                SchematicNodeKind::InputPort { name: p, .. }
                | SchematicNodeKind::OutputPort { name: p, .. } => p == name,
                _ => false,
            })
            .expect("port");
        PinId { node: node.id, index: 0 }
    }

    fn wire(&mut self, a: PinId, b: PinId) {
        let problem = self.ctrl.wire_width_problem(a, b);
        assert!(self.ctrl.connect_pins(a, b).is_some(), "wire {a:?} -> {b:?} refused: {problem:?}");
    }

    fn gate(&mut self, kind: CellKind, a: PinId, b: PinId) -> PinId {
        let n = self.place(SchematicNodeKind::Primitive(kind));
        self.wire(a, self.pin(n, "a"));
        self.wire(b, self.pin(n, "b"));
        self.pin(n, "y")
    }

    fn not(&mut self, a: PinId) -> PinId {
        let n = self.place(SchematicNodeKind::Primitive(CellKind::Not));
        self.wire(a, self.pin(n, "a"));
        self.pin(n, "y")
    }

    /// `sel ? d1 : d0` from the tray's 2:1 mux.
    fn mux(&mut self, sel: PinId, d0: PinId, d1: PinId) -> PinId {
        let n = self.place(SchematicNodeKind::Primitive(CellKind::Mux { select_bits: 1 }));
        self.wire(d0, self.pin(n, "d0"));
        self.wire(d1, self.pin(n, "d1"));
        self.wire(sel, self.pin(n, "sel"));
        self.pin(n, "y")
    }

    /// `sel ? d1 : d0` from plain gates (before the mux unlocks).
    fn gate_mux(&mut self, sel: PinId, d0: PinId, d1: PinId) -> PinId {
        let nsel = self.not(sel);
        let lo = self.gate(CellKind::And, nsel, d0);
        let hi = self.gate(CellKind::And, sel, d1);
        self.gate(CellKind::Or, lo, hi)
    }

    fn gnd(&mut self) -> PinId {
        let n = self.place(SchematicNodeKind::Primitive(CellKind::Const(LogicVec::zeros(1))));
        self.pin(n, "y")
    }

    fn chip(&mut self, id: &str) -> NodeId {
        self.place(SchematicNodeKind::CustomComponent(ComponentRef::new(id, 1)))
    }

    /// Drop a splitter, plug `bus` into it, return its bit pins (bit 0 first).
    fn split(&mut self, bus: PinId) -> Vec<PinId> {
        let n = self.place(splitter_kind(TRAY_BUS_BITS));
        self.wire(bus, self.pin(n, "a"));
        let bits = self.ctrl.schematic.node(n).unwrap().pins.len() - 1;
        (1..=bits).map(|i| PinId { node: n, index: i as u16 }).collect()
    }

    /// Drop a joiner, plug its bus into `out`, then wire `bits` (bit 0 first) into it.
    fn join(&mut self, bits: &[PinId], out: PinId) {
        let n = self.place(joiner_kind());
        let bus = self.ctrl.schematic.node(n).unwrap().pins.len() - 1;
        self.wire(PinId { node: n, index: bus as u16 }, out);
        assert_eq!(self.ctrl.schematic.node(n).unwrap().pins.len(), bits.len() + 1);
        for (i, &bit) in bits.iter().enumerate() {
            self.wire(bit, PinId { node: n, index: i as u16 });
        }
    }

    fn or_all(&mut self, bits: &[PinId]) -> PinId {
        let mut acc = bits[0];
        for &b in &bits[1..] {
            acc = self.gate(CellKind::Or, acc, b);
        }
        acc
    }

    fn assert_passes(mut self) {
        let report = self.ctrl.verify_current_level();
        let failed: Vec<_> = report.results.iter().filter(|r| !r.passed).map(|r| &r.name).collect();
        let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
        assert!(report.passed, "{}: failed {failed:?}, errors {errors:?}", report.level_id.0);
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn splitter_and_joiner_unlock_with_the_first_bus_mission() {
    let has_adapters =
        |b: &Board| b.tray.contains(&splitter_kind(TRAY_BUS_BITS)) && b.tray.contains(&joiner_kind());
    assert!(!has_adapters(&Board::new("1.05")));
    assert!(has_adapters(&Board::new("1.06")));
    assert!(has_adapters(&Board::new("1.12")));
}

#[test]
fn bus_into_a_one_bit_pin_is_refused_with_a_hover_line() {
    let mut b = Board::new("1.06");
    let nand = b.place(SchematicNodeKind::Primitive(CellKind::Nand));
    let (sel, a) = (b.port("sel"), b.pin(nand, "a"));
    assert_eq!(
        b.ctrl.wire_width_problem(sel, a),
        Some("Needs a 1-bit wire. Split the bus first")
    );
    assert!(b.ctrl.connect_pins(sel, a).is_none());
    assert_eq!(b.ctrl.wire_width_problem(a, sel), Some("Needs a 2-bit bus"));
}

#[test]
fn splitter_starts_at_the_mission_bus_width_and_fits_the_first_bus() {
    let mut b = Board::new("1.07");
    let n = b.place(splitter_kind(TRAY_BUS_BITS));
    assert_eq!(b.ctrl.schematic.node(n).unwrap().pins.len(), 1 + 8, "widest bus in 1.07 is 8");
    let bits = b.split(b.port("addr"));
    assert_eq!(bits.len(), 3, "plugging the 3-bit DECK NUM resizes the splitter");
    // Once its bus pin is wired, it no longer resizes: an 8-bit bus is refused.
    let a = b.pin(bits[0].node, "a");
    assert_eq!(b.ctrl.wire_width_problem(b.port("onehot"), a), Some("Needs a 3-bit bus"));
}

#[test]
fn mission_1_06_builds_on_the_board() {
    let mut b = Board::new("1.06");
    let s = b.split(b.port("sel"));
    let (d0, d1, d2, d3) = (b.port("d0"), b.port("d1"), b.port("d2"), b.port("d3"));
    let lo = b.gate_mux(s[0], d0, d1);
    let hi = b.gate_mux(s[0], d2, d3);
    let y = b.gate_mux(s[1], lo, hi);
    b.wire(y, b.port("y"));
    b.assert_passes();
}

#[test]
fn mission_1_07_builds_on_the_board() {
    let mut b = Board::new("1.07");
    let a = b.split(b.port("addr"));
    let na: Vec<PinId> = a.clone().into_iter().map(|p| b.not(p)).collect();
    let en = b.port("en");
    let lamps: Vec<PinId> = (0..8)
        .map(|k| {
            let lit = |i: usize| if k >> i & 1 == 1 { a[i] } else { na[i] };
            let lo = b.gate(CellKind::And, lit(0), lit(1));
            let hi = b.gate(CellKind::And, lit(2), en);
            b.gate(CellKind::And, lo, hi)
        })
        .collect();
    b.join(&lamps, b.port("onehot"));
    b.assert_passes();
}

#[test]
fn mission_1_09_builds_on_the_board() {
    let mut b = Board::new("1.09");
    let a = b.split(b.port("a"));
    let bb = b.split(b.port("b"));
    let mut carry = b.port("cin");
    let mut sums = Vec::new();
    for i in 0..8 {
        let p = b.gate(CellKind::Xor, a[i], bb[i]);
        sums.push(b.gate(CellKind::Xor, p, carry));
        let g1 = b.gate(CellKind::And, a[i], bb[i]);
        let g2 = b.gate(CellKind::And, p, carry);
        carry = b.gate(CellKind::Or, g1, g2);
    }
    b.join(&sums, b.port("sum"));
    b.wire(carry, b.port("cout"));
    b.assert_passes();
}

#[test]
fn mission_1_10_builds_on_the_board() {
    let mut b = Board::new("1.10");
    let sub = b.port("sub");
    let add = b.chip("ADD8");
    b.wire(b.port("a"), b.pin(add, "a"));
    b.wire(sub, b.pin(add, "cin"));
    let bits_b = b.split(b.port("b"));
    let b_eff: Vec<PinId> = bits_b.into_iter().map(|p| b.gate(CellKind::Xor, p, sub)).collect();
    b.join(&b_eff, b.pin(add, "b"));
    let sum = b.pin(add, "sum");
    b.wire(sum, b.port("res"));

    let s = b.split(sum);
    let any_one = b.or_all(&s);
    let zero = b.not(any_one);
    b.wire(zero, b.port("zero"));

    let a7 = b.split(b.port("a"))[7];
    let same_sign = b.gate(CellKind::Xnor, a7, b_eff[7]);
    let flipped = b.gate(CellKind::Xor, a7, s[7]);
    let overflow = b.gate(CellKind::And, same_sign, flipped);
    b.wire(overflow, b.port("overflow"));
    b.assert_passes();
}

#[test]
fn mission_1_11_builds_on_the_board() {
    let mut b = Board::new("1.11");
    let d = b.split(b.port("data"));
    let sh = b.split(b.port("shamt"));
    let (right, arith) = (b.port("dir_right"), b.port("arith"));
    // Left shifts run through the same right shifter on bit-reversed data.
    let mut x: Vec<PinId> = (0..8).map(|i| b.mux(right, d[7 - i], d[i])).collect();
    let sign_fill = b.gate(CellKind::And, arith, right);
    let fill = b.gate(CellKind::And, sign_fill, d[7]);
    for (stage, k) in [1usize, 2, 4].into_iter().enumerate() {
        x = (0..8)
            .map(|i| {
                let shifted = if i + k < 8 { x[i + k] } else { fill };
                b.mux(sh[stage], x[i], shifted)
            })
            .collect();
    }
    let y: Vec<PinId> = (0..8).map(|i| b.mux(right, x[7 - i], x[i])).collect();
    b.join(&y, b.port("y"));
    b.assert_passes();
}

#[test]
fn mission_1_12_builds_on_the_board() {
    let mut b = Board::new("1.12");
    let op = b.split(b.port("op"));
    let a = b.split(b.port("a"));
    let bb = b.split(b.port("b"));
    let gnd = b.gnd();

    // One adder serves ADD, SUB and SLT: op bit 0 flips b and adds the carry-in 1.
    let add = b.chip("ADD8");
    b.wire(b.port("a"), b.pin(add, "a"));
    b.wire(op[0], b.pin(add, "cin"));
    let b_eff: Vec<PinId> = bb.iter().map(|&p| b.gate(CellKind::Xor, p, op[0])).collect();
    b.join(&b_eff, b.pin(add, "b"));
    let s = b.split(b.pin(add, "sum"));
    let same_sign = b.gate(CellKind::Xnor, a[7], b_eff[7]);
    let flipped = b.gate(CellKind::Xor, a[7], s[7]);
    let overflow = b.gate(CellKind::And, same_sign, flipped);
    let slt = b.gate(CellKind::Xor, s[7], overflow);

    let shift = |b: &mut Board, left: bool| {
        let mut x = a.clone();
        for (stage, k) in [1usize, 2, 4].into_iter().enumerate() {
            x = (0..8usize)
                .map(|i| {
                    let src = if left { i.checked_sub(k) } else { Some(i + k).filter(|&j| j < 8) };
                    b.mux(bb[stage], x[i], src.map_or(gnd, |j| x[j]))
                })
                .collect();
        }
        x
    };
    let shl = shift(&mut b, true);
    let shr = shift(&mut b, false);

    let y: Vec<PinId> = (0..8)
        .map(|i| {
            let and = b.gate(CellKind::And, a[i], bb[i]);
            let or = b.gate(CellKind::Or, a[i], bb[i]);
            let xor = b.gate(CellKind::Xor, a[i], bb[i]);
            let lt = if i == 0 { slt } else { gnd };
            let m01 = b.mux(op[0], s[i], s[i]);
            let m23 = b.mux(op[0], and, or);
            let m45 = b.mux(op[0], xor, shl[i]);
            let m67 = b.mux(op[0], shr[i], lt);
            let lo = b.mux(op[1], m01, m23);
            let hi = b.mux(op[1], m45, m67);
            b.mux(op[2], lo, hi)
        })
        .collect();
    b.join(&y, b.port("y"));

    let any_one = b.or_all(&y);
    let zero = b.not(any_one);
    b.wire(zero, b.port("zero"));
    let arith_op = b.gate(CellKind::Nor, op[1], op[2]);
    let carry = b.gate(CellKind::And, b.pin(add, "cout"), arith_op);
    b.wire(carry, b.port("carry"));
    b.assert_passes();
}
