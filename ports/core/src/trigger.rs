//! Recognises the inline trigger (default `::`) in a key stream and tracks the query typed after it
//! (port of `TriggerDetector.swift`). Times are durations on any monotonic clock.

use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub enum Input {
    Char(char),
    /// Space, Return or Enter.
    Boundary,
    Backspace,
    /// Click, app switch, shortcut, navigation key, Tab. Never a start point.
    Reset,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    None,
    Open,
    Query(String),
    Close,
    /// The closing delimiter (last character of the sequence) after a non-empty query, e.g.
    /// `::smile:`. `typed_len` is the sequence plus the query, without the delimiter.
    Delimiter {
        query: String,
        typed_len: usize,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Idle,
    /// Sequence characters typed so far.
    Matching(usize),
    Active,
}

/// Longest query kept, so a pick never deletes more than the sequence plus this.
pub const MAX_QUERY_LEN: usize = 64;
const IDLE_GAP: Duration = Duration::from_secs(1);

pub struct TriggerDetector {
    sequence: Vec<char>,
    key_window: Duration,
    phase: Phase,
    /// `None` only at start.
    last_input: Option<Duration>,
    last_was_boundary: bool,
    query: String,
}

impl TriggerDetector {
    /// An empty `sequence` never triggers.
    pub fn new(sequence: &str, key_window: Duration) -> Self {
        Self {
            sequence: sequence.chars().collect(),
            key_window,
            phase: Phase::Idle,
            last_input: None,
            last_was_boundary: false,
            query: String::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.phase == Phase::Active
    }

    /// The query as typed.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Characters to delete on insert: the trigger sequence plus the (ASCII) query.
    pub fn typed_len(&self) -> usize {
        self.sequence.len() + self.query.len()
    }

    pub fn feed(&mut self, input: Input, now: Duration) -> Output {
        let output = match input {
            Input::Reset | Input::Boundary => {
                let was_active = self.is_active();
                self.idle();
                if was_active {
                    Output::Close
                } else {
                    Output::None
                }
            }
            Input::Backspace => self.backspace(),
            Input::Char(c) => self.char(c, now),
        };
        self.last_was_boundary = matches!(input, Input::Boundary);
        // A reset does not count as an input: the idle gap runs from the last key.
        if !matches!(input, Input::Reset) {
            self.last_input = Some(now);
        }
        output
    }

    fn backspace(&mut self) -> Output {
        match self.phase {
            Phase::Active if self.query.pop().is_some() => Output::Query(self.query.to_lowercase()),
            Phase::Active => {
                self.idle();
                Output::Close
            }
            Phase::Matching(_) => {
                self.idle();
                Output::None
            }
            Phase::Idle => Output::None,
        }
    }

    fn char(&mut self, c: char, now: Duration) -> Output {
        match self.phase {
            Phase::Active => {
                if is_query_char(c) && self.query.len() < MAX_QUERY_LEN {
                    self.query.push(c);
                    return Output::Query(self.query.to_lowercase());
                }
                let output = if self.sequence.last() == Some(&c) && !self.query.is_empty() {
                    Output::Delimiter { query: self.query.to_lowercase(), typed_len: self.typed_len() }
                } else {
                    Output::Close
                };
                self.idle();
                output
            }
            Phase::Matching(matched) => {
                let in_time = self.last_input.is_some_and(|t| now.saturating_sub(t) <= self.key_window);
                if in_time && self.sequence[matched] == c {
                    return self.advance(matched + 1);
                }
                self.idle();
                self.start(c, now)
            }
            Phase::Idle => self.start(c, now),
        }
    }

    fn start(&mut self, c: char, now: Duration) -> Output {
        let can_start =
            self.last_input.is_none_or(|t| self.last_was_boundary || now.saturating_sub(t) > IDLE_GAP);
        if can_start && self.sequence.first() == Some(&c) {
            self.advance(1)
        } else {
            Output::None
        }
    }

    fn advance(&mut self, matched: usize) -> Output {
        if matched == self.sequence.len() {
            self.phase = Phase::Active;
            self.query.clear();
            Output::Open
        } else {
            self.phase = Phase::Matching(matched);
            Output::None
        }
    }

    fn idle(&mut self) {
        self.phase = Phase::Idle;
        self.query.clear();
    }
}

/// Characters a query may contain; never allowed in a trigger sequence.
pub fn is_query_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn detector() -> TriggerDetector {
        TriggerDetector::new("::", ms(300))
    }

    fn open(d: &mut TriggerDetector, at: u64) {
        d.feed(Input::Boundary, ms(at));
        d.feed(Input::Char(':'), ms(at + 50));
        assert_eq!(d.feed(Input::Char(':'), ms(at + 100)), Output::Open);
    }

    #[test]
    fn identifier_with_colons_does_not_trigger() {
        let mut d = detector();
        for (i, c) in "std::vec".chars().enumerate() {
            assert_ne!(d.feed(Input::Char(c), ms(i as u64 * 50)), Output::Open);
        }
        assert!(!d.is_active());
    }

    #[test]
    fn trigger_after_space_opens_with_query() {
        let mut d = detector();
        open(&mut d, 0);
        d.feed(Input::Char('s'), ms(150));
        d.feed(Input::Char('m'), ms(200));
        assert_eq!(d.feed(Input::Char('I'), ms(250)), Output::Query("smi".into()));
        assert_eq!(d.typed_len(), 5);
        assert_eq!(d.feed(Input::Backspace, ms(300)), Output::Query("sm".into()));
        for i in 2..MAX_QUERY_LEN {
            assert_ne!(d.feed(Input::Char('a'), ms(350 + i as u64)), Output::Close);
        }
        assert_eq!(d.query().len(), MAX_QUERY_LEN);
        assert_eq!(d.feed(Input::Char('a'), ms(3000)), Output::Close);
    }

    #[test]
    fn slow_sequence_does_not_trigger() {
        let mut d = detector();
        d.feed(Input::Boundary, ms(0));
        d.feed(Input::Char(':'), ms(50));
        assert_eq!(d.feed(Input::Char(':'), ms(500)), Output::None);
        assert!(!d.is_active());
    }

    #[test]
    fn non_ascii_closes() {
        let mut d = detector();
        open(&mut d, 0);
        assert_eq!(d.feed(Input::Char('á'), ms(150)), Output::Close);
    }

    #[test]
    fn closing_delimiter() {
        let mut d = detector();
        open(&mut d, 0);
        for c in "smile".chars() {
            d.feed(Input::Char(c), ms(200));
        }
        let expected = Output::Delimiter { query: "smile".into(), typed_len: 7 };
        assert_eq!(d.feed(Input::Char(':'), ms(500)), expected);
        // An empty query closes.
        open(&mut d, 1000);
        assert_eq!(d.feed(Input::Char(':'), ms(1150)), Output::Close);
    }

    #[test]
    fn reset_is_not_a_start_point_but_an_idle_gap_is() {
        let mut d = detector();
        d.feed(Input::Char('a'), ms(0));
        d.feed(Input::Reset, ms(100));
        d.feed(Input::Char(':'), ms(200));
        assert_eq!(d.feed(Input::Char(':'), ms(250)), Output::None);
        d.feed(Input::Char(':'), ms(2000));
        assert_eq!(d.feed(Input::Char(':'), ms(2050)), Output::Open);
    }

    #[test]
    fn empty_and_single_character_sequences() {
        let mut d = TriggerDetector::new("", ms(300));
        assert_eq!(d.feed(Input::Char(':'), ms(0)), Output::None);
        let mut d = TriggerDetector::new(";", ms(300));
        assert_eq!(d.feed(Input::Char(';'), ms(0)), Output::Open);
    }
}
