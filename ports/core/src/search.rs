//! Fuzzy subsequence search ranked by text score, then usage (port of `EmojiSearch.swift`).

use crate::catalog::{Emoji, Kind};
use crate::settings::{CustomAlias, Kinds};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

const BASE: f64 = 10.0;
const EXACT_ALIAS: f64 = 100.0;
const PREFIX: f64 = 30.0;
const WORD_BOUNDARY: f64 = 15.0;
const CONSECUTIVE: f64 = 5.0;
const GAP: f64 = 1.0;
const ALIAS_WEIGHT: f64 = 2.0;
const DESCRIPTION_WEIGHT: f64 = 1.0;
const TAG_WEIGHT: f64 = 0.0;
/// Taken off symbols and kaomoji, so emoji lead unless the match is much better.
const NON_EMOJI_PENALTY: f64 = 25.0;
/// Max usage bonus = 2.5, below one consecutive-character bonus.
const FRECENCY_CAP: f64 = 10.0;
const FRECENCY_FACTOR: f64 = 0.25;

#[derive(PartialEq, Clone, Copy)]
enum FieldKind {
    Alias,
    Description,
    /// Tags and keywords: matched contiguously only.
    Tag,
}

struct Field {
    chars: Vec<char>,
    kind: FieldKind,
}

impl Field {
    fn weight(&self) -> f64 {
        match self.kind {
            FieldKind::Alias => ALIAS_WEIGHT,
            FieldKind::Description => DESCRIPTION_WEIGHT,
            FieldKind::Tag => TAG_WEIGHT,
        }
    }
}

/// Read-only search data, built once.
pub struct CatalogIndex {
    pub emojis: Vec<Rc<Emoji>>,
    fields: Vec<Vec<Field>>,
    /// Folded alias → row. Aliases are globally unique; the first in catalog order wins.
    exact: HashMap<String, usize>,
    glyphs: HashMap<String, usize>,
}

impl CatalogIndex {
    pub fn new(catalog: Vec<Emoji>) -> Self {
        let mut exact = HashMap::new();
        let mut glyphs = HashMap::new();
        let mut fields = Vec::with_capacity(catalog.len());
        for (i, e) in catalog.iter().enumerate() {
            glyphs.entry(e.emoji.clone()).or_insert(i);
            for alias in &e.aliases {
                exact.entry(fold(alias)).or_insert(i);
            }
            // Highest weight first, so dedup keeps the best one.
            let texts = (e.aliases.iter().map(|t| (t, FieldKind::Alias)))
                .chain([(&e.description, FieldKind::Description)])
                .chain(e.tags.iter().chain(&e.keywords).map(|t| (t, FieldKind::Tag)));
            let mut seen = HashSet::new();
            let row = texts.filter_map(|(text, kind)| {
                let folded = fold(text);
                let chars = folded.chars().collect();
                seen.insert(folded).then_some(Field { chars, kind })
            });
            fields.push(row.collect());
        }
        let emojis = catalog
            .into_iter()
            .map(|mut e| {
                // They only live folded in `fields` from here on.
                e.keywords = Vec::new();
                Rc::new(e)
            })
            .collect();
        Self { emojis, fields, exact, glyphs }
    }

    pub fn by_glyph(&self, glyph: &str) -> Option<&Rc<Emoji>> {
        self.glyphs.get(glyph).map(|&i| &self.emojis[i])
    }
}

/// Case- and accent-insensitive form of fields and queries ("Cười" → "cuoi", "cœur" → "coeur").
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(text.len());
    for c in text.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase) {
        match c {
            'đ' => out.push('d'),
            'œ' => out.push_str("oe"),
            c if !is_combining_mark(c) => out.push(c),
            _ => {}
        }
    }
    out
}

/// Search over the catalog and the user's custom aliases. A change of aliases builds a new one over
/// the same index.
pub struct Search {
    index: Rc<CatalogIndex>,
    /// One folded alias field per custom alias, with its result slot: a row of the index, or
    /// `index.emojis.len()` + a position in `synthesized`.
    custom_fields: Vec<(Field, usize)>,
    synthesized: Vec<Rc<Emoji>>,
    custom_exact: HashMap<String, usize>,
}

impl Search {
    pub fn new(index: Rc<CatalogIndex>, aliases: &[CustomAlias]) -> Self {
        let mut search =
            Self { index, custom_fields: Vec::new(), synthesized: Vec::new(), custom_exact: HashMap::new() };
        let mut slots: HashMap<&str, usize> = HashMap::new();
        for custom in aliases {
            let key = fold(&custom.alias);
            if search.custom_exact.contains_key(&key) {
                continue;
            }
            // Aliases sharing a text share its slot, so the text is listed once.
            let known = slots.get(custom.text.as_str()).or_else(|| search.index.glyphs.get(&custom.text));
            let slot = known.copied().unwrap_or_else(|| {
                search.synthesized.push(Rc::new(Emoji {
                    emoji: custom.text.clone(),
                    description: custom.alias.clone(),
                    category: "Custom".into(),
                    aliases: vec![custom.alias.clone()],
                    tags: vec![],
                    keywords: vec![],
                    version: 0.0,
                    skin_tones: false,
                    skin_tones_version: 0.0,
                    kind: Kind::Emoji,
                }));
                search.index.emojis.len() + search.synthesized.len() - 1
            });
            slots.insert(&custom.text, slot);
            let field = Field { chars: key.chars().collect(), kind: FieldKind::Alias };
            search.custom_fields.push((field, slot));
            search.custom_exact.insert(key, slot);
        }
        search
    }

    fn at(&self, slot: usize) -> &Rc<Emoji> {
        let catalog = &self.index.emojis;
        catalog.get(slot).unwrap_or_else(|| &self.synthesized[slot - catalog.len()])
    }

    /// Matches, best first; an empty query returns the catalog. Rows of a kind outside `kinds` are
    /// skipped, unless a custom alias points at them.
    pub fn search(&self, query: &str, kinds: Kinds, frecency: impl Fn(&str) -> f64) -> Vec<Rc<Emoji>> {
        let q: Vec<char> = fold(query.trim()).chars().collect();
        if q.is_empty() {
            return self.index.emojis.clone();
        }

        let mut custom_scores: HashMap<usize, f64> = HashMap::new();
        for (field, slot) in &self.custom_fields {
            if let Some(s) = score(&q, field) {
                let best = custom_scores.entry(*slot).or_insert(s);
                *best = best.max(s);
            }
        }

        // (slot, score, matched best through a custom alias)
        let mut hits: Vec<(usize, f64, bool)> = Vec::new();
        for slot in 0..self.index.emojis.len() + self.synthesized.len() {
            let custom = custom_scores.get(&slot).copied();
            let kind = self.at(slot).kind;
            let fields = self.index.fields.get(slot).filter(|_| kinds.contains(kind));
            let catalog = fields
                .and_then(|f| f.iter().filter_map(|f| score(&q, f)).reduce(f64::max))
                .map(|s| if kind == Kind::Emoji { s } else { s - NON_EMOJI_PENALTY });
            let Some(best) = [custom, catalog].into_iter().flatten().reduce(f64::max) else { continue };
            let bonus = frecency(&self.at(slot).emoji).clamp(0.0, FRECENCY_CAP) * FRECENCY_FACTOR;
            hits.push((slot, best + bonus, custom == Some(best)));
        }
        // Equal scores: custom matches first, then catalog order (the sort is stable).
        hits.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.2.cmp(&a.2)));
        hits.into_iter().map(|(slot, ..)| self.at(slot).clone()).collect()
    }

    /// The row whose alias is exactly `query`. Custom aliases win and always match.
    pub fn exact(&self, query: &str, kinds: Kinds) -> Option<Rc<Emoji>> {
        let key = fold(query);
        if let Some(&slot) = self.custom_exact.get(&key) {
            return Some(self.at(slot).clone());
        }
        let row = &self.index.emojis[*self.index.exact.get(&key)?];
        kinds.contains(row.kind).then(|| row.clone())
    }
}

/// Best subsequence score of `q` in `field` over every start position. A start inside a word, and
/// any start in a tag, counts only when the whole query follows contiguously, so scattered letters
/// don't match (`yeet` must not find "lady_beetle").
fn score(q: &[char], field: &Field) -> Option<f64> {
    let f = &field.chars[..];
    if q.len() > f.len() {
        return None;
    }
    if field.kind == FieldKind::Alias && f == q {
        return Some(EXACT_ALIAS + BASE + field.weight());
    }
    let mut best: Option<f64> = None;
    for start in (0..f.len()).filter(|&i| f[i] == q[0]) {
        let at_boundary = start == 0 || is_separator(f[start - 1]);
        if (!at_boundary || field.kind == FieldKind::Tag) && !f[start..].starts_with(q) {
            continue;
        }
        let Some(s) = match_score(q, f, start) else { break }; // later starts cannot match either
        best = Some(best.map_or(s, |b| b.max(s)));
    }
    let prefix = if f.starts_with(q) { PREFIX } else { 0.0 };
    best.map(|b| b + prefix + field.weight())
}

/// Greedy forward match of `q` in `f` from `start`.
fn match_score(q: &[char], f: &[char], start: usize) -> Option<f64> {
    let mut score = BASE;
    if start == 0 || is_separator(f[start - 1]) {
        score += WORD_BOUNDARY;
    }
    let mut last = start;
    let mut rest = q[1..].iter().peekable();
    for (i, c) in f.iter().enumerate().skip(start + 1) {
        let Some(&&next) = rest.peek() else { break };
        if *c == next {
            score += if i == last + 1 { CONSECUTIVE } else { -GAP * (i - last - 1) as f64 };
            last = i;
            rest.next();
        }
    }
    rest.peek().is_none().then_some(score)
}

fn is_separator(c: char) -> bool {
    matches!(c, '_' | '-' | ' ')
}

#[cfg(test)]
pub(crate) fn row(glyph: &str, description: &str, aliases: &[&str], keywords: &[&str], kind: Kind) -> Emoji {
    let strings = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
    Emoji {
        emoji: glyph.into(),
        description: description.into(),
        category: "Test".into(),
        aliases: strings(aliases),
        tags: vec![],
        keywords: strings(keywords),
        version: 0.0,
        skin_tones: false,
        skin_tones_version: 0.0,
        kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emoji(glyph: &str, description: &str, aliases: &[&str], keywords: &[&str]) -> Emoji {
        row(glyph, description, aliases, keywords, Kind::Emoji)
    }

    fn alias(alias: &str, text: &str) -> CustomAlias {
        CustomAlias { alias: alias.into(), text: text.into() }
    }

    fn search(catalog: Vec<Emoji>, aliases: &[CustomAlias]) -> Search {
        Search::new(Rc::new(CatalogIndex::new(catalog)), aliases)
    }

    fn glyphs(s: &Search, query: &str) -> Vec<String> {
        s.search(query, Kinds::ALL, |_| 0.0).iter().map(|e| e.emoji.clone()).collect()
    }

    #[test]
    fn prefix_outranks_subsequence() {
        let s = search(
            vec![
                emoji("😭", "loudly crying face", &["sob_and_mild"], &[]),
                emoji("😄", "grinning face", &["smile"], &[]),
            ],
            &[],
        );
        assert_eq!(glyphs(&s, "smi"), ["😄", "😭"]);
    }

    #[test]
    fn frecency_breaks_ties() {
        let s = search(
            vec![
                emoji("❤️", "red heart", &["red_heart"], &[]),
                emoji("💙", "blue heart", &["blue_heart"], &[]),
            ],
            &[],
        );
        let hits = s.search("heart", Kinds::ALL, |e| if e == "💙" { 3.0 } else { 0.0 });
        assert_eq!(hits[0].emoji, "💙");
    }

    #[test]
    fn accents_are_folded() {
        assert_eq!(fold("Cười đồng hồ CŒUR Ñandú"), "cuoi dong ho coeur nandu");
        let s = search(
            vec![
                emoji("😢", "crying face", &["cry"], &["khóc"]),
                emoji("😆", "grinning squinting face", &["laughing"], &["cười"]),
                emoji("🕰️", "mantelpiece clock", &["mantelpiece_clock"], &["đồng hồ"]),
            ],
            &[],
        );
        assert_eq!(glyphs(&s, "cuoi"), ["😆"]);
        assert_eq!(glyphs(&s, "Cười"), ["😆"]);
        assert_eq!(glyphs(&s, "dong ho"), ["🕰️"]);
    }

    #[test]
    fn scattered_letters_do_not_match() {
        let s = search(vec![emoji("🐞", "lady beetle", &["lady_beetle"], &["ladybird"])], &[]);
        assert!(glyphs(&s, "yeet").is_empty());
        assert_eq!(glyphs(&s, "eetle"), ["🐞"]);
        assert!(glyphs(&s, "lbd").is_empty());
        assert_eq!(glyphs(&s, "ladybi"), ["🐞"]);
    }

    #[test]
    fn disabled_kind_is_hidden_except_through_a_custom_alias() {
        let catalog = || {
            vec![
                emoji("🐱", "cat face", &["cat"], &[]),
                row("⌘", "place of interest sign", &["cmd"], &[], Kind::Symbol),
            ]
        };
        let only_emoji = Kinds { emoji: true, symbols: false, kaomoji: false };
        let plain = search(catalog(), &[]);
        assert_eq!(glyphs(&plain, "cmd"), ["⌘"]);
        assert!(plain.search("cmd", only_emoji, |_| 0.0).is_empty());
        assert!(plain.exact("cmd", only_emoji).is_none());
        let custom = search(catalog(), &[alias("cmd", "⌘")]);
        assert_eq!(custom.search("cmd", only_emoji, |_| 0.0)[0].emoji, "⌘");
        assert_eq!(custom.exact("cmd", only_emoji).unwrap().emoji, "⌘");
    }

    #[test]
    fn custom_alias_wins() {
        let s = search(
            vec![emoji("🐱", "cat face", &["cat"], &[])],
            &[alias("cat", "🐈"), alias("shrug", r"¯\_(ツ)_/¯")],
        );
        assert_eq!(s.exact("cat", Kinds::ALL).unwrap().emoji, "🐈");
        assert_eq!(s.exact("shrug", Kinds::ALL).unwrap().emoji, r"¯\_(ツ)_/¯");
        assert_eq!(glyphs(&s, "cat"), ["🐈", "🐱"]);
    }

    #[test]
    fn bundled_data_in_four_languages() {
        let s = search(crate::catalog::load(17.0), &[]);
        assert_eq!(s.exact("smile", Kinds::ALL).unwrap().emoji, "😄");
        assert_eq!(s.exact("cmd", Kinds::ALL).unwrap().emoji, "⌘");
        for (query, expected) in [("heart", "❤️"), ("cuoi", "😀"), ("coeur", "❤️"), ("corazon", "❤️")]
        {
            assert!(glyphs(&s, query).iter().any(|g| g == expected), "{query}");
        }
    }
}
