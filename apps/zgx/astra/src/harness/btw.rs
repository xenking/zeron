//! A side question is a separate server session scoped to this attachment.
//! Never swap the parent event stream, inject prompts into its queue, or
//! replay a write when either connection goes away.
use super::*;

const REMINDER: &str = "This turn is a side question about the conversation above. Answer briefly and directly from that context. Do not call tools, do not edit files, and do not start a task.";

pub enum Action {
    Start {
        profile: Profile,
        question: String,
        files: Vec<PathBuf>,
        pastes: Vec<pastes::Paste>,
    },
    Open {
        id: String,
    },
    Follow {
        profile: Profile,
        id: String,
        turn: usize,
        question: String,
        files: Vec<ReplyFile>,
    },
    Dismiss {
        id: String,
    },
    Promote {
        id: String,
    },
}

#[derive(Default, Clone, Serialize)]
pub struct Card {
    pub id: String,
    pub turns: Vec<Turn>,
    pub running: bool,
    pub unconfirmed: bool,
    pub error: Option<String>,
    pub promoted: bool,
}
#[derive(Default, Clone, Serialize)]
pub struct Turn {
    pub question: String,
    pub answer: String,
}

pub(super) struct Reply {
    client: JcodeClient,
    events: Option<EventStream>,
    pending: Option<Instant>,
    initial: bool,
}

fn valid(topic: &sdk::SideQuestionTopic, parent: &str) -> bool {
    let id = &topic.session_id;
    topic.parent_session_id == parent
        && id != parent
        && !id.is_empty()
        && id.trim() == id
        && !id.chars().any(char::is_control)
}

fn visible(m: &sdk::HistoryMessage) -> bool {
    m.memory.is_none() && m.tool.is_none() && m.ask.is_none() && !m.content.trim().is_empty()
}

fn title(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect()
}

impl Worker {
    pub(super) fn fork_topic(&mut self, parent: &str) -> Result<String> {
        let topic = self.client.fork_side_question(parent).map_err(reason)?;
        self.active()?;
        if !valid(&topic, parent)
            || self.view.catalog.iter().any(|s| s.id == topic.session_id)
            || self
                .view
                .topics
                .iter()
                .any(|t| t.session_id == topic.session_id)
        {
            return Err("Jcode returned an invalid side topic.".into());
        }
        let id = topic.session_id.clone();
        self.view.topics.insert(0, topic);
        Ok(id)
    }

    pub(super) fn load_topics(&mut self, parent: &str) -> Result {
        let topics = self.client.list_side_questions(parent).map_err(reason)?;
        self.active()?;
        self.view.topics = topics
            .into_iter()
            .filter(|t| valid(t, parent) && t.message_start.is_some())
            .collect();
        self.view
            .topic_titles
            .retain(|id, _| self.view.topics.iter().any(|t| t.session_id == *id));
        for topic in &self.view.topics {
            self.active()?;
            if !self.view.topic_titles.contains_key(&topic.session_id)
                && let Ok(history) = self.client.get_side_question_history(&topic.session_id)
                && let Some(msg) = history.iter().find(|m| visible(m) && m.role == "user")
            {
                self.view
                    .topic_titles
                    .insert(topic.session_id.clone(), title(&msg.content));
            }
        }
        Ok(())
    }

    fn verify_topic(&self, parent: &str, id: &str) -> Result {
        let topics = self.client.list_side_questions(parent).map_err(reason)?;
        self.active()?;
        if !topics
            .iter()
            .any(|t| valid(t, parent) && t.session_id == id && t.message_start.is_some())
        {
            return Err("This side question no longer belongs to this chat.".into());
        }
        Ok(())
    }

    pub(super) fn side(&mut self, action: Action) -> Result {
        self.supports(sdk::SIDE_QUESTIONS_CAPABILITY)?;
        let parent = self.id()?.to_owned();
        if self.view.side.as_ref().is_some_and(|card| card.running) {
            return Err("Wait for the side question to finish.".into());
        }
        if self.view.side.as_ref().is_some_and(|card| card.unconfirmed)
            && matches!(&action, Action::Follow { .. } | Action::Promote { .. })
        {
            return Err("Check History before continuing this question.".into());
        }
        match action {
            Action::Dismiss { id } => {
                if self.view.side.as_ref().is_some_and(|c| c.id == id) {
                    self.detach_side();
                    self.view.side = None
                }
            }
            Action::Open { id } => {
                self.verify_topic(&parent, &id)?;
                let history = self.client.get_side_question_history(&id).map_err(reason)?;
                self.active()?;
                let mut card = Card {
                    id,
                    ..Card::default()
                };
                for m in history.into_iter().filter(visible) {
                    match m.role.as_str() {
                        "user" => card.turns.push(Turn {
                            question: m.content,
                            ..Turn::default()
                        }),
                        "assistant" => {
                            if let Some(last) = card.turns.last_mut() {
                                if !last.answer.is_empty() {
                                    last.answer.push_str("\n\n");
                                }
                                last.answer.push_str(&m.content);
                            }
                        }
                        _ => (),
                    }
                }
                if !self.view.side.as_ref().is_some_and(|old| old.id == card.id) {
                    self.detach_side();
                }
                self.view.side = Some(card);
            }
            Action::Promote { id } => {
                self.verify_topic(&parent, &id)?;
                let card = self
                    .view
                    .side
                    .as_mut()
                    .filter(|c| c.id == id)
                    .ok_or("Side question changed.")?;
                if !card.promoted {
                    self.client.promote_side_question(&id).map_err(reason)?;
                }
                card.promoted = true;
                self.detach_side();
            }
            Action::Start {
                profile,
                question,
                pastes,
                files,
            } => {
                let mut images = vec![];
                let mut other = vec![];
                input::attach_files(&mut images, &mut other, files)?;
                input::check_documents(&other)?;
                let _ = pastes::to_wire(&question, pastes.clone())?;
                let text = pastes::expand(&question, &pastes);
                self.ask(profile, None, text, images, other)?;
            }
            Action::Follow {
                profile,
                id,
                turn,
                question,
                files,
            } => {
                if !self
                    .view
                    .side
                    .as_ref()
                    .is_some_and(|c| c.id == id && c.turns.len() == turn)
                {
                    return Err("Side question changed.".into());
                }
                let mut images = Vec::new();
                let mut attachments = Vec::new();
                let text = input::append_reply_files(
                    question,
                    files,
                    "[#file ",
                    &mut images,
                    &mut attachments,
                )?;
                self.verify_topic(&parent, &id)?;
                self.ask(profile, Some(id), text, images, attachments)?;
            }
        }
        Ok(())
    }

    fn ask(
        &mut self,
        profile: Profile,
        existing: Option<String>,
        question: String,
        images: Vec<(String, String)>,
        attachments: Vec<api::Attachment>,
    ) -> Result {
        if !attachments.is_empty() {
            self.supports(api::FILE_ATTACHMENTS_CAPABILITY)?;
        }
        if question.trim().is_empty() || question.trim_start().starts_with('/') {
            return Err("Enter a side question, without slash commands.".into());
        }
        let parent = self.id()?.to_owned();
        let reuse = existing.as_ref().and_then(|id| {
            self.session
                .side
                .as_ref()
                .filter(|reply| {
                    !reply.client.is_closed()
                        && self.view.side.as_ref().is_some_and(|c| c.id == *id)
                })
                .map(|reply| reply.client.clone())
        });
        let attach = reuse.is_none();
        let client = match reuse {
            Some(client) => client,
            None => profile.dial()?,
        };
        self.active()?;
        if client.openrig_self_host_id() != self.client.openrig_self_host_id()
            || client.runtime_identity != self.client.runtime_identity
            || !client.supports(sdk::SIDE_QUESTIONS_CAPABILITY)
            || (!attachments.is_empty() && !client.supports(api::FILE_ATTACHMENTS_CAPABILITY))
        {
            return Err("The selected server changed. Reconnect first.".into());
        }
        let initial = existing.is_none();
        let id = match existing {
            Some(id) => id,
            None => self.fork_topic(&parent)?,
        };
        if profile.is_local()
            && crate::profile::reserved_local_id(&sdk::user_jcode_home(), &profile, &id)
        {
            return Err("Use OpenRig for managed seats.".into());
        }
        if attach {
            let session = client.attach_session(&id).map_err(reason)?;
            if session.session_id != id {
                return Err("The server returned a different side topic.".into());
            }
            if !matches!(
                session.status.as_str(),
                "idle" | "Idle" | "attached" | "done" | "stopped"
            ) {
                return Err("This side question is already answering.".into());
            }
        }
        self.active()?;
        let events = client.events(Some(&id));
        client
            .notify(ApiRequest::SendMessage {
                session_id: id.clone(),
                content: question.clone(),
                images,
                attachments,
                system_reminder: Some(REMINDER.into()),
                no_reply: false,
                resume_cache_pause: false,
            })
            .map_err(reason)?;
        if initial {
            self.detach_side();
            self.view.delivery = "Awaiting acceptance".into();
            self.view.topic_titles.insert(id.clone(), title(&question));
            self.view.side = Some(Card {
                id,
                ..Card::default()
            });
        }
        let card = self.view.side.as_mut().ok_or("Side question closed.")?;
        card.turns.push(Turn {
            question,
            answer: String::new(),
        });
        card.error = None;
        card.running = true;
        self.session.side = Some(Reply {
            client,
            events: Some(events),
            pending: Some(Instant::now()),
            initial,
        });
        Ok(())
    }

    pub(super) fn detach_side(&mut self) {
        if let (Some(reply), Some(card)) = (self.session.side.take(), &self.view.side) {
            let _ = reply.client.detach_session(&card.id);
        }
    }

    pub(super) fn poll_side(&mut self) -> bool {
        use ApiEvent::*;
        let (Some(reply), Some(card)) = (&mut self.session.side, &mut self.view.side) else {
            return false;
        };
        let Some(events) = &reply.events else {
            return false;
        };
        let Some(turn) = card.turns.last_mut() else {
            return false;
        };
        let mut changed = false;
        for _ in 0..128 {
            let Some(event) = events.next_timeout(Duration::ZERO) else {
                break;
            };
            match event {
                MessageAccepted { session_id } if session_id == card.id => {
                    if reply.pending.take().is_some() && reply.initial {
                        self.view.delivery = "Accepted".into();
                    }
                }
                TextDelta {
                    session_id, text, ..
                } if session_id == card.id => turn.answer.push_str(&text),
                TextReplace {
                    session_id, text, ..
                } if session_id == card.id => turn.answer = text,
                TurnDone {
                    session_id,
                    success,
                    ..
                } if session_id == card.id => {
                    if success == Some(false) {
                        card.error = Some("The side question stopped.".into())
                    }
                    card.running = false;
                    break;
                }
                TurnStopped {
                    session_id,
                    message,
                    ..
                } if session_id == card.id => {
                    card.error = Some(message);
                    card.running = false;
                    break;
                }
                Error { message, .. } => {
                    card.error = Some(message);
                    card.running = false;
                    break;
                }
                _ => continue,
            }
            changed = true;
        }
        if card.running
            && (reply.client.is_closed()
                || reply
                    .pending
                    .is_some_and(|t| t.elapsed() >= Duration::from_secs(15)))
        {
            card.error = Some("Check side question history before resending.".into());
            card.running = false;
        }
        if !card.running {
            if reply.pending.is_some() {
                card.unconfirmed = true;
                card.error.get_or_insert_with(|| {
                    "No delivery receipt. Check History before continuing.".into()
                });
                if reply.initial {
                    self.view.delivery = "Unconfirmed".into();
                    self.view.retry_ready = true;
                }
            }
            // A follow-up belongs to this attachment. Drop the subscription
            // between turns, keeping no unconsumed event backlog.
            reply.events = None;
            if card.error.is_some() || reply.pending.is_some() {
                self.detach_side();
            }
            return true;
        }
        changed
    }
}
