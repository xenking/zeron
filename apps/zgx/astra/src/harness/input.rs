use super::*;
use api::{QueuedPrompt, QueuedPromptMode};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::unix::fs::OpenOptionsExt,
};

#[derive(Clone)]
pub(super) struct QueueMarkers {
    pub(super) root: PathBuf,
    pub(super) host: String,
}

impl QueueMarkers {
    fn marker(&self, session: &str, id: &str) -> PathBuf {
        let mut hash = Sha256::new();
        for field in [self.host.as_str(), session, id] {
            hash.update((field.len() as u64).to_le_bytes());
            hash.update(field.as_bytes());
        }
        self.root.join(format!("removed-{:x}", hash.finalize()))
    }

    fn contains(&self, session: &str, id: &str) -> bool {
        self.marker(session, id).symlink_metadata().is_ok()
    }

    // Only explicit removals create an empty, opaque marker. Never write
    // submitted text, attachments, history or even the original IDs.
    fn remember(&self, session: &str, id: &str) -> Result {
        match OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(self.marker(session, id))
        {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(_) => Err("Removed, but could not save the local removal marker".into()),
        }
    }
}

pub(super) struct Sending {
    pub(super) started: Instant,
    text: String,
    pub(super) images: Option<Box<history_images::Pending>>,
    files: history_files::Files,
    queued: Option<QueuedPrompt>,
    interrupt: bool,
    context_folders: folders::Context,
    ack: Option<Receiver<sdk::Result<()>>>,
}

fn mode_named(mode: &str) -> Result<QueuedPromptMode> {
    match mode {
        "queue" => Ok(QueuedPromptMode::Queue),
        "steer" => Ok(QueuedPromptMode::Steer),
        "after_yield" => Ok(QueuedPromptMode::AfterYield),
        _ => Err("Invalid delivery mode".into()),
    }
}

fn key() -> String {
    format!("astra-{}", Uuid::new_v4())
}

pub(super) fn attach_files(
    images: &mut Vec<(String, String)>,
    attachments: &mut Vec<api::Attachment>,
    files: Vec<PathBuf>,
) -> Result {
    let mut budget: u64 = 32 * 1024 * 1024;
    for path in files {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Invalid file name")?;
        if !path.is_absolute() || !path.is_file() {
            return Err("Choose a regular file".into());
        }
        let file = File::open(&path).map_err(|e| e.to_string())?;
        let limit = budget.min(16 * 1024 * 1024);
        let mut bytes = Vec::new();
        file.take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        let size = bytes.len() as u64;
        if size > limit {
            return Err("Attachments are limited to 16 MiB each and 32 MiB together".into());
        }
        budget -= size;
        let mime = match path
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "png" => "image/png",
            "jpeg" | "jpg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "mov" => "video/quicktime",
            "mp4" => "video/mp4",
            "webm" => "video/webm",
            "txt" => "text/plain",
            "md" => "text/markdown",
            "pdf" => "application/pdf",
            "json" => "application/json",
            _ => "application/octet-stream",
        };
        let data = STANDARD.encode(bytes);
        if mime.starts_with("image/") || mime.starts_with("video/") {
            images.push((mime.into(), data));
        } else {
            attachments.push(api::Attachment::File {
                name: name.into(),
                mime: mime.into(),
                size,
                data: Some(data),
                path: None,
            });
        }
    }
    check_documents(attachments)
}

// New chips arrive in reading order. Queue drafts use a separate prefix so
// the ordinals of retained files, images, videos and pastes stay untouched.
pub(super) fn append_reply_files(
    text: String,
    files: Vec<ReplyFile>,
    prefix: &str,
    images: &mut Vec<(String, String)>,
    attachments: &mut Vec<api::Attachment>,
) -> Result<String> {
    if files.is_empty() {
        return Ok(text);
    }
    if files.len() > 8 || files.iter().map(|f| f.bytes.len()).sum::<usize>() > 20 << 20 {
        return Err("Choose up to eight files and 20 MiB together".into());
    }
    let mut video = images
        .iter()
        .filter(|(mime, _)| mime.starts_with("video/"))
        .count();
    let mut image = images
        .iter()
        .filter(|(mime, _)| mime.starts_with("image/"))
        .count();
    let mut documents = attachments
        .iter()
        .filter(|a| matches!(a, api::Attachment::File { .. }))
        .count();
    let mut labels = Vec::with_capacity(files.len());
    for file in files {
        let mime = file.mime(true)?;
        let data = STANDARD.encode(&file.bytes);
        labels.push(if mime.starts_with("image/") {
            image += 1;
            images.push((mime.into(), data));
            format!("[#image {image}]")
        } else if mime.starts_with("video/") {
            video += 1;
            images.push((mime.into(), data));
            format!("[video {video}]")
        } else {
            documents += 1;
            attachments.push(api::Attachment::File {
                name: file.name,
                mime: mime.into(),
                size: file.bytes.len() as u64,
                data: Some(data),
                path: None,
            });
            format!("[#file {documents}]")
        });
    }
    check_documents(attachments)?;
    // Resolve once, never replace inside a label generated in this pass.
    let mut next = 1;
    let mut tail = text.as_str();
    let mut out = String::with_capacity(text.len());
    const INVALID: &str = "Attachment order changed. Check the draft.";
    while let Some((before, rest)) = tail.split_once(prefix) {
        let (number, after) = rest.split_once(']').ok_or(INVALID)?;
        let n = number
            .parse::<usize>()
            .ok()
            .filter(|n| *n != 0 && *n <= next && *n <= labels.len())
            .ok_or(INVALID)?;
        if n == next {
            next += 1;
        }
        out.push_str(before);
        out.push_str(&labels[n - 1]);
        tail = after;
    }
    if next != labels.len() + 1 {
        return Err(INVALID.into());
    }
    out.push_str(tail);
    Ok(out)
}

// The daemon counts the original pasted text toward its document budget.
pub(super) fn check_documents(attachments: &[api::Attachment]) -> Result {
    let mut bytes = 0;
    for part in attachments {
        let size = match part {
            api::Attachment::File { size, .. } if *size > 10 << 20 => {
                return Err("File exceeds 10 MiB".into());
            }
            api::Attachment::File { size, .. } => *size,
            api::Attachment::PastedText { text, .. } => text.len() as u64,
            api::Attachment::Unknown => continue,
        };
        bytes += size;
        if bytes > 20 << 20 {
            return Err("Files and pasted text exceed 20 MiB together".into());
        }
    }
    Ok(())
}

impl Worker {
    pub(super) fn check_ack(&mut self) -> bool {
        self.check_ack_at(Instant::now())
    }

    pub(super) fn check_ack_at(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if let Some(sending) = &mut self.session.sending
            && let Some(reply) = sending.ack.as_ref().and_then(|rx| rx.try_recv().ok())
        {
            sending.ack = None;
            changed = true;
            match reply {
                Ok(()) => {
                    // A transport reply isn't a delivery receipt. Settle only
                    // from a matching queue entry or a stored message ID.
                    if let Err(error) = self.sync_queue() {
                        self.view.error = Some(error);
                    }
                }
                Err(e) => {
                    if matches!(e.kind, sdk::ErrorKind::Harness(_)) {
                        self.view.delivery = "Rejected".into();
                        self.session.sending = None;
                        self.view.unconfirmed_id = None;
                        self.view.retry_ready = false;
                    } else {
                        self.view.delivery = "Unconfirmed".into();
                    }
                    self.view.error = Some(reason(e));
                }
            }
        }
        if let Some(sending) = &self.session.sending
            && now.saturating_duration_since(sending.started) >= Duration::from_secs(15)
            && !self.view.retry_ready
        {
            self.view.delivery = "Unconfirmed".into();
            self.view.retry_ready = true;
            self.view.error = Some(
                "Delivery is unconfirmed. Check the session before taking further action.".into(),
            );
            return true;
        }
        changed
    }

    pub(super) fn accepted(&mut self) {
        if self
            .session
            .sending
            .as_ref()
            .is_some_and(|p| p.queued.is_none())
            && let Some(sent) = self.session.sending.take()
        {
            self.view.delivery = "Accepted".into();
            self.view.retry_ready = false;
            self.append("user", sent.text);
            let row = self.view.rows.last_mut().unwrap();
            // MessageAccepted has no row ID. Show names immediately and
            // enable reads only once history supplies the real owner.
            row.files = sent.files.project(&mut row.detail, None);
            if let Some(images) = sent.images {
                images.attach(row);
            }
            self.trace_accepted();
            self.session.observed_turn = self
                .view
                .rows
                .last()
                .map(|r| (Instant::now(), r.id.clone()));
            self.set_status("generating".into());
        }
    }

    pub(super) fn queue(&mut self, mut prompts: Vec<QueuedPrompt>) {
        // A snapshot may have been in flight when a delivery or removal was
        // confirmed. Client IDs are single-use within this attachment.
        let mut seen = HashSet::new();
        let markers = self
            .queue_markers
            .as_ref()
            .zip(self.view.session_id.as_deref());
        prompts.retain(|p| {
            !p.client_id.is_empty()
                && seen.insert(p.client_id.clone())
                && !self.session.retired_prompts.contains(&p.client_id)
                && !markers.is_some_and(|(m, sid)| m.contains(sid, &p.client_id))
        });
        self.view.queue = prompts
            .iter()
            .map(|p| Queued {
                pastes: pastes::extract(&p.attachments),
                id: p.client_id.clone(),
                text: p.content.clone(),
                mode: match p.mode {
                    QueuedPromptMode::Queue => "queue",
                    QueuedPromptMode::AfterYield => "after_yield",
                    QueuedPromptMode::Steer => "steer",
                }
                .into(),
                editing: p.editing,
                skill: p.active_skill.clone(),
                attachments: p.attachments.len() + p.images.len(),
                // Project names only. Editing still round-trips the server's
                // original ordered (MIME, bytes) pairs.
                media: p
                    .images
                    .iter()
                    .scan((0, 0), |(image, video), (mime, _)| {
                        Some(if mime.starts_with("video/") {
                            *video += 1;
                            format!("Video {video}")
                        } else if mime.starts_with("image/") {
                            *image += 1;
                            format!("Image {image}")
                        } else {
                            "Attachment".into()
                        })
                    })
                    .collect(),
            })
            .collect();
        self.session.prompts = prompts;
        if let Some(id) = self.view.unconfirmed_id.clone()
            && self.session.prompts.iter().any(|p| p.client_id == id)
        {
            self.view.delivery = "Queued".into();
            self.view.unconfirmed_id = None;
            self.view.retry_ready = false;
            self.view.error = None;
            // Take the intent exactly once. A receipt that beat this snapshot
            // retired the ID above. An unsuccessful interrupt must not restore
            // an already accepted draft or try to submit a second prompt.
            if self.session.sending.take().is_some_and(|s| s.interrupt)
                && self.view.running
                && let Err(error) = self.interrupt_batch(vec![id])
            {
                self.view.error = Some(format!(
                    "Message accepted. Interrupt not confirmed. {error}"
                ));
            }
        }
    }

    pub(super) fn queue_receipt(&mut self, row_id: &str) {
        // History IDs are <session>:queued:<JSON array>:<timestamp>:<dup>:<row>.
        // Only parse the stored ID, never prose or an ID from another session.
        if let Some(session) = self.view.session_id.as_deref()
            && let Some(receipt) = row_id
                .strip_prefix(session)
                .and_then(|s| s.strip_prefix(":queued:"))
            && let Some(Ok(ids)) = serde_json::Deserializer::from_str(receipt)
                .into_iter::<Vec<String>>()
                .next()
        {
            self.delivered(&ids);
        }
    }

    pub(super) fn delivered(&mut self, ids: &[String]) {
        self.session.retired_prompts.extend(ids.iter().cloned());
        if self
            .view
            .unconfirmed_id
            .as_ref()
            .is_some_and(|id| ids.contains(id))
        {
            self.view.delivery = "Delivered".into();
            self.view.unconfirmed_id = None;
            self.view.retry_ready = false;
            self.view.error = None;
            self.session.sending = None;
        }
        self.session.prompts.retain(|p| !ids.contains(&p.client_id));
        self.view.queue.retain(|p| !ids.contains(&p.id));
    }

    pub(super) fn sync_queue(&mut self) -> Result {
        self.supports("queued_prompts")?;
        let id = self.id()?.to_owned();
        let result = self
            .client
            .request(ApiRequest::GetQueuedPrompts {
                session_id: id.clone(),
            })
            .map_err(reason)?;
        let ApiEvent::QueuedPrompts {
            session_id,
            prompts,
        } = result.event
        else {
            return Err("Could not confirm the session queue".into());
        };
        if session_id != id {
            return Err("Queue response belongs to another session".into());
        }
        self.queue(prompts);
        Ok(())
    }

    fn enqueue(
        &mut self,
        prompt: QueuedPrompt,
        context_folders: folders::Context,
        reminder: Option<String>,
        interrupt: bool,
    ) -> Result {
        let id = self.id()?.to_owned();
        let client = self.client.clone();
        let current = self.current.clone();
        let generation = self.view.generation;
        let request = prompt.clone();
        let (tx, rx) = mpsc::channel();
        // Keep the worker responsive to snapshots and explicit removal while
        // this SDK request waits for a reply. A retry gets a fresh receiver.
        thread::Builder::new()
            .name("astra-queue-ack".into())
            .spawn(move || {
                if current.load(Ordering::Acquire) == generation && !client.is_closed() {
                    let _ = tx.send(client.queue_prompt_with_reminder(
                        &id,
                        request,
                        reminder.as_deref(),
                    ));
                }
            })
            .map_err(|e| e.to_string())?;
        self.view.delivery = "Submitting".into();
        self.view.unconfirmed_id = Some(prompt.client_id.clone());
        self.view.retry_ready = false;
        self.session.sending = Some(Sending {
            started: Instant::now(),
            text: String::new(),
            images: None,
            files: Default::default(),
            queued: Some(prompt),
            interrupt,
            context_folders,
            ack: Some(rx),
        });
        Ok(())
    }

    pub(super) fn submit(
        &mut self,
        text: String,
        mode: &str,
        skill: Option<String>,
        files: Vec<PathBuf>,
        cwd: Option<String>,
        pins: Vec<String>,
        pastes: Vec<pastes::Paste>,
        context_folders: folders::Context,
    ) -> Result {
        if self.view.skill_context.has_pending() {
            return Err("Wait for Jcode to confirm the mode change before sending.".into());
        }
        if !pins.is_empty() {
            self.supports("runtime_commands")?;
        }
        if self.view.rollout.is_some() {
            return Err("A checkpoint is holding this session".into());
        }
        if self.session.sending.is_some() {
            return Err("A submission is unconfirmed".into());
        }
        if text.trim().is_empty() && files.is_empty() {
            return Err("Enter a message or choose an attachment".into());
        }
        // Interrupt is an operation on an acknowledged prompt, not a fourth
        // wire mode. Never cancel a running turn before its replacement exists.
        let interrupt = mode == "interrupt" && self.view.running;
        let mode = match mode {
            "interrupt" if !interrupt => "send",
            "interrupt" => {
                self.supports("queued_prompt_batch_interrupt_v1")?;
                if self.client.supports("queued_prompt_fifo_v1") {
                    "queue"
                } else {
                    "after_yield"
                }
            }
            _ => mode,
        };
        let immediate = mode == "send";
        if self.view.route_blocked {
            return Err("Prompt held. Select a model again before sending.".into());
        }
        self.supports("sessions")?;
        if immediate {
            if self.view.running {
                return Err("Choose Queue or Steer during a turn".into());
            }
            if skill.is_some() {
                self.supports("skill_message_v1")?;
            }
        } else {
            self.supports("queued_prompts")?;
            if mode == "queue" {
                self.supports("queued_prompt_fifo_v1")?;
            }
            if skill.is_some() {
                self.supports("queued_prompt_active_skill")?;
            }
        }
        let reminder = context_folders.for_turn(
            self.local && !self.private && !self.view.read_only,
            self.view.working_dir.as_deref().or(cwd.as_deref()),
        )?;
        let pasted = pastes::to_wire(&text, pastes)?;
        let mut prompt = QueuedPrompt {
            client_id: key(),
            content: text,
            images: Vec::new(),
            attachments: pasted,
            mode: if immediate {
                QueuedPromptMode::AfterYield
            } else {
                mode_named(mode)?
            },
            active_skill: skill,
            editing: false,
        };
        attach_files(&mut prompt.images, &mut prompt.attachments, files)?;
        if !prompt.attachments.is_empty() {
            self.supports(api::FILE_ATTACHMENTS_CAPABILITY)?;
        }
        self.active()?;
        if self.view.session_id.is_none() {
            let cwd = cwd
                .filter(|p| Path::new(p).is_absolute() && !p.contains('\0'))
                .ok_or("Choose an absolute working directory")?;
            if self.local && !Path::new(&cwd).is_dir() {
                return Err("Working directory is unavailable".into());
            }
            let route = self.check_draft_route()?;
            self.active()?;
            let stream = self.client.events(None);
            let session = self
                .client
                .create_session(Some(cwd.clone()))
                .map_err(reason)?;
            if session.working_dir.as_deref() != Some(cwd.as_str()) {
                let _ = self.client.detach_session(&session.session_id);
                return Err("Server did not confirm the requested working directory".into());
            }
            // A new Desktop turn displays its tool calls as they run.
            self.full_history = true;
            self.bound(session, false, stream);
            self.apply_draft_route(route)?;
        }
        self.check_session_pin()?;
        self.active()?;
        for name in pins {
            self.apply_draft_pin(name)?;
            if self.view.skill_context.has_pending() {
                return Err("Mode pending. Send again after Jcode confirms the change.".into());
            }
        }
        if !immediate {
            return self.enqueue(prompt, context_folders, reminder, interrupt);
        }
        let session_id = self.id()?.to_owned();
        self.session.sending = Some(Sending {
            started: Instant::now(),
            text: pastes::expand(&prompt.content, &pastes::extract(&prompt.attachments)),
            images: history_images::Pending::new(&prompt),
            files: history_files::Files::pending(&prompt.attachments),
            queued: None,
            interrupt: false,
            context_folders: Default::default(),
            ack: None,
        });
        self.view.delivery = "Awaiting acceptance".into();
        let result = if let Some(active_skill) = prompt.active_skill {
            self.client.notify(ApiRequest::SendSkillMessage {
                session_id,
                content: prompt.content,
                active_skill,
                system_reminder: reminder,
                images: prompt.images,
                attachments: prompt.attachments,
                resume_cache_pause: false,
            })
        } else {
            self.client.notify(ApiRequest::SendMessage {
                session_id,
                content: prompt.content,
                images: prompt.images,
                attachments: prompt.attachments,
                system_reminder: reminder,
                no_reply: false,
                resume_cache_pause: false,
            })
        };
        if let Err(error) = result {
            self.view.delivery = "Unconfirmed".into();
            return Err(reason(error));
        }
        Ok(())
    }

    fn interrupt_batch(&self, ids: Vec<String>) -> Result {
        self.active()?;
        self.supports("queued_prompt_batch_interrupt_v1")?;
        if self.view.rollout.is_some() {
            return Err("A checkpoint is holding this session".into());
        }
        let selected: HashSet<&str> = ids.iter().map(String::as_str).collect();
        // Match the exact still-visible IDs in server order, never a moving
        // range, and leave paused messages alone even across a stale click.
        let ready = self
            .session
            .prompts
            .iter()
            .filter(|p| selected.contains(p.client_id.as_str()) && !p.editing)
            .map(|p| &p.client_id);
        if ids.is_empty() || !ready.eq(ids.iter()) {
            return Err("Queue changed. Review the messages before interrupting.".into());
        }
        self.client
            .interrupt_queued_prompts(self.id()?, ids)
            .map_err(reason)
    }

    pub(super) fn mutate_queue(&mut self, command: Command) -> Result {
        use Command::*;
        self.supports("queued_prompts")?;
        if self.view.rollout.is_some() && matches!(command, Interrupt { .. } | RetryQueue { .. }) {
            return Err("A checkpoint is holding this session".into());
        }
        let session = self.id()?.to_owned();
        let known = |id: &str| {
            self.session
                .prompts
                .iter()
                .find(|p| p.client_id == id)
                .ok_or("That prompt has already left the queue")
        };
        match command {
            RetryQueue { id } => {
                if !self.view.retry_ready || self.view.unconfirmed_id.as_ref() != Some(&id) {
                    return Err("Retry unavailable".into());
                }
                self.sync_queue()?;
                if self.session.sending.is_some() && self.client.supports("history_row_ids") {
                    self.history(false)?;
                }
                if self.session.sending.is_none() {
                    return Ok(());
                }
                let pending = self.session.sending.as_ref().ok_or("Already accepted")?;
                let prompt = pending.queued.clone().ok_or("Already accepted")?;
                let paths = pending.context_folders.clone();
                let reminder = paths.for_turn(
                    self.local && !self.private && !self.view.read_only,
                    self.view.working_dir.as_deref(),
                )?;
                self.active()?;
                return self.enqueue(prompt, paths, reminder, pending.interrupt);
            }
            Remove { id } => {
                self.supports("queued_prompt_mutations_v1")?;
                if self.view.unconfirmed_id.as_ref() != Some(&id) {
                    known(&id)?;
                }
                let response = self
                    .client
                    .request(ApiRequest::RemoveQueuedPrompt {
                        session_id: session.clone(),
                        client_id: key(),
                        prompt_id: id.clone(),
                    })
                    .map_err(reason)?;
                let ApiEvent::QueuedPromptRemoved {
                    session_id,
                    prompt_id,
                    outcome,
                } = response.event
                else {
                    return Err("The server did not confirm queue removal".into());
                };
                if session_id != session || prompt_id != id {
                    return Err("Removal response belongs to another session or prompt".into());
                }
                if matches!(
                    outcome,
                    api::QueuedPromptRemovalOutcome::Removed
                        | api::QueuedPromptRemovalOutcome::AlreadyDelivered
                ) {
                    let unconfirmed = self.view.unconfirmed_id.as_ref() == Some(&id);
                    self.delivered(std::slice::from_ref(&id));
                    if outcome == api::QueuedPromptRemovalOutcome::Removed {
                        if unconfirmed {
                            self.view.delivery = "Removed".into();
                        }
                        if let Some(markers) = &self.queue_markers {
                            markers.remember(&session, &id)?;
                        }
                    }
                }
                if outcome == api::QueuedPromptRemovalOutcome::InFlight {
                    self.sync_queue()?;
                    return Err("This message is already being delivered.".into());
                }
            }
            Hold { id, editing } => {
                self.supports("queued_prompt_editing")?;
                known(&id)?;
                self.client
                    .set_queued_prompt_editing(&session, &key(), &id, editing)
                    .map_err(reason)?;
            }
            Edit { id, text, files } => {
                self.supports("queued_prompt_mutations_v1")?;
                let p = known(&id)?;
                let mut images = p.images.clone();
                let mut attachments = pastes::edited(&text, &p.attachments)?;
                let retained = attachments.len();
                let text =
                    append_reply_files(text, files, "[#reply ", &mut images, &mut attachments)?;
                if attachments.len() > retained {
                    self.supports(api::FILE_ATTACHMENTS_CAPABILITY)?;
                }
                self.active()?;
                let outcome = self
                    .client
                    .edit_queued_prompt_with_attachments(
                        &session,
                        &key(),
                        &id,
                        text,
                        images,
                        attachments,
                    )
                    .map_err(reason)?;
                if outcome != api::QueuedPromptEditOutcome::Edited {
                    self.sync_queue()?;
                    return Err(
                        "The message already left the queue. The change was not sent.".into(),
                    );
                }
            }
            Mode { id, mode } => {
                if self.session.retired_prompts.contains(&id) {
                    return Ok(());
                }
                let prompt = known(&id)?;
                if prompt.editing {
                    return Err("Resume the held prompt before changing delivery".into());
                }
                if mode == "steer" && !self.view.running {
                    return Err("The turn has already ended".into());
                }
                if mode == "queue" {
                    self.supports("queued_prompt_fifo_v1")?;
                }
                self.client
                    .set_queued_prompt_mode(&session, &id, mode_named(&mode)?)
                    .map_err(reason)?;
            }
            Reorder { ids } => {
                self.supports("queued_prompt_mutations_v1")?;
                let unique: HashSet<_> = ids.iter().collect();
                if ids.len() != self.session.prompts.len()
                    || unique.len() != ids.len()
                    || ids.iter().any(|id| known(id).is_err())
                {
                    return Err("Queue changed. Refresh and try again.".into());
                }
                self.client
                    .reorder_queued_prompts(&session, &key(), ids)
                    .map_err(reason)?;
            }
            InterruptBatch { ids } => self.interrupt_batch(ids)?,
            Interrupt { id } => {
                // The click may cross a Steer receipt or an in-flight claim.
                // Never issue a separate Stop or re-enqueue the prompt.
                if self.session.retired_prompts.contains(&id) {
                    return Ok(());
                }
                if known(&id)?.editing {
                    return Err("Resume the held prompt before sending".into());
                }
                if self.client.supports("queued_prompt_batch_interrupt_v1") {
                    self.interrupt_batch(vec![id])?;
                } else {
                    self.client
                        .interrupt_queued_prompt(&session, &id)
                        .map_err(reason)?;
                }
            }
            _ => return Err("Not a queue operation".into()),
        }
        self.sync_queue()
    }
}
