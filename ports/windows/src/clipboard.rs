//! Copying, and pasting without losing what was on the clipboard.

use crate::app;
use crate::win::{pcwstr, wide};
use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};

/// Formats kept across a paste; all of them are plain memory blocks.
fn restorable_formats() -> Vec<u32> {
    let mut formats = vec![u32::from(CF_UNICODETEXT.0), u32::from(CF_HDROP.0), u32::from(CF_DIB.0)];
    for name in [
        "HTML Format",
        "Rich Text Format",
        "PNG",
        // Set by password managers so that clipboard histories skip the entry.
        "ExcludeClipboardContentFromMonitorProcessing",
        "CanIncludeInClipboardHistory",
        "CanUploadToCloudClipboard",
    ] {
        let name = wide(name);
        formats.push(unsafe { RegisterClipboardFormatW(pcwstr(&name)) });
    }
    formats
}

const MAX_RESTORED_SIZE: usize = 10 * 1024 * 1024;
/// How long the app has to read the emoji before the clipboard is restored.
const RESTORE_DELAY_MS: u32 = 500;

type Snapshot = Vec<(u32, Vec<u8>)>;

/// Runs `action` with the clipboard open. Another app may hold it for a moment.
fn with_clipboard<T>(owner: HWND, action: impl FnOnce() -> T) -> Option<T> {
    for _ in 0..10 {
        if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
            let result = action();
            let _ = unsafe { CloseClipboard() };
            return Some(result);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    None
}

/// Puts a copy of `data` on the open clipboard.
fn put(format: u32, data: &[u8]) {
    unsafe {
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1)) else { return };
        let target = GlobalLock(memory);
        if !target.is_null() {
            std::ptr::copy_nonoverlapping(data.as_ptr(), target.cast(), data.len());
            let _ = GlobalUnlock(memory);
        }
        // The clipboard owns the memory once it accepts it.
        if SetClipboardData(format, Some(HANDLE(memory.0))).is_err() {
            let _ = GlobalFree(Some(memory));
        }
    }
}

fn read(format: u32) -> Option<Vec<u8>> {
    unsafe {
        IsClipboardFormatAvailable(format).ok()?;
        let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
        let size = GlobalSize(memory);
        if size > MAX_RESTORED_SIZE {
            return None;
        }
        let source = GlobalLock(memory);
        if source.is_null() {
            return None;
        }
        let data = std::slice::from_raw_parts(source.cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(memory);
        Some(data)
    }
}

fn put_text(text: &str) {
    let bytes: Vec<u8> = wide(text).into_iter().flat_map(u16::to_ne_bytes).collect();
    put(CF_UNICODETEXT.0.into(), &bytes);
}

pub fn copy(owner: HWND, text: &str) {
    with_clipboard(owner, || {
        let _ = unsafe { EmptyClipboard() };
        put_text(text);
    });
}

/// Puts `text` on the clipboard, presses Ctrl+V, then restores the previous content unless `keep`.
/// False when it could not.
pub fn paste(owner: HWND, text: &str, keep: bool, press_paste: impl FnOnce() -> bool) -> bool {
    if keep {
        copy(owner, text);
        return press_paste();
    }
    let previous = with_clipboard(owner, || {
        let previous: Snapshot =
            restorable_formats().into_iter().filter_map(|f| Some((f, read(f)?))).collect();
        let _ = unsafe { EmptyClipboard() };
        put_text(text);
        // Not worth an entry in the clipboard history (Win+V).
        put(unsafe { RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")) }, &[0]);
        previous
    });
    let Some(previous) = previous else { return false };
    let sequence = unsafe { GetClipboardSequenceNumber() };
    let pressed = press_paste();
    app::after(RESTORE_DELAY_MS, move || {
        // Something else was copied meanwhile: keep it.
        if unsafe { GetClipboardSequenceNumber() } == sequence {
            with_clipboard(owner, || {
                let _ = unsafe { EmptyClipboard() };
                previous.iter().for_each(|(format, data)| put(*format, data));
            });
        }
    });
    pressed
}
