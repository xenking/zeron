use super::*;
use crate::workspace::{MAX_IMAGE, image_type};
use base64::{Engine, engine::general_purpose::STANDARD};
use jcode_applet_types::{
    NodeKind,
    form::{self, FieldKind},
};
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt};

pub(super) fn project(view: &jcode_applet_types::View) -> Result<(String, Vec<Value>, Value)> {
    // Keep readable context for alerts, passive panes and protected approvals.
    fn descriptions<'a>(
        node: &'a jcode_applet_types::View,
        lines: &mut Vec<String>,
        hints: &mut HashMap<&'a str, &'a str>,
    ) {
        match &node.kind {
            NodeKind::Text { text, .. }
            | NodeKind::Card {
                title: Some(text), ..
            }
            | NodeKind::Markdown { text }
            | NodeKind::Code { text, .. } => {
                lines.push(text.clone());
            }
            NodeKind::Input {
                bind, placeholder, ..
            } if !placeholder.is_empty() => {
                // Apply the same sensitive-field check to draft storage and dictation.
                hints.insert(bind, placeholder);
            }
            _ => {}
        }
        for child in node.children() {
            descriptions(child, lines, hints);
        }
    }
    let layout =
        crate::surfaces::ask_layout(view).ok_or("Unsupported or invalid question layout")?;
    let mut text = Vec::new();
    let mut hints = HashMap::new();
    descriptions(view, &mut text, &mut hints);
    let fields = form::fields(view).map_err(|e| e.to_string())?;
    let fields = fields
        .into_iter()
        .map(|field| {
            let mut value = json!(field.props);
            value["id"] = json!(field.id);
            if let Some(hint) = hints.get(field.id) {
                value["placeholder"] = json!(hint);
            }
            value["initial"] = json!(field.initial());
            value["kind"] = match field.kind {
                FieldKind::Text { multiline } => {
                    json!(if multiline { "multiline" } else { "text" })
                }
                FieldKind::Number => json!("number"),
                FieldKind::Toggle => json!("toggle"),
                FieldKind::Choice { options, multiple } => {
                    value["options"] = json!(options);
                    json!(if multiple { "multiple" } else { "choice" })
                }
            };
            value
        })
        .collect();
    Ok((text.join("\n"), fields, layout))
}

#[derive(Clone)]
pub(crate) struct AnswerAttachment {
    file: ReplyFile,
    mime: &'static str,
    target: api::ReplyTarget,
    // Only the old AnswerImage button sends an active picture without a marker.
    inline: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedImage {
    question: usize,
    option: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    field: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    name: String,
    data: String,
}

impl ReplyFile {
    fn load_image(path: &Path) -> Result<Self> {
        const LIMIT: u64 = MAX_IMAGE as u64;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| "Cannot open this image")?;
        if !file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= LIMIT)
        {
            return Err("Choose an image up to 8 MiB".into());
        }
        let mut bytes = Vec::new();
        file.take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Cannot read this image")?;
        Ok(Self {
            id: Uuid::new_v4().to_string(),
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            bytes: bytes.into(),
        })
    }

    pub(crate) fn mime(&self, files: bool) -> Result<&'static str> {
        let name = &self.name;
        if name.is_empty()
            || name.len() > if files { 255 } else { 1024 }
            || name.contains(['/', '\\'])
            || matches!(name.as_str(), "." | "..")
            || name.chars().any(char::is_control)
        {
            return Err("Invalid attachment name".into());
        }
        if self.bytes.len() > if files { 10 << 20 } else { MAX_IMAGE } {
            return Err(if files {
                "File exceeds 10 MiB"
            } else {
                "Image exceeds 8 MiB"
            }
            .into());
        }
        if let Some(kind) = image_type(&self.bytes)
            && (files || matches!(kind, "image/png" | "image/jpeg" | "image/webp"))
        {
            return Ok(kind);
        }
        if !files {
            return Err("Choose a PNG, JPEG or WebP image".into());
        }
        Ok(
            match Path::new(name)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "txt" => "text/plain",
                "md" => "text/markdown",
                "pdf" => "application/pdf",
                "json" => "application/json",
                "mov" => "video/quicktime",
                "mp4" => "video/mp4",
                "webm" => "video/webm",
                _ => "application/octet-stream",
            },
        )
    }
}

impl AnswerAttachment {
    fn metadata(&self) -> Value {
        use api::ReplyTarget::*;
        let (question, label, field) = match &self.target {
            Field { bind } => (0, None, Some(bind)),
            Comment { question, option } => (*question, Some(option), None),
            Other { question } => (*question, None, None),
        };
        json!({"id": self.file.id, "question": question, "label": label, "field": field,
            "name":self.file.name, "size":self.file.bytes.len(), "mime":self.mime, "inline":self.inline})
    }

    fn saved(&self, d: &Decision) -> Result<SavedImage> {
        use api::ReplyTarget::*;
        // Store only positions, never labels or text from the request.
        let (question, option, field) = match &self.target {
            Field { bind } => (
                0,
                None,
                Some(
                    1 + d
                        .fields
                        .iter()
                        .position(|f| f["id"] == *bind)
                        .ok_or("Field changed")?,
                ),
            ),
            Comment { question, option } => (
                *question,
                Some(
                    1 + d.questions[*question - 1]
                        .options
                        .iter()
                        .position(|o| o.label == *option)
                        .ok_or("Answer changed")?,
                ),
                None,
            ),
            Other { question } => (*question, None, None),
        };
        Ok(SavedImage {
            question,
            option,
            field,
            id: self.inline.then(|| self.file.id.clone()),
            name: self.file.name.clone(),
            data: STANDARD.encode(&self.file.bytes),
        })
    }
}

const INVALID: &str = "Attachment does not match this answer";

impl Decision {
    pub(crate) fn attachment(&self, id: &str) -> Option<ReplyFile> {
        if self.blocked || self.kind != "question" {
            return None;
        }
        self.attachments
            .iter()
            .find(|a| a.file.id == id)
            .map(|a| a.file.clone())
    }

    fn target(
        &self,
        question: usize,
        label: Option<&str>,
        field: Option<&str>,
    ) -> Result<api::ReplyTarget> {
        use api::ReplyTarget::*;
        if let Some(bind) = field {
            let f = self
                .fields
                .iter()
                .find(|f| f["id"] == bind)
                .ok_or(INVALID)?;
            if question != 0
                || label.is_some()
                || !matches!(f["kind"].as_str(), Some("multiline" | "text"))
                || answer_draft::private_field(f)
            {
                return Err(INVALID.into());
            }
            return Ok(Field { bind: bind.into() });
        }
        let q = question
            .checked_sub(1)
            .and_then(|i| self.questions.get(i))
            .ok_or(INVALID)?;
        let opt = label
            .map(|name| {
                let mut options = q.options.iter().filter(|o| o.label == name);
                options
                    .next()
                    .filter(|_| options.next().is_none())
                    .ok_or(INVALID)
            })
            .transpose()?;
        if q.approval.is_some() || answer_draft::private_question(q, opt) {
            return Err(INVALID.into());
        }
        match opt {
            Some(o) => Ok(Comment {
                question,
                option: o.label.clone(),
            }),
            None if q.allow_other => Ok(Other { question }),
            None => Err(INVALID.into()),
        }
    }

    fn replace_attachments(&mut self, files: Vec<AnswerAttachment>, save: bool) -> Result {
        if save && let Some(draft) = &self.draft {
            let saved = files
                .iter()
                .map(|a| a.saved(self))
                .collect::<Result<Vec<_>>>()?;
            draft.save_images(&saved)?;
        }
        self.images = files.iter().map(AnswerAttachment::metadata).collect();
        self.attachments = files;
        Ok(())
    }
}

fn append(
    files: &mut Vec<AnswerAttachment>,
    file: ReplyFile,
    target: api::ReplyTarget,
    inline: bool,
    modern: bool,
) -> Result {
    if files.len() >= 8 {
        return Err("Choose at most eight attachments".into());
    }
    let id = Uuid::parse_str(&file.id).map_err(|_| INVALID)?;
    if id.get_version_num() != 4
        || (id.to_string() != file.id && id.simple().to_string() != file.id)
        || files.iter().any(|a| Uuid::parse_str(&a.file.id) == Ok(id))
    {
        return Err(INVALID.into());
    }
    if matches!(target, api::ReplyTarget::Field { .. }) && !(modern && inline) {
        return Err("The server does not support files in form fields".into());
    }
    let mime = file.mime(modern && inline)?;
    if files.iter().map(|f| f.file.bytes.len()).sum::<usize>() + file.bytes.len()
        > if modern { 20 << 20 } else { 16 << 20 }
    {
        return Err(if modern {
            "Attachments exceed 20 MiB together"
        } else {
            "Images exceed 16 MiB together"
        }
        .into());
    }
    files.push(AnswerAttachment {
        file,
        target,
        mime,
        inline,
    });
    Ok(())
}

impl Worker {
    pub(super) fn restore_answer_draft(
        &self,
        offer: &mut Decision,
        ask: &Ask,
        opener: impl Serialize,
    ) -> Result {
        let Some(markers) = &self.queue_markers else {
            return Ok(());
        };
        let host = self.view.host_id.as_deref().filter(|s| !s.is_empty());
        if offer.blocked
            || offer.kind != "question"
            || self.private
            || self.view.read_only
            || (!self.local && host.is_none())
            || markers.host.is_empty()
            || offer.owner.is_empty()
            || Some(&offer.owner) != self.view.session_id.as_ref()
        {
            return Ok(());
        }
        offer.draft = Some(answer_draft::Draft::open(
            markers,
            host,
            self.local,
            offer,
            (&ask.tool, ask.revision, &ask.body, opener),
        )?);
        let modern = self.client.supports(api::REPLY_ATTACHMENTS_CAPABILITY);
        if let Some(draft) = &offer.draft
            && (modern || self.client.supports("ask_response_images"))
        {
            let saved = draft.images::<SavedImage>();
            if saved.len() > 8 {
                return Err(INVALID.into());
            }
            let mut files = Vec::new();
            for img in saved {
                let label = img.option.map(|i| {
                    offer
                        .questions
                        .get(img.question.checked_sub(1)?)?
                        .options
                        .get(i.checked_sub(1)?)
                        .map(|o| o.label.as_str())
                });
                let field = img
                    .field
                    .map(|i| offer.fields.get(i.checked_sub(1)?)?["id"].as_str());
                let target = offer.target(
                    img.question,
                    label.map(|v| v.ok_or(INVALID)).transpose()?,
                    field.map(|v| v.ok_or(INVALID)).transpose()?,
                )?;
                let inline = img.id.is_some();
                let file = ReplyFile {
                    id: img.id.unwrap_or_else(|| Uuid::new_v4().to_string()),
                    name: img.name,
                    bytes: STANDARD.decode(&img.data).map_err(|_| INVALID)?.into(),
                };
                append(&mut files, file, target, inline, modern)?;
            }
            offer.replace_attachments(files, false)?;
        }
        Ok(())
    }

    fn image_target(&mut self, stamp: &str) -> Result<&mut Decision> {
        if self.private || self.view.read_only {
            return Err("This session is read-only".into());
        }
        let offer = self
            .view
            .decisions
            .iter_mut()
            .find(|d| {
                d.stamp == stamp
                    && !d.blocked
                    && d.kind == "question"
                    && Some(&d.owner) == self.view.session_id.as_ref()
            })
            .ok_or("Attachment target changed")?;
        if !matches!(self.session.cards.get(&offer.id), Some(Card::Ask(ask)) if !ask.human) {
            return Err("Question expired".into());
        }
        Ok(offer)
    }

    pub(in crate::harness) fn answer_image(
        &mut self,
        stamp: &str,
        question: usize,
        label: Option<String>,
        path: &Path,
    ) -> Result {
        self.supports("ask_response_images")?;
        let offer = self.image_target(stamp)?;
        let target = offer.target(question, label.as_deref(), None)?;
        let mut files = offer.attachments.clone();
        append(
            &mut files,
            ReplyFile::load_image(path)?,
            target,
            false,
            false,
        )?;
        offer.replace_attachments(files, true)
    }

    pub(in crate::harness) fn answer_files(
        &mut self,
        stamp: &str,
        question: usize,
        label: Option<String>,
        field: Option<String>,
        files: Vec<ReplyFile>,
        retired: &[String],
    ) -> Result {
        let modern = self.client.supports(api::REPLY_ATTACHMENTS_CAPABILITY);
        if !modern {
            self.supports("ask_response_images")?;
        }
        let offer = self.image_target(stamp)?;
        let target = offer.target(question, label.as_deref(), field.as_deref())?;
        if files.is_empty() {
            return Err("Choose a file".into());
        }
        // A multi-file drop must either persist in full or leave the old draft intact.
        let mut next = offer.attachments.clone();
        let bytes = next.iter().map(|a| a.file.bytes.len()).sum::<usize>()
            + files.iter().map(|f| f.bytes.len()).sum::<usize>();
        if next.len() + files.len() > 8 || bytes > if modern { 20 << 20 } else { 16 << 20 } {
            next.retain(|a| !a.inline || a.target != target || !retired.contains(&a.file.id));
        }
        for file in files {
            append(&mut next, file, target.clone(), true, modern)?;
        }
        offer.replace_attachments(next, true)
    }

    pub(in crate::harness) fn remove_answer_image(&mut self, stamp: &str, id: &str) -> Result {
        let offer = self.image_target(stamp)?;
        let mut files = offer.attachments.clone();
        let i = files
            .iter()
            .position(|f| f.file.id == id)
            .ok_or("Attachment not found")?;
        files.remove(i);
        offer.replace_attachments(files, true)
    }
}

fn check_answers(questions: &[sdk::AskQuestion], answers: &[AskAnswer]) -> Result {
    if questions.is_empty() || answers.len() != questions.len() {
        return Err("Answer each question in order".into());
    }
    for (question, a) in questions.iter().zip(answers) {
        if (!question.multi_select && a.selected.len() + usize::from(a.other.is_some()) > 1)
            || (a.other.is_some() && !question.allow_other)
            || !a.other_images.is_empty()
            || !a.comment_images.is_empty()
            || a.comments.keys().any(|key| !a.selected.contains(key))
            || a.selected.iter().collect::<HashSet<_>>().len() != a.selected.len()
            || a.selected.iter().any(|label| {
                question
                    .options
                    .iter()
                    .filter(|o| o.label == *label)
                    .count()
                    != 1
            })
        {
            return Err("Answer is not in the current offer".into());
        }
    }
    Ok(())
}

pub(super) fn response(
    offer: &Decision,
    ask: &Ask,
    mut vote: Vote,
    modern: bool,
) -> Result<(AskResponse, Vec<api::ReplyAttachment>)> {
    let mut out = AskResponse {
        revision: ask.revision,
        ..Default::default()
    };
    if vote.decline {
        if vote.choice.is_some() || vote.answers.is_some() || vote.fields.is_some() {
            return Err("Decline cannot include answers".into());
        }
        return Ok((out, Vec::new()));
    }
    if ask.human && (vote.choice.is_none() || vote.answers.is_some() || vote.fields.is_some()) {
        return Err("Select one of the offered approvals".into());
    }
    if offer.kind == "computer_use" && !vote.confirm_computer {
        return Err("Confirm this computer access request separately".into());
    }
    if vote.choice.is_some() && vote.answers.is_some() {
        return Err("Choose one response type".into());
    }
    if let Some(choice) = vote.choice {
        let mut a = AskAnswer {
            selected: vec![choice.clone()],
            ..Default::default()
        };
        if !vote.comment.trim().is_empty() {
            if ask.human {
                if vote.comment.chars().count() > 4096 {
                    return Err("Approval note is too long".into());
                }
                vote.fields = Some([("approval_note".into(), json!(vote.comment))].into());
            } else {
                a.comments.insert(choice, vote.comment);
            }
        }
        vote.answers = Some(vec![a]);
    }
    let fields = ask
        .body
        .as_deref()
        .map(form::fields)
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if !ask.human {
        if fields.is_empty() && vote.fields.is_some() {
            return Err("This card does not accept form fields".into());
        }
        if !fields.is_empty() {
            vote.fields.get_or_insert_default();
        }
    }
    out.fields = vote.fields;
    if let Some(answers) = vote.answers {
        check_answers(&offer.questions, &answers)?;
        out.answers = Some(answers);
    } else if !offer.questions.is_empty() && out.fields.is_none() {
        return Err("Missing answers".into());
    }
    if out.is_declined() {
        return Err("Submit answers or decline explicitly".into());
    }
    // The server validates text with dense markers, not private draft UUIDs.
    let parts = bind_attachments(offer, &mut out, modern)?;
    if !fields.is_empty()
        && let Some(values) = out.fields.take()
    {
        out.fields = Some(form::validate_values(&fields, values).map_err(|e| e.to_string())?);
    }
    Ok((out, parts))
}

// Resolve local editor keys only on explicit submission. The same key may
// appear more than once after paste, but contributes bytes only once.
fn resolve<'a>(
    offer: &'a Decision,
    target: api::ReplyTarget,
    text: &mut String,
    modern: bool,
    used: &mut Vec<&'a AnswerAttachment>,
) -> Result {
    const PREFIX: &str = "[#draft-";
    if !text.contains(PREFIX) {
        return Ok(());
    }
    let mut tail = text.as_str();
    let mut wire = String::with_capacity(text.len());
    let mut ordinals = HashMap::new();
    let kind = if modern { "file" } else { "image" };
    while let Some((before, rest)) = tail.split_once(PREFIX) {
        let (key, after) = rest.split_once(']').ok_or(INVALID)?;
        if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(INVALID.into());
        }
        let attachment = offer
            .attachments
            .iter()
            .find(|a| a.inline && a.target == target && a.file.id.replace('-', "") == key)
            .ok_or(INVALID)?;
        let next = ordinals.len() + 1;
        let (n, count) = ordinals.entry(key).or_insert_with(|| {
            used.push(attachment);
            (next, 0)
        });
        *count += 1;
        if modern && *count > 16 {
            return Err("Use a file at most 16 times in one answer".into());
        }
        wire.push_str(before);
        wire.push_str(&format!("[#{kind} {n}]"));
        tail = after;
    }
    wire.push_str(tail);
    *text = wire;
    Ok(())
}

fn bind_attachments(
    offer: &Decision,
    response: &mut AskResponse,
    modern: bool,
) -> Result<Vec<api::ReplyAttachment>> {
    use api::ReplyTarget::*;
    let mut used = Vec::new();
    for (i, answer) in response.answers.iter_mut().flatten().enumerate() {
        let question = i + 1;
        if let Some(text) = &mut answer.other {
            resolve(offer, Other { question }, text, modern, &mut used)?;
        }
        for (label, text) in &mut answer.comments {
            resolve(
                offer,
                Comment {
                    question,
                    option: label.clone(),
                },
                text,
                modern,
                &mut used,
            )?;
        }
    }
    if let Some(fields) = &mut response.fields {
        for (bind, value) in fields {
            if let Value::String(text) = value {
                resolve(offer, Field { bind: bind.clone() }, text, modern, &mut used)?;
            }
        }
    }
    // Old image buttons have no inline marker. Keep their original active
    // option semantics, including a picture-only Other on an unanswered row.
    let use_files = modern;
    for attachment in offer.attachments.iter().filter(|a| !a.inline) {
        let active = |question: usize| response.answers.as_ref()?.get(question - 1);
        match &attachment.target {
            Comment { question, option }
                if active(*question).is_some_and(|a| a.selected.contains(option)) =>
            {
                ()
            }
            Other { question }
                if active(*question).is_some_and(|a| {
                    offer.questions[*question - 1].multi_select || a.selected.is_empty()
                }) =>
            {
                ()
            }
            _ => continue,
        }
        used.push(attachment);
    }
    let mut parts = Vec::new();
    for a in used {
        let data = STANDARD.encode(&a.file.bytes);
        if use_files {
            parts.push(api::ReplyAttachment {
                target: a.target.clone(),
                file: api::Attachment::File {
                    name: a.file.name.clone(),
                    mime: a.mime.into(),
                    size: a.file.bytes.len() as u64,
                    data: Some(data),
                    path: None,
                },
            });
        } else {
            let answers = response.answers.as_mut().ok_or(INVALID)?;
            let images = match &a.target {
                Other { question } => &mut answers[*question - 1].other_images,
                Comment { question, option } => answers[*question - 1]
                    .comment_images
                    .entry(option.clone())
                    .or_default(),
                Field { .. } => return Err(INVALID.into()),
            };
            images.push((a.mime.into(), data));
        }
    }
    if !parts.is_empty() {
        api::ReplyAttachment::validate_batch(&parts)?;
    }
    Ok(parts)
}
