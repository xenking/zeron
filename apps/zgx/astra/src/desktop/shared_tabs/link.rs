//! A single subscription per connected machine. The UI queues at most one
//! write, and never waits for an Iroh round trip, catalog or attachment read.
use super::{
    document::{Cache, Document, SPACE},
    writer::{self, Ack, Write},
};
use crate::harness::Profile;
use jcode_sdk::{
    ApiEvent, ApiRequest, JcodeClient,
    desktop_state::{DesktopStateMirror, DesktopStatePut, DesktopStateUpdate},
};
use jcode_session_types::desktop_state::DESKTOP_SPLITS_CAPABILITY;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread,
    time::Duration,
};

enum Event {
    Snapshot(Arc<Document>, Option<Ack>),
    Lost,
}

pub(super) struct Link {
    pub anchor: (u64, u64),
    pub doc: Option<Arc<Document>>,
    pub lost: bool,
    pub busy: bool,
    pub refused: bool,
    rx: Receiver<Event>,
    tx: SyncSender<Write>,
}

impl Link {
    pub fn start(anchor: (u64, u64), profile: Profile, active: JcodeClient, root: PathBuf) -> Self {
        let (tx, commands) = mpsc::sync_channel(1);
        let (results, rx) = mpsc::sync_channel(2);
        let worker = Worker {
            profile,
            active,
            commands,
            results,
            root,
            device: uuid::Uuid::new_v4().to_string(),
        };
        let _ = thread::Builder::new()
            .name("zeron-tabs".into())
            .spawn(move || worker.run());
        Self {
            anchor,
            doc: None,
            lost: false,
            busy: false,
            refused: false,
            rx,
            tx,
        }
    }

    pub fn send(&mut self, write: Write) {
        if self.tx.try_send(write).is_ok() {
            self.busy = true
        }
    }

    pub fn poll(&mut self) -> (bool, Option<Ack>) {
        let mut changed = false;
        let mut ack = None;
        loop {
            match self.rx.try_recv() {
                Ok(Event::Snapshot(doc, reply)) => {
                    if reply.is_some() {
                        self.busy = false;
                        ack = reply
                    }
                    if self.doc.as_ref().is_none_or(|d| d.rev != doc.rev) {
                        self.refused = false
                    }
                    self.doc = Some(doc);
                    self.lost = false;
                    changed = true;
                }
                Ok(Event::Lost) | Err(TryRecvError::Disconnected) => {
                    changed |= !self.lost;
                    self.lost = true;
                    self.doc = None;
                    self.busy = false;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        (changed, ack)
    }
}

struct Worker {
    profile: Profile,
    active: JcodeClient,
    root: PathBuf,
    device: String,
    commands: Receiver<Write>,
    results: SyncSender<Event>,
}
impl Worker {
    fn run(self) {
        for delay in [250, 750, 2000, 5000] {
            if self.active.is_closed()
                || self.watch().is_ok()
                || self.results.send(Event::Lost).is_err()
            {
                return;
            }
            // A broken state stream may outlive the peer. Never redial after
            // the foreground connection (or this tab's authority) is gone.
            if self.active.is_closed()
                || matches!(
                    self.commands.recv_timeout(Duration::from_millis(delay)),
                    Err(mpsc::RecvTimeoutError::Disconnected)
                )
            {
                return;
            }
        }
    }
    fn watch(&self) -> Result<(), ()> {
        let connection = self
            .profile
            .desktop_connection(&self.active)
            .map_err(|_| ())?;
        let (snapshot, stream) = connection.subscribe(SPACE).map_err(|_| ())?;
        let native = self.active.supports(DESKTOP_SPLITS_CAPABILITY);
        let mut m = DesktopStateMirror::default();
        m.replace(&snapshot);
        let mut cache = Cache::default();
        let mut doc = Arc::new(cache.read(&m, |ids| self.resolve(ids))?);
        if self
            .results
            .send(Event::Snapshot(doc.clone(), None))
            .is_err()
        {
            return Ok(());
        }
        loop {
            let mut reply = None;
            match self.commands.try_recv() {
                Err(TryRecvError::Disconnected) => return Ok(()),
                Ok(w) => {
                    let closing = w.edits.is_empty() && !w.closed.is_empty() && w.moved.is_none();
                    if !closing && self.active.is_closed() {
                        return Ok(());
                    }
                    let mut ack = Ack::default();
                    if w.rev == m.rev() {
                        cache.lookup(w.edits.iter().filter_map(|e| e.session.clone()), |ids| {
                            self.resolve(ids)
                        })?;
                        let plan = writer::plan(&m, &doc, &cache, w, &self.root, native);
                        ack = plan.ack;
                        let mut batches = plan.batches.into_iter();
                        while let Some(changes) = batches.next() {
                            if !closing && self.active.is_closed() {
                                return Ok(());
                            }
                            let before = m.rev();
                            let outcome = connection
                                .put(SPACE, &self.device, before, changes)
                                .map_err(|_| ())?;
                            match &outcome {
                                DesktopStatePut::Applied { rev, entries } => {
                                    if *rev > before + 1 {
                                        // Disjoint keys can commit while the put is in flight.
                                        // The reply only contains our keys, so reload the gap.
                                        m.replace(&connection.get(SPACE).map_err(|_| ())?);
                                        cache = Cache::default();
                                        // Applied is authoritative for our keys. Discarding
                                        // it would make our previous keystroke look like a
                                        // conflicting edit once typing continued.
                                        if batches.len() > 0 {
                                            ack = Ack::default();
                                        }
                                        break;
                                    }
                                    for entry in entries {
                                        cache.invalidate(&entry.key)
                                    }
                                    m.apply_put(&outcome)
                                }
                                DesktopStatePut::Conflict { .. } => {
                                    cache = Cache::default();
                                    m.apply_put(&outcome);
                                    ack = Ack::default();
                                    break;
                                }
                                DesktopStatePut::Rejected { .. } => {
                                    ack = writer::Plan::refused(ack).ack;
                                    break;
                                }
                            }
                        }
                    }
                    reply = Some(ack);
                }
                Err(TryRecvError::Empty) => {
                    if self.active.is_closed() {
                        return Ok(());
                    }
                    let Some(update) = stream
                        .next_timeout(Duration::from_millis(80))
                        .map_err(|_| ())?
                    else {
                        continue;
                    };
                    match &update {
                        DesktopStateUpdate::Changed { rev, .. } if *rev <= m.rev() => continue,
                        DesktopStateUpdate::Changed { rev, .. } if *rev != m.rev() + 1 => {
                            cache = Cache::default();
                            m.replace(&connection.get(SPACE).map_err(|_| ())?);
                        }
                        DesktopStateUpdate::Changed { entries, .. } => {
                            for entry in entries {
                                cache.invalidate(&entry.key)
                            }
                            m.apply_update(&update)
                        }
                        DesktopStateUpdate::Resync(snapshot) => {
                            if snapshot.rev < m.rev() {
                                continue;
                            }
                            cache = Cache::default();
                            m.replace(snapshot);
                        }
                    }
                }
            }
            if m.rev() != doc.rev {
                doc = Arc::new(cache.read(&m, |ids| self.resolve(ids))?)
            }
            if self
                .results
                .send(Event::Snapshot(doc.clone(), reply))
                .is_err()
            {
                return Ok(());
            }
        }
    }

    fn resolve(&self, ids: Vec<String>) -> Result<HashMap<String, String>, ()> {
        let request = if self
            .active
            .supports(jcode_sdk::api::RESOLVE_SESSIONS_CAPABILITY)
        {
            ApiRequest::ResolveSessions { session_ids: ids }
        } else {
            ApiRequest::ListSessions {
                include_archived: false,
                limit: Some(256),
            }
        };
        let frame = self.active.request(request).map_err(|_| ())?;
        let ApiEvent::Sessions { sessions, workers } = frame.event else {
            return Err(());
        };
        let home = jcode_sdk::user_jcode_home();
        Ok(sessions
            .into_iter()
            .filter(|s| {
                !s.archived
                    && s.parent_session_id.is_none()
                    && !workers.contains_key(&s.session_id)
                    && (!self.profile.is_local()
                        || !crate::profile::reserved_local_id(&home, &self.profile, &s.session_id))
            })
            .map(|s| {
                let title = s
                    .title
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| s.session_id.clone());
                (s.session_id, title)
            })
            .collect())
    }
}
