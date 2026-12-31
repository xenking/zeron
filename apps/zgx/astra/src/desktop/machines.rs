use super::*;
use profile::Remote;

impl Desktop {
    pub(super) fn default_host(&self) -> Result<Host, String> {
        match self.machines.default_host.as_ref() {
            Some(key) => self
                .hosts
                .iter()
                .find(|host| &host.key() == key)
                .cloned()
                .ok_or_else(|| {
                    "Default machine is unavailable. Choose a saved machine in Connections.".into()
                }),
            None => Ok(self.hosts[0].clone()),
        }
    }

    pub(super) fn machine_list(&self) -> Vec<Value> {
        let current = self.tab().host.key();
        let saved: std::collections::HashSet<_> = self
            .machines
            .profiles
            .iter()
            .map(|r| r.host().key())
            .collect();
        let in_use: std::collections::HashSet<_> =
            self.tabs.iter().map(|tab| tab.host.key()).collect();
        self.hosts
            .iter()
            .enumerate()
            .map(|(i, host)| {
                let key = host.key();
                json!({
                    "name":host.name, "key":key, "current":current == key,
                    "default":self.machines.default_host.as_ref().map_or(i == 0, |id| id == &key),
                    "saved": saved.contains(&key), "in_use":in_use.contains(&key),
                })
            })
            .collect()
    }

    pub(super) fn machine(&mut self, op: &str, arg: &Value) -> Result<(), String> {
        let text = |key: &str| arg[key].as_str().unwrap_or_default();
        let mut updated = self.machines.clone();
        if matches!(op, "default_host" | "forget_host") {
            let key = text("key");
            let index = self
                .hosts
                .iter()
                .position(|h| h.key() == key)
                .ok_or("Machine list changed")?;
            if op == "forget_host" {
                let saved = updated
                    .index(key)
                    .ok_or("This profile is configured externally")?;
                if updated.default_host.as_deref() == Some(key) {
                    return Err("Choose a different default before forgetting this machine.".into());
                }
                if self.tabs.iter().any(|t| t.host.key() == key) {
                    return Err("Close this machine’s chats before forgetting it.".into());
                }
                updated.profiles.remove(saved);
            } else {
                if !self
                    .store
                    .settings()
                    .map_err(|e| e.to_string())?
                    .hosts
                    .iter()
                    .any(|h| h.key() == key)
                {
                    return Err("Save the profile before making it the default.".into());
                }
                updated.default_host = (index != 0).then(|| key.to_owned());
            }
            self.store
                .save_machines(&self.machines, &updated)
                .map_err(|e| e.to_string())?;
            self.machines = updated;
            if op == "forget_host" {
                self.hosts.remove(index);
            }
            return Ok(());
        }
        let remote = match op {
            "ssh" => Remote::Ssh {
                alias: text("alias").trim_matches(' ').to_owned(),
            },
            "iroh" => {
                let name = match text("name").trim() {
                    "" => format!("Iroh {}", self.hosts.len()),
                    name if name.chars().count() <= 60 => name.to_owned(),
                    _ => return Err("Choose a shorter machine name.".into()),
                };
                Remote::Iroh {
                    name,
                    target: text("target").trim().to_owned(),
                    relay_urls: text("relays")
                        .split_whitespace()
                        .map(str::to_owned)
                        .collect(),
                }
            }
            _ => return Err("Unknown machine action".into()),
        };
        let mut host = remote.host();
        let key = host.key();
        let known = self.hosts.iter().position(|h| h.key() == key);
        if let Some(index) = known {
            let previous = &self.hosts[index];
            if let (
                Profile::Iroh {
                    relay_urls: saved, ..
                },
                Profile::Iroh {
                    relay_urls: requested,
                    ..
                },
            ) = (&previous.profile, &host.profile)
                && saved != requested
            {
                return Err("This endpoint has a different relay configuration. Select its existing profile.".into());
            }
            // A configured host may carry an expected self_host_id.
            host = previous.clone();
        }
        host.profile.validate_remote()?;
        if arg["save"] == true {
            if self
                .store
                .settings()
                .map_err(|e| e.to_string())?
                .hosts
                .iter()
                .any(|h| h.key() == key)
            {
                return Err("This machine is already saved.".into());
            }
            updated.profiles.push(remote);
            self.store
                .save_machines(&self.machines, &updated)
                .map_err(|e| e.to_string())?;
            self.machines = updated;
            self.machine_note = Some((self.tab().token(), "Machine saved.".into()));
        }
        if known.is_none() {
            self.hosts.push(host.clone());
        }
        // Saving is independent of dialing, and startup never dials a saved machine.
        if arg["save"] != true {
            self.select(host, None, false, true)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn approved_remote_profiles_round_trip_keep_relays_and_never_copy_credentials() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("profile");
        let store = Store::open(dir.clone()).unwrap();
        let configured = dir.join("profiles.json");
        let raw = json!({"hosts":[{"name":"Managed","profile":{"kind":"paired","origin":"https://fixture.invalid","token":"synthetic-ticket"}}]}).to_string();
        fs::write(&configured, &raw).unwrap();
        fs::set_permissions(&configured, fs::Permissions::from_mode(0o600)).unwrap();
        let mut desktop = Desktop::new(store).unwrap();
        let local = desktop.tab().host.key();
        let target = iroh::SecretKey::generate().public().to_string();
        let relays = "https://relay.example/site";
        let args = json!({"target":target, "relays":relays,"name":"Test peer","save":true});
        desktop.machine("iroh", &args).unwrap();
        desktop
            .machine("ssh", &json!({"alias":"user@build-dev","save":true}))
            .unwrap();
        assert_eq!(desktop.hosts.len(), 4);
        assert_eq!(desktop.tabs.len(), 1);
        assert!(!desktop.tab().harness.view.online);
        let remote = desktop.hosts[2].key();
        let ssh = desktop.hosts[3].key();
        assert!(desktop.machine("iroh", &args).is_err());
        desktop
            .machine("default_host", &json!({"key":ssh}))
            .unwrap();
        assert_eq!(desktop.tab().host.key(), local);
        assert!(desktop.machine("forget_host", &json!({"key":ssh})).is_err());
        assert!(
            desktop
                .machine("forget_host", &json!({"key":desktop.hosts[1].key()}))
                .is_err()
        );
        drop(desktop);

        let machines = dir.join("machines.json");
        assert_eq!(
            fs::metadata(&machines).unwrap().permissions().mode() & 0o077,
            0
        );
        assert!(
            !fs::read_to_string(&machines)
                .unwrap()
                .contains("synthetic-ticket")
        );
        assert_eq!(fs::read_to_string(&configured).unwrap(), raw);

        let mut reopened = Desktop::new(Store::open(dir.clone()).unwrap()).unwrap();
        assert_eq!(reopened.machines.default_host.as_ref(), Some(&ssh));
        assert!(
            matches!(&reopened.hosts[2].profile, Profile::Iroh {target:endpoint, relay_urls} if endpoint == &target && relay_urls == &[relays])
        );
        assert!(
            matches!(&reopened.hosts[3].profile, Profile::Ssh {alias} if alias == "user@build-dev")
        );
        assert!(!reopened.tab().harness.view.online);
        reopened
            .machine("default_host", &json!({"key":local}))
            .unwrap();
        reopened
            .machine("forget_host", &json!({"key":remote}))
            .unwrap();
        reopened
            .machine("forget_host", &json!({"key":ssh}))
            .unwrap();
        let restored = Store::open(dir).unwrap().settings().unwrap();
        assert_eq!(restored.hosts.len(), 2);
        assert_eq!(restored.machines.default_host, None);
    }

    #[test]
    fn invalid_or_stale_machine_edit_cannot_replace_saved_profile() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("profile");
        let mut first = Desktop::new(Store::open(dir.clone()).unwrap()).unwrap();
        let mut stale = Desktop::new(Store::open(dir.clone()).unwrap()).unwrap();
        stale.machines.default_host = Some("removed".into());
        assert!(stale.default_host().is_err());
        stale.machines.default_host = None;
        let target = iroh::SecretKey::generate().public().to_string();
        assert!(
            first
                .machine(
                    "iroh",
                    &json!({"target":target,"relays":"https://abc@bad.invalid","save":true})
                )
                .is_err()
        );
        assert!(
            first
                .machine("ssh", &json!({"alias":"-Fscript","save":true}))
                .is_err()
        );
        assert!(!dir.join("machines.json").exists());
        first
            .machine("ssh", &json!({"alias":"build-dev","save":true}))
            .unwrap();
        assert!(
            stale
                .machine("ssh", &json!({"alias":"build-two","save":true}))
                .is_err()
        );
        assert_eq!(stale.hosts.len(), 1);
        let key = first.hosts[1].key();
        first
            .select(first.hosts[1].clone(), None, false, false)
            .unwrap();
        assert!(first.machine("forget_host", &json!({"key":key})).is_err());
        assert_eq!(
            Store::open(dir).unwrap().settings().unwrap().hosts[1].key(),
            key
        );
    }
}
