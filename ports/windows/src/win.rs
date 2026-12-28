//! Small helpers over the Win32 API.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;

/// A null-terminated UTF-16 copy of `text`.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn pcwstr(wide: &[u16]) -> PCWSTR {
    PCWSTR(wide.as_ptr())
}

pub fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None) }.unwrap_or_default().into()
}

pub fn error_box(text: &str) {
    let text = wide(text);
    unsafe { MessageBoxW(None, pcwstr(&text), w!("FastMoji"), MB_OK | MB_ICONERROR) };
}

pub fn window_text(window: HWND) -> String {
    let mut buffer = vec![0; unsafe { GetWindowTextLengthW(window) } as usize + 1];
    let len = unsafe { GetWindowTextW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..len as usize])
}

pub fn set_window_text(window: HWND, text: &str) {
    let text = wide(text);
    let _ = unsafe { SetWindowTextW(window, pcwstr(&text)) };
}

pub fn class_name(window: HWND) -> String {
    let mut buffer = [0; 128];
    let len = unsafe { GetClassNameW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..len as usize])
}

/// Thread and process that own `window`.
pub fn owner_of(window: HWND) -> (u32, u32) {
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    (thread, process)
}

/// File name of the program that owns `window`, e.g. `notepad.exe`.
pub fn program_of(window: HWND) -> Option<String> {
    let (_, process) = owner_of(window);
    let mut buffer = [0; 1024];
    let mut len = buffer.len() as u32;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let path = windows::core::PWSTR(buffer.as_mut_ptr());
        let result = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, path, &mut len);
        let _ = CloseHandle(handle);
        result.ok()?;
    }
    let path = String::from_utf16_lossy(&buffer[..len as usize]);
    path.rsplit('\\').next().map(str::to_owned)
}

/// Work area and scale (1.0 at 96 dpi) of the monitor at `point`.
pub fn monitor_at(point: POINT) -> (RECT, f32) {
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut x, mut y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        (info.rcWork, x as f32 / 96.0)
    }
}

/// Apps are set to dark in the Windows settings.
pub fn is_dark() -> bool {
    let mut light: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        );
    }
    light == 0
}

// Launch at login

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

pub fn is_autostart() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, w!("FastMoji"), RRF_RT_REG_SZ, None, None, None) }
        .is_ok()
}

pub fn set_autostart(on: bool) -> windows::core::Result<()> {
    unsafe {
        if !on {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("FastMoji")).ok();
        }
        let program = std::env::current_exe().unwrap_or_default();
        let command = wide(&format!("\"{}\" --background", program.display()));
        let size = (command.len() * 2) as u32;
        let data = Some(command.as_ptr().cast());
        RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("FastMoji"), REG_SZ.0, data, size).ok()
    }
}
