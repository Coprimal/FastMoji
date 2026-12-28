//! The notification area icon and its menu.

use crate::app::{App, WM_TRAY};
use crate::win::{instance, pcwstr, wide};
use fastmoji_core::view::Mode;
use std::rc::Rc;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn app_icon() -> HICON {
    unsafe { LoadIconW(Some(instance()), PCWSTR(1 as _)) }.unwrap_or_default()
}

fn data(owner: HWND, paused: bool) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: owner,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: app_icon(),
        ..Default::default()
    };
    let tip = wide(if paused { "FastMoji (paused)" } else { "FastMoji" });
    data.szTip[..tip.len()].copy_from_slice(&tip);
    data
}

/// Adds the icon, or updates it when it is already there.
pub fn show(owner: HWND, paused: bool) {
    let data = data(owner, paused);
    unsafe {
        if !Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() {
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
        }
    }
}

pub fn hide(owner: HWND) {
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data(owner, false)) };
}

pub fn on_message(app: &Rc<App>, lparam: LPARAM) {
    match lparam.0 as u32 {
        WM_LBUTTONUP => app.toggle_picker(Mode::Tray),
        WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(app),
        _ => {}
    }
}

fn show_menu(app: &Rc<App>) {
    let pause = if app.is_paused() { "Resume" } else { "Pause for 1 hour" };
    let items = ["Search emoji…", pause, "Settings…", "Quit FastMoji"];
    let choice = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for (i, label) in items.iter().enumerate() {
            let label = wide(label);
            let _ = AppendMenuW(menu, MF_STRING, i + 1, pcwstr(&label));
        }
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        // Without the focus the menu would not close on a click elsewhere.
        let _ = SetForegroundWindow(app.window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let choice = TrackPopupMenu(menu, flags, point.x, point.y, None, app.window, None);
        let _ = DestroyMenu(menu);
        choice.0
    };
    match choice {
        1 => app.toggle_picker(Mode::Tray),
        2 => app.toggle_pause(),
        3 => app.show_settings(),
        4 => app.quit(),
        _ => {}
    }
}
