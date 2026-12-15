//! Real Vim modal keybinding state machine (`Normal`, `Insert`, `Visual`, `Command`)
//! designed to wrap `gpui_kit::component::input::EditorState` via `.capture_key_down(...)`.
//!
//! Phase 5A foundation API — full motion/edit/visual/command suite implemented in Phase 5B
//! (Code Editor & Vim Mode worktree).

/// Active Vim modal state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VimMode {
    #[default]
    Normal,
    Insert,
    Visual {
        anchor: usize,
    },
    Command,
}

impl VimMode {
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Visual { .. } => "VISUAL",
            Self::Command => "COMMAND",
        }
    }
}

/// High-level action requested by Vim command-line execution (e.g. `:w`, `:q`, `:wq`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VimCommandAction {
    None,
    WriteAndCompile,
    QuitEditor,
    WriteAndQuit,
}

/// Persistent Vim editor state owned by [`crate::app::BitLevelApp`].
#[derive(Debug, Clone, Default)]
pub struct VimState {
    pub mode: VimMode,
    pub pending_key: Option<char>,
    pub yank_buffer: String,
    pub yank_is_linewise: bool,
    pub command_buf: String,
    pub status_message: Option<String>,
    pub undo_history: Vec<(String, usize)>,
    pub redo_history: Vec<(String, usize)>,
}

impl VimState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reset transient Vim state cleanly when switching buffers or toggling Vim mode.
    pub fn reset_to_normal(&mut self) {
        self.mode = VimMode::Normal;
        self.pending_key = None;
        self.command_buf.clear();
        self.status_message = None;
    }

    /// Push a buffer snapshot before a mutating Vim edit (`dd`, `x`, `p`, `o`, etc.).
    pub fn push_undo_snapshot(&mut self, text: String, cursor: usize) {
        self.undo_history.push((text, cursor));
        if self.undo_history.len() > 100 {
            self.undo_history.remove(0);
        }
        self.redo_history.clear();
    }

    /// Execute a Vim `:` ex-command string and return the requested host action.
    pub fn execute_ex_command(&mut self, raw: &str) -> VimCommandAction {
        let cmd = raw.trim();
        self.mode = VimMode::Normal;
        self.command_buf.clear();
        match cmd {
            "w" | "write" => {
                self.status_message = Some("Compiled & simulated".into());
                VimCommandAction::WriteAndCompile
            }
            "q" | "quit" => {
                self.status_message = None;
                VimCommandAction::QuitEditor
            }
            "wq" | "x" => {
                self.status_message = Some("Compiled & closed".into());
                VimCommandAction::WriteAndQuit
            }
            "" => VimCommandAction::None,
            other => {
                self.status_message = Some(format!("Unknown command :{other}"));
                VimCommandAction::None
            }
        }
    }
}
