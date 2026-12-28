//! The Settings window: plain Win32 controls on five tabs. Check boxes and lists apply at once, text
//! fields when they lose the focus.

use crate::app::{self, App};
use crate::win::{self, instance, pcwstr, wide};
use fastmoji_core::settings::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("FastMojiSettings");
const WIDTH: i32 = 600;
const HEIGHT: i32 = 560;
const PAGES: [&str; 5] = ["General", "Triggers", "Insertion", "Aliases", "Ignored"];
const METHODS: [(InsertionMethod, &str); 2] =
    [(InsertionMethod::Type, "Type"), (InsertionMethod::Paste, "Paste")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
enum Id {
    Label = 100,
    Usage,
    Test,
    SkinTone,
    KindEmoji,
    KindSymbols,
    KindKaomoji,
    Autostart,
    ClearHistory,
    Quit,
    Inline,
    Trigger,
    TriggerWindow,
    InlineAction,
    Hotkey,
    HotkeyKeys,
    HotkeyAction,
    Tray,
    TrayAction,
    Emoticons,
    Arrows,
    Method,
    AliasName,
    AliasText,
    AliasSave,
    AliasList,
    AliasRemove,
    IgnoredName,
    IgnoredAdd,
    IgnoredList,
    IgnoredRemove,
}

struct Control {
    page: usize,
    id: Id,
    window: HWND,
}

pub struct SettingsWindow {
    pub window: HWND,
    tabs: HWND,
    controls: Vec<Control>,
    /// Set while filling the controls in, so they don't write back.
    refreshing: Cell<bool>,
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<SettingsWindow>>> = const { RefCell::new(None) };
}

/// Lays controls out from top to bottom.
struct Builder {
    parent: HWND,
    font: HFONT,
    bold: HFONT,
    scale: f32,
    page: usize,
    y: i32,
    controls: Vec<Control>,
}

const LEFT: i32 = 28;
const CONTENT_WIDTH: i32 = WIDTH - 2 * LEFT - 16;
const LABEL_WIDTH: i32 = 200;

impl Builder {
    fn page(&mut self, page: usize) {
        self.page = page;
        self.y = 50;
    }

    fn add(
        &mut self,
        id: Id,
        class: PCWSTR,
        text: &str,
        style: i32,
        (x, y, w, h): (i32, i32, i32, i32),
    ) -> HWND {
        let px = |v: i32| (v as f32 * self.scale).round() as i32;
        let text = wide(text);
        let style = WS_CHILD | WINDOW_STYLE(style as u32);
        let (x, y, w, h) = (px(x), px(y), px(w), px(h));
        let border = class == w!("EDIT") || class == w!("LISTBOX");
        let ex_style = if border { WS_EX_CLIENTEDGE } else { WINDOW_EX_STYLE(0) };
        let menu = Some(HMENU(id as usize as _));
        let parent = Some(self.parent);
        let window = unsafe {
            let created = CreateWindowExW(
                ex_style,
                class,
                pcwstr(&text),
                style,
                x,
                y,
                w,
                h,
                parent,
                menu,
                Some(instance()),
                None,
            );
            let window = created.unwrap_or_default();
            SendMessageW(window, WM_SETFONT, Some(WPARAM(self.font.0 as usize)), None);
            window
        };
        self.controls.push(Control { page: self.page, id, window });
        window
    }

    fn heading(&mut self, text: &str) {
        self.y += 8;
        let window = self.add(Id::Label, w!("STATIC"), text, 0, (LEFT, self.y, CONTENT_WIDTH, 20));
        unsafe { SendMessageW(window, WM_SETFONT, Some(WPARAM(self.bold.0 as usize)), None) };
        self.y += 24;
    }

    fn note(&mut self, id: Id, text: &str, lines: i32) {
        // SS_NOPREFIX: "&" is just a character.
        let height = lines * 17;
        self.add(id, w!("STATIC"), text, 0x80, (LEFT, self.y, CONTENT_WIDTH, height));
        self.y += height + 6;
    }

    fn check(&mut self, id: Id, text: &str) {
        let style = BS_AUTOCHECKBOX | WS_TABSTOP.0 as i32;
        self.add(id, w!("BUTTON"), text, style, (LEFT, self.y, CONTENT_WIDTH, 22));
        self.y += 25;
    }

    fn button(&mut self, id: Id, text: &str, x: i32, width: i32) {
        self.add(id, w!("BUTTON"), text, WS_TABSTOP.0 as i32, (x, self.y, width, 26));
    }

    fn edit(&mut self, id: Id, x: i32, width: i32, hint: &str) {
        let style = ES_AUTOHSCROLL | WS_TABSTOP.0 as i32;
        let window = self.add(id, w!("EDIT"), "", style, (x, self.y, width, 25));
        let hint = wide(hint);
        let hint = LPARAM(hint.as_ptr() as isize);
        unsafe { SendMessageW(window, EM_SETCUEBANNER, Some(WPARAM(1)), Some(hint)) };
    }

    fn label(&mut self, text: &str) {
        self.add(Id::Label, w!("STATIC"), text, 0, (LEFT, self.y + 4, LABEL_WIDTH, 20));
    }

    fn edit_row(&mut self, id: Id, label: &str, width: i32) {
        self.label(label);
        self.edit(id, LEFT + LABEL_WIDTH, width, "");
        self.y += 31;
    }

    fn choice_row<'a>(&mut self, id: Id, label: &str, options: impl Iterator<Item = &'a str>) {
        let mut x = LEFT;
        if !label.is_empty() {
            self.label(label);
            x += LABEL_WIDTH;
        }
        let style = CBS_DROPDOWNLIST | WS_TABSTOP.0 as i32 | WS_VSCROLL.0 as i32;
        // The height includes the open list.
        let window = self.add(id, w!("COMBOBOX"), "", style, (x, self.y, 200, 220));
        for option in options {
            let option = wide(option);
            unsafe { SendMessageW(window, CB_ADDSTRING, None, Some(LPARAM(option.as_ptr() as isize))) };
        }
        self.y += 33;
    }

    fn list(&mut self, id: Id, height: i32) {
        let style = LBS_NOTIFY | WS_TABSTOP.0 as i32 | WS_VSCROLL.0 as i32;
        self.add(id, w!("LISTBOX"), "", style, (LEFT, self.y, CONTENT_WIDTH, height));
        self.y += height + 8;
    }
}

impl SettingsWindow {
    pub fn new() -> Result<Rc<Self>> {
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance(),
                hIcon: crate::tray::app_icon(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: GetSysColorBrush(COLOR_WINDOW),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassW(&class);
            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            let (area, scale) = win::monitor_at(point);
            let (width, height) = ((WIDTH as f32 * scale) as i32, (HEIGHT as f32 * scale) as i32);
            let x = (area.left + area.right - width) / 2;
            let y = (area.top + area.bottom - height) / 2;
            let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
            let title = w!("FastMoji Settings");
            let none = WINDOW_EX_STYLE(0);
            let window = CreateWindowExW(
                none,
                CLASS,
                title,
                style,
                x,
                y,
                width,
                height,
                None,
                None,
                Some(instance()),
                None,
            )?;

            let font = |weight: FONT_WEIGHT| {
                CreateFontW(
                    -(13.0 * scale) as i32,
                    0,
                    0,
                    0,
                    weight.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    w!("Segoe UI"),
                )
            };
            let mut builder = Builder {
                parent: window,
                font: font(FW_NORMAL),
                bold: font(FW_BOLD),
                scale,
                page: 0,
                y: 0,
                controls: vec![],
            };
            let bounds = (8, 8, WIDTH - 32, 30);
            let tabs = builder.add(Id::Label, WC_TABCONTROLW, "", WS_TABSTOP.0 as i32, bounds);
            // Not part of a page.
            builder.controls.clear();
            for (i, name) in PAGES.iter().enumerate() {
                let mut name = wide(name);
                let item = TCITEMW {
                    mask: TCIF_TEXT,
                    pszText: windows::core::PWSTR(name.as_mut_ptr()),
                    ..Default::default()
                };
                SendMessageW(tabs, TCM_INSERTITEMW, Some(WPARAM(i)), Some(LPARAM(&raw const item as isize)));
            }
            let _ = ShowWindow(tabs, SW_SHOW);
            add_controls(&mut builder);
            let this =
                Rc::new(Self { window, tabs, controls: builder.controls, refreshing: Cell::new(false) });
            CURRENT.with(|current| *current.borrow_mut() = Some(this.clone()));
            this.show_page(0);
            Ok(this)
        }
    }

    pub fn present(&self, app: &App) {
        self.refresh(app.engine.borrow().settings());
        unsafe {
            let _ = ShowWindow(self.window, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(self.window);
        }
    }

    pub fn is_test_field_focused(&self) -> bool {
        let focused = unsafe { GetFocus() };
        !focused.is_invalid() && focused == self.control(Id::Test)
    }

    fn control(&self, id: Id) -> HWND {
        self.controls.iter().find(|c| c.id == id).map(|c| c.window).unwrap_or_default()
    }

    fn send(&self, id: Id, message: u32, wparam: usize) -> isize {
        unsafe { SendMessageW(self.control(id), message, Some(WPARAM(wparam)), None) }.0
    }

    fn is_checked(&self, id: Id) -> bool {
        self.send(id, BM_GETCHECK, 0) == 1
    }

    fn text(&self, id: Id) -> String {
        win::window_text(self.control(id))
    }

    fn show_page(&self, page: usize) {
        for control in &self.controls {
            let _ =
                unsafe { ShowWindow(control.window, if control.page == page { SW_SHOW } else { SW_HIDE }) };
        }
    }

    fn refresh(&self, s: &Settings) {
        self.refreshing.set(true);
        for (id, on) in [
            (Id::KindEmoji, s.kinds.emoji),
            (Id::KindSymbols, s.kinds.symbols),
            (Id::KindKaomoji, s.kinds.kaomoji),
            (Id::Autostart, win::is_autostart()),
            (Id::Inline, s.inline_enabled),
            (Id::Hotkey, s.hotkey_enabled),
            (Id::Tray, s.tray_enabled),
            (Id::Emoticons, s.emoticons_enabled),
            (Id::Arrows, s.text_arrows_enabled),
        ] {
            self.send(id, BM_SETCHECK, usize::from(on));
        }
        fn index<T: PartialEq>(options: &[(T, &str)], value: T) -> usize {
            options.iter().position(|(v, _)| *v == value).unwrap_or(0)
        }
        for (id, i) in [
            (Id::SkinTone, index(&SkinTone::ALL, s.skin_tone)),
            (Id::InlineAction, index(&PickAction::ALL, s.inline_action)),
            (Id::HotkeyAction, index(&PickAction::ALL, s.hotkey_action)),
            (Id::TrayAction, index(&PickAction::ALL, s.tray_action)),
            (Id::Method, index(&METHODS, s.insertion_method)),
        ] {
            self.send(id, CB_SETCURSEL, i);
        }
        win::set_window_text(self.control(Id::Trigger), &s.trigger_sequence);
        win::set_window_text(self.control(Id::TriggerWindow), &s.trigger_window_ms.to_string());
        win::set_window_text(self.control(Id::HotkeyKeys), &s.hotkey.to_string());
        let (t, end) = (&s.trigger_sequence, s.trigger_sequence.chars().last().unwrap_or(':'));
        let usage = format!(
            "In any text field, type {t}smile then Enter, or {t}smile{end} to insert at once.\n\
             Press {} to open the picker. Try it here:",
            s.hotkey
        );
        win::set_window_text(self.control(Id::Usage), &usage);
        self.fill(Id::AliasList, s.custom_aliases.iter().map(|a| format!("{}  →  {}", a.alias, a.text)));
        self.fill(Id::IgnoredList, s.ignored_apps.iter().cloned());
        self.refreshing.set(false);
    }

    fn fill(&self, id: Id, items: impl Iterator<Item = String>) {
        self.send(id, LB_RESETCONTENT, 0);
        for item in items {
            let item = wide(&item);
            let text = Some(LPARAM(item.as_ptr() as isize));
            unsafe { SendMessageW(self.control(id), LB_ADDSTRING, None, text) };
        }
    }

    /// Applies `change`, then shows what was really stored: some changes are refused.
    fn update(&self, app: &Rc<App>, change: impl FnOnce(&mut Settings)) {
        app.update_settings(change);
        self.refresh(app.engine.borrow().settings());
    }

    fn on_command(&self, app: &Rc<App>, id: Id, code: u32) {
        let clicked = code == BN_CLICKED;
        let selected = code == CBN_SELCHANGE;
        let left = code == EN_KILLFOCUS;
        let choice = |id| self.send(id, CB_GETCURSEL, 0).max(0) as usize;
        match id {
            Id::KindEmoji | Id::KindSymbols | Id::KindKaomoji if clicked => {
                let kinds = Kinds {
                    emoji: self.is_checked(Id::KindEmoji),
                    symbols: self.is_checked(Id::KindSymbols),
                    kaomoji: self.is_checked(Id::KindKaomoji),
                };
                let is_empty = !(kinds.emoji || kinds.symbols || kinds.kaomoji);
                self.update(app, |s| s.kinds = if is_empty { s.kinds } else { kinds });
            }
            Id::Autostart if clicked => {
                if let Err(e) = win::set_autostart(self.is_checked(id)) {
                    app::info_box(self.window, &format!("Cannot change launch at login: {e}"));
                }
            }
            Id::ClearHistory if clicked => {
                let mut engine = app.engine.borrow_mut();
                engine.picker.history.clear();
                engine.picker.history.flush();
            }
            Id::Quit if clicked => app.quit(),
            Id::Inline | Id::Hotkey | Id::Tray if clicked => {
                let [inline, hotkey, tray] = [Id::Inline, Id::Hotkey, Id::Tray].map(|id| self.is_checked(id));
                // At least one trigger stays on.
                if inline || hotkey || tray {
                    self.update(app, |s| {
                        (s.inline_enabled, s.hotkey_enabled, s.tray_enabled) = (inline, hotkey, tray);
                    });
                } else {
                    self.refresh(app.engine.borrow().settings());
                }
            }
            Id::Emoticons if clicked => self.update(app, |s| s.emoticons_enabled = self.is_checked(id)),
            Id::Arrows if clicked => self.update(app, |s| s.text_arrows_enabled = self.is_checked(id)),
            Id::SkinTone if selected => self.update(app, |s| s.skin_tone = SkinTone::ALL[choice(id)].0),
            Id::InlineAction if selected => {
                self.update(app, |s| s.inline_action = PickAction::ALL[choice(id)].0)
            }
            Id::HotkeyAction if selected => {
                self.update(app, |s| s.hotkey_action = PickAction::ALL[choice(id)].0)
            }
            Id::TrayAction if selected => self.update(app, |s| s.tray_action = PickAction::ALL[choice(id)].0),
            Id::Method if selected => self.update(app, |s| s.insertion_method = METHODS[choice(id)].0),
            // An invalid text goes back to the stored one.
            Id::Trigger if left => self.update(app, |s| {
                let trigger = self.text(id);
                if is_valid_trigger(&trigger) {
                    s.trigger_sequence = trigger;
                }
            }),
            Id::TriggerWindow if left => self.update(app, |s| {
                s.trigger_window_ms = self.text(id).trim().parse().unwrap_or(s.trigger_window_ms);
            }),
            Id::HotkeyKeys if left => self.update(app, |s| {
                if let Some(hotkey) = Hotkey::parse(&self.text(id)) {
                    s.hotkey = hotkey;
                }
            }),
            Id::AliasSave if clicked => {
                let alias = self.text(Id::AliasName).trim().to_lowercase();
                let text = self.text(Id::AliasText);
                if !is_valid_custom_alias(&alias, &text) {
                    return app::info_box(
                        self.window,
                        "Alias: 1 to 64 letters (a-z), digits, _ - or +.\nText: one line of at most 200 characters.",
                    );
                }
                self.update(app, |s| match s.custom_aliases.iter_mut().find(|a| a.alias == alias) {
                    Some(existing) => existing.text = text,
                    None => s.custom_aliases.push(CustomAlias { alias, text }),
                });
                win::set_window_text(self.control(Id::AliasName), "");
                win::set_window_text(self.control(Id::AliasText), "");
                let _ = unsafe { SetFocus(Some(self.control(Id::AliasName))) };
            }
            Id::AliasList if code == LBN_SELCHANGE => {
                let i = self.send(id, LB_GETCURSEL, 0) as usize;
                let entry = app.engine.borrow().settings().custom_aliases.get(i).cloned();
                if let Some(entry) = entry {
                    win::set_window_text(self.control(Id::AliasName), &entry.alias);
                    win::set_window_text(self.control(Id::AliasText), &entry.text);
                }
            }
            Id::AliasRemove if clicked => {
                let i = self.send(Id::AliasList, LB_GETCURSEL, 0);
                self.update(app, |s| remove(&mut s.custom_aliases, i));
            }
            Id::IgnoredAdd if clicked => {
                let name = self.text(Id::IgnoredName).trim().to_owned();
                self.update(app, |s| s.ignored_apps.push(name));
                win::set_window_text(self.control(Id::IgnoredName), "");
            }
            Id::IgnoredRemove if clicked => {
                let i = self.send(Id::IgnoredList, LB_GETCURSEL, 0);
                self.update(app, |s| remove(&mut s.ignored_apps, i));
            }
            _ => {}
        }
    }
}

/// Removes the item at `index`, -1 when nothing is selected.
fn remove<T>(items: &mut Vec<T>, index: isize) {
    if usize::try_from(index).is_ok_and(|i| i < items.len()) {
        items.remove(index as usize);
    }
}

fn add_controls(b: &mut Builder) {
    let actions = || PickAction::ALL.iter().map(|(_, title)| title.trim());

    b.page(0);
    b.heading(&format!("FastMoji {}", fastmoji_core::VERSION));
    b.note(Id::Usage, "", 2);
    b.edit(Id::Test, LEFT, CONTENT_WIDTH, "Type ::smile:");
    b.y += 34;
    b.heading("Skin tone");
    // Combo boxes draw text without color fonts: names only.
    let tones = SkinTone::ALL.iter().map(|(_, t)| t.split_once(' ').map_or(*t, |(_, name)| name));
    b.choice_row(Id::SkinTone, "", tones);
    b.heading("Content");
    b.note(Id::Label, "What the pickers, search and aliases show. Custom aliases always work.", 1);
    b.check(Id::KindEmoji, "Emoji");
    b.check(Id::KindSymbols, "Symbols");
    b.check(Id::KindKaomoji, "Kaomoji");
    b.heading("Startup and history");
    b.check(Id::Autostart, "Launch at login");
    b.y += 4;
    b.button(Id::ClearHistory, "Clear Frequently Used", LEFT, 170);
    b.button(Id::Quit, "Quit FastMoji", LEFT + 180, 120);

    b.page(1);
    b.heading("Inline");
    b.note(
        Id::Label,
        "Type the trigger in any text field, keep typing to search, then press Enter or Tab. Paused while \
         a Chinese, Japanese, Korean or Vietnamese keyboard is active.",
        2,
    );
    b.check(Id::Inline, "Enabled");
    b.edit_row(Id::Trigger, "Trigger (1 to 3 symbols)", 80);
    b.edit_row(Id::TriggerWindow, "Max delay between its keys (ms)", 80);
    b.choice_row(Id::InlineAction, "Action", actions());
    b.heading("Hotkey");
    b.check(Id::Hotkey, "Enabled");
    b.edit_row(Id::HotkeyKeys, "Shortcut, e.g. Ctrl+; or Alt+F9", 160);
    b.choice_row(Id::HotkeyAction, "Action", actions());
    b.heading("Tray icon");
    b.check(Id::Tray, "Enabled (without it, start FastMoji again to get back here)");
    b.choice_row(Id::TrayAction, "Action", actions());
    b.heading("Conversions (Backspace right after undoes one)");
    b.check(Id::Emoticons, "Emoticons, like :) to 🙂");
    b.check(Id::Arrows, "Text arrows and symbols, like -> to → and >= to ≥ (also changes code)");

    b.page(2);
    b.heading("Method");
    b.choice_row(Id::Method, "", METHODS.iter().map(|(_, title)| *title));
    b.note(
        Id::Label,
        "Type: types the emoji as if it came from the keyboard. The clipboard is never touched.",
        2,
    );
    b.note(
        Id::Label,
        "Paste: puts the emoji on the clipboard, presses Ctrl+V, then restores the clipboard. Use it if an \
         app shows the wrong character with Type.",
        3,
    );

    b.page(3);
    b.heading("Custom aliases");
    b.note(
        Id::Label,
        "Type ::alias: or search for the alias to insert your own text, such as ¯\\_(ツ)_/¯ for shrug. \
         Custom aliases win over built-in ones. Select one to edit it.",
        2,
    );
    b.edit(Id::AliasName, LEFT, 150, "shrug");
    b.edit(Id::AliasText, LEFT + 160, CONTENT_WIDTH - 250, "¯\\_(ツ)_/¯");
    b.button(Id::AliasSave, "Save", LEFT + CONTENT_WIDTH - 80, 80);
    b.y += 36;
    b.list(Id::AliasList, 280);
    b.button(Id::AliasRemove, "Remove", LEFT, 90);

    b.page(4);
    b.heading("Ignored apps");
    b.note(
        Id::Label,
        "No inline trigger, hotkey or conversion in these apps. The 🚫 button of the picker adds the \
         current one. Apps are listed by program file name.",
        2,
    );
    b.edit(Id::IgnoredName, LEFT, CONTENT_WIDTH - 90, "code.exe");
    b.button(Id::IgnoredAdd, "Add", LEFT + CONTENT_WIDTH - 80, 80);
    b.y += 36;
    b.list(Id::IgnoredList, 280);
    b.button(Id::IgnoredRemove, "Remove", LEFT, 90);
}

extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let current = CURRENT.with(|current| current.borrow().clone()).filter(|c| c.window == window);
    if let (Some(current), Some(app)) = (current, app::get()) {
        match message {
            WM_COMMAND if !current.refreshing.get() => {
                let id = wparam.0 as u16;
                let code = (wparam.0 >> 16) as u32;
                let control = current.controls.iter().find(|c| c.id as u16 == id && c.id != Id::Label);
                if let Some(control) = control {
                    current.on_command(&app, control.id, code);
                }
                return LRESULT(0);
            }
            WM_NOTIFY => {
                let header = unsafe { &*(lparam.0 as *const NMHDR) };
                if header.hwndFrom == current.tabs && header.code == TCN_SELCHANGE {
                    let page = unsafe { SendMessageW(current.tabs, TCM_GETCURSEL, None, None) };
                    current.show_page(page.0.max(0) as usize);
                }
            }
            // Static texts and check boxes on the window's own background.
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => unsafe {
                SetBkMode(HDC(wparam.0 as _), TRANSPARENT);
                return LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize);
            },
            // Reused: closing only hides it, after a focused text field was applied.
            WM_CLOSE => {
                unsafe {
                    let _ = SetFocus(Some(window));
                    let _ = ShowWindow(window, SW_HIDE);
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}
