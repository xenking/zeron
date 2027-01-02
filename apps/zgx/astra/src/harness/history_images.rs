//! History metadata is cheap to project. Only visible thumbnails request bytes.
use super::*;
use crate::workspace::{MAX_IMAGE, image_type};
use base64::{Engine, engine::general_purpose::STANDARD};
use sdk::transcript::is_session_image_id as valid_id;
use sdk::{RenderedImageAnchor as Anchor, RenderedImageSource as Source};
use sha2::{Digest, Sha256};

#[cfg(test)]
#[path = "history_image_tests.rs"]
mod tests;

#[derive(Clone, Serialize)]
pub(crate) struct Image {
    pub src: String,
    name: String,
    ordinal: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    tool: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    video: bool,
    #[serde(skip)]
    media: String,
    #[serde(skip)]
    payload: Arc<str>,
}

fn handle(key: &str) -> String {
    format!("jcode:{:x}", Sha256::digest(key.as_bytes()))
}

// Live bytes and paged lazy handles identify the same attachment. The server
// identifier is used for matching only, never as the public image source.
fn push(group: &mut Vec<Image>, image: sdk::RenderedImage) {
    let video = image.media_type.starts_with("video/");
    let tool = matches!(image.source, Source::ToolResult { .. });
    if video && !matches!(image.source, Source::UserInput)
        || !video && !image.media_type.starts_with("image/")
        || image.data.is_empty()
    {
        return;
    }
    let lazy = image.data.strip_prefix("jcode-lazy:");
    let reference = image.session_image.as_ref();
    if lazy.is_some_and(|id| id.starts_with("img_") && !valid_id(id))
        || reference.is_some_and(|r| {
            !valid_id(&r.image_id)
                || lazy.is_some_and(|id| id.starts_with("img_") && id != r.image_id)
        })
    {
        return;
    }
    let key = reference
        .map(|r| r.image_id.as_str())
        .or_else(|| lazy.filter(|id| valid_id(id)));
    let src = handle(key.unwrap_or(&image.data));
    if key.is_some() && group.iter().any(|i| i.src == src) {
        return;
    }
    let ordinal = reference
        .map(|r| r.ordinal)
        .filter(|&n| n != 0)
        .unwrap_or_else(|| group.iter().filter(|i| i.video == video).count() + 1);
    // Jcode can label tool results with an absolute file path and a trailing ID.
    let name = image
        .label
        .as_deref()
        .and_then(|s| s.split("[#img_").next()?.trim().rsplit(['/', '\\']).next())
        .filter(|s| !s.is_empty() && !s.contains("img_") && !s.chars().any(char::is_control))
        .map(|s| s.chars().take(96).collect())
        .unwrap_or_else(|| format!("{} {ordinal}", if video { "Video" } else { "Image" }));
    group.push(Image {
        src,
        name,
        ordinal,
        tool,
        video,
        media: image.media_type,
        payload: if video {
            Arc::from("")
        } else {
            image.data.into()
        },
    });
}

// Never trust typed image markers as an authority to fetch data. Only rewrite
// markers against the images that Jcode associated with this exact message.
pub(super) fn labels(text: &mut String, images: &[Image]) {
    if !text.contains("[#img_") && (images.is_empty() || !text.contains("image ")) {
        return;
    }
    let mut out = String::with_capacity(text.len());
    for part in text.split_inclusive(']') {
        let Some((head, token)) = part.strip_suffix(']').and_then(|s| s.rsplit_once('[')) else {
            out.push_str(part);
            continue;
        };
        let matched = if let Some(id) = token.strip_prefix('#').filter(|id| valid_id(id)) {
            let src = handle(id);
            images.iter().find(|i| i.src == src)
        } else if let Some(index) = token
            .trim_start_matches('#')
            .strip_prefix("image ")
            .and_then(|n| n.parse::<usize>().ok()?.checked_sub(1))
            .filter(|&i| i < images.len())
        {
            images.iter().filter(|i| !i.video).nth(index)
        } else {
            out.push_str(part);
            continue;
        };
        out.push_str(head);
        if let Some(image) = matched {
            out.push_str(&format!("[#image {}]", image.ordinal));
        } else {
            out.push_str("[Image]");
        }
    }
    *text = out;
}

// A refresh can include the server's appended markers even though the live
// prompt omitted them. The durable attachment IDs still have to match.
pub(super) fn same_prompt(a: &Row, b: &Row) -> bool {
    if b.images
        .iter()
        .any(|i| i.payload.starts_with("jcode-lazy:img_"))
    {
        a.images.iter().filter(|i| !i.video).map(|i| &i.src).eq(b
            .images
            .iter()
            .filter(|i| !i.video)
            .map(|i| &i.src))
    } else {
        a.text == b.text
    }
}

// A peer or a forwarded message may be visible before its image receipt.
pub(super) fn visible<S: serde::Serializer>(
    text: &str,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    if !text.contains("[#img_") {
        return serializer.serialize_str(text);
    }
    let mut text = text.to_owned();
    labels(&mut text, &[]);
    serializer.serialize_str(&text)
}

pub(super) fn standalone(images: Vec<Image>, live: bool) -> Row {
    Row::from(crate::harness::RowData {
        id: format!("inline:{}", images[0].src),
        role: "assistant".into(),
        images,
        live,
        ..Default::default()
    })
}

pub(super) fn by_row(
    messages: &[sdk::HistoryMessage],
    images: Vec<sdk::RenderedImage>,
) -> (Vec<Vec<Image>>, HashMap<usize, Vec<Image>>) {
    let mut attached = vec![Vec::new(); messages.len()];
    let mut boundaries = HashMap::new();
    if images.is_empty() {
        return (attached, boundaries);
    }
    let users: Vec<_> = messages
        .iter()
        .enumerate()
        .filter_map(|(i, m)| (m.role == "user").then_some(i))
        .collect();
    for image in images {
        if hidden(&image.source) {
            continue;
        }
        let index = match (&image.source, &image.anchor) {
            (Source::UserInput, Some(Anchor::UserPrompt { ordinal })) => {
                let Some(&index) = users.get(*ordinal) else {
                    continue;
                };
                Some(index)
            }
            (Source::ToolResult { .. }, Some(Anchor::ToolCall { id })) => messages
                .iter()
                .position(|m| m.tool.as_ref().is_some_and(|t| t.id == *id)),
            (Source::ToolResult { .. } | Source::Other { .. }, None) => None,
            _ => continue,
        };
        if let Some(index) = index {
            let row = &messages[index];
            if row.memory.is_none()
                && !row
                    .tool
                    .as_ref()
                    .is_some_and(|t| t.name.eq_ignore_ascii_case("memory"))
            {
                push(&mut attached[index], image);
            }
        } else {
            // A page can start just after the producing tool, or omit the tool.
            // Boundaries count original messages, before deduplication or filtering.
            let index = image.history_message_index.unwrap_or(messages.len());
            if index <= messages.len() {
                push(boundaries.entry(index).or_default(), image);
            }
        }
    }
    (attached, boundaries)
}

fn hidden(source: &Source) -> bool {
    match source {
        Source::ToolResult { tool_name } => tool_name.eq_ignore_ascii_case("memory"),
        Source::Other { role } => role != "assistant",
        Source::UserInput => false,
    }
}

// A receipt can precede MessageAccepted. Remember only the wire prompt's
// fingerprint and attachment count, not another copy of the submitted bytes.
#[derive(Clone)]
pub(super) struct Pending {
    prompt: [u8; 32],
    count: usize,
    receipt: Vec<Image>,
}

impl Pending {
    pub(super) fn new(prompt: &api::QueuedPrompt) -> Option<Box<Self>> {
        let count = prompt
            .images
            .iter()
            .filter(|(ty, _)| ty.starts_with("image/"))
            .count();
        (count > 0 || prompt.content.contains("[#img_")).then(|| {
            Box::new(Self {
                prompt: Sha256::digest(&prompt.content).into(),
                count,
                receipt: Vec::new(),
            })
        })
    }

    pub(super) fn attach(self: Box<Self>, row: &mut Row) {
        if self.receipt.is_empty() {
            row.pending_images = Some(self);
        } else {
            labels(&mut row.text, &self.receipt);
            row.images = self.receipt;
        }
    }
}

impl Worker {
    pub(super) fn user_images(
        &mut self,
        original: &str,
        content: &str,
        ids: Vec<String>,
        ordinals: &[usize],
    ) {
        if !sdk::transcript::valid_user_images(&ids, ordinals) {
            return;
        }
        let prompt: [u8; 32] = Sha256::digest(original).into();
        let matches = |p: &Pending| p.prompt == prompt && (p.count == 0 || p.count == ids.len());
        let mut images = Vec::with_capacity(ids.len());
        for (i, id) in ids.iter().enumerate() {
            let ordinal = ordinals.get(i).copied().filter(|&n| n > 0).unwrap_or(i + 1);
            let src = handle(id);
            if self
                .view
                .rows
                .iter()
                .any(|row| row.images.iter().any(|img| img.src == src))
            {
                return;
            }
            images.push(Image {
                src,
                name: format!("Image {ordinal}"),
                ordinal,
                tool: false,
                video: false,
                media: String::new(),
                payload: format!("jcode-lazy:{id}").into(),
            });
        }
        // An accepted submission or in-flight send carries the prompt digest.
        // Older text-only messages with the same caption must not shadow it.
        let row = if let Some(row) = self
            .view
            .rows
            .iter_mut()
            .find(|row| row.pending_images.as_deref().is_some_and(matches))
        {
            row
        } else if let Some(pending) = self
            .session
            .sending
            .as_mut()
            .and_then(|s| s.images.as_deref_mut())
            .filter(|p| matches(p))
        {
            if pending.receipt.is_empty() {
                pending.receipt = images;
            }
            return;
        } else {
            // Peer and queued receipts follow their input, before the next
            // response. Leave ambiguous matches to anchored history.
            let mut candidates = self
                .view
                .rows
                .iter_mut()
                .rev()
                .take_while(|r| r.live && sdk::transcript::is_human(&r.role))
                .filter(|r| {
                    r.images.is_empty()
                        && r.pending_images.is_none()
                        && (r.text == original || r.text == content)
                });
            let Some(row) = candidates.next() else {
                if original.trim().is_empty() {
                    self.append("user", String::new());
                    self.view.rows.last_mut().unwrap().images = images;
                }
                return;
            };
            if candidates.next().is_some() {
                return;
            }
            row
        };
        row.pending_images = None;
        if row.text == original && original.contains("[#img_") {
            row.text = content.to_owned();
        }
        labels(&mut row.text, &images);
        row.images = images;
    }

    pub(super) fn side_images(&mut self, images: Vec<sdk::RenderedImage>) {
        let mut standalone_images = Vec::new();
        for image in images {
            if hidden(&image.source) {
                continue;
            }
            match (&image.source, &image.anchor) {
                (Source::ToolResult { .. }, Some(Anchor::ToolCall { id })) if !id.is_empty() => {
                    let row = match self
                        .view
                        .rows
                        .iter()
                        .rposition(|r| r.trace_call_id() == Some(id))
                    {
                        Some(i) => &mut self.view.rows[i],
                        None => self.tool(id.clone()),
                    };
                    if row.detail["memory"].is_null()
                        && row.detail["hidden"] != true
                        && ![&row.detail["name"], &row.detail["tool"]["name"]]
                            .iter()
                            .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("memory")))
                    {
                        push(&mut row.images, image);
                    }
                }
                (Source::ToolResult { .. } | Source::Other { .. }, None) => {
                    push(&mut standalone_images, image)
                }
                _ => {}
            }
        }
        if !standalone_images.is_empty() {
            let row = standalone(standalone_images, true);
            if !self.view.rows.iter().any(|r| r.id == row.id) {
                self.view.rows.push(row);
            }
        }
    }
}

impl Image {
    pub(crate) fn preview(
        &self,
        client: &JcodeClient,
        session: &str,
    ) -> Option<Arc<zgx::image::ImageData>> {
        const LIMIT: usize = MAX_IMAGE.div_ceil(3) * 4;
        let mut media = self.media.clone();
        if self.video {
            return None;
        }
        let mut body = String::new();
        if let Some(key) = self.payload.strip_prefix("jcode-lazy:") {
            // Check the declared size before accumulating chunks, and require
            // the same session, object and total on every SDK response.
            let mut expected = None;
            loop {
                let offset = body.len();
                let session_image = key.starts_with("img_");
                let request = if session_image {
                    ApiRequest::GetSessionImage {
                        session_id: session.into(),
                        image_id: key.into(),
                        offset,
                    }
                } else {
                    ApiRequest::GetHistoryImageChunk {
                        session_id: session.into(),
                        key: key.into(),
                        offset,
                    }
                };
                let (total, data) = match client.request(request).ok()?.event {
                    ApiEvent::SessionImage {
                        session_id,
                        image_id,
                        media_type,
                        offset: at,
                        total,
                        data,
                    } if session_image
                        && session_id == session
                        && image_id == key
                        && (media.is_empty() || media_type == media)
                        && matches!(
                            media_type.as_str(),
                            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
                        )
                        && at == offset =>
                    {
                        media = media_type;
                        (total, data)
                    }
                    ApiEvent::HistoryImageChunk {
                        session_id,
                        key: actual,
                        offset: at,
                        total,
                        data,
                    } if !session_image
                        && session_id == session
                        && actual == key
                        && at == offset =>
                    {
                        (total, data)
                    }
                    _ => return None,
                };
                if total > LIMIT
                    || expected.get_or_insert(total) != &total
                    || data.is_empty()
                    || offset + data.len() > total
                {
                    return None;
                }
                body.push_str(&data);
                if body.len() == total {
                    break;
                }
            }
        } else if self.payload.len() <= LIMIT {
            body.push_str(&self.payload);
        } else {
            return None;
        }
        let bytes = STANDARD.decode(&body).ok()?;
        if bytes.len() > MAX_IMAGE || image_type(&bytes)? != media {
            return None;
        }
        zgx_gpu::assets::decode_image_kept(bytes.into()).ok()
    }
}
