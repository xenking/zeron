//! Bind feedback to the original field and attachment. OpenRig never receives
//! audio or gains access to a managed session's direct command channel.
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(super) struct Field {
    key: String,
    decision: Option<(String, String)>,
    queue: Option<String>,
}

impl Field {
    pub(super) fn blocks_decision(&self, arg: &Value) -> bool {
        self.decision.as_ref().is_some_and(|(source, stamp)| {
            arg["kind"] == "decide"
                && arg["source"] == *source
                && arg["votes"]
                    .as_array()
                    .is_some_and(|votes| votes.iter().any(|v| v["stamp"] == *stamp))
        })
    }

    pub(super) fn blocks_queue(&self, arg: &Value) -> bool {
        self.queue.as_ref().is_some_and(|id| {
            arg["id"] == *id
                && matches!(
                    arg["kind"].as_str(),
                    Some("edit" | "remove" | "hold" | "mode" | "interrupt")
                )
        })
    }
}

enum Stage {
    Recording,
    Waiting(Receiver<Result<String, String>>),
    Ready(String),
}

pub(super) struct RoleClip {
    pub(super) prompt: String,
    field: String,
    id: String,
    owner: String,
    source: String,
    stage: Stage,
}

impl Desktop {
    fn field(&self, arg: &Value) -> Result<Option<Field>, String> {
        let Some(key) = arg["field"].as_str() else {
            return Ok(None);
        };
        let mut field = Field {
            key: key.to_owned(),
            decision: None,
            queue: None,
        };
        if let Some(stamp) = arg["decision"].as_str() {
            let source = self
                .tabs
                .iter()
                .find(|t| {
                    arg["source"] == t.token()
                        && self.decision_visible(t)
                        && t.harness
                            .view
                            .decisions
                            .iter()
                            .any(|d| !d.blocked && d.stamp == stamp)
                })
                .ok_or("This request changed. Review it before recording.")?;
            field.decision = Some((source.token(), stamp.to_owned()));
        }
        if let Some(id) = arg["queue"].as_str() {
            if !self.tab().harness.view.queue.iter().any(|q| q.id == id) {
                return Err("This queued message changed.".into());
            }
            field.queue = Some(id.to_owned());
        }
        Ok(Some(field))
    }

    pub(super) fn dictation(&mut self, arg: &Value) -> Result<(), String> {
        if self.role_voice.is_some() {
            return Err("Finish the OpenRig dictation first.".into());
        }
        let action = arg["action"].as_str().unwrap_or_default();
        let field = if matches!(action, "record" | "claim") {
            self.field(arg)?
        } else {
            None
        };
        let tab = &mut self.tabs[self.active];
        let view = &tab.harness.view;
        let owner = tab.feedback.as_ref().map(|f| f.key.as_str()) == arg["field"].as_str();
        match action {
            "settings"
                if matches!(tab.host.profile, Profile::ThisMac { .. })
                    && self.recording.is_none()
                    && !view.transcribing =>
            {
                tab.harness.dispatch(Command::VoiceSettings {
                    backend: arg["backend"].as_str().map(str::to_owned),
                    expected: arg["expected"].as_str().map(str::to_owned),
                })?;
            }
            "record"
                if view.online
                    && self.recording.is_none()
                    && !view.transcribing
                    && view.transcript.is_none()
                    && view.capabilities.iter().any(|s| s == "transcribe_v1") =>
            {
                self.recording = Some(Recording::start().map_err(|e| e.to_string())?);
                tab.feedback = field;
            }
            "claim"
                if view.transcript.is_some()
                    && tab.feedback.is_none()
                    && arg["clip"] == view.transcript_id
                    && field.as_ref().is_some_and(|f| f.decision.is_some()) =>
            {
                tab.feedback = field;
            }
            "finish" if owner => {
                let wav = self
                    .recording
                    .take()
                    .ok_or("Not recording")?
                    .finish()
                    .map_err(|e| e.to_string())?;
                tab.harness.dispatch(Command::Transcribe { wav })?;
                tab.harness.view.transcribing = true;
            }
            "cancel" if owner && self.recording.is_some() => {
                self.recording = None;
                tab.feedback = None;
            }
            "cancel"
                if owner
                    && tab.feedback.is_some()
                    && (view.transcribing || view.transcript.is_some()) =>
            {
                tab.harness.dispatch(Command::DismissTranscript)?;
            }
            _ => return Err("Dictation is unavailable on this host or field.".into()),
        }
        Ok(())
    }

    // Only a personal, verified and already connected client may transcribe.
    // Keep a transcript for a role prompt entirely outside that client's draft.
    fn voice_source(&self, tab: &Tab) -> bool {
        let view = &tab.harness.view;
        !tab.managed
            && !matches!(tab.host.profile, Profile::Private { .. })
            && view.online
            && !view.read_only
            && !view.transcribing
            && view.transcript.is_none()
            && view.session_id == tab.target
            && view
                .host_id
                .as_ref()
                .is_some_and(|id| !self.rig.is_checking(id))
            && view.capabilities.iter().any(|c| c == "transcribe_v1")
            && tab.harness.search_client().is_some()
    }

    fn source(&self, token: &str) -> Option<&Tab> {
        self.tabs
            .iter()
            .find(|t| t.token() == token && self.voice_source(t))
    }

    fn role_prompt_valid(&self, id: &str) -> bool {
        if let Some(item) = id.strip_prefix("mail/") {
            self.mail_visible() && !self.rig_mail.busy() && self.rig_mail.has_item(item)
        } else {
            !self.mail_visible()
                && self
                    .rig
                    .view()
                    .prompt
                    .as_ref()
                    .is_some_and(|p| p.input != "Model ID" && p.id == id)
        }
    }

    pub(super) fn role_voice_view(&self) -> Value {
        let prompt = if self.mail_visible() {
            self.role_voice
                .as_ref()
                .map_or("mail", |clip| clip.prompt.as_str())
        } else if let Some(prompt) = self
            .rig
            .view()
            .prompt
            .as_ref()
            .filter(|p| p.input != "Model ID")
        {
            prompt.id.as_str()
        } else {
            return Value::Null;
        };
        let mut seen = std::collections::HashSet::new();
        let sources: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| self.voice_source(t) && seen.insert(t.host.key()))
            .map(|t| json!({"token":t.token(),"name":t.host.name}))
            .collect();
        let clip = self.role_voice.as_ref().and_then(|clip| {
            if clip.owner != self.tab().token() || clip.prompt != prompt {
                return None;
            }
            let source = self.source(&clip.source)?;
            let (status, text) = match &clip.stage {
                Stage::Recording => ("recording", None),
                Stage::Waiting(_) => ("waiting", None),
                Stage::Ready(text) => ("ready", Some(text)),
            };
            Some(json!({"id":clip.id,"field":clip.field,"status":status,"source":source.host.name,"text":text}))
        });
        json!({"prompt":prompt,"sources":sources,"clip":clip})
    }

    pub(super) fn clear_role_voice(&mut self) {
        if self.role_voice.take().is_some() {
            self.recording = None;
        }
    }

    pub(super) fn role_dictation(&mut self, arg: &Value) -> Result<(), String> {
        let prompt = arg["prompt"]
            .as_str()
            .filter(|id| self.role_prompt_valid(id))
            .ok_or("This OpenRig prompt changed.")?;
        if arg["action"] == "record" {
            let source = self
                .source(arg["source"].as_str().unwrap_or_default())
                .ok_or("Choose a connected personal Jcode host.")?;
            if self.recording.is_some()
                || self.role_voice.is_some()
                || self.tab().harness.view.transcribing
                || self.tab().harness.view.transcript.is_some()
            {
                return Err("Finish the current dictation first.".into());
            }
            if let Some(id) = &source.target {
                source.check_direct_route(&self.rig, id)?;
            }
            let clip = RoleClip {
                field: arg["field"]
                    .as_str()
                    .filter(|f| !f.is_empty())
                    .ok_or("Select a feedback field.")?
                    .into(),
                prompt: prompt.to_owned(),
                owner: self.tab().token(),
                source: source.token(),
                id: uuid::Uuid::new_v4().to_string(),
                stage: Stage::Recording,
            };
            self.recording = Some(Recording::start().map_err(|e| e.to_string())?);
            self.role_voice = Some(clip);
            return Ok(());
        }
        let clip = self
            .role_voice
            .as_ref()
            .filter(|c| {
                c.prompt == prompt
                    && c.owner == self.tab().token()
                    && arg["clip"] == c.id
                    && arg["field"] == c.field
            })
            .ok_or("The current recording changed.")?;
        match arg["action"].as_str() {
            Some("cancel") => self.clear_role_voice(),
            Some("dismiss") if matches!(clip.stage, Stage::Ready(_)) => self.clear_role_voice(),
            Some("finish") if matches!(clip.stage, Stage::Recording) => {
                let source = self
                    .source(&clip.source)
                    .ok_or("The selected voice host disconnected.")?;
                if let Some(id) = &source.target {
                    source.check_direct_route(&self.rig, id)?;
                }
                let client = source
                    .harness
                    .search_client()
                    .ok_or("The selected voice host disconnected.")?;
                let wav = self
                    .recording
                    .take()
                    .ok_or("Not recording")?
                    .finish()
                    .map_err(|e| e.to_string())?;
                let (tx, rx) = mpsc::sync_channel(1);
                std::thread::Builder::new()
                    .name("role-dictation".into())
                    .spawn(move || {
                        let result = client
                            .transcribe_audio(wav, None)
                            .map_err(|_| "Transcription failed on the selected host.".to_owned());
                        let _ = tx.send(result);
                    })
                    .map_err(|_| "Could not start dictation.")?;
                if let Some(c) = self.role_voice.as_mut() {
                    c.stage = Stage::Waiting(rx);
                }
            }
            _ => return Err("This recording has already changed.".into()),
        }
        Ok(())
    }

    pub(super) fn poll_voice(&mut self) -> bool {
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let v = &tab.harness.view;
            if (i != self.active || self.recording.is_none())
                && !v.transcribing
                && v.transcript.is_none()
            {
                tab.feedback = None;
            }
        }
        let Some(clip) = &self.role_voice else {
            return false;
        };
        if self.tab().token() != clip.owner
            || !self.role_prompt_valid(&clip.prompt)
            || self.source(&clip.source).is_none()
            || (matches!(clip.stage, Stage::Recording) && self.recording.is_none())
        {
            self.clear_role_voice();
            return true;
        }
        let Stage::Waiting(rx) = &clip.stage else {
            return false;
        };
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(_) => Err("Transcription interrupted.".into()),
            Ok(Ok(text)) if text.trim().is_empty() => Err("No speech recognized.".into()),
            Ok(result) => result,
        };
        match result {
            Ok(text) => {
                if let Some(c) = self.role_voice.as_mut() {
                    c.stage = Stage::Ready(text);
                }
            }
            Err(message) => {
                self.notice = message;
                self.clear_role_voice();
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_guards_only_the_original_vote_and_queue_item() {
        let field = Field {
            key: "note".into(),
            decision: Some(("worker-4".into(), "ask-1".into())),
            queue: None,
        };
        let mut group = json!({"kind":"decide","source":"worker-4","votes":[{"stamp":"ask-2"},{"stamp":"ask-1"}]});
        assert!(field.blocks_decision(&group));
        group["source"] = json!("worker-5");
        assert!(!field.blocks_decision(&group));
        group["source"] = json!("worker-4");
        group["votes"] = json!([{"stamp":"ask-2"}]);
        assert!(!field.blocks_decision(&group));
        let queue = Field {
            key: "queue-next".into(),
            decision: None,
            queue: Some("next".into()),
        };
        assert!(queue.blocks_queue(&json!({"kind":"edit","id":"next"})));
        assert!(!queue.blocks_queue(&json!({"kind":"edit","id":"other"})));
        assert!(!queue.blocks_decision(&group));
    }

    #[test]
    fn a_closed_role_prompt_discards_late_results_and_never_bypasses_read_only() {
        let profile = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(profile.path().join("profile")).unwrap()).unwrap();
        d.tabs[0].managed = true;
        d.tabs[0].harness.view.read_only = true;
        let token = d.tab().token();
        assert!(!d.voice_source(d.tab()));
        let (tx, rx) = mpsc::sync_channel(1);
        d.role_voice = Some(RoleClip {
            prompt: "prompt".into(),
            id: "clip".into(),
            field: "input".into(),
            owner: token.clone(),
            source: "vanished".into(),
            stage: Stage::Waiting(rx),
        });
        let confirm = json!({"token":token,"op":"rig","arg":{"action":"confirm","id":"prompt","value":"stale"}});
        assert!(d.act(confirm).unwrap_err().contains("dictation"));
        assert!(
            d.act(json!({"token":token,"op":"voice","arg":{"action":"finish"}}))
                .unwrap_err()
                .contains("read-only")
        );
        assert!(d.poll_voice());
        assert!(tx.send(Ok("abandoned".into())).is_err());
        assert!(d.role_voice.is_none());
        assert!(d.tab().draft.text.is_empty());
        assert!(d.tab().harness.view.transcript.is_none());
    }
}
