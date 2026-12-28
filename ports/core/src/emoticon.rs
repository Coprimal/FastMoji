//! Recognises typed emoticons (`:)`, `<3`) and text arrows (`->`) so they can be replaced, and lets
//! the very next Backspace undo the last conversion. Port of `EmoticonDetector.swift`, whose doc
//! comment explains the rules; they all exist to keep false positives out.

use std::collections::{HashMap, HashSet};
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug)]
pub enum Input {
    Char(char),
    /// A terminator, and a start point for the next candidate.
    Space,
    /// Return: cancels the candidate, closes any inline code span, and is a start point.
    Boundary,
    /// Undoes the last conversion when it is the very next input.
    Backspace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversion {
    pub emoji: String,
    /// The entry as typed, without the terminator (what an undo types back).
    pub typed: String,
    /// Typed characters that precede the key that completed the conversion.
    pub deleting: usize,
    /// `emoji`, plus the terminator or breaking key, if any.
    pub emitted: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    None,
    /// A valid prefix has just started: time to check the focused field.
    Candidate,
    Convert(Conversion),
    /// Delete `deleting` characters and type `text`.
    Revert {
        deleting: usize,
        text: String,
    },
}

pub const EMOTICONS: &[(&str, &str)] = &[
    (":)", "🙂"),
    (":-)", "🙂"),
    (":(", "🙁"),
    (":-(", "🙁"),
    (":D", "😃"),
    (";)", "😉"),
    (":P", "😛"),
    ("<3", "❤️"),
    ("</3", "💔"),
    (":'(", "😢"),
    (":O", "😮"),
    ("xD", "😆"),
    (":|", "😐"),
    ("^^", "😊"),
];

pub const ARROWS: &[(&str, &str)] = &[
    ("->", "→"),
    ("=>", "⇒"),
    ("<-", "←"),
    ("<->", "↔"),
    ("<=>", "⇔"),
    (">=", "≥"),
    ("<=", "≤"),
    ("--", "—"),
];

/// Converts only on a terminator although it ends with a symbol: `--help`, `---` and `-->` stay.
const ALWAYS_WAITS: &str = "--";

const KEY_WINDOW: Duration = Duration::from_secs(1);
const IDLE_GAP: Duration = Duration::from_secs(1);
const REVERT_WINDOW: Duration = Duration::from_secs(5);

fn is_opening(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '"' | '\'')
}

fn is_terminator(c: char) -> bool {
    matches!(c, '.' | ',' | '!' | '?' | ';' | ':')
}

pub struct EmoticonDetector {
    entries: HashMap<&'static str, &'static str>,
    /// Every non-empty proper prefix of an entry.
    prefixes: HashSet<&'static str>,
    /// The candidate typed so far; empty when idle.
    typed: String,
    last_input: Option<Duration>,
    after_start_point: bool,
    /// Odd number of backticks since the last Return. Kept across resets.
    inside_code: bool,
    last_conversion: Option<(Conversion, Duration)>,
}

impl EmoticonDetector {
    pub fn new(emoticons: bool, arrows: bool) -> Self {
        let mut entries = HashMap::new();
        if emoticons {
            entries.extend(EMOTICONS.iter().copied());
        }
        if arrows {
            entries.extend(ARROWS.iter().copied());
        }
        // Entries are ASCII: byte slices are character slices.
        let prefixes = entries.keys().flat_map(|k| (1..k.len()).map(move |n| &k[..n])).collect();
        Self {
            entries,
            prefixes,
            typed: String::new(),
            last_input: None,
            after_start_point: false,
            inside_code: false,
            last_conversion: None,
        }
    }

    /// Call once the replacement was sent, so a Backspace typed right after undoes it.
    pub fn record_conversion(&mut self, conversion: Conversion, now: Duration) {
        self.last_conversion = Some((conversion, now));
    }

    /// Drops the candidate and the undo. `now`: when a key caused it, so the idle gap that allows the
    /// next start runs from there.
    pub fn reset(&mut self, now: Option<Duration>) {
        self.typed.clear();
        self.last_conversion = None;
        self.after_start_point = false;
        self.last_input = now.or(self.last_input);
    }

    pub fn feed(&mut self, input: Input, now: Duration) -> Output {
        let recorded = self.last_conversion.take();
        let (output, start_point) = match input {
            Input::Boundary => {
                self.typed.clear();
                self.inside_code = false;
                (Output::None, true)
            }
            Input::Space => (self.terminate(' ', now), true),
            Input::Backspace => {
                self.typed.clear();
                let output = match recorded {
                    Some((c, at)) if now.saturating_sub(at) < REVERT_WINDOW => {
                        Output::Revert { deleting: c.emitted.graphemes(true).count(), text: c.typed }
                    }
                    _ => Output::None,
                };
                (output, false)
            }
            Input::Char(c) => {
                let output = self.char(c, now);
                // `:(` leaves 🙁, not `(`: no start point. A re-typed opening character is one.
                let consumed = matches!(&output, Output::Convert(c) if c.emitted == c.emoji);
                (output, is_opening(c) && !consumed)
            }
        };
        self.last_input = Some(now);
        self.after_start_point = start_point;
        output
    }

    fn in_window(&self, now: Duration) -> bool {
        self.last_input.is_some_and(|t| now.saturating_sub(t) < KEY_WINDOW)
    }

    fn waits_for_terminator(entry: &str) -> bool {
        entry == ALWAYS_WAITS || entry.ends_with(|c: char| c.is_ascii_alphanumeric())
    }

    /// Converts the candidate if it is a whole entry; `key` is typed again after the glyph.
    fn terminate(&mut self, key: char, now: Duration) -> Output {
        let typed = std::mem::take(&mut self.typed);
        match self.entries.get(typed.as_str()) {
            Some(emoji) if self.in_window(now) => Output::Convert(Conversion {
                emoji: emoji.to_string(),
                deleting: typed.len(),
                emitted: format!("{emoji}{key}"),
                typed,
            }),
            _ => Output::None,
        }
    }

    fn char(&mut self, c: char, now: Duration) -> Output {
        if c == '`' {
            self.inside_code = !self.inside_code;
            self.typed.clear();
            return Output::None;
        }
        if self.typed.is_empty() || !self.in_window(now) {
            // Too slow for the candidate: it is dropped, and the key may start a new one.
            self.typed.clear();
            return self.start(c, now);
        }
        let next = format!("{}{c}", self.typed);
        let is_prefix = self.prefixes.contains(next.as_str());
        if let Some(emoji) = self.entries.get(next.as_str()) {
            if !is_prefix && !Self::waits_for_terminator(&next) {
                self.typed.clear();
                return Output::Convert(Conversion {
                    emoji: emoji.to_string(),
                    deleting: next.len() - 1,
                    emitted: emoji.to_string(),
                    typed: next,
                });
            }
            self.typed = next;
            return Output::None;
        }
        if is_prefix {
            self.typed = next;
            return Output::None;
        }
        // The key breaks the candidate: `<-` and `<=` convert on any key, `:D` on a terminator only.
        if is_terminator(c)
            || (self.prefixes.contains(self.typed.as_str()) && !Self::waits_for_terminator(&self.typed))
        {
            return self.terminate(c, now);
        }
        self.typed.clear();
        Output::None
    }

    fn start(&mut self, c: char, now: Duration) -> Output {
        let can_start =
            self.last_input.is_none_or(|t| self.after_start_point || now.saturating_sub(t) > IDLE_GAP);
        let text = c.to_string();
        if !can_start || self.inside_code || !self.prefixes.contains(text.as_str()) {
            return Output::None;
        }
        self.typed = text;
        Output::Candidate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// Types `text` 50 ms apart after a space; returns the outputs of its keys.
    fn type_text(d: &mut EmoticonDetector, text: &str, from: u64) -> Vec<Output> {
        d.feed(Input::Space, ms(from));
        text.chars()
            .enumerate()
            .map(|(i, c)| {
                let input = match c {
                    ' ' => Input::Space,
                    '\n' => Input::Boundary,
                    c => Input::Char(c),
                };
                d.feed(input, ms(from + 50 * (i as u64 + 1)))
            })
            .collect()
    }

    fn convert(emoji: &str, typed: &str, deleting: usize, emitted: &str) -> Output {
        Output::Convert(Conversion {
            emoji: emoji.into(),
            typed: typed.into(),
            deleting,
            emitted: emitted.into(),
        })
    }

    fn last(text: &str) -> Output {
        type_text(&mut EmoticonDetector::new(true, true), text, 0).pop().unwrap()
    }

    #[test]
    fn converts() {
        assert_eq!(last(":)"), convert("🙂", ":)", 1, "🙂"));
        assert_eq!(last(":D,"), convert("😃", ":D", 2, "😃,"));
        assert_eq!(last("<->"), convert("↔", "<->", 2, "↔"));
        assert_eq!(last("<- "), convert("←", "<-", 2, "← "));
        assert_eq!(last("<=5"), convert("≤", "<=", 2, "≤5"));
        assert_eq!(last("-- "), convert("—", "--", 2, "— "));
        assert_eq!(last("a(:)"), convert("🙂", ":)", 1, "🙂"));
    }

    #[test]
    fn leaves_text_alone() {
        for text in [
            "a:) ",
            "http://x ",
            ":D\n",
            ":D\n ",
            "xDog ",
            "<30 ",
            "--help ",
            "--- ",
            "a->b ",
            "`:)` ",
            "5:30 ",
        ] {
            let outputs = type_text(&mut EmoticonDetector::new(true, true), text, 0);
            assert!(!outputs.iter().any(|o| matches!(o, Output::Convert(_))), "{text}");
        }
    }

    #[test]
    fn disabled_tables_never_convert() {
        let outputs = type_text(&mut EmoticonDetector::new(false, false), ":) -> ", 0);
        assert!(outputs.iter().all(|o| *o == Output::None));
        let outputs = type_text(&mut EmoticonDetector::new(true, false), "-> ", 0);
        assert!(outputs.iter().all(|o| *o == Output::None));
    }

    #[test]
    fn a_pause_cancels() {
        let mut d = EmoticonDetector::new(true, false);
        d.feed(Input::Space, ms(0));
        d.feed(Input::Char(':'), ms(50));
        d.feed(Input::Char(')'), ms(1250));
        assert_eq!(d.feed(Input::Space, ms(1300)), Output::None);
    }

    #[test]
    fn backspace_reverts_only_right_after() {
        for (between, expected) in
            [(false, Output::Revert { deleting: 2, text: "<3".into() }), (true, Output::None)]
        {
            let mut d = EmoticonDetector::new(true, false);
            // "❤️ ": the glyph (two scalars, one character) and the space.
            let Some(Output::Convert(c)) = type_text(&mut d, "<3 ", 0).pop() else { panic!() };
            d.record_conversion(c, ms(200));
            if between {
                d.feed(Input::Space, ms(300));
            }
            assert_eq!(d.feed(Input::Backspace, ms(500)), expected);
        }
    }

    #[test]
    fn after_a_reset_only_an_idle_gap_starts() {
        let mut d = EmoticonDetector::new(true, false);
        d.reset(Some(ms(5000)));
        d.feed(Input::Char(':'), ms(5050));
        assert_eq!(d.feed(Input::Char(')'), ms(5100)), Output::None);
        d.reset(Some(ms(10000)));
        d.feed(Input::Char(':'), ms(11500));
        assert_eq!(d.feed(Input::Char(')'), ms(11550)), convert("🙂", ":)", 1, "🙂"));
    }
}
