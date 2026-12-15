//! Embedded GPUI Code Editor (`Verilog RTL`, `BL-16 ASM`, `BitPIO ASM`, `Tiny-C`, and live
//! Schematic -> Verilog mirror / Tiny-C -> IR -> ASM split view) with external Zed / VS Code sync.
//!
//! Phase 3B UI module contract: keep `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::BitLevelApp;
use crate::theme;
use gpui_kit::component::input::Editor;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Render the embedded syntax-highlighted code editor workspace for the active [`EditorTab`].
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let tab = app.controller.active_tab;
    let editor_entity = app.editor_for_tab(tab);
    let ext_name = app.external_editor.detected_editor().display_name();

    div()
        .v_flex()
        .size_full()
        .bg(rgb(theme::BG_SURFACE))
        .child(
            theme::section_header(format!("CODE STUDIO — {}", tab.label())).child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(
                        theme::action_btn("code-compile-btn", "Compile", None).on_click(
                            cx.listener(|app, _, _window, cx| {
                                app.pull_active_editor_into_controller(cx);
                                app.controller.compile_code();
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::action_btn(
                            "code-open-ext-btn",
                            format!("Open in {ext_name}"),
                            Some(theme::ACCENT_PRIMARY),
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.open_active_in_external_editor(cx);
                        })),
                    ),
            ),
        )
        .child(div().flex_1().size_full().child(Editor::new(&editor_entity).h_full()))
        .into_any_element()
}
