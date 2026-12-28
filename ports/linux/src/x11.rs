//! X11: watching keys (RECORD), grabbing the hotkey and the inline panel's navigation keys, typing
//! (XTEST), and looking up the active window.
//!
//! RECORD reports every key press with its modifiers but cannot hold one back, so characters always
//! reach the focused app. Grabbed keys are delivered frozen: [`X11::swallow`] keeps one from the app
//! and [`X11::replay`] hands it over.

use fastmoji_core::settings::Hotkey;
use gtk::gdk;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::record::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::x11_utils::TryParse;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW,
        _NET_WM_PID,
        _NET_SUPPORTED,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct KeyEvent {
    pub code: u8,
    pub state: u16,
    /// Server time in milliseconds.
    pub time: u32,
    pub pressed: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Input {
    Key(KeyEvent),
    ButtonPress {
        x: i16,
        y: i16,
        time: u32,
    },
    /// A grabbed key: the keyboard is frozen until `swallow` or `replay`.
    Grabbed(KeyEvent),
    ActiveWindowChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Bounds {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

/// The app that has the focus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub window: Window,
    /// `WM_CLASS` class: what "ignored apps" lists.
    pub class: String,
    pub pid: Option<u32>,
    pub bounds: Bounds,
}

/// Caps Lock and Num Lock must not keep a grab from matching.
const LOCKS: [u16; 4] = [0, 2, 16, 18];
const SHORTCUT_MODIFIERS: u16 = 4 | 8 | 64;

const NAVIGATION_KEYS: [u32; 9] = [
    0xff0d, // Return
    0xff8d, // KP_Enter
    0xff09, // Tab
    0xfe20, // ISO_Left_Tab
    0xff1b, // Escape
    0xff51, // Left
    0xff52, // Up
    0xff53, // Right
    0xff54, // Down
];
const BACKSPACE: u32 = 0xff08;

/// Terminals paste with Ctrl+Shift+V.
const TERMINALS: &[&str] = &[
    "alacritty",
    "com.mitchellh.ghostty",
    "cool-retro-term",
    "deepin-terminal",
    "foot",
    "gnome-terminal",
    "gnome-terminal-server",
    "guake",
    "kgx",
    "kitty",
    "konsole",
    "lxterminal",
    "mate-terminal",
    "org.gnome.console",
    "org.gnome.ptyxis",
    "org.wezfurlong.wezterm",
    "ptyxis",
    "qterminal",
    "terminator",
    "terminology",
    "tilda",
    "tilix",
    "xfce4-terminal",
    "yakuake",
];

/// These have no shortcut for the clipboard (Shift+Insert pastes the selection): always typed into.
const NO_PASTE: &[&str] = &["rxvt", "st-256color", "urxvt", "uxterm", "xterm"];

fn is_in(list: &[&str], class: &str) -> bool {
    list.iter().any(|c| c.eq_ignore_ascii_case(class))
}

pub fn is_terminal(class: &str) -> bool {
    is_in(TERMINALS, class)
}

pub fn can_paste(class: &str) -> bool {
    !is_in(NO_PASTE, class)
}

pub struct X11 {
    conn: Arc<RustConnection>,
    root: Window,
    atoms: Atoms,
    has_ewmh: bool,
    hotkey: RefCell<Vec<(u8, u16)>>,
    navigation: RefCell<Vec<(u8, u16)>>,
    /// Keys we typed that RECORD has yet to report back.
    expected: RefCell<VecDeque<(u8, Instant)>>,
    /// Unused key codes we mapped to a character, least recently used first.
    borrowed: RefCell<Vec<(u8, u32)>>,
    /// Keys held down, to tell auto-repeat from a new press.
    down: RefCell<HashMap<u8, u32>>,
    last_release: Cell<(u8, u32)>,
}

impl X11 {
    /// Connects and starts the two reader threads. `send` runs on them after each queued input.
    pub fn start(inputs: Sender<Input>, wake: fn()) -> Result<X11> {
        let (conn, screen) = RustConnection::connect(None)?;
        let conn = Arc::new(conn);
        let root = conn.setup().roots[screen].root;
        for extension in [record::X11_EXTENSION_NAME, "XTEST"] {
            if conn.extension_information(extension)?.is_none() {
                return Err(format!("the X server lacks the {extension} extension").into());
            }
        }
        let atoms = Atoms::new(&conn)?.reply()?;
        let attributes = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        conn.change_window_attributes(root, &attributes)?.check()?;

        let supported =
            conn.get_property(false, root, atoms._NET_SUPPORTED, AtomEnum::ATOM, 0, 1024)?.reply()?;
        let has_ewmh = supported.value32().is_some_and(|mut a| a.any(|a| a == atoms._NET_ACTIVE_WINDOW));

        start_recording(&conn, inputs.clone(), wake)?;
        let reader = conn.clone();
        std::thread::spawn(move || {
            while let Ok(event) = reader.wait_for_event() {
                let input = match event {
                    Event::KeyPress(e) => Input::Grabbed(key_event(&e, true)),
                    Event::KeyRelease(_) => continue,
                    Event::PropertyNotify(e) if e.atom == atoms._NET_ACTIVE_WINDOW => {
                        Input::ActiveWindowChanged
                    }
                    _ => continue,
                };
                if inputs.send(input).is_err() {
                    return;
                }
                wake();
            }
        });
        Ok(X11 {
            conn,
            root,
            atoms,
            has_ewmh,
            hotkey: RefCell::default(),
            navigation: RefCell::default(),
            expected: RefCell::default(),
            borrowed: RefCell::default(),
            down: RefCell::default(),
            last_release: Cell::default(),
        })
    }

    // Watching

    /// True for the echo of a key typed by [`type_text`](Self::type_text).
    pub fn is_own(&self, event: &KeyEvent) -> bool {
        let mut expected = self.expected.borrow_mut();
        while expected.front().is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(2)) {
            expected.pop_front();
        }
        let own = expected.front().is_some_and(|(code, _)| *code == event.code);
        if own {
            expected.pop_front();
        }
        own
    }

    /// Records the press or release and tells whether it is an auto-repeat: a press of a key that is
    /// already down, or released at the very same time.
    pub fn is_repeat(&self, event: &KeyEvent) -> bool {
        let mut down = self.down.borrow_mut();
        if !event.pressed {
            down.remove(&event.code);
            self.last_release.set((event.code, event.time));
            return false;
        }
        down.insert(event.code, event.time).is_some() || self.last_release.get() == (event.code, event.time)
    }

    // Grabs

    /// Grabs the picker shortcut, `None` to release it. False when the key is not on this keyboard
    /// or another app already owns the shortcut.
    pub fn grab_hotkey(&self, hotkey: Option<&Hotkey>) -> bool {
        self.ungrab(&self.hotkey);
        let Some(hotkey) = hotkey else { return true };
        let mut modifiers = 0;
        for (on, mask) in [(hotkey.shift, 1), (hotkey.ctrl, 4), (hotkey.alt, 8), (hotkey.meta, 64)] {
            if on {
                modifiers |= mask;
            }
        }
        let mut chars = hotkey.key.chars();
        let keysym = match (chars.next(), chars.next()) {
            (Some(c), None) => unsafe { gdk::ffi::gdk_unicode_to_keyval(c as u32) },
            _ if hotkey.key == "Space" => 0x20,
            _ => *gdk::keys::Key::from_name(&hotkey.key),
        };
        let Some(code) = self.keymap().and_then(|m| m.code_of(keysym)) else { return false };
        self.grab(&self.hotkey, &[code], &[modifiers])
    }

    pub fn is_hotkey(&self, event: &KeyEvent) -> bool {
        self.hotkey
            .borrow()
            .iter()
            .any(|&(code, mods)| code == event.code && mods & !18 == event.state & (1 | SHORTCUT_MODIFIERS))
    }

    pub fn grab_navigation(&self) {
        let Some(keymap) = self.keymap() else { return };
        let codes: Vec<u8> = NAVIGATION_KEYS.iter().filter_map(|k| keymap.code_of(*k)).collect();
        self.grab(&self.navigation, &codes, &[0, 1]);
    }

    pub fn ungrab_navigation(&self) {
        self.ungrab(&self.navigation);
    }

    fn grab(&self, grabs: &RefCell<Vec<(u8, u16)>>, codes: &[u8], modifiers: &[u16]) -> bool {
        let mut wanted = Vec::new();
        for &code in codes {
            for lock in LOCKS {
                wanted.extend(modifiers.iter().map(|m| (code, m | lock)));
            }
        }
        wanted.sort_unstable();
        wanted.dedup();
        let cookies: Vec<_> = wanted
            .into_iter()
            .map(|(code, mods)| {
                let mods16 = ModMask::from(mods);
                let sync = GrabMode::SYNC;
                (self.conn.grab_key(false, self.root, mods16, code, GrabMode::ASYNC, sync), code, mods)
            })
            .collect();
        let mut all = true;
        for (cookie, code, mods) in cookies {
            match cookie.map(|c| c.check()) {
                Ok(Ok(())) => grabs.borrow_mut().push((code, mods)),
                _ => all = false,
            }
        }
        all
    }

    fn ungrab(&self, grabs: &RefCell<Vec<(u8, u16)>>) {
        for (code, mods) in grabs.borrow_mut().drain(..) {
            let _ = self.conn.ungrab_key(code, self.root, ModMask::from(mods));
        }
        let _ = self.conn.flush();
    }

    /// Keeps the grabbed key from the app. The grab ends now rather than when the key is released,
    /// or it would catch the keys we type next.
    pub fn swallow(&self) {
        let _ = self.conn.allow_events(Allow::ASYNC_KEYBOARD, x11rb::CURRENT_TIME);
        let _ = self.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
        let _ = self.conn.flush();
    }

    /// Hands the grabbed key to the app as if there were no grab.
    pub fn replay(&self) {
        let _ = self.conn.allow_events(Allow::REPLAY_KEYBOARD, x11rb::CURRENT_TIME);
        let _ = self.conn.flush();
    }

    // Windows

    /// False without a (modern) window manager: `ActiveWindowChanged` never comes.
    pub fn reports_focus_changes(&self) -> bool {
        self.has_ewmh
    }

    pub fn active_target(&self) -> Option<Target> {
        let window = if self.has_ewmh {
            let kind = AtomEnum::WINDOW;
            let cookie =
                self.conn.get_property(false, self.root, self.atoms._NET_ACTIVE_WINDOW, kind, 0, 1).ok()?;
            cookie.reply().ok()?.value32()?.next().filter(|w| *w != 0)?
        } else {
            self.focused_toplevel()?
        };
        let geometry = self.conn.get_geometry(window).ok()?.reply().ok()?;
        let origin = self.conn.translate_coordinates(window, self.root, 0, 0).ok()?.reply().ok()?;
        let pid =
            self.conn.get_property(false, window, self.atoms._NET_WM_PID, AtomEnum::CARDINAL, 0, 1).ok()?;
        Some(Target {
            window,
            class: self.class_of(window).unwrap_or_default(),
            pid: pid.reply().ok().and_then(|r| r.value32()?.next()),
            bounds: Bounds {
                x: origin.dst_x.into(),
                y: origin.dst_y.into(),
                width: geometry.width.into(),
                height: geometry.height.into(),
            },
        })
    }

    fn class_of(&self, window: Window) -> Option<String> {
        let reply =
            self.conn.get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256).ok()?;
        let value = reply.reply().ok()?.value;
        let class = value.split(|b| *b == 0).nth(1)?;
        (!class.is_empty()).then(|| String::from_utf8_lossy(class).into_owned())
    }

    /// Without a window manager: the closest ancestor of the focused window that has a class.
    fn focused_toplevel(&self) -> Option<Window> {
        let mut window = self.conn.get_input_focus().ok()?.reply().ok()?.focus;
        while window > 1 && window != self.root {
            if self.class_of(window).is_some() {
                return Some(window);
            }
            window = self.conn.query_tree(window).ok()?.reply().ok()?.parent;
        }
        None
    }

    /// Asks the window manager to give `window` the focus (or takes it, without one).
    pub fn activate(&self, window: Window, time: u32) {
        if self.has_ewmh {
            let data = [2, time, 0, 0, 0];
            let message = ClientMessageEvent::new(32, window, self.atoms._NET_ACTIVE_WINDOW, data);
            let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
            let _ = self.conn.send_event(false, self.root, mask, message);
        } else {
            let _ = self.conn.set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME);
        }
        let _ = self.conn.flush();
    }

    // Typing

    fn keymap(&self) -> Option<Keymap> {
        let setup = self.conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let reply = self.conn.get_keyboard_mapping(min, max - min + 1).ok()?.reply().ok()?;
        Some(Keymap { min, width: reply.keysyms_per_keycode.into(), keysyms: reply.keysyms })
    }

    /// Presses Backspace `delete` times, then types `text`. Characters are typed through unused key
    /// codes, mapped to them for the occasion.
    pub fn type_text(&self, delete: usize, text: &str) -> Result<()> {
        let keymap = self.keymap().ok_or("no keyboard mapping")?;
        let backspace = keymap.code_of(BACKSPACE).ok_or("no Backspace key")?;
        let unused = keymap.unused_codes(&self.borrowed.borrow());
        if unused.is_empty() && !text.is_empty() {
            return Err("no unused key code to type with".into());
        }
        let keysyms: Vec<u32> = text.chars().map(keysym_of).collect();

        // Backspace itself may still be held: it undoes a conversion.
        self.release_held(&keymap, |keysym| is_shortcut_modifier(keysym) || keysym == BACKSPACE)?;
        // At once: the next key the user types must not come in between.
        (0..delete).try_for_each(|_| self.press(backspace))?;
        self.conn.flush()?;
        for run in runs(&keysyms, unused.len()) {
            let codes = self.borrow_codes(&keymap, &unused, run)?;
            for keysym in run {
                self.press(codes[keysym])?;
            }
            self.conn.sync()?;
        }
        self.conn.sync()?;
        Ok(())
    }

    /// Presses Ctrl+V, or Ctrl+Shift+V in a terminal.
    pub fn press_paste(&self, in_terminal: bool) -> Result<()> {
        let keymap = self.keymap().ok_or("no keyboard mapping")?;
        let code = |keysym: u32| keymap.code_of(keysym).ok_or("no such key");
        self.release_held(&keymap, |keysym| is_shortcut_modifier(keysym) || is_shift(keysym))?;
        let mut keys = vec![code(0xffe3)?]; // Control_L
        if in_terminal {
            keys.push(code(0xffe1)?); // Shift_L
        }
        keys.push(code('v' as u32)?);
        for &key in &keys {
            self.fake(key, true)?;
        }
        for &key in keys.iter().rev() {
            self.fake(key, false)?;
        }
        self.conn.sync()?;
        Ok(())
    }

    /// Maps each distinct keysym of `run` to an unused key code, reusing earlier mappings.
    fn borrow_codes(&self, keymap: &Keymap, unused: &[u8], run: &[u32]) -> Result<HashMap<u32, u8>> {
        let mut borrowed = self.borrowed.borrow_mut();
        // Another program (setxkbmap) may have replaced the mapping meanwhile.
        borrowed.retain(|(code, keysym)| unused.contains(code) && keymap.first(*code) == *keysym);
        let mut codes = HashMap::new();
        for &keysym in run {
            if codes.contains_key(&keysym) {
                continue;
            }
            let code = match borrowed.iter().position(|(_, k)| *k == keysym) {
                Some(i) => borrowed.remove(i).0,
                None => {
                    // A code never mapped, else the one used longest ago. Apps are told about the
                    // mapping before they get the key, but read it when they handle that: a recent
                    // one must not change under them.
                    let free = unused.iter().find(|c| !borrowed.iter().any(|(b, _)| b == *c));
                    let code = free.copied().unwrap_or_else(|| borrowed.remove(0).0);
                    self.conn.change_keyboard_mapping(1, code, 2, &[keysym, keysym])?;
                    code
                }
            };
            borrowed.push((code, keysym));
            codes.insert(keysym, code);
        }
        Ok(codes)
    }

    /// Releases the held keys that would change what ours do, such as modifiers turning them into
    /// shortcuts. They are not pressed again: the user may have let go meanwhile, leaving them stuck.
    fn release_held(&self, keymap: &Keymap, which: impl Fn(u32) -> bool) -> Result<()> {
        let down = self.conn.query_keymap()?.reply()?.keys;
        for (code, row) in keymap.rows() {
            let is_down = (down[usize::from(code / 8)] >> (code % 8)) & 1 == 1;
            if is_down && which(row[0]) {
                self.fake(code, false)?;
            }
        }
        Ok(())
    }

    fn press(&self, code: u8) -> Result<()> {
        self.fake(code, true)?;
        self.fake(code, false)
    }

    fn fake(&self, code: u8, pressed: bool) -> Result<()> {
        let kind = if pressed { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT };
        if pressed {
            self.expected.borrow_mut().push_back((code, Instant::now()));
        }
        self.conn.xtest_fake_input(kind, code, x11rb::CURRENT_TIME, x11rb::NONE, 0, 0, 0)?;
        Ok(())
    }

    /// Gives the borrowed key codes back. Call on exit.
    pub fn shutdown(&self) {
        for (code, _) in self.borrowed.borrow_mut().drain(..) {
            let _ = self.conn.change_keyboard_mapping(1, code, 1, &[0]);
        }
        let _ = self.conn.sync();
    }
}

fn is_shift(keysym: u32) -> bool {
    matches!(keysym, 0xffe1 | 0xffe2)
}

/// Control, Meta, Alt, Super and Hyper, left and right.
fn is_shortcut_modifier(keysym: u32) -> bool {
    matches!(keysym, 0xffe3 | 0xffe4 | 0xffe7..=0xffee)
}

struct Keymap {
    min: u8,
    width: usize,
    keysyms: Vec<u32>,
}

impl Keymap {
    fn rows(&self) -> impl Iterator<Item = (u8, &[u32])> {
        self.keysyms.chunks(self.width).enumerate().map(|(i, row)| (self.min + i as u8, row))
    }

    fn first(&self, code: u8) -> u32 {
        self.keysyms.get(usize::from(code - self.min) * self.width).copied().unwrap_or(0)
    }

    fn codes_of(&self, keysym: u32) -> impl Iterator<Item = u8> + '_ {
        self.rows().filter(move |(_, row)| row.contains(&keysym)).map(|(code, _)| code)
    }

    /// Prefers a key that types `keysym` unshifted.
    fn code_of(&self, keysym: u32) -> Option<u8> {
        let plain = self.rows().find(|(_, row)| row[0] == keysym).map(|(code, _)| code);
        plain.or_else(|| self.codes_of(keysym).next())
    }

    /// Codes without a keysym, or `borrowed` by us and unchanged since.
    fn unused_codes(&self, borrowed: &[(u8, u32)]) -> Vec<u8> {
        self.rows()
            .filter(|(code, row)| row.iter().all(|k| *k == 0) || borrowed.contains(&(*code, row[0])))
            .map(|(code, _)| code)
            .collect()
    }
}

/// Latin-1 keysyms are the characters themselves; the others are offset.
fn keysym_of(c: char) -> u32 {
    match c as u32 {
        code @ (0x20..=0x7e | 0xa0..=0xff) => code,
        code => 0x0100_0000 | code,
    }
}

/// Splits `keysyms` into runs of at most `max` distinct ones.
fn runs(keysyms: &[u32], max: usize) -> Vec<&[u32]> {
    let mut runs = Vec::new();
    let mut start = 0;
    let mut distinct: Vec<u32> = Vec::new();
    for (i, keysym) in keysyms.iter().enumerate() {
        if distinct.contains(keysym) {
            continue;
        }
        if distinct.len() == max {
            runs.push(&keysyms[start..i]);
            start = i;
            distinct.clear();
        }
        distinct.push(*keysym);
    }
    if start < keysyms.len() {
        runs.push(&keysyms[start..]);
    }
    runs
}

fn key_event(e: &KeyPressEvent, pressed: bool) -> KeyEvent {
    KeyEvent { code: e.detail, state: e.state.into(), time: e.time, pressed }
}

/// Reports every key and button event on a connection of its own.
fn start_recording(control: &RustConnection, inputs: Sender<Input>, wake: fn()) -> Result<()> {
    let empty = record::Range8 { first: 0, last: 0 };
    let empty_ext = record::ExtRange { major: empty, minor: record::Range16 { first: 0, last: 0 } };
    let range = record::Range {
        core_requests: empty,
        core_replies: empty,
        ext_requests: empty_ext,
        ext_replies: empty_ext,
        delivered_events: empty,
        device_events: record::Range8 { first: KEY_PRESS_EVENT, last: BUTTON_PRESS_EVENT },
        errors: empty,
        client_started: false,
        client_died: false,
    };
    let context = control.generate_id()?;
    let clients = [record::CS::ALL_CLIENTS.into()];
    control.record_create_context(context, 0, &clients, &[range])?.check()?;

    let (data, _) = RustConnection::connect(None)?;
    std::thread::spawn(move || {
        let Ok(replies) = data.record_enable_context(context) else { return };
        for reply in replies {
            let Ok(reply) = reply else { return };
            if reply.category != 0 || reply.client_swapped {
                continue;
            }
            // Core events of 32 bytes each; key and button events share one layout.
            for event in reply.data.chunks_exact(32) {
                let Ok((e, _)) = KeyPressEvent::try_parse(event) else { continue };
                let input = match e.response_type & 0x7f {
                    KEY_PRESS_EVENT => Input::Key(key_event(&e, true)),
                    KEY_RELEASE_EVENT => Input::Key(key_event(&e, false)),
                    // Not the wheel: scrolling leaves the caret where it is.
                    BUTTON_PRESS_EVENT if e.detail <= 3 => {
                        Input::ButtonPress { x: e.root_x, y: e.root_y, time: e.time }
                    }
                    _ => continue,
                };
                if inputs.send(input).is_err() {
                    return;
                }
                wake();
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keysyms() {
        assert_eq!(keysym_of('a'), 0x61);
        assert_eq!(keysym_of('¯'), 0xaf);
        assert_eq!(keysym_of('😄'), 0x0101_f604);
        assert_eq!(keysym_of('\u{200d}'), 0x0100_200d);
    }

    #[test]
    fn runs_never_need_more_codes_than_there_are() {
        assert_eq!(runs(&[1, 2, 1, 3, 3, 4], 2), [&[1, 2, 1][..], &[3, 3, 4]]);
        assert_eq!(runs(&[1, 2], 8), [&[1, 2]]);
        assert!(runs(&[], 8).is_empty());
    }

    #[test]
    fn keymap_lookups() {
        // Codes 8...11: a/A, unused, one we mapped, ;/a.
        let map = Keymap { min: 8, width: 2, keysyms: vec![0x61, 0x41, 0, 0, 7, 7, 0x3b, 0x61] };
        assert_eq!(map.code_of(0x61), Some(8));
        assert_eq!(map.code_of(0x41), Some(8));
        assert_eq!(map.code_of(0x99), None);
        assert_eq!(map.unused_codes(&[]), [9]);
        assert_eq!(map.unused_codes(&[(10, 7)]), [9, 10]);
        assert_eq!(map.unused_codes(&[(10, 5)]), [9]);
    }

    #[test]
    fn terminals() {
        assert!(is_terminal("Kitty") && can_paste("kitty"));
        assert!(!can_paste("XTerm") && can_paste("firefox"));
        assert!(!is_terminal("firefox"));
    }
}
