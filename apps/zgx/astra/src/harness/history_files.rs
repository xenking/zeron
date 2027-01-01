//! The renderer receives only display names and row-scoped handles. The SDK
//! resolves each request against the stored message in the attached session.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq)]
enum Source {
    File(usize),
    Reply(String),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct File {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub src: String,
    pub kind: &'static str,
    name: String,
    ordinal: usize,
    #[serde(skip)]
    source: Source,
}

impl File {
    pub(crate) fn read(&self, client: &JcodeClient, session: &str, row: &str) -> Option<Vec<u8>> {
        let source = match &self.source {
            Source::File(n) => sdk::HistoryAttachment::File(*n),
            Source::Reply(uri) => sdk::HistoryAttachment::Reply(uri),
        };
        client.get_history_attachment(session, row, source).ok()
    }
}

#[derive(Default)]
pub(super) struct Files {
    parts: Vec<File>,
    stored_count: usize,
    inline: bool,
}

impl Files {
    pub(super) fn pending(attachments: &[api::Attachment]) -> Self {
        let mut files = Self::default();
        for item in attachments {
            if let api::Attachment::File { name, mime, .. } = item {
                files.stored(name, mime, false);
            }
        }
        files
    }

    pub(super) fn for_role(role: &str) -> Self {
        Self {
            inline: role != "tool",
            ..Self::default()
        }
    }
    fn add(&mut self, source: Source, name: &str, picture: bool) {
        let name = name
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
            .take(255)
            .collect::<String>();
        self.parts.push(File {
            src: String::new(),
            ordinal: self.parts.len() + 1,
            name: if name.trim().is_empty() {
                "File".into()
            } else {
                name
            },
            kind: if picture { "image" } else { "file" },
            source,
        });
    }

    pub(super) fn stored(&mut self, name: &str, mime: &str, has_path: bool) {
        self.stored_count += 1;
        // Older senders also recorded the image in the file list. Its bytes
        // live in the image stream, but the SDK still counts this file slot.
        if !has_path && mime.starts_with("image/") {
            return;
        }
        self.add(
            Source::File(self.stored_count),
            name,
            matches!(
                mime,
                "image/jpeg" | "image/png" | "image/webp" | "image/gif"
            ),
        );
    }

    pub(super) fn reply(&mut self, name: &str, uri: &str) -> Option<usize> {
        if let Some(f) = self
            .parts
            .iter()
            .find(|f| matches!(&f.source, Source::Reply(u) if u == uri))
        {
            return self.inline.then_some(f.ordinal);
        }
        if self.parts.len() >= 32 {
            return None;
        }
        let ext = uri.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        self.add(
            Source::Reply(uri.into()),
            name,
            matches!(
                ext.as_deref(),
                Some("png" | "jpg" | "jpeg" | "gif" | "webp")
            ),
        );
        self.inline.then_some(self.parts.len())
    }

    pub(super) fn project(mut self, detail: &mut Value, owner: Option<&str>) -> Vec<File> {
        if let Some(row) = owner.filter(|id| !id.is_empty() && id.len() <= 1024) {
            for file in &mut self.parts {
                let key = format!("{row:?}/{:?}", file.source);
                file.src = format!("attachment:{:x}", Sha256::digest(key.as_bytes()));
            }
        }
        if !self.parts.is_empty() {
            detail["files"] = json!(self.parts);
        }
        self.parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_files_show_their_names_while_waiting_for_a_stored_row_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("50%.txt");
        std::fs::write(&path, b"Private text").unwrap();
        let sent = super::super::replay_tests::exercise(|worker| {
            worker
                .submit(
                    "See [#file 1]".into(),
                    "send",
                    None,
                    vec![path],
                    None,
                    vec![],
                    vec![],
                    Default::default(),
                )
                .unwrap();
            assert!(worker.view.rows.is_empty());
            worker.accepted();
            let row = &worker.view.rows[0];
            assert_eq!(row.text, "See [#file 1]");
            assert_eq!(
                row.detail["files"],
                json!([{"name":"50%.txt","ordinal":1,"kind":"file"}])
            );
            assert!(
                !json!(row)
                    .to_string()
                    .contains(dir.path().to_str().unwrap())
            );
        });
        assert_eq!(
            sent.iter()
                .filter(|event| event["req"] == "send_message")
                .count(),
            1
        );
    }

    #[test]
    fn legacy_image_metadata_does_not_duplicate_the_picture_or_shift_file_reads() {
        let mut files = Files::for_role("user");
        files.stored("photo.png", "image/png", false);
        files.stored("Café.txt", "text/plain", false);
        files.stored("Café.txt", "text/plain", true);
        files.stored("other.png", "image/png", true);
        let mut detail = json!({});
        let items = files.project(&mut detail, Some("row"));
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].ordinal, 1);
        assert_eq!(items[0].name, "Café.txt");
        assert_eq!(items[0].source, Source::File(2));
        assert_eq!(items[1].source, Source::File(3));
        assert_ne!(items[0].src, items[1].src);
        assert_eq!(items[2].kind, "image");
        assert_eq!(items[2].source, Source::File(4));
        assert!(!detail.to_string().contains("photo.png"));
    }

    #[test]
    fn repeated_answer_files_share_a_handle_only_within_the_attached_row() {
        let uri = "session-file://4tMQKpxWI8vjCMYjY81LEoQkBFqhUHpu.png";
        let project = |owner| {
            let mut files = Files::for_role("system");
            for _ in 0..2 {
                assert_eq!(files.reply("test.png", uri), Some(1));
            }
            let mut detail = json!({});
            files.project(&mut detail, owner);
            assert_eq!(detail["files"].as_array().unwrap().len(), 1);
            assert!(!detail.to_string().contains(uri));
            detail["files"][0]["src"].clone()
        };
        assert!(project(None).is_null());
        assert!(project(Some("")).is_null());
        assert_ne!(project(Some("a")), project(Some("b")));
    }
}
