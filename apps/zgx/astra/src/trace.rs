//! Typed, per-binding trace records. A published snapshot shares the journal with
//! the worker until its next write. Neither the journal nor replay is persisted.

mod project;
mod state;
pub(crate) use state::TraceState;

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;

use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

const MAX_SPANS: usize = 50_000;
const MAX_EDGES: usize = MAX_SPANS * 4;
const MAX_DETAIL_BYTES: usize = 16 * 1024;
const MAX_JOURNAL_BYTES: usize = 32 * 1024 * 1024;
const MAX_LABEL: usize = 192;
pub(crate) const WITHHELD: &str = "[sensitive field withheld]";
const MAX_ID: usize = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Turn,
    Model,
    Tool,
    Agent,
    Wait,
    Background,
    Step,
    #[default]
    Event,
    Gap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Running,
    Waiting,
    Succeeded,
    Failed,
    Cancelled,
    Interrupted,
    #[default]
    Unknown,
}

impl Status {
    pub fn terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::Interrupted
        )
    }

    fn active(self) -> bool {
        matches!(self, Self::Running | Self::Waiting)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Server,
    Observed,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    Complete,
    Partial,
    LiveOnly,
    #[default]
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CostKind {
    Estimate,
    ApiEquivalent,
    // Current Jcode adapters only report estimates. Fixtures also verify settled receipts.
    #[cfg(test)]
    Actual,
    Mixed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub model: Option<String>,
    pub provider: Option<String>,
    /// Provider input, before normalization. A cache read can be a subset
    /// of it or a separate field. Only prompt_tokens is normalized.
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub prompt_tokens: Option<u64>,
    pub cached_input: Option<u64>,
    pub cost_nanos: Option<u64>,
    pub cost_kind: Option<CostKind>,
    pub currency: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detail {
    pub description: Option<String>,
    pub command: Option<String>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub error: Option<String>,
    pub exit: Option<i32>,
    pub files: Vec<String>,
    pub argument_tokens: Option<u64>,
    pub result_tokens: Option<u64>,
    pub omitted: Option<usize>,
    pub truncated: bool,
}

/// Times are integer milliseconds in the named clock. A stored duration or a
/// point need not imply the other endpoint exists. A receipt is not a diff.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub id: String,
    pub parent: Option<String>,
    pub turn: Option<String>,
    pub kind: Kind,
    pub title: String,
    pub actor: Option<String>,
    pub host: Option<String>,
    pub status: Status,
    pub start_ms: Option<i64>,
    pub exec_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub duration_ms: Option<u64>,
    pub quality: Quality,
    pub clock: String,
    pub revision: Option<u64>,
    pub sequence: Option<u64>,
    pub detail: Detail,
    pub usage: Option<Usage>,
    pub row_id: Option<String>,
    pub call_id: Option<String>,
    pub session_id: Option<String>,
    pub turn_diff: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub relation: String,
    pub evidence: String,
}

/// Re-resolve against the current pane before following any of these references.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub turn: Option<String>,
    pub row_id: Option<String>,
    pub call_id: Option<String>,
    pub session_id: Option<String>,
    pub host: Option<String>,
    pub turn_diff: bool,
}

#[derive(Clone, Debug)]
struct Data {
    scope: String,
    generation: u64,
    coverage: Coverage,
    gaps: Vec<String>,
    cursor: Option<String>,
    index: HashMap<Arc<str>, usize>,
    aliases: HashMap<String, String>,
    spans: Vec<Arc<Span>>,
    edges: HashSet<Edge>,
    revision: u64,
    bytes: usize,
    epoch: Instant,
}

/// A view can retain a cheap snapshot for replay. There are no mutable handles
/// to a worker, client, workflow, or approvals in this type.
#[derive(Clone)]
pub struct Journal(Arc<Data>);

impl std::fmt::Debug for Journal {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Journal")
            .field("coverage", &self.0.coverage)
            .field("spans", &self.len())
            .field("edges", &self.0.edges.len())
            .finish_non_exhaustive()
    }
}

impl Default for Journal {
    fn default() -> Self {
        Self::new(String::new(), 0, Coverage::Unavailable)
    }
}

fn revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Journal {
    pub fn new(scope: String, generation: u64, coverage: Coverage) -> Self {
        Self(Arc::new(Data {
            scope,
            generation,
            coverage,
            gaps: Vec::new(),
            cursor: None,
            index: HashMap::new(),
            aliases: HashMap::new(),
            spans: Vec::new(),
            edges: HashSet::new(),
            revision: revision(),
            bytes: 0,
            epoch: Instant::now(),
        }))
    }

    pub fn scope(&self) -> &str {
        &self.0.scope
    }

    pub fn generation(&self) -> u64 {
        self.0.generation
    }

    pub fn revision(&self) -> u64 {
        self.0.revision
    }

    pub fn len(&self) -> usize {
        self.0.spans.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.0.spans.is_empty()
    }

    /// A page refresh should preserve the origin of already observed instants.
    pub(crate) fn refreshed(&self, coverage: Coverage) -> Self {
        let mut next = Self::new(self.scope().into(), self.generation(), coverage);
        let data = next.update();
        data.epoch = self.0.epoch;
        data.aliases.clone_from(&self.0.aliases);
        next
    }

    pub(crate) fn alias(&mut self, local: String, stable: String) {
        if self.0.aliases.len() < MAX_SPANS
            && local != stable
            && valid_id(&local)
            && valid_id(&stable)
        {
            self.update().aliases.insert(local, stable);
        }
    }

    pub(crate) fn resolve<'a>(&'a self, id: &'a str) -> &'a str {
        self.0.aliases.get(id).map_or(id, String::as_str)
    }

    pub fn span(&self, id: &str) -> Option<&Span> {
        let id = self.resolve(id);
        self.0.index.get(id).map(|&i| self.0.spans[i].as_ref())
    }

    pub fn spans(&self) -> impl Iterator<Item = &Span> {
        self.0.spans.iter().map(AsRef::as_ref)
    }

    pub fn elapsed_ms(&self) -> i64 {
        i64::try_from(self.0.epoch.elapsed().as_millis()).unwrap_or(i64::MAX)
    }

    fn update(&mut self) -> &mut Data {
        let data = Arc::make_mut(&mut self.0);
        data.revision = revision();
        data
    }

    /// An observation gap ends timing without claiming the remote task ended.
    pub(crate) fn interrupt_observation(&mut self, id: &str) {
        if let Some(&i) = self.0.index.get(id)
            && !self.0.spans[i].status.terminal()
        {
            Arc::make_mut(&mut self.update().spans[i]).status = Status::Unknown;
        }
    }

    pub fn set_cursor(&mut self, value: Option<String>) {
        let value = value.filter(|id| id.len() <= 4096);
        if value != self.0.cursor {
            self.update().cursor = value;
        }
    }

    pub fn gap(&mut self, message: &str) {
        let text = safe(message, MAX_LABEL);
        if !text.is_empty() && self.0.gaps.len() < 12 && !self.0.gaps.contains(&text) {
            let data = self.update();
            if data.coverage == Coverage::Complete {
                data.coverage = Coverage::Partial;
            }
            data.gaps.push(text);
        }
    }

    pub fn link(&mut self, edge: Edge) -> bool {
        if !valid_id(&edge.from)
            || !valid_id(&edge.to)
            || edge.from == edge.to
            || !valid_id(&edge.evidence)
            || edge.relation.is_empty()
            || edge.relation.len() > 48
            || !edge
                .relation
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_')
            || self.0.edges.contains(&edge)
        {
            return false;
        }
        let bytes = std::mem::size_of::<Edge>()
            + edge.from.len()
            + edge.to.len()
            + edge.relation.len()
            + edge.evidence.len();
        if self.0.edges.len() >= MAX_EDGES || self.0.bytes.saturating_add(bytes) > MAX_JOURNAL_BYTES
        {
            self.gap("Trace link limit reached");
            return false;
        }
        let data = self.update();
        data.bytes += bytes;
        data.edges.insert(edge)
    }

    /// Merge a patch for one native operation. Only a new attempt ID can
    /// create a new operation. An older revision never replaces a newer one.
    pub fn upsert(&mut self, mut span: Span) -> bool {
        if !valid_id(&span.id) {
            self.gap("Missing or unsafe trace identifier");
            return false;
        }
        if !span.clean() {
            self.gap("Invalid trace reference");
            return false;
        }
        let index = self.0.index.get(span.id.as_str()).copied();
        let mut previous_bytes = 0;
        if let Some(i) = index {
            let old = self.0.spans[i].as_ref();
            if span.kind != old.kind
                || matches!((&span.turn, &old.turn), (Some(a), Some(b)) if a != b)
                || matches!((&span.call_id, &old.call_id), (Some(a), Some(b)) if a != b)
                || matches!((&span.session_id, &old.session_id), (Some(a), Some(b)) if a != b)
            {
                self.gap("Conflicting trace identity");
                return false;
            }
            if matches!((span.revision,old.revision), (Some(new), Some(prev)) if new < prev) {
                return false;
            }
            span.merge(old);
            if &span == old {
                return false;
            }
            previous_bytes = old.bytes();
        } else if self.len() >= MAX_SPANS {
            self.gap("Trace step limit reached");
            return false;
        }
        if let (Some(start), Some(end)) = (span.start_ms, span.end_ms)
            && start > end
        {
            span.start_ms = None;
            span.exec_ms = None;
            self.gap("Inconsistent timestamps");
        }
        let bytes = self
            .0
            .bytes
            .saturating_sub(previous_bytes)
            .saturating_add(span.bytes());
        if bytes > MAX_JOURNAL_BYTES {
            self.gap("Trace memory limit reached");
            return false;
        }
        let data = self.update();
        data.bytes = bytes;
        if let Some(i) = index {
            data.spans[i] = Arc::new(span);
        } else {
            data.index
                .insert(Arc::from(span.id.as_str()), data.spans.len());
            data.spans.push(Arc::new(span));
        }
        true
    }
}

impl Span {
    fn clean(&mut self) -> bool {
        if [
            &self.parent,
            &self.turn,
            &self.row_id,
            &self.call_id,
            &self.session_id,
        ]
        .into_iter()
        .any(|key| key.as_deref().is_some_and(|id| !valid_id(id)))
        {
            return false;
        }
        self.title = safe(&self.title, MAX_LABEL);
        for text in [&mut self.actor, &mut self.host].into_iter().flatten() {
            *text = safe(text, MAX_LABEL);
        }
        if self.clock.len() > MAX_ID {
            return false;
        }
        if self.clock.is_empty() && (self.start_ms.is_some() || self.end_ms.is_some()) {
            self.clock = format!("{:?}:{}", self.quality, self.host.as_deref().unwrap_or(""));
        }
        if let Some(usage) = &mut self.usage {
            for label in [&mut usage.model, &mut usage.provider]
                .into_iter()
                .flatten()
            {
                *label = safe(label, 256);
            }
            usage.currency = usage
                .currency
                .take()
                .filter(|s| s.len() == 3 && s.bytes().all(|c| c.is_ascii_uppercase()));
        }
        let d = &mut self.detail;
        for text in [
            &mut d.description,
            &mut d.command,
            &mut d.input,
            &mut d.output,
            &mut d.error,
        ]
        .into_iter()
        .flatten()
        {
            d.truncated |= text.len() > MAX_DETAIL_BYTES;
            *text = safe(text, MAX_DETAIL_BYTES);
        }
        d.truncated |= d.files.len() > 32;
        d.files.truncate(32);
        for file in &mut d.files {
            *file = safe(file, 512);
        }
        true
    }

    fn bytes(&self) -> usize {
        let d = &self.detail;
        std::mem::size_of::<Self>()
            + self.id.len() * 2
            + self.title.len()
            + self.clock.len()
            + [
                &self.actor,
                &self.host,
                &self.row_id,
                &self.call_id,
                &self.session_id,
                &self.parent,
                &self.turn,
                &d.description,
                &d.command,
                &d.input,
                &d.output,
                &d.error,
            ]
            .into_iter()
            .flatten()
            .map(String::len)
            .sum::<usize>()
            + d.files.iter().map(String::len).sum::<usize>()
            + self.usage.as_ref().map_or(0, |u| {
                [&u.currency, &u.model, &u.provider]
                    .into_iter()
                    .flatten()
                    .map(String::len)
                    .sum()
            })
    }

    fn merge(&mut self, old: &Self) {
        if self.title.is_empty() {
            self.title.clone_from(&old.title);
        }
        self.parent = old.parent.clone().or_else(|| self.parent.take());
        self.turn = old.turn.clone().or_else(|| self.turn.take());
        self.call_id = old.call_id.clone().or_else(|| self.call_id.take());
        self.row_id = self.row_id.take().or_else(|| old.row_id.clone());
        self.session_id = old.session_id.clone().or_else(|| self.session_id.take());
        self.actor = self.actor.take().or_else(|| old.actor.clone());
        self.host = self.host.take().or_else(|| old.host.clone());
        self.revision = self.revision.or(old.revision);
        self.sequence = self.sequence.or(old.sequence);
        self.turn_diff |= old.turn_diff;
        if old.status.terminal() || self.status == Status::Unknown && self.end_ms.is_none() {
            self.status = old.status;
        }
        if self.clock.is_empty()
            || old.quality == Quality::Server && self.quality != Quality::Server
        {
            self.clock.clone_from(&old.clock);
            self.quality = old.quality;
            self.start_ms = old.start_ms;
            self.end_ms = old.end_ms;
            self.exec_ms = old.exec_ms;
        } else if self.clock == old.clock {
            self.start_ms = old.start_ms.or(self.start_ms);
            self.exec_ms = old.exec_ms.or(self.exec_ms);
            self.end_ms = old.end_ms.or(self.end_ms);
        }
        self.duration_ms = self.duration_ms.or(old.duration_ms);
        self.usage = self.usage.take().or_else(|| old.usage.clone());
        let d = &mut self.detail;
        let prev = &old.detail;
        d.description = d.description.take().or_else(|| prev.description.clone());
        d.command = d.command.take().or_else(|| prev.command.clone());
        d.input = d.input.take().or_else(|| prev.input.clone());
        d.output = d.output.take().or_else(|| prev.output.clone());
        d.error = d.error.take().or_else(|| prev.error.clone());
        d.exit = d.exit.or(prev.exit);
        d.argument_tokens = d.argument_tokens.or(prev.argument_tokens);
        d.result_tokens = d.result_tokens.or(prev.result_tokens);
        d.omitted = d.omitted.or(prev.omitted);
        d.truncated |= prev.truncated;
        if d.files.is_empty() {
            d.files.clone_from(&prev.files);
        }
    }
}

pub(crate) fn valid_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_ID
        && !text.chars().any(char::is_control)
        && safe(text, MAX_ID) == text
}

pub(crate) fn visible_char(c: char) -> bool {
    (!c.is_control() || matches!(c, '\n' | '\t'))
        && !matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// Redact before taking a preview. Withhold entire fields for credential and
/// internal-message markers, including JSON keys or multi-line shell output.
pub(crate) fn safe(text: &str, limit: usize) -> String {
    // Strip invisible formatting before checking the display text. Removing
    // it after a scan can reassemble a credential in the resulting preview.
    let mut short =
        text[..text.floor_char_boundary(limit.saturating_add(256).min(text.len()))].to_owned();
    short.retain(visible_char);
    if sensitive(&short) {
        return WITHHELD.into();
    }
    if short.len() > limit {
        short.truncate(short.floor_char_boundary(limit));
        short.push('…');
    }
    short
}

pub(crate) fn sensitive(short: &str) -> bool {
    let lower = short.to_ascii_lowercase();
    if [
        "password",
        "passwd",
        "secret",
        "authorization",
        "credential",
        "private key",
        "private_key",
        "api-key",
        "api_key",
        "apikey",
        "access_token",
        "auth_token",
        "refresh_token",
        "access-token",
        "authtoken",
        "pwd\"",
        "pwd'",
        "token'",
        "token=",
        "token:",
        "token\"",
        "--token ",
        "cookie",
        "bearer",
        "terminal-token",
        "ghu_",
        "ghr_",
        "glpat-",
        "sk_live_",
        "sk_test_",
        "-----begin ",
        "system_prompt",
        "system prompt",
        "private reasoning",
        "<system-reminder",
        "<system>",
        "[system]",
        "<hidden_reasoning",
        "<thinking>",
        "<analysis>",
        "chain_of_thought",
        "<think>",
        "<reasoning>",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return true;
    }
    if short.contains(['=', ':', '@'])
        || [
            "sk-",
            "ghp_",
            "gho_",
            "ghu_",
            "ghs_",
            "ghr_",
            "github_pat_",
            "xox",
            "eyJ",
            "AKIA",
            "AIza",
            "ya29.",
        ]
        .iter()
        .any(|v| short.contains(v))
    {
        let redacted = jcode_logging::redact::redact_preview_secrets(&short);
        if redacted != short {
            return true;
        }
    }
    false
}
