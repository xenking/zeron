//! The cache retains indices and geometry, never additional transcript text.
//! Only the requested window and one on-demand preview leave Rust.
mod metrics;
mod usage;
use super::*;
use metrics::{Axis, Frame, Totals};
use serde_json::{Value, json};

const MAX_LINKS: usize = 64;

#[derive(Default)]
struct Tree {
    parent: Option<usize>,
    count: usize,
    depth: usize,
    matched: bool,
    shown: bool,
    collapsed: bool,
}

pub(super) struct Layout {
    revision: u64,
    turn: Option<String>,
    filter: state::Filter,
    cut: Option<u64>,
    pub now: i64,
    pub running: bool,
    axis: Axis,
    frames: Vec<Frame>,
    tree: Vec<Tree>,
    rows: Vec<usize>,
    positions: HashMap<Arc<str>, usize>,
    matches: Vec<usize>,
    errors: Vec<usize>,
    errors_omitted: usize,
    totals: Totals,
    longest: u64,
    step_row: Option<usize>,
    pub blocker: Option<String>,
    pub skip_ms: Option<u64>,
    count: usize,
    gaps: Vec<String>,
    groups: Vec<usize>,
}

impl Layout {
    pub fn matches_state(&self, state: &TraceState, j: &Journal, now: i64) -> bool {
        self.revision == j.revision()
            && self.turn.as_deref() == state.turn.as_deref().map(|id| j.resolve(id))
            && self.filter == state.pos.filter
            && self.cut == state.replay.as_ref().map(|r| r.position)
            && (!self.running || now.saturating_sub(self.now) < 100)
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn replay_range(&self) -> (bool, u64) {
        if self.axis.stepwise {
            (true, self.count as u64)
        } else {
            (false, self.axis.width)
        }
    }

    /// Follow the latest visible start or finish. An open ancestor must not
    /// pull the viewport back during gaps between its children.
    pub(super) fn playhead_row(&self) -> Option<usize> {
        self.cut?;
        if self.axis.stepwise {
            return self.step_row;
        }
        self.rows
            .iter()
            .enumerate()
            .max_by_key(|&(row, &i)| {
                let f = self.frames[i];
                let active = !f.final_data;
                let event = if active { f.start } else { f.end.or(f.start) };
                (event, active, row)
            })
            .map(|(row, _)| row)
    }

    pub fn contains(&self, j: &Journal, id: &str) -> bool {
        j.0.index
            .get(id)
            .is_some_and(|&i| self.frames[i].present && self.turn.as_deref() != Some(id))
    }

    pub fn index(&self, id: &str) -> Option<usize> {
        self.positions.get(id).copied()
    }

    pub fn navigate(&self, state: &TraceState, j: &Journal, forward: bool) -> Option<String> {
        let current = self
            .selection(state)
            .and_then(|index| self.matches.binary_search(&index).ok());
        let n = self.matches.len();
        if n == 0 {
            return None;
        }
        let pos = match (current, forward) {
            (Some(x), true) => (x + 1) % n,
            (Some(x), false) => (x + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        };
        Some(j.0.spans[self.rows[self.matches[pos]]].id.clone())
    }

    pub(super) fn selection(&self, state: &TraceState) -> Option<usize> {
        if state.pos.hide_detail {
            return None;
        }
        state
            .pos
            .selected
            .as_deref()
            .and_then(|id| self.index(id))
            .or_else(|| {
                self.filter
                    .active()
                    .then(|| self.matches.first().copied())
                    .flatten()
            })
    }

    pub fn target(&self, state: &TraceState, j: &Journal) -> Option<Target> {
        let index = self.rows[self.selection(state)?];
        let s = &j.0.spans[index];
        Some(Target {
            id: s.id.clone(),
            turn: s.turn.clone(),
            row_id: s.row_id.clone(),
            call_id: s.call_id.clone(),
            session_id: s.session_id.clone(),
            host: s.host.clone(),
            turn_diff: s.turn_diff,
        })
    }

    pub fn build(state: &TraceState, j: &Journal, now: i64) -> Self {
        let turn = state.turn.as_deref().map(|id| j.resolve(id));
        let mut order: Vec<_> = j
            .spans()
            .enumerate()
            .filter_map(|(i, s)| {
                turn.is_none_or(|id| {
                    s.turn.as_deref() == Some(id) || (s.kind == Kind::Turn && s.id == id)
                })
                .then_some(i)
            })
            .collect();
        // Native sequence takes precedence over arrival order. Timestamps
        // do not prove order across hosts or across clock domains.
        order.sort_by_key(|&i| j.0.spans[i].sequence.unwrap_or(i as u64));
        let axis = Axis::collect(j, &order, now);
        let cut = state.replay.as_ref().map(|r| r.position);
        let cursor = cut.filter(|_| !axis.stepwise);
        let count = order
            .iter()
            .filter(|&&i| turn != Some(j.0.spans[i].id.as_str()))
            .count();
        let mut frames = vec![Frame::default(); j.len()];
        let mut skip_ms = None;
        let mut step = 0;
        let mut blocker = None;
        let mut errors = Vec::new();
        let mut errors_omitted = 0;
        for &i in &order {
            let s = &j.0.spans[i];
            let header = turn == Some(s.id.as_str());
            if !header {
                step += 1;
            }
            if axis.stepwise && cut.is_some_and(|x| step > x || (header && x < count as u64)) {
                continue;
            }
            let f = Frame::at(s, &axis, now, cursor);
            frames[i] = f;
            if !f.present {
                continue;
            }
            if f.status == Status::Failed && !header {
                if errors.len() < MAX_LINKS {
                    errors.push(i);
                } else {
                    errors_omitted += 1;
                }
            }
            if f.status == Status::Waiting && blocker.is_none() {
                blocker = Some(s.id.clone());
            }
            if s.kind == Kind::Gap
                && let Some(cut) = cursor
                && let Some(end) = s.end_ms.map(|t| axis.relative(s, t))
                && end.saturating_sub(cut) >= 1000
            {
                skip_ms = Some(end);
            }
        }
        if axis.stepwise && cut.is_some_and(|n| n < count as u64) {
            // In a session ordered by rows the user marker is seen before
            // its children. Delay final receipts until all steps are known.
            for &i in &order {
                if j.0.spans[i].kind == Kind::Turn {
                    frames[i].final_data = false;
                    frames[i].status = Status::Unknown;
                    frames[i].duration = None;
                    frames[i].end = None;
                }
            }
        }
        let mut totals = Totals::collect(j, &order, &frames, &axis, cursor, turn);
        if axis.stepwise && cut.is_some_and(|n| n < count as u64) {
            totals.duration_ms = None;
            totals.observed_elapsed_ms = None;
        }
        let mut layout = Self {
            revision: j.revision(),
            turn: turn.map(str::to_owned),
            filter: state.pos.filter.clone(),
            running: axis.running && cut.is_none(),
            now,
            cut,
            count,
            axis,
            skip_ms,
            blocker,
            errors,
            errors_omitted,
            longest: 0,
            step_row: None,
            totals,
            tree: (0..j.len()).map(|_| Tree::default()).collect(),
            positions: HashMap::new(),
            matches: Vec::new(),
            rows: Vec::new(),
            gaps: j.0.gaps.clone(),
            groups: if turn.is_none() {
                order
                    .iter()
                    .copied()
                    .filter(|&i| {
                        frames[i].present && matches!(j.0.spans[i].kind, Kind::Turn | Kind::Gap)
                    })
                    .collect()
            } else {
                Vec::new()
            },
            frames,
        };
        order.retain(|&i| layout.frames[i].present && turn != Some(&j.0.spans[i].id));
        layout.organize(state, j, &order);
        if layout.axis.stepwise && cut.is_some() {
            // Playback follows native sequence even when the view ranks by duration.
            layout.step_row = order
                .iter()
                .rev()
                .find_map(|&i| layout.index(&j.0.spans[i].id));
        }
        for (from, to) in &j.0.aliases {
            if let Some(index) = layout.index(to) {
                layout.positions.insert(Arc::from(from.as_str()), index);
            }
        }
        layout
    }

    fn organize(&mut self, state: &TraceState, j: &Journal, order: &[usize]) {
        if self.filter.ranked {
            let query = self.filter.query.trim().to_lowercase();
            self.rows = order
                .iter()
                .copied()
                .filter(|&i| {
                    let span = &j.0.spans[i];
                    let f = self.frames[i];
                    f.rank_duration(span.kind).is_some() && matches(span, f, &self.filter, &query)
                })
                .collect();
            self.rows
                .sort_by_key(|&i| std::cmp::Reverse(self.frames[i].duration));
            self.longest = self
                .rows
                .first()
                .and_then(|&i| self.frames[i].duration)
                .unwrap_or(0);
            for (index, &i) in self.rows.iter().enumerate() {
                self.tree[i].matched = true;
                self.matches.push(index);
                self.positions
                    .insert(Arc::from(j.0.spans[i].id.as_str()), index);
            }
            return;
        }
        let mut roots = Vec::new();
        let mut children = vec![Vec::new(); j.len()];
        let query = self.filter.query.trim().to_lowercase();
        for &i in order {
            let s = &j.0.spans[i];
            let parent = s
                .parent
                .as_deref()
                .or_else(|| {
                    (!matches!(s.kind, Kind::Turn | Kind::Background))
                        .then_some(s.turn.as_deref())
                        .flatten()
                })
                .filter(|&id| self.turn.as_deref() != Some(id));
            let node = &mut self.tree[i];
            node.parent = parent
                .and_then(|id| j.0.index.get(id).copied())
                .filter(|&p| self.frames[p].present);
            node.matched = matches(s, self.frames[i], &self.filter, &query);
            node.shown = node.matched;
            node.collapsed = !self.filter.active()
                && ((s.kind == Kind::Turn) ^ state.pos.changed.contains(&s.id));
            if let Some(p) = node.parent {
                children[p].push(i);
            } else {
                roots.push(i);
            }
        }
        // Propagate each match to the nearest already-visible ancestor once.
        // An adversarial parent cycle cannot recurse or expand exponentially.
        if self.filter.active() {
            for &i in order {
                if !self.tree[i].matched {
                    continue;
                }
                let mut parent = self.tree[i].parent;
                while let Some(p) = parent {
                    if self.tree[p].shown {
                        break;
                    }
                    self.tree[p].shown = true;
                    parent = self.tree[p].parent;
                }
            }
        }
        let mut seen = vec![false; j.len()];
        let mut cycle = false;
        let mut stack = Vec::new();
        for &root in roots.iter().chain(order) {
            if seen[root] {
                continue;
            }
            if self.tree[root].parent.is_some() {
                cycle = true;
                self.tree[root].parent = None;
            }
            stack.push((root, 0, true));
            while let Some((i, depth, visible)) = stack.pop() {
                if seen[i] {
                    cycle = true;
                    continue;
                }
                seen[i] = true;
                let node = &mut self.tree[i];
                node.depth = depth;
                node.count = children[i].len();
                node.collapsed &= node.count != 0;
                if visible && node.shown {
                    if node.matched {
                        self.matches.push(self.rows.len())
                    }
                    self.positions
                        .insert(Arc::from(j.0.spans[i].id.as_str()), self.rows.len());
                    self.rows.push(i);
                }
                for &child in children[i].iter().rev() {
                    stack.push((child, depth + 1, visible && node.shown && !node.collapsed));
                }
            }
        }
        if cycle {
            self.gaps.push("Cycle in trace ancestry".into());
        }
    }

    pub(super) fn expandable_turns<'a>(
        &'a self,
        j: &'a Journal,
    ) -> impl Iterator<Item = (&'a Span, bool)> {
        self.groups.iter().filter_map(|&i| {
            let s = j.0.spans[i].as_ref();
            (s.kind == Kind::Turn && self.tree[i].count > 0).then_some((s, self.tree[i].collapsed))
        })
    }

    fn row(&self, i: usize, j: &Journal, state: &TraceState) -> Value {
        let s = &j.0.spans[i];
        let n = &self.tree[i];
        let f = self.frames[i];
        let (x, w) = if self.longest > 0 {
            (
                Some(0.0),
                f.duration.map(|ms| ms as f64 / self.longest as f64),
            )
        } else if state.turn.is_none()
            && !matches!(s.kind, Kind::Turn | Kind::Gap | Kind::Background)
            && state.replay.is_none()
            && state.pos.zoom == 1.0
            && let Some(&parent) = s.turn.as_deref().and_then(|id| j.0.index.get(id))
            && s.clock == j.0.spans[parent].clock
            && let Some((start, end)) = self.frames[parent].start.zip(self.frames[parent].end)
            && let Some(at) = f.start
            && at >= start
            && at <= end
            && end > start
        {
            let span = (end - start) as f64;
            (
                Some((at - start) as f64 / span),
                f.duration.map(|ms| ms.min(end - at) as f64 / span),
            )
        } else {
            f.coordinates(&self.axis, &state.pos)
        };
        let parent = n.parent.map(|p| &j.0.spans[p].id);
        json!({
            "id":s.id,"title":s.title,"kind":s.kind,"status":f.status,
            "parent":parent,"depth":n.depth,"children":n.count,"collapsed":n.collapsed,
            "matched":n.matched,"host":s.host,"actor":s.actor,"quality":s.quality,
            "start_ms":f.start,"exec_ms":f.exec,"end_ms":f.end,"duration_ms":f.duration,
            "x":x,"w":w,"marker":f.start.is_none() || f.end.is_none() || f.start == f.end,
            "turn":s.turn,"row_id":s.row_id,
            "exit":s.detail.exit.filter(|_| f.final_data),
            // Recorded output says nothing about whether the turn succeeded.
            "response": f.final_data && s.kind == Kind::Model &&
                s.usage.as_ref().and_then(|u| u.output_tokens).is_some_and(|n| n > 0),
            "label":s.detail.description.as_deref().filter(|label| f.final_data && s.kind==Kind::Tool && !matches!(*label,"Decision recorded in chat"|"Content hidden")),
        })
    }

    fn detail(&self, i: usize, j: &Journal, state: &TraceState) -> Value {
        let s = &j.0.spans[i];
        let f = self.frames[i];
        let d = &s.detail;
        let mut row = self.row(i, j, state);
        let mut jumps = Vec::new();
        let live = state.replay.is_none();
        if live {
            if s.row_id.is_some() {
                jumps.push("message")
            }
            if s.call_id.is_some() && s.row_id.is_some() {
                jumps.push("result")
            }
            if s.session_id.is_some() {
                jumps.push("session")
            }
            if s.turn_diff {
                jumps.push("turn_diff")
            }
            row["call_id"] = json!(s.call_id);
            row["session_id"] = json!(s.session_id);
            row["turn_diff"] = json!(s.turn_diff);
        }
        let mut edges = Vec::new();
        for edge in &j.0.edges {
            let incoming = edge.to == s.id;
            let id = if incoming {
                &edge.from
            } else if edge.from == s.id {
                &edge.to
            } else {
                continue;
            };
            if self.contains(j, id) {
                edges.push((id, &edge.relation, incoming));
            }
        }
        edges.sort_unstable();
        edges.dedup();
        if let Some((id, _, _)) = edges
            .iter()
            .find(|(_, rel, incoming)| !*incoming && *rel == "retry")
        {
            row["retry"] = json!(id);
            jumps.push("retry");
        }
        row["edges_omitted"] = json!(edges.len().saturating_sub(MAX_LINKS));
        row["edges"] = Value::Array(edges.into_iter().take(MAX_LINKS).filter_map(|(id,relation,incoming)| {
            let other = j.span(id)?;
            Some(json!({"id":id,"title":other.title,"relation":relation,"incoming":incoming}))
        }).collect());
        row["jumps"] = json!(jumps);
        // Inputs and receipts may themselves have arrived late. A snapshot
        // knows the operation's end but not arbitrary delta boundaries.
        if f.final_data {
            if matches!(s.kind, Kind::Turn | Kind::Model)
                && let Some(usage) = &s.usage
            {
                row["usage"] = usage.detail();
            }
            row["description"] = json!(d.description);
            row["command"] = json!(d.command);
            row["input"] = json!(d.input);
            row["output"] = json!(d.output);
            row["error"] = json!(d.error);
            row["exit"] = json!(d.exit);
            row["files"] = json!(d.files);
            row["truncated"] = json!(d.truncated);
            row["omitted"] = json!(d.omitted);
            row["argument_tokens"] = json!(d.argument_tokens);
            row["result_tokens"] = json!(d.result_tokens);
        }
        row
    }

    pub fn render(&self, state: &TraceState, j: &Journal) -> Value {
        let p = &state.pos;
        let playhead_row = self.playhead_row();
        let padding = if playhead_row.is_some() {
            p.limit.saturating_sub(1) / 2
        } else {
            0
        };
        let offset = p.offset.min((self.len() + padding).saturating_sub(p.limit));
        // A native scroll gesture can cover several rows before the next
        // desktop update. Keep a small, bounded margin from the same cut.
        let slice = |start: usize, count: usize| {
            self.rows
                .iter()
                .skip(start)
                .take(count)
                .map(|&i| self.row(i, j, state))
                .collect::<Vec<_>>()
        };
        let margin = p.limit.min(8).min((state::MAX_ROWS - p.limit) / 2);
        let before = offset.min(margin);
        let selected_index = self.selection(state);
        let selection = selected_index.map(|i| self.rows[i]);
        let (a, b) = self.axis.viewport(p);
        let replay = state.replay.as_ref();
        let (stepwise, limit) = self.replay_range();
        let position = replay.map_or(limit, |r| r.position);
        let playhead =
            (!self.filter.ranked && !stepwise && replay.is_some() && (a..=b).contains(&position))
                .then(|| (position - a) as f64 / (b - a).max(1) as f64);
        let coverage = if j.0.coverage == Coverage::Complete
            && (!self.gaps.is_empty() || j.0.cursor.is_some())
        {
            Coverage::Partial
        } else {
            j.0.coverage
        };
        let recent = &self.groups[self.groups.len().saturating_sub(64)..];
        let groups:Vec<_>=recent.iter().map(|&i|{
            let s=&j.0.spans[i];
            json!({"id":s.id,"title":s.title,"duration_ms":self.frames[i].duration,
                "gap":s.kind==Kind::Gap,"status":self.frames[i].status,"collapsed":self.tree[i].collapsed})
        }).collect();
        let errors: Vec<_> = self.errors.iter().map(|&i| &j.0.spans[i].id).collect();
        json!({
            "turn":self.turn, "coverage":coverage, "gaps":self.gaps,
            "groups":groups,"group_count":self.groups.len(),
            "turns_collapsed":self.expandable_turns(j).map(|(_, collapsed)| collapsed).reduce(|a,b| a || b),
            "total":self.len(), "offset":offset,"limit":p.limit,"matches":self.matches.len(),
            "padding":padding, "playhead_index":playhead_row, "playhead_row":playhead_row.map(|i| &j.0.spans[self.rows[i]].id),
            "before":slice(offset-before, before),"after":slice(offset+p.limit, margin),
            "query":p.filter.query,"selected_index":selected_index,"ranked":p.filter.ranked,
            "status_filter": if p.filter.status.is_empty() {"all"} else {p.filter.status.as_str()},
            "filter":if p.filter.kind.is_empty() {"all"} else {p.filter.kind.as_str()},
            "actor":(!p.filter.actor.is_empty()).then_some(&p.filter.actor),
            "host":(!p.filter.host.is_empty()).then_some(&p.filter.host),
            "can_back":!state.back.is_empty(),"earlier":j.0.cursor.is_some(),
            "selected":selection.map(|i| &j.0.spans[i].id),
            "detail":selection.map(|i| self.detail(i, j, state)),
            "rows": slice(offset,p.limit), "totals":self.totals, "errors":errors,
            "errors_omitted":self.errors_omitted,
            "blocker":self.blocker,
            "axis":{"start_ms":a,"end_ms":b,"total_ms":self.axis.width,
                "pan":p.pan,"zoom":p.zoom,"unsynced":self.axis.unsynced(),
                "local_observation":self.axis.local_observation,
                "quality":self.axis.quality, "playhead_x":playhead},
            "replay":{"active":replay.is_some(),"playing":state.playing(),
                "speed":state.speed(),"stepwise":stepwise,"focus":replay.map(|r| r.focus),
                "position_ms":position,"limit_ms":limit,"skip_ms":self.skip_ms}
        })
    }
}

fn matches(s: &Span, frame: Frame, filter: &state::Filter, text: &str) -> bool {
    // A rejected query must not match every protected label.
    if text == WITHHELD || filter.actor == WITHHELD || filter.host == WITHHELD {
        return false;
    }
    let status = frame.status;
    let by_status = |name: &str| match name {
        "" => true,
        "failed" => status == Status::Failed,
        "running" => status == Status::Running,
        "waiting" => status == Status::Waiting,
        "queued" => status == Status::Queued,
        "interrupted" => status == Status::Interrupted,
        "succeeded" => status == Status::Succeeded,
        "cancelled" => status == Status::Cancelled,
        "unknown" => status == Status::Unknown,
        _ => false,
    };
    if !by_status(&filter.status) {
        return false;
    }
    let kind = match filter.kind.as_str() {
        "model" => s.kind == Kind::Model,
        "tool" => s.kind == Kind::Tool,
        "turn" => s.kind == Kind::Turn,
        "step" => s.kind == Kind::Step,
        "agent" => s.kind == Kind::Agent,
        "wait" => s.kind == Kind::Wait,
        "background" => s.kind == Kind::Background,
        "event" => s.kind == Kind::Event,
        "gap" => s.kind == Kind::Gap,
        "" => true,
        _ => false,
    };
    kind && (filter.actor.is_empty() || s.actor.as_ref() == Some(&filter.actor))
        && (filter.host.is_empty() || s.host.as_ref() == Some(&filter.host))
        && (text.is_empty()
            || [
                Some(&s.title),
                s.actor.as_ref(),
                s.host.as_ref(),
                s.detail.command.as_ref().filter(|_| frame.final_data),
                s.detail.description.as_ref().filter(|_| frame.final_data),
                s.usage
                    .as_ref()
                    .and_then(|u| u.model.as_ref())
                    .filter(|_| frame.final_data),
                s.usage
                    .as_ref()
                    .and_then(|u| u.provider.as_ref())
                    .filter(|_| frame.final_data),
            ]
            .into_iter()
            .flatten()
            .chain(s.detail.files.iter().filter(|_| frame.final_data))
            .any(|s| s.to_lowercase().contains(text)))
}
