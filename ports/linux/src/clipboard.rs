//! Copying, and pasting without losing what was on the clipboard.

use gtk::gdk;
use gtk::glib;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// Formats kept across a paste, when the clipboard owner offers them.
const RESTORABLE: &[&str] = &[
    "UTF8_STRING",
    "text/html",
    "text/rtf",
    "text/uri-list",
    "x-special/gnome-copied-files",
    "image/png",
    // Set by password managers so that clipboard histories skip the entry.
    "x-kde-passwordManagerHint",
];
const MAX_RESTORED_SIZE: usize = 10 * 1024 * 1024;
/// How long the clipboard owner has to hand its data over before we paste anyway.
const SNAPSHOT_TIMEOUT: Duration = Duration::from_millis(250);
/// How long the app has to read the emoji before the clipboard is restored.
const RESTORE_DELAY: Duration = Duration::from_millis(700);

type Snapshot = Vec<(String, Vec<u8>)>;

fn clipboard() -> gtk::Clipboard {
    gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD)
}

pub fn copy(text: &str) {
    clipboard().set_text(text);
}

/// Hands the clipboard to the clipboard manager, if any. Call on exit.
pub fn store() {
    clipboard().store();
}

/// Puts `text` on the clipboard, calls `press_paste`, then restores the previous content, or leaves
/// `keep` there.
pub fn paste(text: String, keep: Option<String>, press_paste: impl FnOnce() + 'static) {
    snapshot(move |previous| {
        copy(&text);
        press_paste();
        glib::timeout_add_local_once(RESTORE_DELAY, move || {
            // Something else was copied meanwhile: keep it.
            clipboard().request_text(move |_, current| {
                if current != Some(text.as_str()) {
                    return;
                }
                match keep {
                    Some(keep) => copy(&keep),
                    None => restore(previous),
                }
            });
        });
    });
}

fn restore(previous: Snapshot) {
    if previous.is_empty() {
        clipboard().clear();
        return;
    }
    let mut targets = Vec::new();
    for (i, (name, _)) in previous.iter().enumerate() {
        targets.push(gtk::TargetEntry::new(name, gtk::TargetFlags::empty(), i as u32));
        if name == "UTF8_STRING" {
            for alias in ["text/plain;charset=utf-8", "text/plain", "STRING"] {
                targets.push(gtk::TargetEntry::new(alias, gtk::TargetFlags::empty(), i as u32));
            }
        }
    }
    clipboard().set_with_data(&targets, move |_, selection, i| {
        if let Some((_, data)) = previous.get(i as usize) {
            selection.set(&selection.target(), 8, data);
        }
    });
}

/// Collects the restorable formats, then calls `done` exactly once: when all are read, or after
/// [`SNAPSHOT_TIMEOUT`] with nothing. Never blocks: the owner may be slow, or stuck.
fn snapshot(done: impl FnOnce(Snapshot) + 'static) {
    let done = Rc::new(Cell::new(Some(done)));
    glib::timeout_add_local_once(SNAPSHOT_TIMEOUT, {
        let done = done.clone();
        move || {
            if let Some(done) = done.take() {
                done(Vec::new());
            }
        }
    });
    let targets = gdk::Atom::intern("TARGETS");
    clipboard().request_contents(&targets, move |_, selection| {
        let offered: Vec<String> =
            selection.targets().unwrap_or_default().iter().map(|atom| atom.name().to_string()).collect();
        let wanted = RESTORABLE.iter().filter(|r| offered.iter().any(|o| o == *r)).copied().collect();
        read(wanted, Vec::new(), move |snapshot| {
            if let Some(done) = done.take() {
                done(snapshot);
            }
        });
    });
}

/// Reads the `wanted` formats one after the other.
fn read(mut wanted: Vec<&'static str>, mut snapshot: Snapshot, done: impl FnOnce(Snapshot) + 'static) {
    let Some(name) = wanted.pop() else { return done(snapshot) };
    clipboard().request_contents(&gdk::Atom::intern(name), move |_, selection| {
        let data = selection.data();
        if !data.is_empty() && data.len() <= MAX_RESTORED_SIZE {
            snapshot.push((name.to_owned(), data));
        }
        read(wanted, snapshot, done);
    });
}
