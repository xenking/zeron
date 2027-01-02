//! Studio's user-facing mail API. The UI receives opaque, single-snapshot handles.
//! Neither a seat name displayed in a card nor a path from a message is a route.
use crate::harness::ReplyFile;
use serde_json::{Value, json};
use std::{
    io::Read,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use uuid::Uuid;

mod cards;
mod messages;
#[cfg(test)]
mod tests;

use cards::{Card, Page, load};

const CHANGED: &str = "This request changed. Refresh Inbox.";
const UNKNOWN: &str = "Delivery unconfirmed. Check the conversation before sending again.";
const OFFLINE: &str = "OpenRig Studio is unavailable.";
const BAD_DATA: &str = "OpenRig Studio returned an incomplete response.";
const NEEDS: &str = "/api/places/needs/";
const NETWORK: &str = "/api/studio/network";
const MAX_RESPONSE: u64 = 4 * 1024 * 1024;

// Only the local Studio receives requests. Studio resolves a paired machine
// through its own registry. No browser credentials or alternative origin.
pub(super) fn origin(studio: &str) -> Result<String, String> {
    const INVALID: &str = "Set a local OpenRig Studio address in profiles.json.";
    let url = url::Url::parse(studio).map_err(|_| INVALID)?;
    if !matches!(url.scheme(), "http" | "https")
        || !matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err(INVALID.into());
    }
    Ok(url.origin().ascii_serialization())
}

pub(super) fn studio_json(studio: &str, route: &str, body: Option<Value>) -> Result<Value, String> {
    let malformed = if body.is_some() { UNKNOWN } else { BAD_DATA };
    let bytes = studio_bytes(studio, route, body, false)?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| malformed)?;
    if !value.is_object() {
        return Err(malformed.into());
    }
    Ok(value)
}

pub(super) fn studio_press_frame(studio: &str, route: &str) -> Result<String, String> {
    String::from_utf8(studio_bytes(studio, route, None, true)?).map_err(|_| BAD_DATA.into())
}

fn valid_date(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(n, b)| {
            if matches!(n, 4 | 7) {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

fn studio_bytes(
    studio: &str,
    route: &str,
    body: Option<Value>,
    frame: bool,
) -> Result<Vec<u8>, String> {
    let host = origin(studio)?;
    let path = route.split('?').next().unwrap_or_default();
    let pieces = path.split('/').collect::<Vec<_>>();
    let press_piece = match pieces.as_slice() {
        [
            "",
            "api",
            "places",
            "home",
            "press",
            "piece",
            date,
            "front-page",
        ] => valid_date(date),
        [
            "",
            "api",
            "places",
            "home",
            "press",
            "piece",
            date,
            "posts" | "journals",
            slug,
        ] => {
            valid_date(date)
                && !slug.is_empty()
                && slug
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        }
        _ => false,
    };
    let paired_agent = matches!(
        pieces.as_slice(),
        ["", "api", "studio", "machines", machine, "agents", seat, verb]
            if route == path && valid_machine(machine)
                && seat.split_once("%40").is_some_and(|(a, r)| valid_part(a) && valid_part(r))
                && matches!((body.is_some(), *verb), (false, "current") | (true, "send" | "send-with-files"))
    );
    let allowed = if frame {
        path.strip_prefix("/api/places/home/press/frame/")
            .is_some_and(|rest| {
                !rest.is_empty()
                    && rest.split('/').all(|segment| {
                        !segment.is_empty()
                            && segment.bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
                            })
                    })
            })
    } else if paired_agent {
        true
    } else if body.is_some() {
        matches!(
            pieces.as_slice(),
            ["", "api", "places", "needs", "answer" | "reply" | "layer"]
                | ["", "api", "studio", "agents", _, "send" | "send-with-files"]
                | ["", "api", "studio", "network", _, "requests"]
        )
    } else {
        press_piece
            || matches!(
                pieces.as_slice(),
                ["", "api", "places", "needs", "items" | "find" | "sent"]
                    | ["", "api", "places", "home", "press"]
                    | ["", "api", "places", "home", "press", "piece" | "find"]
                    | ["", "api", "studio", "network" | "people" | "agents"]
                    | ["", "api", "studio", "agents", _, "conversation"]
                    | ["", "api", "studio", "network", "sent"]
                    | ["", "api", "studio", "network", _, "messages" | "requests"]
            )
    };
    if !allowed
        || path.contains("..")
        || pieces.contains(&".")
        || route.contains(['\\', '#'])
        || route.chars().any(char::is_control)
        || path.to_ascii_lowercase().contains("%2e")
        || route.len() > 4096
    {
        return Err("Unknown Studio route.".into());
    }
    // Studio rechecks the binding before its 105s paired upload request.
    let timeout = if body.is_some() && path.ends_with("/send-with-files") {
        130
    } else if body.is_some() && paired_agent {
        25
    } else {
        15
    };
    let agent = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout_connect(Duration::from_secs(3))
        .timeout(Duration::from_secs(timeout))
        .build();
    let url = format!("{host}{route}");
    let uncertain = if body.is_some() { UNKNOWN } else { OFFLINE };
    let response = match body {
        Some(data) => agent
            .post(&url)
            .set("Origin", &host)
            .set("Accept", "application/json")
            .send_json(data),
        None => agent
            .get(&url)
            .set(
                "Accept",
                if frame {
                    "text/html"
                } else {
                    "application/json"
                },
            )
            .call(),
    };
    let response = match response {
        Ok(r) if r.status() == 200 => r,
        Err(ureq::Error::Status(401 | 403, _)) => {
            return Err("OpenRig Studio denied access.".into());
        }
        Err(ureq::Error::Status(404, _)) => {
            return Err("Unavailable in this OpenRig Studio.".into());
        }
        Err(ureq::Error::Status(409, _)) => return Err(CHANGED.into()),
        Err(ureq::Error::Status(400 | 422, _)) => {
            return Err("OpenRig Studio declined the request.".into());
        }
        _ => return Err(uncertain.into()),
    };
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| uncertain)?;
    let malformed = if uncertain == UNKNOWN {
        UNKNOWN
    } else {
        BAD_DATA
    };
    if bytes.len() as u64 > MAX_RESPONSE {
        return Err(malformed.into());
    }
    Ok(bytes)
}

fn valid_part(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 120
        && !part.contains("..")
        && part != "."
        && part
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

fn valid_machine(id: &str) -> bool {
    id != "local"
        && id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && valid_part(id)
}

pub(super) fn agent_path(address: &str) -> Option<String> {
    let (seat, rig) = address.split_once('@')?;
    (valid_part(seat) && valid_part(rig)).then(|| format!("{seat}%40{rig}"))
}

// "Your replies" can name the next actor, not necessarily the asker.
// History carries the verified local owner and the original reference.
pub(super) fn requests_for_agent(
    studio: &str,
    address: &str,
    answered: bool,
) -> Result<Vec<Value>, String> {
    let seat = agent_path(address).ok_or(CHANGED)?;
    let page = load(studio, if answered { "decided" } else { "current" }, "")?;
    Ok(page.cards.iter()
        .filter(|c| c.machine.is_none() && c.agent.as_deref() == Some(seat.as_str()))
        .take(32)
        .map(|c|json!({"title":c.ui["title"],"ref":c.ui["ref"],"text":clip(string(&c.ui["text"]),500)}))
        .collect())
}

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn clip(s: &str, len: usize) -> String {
    let mut iter = s
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'));
    let mut out: String = iter.by_ref().take(len).collect();
    if iter.next().is_some() {
        out.push('…');
    }
    out
}

struct Job {
    rx: mpsc::Receiver<Result<Update, String>>,
    cancel: Arc<AtomicBool>,
    writing: bool,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

enum Update {
    Page(Page),
    Thread(Card, String),
    Sent(Value, Result<Page, String>),
}

#[derive(Default)]
pub(super) struct Mail {
    host: String,
    page: Page,
    job: Option<Job>,
    notice: String,
    ready: bool,
    receipt: Option<Value>,
}

impl Mail {
    pub(super) fn needs_attention(&self) -> bool {
        !self.notice.is_empty() || !matches!(self.page.notice.as_str(), "" | "Step saved.")
    }

    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn has_item(&self, id: &str) -> bool {
        self.page.cards.iter().any(|r| r.ui["id"] == id)
    }

    pub(super) fn owns_attachment(&self, owner: &str, id: Option<&str>, key: &str) -> bool {
        let Some(hash) = key.strip_prefix(&format!("rig-mail-{owner}-")) else {
            return false;
        };
        self.page
            .cards
            .iter()
            .any(|r| id.is_none_or(|v| r.ui["id"] == v) && r.ui["attach"] == hash)
    }

    pub(super) fn sent_key(&self) -> Option<&str> {
        self.receipt.as_ref()?["reply_key"].as_str()
    }

    pub(super) fn view(&self) -> Value {
        let p = &self.page;
        json!({
            "busy":self.busy(), "layer":p.layer, "ready":self.ready, "bounded":p.bounded,
            "notice": if self.notice.is_empty(){&p.notice}else{&self.notice},
            "selected":p.selected,"receipt":self.receipt,
            "items":p.cards.iter().map(|c|&c.ui).collect::<Vec<_>>()
        })
    }

    pub(super) fn act(&mut self, studio: &str, arg: &Value) -> Result<(), String> {
        self.act_with_files(studio, arg, Vec::new())
    }

    pub(super) fn act_with_files(
        &mut self,
        studio: &str,
        arg: &Value,
        files: Vec<ReplyFile>,
    ) -> Result<(), String> {
        if !files.is_empty() && arg["action"] != "ask" {
            return Err(CHANGED.into());
        }
        let action = string(&arg["action"]);
        if self.busy() && (action != "load" || self.job.as_ref().is_some_and(|j| j.writing)) {
            return Err("Wait for OpenRig Studio.".into());
        }
        let host = match origin(studio) {
            Ok(h) => h,
            Err(e) => {
                self.reset();
                self.ready = true;
                self.notice = e.clone();
                return Err(e);
            }
        };
        if self.host != host {
            self.reset();
            self.host = host.clone();
        }
        let writing = !matches!(action, "load" | "messages");
        let layer = if action == "load" {
            arg["layer"].as_str().unwrap_or("current")
        } else {
            self.page.layer.as_str()
        };
        let layer = layer.to_owned();
        let op = if action == "load" {
            if !matches!(
                layer.as_str(),
                "current"
                    | "later"
                    | "withdrawn"
                    | "fyi"
                    | "decided"
                    | "sent"
                    | "messages"
                    | "replies"
            ) {
                return Err("Unknown Inbox filter.".into());
            }
            let reference = string(&arg["ref"])
                .trim()
                .trim_start_matches('#')
                .to_owned();
            if reference.len() > 168
                || !reference
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return Err("Invalid request reference.".into());
            }
            self.job = None;
            self.page = Page::new(&layer);
            Action::Read(reference)
        } else {
            let row = self
                .page
                .cards
                .iter()
                .find(|r| r.ui["id"] == arg["id"])
                .ok_or(CHANGED)?;
            if !files.is_empty() && !row.ui["attach"].is_string() {
                return Err(CHANGED.into());
            }
            if action == "messages" && row.ui["messages"] == true {
                Action::Thread(row.clone())
            } else {
                Action::Write(
                    row.clone(),
                    row.prepare(arg)?,
                    files,
                    arg["reply_key"].as_str().map(str::to_owned),
                )
            }
        };
        self.ready = true;
        self.receipt = None;
        self.notice.clear();
        let (tx, rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let signal = cancel.clone();
        thread::Builder::new()
            .name("studio-inbox".into())
            .spawn(move || {
                let _ = tx.send(op.run(&host, &layer, &signal));
            })
            .map_err(|_| "Could not start Inbox.")?;
        self.job = Some(Job {
            rx,
            cancel,
            writing,
        });
        Ok(())
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(job) = &self.job else { return false };
        let writing = job.writing;
        let update = match job.rx.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(if writing { UNKNOWN } else { OFFLINE }.into())
            }
        };
        self.job = None;
        match update {
            Ok(Update::Page(page)) => self.page = page,
            Ok(Update::Thread(card, notice)) => {
                if let Some(row) = self
                    .page
                    .cards
                    .iter_mut()
                    .find(|r| r.ui["id"] == card.ui["id"])
                {
                    *row = card;
                    self.notice = notice;
                }
            }
            Ok(Update::Sent(receipt, result)) => {
                self.receipt = Some(receipt);
                match result {
                    Ok(page) => self.page = page,
                    Err(_) => {
                        self.page.clear();
                        self.notice = "Saved. Refresh Inbox for the latest state.".into();
                    }
                }
            }
            Err(e) => {
                // No blind retries after ambiguous delivery or a stale selection.
                if writing {
                    self.page.clear();
                }
                self.notice = e;
            }
        }
        true
    }
}

enum Action {
    Read(String),
    Thread(Card),
    Write(Card, Write, Vec<ReplyFile>, Option<String>),
}

struct Write {
    action: String,
    route: String,
    body: Value,
}

impl Action {
    fn run(self, host: &str, layer: &str, cancel: &AtomicBool) -> Result<Update, String> {
        match self {
            Self::Read(reference) => load(host, layer, &reference).map(Update::Page),
            Self::Thread(mut row) => {
                let notice = row.conversation(host)?;
                Ok(Update::Thread(row, notice))
            }
            Self::Write(row, mut write, files, key) => {
                // Refresh the exact view and verified recipient before a side effect.
                // Studio checks viewKey and revision again on answer/reply.
                let current = load(host, layer, "")?;
                let matching = current
                    .cards
                    .iter()
                    .filter(|r| r.ui["draft"] == row.ui["draft"])
                    .collect::<Vec<_>>();
                if matching.len() != 1 || !matching[0].still_permitted(&write.action, &row) {
                    return Err(CHANGED.into());
                }
                if !files.is_empty() {
                    if !matching[0].allow_files {
                        return Err(CHANGED.into());
                    }
                    let mut fresh = matching[0].clone();
                    fresh.conversation(host)?;
                    if write.action != "ask"
                        || row.ui["attach"].is_null()
                        || fresh.ui["attach"] != row.ui["attach"]
                        || fresh.binding != row.binding
                        || fresh.endpoint != row.endpoint
                        || fresh.attachment_binding != row.attachment_binding
                    {
                        return Err(CHANGED.into());
                    }
                    write.route.push_str("-with-files");
                    if let Some(endpoint) = &fresh.endpoint {
                        write.body["endpoint"] = json!(endpoint);
                    }
                    if let Some(proof) = &fresh.attachment_binding {
                        write.body["attachmentBinding"] = json!(proof);
                    }
                    write.body["files"] = Value::Array(ReplyFile::rig_packets(&files)?);
                }
                if cancel.load(Ordering::Acquire) {
                    return Err(CHANGED.into());
                }
                let reply = studio_json(host, &write.route, Some(write.body))?;
                let confirmed = match write.action.as_str() {
                    "answer" => {
                        reply["ok"] == true
                            && matches!(
                                string(&reply["outcome"]),
                                "recorded" | "partial" | "already"
                            )
                    }
                    "reply" => reply["ok"] == true && reply["outcome"] == "sent",
                    "request" => reply["ok"] == true && !string(&reply["id"]).is_empty(),
                    "ask" => {
                        reply["delivered"] == true
                            && reply["ok"] != false
                            && (files.is_empty() || reply["files"] == files.len())
                    }
                    "layer" => reply["ok"] == true,
                    _ => false,
                };
                if !confirmed || reply["unknown"] == true {
                    return Err(UNKNOWN.into());
                }
                let mut receipt =
                    json!({"id":row.ui["id"],"action":write.action,"draft":row.ui["draft"]});
                if let Some(key) = key {
                    receipt["reply_key"] = json!(key);
                }
                let refreshed = load(host, layer, "").map(|mut p| {
                    let mut note = None;
                    if let Some(next) = p.cards.iter_mut().find(|r| {
                        r.same_item(&row) && (write.action != "ask" || r.agent == row.agent)
                    }) {
                        p.selected = next.ui["id"].as_str().map(str::to_owned);
                        if matches!(write.action.as_str(), "request" | "ask") {
                            note = Some(
                                next.conversation(host)
                                    .unwrap_or_else(|_| "Sent. Conversation unavailable.".into()),
                            );
                        }
                    }
                    if reply["tell"]["told"] == false {
                        p.notice = "Declined. The agent was not notified.".into();
                    } else if reply["outcome"] == "partial" {
                        p.notice = "Step saved.".into();
                    } else if let Some(n) = note {
                        p.notice = n;
                    }
                    p
                });
                Ok(Update::Sent(receipt, refreshed))
            }
        }
    }
}
