//! Resilient recursive-descent Verilog-2005 / SystemVerilog-subset parser with friendly diagnostics.

use crate::ast::*;
use crate::lexer::{lex, Token, TokenKind};
use bitlevel_core::{Diagnostic, PortDir, SourceKind, Span};

/// Result of parsing a Verilog source string.
#[derive(Debug, Clone)]
pub struct ParseOutput {
    pub file: SourceFile,
    pub diagnostics: Vec<Diagnostic>,
}

/// Lex and parse a Verilog source string into a [`SourceFile`] AST and diagnostics.
pub fn parse_verilog(source: &str) -> ParseOutput {
    let lex_out = lex(source);
    let mut diagnostics = lex_out.diagnostics;
    let mut parser = Parser::new(lex_out.tokens, &mut diagnostics);
    let file = parser.parse_source_file();
    ParseOutput { file, diagnostics }
}

struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'a> Parser<'a> {
    fn new(tokens: Vec<Token>, diagnostics: &'a mut Vec<Diagnostic>) -> Self {
        Self {
            tokens,
            pos: 0,
            diagnostics,
        }
    }

    fn current(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("lexer always emits Eof"))
    }

    fn peek_kind(&self) -> &TokenKind {
        &self.current().kind
    }

    fn peek_kind_at(&self, offset: usize) -> &TokenKind {
        self.tokens
            .get(self.pos + offset)
            .map(|t| &t.kind)
            .unwrap_or(&TokenKind::Eof)
    }

    fn is_eof(&self) -> bool {
        matches!(self.peek_kind(), TokenKind::Eof)
    }

    fn advance(&mut self) -> Token {
        let tok = self.current().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn check(&self, kind: &TokenKind) -> bool {
        self.peek_kind() == kind
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.check(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: &TokenKind, hint: &str) -> Option<Token> {
        if self.check(expected) {
            Some(self.advance())
        } else {
            let cur = self.current().clone();
            self.diagnostics.push(
                Diagnostic::error(
                    SourceKind::Verilog,
                    "HDL-E101",
                    format!(
                        "Expected {}, found {}",
                        expected.describe(),
                        cur.kind.describe()
                    ),
                )
                .with_span(cur.span)
                .with_hint(hint),
            );
            None
        }
    }

    fn expect_ident(&mut self, context: &str) -> Option<(String, Span)> {
        let cur = self.current().clone();
        if let TokenKind::Ident(name) = cur.kind {
            self.advance();
            Some((name, cur.span))
        } else {
            self.diagnostics.push(
                Diagnostic::error(
                    SourceKind::Verilog,
                    "HDL-E102",
                    format!(
                        "Expected identifier for {context}, found {}",
                        cur.kind.describe()
                    ),
                )
                .with_span(cur.span)
                .with_hint(format!(
                    "Provide a valid Verilog identifier name for {context} (letters, digits, underscores)."
                )),
            );
            None
        }
    }

    fn merge_span(start: Span, end: Span) -> Span {
        Span::new(
            start.line,
            start.col,
            end.end_line,
            end.end_col,
            start.byte_start,
            end.byte_end,
        )
    }

    fn error(&mut self, code: &str, msg: impl Into<String>, span: Span, hint: impl Into<String>) {
        self.diagnostics.push(
            Diagnostic::error(SourceKind::Verilog, code, msg)
                .with_span(span)
                .with_hint(hint),
        );
    }

    fn sync_to_semi_or_item(&mut self) {
        while !self.is_eof() {
            match self.peek_kind() {
                TokenKind::Semi => {
                    self.advance();
                    break;
                }
                TokenKind::Endmodule
                | TokenKind::Assign
                | TokenKind::Always
                | TokenKind::AlwaysComb
                | TokenKind::AlwaysFf
                | TokenKind::AlwaysLatch
                | TokenKind::Wire
                | TokenKind::Reg
                | TokenKind::Logic
                | TokenKind::Input
                | TokenKind::Output
                | TokenKind::Inout
                | TokenKind::Parameter
                | TokenKind::Localparam => break,
                _ => {
                    self.advance();
                }
            }
        }
    }

    fn parse_source_file(&mut self) -> SourceFile {
        let mut modules = Vec::new();
        while !self.is_eof() {
            if self.check(&TokenKind::Module) {
                if let Some(m) = self.parse_module() {
                    modules.push(m);
                }
            } else {
                let tok = self.advance();
                self.error(
                    "HDL-E100",
                    format!("Expected `module` declaration, found {}", tok.kind.describe()),
                    tok.span,
                    "Wrap your Verilog hardware description inside `module <name> (...); ... endmodule`.",
                );
            }
        }
        SourceFile { modules }
    }

    fn parse_module(&mut self) -> Option<Module> {
        let start_tok = self.expect(&TokenKind::Module, "Start module with `module <name>`")?;
        let (name, _) = self.expect_ident("module name")?;

        // Optional `#(parameter ...)` list
        let mut params = Vec::new();
        if self.eat(&TokenKind::Hash) {
            if self.expect(
                &TokenKind::LParen,
                "Parameter lists use `#(parameter WIDTH = 8)`.",
            )
            .is_some()
            {
                while !self.is_eof() && !self.check(&TokenKind::RParen) {
                    let is_local = self.eat(&TokenKind::Localparam);
                    if !is_local {
                        self.eat(&TokenKind::Parameter);
                    }
                    // Optional type/signed/range before parameter name
                    let _ = self.eat(&TokenKind::Integer)
                        || self.eat(&TokenKind::Logic)
                        || self.eat(&TokenKind::Reg);
                    let _ = self.eat(&TokenKind::Signed) || self.eat(&TokenKind::Unsigned);
                    let range = self.try_parse_range();
                    let Some((pname, pspan)) = self.expect_ident("parameter name") else {
                        self.advance();
                        break;
                    };
                    if self.expect(
                        &TokenKind::AssignEq,
                        "Assign a default value to each parameter, e.g. `parameter WIDTH = 8`.",
                    )
                    .is_some()
                    {
                        if let Some(val) = self.parse_expr() {
                            let full_span = Self::merge_span(pspan, val.span);
                            params.push(ParamDecl {
                                name: pname,
                                is_local,
                                range,
                                value: val,
                                span: full_span,
                            });
                        }
                    }
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(
                    &TokenKind::RParen,
                    "Close the parameter list with `)`.",
                );
            }
        }

        // Optional port list `(...)`
        let mut ports: Vec<PortDecl> = Vec::new();
        let mut non_ansi_port_names: Vec<String> = Vec::new();
        let mut is_ansi = false;

        if self.eat(&TokenKind::LParen) {
            if !self.check(&TokenKind::RParen) {
                is_ansi = matches!(
                    self.peek_kind(),
                    TokenKind::Input | TokenKind::Output | TokenKind::Inout
                );
                if is_ansi {
                    let mut last_dir = PortDir::Input;
                    let mut last_kind = NetKind::Wire;
                    let mut last_signed = false;
                    let mut last_range: Option<Range> = None;

                    while !self.is_eof() && !self.check(&TokenKind::RParen) {
                        let pstart = self.current().span;
                        let mut changed_header = false;
                        if let Some(dir) = self.try_parse_port_dir() {
                            last_dir = dir;
                            last_kind = NetKind::Wire;
                            last_signed = false;
                            last_range = None;
                            changed_header = true;
                        }
                        if let Some(nk) = self.try_parse_net_kind() {
                            last_kind = nk;
                            changed_header = true;
                        }
                        if self.eat(&TokenKind::Signed) {
                            last_signed = true;
                            changed_header = true;
                        } else if self.eat(&TokenKind::Unsigned) {
                            last_signed = false;
                            changed_header = true;
                        }
                        if self.check(&TokenKind::LBracket) {
                            last_range = self.try_parse_range();
                            changed_header = true;
                        }
                        let _ = changed_header;

                        let Some((port_name, name_span)) = self.expect_ident("port name") else {
                            self.advance();
                            break;
                        };
                        ports.push(PortDecl {
                            name: port_name,
                            dir: last_dir,
                            net_kind: last_kind,
                            signed: last_signed,
                            range: last_range.clone(),
                            span: Self::merge_span(pstart, name_span),
                        });
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                } else {
                    // Non-ANSI port name list: (a, b, y)
                    while !self.is_eof() && !self.check(&TokenKind::RParen) {
                        if let Some((pname, _)) = self.expect_ident("port name") {
                            non_ansi_port_names.push(pname);
                        } else {
                            self.advance();
                            break;
                        }
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                }
            }
            self.expect(&TokenKind::RParen, "Close the module port list with `)`.");
        }

        self.expect(
            &TokenKind::Semi,
            "Module headers must end with a semicolon `;`, e.g. `module top (input a, output y);`.",
        );

        // Module body items until `endmodule`
        let mut items = Vec::new();
        while !self.is_eof() && !self.check(&TokenKind::Endmodule) {
            let before = self.pos;
            self.parse_module_item(&mut items);
            if self.pos == before {
                // Safety guard against infinite loop on malformed tokens
                let tok = self.advance();
                self.error(
                    "HDL-E103",
                    format!("Unexpected token {} in module body", tok.kind.describe()),
                    tok.span,
                    "Expected a declaration (`wire`, `reg`, `input`, `output`, `parameter`), `assign`, `always`, gate primitive, or `endmodule`.",
                );
            }
        }

        let end_span = if let Some(tok) = self.expect(
            &TokenKind::Endmodule,
            "Every `module` must be closed with `endmodule`.",
        ) {
            tok.span
        } else {
            self.current().span
        };

        // Reconcile non-ANSI ports from body declarations
        if !is_ansi {
            let mut body_ports: Vec<PortDecl> = Vec::new();
            for item in &items {
                if let ModuleItem::Port(p) = item {
                    body_ports.push(p.clone());
                }
            }
            // Merge subsequent `reg y;` or `wire y;` onto non-ANSI ports
            for item in &items {
                if let ModuleItem::Net(n) = item {
                    if let Some(p) = body_ports.iter_mut().find(|p| p.name == n.name) {
                        p.net_kind = n.net_kind;
                        if p.range.is_none() && n.range.is_some() {
                            p.range = n.range.clone();
                        }
                    }
                }
            }
            if non_ansi_port_names.is_empty() {
                ports = body_ports;
            } else {
                for pname in &non_ansi_port_names {
                    if let Some(decl) = body_ports.iter().find(|p| &p.name == pname) {
                        ports.push(decl.clone());
                    } else {
                        self.error(
                            "HDL-E104",
                            format!("Port `{pname}` listed in module header has no `input`/`output`/`inout` declaration"),
                            start_tok.span,
                            format!("Add `input {pname};` or `output {pname};` inside module `{name}`."),
                        );
                    }
                }
            }
        }

        Some(Module {
            name,
            span: Self::merge_span(start_tok.span, end_span),
            params,
            ports,
            is_ansi,
            items,
        })
    }

    fn try_parse_port_dir(&mut self) -> Option<PortDir> {
        match self.peek_kind() {
            TokenKind::Input => {
                self.advance();
                Some(PortDir::Input)
            }
            TokenKind::Output => {
                self.advance();
                Some(PortDir::Output)
            }
            TokenKind::Inout => {
                self.advance();
                Some(PortDir::InOut)
            }
            _ => None,
        }
    }

    fn try_parse_net_kind(&mut self) -> Option<NetKind> {
        match self.peek_kind() {
            TokenKind::Wire => {
                self.advance();
                Some(NetKind::Wire)
            }
            TokenKind::Reg => {
                self.advance();
                Some(NetKind::Reg)
            }
            TokenKind::Logic => {
                self.advance();
                Some(NetKind::Logic)
            }
            TokenKind::Integer => {
                self.advance();
                Some(NetKind::Integer)
            }
            _ => None,
        }
    }

    fn try_parse_range(&mut self) -> Option<Range> {
        if !self.check(&TokenKind::LBracket) {
            return None;
        }
        let open = self.advance();
        let msb = self.parse_expr()?;
        self.expect(
            &TokenKind::Colon,
            "Bit ranges use `[MSB:LSB]` syntax, e.g. `[7:0]`.",
        );
        let lsb = self.parse_expr()?;
        let close = self
            .expect(&TokenKind::RBracket, "Close the bit range with `]`.")
            .map(|t| t.span)
            .unwrap_or(lsb.span);
        Some(Range {
            msb: Box::new(msb),
            lsb: Box::new(lsb),
            span: Self::merge_span(open.span, close),
        })
    }

    fn parse_module_item(&mut self, items: &mut Vec<ModuleItem>) {
        match self.peek_kind() {
            TokenKind::Parameter | TokenKind::Localparam => {
                self.parse_param_items(items);
            }
            TokenKind::Input | TokenKind::Output | TokenKind::Inout => {
                self.parse_port_decl_items(items);
            }
            TokenKind::Wire | TokenKind::Reg | TokenKind::Logic | TokenKind::Integer => {
                self.parse_net_decl_items(items);
            }
            TokenKind::Assign => {
                self.parse_continuous_assign(items);
            }
            TokenKind::Always
            | TokenKind::AlwaysComb
            | TokenKind::AlwaysFf
            | TokenKind::AlwaysLatch => {
                if let Some(ab) = self.parse_always_block() {
                    items.push(ModuleItem::Always(ab));
                }
            }
            TokenKind::Nand
            | TokenKind::And
            | TokenKind::Or
            | TokenKind::Nor
            | TokenKind::Xor
            | TokenKind::Xnor
            | TokenKind::Not
            | TokenKind::Buf
            | TokenKind::Bufif1
            | TokenKind::Bufif0
            | TokenKind::Notif1
            | TokenKind::Notif0 => {
                if let Some(gate) = self.parse_gate_inst() {
                    items.push(ModuleItem::GateInst(gate));
                }
            }
            TokenKind::Ident(_) => {
                if let Some(inst) = self.parse_module_inst() {
                    items.push(ModuleItem::ModuleInst(inst));
                }
            }
            TokenKind::Semi => {
                self.advance();
            }
            _ => {
                let tok = self.advance();
                self.error(
                    "HDL-E105",
                    format!("Unexpected {} in module body", tok.kind.describe()),
                    tok.span,
                    "Check for a missing `;` on the previous statement or an unsupported construct.",
                );
                self.sync_to_semi_or_item();
            }
        }
    }

    fn parse_param_items(&mut self, items: &mut Vec<ModuleItem>) {
        let start = self.current().span;
        let is_local = self.eat(&TokenKind::Localparam);
        if !is_local {
            self.eat(&TokenKind::Parameter);
        }
        let _ = self.eat(&TokenKind::Integer)
            || self.eat(&TokenKind::Logic)
            || self.eat(&TokenKind::Reg);
        let _ = self.eat(&TokenKind::Signed) || self.eat(&TokenKind::Unsigned);
        let range = self.try_parse_range();

        loop {
            let Some((name, nspan)) = self.expect_ident("parameter name") else {
                self.sync_to_semi_or_item();
                return;
            };
            if self
                .expect(
                    &TokenKind::AssignEq,
                    "Parameters require `= <constant_expr>`, e.g. `localparam IDLE = 2'b00;`.",
                )
                .is_none()
            {
                self.sync_to_semi_or_item();
                return;
            }
            let Some(value) = self.parse_expr() else {
                self.sync_to_semi_or_item();
                return;
            };
            let span = Self::merge_span(start, value.span);
            let _ = nspan;
            items.push(ModuleItem::Param(ParamDecl {
                name,
                is_local,
                range: range.clone(),
                value,
                span,
            }));
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::Semi, "End parameter declaration with `;`.");
    }

    fn parse_port_decl_items(&mut self, items: &mut Vec<ModuleItem>) {
        let start = self.current().span;
        let dir = self.try_parse_port_dir().unwrap();
        let net_kind = self.try_parse_net_kind().unwrap_or(NetKind::Wire);
        let signed = if self.eat(&TokenKind::Signed) {
            true
        } else {
            self.eat(&TokenKind::Unsigned);
            false
        };
        let range = self.try_parse_range();

        loop {
            let Some((name, nspan)) = self.expect_ident("port name") else {
                self.sync_to_semi_or_item();
                return;
            };
            items.push(ModuleItem::Port(PortDecl {
                name,
                dir,
                net_kind,
                signed,
                range: range.clone(),
                span: Self::merge_span(start, nspan),
            }));
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::Semi, "End port declaration with `;`.");
    }

    fn parse_net_decl_items(&mut self, items: &mut Vec<ModuleItem>) {
        let start = self.current().span;
        let net_kind = self.try_parse_net_kind().unwrap();
        let signed = if self.eat(&TokenKind::Signed) {
            true
        } else {
            self.eat(&TokenKind::Unsigned);
            false
        };
        let range = self.try_parse_range();

        loop {
            let Some((name, nspan)) = self.expect_ident("signal name") else {
                self.sync_to_semi_or_item();
                return;
            };
            let array_range = self.try_parse_range();
            let init = if self.eat(&TokenKind::AssignEq) {
                self.parse_expr()
            } else {
                None
            };
            let end_span = init.as_ref().map(|e| e.span).unwrap_or(nspan);
            items.push(ModuleItem::Net(NetDecl {
                name,
                net_kind,
                signed,
                range: range.clone(),
                array_range,
                init,
                span: Self::merge_span(start, end_span),
            }));
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::Semi, "End signal declaration with `;`.");
    }

    fn parse_continuous_assign(&mut self, items: &mut Vec<ModuleItem>) {
        let start = self.advance().span; // consume `assign`
        loop {
            let Some(lhs) = self.parse_lvalue() else {
                self.sync_to_semi_or_item();
                return;
            };
            if self
                .expect(
                    &TokenKind::AssignEq,
                    "Continuous assignments use `=`, e.g. `assign y = a & b;`.",
                )
                .is_none()
            {
                self.sync_to_semi_or_item();
                return;
            }
            let Some(rhs) = self.parse_expr() else {
                self.sync_to_semi_or_item();
                return;
            };
            let span = Self::merge_span(start, rhs.span);
            items.push(ModuleItem::Assign(ContinuousAssign { lhs, rhs, span }));
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(
            &TokenKind::Semi,
            "End `assign` statement with a semicolon `;`.",
        );
    }

    fn parse_always_block(&mut self) -> Option<AlwaysBlock> {
        let start_tok = self.advance();
        let kind = match start_tok.kind {
            TokenKind::AlwaysComb => AlwaysKind::Comb,
            TokenKind::AlwaysLatch => AlwaysKind::Latch,
            TokenKind::AlwaysFf => {
                let sens = self.parse_sensitivity_list(true)?;
                AlwaysKind::Ff(sens)
            }
            TokenKind::Always => {
                if self.eat(&TokenKind::At) {
                    if self.eat(&TokenKind::Star) {
                        AlwaysKind::Star
                    } else if self.check(&TokenKind::LParen)
                        && matches!(self.peek_kind_at(1), TokenKind::Star)
                        && matches!(self.peek_kind_at(2), TokenKind::RParen)
                    {
                        self.advance(); // (
                        self.advance(); // *
                        self.advance(); // )
                        AlwaysKind::Star
                    } else {
                        let sens = self.parse_sensitivity_list_inner()?;
                        AlwaysKind::Event(sens)
                    }
                } else {
                    self.error(
                        "HDL-E106",
                        "Expected `@(*)` or `@(posedge clk)` after `always`",
                        self.current().span,
                        "Use `always @(*)` / `always_comb` for combinational logic, or `always @(posedge clk)` / `always_ff` for sequential logic.",
                    );
                    AlwaysKind::Star
                }
            }
            _ => return None,
        };

        let body = self.parse_stmt()?;
        let span = Self::merge_span(start_tok.span, stmt_span(&body));
        Some(AlwaysBlock { kind, body, span })
    }

    fn parse_sensitivity_list(&mut self, require_at: bool) -> Option<Vec<SensitivityItem>> {
        if require_at {
            self.expect(
                &TokenKind::At,
                "Use `@(posedge clk)` after `always_ff`.",
            )?;
        }
        self.parse_sensitivity_list_inner()
    }

    fn parse_sensitivity_list_inner(&mut self) -> Option<Vec<SensitivityItem>> {
        self.expect(
            &TokenKind::LParen,
            "Wrap sensitivity list items in parentheses, e.g. `@(posedge clk or negedge rst_n)`.",
        )?;
        let mut items = Vec::new();
        while !self.is_eof() && !self.check(&TokenKind::RParen) {
            let istart = self.current().span;
            let edge = if self.eat(&TokenKind::Posedge) {
                Some(EdgeKind::Posedge)
            } else if self.eat(&TokenKind::Negedge) {
                Some(EdgeKind::Negedge)
            } else {
                None
            };
            let Some((signal, sspan)) = self.expect_ident("sensitivity signal") else {
                self.advance();
                break;
            };
            items.push(SensitivityItem {
                edge,
                signal,
                span: Self::merge_span(istart, sspan),
            });
            if !(self.eat(&TokenKind::Or) || self.eat(&TokenKind::Comma)) {
                break;
            }
        }
        self.expect(
            &TokenKind::RParen,
            "Close the sensitivity list with `)`.",
        );
        Some(items)
    }

    fn parse_gate_inst(&mut self) -> Option<GateInst> {
        let tok = self.advance();
        let kind = match tok.kind {
            TokenKind::Nand => GateKind::Nand,
            TokenKind::And => GateKind::And,
            TokenKind::Or => GateKind::Or,
            TokenKind::Nor => GateKind::Nor,
            TokenKind::Xor => GateKind::Xor,
            TokenKind::Xnor => GateKind::Xnor,
            TokenKind::Not => GateKind::Not,
            TokenKind::Buf => GateKind::Buf,
            TokenKind::Bufif1 => GateKind::Bufif1,
            TokenKind::Bufif0 => GateKind::Bufif0,
            TokenKind::Notif1 => GateKind::Notif1,
            TokenKind::Notif0 => GateKind::Notif0,
            _ => return None,
        };
        let name = if let TokenKind::Ident(s) = self.peek_kind().clone() {
            self.advance();
            Some(s)
        } else {
            None
        };
        self.expect(
            &TokenKind::LParen,
            "Gate primitives take ports in parentheses: `nand u1 (y, a, b);`.",
        )?;
        let mut args = Vec::new();
        while !self.is_eof() && !self.check(&TokenKind::RParen) {
            if let Some(expr) = self.parse_expr() {
                args.push(expr);
            } else {
                break;
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let close = self
            .expect(&TokenKind::RParen, "Close gate port list with `)`.")
            .map(|t| t.span)
            .unwrap_or(tok.span);
        let semi = self
            .expect(&TokenKind::Semi, "End gate instantiation with `;`.")
            .map(|t| t.span)
            .unwrap_or(close);
        Some(GateInst {
            kind,
            name,
            args,
            span: Self::merge_span(tok.span, semi),
        })
    }

    fn parse_module_inst(&mut self) -> Option<ModuleInst> {
        let (module_name, start_span) = self.expect_ident("submodule type name")?;
        let mut param_overrides = Vec::new();
        if self.eat(&TokenKind::Hash) {
            self.expect(
                &TokenKind::LParen,
                "Parameter overrides use `#(.WIDTH(8))` or `#(8)`.",
            )?;
            while !self.is_eof() && !self.check(&TokenKind::RParen) {
                if self.eat(&TokenKind::Dot) {
                    let (pname, _) = self.expect_ident("parameter name")?;
                    self.expect(&TokenKind::LParen, "Use `.PARAM(value)` syntax.")?;
                    let val = self.parse_expr()?;
                    self.expect(&TokenKind::RParen, "Close parameter override with `)`.")?;
                    param_overrides.push((Some(pname), val));
                } else if let Some(val) = self.parse_expr() {
                    param_overrides.push((None, val));
                } else {
                    break;
                }
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RParen, "Close `#(...)` with `)`.")?;
        }

        let Some((inst_name, _)) = self.expect_ident("instance name") else {
            self.sync_to_semi_or_item();
            return None;
        };

        self.expect(
            &TokenKind::LParen,
            "Submodule instances require a port map: `sub u1 (.a(a), .y(y));`.",
        )?;
        let mut connections = Vec::new();
        while !self.is_eof() && !self.check(&TokenKind::RParen) {
            if self.check(&TokenKind::Dot) {
                let dstart = self.advance().span;
                let Some((port, pspan)) = self.expect_ident("port name") else {
                    break;
                };
                self.expect(
                    &TokenKind::LParen,
                    "Named port connections use `.port(signal)` syntax.",
                )?;
                let expr = if self.check(&TokenKind::RParen) {
                    None
                } else {
                    self.parse_expr()
                };
                let close = self
                    .expect(&TokenKind::RParen, "Close `.port(signal)` with `)`.")
                    .map(|t| t.span)
                    .unwrap_or(pspan);
                connections.push(PortConn::Named {
                    port,
                    expr,
                    span: Self::merge_span(dstart, close),
                });
            } else if let Some(expr) = self.parse_expr() {
                let espan = expr.span;
                connections.push(PortConn::Positional { expr, span: espan });
            } else {
                break;
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let close = self
            .expect(&TokenKind::RParen, "Close submodule port list with `)`.")
            .map(|t| t.span)
            .unwrap_or(start_span);
        let semi = self
            .expect(&TokenKind::Semi, "End submodule instantiation with `;`.")
            .map(|t| t.span)
            .unwrap_or(close);

        Some(ModuleInst {
            module_name,
            inst_name,
            param_overrides,
            connections,
            span: Self::merge_span(start_span, semi),
        })
    }

    fn parse_stmt(&mut self) -> Option<Stmt> {
        match self.peek_kind() {
            TokenKind::Begin => self.parse_begin_end(),
            TokenKind::If => self.parse_if_stmt(),
            TokenKind::Case | TokenKind::Casex | TokenKind::Casez => self.parse_case_stmt(),
            TokenKind::For => self.parse_for_stmt(),
            TokenKind::Semi => {
                let tok = self.advance();
                Some(Stmt::Empty(tok.span))
            }
            TokenKind::Ident(_) | TokenKind::LBrace => self.parse_procedural_assign(),
            _ => {
                let tok = self.current().clone();
                self.error(
                    "HDL-E107",
                    format!("Expected procedural statement, found {}", tok.kind.describe()),
                    tok.span,
                    "Valid statements inside `always` blocks are assignments (`=` / `<=`), `if`/`else`, `case`, `for`, or `begin ... end`.",
                );
                self.advance();
                None
            }
        }
    }

    fn parse_begin_end(&mut self) -> Option<Stmt> {
        let start = self.advance().span; // consume `begin`
        let label = if self.eat(&TokenKind::Colon) {
            self.expect_ident("block label").map(|(s, _)| s)
        } else {
            None
        };
        let mut stmts = Vec::new();
        while !self.is_eof() && !self.check(&TokenKind::End) && !self.check(&TokenKind::Endmodule)
        {
            let before = self.pos;
            if let Some(s) = self.parse_stmt() {
                stmts.push(s);
            }
            if self.pos == before {
                self.advance();
            }
        }
        let end_span = self
            .expect(&TokenKind::End, "Every `begin` block must be closed with `end`.")
            .map(|t| t.span)
            .unwrap_or_else(|| self.current().span);
        Some(Stmt::Block {
            label,
            stmts,
            span: Self::merge_span(start, end_span),
        })
    }

    fn parse_if_stmt(&mut self) -> Option<Stmt> {
        let start = self.advance().span; // consume `if`
        self.expect(&TokenKind::LParen, "Wrap `if` conditions in parentheses: `if (cond)`.")?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "Close `if (cond)` with `)`.")?;
        let then_branch = self.parse_stmt()?;
        let mut end_span = stmt_span(&then_branch);
        let else_branch = if self.eat(&TokenKind::Else) {
            let eb = self.parse_stmt()?;
            end_span = stmt_span(&eb);
            Some(Box::new(eb))
        } else {
            None
        };
        Some(Stmt::If {
            cond,
            then_branch: Box::new(then_branch),
            else_branch,
            span: Self::merge_span(start, end_span),
        })
    }

    fn parse_case_stmt(&mut self) -> Option<Stmt> {
        let tok = self.advance();
        let kind = match tok.kind {
            TokenKind::Case => CaseKind::Case,
            TokenKind::Casex => CaseKind::Casex,
            TokenKind::Casez => CaseKind::Casez,
            _ => return None,
        };
        self.expect(&TokenKind::LParen, "Wrap `case` selector in parentheses: `case (sel)`.")?;
        let expr = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "Close `case (sel)` with `)`.")?;

        let mut items = Vec::new();
        let mut default = None;

        while !self.is_eof()
            && !self.check(&TokenKind::Endcase)
            && !self.check(&TokenKind::Endmodule)
        {
            if self.eat(&TokenKind::Default) {
                self.eat(&TokenKind::Colon); // colon after `default` is optional in Verilog
                if let Some(stmt) = self.parse_stmt() {
                    default = Some(Box::new(stmt));
                }
            } else {
                let item_start = self.current().span;
                let mut patterns = Vec::new();
                while let Some(pat) = self.parse_expr() {
                    patterns.push(pat);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                if self
                    .expect(
                        &TokenKind::Colon,
                        "Each `case` branch must separate pattern(s) from the statement with `:`.",
                    )
                    .is_none()
                {
                    break;
                }
                let Some(stmt) = self.parse_stmt() else {
                    break;
                };
                let item_span = Self::merge_span(item_start, stmt_span(&stmt));
                items.push(CaseItem {
                    patterns,
                    stmt,
                    span: item_span,
                });
            }
        }

        let end_span = self
            .expect(
                &TokenKind::Endcase,
                "Every `case` statement must end with `endcase`.",
            )
            .map(|t| t.span)
            .unwrap_or_else(|| self.current().span);

        Some(Stmt::Case {
            kind,
            expr,
            items,
            default,
            span: Self::merge_span(tok.span, end_span),
        })
    }

    fn parse_for_stmt(&mut self) -> Option<Stmt> {
        let start = self.advance().span; // consume `for`
        self.expect(&TokenKind::LParen, "Use `for (i = 0; i < N; i = i + 1)`.")?;
        let (init_var, _) = self.expect_ident("loop index variable")?;
        self.expect(&TokenKind::AssignEq, "Initialize loop variable with `=`.")?;
        let init_expr = self.parse_expr()?;
        self.expect(&TokenKind::Semi, "Separate `for` header clauses with `;`.")?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::Semi, "Separate `for` header clauses with `;`.")?;
        let (step_var, _) = self.expect_ident("loop step variable")?;
        self.expect(&TokenKind::AssignEq, "Step loop variable with `i = i + 1`.")?;
        let step_expr = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "Close `for (...)` with `)`.")?;
        let body = self.parse_stmt()?;
        let span = Self::merge_span(start, stmt_span(&body));
        Some(Stmt::For {
            init_var,
            init_expr,
            cond,
            step_var,
            step_expr,
            body: Box::new(body),
            span,
        })
    }

    fn parse_procedural_assign(&mut self) -> Option<Stmt> {
        let lhs = self.parse_lvalue()?;
        let start = lhs.span();
        let non_blocking = if self.eat(&TokenKind::AssignEq) {
            false
        } else if self.eat(&TokenKind::NonBlock) {
            true
        } else {
            let cur = self.current().clone();
            self.error(
                "HDL-E108",
                format!(
                    "Expected `=` or `<=` in assignment, found {}",
                    cur.kind.describe()
                ),
                cur.span,
                "Use `=` for combinational assignments (`always_comb`) and `<=` for sequential flip-flop updates (`always_ff`).",
            );
            self.sync_to_semi_or_item();
            return None;
        };
        let rhs = self.parse_expr()?;
        let end = self
            .expect(
                &TokenKind::Semi,
                "End procedural assignment with a semicolon `;`.",
            )
            .map(|t| t.span)
            .unwrap_or(rhs.span);
        Some(Stmt::Assign {
            lhs,
            rhs,
            non_blocking,
            span: Self::merge_span(start, end),
        })
    }

    fn parse_lvalue(&mut self) -> Option<LValue> {
        if self.check(&TokenKind::LBrace) {
            let open = self.advance().span;
            let mut parts = Vec::new();
            while !self.is_eof() && !self.check(&TokenKind::RBrace) {
                if let Some(lv) = self.parse_lvalue() {
                    parts.push(lv);
                } else {
                    break;
                }
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            let close = self
                .expect(&TokenKind::RBrace, "Close concatenation target with `}`.")
                .map(|t| t.span)
                .unwrap_or(open);
            return Some(LValue::Concat(parts, Self::merge_span(open, close)));
        }

        let (name, nspan) = self.expect_ident("assignment target")?;
        if self.eat(&TokenKind::LBracket) {
            let first = self.parse_expr()?;
            if self.eat(&TokenKind::Colon) {
                let lsb = self.parse_expr()?;
                let close = self
                    .expect(&TokenKind::RBracket, "Close part-select `[msb:lsb]` with `]`.")
                    .map(|t| t.span)
                    .unwrap_or(lsb.span);
                Some(LValue::PartSelect {
                    name,
                    msb: Box::new(first),
                    lsb: Box::new(lsb),
                    span: Self::merge_span(nspan, close),
                })
            } else {
                let close = self
                    .expect(&TokenKind::RBracket, "Close bit-select `[idx]` with `]`.")
                    .map(|t| t.span)
                    .unwrap_or(first.span);
                Some(LValue::BitSelect {
                    name,
                    index: Box::new(first),
                    span: Self::merge_span(nspan, close),
                })
            }
        } else {
            Some(LValue::Ident(name, nspan))
        }
    }

    // -------------------------------------------------------------------------
    // Expressions (exact Verilog operator precedence)
    // -------------------------------------------------------------------------

    fn parse_expr(&mut self) -> Option<Expr> {
        self.parse_ternary()
    }

    fn parse_ternary(&mut self) -> Option<Expr> {
        let cond = self.parse_log_or()?;
        if self.eat(&TokenKind::Question) {
            let then_expr = self.parse_expr()?;
            self.expect(
                &TokenKind::Colon,
                "Ternary operator requires `cond ? then_val : else_val`.",
            )?;
            let else_expr = self.parse_ternary()?;
            let span = Self::merge_span(cond.span, else_expr.span);
            Some(Expr::new(
                ExprKind::Ternary {
                    cond: Box::new(cond),
                    then_expr: Box::new(then_expr),
                    else_expr: Box::new(else_expr),
                },
                span,
            ))
        } else {
            Some(cond)
        }
    }

    fn parse_log_or(&mut self) -> Option<Expr> {
        let mut lhs = self.parse_log_and()?;
        while self.eat(&TokenKind::PipePipe) {
            let rhs = self.parse_log_and()?;
            let span = Self::merge_span(lhs.span, rhs.span);
            lhs = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::LogOr,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            );
        }
        Some(lhs)
    }

    fn parse_log_and(&mut self) -> Option<Expr> {
        let mut lhs = self.parse_bit_or()?;
        while self.eat(&TokenKind::AmpAmp) {
            let rhs = self.parse_bit_or()?;
            let span = Self::merge_span(lhs.span, rhs.span);
            lhs = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::LogAnd,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            );
        }
        Some(lhs)
    }

    fn parse_bit_or(&mut self) -> Option<Expr> {
        let mut lhs = self.parse_bit_xor()?;
        while self.eat(&TokenKind::Pipe) {
            let rhs = self.parse_bit_xor()?;
            let span = Self::merge_span(lhs.span, rhs.span);
            lhs = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::BitOr,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            );
        }
        Some(lhs)
    }

    fn parse_bit_xor(&mut self) -> Option<Expr> {
        let mut lhs = self.parse_bit_and()?;
        loop {
            let op = if self.eat(&TokenKind::Caret) {
                BinaryOp::BitXor
            } else if self.eat(&TokenKind::TildeCaret) {
                BinaryOp::BitXnor
            } else {
                break;
            };
            let rhs = self.parse_bit_and()?;
            let span = Self::merge_span(lhs.span, rhs.span);
            lhs = Expr::new(
                ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            );
        }
        Some(lhs)
    }

    fn parse_bit_and(&mut self) -> Option<Expr> {
        let mut lhs = self.parse_equality()?;
        while self.eat(&TokenKind::Amp) {
            let rhs = self.parse_equality()?;
            let span = Self::merge_span(lhs.span, rhs.span);
            lhs = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::BitAnd,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            );
        }
        Some(lhs)
    }

    fn parse_equality(&mut self) -> Option<Expr> {
        let mut lhs = self.parse_relational()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::EqEq => BinaryOp::Eq,
                TokenKind::Neq => BinaryOp::Neq,
                TokenKind::CaseEq => BinaryOp::CaseEq,
                TokenKind::CaseNeq => BinaryOp::CaseNeq,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_relational()?;
            let span = Self::merge_span(lhs.span, rhs.span);
            lhs = Expr::new(
                ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            );
        }
        Some(lhs)
    }

    fn parse_relational(&mut self) -> Option<Expr> {
        let mut lhs = self.parse_shift()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Lt => BinaryOp::Lt,
                TokenKind::NonBlock => BinaryOp::Le, // `<=` inside expression context means less-or-equal!
                TokenKind::Gt => BinaryOp::Gt,
                TokenKind::Ge => BinaryOp::Ge,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_shift()?;
            let span = Self::merge_span(lhs.span, rhs.span);
            lhs = Expr::new(
                ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            );
        }
        Some(lhs)
    }

    fn parse_shift(&mut self) -> Option<Expr> {
        let mut lhs = self.parse_additive()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Shl => BinaryOp::Shl,
                TokenKind::Shr => BinaryOp::Shr,
                TokenKind::Ashl => BinaryOp::Ashl,
                TokenKind::Ashr => BinaryOp::Ashr,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_additive()?;
            let span = Self::merge_span(lhs.span, rhs.span);
            lhs = Expr::new(
                ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            );
        }
        Some(lhs)
    }

    fn parse_additive(&mut self) -> Option<Expr> {
        let mut lhs = self.parse_multiplicative()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_multiplicative()?;
            let span = Self::merge_span(lhs.span, rhs.span);
            lhs = Expr::new(
                ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            );
        }
        Some(lhs)
    }

    fn parse_multiplicative(&mut self) -> Option<Expr> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::Slash => BinaryOp::Div,
                TokenKind::Percent => BinaryOp::Mod,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_unary()?;
            let span = Self::merge_span(lhs.span, rhs.span);
            lhs = Expr::new(
                ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            );
        }
        Some(lhs)
    }

    fn parse_unary(&mut self) -> Option<Expr> {
        let op = match self.peek_kind() {
            TokenKind::Plus => Some(UnaryOp::Plus),
            TokenKind::Minus => Some(UnaryOp::Neg),
            TokenKind::Tilde => Some(UnaryOp::BitNot),
            TokenKind::Bang => Some(UnaryOp::LogNot),
            TokenKind::Amp => Some(UnaryOp::RedAnd),
            TokenKind::TildeAmp => Some(UnaryOp::RedNand),
            TokenKind::Pipe => Some(UnaryOp::RedOr),
            TokenKind::TildePipe => Some(UnaryOp::RedNor),
            TokenKind::Caret => Some(UnaryOp::RedXor),
            TokenKind::TildeCaret => Some(UnaryOp::RedXnor),
            _ => None,
        };
        if let Some(op) = op {
            let start = self.advance().span;
            let operand = self.parse_unary()?;
            let span = Self::merge_span(start, operand.span);
            Some(Expr::new(
                ExprKind::Unary {
                    op,
                    operand: Box::new(operand),
                },
                span,
            ))
        } else {
            self.parse_postfix()
        }
    }

    fn parse_postfix(&mut self) -> Option<Expr> {
        let mut expr = self.parse_primary()?;
        while self.eat(&TokenKind::LBracket) {
            let first = self.parse_expr()?;
            if self.eat(&TokenKind::Colon) {
                let lsb = self.parse_expr()?;
                let close = self
                    .expect(&TokenKind::RBracket, "Close part-select `[msb:lsb]` with `]`.")
                    .map(|t| t.span)
                    .unwrap_or(lsb.span);
                let span = Self::merge_span(expr.span, close);
                expr = Expr::new(
                    ExprKind::PartSelect {
                        target: Box::new(expr),
                        msb: Box::new(first),
                        lsb: Box::new(lsb),
                    },
                    span,
                );
            } else if self.eat(&TokenKind::PlusColon) {
                let width = self.parse_expr()?;
                let close = self
                    .expect(&TokenKind::RBracket, "Close indexed part-select `[base +: width]` with `]`.")
                    .map(|t| t.span)
                    .unwrap_or(width.span);
                let span = Self::merge_span(expr.span, close);
                expr = Expr::new(
                    ExprKind::IndexedPartSelect {
                        target: Box::new(expr),
                        base: Box::new(first),
                        width: Box::new(width),
                        ascending: true,
                    },
                    span,
                );
            } else if self.eat(&TokenKind::MinusColon) {
                let width = self.parse_expr()?;
                let close = self
                    .expect(&TokenKind::RBracket, "Close indexed part-select `[base -: width]` with `]`.")
                    .map(|t| t.span)
                    .unwrap_or(width.span);
                let span = Self::merge_span(expr.span, close);
                expr = Expr::new(
                    ExprKind::IndexedPartSelect {
                        target: Box::new(expr),
                        base: Box::new(first),
                        width: Box::new(width),
                        ascending: false,
                    },
                    span,
                );
            } else {
                let close = self
                    .expect(&TokenKind::RBracket, "Close bit-select `[idx]` with `]`.")
                    .map(|t| t.span)
                    .unwrap_or(first.span);
                let span = Self::merge_span(expr.span, close);
                expr = Expr::new(
                    ExprKind::BitSelect {
                        target: Box::new(expr),
                        index: Box::new(first),
                    },
                    span,
                );
            }
        }
        Some(expr)
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        let tok = self.current().clone();
        match tok.kind {
            TokenKind::Ident(name) => {
                self.advance();
                Some(Expr::new(ExprKind::Ident(name), tok.span))
            }
            TokenKind::Number(lit) => {
                self.advance();
                Some(Expr::new(ExprKind::Number(lit), tok.span))
            }
            TokenKind::SystemIdent(name) => {
                self.advance();
                let mut args = Vec::new();
                let mut end_span = tok.span;
                if self.eat(&TokenKind::LParen) {
                    while !self.is_eof() && !self.check(&TokenKind::RParen) {
                        if let Some(a) = self.parse_expr() {
                            args.push(a);
                        } else {
                            break;
                        }
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    if let Some(rp) = self.expect(&TokenKind::RParen, "Close system call with `)`.")
                    {
                        end_span = rp.span;
                    }
                }
                Some(Expr::new(
                    ExprKind::SystemCall { name, args },
                    Self::merge_span(tok.span, end_span),
                ))
            }
            TokenKind::LParen => {
                let open = self.advance().span;
                let inner = self.parse_expr()?;
                let close = self
                    .expect(&TokenKind::RParen, "Add matching `)` to close parenthesized expression.")
                    .map(|t| t.span)
                    .unwrap_or(inner.span);
                Some(Expr::new(inner.kind, Self::merge_span(open, close)))
            }
            TokenKind::LBrace => {
                let open = self.advance().span;
                if self.check(&TokenKind::RBrace) {
                    let close = self.advance().span;
                    self.error(
                        "HDL-E109",
                        "Empty concatenation `{}` is not valid Verilog",
                        Self::merge_span(open, close),
                        "Provide at least one signal or literal inside `{a, b}`.",
                    );
                    return None;
                }
                let first = self.parse_expr()?;
                // Replication `{N{a, b}}`!
                if self.eat(&TokenKind::LBrace) {
                    let mut rep_exprs = Vec::new();
                    while !self.is_eof() && !self.check(&TokenKind::RBrace) {
                        if let Some(e) = self.parse_expr() {
                            rep_exprs.push(e);
                        } else {
                            break;
                        }
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RBrace, "Close inner `{...}` in replication `{N{expr}}`.");
                    let close = self
                        .expect(&TokenKind::RBrace, "Close outer `}` in replication `{N{expr}}`.")
                        .map(|t| t.span)
                        .unwrap_or(open);
                    Some(Expr::new(
                        ExprKind::Repeat {
                            count: Box::new(first),
                            exprs: rep_exprs,
                        },
                        Self::merge_span(open, close),
                    ))
                } else {
                    let mut elems = vec![first];
                    while self.eat(&TokenKind::Comma) {
                        if let Some(e) = self.parse_expr() {
                            elems.push(e);
                        } else {
                            break;
                        }
                    }
                    let close = self
                        .expect(&TokenKind::RBrace, "Close concatenation `{a, b}` with `}`.")
                        .map(|t| t.span)
                        .unwrap_or(open);
                    Some(Expr::new(
                        ExprKind::Concat(elems),
                        Self::merge_span(open, close),
                    ))
                }
            }
            _ => {
                self.error(
                    "HDL-E110",
                    format!("Expected expression, found {}", tok.kind.describe()),
                    tok.span,
                    "Expressions start with a signal name, numeric literal (e.g. `4'b1010`), unary operator, `(`, or `{`.",
                );
                None
            }
        }
    }
}

fn stmt_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::Block { span, .. }
        | Stmt::Assign { span, .. }
        | Stmt::If { span, .. }
        | Stmt::Case { span, .. }
        | Stmt::For { span, .. }
        | Stmt::Empty(span) => *span,
    }
}
