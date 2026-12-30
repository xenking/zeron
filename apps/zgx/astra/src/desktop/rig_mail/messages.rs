use super::*;
use sha2::{Digest, Sha256};

fn line(author: &str, text: &str, at: &str) -> Value {
    json!({"author":clip(author,160),"text":clip(text,4000),"at":clip(at,48)})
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
        let thread = if let Some(agent) = &self.agent {
            let response = studio_json(
                host,
                &format!("/api/studio/agents/{agent}/conversation"),
                None,
            )?;
            let messages = response["messages"].as_array().ok_or(BAD_DATA)?;
            // Studio pins a Jcode send to this exact snapshot. The token never
            // appears in a Lua table, a UI selector, a URL or an error.
            self.binding = match response.get("binding") {
                None | Some(Value::Null) => None,
                Some(Value::String(v))
                    if v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()) =>
                {
                    Some(v.to_owned())
                }
                _ => return Err(BAD_DATA.into()),
            };
            self.ui["ask"] = json!(self.ui["reply"] == true && response["canSend"] == true);
            self.ui["attach"] = Value::Null;
            if self.local
                && self.ui["ask"] == true
                && response["canAttach"] == true
                && response["endpoint"].is_null()
                && let Some(binding) = &self.binding
            {
                let owner = json!([self.ui["draft"], binding]);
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
