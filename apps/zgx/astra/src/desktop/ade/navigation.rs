use super::{Access, Tab, Value, json};
use crate::{harness::Row, trace::safe};
use jcode_sdk::desktop_control::{DesktopAction as Action, DesktopTarget, RevealRow};
use serde::Serialize;
use std::path::{Component, Path};

const PANELS: &[&str] = &[
    "Files",
    "Git",
    "Results",
    "Find",
    "Sidebar",
    "Hide sidebar",
    "Expand panel",
    "Restore panel",
    "Model picker",
    "Models",
    "Usage",
    "Context",
    "Cache",
    "Skills",
    "Tools",
    "Swarm",
    "Todos",
    "Topics",
    "Mode",
    "Decision",
    "Queue",
    "Hosts",
    "Routing",
    "Mail",
    "Shared files",
    "Press",
    "Agents",
    "People",
    "Messages",
    "Sent",
    "Replies",
    "Fleet",
    "Work",
    "Inbox",
    "Needs",
    "Close",
];
const SETTINGS: &[&str] = &[
    "appearance",
    "files",
    "shortcuts",
    "voice",
    "jcode",
    "agent-controls",
    "about",
];

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Navigation {
    Code { path: String, start: u32, end: u32 },
    Trace { turn: Option<String> },
    Row { row: String, result: bool },
    Diff { row: String },
    Card { card: String, pin: bool },
    Menu { menu: String },
    Rig { section: String },
    Panel { panel: String },
    Settings { page: String },
    Preference { values: Value },
    Draft { text: String },
}

impl Navigation {
    pub(super) fn describe(&self) -> String {
        match self {
            Self::Code { path, start, end } if start == end => format!("{path}  ·  Line {start}"),
            Self::Code { path, start, end } => format!("{path}  ·  Lines {start}–{end}"),
            Self::Trace { turn: Some(_) } => "Turn trace".into(),
            Self::Trace { turn: None } => "Session trace".into(),
            Self::Row { result: true, .. } => "Show tool result".into(),
            Self::Row { .. } => "Show message".into(),
            Self::Diff { .. } => "Show turn diff".into(),
            Self::Card { pin: true, .. } => "Pin report beside chat".into(),
            Self::Card { .. } => "Show interactive report".into(),
            Self::Menu { menu } => format!("Open {menu}"),
            Self::Rig { section } => format!("Open OpenRig  ·  {section}"),
            Self::Panel { panel } => match panel.as_str() {
                "Close" => "Close panel".into(),
                "Hide sidebar" | "Expand panel" | "Restore panel" => panel.clone(),
                _ => format!("Open {panel}"),
            },
            Self::Settings { page } => format!("Open settings  ·  {page}"),
            Self::Preference { .. } => "Review settings".into(),
            Self::Draft { .. } => "Add text to the draft".into(),
        }
    }
    pub(super) fn needs_review(&self) -> bool {
        match self {
            Self::Preference { .. } | Self::Settings { .. } | Self::Rig { .. } => true,
            Self::Menu { menu } => menu == "Accounts",
            Self::Panel { panel } => matches!(
                panel.as_str(),
                "Hosts"
                    | "Routing"
                    | "Fleet"
                    | "Work"
                    | "Inbox"
                    | "Needs"
                    | "Decision"
                    | "Mail"
                    | "Shared files"
                    | "Press"
                    | "People"
                    | "Agents"
                    | "Messages"
                    | "Sent"
                    | "Replies"
            ),
            _ => false,
        }
    }
    pub(super) fn proposal(&self) -> Option<&Value> {
        match self {
            Self::Preference { values } => Some(values),
            _ => None,
        }
    }
    fn code(spec: &str) -> Result<Self, String> {
        let (path, lines) = spec
            .rsplit_once("#L")
            .ok_or("Use code:relative/file.rs#L1-L4.")?;
        if path.is_empty()
            || path.len() > 2048
            || path.contains('\\')
            || path.chars().any(char::is_control)
            || Path::new(path)
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
            || path.split('/').any(|p| p.is_empty() || p.starts_with('.'))
        {
            return Err("Use a regular project-relative file.".into());
        }
        let (first, last) = lines.split_once("-L").unwrap_or((lines, lines));
        let start = first
            .parse::<u32>()
            .map_err(|_| "Expected a first line number.")?;
        let end = last
            .parse::<u32>()
            .map_err(|_| "Expected a last line number.")?;
        if start == 0 || end < start || end - start >= 1000 {
            return Err("Select 1 to 1000 consecutive lines.".into());
        }
        Ok(Self::Code {
            path: path.to_owned(),
            start,
            end,
        })
    }
}

fn usable(row: &Row) -> bool {
    let d = &row.detail;
    matches!(row.role.as_str(), "user" | "assistant" | "tool")
        && d["hidden"] != true
        && d["memory"].is_null()
        && [d["name"].as_str(), d["tool"]["name"].as_str()]
            .into_iter()
            .flatten()
            .all(|name| !name.eq_ignore_ascii_case("memory"))
}

fn excerpt(row: &Row) -> String {
    if row.role == "tool" {
        return safe(
            row.detail["tool"]["name"]
                .as_str()
                .or(row.detail["name"].as_str())
                .unwrap_or("Tool"),
            64,
        );
    }
    if row.role == "user" {
        let (visible, _) = jcode_session_types::strip_transcription(&row.text);
        return safe(
            jcode_sdk::transcript::user_prompt_text(&visible).unwrap_or_default(),
            240,
        );
    }
    safe(&row.text, 240)
}

// Desktop serializes a pretty JSON object. Jcode stores output over 16 KiB
// as a result handle, which would hide the very selectors needed to navigate.
// Items in panel arrays gain three levels of indentation and a separator.
fn item_bytes(item: &Value) -> usize {
    let s = serde_json::to_string_pretty(item).unwrap_or_default();
    s.len() + 6 * s.lines().count() + 2
}

impl Tab {
    fn readable(&self) -> impl Iterator<Item = &Row> {
        let v = &self.harness.view;
        let clean = v.clean || self.ade.clean;
        let mut rows = Vec::new();
        // Injected applet keys have no corresponding history row.
        let surface_prefix = format!("{}/surface/", self.token());
        let mut unseen = self
            .ade
            .visible
            .iter()
            .filter(|id| !id.starts_with(&surface_prefix))
            .count();
        for r in v.rows.iter().rev() {
            let visible = self.ade.visible.contains(&r.id);
            if visible {
                unseen = unseen.saturating_sub(1);
            }
            // Clean keeps decisions, but hides failed tool calls.
            // Trust its visible IDs, never include hidden memory content.
            if (visible || (rows.len() < 128 && (!clean || r.role != "tool"))) && usable(r) {
                rows.push(r);
            }
            if rows.len() >= 128 && unseen == 0 {
                break;
            }
        }
        rows.into_iter().rev()
    }

    pub(super) fn accessible(
        &self,
        target: &DesktopTarget,
        prefs: &super::preferences::Settings,
    ) -> (Value, Vec<&Row>) {
        let v = &self.harness.view;
        let mut selectors = vec![
            "trace:session",
            "trace:turn",
            "trace:turn:<turn>",
            "row:<id>",
            "tool:<id>",
            "result:<row>",
            "card:<id>",
        ];
        if self.workspace.view.can_browse {
            selectors.push("diff:<row>");
            selectors.push("code:relative/path.rs#L23-L28");
        }
        let full = self.ade.access() == Access::Full;
        if full {
            selectors.extend([
                "panel:<name>",
                "settings:<page>",
                "setting:<key>=<value>",
                "rig:<section>",
                "menu:<name>",
                "pin:<id>",
            ]);
        }
        let mut state = json!({"window_id":target.window_id,"session_id":target.session_id,"panel":{
            "status":if v.running {"running"}else{"idle"},
            "visible_transcript_items":[],"loaded_transcript_items":[],"cards":[],"active_panel": self.ade.panel,
            "selectors":selectors,"panels":if full {PANELS}else{&[]},"settings_pages":if full{SETTINGS}else{&[]},
            "draft_available":full&&self.can_stage_draft(),"file":self.workspace.view.highlight,
            "policy":self.ade.access(),"follow":self.ade.follow,"pending":self.ade.pending.as_ref().map(|p|safe(&p.nav.describe(),240)),
            "last":self.ade.last.as_deref().map(|s|safe(s,240)),
        }});
        if full {
            state["panel"]["preferences"] = prefs.current();
            state["panel"]["rig_sections"] = json!(crate::rig::section_names().collect::<Vec<_>>());
            state["panel"]["menus"] = json!(self.ade.menus);
            state["panel"]["sidebar"] = json!(self.ade.sidebar);
            state["panel"]["panel_expanded"] = json!(self.ade.expanded);
        }
        let mut remaining = (16 * 1024_usize).saturating_sub(item_bytes(&state));
        let mut cards = vec![];
        let mut card_budget = remaining / 3;
        for card in v.surfaces.iter().rev() {
            let label = card.desktop_label();
            let size = item_bytes(&label);
            if size > card_budget {
                break;
            }
            card_budget -= size;
            remaining -= size;
            cards.push(label);
        }
        cards.reverse();
        state["panel"]["cards"] = Value::Array(cards);
        let mut rows: Vec<_> = self.readable().enumerate().collect();
        let mut counts = std::collections::HashMap::new();
        for call in rows.iter().filter_map(|(_, r)| r.trace_call_id()) {
            *counts.entry(call).or_insert(0usize) += 1;
        }
        // Keep what the user sees, including an older viewport. Fill the
        // remaining space from the live edge, then restore transcript order.
        rows.sort_unstable_by_key(|(i, r)| {
            (!self.ade.visible.contains(&r.id), std::cmp::Reverse(*i))
        });
        let mut chosen = vec![];
        for (i, r) in rows {
            let selector = match r.trace_call_id() {
                Some(id) if counts.get(id) == Some(&1) => format!("tool:{id}"),
                Some(_) => format!("result:{}", r.id),
                None => format!("row:{}", r.id),
            };
            let mut item = json!({"selector":selector,"role":r.role,"text":excerpt(r),
                "turn":r.trace.as_ref().and_then(|t|t["turn"].as_str())});
            if self.workspace.view.can_browse && r.has_file_receipt() {
                item["diff"] = json!(format!("diff:{}", r.id));
            }
            let copies = if self.ade.visible.contains(&r.id) {
                2
            } else {
                1
            };
            let bytes = copies * item_bytes(&item);
            if bytes <= remaining {
                remaining -= bytes;
                chosen.push((i, r, item));
            }
            if chosen.len() == 128 || remaining < 96 {
                break;
            }
        }
        chosen.sort_unstable_by_key(|(i, ..)| *i);
        let mut ids = vec![];
        let mut loaded = vec![];
        let mut visible = vec![];
        for (_, row, item) in chosen {
            if self.ade.visible.contains(&row.id) {
                visible.push(item.clone());
            }
            loaded.push(item);
            ids.push(row);
        }
        state["panel"]["visible_transcript_items"] = Value::Array(visible);
        state["panel"]["loaded_transcript_items"] = Value::Array(loaded);
        (state, ids)
    }

    pub(super) fn can_stage_draft(&self) -> bool {
        self.draft.text.is_empty()
            && self.draft.files.is_empty()
            && self.draft.pastes.is_empty()
            && self.draft.skill.is_none()
            && self.draft.pins.is_empty()
            && !self.draft.uncertain
            && self.harness.view.decisions.is_empty()
            && !self.harness.view.transcribing
            && self.harness.view.transcript.is_none()
            && self.sending.is_none()
            && !self.managed
            && !self.harness.view.read_only
    }

    fn unique_message(&self, text: &str) -> Result<Navigation, String> {
        if text.trim().is_empty() || text.len() > 240 {
            return Err("Choose a short, unique excerpt.".into());
        }
        let mut found = self.readable().filter(|r| excerpt(r).contains(text));
        let row = found.next().ok_or("No matching visible message.")?;
        if found.next().is_some() {
            return Err("Choose a unique message or selector.".into());
        }
        Ok(Navigation::Row {
            row: row.id.clone(),
            result: false,
        })
    }

    pub(super) fn navigation(
        &self,
        action: Action,
        prefs: &super::preferences::Settings,
    ) -> Result<Navigation, String> {
        let full = self.ade.access() == Access::Full;
        let v = &self.harness.view;
        let selector = match action {
            Action::SetComposer {
                text,
                allow_user_window: true,
                ..
            } if full
                && self.can_stage_draft()
                && !text.trim().is_empty()
                && text.len() <= 32768
                && !text.contains('\0') =>
            {
                return Ok(Navigation::Draft { text });
            }
            Action::Search { query: text, .. }
            | Action::Reveal {
                row: RevealRow::Text { text },
                ..
            } => {
                return self.unique_message(&text);
            }
            Action::Reveal {
                row: RevealRow::Index { index, end_index },
                target,
                ..
            } if end_index.unwrap_or(index) == index => {
                let (_, rows) = self.accessible(&target, prefs);
                let r = rows
                    .get(index)
                    .ok_or("That message is no longer available.")?;
                return Ok(Navigation::Row {
                    row: r.id.clone(),
                    result: false,
                });
            }
            Action::PressKey { key, .. } if full && key == "Escape" => {
                return Ok(Navigation::Panel {
                    panel: "Close".into(),
                });
            }
            Action::ExpandTool { selector, .. }
                if selector.starts_with("tool:") || selector.starts_with("result:") =>
            {
                selector
            }
            Action::Click { selector, .. } => selector,
            _ => return Err("Only the user can send, edit files, approve or record.".into()),
        };
        let (kind, id) = selector
            .split_once(':')
            .filter(|(_, id)| {
                !id.is_empty() && id.len() < 2300 && !id.chars().any(char::is_control)
            })
            .ok_or("Choose a selector from state.")?;
        match kind {
            "code" if self.workspace.view.can_browse => Navigation::code(id),
            "trace" if id == "session" => Ok(Navigation::Trace { turn: None }),
            "trace" if id == "turn" || id.starts_with("turn:") => {
                let turn = self
                    .readable()
                    .filter_map(|r| r.trace.as_ref()?.get("turn")?.as_str())
                    .filter(|x| id == "turn" || Some(*x) == id.strip_prefix("turn:"))
                    .last()
                    .ok_or("No turn in the loaded range.")?;
                Ok(Navigation::Trace {
                    turn: Some(turn.into()),
                })
            }
            "tool" | "result" | "row" | "diff" => {
                let mut rows = self.readable().filter(|r| match kind {
                    "tool" => r.trace_call_id() == Some(id),
                    "result" | "diff" => r.role == "tool" && r.id == id,
                    _ => r.id == id,
                });
                let r = rows.next().ok_or("No such visible message.")?;
                if rows.next().is_some() {
                    return Err("Choose a unique selector from state.".into());
                }
                if kind == "diff" {
                    if !self.workspace.view.can_browse || !r.has_file_receipt() {
                        return Err("No recorded diff for that row.".into());
                    }
                    return Ok(Navigation::Diff { row: r.id.clone() });
                }
                Ok(Navigation::Row {
                    row: r.id.clone(),
                    result: kind != "row",
                })
            }
            "card" | "pin" if kind == "card" || full => {
                let pin = kind == "pin";
                if !v.surfaces.iter().any(|c| c.accepts_presentation(id, pin)) {
                    return Err("Choose a current report.".into());
                }
                Ok(Navigation::Card {
                    card: id.into(),
                    pin,
                })
            }
            "menu" if full => self
                .ade
                .menus
                .iter()
                .find(|name| name.eq_ignore_ascii_case(id))
                .map(|menu| Navigation::Menu { menu: menu.clone() })
                .ok_or_else(|| "Choose a menu available in the current composer.".into()),
            "rig" if full => crate::rig::section_names()
                .find(|name| name.eq_ignore_ascii_case(id))
                .map(|section| Navigation::Rig { section })
                .ok_or_else(|| "Choose a current OpenRig section.".into()),
            "panel" if full => {
                let panel = PANELS
                    .iter()
                    .find(|p| p.eq_ignore_ascii_case(id))
                    .ok_or("Choose a supported panel.")?;
                Ok(Navigation::Panel {
                    panel: (*panel).into(),
                })
            }
            "settings" if full && SETTINGS.contains(&id) => {
                Ok(Navigation::Settings { page: id.into() })
            }
            "setting" if full => Ok(Navigation::Preference {
                values: prefs.proposal(id)?,
            }),
            _ => Err("No such selector for this session and access level.".into()),
        }
    }
}
