//! BitLevel — Native macOS / Cross-Platform Digital Logic, Verilog RTL, CPU & ASIC Studio.

pub mod app;
pub mod asic_floorplan;
pub mod board_device;
pub mod board_layer;
pub mod board_overlays;
pub mod campaign_map;
pub mod coachmarks;
pub mod code_editor;
pub mod contraptions;
pub mod controller;
pub mod doom_runner;
pub mod sound_out;
pub mod external_editor;
pub mod fonts;
pub mod gate_shapes;
pub mod guide_steps;
pub mod hardware_displays;
pub mod inspector_panel;
pub mod keys;
pub mod lesson_panel;
pub mod materials;
pub mod mission_bar;
pub mod parts_bay;
pub mod payoff;
pub mod project_file;
pub mod schematic_canvas;
pub mod syntax;
pub mod system_board;
pub mod tech_tree;
pub mod theme;
pub mod truth_table_strip;
pub mod verilog_layout;
pub mod vim_editor;
pub mod waveform_view;

use app::{BitLevelApp, LaunchConfig};
use gpui_kit::*;

fn main() -> anyhow::Result<()> {
    let launch_cfg = LaunchConfig::from_args(std::env::args().skip(1));

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::register_fonts(cx);
            gpui_kit::component::theme::Theme::change(
                gpui_kit::component::theme::ThemeMode::Dark,
                None,
                cx,
            );
            syntax::register_languages();
            app::register_keybindings(cx);

            let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1080.0), px(700.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("BitLevel".into()),
                    ..Default::default()
                }),
                focus: true,
                ..Default::default()
            };

            let cfg = launch_cfg.clone();
            if let Err(err) = gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| BitLevelApp::new_with_config(cfg, window, cx))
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

#[cfg(test)]
mod cli_tests {
    use super::*;
    use crate::app::LaunchView;
    use bitlevel_core::LevelId;

    #[::core::prelude::v1::test]
    fn parses_level_and_view_cli_arguments() {
        let cfg = LaunchConfig::from_args(["--level", "3.02", "--view", "workbench"]);
        assert_eq!(cfg.level_id, Some(LevelId::new("3.02")));
        assert_eq!(cfg.initial_view, Some(LaunchView::Workbench));

        let asic_cfg = LaunchConfig::from_args(["--view=asic", "--level=6.07"]);
        assert_eq!(asic_cfg.level_id, Some(LevelId::new("6.07")));
        assert_eq!(asic_cfg.initial_view, Some(LaunchView::Asic));

        let default_cfg = LaunchConfig::from_args(std::iter::empty::<&str>());
        assert_eq!(default_cfg.level_id, None);
        assert_eq!(default_cfg.initial_view, None);
    }
}
