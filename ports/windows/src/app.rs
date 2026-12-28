//! Ties the keyboard hook, the shared engine, the panels, the tray icon and the settings together.
//! Everything here runs on the main thread; hook callbacks come in through its message loop.

use crate::focus::{self, Focus};
use crate::keyboard::{self, Modifiers, TAG};
use crate::panel::{self, Action, Painter, Panel};
use crate::settings_window::SettingsWindow;
use crate::win::{self, instance, owner_of, pcwstr, wide};
use crate::{clipboard, tray};
use fastmoji_core::engine::{Effect, Engine, InsertKind, Interception};
use fastmoji_core::history::History;
use fastmoji_core::picker::Direction;
use fastmoji_core::settings::{unix_now, InsertionMethod, PickAction, Settings};
use fastmoji_core::view::{Button, Hit, Mode};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("FastMojiMain");
pub const WM_TRAY: u32 = WM_APP + 1;
/// A command from a second launch; `wparam` is an index in [`COMMANDS`].
const WM_COMMAND_LINE: u32 = WM_APP + 2;
/// A boxed closure to run, see [`post`].
const WM_RUN: u32 = WM_APP + 3;
const COMMANDS: [&str; 7] = ["", "--background", "--pick", "--settings", "--pause", "--resume", "--quit"];

const PAUSE_SECONDS: f64 = 3600.0;
/// Lets the app take the focus back before keys are typed into it.
const INSERTION_DELAY_MS: u32 = 80;

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
    static TIMERS: RefCell<HashMap<usize, Box<dyn FnOnce()>>> = RefCell::default();
}

pub fn get() -> Option<Rc<App>> {
    APP.with(|app| app.borrow().clone())
}

/// The window an emoji goes to.
#[derive(Clone, Debug, PartialEq)]
struct Target {
    window: HWND,
    /// File name of its program: what "ignored apps" lists.
    program: String,
}

impl Target {
    /// The focused window, `None` when it is ours.
    fn foreground() -> Option<Target> {
        let window = unsafe { GetForegroundWindow() };
        let is_other = !window.is_invalid() && owner_of(window).1 != std::process::id();
        is_other.then(|| Target { window, program: win::program_of(window).unwrap_or_default() })
    }

    fn has_focus(&self) -> bool {
        unsafe { GetForegroundWindow() == self.window }
    }
}

pub struct App {
    /// Hidden: receives the tray icon's messages, timers and commands.
    pub window: HWND,
    pub engine: RefCell<Engine>,
    pub painter: RefCell<Painter>,
    settings_path: PathBuf,
    inline: Rc<Panel>,
    search: Rc<Panel>,
    settings_window: RefCell<Option<Rc<SettingsWindow>>>,
    /// The focused window, refreshed when it changes: the hook must stay fast.
    foreground: RefCell<Option<Target>>,
    /// The last focused window of a real app: the tray picker inserts there.
    last_app: RefCell<Option<Target>>,
    /// The window the open picker inserts into.
    target: RefCell<Option<Target>>,
    anchor: Cell<RECT>,
    /// Keys held down, to tell auto-repeat from a new press.
    down: RefCell<HashSet<u16>>,
    /// Pressed keys kept from the app: their release is, too.
    swallowed: RefCell<HashSet<u16>>,
    /// Bumped per opening of the search panel, so a late caret lookup is dropped.
    opening: Cell<u64>,
    is_opening: Cell<bool>,
    /// When the search panel last closed because it lost the focus.
    closed_at: Cell<Option<Instant>>,
    taskbar_created: u32,
}

pub fn run() -> Result<()> {
    let argument = std::env::args().nth(1).unwrap_or_default();
    let command = COMMANDS.iter().position(|c| *c == argument).unwrap_or(0);
    let is_first = unsafe {
        // Held until the process ends.
        let _ = CreateMutexW(None, false, w!("Local\\FastMoji"))?;
        GetLastError() != ERROR_ALREADY_EXISTS
    };
    if !is_first {
        unsafe {
            let window = FindWindowW(CLASS, None)?;
            // Lets the running instance bring its window to the front.
            let _ = AllowSetForegroundWindow(owner_of(window).1);
            return PostMessageW(Some(window), WM_COMMAND_LINE, WPARAM(command), LPARAM(0));
        }
    }
    if argument == "--quit" {
        return Ok(());
    }
    let app = App::start()?;
    if command != 0 || app.engine.borrow().settings().welcome_shown {
        app.command(command);
    } else {
        app.show_settings();
    }
    app.run_messages();
    Ok(())
}

impl App {
    fn start() -> Result<Rc<App>> {
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        // Not a message-only window: those miss the "TaskbarCreated" broadcast.
        let window = unsafe {
            RegisterClassW(&class);
            let (ex, style) = (WINDOW_EX_STYLE(0), WS_POPUP);
            CreateWindowExW(ex, CLASS, w!("FastMoji"), style, 0, 0, 0, 0, None, None, Some(instance()), None)?
        };
        panel::register_class();

        let data =
            std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join("FastMoji");
        let settings_path = data.join("settings.json");
        let settings = Settings::load(&settings_path);
        let history = History::load(data.join("history.json"));
        let painter = Painter::new()?;
        let version = painter.max_emoji_version();
        let foreground = Target::foreground();
        let app = Rc::new(App {
            window,
            engine: RefCell::new(Engine::new(settings, history, version, Interception::All)),
            painter: RefCell::new(painter),
            settings_path,
            inline: Rc::new(Panel::new(false)?),
            search: Rc::new(Panel::new(true)?),
            settings_window: RefCell::default(),
            last_app: RefCell::new(foreground.clone()),
            foreground: RefCell::new(foreground),
            target: RefCell::default(),
            anchor: Cell::default(),
            down: RefCell::default(),
            swallowed: RefCell::default(),
            opening: Cell::default(),
            is_opening: Cell::default(),
            closed_at: Cell::default(),
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        });
        APP.with(|slot| *slot.borrow_mut() = Some(app.clone()));
        unsafe {
            // Removed by Windows when the process ends.
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), Some(instance()), 0)?;
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(instance()), 0)?;
            let event = EVENT_SYSTEM_FOREGROUND;
            let _ =
                SetWinEventHook(event, event, None, Some(foreground_changed), 0, 0, WINEVENT_OUTOFCONTEXT);
        }
        app.settings_applied();
        Ok(app)
    }

    fn run_messages(self: &Rc<Self>) {
        let mut message = MSG::default();
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
            if message.message == WM_KEYDOWN && Some(message.hwnd) == self.search.edit {
                // An input method's own keys come as VK_PROCESSKEY and are not matched.
                if self.search_key(VIRTUAL_KEY(message.wParam.0 as u16)) {
                    continue;
                }
            }
            let settings = self.settings_window.borrow().clone();
            if settings.is_some_and(|s| unsafe { IsDialogMessageW(s.window, &message) }.as_bool()) {
                continue;
            }
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        self.engine.borrow_mut().picker.history.flush();
        tray::hide(self.window);
    }

    fn command(self: &Rc<Self>, command: usize) {
        match COMMANDS.get(command).copied() {
            Some("--pick") => self.toggle_picker(Mode::Hotkey),
            Some("" | "--settings") => self.show_settings(),
            Some("--pause") if !self.is_paused() => self.toggle_pause(),
            Some("--resume") if self.is_paused() => self.toggle_pause(),
            Some("--quit") => self.quit(),
            _ => {}
        }
    }

    pub fn is_paused(&self) -> bool {
        self.engine.borrow().settings().is_paused(unix_now())
    }

    pub fn quit(&self) {
        unsafe { PostQuitMessage(0) };
    }

    pub fn panel_of(&self, window: HWND) -> Option<Rc<Panel>> {
        [&self.inline, &self.search].into_iter().find(|p| p.window == window).cloned()
    }

    // Settings

    pub fn update_settings(self: &Rc<Self>, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.engine.borrow().settings().clone();
        change(&mut settings);
        if settings == *self.engine.borrow().settings() {
            return;
        }
        let effects = self.engine.borrow_mut().set_settings(settings);
        self.apply(effects);
        let saved = self.engine.borrow().settings().save(&self.settings_path);
        if let Err(e) = saved {
            win::error_box(&format!("Cannot save the settings: {e}"));
        }
        self.settings_applied();
    }

    fn settings_applied(self: &Rc<Self>) {
        let settings = self.engine.borrow().settings().clone();
        let paused = settings.is_paused(unix_now());
        if settings.tray_enabled {
            tray::show(self.window, paused);
        } else {
            tray::hide(self.window);
        }
        if paused {
            let ms = (settings.paused_until - unix_now()).clamp(0.0, 1e6) * 1000.0 + 500.0;
            // Only the icon's tooltip needs it: the engine compares the time on each key.
            after(ms as u32, || get().iter().for_each(|app| app.settings_applied()));
        }
    }

    pub fn toggle_pause(self: &Rc<Self>) {
        let until = if self.is_paused() { 0.0 } else { unix_now() + PAUSE_SECONDS };
        self.update_settings(|s| s.paused_until = until);
    }

    pub fn show_settings(self: &Rc<Self>) {
        self.search.hide();
        let existing = self.settings_window.borrow().clone();
        let window = match existing {
            Some(window) => window,
            None => match SettingsWindow::new() {
                Ok(window) => {
                    *self.settings_window.borrow_mut() = Some(window.clone());
                    window
                }
                Err(e) => return win::error_box(&format!("Cannot open Settings: {e}")),
            },
        };
        window.present(self);
        self.update_settings(|s| s.welcome_shown = true);
    }

    // Hooks

    /// True when the focused app is ignored, or is FastMoji itself (other than its test field).
    fn is_off_limits(&self) -> bool {
        match &*self.foreground.borrow() {
            Some(target) => self.engine.borrow().settings().is_app_ignored(&target.program),
            None => !self.settings_window.borrow().as_ref().is_some_and(|s| s.is_test_field_focused()),
        }
    }

    /// Returns true to keep the key from the app. Runs inside the hook: no slow work here.
    fn key_event(self: &Rc<Self>, event: &KBDLLHOOKSTRUCT, is_press: bool) -> bool {
        let key = VIRTUAL_KEY(event.vkCode as u16);
        if keyboard::is_modifier(key) {
            keyboard::modifier_changed(key, is_press);
        }
        if !is_press {
            self.down.borrow_mut().remove(&key.0);
            return self.swallowed.borrow_mut().remove(&key.0);
        }
        if keyboard::is_modifier(key) {
            return false;
        }
        // Windows skips the hook when it is busy, so a release may have been missed: the key's own state,
        // not yet updated here, tells. It knows nothing of the keys we swallowed.
        let was_down = keyboard::is_down(key) || self.swallowed.borrow().contains(&key.0);
        let is_repeat = !self.down.borrow_mut().insert(key.0) && was_down;
        let modifiers = Modifiers::now();
        let layout = keyboard::layout_of(unsafe { GetForegroundWindow() });
        let is_hotkey = {
            let engine = self.engine.borrow();
            let settings = engine.settings();
            settings.hotkey_enabled
                && !settings.is_paused(unix_now())
                && keyboard::is_hotkey(&settings.hotkey, key, modifiers, layout)
        };
        let is_searching = self.search.is_visible();
        let swallow = if is_searching && !is_hotkey {
            // The search panel's own keys.
            false
        } else if self.is_off_limits() && !is_searching {
            let effects = self.engine.borrow_mut().reset();
            self.apply(effects);
            false
        } else if is_hotkey {
            let effects = self.engine.borrow_mut().reset();
            self.apply(effects);
            if modifiers.win || modifiers.alt {
                keyboard::mask_modifiers();
            }
            // Holding the shortcut must not make the panel flicker.
            if !is_repeat {
                post(|| get().iter().for_each(|app| app.toggle_picker(Mode::Hotkey)));
            }
            true
        } else {
            let meaning = keyboard::meaning_of(key, event.scanCode, modifiers, layout);
            let now = Duration::from_millis(event.time.into());
            let response = self.engine.borrow_mut().key(meaning, is_repeat, now);
            self.apply(response.effects);
            response.swallow
        };
        if swallow {
            self.swallowed.borrow_mut().insert(key.0);
        }
        swallow
    }

    fn mouse_pressed(self: &Rc<Self>, event: &MSLLHOOKSTRUCT) {
        // A click on a cell of the inline panel still needs the typed length.
        if !self.inline.contains(event.pt) {
            let effects = self.engine.borrow_mut().close(Duration::from_millis(event.time.into()));
            self.apply(effects);
        }
    }

    fn foreground_changed(self: &Rc<Self>) {
        let target = Target::foreground();
        if let Some(target) = &target {
            // The taskbar and its flyouts take the focus when the tray icon is clicked.
            let class = win::class_name(target.window);
            let is_shell = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "NotifyIconOverflowWindow"]
                .contains(&class.as_str())
                || class.contains("XamlIslands")
                || class.contains("XamlExplorerHost");
            if !is_shell {
                *self.last_app.borrow_mut() = Some(target.clone());
            }
        }
        *self.foreground.borrow_mut() = target;
        let effects = self.engine.borrow_mut().reset();
        self.apply(effects);
    }

    // Effects

    fn apply(self: &Rc<Self>, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::LocateCaret(request) => {
                    self.look_at_focus(move |app, target, allowed, focus| {
                        app.anchor.set(anchor_of(focus));
                        *app.target.borrow_mut() = target;
                        let effects = app.engine.borrow_mut().inline_located(request, allowed);
                        app.apply(effects);
                    });
                }
                Effect::CheckField(request) => {
                    self.look_at_focus(move |app, target, allowed, _| {
                        *app.target.borrow_mut() = target;
                        app.engine.borrow_mut().field_checked(request, allowed);
                    });
                }
                // Windows are touched outside the hook.
                Effect::ShowInline => {
                    let view = &self.inline.view;
                    view.borrow_mut().open(Mode::Inline, self.target_name(), false);
                    post(sync_inline);
                }
                Effect::HideInline => post(sync_inline),
                Effect::UpdateInline => {
                    self.inline.view.borrow_mut().scroll_to_selection(&self.engine.borrow().picker);
                    self.inline.redraw();
                }
                // Not deferred: the next key typed must not come before it.
                Effect::Insert { text, delete, kind } => self.insert(&text, delete, kind),
            }
        }
    }

    /// Looks at the focused field on a worker thread, then calls `done` back here with whether typing
    /// into it is safe.
    fn look_at_focus(&self, done: impl FnOnce(&Rc<App>, Option<Target>, bool, Focus) + 'static) {
        let target = Target::foreground();
        // Our own test field: always fine, and the anchor is the pointer.
        let window = unsafe { GetForegroundWindow() };
        let is_composing = keyboard::is_input_method(keyboard::layout_of(window));
        let main = self.window.0 as usize;
        let window = window.0 as usize;
        let done: Box<dyn FnOnce(Focus)> = Box::new(move |focus| {
            if let Some(app) = get() {
                done(&app, target, !is_composing && !focus.is_password, focus);
            }
        });
        // Only runs back on this thread: the worker carries it as a plain address.
        let done = Box::into_raw(Box::new(done)) as usize;
        std::thread::spawn(move || {
            let focus = focus::look_at(HWND(window as _));
            let run = move || {
                // SAFETY: `done` comes from the `Box::into_raw` above and is taken back once.
                let done = unsafe { Box::from_raw(done as *mut Box<dyn FnOnce(Focus)>) };
                done(focus);
            };
            post_to(HWND(main as _), Box::new(run));
        });
    }

    fn target_name(&self) -> Option<String> {
        self.target.borrow().as_ref().map(|t| t.program.clone()).filter(|p| !p.is_empty())
    }

    /// Replaces the last `delete` characters of the target with `text`, if it still has the focus: a
    /// focus change must never send Backspaces to another app.
    fn insert(self: &Rc<Self>, text: &str, delete: usize, kind: InsertKind) {
        post(|| get().iter().for_each(|app| app.engine.borrow_mut().picker.history.flush()));
        let action = match kind {
            InsertKind::Pick(action) => action,
            InsertKind::Conversion | InsertKind::Undo => PickAction::Insert,
        };
        let window = self.window;
        let copy = |text: &str| {
            let text = text.to_owned();
            post(move || clipboard::copy(window, &text));
        };
        if action == PickAction::Copy {
            return copy(text);
        }
        let has_focus = match &*self.target.borrow() {
            Some(target) => target.has_focus(),
            // Our own test field.
            None => self.settings_window.borrow().as_ref().is_some_and(|s| s.is_test_field_focused()),
        };
        if !has_focus {
            if matches!(kind, InsertKind::Pick(_)) {
                copy(text);
            }
            return;
        }
        let keep = action == PickAction::InsertAndCopy;
        let method = self.engine.borrow().settings().insertion_method;
        if kind != InsertKind::Undo && method == InsertionMethod::Paste {
            let deleted = keyboard::type_text(delete, "");
            let text = text.to_owned();
            // The clipboard may call into the app that owns it: outside the hook.
            post(move || {
                if !deleted || !clipboard::paste(window, &text, keep, keyboard::press_paste) {
                    clipboard::copy(window, &text);
                }
            });
        } else if !keyboard::type_text(delete, text) || keep {
            copy(text);
        }
    }

    // The hotkey and tray picker

    pub fn toggle_picker(self: &Rc<Self>, mode: Mode) {
        let opening = self.opening.get() + 1;
        self.opening.set(opening);
        // A click on the tray icon has already closed it by taking its focus.
        let just_closed = self.closed_at.take().is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        if self.is_opening.replace(false) || self.search.is_visible() || just_closed {
            return self.search.hide();
        }
        if mode == Mode::Tray {
            *self.target.borrow_mut() = self.last_app.borrow().clone();
            return self.show_search(mode, anchor_of(Focus::default()));
        }
        self.is_opening.set(true);
        self.look_at_focus(move |app, target, _, focus| {
            if app.opening.get() != opening {
                return;
            }
            app.is_opening.set(false);
            // Input methods do not matter here: nothing gets deleted.
            if !focus.is_password {
                *app.target.borrow_mut() = target;
                app.show_search(mode, anchor_of(focus));
            }
        });
    }

    fn show_search(&self, mode: Mode, anchor: RECT) {
        self.engine.borrow_mut().picker.reset();
        self.search.view.borrow_mut().open(mode, self.target_name(), self.is_paused());
        self.search.show(anchor);
    }

    /// A key in the search field; true when handled.
    fn search_key(self: &Rc<Self>, key: VIRTUAL_KEY) -> bool {
        let modifiers = Modifiers::now();
        if modifiers.ctrl || modifiers.alt || modifiers.shift && key != VK_TAB {
            return false;
        }
        let move_to = |direction| {
            self.engine.borrow_mut().picker.move_selection(direction);
            self.search.view.borrow_mut().scroll_to_selection(&self.engine.borrow().picker);
            self.search.redraw();
        };
        match key {
            VK_LEFT => move_to(Direction::Left),
            VK_RIGHT => move_to(Direction::Right),
            VK_UP => move_to(Direction::Up),
            VK_DOWN => move_to(Direction::Down),
            VK_RETURN => self.confirm(),
            VK_ESCAPE => self.close_search(),
            VK_TAB => {
                self.engine.borrow_mut().picker.cycle_tab(modifiers.shift);
                self.search.view.borrow_mut().scroll_to_top();
                self.search.redraw();
            }
            _ => return false,
        }
        true
    }

    /// Closes the search panel and gives the focus back.
    fn close_search(&self) {
        self.search.hide();
        if let Some(target) = &*self.target.borrow() {
            let _ = unsafe { SetForegroundWindow(target.window) };
        }
    }

    pub fn panel_action(self: &Rc<Self>, panel: &Rc<Panel>, action: Action) {
        let is_inline = Rc::ptr_eq(panel, &self.inline);
        match action {
            Action::Query(query) => {
                self.engine.borrow_mut().picker.set_query(&query);
                panel.view.borrow_mut().scroll_to_top();
            }
            Action::FocusLost => {
                if self.search.is_visible() {
                    self.closed_at.set(Some(Instant::now()));
                    self.search.hide();
                }
                return;
            }
            Action::Scroll(delta) => panel.view.borrow_mut().scroll_by(&self.engine.borrow().picker, delta),
            Action::Hover(position) => {
                let hit =
                    position.and_then(|(x, y)| panel.view.borrow().hit(&self.engine.borrow().picker, x, y));
                if !panel.view.borrow_mut().set_hover(hit) {
                    return;
                }
            }
            Action::Click(x, y) => {
                let hit = panel.view.borrow().hit(&self.engine.borrow().picker, x, y);
                match hit {
                    Some(Hit::Button(button)) => return self.click_button(button, is_inline),
                    Some(hit) => {
                        let picked = panel.view.borrow_mut().click(&mut self.engine.borrow_mut().picker, hit);
                        if picked && is_inline {
                            let effects = self.engine.borrow_mut().click_inline();
                            return self.apply(effects);
                        }
                        if picked {
                            return self.confirm();
                        }
                    }
                    None => {}
                }
            }
        }
        panel.redraw();
    }

    fn click_button(self: &Rc<Self>, button: Button, is_inline: bool) {
        let name = self.target_name();
        if is_inline {
            let effects = self.engine.borrow_mut().reset();
            self.apply(effects);
        } else {
            self.close_search();
        }
        match button {
            Button::Ignore => {
                if let Some(name) = name {
                    self.update_settings(|s| s.ignored_apps.push(name));
                }
            }
            Button::Pause => self.toggle_pause(),
            Button::Settings => self.show_settings(),
        }
    }

    /// Enter or a click in the search panel.
    fn confirm(self: &Rc<Self>) {
        let Some(text) = self.engine.borrow_mut().confirm() else { return };
        self.engine.borrow_mut().picker.history.flush();
        let action = {
            let engine = self.engine.borrow();
            match self.search.view.borrow().mode {
                Mode::Tray => engine.settings().tray_action,
                _ => engine.settings().hotkey_action,
            }
        };
        self.close_search();
        if action == PickAction::Copy || self.target.borrow().is_none() {
            return clipboard::copy(self.window, &text);
        }
        self.insert_when_focused(text, action, 6);
    }

    /// Inserts once the target has the focus back; after too many tries `insert` copies instead.
    fn insert_when_focused(self: &Rc<Self>, text: String, action: PickAction, tries: u32) {
        after(INSERTION_DELAY_MS, move || {
            let Some(app) = get() else { return };
            let has_focus = app.target.borrow().as_ref().is_some_and(Target::has_focus);
            if !has_focus && tries > 0 {
                return app.insert_when_focused(text, action, tries - 1);
            }
            app.insert(&text, 0, InsertKind::Pick(action));
        });
    }
}

/// Brings the inline panel in line with the engine.
fn sync_inline() {
    let Some(app) = get() else { return };
    let is_wanted = app.engine.borrow().is_inline_visible();
    if is_wanted {
        app.inline.show(app.anchor.get());
    } else {
        app.inline.hide();
    }
}

/// The caret, else the pointer.
fn anchor_of(focus: Focus) -> RECT {
    focus.caret.unwrap_or_else(|| {
        let mut point = POINT::default();
        let _ = unsafe { GetCursorPos(&mut point) };
        RECT { left: point.x, top: point.y, right: point.x, bottom: point.y }
    })
}

// Deferred work

/// Runs `action` from the message loop, after the current message or hook callback.
pub fn post(action: impl FnOnce() + 'static) {
    if let Some(app) = get() {
        post_to(app.window, Box::new(action));
    }
}

fn post_to(window: HWND, action: Box<dyn FnOnce()>) {
    let action = Box::into_raw(Box::new(action));
    unsafe {
        if PostMessageW(Some(window), WM_RUN, WPARAM(0), LPARAM(action as isize)).is_err() {
            // The app is quitting. Not dropped: it may belong to another thread.
            std::mem::forget(Box::from_raw(action));
        }
    }
}

/// Runs `action` once, `ms` milliseconds from now.
pub fn after(ms: u32, action: impl FnOnce() + 'static) {
    let id = unsafe { SetTimer(None, 0, ms, Some(timer_fired)) };
    if id != 0 {
        TIMERS.with(|timers| timers.borrow_mut().insert(id, Box::new(action)));
    }
}

extern "system" fn timer_fired(_: HWND, _: u32, id: usize, _: u32) {
    let _ = unsafe { KillTimer(None, id) };
    let action = TIMERS.with(|timers| timers.borrow_mut().remove(&id));
    if let Some(action) = action {
        action();
    }
}

extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_RUN {
        // SAFETY: only `post_to` sends this message, each time with a box of its own.
        let action = unsafe { Box::from_raw(lparam.0 as *mut Box<dyn FnOnce()>) };
        action();
        return LRESULT(0);
    }
    if let Some(app) = get() {
        match message {
            WM_TRAY => tray::on_message(&app, lparam),
            WM_COMMAND_LINE => app.command(wparam.0),
            // Explorer restarted: the icon is gone.
            _ if message == app.taskbar_created => app.settings_applied(),
            WM_ENDSESSION => app.engine.borrow_mut().picker.history.flush(),
            _ => {}
        }
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        // Our own keys come back through here while we send them.
        if event.dwExtraInfo != TAG {
            let is_press = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            if get().is_some_and(|app| app.key_event(event, is_press)) {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(wparam.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN)
    {
        if let Some(app) = get() {
            app.mouse_pressed(unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) });
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

extern "system" fn foreground_changed(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    if let Some(app) = get() {
        app.foreground_changed();
    }
}

/// Shows `text` in an information box.
pub fn info_box(owner: HWND, text: &str) {
    let text = wide(text);
    unsafe { MessageBoxW(Some(owner), pcwstr(&text), w!("FastMoji"), MB_OK | MB_ICONINFORMATION) };
}
