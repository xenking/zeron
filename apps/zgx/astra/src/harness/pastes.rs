//! Match pasted attachments by their immutable anchor, never by text or array offset.
use super::*;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Paste {
    pub anchor: u32,
    pub text: String,
}

fn marker(anchor: u32) -> String {
    format!("[#paste {anchor}]")
}

// Replace only markers in the original source. A marker inside a pasted code
// example is literal, even when another paste happens to use the same ID.
pub(super) fn expand(source: &str, pastes: &[Paste]) -> String {
    let mut tokens: Vec<_> = pastes
        .iter()
        .filter_map(|paste| {
            let token = marker(paste.anchor);
            source
                .find(&token)
                .map(|pos| (pos, token.len(), &paste.text))
        })
        .collect();
    tokens.sort_by_key(|r| r.0);
    let mut start = 0;
    let mut text = String::new();
    for (pos, len, body) in tokens {
        if pos < start {
            continue;
        }
        text.push_str(&source[start..pos]);
        text.push_str(body);
        start = pos + len;
    }
    text.push_str(&source[start..]);
    text
}

pub(super) fn to_wire(text: &str, pastes: Vec<Paste>) -> Result<Vec<api::Attachment>> {
    let mut valid = Vec::new();
    let mut seen = HashSet::new();
    let mut total = 0;
    for paste in pastes {
        if paste.anchor == 0 || !seen.insert(paste.anchor) {
            return Err("Invalid paste anchor".into());
        }
        let token = marker(paste.anchor);
        match text.matches(&token).count() {
            0 => continue,
            1 => (),
            _ => {
                return Err(
                    "A paste marker is duplicated. Expand the paste before copying.".into(),
                );
            }
        }
        total += paste.text.len();
        if total > 8 * 1024 * 1024 || valid.len() >= 128 {
            return Err("Too many pasted blocks or more than 8 MiB of pasted text".into());
        }
        valid.push(api::Attachment::PastedText {
            text: paste.text,
            anchor: Some(paste.anchor),
        });
    }
    Ok(valid)
}

pub(super) fn extract(attachments: &[api::Attachment]) -> Vec<Paste> {
    attachments
        .iter()
        .filter_map(|a| match a {
            api::Attachment::PastedText {
                text,
                anchor: Some(anchor),
            } => Some(Paste {
                anchor: *anchor,
                text: text.clone(),
            }),
            _ => None,
        })
        .collect()
}

pub(super) fn edited(text: &str, attachments: &[api::Attachment]) -> Result<Vec<api::Attachment>> {
    let mut retained: Vec<_> = attachments
        .iter()
        .filter(|a| {
            !matches!(
                a,
                api::Attachment::PastedText {
                    anchor: Some(_),
                    ..
                }
            )
        })
        .cloned()
        .collect();
    retained.extend(to_wire(text, extract(attachments))?);
    Ok(retained)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_pastes_survive_draft_restart_reorder_and_queue_edit() {
        use crate::profile::{Draft, Store};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("draft");
        let mut saved = Draft {
            text: "before [#paste 4] between [#paste 9] end".into(),
            pastes: vec![
                Paste {
                    anchor: 4,
                    text: "Пример [#paste 9]".into(),
                },
                Paste {
                    anchor: 9,
                    text: "🦀\nsecond".into(),
                },
            ],
            ..Draft::default()
        };
        Store::open(path.clone())
            .unwrap()
            .save("one", &mut saved)
            .unwrap();
        let draft = Store::open(path).unwrap().load("one").unwrap();
        let wire = to_wire(&draft.text, draft.pastes.clone()).unwrap();
        assert_eq!(
            expand(&draft.text, &extract(&wire)),
            "before Пример [#paste 9] between 🦀\nsecond end"
        );
        let reordered = "[#paste 9] / [#paste 4]";
        assert_eq!(
            expand(reordered, &extract(&edited(reordered, &wire).unwrap())),
            "🦀\nsecond / Пример [#paste 9]"
        );
        assert_eq!(edited("only [#paste 9]", &wire).unwrap().len(), 1);
        assert!(edited("[#paste 9][#paste 9]", &wire).is_err());
        assert!(edited("removed", &wire).unwrap().is_empty());
    }
}
