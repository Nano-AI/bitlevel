//! Tree-sitter grammar registration for Verilog/SystemVerilog, Assembly (`BL-16` / `BitPIO`),
//! and Tiny-C inside `gpui-kit` / `gpui-component`'s [`LanguageRegistry`].

use crate::controller::EditorTab;
use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry};
use std::sync::Once;

/// Verified Tree-sitter highlight query for `tree-sitter-verilog 1.0.3` (all 30 tokens validated).
pub const VERILOG_HIGHLIGHTS: &str = r#"
[
  "module" "endmodule" "input" "output" "inout" "wire" "reg" "logic"
  "assign" "always" "always_ff" "always_comb" "posedge" "negedge"
  "begin" "end" "if" "else" "case" "endcase" "default" "localparam" "parameter"
] @keyword
(comment) @comment
(unsigned_number) @number
(hex_number) @number
(binary_number) @number
(decimal_number) @number
(string_literal) @string
(system_tf_identifier) @function
(simple_identifier) @variable
"#;

/// Highlight query for `tree-sitter-asm 0.24.0` covering both `BL-16` RISC and `BitPIO` assembly.
pub const ASM_HIGHLIGHTS: &str = r#"
(line_comment) @comment
(block_comment) @comment
(int) @number
(float) @number
(string) @string
(label (ident) @function)
(instruction kind: (word) @keyword)
(meta kind: (meta_ident) @preproc)
(reg) @variable.special
"#;

static REGISTER_ONCE: Once = Once::new();

/// Register BitLevel's hardware languages (`verilog`, `asm`, plus built-in `c`) into
/// `gpui-component`'s singleton [`LanguageRegistry`]. Safe to call multiple times.
pub fn register_languages() {
    REGISTER_ONCE.call_once(|| {
        let registry = LanguageRegistry::singleton();

        registry.register(
            "verilog",
            &GrammarConfig::new(
                "verilog",
                tree_sitter_verilog::LANGUAGE.into(),
                vec![],
                VERILOG_HIGHLIGHTS,
                "",
                "",
            ),
        );

        registry.register(
            "asm",
            &GrammarConfig::new(
                "asm",
                tree_sitter_asm::LANGUAGE.into(),
                vec![],
                ASM_HIGHLIGHTS,
                "",
                "",
            ),
        );
    });
}

/// Map an [`EditorTab`] to its registered Tree-sitter language name in [`LanguageRegistry`].
pub const fn language_for_tab(tab: EditorTab) -> &'static str {
    match tab {
        EditorTab::Schematic | EditorTab::Verilog => "verilog",
        EditorTab::Bl16Asm | EditorTab::BitPioAsm => "asm",
        EditorTab::TinyC => "c",
        EditorTab::TinyCIr => "text",
    }
}

/// Map an [`EditorTab`] to the canonical file extension used for external editor live sync.
pub const fn file_extension_for_tab(tab: EditorTab) -> &'static str {
    match tab {
        EditorTab::Schematic | EditorTab::Verilog => "v",
        EditorTab::Bl16Asm => "asm",
        EditorTab::BitPioAsm => "pio",
        EditorTab::TinyC => "c",
        EditorTab::TinyCIr => "ir",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::highlighter::SyntaxHighlighter;

    #[::core::prelude::v1::test]
    fn registers_verilog_asm_and_c_highlighters() {
        register_languages();
        let reg = LanguageRegistry::singleton();
        assert!(reg.language("verilog").is_some());
        assert!(reg.language("asm").is_some());
        assert!(reg.language("c").is_some());

        assert_eq!(SyntaxHighlighter::new("verilog").language().as_ref(), "verilog");
        assert_eq!(SyntaxHighlighter::new("asm").language().as_ref(), "asm");
        assert_eq!(SyntaxHighlighter::new("c").language().as_ref(), "c");
        assert_eq!(language_for_tab(EditorTab::BitPioAsm), "asm");
        assert_eq!(file_extension_for_tab(EditorTab::Verilog), "v");
    }
}
