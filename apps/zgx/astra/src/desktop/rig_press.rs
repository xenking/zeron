//! Native OpenRig places. Views survive navigation only in this window.
//! Studio never inherits Core credentials or Jcode host permissions.
use super::{
    Desktop,
    rig_mail::{agent_path, origin, requests_for_agent, studio_json, studio_press_frame},
};
use serde_json::{Value, json};
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(super) mod body;

const PRESS: &str = "/api/places/home/press";
const CHANGED: &str = "This issue changed. Refresh Press.";

pub(super) fn local_studio(value: Option<&str>) -> Result<String, String> {
    origin(value.unwrap_or("http://127.0.0.1:9440"))
}

impl Desktop {
    pub(super) fn mail_visible(&self) -> bool {
        matches!(
            self.rig_place.as_str(),
            "Inbox" | "Replies" | "Sent" | "Messages"
        )
    }
    pub(super) fn mail_view(&self) -> Value {
        if self.mail_visible() {
            self.rig_mail.view()
        } else {
            Value::Null
        }
    }
    pub(super) fn files_view(&self) -> Value {
        if self.rig_place == "Files" {
            self.rig_files.view()
        } else {
            Value::Null
        }
    }
    pub(super) fn press_view(&self) -> Value {
        if matches!(self.rig_place.as_str(), "Press" | "People" | "Agents")
            && self.rig_place == self.rig_press.section
        {
            self.rig_press.view()
        } else {
            Value::Null
        }
    }
    pub(super) fn poll_places(&mut self) -> bool {
        let mail = self.rig_mail.poll();
        if mail && let Some(key) = self.rig_mail.sent_key() {
            for tab in &mut self.tabs {
                tab.replies.clear_key("rig", key);
            }
        }
        let files = self.rig_files.poll();
        let press = self.rig_press.poll();
        if self.diagnostics.enabled() {
            if mail {
                self.place_result("mail", self.rig_mail.needs_attention());
            }
            if files {
                self.place_result("files", self.rig_files.needs_attention());
            }
            if press {
                self.place_result("press", !self.rig_press.notice.is_empty());
            }
        }
        mail || files || press
    }
    fn place_result(&self, area: &'static str, attention: bool) {
        let code = if attention { "attention" } else { "ready" };
        self.diagnostics.event(area, code, None, 1);
    }

    pub(super) fn place_action(&mut self, op: &str, arg: &Value) -> Result<(), String> {
        match op {
            "rig_place" => {
                let name = arg["value"].as_str().ok_or("Missing section.")?;
                if !matches!(
                    name,
                    "" | "Inbox"
                        | "Sent"
                        | "Replies"
                        | "Messages"
                        | "Files"
                        | "Press"
                        | "People"
                        | "Agents"
                ) {
                    return Err("Unknown OpenRig section.".into());
                }
                if self.rig_place != name {
                    self.clear_role_voice();
                    self.recording = None;
                    self.rig_place = name.into();
                }
                Ok(())
            }
            "rig_mail" if self.mail_visible() => {
                if self.role_voice.is_some()
                    && !matches!(arg["action"].as_str(), Some("load" | "messages"))
                {
                    return Err("Finish or cancel dictation first.".into());
                }
                self.rig_mail_action(arg)
            }
            "rig_files" if self.rig_place == "Files" => {
                self.rig_files.act(self.rig.local_origin()?, arg)
            }
            "rig_press" if matches!(self.rig_place.as_str(), "Press" | "People" | "Agents") => {
                self.rig_press.act(&self.studio, &self.rig_place, arg)
            }
            _ => Err("Open the corresponding OpenRig view first.".into()),
        }
    }
}

#[derive(Default)]
pub(super) struct Press {
    section: String,
    cards: Vec<Card>,
    detail: Value,
    notice: String,
    more: usize,
    pending: Option<Receiver<Result<Update, String>>>,
}
struct Card {
    data: Value,
    piece: Option<String>,
}
enum Update {
    List(Vec<Card>, usize),
    Detail(Value),
}

impl Press {
    fn view(&self) -> Value {
        json!({"section":self.section,"items":self.cards.iter().map(|c| &c.data).collect::<Vec<_>>(),
        "busy":self.pending.is_some(),"notice":self.notice,"detail":self.detail,"more":self.more})
    }
    fn act(&mut self, studio: &str, section: &str, arg: &Value) -> Result<(), String> {
        let name = arg["action"].as_str().unwrap_or_default();
        if name == "back" {
            self.pending = None;
            self.detail = Value::Null;
            self.notice.clear();
            return Ok(());
        }
        if section != self.section {
            *self = Self {
                section: section.into(),
                ..Self::default()
            };
        }
        if self.pending.is_some() {
            return Err("Wait for the current request.".into());
        }
        let selected = match name {
            "load" => {
                self.detail = Value::Null;
                self.cards.clear();
                self.more = 0;
                None
            }
            "open" if matches!(section, "Press" | "Agents") => {
                let row = self
                    .cards
                    .iter()
                    .find(|r| r.data["id"] == arg["id"])
                    .ok_or(CHANGED)?;
                Some((row.piece.clone().ok_or(CHANGED)?, row.data.clone()))
            }
            _ => return Err(CHANGED.into()),
        };
        let search = arg["query"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(200)
            .collect::<String>();
        let mode = match arg["mode"].as_str() {
            Some("current") => "current",
            Some("decided") => "decided",
            _ => "conversation",
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let host = studio.to_owned();
        let section = section.to_owned();
        std::thread::Builder::new()
            .name("studio-press".into())
            .spawn(move || {
                let result = if let Some((piece, card)) = selected {
                    if section == "Agents" {
                        read_agent(&host, &piece, card, mode)
                    } else {
                        read_piece(&host, &piece, card)
                    }
                } else if section == "Press" {
                    read_index(&host, &search)
                } else {
                    directory(&host, &section)
                };
                let _ = tx.send(result);
            })
            .map_err(|_| "OpenRig reader unavailable.")?;
        self.pending = Some(rx);
        self.notice.clear();
        Ok(())
    }
    fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(_) => self.notice = "OpenRig stopped responding.".into(),
            Ok(Err(e)) => self.notice = e,
            Ok(Ok(Update::List(cards, more))) => {
                self.cards = cards;
                self.more = more;
            }
            Ok(Ok(Update::Detail(page))) => self.detail = page,
        }
        self.pending = None;
        true
    }
}

fn word(v: &Value, key: &str) -> String {
    v[key]
        .as_str()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(360)
        .collect()
}
fn directory(host: &str, section: &str) -> Result<Update, String> {
    let people = section == "People";
    let field = if people { "people" } else { "agents" };
    let data = studio_json(host, &format!("/api/studio/{field}"), None)?;
    let rows = data[field].as_array().ok_or("Directory unavailable.")?;
    let cards = rows
        .iter()
        .take(250)
        .filter_map(|item| {
            let id = word(item, "id");
            let name = ["name", "label", "title", "id"]
                .iter()
                .map(|k| word(item, k))
                .find(|s| !s.is_empty())?;
            let sub = if people {
                if !id.is_empty() && data["person"] == id {
                    "You".to_string()
                } else {
                    String::new()
                }
            } else {
                ["role", "status", "id"]
                    .iter()
                    .map(|k| word(item, k))
                    .find(|s| !s.is_empty() && s != &name)
                    .unwrap_or_default()
            };
            let agent = !people && item["machine"].is_null() && agent_path(&id).is_some();
            Some(Card {
                data: json!({"id":uuid::Uuid::new_v4().to_string(),"title":name,"summary":sub,"agent":agent}),
                piece: agent.then_some(id),
            })
        })
        .collect();
    Ok(Update::List(cards, rows.len().saturating_sub(250)))
}

fn read_agent(host: &str, address: &str, mut card: Value, mode: &str) -> Result<Update, String> {
    let thread = if mode == "conversation" {
        let agent = agent_path(address).ok_or("Invalid agent address.")?;
        let response = studio_json(
            host,
            &format!("/api/studio/agents/{agent}/conversation"),
            None,
        )?;
        let rows = response["messages"]
            .as_array()
            .ok_or("Conversation unavailable.")?;
        let mut thread = Vec::new();
        for row in &rows[rows.len().saturating_sub(40)..] {
            let title = if row["from"] == "me" || row["role"] == "user" {
                "You"
            } else if row["from"] == "agent" || row["role"] == "assistant" {
                card["title"].as_str().unwrap_or("Agent")
            } else {
                continue;
            };
            let Some(text) = row["text"].as_str().filter(|t| !t.trim().is_empty()) else {
                continue;
            };
            let mut chars = text.chars();
            let mut excerpt: String = chars.by_ref().take(4000).collect();
            if chars.next().is_some() {
                excerpt.push('…');
            }
            thread.push(json!({"title":title,"text":excerpt}));
        }
        thread
    } else {
        requests_for_agent(host, address, mode == "decided")?
    };
    card["mode"] = json!(mode);
    card["thread"] = Value::Array(thread);
    Ok(Update::Detail(card))
}

fn read_index(host: &str, query: &str) -> Result<Update, String> {
    let q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", query)
        .append_pair("limit", "100")
        .finish();
    let data = studio_json(host, &format!("{PRESS}/find?{q}"), None)?;
    let days = data["results"].as_array().ok_or("Press unavailable.")?;
    let mut cards = vec![];
    for group in days {
        for item in group["results"].as_array().into_iter().flatten().take(100) {
            let date = word(item, "date");
            let kind = word(item, "kind");
            let slug = word(item, "slug");
            let tail = match kind.as_str() {
                "front-page" => "front-page".into(),
                "post" => format!("posts/{slug}"),
                "journal" => format!("journals/{slug}"),
                _ => continue,
            };
            let title = word(item, "title");
            if title.is_empty() || chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d").is_err() {
                continue;
            }
            if kind != "front-page"
                && (slug.is_empty()
                    || slug.len() > 64
                    || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            {
                continue;
            }
            let key = uuid::Uuid::new_v4().to_string();
            let data = json!({"id":key,"date":date,"day":word(group,"label"),"title":title,"author":word(item,"author"),
                "kind":kind,"summary":word(item,"summary"),"stream":word(item,"name")});
            cards.push(Card {
                data,
                piece: Some(format!("{date}/{tail}")),
            });
            if cards.len() >= 100 {
                break;
            }
        }
        if cards.len() >= 100 {
            break;
        }
    }
    let more = data["more"].as_u64().unwrap_or_default() as usize;
    Ok(Update::List(cards, more))
}

fn read_piece(host: &str, tail: &str, mut card: Value) -> Result<Update, String> {
    let data = studio_json(host, &format!("{PRESS}/piece/{tail}"), None)?;
    let piece = &data["piece"];
    if data["broken"].is_object()
        || piece["date"] != card["date"]
        || piece["kind"] != card["kind"]
        || piece["title"] != card["title"]
    {
        return Err(CHANGED.into());
    }
    let mut content = if let Some(text) = data["text"].as_str() {
        body::post(text)
    } else if let Some(frame) = data["frame"].as_str() {
        let stem = format!("{PRESS}/frame/{tail}");
        if frame.split('?').next() != Some(stem.as_str()) {
            return Err(CHANGED.into());
        }
        let source = studio_press_frame(host, frame)?;
        body::page(&source)
    } else if let Some(text) = data["older"]["digest"]["summary"]
        .as_str()
        .or_else(|| piece["summary"].as_str())
    {
        body::post(text)
    } else {
        return Err("No readable edition.".into());
    };
    if let Some(links) = content["links"].as_array_mut() {
        for reference in piece["needs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if links.len() >= 24 {
                break;
            }
            if !reference.is_empty()
                && reference.len() <= 168
                && reference
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !links
                    .iter()
                    .any(|l| l["page"] == "Inbox" && l["ref"] == reference)
            {
                links.push(json!({"page":"Inbox","ref":reference,"label":reference}));
            }
        }
    }
    card["body"] = content;
    Ok(Update::Detail(card))
}
