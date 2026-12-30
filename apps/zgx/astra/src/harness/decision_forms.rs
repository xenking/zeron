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

pub(super) struct Image {
    id: String,
    question: usize,
    label: Option<String>,
    mime: String,
    bytes: Vec<u8>,
    name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedImage {
    question: usize,
    option: Option<usize>,
    name: String,
    data: String,
}

impl Image {
    fn load(path: &Path, question: usize, label: Option<String>) -> Result<Self> {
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
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Self::from_bytes(bytes, name, question, label)
    }

    fn from_bytes(
        bytes: Vec<u8>,
        name: String,
        question: usize,
        label: Option<String>,
    ) -> Result<Self> {
        if bytes.len() > MAX_IMAGE {
            return Err("Image exceeds 8 MiB".into());
        }
        if name.len() > 1024 || Path::new(&name).file_name().and_then(|s| s.to_str()) != Some(&name)
        {
            return Err("Invalid image name".into());
        }
        let mime = image_type(&bytes)
            .filter(|kind| matches!(*kind, "image/png" | "image/jpeg" | "image/webp"))
            .ok_or("Choose a PNG, JPEG or WebP image")?;
        Ok(Self {
            id: Uuid::new_v4().to_string(),
            question,
            label,
            mime: mime.into(),
            bytes,
            name,
        })
    }

    fn metadata(&self) -> Value {
        json!({"id":self.id, "question":self.question, "label":self.label, "name":self.name, "size":self.bytes.len()})
    }
}

fn save_images(offer: &Decision, images: &[Image]) -> Result {
    let Some(draft) = &offer.draft else {
        return Ok(());
    };
    let saved = images
        .iter()
        .map(|img| {
            let option = img
                .label
                .as_ref()
                .map(|label| {
                    offer.questions[img.question - 1]
                        .options
                        .iter()
                        .position(|o| &o.label == label)
                        .map(|i| i + 1)
                        .ok_or("Answer changed")
                })
                .transpose()?;
            Ok(SavedImage {
                question: img.question,
                option,
                name: img.name.clone(),
                data: STANDARD.encode(&img.bytes),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    draft.save_images(&saved)
}

impl Worker {
    pub(super) fn restore_answer_draft(
        &self,
        offer: &mut Decision,
        ask: &mut Ask,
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
        if let Some(draft) = &offer.draft
            && offer.fields.is_empty()
            && self.supports("ask_response_images").is_ok()
        {
            const INVALID: &str = "Could not restore the saved answer images";
            let saved = draft.images::<SavedImage>();
            if saved.len() > 8 {
                return Err(INVALID.into());
            }
            let mut size = 0;
            let mut images = Vec::new();
            for img in saved {
                let q = img
                    .question
                    .checked_sub(1)
                    .and_then(|i| offer.questions.get(i))
                    .ok_or(INVALID)?;
                let label = match img.option {
                    Some(i) => Some(
                        q.options
                            .get(i.checked_sub(1).ok_or(INVALID)?)
                            .ok_or(INVALID)?
                            .label
                            .clone(),
                    ),
                    None if q.allow_other => None,
                    None => return Err(INVALID.into()),
                };
                let bytes = STANDARD.decode(&img.data).map_err(|_| INVALID)?;
                size += bytes.len();
                if size > 16 * 1024 * 1024 {
                    return Err(INVALID.into());
                }
                images.push(Image::from_bytes(bytes, img.name, img.question, label)?);
            }
            offer.images = images.iter().map(Image::metadata).collect();
            ask.images = images;
        }
        Ok(())
    }

    fn image_target(&mut self, stamp: &str) -> Result<(&mut Decision, &mut Vec<Image>)> {
        self.supports("ask_response_images")?;
        let offer = self
            .view
            .decisions
            .iter_mut()
            .find(|d| d.stamp == stamp && !d.blocked && d.kind == "question" && d.fields.is_empty())
            .ok_or("Image target changed")?;
        let Some(Card::Ask(ask)) = self.session.cards.get_mut(&offer.id) else {
            return Err("Question expired".into());
        };
        Ok((offer, &mut ask.images))
    }

    pub(in crate::harness) fn answer_image(
        &mut self,
        stamp: &str,
        question: usize,
        label: Option<String>,
        path: &Path,
    ) -> Result {
        let (offer, images) = self.image_target(stamp)?;
        let q = question
            .checked_sub(1)
            .and_then(|i| offer.questions.get(i))
            .ok_or("Question changed")?;
        let allowed = match label.as_ref() {
            Some(label) => q.options.iter().any(|o| o.label == *label),
            None => q.allow_other,
        };
        if !allowed || images.len() >= 8 {
            return Err("Choose a valid answer and at most eight images".into());
        }
        let image = Image::load(path, question, label)?;
        if images.iter().map(|i| i.bytes.len()).sum::<usize>() + image.bytes.len()
            > 16 * 1024 * 1024
        {
            return Err("Images exceed 16 MiB together".into());
        }
        images.push(image);
        if let Err(e) = save_images(offer, images) {
            images.pop();
            return Err(e);
        }
        offer.images = images.iter().map(Image::metadata).collect();
        Ok(())
    }

    pub(in crate::harness) fn remove_answer_image(&mut self, stamp: &str, id: &str) -> Result {
        let (offer, images) = self.image_target(stamp)?;
        let i = images
            .iter()
            .position(|img| img.id == id)
            .ok_or("Image not found")?;
        let removed = images.remove(i);
        if let Err(e) = save_images(offer, images) {
            images.insert(i, removed);
            return Err(e);
        }
        offer.images = images.iter().map(Image::metadata).collect();
        Ok(())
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

pub(super) fn response(offer: &Decision, ask: &Ask, mut vote: Vote) -> Result<AskResponse> {
    let mut out = AskResponse {
        revision: ask.revision,
        ..Default::default()
    };
    if vote.decline {
        if vote.choice.is_some() || vote.answers.is_some() || vote.fields.is_some() {
            return Err("Decline cannot include answers".into());
        }
        return Ok(out);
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
    if let Some(body) = &ask.body {
        let fields = form::fields(body).map_err(|e| e.to_string())?;
        if !fields.is_empty() && (!ask.human || vote.fields.is_some()) {
            out.fields = Some(
                form::validate_values(&fields, vote.fields.take().unwrap_or_default())
                    .map_err(|e| e.to_string())?,
            );
        }
    }
    if let Some(fields) = vote.fields {
        if !ask.human {
            return Err("This card does not accept form fields".into());
        }
        out.fields = Some(fields);
    }
    if let Some(mut answers) = vote.answers {
        check_answers(&offer.questions, &answers)?;
        for image in &ask.images {
            let a = &mut answers[image.question - 1];
            let q = &offer.questions[image.question - 1];
            // Like comments, pictures stay available if the user switches back.
            // Only encode attachments belonging to the final active answers.
            let target = match &image.label {
                Some(label) if a.selected.contains(label) => {
                    a.comment_images.entry(label.clone()).or_default()
                }
                None if q.allow_other && (q.multi_select || a.selected.is_empty()) => {
                    &mut a.other_images
                }
                _ => continue,
            };
            target.push((image.mime.clone(), STANDARD.encode(&image.bytes)));
        }
        out.answers = Some(answers);
    } else if !offer.questions.is_empty() && out.fields.is_none() {
        return Err("Missing answers".into());
    }
    if out.is_declined() {
        return Err("Submit answers or decline explicitly".into());
    }
    Ok(out)
}
