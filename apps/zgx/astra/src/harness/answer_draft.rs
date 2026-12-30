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
const IMAGE_LIMIT: u64 = 23 * 1024 * 1024;
const ERROR: &str = "Could not save the local answer draft";
type Inputs = BTreeMap<String, Value>;

#[derive(Clone)]
pub(crate) struct Draft(Arc<Mutex<Pending>>);

struct Pending {
    file: PathBuf,
    signature: String,
    values: Inputs,
    save_after: Option<Instant>,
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
    fn save(&mut self) -> Result {
        if self.save_after.is_some() && !self.retired {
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
            pending.save_after = Some(Instant::now() + Duration::from_millis(200));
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
            Some("text" | "number" | "multiline") => text(),
            _ => false,
        };
    }
    let question = |s: &str| index(s).and_then(|i| d.questions.get(i));
    if let Some(q) = key.strip_prefix('s').and_then(question) {
        return multiple(q.options.len(), !q.multi_select);
    }
    if let Some(q) = key.strip_prefix('o').and_then(question) {
        return q.allow_other && text();
    }
    if let Some((q, option)) = key.strip_prefix('n').and_then(|s| s.split_once('-')) {
        return question(q)
            .and_then(|q| q.options.get(index(option)?))
            .is_some()
            && text();
    }
    false
}
