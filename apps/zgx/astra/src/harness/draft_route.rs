use super::*;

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
            effort: self.effort.clone(),
            speed: self.speed,
        }
    }

    pub(super) fn draft_choices(&mut self) {
        let model = self.pending_model.as_ref().or(self.model.as_ref());
        // SetModel names a model, not an account. Never offer an option
        // that depends on winning a particular account in automatic routing.
        let mut routes = self
            .routes
            .iter()
            .filter(|r| r.available && Some(&r.model) == model);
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
    }

    pub(super) fn draft_choice(&mut self, command: Command) -> Result {
        self.route_blocked = true;
        match command {
            Command::SetModel { model } => {
                if !self.models.contains(&model) {
                    return Err("Choose an available model for this draft".into());
                }
                self.pending_model = Some(model);
                self.draft_choices();
                // Keep explicit choices while both draft models support them.
                self.effort = self
                    .effort
                    .take()
                    .filter(|e| self.draft_efforts.contains(e));
                self.speed = self.speed.filter(|mode| self.speed_available(*mode));
            }
            Command::CancelModel => {
                self.pending_model = None;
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
            if !route
                .model
                .as_ref()
                .is_some_and(|m| self.view.models.contains(m))
                || route
                    .effort
                    .as_ref()
                    .is_some_and(|e| !self.view.draft_efforts.contains(e))
                || route.speed.is_some_and(|s| !self.view.speed_available(s))
            {
                return Err(
                    "Prompt held. This model or its settings are no longer available.".into(),
                );
            }
        }
        Ok(route)
    }

    pub(super) fn apply_draft_route(&mut self, route: DraftRoute) -> Result {
        let Some(model) = route.model else {
            return Ok(());
        };
        // Desktop's SetModelWithSpeed ordering, on this session's own
        // connection. Nothing, including a queued prompt, can pass a refusal.
        self.view.route_blocked = true;
        self.view.pending_model = None;
        self.view.effort = None;
        self.view.speed = None;
        self.view.draft_efforts.clear();
        self.active()?;
        let state = self
            .client
            .set_model_switch(self.id()?, &model)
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
        self.switch(state, Some(model.clone()));
        if !applied {
            return Err("Prompt held. Check the model switch before sending.".into());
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
}
