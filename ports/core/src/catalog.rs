//! The bundled emoji, symbols and kaomoji (port of `Emoji.swift`).

use crate::settings::SkinTone;
use serde::Deserialize;

/// Which file a row came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Emoji,
    Symbol,
    Kaomoji,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Emoji, Kind::Symbol, Kind::Kaomoji];

    pub fn title(self) -> &'static str {
        match self {
            Kind::Emoji => "Emoji",
            Kind::Symbol => "Symbols",
            Kind::Kaomoji => "Kaomoji",
        }
    }

    /// Grid width: kaomoji are wide text cells.
    pub fn columns(self) -> usize {
        match self {
            Kind::Emoji | Kind::Symbol => 9,
            Kind::Kaomoji => 3,
        }
    }
}

/// One row of `emoji.json`, `symbols.json` or `kaomoji.json`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Emoji {
    pub emoji: String,
    pub description: String,
    pub category: String,
    pub aliases: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Vietnamese, French and Spanish labels and tags.
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Emoji version the glyph first appeared in.
    #[serde(default)]
    pub version: f64,
    #[serde(default)]
    pub skin_tones: bool,
    /// Emoji version of the toned forms, only when newer than `version`.
    #[serde(default)]
    pub skin_tones_version: f64,
    #[serde(skip, default = "default_kind")]
    pub kind: Kind,
}

fn default_kind() -> Kind {
    Kind::Emoji
}

impl Emoji {
    /// The glyph with `tone` applied: the modifier goes after every modifier base and replaces the
    /// U+FE0F that follows it (✌️ → ✌🏽, 🧑‍🤝‍🧑 → 🧑🏽‍🤝‍🧑🏽).
    pub fn toned(&self, tone: SkinTone) -> String {
        let Some(modifier) = tone.modifier().filter(|_| self.skin_tones) else {
            return self.emoji.clone();
        };
        let is_sequence = self.emoji.chars().count() > 1;
        let mut out = String::with_capacity(self.emoji.len() + 8);
        let mut after_base = false;
        for c in self.emoji.chars() {
            if after_base && c == '\u{FE0F}' {
                after_base = false;
                continue;
            }
            out.push(c);
            // 🤝 takes a tone on its own, never inside a sequence.
            after_base = is_modifier_base(c) && !(c == '\u{1F91D}' && is_sequence);
            if after_base {
                out.push(modifier);
            }
        }
        out
    }
}

/// Unicode `Emoji_Modifier_Base` ranges (Unicode 17 adds none outside them).
#[rustfmt::skip]
const MODIFIER_BASES: &[(u32, u32)] = &[
    (0x261D, 0x261D), (0x26F9, 0x26F9), (0x270A, 0x270D), (0x1F385, 0x1F385), (0x1F3C2, 0x1F3C4),
    (0x1F3C7, 0x1F3C7), (0x1F3CA, 0x1F3CC), (0x1F442, 0x1F443), (0x1F446, 0x1F450),
    (0x1F466, 0x1F478), (0x1F47C, 0x1F47C), (0x1F481, 0x1F483), (0x1F485, 0x1F487),
    (0x1F48F, 0x1F48F), (0x1F491, 0x1F491), (0x1F4AA, 0x1F4AA), (0x1F574, 0x1F575),
    (0x1F57A, 0x1F57A), (0x1F590, 0x1F590), (0x1F595, 0x1F596), (0x1F645, 0x1F647),
    (0x1F64B, 0x1F64F), (0x1F6A3, 0x1F6A3), (0x1F6B4, 0x1F6B6), (0x1F6C0, 0x1F6C0),
    (0x1F6CC, 0x1F6CC), (0x1F90C, 0x1F90C), (0x1F90F, 0x1F90F), (0x1F918, 0x1F91F),
    (0x1F926, 0x1F926), (0x1F930, 0x1F939), (0x1F93C, 0x1F93E), (0x1F977, 0x1F977),
    (0x1F9B5, 0x1F9B6), (0x1F9B8, 0x1F9B9), (0x1F9BB, 0x1F9BB), (0x1F9CD, 0x1F9CF),
    (0x1F9D1, 0x1F9DD), (0x1FAC3, 0x1FAC5), (0x1FAF0, 0x1FAF8),
];

fn is_modifier_base(c: char) -> bool {
    let c = c as u32;
    MODIFIER_BASES.iter().any(|&(lo, hi)| (lo..=hi).contains(&c))
}

/// Newest Emoji version in the bundled data.
pub const LATEST_VERSION: f64 = 17.0;

/// One new character per Emoji version, newest first. A port asks the system font which of them it
/// can draw, and hides the emoji of newer versions (macOS decides from the OS version instead).
pub const VERSION_PROBES: &[(f64, char)] = &[
    (17.0, '\u{1FAEA}'),
    (16.0, '\u{1FAE9}'),
    (15.0, '\u{1FAE8}'),
    (14.0, '\u{1FAE0}'),
    (13.0, '\u{1F972}'),
    (12.0, '\u{1F971}'),
    (11.0, '\u{1F970}'),
];

/// Newest Emoji version the font behind `can_draw` supports; everything when it draws no probe
/// (no emoji font: hiding rows would not help).
pub fn max_version(can_draw: impl Fn(char) -> bool) -> f64 {
    VERSION_PROBES.iter().find(|&&(_, c)| can_draw(c)).map_or(LATEST_VERSION, |&(v, _)| v)
}

const EMOJI_JSON: &str = include_str!("../../../FastMoji/Resources/emoji.json");
const SYMBOLS_JSON: &str = include_str!("../../../FastMoji/Resources/symbols.json");
const KAOMOJI_JSON: &str = include_str!("../../../FastMoji/Resources/kaomoji.json");

/// Emoji, then symbols, then kaomoji, in file order. Emoji newer than `max_version` are dropped;
/// rows whose toned forms are newer lose `skin_tones`.
pub fn load(max_version: f64) -> Vec<Emoji> {
    let parse = |json: &str, kind: Kind| -> Vec<Emoji> {
        // The files are embedded and covered by tests: a failure here is a build problem.
        let mut rows: Vec<Emoji> = serde_json::from_str(json).expect("bundled data is valid");
        rows.iter_mut().for_each(|r| r.kind = kind);
        rows
    };
    let mut rows = parse(EMOJI_JSON, Kind::Emoji);
    rows.retain(|e| e.version <= max_version);
    for e in &mut rows {
        e.skin_tones &= e.skin_tones_version <= max_version;
    }
    rows.extend(parse(SYMBOLS_JSON, Kind::Symbol));
    rows.extend(parse(KAOMOJI_JSON, Kind::Kaomoji));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn find(glyph: &str) -> Emoji {
        load(17.0).into_iter().find(|e| e.emoji == glyph).unwrap()
    }

    #[test]
    fn tones() {
        assert_eq!(find("✌️").toned(SkinTone::Medium), "✌🏽");
        assert_eq!(find("🧑‍🤝‍🧑").toned(SkinTone::Medium), "🧑🏽‍🤝‍🧑🏽");
        assert_eq!(find("👋").toned(SkinTone::None), "👋");
        assert_eq!(find("😀").toned(SkinTone::Dark), "😀");
    }

    #[test]
    fn every_row_with_skin_tones_changes_when_toned() {
        for e in load(17.0).iter().filter(|e| e.skin_tones) {
            assert_ne!(e.toned(SkinTone::Dark), e.emoji, "{}", e.description);
        }
    }

    #[test]
    fn newer_versions_are_dropped() {
        let all = load(17.0);
        let old = load(15.0);
        assert!(all.iter().any(|e| e.version > 15.0));
        assert!(old.iter().all(|e| e.version <= 15.0));
        assert!(old.iter().any(|e| e.emoji == "👯" && !e.skin_tones));
    }

    #[test]
    fn glyphs_are_unique_and_all_files_load() {
        let all = load(17.0);
        for kind in Kind::ALL {
            assert!(all.iter().any(|e| e.kind == kind));
        }
        let unique: HashSet<_> = all.iter().map(|e| &e.emoji).collect();
        assert_eq!(unique.len(), all.len());
    }

    #[test]
    fn probes_pick_the_newest_drawable_version() {
        assert_eq!(max_version(|_| true), 17.0);
        assert_eq!(max_version(|c| c <= '\u{1FAE8}'), 15.0);
        assert_eq!(max_version(|_| false), LATEST_VERSION);
        // Each probe is a real emoji of its version.
        let all = load(17.0);
        for (version, c) in VERSION_PROBES {
            let row = all.iter().find(|e| e.emoji == c.to_string()).unwrap();
            assert_eq!(row.version, *version, "{c}");
        }
    }
}
