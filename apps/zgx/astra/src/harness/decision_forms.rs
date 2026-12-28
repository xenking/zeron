use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use jcode_applet_types::{
    NodeKind,
    form::{self, FieldKind},
};
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt};

// Project native fields only. The client never installs callbacks, executes
// provider code or fetches form assets.
pub(super) fn project(view: &jcode_applet_types::View) -> Result<(String, Vec<Value>)> {
    fn descriptions(
        node: &jcode_applet_types::View,
        lines: &mut Vec<String>,
        left: &mut usize,
    ) -> Result {
        *left = left.checked_sub(1).ok_or("Ask form is too large")?;
        match &node.kind {
            NodeKind::Text { text, .. }
            | NodeKind::Markdown { text }
            | NodeKind::Code { text, .. } => {
                lines.push(text.clone());
            }
            _ => {}
        }
        for child in node.children() {
            descriptions(child, lines, left)?;
        }
        Ok(())
    }
    let mut text = Vec::new();
    let mut left = 512;
    descriptions(view, &mut text, &mut left)?;
    let fields = form::fields(view).map_err(|e| e.to_string())?;
    let fields = fields
        .into_iter()
        .map(|field| {
            let mut value = json!(field.props);
            value["id"] = json!(field.id);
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
    Ok((text.join("\n"), fields))
}

pub(super) struct Image {
    id: String,
    question: usize,
    label: Option<String>,
    mime: String,
    bytes: Vec<u8>,
    name: String,
}

impl Image {
    fn load(path: &Path, question: usize, label: Option<String>) -> Result<Self> {
        const LIMIT: u64 = 8 * 1024 * 1024;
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
        if bytes.len() as u64 > LIMIT {
            return Err("Image exceeds 8 MiB".into());
        }
        let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            "image/jpeg"
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            "image/webp"
        } else {
            return Err("Choose a PNG, JPEG or WebP image".into());
        };
        Ok(Self {
            id: Uuid::new_v4().to_string(),
            question,
            label,
            mime: mime.into(),
            bytes,
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        })
    }

    fn metadata(&self) -> Value {
        json!({"id":self.id, "question":self.question, "label":self.label, "name":self.name, "size":self.bytes.len()})
    }
}

impl Worker {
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
        offer.images.push(image.metadata());
        images.push(image);
        Ok(())
    }

    pub(in crate::harness) fn remove_answer_image(&mut self, stamp: &str, id: &str) -> Result {
        let (offer, images) = self.image_target(stamp)?;
        images.retain(|img| img.id != id);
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
            let data = (image.mime.clone(), STANDARD.encode(&image.bytes));
            if let Some(label) = &image.label {
                if !a.selected.contains(label) {
                    return Err(
                        "Select the answer for each attached image or remove the image".into(),
                    );
                }
                a.comment_images
                    .entry(label.clone())
                    .or_default()
                    .push(data);
            } else {
                if !offer.questions[image.question - 1].multi_select && !a.selected.is_empty() {
                    return Err("Choose Other to send this attached image".into());
                }
                a.other_images.push(data);
            }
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
