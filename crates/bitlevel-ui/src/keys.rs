//! Real keyboard → machine key codes (Doom) and ASCII (Keyboard nodes).

/// Live pressed-key snapshot exposed to the Keyboard node UI (TBD #12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PressedKeyInfo {
    /// Human-readable key cap label (e.g. `"A"`, `"SPACE"`, `"LEFT"`, `"CTRL"`).
    pub label: String,
    /// ASCII byte when printable, otherwise the raw/Doom key code.
    pub ascii_or_code: u8,
    /// Doom key code (`doomkeys.h`) when the Keyboard node is wired to the Doom memory bus.
    pub doom_key_code: Option<u8>,
    /// Optional Doom action name (e.g. `"FIRE"`, `"USE"`, `"RUN"`).
    pub doom_name: Option<&'static str>,
}

/// Human-readable display label for a gpui key name.
pub fn key_display_label(key: &str) -> String {
    match key {
        "space" => "SPACE".into(),
        "enter" => "ENTER".into(),
        "tab" => "TAB".into(),
        "escape" => "ESC".into(),
        "backspace" => "BKSP".into(),
        "delete" => "DEL".into(),
        "left" => "LEFT".into(),
        "right" => "RIGHT".into(),
        "up" => "UP".into(),
        "down" => "DOWN".into(),
        "control" => "CTRL".into(),
        "shift" => "SHIFT".into(),
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphabetic() => k.to_ascii_uppercase(),
        k => k.to_string(),
    }
}

/// Friendly Doom action name for special `doomkeys.h` codes.
pub fn doom_key_name(doom_key: u8) -> Option<&'static str> {
    match doom_key {
        0xa3 => Some("FIRE"),
        0xa2 => Some("USE"),
        0xb6 => Some("RUN"),
        0xac => Some("LEFT"),
        0xae => Some("RIGHT"),
        0xad => Some("UP"),
        0xaf => Some("DOWN"),
        13 => Some("ENTER"),
        27 => Some("ESC"),
        9 => Some("MAP"),
        _ => None,
    }
}

/// doomgeneric key code (`third_party/doomgeneric/doomgeneric/doomkeys.h`) for a gpui key name.
/// Ctrl and Shift arrive as modifier changes; pass `"control"` / `"shift"` for them.
pub fn doom_key_for(key: &str) -> Option<u8> {
    Some(match key {
        "left" => 0xac,         // KEY_LEFTARROW
        "right" => 0xae,        // KEY_RIGHTARROW
        "up" => 0xad,           // KEY_UPARROW
        "down" => 0xaf,         // KEY_DOWNARROW
        "control" => 0xa3,      // KEY_FIRE
        "space" => 0xa2,        // KEY_USE
        "shift" => 0x80 + 0x36, // KEY_RSHIFT (run)
        "enter" => 13,          // KEY_ENTER
        "escape" => 27,         // KEY_ESCAPE
        "tab" => 9,             // KEY_TAB (automap)
        "backspace" => 0x7f,    // KEY_BACKSPACE
        // Weapons 1-7, y/n in menus, and cheat codes: doomgeneric uses lowercase ASCII.
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => {
            k.as_bytes()[0].to_ascii_lowercase()
        }
        _ => return None,
    })
}

/// ASCII code a Keyboard node carries for a gpui key name (modifiers ignored, letters
/// lowercase). Escape and Backspace/Delete stay with the board (clear / delete the
/// selection); arrows and modifiers have no ASCII code.
pub fn ascii_for_key(key: &str) -> Option<u8> {
    Some(match key {
        "enter" => 13,
        "space" => b' ',
        "tab" => b'\t',
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_graphic() => k.as_bytes()[0].to_ascii_lowercase(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_for_key_maps_printable_keys() {
        assert_eq!(ascii_for_key("a"), Some(97));
        assert_eq!(ascii_for_key("A"), Some(97));
        assert_eq!(ascii_for_key("enter"), Some(13));
        assert_eq!(ascii_for_key("space"), Some(32));
        assert_eq!(ascii_for_key("7"), Some(b'7'));
        assert_eq!(ascii_for_key(";"), Some(b';'));
        assert_eq!(ascii_for_key("shift"), None);
        assert_eq!(ascii_for_key("escape"), None);
        assert_eq!(ascii_for_key("backspace"), None);
        assert_eq!(ascii_for_key("delete"), None);
        assert_eq!(ascii_for_key("left"), None);
    }

    #[test]
    fn keymap_covers_doom_controls() {
        assert_eq!(doom_key_for("left"), Some(0xac));
        assert_eq!(doom_key_for("right"), Some(0xae));
        assert_eq!(doom_key_for("up"), Some(0xad));
        assert_eq!(doom_key_for("down"), Some(0xaf));
        assert_eq!(doom_key_for("control"), Some(0xa3));
        assert_eq!(doom_key_for("space"), Some(0xa2));
        assert_eq!(doom_key_for("enter"), Some(13));
        assert_eq!(doom_key_for("escape"), Some(27));
        assert_eq!(doom_key_for("shift"), Some(0xb6));
        assert_eq!(doom_key_for("1"), Some(b'1'));
        assert_eq!(doom_key_for("7"), Some(b'7'));
        assert_eq!(doom_key_for("y"), Some(b'y'));
        assert_eq!(doom_key_for("N"), Some(b'n'));
        assert_eq!(doom_key_for("f13"), None);
    }

    #[test]
    fn display_labels_and_doom_names_cover_common_keys() {
        assert_eq!(key_display_label("a"), "A");
        assert_eq!(key_display_label("space"), "SPACE");
        assert_eq!(key_display_label("control"), "CTRL");
        assert_eq!(key_display_label("left"), "LEFT");
        assert_eq!(doom_key_name(0xa3), Some("FIRE"));
        assert_eq!(doom_key_name(0xa2), Some("USE"));
        assert_eq!(doom_key_name(0xb6), Some("RUN"));
        assert_eq!(doom_key_name(b'a'), None);
    }
}
