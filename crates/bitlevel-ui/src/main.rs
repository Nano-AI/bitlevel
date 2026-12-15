//! BitLevel — Native macOS / Cross-Platform Digital Logic, Verilog RTL, CPU & ASIC Studio.

pub mod app;
pub mod asic_floorplan;
pub mod code_editor;
pub mod controller;
pub mod external_editor;
pub mod inspector_panel;
pub mod lesson_panel;
pub mod schematic_canvas;
pub mod syntax;
pub mod tech_tree;
pub mod theme;
pub mod waveform_view;

use app::BitLevelApp;
use gpui_kit::*;

fn main() -> anyhow::Result<()> {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            syntax::register_languages();

            let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("BitLevel — Digital Logic, Verilog & ASIC Studio".into()),
                    ..Default::default()
                }),
                focus: true,
                ..Default::default()
            };

            if let Err(err) = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| BitLevelApp::new(window, cx))
            }) {
                eprintln!("BitLevel failed to open main window: {err:?}");
            }

            cx.on_window_closed(|cx, _window_id| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });

    Ok(())
}
