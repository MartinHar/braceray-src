//! Fonts: the OS UI font (read at runtime, never bundled: SF Pro and Segoe UI may not be
//! redistributed), bundled Inter (OFL-1.1) when it can't be read, and bundled JetBrains
//! Mono (OFL-1.1) for code. egui's own fonts stay behind them as glyph fallbacks.
//!
//! The system font is read on a worker thread ([`load_system_async`]) and swapped in
//! when it arrives, so startup never waits for the disk.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontId};
use eframe::epaint::text::{FontTweak, VariationCoords};

/// Inter 4.1, variable (`wght` 100–900).
static INTER: &[u8] = include_bytes!("../../assets/fonts/InterVariable.ttf");
/// JetBrains Mono 2.304, variable (`wght` 100–800).
static JETBRAINS_MONO: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono.ttf");

/// Family name of the semibold UI font (titles, section labels, the selected segment).
pub const SEMIBOLD: &str = "ui-semibold";

/// UI text size.
pub const UI_SIZE: f32 = 13.0;
/// Secondary text size (subtitles, counts, the path bar).
pub const SMALL_SIZE: f32 = 11.5;
/// Code text size (tree, raw view, results).
pub const CODE_SIZE: f32 = 12.5;

/// The semibold UI font at `size`.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// A UI font read from the OS.
#[derive(Clone)]
pub struct SystemFont {
    /// Where it came from (for the log).
    pub name: String,
    /// The regular face (a variable font has the semibold weight in it too).
    regular: Arc<Vec<u8>>,
    /// A separate semibold face, for static fonts (Segoe UI on Windows 10).
    semibold: Option<Arc<Vec<u8>>>,
    /// The regular face has a `wght` axis.
    variable: bool,
}

impl std::fmt::Debug for SystemFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SystemFont")
            .field("name", &self.name)
            .field("bytes", &self.regular.len())
            .field("variable", &self.variable)
            .finish_non_exhaustive()
    }
}

fn weight(w: f32) -> FontTweak {
    FontTweak {
        coords: VariationCoords::new([(b"wght", w)]),
        ..Default::default()
    }
}

/// Bundled fonts only: Inter for the UI, JetBrains Mono for code, egui's fonts as
/// fallbacks.
pub fn bundled() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    let fallbacks_ui = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let fallbacks_mono = defs
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    defs.font_data
        .insert("Inter".into(), Arc::new(FontData::from_static(INTER)));
    defs.font_data.insert(
        "Inter-SemiBold".into(),
        Arc::new(FontData::from_static(INTER).tweak(weight(600.0))),
    );
    defs.font_data.insert(
        "JetBrainsMono".into(),
        Arc::new(FontData::from_static(JETBRAINS_MONO)),
    );
    let chain = |first: &str, rest: &[String]| {
        let mut v = vec![first.to_owned()];
        v.extend(rest.iter().cloned());
        v
    };
    defs.families
        .insert(FontFamily::Proportional, chain("Inter", &fallbacks_ui));
    defs.families.insert(
        FontFamily::Name(SEMIBOLD.into()),
        chain("Inter-SemiBold", &fallbacks_ui),
    );
    // Code falls back to Inter (wide Unicode coverage) before egui's fonts.
    let mut mono = vec!["JetBrainsMono".to_owned(), "Inter".to_owned()];
    mono.extend(fallbacks_mono);
    defs.families.insert(FontFamily::Monospace, mono);
    defs
}

/// [`bundled`] with `system` in front of the UI families (Inter stays as a fallback for
/// glyphs the system font doesn't have).
pub fn with_system(system: &SystemFont) -> FontDefinitions {
    let mut defs = bundled();
    let regular: Arc<dyn AsRef<[u8]> + Send + Sync> = system.regular.clone();
    let mut tweak = FontTweak::default();
    if system.variable && system.name.contains("SFNS") {
        // SF's optical size axis: the "Text" design at UI sizes.
        tweak.coords = VariationCoords::new([(b"opsz", UI_SIZE)]);
    }
    defs.font_data.insert(
        "system-ui".into(),
        Arc::new(FontData::from_blob(regular.clone(), 0).tweak(tweak.clone())),
    );
    let semibold = match (&system.semibold, system.variable) {
        (_, true) => {
            let mut t = tweak;
            t.coords.push(b"wght", 600.0);
            Some(FontData::from_blob(regular, 0).tweak(t))
        }
        (Some(bytes), false) => {
            let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
            Some(FontData::from_blob(blob, 0))
        }
        (None, false) => None,
    };
    if let Some(face) = semibold {
        defs.font_data
            .insert("system-ui-semibold".into(), Arc::new(face));
    }
    if let Some(v) = defs.families.get_mut(&FontFamily::Proportional) {
        v.insert(0, "system-ui".into());
    }
    if defs.font_data.contains_key("system-ui-semibold")
        && let Some(v) = defs.families.get_mut(&FontFamily::Name(SEMIBOLD.into()))
    {
        v.insert(0, "system-ui-semibold".into());
    }
    defs
}

/// Candidate files of the OS UI font: `(regular, semibold)`.
fn candidates() -> Vec<(PathBuf, Option<PathBuf>)> {
    if cfg!(target_os = "macos") {
        vec![(PathBuf::from("/System/Library/Fonts/SFNS.ttf"), None)]
    } else if cfg!(windows) {
        let fonts = std::env::var_os("WINDIR")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
            .join("Fonts");
        vec![
            (fonts.join("SegUIVar.ttf"), None),
            (fonts.join("segoeui.ttf"), Some(fonts.join("seguisb.ttf"))),
        ]
    } else {
        Vec::new()
    }
}

/// `true` if `bytes` starts like a TrueType / OpenType font.
fn looks_like_font(bytes: &[u8]) -> bool {
    matches!(
        bytes.get(..4),
        Some([0, 1, 0, 0] | b"true" | b"OTTO" | b"typ1")
    )
}

/// Reads the OS UI font (a few MB, so call it off the UI thread). `None` on Linux or when
/// no candidate can be read.
pub fn load_system() -> Option<SystemFont> {
    for (regular, semibold) in candidates() {
        let Ok(bytes) = std::fs::read(&regular) else {
            continue;
        };
        if !looks_like_font(&bytes) {
            tracing::warn!("fonts: {} isn't a font file", regular.display());
            continue;
        }
        let bytes = Arc::new(bytes);
        let variable = FontData::from_blob(bytes.clone(), 0)
            .variation_axes()
            .iter()
            .any(|a| a.tag.to_be_bytes() == *b"wght");
        let semibold = semibold
            .and_then(|p| std::fs::read(p).ok())
            .filter(|b| looks_like_font(b))
            .map(Arc::new);
        return Some(SystemFont {
            name: regular
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            regular: bytes,
            semibold,
            variable,
        });
    }
    None
}

/// Starts [`load_system`] on a worker; the receiver gets the font (or `None`) once.
/// `wake` is called when it's done so the UI picks it up next frame.
pub fn load_system_async(wake: impl FnOnce() + Send + 'static) -> Receiver<Option<SystemFont>> {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("system-font".into())
        .spawn(move || {
            let font = load_system();
            match &font {
                Some(f) => tracing::info!("fonts: using the system UI font {}", f.name),
                None => tracing::info!("fonts: no system UI font, using Inter"),
            }
            let _ = tx.send(font);
            wake();
        });
    if let Err(e) = spawned {
        tracing::warn!("fonts: can't start the loader thread: {e}");
    }
    rx
}

/// Installs `defs` (egui rebuilds its atlas on the next frame).
pub fn install(ctx: &egui::Context, defs: FontDefinitions) {
    ctx.set_fonts(defs);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fonts_are_variable_with_a_weight_axis() {
        for bytes in [INTER, JETBRAINS_MONO] {
            assert!(looks_like_font(bytes));
            let axes = FontData::from_static(bytes).variation_axes();
            assert!(axes.iter().any(|a| a.tag.to_be_bytes() == *b"wght"));
        }
    }

    #[test]
    fn bundled_families_put_our_fonts_first() {
        let defs = bundled();
        assert_eq!(defs.families[&FontFamily::Proportional][0], "Inter");
        assert_eq!(defs.families[&FontFamily::Monospace][0], "JetBrainsMono");
        assert_eq!(
            defs.families[&FontFamily::Name(SEMIBOLD.into())][0],
            "Inter-SemiBold"
        );
        // egui's fonts stay as fallbacks.
        assert!(defs.families[&FontFamily::Proportional].len() > 1);
    }

    #[test]
    fn non_fonts_are_rejected() {
        assert!(!looks_like_font(b""));
        assert!(!looks_like_font(b"{\"json\": true}"));
        assert!(looks_like_font(&[0, 1, 0, 0, 9]));
    }

    #[test]
    fn system_font_goes_first_when_present() {
        let font = SystemFont {
            name: "test.ttf".into(),
            regular: Arc::new(INTER.to_vec()),
            semibold: None,
            variable: true,
        };
        let defs = with_system(&font);
        assert_eq!(defs.families[&FontFamily::Proportional][0], "system-ui");
        assert_eq!(defs.families[&FontFamily::Proportional][1], "Inter");
        assert_eq!(
            defs.families[&FontFamily::Name(SEMIBOLD.into())][0],
            "system-ui-semibold"
        );
    }
}
