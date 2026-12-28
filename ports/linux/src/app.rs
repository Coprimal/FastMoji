//! Ties the key stream, the shared engine, the panels, the tray icon and the settings together.
//! Everything here runs on the GTK main thread.

use crate::clipboard;
use crate::focus::{self, Focus, FocusFinder};
use crate::panel::{self, Action, Panel};
use crate::settings_window::SettingsWindow;
use crate::tray::Tray;
use crate::x11::{self, Bounds, Input, KeyEvent, Target, X11};
use fastmoji_core::engine::{Effect, Engine, InsertKind, Interception, Key};
use fastmoji_core::history::History;
use fastmoji_core::picker::Direction;
use fastmoji_core::settings::{unix_now, InsertionMethod, PickAction, Settings};
use fastmoji_core::view::{self, Button, Hit, Mode, Rect};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PAUSE_SECONDS: f64 = 3600.0;
/// Lets the app take the focus back before keys are typed into it.
const INSERTION_DELAY: Duration = Duration::from_millis(80);

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

pub fn get() -> Option<Rc<App>> {
    APP.with(|app| app.borrow().clone())
}

/// Handles a command line, of this launch or of a later one.
pub fn command(application: &gtk::Application, argument: &str) {
    if argument == "--quit" {
        // Also when it was not running: nothing was started.
        application.quit();
        return;
    }
    let (app, is_first) = match get() {
        Some(app) => (app, false),
        None => (App::start(application), true),
    };
    match argument {
        "--pick" => app.toggle_picker(Mode::Hotkey, 0),
        "--settings" => app.show_settings(),
        "--pause" if !app.is_paused() => app.toggle_pause(),
        "--resume" if app.is_paused() => app.toggle_pause(),
        "" if !is_first || !app.engine.borrow().settings().welcome_shown => app.show_settings(),
        _ => {}
    }
}

pub fn shutdown() {
    let Some(app) = APP.with(|app| app.borrow_mut().take()) else { return };
    app.engine.borrow_mut().picker.history.flush();
    app.tray.take();
    if let Some(x11) = &app.x11 {
        x11.shutdown();
    }
    if let Some(focus) = &app.focus {
        focus.stop();
    }
    clipboard::store();
}

pub struct App {
    application: gtk::Application,
    pub engine: RefCell<Engine>,
    settings_path: PathBuf,
    /// `None` on Wayland (or without RECORD): no inline trigger, no hotkey.
    x11: Option<X11>,
    inputs: Receiver<Input>,
    focus: Option<Arc<FocusFinder>>,
    inline: Rc<Panel>,
    search: Rc<Panel>,
    settings_window: RefCell<Option<Rc<SettingsWindow>>>,
    tray: RefCell<Option<Tray>>,
    /// The app that has the focus, kept up to date by the window manager's notifications.
    active: RefCell<Option<Target>>,
    /// The app the open picker inserts into.
    target: RefCell<Option<Target>>,
    /// Where the inline panel opens.
    anchor: Cell<Rect>,
    /// Bumped per opening of the search panel, so a late caret lookup is dropped.
    opening: Cell<u64>,
    is_opening: Cell<bool>,
    /// When the search panel last closed because it lost the focus.
    closed_at: Cell<Option<Instant>>,
    /// Time of the last input, for focus requests.
    last_time: Cell<u32>,
    /// The "try it here" field of Settings has the focus: FastMoji works in it.
    pub test_field_focused: Cell<bool>,
    /// Settings is recording a shortcut: the current one is released.
    pub is_recording: Cell<bool>,
    resume_timer: RefCell<Option<glib::SourceId>>,
}

impl App {
    fn start(application: &gtk::Application) -> Rc<App> {
        let config = glib::user_config_dir().join("fastmoji");
        let settings_path = config.join("settings.json");
        let settings = Settings::load(&settings_path);
        let history = History::load(glib::user_data_dir().join("fastmoji").join("history.json"));
        let version = panel::max_emoji_version();

        let (sender, inputs) = channel();
        let on_x11 = gdk::Display::default().is_some_and(|d| d.is::<gdkx11::X11Display>());
        let x11 = if on_x11 {
            let wake = || glib::MainContext::default().invoke(|| get().iter().for_each(|app| app.drain()));
            X11::start(sender, wake)
                .inspect_err(|e| eprintln!("fastmoji: no inline trigger or hotkey: {e}"))
                .ok()
        } else {
            None
        };
        let app = Rc::new(App {
            application: application.clone(),
            engine: RefCell::new(Engine::new(settings, history, version, Interception::Navigation)),
            settings_path,
            focus: x11.is_some().then(|| Arc::new(FocusFinder::new())),
            active: RefCell::new(x11.as_ref().and_then(X11::active_target)),
            x11,
            inputs,
            inline: Panel::new(application, false),
            search: Panel::new(application, true),
            settings_window: RefCell::default(),
            tray: RefCell::default(),
            target: RefCell::default(),
            anchor: Cell::new(Rect::new(0.0, 0.0, 0.0, 0.0)),
            opening: Cell::default(),
            is_opening: Cell::default(),
            closed_at: Cell::default(),
            last_time: Cell::default(),
            test_field_focused: Cell::default(),
            is_recording: Cell::default(),
            resume_timer: RefCell::default(),
        });
        APP.with(|slot| *slot.borrow_mut() = Some(app.clone()));
        // Keeps running without a window.
        std::mem::forget(application.hold());
        app.settings_applied();
        app
    }

    pub fn has_keyboard(&self) -> bool {
        self.x11.is_some()
    }

    pub fn is_paused(&self) -> bool {
        self.engine.borrow().settings().is_paused(unix_now())
    }

    pub fn is_dark(&self) -> bool {
        // The desktop's own preference first; GTK 3 only knows about themes.
        const SCHEMA: &str = "org.gnome.desktop.interface";
        let schema = gio::SettingsSchemaSource::default().and_then(|s| s.lookup(SCHEMA, true));
        if schema.is_some_and(|s| s.has_key("color-scheme"))
            && gio::Settings::new(SCHEMA).string("color-scheme") == "prefer-dark"
        {
            return true;
        }
        gtk::Settings::default().is_some_and(|s| {
            s.is_gtk_application_prefer_dark_theme()
                || s.gtk_theme_name().is_some_and(|name| name.to_lowercase().contains("dark"))
        })
    }

    pub fn quit(&self) {
        self.application.quit();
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
        if let Err(e) = self.engine.borrow().settings().save(&self.settings_path) {
            eprintln!("fastmoji: cannot save {}: {e}", self.settings_path.display());
        }
        self.settings_applied();
    }

    /// Brings the hotkey grab, the tray icon and the resume timer in line with the settings.
    /// Returns false when the hotkey belongs to another app.
    pub fn settings_applied(&self) -> bool {
        let settings = self.engine.borrow().settings().clone();
        let paused = settings.is_paused(unix_now());
        let mut has_hotkey = true;
        if let Some(x11) = &self.x11 {
            let wanted = settings.hotkey_enabled && !paused && !self.is_recording.get();
            has_hotkey = x11.grab_hotkey(wanted.then_some(&settings.hotkey));
            if !has_hotkey {
                eprintln!("fastmoji: {} is already used by another app", settings.hotkey);
            }
        }
        if settings.tray_enabled {
            self.tray.borrow_mut().get_or_insert_with(|| Tray::new(paused)).set_paused(paused);
        } else {
            self.tray.take();
        }
        if let Some(timer) = self.resume_timer.take() {
            timer.remove();
        }
        if paused {
            let seconds = (settings.paused_until - unix_now()).clamp(0.0, 1e6) as u32 + 1;
            let timer = glib::timeout_add_seconds_local_once(seconds, || {
                if let Some(app) = get() {
                    app.resume_timer.take();
                    app.settings_applied();
                }
            });
            *self.resume_timer.borrow_mut() = Some(timer);
        }
        has_hotkey
    }

    pub fn tray_connected(&self) {
        if let Some(tray) = &*self.tray.borrow() {
            tray.forget_retry();
        }
    }

    pub fn toggle_pause(self: &Rc<Self>) {
        let until = if self.is_paused() { 0.0 } else { unix_now() + PAUSE_SECONDS };
        self.update_settings(|s| s.paused_until = until);
    }

    pub fn show_settings(self: &Rc<Self>) {
        self.close_search();
        let window =
            self.settings_window.borrow_mut().get_or_insert_with(|| SettingsWindow::new(self)).clone();
        window.present(self);
        self.update_settings(|s| s.welcome_shown = true);
    }

    // Keys

    fn drain(self: &Rc<Self>) {
        while let Ok(input) = self.inputs.try_recv() {
            self.handle(input);
        }
    }

    fn handle(self: &Rc<Self>, input: Input) {
        let Some(x11) = &self.x11 else { return };
        match input {
            Input::Key(event) => {
                if event.pressed && x11.is_own(&event) {
                    return;
                }
                let is_repeat = x11.is_repeat(&event);
                if event.pressed {
                    self.last_time.set(event.time);
                    self.key_pressed(&event, is_repeat);
                }
            }
            Input::ButtonPress { x, y, time } => {
                self.last_time.set(time);
                // A click on a cell of the inline panel still needs the typed length.
                if !self.inline_contains(x.into(), y.into()) {
                    let effects = self.engine.borrow_mut().close(server_time(time));
                    self.apply(effects);
                }
            }
            Input::Grabbed(event) => self.grabbed_key(x11, event),
            Input::ActiveWindowChanged => {
                let active = x11.active_target();
                let changed = {
                    let mut current = self.active.borrow_mut();
                    let window = |t: &Option<Target>| t.as_ref().map(|t| t.window);
                    let changed = window(&current) != window(&active);
                    *current = active;
                    changed
                };
                if changed {
                    let effects = self.engine.borrow_mut().reset();
                    self.apply(effects);
                }
            }
        }
    }

    fn inline_contains(&self, x: i32, y: i32) -> bool {
        if !self.inline.is_visible() {
            return false;
        }
        let scale = self.inline.window.scale_factor();
        let (left, top) = self.inline.window.position();
        let (width, height) = self.inline.window.size();
        let bounds = Bounds { x: left * scale, y: top * scale, width: width * scale, height: height * scale };
        bounds.contains(x, y)
    }

    /// The focused app is ignored, or is FastMoji itself (other than its test field).
    fn is_off_limits(&self) -> bool {
        if self.x11.as_ref().is_some_and(|x| !x.reports_focus_changes()) {
            *self.active.borrow_mut() = self.active_now();
        }
        match &*self.active.borrow() {
            Some(t) if t.pid == Some(std::process::id()) => !self.test_field_focused.get(),
            Some(t) => self.engine.borrow().settings().is_app_ignored(&t.class),
            None => false,
        }
    }

    fn key_pressed(self: &Rc<Self>, event: &KeyEvent, is_repeat: bool) {
        let Some(key) = key_of(event) else { return };
        let is_navigation = matches!(key, Key::Enter | Key::Tab | Key::Escape | Key::Arrow(_));
        if is_navigation && self.engine.borrow().is_inline_visible() {
            // Grabbed: handled when it comes in as such.
            return;
        }
        let effects = if self.is_off_limits() {
            self.engine.borrow_mut().reset()
        } else {
            self.engine.borrow_mut().key(key, is_repeat, server_time(event.time)).effects
        };
        self.apply(effects);
    }

    /// A grabbed key: the keyboard stays frozen until `swallow` or `replay`.
    fn grabbed_key(self: &Rc<Self>, x11: &X11, event: KeyEvent) {
        // It comes on another connection than the watched keys: catch up with those first, up to
        // this same key, so the query is complete.
        let mut is_repeat = false;
        while let Ok(input) = self.inputs.recv_timeout(Duration::from_millis(60)) {
            match input {
                Input::Key(e) if e.pressed && e.code == event.code && e.time == event.time => {
                    is_repeat = x11.is_repeat(&e);
                    break;
                }
                input => self.handle(input),
            }
        }
        self.last_time.set(event.time);
        if x11.is_hotkey(&event) {
            if self.is_off_limits() && !self.search.is_visible() {
                x11.replay();
                return;
            }
            x11.swallow();
            let effects = self.engine.borrow_mut().reset();
            self.apply(effects);
            // Holding the shortcut must not make the panel flicker.
            if !is_repeat {
                self.toggle_picker(Mode::Hotkey, event.time);
            }
            return;
        }
        let key = key_of(&event).filter(|_| self.engine.borrow().is_inline_visible());
        let Some(key) = key else { return x11.replay() };
        let response = self.engine.borrow_mut().key(key, is_repeat, server_time(event.time));
        if response.swallow {
            x11.swallow();
        } else {
            x11.replay();
        }
        self.apply(response.effects);
    }

    // Effects

    fn apply(self: &Rc<Self>, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::LocateCaret(request) => {
                    let target = self.active_now();
                    self.look_at_focus(true, move |app, allowed, focus| {
                        app.anchor.set(app.anchor_of(focus, target.as_ref()));
                        *app.target.borrow_mut() = target;
                        let effects = app.engine.borrow_mut().inline_located(request, allowed);
                        app.apply(effects);
                    });
                }
                Effect::CheckField(request) => {
                    let target = self.active_now();
                    self.look_at_focus(true, move |app, allowed, _| {
                        *app.target.borrow_mut() = target;
                        app.engine.borrow_mut().field_checked(request, allowed);
                    });
                }
                Effect::ShowInline => {
                    let name = self.target_name();
                    self.inline.view.borrow_mut().open(Mode::Inline, name, false);
                    self.inline.show(self.place(self.anchor.get()), 0);
                    if let Some(x11) = &self.x11 {
                        x11.grab_navigation();
                    }
                }
                Effect::HideInline => {
                    if let Some(x11) = &self.x11 {
                        x11.ungrab_navigation();
                    }
                    self.inline.hide();
                }
                Effect::UpdateInline => {
                    self.inline.view.borrow_mut().scroll_to_selection(&self.engine.borrow().picker);
                    self.inline.redraw();
                }
                Effect::Insert { text, delete, kind } => self.insert(&text, delete, kind),
            }
        }
        self.engine.borrow_mut().picker.history.flush();
    }

    fn active_now(&self) -> Option<Target> {
        self.x11.as_ref()?.active_target()
    }

    /// Reads the focused element (and the input method) on a worker thread, then calls `done` back
    /// here with whether typing into it is safe.
    fn look_at_focus(
        &self,
        check_input_method: bool,
        done: impl FnOnce(&Rc<App>, bool, Option<Focus>) + 'static,
    ) {
        let finder = self.focus.clone();
        let done = glib::thread_guard::ThreadGuard::new(done);
        std::thread::spawn(move || {
            let composing = check_input_method && focus::is_input_method_active();
            let focus = finder.and_then(|f| f.query());
            // An app that exposes nothing must not turn FastMoji off everywhere.
            let allowed = !composing && !focus.is_some_and(|f| f.is_password);
            glib::MainContext::default().invoke(move || {
                if let Some(app) = get() {
                    done.into_inner()(&app, allowed, focus);
                }
            });
        });
    }

    /// The caret in GTK's coordinates, else the pointer.
    fn anchor_of(&self, focus: Option<Focus>, target: Option<&Target>) -> Rect {
        let scale = self.inline.window.scale_factor();
        if let (Some([x, y, w, h]), Some(target)) = (focus.and_then(|f| f.caret), target) {
            // Toolkits disagree on whether these are scaled: keep what falls inside the window.
            for factor in [1, scale] {
                if target.bounds.contains(x * factor, y * factor) {
                    let logical = |v: i32| (v * factor) as f32 / scale as f32;
                    return Rect::new(logical(x), logical(y), logical(w), logical(h));
                }
            }
        }
        let pointer = gdk::Display::default().and_then(|d| d.default_seat()).and_then(|s| s.pointer());
        let (x, y) = pointer.map_or((0, 0), |p| {
            let (_, x, y) = p.position();
            (x, y)
        });
        Rect::new(x as f32, y as f32, 0.0, 0.0)
    }

    fn place(&self, anchor: Rect) -> (i32, i32) {
        let monitor = gdk::Display::default()
            .and_then(|d| d.monitor_at_point(anchor.x as i32, anchor.y as i32))
            .map(|m| m.workarea());
        let Some(area) = monitor else { return (anchor.x as i32, anchor.y as i32) };
        let area = Rect::new(area.x() as f32, area.y() as f32, area.width() as f32, area.height() as f32);
        let (x, y) = view::place(anchor, (view::WIDTH, view::HEIGHT), area, 4.0);
        (x as i32, y as i32)
    }

    fn target_name(&self) -> Option<String> {
        let target = self.target.borrow();
        let target = target.as_ref().filter(|t| t.pid != Some(std::process::id()))?;
        Some(target.class.clone()).filter(|c| !c.is_empty())
    }

    /// Replaces the last `delete` characters of the target app with `text`, if it still has the
    /// focus: a focus change must never send Backspaces to another app.
    fn insert(self: &Rc<Self>, text: &str, delete: usize, kind: InsertKind) {
        let action = match kind {
            InsertKind::Pick(action) => action,
            InsertKind::Conversion | InsertKind::Undo => PickAction::Insert,
        };
        if action == PickAction::Copy {
            return clipboard::copy(text);
        }
        let Some(x11) = &self.x11 else { return clipboard::copy(text) };
        let target = self.target.borrow().clone();
        let has_focus = |target: &Target| x11.active_target().is_some_and(|a| a.window == target.window);
        let Some(target) = target.filter(has_focus) else {
            if matches!(kind, InsertKind::Pick(_)) {
                clipboard::copy(text);
            }
            return;
        };
        // Keys typed since the one that caused this are already in the app: delete them too and type
        // them again after the text.
        let (later, typed) =
            if delete > 0 { self.keys_typed_since(x11) } else { (vec![], Some(String::new())) };
        if let Some(typed) = typed {
            let delete = delete + typed.chars().count();
            self.replace(x11, &target, format!("{text}{typed}"), text, delete, kind, action);
        }
        later.into_iter().for_each(|input| self.handle(input));
    }

    /// Takes the inputs that are waiting, with the text they typed: `None` when it is not plain text
    /// (an arrow, a click, …), so the caret may no longer be where the replacement belongs.
    fn keys_typed_since(&self, x11: &X11) -> (Vec<Input>, Option<String>) {
        let mut inputs = Vec::new();
        let mut typed = Some(String::new());
        while let Ok(input) = self.inputs.try_recv() {
            match input {
                Input::Key(event) if event.pressed && x11.is_own(&event) => continue,
                Input::Key(event) if event.pressed => match (key_of(&event), &mut typed) {
                    (Some(Key::Char(c)), Some(typed)) => typed.push(c),
                    (Some(Key::Space), Some(typed)) => typed.push(' '),
                    (None, _) => {}
                    _ => typed = None,
                },
                Input::Key(_) => {}
                _ => typed = None,
            }
            inputs.push(input);
        }
        (inputs, typed)
    }

    /// `text` is what goes into the app, `picked` what a copy holds.
    #[allow(clippy::too_many_arguments)]
    fn replace(
        &self,
        x11: &X11,
        target: &Target,
        text: String,
        picked: &str,
        delete: usize,
        kind: InsertKind,
        action: PickAction,
    ) {
        let should_paste = kind != InsertKind::Undo
            && x11::can_paste(&target.class)
            && self.engine.borrow().settings().insertion_method == InsertionMethod::Paste;
        let result = if should_paste {
            let in_terminal = x11::is_terminal(&target.class);
            let press = move || {
                if let Some(Err(e)) = get().and_then(|a| Some(a.x11.as_ref()?.press_paste(in_terminal))) {
                    eprintln!("fastmoji: cannot paste: {e}");
                }
            };
            let deleted = x11.type_text(delete, "");
            if deleted.is_ok() {
                let keep = (action == PickAction::InsertAndCopy).then(|| picked.to_owned());
                clipboard::paste(text, keep, press);
            }
            deleted
        } else {
            if action == PickAction::InsertAndCopy {
                clipboard::copy(picked);
            }
            x11.type_text(delete, &text)
        };
        if let Err(e) = result {
            eprintln!("fastmoji: cannot type, copied instead: {e}");
            clipboard::copy(picked);
        }
    }

    // The hotkey and tray picker

    /// `time` is the X server time of the key press, 0 when unknown.
    pub fn toggle_picker(self: &Rc<Self>, mode: Mode, time: u32) {
        let opening = self.opening.get() + 1;
        self.opening.set(opening);
        // Pressing the shortcut (or the tray icon) may already have closed it by taking its focus.
        let just_closed = self.closed_at.take().is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        if self.is_opening.replace(false) || self.search.is_visible() || just_closed {
            return self.close_search();
        }
        let target = self.active_now();
        let is_own = target.as_ref().is_some_and(|t| t.pid == Some(std::process::id()));
        let target = target.filter(|_| !is_own);
        *self.target.borrow_mut() = target.clone();
        if mode == Mode::Tray || target.is_none() {
            return self.show_search(mode, self.anchor_of(None, None), time);
        }
        self.is_opening.set(true);
        self.look_at_focus(false, move |app, allowed, focus| {
            if app.opening.get() != opening {
                return;
            }
            app.is_opening.set(false);
            if allowed {
                let anchor = app.anchor_of(focus, target.as_ref());
                app.show_search(mode, anchor, time);
            }
        });
    }

    fn show_search(&self, mode: Mode, anchor: Rect, time: u32) {
        self.engine.borrow_mut().picker.reset();
        let name = if self.has_keyboard() { self.target_name() } else { None };
        self.search.view.borrow_mut().open(mode, name, self.is_paused());
        let time = if time == 0 { self.last_time.get() } else { time };
        self.search.show(self.place(anchor), time);
    }

    /// The search panel is on screen: only now does the window manager take a focus request for it.
    pub fn search_mapped(&self) {
        if let (Some(x11), Some(window)) = (&self.x11, self.search.window.window()) {
            if let Ok(window) = window.downcast::<gdkx11::X11Window>() {
                x11.activate(window.xid() as u32, self.last_time.get());
            }
        }
    }

    fn close_search(&self) {
        self.search.hide();
    }

    pub fn panel_action(self: &Rc<Self>, panel: &Rc<Panel>, action: Action) {
        let is_inline = Rc::ptr_eq(panel, &self.inline);
        match action {
            Action::Query(query) => {
                self.engine.borrow_mut().picker.set_query(&query);
                panel.view.borrow_mut().scroll_to_top();
            }
            Action::Move(direction) => {
                self.engine.borrow_mut().picker.move_selection(direction);
                panel.view.borrow_mut().scroll_to_selection(&self.engine.borrow().picker);
            }
            Action::NextTab { backwards } => {
                self.engine.borrow_mut().picker.cycle_tab(backwards);
                panel.view.borrow_mut().scroll_to_top();
            }
            Action::Confirm => return self.confirm(),
            Action::Cancel => return self.close_search(),
            Action::FocusLost => {
                if self.search.is_visible() {
                    self.closed_at.set(Some(Instant::now()));
                }
                return self.close_search();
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
        }
        self.close_search();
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
        let target = self.target.borrow().clone();
        let can_insert = action != PickAction::Copy && (target.is_some() || !self.has_keyboard());
        if !self.has_keyboard() {
            // Wayland takes a copy only from the focused window: before closing it.
            clipboard::copy(&text);
        }
        self.close_search();
        if !can_insert {
            return clipboard::copy(&text);
        }
        let Some((x11, target)) = self.x11.as_ref().zip(target) else {
            glib::timeout_add_local_once(INSERTION_DELAY, move || type_on_wayland(&text));
            return;
        };
        if x11.active_target().is_none_or(|a| a.window != target.window) {
            x11.activate(target.window, self.last_time.get());
        }
        self.insert_when_focused(target, text, action, 6);
    }

    /// Inserts once `target` has the focus back; after too many tries `insert` copies instead.
    fn insert_when_focused(self: &Rc<Self>, target: Target, text: String, action: PickAction, tries: u32) {
        glib::timeout_add_local_once(INSERTION_DELAY, move || {
            let Some(app) = get() else { return };
            let has_focus = app.active_now().is_some_and(|a| a.window == target.window);
            if !has_focus && tries > 0 {
                return app.insert_when_focused(target, text, action, tries - 1);
            }
            app.insert(&text, 0, InsertKind::Pick(action));
        });
    }
}

/// `wtype` types through the virtual keyboard protocol of wlroots compositors (Sway, Hyprland, …).
/// Elsewhere the emoji, already on the clipboard, is there to paste.
fn type_on_wayland(text: &str) {
    if let Ok(mut child) = Command::new("wtype").args(["--", text]).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

fn server_time(time: u32) -> Duration {
    Duration::from_millis(time.into())
}

/// What a key press means, `None` for a modifier on its own.
fn key_of(event: &KeyEvent) -> Option<Key> {
    use gdk::keys::constants as key;
    let keymap = gdk::Keymap::for_display(&gdk::Display::default()?)?;
    let group = i32::from((event.state >> 13) & 3);
    let state = gdk::ModifierType::from_bits_truncate(u32::from(event.state) & 0xff);
    let Some((keyval, ..)) = keymap.translate_keyboard_state(event.code.into(), state, group) else {
        return Some(Key::Other);
    };
    // Shift_L…Hyper_R, ISO_Lock…ISO_Last_Group_Lock and Num_Lock.
    if matches!(keyval, 0xffe1..=0xffee | 0xfe01..=0xfe0f | 0xfe11..=0xfe13 | 0xff7e | 0xff7f) {
        return None;
    }
    let shortcut =
        gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::MOD1_MASK | gdk::ModifierType::MOD4_MASK;
    if state.intersects(shortcut) {
        return Some(Key::Other);
    }
    Some(match gdk::keys::Key::from(keyval) {
        key::Return | key::KP_Enter => Key::Enter,
        key::Tab | key::ISO_Left_Tab => Key::Tab,
        key::BackSpace => Key::Backspace,
        key::Escape => Key::Escape,
        key::Left => Key::Arrow(Direction::Left),
        key::Right => Key::Arrow(Direction::Right),
        key::Up => Key::Arrow(Direction::Up),
        key::Down => Key::Arrow(Direction::Down),
        other => match other.to_unicode() {
            Some(' ') => Key::Space,
            Some(c) if !c.is_control() => Key::Char(c),
            _ => Key::Other,
        },
    })
}
