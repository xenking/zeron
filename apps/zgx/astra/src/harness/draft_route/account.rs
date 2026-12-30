//! A policy intent is not an exact route. Only the server's typed status
//! establishes a pin. RuntimeInfo remains the independent serving identity.
use super::*;
use jcode_base::provider::{ModelRouteApiMethod, RouteSelection, RuntimeKey};
use sdk::{RoutingIntentAction as Intent, RoutingRoutePin as Pin, RoutingRoutePinScope as Scope};

pub(super) const SETTINGS: &str = "route_pin_settings_v1";

impl View {
    pub(in crate::harness) fn matches_provider(&self, name: &str) -> bool {
        self.provider.as_deref().is_some_and(|actual| {
            actual.eq_ignore_ascii_case(name)
                || (actual.eq_ignore_ascii_case("Claude") && name.eq_ignore_ascii_case("Anthropic"))
                || (actual.eq_ignore_ascii_case("Anthropic") && name.eq_ignore_ascii_case("Claude"))
        })
    }

    fn credential_matches(&self, route: &sdk::ModelRouteInfo) -> bool {
        use ModelRouteApiMethod::*;
        match ModelRouteApiMethod::parse(&route.api_method) {
            OpenAIOAuth | ClaudeOAuth => self.auth_method.as_deref() != Some("api_key"),
            OpenAIApiKey | AnthropicApiKey => self.auth_method.as_deref() != Some("oauth"),
            _ => true,
        }
    }

    // A provider can list a subscription and a bare API key for the same
    // model. The UI and the command gate must use the same effort ladder.
    pub(crate) fn session_efforts(&self) -> Vec<&str> {
        if self.pending_model.is_some() || self.read_only {
            return Vec::new();
        }
        let eligible = |r: &&sdk::ModelRouteInfo| {
            r.available
                && self.model.as_ref() == Some(&r.model)
                && self.matches_provider(&r.provider)
                && self.credential_matches(r)
        };
        let named = self.serving_account.as_ref().filter(|id| {
            self.routes
                .iter()
                .filter(eligible)
                .any(|r| r.account.as_ref() == Some(*id))
        });
        let mut routes = self.routes.iter().filter(eligible).filter(|r| {
            if let Some(id) = named {
                r.account.as_ref() == Some(id)
            } else if self.account.is_some() {
                // API keys may be named only in the routing catalog.
                self.auth_method.as_deref() == Some("api_key") && r.account.is_none()
            } else {
                true
            }
        });
        let Some(first) = routes.next() else {
            return vec![];
        };
        let mut allowed: Vec<_> = first
            .reasoning_efforts
            .iter()
            .flatten()
            .map(String::as_str)
            .collect();
        for r in routes {
            allowed.retain(|value| r.reasoning_efforts.iter().flatten().any(|e| e == value));
        }
        allowed
    }

    /// Resolve a reported label only when the current provider and model
    /// identify one account. A default key or a policy decision is no proof.
    pub(in crate::harness) fn resolve_account(&mut self) {
        self.serving_account = None;
        let Some(label) = self.account.as_deref().filter(|s| !s.is_empty()) else {
            return;
        };
        let mut matches = HashSet::new();
        for r in &self.routes {
            if self.model.as_ref() != Some(&r.model) || !self.matches_provider(&r.provider) {
                continue;
            }
            if let Some(id) = r.account.as_ref()
                && (id == label
                    || id
                        .split_once(':')
                        .is_some_and(|(_, suffix)| suffix == label))
                && self.credential_matches(r)
            {
                matches.insert(id.as_str());
            }
        }
        if self.auth_method.as_deref() == Some("api_key") {
            for group in self.routing["api_keys"].as_array().into_iter().flatten() {
                if !group["provider"]
                    .as_str()
                    .is_some_and(|p| self.matches_provider(p))
                {
                    continue;
                }
                for key in group["keys"].as_array().into_iter().flatten() {
                    if let Some(id) = key["account"].as_str()
                        && (key["label"] == label || id == label)
                    {
                        matches.insert(id);
                    }
                }
            }
        }
        if matches.len() == 1 {
            self.serving_account = matches.into_iter().next().map(str::to_owned);
        }
    }

    pub(super) fn choice(
        &self,
        model: &str,
        account: &str,
        provider: Option<&str>,
        method: Option<&str>,
    ) -> Result<Pin> {
        let mut candidates = self.routes.iter().filter(|r| {
            r.available
                && r.model == model
                && !account.is_empty()
                && r.account.as_deref() == Some(account)
                && provider.is_none_or(|s| s == r.provider)
                && method.is_none_or(|s| s == r.api_method)
        });
        let r = candidates
            .next()
            .ok_or("Choose an available account for this model.")?;
        if candidates.next().is_some() {
            return Err("Choose the provider and API method for this account.".into());
        }
        Ok(Pin {
            model: r.model.clone(),
            provider: r.provider.clone(),
            api_method: r.api_method.clone(),
            account: account.into(),
            scope: Scope::Session,
            expires_at: None,
        })
    }

    pub(super) fn selected(&self, route: &DraftRoute) -> Result<Option<Pin>> {
        let (Some(model), Some(account), Some(provider), Some(method)) = (
            &route.model,
            &route.account,
            &route.provider,
            &route.api_method,
        ) else {
            if route.account.is_some() || route.provider.is_some() || route.api_method.is_some() {
                return Err("Select an account again or choose Auto.".into());
            }
            return Ok(None);
        };
        if !self
            .capabilities
            .iter()
            .any(|s| s == sdk::ROUTE_PIN_CAPABILITY)
            || !self.capabilities.iter().any(|s| s == "runtime_info")
        {
            return Err("This host cannot confirm the requested account.".into());
        }
        self.choice(model, account, Some(provider), Some(method))
            .map(Some)
    }

    pub(super) fn set_draft_account(&mut self, pin: Option<Pin>) {
        self.pending_account = pin.as_ref().map(|p| p.account.clone());
        self.pending_provider = pin.as_ref().map(|p| p.provider.clone());
        self.pending_api_method = pin.map(|p| p.api_method);
    }

    pub(super) fn pin_matches_runtime(&self, pin: &Pin) -> bool {
        self.model.as_ref() == Some(&pin.model)
            && self.matches_provider(&pin.provider)
            && self.serving_account.as_ref() == Some(&pin.account)
    }

    pub(super) fn server_pinned(&self) -> bool {
        self.route_pin
            .as_ref()
            .is_some_and(|p| p.scope == Scope::Server)
    }
}

fn selection(model: &str, provider: &str, method: &str) -> RouteSelection {
    let runtime_key = RuntimeKey::from_api_method(&ModelRouteApiMethod::parse(method), provider);
    RouteSelection {
        runtime_key,
        provider_label: provider.into(),
        model: model.into(),
        api_method: method.into(),
        detail: String::new(),
    }
}

pub(super) fn model_spec(pin: &Pin) -> String {
    selection(&pin.model, &pin.provider, &pin.api_method).routed_model_spec()
}

pub(super) fn desktop_selection(route: &sdk::ModelRouteInfo) -> RouteSelection {
    // Matches Desktop's input/model/menu.rs, including older prefixed catalog IDs.
    let bare = jcode_base::provider::explicit_model_provider_prefix(&route.model)
        .map_or(route.model.as_str(), |(_, _, name)| name);
    selection(bare, &route.provider, &route.api_method)
}

impl Worker {
    pub(in crate::harness) fn refresh_pin(&mut self) -> Result {
        self.active()?;
        self.view.route_pin = self
            .client
            .route_pin(self.id()?, Intent::RoutePinStatus)
            .map_err(reason)?;
        Ok(())
    }

    pub(in crate::harness) fn check_session_pin(&mut self) -> Result {
        if self.client.supports(sdk::ROUTE_PIN_CAPABILITY) {
            let expected = self.view.route_pin.clone();
            self.refresh_pin()?;
            if expected != self.view.route_pin {
                if self.view.server_pinned() {
                    // A server policy cannot be dismissed by a session. Stop
                    // this submission and let a second human Send confirm it.
                    return Err("Prompt held. Review the server route and send again.".into());
                }
                self.view.route_blocked = true;
                return Err(
                    "Prompt held. The pinned route changed. Select an account or Auto again."
                        .into(),
                );
            }
        }
        Ok(())
    }

    pub(super) fn pin_account(&mut self, pin: &Pin) -> Result {
        self.active()?;
        let intent = Intent::PinRoute {
            model: pin.model.clone(),
            provider: pin.provider.clone(),
            api_method: pin.api_method.clone(),
            account: pin.account.clone(),
            duration_secs: None,
        };
        self.view.route_pin = self.client.route_pin(self.id()?, intent).map_err(reason)?;
        if self.view.route_pin.as_ref() != Some(pin) {
            return Err("Prompt held. Jcode did not confirm this exact session route.".into());
        }
        Ok(())
    }

    pub(in crate::harness) fn ensure_pin_setting(&mut self, standard: bool) -> Result {
        self.check_session_pin()?;
        let Some(pin) = self.view.route_pin.clone() else {
            return Ok(());
        };
        if self.view.running
            || pin.scope != Scope::Session
            || !standard && !self.client.supports(SETTINGS)
        {
            return Err(
                "Select the serving account again or choose Auto before changing these settings."
                    .into(),
            );
        }
        self.runtime_info()?;
        if !self.view.pin_matches_runtime(&pin) {
            return Err("The serving account changed. Review the pinned account before changing its settings.".into());
        }
        Ok(())
    }

    pub(in crate::harness) fn session_account(
        &mut self,
        account: Option<String>,
        model: Option<String>,
        observed_model: Option<String>,
        provider: Option<String>,
        method: Option<String>,
    ) -> Result {
        if self.view.pending_model.is_some() || self.view.running {
            return Err("Wait for the current turn and model switch to finish.".into());
        }
        let current = self.view.model.clone();
        let target = model.as_ref().or(current.as_ref());
        let switching = target != current.as_ref();
        if observed_model.is_some() && observed_model != current
            || switching && (observed_model.is_none() || account.is_none())
        {
            return Err("Review the current model and pinned route before switching.".into());
        }
        let pin = if let Some(account) = &account {
            Some(self.view.choice(
                target.ok_or("Select a model first.")?,
                account,
                provider.as_deref(),
                method.as_deref(),
            )?)
        } else {
            None
        };
        self.check_session_pin()?;
        if self.view.server_pinned() {
            return Err("The server controls this route. No account was changed.".into());
        }
        if let Some(pin) = pin {
            self.runtime_info()?;
            if self.view.model != current
                || self.view.choice(
                    &pin.model,
                    &pin.account,
                    Some(&pin.provider),
                    Some(&pin.api_method),
                )? != pin
            {
                return Err("The route changed. Select a current model and account.".into());
            }
            self.view.route_blocked = true;
            self.apply_model(&pin.model, Some(&pin))?;
            self.pin_account(&pin)?;
            self.runtime_info()?;
            if self.view.model.as_ref() != Some(&pin.model) {
                return Err("Prompt held. Jcode selected a different model.".into());
            }
        } else {
            self.view.route_pin = self
                .client
                .route_pin(self.id()?, Intent::UnpinRoute)
                .map_err(reason)?;
            if self
                .view
                .route_pin
                .as_ref()
                .is_some_and(|p| p.scope == Scope::Session)
            {
                return Err("The session route is still pinned.".into());
            }
        }
        self.view.route_blocked = false;
        Ok(())
    }
}
