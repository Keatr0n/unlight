//! Decoded raws kept in memory, so going back to a photo or opening one a neighbour already
//! warmed skips the slow part: LibRaw's unpack is single-threaded and takes most of a second
//! on a big sensor, while uploading what it produced takes a tenth of that.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::SystemTime,
};
use unlight_raw::RawImage;

/// Enough for a handful of 60 MP frames either side of the one being edited.
pub const RAW_CACHE_BYTES: usize = 1 << 30;

/// What tells a cached decode from one of a file that has changed since.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    pub fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Self { len: meta.len(), modified: meta.modified().ok() })
    }
}

struct Entry {
    path: PathBuf,
    stamp: Stamp,
    bytes: usize,
    raw: Arc<RawImage>,
}

/// Least recently used first, bounded by the bytes of sensor data it holds.
pub struct RawCache {
    entries: VecDeque<Entry>,
    bytes: usize,
    limit: usize,
}

fn size_of(raw: &RawImage) -> usize {
    raw.samples.len() * std::mem::size_of::<u16>()
}

impl RawCache {
    pub fn new(limit: usize) -> Self {
        Self { entries: VecDeque::new(), bytes: 0, limit }
    }

    pub fn get(&mut self, path: &Path, stamp: Stamp) -> Option<Arc<RawImage>> {
        let index = self.entries.iter().position(|entry| entry.path == path)?;
        let mut entry = self.entries.remove(index)?;
        self.bytes -= entry.bytes;
        if entry.stamp != stamp {
            return None;
        }
        let raw = entry.raw.clone();
        entry.bytes = size_of(&raw);
        self.bytes += entry.bytes;
        self.entries.push_back(entry);
        Some(raw)
    }

    pub fn contains(&self, path: &Path, stamp: Stamp) -> bool {
        self.entries.iter().any(|entry| entry.path == path && entry.stamp == stamp)
    }

    /// Keeps `raw` as the most recent entry. One too big for the whole cache is not kept.
    pub fn insert(&mut self, path: PathBuf, stamp: Stamp, raw: Arc<RawImage>) {
        if let Some(index) = self.entries.iter().position(|entry| entry.path == path)
            && let Some(old) = self.entries.remove(index)
        {
            self.bytes -= old.bytes;
        }
        let bytes = size_of(&raw);
        if bytes > self.limit {
            return;
        }
        self.bytes += bytes;
        self.entries.push_back(Entry { path, stamp, bytes, raw });
        while self.bytes > self.limit {
            match self.entries.pop_front() {
                Some(evicted) => self.bytes -= evicted.bytes,
                None => break,
            }
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// One decode of one file that other callers can wait on.
#[derive(Default)]
struct Flight {
    state: Mutex<FlightState>,
    done: Condvar,
}

#[derive(Default)]
struct FlightState {
    finished: bool,
    result: Option<Arc<RawImage>>,
}

/// Marks a flight finished when the leader leaves, even by panic, so no waiter hangs.
struct Leader<'a> {
    store: &'a RawStore,
    path: &'a Path,
    flight: Arc<Flight>,
}

impl Drop for Leader<'_> {
    fn drop(&mut self) {
        self.store.flights.lock().unwrap_or_else(PoisonError::into_inner).remove(self.path);
        self.flight.state.lock().unwrap_or_else(PoisonError::into_inner).finished = true;
        self.flight.done.notify_all();
    }
}

/// The cache plus single-flight decoding: when two callers want the same file, the second
/// waits for the first's result instead of unpacking it again, which is what happens when
/// the user steps onto a photo a neighbour warm-up is still decoding.
pub struct RawStore {
    cache: Mutex<RawCache>,
    flights: Mutex<HashMap<PathBuf, Arc<Flight>>>,
    decodes: AtomicUsize,
}

impl RawStore {
    pub fn new(limit: usize) -> Self {
        Self {
            cache: Mutex::new(RawCache::new(limit)),
            flights: Mutex::new(HashMap::new()),
            decodes: AtomicUsize::new(0),
        }
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, RawCache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_cached(&self, path: &Path) -> bool {
        Stamp::of(path).is_some_and(|stamp| self.cache().contains(path, stamp))
    }

    /// How many times `load` has actually run.
    pub fn decodes(&self) -> usize {
        self.decodes.load(Ordering::SeqCst)
    }

    /// The cached decode, a running decode's result, or a fresh decode by `load`. A failed
    /// or panicking leader leaves its waiters to try for themselves.
    pub fn get_or_decode<E>(
        &self,
        path: &Path,
        load: impl Fn(&Path) -> Result<RawImage, E>,
    ) -> Result<Arc<RawImage>, E> {
        loop {
            let stamp = Stamp::of(path);
            if let Some(raw) = stamp.and_then(|stamp| self.cache().get(path, stamp)) {
                return Ok(raw);
            }
            let (flight, leading) = {
                let mut flights = self.flights.lock().unwrap_or_else(PoisonError::into_inner);
                match flights.get(path) {
                    Some(flight) => (flight.clone(), false),
                    None => {
                        let flight = Arc::new(Flight::default());
                        flights.insert(path.to_path_buf(), flight.clone());
                        (flight, true)
                    }
                }
            };
            if !leading {
                let mut state = flight.state.lock().unwrap_or_else(PoisonError::into_inner);
                while !state.finished {
                    state = flight.done.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
                match &state.result {
                    Some(raw) => return Ok(raw.clone()),
                    None => continue,
                }
            }
            let _leader = Leader { store: self, path, flight: flight.clone() };
            self.decodes.fetch_add(1, Ordering::SeqCst);
            let raw = Arc::new(load(path)?);
            if let Some(stamp) = stamp {
                self.cache().insert(path.to_path_buf(), stamp, raw.clone());
            }
            flight.state.lock().unwrap_or_else(PoisonError::into_inner).result = Some(raw.clone());
            return Ok(raw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unlight_raw::{Cfa, ColorData, Metadata, Opcodes};

    fn raw(samples: usize) -> Arc<RawImage> {
        Arc::new(RawImage {
            width: samples as u32,
            height: 1,
            samples: vec![0; samples],
            cfa: Cfa::FULL_COLOUR,
            black: [[0.0; 6]; 6],
            white: 1.0,
            color: ColorData {
                xyz_to_camera: [[0.0; 3]; 3],
                as_shot_multipliers: [1.0; 3],
                daylight_multipliers: [1.0; 3],
                baseline_exposure: 0.0,
                dng: None,
            },
            opcodes: Opcodes::default(),
            metadata: Metadata::default(),
            embedded_lens: None,
        })
    }

    fn stamp(len: u64) -> Stamp {
        Stamp { len, modified: None }
    }

    #[test]
    fn the_least_recently_used_raw_goes_first_when_the_cache_is_full() {
        let mut cache = RawCache::new(400);
        cache.insert("a".into(), stamp(1), raw(100));
        cache.insert("b".into(), stamp(1), raw(100));
        assert!(cache.get(Path::new("a"), stamp(1)).is_some());
        cache.insert("c".into(), stamp(1), raw(100));
        assert!(!cache.contains(Path::new("b"), stamp(1)));
        assert!(cache.contains(Path::new("a"), stamp(1)));
        assert!(cache.contains(Path::new("c"), stamp(1)));
        assert_eq!(cache.bytes(), 400);
    }

    fn real_file() -> tempfile::NamedTempFile {
        tempfile::NamedTempFile::new().expect("temp file")
    }

    #[test]
    fn two_callers_for_one_file_decode_it_once() {
        let file = real_file();
        let store = Arc::new(RawStore::new(1 << 20));
        let started = Arc::new(std::sync::Barrier::new(2));
        let release = Arc::new(std::sync::Barrier::new(2));
        let leader = {
            let (store, path, started, release) = (store.clone(), file.path().to_path_buf(), started.clone(), release.clone());
            std::thread::spawn(move || {
                store.get_or_decode(&path, |_| {
                    started.wait();
                    release.wait();
                    Ok::<_, ()>((*raw(10)).clone())
                })
            })
        };
        started.wait();
        let waiter = {
            let (store, path) = (store.clone(), file.path().to_path_buf());
            std::thread::spawn(move || store.get_or_decode(&path, |_| Ok::<_, ()>((*raw(10)).clone())))
        };
        std::thread::sleep(std::time::Duration::from_millis(50));
        release.wait();
        let first = leader.join().expect("leader").expect("decoded");
        let second = waiter.join().expect("waiter").expect("decoded");
        assert_eq!(store.decodes(), 1);
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn a_failed_decode_does_not_strand_a_waiter() {
        let file = real_file();
        let store = RawStore::new(1 << 20);
        assert_eq!(store.get_or_decode(file.path(), |_| Err::<RawImage, _>("bad")).err(), Some("bad"));
        assert!(store.get_or_decode(file.path(), |_| Ok::<_, &str>((*raw(4)).clone())).is_ok());
        assert_eq!(store.decodes(), 2);
    }

    #[test]
    fn a_panicking_decode_releases_its_flight() {
        let file = real_file();
        let store = Arc::new(RawStore::new(1 << 20));
        let crashed = {
            let (store, path) = (store.clone(), file.path().to_path_buf());
            std::thread::spawn(move || store.get_or_decode(&path, |_| -> Result<RawImage, ()> { panic!("decoder died") }))
                .join()
        };
        assert!(crashed.is_err());
        assert!(store.get_or_decode(file.path(), |_| Ok::<_, ()>((*raw(4)).clone())).is_ok());
    }

    #[test]
    fn a_changed_file_is_not_served_from_the_cache() {
        let mut cache = RawCache::new(1000);
        cache.insert("a".into(), stamp(1), raw(10));
        assert!(cache.get(Path::new("a"), stamp(2)).is_none());
        assert!(cache.is_empty());
        assert_eq!(cache.bytes(), 0);
    }

    #[test]
    fn a_raw_bigger_than_the_cache_is_not_kept() {
        let mut cache = RawCache::new(100);
        cache.insert("big".into(), stamp(1), raw(100));
        assert!(cache.is_empty());
    }

    #[test]
    fn inserting_a_path_again_replaces_it_without_double_counting() {
        let mut cache = RawCache::new(1000);
        cache.insert("a".into(), stamp(1), raw(100));
        cache.insert("a".into(), stamp(2), raw(50));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.bytes(), 100);
    }
}
