//! One active owner shares the panel's read job, subscription and one-shot
//! write path. Managed Jcode transcripts remain read-only.
use super::*;
use jcode_desktop_openrig::attention::Kind;

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Card {
    pub body: String,
    pub direct: bool,
    pub recommended: Option<usize>,
}

fn plain(s: &str) -> bool {
    !s.trim().is_empty() && panel::safe(s) == s
}

// One complete question with distinguishable options. Missing revisions,
// permissions, multiple questions and hidden labels always retain review.
fn direct(item: &Item) -> bool {
    let Some([q]) = item.questions.as_deref() else {
        return false;
    };
    let actions = item.actions();
    if !item.plain_question
        || !matches!(item.id, ItemId::Queue { .. })
        || !matches!(item.kind(), Kind::Approval | Kind::HumanTask)
        || !q["question"].as_str().is_some_and(plain)
        || q["id"] == "permission"
        || !(2..=4).contains(&actions.len())
        || q["options"].as_array().map(Vec::len) != Some(actions.len())
        || item.title.as_deref().is_some_and(|s| !plain(s))
        || item.body.as_deref().is_some_and(|s| !plain(s))
        || item.reason.as_deref().is_some_and(|s| !plain(s))
    {
        return false;
    }
    let mut ids = BTreeSet::new();
    let mut labels = BTreeSet::new();
    let mut recommendations = 0;
    actions.iter().enumerate().all(|(i, a)| {
        let entry = &q["options"][i];
        if entry["recommended"] == true {
            recommendations += 1;
        }
        a.versioned_answer().is_some_and(|(question, option)| {
            recommendations <= 1
                && q["id"] == question
                && entry["id"] == option
                && entry["label"] == a.label()
                && ids.insert(option)
                && plain(a.label())
                && a.label().chars().count() <= 24
                && !a.label().chars().any(char::is_control)
                && labels.insert(a.label().trim().to_lowercase())
        })
    })
}

impl Card {
    pub(super) fn new(item: &Item) -> Option<Self> {
        let direct = direct(item);
        if !direct
            && !(matches!(item.id, ItemId::Queue { .. })
                && matches!(item.kind(), Kind::HumanTask | Kind::Approval | Kind::Held)
                && item.actions().len() == 1
                && item.questions.is_none())
        {
            return None;
        }
        let question = item
            .questions
            .as_ref()
            .and_then(|qs| qs.first())
            .and_then(|q| q["question"].as_str());
        let body = [item.body.as_deref(), item.reason.as_deref(), question]
            .into_iter()
            .flatten()
            .filter(|s| Some(*s) != item.title.as_deref())
            .collect::<Vec<_>>()
            .join("\n");
        if direct && !body.is_empty() && !plain(&body) {
            return None;
        }
        Some(Self {
            body: panel::safe(&body),
            direct,
            recommended: item
                .questions
                .as_ref()
                .and_then(|qs| qs.first())
                .and_then(|q| q["options"].as_array())
                .and_then(|options| options.iter().position(|o| o["recommended"] == true))
                .map(|index| index + 1),
        })
    }
}

impl Rig {
    pub(crate) fn follow_decisions(&mut self, owner: Option<(String, String, String)>) -> bool {
        if !self.view.section.is_empty() || self.workflow.is_some() {
            return false;
        }
        let owner = owner
            .filter(|(_, host, native)| self.managed.contains(&(host.clone(), native.clone())));
        if self.view.decision_owner.as_ref() == owner.as_ref().map(|o| &o.0)
            && match (&self.detail, &owner) {
                (Detail::Decisions(h, n), Some((_, host, native))) => h == host && n == native,
                (_, None) => true,
                _ => false,
            }
        {
            return false;
        }
        self.show("");
        let Some((token, host, native)) = owner else {
            return true;
        };
        let Some(base) = self.base.clone() else {
            return false;
        };
        self.detail = Detail::Decisions(host, native);
        self.view.decision_owner = Some(token);
        self.events = Some(Subscription::new(base));
        self.restore_receipt();
        if self.writing() {
            self.view.busy = true;
            self.refresh = true;
        } else {
            self.read(true);
        }
        true
    }
}

// Verify the same executor, unique active seat and opaque binding both on
// display and immediately before dispatch. Read no peer queues as a side effect.
fn snapshot(base: &str, host: &str, native: &str, routes: &[Executor]) -> Option<(Snapshot, Seat)> {
    let mut ids = BTreeSet::from([host.to_owned()]);
    ids.extend(
        routes
            .iter()
            .filter(|r| r.executor_host_id == host)
            .map(|r| r.host_id.clone()),
    );
    let mut fleet = core::fetch_hud_fleet(base, &ids)?;
    managed::resolve_executors(&mut fleet);
    let mut seats = fleet
        .hosts
        .iter()
        .filter_map(|h| Seat::resolve(&fleet, &h.target, native))
        .filter(|s| executor(routes, &s.host, s.endpoint.as_deref()) == Some(host));
    let seat = seats
        .next()
        .filter(|s| seats.next().is_none() && s.binding.is_some())?;
    fleet.hosts.retain(|h| h.target == seat.target);
    let named = fleet
        .hosts
        .iter()
        .flat_map(|h| h.rigs.iter().flatten())
        .flat_map(|rig| rig.pods.iter().flatten())
        .flat_map(|p| &p.seats)
        .filter(|s| s.canonical_session_name == seat.name)
        .count();
    if seat.name.is_none() || named != 1 {
        return None;
    }
    let inbox = core::inbox::human_decisions(&fleet);
    Some((
        Snapshot {
            fleet,
            inbox: Some(inbox),
            ..Default::default()
        },
        seat,
    ))
}

fn belongs(item: &Item, seat: &Seat) -> bool {
    item.source.is_some()
        && item.source == seat.name
        && item.id.host_id() == seat.machine
        && item
            .session
            .as_ref()
            .is_some_and(|s| s.native_id == seat.native && s.target == seat.target)
}

pub(super) fn recheck(
    base: &str,
    seat: &Seat,
    item: &Item,
    routes: &[Executor],
) -> Result<Snapshot, String> {
    executor(routes, &seat.host, seat.endpoint.as_deref())
        .and_then(|host| snapshot(base, host, &seat.native, routes))
        .filter(|(_, fresh)| fresh == seat && belongs(item, fresh))
        .map(|(snap, _)| snap)
        .ok_or_else(|| "This conversation changed or disconnected.".into())
}

impl Page {
    pub(super) fn decisions(&mut self, base: &str, host: &str, native: &str) {
        let Some((snap, seat)) = snapshot(base, host, native, &self.routes) else {
            return;
        };
        let Some(inbox) = &snap.inbox else { return };
        for item in inbox.items.iter().filter(|i| belongs(i, &seat)) {
            let Some(card) = Card::new(item) else {
                continue;
            };
            let Some((id, target)) = panel::can_decide(&snap, item) else {
                continue;
            };
            let mut row = Row {
                label: panel::safe(item.title.as_deref().unwrap_or(item.kind().label())),
                decision: Some(card),
                ..Default::default()
            };
            self.offers(&mut row, id, target, item, Some(&seat));
            self.rows.push(row);
            // Keep the composer bounded. The next request surfaces on refresh.
            break;
        }
    }

    pub(super) fn offers(
        &mut self,
        row: &mut Row,
        host: &str,
        target: &HostTarget,
        item: &Item,
        seat: Option<&Seat>,
    ) {
        let shared = Arc::new(item.clone());
        for action in item.actions() {
            self.offer(
                row,
                action.label(),
                Operation::Decision {
                    host: host.into(),
                    target: target.clone(),
                    item: shared.clone(),
                    offered: action.clone(),
                    seat: seat.cloned().map(Box::new),
                },
            );
        }
    }
}
