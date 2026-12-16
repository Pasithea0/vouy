use std::borrow::Cow;

use anyhow::Result;
use gpui::{App, AssetSource, FontFallbacks, SharedString};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "assets"]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(Self::get(path).map(|f| f.data))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Self::iter().filter(|p| p.starts_with(path)).map(SharedString::from).collect())
    }
}

/// Cross-platform emoji & symbol fallback chain so emojis render reliably in
/// GPUI across Linux (including Fedora COLRv1 systems), macOS, and Windows.
pub fn emoji_fallbacks() -> FontFallbacks {
    #[cfg(target_os = "macos")]
    let list = vec![
        "Apple Color Emoji".to_string(),
        "Noto Color Emoji".to_string(),
        "Noto Emoji".to_string(),
        "Apple Symbols".to_string(),
    ];
    #[cfg(windows)]
    let list = vec![
        "Segoe UI Emoji".to_string(),
        "Segoe UI Symbol".to_string(),
        "Noto Color Emoji".to_string(),
        "Noto Emoji".to_string(),
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    let list = vec![
        "Noto Emoji".to_string(),
        "Noto Color Emoji".to_string(),
        "Twemoji Mozilla".to_string(),
        "Noto Sans Symbols 2".to_string(),
        "Noto Sans Symbols".to_string(),
        "Symbola".to_string(),
        "DejaVu Sans".to_string(),
    ];
    FontFallbacks::from_fonts(list)
}

pub fn load_fonts(cx: &mut App) {
    let mut fonts: Vec<Cow<'static, [u8]>> = Assets::iter()
        .filter(|p| p.starts_with("fonts/"))
        .filter_map(|p| Assets::get(&p).map(|f| f.data))
        .collect();

    // On Linux, also load standard system emoji fonts directly so emojis work
    // reliably even inside sandboxed AppImage runs or on COLRv1-only distros.
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let candidates = [
            "/usr/share/fonts/google-noto-emoji-fonts/NotoEmoji-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoEmoji-Regular.ttf",
            "/usr/share/fonts/noto/NotoEmoji-Regular.ttf",
            "/usr/share/fonts/google-noto-sans-symbols2-fonts/NotoSansSymbols2-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
        ];
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path) {
                fonts.push(Cow::Owned(bytes));
            }
        }
    }

    let _ = cx.text_system().add_fonts(fonts);
}
