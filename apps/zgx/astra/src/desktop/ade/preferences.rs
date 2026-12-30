//! Zeron persists the actual values. The private mirror accepts only
//! presentation preferences. A file edit is a proposal, never a grant.
use super::{Store, Value, json};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    scheme: String,
    accent: String,
    accented: bool,
    frosted: bool,
    reduce_motion: bool,
    text_size: u16,
    user_rail: bool,
    clean_chat: bool,
    compact_transcript: bool,
    word_wrap: bool,
    heavier_text: bool,
    close_panel_with_last_tab: bool,
    code_font_size: u16,
    conversation_width: u16,
    sounds: bool,
    sound_done: bool,
    sound_request: bool,
    sound_attention: bool,
}

impl Preferences {
    fn parse(mut value: Value) -> Result<Self, String> {
        for key in ["code_font_size", "text_size", "conversation_width"] {
            if let Some(n) = value[key].as_f64().filter(|n| n.fract() == 0. && *n >= 0.0) {
                value[key] = json!(n as u64);
            }
        }
        let p: Self =
            serde_json::from_value(value).map_err(|_| "Unsupported workspace setting.")?;
        if !matches!(p.scheme.as_str(), "light" | "dark" | "system" | "auto")
            || !matches!(
                p.accent.as_str(),
                "default" | "zeron" | "orange" | "amber" | "green" | "cyan" | "blue" | "pink"
            )
            || !(12..=16).contains(&p.text_size)
            || !(11..=16).contains(&p.code_font_size)
            || !(560..=1200).contains(&p.conversation_width)
        {
            return Err("Check appearance, font size and conversation width.".into());
        }
        Ok(p)
    }
    fn decode(file: &Value, current: &Self) -> Result<Self, String> {
        if file["version"] != 1 || file.as_object().is_none_or(|m| m.len() != 2) {
            return Err("Unsupported workspace.json schema.".into());
        }
        // Early v1 mirrors lacked these keys. Never reset an existing Zeron
        // appearance preference merely because an older file omits it.
        let mut prefs = file["preferences"].clone();
        let fields = prefs
            .as_object_mut()
            .ok_or("Unsupported workspace preferences.")?;
        let current = json!(current);
        for key in [
            "accent",
            "accented",
            "frosted",
            "reduce_motion",
            "text_size",
            "user_rail",
        ] {
            fields.entry(key).or_insert_with(|| current[key].clone());
        }
        Self::parse(prefs)
    }
    fn doc(&self) -> Value {
        json!({"version":1,"preferences":self})
    }
}

#[derive(Default)]
pub(super) struct Settings {
    current: Option<Preferences>,
    disk: Option<Value>,
    external: Option<Preferences>,
    undo: Option<Preferences>,
    apply: Option<Preferences>,
    error: Option<String>,
    revision: u64,
}

impl Settings {
    pub(super) fn current(&self) -> Value {
        json!(self.current)
    }
    fn refresh_disk(&mut self, store: &Store) -> Result<(), String> {
        let read = store
            .workspace_preferences()
            .map_err(|_| "Check the format and owner-only permissions of workspace.json.")?;
        self.external = read
            .as_ref()
            .map(|file| {
                Preferences::decode(
                    file,
                    self.current
                        .as_ref()
                        .ok_or("Waiting for Zeron preferences.")?,
                )
            })
            .transpose()?
            .filter(|v| Some(v) != self.current.as_ref());
        self.disk = read;
        Ok(())
    }
    fn save(&mut self, store: &Store, p: &Preferences) -> Result<(), String> {
        let next = p.doc();
        store
            .save_preferences(self.disk.as_ref(), &next)
            .map_err(|_| "The settings file changed. Reload before applying changes.")?;
        self.disk = Some(next);
        self.external = None;
        Ok(())
    }
    pub(super) fn observe(&mut self, store: &Store, value: &Value) -> Result<bool, String> {
        let new = Preferences::parse(value.clone())?;
        if self.current.as_ref() == Some(&new) && self.apply.is_none() {
            return Ok(false);
        }
        let init = self.current.is_none();
        let approved = self.apply.take().as_ref() == Some(&new);
        self.current = Some(new.clone());
        self.revision += 1;
        if !approved {
            self.undo = None;
        }
        self.error = None;
        let result = if init || self.external.is_some() {
            self.refresh_disk(store).and_then(|_| {
                if self.external.is_none() && self.disk.as_ref() != Some(&new.doc()) {
                    self.save(store, &new)
                } else {
                    Ok(())
                }
            })
        } else {
            self.save(store, &new)
        };
        self.error = result.err();
        Ok(true)
    }
    pub(super) fn reload(&mut self, store: &Store) {
        self.revision += 1;
        self.external = None;
        self.error = self.refresh_disk(store).err();
    }
    pub(super) fn has_error(&self) -> bool {
        self.error.is_some()
    }
    pub(super) fn needs_review(&self) -> bool {
        self.error.is_some() || self.external.is_some() || self.apply.is_some()
    }
    pub(super) fn proposal(&self, spec: &str) -> Result<Value, String> {
        if self.needs_review() {
            return Err("Finish reviewing the local settings first.".into());
        }
        let (key, raw) = spec.split_once('=').ok_or("Use setting:name=value.")?;
        let mut target = self.current();
        if target.get(key).is_none() {
            return Err("This preference cannot be changed by an agent.".into());
        }
        let value = if matches!(key, "scheme" | "accent") {
            json!(raw)
        } else {
            serde_json::from_str(raw).map_err(|_| "Invalid preference value.")?
        };
        if target[key] == value {
            return Err("This preference is already selected.".into());
        }
        target[key] = value;
        Ok(json!(Preferences::parse(target)?))
    }
    pub(super) fn view(&self, from_agent: Option<&Value>) -> Value {
        let current = self.current();
        let candidate = if let Some(external) = &self.external {
            json!(external)
        } else {
            from_agent.cloned().unwrap_or(Value::Null)
        };
        let changes: Vec<Value> = candidate
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| current[*k] != **v)
            .map(|(k, v)| json!({"key":k,"before":current[k],"after":v}))
            .collect();
        json!({"changes":changes,"external":self.external.is_some(),"error":self.error,
            "can_undo":self.undo.is_some(),"apply":self.apply,"revision":self.revision})
    }
    pub(super) fn decide(
        &mut self,
        store: &Store,
        action: &str,
        revision: u64,
        proposal: Option<&Value>,
    ) -> Result<(), String> {
        if revision != self.revision || self.apply.is_some() {
            return Err("The settings changed. Review the current values.".into());
        }
        let current = self
            .current
            .clone()
            .ok_or("Waiting for Zeron preferences.")?;
        let target = match action {
            "apply" => {
                if let Some(p) = &self.external {
                    p.clone()
                } else {
                    Preferences::parse(proposal.cloned().ok_or("No change to review.")?)?
                }
            }
            "discard" => current.clone(),
            "undo" if self.external.is_none() => self.undo.clone().ok_or("No change to undo.")?,
            _ => return Err("Review workspace.json first.".into()),
        };
        let disk = store
            .workspace_preferences()
            .map_err(|_| "Cannot read workspace.json.")?;
        if self.error.is_some() || disk != self.disk {
            self.reload(store);
            return Err("Review workspace.json again before applying.".into());
        }
        self.save(store, &target)?;
        if current != target {
            self.undo = (action == "apply").then_some(current);
            self.apply = Some(target);
        }
        self.revision += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    };

    fn preferences() -> Value {
        json!({
            "scheme":"dark", "clean_chat":false, "compact_transcript":false,
            "accent":"cyan","accented":true,"frosted":true,"reduce_motion":true,"text_size":14,"user_rail":false,
            "word_wrap":true,"heavier_text":false,"close_panel_with_last_tab":true,
            "code_font_size":13,"conversation_width":640,
            "sounds":false,"sound_done":true,"sound_request":true,"sound_attention":false
        })
    }

    #[test]
    fn only_approved_presentation_preferences_can_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("settings")).unwrap();
        let mut s = Settings::default();
        let base = preferences();
        assert!(s.observe(&store, &base).unwrap());
        let file = store.workspace_file();
        assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o600);
        for bad in [
            "access=full",
            "allow_edit=true",
            "code_font_size=40",
            "sound_done=5",
            "word_wrap=0",
            "scheme=other",
            "accent=purple",
            "text_size=22",
            "frosted=1",
            "autosave=true",
            "show_all_files=true",
        ] {
            assert!(s.proposal(bad).is_err(), "{bad}");
        }
        let mut local = base.clone();
        local["code_font_size"] = json!(16);
        let write = |new: &Value| {
            fs::write(&file, json!({"version":1,"preferences":new}).to_string()).unwrap()
        };
        let proposal = s.proposal("word_wrap=false").unwrap();
        write(&local);
        assert!(
            s.decide(&store, "apply", s.revision, Some(&proposal))
                .is_err()
        );
        assert_eq!(
            s.view(None)["changes"],
            json!([{"key":"code_font_size","before":13,"after":16}])
        );
        assert!(s.proposal("word_wrap=false").is_err());
        let stale = s.revision;
        s.reload(&store);
        assert!(s.decide(&store, "apply", stale, None).is_err());
        assert_eq!(s.current(), base);
        s.decide(&store, "apply", s.revision, None).unwrap();
        assert!(s.observe(&store, &local).unwrap());
        assert_eq!(s.current(), local);
        s.decide(&store, "undo", s.revision, None).unwrap();
        assert!(s.observe(&store, &base).unwrap());
        assert_eq!(
            store.workspace_preferences().unwrap().unwrap()["preferences"],
            base
        );
        let mut forbidden = local;
        forbidden["follow"] = json!(true);
        write(&forbidden);
        s.reload(&store);
        assert!(s.error.is_some());
        assert!(s.decide(&store, "apply", s.revision, None).is_err());
        assert_eq!(s.current(), base);
    }
    #[test]
    fn early_mirror_preserves_the_current_appearance_and_proposes_only_real_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("settings")).unwrap();
        let values = preferences();
        let mut old = values.clone();
        for key in [
            "accent",
            "accented",
            "frosted",
            "reduce_motion",
            "text_size",
            "user_rail",
        ] {
            old.as_object_mut().unwrap().remove(key);
        }
        let original = json!({"version":1,"preferences":old});
        store.save_preferences(None, &original).unwrap();
        let mut s = Settings::default();
        s.observe(&store, &values).unwrap();
        assert!(!s.needs_review());
        assert_eq!(
            store.workspace_preferences().unwrap().unwrap()["preferences"],
            values
        );
        assert_eq!(s.proposal("accent=orange").unwrap()["accent"], "orange");
        let mut changed = original;
        changed["preferences"]["word_wrap"] = json!(false);
        store.save_preferences(s.disk.as_ref(), &changed).unwrap();
        s.reload(&store);
        assert_eq!(
            s.view(None)["changes"],
            json!([{"key":"word_wrap","before":true,"after":false}])
        );
        s.decide(&store, "apply", s.revision, None).unwrap();
        assert_eq!(s.view(None)["apply"]["accent"], "cyan");
        assert_eq!(s.view(None)["apply"]["text_size"], 14);
    }

    #[test]
    fn mirror_rejects_non_private_or_linked_files() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("settings")).unwrap();
        let file = store.workspace_file();
        let sibling = tmp.path().join("elsewhere");
        fs::write(&sibling, "{}").unwrap();
        fs::set_permissions(&sibling, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&sibling, &file).unwrap();
        assert!(store.workspace_preferences().is_err());
        assert!(store.save_preferences(None, &Value::Null).is_err());
        fs::remove_file(&file).unwrap();
        fs::hard_link(&sibling, &file).unwrap();
        assert!(store.workspace_preferences().is_err());
        fs::remove_file(&file).unwrap();
        fs::write(&file, "{}").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(store.workspace_preferences().is_err());
        assert_eq!(fs::read_to_string(&sibling).unwrap(), "{}");
    }
}
