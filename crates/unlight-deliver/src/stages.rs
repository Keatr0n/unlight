//! The hand-offs between pipeline stages.

use std::{
    collections::VecDeque,
    sync::{
        Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// How often a thread that is waiting looks at the cancel flag.
const CANCEL_POLL: Duration = Duration::from_millis(25);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// An unbounded queue for any number of producers and consumers. What bounds it is the
/// `Budget` the items were paid from.
pub(crate) struct Queue<T> {
    items: Mutex<(VecDeque<T>, bool)>,
    ready: Condvar,
}

impl<T> Queue<T> {
    pub fn new() -> Self {
        Self { items: Mutex::new((VecDeque::new(), false)), ready: Condvar::new() }
    }

    pub fn push(&self, item: T) {
        locked(&self.items).0.push_back(item);
        self.ready.notify_one();
    }

    /// No more items will come: consumers drain what is there and then stop.
    pub fn close(&self) {
        locked(&self.items).1 = true;
        self.ready.notify_all();
    }

    pub fn pop(&self) -> Option<T> {
        let mut guard = locked(&self.items);
        loop {
            if let Some(item) = guard.0.pop_front() {
                return Some(item);
            }
            if guard.1 {
                return None;
            }
            guard = self.ready.wait(guard).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

/// Memory in flight, in bytes. A photo bigger than the whole budget still runs, alone.
///
/// Waiters are served strictly in the order they asked, so a big photo can't be starved by
/// small ones that happen to fit while it waits.
pub(crate) struct Budget {
    limit: usize,
    state: Mutex<BudgetState>,
    changed: Condvar,
}

#[derive(Default)]
struct BudgetState {
    used: usize,
    next_ticket: u64,
    serving: u64,
    /// Tickets whose holders gave up waiting. They are skipped when their turn comes.
    abandoned: Vec<u64>,
}

impl BudgetState {
    fn skip_abandoned(&mut self) {
        while let Some(at) = self.abandoned.iter().position(|&ticket| ticket == self.serving) {
            self.abandoned.swap_remove(at);
            self.serving += 1;
        }
    }
}

impl Budget {
    pub fn new(limit: usize) -> Self {
        Self { limit, state: Mutex::new(BudgetState::default()), changed: Condvar::new() }
    }

    /// Blocks until it is this caller's turn and `bytes` fit. Returns false if the export was
    /// cancelled while waiting.
    pub fn acquire(&self, bytes: usize, cancel: &AtomicBool) -> bool {
        let mut state = locked(&self.state);
        let ticket = state.next_ticket;
        state.next_ticket += 1;
        loop {
            let fits = state.used == 0 || state.used + bytes <= self.limit;
            if state.serving == ticket && fits {
                break;
            }
            if cancel.load(Ordering::SeqCst) {
                state.abandoned.push(ticket);
                state.skip_abandoned();
                self.changed.notify_all();
                return false;
            }
            state = self
                .changed
                .wait_timeout(state, CANCEL_POLL)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        state.used += bytes;
        state.serving += 1;
        state.skip_abandoned();
        self.changed.notify_all();
        true
    }

    pub fn release(&self, bytes: usize) {
        let mut state = locked(&self.state);
        state.used = state.used.saturating_sub(bytes);
        self.changed.notify_all();
    }

    #[cfg(test)]
    pub fn used(&self) -> usize {
        locked(&self.state).used
    }
}

/// Lets threads that work on photos in any order do one step in photo order.
///
/// Every photo has to be `finish`ed exactly once, including those that fail, or the ones
/// after it never get their turn.
pub(crate) struct Order {
    state: Mutex<OrderState>,
    changed: Condvar,
}

struct OrderState {
    next: usize,
    done: Vec<usize>,
}

impl Order {
    pub fn new() -> Self {
        Self { state: Mutex::new(OrderState { next: 0, done: Vec::new() }), changed: Condvar::new() }
    }

    /// Blocks until every photo before `index` is finished. Returns false if the export was
    /// cancelled while waiting.
    pub fn wait_for_turn(&self, index: usize, cancel: &AtomicBool) -> bool {
        let mut state = locked(&self.state);
        while state.next != index {
            if cancel.load(Ordering::SeqCst) {
                return false;
            }
            state = self
                .changed
                .wait_timeout(state, CANCEL_POLL)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        true
    }

    pub fn finish(&self, index: usize) {
        let mut state = locked(&self.state);
        state.done.push(index);
        while let Some(position) = state.done.iter().position(|&done| done == state.next) {
            state.done.swap_remove(position);
            state.next += 1;
        }
        self.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn a_queue_hands_out_everything_then_stops() {
        let queue = Queue::new();
        queue.push(1);
        queue.push(2);
        queue.close();
        assert_eq!([queue.pop(), queue.pop(), queue.pop()], [Some(1), Some(2), None]);
    }

    #[test]
    fn the_budget_lets_an_oversized_item_through_alone() {
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(100);
        assert!(budget.acquire(500, &cancel));
        assert_eq!(budget.used(), 500);
        budget.release(500);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn the_budget_blocks_until_space_is_released() {
        let cancel = Arc::new(AtomicBool::new(false));
        let budget = Arc::new(Budget::new(100));
        assert!(budget.acquire(80, &cancel));
        let waiter = {
            let (budget, cancel) = (budget.clone(), cancel.clone());
            thread::spawn(move || budget.acquire(50, &cancel))
        };
        thread::sleep(Duration::from_millis(100));
        assert_eq!(budget.used(), 80);
        budget.release(80);
        assert!(waiter.join().unwrap());
        assert_eq!(budget.used(), 50);
    }

    #[test]
    fn a_big_request_is_not_overtaken_by_small_ones() {
        let cancel = Arc::new(AtomicBool::new(false));
        let budget = Arc::new(Budget::new(100));
        assert!(budget.acquire(30, &cancel));
        let order = Arc::new(Mutex::new(Vec::new()));
        let spawn = |name: &'static str, bytes: usize| {
            let (budget, cancel, order) = (budget.clone(), cancel.clone(), order.clone());
            thread::spawn(move || {
                assert!(budget.acquire(bytes, &cancel));
                order.lock().unwrap().push(name);
                budget.release(bytes);
            })
        };
        let big = spawn("big", 90);
        thread::sleep(Duration::from_millis(60));
        // Too big to fit beside the big one, so it can only run after it.
        let small = spawn("small", 20);
        thread::sleep(Duration::from_millis(60));
        assert!(order.lock().unwrap().is_empty(), "the small one jumped the queue");
        budget.release(30);
        big.join().unwrap();
        small.join().unwrap();
        assert_eq!(*order.lock().unwrap(), ["big", "small"]);
    }

    #[test]
    fn a_waiter_that_gives_up_does_not_block_those_behind_it() {
        let budget = Arc::new(Budget::new(100));
        let never = AtomicBool::new(false);
        assert!(budget.acquire(100, &never));
        let cancelled = Arc::new(AtomicBool::new(false));
        let quitter = {
            let (budget, cancelled) = (budget.clone(), cancelled.clone());
            thread::spawn(move || budget.acquire(50, &cancelled))
        };
        thread::sleep(Duration::from_millis(50));
        let patient = {
            let budget = budget.clone();
            thread::spawn(move || budget.acquire(50, &AtomicBool::new(false)))
        };
        thread::sleep(Duration::from_millis(50));
        cancelled.store(true, Ordering::SeqCst);
        assert!(!quitter.join().unwrap());
        budget.release(100);
        assert!(patient.join().unwrap());
    }

    #[test]
    fn a_cancelled_wait_gives_up() {
        let cancel = AtomicBool::new(true);
        let budget = Budget::new(100);
        assert!(budget.acquire(80, &cancel));
        assert!(!budget.acquire(80, &cancel));
    }

    #[test]
    fn turns_come_in_photo_order_whatever_the_finishing_order() {
        let order = Arc::new(Order::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let log = Arc::new(Mutex::new(Vec::new()));
        let threads: Vec<_> = (0..6usize)
            .rev()
            .map(|index| {
                let (order, cancel, log) = (order.clone(), cancel.clone(), log.clone());
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(index as u64 % 3 * 10));
                    assert!(order.wait_for_turn(index, &cancel));
                    log.lock().unwrap().push(index);
                    order.finish(index);
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(*log.lock().unwrap(), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn a_failed_photo_still_passes_the_turn_on() {
        let order = Order::new();
        let cancel = AtomicBool::new(false);
        order.finish(1);
        order.finish(0);
        assert!(order.wait_for_turn(2, &cancel));
    }
}
