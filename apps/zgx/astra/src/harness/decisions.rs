use super::*;
use jcode_session_types::routing_gate::reset_clock;
use sdk::{AskAnswer, AskResponse, RoutingGateChoice as Choice, RoutingGateOption as Offer};
use std::collections::BTreeMap;

#[path = "decision_forms.rs"]
mod forms;
pub(crate) use forms::AnswerAttachment;
#[cfg(test)]
#[path = "decision_tests.rs"]
pub(super) mod tests;

pub(super) struct Ask {
    request_id: String,
    tool: String,
    revision: Option<u64>,
    human: bool,
    body: Option<Box<jcode_applet_types::View>>,
}

pub(super) enum Card {
    Ask(Ask),
    Gate {
        gate_id: String,
        options: Vec<Choice>,
    },
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Vote {
    pub stamp: String,
    id: String,
    revision: u64,
    choice: Option<String>,
    #[serde(default)]
    comment: String,
    answers: Option<Vec<AskAnswer>>,
    fields: Option<BTreeMap<String, Value>>,
    #[serde(default)]
    decline: bool,
    #[serde(default)]
    confirm_computer: bool,
}

enum Reply {
    Ask(String, AskResponse, Vec<api::ReplyAttachment>),
    Gate(String, Choice),
}

fn routes(options: Vec<Offer>) -> (Vec<String>, Vec<Choice>) {
    let mut choices = Vec::new();
    for option in options {
        match option {
            Offer::Switch {
                account,
                detail,
                target,
            } => {
                let price = if target.as_ref().is_some_and(|t| t.paid) {
                    " · paid"
                } else {
                    ""
                };
                if let Some(target) = target.filter(|t| !t.model_choices.is_empty()) {
                    for route in target.model_choices {
                        choices.push((
                            format!(
                                "{account} · {} · {} · {}{} · {detail}",
                                route.provider,
                                route.model,
                                route.api_method,
                                if route.paid { " · paid" } else { "" }
                            ),
                            Choice::SwitchModel {
                                route_id: route.route_id,
                            },
                        ));
                    }
                } else {
                    choices.push((
                        format!("Switch to {account} · {detail}{price}"),
                        Choice::Switch { account },
                    ));
                }
            }
            Offer::CompactSwitch {
                account,
                detail,
                target,
            } => {
                let price = if target.is_some_and(|t| t.paid) {
                    " · paid"
                } else {
                    ""
                };
                choices.push((
                    format!("Compact and switch to {account} · {detail}{price}"),
                    Choice::CompactSwitch { account },
                ));
            }
            Offer::RedeemReset {
                account,
                expires_at,
            } => choices.push((
                format!("Redeem {account} reset before {}", reset_clock(expires_at)),
                Choice::RedeemReset,
            )),
            Offer::WaitUntil { resets_at } => choices.push((
                format!("Wait until {}", reset_clock(resets_at)),
                Choice::Wait,
            )),
            Offer::Ack { account } => choices.push((
                format!("Keep spending on {account} for 5 minutes"),
                Choice::Ack { minutes: 5 },
            )),
        }
    }
    choices.push(("Cancel this turn".into(), Choice::Cancel));
    choices
        .into_iter()
        .enumerate()
        .map(|(i, (title, choice))| (format!("{}. {title}", i + 1), choice))
        .unzip()
}

// Jcode expands a reply attachment to an opaque session URI plus a quoted
// name and a byte count. Keep the original record for history and the model.
// This display label never grants file access, even if typed by hand.
fn reply_label(tail: &str) -> Option<(String, usize, &str)> {
    let (id, tail) = tail.split_at_checked(32)?;
    if !id.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let tail = tail.strip_prefix('.')?;
    let ext = tail
        .bytes()
        .take(13)
        .take_while(u8::is_ascii_alphanumeric)
        .count();
    if !(1..=12).contains(&ext) {
        return None;
    }
    // The server uses Rust Debug quoting, including \u{...} for combining
    // marks, plus \u005b for a literal marker. It rejects path separators.
    let token_len = 32 + 1 + ext;
    let tail = tail[ext..].strip_prefix(" (\"")?;
    let end = tail
        .as_bytes()
        .windows(2)
        .take(255 * 6)
        .position(|b| b[0] != b'\\' && b[1] == b'"')?
        + 1;
    let mut chunks = tail[..end].split("\\u{");
    let mut name = chunks.next()?.to_owned();
    for chunk in chunks {
        let (hex, next) = chunk.split_once('}')?;
        name.push(char::from_u32(u32::from_str_radix(hex, 16).ok()?)?);
        name.push_str(next);
    }
    let name = name
        .replace("\\\"", "\"")
        .replace("\\u005b#file ", "[#file ");
    if name.is_empty()
        || name.len() > 255
        || name.contains(['/', '\\'])
        || matches!(name.as_str(), "." | "..")
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    let canonical = format!("{name:?}").replace("[#file ", "\\u005b#file ");
    if canonical[1..canonical.len() - 1] != tail[..end] {
        return None;
    }
    let tail = tail[end..].strip_prefix("\", ")?;
    let digits = tail.bytes().take(9).take_while(u8::is_ascii_digit).count();
    if tail[..digits].parse::<u32>().ok()? > 10 << 20 {
        return None;
    }
    Some((name, token_len, tail[digits..].strip_prefix(" bytes)")?))
}

#[cfg(test)]
fn reply_text(text: &str) -> String {
    reply_display(text, &mut history_files::Files::default())
}

pub(super) fn reply_display(mut text: &str, files: &mut history_files::Files) -> String {
    const PREFIX: &str = "session-file://";
    let mut out = String::new();
    while let Some((before, tail)) = text.split_once(PREFIX) {
        out.push_str(before);
        if let Some((name, end, rest)) = reply_label(tail) {
            if let Some(n) = files.reply(&name, &format!("{PREFIX}{}", &tail[..end])) {
                out.push_str(&format!("[#file {n}]"));
                text = rest;
                continue;
            }
            out.push('[');
            out.push_str(&name);
            out.push(']');
            text = rest;
        } else {
            out.push_str(PREFIX);
            text = tail;
        }
    }
    out.push_str(text);
    out
}

// This is intentionally independent of prose in the model's output.
pub(super) fn settlement(record: &Value) -> String {
    settlement_with_files(record, &mut history_files::Files::default())
}

pub(super) fn settlement_with_files(record: &Value, files: &mut history_files::Files) -> String {
    let mut reply_text = |text: &str| reply_display(text, files);
    let mut lines = Vec::new();
    let response = &record["response"];
    if let Some(reason) = record["withdrawal_reason"].as_str() {
        lines.push(format!("Withdrawn · {reason}"));
    } else if response["answers"].is_null() && response["fields"].is_null() {
        lines.push("Declined".into());
    } else {
        lines.push("Answered".into());
    }
    if let Some(by) = record["answered_by"]
        .as_str()
        .filter(|by| *by != "client astra-zgx")
    {
        lines[0].push_str(&format!(" · {by}"));
    }
    for (i, q) in record["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if let Some(question) = q["question"].as_str() {
            lines.push(question.into());
        }
        let a = &response["answers"][i];
        for label in a["selected"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            lines.push(match a["comments"][label].as_str() {
                Some(note) => format!("{label} · {}", reply_text(note)),
                None => label.to_string(),
            });
        }
        if let Some(text) = a["other"].as_str() {
            lines.push(reply_text(text));
        }
    }
    for (k, v) in response["fields"].as_object().into_iter().flatten() {
        lines.push(format!(
            "{k} · {}",
            v.as_str().map_or_else(|| v.to_string(), &mut reply_text)
        ));
    }
    lines.join("\n")
}

fn typed_choices(question: &sdk::AskQuestion) -> bool {
    question.approval.as_ref().is_some_and(|a| {
        !a.choices.is_empty()
            && a.choices.len() == question.options.len()
            && a.choices
                .iter()
                .zip(&question.options)
                .all(|(choice, opt)| choice.label() == opt.label)
            && a.choices.iter().collect::<HashSet<_>>().len() == a.choices.len()
            && !question.allow_other
            && !question.multi_select
    })
}

impl Worker {
    fn drop_card(&mut self, id: &str) {
        if let Some(draft) = self
            .view
            .decisions
            .iter()
            .find(|d| d.id == id)
            .and_then(|d| d.draft.as_ref())
        {
            draft.retire();
        }
        self.session.cards.remove(id);
        self.view.decisions.retain(|c| c.id != id);
    }

    fn close_card(&mut self, id: &str) {
        self.drop_card(id);
        self.session.settled.insert(id.to_owned());
        // A later background error may already have replaced this answer's alert.
        if let Some((_, message)) = self.session.answer_error.take_if(|(owner, _)| owner == id)
            && self.view.error.as_ref() == Some(&message)
        {
            self.view.error = None;
        }
    }

    pub(super) fn settle_call(&mut self, tool: &str, record: Value) {
        let ids: Vec<_> = self
            .session
            .cards
            .iter()
            .filter_map(|(id, card)| match card {
                Card::Ask(ask) if !tool.is_empty() && ask.tool == tool => Some(id.clone()),
                _ => None,
            })
            .collect();
        for id in ids {
            self.close_card(&id);
        }
        let mut files = history_files::Files::default();
        let message = settlement_with_files(&record, &mut files);
        self.view.decision_notice = Some(message.clone());
        if let Some(row) = self.view.rows.iter_mut().find(|r| {
            r.detail["tool"]["id"].as_str() == Some(tool) || r.id == format!("tool:{tool}")
        }) {
            row.timestamp_ms = row.timestamp_ms.or_else(super::transcript::observed_ms);
            row.detail["ask"] = record;
            // Live tool IDs can change when the completed turn is stored.
            row.files = files.project(&mut row.detail, None);
            row.text = message;
        }
    }

    pub(super) fn decision(&mut self, event: ApiEvent) {
        let Some(session) = self.view.session_id.as_deref() else {
            return;
        };
        let mut opener = None;
        let (mut decision, card) = match event {
            ApiEvent::AskRequest {
                session_id,
                request_id,
                tool_call_id,
                requester_label,
                questions,
                kind,
                revision,
                body,
                opened_by,
            } if session_id == session => {
                let id = format!("ask:{request_id}");
                let rev = revision.unwrap_or_default();
                if request_id.is_empty()
                    || self.session.settled.contains(&id)
                    || self
                        .session
                        .decision_revisions
                        .get(&id)
                        .is_some_and(|previous| *previous >= rev)
                {
                    return;
                }
                let name = json!(kind).as_str().unwrap_or("question").to_owned();
                let computer = name == "computer_use";
                let typed = questions.len() == 1 && typed_choices(&questions[0]);
                let groupable =
                    typed && matches!(name.as_str(), "mcp_approval" | "worker_mcp_approval");
                let choices = if questions.len() == 1 {
                    questions[0]
                        .options
                        .iter()
                        .map(|o| o.label.clone())
                        .collect()
                } else {
                    Vec::new()
                };
                let mut title = questions
                    .iter()
                    .map(|q| {
                        if let Some(a) = &q.approval {
                            format!("{}\n{} · {}\n{}", q.question, a.server, a.tool, a.arguments)
                        } else {
                            q.question.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let mut blocked = self.view.read_only
                    || self.private
                    || kind.is_owner_approval()
                    || (computer
                        && (!self.local
                            || !typed
                            || !questions[0].approval.as_ref().is_some_and(|a| {
                                a.choices.len() == 3
                                    && a.choices.iter().all(|c| {
                                        matches!(
                                            c,
                                            sdk::ApprovalChoice::NotNow
                                                | sdk::ApprovalChoice::Deny
                                                | sdk::ApprovalChoice::AllowForSession
                                        )
                                    })
                            })))
                    || (matches!(name.as_str(), "mcp_approval" | "worker_mcp_approval") && !typed)
                    || (kind.is_question() && questions.iter().any(|q| q.approval.is_some()));
                let mut fields = Vec::new();
                let mut layout = None;
                if let Some(body) = body.as_ref() {
                    match forms::project(body) {
                        Ok((text, controls, tree)) => {
                            if kind.is_question() {
                                layout = Some(tree);
                            }
                            if !text.is_empty() {
                                if !title.is_empty() {
                                    title.push('\n');
                                }
                                title.push_str(&text);
                            }
                            fields = controls;
                            if title.trim().is_empty() {
                                title = fields
                                    .first()
                                    .and_then(|f| f["label"].as_str())
                                    .unwrap_or("Question")
                                    .to_string();
                            }
                        }
                        Err(e) => {
                            blocked = true;
                            title.push_str(&format!("\n{e}"));
                        }
                    }
                }
                blocked |= (questions.is_empty() && fields.is_empty())
                    || (kind.is_human_approval()
                        && (questions.len() != 1
                            || fields.iter().any(|f| f["id"] != "approval_note")));
                if blocked {
                    title.push_str("\nAnswer in the authorized Jcode client.");
                }
                let requester =
                    requester_label.or_else(|| opened_by.as_ref().map(|o| o.client.clone()));
                opener = opened_by;
                let decision = Decision {
                    id,
                    kind: name,
                    title,
                    revision: rev,
                    choices,
                    gate_accounts: Vec::new(),
                    blocked,
                    requester,
                    questions,
                    owner: session_id,
                    stamp: Uuid::new_v4().to_string(),
                    fields,
                    layout,
                    images: Vec::new(),
                    attachments: Vec::new(),
                    draft: None,
                    groupable,
                };
                (
                    decision,
                    Card::Ask(Ask {
                        request_id,
                        tool: tool_call_id,
                        revision,
                        human: kind.is_human_approval(),
                        body,
                    }),
                )
            }
            ApiEvent::RoutingGate {
                session_id,
                gate_id,
                reason,
                options,
                limit,
                wait,
            } if session_id == session => {
                let id = format!("gate:{gate_id}");
                if gate_id.is_empty() || self.session.settled.contains(&id) {
                    return;
                }
                // A first-turn gate can precede opening the model picker.
                // Read metadata once on this same connection. An older server
                // failing the optional read must not hide the offered actions.
                if !self.private
                    && !self.view.read_only
                    && self.view.routing.is_null()
                    && self.client.supports(sdk::ROUTING_CAPABILITY)
                    && let Ok(view) = self.client.routing_view()
                {
                    self.view.routing = json!(view);
                }
                let revision = self
                    .session
                    .decision_revisions
                    .get(&id)
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(1);
                // The account held at the gate and each explicit offer already
                // have their own rows. Show the others as explanations only.
                let gate_accounts = options
                    .iter()
                    .filter_map(|option| match option {
                        Offer::Switch { account, .. } | Offer::CompactSwitch { account, .. } => {
                            Some(account.clone())
                        }
                        _ => None,
                    })
                    .chain(limit.iter().map(|l| l.account.clone()))
                    .collect();
                let (choices, options) = routes(options);
                let mut title = reason;
                if let Some(l) = limit {
                    title.push_str(&format!("\n{} · {} · {}", l.account, l.provider, l.model));
                    if let Some(window) = l.window {
                        title.push_str(&format!(" · {window}"));
                    }
                    if let Some(used) = l.used_percent {
                        title.push_str(&format!(" · {used}% used"));
                    }
                    if let Some(max) = l.threshold_percent {
                        title.push_str(&format!(" · {max}% threshold"));
                    }
                }
                if let Some(wait) = wait {
                    title.push_str(&format!(
                        "\nWaiting · next check {} · reset {}",
                        reset_clock(wait.recheck_at),
                        reset_clock(wait.resets_at)
                    ));
                }
                let decision = Decision {
                    id,
                    kind: "routing".into(),
                    title,
                    revision,
                    choices,
                    gate_accounts,
                    blocked: self.view.read_only
                        || self.private
                        || !self.client.supports(sdk::ROUTING_CAPABILITY),
                    requester: None,
                    questions: Vec::new(),
                    owner: session_id,
                    stamp: Uuid::new_v4().to_string(),
                    fields: Vec::new(),
                    layout: None,
                    images: Vec::new(),
                    attachments: Vec::new(),
                    draft: None,
                    groupable: false,
                };
                (decision, Card::Gate { gate_id, options })
            }
            ApiEvent::AskClosed {
                session_id,
                request_id,
                closure,
            } if session_id == session => {
                self.close_card(&format!("ask:{request_id}"));
                let c = json!(closure);
                let message = c["reason"]
                    .as_str()
                    .map(|r| format!("Withdrawn · {r}"))
                    .unwrap_or_else(|| {
                        format!(
                            "Answered by {}",
                            c["by"].as_str().unwrap_or("another client")
                        )
                    });
                self.view.decision_notice = Some(message.clone());
                self.view.status = message;
                return;
            }
            ApiEvent::ClientAskResolved {
                session_id,
                request_id,
                resolution,
                ..
            } if session_id == session => {
                self.close_card(&format!("ask:{request_id}"));
                let outcome = json!(resolution);
                self.view.decision_notice = Some(match outcome["outcome"].as_str() {
                    Some("answered") => settlement(&outcome["record"]),
                    Some("withdrawn") => format!(
                        "Withdrawn · {}",
                        outcome["reason"].as_str().unwrap_or_default()
                    ),
                    _ => "Session closed".into(),
                });
                self.session.refresh = true;
                return;
            }
            ApiEvent::AskSettled {
                session_id,
                tool_call_id,
                record,
            } if session_id == session => {
                self.settle_call(&tool_call_id, json!(record));
                return;
            }
            ApiEvent::RoutingGateClosed {
                session_id,
                gate_id,
            } if session_id == session => {
                self.close_card(&format!("gate:{gate_id}"));
                return;
            }
            _ => return,
        };
        self.drop_card(&decision.id);
        if let Card::Ask(ask) = &card
            && let Err(e) = self.restore_answer_draft(&mut decision, ask, opener)
        {
            self.view.decision_notice = Some(e);
        }
        self.session
            .decision_revisions
            .insert(decision.id.clone(), decision.revision);
        self.session.cards.insert(decision.id.clone(), card);
        self.view.decisions.push(decision);
    }

    // Kept for native callers submitting ordinary legacy questions. Privileged
    // decisions always require the opaque stamp issued to this attachment.
    pub(super) fn answer(
        &mut self,
        id: String,
        revision: u64,
        selection: Option<(String, String)>,
        form: Option<Vec<AskAnswer>>,
    ) -> Result {
        let offer = self
            .view
            .decisions
            .iter()
            .find(|d| d.id == id && d.kind == "question" && d.fields.is_empty())
            .ok_or("Review the active decision first")?;
        let mut vote = Vote {
            id,
            revision,
            stamp: offer.stamp.clone(),
            decline: selection.is_none() && form.is_none(),
            answers: form,
            ..Default::default()
        };
        if let Some((choice, comment)) = selection {
            vote.choice = Some(choice);
            vote.comment = comment;
        }
        self.decide(vec![vote])
    }

    fn prepare(&self, vote: Vote, grouped: bool) -> Result<(String, Reply)> {
        let offer = self
            .view
            .decisions
            .iter()
            .find(|c| {
                c.id == vote.id
                    && c.stamp == vote.stamp
                    && c.revision == vote.revision
                    && !c.blocked
                    && Some(&c.owner) == self.view.session_id.as_ref()
            })
            .ok_or("This decision has changed. Review the current request.")?;
        if (grouped && !offer.groupable)
            || (offer.kind == "computer_use" && !self.local)
            || self.view.read_only
            || self.private
        {
            return Err("This approval is not available on this connection".into());
        }
        let card = self
            .session
            .cards
            .get(&offer.id)
            .ok_or("Decision expired")?;
        let reply = match card {
            Card::Gate { gate_id, options } => {
                let choice = vote.choice.ok_or("Select an offered route")?;
                let idx = offer
                    .choices
                    .iter()
                    .position(|c| *c == choice)
                    .ok_or("Route not offered")?;
                Reply::Gate(gate_id.clone(), options[idx].clone())
            }
            Card::Ask(ask) => {
                let (response, parts) = forms::response(
                    offer,
                    ask,
                    vote,
                    self.client.supports(api::REPLY_ATTACHMENTS_CAPABILITY),
                )?;
                Reply::Ask(ask.request_id.clone(), response, parts)
            }
        };
        Ok((offer.id.clone(), reply))
    }

    pub(super) fn decide(&mut self, votes: Vec<Vote>) -> Result {
        if votes.is_empty() || votes.len() > 64 {
            return Err("Choose up to 64 pending approvals".into());
        }
        let grouped = votes.len() > 1;
        let mut seen = HashSet::new();
        let mut prepared = Vec::new();
        for vote in votes {
            if !seen.insert(vote.id.clone()) {
                return Err("Repeated decision".into());
            }
            let stamp = vote.stamp.clone();
            let (id, reply) = self.prepare(vote, grouped)?;
            prepared.push((id, stamp, reply));
        }
        let session = self.id()?.to_owned();
        for (id, stamp, reply) in prepared {
            self.active()?;
            // A preceding reply can settle other pending questions. Consume
            // those events before considering the next member of the group.
            for _ in 0..256 {
                let Some(event) = self
                    .events
                    .as_ref()
                    .and_then(|events| events.next_timeout(Duration::ZERO))
                else {
                    break;
                };
                self.event(event);
            }
            if !self
                .view
                .decisions
                .iter()
                .any(|d| d.id == id && d.stamp == stamp && d.owner == session && !d.blocked)
            {
                return Err("A request changed. Review remaining decisions.".into());
            }
            self.active()?;
            let (result, message, wait) = match reply {
                Reply::Gate(gate, choice) => {
                    let wait = matches!(choice, Choice::Wait);
                    let notice = if wait {
                        "Waiting for reset"
                    } else if matches!(choice, Choice::Cancel) {
                        "Turn cancelled"
                    } else {
                        "Route submitted"
                    };
                    (
                        self.client.answer_routing_gate(&session, &gate, choice),
                        notice,
                        wait,
                    )
                }
                Reply::Ask(request, response, parts) => {
                    let notice = if response.is_declined() {
                        "Declined"
                    } else {
                        "Answer delivered"
                    };
                    (
                        self.client
                            .respond_to_ask_with_attachments(&session, &request, response, parts),
                        notice,
                        false,
                    )
                }
            };
            match result {
                Ok(()) => {
                    if wait {
                        self.drop_card(&id);
                    } else {
                        self.close_card(&id);
                    }
                    self.view.decision_notice = Some(message.into());
                    self.view.status = message.into();
                }
                Err(error) => {
                    match error.kind {
                        sdk::ErrorKind::AskNotPending
                        | sdk::ErrorKind::Harness(api::ErrorCode::AskNotPending) => {
                            self.close_card(&id)
                        }
                        sdk::ErrorKind::Harness(api::ErrorCode::AskRevisionChanged) => {
                            self.drop_card(&id)
                        }
                        sdk::ErrorKind::Harness(api::ErrorCode::AskFieldInvalid) => {}
                        sdk::ErrorKind::Harness(api::ErrorCode::InvalidRequest) => {
                            return Err(reason(error));
                        }
                        _ => {
                            if let Some(d) = self.view.decisions.iter_mut().find(|c| c.id == id) {
                                d.blocked = true;
                                d.title.push_str(
                                    "\nDelivery unconfirmed or denied. Reconnect before retrying.",
                                );
                            }
                            return Err(reason(error));
                        }
                    }
                    self.session.answer_error = Some((id, error.message.clone()));
                    return Err(error.message);
                }
            }
        }
        Ok(())
    }
}
