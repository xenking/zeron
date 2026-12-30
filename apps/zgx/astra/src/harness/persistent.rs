//! A draft is local until its first turn. An attached session owns its clock.
use super::*;

impl View {
    pub(super) fn check_minutes(&self, minutes: u16) -> Result {
        if self.effort.as_deref() != Some("persistent")
            || !self
                .persistent_budget
                .is_some_and(|v| v.supported && (v.min_minutes..=v.max_minutes).contains(&minutes))
        {
            return Err("Choose a supported duration for Persistent.".into());
        }
        Ok(())
    }

    // Only an explicit route change can discard a now-incompatible value.
    // A passive refresh keeps it and blocks sending until reviewed.
    pub(super) fn keeps_duration(&mut self) -> bool {
        if self
            .pending_minutes
            .is_some_and(|m| self.check_minutes(m).is_err())
        {
            self.pending_minutes = None;
            self.draft_choices();
            return false;
        }
        true
    }
}

impl Worker {
    fn duration(&self, args: Vec<String>) -> Result<Option<api::PersistentBudget>> {
        self.active()?;
        self.supports("runtime_commands")?;
        self.supports(api::PERSISTENT_BUDGET_CAPABILITY)?;
        let id = self.id()?;
        let command = api::RuntimeCommand::PersistentBudget;
        let out = self
            .client
            .runtime_command(id, command, args)
            .map_err(reason)?;
        if out.session_id != id || out.command != command {
            return Err("Persistent duration belongs to another request.".into());
        }
        let budget: api::PersistentBudget =
            serde_json::from_value(out.data).map_err(|_| "Invalid Persistent duration.")?;
        if !budget.supported {
            return Ok(None);
        }
        let range = budget.min_minutes..=budget.max_minutes;
        if budget.min_minutes == 0
            || !range.contains(&budget.minutes)
            || !range.contains(&budget.default_minutes)
        {
            return Err("Invalid Persistent duration.".into());
        }
        Ok(Some(budget))
    }

    pub(super) fn refresh_duration(&mut self) -> Result {
        self.view.persistent_budget = None;
        if !self.private
            && !self.view.read_only
            && !self.view.running
            && self.view.effort.as_deref() == Some("persistent")
            && self.client.supports("runtime_commands")
            && self.client.supports(api::PERSISTENT_BUDGET_CAPABILITY)
        {
            self.view.persistent_budget = self.duration(vec![])?;
        }
        Ok(())
    }

    pub(super) fn set_duration(&mut self, minutes: u16) -> Result {
        if let Ok(Some(b)) = self.duration(vec![minutes.to_string()])
            && b.minutes == minutes
        {
            self.view.persistent_budget = Some(b);
            return Ok(());
        }
        // A lost acknowledgement may still mean the server changed the clock.
        self.view.persistent_budget = None;
        self.view.route_blocked = true;
        Err("Prompt held. Jcode did not confirm the Persistent duration.".into())
    }
}
