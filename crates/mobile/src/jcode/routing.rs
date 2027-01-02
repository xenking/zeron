//! Show only the metadata needed for the active session. Account selection
//! must identify one live route, never a guessed provider or default key.
use super::{JcodeChat, Result, api, err, host_error};
use api::{RoutingIntentAction as Intent, RoutingRoutePinScope as Scope};

#[derive(uniffi::Record)]
pub struct JcodeLimit {
    label: String,
    used: f64,
    unit: String,
    cap: Option<f64>,
    reset: Option<i64>,
}

#[derive(uniffi::Record)]
pub struct JcodeAccount {
    id: String,
    kind: String,
    in_use: bool,
    pinned: bool,
    selectable: bool,
    windows: Vec<JcodeLimit>,
}

#[derive(uniffi::Record)]
pub struct JcodeRouting {
    model: String,
    pinned_account: Option<String>,
    server_pin: bool,
    rows: Vec<JcodeAccount>,
}

fn route<'a>(
    info: &'a jcode_sdk::RuntimeInfo,
    account: &str,
) -> Option<&'a jcode_sdk::ModelRouteInfo> {
    let mut matching = info.routes.iter().filter(|r| {
        r.available
            && info.model.as_ref() == Some(&r.model)
            && r.account.as_deref() == Some(account)
    });
    let first = matching.next()?;
    matching.next().is_none().then_some(first)
}

#[uniffi::export]
impl JcodeChat {
    pub fn has_routing(&self) -> bool {
        self.client.supports(api::ROUTING_CAPABILITY)
    }

    pub fn accounts(&self) -> Result<JcodeRouting> {
        let info = self.client.get_runtime_info(&self.id).map_err(host_error)?;
        let view = self.client.routing_view().map_err(host_error)?;
        let can_pin = self.client.supports(api::ROUTE_PIN_CAPABILITY);
        let pin = if can_pin {
            self.client
                .route_pin(&self.id, Intent::RoutePinStatus)
                .map_err(host_error)?
        } else {
            None
        };
        let server_pin = pin.as_ref().is_some_and(|p| p.scope == Scope::Server);
        let serving = info
            .provider
            .as_ref()
            .map(|provider| match info.account_label.as_deref() {
                Some(label) if !label.is_empty() && !label.contains(':') => {
                    format!("{provider}:{label}")
                }
                Some(id) if !id.is_empty() => id.to_owned(),
                _ => provider.clone(),
            });
        let mut rows = view
            .accounts
            .into_iter()
            .map(|account| JcodeAccount {
                in_use: serving.as_ref() == Some(&account.id),
                pinned: pin.as_ref().is_some_and(|p| p.account == account.id),
                selectable: can_pin && !server_pin && route(&info, &account.id).is_some(),
                id: account.id,
                kind: account.kind,
                windows: account
                    .windows
                    .into_iter()
                    .map(|w| JcodeLimit {
                        label: match w.model_class {
                            Some(class) => format!("{} · {class}", w.window),
                            None => w.window,
                        },
                        used: w.used,
                        cap: if w.unit == "percent" {
                            Some(100.)
                        } else {
                            w.limit.filter(|v| *v > 0.)
                        },
                        unit: w.unit,
                        reset: w.resets_at,
                    })
                    .collect(),
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|r| (!r.in_use, !r.pinned, !r.selectable));
        Ok(JcodeRouting {
            model: info.model.unwrap_or_default(),
            pinned_account: pin.map(|p| p.account),
            server_pin,
            rows,
        })
    }

    pub fn select_account(&self, expected_model: String, account: Option<String>) -> Result<()> {
        let info = self.client.get_runtime_info(&self.id).map_err(host_error)?;
        if info.model.as_ref() != Some(&expected_model) {
            return Err(err("The model changed. Refresh accounts first."));
        }
        if self
            .client
            .route_pin(&self.id, Intent::RoutePinStatus)
            .map_err(host_error)?
            .is_some_and(|p| p.scope == Scope::Server)
        {
            return Err(err("Routing is controlled by this host."));
        }
        if let Some(account) = account {
            let chosen =
                route(&info, &account).ok_or_else(|| err("This route is no longer available"))?;
            let applied = self
                .client
                .route_pin(
                    &self.id,
                    Intent::PinRoute {
                        model: expected_model.clone(),
                        provider: chosen.provider.clone(),
                        api_method: chosen.api_method.clone(),
                        account: account.clone(),
                        duration_secs: None,
                    },
                )
                .map_err(host_error)?;
            if !applied.is_some_and(|p| {
                p.account == account
                    && p.model == expected_model
                    && p.provider == chosen.provider
                    && p.api_method == chosen.api_method
                    && p.scope == Scope::Session
            }) {
                return Err(err("Jcode did not confirm the selected account"));
            }
        } else if self
            .client
            .route_pin(&self.id, Intent::UnpinRoute)
            .map_err(host_error)?
            .is_some()
        {
            return Err(err("This session still has a pinned account"));
        }
        Ok(())
    }
}
