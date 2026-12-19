//! Panic guard (R12). Hostile or odd PDFs and pictures can make a decoder panic; the release build unwinds, so a
//! worker that decodes catches the panic and answers with its normal error, and the app keeps running with the page
//! list intact. The crash hook stays quiet for a caught panic (it only writes `crash.txt`).

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// True while this thread runs inside `run`: the panic will be caught.
pub fn guarded() -> bool {
    DEPTH.with(|d| d.get() > 0)
}

/// Runs `f`; a panic inside it comes back as `Err` with its text.
pub fn run<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    DEPTH.with(|d| d.set(d.get() + 1));
    let result = catch_unwind(AssertUnwindSafe(f));
    DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    result.map_err(|payload| {
        payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".to_owned())
    })
}
