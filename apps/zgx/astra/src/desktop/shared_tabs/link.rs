//! A single subscription per connected machine. The UI queues at most one
//! write, and never waits for an Iroh round trip, catalog or attachment read.
use super::{
    document::{Cache, Document, SPACE},
    writer::{self, Ack, Write},
};
use crate::harness::Profile;
use jcode_sdk::{
    ApiEvent, ApiRequest, JcodeClient,
    desktop_state::{
        DesktopActivity, DesktopMessage, DesktopStateMirror, DesktopStatePut, DesktopStateStream,
        DesktopStateUpdate,
    },
};
use jcode_session_types::desktop_state::{DESKTOP_ACTIVITY_CAPABILITY, DESKTOP_SPLITS_CAPABILITY};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

pub(super) struct Activity {
    pub watched: Arc<HashSet<String>>,
    pub active: HashSet<String>,
}

// One ephemeral set per subscription. A fresh server snapshot wins over
// earlier pushes that were buffered while the new filter was in flight.
#[derive(Default)]
struct Watch {
    ids: Arc<HashSet<String>>,
    revision: u64,
}

impl Watch {
    fn event(&mut self, snapshot: DesktopActivity) -> Option<Event> {
        if snapshot.revision <= self.revision {
            return None;
        }
        self.revision = snapshot.revision;
        Some(Event::Activity(Some(Activity {
            watched: self.ids.clone(),
            active: snapshot
                .active
                .into_iter()
                .filter(|id| self.ids.contains(id))
                .collect(),
        })))
    }
}

enum Event {
    Activity(Option<Activity>),
    Snapshot(Arc<Document>, Option<Ack>),
    Lost,
}

pub(super) struct Link {
    pub activity: Option<Activity>,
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
            activity: None,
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
                Ok(Event::Activity(activity)) => {
                    self.activity = activity;
                    changed = true;
                }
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
                    self.activity = None;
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
fn retry_delay(failures: usize) -> Duration {
    Duration::from_millis(
        [250, 750, 2_000, 5_000]
            .get(failures)
            .copied()
            .unwrap_or(15_000),
    )
}

impl Worker {
    fn run(self) {
        let mut failures = 0;
        loop {
            if self.active.is_closed()
                || self.watch(&mut failures).is_ok()
                || self.results.send(Event::Lost).is_err()
            {
                return;
            }
            // Lost clears the mirror, but the tab still owns this link.
            // Keep recovering a long outage while that attachment is alive.
            let delay = retry_delay(failures);
            failures = failures.saturating_add(1);
            // A broken state stream may outlive the peer. Never redial after
            // the foreground connection (or this tab's authority) is gone.
            if self.active.is_closed()
                || matches!(
                    self.commands.recv_timeout(delay),
                    Err(mpsc::RecvTimeoutError::Disconnected)
                )
            {
                return;
            }
        }
    }
    fn watch(&self, failures: &mut usize) -> Result<(), ()> {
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
        let mut watch = self
            .active
            .supports(DESKTOP_ACTIVITY_CAPABILITY)
            .then(Watch::default);
        self.refresh_watch(&mut watch, &stream, &doc)?;
        // A stable subscription resets the backoff. An endpoint
        // that repeatedly accepts and immediately closes still backs off.
        let subscribed = Instant::now();
        loop {
            if *failures > 0 && subscribed.elapsed() >= Duration::from_secs(5) {
                *failures = 0;
            }
            let mut reply = None;
            // If the last chat closes during a PUT, the UI must consume its
            // ACK before it knows which draft revision is safe to retire.
            // Allow just this final close on the existing connection.
            let command = if self.active.is_closed() {
                match self.commands.recv_timeout(Duration::from_secs(3)) {
                    Ok(write) => Ok(write),
                    Err(_) => return Ok(()),
                }
            } else {
                self.commands.try_recv()
            };
            match command {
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
                    let Some(message) = stream
                        .next_message_timeout(Duration::from_millis(80))
                        .map_err(|_| ())?
                    else {
                        continue;
                    };
                    let update = match message {
                        DesktopMessage::Update(update) => update,
                        DesktopMessage::Activity(snapshot) => {
                            if let Some(event) = watch.as_mut().and_then(|w| w.event(snapshot)) {
                                self.results.send(event).map_err(|_| ())?;
                            }
                            continue;
                        }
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
                doc = Arc::new(cache.read(&m, |ids| self.resolve(ids))?);
                self.refresh_watch(&mut watch, &stream, &doc)?;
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

    fn refresh_watch(
        &self,
        watch: &mut Option<Watch>,
        stream: &DesktopStateStream,
        doc: &Document,
    ) -> Result<(), ()> {
        let Some(current) = watch else { return Ok(()) };
        let ids: HashSet<_> = doc.rows.iter().filter_map(|r| r.session.clone()).collect();
        if ids == *current.ids {
            return Ok(());
        }
        // An older bridge or a rejected filter must never interfere with
        // shared drafts. Keep ordinary chat streams open on that connection.
        let event = stream
            .watch_activity(ids.iter().cloned().collect())
            .ok()
            .and_then(|snapshot| {
                current.ids = Arc::new(ids);
                current.event(snapshot)
            })
            .unwrap_or_else(|| {
                *watch = None;
                Event::Activity(None)
            });
        self.results.send(event).map_err(|_| ())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        desktop::{
            Desktop,
            shared_tabs::{self, Mark, Reason},
        },
        profile::Store,
    };
    use jcode_session_types::desktop_state::Split;
    use std::time::Instant;

    fn attach(d: &mut Desktop, doc: Arc<Document>) -> (String, SyncSender<Event>, Receiver<Write>) {
        let scope = d.tab().host.session_scope();
        let (commands, writes) = mpsc::sync_channel(1);
        let (events, replies) = mpsc::sync_channel(2);
        d.shared.links.insert(
            scope.clone(),
            Link {
                anchor: (d.tab().id, 0),
                activity: None,
                doc: Some(doc),
                lost: false,
                busy: false,
                refused: false,
                rx: replies,
                tx: commands,
            },
        );
        (scope, events, writes)
    }

    #[test]
    fn activity_filters_stale_and_unwatched_sessions() {
        let mut watch = Watch {
            ids: Arc::new(["chat".into()].into()),
            revision: 6,
        };
        let snapshot = |revision| DesktopActivity {
            revision,
            active: vec!["other".into(), "chat".into()],
        };
        assert!(watch.event(snapshot(5)).is_none());
        assert!(watch.event(snapshot(6)).is_none());
        let Some(Event::Activity(Some(activity))) = watch.event(snapshot(7)) else {
            panic!()
        };
        assert_eq!(activity.active, ["chat".into()].into());
        watch.ids = Arc::default();
        assert!(watch.event(snapshot(7)).is_none());
        let Some(Event::Activity(Some(activity))) = watch.event(snapshot(8)) else {
            panic!()
        };
        assert!(activity.active.is_empty());
    }

    #[test]
    fn close_last_tab_before_first_ack_retires_the_committed_revision() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let (scope, replies, writes) = attach(&mut d, Arc::default());
        let pane = d.tab().pane.clone();
        let published = Mark {
            panel: pane.clone(),
            session: None,
            local: Some([1; 32]),
            remote: Some([2; 32]),
            ..Mark::default()
        };
        d.shared.links.get_mut(&scope).unwrap().busy = true;
        d.act(serde_json::json!({"token":d.tab().token(),"op":"close","arg":{}}))
            .unwrap();
        assert_ne!(d.tab().pane, pane);
        d.poll_shared(true);
        assert!(d.shared.links.contains_key(&scope));
        let mut doc = Document::default();
        doc.rev = 7;
        let ack = Ack {
            marked: vec![(pane.clone(), published.clone())],
            ..Default::default()
        };
        assert!(
            replies
                .send(Event::Snapshot(Arc::new(doc), Some(ack)))
                .is_ok()
        );
        d.shared.last_scan = None;
        d.poll_shared(true);
        let close = writes.try_recv().unwrap();
        assert_eq!(close.rev, 7);
        assert!(close.edits.is_empty() && close.closed.len() == 1);
        assert_eq!(close.closed[0].panel, pane);
        assert_eq!(close.closed[0].remote, published.remote);
        assert!(d.shared.links[&scope].busy);
    }

    fn layout() -> Arc<Document> {
        let mut mirror = DesktopStateMirror::default();
        shared_tabs::tests::apply(&mut mirror, shared_tabs::tests::tabs(2));
        Arc::new(
            Cache::default()
                .read(&mirror, shared_tabs::tests::titles)
                .unwrap(),
        )
    }

    #[test]
    fn editing_does_not_acknowledge_an_incomplete_tab_order() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let doc = layout();
        let (scope, _replies, writes) = attach(&mut d, doc.clone());
        d.push_tab(d.tab().host.clone(), None, false, false, "second".into())
            .unwrap();
        for (t, r) in d.tabs.iter_mut().zip(doc.rows.iter()) {
            t.target = r.session.clone();
            t.mark(r, None);
        }
        d.tabs[0].edited = Some(Instant::now());
        d.shared.trees = d
            .tabs
            .iter()
            .rev()
            .map(|t| Split::Leaf { id: t.pane.clone() })
            .collect();
        d.shared.moves.insert(scope.clone(), 5);
        d.reconcile(&scope, &doc);
        let w = writes.try_recv().unwrap();
        assert!(w.edits.is_empty());
        assert_eq!(w.moved, Some(5));
        assert_eq!(w.order, doc.trees.iter().rev().cloned().collect::<Vec<_>>());
    }

    #[test]
    fn peer_submission_frees_the_conflicted_local_compose_for_editing() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let doc = layout();
        let (scope, _replies, _writes) = attach(&mut d, doc.clone());
        let t = &mut d.tabs[0];
        t.draft.text = "Keep this copy".into();
        t.sharing.mark = Some(Mark {
            panel: doc.rows[0].panel.clone(),
            session: None,
            local: None,
            ..Mark::default()
        });
        t.sharing.issue = Some((Some([1; 32]), Some([2; 32]), Reason::Conflict));
        assert!(d.reconcile(&scope, &doc));
        let t = d.tab();
        assert!(t.target.is_none() && !t.sharing.conflicted());
        assert!(t.sharing.mark.as_ref().unwrap().detached);
        assert_eq!(t.draft.text, "Keep this copy");
    }

    #[test]
    fn catalog_changes_replace_titles_and_remove_ineligible_projects() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let doc = layout();
        let mut item=crate::harness::Session::from(serde_json::from_value::<jcode_sdk::SessionInfo>(
            serde_json::json!({"session_id":"s0","title":"New name","working_dir":"/project/new","status":"idle"})
        ).unwrap());
        let t = &mut d.tabs[0];
        t.harness.view.online = true;
        t.harness.view.capabilities = vec![shared_tabs::DESKTOP_STATE_CAPABILITY.into()];
        t.harness.view.catalog = vec![item.clone()].into();
        let (_scope, _replies, _writes) = attach(&mut d, doc.clone());
        assert!(d.tab().known_project(&d.rig, "/project/new"));
        assert!(!d.tab().known_project(&d.rig, "/project/other"));
        let mut info = serde_json::json!({});
        d.shared_info(&mut info);
        assert_eq!(info["shared_tabs"][0]["title"], "New name");
        assert_eq!(info["shared_tabs"][1]["title"], "Session s1");
        item.archived = true;
        d.tabs[0].harness.view.catalog = vec![item].into();
        assert!(!d.tab().known_project(&d.rig, "/project/new"));
        d.shared_info(&mut info);
        assert_eq!(info["shared_tabs"].as_array().unwrap().len(), 1);
        assert_eq!(info["shared_tabs"][0]["id"], "s1");
        let arg = serde_json::json!({"version":doc.rev.to_string(),"id":"s0","panel":"p0"});
        assert!(d.shared_open(&arg, false).is_err());
        assert_eq!(d.tabs.len(), 1);
        d.tabs[0].harness.view.online = false;
    }

    #[test]
    fn a_long_outage_caps_the_delay_instead_of_stranding_a_live_tab() {
        assert_eq!(retry_delay(0), Duration::from_millis(250));
        assert_eq!(retry_delay(4), Duration::from_secs(15));
        assert_eq!(retry_delay(usize::MAX), Duration::from_secs(15));
    }

    #[test]
    fn first_send_keeps_cold_or_disconnected_peers_in_their_original_state() {
        for disconnected in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
            let doc = layout();
            let (scope, _replies, _writes) = attach(&mut d, doc.clone());
            d.push_tab(d.tab().host.clone(), None, false, false, "peer".into())
                .unwrap();
            let t = &mut d.tabs[1];
            let mut compose = doc.rows[0].clone();
            compose.session = None;
            t.mark(&compose, None);
            if disconnected {
                t.harness.disconnect();
            }
            assert!(d.reconcile(&scope, &doc));
            let t = &d.tabs[1];
            assert_eq!(t.target, doc.rows[0].session);
            assert_eq!(
                t.harness.view.status,
                if disconnected { "Offline" } else { "" }
            );
            assert!(!t.harness.view.online && !t.pending);
            assert_eq!(d.active, 0);
        }
    }

    #[test]
    fn opening_remote_tabs_cannot_republish_a_retained_private_draft() {
        for all in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
            let mut mirror = DesktopStateMirror::default();
            let mut tabs = shared_tabs::tests::tabs(2);
            tabs.edits[0].draft.text.clear();
            shared_tabs::tests::apply(&mut mirror, tabs);
            let doc = Arc::new(
                Cache::default()
                    .read(&mirror, shared_tabs::tests::titles)
                    .unwrap(),
            );
            let (scope, _replies, writes) = attach(&mut d, doc.clone());
            let t = &mut d.tabs[0];
            t.target = doc.rows[0].session.clone();
            t.harness.view.session_id = t.target.clone();
            t.harness.view.online = true;
            t.harness.view.capabilities = vec![shared_tabs::DESKTOP_STATE_CAPABILITY.into()];
            t.mark(&doc.rows[0], None);
            assert!(d.reconcile(&scope, &Document::default()));
            let t = &mut d.tabs[0];
            assert!(t.sharing.mark.as_ref().unwrap().detached);
            t.draft.text = "only on this device".into();
            t.edited = Some(Instant::now());
            t.save(&d.store).unwrap();
            let args = serde_json::json!({"version":doc.rev.to_string(),"id":"s0","panel":"p0"});
            d.shared_open(&args, all).unwrap();
            d.reconcile(&scope, &doc);
            assert!(writes.try_recv().is_err(), "published on open, all={all}");
            assert_eq!(d.tab().draft.text, "only on this device");
            assert_eq!(d.tabs.len(), if all { 2 } else { 1 });
            d.reshare().unwrap();
            d.reconcile(&scope, &doc);
            assert_eq!(
                writes.try_recv().unwrap().edits[0].draft.text,
                "only on this device"
            );
            d.tabs[0].harness.view.online = false;
        }
    }

    #[test]
    fn reopening_a_session_refreshes_its_panel_even_with_an_unchanged_draft() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let doc = layout();
        let (scope, _replies, writes) = attach(&mut d, doc.clone());
        let t = &mut d.tabs[0];
        t.target = doc.rows[0].session.clone();
        t.receive(&doc.rows[0], &d.store).unwrap();
        t.sharing.mark.as_mut().unwrap().panel = "previous".into();
        d.reconcile(&scope, &doc);
        assert!(writes.try_recv().is_err());
        d.shared.close(&d.tabs[0]);
        assert_eq!(d.shared.closed[0].panel, doc.rows[0].panel);
    }

    #[test]
    fn remote_close_preserves_local_terminal_and_releases_only_idle_tabs() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let (scope, _replies, writes) = attach(&mut d, Arc::default());
        let doc = layout();
        for row in &doc.rows {
            d.push_tab(
                d.tab().host.clone(),
                row.session.clone(),
                false,
                false,
                row.panel.clone(),
            )
            .unwrap();
            d.tabs.last_mut().unwrap().mark(row, None);
        }
        d.tabs[1].workspace.view.terminal_open = true;
        assert!(d.reconcile(&scope, &Document::default()));
        assert_eq!(d.tabs.len(), 2);
        assert_eq!(d.tabs[1].target.as_deref(), Some("s0"));
        assert!(d.tabs[1].workspace.view.terminal_open);
        assert!(d.tabs[1].sharing.mark.as_ref().unwrap().detached);
        assert!(writes.try_recv().is_err());
    }

    #[test]
    fn remote_close_retains_a_local_model_edit_even_without_text() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let (scope, _replies, _writes) = attach(&mut d, Arc::default());
        d.push_tab(d.tab().host.clone(), None, false, false, "peer".into())
            .unwrap();
        let t = &mut d.tabs[1];
        let mut compose = layout().rows[0].clone();
        compose.session = None;
        t.mark(&compose, None);
        t.draft.route.model = Some("my-local-choice".into());
        d.store.save(&t.key(), &mut t.draft).unwrap();
        assert!(d.reconcile(&scope, &Document::default()));
        assert_eq!(d.tabs.len(), 2);
        assert!(d.tabs[1].sharing.mark.as_ref().unwrap().detached);
    }

    #[test]
    fn text_edits_preserve_a_remote_model_hint_until_an_explicit_local_change() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let mut mirror = DesktopStateMirror::default();
        let mut write = shared_tabs::tests::tabs(1);
        let edit = &mut write.edits[0];
        edit.session = None;
        edit.draft.route.model = Some("peer".into());
        edit.draft.route.effort = Some("high".into());
        shared_tabs::tests::apply(&mut mirror, write);
        let doc = Arc::new(
            Cache::default()
                .read(&mirror, shared_tabs::tests::titles)
                .unwrap(),
        );
        let (scope, _replies, writes) = attach(&mut d, doc.clone());
        let t = &mut d.tabs[0];
        t.harness.view.online = true;
        t.harness.view.capabilities = vec![shared_tabs::DESKTOP_STATE_CAPABILITY.into()];
        t.draft.route.model = Some("local".into());
        t.draft.route.effort = Some("low".into());
        t.receive(&doc.rows[0], &d.store).unwrap();
        assert_eq!(t.draft.route.model.as_deref(), Some("local"));
        t.draft.text.push('!');
        d.store.save(&t.key(), &mut t.draft).unwrap();
        d.reconcile(&scope, &doc);
        let write = writes.try_recv().unwrap();
        let ack = shared_tabs::tests::apply(&mut mirror, write);
        d.shared.ack(&scope, &mut d.tabs, ack);
        let row = mirror.get("draft/p0").unwrap();
        assert_eq!(row["model"], "peer");
        assert_eq!(row["reasoning_effort"], "high");
        assert_eq!(row["text"], "ok!");
        let doc = Cache::default()
            .read(&mirror, shared_tabs::tests::titles)
            .unwrap();
        let t = &mut d.tabs[0];
        t.draft.route.model = Some("chosen".into());
        d.store.save(&t.key(), &mut t.draft).unwrap();
        d.shared.links.get_mut(&scope).unwrap().busy = false;
        d.reconcile(&scope, &doc);
        shared_tabs::tests::apply(&mut mirror, writes.try_recv().unwrap());
        assert_eq!(mirror.get("draft/p0").unwrap()["model"], "chosen");
        d.tabs[0].harness.view.online = false;
    }

    #[test]
    fn offline_first_draft_needs_a_share_action_after_restore() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        {
            let mut d = open();
            d.tabs[0].draft.text = "private before first sync".into();
            d.tabs[0].edited = Some(Instant::now());
            d.tabs[0].save(&d.store).unwrap();
            d.save_layout().unwrap();
        }
        let mut d = open();
        let (scope, _replies, writes) = attach(&mut d, Arc::default());
        d.reconcile(&scope, &Document::default());
        assert!(writes.try_recv().is_err());
        assert!(d.tab().sharing.mark.as_ref().unwrap().detached);
        assert_eq!(d.tab().draft.text, "private before first sync");
    }

    #[test]
    fn an_unbound_compose_stays_local_when_the_alias_acquires_a_new_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let t = &mut d.tabs[0];
        assert!(t.host.self_host_id.is_none());
        t.draft.text = "saved before pairing".into();
        d.store.save(&t.key(), &mut t.draft).unwrap();
        t.harness.view.online = true;
        t.harness.view.host_id = Some("another".into());
        t.harness.view.capabilities = vec![shared_tabs::DESKTOP_STATE_CAPABILITY.into()];
        t.sync(&d.store, &d.rig).unwrap();
        let (scope, _replies, writes) = attach(&mut d, Arc::default());
        d.reconcile(&scope, &Document::default());
        assert!(writes.try_recv().is_err());
        assert_eq!(d.tab().draft.text, "saved before pairing");
        d.reshare().unwrap();
        d.reconcile(&scope, &Document::default());
        assert_eq!(
            writes.try_recv().unwrap().edits[0].draft.text,
            "saved before pairing"
        );
        d.tabs[0].harness.view.online = false;
    }
}
