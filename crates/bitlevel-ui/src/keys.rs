//! Real keyboard → machine key codes (Doom) and ASCII (Keyboard nodes).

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
}
