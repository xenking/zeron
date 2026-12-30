//! Feedback files never travel as paths or as separate requests. The human
//! editor owns them until the exact local conversation confirms delivery.
use super::*;
use crate::harness::ReplyFile;
use base64::{Engine, engine::general_purpose::STANDARD};

const CHANGED: &str = "This OpenRig recipient changed. Reopen the message.";

impl ReplyFile {
    pub(crate) fn rig_packets(files: &[Self]) -> Result<Vec<Value>, String> {
        files
            .iter()
            .map(|f| {
                if f.bytes.is_empty() {
                    return Err("Cannot attach an empty file.".into());
                }
                Ok(json!({"name":f.name, "mime":f.mime(true)?, "data":STANDARD.encode(&f.bytes)}))
            })
            .collect()
    }
}

impl Desktop {
    pub(super) fn can_attach_rig(&self, key: &str) -> bool {
        let owner = self.tab().token();
        if self.mail_visible() {
            return !self.rig_mail.busy() && self.rig_mail.owns_attachment(&owner, None, key);
        }
        let view = self.rig.view();
        !view.busy
            && self.rig_origin.as_deref() == Some(owner.as_str())
            && view.prompt.as_ref().and_then(|p| p.attach.as_deref()) == Some(key)
    }

    pub(super) fn keep_rig_files(&self, key: &str) -> bool {
        // Mail pages are replaced on refresh. Their drafts are scoped to the
        // tab, item, revision and recipient binding, even while off screen.
        key.starts_with(&format!("rig-mail-{}-", self.tab().token()))
            || self
                .rig
                .view()
                .prompt
                .as_ref()
                .and_then(|p| p.attach.as_deref())
                == Some(key)
    }

    pub(super) fn clear_rig_prompt_files(&mut self) {
        if let Some(key) = self
            .rig
            .view()
            .prompt
            .as_ref()
            .and_then(|p| p.attach.as_deref())
        {
            self.tabs[self.active].replies.clear_key("rig", key);
        }
    }

    pub(super) fn confirm_rig(&mut self, id: &str, text: &str) -> Result<(), String> {
        if !text.contains("[#draft-") {
            self.rig.confirm(id, text);
            return Ok(());
        }
        let key = self
            .rig
            .view()
            .prompt
            .as_ref()
            .filter(|p| p.id == id)
            .and_then(|p| p.attach.as_deref())
            .filter(|key| self.can_attach_rig(key))
            .ok_or(CHANGED)?;
        let (text, files) = self.tab().replies.take_rig(key, text)?;
        if text.encode_utf16().count() > 4000 {
            return Err("Limit 4000 characters.".into());
        }
        self.rig.confirm_with_files(id, &text, files);
        Ok(())
    }

    pub(super) fn rig_mail_action(&mut self, arg: &Value) -> Result<(), String> {
        let text = arg["text"].as_str().unwrap_or_default();
        let Some(key) = arg["reply_key"].as_str() else {
            if text.contains("[#draft-") {
                return Err(CHANGED.into());
            }
            return self.rig_mail.act(&self.studio, arg);
        };
        let id = arg["id"].as_str().ok_or(CHANGED)?;
        if arg["action"] != "ask"
            || !self.mail_visible()
            || !self
                .rig_mail
                .owns_attachment(&self.tab().token(), Some(id), key)
        {
            return Err(CHANGED.into());
        }
        let (text, files) = self.tab().replies.take_rig(key, text)?;
        let mut request = arg.clone();
        request["text"] = json!(text);
        self.rig_mail.act_with_files(&self.studio, &request, files)
    }
}
