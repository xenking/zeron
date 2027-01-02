//! A short-lived index of trace links for one view. Opening a link revalidates its origin and source.
//! Frontier values are packet IDs. Only the trace reader resolves attempts.
use super::*;
use jcode_desktop_openrig::work::Work;

#[derive(Default)]
pub(in crate::rig) struct Index {
    loaded: Option<Instant>,
    instances: BTreeMap<(String, String), Option<Key>>,
    packets: BTreeMap<(String, String), Option<Key>>,
    owners: BTreeMap<(String, String), BTreeMap<String, Key>>,
}

#[cfg(test)]
#[test]
fn inventory_refresh_does_not_renew_expired_links() {
    assert!(!Index::default().fresh());
    let index = Arc::new(Index {
        loaded: Some(Instant::now()),
        ..Index::default()
    });
    let mut rig = Rig::standalone();
    rig.replace(Page {
        trace_index: index.clone(),
        ..Page::default()
    });
    assert!(rig.trace_index.fresh() && Arc::ptr_eq(&rig.trace_index, &index));
    let old = Arc::new(Index {
        loaded: Some(Instant::now() - Duration::from_secs(61)),
        ..Index::default()
    });
    rig.replace(Page {
        trace_index: old,
        ..Page::default()
    });
    assert!(!rig.trace_index.fresh());
    rig.show("");
    assert!(rig.trace_index.loaded.is_none());
}

fn insert(map: &mut BTreeMap<(String, String), Option<Key>>, host: &str, id: &str, key: Key) {
    map.entry((host.into(), id.into()))
        .and_modify(|v| *v = None)
        .or_insert(Some(key));
}

impl Index {
    pub(in crate::rig) fn fresh(&self) -> bool {
        self.loaded
            .is_some_and(|time| time.elapsed() < Duration::from_secs(60))
    }

    pub(in crate::rig) fn catalog(base: &str) -> (Self, Work) {
        let (work, origins) = wire::catalog(base);
        (Self::new(&work, &origins), work)
    }

    pub(in crate::rig) fn new(work: &Work, origins: &[wire::Origin]) -> Self {
        let mut result = Self {
            loaded: Some(Instant::now()),
            ..Self::default()
        };
        for host in &work.hosts {
            let Some(origin) = unique(origins.iter().filter(|o| o.target.alias() == host.host))
            else {
                continue;
            };
            let Ok(flows) = &host.workflows else { continue };
            for row in &flows.items {
                if !wire::instance_id(&row.instance_id) || !valid_id(&row.instance_id) {
                    continue;
                }
                let key = Key {
                    origin: origin.clone(),
                    instance: row.instance_id.clone(),
                    created: row.created_at.map(|t| t.timestamp_millis()),
                };
                insert(
                    &mut result.instances,
                    &host.host,
                    &row.instance_id,
                    key.clone(),
                );
                for packet in row.current_frontier.iter().flatten() {
                    if valid_id(packet) {
                        insert(&mut result.packets, &host.host, packet, key.clone());
                    }
                }
            }
            let Ok(queue) = &host.queue else { continue };
            for packet in &queue.items {
                let Some(owner) = packet.destination_session.as_ref() else {
                    continue;
                };
                if !valid_id(owner)
                    || !matches!(
                        packet.state.as_deref(),
                        Some("pending" | "in-progress" | "blocked")
                    )
                    || queue
                        .items
                        .iter()
                        .filter(|q| q.qitem_id == packet.qitem_id)
                        .count()
                        != 1
                {
                    continue;
                }
                let row = WorkKey {
                    host: host.host.clone(),
                    tab: "Queue",
                    id: packet.qitem_id.clone(),
                };
                if let Some(key) = result.work(&row) {
                    result
                        .owners
                        .entry((host.host.clone(), owner.clone()))
                        .or_default()
                        .insert(key.instance.clone(), key);
                }
            }
        }
        result
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &Key> {
        self.instances.values().flatten()
    }

    fn work(&self, row: &WorkKey) -> Option<Key> {
        let id = (row.host.clone(), row.id.clone());
        let key = if row.tab == "Queue" {
            self.packets.get(&id)?
        } else {
            self.instances.get(&id)?
        }
        .as_ref()?;
        self.instances
            .get(&(row.host.clone(), key.instance.clone()))?
            .clone()
    }

    pub(super) fn assigned(&self, seat: &Seat) -> Vec<Key> {
        let Some(name) = seat.name.as_ref() else {
            return vec![];
        };
        self.owners
            .get(&(seat.machine.clone(), name.clone()))
            .into_iter()
            .flat_map(|keys| keys.values())
            .filter(|key| key.matches(seat))
            .cloned()
            .collect()
    }
}

impl Page {
    pub(in crate::rig) fn work_trace(
        &mut self,
        row: &mut Row,
        item: &WorkKey,
        expected: Option<&str>,
    ) {
        if let Some(key) = self.trace_index.work(item)
            && expected.is_none_or(|id| id == key.origin.id)
        {
            let entry = Entry {
                key,
                source: Source::Work(item.clone()),
            };
            self.offer(row, "Trace", Operation::Trace(entry));
        }
    }

    pub(in crate::rig) fn seat_trace(&mut self, row: &mut Row, seat: &Seat) {
        if let Some(key) = unique(self.trace_index.assigned(seat).into_iter()) {
            let entry = Entry {
                key,
                source: Source::Seat(seat.clone()),
            };
            self.offer(row, "Trace", Operation::Trace(entry));
        }
    }
}
