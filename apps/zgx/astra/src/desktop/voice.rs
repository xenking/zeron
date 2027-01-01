//! Bind feedback to the original field and attachment. OpenRig never receives
//! audio or gains access to a managed session's direct command channel.
use super::*;
use crate::voice::{Clip, STREAM, Transcript};
use std::sync::mpsc::TryRecvError;

const MICROPHONE: &str = "Microphone unavailable. Check access in System Settings.";

// Only the current editor may offer a new recording. Keep no audio or
// transcript here. A later mount can reuse the same feedback field ID.
pub(super) struct Attempt {
    generation: u64,
    field: String,
    editor: Option<String>,
    waiting: bool,
    message: Option<String>,
}

impl Tab {
    pub(super) fn voice_failure(&self) -> Option<Value> {
        let attempt = self.voice_attempt.as_ref()?;
        let message = attempt.message.as_ref()?;
        (attempt.generation == self.harness.view.generation)
            .then(|| json!({"field":attempt.field,"editor":attempt.editor,"message":message}))
    }
}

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
            if arg["kind"] == "interrupt_batch" {
                return arg["ids"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|v| v == id));
            }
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
    Waiting(Transcript),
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
    fn voice_eligible(&self, tab: &Tab) -> bool {
        let view = &tab.harness.view;
        !tab.managed
            && !matches!(tab.host.profile, Profile::Private { .. })
            && view.online
            && !view.read_only
            && view.session_id == tab.target
            && view
                .host_id
                .as_ref()
                .is_none_or(|id| !self.rig.is_checking(id))
            && view.capabilities.iter().any(|s| s == "transcribe_v1")
    }

    pub(super) fn voice_live(&self, tab: &Tab) -> bool {
        matches!(tab.host.profile, Profile::ThisMac { .. })
            && self.voice_eligible(tab)
            && tab
                .harness
                .view
                .voice
                .as_ref()
                .is_none_or(|settings| matches!(settings.backend.as_str(), "auto" | "soniox"))
            && tab.harness.view.verified_voice_host
            && tab.harness.view.capabilities.iter().any(|s| s == STREAM)
    }

    fn begin_recording(&self, source: &Tab, arg: &Value) -> Result<Recording, String> {
        let client = if arg["live"] == true {
            if !self.voice_live(source) {
                return Err("Live dictation is unavailable on the selected host.".into());
            }
            let active = source
                .harness
                .search_client()
                .ok_or("The selected voice host disconnected.")?;
            let profile = source.host.profile.clone();
            // Slow model and routing requests, or a discarded Finish, must
            // never stall the audio stream of the next recording.
            Some(move || profile.same_host_connection(&active).ok())
        } else {
            source.harness.view.wav.check()?;
            None
        };
        Recording::start(self.tab().token(), client).map_err(|_| MICROPHONE.into())
    }

    pub(super) fn voice_update(&mut self, was_recording: bool) -> Option<Lua> {
        let Some(recording) = &mut self.recording else {
            return if was_recording {
                Lua::from_json("{}")
            } else {
                None
            };
        };
        let tab = &self.tabs[self.active];
        let token = tab.token();
        if recording.owner != token {
            return Lua::from_json("{}");
        }
        let field = self
            .role_voice
            .as_ref()
            .map(|c| c.field.as_str())
            .or_else(|| tab.feedback.as_ref().map(|f| f.key.as_str()))
            .unwrap_or("");
        let full = recording.at_limit();
        let (levels, partial) = recording.preview()?;
        Lua::from_json(
            &json!({"token":token,"field":field,
            "voice_levels":levels,"voice_partial":partial,"limit":full})
            .to_string(),
        )
    }

    fn decision_target(&self, source: &str, stamp: &str) -> bool {
        self.tabs.iter().any(|t| {
            t.token() == source
                && self.decision_visible(t)
                && t.harness
                    .view
                    .decisions
                    .iter()
                    .any(|d| !d.blocked && d.stamp == stamp)
        })
    }

    fn recording_target_valid(&self) -> bool {
        let tab = self.tab();
        let view = &tab.harness.view;
        if self
            .recording
            .as_ref()
            .is_none_or(|r| r.owner != tab.token())
        {
            return false;
        }
        if self.role_voice.is_some() {
            // poll_voice validates the role prompt and selected source for
            // all three stages, including this recording.
            return true;
        }
        if !self.voice_eligible(tab) {
            return false;
        }
        let Some(field) = &tab.feedback else {
            return true;
        };
        if let Some((source, stamp)) = &field.decision
            && !self.decision_target(source, stamp)
        {
            return false;
        }
        field
            .queue
            .as_ref()
            .is_none_or(|id| view.queue.iter().any(|q| q.id == *id))
    }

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
            let source = arg["source"].as_str().unwrap_or_default();
            if !self.decision_target(source, stamp) {
                return Err("This request changed. Review it before recording.".into());
            }
            field.decision = Some((source.to_owned(), stamp.to_owned()));
        }
        if let Some(id) = arg["queue"].as_str() {
            if !self.tab().harness.view.queue.iter().any(|q| q.id == id) {
                return Err("This queued message changed.".into());
            }
            field.queue = Some(id.to_owned());
        }
        Ok(Some(field))
    }

    pub(super) fn voice_action(&mut self, arg: &Value, role: bool) -> Result<(), String> {
        let recording = self.recording.is_some();
        let result = if role {
            self.role_dictation(arg)
        } else {
            self.dictation(arg)
        };
        if arg["action"] == "record"
            && (result.is_ok() || matches!(&result, Err(message) if message == MICROPHONE))
        {
            let tab = &mut self.tabs[self.active];
            tab.voice_attempt = Some(Attempt {
                generation: tab.harness.view.generation,
                field: arg["field"].as_str().unwrap_or_default().to_owned(),
                editor: arg["editor"].as_str().map(str::to_owned),
                waiting: false,
                message: result.err(),
            });
            return Ok(());
        }
        if arg["action"] == "finish" && recording && self.recording.is_none() {
            if let Err(message) = result {
                self.voice_failed(message);
                self.clear_role_voice();
                self.tabs[self.active].feedback = None;
            } else if !role && let Some(attempt) = &mut self.tabs[self.active].voice_attempt {
                attempt.waiting = true;
            }
            return Ok(());
        }
        if result.is_ok() && matches!(arg["action"].as_str(), Some("cancel" | "dismiss")) {
            self.tabs[self.active].voice_attempt = None;
        }
        result
    }

    fn voice_failed(&mut self, message: String) {
        if let Some(attempt) = &mut self.tabs[self.active].voice_attempt {
            attempt.message = Some(message);
        } else {
            self.notice = message;
        }
    }

    pub(super) fn dictation(&mut self, arg: &Value) -> Result<(), String> {
        if self.role_voice.is_some() {
            return Err("Finish the OpenRig dictation first.".into());
        }
        let action = arg["action"].as_str().unwrap_or_default();
        let field = if action == "record" {
            self.field(arg)?
        } else {
            None
        };
        let tab = self.tab();
        let view = &tab.harness.view;
        let owner = tab.feedback.as_ref().map(|f| f.key.as_str()) == arg["field"].as_str();
        match action {
            "settings"
                if matches!(tab.host.profile, Profile::ThisMac { .. })
                    && self.recording.is_none()
                    && !view.transcribing =>
            {
                self.tabs[self.active]
                    .harness
                    .dispatch(Command::VoiceSettings {
                        backend: arg["backend"].as_str().map(str::to_owned),
                        expected: arg["expected"].as_str().map(str::to_owned),
                    })?;
            }
            "record"
                if self.voice_eligible(tab)
                    && self.recording.is_none()
                    && !view.transcribing
                    && view.transcript.is_none() =>
            {
                self.recording = Some(self.begin_recording(tab, arg)?);
                self.tabs[self.active].feedback = field;
            }
            "finish" if owner && self.recording_target_valid() => {
                let clip = self
                    .recording
                    .take()
                    .ok_or("Not recording")?
                    .finish()
                    .map_err(|e| e.to_string())?;
                let harness = &mut self.tabs[self.active].harness;
                harness.dispatch(match clip {
                    Clip::Wav(wav) => Command::Transcribe { wav },
                    Clip::Live(rx) => Command::LiveTranscript(rx),
                })?;
            }
            "cancel" if owner && self.recording.is_some() => {
                self.recording = None;
                self.tabs[self.active].feedback = None;
            }
            "cancel"
                if owner
                    && tab.feedback.is_some()
                    && (view.transcribing || view.transcript.is_some()) =>
            {
                self.tabs[self.active]
                    .harness
                    .dispatch(Command::DismissTranscript)?;
            }
            _ => return Err("Dictation is unavailable on this host or field.".into()),
        }
        Ok(())
    }

    // Only a personal, verified and already connected client may transcribe.
    // Keep a transcript for a role prompt entirely outside that client's draft.
    fn voice_source(&self, tab: &Tab) -> bool {
        let view = &tab.harness.view;
        self.voice_eligible(tab)
            && !view.transcribing
            && view.transcript.is_none()
            && view.host_id.is_some()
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
            .map(|t| json!({"token":t.token(),"name":t.host.name,
                "local":matches!(t.host.profile, Profile::ThisMac { .. }),"live":self.voice_live(t)}))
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
            self.recording = Some(self.begin_recording(source, arg)?);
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
                let slot = source.harness.view.wav.clone();
                let clip = self
                    .recording
                    .take()
                    .ok_or("Not recording")?
                    .finish()
                    .map_err(|e| e.to_string())?;
                let rx = match clip {
                    Clip::Live(rx) => rx,
                    Clip::Wav(wav) => slot.start(move || {
                        client
                            .transcribe_audio(wav, None)
                            .map_err(crate::voice::transcription_error)
                    })?,
                };
                if let Some(c) = self.role_voice.as_mut() {
                    c.stage = Stage::Waiting(rx);
                }
            }
            _ => return Err("This recording has already changed.".into()),
        }
        Ok(())
    }

    pub(super) fn poll_voice(&mut self) -> bool {
        if self.recording.is_some() {
            let check = if self.recording_target_valid() {
                self.recording.as_mut().unwrap().health()
            } else {
                Err("Dictation stopped. The original field is unavailable.".into())
            };
            let result = match check {
                Ok(false) => Ok(()),
                Ok(true) => {
                    let token = self.tab().token();
                    let finish = if let Some(c) = &self.role_voice {
                        json!({"token":token,"op":"rig_voice","arg":{"action":"finish",
                            "field":c.field,"prompt":c.prompt,"clip":c.id}})
                    } else {
                        let field = self.tab().feedback.as_ref().map(|f| f.key.as_str());
                        json!({"token":token,"op":"voice","arg":{"action":"finish","field":field}})
                    };
                    self.logged_action(finish, None)
                }
                Err(message) => Err(message),
            };
            if let Err(message) = result {
                self.recording = None;
                self.role_voice = None;
                self.tabs[self.active].feedback = None;
                self.voice_failed(message);
                return true;
            }
            if self.recording.is_none() {
                return true;
            }
        }
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let v = &tab.harness.view;
            if (i != self.active || self.recording.is_none())
                && !v.transcribing
                && v.transcript.is_none()
            {
                if let Some(attempt) = &mut tab.voice_attempt
                    && attempt.waiting
                {
                    attempt.waiting = false;
                    attempt.message = v.voice_error.clone();
                }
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
                self.voice_failed(message);
                self.clear_role_voice();
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn account_dictation_error_releases_feedback_and_stays_on_its_attachment() {
        let profile = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(profile.path().join("profile")).unwrap()).unwrap();
        let tab = &mut d.tabs[0];
        tab.draft.text = "Unsent draft".into();
        tab.feedback = Some(Field {
            key: "reply".into(),
            decision: None,
            queue: None,
        });
        tab.voice_attempt = Some(Attempt {
            generation: tab.harness.view.generation,
            field: "reply".into(),
            editor: Some("original".into()),
            waiting: true,
            message: None,
        });
        tab.harness.view.transcribing = true;
        d.poll_voice();
        assert!(d.tab().feedback.is_some() && d.tab().voice_failure().is_none());
        d.tabs[0].harness.view.transcribing = false;
        d.tabs[0].harness.view.voice_error = Some("Service unavailable".into());
        d.poll_voice();
        let state = d.state();
        assert_eq!(
            state["voice_failure"],
            json!({"field":"reply","editor":"original","message":"Service unavailable"})
        );
        assert!(d.tab().feedback.is_none() && d.notice.is_empty());
        assert_eq!(d.tab().draft.text, "Unsent draft");
        let dismiss = |editor| {
            json!({"op":"dismiss_voice_error", "token":state["token"],
            "arg":{"field":"reply","editor":editor}})
        };
        d.act(dismiss("other")).unwrap();
        assert_eq!(d.state()["voice_failure"], state["voice_failure"]);
        d.act(dismiss("original")).unwrap();
        assert!(d.state().get("voice_failure").is_none());
        assert_eq!(d.tab().draft.text, "Unsent draft");
        assert!(d.recording.is_none());
        d.tabs[0].harness.disconnect();
        assert!(d.state().get("voice_failure").is_none());
    }

    #[test]
    fn live_voice_requires_an_eligible_personal_host_and_both_capabilities() {
        let profile = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(profile.path().join("profile")).unwrap()).unwrap();
        let v = &mut d.tabs[0].harness.view;
        v.online = true;
        v.capabilities = vec!["transcribe_v1".into()];
        assert!(d.voice_eligible(d.tab()));
        assert!(!d.voice_live(d.tab()));
        d.tabs[0].harness.view.capabilities.push(STREAM.into());
        // A new bridge may advertise STREAM while the older daemon cannot
        // prove its identity to a second connection. Keep WAV available.
        assert!(!d.voice_live(d.tab()));
        assert!(d.voice_eligible(d.tab()));
        assert!(d.begin_recording(d.tab(), &json!({"live":true})).is_err());
        d.tabs[0].harness.view.verified_voice_host = true;
        assert!(d.voice_live(d.tab()));
        d.tabs[0].harness.view.voice = Some(crate::voice::Settings {
            backend: "subscription".into(),
            superwhisper: false,
            bridge: false,
        });
        assert!(!d.voice_live(d.tab()));
        assert!(d.voice_eligible(d.tab()));
        d.tabs[0].harness.view.voice = None;
        assert!(!d.voice_source(d.tab())); // OpenRig requires a verified live source.
        d.tabs[0].managed = true;
        assert!(!d.voice_live(d.tab()));
        d.tabs[0].managed = false;
        d.tabs[0].harness.view.read_only = true;
        assert!(!d.voice_live(d.tab()));
        d.tabs[0].harness.view.read_only = false;
        d.tabs[0].host.profile = Profile::Ssh {
            alias: "test".into(),
        };
        assert!(d.voice_eligible(d.tab()));
        assert!(!d.voice_live(d.tab()));
        assert!(d.begin_recording(d.tab(), &json!({"live":true})).is_err());
        d.tabs[0].host.profile = Profile::Private {
            socket: profile.path().join("hidden"),
            device: 1,
            inode: 2,
        };
        assert!(!d.voice_live(d.tab()));
        assert!(!d.voice_eligible(d.tab()));
    }

    #[test]
    fn wav_busy_rejects_capture_before_opening_the_device_and_clears_on_error() {
        let profile = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(profile.path().join("profile")).unwrap()).unwrap();
        let v = &mut d.tabs[0].harness.view;
        v.online = true;
        v.capabilities = vec!["transcribe_v1".into(), STREAM.into()];
        v.verified_voice_host = true;
        let (release, wait) = mpsc::channel();
        let reply = v
            .wav
            .start(move || {
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                Err("timeout".into())
            })
            .unwrap();
        assert!(d.voice_live(d.tab()));
        let error = d
            .dictation(&json!({"action":"record","live":false}))
            .unwrap_err();
        assert!(error.contains("still processing"));
        assert!(d.recording.is_none());
        assert!(!d.tab().harness.view.transcribing);
        release.send(()).unwrap();
        assert_eq!(
            reply
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap_err(),
            "timeout"
        );
        assert!(d.tab().harness.view.wav.check().is_ok());
    }

    #[test]
    fn full_wav_stays_local_at_the_limit() {
        let profile = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(profile.path().join("profile")).unwrap()).unwrap();
        d.tabs[0].harness.view.online = true;
        d.tabs[0].harness.view.capabilities = vec!["transcribe_v1".into()];
        let mut clip = Recording::fixture(d.tab().token(), "");
        for _ in 0..60 {
            clip.feed_pcm(&[0.1; 48_000]);
        }
        assert!(clip.at_limit());
        d.recording = Some(clip);
        assert!(!d.poll_voice());
        assert!(d.recording.is_some());
        assert!(!d.tab().harness.view.transcribing);
        assert!(
            d.voice_update(true)
                .unwrap()
                .to_json()
                .contains("\"limit\":true")
        );
        d.dictation(&json!({"action":"cancel"})).unwrap();
        assert!(d.recording.is_none());
    }

    #[test]
    fn dictation_survives_closing_a_background_pane_but_not_switching_away() {
        let profile = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(profile.path().join("profile")).unwrap()).unwrap();
        let host = d.tab().host.clone();
        let background = d.tab().pane.clone();
        d.insert(host.clone(), None, false, false, "recording".into())
            .unwrap();
        let id = d.tab().id;
        let token = d.tab().token();
        d.recording = Some(Recording::fixture(token.clone(), "still recording"));
        d.act(json!({"token":token,"op":"close_panes","arg":{"ids":[background]}}))
            .unwrap();
        assert_eq!(d.tab().id, id);
        assert_eq!(d.active, 0);
        assert!(d.recording.is_some());
        d.act(json!({"token":token,"op":"tab","arg":{"id":id}}))
            .unwrap();
        assert!(d.recording.is_some());
        d.act(json!({"token":token,"op":"rig_place","arg":{"value":"Inbox"}}))
            .unwrap();
        assert!(d.recording.is_none());
        d.act(json!({"token":token,"op":"rig_place","arg":{"value":""}}))
            .unwrap();
        d.recording = Some(Recording::fixture(token, "leave this tab"));
        d.insert(host, None, false, false, "new".into()).unwrap();
        assert!(d.recording.is_none());
    }

    #[test]
    fn voice_preview_is_ephemeral_and_can_only_target_the_originating_field() {
        let profile = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(profile.path().join("profile")).unwrap()).unwrap();
        let tab = &mut d.tabs[0];
        tab.draft.text = "keep typing".into();
        tab.harness.view.online = true;
        tab.harness.view.capabilities = vec!["transcribe_v1".into(), STREAM.into()];
        let token = tab.token();
        for field in [None, Some("reply")] {
            d.tabs[0].feedback = field.map(|key| Field {
                key: key.into(),
                decision: None,
                queue: None,
            });
            d.recording = Some(Recording::fixture(token.clone(), "speech preview"));
            assert!(!d.poll_voice());
            let preview: Value =
                serde_json::from_str(&d.voice_update(true).unwrap().to_json()).unwrap();
            assert_eq!(preview["voice_partial"], "speech preview");
            assert_eq!(preview["token"], token);
            assert_eq!(preview["field"], field.unwrap_or(""));
            assert_eq!(preview["voice_levels"].as_array().unwrap().len(), 1);
            assert!(d.voice_update(true).is_none());
            assert!(!d.state().to_string().contains("speech preview"));
            assert!(
                d.dictation(&json!({"action":"finish","field":"wrong-field"}))
                    .is_err()
            );
            assert!(d.recording.is_some());
            d.dictation(&json!({"action":"cancel","field":field}))
                .unwrap();
            assert!(d.recording.is_none());
            assert!(
                !d.voice_update(true)
                    .unwrap()
                    .to_json()
                    .contains("speech preview")
            );
            assert_eq!(d.tab().draft.text, "keep typing");
            assert!(d.tab().harness.view.transcript.is_none());
        }
        for (decision, queue) in [
            (Some((token.clone(), "withdrawn".into())), None),
            (None, Some("removed".into())),
        ] {
            d.tabs[0].feedback = Some(Field {
                key: "reply".into(),
                decision,
                queue,
            });
            d.recording = Some(Recording::fixture(token.clone(), "stale field"));
            assert!(d.poll_voice());
            assert!(d.recording.is_none() && d.tab().feedback.is_none());
        }
        d.recording = Some(Recording::fixture(token, "old connection"));
        d.tabs[0].harness.view.generation += 1;
        assert!(d.poll_voice());
        assert!(d.recording.is_none());
        assert_eq!(d.tab().draft.text, "keep typing");
    }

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
