//! One nonblocking view per Harness binding. Only the server executes prompts.
use jcode_sdk::{self as sdk, ApiEvent, ApiRequest, EventStream, JcodeClient, api};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    mem,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

mod account_usage;
mod answer_draft;
pub(crate) use answer_draft::sensitive as private_labels;
mod approvals;
pub(crate) mod btw;
mod commands;
mod decisions;
mod draft_route;
pub(crate) mod folders;
mod history_files;
mod history_images;
mod inline_html;
mod input;
#[cfg(test)]
mod park_tests;
pub(crate) mod pastes;
#[cfg(test)]
pub(crate) mod peer_tests;
mod persistent;
#[cfg(test)]
mod replay_tests;
mod resume;
#[cfg(test)]
mod routing_tests;
mod skills;
#[cfg(test)]
mod tests;
mod trace;
mod transcript;
mod transport;
pub use transport::Profile;
pub(crate) use transport::SDK_REVISION;

type Result<T = ()> = std::result::Result<T, String>;

#[derive(Clone)]
pub(crate) struct ReplyFile {
    pub id: String,
    pub name: String,
    pub bytes: Arc<[u8]>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Command {
    Refresh,
    Search {
        query: String,
    },
    // Only the catalog action can verify the target and its OpenRig ownership.
    #[serde(skip)]
    Rename {
        id: String,
        title: String,
        profile: Profile,
    },
    Earlier,
    ForkTopic,
    #[serde(skip)]
    Side(btw::Action),
    TaskOutput {
        task_id: Option<String>,
    },
    Clean {
        enabled: bool,
        anchor: Option<String>,
    },
    New {
        working_dir: String,
        text: String,
    },
    Send {
        text: String,
    },
    Surface(crate::surfaces::Intent),
    Compose {
        text: String,
        #[serde(default = "send_mode")]
        mode: String,
        skill: Option<String>,
        #[serde(default)]
        pins: Vec<String>,
        #[serde(default)]
        files: Vec<PathBuf>,
        #[serde(default)]
        pastes: Vec<pastes::Paste>,
        #[serde(skip)]
        context_folders: folders::Context,
        working_dir: Option<String>,
    },
    Decide {
        votes: Vec<decisions::Vote>,
    },
    #[serde(skip)]
    AnswerImage {
        stamp: String,
        question: usize,
        label: Option<String>,
        path: PathBuf,
    },
    #[serde(skip)]
    AnswerFiles {
        stamp: String,
        question: usize,
        label: Option<String>,
        field: Option<String>,
        files: Vec<ReplyFile>,
        retired: Vec<String>,
    },
    RemoveAnswerImage {
        stamp: String,
        image: String,
    },
    Answer {
        id: String,
        revision: u64,
        choice: String,
        #[serde(default)]
        comment: String,
    },
    Form {
        id: String,
        revision: u64,
        answers: Vec<sdk::AskAnswer>,
    },
    Decline {
        id: String,
        revision: u64,
    },
    Cancel,
    Stop {
        turn_epoch: u64,
    },
    CancelRollout {
        id: String,
    },
    RetryEgress,
    RetryQueue {
        id: String,
    },
    AcknowledgeUncertain,
    Remove {
        id: String,
    },
    Edit {
        id: String,
        text: String,
        #[serde(skip)]
        files: Vec<ReplyFile>,
    },
    Hold {
        id: String,
        editing: bool,
    },
    Reorder {
        ids: Vec<String>,
    },
    Mode {
        id: String,
        mode: String,
    },
    Interrupt {
        id: String,
    },
    InterruptBatch {
        ids: Vec<String>,
    },
    Models,
    RefreshAccountUsage,
    SetModel {
        model: String,
    },
    Speed {
        mode: api::SpeedMode,
    },
    CancelModel,
    Effort {
        effort: String,
    },
    PersistentBudget {
        minutes: u16,
    },
    Route {
        account: Option<String>,
        model: Option<String>,
        observed_model: Option<String>,
        provider: Option<String>,
        api_method: Option<String>,
    },
    Details {
        panel: String,
    },
    SkillCatalog {
        cwd: Option<String>,
    },
    PinSkill {
        name: String,
        enabled: bool,
    },
    CancelPin {
        name: String,
    },
    Suggestion {
        id: Option<String>,
        action: String,
    },
    Mcp {
        action: String,
        server: Option<String>,
        revision: Option<String>,
        uri: Option<String>,
    },
    Compact,
    Threshold {
        tokens: Option<usize>,
    },
    Shake {
        confirmation: Option<String>,
    },
    Transcribe {
        wav: Vec<u8>,
    },
    // Only native capture can hand a completion to its original binding.
    #[serde(skip)]
    LiveTranscript(crate::voice::Transcript),
    VoiceSettings {
        backend: Option<String>,
        expected: Option<String>,
    },
    DismissTranscript,
    SetGrant {
        target: String,
        version: String,
        values: [String; 6],
    },
    WorkerBudget {
        target: String,
    },
    ExtendWorker {
        target: String,
        calls: u32,
        seconds: u32,
        #[serde(default)]
        requests: u32,
    },
}

fn send_mode() -> String {
    "send".into()
}

#[derive(Clone, Serialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub status: String,
    pub parent_id: Option<String>,
    pub agent_label: Option<String>,
    pub spawn_grant: Value,
    pub swarm_status: Option<String>,
    pub working_dir: Option<String>,
    pub saved: bool,
    pub archived: bool,
    pub archived_at_ms: Option<u64>,
    pub updated_at_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_expires_at_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_model: Option<String>,
    pub snippet: Option<String>,
    pub message_id: Option<String>,
    pub worker: Option<sdk::WorkerMeta>,
}

impl From<sdk::SessionInfo> for Session {
    fn from(s: sdk::SessionInfo) -> Self {
        let cache = s.context.filter(|c| c.cache_expires_at_ms.is_some());
        Self {
            title: s
                .title
                .or_else(|| s.agent_label.clone())
                .unwrap_or_else(|| s.session_id.clone()),
            id: s.session_id,
            status: s.status,
            parent_id: s.parent_session_id,
            agent_label: s.agent_label,
            spawn_grant: json!(s.spawn_grant),
            swarm_status: s.swarm_status,
            working_dir: s.working_dir,
            saved: s.saved,
            archived: s.archived,
            archived_at_ms: s.archived_at_ms,
            updated_at_ms: s.updated_at_ms,
            cache_expires_at_ms: cache.as_ref().and_then(|c| c.cache_expires_at_ms),
            cache_model: cache.and_then(|c| c.model),
            worker: None,
            snippet: None,
            message_id: None,
        }
    }
}

#[test]
fn catalog_preserves_archive_metadata_independently_of_saved() {
    let row = |data| Session::from(serde_json::from_value::<sdk::SessionInfo>(data).unwrap());
    let archived = row(json!({
        "session_id": "old", "status": "idle", "archived": true, "archived_at_ms": 9100
    }));
    assert!(archived.archived && !archived.saved);
    assert_eq!(archived.archived_at_ms, Some(9100));
    assert_eq!(archived.updated_at_ms, None);
    let saved = row(json!({"session_id": "new", "status": "idle", "saved": true}));
    assert!(saved.saved && !saved.archived);
    assert_eq!(saved.archived_at_ms, None);
}

/// The worker and published snapshots share immutable rows. Mutating a
/// streaming tail copies only that row while prior turns keep their identity.
#[derive(Default, Clone)]
pub struct Row(Arc<RowData>);

impl From<RowData> for Row {
    fn from(value: RowData) -> Self {
        Self(Arc::new(value))
    }
}

impl std::ops::Deref for Row {
    type Target = RowData;
    fn deref(&self) -> &RowData {
        &self.0
    }
}

impl std::ops::DerefMut for Row {
    fn deref_mut(&mut self) -> &mut RowData {
        Arc::make_mut(&mut self.0)
    }
}

impl Serialize for Row {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

impl Row {
    pub(crate) fn identity(&self) -> std::sync::Weak<RowData> {
        Arc::downgrade(&self.0)
    }
}

#[derive(Default, Clone, Serialize)]
pub struct RowData {
    pub id: String,
    pub role: String,
    #[serde(serialize_with = "history_images::visible")]
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) images: Vec<history_images::Image>,
    #[serde(skip)]
    pub(crate) files: Vec<history_files::File>,
    #[serde(skip)]
    pending_images: Option<Box<history_images::Pending>>,
    #[serde(
        skip_serializing_if = "Value::is_null",
        serialize_with = "inline_html::visible_detail"
    )]
    pub detail: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    html_report: Option<inline_html::Report>,
    pub timestamp_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace: Option<Value>,
    #[serde(skip)]
    trace_origin: trace::Origin,
    #[serde(skip)]
    history_trace: Option<Arc<sdk::api::history_trace::HistoryTrace>>,
    #[serde(skip)]
    live: bool,
}

#[derive(Clone, Serialize)]
pub struct Decision {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub revision: u64,
    pub choices: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gate_accounts: Vec<String>,
    pub blocked: bool,
    pub requester: Option<String>,
    pub questions: Vec<sdk::AskQuestion>,
    pub owner: String,
    pub stamp: String,
    pub fields: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<Value>,
    pub images: Vec<Value>,
    #[serde(skip)]
    pub(crate) attachments: Vec<decisions::AnswerAttachment>,
    // Projected only for a verified editable decision, never in a passive snapshot.
    #[serde(skip)]
    pub(crate) draft: Option<answer_draft::Draft>,
    pub groupable: bool,
}

#[derive(Clone, Serialize)]
pub struct Queued {
    pub pastes: Vec<pastes::Paste>,
    pub id: String,
    pub text: String,
    pub mode: String,
    pub editing: bool,
    pub skill: Option<String>,
    pub attachments: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<String>,
}

/// Explicit first-turn choices only. Server defaults can change between visits.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DraftRoute {
    // Only the hold survives session creation. Never replay a rejected choice.
    pub blocked: bool,
    pub model: Option<String>,
    pub account: Option<String>,
    pub provider: Option<String>,
    pub api_method: Option<String>,
    pub effort: Option<String>,
    pub speed: Option<api::SpeedMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub persistent_minutes: Option<u16>,
}

// A worker keeps its View after publishing it. Preserve that snapshot until
// either side edits the list. Session data stays private to its session.
// Only the unfiltered session catalog is reusable on the same verified host.
#[derive(Clone)]
pub struct SnapshotList<T>(Arc<Vec<T>>);

impl<T> Default for SnapshotList<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}
impl<T> From<Vec<T>> for SnapshotList<T> {
    fn from(v: Vec<T>) -> Self {
        Self(Arc::new(v))
    }
}
impl<T> FromIterator<T> for SnapshotList<T> {
    fn from_iter<I: IntoIterator<Item = T>>(rows: I) -> Self {
        Self::from(Vec::from_iter(rows))
    }
}
impl<T> std::ops::Deref for SnapshotList<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Vec<T> {
        &self.0
    }
}
impl<T: Clone> std::ops::DerefMut for SnapshotList<T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        Arc::make_mut(&mut self.0)
    }
}
impl<'a, T> IntoIterator for &'a SnapshotList<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a, T: Clone> IntoIterator for &'a mut SnapshotList<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}
impl<T: Serialize> Serialize for SnapshotList<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.as_slice().serialize(s)
    }
}

#[derive(Clone, Default, Serialize)]
pub struct View {
    // Only deliberate choices may become defaults for a future personal chat.
    // A catalog refresh or attaching an old session isn't a selection.
    #[serde(skip)]
    pub(crate) chosen_route: Option<(Instant, DraftRoute)>,
    #[serde(skip)]
    pub(crate) chosen_pins: Option<(Instant, Vec<String>)>,
    pub online: bool,
    pub unsupported_protocol: bool,
    pub can_start_jcode: bool,
    pub generation: u64,
    pub server: String,
    pub revision: Option<String>,
    pub host_id: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub capabilities: Vec<String>,
    pub catalog: SnapshotList<Session>,
    #[serde(skip)]
    pub(crate) catalog_at: Option<Instant>,
    pub session_id: Option<String>,
    pub working_dir: Option<String>,
    pub read_only: bool,
    // Published separately as shared native script values in desktop::display.
    #[serde(skip)]
    pub rows: SnapshotList<Row>,
    #[serde(skip)]
    pub trace: crate::trace::Journal,
    pub running: bool,
    /// Scope destructive actions even when a whole idle transition is
    /// coalesced between two published snapshots of the same attachment.
    pub turn_epoch: u64,
    pub clean: bool,
    pub earlier: bool,
    // Server-scoped, cleared on detach. Never persist or publish the preview itself.
    #[serde(skip)]
    pub title_preview: Option<String>,
    pub decisions: Vec<Decision>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub surfaces: Vec<crate::surfaces::Card>,
    pub decision_notice: Option<String>,
    pub local_owner: bool,
    pub swarm_version: String,
    pub worker_budget: Value,
    pub worker_notice: Option<String>,
    pub todos: Value,
    pub workers: Vec<sdk::SwarmMemberInfo>,
    pub background: Value,
    pub queue: Vec<Queued>,
    #[serde(skip)]
    soft_interrupts_pending: bool,
    pub unconfirmed_id: Option<String>,
    pub retry_ready: bool,
    pub delivery: String,
    #[serde(skip)]
    submission: u64,
    #[serde(skip)]
    applied_commands: u64,
    pub rollout: Option<String>,
    pub cancellable_rollout: Option<String>,
    pub egress: Option<String>,
    pub model: Option<String>,
    pub default_model: Option<String>,
    pub pending_model: Option<String>,
    // Preserve Desktop's provider-qualified SetModel argument even when the
    // Harness catalog and RuntimeInfo expose only the short model name.
    #[serde(skip)]
    pub(crate) draft_spec: Option<String>,
    pub pending_account: Option<String>,
    pub pending_provider: Option<String>,
    pub pending_api_method: Option<String>,
    pub route_pin: Option<sdk::RoutingRoutePin>,
    pub provider: Option<String>,
    pub account: Option<String>,
    pub serving_account: Option<String>,
    pub auth_method: Option<String>,
    pub routing: Value,
    pub account_usage_available: bool,
    pub account_usage_loading: bool,
    pub account_usage_error: Option<String>,
    pub account_windows: HashMap<String, Vec<sdk::RoutingWindowView>>,
    pub account_reports: Vec<Value>,
    pub route_decision: Value,
    pub effort: Option<String>,
    pub speed: Option<api::SpeedMode>,
    pub speed_options: Vec<api::SpeedOption>,
    pub reported_speed: Option<api::SpeedMode>,
    pub persistent_budget: Option<api::PersistentBudget>,
    pub persistent_turn: Option<api::PersistentTurnState>,
    // Keep an explicit draft choice across catalog refreshes. A server
    // default must not silently replace a saved duration.
    #[serde(skip)]
    pending_minutes: Option<u16>,
    pub speed_probes: Vec<api::SpeedMode>,
    pub draft_efforts: Vec<String>,
    pub route_blocked: bool,
    pub prompt_tokens: Option<u64>,
    pub budget: Option<usize>,
    pub models: Vec<String>,
    pub routes: Vec<sdk::ModelRouteInfo>,
    pub skills: Vec<Value>,
    pub skill_context: skills::Context,
    pub session_tools: skills::SessionTools,
    pub details: Value,
    pub topics: Vec<sdk::SideQuestionTopic>,
    pub side: Option<btw::Card>,
    pub topic_titles: HashMap<String, String>,
    pub transcript: Option<String>,
    pub transcript_id: u64,
    pub transcribing: bool,
    #[serde(skip)]
    pub(crate) voice_error: Option<String>,
    #[serde(skip)]
    voice_pending: Option<u64>,
    pub voice: Option<crate::voice::Settings>,
    #[serde(skip)]
    pub(crate) verified_voice_host: bool,
    #[serde(skip)]
    pub(crate) wav: WavSlot,
}

// A submitted WAV belongs to its socket even after the UI discards the
// result or switches sessions. Live dictation has its own connection.
#[derive(Clone, Default)]
pub(crate) struct WavSlot(Arc<AtomicBool>);

impl WavSlot {
    const BUSY: &str = "Previous recording is still processing. Try again shortly.";

    pub(crate) fn check(&self) -> Result {
        if self.0.load(Ordering::Acquire) {
            return Err(Self::BUSY.into());
        }
        Ok(())
    }

    pub(crate) fn start(
        &self,
        transcribe: impl FnOnce() -> Result<String> + Send + 'static,
    ) -> Result<crate::voice::Transcript> {
        struct Upload(Arc<AtomicBool>);
        impl Drop for Upload {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        if self.0.swap(true, Ordering::AcqRel) {
            return Err(Self::BUSY.into());
        }
        let upload = Upload(self.0.clone());
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("astra-transcribe".into())
            .spawn(move || {
                let result = transcribe();
                drop(upload);
                let _ = tx.send(result);
            })
            .map_err(|_| "Could not start transcription")?;
        Ok(rx)
    }
}

#[test]
fn discarded_wav_does_not_release_a_busy_connection_or_block_a_new_one() {
    let mut view = View::default();
    let (release, wait) = mpsc::channel();
    let response = view
        .wav
        .start(move || {
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            Ok("discarded".into())
        })
        .unwrap();
    drop(response);
    view.clear_session(42);
    assert!(view.wav.check().is_err());
    assert!(
        view.wav
            .start(|| panic!("a second WAV must not be sent"))
            .is_err()
    );
    assert!(View::default().wav.check().is_ok());
    release.send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while view.wav.check().is_err() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(2));
    }
    let next = view.wav.start(|| Ok("new".into())).unwrap();
    assert_eq!(
        next.recv_timeout(Duration::from_secs(5)).unwrap().unwrap(),
        "new"
    );
}

enum Action {
    Open {
        id: String,
        host: Option<String>,
        read_only: bool,
    },
    Close,
    Command(Command, u64),
}

struct Binding {
    actions: SyncSender<(u64, Action)>,
    issued_commands: u64,
    current: Arc<AtomicU64>,
    latest: Arc<Mutex<Option<View>>>,
    client: Arc<Mutex<Option<JcodeClient>>>,
}

/// A reusable socket or SSH alias is an address. When the daemon provides
/// its identity, include it in the namespace for saved session data.
pub(crate) fn session_scope(route: &str, identity: Option<&str>) -> String {
    use sha2::{Digest, Sha256};
    match identity {
        Some(id) => format!("{:x}", Sha256::digest(format!("{route}\0{id}"))),
        None => route.to_owned(),
    }
}

pub(crate) struct CatalogSeed {
    host: Option<String>,
    at: Instant,
    rows: SnapshotList<Session>,
}

#[derive(Default)]
pub struct Harness {
    pub(crate) initial_catalog: Option<CatalogSeed>,
    pub view: View,
    pub full_history: bool,
    restoring: DraftRoute,
    binding: Option<Binding>,
    submitted: bool,
    queue_markers: Option<input::QueueMarkers>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.disconnect();
    }
}

impl Harness {
    pub fn with_queue_markers(root: PathBuf, host: String) -> Self {
        Self {
            view: View::default(),
            // New tabs can switch display modes without re-fetching the transcript.
            full_history: true,
            restoring: DraftRoute::default(),
            initial_catalog: None,
            binding: None,
            submitted: false,
            queue_markers: Some(input::QueueMarkers { root, host }),
        }
    }

    // A second tab on a live machine can go directly to Attach. Search
    // results are never catalog seeds. A seed cannot extend its own lifetime.
    pub(crate) fn recent_catalog(&self) -> Option<CatalogSeed> {
        let view = &self.view;
        let at = view.catalog_at?;
        (view.online && !view.read_only && at.elapsed() < Duration::from_secs(30)).then(|| {
            CatalogSeed {
                host: view.host_id.clone(),
                at,
                rows: view.catalog.clone(),
            }
        })
    }

    pub fn draft_route(&self) -> DraftRoute {
        self.view.draft_route()
    }

    pub fn restore_draft_route(&mut self, route: &DraftRoute) {
        self.restoring = route.clone();
    }

    pub fn connect(&mut self, profile: Profile) {
        self.connect_bound(profile, None, false);
    }

    pub fn connect_bound(
        &mut self,
        profile: Profile,
        expected_host: Option<String>,
        managed: bool,
    ) {
        self.connect_worker(profile, expected_host, managed, false);
    }

    pub fn start_jcode(&mut self, profile: Profile, expected_host: Option<String>) {
        self.connect_worker(profile, expected_host, false, true);
    }

    fn connect_worker(
        &mut self,
        profile: Profile,
        expected_host: Option<String>,
        managed: bool,
        start: bool,
    ) {
        self.disconnect();
        let route = mem::take(&mut self.restoring);
        let seed = self.initial_catalog.take();
        let full_history = self.full_history;
        self.view.status = "Connecting".into();
        let (tx, rx) = mpsc::sync_channel(12);
        let current = Arc::new(AtomicU64::new(self.view.generation));
        let latest = Arc::new(Mutex::new(None));
        let client = Arc::new(Mutex::new(None));
        self.binding = Some(Binding {
            actions: tx,
            issued_commands: 0,
            current: current.clone(),
            latest: latest.clone(),
            client: client.clone(),
        });
        let generation = self.view.generation;
        let queue_markers = self.queue_markers.clone();
        if let Err(e) = thread::Builder::new()
            .name("astra-harness".into())
            .spawn(move || {
                let publish = |view: View| {
                    if let Ok(mut slot) = latest.lock() {
                        *slot = Some(view);
                    }
                };
                let dial = || {
                    if start {
                        profile.start_jcode(|| current.load(Ordering::Acquire) == generation)?;
                    }
                    profile.dial_with_applets(!managed)
                };
                match dial() {
                    Ok(connection) => {
                        if current.load(Ordering::Acquire) != generation {
                            return;
                        }
                        if expected_host.is_some()
                            && expected_host.as_deref() != connection.openrig_self_host_id()
                        {
                            let mut changed = offline(
                                generation,
                                "Harness host identity changed. Check the selected profile.".into(),
                            );
                            changed.status = "Host changed".into();
                            publish(changed);
                            return;
                        }
                        if let Ok(mut slot) = client.lock() {
                            *slot = Some(connection.clone());
                        }
                        let mut worker = Worker::new(
                            connection,
                            generation,
                            current,
                            profile.is_local(),
                            managed || matches!(profile, Profile::Private { .. }),
                        );
                        worker.queue_markers = queue_markers.map(|mut markers| {
                            markers.host =
                                session_scope(&markers.host, worker.view.host_id.as_deref());
                            markers
                        });
                        worker.full_history = full_history;
                        if !worker.private {
                            if let Some(seed) = seed.filter(|c| {
                                c.host == worker.view.host_id
                                    && c.at.elapsed() < Duration::from_secs(30)
                            }) {
                                worker.view.catalog = seed.rows;
                                worker.view.catalog_at = Some(seed.at);
                            }
                            worker.usage_profile = Some(profile);
                            worker.view.restore_route(route, expected_host.as_deref());
                        }
                        worker.run(rx, &publish);
                        if let Ok(mut slot) = client.lock() {
                            *slot = None;
                        }
                    }
                    Err(message) => {
                        let mut view = offline(generation, message);
                        view.can_start_jcode = !managed && profile.can_start_jcode();
                        if view.can_start_jcode && !start {
                            view.error = Some("Local Jcode API is offline.".into());
                        }
                        publish(view);
                    }
                }
            })
        {
            self.binding = None;
            self.view = offline(generation, e.to_string());
        }
    }

    pub fn client(&self) -> Option<JcodeClient> {
        self.view.session_id.as_ref()?;
        self.search_client()
    }

    /// Resolve the live local owner from the active Harness connection.
    /// Never accept a process ID supplied by a control request.
    pub(crate) fn local_runtime(&self) -> Option<(u32, u64)> {
        let binding = self.binding.as_ref()?;
        if !self.view.local_owner
            || self.view.session_id.as_deref().is_none_or(str::is_empty)
            || binding.current.load(Ordering::Acquire) != self.view.generation
        {
            return None;
        }
        // The listener and the process running desktop tools can be separate.
        self.client()?.local_session_daemon()
    }

    pub fn search_client(&self) -> Option<JcodeClient> {
        if !self.view.online || self.view.read_only {
            return None;
        }
        self.binding
            .as_ref()?
            .client
            .lock()
            .ok()?
            .clone()
            .filter(|c| !c.is_closed())
    }

    pub fn open(&mut self, session_id: &str, read_only: bool) -> Result {
        self.select(session_id, None, read_only)
    }

    pub fn open_bound(&mut self, session_id: &str, expected_host: &str, read_only: bool) -> Result {
        if expected_host.is_empty() || self.view.host_id.as_deref() != Some(expected_host) {
            return Err("Fleet host does not match this Harness".into());
        }
        self.select(session_id, Some(expected_host.to_owned()), read_only)
    }

    fn select(&mut self, id: &str, host: Option<String>, read_only: bool) -> Result {
        if !self.view.online {
            return Err("Harness is offline".into());
        }
        if id.is_empty() || id.trim() != id || id.chars().any(char::is_control) {
            return Err("Invalid session ID".into());
        }
        if self.view.session_id.as_deref() == Some(id) {
            if self.view.read_only && !read_only {
                return Err("This session is read-only".into());
            }
            if read_only == self.view.read_only {
                return Ok(());
            }
        }
        self.change(
            Action::Open {
                id: id.into(),
                host,
                read_only,
            },
            "Attaching",
        )
    }

    fn change(&mut self, action: Action, status: &str) -> Result {
        let binding = self.binding.as_mut().ok_or("Disconnected")?;
        let generation = self.view.generation + 1;
        binding
            .actions
            .try_send((generation, action))
            .map_err(|_| "Harness is busy or offline")?;
        binding.current.store(generation, Ordering::Release);
        binding.issued_commands = 0;
        self.view.clear_session(generation);
        self.view.status = status.into();
        self.submitted = false;
        Ok(())
    }

    pub fn dispatch(&mut self, command: Command) -> Result {
        if !self.view.online {
            return Err("Harness is offline".into());
        }
        if self.view.read_only && !command.read_only() {
            return Err("This session is read-only".into());
        }
        if matches!(command, Command::RetryEgress) && self.view.egress.is_none() {
            return Err("The attached turn is not waiting for egress".into());
        }
        let transcription = matches!(
            command,
            Command::Transcribe { .. } | Command::LiveTranscript(_)
        );
        let submission = matches!(
            command,
            Command::Send { .. }
                | Command::New { .. }
                | Command::Compose { .. }
                | Command::Side(btw::Action::Start { .. })
        );
        if submission && self.submitted {
            return Err("Submission already in progress".into());
        }
        let binding = self.binding.as_mut().ok_or("Disconnected")?;
        let number = self.view.submission + u64::from(submission);
        binding
            .actions
            .try_send((self.view.generation, Action::Command(command, number)))
            .map_err(|_| "Harness is busy or offline")?;
        binding.issued_commands += 1;
        if transcription {
            self.view.transcribing = true;
            self.view.voice_pending = Some(binding.issued_commands);
            self.view.voice_error = None;
        }
        if submission {
            self.view.submission = number;
            self.submitted = true;
            self.view.delivery = "Submitting".into();
        }
        Ok(())
    }

    /// Parking drops the worker. Wait for a snapshot covering every accepted
    /// command, including non-prompt actions like route changes and approvals.
    pub(crate) fn can_park(&self) -> bool {
        let Some(binding) = &self.binding else {
            return false;
        };
        let v = &self.view;
        if !v.online
            || v.read_only
            || v.session_id.as_deref().is_none_or(str::is_empty)
            || v.running
            || v.error.is_some()
            || !["idle", "completed", "done", "stopped"]
                .iter()
                .any(|s| v.status.eq_ignore_ascii_case(s))
            || self.submitted
            || !v.queue.is_empty()
            || v.soft_interrupts_pending
            || v.unconfirmed_id.is_some()
            || v.retry_ready
            || matches!(
                v.delivery.as_str(),
                "Submitting" | "Awaiting acceptance" | "Unconfirmed" | "Accepted" | "Queued"
            )
        {
            return false;
        }
        if !v.decisions.is_empty()
            || !v.surfaces.is_empty()
            || v.side.is_some()
            || !v.details["confirmation"].is_null()
            || v.rollout.is_some()
            || v.cancellable_rollout.is_some()
            || v.egress.is_some()
            || v.persistent_turn.is_some()
            || v.route_blocked
            || v.pending_model.is_some()
            || v.account_usage_loading
            || v.skill_context.has_pending()
            || v.skill_context.loading
            || v.skill_context.preview.is_some()
            || v.transcribing
            || v.transcript.is_some()
            || v.wav.check().is_err()
        {
            return false;
        }
        if v.background["tasks"].as_array().is_some_and(|tasks| {
            tasks.iter().any(|task| {
                !matches!(
                    task["status"].as_str(),
                    Some("completed" | "superseded" | "failed" | "interrupted")
                )
            })
        }) {
            return false;
        }
        binding.current.load(Ordering::Acquire) == v.generation
            && binding.issued_commands == v.applied_commands
            && binding
                .client
                .try_lock()
                .is_ok_and(|client| client.as_ref().is_some_and(|c| !c.is_closed()))
            && binding.latest.try_lock().is_ok_and(|slot| slot.is_none())
    }

    pub fn close(&mut self) {
        if self.view.online && self.change(Action::Close, "Detaching").is_err() {
            self.disconnect();
        }
    }

    pub fn disconnect(&mut self) {
        let generation = self.view.generation + 1;
        if let Some(binding) = self.binding.take() {
            binding.current.store(generation, Ordering::Release);
        }
        self.view = View {
            generation,
            status: "Offline".into(),
            ..View::default()
        };
        self.submitted = false;
    }

    pub fn poll(&mut self) -> bool {
        let Some(binding) = &self.binding else {
            return false;
        };
        let Ok(mut slot) = binding.latest.try_lock() else {
            return false;
        };
        let Some(mut next) = slot.take() else {
            return false;
        };
        if next.generation != self.view.generation
            || next.online && next.submission < self.view.submission
        {
            return false;
        }
        // A transcript or a refusal belongs to the field that submitted the
        // clip. An older snapshot must not release that field before Finish.
        if next.online
            && let Some(id) = self.view.voice_pending
            && next.applied_commands < id
        {
            next.voice_pending = Some(id);
            next.transcribing = true;
            next.voice_error = None;
        }
        self.view = next;
        self.submitted = matches!(
            self.view.delivery.as_str(),
            "Submitting" | "Awaiting acceptance" | "Unconfirmed"
        );
        true
    }
}

fn offline(generation: u64, message: String) -> View {
    View {
        generation,
        unsupported_protocol: message == UNSUPPORTED_PROTOCOL,
        status: "Offline".into(),
        error: Some(message),
        ..View::default()
    }
}

impl View {
    fn attached_session(&mut self, session: sdk::SessionInfo) {
        // Attached can have a newer name than a reused catalog, but does
        // not include the catalog's ancestry, role or archive metadata.
        if let Some(index) = self.catalog.iter().position(|s| s.id == session.session_id) {
            if let Some(title) = session.title
                && !title.trim().is_empty()
                && title != self.catalog[index].title
            {
                self.catalog[index].title = title;
            }
        } else {
            self.catalog.insert(0, Session::from(session));
        }
    }

    fn clear_session(&mut self, generation: u64) {
        *self = View {
            generation,
            turn_epoch: self.turn_epoch,
            applied_commands: if generation == self.generation {
                self.applied_commands
            } else {
                0
            },
            online: self.online,
            status: "Connected".into(),
            host_id: self.host_id.take(),
            server: mem::take(&mut self.server),
            revision: self.revision.take(),
            capabilities: mem::take(&mut self.capabilities),
            verified_voice_host: self.verified_voice_host,
            wav: self.wav.clone(),
            catalog: mem::take(&mut self.catalog),
            catalog_at: self.catalog_at,
            ..View::default()
        }
    }
}

impl Command {
    fn read_only(&self) -> bool {
        matches!(
            self,
            Self::Refresh
                | Self::Search { .. }
                | Self::Earlier
                | Self::Clean { .. }
                | Self::Models
                | Self::Details { .. }
                | Self::DismissTranscript
        )
    }
}

struct Worker {
    full_history: bool,
    client: JcodeClient,
    usage_profile: Option<Profile>,
    queue_markers: Option<input::QueueMarkers>,
    view: View,
    current: Arc<AtomicU64>,
    local: bool,
    private: bool,
    events: Option<EventStream>,
    catalog_retry: Option<(Instant, usize)>,
    session: State,
}

#[derive(Default)]
struct State {
    trace: trace::Tracker,
    output_task: Option<String>,
    resume: Option<resume::Retry>,
    before: Option<String>,
    cursor_history: HashSet<String>,
    next_row: u64,
    legacy_message: Option<String>,
    observed_turn: Option<(Instant, String)>,
    cards: HashMap<String, decisions::Card>,
    surfaces: crate::surfaces::Session,
    settled: HashSet<String>,
    decision_revisions: HashMap<String, u64>,
    answer_error: Option<(String, String)>,
    swarm_version: u64,
    prompts: Vec<api::QueuedPrompt>,
    retired_prompts: HashSet<String>,
    skills: skills::Pending,
    usage: Option<account_usage::Pending>,
    voice: Option<Receiver<Result<String>>>,
    sending: Option<input::Sending>,
    refresh: bool,
    side: Option<btw::Reply>,
}

impl Worker {
    fn new(
        client: JcodeClient,
        generation: u64,
        current: Arc<AtomicU64>,
        local: bool,
        private: bool,
    ) -> Self {
        let view = View {
            generation,
            online: true,
            read_only: private,
            status: "Connected".into(),
            server: client.server.clone(),
            revision: client.runtime_identity.as_ref().map(|r| r.git_hash.clone()),
            host_id: client.openrig_self_host_id().map(str::to_owned),
            capabilities: client.capabilities.clone(),
            verified_voice_host: Profile::can_verify_peer(&client),
            ..View::default()
        };
        Self {
            client,
            view,
            current,
            local,
            private,
            full_history: false,
            usage_profile: None,
            queue_markers: None,
            events: None,
            catalog_retry: None,
            session: State::default(),
        }
    }

    // A full batch may have more data waiting. Still yield to commands,
    // retries and publishing before draining the next batch.
    fn pump_events(&mut self) -> (bool, Duration) {
        for processed in 0..256 {
            let Some(event) = self
                .events
                .as_ref()
                .and_then(|e| e.next_timeout(Duration::ZERO))
            else {
                return (processed != 0, Duration::from_millis(25));
            };
            self.event(event);
        }
        (true, Duration::ZERO)
    }

    fn run(&mut self, rx: Receiver<(u64, Action)>, publish: &impl Fn(View)) {
        publish(self.view.clone());
        if !self.private
            && self.view.catalog_at.is_none()
            && let Err(e) = self.catalog()
        {
            self.view.error = Some(e);
        }
        // Revalidate only an explicitly restored draft, before its first
        // send. This read never opens a session or changes the saved choice.
        if !self.private
            && self.view.session_id.is_none()
            && (self.view.pending_model.is_some() || self.view.effort.is_some())
            && self.client.supports("draft_model_catalog")
            && let Err(e) = self.models()
        {
            self.view.error.get_or_insert(e);
        }
        let mut dirty = true;
        let mut pulse = Instant::now();
        loop {
            if self.client.is_closed()
                || pulse.elapsed() > Duration::from_secs(30) && self.client.ping().is_err()
            {
                let failure = match self.client.disconnect_reason() {
                    Some(e) if matches!(e.kind, sdk::ErrorKind::Paired(_)) => reason(e),
                    _ => "Connection lost. Check access and reconnect to this host.".into(),
                };
                let mut view = offline(self.current.load(Ordering::Acquire), failure);
                if self.session.sending.is_some() {
                    view.delivery = "Unconfirmed".into();
                }
                publish(view);
                break;
            }
            if pulse.elapsed() > Duration::from_secs(30) {
                pulse = Instant::now();
            }
            let (updated, wait) = self.pump_events();
            dirty |= updated;
            if self.session.refresh {
                self.session.refresh = false;
                if let Err(e) = self.history(false) {
                    self.view.error = Some(e);
                }
                dirty = true;
            }
            dirty |= self.check_ack();
            dirty |= self.poll_side();
            dirty |= self.poll_skills();
            dirty |= self.poll_dictation();
            dirty |= self.poll_account_usage();
            if dirty {
                publish(self.view.clone());
                dirty = false;
            }
            let (generation, action) = match rx.recv_timeout(wait) {
                Ok(action) => action,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self
                        .session
                        .resume
                        .as_ref()
                        .is_some_and(|r| Instant::now() >= r.due)
                        && self.active().is_ok()
                    {
                        let retry = self.session.resume.take().unwrap();
                        self.view.error = self
                            .try_attach(&retry.id, retry.read_only, retry.attempt)
                            .err();
                        dirty = true;
                    }
                    if let Some((due, attempt)) = self.catalog_retry
                        && Instant::now() >= due
                    {
                        self.catalog_retry = None;
                        if self.active().is_ok() {
                            self.view.error = self.catalog_attempt(attempt).err();
                            dirty = true;
                        }
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            // Every explicit action supersedes a pending background list, including search.
            self.catalog_retry = None;
            // try_send can wake this worker before the UI thread publishes
            // the accepted generation. Claim it here too, without allowing
            // an older queued action to undo a disconnect or newer binding.
            if generation < self.current.fetch_max(generation, Ordering::AcqRel) {
                continue;
            }
            self.view.error = None;
            self.session.answer_error = None;
            let result = match action {
                Action::Open {
                    id,
                    host,
                    read_only,
                } => self.attach(generation, &id, host.as_deref(), read_only),
                Action::Close => self.detach(generation),
                Action::Command(command, number) if generation == self.view.generation => {
                    if number > self.view.submission {
                        self.view.submission = number;
                        self.view.delivery = "Rejected".into();
                    }
                    let choosing = matches!(
                        &command,
                        Command::SetModel { .. }
                            | Command::Route { .. }
                            | Command::CancelModel
                            | Command::Effort { .. }
                            | Command::PersistentBudget { .. }
                            | Command::Speed { .. }
                    );
                    let result = self.command(command);
                    if choosing && result.is_ok() && !self.view.route_blocked {
                        self.view.chosen_route = Some((Instant::now(), self.view.new_chat_route()));
                    }
                    self.view.applied_commands += 1;
                    result
                }
                Action::Command(..) => continue,
            };
            if let Err(message) = result {
                self.view.error = Some(message);
            }
            dirty = true;
        }
        let _ = self.detach(self.view.generation);
    }

    fn active(&self) -> Result {
        if self.current.load(Ordering::Acquire) != self.view.generation || self.client.is_closed() {
            return Err("This connection is no longer active".into());
        }
        Ok(())
    }

    fn supports(&self, capability: &str) -> Result {
        if self.client.supports(capability) {
            Ok(())
        } else {
            Err(format!("Server does not support {capability}"))
        }
    }

    fn catalog(&mut self) -> Result {
        self.catalog_attempt(0)
    }

    fn catalog_attempt(&mut self, attempt: usize) -> Result {
        const CATALOG_LIMIT: u32 = 100;
        if self.private {
            return Err("Private connection is scoped to a single session".into());
        }
        self.supports("sessions")?;
        let frame = self
            .client
            .request(ApiRequest::ListSessions {
                include_archived: true,
                limit: Some(CATALOG_LIMIT),
            })
            .map_err(|error| {
                // Never stall an attached transcript for a retry or replay a user command.
                if matches!(error.kind, sdk::ErrorKind::Timeout)
                    && self.view.session_id.is_none()
                    && let Some(delay) = [500, 2_000].get(attempt)
                {
                    self.catalog_retry =
                        Some((Instant::now() + Duration::from_millis(*delay), attempt + 1));
                }
                reason(error)
            })?;
        match frame.event {
            ApiEvent::Sessions {
                sessions,
                mut workers,
            } => {
                self.view.catalog_at = Some(Instant::now());
                self.view.catalog = sessions
                    .into_iter()
                    // The server may append missing ancestors to the limited page.
                    .map(|s| {
                        let mut row = Session::from(s);
                        row.worker = workers.remove(&row.id);
                        row
                    })
                    .collect();
                Ok(())
            }
            ApiEvent::Error { message, .. } => Err(message),
            _ => Err("Invalid session catalog".into()),
        }
    }

    fn detach(&mut self, generation: u64) -> Result {
        self.detach_side();
        let attached = self.events.take().is_some();
        self.session = State::default();
        let old = self.view.session_id.take();
        self.view.clear_session(generation);
        self.view.read_only = self.private;
        if attached && let Some(id) = old {
            self.client.detach_session(&id).map_err(reason)?;
        }
        Ok(())
    }

    fn attach(&mut self, generation: u64, id: &str, host: Option<&str>, read_only: bool) -> Result {
        // The initial attach follows a fresh connection to this tab's host.
        // A hold must not cross over to another session.
        let held = self.view.route_blocked
            && self
                .view
                .session_id
                .as_deref()
                .is_none_or(|current| current == id);
        self.detach(generation)?;
        self.view.route_blocked = held;
        self.supports("sessions")?;
        if host.is_some() && host != self.client.openrig_self_host_id() {
            return Err("Harness host mismatch".into());
        }
        self.try_attach(id, read_only, 0)
    }

    fn try_attach(&mut self, id: &str, read_only: bool, attempt: usize) -> Result {
        self.active()?;
        let stream = self.client.events(Some(id));
        let (session, pending) = match self.client.attach_session_with_pending_asks(id) {
            Ok(attached) => attached,
            Err(e) if matches!(e.kind, sdk::ErrorKind::Harness(api::ErrorCode::SessionBusy)) => {
                return self.wait_for_owner(id, read_only, attempt);
            }
            Err(e) => {
                self.view.clear_session(self.view.generation);
                self.view.read_only = self.private;
                return Err(reason(e));
            }
        };
        if session.session_id != id {
            let _ = self.client.detach_session(&session.session_id);
            return Err("Server attached the wrong session".into());
        }
        let held = self.view.route_blocked;
        self.view.clear_session(self.view.generation);
        self.session = State::default();
        self.bound(session, read_only || self.private, stream);
        self.view.route_blocked = held;
        if held && !self.view.read_only {
            self.view.error = Some("Prompt held. Select a model again before sending.".into());
        }
        self.active()?;
        self.load_attached_modes();
        // This session may have been edited in another client. Read the
        // server's current route without replaying local draft preferences.
        // A host without a usable model catalogue can still serve history.
        if !self.private && !self.view.read_only && self.client.supports("runtime_info") {
            let _ = self.runtime_info();
        }
        if !self.private && !self.view.read_only && self.client.supports(sdk::ROUTE_PIN_CAPABILITY)
        {
            if let Err(error) = self.refresh_pin() {
                self.view.error = Some(error);
            }
        }
        if let Err(e) = self.history(false).and_then(|_| {
            if self.client.supports("queued_prompts") {
                self.sync_queue()?;
            }
            Ok(())
        }) {
            // A partial snapshot must never unlock the composer.
            let _ = self.detach(self.view.generation);
            return Err(e);
        }
        // A long session opens at its last page. Fetch just the first owner
        // prompt for a clipped fallback title, once at attach, never on redraw.
        if self.view.earlier
            && !self.view.read_only
            && !self.private
            && self.client.supports("prompt_previews_v1")
            && let Some(entry) = self.view.catalog.iter().find(|r| r.id == id)
            && entry.title.ends_with('…')
            && entry.title.chars().count() <= 65
            && let Ok((_, previews)) = self.client.get_prompt_previews(id, 0, 1)
            && let Some(first) = previews.into_iter().next()
            && first.ordinal == 0
            && !first.ask
            && sdk::transcript::user_prompt_text(&first.text)
                .and_then(jcode_session_types::prompt_title)
                .as_deref()
                == Some(entry.title.as_str())
        {
            self.view.title_preview = Some(first.text);
        }
        if let Some(ids) = pending {
            self.view.status = if ids.is_empty() {
                self.view.status.clone()
            } else {
                "Waiting for an answer".into()
            };
        }
        Ok(())
    }

    fn bound(&mut self, session: sdk::SessionInfo, read_only: bool, stream: EventStream) {
        self.view.session_id = Some(session.session_id.clone());
        self.view.working_dir = session.working_dir.clone();
        self.view.read_only = read_only;
        self.view.local_owner = self.local && !self.private && !read_only;
        self.view.skill_context.local_mcp =
            self.view.local_owner && self.client.supports(api::project_mcp::CAPABILITY);
        self.view.clean = !self.full_history
            && self.client.supports("clean_history_v1")
            && self.client.supports("bounded_history_v1");
        self.set_status(session.status.clone());
        self.view.attached_session(session);
        self.events = Some(stream);
    }

    fn id(&self) -> Result<&str> {
        self.view
            .session_id
            .as_deref()
            .ok_or_else(|| "Open a Jcode session first".into())
    }

    fn set_running(&mut self, running: bool) {
        if running && !self.view.running {
            self.view.turn_epoch += 1;
        }
        self.view.running = running;
    }

    fn set_status(&mut self, status: String) {
        // Session announcements are separate from a processing snapshot in Attached.
        if status == "attached" {
            return;
        }
        if matches!(
            status.as_str(),
            "Idle" | "idle" | "Stopped" | "stopped" | "done" | "error"
        ) {
            self.view.egress = None;
            self.view.persistent_turn = None;
        }
        self.set_running(matches!(
            status.as_str(),
            "running" | "generating" | "tool_running" | "thinking" | "streaming" | "processing"
        ));
        if let Some(row) = self
            .view
            .catalog
            .iter_mut()
            .find(|r| Some(&r.id) == self.view.session_id.as_ref())
        {
            row.status.clone_from(&status);
        }
        self.view.status = status;
    }
}

const PAIR_REVOKED: &str =
    "Access revoked. Pair this device again, then reopen Zeron with the updated profile.";
const UNSUPPORTED_PROTOCOL: &str = "Incompatible Jcode protocol. Check the server version.";

fn reason(error: sdk::Error) -> String {
    // OpenSSH diagnostics may include private paths, usernames or remote text.
    if error.message.contains("SSH harness connection closed") {
        let detail = error
            .message
            .split_once("SSH stderr:")
            .map_or("", |(_, s)| s);
        return if detail.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
            || detail.contains("Host key verification failed")
        {
            "SSH host key could not be verified. Confirm it with the host owner."
        } else if detail.contains("Permission denied (") {
            "SSH authentication failed. Check your account and key."
        } else if detail.contains("exec request failed")
            || detail.contains("jcode: command not found")
            || detail.contains("jcode: not found")
        {
            "Could not start the remote Jcode bridge. Check Jcode on this host."
        } else if matches!(error.kind, sdk::ErrorKind::StartupTimeout) {
            "SSH connection timed out. Check the host and try again."
        } else {
            "SSH connection closed. Check host access and the remote Jcode bridge."
        }
        .into();
    }
    match error.kind {
        sdk::ErrorKind::Harness(api::ErrorCode::UnsupportedVersion)
        | sdk::ErrorKind::Paired(sdk::PairedFailure::TooOld) => UNSUPPORTED_PROTOCOL.into(),
        sdk::ErrorKind::Paired(sdk::PairedFailure::Revoked) => PAIR_REVOKED.into(),
        sdk::ErrorKind::Paired(sdk::PairedFailure::AtCapacity) => {
            "Host at capacity. Try again later.".into()
        }
        _ => error.to_string(),
    }
}
