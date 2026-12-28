//! What has the focus, through AT-SPI: is it a password field, and where is its caret?
//!
//! The lookups run in a child process (`fastmoji --focus-helper`): libatspi shares its bus connection
//! with GTK's own accessibility bridge, and a hung app must never stall the keyboard handling.
//! Request, one per line: `<id>`. Answer: `<id> <pid> <is password> [<x> <y> <width> <height>]`.

use std::ffi::{c_char, c_int, c_void};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const HELPER_FLAG: &str = "--focus-helper";
/// The panel waits for this long at most.
const ANSWER_TIMEOUT: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    pub pid: u32,
    pub is_password: bool,
    /// Caret in screen pixels: x, y, width, height.
    pub caret: Option<[i32; 4]>,
}

fn parse_answer(line: &str) -> Option<(u64, Focus)> {
    let mut parts = line.split_ascii_whitespace();
    let id = parts.next()?.parse().ok()?;
    let pid = parts.next()?.parse().ok()?;
    let is_password = parts.next()? == "1";
    let numbers: Vec<i32> = parts.filter_map(|p| p.parse().ok()).collect();
    Some((id, Focus { pid, is_password, caret: numbers.try_into().ok() }))
}

struct Helper {
    child: Child,
    stdin: ChildStdin,
    answers: Receiver<(u64, Focus)>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The helper process, restarted when it stops answering.
pub struct FocusFinder {
    helper: Mutex<(u64, Option<Helper>)>,
}

impl FocusFinder {
    pub fn new() -> Self {
        // Started early: it only knows about focus changes it has seen.
        Self { helper: Mutex::new((0, start_helper())) }
    }

    /// The focused element, `None` when the app does not expose it. Blocks: call it off the main
    /// thread.
    pub fn query(&self) -> Option<Focus> {
        let mut guard = self.helper.lock().ok()?;
        let (last_id, helper) = &mut *guard;
        if helper.is_none() {
            *helper = start_helper();
        }
        *last_id += 1;
        let answer = ask(helper.as_mut()?, *last_id);
        if answer.is_none() {
            *helper = None;
        }
        answer?
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.helper.lock() {
            guard.1 = None;
        }
    }
}

/// `None` when the helper is dead or stuck, `Some(None)` when nothing usable has the focus.
fn ask(helper: &mut Helper, id: u64) -> Option<Option<Focus>> {
    writeln!(helper.stdin, "{id}").ok()?;
    let deadline = Instant::now() + ANSWER_TIMEOUT;
    loop {
        let (answer, focus) =
            helper.answers.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()?;
        if answer == id {
            return Some((focus.pid != 0).then_some(focus));
        }
    }
}

fn start_helper() -> Option<Helper> {
    let mut child = Command::new(std::env::current_exe().ok()?)
        .arg(HELPER_FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let (sender, answers) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(answer) = parse_answer(&line) {
                if sender.send(answer).is_err() {
                    return;
                }
            }
        }
    });
    Some(Helper { child, stdin, answers })
}

// The helper process

type Accessible = c_void;

#[repr(C)]
struct AtspiEvent {
    kind: *mut c_char,
    source: *mut Accessible,
    detail1: c_int,
    detail2: c_int,
    // More fields follow, never read.
}

#[repr(C)]
struct AtspiRect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

type EventCallback = unsafe extern "C" fn(*mut AtspiEvent, *mut c_void);
type GError = *mut gtk::glib::ffi::GError;

#[link(name = "atspi")]
extern "C" {
    fn atspi_init() -> c_int;
    fn atspi_set_timeout(value: c_int, startup_time: c_int);
    fn atspi_event_listener_new(
        callback: EventCallback,
        data: *mut c_void,
        destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> *mut c_void;
    fn atspi_event_listener_register(listener: *mut c_void, kind: *const c_char, error: *mut GError)
        -> c_int;
    fn atspi_get_desktop(index: c_int) -> *mut Accessible;
    fn atspi_accessible_get_child_count(accessible: *mut Accessible, error: *mut GError) -> c_int;
    fn atspi_accessible_get_child_at_index(
        accessible: *mut Accessible,
        index: c_int,
        error: *mut GError,
    ) -> *mut Accessible;
    fn atspi_accessible_get_role(accessible: *mut Accessible, error: *mut GError) -> c_int;
    fn atspi_accessible_get_process_id(accessible: *mut Accessible, error: *mut GError) -> c_int;
    fn atspi_accessible_get_state_set(accessible: *mut Accessible) -> *mut c_void;
    fn atspi_state_set_contains(set: *mut c_void, state: c_int) -> c_int;
    fn atspi_accessible_get_text_iface(accessible: *mut Accessible) -> *mut c_void;
    fn atspi_text_get_caret_offset(text: *mut c_void, error: *mut GError) -> c_int;
    fn atspi_text_get_character_extents(
        text: *mut c_void,
        offset: c_int,
        coordinates: c_int,
        error: *mut GError,
    ) -> *mut AtspiRect;
}

const ROLE_PASSWORD_TEXT: c_int = 40;
const STATE_ACTIVE: c_int = 1;
const STATE_FOCUSED: c_int = 12;
/// How long the search for an element focused before we started may take, and how deep it goes.
const SEARCH_TIME: Duration = Duration::from_millis(200);
const SEARCH_DEPTH: usize = 40;
const COORDINATES_SCREEN: c_int = 0;

thread_local! {
    /// The accessible that last gained the focus; we own a reference.
    static FOCUSED: std::cell::Cell<*mut Accessible> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

unsafe extern "C" fn focus_changed(event: *mut AtspiEvent, _: *mut c_void) {
    use gtk::glib::gobject_ffi::{g_object_ref, g_object_unref};
    let event = &*event;
    if event.source.is_null() {
        return;
    }
    let previous = FOCUSED.get();
    if event.detail1 != 0 {
        FOCUSED.set(g_object_ref(event.source.cast()).cast());
    } else if previous == event.source {
        FOCUSED.set(std::ptr::null_mut());
    } else {
        return;
    }
    if !previous.is_null() {
        g_object_unref(previous.cast());
    }
}

/// Runs a call that reports errors through a `GError`, and drops the error.
unsafe fn ignoring_errors<T>(call: impl FnOnce(*mut GError) -> T) -> T {
    let mut error: GError = std::ptr::null_mut();
    let result = call(&mut error);
    if !error.is_null() {
        gtk::glib::ffi::g_error_free(error);
    }
    result
}

unsafe fn has_state(element: *mut Accessible, state: c_int) -> bool {
    let states = atspi_accessible_get_state_set(element);
    if states.is_null() {
        return false;
    }
    let contains = atspi_state_set_contains(states, state) != 0;
    gtk::glib::gobject_ffi::g_object_unref(states.cast());
    contains
}

/// Depth-first search for the focused element below `parent`; the caller owns the result. Depth 0
/// is the desktop, 1 the apps, 2 their windows: only the active window is entered.
unsafe fn find_focused(parent: *mut Accessible, depth: usize, deadline: Instant) -> *mut Accessible {
    let count = ignoring_errors(|e| atspi_accessible_get_child_count(parent, e));
    for i in 0..count {
        if Instant::now() > deadline {
            break;
        }
        let child = ignoring_errors(|e| atspi_accessible_get_child_at_index(parent, i, e));
        if child.is_null() {
            continue;
        }
        if depth >= 2 && has_state(child, STATE_FOCUSED) {
            return child;
        }
        let should_enter = depth != 1 || has_state(child, STATE_ACTIVE);
        if should_enter && depth < SEARCH_DEPTH {
            let found = find_focused(child, depth + 1, deadline);
            if !found.is_null() {
                gtk::glib::gobject_ffi::g_object_unref(child.cast());
                return found;
            }
        }
        gtk::glib::gobject_ffi::g_object_unref(child.cast());
    }
    std::ptr::null_mut()
}

unsafe fn focused_element() -> Option<Focus> {
    use gtk::glib::gobject_ffi::g_object_unref;
    if FOCUSED.get().is_null() {
        let desktop = atspi_get_desktop(0);
        if !desktop.is_null() {
            FOCUSED.set(find_focused(desktop, 0, Instant::now() + SEARCH_TIME));
            g_object_unref(desktop.cast());
        }
    }
    let element = FOCUSED.get();
    if element.is_null() || !has_state(element, STATE_FOCUSED) {
        return None;
    }
    let role = ignoring_errors(|e| atspi_accessible_get_role(element, e));
    let pid = ignoring_errors(|e| atspi_accessible_get_process_id(element, e));
    let mut caret = None;
    let text = atspi_accessible_get_text_iface(element);
    if !text.is_null() {
        let extents = |offset| {
            let rect =
                ignoring_errors(|e| atspi_text_get_character_extents(text, offset, COORDINATES_SCREEN, e));
            if rect.is_null() {
                return None;
            }
            let AtspiRect { x, y, width, height } = *rect;
            gtk::glib::ffi::g_free(rect.cast());
            (height > 0 && height < 400).then_some([x, y, width, height])
        };
        let offset = ignoring_errors(|e| atspi_text_get_caret_offset(text, e));
        if offset >= 0 {
            // At the end of the text there is no character: use the right edge of the previous one.
            // Just after a newline that edge is on the line above, which is close enough.
            let previous = || (offset > 0).then(|| extents(offset - 1)).flatten();
            caret = extents(offset).or_else(|| previous().map(|[x, y, w, h]| [x + w, y, 0, h]));
        }
        g_object_unref(text.cast());
    }
    Some(Focus { pid: pid.max(1) as u32, is_password: role == ROLE_PASSWORD_TEXT, caret })
}

fn answer(id: &str) {
    let focus = unsafe { focused_element() };
    let (pid, is_password) = focus.map_or((0, 0), |f| (f.pid, i32::from(f.is_password)));
    let caret = focus.and_then(|f| f.caret);
    let caret = caret.map_or(String::new(), |[x, y, w, h]| format!(" {x} {y} {w} {h}"));
    let mut stdout = std::io::stdout().lock();
    // A closed pipe means FastMoji is gone.
    if writeln!(stdout, "{id} {pid} {is_password}{caret}").and_then(|()| stdout.flush()).is_err() {
        std::process::exit(0);
    }
}

/// Main loop of the helper process; ends with its standard input.
pub fn run_helper() {
    let main_loop = gtk::glib::MainLoop::new(None, false);
    unsafe {
        // Without the accessibility bus every answer is "unknown".
        if atspi_init() <= 1 {
            atspi_set_timeout(150, 1000);
            let listener = atspi_event_listener_new(focus_changed, std::ptr::null_mut(), None);
            let kind = c"object:state-changed:focused";
            ignoring_errors(|e| atspi_event_listener_register(listener, kind.as_ptr(), e));
        }
    }
    std::thread::spawn(|| {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            gtk::glib::MainContext::default().invoke(move || answer(line.trim()));
        }
        std::process::exit(0);
    });
    main_loop.run();
}

// Input methods

/// True while an input method composes text (Vietnamese Telex, Pinyin, …): the app's text then
/// differs from the keys, so nothing may be deleted. Runs a command: call it off the main thread.
pub fn is_input_method_active() -> bool {
    let uses = |name: &str| {
        ["XMODIFIERS", "GTK_IM_MODULE", "QT_IM_MODULE"]
            .iter()
            .any(|v| std::env::var(v).is_ok_and(|value| value.contains(name)))
    };
    let engine = if uses("fcitx") {
        output_of("fcitx5-remote", &["-n"])
    } else if uses("ibus") {
        output_of("ibus", &["engine"])
    } else {
        None
    };
    engine.is_some_and(|name| !is_plain_layout(&name))
}

/// IBus names plain layouts `xkb:us::eng`, Fcitx `keyboard-us`.
fn is_plain_layout(engine: &str) -> bool {
    let engine = engine.trim();
    engine.is_empty() || engine.starts_with("xkb:") || engine.starts_with("keyboard-")
}

/// Standard output of a command, `None` if it fails or takes more than 300 ms.
fn output_of(program: &str, arguments: &[&str]) -> Option<String> {
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_millis(300);
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => break false,
        }
    };
    if !success {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    std::io::read_to_string(child.stdout.take()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_parse() {
        let focus = |pid, is_password, caret| Focus { pid, is_password, caret };
        assert_eq!(parse_answer("3 42 1"), Some((3, focus(42, true, None))));
        assert_eq!(parse_answer("3 42 0 -5 10 2 18"), Some((3, focus(42, false, Some([-5, 10, 2, 18])))));
        assert_eq!(parse_answer("3 42 0 5"), Some((3, focus(42, false, None))));
        assert_eq!(parse_answer("oops"), None);
    }

    #[test]
    fn plain_layouts_are_not_input_methods() {
        assert!(is_plain_layout("xkb:us::eng\n") && is_plain_layout("keyboard-us") && is_plain_layout(""));
        assert!(!is_plain_layout("Bamboo") && !is_plain_layout("unikey") && !is_plain_layout("libpinyin"));
    }

    #[test]
    fn commands_time_out() {
        assert_eq!(output_of("echo", &["hi"]).as_deref(), Some("hi\n"));
        assert_eq!(output_of("sleep", &["5"]), None);
        assert_eq!(output_of("false", &[]), None);
        assert_eq!(output_of("no-such-program-here", &[]), None);
    }
}
