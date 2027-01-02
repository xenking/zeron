//! Capability-gated Jcode skill selection. Keep confirmed modes separate from
//! unacknowledged intentions, queued message skills and the draft delivery mode.
use super::*;
use api::project_mcp::{
    Action as McpAction, Catalog as McpReply, Command as McpCommand, Preview, Server, Tool,
};
use sdk::RuntimeCommand;

#[derive(Default, Clone, Serialize)]
pub struct Context {
    pub pinned: Vec<String>,
    pending: Vec<Change>,
    pub(super) advice: api::SkillAdvice,
    notice: Option<String>,
    pub(super) local_mcp: bool,
    mcp: Vec<Server>,
    pub(super) loading: bool,
    mcp_notice: Option<String>,
    pub preview: Option<Preview>,
}

#[derive(Default)]
pub(super) struct Pending {
    retry: Option<Instant>,
    job: Option<Receiver<Result<McpReply>>>,
    metadata: Option<Receiver<Vec<Value>>>,
    listed: bool,
    looked_up: Option<String>,
}

#[derive(Clone, Serialize)]
struct Change {
    #[serde(skip)]
    remember: bool,
    name: String,
    enabled: bool,
}

fn pins(data: &Value) -> Result<Vec<String>> {
    serde_json::from_value(data["pinned_skills"].clone())
        .map_err(|_| "Jcode did not confirm the session modes. Refresh Skills.".to_owned())
}

fn skill_name(row: &Value) -> Option<&str> {
    row.as_str()
        .or_else(|| row["name"].as_str())
        .or_else(|| row["id"].as_str())
}

fn catalog(rows: Vec<Value>) -> Vec<Value> {
    let mut seen = HashSet::new();
    rows.into_iter()
        .filter(|row| {
            skill_name(row).is_some_and(|name| valid_name(name) && seen.insert(name.to_owned()))
        })
        .collect()
}

fn listing(data: &Value) -> Result<Vec<Value>> {
    data["skills"]
        .as_array()
        .or_else(|| data.as_array())
        .map(|rows| catalog(rows.clone()))
        .ok_or_else(|| "Invalid skills list".into())
}

fn session_listing(client: &JcodeClient, id: &str) -> Result<Option<Value>> {
    let command = RuntimeCommand::Skills;
    match client.runtime_command(id, command, vec![]) {
        Ok(reply) if reply.command == command && reply.session_id == id => Ok(Some(reply.data)),
        Ok(_) => Err("Wrong session for skill catalog".into()),
        Err(e) if matches!(e.kind, sdk::ErrorKind::Harness(api::ErrorCode::SessionBusy)) => {
            Ok(None)
        }
        Err(e) => Err(reason(e)),
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && !name.starts_with('-')
        && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

impl Context {
    pub(super) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
}

impl Worker {
    pub(super) fn load_attached_modes(&mut self) {
        if !self.view.read_only
            && !self.private
            && !self.view.running
            && self.client.supports("runtime_commands")
            && let Ok(Some(confirmed)) = self.mode_snapshot(vec![])
        {
            self.view.skill_context.pinned = confirmed;
        }
    }

    pub(super) fn cancel_pin(&mut self, name: &str) -> Result {
        let pending = &mut self.view.skill_context.pending;
        let i = pending
            .iter()
            .position(|change| change.name == name)
            .ok_or("This mode change has already settled.")?;
        pending.remove(i);
        if pending.is_empty() {
            self.session.skills.retry = None;
        }
        Ok(())
    }

    pub(super) fn skill_catalog(&mut self, draft_dir: Option<&str>) -> Result {
        let attached = self.view.session_id.is_some();
        if attached
            && self.client.supports("runtime_commands")
            && !self.view.running
            && let Some(data) = session_listing(&self.client, self.id()?)?
        {
            let rows = listing(&data)?;
            if data.get("pinned_skills").is_some() {
                self.view.skill_context.pinned = pins(&data)?;
            }
            if let Some(advice) = data.get("skill_advice") {
                self.view.skill_context.advice =
                    serde_json::from_value(advice.clone()).map_err(|_| "Invalid skill advice")?;
            }
            self.view.skill_context.notice = None;
            self.set_catalog(rows);
            return Ok(());
        }
        if !self.client.supports(api::DRAFT_SKILLS_CAPABILITY)
            && attached
            && self.client.supports("runtime_commands")
        {
            self.view.skill_context.notice =
                Some("Session busy. Refresh Skills after this turn.".into());
            return Ok(());
        }
        self.supports(api::DRAFT_SKILLS_CAPABILITY)?;
        let cwd = if attached {
            self.view.working_dir.as_deref()
        } else {
            draft_dir.filter(|s| !s.is_empty())
        };
        if cwd.is_some_and(|s| s.contains('\0') || !Path::new(s).is_absolute()) {
            return Err("Choose an absolute project directory".into());
        }
        self.set_catalog(catalog(self.client.list_draft_skills(cwd).map_err(reason)?));
        Ok(())
    }

    fn set_catalog(&mut self, rows: Vec<Value>) {
        // A manual refresh supersedes any metadata read already in flight.
        let pending = &mut self.session.skills;
        pending.metadata = None;
        pending.listed = true;
        pending.looked_up = self
            .view
            .skill_context
            .advice
            .suggestion
            .as_ref()
            .map(|s| s.id.clone());
        self.view.skills = rows;
    }

    // Restored pins and live advice only carry skill names. Ask this tab's
    // own server on demand, without delaying messages or replaying a possibly
    // older pin/advice snapshot over a live event. Detach drops the receiver.
    fn poll_skill_metadata(&mut self) -> bool {
        let Some(id) = self.view.session_id.as_ref() else {
            return false;
        };
        if self.private || self.view.read_only {
            return false;
        }
        let pending = &mut self.session.skills;
        if let Some(rx) = &pending.metadata {
            let result = rx.try_recv();
            if matches!(result, Err(mpsc::TryRecvError::Empty)) {
                return false;
            }
            pending.metadata = None;
            if let Ok(rows) = result
                && !rows.is_empty()
                && rows != self.view.skills
            {
                self.set_catalog(rows);
                return true;
            }
            return false;
        }
        let context = &self.view.skill_context;
        let suggestion = context
            .advice
            .suggestion
            .as_ref()
            .filter(|_| !context.advice.muted);
        if let Some(item) = suggestion {
            if pending.looked_up.as_ref() == Some(&item.id) || !valid_name(&item.skill) {
                return false;
            }
            if self
                .view
                .skills
                .iter()
                .any(|row| skill_name(row) == Some(item.skill.as_str()))
            {
                pending.looked_up = Some(item.id.clone());
                return false;
            }
        } else if pending.listed || context.pinned.is_empty() {
            return false;
        }
        if !self.client.supports("runtime_commands") || self.session.sending.is_some() {
            return false;
        }
        let running = self.view.running;
        let draft = self.view.working_dir.as_deref().filter(|dir| {
            self.client.supports(api::DRAFT_SKILLS_CAPABILITY)
                && Path::new(dir).is_absolute()
                && !dir.contains('\0')
        });
        if running && draft.is_none() {
            return false;
        }
        pending.listed = true;
        pending.looked_up = suggestion.map(|s| s.id.clone());
        let id = id.clone();
        let cwd = draft.map(str::to_owned);
        let client = self.client.clone();
        let current = self.current.clone();
        let generation = self.view.generation;
        let (tx, rx) = mpsc::channel();
        pending.metadata = Some(rx);
        let _ = thread::Builder::new()
            .name("astra-skill-metadata".into())
            .spawn(move || {
                if current.load(Ordering::Acquire) != generation || client.is_closed() {
                    return;
                }
                if !running {
                    match session_listing(&client, &id) {
                        Ok(Some(data)) => {
                            if let Ok(rows) = listing(&data) {
                                let _ = tx.send(rows);
                            }
                            return;
                        }
                        Ok(None) => {} // Became busy after the last status event.
                        Err(_) => return,
                    }
                }
                if let Some(dir) = cwd
                    && let Ok(rows) = client.list_draft_skills(Some(&dir))
                {
                    let _ = tx.send(catalog(rows));
                }
            });
        false
    }

    pub(super) fn pin_skill(&mut self, name: String, enabled: bool) -> Result {
        self.request_pin(name, enabled, true)
    }

    // Sending a draft created earlier should not reset the defaults picked since.
    pub(super) fn apply_draft_pin(&mut self, name: String) -> Result {
        self.request_pin(name, true, false)
    }

    fn request_pin(&mut self, name: String, enabled: bool, remember: bool) -> Result {
        self.id()?;
        self.supports("runtime_commands")?;
        if !valid_name(&name) || self.private || self.view.read_only {
            return Err("Invalid skill or read-only session".into());
        }
        let pending = &mut self.view.skill_context.pending;
        if let Some(item) = pending.iter_mut().find(|it| it.name == name) {
            item.enabled = enabled;
            item.remember = remember;
        } else {
            if pending.len() >= 32 {
                return Err("Wait for Jcode to finish applying modes".into());
            }
            pending.push(Change {
                name,
                enabled,
                remember,
            });
        }
        self.view.skill_context.notice = None;
        self.flush_pins().map(|_| ())
    }

    // Another client may have changed the pins. Read the current session before
    // toggling. Only the explicit busy refusal is safe to retry automatically.
    fn mode_snapshot(&self, args: Vec<String>) -> Result<Option<Vec<String>>> {
        self.active()?;
        let session = self.id()?;
        let mode = RuntimeCommand::Mode;
        match self.client.runtime_command(session, mode, args) {
            Ok(reply) if reply.command == mode && reply.session_id == session => {
                pins(&reply.data).map(Some)
            }
            Ok(_) => Err("Jcode returned modes for a different session".into()),
            Err(e) if matches!(e.kind, sdk::ErrorKind::Harness(api::ErrorCode::SessionBusy)) => {
                Ok(None)
            }
            Err(e) => Err(reason(e)),
        }
    }

    fn apply_pin(&mut self, item: &Change) -> Result<bool> {
        let Some(current) = self.mode_snapshot(Vec::new())? else {
            return Ok(false);
        };
        self.view.skill_context.pinned = current;
        if self.view.skill_context.pinned.contains(&item.name) == item.enabled {
            return Ok(true);
        }
        let Some(confirmed) = self.mode_snapshot(vec!["toggle".into(), item.name.clone()])? else {
            return Ok(false);
        };
        self.view.skill_context.pinned = confirmed;
        if self.view.skill_context.pinned.contains(&item.name) != item.enabled {
            return Err(
                "Jcode did not confirm this change. Refresh Skills before retrying.".into(),
            );
        }
        Ok(true)
    }

    fn flush_pins(&mut self) -> Result<bool> {
        if !self.view.skill_context.has_pending()
            || self.view.running
            || self.session.sending.is_some()
            || self.view.read_only
            || self.private
            || self
                .session
                .skills
                .retry
                .is_some_and(|until| Instant::now() < until)
        {
            return Ok(false);
        }
        self.session.skills.retry = None;
        while let Some(change) = self.view.skill_context.pending.first().cloned() {
            match self.apply_pin(&change) {
                Ok(false) => {
                    self.session.skills.retry = Some(Instant::now() + Duration::from_millis(900));
                    break;
                }
                Ok(true) => {
                    if change.remember {
                        self.view.chosen_pins =
                            Some((Instant::now(), self.view.skill_context.pinned.clone()));
                    }
                    self.view.skill_context.pending.remove(0);
                }
                Err(error) => {
                    self.view.skill_context.pending.clear();
                    self.view.skill_context.notice = Some(error.clone());
                    return Err(error);
                }
            }
        }
        Ok(true)
    }

    pub(super) fn suggestion(&mut self, id: Option<String>, action: &str) -> Result {
        self.supports("runtime_commands")?;
        let suggestion = &self.view.skill_context.advice.suggestion;
        let args = match action {
            "accept" | "dismiss" | "mute" => {
                let id = id
                    .filter(|id| suggestion.as_ref().is_some_and(|s| s.id == *id))
                    .ok_or("This suggestion is no longer available")?;
                match action {
                    "mute" => vec!["dismiss".into(), id, "--mute".into()],
                    _ => vec![action.into(), id],
                }
            }
            "unmute" => vec![action.into()],
            _ => return Err("Unknown suggestion action".into()),
        };
        let command = RuntimeCommand::SkillSuggestion;
        let reply = self
            .client
            .runtime_command(self.id()?, command, args)
            .map_err(reason)?;
        if reply.command != command || reply.session_id != self.id()? {
            return Err("Unexpected skill suggestion response".into());
        }
        self.view.skill_context.advice =
            serde_json::from_value(reply.data).map_err(|_| "Invalid skill advice")?;
        self.view.skill_context.notice = Some(reply.message);
        Ok(())
    }

    pub(super) fn poll_skills(&mut self) -> bool {
        let mut changed = match self.flush_pins() {
            Ok(value) => value,
            Err(e) => {
                self.view.error = Some(e);
                true
            }
        };
        changed |= self.poll_skill_metadata();
        if let Some(job) = self.session.skills.job.as_ref() {
            let response = match job.try_recv() {
                Ok(value) => value,
                Err(mpsc::TryRecvError::Empty) => return changed,
                Err(mpsc::TryRecvError::Disconnected) => Err("MCP operation interrupted".into()),
            };
            self.session.skills.job = None;
            let context = &mut self.view.skill_context;
            context.loading = false;
            match response {
                Ok(reply) => {
                    context.mcp = reply.servers;
                    context.preview = reply.preview;
                    context.mcp_notice = reply.notice;
                }
                Err(message) => context.mcp_notice = Some(message),
            }
            changed = true;
        }
        changed
    }
}

// ListTools is the effective surface, which can be a single MCP search tool
// even when discovery reports many live tools. Keep both observations.
#[derive(Clone, Default, Serialize)]
pub struct SessionTools {
    count: Option<usize>,
    failed: Vec<String>,
    tools: Option<Vec<Tool>>,
    unavailable: bool,
    #[serde(skip)]
    fetched: Option<Instant>,
}

impl SessionTools {
    pub(super) fn ready(&mut self, count: usize, failed: Vec<String>) {
        self.count = Some(count);
        self.failed = failed;
        self.fetched = None;
    }
}

impl Worker {
    pub(super) fn session_tools(&mut self) -> Result {
        let id = self.id()?;
        let cache = &self.view.session_tools;
        // A quick reopen reuses the last read. Never compete for the agent
        // lock during a turn or read local configuration to fill gaps.
        if self.view.running
            || cache
                .fetched
                .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return Ok(());
        }
        self.supports("session_tools")?;
        let reply = self.client.request(ApiRequest::ListTools {
            session_id: id.to_owned(),
        });
        let tools = match reply.map(|frame| frame.event) {
            Ok(ApiEvent::Tools { session_id, tools }) if session_id == id => tools,
            _ => {
                self.view.session_tools.tools = None;
                self.view.session_tools.unavailable = true;
                return Ok(());
            }
        };
        let cache = &mut self.view.session_tools;
        cache.tools = Some(
            tools
                .into_iter()
                // Never ship parameter schemas to the picker.
                .map(|t| Tool {
                    name: t.name,
                    description: t.description.chars().take(600).collect(),
                })
                .collect(),
        );
        cache.fetched = Some(Instant::now());
        cache.unavailable = false;
        Ok(())
    }
}

impl Worker {
    pub(super) fn mcp_action(
        &mut self,
        action: &str,
        server: Option<String>,
        revision: Option<String>,
        uri: Option<String>,
    ) -> Result {
        self.active()?;
        let id = self.id()?.to_owned();
        let context = &mut self.view.skill_context;
        if !self.local || self.private || self.view.read_only || !context.local_mcp {
            return Err("Project MCP controls are local to the owning machine.".into());
        }
        if context.loading {
            return Err("Wait for the current MCP operation.".into());
        }
        if action == "discard" {
            context.preview = None;
            return Ok(());
        }
        let operation = if action == "list" {
            McpAction::List
        } else {
            let selected = context
                .mcp
                .iter()
                .find(|s| {
                    Some(&s.name) == server.as_ref() && Some(&s.revision) == revision.as_ref()
                })
                .ok_or("Reopen project servers.")?;
            let command = match action {
                "enable" | "disable" => McpCommand::Startup {
                    enabled: action == "enable",
                },
                "refresh" => McpCommand::Refresh,
                "preview" => McpCommand::Preview {
                    uri: uri.ok_or("Choose a skill URI.")?,
                },
                "lookup" => McpCommand::Lookup {
                    uri: uri.ok_or("Enter a skill URI.")?,
                },
                _ => return Err("Unknown server action.".into()),
            };
            McpAction::Server {
                name: selected.name.clone(),
                revision: selected.revision.clone(),
                command,
            }
        };
        let generation = self.view.generation;
        let current = self.current.clone();
        let client = self.client.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("astra-project-mcp".into())
            .spawn(move || {
                if current.load(Ordering::Acquire) == generation && !client.is_closed() {
                    let _ = tx.send(client.project_mcp(&id, operation).map_err(reason));
                }
            })
            .map_err(|_| "Cannot start MCP request")?;
        context.loading = true;
        context.preview = None;
        context.mcp_notice = None;
        self.session.skills.job = Some(rx);
        Ok(())
    }
}

#[cfg(test)]
mod session_tool_tests;

#[cfg(test)]
mod metadata_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    // Exercise the actual SDK framing with one private synthetic Unix socket.
    pub(super) fn worker(local: bool) -> (Worker, thread::JoinHandle<Vec<Value>>) {
        let socket =
            std::env::temp_dir().join(format!("sk-{}.sock", &Uuid::new_v4().to_string()[..12]));
        let listener = UnixListener::bind(&socket).unwrap();
        let profile = Profile::Local {
            socket: socket.clone(),
        };
        let peer = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(8)))
                .unwrap();
            let mut requests = Vec::new();
            let mut pinned = vec![String::from("quiet")];
            let mut queue = Vec::new();
            let mut busy = true;
            for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                let Ok(line) = line else {
                    break;
                };
                let req: Value = serde_json::from_str(&line).unwrap();
                let command = &req["command"];
                let args = &req["args"];
                let mut reply = match req["req"].as_str().unwrap() {
                    "hello" => json!({"ev":"hello_ok","version":1,"server":"test","capabilities":[
                        "sessions","streaming","runtime_commands","draft_skills","skill_message_v1","queued_prompts",
                        "queued_prompt_fifo_v1","queued_prompt_active_skill","transcribe_v1","session_tools","project_mcp_v1"]}),
                    "project_mcp" => {
                        assert_eq!(req["session_id"], "same");
                        assert!(req.get("working_dir").is_none());
                        json!({"ev":"project_mcp","session_id":"same","catalog":{
                            "servers":[{"name":"docs","revision":"r1","enabled":true,"transport":"Local","tools":[],"skills":[]}],
                            "notice":"Catalog ready", "preview": null
                        }})
                    }
                    "list_tools" => json!({"ev":"tools","session_id":"same","tools":[
                        {"name":"mcp__docs__lookup","description":"Find a page","parameters":{"private":"schema"}},
                        {"name":"read","description":"Read files","parameters":{}}]}),
                    "ping" => json!({"ev":"pong"}),
                    "list_draft_skills" => json!({"ev":"draft_skills","skills":[
                        {"name":"inspect","source":"project","package":"pstack","path":"/remote/project/.jcode/skills/inspect/SKILL.md"}
                    ]}),
                    "runtime_command" if command == "mode" && args[0] == "toggle" && busy => {
                        busy = false;
                        json!({"ev":"error","code":"session_busy","message":"Please wait"})
                    }
                    "runtime_command" => {
                        assert_eq!(req["session_id"], "same");
                        let data = match command.as_str().unwrap() {
                            "skills" => {
                                json!({"skills":[{"name":"plan","mode":true,"source":"project"},
                                {"name":"quiet","mode":true,"package":"EGM","source":"user","path":"/host/skills/quiet/SKILL.md"},
                                {"name":"inspect","package":"Poteto","source":"user","path":"/host/skills/inspect/SKILL.md","description":"Review changes"}],
                                "pinned_skills":pinned,"skill_advice":{"suggestion":{"id":"s","skill":"inspect","is_mode":false,
                                "reason":"Phase two needs a review."},"mode_states":[{"mode":"quiet","state":"draft","label":"Draft","source":"todo"}]}})
                            }
                            "mode" => {
                                if args[0] == "toggle" {
                                    let name = args[1].as_str().unwrap().to_string();
                                    if pinned.contains(&name) {
                                        pinned.retain(|p| p != &name);
                                    } else {
                                        pinned.push(name);
                                    }
                                }
                                json!({"pinned_skills":pinned})
                            }
                            "skill_suggestion" => {
                                assert_eq!(args, &json!(["accept", "s"]));
                                json!({"suggestion":null, "mode_states":[], "changed":true, "accepted":{"skill":"inspect"}})
                            }
                            _ => panic!("unexpected command"),
                        };
                        json!({"ev":"runtime_command_result","command":command,"session_id":"same","data":data,"message":"ok"})
                    }
                    "queue_prompt" => {
                        queue.push(json!({"client_id":req["client_id"],"content":req["content"],"mode":req["mode"],"active_skill":req["active_skill"]}));
                        json!({"ev":"ok"})
                    }
                    "get_queued_prompts" => {
                        json!({"ev":"queued_prompts","session_id":"same","prompts":queue})
                    }
                    "send_skill_message" | "send_message" => {
                        requests.push(req);
                        continue;
                    }
                    "transcribe_audio" => json!({"ev":"audio_transcript","text":"Recorded once."}),
                    _ => panic!("unexpected request {req}"),
                };
                reply["v"] = json!(1);
                reply["reply_to"] = req["id"].clone();
                requests.push(req);
                writeln!(stream, "{reply}").unwrap();
            }
            std::fs::remove_file(socket).unwrap();
            requests
        });
        let client = profile.dial().unwrap();
        let mut worker = Worker::new(client, 1, Arc::new(AtomicU64::new(1)), local, false);
        worker.view.session_id = Some("same".into());
        (worker, peer)
    }

    #[test]
    fn deferred_pins_wait_for_idle_and_confirm_in_order_on_both_routes() {
        for local in [true, false] {
            let (mut w, peer) = worker(local);
            w.skill_catalog(None).unwrap();
            w.set_status("running".into());
            w.pin_skill("plan".into(), true).unwrap();
            w.pin_skill("debug".into(), true).unwrap();
            w.pin_skill("temporary".into(), true).unwrap();
            w.command(Command::CancelPin {
                name: "temporary".into(),
            })
            .unwrap();
            assert_eq!(w.view.skill_context.pending.len(), 2);
            assert_eq!(w.view.skill_context.pinned, ["quiet"]);
            assert!(!w.poll_skills());
            w.set_status("idle".into());
            assert!(w.poll_skills()); // busy refusal from another client
            assert_eq!(w.view.skill_context.pinned, ["quiet"]);
            assert_eq!(w.view.skill_context.pending.len(), 2);
            assert!(w.view.error.is_none());
            w.session.skills.retry = Some(Instant::now());
            assert!(w.poll_skills());
            assert_eq!(w.view.skill_context.pinned, ["quiet", "plan", "debug"]);
            assert!(!w.view.skill_context.has_pending());
            w.pin_skill("debug".into(), true).unwrap(); // idempotent
            w.pin_skill("quiet".into(), false).unwrap();
            assert_eq!(w.view.skill_context.pinned, ["plan", "debug"]);
            w.view.read_only = true;
            assert!(
                w.command(Command::PinSkill {
                    name: "other".into(),
                    enabled: true
                })
                .is_err()
            );
            drop(w);
            let events = peer.join().unwrap();
            let toggles: Vec<_> = events
                .iter()
                .filter(|e| e["args"][0] == "toggle")
                .map(|e| e["args"][1].as_str().unwrap())
                .collect();
            assert_eq!(toggles, ["plan", "plan", "debug", "quiet"]);
        }
    }

    #[test]
    fn advice_has_source_and_reason_and_queues_only_current_suggestion() {
        let (mut w, peer) = worker(false);
        w.skill_catalog(None).unwrap();
        let a = &w.view.skill_context.advice;
        assert_eq!(a.mode_states[0].source, api::ModeStateSource::Todo);
        assert_eq!(
            a.suggestion.as_ref().unwrap().reason,
            "Phase two needs a review."
        );
        w.event(ApiEvent::SkillAdvice {
            session_id: "wrong".into(),
            advice: api::SkillAdvice::default(),
        });
        assert!(w.suggestion(Some("stale".into()), "accept").is_err());
        w.suggestion(Some("s".into()), "accept").unwrap();
        assert!(w.suggestion(Some("s".into()), "accept").is_err());
        assert!(w.view.skill_context.advice.suggestion.is_none());
        assert_eq!(w.view.skill_context.pinned, ["quiet"]);
        assert!(w.mcp_action("list", None, None, None).is_err());
        drop(w);
        assert_eq!(
            peer.join()
                .unwrap()
                .iter()
                .filter(|e| e["command"] == "skill_suggestion")
                .count(),
            1
        );
    }

    #[test]
    fn first_message_confirms_each_draft_pin_once_before_a_one_shot_skill() {
        let (mut w, peer) = worker(true);
        let compose = || Command::Compose {
            text: "review".into(),
            mode: "send".into(),
            skill: Some("inspect".into()),
            pins: vec!["plan".into(), "debug".into()],
            files: vec![],
            pastes: vec![],
            context_folders: Default::default(),
            working_dir: None,
        };
        assert!(w.command(compose()).unwrap_err().contains("pending"));
        w.session.skills.retry = Some(Instant::now());
        assert!(w.poll_skills());
        w.command(compose()).unwrap();
        assert_eq!(w.view.skill_context.pinned, ["quiet", "plan", "debug"]);
        assert!(w.view.chosen_pins.is_none());
        w.client.ping().unwrap();
        drop(w);
        let events = peer.join().unwrap();
        let sent = events
            .iter()
            .filter(|e| e["req"] == "send_skill_message")
            .count();
        assert_eq!(sent, 1);
        assert!(!events.iter().any(|e| e["req"] == "send_message"));
    }

    #[test]
    fn selected_skill_binds_to_only_one_message_and_to_the_queued_entry() {
        let (mut w, peer) = worker(true);
        let compose = |mode: &str, skill: Option<&str>| Command::Compose {
            text: "review".into(),
            mode: mode.into(),
            skill: skill.map(str::to_owned),
            pins: vec![],
            files: vec![],
            pastes: vec![],
            context_folders: Default::default(),
            working_dir: None,
        };
        w.command(compose("send", Some("inspect"))).unwrap();
        w.accepted();
        w.command(compose("queue", Some("audit"))).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while w.view.queue.is_empty() {
            w.check_ack();
            assert!(Instant::now() < deadline, "{}", w.view.delivery);
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(w.view.queue[0].skill.as_deref(), Some("audit"));
        w.set_status("idle".into());
        w.command(compose("send", None)).unwrap();
        w.accepted();
        w.client.ping().unwrap();
        drop(w);
        let events = peer.join().unwrap();
        let sends: Vec<_> = events
            .iter()
            .filter(|e| {
                matches!(
                    e["req"].as_str(),
                    Some("send_message" | "send_skill_message" | "queue_prompt")
                )
            })
            .collect();
        assert_eq!(sends.len(), 3);
        assert_eq!(sends[0]["active_skill"], "inspect");
        assert_eq!(sends[1]["active_skill"], "audit");
        assert_eq!(sends[2]["req"], "send_message");
        assert!(sends[2].get("active_skill").is_none());
    }

    #[test]
    fn folder_context_is_serialized_separately_for_skills_and_the_queue() {
        let temp = tempfile::tempdir().unwrap();
        let primary = temp.path().canonicalize().unwrap();
        let extra = primary.join("other");
        std::fs::create_dir(&extra).unwrap();
        let mut context = folders::Context::default();
        context.paths.push(extra.display().to_string());
        let (mut w, peer) = worker(true);
        w.view.working_dir = Some(primary.display().to_string());
        let compose = |mode: &str| Command::Compose {
            text: "check".into(),
            mode: mode.into(),
            skill: Some("inspect".into()),
            pins: vec![],
            files: vec![],
            pastes: vec![],
            context_folders: context.clone(),
            working_dir: None,
        };
        w.command(compose("send")).unwrap();
        w.accepted();
        w.command(compose("queue")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while w.view.queue.is_empty() {
            w.check_ack();
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }
        w.client.ping().unwrap();
        drop(w);
        let frames = peer.join().unwrap();
        for req in ["send_skill_message", "queue_prompt"] {
            let frame = frames.iter().find(|f| f["req"] == req).unwrap();
            assert_eq!(frame["content"], "check");
            assert_eq!(frame["active_skill"], "inspect");
            assert!(
                frame["system_reminder"]
                    .as_str()
                    .unwrap()
                    .contains(extra.to_str().unwrap())
            );
            assert!(frame.get("attachments").is_none());
        }
    }

    #[test]
    fn live_voice_completion_is_private_preview_only_and_dismiss_drops_late_results() {
        let (mut w, peer) = worker(true);
        let pending = || mpsc::sync_channel(1);
        assert!(serde_json::from_value::<Command>(json!({"kind":"live_transcript"})).is_err());
        assert!(w.command(Command::LiveTranscript(pending().1)).is_err());
        w.client.capabilities.push(crate::voice::STREAM.into());
        let (tx, rx) = pending();
        w.command(Command::LiveTranscript(rx)).unwrap();
        assert!(w.view.transcribing && !w.poll_dictation());
        assert!(w.view.transcript.is_none());
        w.command(Command::DismissTranscript).unwrap();
        assert!(tx.send(Ok("abandoned".into())).is_err());
        assert!(!w.view.transcribing && !w.poll_dictation());
        let (tx, rx) = pending();
        w.command(Command::LiveTranscript(rx)).unwrap();
        tx.send(Ok("accepted once".into())).unwrap();
        assert!(w.poll_dictation());
        assert!(!w.view.transcribing && !w.poll_dictation());
        assert_eq!(w.view.transcript_id, 1);
        assert_eq!(w.view.transcript.as_deref(), Some("accepted once"));
        assert!(w.command(Command::LiveTranscript(pending().1)).is_err());
        drop(w);
        assert!(
            peer.join()
                .unwrap()
                .iter()
                .all(|r| matches!(r["req"].as_str(), Some("hello" | "ping")))
        );
    }

    #[test]
    fn transcription_is_preview_only_and_a_new_recording_cannot_replace_unreviewed_text() {
        let (mut w, peer) = worker(false);
        let sample = || Command::Transcribe {
            wav: crate::voice::wav16(&[0; 800], 16_000).unwrap(),
        };
        w.command(sample()).unwrap();
        assert!(w.view.transcribing);
        for _ in 0..200 {
            if w.poll_dictation() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(w.view.transcript.as_deref(), Some("Recorded once."));
        assert_eq!(w.view.transcript_id, 1);
        assert!(w.command(sample()).is_err());
        w.command(Command::DismissTranscript).unwrap();
        assert!(w.view.transcript.is_none());
        assert!(
            w.command(Command::VoiceSettings {
                backend: None,
                expected: None
            })
            .is_err()
        );
        drop(w);
        let trace = peer.join().unwrap();
        assert_eq!(
            trace
                .iter()
                .filter(|r| r["req"] == "transcribe_audio")
                .count(),
            1
        );
        assert!(!trace.iter().any(|r| r["req"] == "send_message"));
    }

    #[test]
    fn project_mcp_runs_only_for_a_local_owner_and_a_current_catalog_row() {
        for local in [true, false] {
            let (mut w, peer) = worker(local);
            w.view.skill_context.local_mcp = true;
            let start = w.mcp_action("list", None, None, None);
            if local {
                start.unwrap();
                let drain = |w: &mut Worker| {
                    for _ in 0..200 {
                        w.poll_skills();
                        if !w.view.skill_context.loading {
                            return;
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    panic!("missing MCP reply")
                };
                drain(&mut w);
                assert_eq!(w.view.skill_context.mcp[0].name, "docs");
                assert!(
                    w.mcp_action("disable", Some("docs".into()), Some("old".into()), None)
                        .is_err()
                );
                w.mcp_action("disable", Some("docs".into()), Some("r1".into()), None)
                    .unwrap();
                drain(&mut w);
                w.view.read_only = true;
                assert!(w.mcp_action("list", None, None, None).is_err());
            } else {
                assert!(start.is_err());
            }
            drop(w);
            let trace = peer.join().unwrap();
            let calls = trace
                .iter()
                .filter(|r| r["req"] == "project_mcp")
                .collect::<Vec<_>>();
            if local {
                assert_eq!(calls.len(), 2);
                assert_eq!(calls[0]["action"], json!({"op":"list"}));
                assert_eq!(
                    calls[1]["action"],
                    json!({"op":"server","name":"docs","revision":"r1","command":{"kind":"startup","enabled":false}})
                );
            } else {
                assert!(calls.is_empty());
            }
        }
    }
}

#[cfg(test)]
mod verification {
    use super::*;

    #[test]
    fn isolated_voice_settings_persist_only_after_confirmation() {
        // Jcode's configuration is process-scoped. Avoid mutating environment
        // variables in a multithreaded test process, even briefly.
        const FLAG: &str = "ASTRA_SETTINGS_FIXTURE";
        if std::env::var_os(FLAG).is_none() {
            let home = tempfile::tempdir().unwrap();
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .env_clear()
                .env("PATH", "/bin:/usr/bin")
                .env("HOME", home.path())
                .env("JCODE_HOME", home.path().join(".jcode"))
                .env("JCODE_DISABLE_CLAUDE_MCP", "1")
                .env(FLAG, home.path())
                .current_dir(home.path())
                .args(["--exact", "harness::skills::verification::isolated_voice_settings_persist_only_after_confirmation"])
                .output().unwrap();
            assert!(
                child.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&child.stdout),
                String::from_utf8_lossy(&child.stderr)
            );
            assert_eq!(
                std::fs::read(home.path().join("passed")).unwrap(),
                b"isolated"
            );
            return;
        }
        let base = PathBuf::from(std::env::var_os(FLAG).unwrap());
        let home = jcode_storage::jcode_dir().unwrap();
        assert_eq!(home, base.join(".jcode"));
        // Require a fresh home so an accidental invocation never writes into
        // an existing profile.
        std::fs::create_dir(&home).unwrap();
        let config = home.join("config.toml");
        let settings = crate::voice::settings;
        assert_eq!(settings(None, None).unwrap().backend, "auto");
        assert!(!config.exists());
        assert!(settings(Some("soniox".into()), Some("stale".into())).is_err());
        assert!(!config.exists());
        settings(Some("soniox".into()), Some("auto".into())).unwrap();
        assert_eq!(settings(None, None).unwrap().backend, "soniox");
        std::fs::write(base.join("passed"), b"isolated").unwrap();
    }
}
