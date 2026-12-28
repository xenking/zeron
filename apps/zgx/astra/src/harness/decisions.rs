use super::*;
use sdk::{AskAnswer, AskResponse, RoutingGateChoice as Choice, RoutingGateOption as Offer};

pub(super) enum Card {
    Ask {
        request_id: String,
        revision: Option<u64>,
        human: bool,
    },
    Gate {
        gate_id: String,
        options: Vec<Choice>,
    },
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
                choices.push((
                    format!("Switch to {account} · {detail}"),
                    Choice::Switch { account },
                ));
                if let Some(target) = target {
                    for route in target.model_choices {
                        choices.push((
                            format!(
                                "{} · {} · {}{}",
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
                }
            }
            Offer::CompactSwitch {
                account, detail, ..
            } => choices.push((
                format!("Compact and switch to {account} · {detail}"),
                Choice::CompactSwitch { account },
            )),
            Offer::RedeemReset {
                account,
                expires_at,
            } => choices.push((
                format!("Redeem {account} reset before {expires_at}"),
                Choice::RedeemReset,
            )),
            Offer::WaitUntil { resets_at } => {
                choices.push((format!("Wait until {resets_at}"), Choice::Wait))
            }
            Offer::Ack { account } => choices.push((
                format!("Keep spending on {account} for 5 minutes"),
                Choice::Ack { minutes: 5 },
            )),
        }
    }
    choices
        .into_iter()
        .enumerate()
        .map(|(i, (title, choice))| (format!("{}. {title}", i + 1), choice))
        .unzip()
}

fn validate(questions: &[sdk::AskQuestion], answers: &[AskAnswer]) -> Result {
    if questions.is_empty() || answers.len() != questions.len() {
        return Err("Answer each question in order".into());
    }
    for (question, answer) in questions.iter().zip(answers) {
        if (!question.multi_select && answer.selected.len() > 1)
            || (answer.other.is_some() && !question.allow_other)
            || !answer.other_images.is_empty()
            || !answer.comment_images.is_empty()
            || answer
                .comments
                .keys()
                .any(|key| !answer.selected.contains(key))
            || answer.selected.iter().any(|label| {
                question
                    .options
                    .iter()
                    .filter(|option| option.label == *label)
                    .count()
                    != 1
            })
        {
            return Err("Answer is not in the current offer".into());
        }
    }
    Ok(())
}

impl Worker {
    fn drop_card(&mut self, id: &str) {
        self.session.cards.remove(id);
        self.view.decisions.retain(|c| c.id != id);
    }

    pub(super) fn decision(&mut self, event: ApiEvent) {
        let Some(session) = self.view.session_id.as_deref() else {
            return;
        };
        let (decision, card) = match event {
            ApiEvent::AskRequest {
                session_id,
                request_id,
                requester_label,
                questions,
                kind,
                revision,
                body,
                ..
            } if session_id == session => {
                let id = format!("ask:{request_id}");
                if self
                    .view
                    .decisions
                    .iter()
                    .any(|c| c.id == id && c.revision > revision.unwrap_or_default())
                {
                    return;
                }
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
                        if let Some(approval) = &q.approval {
                            format!(
                                "{}\n{} · {} {}",
                                q.question, approval.server, approval.tool, approval.arguments
                            )
                        } else {
                            q.question.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let blocked = kind.is_owner_approval()
                    || json!(kind) == "computer_use"
                    || body.is_some()
                    || questions.is_empty();
                if blocked {
                    title.push_str("\nAnswer in the authorized Jcode client.");
                }
                let decision = Decision {
                    id,
                    kind: json!(kind).as_str().unwrap_or("ask").into(),
                    title,
                    revision: revision.unwrap_or_default(),
                    choices,
                    blocked: self.view.read_only || blocked,
                    requester: requester_label,
                    questions,
                };
                (
                    decision,
                    Card::Ask {
                        request_id,
                        revision,
                        human: kind.is_human_approval(),
                    },
                )
            }
            ApiEvent::RoutingGate {
                session_id,
                gate_id,
                reason,
                options,
                wait,
                ..
            } if session_id == session => {
                let id = format!("gate:{gate_id}");
                let revision = self
                    .view
                    .decisions
                    .iter()
                    .find(|c| c.id == id)
                    .map_or(1, |c| c.revision.saturating_add(1));
                let (choices, options) = routes(options);
                let title = if let Some(wait) = wait {
                    format!("{reason} · next check {}", wait.recheck_at)
                } else {
                    reason
                };
                let decision = Decision {
                    id,
                    kind: "routing".into(),
                    title,
                    revision,
                    choices,
                    blocked: self.view.read_only || !self.client.supports(sdk::ROUTING_CAPABILITY),
                    requester: None,
                    questions: Vec::new(),
                };
                (decision, Card::Gate { gate_id, options })
            }
            ApiEvent::AskClosed {
                session_id,
                request_id,
                closure,
            } if session_id == session => {
                self.drop_card(&format!("ask:{request_id}"));
                let closure = json!(closure);
                self.view.status = closure["reason"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        format!(
                            "Answered by {}",
                            closure["by"].as_str().unwrap_or("another client")
                        )
                    });
                return;
            }
            ApiEvent::ClientAskResolved {
                session_id,
                request_id,
                ..
            } if session_id == session => {
                self.drop_card(&format!("ask:{request_id}"));
                return;
            }
            ApiEvent::RoutingGateClosed {
                session_id,
                gate_id,
            } if session_id == session => {
                self.drop_card(&format!("gate:{gate_id}"));
                return;
            }
            _ => return,
        };
        self.drop_card(&decision.id);
        self.session.cards.insert(decision.id.clone(), card);
        self.view.decisions.push(decision);
    }

    pub(super) fn answer(
        &mut self,
        id: String,
        revision: u64,
        selection: Option<(String, String)>,
        form: Option<Vec<AskAnswer>>,
    ) -> Result {
        let session = self.id()?.to_owned();
        let Some(offer) = self
            .view
            .decisions
            .iter_mut()
            .find(|c| c.id == id && c.revision == revision && !c.blocked)
        else {
            return Err("This decision is stale or requires an authorized client".into());
        };
        let card = self.session.cards.get(&id).ok_or("Decision expired")?;
        let result = match card {
            Card::Gate { gate_id, options } => {
                let (choice, _) = selection.ok_or("Select an offered route")?;
                let idx = offer
                    .choices
                    .iter()
                    .position(|c| *c == choice)
                    .ok_or("Route not offered")?;
                self.client
                    .answer_routing_gate(&session, gate_id, options[idx].clone())
            }
            Card::Ask {
                request_id,
                revision,
                human,
            } => {
                let mut response = AskResponse {
                    revision: *revision,
                    ..AskResponse::default()
                };
                response.answers = match selection {
                    Some((choice, comment)) => {
                        let mut answer = AskAnswer {
                            selected: vec![choice.clone()],
                            ..AskAnswer::default()
                        };
                        if !comment.is_empty() {
                            if *human {
                                response.fields =
                                    Some([("approval_note".into(), json!(comment))].into());
                            } else {
                                answer.comments.insert(choice, comment);
                            }
                        }
                        Some(vec![answer])
                    }
                    None => form,
                };
                if let Some(answers) = &response.answers {
                    validate(&offer.questions, answers)?;
                }
                self.client.respond_to_ask(&session, request_id, response)
            }
        };
        match result {
            Ok(()) => {
                self.drop_card(&id);
                self.view.status = "Answer delivered".into();
                Ok(())
            }
            Err(error) => {
                if matches!(
                    error.kind,
                    sdk::ErrorKind::AskNotPending
                        | sdk::ErrorKind::Harness(api::ErrorCode::AskRevisionChanged)
                ) {
                    self.drop_card(&id);
                } else {
                    offer.blocked = true;
                }
                Err(reason(error))
            }
        }
    }
}
