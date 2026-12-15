//! Abstract Syntax Tree for the BitLevel synthesizable Verilog-2005 / SystemVerilog subset.

use bitlevel_core::{LogicVec, PortDir, Span};

/// A parsed Verilog source file containing one or more module definitions.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceFile {
    pub modules: Vec<Module>,
}

/// A parsed Verilog `module ... endmodule` definition.
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub name: String,
    pub span: Span,
    pub params: Vec<ParamDecl>,
    pub ports: Vec<PortDecl>,
    /// True if ports were declared in ANSI style inside the module header.
    pub is_ansi: bool,
    pub items: Vec<ModuleItem>,
}

/// A `parameter` or `localparam` declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamDecl {
    pub name: String,
    pub is_local: bool,
    pub range: Option<Range>,
    pub value: Expr,
    pub span: Span,
}

/// Net or variable storage kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetKind {
    Wire,
    Reg,
    Logic,
    Integer,
}

/// A bit range `[msb:lsb]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Range {
    pub msb: Box<Expr>,
    pub lsb: Box<Expr>,
    pub span: Span,
}

/// A module port declaration (from either ANSI header or non-ANSI body).
#[derive(Debug, Clone, PartialEq)]
pub struct PortDecl {
    pub name: String,
    pub dir: PortDir,
    pub net_kind: NetKind,
    pub signed: bool,
    pub range: Option<Range>,
    pub span: Span,
}

/// A signal/net declaration inside a module body (`wire`, `reg`, `logic`, `integer`).
#[derive(Debug, Clone, PartialEq)]
pub struct NetDecl {
    pub name: String,
    pub net_kind: NetKind,
    pub signed: bool,
    pub range: Option<Range>,
    /// Optional unpacked memory array dimension, e.g. `reg [7:0] mem [0:15];`
    pub array_range: Option<Range>,
    /// Optional inline continuous/default initializer, e.g. `wire y = a & b;`
    pub init: Option<Expr>,
    pub span: Span,
}

/// Top-level items inside a `module ... endmodule` body.
#[derive(Debug, Clone, PartialEq)]
pub enum ModuleItem {
    Param(ParamDecl),
    Port(PortDecl),
    Net(NetDecl),
    Assign(ContinuousAssign),
    Always(AlwaysBlock),
    GateInst(GateInst),
    ModuleInst(ModuleInst),
}

/// Continuous assignment: `assign lhs = rhs;`
#[derive(Debug, Clone, PartialEq)]
pub struct ContinuousAssign {
    pub lhs: LValue,
    pub rhs: Expr,
    pub span: Span,
}

/// Kind of `always` behavioral block.
#[derive(Debug, Clone, PartialEq)]
pub enum AlwaysKind {
    /// `always_comb`
    Comb,
    /// `always @(*)` or `always @*`
    Star,
    /// `always_ff @(...)`
    Ff(Vec<SensitivityItem>),
    /// `always @(...)` with explicit sensitivity list (edges or level signals)
    Event(Vec<SensitivityItem>),
    /// `always_latch`
    Latch,
}

/// Edge trigger polarity for sequential sensitivity lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EdgeKind {
    Posedge,
    Negedge,
}

/// A single item inside `@(...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct SensitivityItem {
    pub edge: Option<EdgeKind>,
    pub signal: String,
    pub span: Span,
}

/// Procedural `always` block.
#[derive(Debug, Clone, PartialEq)]
pub struct AlwaysBlock {
    pub kind: AlwaysKind,
    pub body: Stmt,
    pub span: Span,
}

/// Built-in structural gate primitive kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GateKind {
    Nand,
    And,
    Or,
    Nor,
    Xor,
    Xnor,
    Not,
    Buf,
    Bufif1,
    Bufif0,
    Notif1,
    Notif0,
}

/// Structural gate primitive instantiation, e.g. `nand u1 (y, a, b);`
#[derive(Debug, Clone, PartialEq)]
pub struct GateInst {
    pub kind: GateKind,
    pub name: Option<String>,
    /// First port(s) are output(s), remaining are inputs (for `bufif1`, `(out, in, ctrl)`).
    pub args: Vec<Expr>,
    pub span: Span,
}

/// Submodule instantiation, e.g. `alu #(.W(8)) u_alu (.a(a), .b(b), .y(y));`
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleInst {
    pub module_name: String,
    pub inst_name: String,
    pub param_overrides: Vec<(Option<String>, Expr)>,
    pub connections: Vec<PortConn>,
    pub span: Span,
}

/// A single port connection in a submodule instantiation.
#[derive(Debug, Clone, PartialEq)]
pub enum PortConn {
    Named {
        port: String,
        expr: Option<Expr>,
        span: Span,
    },
    Positional {
        expr: Expr,
        span: Span,
    },
}

/// Procedural statements inside `always` blocks.
#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Block {
        label: Option<String>,
        stmts: Vec<Stmt>,
        span: Span,
    },
    Assign {
        lhs: LValue,
        rhs: Expr,
        non_blocking: bool,
        span: Span,
    },
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
        span: Span,
    },
    Case {
        kind: CaseKind,
        expr: Expr,
        items: Vec<CaseItem>,
        default: Option<Box<Stmt>>,
        span: Span,
    },
    For {
        init_var: String,
        init_expr: Expr,
        cond: Expr,
        step_var: String,
        step_expr: Expr,
        body: Box<Stmt>,
        span: Span,
    },
    Empty(Span),
}

/// Kind of `case` statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaseKind {
    Case,
    Casex,
    Casez,
}

/// One branch of a `case` statement.
#[derive(Debug, Clone, PartialEq)]
pub struct CaseItem {
    pub patterns: Vec<Expr>,
    pub stmt: Stmt,
    pub span: Span,
}

/// Left-hand side target of an assignment.
#[derive(Debug, Clone, PartialEq)]
pub enum LValue {
    Ident(String, Span),
    BitSelect {
        name: String,
        index: Box<Expr>,
        span: Span,
    },
    PartSelect {
        name: String,
        msb: Box<Expr>,
        lsb: Box<Expr>,
        span: Span,
    },
    Concat(Vec<LValue>, Span),
}

impl LValue {
    pub fn span(&self) -> Span {
        match self {
            LValue::Ident(_, s)
            | LValue::BitSelect { span: s, .. }
            | LValue::PartSelect { span: s, .. }
            | LValue::Concat(_, s) => *s,
        }
    }

    /// Collect all base signal identifiers referenced on the LHS.
    pub fn target_names(&self, out: &mut Vec<String>) {
        match self {
            LValue::Ident(n, _)
            | LValue::BitSelect { name: n, .. }
            | LValue::PartSelect { name: n, .. } => {
                if !out.contains(n) {
                    out.push(n.clone());
                }
            }
            LValue::Concat(items, _) => {
                for item in items {
                    item.target_names(out);
                }
            }
        }
    }
}

/// Verilog numeric literal.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberLiteral {
    /// Explicit bit width if sized (e.g. `8'hFF` -> `Some(8)`), or `None` for unsized decimal/fill.
    pub width: Option<usize>,
    pub signed: bool,
    pub value: LogicVec,
    /// True for SystemVerilog fill literals `'0`, `'1`, `'x`, `'z` (expand to context width).
    pub is_fill: bool,
    /// True for unsized plain decimal integers like `0`, `1`, `42` (context-adaptable width).
    pub is_unsized_dec: bool,
}

/// Unary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    Plus,
    Neg,
    BitNot,
    LogNot,
    RedAnd,
    RedNand,
    RedOr,
    RedNor,
    RedXor,
    RedXnor,
}

/// Binary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    BitAnd,
    BitOr,
    BitXor,
    BitXnor,
    LogAnd,
    LogOr,
    Shl,
    Shr,
    Ashl,
    Ashr,
    Eq,
    Neq,
    CaseEq,
    CaseNeq,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Verilog expression node.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

impl Expr {
    pub fn new(kind: ExprKind, span: Span) -> Self {
        Self { kind, span }
    }
}

/// Expression variants.
#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Ident(String),
    Number(NumberLiteral),
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Ternary {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    Concat(Vec<Expr>),
    Repeat {
        count: Box<Expr>,
        exprs: Vec<Expr>,
    },
    BitSelect {
        target: Box<Expr>,
        index: Box<Expr>,
    },
    PartSelect {
        target: Box<Expr>,
        msb: Box<Expr>,
        lsb: Box<Expr>,
    },
    /// Indexed part-select `a[base +: width]` (`ascending = true`) or `a[base -: width]` (`false`).
    IndexedPartSelect {
        target: Box<Expr>,
        base: Box<Expr>,
        width: Box<Expr>,
        ascending: bool,
    },
    /// System function call such as `$clog2(N)`.
    SystemCall {
        name: String,
        args: Vec<Expr>,
    },
}

/// Evaluate a compile-time constant expression using a table of resolved parameter values.
pub fn eval_const_i64(expr: &Expr, params: &std::collections::HashMap<String, i64>) -> Option<i64> {
    match &expr.kind {
        ExprKind::Ident(name) => params.get(name).copied(),
        ExprKind::Number(lit) => lit.value.to_u64().map(|v| v as i64),
        ExprKind::Unary { op, operand } => {
            let v = eval_const_i64(operand, params)?;
            match op {
                UnaryOp::Plus => Some(v),
                UnaryOp::Neg => Some(v.wrapping_neg()),
                UnaryOp::BitNot => Some(!v),
                UnaryOp::LogNot => Some(if v == 0 { 1 } else { 0 }),
                UnaryOp::RedAnd => Some(if v != 0 { 1 } else { 0 }),
                UnaryOp::RedOr => Some(if v != 0 { 1 } else { 0 }),
                UnaryOp::RedXor => Some((v.count_ones() & 1) as i64),
                UnaryOp::RedNand => Some(if v == 0 { 1 } else { 0 }),
                UnaryOp::RedNor => Some(if v == 0 { 1 } else { 0 }),
                UnaryOp::RedXnor => Some(if (v.count_ones() & 1) == 0 { 1 } else { 0 }),
            }
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let a = eval_const_i64(lhs, params)?;
            let b = eval_const_i64(rhs, params)?;
            match op {
                BinaryOp::Add => Some(a.wrapping_add(b)),
                BinaryOp::Sub => Some(a.wrapping_sub(b)),
                BinaryOp::Mul => Some(a.wrapping_mul(b)),
                BinaryOp::Div => (b != 0).then(|| a.wrapping_div(b)),
                BinaryOp::Mod => (b != 0).then(|| a.wrapping_rem(b)),
                BinaryOp::BitAnd => Some(a & b),
                BinaryOp::BitOr => Some(a | b),
                BinaryOp::BitXor => Some(a ^ b),
                BinaryOp::BitXnor => Some(!(a ^ b)),
                BinaryOp::LogAnd => Some(if a != 0 && b != 0 { 1 } else { 0 }),
                BinaryOp::LogOr => Some(if a != 0 || b != 0 { 1 } else { 0 }),
                BinaryOp::Shl | BinaryOp::Ashl => Some(a.wrapping_shl((b & 63) as u32)),
                BinaryOp::Shr => Some(((a as u64).wrapping_shr((b & 63) as u32)) as i64),
                BinaryOp::Ashr => Some(a.wrapping_shr((b & 63) as u32)),
                BinaryOp::Eq | BinaryOp::CaseEq => Some(if a == b { 1 } else { 0 }),
                BinaryOp::Neq | BinaryOp::CaseNeq => Some(if a != b { 1 } else { 0 }),
                BinaryOp::Lt => Some(if a < b { 1 } else { 0 }),
                BinaryOp::Le => Some(if a <= b { 1 } else { 0 }),
                BinaryOp::Gt => Some(if a > b { 1 } else { 0 }),
                BinaryOp::Ge => Some(if a >= b { 1 } else { 0 }),
            }
        }
        ExprKind::Ternary {
            cond,
            then_expr,
            else_expr,
        } => {
            let c = eval_const_i64(cond, params)?;
            if c != 0 {
                eval_const_i64(then_expr, params)
            } else {
                eval_const_i64(else_expr, params)
            }
        }
        ExprKind::SystemCall { name, args } if name == "clog2" && args.len() == 1 => {
            let v = eval_const_i64(&args[0], params)?;
            if v <= 1 {
                Some(0)
            } else {
                Some((64 - ((v - 1) as u64).leading_zeros()) as i64)
            }
        }
        _ => None,
    }
}

/// Evaluate `[msb:lsb]` into `(msb, lsb, width)` with `msb >= lsb`.
pub fn eval_range(
    range: &Range,
    params: &std::collections::HashMap<String, i64>,
) -> Option<(usize, usize, usize)> {
    let msb = eval_const_i64(&range.msb, params)?;
    let lsb = eval_const_i64(&range.lsb, params)?;
    if msb < 0 || lsb < 0 {
        return None;
    }
    let (hi, lo) = if msb >= lsb {
        (msb as usize, lsb as usize)
    } else {
        (lsb as usize, msb as usize)
    };
    Some((hi, lo, hi - lo + 1))
}

/// Collect parameter values in declaration order (header params + body params/localparams).
pub fn collect_module_params(
    module: &Module,
    overrides: &std::collections::HashMap<String, i64>,
) -> std::collections::HashMap<String, i64> {
    let mut params = std::collections::HashMap::new();
    for p in &module.params {
        if let Some(&ov) = overrides.get(&p.name) {
            params.insert(p.name.clone(), ov);
        } else if let Some(val) = eval_const_i64(&p.value, &params) {
            params.insert(p.name.clone(), val);
        }
    }
    for item in &module.items {
        if let ModuleItem::Param(p) = item {
            if !p.is_local {
                if let Some(&ov) = overrides.get(&p.name) {
                    params.insert(p.name.clone(), ov);
                    continue;
                }
            }
            if let Some(val) = eval_const_i64(&p.value, &params) {
                params.insert(p.name.clone(), val);
            }
        }
    }
    params
}
