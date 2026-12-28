//! What has the focus: is it a password field, and where is its caret? Asks the app itself, which may
//! be slow: call it off the main thread.

use crate::win;
use windows::core::Interface;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, Default)]
pub struct Focus {
    pub is_password: bool,
    /// The caret, or a small text field that does not tell its caret, in screen pixels.
    pub caret: Option<RECT>,
}

pub fn look_at(window: HWND) -> Focus {
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let focus = look(window);
        if initialized {
            CoUninitialize();
        }
        focus
    }
}

unsafe fn look(window: HWND) -> Focus {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let has_info = GetGUIThreadInfo(win::owner_of(window).0, &mut info).is_ok();
    let control = if has_info && !info.hwndFocus.is_invalid() { info.hwndFocus } else { window };
    if is_password_edit(control) {
        return Focus { is_password: true, caret: None };
    }
    let element = focused_element();
    if element.as_ref().is_some_and(|e| e.CurrentIsPassword().is_ok_and(|p| p.as_bool())) {
        return Focus { is_password: true, caret: None };
    }
    let caret = classic_caret(&info)
        .or_else(|| accessible_caret(control))
        .or_else(|| element.as_ref().and_then(|e| text_caret(e)))
        .or_else(|| element.as_ref().and_then(|e| small_field(e)));
    Focus { is_password: false, caret }
}

/// A plain Win32 edit control with the password style.
unsafe fn is_password_edit(control: HWND) -> bool {
    win::class_name(control).to_lowercase().contains("edit")
        && GetWindowLongW(control, GWL_STYLE) & ES_PASSWORD != 0
}

fn is_caret(rect: &RECT) -> bool {
    let height = rect.bottom - rect.top;
    height > 0 && height <= 400 && rect.right - rect.left <= 400
}

/// The system caret: Win32 edit controls, Notepad, many editors.
unsafe fn classic_caret(info: &GUITHREADINFO) -> Option<RECT> {
    if info.hwndCaret.is_invalid() || !is_caret(&info.rcCaret) {
        return None;
    }
    let mut origin = POINT { x: info.rcCaret.left, y: info.rcCaret.top };
    ClientToScreen(info.hwndCaret, &mut origin).as_bool().then(|| RECT {
        left: origin.x,
        top: origin.y,
        right: origin.x + info.rcCaret.right - info.rcCaret.left,
        bottom: origin.y + info.rcCaret.bottom - info.rcCaret.top,
    })
}

/// The caret object of MSAA: Chromium, Electron, Office.
unsafe fn accessible_caret(control: HWND) -> Option<RECT> {
    let mut object = std::ptr::null_mut();
    AccessibleObjectFromWindow(control, OBJID_CARET.0 as u32, &IAccessible::IID, &mut object).ok()?;
    if object.is_null() {
        return None;
    }
    let caret = IAccessible::from_raw(object);
    let (mut x, mut y, mut width, mut height) = (0, 0, 0, 0);
    // CHILDID_SELF
    caret.accLocation(&mut x, &mut y, &mut width, &mut height, &VARIANT::from(0i32)).ok()?;
    let rect = RECT { left: x, top: y, right: x + width, bottom: y + height };
    (is_caret(&rect) && (x, y) != (0, 0)).then_some(rect)
}

unsafe fn focused_element() -> Option<IUIAutomationElement> {
    let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
    if let Ok(automation) = automation.cast::<IUIAutomation2>() {
        let _ = automation.SetConnectionTimeout(300);
        let _ = automation.SetTransactionTimeout(300);
    }
    automation.GetFocusedElement().ok()
}

/// The caret or selection of UI Automation's text pattern: WPF, UWP and WinUI apps, Firefox.
unsafe fn text_caret(element: &IUIAutomationElement) -> Option<RECT> {
    let caret = || {
        let pattern: IUIAutomationTextPattern2 = element.GetCurrentPatternAs(UIA_TextPattern2Id).ok()?;
        let mut is_active = false.into();
        pattern.GetCaretRange(&mut is_active).ok()
    };
    let selection = || {
        let pattern: IUIAutomationTextPattern = element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        pattern.GetSelection().ok()?.GetElement(0).ok()
    };
    let range = caret().or_else(selection)?;
    first_rectangle(&range).or_else(|| {
        // An empty range has no rectangle: take the character next to it.
        range.ExpandToEnclosingUnit(TextUnit_Character).ok()?;
        first_rectangle(&range)
    })
}

unsafe fn first_rectangle(range: &IUIAutomationTextRange) -> Option<RECT> {
    let array = range.GetBoundingRectangles().ok()?;
    // Four doubles per rectangle: left, top, width, height.
    let mut values = [0f64; 4];
    let mut complete = SafeArrayGetUBound(array, 1).is_ok_and(|last| last >= 3);
    for (i, value) in values.iter_mut().enumerate() {
        complete = complete && SafeArrayGetElement(array, &(i as i32), (value as *mut f64).cast()).is_ok();
    }
    let _ = SafeArrayDestroy(array);
    let [left, top, _, height] = values;
    let rect = RECT { left: left as i32, top: top as i32, right: left as i32, bottom: (top + height) as i32 };
    (complete && is_caret(&rect)).then_some(rect)
}

unsafe fn small_field(element: &IUIAutomationElement) -> Option<RECT> {
    let kind = element.CurrentControlType().ok()?;
    if kind != UIA_EditControlTypeId && kind != UIA_ComboBoxControlTypeId {
        return None;
    }
    let mut rect = element.CurrentBoundingRectangle().ok()?;
    let height = rect.bottom - rect.top;
    rect.right = rect.left;
    (height > 0 && height <= 160).then_some(rect)
}
