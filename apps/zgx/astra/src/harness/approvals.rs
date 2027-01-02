//! Live swarm authority comes from the attached Harness, never from transcript metadata.
use super::*;

fn may_edit(members: &[sdk::SwarmMemberInfo], owner: &str, target: &str) -> bool {
    if owner == target || target.is_empty() {
        return false;
    }
    let mut current = target;
    let mut seen = HashSet::new();
    while seen.insert(current) {
        let mut related = members.iter().filter(|m| m.session_id == current);
        let Some(row) = related.next() else {
            return false;
        };
        if related.next().is_some()
            || matches!(
                row.status.as_str(),
                "closed"
                    | "superseded"
                    | "stopped"
                    | "finished"
                    | "completed"
                    | "cancelled"
                    | "failed"
            )
        {
            return false;
        }
        let Some(parent) = row.parent_session_id.as_deref() else {
            return false;
        };
        if parent == owner {
            return true;
        }
        current = parent;
    }
    false
}

fn grant_edit([agents, depth, calls, seconds, models, profiles]: [String; 6]) -> Result<Value> {
    fn limit(text: &str) -> Result<Option<u64>> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        text.trim()
            .parse::<u64>()
            .map(Some)
            .map_err(|_| "Enter non-negative whole limits".into())
    }
    fn names(text: &str) -> Result<Vec<&str>> {
        let names: Vec<_> = text
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if names.len() > 128
            || names
                .iter()
                .any(|s| s.len() > 256 || s.chars().any(char::is_control))
        {
            return Err("Check allowed model and profile names".into());
        }
        Ok(names)
    }
    let agents = agents
        .trim()
        .parse::<u16>()
        .map_err(|_| "Enter the maximum number of agents")?;
    let depth = depth
        .trim()
        .parse::<u8>()
        .map_err(|_| "Enter a whole depth from 0 to 255")?;
    Ok(json!({
        "rights":{"max_agents":agents,"depth":depth,"models":names(&models)?,"profiles":names(&profiles)?},
        "tool_calls":limit(&calls)?, "runtime_secs":limit(&seconds)?
    }))
}

impl Worker {
    fn check_owner(&self) -> Result {
        self.active()?;
        if !self.local || self.private || self.view.read_only || !self.view.local_owner {
            return Err("Open this session on the owner's Mac to change worker limits".into());
        }
        Ok(())
    }

    pub(super) fn set_grant(&mut self, target: &str, version: &str, values: [String; 6]) -> Result {
        self.check_owner()?;
        let owner = self.id()?;
        if version.is_empty()
            || version != self.view.swarm_version
            || !may_edit(&self.view.workers, owner, target)
        {
            return Err("The worker or its authority changed. Review the latest swarm.".into());
        }
        let grant =
            serde_json::from_value(grant_edit(values)?).map_err(|_| "Invalid worker limits")?;
        self.client
            .set_spawn_grant(owner, target, grant)
            .map_err(reason)?;
        self.view.worker_notice = Some(format!("Updated limits for {target}"));
        // Only a server broadcast updates the effective grant.
        Ok(())
    }

    pub(super) fn worker_budget(
        &mut self,
        target: &str,
        change: Option<(u32, u32, u32)>,
    ) -> Result {
        self.check_owner()?;
        self.supports("worker_budget_v1")?;
        // RuntimeCommand operates on this connection's attachment. It cannot
        // select a different worker by passing another ID in a request.
        if self.id()? != target {
            return Err("Open the selected worker before changing its limit".into());
        }
        let mut args = Vec::new();
        if let Some((calls, seconds, requests)) = change {
            args.push("extend".to_owned());
            for (key, value) in [
                ("tool_calls", calls),
                ("runtime_secs", seconds),
                ("requests", requests),
            ] {
                if value > 0 {
                    args.push(format!("{key}={value}"));
                }
            }
            if args.len() == 1 {
                return Err("Enter a positive amount".into());
            }
        }
        let result = self
            .client
            .runtime_command(target, sdk::RuntimeCommand::WorkerBudget, args)
            .map_err(reason)?;
        if result.session_id != target || result.command != sdk::RuntimeCommand::WorkerBudget {
            return Err("Worker budget reply did not match the attached session".into());
        }
        self.view.worker_budget = result.data["budget"].clone();
        self.view.worker_notice = if self.view.worker_budget.is_null() {
            Some("No worker budget is active in this chat.".into())
        } else {
            change.map(|_| result.message)
        };
        Ok(())
    }

    pub(super) fn refresh_todos(&mut self) -> Result {
        let id = self.id()?;
        let snapshot = self.client.todo_state(id).map_err(reason)?;
        if !snapshot.session_id.is_empty() && snapshot.session_id != id {
            return Err("Task list belongs to a different session".into());
        }
        self.view.todos = json!(snapshot);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grant_edit_retains_zero_and_distinguishes_an_unset_limit() {
        let edit = grant_edit(
            ["3", "2", "0", "", "direct:a, proxy:b", "research, helper"].map(str::to_owned),
        )
        .unwrap();
        assert_eq!(edit["rights"]["depth"], 2);
        assert_eq!(edit["rights"]["models"], json!(["direct:a", "proxy:b"]));
        assert_eq!(edit["rights"]["profiles"], json!(["research", "helper"]));
        assert_eq!(edit["tool_calls"], 0);
        assert!(edit["runtime_secs"].is_null());
        assert!(grant_edit(["-1", "2", "", "", "", ""].map(str::to_owned)).is_err());
        assert!(grant_edit(["3", "1", "1.5", "", "", ""].map(str::to_owned)).is_err());
    }

    #[test]
    fn grant_targets_follow_exact_live_ancestry_across_projects() {
        let members:Vec<sdk::SwarmMemberInfo> = serde_json::from_value(json!([
            {"session_id":"lead","parent_session_id":"root","working_dir":"/one","status":"running"},
            {"session_id":"leaf","parent_session_id":"lead","working_dir":"/two","status":"waiting"},
            {"session_id":"end","parent_session_id":"root","status":"completed"},
            {"session_id":"other","parent_session_id":"peer","status":"running"},
            {"session_id":"loop","parent_session_id":"loop","status":"running"}
        ])).unwrap();
        assert!(may_edit(&members, "root", "leaf"));
        assert!(may_edit(&members, "lead", "leaf"));
        for target in ["other", "root", "end", "loop", "missing"] {
            assert!(!may_edit(&members, "root", target));
        }
        assert!(!may_edit(&members[1..], "root", "leaf"));
    }
}
