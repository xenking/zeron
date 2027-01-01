//! Capability-gated Jcode skill selection. Keep confirmed modes separate from
//! unacknowledged intentions, queued message skills and the draft delivery mode.
use super::*;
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

fn busy(error: &sdk::Error) -> bool {
    matches!(
        error.kind,
        sdk::ErrorKind::Harness(api::ErrorCode::Internal)
    ) && error.message.contains("Session is busy")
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
        Err(e) if busy(&e) => Ok(None),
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
            Err(e) if busy(&e) => Ok(None),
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

// The API lists session tools remotely but does not expose project MCP config.
// Only this machine's verified owner may opt into the local config reader.
// No process pool and no server connection when opening a menu or listing tools.
use jcode_base::mcp::{
    McpClient, McpConfig, McpSchemaCache, McpSkill, McpToolDef, fingerprint_config,
};

// Jcode's loader performs a one-time Codex migration when its own catalog is
// missing. Opening an inspector must not copy third-party settings or secrets.
fn check_catalog_source() -> Result {
    use jcode_base::storage::{jcode_dir, user_home_path};
    let error = "Cannot verify this machine's MCP catalog.";
    let catalog = jcode_dir().map_err(|_| error)?.join("mcp.json");
    if !catalog.try_exists().map_err(|_| error)?
        && user_home_path(".codex/config.toml")
            .map_err(|_| error)?
            .try_exists()
            .map_err(|_| error)?
    {
        return Err("Initialize the MCP catalog in Jcode first. Automatic import from Codex is disabled here.".into());
    }
    Ok(())
}

#[derive(Clone, Serialize)]
struct Server {
    name: String,
    enabled: bool,
    transport: String,
    revision: String,
    #[serde(skip)]
    fingerprint: String,
    tools: Vec<Tool>,
    skills: Vec<Listing>,
}

#[derive(Clone, Serialize)]
struct Tool {
    name: String,
    description: String,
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

#[derive(Clone, Serialize)]
struct Listing {
    name: String,
    uri: String,
    description: String,
    dynamic: bool,
    #[serde(skip)]
    skill: McpSkill,
}

impl From<McpSkill> for Listing {
    fn from(skill: McpSkill) -> Self {
        Self {
            name: skill.name().to_string(),
            uri: skill.uri().to_string(),
            description: skill.description().to_string(),
            dynamic: skill.is_dynamic(),
            skill,
        }
    }
}

#[derive(Clone, Serialize)]
pub struct Preview {
    pub uri: String,
    pub server: String,
    pub text: String,
    pub receipt: String,
}

struct McpReply {
    servers: Vec<Server>,
    notice: Option<String>,
    preview: Option<Preview>,
}

fn tool_rows(tools: &[McpToolDef]) -> Vec<Tool> {
    tools
        .iter()
        .map(|t| Tool {
            name: t.name.clone(),
            description: t.description.clone().unwrap_or_default(),
        })
        .collect()
}

fn cached_servers(config: &McpConfig, cache: &McpSchemaCache) -> Vec<Server> {
    let mut servers: Vec<_> = config
        .servers
        .iter()
        .map(|(name, cfg)| Server {
            name: name.clone(),
            enabled: cfg.is_enabled(),
            transport: cfg.remote_transport().map_or("Local", |t| t.label()).into(),
            revision: Uuid::new_v4().to_string(),
            fingerprint: fingerprint_config(cfg),
            tools: tool_rows(cache.tools_for(name, cfg).unwrap_or_default()),
            skills: Vec::new(),
        })
        .collect();
    servers.sort_by(|a, b| a.name.cmp(&b.name));
    servers
}

enum Operation {
    Startup(bool),
    Refresh,
    Lookup(String),
    Inspect(String),
}

fn check_preview(server: &str, uri: &str, text: String) -> Result<Preview> {
    if text.len() > 64 * 1024 || text.contains('\0') {
        return Err("Only text skills up to 64 KiB can be attached.".into());
    }
    Ok(Preview {
        uri: uri.into(),
        server: server.into(),
        text,
        receipt: Uuid::new_v4().to_string(),
    })
}

impl Server {
    fn operation(&self, action: &str, revision: &str, uri: Option<String>) -> Result<Operation> {
        if revision != self.revision {
            return Err("Server list changed. Reopen the project.".into());
        }
        match action {
            "enable" if !self.enabled => Ok(Operation::Startup(true)),
            "disable" if self.enabled => Ok(Operation::Startup(false)),
            "refresh" if self.enabled => Ok(Operation::Refresh),
            "lookup" if self.enabled => {
                let uri = uri
                    .filter(|uri| {
                        uri.len() <= 4096
                            && !uri.chars().any(|c| c.is_control() || c.is_whitespace())
                            && uri.ends_with("/SKILL.md")
                            && url::Url::parse(uri).is_ok_and(|u| {
                                u.host_str().is_some()
                                    && u.username().is_empty()
                                    && u.password().is_none()
                                    && u.fragment().is_none()
                                    && u.query().is_none()
                            })
                    })
                    .ok_or("Enter an exact skill URI ending in /SKILL.md.")?;
                Ok(Operation::Lookup(uri))
            }
            "preview" if self.enabled => {
                let uri = uri
                    .filter(|uri| uri.len() <= 4096 && !uri.chars().any(char::is_control))
                    .ok_or("Choose a skill URI")?;
                if !self
                    .skills
                    .iter()
                    .any(|r| r.uri == uri && !r.dynamic && r.skill.server() == self.name)
                {
                    return Err(
                        "Choose a verifiable skill from this server's current listing.".into(),
                    );
                }
                Ok(Operation::Inspect(uri))
            }
            _ => Err("Operation not available. Check project startup settings.".into()),
        }
    }

    async fn read(&mut self, client: &McpClient, op: Operation) -> Result<Option<Preview>> {
        let handle = client.handle();
        match op {
            Operation::Refresh => {
                self.tools = tool_rows(&client.tools());
                self.skills = handle
                    .list_skills()
                    .await
                    .map_err(|_| "Cannot verify the skill listing. Refresh and retry.")?
                    .into_iter()
                    .map(Listing::from)
                    .collect();
                Ok(None)
            }
            Operation::Inspect(uri) => {
                let entry = self
                    .skills
                    .iter()
                    .find(|r| r.uri == uri && r.skill.server() == self.name)
                    .ok_or("Refresh this skill listing.")?;
                // Jcode re-fetches skills/get by exact URI, compares the listing,
                // then checks resources/read URI, size, SHA-256 and frontmatter.
                let text = handle.read_skill(&entry.skill).await.map_err(
                    |_| "Skill verification failed. Refresh the listing and review again.",
                )?;
                check_preview(&self.name, &uri, text).map(Some)
            }
            Operation::Lookup(uri) => {
                let skill = handle
                    .get_skill(&uri)
                    .await
                    .map_err(|_| "Cannot verify this URI on the selected server.")?;
                if skill.uri() != uri || skill.server() != self.name || skill.is_dynamic() {
                    return Err("Cannot verify this resource on the selected server.".into());
                }
                let text = handle
                    .read_skill(&skill)
                    .await
                    .map_err(|_| "Skill verification failed. Review the URI.")?;
                self.skills.retain(|entry| entry.uri != uri);
                self.skills.push(Listing::from(skill));
                check_preview(&self.name, &uri, text).map(Some)
            }
            Operation::Startup(_) => Err("Startup settings cannot start a server".into()),
        }
    }
}

impl McpReply {
    fn operate(&mut self, cwd: &Path, index: usize, op: Operation, config: &McpConfig) -> Result {
        if !cwd.is_absolute() || !cwd.is_dir() {
            return Err("The selected project is no longer available.".into());
        }
        let server = &mut self.servers[index];
        let cfg = config
            .servers
            .get(&server.name)
            .ok_or("Server no longer configured.")?;
        if cfg.is_enabled() != server.enabled || fingerprint_config(cfg) != server.fingerprint {
            return Err("Server configuration changed. Reload project servers.".into());
        }
        server.revision = Uuid::new_v4().to_string();
        if let Operation::Startup(enable) = op {
            check_catalog_source()?;
            McpConfig::set_server_enabled(Some(cwd), &server.name, &server.fingerprint, enable)
                .map_err(|_| "Could not save project startup. Reload project servers.")?;
            server.enabled = enable;
            server.skills.clear();
            self.notice = Some("Startup saved for new sessions in this project.".into());
            return Ok(());
        }
        if !server.enabled {
            return Err("Server disabled for this project.".into());
        }
        self.preview = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "Could not start the MCP operation.")?
            .block_on(async {
                tokio::time::timeout(Duration::from_secs(20), async {
                    let mut client = McpClient::connect_in_dir(server.name.clone(), cfg, Some(cwd))
                        .await
                        .map_err(|_| "MCP connection failed. Check server settings.")?;
                    let result = server.read(&client, op).await;
                    client.shutdown().await;
                    result
                })
                .await
                .map_err(|_| "MCP request timed out. Refresh explicitly to retry.")?
            })?;
        if self.preview.is_none() {
            self.notice = Some("Refreshed tools and skills from this server.".into());
        }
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
        self.id()?;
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
        let cwd = self
            .view
            .working_dir
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_dir())
            .ok_or("Open a local project first.")?;
        let job = if action == "list" {
            None
        } else {
            let index = context
                .mcp
                .iter()
                .position(|s| Some(&s.name) == server.as_ref())
                .ok_or("Select a project server first.")?;
            let op = context.mcp[index].operation(
                action,
                revision.as_deref().unwrap_or_default(),
                uri,
            )?;
            Some((index, op))
        };
        let mut reply = McpReply {
            servers: context.mcp.clone(),
            notice: None,
            preview: None,
        };
        let generation = self.view.generation;
        let current = self.current.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("astra-project-mcp".into())
            .spawn(move || {
                if current.load(Ordering::Acquire) != generation {
                    return;
                }
                if let Err(error) = check_catalog_source() {
                    let _ = tx.send(Err(error));
                    return;
                }
                let config = McpConfig::load_for_dir(Some(&cwd));
                if current.load(Ordering::Acquire) != generation {
                    return;
                }
                let outcome = if let Some((index, op)) = job {
                    reply.operate(&cwd, index, op, &config)
                } else {
                    reply.servers = cached_servers(&config, &McpSchemaCache::load());
                    reply.notice = Some(if reply.servers.is_empty() {
                        "No configured servers for this project.".into()
                    } else {
                        "Showing cached tool descriptions. Choose Refresh to contact a server."
                            .into()
                    });
                    Ok(())
                };
                let _ = tx.send(outcome.map(|_| reply));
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
                        "queued_prompt_fifo_v1","queued_prompt_active_skill","transcribe_v1","session_tools"]}),
                    "list_tools" => json!({"ev":"tools","session_id":"same","tools":[
                        {"name":"mcp__docs__lookup","description":"Find a page","parameters":{"private":"schema"}},
                        {"name":"read","description":"Read files","parameters":{}}]}),
                    "ping" => json!({"ev":"pong"}),
                    "list_draft_skills" => json!({"ev":"draft_skills","skills":[
                        {"name":"inspect","source":"project","package":"pstack","path":"/remote/project/.jcode/skills/inspect/SKILL.md"}
                    ]}),
                    "runtime_command" if command == "mode" && args[0] == "toggle" && busy => {
                        busy = false;
                        json!({"ev":"error","code":"internal","message":"Session is busy. Retry this runtime command after the current turn."})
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
    fn project_mcp_is_inert_until_explicit_refresh_and_rejects_stale_or_disabled_servers() {
        let config: McpConfig = serde_json::from_value(json!({"mcpServers":{
            "docs":{"command":"never-start","enabled":false,"env":{"TEST":"SYNTHETIC_KEY"}},
            "search":{"command":"never-start"}
        }}))
        .unwrap();
        let servers = cached_servers(&config, &McpSchemaCache::default());
        let wire = serde_json::to_string(&servers).unwrap();
        assert!(!wire.contains("SYNTHETIC_KEY") && !wire.contains("never-start"));
        assert_eq!(servers.len(), 2);
        let docs = &servers[0];
        assert!(docs.operation("refresh", &docs.revision, None).is_err());
        assert!(
            docs.operation(
                "lookup",
                &docs.revision,
                Some("skill://team/docs/SKILL.md".into())
            )
            .is_err()
        );
        assert!(docs.operation("enable", "stale", None).is_err());
        assert!(matches!(
            docs.operation("enable", &docs.revision, None),
            Ok(Operation::Startup(true))
        ));
        let search = &servers[1];
        for invalid in [
            "skill://team/docs",
            "skill://user:secret@team/docs/SKILL.md",
            "skill://team/docs/SKILL.md?token=private",
            "invalid/SKILL.md",
        ] {
            assert!(
                search
                    .operation("lookup", &search.revision, Some(invalid.to_owned()))
                    .is_err()
            );
        }
        assert!(
            search
                .operation(
                    "preview",
                    &search.revision,
                    Some("skill://team/wrong/SKILL.md".into())
                )
                .is_err()
        );
        assert!(check_preview("docs", "uri", "x".repeat(65537)).is_err());
        assert!(check_preview("docs", "uri", "x\0".into()).is_err());
    }
}

#[cfg(test)]
mod verification {
    use super::*;

    #[test]
    fn isolated_project_startup_and_voice_settings_persist_only_after_confirmation() {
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
                .args(["--exact", "harness::skills::verification::isolated_project_startup_and_voice_settings_persist_only_after_confirmation"])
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
        let home = jcode_base::storage::jcode_dir().unwrap();
        assert_eq!(home, base.join(".jcode"));
        // Require a fresh home so an accidental invocation never writes into
        // an existing profile.
        std::fs::create_dir(&home).unwrap();
        let codex = jcode_base::storage::user_home_path(".codex/config.toml").unwrap();
        assert!(codex.starts_with(&base));
        std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
        std::fs::write(&codex, "[mcp_servers.unused]\ncommand = 'never-start'\n").unwrap();
        assert!(check_catalog_source().is_err());
        let file = home.join("mcp.json");
        assert!(!file.exists());
        let source = br#"{"mcpServers":{"docs":{"command":"never-start"}}}"#;
        std::fs::write(&file, source).unwrap();
        check_catalog_source().unwrap();
        let a = base.join("first");
        let b = base.join("second");
        for project in [&a, &b] {
            std::fs::create_dir(project).unwrap();
        }
        let enabled =
            |root: &Path| McpConfig::load_for_dir(Some(root)).servers["docs"].is_enabled();
        assert!(enabled(&a) && enabled(&b));
        for (action, expected) in [("disable", false), ("enable", true)] {
            let config = McpConfig::load_for_dir(Some(&a));
            let mut reply = McpReply {
                servers: cached_servers(&config, &McpSchemaCache::default()),
                notice: None,
                preview: None,
            };
            let server = &reply.servers[0];
            let op = server.operation(action, &server.revision, None).unwrap();
            reply.operate(&a, 0, op, &config).unwrap();
            assert_eq!(enabled(&a), expected);
            assert!(enabled(&b));
            assert_eq!(std::fs::read(&file).unwrap(), source);
        }
        let config = jcode_base::config::Config::path().unwrap();
        assert_eq!(config, home.join("config.toml"));
        let settings = crate::voice::settings;
        assert_eq!(settings(None, None).unwrap().backend, "auto");
        assert!(!config.exists());
        assert!(settings(Some("soniox".into()), Some("stale".into())).is_err());
        assert!(!config.exists());
        settings(Some("soniox".into()), Some("auto".into())).unwrap();
        assert_eq!(settings(None, None).unwrap().backend, "soniox");
        std::fs::write(base.join("passed"), b"isolated").unwrap();
    }

    // A stdio-only, disposable peer. It never invokes a tool, opens a network
    // connection or reads an operator's MCP catalog.
    const SERVER: &str = r#"
import sys,json,hashlib
uri='skill://team/docs/SKILL.md'
text='---\nname: docs\ndescription: Fixture\n---\nRead this first.\n'
raw=text.encode('utf-8')
entry={'uri':uri,'frontmatter':{'name':'docs','description':'Fixture'},
       'resources':[{'uri':uri,'size':len(raw),'digest':'sha256:'+hashlib.sha256(raw).hexdigest()}]}
for line in sys.stdin:
    request=json.loads(line)
    if 'id' not in request: continue
    method=request['method']
    if method=='initialize':
        result={'protocolVersion':'2024-11-05',
                'capabilities':{'tools':{},'resources':{},'extensions':{'io.modelcontextprotocol/skills':{}}},
                'serverInfo':{'name':'test','version':'1'}}
    elif method=='tools/list':
        result={'tools':[{'name':'verify','description':'Verify a fixture','inputSchema':{'type':'object'}}]}
    elif method=='skills/list': result={'skills':[entry]}
    elif method=='skills/get':
        assert request['params']['uri']==uri
        result={'skill':entry}
    elif method=='resources/read':
        assert request['params']['uri']==uri
        result={'contents':[{'uri':uri,'text':text.replace('first','later') if sys.argv[1]=='bad' else text}]}
    else: raise AssertionError(method)
    result['resultType']='complete'
    print(json.dumps({'jsonrpc':'2.0','id':request['id'],'result':result}),flush=True)
"#;

    #[test]
    fn explicit_mcp_refresh_and_exact_uri_preview_validate_returned_bytes() {
        let project = tempfile::tempdir().unwrap();
        for mode in ["ok", "bad"] {
            let config: McpConfig = serde_json::from_value(json!({"mcpServers":{"docs":{
                "command":"python3", "args":["-I","-S","-u","-c", SERVER,mode], "timeout_secs":3
            }}}))
            .unwrap();
            let mut reply = McpReply {
                servers: cached_servers(&config, &McpSchemaCache::default()),
                notice: None,
                preview: None,
            };
            reply
                .operate(project.path(), 0, Operation::Refresh, &config)
                .unwrap();
            let server = &reply.servers[0];
            assert_eq!(server.tools[0].name, "verify");
            assert_eq!(server.skills.len(), 1);
            assert!(reply.preview.is_none());
            assert!(
                server
                    .operation(
                        "preview",
                        &server.revision,
                        Some("skill://else/docs/SKILL.md".into())
                    )
                    .is_err()
            );
            let uri = "skill://team/docs/SKILL.md";
            let op = server
                .operation("preview", &server.revision, Some(uri.into()))
                .unwrap();
            let result = reply.operate(project.path(), 0, op, &config);
            if mode == "ok" {
                result.unwrap();
                let preview = reply.preview.take().unwrap();
                assert_eq!(preview.uri, uri);
                assert!(preview.text.ends_with("Read this first.\n"));
                reply.servers[0].skills.clear();
                let server = &reply.servers[0];
                let op = server
                    .operation("lookup", &server.revision, Some(uri.into()))
                    .unwrap();
                reply.operate(project.path(), 0, op, &config).unwrap();
                let by_uri = reply.preview.as_ref().unwrap();
                assert_eq!(by_uri.text, preview.text);
                assert_ne!(by_uri.receipt, preview.receipt);
            } else {
                assert!(result.unwrap_err().contains("verification failed"));
                assert!(reply.preview.is_none());
            }
        }
    }
}
