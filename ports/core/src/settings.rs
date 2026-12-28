//! User settings, stored as one JSON file (port of `AppSettings.swift`).

use crate::catalog::Kind;
use crate::trigger::{is_query_char, MAX_QUERY_LEN};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// What happens when an emoji is picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PickAction {
    Insert,
    Copy,
    InsertAndCopy,
}

impl PickAction {
    pub const ALL: [(PickAction, &'static str); 3] = [
        (PickAction::Insert, "Insert"),
        (PickAction::Copy, "Copy"),
        (PickAction::InsertAndCopy, "Insert & Copy"),
    ];
}

/// How an emoji is put into the focused app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InsertionMethod {
    Type,
    Paste,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SkinTone {
    None,
    Light,
    MediumLight,
    Medium,
    MediumDark,
    Dark,
}

impl SkinTone {
    pub const ALL: [(SkinTone, &'static str); 6] = [
        (SkinTone::None, "👋 Default"),
        (SkinTone::Light, "👋🏻 Light"),
        (SkinTone::MediumLight, "👋🏼 Medium-Light"),
        (SkinTone::Medium, "👋🏽 Medium"),
        (SkinTone::MediumDark, "👋🏾 Medium-Dark"),
        (SkinTone::Dark, "👋🏿 Dark"),
    ];

    /// The Fitzpatrick modifier, `None` for the default yellow.
    pub fn modifier(self) -> Option<char> {
        match self {
            SkinTone::None => None,
            SkinTone::Light => Some('\u{1F3FB}'),
            SkinTone::MediumLight => Some('\u{1F3FC}'),
            SkinTone::Medium => Some('\u{1F3FD}'),
            SkinTone::MediumDark => Some('\u{1F3FE}'),
            SkinTone::Dark => Some('\u{1F3FF}'),
        }
    }
}

/// The kinds of content shown in the pickers and search.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kinds {
    pub emoji: bool,
    pub symbols: bool,
    pub kaomoji: bool,
}

impl Kinds {
    pub const ALL: Kinds = Kinds { emoji: true, symbols: true, kaomoji: true };

    pub fn contains(self, kind: Kind) -> bool {
        match kind {
            Kind::Emoji => self.emoji,
            Kind::Symbol => self.symbols,
            Kind::Kaomoji => self.kaomoji,
        }
    }
}

/// A user-defined `::alias:` that inserts `text`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomAlias {
    pub alias: String,
    pub text: String,
}

/// A key combination. `key` is a character of the unshifted key (`;`, `e`) or a name from
/// [`Hotkey::NAMED_KEYS`]; each port maps it to its own key codes. Stored as text (`Ctrl+;`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Super / Windows key.
    pub meta: bool,
    pub key: String,
}

impl Hotkey {
    pub const NAMED_KEYS: &'static [&'static str] = &[
        "Space", "Insert", "Pause", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
    ];

    /// `Ctrl+;` or `Super+Shift+E`. Needs Ctrl, Alt or Super: Shift alone would swallow typing.
    pub fn parse(text: &str) -> Option<Hotkey> {
        let mut hotkey = Hotkey { ctrl: false, alt: false, shift: false, meta: false, key: String::new() };
        // The key itself may be "+".
        let (modifiers, key) = match text.trim().strip_suffix("++") {
            Some(rest) => (rest, "+"),
            None => text.trim().rsplit_once('+')?,
        };
        for modifier in modifiers.split('+') {
            match modifier.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" => hotkey.ctrl = true,
                "alt" => hotkey.alt = true,
                "shift" => hotkey.shift = true,
                "super" | "win" | "meta" => hotkey.meta = true,
                _ => return None,
            }
        }
        let key = key.trim();
        let mut chars = key.chars();
        hotkey.key = match (chars.next(), chars.next()) {
            (Some(c), None) if !c.is_control() && !c.is_whitespace() => c.to_lowercase().collect(),
            _ => Self::NAMED_KEYS.iter().find(|n| n.eq_ignore_ascii_case(key))?.to_string(),
        };
        (hotkey.ctrl || hotkey.alt || hotkey.meta).then_some(hotkey)
    }
}

impl std::fmt::Display for Hotkey {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let meta = if cfg!(windows) { "Win+" } else { "Super+" };
        for (on, name) in
            [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+"), (self.meta, meta)]
        {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(
            &self
                .key
                .to_uppercase()
                .replace("SPACE", "Space")
                .replace("INSERT", "Insert")
                .replace("PAUSE", "Pause"),
        )
    }
}

impl TryFrom<String> for Hotkey {
    type Error = String;
    fn try_from(text: String) -> Result<Self, String> {
        Hotkey::parse(&text).ok_or_else(|| format!("invalid shortcut: {text}"))
    }
}

impl From<Hotkey> for String {
    fn from(hotkey: Hotkey) -> String {
        hotkey.to_string()
    }
}

pub const DEFAULT_TRIGGER: &str = "::";
pub const TRIGGER_WINDOW_MS: std::ops::RangeInclusive<u32> = 100..=1000;
pub const MAX_ALIAS_TEXT_LEN: usize = 200;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub inline_enabled: bool,
    pub trigger_sequence: String,
    /// Max delay between the trigger characters.
    pub trigger_window_ms: u32,
    pub inline_action: PickAction,
    pub hotkey_enabled: bool,
    pub hotkey: Hotkey,
    pub hotkey_action: PickAction,
    pub tray_enabled: bool,
    pub tray_action: PickAction,
    pub insertion_method: InsertionMethod,
    pub skin_tone: SkinTone,
    pub kinds: Kinds,
    pub emoticons_enabled: bool,
    pub text_arrows_enabled: bool,
    pub custom_aliases: Vec<CustomAlias>,
    /// Apps where nothing fires: the window class on Linux, the program file name on Windows.
    pub ignored_apps: Vec<String>,
    /// End of a pause in seconds since 1970, 0 when not paused.
    pub paused_until: f64,
    pub welcome_shown: bool,
}

impl Default for Settings {
    fn default() -> Self {
        // Windows reserves Win+; for its own emoji panel.
        let hotkey = if cfg!(windows) { "Ctrl+;" } else { "Super+;" };
        Self {
            inline_enabled: true,
            trigger_sequence: DEFAULT_TRIGGER.into(),
            trigger_window_ms: 300,
            inline_action: PickAction::Insert,
            hotkey_enabled: true,
            hotkey: Hotkey::parse(hotkey).expect("valid default"),
            hotkey_action: PickAction::Insert,
            tray_enabled: true,
            tray_action: PickAction::Copy,
            insertion_method: InsertionMethod::Type,
            skin_tone: SkinTone::None,
            kinds: Kinds::ALL,
            emoticons_enabled: false,
            text_arrows_enabled: false,
            custom_aliases: vec![],
            ignored_apps: vec![],
            paused_until: 0.0,
            welcome_shown: false,
        }
    }
}

impl Settings {
    /// Reads JSON leniently: each missing or invalid setting falls back to its default alone.
    pub fn from_json(text: &str) -> Settings {
        let mut merged = serde_json::to_value(Settings::default()).expect("settings serialize");
        if let Ok(Value::Object(stored)) = serde_json::from_str::<Value>(text) {
            for (key, value) in stored {
                let Some(previous) = merged.get(&key).cloned() else { continue };
                merged[&key] = value;
                if Settings::deserialize(&merged).is_err() {
                    merged[&key] = previous;
                }
            }
        }
        let mut settings = Settings::deserialize(&merged).unwrap_or_default();
        settings.sanitize();
        settings
    }

    pub fn load(path: &Path) -> Settings {
        std::fs::read_to_string(path).map(|text| Self::from_json(&text)).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        write_atomically(path, serde_json::to_string_pretty(self)?.as_bytes())
    }

    /// Restores every rule the settings window enforces, for hand-edited files.
    pub fn sanitize(&mut self) {
        if !is_valid_trigger(&self.trigger_sequence) {
            self.trigger_sequence = DEFAULT_TRIGGER.into();
        }
        self.trigger_window_ms =
            self.trigger_window_ms.clamp(*TRIGGER_WINDOW_MS.start(), *TRIGGER_WINDOW_MS.end());
        if !(self.kinds.emoji || self.kinds.symbols || self.kinds.kaomoji) {
            self.kinds = Kinds::ALL;
        }
        // At least one way to open the picker.
        if !(self.inline_enabled || self.hotkey_enabled || self.tray_enabled) {
            self.tray_enabled = true;
        }
        let mut seen = HashSet::new();
        self.custom_aliases
            .retain(|a| is_valid_custom_alias(&a.alias, &a.text) && seen.insert(a.alias.clone()));
        let mut seen = HashSet::new();
        self.ignored_apps.retain(|a| !a.trim().is_empty() && seen.insert(a.to_lowercase()));
    }

    pub fn is_app_ignored(&self, app: &str) -> bool {
        self.ignored_apps.iter().any(|a| a.eq_ignore_ascii_case(app))
    }

    pub fn is_paused(&self, now: f64) -> bool {
        self.paused_until > now
    }
}

/// Seconds since 1970.
pub fn unix_now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// 1 to 3 printable characters that can never be part of a query.
pub fn is_valid_trigger(sequence: &str) -> bool {
    (1..=3).contains(&sequence.chars().count())
        && !sequence.chars().any(|c| c.is_whitespace() || c.is_control() || is_query_char(c))
}

/// Alias: 1 to 64 lowercase query characters, so `::alias:` can be typed. Text: not blank, one line
/// without control characters, at most 200 UTF-16 units.
pub fn is_valid_custom_alias(alias: &str, text: &str) -> bool {
    let alias_ok = (1..=MAX_QUERY_LEN).contains(&alias.len())
        && alias.chars().all(|c| is_query_char(c) && !c.is_ascii_uppercase());
    let text_ok = !text.trim().is_empty()
        && !text.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        && text.encode_utf16().count() <= MAX_ALIAS_TEXT_LEN;
    alias_ok && text_ok
}

/// Replaces `path` in one step, so a crash never leaves half a file.
pub fn write_atomically(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A directory removed when dropped.
    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("fastmoji-test-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn hotkeys_parse_print_and_need_a_modifier() {
        for text in ["Ctrl+;", "Ctrl+Alt+Shift+E", "Alt+Space", "Ctrl++", "Ctrl+F12"] {
            assert_eq!(Hotkey::parse(text).unwrap().to_string(), text);
        }
        assert!(Hotkey::parse("win+.").unwrap().meta);
        assert_eq!(Hotkey::parse("ctrl + E").unwrap().key, "e");
        for text in ["", "e", "Shift+A", "Ctrl+", "Ctrl+Nope", "Hyper+A"] {
            assert!(Hotkey::parse(text).is_none(), "{text}");
        }
    }

    #[test]
    fn round_trips_through_a_file() {
        let dir = TempDir::new("settings");
        let path = dir.0.join("nested/settings.json");
        let settings = Settings {
            trigger_sequence: ";;".into(),
            custom_aliases: vec![CustomAlias { alias: "shrug".into(), text: r"¯\_(ツ)_/¯".into() }],
            skin_tone: SkinTone::MediumDark,
            ..Default::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        assert_eq!(Settings::load(&dir.0.join("missing.json")), Settings::default());
    }

    #[test]
    fn one_bad_value_does_not_lose_the_others() {
        let s = Settings::from_json(
            r#"{"hotkey":"A","skinTone":"purple","triggerSequence":"ab","triggerWindowMs":5,
                "emoticonsEnabled":true,"unknown":1,"kinds":{"emoji":false,"symbols":false,"kaomoji":false},
                "inlineEnabled":false,"hotkeyEnabled":false,"trayEnabled":false,
                "customAliases":[{"alias":"Bad Alias","text":"x"},{"alias":"ok","text":"1"},{"alias":"ok","text":"2"}]}"#,
        );
        let d = Settings::default();
        assert_eq!((s.hotkey, s.skin_tone, s.trigger_sequence), (d.hotkey, d.skin_tone, d.trigger_sequence));
        assert_eq!(s.trigger_window_ms, 100);
        assert!(s.emoticons_enabled && s.tray_enabled);
        assert_eq!(s.kinds, Kinds::ALL);
        assert_eq!(s.custom_aliases, [CustomAlias { alias: "ok".into(), text: "1".into() }]);
        assert_eq!(Settings::from_json("garbage"), Settings::default());
    }

    #[test]
    fn custom_alias_validation() {
        assert!(is_valid_custom_alias("shrug", r"¯\_(ツ)_/¯"));
        assert!(is_valid_custom_alias("family", "👨‍👩‍👧"));
        assert!(!is_valid_custom_alias("Shrug", "🤷"));
        assert!(!is_valid_custom_alias("shr:ug", "🤷"));
        assert!(!is_valid_custom_alias("shrug", "line one\nline two"));
        assert!(!is_valid_custom_alias("long", &"😀".repeat(101)));
        assert!(!is_valid_custom_alias("blank", "  "));
    }

    #[test]
    fn trigger_validation() {
        assert!(is_valid_trigger("::") && is_valid_trigger(";") && is_valid_trigger("**/"));
        for bad in ["", "::::", "a:", ": ", "+", ":\n"] {
            assert!(!is_valid_trigger(bad), "{bad:?}");
        }
    }
}
