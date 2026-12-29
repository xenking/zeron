use super::{Access, Tab, Value, json};
use crate::{harness::Row, trace::safe};
use jcode_sdk::desktop_control::{DesktopAction as Action, RevealRow};
use serde::Serialize;
use std::path::{Component, Path};

const PANELS: &[&str] = &[
    "Files",
    "Git",
    "Results",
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
];

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Navigation {
    Code { path: String, start: u32, end: u32 },
    Trace { turn: Option<String> },
    Row { row: String, result: bool },
    Card { card: String },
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
            Self::Card { .. } => "Show interactive report".into(),
            Self::Panel { panel } => {
                if panel == "Close" {
                    "Close panel".into()
                } else {
                    format!("Open {panel}")
                }
            }
            Self::Settings { page } => format!("Open settings  ·  {page}"),
            Self::Preference { .. } => "Review settings".into(),
            Self::Draft { .. } => "Add text to the draft".into(),
        }
    }
    pub(super) fn needs_review(&self) -> bool {
        match self {
            Self::Preference { .. } | Self::Settings { .. } => true,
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

fn usable(row: &Row, clean: bool) -> bool {
    let d = &row.detail;
    matches!(row.role.as_str(), "user" | "assistant" | "tool")
        && d["hidden"] != true
        && d["memory"].is_null()
        && [d["name"].as_str(), d["tool"]["name"].as_str()]
            .into_iter()
            .flatten()
            .all(|name| !name.eq_ignore_ascii_case("memory"))
        && (!clean || row.role != "tool")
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

impl Tab {
    fn readable(&self) -> impl Iterator<Item = &Row> {
        let v = &self.harness.view;
        v.rows
            .iter()
            .rev()
            .filter(|r| usable(r, v.clean || self.ade.clean))
            .take(128)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
    }

    pub(super) fn accessible(&self) -> Value {
        let v = &self.harness.view;
        let readable: Vec<_> = self.readable().collect();
        let mut counts = std::collections::HashMap::new();
        for call in readable.iter().filter_map(|r| r.trace_call_id()) {
            *counts.entry(call).or_insert(0usize) += 1;
        }
        let rows: Vec<_> = readable
            .iter()
            .map(|r| {
                let selector = match r.trace_call_id() {
                    Some(id) if counts.get(id) == Some(&1) => format!("tool:{id}"),
                    Some(_) => format!("result:{}", r.id),
                    None => format!("row:{}", r.id),
                };
                json!({"selector":selector,"role":r.role,"text":excerpt(r),
                "turn":r.trace.as_ref().and_then(|t|t["turn"].as_str())})
            })
            .collect();
        let visible: Vec<_> = readable
            .iter()
            .zip(&rows)
            .filter_map(|(r, item)| self.ade.visible.contains(&r.id).then_some(item))
            .collect();
        let cards: Vec<_> = v.surfaces.iter().map(|c| c.desktop_label()).collect();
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
            selectors.push("code:relative/path.rs#L23-L28");
        }
        let full = self.ade.access() == Access::Full;
        if full {
            selectors.extend(["panel:<name>", "settings:<page>", "setting:<key>=<value>"]);
        }
        json!({
            "status":if v.running {"running"}else{"idle"},
            "visible_transcript_items":visible,"loaded_transcript_items":rows,"cards":cards,"active_panel": self.ade.panel,
            "selectors":selectors,"panels":if full {PANELS}else{&[]},"settings_pages":if full{SETTINGS}else{&[]},
            "draft_available":full&&self.can_stage_draft(),"file":self.workspace.view.highlight,
            "policy":self.ade.access(),"follow":self.ade.follow,"pending":self.ade.pending.as_ref().map(|p|p.nav.describe()),
            "last":self.ade.last,
        })
    }

    pub(super) fn can_stage_draft(&self) -> bool {
        self.draft.text.is_empty()
            && self.draft.files.is_empty()
            && self.draft.pastes.is_empty()
            && self.draft.skill.is_none()
            && !self.draft.uncertain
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
                ..
            } if end_index.unwrap_or(index) == index => {
                let r = self
                    .readable()
                    .nth(index)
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
            "tool" | "result" | "row" => {
                let mut rows = self.readable().filter(|r| match kind {
                    "tool" => r.trace_call_id() == Some(id),
                    "result" => r.role == "tool" && r.id == id,
                    _ => r.id == id,
                });
                let r = rows.next().ok_or("No such visible message.")?;
                if rows.next().is_some() {
                    return Err("Choose a unique selector from state.".into());
                }
                Ok(Navigation::Row {
                    row: r.id.clone(),
                    result: kind != "row",
                })
            }
            "card" if v.surfaces.iter().any(|c| c.desktop_label()["id"] == id) => {
                Ok(Navigation::Card { card: id.into() })
            }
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
