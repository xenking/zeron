//! A query owns its receivers. Replacing or closing it drops all late replies.
use super::*;
use std::{collections::HashSet, sync::mpsc, thread};

#[derive(Default)]
pub(super) struct Search {
    query: String,
    all: bool,
    targets: Vec<Target>,
}

struct Target {
    tab: u64,
    generation: u64,
    key: String,
    identity: Option<String>,
    name: String,
    state: State,
}

enum State {
    Pending(Instant, mpsc::Receiver<(Instant, Answer)>),
    Done(Answer),
}

struct Answer {
    rows: Vec<Value>,
    status: &'static str,
}

impl Answer {
    fn empty(status: &'static str) -> Self {
        Self {
            rows: vec![],
            status,
        }
    }
}

fn allowed(tab: &Tab) -> bool {
    let v = &tab.harness.view;
    v.online
        && !tab.managed
        && !v.read_only
        && !matches!(tab.host.profile, Profile::Private { .. })
        && tab
            .host
            .self_host_id
            .as_ref()
            .is_none_or(|id| v.host_id.as_ref() == Some(id))
}

fn direct_id(query: &str) -> bool {
    query.len() <= 200
        && query.strip_prefix("session_").is_some_and(|tail| {
            !tail.is_empty()
                && tail
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
        })
}

fn request(client: jcode_sdk::JcodeClient, query: &str, tab: u64, host: &str) -> Answer {
    let Ok(reply) = client.search_sessions(query, Some(30)) else {
        return Answer::empty("Search unavailable");
    };
    if reply.query != query {
        return Answer::empty("Mismatched reply");
    }
    let mut rows = Vec::new();
    let mut limited = reply.truncated;
    for hit in reply.titles.into_iter().chain(reply.messages) {
        if rows.len() == 60 {
            limited = true;
            break;
        }
        if hit.session_id.is_empty() {
            continue;
        }
        let title = if hit.title.is_empty() {
            &hit.session_id
        } else {
            &hit.title
        };
        rows.push(json!({"tab":tab,"host":host,"id":hit.session_id,
            "title":title.chars().take(300).collect::<String>(),
            "snippet":hit.snippet.chars().take(600).collect::<String>(),
            "role":hit.role.as_str(),"message_id":hit.message_id}));
    }
    let status = if limited {
        "More matches available"
    } else if rows.is_empty() && reply.indexed_sessions == 0 {
        "Index empty"
    } else if rows.is_empty() {
        "No matches"
    } else {
        ""
    };
    Answer { rows, status }
}

impl Search {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn start(
        &mut self,
        tabs: &[Tab],
        active: usize,
        query: &str,
        all: bool,
    ) -> Result<(), String> {
        self.clear();
        let query = query.trim();
        if query.is_empty() {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(4);
        let current = tabs.get(active).ok_or("Tab closed")?;
        self.query = query.to_owned();
        self.all = all;
        let direct = direct_id(query);
        let mut seen = HashSet::new();
        let others = tabs.iter().filter(|t| all && !direct && t.id != current.id);
        for tab in std::iter::once(current)
            .chain(others)
            .filter(|t| allowed(t))
        {
            let key = tab.host.session_scope();
            if seen.contains(&key) {
                continue;
            }
            let Some(client) = tab.harness.search_client() else {
                continue;
            };
            seen.insert(key.clone());
            let id = tab.id;
            let name = tab.host.name.clone();
            let state = if direct {
                State::Done(Answer {
                    status: "Open by ID",
                    rows: vec![json!({
                        "tab":id,"host":name,"id":query,"title":query,"snippet":"","role":"id"
                    })],
                })
            } else {
                let (tx, rx) = mpsc::sync_channel(1);
                let q = query.to_owned();
                let host = name.clone();
                let worker = thread::Builder::new()
                    .name("astra-search".into())
                    .spawn(move || {
                        if Instant::now() >= deadline {
                            return;
                        }
                        let answer = request(client, &q, id, &host);
                        let _ = tx.send((Instant::now(), answer));
                    });
                if worker.is_err() {
                    State::Done(Answer::empty("Search unavailable"))
                } else {
                    State::Pending(deadline, rx)
                }
            };
            self.targets.push(Target {
                tab: id,
                generation: tab.harness.view.generation,
                identity: tab.harness.view.host_id.clone(),
                key,
                name,
                state,
            });
        }
        if self.targets.is_empty() {
            return Err("Connect a personal Jcode profile to search.".into());
        }
        Ok(())
    }

    pub(super) fn poll(&mut self, tabs: &[Tab]) -> bool {
        let mut changed = false;
        for target in &mut self.targets {
            let live = tabs.iter().any(|tab| {
                tab.id == target.tab
                    && allowed(tab)
                    && tab.harness.view.generation == target.generation
                    && tab.harness.view.host_id == target.identity
                    && tab.host.session_scope() == target.key
            });
            let result = if !live {
                if matches!(&target.state,State::Done(answer) if answer.status=="Disconnected") {
                    continue;
                }
                Answer::empty("Disconnected")
            } else if let State::Pending(deadline, rx) = &target.state {
                match rx.try_recv() {
                    Ok((when, answer)) if when <= *deadline => answer,
                    Err(mpsc::TryRecvError::Empty) if Instant::now() < *deadline => continue,
                    Err(mpsc::TryRecvError::Disconnected) if Instant::now() < *deadline => {
                        Answer::empty("Search unavailable")
                    }
                    _ => Answer::empty("Timed out"),
                }
            } else {
                continue;
            };
            target.state = State::Done(result);
            changed = true;
        }
        changed
    }

    pub(super) fn contains(&self, tab: u64, id: &str) -> bool {
        self.targets.iter().any(|t| {
            t.tab == tab
                && matches!(&t.state,State::Done(answer)
            if answer.rows.iter().any(|row|row["id"].as_str()==Some(id)))
        })
    }

    pub(super) fn view(&self) -> Value {
        let mut rows = vec![];
        let mut notices = vec![];
        let mut busy = false;
        for target in &self.targets {
            let status = match &target.state {
                State::Pending(..) => {
                    busy = true;
                    "Searching…"
                }
                State::Done(answer) => {
                    rows.extend(answer.rows.iter());
                    answer.status
                }
            };
            if !status.is_empty() {
                notices.push(format!("{} · {status}", target.name));
            }
        }
        if self.targets.is_empty() && !self.query.is_empty() {
            notices.push("Connect a personal Jcode profile to search.".to_owned());
        }
        json!({"query":self.query,"all":self.all,"rows":rows,"busy":busy,"notice":notices.join("  ·  ")})
    }
}
