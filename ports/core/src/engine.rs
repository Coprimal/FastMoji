//! What to do on each key: the inline trigger, `::alias:`, emoticon conversions and their undo.
//! Port of the decisions in `AppCoordinator.swift`, without any platform call: the caller feeds keys
//! and carries out the returned [`Effect`]s, so the whole flow is testable.

use crate::catalog::{self, Kind};
use crate::emoticon::{self, Conversion, EmoticonDetector};
use crate::history::History;
use crate::picker::{Direction, Picker};
use crate::settings::{unix_now, PickAction, Settings};
use crate::trigger::{self, TriggerDetector};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// A key that typed one character (other than a space).
    Char(char),
    Space,
    Enter,
    Tab,
    Backspace,
    Escape,
    Arrow(Direction),
    /// Any key after which the text before the caret is unknown: Home, Delete, a dead key, a
    /// shortcut (Ctrl, Alt or Super held).
    Other,
}

/// Whether the port can keep a typed key from reaching the focused app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interception {
    /// Windows: the low-level hook can swallow every key.
    All,
    /// X11: only the keys grabbed while the inline panel is visible (Enter, Tab, Escape, arrows).
    /// Characters always reach the app, so they are part of what gets deleted.
    Navigation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertKind {
    Pick(PickAction),
    /// An emoticon or arrow: always inserted, whatever the action.
    Conversion,
    /// The undo of one: always typed, never through the clipboard.
    Undo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Check the focused field (password, input method) and find the caret off the key path, then
    /// call [`Engine::inline_located`] with this request.
    LocateCaret(u64),
    /// Same check without the caret; answer with [`Engine::field_checked`].
    CheckField(u64),
    ShowInline,
    HideInline,
    /// The query or selection of the visible inline panel changed.
    UpdateInline,
    /// Press Backspace `delete` times in the focused app, then insert `text`.
    Insert {
        text: String,
        delete: usize,
        kind: InsertKind,
    },
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Response {
    /// Keep the key from the focused app.
    pub swallow: bool,
    pub effects: Vec<Effect>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Inline {
    Hidden,
    Locating(u64),
    /// `::alias:` was completed before the field check finished: replaced once it passes, unless
    /// another key comes first.
    Pending {
        request: u64,
        text: String,
        glyph: String,
        delete: usize,
    },
    Visible,
}

pub struct Engine {
    settings: Settings,
    pub picker: Picker,
    interception: Interception,
    trigger: TriggerDetector,
    emoticons: EmoticonDetector,
    inline: Inline,
    /// Bumped per field check, so a late answer never approves a newer candidate.
    request: u64,
    /// The candidate being checked, and whether the check passed.
    candidate: Option<(u64, bool)>,
}

impl Engine {
    pub fn new(settings: Settings, history: History, max_version: f64, interception: Interception) -> Self {
        Self {
            picker: Picker::new(
                catalog::load(max_version),
                history,
                settings.kinds,
                &settings.custom_aliases,
            ),
            interception,
            trigger: make_trigger(&settings),
            emoticons: EmoticonDetector::new(settings.emoticons_enabled, settings.text_arrows_enabled),
            inline: Inline::Hidden,
            request: 0,
            candidate: None,
            settings,
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Applies changed settings; an open inline panel closes.
    pub fn set_settings(&mut self, mut settings: Settings) -> Vec<Effect> {
        settings.sanitize();
        let effects = self.reset();
        self.trigger = make_trigger(&settings);
        self.emoticons = EmoticonDetector::new(settings.emoticons_enabled, settings.text_arrows_enabled);
        if settings.kinds != self.settings.kinds {
            self.picker.set_kinds(settings.kinds);
        }
        if settings.custom_aliases != self.settings.custom_aliases {
            self.picker.set_aliases(&settings.custom_aliases);
        }
        self.settings = settings;
        effects
    }

    pub fn is_inline_visible(&self) -> bool {
        self.inline == Inline::Visible
    }

    /// The trigger and query as typed, shown in the inline panel.
    pub fn inline_text(&self) -> String {
        format!("{}{}", self.settings.trigger_sequence, self.trigger.query())
    }

    /// An app switch, an ignored app: the text before the caret is unknown from here on.
    pub fn reset(&mut self) -> Vec<Effect> {
        self.trigger.feed(trigger::Input::Reset, Duration::ZERO);
        self.reset_emoticons(None);
        self.hide_inline()
    }

    /// `now` comes from the monotonic clock of the key events.
    pub fn key(&mut self, key: Key, is_repeat: bool, now: Duration) -> Response {
        if self.settings.is_paused(unix_now()) {
            return Response { swallow: false, effects: self.reset() };
        }
        if matches!(self.inline, Inline::Pending { .. }) {
            self.inline = Inline::Hidden;
        }
        if self.inline == Inline::Visible {
            match key {
                Key::Arrow(direction) => {
                    self.picker.move_selection(direction);
                    return Response { swallow: true, effects: vec![Effect::UpdateInline] };
                }
                Key::Escape => return Response { swallow: true, effects: self.close(now) },
                Key::Enter | Key::Tab => return self.pick_selection(key, now),
                _ => {}
            }
        }
        // A held key never starts or extends a query.
        if is_repeat {
            return Response { swallow: false, effects: self.close(now) };
        }
        let (trigger_input, emoticon_input) = match key {
            Key::Char(c) => (trigger::Input::Char(c), emoticon::Input::Char(c)),
            Key::Space => (trigger::Input::Boundary, emoticon::Input::Space),
            Key::Enter => (trigger::Input::Boundary, emoticon::Input::Boundary),
            Key::Backspace => (trigger::Input::Backspace, emoticon::Input::Backspace),
            // Tab may autocomplete: what precedes the caret is unknown.
            Key::Tab | Key::Escape | Key::Arrow(_) | Key::Other => {
                return Response { swallow: false, effects: self.close(now) }
            }
        };
        let was_active = self.trigger.is_active();
        let mut response = self.feed_trigger(trigger_input, now);
        if was_active || self.trigger.is_active() {
            // The key belongs to an inline query.
            self.reset_emoticons(Some(now));
        } else {
            let converted = self.feed_emoticons(emoticon_input, now);
            response.swallow |= converted.swallow;
            response.effects.extend(converted.effects);
        }
        response
    }

    /// Answer to [`Effect::LocateCaret`]. `allowed` is false in a password field or while an input
    /// method composes text: nothing opens, and the query is dropped.
    pub fn inline_located(&mut self, request: u64, allowed: bool) -> Vec<Effect> {
        match std::mem::replace(&mut self.inline, Inline::Hidden) {
            Inline::Locating(r) if r == request && allowed && self.trigger.is_active() => {
                self.inline = Inline::Visible;
                self.picker.set_tab(Kind::Emoji);
                self.picker.reset();
                self.picker.set_query(&self.trigger.query().to_lowercase());
                vec![Effect::ShowInline]
            }
            Inline::Locating(r) if r == request => self.reset(),
            Inline::Pending { request: r, text, glyph, delete } if r == request => {
                if !allowed {
                    return vec![];
                }
                self.picker.history.record(&glyph, unix_now());
                vec![Effect::Insert { text, delete, kind: InsertKind::Pick(self.settings.inline_action) }]
            }
            // A late answer: whatever is going on now is not its business.
            other => {
                self.inline = other;
                vec![]
            }
        }
    }

    /// Answer to [`Effect::CheckField`].
    pub fn field_checked(&mut self, request: u64, allowed: bool) {
        if let Some((r, passed)) = &mut self.candidate {
            if *r == request {
                *passed = allowed;
            }
        }
    }

    /// A click on a cell of the inline panel, already selected in `picker`.
    pub fn click_inline(&mut self) -> Vec<Effect> {
        if self.inline != Inline::Visible {
            return vec![];
        }
        self.pick_selected(self.trigger.typed_len())
    }

    /// The hotkey or tray picker confirmed its selection: records it and returns the text.
    pub fn confirm(&mut self) -> Option<String> {
        let emoji = self.picker.selected()?.clone();
        self.picker.history.record(&emoji.emoji, unix_now());
        Some(emoji.toned(self.settings.skin_tone))
    }

    fn next_request(&mut self) -> u64 {
        self.request += 1;
        self.request
    }

    fn reset_emoticons(&mut self, now: Option<Duration>) {
        // Without a time the detector keeps measuring the idle gap from the last key.
        self.emoticons.reset(now);
        self.candidate = None;
    }

    /// Like [`reset`](Self::reset), for a click or key at `now`: an emoticon starts only after an
    /// idle gap from there.
    pub fn close(&mut self, now: Duration) -> Vec<Effect> {
        self.trigger.feed(trigger::Input::Reset, now);
        self.reset_emoticons(Some(now));
        self.hide_inline()
    }

    fn hide_inline(&mut self) -> Vec<Effect> {
        match std::mem::replace(&mut self.inline, Inline::Hidden) {
            Inline::Visible => vec![Effect::HideInline],
            _ => vec![],
        }
    }

    /// Enter or Tab in the visible inline panel: picks the selection when the user asked for one,
    /// otherwise closes and lets the key through (`::` + Enter is a plain newline).
    fn pick_selection(&mut self, key: Key, now: Duration) -> Response {
        let asked = !self.trigger.query().is_empty() || self.picker.has_moved();
        if asked && self.picker.selected().is_some() {
            return Response { swallow: true, effects: self.pick_selected(self.trigger.typed_len()) };
        }
        let mut effects = self.close(now);
        if key == Key::Enter {
            // The newline reaches the app: a trigger or an emoticon may start right after it.
            effects.extend(self.feed_trigger(trigger::Input::Boundary, now).effects);
            self.emoticons.feed(emoticon::Input::Boundary, now);
        }
        Response { swallow: false, effects }
    }

    fn pick_selected(&mut self, delete: usize) -> Vec<Effect> {
        let Some(text) = self.confirm() else { return vec![] };
        let mut effects = self.reset();
        effects.push(Effect::Insert { text, delete, kind: InsertKind::Pick(self.settings.inline_action) });
        effects
    }

    fn feed_trigger(&mut self, input: trigger::Input, now: Duration) -> Response {
        let mut response = Response::default();
        if !self.settings.inline_enabled {
            return response;
        }
        match self.trigger.feed(input, now) {
            trigger::Output::None => {}
            trigger::Output::Open => {
                let request = self.next_request();
                self.inline = Inline::Locating(request);
                response.effects.push(Effect::LocateCaret(request));
            }
            trigger::Output::Query(query) => {
                if self.inline == Inline::Visible {
                    self.picker.set_query(&query);
                    response.effects.push(Effect::UpdateInline);
                }
            }
            trigger::Output::Close => response.effects = self.hide_inline(),
            trigger::Output::Delimiter { query, typed_len } => {
                response = self.pick_alias(&query, typed_len);
            }
        }
        response
    }

    /// `::alias:` replaces the typed text at once when the alias is exact.
    fn pick_alias(&mut self, query: &str, typed_len: usize) -> Response {
        let inline = std::mem::replace(&mut self.inline, Inline::Hidden);
        let was_visible = inline == Inline::Visible;
        let mut effects = if was_visible { vec![Effect::HideInline] } else { vec![] };
        let Some(emoji) = self.picker.exact(query) else {
            return Response { swallow: false, effects };
        };
        let text = emoji.toned(self.settings.skin_tone);
        let glyph = emoji.emoji.clone();
        match inline {
            Inline::Visible => {
                let swallow = self.interception == Interception::All;
                let delete = typed_len + usize::from(!swallow);
                self.picker.history.record(&glyph, unix_now());
                let kind = InsertKind::Pick(self.settings.inline_action);
                effects.push(Effect::Insert { text, delete, kind });
                Response { swallow, effects }
            }
            // The delimiter reaches the app and is deleted with the rest once the check passes.
            Inline::Locating(request) => {
                self.inline = Inline::Pending { request, text, glyph, delete: typed_len + 1 };
                Response { swallow: false, effects }
            }
            _ => Response { swallow: false, effects },
        }
    }

    fn feed_emoticons(&mut self, input: emoticon::Input, now: Duration) -> Response {
        let ignored = Response::default();
        let swallow = self.interception == Interception::All;
        match self.emoticons.feed(input, now) {
            emoticon::Output::None => ignored,
            emoticon::Output::Candidate => {
                let request = self.next_request();
                self.candidate = Some((request, false));
                Response { swallow: false, effects: vec![Effect::CheckField(request)] }
            }
            emoticon::Output::Convert(conversion) => {
                // Check not finished (typed fast) or failed: leave the text rather than guess.
                if !self.candidate.take().is_some_and(|(_, passed)| passed) {
                    return ignored;
                }
                let Conversion { emitted, deleting, .. } = conversion.clone();
                self.emoticons.record_conversion(conversion, now);
                let delete = deleting + usize::from(!swallow);
                let effect = Effect::Insert { text: emitted, delete, kind: InsertKind::Conversion };
                Response { swallow, effects: vec![effect] }
            }
            emoticon::Output::Revert { deleting, text } => {
                // Not swallowed: the app's own Backspace already deleted one character.
                let delete = deleting - usize::from(!swallow);
                let effect = Effect::Insert { text, delete, kind: InsertKind::Undo };
                Response { swallow, effects: vec![effect] }
            }
        }
    }
}

fn make_trigger(settings: &Settings) -> TriggerDetector {
    TriggerDetector::new(&settings.trigger_sequence, Duration::from_millis(settings.trigger_window_ms.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{CustomAlias, SkinTone};
    use unicode_segmentation::UnicodeSegmentation;

    /// A text field driven through the engine the way a port does it.
    struct Host {
        engine: Engine,
        text: String,
        clock: u64,
        allowed: bool,
        /// Answer field checks at once, or only when `answer` is called.
        instant: bool,
        requests: Vec<Effect>,
        visible: bool,
        /// Actions of the inserts so far.
        kinds: Vec<InsertKind>,
    }

    impl Host {
        fn new(interception: Interception, change: impl FnOnce(&mut Settings)) -> Self {
            let mut settings =
                Settings { emoticons_enabled: true, text_arrows_enabled: true, ..Settings::default() };
            change(&mut settings);
            Self {
                engine: Engine::new(settings, History::default(), 17.0, interception),
                text: String::new(),
                clock: 0,
                allowed: true,
                instant: true,
                requests: vec![],
                visible: false,
                kinds: vec![],
            }
        }

        fn backspace(&mut self) {
            if let Some((i, _)) = self.text.grapheme_indices(true).next_back() {
                self.text.truncate(i);
            }
        }

        fn apply(&mut self, effects: Vec<Effect>) {
            for effect in effects {
                match effect {
                    Effect::LocateCaret(_) | Effect::CheckField(_) => self.requests.push(effect),
                    Effect::ShowInline => self.visible = true,
                    Effect::HideInline => self.visible = false,
                    Effect::UpdateInline => assert!(self.visible),
                    Effect::Insert { text, delete, kind } => {
                        (0..delete).for_each(|_| self.backspace());
                        self.text.push_str(&text);
                        self.kinds.push(kind);
                    }
                }
            }
            if self.instant {
                self.answer();
            }
        }

        fn answer(&mut self) {
            for request in std::mem::take(&mut self.requests) {
                match request {
                    Effect::LocateCaret(r) => {
                        let effects = self.engine.inline_located(r, self.allowed);
                        self.apply(effects);
                    }
                    Effect::CheckField(r) => self.engine.field_checked(r, self.allowed),
                    _ => unreachable!(),
                }
            }
        }

        fn press(&mut self, key: Key) {
            self.clock += 50;
            let was_visible = self.visible;
            let response = self.engine.key(key, false, Duration::from_millis(self.clock));
            if self.engine.interception == Interception::Navigation && response.swallow {
                assert!(was_visible && matches!(key, Key::Enter | Key::Tab | Key::Escape | Key::Arrow(_)));
            }
            if !response.swallow {
                match key {
                    Key::Char(c) => self.text.push(c),
                    Key::Space => self.text.push(' '),
                    Key::Enter => self.text.push('\n'),
                    Key::Tab => self.text.push('\t'),
                    Key::Backspace => self.backspace(),
                    _ => {}
                }
            }
            self.apply(response.effects);
        }

        fn type_text(&mut self, text: &str) -> &str {
            for c in text.chars() {
                self.press(match c {
                    ' ' => Key::Space,
                    '\n' => Key::Enter,
                    '\t' => Key::Tab,
                    '\u{8}' => Key::Backspace,
                    c => Key::Char(c),
                });
            }
            &self.text
        }
    }

    const BOTH: [Interception; 2] = [Interception::All, Interception::Navigation];

    /// The text left after typing `typed`, the same with both kinds of interception.
    fn typed(typed: &str) -> String {
        let [a, b] = BOTH.map(|i| Host::new(i, |_| {}).type_text(typed).to_owned());
        assert_eq!(a, b);
        a
    }

    #[test]
    fn inline_picks() {
        assert_eq!(typed("hi ::smile\n"), "hi 😄");
        assert_eq!(typed("hi ::smile\t!"), "hi 😄!");
        assert_eq!(typed("hi ::smile: ok"), "hi 😄 ok");
        assert_eq!(typed("::smile:::heart:"), "😄::heart:");
        assert_eq!(typed("::cuoi\n").graphemes(true).count(), 1);
        assert_eq!(typed("::smilx\u{8}e\n"), "😄");
    }

    #[test]
    fn text_that_is_not_a_pick_stays() {
        for text in ["std::vec\n", "::\n", "::\t", ":: a", "::nosuchalias: ", "::zzzzqq\n", "a::smile:"] {
            assert_eq!(typed(text), text);
        }
    }

    #[test]
    fn arrows_move_and_escape_keeps_the_text() {
        for interception in BOTH {
            let mut h = Host::new(interception, |_| {});
            h.type_text("::");
            assert!(h.visible);
            h.press(Key::Arrow(Direction::Right));
            h.press(Key::Enter);
            assert_eq!(h.text, "😃");
            assert!(!h.visible);
            h.type_text(" ::sm");
            h.press(Key::Escape);
            assert_eq!(h.text, "😃 ::sm");
            assert!(!h.visible);
            h.type_text("ile\n");
            assert_eq!(h.text, "😃 ::smile\n");
        }
    }

    #[test]
    fn password_fields_and_input_methods_are_left_alone() {
        for interception in BOTH {
            let mut h = Host::new(interception, |_| {});
            h.allowed = false;
            assert_eq!(h.type_text("::smile: :) ::smile\n"), "::smile: :) ::smile\n");
            assert!(!h.visible && h.kinds.is_empty());
        }
    }

    #[test]
    fn alias_typed_faster_than_the_check() {
        for interception in BOTH {
            let mut h = Host::new(interception, |_| {});
            h.instant = false;
            assert_eq!(h.type_text("::smile:"), "::smile:");
            h.answer();
            assert_eq!(h.text, "😄");

            // Another key came first: too late to replace.
            assert_eq!(h.type_text(" ::smile:x"), "😄 ::smile:x");
            h.answer();
            assert_eq!(h.text, "😄 ::smile:x");
            assert!(!h.visible);
        }
    }

    #[test]
    fn late_answers_are_dropped() {
        let mut h = Host::new(Interception::All, |s| s.emoticons_enabled = false);
        h.instant = false;
        h.type_text("::a :: ::b");
        let Effect::LocateCaret(first) = h.requests[0] else { panic!() };
        assert!(h.engine.inline_located(first, true).is_empty());
        assert!(!h.engine.is_inline_visible());
        h.requests.remove(0);
        h.answer();
        assert!(h.visible);
        assert_eq!(h.engine.inline_text(), "::b");
    }

    #[test]
    fn emoticons_convert_and_undo() {
        assert_eq!(typed("hi :) "), "hi 🙂 ");
        assert_eq!(typed("hi :D, a -> b"), "hi 😃, a → b");
        assert_eq!(typed(":)\u{8}"), ":)");
        assert_eq!(typed("<3 \u{8}"), "<3");
        assert_eq!(typed("a <= b\u{8}"), "a ≤ ");
        // Undone text is not converted again.
        assert_eq!(typed(":)\u{8} "), ":) ");
        // Inside a query nothing converts.
        assert_eq!(typed("::qq:) "), "::qq:) ");
    }

    #[test]
    fn everything_off_or_paused() {
        for interception in BOTH {
            let text = "::smile: :) -> ";
            let mut h = Host::new(interception, |s| {
                s.inline_enabled = false;
                s.emoticons_enabled = false;
                s.text_arrows_enabled = false;
            });
            assert_eq!(h.type_text(text), text);
            let mut h = Host::new(interception, |s| s.paused_until = unix_now() + 3600.0);
            assert_eq!(h.type_text(text), text);
        }
    }

    #[test]
    fn settings_apply_to_picks() {
        let mut h = Host::new(Interception::All, |s| {
            s.trigger_sequence = ";;".into();
            s.skin_tone = SkinTone::Dark;
            s.inline_action = PickAction::InsertAndCopy;
            s.custom_aliases = vec![CustomAlias { alias: "shrug".into(), text: r"¯\_(ツ)_/¯".into() }];
        });
        assert_eq!(h.type_text(";;shrug; ;;wave\n"), r"¯\_(ツ)_/¯ 👋🏿");
        assert!(h.kinds.iter().all(|k| *k == InsertKind::Pick(PickAction::InsertAndCopy)));
        // The history keeps the untoned glyph.
        assert!(h.engine.picker.history.ranked(unix_now()).contains(&"👋"));

        let settings = Settings { inline_enabled: false, ..h.engine.settings().clone() };
        h.type_text(" ;;");
        assert!(h.visible);
        let effects = h.engine.set_settings(settings);
        h.apply(effects);
        assert!(!h.visible);
    }

    #[test]
    fn click_and_held_keys() {
        let mut h = Host::new(Interception::Navigation, |_| {});
        h.type_text("::smile");
        let effects = h.engine.click_inline();
        h.apply(effects);
        assert_eq!(h.text, "😄");
        assert!(h.engine.click_inline().is_empty());

        h.type_text(" ::sm");
        let held = h.engine.key(Key::Char('m'), true, Duration::from_millis(h.clock + 30));
        assert_eq!(held.effects, [Effect::HideInline]);
    }
}
