//! A picker window: draws the shared [`View`] and, when it takes the focus, holds the search field.

use crate::app;
use fastmoji_core::engine::Engine;
use fastmoji_core::picker::Direction;
use fastmoji_core::view::{Align, Draw, Rect, Rgba, View, HEIGHT, SEARCH_FIELD, WIDTH};
use gtk::prelude::*;
use gtk::{cairo, gdk, glib, pango};
use std::cell::{Cell, RefCell};
use std::f64::consts::{FRAC_PI_2, PI};
use std::rc::Rc;

const CORNER_RADIUS: f64 = 12.0;

/// What the user did in a panel.
pub enum Action {
    Query(String),
    Move(Direction),
    NextTab { backwards: bool },
    Confirm,
    Cancel,
    FocusLost,
    Click(f32, f32),
    Hover(Option<(f32, f32)>),
    Scroll(f32),
}

pub struct Panel {
    pub window: gtk::Window,
    area: gtk::DrawingArea,
    entry: Option<gtk::Entry>,
    pub view: RefCell<View>,
}

impl Panel {
    /// `focusable`: the hotkey and tray picker. The inline one is an override-redirect popup, so the
    /// app being typed in keeps the focus.
    pub fn new(application: &gtk::Application, focusable: bool) -> Rc<Self> {
        let kind = if focusable { gtk::WindowType::Toplevel } else { gtk::WindowType::Popup };
        let window = gtk::Window::new(kind);
        window.set_title("FastMoji");
        window.set_application(Some(application));
        window.set_default_size(WIDTH as i32, HEIGHT as i32);
        window.set_resizable(false);
        window.set_decorated(false);
        window.set_keep_above(true);
        window.set_skip_taskbar_hint(true);
        window.set_skip_pager_hint(true);
        window.set_accept_focus(focusable);
        window.set_app_paintable(true);
        window.set_type_hint(if focusable {
            gdk::WindowTypeHint::Utility
        } else {
            gdk::WindowTypeHint::Tooltip
        });
        // Transparent corners.
        if let Some(visual) = WidgetExt::screen(&window).and_then(|s| s.rgba_visual()) {
            window.set_visual(Some(&visual));
        }

        let area = gtk::DrawingArea::new();
        area.set_size_request(WIDTH as i32, HEIGHT as i32);
        area.add_events(
            gdk::EventMask::BUTTON_PRESS_MASK
                | gdk::EventMask::POINTER_MOTION_MASK
                | gdk::EventMask::LEAVE_NOTIFY_MASK
                | gdk::EventMask::SCROLL_MASK
                | gdk::EventMask::SMOOTH_SCROLL_MASK,
        );
        let overlay = gtk::Overlay::new();
        overlay.add(&area);
        let entry = focusable.then(|| {
            let entry = gtk::Entry::new();
            entry.set_placeholder_text(Some("Search emoji"));
            entry.set_has_frame(false);
            entry.set_halign(gtk::Align::Start);
            entry.set_valign(gtk::Align::Start);
            entry.set_margin_start(SEARCH_FIELD.x as i32);
            entry.set_margin_top(SEARCH_FIELD.y as i32);
            entry.set_size_request(SEARCH_FIELD.w as i32, SEARCH_FIELD.h as i32);
            entry.set_width_chars(1);
            overlay.add_overlay(&entry);
            entry
        });
        window.add(&overlay);
        // Mapped by `present`, not by a `show_all` on the window.
        overlay.show_all();

        let panel = Rc::new(Self { window, area, entry, view: RefCell::default() });
        panel.connect();
        panel
    }

    fn connect(self: &Rc<Self>) {
        let send = {
            let weak = Rc::downgrade(self);
            move |action: Action| {
                if let (Some(panel), Some(app)) = (weak.upgrade(), app::get()) {
                    app.panel_action(&panel, action);
                }
            }
        };
        self.area.connect_draw({
            let weak = Rc::downgrade(self);
            move |area, cr| {
                if let (Some(panel), Some(app)) = (weak.upgrade(), app::get()) {
                    paint(area, cr, &app.engine.borrow(), &panel.view.borrow(), app.is_dark());
                }
                glib::Propagation::Stop
            }
        });
        let position = |(x, y): (f64, f64)| (x as f32, y as f32);
        self.area.connect_button_press_event({
            let send = send.clone();
            move |_, event| {
                if event.button() == 1 && event.event_type() == gdk::EventType::ButtonPress {
                    let (x, y) = position(event.position());
                    send(Action::Click(x, y));
                }
                glib::Propagation::Stop
            }
        });
        self.area.connect_motion_notify_event({
            let send = send.clone();
            move |_, event| {
                send(Action::Hover(Some(position(event.position()))));
                glib::Propagation::Stop
            }
        });
        self.area.connect_leave_notify_event({
            let send = send.clone();
            move |_, _| {
                send(Action::Hover(None));
                glib::Propagation::Stop
            }
        });
        self.area.connect_scroll_event({
            let send = send.clone();
            move |_, event| {
                let lines = match event.direction() {
                    gdk::ScrollDirection::Up => -1.0,
                    gdk::ScrollDirection::Down => 1.0,
                    gdk::ScrollDirection::Smooth => event.delta().1,
                    _ => 0.0,
                };
                send(Action::Scroll(lines as f32 * 48.0));
                glib::Propagation::Stop
            }
        });
        let Some(entry) = &self.entry else { return };
        entry.connect_changed({
            let send = send.clone();
            move |entry| send(Action::Query(entry.text().into()))
        });
        // While an input method composes, Enter, Escape and the arrows are its keys.
        let composing = Rc::new(Cell::new(false));
        entry.connect_preedit_changed({
            let composing = composing.clone();
            move |_, preedit| composing.set(!preedit.is_empty())
        });
        self.window.connect_key_press_event({
            let send = send.clone();
            move |_, event| {
                use gdk::keys::constants as key;
                let shortcut = gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::MOD1_MASK
                    | gdk::ModifierType::SUPER_MASK;
                let shift = event.state().contains(gdk::ModifierType::SHIFT_MASK);
                if composing.get() || event.state().intersects(shortcut) {
                    return glib::Propagation::Proceed;
                }
                send(match event.keyval() {
                    key::Tab | key::ISO_Left_Tab => Action::NextTab { backwards: shift },
                    _ if shift => return glib::Propagation::Proceed,
                    key::Left => Action::Move(Direction::Left),
                    key::Right => Action::Move(Direction::Right),
                    key::Up => Action::Move(Direction::Up),
                    key::Down => Action::Move(Direction::Down),
                    key::Return | key::KP_Enter => Action::Confirm,
                    key::Escape => Action::Cancel,
                    _ => return glib::Propagation::Proceed,
                });
                glib::Propagation::Stop
            }
        });
        self.window.connect_map_event(|_, _| {
            app::get().iter().for_each(|app| app.search_mapped());
            glib::Propagation::Proceed
        });
        self.window.connect_focus_out_event({
            let send = send.clone();
            move |_, _| {
                send(Action::FocusLost);
                glib::Propagation::Proceed
            }
        });
        self.window.connect_delete_event(move |_, _| {
            send(Action::Cancel);
            glib::Propagation::Stop
        });
    }

    pub fn is_visible(&self) -> bool {
        self.window.is_visible()
    }

    pub fn show(&self, (x, y): (i32, i32), time: u32) {
        self.window.move_(x, y);
        match &self.entry {
            Some(entry) => {
                entry.set_text("");
                entry.grab_focus();
                self.window.present_with_time(time);
            }
            None => self.window.show(),
        }
        // Some window managers place a window again when it is mapped.
        self.window.move_(x, y);
        self.redraw();
    }

    pub fn hide(&self) {
        self.window.hide();
    }

    pub fn redraw(&self) {
        self.area.queue_draw();
    }
}

fn paint(area: &gtk::DrawingArea, cr: &cairo::Context, engine: &Engine, view: &View, dark: bool) {
    let is_composited = WidgetExt::screen(area).is_some_and(|s| s.is_composited());
    let radius = if is_composited { CORNER_RADIUS } else { 0.0 };
    let bounds = Rect::new(0.0, 0.0, WIDTH, HEIGHT);
    cr.set_operator(cairo::Operator::Source);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.0);
    let _ = cr.paint();
    cr.set_operator(cairo::Operator::Over);
    rounded(cr, bounds, radius);
    cr.clip();
    for command in view.draw(engine) {
        match command {
            Draw::Fill { rect, radius, color } => {
                rounded(cr, rect, radius.into());
                set_color(cr, color.rgba(dark));
                let _ = cr.fill();
            }
            Draw::Text { rect, text, size, color, align } => {
                set_color(cr, color.rgba(dark));
                draw_text(area, cr, rect, &text, size, align);
            }
            Draw::Clip(rect) => {
                let _ = cr.save();
                rounded(cr, rect, 0.0);
                cr.clip();
            }
            Draw::EndClip => {
                let _ = cr.restore();
            }
        }
    }
    let inset = Rect::new(0.5, 0.5, WIDTH - 1.0, HEIGHT - 1.0);
    rounded(cr, inset, (radius - 0.5).max(0.0));
    set_color(cr, fastmoji_core::view::Color::Separator.rgba(dark));
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

fn set_color(cr: &cairo::Context, (r, g, b, a): Rgba) {
    cr.set_source_rgba(r.into(), g.into(), b.into(), a.into());
}

fn rounded(cr: &cairo::Context, rect: Rect, radius: f64) {
    let (x, y, w, h) = (f64::from(rect.x), f64::from(rect.y), f64::from(rect.w), f64::from(rect.h));
    cr.new_path();
    if radius <= 0.0 {
        cr.rectangle(x, y, w, h);
        return;
    }
    let r = radius.min(w / 2.0).min(h / 2.0);
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, PI + FRAC_PI_2);
    cr.close_path();
}

fn draw_text(area: &gtk::DrawingArea, cr: &cairo::Context, rect: Rect, text: &str, size: f32, align: Align) {
    let layout = area.create_pango_layout(Some(text));
    let mut font = pango::FontDescription::new();
    font.set_absolute_size(f64::from(size) * f64::from(pango::SCALE));
    layout.set_font_description(Some(&font));
    layout.set_single_paragraph_mode(true);
    let (rect_w, rect_h) = (f64::from(rect.w), f64::from(rect.h));
    let ellipsize = match align {
        Align::Center => pango::EllipsizeMode::None,
        Align::Left => pango::EllipsizeMode::End,
        Align::LeftKeepEnd => pango::EllipsizeMode::Start,
    };
    if align != Align::Center {
        layout.set_width((rect.w * pango::SCALE as f32) as i32);
        layout.set_ellipsize(ellipsize);
    }
    let (width, height) = layout.pixel_size();
    let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let scale = if align == Align::Center { (rect_w / width).min(1.0) } else { 1.0 };
    let x = if align == Align::Center { (rect_w - width * scale) / 2.0 } else { 0.0 };
    let _ = cr.save();
    cr.translate(f64::from(rect.x) + x, f64::from(rect.y) + (rect_h - height * scale) / 2.0);
    cr.scale(scale, scale);
    pangocairo::functions::show_layout(cr, &layout);
    let _ = cr.restore();
}

/// Newest Emoji version the installed fonts can draw.
pub fn max_emoji_version() -> f64 {
    use pango::prelude::*;
    let context = pangocairo::FontMap::default().create_context();
    fastmoji_core::catalog::max_version(|c| {
        let layout = pango::Layout::new(&context);
        layout.set_text(&c.to_string());
        layout.unknown_glyphs_count() == 0
    })
}
