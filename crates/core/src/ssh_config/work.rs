//! What keeps a config from taking the computer: a budget of steps, and the user closing the
//! dialog.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::read::{Limit, MAX_STEPS, ReadError};

/// Stops a [`super::read`] or [`super::plan`] that runs on another thread.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// The steps left. Once stopped, what was computed is worthless: [`Work::check`] before it is
/// used.
pub(super) struct Work {
    cancel: Cancel,
    left: Cell<u64>,
}

impl Work {
    pub(super) fn new(cancel: &Cancel) -> Self {
        Self {
            cancel: cancel.clone(),
            left: Cell::new(MAX_STEPS),
        }
    }

    /// `false` when the work must stop.
    pub(super) fn spend(&self, steps: usize) -> bool {
        self.left.set(self.left.get().saturating_sub(steps as u64));
        self.left.get() > 0 && !self.cancel.is_cancelled()
    }

    pub(super) fn check(&self) -> Result<(), ReadError> {
        if self.cancel.is_cancelled() {
            Err(ReadError::Cancelled)
        } else if self.left.get() == 0 {
            Err(ReadError::TooLarge(Limit::Steps))
        } else {
            Ok(())
        }
    }
}
