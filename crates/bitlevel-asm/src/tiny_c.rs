//! Transparent **Tiny-C -> Three-Address IR -> BL-16 Assembly** educational compiler.
//!
//! Designed for BitLevel Tier 5 so learners can inspect every lowering stage side by side
//! with live line-to-line span highlighting (`c_line_to_ir` and `c_line_to_asm`).

use crate::bl16;
use bitlevel_core::{
    AssembledProgram, CustomIsaTable, Diagnostic, ProgramTarget, SourceKind, Span,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Complete output of compiling a Tiny-C program through Three-Address IR to `BL-16` machine code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompiledTinyC {
    /// Human-readable Three-Address IR listing (1-based line numbers match `c_line_to_ir`).
    pub ir_listing: String,
    /// Commented `BL-16` assembly listing (1-based line numbers match `c_line_to_asm`).
    pub asm_listing: String,
    /// Assembled `BL-16` machine image, symbols, source map, and diagnostics.
    pub program: AssembledProgram,
    /// Maps 1-based Tiny-C source lines to corresponding 1-based lines in `ir_listing`.
    pub c_line_to_ir: BTreeMap<usize, Vec<usize>>,
    /// Maps 1-based Tiny-C source lines to corresponding 1-based lines in `asm_listing`.
    pub c_line_to_asm: BTreeMap<usize, Vec<usize>>,
}

impl CompiledTinyC {
    pub fn has_errors(&self) -> bool {
        self.program.has_errors()
    }
}

/// Compile Tiny-C source to Three-Address IR and canonical `BL-16` machine code.
pub fn compile_tiny_c(source: &str) -> CompiledTinyC {
    compile_tiny_c_with_isa(source, &CustomIsaTable::default())
}

/// Compile Tiny-C source to Three-Address IR and `BL-16` machine code using a [`CustomIsaTable`].
pub fn compile_tiny_c_with_isa(source: &str, custom_isa: &CustomIsaTable) -> CompiledTinyC {
    let mut diagnostics = Vec::new();

    // Stage 1: Lex
    let tokens = lex(source, &mut diagnostics);
    if diagnostics.iter().any(Diagnostic::is_error) {
        return error_result(diagnostics);
    }

    // Stage 2: Parse
    let mut parser = Parser::new(&tokens);
    let program_ast = parser.parse_program();
    diagnostics.extend(parser.diagnostics);
    if diagnostics.iter().any(Diagnostic::is_error) {
        return error_result(diagnostics);
    }

    // Stage 3: Semantic check
    let mut sem = SemanticChecker::new();
    sem.check_program(&program_ast);
    diagnostics.extend(sem.diagnostics);
    if diagnostics.iter().any(Diagnostic::is_error) {
        return error_result(diagnostics);
    }

    // Stage 4: Lower AST -> Three-Address IR
    let mut ir_gen = IrGenerator::new();
    let ir_module = ir_gen.lower_program(&program_ast);
    let (ir_listing, c_line_to_ir) = format_ir_listing(&ir_module);

    // Stage 5: Register Allocation & BL-16 Assembly Codegen
    let mut codegen = Bl16Codegen::new(&ir_module);
    let (asm_listing, c_line_to_asm) = codegen.generate(source);

    // Stage 6: Assemble BL-16 listing into machine words
    let mut assembled = bl16::assemble_bl16_with_isa(&asm_listing, custom_isa);
    assembled.ir_listing = Some(ir_listing.clone());
    assembled.asm_listing = Some(asm_listing.clone());
    if !diagnostics.is_empty() {
        let mut merged = diagnostics;
        merged.extend(assembled.diagnostics);
        assembled.diagnostics = merged;
    }

    CompiledTinyC {
        ir_listing,
        asm_listing,
        program: assembled,
        c_line_to_ir,
        c_line_to_asm,
    }
}

fn error_result(diagnostics: Vec<Diagnostic>) -> CompiledTinyC {
    CompiledTinyC {
        ir_listing: String::new(),
        asm_listing: String::new(),
        program: AssembledProgram {
            target: ProgramTarget::Bl16,
            words: Vec::new(),
            source_map: Vec::new(),
            symbols: BTreeMap::new(),
            ir_listing: None,
            asm_listing: None,
            diagnostics,
        },
        c_line_to_ir: BTreeMap::new(),
        c_line_to_asm: BTreeMap::new(),
    }
}

// ===========================================================================
// Stage 1: Lexer
// ===========================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokKind {
    // Keywords
    Int,
    Uint16,
    Void,
    If,
    Else,
    While,
    For,
    Return,
    Asm,
    Volatile,
    Const,
    // Literals & Idents
    Ident(String),
    Number(i32),
    Str(String),
    // Delimiters
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semi,
    Comma,
    // Operators
    Plus,
    Minus,
    Star,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Bang,
    Shl,
    Shr,
    Eq,
    EqEq,
    BangEq,
    Lt,
    Le,
    Gt,
    Ge,
    AmpAmp,
    PipePipe,
    PlusEq,
    MinusEq,
    AmpEq,
    PipeEq,
    CaretEq,
    ShlEq,
    ShrEq,
    PlusPlus,
    MinusMinus,
    Eof,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokKind,
    span: Span,
}

fn lex(source: &str, diagnostics: &mut Vec<Diagnostic>) -> Vec<Token> {
    let mut tokens = Vec::new();
    let bytes = source.as_bytes();
    let mut i = 0;
    let mut line = 1usize;
    let mut col = 1usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            col = 1;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            col += 1;
            i += 1;
            continue;
        }
        // Single-line comment
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let start_span = Span::point(line, col);
            i += 2;
            col += 2;
            let mut closed = false;
            while i + 1 < bytes.len() {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    col += 2;
                    closed = true;
                    break;
                }
                if bytes[i] == b'\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
            }
            if !closed {
                diagnostics.push(
                    Diagnostic::error(SourceKind::TinyC, "C-E001", "Unterminated `/* ... */` block comment")
                        .with_span(start_span)
                        .with_hint("Close the block comment with `*/`."),
                );
                break;
            }
            continue;
        }

        let start_col = col;
        let span = Span::point(line, start_col);

        // String literal (used by `asm("...")`)
        if b == b'"' {
            i += 1;
            col += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < bytes.len() {
                let c = bytes[i];
                if c == b'"' {
                    i += 1;
                    col += 1;
                    closed = true;
                    break;
                }
                if c == b'\\' && i + 1 < bytes.len() {
                    let esc = bytes[i + 1];
                    match esc {
                        b'n' => s.push('\n'),
                        b't' => s.push('\t'),
                        b'r' => s.push('\r'),
                        b'\\' => s.push('\\'),
                        b'"' => s.push('"'),
                        other => s.push(other as char),
                    }
                    i += 2;
                    col += 2;
                    continue;
                }
                if c == b'\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                s.push(c as char);
                i += 1;
            }
            if !closed {
                diagnostics.push(
                    Diagnostic::error(SourceKind::TinyC, "C-E002", "Unterminated string literal")
                        .with_span(span),
                );
            } else {
                tokens.push(Token {
                    kind: TokKind::Str(s),
                    span,
                });
            }
            continue;
        }

        // Char literal `'A'`
        if b == b'\'' {
            i += 1;
            col += 1;
            let val = if i < bytes.len() && bytes[i] == b'\\' && i + 1 < bytes.len() {
                let esc = bytes[i + 1];
                i += 2;
                col += 2;
                match esc {
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'r' => b'\r',
                    b'0' => 0,
                    b'\\' => b'\\',
                    b'\'' => b'\'',
                    other => other,
                }
            } else if i < bytes.len() {
                let c = bytes[i];
                i += 1;
                col += 1;
                c
            } else {
                0
            };
            if bytes.get(i) == Some(&b'\'') {
                i += 1;
                col += 1;
                tokens.push(Token {
                    kind: TokKind::Number(val as i32),
                    span,
                });
            } else {
                diagnostics.push(
                    Diagnostic::error(SourceKind::TinyC, "C-E003", "Unterminated character literal")
                        .with_span(span),
                );
            }
            continue;
        }

        // Number literal
        if b.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            let raw = &source[start..i];
            let clean: String = raw.chars().filter(|&c| c != '_').collect();
            let parsed = if let Some(hex) = clean
                .strip_prefix("0x")
                .or_else(|| clean.strip_prefix("0X"))
            {
                i32::from_str_radix(hex, 16)
            } else if let Some(bin) = clean
                .strip_prefix("0b")
                .or_else(|| clean.strip_prefix("0B"))
            {
                i32::from_str_radix(bin, 2)
            } else {
                clean.parse::<i32>()
            };
            match parsed {
                Ok(n) => tokens.push(Token {
                    kind: TokKind::Number(n),
                    span,
                }),
                Err(_) => diagnostics.push(
                    Diagnostic::error(
                        SourceKind::TinyC,
                        "C-E004",
                        format!("Invalid integer literal `{raw}`"),
                    )
                    .with_span(span),
                ),
            }
            continue;
        }

        // Identifier / keyword
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            let ident = &source[start..i];
            let kind = match ident {
                "int" | "int16_t" => TokKind::Int,
                "uint16_t" | "unsigned" => TokKind::Uint16,
                "void" => TokKind::Void,
                "if" => TokKind::If,
                "else" => TokKind::Else,
                "while" => TokKind::While,
                "for" => TokKind::For,
                "return" => TokKind::Return,
                "asm" | "__asm__" => TokKind::Asm,
                "volatile" => TokKind::Volatile,
                "const" => TokKind::Const,
                _ => TokKind::Ident(ident.to_string()),
            };
            tokens.push(Token { kind, span });
            continue;
        }

        // Multi-char operators (3-char, then 2-char, then 1-char)
        let rem = &source[i..];
        let matched: Option<(TokKind, usize)> = if rem.starts_with("<<=") {
            Some((TokKind::ShlEq, 3))
        } else if rem.starts_with(">>=") {
            Some((TokKind::ShrEq, 3))
        } else if rem.starts_with("<<") {
            Some((TokKind::Shl, 2))
        } else if rem.starts_with(">>") {
            Some((TokKind::Shr, 2))
        } else if rem.starts_with("==") {
            Some((TokKind::EqEq, 2))
        } else if rem.starts_with("!=") {
            Some((TokKind::BangEq, 2))
        } else if rem.starts_with("<=") {
            Some((TokKind::Le, 2))
        } else if rem.starts_with(">=") {
            Some((TokKind::Ge, 2))
        } else if rem.starts_with("&&") {
            Some((TokKind::AmpAmp, 2))
        } else if rem.starts_with("||") {
            Some((TokKind::PipePipe, 2))
        } else if rem.starts_with("++") {
            Some((TokKind::PlusPlus, 2))
        } else if rem.starts_with("--") {
            Some((TokKind::MinusMinus, 2))
        } else if rem.starts_with("+=") {
            Some((TokKind::PlusEq, 2))
        } else if rem.starts_with("-=") {
            Some((TokKind::MinusEq, 2))
        } else if rem.starts_with("&=") {
            Some((TokKind::AmpEq, 2))
        } else if rem.starts_with("|=") {
            Some((TokKind::PipeEq, 2))
        } else if rem.starts_with("^=") {
            Some((TokKind::CaretEq, 2))
        } else {
            match b {
                b'(' => Some((TokKind::LParen, 1)),
                b')' => Some((TokKind::RParen, 1)),
                b'{' => Some((TokKind::LBrace, 1)),
                b'}' => Some((TokKind::RBrace, 1)),
                b'[' => Some((TokKind::LBracket, 1)),
                b']' => Some((TokKind::RBracket, 1)),
                b';' => Some((TokKind::Semi, 1)),
                b',' => Some((TokKind::Comma, 1)),
                b'+' => Some((TokKind::Plus, 1)),
                b'-' => Some((TokKind::Minus, 1)),
                b'*' => Some((TokKind::Star, 1)),
                b'&' => Some((TokKind::Amp, 1)),
                b'|' => Some((TokKind::Pipe, 1)),
                b'^' => Some((TokKind::Caret, 1)),
                b'~' => Some((TokKind::Tilde, 1)),
                b'!' => Some((TokKind::Bang, 1)),
                b'=' => Some((TokKind::Eq, 1)),
                b'<' => Some((TokKind::Lt, 1)),
                b'>' => Some((TokKind::Gt, 1)),
                _ => None,
            }
        };

        if let Some((kind, len)) = matched {
            tokens.push(Token { kind, span });
            i += len;
            col += len;
        } else {
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::TinyC,
                    "C-E005",
                    format!("Unexpected character `{}`", b as char),
                )
                .with_span(span),
            );
            i += 1;
            col += 1;
        }
    }

    tokens.push(Token {
        kind: TokKind::Eof,
        span: Span::point(line, col),
    });
    tokens
}

// ===========================================================================
// Stage 2: AST & Recursive-Descent Parser
// ===========================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
enum CType {
    Void,
    Int,
    Uint16,
    Ptr(Box<CType>),
    Array(Box<CType>, usize),
}

#[derive(Debug, Clone)]
struct ProgramAst {
    globals: Vec<GlobalDecl>,
    functions: Vec<FuncDecl>,
}

#[derive(Debug, Clone)]
struct GlobalDecl {
    name: String,
    ty: CType,
    init: GlobalInit,
    span: Span,
}

#[derive(Debug, Clone)]
enum GlobalInit {
    Zero,
    Scalar(i32),
    Array(Vec<i32>),
}

#[derive(Debug, Clone)]
struct Param {
    name: String,
    ty: CType,
    span: Span,
}

#[derive(Debug, Clone)]
struct FuncDecl {
    name: String,
    ret_ty: CType,
    params: Vec<Param>,
    body: Vec<Stmt>,
    span: Span,
}

#[derive(Debug, Clone)]
enum Stmt {
    Block(Vec<Stmt>),
    VarDecl {
        name: String,
        ty: CType,
        init: Option<VarInit>,
        span: Span,
    },
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
        span: Span,
    },
    While {
        cond: Expr,
        body: Box<Stmt>,
        span: Span,
    },
    For {
        init: Option<Box<Stmt>>,
        cond: Option<Expr>,
        step: Option<Expr>,
        body: Box<Stmt>,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    InlineAsm {
        code: String,
        span: Span,
    },
    Expr(Expr),
}

#[derive(Debug, Clone)]
enum VarInit {
    Scalar(Expr),
    Array(Vec<Expr>),
}

#[derive(Debug, Clone)]
struct Expr {
    kind: ExprKind,
    span: Span,
}

#[derive(Debug, Clone)]
enum ExprKind {
    IntLit(i32),
    Var(String),
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Assign {
        target: Box<Expr>,
        value: Box<Expr>,
    },
    CompoundAssign {
        op: BinOp,
        target: Box<Expr>,
        value: Box<Expr>,
    },
    PreIncDec {
        is_inc: bool,
        target: Box<Expr>,
    },
    PostIncDec {
        is_inc: bool,
        target: Box<Expr>,
    },
    Deref(Box<Expr>),
    AddrOf(Box<Expr>),
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
    },
    Call {
        callee: String,
        args: Vec<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnaryOp {
    Neg,
    BitNot,
    LogNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinOp {
    Add,
    Sub,
    Mul,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LogAnd,
    LogOr,
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    diagnostics: Vec<Diagnostic>,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self {
            tokens,
            pos: 0,
            diagnostics: Vec::new(),
        }
    }

    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn peek_kind(&self) -> &TokKind {
        &self.peek().kind
    }

    fn advance(&mut self) -> &'a Token {
        let cur = self.pos;
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        self.tokens
            .get(cur)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn is_eof(&self) -> bool {
        matches!(self.peek_kind(), TokKind::Eof)
    }

    fn check(&self, kind: &TokKind) -> bool {
        self.peek_kind() == kind
    }

    fn consume(&mut self, kind: &TokKind) -> bool {
        if self.check(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokKind, desc: &str) -> Result<Span, ()> {
        if self.check(kind) {
            let span = self.peek().span;
            self.advance();
            Ok(span)
        } else {
            let span = self.peek().span;
            self.diagnostics.push(
                Diagnostic::error(
                    SourceKind::TinyC,
                    "C-E010",
                    format!("Expected {desc}, found `{:?}`", self.peek_kind()),
                )
                .with_span(span),
            );
            Err(())
        }
    }

    fn expect_ident(&mut self) -> Result<(String, Span), ()> {
        let tok = self.peek().clone();
        if let TokKind::Ident(name) = tok.kind {
            self.advance();
            Ok((name, tok.span))
        } else {
            self.diagnostics.push(
                Diagnostic::error(
                    SourceKind::TinyC,
                    "C-E011",
                    format!("Expected identifier, found `{:?}`", tok.kind),
                )
                .with_span(tok.span),
            );
            Err(())
        }
    }

    fn is_type_start(&self) -> bool {
        matches!(
            self.peek_kind(),
            TokKind::Int | TokKind::Uint16 | TokKind::Void | TokKind::Volatile | TokKind::Const
        )
    }

    fn parse_base_type(&mut self) -> Result<CType, ()> {
        while matches!(self.peek_kind(), TokKind::Volatile | TokKind::Const) {
            self.advance();
        }
        let mut ty = match self.peek_kind() {
            TokKind::Int => {
                self.advance();
                CType::Int
            }
            TokKind::Uint16 => {
                self.advance();
                // Allow `unsigned int`
                let _ = self.consume(&TokKind::Int);
                CType::Uint16
            }
            TokKind::Void => {
                self.advance();
                CType::Void
            }
            other => {
                let span = self.peek().span;
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::TinyC,
                        "C-E012",
                        format!("Expected type (`int`, `uint16_t`, or `void`), found `{other:?}`"),
                    )
                    .with_span(span),
                );
                return Err(());
            }
        };
        while self.consume(&TokKind::Star) {
            ty = CType::Ptr(Box::new(ty));
        }
        Ok(ty)
    }

    fn parse_program(&mut self) -> ProgramAst {
        let mut globals = Vec::new();
        let mut functions = Vec::new();

        while !self.is_eof() {
            let start_span = self.peek().span;
            let Ok(base_ty) = self.parse_base_type() else {
                self.advance();
                continue;
            };
            let Ok((name, name_span)) = self.expect_ident() else {
                self.sync_top_level();
                continue;
            };

            if self.consume(&TokKind::LParen) {
                // Function declaration
                let mut params = Vec::new();
                if !self.check(&TokKind::RParen) {
                    loop {
                        let p_span = self.peek().span;
                        let Ok(mut p_ty) = self.parse_base_type() else {
                            break;
                        };
                        if p_ty == CType::Void && self.check(&TokKind::RParen) && params.is_empty()
                        {
                            break;
                        }
                        let Ok((p_name, _)) = self.expect_ident() else {
                            break;
                        };
                        if self.consume(&TokKind::LBracket) {
                            let _ = self.consume(&TokKind::RBracket);
                            p_ty = CType::Ptr(Box::new(p_ty));
                        }
                        params.push(Param {
                            name: p_name,
                            ty: p_ty,
                            span: p_span,
                        });
                        if !self.consume(&TokKind::Comma) {
                            break;
                        }
                    }
                }
                if self.expect(&TokKind::RParen, "`)`").is_err() {
                    self.sync_top_level();
                    continue;
                }
                if self.consume(&TokKind::Semi) {
                    // Forward prototype declaration — skip body
                    continue;
                }
                let Ok(body) = self.parse_block_stmts() else {
                    self.sync_top_level();
                    continue;
                };
                functions.push(FuncDecl {
                    name,
                    ret_ty: base_ty,
                    params,
                    body,
                    span: start_span,
                });
            } else {
                // Global variable or array
                let mut ty = base_ty;
                if self.consume(&TokKind::LBracket) {
                    let len = match self.peek_kind() {
                        TokKind::Number(n) if *n > 0 => {
                            let n = *n as usize;
                            self.advance();
                            n
                        }
                        _ => {
                            let sp = self.peek().span;
                            self.diagnostics.push(
                                Diagnostic::error(
                                    SourceKind::TinyC,
                                    "C-E013",
                                    "Global array requires a positive constant integer size",
                                )
                                .with_span(sp),
                            );
                            1
                        }
                    };
                    let _ = self.expect(&TokKind::RBracket, "`]`");
                    ty = CType::Array(Box::new(ty), len);
                }

                let mut init = GlobalInit::Zero;
                if self.consume(&TokKind::Eq) {
                    if self.consume(&TokKind::LBrace) {
                        let mut vals = Vec::new();
                        if !self.check(&TokKind::RBrace) {
                            loop {
                                if let Ok(v) = self.parse_const_int() {
                                    vals.push(v);
                                }
                                if !self.consume(&TokKind::Comma) {
                                    break;
                                }
                                if self.check(&TokKind::RBrace) {
                                    break;
                                }
                            }
                        }
                        let _ = self.expect(&TokKind::RBrace, "`}`");
                        init = GlobalInit::Array(vals);
                    } else if let Ok(v) = self.parse_const_int() {
                        init = GlobalInit::Scalar(v);
                    }
                }
                let _ = self.expect(&TokKind::Semi, "`;`");
                globals.push(GlobalDecl {
                    name,
                    ty,
                    init,
                    span: name_span,
                });
            }
        }

        ProgramAst { globals, functions }
    }

    fn parse_const_int(&mut self) -> Result<i32, ()> {
        let neg = self.consume(&TokKind::Minus);
        if let TokKind::Number(n) = self.peek_kind().clone() {
            self.advance();
            Ok(if neg { -n } else { n })
        } else {
            let sp = self.peek().span;
            self.diagnostics.push(
                Diagnostic::error(
                    SourceKind::TinyC,
                    "C-E014",
                    "Expected constant integer initializer",
                )
                .with_span(sp),
            );
            Err(())
        }
    }

    fn sync_top_level(&mut self) {
        while !self.is_eof() {
            if self.consume(&TokKind::RBrace) || self.consume(&TokKind::Semi) {
                break;
            }
            self.advance();
        }
    }

    fn parse_block_stmts(&mut self) -> Result<Vec<Stmt>, ()> {
        self.expect(&TokKind::LBrace, "`{`")?;
        let mut stmts = Vec::new();
        while !self.is_eof() && !self.check(&TokKind::RBrace) {
            if let Ok(stmt) = self.parse_stmt() {
                stmts.push(stmt);
            } else {
                while !self.is_eof()
                    && !self.check(&TokKind::Semi)
                    && !self.check(&TokKind::RBrace)
                {
                    self.advance();
                }
                let _ = self.consume(&TokKind::Semi);
            }
        }
        self.expect(&TokKind::RBrace, "`}`")?;
        Ok(stmts)
    }

    fn parse_stmt(&mut self) -> Result<Stmt, ()> {
        let span = self.peek().span;
        match self.peek_kind() {
            TokKind::LBrace => Ok(Stmt::Block(self.parse_block_stmts()?)),
            TokKind::If => {
                self.advance();
                self.expect(&TokKind::LParen, "`(`")?;
                let cond = self.parse_expr()?;
                self.expect(&TokKind::RParen, "`)`")?;
                let then_branch = Box::new(self.parse_stmt()?);
                let else_branch = if self.consume(&TokKind::Else) {
                    Some(Box::new(self.parse_stmt()?))
                } else {
                    None
                };
                Ok(Stmt::If {
                    cond,
                    then_branch,
                    else_branch,
                    span,
                })
            }
            TokKind::While => {
                self.advance();
                self.expect(&TokKind::LParen, "`(`")?;
                let cond = self.parse_expr()?;
                self.expect(&TokKind::RParen, "`)`")?;
                let body = Box::new(self.parse_stmt()?);
                Ok(Stmt::While { cond, body, span })
            }
            TokKind::For => {
                self.advance();
                self.expect(&TokKind::LParen, "`(`")?;
                let init = if self.consume(&TokKind::Semi) {
                    None
                } else if self.is_type_start() {
                    Some(Box::new(self.parse_var_decl(true)?))
                } else {
                    let e = self.parse_expr()?;
                    self.expect(&TokKind::Semi, "`;`")?;
                    Some(Box::new(Stmt::Expr(e)))
                };
                let cond = if self.check(&TokKind::Semi) {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                self.expect(&TokKind::Semi, "`;`")?;
                let step = if self.check(&TokKind::RParen) {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                self.expect(&TokKind::RParen, "`)`")?;
                let body = Box::new(self.parse_stmt()?);
                Ok(Stmt::For {
                    init,
                    cond,
                    step,
                    body,
                    span,
                })
            }
            TokKind::Return => {
                self.advance();
                let value = if self.check(&TokKind::Semi) {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                self.expect(&TokKind::Semi, "`;`")?;
                Ok(Stmt::Return { value, span })
            }
            TokKind::Asm => {
                self.advance();
                self.expect(&TokKind::LParen, "`(`")?;
                let code = match self.peek_kind().clone() {
                    TokKind::Str(s) => {
                        self.advance();
                        s
                    }
                    other => {
                        let sp = self.peek().span;
                        self.diagnostics.push(
                            Diagnostic::error(
                                SourceKind::TinyC,
                                "C-E015",
                                format!("`asm(...)` expects a string literal, found `{other:?}`"),
                            )
                            .with_span(sp)
                            .with_hint(r#"Example: `asm("nop");`"#),
                        );
                        return Err(());
                    }
                };
                self.expect(&TokKind::RParen, "`)`")?;
                self.expect(&TokKind::Semi, "`;`")?;
                Ok(Stmt::InlineAsm { code, span })
            }
            _ if self.is_type_start() => self.parse_var_decl(true),
            _ => {
                let expr = self.parse_expr()?;
                self.expect(&TokKind::Semi, "`;`")?;
                Ok(Stmt::Expr(expr))
            }
        }
    }

    fn parse_var_decl(&mut self, expect_semi: bool) -> Result<Stmt, ()> {
        let span = self.peek().span;
        let mut ty = self.parse_base_type()?;
        let (name, _) = self.expect_ident()?;
        if self.consume(&TokKind::LBracket) {
            let len = match self.peek_kind() {
                TokKind::Number(n) if *n > 0 => {
                    let n = *n as usize;
                    self.advance();
                    n
                }
                _ => {
                    let sp = self.peek().span;
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::TinyC,
                            "C-E013",
                            "Local array requires a positive constant integer size",
                        )
                        .with_span(sp),
                    );
                    1
                }
            };
            self.expect(&TokKind::RBracket, "`]`")?;
            ty = CType::Array(Box::new(ty), len);
        }
        let init = if self.consume(&TokKind::Eq) {
            if self.consume(&TokKind::LBrace) {
                let mut exprs = Vec::new();
                if !self.check(&TokKind::RBrace) {
                    loop {
                        exprs.push(self.parse_expr()?);
                        if !self.consume(&TokKind::Comma) {
                            break;
                        }
                        if self.check(&TokKind::RBrace) {
                            break;
                        }
                    }
                }
                self.expect(&TokKind::RBrace, "`}`")?;
                Some(VarInit::Array(exprs))
            } else {
                Some(VarInit::Scalar(self.parse_expr()?))
            }
        } else {
            None
        };
        if expect_semi {
            self.expect(&TokKind::Semi, "`;`")?;
        }
        Ok(Stmt::VarDecl {
            name,
            ty,
            init,
            span,
        })
    }

    fn parse_expr(&mut self) -> Result<Expr, ()> {
        self.parse_assign()
    }

    fn parse_assign(&mut self) -> Result<Expr, ()> {
        let lhs = self.parse_log_or()?;
        let op = match self.peek_kind() {
            TokKind::Eq => {
                let span = self.peek().span;
                self.advance();
                let rhs = self.parse_assign()?;
                return Ok(Expr {
                    kind: ExprKind::Assign {
                        target: Box::new(lhs),
                        value: Box::new(rhs),
                    },
                    span,
                });
            }
            TokKind::PlusEq => Some(BinOp::Add),
            TokKind::MinusEq => Some(BinOp::Sub),
            TokKind::AmpEq => Some(BinOp::BitAnd),
            TokKind::PipeEq => Some(BinOp::BitOr),
            TokKind::CaretEq => Some(BinOp::BitXor),
            TokKind::ShlEq => Some(BinOp::Shl),
            TokKind::ShrEq => Some(BinOp::Shr),
            _ => None,
        };
        if let Some(bin_op) = op {
            let span = self.peek().span;
            self.advance();
            let rhs = self.parse_assign()?;
            return Ok(Expr {
                kind: ExprKind::CompoundAssign {
                    op: bin_op,
                    target: Box::new(lhs),
                    value: Box::new(rhs),
                },
                span,
            });
        }
        Ok(lhs)
    }

    fn parse_log_or(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_log_and()?;
        while self.check(&TokKind::PipePipe) {
            let span = self.peek().span;
            self.advance();
            let rhs = self.parse_log_and()?;
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::LogOr,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_log_and(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_bit_or()?;
        while self.check(&TokKind::AmpAmp) {
            let span = self.peek().span;
            self.advance();
            let rhs = self.parse_bit_or()?;
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::LogAnd,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_bit_or(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_bit_xor()?;
        while self.check(&TokKind::Pipe) {
            let span = self.peek().span;
            self.advance();
            let rhs = self.parse_bit_xor()?;
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::BitOr,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_bit_xor(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_bit_and()?;
        while self.check(&TokKind::Caret) {
            let span = self.peek().span;
            self.advance();
            let rhs = self.parse_bit_and()?;
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::BitXor,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_bit_and(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_equality()?;
        while self.check(&TokKind::Amp) {
            let span = self.peek().span;
            self.advance();
            let rhs = self.parse_equality()?;
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::BitAnd,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_equality(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_relational()?;
        loop {
            let op = match self.peek_kind() {
                TokKind::EqEq => BinOp::Eq,
                TokKind::BangEq => BinOp::Ne,
                _ => break,
            };
            let span = self.peek().span;
            self.advance();
            let rhs = self.parse_relational()?;
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_relational(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_shift()?;
        loop {
            let op = match self.peek_kind() {
                TokKind::Lt => BinOp::Lt,
                TokKind::Le => BinOp::Le,
                TokKind::Gt => BinOp::Gt,
                TokKind::Ge => BinOp::Ge,
                _ => break,
            };
            let span = self.peek().span;
            self.advance();
            let rhs = self.parse_shift()?;
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_add()?;
        loop {
            let op = match self.peek_kind() {
                TokKind::Shl => BinOp::Shl,
                TokKind::Shr => BinOp::Shr,
                _ => break,
            };
            let span = self.peek().span;
            self.advance();
            let rhs = self.parse_add()?;
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_mul()?;
        loop {
            let op = match self.peek_kind() {
                TokKind::Plus => BinOp::Add,
                TokKind::Minus => BinOp::Sub,
                _ => break,
            };
            let span = self.peek().span;
            self.advance();
            let rhs = self.parse_mul()?;
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_unary()?;
        while self.check(&TokKind::Star) {
            let span = self.peek().span;
            self.advance();
            let rhs = self.parse_unary()?;
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, ()> {
        let span = self.peek().span;
        // Support C-style casts like `(uint16_t *)0xFF00` or `(int)x`
        if self.check(&TokKind::LParen) && self.is_cast_ahead() {
            self.advance(); // `(`
            let _ = self.parse_base_type()?;
            self.expect(&TokKind::RParen, "`)`")?;
            return self.parse_unary();
        }
        match self.peek_kind() {
            TokKind::Minus => {
                self.advance();
                let operand = self.parse_unary()?;
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Neg,
                        operand: Box::new(operand),
                    },
                    span,
                })
            }
            TokKind::Plus => {
                self.advance();
                self.parse_unary()
            }
            TokKind::Tilde => {
                self.advance();
                let operand = self.parse_unary()?;
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::BitNot,
                        operand: Box::new(operand),
                    },
                    span,
                })
            }
            TokKind::Bang => {
                self.advance();
                let operand = self.parse_unary()?;
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::LogNot,
                        operand: Box::new(operand),
                    },
                    span,
                })
            }
            TokKind::Star => {
                self.advance();
                let operand = self.parse_unary()?;
                Ok(Expr {
                    kind: ExprKind::Deref(Box::new(operand)),
                    span,
                })
            }
            TokKind::Amp => {
                self.advance();
                let operand = self.parse_unary()?;
                Ok(Expr {
                    kind: ExprKind::AddrOf(Box::new(operand)),
                    span,
                })
            }
            TokKind::PlusPlus => {
                self.advance();
                let target = self.parse_unary()?;
                Ok(Expr {
                    kind: ExprKind::PreIncDec {
                        is_inc: true,
                        target: Box::new(target),
                    },
                    span,
                })
            }
            TokKind::MinusMinus => {
                self.advance();
                let target = self.parse_unary()?;
                Ok(Expr {
                    kind: ExprKind::PreIncDec {
                        is_inc: false,
                        target: Box::new(target),
                    },
                    span,
                })
            }
            _ => self.parse_postfix(),
        }
    }

    fn is_cast_ahead(&self) -> bool {
        matches!(
            self.tokens.get(self.pos + 1).map(|t| &t.kind),
            Some(
                TokKind::Int
                    | TokKind::Uint16
                    | TokKind::Void
                    | TokKind::Volatile
                    | TokKind::Const
            )
        )
    }

    fn parse_postfix(&mut self) -> Result<Expr, ()> {
        let mut expr = self.parse_primary()?;
        loop {
            let span = self.peek().span;
            if self.consume(&TokKind::LBracket) {
                let index = self.parse_expr()?;
                self.expect(&TokKind::RBracket, "`]`")?;
                expr = Expr {
                    kind: ExprKind::Index {
                        base: Box::new(expr),
                        index: Box::new(index),
                    },
                    span,
                };
            } else if self.consume(&TokKind::PlusPlus) {
                expr = Expr {
                    kind: ExprKind::PostIncDec {
                        is_inc: true,
                        target: Box::new(expr),
                    },
                    span,
                };
            } else if self.consume(&TokKind::MinusMinus) {
                expr = Expr {
                    kind: ExprKind::PostIncDec {
                        is_inc: false,
                        target: Box::new(expr),
                    },
                    span,
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, ()> {
        let tok = self.peek().clone();
        match tok.kind {
            TokKind::Number(n) => {
                self.advance();
                Ok(Expr {
                    kind: ExprKind::IntLit(n),
                    span: tok.span,
                })
            }
            TokKind::Ident(name) => {
                self.advance();
                if self.consume(&TokKind::LParen) {
                    let mut args = Vec::new();
                    if !self.check(&TokKind::RParen) {
                        loop {
                            args.push(self.parse_expr()?);
                            if !self.consume(&TokKind::Comma) {
                                break;
                            }
                        }
                    }
                    self.expect(&TokKind::RParen, "`)`")?;
                    Ok(Expr {
                        kind: ExprKind::Call { callee: name, args },
                        span: tok.span,
                    })
                } else {
                    Ok(Expr {
                        kind: ExprKind::Var(name),
                        span: tok.span,
                    })
                }
            }
            TokKind::LParen => {
                self.advance();
                let inner = self.parse_expr()?;
                self.expect(&TokKind::RParen, "`)`")?;
                Ok(inner)
            }
            other => {
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::TinyC,
                        "C-E016",
                        format!("Expected expression, found `{other:?}`"),
                    )
                    .with_span(tok.span),
                );
                Err(())
            }
        }
    }
}

// ===========================================================================
// Stage 3: Semantic Checker
// ===========================================================================

struct SemanticChecker {
    globals: BTreeMap<String, CType>,
    functions: BTreeMap<String, (CType, usize)>,
    scopes: Vec<BTreeMap<String, CType>>,
    diagnostics: Vec<Diagnostic>,
}

impl SemanticChecker {
    fn new() -> Self {
        Self {
            globals: BTreeMap::new(),
            functions: BTreeMap::new(),
            scopes: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn check_program(&mut self, prog: &ProgramAst) {
        for g in &prog.globals {
            if self.globals.contains_key(&g.name) {
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::TinyC,
                        "C-E020",
                        format!("Duplicate global declaration `{}`", g.name),
                    )
                    .with_span(g.span),
                );
            } else {
                self.globals.insert(g.name.clone(), g.ty.clone());
            }
        }
        for f in &prog.functions {
            if self.functions.contains_key(&f.name) {
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::TinyC,
                        "C-E021",
                        format!("Duplicate function definition `{}`", f.name),
                    )
                    .with_span(f.span),
                );
            } else {
                self.functions
                    .insert(f.name.clone(), (f.ret_ty.clone(), f.params.len()));
            }
        }
        if !self.functions.contains_key("main") {
            self.diagnostics.push(
                Diagnostic::warning(
                    SourceKind::TinyC,
                    "C-W001",
                    "No `main()` function found; entry point will default to the first function",
                )
                .with_hint("Define `int main()` as the entry point for BL-16 execution."),
            );
        }
        for f in &prog.functions {
            self.scopes.clear();
            self.scopes.push(BTreeMap::new());
            for p in &f.params {
                if self.scopes.last().unwrap().contains_key(&p.name) {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::TinyC,
                            "C-E022",
                            format!("Duplicate parameter `{}` in `{}`", p.name, f.name),
                        )
                        .with_span(p.span),
                    );
                } else {
                    self.scopes
                        .last_mut()
                        .unwrap()
                        .insert(p.name.clone(), p.ty.clone());
                }
            }
            for stmt in &f.body {
                self.check_stmt(stmt);
            }
        }
    }

    fn is_declared(&self, name: &str) -> bool {
        self.scopes.iter().rev().any(|s| s.contains_key(name)) || self.globals.contains_key(name)
    }

    fn check_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Block(stmts) => {
                self.scopes.push(BTreeMap::new());
                for s in stmts {
                    self.check_stmt(s);
                }
                self.scopes.pop();
            }
            Stmt::VarDecl {
                name,
                ty,
                init,
                span,
            } => {
                if let Some(init) = init {
                    match init {
                        VarInit::Scalar(e) => self.check_expr(e),
                        VarInit::Array(es) => {
                            for e in es {
                                self.check_expr(e);
                            }
                        }
                    }
                }
                let cur = self.scopes.last_mut().unwrap();
                if cur.contains_key(name) {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::TinyC,
                            "C-E023",
                            format!("Redeclaration of local variable `{name}` in same scope"),
                        )
                        .with_span(*span),
                    );
                } else {
                    cur.insert(name.clone(), ty.clone());
                }
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                self.check_expr(cond);
                self.check_stmt(then_branch);
                if let Some(el) = else_branch {
                    self.check_stmt(el);
                }
            }
            Stmt::While { cond, body, .. } => {
                self.check_expr(cond);
                self.check_stmt(body);
            }
            Stmt::For {
                init,
                cond,
                step,
                body,
                ..
            } => {
                self.scopes.push(BTreeMap::new());
                if let Some(i) = init {
                    self.check_stmt(i);
                }
                if let Some(c) = cond {
                    self.check_expr(c);
                }
                if let Some(s) = step {
                    self.check_expr(s);
                }
                self.check_stmt(body);
                self.scopes.pop();
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    self.check_expr(v);
                }
            }
            Stmt::InlineAsm { .. } => {}
            Stmt::Expr(expr) => self.check_expr(expr),
        }
    }

    fn check_expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::IntLit(_) => {}
            ExprKind::Var(name) => {
                if !self.is_declared(name) {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::TinyC,
                            "C-E024",
                            format!("Use of undeclared variable `{name}`"),
                        )
                        .with_span(expr.span)
                        .with_hint(format!("Declare `int {name} = 0;` before using it.")),
                    );
                }
            }
            ExprKind::Unary { operand, .. }
            | ExprKind::Deref(operand)
            | ExprKind::AddrOf(operand) => self.check_expr(operand),
            ExprKind::Binary { lhs, rhs, .. } => {
                self.check_expr(lhs);
                self.check_expr(rhs);
            }
            ExprKind::Assign { target, value }
            | ExprKind::CompoundAssign { target, value, .. } => {
                self.check_lvalue(target);
                self.check_expr(target);
                self.check_expr(value);
            }
            ExprKind::PreIncDec { target, .. } | ExprKind::PostIncDec { target, .. } => {
                self.check_lvalue(target);
                self.check_expr(target);
            }
            ExprKind::Index { base, index } => {
                self.check_expr(base);
                self.check_expr(index);
            }
            ExprKind::Call { callee, args } => {
                for a in args {
                    self.check_expr(a);
                }
                match self.functions.get(callee) {
                    Some((_, expected_arity)) => {
                        if *expected_arity != args.len() {
                            self.diagnostics.push(
                                Diagnostic::error(
                                    SourceKind::TinyC,
                                    "C-E025",
                                    format!(
                                        "Function `{callee}` expects {expected_arity} argument(s), got {}",
                                        args.len()
                                    ),
                                )
                                .with_span(expr.span),
                            );
                        }
                    }
                    None => {
                        self.diagnostics.push(
                            Diagnostic::error(
                                SourceKind::TinyC,
                                "C-E026",
                                format!("Call to undefined function `{callee}`"),
                            )
                            .with_span(expr.span)
                            .with_hint("Define the function before calling it or check for a typo."),
                        );
                    }
                }
            }
        }
    }

    fn check_lvalue(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Var(_) | ExprKind::Deref(_) | ExprKind::Index { .. } => {}
            _ => {
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::TinyC,
                        "C-E027",
                        "Left-hand side of assignment must be a variable, array element, or pointer dereference",
                    )
                    .with_span(expr.span),
                );
            }
        }
    }
}

// ===========================================================================
// Stage 4: Three-Address IR (TAC)
// ===========================================================================

#[derive(Debug, Clone)]
struct IrModule {
    globals: Vec<IrGlobal>,
    functions: Vec<IrFunction>,
    uses_mul: bool,
}

#[derive(Debug, Clone)]
struct IrGlobal {
    name: String,
    words: Vec<u16>,
    is_array: bool,
}

#[derive(Debug, Clone)]
struct IrLocalSlot {
    name: String,
    size_words: usize,
}

#[derive(Debug, Clone)]
struct IrFunction {
    name: String,
    params: Vec<String>,
    locals: Vec<IrLocalSlot>,
    instrs: Vec<IrInstr>,
}

#[derive(Debug, Clone)]
struct IrInstr {
    c_line: usize,
    op: IrOp,
}

#[derive(Debug, Clone)]
enum IrOp {
    Label(String),
    Const { dst: String, value: i32 },
    AddrGlobal { dst: String, global: String },
    AddrLocal { dst: String, local: String },
    Copy { dst: String, src: String },
    Unary { dst: String, op: UnaryOp, src: String },
    Binary { dst: String, op: BinOp, lhs: String, rhs: String },
    Load { dst: String, addr: String },
    Store { addr: String, src: String },
    Jump(String),
    BranchZero { cond: String, label: String },
    BranchNonZero { cond: String, label: String },
    Call { dst: Option<String>, func: String, args: Vec<String> },
    Return(Option<String>),
    InlineAsm(String),
}

struct IrGenerator {
    global_is_array: BTreeSet<String>,
    global_names: BTreeSet<String>,
    local_scopes: Vec<BTreeMap<String, (String, bool)>>, // c_name -> (unique_slot_name, is_array)
    locals: Vec<IrLocalSlot>,
    instrs: Vec<IrInstr>,
    temp_counter: usize,
    label_counter: usize,
    uses_mul: bool,
}

impl IrGenerator {
    fn new() -> Self {
        Self {
            global_is_array: BTreeSet::new(),
            global_names: BTreeSet::new(),
            local_scopes: Vec::new(),
            locals: Vec::new(),
            instrs: Vec::new(),
            temp_counter: 0,
            label_counter: 0,
            uses_mul: false,
        }
    }

    fn lower_program(&mut self, prog: &ProgramAst) -> IrModule {
        let mut globals = Vec::new();
        for g in &prog.globals {
            let (size, is_array) = match &g.ty {
                CType::Array(_, n) => (*n, true),
                _ => (1, false),
            };
            let mut words = vec![0u16; size];
            match &g.init {
                GlobalInit::Zero => {}
                GlobalInit::Scalar(v) => {
                    if let Some(slot) = words.first_mut() {
                        *slot = (*v & 0xFFFF) as u16;
                    }
                }
                GlobalInit::Array(vals) => {
                    for (slot, &v) in words.iter_mut().zip(vals.iter()) {
                        *slot = (v & 0xFFFF) as u16;
                    }
                }
            }
            self.global_names.insert(g.name.clone());
            if is_array {
                self.global_is_array.insert(g.name.clone());
            }
            globals.push(IrGlobal {
                name: g.name.clone(),
                words,
                is_array,
            });
        }

        let mut functions = Vec::new();
        for f in &prog.functions {
            functions.push(self.lower_function(f));
        }

        IrModule {
            globals,
            functions,
            uses_mul: self.uses_mul,
        }
    }

    fn lower_function(&mut self, func: &FuncDecl) -> IrFunction {
        self.local_scopes.clear();
        self.local_scopes.push(BTreeMap::new());
        self.locals.clear();
        self.instrs.clear();
        self.temp_counter = 0;

        let mut param_slots = Vec::new();
        for p in &func.params {
            let slot_name = format!("v_{}", p.name);
            self.locals.push(IrLocalSlot {
                name: slot_name.clone(),
                size_words: 1,
            });
            self.local_scopes
                .last_mut()
                .unwrap()
                .insert(p.name.clone(), (slot_name.clone(), false));
            param_slots.push(slot_name);
        }

        for stmt in &func.body {
            self.lower_stmt(stmt);
        }

        // Ensure function ends with an implicit return if not already terminated
        if !matches!(self.instrs.last().map(|i| &i.op), Some(IrOp::Return(_))) {
            self.emit(func.span.line, IrOp::Return(None));
        }

        IrFunction {
            name: func.name.clone(),
            params: param_slots,
            locals: self.locals.clone(),
            instrs: self.instrs.clone(),
        }
    }

    fn new_temp(&mut self) -> String {
        let name = format!("t{}", self.temp_counter);
        self.temp_counter += 1;
        name
    }

    fn new_label(&mut self, prefix: &str) -> String {
        let lbl = format!("L_{prefix}_{}", self.label_counter);
        self.label_counter += 1;
        lbl
    }

    fn emit(&mut self, c_line: usize, op: IrOp) {
        self.instrs.push(IrInstr { c_line, op });
    }

    fn lookup_local(&self, name: &str) -> Option<(String, bool)> {
        for scope in self.local_scopes.iter().rev() {
            if let Some(found) = scope.get(name) {
                return Some(found.clone());
            }
        }
        None
    }

    fn alloc_local(&mut self, c_name: &str, ty: &CType) -> (String, bool) {
        let idx = self.locals.len();
        let slot_name = format!("v_{c_name}_{idx}");
        let (size_words, is_array) = match ty {
            CType::Array(_, n) => (*n, true),
            _ => (1, false),
        };
        self.locals.push(IrLocalSlot {
            name: slot_name.clone(),
            size_words,
        });
        self.local_scopes
            .last_mut()
            .unwrap()
            .insert(c_name.to_string(), (slot_name.clone(), is_array));
        (slot_name, is_array)
    }

    fn lower_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Block(stmts) => {
                self.local_scopes.push(BTreeMap::new());
                for s in stmts {
                    self.lower_stmt(s);
                }
                self.local_scopes.pop();
            }
            Stmt::VarDecl {
                name,
                ty,
                init,
                span,
            } => {
                let (slot, is_array) = self.alloc_local(name, ty);
                if let Some(init) = init {
                    match init {
                        VarInit::Scalar(expr) => {
                            let val = self.lower_expr(expr);
                            self.emit(span.line, IrOp::Copy { dst: slot, src: val });
                        }
                        VarInit::Array(exprs) => {
                            let base = self.new_temp();
                            self.emit(
                                span.line,
                                IrOp::AddrLocal {
                                    dst: base.clone(),
                                    local: slot,
                                },
                            );
                            for (i, e) in exprs.iter().enumerate() {
                                let val = self.lower_expr(e);
                                let idx_t = self.new_temp();
                                self.emit(
                                    e.span.line,
                                    IrOp::Const {
                                        dst: idx_t.clone(),
                                        value: (i * 2) as i32,
                                    },
                                );
                                let addr = self.new_temp();
                                self.emit(
                                    e.span.line,
                                    IrOp::Binary {
                                        dst: addr.clone(),
                                        op: BinOp::Add,
                                        lhs: base.clone(),
                                        rhs: idx_t,
                                    },
                                );
                                self.emit(e.span.line, IrOp::Store { addr, src: val });
                            }
                        }
                    }
                } else if !is_array {
                    // Default-initialize uninitialized scalars to 0 for deterministic behavior
                    let z = self.new_temp();
                    self.emit(
                        span.line,
                        IrOp::Const {
                            dst: z.clone(),
                            value: 0,
                        },
                    );
                    self.emit(span.line, IrOp::Copy { dst: slot, src: z });
                }
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                span,
            } => {
                let c = self.lower_expr(cond);
                if let Some(el) = else_branch {
                    let else_lbl = self.new_label("else");
                    let end_lbl = self.new_label("endif");
                    self.emit(
                        span.line,
                        IrOp::BranchZero {
                            cond: c,
                            label: else_lbl.clone(),
                        },
                    );
                    self.lower_stmt(then_branch);
                    self.emit(span.line, IrOp::Jump(end_lbl.clone()));
                    self.emit(span.line, IrOp::Label(else_lbl));
                    self.lower_stmt(el);
                    self.emit(span.line, IrOp::Label(end_lbl));
                } else {
                    let end_lbl = self.new_label("endif");
                    self.emit(
                        span.line,
                        IrOp::BranchZero {
                            cond: c,
                            label: end_lbl.clone(),
                        },
                    );
                    self.lower_stmt(then_branch);
                    self.emit(span.line, IrOp::Label(end_lbl));
                }
            }
            Stmt::While { cond, body, span } => {
                let head_lbl = self.new_label("while_cond");
                let end_lbl = self.new_label("while_end");
                self.emit(span.line, IrOp::Label(head_lbl.clone()));
                let c = self.lower_expr(cond);
                self.emit(
                    cond.span.line,
                    IrOp::BranchZero {
                        cond: c,
                        label: end_lbl.clone(),
                    },
                );
                self.lower_stmt(body);
                self.emit(span.line, IrOp::Jump(head_lbl));
                self.emit(span.line, IrOp::Label(end_lbl));
            }
            Stmt::For {
                init,
                cond,
                step,
                body,
                span,
            } => {
                self.local_scopes.push(BTreeMap::new());
                if let Some(init_s) = init {
                    self.lower_stmt(init_s);
                }
                let head_lbl = self.new_label("for_cond");
                let end_lbl = self.new_label("for_end");
                self.emit(span.line, IrOp::Label(head_lbl.clone()));
                if let Some(cond_e) = cond {
                    let c = self.lower_expr(cond_e);
                    self.emit(
                        cond_e.span.line,
                        IrOp::BranchZero {
                            cond: c,
                            label: end_lbl.clone(),
                        },
                    );
                }
                self.lower_stmt(body);
                if let Some(step_e) = step {
                    let _ = self.lower_expr(step_e);
                }
                self.emit(span.line, IrOp::Jump(head_lbl));
                self.emit(span.line, IrOp::Label(end_lbl));
                self.local_scopes.pop();
            }
            Stmt::Return { value, span } => {
                let v = value.as_ref().map(|e| self.lower_expr(e));
                self.emit(span.line, IrOp::Return(v));
            }
            Stmt::InlineAsm { code, span } => {
                self.emit(span.line, IrOp::InlineAsm(code.clone()));
            }
            Stmt::Expr(expr) => {
                let _ = self.lower_expr(expr);
            }
        }
    }

    fn lower_lvalue_addr(&mut self, expr: &Expr) -> String {
        match &expr.kind {
            ExprKind::Var(name) => {
                let dst = self.new_temp();
                if let Some((slot, _)) = self.lookup_local(name) {
                    self.emit(
                        expr.span.line,
                        IrOp::AddrLocal {
                            dst: dst.clone(),
                            local: slot,
                        },
                    );
                } else {
                    self.emit(
                        expr.span.line,
                        IrOp::AddrGlobal {
                            dst: dst.clone(),
                            global: name.clone(),
                        },
                    );
                }
                dst
            }
            ExprKind::Deref(inner) => self.lower_expr(inner),
            ExprKind::Index { base, index } => {
                let base_addr = self.lower_expr(base);
                let idx_val = self.lower_expr(index);
                let one = self.new_temp();
                self.emit(
                    expr.span.line,
                    IrOp::Const {
                        dst: one.clone(),
                        value: 1,
                    },
                );
                let byte_off = self.new_temp();
                self.emit(
                    expr.span.line,
                    IrOp::Binary {
                        dst: byte_off.clone(),
                        op: BinOp::Shl,
                        lhs: idx_val,
                        rhs: one,
                    },
                );
                let dst = self.new_temp();
                self.emit(
                    expr.span.line,
                    IrOp::Binary {
                        dst: dst.clone(),
                        op: BinOp::Add,
                        lhs: base_addr,
                        rhs: byte_off,
                    },
                );
                dst
            }
            _ => self.lower_expr(expr),
        }
    }

    fn store_lvalue(&mut self, target: &Expr, val: String) {
        if let ExprKind::Var(name) = &target.kind
            && let Some((slot, false)) = self.lookup_local(name)
        {
            self.emit(target.span.line, IrOp::Copy { dst: slot, src: val });
            return;
        }
        let addr = self.lower_lvalue_addr(target);
        self.emit(target.span.line, IrOp::Store { addr, src: val });
    }

    fn lower_expr(&mut self, expr: &Expr) -> String {
        let line = expr.span.line;
        match &expr.kind {
            ExprKind::IntLit(v) => {
                let dst = self.new_temp();
                self.emit(
                    line,
                    IrOp::Const {
                        dst: dst.clone(),
                        value: *v,
                    },
                );
                dst
            }
            ExprKind::Var(name) => {
                if let Some((slot, is_array)) = self.lookup_local(name) {
                    if is_array {
                        // Array decays to pointer to element 0
                        let dst = self.new_temp();
                        self.emit(
                            line,
                            IrOp::AddrLocal {
                                dst: dst.clone(),
                                local: slot,
                            },
                        );
                        dst
                    } else {
                        let dst = self.new_temp();
                        self.emit(
                            line,
                            IrOp::Copy {
                                dst: dst.clone(),
                                src: slot,
                            },
                        );
                        dst
                    }
                } else {
                    let addr = self.new_temp();
                    self.emit(
                        line,
                        IrOp::AddrGlobal {
                            dst: addr.clone(),
                            global: name.clone(),
                        },
                    );
                    if self.global_is_array.contains(name) {
                        addr
                    } else {
                        let dst = self.new_temp();
                        self.emit(
                            line,
                            IrOp::Load {
                                dst: dst.clone(),
                                addr,
                            },
                        );
                        dst
                    }
                }
            }
            ExprKind::Unary { op, operand } => {
                let src = self.lower_expr(operand);
                let dst = self.new_temp();
                self.emit(
                    line,
                    IrOp::Unary {
                        dst: dst.clone(),
                        op: *op,
                        src,
                    },
                );
                dst
            }
            ExprKind::Deref(inner) => {
                let addr = self.lower_expr(inner);
                let dst = self.new_temp();
                self.emit(
                    line,
                    IrOp::Load {
                        dst: dst.clone(),
                        addr,
                    },
                );
                dst
            }
            ExprKind::AddrOf(inner) => self.lower_lvalue_addr(inner),
            ExprKind::Index { .. } => {
                let addr = self.lower_lvalue_addr(expr);
                let dst = self.new_temp();
                self.emit(
                    line,
                    IrOp::Load {
                        dst: dst.clone(),
                        addr,
                    },
                );
                dst
            }
            ExprKind::Binary {
                op: BinOp::LogAnd,
                lhs,
                rhs,
            } => {
                let dst = self.new_temp();
                let false_lbl = self.new_label("and_false");
                let end_lbl = self.new_label("and_end");
                let l = self.lower_expr(lhs);
                self.emit(
                    line,
                    IrOp::BranchZero {
                        cond: l,
                        label: false_lbl.clone(),
                    },
                );
                let r = self.lower_expr(rhs);
                self.emit(
                    line,
                    IrOp::BranchZero {
                        cond: r,
                        label: false_lbl.clone(),
                    },
                );
                self.emit(
                    line,
                    IrOp::Const {
                        dst: dst.clone(),
                        value: 1,
                    },
                );
                self.emit(line, IrOp::Jump(end_lbl.clone()));
                self.emit(line, IrOp::Label(false_lbl));
                self.emit(
                    line,
                    IrOp::Const {
                        dst: dst.clone(),
                        value: 0,
                    },
                );
                self.emit(line, IrOp::Label(end_lbl));
                dst
            }
            ExprKind::Binary {
                op: BinOp::LogOr,
                lhs,
                rhs,
            } => {
                let dst = self.new_temp();
                let true_lbl = self.new_label("or_true");
                let end_lbl = self.new_label("or_end");
                let l = self.lower_expr(lhs);
                self.emit(
                    line,
                    IrOp::BranchNonZero {
                        cond: l,
                        label: true_lbl.clone(),
                    },
                );
                let r = self.lower_expr(rhs);
                self.emit(
                    line,
                    IrOp::BranchNonZero {
                        cond: r,
                        label: true_lbl.clone(),
                    },
                );
                self.emit(
                    line,
                    IrOp::Const {
                        dst: dst.clone(),
                        value: 0,
                    },
                );
                self.emit(line, IrOp::Jump(end_lbl.clone()));
                self.emit(line, IrOp::Label(true_lbl));
                self.emit(
                    line,
                    IrOp::Const {
                        dst: dst.clone(),
                        value: 1,
                    },
                );
                self.emit(line, IrOp::Label(end_lbl));
                dst
            }
            ExprKind::Binary { op, lhs, rhs } => {
                if *op == BinOp::Mul {
                    self.uses_mul = true;
                }
                let l = self.lower_expr(lhs);
                let r = self.lower_expr(rhs);
                let dst = self.new_temp();
                self.emit(
                    line,
                    IrOp::Binary {
                        dst: dst.clone(),
                        op: *op,
                        lhs: l,
                        rhs: r,
                    },
                );
                dst
            }
            ExprKind::Assign { target, value } => {
                let val = self.lower_expr(value);
                self.store_lvalue(target, val.clone());
                val
            }
            ExprKind::CompoundAssign { op, target, value } => {
                if *op == BinOp::Mul {
                    self.uses_mul = true;
                }
                let cur = self.lower_expr(target);
                let rhs = self.lower_expr(value);
                let res = self.new_temp();
                self.emit(
                    line,
                    IrOp::Binary {
                        dst: res.clone(),
                        op: *op,
                        lhs: cur,
                        rhs,
                    },
                );
                self.store_lvalue(target, res.clone());
                res
            }
            ExprKind::PreIncDec { is_inc, target } => {
                let cur = self.lower_expr(target);
                let one = self.new_temp();
                self.emit(
                    line,
                    IrOp::Const {
                        dst: one.clone(),
                        value: 1,
                    },
                );
                let res = self.new_temp();
                self.emit(
                    line,
                    IrOp::Binary {
                        dst: res.clone(),
                        op: if *is_inc { BinOp::Add } else { BinOp::Sub },
                        lhs: cur,
                        rhs: one,
                    },
                );
                self.store_lvalue(target, res.clone());
                res
            }
            ExprKind::PostIncDec { is_inc, target } => {
                let old = self.lower_expr(target);
                let one = self.new_temp();
                self.emit(
                    line,
                    IrOp::Const {
                        dst: one.clone(),
                        value: 1,
                    },
                );
                let next = self.new_temp();
                self.emit(
                    line,
                    IrOp::Binary {
                        dst: next.clone(),
                        op: if *is_inc { BinOp::Add } else { BinOp::Sub },
                        lhs: old.clone(),
                        rhs: one,
                    },
                );
                self.store_lvalue(target, next);
                old
            }
            ExprKind::Call { callee, args } => {
                let lowered_args: Vec<String> = args.iter().map(|a| self.lower_expr(a)).collect();
                let dst = self.new_temp();
                self.emit(
                    line,
                    IrOp::Call {
                        dst: Some(dst.clone()),
                        func: callee.clone(),
                        args: lowered_args,
                    },
                );
                dst
            }
        }
    }
}

fn format_ir_listing(module: &IrModule) -> (String, BTreeMap<usize, Vec<usize>>) {
    let mut lines: Vec<String> = Vec::new();
    let mut map: BTreeMap<usize, Vec<usize>> = BTreeMap::new();

    if !module.globals.is_empty() {
        lines.push("; === Globals ===".to_string());
        for g in &module.globals {
            if g.is_array {
                lines.push(format!("global {}[{}] = {:?}", g.name, g.words.len(), g.words));
            } else {
                lines.push(format!("global {} = {}", g.name, g.words.first().copied().unwrap_or(0)));
            }
        }
        lines.push(String::new());
    }

    for func in &module.functions {
        lines.push(format!("func {}({}) {{", func.name, func.params.join(", ")));
        for instr in &func.instrs {
            let ir_line_no = lines.len() + 1;
            let text = match &instr.op {
                IrOp::Label(l) => format!("{l}:"),
                IrOp::Const { dst, value } => format!("  {dst} = {value}"),
                IrOp::AddrGlobal { dst, global } => format!("  {dst} = &global({global})"),
                IrOp::AddrLocal { dst, local } => format!("  {dst} = &local({local})"),
                IrOp::Copy { dst, src } => format!("  {dst} = {src}"),
                IrOp::Unary { dst, op, src } => {
                    let s = match op {
                        UnaryOp::Neg => "-",
                        UnaryOp::BitNot => "~",
                        UnaryOp::LogNot => "!",
                    };
                    format!("  {dst} = {s}{src}")
                }
                IrOp::Binary { dst, op, lhs, rhs } => {
                    let s = match op {
                        BinOp::Add => "+",
                        BinOp::Sub => "-",
                        BinOp::Mul => "*",
                        BinOp::BitAnd => "&",
                        BinOp::BitOr => "|",
                        BinOp::BitXor => "^",
                        BinOp::Shl => "<<",
                        BinOp::Shr => ">>",
                        BinOp::Eq => "==",
                        BinOp::Ne => "!=",
                        BinOp::Lt => "<",
                        BinOp::Le => "<=",
                        BinOp::Gt => ">",
                        BinOp::Ge => ">=",
                        BinOp::LogAnd => "&&",
                        BinOp::LogOr => "||",
                    };
                    format!("  {dst} = {lhs} {s} {rhs}")
                }
                IrOp::Load { dst, addr } => format!("  {dst} = *({addr})"),
                IrOp::Store { addr, src } => format!("  *({addr}) = {src}"),
                IrOp::Jump(l) => format!("  goto {l}"),
                IrOp::BranchZero { cond, label } => format!("  if {cond} == 0 goto {label}"),
                IrOp::BranchNonZero { cond, label } => format!("  if {cond} != 0 goto {label}"),
                IrOp::Call { dst, func, args } => {
                    let call_str = format!("call {func}({})", args.join(", "));
                    if let Some(d) = dst {
                        format!("  {d} = {call_str}")
                    } else {
                        format!("  {call_str}")
                    }
                }
                IrOp::Return(Some(v)) => format!("  return {v}"),
                IrOp::Return(None) => "  return".to_string(),
                IrOp::InlineAsm(code) => format!("  asm(\"{code}\")"),
            };
            lines.push(text);
            if instr.c_line > 0 {
                map.entry(instr.c_line).or_default().push(ir_line_no);
            }
        }
        lines.push("}".to_string());
        lines.push(String::new());
    }

    (lines.join("\n"), map)
}

// ===========================================================================
// Stage 5: Stack-Frame Register Allocator & BL-16 Codegen
// ===========================================================================

struct Bl16Codegen<'a> {
    module: &'a IrModule,
    lines: Vec<String>,
    c_line_to_asm: BTreeMap<usize, Vec<usize>>,
    cmp_label_id: usize,
}

impl<'a> Bl16Codegen<'a> {
    fn new(module: &'a IrModule) -> Self {
        Self {
            module,
            lines: Vec::new(),
            c_line_to_asm: BTreeMap::new(),
            cmp_label_id: 0,
        }
    }

    fn emit(&mut self, c_line: usize, text: impl Into<String>) {
        let asm_line = self.lines.len() + 1;
        self.lines.push(text.into());
        if c_line > 0 {
            self.c_line_to_asm.entry(c_line).or_default().push(asm_line);
        }
    }

    fn emit_raw(&mut self, text: impl Into<String>) {
        self.lines.push(text.into());
    }

    fn fresh_cmp_label(&mut self, prefix: &str) -> String {
        let id = self.cmp_label_id;
        self.cmp_label_id += 1;
        format!("__c_{prefix}_{id}")
    }

    fn generate(&mut self, source: &str) -> (String, BTreeMap<usize, Vec<usize>>) {
        let src_lines: Vec<&str> = source.lines().collect();

        // Runtime bootstrap
        let entry = if self.module.functions.iter().any(|f| f.name == "main") {
            "main"
        } else {
            self.module
                .functions
                .first()
                .map(|f| f.name.as_str())
                .unwrap_or("main")
        };

        self.emit_raw("; === BitLevel Tiny-C -> BL-16 Assembly ===");
        if !self.module.globals.is_empty() {
            self.emit_raw("; === Global RAM Addresses (2-byte aligned in 64KB data RAM) ===");
            let mut ram_addr: u16 = 0x0100;
            for g in &self.module.globals {
                self.emit_raw(format!(".equ g_{}, 0x{ram_addr:04X}", g.name));
                ram_addr = ram_addr.wrapping_add((g.words.len() * 2) as u16);
            }
            self.emit_raw("");
        }

        self.emit_raw("_start:");
        self.emit_raw("    li r6, 0xF000       ; initialize stack pointer (below 0xFF00 MMIO)");
        // Initialize global variables & arrays in byte-addressed data RAM before entering `main`.
        for g in &self.module.globals {
            if g.words.iter().any(|&w| w != 0) {
                self.emit_raw(format!("    li r1, g_{}", g.name));
                for (i, &w) in g.words.iter().enumerate() {
                    let byte_off = (i * 2) as i32;
                    self.emit_raw(format!("    li r2, 0x{w:04X}"));
                    if (-32..=31).contains(&byte_off) {
                        self.emit_raw(format!("    store r2, {byte_off}(r1)"));
                    } else {
                        self.emit_raw(format!("    li r3, {}", byte_off as u16));
                        self.emit_raw("    add r3, r1, r3");
                        self.emit_raw("    store r2, 0(r3)");
                    }
                }
            }
        }
        let total_ir_instrs: usize = self.module.functions.iter().map(|f| f.instrs.len()).sum();
        if total_ir_instrs > 45 {
            self.emit_raw(format!("    li r4, {entry}"));
            self.emit_raw("    jalr r7, r4, 0");
        } else {
            self.emit_raw(format!("    call {entry}"));
        }
        self.emit_raw("    halt                ; return value in r1");
        self.emit_raw("");

        for func in &self.module.functions {
            self.emit_function(func, &src_lines);
        }

        if self.module.uses_mul {
            self.emit_mul_helper();
        }

        (self.lines.join("\n"), self.c_line_to_asm.clone())
    }

    fn emit_function(&mut self, func: &IrFunction, src_lines: &[&str]) {
        // Assign byte offsets (2-byte stride, negative relative to fp = r5) for all locals,
        // local arrays, and live-interval-colored IR temps (linear-scan slot reuse!).
        let mut slot_offsets: BTreeMap<String, i32> = BTreeMap::new();
        let mut cursor: i32 = 0;

        for local in &func.locals {
            cursor += (local.size_words as i32) * 2;
            // For arrays of size N, element 0 sits at `-cursor(fp)` so `elem[i]` is at `-cursor + 2*i`.
            slot_offsets.insert(local.name.clone(), -cursor);
        }

        // Linear-scan liveness allocation over IR temporaries (`t0..tN`) so dead temps
        // recycle the same stack slots and keep frame offsets inside `imm6` (`-32..=31`).
        let temp_color_slots = allocate_temp_slots(func);
        let max_color = temp_color_slots.values().copied().max();
        if let Some(max_c) = max_color {
            let base_temp_cursor = cursor;
            cursor += ((max_c + 1) as i32) * 2;
            for (temp_name, color) in temp_color_slots {
                slot_offsets.insert(temp_name, -(base_temp_cursor + ((color + 1) as i32) * 2));
            }
        }
        let frame_size = cursor;
        let epilogue_label = format!("__epilogue_{}", func.name);

        // Estimate whether jumps/calls in this module might exceed 9-bit PC-relative range.
        let total_ir_instrs: usize = self.module.functions.iter().map(|f| f.instrs.len()).sum();
        let use_long_calls = total_ir_instrs > 45;
        let use_long_branches = func.instrs.len() > 45;

        self.emit_raw(format!("; --- function {} ---", func.name));
        self.emit_raw(format!("{}:", func.name));
        self.emit_raw("    push r7             ; save return address (ra)");
        self.emit_raw("    push r5             ; save caller frame pointer (fp)");
        self.emit_raw("    mov r5, r6          ; fp = sp");
        self.emit_sp_adjust(0, -frame_size);

        // Save incoming arguments into their parameter frame slots:
        // Args 0..3 arrive in r1, r2, r3; extra args (3+) are on caller stack at `+(4 + 2*(idx-3))(fp)`.
        for (idx, param_slot) in func.params.iter().enumerate() {
            let off = slot_offsets[param_slot];
            if idx < 3 {
                let reg = idx as u8 + 1;
                self.emit_store_fp(0, reg, off);
            } else {
                let caller_off = 4 + ((idx as i32 - 3) * 2);
                self.emit_load_fp(0, 4, caller_off);
                self.emit_store_fp(0, 4, off);
            }
        }

        let mut last_commented_line = 0usize;
        for instr in &func.instrs {
            let c_line = instr.c_line;
            if c_line > 0 && c_line != last_commented_line {
                if let Some(txt) = src_lines.get(c_line - 1) {
                    self.emit(c_line, format!("    ; C:{c_line}: {}", txt.trim()));
                }
                last_commented_line = c_line;
            }

            match &instr.op {
                IrOp::Label(lbl) => self.emit(c_line, format!("{lbl}:")),
                IrOp::Const { dst, value } => {
                    self.emit(c_line, format!("    li r1, {}", (*value & 0xFFFF) as u16));
                    self.emit_store_fp(c_line, 1, slot_offsets[dst]);
                }
                IrOp::AddrGlobal { dst, global } => {
                    self.emit(c_line, format!("    li r1, g_{global}"));
                    self.emit_store_fp(c_line, 1, slot_offsets[dst]);
                }
                IrOp::AddrLocal { dst, local } => {
                    let off = slot_offsets[local];
                    if (-32..=31).contains(&off) {
                        self.emit(c_line, format!("    addi r1, r5, {off}"));
                    } else {
                        self.emit(c_line, format!("    li r1, {}", (off & 0xFFFF) as u16));
                        self.emit(c_line, "    add r1, r5, r1");
                    }
                    self.emit_store_fp(c_line, 1, slot_offsets[dst]);
                }
                IrOp::Copy { dst, src } => {
                    self.emit_load_fp(c_line, 1, slot_offsets[src]);
                    self.emit_store_fp(c_line, 1, slot_offsets[dst]);
                }
                IrOp::Unary { dst, op, src } => {
                    self.emit_load_fp(c_line, 1, slot_offsets[src]);
                    match op {
                        UnaryOp::Neg => {
                            self.emit(c_line, "    sub r1, r0, r1");
                        }
                        UnaryOp::BitNot => {
                            self.emit(c_line, "    addi r2, r0, -1");
                            self.emit(c_line, "    xor r1, r1, r2");
                        }
                        UnaryOp::LogNot => {
                            let is_zero = self.fresh_cmp_label("not_z");
                            let done = self.fresh_cmp_label("not_done");
                            self.emit(c_line, "    cmp r1, r0");
                            self.emit(c_line, format!("    beq {is_zero}"));
                            self.emit(c_line, "    addi r1, r0, 0");
                            self.emit(c_line, format!("    jmp {done}"));
                            self.emit(c_line, format!("{is_zero}:"));
                            self.emit(c_line, "    addi r1, r0, 1");
                            self.emit(c_line, format!("{done}:"));
                        }
                    }
                    self.emit_store_fp(c_line, 1, slot_offsets[dst]);
                }
                IrOp::Binary { dst, op, lhs, rhs } => {
                    self.emit_load_fp(c_line, 1, slot_offsets[lhs]);
                    self.emit_load_fp(c_line, 2, slot_offsets[rhs]);
                    match op {
                        BinOp::Add => self.emit(c_line, "    add r3, r1, r2"),
                        BinOp::Sub => self.emit(c_line, "    sub r3, r1, r2"),
                        BinOp::BitAnd => self.emit(c_line, "    and r3, r1, r2"),
                        BinOp::BitOr => self.emit(c_line, "    or r3, r1, r2"),
                        BinOp::BitXor => self.emit(c_line, "    xor r3, r1, r2"),
                        BinOp::Shl => self.emit(c_line, "    shl r3, r1, r2"),
                        BinOp::Shr => self.emit(c_line, "    shr r3, r1, r2"),
                        BinOp::Mul => {
                            if use_long_calls {
                                self.emit(c_line, "    li r4, __mul");
                                self.emit(c_line, "    jalr r7, r4, 0");
                            } else {
                                self.emit(c_line, "    call __mul");
                            }
                            self.emit(c_line, "    mov r3, r1");
                        }
                        BinOp::Lt => self.emit(c_line, "    slt r3, r1, r2"),
                        BinOp::Gt => self.emit(c_line, "    slt r3, r2, r1"),
                        BinOp::Le => {
                            self.emit(c_line, "    slt r3, r2, r1");
                            self.emit(c_line, "    addi r4, r0, 1");
                            self.emit(c_line, "    xor r3, r3, r4");
                        }
                        BinOp::Ge => {
                            self.emit(c_line, "    slt r3, r1, r2");
                            self.emit(c_line, "    addi r4, r0, 1");
                            self.emit(c_line, "    xor r3, r3, r4");
                        }
                        BinOp::Eq => {
                            let is_eq = self.fresh_cmp_label("eq");
                            let done = self.fresh_cmp_label("eq_done");
                            self.emit(c_line, "    cmp r1, r2");
                            self.emit(c_line, format!("    beq {is_eq}"));
                            self.emit(c_line, "    addi r3, r0, 0");
                            self.emit(c_line, format!("    jmp {done}"));
                            self.emit(c_line, format!("{is_eq}:"));
                            self.emit(c_line, "    addi r3, r0, 1");
                            self.emit(c_line, format!("{done}:"));
                        }
                        BinOp::Ne => {
                            let is_ne = self.fresh_cmp_label("ne");
                            let done = self.fresh_cmp_label("ne_done");
                            self.emit(c_line, "    cmp r1, r2");
                            self.emit(c_line, format!("    bne {is_ne}"));
                            self.emit(c_line, "    addi r3, r0, 0");
                            self.emit(c_line, format!("    jmp {done}"));
                            self.emit(c_line, format!("{is_ne}:"));
                            self.emit(c_line, "    addi r3, r0, 1");
                            self.emit(c_line, format!("{done}:"));
                        }
                        BinOp::LogAnd | BinOp::LogOr => {
                            // Short-circuit lowered in IR stage
                            self.emit(c_line, "    and r3, r1, r2");
                        }
                    }
                    self.emit_store_fp(c_line, 3, slot_offsets[dst]);
                }
                IrOp::Load { dst, addr } => {
                    self.emit_load_fp(c_line, 1, slot_offsets[addr]);
                    self.emit(c_line, "    load r2, 0(r1)");
                    self.emit_store_fp(c_line, 2, slot_offsets[dst]);
                }
                IrOp::Store { addr, src } => {
                    self.emit_load_fp(c_line, 1, slot_offsets[addr]);
                    self.emit_load_fp(c_line, 2, slot_offsets[src]);
                    self.emit(c_line, "    store r2, 0(r1)");
                }
                IrOp::Jump(lbl) => {
                    self.emit_jump(c_line, lbl, use_long_branches);
                }
                IrOp::BranchZero { cond, label } => {
                    self.emit_load_fp(c_line, 1, slot_offsets[cond]);
                    self.emit(c_line, "    cmp r1, r0");
                    self.emit_cond_branch(c_line, true, label, use_long_branches);
                }
                IrOp::BranchNonZero { cond, label } => {
                    self.emit_load_fp(c_line, 1, slot_offsets[cond]);
                    self.emit(c_line, "    cmp r1, r0");
                    self.emit_cond_branch(c_line, false, label, use_long_branches);
                }
                IrOp::Call { dst, func: callee, args } => {
                    // Push overflow arguments (3+) in reverse order so arg 3 is at 4(callee_fp)
                    let stack_arg_count = args.len().saturating_sub(3);
                    for extra in args.iter().skip(3).rev() {
                        self.emit_load_fp(c_line, 4, slot_offsets[extra]);
                        self.emit(c_line, "    push r4");
                    }
                    // Load first up to 3 arguments into r1, r2, r3
                    for (idx, arg) in args.iter().take(3).enumerate() {
                        self.emit_load_fp(c_line, idx as u8 + 1, slot_offsets[arg]);
                    }
                    if use_long_calls {
                        self.emit(c_line, format!("    li r4, {callee}"));
                        self.emit(c_line, "    jalr r7, r4, 0");
                    } else {
                        self.emit(c_line, format!("    call {callee}"));
                    }
                    if stack_arg_count > 0 {
                        self.emit_sp_adjust(c_line, (stack_arg_count * 2) as i32);
                    }
                    if let Some(d) = dst {
                        self.emit_store_fp(c_line, 1, slot_offsets[d]);
                    }
                }
                IrOp::Return(val) => {
                    if let Some(v) = val {
                        self.emit_load_fp(c_line, 1, slot_offsets[v]);
                    } else {
                        self.emit(c_line, "    addi r1, r0, 0");
                    }
                    self.emit_jump(c_line, &epilogue_label, use_long_branches);
                }
                IrOp::InlineAsm(code) => {
                    for asm_part in code.lines() {
                        let t = asm_part.trim();
                        if !t.is_empty() {
                            self.emit(c_line, format!("    {t}"));
                        }
                    }
                }
            }
        }

        self.emit_raw(format!("{epilogue_label}:"));
        self.emit_raw("    mov r6, r5          ; sp = fp");
        self.emit_raw("    pop r5              ; restore caller fp");
        self.emit_raw("    pop r7              ; restore return address");
        self.emit_raw("    ret");
        self.emit_raw("");
    }

    fn emit_jump(&mut self, c_line: usize, label: &str, long: bool) {
        if long {
            self.emit(c_line, format!("    li r4, {label}"));
            self.emit(c_line, "    jalr r0, r4, 0");
        } else {
            self.emit(c_line, format!("    jmp {label}"));
        }
    }

    fn emit_cond_branch(&mut self, c_line: usize, on_zero: bool, label: &str, long: bool) {
        if long {
            let skip = self.fresh_cmp_label("skip");
            let inv = if on_zero { "bne" } else { "beq" };
            self.emit(c_line, format!("    {inv} {skip}"));
            self.emit(c_line, format!("    li r4, {label}"));
            self.emit(c_line, "    jalr r0, r4, 0");
            self.emit(c_line, format!("{skip}:"));
        } else {
            let op = if on_zero { "beq" } else { "bne" };
            self.emit(c_line, format!("    {op} {label}"));
        }
    }

    fn emit_sp_adjust(&mut self, c_line: usize, mut delta: i32) {
        while delta != 0 {
            let step = delta.clamp(-32, 31);
            self.emit(c_line, format!("    addi r6, r6, {step}"));
            delta -= step;
        }
    }

    fn emit_load_fp(&mut self, c_line: usize, reg: u8, off: i32) {
        if (-32..=31).contains(&off) {
            self.emit(c_line, format!("    load r{reg}, {off}(r5)"));
        } else {
            self.emit(c_line, format!("    li r4, {}", (off & 0xFFFF) as u16));
            self.emit(c_line, "    add r4, r5, r4");
            self.emit(c_line, format!("    load r{reg}, 0(r4)"));
        }
    }

    fn emit_store_fp(&mut self, c_line: usize, reg: u8, off: i32) {
        if (-32..=31).contains(&off) {
            self.emit(c_line, format!("    store r{reg}, {off}(r5)"));
        } else {
            self.emit(c_line, format!("    li r4, {}", (off & 0xFFFF) as u16));
            self.emit(c_line, "    add r4, r5, r4");
            self.emit(c_line, format!("    store r{reg}, 0(r4)"));
        }
    }

    /// Shift-and-add 16-bit integer multiply helper: `r1 = r1 * r2` (preserves r5, r6, r7).
    fn emit_mul_helper(&mut self) {
        self.emit_raw("; --- runtime helper: 16-bit multiply (r1 = r1 * r2) ---");
        self.emit_raw("__mul:");
        self.emit_raw("    addi r3, r0, 0      ; acc = 0");
        self.emit_raw("    addi r4, r0, 1      ; mask = 1");
        self.emit_raw("__mul_loop:");
        self.emit_raw("    cmp r2, r0");
        self.emit_raw("    beq __mul_done");
        self.emit_raw("    and r4, r2, r4      ; lsb = b & 1");
        self.emit_raw("    cmp r4, r0");
        self.emit_raw("    beq __mul_skip");
        self.emit_raw("    add r3, r3, r1      ; acc += a");
        self.emit_raw("__mul_skip:");
        self.emit_raw("    addi r4, r0, 1");
        self.emit_raw("    shl r1, r1, r4      ; a <<= 1");
        self.emit_raw("    shr r2, r2, r4      ; b >>= 1");
        self.emit_raw("    jmp __mul_loop");
        self.emit_raw("__mul_done:");
        self.emit_raw("    mov r1, r3");
        self.emit_raw("    ret");
        self.emit_raw("");
    }
}

/// Linear-scan liveness slot allocator for IR temporaries (`t0..tN`), recycling dead temp slots
/// so frame sizes stay compact and offsets remain inside BL-16's 6-bit `imm6` (`-32..=31`).
fn allocate_temp_slots(func: &IrFunction) -> BTreeMap<String, usize> {
    let mut intervals: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut touch = |name: &str, idx: usize| {
        if name.starts_with('t') && name[1..].chars().all(|c| c.is_ascii_digit()) {
            intervals
                .entry(name.to_string())
                .and_modify(|(s, e)| {
                    *s = (*s).min(idx);
                    *e = (*e).max(idx);
                })
                .or_insert((idx, idx));
        }
    };

    for (idx, instr) in func.instrs.iter().enumerate() {
        match &instr.op {
            IrOp::Const { dst, .. }
            | IrOp::AddrGlobal { dst, .. }
            | IrOp::AddrLocal { dst, .. } => touch(dst, idx),
            IrOp::Copy { dst, src } | IrOp::Unary { dst, src, .. } => {
                touch(src, idx);
                touch(dst, idx);
            }
            IrOp::Binary { dst, lhs, rhs, .. } => {
                touch(lhs, idx);
                touch(rhs, idx);
                touch(dst, idx);
            }
            IrOp::Load { dst, addr } => {
                touch(addr, idx);
                touch(dst, idx);
            }
            IrOp::Store { addr, src } => {
                touch(addr, idx);
                touch(src, idx);
            }
            IrOp::BranchZero { cond, .. } | IrOp::BranchNonZero { cond, .. } => touch(cond, idx),
            IrOp::Call { dst, args, .. } => {
                for a in args {
                    touch(a, idx);
                }
                if let Some(d) = dst {
                    touch(d, idx);
                }
            }
            IrOp::Return(Some(v)) => touch(v, idx),
            IrOp::Return(None) | IrOp::Label(_) | IrOp::Jump(_) | IrOp::InlineAsm(_) => {}
        }
    }

    let mut ordered: Vec<(String, usize, usize)> = intervals
        .into_iter()
        .map(|(k, (s, e))| (k, s, e))
        .collect();
    ordered.sort_by_key(|(_, s, e)| (*s, *e));

    // Each entry in `slot_ends` holds the last-use index of the temp currently occupying that slot.
    let mut slot_ends: Vec<usize> = Vec::new();
    let mut assignment: BTreeMap<String, usize> = BTreeMap::new();

    for (name, start, end) in ordered {
        if let Some((slot_idx, slot_end)) = slot_ends
            .iter_mut()
            .enumerate()
            .find(|(_, slot_end)| **slot_end < start)
        {
            *slot_end = end;
            assignment.insert(name, slot_idx);
        } else {
            let slot_idx = slot_ends.len();
            slot_ends.push(end);
            assignment.insert(name, slot_idx);
        }
    }
    assignment
}

// ===========================================================================
// Built-in Educational Starter Programs (Tier 5 Tiny-C Track)
// ===========================================================================

/// Built-in educational Tiny-C programs demonstrating recursion, bitwise ops, arrays, and MMIO.
pub mod examples {
    /// Recursive Fibonacci sequence demonstrating stack frames and function recursion.
    pub const FIBONACCI: &str = r#"// Tier 5 Example: Recursive Fibonacci
int fib(int n) {
    if (n <= 1) {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}

int main() {
    return fib(7); // Expected: 13
}
"#;

    /// Bitwise Population Count (Hamming weight) demonstrating shifts, masks, and `while`.
    pub const POPCOUNT: &str = r#"// Tier 5 Example: Bitwise Popcount (Hamming Weight)
uint16_t popcount(uint16_t x) {
    uint16_t count = 0;
    while (x != 0) {
        count += (x & 1);
        x >>= 1;
    }
    return count;
}

int main() {
    return popcount(0xB5A3); // 0b1011_0101_1010_0011 -> 9 set bits
}
"#;

    /// In-place Bubble Sort on an array demonstrating indexing `a[i]` and nested `for` loops.
    pub const BUBBLE_SORT: &str = r#"// Tier 5 Example: Array Bubble Sort
int data[5] = {8, 2, 5, 1, 4};

void sort(int a[], int n) {
    for (int i = 0; i < n - 1; i++) {
        for (int j = 0; j < n - 1 - i; j++) {
            if (a[j] > a[j + 1]) {
                int tmp = a[j];
                a[j] = a[j + 1];
                a[j + 1] = tmp;
            }
        }
    }
}

int main() {
    sort(data, 5);
    return data[0] + data[4]; // Expected: 1 + 8 = 9
}
"#;

    /// Memory-Mapped GPIO Blink demonstrating pointer dereference `*gpio = val` and inline `asm`.
    pub const GPIO_BLINK: &str = r#"// Tier 5 Example: Memory-Mapped GPIO Blink & Inline Assembly
void delay(int ticks) {
    int i = 0;
    while (i < ticks) {
        asm("nop");
        i++;
    }
}

int main() {
    volatile uint16_t *gpio = (uint16_t *)0xFF00;
    uint16_t pattern = 0x0001;
    for (int step = 0; step < 4; step++) {
        *gpio = pattern;
        pattern = pattern << 1;
        delay(2);
    }
    return *gpio; // Last written value: 0x0008
}
"#;
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::{Bl16AluFunc, Bl16BranchCond, Bl16Instruction};

    /// Minimal reference BL-16 interpreter matching `Bl16Cpu` (word-indexed `imem` + 64KB
    /// little-endian byte-addressed `dmem` with MMIO at `0xFF00..=0xFFFF`).
    fn exec_bl16(words: &[u16], max_steps: usize) -> (u16, Vec<u8>) {
        let mut dmem = vec![0u8; 65536];
        let mut regs = [0u16; 8];
        let mut pc: u16 = 0;
        let mut flag_z = false;
        let mut flag_n = false;
        let mut flag_v = false;
        let mut flag_c = false;

        let read_u16 = |mem: &[u8], addr: u16| -> u16 {
            let lo = mem[addr as usize] as u16;
            let hi = mem[addr.wrapping_add(1) as usize] as u16;
            lo | (hi << 8)
        };
        let write_u16 = |mem: &mut [u8], addr: u16, val: u16| {
            mem[addr as usize] = (val & 0xFF) as u8;
            mem[addr.wrapping_add(1) as usize] = ((val >> 8) & 0xFF) as u8;
        };

        for _ in 0..max_steps {
            let word = words[pc as usize];
            let instr = Bl16Instruction::decode(word).expect("valid BL-16 instruction");
            let mut next_pc = pc.wrapping_add(1);

            match instr {
                Bl16Instruction::Alu { rd, rs1, rs2, func } => {
                    let a = regs[rs1 as usize];
                    let b = regs[rs2 as usize];
                    let res = match func {
                        Bl16AluFunc::Add => {
                            let (r, c) = a.overflowing_add(b);
                            flag_c = c;
                            flag_v = ((a ^ r) & (b ^ r) & 0x8000) != 0;
                            r
                        }
                        Bl16AluFunc::Sub => {
                            let (r, borrow) = a.overflowing_sub(b);
                            flag_c = !borrow;
                            flag_v = ((a ^ b) & (a ^ r) & 0x8000) != 0;
                            r
                        }
                        Bl16AluFunc::And => a & b,
                        Bl16AluFunc::Or => a | b,
                        Bl16AluFunc::Xor => a ^ b,
                        Bl16AluFunc::Shl => a.wrapping_shl((b & 0xF) as u32),
                        Bl16AluFunc::Shr => a.wrapping_shr((b & 0xF) as u32),
                        Bl16AluFunc::Slt => u16::from((a as i16) < (b as i16)),
                    };
                    flag_z = res == 0;
                    flag_n = (res & 0x8000) != 0;
                    if rd != 0 {
                        regs[rd as usize] = res;
                    }
                }
                Bl16Instruction::Addi { rd, rs1, imm6 } => {
                    let a = regs[rs1 as usize];
                    let b = imm6 as i16 as u16;
                    let res = a.wrapping_add(b);
                    flag_z = res == 0;
                    flag_n = (res & 0x8000) != 0;
                    if rd != 0 {
                        regs[rd as usize] = res;
                    }
                }
                Bl16Instruction::Lui { rd, imm9 } => {
                    if rd != 0 {
                        regs[rd as usize] = imm9 << 7;
                    }
                }
                Bl16Instruction::Load { rd, rs1, imm6 } => {
                    let addr = regs[rs1 as usize].wrapping_add(imm6 as i16 as u16);
                    if rd != 0 {
                        regs[rd as usize] = read_u16(&dmem, addr);
                    }
                }
                Bl16Instruction::Store { rs2, rs1, imm6 } => {
                    let addr = regs[rs1 as usize].wrapping_add(imm6 as i16 as u16);
                    write_u16(&mut dmem, addr, regs[rs2 as usize]);
                }
                Bl16Instruction::Branch { cond, offset9 } => {
                    let take = match cond {
                        Bl16BranchCond::Eq => flag_z,
                        Bl16BranchCond::Ne => !flag_z,
                        Bl16BranchCond::Lt => flag_n != flag_v,
                        Bl16BranchCond::Ge => flag_n == flag_v,
                        Bl16BranchCond::Ltu => !flag_c,
                        Bl16BranchCond::Geu => flag_c,
                    };
                    if take {
                        next_pc = pc.wrapping_add(offset9 as u16);
                    }
                }
                Bl16Instruction::Jal { rd, offset9 } => {
                    if rd != 0 {
                        regs[rd as usize] = next_pc;
                    }
                    next_pc = pc.wrapping_add(offset9 as u16);
                }
                Bl16Instruction::Jalr { rd, rs1, imm6 } => {
                    let target = regs[rs1 as usize].wrapping_add(imm6 as i16 as u16);
                    if rd != 0 {
                        regs[rd as usize] = next_pc;
                    }
                    next_pc = target;
                }
                Bl16Instruction::In { rd, .. } => {
                    if rd != 0 {
                        regs[rd as usize] = 0;
                    }
                }
                Bl16Instruction::Out { .. } => {}
                Bl16Instruction::Halt => return (regs[1], dmem),
                Bl16Instruction::Custom { .. } => {}
            }
            regs[0] = 0;
            pc = next_pc;
        }
        panic!("BL-16 test program exceeded {max_steps} steps without halting");
    }

    #[test]
    fn compile_and_execute_fibonacci_recursion() {
        let compiled = compile_tiny_c(examples::FIBONACCI);
        assert!(
            !compiled.has_errors(),
            "Diagnostics: {:?}",
            compiled.program.diagnostics
        );
        assert!(!compiled.ir_listing.is_empty());
        assert!(!compiled.asm_listing.is_empty());
        assert!(!compiled.c_line_to_ir.is_empty());
        assert!(!compiled.c_line_to_asm.is_empty());
        assert!(!compiled.program.words.is_empty());

        let (ret, _) = exec_bl16(&compiled.program.words, 20_000);
        assert_eq!(ret, 13, "fib(7) should return 13");
    }

    #[test]
    fn compile_and_execute_popcount_bitwise() {
        let compiled = compile_tiny_c(examples::POPCOUNT);
        assert!(
            !compiled.has_errors(),
            "Diagnostics: {:?}",
            compiled.program.diagnostics
        );
        let (ret, _) = exec_bl16(&compiled.program.words, 10_000);
        assert_eq!(ret, 9, "popcount(0xB5A3) should return 9");
    }

    #[test]
    fn compile_and_execute_bubble_sort_arrays() {
        let compiled = compile_tiny_c(examples::BUBBLE_SORT);
        assert!(
            !compiled.has_errors(),
            "Diagnostics: {:?}",
            compiled.program.diagnostics
        );
        let (ret, mem) = exec_bl16(&compiled.program.words, 20_000);
        assert_eq!(ret, 9, "data[0] + data[4] should be 1 + 8 = 9");

        let data_addr = *compiled.program.symbols.get("g_data").unwrap() as usize;
        let sorted: Vec<u16> = (0..5)
            .map(|i| u16::from_le_bytes([mem[data_addr + i * 2], mem[data_addr + i * 2 + 1]]))
            .collect();
        assert_eq!(sorted, vec![1, 2, 4, 5, 8]);
    }

    #[test]
    fn compile_and_execute_gpio_mmio_and_inline_asm() {
        let compiled = compile_tiny_c(examples::GPIO_BLINK);
        assert!(
            !compiled.has_errors(),
            "Diagnostics: {:?}",
            compiled.program.diagnostics
        );
        assert!(compiled.asm_listing.contains("nop"));
        let (ret, mem) = exec_bl16(&compiled.program.words, 10_000);
        assert_eq!(ret, 0x0008);
        assert_eq!(u16::from_le_bytes([mem[0xFF00], mem[0xFF01]]), 0x0008);
    }

    #[test]
    fn compile_and_execute_pointers_local_arrays_and_bitwise_not() {
        let src = r#"
void swap(int *a, int *b) {
    int t = *a;
    *a = *b;
    *b = t;
}

int main() {
    int buf[3] = {10, 20, 30};
    swap(&buf[0], &buf[2]);
    int x = (~0) & 0x00FF;
    return (buf[0] - buf[2]) + (x ^ 0x00F0); // (30 - 10) + 15 = 35
}
"#;
        let compiled = compile_tiny_c(src);
        assert!(
            !compiled.has_errors(),
            "Diagnostics: {:?}",
            compiled.program.diagnostics
        );
        let (ret, _) = exec_bl16(&compiled.program.words, 10_000);
        assert_eq!(ret, 35);
    }

    #[test]
    fn compile_and_execute_many_args_mul_comparisons_and_span_maps() {
        let src = r#"
int combine(int a, int b, int c, int d, int e) {
    int prod = a * b;
    int acc = prod + c + d + e;
    if ((a < b) && (c <= d) && (e >= 5) && (d != 0)) {
        acc = acc + 10;
    } else {
        acc = 0;
    }
    if ((a == 99) || (b == 3)) {
        acc = acc | 0x0100;
    }
    return acc;
}

int main() {
    return combine(2, 3, 4, 5, 6); // (2*3) + 4 + 5 + 6 + 10 = 31; 31 | 0x100 = 0x11F (287)
}
"#;
        let compiled = compile_tiny_c(src);
        assert!(
            !compiled.has_errors(),
            "Diagnostics: {:?}",
            compiled.program.diagnostics
        );

        let ir_line_count = compiled.ir_listing.lines().count();
        let asm_line_count = compiled.asm_listing.lines().count();
        assert!(!compiled.c_line_to_ir.is_empty());
        assert!(!compiled.c_line_to_asm.is_empty());
        for ir_lines in compiled.c_line_to_ir.values() {
            assert!(!ir_lines.is_empty());
            for &ln in ir_lines {
                assert!(ln >= 1 && ln <= ir_line_count, "IR line {ln} out of 1..={ir_line_count}");
            }
        }
        for asm_lines in compiled.c_line_to_asm.values() {
            assert!(!asm_lines.is_empty());
            for &ln in asm_lines {
                assert!(ln >= 1 && ln <= asm_line_count, "ASM line {ln} out of 1..={asm_line_count}");
            }
        }

        let (ret, _) = exec_bl16(&compiled.program.words, 20_000);
        assert_eq!(ret, 0x011F);
    }

    #[test]
    fn tiny_c_semantic_errors_produce_friendly_diagnostics() {
        let bad = r#"
int main() {
    int x = unknown_var + 1;
    return missing_fn(x);
}
"#;
        let compiled = compile_tiny_c(bad);
        assert!(compiled.has_errors());
        assert!(compiled
            .program
            .diagnostics
            .iter()
            .any(|d| d.code == "C-E024" && d.hint.is_some()));
        assert!(compiled
            .program
            .diagnostics
            .iter()
            .any(|d| d.code == "C-E026" && d.hint.is_some()));
    }
}
