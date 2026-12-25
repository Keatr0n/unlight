//! The scheduling of a batch, apart from the work itself: decode workers feed GPU workers,
//! which feed encode workers, and finished files take their names in photo order.
//!
//! Why it can't deadlock. A thread only ever waits for one of four things, and they are
//! ordered so that nothing waits on something that waits on it:
//!
//! 1. The gate: photo `i` pays for memory only after every earlier photo has. The waiter holds
//!    nothing but its decoded sensor data, and the photos before it are being decoded by other
//!    workers who wait for nothing earlier.
//! 2. The memory budget: served first come first served, and given back by GPU and encode
//!    workers, which hold budget while they run but never wait for anything except
//! 3. GPU memory, which only workers that are rendering hold, and rendering waits for nothing.
//! 4. Taking a file's name is not waited for at all. A staged file is parked, and whichever
//!    thread settles the next photo in line publishes everything that has become due. Encode
//!    workers are therefore never stuck behind a slow photo, and a photo that fails, is
//!    skipped or is abandoned settles with nothing so those after it still get their turn.

use crate::{
    Error,
    batch::{Event, Summary, Timings},
    memory::Cost,
    stages::{Budget, Order, Queue},
};
use std::{
    collections::BTreeMap,
    panic::{self, AssertUnwindSafe},
    path::PathBuf,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
    thread,
    time::Instant,
};

pub(crate) struct Limits {
    pub decoders: usize,
    pub gpu_workers: usize,
    pub encoders: usize,
    pub memory_budget: usize,
    pub gpu_budget: usize,
}

pub(crate) struct Decoded<Raw> {
    pub raw: Raw,
    pub cost: Cost,
    pub timings: Timings,
}

/// The work of one photo, in the stages the pipeline schedules.
pub(crate) trait Work: Sync {
    type Raw: Send;
    type Image: Send;
    /// A complete file waiting for its name. Dropping it deletes it.
    type File: Send;
    /// What a GPU worker keeps from one photo to the next.
    type Renderer;

    fn name(&self, index: usize) -> String;
    /// For a photo that is exported as itself: what the encode stage gets in place of a render.
    /// Such photos have no decode and no GPU slot.
    fn original_image(&self, index: usize) -> Option<Self::Image>;
    fn decode(&self, index: usize) -> Result<Decoded<Self::Raw>, Error>;
    fn renderer(&self) -> Self::Renderer;
    fn render(
        &self,
        renderer: &mut Self::Renderer,
        index: usize,
        raw: &Self::Raw,
        cancel: &AtomicBool,
    ) -> Result<(Self::Image, Timings, u32), Error>;
    /// Encodes the photo into a file that has no name yet.
    fn stage(&self, index: usize, image: Self::Image) -> Result<Self::File, Error>;
    fn publish(&self, index: usize, file: Self::File) -> Result<PathBuf, Error>;
}

struct Item<Raw> {
    index: usize,
    raw: Raw,
    cost: Cost,
    timings: Timings,
}

struct Rendered<Image> {
    index: usize,
    image: Image,
    output_cost: usize,
    timings: Timings,
    losses: u32,
}

struct Parked<File> {
    file: File,
    timings: Timings,
    losses: u32,
}

struct Turns<File> {
    next: usize,
    /// `None` is a photo that has nothing to publish but still counts as having had its turn.
    parked: BTreeMap<usize, Option<Parked<File>>>,
    draining: bool,
}

struct Shared<'a, W: Work> {
    work: &'a W,
    count: usize,
    cancel: &'a AtomicBool,
    events: &'a (dyn Fn(Event) + Sync),
    next_job: AtomicUsize,
    gate: Order,
    budget: Budget,
    gpu_memory: Budget,
    to_gpu: Queue<Item<W::Raw>>,
    to_encoder: Queue<Rendered<W::Image>>,
    turns: Mutex<Turns<W::File>>,
    written: AtomicUsize,
    skipped: AtomicUsize,
    failed: AtomicUsize,
    device_losses: AtomicU32,
    timings: Mutex<Timings>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_else(|| "a worker panicked".into())
}

/// A panic fails its photo instead of leaving every later photo waiting for its turn.
fn guarded<T>(work: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    panic::catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|payload| Err(Error::Internal(panic_text(payload.as_ref()))))
}

impl<W: Work> Shared<'_, W> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    fn emit(&self, event: Event) {
        (self.events)(event);
    }

    fn fail(&self, index: usize, error: &Error) {
        if matches!(error, Error::Cancelled) {
            return;
        }
        self.failed.fetch_add(1, Ordering::SeqCst);
        self.emit(Event::Failed { index, name: self.work.name(index), message: error.to_string() });
    }

    fn finished(&self, index: usize, path: Option<PathBuf>, skipped: bool, losses: u32, timings: Timings) {
        if !skipped {
            self.written.fetch_add(1, Ordering::SeqCst);
            locked(&self.timings).add(&timings);
        } else {
            self.skipped.fetch_add(1, Ordering::SeqCst);
        }
        self.emit(Event::Finished { index, path, skipped, device_losses: losses, timings });
    }

    /// Hands in a photo's result for its turn and publishes whatever is now due, in order. Only
    /// one thread publishes at a time; the others hand over and carry on.
    fn settle(&self, index: usize, parked: Option<Parked<W::File>>) {
        let mut turns = locked(&self.turns);
        turns.parked.insert(index, parked);
        if turns.draining {
            return;
        }
        turns.draining = true;
        loop {
            let next = turns.next;
            let Some(slot) = turns.parked.remove(&next) else { break };
            turns.next += 1;
            drop(turns);
            if let Some(parked) = slot {
                self.publish_one(next, parked);
            }
            turns = locked(&self.turns);
        }
        turns.draining = false;
    }

    fn publish_one(&self, index: usize, parked: Parked<W::File>) {
        let Parked { file, timings, losses } = parked;
        if self.cancelled() {
            return;
        }
        let started = Instant::now();
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
            match guarded(|| self.work.publish(index, file)) {
                Ok(path) => {
                    let timings = Timings { publish: started.elapsed(), ..timings };
                    self.finished(index, Some(path), false, losses, timings);
                }
                Err(error) if error.is_skipped() => self.finished(index, error.skipped_path(), true, losses, timings),
                Err(error) => self.fail(index, &error),
            }
        }));
        if let Err(payload) = outcome {
            self.fail(index, &Error::Internal(panic_text(payload.as_ref())));
        }
    }

    /// A photo that leaves the pipeline without a file.
    fn abandon(&self, index: usize, held: usize, error: &Error) {
        self.budget.release(held);
        self.fail(index, error);
        self.settle(index, None);
    }

    fn decode_worker(&self) {
        loop {
            let index = self.next_job.fetch_add(1, Ordering::SeqCst);
            if index >= self.count || self.cancelled() {
                return;
            }
            if let Some(image) = self.work.original_image(index) {
                self.emit(Event::Started { index, name: self.work.name(index) });
                self.gate.finish(index);
                self.to_encoder.push(Rendered { index, image, output_cost: 0, timings: Timings::default(), losses: 0 });
                continue;
            }
            let decoded = match guarded(|| self.work.decode(index)) {
                Ok(decoded) => decoded,
                Err(error) => {
                    self.fail(index, &error);
                    self.gate.finish(index);
                    self.settle(index, None);
                    continue;
                }
            };
            let paid = self.gate.wait_for_turn(index, self.cancel)
                && self.budget.acquire(decoded.cost.total(), self.cancel);
            self.gate.finish(index);
            if !paid {
                return;
            }
            let Decoded { raw, cost, timings } = decoded;
            self.to_gpu.push(Item { index, raw, cost, timings });
        }
    }

    fn gpu_worker(&self) {
        let mut renderer = self.work.renderer();
        while let Some(item) = self.to_gpu.pop() {
            let Item { index, raw, cost, timings } = item;
            if self.cancelled() {
                self.budget.release(cost.total());
                self.settle(index, None);
                continue;
            }
            self.emit(Event::Started { index, name: self.work.name(index) });
            if !self.gpu_memory.acquire(cost.gpu, self.cancel) {
                self.budget.release(cost.total());
                self.settle(index, None);
                continue;
            }
            let rendered = guarded(|| self.work.render(&mut renderer, index, &raw, self.cancel));
            self.gpu_memory.release(cost.gpu);
            drop(raw);
            match rendered {
                Ok((image, stages, losses)) => {
                    self.budget.release(cost.sensor);
                    let timings = Timings { open: stages.open, prepare: stages.prepare, tiles: stages.tiles, ..timings };
                    self.to_encoder.push(Rendered { index, image, output_cost: cost.output, timings, losses });
                }
                Err(error) => self.abandon(index, cost.total() , &error),
            }
        }
    }

    fn encode_worker(&self) {
        while let Some(rendered) = self.to_encoder.pop() {
            let Rendered { index, image, output_cost, mut timings, losses } = rendered;
            if self.cancelled() {
                self.budget.release(output_cost);
                self.settle(index, None);
                continue;
            }
            let started = Instant::now();
            let staged = guarded(|| self.work.stage(index, image));
            self.budget.release(output_cost);
            timings.encode = started.elapsed();
            match staged {
                Ok(file) => {
                    self.device_losses.fetch_add(losses, Ordering::SeqCst);
                    self.settle(index, Some(Parked { file, timings, losses }));
                }
                Err(error) if error.is_skipped() => {
                    self.finished(index, error.skipped_path(), true, losses, timings);
                    self.settle(index, None);
                }
                Err(error) => {
                    self.fail(index, &error);
                    self.settle(index, None);
                }
            }
        }
    }
}

/// Runs `count` photos through the stages and reports through `events` from whichever thread
/// has news. Returns once every photo is done, failed or abandoned after `cancel` was set.
pub(crate) fn run<W: Work>(
    work: &W,
    count: usize,
    limits: &Limits,
    cancel: &AtomicBool,
    events: &(dyn Fn(Event) + Sync),
) -> Summary {
    let started = Instant::now();
    let shared = Shared {
        work,
        count,
        cancel,
        events,
        next_job: AtomicUsize::new(0),
        gate: Order::new(),
        budget: Budget::new(limits.memory_budget),
        gpu_memory: Budget::new(limits.gpu_budget),
        to_gpu: Queue::new(),
        to_encoder: Queue::new(),
        turns: Mutex::new(Turns { next: 0, parked: BTreeMap::new(), draining: false }),
        written: AtomicUsize::new(0),
        skipped: AtomicUsize::new(0),
        failed: AtomicUsize::new(0),
        device_losses: AtomicU32::new(0),
        timings: Mutex::new(Timings::default()),
    };
    if count > 0 {
        thread::scope(|scope| {
            let decoders: Vec<_> = (0..limits.decoders.clamp(1, count))
                .map(|_| scope.spawn(|| shared.decode_worker()))
                .collect();
            let gpus: Vec<_> = (0..limits.gpu_workers.clamp(1, count))
                .map(|_| scope.spawn(|| shared.gpu_worker()))
                .collect();
            for _ in 0..limits.encoders.clamp(1, count) {
                scope.spawn(|| shared.encode_worker());
            }
            for decoder in decoders {
                let _ = decoder.join();
            }
            shared.to_gpu.close();
            for gpu in gpus {
                let _ = gpu.join();
            }
            shared.to_encoder.close();
        });
    }
    let (written, skipped, failed) = (
        shared.written.load(Ordering::SeqCst),
        shared.skipped.load(Ordering::SeqCst),
        shared.failed.load(Ordering::SeqCst),
    );
    Summary {
        written,
        skipped,
        failed,
        device_losses: shared.device_losses.load(Ordering::SeqCst),
        cancelled: cancel.load(Ordering::SeqCst) && written + skipped + failed < count,
        elapsed: started.elapsed(),
        timings: *locked(&shared.timings),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{Arc, mpsc},
        time::Duration,
    };

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Trouble {
        Fail(Step),
        Panic(Step),
        Skip(Step),
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Step {
        Decode,
        Render,
        Stage,
        Publish,
    }

    #[derive(Clone, Debug)]
    struct Plan {
        micros: [u64; 4],
        units: usize,
        trouble: Option<Trouble>,
    }

    impl Plan {
        fn quick() -> Self {
            Self { micros: [0; 4], units: 1, trouble: None }
        }
    }

    struct Token(Arc<AtomicUsize>);

    impl Drop for Token {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Stages that only sleep, fail, panic or skip as told, and record what reaches the end.
    struct Stub {
        plans: Vec<Plan>,
        published: Mutex<Vec<usize>>,
        live: Arc<AtomicUsize>,
        staged: AtomicUsize,
        /// Photo 0 waits in its render until this many files have been staged.
        hold_first_until_staged: usize,
    }

    const UNIT: usize = 100;

    impl Stub {
        fn new(plans: Vec<Plan>) -> Self {
            Self {
                plans,
                published: Mutex::new(Vec::new()),
                live: Arc::new(AtomicUsize::new(0)),
                staged: AtomicUsize::new(0),
                hold_first_until_staged: 0,
            }
        }

        fn step(&self, index: usize, step: Step) -> Result<(), Error> {
            let plan = &self.plans[index];
            thread::sleep(Duration::from_micros(plan.micros[step as usize]));
            match plan.trouble {
                Some(Trouble::Fail(at)) if at == step => Err(Error::Internal("failed".into())),
                Some(Trouble::Panic(at)) if at == step => panic::resume_unwind(Box::new("panicked")),
                Some(Trouble::Skip(at)) if at == step => {
                    Err(Error::Output(unlight_output::Error::Skipped { path: PathBuf::from("x") }))
                }
                _ => Ok(()),
            }
        }
    }

    impl Work for Stub {
        type Raw = ();
        type Image = ();
        type File = Token;
        type Renderer = ();

        fn name(&self, index: usize) -> String {
            index.to_string()
        }

        fn original_image(&self, _: usize) -> Option<()> {
            None
        }

        fn decode(&self, index: usize) -> Result<Decoded<()>, Error> {
            self.step(index, Step::Decode)?;
            let bytes = self.plans[index].units * UNIT;
            Ok(Decoded { raw: (), cost: Cost { sensor: bytes / 4, gpu: bytes, output: bytes }, timings: Timings::default() })
        }

        fn renderer(&self) {}

        fn render(&self, _: &mut (), index: usize, _: &(), _: &AtomicBool) -> Result<((), Timings, u32), Error> {
            if index == 0 {
                while self.staged.load(Ordering::SeqCst) < self.hold_first_until_staged {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            self.step(index, Step::Render)?;
            Ok(((), Timings::default(), 0))
        }

        fn stage(&self, index: usize, _: ()) -> Result<Token, Error> {
            self.step(index, Step::Stage)?;
            self.live.fetch_add(1, Ordering::SeqCst);
            self.staged.fetch_add(1, Ordering::SeqCst);
            Ok(Token(self.live.clone()))
        }

        fn publish(&self, index: usize, _file: Token) -> Result<PathBuf, Error> {
            self.step(index, Step::Publish)?;
            self.published.lock().unwrap().push(index);
            Ok(PathBuf::from(index.to_string()))
        }
    }

    #[derive(Debug, PartialEq)]
    enum Record {
        Finished(usize, bool),
        Failed(usize),
    }

    fn limits(workers: usize) -> Limits {
        Limits { decoders: workers, gpu_workers: workers, encoders: workers, memory_budget: 4 * UNIT, gpu_budget: 3 * UNIT }
    }

    /// Runs on a thread of its own so that a hang is a failure rather than a stuck test run.
    fn run_watched(stub: &Arc<Stub>, limits: Limits, cancel: &Arc<AtomicBool>) -> (Summary, Vec<Record>) {
        let (sender, receiver) = mpsc::channel();
        let (stub, cancel) = (stub.clone(), cancel.clone());
        thread::spawn(move || {
            let records = Mutex::new(Vec::new());
            let summary = run(&*stub, stub.plans.len(), &limits, &cancel, &|event| match event {
                Event::Finished { index, skipped, .. } => records.lock().unwrap().push(Record::Finished(index, !skipped)),
                Event::Failed { index, .. } => records.lock().unwrap().push(Record::Failed(index)),
                Event::Started { .. } => {}
            });
            let _ = sender.send((summary, records.into_inner().unwrap()));
        });
        receiver.recv_timeout(Duration::from_secs(30)).expect("the pipeline hung")
    }

    fn verify(stub: &Stub, summary: &Summary, records: &[Record], cancelled: bool) {
        let count = stub.plans.len();
        let mut ended = vec![0; count];
        for record in records {
            let (Record::Finished(index, _) | Record::Failed(index)) = record;
            ended[*index] += 1;
        }
        assert!(ended.iter().all(|&times| times <= 1), "a photo ended twice: {ended:?}");
        if !cancelled {
            assert!(ended.iter().all(|&times| times == 1), "a photo never ended: {ended:?}");
        }
        let published = stub.published.lock().unwrap().clone();
        assert!(published.windows(2).all(|pair| pair[0] < pair[1]), "published out of order: {published:?}");
        assert_eq!(stub.live.load(Ordering::SeqCst), 0, "a staged file was left behind");
        let wrote = records.iter().filter(|record| matches!(record, Record::Finished(_, true))).count();
        let skipped = records.iter().filter(|record| matches!(record, Record::Finished(_, false))).count();
        assert_eq!((summary.written, summary.skipped), (wrote, skipped));
        assert_eq!(summary.failed, records.len() - wrote - skipped);
        if !cancelled {
            assert_eq!(published.len(), wrote);
        }
    }

    #[test]
    fn a_slow_first_photo_does_not_strand_the_encoders_behind_it() {
        let mut stub = Stub::new(vec![Plan::quick(); 8]);
        stub.hold_first_until_staged = 2;
        let stub = Arc::new(stub);
        let limits = Limits { decoders: 2, gpu_workers: 2, encoders: 2, memory_budget: 1 << 20, gpu_budget: 1 << 20 };
        let (summary, records) = run_watched(&stub, limits, &Arc::new(AtomicBool::new(false)));
        assert_eq!(summary.written, 8);
        verify(&stub, &summary, &records, false);
        assert_eq!(*stub.published.lock().unwrap(), (0..8).collect::<Vec<_>>());
    }

    #[test]
    fn a_failed_skipped_or_panicking_photo_still_lets_the_rest_through() {
        for step in [Step::Decode, Step::Render, Step::Stage, Step::Publish] {
            for trouble in [Trouble::Fail(step), Trouble::Panic(step), Trouble::Skip(step)] {
                let mut plans = vec![Plan::quick(); 6];
                plans[2].trouble = Some(trouble);
                let stub = Arc::new(Stub::new(plans));
                let (summary, records) = run_watched(&stub, limits(2), &Arc::new(AtomicBool::new(false)));
                verify(&stub, &summary, &records, false);
                assert_eq!(summary.written + summary.skipped + summary.failed, 6, "{trouble:?}");
                let expected = if matches!(trouble, Trouble::Skip(Step::Stage | Step::Publish)) { (5, 1, 0) } else { (5, 0, 1) };
                assert_eq!((summary.written, summary.skipped, summary.failed), expected, "{trouble:?}");
            }
        }
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, bound: u64) -> u64 {
            self.next() % bound
        }
    }

    fn random_plan(rng: &mut Rng) -> Plan {
        let trouble = (rng.below(100) < 15).then(|| {
            let step = [Step::Decode, Step::Render, Step::Stage, Step::Publish][rng.below(4) as usize];
            match rng.below(3) {
                0 => Trouble::Fail(step),
                1 => Trouble::Panic(step),
                _ => Trouble::Skip(step),
            }
        });
        Plan { micros: std::array::from_fn(|_| rng.below(300)), units: rng.below(7) as usize, trouble }
    }

    #[test]
    fn thousands_of_random_schedules_end_every_photo_once_and_in_order() {
        for run_number in 0..2000u64 {
            let mut rng = Rng(run_number * 7919 + 1);
            let count = 1 + rng.below(24) as usize;
            let stub = Arc::new(Stub::new((0..count).map(|_| random_plan(&mut rng)).collect()));
            let workers = |rng: &mut Rng| 1 + rng.below(6) as usize;
            let limits = Limits {
                decoders: workers(&mut rng),
                gpu_workers: workers(&mut rng),
                encoders: workers(&mut rng),
                memory_budget: UNIT * (1 + rng.below(8) as usize),
                gpu_budget: UNIT * (1 + rng.below(4) as usize),
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let cancelling = rng.below(4) == 0;
            if cancelling {
                let (cancel, delay) = (cancel.clone(), rng.below(3000));
                thread::spawn(move || {
                    thread::sleep(Duration::from_micros(delay));
                    cancel.store(true, Ordering::SeqCst);
                });
            }
            let (summary, records) = run_watched(&stub, limits, &cancel);
            verify(&stub, &summary, &records, cancelling);
        }
    }
}
