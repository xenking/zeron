use super::*;
mod account;

fn efforts(route: &sdk::ModelRouteInfo) -> Vec<String> {
    // Desktop's effort ladder uses this same provider-core helper for older
    // catalogs. An explicitly empty list means the route has no effort control.
    route.reasoning_efforts.clone().unwrap_or_else(|| {
        let model = route
            .model
            .split_once(':')
            .filter(|(prefix, _)| !prefix.contains('/'))
            .map_or(route.model.as_str(), |(_, name)| name);
        let model = model.split('@').next().unwrap_or(model);
        jcode_base::provider::inferred_reasoning_efforts(Some(&route.provider), Some(model))
            .into_iter()
            .map(str::to_owned)
            .collect()
    })
}

impl View {
    pub(super) fn restore_route(&mut self, route: DraftRoute, expected_host: Option<&str>) {
        // A socket or SSH alias can be rebound. A newly reported host ID
        // identifies today's peer, not the owner of an earlier draft.
        let bound = route.account.is_some()
            || route
                .model
                .as_deref()
                .and_then(|s| s.split_once(':'))
                .is_some_and(|(prefix, _)| prefix.contains('@'));
        let route =
            if bound && (expected_host.is_none() || expected_host != self.host_id.as_deref()) {
                self.error = Some(
                    "Check this host. Select the model and account again or use server defaults."
                        .into(),
                );
                DraftRoute {
                    blocked: true,
                    ..DraftRoute::default()
                }
            } else {
                route
            };
        self.route_blocked = route.blocked;
        self.draft_spec = None;
        self.pending_model = route.model;
        self.pending_account = route.account;
        self.pending_provider = route.provider;
        self.pending_api_method = route.api_method;
        self.effort = route.effort;
        self.speed = route.speed;
        self.pending_minutes = route.persistent_minutes;
    }

    pub(super) fn draft_route(&self) -> DraftRoute {
        if self.session_id.is_some() {
            return DraftRoute {
                blocked: self.route_blocked,
                ..DraftRoute::default()
            };
        }
        DraftRoute {
            blocked: self.route_blocked,
            model: self
                .draft_spec
                .clone()
                .or_else(|| self.pending_model.clone()),
            account: self.pending_account.clone(),
            provider: self.pending_provider.clone(),
            api_method: self.pending_api_method.clone(),
            effort: self.effort.clone(),
            speed: self.speed,
            persistent_minutes: self.pending_minutes,
        }
    }

    /// Account pins belong to one conversation. A new chat revalidates
    /// the requested model and options against its own host catalog.
    pub(crate) fn new_chat_route(&self) -> DraftRoute {
        let attached = self.session_id.is_some();
        let model = self
            .pending_model
            .clone()
            .or_else(|| attached.then(|| self.model.clone()).flatten());
        if self.route_blocked || model.as_ref().is_none_or(|m| m.contains('@')) {
            return DraftRoute::default();
        }
        if attached && self.pending_model.is_some() {
            return DraftRoute {
                model,
                ..Default::default()
            };
        }
        DraftRoute {
            model,
            effort: self.effort.clone(),
            speed: self.speed,
            persistent_minutes: if attached && self.effort.as_deref() == Some("persistent") {
                self.persistent_budget.as_ref().map(|budget| budget.minutes)
            } else {
                self.pending_minutes
            },
            ..Default::default()
        }
    }

    pub(super) fn resolve_saved_choice(&mut self) {
        if self.pending_account.is_some() {
            return;
        }
        if self.pending_model.is_none() && self.effort.is_some() {
            self.pending_model = self.default_model.clone();
        }
        let Some(requested) = self
            .draft_spec
            .take()
            .or_else(|| self.pending_model.clone())
        else {
            return;
        };
        self.pending_model = Some(requested.clone());
        if self.models.contains(&requested) {
            return;
        }
        let mut matches = self.routes.iter().filter(|r| {
            r.available && account::desktop_selection(r).routed_model_spec() == requested
        });
        let Some(route) = matches.next() else { return };
        if matches.next().is_some() {
            return;
        }
        let selected = account::desktop_selection(route);
        if selected.account_label().is_some() {
            let Some(id) = &route.account else { return };
            self.pending_account = Some(id.clone());
            self.pending_provider = Some(route.provider.clone());
            self.pending_api_method = Some(route.api_method.clone());
        } else {
            self.draft_spec = Some(requested);
        }
        self.pending_model = Some(route.model.clone());
    }

    pub(super) fn draft_choices(&mut self) {
        let model = self.pending_model.as_ref().or(self.model.as_ref());
        // SetModel names a model, not an account. Never offer an option
        // that depends on winning a particular account in automatic routing.
        let mut routes = self.routes.iter().filter(|r| {
            r.available
                && Some(&r.model) == model
                && self
                    .draft_spec
                    .as_ref()
                    .is_none_or(|spec| account::desktop_selection(r).routed_model_spec() == *spec)
                && self.pending_account.as_ref().is_none_or(|id| {
                    r.account.as_ref() == Some(id)
                        && self.pending_provider.as_ref() == Some(&r.provider)
                        && self.pending_api_method.as_ref() == Some(&r.api_method)
                })
        });
        self.draft_efforts.clear();
        self.speed_options.clear();
        self.persistent_budget = None;
        self.speed_probes.clear();
        if let Some(route) = routes.next() {
            self.draft_efforts = efforts(route);
            self.speed_options = route.speed_options.clone();
            self.speed_probes = probes(route).to_vec();
            if self
                .capabilities
                .iter()
                .any(|s| s == api::PERSISTENT_BUDGET_CAPABILITY)
                && self.capabilities.iter().any(|s| s == "runtime_commands")
            {
                self.persistent_budget = route.persistent_budget();
            }
            for other in routes {
                // An unverified paid tier needs one unambiguous credential.
                self.speed_probes.clear();
                if self.persistent_budget != other.persistent_budget() {
                    self.persistent_budget = None;
                }
                let allowed = efforts(other);
                self.draft_efforts.retain(|e| allowed.contains(e));
                self.speed_options.retain(|s| {
                    other
                        .speed_options
                        .iter()
                        .any(|t| t.mode == s.mode && t.availability == s.availability)
                });
            }
        }
        if self.pending_account.is_some()
            && !self.capabilities.iter().any(|s| s == account::SETTINGS)
        {
            self.draft_efforts.clear();
            self.persistent_budget = None;
            self.speed_options
                .retain(|s| s.mode == api::SpeedMode::Standard);
        }
        if let (Some(minutes), Some(budget)) = (self.pending_minutes, &mut self.persistent_budget) {
            if (budget.min_minutes..=budget.max_minutes).contains(&minutes) {
                budget.minutes = minutes;
            }
        }
    }

    pub(super) fn draft_choice(&mut self, command: Command) -> Result {
        if self.route_blocked
            && self.pending_model.is_none()
            && matches!(
                command,
                Command::Effort { .. } | Command::Speed { .. } | Command::PersistentBudget { .. }
            )
        {
            return Err("Select a route or use server defaults first.".into());
        }
        let prior_probe = self.unverified_tier();
        self.route_blocked = true;
        match command {
            Command::SetModel { model } => {
                if !self.models.contains(&model) {
                    return Err("Choose an available model for this draft".into());
                }
                let changed = Some(&model) != self.pending_model.as_ref().or(self.model.as_ref())
                    || self.draft_spec.is_some();
                self.pending_model = Some(model);
                self.draft_spec = None;
                self.draft_choices();
                self.selected(&self.draft_route())?;
                // Keep explicit choices while both draft models support them.
                let old = (self.effort.clone(), self.speed);
                self.effort = self
                    .effort
                    .take()
                    .filter(|e| self.draft_efforts.contains(e));
                self.speed = self.speed.filter(|mode| {
                    self.speed_available(*mode)
                        && !(changed && (prior_probe || self.unverified_tier()))
                });
                if !self.keeps_duration() || old != (self.effort.clone(), self.speed) {
                    return Err("Review effort and speed for this model before sending.".into());
                }
            }
            Command::Route {
                account,
                model,
                observed_model,
                provider,
                api_method,
            } => {
                let current = self.pending_model.as_ref().or(self.model.as_ref());
                let target = model
                    .or_else(|| current.cloned())
                    .ok_or("Select a model first.")?;
                // A catalog can expose models without a server default. The
                // first explicit account/model pair is sufficient in that case.
                if observed_model.as_ref().is_some_and(|m| Some(m) != current)
                    || Some(&target) != current
                        && (observed_model.as_ref() != current || account.is_none())
                {
                    return Err("This draft model changed. Select the account again.".into());
                }
                let pin = if let Some(account) = account {
                    Some(self.choice(
                        &target,
                        &account,
                        provider.as_deref(),
                        api_method.as_deref(),
                    )?)
                } else {
                    None
                };
                let changed = Some(&target) != current
                    || self.draft_spec.is_some()
                    || pin.as_ref().map(|p| &p.account) != self.pending_account.as_ref()
                    || pin.as_ref().map(|p| &p.provider) != self.pending_provider.as_ref()
                    || pin.as_ref().map(|p| &p.api_method) != self.pending_api_method.as_ref();
                self.pending_model = Some(target);
                self.draft_spec = None;
                self.set_draft_account(pin);
                self.draft_choices();
                self.selected(&self.draft_route())?;
                if changed && (prior_probe || self.unverified_tier()) {
                    self.speed = None;
                }
                if !self.keeps_duration()
                    || self
                        .effort
                        .as_ref()
                        .is_some_and(|e| !self.draft_efforts.contains(e))
                    || self.speed.is_some_and(|s| !self.speed_available(s))
                {
                    self.effort = None;
                    self.speed = None;
                    self.pending_minutes = None;
                    self.draft_choices();
                    return Err("Review effort and speed for this account before sending.".into());
                }
            }
            Command::CancelModel => {
                self.pending_model = None;
                self.draft_spec = None;
                self.set_draft_account(None);
                self.effort = None;
                self.speed = None;
                self.pending_minutes = None;
                self.draft_choices();
            }
            Command::Effort { effort } => {
                if !self.draft_efforts.contains(&effort) {
                    return Err("Effort unavailable for this draft model".into());
                }
                self.pending_model = self.pending_model.take().or_else(|| self.model.clone());
                self.effort = Some(effort);
                if self.effort.as_deref() != Some("persistent") {
                    self.pending_minutes = None;
                    self.draft_choices();
                }
            }
            Command::PersistentBudget { minutes } => {
                self.check_minutes(minutes)?;
                self.pending_minutes = Some(minutes);
                self.draft_choices();
            }
            Command::Speed { mode } => {
                if !self.speed_available(mode) {
                    return Err("Speed unavailable for this draft model".into());
                }
                self.pending_model = self.pending_model.take().or_else(|| self.model.clone());
                self.speed = Some(mode);
            }
            _ => unreachable!(),
        }
        self.route_blocked = false;
        Ok(())
    }

    fn unverified_tier(&self) -> bool {
        self.speed_options.iter().any(|s| {
            Some(s.mode) == self.speed
                && s.mode != api::SpeedMode::Standard
                && s.availability == api::SpeedAvailability::Unknown
        })
    }

    pub(super) fn speed_available(&self, mode: api::SpeedMode) -> bool {
        if mode == api::SpeedMode::Standard && self.speed.is_some() {
            return true;
        }
        self.speed_options.iter().any(|s| {
            s.mode == mode
                && (s.availability == api::SpeedAvailability::Available
                    || self.speed_probes.contains(&mode)
                        && s.availability == api::SpeedAvailability::Unknown)
        })
    }

    pub(super) fn runtime_probes(&mut self) {
        use api::SpeedMode::*;
        self.speed_probes = match self.auth_method.as_deref() {
            Some("api_key") if self.matches_provider("OpenAI") => vec![Fast, Ultrafast],
            Some("api_key" | "oauth") if self.matches_provider("Anthropic") => vec![Fast],
            _ => Vec::new(),
        };
    }
}

// Only the native providers below check eligibility on the first explicit
// use. An offer is still required. ChatGPT needs verified availability.
fn probes(r: &sdk::ModelRouteInfo) -> &'static [api::SpeedMode] {
    use api::SpeedMode::*;
    use jcode_base::provider::ModelRouteApiMethod as Method;
    match Method::parse(&r.api_method) {
        Method::OpenAIApiKey if r.provider.eq_ignore_ascii_case("openai") => &[Fast, Ultrafast],
        Method::ClaudeOAuth | Method::AnthropicApiKey
            if r.provider.eq_ignore_ascii_case("claude")
                || r.provider.eq_ignore_ascii_case("anthropic") =>
        {
            &[Fast]
        }
        _ => &[],
    }
}

impl Worker {
    pub(super) fn check_draft_route(&mut self) -> Result<DraftRoute> {
        let mut route = self.view.draft_route();
        if route != DraftRoute::default() {
            // A reconnect or a stale catalog must not silently fall back to
            // the server default, or create a session just to check options.
            self.models()?;
            route = self.view.draft_route();
            route.model = self.view.pending_model.clone();
            if self.view.selected(&route).is_err()
                || !route
                    .model
                    .as_ref()
                    .is_some_and(|m| self.view.models.contains(m))
                || route
                    .effort
                    .as_ref()
                    .is_some_and(|e| !self.view.draft_efforts.contains(e))
                || route.speed.is_some_and(|s| !self.view.speed_available(s))
                || route
                    .persistent_minutes
                    .is_some_and(|m| self.view.check_minutes(m).is_err())
            {
                self.view.route_blocked = true;
                return Err(
                    "Prompt held. This model or its settings are no longer available.".into(),
                );
            }
        }
        Ok(route)
    }

    pub(super) fn apply_draft_route(&mut self, route: DraftRoute) -> Result {
        let Some(model) = route.model.clone() else {
            return Ok(());
        };
        // Desktop's SetModelWithSpeed ordering, on this session's own
        // connection. Nothing, including a queued prompt, can pass a refusal.
        self.view.route_blocked = true;
        let pin = self.view.selected(&route)?;
        self.view.pending_model = None;
        self.view.set_draft_account(None);
        self.view.effort = None;
        self.view.speed = None;
        self.view.pending_minutes = None;
        self.view.persistent_budget = None;
        self.view.speed_probes.clear();
        self.view.reported_speed = None;
        self.view.draft_efforts.clear();
        // Server pins become visible only after create_session. Check before
        // the first SetModel so a draft cannot shadow an unseen server policy.
        if let Err(error) = self.check_session_pin() {
            self.view.route_blocked = !self.view.server_pinned();
            return Err(error);
        }
        let spec = self.view.draft_spec.take();
        let provider = spec.as_ref().and_then(|s| {
            self.view
                .routes
                .iter()
                .find(|r| {
                    r.available
                        && r.model == model
                        && account::desktop_selection(r).routed_model_spec() == *s
                })
                .map(|r| r.provider.clone())
        });
        if let Some(selector) = spec {
            if provider.is_none() {
                return Err("Review the saved provider before sending.".into());
            }
            self.switch_spec(&model, &selector)?;
        } else {
            self.apply_model(&model, pin.as_ref())?;
        }
        if let Some(pin) = &pin {
            self.pin_account(pin)?;
        }
        if let Some(effort) = &route.effort {
            self.active()?;
            self.client
                .set_reasoning_effort(self.id()?, effort)
                .map_err(reason)?;
            self.view.effort = Some(effort.clone());
        }
        if let Some(minutes) = route.persistent_minutes {
            self.set_duration(minutes)?;
        }
        if let Some(mode) = route.speed {
            self.active()?;
            self.view.speed = Some(self.client.set_speed_mode(mode).map_err(reason)?);
            if self.view.speed != Some(mode) {
                return Err("Prompt held. The server selected a different speed.".into());
            }
        }
        if self.client.supports("runtime_info") {
            self.active()?;
            self.runtime_info()?;
            if self.view.model.as_ref() != Some(&model)
                || provider.is_some_and(|name| !self.view.matches_provider(&name))
                || pin
                    .as_ref()
                    .is_some_and(|p| !self.view.pin_matches_runtime(p))
                || route.effort.is_some() && self.view.effort != route.effort
                || route.speed.is_some() && self.view.speed != route.speed
                || route
                    .persistent_minutes
                    .is_some_and(|m| self.view.persistent_budget.map(|b| b.minutes) != Some(m))
            {
                return Err(
                    "Prompt held. The server did not confirm the selected model settings.".into(),
                );
            }
        }
        self.view.route_blocked = false;
        Ok(())
    }

    fn apply_model(&mut self, model: &str, pin: Option<&sdk::RoutingRoutePin>) -> Result {
        let requested = pin.map(account::model_spec);
        self.switch_spec(model, requested.as_deref().unwrap_or(model))
    }

    fn switch_spec(&mut self, model: &str, requested: &str) -> Result {
        self.active()?;
        let state = self
            .client
            .set_model_switch(self.id()?, requested)
            .map_err(|error| {
                let message = match error.kind {
                    sdk::ErrorKind::Harness(_) => error.message,
                    _ => reason(error),
                };
                format!(
                    "{}. Select a model again before sending.",
                    message.trim_end_matches('.')
                )
            })?;
        let applied = matches!(state, api::ModelSwitchState::Applied);
        self.switch(state, Some(model.to_owned()));
        if !applied {
            return Err("Prompt held. Check the model switch before sending.".into());
        }
        Ok(())
    }
}
