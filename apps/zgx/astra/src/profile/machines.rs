//! User-approved destinations live separately from provisioned credentials and seat routes.
use super::*;

const LIMIT: u64 = 256 * 1024;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Machines {
    pub default_host: Option<String>,
    pub profiles: Vec<Remote>,
}

// An allowlist, so a paired credential, managed host, or private socket can never leak here.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Remote {
    Ssh {
        alias: String,
    },
    Iroh {
        name: String,
        target: String,
        relay_urls: Vec<String>,
    },
}

impl Remote {
    pub fn host(&self) -> Host {
        let (name, profile) = match self {
            Self::Ssh { alias } => (
                format!("SSH · {alias}"),
                Profile::Ssh {
                    alias: alias.clone(),
                },
            ),
            Self::Iroh {
                name,
                target,
                relay_urls,
            } => (
                name.clone(),
                Profile::Iroh {
                    target: target.clone(),
                    relay_urls: relay_urls.clone(),
                },
            ),
        };
        Host {
            name,
            profile,
            self_host_id: None,
        }
    }
}

impl Machines {
    fn validate(&self) -> Result<()> {
        for remote in &self.profiles {
            let h = remote.host();
            ensure!(
                !h.name.trim().is_empty() && !h.name.chars().any(char::is_control),
                "Invalid host name"
            );
            h.profile.validate_remote().map_err(anyhow::Error::msg)?;
        }
        Ok(())
    }

    pub fn index(&self, key: &str) -> Option<usize> {
        self.profiles.iter().position(|r| r.host().key() == key)
    }
}

impl Store {
    pub(super) fn machines(&self) -> Result<Machines> {
        let path = self.0.join("machines.json");
        if !path.try_exists()? {
            return Ok(Machines::default());
        }
        let file = open_private(&path)?;
        ensure!(file.metadata()?.len() <= LIMIT, "Machine list too large");
        let machines: Machines = serde_json::from_reader(file.take(LIMIT))?;
        machines.validate()?;
        Ok(machines)
    }

    pub fn save_machines(&self, before: &Machines, after: &Machines) -> Result<()> {
        after.validate()?;
        let bytes = serde_json::to_vec(after)?;
        ensure!(bytes.len() as u64 <= LIMIT, "Machine list too large");
        let dir = File::open(&self.0)?;
        dir.try_lock()?;
        let result = (|| {
            ensure!(
                self.machines()? == *before,
                "Machine list changed in another window. Reopen to refresh."
            );
            let mut tmp = tempfile::NamedTempFile::new_in(&self.0)?;
            tmp.write_all(&bytes)?;
            tmp.as_file().sync_all()?;
            tmp.persist(self.0.join("machines.json"))?;
            Ok(())
        })();
        dir.unlock()?;
        result
    }
}
