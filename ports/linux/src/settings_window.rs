//! The Settings window. Every control applies at once.

use crate::app::{self, App};
use crate::tray::logo;
use fastmoji_core::settings::*;
use fastmoji_core::trigger::MAX_QUERY_LEN;
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

/// Shows the settings in one widget.
type Refresh = Box<dyn Fn(&Settings)>;

pub struct SettingsWindow {
    window: gtk::Window,
    /// Controls that other parts of the app can change behind the window's back.
    refresh: RefCell<Vec<Refresh>>,
    /// Set while refreshing, so the controls don't write back.
    refreshing: Cell<bool>,
}

type Change<T> = Box<dyn Fn(&mut Settings, T)>;

impl SettingsWindow {
    pub fn new(app: &Rc<App>) -> Rc<Self> {
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title("FastMoji Settings");
        window.set_default_size(720, 560);
        window.set_position(gtk::WindowPosition::Center);
        window.set_icon(logo(64).as_ref());
        let this = Rc::new(Self { window, refresh: RefCell::default(), refreshing: Cell::new(false) });

        let stack = gtk::Stack::new();
        for (name, page) in [
            ("General", this.general(app)),
            ("Triggers", this.triggers(app)),
            ("Insertion", this.insertion()),
            ("Aliases", this.aliases()),
            ("Ignored", this.ignored()),
        ] {
            let scroller = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
            scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
            scroller.add(&page);
            stack.add_titled(&scroller, name, name);
        }
        let sidebar = gtk::StackSidebar::new();
        sidebar.set_stack(&stack);
        sidebar.set_size_request(130, -1);
        let columns = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        columns.pack_start(&sidebar, false, false, 0);
        columns.pack_start(&stack, true, true, 0);
        this.window.add(&columns);
        columns.show_all();

        // Reused: closing only hides it.
        this.window.connect_delete_event(|window, _| {
            window.hide();
            if let Some(app) = app::get() {
                app.test_field_focused.set(false);
            }
            glib::Propagation::Stop
        });
        this
    }

    pub fn present(&self, app: &App) {
        let settings = app.engine.borrow().settings().clone();
        if let Some(gtk_settings) = gtk::Settings::default() {
            gtk_settings.set_gtk_application_prefer_dark_theme(app.is_dark());
        }
        self.refreshing.set(true);
        self.refresh.borrow().iter().for_each(|refresh| refresh(&settings));
        self.refreshing.set(false);
        self.window.present_with_time(gtk::current_event_time());
    }

    // Controls

    fn update(self: &Rc<Self>, change: impl FnOnce(&mut Settings)) {
        if !self.refreshing.get() {
            if let Some(app) = app::get() {
                app.update_settings(change);
            }
        }
    }

    fn on_refresh(&self, refresh: impl Fn(&Settings) + 'static) {
        self.refresh.borrow_mut().push(Box::new(refresh));
    }

    fn check(
        self: &Rc<Self>,
        label: &str,
        read: fn(&Settings) -> bool,
        write: fn(&mut Settings, bool),
    ) -> gtk::CheckButton {
        let check = gtk::CheckButton::with_label(label);
        let this = Rc::downgrade(self);
        check.connect_toggled(move |check| {
            let Some(this) = this.upgrade() else { return };
            this.update(|s| write(s, check.is_active()));
            // A refused change (the last trigger or content kind) flips back.
            let stored = app::get().map(|a| read(a.engine.borrow().settings()));
            if stored.is_some_and(|on| on != check.is_active()) && !this.refreshing.get() {
                check.set_active(!check.is_active());
            }
        });
        self.on_refresh({
            let check = check.clone();
            move |s| check.set_active(read(s))
        });
        check
    }

    fn choice<T: Copy + PartialEq + 'static>(
        self: &Rc<Self>,
        options: &'static [(T, &'static str)],
        read: fn(&Settings) -> T,
        write: Change<T>,
    ) -> gtk::ComboBoxText {
        let combo = gtk::ComboBoxText::new();
        options.iter().for_each(|(_, title)| combo.append_text(title));
        let this = Rc::downgrade(self);
        combo.connect_changed(move |combo| {
            if let (Some(this), Some(i)) = (this.upgrade(), combo.active()) {
                this.update(|s| write(s, options[i as usize].0));
            }
        });
        self.on_refresh({
            let combo = combo.clone();
            move |s| combo.set_active(options.iter().position(|(v, _)| *v == read(s)).map(|i| i as u32))
        });
        combo
    }

    // Pages

    fn general(self: &Rc<Self>, app: &Rc<App>) -> gtk::Box {
        let page = page();
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        header.add(&gtk::Image::from_pixbuf(logo(56).as_ref()));
        let title = gtk::Label::new(None);
        title.set_markup(&format!(
            "<big><b>FastMoji</b></big>  {}\n<a href=\"{url}\">{url}</a>",
            fastmoji_core::VERSION,
            url = fastmoji_core::PROJECT_URL
        ));
        header.add(&title);
        page.add(&header);

        if app.has_keyboard() {
            let usage = note("");
            self.on_refresh({
                let usage = usage.clone();
                move |s| {
                    let (t, end) = (&s.trigger_sequence, s.trigger_sequence.chars().last().unwrap_or(':'));
                    usage.set_text(&format!(
                        "In any text field, type {t}smile then Enter, or {t}smile{end} to insert at once. \
                         Press {} to open the picker.",
                        s.hotkey
                    ));
                }
            });
            page.add(&heading("Try it here"));
            page.add(&usage);
            let test = gtk::Entry::new();
            test.set_placeholder_text(Some("Type ::smile:"));
            for (focused, connect) in [(true, 0), (false, 1)] {
                let set = move |_: &gtk::Entry, _: &gdk::EventFocus| {
                    if let Some(app) = app::get() {
                        app.test_field_focused.set(focused);
                    }
                    glib::Propagation::Proceed
                };
                if connect == 0 {
                    test.connect_focus_in_event(set);
                } else {
                    test.connect_focus_out_event(set);
                }
            }
            page.add(&test);
        } else {
            page.add(&heading("Limited on this session"));
            page.add(&note(
                "Wayland does not let apps watch the keyboard, so the inline trigger, the hotkey and the \
                 conversions are off. Bind the command “fastmoji --pick” to a shortcut in your desktop's \
                 keyboard settings to open the picker. The emoji is copied, and also typed for you where \
                 wtype works (Sway, Hyprland and other wlroots compositors).",
            ));
        }

        page.add(&heading("Skin tone"));
        page.add(&self.choice(&SkinTone::ALL, |s| s.skin_tone, Box::new(|s, v| s.skin_tone = v)));

        page.add(&heading("Content"));
        page.add(&note("What the pickers, search and aliases show. Custom aliases always work."));
        fn set_kinds(s: &mut Settings, change: impl FnOnce(&mut Kinds)) {
            let mut kinds = s.kinds;
            change(&mut kinds);
            if kinds.emoji || kinds.symbols || kinds.kaomoji {
                s.kinds = kinds;
            }
        }
        page.add(&self.check("Emoji", |s| s.kinds.emoji, |s, on| set_kinds(s, |k| k.emoji = on)));
        page.add(&self.check("Symbols", |s| s.kinds.symbols, |s, on| set_kinds(s, |k| k.symbols = on)));
        page.add(&self.check("Kaomoji", |s| s.kinds.kaomoji, |s, on| set_kinds(s, |k| k.kaomoji = on)));

        page.add(&heading("Startup and history"));
        let autostart = gtk::CheckButton::with_label("Launch at login");
        autostart.set_active(autostart_path().exists());
        autostart.connect_toggled(|check| {
            if let Err(e) = set_autostart(check.is_active()) {
                eprintln!("fastmoji: cannot change launch at login: {e}");
            }
        });
        page.add(&autostart);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let clear = gtk::Button::with_label("Clear Frequently Used");
        clear.connect_clicked(|_| {
            if let Some(app) = app::get() {
                let history = &mut app.engine.borrow_mut().picker.history;
                history.clear();
                history.flush();
            }
        });
        let quit = gtk::Button::with_label("Quit FastMoji");
        quit.connect_clicked(|_| app::get().iter().for_each(|app| app.quit()));
        row.add(&clear);
        row.add(&quit);
        page.add(&row);
        page
    }

    fn triggers(self: &Rc<Self>, app: &Rc<App>) -> gtk::Box {
        let page = page();
        page.add(&heading("Inline"));
        page.add(&note(
            "Type the trigger in any text field, keep typing to search, then press Enter or Tab. Paused \
             while an IBus or Fcitx input method is active.",
        ));
        page.add(&self.check(
            "Enabled",
            |s| s.inline_enabled,
            |s, on| set_trigger(s, |s| s.inline_enabled = on),
        ));
        let trigger = gtk::Entry::new();
        trigger.set_max_length(3);
        trigger.set_width_chars(6);
        let error = error_label();
        trigger.connect_changed({
            let (this, error) = (Rc::downgrade(self), error.clone());
            move |entry| {
                let text = entry.text();
                let is_valid = is_valid_trigger(&text);
                error.set_text(if is_valid {
                    ""
                } else {
                    "1 to 3 symbols, without letters, digits, _ - + or spaces."
                });
                if let Some(this) = this.upgrade().filter(|_| is_valid) {
                    this.update(|s| s.trigger_sequence = text.into());
                }
            }
        });
        self.on_refresh({
            let trigger = trigger.clone();
            move |s| trigger.set_text(&s.trigger_sequence)
        });
        page.add(&row("Trigger", &trigger));
        page.add(&error);
        let (min, max) = (f64::from(*TRIGGER_WINDOW_MS.start()), f64::from(*TRIGGER_WINDOW_MS.end()));
        let window = gtk::SpinButton::with_range(min, max, 50.0);
        window.connect_value_changed({
            let this = Rc::downgrade(self);
            move |spin| {
                if let Some(this) = this.upgrade() {
                    this.update(|s| s.trigger_window_ms = spin.value_as_int() as u32);
                }
            }
        });
        self.on_refresh({
            let window = window.clone();
            move |s| window.set_value(s.trigger_window_ms.into())
        });
        page.add(&row("Max delay between its keys (ms)", &window));
        page.add(&row("Action", &self.action(|s| s.inline_action, |s, v| s.inline_action = v)));

        page.add(&heading("Hotkey"));
        page.add(&self.check(
            "Enabled",
            |s| s.hotkey_enabled,
            |s, on| set_trigger(s, |s| s.hotkey_enabled = on),
        ));
        page.add(&row("Shortcut", &self.hotkey_button()));
        page.add(&row("Action", &self.action(|s| s.hotkey_action, |s, v| s.hotkey_action = v)));

        page.add(&heading("Tray icon"));
        page.add(&note("Without the icon, run fastmoji again to get back to this window."));
        page.add(&self.check("Enabled", |s| s.tray_enabled, |s, on| set_trigger(s, |s| s.tray_enabled = on)));
        page.add(&row("Action", &self.action(|s| s.tray_action, |s, v| s.tray_action = v)));

        page.add(&heading("Conversions"));
        page.add(&note(
            "Converted as you type them as a word; Backspace right after undoes it. Arrows and symbols \
             also change code such as => and >=.",
        ));
        page.add(&self.check(
            "Emoticons, like :) to 🙂",
            |s| s.emoticons_enabled,
            |s, on| s.emoticons_enabled = on,
        ));
        page.add(&self.check(
            "Text arrows and symbols, like -> to → and >= to ≥",
            |s| s.text_arrows_enabled,
            |s, on| s.text_arrows_enabled = on,
        ));
        if !app.has_keyboard() {
            page.set_sensitive(false);
        }
        page
    }

    fn action(
        self: &Rc<Self>,
        read: fn(&Settings) -> PickAction,
        write: fn(&mut Settings, PickAction),
    ) -> gtk::ComboBoxText {
        self.choice(&PickAction::ALL, read, Box::new(write))
    }

    /// Shows the shortcut; a click records the next one.
    fn hotkey_button(self: &Rc<Self>) -> gtk::Button {
        let button = gtk::Button::new();
        let show_current = |button: &gtk::Button| {
            if let Some(app) = app::get() {
                button.set_label(&app.engine.borrow().settings().hotkey.to_string());
            }
        };
        self.on_refresh({
            let button = button.clone();
            move |s| button.set_label(&s.hotkey.to_string())
        });
        let set_recording = |on: bool| {
            if let Some(app) = app::get() {
                app.is_recording.set(on);
                app.settings_applied();
            }
        };
        button.connect_clicked(move |button| {
            button.set_label("Press a shortcut… (Esc to cancel)");
            set_recording(true);
        });
        button.connect_focus_out_event(move |button, _| {
            if app::get().is_some_and(|a| a.is_recording.get()) {
                set_recording(false);
                show_current(button);
            }
            glib::Propagation::Proceed
        });
        let this = Rc::downgrade(self);
        button.connect_key_press_event(move |button, event| {
            let Some(app) = app::get().filter(|a| a.is_recording.get()) else {
                return glib::Propagation::Proceed;
            };
            let has = |mask| event.state().contains(mask);
            let hotkey = Hotkey {
                ctrl: has(gdk::ModifierType::CONTROL_MASK),
                alt: has(gdk::ModifierType::MOD1_MASK),
                shift: has(gdk::ModifierType::SHIFT_MASK),
                meta: has(gdk::ModifierType::MOD4_MASK) || has(gdk::ModifierType::SUPER_MASK),
                key: match unshifted_key(event) {
                    Some(key) => key,
                    None if event.keyval() == gdk::keys::constants::Escape => {
                        set_recording(false);
                        show_current(button);
                        return glib::Propagation::Stop;
                    }
                    None => return glib::Propagation::Stop,
                },
            };
            // Checks the modifiers, too.
            let Some(hotkey) = Hotkey::parse(&hotkey.to_string()) else { return glib::Propagation::Stop };
            app.is_recording.set(false);
            if let Some(this) = this.upgrade() {
                this.update(|s| s.hotkey = hotkey.clone());
            }
            let label = if app.settings_applied() { "" } else { " (already used by another app)" };
            button.set_label(&format!("{hotkey}{label}"));
            glib::Propagation::Stop
        });
        button
    }

    fn insertion(self: &Rc<Self>) -> gtk::Box {
        const METHODS: [(InsertionMethod, &str); 2] =
            [(InsertionMethod::Type, "Type"), (InsertionMethod::Paste, "Paste")];
        let page = page();
        page.add(&heading("Method"));
        page.add(&self.choice(&METHODS, |s| s.insertion_method, Box::new(|s, v| s.insertion_method = v)));
        page.add(&note(
            "Type: types the emoji as if it came from the keyboard. The clipboard is never touched.\n\n\
             Paste: puts the emoji on the clipboard, presses Ctrl+V (Ctrl+Shift+V in terminals), then \
             restores the clipboard. Use it if an app shows the wrong character with Type.",
        ));
        page
    }

    fn aliases(self: &Rc<Self>) -> gtk::Box {
        let page = page();
        page.add(&heading("Custom aliases"));
        page.add(&note(
            "Type ::alias: or search for the alias to insert your own text, such as ¯\\_(ツ)_/¯ for shrug. \
             Custom aliases win over built-in ones; adding an existing one replaces its text.",
        ));
        let alias = gtk::Entry::new();
        alias.set_placeholder_text(Some("shrug"));
        let text = gtk::Entry::new();
        text.set_placeholder_text(Some("¯\\_(ツ)_/¯"));
        text.set_hexpand(true);
        let add = gtk::Button::with_label("Save");
        let error = error_label();
        let form = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        form.add(&alias);
        form.pack_start(&text, true, true, 0);
        form.add(&add);
        page.add(&form);
        page.add(&error);
        let list = list();
        page.add(&list);

        let save = {
            let (this, alias, text, error) = (Rc::downgrade(self), alias.clone(), text.clone(), error);
            let list = list.clone();
            move || {
                let Some(this) = this.upgrade() else { return };
                let entry =
                    CustomAlias { alias: alias.text().trim().to_lowercase(), text: text.text().into() };
                if !is_valid_custom_alias(&entry.alias, &entry.text) {
                    error.set_text(&format!(
                        "Alias: 1 to {MAX_QUERY_LEN} letters (a-z), digits, _ - or +. \
                         Text: one line of at most {MAX_ALIAS_TEXT_LEN} characters."
                    ));
                    return;
                }
                error.set_text("");
                alias.set_text("");
                text.set_text("");
                this.update(|s| match s.custom_aliases.iter_mut().find(|a| a.alias == entry.alias) {
                    Some(existing) => existing.text = entry.text,
                    None => s.custom_aliases.push(entry),
                });
                fill_aliases(&this, &list, &alias, &text);
            }
        };
        text.connect_activate({
            let save = save.clone();
            move |_| save()
        });
        add.connect_clicked(move |_| save());
        let this = Rc::downgrade(self);
        self.on_refresh(move |_| {
            if let Some(this) = this.upgrade() {
                fill_aliases(&this, &list, &alias, &text);
            }
        });
        page
    }

    fn ignored(self: &Rc<Self>) -> gtk::Box {
        let page = page();
        page.add(&heading("Ignored apps"));
        page.add(&note(
            "No inline trigger, hotkey or conversion in these apps. The 🚫 button of the picker adds the \
             current one. Apps are listed by window class (run xprop WM_CLASS and use the second value).",
        ));
        let class = gtk::Entry::new();
        class.set_placeholder_text(Some("Window class, e.g. jetbrains-idea"));
        class.set_hexpand(true);
        let add = gtk::Button::with_label("Add");
        let form = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        form.pack_start(&class, true, true, 0);
        form.add(&add);
        page.add(&form);
        let list = list();
        page.add(&list);
        let save = {
            let (this, class, list) = (Rc::downgrade(self), class.clone(), list.clone());
            move || {
                let Some(this) = this.upgrade() else { return };
                let name = class.text().trim().to_owned();
                class.set_text("");
                this.update(|s| s.ignored_apps.push(name));
                fill_ignored(&this, &list);
            }
        };
        class.connect_activate({
            let save = save.clone();
            move |_| save()
        });
        add.connect_clicked(move |_| save());
        let this = Rc::downgrade(self);
        self.on_refresh(move |_| {
            if let Some(this) = this.upgrade() {
                fill_ignored(&this, &list);
            }
        });
        page
    }
}

/// Applies `change` unless it turns the last way to open the picker off.
fn set_trigger(settings: &mut Settings, change: impl FnOnce(&mut Settings)) {
    let mut changed = settings.clone();
    change(&mut changed);
    if changed.inline_enabled || changed.hotkey_enabled || changed.tray_enabled {
        *settings = changed;
    }
}

/// The key of a shortcut, as it is without Shift.
fn unshifted_key(event: &gdk::EventKey) -> Option<String> {
    let keymap = gdk::Keymap::for_display(&gdk::Display::default()?)?;
    let none = gdk::ModifierType::empty();
    let (keyval, ..) =
        keymap.translate_keyboard_state(event.hardware_keycode().into(), none, event.group().into())?;
    let key = gdk::keys::Key::from(keyval);
    match key.to_unicode() {
        Some(' ') => Some("Space".into()),
        Some(c) if !c.is_control() => Some(c.to_string()),
        _ => key.name().map(String::from).filter(|n| Hotkey::NAMED_KEYS.contains(&n.as_str())),
    }
}

fn fill_aliases(this: &Rc<SettingsWindow>, list: &gtk::ListBox, alias: &gtk::Entry, text: &gtk::Entry) {
    let Some(app) = app::get() else { return };
    list.foreach(|child| list.remove(child));
    let aliases = app.engine.borrow().settings().custom_aliases.clone();
    for entry in aliases {
        let edit = gtk::Button::with_label("Edit");
        edit.connect_clicked({
            let (alias, text, entry) = (alias.clone(), text.clone(), entry.clone());
            move |_| {
                alias.set_text(&entry.alias);
                text.set_text(&entry.text);
                text.grab_focus();
            }
        });
        let label = format!("{}  →  {}", entry.alias, entry.text);
        let remove = {
            let (this, list) = (Rc::downgrade(this), list.clone());
            let (alias, text) = (alias.clone(), text.clone());
            move || {
                if let Some(this) = this.upgrade() {
                    this.update(|s| s.custom_aliases.retain(|a| a.alias != entry.alias));
                    fill_aliases(&this, &list, &alias, &text);
                }
            }
        };
        list.add(&list_row(&label, Some(&edit), remove));
    }
    list.show_all();
}

fn fill_ignored(this: &Rc<SettingsWindow>, list: &gtk::ListBox) {
    let Some(app) = app::get() else { return };
    list.foreach(|child| list.remove(child));
    let apps = app.engine.borrow().settings().ignored_apps.clone();
    for name in apps {
        let label = name.clone();
        let (this, target) = (Rc::downgrade(this), list.clone());
        let remove = move || {
            if let Some(this) = this.upgrade() {
                this.update(|s| s.ignored_apps.retain(|a| *a != name));
                fill_ignored(&this, &target);
            }
        };
        list.add(&list_row(&label, None, remove));
    }
    list.show_all();
}

fn list_row(label: &str, extra: Option<&gtk::Button>, remove: impl Fn() + 'static) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let text = gtk::Label::new(Some(label));
    text.set_xalign(0.0);
    text.set_ellipsize(gtk::pango::EllipsizeMode::End);
    row.pack_start(&text, true, true, 6);
    if let Some(extra) = extra {
        row.add(extra);
    }
    let button = gtk::Button::with_label("Remove");
    // Deferred: it rebuilds the list this very button is in.
    let remove = Rc::new(remove);
    button.connect_clicked(move |_| {
        let remove = remove.clone();
        glib::idle_add_local_once(move || remove());
    });
    row.add(&button);
    row
}

fn page() -> gtk::Box {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 8);
    page.set_border_width(20);
    page
}

fn heading(text: &str) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_markup(&format!("<b>{text}</b>"));
    label.set_xalign(0.0);
    label.set_margin_top(10);
    label
}

fn note(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_line_wrap(true);
    label.set_max_width_chars(70);
    label.style_context().add_class("dim-label");
    label
}

fn error_label() -> gtk::Label {
    let label = note("");
    label.style_context().add_class("error");
    label
}

fn list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list
}

fn row(label: &str, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add(&gtk::Label::new(Some(label)));
    row.add(control);
    row
}

// Launch at login

fn autostart_path() -> PathBuf {
    glib::user_config_dir().join("autostart/dev.coprimal.FastMoji.desktop")
}

fn set_autostart(on: bool) -> std::io::Result<()> {
    let path = autostart_path();
    if !on {
        return std::fs::remove_file(path);
    }
    write_atomically(&path, autostart_entry(&std::env::current_exe()?.to_string_lossy()).as_bytes())
}

/// `Exec` values are quoted, then backslashes are escaped once more as in any desktop entry string.
fn autostart_entry(program: &str) -> String {
    let mut quoted = String::new();
    for c in program.chars() {
        match c {
            '\\' => quoted.push_str("\\\\\\\\"),
            '"' | '`' | '$' => quoted.extend(["\\\\", &c.to_string()]),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    format!(
        "[Desktop Entry]\nType=Application\nName=FastMoji\nExec=\"{quoted}\" --background\n\
         Icon=dev.coprimal.FastMoji\nX-GNOME-Autostart-enabled=true\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_quoting() {
        assert!(autostart_entry("/opt/my apps/fastmoji")
            .contains("Exec=\"/opt/my apps/fastmoji\" --background\n"));
        assert!(autostart_entry("/a$b%c").contains(r#"Exec="/a\\$b%%c" --background"#));
    }

    #[test]
    fn the_last_trigger_stays_on() {
        let mut s = Settings { inline_enabled: false, tray_enabled: false, ..Settings::default() };
        set_trigger(&mut s, |s| s.hotkey_enabled = false);
        assert!(s.hotkey_enabled);
        set_trigger(&mut s, |s| s.tray_enabled = true);
        set_trigger(&mut s, |s| s.hotkey_enabled = false);
        assert!(!s.hotkey_enabled);
    }
}
