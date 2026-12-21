//! The Mac's calendar store, read through `shim.m`. Everything stays in this
//! process: nothing read here is sent anywhere.

use std::ffi::{c_char, c_void, CStr};

use calenbear_core::{CalendarEvent, CalendarInfo};

extern "C" {
    fn calenbear_authorization_status() -> i32;
    fn calenbear_request_access(done: extern "C" fn(bool, *mut c_void), context: *mut c_void);
    fn calenbear_watch_changes(changed: extern "C" fn(*mut c_void), context: *mut c_void);
    fn calenbear_copy_calendars_json() -> *mut c_char;
    fn calenbear_copy_events_json(starts_at: f64, ends_at: f64) -> *mut c_char;
    fn calenbear_free_string(text: *mut c_char);
    fn calenbear_reset_store();
}

/// Whether Calenbear may read the calendars, as macOS has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessStatus {
    NotAsked,
    /// Turned off by a profile or parental controls.
    Restricted,
    Denied,
    Granted,
    /// Allowed to add events but not read them, which is no use here.
    WriteOnly,
}

#[derive(Debug)]
pub enum ReadError {
    /// The shim couldn't make its JSON (out of memory, or a value JSON can't hold).
    NoAnswer,
    BadJson(serde_json::Error),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::NoAnswer => write!(f, "the calendar store gave no answer"),
            ReadError::BadJson(error) => {
                write!(f, "couldn't read the calendar store's answer: {error}")
            }
        }
    }
}

pub fn read_access_status() -> AccessStatus {
    // SAFETY: a plain C call with no arguments; EventKit's class method is thread safe.
    match unsafe { calenbear_authorization_status() } {
        0 => AccessStatus::NotAsked,
        1 => AccessStatus::Restricted,
        2 => AccessStatus::Denied,
        4 => AccessStatus::WriteOnly,
        _ => AccessStatus::Granted,
    }
}

type AccessCallback = Box<dyn FnOnce(bool) + Send>;

/// Asks for access (macOS shows its prompt the first time) and calls `done`
/// with the answer, on a background thread.
pub fn request_access(done: impl FnOnce(bool) + Send + 'static) {
    extern "C" fn trampoline(granted: bool, context: *mut c_void) {
        // SAFETY: `context` is the Box made below, and EventKit calls its
        // completion exactly once, so it's taken back exactly once.
        let done = unsafe { Box::from_raw(context.cast::<AccessCallback>()) };
        done(granted);
    }
    let boxed: Box<AccessCallback> = Box::new(Box::new(done));
    // SAFETY: the context outlives the call: it's freed by the trampoline.
    unsafe { calenbear_request_access(trampoline, Box::into_raw(boxed).cast()) };
}

type ChangeCallback = Box<dyn Fn() + Send + Sync>;

/// Calls `changed` (on some background thread) whenever the store changes.
/// Call it once: the callback lives for the rest of the app.
pub fn watch_changes(changed: impl Fn() + Send + Sync + 'static) {
    extern "C" fn trampoline(context: *mut c_void) {
        // SAFETY: `context` is the leaked Box below, never freed, so it's
        // valid for every notification.
        let changed = unsafe { &*context.cast::<ChangeCallback>() };
        changed();
    }
    let boxed: Box<ChangeCallback> = Box::new(Box::new(changed));
    // SAFETY: the context is leaked on purpose, as the observer lasts as long as the app.
    unsafe { calenbear_watch_changes(trampoline, Box::into_raw(boxed).cast()) };
}

/// Drops what the store has cached, so calendars it couldn't see before
/// (access turned on in System Settings while running) are read afresh.
pub fn reset_store() {
    // SAFETY: a plain C call with no arguments; the shim locks the store.
    unsafe { calenbear_reset_store() };
}

pub fn list_calendars() -> Result<Vec<CalendarInfo>, ReadError> {
    // SAFETY: the shim returns a malloc'd string or null; take_json frees it.
    let raw = unsafe { calenbear_copy_calendars_json() };
    take_json(raw)
}

/// Every occurrence overlapping `[starts_at, ends_at)` (unix seconds). Slow
/// for long ranges: call it off the main thread.
pub fn list_events(starts_at: i64, ends_at: i64) -> Result<Vec<CalendarEvent>, ReadError> {
    // SAFETY: as for list_calendars.
    let raw = unsafe { calenbear_copy_events_json(starts_at as f64, ends_at as f64) };
    take_json(raw)
}

fn take_json<T: serde::de::DeserializeOwned>(raw: *mut c_char) -> Result<T, ReadError> {
    if raw.is_null() {
        return Err(ReadError::NoAnswer);
    }
    // SAFETY: non-null and nul-terminated, as the shim makes it.
    let parsed = serde_json::from_slice(unsafe { CStr::from_ptr(raw) }.to_bytes());
    // SAFETY: the shim's malloc'd string, freed once, after its last use above.
    unsafe { calenbear_free_string(raw) };
    parsed.map_err(ReadError::BadJson)
}
