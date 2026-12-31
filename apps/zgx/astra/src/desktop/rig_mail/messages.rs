use super::*;
use sha2::{Digest, Sha256};

fn line(author: &str, text: &str, at: &str) -> Value {
    json!({"author":clip(author,160),"text":clip(text,4000),"at":clip(at,48)})
}

fn binding(key: &Value) -> Option<String> {
    key.as_str()
        .filter(|v| {
            v.len() == 64
                && v.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
        .map(str::to_owned)
}

// Match Studio's threadOf. An uncorrelated answer belongs to this thread
// only after a message about this card and until the next user message.
fn discussion(messages: &[Value], item: &str, name: &str) -> Vec<Value> {
    let mut rows = vec![];
    let mut mine = false;
    for m in messages {
        let author = if m["from"] == "me" || m["role"] == "user" {
            mine = m["from"] == "me" && m["about"]["item"] == item;
            "You"
        } else if m["from"] == "agent" || m["role"] == "assistant" {
            name
        } else {
            mine = false;
            continue;
        };
        if mine && !string(&m["text"]).is_empty() {
            rows.push(line(author, string(&m["text"]), string(&m["at"])));
        }
    }
    rows.drain(..rows.len().saturating_sub(24));
    rows
}

impl Card {
    pub(super) fn conversation(&mut self, host: &str) -> Result<String, String> {
        let name = string(&self.ui["author"]).to_owned();
        let mut notice = String::new();
        let thread = if self.agent.is_some() {
            let paired = self.machine.is_some();
            let read = if paired { "current" } else { "conversation" };
            let response = studio_json(host, &format!("{}/{read}", self.agent_base()?), None)?;
            let messages = response["messages"].as_array().ok_or(BAD_DATA)?;
            if response["machine"] != json!(self.machine)
                || (!response["seat"].is_null()
                    && agent_path(string(&response["seat"])) != self.agent)
                || response["ok"] == false
                || response["stale"] == true
                || !response["readAt"].is_null()
            {
                return Err(CHANGED.into());
            }
            // Studio pins a Jcode send to this exact snapshot. The token never
            // appears in a Lua table, a UI selector, a URL or an error.
            self.binding = binding(&response["binding"]);
            if !response["binding"].is_null() && self.binding.is_none() {
                return Err(BAD_DATA.into());
            }
            self.endpoint = match &response["endpoint"] {
                Value::Null => None,
                Value::String(v)
                    if v.len() <= 64
                        && v.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                        && v.bytes().all(|b| {
                            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')
                        }) =>
                {
                    Some(v.clone())
                }
                _ => return Err(BAD_DATA.into()),
            };
            if self.endpoint.is_some() {
                self.ui["links"] = Value::Null;
            }
            self.attachment_binding = binding(&response["attachmentBinding"]);
            let remote = paired || self.endpoint.is_some();
            self.ui["ask"] = json!(
                self.ui["reply"] == true
                    && response["canSend"] == true
                    && (!remote || self.binding.is_some())
                    && (response["state"].is_null()
                        || matches!(string(&response["state"]), "working" | "idle"))
            );
            self.ui["attach"] = Value::Null;
            if self.allow_files
                && self.ui["ask"] == true
                && response["canAttach"] == true
                && (if paired {
                    self.attachment_binding.is_some()
                } else {
                    response["attachmentBinding"].is_null()
                })
                && let Some(binding) = &self.binding
            {
                let owner = json!([
                    self.ui["draft"],
                    self.machine,
                    self.agent,
                    binding,
                    self.endpoint,
                    self.attachment_binding
                ]);
                self.ui["attach"] = json!(format!(
                    "{:x}",
                    Sha256::digest(owner.to_string().as_bytes())
                ));
            }
            discussion(messages, &self.id, &name)
        } else if let Some(network) = &self.network {
            let route = format!("{NETWORK}/{network}");
            let requests = studio_json(host, &format!("{route}/requests"), None);
            let dm = studio_json(host, &format!("{route}/messages"), None);
            let mut rows = vec![];
            let reqs = requests
                .as_ref()
                .ok()
                .and_then(|r| r["requests"].as_array());
            let messages = dm
                .as_ref()
                .ok()
                .filter(|r| r["available"] == true)
                .and_then(|r| r["messages"].as_array());
            if reqs.is_none() && messages.is_none() {
                return Err("Conversation unavailable.".into());
            }
            if reqs.is_none() {
                notice = "Requests unavailable.".into();
            } else if messages.is_none() {
                notice = "Agent messages unavailable.".into();
            }
            if let Some(items) = reqs {
                for req in items.iter().take(200) {
                    let (sender, receiver) = if req["direction"] == "received" {
                        (name.as_str(), "You")
                    } else {
                        ("You", name.as_str())
                    };
                    let body = req["text"]
                        .as_str()
                        .or(req["summary"].as_str())
                        .unwrap_or_default();
                    if !body.is_empty() {
                        let mut entry = line(sender, body, string(&req["at"]));
                        entry["truncated"] = json!(
                            req["textTruncated"] == true
                                || req["summaryTruncated"] == true
                                || req["textNotLoaded"] == true
                        );
                        rows.push(entry);
                    }
                    if let Some(a) = req["answer"].as_str().filter(|a| !a.is_empty()) {
                        let mut entry = line(
                            receiver,
                            a,
                            req["answeredAt"]
                                .as_str()
                                .unwrap_or_else(|| string(&req["at"])),
                        );
                        entry["truncated"] = json!(req["answerTruncated"] == true);
                        rows.push(entry);
                    }
                }
            }
            if let Some(items) = messages {
                for dm in items.iter().take(200) {
                    if !string(&dm["text"]).is_empty() {
                        let author = format!("{} → {}", string(&dm["from"]), string(&dm["to"]));
                        let mut entry = line(&author, string(&dm["text"]), string(&dm["at"]));
                        entry["truncated"] = json!(dm["truncated"] == true);
                        rows.push(entry);
                    }
                }
            }
            rows.sort_by(|a, b| string(&a["at"]).cmp(string(&b["at"])));
            self.ui["more"] = json!(
                rows.len() > 48
                    || requests.as_ref().is_ok_and(|r| r["bounded"] == true)
                    || dm.as_ref().is_ok_and(|r| r["more"] == true
                        || r["partial"] == true
                        || r["moreUnknown"] == true)
            );
            rows.drain(..rows.len().saturating_sub(48));
            rows
        } else {
            return Err(CHANGED.into());
        };
        self.ui["thread"] = json!(thread);
        self.ui["loaded"] = json!(true);
        Ok(notice)
    }
}
