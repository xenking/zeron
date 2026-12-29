//! History metadata is cheap to project. Only visible thumbnails request bytes.
use super::*;
use crate::workspace::{MAX_IMAGE, image_type};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};

#[derive(Clone, Serialize)]
pub(crate) struct Image {
    pub src: String,
    name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    video: bool,
    #[serde(skip)]
    media: String,
    #[serde(skip)]
    payload: Arc<str>,
}

pub(super) fn by_row(
    messages: &[sdk::HistoryMessage],
    images: Vec<sdk::RenderedImage>,
) -> Vec<Vec<Image>> {
    use sdk::RenderedImageAnchor::*;
    let mut attached = vec![Vec::new(); messages.len()];
    if images.is_empty() {
        return attached;
    }
    let users: Vec<_> = messages
        .iter()
        .enumerate()
        .filter_map(|(i, m)| (m.role == "user").then_some(i))
        .collect();
    for image in images {
        let index = match image.anchor {
            Some(UserPrompt { ordinal }) => users.get(ordinal).copied(),
            Some(ToolCall { id }) => messages
                .iter()
                .position(|m| m.tool.as_ref().is_some_and(|t| t.id == id)),
            None => None,
        };
        // Never assign an unanchored image to a neighbouring user's message.
        let Some(index) = index else { continue };
        let row = &messages[index];
        if row.memory.is_some()
            || row
                .tool
                .as_ref()
                .is_some_and(|t| t.name.eq_ignore_ascii_case("memory"))
        {
            continue;
        }
        let video = image.media_type.starts_with("video/");
        if (video && row.role != "user") || !(video || image.media_type.starts_with("image/")) {
            continue;
        }
        let group: &mut Vec<Image> = &mut attached[index];
        let name = image
            .label
            .filter(|title| !title.trim().is_empty())
            .map(|title| title.chars().take(96).collect())
            .unwrap_or_else(|| {
                let kind = if video { "Video" } else { "Image" };
                let number = group.iter().filter(|i| i.video == video).count() + 1;
                format!("{kind} {number}")
            });
        let src = format!("jcode:{:x}", Sha256::digest(image.data.as_bytes()));
        group.push(Image {
            src,
            name,
            video,
            media: image.media_type,
            payload: if video {
                Arc::from("")
            } else {
                image.data.into()
            },
        });
    }
    attached
}

impl Image {
    pub(crate) fn preview(
        &self,
        client: &JcodeClient,
        session: &str,
    ) -> Option<Arc<zgx::image::ImageData>> {
        const LIMIT: usize = MAX_IMAGE.div_ceil(3) * 4;
        if !matches!(
            self.media.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        ) {
            return None;
        }
        let mut body = String::new();
        if let Some(key) = self.payload.strip_prefix("jcode-lazy:") {
            // Check the declared size before accumulating chunks, and require
            // the same session, object and total on every SDK response.
            let mut expected = None;
            loop {
                let offset = body.len();
                let request = if key.starts_with("img_") {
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
                    } if session_id == session
                        && image_id == key
                        && media_type == self.media
                        && at == offset =>
                    {
                        (total, data)
                    }
                    ApiEvent::HistoryImageChunk {
                        session_id,
                        key: actual,
                        offset: at,
                        total,
                        data,
                    } if session_id == session && actual == key && at == offset => (total, data),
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
        if bytes.len() > MAX_IMAGE || image_type(&bytes)? != self.media {
            return None;
        }
        zgx_gpu::assets::decode_image_kept(bytes.into()).ok()
    }
}
