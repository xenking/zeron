//! Only an established local bridge may recover automatically. A new
//! connection gets a new worker and no actions from its predecessor.
use super::*;

const BACKOFF_MS: &[u64] = &[250, 500, 1_000, 2_000, 4_000, 8_000];

pub(super) struct Recovery {
    host_id: Option<String>,
    attempt: usize,
    due: Option<Instant>,
}

impl Tab {
    pub(super) fn poll_connection(&mut self) -> bool {
        if let Some(retry) = &mut self.recovery
            && retry.due.is_some_and(|due| due <= Instant::now())
        {
            retry.due = None;
            retry.attempt += 1;
            self.pending = self.target.is_some();
            self.harness.restore_draft_route(&self.draft.route);
            self.harness
                .connect_bound(self.host.profile.clone(), retry.host_id.clone(), false);
            return true;
        }

        let was_online = self.harness.view.online;
        let host = self.harness.view.host_id.clone();
        if !self.harness.poll() {
            return false;
        }
        if self.harness.view.online {
            if self.target == self.harness.view.session_id {
                self.recovery = None;
            }
            return true;
        }

        // Pairing and Fleet credentials must never be retried in the
        // background. Initial dial failures stay under user control too.
        if was_online
            && self.recovery.is_none()
            && !self.managed
            && matches!(
                self.host.profile,
                Profile::Local { .. } | Profile::ThisMac { .. }
            )
        {
            self.recovery = Some(Recovery {
                host_id: self.host.self_host_id.clone().or(host),
                attempt: 0,
                due: None,
            });
        }
        if let Some(retry) = &mut self.recovery {
            if let Some(delay) = BACKOFF_MS.get(retry.attempt)
                && self.harness.view.status != "Host changed"
            {
                retry.due = Some(Instant::now() + Duration::from_millis(*delay));
                self.harness.view.status = "Recovering".into();
                self.harness.view.error = Some(format!(
                    "Local Jcode bridge disconnected. Reconnecting ({}/{}).",
                    retry.attempt + 1,
                    BACKOFF_MS.len()
                ));
            } else {
                self.recovery = None;
            }
        }
        true
    }
}
