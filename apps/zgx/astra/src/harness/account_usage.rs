//! GetRoutingView is the cached read. GetAccountUsage can contact providers,
//! so only an explicit refresh may open this independent, sessionless channel.
use super::*;

type Windows = HashMap<String, Vec<sdk::RoutingWindowView>>;
#[derive(Default)]
pub(super) struct Usage {
    windows: Windows,
    reports: Vec<Value>,
    routing: Option<Value>,
}
pub(super) type Pending = Receiver<Result<Usage>>;

fn timestamp(value: Option<&str>) -> Option<i64> {
    value
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp())
}

fn oauth_id(route: &sdk::ModelRouteInfo) -> Option<&str> {
    let id = route.account.as_deref()?;
    let (provider, label) = id.split_once(':')?;
    let matches = match provider {
        "openai" => route.provider.eq_ignore_ascii_case("OpenAI"),
        "claude" => {
            route.provider.eq_ignore_ascii_case("Anthropic")
                || route.provider.eq_ignore_ascii_case("Claude")
        }
        _ => false,
    };
    (matches && !label.is_empty() && route.api_method == format!("{provider}-oauth@{label}"))
        .then_some(id)
}

fn window_name(name: &str) -> Option<&str> {
    match name.trim() {
        "5-hour" | "5-hour window" | "5h window" => Some("5h"),
        "7d" | "7-day" | "7-day window" | "Weekly" | "weekly" => Some("1w"),
        label
            if (1..=48).contains(&label.len())
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" -.()[]/".contains(&b)) =>
        {
            Some(label)
        }
        _ => None,
    }
}

fn windows(snapshot: api::AccountUsageSnapshot) -> Vec<sdk::RoutingWindowView> {
    // A failed refresh may include an earlier value or a placeholder zero.
    if snapshot.error.is_some() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut add = |name: &str, ratio: Option<f32>, reset: Option<String>| {
        let Some(used) = ratio.filter(|n| (0.0..=1.0).contains(n)) else {
            return;
        };
        let Some(window) = window_name(name) else {
            return;
        };
        let resets_at = timestamp(reset.as_deref());
        out.push(sdk::RoutingWindowView {
            window: window.into(),
            unit: "percent".into(),
            used: f64::from(used * 100.0),
            limit: None,
            resets_at,
            model_class: None,
        });
    };
    add(
        snapshot.primary_label.as_deref().unwrap_or("5h"),
        snapshot.five_hour_ratio,
        snapshot.five_hour_resets_at.or_else(|| {
            // Older snapshots supply only the first reset. With multiple
            // windows it is ambiguous which one resets at that time.
            snapshot
                .seven_day_ratio
                .is_none()
                .then_some(snapshot.resets_at)
                .flatten()
        }),
    );
    add(
        snapshot.secondary_label.as_deref().unwrap_or("1w"),
        snapshot.seven_day_ratio,
        snapshot.seven_day_resets_at,
    );
    for extra in snapshot.additional_windows.into_iter().take(16) {
        add(&extra.label, Some(extra.usage_ratio), extra.resets_at);
    }
    out
}

fn fetch(peer: JcodeClient, allowed: HashSet<String>) -> Result<Usage> {
    let event = peer
        .request(ApiRequest::GetAccountUsage)
        .map_err(|_| "Could not refresh provider limits.")?
        .event;
    let mut usage = project(event, allowed)?;
    // Probing providers publishes OpenCode and Cursor readings into the daemon's
    // routing cache. Read those exact key IDs on the same authenticated channel.
    if peer.supports(sdk::ROUTING_CAPABILITY)
        && let Ok(view) = peer.routing_view()
    {
        usage.routing = Some(json!(view));
    }
    Ok(usage)
}

fn project(event: ApiEvent, allowed: HashSet<String>) -> Result<Usage> {
    let ApiEvent::AccountUsage {
        anthropic,
        openai,
        providers,
    } = event
    else {
        return Err("This server did not return provider limits.".into());
    };
    let mut out = Usage::default();
    let mut metadata = std::collections::BTreeMap::new();
    let mut seen = HashSet::new();
    for (prefix, entries) in [("claude", anthropic), ("openai", openai)] {
        for entry in entries {
            // Never join by email, display name, provider totals or label prefix.
            let id = format!("{prefix}:{}", entry.label);
            if !allowed.contains(&id) {
                continue;
            }
            if !seen.insert(id.clone()) {
                out.windows.remove(&id);
                metadata.remove(&id);
                continue;
            }
            let flags = json!({"account":id, "error":entry.error.is_some(),
                "exhausted":entry.exhausted, "banked":entry.banked_resets,
                "usable":entry.banked_usable, "cached":entry.banked_cached_source.is_some(),
                "expires_at":timestamp(entry.banked_expires_at.as_deref()),
                "next_at":timestamp(entry.banked_next_at.as_deref())});
            metadata.insert(id.clone(), flags);
            let items = windows(entry);
            if !items.is_empty() {
                out.windows.insert(id, items);
            }
        }
    }
    // The SDK also returns API-key limits and spend separately from the
    // legacy OAuth arrays. Reports without an exact identity are read-only
    // provider cards, never candidates for account pinning.
    let mut identified = HashMap::new();
    for report in providers.unwrap_or_default() {
        let account = report
            .account
            .as_ref()
            .filter(|a| a.provider != "cursor")
            .map(|a| format!("{}:{}", a.provider, a.label));
        if account.as_ref().is_some_and(|id| !allowed.contains(id)) {
            continue;
        }
        let mut data = json!({"error":report.error});
        if !report.error {
            let limits: Vec<_> = report
                .limits
                .into_iter()
                .filter_map(|w| {
                    let name = window_name(&w.name)?;
                    (0.0..=100.0)
                        .contains(&w.usage_percent)
                        .then(|| sdk::RoutingWindowView {
                            window: name.to_owned(),
                            unit: "percent".into(),
                            used: f64::from(w.usage_percent),
                            limit: None,
                            resets_at: timestamp(w.resets_at.as_deref()),
                            model_class: None,
                        })
                })
                .collect();
            data["windows"] = json!(limits);
            if let Some(credits) = report.credits {
                data["credits"] = json!({"state":credits.state,"unit":credits.unit,
                    "used":credits.used,"balance":credits.balance,"limit":credits.limit,
                    "unlimited":credits.unlimited,"bonus":credits.bonus,"on_demand":credits.on_demand,
                    "resets_at":timestamp(credits.resets_at.as_deref()),"estimated":credits.resets_estimated});
            }
        }
        if let Some(id) = account {
            if let Some(identity) = report.account {
                data["plan"] = json!(identity.plan.as_deref().and_then(window_name));
            }
            identified
                .entry(id)
                .and_modify(|v| *v = None)
                .or_insert(Some(data));
        } else if let Some(name) = window_name(&report.provider_name) {
            if !report.error
                && data["credits"].is_null()
                && data["windows"].as_array().is_none_or(Vec::is_empty)
            {
                continue;
            }
            data["provider"] = json!(name);
            out.reports.push(data);
        }
    }
    for (id, data) in identified {
        let Some(mut data) = data else {
            continue;
        };
        if let Some(primary) = metadata.remove(&id) {
            let failed = data["error"] == true && primary["error"] == true;
            for (k, v) in primary.as_object().into_iter().flatten() {
                data[k] = v.clone();
            }
            data["error"] = json!(failed);
        }
        data["account"] = json!(id);
        metadata.insert(id, data);
    }
    out.reports.extend(metadata.into_values());
    Ok(out)
}

impl View {
    /// Preserve the Usage inspector's envelope without forwarding OAuth
    /// snapshots, addresses or provider diagnostics into the UI.
    pub(super) fn cached_usage(&self) -> Value {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let mut data = json!({"anthropic": [], "openai": []});
        let mut lines = Vec::new();
        let ids = self
            .routes
            .iter()
            .filter_map(oauth_id)
            .collect::<std::collections::BTreeSet<_>>();
        for (i, id) in ids.into_iter().enumerate() {
            let Some((vendor, raw)) = id.split_once(':') else {
                continue;
            };
            let provider = if vendor == "claude" {
                "anthropic"
            } else {
                "openai"
            };
            let label = if raw.contains('@') || raw.chars().any(char::is_control) {
                format!("Account {}", i + 1)
            } else {
                raw.to_owned()
            };
            let mut item = json!({"label":label,"additional_windows":[]});
            let mut summary = Vec::new();
            let cached;
            let meters = if let Some(manual) = self.account_windows.get(id) {
                manual
            } else {
                let Some(row) = self.routing["accounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|row| row["id"] == id)
                else {
                    continue;
                };
                cached =
                    serde_json::from_value::<Vec<sdk::RoutingWindowView>>(row["windows"].clone())
                        .unwrap_or_default();
                &cached
            };
            for w in meters {
                if w.unit != "percent"
                    || !(0.0..=100.0).contains(&w.used)
                    || w.resets_at.is_some_and(|at| at <= now)
                {
                    continue;
                }
                let name = match &w.model_class {
                    Some(class) => format!("{class} {}", w.window),
                    None => w.window.clone(),
                };
                let Some(window) = window_name(&name) else {
                    continue;
                };
                let reset = w
                    .resets_at
                    .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                    .map(|dt| dt.to_rfc3339());
                let ratio = w.used / 100.0;
                match window {
                    "5h" => {
                        item["primary_label"] = json!(window);
                        item["five_hour_ratio"] = json!(ratio);
                        item["five_hour_resets_at"] = json!(reset);
                    }
                    "1w" => {
                        item["secondary_label"] = json!(window);
                        item["seven_day_ratio"] = json!(ratio);
                        item["seven_day_resets_at"] = json!(reset);
                    }
                    _ => {
                        if let Some(extra) = item["additional_windows"].as_array_mut() {
                            extra.push(
                                json!({"label":window,"usage_ratio":ratio,"resets_at":reset}),
                            );
                        }
                    }
                }
                summary.push(format!("{window} {:.0}% left", 100.0 - w.used));
            }
            if !summary.is_empty()
                && let Some(accounts) = data[provider].as_array_mut()
            {
                accounts.push(item);
                lines.push(format!("{provider} · {label} · {}", summary.join(" · ")));
            }
        }
        if lines.is_empty() {
            lines.push("No cached OAuth limits.".to_owned());
        }
        json!({"session_id":self.session_id,"command":"usage","message":lines.join("\n"),"data":data})
    }
}

impl Worker {
    pub(super) fn usage_catalog(&mut self) {
        let ids: HashSet<_> = self.view.routes.iter().filter_map(oauth_id).collect();
        self.view.account_usage_available = !self.private
            && !self.view.read_only
            && self.usage_profile.is_some()
            // A local socket path can be rebound while this client stays
            // connected. Two absent identities cannot authorize a new read.
            && (self.client.openrig_self_host_id().is_some()
                || self.client.local_session_daemon().is_some())
            && !self.view.routes.is_empty();
        self.view
            .account_windows
            .retain(|id, _| ids.contains(id.as_str()));
        self.view
            .account_reports
            .retain(|r| match r["account"].as_str() {
                Some(id) => ids.contains(id),
                None => !self.view.routes.is_empty(),
            });
        if self.view.details["command"] == "usage" {
            self.view.details = self.view.cached_usage();
        }
    }

    pub(super) fn refresh_account_usage(&mut self) -> Result {
        self.usage_catalog();
        if !self.view.account_usage_available {
            return Err("No provider accounts available on this connection.".into());
        }
        if self.session.usage.is_some() {
            return Err("Already checking provider limits.".into());
        }
        let profile = self.usage_profile.clone().ok_or("Reconnect first.")?;
        let active = self.client.clone();
        let generation = self.view.generation;
        let current = self.current.clone();
        let allowed = self
            .view
            .routes
            .iter()
            .filter_map(oauth_id)
            .map(str::to_owned)
            .collect();
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("astra-provider-limits".into())
            .spawn(move || {
                if current.load(Ordering::Acquire) != generation || active.is_closed() {
                    return;
                }
                let result = profile.same_host_connection(&active).and_then(|peer| {
                    if current.load(Ordering::Acquire) != generation || active.is_closed() {
                        return Err("Jcode connection changed. Reconnect before refreshing.".into());
                    }
                    drop(active);
                    fetch(peer, allowed)
                });
                let _ = tx.send(result);
            })
            .map_err(|_| "Could not start refreshing provider limits.")?;
        self.session.usage = Some(rx);
        self.view.account_usage_loading = true;
        self.view.account_usage_error = None;
        Ok(())
    }

    pub(super) fn poll_account_usage(&mut self) -> bool {
        let Some(rx) = &self.session.usage else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err("Provider refresh interrupted.".into()),
        };
        self.session.usage = None;
        self.view.account_usage_loading = false;
        if self.active().is_err() || self.private || self.view.read_only {
            return true;
        }
        match result {
            Ok(items) => {
                self.view.account_windows = items.windows;
                self.view.account_reports = items.reports;
                if let Some(routing) = items.routing {
                    self.view.routing = routing;
                    self.view.resolve_account();
                }
            }
            Err(message) => self.view.account_usage_error = Some(message),
        }
        self.usage_catalog();
        if self.view.account_windows.is_empty()
            && self.view.account_reports.is_empty()
            && !self.view.routing["api_keys"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|group| group["keys"].as_array().into_iter().flatten())
                .any(|key| key["windows"].as_array().is_some_and(|w| !w.is_empty()))
            && self.view.account_usage_error.is_none()
        {
            self.view.account_usage_error =
                Some("No current limits reported for these accounts.".into());
        }
        true
    }
}
