//! Bounded, local-only diagnostics. No text fields or caller-provided paths enter the queue.
mod storage;
#[cfg(test)]
mod tests;

use serde_json::{Value, json};
use std::{
    collections::{HashMap, hash_map::Entry},
    path::PathBuf,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use storage::Storage;

const CAPACITY: usize = 256;
const WINDOW: Duration = Duration::from_secs(5);

fn allowed(area: &str, code: &str) -> bool {
    if matches!(area, "mail" | "press" | "files") && matches!(code, "ready" | "attention") {
        return true;
    }
    if area == "rig" && matches!(code, "fleet" | "inbox" | "work") {
        return true;
    }
    matches!(
        area,
        "app"
            | "ui"
            | "session"
            | "local"
            | "ssh"
            | "iroh"
            | "paired"
            | "rig"
            | "trace"
            | "voice"
            | "ade"
            | "files"
            | "git"
            | "terminal"
            | "model"
            | "draft"
            | "decision"
            | "surface"
            | "queue"
            | "tool"
            | "host"
            | "settings"
            | "search"
    ) && matches!(
        code,
        "open"
            | "close"
            | "start"
            | "stop"
            | "connect"
            | "connected"
            | "offline"
            | "disconnect"
            | "reconnect"
            | "attach"
            | "detach"
            | "send"
            | "receive"
            | "select"
            | "accept"
            | "revoke"
            | "blocked"
            | "cancel"
            | "update"
            | "refresh"
            | "slow"
            | "failed"
            | "ready"
            | "error"
            | "timeout"
            | "transcribe"
            | "unconfirmed"
            | "restore"
            | "denied"
            | "save"
            | "success"
            | "read_only"
            | "crash"
            | "stale"
            | "play"
            | "action"
            | "unavailable"
            | "grant"
            | "change"
    )
}

#[derive(serde::Serialize)]
struct Event {
    version: &'static str,
    ts_ms: u64,
    area: &'static str,
    code: &'static str,
    latency_ms: Option<u64>,
    count: u64,
    samples: u64,
}

enum Work {
    Event(u64, Event),
    SetEnabled(bool),
    Clear,
}

#[derive(Default)]
struct Stats {
    enabled: AtomicBool,
    busy: AtomicBool,
    error: AtomicBool,
    pending: AtomicUsize,
    generation: AtomicU64,
    dropped: AtomicU64,
    suppressed: AtomicU64,
}

#[derive(Default)]
struct Inner {
    stats: Arc<Stats>,
    storage: Option<Arc<Storage>>,
    sender: Option<SyncSender<Work>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Disconnect first so the worker drains queued records and its final burst.
        drop(self.sender.take());
        if let Some(worker) = self.worker.take()
            && worker.thread().id() != thread::current().id()
        {
            let _ = worker.join();
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Diagnostics(Arc<Inner>);

pub(crate) struct WeakDiagnostics(Weak<Inner>);

impl WeakDiagnostics {
    pub(crate) fn upgrade(&self) -> Option<Diagnostics> {
        self.0.upgrade().map(Diagnostics)
    }
}

impl Diagnostics {
    pub(crate) fn disabled() -> Self {
        Self::default()
    }

    pub(crate) fn new(profile: PathBuf) -> Self {
        Self::start(profile).unwrap_or_else(|_| {
            let log = Self::disabled();
            log.0.stats.error.store(true, SeqCst);
            log
        })
    }

    fn start(profile: PathBuf) -> anyhow::Result<Self> {
        let storage = Arc::new(Storage::open(profile)?);
        let stats = Arc::new(Stats::default());
        stats.enabled.store(storage.enabled()?, SeqCst);
        // Events cannot occupy the final slot reserved for a single outstanding control.
        let (sender, receiver) = mpsc::sync_channel(CAPACITY + 1);
        let (sink, counters) = (storage.clone(), stats.clone());
        let worker = thread::Builder::new()
            .name("local-diagnostics".into())
            .spawn(move || run(receiver, &sink, &counters))?;
        Ok(Self(Arc::new(Inner {
            stats,
            storage: Some(storage),
            sender: Some(sender),
            worker: Some(worker),
        })))
    }

    pub(crate) fn downgrade(&self) -> WeakDiagnostics {
        WeakDiagnostics(Arc::downgrade(&self.0))
    }

    pub(crate) fn enabled(&self) -> bool {
        self.0.stats.enabled.load(SeqCst)
    }

    pub(crate) fn ready(&self) -> bool {
        self.0.worker.as_ref().is_some_and(|w| !w.is_finished())
    }

    pub(crate) fn busy(&self) -> bool {
        self.0.stats.busy.load(SeqCst) && self.ready()
    }

    pub(crate) fn directory(&self) -> Option<PathBuf> {
        self.0.storage.as_ref()?.directory()
    }

    pub(crate) fn status(&self) -> Value {
        let stats = &self.0.stats;
        // If the control finished, read its counters and flag after the completion fence.
        let busy = self.busy();
        let ready = self.ready();
        json!({
            "enabled":self.enabled(), "ready":ready, "busy":busy,
            "dropped":stats.dropped.load(SeqCst), "suppressed":stats.suppressed.load(SeqCst),
            "error": stats.error.load(SeqCst) || (self.0.worker.is_some() && !ready),
        })
    }

    pub(crate) fn set_enabled(&self, enabled: bool) -> bool {
        self.control(Work::SetEnabled(enabled))
    }

    pub(crate) fn clear(&self) -> bool {
        self.control(Work::Clear)
    }

    fn control(&self, message: Work) -> bool {
        let stats = &self.0.stats;
        let Some(sender) = &self.0.sender else {
            return false;
        };
        if stats.busy.swap(true, SeqCst) {
            return false;
        }
        // Clear invalidates the queued samples. Pausing must drain them first.
        if matches!(message, Work::Clear) {
            stats.generation.fetch_add(1, SeqCst);
        }
        if sender.try_send(message).is_err() {
            stats.error.store(true, SeqCst);
            stats.busy.store(false, SeqCst);
            return false;
        }
        true
    }

    /// No file I/O or dynamic strings on the event producer, including the panic hook.
    pub(crate) fn event(
        &self,
        area: &'static str,
        code: &'static str,
        latency_ms: Option<u64>,
        count: u64,
    ) {
        let stats = &self.0.stats;
        let generation = stats.generation.load(SeqCst);
        if !self.enabled() || stats.busy.load(SeqCst) || !allowed(area, code) {
            return;
        }
        let Some(sender) = &self.0.sender else { return };
        if stats
            .pending
            .try_update(SeqCst, SeqCst, |n| (n < CAPACITY).then_some(n + 1))
            .is_err()
        {
            stats.dropped.fetch_add(1, SeqCst);
            return;
        }
        let event = Event {
            version: env!("CARGO_PKG_VERSION"),
            ts_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64),
            area,
            code,
            latency_ms: latency_ms.map(|n| n.min(3_600_000)),
            count: count.min(1_000_000),
            samples: 1,
        };
        if sender.try_send(Work::Event(generation, event)).is_err() {
            stats.pending.fetch_sub(1, SeqCst);
            stats.dropped.fetch_add(1, SeqCst);
        }
    }
}

type Bursts = HashMap<(&'static str, &'static str), Option<Event>>;

fn write(storage: &Storage, stats: &Stats, event: &Event) {
    if storage.write(event).is_err() {
        stats.error.store(true, SeqCst);
        stats.dropped.fetch_add(event.samples, SeqCst);
    }
}

fn flush(storage: &Storage, stats: &Stats, bursts: &mut Bursts) {
    for (_, event) in bursts.drain() {
        if let Some(event) = event {
            write(storage, stats, &event);
        }
    }
}

fn run(rx: Receiver<Work>, storage: &Storage, stats: &Stats) {
    let mut bursts = Bursts::new();
    let mut start = Instant::now();
    loop {
        let message = if bursts.is_empty() {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else if start.elapsed() >= WINDOW {
            Err(RecvTimeoutError::Timeout)
        } else {
            rx.recv_timeout(WINDOW.saturating_sub(start.elapsed()))
        };
        match message {
            Ok(Work::Event(generation, event)) => {
                if generation == stats.generation.load(SeqCst) && stats.enabled.load(SeqCst) {
                    if bursts.is_empty() {
                        start = Instant::now();
                    }
                    match bursts.entry((event.area, event.code)) {
                        Entry::Vacant(slot) => {
                            write(storage, stats, &event);
                            slot.insert(None);
                        }
                        Entry::Occupied(mut slot) => {
                            // One summary per repeated code: total count and worst latency.
                            stats.suppressed.fetch_add(1, SeqCst);
                            if let Some(sum) = slot.get_mut() {
                                sum.count = sum.count.saturating_add(event.count);
                                sum.latency_ms = sum.latency_ms.max(event.latency_ms);
                                sum.samples = sum.samples.saturating_add(1);
                            } else {
                                slot.insert(Some(event));
                            }
                        }
                    }
                }
                stats.pending.fetch_sub(1, SeqCst);
            }
            Ok(Work::SetEnabled(enabled)) => {
                // All events accepted ahead of the switch belong to the previous interval.
                stats.generation.fetch_add(1, SeqCst);
                stats.error.store(false, SeqCst);
                flush(storage, stats, &mut bursts);
                let ok = storage.set_enabled(enabled).is_ok();
                stats.enabled.store(ok && enabled, SeqCst);
                if !ok {
                    stats.error.store(true, SeqCst);
                }
                stats.busy.store(false, SeqCst);
            }
            Ok(Work::Clear) => {
                bursts.clear();
                let ok = storage.clear().is_ok();
                if ok {
                    stats.dropped.store(0, SeqCst);
                    stats.suppressed.store(0, SeqCst);
                }
                stats.error.store(!ok, SeqCst);
                stats.busy.store(false, SeqCst);
            }
            Err(RecvTimeoutError::Timeout) => flush(storage, stats, &mut bursts),
            Err(RecvTimeoutError::Disconnected) => {
                flush(storage, stats, &mut bursts);
                return;
            }
        }
    }
}
