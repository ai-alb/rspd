//! How long the reading of the open page took and on what (user s161c), for the preview's label.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use crate::export::ocr;

/// `None` = no reading was started here (the words came from the store). Else when it began, and the finished label.
#[derive(Clone, Default)]
pub struct Clock(Arc<Mutex<Option<(Instant, Option<String>)>>>);

impl Clock {
    fn get(&self) -> MutexGuard<'_, Option<(Instant, Option<String>)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn start(&self) {
        *self.get() = Some((Instant::now(), None));
    }

    pub fn stop(&self) {
        if let Some((began, end)) = self.get().as_mut() {
            *end = Some(format!(" \u{b7} {} \u{b7} {}", ocr::took(began.elapsed()), ocr::backend()));
        }
    }

    /// ` · 2.4 s · GPU`: so far while it runs, else the final figure; empty when nothing was timed.
    pub fn label(&self) -> String {
        match &*self.get() {
            None => String::new(),
            Some((_, Some(end))) => end.clone(),
            Some((began, None)) => format!(" \u{b7} {} \u{b7} {}", ocr::took(began.elapsed()), ocr::backend()),
        }
    }
}
