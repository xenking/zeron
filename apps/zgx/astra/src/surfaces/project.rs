use super::{Control, INVALID};
use base64::{Engine, engine::general_purpose::STANDARD};
use jcode_applet_types::{
    Document, ImageSource, Limits, Node, NodeKind, agent,
    form::{self, FieldMode},
    validate_document,
    view::host_action,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const MAX_STATE: usize = 32 * 1024;
const MAX_IMAGE: usize = 256 * 1024;

pub(super) fn validated_size(doc: &Document) -> Option<usize> {
    let limits = Limits {
        max_depth: 12,
        max_nodes: 256,
        max_text: 64 * 1024,
        max_table_cells: 512,
        max_inline_image_bytes: MAX_IMAGE,
        max_asset_bytes: MAX_IMAGE,
        max_total_asset_bytes: MAX_IMAGE,
        max_assets: 8,
        max_state_bytes: MAX_STATE,
        ..Limits::default()
    };
    validate_document(doc, &agent::manifest(), &limits).ok()?;
    let bytes = serde_json::to_vec(doc).ok()?.len();
    (bytes <= 512 * 1024).then_some(bytes)
}

pub(super) struct Rendered {
    pub tree: Value,
    pub form: Form,
}

#[derive(Default)]
pub(super) struct Form {
    pub controls: HashMap<String, Control>,
    fields: HashMap<String, Field>,
}

enum Field {
    Input,
    Number,
    Toggle,
    Choice(HashSet<String>),
    Multiple(HashSet<String>),
}

impl Field {
    fn accepts(&self, value: &Value) -> bool {
        match self {
            Self::Input => value
                .as_str()
                .is_some_and(|v| v.len() <= 16 * 1024 && !v.contains('\0')),
            Self::Number => value.is_number(),
            Self::Toggle => value.is_boolean(),
            Self::Choice(options) => value.as_str().is_some_and(|v| options.contains(v)),
            Self::Multiple(options) => value.as_array().is_some_and(|values| {
                let mut seen = HashSet::new();
                values.len() <= options.len()
                    && values.iter().all(|value| {
                        value
                            .as_str()
                            .is_some_and(|v| options.contains(v) && seen.insert(v))
                    })
            }),
        }
    }
}

impl Form {
    pub(super) fn merge(&self, doc: &Document, values: &Value) -> Result<Value, &'static str> {
        let mut state = doc.state.clone();
        let fields = form::fields(&doc.view).map_err(|_| INVALID)?;
        if !values.is_null() && !values.as_array().is_some_and(Vec::is_empty) {
            for (key, value) in values.as_object().ok_or(INVALID)? {
                let field = self.fields.get(key).ok_or(INVALID)?;
                let cleared = value.is_null()
                    && matches!(field, Field::Number | Field::Choice(_))
                    && fields.iter().any(|f| f.id == key && !f.props.required);
                if !cleared && !field.accepts(value) {
                    return Err(INVALID);
                }
                state[key] = value.clone();
            }
        }
        // Validate labeled fields with the same constraints as Ask. State
        // unrelated to fields is owned by the agent and must stay untouched.
        let submitted = fields
            .iter()
            .filter_map(|f| {
                let value = state.get(f.id).filter(|v| !v.is_null())?;
                Some((f.id.to_owned(), value.clone()))
            })
            .collect();
        form::validate_values(&fields, submitted).map_err(|_| INVALID)?;
        if state.to_string().len() > MAX_STATE {
            return Err(INVALID);
        }
        Ok(state)
    }
}

struct Project<'a> {
    doc: &'a Document,
    ask: bool,
    form: Form,
    image_bytes: usize,
    cells: usize,
}

pub(super) fn render(doc: &Document) -> Option<Rendered> {
    form::fields(&doc.view).ok()?;
    project(doc, false)
}

pub(super) fn project(doc: &Document, ask: bool) -> Option<Rendered> {
    let mut project = Project {
        doc,
        ask,
        form: Form::default(),
        image_bytes: MAX_IMAGE,
        cells: 512,
    };
    let tree = project.node(&doc.view)?;
    Some(Rendered {
        tree,
        form: project.form,
    })
}

impl Project<'_> {
    fn children(&mut self, list: &[Node]) -> Option<Vec<Value>> {
        list.iter().map(|node| self.node(node)).collect()
    }

    fn image(&mut self, source: &ImageSource) -> Option<String> {
        let (mime, body) = match source {
            ImageSource::Asset(id) => {
                let asset = self.doc.assets.iter().find(|a| a.id == *id)?;
                (asset.mime.as_str(), asset.data.as_str())
            }
            ImageSource::Data(uri) => uri.strip_prefix("data:")?.split_once(";base64,")?,
            _ => return None,
        };
        if !matches!(mime, "image/png" | "image/jpeg") {
            return None;
        }
        let bytes = STANDARD.decode(body).ok()?;
        self.image_bytes = self.image_bytes.checked_sub(bytes.len())?;
        if crate::workspace::image_type(&bytes)? != mime {
            return None;
        }
        let image = zgx_gpu::assets::decode_image_kept(bytes.into()).ok()?;
        (image.width().saturating_mul(image.height()) <= 2_000_000).then(|| body.to_owned())
    }

    fn field(&mut self, bind: &str, kind: Field, target: &mut Value) -> Option<()> {
        if bind.trim().is_empty()
            || bind.len() > 128
            || bind.chars().any(char::is_control)
            || self.form.fields.len() >= 64
            || self.form.fields.contains_key(bind)
        {
            return None;
        }
        if let Field::Choice(options) | Field::Multiple(options) = &kind
            && (options.is_empty()
                || options.len() > 32
                || options
                    .iter()
                    .any(|v| v.trim().is_empty() || v.len() > 1024))
        {
            return None;
        }
        target["bind"] = json!(bind);
        if let Some(v) = self.doc.state.get(bind).filter(|v| !v.is_null()) {
            if !kind.accepts(v) {
                return None;
            }
            target["value"] = v.clone();
        }
        self.form.fields.insert(bind.into(), kind);
        Some(())
    }

    // Build an allowlist, never forward an unfiltered Node. In particular a
    // custom fallback, action argument, or HTML source is not an executable UI.
    fn node(&mut self, node: &Node) -> Option<Value> {
        use NodeKind::*;
        if self.ask
            && (!node.actions().is_empty()
                || matches!(
                    node.kind,
                    Button { .. }
                        | Tabs { .. }
                        | Html { .. }
                        | SessionTasks { .. }
                        | Unknown { .. }
                ))
        {
            return None;
        }
        let mut out = match &node.kind {
            Stack {
                direction,
                children,
                gap,
                padding,
                align,
            } => json!({"kind":"stack","axis":direction,"children":self.children(children)?,
                "gap":gap,"padding":padding,"align":align}),
            Grid {
                min_column_width,
                gap,
                children,
            } => json!({"kind":"grid","min_column_width":min_column_width,
                "gap":gap,"children":self.children(children)?}),
            Scroll {
                max_height,
                children,
            } => {
                json!({"kind":"scroll","max_height":max_height,"children":self.children(children)?})
            }
            List { children } => json!({"kind":"list","children":self.children(children)?}),
            Card { title, children } => {
                json!({"kind":"card","title":title,"children":self.children(children)?})
            }
            Tabs { bind, tabs, .. } => {
                let choices: HashSet<_> = tabs.iter().map(|t| t.id.clone()).collect();
                if choices.len() != tabs.len() {
                    return None;
                }
                let mut target = json!({"kind":"tabs"});
                self.field(bind, Field::Choice(choices), &mut target)?;
                let mut items = vec![];
                for tab in tabs {
                    items.push(json!({"value":tab.id,"label":tab.label,"children":self.children(&tab.children)?}));
                }
                target["options"] = Value::Array(items);
                target
            }
            Spacer => json!({"kind":"spacer"}),
            Divider => json!({"kind":"divider"}),
            Text {
                text, style, tone, ..
            } => json!({"kind":"text","text":text,"style":style,"tone":tone}),
            Markdown { text } => json!({"kind":"text","text":text}),
            Code { text, language } => json!({"kind":"code","text":text,"language":language}),
            Image {
                source,
                alt,
                height,
                width,
                ..
            } => {
                json!({"kind":"image","label":alt,"height":height,"width":width,"data":self.image(source)})
            }
            Icon { name, tone } => json!({"kind":"icon","name":name,"tone":tone}),
            SessionTasks { title } => json!({"kind":"tasks","title":title}),
            KeyValue { rows } => {
                self.cells = self.cells.checked_sub(rows.len() * 2)?;
                json!({"kind":"pairs","rows":rows})
            }
            Table { columns, rows } => {
                if columns.is_empty() || columns.len() > 12 {
                    return None;
                }
                self.cells = self.cells.checked_sub(columns.len() * rows.len())?;
                json!({"kind":"table","columns":columns,"rows":rows})
            }
            Progress { value, label } => json!({"kind":"progress","value":value,"label":label}),
            Empty { title, detail, .. } => json!({"kind":"item","title":title,"subtitle":detail}),
            Error { message, .. } => json!({"kind":"error","text":message}),
            Button { label, variant, .. } => {
                json!({"kind":"button","label":label,"variant":variant})
            }
            Chip { label, tone, .. } => json!({"kind":"chip","label":label,"tone":tone}),
            Toggle { label, bind, .. } => {
                let mut v = json!({"kind":"toggle","label":label});
                if self.ask {
                    v["bind"] = json!(bind);
                    return node.field.as_ref().map(|_| v);
                }
                self.field(bind, Field::Toggle, &mut v)?;
                v
            }
            Input {
                bind,
                placeholder,
                multiline,
                ..
            } => {
                let mut v = json!({"kind":"input","placeholder":placeholder,"multiline":multiline});
                if self.ask {
                    v["bind"] = json!(bind);
                    return node.field.as_ref().map(|_| v);
                }
                let number = node
                    .field
                    .as_ref()
                    .is_some_and(|f| f.mode == FieldMode::Number);
                self.field(
                    bind,
                    if number { Field::Number } else { Field::Input },
                    &mut v,
                )?;
                v
            }
            Select { bind, options, .. } => {
                // Ask already carries the options, default and constraints.
                // Keep one copy even for a selector with 100 options.
                if self.ask {
                    return node
                        .field
                        .as_ref()
                        .map(|_| json!({"kind":"select","bind":bind}));
                }
                let choices: HashSet<_> = options.iter().map(|o| o.value.clone()).collect();
                if choices.len() != options.len() {
                    return None;
                }
                let mut v = json!({"kind":"select","options":options});
                let multiple = node
                    .field
                    .as_ref()
                    .is_some_and(|f| f.mode == FieldMode::Multiple);
                self.field(
                    bind,
                    if multiple {
                        Field::Multiple(choices)
                    } else {
                        Field::Choice(choices)
                    },
                    &mut v,
                )?;
                v
            }
            ListItem {
                title,
                subtitle,
                meta,
                leading,
                badges,
                emphasized,
                ..
            } => {
                let leading = match leading {
                    Some(child)
                        if matches!(
                            child.kind,
                            Icon { .. } | Image { on_press: None, .. } | Text { .. }
                        ) =>
                    {
                        Some(self.node(child)?)
                    }
                    Some(_) => return None,
                    None => None,
                };
                json!({"kind":"item","title":title,"subtitle":subtitle,"meta":meta,
                       "leading":leading,"badges":badges.iter().take(6).collect::<Vec<_>>(),"emphasized":emphasized})
            }
            Html { .. } | Unknown { .. } => json!({"kind":"text","tone":"dim",
                "text":node.fallback.as_deref().unwrap_or("This component is unavailable in Zeron.")}),
        };
        if let Some(field) = &node.field {
            out["caption"] = json!(field.label);
            out["mode"] = json!(field.mode);
            out["required"] = json!(field.required);
            out["min"] = json!(field.min);
            out["max"] = json!(field.max);
            out["min_length"] = json!(field.min_length);
            out["max_length"] = json!(field.max_length);
            if let Some(default) = &field.default
                && let Some(bind) = out["bind"].as_str()
                && self.doc.state.get(bind).is_none()
            {
                if !self.form.fields.get(bind)?.accepts(default) {
                    return None;
                }
                out["value"] = default.clone();
            }
        }
        if let Some(action) = node.actions().first() {
            if matches!(node.kind, Button { disabled: true, .. })
                || (action.is_host()
                    && (action.action != host_action::CLOSE || !matches!(node.kind, Button { .. })))
                || action.action.len() > 128
                || action.action.chars().any(char::is_control)
                || action.args.to_string().len() > 8 * 1024
            {
                out["blocked"] = json!(true);
            } else {
                let token = Uuid::new_v4().to_string();
                self.form.controls.insert(
                    token.clone(),
                    Control {
                        action: (*action).clone(),
                        key: node.key.clone(),
                    },
                );
                out["control"] = json!(token);
                out["close"] = json!(action.action == host_action::CLOSE);
                match action.action.as_str() {
                    "review.request_changes" => out["review"] = json!("changes"),
                    "review.approve" => out["review"] = json!("approve"),
                    _ => {}
                }
            }
        }
        Some(out)
    }
}
