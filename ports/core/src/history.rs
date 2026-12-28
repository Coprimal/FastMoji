//! Usage history: count × exponential decay with a 7-day half-life (port of `FrecencyStore.swift`).
//! Times are seconds since 1970.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

const HALF_LIFE_DAYS: f64 = 7.0;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Entry {
    count: u32,
    last_used: f64,
}

#[derive(Default)]
pub struct History {
    entries: HashMap<String, Entry>,
    /// `None` keeps the history in memory only.
    path: Option<PathBuf>,
    dirty: bool,
}

impl History {
    /// An unreadable or broken file gives an empty history.
    pub fn load(path: PathBuf) -> Self {
        let entries =
            std::fs::read(&path).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default();
        Self { entries, path: Some(path), dirty: false }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn record(&mut self, emoji: &str, now: f64) {
        let entry = self.entries.entry(emoji.to_owned()).or_insert(Entry { count: 0, last_used: now });
        entry.count = entry.count.saturating_add(1);
        entry.last_used = now;
        self.dirty = true;
    }

    pub fn score(&self, emoji: &str, now: f64) -> f64 {
        self.entries.get(emoji).map_or(0.0, |e| {
            let age_days = (now - e.last_used).max(0.0) / 86_400.0;
            f64::from(e.count) * 0.5f64.powf(age_days / HALF_LIFE_DAYS)
        })
    }

    /// Every used emoji, best score first; ties go to the most recently used.
    pub fn ranked(&self, now: f64) -> Vec<&str> {
        let mut ranked: Vec<_> =
            self.entries.iter().map(|(k, e)| (self.score(k, now), e.last_used, k.as_str())).collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.total_cmp(&a.1)).then(a.2.cmp(b.2)));
        ranked.into_iter().map(|(.., k)| k).collect()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.dirty = true;
    }

    /// Writes pending changes. Not done by `record`, which runs inside the keyboard hook on Windows.
    pub fn flush(&mut self) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        if let (Some(path), Ok(data)) = (&self.path, serde_json::to_vec(&self.entries)) {
            // Losing a history update is not worth interrupting the user.
            let _ = crate::settings::write_atomically(path, &data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: f64 = 86_400.0;

    #[test]
    fn score_halves_every_week_and_ranks() {
        let mut h = History::default();
        h.record("a", 0.0);
        h.record("a", 0.0);
        h.record("b", 7.0 * DAY);
        assert!((h.score("a", 7.0 * DAY) - 1.0).abs() < 1e-9);
        // Equal scores: the most recent first.
        assert_eq!(h.ranked(7.0 * DAY), ["b", "a"]);
        assert_eq!(h.score("never", 0.0), 0.0);
    }

    #[test]
    fn survives_a_reload_and_a_broken_file() {
        let dir = crate::settings::tests::TempDir::new("history");
        let path = dir.0.join("history.json");
        let mut history = History::load(path.clone());
        history.record("😀", 1.0);
        history.flush();
        assert_eq!(History::load(path.clone()).ranked(1.0), ["😀"]);
        std::fs::write(&path, "{oops").unwrap();
        assert!(History::load(path).is_empty());
    }
}
