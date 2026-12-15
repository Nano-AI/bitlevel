//! Bundled open-licensed typefaces (SIL OFL 1.1): Barlow Condensed (display) and JetBrains Mono.
//!
//! Licenses ship next to the binaries in `assets/fonts/`. Each face is registered on its own, so a
//! missing or unreadable weight never blocks the others; `theme.rs` names system fallbacks.

use gpui_kit::*;
use std::borrow::Cow;

/// One embedded TTF: its family label (for logs) and raw bytes.
struct BundledFace {
    name: &'static str,
    bytes: &'static [u8],
}

const FACES: &[BundledFace] = &[
    BundledFace {
        name: "Barlow Condensed SemiBold",
        bytes: include_bytes!("../assets/fonts/BarlowCondensed-SemiBold.ttf"),
    },
    BundledFace {
        name: "Barlow Condensed Bold",
        bytes: include_bytes!("../assets/fonts/BarlowCondensed-Bold.ttf"),
    },
    BundledFace {
        name: "JetBrains Mono Regular",
        bytes: include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    },
    BundledFace {
        name: "JetBrains Mono Bold",
        bytes: include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
    },
];

/// Register every bundled face with the GPUI text system and return how many were accepted.
///
/// Failures are reported on stderr and skipped, so the UI degrades to the fallback families in
/// `theme::FONT_DISPLAY_FALLBACK` / `theme::FONT_MONO_FALLBACK`.
pub fn register(cx: &mut App) -> usize {
    let text_system = cx.text_system();
    let mut loaded = 0;
    for face in FACES {
        match text_system.add_fonts(vec![Cow::Borrowed(face.bytes)]) {
            Ok(()) => loaded += 1,
            Err(err) => eprintln!(
                "BitLevel: could not register bundled font {}: {err}",
                face.name
            ),
        }
    }
    loaded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn bundled_faces_are_real_truetype_files() {
        assert_eq!(FACES.len(), 4);
        for face in FACES {
            assert!(face.bytes.len() > 50_000, "{} looks truncated", face.name);
            // TrueType / OpenType sfnt magic numbers.
            let magic = &face.bytes[..4];
            assert!(
                magic == [0x00, 0x01, 0x00, 0x00] || magic == b"OTTO" || magic == b"true",
                "{} is not an sfnt font",
                face.name
            );
        }
    }
}
