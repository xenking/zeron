//! Desktop shares numbered image and paste chips. Only carry inline content,
//! in the order in which the chips occur in the prompt.
use super::DraftDoc;
use crate::harness::pastes::Paste;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::io::Cursor;

#[derive(Default)]
pub(super) struct DraftContent {
    pub text: String,
    pub pastes: Vec<Paste>,
    pub images: Vec<Vec<u8>>,
}

// The SDK limits encoded document sizes. Independently bound decompression
// and the number of files written by one explicit restore.
pub(super) struct Budget {
    images: usize,
    pixels: u64,
}

impl Budget {
    pub fn new() -> Self {
        Self {
            images: 64,
            pixels: 32_000_000,
        }
    }

    fn image(&mut self, mime: &str, bytes: &[u8]) -> Option<()> {
        if crate::workspace::image_type(bytes)? != mime {
            return None;
        }
        self.images = self.images.checked_sub(1)?;
        let format = image::ImageFormat::from_mime_type(mime)?;
        let reader = || {
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(8192);
            limits.max_image_height = Some(8192);
            limits.max_alloc = Some(64 << 20);
            let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
            reader.limits(limits);
            reader
        };
        let (w, h) = reader().into_dimensions().ok()?;
        self.pixels = self.pixels.checked_sub(u64::from(w) * u64::from(h))?;
        reader().decode().ok()?;
        Some(())
    }

    pub fn read(&mut self, draft: DraftDoc) -> Option<DraftContent> {
        if draft.model.is_some()
            || draft.reasoning_effort.is_some()
            || draft.text.contains('\0')
            || !draft.text.is_char_boundary(draft.cursor as usize)
            || draft.attachments.len() > 128
        {
            return None;
        }
        let mut out = DraftContent {
            text: draft.text,
            ..Default::default()
        };
        let mut ordered = Vec::new();
        for item in draft.attachments {
            let label = item.label?;
            if label.is_empty() || label.len() > 64 {
                return None;
            }
            let mut hits = out.text.match_indices(&label);
            let (start, _) = hits.next()?;
            if hits.next().is_some() {
                return None;
            }
            ordered.push((start, label, item.media_type, item.data));
        }
        ordered.sort_unstable_by_key(|item| item.0);
        // Replacing paste labels from the right preserves all earlier offsets.
        let mut end = out.text.len();
        for (start, label, mime, data) in ordered.into_iter().rev() {
            if start + label.len() > end {
                return None;
            }
            end = start;
            let bytes = STANDARD.decode(data).ok()?;
            match mime.as_str() {
                "application/x-jcode-pasted-text" => {
                    let text = String::from_utf8(bytes).ok()?;
                    let anchor = label
                        .strip_prefix("[Paste #")?
                        .split_once(',')?
                        .0
                        .parse()
                        .ok()?;
                    let marker = jcode_session_types::paste_marker(anchor);
                    if anchor == 0
                        || text.contains('\0')
                        || out.text.contains(&marker)
                        || label != jcode_session_types::paste_label(anchor, &text)
                    {
                        return None;
                    }
                    out.text.replace_range(start..start + label.len(), &marker);
                    out.pastes.push(Paste { anchor, text });
                }
                "image/png" | "image/jpeg" => {
                    let number: u32 = label
                        .strip_prefix("[#image ")?
                        .strip_suffix(']')?
                        .parse()
                        .ok()?;
                    if number == 0 || label != format!("[#image {number}]") {
                        return None;
                    }
                    self.image(&mime, &bytes)?;
                    out.images.push(bytes);
                }
                _ => return None,
            }
        }
        out.pastes.reverse();
        out.images.reverse();
        Some(out)
    }
}
