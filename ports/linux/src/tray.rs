//! Tray icon: StatusNotifierItem (KDE, most panels, GNOME with the AppIndicator extension), or the
//! older XEmbed system tray when no such host answers.

use crate::app;
use fastmoji_core::view::Mode;
use glib::translate::{FromGlibPtrFull, ToGlibPtr};
use gtk::prelude::*;
use gtk::{gdk_pixbuf, glib};
use ksni::blocking::TrayMethods;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const LOGO: &[u8] = include_bytes!("../../../assets/new_logo_256.png");

pub fn logo(size: i32) -> Option<gdk_pixbuf::Pixbuf> {
    let stream = gtk::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(LOGO));
    gdk_pixbuf::Pixbuf::from_stream_at_scale(&stream, size, size, true, gtk::gio::Cancellable::NONE).ok()
}

/// Runs `action` on the main thread: ksni calls back from its own.
fn on_main(action: impl FnOnce(&Rc<app::App>) + Send + 'static) {
    glib::MainContext::default().invoke(move || {
        if let Some(app) = app::get() {
            action(&app);
        }
    });
}

struct Item {
    icon: Vec<ksni::Icon>,
    paused: bool,
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "fastmoji".into()
    }

    fn title(&self) -> String {
        "FastMoji".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icon.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let description = if self.paused { "Paused" } else { "" };
        ksni::ToolTip { title: "FastMoji".into(), description: description.into(), ..Default::default() }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        on_main(|app| app.toggle_picker(Mode::Tray, 0));
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let item = |label: &str, action: fn(&Rc<app::App>)| {
            ksni::menu::StandardItem {
                label: label.into(),
                activate: Box::new(move |_: &mut Self| on_main(action)),
                ..Default::default()
            }
            .into()
        };
        vec![
            item("Search emoji…", |app| app.toggle_picker(Mode::Tray, 0)),
            ksni::MenuItem::Separator,
            item(pause_label(self.paused), |app| app.toggle_pause()),
            item("Settings…", |app| app.show_settings()),
            ksni::MenuItem::Separator,
            item("Quit FastMoji", |app| app.quit()),
        ]
    }
}

fn pause_label(paused: bool) -> &'static str {
    if paused {
        "Resume"
    } else {
        "Pause for 1 hour"
    }
}

enum Icon {
    Item(ksni::blocking::Handle<Item>),
    Embedded(StatusIcon),
}

/// The icon exists as long as this does.
pub struct Tray {
    icon: Rc<RefCell<Option<Icon>>>,
    retry: RefCell<Option<glib::SourceId>>,
}

impl Tray {
    pub fn new(paused: bool) -> Self {
        let icon = Rc::new(RefCell::new(None));
        let mut retry = None;
        match spawn_item(paused) {
            Some(handle) => *icon.borrow_mut() = Some(Icon::Item(handle)),
            None => {
                *icon.borrow_mut() = embedded_icon().map(Icon::Embedded);
                // At login the panel may start after us.
                let slot = icon.clone();
                let source = glib::timeout_add_local(Duration::from_secs(10), move || {
                    let Some(handle) = spawn_item(app::get().is_some_and(|a| a.is_paused())) else {
                        return glib::ControlFlow::Continue;
                    };
                    *slot.borrow_mut() = Some(Icon::Item(handle));
                    if let Some(app) = app::get() {
                        app.tray_connected();
                    }
                    glib::ControlFlow::Break
                });
                retry = Some(source);
            }
        }
        Self { icon, retry: RefCell::new(retry) }
    }

    pub fn set_paused(&self, paused: bool) {
        match &*self.icon.borrow() {
            Some(Icon::Item(handle)) => {
                handle.update(move |item| item.paused = paused);
            }
            Some(Icon::Embedded(icon)) => {
                icon.set_tooltip(if paused { "FastMoji (paused)" } else { "FastMoji" });
            }
            None => {}
        }
    }

    /// The retry timer has just ended by itself.
    pub fn forget_retry(&self) {
        self.retry.take();
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if let Some(source) = self.retry.take() {
            source.remove();
        }
        if let Some(Icon::Item(handle)) = self.icon.borrow_mut().take() {
            handle.shutdown();
        }
    }
}

fn spawn_item(paused: bool) -> Option<ksni::blocking::Handle<Item>> {
    let icon = [22, 32, 48].into_iter().filter_map(argb_icon).collect();
    Item { icon, paused }.spawn().ok()
}

/// The logo as the ARGB32 (network byte order) pixels the protocol wants.
fn argb_icon(size: i32) -> Option<ksni::Icon> {
    let pixbuf = logo(size)?.add_alpha(false, 0, 0, 0).ok()?;
    let (width, height, stride) = (pixbuf.width(), pixbuf.height(), pixbuf.rowstride() as usize);
    let bytes = pixbuf.read_pixel_bytes();
    let row_len = width as usize * 4;
    let data = bytes
        .chunks(stride)
        .take(height as usize)
        .flat_map(|row| row[..row_len].chunks_exact(4))
        .flat_map(|p| [p[3], p[0], p[1], p[2]])
        .collect();
    Some(ksni::Icon { width, height, data })
}

/// `GtkStatusIcon`: deprecated in GTK 3 and left out of its Rust bindings, but the only thing plain
/// X11 trays understand.
struct StatusIcon(glib::Object);

impl StatusIcon {
    fn new(pixbuf: &gdk_pixbuf::Pixbuf) -> Self {
        // SAFETY: the constructor returns a new GObject that we own.
        Self(unsafe {
            let icon = gtk::ffi::gtk_status_icon_new_from_pixbuf(pixbuf.to_glib_none().0);
            glib::Object::from_glib_full(icon.cast::<glib::gobject_ffi::GObject>())
        })
    }

    fn set_tooltip(&self, text: &str) {
        self.0.set_property("tooltip-text", text);
    }
}

impl Drop for StatusIcon {
    fn drop(&mut self) {
        // Leaves the tray even if something still holds a reference.
        self.0.set_property("visible", false);
    }
}

fn embedded_icon() -> Option<StatusIcon> {
    if !gtk::gdk::Display::default()?.is::<gdkx11::X11Display>() {
        return None;
    }
    let icon = StatusIcon::new(&logo(48)?);
    icon.0.set_property("title", "FastMoji");
    icon.set_tooltip("FastMoji");
    icon.0.connect_local("activate", false, |_| {
        let time = gtk::current_event_time();
        on_main(move |app| app.toggle_picker(Mode::Tray, time));
        None
    });
    icon.0.connect_local("popup-menu", false, |_| {
        let app = app::get()?;
        let menu = gtk::Menu::new();
        type Entry = (&'static str, fn(&Rc<app::App>));
        let entries: [Entry; 3] = [
            (pause_label(app.is_paused()), |app| app.toggle_pause()),
            ("Settings…", |app| app.show_settings()),
            ("Quit FastMoji", |app| app.quit()),
        ];
        for (label, action) in entries {
            let item = gtk::MenuItem::with_label(label);
            item.connect_activate(move |_| on_main(action));
            menu.append(&item);
        }
        menu.show_all();
        menu.popup_at_pointer(None);
        None
    });
    Some(icon)
}
