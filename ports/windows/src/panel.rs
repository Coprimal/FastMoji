//! A picker window: draws the shared [`View`] with Direct2D and, when it takes the focus, holds the
//! search field.

use crate::app;
use crate::win::{self, instance, wide};
use fastmoji_core::view::{Align, Color, Draw, Rect, Rgba, View, HEIGHT, SEARCH_FIELD, WIDTH};
use std::cell::{Cell, RefCell};
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{EM_SETCUEBANNER, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::{Matrix3x2, Vector2};

const CLASS: PCWSTR = w!("FastMojiPanel");
const FONT: PCWSTR = w!("Segoe UI");

/// What the user did in a panel. The keys of the search field are handled in the message loop.
pub enum Action {
    Query(String),
    FocusLost,
    Click(f32, f32),
    Hover(Option<(f32, f32)>),
    Scroll(f32),
}

pub struct Panel {
    pub window: HWND,
    /// The search field; `None` for the inline panel, which never takes the focus.
    pub edit: Option<HWND>,
    pub view: RefCell<View>,
    scale: Cell<f32>,
    is_tracking: Cell<bool>,
    edit_font: Cell<HFONT>,
    background: Cell<HBRUSH>,
    is_dark: Cell<bool>,
}

pub fn register_class() {
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(window_proc),
        hInstance: instance(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
}

impl Panel {
    pub fn new(focusable: bool) -> Result<Self> {
        let mut ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        if !focusable {
            ex_style |= WS_EX_NOACTIVATE;
        }
        let style = WS_POPUP | WS_CLIPCHILDREN;
        let title = w!("FastMoji");
        unsafe {
            let window = CreateWindowExW(
                ex_style,
                CLASS,
                title,
                style,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(instance()),
                None,
            )?;
            // Windows 11; older versions keep square corners.
            let corners = DWMWCP_ROUND;
            let size = size_of_val(&corners) as u32;
            let _ = DwmSetWindowAttribute(
                window,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const corners).cast(),
                size,
            );
            let edit = if focusable {
                let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
                let none = WINDOW_EX_STYLE(0);
                let parent = Some(window);
                let edit = CreateWindowExW(
                    none,
                    w!("EDIT"),
                    None,
                    style,
                    0,
                    0,
                    1,
                    1,
                    parent,
                    None,
                    Some(instance()),
                    None,
                )?;
                let hint = w!("Search emoji");
                SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(hint.as_ptr() as isize)));
                Some(edit)
            } else {
                None
            };
            Ok(Self {
                window,
                edit,
                view: RefCell::default(),
                scale: Cell::new(1.0),
                is_tracking: Cell::default(),
                edit_font: Cell::default(),
                background: Cell::default(),
                is_dark: Cell::default(),
            })
        }
    }

    pub fn is_visible(&self) -> bool {
        unsafe { IsWindowVisible(self.window) }.as_bool()
    }

    /// Opens next to `anchor` (screen pixels).
    pub fn show(&self, anchor: RECT) {
        let (area, scale) = win::monitor_at(POINT { x: anchor.left, y: anchor.top });
        let rect = |r: RECT| {
            Rect::new(r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32)
        };
        let size = (WIDTH * scale, HEIGHT * scale);
        let (x, y) = fastmoji_core::view::place(rect(anchor), size, rect(area), 4.0 * scale);
        let (width, height) = (size.0.round() as i32, size.1.round() as i32);
        self.scale.set(scale);
        self.is_dark.set(win::is_dark());
        unsafe {
            if let Some(edit) = self.edit {
                self.style_edit(edit, scale);
            }
            let flags = if self.edit.is_some() { SWP_SHOWWINDOW } else { SWP_SHOWWINDOW | SWP_NOACTIVATE };
            let _ = SetWindowPos(self.window, Some(HWND_TOPMOST), x as i32, y as i32, width, height, flags);
            if let Some(edit) = self.edit {
                win::set_window_text(edit, "");
                crate::keyboard::earn_foreground();
                let _ = SetForegroundWindow(self.window);
                let _ = SetFocus(Some(edit));
            }
        }
        self.redraw();
    }

    unsafe fn style_edit(&self, edit: HWND, scale: f32) {
        let px = |v: f32| (v * scale).round() as i32;
        let font = CreateFontW(
            -px(15.0),
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            FONT,
        );
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        let _ = DeleteObject(self.edit_font.replace(font).into());
        let brush = CreateSolidBrush(colorref(Color::Background.rgba(self.is_dark.get())));
        let _ = DeleteObject(self.background.replace(brush).into());
        // An edit control draws at its top: center its one line.
        let height = 22.0;
        let y = SEARCH_FIELD.y + (SEARCH_FIELD.h - height) / 2.0;
        let _ = MoveWindow(edit, px(SEARCH_FIELD.x), px(y), px(SEARCH_FIELD.w), px(height), true);
    }

    pub fn hide(&self) {
        let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
    }

    pub fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
    }

    pub fn contains(&self, point: POINT) -> bool {
        let mut rect = RECT::default();
        self.is_visible()
            && unsafe { GetWindowRect(self.window, &mut rect) }.is_ok()
            && (rect.left..rect.right).contains(&point.x)
            && (rect.top..rect.bottom).contains(&point.y)
    }

    fn position(&self, lparam: LPARAM) -> (f32, f32) {
        let (x, y) = (lparam.0 as i16, (lparam.0 >> 16) as i16);
        (f32::from(x) / self.scale.get(), f32::from(y) / self.scale.get())
    }
}

fn colorref((r, g, b, _): Rgba) -> COLORREF {
    let byte = |v: f32| (v * 255.0).round() as u32;
    COLORREF(byte(r) | (byte(g) << 8) | (byte(b) << 16))
}

extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let handled = app::get().and_then(|app| {
        let panel = app.panel_of(window)?;
        let send = |action| app.panel_action(&panel, action);
        match message {
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                unsafe {
                    let dc = BeginPaint(window, &mut paint);
                    let commands = panel.view.borrow().draw(&app.engine.borrow());
                    let mut bounds = RECT::default();
                    let _ = GetClientRect(window, &mut bounds);
                    app.painter.borrow_mut().paint(
                        dc,
                        bounds,
                        &commands,
                        panel.scale.get(),
                        panel.is_dark.get(),
                    );
                    let _ = EndPaint(window, &paint);
                }
            }
            WM_ERASEBKGND => return Some(LRESULT(1)),
            WM_MOUSEACTIVATE if panel.edit.is_none() => return Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_LBUTTONDOWN => {
                let (x, y) = panel.position(lparam);
                send(Action::Click(x, y));
            }
            WM_MOUSEMOVE => {
                if !panel.is_tracking.replace(true) {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    };
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                send(Action::Hover(Some(panel.position(lparam))));
            }
            WM_MOUSELEAVE => {
                panel.is_tracking.set(false);
                send(Action::Hover(None));
            }
            WM_MOUSEWHEEL => {
                let notches = f32::from((wparam.0 >> 16) as i16) / WHEEL_DELTA as f32;
                send(Action::Scroll(-notches * 96.0));
            }
            WM_ACTIVATE if panel.edit.is_some() && wparam.0 as u16 == 0 => send(Action::FocusLost),
            WM_COMMAND if (wparam.0 >> 16) as u32 == EN_CHANGE => {
                let query = win::window_text(HWND(lparam.0 as _));
                send(Action::Query(query));
            }
            WM_CTLCOLOREDIT => {
                let dc = HDC(wparam.0 as _);
                let dark = panel.is_dark.get();
                unsafe {
                    SetTextColor(dc, colorref(Color::Text.rgba(dark)));
                    SetBkColor(dc, colorref(Color::Background.rgba(dark)));
                }
                return Some(LRESULT(panel.background.get().0 as isize));
            }
            _ => return None,
        }
        Some(LRESULT(0))
    });
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(window, message, wparam, lparam) })
}

/// Direct2D onto the window's device context, so the search field on top is left alone.
pub struct Painter {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    target: Option<ID2D1DCRenderTarget>,
}

impl Painter {
    pub fn new() -> Result<Self> {
        let mut painter = unsafe {
            Self {
                d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                target: None,
            }
        };
        painter.warm_up();
        Ok(painter)
    }

    /// The first drawing starts the graphics driver, which is slow: not while the user waits for the
    /// first panel and the keyboard hook is held up.
    fn warm_up(&mut self) {
        let rect = Rect::new(0.0, 0.0, 8.0, 8.0);
        let text = Draw::Text { rect, text: "a".into(), size: 8.0, color: Color::Text, align: Align::Left };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bitmap = CreateBitmap(8, 8, 1, 32, None);
            let previous = SelectObject(dc, bitmap.into());
            let bounds = RECT { left: 0, top: 0, right: 8, bottom: 8 };
            self.paint(dc, bounds, &[text], 1.0, false);
            SelectObject(dc, previous);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
        }
    }

    /// Newest Emoji version the system's emoji font can draw.
    pub fn max_emoji_version(&self) -> f64 {
        let font = || unsafe {
            let mut fonts = None;
            self.dwrite.GetSystemFontCollection(&mut fonts, false).ok()?;
            let fonts = fonts?;
            let (mut index, mut exists) = (0, false.into());
            fonts.FindFamilyName(w!("Segoe UI Emoji"), &mut index, &mut exists).ok()?;
            if !exists.as_bool() {
                return None;
            }
            let family = fonts.GetFontFamily(index).ok()?;
            let (weight, stretch) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL);
            family.GetFirstMatchingFont(weight, stretch, DWRITE_FONT_STYLE_NORMAL).ok()
        };
        let font: Option<IDWriteFont> = font();
        fastmoji_core::catalog::max_version(|c| {
            font.as_ref().is_some_and(|f| unsafe { f.HasCharacter(c as u32) }.is_ok_and(|has| has.as_bool()))
        })
    }

    fn paint(&mut self, dc: HDC, bounds: RECT, commands: &[Draw], scale: f32, dark: bool) {
        if unsafe { self.try_paint(dc, bounds, commands, scale, dark) }.is_err() {
            // The device was lost (D2DERR_RECREATE_TARGET): start over at the next paint.
            self.target = None;
        }
    }

    unsafe fn try_paint(
        &mut self,
        dc: HDC,
        bounds: RECT,
        commands: &[Draw],
        scale: f32,
        dark: bool,
    ) -> Result<()> {
        let target = match &self.target {
            Some(target) => target.clone(),
            None => {
                let properties = D2D1_RENDER_TARGET_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_IGNORE,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                };
                self.target.insert(self.d2d.CreateDCRenderTarget(&properties)?).clone()
            }
        };
        target.BindDC(dc, &bounds)?;
        target.BeginDraw();
        let base = Matrix3x2::scale(scale, scale);
        target.SetTransform(&base);
        for command in commands {
            // One cell that fails to draw must not blank the panel.
            let _ = self.draw(&target, command, base, dark);
        }
        target.EndDraw(None, None)
    }

    unsafe fn draw(
        &self,
        target: &ID2D1DCRenderTarget,
        command: &Draw,
        base: Matrix3x2,
        dark: bool,
    ) -> Result<()> {
        let brush = |color: Color| {
            let (r, g, b, a) = color.rgba(dark);
            target.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None)
        };
        match command {
            Draw::Fill { rect, radius, color } => {
                let shape = D2D1_ROUNDED_RECT { rect: rect_f(*rect), radiusX: *radius, radiusY: *radius };
                let brush = brush(*color)?;
                if *radius > 0.0 {
                    target.FillRoundedRectangle(&shape, &brush);
                } else {
                    target.FillRectangle(&shape.rect, &brush);
                }
            }
            Draw::Text { rect, text, size, color, align } => {
                let (layout, width) = self.layout(text, *size, *rect, *align)?;
                let shrink = if *align == Align::Center { (rect.w / width.max(1.0)).min(1.0) } else { 1.0 };
                let options = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
                let center = Vector2 { X: rect.x + rect.w / 2.0, Y: rect.y + rect.h / 2.0 };
                let scale = Matrix3x2::scale_around(shrink, shrink, center);
                target.SetTransform(&(scale * base));
                target.DrawTextLayout(Vector2 { X: rect.x, Y: rect.y }, &layout, &brush(*color)?, options);
                target.SetTransform(&base);
            }
            Draw::Clip(rect) => target.PushAxisAlignedClip(&rect_f(*rect), D2D1_ANTIALIAS_MODE_ALIASED),
            Draw::EndClip => target.PopAxisAlignedClip(),
        }
        Ok(())
    }

    /// `text` laid out in `rect`, and its natural width.
    unsafe fn layout(
        &self,
        text: &str,
        size: f32,
        rect: Rect,
        align: Align,
    ) -> Result<(IDWriteTextLayout, f32)> {
        let format = self.dwrite.CreateTextFormat(
            FONT,
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        if align == Align::Center {
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        }
        if align == Align::Left {
            let trimming =
                DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            let ellipsis = self.dwrite.CreateEllipsisTrimmingSign(&format)?;
            format.SetTrimming(&trimming, &ellipsis)?;
        }
        let mut text = text.to_owned();
        loop {
            let units = wide(&text);
            let layout = self.dwrite.CreateTextLayout(&units[..units.len() - 1], &format, rect.w, rect.h)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            if align != Align::LeftKeepEnd || metrics.width <= rect.w || text.chars().count() <= 2 {
                return Ok((layout, metrics.width));
            }
            // Drop a character after the ellipsis until the end fits.
            let rest: String = text.trim_start_matches('…').chars().skip(1).collect();
            text = format!("…{rest}");
        }
    }
}

fn rect_f(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: rect.x, top: rect.y, right: rect.x + rect.w, bottom: rect.y + rect.h }
}
