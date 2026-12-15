//! BitLevel native GPUI desktop application shell.

use bitlevel_core::{Netlist, SchematicGraph};
use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::label::Label;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

const VERILOG_HIGHLIGHTS: &str = r#"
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

struct BitLevelApp {
    active_level_title: SharedString,
    editor: Entity<EditorState>,
    schematic: SchematicGraph,
}

impl BitLevelApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let levels = bitlevel_curriculum::default_campaign_levels();
        let active_level_title: SharedString = levels
            .first()
            .map(|l| format!("{} — {}", l.id, l.title))
            .unwrap_or_else(|| "BitLevel Sandbox".into())
            .into();

        let schematic = SchematicGraph::new("first_spark");
        let initial_verilog = bitlevel_hdl::emit_verilog_from_schematic(&schematic);
        let _sim = bitlevel_sim::Simulator::new(Netlist::new("first_spark"));
        let _asm = bitlevel_asm::assemble_bl16("");

        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("verilog")
                .default_value(initial_verilog)
        });

        Self {
            active_level_title,
            editor,
            schematic,
        }
    }
}

impl Render for BitLevelApp {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let node_count = self.schematic.nodes.len();

        div()
            .v_flex()
            .size_full()
            .bg(rgb(0x0f1218))
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(0x232936))
                    .child(Label::new(self.active_level_title.clone()))
                    .child(Label::new(format!("Nodes: {node_count}"))),
            )
            .child(
                h_resizable("workspace-split")
                    .child(
                        resizable_panel().child(
                            div()
                                .size_full()
                                .bg(rgb(0x11151d))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Label::new("Schematic Canvas Ready")),
                        ),
                    )
                    .child(resizable_panel().child(Editor::new(&self.editor).h_full())),
            )
    }
}

fn register_hdl_languages() {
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
            "",
            "",
            "",
        ),
    );
}

fn main() -> anyhow::Result<()> {
    // Verify notify watcher linkage for external editor hot-reload (Zed / VS Code / $EDITOR)
    let _watcher_ctor: fn() -> notify::Result<notify::RecommendedWatcher> =
        || notify::recommended_watcher(|_event: notify::Result<notify::Event>| {});

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            register_hdl_languages();

            if let Err(err) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| BitLevelApp::new(window, cx))
            }) {
                eprintln!("BitLevel failed to open main window: {err:?}");
            }
            cx.activate(true);
        });

    Ok(())
}
