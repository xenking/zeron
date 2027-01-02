//! Pane-local navigation. Actions inspect an immutable journal. A replay holds
//! the same published snapshot until the user returns to live data.
use super::{project::Layout, *};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cell::RefCell;

const MAX_BACK: usize = 16;
pub(super) const MAX_ROWS: usize = 128;
const MAX_ZOOM: f64 = 256.0;

// Luau numbers do not necessarily preserve the JSON integer tag.
fn integer(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        value
            .as_f64()
            .filter(|v| (0.0..=9_007_199_254_740_991.0).contains(v) && v.fract() == 0.0)
            .map(|v| v as u64)
    })
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Filter {
    pub query: String,
    pub kind: String,
    pub status: String,
    pub ranked: bool,
    pub actor: String,
    pub host: String,
}

fn status_filter(value: &str) -> Option<&str> {
    match value {
        "" | "all" => Some(""),
        "error" => Some("failed"),
        "failed" | "queued" | "running" | "waiting" | "succeeded" | "cancelled" | "interrupted"
        | "unknown" => Some(value),
        _ => None,
    }
}

impl Filter {
    pub fn active(&self) -> bool {
        !self.kind.is_empty()
            || !self.status.is_empty()
            || !self.query.is_empty()
            || !self.actor.is_empty()
            || !self.host.is_empty()
    }
}

#[derive(Clone)]
pub(super) struct Position {
    pub selected: Option<String>,
    pub hide_detail: bool,
    pub filter: Filter,
    // Turn groups are closed initially. Ordinary branches are open initially.
    pub changed: HashSet<String>,
    pub offset: usize,
    pub limit: usize,
    pub zoom: f64,
    pub pan: f64,
}

impl Default for Position {
    fn default() -> Self {
        Self {
            selected: None,
            hide_detail: false,
            filter: Filter::default(),
            changed: HashSet::new(),
            offset: 0,
            limit: 40,
            zoom: 1.0,
            pan: 0.0,
        }
    }
}

#[derive(Clone)]
pub(super) struct Replay {
    pub snapshot: Journal,
    pub now: i64,
    pub stepwise: bool,
    pub position: u64,
    pub limit: u64,
    pub speed: u64,
    pub playing: Option<Instant>,
    // Explicit navigation can recenter a paused replay without changing its time.
    pub focus: u64,
}

#[derive(Clone, Default)]
pub struct TraceState {
    pub turn: Option<String>,
    pub(super) pos: Position,
    pub(super) replay: Option<Replay>,
    pub(super) back: Vec<(Option<String>, Position)>,
    binding: Option<(String, u64)>,
    restored_scope: Option<String>,
    preferred_speed: Option<u64>,
    cache: RefCell<Option<Arc<Layout>>>,
}

impl std::fmt::Debug for TraceState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TraceState")
            .field("replay", &self.replay.is_some())
            .field("offset", &self.pos.offset)
            .finish_non_exhaustive()
    }
}

impl TraceState {
    /// Opening from the chat is a root selection. Bind it immediately so
    /// even a bookmark made before another gesture belongs to this session.
    pub fn open_turn(&mut self, j: &Journal, id: &str) {
        if let Some(turn) = j.span(id).filter(|s| s.kind == Kind::Turn) {
            *self = Self {
                turn: Some(turn.id.clone()),
                binding: Some((j.scope().to_owned(), j.generation())),
                ..Default::default()
            };
        }
    }

    fn applies(&self, j: &Journal) -> bool {
        if let Some((scope, generation)) = &self.binding {
            return scope == j.scope() && *generation == j.generation();
        }
        self.restored_scope
            .as_deref()
            .is_none_or(|hash| hash == format!("{:x}", Sha256::digest(j.scope())))
    }

    fn journal<'a>(&'a self, j: &'a Journal) -> &'a Journal {
        self.replay.as_ref().map(|r| &r.snapshot).unwrap_or(j)
    }

    fn layout(&self, j: &Journal) -> Arc<Layout> {
        let mut cache = self.cache.borrow_mut();
        let now = self
            .replay
            .as_ref()
            .map_or_else(|| j.elapsed_ms(), |r| r.now);
        if let Some(layout) = &*cache
            && layout.matches_state(self, j, now)
        {
            return Arc::clone(layout);
        }
        let layout = Arc::new(Layout::build(self, j, now));
        *cache = Some(Arc::clone(&layout));
        layout
    }

    pub fn project(&self, j: &Journal) -> Value {
        if !self.applies(j) {
            self.cache.borrow_mut().take();
            return Self::default().project(j);
        }
        let j = self.journal(j);
        self.layout(j).render(self, j)
    }

    pub fn selected(&self, j: &Journal) -> Option<Target> {
        // A replay is a closed, local snapshot. It cannot grant any access
        // to current output, another session or a later version of a file.
        if !self.applies(j) || self.replay.is_some() {
            return None;
        }
        self.layout(j).target(self, j)
    }

    pub(super) fn speed(&self) -> u64 {
        self.preferred_speed.unwrap_or(1)
    }

    pub fn playing(&self) -> bool {
        self.replay.as_ref().is_some_and(|r| r.playing.is_some())
    }

    pub fn tick(&mut self, j: &Journal) -> bool {
        if !self.applies(j) {
            *self = Self::default();
            return true;
        }
        if let Some(r) = &mut self.replay {
            let Some(start) = r.playing else { return false };
            let elapsed = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
            let advance = elapsed.saturating_mul(r.speed);
            if advance == 0 {
                return false;
            }
            r.position = r.position.saturating_add(advance).min(r.limit);
            r.playing = (r.position < r.limit).then(Instant::now);
            self.center_playhead(j);
            return true;
        }
        let mut changed = false;
        for key in [&mut self.turn, &mut self.pos.selected]
            .into_iter()
            .flatten()
        {
            if let Some(stable) = j.0.aliases.get(key.as_str()) {
                key.clone_from(stable);
                changed = true;
            }
        }
        changed || self.cache.get_mut().as_ref().is_some_and(|c| c.running)
    }

    // Move the viewport only in response to transport and scale changes.
    // A paused inspection stays exactly where the user scrolled it.
    fn follow(&mut self, j: &Journal) {
        if let Some(r) = &mut self.replay {
            r.focus += 1;
            self.center_playhead(j);
        }
    }

    fn center_playhead(&mut self, j: &Journal) {
        let Some(r) = &self.replay else {
            return;
        };
        let row = self.layout(self.journal(j)).playhead_row();
        self.pos.offset = row.unwrap_or(0).saturating_sub(self.pos.limit / 2);
        if !r.stepwise && self.pos.zoom > 1.0 {
            let width = (r.limit as f64 / self.pos.zoom).ceil() as u64;
            let travel = r.limit.saturating_sub(width);
            self.pos.pan =
                r.position.saturating_sub(width / 2).min(travel) as f64 / travel.max(1) as f64;
        }
    }

    fn begin_replay(&mut self, j: &Journal) -> bool {
        if self.replay.is_some() {
            return true;
        }
        let layout = self.layout(j);
        let (stepwise, limit) = layout.replay_range();
        if limit == 0 {
            return false;
        }
        self.replay = Some(Replay {
            snapshot: j.clone(),
            now: layout.now,
            stepwise,
            limit,
            position: 0,
            speed: self.speed(),
            playing: None,
            focus: 0,
        });
        self.pos.offset = 0;
        true
    }

    fn transport(&mut self, j: &Journal, name: &str, value: &Value) -> bool {
        if name == "live" {
            return self.replay.take().is_some();
        }
        if name == "pause" {
            return self
                .replay
                .as_mut()
                .and_then(|r| r.playing.take())
                .is_some();
        }
        if name == "speed" {
            let Some(speed @ (1 | 4 | 10 | 25)) = integer(value) else {
                return false;
            };
            if self.layout(self.journal(j)).replay_range().0 {
                return false;
            }
            if let Some(r) = &mut self.replay {
                r.speed = speed;
                if r.playing.is_some() {
                    r.playing = Some(Instant::now());
                }
            }
            self.preferred_speed = Some(speed);
            return true;
        }
        if name == "seek" && integer(value).is_none()
            || matches!(name, "skip" | "stop") && self.replay.is_none()
            || !self.begin_replay(j)
        {
            return false;
        }
        let skip = (name == "skip")
            .then(|| self.layout(self.journal(j)).skip_ms)
            .flatten();
        let Some(r) = self.replay.as_mut() else {
            return false;
        };
        match name {
            "play" if r.stepwise => {
                r.position = if r.position == r.limit {
                    1
                } else {
                    r.position + 1
                };
            }
            "play" => {
                if r.position == r.limit {
                    r.position = 0;
                }
                r.playing = Some(Instant::now());
            }
            "restart" | "stop" => {
                r.position = 0;
                r.playing = (name == "restart" && !r.stepwise).then(Instant::now);
                self.pos.offset = 0;
            }
            "seek" => r.position = integer(value).unwrap_or(0).min(r.limit),
            "skip" => {
                let Some(to) = skip else { return false };
                r.position = to.min(r.limit);
            }
            _ => return false,
        }
        if r.playing.is_some() {
            r.playing = (r.position < r.limit).then(Instant::now);
        }
        self.follow(j);
        true
    }

    fn remember(&mut self) {
        if self.back.len() >= MAX_BACK {
            self.back.remove(0);
        }
        self.back.push((self.turn.clone(), self.pos.clone()));
    }

    fn focus(&mut self, j: &Journal, id: &str) -> bool {
        let layout = self.layout(self.journal(j));
        let Some(index) = layout.index(id) else {
            return false;
        };
        self.pos.selected = Some(id.to_owned());
        self.pos.hide_detail = false;
        if index < self.pos.offset || index >= self.pos.offset + self.pos.limit {
            self.pos.offset = index.saturating_sub(self.pos.limit / 2);
        }
        true
    }

    fn reveal(&mut self, j: &Journal, id: &str) -> bool {
        let current = self.journal(j);
        let layout = self.layout(current);
        if !layout.contains(current, id) {
            return false;
        }
        let mut ancestors = Vec::new();
        let mut visited = HashSet::new();
        let mut span = current.span(id);
        while let Some(parent) = span.and_then(|s| s.parent.as_deref().or(s.turn.as_deref())) {
            if !visited.insert(parent) {
                break;
            }
            span = current.span(parent);
            if let Some(s) = span {
                ancestors.push((s.id.clone(), s.kind == Kind::Turn));
            }
        }
        self.remember();
        self.pos.filter = Filter::default();
        self.cache.get_mut().take();
        for (parent, turn) in ancestors {
            if turn {
                self.pos.changed.insert(parent);
            } else {
                self.pos.changed.remove(&parent);
            }
        }
        self.focus(j, id)
    }

    pub fn action(&mut self, j: &Journal, action: &Value) -> bool {
        let Some(name) = action.get("action").and_then(Value::as_str) else {
            return false;
        };
        if !self.applies(j) {
            *self = Self::default();
        }
        if self.binding.is_none() {
            self.binding = Some((j.scope().to_owned(), j.generation()));
            self.restored_scope = None;
        }
        let value = &action["value"];
        let id = action["id"].as_str().unwrap_or_default();
        match name {
            "play" | "pause" | "restart" | "stop" | "speed" | "seek" | "skip" | "live" => {
                return self.transport(j, name, value);
            }
            "back" => {
                let Some((turn, pos)) = self.back.pop() else {
                    return false;
                };
                if turn != self.turn {
                    self.replay = None;
                }
                self.turn = turn;
                self.pos = pos;
                self.cache.get_mut().take();
            }
            "turn" | "session" => {
                let target = if name == "turn" {
                    if j.span(id).is_none_or(|s| s.kind != Kind::Turn) {
                        return false;
                    }
                    Some(id.to_owned())
                } else {
                    None
                };
                if self.turn == target {
                    return false;
                }
                self.remember();
                let prev = self.turn.take();
                self.turn = target;
                self.replay = None;
                self.pos = Position {
                    limit: self.pos.limit,
                    ..Default::default()
                };
                if self.turn.is_none()
                    && let Some(turn) = prev
                {
                    self.focus(j, &turn);
                }
            }
            "select" => return self.focus(j, id),
            "dismiss_detail" => {
                self.pos.hide_detail = true;
                self.pos.selected = None;
            }
            "toggle" => {
                let layout = self.layout(self.journal(j));
                if layout.index(id).is_none() {
                    return false;
                }
                if !self.pos.changed.remove(id) {
                    self.pos.changed.insert(id.to_owned());
                }
                self.cache.get_mut().take();
            }
            "reveal" => return self.reveal(j, id),
            "blocker" => {
                let layout = self.layout(self.journal(j));
                return layout
                    .blocker
                    .as_deref()
                    .is_some_and(|id| self.reveal(j, id));
            }
            "expand_all" => {
                let layout = self.layout(self.journal(j));
                let turns: Vec<_> = layout
                    .expandable_turns(self.journal(j))
                    .map(|(s, _)| s.id.clone())
                    .collect();
                let expand = turns.iter().any(|id| !self.pos.changed.contains(id));
                for id in turns {
                    if expand {
                        self.pos.changed.insert(id);
                    } else {
                        self.pos.changed.remove(&id);
                    }
                }
                self.cache.get_mut().take();
                self.pos.offset = 0;
                self.pos.selected = None;
            }
            "next" | "previous" => {
                let layout = self.layout(self.journal(j));
                let Some(id) = layout.navigate(self, self.journal(j), name == "next") else {
                    return false;
                };
                return self.focus(j, &id);
            }
            "reset" | "search" | "filter" | "actor" | "host" | "status" | "slowest" => {
                let text = value.as_str().unwrap_or_default();
                let filter = &mut self.pos.filter;
                match name {
                    "reset" => *filter = Filter::default(),
                    "slowest" => filter.ranked = !filter.ranked,
                    "status" => {
                        let Some(status) = status_filter(text) else {
                            return false;
                        };
                        filter.status = status.into();
                    }
                    "search" => filter.query = safe(text, MAX_LABEL),
                    "actor" => filter.actor = safe(text, MAX_LABEL),
                    "host" => filter.host = safe(text, MAX_LABEL),
                    _ => {
                        // Previously the single picker also stored status values in "filter".
                        match text {
                            "" | "all" => filter.kind.clear(),
                            "tool" | "agent" | "turn" | "wait" | "model" | "background"
                            | "step" | "event" | "gap" => filter.kind = text.into(),
                            _ => {
                                let Some(status) = status_filter(text) else {
                                    return false;
                                };
                                filter.kind.clear();
                                filter.status = status.into();
                            }
                        }
                    }
                }
                self.pos.offset = 0;
                self.pos.selected = None;
                self.pos.hide_detail = false;
                self.follow(j);
            }
            "window" => {
                let Some(offset) = integer(value) else {
                    return false;
                };
                if let Some(field) = action.get("limit") {
                    let Some(limit) = integer(field) else {
                        return false;
                    };
                    self.pos.limit = limit.clamp(1, MAX_ROWS as u64) as usize;
                }
                let layout = self.layout(self.journal(j));
                let n = layout.len();
                let mut first = offset.min(n.saturating_sub(1) as u64) as usize;
                if action["keep_selection"] == true
                    && let Some(index) = layout.selection(self)
                    && !(first..first + self.pos.limit).contains(&index)
                {
                    first = index
                        .saturating_sub(self.pos.limit / 2)
                        .min(n.saturating_sub(self.pos.limit));
                }
                self.pos.offset = first;
                if action["keep_selection"] == true {
                    self.follow(j);
                }
            }
            "zoom" => {
                let Some(zoom) = value.as_f64() else {
                    return false;
                };
                self.pos.zoom = zoom.clamp(1.0, MAX_ZOOM);
                if self.pos.zoom == 1.0 {
                    self.pos.pan = 0.0;
                }
                self.follow(j);
            }
            "pan" => {
                let Some(pan) = value.as_f64() else {
                    return false;
                };
                self.pos.pan = pan.clamp(0.0, 1.0);
            }
            "fit" => {
                self.pos.zoom = 1.0;
                self.pos.pan = 0.0;
                self.follow(j);
            }
            "now" => self.pos.pan = 1.0,
            _ => return false,
        }
        true
    }

    /// No search text, host labels, titles, commands or replay data on disk.
    pub fn bookmark(&self) -> Value {
        let scope = self
            .binding
            .as_ref()
            .map(|(id, _)| format!("{:x}", Sha256::digest(id)))
            .or_else(|| self.restored_scope.clone());
        let mut changed: Vec<_> = self.pos.changed.iter().collect();
        changed.sort_unstable();
        changed.truncate(128);
        json!({
            "scope":scope,
            "turn": self.turn,
            "selected": self.pos.selected,
            "offset": self.pos.offset,
            "zoom": self.pos.zoom,
            "pan": self.pos.pan,
            "filter": self.pos.filter.kind,
            "status": self.pos.filter.status,
            "ranked": self.pos.filter.ranked,
            "changed": changed,
        })
    }

    pub fn restore(&mut self, value: &Value) {
        *self = Self::default();
        let Some(scope) = value["scope"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|v| v.is_ascii_hexdigit()))
        else {
            return;
        };
        self.pos.filter.ranked = value["ranked"] == true;
        for name in ["zoom", "pan", "status", "filter"] {
            self.action(
                &Journal::default(),
                &json!({"action":name,"value":value[name]}),
            );
        }
        self.binding = None;
        self.restored_scope = Some(scope.to_owned());
        let key = |field: &Value| field.as_str().filter(|s| valid_id(s)).map(str::to_owned);
        self.turn = key(&value["turn"]);
        self.pos.selected = key(&value["selected"]);
        self.pos.offset = value["offset"]
            .as_u64()
            .unwrap_or_default()
            .min(MAX_SPANS as u64) as usize;
        if let Some(rows) = value["changed"].as_array() {
            self.pos.changed = rows.iter().take(128).filter_map(key).collect();
        }
    }
}
