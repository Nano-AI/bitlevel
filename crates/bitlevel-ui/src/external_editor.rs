//! Bidirectional external-editor sync (Zed / VS Code / `$EDITOR`) using `notify = "8"`.
//!
//! Writes active level source files to `~/Library/Application Support/BitLevel/live/<level>.<ext>`
//! (or a fallback temp directory), launches the user's preferred external editor without blocking
//! GPUI, and watches for saves with content-hash echo suppression so edits in Zed hot-reload
//! directly into BitLevel's embedded editor and simulator.

use crate::controller::EditorTab;
use crate::syntax::file_extension_for_tab;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};

/// Detected external editor target on macOS / cross-platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetectedEditor {
    /// Explicit `$BITLEVEL_EDITOR` command string.
    CustomEnv(String),
    /// Zed bundled CLI (`/Applications/Zed.app/Contents/MacOS/cli` or `zed` on PATH).
    ZedCli(PathBuf),
    /// Zed macOS app bundle launched via `open -a Zed`.
    ZedApp,
    /// VS Code bundled CLI (`/Applications/Visual Studio Code.app/.../bin/code` or `code` on PATH).
    VsCodeCli(PathBuf),
    /// VS Code macOS app bundle launched via `open -a "Visual Studio Code"`.
    VsCodeApp,
    /// `$VISUAL` or `$EDITOR` fallback.
    ShellEditor(String),
    /// OS default file opener (`open` on macOS, `xdg-open` on Linux).
    SystemOpen,
}

impl DetectedEditor {
    /// Human-readable display label for toolbar buttons (e.g., `"Open in Zed"`).
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::CustomEnv(_) => "External Editor",
            Self::ZedCli(_) | Self::ZedApp => "Zed",
            Self::VsCodeCli(_) | Self::VsCodeApp => "VS Code",
            Self::ShellEditor(_) => "$EDITOR",
            Self::SystemOpen => "Default Editor",
        }
    }
}

/// Probe the host environment to locate the best available external code editor.
pub fn detect_external_editor() -> DetectedEditor {
    if let Ok(val) = std::env::var("BITLEVEL_EDITOR") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return DetectedEditor::CustomEnv(trimmed.to_string());
        }
    }

    // 1. Zed bundled CLI (works even when `zed` shim is not installed on $PATH)
    let zed_bundle_cli = PathBuf::from("/Applications/Zed.app/Contents/MacOS/cli");
    if zed_bundle_cli.is_file() {
        return DetectedEditor::ZedCli(zed_bundle_cli);
    }
    if let Some(p) = find_on_path("zed") {
        return DetectedEditor::ZedCli(p);
    }
    if Path::new("/Applications/Zed.app").exists() {
        return DetectedEditor::ZedApp;
    }

    // 2. VS Code bundled CLI or PATH shim
    let vscode_bundle_cli = PathBuf::from(
        "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code",
    );
    if vscode_bundle_cli.is_file() {
        return DetectedEditor::VsCodeCli(vscode_bundle_cli);
    }
    if let Some(p) = find_on_path("code") {
        return DetectedEditor::VsCodeCli(p);
    }
    if Path::new("/Applications/Visual Studio Code.app").exists() {
        return DetectedEditor::VsCodeApp;
    }

    // 3. $VISUAL / $EDITOR
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return DetectedEditor::ShellEditor(trimmed.to_string());
            }
        }
    }

    DetectedEditor::SystemOpen
}

fn find_on_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Notification returned by [`ExternalEditorBridge::poll_external_changes`] when a watched file
/// was modified externally (e.g., saved in Zed or VS Code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalFileUpdate {
    pub path: PathBuf,
    pub tab: EditorTab,
    pub content: String,
}

/// Manages the live on-disk mirror directory, file watcher, hash-based echo suppression,
/// and non-blocking external editor launches.
pub struct ExternalEditorBridge {
    live_dir: PathBuf,
    editor: DetectedEditor,
    watcher: Option<RecommendedWatcher>,
    rx: Receiver<PathBuf>,
    active_file: Option<(PathBuf, EditorTab)>,
    last_hashes: BTreeMap<PathBuf, u64>,
}

impl ExternalEditorBridge {
    /// Construct a bridge targeting the default OS application data directory
    /// (`~/Library/Application Support/BitLevel/live` on macOS, with temp-dir fallback).
    pub fn new() -> Self {
        let base = dirs::data_dir()
            .map(|d| d.join("BitLevel").join("live"))
            .unwrap_or_else(|| std::env::temp_dir().join("bitlevel_live"));
        Self::at_dir(base)
    }

    /// Construct a bridge rooted at an explicit directory (ideal for unit tests).
    pub fn at_dir(live_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&live_dir);
        let (tx, rx) = mpsc::channel::<PathBuf>();

        let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(event) = res {
                let interesting = matches!(
                    event.kind,
                    EventKind::Modify(_) | EventKind::Create(_) | EventKind::Any
                );
                if interesting {
                    for path in event.paths {
                        let _ = tx.send(path);
                    }
                }
            }
        })
        .ok()
        .and_then(|mut w| {
            w.watch(&live_dir, RecursiveMode::NonRecursive).ok()?;
            Some(w)
        });

        Self {
            live_dir,
            editor: detect_external_editor(),
            watcher,
            rx,
            active_file: None,
            last_hashes: BTreeMap::new(),
        }
    }

    /// Detected external editor on this host.
    pub fn detected_editor(&self) -> &DetectedEditor {
        &self.editor
    }

    /// Directory where live mirror files are stored.
    pub fn live_dir(&self) -> &Path {
        &self.live_dir
    }

    /// Currently mirrored file path, if any.
    pub fn active_file_path(&self) -> Option<&Path> {
        self.active_file.as_ref().map(|(p, _)| p.as_path())
    }

    /// Returns `true` if the OS filesystem watcher is actively monitoring `live_dir`.
    pub fn is_watching(&self) -> bool {
        self.watcher.is_some()
    }

    /// Compute the canonical mirror file path for `(level_id, tab)`.
    pub fn path_for(&self, level_id: &str, tab: EditorTab) -> PathBuf {
        let safe_id: String = level_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let ext = file_extension_for_tab(tab);
        self.live_dir.join(format!("{safe_id}.{ext}"))
    }

    /// Atomically write `content` to the mirror file for `(level_id, tab)` and record its content
    /// hash so our own write does not trigger a spurious external reload.
    pub fn sync_to_disk(
        &mut self,
        level_id: &str,
        tab: EditorTab,
        content: &str,
    ) -> Result<PathBuf, String> {
        fs::create_dir_all(&self.live_dir)
            .map_err(|e| format!("failed to create live sync directory: {e}"))?;
        let path = self.path_for(level_id, tab);
        let hash = fnv1a_64(content.as_bytes());
        self.last_hashes.insert(path.clone(), hash);
        self.active_file = Some((path.clone(), tab));

        let tmp = path.with_extension(format!("{}.tmp", file_extension_for_tab(tab)));
        fs::write(&tmp, content).map_err(|e| format!("failed to write temp mirror file: {e}"))?;
        fs::rename(&tmp, &path).map_err(|e| format!("failed to commit mirror file: {e}"))?;
        Ok(path)
    }

    /// Write `content` to disk and launch the detected external editor (Zed / VS Code / `$EDITOR`).
    pub fn open_in_external_editor(
        &mut self,
        level_id: &str,
        tab: EditorTab,
        content: &str,
    ) -> Result<PathBuf, String> {
        let path = self.sync_to_disk(level_id, tab, content)?;
        launch_editor(&self.editor, &self.live_dir, &path)?;
        Ok(path)
    }

    /// Non-blocking poll for external modifications to the active mirrored file.
    /// Suppresses echo events whose content hash matches the last synced text.
    pub fn poll_external_changes(&mut self) -> Option<ExternalFileUpdate> {
        let (active_path, active_tab) = self.active_file.clone()?;
        let active_canon = active_path.canonicalize().unwrap_or_else(|_| active_path.clone());

        let mut saw_event = false;
        while let Ok(changed) = self.rx.try_recv() {
            let changed_canon = changed.canonicalize().unwrap_or(changed);
            if changed_canon == active_canon
                || changed_canon.file_name() == active_path.file_name()
            {
                saw_event = true;
            }
        }

        // Also allow direct mtime/content check if a file was edited while watcher queued or coalesced
        if !saw_event && !active_path.exists() {
            return None;
        }

        let content = fs::read_to_string(&active_path).ok()?;
        let new_hash = fnv1a_64(content.as_bytes());
        if self.last_hashes.get(&active_path).copied() == Some(new_hash) {
            return None;
        }

        self.last_hashes.insert(active_path.clone(), new_hash);
        Some(ExternalFileUpdate {
            path: active_path,
            tab: active_tab,
            content,
        })
    }
}

impl Default for ExternalEditorBridge {
    fn default() -> Self {
        Self::new()
    }
}

fn launch_editor(editor: &DetectedEditor, workspace_dir: &Path, file_path: &Path) -> Result<(), String> {
    let mut cmd = match editor {
        DetectedEditor::CustomEnv(bin) | DetectedEditor::ShellEditor(bin) => {
            let mut c = Command::new(bin);
            c.arg(file_path);
            c
        }
        DetectedEditor::ZedCli(cli) => {
            let mut c = Command::new(cli);
            c.arg(workspace_dir).arg(file_path);
            c
        }
        DetectedEditor::ZedApp => {
            let mut c = Command::new("open");
            c.arg("-a").arg("Zed").arg(file_path);
            c
        }
        DetectedEditor::VsCodeCli(cli) => {
            let mut c = Command::new(cli);
            c.arg(workspace_dir).arg("-g").arg(file_path);
            c
        }
        DetectedEditor::VsCodeApp => {
            let mut c = Command::new("open");
            c.arg("-a").arg("Visual Studio Code").arg(file_path);
            c
        }
        DetectedEditor::SystemOpen => {
            #[cfg(target_os = "macos")]
            let mut c = Command::new("open");
            #[cfg(not(target_os = "macos"))]
            let mut c = Command::new("xdg-open");
            c.arg(file_path);
            c
        }
    };

    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to launch {}: {e}", editor.display_name()))
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf29ce484222325;
    const PRIME: u64 = 0x100000001b3;
    let mut h = OFFSET;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(PRIME);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_suppression_and_external_reload() {
        let dir = std::env::temp_dir().join(format!(
            "bitlevel_ext_editor_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let mut bridge = ExternalEditorBridge::at_dir(dir.clone());

        let path = bridge
            .sync_to_disk("3.02", EditorTab::Verilog, "module a; endmodule\n")
            .expect("sync to disk");
        assert!(path.exists());
        // Own write must be suppressed (echo check)
        assert!(bridge.poll_external_changes().is_none());

        // Simulate external save from Zed
        fs::write(&path, "module a(input x, output y); assign y = ~x; endmodule\n").unwrap();
        let update = bridge
            .poll_external_changes()
            .expect("external edit must be detected");
        assert_eq!(update.tab, EditorTab::Verilog);
        assert!(update.content.contains("assign y = ~x;"));

        // Second poll with no new changes returns None
        assert!(bridge.poll_external_changes().is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
