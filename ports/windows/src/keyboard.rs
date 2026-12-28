//! Reading keys in the low-level hook and typing with `SendInput`.

use fastmoji_core::engine::Key;
use fastmoji_core::picker::Direction;
use fastmoji_core::settings::Hotkey;
use std::cell::RefCell;
use std::collections::HashSet;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// "FMOJ", in `dwExtraInfo` of every event we send, so the hook lets them through.
pub const TAG: usize = 0x464D_4F4A;

/// Unassigned key: tells Windows that Win or Alt was used in a shortcut, so releasing it opens no menu.
const DUMMY_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Right Alt with the Control that Windows adds: it types characters.
    alt_gr: bool,
}

pub fn is_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

impl Modifiers {
    /// The physical state: `GetKeyState` lags behind inside the hook.
    pub fn now() -> Self {
        let (ctrl, alt) = (is_down(VK_CONTROL), is_down(VK_MENU));
        Self {
            ctrl,
            alt,
            shift: is_down(VK_SHIFT),
            win: is_down(VK_LWIN) || is_down(VK_RWIN),
            alt_gr: ctrl && alt && is_down(VK_RMENU),
        }
    }
}

pub fn is_modifier(key: VIRTUAL_KEY) -> bool {
    matches!(
        key,
        VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
            | VK_CAPITAL
            | VK_NUMLOCK
            | VK_SCROLL
    )
}

pub fn is_hotkey(hotkey: &Hotkey, key: VIRTUAL_KEY, modifiers: Modifiers, layout: HKL) -> bool {
    (hotkey.ctrl, hotkey.alt, hotkey.shift, hotkey.meta)
        == (modifiers.ctrl, modifiers.alt, modifiers.shift, modifiers.win)
        && key_code(&hotkey.key, layout) == Some(key)
}

/// The key of a [`Hotkey`] on this keyboard layout.
fn key_code(name: &str, layout: HKL) -> Option<VIRTUAL_KEY> {
    let mut chars = name.encode_utf16();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        let code = unsafe { VkKeyScanExW(c, layout) };
        return (code != -1).then_some(VIRTUAL_KEY(code as u16 & 0xff));
    }
    match name {
        "Space" => Some(VK_SPACE),
        "Insert" => Some(VK_INSERT),
        "Pause" => Some(VK_PAUSE),
        _ => {
            let number: u16 = name.strip_prefix('F')?.parse().ok()?;
            (1..=12).contains(&number).then_some(VIRTUAL_KEY(VK_F1.0 + number - 1))
        }
    }
}

/// What a key press means to the engine. `key` is not a modifier.
pub fn meaning_of(key: VIRTUAL_KEY, scan_code: u32, modifiers: Modifiers, layout: HKL) -> Key {
    if modifiers.win || (modifiers.ctrl || modifiers.alt) && !modifiers.alt_gr {
        return Key::Other;
    }
    match key {
        VK_SPACE => Key::Space,
        VK_RETURN => Key::Enter,
        VK_TAB => Key::Tab,
        VK_BACK => Key::Backspace,
        VK_ESCAPE => Key::Escape,
        VK_LEFT => Key::Arrow(Direction::Left),
        VK_RIGHT => Key::Arrow(Direction::Right),
        VK_UP => Key::Arrow(Direction::Up),
        VK_DOWN => Key::Arrow(Direction::Down),
        // VK_PACKET: text sent by another program (UniKey, a text expander), which may have
        // rewritten what was typed.
        VK_PACKET => Key::Other,
        _ => character(key, scan_code, modifiers, layout).map_or(Key::Other, Key::Char),
    }
}

/// The character a key types, `None` for none, a dead key or several.
fn character(key: VIRTUAL_KEY, scan_code: u32, modifiers: Modifiers, layout: HKL) -> Option<char> {
    let mut state = [0u8; 256];
    for (key, on) in [(VK_SHIFT, modifiers.shift), (VK_CONTROL, modifiers.ctrl), (VK_MENU, modifiers.alt)] {
        state[usize::from(key.0)] = if on { 0x80 } else { 0 };
    }
    state[usize::from(VK_CAPITAL.0)] = unsafe { GetKeyState(i32::from(VK_CAPITAL.0)) } as u8 & 1;
    state[usize::from(VK_NUMLOCK.0)] = unsafe { GetKeyState(i32::from(VK_NUMLOCK.0)) } as u8 & 1;
    let mut buffer = [0u16; 8];
    // Bit 2: leave the app's dead-key state alone.
    let len = unsafe { ToUnicodeEx(key.0.into(), scan_code, &state, &mut buffer, 1 << 2, Some(layout)) };
    let text = String::from_utf16(buffer.get(..usize::try_from(len).ok()?)?).ok()?;
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() => Some(c),
        _ => None,
    }
}

/// Keyboard layout of the thread that owns the focused window.
pub fn layout_of(window: HWND) -> HKL {
    unsafe { GetKeyboardLayout(super::win::owner_of(window).0) }
}

/// True when the app's keyboard is an input method: it composes text, so the app's text differs from
/// the keys. Vietnamese counts as a whole, since its Telex and plain layouts look the same from here.
pub fn is_input_method(layout: HKL) -> bool {
    const CHINESE: u16 = 0x04;
    const JAPANESE: u16 = 0x11;
    const KOREAN: u16 = 0x12;
    const VIETNAMESE: u16 = 0x2a;
    let id = layout.0 as usize;
    // Handles of old-style input methods start with E. `ImmIsIME` is no help: with the text services
    // running it is true for plain layouts, too.
    let is_old_style = (id >> 28) & 0xf == 0xe;
    is_old_style || matches!(id as u16 & 0x3ff, CHINESE | JAPANESE | KOREAN | VIETNAMESE)
}

// Typing

fn event(key: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let ki = KEYBDINPUT { wVk: key, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: TAG };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

fn press(key: VIRTUAL_KEY, up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(key.0.into(), MAPVK_VK_TO_VSC) } as u16;
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if matches!(key, VK_LWIN | VK_RWIN | VK_RCONTROL | VK_RMENU) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    event(key, scan, flags)
}

thread_local! {
    /// Modifiers whose last event in the hook was their release.
    static RELEASED: RefCell<HashSet<u16>> = RefCell::default();
}

/// The hook saw the user press or release a modifier.
pub fn modifier_changed(key: VIRTUAL_KEY, is_press: bool) {
    RELEASED.with_borrow_mut(|released| {
        if is_press {
            released.remove(&key.0);
        } else {
            released.insert(key.0);
        }
    });
}

fn is_released(key: VIRTUAL_KEY) -> bool {
    RELEASED.with_borrow(|released| released.contains(&key.0))
}

/// Sends `keys` as one uninterrupted batch, with held modifiers released around them.
fn send(keys: Vec<INPUT>) -> bool {
    if keys.is_empty() {
        return true;
    }
    let sides = [VK_LSHIFT, VK_RSHIFT, VK_LCONTROL, VK_RCONTROL, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN];
    let held: Vec<_> = sides.into_iter().filter(|k| is_down(*k) && !is_released(*k)).collect();
    let mut batch: Vec<INPUT> = Vec::new();
    if held.iter().any(|k| matches!(*k, VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN)) {
        batch.extend([press(DUMMY_KEY, false), press(DUMMY_KEY, true)]);
    }
    batch.extend(held.iter().map(|k| press(*k, true)));
    batch.extend(keys);
    batch.extend(held.iter().map(|k| press(*k, false)));
    let sent = unsafe { SendInput(&batch, size_of::<INPUT>() as i32) };
    // Let go of in the meantime: pressing it again above would leave it stuck.
    let stuck: Vec<INPUT> = held.iter().filter(|k| is_released(**k)).map(|k| press(*k, true)).collect();
    if !stuck.is_empty() {
        unsafe { SendInput(&stuck, size_of::<INPUT>() as i32) };
    }
    sent as usize == batch.len()
}

/// Presses Backspace `delete` times, then types `text`. False when Windows refused, e.g. because the
/// focused app runs as administrator.
pub fn type_text(delete: usize, text: &str) -> bool {
    let backspaces = (0..delete).flat_map(|_| [press(VK_BACK, false), press(VK_BACK, true)]);
    let none = VIRTUAL_KEY(0);
    let characters = text.encode_utf16().flat_map(|unit| {
        [event(none, unit, KEYEVENTF_UNICODE), event(none, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]
    });
    send(backspaces.chain(characters).collect())
}

pub fn press_paste() -> bool {
    let v = VIRTUAL_KEY(u16::from(b'V'));
    send(vec![press(VK_LCONTROL, false), press(v, false), press(v, true), press(VK_LCONTROL, true)])
}

/// Keeps the release of Win or Alt from opening a menu after their shortcut was swallowed.
pub fn mask_modifiers() {
    let events = [press(DUMMY_KEY, false), press(DUMMY_KEY, true)];
    unsafe { SendInput(&events, size_of::<INPUT>() as i32) };
}

/// Windows only lets the process that got the last input take the focus: an empty mouse event counts.
pub fn earn_foreground() {
    let mi = MOUSEINPUT { dwExtraInfo: TAG, ..Default::default() };
    let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}
