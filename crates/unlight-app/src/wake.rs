//! A way for background work to ask the window to redraw, which can be pointed at the window
//! after the work's owner has been built.

use std::sync::{Arc, PoisonError, RwLock};

type Callback = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Default)]
pub struct Wake(Arc<RwLock<Option<Callback>>>);

impl Wake {
    pub fn set(&self, callback: Callback) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Some(callback);
    }

    pub fn is_set(&self) -> bool {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Does nothing until a callback has been set.
    pub fn wake(&self) {
        let callback = self
            .0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(callback) = callback {
            callback();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn waking_before_there_is_a_window_is_harmless_and_afterwards_reaches_it() {
        let wake = Wake::default();
        wake.wake();
        let count = Arc::new(AtomicU32::new(0));
        let seen = Arc::clone(&count);
        wake.clone().set(Arc::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }));
        wake.wake();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(wake.is_set());
    }
}
