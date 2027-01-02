//! Desktop shares numbered image and paste chips. Only carry inline content,
//! in the order in which the chips occur in the prompt.
use super::DraftDoc;
use crate::harness::{DraftRoute, pastes::Paste};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{
    AnimationDecoder, ImageDecoder, ImageFormat,
    codecs::{gif::GifDecoder, webp::WebPDecoder},
};
use std::io::Cursor;

#[derive(Default)]
pub(super) struct DraftContent {
    pub text: String,
    pub route: DraftRoute,
    pub pastes: Vec<Paste>,
    pub images: Vec<Vec<u8>>,
}

// The SDK limits encoded document sizes. Independently bound decompression
// and the number of files written by one explicit restore.
pub(in crate::desktop) struct Budget {
    frames: usize,
    pixels: u64,
}

pub(in crate::desktop) fn malformed_choice(draft: &DraftDoc) -> bool {
    draft.model.as_ref().is_some_and(|s| {
        s.is_empty()
            || s.len() > 512
            || s.trim() != s
            || s.chars().any(char::is_control)
            || s.contains("://")
            || s.contains("..")
            || s.starts_with('/')
    }) || draft.reasoning_effort.as_ref().is_some_and(|s| {
        s.is_empty()
            || s.len() > 32
            || !s
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    })
}

impl Budget {
    pub fn new() -> Self {
        Self {
            frames: 64,
            pixels: 32_000_000,
        }
    }

    pub(in crate::desktop) fn image(&mut self, mime: &str, bytes: &[u8]) -> Option<()> {
        if crate::workspace::image_type(bytes)? != mime {
            return None;
        }
        let format = ImageFormat::from_mime_type(mime)?;
        const DECODE_BYTES: u64 = 64 << 20;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(DECODE_BYTES);
        let reader = || {
            let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
            reader.limits(limits.clone());
            reader
        };
        let (w, h) = reader().into_dimensions().ok()?;
        let pixels = u64::from(w) * u64::from(h);
        let mut charge = || {
            self.frames = self.frames.checked_sub(1)?;
            self.pixels = self.pixels.checked_sub(pixels)?;
            Some(())
        };
        charge()?;
        // Validate every frame under the same snapshot budget. Only the
        // original bytes are staged and sent, including animation and alpha.
        let frames = match format {
            ImageFormat::Gif => {
                let mut gif = GifDecoder::new(Cursor::new(bytes)).ok()?;
                gif.set_limits(limits.clone()).ok()?;
                Some(gif.into_frames())
            }
            ImageFormat::WebP => {
                // The decoder accepts a truncated RIFF if the cut falls
                // exactly between two frames.
                let size = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
                if size as usize != bytes.len() - 8 {
                    return None;
                }
                let webp = WebPDecoder::new(Cursor::new(bytes)).ok()?;
                if webp.has_animation() {
                    // The animation decoder holds a canvas and scratch frames
                    // and does not implement the reader's allocation limit.
                    if pixels > DECODE_BYTES / 16 {
                        return None;
                    }
                    Some(webp.into_frames())
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(mut frames) = frames {
            frames.next()?.ok()?;
            for frame in frames {
                charge()?;
                frame.ok()?;
            }
        } else {
            reader().decode().ok()?;
        }
        Some(())
    }

    pub(super) fn read(&mut self, draft: DraftDoc) -> Option<DraftContent> {
        if draft.text.contains('\0')
            || !draft.text.is_char_boundary(draft.cursor as usize)
            || draft.attachments.len() > 128
        {
            return None;
        }
        // A broken selector must neither lose the text nor send it with a
        // different default. The live catalog is authoritative on connect.
        let malformed = malformed_choice(&draft);
        let mut out = DraftContent {
            text: draft.text,
            route: DraftRoute {
                blocked: malformed,
                model: draft.model.filter(|_| !malformed),
                effort: draft.reasoning_effort.filter(|_| !malformed),
                ..Default::default()
            },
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
        let mut ordinal = ordered
            .iter()
            .filter(|entry| entry.2.starts_with("image/"))
            .count();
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
                "image/png" | "image/jpeg" | "image/gif" | "image/webp" => {
                    let number: u32 = label
                        .strip_prefix("[#image ")?
                        .strip_suffix(']')?
                        .parse()
                        .ok()?;
                    if number == 0 || label != format!("[#image {number}]") {
                        return None;
                    }
                    self.image(&mime, &bytes)?;
                    // Desktop's numbers survive edits, but Harness numbers the
                    // actual images in prompt order, independently of pastes.
                    out.text
                        .replace_range(start..start + label.len(), &format!("[#image {ordinal}]"));
                    ordinal -= 1;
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
