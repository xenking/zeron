//! Blocking Jcode Harness adapter for Android. Calls run on Dispatchers.IO.
//! A host owns an authenticated transport. Each chat attaches a new
//! Harness stream so that events and request IDs cannot leak across chats.
use std::{
    collections::{HashMap, HashSet},
    fmt::Display,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use iroh::{Endpoint, EndpointAddr, EndpointId, endpoint::presets};
use iroh_tickets::endpoint::EndpointTicket;
use jcode_sdk::{
    AskAnswer, AskResponse, ConnectOptions, EventStream, IrohConnection, IrohIdentity,
    IrohTransport, JcodeClient, NativeSshKey, NativeSshOptions, NativeSshTransport, Transport,
    api::{self, ApiEvent},
};
use zeron_doc::{
    MessagePart, MessageRole, MessageStatus, SessionMessageEntry, parts::fold_event_into_parts,
};
use zeron_proto::{AgentEvent, ToolCall};

use crate::{
    client_ffi::CoreError,
    layout::{TranscriptInput, TranscriptView},
};

mod project;
mod routing;

type Result<T> = std::result::Result<T, CoreError>;
fn host_error(e: jcode_sdk::Error) -> CoreError {
    err(e.message)
}

fn err(e: impl Display) -> CoreError {
    CoreError::HostError {
        message: e.to_string(),
    }
}

fn identity(directory: &str) -> Result<IrohIdentity> {
    IrohIdentity::load_or_create(Path::new(directory)).map_err(err)
}

#[uniffi::export]
pub fn jcode_device_id(directory: String) -> Result<String> {
    Ok(identity(&directory)?.endpoint_id().to_string())
}

enum Connection {
    Iroh(IrohConnection),
    Ssh(Box<NativeSshOptions>),
}

fn client(conn: &Connection) -> Result<JcodeClient> {
    let transport: Box<dyn Transport> = match conn {
        Connection::Iroh(c) => Box::new(IrohTransport::open(c.clone()).map_err(host_error)?),
        Connection::Ssh(opts) => Box::new(
            NativeSshTransport::connect_with_workspace_access(opts, true).map_err(host_error)?,
        ),
    };
    JcodeClient::connect_with(
        transport,
        ConnectOptions {
            ensure_runtime: false,
            client_name: "zeron-android".into(),
            request_timeout: Some(Duration::from_secs(20)),
            supports_user_response: true,
            supports_applets: false,
            supports_inline_html: false,
            ..Default::default()
        },
    )
    .map_err(host_error)
}

#[derive(uniffi::Record)]
pub struct JcodeSession {
    id: String,
    title: String,
    directory: String,
    status: String,
    archived: bool,
}
impl From<api::SessionInfo> for JcodeSession {
    fn from(s: api::SessionInfo) -> Self {
        Self {
            id: s.session_id,
            title: s
                .title
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| "New chat".into()),
            directory: s.working_dir.unwrap_or_default(),
            status: s.status,
            archived: s.archived,
        }
    }
}

// SSH and Iroh have independent device identities. Only the public lines
// cross the FFI. The private file is mode 0600 inside noBackupFilesDir.
fn ssh_key(directory: &str) -> Result<NativeSshKey> {
    use russh::keys::{Algorithm, PrivateKey, ssh_key::LineEnding};
    use std::{fs, io::ErrorKind, io::Write};
    let path = Path::new(directory).join("jcode_ssh");
    if !path.try_exists().map_err(err)? {
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).map_err(err)?;
        let encoded = key.to_openssh(LineEnding::LF).map_err(err)?;
        let mut file = tempfile::NamedTempFile::new_in(directory).map_err(err)?;
        file.write_all(encoded.as_bytes()).map_err(err)?;
        file.as_file().sync_all().map_err(err)?;
        if let Err(e) = file.persist_noclobber(&path) {
            if e.error.kind() != ErrorKind::AlreadyExists {
                return Err(err(e.error));
            }
        }
    }
    let key = zeroize::Zeroizing::new(fs::read_to_string(path).map_err(err)?);
    NativeSshKey::from_openssh(&key).map_err(host_error)
}
#[uniffi::export]
pub fn jcode_ssh_public_key(directory: String) -> Result<String> {
    Ok(ssh_key(&directory)?.public_openssh().to_owned())
}

#[derive(uniffi::Object)]
pub struct JcodeHost {
    conn: Connection,
    catalog: JcodeClient,
}

#[uniffi::export]
impl JcodeHost {
    #[uniffi::constructor]
    pub fn new(directory: String, target: String) -> Result<Arc<Self>> {
        let target = target.trim();
        let address = match target.parse::<EndpointId>() {
            Ok(id) => EndpointAddr::new(id),
            Err(_) => EndpointAddr::from(
                target
                    .parse::<EndpointTicket>()
                    .map_err(|_| err("Enter a Jcode endpoint ID or Iroh ticket"))?,
            ),
        };
        let builder =
            Endpoint::builder(presets::N0).secret_key(identity(&directory)?.into_secret_key());
        let conn = Connection::Iroh(IrohConnection::dial(builder, address).map_err(host_error)?);
        let catalog = client(&conn)?;
        Ok(Arc::new(Self { conn, catalog }))
    }

    #[uniffi::constructor]
    pub fn ssh(
        directory: String,
        ip: String,
        port: u16,
        user: String,
        host_key: String,
    ) -> Result<Arc<Self>> {
        let options = NativeSshOptions {
            address: ip
                .trim()
                .parse()
                .map_err(|_| err("Enter an IPv4 or IPv6 address"))?,
            port,
            user: user.trim().into(),
            host_keys: vec![host_key.trim().into()],
            key: ssh_key(&directory)?,
            remote_binary: "jcode".into(),
            connect_timeout: Duration::from_secs(20),
            request_timeout: Some(Duration::from_secs(20)),
            client_name: "zeron-android".into(),
            keepalive_interval: Some(Duration::from_secs(30)),
        };
        let conn = Connection::Ssh(Box::new(options));
        let catalog = client(&conn)?;
        Ok(Arc::new(Self { conn, catalog }))
    }
    pub fn fork(&self, id: String) -> Result<JcodeSession> {
        self.catalog
            .fork_session(&id)
            .map(Into::into)
            .map_err(host_error)
    }
    pub fn restore(&self, id: String) -> Result<()> {
        self.catalog.restore_session(&id).map_err(host_error)
    }
    pub fn sessions(&self) -> Result<Vec<JcodeSession>> {
        let mut sessions = self
            .catalog
            .list_sessions_with_options(true, None)
            .map_err(host_error)?;
        sessions.sort_by_key(|s| std::cmp::Reverse(s.last_active_at_ms.or(s.updated_at_ms)));
        Ok(sessions.into_iter().map(Into::into).collect())
    }
    pub fn create(&self, directory: Option<String>) -> Result<JcodeSession> {
        self.catalog
            .create_session(directory)
            .map(Into::into)
            .map_err(host_error)
    }
    pub fn rename(&self, id: String, title: String) -> Result<()> {
        self.catalog
            .rename_session(&id, Some(title))
            .map_err(host_error)
    }
    pub fn archive(&self, id: String) -> Result<()> {
        self.catalog.archive_session(&id).map_err(host_error)
    }
    pub fn open(&self, id: String) -> Result<Arc<JcodeChat>> {
        let client = client(&self.conn)?;
        let stream = client.events(Some(&id));
        let info = client.attach_session(&id).map_err(host_error)?;
        let mut feed = Feed::default();
        feed.state.title = info.title.filter(|title| !title.trim().is_empty());
        feed.status(&info.status);
        feed.bootstrap(&client, &stream, &id)?;
        Ok(Arc::new(JcodeChat {
            client,
            id,
            directory: info.working_dir,
            reader: Mutex::new((stream, feed)),
        }))
    }
}

#[derive(Clone, uniffi::Record)]
pub struct JcodeOption {
    label: String,
    description: String,
}
#[derive(Clone, uniffi::Record)]
pub struct JcodeApproval {
    server: String,
    tool: String,
    arguments: String,
    worker: Option<String>,
}
#[derive(uniffi::Record)]
pub struct JcodeSkill {
    name: String,
    origin: String,
    description: String,
}
#[derive(Clone, uniffi::Record)]
pub struct JcodeQuestion {
    text: String,
    choices: Vec<JcodeOption>,
    multiple: bool,
    other: bool,
}
#[derive(Clone, uniffi::Record)]
pub struct JcodePrompt {
    id: String,
    revision: Option<u64>,
    approval: Option<JcodeApproval>,
    questions: Vec<JcodeQuestion>,
    unsupported: bool,
}
#[derive(uniffi::Record)]
pub struct JcodeReply {
    selected: Vec<String>,
    other: Option<String>,
}
#[derive(Clone, uniffi::Record)]
pub struct JcodeQueued {
    id: String,
    text: String,
    steering: bool,
    editing: bool,
    attachments: u32,
}
#[derive(Clone, Default, uniffi::Record)]
pub struct JcodeState {
    title: Option<String>,
    working: bool,
    prompt: Option<JcodePrompt>,
    queued: Vec<JcodeQueued>,
    confirmed: Option<String>,
    error: Option<String>,
    empty: bool,
    has_earlier: bool,
    model_revision: i64,
}
#[derive(uniffi::Record)]
pub struct JcodeModels {
    names: Vec<String>,
    current: Option<String>,
    effort: Option<String>,
    efforts: Vec<String>,
    speed: String,
    speeds: Vec<String>,
    account: Option<String>,
}

#[derive(uniffi::Object)]
pub struct JcodeChat {
    client: JcodeClient,
    id: String,
    directory: Option<String>,
    reader: Mutex<(EventStream, Feed)>,
}

#[uniffi::export]
impl JcodeChat {
    /// A single reader performs bounded drains and submits immutable entries to
    /// Zeron's existing text/layout worker. Idle polls do not trigger layout.
    pub fn poll(
        &self,
        view: Arc<TranscriptView>,
        pending_id: Option<String>,
    ) -> Result<JcodeState> {
        let mut guard = self.reader.lock().map_err(err)?;
        let (stream, feed) = &mut *guard;
        if self.client.is_closed() {
            return Err(err("Disconnected from Jcode. Reconnect to resume."));
        }
        for i in 0..128 {
            let timeout = if i == 0 && !feed.dirty {
                Duration::from_millis(180)
            } else {
                Duration::ZERO
            };
            let Some(event) = stream.next_timeout(timeout) else {
                break;
            };
            feed.event(event, false);
        }
        if feed.dirty {
            view.set_input(TranscriptInput {
                entries: feed.rows.clone(),
                working: feed.state.working,
                streaming: feed.state.working,
                ..Default::default()
            });
            feed.dirty = false;
        }
        feed.state.empty = feed.rows.is_empty();
        feed.state.prompt = feed.prompts.first().cloned();
        let mut state = feed.state.clone();
        // A replayed history row or the live queue can prove acceptance after
        // a lost response. Never match by text or by position in the queue.
        state.confirmed = pending_id
            .filter(|id| feed.retired.contains(id) || state.queued.iter().any(|row| row.id == *id));
        feed.state.error = None;
        Ok(state)
    }
    pub fn earlier(&self) -> Result<()> {
        let Some(before) = self.reader.lock().map_err(err)?.1.before.clone() else {
            return Ok(());
        };
        let page = self
            .client
            .get_history_page(&self.id, Some(before.clone()))
            .map_err(host_error)?;
        let mut reader = self.reader.lock().map_err(err)?;
        let feed = &mut reader.1;
        if feed.before.as_ref() == Some(&before) {
            feed.prepend(page, &self.id);
        }
        Ok(())
    }
    pub fn image(&self, reference: String) -> Result<Option<String>> {
        let data = self
            .reader
            .lock()
            .map_err(err)?
            .1
            .images
            .get(&reference)
            .cloned();
        // Only fetch handles supplied by the server in the image collection.
        // No transcript text can initiate a request.
        match data.as_deref().and_then(|s| s.strip_prefix("jcode-lazy:")) {
            Some(key) => self
                .client
                .get_history_image(&self.id, key)
                .map(Some)
                .map_err(host_error),
            None => Ok(data),
        }
    }
    pub fn send(
        &self,
        text: String,
        image: Vec<String>,
        skill: Option<String>,
        mode: String,
        request: String,
    ) -> Result<()> {
        // QueuePrompt also starts an idle session. Its stable client ID makes
        // retry safe if the connection fails between acceptance and the reply.
        let delivery = match mode.as_str() {
            "steer" => api::QueuedPromptMode::Steer,
            "queue" | "send" | "interrupt" => api::QueuedPromptMode::Queue,
            _ => return Err(err("Unknown send mode")),
        };
        if mode == "interrupt" && !self.client.supports("queued_prompt_batch_interrupt_v1") {
            return Err(err(
                "This host cannot interrupt a turn with a queued message",
            ));
        }
        self.client
            .queue_prompt(
                &self.id,
                api::QueuedPrompt {
                    client_id: request.clone(),
                    content: text,
                    images: image
                        .into_iter()
                        .map(|data| ("image/jpeg".into(), data))
                        .collect(),
                    attachments: vec![],
                    mode: delivery,
                    active_skill: skill,
                    editing: false,
                },
            )
            .map_err(host_error)?;
        if mode == "interrupt" {
            // Only the accepted replacement may interrupt. If the host already
            // consumed it, do not stop whatever it is running now.
            self.deliver_queued(request, mode)?;
        }
        Ok(())
    }
    pub fn deliver_queued(&self, id: String, mode: String) -> Result<()> {
        if mode == "interrupt" {
            return self
                .client
                .interrupt_queued_prompts(&self.id, vec![id])
                .map_err(host_error);
        }
        let mode = match mode.as_str() {
            "queue" => api::QueuedPromptMode::Queue,
            "steer" => api::QueuedPromptMode::Steer,
            _ => return Err(err("Unknown delivery mode")),
        };
        self.client
            .set_queued_prompt_mode(&self.id, &id, mode)
            .map_err(host_error)
    }
    pub fn reorder_queued(&self, order: Vec<String>, request: String) -> Result<()> {
        self.client
            .reorder_queued_prompts(&self.id, &request, order)
            .map_err(host_error)
    }
    pub fn hold_queued(&self, id: String, request: String, editing: bool) -> Result<()> {
        self.client
            .set_queued_prompt_editing(&self.id, &request, &id, editing)
            .map_err(host_error)
    }
    pub fn edit_queued(
        &self,
        id: String,
        request: String,
        original: String,
        text: String,
    ) -> Result<()> {
        // Only the text crosses the mobile editor. Preserve files and photos
        // from the authoritative held prompt; deleting a paste marker removes
        // just its anchored text, never another paste of the same size.
        let current = self
            .client
            .get_queued_prompts(&self.id)
            .map_err(host_error)?
            .into_iter()
            .find(|row| row.client_id == id && row.editing && row.content == original)
            .ok_or_else(|| err("This message changed. Reopen it before saving."))?;
        let mut keep = Vec::new();
        for file in current.attachments {
            if let api::Attachment::PastedText {
                anchor: Some(anchor),
                ..
            } = &file
            {
                match text
                    .matches(&jcode_session_types::paste_marker(*anchor))
                    .count()
                {
                    0 => continue,
                    1 => (),
                    _ => return Err(err("Each paste can appear only once.")),
                }
            }
            keep.push(file);
        }
        match self
            .client
            .edit_queued_prompt_with_attachments(
                &self.id,
                &request,
                &id,
                text,
                current.images,
                keep,
            )
            .map_err(host_error)?
        {
            api::QueuedPromptEditOutcome::Edited => Ok(()),
            api::QueuedPromptEditOutcome::InFlight => Err(err("This message is being delivered.")),
            _ => Err(err("This message is no longer queued.")),
        }
    }
    pub fn remove_queued(&self, id: String, request: String) -> Result<()> {
        match self
            .client
            .remove_queued_prompt(&self.id, &request, &id)
            .map_err(host_error)?
        {
            api::QueuedPromptRemovalOutcome::InFlight => {
                Err(err("This message is being delivered"))
            }
            api::QueuedPromptRemovalOutcome::Removed
            | api::QueuedPromptRemovalOutcome::AlreadyDelivered
            | api::QueuedPromptRemovalOutcome::NotFound => {
                self.reader.lock().map_err(err)?.1.retire([id]);
                Ok(())
            }
        }
    }
    pub fn stop(&self) -> Result<()> {
        self.client.cancel(&self.id).map_err(host_error)
    }
    pub fn models(&self) -> Result<JcodeModels> {
        let (names, current) = self.client.list_models(&self.id).map_err(host_error)?;
        let info = self.client.get_runtime_info(&self.id).ok();
        let current = info.as_ref().and_then(|r| r.model.clone()).or(current);
        let route = info.as_ref().and_then(|r| {
            r.routes.iter().find(|route| {
                route.available
                    && Some(&route.model) == current.as_ref()
                    && r.provider.as_ref().is_none_or(|p| p == &route.provider)
            })
        });
        let efforts = route
            .and_then(|r| r.reasoning_efforts.clone())
            .unwrap_or_default();
        let effort = info.as_ref().and_then(|r| r.reasoning_effort.clone());
        let account = info.as_ref().and_then(|r| r.account_label.clone());
        let speed = info
            .as_ref()
            .map(|r| format!("{:?}", r.speed_mode))
            .unwrap_or_default();
        let speeds = info
            .iter()
            .flat_map(|r| r.speed_options.iter())
            .filter(|s| s.availability == api::SpeedAvailability::Available)
            .map(|s| format!("{:?}", s.mode))
            .collect();
        Ok(JcodeModels {
            names,
            current,
            efforts,
            effort,
            speed,
            speeds,
            account,
        })
    }
    pub fn speed(&self, mode: String) -> Result<()> {
        let mode = match mode.as_str() {
            "Fast" => api::SpeedMode::Fast,
            "Ultrafast" => api::SpeedMode::Ultrafast,
            "Standard" => api::SpeedMode::Standard,
            _ => return Err(err("Invalid speed")),
        };
        self.client
            .set_speed_mode(mode)
            .map(drop)
            .map_err(host_error)
    }
    pub fn details(&self, section: String) -> Result<String> {
        let command = match section.as_str() {
            "Usage" => api::RuntimeCommand::Usage,
            "Context" => api::RuntimeCommand::Context,
            "Agents" => api::RuntimeCommand::Swarm,
            "Tasks" => {
                let tasks = self.client.todo_state(&self.id).map_err(host_error)?;
                let mut rows: Vec<_> = tasks
                    .todos
                    .into_iter()
                    .map(|t| format!("{} · {}", t.status, t.content))
                    .collect();
                rows.extend(
                    tasks
                        .running_background_tasks
                        .into_iter()
                        .map(|id| format!("Running · {id}")),
                );
                return Ok(if rows.is_empty() {
                    "No active tasks".into()
                } else {
                    rows.join("\n\n")
                });
            }
            _ => return Err(err("Unknown section")),
        };
        self.client
            .runtime_command(&self.id, command, vec![])
            .map(|r| r.message)
            .map_err(host_error)
    }
    pub fn model(&self, name: String) -> Result<()> {
        self.client.set_model(&self.id, &name).map_err(host_error)
    }
    pub fn effort(&self, level: String) -> Result<()> {
        self.client
            .set_reasoning_effort(&self.id, &level)
            .map_err(host_error)
    }
    pub fn skills(&self) -> Result<Vec<JcodeSkill>> {
        Ok(self
            .client
            .list_draft_skills(self.directory.as_deref())
            .map_err(host_error)?
            .into_iter()
            .filter_map(|s| {
                let name = s["name"].as_str()?.trim();
                let mut sources = ["package", "source"]
                    .into_iter()
                    .filter_map(|key| s[key].as_str())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                sources.dedup();
                (!name.is_empty()).then(|| JcodeSkill {
                    name: name.to_owned(),
                    origin: sources.join(" · "),
                    description: s["description"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect())
    }
    pub fn files(&self, query: String) -> Result<Vec<String>> {
        self.client
            .find_files(&self.id, &query, Some(100))
            .map_err(host_error)
    }
    pub fn answer(
        &self,
        id: String,
        revision: Option<u64>,
        replies: Vec<JcodeReply>,
    ) -> Result<()> {
        let prompt = self
            .reader
            .lock()
            .map_err(err)?
            .1
            .prompts
            .iter()
            .find(|p| p.id == id && p.revision == revision)
            .cloned()
            .ok_or_else(|| err("This question has changed"))?;
        if prompt.unsupported {
            return Err(err("Answer this form on Desktop"));
        }
        {
            if prompt.approval.is_some()
                && !matches!(replies.as_slice(),
                [answer] if answer.other.is_none() && matches!(answer.selected.as_slice(),
                [choice] if prompt.questions[0].choices.iter().any(|offered| &offered.label == choice)))
            {
                return Err(err("Select an offered approval option"));
            }
            if replies.len() != prompt.questions.len() {
                return Err(err("Answer every question"));
            }
            let answers = replies
                .into_iter()
                .map(|r| AskAnswer {
                    selected: r.selected,
                    other: r.other,
                    ..Default::default()
                })
                .collect();
            self.client
                .respond_to_ask(
                    &self.id,
                    &id,
                    AskResponse {
                        answers: Some(answers),
                        revision,
                        ..Default::default()
                    },
                )
                .map_err(host_error)?;
        }
        self.reader
            .lock()
            .map_err(err)?
            .1
            .prompts
            .retain(|p| p.id != id || p.revision != revision);
        Ok(())
    }
}

#[derive(Default)]
struct Feed {
    before: Option<String>,
    retired: HashSet<String>,
    images: HashMap<String, String>,
    inputs: HashMap<String, String>,
    rows: Vec<Arc<SessionMessageEntry>>,
    state: JcodeState,
    prompts: Vec<JcodePrompt>,
    serial: u64,
    active: Option<String>,
    dirty: bool,
}
// The Harness can concatenate its separate image annotation directly onto
// the last text block. Preserve prose and unrecognised markers verbatim.
fn prompt_with_images(text: &str, refs: &[String]) -> String {
    let body = text
        .trim_end()
        .rsplit_once("Attached session images: ")
        .filter(|(_, ids)| {
            let mut markers = ids.split(", ");
            markers.clone().count() <= refs.len()
                && markers.all(|m| {
                    m.strip_prefix("[#")
                        .and_then(|v| v.strip_suffix(']'))
                        .is_some_and(jcode_sdk::transcript::is_session_image_id)
                })
        })
        .map_or(text, |(body, _)| body.trim_end());
    zeron_client::attachments::with_attachments(body, refs)
}
impl Feed {
    // Receipts can arrive before the corresponding queue snapshot. Keep
    // retired client IDs scoped to this chat so stale snapshots cannot
    // resurrect a delivered prompt or remove another with the same text.
    fn retire(&mut self, ids: impl IntoIterator<Item = String>) {
        for id in ids {
            self.retired.insert(id);
        }
        self.state.queued.retain(|q| !self.retired.contains(&q.id));
    }
    fn queue(&mut self, prompts: Vec<api::QueuedPrompt>) {
        self.state.queued.clear();
        for p in prompts {
            if self.retired.contains(&p.client_id) {
                continue;
            }
            let attachments = (p.images.len() + p.attachments.len()) as u32;
            self.state.queued.push(JcodeQueued {
                id: p.client_id,
                text: p.content,
                steering: p.mode == api::QueuedPromptMode::Steer,
                editing: p.editing,
                attachments,
            });
        }
    }
    fn status(&mut self, status: &str) {
        // A session announcement can replay after the processing snapshot.
        if status == "attached" {
            return;
        }
        self.state.working = matches!(
            status,
            "running"
                | "generating"
                | "tool_running"
                | "working"
                | "busy"
                | "processing"
                | "thinking"
                | "streaming"
                | "waiting"
                | "tool"
                | "executing"
        );
        self.dirty = true;
    }
    fn store_image(&mut self, data: String) -> String {
        // Transcript widgets share a process-wide cache. Never key by a path,
        // ordinal or session name that can recur on a different machine.
        let reference = format!("jcode-{:032x}.jpg", rand::random::<u128>());
        self.images.insert(reference.clone(), data);
        reference
    }
    fn user_images(&mut self, original: &str, content: &str, ids: Vec<String>, ordinals: &[usize]) {
        if !jcode_sdk::transcript::valid_user_images(&ids, ordinals)
            || self.images.values().any(|value| {
                value
                    .strip_prefix("jcode-lazy:")
                    .is_some_and(|key| ids.iter().any(|id| id == key))
            })
        {
            return;
        }
        // Direct sends and queue deliveries both issue this typed receipt.
        // A queue snapshot can miss an in-flight prompt entirely. A photo
        // without a caption also has no PeerUserMessage to attach it to.
        let target = if original.trim().is_empty() {
            None
        } else {
            // The receipt follows its own input. Do not search past a reply
            // or let an earlier text-only message shadow the latest caption.
            let Some((index, _)) = self.rows.iter().enumerate().rev()
                .take_while(|(_, row)| row.role == MessageRole::User && row.id.starts_with("local-"))
                .find(|(_, row)| matches!(row.parts.as_slice(), [MessagePart::Text { text, .. }] if text == original || text == content))
            else { return };
            Some(index)
        };
        let refs = ids
            .into_iter()
            .map(|id| self.store_image(format!("jcode-lazy:{id}")))
            .collect::<Vec<_>>();
        let body = prompt_with_images(original, &refs);
        if let Some(index) = target {
            if let [MessagePart::Text { text, .. }] =
                Arc::make_mut(&mut self.rows[index]).parts.as_mut_slice()
            {
                *text = body;
                self.dirty = true;
            }
        } else {
            self.text(true, body, None, false);
        }
    }
    fn picture(&mut self, reference: String) {
        let mut row = entry(reference.clone(), false);
        row.parts.push(MessagePart::Image {
            id: "preview".into(),
            path: reference,
            name: "Image".into(),
            mime_type: "image/jpeg".into(),
        });
        self.rows.push(Arc::new(row));
        self.dirty = true;
    }
    fn bootstrap(&mut self, client: &JcodeClient, stream: &EventStream, id: &str) -> Result<()> {
        let (page, preceding) = stream
            .history_page_snapshot(client, id)
            .map_err(host_error)?;
        self.prepend(page, id);
        for event in preceding {
            self.event(event, true);
        }
        if client.supports("queued_prompts")
            && let Ok(prompts) = client.get_queued_prompts(id)
        {
            self.queue(prompts);
        }
        Ok(())
    }
    // Loading older history must not truncate the stream, reset the active
    // message, or unpin the row the user is reading.
    fn prepend(&mut self, page: jcode_sdk::HistoryPage, id: &str) {
        let newer = std::mem::take(&mut self.rows);
        self.before = page.before;
        self.state.has_earlier = self.before.is_some();
        self.serial += 1;
        let batch = self.serial;
        let mut user_images: HashMap<usize, Vec<String>> = HashMap::new();
        let mut at: HashMap<usize, Vec<String>> = HashMap::new();
        let count = page.messages.len();
        for image in page.images {
            if image.data.is_empty() {
                continue;
            }
            let reference = self.store_image(image.data);
            match image.anchor {
                Some(api::RenderedImageAnchor::UserPrompt { ordinal }) => {
                    user_images.entry(ordinal).or_default().push(reference)
                }
                _ => at
                    .entry(image.history_message_index.unwrap_or(count).min(count))
                    .or_default()
                    .push(reference),
            }
        }
        let mut ordinal = 0;
        for (index, mut m) in page.messages.into_iter().enumerate() {
            for reference in at.remove(&index).unwrap_or_default() {
                self.picture(reference)
            }
            if m.role == "user" {
                // Session-scoped persisted queue receipts carry a JSON array
                // followed by timing and row fields.
                if let Some(receipt) =
                    m.id.as_deref()
                        .and_then(|row| row.strip_prefix(id))
                        .and_then(|row| row.strip_prefix(":queued:"))
                    && let Some(Ok(ids)) = serde_json::Deserializer::from_str(receipt)
                        .into_iter::<Vec<String>>()
                        .next()
                {
                    self.retire(ids);
                }
                jcode_session_types::expand_stored_pastes(&mut m.content, &m.attachments);
                if let Some(refs) = user_images.remove(&ordinal) {
                    m.content = prompt_with_images(&m.content, &refs);
                }
                ordinal += 1;
            }
            let key = format!("history-{batch}-{index}-{}", m.id.unwrap_or_default());
            let mut row = entry(key, m.role == "user");
            row.created_at = m.timestamp_ms.unwrap_or_default() as _;
            if let Some(t) = m.tool {
                tool(
                    &mut row,
                    t.id,
                    t.name,
                    Some(t.input),
                    Some((m.content, t.is_error)),
                );
            } else if !m.content.is_empty() {
                row.parts.push(MessagePart::Text {
                    id: "t0".into(),
                    text: m.content,
                });
            } else {
                continue;
            }
            self.rows.push(Arc::new(row));
        }
        for reference in at.remove(&count).unwrap_or_default() {
            self.picture(reference)
        }
        self.rows.extend(newer);
        self.dirty = true;
    }
    fn text(&mut self, user: bool, text: String, message: Option<String>, replace: bool) {
        if user
            && self.state.title.is_none()
            && self.rows.is_empty()
            && let Some(first) = text.trim().lines().next()
        {
            self.state.title = Some(first.chars().take(100).collect());
        }
        self.dirty = true;
        let key = message
            .map(|id| format!("stream-{id}"))
            .or_else(|| if user { None } else { self.active.clone() })
            .unwrap_or_else(|| {
                self.serial += 1;
                format!("local-{}", self.serial)
            });
        self.active = (!user).then(|| key.clone());
        if replace && text.is_empty() {
            self.rows.retain(|r| r.id != key);
            return;
        }
        let row = if let Some(i) = self.rows.iter().rposition(|r| r.id == key) {
            Arc::make_mut(&mut self.rows[i])
        } else {
            self.rows.push(Arc::new(entry(key, user)));
            Arc::make_mut(self.rows.last_mut().unwrap())
        };
        if replace {
            row.parts.clear()
        }
        if !user {
            row.status = Some(MessageStatus::Streaming);
        }
        fold_event_into_parts(&mut row.parts, &AgentEvent::TextDelta { text });
    }
    fn event(&mut self, event: ApiEvent, snapshot: bool) {
        match event {
            // The stream is scoped to this chat. Invalidate the same snapshot
            // used by the composer and picker, without reloading for each poll
            // or for the Models and RuntimeInfo replies to that reload.
            ApiEvent::ModelInfo { .. }
            | ApiEvent::ModelSwitch {
                state: api::ModelSwitchState::Applied,
                ..
            }
            | ApiEvent::SpeedModeChanged { .. } => self.state.model_revision += 1,
            ApiEvent::SessionRenamed {
                display_title,
                title,
                ..
            } => {
                self.state.title = Some(if display_title.trim().is_empty() {
                    title
                        .filter(|title| !title.trim().is_empty())
                        .unwrap_or_else(|| "New chat".into())
                } else {
                    display_title
                });
            }
            ApiEvent::SessionStatus { status, .. } => self.status(&status),
            ApiEvent::TurnDone { .. } => {
                // The ordered live stream already carries completed messages.
                // Keep the pages the reader loaded instead of downloading the
                // entire session again on every turn.
                if let Some(key) = self.active.take()
                    && let Some(row) = self.rows.iter_mut().rev().find(|row| row.id == key)
                {
                    Arc::make_mut(row).status = Some(MessageStatus::Complete);
                }
                self.inputs.clear();
                self.status("idle");
            }
            ApiEvent::Error { message, .. } => self.state.error = Some(message),
            ApiEvent::QueuedPrompts { prompts, .. } => self.queue(prompts),
            ApiEvent::QueuedPromptRemoved {
                prompt_id,
                outcome: api::QueuedPromptRemovalOutcome::Removed,
                ..
            } => self.retire([prompt_id]),
            ApiEvent::SoftInterruptInjected {
                client_ids,
                content,
                point,
                display_role,
                author,
                ..
            } => {
                let role = author.and_then(|a| a.label()).or(display_role);
                let user = jcode_sdk::transcript::confirms_input(role.as_deref());
                let live = !snapshot && point != "already_delivered";
                if user {
                    self.retire(client_ids);
                }
                if live && let Some(text) = content.filter(|s| !s.trim().is_empty()) {
                    self.text(user, text, None, false);
                }
            }
            ApiEvent::TurnStopped {
                reason, message, ..
            } => {
                self.status("idle");
                self.active = None;
                if !matches!(reason, jcode_sdk::TurnStopReason::Interrupted) {
                    self.state.error = Some(message);
                }
            }
            ApiEvent::AskRequest {
                request_id,
                questions,
                kind,
                revision,
                body,
                ..
            } => {
                use jcode_session_types::AskKind;
                if self
                    .prompts
                    .iter()
                    .any(|p| p.id == request_id && p.revision.unwrap_or(0) >= revision.unwrap_or(0))
                {
                    return;
                }
                self.prompts.retain(|p| p.id != request_id);
                let approval = match (kind, questions.as_slice()) {
                    (AskKind::McpApproval | AskKind::WorkerMcpApproval, [q])
                        if !q.multi_select && !q.allow_other =>
                    {
                        q.approval
                            .as_ref()
                            .filter(|a| {
                                !a.choices.is_empty()
                                    && a.choices.len() == q.options.len()
                                    && a.choices
                                        .iter()
                                        .zip(&q.options)
                                        .all(|(c, opt)| c.label() == opt.label)
                                    && a.choices.iter().collect::<HashSet<_>>().len()
                                        == a.choices.len()
                            })
                            .map(|a| JcodeApproval {
                                server: a.server.clone(),
                                tool: a.tool.clone(),
                                arguments: serde_json::to_string_pretty(&a.arguments)
                                    .expect("JSON value"),
                                worker: a.worker.clone(),
                            })
                    }
                    _ => None,
                };
                // Owner-only, computer use, custom views and untyped approvals
                // never become plain choice buttons on a remote phone.
                let ordinary = kind.is_question() && questions.iter().all(|q| q.approval.is_none());
                let unsupported =
                    body.is_some() || questions.is_empty() || (!ordinary && approval.is_none());
                let questions = questions
                    .into_iter()
                    .map(|q| JcodeQuestion {
                        text: q.question,
                        choices: q
                            .options
                            .into_iter()
                            .map(|o| JcodeOption {
                                label: o.label,
                                description: o.description.unwrap_or_default(),
                            })
                            .collect(),
                        multiple: q.multi_select,
                        other: q.allow_other,
                    })
                    .collect();
                self.prompts.push(JcodePrompt {
                    id: request_id,
                    approval,
                    questions,
                    revision,
                    unsupported,
                });
            }
            ApiEvent::AskClosed { request_id, .. } => self.prompts.retain(|p| p.id != request_id),
            _ if snapshot => (),
            ApiEvent::PeerUserMessage { content, .. } => self.text(true, content, None, false),
            ApiEvent::UserImageIds {
                original_content,
                content,
                image_ids,
                image_ordinals,
                ..
            } => {
                self.user_images(&original_content, &content, image_ids, &image_ordinals);
            }
            ApiEvent::TextDelta {
                text, message_id, ..
            } => self.text(false, text, message_id, false),
            ApiEvent::TextReplace {
                text, message_id, ..
            } => self.text(false, text, message_id, true),
            ApiEvent::TextDone { message_id, .. } => {
                let key = message_id
                    .map(|id| format!("stream-{id}"))
                    .or_else(|| self.active.clone());
                if let Some(row) = self
                    .rows
                    .iter_mut()
                    .rev()
                    .find(|r| Some(&r.id) == key.as_ref())
                {
                    Arc::make_mut(row).status = Some(MessageStatus::Complete);
                    self.dirty = true;
                }
                if key == self.active {
                    self.active = None
                }
            }
            ApiEvent::SidePaneImages { images, .. } => {
                for image in images {
                    if !image.data.is_empty() {
                        let reference = self.store_image(image.data);
                        self.picture(reference)
                    }
                }
            }
            ApiEvent::ToolInputDelta { call_id, delta, .. } => {
                let input = self.inputs.entry(call_id).or_default();
                if input.len() + delta.len() <= 512 * 1024 {
                    input.push_str(&delta)
                }
            }
            ApiEvent::ToolStart { call_id, name, .. } => self.call(call_id, name, None),
            ApiEvent::ToolDone {
                call_id,
                name,
                output,
                error,
                ..
            } => {
                let failed = error.is_some();
                self.call(call_id, name, Some((error.unwrap_or(output), failed)));
            }
            _ => (),
        }
    }
    fn call(&mut self, id: String, name: String, result: Option<(String, bool)>) {
        let key = format!("call-{id}");
        let mut row = entry(key.clone(), false);
        let input = if result.is_some() {
            self.inputs
                .remove(&id)
                .and_then(|data| serde_json::from_str(&data).ok())
        } else {
            None
        };
        tool(&mut row, id, name, input, result);
        if let Some(old) = self.rows.iter_mut().rev().find(|r| r.id == key) {
            *old = Arc::new(row);
        } else {
            self.rows.push(Arc::new(row));
        }
        self.dirty = true;
    }
}
fn entry(id: String, user: bool) -> SessionMessageEntry {
    SessionMessageEntry {
        id,
        role: if user {
            MessageRole::User
        } else {
            MessageRole::Assistant
        },
        created_at: 0,
        device_id: String::new(),
        status: Some(MessageStatus::Complete),
        continuation_of: None,
        duration_ms: None,
        parts: vec![],
    }
}
fn tool(
    row: &mut SessionMessageEntry,
    id: String,
    name: String,
    input: Option<serde_json::Value>,
    result: Option<(String, bool)>,
) {
    use jcode_session_types::assistant_text::{USER_RESPONSE_SHOWN, USER_RESPONSE_TOOL};

    // Both live completions and stored history use this path. The tool
    // receipt is not the answer, and failed calls remain inspectable.
    if name == USER_RESPONSE_TOOL
        && let Some((receipt, false)) = &result
        && !receipt.starts_with("Desktop is disconnected.")
    {
        let stored = input.as_ref().unwrap_or(&serde_json::Value::Null);
        let decoded = stored.as_str().and_then(|s| serde_json::from_str(s).ok());
        let value = decoded.as_ref().unwrap_or(stored);
        let content = value["content"].as_str().or_else(|| {
            (value.is_null() && receipt != USER_RESPONSE_SHOWN).then_some(receipt.as_str())
        });
        if let Some(body) = content.filter(|s| !s.trim().is_empty()) {
            let title = value["title"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let text = match title {
                Some(t) => format!("### {}\n\n{body}", t.replace(['\r', '\n'], " ")),
                None => body.to_owned(),
            };
            row.parts.push(MessagePart::Text {
                id: "t0".into(),
                text,
            });
            return;
        }
    }
    let field = |key: &str| input.as_ref()?.get(key)?.as_str().map(str::to_owned);
    let call = match (
        name.as_str(),
        field("command"),
        field("path").or_else(|| field("file_path")),
    ) {
        ("bash" | "exec", Some(command), _) => ToolCall::Exec { command },
        ("read", _, Some(path)) => ToolCall::ReadFile { path },
        _ => ToolCall::Unknown { name, input },
    };
    fold_event_into_parts(
        &mut row.parts,
        &AgentEvent::ToolCall {
            id: id.clone(),
            call,
        },
    );
    if let Some((output, is_error)) = result {
        fold_event_into_parts(
            &mut row.parts,
            &AgentEvent::ToolResult {
                id,
                is_error,
                output: Some(output),
                diff: None,
                preview_paths: vec![],
                image_payloads: vec![],
                exit_code: None,
            },
        );
    }
}

#[test]
fn responses_show_markdown_only_after_success() {
    let body = "**Verified**\n".repeat(40);
    let input = serde_json::json!({"content":body, "title":"Result"});
    for value in [input.clone(), serde_json::json!(input.to_string())] {
        for status in [None, Some(false), Some(true)] {
            let mut row = entry("answer".into(), false);
            tool(
                &mut row,
                "a".into(),
                "user_response".into(),
                Some(value.clone()),
                status.map(|failed| ("Shown to the user.".into(), failed)),
            );
            assert_eq!(
                matches!(row.parts.as_slice(), [MessagePart::Text {text, ..}] if *text == format!("### Result\n\n{body}")),
                status == Some(false),
            );
        }
    }
}
