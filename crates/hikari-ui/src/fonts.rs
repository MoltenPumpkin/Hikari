//! The bundled fonts (both SIL Open Font License) and their glyph metrics.
//!
//! iced draws text, but HUD micro-labels need letter-spacing, which it does not
//! offer. Labels are therefore laid out one character at a time using advance
//! widths read from the font files here.

use iced::Font;
use iced::font::{Family, Weight};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// `(family, weight, bytes)` for every bundled face.
pub const BUNDLED: &[(&str, Weight, &[u8])] = &[
    ("Jost*", Weight::Light, include_bytes!("../assets/fonts/Jost-300-Light.ttf")),
    ("Jost*", Weight::Normal, include_bytes!("../assets/fonts/Jost-400-Book.ttf")),
    ("Jost*", Weight::Medium, include_bytes!("../assets/fonts/Jost-500-Medium.ttf")),
    ("JetBrains Mono", Weight::ExtraLight, include_bytes!("../assets/fonts/JetBrainsMono-ExtraLight.ttf")),
    ("JetBrains Mono", Weight::Light, include_bytes!("../assets/fonts/JetBrainsMono-Light.ttf")),
    ("JetBrains Mono", Weight::Normal, include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf")),
];

/// Font family names must be `'static` in iced. Theme fonts are only known at
/// run time, so each distinct name is leaked once (a handful at most).
pub fn family(name: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut names = NAMES.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(n) = names.get(name) {
        return n;
    }
    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.insert(name.to_string(), leaked);
    leaked
}

pub fn font(name: &str, weight: Weight) -> Font {
    Font { family: Family::Name(family(name)), weight, ..Font::DEFAULT }
}

struct Face {
    family: &'static str,
    weight: Weight,
    face: ttf_parser::Face<'static>,
}

fn faces() -> &'static [Face] {
    static FACES: OnceLock<Vec<Face>> = OnceLock::new();
    FACES.get_or_init(|| {
        BUNDLED
            .iter()
            .filter_map(|(family, weight, bytes)| {
                ttf_parser::Face::parse(bytes, 0).ok().map(|face| Face { family, weight: *weight, face })
            })
            .collect()
    })
}

/// Horizontal advance of `ch` in em units for the named family. Fonts that are
/// not bundled fall back to a typical width.
pub fn advance_em(family: &str, weight: Weight, ch: char) -> f32 {
    let candidates: Vec<&Face> = faces().iter().filter(|f| f.family == family).collect();
    let face = candidates.iter().find(|f| f.weight == weight).or_else(|| candidates.first());
    let Some(face) = face else { return if ch == ' ' { 0.28 } else { 0.58 } };
    let face = &face.face;
    let upem = face.units_per_em() as f32;
    face.glyph_index(ch).and_then(|g| face.glyph_hor_advance(g)).map(|a| a as f32 / upem).unwrap_or(0.55)
}

/// Width of `text` at `size` with `tracking` (extra space per character, in em).
pub fn width(family: &str, weight: Weight, text: &str, size: f32, tracking: f32) -> f32 {
    let n = text.chars().count();
    if n == 0 {
        return 0.0;
    }
    let glyphs: f32 = text.chars().map(|c| advance_em(family, weight, c)).sum();
    (glyphs + tracking * (n - 1) as f32) * size
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_faces_parse() {
        assert_eq!(faces().len(), BUNDLED.len());
    }

    #[test]
    fn mono_digits_are_tabular() {
        let w0 = advance_em("JetBrains Mono", Weight::ExtraLight, '0');
        for d in '1'..='9' {
            assert_eq!(advance_em("JetBrains Mono", Weight::ExtraLight, d), w0);
        }
        assert!((w0 - 0.6).abs() < 0.01);
    }

    #[test]
    fn widths_add_up() {
        let one = width("Jost*", Weight::Medium, "H", 10.0, 0.3);
        let two = width("Jost*", Weight::Medium, "HH", 10.0, 0.3);
        assert!((two - (2.0 * one + 3.0)).abs() < 1e-4);
        assert!(width("Unknown Sans", Weight::Normal, "abc", 10.0, 0.0) > 0.0);
    }

    #[test]
    fn family_names_are_interned() {
        assert!(std::ptr::eq(family("Inter"), family("Inter")));
    }
}
