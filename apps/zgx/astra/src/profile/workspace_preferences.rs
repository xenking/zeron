use super::*;
use serde_json::Value;

impl Store {
    pub(crate) fn workspace_file(&self) -> PathBuf {
        self.0.join("workspace.json")
    }

    pub(crate) fn workspace_preferences(&self) -> Result<Option<Value>> {
        let path = self.workspace_file();
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            meta => {
                let meta = meta?;
                ensure!(
                    meta.is_file() && meta.nlink() == 1 && meta.len() <= 16 * 1024,
                    "Invalid workspace file"
                );
            }
        }
        let file = open_private(&path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.nlink() == 1 && meta.len() <= 16 * 1024,
            "Invalid workspace file"
        );
        Ok(Some(serde_json::from_reader(file.take(16 * 1024 + 1))?))
    }

    pub(crate) fn save_preferences(&self, expected: Option<&Value>, next: &Value) -> Result<()> {
        let dir = File::open(&self.0)?;
        dir.try_lock()?;
        let result = (|| -> Result<()> {
            let current = self.workspace_preferences()?;
            if current.as_ref() == Some(next) {
                return Ok(());
            }
            ensure!(
                current.as_ref() == expected,
                "A different window updated workspace.json"
            );
            let mut tmp = tempfile::NamedTempFile::new_in(&self.0)?;
            serde_json::to_writer_pretty(&mut tmp, next)?;
            tmp.write_all(b"\n")?;
            tmp.as_file().sync_all()?;
            tmp.persist(self.workspace_file())?;
            Ok(())
        })();
        dir.unlock()?;
        result
    }
}
