//! The same collection model as Desktop, under this profile only. Neither a
//! remote session ID nor a changed server identity can claim a local group.
use super::*;
use jcode_sdk::collections::Collections;
use std::collections::BTreeSet;

impl Store {
    pub(crate) fn collection_file(&self, host: &Host, identity: Option<&str>) -> PathBuf {
        let key = format!("{}:{}", host.key(), identity.unwrap_or_default());
        self.0.join(format!(
            "collections-{:x}.json",
            Sha256::digest(key.as_bytes())
        ))
    }
}

#[derive(Default, Serialize, Deserialize, Clone)]
pub(crate) struct Places {
    #[serde(default)]
    pub pinned: Vec<String>,
    #[serde(default)]
    pub sections: Vec<Section>,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Section {
    pub id: String,
    name: String,
    pub sessions: Vec<String>,
}

impl Places {
    pub fn read(data: &Collections) -> Self {
        let mut places = Places::default();
        for group in &data.collections {
            let sessions = data
                .members
                .iter()
                .filter(|(_, id)| *id == &group.id)
                .map(|(session, _)| session.clone())
                .collect();
            if group.id == "pinned" {
                places.pinned = sessions;
            } else {
                places.sections.push(Section {
                    id: group.id.clone(),
                    name: group.name.clone(),
                    sessions,
                });
            }
        }
        places
    }

    pub fn apply(self, current: &mut Collections) -> Result<()> {
        let mut groups = self.sections;
        ensure!(
            groups.iter().all(|s| s.id != "pinned"),
            "Reserved collection"
        );
        if !self.pinned.is_empty() {
            groups.push(Section {
                id: "pinned".into(),
                name: "Pinned".into(),
                sessions: self.pinned,
            });
        }
        let mut seen = BTreeSet::new();
        let mut next = Collections::default();
        for group in groups {
            let id = group.id;
            ensure!(
                id.len() <= 160 && id.trim() == id && !id.chars().any(char::is_control),
                "Invalid collection"
            );
            let old = current.get(&id);
            next.create_with_id(
                &id,
                &group.name,
                old.and_then(|group| group.default_dir.clone()),
                old.and_then(|group| group.instructions.clone()),
            )?;
            if let Some(old) = old {
                next.collections.last_mut().unwrap().created_at_ms = old.created_at_ms;
            }
            for session in group.sessions {
                ensure!(
                    seen.insert(session.clone()),
                    "Session belongs to more than one collection"
                );
                next.assign(&session, Some(&id))?;
            }
        }
        *current = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_route_and_machine_catalogs_and_keep_member_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("profile")).unwrap();
        let host = |alias: &str| Host {
            name: "Runner".into(),
            profile: Profile::Ssh {
                alias: alias.into(),
            },
            self_host_id: None,
        };
        let path = store.collection_file(&host("lab-a"), Some("alpha"));
        assert_ne!(path, store.collection_file(&host("lab-b"), Some("alpha")));
        assert_ne!(path, store.collection_file(&host("lab-a"), Some("beta")));
        let mut data = Collections::default();
        let id = data
            .create("Launches", Some("/tmp/demo".into()), Some("Test".into()))
            .unwrap();
        data.assign("same", Some(&id)).unwrap();
        let expected = data.clone();
        let places = Places::read(&data);
        places.clone().apply(&mut data).unwrap();
        assert_eq!(data, expected);
        let mut invalid = places;
        invalid.pinned.push("same".into());
        assert!(invalid.apply(&mut data).is_err());
        assert_eq!(data, expected);
    }
}
