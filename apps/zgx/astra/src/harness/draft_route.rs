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
        let route = if route.account.is_some()
            && (expected_host.is_none() || expected_host != self.host_id.as_deref())
        {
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
        self.pending_model = route.model;
        self.pending_account = route.account;
        self.pending_provider = route.provider;
        self.pending_api_method = route.api_method;
        self.effort = route.effort;
        self.speed = route.speed;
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
            model: self.pending_model.clone(),
            account: self.pending_account.clone(),
            provider: self.pending_provider.clone(),
            api_method: self.pending_api_method.clone(),
            effort: self.effort.clone(),
            speed: self.speed,
        }
    }

    pub(super) fn draft_choices(&mut self) {
        let model = self.pending_model.as_ref().or(self.model.as_ref());
        // SetModel names a model, not an account. Never offer an option
        // that depends on winning a particular account in automatic routing.
        let mut routes = self.routes.iter().filter(|r| {
            r.available
                && Some(&r.model) == model
                && self.pending_account.as_ref().is_none_or(|id| {
                    r.account.as_ref() == Some(id)
                        && self.pending_provider.as_ref() == Some(&r.provider)
                        && self.pending_api_method.as_ref() == Some(&r.api_method)
                })
        });
        self.draft_efforts.clear();
        self.speed_options.clear();
        if let Some(route) = routes.next() {
            self.draft_efforts = efforts(route);
            self.speed_options = route.speed_options.clone();
            for other in routes {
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
            self.speed_options
                .retain(|s| s.mode == api::SpeedMode::Standard);
        }
    }

    pub(super) fn draft_choice(&mut self, command: Command) -> Result {
        if self.route_blocked
            && self.pending_model.is_none()
            && matches!(command, Command::Effort { .. } | Command::Speed { .. })
        {
            return Err("Select a route or use server defaults first.".into());
        }
        self.route_blocked = true;
        match command {
            Command::SetModel { model } => {
                if !self.models.contains(&model) {
                    return Err("Choose an available model for this draft".into());
                }
                self.pending_model = Some(model);
                self.draft_choices();
                self.selected(&self.draft_route())?;
                // Keep explicit choices while both draft models support them.
                let old = (self.effort.clone(), self.speed);
                self.effort = self
                    .effort
                    .take()
                    .filter(|e| self.draft_efforts.contains(e));
                self.speed = self.speed.filter(|mode| self.speed_available(*mode));
                if old != (self.effort.clone(), self.speed) {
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
                self.pending_model = Some(target);
                self.set_draft_account(pin);
                self.draft_choices();
                self.selected(&self.draft_route())?;
                if self
                    .effort
                    .as_ref()
                    .is_some_and(|e| !self.draft_efforts.contains(e))
                    || self.speed.is_some_and(|s| !self.speed_available(s))
                {
                    self.effort = None;
                    self.speed = None;
                    return Err("Review effort and speed for this account before sending.".into());
                }
            }
            Command::CancelModel => {
                self.pending_model = None;
                self.set_draft_account(None);
                self.effort = None;
                self.speed = None;
                self.draft_choices();
            }
            Command::Effort { effort } => {
                if !self.draft_efforts.contains(&effort) {
                    return Err("Effort unavailable for this draft model".into());
                }
                self.pending_model = self.pending_model.take().or_else(|| self.model.clone());
                self.effort = Some(effort);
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

    pub(super) fn speed_available(&self, mode: api::SpeedMode) -> bool {
        self.speed_options
            .iter()
            .any(|s| s.mode == mode && s.availability == api::SpeedAvailability::Available)
    }
}

impl Worker {
    pub(super) fn check_draft_route(&mut self) -> Result<DraftRoute> {
        let route = self.view.draft_route();
        if route != DraftRoute::default() {
            // A reconnect or a stale catalog must not silently fall back to
            // the server default, or create a session just to check options.
            self.models()?;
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
        self.view.draft_efforts.clear();
        // Server pins become visible only after create_session. Check before
        // the first SetModel so a draft cannot shadow an unseen server policy.
        if let Err(error) = self.check_session_pin() {
            self.view.route_blocked = !self.view.server_pinned();
            return Err(error);
        }
        self.apply_model(&model, pin.as_ref())?;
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
                || pin
                    .as_ref()
                    .is_some_and(|p| !self.view.pin_matches_runtime(p))
                || route.effort.is_some() && self.view.effort != route.effort
                || route.speed.is_some() && self.view.speed != route.speed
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
        self.active()?;
        let requested = pin.map(account::model_spec);
        let state = self
            .client
            .set_model_switch(self.id()?, requested.as_deref().unwrap_or(model))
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
