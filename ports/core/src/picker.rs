//! Query, sections and keyboard selection of the picker (port of `EmojiPickerModel.swift`).

use crate::catalog::{Emoji, Kind};
use crate::history::History;
use crate::search::{CatalogIndex, Search};
use crate::settings::{unix_now, CustomAlias, Kinds};
use std::rc::Rc;

pub const FREQUENT_COUNT: usize = 18;
pub const FREQUENT_TITLE: &str = "Frequently Used";

#[derive(Clone, Debug)]
pub struct Section {
    pub title: String,
    pub kind: Kind,
    /// Never empty.
    pub emojis: Vec<Rc<Emoji>>,
}

impl Section {
    pub fn columns(&self) -> usize {
        self.kind.columns()
    }

    pub fn rows(&self) -> usize {
        self.emojis.len().div_ceil(self.columns())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub section: usize,
    pub index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

pub struct Picker {
    index: Rc<CatalogIndex>,
    search: Search,
    pub history: History,
    kinds: Kinds,
    /// Category sections of every kind, in catalog order.
    categories: Vec<Section>,
    query: String,
    tab: Kind,
    sections: Vec<Section>,
    selection: Option<Selection>,
    has_moved: bool,
}

impl Picker {
    pub fn new(catalog: Vec<Emoji>, history: History, kinds: Kinds, aliases: &[CustomAlias]) -> Self {
        let index = Rc::new(CatalogIndex::new(catalog));
        let mut categories: Vec<Section> = Vec::new();
        for emoji in &index.emojis {
            let known = categories.iter_mut().find(|s| s.kind == emoji.kind && s.title == emoji.category);
            match known {
                Some(section) => section.emojis.push(emoji.clone()),
                None => categories.push(Section {
                    title: emoji.category.clone(),
                    kind: emoji.kind,
                    emojis: vec![emoji.clone()],
                }),
            }
        }
        let mut picker = Self {
            search: Search::new(index.clone(), aliases),
            index,
            history,
            kinds,
            categories,
            query: String::new(),
            tab: Kind::Emoji,
            sections: vec![],
            selection: None,
            has_moved: false,
        };
        picker.set_kinds(kinds);
        picker
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn tab(&self) -> Kind {
        self.tab
    }

    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    /// True once the user moved the selection since the last query change or reset.
    pub fn has_moved(&self) -> bool {
        self.has_moved
    }

    pub fn selected(&self) -> Option<&Rc<Emoji>> {
        self.selection.map(|s| &self.sections[s.section].emojis[s.index])
    }

    pub fn enabled_tabs(&self) -> Vec<Kind> {
        Kind::ALL.into_iter().filter(|k| self.kinds.contains(*k)).collect()
    }

    /// The row whose alias is exactly `query`.
    pub fn exact(&self, query: &str) -> Option<Rc<Emoji>> {
        self.search.exact(query, self.kinds)
    }

    /// Setting the same query again keeps the user's selection.
    pub fn set_query(&mut self, query: &str) {
        if query != self.query {
            self.query = query.to_owned();
            self.rebuild();
        }
    }

    /// A disabled tab is replaced by the first enabled one.
    pub fn set_tab(&mut self, tab: Kind) {
        let tab = self.clamped(tab);
        if tab != self.tab {
            self.tab = tab;
            self.rebuild();
        }
    }

    /// The next (or previous) enabled tab, wrapping around.
    pub fn cycle_tab(&mut self, backwards: bool) {
        let tabs = self.enabled_tabs();
        if let Some(i) = tabs.iter().position(|t| *t == self.tab) {
            let step = if backwards { tabs.len() - 1 } else { 1 };
            self.set_tab(tabs[(i + step) % tabs.len()]);
        }
    }

    pub fn set_kinds(&mut self, kinds: Kinds) {
        self.kinds = kinds;
        self.tab = self.clamped(self.tab);
        self.rebuild();
    }

    pub fn set_aliases(&mut self, aliases: &[CustomAlias]) {
        self.search = Search::new(self.index.clone(), aliases);
        self.rebuild();
    }

    /// Clears the query and refreshes "Frequently Used": call each time the picker opens.
    pub fn reset(&mut self) {
        self.query.clear();
        self.rebuild();
    }

    pub fn move_selection(&mut self, direction: Direction) {
        self.has_moved = true;
        let Some(Selection { section, index }) = self.selection else { return };
        let current = &self.sections[section];
        let (columns, count) = (current.columns(), current.emojis.len());
        let (row, column) = (index / columns, index % columns);
        let next = self.sections.get(section + 1);
        let previous = section.checked_sub(1).map(|i| &self.sections[i]);
        let at = |section, index| Some(Selection { section, index });

        let target = match direction {
            Direction::Right if index + 1 < count => at(section, index + 1),
            Direction::Right => next.and_then(|_| at(section + 1, 0)),
            Direction::Left if index > 0 => at(section, index - 1),
            Direction::Left => previous.and_then(|p| at(section - 1, p.emojis.len() - 1)),
            Direction::Down if row + 1 < current.rows() => at(section, (index + columns).min(count - 1)),
            // Clamp to the target's width (a 9-column row can land on a 3-column one).
            Direction::Down => {
                next.and_then(|n| at(section + 1, column.min(n.columns() - 1).min(n.emojis.len() - 1)))
            }
            Direction::Up if row > 0 => at(section, index - columns),
            Direction::Up => previous.and_then(|p| {
                let last_row = (p.rows() - 1) * p.columns();
                at(section - 1, (last_row + column.min(p.columns() - 1)).min(p.emojis.len() - 1))
            }),
        };
        self.selection = target.or(self.selection);
    }

    /// Selects a cell; out-of-range positions are ignored. Counts as a user move.
    pub fn select(&mut self, selection: Selection) {
        if self.sections.get(selection.section).is_some_and(|s| selection.index < s.emojis.len()) {
            self.selection = Some(selection);
            self.has_moved = true;
        }
    }

    fn clamped(&self, tab: Kind) -> Kind {
        if self.kinds.contains(tab) {
            tab
        } else {
            self.enabled_tabs().first().copied().unwrap_or(tab)
        }
    }

    fn rebuild(&mut self) {
        let now = unix_now();
        self.sections = if self.query.trim().is_empty() {
            self.browse_sections(now)
        } else {
            let hits = self.search.search(&self.query, self.kinds, |e| self.history.score(e, now));
            group_by_kind(hits)
        };
        self.selection = (!self.sections.is_empty()).then_some(Selection { section: 0, index: 0 });
        self.has_moved = false;
    }

    fn browse_sections(&self, now: f64) -> Vec<Section> {
        // Rank the whole history, then keep this tab's kind, so other kinds never take its slots.
        let frequent: Vec<_> = (self.history.ranked(now).into_iter())
            .filter_map(|glyph| self.index.by_glyph(glyph))
            .filter(|e| e.kind == self.tab)
            .take(FREQUENT_COUNT)
            .cloned()
            .collect();
        let mut sections = Vec::new();
        if !frequent.is_empty() {
            sections.push(Section { title: FREQUENT_TITLE.into(), kind: self.tab, emojis: frequent });
        }
        sections.extend(self.categories.iter().filter(|s| s.kind == self.tab).cloned());
        sections
    }
}

/// One section per kind, the kind of the best hit first; each keeps the ranked order.
fn group_by_kind(hits: Vec<Rc<Emoji>>) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    for hit in hits {
        match sections.iter_mut().find(|s| s.kind == hit.kind) {
            Some(section) => section.emojis.push(hit),
            None => {
                sections.push(Section { title: hit.kind.title().into(), kind: hit.kind, emojis: vec![hit] })
            }
        }
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::row;

    /// Results for "foo": a 9-column emoji section, then a 3-column kaomoji one.
    fn search_picker(emoji: usize, kaomoji: usize) -> Picker {
        let make = |n: usize, prefix: &str, kind: Kind| -> Vec<Emoji> {
            (0..n)
                .map(|i| {
                    row(
                        &format!("{prefix}{i}"),
                        &format!("foo {i}"),
                        &[&format!("foo_{prefix}{i}")],
                        &[],
                        kind,
                    )
                })
                .collect()
        };
        let catalog = [make(emoji, "e", Kind::Emoji), make(kaomoji, "k", Kind::Kaomoji)].concat();
        let mut picker = Picker::new(catalog, History::default(), Kinds::ALL, &[]);
        picker.set_query("foo");
        assert_eq!(picker.sections.iter().map(|s| s.emojis.len()).collect::<Vec<_>>(), [emoji, kaomoji]);
        picker
    }

    fn moved(picker: &mut Picker, from: (usize, usize), direction: Direction) -> (usize, usize) {
        picker.select(Selection { section: from.0, index: from.1 });
        picker.move_selection(direction);
        let s = picker.selection().unwrap();
        (s.section, s.index)
    }

    #[test]
    fn moves_between_nine_and_three_columns() {
        // 22 emoji: the last row holds 18...21.
        let mut p = search_picker(22, 4);
        assert_eq!(moved(&mut p, (0, 21), Direction::Down), (1, 2));
        assert_eq!(moved(&mut p, (1, 1), Direction::Up), (0, 19));
        assert_eq!(moved(&mut p, (0, 21), Direction::Right), (1, 0));
        assert_eq!(moved(&mut p, (1, 0), Direction::Left), (0, 21));
        assert_eq!(moved(&mut p, (0, 15), Direction::Down), (0, 21));
        // The ends stay put.
        assert_eq!(moved(&mut p, (0, 0), Direction::Left), (0, 0));
        assert_eq!(moved(&mut p, (0, 0), Direction::Up), (0, 0));
        assert_eq!(moved(&mut p, (1, 3), Direction::Down), (1, 3));
        let mut p = search_picker(20, 4);
        assert_eq!(moved(&mut p, (1, 2), Direction::Up), (0, 19));
    }

    #[test]
    fn disabled_tab_falls_back_to_the_first_enabled_one() {
        let kinds = Kinds { emoji: false, ..Kinds::ALL };
        let mut p = Picker::new(crate::catalog::load(17.0), History::default(), kinds, &[]);
        p.set_tab(Kind::Kaomoji);
        p.set_tab(Kind::Emoji);
        assert_eq!(p.tab(), Kind::Symbol);
        assert!(p.sections().iter().all(|s| s.kind == Kind::Symbol));
        p.cycle_tab(true);
        assert_eq!(p.tab(), Kind::Kaomoji);
    }

    #[test]
    fn frequently_used_comes_first_and_only_in_its_tab() {
        let mut p = Picker::new(crate::catalog::load(17.0), History::default(), Kinds::ALL, &[]);
        p.history.record("🎉", unix_now());
        p.history.record("⌘", unix_now());
        p.reset();
        assert_eq!(p.sections()[0].title, FREQUENT_TITLE);
        assert_eq!(p.selected().unwrap().emoji, "🎉");
        assert_eq!(p.sections()[0].emojis.len(), 1);
        p.set_query("no such thing at all");
        assert!(p.selected().is_none());
        p.move_selection(Direction::Down);
    }
}
