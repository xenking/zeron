//! Jcode owns the applet. Only its validated visual projection enters ZGX.
//! A click names a control in the current projection, never an arbitrary action.
use crate::harness::ReplyFile;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use jcode_applet_types::{
    Action, AgentApplets, Anchor, Instance, Placement, Scope, agent, view::host_action,
};
use jcode_sdk::{JcodeClient, api};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};
use uuid::Uuid;

mod project;
#[cfg(test)]
mod tests;

use project::{Form, Rendered};

const STALE: &str = "This reply changed. Review the current card.";
const INVALID: &str = "Check the values in this card.";
const UNCONFIRMED: &str = "Delivery unconfirmed. Check the conversation before responding again.";

/// Share the visual vocabulary with Ask. Form fields are validated by the
/// decision worker and resolve only to a binding, never an applet callback.
pub(crate) fn ask_layout(view: &jcode_applet_types::View) -> Option<Value> {
    let doc = jcode_applet_types::Document {
        revision: 0,
        title: String::new(),
        view: view.clone(),
        state: serde_json::json!({}),
        assets: Vec::new(),
    };
    project::validated_size(&doc)?;
    Some(project::project(&doc, true)?.tree)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    session: String,
    card: String,
    revision: String,
    control: String,
    #[serde(default)]
    values: Value,
    #[serde(skip)]
    files: Vec<(String, ReplyFile)>,
}

impl Intent {
    pub(crate) fn attach(
        &mut self,
        cards: &[Card],
        resolve: impl Fn(&str, &str) -> Result<(String, Vec<ReplyFile>), String>,
    ) -> Result<(), String> {
        let Some(fields) = self.values.as_object_mut() else {
            return Ok(());
        };
        for (bind, v) in fields {
            let Value::String(text) = v else { continue };
            if !text.contains("[#draft-") {
                continue;
            }
            let card = cards
                .iter()
                .find(|c| c.id == self.card && c.revision == self.revision)
                .ok_or(STALE)?;
            let input = card.input_key(bind);
            if !card.has_input(&input) {
                return Err(STALE.into());
            }
            let (wire, parts) = resolve(&input, text)?;
            *text = wire;
            self.files
                .extend(parts.into_iter().map(|p| (bind.clone(), p)));
        }
        Ok(())
    }
}

#[derive(Clone, Serialize)]
pub struct Card {
    id: String,
    // A u64 revision must survive a round trip through Luau without rounding.
    revision: String,
    // Local editors can survive a compatible refresh. The reply ID and
    // control handles always rotate, even when the editor does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    draft_key: Option<String>,
    title: String,
    anchor: Anchor,
    forwarded: bool,
    disabled: bool,
    notice: Option<&'static str>,
    #[serde(serialize_with = "serialize_tree")]
    view: Arc<Value>,
}

impl Card {
    fn draft_key(&self) -> String {
        self.draft_key
            .clone()
            .unwrap_or_else(|| format!("surface/{}/{}", self.id, self.revision))
    }
    fn input_key(&self, bind: &str) -> String {
        format!("{}/{bind}", self.draft_key())
    }
    pub(crate) fn has_input(&self, key: &str) -> bool {
        if self.disabled || self.forwarded {
            return false;
        }
        let Some(bind) = key.strip_prefix(&format!("{}/", self.draft_key())) else {
            return false;
        };
        fn contains(v: &Value, bind: &str) -> bool {
            match v {
                Value::Object(o) => {
                    (v["kind"] == "input"
                        && v["mode"] != "number"
                        && v["bind"] == bind
                        && !crate::harness::private_labels(&[
                            bind,
                            v["caption"].as_str().unwrap_or_default(),
                            v["placeholder"].as_str().unwrap_or_default(),
                        ]))
                        || o.values().any(|child| contains(child, bind))
                }
                Value::Array(a) => a.iter().any(|child| contains(child, bind)),
                _ => false,
            }
        }
        contains(&self.view, bind)
    }

    pub(crate) fn accepts_presentation(&self, id: &str, pin: bool) -> bool {
        self.id == id && (!pin || !self.disabled)
    }

    pub(crate) fn desktop_label(&self) -> Value {
        serde_json::json!({"id": self.id,"title":crate::trace::safe(&self.title,96)})
    }
}

fn serialize_tree<S: Serializer>(tree: &Value, serializer: S) -> Result<S::Ok, S::Error> {
    tree.serialize(serializer)
}

struct Control {
    action: Action,
    key: Option<String>,
}

struct Mounted {
    instance: Instance,
    requester: Option<String>,
    read_only: bool,
    card: Card,
    form: Form,
}

#[derive(Default)]
pub struct Session {
    mounts: Vec<Mounted>,
}

fn anchor(instance: &Instance, owner: &str) -> Option<Anchor> {
    if instance.applet != agent::APPLET_ID
        || !matches!(&instance.scope, Scope::Session {session_id} if session_id == owner)
        || instance.id.is_empty()
        || instance.id.len() > 64
        || !instance
            .id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return None;
    }
    match &instance.placement {
        Placement::Inline { session_id, anchor } if session_id == owner => Some(anchor.clone()),
        Placement::Composer { session_id } if session_id == owner => Some(Anchor::End),
        // A provider cannot rearrange the workspace or steal focus.
        Placement::Panel { .. } | Placement::Sidebar | Placement::Overlay { .. } => {
            Some(Anchor::End)
        }
        _ => None,
    }
}

// Compare input definitions and the destination of every action, ignoring
// display-only changes (progress, results and other non-interactive rows).
fn same_inputs(before: &jcode_applet_types::Node, after: &jcode_applet_types::Node) -> bool {
    use jcode_applet_types::{Node, NodeKind::*};
    fn collect<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
        if matches!(
            n.kind,
            Input { .. } | Toggle { .. } | Select { .. } | Tabs { .. }
        ) || !n.actions().is_empty()
        {
            out.push(n);
        }
        for child in n.children() {
            collect(child, out);
        }
    }
    let (mut old, mut new) = (Vec::new(), Vec::new());
    collect(before, &mut old);
    collect(after, &mut new);
    !old.is_empty()
        && old.len() == new.len()
        && old.iter().zip(&new).all(|(a, b)| match (&a.kind, &b.kind) {
            (
                Tabs {
                    bind,
                    tabs,
                    on_change,
                },
                Tabs {
                    bind: name,
                    tabs: choices,
                    on_change: action,
                },
            ) => {
                a.key == b.key
                    && a.field == b.field
                    && bind == name
                    && on_change == action
                    && tabs
                        .iter()
                        .map(|tab| (&tab.id, &tab.label))
                        .eq(choices.iter().map(|tab| (&tab.id, &tab.label)))
            }
            _ => a == b,
        })
}

impl Session {
    pub fn cards(&self) -> Vec<Card> {
        self.mounts.iter().map(|m| m.card.clone()).collect()
    }

    /// AppletState is a complete snapshot. Missing instances immediately lose
    /// all their callbacks, including when the snapshot is empty.
    pub fn replace(
        &mut self,
        owner: &str,
        snapshot: AgentApplets,
        last_row: Option<&str>,
        read_only: bool,
    ) -> Vec<Card> {
        let mut old = std::mem::take(&mut self.mounts);
        if snapshot.instances.len() > 64 {
            return Vec::new();
        }
        let mut counts = HashMap::new();
        for instance in &snapshot.instances {
            *counts.entry(instance.id.clone()).or_insert(0) += 1;
        }
        let mut budget = 2 * 1024 * 1024;
        for instance in snapshot.instances {
            if counts[&instance.id] != 1 {
                continue;
            }
            let Some(mut at) = anchor(&instance, owner) else {
                continue;
            };
            let requester = snapshot.requesters.get(&instance.id).cloned();
            let previous = old
                .iter()
                .position(|m| m.instance.id == instance.id)
                .map(|i| old.swap_remove(i));
            if let Some(prev) = &previous {
                if prev.requester != requester || prev.instance.scope != instance.scope {
                    continue;
                }
                if prev.instance.placement == instance.placement {
                    at = prev.card.anchor.clone();
                }
            }
            if at == Anchor::End
                && let Some(message_id) = last_row
            {
                at = Anchor::AfterMessage {
                    message_id: message_id.into(),
                };
            }
            let Some(size) = project::validated_size(&instance.document) else {
                continue;
            };
            if size > budget {
                continue;
            }
            budget -= size;
            let mut draft_key = None;
            if let Some(prev) = previous {
                // A failed delivery stays disabled even after an access change.
                let failed = prev.card.disabled && !prev.read_only;
                if instance == prev.instance && (failed || prev.read_only == read_only) {
                    self.mounts.push(prev);
                    continue;
                }
                // The server may replace bound state without incrementing the
                // revision. Replacing controls or their recipient requires a patch.
                if instance.document.revision < prev.instance.document.revision
                    || (instance.document.revision == prev.instance.document.revision
                        && (instance.document.view != prev.instance.document.view
                            || instance.document.assets != prev.instance.document.assets
                            || instance.document.title != prev.instance.document.title
                            || instance.placement != prev.instance.placement))
                {
                    continue;
                }
                if !read_only
                    && !prev.card.disabled
                    && prev.card.notice.is_none()
                    && prev.instance.placement == instance.placement
                    && same_inputs(&prev.instance.document.view, &instance.document.view)
                {
                    draft_key = Some(prev.card.draft_key());
                }
            }
            if let Some(mut mount) = Mounted::new(instance, requester, at, read_only) {
                mount.card.draft_key = draft_key;
                self.mounts.push(mount);
            }
        }
        self.cards()
    }

    pub fn respond(
        &mut self,
        client: &JcodeClient,
        owner: &str,
        intent: Intent,
    ) -> Result<(), String> {
        let idx = self
            .mounts
            .iter()
            .position(|m| m.card.id == intent.card)
            .ok_or(STALE)?;
        let mount = &mut self.mounts[idx];
        let (control, state) = mount.prepare(owner, &intent)?;
        let close = control.action.action == host_action::CLOSE;
        let result = if close {
            client.close_applet(owner, &mount.instance.id)
        } else {
            if !intent.files.is_empty() && !client.supports(api::REPLY_ATTACHMENTS_CAPABILITY) {
                return Err("This server cannot receive reply attachments.".into());
            }
            let mut parts = Vec::new();
            for (bind, file) in intent.files {
                if !mount.card.has_input(&mount.card.input_key(&bind)) {
                    return Err(STALE.into());
                }
                let mime = file.mime(true)?;
                parts.push(api::ReplyAttachment {
                    target: api::ReplyTarget::Field { bind },
                    file: api::Attachment::File {
                        name: file.name,
                        mime: mime.into(),
                        size: file.bytes.len() as u64,
                        data: Some(STANDARD.encode(&file.bytes)),
                        path: None,
                    },
                });
            }
            if !parts.is_empty() {
                api::ReplyAttachment::validate_batch(&parts)?;
            }
            client.applet_action_with_attachments(
                owner,
                &mount.instance.id,
                mount.instance.document.revision,
                control.action.clone(),
                state.clone(),
                control.key.clone(),
                parts,
            )
        };
        mount.card.draft_key = None;
        if result.is_err() {
            // Remount as a disabled card. A stale button must never replay an
            // operation with an ambiguous delivery result.
            mount.card.id = Uuid::new_v4().to_string();
            mount.card.disabled = true;
            mount.card.notice = Some(UNCONFIRMED);
            return Err(UNCONFIRMED.into());
        }
        if close {
            self.mounts.remove(idx);
        } else {
            // Replies can be interactive more than once, e.g. Refresh. Issue
            // fresh control handles so queued duplicate clicks cannot win.
            mount.instance.document.state = state;
            mount.card.id = Uuid::new_v4().to_string();
            mount.card.notice = Some("Sent to Jcode");
            let Some(Rendered { tree, form }) = project::render(&mount.instance.document) else {
                mount.card.disabled = true;
                return Ok(());
            };
            mount.card.view = Arc::new(tree);
            mount.form = form;
        }
        Ok(())
    }
}

impl Mounted {
    fn new(
        instance: Instance,
        requester: Option<String>,
        anchor: Anchor,
        read_only: bool,
    ) -> Option<Self> {
        let Rendered { tree, form } = project::render(&instance.document)?;
        let card = Card {
            id: Uuid::new_v4().to_string(),
            revision: instance.document.revision.to_string(),
            draft_key: None,
            title: instance.document.title.chars().take(160).collect(),
            anchor,
            forwarded: requester.is_some(),
            disabled: read_only,
            notice: read_only.then_some("Read only"),
            view: Arc::new(tree),
        };
        Some(Self {
            instance,
            requester,
            read_only,
            card,
            form,
        })
    }

    fn prepare(&self, owner: &str, intent: &Intent) -> Result<(&Control, Value), &'static str> {
        if self.card.disabled
            || intent.session != owner
            || intent.card != self.card.id
            || intent.revision != self.card.revision
            || anchor(&self.instance, owner).is_none()
        {
            return Err(STALE);
        }
        let control = self.form.controls.get(&intent.control).ok_or(STALE)?;
        let state = if control.action.action == host_action::CLOSE {
            Value::Null
        } else {
            self.form.merge(&self.instance.document, &intent.values)?
        };
        Ok((control, state))
    }
}
