//! Only the current personal tab may choose the connection for a side chat.
use super::*;
use crate::harness::btw::Action;

impl Tab {
    pub(super) fn side_question(&self) -> Result<Option<Command>, String> {
        let (message, files) = media::wire(&self.draft)?;
        let text = message.trim();
        let (name, tail) = text.split_at(text.find(char::is_whitespace).unwrap_or(text.len()));
        if name != "/btw" && !(text == "btw" && files.is_empty()) {
            return Ok(None);
        }
        if self.target.is_none()
            || !self
                .harness
                .view
                .capabilities
                .iter()
                .any(|c| c == jcode_sdk::SIDE_QUESTIONS_CAPABILITY)
        {
            return Err("Open a personal chat on a server with side questions.".into());
        }
        if tail.trim().is_empty() {
            return Err(
                "Use History to browse saved questions, or type a question after /btw.".into(),
            );
        }
        if self.draft.skill.is_some() || !self.draft.pins.is_empty() {
            return Err("Remove the selected skill before asking a side question.".into());
        }
        Ok(Some(Command::Side(Action::Start {
            question: tail.trim().into(),
            pastes: self.draft.pastes.clone(),
            files,
            profile: self.host.profile.clone(),
        })))
    }

    pub(super) fn side_action(&mut self, arg: &Value, rig: &Rig) -> Result<(), String> {
        let v = &self.harness.view;
        if self.managed || v.read_only || v.session_id.is_none() || v.session_id != self.target {
            return Err("Open a personal chat first.".into());
        }
        let id = arg["id"]
            .as_str()
            .ok_or("Choose a side question.")?
            .to_owned();
        self.check_direct_route(rig, &id)?;
        if v.host_id
            .as_ref()
            .is_some_and(|host| rig.managed().contains(&(host.clone(), id.clone())))
        {
            return Err("Use OpenRig for managed seats.".into());
        }
        let action = match arg["action"].as_str() {
            Some("open") => Action::Open { id },
            Some("dismiss") => Action::Dismiss { id },
            Some("promote") => Action::Promote { id },
            Some("follow") => {
                let turn = arg["turn"].as_u64().ok_or("Side question changed.")? as usize;
                let parent = v.session_id.as_ref().ok_or("Open a personal chat first.")?;
                self.check_direct_route(rig, parent)?;
                if !v.online
                    || !v.side.as_ref().is_some_and(|c| {
                        c.id == id && c.turns.len() == turn && !c.running && !c.unconfirmed
                    })
                    || v.host_id.as_ref().is_some_and(|host| {
                        rig.is_checking(host)
                            || rig.managed().contains(&(host.clone(), parent.clone()))
                    })
                {
                    return Err("Side question changed.".into());
                }
                let text = arg["text"].as_str().ok_or("Enter a side question.")?;
                if text.trim().is_empty() || text.trim_start().starts_with('/') {
                    return Err("Enter a side question, without slash commands.".into());
                }
                let (question, files) = self.replies.take("side", &id, text)?;
                Action::Follow {
                    id,
                    turn,
                    question: question.trim().into(),
                    files,
                    profile: self.host.profile.clone(),
                }
            }
            _ => return Err("Unknown side question action.".into()),
        };
        self.harness.dispatch(Command::Side(action))
    }
}
