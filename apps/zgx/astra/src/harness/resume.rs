//! Observe a session held by another owner without submitting or taking over.
use super::*;

pub(super) struct Retry {
    pub due: Instant,
    pub id: String,
    pub read_only: bool,
    pub attempt: usize,
}

fn delay(attempt: usize) -> Duration {
    Duration::from_secs(
        [1, 2, 4, 60, 120, 240, 480]
            .get(attempt)
            .copied()
            .unwrap_or(600),
    )
}

pub(super) fn owner_conflict(error: &sdk::Error, id: &str) -> bool {
    matches!(
        error.kind,
        sdk::ErrorKind::Harness(api::ErrorCode::UnknownSession | api::ErrorCode::Internal)
    ) && (error.message
        == format!(
            "Session '{id}' is already live but could not be shared safely with this connection."
        )
        || error.message
            == format!("Failed to restore session: Session {id} still has a runtime owner"))
}

impl Worker {
    pub(super) fn wait_for_owner(&mut self, id: &str, read_only: bool, attempt: usize) -> Result {
        self.active()?;
        let wait = delay(attempt);
        self.session.resume = Some(Retry {
            due: Instant::now() + wait,
            id: id.to_owned(),
            read_only,
            attempt: attempt.saturating_add(1),
        });
        self.view.read_only = true;
        self.view.status = format!("Session in use · read only · retry in {}s", wait.as_secs());
        if attempt == 0 && !self.private {
            // Never subscribe to events or send detach for a session we don't own.
            self.view.session_id = Some(id.to_owned());
            self.view.clean = self.client.supports("clean_history_v1")
                && self.client.supports("bounded_history_v1");
            if let Err(e) = self.history(false) {
                self.view.session_id = None;
                return Err(e);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_spacing_is_capped_at_ten_minutes() {
        assert_eq!(
            (0..9).map(|i| delay(i).as_secs()).collect::<Vec<_>>(),
            [1, 2, 4, 60, 120, 240, 480, 600, 600]
        );
        assert_eq!(delay(usize::MAX), Duration::from_secs(600));
    }
}
