//! Resilient Verilog-2005 / SystemVerilog-subset lexer with accurate 1-based line/column spans.

use crate::ast::NumberLiteral;
use bitlevel_core::{Diagnostic, LogicBit, LogicVec, SourceKind, Span};
use std::collections::HashMap;

/// Lexical token kinds for the BitLevel Verilog subset.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Keywords
    Module,
    Endmodule,
    Input,
    Output,
    Inout,
    Wire,
    Reg,
    Logic,
    Integer,
    Signed,
    Unsigned,
    Parameter,
    Localparam,
    Assign,
    Always,
    AlwaysComb,
    AlwaysFf,
    AlwaysLatch,
    Posedge,
    Negedge,
    Begin,
    End,
    If,
    Else,
    Case,
    Casex,
    Casez,
    Default,
    Endcase,
    For,
    // Gate primitive keywords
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

    // Identifiers & Literals
    Ident(String),
    SystemIdent(String),
    Number(NumberLiteral),
    StringLit(String),

    // Punctuation
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Semi,
    Comma,
    Colon,
    Dot,
    Hash,
    At,
    Question,
    PlusColon,
    MinusColon,

    // Operators
    AssignEq,  // =
    NonBlock,  // <=  (disambiguated by parser context vs Le)
    EqEq,      // ==
    Neq,       // !=
    CaseEq,    // ===
    CaseNeq,   // !==
    Lt,        // <
    Gt,        // >
    Ge,        // >=
    Plus,      // +
    Minus,     // -
    Star,      // *
    Slash,     // /
    Percent,   // %
    Tilde,     // ~
    Bang,      // !
    Amp,       // &
    AmpAmp,    // &&
    Pipe,      // |
    PipePipe,  // ||
    Caret,     // ^
    TildeAmp,  // ~&
    TildePipe, // ~|
    TildeCaret,// ~^ or ^~
    Shl,       // <<
    Shr,       // >>
    Ashl,      // <<<
    Ashr,      // >>>

    Eof,
}

impl TokenKind {
    /// Human-readable description for syntax error messages.
    pub fn describe(&self) -> String {
        match self {
            TokenKind::Module => "`module`".into(),
            TokenKind::Endmodule => "`endmodule`".into(),
            TokenKind::Input => "`input`".into(),
            TokenKind::Output => "`output`".into(),
            TokenKind::Inout => "`inout`".into(),
            TokenKind::Wire => "`wire`".into(),
            TokenKind::Reg => "`reg`".into(),
            TokenKind::Logic => "`logic`".into(),
            TokenKind::Integer => "`integer`".into(),
            TokenKind::Signed => "`signed`".into(),
            TokenKind::Unsigned => "`unsigned`".into(),
            TokenKind::Parameter => "`parameter`".into(),
            TokenKind::Localparam => "`localparam`".into(),
            TokenKind::Assign => "`assign`".into(),
            TokenKind::Always => "`always`".into(),
            TokenKind::AlwaysComb => "`always_comb`".into(),
            TokenKind::AlwaysFf => "`always_ff`".into(),
            TokenKind::AlwaysLatch => "`always_latch`".into(),
            TokenKind::Posedge => "`posedge`".into(),
            TokenKind::Negedge => "`negedge`".into(),
            TokenKind::Begin => "`begin`".into(),
            TokenKind::End => "`end`".into(),
            TokenKind::If => "`if`".into(),
            TokenKind::Else => "`else`".into(),
            TokenKind::Case => "`case`".into(),
            TokenKind::Casex => "`casex`".into(),
            TokenKind::Casez => "`casez`".into(),
            TokenKind::Default => "`default`".into(),
            TokenKind::Endcase => "`endcase`".into(),
            TokenKind::For => "`for`".into(),
            TokenKind::Nand => "`nand`".into(),
            TokenKind::And => "`and`".into(),
            TokenKind::Or => "`or`".into(),
            TokenKind::Nor => "`nor`".into(),
            TokenKind::Xor => "`xor`".into(),
            TokenKind::Xnor => "`xnor`".into(),
            TokenKind::Not => "`not`".into(),
            TokenKind::Buf => "`buf`".into(),
            TokenKind::Bufif1 => "`bufif1`".into(),
            TokenKind::Bufif0 => "`bufif0`".into(),
            TokenKind::Notif1 => "`notif1`".into(),
            TokenKind::Notif0 => "`notif0`".into(),
            TokenKind::Ident(s) => format!("identifier `{s}`"),
            TokenKind::SystemIdent(s) => format!("system call `${s}`"),
            TokenKind::Number(_) => "number literal".into(),
            TokenKind::StringLit(_) => "string literal".into(),
            TokenKind::LParen => "`(`".into(),
            TokenKind::RParen => "`)`".into(),
            TokenKind::LBracket => "`[`".into(),
            TokenKind::RBracket => "`]`".into(),
            TokenKind::LBrace => "`{`".into(),
            TokenKind::RBrace => "`}`".into(),
            TokenKind::Semi => "`;`".into(),
            TokenKind::Comma => "`,`".into(),
            TokenKind::Colon => "`:`".into(),
            TokenKind::Dot => "`.`".into(),
            TokenKind::Hash => "`#`".into(),
            TokenKind::At => "`@`".into(),
            TokenKind::Question => "`?`".into(),
            TokenKind::PlusColon => "`+:`".into(),
            TokenKind::MinusColon => "`-:`".into(),
            TokenKind::AssignEq => "`=`".into(),
            TokenKind::NonBlock => "`<=`".into(),
            TokenKind::EqEq => "`==`".into(),
            TokenKind::Neq => "`!=`".into(),
            TokenKind::CaseEq => "`===`".into(),
            TokenKind::CaseNeq => "`!==`".into(),
            TokenKind::Lt => "`<`".into(),
            TokenKind::Gt => "`>`".into(),
            TokenKind::Ge => "`>=`".into(),
            TokenKind::Plus => "`+`".into(),
            TokenKind::Minus => "`-`".into(),
            TokenKind::Star => "`*`".into(),
            TokenKind::Slash => "`/`".into(),
            TokenKind::Percent => "`%`".into(),
            TokenKind::Tilde => "`~`".into(),
            TokenKind::Bang => "`!`".into(),
            TokenKind::Amp => "`&`".into(),
            TokenKind::AmpAmp => "`&&`".into(),
            TokenKind::Pipe => "`|`".into(),
            TokenKind::PipePipe => "`||`".into(),
            TokenKind::Caret => "`^`".into(),
            TokenKind::TildeAmp => "`~&`".into(),
            TokenKind::TildePipe => "`~|`".into(),
            TokenKind::TildeCaret => "`~^`".into(),
            TokenKind::Shl => "`<<`".into(),
            TokenKind::Shr => "`>>`".into(),
            TokenKind::Ashl => "`<<<`".into(),
            TokenKind::Ashr => "`>>>`".into(),
            TokenKind::Eof => "end of file".into(),
        }
    }
}

/// A token paired with its source [`Span`].
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

/// Output of lexing Verilog source text.
#[derive(Debug, Clone)]
pub struct LexOutput {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Tokenize a Verilog source string into tokens + lexical diagnostics.
pub fn lex(source: &str) -> LexOutput {
    let mut lexer = Lexer::new(source);
    lexer.run();
    LexOutput {
        tokens: lexer.tokens,
        diagnostics: lexer.diagnostics,
    }
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    col: usize,
    tokens: Vec<Token>,
    diagnostics: Vec<Diagnostic>,
    defines: HashMap<String, String>,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: 1,
            col: 1,
            tokens: Vec::new(),
            diagnostics: Vec::new(),
            defines: HashMap::new(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn advance(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(b)
    }

    fn span_from(&self, start_line: usize, start_col: usize, start_byte: usize) -> Span {
        Span::new(start_line, start_col, self.line, self.col, start_byte, self.pos)
    }

    fn run(&mut self) {
        while let Some(b) = self.peek() {
            // Skip whitespace
            if b.is_ascii_whitespace() {
                self.advance();
                continue;
            }

            // Line comment //
            if b == b'/' && self.peek_at(1) == Some(b'/') {
                while let Some(c) = self.peek() {
                    self.advance();
                    if c == b'\n' {
                        break;
                    }
                }
                continue;
            }

            // Block comment /* ... */
            if b == b'/' && self.peek_at(1) == Some(b'*') {
                let start_line = self.line;
                let start_col = self.col;
                let start_byte = self.pos;
                self.advance();
                self.advance();
                let mut closed = false;
                while let Some(c) = self.peek() {
                    if c == b'*' && self.peek_at(1) == Some(b'/') {
                        self.advance();
                        self.advance();
                        closed = true;
                        break;
                    }
                    self.advance();
                }
                if !closed {
                    let span = self.span_from(start_line, start_col, start_byte);
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E001",
                            "Unterminated block comment `/*`",
                        )
                        .with_span(span)
                        .with_hint("Close the block comment with `*/`."),
                    );
                }
                continue;
            }

            // Compiler directive or macro reference: `timescale, `define, `MY_MACRO
            if b == b'`' {
                self.lex_directive();
                continue;
            }

            let start_line = self.line;
            let start_col = self.col;
            let start_byte = self.pos;

            // String literal
            if b == b'"' {
                self.advance();
                let mut s = String::new();
                let mut closed = false;
                while let Some(c) = self.peek() {
                    if c == b'"' {
                        self.advance();
                        closed = true;
                        break;
                    }
                    if c == b'\\' {
                        self.advance();
                        if let Some(esc) = self.advance() {
                            match esc {
                                b'n' => s.push('\n'),
                                b't' => s.push('\t'),
                                b'"' => s.push('"'),
                                b'\\' => s.push('\\'),
                                other => s.push(other as char),
                            }
                        }
                    } else if c == b'\n' {
                        break;
                    } else {
                        s.push(c as char);
                        self.advance();
                    }
                }
                let span = self.span_from(start_line, start_col, start_byte);
                if !closed {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E002",
                            "Unterminated string literal",
                        )
                        .with_span(span)
                        .with_hint("Add a closing `\"` on the same line."),
                    );
                }
                self.tokens.push(Token {
                    kind: TokenKind::StringLit(s),
                    span,
                });
                continue;
            }

            // System identifier ($clog2, etc.)
            if b == b'$' {
                self.advance();
                let name_start = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_ascii_alphanumeric() || c == b'_' {
                        self.advance();
                    } else {
                        break;
                    }
                }
                let name = self.src[name_start..self.pos].to_string();
                let span = self.span_from(start_line, start_col, start_byte);
                self.tokens.push(Token {
                    kind: TokenKind::SystemIdent(name),
                    span,
                });
                continue;
            }

            // Escaped identifier (\ident<whitespace>)
            if b == b'\\' {
                self.advance();
                let name_start = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_ascii_whitespace() {
                        break;
                    }
                    self.advance();
                }
                let name = self.src[name_start..self.pos].to_string();
                let span = self.span_from(start_line, start_col, start_byte);
                self.tokens.push(Token {
                    kind: TokenKind::Ident(name),
                    span,
                });
                continue;
            }

            // Identifiers & keywords
            if b.is_ascii_alphabetic() || b == b'_' {
                while let Some(c) = self.peek() {
                    if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' {
                        self.advance();
                    } else {
                        break;
                    }
                }
                let text = &self.src[start_byte..self.pos];
                let span = self.span_from(start_line, start_col, start_byte);
                let kind = keyword_or_ident(text);
                self.tokens.push(Token { kind, span });
                continue;
            }

            // Numbers: sized (8'hFF, 4'b1010, 1'bz), unsized based ('hFF, 'b0), SV fill ('0, '1, 'x, 'z), or decimal (42)
            if b.is_ascii_digit() || b == b'\'' {
                self.lex_number();
                continue;
            }

            // Operators & Punctuation
            self.lex_operator_or_punct();
        }

        let eof_span = Span::new(self.line, self.col, self.line, self.col, self.pos, self.pos);
        self.tokens.push(Token {
            kind: TokenKind::Eof,
            span: eof_span,
        });
    }

    fn lex_directive(&mut self) {
        let start_line = self.line;
        let start_col = self.col;
        let start_byte = self.pos;
        self.advance(); // consume '`'
        let name_start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == b'_' {
                self.advance();
            } else {
                break;
            }
        }
        let dir_name = self.src[name_start..self.pos].to_string();
        match dir_name.as_str() {
            "timescale" | "default_nettype" | "include" | "ifdef" | "ifndef" | "elsif"
            | "else" | "endif" | "undef" | "resetall" | "celldefine" | "endcelldefine" => {
                // Skip rest of directive line gracefully
                while let Some(c) = self.peek() {
                    self.advance();
                    if c == b'\n' {
                        break;
                    }
                }
            }
            "define" => {
                // Parse `define NAME VALUE\n
                while matches!(self.peek(), Some(b' ' | b'\t')) {
                    self.advance();
                }
                let key_start = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_ascii_alphanumeric() || c == b'_' {
                        self.advance();
                    } else {
                        break;
                    }
                }
                let key = self.src[key_start..self.pos].to_string();
                while matches!(self.peek(), Some(b' ' | b'\t')) {
                    self.advance();
                }
                let val_start = self.pos;
                while let Some(c) = self.peek() {
                    if c == b'\n' || (c == b'/' && self.peek_at(1) == Some(b'/')) {
                        break;
                    }
                    self.advance();
                }
                let val = self.src[val_start..self.pos].trim().to_string();
                // Skip rest of line if we stopped at //
                while let Some(c) = self.peek() {
                    self.advance();
                    if c == b'\n' {
                        break;
                    }
                }
                if !key.is_empty() {
                    self.defines.insert(key, val);
                }
            }
            other => {
                if let Some(expansion) = self.defines.get(other).cloned() {
                    // Sub-lex the macro expansion and preserve current span
                    let span = self.span_from(start_line, start_col, start_byte);
                    let sub = lex(&expansion);
                    for mut tok in sub.tokens {
                        if tok.kind != TokenKind::Eof {
                            tok.span = span;
                            self.tokens.push(tok);
                        }
                    }
                } else {
                    let span = self.span_from(start_line, start_col, start_byte);
                    self.diagnostics.push(
                        Diagnostic::warning(
                            SourceKind::Verilog,
                            "HDL-W009",
                            format!("Unknown compiler directive or undefined macro `` `{other} ``"),
                        )
                        .with_span(span)
                        .with_hint("Define macros with `` `define NAME value `` or use `localparam`."),
                    );
                }
            }
        }
    }

    fn lex_number(&mut self) {
        let start_line = self.line;
        let start_col = self.col;
        let start_byte = self.pos;

        // Optional decimal size prefix before `'`
        let mut size_str = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == b'_' {
                if c != b'_' {
                    size_str.push(c as char);
                }
                self.advance();
            } else {
                break;
            }
        }

        // Check for base specifier `'`
        if self.peek() != Some(b'\'') {
            // Plain unsized decimal literal
            let span = self.span_from(start_line, start_col, start_byte);
            match size_str.parse::<u128>() {
                Ok(val) => {
                    let min_width = if val == 0 {
                        1
                    } else {
                        (128 - val.leading_zeros()) as usize
                    };
                    let width = min_width.max(1);
                    self.tokens.push(Token {
                        kind: TokenKind::Number(NumberLiteral {
                            width: None,
                            signed: false,
                            value: LogicVec::from_u128(val, width),
                            is_fill: false,
                            is_unsized_dec: true,
                        }),
                        span,
                    });
                }
                Err(_) => {
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E003",
                            format!("Invalid decimal literal `{}`", &self.src[start_byte..self.pos]),
                        )
                        .with_span(span)
                        .with_hint("Use a valid decimal integer or sized literal like `8'd42`."),
                    );
                }
            }
            return;
        }

        // Consume `'`
        self.advance();
        let explicit_width = if size_str.is_empty() {
            None
        } else {
            match size_str.parse::<usize>() {
                Ok(w) if w > 0 => Some(w),
                _ => {
                    let span = self.span_from(start_line, start_col, start_byte);
                    self.diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Verilog,
                            "HDL-E003",
                            format!("Invalid bit width `{size_str}` in sized literal"),
                        )
                        .with_span(span)
                        .with_hint("Bit width must be a positive integer, e.g. `4'b1010` or `8'hFF`."),
                    );
                    Some(1)
                }
            }
        };

        // Handle SystemVerilog unsized fill literals `'0`, `'1`, `'x`, `'z`
        if explicit_width.is_none() {
            if let Some(fill_ch) = self.peek() {
                let next_is_alnum = self
                    .peek_at(1)
                    .map(|c| c.is_ascii_alphanumeric() || c == b'_')
                    .unwrap_or(false);
                if !next_is_alnum && matches!(fill_ch, b'0' | b'1' | b'x' | b'X' | b'z' | b'Z') {
                    self.advance();
                    let bit = LogicBit::from_char(fill_ch as char).unwrap_or(LogicBit::Zero);
                    let span = self.span_from(start_line, start_col, start_byte);
                    self.tokens.push(Token {
                        kind: TokenKind::Number(NumberLiteral {
                            width: None,
                            signed: false,
                            value: LogicVec::from_bit(bit),
                            is_fill: true,
                            is_unsized_dec: false,
                        }),
                        span,
                    });
                    return;
                }
            }
        }

        // Optional signedness `s` / `S`
        let mut signed = false;
        if matches!(self.peek(), Some(b's' | b'S')) {
            signed = true;
            self.advance();
        }

        // Radix: b/B, o/O, d/D, h/H
        let radix = match self.advance() {
            Some(b'b' | b'B') => 'b',
            Some(b'o' | b'O') => 'o',
            Some(b'd' | b'D') => 'd',
            Some(b'h' | b'H') => 'h',
            other => {
                let span = self.span_from(start_line, start_col, start_byte);
                let got = other.map(|c| c as char).unwrap_or(' ');
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::Verilog,
                        "HDL-E004",
                        format!("Invalid base specifier `'{got}` in Verilog literal"),
                    )
                    .with_span(span)
                    .with_hint("Use `'b` (binary), `'d` (decimal), `'h` (hex), or `'o` (octal), e.g. `8'hFF`."),
                );
                return;
            }
        };

        // Allow optional whitespace between base and digits per IEEE 1364
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.advance();
        }

        // Consume digits
        let digits_start = self.pos;
        while let Some(c) = self.peek() {
            let ok = match radix {
                'b' => matches!(c, b'0' | b'1' | b'x' | b'X' | b'z' | b'Z' | b'?' | b'_'),
                'o' => matches!(c, b'0'..=b'7' | b'x' | b'X' | b'z' | b'Z' | b'?' | b'_'),
                'd' => matches!(c, b'0'..=b'9' | b'x' | b'X' | b'z' | b'Z' | b'?' | b'_'),
                'h' => matches!(
                    c,
                    b'0'..=b'9'
                        | b'a'..=b'f'
                        | b'A'..=b'F'
                        | b'x'
                        | b'X'
                        | b'z'
                        | b'Z'
                        | b'?'
                        | b'_'
                ),
                _ => false,
            };
            if ok {
                self.advance();
            } else {
                break;
            }
        }
        let raw_digits = &self.src[digits_start..self.pos];
        let clean: String = raw_digits.chars().filter(|&c| c != '_').collect();
        let span = self.span_from(start_line, start_col, start_byte);

        if clean.is_empty() {
            self.diagnostics.push(
                Diagnostic::error(
                    SourceKind::Verilog,
                    "HDL-E004",
                    format!("Missing digits after base specifier `'{radix}`"),
                )
                .with_span(span)
                .with_hint("Provide digits after the base, e.g. `4'b1010` or `8'hFF`."),
            );
            return;
        }

        let parsed = match radix {
            'b' => parse_based_bits(&clean, 1, explicit_width),
            'o' => parse_based_bits(&clean, 3, explicit_width),
            'h' => parse_based_bits(&clean, 4, explicit_width),
            'd' => parse_decimal_based(&clean, explicit_width),
            _ => None,
        };

        match parsed {
            Some(vec) => {
                self.tokens.push(Token {
                    kind: TokenKind::Number(NumberLiteral {
                        width: explicit_width,
                        signed,
                        value: vec,
                        is_fill: false,
                        is_unsized_dec: false,
                    }),
                    span,
                });
            }
            None => {
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::Verilog,
                        "HDL-E004",
                        format!("Malformed base-`{radix}` literal `{}`", &self.src[start_byte..self.pos]),
                    )
                    .with_span(span)
                    .with_hint("Check that all digits match the specified radix (`'b`, `'o`, `'d`, `'h`)."),
                );
            }
        }
    }

    fn lex_operator_or_punct(&mut self) {
        let start_line = self.line;
        let start_col = self.col;
        let start_byte = self.pos;
        let b0 = self.advance().unwrap();
        let b1 = self.peek();
        let b2 = self.peek_at(1);

        let kind = match (b0, b1, b2) {
            (b'=', Some(b'='), Some(b'=')) => {
                self.advance();
                self.advance();
                TokenKind::CaseEq
            }
            (b'!', Some(b'='), Some(b'=')) => {
                self.advance();
                self.advance();
                TokenKind::CaseNeq
            }
            (b'<', Some(b'<'), Some(b'<')) => {
                self.advance();
                self.advance();
                TokenKind::Ashl
            }
            (b'>', Some(b'>'), Some(b'>')) => {
                self.advance();
                self.advance();
                TokenKind::Ashr
            }
            (b'=', Some(b'='), _) => {
                self.advance();
                TokenKind::EqEq
            }
            (b'!', Some(b'='), _) => {
                self.advance();
                TokenKind::Neq
            }
            (b'<', Some(b'='), _) => {
                self.advance();
                TokenKind::NonBlock
            }
            (b'>', Some(b'='), _) => {
                self.advance();
                TokenKind::Ge
            }
            (b'<', Some(b'<'), _) => {
                self.advance();
                TokenKind::Shl
            }
            (b'>', Some(b'>'), _) => {
                self.advance();
                TokenKind::Shr
            }
            (b'&', Some(b'&'), _) => {
                self.advance();
                TokenKind::AmpAmp
            }
            (b'|', Some(b'|'), _) => {
                self.advance();
                TokenKind::PipePipe
            }
            (b'~', Some(b'&'), _) => {
                self.advance();
                TokenKind::TildeAmp
            }
            (b'~', Some(b'|'), _) => {
                self.advance();
                TokenKind::TildePipe
            }
            (b'~', Some(b'^'), _) | (b'^', Some(b'~'), _) => {
                self.advance();
                TokenKind::TildeCaret
            }
            (b'+', Some(b':'), _) => {
                self.advance();
                TokenKind::PlusColon
            }
            (b'-', Some(b':'), _) => {
                self.advance();
                TokenKind::MinusColon
            }
            (b'(', _, _) => TokenKind::LParen,
            (b')', _, _) => TokenKind::RParen,
            (b'[', _, _) => TokenKind::LBracket,
            (b']', _, _) => TokenKind::RBracket,
            (b'{', _, _) => TokenKind::LBrace,
            (b'}', _, _) => TokenKind::RBrace,
            (b';', _, _) => TokenKind::Semi,
            (b',', _, _) => TokenKind::Comma,
            (b':', _, _) => TokenKind::Colon,
            (b'.', _, _) => TokenKind::Dot,
            (b'#', _, _) => TokenKind::Hash,
            (b'@', _, _) => TokenKind::At,
            (b'?', _, _) => TokenKind::Question,
            (b'=', _, _) => TokenKind::AssignEq,
            (b'<', _, _) => TokenKind::Lt,
            (b'>', _, _) => TokenKind::Gt,
            (b'+', _, _) => TokenKind::Plus,
            (b'-', _, _) => TokenKind::Minus,
            (b'*', _, _) => TokenKind::Star,
            (b'/', _, _) => TokenKind::Slash,
            (b'%', _, _) => TokenKind::Percent,
            (b'~', _, _) => TokenKind::Tilde,
            (b'!', _, _) => TokenKind::Bang,
            (b'&', _, _) => TokenKind::Amp,
            (b'|', _, _) => TokenKind::Pipe,
            (b'^', _, _) => TokenKind::Caret,
            _ => {
                let span = self.span_from(start_line, start_col, start_byte);
                self.diagnostics.push(
                    Diagnostic::error(
                        SourceKind::Verilog,
                        "HDL-E005",
                        format!("Unexpected character `{}`", b0 as char),
                    )
                    .with_span(span)
                    .with_hint("Remove this character or check for a typo in an operator."),
                );
                return;
            }
        };

        let span = self.span_from(start_line, start_col, start_byte);
        self.tokens.push(Token { kind, span });
    }
}

fn keyword_or_ident(text: &str) -> TokenKind {
    match text {
        "module" => TokenKind::Module,
        "endmodule" => TokenKind::Endmodule,
        "input" => TokenKind::Input,
        "output" => TokenKind::Output,
        "inout" => TokenKind::Inout,
        "wire" => TokenKind::Wire,
        "reg" => TokenKind::Reg,
        "logic" => TokenKind::Logic,
        "integer" => TokenKind::Integer,
        "signed" => TokenKind::Signed,
        "unsigned" => TokenKind::Unsigned,
        "parameter" => TokenKind::Parameter,
        "localparam" => TokenKind::Localparam,
        "assign" => TokenKind::Assign,
        "always" => TokenKind::Always,
        "always_comb" => TokenKind::AlwaysComb,
        "always_ff" => TokenKind::AlwaysFf,
        "always_latch" => TokenKind::AlwaysLatch,
        "posedge" => TokenKind::Posedge,
        "negedge" => TokenKind::Negedge,
        "begin" => TokenKind::Begin,
        "end" => TokenKind::End,
        "if" => TokenKind::If,
        "else" => TokenKind::Else,
        "case" => TokenKind::Case,
        "casex" => TokenKind::Casex,
        "casez" => TokenKind::Casez,
        "default" => TokenKind::Default,
        "endcase" => TokenKind::Endcase,
        "for" => TokenKind::For,
        "nand" => TokenKind::Nand,
        "and" => TokenKind::And,
        "or" => TokenKind::Or,
        "nor" => TokenKind::Nor,
        "xor" => TokenKind::Xor,
        "xnor" => TokenKind::Xnor,
        "not" => TokenKind::Not,
        "buf" => TokenKind::Buf,
        "bufif1" => TokenKind::Bufif1,
        "bufif0" => TokenKind::Bufif0,
        "notif1" => TokenKind::Notif1,
        "notif0" => TokenKind::Notif0,
        _ => TokenKind::Ident(text.to_string()),
    }
}

/// Parse binary (`bits_per_digit=1`), octal (`3`), or hex (`4`) digits into a `LogicVec`
/// honoring Verilog MSB extension rules (leading `x` extends with `X`, leading `z` extends with `Z`,
/// otherwise zero-extends to `explicit_width`).
fn parse_based_bits(
    clean: &str,
    bits_per_digit: usize,
    explicit_width: Option<usize>,
) -> Option<LogicVec> {
    let mut bits_msb = Vec::with_capacity(clean.len() * bits_per_digit);
    let radix = 1u32 << bits_per_digit;
    for ch in clean.chars() {
        match ch {
            'x' | 'X' => {
                for _ in 0..bits_per_digit {
                    bits_msb.push(LogicBit::X);
                }
            }
            'z' | 'Z' | '?' => {
                for _ in 0..bits_per_digit {
                    bits_msb.push(LogicBit::Z);
                }
            }
            _ => {
                let d = ch.to_digit(radix)?;
                for shift in (0..bits_per_digit).rev() {
                    bits_msb.push(LogicBit::from_bool(((d >> shift) & 1) != 0));
                }
            }
        }
    }
    if bits_msb.is_empty() {
        return None;
    }
    let msb_fill = match bits_msb[0] {
        LogicBit::X => LogicBit::X,
        LogicBit::Z => LogicBit::Z,
        _ => LogicBit::Zero,
    };
    bits_msb.reverse(); // now LSB-first
    let target_w = explicit_width.unwrap_or(bits_msb.len()).max(1);
    let mut out = Vec::with_capacity(target_w);
    for i in 0..target_w {
        if i < bits_msb.len() {
            out.push(bits_msb[i]);
        } else {
            out.push(msb_fill);
        }
    }
    Some(LogicVec::from_bits_lsb(out))
}

fn parse_decimal_based(clean: &str, explicit_width: Option<usize>) -> Option<LogicVec> {
    let target_w = explicit_width.unwrap_or(32).max(1);
    if clean.len() == 1 {
        match clean.as_bytes()[0] {
            b'x' | b'X' => return Some(LogicVec::unknown(target_w)),
            b'z' | b'Z' | b'?' => return Some(LogicVec::high_z(target_w)),
            _ => {}
        }
    }
    let val = clean.parse::<u128>().ok()?;
    let w = explicit_width.unwrap_or_else(|| {
        if val == 0 {
            1
        } else {
            (128 - val.leading_zeros()) as usize
        }
    });
    Some(LogicVec::from_u128(val, w.max(1)))
}
