//! Hardware-specific static linter for synthesizable Verilog modules.
//!
//! Detects inferred latches, blocking vs. non-blocking misuse, bit-width mismatches,
//! undriven/unused signals, multi-driver contention on non-tri-state nets, and incomplete
//! sensitivity lists.

use crate::ast::*;
use bitlevel_core::{Diagnostic, PortDir, SourceKind, Span};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Metadata tracked per declared signal inside a module during linting.
#[derive(Debug, Clone)]
struct SignalMeta {
    width: usize,
    is_port: bool,
    port_dir: Option<PortDir>,
    is_integer: bool,
    /// Unpacked array (`reg [31:0] x [0:31]`): `width` is one element's, and `x[i]` is a word.
    is_array: bool,
    span: Span,
    read_count: usize,
    drivers: Vec<DriverInfo>,
}

#[derive(Debug, Clone)]
struct DriverInfo {
    span: Span,
    is_tristate: bool,
    /// Distinct bit-select index if driving only one bit (allows per-bit driving of a bus).
    bit_slice: Option<(usize, usize)>,
}

/// Run all hardware static lint checks on a parsed [`Module`].
pub fn lint_module(module: &Module) -> Vec<Diagnostic> {
    let params = collect_module_params(module, &HashMap::new());
    let mut signals: BTreeMap<String, SignalMeta> = BTreeMap::new();
    let mut diagnostics = Vec::new();

    // 1. Register ports
    for p in &module.ports {
        let width = p
            .range
            .as_ref()
            .and_then(|r| eval_range(r, &params))
            .map(|(_, _, w)| w)
            .unwrap_or(1);
        signals.insert(
            p.name.clone(),
            SignalMeta {
                width,
                is_port: true,
                port_dir: Some(p.dir),
                is_integer: false,
                is_array: false,
                span: p.span,
                read_count: 0,
                drivers: Vec::new(),
            },
        );
    }

    // 2. Register internal nets / regs / integers
    for item in &module.items {
        if let ModuleItem::Net(n) = item {
            // Non-ANSI modules may redeclare a port as `reg y;`; skip duplicating port entry.
            if let Some(existing) = signals.get_mut(&n.name) {
                if n.init.is_some() {
                    let is_tri = n.init.as_ref().map(expr_is_tristate).unwrap_or(false);
                    existing.drivers.push(DriverInfo {
                        span: n.span,
                        is_tristate: is_tri,
                        bit_slice: None,
                    });
                }
                continue;
            }
            let width = if n.net_kind == NetKind::Integer {
                32
            } else {
                n.range
                    .as_ref()
                    .and_then(|r| eval_range(r, &params))
                    .map(|(_, _, w)| w)
                    .unwrap_or(1)
            };
            let mut drivers = Vec::new();
            if let Some(init) = &n.init {
                drivers.push(DriverInfo {
                    span: n.span,
                    is_tristate: expr_is_tristate(init),
                    bit_slice: None,
                });
            }
            signals.insert(
                n.name.clone(),
                SignalMeta {
                    width,
                    is_port: false,
                    port_dir: None,
                    is_integer: n.net_kind == NetKind::Integer,
                    is_array: n.array_range.is_some(),
                    span: n.span,
                    read_count: 0,
                    drivers,
                },
            );
        }
    }

    // 3. Inspect module items for reads, drivers, widths, latches, and blocking/non-blocking rules
    for item in &module.items {
        match item {
            ModuleItem::Net(n) => {
                if let Some(init) = &n.init {
                    record_expr_reads(init, &params, &mut signals);
                    check_width_match(
                        &LValue::Ident(n.name.clone(), n.span),
                        init,
                        &params,
                        &signals,
                        n.span,
                        &mut diagnostics,
                    );
                }
            }
            ModuleItem::Assign(ca) => {
                record_expr_reads(&ca.rhs, &params, &mut signals);
                record_lvalue_index_reads(&ca.lhs, &params, &mut signals);
                let is_tri = expr_is_tristate(&ca.rhs);
                record_lvalue_drivers(&ca.lhs, ca.span, is_tri, &params, &mut signals);
                check_width_match(&ca.lhs, &ca.rhs, &params, &signals, ca.span, &mut diagnostics);
            }
            ModuleItem::GateInst(g) => {
                // First argument is output (or outputs for multi-out not/buf; standard is arg[0] = out)
                let is_tri = matches!(
                    g.kind,
                    GateKind::Bufif1 | GateKind::Bufif0 | GateKind::Notif1 | GateKind::Notif0
                );
                if let Some(out_expr) = g.args.first()
                    && let Some(lv) = expr_to_lvalue(out_expr)
                {
                    record_lvalue_drivers(&lv, g.span, is_tri, &params, &mut signals);
                }
                for inp in g.args.iter().skip(1) {
                    record_expr_reads(inp, &params, &mut signals);
                }
            }
            ModuleItem::ModuleInst(inst) => {
                // Conservatively mark connected identifiers as both read and potentially driven
                // unless we know exact submodule port directions (single-module lint pass).
                for conn in &inst.connections {
                    let expr_opt = match conn {
                        PortConn::Named { expr, .. } => expr.as_ref(),
                        PortConn::Positional { expr, .. } => Some(expr),
                    };
                    if let Some(expr) = expr_opt {
                        record_expr_reads(expr, &params, &mut signals);
                        if let Some(lv) = expr_to_lvalue(expr) {
                            // Only record as driver if it isn't an input port of the enclosing module
                            let mut names = Vec::new();
                            lv.target_names(&mut names);
                            for name in names {
                                if let Some(meta) = signals.get_mut(&name)
                                    && meta.port_dir != Some(PortDir::Input)
                                    && meta.drivers.is_empty()
                                {
                                    meta.drivers.push(DriverInfo {
                                        span: inst.span,
                                        is_tristate: false,
                                        bit_slice: None,
                                    });
                                }
                            }
                        }
                    }
                }
            }
            ModuleItem::Always(ab) => {
                lint_always_block(ab, &params, &mut signals, &mut diagnostics);
            }
            ModuleItem::Param(_) | ModuleItem::Port(_) => {}
        }
    }

    // 4. Undriven, unused, and multi-driver checks
    for (name, meta) in &signals {
        if meta.is_integer || name.starts_with("_unused") {
            continue;
        }

        // Undriven check: outputs and internal nets must have at least one driver
        if matches!(meta.port_dir, Some(PortDir::Output) | None) && meta.drivers.is_empty() {
            let role = if meta.is_port {
                "output port"
            } else {
                "signal"
            };
            diagnostics.push(
                Diagnostic::warning(
                    SourceKind::Verilog,
                    "HDL-W005",
                    format!("Undriven {role} `{name}` has no driver"),
                )
                .with_span(meta.span)
                .with_hint(format!(
                    "Drive `{name}` with an `assign`, gate primitive, or `always` block."
                )),
            );
        }

        // Unused check: inputs and internal nets that are never read
        if matches!(meta.port_dir, Some(PortDir::Input) | None) && meta.read_count == 0 {
            let role = if meta.is_port { "input port" } else { "signal" };
            diagnostics.push(
                Diagnostic::warning(
                    SourceKind::Verilog,
                    "HDL-W006",
                    format!("Unused {role} `{name}` is never read"),
                )
                .with_span(meta.span)
                .with_hint(format!(
                    "Connect `{name}` in your logic, or remove it if it is not needed."
                )),
            );
        }

        // Multi-driver check on non-tri-state nets
        if meta.drivers.len() > 1 && meta.port_dir != Some(PortDir::InOut) {
            let any_non_tristate = meta.drivers.iter().any(|d| !d.is_tristate);
            if any_non_tristate && drivers_overlap(&meta.drivers) {
                let second_span = meta.drivers[1].span;
                diagnostics.push(
                    Diagnostic::warning(
                        SourceKind::Verilog,
                        "HDL-W007",
                        format!(
                            "Multiple non-tri-state drivers on net `{name}` ({} drivers)",
                            meta.drivers.len()
                        ),
                    )
                    .with_span(second_span)
                    .with_hint(format!(
                        "Drive `{name}` from a single `assign` or single `always` block, or use tri-state (`1'bz`) / `bufif1` drivers on an `inout` bus."
                    )),
                );
            }
        }
    }

    diagnostics
}

fn lint_always_block(
    ab: &AlwaysBlock,
    params: &HashMap<String, i64>,
    signals: &mut BTreeMap<String, SignalMeta>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let is_sequential = match &ab.kind {
        AlwaysKind::Ff(_) => true,
        AlwaysKind::Event(sens) => sens.iter().any(|s| s.edge.is_some()),
        AlwaysKind::Comb | AlwaysKind::Star | AlwaysKind::Latch => false,
    };
    let is_comb = matches!(ab.kind, AlwaysKind::Comb | AlwaysKind::Star)
        || matches!(&ab.kind, AlwaysKind::Event(sens) if sens.iter().all(|s| s.edge.is_none()));

    // Mark sensitivity signals as read
    if let AlwaysKind::Ff(sens) | AlwaysKind::Event(sens) = &ab.kind {
        for s in sens {
            if let Some(meta) = signals.get_mut(&s.signal) {
                meta.read_count += 1;
            }
        }
    }

    // Collect reads, assignment styles, widths, and written signals
    let mut read_in_block = BTreeSet::new();
    let mut written_in_block: BTreeMap<String, (Span, bool)> = BTreeMap::new();
    walk_stmt_lint(
        &ab.body,
        is_sequential,
        is_comb,
        params,
        signals,
        &mut read_in_block,
        &mut written_in_block,
        diagnostics,
    );

    // Register one driver per target driven by this always block
    for (name, (span, is_tri)) in &written_in_block {
        if let Some(meta) = signals.get_mut(name)
            && !meta.is_integer
        {
            meta.drivers.push(DriverInfo {
                span: *span,
                is_tristate: *is_tri,
                bit_slice: None,
            });
        }
    }

    // Inferred latch detection in combinational always blocks
    if is_comb {
        let (must_assigned, may_assigned) = analyze_path_coverage(&ab.body, params, signals);
        for name in may_assigned.difference(&must_assigned) {
            if let Some(meta) = signals.get(name)
                && meta.is_integer
            {
                continue;
            }
            let span = written_in_block
                .get(name)
                .map(|(s, _)| *s)
                .unwrap_or(ab.span);
            diagnostics.push(
                Diagnostic::warning(
                    SourceKind::Verilog,
                    "HDL-W001",
                    format!("Inferred latch for signal `{name}` in combinational `always` block"),
                )
                .with_span(span)
                .with_hint(format!(
                    "Assign a default value to `{name}` at the top of the `always` block, or ensure every `if`/`else` and `case` (with `default:`) assigns `{name}`."
                )),
            );
        }
    }

    // Incomplete explicit level sensitivity list check: `always @(a)` reading `b`
    if let AlwaysKind::Event(sens) = &ab.kind
        && sens.iter().all(|s| s.edge.is_none())
    {
        let sens_set: BTreeSet<&str> = sens.iter().map(|s| s.signal.as_str()).collect();
        for read_sig in &read_in_block {
            if !sens_set.contains(read_sig.as_str())
                && !written_in_block.contains_key(read_sig)
            {
                if let Some(meta) = signals.get(read_sig)
                    && meta.is_integer
                {
                    continue;
                }
                diagnostics.push(
                    Diagnostic::warning(
                        SourceKind::Verilog,
                        "HDL-W008",
                        format!(
                            "Signal `{read_sig}` is read in combinational `always` block but missing from sensitivity list"
                        ),
                    )
                    .with_span(ab.span)
                    .with_hint("Use `always @(*)` or `always_comb` to automatically include all read signals."),
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_stmt_lint(
    stmt: &Stmt,
    is_sequential: bool,
    is_comb: bool,
    params: &HashMap<String, i64>,
    signals: &mut BTreeMap<String, SignalMeta>,
    reads: &mut BTreeSet<String>,
    written: &mut BTreeMap<String, (Span, bool)>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match stmt {
        Stmt::Block { stmts, .. } => {
            for s in stmts {
                walk_stmt_lint(
                    s,
                    is_sequential,
                    is_comb,
                    params,
                    signals,
                    reads,
                    written,
                    diagnostics,
                );
            }
        }
        Stmt::Assign {
            lhs,
            rhs,
            non_blocking,
            span,
        } => {
            collect_expr_idents(rhs, params, reads);
            record_expr_reads(rhs, params, signals);
            record_lvalue_index_reads(lhs, params, signals);

            let mut targets = Vec::new();
            lhs.target_names(&mut targets);
            let is_tri = expr_is_tristate(rhs);
            let all_integers = targets
                .iter()
                .all(|t| signals.get(t).map(|m| m.is_integer).unwrap_or(false));

            if is_sequential && !non_blocking && !all_integers {
                diagnostics.push(
                    Diagnostic::warning(
                        SourceKind::Verilog,
                        "HDL-W002",
                        format!(
                            "Blocking assignment `=` used for `{}` inside sequential `always` block",
                            targets.join(", ")
                        ),
                    )
                    .with_span(*span)
                    .with_hint("Use non-blocking assignment `<=` inside `always @(posedge clk)` / `always_ff` to avoid simulation/synthesis race conditions."),
                );
            }
            if is_comb && *non_blocking && !all_integers {
                diagnostics.push(
                    Diagnostic::warning(
                        SourceKind::Verilog,
                        "HDL-W003",
                        format!(
                            "Non-blocking assignment `<=` used for `{}` inside combinational `always` block",
                            targets.join(", ")
                        ),
                    )
                    .with_span(*span)
                    .with_hint("Use blocking assignment `=` inside `always_comb` / `always @(*)`.")
                );
            }

            check_width_match(lhs, rhs, params, signals, *span, diagnostics);

            for t in targets {
                written.entry(t).or_insert((*span, is_tri));
            }
        }
        Stmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_expr_idents(cond, params, reads);
            record_expr_reads(cond, params, signals);
            walk_stmt_lint(
                then_branch,
                is_sequential,
                is_comb,
                params,
                signals,
                reads,
                written,
                diagnostics,
            );
            if let Some(eb) = else_branch {
                walk_stmt_lint(
                    eb,
                    is_sequential,
                    is_comb,
                    params,
                    signals,
                    reads,
                    written,
                    diagnostics,
                );
            }
        }
        Stmt::Case {
            expr,
            items,
            default,
            ..
        } => {
            collect_expr_idents(expr, params, reads);
            record_expr_reads(expr, params, signals);
            for item in items {
                for pat in &item.patterns {
                    collect_expr_idents(pat, params, reads);
                    record_expr_reads(pat, params, signals);
                }
                walk_stmt_lint(
                    &item.stmt,
                    is_sequential,
                    is_comb,
                    params,
                    signals,
                    reads,
                    written,
                    diagnostics,
                );
            }
            if let Some(def) = default {
                walk_stmt_lint(
                    def,
                    is_sequential,
                    is_comb,
                    params,
                    signals,
                    reads,
                    written,
                    diagnostics,
                );
            }
        }
        Stmt::For {
            init_expr,
            cond,
            step_expr,
            body,
            ..
        } => {
            record_expr_reads(init_expr, params, signals);
            record_expr_reads(cond, params, signals);
            record_expr_reads(step_expr, params, signals);
            walk_stmt_lint(
                body,
                is_sequential,
                is_comb,
                params,
                signals,
                reads,
                written,
                diagnostics,
            );
        }
        Stmt::Empty(_) => {}
    }
}

/// Returns `(must_assign, may_assign)` sets of signal names for latch analysis.
fn analyze_path_coverage(
    stmt: &Stmt,
    params: &HashMap<String, i64>,
    signals: &BTreeMap<String, SignalMeta>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    match stmt {
        Stmt::Empty(_) => (BTreeSet::new(), BTreeSet::new()),
        Stmt::Assign { lhs, .. } => {
            let mut names = Vec::new();
            lhs.target_names(&mut names);
            let set: BTreeSet<String> = names.into_iter().collect();
            // Partial bit-selects do not guarantee full assignment of the whole bus
            let is_whole = match lhs {
                LValue::Ident(_, _) | LValue::Concat(_, _) => true,
                LValue::BitSelect { name, .. } => signals.get(name).map(|m| m.width == 1).unwrap_or(false),
                LValue::PartSelect { .. } => false,
            };
            if is_whole {
                (set.clone(), set)
            } else {
                (BTreeSet::new(), set)
            }
        }
        Stmt::Block { stmts, .. } => {
            let mut must = BTreeSet::new();
            let mut may = BTreeSet::new();
            for s in stmts {
                let (s_must, s_may) = analyze_path_coverage(s, params, signals);
                must.extend(s_must);
                may.extend(s_may);
            }
            (must, may)
        }
        Stmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            let (t_must, t_may) = analyze_path_coverage(then_branch, params, signals);
            if let Some(eb) = else_branch {
                let (e_must, e_may) = analyze_path_coverage(eb, params, signals);
                let must: BTreeSet<String> = t_must.intersection(&e_must).cloned().collect();
                let may: BTreeSet<String> = t_may.union(&e_may).cloned().collect();
                (must, may)
            } else {
                (BTreeSet::new(), t_may)
            }
        }
        Stmt::Case {
            expr,
            items,
            default,
            ..
        } => {
            let mut may = BTreeSet::new();
            let mut branch_musts = Vec::new();
            for item in items {
                let (im, imay) = analyze_path_coverage(&item.stmt, params, signals);
                may.extend(imay);
                branch_musts.push(im);
            }

            // Check if all possible values of `expr` are covered even without `default`
            let full_case_without_default = if default.is_some() {
                false
            } else if let Some((sel_w, _)) = infer_expr_width(expr, params, signals) {
                if sel_w <= 6 {
                    let expected = 1usize << sel_w;
                    let mut covered = BTreeSet::new();
                    for item in items {
                        for pat in &item.patterns {
                            if let Some(v) = eval_const_i64(pat, params)
                                && v >= 0
                                && (v as usize) < expected
                            {
                                covered.insert(v as usize);
                            }
                        }
                    }
                    covered.len() == expected
                } else {
                    false
                }
            } else {
                false
            };

            if let Some(def) = default {
                let (dm, dmay) = analyze_path_coverage(def, params, signals);
                may.extend(dmay);
                branch_musts.push(dm);
                let must = intersect_all(&branch_musts);
                (must, may)
            } else if full_case_without_default && !branch_musts.is_empty() {
                let must = intersect_all(&branch_musts);
                (must, may)
            } else {
                (BTreeSet::new(), may)
            }
        }
        Stmt::For { body, .. } => {
            let (_, bmay) = analyze_path_coverage(body, params, signals);
            (BTreeSet::new(), bmay)
        }
    }
}

fn intersect_all(sets: &[BTreeSet<String>]) -> BTreeSet<String> {
    let Some((first, rest)) = sets.split_first() else {
        return BTreeSet::new();
    };
    let mut acc = first.clone();
    for s in rest {
        acc = acc.intersection(s).cloned().collect();
    }
    acc
}

fn check_width_match(
    lhs: &LValue,
    rhs: &Expr,
    params: &HashMap<String, i64>,
    signals: &BTreeMap<String, SignalMeta>,
    span: Span,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(lhs_w) = infer_lvalue_width(lhs, params, signals) else {
        return;
    };
    let Some((rhs_w, rhs_is_flexible)) = infer_expr_width(rhs, params, signals) else {
        return;
    };
    // Flexible expressions (unsized decimals like `0`, `1`, `'0`, or `a + 1`) are only warned if
    // the constant value overflows LHS width.
    if rhs_is_flexible {
        if rhs_w > lhs_w {
            diagnostics.push(
                Diagnostic::warning(
                    SourceKind::Verilog,
                    "HDL-W004",
                    format!(
                        "Bit-width mismatch: assigning {rhs_w}-bit value to {lhs_w}-bit target (upper bits truncated)"
                    ),
                )
                .with_span(span)
                .with_hint(format!(
                    "Resize the value or use an explicit {lhs_w}-bit literal like `{lhs_w}'d...`."
                )),
            );
        }
        return;
    }

    if lhs_w != rhs_w {
        let detail = if rhs_w > lhs_w {
            "upper bits will be truncated"
        } else {
            "upper bits will be zero-extended"
        };
        diagnostics.push(
            Diagnostic::warning(
                SourceKind::Verilog,
                "HDL-W004",
                format!(
                    "Bit-width mismatch: LHS is {lhs_w} bit(s) but RHS is {rhs_w} bit(s) ({detail})"
                ),
            )
            .with_span(span)
            .with_hint("Use explicit bit slicing (e.g. `sig[3:0]`), concatenation `{...}`, or matching sized literals so both sides have the same width."),
        );
    }
}

/// Width of `name[i]`: a whole word for an unpacked array, else one bit.
fn element_width(name: &str, signals: &BTreeMap<String, SignalMeta>) -> usize {
    signals.get(name).filter(|m| m.is_array).map_or(1, |m| m.width)
}

fn infer_lvalue_width(
    lv: &LValue,
    params: &HashMap<String, i64>,
    signals: &BTreeMap<String, SignalMeta>,
) -> Option<usize> {
    match lv {
        LValue::Ident(name, _) => signals.get(name).map(|m| m.width),
        LValue::BitSelect { name, .. } => Some(element_width(name, signals)),
        LValue::PartSelect { msb, lsb, .. } => {
            let hi = eval_const_i64(msb, params)?;
            let lo = eval_const_i64(lsb, params)?;
            Some((hi - lo).unsigned_abs() as usize + 1)
        }
        LValue::Concat(parts, _) => {
            let mut total = 0;
            for p in parts {
                total += infer_lvalue_width(p, params, signals)?;
            }
            Some(total)
        }
    }
}

/// Returns `(width, is_flexible)` where `is_flexible` is true for unsized decimal / fill literals
/// that adapt cleanly to the LHS width unless they overflow it.
fn infer_expr_width(
    expr: &Expr,
    params: &HashMap<String, i64>,
    signals: &BTreeMap<String, SignalMeta>,
) -> Option<(usize, bool)> {
    match &expr.kind {
        ExprKind::Ident(name) => {
            if let Some(meta) = signals.get(name) {
                Some((meta.width, meta.is_integer))
            } else if let Some(&v) = params.get(name) {
                let w = if v <= 0 {
                    1
                } else {
                    (64 - (v as u64).leading_zeros()) as usize
                };
                Some((w.max(1), true))
            } else {
                None
            }
        }
        ExprKind::Number(lit) => {
            if lit.is_fill {
                Some((1, true))
            } else if let Some(w) = lit.width {
                Some((w, false))
            } else {
                Some((lit.value.width(), true))
            }
        }
        ExprKind::Unary { op, operand } => match op {
            UnaryOp::LogNot
            | UnaryOp::RedAnd
            | UnaryOp::RedNand
            | UnaryOp::RedOr
            | UnaryOp::RedNor
            | UnaryOp::RedXor
            | UnaryOp::RedXnor => Some((1, false)),
            UnaryOp::Plus | UnaryOp::Neg | UnaryOp::BitNot => {
                infer_expr_width(operand, params, signals)
            }
        },
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinaryOp::Eq
            | BinaryOp::Neq
            | BinaryOp::CaseEq
            | BinaryOp::CaseNeq
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge
            | BinaryOp::LogAnd
            | BinaryOp::LogOr => Some((1, false)),
            BinaryOp::Shl | BinaryOp::Shr | BinaryOp::Ashl | BinaryOp::Ashr => {
                infer_expr_width(lhs, params, signals)
            }
            BinaryOp::Add | BinaryOp::Sub => {
                let (lw, lf) = infer_expr_width(lhs, params, signals)?;
                let (rw, rf) = infer_expr_width(rhs, params, signals)?;
                // Addition/subtraction can naturally carry into LHS width + 1 (e.g. `assign {cout, sum} = a + b;`)
                Some((lw.max(rw), lf || rf || true))
            }
            BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
                let (lw, _) = infer_expr_width(lhs, params, signals)?;
                let (rw, _) = infer_expr_width(rhs, params, signals)?;
                Some((lw.max(rw), true))
            }
            BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor | BinaryOp::BitXnor => {
                let (lw, lf) = infer_expr_width(lhs, params, signals)?;
                let (rw, rf) = infer_expr_width(rhs, params, signals)?;
                Some((lw.max(rw), lf && rf))
            }
        },
        ExprKind::Ternary {
            then_expr,
            else_expr,
            ..
        } => {
            let (tw, tf) = infer_expr_width(then_expr, params, signals)?;
            let (ew, ef) = infer_expr_width(else_expr, params, signals)?;
            Some((tw.max(ew), tf && ef))
        }
        ExprKind::Concat(elems) => {
            let mut total = 0;
            for e in elems {
                let (w, _) = infer_expr_width(e, params, signals)?;
                total += w;
            }
            Some((total, false))
        }
        ExprKind::Repeat { count, exprs } => {
            let n = eval_const_i64(count, params)?;
            if n <= 0 {
                return None;
            }
            let mut inner = 0;
            for e in exprs {
                let (w, _) = infer_expr_width(e, params, signals)?;
                inner += w;
            }
            Some((inner * (n as usize), false))
        }
        ExprKind::BitSelect { target, .. } => match &target.kind {
            ExprKind::Ident(name) => Some((element_width(name, signals), false)),
            _ => Some((1, false)),
        },
        ExprKind::PartSelect { msb, lsb, .. } => {
            let hi = eval_const_i64(msb, params)?;
            let lo = eval_const_i64(lsb, params)?;
            Some(((hi - lo).unsigned_abs() as usize + 1, false))
        }
        ExprKind::IndexedPartSelect { width, .. } => {
            let w = eval_const_i64(width, params)?;
            (w > 0).then_some((w as usize, false))
        }
        ExprKind::SystemCall { .. } => Some((32, true)),
    }
}

fn expr_is_tristate(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Number(lit) => lit.value.has_high_z(),
        ExprKind::Ternary {
            then_expr,
            else_expr,
            ..
        } => expr_is_tristate(then_expr) || expr_is_tristate(else_expr),
        _ => false,
    }
}

fn expr_to_lvalue(expr: &Expr) -> Option<LValue> {
    match &expr.kind {
        ExprKind::Ident(n) => Some(LValue::Ident(n.clone(), expr.span)),
        ExprKind::BitSelect { target, index } => {
            if let ExprKind::Ident(n) = &target.kind {
                Some(LValue::BitSelect {
                    name: n.clone(),
                    index: index.clone(),
                    span: expr.span,
                })
            } else {
                None
            }
        }
        ExprKind::PartSelect { target, msb, lsb } => {
            if let ExprKind::Ident(n) = &target.kind {
                Some(LValue::PartSelect {
                    name: n.clone(),
                    msb: msb.clone(),
                    lsb: lsb.clone(),
                    span: expr.span,
                })
            } else {
                None
            }
        }
        ExprKind::Concat(parts) => {
            let mut out = Vec::new();
            for p in parts {
                out.push(expr_to_lvalue(p)?);
            }
            Some(LValue::Concat(out, expr.span))
        }
        _ => None,
    }
}

fn record_lvalue_drivers(
    lv: &LValue,
    span: Span,
    is_tristate: bool,
    params: &HashMap<String, i64>,
    signals: &mut BTreeMap<String, SignalMeta>,
) {
    match lv {
        LValue::Ident(name, _) => {
            if let Some(meta) = signals.get_mut(name) {
                meta.drivers.push(DriverInfo {
                    span,
                    is_tristate,
                    bit_slice: None,
                });
            }
        }
        LValue::BitSelect { name, index, .. } => {
            let slice = eval_const_i64(index, params)
                .filter(|&v| v >= 0)
                .map(|v| (v as usize, v as usize));
            if let Some(meta) = signals.get_mut(name) {
                meta.drivers.push(DriverInfo {
                    span,
                    is_tristate,
                    bit_slice: slice,
                });
            }
        }
        LValue::PartSelect { name, msb, lsb, .. } => {
            let slice = match (eval_const_i64(msb, params), eval_const_i64(lsb, params)) {
                (Some(h), Some(l)) if h >= 0 && l >= 0 => {
                    let (hi, lo) = if h >= l {
                        (h as usize, l as usize)
                    } else {
                        (l as usize, h as usize)
                    };
                    Some((hi, lo))
                }
                _ => None,
            };
            if let Some(meta) = signals.get_mut(name) {
                meta.drivers.push(DriverInfo {
                    span,
                    is_tristate,
                    bit_slice: slice,
                });
            }
        }
        LValue::Concat(parts, _) => {
            for p in parts {
                record_lvalue_drivers(p, span, is_tristate, params, signals);
            }
        }
    }
}

fn drivers_overlap(drivers: &[DriverInfo]) -> bool {
    for i in 0..drivers.len() {
        for j in (i + 1)..drivers.len() {
            match (drivers[i].bit_slice, drivers[j].bit_slice) {
                (None, _) | (_, None) => return true,
                (Some((hi1, lo1)), Some((hi2, lo2))) => {
                    if lo1 <= hi2 && lo2 <= hi1 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn record_lvalue_index_reads(
    lv: &LValue,
    params: &HashMap<String, i64>,
    signals: &mut BTreeMap<String, SignalMeta>,
) {
    match lv {
        LValue::Ident(_, _) => {}
        LValue::BitSelect { index, .. } => record_expr_reads(index, params, signals),
        LValue::PartSelect { msb, lsb, .. } => {
            record_expr_reads(msb, params, signals);
            record_expr_reads(lsb, params, signals);
        }
        LValue::Concat(parts, _) => {
            for p in parts {
                record_lvalue_index_reads(p, params, signals);
            }
        }
    }
}

fn record_expr_reads(
    expr: &Expr,
    params: &HashMap<String, i64>,
    signals: &mut BTreeMap<String, SignalMeta>,
) {
    let mut idents = BTreeSet::new();
    collect_expr_idents(expr, params, &mut idents);
    for id in idents {
        if let Some(meta) = signals.get_mut(&id) {
            meta.read_count += 1;
        }
    }
}

fn collect_expr_idents(expr: &Expr, params: &HashMap<String, i64>, out: &mut BTreeSet<String>) {
    match &expr.kind {
        ExprKind::Ident(name) => {
            if !params.contains_key(name) {
                out.insert(name.clone());
            }
        }
        ExprKind::Number(_) => {}
        ExprKind::Unary { operand, .. } => collect_expr_idents(operand, params, out),
        ExprKind::Binary { lhs, rhs, .. } => {
            collect_expr_idents(lhs, params, out);
            collect_expr_idents(rhs, params, out);
        }
        ExprKind::Ternary {
            cond,
            then_expr,
            else_expr,
        } => {
            collect_expr_idents(cond, params, out);
            collect_expr_idents(then_expr, params, out);
            collect_expr_idents(else_expr, params, out);
        }
        ExprKind::Concat(elems) => {
            for e in elems {
                collect_expr_idents(e, params, out);
            }
        }
        ExprKind::Repeat { count, exprs } => {
            collect_expr_idents(count, params, out);
            for e in exprs {
                collect_expr_idents(e, params, out);
            }
        }
        ExprKind::BitSelect { target, index } => {
            collect_expr_idents(target, params, out);
            collect_expr_idents(index, params, out);
        }
        ExprKind::PartSelect { target, msb, lsb } => {
            collect_expr_idents(target, params, out);
            collect_expr_idents(msb, params, out);
            collect_expr_idents(lsb, params, out);
        }
        ExprKind::IndexedPartSelect {
            target,
            base,
            width,
            ..
        } => {
            collect_expr_idents(target, params, out);
            collect_expr_idents(base, params, out);
            collect_expr_idents(width, params, out);
        }
        ExprKind::SystemCall { args, .. } => {
            for a in args {
                collect_expr_idents(a, params, out);
            }
        }
    }
}
