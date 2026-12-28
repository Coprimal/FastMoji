//! Layout, drawing commands and hit-testing of the picker panel, shared by both ports: they only
//! fill rectangles and draw text. All lengths are in logical pixels.

use crate::catalog::Kind;
use crate::engine::Engine;
use crate::picker::{Picker, Section, Selection, FREQUENT_TITLE};

pub const WIDTH: f32 = 360.0;
pub const HEIGHT: f32 = HEADER + 288.0;
pub const HEADER: f32 = 44.0;
/// Where the ports put their native search field (hotkey and tray modes).
pub const SEARCH_FIELD: Rect = Rect { x: 38.0, y: 8.0, w: WIDTH - 38.0 - 3.0 * 32.0 - 12.0, h: 28.0 };

const FOOTER: f32 = 28.0;
const PADDING: f32 = 8.0;
const CELL: f32 = 32.0;
const SECTION_TITLE: f32 = 22.0;
const TABS_HEIGHT: f32 = 26.0;
const ICONS_HEIGHT: f32 = 28.0;
const BUTTON: f32 = 26.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn inset(self, by: f32) -> Self {
        Self::new(self.x + by, self.y + by, self.w - 2.0 * by, self.h - 2.0 * by)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Background,
    Text,
    Secondary,
    Accent,
    Selection,
    Hover,
    Separator,
}

/// `(red, green, blue, alpha)`, each 0...1.
pub type Rgba = (f32, f32, f32, f32);

impl Color {
    pub fn rgba(self, dark: bool) -> Rgba {
        match (self, dark) {
            (Color::Background, false) => (0.97, 0.97, 0.98, 1.0),
            (Color::Background, true) => (0.15, 0.15, 0.17, 1.0),
            (Color::Text, false) => (0.1, 0.1, 0.12, 1.0),
            (Color::Text, true) => (0.95, 0.95, 0.96, 1.0),
            (Color::Secondary, false) => (0.42, 0.42, 0.46, 1.0),
            (Color::Secondary, true) => (0.65, 0.65, 0.7, 1.0),
            (Color::Accent, _) => (0.23, 0.51, 0.96, 1.0),
            (Color::Selection, _) => (0.23, 0.51, 0.96, 0.3),
            (Color::Hover, false) | (Color::Separator, false) => (0.0, 0.0, 0.0, 0.09),
            (Color::Hover, true) | (Color::Separator, true) => (1.0, 1.0, 1.0, 0.12),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// Ellipsized at the end.
    Left,
    /// Ellipsized at the start, so the end of a long query stays visible.
    LeftKeepEnd,
    /// Centered; shrunk to fit.
    Center,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Draw {
    Fill {
        rect: Rect,
        radius: f32,
        color: Color,
    },
    /// One line, vertically centered in `rect`.
    Text {
        rect: Rect,
        text: String,
        size: f32,
        color: Color,
        align: Align,
    },
    /// Clips what follows until `EndClip`; never nested.
    Clip(Rect),
    EndClip,
}

/// Which trigger opened the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Never focused: the query is typed in the app.
    Inline,
    Hotkey,
    Tray,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// Adds the target app to the ignored apps.
    Ignore,
    Pause,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Button(Button),
    Tab(Kind),
    /// A category icon.
    Category(usize),
    Cell(Selection),
}

pub struct View {
    pub mode: Mode,
    /// Name of the app the Ignore button offers; the button is hidden without one.
    pub target_app: Option<String>,
    pub paused: bool,
    scroll: f32,
    hover: Option<Hit>,
}

impl Default for View {
    fn default() -> Self {
        Self { mode: Mode::Hotkey, target_app: None, paused: false, scroll: 0.0, hover: None }
    }
}

impl View {
    /// Call each time the panel opens.
    pub fn open(&mut self, mode: Mode, target_app: Option<String>, paused: bool) {
        *self = Self { mode, target_app, paused, ..Self::default() };
    }

    pub fn scroll_to_top(&mut self) {
        self.scroll = 0.0;
    }

    pub fn scroll_by(&mut self, picker: &Picker, delta: f32) {
        self.scroll = (self.scroll + delta).clamp(0.0, self.max_scroll(picker));
    }

    /// Scrolls as little as needed to show the selected cell (with the title above a first row).
    pub fn scroll_to_selection(&mut self, picker: &Picker) {
        let Some(selection) = picker.selection() else { return };
        let top = section_tops(picker.sections())[selection.section];
        let row = selection.index / picker.sections()[selection.section].columns();
        let cell_top = top + SECTION_TITLE + row as f32 * CELL;
        let show_from = if row == 0 { top } else { cell_top };
        let visible = self.grid(picker).h;
        self.scroll = self.scroll.min(show_from).max(cell_top + CELL + PADDING - visible);
        self.scroll_by(picker, 0.0);
    }

    fn scroll_to_section(&mut self, picker: &Picker, section: usize) {
        self.scroll = section_tops(picker.sections())[section];
        self.scroll_by(picker, 0.0);
    }

    /// Returns true when the hover changed and the panel needs a redraw.
    pub fn set_hover(&mut self, hover: Option<Hit>) -> bool {
        std::mem::replace(&mut self.hover, hover) != hover
    }

    /// Applies a click on a tab, category or cell. Returns true for a cell: the caller confirms the
    /// pick. Buttons are the caller's business.
    pub fn click(&mut self, picker: &mut Picker, hit: Hit) -> bool {
        match hit {
            Hit::Button(_) => {}
            Hit::Tab(tab) => {
                picker.set_tab(tab);
                self.scroll_to_top();
            }
            Hit::Category(section) => {
                picker.select(Selection { section, index: 0 });
                self.scroll_to_section(picker, section);
            }
            Hit::Cell(selection) => {
                picker.select(selection);
                return true;
            }
        }
        false
    }

    pub fn hit(&self, picker: &Picker, x: f32, y: f32) -> Option<Hit> {
        let at = |rect: Rect| rect.contains(x, y);
        if let Some((b, _)) = self.buttons().into_iter().find(|(_, r)| at(*r)) {
            return Some(Hit::Button(b));
        }
        if let Some((kind, _)) = self.tabs(picker).into_iter().find(|(_, r)| at(*r)) {
            return Some(Hit::Tab(kind));
        }
        if let Some(i) = self.categories(picker).into_iter().position(at) {
            return Some(Hit::Category(i));
        }
        let grid = self.grid(picker);
        if !grid.contains(x, y) {
            return None;
        }
        let tops = section_tops(picker.sections());
        for (section, (s, top)) in picker.sections().iter().zip(tops).enumerate() {
            let columns = s.columns();
            let dy = y - (grid.y - self.scroll + top + SECTION_TITLE);
            let dx = x - PADDING;
            if dy < 0.0 || dx < 0.0 || dy >= s.rows() as f32 * CELL {
                continue;
            }
            let column = (dx / cell_width(s)) as usize;
            let index = (dy / CELL) as usize * columns + column;
            if column < columns && index < s.emojis.len() {
                return Some(Hit::Cell(Selection { section, index }));
            }
        }
        None
    }

    /// The panel, back to front.
    pub fn draw(&self, engine: &Engine) -> Vec<Draw> {
        let picker = &engine.picker;
        let mut out = vec![fill(Rect::new(0.0, 0.0, WIDTH, HEIGHT), 0.0, Color::Background)];
        self.draw_header(engine, &mut out);
        self.draw_navigation(picker, &mut out);
        let grid = self.grid(picker);
        if picker.sections().is_empty() {
            out.push(text(grid, "No emoji found", 14.0, Color::Secondary, Align::Center));
        } else {
            out.push(Draw::Clip(grid));
            self.draw_grid(engine, grid, &mut out);
            out.push(Draw::EndClip);
        }
        out.push(separator(HEIGHT - FOOTER));
        let footer = Rect::new(12.0, HEIGHT - FOOTER, WIDTH - 24.0, FOOTER);
        out.push(text(footer, self.footer(picker), 12.0, Color::Secondary, Align::Left));
        out
    }

    /// What the pointer is on, else the selected emoji.
    pub fn footer(&self, picker: &Picker) -> String {
        match self.hover {
            Some(Hit::Button(Button::Ignore)) => {
                format!(
                    "Ignore {} (no trigger or hotkey there)",
                    self.target_app.as_deref().unwrap_or("this app")
                )
            }
            Some(Hit::Button(Button::Pause)) if self.paused => "Paused: click to resume".into(),
            Some(Hit::Button(Button::Pause)) => "Pause FastMoji for 1 hour".into(),
            Some(Hit::Button(Button::Settings)) => "Settings".into(),
            Some(Hit::Category(i)) if i < picker.sections().len() => picker.sections()[i].title.clone(),
            _ => match picker.selected() {
                Some(emoji) => capitalized(&emoji.description),
                None => "No results".into(),
            },
        }
    }

    fn buttons(&self) -> Vec<(Button, Rect)> {
        let ignore = self.target_app.is_some().then_some(Button::Ignore);
        [Some(Button::Settings), Some(Button::Pause), ignore]
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, button)| {
                let x = WIDTH - 10.0 - BUTTON - i as f32 * (BUTTON + 6.0);
                (button, Rect::new(x, (HEADER - BUTTON) / 2.0, BUTTON, BUTTON))
            })
            .collect()
    }

    /// Browsing only: a search lists one section per kind, whatever the tab. The inline picker
    /// always browses emoji.
    fn tabs(&self, picker: &Picker) -> Vec<(Kind, Rect)> {
        let tabs = picker.enabled_tabs();
        if !is_browsing(picker) || self.mode == Mode::Inline || tabs.len() < 2 {
            return vec![];
        }
        let width = (WIDTH - 2.0 * PADDING) / tabs.len() as f32;
        tabs.into_iter()
            .enumerate()
            .map(|(i, kind)| (kind, Rect::new(PADDING + i as f32 * width, HEADER + 7.0, width, TABS_HEIGHT)))
            .collect()
    }

    fn categories_top(&self, picker: &Picker) -> f32 {
        HEADER + 7.0 + if self.tabs(picker).is_empty() { 0.0 } else { TABS_HEIGHT + 4.0 }
    }

    fn categories(&self, picker: &Picker) -> Vec<Rect> {
        if !is_browsing(picker) {
            return vec![];
        }
        let y = self.categories_top(picker);
        (0..picker.sections().len())
            .map(|i| Rect::new(PADDING + i as f32 * 31.0, y, 29.0, ICONS_HEIGHT))
            .collect()
    }

    fn grid(&self, picker: &Picker) -> Rect {
        let top = if is_browsing(picker) { self.categories_top(picker) + ICONS_HEIGHT + 4.0 } else { HEADER };
        Rect::new(0.0, top + 1.0, WIDTH, HEIGHT - FOOTER - top - 1.0)
    }

    fn max_scroll(&self, picker: &Picker) -> f32 {
        (content_height(picker.sections()) - self.grid(picker).h).max(0.0)
    }

    fn draw_header(&self, engine: &Engine, out: &mut Vec<Draw>) {
        out.push(text(Rect::new(10.0, 0.0, 24.0, HEADER), "🔍", 14.0, Color::Secondary, Align::Center));
        if self.mode == Mode::Inline {
            let query = engine.inline_text();
            out.push(text(SEARCH_FIELD, query, 15.0, Color::Secondary, Align::LeftKeepEnd));
        }
        for (button, rect) in self.buttons() {
            if self.hover == Some(Hit::Button(button)) {
                out.push(fill(rect, BUTTON / 2.0, Color::Hover));
            }
            let glyph = match button {
                Button::Ignore => "🚫",
                Button::Pause if self.paused => "▶️",
                Button::Pause => "⏸️",
                Button::Settings => "⚙️",
            };
            out.push(text(rect, glyph, 14.0, Color::Secondary, Align::Center));
        }
        out.push(separator(HEADER));
    }

    fn draw_navigation(&self, picker: &Picker, out: &mut Vec<Draw>) {
        let tabs = self.tabs(picker);
        if let (Some((_, first)), Some((_, last))) = (tabs.first(), tabs.last()) {
            let track = Rect::new(first.x, first.y, last.x + last.w - first.x, first.h);
            out.push(fill(track, 8.0, Color::Hover));
        }
        for (kind, rect) in tabs {
            let selected = kind == picker.tab();
            if selected {
                out.push(fill(rect.inset(2.0), 6.0, Color::Background));
            }
            let color =
                if selected || self.hover == Some(Hit::Tab(kind)) { Color::Text } else { Color::Secondary };
            out.push(text(rect, kind.title(), 13.0, color, Align::Center));
        }
        let current = picker.selection().map(|s| s.section);
        let categories = self.categories(picker);
        for (i, rect) in categories.iter().enumerate() {
            if self.hover == Some(Hit::Category(i)) {
                out.push(fill(*rect, 6.0, Color::Hover));
            }
            let title = &picker.sections()[i].title;
            out.push(text(*rect, category_icon(title), 14.0, Color::Text, Align::Center));
            if current == Some(i) {
                let line = Rect::new(rect.x + (rect.w - 16.0) / 2.0, rect.y + rect.h - 2.0, 16.0, 2.0);
                out.push(fill(line, 1.0, Color::Accent));
            }
        }
        if !categories.is_empty() {
            out.push(separator(self.grid(picker).y - 1.0));
        }
    }

    fn draw_grid(&self, engine: &Engine, grid: Rect, out: &mut Vec<Draw>) {
        let picker = &engine.picker;
        let is_visible = |rect: &Rect| rect.y + rect.h > grid.y && rect.y < grid.y + grid.h;
        let tops = section_tops(picker.sections());
        for (i, (section, top)) in picker.sections().iter().zip(tops).enumerate() {
            let y = grid.y - self.scroll + top;
            let title = Rect::new(PADDING + 4.0, y + 2.0, WIDTH - 24.0, SECTION_TITLE - 2.0);
            if is_visible(&title) {
                out.push(text(title, &section.title, 11.0, Color::Secondary, Align::Left));
            }
            let width = cell_width(section);
            for (index, emoji) in section.emojis.iter().enumerate() {
                let (row, column) = (index / section.columns(), index % section.columns());
                let rect = Rect::new(
                    PADDING + column as f32 * width,
                    y + SECTION_TITLE + row as f32 * CELL,
                    width,
                    CELL,
                );
                if !is_visible(&rect) {
                    continue;
                }
                let here = Selection { section: i, index };
                if picker.selection() == Some(here) {
                    out.push(fill(rect, 6.0, Color::Selection));
                } else if self.hover == Some(Hit::Cell(here)) {
                    out.push(fill(rect, 6.0, Color::Hover));
                }
                let size = match emoji.kind {
                    Kind::Emoji => 21.0,
                    Kind::Symbol => 19.0,
                    Kind::Kaomoji => 12.0,
                };
                let glyph = emoji.toned(engine.settings().skin_tone);
                out.push(text(rect.inset(2.0), glyph, size, Color::Text, Align::Center));
            }
        }
        let content = content_height(picker.sections());
        if content > grid.h {
            let height = (grid.h * grid.h / content).max(24.0);
            let y = grid.y + self.scroll / (content - grid.h) * (grid.h - height);
            out.push(fill(Rect::new(WIDTH - 5.0, y, 3.0, height), 1.5, Color::Hover));
        }
    }
}

fn is_browsing(picker: &Picker) -> bool {
    picker.query().trim().is_empty()
}

fn cell_width(section: &Section) -> f32 {
    (WIDTH - 2.0 * PADDING) / section.columns() as f32
}

fn section_height(section: &Section) -> f32 {
    SECTION_TITLE + section.rows() as f32 * CELL
}

fn section_tops(sections: &[Section]) -> Vec<f32> {
    let mut top = 0.0;
    let mut tops = Vec::with_capacity(sections.len());
    for section in sections {
        tops.push(top);
        top += section_height(section);
    }
    tops
}

fn content_height(sections: &[Section]) -> f32 {
    sections.iter().map(section_height).sum::<f32>() + PADDING
}

fn fill(rect: Rect, radius: f32, color: Color) -> Draw {
    Draw::Fill { rect, radius, color }
}

fn separator(y: f32) -> Draw {
    fill(Rect::new(0.0, y, WIDTH, 1.0), 0.0, Color::Separator)
}

fn text(rect: Rect, text: impl Into<String>, size: f32, color: Color, align: Align) -> Draw {
    Draw::Text { rect, text: text.into(), size, color, align }
}

/// Uppercases only the first letter, so acronyms ("OK hand") are kept.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

fn category_icon(title: &str) -> &'static str {
    match title {
        FREQUENT_TITLE => "🕒",
        "Smileys & Emotion" => "😀",
        "People & Body" => "👤",
        "Animals & Nature" => "🐾",
        "Food & Drink" => "🍴",
        "Travel & Places" => "🚗",
        "Activities" => "⚽",
        "Objects" => "💡",
        "Symbols" => "❤️",
        "Flags" => "🏁",
        "Keyboard" => "⌘",
        "Arrows" => "→",
        "Currency" => "$",
        "Math" => "±",
        "Typography" => "¶",
        "Checkboxes" => "✓",
        "Happy" => "😊",
        "Love" => "💕",
        "Sad" => "😢",
        "Angry" => "🔥",
        "Surprised" => "❗",
        "Shrug" => "🤷",
        "Table flip" => "💥",
        "Animals" => "🐱",
        "Greeting" => "👋",
        "Action" => "🏃",
        _ => "•",
    }
}

/// Top-left corner of the panel for a caret (or a field, or the pointer) at `anchor`: below it, or
/// above when there is no room, kept inside the screen's `work_area`. All in the same units.
pub fn place(anchor: Rect, (width, height): (f32, f32), work_area: Rect, gap: f32) -> (f32, f32) {
    let bottom = work_area.y + work_area.h;
    let mut y = anchor.y + anchor.h + gap;
    if y + height > bottom {
        y = anchor.y - gap - height;
    }
    let clamp = |v: f32, lo: f32, hi: f32| v.min(hi).max(lo);
    (clamp(anchor.x, work_area.x, work_area.x + work_area.w - width), clamp(y, work_area.y, bottom - height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Interception;
    use crate::history::History;
    use crate::picker::Direction;
    use crate::settings::Settings;

    fn setup() -> (Engine, View) {
        let engine = Engine::new(Settings::default(), History::default(), 17.0, Interception::All);
        (engine, View::default())
    }

    #[test]
    fn every_drawn_cell_hits_itself() {
        let (mut engine, mut view) = setup();
        for (query, scroll) in [("", 0.0), ("", 777.0), ("heart", 0.0), ("face", 130.0)] {
            engine.picker.set_query(query);
            view.scroll_to_top();
            view.scroll_by(&engine.picker, scroll);
            let grid = view.grid(&engine.picker);
            let mut seen = 0;
            for y in (0..HEIGHT as i32).step_by(8) {
                for x in (0..WIDTH as i32).step_by(8) {
                    let Some(hit @ Hit::Cell(s)) = view.hit(&engine.picker, x as f32, y as f32) else {
                        continue;
                    };
                    assert!(grid.contains(x as f32, y as f32));
                    // The hovered cell is the one highlighted under the pointer.
                    view.set_hover(Some(hit));
                    let highlighted = view.draw(&engine).into_iter().any(|d| match d {
                        Draw::Fill { rect, radius: 6.0, color: Color::Hover | Color::Selection } => {
                            rect.contains(x as f32, y as f32)
                        }
                        _ => false,
                    });
                    assert!(highlighted, "{s:?}");
                    seen += 1;
                }
            }
            assert!(seen > 100);
        }
    }

    #[test]
    fn moving_keeps_the_selection_visible() {
        let (mut engine, mut view) = setup();
        for direction in [Direction::Down, Direction::Up] {
            for _ in 0..300 {
                engine.picker.move_selection(direction);
                view.scroll_to_selection(&engine.picker);
                let grid = view.grid(&engine.picker);
                let cell = view.draw(&engine).into_iter().find_map(|d| match d {
                    Draw::Fill { rect, color: Color::Selection, .. } => Some(rect),
                    _ => None,
                });
                let cell = cell.expect("selected cell is drawn");
                assert!(cell.y >= grid.y && cell.y + cell.h <= grid.y + grid.h);
            }
        }
        assert_eq!(view.scroll, 0.0);
    }

    #[test]
    fn clicks_on_tabs_categories_and_cells() {
        let (mut engine, mut view) = setup();
        let (_, tab) = view.tabs(&engine.picker)[2];
        let hit = view.hit(&engine.picker, tab.x + 5.0, tab.y + 5.0).unwrap();
        assert_eq!(hit, Hit::Tab(Kind::Kaomoji));
        assert!(!view.click(&mut engine.picker, hit));
        assert_eq!(engine.picker.tab(), Kind::Kaomoji);

        view.click(&mut engine.picker, Hit::Category(3));
        assert_eq!(engine.picker.selection(), Some(Selection { section: 3, index: 0 }));
        let grid = view.grid(&engine.picker);
        let hit = view.hit(&engine.picker, 20.0, grid.y + SECTION_TITLE + 5.0).unwrap();
        assert_eq!(hit, Hit::Cell(Selection { section: 3, index: 0 }));
        assert!(view.click(&mut engine.picker, hit));
    }

    #[test]
    fn navigation_depends_on_mode_and_query() {
        let (mut engine, mut view) = setup();
        assert_eq!(view.tabs(&engine.picker).len(), 3);
        view.open(Mode::Inline, Some("app".into()), false);
        assert!(view.tabs(&engine.picker).is_empty());
        assert_eq!(view.buttons().len(), 3);
        // The buttons never overlap the search field.
        assert!(view.buttons().iter().all(|(_, r)| r.x >= SEARCH_FIELD.x + SEARCH_FIELD.w));
        engine.picker.set_query("smile");
        assert!(view.categories(&engine.picker).is_empty());
        engine.picker.set_query("zzzzqq");
        assert_eq!(view.footer(&engine.picker), "No results");
        view.draw(&engine);
        view.scroll_to_selection(&engine.picker);
        assert_eq!(view.hit(&engine.picker, 100.0, 200.0), None);
    }

    #[test]
    fn categories_fit_the_panel() {
        let (mut engine, view) = setup();
        for kind in Kind::ALL {
            engine.picker.set_tab(kind);
            // One more for "Frequently Used".
            let last = *view.categories(&engine.picker).last().unwrap();
            assert!(last.x + 31.0 + last.w <= WIDTH, "{kind:?}");
            assert!(engine.picker.sections().iter().all(|s| category_icon(&s.title) != "•"));
        }
    }

    #[test]
    fn placement() {
        let area = Rect::new(0.0, 30.0, 1000.0, 700.0);
        let at = |x, y| place(Rect::new(x, y, 1.0, 20.0), (360.0, 332.0), area, 4.0);
        assert_eq!(at(100.0, 100.0), (100.0, 124.0));
        assert_eq!(at(900.0, 600.0), (640.0, 264.0));
        // No room on either side: inside the screen anyway.
        assert_eq!(place(Rect::new(5.0, 200.0, 0.0, 400.0), (360.0, 332.0), area, 4.0), (5.0, 30.0));
        assert_eq!(at(-50.0, 0.0), (0.0, 30.0));
    }
}
