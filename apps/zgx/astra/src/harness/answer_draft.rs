//! Only user-entered values, indexed by position in one exact pending question.
//! A draft never carries authority to send, open a file or resume a session.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
};
use tempfile::NamedTempFile;

const TEXT_LIMIT: u64 = 512 * 1024;
// Up to 20 MiB of file data, encoded with base64, plus the target indexes.
const IMAGE_LIMIT: u64 = 27 * 1024 * 1024;
const ERROR: &str = "Could not save the local answer draft";
type Inputs = BTreeMap<String, Value>;

#[derive(Clone)]
pub(crate) struct Draft(Arc<Mutex<Pending>>);

struct Pending {
    file: PathBuf,
    signature: String,
    values: Inputs,
    save_after: Option<Instant>,
    save_by: Option<Instant>,
    retired: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved<T> {
    signature: String,
    data: T,
}

fn read<T: serde::de::DeserializeOwned>(path: &Path, signature: &str, limit: u64) -> Option<T> {
    let file = crate::profile::open_private(path).ok()?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > limit {
        return None;
    }
    let saved = serde_json::from_slice::<Saved<T>>(&bytes).ok()?;
    if saved.signature != signature {
        let _ = fs::remove_file(path);
        return None;
    }
    Some(saved.data)
}

fn write(path: &Path, signature: &str, data: impl Serialize, limit: u64) -> Result {
    let bytes = serde_json::to_vec(&Saved {
        signature: signature.into(),
        data,
    })
    .map_err(|_| ERROR)?;
    if bytes.len() as u64 > limit {
        return Err("Local answer draft is too large".into());
    }
    let dir = path.parent().ok_or(ERROR)?;
    crate::profile::Store::open(dir.into()).map_err(|_| ERROR)?;
    let mut tmp = NamedTempFile::new_in(dir).map_err(|_| ERROR)?;
    tmp.write_all(&bytes).map_err(|_| ERROR)?;
    tmp.as_file().sync_all().map_err(|_| ERROR)?;
    tmp.persist(path).map_err(|_| ERROR)?;
    Ok(())
}

impl Pending {
    fn edited(&mut self, now: Instant) {
        // Further edits may defer an idle save, never the current checkpoint.
        let limit = *self.save_by.get_or_insert(now + Duration::from_millis(500));
        self.save_after = Some(limit.min(now + Duration::from_millis(200)));
    }

    fn save(&mut self) -> Result {
        if self.save_after.is_some() && !self.retired {
            self.save_by = None;
            let result = write(&self.file, &self.signature, &self.values, TEXT_LIMIT);
            self.save_after = result
                .is_err()
                .then(|| Instant::now() + Duration::from_secs(5));
            return result;
        }
        Ok(())
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = self.save();
    }
}

impl Draft {
    pub(super) fn open(
        markers: &input::QueueMarkers,
        host_id: Option<&str>,
        local: bool,
        d: &Decision,
        shape: impl Serialize,
    ) -> Result<Self> {
        crate::profile::Store::open(markers.root.clone()).map_err(|_| ERROR)?;
        let scope = (&markers.host, host_id, local, &d.owner, &d.id);
        let digest = |v: &Value| format!("{:x}", Sha256::digest(v.to_string()));
        let file = markers
            .root
            .join(format!("ask-{}.json", digest(&json!(scope))));
        let mut body = json!([scope, &d.requester, &d.questions, shape]);
        body.sort_all_objects();
        let signature = digest(&body);
        let values = read::<Inputs>(&file, &signature, TEXT_LIMIT)
            .filter(|rows| rows.iter().all(|(key, value)| valid(d, key, value)))
            .unwrap_or_default();
        Ok(Self(Arc::new(Mutex::new(Pending {
            file,
            signature,
            values,
            save_after: None,
            save_by: None,
            retired: false,
        }))))
    }

    pub(crate) fn values(&self) -> Value {
        self.0
            .lock()
            .map_or(Value::Null, |pending| json!(pending.values))
    }

    pub(crate) fn edit(&self, d: &Decision, key: &str, value: &Value) -> Result {
        if !valid(d, key, value) {
            return Err("Answer no longer matches the question".into());
        }
        let mut pending = self.0.lock().map_err(|_| ERROR)?;
        if !pending.retired {
            pending.values.insert(key.into(), value.clone());
            pending.edited(Instant::now());
        }
        Ok(())
    }

    pub(crate) fn flush(&self, force: bool) -> Result {
        let mut pending = self.0.lock().map_err(|_| ERROR)?;
        if force
            || pending
                .save_after
                .is_some_and(|deadline| Instant::now() >= deadline)
        {
            pending.save()?;
        }
        Ok(())
    }

    // Never rewrite large image data while the user types in a text field.
    pub(super) fn images<T: serde::de::DeserializeOwned>(&self) -> Vec<T> {
        let Ok(pending) = self.0.lock() else {
            return Vec::new();
        };
        read(
            &pending.file.with_extension("images"),
            &pending.signature,
            IMAGE_LIMIT,
        )
        .unwrap_or_default()
    }

    pub(super) fn save_images(&self, images: &[impl Serialize]) -> Result {
        let mut pending = self.0.lock().map_err(|_| ERROR)?;
        if pending.retired {
            return Err("Question expired".into());
        }
        pending.save()?;
        let file = pending.file.with_extension("images");
        let signature = pending.signature.clone();
        // Images are edited on the session worker. Do not hold up the UI
        // reading the text draft while the worker writes the attachment.
        drop(pending);
        if images.is_empty() {
            if let Err(e) = fs::remove_file(file)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(ERROR.into());
            }
            return Ok(());
        }
        write(&file, &signature, images, IMAGE_LIMIT)
    }

    pub(super) fn retire(&self) {
        if let Ok(mut pending) = self.0.lock() {
            pending.retired = true;
            pending.values.clear();
            let _ = fs::remove_file(&pending.file);
            let _ = fs::remove_file(pending.file.with_extension("images"));
        }
    }
}

// Native commands and restored drafts must enforce the same exclusions as
// feedback_voice.luau. The build checks the shared data file is a literal list.
pub(crate) fn sensitive(labels: &[&str]) -> bool {
    let key = labels.join(" ").to_lowercase();
    if [
        "password",
        "passcode",
        "passphrase",
        "secret",
        "private key",
        "api key",
        "api_key",
        "api-key",
        "apikey",
        "credential",
        "access token",
        "access_token",
        "authorization",
    ]
    .iter()
    .any(|term| key.contains(term))
    {
        return true;
    }
    if key.contains("token") {
        let words = key
            .replace('_', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        return !words
            .replace("max tokens", "")
            .replace("token count", "")
            .trim()
            .is_empty();
    }
    if key.is_ascii() {
        return false;
    }
    let normalized = key.replace('\u{451}', "\u{435}");
    let words = normalized
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let phrase = format!(" {words} ");
    include_str!("../../../ui/screens/chat/sensitive_terms.luau")
        .split('"')
        .skip(1)
        .step_by(2)
        .any(|term| phrase.contains(&format!(" {term} ")))
}

pub(super) fn private_field(field: &Value) -> bool {
    sensitive(&[
        field["id"].as_str().unwrap_or_default(),
        field["label"].as_str().unwrap_or_default(),
        field["placeholder"].as_str().unwrap_or_default(),
    ])
}

pub(super) fn private_question(q: &sdk::AskQuestion, option: Option<&sdk::AskOption>) -> bool {
    sensitive(&[&q.question, q.header.as_deref().unwrap_or_default()])
        || option
            .is_some_and(|o| sensitive(&[&o.label, o.description.as_deref().unwrap_or_default()]))
}

fn valid(d: &Decision, key: &str, value: &Value) -> bool {
    let index = |s: &str| s.parse::<usize>().ok()?.checked_sub(1);
    let text = || {
        value
            .as_str()
            .is_some_and(|s| s.len() <= TEXT_LIMIT as usize)
    };
    let number = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok());
    let multiple = |max: usize, single: bool| {
        value == 0
            || value.as_array().is_some_and(|items| {
                items.len() <= if single { 1 } else { max }
                    && items.iter().enumerate().all(|(i, item)| {
                        number(item).is_some_and(|n| (1..=max).contains(&n))
                            && !items[..i].contains(item)
                    })
            })
    };
    if key == "p" {
        return d.questions.len() > 1
            && number(value).is_some_and(|n| (1..=d.questions.len() + 1).contains(&n));
    }
    if let Some(field) = key
        .strip_prefix('f')
        .and_then(index)
        .and_then(|i| d.fields.get(i))
    {
        let len = field["options"].as_array().map_or(0, Vec::len);
        return match field["kind"].as_str() {
            Some("choice") => number(value).is_some_and(|n| n <= len),
            Some("multiple") => multiple(len, false),
            Some("toggle") => value.is_boolean(),
            Some("text" | "number" | "multiline") => !private_field(field) && text(),
            _ => false,
        };
    }
    let question = |s: &str| index(s).and_then(|i| d.questions.get(i));
    if let Some(q) = key.strip_prefix('s').and_then(question) {
        return multiple(q.options.len(), !q.multi_select);
    }
    if let Some(q) = key.strip_prefix('o').and_then(question) {
        return q.allow_other && !private_question(q, None) && text();
    }
    if let Some((q, option)) = key.strip_prefix('n').and_then(|s| s.split_once('-')) {
        return question(q)
            .and_then(|q| Some((q, q.options.get(index(option)?)?)))
            .is_some_and(|(q, opt)| !private_question(q, Some(opt)))
            && text();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn continuous_answer_edits_checkpoint_only_text_then_restart_the_idle_timer() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("private/answer.json");
        let images = file.with_extension("images");
        let draft = Draft(Arc::new(Mutex::new(Pending {
            file: file.clone(),
            signature: "one".into(),
            values: Inputs::new(),
            save_after: None,
            save_by: None,
            retired: false,
        })));
        draft.save_images(&["picture"]).unwrap();
        let original = fs::metadata(&images).unwrap().ino();
        let start = Instant::now() - Duration::from_millis(500);
        {
            let mut pending = draft.0.lock().unwrap();
            for i in 0..=5 {
                pending.values.insert("o1".into(), json!(i.to_string()));
                pending.edited(start + Duration::from_millis(i * 100));
                let delay = (i * 100 + 200).min(500);
                assert_eq!(
                    pending.save_after,
                    Some(start + Duration::from_millis(delay))
                );
            }
        }
        draft.flush(false).unwrap();
        assert_eq!(read::<Inputs>(&file, "one", TEXT_LIMIT).unwrap()["o1"], "5");
        assert_eq!(fs::metadata(images).unwrap().ino(), original);
        assert_eq!(draft.images::<String>(), ["picture"]);
        let mut pending = draft.0.lock().unwrap();
        let next = Instant::now();
        pending.edited(next);
        assert_eq!(pending.save_after, Some(next + Duration::from_millis(200)));
    }
}
