use crate::error::{Error, Result};
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

type Abort = Box<dyn FnOnce() + Send>;

/// Shared between a job and whoever may want it stopped. Cloning gives another handle on the
/// same flag.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<Shared>);

#[derive(Default)]
struct Shared {
    cancelled: AtomicBool,
    next_hook: AtomicU64,
    /// One per run in flight, since parallel runs each need stopping.
    aborts: Mutex<Vec<(u64, Abort)>>,
}

/// Names a hook set by `arm`, so a run removes only its own.
#[derive(Clone, Copy)]
pub(crate) struct Hook(u64);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        for (_, abort) in self.take_aborts() {
            abort();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Runs `abort` if cancellation arrives before `disarm`, so work that can't poll the flag
    /// can still be stopped part way through.
    pub(crate) fn arm(&self, abort: impl FnOnce() + Send + 'static) -> Hook {
        let id = self.0.next_hook.fetch_add(1, Ordering::Relaxed);
        self.0
            .aborts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((id, Box::new(abort)));
        // The flag may have been set before the hook was in place.
        if self.is_cancelled() {
            self.cancel();
        }
        Hook(id)
    }

    pub(crate) fn disarm(&self, hook: Hook) {
        self.0
            .aborts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(id, _)| *id != hook.0);
    }

    fn take_aborts(&self) -> Vec<(u64, Abort)> {
        std::mem::take(&mut *self.0.aborts.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    fn counting_abort(token: &CancelToken) -> (Arc<AtomicU32>, Hook) {
        let count = Arc::new(AtomicU32::new(0));
        let seen = Arc::clone(&count);
        let hook = token.arm(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        });
        (count, hook)
    }

    #[test]
    fn cancelling_runs_the_abort_once() {
        let token = CancelToken::new();
        let (count, _) = counting_abort(&token);
        token.cancel();
        token.cancel();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(matches!(token.check(), Err(Error::Cancelled)));
    }

    #[test]
    fn arming_after_cancellation_aborts_at_once() {
        let token = CancelToken::new();
        token.cancel();
        assert_eq!(counting_abort(&token).0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_disarmed_abort_never_runs() {
        let token = CancelToken::new();
        let (count, hook) = counting_abort(&token);
        token.disarm(hook);
        token.cancel();
        assert_eq!(count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn every_run_in_flight_is_stopped_and_disarming_one_leaves_the_others() {
        let token = CancelToken::new();
        let ((first, first_hook), (second, _)) = (counting_abort(&token), counting_abort(&token));
        token.disarm(first_hook);
        token.cancel();
        assert_eq!(first.load(Ordering::SeqCst), 0);
        assert_eq!(second.load(Ordering::SeqCst), 1);
    }
}
