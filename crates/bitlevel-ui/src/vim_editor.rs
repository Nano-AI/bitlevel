//! Real Vim modal keybinding state machine (`Normal`, `Insert`, `Visual`, `Command`)
//! designed to wrap `gpui_kit::component::input::EditorState` via `.capture_key_down(...)`.
//!
//! Pure buffer/cursor manipulation functions operate directly on UTF-8 `&str` + byte offsets
//! so every motion, edit, visual selection, undo/redo, and ex-command is exhaustively unit-tested
//! without needing a live window.

use gpui_kit::component::input::{EditorState, RopeExt as _};
use gpui_kit::{App, Entity, KeyDownEvent, Keystroke, Window};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Editor preferences persisted next to the progress store (`<data dir>/BitLevel/editor.json`).
#[derive(Debug, Default, Serialize, Deserialize)]
struct EditorSettings {
    #[serde(default)]
    vim: bool,
}

fn settings_path() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("BitLevel").join("editor.json"))
}

fn load_vim_from(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<EditorSettings>(&raw).ok())
        .is_some_and(|s| s.vim)
}

fn save_vim_to(path: &Path, vim: bool) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(&EditorSettings { vim })?;
    std::fs::write(path, json)
}

/// Whether the player turned Vim keys on in a previous session (off when unset or unreadable).
pub fn load_vim_enabled() -> bool {
    settings_path().is_some_and(|p| load_vim_from(&p))
}

/// Remember the Vim toggle across launches. A failed write only loses the preference.
pub fn save_vim_enabled(vim: bool) {
    if let Some(path) = settings_path()
        && let Err(err) = save_vim_to(&path, vim)
    {
        eprintln!(
            "BitLevel: could not save editor settings to {}: {err}",
            path.display()
        );
    }
}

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

/// Normalized key input for the pure Vim state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VimKey {
    Char(char),
    Ctrl(char),
    Escape,
    Enter,
    Backspace,
    Left,
    Right,
    Up,
    Down,
}

impl VimKey {
    /// Convert a GPUI [`Keystroke`] into a [`VimKey`], returning `None` for OS/app shortcuts
    /// (`Cmd+...`, `Alt+...`) so global keybindings (`Cmd+Enter`, `Cmd+K`, `Cmd+C`, `Cmd+Q`) pass through.
    pub fn from_keystroke(ks: &Keystroke) -> Option<Self> {
        if ks.modifiers.platform || ks.modifiers.alt {
            return None;
        }

        match ks.key.as_str() {
            "escape" => return Some(Self::Escape),
            "enter" | "return" => return Some(Self::Enter),
            "backspace" => return Some(Self::Backspace),
            "left" => return Some(Self::Left),
            "right" => return Some(Self::Right),
            "up" => return Some(Self::Up),
            "down" => return Some(Self::Down),
            _ => {}
        }

        if ks.modifiers.control {
            let mut chars = ks.key.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                return Some(Self::Ctrl(ch.to_ascii_lowercase()));
            }
            return None;
        }

        if let Some(ref kc) = ks.key_char {
            let mut chars = kc.chars();
            if let (Some(ch), None) = (chars.next(), chars.next())
                && !ch.is_control()
            {
                return Some(Self::Char(ch));
            }
        }

        let mut key_chars = ks.key.chars();
        if let (Some(ch), None) = (key_chars.next(), key_chars.next()) {
            let mapped = if ks.modifiers.shift {
                shift_fallback_char(ch)
            } else {
                ch
            };
            return Some(Self::Char(mapped));
        }

        None
    }
}

fn shift_fallback_char(ch: char) -> char {
    match ch {
        'a'..='z' => ch.to_ascii_uppercase(),
        ';' => ':',
        '4' => '$',
        '6' => '^',
        _ => ch,
    }
}

/// Output of processing a single [`VimKey`] against `(text, cursor)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VimEditResult {
    /// `true` if the Vim engine consumed the key (caller must stop propagation & prevent default).
    pub handled: bool,
    /// Replacement buffer text if the edit mutated the document.
    pub new_text: Option<String>,
    /// Target cursor UTF-8 byte offset after the key.
    pub cursor: usize,
    /// Highlighted visual selection range in UTF-8 byte offsets (when in `Visual` mode).
    pub selection: Option<Range<usize>>,
    /// Requested host action from ex-command execution (`:w`, `:q`, `:wq`).
    pub command_action: VimCommandAction,
}

impl VimEditResult {
    fn pass_through(cursor: usize) -> Self {
        Self {
            handled: false,
            new_text: None,
            cursor,
            selection: None,
            command_action: VimCommandAction::None,
        }
    }

    fn cursor_only(cursor: usize, selection: Option<Range<usize>>) -> Self {
        Self {
            handled: true,
            new_text: None,
            cursor,
            selection,
            command_action: VimCommandAction::None,
        }
    }

    fn text_edit(new_text: String, cursor: usize) -> Self {
        Self {
            handled: true,
            new_text: Some(new_text),
            cursor,
            selection: None,
            command_action: VimCommandAction::None,
        }
    }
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
    /// Active moving end of a Visual selection (tracked separately because GPUI normalizes selections).
    pub visual_head: usize,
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
        self.visual_head = 0;
    }

    /// Push a buffer snapshot before a mutating Vim edit (`dd`, `x`, `p`, `o`, insert session, etc.).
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
        self.pending_key = None;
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

    /// Process a single [`VimKey`] against `(text, cursor)` and return the resulting edit/motion.
    pub fn handle_key(&mut self, key: VimKey, text: &str, cursor: usize) -> VimEditResult {
        let cursor = clamp_char_boundary(text, cursor);
        match self.mode {
            VimMode::Insert => self.handle_insert_key(key, text, cursor),
            VimMode::Command => self.handle_command_key(key, cursor),
            VimMode::Visual { anchor } => self.handle_visual_key(key, text, anchor, cursor),
            VimMode::Normal => self.handle_normal_key(key, text, cursor),
        }
    }

    fn handle_insert_key(&mut self, key: VimKey, text: &str, cursor: usize) -> VimEditResult {
        match key {
            VimKey::Escape | VimKey::Ctrl('[') => {
                self.mode = VimMode::Normal;
                self.pending_key = None;
                self.status_message = None;
                let ls = line_start(text, cursor);
                let new_cursor = if cursor > ls {
                    prev_char_offset(text, cursor)
                } else {
                    cursor
                };
                VimEditResult::cursor_only(clamp_normal_cursor(text, new_cursor), None)
            }
            _ => VimEditResult::pass_through(cursor),
        }
    }

    fn handle_command_key(&mut self, key: VimKey, cursor: usize) -> VimEditResult {
        match key {
            VimKey::Escape | VimKey::Ctrl('[') => {
                self.mode = VimMode::Normal;
                self.command_buf.clear();
                self.status_message = None;
                VimEditResult::cursor_only(cursor, None)
            }
            VimKey::Enter => {
                let raw = self.command_buf.clone();
                let action = self.execute_ex_command(&raw);
                VimEditResult {
                    handled: true,
                    new_text: None,
                    cursor,
                    selection: None,
                    command_action: action,
                }
            }
            VimKey::Backspace => {
                if self.command_buf.is_empty() {
                    self.mode = VimMode::Normal;
                } else {
                    self.command_buf.pop();
                }
                VimEditResult::cursor_only(cursor, None)
            }
            VimKey::Char(ch) => {
                self.command_buf.push(ch);
                VimEditResult::cursor_only(cursor, None)
            }
            _ => VimEditResult::cursor_only(cursor, None),
        }
    }

    fn handle_visual_key(
        &mut self,
        key: VimKey,
        text: &str,
        anchor: usize,
        _cursor: usize,
    ) -> VimEditResult {
        let anchor = clamp_char_boundary(text, anchor);
        let head = clamp_char_boundary(text, self.visual_head);

        if let Some(pending) = self.pending_key.take() {
            if pending == 'g' && key == VimKey::Char('g') {
                self.visual_head = 0;
                return VimEditResult::cursor_only(
                    0,
                    Some(visual_selection_range(text, anchor, 0)),
                );
            }
            return VimEditResult::cursor_only(
                head,
                Some(visual_selection_range(text, anchor, head)),
            );
        }

        match key {
            VimKey::Escape | VimKey::Ctrl('[') | VimKey::Char('v') => {
                self.mode = VimMode::Normal;
                self.pending_key = None;
                VimEditResult::cursor_only(clamp_normal_cursor(text, head), None)
            }
            VimKey::Char('g') => {
                self.pending_key = Some('g');
                VimEditResult::cursor_only(head, Some(visual_selection_range(text, anchor, head)))
            }
            VimKey::Char('d') | VimKey::Char('x') => {
                let range = visual_selection_range(text, anchor, head);
                self.mode = VimMode::Normal;
                self.pending_key = None;
                if range.is_empty() {
                    return VimEditResult::cursor_only(
                        clamp_normal_cursor(text, range.start),
                        None,
                    );
                }
                self.push_undo_snapshot(text.to_string(), head);
                self.yank_buffer = text[range.clone()].to_string();
                self.yank_is_linewise = false;
                let mut new_text = String::with_capacity(text.len() - range.len());
                new_text.push_str(&text[..range.start]);
                new_text.push_str(&text[range.end..]);
                let new_cursor = clamp_normal_cursor(&new_text, range.start);
                self.status_message = Some(format!(
                    "Deleted {} chars",
                    self.yank_buffer.chars().count()
                ));
                VimEditResult::text_edit(new_text, new_cursor)
            }
            VimKey::Char('y') => {
                let range = visual_selection_range(text, anchor, head);
                self.mode = VimMode::Normal;
                self.pending_key = None;
                self.yank_buffer = text[range.clone()].to_string();
                self.yank_is_linewise = false;
                let count = self.yank_buffer.chars().count();
                self.status_message = Some(format!(
                    "Yanked {count} char{}",
                    if count == 1 { "" } else { "s" }
                ));
                VimEditResult::cursor_only(clamp_normal_cursor(text, range.start), None)
            }
            other => {
                if let Some(next_head) = apply_motion(other, text, head) {
                    self.visual_head = next_head;
                    let sel = visual_selection_range(text, anchor, next_head);
                    VimEditResult::cursor_only(next_head, Some(sel))
                } else {
                    VimEditResult::cursor_only(
                        head,
                        Some(visual_selection_range(text, anchor, head)),
                    )
                }
            }
        }
    }

    fn handle_normal_key(&mut self, key: VimKey, text: &str, cursor: usize) -> VimEditResult {
        let cursor = clamp_normal_cursor(text, cursor);

        if let Some(pending) = self.pending_key.take() {
            return self.handle_pending_normal(pending, key, text, cursor);
        }

        // Clear stale one-shot status text on the next action.
        self.status_message = None;

        match key {
            VimKey::Escape | VimKey::Ctrl('[') => {
                self.pending_key = None;
                VimEditResult::cursor_only(cursor, None)
            }
            // Pending two-key prefixes
            VimKey::Char('g') => {
                self.pending_key = Some('g');
                VimEditResult::cursor_only(cursor, None)
            }
            VimKey::Char('d') => {
                self.pending_key = Some('d');
                VimEditResult::cursor_only(cursor, None)
            }
            VimKey::Char('y') => {
                self.pending_key = Some('y');
                VimEditResult::cursor_only(cursor, None)
            }
            // Mode transitions
            VimKey::Char('v') => {
                self.mode = VimMode::Visual { anchor: cursor };
                self.visual_head = cursor;
                let sel = visual_selection_range(text, cursor, cursor);
                VimEditResult::cursor_only(cursor, Some(sel))
            }
            VimKey::Char(':') => {
                self.mode = VimMode::Command;
                self.command_buf.clear();
                VimEditResult::cursor_only(cursor, None)
            }
            // Insert entries
            VimKey::Char('i') => {
                self.push_undo_snapshot(text.to_string(), cursor);
                self.mode = VimMode::Insert;
                VimEditResult::cursor_only(cursor, None)
            }
            VimKey::Char('a') => {
                self.push_undo_snapshot(text.to_string(), cursor);
                self.mode = VimMode::Insert;
                let le = line_end(text, cursor);
                let next = if cursor < le {
                    next_char_offset(text, cursor)
                } else {
                    cursor
                };
                VimEditResult::cursor_only(next, None)
            }
            VimKey::Char('I') => {
                self.push_undo_snapshot(text.to_string(), cursor);
                self.mode = VimMode::Insert;
                VimEditResult::cursor_only(first_non_blank_on_line(text, cursor), None)
            }
            VimKey::Char('A') => {
                self.push_undo_snapshot(text.to_string(), cursor);
                self.mode = VimMode::Insert;
                VimEditResult::cursor_only(line_end(text, cursor), None)
            }
            VimKey::Char('o') => {
                self.push_undo_snapshot(text.to_string(), cursor);
                self.mode = VimMode::Insert;
                let le = line_end(text, cursor);
                let mut new_text = String::with_capacity(text.len() + 1);
                new_text.push_str(&text[..le]);
                new_text.push('\n');
                new_text.push_str(&text[le..]);
                VimEditResult::text_edit(new_text, le + 1)
            }
            VimKey::Char('O') => {
                self.push_undo_snapshot(text.to_string(), cursor);
                self.mode = VimMode::Insert;
                let ls = line_start(text, cursor);
                let mut new_text = String::with_capacity(text.len() + 1);
                new_text.push_str(&text[..ls]);
                new_text.push('\n');
                new_text.push_str(&text[ls..]);
                VimEditResult::text_edit(new_text, ls)
            }
            // Single-key edits
            VimKey::Char('x') => {
                let le = line_end(text, cursor);
                if cursor < le {
                    self.push_undo_snapshot(text.to_string(), cursor);
                    let next = next_char_offset(text, cursor);
                    self.yank_buffer = text[cursor..next].to_string();
                    self.yank_is_linewise = false;
                    let mut new_text = String::with_capacity(text.len() - (next - cursor));
                    new_text.push_str(&text[..cursor]);
                    new_text.push_str(&text[next..]);
                    let new_cursor = clamp_normal_cursor(&new_text, cursor);
                    VimEditResult::text_edit(new_text, new_cursor)
                } else {
                    VimEditResult::cursor_only(cursor, None)
                }
            }
            VimKey::Char('D') => self.delete_to_line_end(text, cursor),
            VimKey::Char('p') => self.paste_after(text, cursor),
            VimKey::Char('P') => self.paste_before(text, cursor),
            // Undo / Redo
            VimKey::Char('u') => {
                if let Some((prev_text, prev_cursor)) = self.undo_history.pop() {
                    self.redo_history.push((text.to_string(), cursor));
                    let c = clamp_normal_cursor(&prev_text, prev_cursor);
                    self.status_message = Some("Undone".into());
                    VimEditResult::text_edit(prev_text, c)
                } else {
                    self.status_message = Some("Already at oldest change".into());
                    VimEditResult::cursor_only(cursor, None)
                }
            }
            VimKey::Ctrl('r') => {
                if let Some((next_text, next_cursor)) = self.redo_history.pop() {
                    self.undo_history.push((text.to_string(), cursor));
                    let c = clamp_normal_cursor(&next_text, next_cursor);
                    self.status_message = Some("Redone".into());
                    VimEditResult::text_edit(next_text, c)
                } else {
                    self.status_message = Some("Already at newest change".into());
                    VimEditResult::cursor_only(cursor, None)
                }
            }
            // Motions
            other => {
                let next = apply_motion(other, text, cursor).unwrap_or(cursor);
                VimEditResult::cursor_only(clamp_normal_cursor(text, next), None)
            }
        }
    }

    fn handle_pending_normal(
        &mut self,
        pending: char,
        key: VimKey,
        text: &str,
        cursor: usize,
    ) -> VimEditResult {
        match (pending, key) {
            ('g', VimKey::Char('g')) => VimEditResult::cursor_only(0, None),
            ('d', VimKey::Char('d')) => self.delete_current_line(text, cursor),
            ('d', VimKey::Char('$')) => self.delete_to_line_end(text, cursor),
            ('d', VimKey::Char('w')) => self.delete_word_forward(text, cursor),
            ('y', VimKey::Char('y')) => {
                let ls = line_start(text, cursor);
                let le = line_end(text, cursor);
                self.yank_buffer = text[ls..le].to_string();
                self.yank_is_linewise = true;
                self.status_message = Some("Yanked 1 line".into());
                VimEditResult::cursor_only(cursor, None)
            }
            _ => VimEditResult::cursor_only(cursor, None),
        }
    }

    fn delete_current_line(&mut self, text: &str, cursor: usize) -> VimEditResult {
        self.push_undo_snapshot(text.to_string(), cursor);
        let ls = line_start(text, cursor);
        let le = line_end(text, cursor);
        self.yank_buffer = text[ls..le].to_string();
        self.yank_is_linewise = true;

        let (del_start, del_end) = if le < text.len() {
            // Remove line plus trailing newline
            (ls, le + 1)
        } else if ls > 0 {
            // Last line: remove preceding newline plus this line
            (ls - 1, le)
        } else {
            // Only line in file
            (0, le)
        };

        let mut new_text = String::with_capacity(text.len().saturating_sub(del_end - del_start));
        new_text.push_str(&text[..del_start]);
        new_text.push_str(&text[del_end..]);

        let raw_cursor = if le < text.len() {
            ls.min(new_text.len())
        } else if new_text.is_empty() {
            0
        } else {
            line_start(&new_text, new_text.len().saturating_sub(1))
        };
        let new_cursor = clamp_normal_cursor(&new_text, raw_cursor);
        self.status_message = Some("Deleted 1 line".into());
        VimEditResult::text_edit(new_text, new_cursor)
    }

    fn delete_to_line_end(&mut self, text: &str, cursor: usize) -> VimEditResult {
        let le = line_end(text, cursor);
        if cursor >= le {
            return VimEditResult::cursor_only(cursor, None);
        }
        self.push_undo_snapshot(text.to_string(), cursor);
        self.yank_buffer = text[cursor..le].to_string();
        self.yank_is_linewise = false;
        let mut new_text = String::with_capacity(text.len() - (le - cursor));
        new_text.push_str(&text[..cursor]);
        new_text.push_str(&text[le..]);
        let new_cursor = clamp_normal_cursor(&new_text, cursor);
        VimEditResult::text_edit(new_text, new_cursor)
    }

    fn delete_word_forward(&mut self, text: &str, cursor: usize) -> VimEditResult {
        let le = line_end(text, cursor);
        if cursor >= le {
            return VimEditResult::cursor_only(cursor, None);
        }
        let target = move_word_forward(text, cursor).min(le);
        let end = if target <= cursor { le } else { target };
        self.push_undo_snapshot(text.to_string(), cursor);
        self.yank_buffer = text[cursor..end].to_string();
        self.yank_is_linewise = false;
        let mut new_text = String::with_capacity(text.len() - (end - cursor));
        new_text.push_str(&text[..cursor]);
        new_text.push_str(&text[end..]);
        let new_cursor = clamp_normal_cursor(&new_text, cursor);
        VimEditResult::text_edit(new_text, new_cursor)
    }

    fn paste_after(&mut self, text: &str, cursor: usize) -> VimEditResult {
        if self.yank_buffer.is_empty() && !self.yank_is_linewise {
            return VimEditResult::cursor_only(cursor, None);
        }
        self.push_undo_snapshot(text.to_string(), cursor);
        if self.yank_is_linewise {
            let le = line_end(text, cursor);
            let mut new_text = String::with_capacity(text.len() + self.yank_buffer.len() + 1);
            new_text.push_str(&text[..le]);
            new_text.push('\n');
            new_text.push_str(&self.yank_buffer);
            new_text.push_str(&text[le..]);
            let new_cursor = clamp_normal_cursor(&new_text, le + 1);
            VimEditResult::text_edit(new_text, new_cursor)
        } else {
            let le = line_end(text, cursor);
            let insert_at = if cursor < le {
                next_char_offset(text, cursor)
            } else {
                cursor
            };
            let mut new_text = String::with_capacity(text.len() + self.yank_buffer.len());
            new_text.push_str(&text[..insert_at]);
            new_text.push_str(&self.yank_buffer);
            new_text.push_str(&text[insert_at..]);
            let end_of_paste = insert_at + self.yank_buffer.len();
            let raw_cursor = prev_char_offset(&new_text, end_of_paste);
            let new_cursor = clamp_normal_cursor(&new_text, raw_cursor);
            VimEditResult::text_edit(new_text, new_cursor)
        }
    }

    fn paste_before(&mut self, text: &str, cursor: usize) -> VimEditResult {
        if self.yank_buffer.is_empty() && !self.yank_is_linewise {
            return VimEditResult::cursor_only(cursor, None);
        }
        self.push_undo_snapshot(text.to_string(), cursor);
        if self.yank_is_linewise {
            let ls = line_start(text, cursor);
            let mut new_text = String::with_capacity(text.len() + self.yank_buffer.len() + 1);
            new_text.push_str(&text[..ls]);
            new_text.push_str(&self.yank_buffer);
            new_text.push('\n');
            new_text.push_str(&text[ls..]);
            let new_cursor = clamp_normal_cursor(&new_text, ls);
            VimEditResult::text_edit(new_text, new_cursor)
        } else {
            let mut new_text = String::with_capacity(text.len() + self.yank_buffer.len());
            new_text.push_str(&text[..cursor]);
            new_text.push_str(&self.yank_buffer);
            new_text.push_str(&text[cursor..]);
            let end_of_paste = cursor + self.yank_buffer.len();
            let raw_cursor = prev_char_offset(&new_text, end_of_paste);
            let new_cursor = clamp_normal_cursor(&new_text, raw_cursor);
            VimEditResult::text_edit(new_text, new_cursor)
        }
    }
}

/// Apply a GPUI [`KeyDownEvent`] to a live [`EditorState`] through [`VimState`].
///
/// Returns `(consumed, command_action)`. When `consumed` is `true`, the caller MUST call
/// `cx.stop_propagation()` and `window.prevent_default()` so keystrokes never leak as text
/// in `Normal` / `Visual` / `Command` mode.
pub fn handle_editor_key_down(
    vim: &mut VimState,
    vim_enabled: bool,
    editor: &Entity<EditorState>,
    ev: &KeyDownEvent,
    window: &mut Window,
    cx: &mut App,
) -> (bool, VimCommandAction) {
    if !vim_enabled {
        return (false, VimCommandAction::None);
    }

    let Some(vkey) = VimKey::from_keystroke(&ev.keystroke) else {
        // Allow OS shortcuts (Cmd/Alt) through; swallow stray non-modifier keys in non-Insert modes
        // so nothing leaks into the buffer.
        let swallow = !ev.keystroke.modifiers.platform
            && !ev.keystroke.modifiers.alt
            && vim.mode != VimMode::Insert;
        return (swallow, VimCommandAction::None);
    };

    let (text, cursor) = {
        let ed = editor.read(cx);
        let val = ed.value().to_string();
        let cur = match vim.mode {
            VimMode::Visual { .. } => vim.visual_head.min(val.len()),
            _ => ed.cursor().min(val.len()),
        };
        (val, cur)
    };

    let res = vim.handle_key(vkey, &text, cursor);
    if !res.handled {
        return (false, VimCommandAction::None);
    }

    editor.update(cx, |ed, cx| {
        if let Some(new_text) = res.new_text {
            ed.set_value(new_text, window, cx);
        }
        if let Some(sel) = res.selection {
            ed.set_selected_range(sel, cx);
            ed.focus(window, cx);
        } else {
            let pos = ed.text().offset_to_position(res.cursor);
            ed.set_cursor_position(pos, window, cx);
        }
    });

    (true, res.command_action)
}

/// Compute 1-based `(line, col)` for status bar display from UTF-8 buffer text and byte offset.
pub fn cursor_line_col_1based(text: &str, offset: usize) -> (usize, usize) {
    let (line, col) = line_col_0based(text, clamp_char_boundary(text, offset));
    (line + 1, col + 1)
}

// ---------------------------------------------------------------------------
// Pure Motion & UTF-8 Buffer Geometry Helpers
// ---------------------------------------------------------------------------

fn apply_motion(key: VimKey, text: &str, cursor: usize) -> Option<usize> {
    match key {
        VimKey::Char('h') | VimKey::Left => {
            let ls = line_start(text, cursor);
            Some(if cursor > ls {
                prev_char_offset(text, cursor)
            } else {
                ls
            })
        }
        VimKey::Char('l') | VimKey::Right => {
            let le = line_end(text, cursor);
            let next = next_char_offset(text, cursor);
            if next < le {
                Some(next)
            } else {
                Some(clamp_normal_cursor(text, cursor))
            }
        }
        VimKey::Char('j') | VimKey::Down => Some(move_vertical(text, cursor, 1)),
        VimKey::Char('k') | VimKey::Up => Some(move_vertical(text, cursor, -1)),
        VimKey::Char('0') => Some(line_start(text, cursor)),
        VimKey::Char('^') => Some(first_non_blank_on_line(text, cursor)),
        VimKey::Char('$') => {
            let ls = line_start(text, cursor);
            let le = line_end(text, cursor);
            if le > ls {
                Some(prev_char_offset(text, le))
            } else {
                Some(ls)
            }
        }
        VimKey::Char('w') => Some(move_word_forward(text, cursor)),
        VimKey::Char('b') => Some(move_word_backward(text, cursor)),
        VimKey::Char('e') => Some(move_word_end(text, cursor)),
        VimKey::Char('G') => {
            if text.is_empty() {
                Some(0)
            } else {
                let last_idx = prev_char_offset(text, text.len());
                Some(line_start(text, last_idx))
            }
        }
        _ => None,
    }
}

fn visual_selection_range(text: &str, anchor: usize, head: usize) -> Range<usize> {
    let lo = clamp_char_boundary(text, anchor.min(head));
    let hi = clamp_char_boundary(text, anchor.max(head));
    let end = if hi < text.len() {
        next_char_offset(text, hi)
    } else {
        text.len()
    };
    lo..end
}

fn clamp_char_boundary(text: &str, offset: usize) -> usize {
    let mut off = offset.min(text.len());
    while off > 0 && !text.is_char_boundary(off) {
        off -= 1;
    }
    off
}

fn prev_char_offset(text: &str, offset: usize) -> usize {
    let off = clamp_char_boundary(text, offset);
    if off == 0 {
        return 0;
    }
    text[..off]
        .char_indices()
        .next_back()
        .map(|(idx, _)| idx)
        .unwrap_or(0)
}

fn next_char_offset(text: &str, offset: usize) -> usize {
    let off = clamp_char_boundary(text, offset);
    if off >= text.len() {
        return text.len();
    }
    let ch = text[off..].chars().next().unwrap();
    off + ch.len_utf8()
}

fn line_start(text: &str, offset: usize) -> usize {
    let off = clamp_char_boundary(text, offset);
    text[..off].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

fn line_end(text: &str, offset: usize) -> usize {
    let off = clamp_char_boundary(text, offset);
    text[off..]
        .find('\n')
        .map(|i| off + i)
        .unwrap_or(text.len())
}

fn clamp_normal_cursor(text: &str, offset: usize) -> usize {
    if text.is_empty() {
        return 0;
    }
    let off = clamp_char_boundary(text, offset);
    let ls = line_start(text, off);
    let le = line_end(text, off);
    if ls == le {
        ls
    } else if off >= le {
        prev_char_offset(text, le)
    } else {
        off
    }
}

fn first_non_blank_on_line(text: &str, offset: usize) -> usize {
    let ls = line_start(text, offset);
    let le = line_end(text, offset);
    for (rel, ch) in text[ls..le].char_indices() {
        if ch != ' ' && ch != '\t' {
            return ls + rel;
        }
    }
    ls
}

fn line_col_0based(text: &str, offset: usize) -> (usize, usize) {
    let off = clamp_char_boundary(text, offset);
    let line = text[..off].bytes().filter(|&b| b == b'\n').count();
    let ls = line_start(text, off);
    let col = text[ls..off].chars().count();
    (line, col)
}

fn move_vertical(text: &str, cursor: usize, delta: isize) -> usize {
    if text.is_empty() {
        return 0;
    }
    let (cur_line, cur_col) = line_col_0based(text, cursor);
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let target_line = (cur_line as isize + delta)
        .clamp(0, (line_starts.len().saturating_sub(1)) as isize) as usize;

    let ls = line_starts[target_line];
    let le = line_end(text, ls);
    if ls == le {
        return ls;
    }
    let mut off = ls;
    for (i, (rel, _)) in text[ls..le].char_indices().enumerate() {
        off = ls + rel;
        if i == cur_col {
            return off;
        }
    }
    off
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Space,
    Word,
    Punct,
}

fn classify_char(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Space
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

fn move_word_forward(text: &str, cursor: usize) -> usize {
    let len = text.len();
    let mut off = clamp_char_boundary(text, cursor);
    if off >= len {
        return clamp_normal_cursor(text, len);
    }

    let start_class = classify_char(text[off..].chars().next().unwrap());
    if start_class != CharClass::Space {
        while off < len {
            let ch = text[off..].chars().next().unwrap();
            if classify_char(ch) != start_class {
                break;
            }
            off += ch.len_utf8();
        }
    }

    while off < len {
        let ch = text[off..].chars().next().unwrap();
        if classify_char(ch) != CharClass::Space {
            break;
        }
        off += ch.len_utf8();
    }

    if off >= len {
        clamp_normal_cursor(text, prev_char_offset(text, len))
    } else {
        off
    }
}

fn move_word_backward(text: &str, cursor: usize) -> usize {
    let mut off = clamp_char_boundary(text, cursor);
    if off == 0 {
        return 0;
    }

    off = prev_char_offset(text, off);
    while off > 0 && classify_char(text[off..].chars().next().unwrap()) == CharClass::Space {
        off = prev_char_offset(text, off);
    }

    let target_class = classify_char(text[off..].chars().next().unwrap());
    while off > 0 {
        let prev = prev_char_offset(text, off);
        if classify_char(text[prev..].chars().next().unwrap()) != target_class {
            break;
        }
        off = prev;
    }
    off
}

fn move_word_end(text: &str, cursor: usize) -> usize {
    let len = text.len();
    let mut off = clamp_char_boundary(text, cursor);
    if off >= len {
        return clamp_normal_cursor(text, len);
    }

    off = next_char_offset(text, off);
    while off < len && classify_char(text[off..].chars().next().unwrap()) == CharClass::Space {
        off = next_char_offset(text, off);
    }
    if off >= len {
        return clamp_normal_cursor(text, prev_char_offset(text, len));
    }

    let target_class = classify_char(text[off..].chars().next().unwrap());
    loop {
        let next = next_char_offset(text, off);
        if next >= len {
            return off;
        }
        let next_ch = text[next..].chars().next().unwrap();
        if classify_char(next_ch) != target_class {
            return off;
        }
        off = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn hjkl_and_line_motions_work() {
        let mut vim = VimState::new();
        let text = "  wire a;\nassign y = ~a;\nendmodule";

        // Move right with l and left with h
        let r = vim.handle_key(VimKey::Char('l'), text, 0);
        assert!(r.handled);
        assert_eq!(r.cursor, 1);
        let r = vim.handle_key(VimKey::Char('h'), text, r.cursor);
        assert_eq!(r.cursor, 0);

        // ^ jumps to first non-blank ('w' at index 2)
        let r = vim.handle_key(VimKey::Char('^'), text, 0);
        assert_eq!(r.cursor, 2);
        assert_eq!(&text[r.cursor..r.cursor + 1], "w");

        // $ jumps to last char on line (';' at index 8)
        let r = vim.handle_key(VimKey::Char('$'), text, r.cursor);
        assert_eq!(&text[r.cursor..r.cursor + 1], ";");

        // 0 jumps back to line start
        let r = vim.handle_key(VimKey::Char('0'), text, r.cursor);
        assert_eq!(r.cursor, 0);

        // j moves down preserving column, k moves back up
        let r = vim.handle_key(VimKey::Char('j'), text, 2);
        assert_eq!(cursor_line_col_1based(text, r.cursor), (2, 3));
        let r = vim.handle_key(VimKey::Char('k'), text, r.cursor);
        assert_eq!(cursor_line_col_1based(text, r.cursor), (1, 3));
    }

    #[::core::prelude::v1::test]
    fn word_and_file_motions_w_b_e_gg_and_g_work() {
        let mut vim = VimState::new();
        let text = "module inv(input a);\n  assign y = ~a;\nendmodule";

        // w hops word to word
        let r = vim.handle_key(VimKey::Char('w'), text, 0);
        assert_eq!(&text[r.cursor..r.cursor + 3], "inv");
        let r = vim.handle_key(VimKey::Char('w'), text, r.cursor);
        assert_eq!(&text[r.cursor..r.cursor + 1], "(");
        let r = vim.handle_key(VimKey::Char('w'), text, r.cursor);
        assert_eq!(&text[r.cursor..r.cursor + 5], "input");

        // b hops backward to previous word starts
        let r = vim.handle_key(VimKey::Char('b'), text, r.cursor);
        assert_eq!(&text[r.cursor..r.cursor + 1], "(");
        let r = vim.handle_key(VimKey::Char('b'), text, r.cursor);
        assert_eq!(&text[r.cursor..r.cursor + 3], "inv");

        // e lands on end of current/next word
        let r = vim.handle_key(VimKey::Char('e'), text, 0);
        assert_eq!(&text[r.cursor..r.cursor + 1], "e"); // end of "module"

        // G jumps to last line
        let r = vim.handle_key(VimKey::Char('G'), text, 0);
        assert!(text[r.cursor..].starts_with("endmodule"));

        // gg jumps to start of file
        let r1 = vim.handle_key(VimKey::Char('g'), text, r.cursor);
        assert_eq!(vim.pending_key, Some('g'));
        let r2 = vim.handle_key(VimKey::Char('g'), text, r1.cursor);
        assert_eq!(r2.cursor, 0);
        assert_eq!(vim.pending_key, None);
    }

    #[::core::prelude::v1::test]
    fn dd_yy_paste_x_and_undo_redo_work() {
        let mut vim = VimState::new();
        let text = "line1\nline2\nline3";

        // yy on line2 then p pastes below line2
        let _ = vim.handle_key(VimKey::Char('y'), text, 6);
        let r = vim.handle_key(VimKey::Char('y'), text, 6);
        assert_eq!(vim.yank_buffer, "line2");
        assert!(vim.yank_is_linewise);
        let r = vim.handle_key(VimKey::Char('p'), text, r.cursor);
        let text2 = r.new_text.expect("p should mutate text");
        assert_eq!(text2, "line1\nline2\nline2\nline3");

        // u undoes paste, Ctrl+r redoes paste
        let r_undo = vim.handle_key(VimKey::Char('u'), &text2, r.cursor);
        assert_eq!(r_undo.new_text.as_deref(), Some(text));
        let r_redo = vim.handle_key(VimKey::Ctrl('r'), text, r_undo.cursor);
        assert_eq!(r_redo.new_text.as_deref(), Some(text2.as_str()));

        // dd deletes line2
        let _ = vim.handle_key(VimKey::Char('d'), text, 6);
        let r_dd = vim.handle_key(VimKey::Char('d'), text, 6);
        let after_dd = r_dd.new_text.expect("dd should delete line");
        assert_eq!(after_dd, "line1\nline3");
        assert_eq!(vim.yank_buffer, "line2");

        // P pastes line2 above line1
        let r_cap_p = vim.handle_key(VimKey::Char('P'), &after_dd, 0);
        assert_eq!(r_cap_p.new_text.as_deref(), Some("line2\nline1\nline3"));

        // x deletes single char
        let r_x = vim.handle_key(VimKey::Char('x'), "abcd", 1);
        assert_eq!(r_x.new_text.as_deref(), Some("acd"));
        assert_eq!(r_x.cursor, 1);
    }

    #[::core::prelude::v1::test]
    fn insert_entries_and_escape_return_to_normal() {
        let mut vim = VimState::new();
        let text = "  hello";

        // i enters insert at cursor
        let r = vim.handle_key(VimKey::Char('i'), text, 2);
        assert_eq!(vim.mode, VimMode::Insert);
        assert_eq!(r.cursor, 2);

        // Normal chars pass through in Insert mode
        let pass = vim.handle_key(VimKey::Char('z'), text, 2);
        assert!(!pass.handled);

        // Esc returns to Normal and steps left 1 char when past line start
        let esc = vim.handle_key(VimKey::Escape, text, 4);
        assert!(esc.handled);
        assert_eq!(vim.mode, VimMode::Normal);
        assert_eq!(esc.cursor, 3);

        // a enters insert after cursor
        let r = vim.handle_key(VimKey::Char('a'), text, 2);
        assert_eq!(vim.mode, VimMode::Insert);
        assert_eq!(r.cursor, 3);
        let _ = vim.handle_key(VimKey::Ctrl('['), text, r.cursor);
        assert_eq!(vim.mode, VimMode::Normal);

        // I -> first non-blank, A -> line end
        let r = vim.handle_key(VimKey::Char('I'), text, 5);
        assert_eq!(vim.mode, VimMode::Insert);
        assert_eq!(r.cursor, 2);
        vim.reset_to_normal();
        let r = vim.handle_key(VimKey::Char('A'), text, 2);
        assert_eq!(vim.mode, VimMode::Insert);
        assert_eq!(r.cursor, text.len());
        vim.reset_to_normal();

        // o opens line below, O opens line above
        let r = vim.handle_key(VimKey::Char('o'), "abc\ndef", 1);
        assert_eq!(vim.mode, VimMode::Insert);
        assert_eq!(r.new_text.as_deref(), Some("abc\n\ndef"));
        assert_eq!(r.cursor, 4);
        vim.reset_to_normal();

        let r = vim.handle_key(VimKey::Char('O'), "abc\ndef", 5);
        assert_eq!(vim.mode, VimMode::Insert);
        assert_eq!(r.new_text.as_deref(), Some("abc\n\ndef"));
        assert_eq!(r.cursor, 4);
    }

    #[::core::prelude::v1::test]
    fn visual_mode_select_yank_and_delete() {
        let mut vim = VimState::new();
        let text = "assign y = ~a;";

        // Enter visual at index 7 ('y'), move right 4 chars -> selects "y = ~"
        let r = vim.handle_key(VimKey::Char('v'), text, 7);
        assert_eq!(vim.mode, VimMode::Visual { anchor: 7 });
        assert_eq!(r.selection, Some(7..8));

        let mut cur = r.cursor;
        for _ in 0..4 {
            let step = vim.handle_key(VimKey::Char('l'), text, cur);
            cur = step.cursor;
        }
        let r_del = vim.handle_key(VimKey::Char('d'), text, cur);
        assert_eq!(vim.mode, VimMode::Normal);
        assert_eq!(vim.yank_buffer, "y = ~");
        assert_eq!(r_del.new_text.as_deref(), Some("assign a;"));
        assert_eq!(r_del.cursor, 7);
    }

    #[::core::prelude::v1::test]
    fn visual_yank_then_paste_copies_selection() {
        let mut vim = VimState::new();
        let text = "wire a;";
        let r = vim.handle_key(VimKey::Char('v'), text, 0);
        let r = vim.handle_key(VimKey::Char('e'), text, r.cursor);
        assert_eq!(r.selection, Some(0..4));
        let r = vim.handle_key(VimKey::Char('y'), text, r.cursor);
        assert_eq!(vim.mode, VimMode::Normal);
        assert_eq!(vim.yank_buffer, "wire");
        assert!(r.new_text.is_none());
        let r = vim.handle_key(VimKey::Char('$'), text, r.cursor);
        let r = vim.handle_key(VimKey::Char('p'), text, r.cursor);
        assert_eq!(r.new_text.as_deref(), Some("wire a;wire"));
    }

    #[::core::prelude::v1::test]
    fn escape_cancels_pending_operator() {
        let mut vim = VimState::new();
        let text = "line1\nline2";
        let _ = vim.handle_key(VimKey::Char('d'), text, 0);
        assert_eq!(vim.pending_key, Some('d'));
        let r = vim.handle_key(VimKey::Escape, text, 0);
        assert!(r.new_text.is_none());
        assert_eq!(vim.pending_key, None);
        // A following `d` starts a fresh operator instead of completing `dd`.
        let r = vim.handle_key(VimKey::Char('d'), text, 0);
        assert!(r.new_text.is_none());
    }

    #[::core::prelude::v1::test]
    fn vim_setting_round_trips_through_editor_json() {
        let dir = std::env::temp_dir().join(format!("bitlevel-editor-{}", std::process::id()));
        let path = dir.join("editor.json");
        assert!(!load_vim_from(&path), "missing file reads as off");
        save_vim_to(&path, true).expect("write settings");
        assert!(load_vim_from(&path));
        save_vim_to(&path, false).expect("write settings");
        assert!(!load_vim_from(&path));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[::core::prelude::v1::test]
    fn command_mode_w_q_wq_and_escape() {
        let mut vim = VimState::new();
        let text = "wire x;";

        let _ = vim.handle_key(VimKey::Char(':'), text, 0);
        assert_eq!(vim.mode, VimMode::Command);
        let _ = vim.handle_key(VimKey::Char('w'), text, 0);
        assert_eq!(vim.command_buf, "w");
        let r = vim.handle_key(VimKey::Enter, text, 0);
        assert_eq!(r.command_action, VimCommandAction::WriteAndCompile);
        assert_eq!(vim.mode, VimMode::Normal);

        let _ = vim.handle_key(VimKey::Char(':'), text, 0);
        let _ = vim.handle_key(VimKey::Char('q'), text, 0);
        let r = vim.handle_key(VimKey::Enter, text, 0);
        assert_eq!(r.command_action, VimCommandAction::QuitEditor);

        let _ = vim.handle_key(VimKey::Char(':'), text, 0);
        let _ = vim.handle_key(VimKey::Char('w'), text, 0);
        let _ = vim.handle_key(VimKey::Char('q'), text, 0);
        let r = vim.handle_key(VimKey::Enter, text, 0);
        assert_eq!(r.command_action, VimCommandAction::WriteAndQuit);

        // Esc cancels command mode cleanly
        let _ = vim.handle_key(VimKey::Char(':'), text, 0);
        let _ = vim.handle_key(VimKey::Char('w'), text, 0);
        let r = vim.handle_key(VimKey::Escape, text, 0);
        assert_eq!(vim.mode, VimMode::Normal);
        assert!(vim.command_buf.is_empty());
        assert_eq!(r.command_action, VimCommandAction::None);
    }
}
