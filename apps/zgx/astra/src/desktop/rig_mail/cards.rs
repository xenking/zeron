use super::*;
use sha2::{Digest, Sha256};

pub(super) struct Page {
    pub layer: String,
    pub cards: Vec<Card>,
    pub selected: Option<String>,
    pub bounded: bool,
    pub notice: String,
}

impl Default for Page {
    fn default() -> Self {
        Self::new("current")
    }
}

impl Page {
    pub(super) fn new(layer: &str) -> Self {
        Self {
            layer: layer.to_owned(),
            cards: vec![],
            selected: None,
            bounded: false,
            notice: String::new(),
        }
    }

    pub(super) fn clear(&mut self) {
        self.cards.clear();
        self.selected = None;
    }
}

#[derive(Clone)]
pub(super) struct Card {
    pub ui: Value,
    // All server-owned identifiers and current permissions stay out of the UI.
    pub id: String,
    pub machine: Option<String>,
    view: Value,
    revision: Value,
    pub agent: Option<String>,
    pub network: Option<String>,
    pub binding: Option<String>,
    pub endpoint: Option<String>,
    pub attachment_binding: Option<String>,
    pub allow_files: bool,
    questions: Vec<Value>,
}

fn nonempty(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty())
}

fn first<'a>(values: &[&'a Value]) -> &'a str {
    values.iter().find_map(|v| nonempty(v)).unwrap_or_default()
}

fn network_id(v: &Value) -> Option<String> {
    nonempty(v)
        .filter(|s| {
            s.len() <= 80
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .map(str::to_owned)
}

fn queue_agent(card: &Value) -> Option<&Value> {
    let suffix = card["id"].as_str()?.strip_prefix("qitem-")?;
    if (!card["machine"].is_null() && !valid_machine(string(&card["machine"])))
        || !card["network"].is_null()
        || !card["permission"].is_null()
        || !card["contextRepair"].is_null()
        || !card["linkRequest"].is_null()
        || !(8..=80).contains(&suffix.len())
        || !suffix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return None;
    }
    let who = if card["assignee"]["kind"] == "agent" {
        &card["assignee"]
    } else if !card["asker"].is_null() {
        &card["asker"]
    } else {
        &card["from"]
    };
    (who["kind"] == "agent").then_some(who)
}

fn questions(ask: &Value) -> Vec<Value> {
    ask["questions"].as_array().into_iter().flatten().enumerate().map(|(n,q)|{
        let mut done=None;
        let mut selected=None;
        let answers=&ask["answers"];
        let opts:Vec<_>=q["options"].as_array().into_iter().flatten().enumerate().map(|(m,o)|{
            let id=format!("o{m}");
            if o["id"]=="done" {done=Some(id.clone());}
            if answers[string(&q["id"])]==o["id"] {selected=Some(id.clone());}
            json!({"id":id,"label":clip(string(&o["label"]),150),"recommended":o["recommended"]==true})
        }).collect();
        json!({"id":format!("q{n}"),"title":clip(string(&q["question"]),500),"options":opts,
            "step":done.is_some(),"done":done,"selected":selected})
    }).collect()
}

fn valid_questions(qs: &[Value]) -> bool {
    let distinct = |a: &[Value]| {
        a.iter().all(|q| nonempty(&q["id"]).is_some())
            && a.iter()
                .map(|q| string(&q["id"]))
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                == a.len()
    };
    qs.len() <= 32
        && distinct(qs)
        && qs.iter().all(|q| {
            nonempty(&q["question"]).is_some()
                && q["options"].as_array().is_some_and(|options| {
                    !options.is_empty()
                        && options.len() <= 32
                        && distinct(options)
                        && options.iter().all(|o| nonempty(&o["label"]).is_some())
                })
        })
}

// Only literal, local Studio links are buttons. No file or folder is read
// until the user follows one, and Files checks the chosen Core's allowlist.
fn local_files(ui: &mut Value, evidence: &str) {
    let mut links: Vec<Value> = vec![];
    for k in ["text", "detail", "evidence"] {
        // evidence may also be a filesystem path or external URL. Only use
        // an explicit Studio Files route. Never pass a host path to Files.
        let source = if k == "evidence" {
            if !evidence.starts_with("/files/") || evidence.chars().any(char::is_whitespace) {
                continue;
            }
            evidence
        } else {
            string(&ui[k])
        };
        if !source.contains("/files/") {
            continue;
        }
        let mut markdown = source.to_owned();
        for raw in source
            .split_whitespace()
            .filter(|s| s.starts_with("/files/"))
            .take(6)
        {
            if raw.len() < 1024
                && raw
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
            {
                markdown.push_str(&format!("\n\n[file]({raw})"));
            }
        }
        let parsed = crate::desktop::rig_press::body::post(&markdown);
        for link in parsed["links"].as_array().into_iter().flatten() {
            if links.len() >= 6
                || link["page"] != "Files"
                || links.iter().any(|v| v["ref"] == link["ref"])
            {
                continue;
            }
            let root = string(&link["ref"]["root"]);
            let path = string(&link["ref"]["path"]);
            if root.contains(':')
                || root.is_empty()
                || path.is_empty()
                || path
                    .split('/')
                    .any(|s| s.is_empty() || matches!(s, "." | ".."))
            {
                continue;
            }
            let label = path.rsplit('/').next().unwrap_or_default();
            links.push(json!({"page":"Files","ref":link["ref"],"label":clip(label,120)}));
        }
        if k == "evidence" {
            continue;
        }
        // Keep all non-link source text verbatim, including code.
        for link in &links {
            let r = &link["ref"];
            let url = format!("/files/{}/{}", string(&r["root"]), string(&r["path"]));
            let source = string(&ui[k]);
            let suffix = format!("[{}]({url})", string(&link["label"]));
            if let Some(text) = source.strip_suffix(&suffix) {
                ui[k] = json!(text.trim_end());
            }
        }
    }
    ui["links"] = Value::Array(links);
}

impl Card {
    fn new(host: &str, layer: &str, page: &Value, row: &Value) -> Option<Self> {
        let id = nonempty(&row["id"])?;
        if id.len() > 256 || id.chars().any(char::is_control) {
            return None;
        }
        let machine = if row["machine"].is_null() {
            None
        } else {
            Some(nonempty(&row["machine"])?.to_owned())
        };
        let view = page["viewKey"].clone();
        let mut result = Self {
            id: id.to_owned(),
            machine,
            view,
            revision: row["revision"].clone(),
            agent: None,
            network: None,
            binding: None,
            endpoint: None,
            attachment_binding: None,
            allow_files: false,
            questions: vec![],
            ui: json!({
                "id":Uuid::new_v4().to_string(),"title":clip(string(&row["title"]),240),
                "ref":clip(string(&row["reference"]["ref"]),48),
                "at":clip(first(&[&row["at"],&row["updatedAt"],&row["createdAt"]]),48),
                "author":"","text":"","sender":"","status":clip(first(&[&row["stateWords"],&row["state"],&row["status"]]),120),
                "machine":clip(string(&row["machineName"]),100),"kind":layer,
                "reply":false,"resume":false,"later":false,"restore":false,"decline":false,
                "answer":false,"free":false,"send":false,"ask":false,
                "thread":[],"questions":[],"messages":false,"loaded":false,
            }),
        };
        let ui = &mut result.ui;
        let recipient = match layer {
            "sent" => {
                if row["addressOnly"] != true {
                    result.network = network_id(&row["agentId"]);
                }
                ui["author"] = json!(clip(string(&row["agentName"]), 120));
                ui["sender"] = json!("You");
                ui["title"] = json!(clip(first(&[&row["summary"], &row["agentName"]]), 160));
                ui["text"] = json!(clip(string(&row["summary"]), 4000));
                if row["answered"] == true {
                    ui["status"] = json!("Answered");
                }
                json!([row["agentId"], row["agentAddress"]])
            }
            "messages" => {
                result.network = network_id(&row["id"]);
                ui["author"] = json!(clip(string(&row["name"]), 120));
                ui["title"] = ui["author"].clone();
                ui["sender"] = json!(clip(string(&page["sentAs"]), 120));
                ui["text"] = json!(clip(
                    first(&[&row["unavailable"], &row["label"], &row["useWhen"]]),
                    400
                ));
                ui["machine"] = json!(clip(
                    first(&[&row["tellApart"], &row["place"], &row["owner"]["label"]]),
                    120
                ));
                ui["at"] = json!(clip(string(&row["checkedInAt"]), 48));
                ui["status"] = json!(clip(string(&row["connection"]), 50));
                ui["send"] = json!(
                    result.network.is_some()
                        && row["connection"].is_null()
                        && row["unavailable"].is_null()
                        && page["stale"] != true
                        && page["ended"].is_null()
                        && page["why"].is_null()
                        && page["ok"] != false
                );
                json!([
                    page["network"]["id"],
                    page["sentAsAddress"],
                    page["sentAs"],
                    row["owner"]["id"],
                    row["address"],
                    row["name"],
                    row["connectedAt"]
                ])
            }
            "replies" => {
                ui["author"] = json!(clip(
                    first(&[&row["by"]["who"]["name"], &row["to"]["name"]]),
                    120
                ));
                ui["sender"] = json!("You");
                ui["text"] = json!(clip(string(&row["preview"]), 600));
                if let Some(t) = nonempty(&row["answer"]) {
                    ui["thread"] = json!([{"author":ui["author"],"text":clip(t,600),"at":clip(string(&row["by"]["at"]),48)}]);
                }
                row["op"].clone()
            }
            _ => {
                let ask = &row["ask"];
                let qs = ask["questions"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let valid = (ask["questions"].is_null() || ask["questions"].is_array())
                    && valid_questions(qs);
                let update =
                    row["update"] == true || ask["intent"] == "update" || row["fyi"] == true;
                let permission = !row["permission"].is_null() || !row["contextRepair"].is_null();
                // Studio's title may be abbreviated. Permit a runner decision
                // only when the full action survives projection into the card.
                let command = nonempty(&row["permission"]["command"]);
                let complete = row["permission"].is_null()
                    || command.is_some_and(|s| !s.trim_end().ends_with('…') && clip(s, 12000) == s);
                let answered = !ask["recorded"].is_null()
                    || (!qs.is_empty()
                        && qs
                            .iter()
                            .all(|q| !ask["answers"][string(&q["id"])].is_null()));
                let active = row["readOnly"] != true
                    && row["open"] == true
                    && row["inTerminal"] != true
                    && page["canWrite"] == true
                    && (page["viewKey"].is_string() || page.get("viewKey") == Some(&Value::Null))
                    && page["refresh"] != "failed"
                    && !matches!(layer, "decided" | "withdrawn");
                let revision = nonempty(&row["revision"]).is_some();
                let can_answer = active
                    && page["canAnswer"] == true
                    && complete
                    && valid
                    && revision
                    && !answered
                    && !update
                    && (ask.is_object() && row["parked"] != true && row["linkRequest"].is_null());
                let layers = page["layersKnown"] == true && page["viewKey"].is_string();
                ui["author"] = json!(clip(
                    first(&[
                        &row["network"]["from"],
                        &row["asker"]["name"],
                        &row["from"]["name"],
                        &row["assignee"]["name"]
                    ]),
                    120
                ));
                ui["text"] = json!(clip(
                    first(&[
                        &row["body"],
                        &ask["detail"],
                        &row["permission"]["command"],
                        &row["declined"]["reason"]
                    ]),
                    12000
                ));
                ui["detail"] = json!(if ask["detail"] == row["body"] {
                    String::new()
                } else {
                    clip(string(&ask["detail"]), 4000)
                });
                if let Some(action) = command {
                    if !string(&ui["text"]).contains(action) {
                        ui["detail"] = json!(clip(string(&ui["text"]), 4000));
                        ui["text"] = json!(clip(action, 12000));
                    }
                    if !complete {
                        ui["detail"] = json!("Full action unavailable. Review in Studio.");
                    }
                }
                ui["kind"] = json!(if row["open"] == false {
                    "closed"
                } else if permission {
                    "permission"
                } else if update {
                    "update"
                } else if qs.is_empty() {
                    "todo"
                } else {
                    "decision"
                });
                ui["reply"] = json!(active && !permission && (revision || update));
                ui["resume"] = json!(row["parked"] == true);
                ui["later"] = json!(active && layers && layer == "current");
                ui["restore"] = json!(active && layers && layer == "later");
                ui["decline"] = json!(can_answer && layers && !permission && layer == "current");
                ui["answer"] = json!(can_answer);
                ui["free"] = json!(can_answer && !permission && qs.len() <= 1);
                if valid {
                    ui["questions"] = json!(questions(ask));
                    result.questions = qs.to_vec();
                }
                if let Some(t) = nonempty(&ask["recorded"]["text"]) {
                    let by = &ask["recorded"]["by"];
                    let author = if by["kind"] == "you" {
                        "You"
                    } else {
                        nonempty(&by["name"]).unwrap_or("OpenRig")
                    };
                    let repeated = qs.iter().any(|q| {
                        q["options"].as_array().is_some_and(|options| {
                            options.iter().any(|o| {
                                o["id"] == ask["answers"][string(&q["id"])] && o["label"] == t
                            })
                        })
                    });
                    if !repeated {
                        ui["thread"] = json!([{"author":clip(author,120),
                            "text":clip(t,4000),"at":clip(string(&ask["recorded"]["at"]),48)}]);
                    }
                }
                if result.machine.is_none()
                    && row["network"].is_null()
                    && !permission
                    && row["linkRequest"].is_null()
                {
                    local_files(ui, string(&row["evidence"]));
                }
                if let Some(who) = queue_agent(row)
                    && let Some(agent) = agent_path(string(&who["address"]))
                {
                    result.agent = Some(agent);
                    // The Ask button must name the seat that gets the message,
                    // including a parked task's assignee instead of its author.
                    ui["author"] = json!(clip(nonempty(&who["name"]).unwrap_or("Agent"), 120));
                    result.allow_files = active
                        && revision
                        && page["stale"] != true
                        && page["servedFrom"].is_null()
                        && row["asOf"].is_null()
                        && row["stale"] != true
                        && row["unreadNow"] != true;
                }
                json!([
                    row["from"]["address"],
                    row["asker"]["address"],
                    row["assignee"]["address"],
                    row["network"]["fromId"],
                    row["network"]["toId"],
                    row["for"]["address"],
                    row["title"],
                    row["body"],
                    row["permission"],
                    row["contextRepair"],
                    row["evidence"],
                    ask["detail"],
                    ask["questions"],
                    ask["answers"]
                ])
            }
        };
        ui["messages"] = json!(result.agent.is_some() || result.network.is_some());
        let key = json!([
            host,
            layer,
            result.view,
            result.machine,
            id,
            row["revision"],
            recipient
        ]);
        ui["draft"] = json!(format!("{:x}", Sha256::digest(key.to_string().as_bytes())));
        Some(result)
    }

    pub(super) fn same_item(&self, old: &Self) -> bool {
        self.id == old.id && self.view == old.view && self.machine == old.machine
    }

    pub(super) fn agent_base(&self) -> Result<String, String> {
        let agent = self.agent.as_deref().ok_or(CHANGED)?;
        Ok(match &self.machine {
            Some(machine) => format!("/api/studio/machines/{machine}/agents/{agent}"),
            None => format!("/api/studio/agents/{agent}"),
        })
    }

    pub(super) fn still_permitted(&self, action: &str, old: &Self) -> bool {
        match action {
            "request" => self.ui["send"] == true,
            "layer" => {
                self.ui["later"] == old.ui["later"]
                    && self.ui["restore"] == old.ui["restore"]
                    && self.ui["decline"] == old.ui["decline"]
            }
            "ask" => {
                self.same_item(old)
                    && self.agent.is_some()
                    && self.agent == old.agent
                    && self.ui["reply"] == true
            }
            "answer" => self.ui["answer"] == true && self.ui["free"] == old.ui["free"],
            "reply" => self.ui["reply"] == true && self.ui["resume"] == old.ui["resume"],
            _ => false,
        }
    }

    pub(super) fn prepare(&self, arg: &Value) -> Result<Write, String> {
        let ui = &self.ui;
        let action = string(&arg["action"]);
        let text = string(&arg["text"]).trim();
        let check = |limit| {
            if text.is_empty() || text.encode_utf16().count() > limit {
                Err(format!("Enter 1–{limit} characters."))
            } else {
                Ok(())
            }
        };
        let mut body = json!({"id":self.id,"revision":self.revision,"viewKey":self.view,"operationId":Uuid::new_v4().to_string()});
        if let Some(m) = &self.machine {
            body["machine"] = json!(m);
        }
        let mut route = format!("{NEEDS}{action}");
        match action {
            "layer" => {
                let target = string(&arg["layer"]);
                match target {
                    "later" if ui["later"] == true => (),
                    "current" if ui["restore"] == true => (),
                    "withdrawn" if ui["decline"] == true => {
                        check(300)?;
                        body["reason"] = json!(text);
                    }
                    _ => return Err(CHANGED.into()),
                }
                body["layer"] = json!(target);
            }
            "answer" if ui["answer"] == true => {
                if let Some(choices) = arg["choices"].as_object().filter(|c| !c.is_empty()) {
                    if !text.is_empty() {
                        return Err("Choose an option or enter a written answer.".into());
                    }
                    let mut selected = serde_json::Map::new();
                    for (q, option) in choices {
                        let (n, item) = ui["questions"]
                            .as_array()
                            .and_then(|all| {
                                all.iter()
                                    .enumerate()
                                    .find(|(_, v)| v["id"] == *q && v["selected"].is_null())
                            })
                            .ok_or(CHANGED)?;
                        let m = item["options"]
                            .as_array()
                            .and_then(|opts| opts.iter().position(|o| o["id"] == *option))
                            .ok_or(CHANGED)?;
                        let question = &self.questions[n];
                        selected.insert(
                            string(&question["id"]).to_owned(),
                            question["options"][m]["id"].clone(),
                        );
                    }
                    body["choices"] = Value::Object(selected);
                } else if ui["free"] == true {
                    check(4000)?;
                    body["text"] = json!(text);
                } else {
                    return Err("Choose an offered option.".into());
                }
            }
            "reply" if ui["reply"] == true => {
                check(4000)?;
                body["text"] = json!(text);
            }
            "request" if ui["send"] == true => {
                check(4000)?;
                route = format!(
                    "{NETWORK}/{}/requests",
                    self.network.as_deref().ok_or(CHANGED)?
                );
                body = json!({"text":text});
            }
            "ask" if ui["ask"] == true => {
                check(4000)?;
                if text == "/abort" || text.contains('\0') {
                    return Err("Enter a message without seat commands.".into());
                }
                route = format!("{}/send", self.agent_base()?);
                body = json!({"text":text,"binding":self.binding,
                    "about":{"item":self.id,"ref":string(&ui["ref"]).lines().next(),"title":string(&ui["title"]).lines().next()}});
            }
            _ => return Err(CHANGED.into()),
        }
        Ok(Write {
            action: action.into(),
            route,
            body,
        })
    }
}

fn project(host: &str, layer: &str, data: &Value) -> Result<Page, String> {
    let mut page = Page::new(layer);
    let field = match layer {
        "sent" => "sent",
        "messages" => "agents",
        _ => "items",
    };
    if data["ok"] == false || (field == "items" && data["known"] != true) {
        return Err(match layer {
            "sent" | "messages" => "Network agents unavailable.",
            "replies" => "Select your profile in OpenRig Studio.",
            _ => "Inbox unavailable in OpenRig Studio.",
        }
        .into());
    }
    if data["layer"].is_string() && data["layer"] != layer {
        return Err(CHANGED.into());
    }
    let list = data[field].as_array().ok_or(BAD_DATA)?;
    page.cards = list
        .iter()
        .take(200)
        .filter_map(|row| Card::new(host, layer, data, row))
        .collect();
    page.bounded = page.cards.len() != list.len()
        || [
            "listBounded",
            "bounded",
            "updatesBounded",
            "closedBounded",
            "conversationBounded",
        ]
        .iter()
        .any(|k| data[*k] == true);
    if data["partial"] == true
        || data["stale"] == true
        || data["refresh"] == "failed"
        || data["machinesDown"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
    {
        page.notice = "Some sources are unavailable.".into();
    }
    Ok(page)
}

pub(super) fn load(host: &str, layer: &str, reference: &str) -> Result<Page, String> {
    if !reference.is_empty() {
        let found = studio_json(host, &format!("{NEEDS}find?ref={reference}"), None)?;
        if found["found"] != true {
            return Err("Request not found.".into());
        }
        if let Some(item) = found.get("item").filter(|i| i.is_object()) {
            let mut page = project(host, "decided", &json!({"known":true,"items":[item]}))?;
            page.selected = page.cards.first().map(|r| string(&r.ui["id"]).to_owned());
            return Ok(page);
        }
        if found["open"] == true {
            let id = nonempty(&found["id"]).ok_or(BAD_DATA)?;
            for l in ["current", "later", "fyi"] {
                let mut page = load(host, l, "")?;
                if let Some(r) = page
                    .cards
                    .iter()
                    .find(|c| c.id == id && c.machine.is_none())
                {
                    page.selected = Some(string(&r.ui["id"]).to_owned());
                    return Ok(page);
                }
            }
        }
        return Err("Request no longer available.".into());
    }
    let route = match layer {
        "messages" => NETWORK.to_owned(),
        "sent" => format!("{NETWORK}/sent"),
        "replies" => format!("{NEEDS}sent"),
        "current" => format!("{NEEDS}items"),
        l => format!("{NEEDS}items?layer={l}"),
    };
    project(host, layer, &studio_json(host, &route, None)?)
}
