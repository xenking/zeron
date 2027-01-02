//! Zeron persists the actual values. The private mirror accepts only
//! local appearance, layout, composer and sound preferences. A file edit is a proposal, never a grant.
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
    theme_dark: String,
    interface_font: String,
    code_font: String,
    render_math: bool,
    math_font: String,
    math_size: u16,
    send_with: String,
    escape_stops: bool,
    sidebar_collapsed: bool,
    sidebar_width: u16,
    sidebar_compact: bool,
    sidebar_sort: String,
    sidebar_by_project: bool,
    sidebar_by_device: bool,
    sidebar_device_first: bool,
    sidebar_show_branch: bool,
    sidebar_show_pr: bool,
    sidebar_show_harness: bool,
    sidebar_show_project_icon: bool,
    sidebar_show_location: bool,
    sidebar_show_archived: bool,
    sidebar_show_project_filter: bool,
    sidebar_show_empty_projects: bool,
    sidebar_keep_active: bool,
    files_tree: bool,
    diff_split: bool,
    diff_wrap: bool,
    markdown_code_fit: bool,
    panel_width: u16,
    preview_width: u16,
}

impl Preferences {
    fn parse(mut value: Value) -> Result<Self, String> {
        for key in [
            "code_font_size",
            "text_size",
            "conversation_width",
            "math_size",
            "sidebar_width",
            "panel_width",
            "preview_width",
        ] {
            if let Some(n) = value[key].as_f64().filter(|n| n.fract() == 0. && *n >= 0.0) {
                value[key] = json!(n as u64);
            }
        }
        let mut p: Self =
            serde_json::from_value(value).map_err(|_| "Unsupported workspace setting.")?;
        // Older v1 files accepted "auto". The stock picker uses "system".
        if p.scheme == "auto" {
            p.scheme = "system".into();
        }
        let font = |name: &str, code: bool| {
            name == "default"
                || crate::FONTS
                    .iter()
                    .any(|&(family, mono)| family == name && (!code || mono))
        };
        if !matches!(p.scheme.as_str(), "light" | "dark" | "system")
            || !matches!(p.theme_dark.as_str(), "zeron-dark" | "ristretto")
            || !font(&p.interface_font, false)
            || !font(&p.code_font, true)
            || !matches!(
                p.math_font.as_str(),
                "fira" | "stix" | "computer-modern" | "libertinus" | "pagella" | "euler"
            )
            || !matches!(p.math_size, 90 | 100 | 110 | 120 | 135 | 150)
            || !matches!(p.send_with.as_str(), "enter" | "mod_enter")
            || !matches!(p.sidebar_sort.as_str(), "updated" | "created")
            || !(242..=400).contains(&p.sidebar_width)
            || !matches!(p.panel_width, 0 | 280..)
            || !matches!(p.preview_width, 0 | 280..)
            || !matches!(
                p.accent.as_str(),
                "default" | "zeron" | "orange" | "amber" | "green" | "cyan" | "blue" | "pink"
            )
            || !(12..=16).contains(&p.text_size)
            || !(11..=16).contains(&p.code_font_size)
            || !(560..=1200).contains(&p.conversation_width)
        {
            return Err("Check the theme, fonts, keyboard options and layout values.".into());
        }
        Ok(p)
    }
    fn decode(file: &Value, current: &Self) -> Result<Self, String> {
        if file["version"] != 1 || file.as_object().is_none_or(|m| m.len() != 2) {
            return Err("Unsupported workspace.json schema.".into());
        }
        // Keep the original v1 contract. Fill only fields added since then
        // from Zeron, so an older document cannot reset a newer preference.
        let mut prefs = file["preferences"].clone();
        let fields = prefs
            .as_object_mut()
            .ok_or("Unsupported workspace preferences.")?;
        for (key, value) in json!(current).as_object().unwrap() {
            if !fields.contains_key(key) {
                if matches!(
                    key.as_str(),
                    "scheme"
                        | "clean_chat"
                        | "compact_transcript"
                        | "word_wrap"
                        | "heavier_text"
                        | "close_panel_with_last_tab"
                        | "code_font_size"
                        | "conversation_width"
                        | "sounds"
                        | "sound_done"
                        | "sound_request"
                        | "sound_attention"
                ) {
                    return Err("Missing required workspace setting.".into());
                }
                fields.insert(key.clone(), value.clone());
            }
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
        let value = if target[key].is_string() {
            json!(raw)
        } else {
            serde_json::from_str(raw).map_err(|_| "Invalid preference value.")?
        };
        target[key] = value;
        let validated = Preferences::parse(target)?;
        if self.current.as_ref() == Some(&validated) {
            return Err("This preference is already selected.".into());
        }
        Ok(json!(validated))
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
        serde_json::from_str(r#"{
            "scheme":"dark", "clean_chat":false, "compact_transcript":false,
            "accent":"cyan","accented":true,"frosted":true,"reduce_motion":true,"text_size":14,"user_rail":false,
            "word_wrap":true,"heavier_text":false,"close_panel_with_last_tab":true,
            "code_font_size":13,"conversation_width":640,
            "sounds":false,"sound_done":true,"sound_request":true,"sound_attention":false,
            "theme_dark":"zeron-dark","interface_font":"default","code_font":"Menlo",
            "render_math":true,"math_font":"stix","math_size":120,"send_with":"mod_enter","escape_stops":false,
            "sidebar_collapsed":false,"sidebar_width":305,"sidebar_compact":true,"sidebar_sort":"created",
            "sidebar_by_project":false,"sidebar_by_device":true,"sidebar_device_first":true,
            "sidebar_show_branch":true,"sidebar_show_pr":false,"sidebar_show_harness":true,
            "sidebar_show_project_icon":true,"sidebar_show_location":true,"sidebar_show_archived":false,
            "sidebar_show_project_filter":false,"sidebar_show_empty_projects":false,"sidebar_keep_active":true,
            "files_tree":false,"diff_split":true,"diff_wrap":false,"markdown_code_fit":true,
            "panel_width":620,"preview_width":0
        }"#).unwrap()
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
            "autosave_delay=300",
            "hide_emails=false",
            "open_links=external",
            "jcode_live_voice=true",
            "diagnostics=true",
            "wallpaper=image",
            "theme_dark=/tmp/example",
            "code_font=Helvetica Neue",
            "interface_font=unknown",
            "math_font=Times",
            "math_size=101",
            "math_size=120.5",
            "send_with=any",
            "escape_stops=1",
            "sidebar_width=241",
            "sidebar_width=401",
            "sidebar_sort=recent",
            "panel_width=255",
            "preview_width=-1",
            "preview_width=65536",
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
        old.as_object_mut().unwrap().retain(|key, _| {
            matches!(
                key.as_str(),
                "scheme"
                    | "clean_chat"
                    | "compact_transcript"
                    | "word_wrap"
                    | "heavier_text"
                    | "close_panel_with_last_tab"
                    | "code_font_size"
                    | "conversation_width"
                    | "sounds"
                    | "sound_done"
                    | "sound_request"
                    | "sound_attention"
                    | "accent"
                    | "accented"
                    | "frosted"
                    | "reduce_motion"
                    | "text_size"
                    | "user_rail"
            )
        });
        assert_eq!(old.as_object().unwrap().len(), 18);
        let p = Preferences::parse(values.clone()).unwrap();
        let mut v1 = json!({"version":1,"preferences":old});
        assert_eq!(Preferences::decode(&v1, &p).unwrap(), p);
        v1["preferences"]
            .as_object_mut()
            .unwrap()
            .remove("word_wrap");
        assert!(Preferences::decode(&v1, &p).is_err());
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
        assert_eq!(s.view(None)["apply"]["math_size"], 120);
        assert_eq!(s.view(None)["apply"]["sidebar_width"], 305);
        assert_eq!(s.view(None)["apply"]["send_with"], "mod_enter");
    }

    #[test]
    fn local_presentation_changes_are_individually_reviewed_and_reversible() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("settings")).unwrap();
        let mut s = Settings::default();
        let base = preferences();
        s.observe(&store, &base).unwrap();
        assert_eq!(s.proposal("scheme=auto").unwrap()["scheme"], "system");
        for spec in [
            "theme_dark=ristretto",
            "interface_font=Helvetica Neue",
            "code_font=default",
            "render_math=false",
            "math_font=computer-modern",
            "math_size=135",
            "send_with=enter",
            "escape_stops=true",
            "sidebar_collapsed=true",
            "sidebar_width=242.0",
            "sidebar_compact=false",
            "sidebar_sort=updated",
            "sidebar_by_project=true",
            "sidebar_by_device=false",
            "sidebar_device_first=false",
            "sidebar_show_branch=false",
            "sidebar_show_pr=true",
            "sidebar_show_harness=false",
            "sidebar_show_project_icon=false",
            "sidebar_show_location=false",
            "sidebar_show_archived=true",
            "sidebar_show_project_filter=true",
            "sidebar_show_empty_projects=true",
            "sidebar_keep_active=false",
            "files_tree=true",
            "diff_split=false",
            "diff_wrap=true",
            "markdown_code_fit=false",
            "panel_width=0",
            "preview_width=280",
        ] {
            let target = s.proposal(spec).unwrap();
            let diff = s.view(Some(&target));
            let key = spec.split_once('=').unwrap().0;
            assert_eq!(
                diff["changes"],
                json!([{"key":key, "before":base[key], "after":target[key]}])
            );
            assert_eq!(s.current(), base);
            assert_eq!(
                store.workspace_preferences().unwrap().unwrap()["preferences"],
                base
            );
            s.decide(&store, "apply", s.revision, Some(&target))
                .unwrap();
            assert_eq!(s.view(None)["apply"], target);
            s.observe(&store, &target).unwrap();
            s.decide(&store, "undo", s.revision, None).unwrap();
            assert_eq!(s.view(None)["apply"], base);
            s.observe(&store, &base).unwrap();
            assert!(!s.needs_review());
        }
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
