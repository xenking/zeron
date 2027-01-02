//! Metrics count native operations once, independent of tree expansion,
//! search results, and the number of relations involving an operation.
use super::*;

#[derive(Default)]
pub(super) struct Axis {
    domains: HashMap<String, (i64, i64)>,
    pub width: u64,
    pub stepwise: bool,
    pub quality: Quality,
    pub running: bool,
    pub local_observation: bool,
}

impl Axis {
    pub fn unsynced(&self) -> bool {
        self.domains.len() > 1
    }

    pub fn collect(j: &Journal, order: &[usize], now: i64) -> Self {
        let mut axis = Self::default();
        let mut first_host = None;
        let mut same_host = true;
        let mut server_time = false;
        for &i in order {
            let s = &j.0.spans[i];
            let running = live(s);
            axis.running |= running;
            let end = s.end_ms.or_else(|| running.then_some(now));
            let Some(start) = s.start_ms.or(end) else {
                axis.stepwise = true;
                continue;
            };
            let last = end.unwrap_or(start).max(start);
            let host = s.host.as_deref();
            same_host &= *first_host.get_or_insert(host) == host;
            server_time |= s.quality == Quality::Server;
            let range = axis.domains.entry(s.clock.clone()).or_insert((start, last));
            range.0 = range.0.min(start);
            range.1 = range.1.max(last);
            axis.width = axis.width.max(range.1.abs_diff(range.0));
            axis.quality = match (axis.quality, s.quality) {
                (Quality::Observed, _) | (_, Quality::Observed) => Quality::Observed,
                (_, Quality::Server) => Quality::Server,
                (quality, _) => quality,
            };
            if s.end_ms.is_none() && s.status.terminal() {
                axis.stepwise = true;
            }
        }
        axis.stepwise |= axis.unsynced() || axis.width == 0;
        if axis.unsynced() {
            axis.local_observation = same_host && server_time && axis.quality == Quality::Observed;
            axis.quality = Quality::Unknown;
        }
        axis
    }

    pub fn relative(&self, s: &Span, time: i64) -> u64 {
        self.domains
            .get(&s.clock)
            .map_or(0, |(start, _)| time.saturating_sub(*start).max(0) as u64)
    }

    pub fn viewport(&self, p: &state::Position) -> (u64, u64) {
        let width = ((self.width as f64 / p.zoom).ceil() as u64).min(self.width);
        let offset = ((self.width - width) as f64 * p.pan).round() as u64;
        (offset, offset.saturating_add(width))
    }
}

// A wait measured on the client need not hide the server's session duration.
// Only use complete, same-clock turn boundaries. A detached job could extend
// past the last answer and is not covered by this interval.
fn foreground_duration(j: &Journal, order: &[usize]) -> Option<u64> {
    let mut bounds: Option<(&str, i64, i64)> = None;
    for &i in order {
        let s = &j.0.spans[i];
        match s.kind {
            Kind::Gap => continue,
            Kind::Wait | Kind::Tool | Kind::Model if s.turn.is_some() => continue,
            Kind::Turn => {}
            _ => return None,
        }
        let (start, end) = (s.start_ms?, s.end_ms?);
        let (clock, first, last) = bounds.get_or_insert((&s.clock, start, end));
        if *clock != s.clock || end < start {
            return None;
        }
        *first = (*first).min(start);
        *last = (*last).max(end);
    }
    let (_, first, last) = bounds?;
    Some(last.abs_diff(first))
}

fn live(s: &Span) -> bool {
    s.status.active()
        && s.quality == Quality::Observed
        && s.start_ms.is_some()
        && s.end_ms.is_none()
}

#[derive(Clone, Copy, Default)]
pub(super) struct Frame {
    pub status: Status,
    pub start: Option<u64>,
    pub exec: Option<u64>,
    pub end: Option<u64>,
    pub duration: Option<u64>,
    pub final_data: bool,
    pub present: bool,
}

impl Frame {
    pub(super) fn rank_duration(&self, kind: Kind) -> Option<u64> {
        self.duration
            .filter(|&d| d > 0 && !matches!(kind, Kind::Turn | Kind::Gap | Kind::Event))
    }

    pub fn at(s: &Span, axis: &Axis, now: i64, cursor: Option<u64>) -> Self {
        let start = s.start_ms.map(|t| axis.relative(s, t));
        let end = s.end_ms.map(|t| axis.relative(s, t));
        let exec = s.exec_ms.map(|t| axis.relative(s, t));
        if let Some(position) = cursor
            && start.or(end).is_none_or(|t| t > position)
        {
            return Self::default();
        }
        let final_data = cursor.is_none_or(|position| end.is_some_and(|t| t <= position));
        let status = if final_data {
            s.status
        } else if s.kind == Kind::Wait || s.status == Status::Waiting {
            Status::Waiting
        } else if s.status == Status::Queued
            || (s.kind == Kind::Step && exec.is_none_or(|t| cursor.is_some_and(|cut| t > cut)))
        {
            Status::Queued
        } else {
            Status::Running
        };
        let edge = end.or_else(|| live(s).then(|| axis.relative(s, now)));
        let end = match (edge, cursor) {
            (Some(t), Some(cut)) => Some(t.min(cut)),
            _ => edge,
        };
        let interval = start.zip(end).and_then(|(a, b)| b.checked_sub(a));
        let duration = if final_data {
            s.duration_ms.or(interval)
        } else {
            interval
        };
        let exec = exec.filter(|t| {
            cursor.is_none_or(|cut| *t <= cut)
                && start.is_none_or(|start| start <= *t)
                && end.is_none_or(|end| *t <= end)
        });
        Self {
            status,
            start,
            exec,
            end,
            duration,
            final_data,
            present: true,
        }
    }

    pub fn coordinates(&self, axis: &Axis, p: &state::Position) -> (Option<f64>, Option<f64>) {
        let (a, b) = axis.viewport(p);
        let Some(left) = self.start.or(self.end) else {
            return (None, None);
        };
        let right = self.end.unwrap_or(left);
        if right < a || left > b {
            return (None, None);
        }
        let width = (b - a).max(1) as f64;
        let start = left.max(a);
        (
            Some((start - a) as f64 / width),
            Some(right.min(b).saturating_sub(start) as f64 / width),
        )
    }
}

#[derive(Default)]
struct Ranges(Vec<(u64, u64)>);

impl Ranges {
    fn union(&mut self) -> Option<u64> {
        if self.0.is_empty() {
            return None;
        }
        self.0.sort_unstable();
        let mut union = 0u64;
        let mut through = 0;
        for &(a, b) in &self.0 {
            union = union.saturating_add(b.saturating_sub(a.max(through)));
            through = through.max(b);
        }
        Some(union)
    }
}

#[derive(Default, Serialize)]
pub(super) struct Totals {
    pub steps: usize,
    pub turns: usize,
    pub tools: Option<usize>,
    pub agents: usize,
    pub failures: usize,
    attempts: usize,
    participants: usize,
    models: Option<usize>,
    pub(super) duration_ms: Option<u64>,
    active_ms: Option<u64>,
    // Independent clocks cannot be added or aligned. The largest measured
    // interval/union is a lower bound even if every other host overlapped.
    observed_active_ms: Option<u64>,
    pub(super) observed_elapsed_ms: Option<u64>,
    pub background: usize,
    pub waits: usize,
    pub notices: usize,
    waiting_ms: Option<u64>,
    tool_ms: Option<u64>,
    #[serde(flatten)]
    usage: usage::Breakdown,
    pub slowest: Option<String>,
    slowest_ms: Option<u64>,
    partial: bool,
}

impl Totals {
    pub fn collect(
        j: &Journal,
        order: &[usize],
        frames: &[Frame],
        axis: &Axis,
        cursor: Option<u64>,
        turn: Option<&str>,
    ) -> Self {
        let mut totals = Self {
            usage: usage::Breakdown::collect(j, order, frames),
            models: (j.0.coverage == Coverage::Complete).then_some(0),
            tools: (j.0.coverage == Coverage::Complete).then_some(0),
            partial: j.0.coverage != Coverage::Complete || axis.unsynced(),
            ..Default::default()
        };
        let mut active: HashMap<&str, Ranges> = HashMap::new();
        let mut waiting = Ranges::default();
        let mut tools = Ranges::default();
        let mut turn_time = None;
        let bounds = turn
            .and_then(|id| j.0.index.get(id))
            .and_then(|&i| frames[i].start.zip(frames[i].end));
        let mut participants = HashSet::new();
        for &i in order {
            let f = &frames[i];
            if !f.present {
                continue;
            }
            let s = &j.0.spans[i];
            match s.kind {
                Kind::Turn => {
                    totals.turns += 1;
                    turn_time = f.duration;
                }
                Kind::Model => *totals.models.get_or_insert(0) += 1,
                Kind::Agent => totals.agents += 1,
                Kind::Tool => *totals.tools.get_or_insert(0) += 1,
                Kind::Step => {
                    totals.attempts += 1;
                    if let Some((host, actor)) = s.host.as_deref().zip(s.actor.as_deref())
                        && !host.trim().is_empty()
                        && !actor.trim().is_empty()
                    {
                        participants.insert((host, actor));
                    }
                }
                Kind::Gap => continue,
                Kind::Background => totals.background += 1,
                Kind::Wait => totals.waits += 1,
                Kind::Event => totals.notices += 1,
            }
            if s.kind != Kind::Turn {
                totals.steps += 1;
                totals.failures += usize::from(f.status == Status::Failed);
                if let Some(duration) = f.rank_duration(s.kind)
                    && totals.slowest_ms.is_none_or(|prev| duration > prev)
                {
                    totals.slowest = Some(s.id.clone());
                    totals.slowest_ms = Some(duration);
                }
                if let Some(mut range) = f.start.zip(f.end) {
                    // A linked background job can outlive the foreground
                    // response. Its full range belongs to Session only.
                    if let Some((a, b)) = bounds
                        && turn
                            .and_then(|id| j.span(id))
                            .is_some_and(|t| t.clock == s.clock)
                    {
                        range = (range.0.max(a), range.1.min(b));
                        if range.0 > range.1 {
                            continue;
                        }
                    }
                    if s.kind == Kind::Wait || f.status == Status::Waiting {
                        waiting.0.push(range);
                    } else if s.kind == Kind::Step {
                        // A queued workflow packet is not evidence its owner was
                        // executing it. Count only a documented claim to closure.
                        if let Some(exec) = f.exec {
                            if exec <= range.1 {
                                active
                                    .entry(&s.clock)
                                    .or_default()
                                    .0
                                    .push((exec.max(range.0), range.1));
                            }
                        } else {
                            totals.partial = true;
                        }
                    } else if s.kind != Kind::Event && f.status != Status::Queued {
                        active.entry(&s.clock).or_default().0.push(range);
                    }
                    if s.kind == Kind::Tool {
                        tools.0.push(range)
                    }
                } else {
                    totals.partial = true;
                }
            }
        }
        totals.participants = participants.len();
        let measured = active.values_mut().filter_map(Ranges::union).max();
        if axis.unsynced() {
            totals.observed_active_ms = measured;
            if axis.width > 0 {
                totals.observed_elapsed_ms = Some(axis.width);
            }
            totals.duration_ms = if turn.is_some() {
                turn_time
            } else if axis.local_observation {
                foreground_duration(j, order)
            } else {
                None
            };
        } else {
            totals.duration_ms = if turn.is_some() && turn_time.is_some() {
                turn_time
            } else if axis.width > 0 {
                Some(cursor.unwrap_or(axis.width))
            } else if totals.turns == 1 {
                turn_time
            } else {
                None
            };
            totals.active_ms = measured;
            totals.waiting_ms = waiting.union();
            totals.tool_ms = tools.union();
        }
        totals
    }
}
