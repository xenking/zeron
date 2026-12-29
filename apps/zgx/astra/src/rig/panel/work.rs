use super::*;
use jcode_desktop_openrig::work::{QueueItem, Work, Workflow, fetch_work};

fn unique<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

fn queue_item<'a>(queue: &'a [QueueItem], id: &str) -> Option<&'a QueueItem> {
    unique(queue.iter().filter(|item| item.qitem_id == id))
}

// The creator may no longer be involved. Every current frontier item must
// resolve in this host's queue window and point to the same destination.
fn owner<'a>(queue: &'a [QueueItem], flow: &Workflow) -> Option<&'a str> {
    let mut owners = flow.current_frontier.as_ref()?.iter().map(|id| {
        queue_item(queue, id)?
            .destination_session
            .as_deref()
            .filter(|name| !name.trim().is_empty())
    });
    let first = owners.next()??;
    owners.all(|next| next == Some(first)).then_some(first)
}

fn queue_row(item: &QueueItem) -> Row {
    Row::new(
        2,
        item.summary.as_deref().unwrap_or(&item.qitem_id),
        item.state.as_deref(),
        &describe(&[
            ("ID", Some(&item.qitem_id)),
            ("Priority", item.priority.as_deref()),
            ("From", item.source_session.as_deref()),
            ("Owner", item.destination_session.as_deref()),
            ("Blocked on", item.blocked_on.as_deref()),
            ("", item.closure_reason.as_deref()),
            ("", item.body.as_deref()),
        ]),
    )
}

fn flow_row(flow: &Workflow, owner: Option<&str>) -> Row {
    Row::new(
        2,
        &flow.workflow_name,
        flow.status.as_deref(),
        &describe(&[
            ("ID", Some(&flow.instance_id)),
            ("Version", flow.workflow_version.as_deref()),
            ("Step", flow.current_step_id.as_deref()),
            ("Owner", owner),
            ("Creator", flow.created_by_session.as_deref()),
        ]),
    )
}

impl WorkKey {
    fn resolve<'a>(&self, work: &'a Work) -> Option<(Row, Option<&'a str>)> {
        let host = unique(work.hosts.iter().filter(|h| h.host == self.host))?;
        if self.tab == "Queue" {
            let row = queue_item(&host.queue.as_ref().ok()?.items, &self.id)?;
            Some((queue_row(row), row.destination_session.as_deref()))
        } else {
            let flow = unique(
                host.workflows
                    .as_ref()
                    .ok()?
                    .items
                    .iter()
                    .filter(|item| item.instance_id == self.id),
            )?;
            let name = host.queue.as_ref().ok().and_then(|q| owner(&q.items, flow));
            Some((flow_row(flow, name), name))
        }
    }

    pub(in crate::rig) fn seat(&self, fleet: &Fleet, name: &str) -> Option<Seat> {
        if name.trim().is_empty() {
            return None;
        }
        let source = unique(
            fleet
                .hosts
                .iter()
                .filter(|h| h.queue_host_id() == self.host),
        )?;
        let seat = unique(
            source
                .rigs
                .as_ref()?
                .iter()
                .flat_map(|r| r.pods.iter().flatten())
                .flat_map(|p| &p.seats)
                .filter(|s| s.canonical_session_name.as_deref() == Some(name)),
        )?;
        Seat::resolve(fleet, &source.target, seat.jcode_session_id.as_deref()?)
    }

    pub(in crate::rig) fn check(&self, base: &str, expected: &Seat) -> Result<(), String> {
        let work = fetch_work(base);
        let mut fleet = core::fetch_inventory(base, false).fleet;
        managed::resolve_executors(&mut fleet);
        if self
            .resolve(&work)
            .and_then(|(_, name)| self.seat(&fleet, name?))
            .as_ref()
            != Some(expected)
        {
            return Err("The owner or seat changed. Review the current work item.".into());
        }
        Ok(())
    }
}

impl Page {
    fn work_row(
        &mut self,
        host: &str,
        tab: &'static str,
        id: String,
        name: Option<&str>,
        mut row: Row,
    ) {
        row.work = Some(WorkTag {
            tab,
            instance: (tab == "Workflows" && jcode_desktop_openrig::work::trace::instance_id(&id))
                .then(|| safe(&id)),
            owner: name.map(safe),
        });
        let item = WorkKey {
            host: host.into(),
            tab,
            id,
        };
        self.offer(&mut row, "Inspect", Operation::Inspect(item.clone()));
        self.work_trace(&mut row, &item, None);
        self.rows.push(row);
    }

    pub(in crate::rig) fn work(&mut self, work: Work) {
        if let Some(issue) = work.discovery_issue {
            self.issue(&issue);
        }
        for h in work.hosts {
            self.add(0, &h.host, None, "");
            // Keep the queue until all frontier references have been resolved.
            self.read("Workflows", h.workflows, |page, item| {
                let name = h.queue.as_ref().ok().and_then(|q| owner(&q.items, &item));
                let row = flow_row(&item, name);
                page.work_row(&h.host, "Workflows", item.instance_id, name, row);
            });
            self.read("Queue", h.queue, |page, item| {
                let row = queue_row(&item);
                page.work_row(
                    &h.host,
                    "Queue",
                    item.qitem_id,
                    item.destination_session.as_deref(),
                    row,
                );
            });
        }
    }

    pub(super) fn inspect(&mut self, base: &str, key: &WorkKey) {
        self.back(&format!("{} / {}", key.host, key.tab));
        let (index, work) = trace::Index::catalog(base);
        self.trace_index = index;
        let Some((mut row, name)) = key.resolve(&work) else {
            self.issue("This work item is no longer uniquely available.");
            return;
        };
        row.depth = 0;
        if let Some(name) = name {
            let mut fleet = core::fetch_inventory(base, false).fleet;
            managed::resolve_executors(&mut fleet);
            self.identify(&fleet);
            if let Some(seat) = key.seat(&fleet, name)
                && executor(&self.routes, &seat.host, seat.endpoint.as_deref()).is_some()
            {
                self.offer(
                    &mut row,
                    "Open Jcode session",
                    Operation::OpenOwner(key.clone(), seat),
                );
            } else {
                row.detail
                    .push_str(" · No unique live Jcode seat for this owner.");
            }
        } else {
            row.detail.push_str(" · No single current owner.");
        }
        self.work_trace(&mut row, key, None);
        self.rows.push(row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_requires_the_complete_frontier_and_one_destination_on_the_selected_host() {
        let mut work = Work::fixture();
        let mut peer = work.hosts[0].clone();
        peer.host = "other".into();
        peer.queue.as_mut().unwrap().items[0].destination_session = Some("other@kernel".into());
        work.hosts.push(peer);
        let key = WorkKey {
            host: "local".into(),
            tab: "Workflows",
            id: "workflow-example".into(),
        };
        let item = &mut work.hosts[0].workflows.as_mut().unwrap().items[0];
        item.created_by_session = Some("creator@kernel".into());
        let (row, name) = key.resolve(&work).unwrap();
        assert_eq!(name, Some("operator@kernel"));
        assert!(row.detail.contains("Creator creator@kernel"));
        for (extra, expected) in [
            ("qitem-example-held", Some("operator@kernel")),
            ("qitem-example-done", None),
            ("missing", None),
        ] {
            work.hosts[0].workflows.as_mut().unwrap().items[0].current_frontier =
                Some(vec!["qitem-example-open".into(), extra.into()]);
            assert_eq!(key.resolve(&work).unwrap().1, expected);
        }
        work.hosts[0].workflows.as_mut().unwrap().items[0].current_frontier = None;
        assert_eq!(key.resolve(&work).unwrap().1, None);
        work.hosts[0].workflows.as_mut().unwrap().items[0].current_frontier =
            Some(vec!["qitem-example-open".into()]);
        let items = &mut work.hosts[0].queue.as_mut().unwrap().items;
        items.push(items[0].clone());
        assert_eq!(key.resolve(&work).unwrap().1, None);
        work.hosts.push(work.hosts[0].clone());
        assert!(key.resolve(&work).is_none());
    }

    #[test]
    fn fleet_only_highlights_a_unique_route_for_the_chat() {
        let mut fleet = Fleet::fixture();
        let mut page = Page::default();
        page.fleet(&fleet);
        let seat = page
            .actions
            .values()
            .find_map(|action| match action {
                Operation::Open(seat) => Some(seat.clone()),
                _ => None,
            })
            .unwrap();
        let mut rig = Rig::init(None);
        rig.focus = Some(FleetFocus::Chat(
            "another-executor".into(),
            seat.native.clone(),
        ));
        rig.replace(page);
        assert!(!rig.view().rows.iter().any(|row| row.focused));
        let mut page = Page::default();
        page.fleet(&fleet);
        rig.focus = Some(FleetFocus::Chat(seat.host.clone(), seat.native.clone()));
        rig.replace(page);
        assert_eq!(rig.view().rows.iter().filter(|row| row.focused).count(), 1);
        let host = fleet
            .hosts
            .iter()
            .find(|h| h.target == seat.target)
            .unwrap();
        let key = WorkKey {
            host: host.queue_host_id().to_owned(),
            tab: "Workflows",
            id: "test".into(),
        };
        let name = seat.name.as_deref().unwrap();
        assert!(key.seat(&fleet, name).as_ref() == Some(&seat));
        fleet.hosts.push(host.clone());
        assert!(key.seat(&fleet, name).is_none());
        let mut page = Page::default();
        page.fleet(&fleet);
        rig.replace(page);
        assert!(!rig.view().rows.iter().any(|row| row.focused));
    }
}
