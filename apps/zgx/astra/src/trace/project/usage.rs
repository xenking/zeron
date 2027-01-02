//! History reports normalized prompt totals including cache. Count one
//! receipt at each level, and keep the model breakdown separate from sums.
use super::*;
use std::collections::BTreeMap;

const MAX_GROUPS: usize = 128;

impl Usage {
    fn cache(&self) -> Option<u64> {
        self.cached_input
            .filter(|read| self.prompt_tokens.is_none_or(|prompt| *read <= prompt))
    }

    fn fresh(&self) -> Option<u64> {
        self.prompt_tokens?.checked_sub(self.cached_input?)
    }

    fn tokens(&self) -> Option<u64> {
        self.prompt_tokens?.checked_add(self.output_tokens?)
    }

    fn money(&self) -> Option<(&str, u64)> {
        Some((self.currency.as_deref()?, self.cost_nanos?))
    }

    pub(super) fn detail(&self) -> Value {
        let mut bucket = Bucket::default();
        bucket.add(self, None);
        let mut value = json!(bucket.report());
        value["partial"] = value["usage_partial"].take();
        value["model"] = json!(self.model);
        value["provider"] = json!(self.provider);
        value
    }
}

#[derive(Default)]
struct Counter {
    // Journal limits guarantee that the sum of all u64 counters fits u128.
    sum: Option<u128>,
}

impl Counter {
    fn add(&mut self, value: Option<u64>) {
        if let Some(value) = value {
            *self.sum.get_or_insert(0) += u128::from(value);
        }
    }

    fn get(&self) -> Option<u64> {
        self.sum?.try_into().ok()
    }
}

#[derive(Default, PartialEq, Eq)]
struct Price {
    nanos: u128,
    kind: Option<CostKind>,
}

impl Price {
    fn add(&mut self, nanos: u64, kind: Option<CostKind>) {
        self.nanos += u128::from(nanos);
        self.kind = match (self.kind, kind) {
            (a, None) => a,
            (None, b) => b,
            (Some(a), Some(b)) if a == b => Some(a),
            _ => Some(CostKind::Mixed),
        };
    }
}

#[derive(Serialize)]
struct Amount {
    currency: String,
    cost: f64,
    cost_nanos: String,
    cost_kind: Option<CostKind>,
    partial: bool,
}

#[derive(Default, Serialize)]
pub(super) struct Report {
    raw_input: Option<u64>,
    input: Option<u64>,
    output: Option<u64>,
    prompt_tokens: Option<u64>,
    tokens: Option<u64>,
    // A subtraction is valid only if both operands cover exactly those
    // receipts. Missing prices do not affect token completeness.
    tokens_excluding_cache: Option<u64>,
    tokens_partial: bool,
    cached_input: Option<u64>,
    cost: Option<f64>,
    cost_nanos: Option<String>,
    currency: Option<String>,
    cost_kind: Option<CostKind>,
    amounts: Vec<Amount>,
    amounts_omitted: usize,
    cache_partial: bool,
    #[serde(rename = "usage_partial")]
    partial: bool,
}

#[derive(Default)]
struct Bucket {
    raw_input: Counter,
    input: Counter,
    output: Counter,
    prompt: Counter,
    cached: Counter,
    tokens: Counter,
    prices: BTreeMap<String, Price>,
    calls: usize,
    tokens_partial: bool,
    missing_price: bool,
    cache_partial: bool,
}

impl Bucket {
    // Per-field precedence lets a known turn token total coexist with a
    // partial set of priced requests. Never sum a parent over its children.
    fn add(&mut self, u: &Usage, owner: Option<&Usage>) {
        self.calls += 1;
        if owner.and_then(|s| s.input_tokens).is_none() {
            self.raw_input.add(u.input_tokens);
        }
        if owner.and_then(Usage::fresh).is_none() {
            self.input.add(u.fresh());
        }
        if owner.and_then(|s| s.output_tokens).is_none() {
            self.output.add(u.output_tokens);
        }
        if owner.and_then(|s| s.prompt_tokens).is_none() {
            self.prompt.add(u.prompt_tokens);
        }
        if owner.and_then(Usage::cache).is_none() {
            let cached = u.cache();
            self.cache_partial |= cached.is_none();
            self.cached.add(cached);
        }
        if owner.and_then(Usage::tokens).is_none() {
            let pair = u.tokens();
            self.tokens_partial |= pair.is_none();
            self.tokens.add(pair);
        }
        if owner.and_then(Usage::money).is_none() {
            if let Some((currency, nanos)) = u.money() {
                self.prices
                    .entry(currency.to_owned())
                    .or_default()
                    .add(nanos, u.cost_kind);
            } else {
                self.missing_price = true;
            }
        }
    }

    fn missing(&mut self, owner: Option<&Usage>) {
        self.tokens_partial |= owner.and_then(Usage::tokens).is_none();
        self.cache_partial |= owner.and_then(Usage::cache).is_none();
        self.missing_price |= owner.and_then(Usage::money).is_none();
    }

    fn report(self) -> Report {
        let tokens = self.tokens.get();
        let cached_input = self.cached.get();
        let tokens_partial = self.tokens_partial || self.calls > 0 && tokens.is_none();
        let cache_partial = self.cache_partial || self.calls > 0 && cached_input.is_none();
        let tokens_excluding_cache = tokens
            .zip(cached_input)
            .filter(|_| !tokens_partial && !cache_partial)
            .and_then(|(total, cached)| total.checked_sub(cached));
        let amounts_omitted = self.prices.len().saturating_sub(MAX_GROUPS);
        let amounts: Vec<_> = self
            .prices
            .into_iter()
            .take(MAX_GROUPS)
            .map(|(currency, price)| Amount {
                currency,
                cost: price.nanos as f64 / 1e9,
                cost_nanos: price.nanos.to_string(),
                cost_kind: price.kind,
                partial: self.missing_price,
            })
            .collect();
        let single = (amounts.len() == 1).then(|| &amounts[0]);
        Report {
            raw_input: self.raw_input.get(),
            input: self.input.get().filter(|_| !cache_partial),
            cache_partial,
            output: self.output.get(),
            prompt_tokens: self.prompt.get(),
            tokens,
            tokens_partial,
            tokens_excluding_cache,
            cached_input,
            cost: single.map(|a| a.cost),
            cost_nanos: single.map(|a| a.cost_nanos.clone()),
            currency: single.map(|a| a.currency.clone()),
            cost_kind: single.and_then(|a| a.cost_kind),
            amounts,
            amounts_omitted,
            partial: tokens_partial || cache_partial || self.missing_price || amounts_omitted > 0,
        }
    }
}

#[derive(Serialize)]
struct Model {
    model: String,
    provider: Option<String>,
    calls: usize,
    partial: bool,
    #[serde(flatten)]
    report: Report,
}

#[derive(Default, Serialize)]
pub(super) struct Breakdown {
    #[serde(flatten)]
    totals: Report,
    by_model: Vec<Model>,
    by_model_partial: bool,
    models_omitted: usize,
    unattributed_calls: usize,
}

impl Breakdown {
    pub fn collect(j: &Journal, order: &[usize], frames: &[Frame]) -> Self {
        let mut turns = HashMap::new();
        let mut empty_turns = HashSet::new();
        let mut all = Bucket::default();
        let mut attributed = Bucket::default();
        let mut by_model: BTreeMap<(&str, Option<&str>), Bucket> = BTreeMap::new();
        for &i in order {
            let span = &j.0.spans[i];
            if span.kind == Kind::Turn && frames[i].final_data {
                if let Some(u) = &span.usage {
                    turns.insert(
                        span.id.as_str(),
                        (u, Counter::default(), Counter::default()),
                    );
                    all.add(u, None);
                } else {
                    empty_turns.insert(span.id.as_str());
                }
            }
        }
        // A subscription has no metered turn price. Its API equivalent can
        // still cover every token when all the per-request receipts match.
        all.missing_price = false;
        let mut unattributed_calls = 0;
        for &i in order {
            let span = &j.0.spans[i];
            if span.kind != Kind::Model || !frames[i].final_data {
                continue;
            }
            let owner = span.turn.as_deref().and_then(|turn| {
                empty_turns.remove(turn);
                let (parent, prompts, outputs) = turns.get_mut(turn)?;
                if let Some(usage) = &span.usage {
                    prompts.add(usage.prompt_tokens);
                    outputs.add(usage.output_tokens);
                }
                Some(*parent)
            });
            let Some(u) = &span.usage else {
                unattributed_calls += 1;
                all.missing(owner);
                continue;
            };
            all.add(u, owner);
            if let Some(model) = u.model.as_deref().filter(|s| !s.is_empty()) {
                attributed.add(u, None);
                by_model
                    .entry((model, u.provider.as_deref()))
                    .or_default()
                    .add(u, None);
            } else {
                unattributed_calls += 1;
            }
        }
        // A response without a turn receipt or any reported provider call
        // leaves a hole in session totals. It is not a free, zero-token turn.
        if !empty_turns.is_empty() {
            all.missing(None);
        }
        all.missing_price |= turns.values().any(|(u, prompts, outputs)| {
            u.money().is_none()
                && (u.prompt_tokens.is_none()
                    || u.output_tokens.is_none()
                    || u.prompt_tokens != prompts.get()
                    || u.output_tokens != outputs.get())
        });
        let models_omitted = by_model.len().saturating_sub(MAX_GROUPS);
        let by_model_partial = models_omitted > 0
            || unattributed_calls > 0
            || all.tokens.sum != attributed.tokens.sum
            || all.prices != attributed.prices
            || all.output.sum != attributed.output.sum
            || all.cached.sum != attributed.cached.sum;
        Self {
            by_model_partial,
            totals: all.report(),
            by_model: by_model
                .into_iter()
                .take(MAX_GROUPS)
                .map(|((model, provider), bucket)| {
                    let calls = bucket.calls;
                    let report = bucket.report();
                    Model {
                        model: model.into(),
                        provider: provider.map(str::to_owned),
                        calls,
                        partial: report.partial,
                        report,
                    }
                })
                .collect(),
            models_omitted,
            unattributed_calls,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(prompt: Option<u64>, cache: Option<u64>, out: u64) -> Usage {
        Usage {
            model: Some("model".into()),
            prompt_tokens: prompt,
            cached_input: cache,
            output_tokens: Some(out),
            ..Default::default()
        }
    }

    #[test]
    fn only_matching_receipts_support_a_cache_subtraction() {
        let complete = usage(Some(100), Some(10), 15);
        let missing = usage(None, Some(5), 25);
        let mut bucket = Bucket::default();
        bucket.add(&complete, None);
        bucket.add(&missing, None);
        let report = bucket.report();
        assert_eq!(report.tokens, Some(115));
        assert_eq!(report.output, Some(40));
        assert_eq!(report.cached_input, Some(15));
        assert!(report.tokens_partial);
        assert!(report.tokens_excluding_cache.is_none());

        let detail = complete.detail();
        assert_eq!(detail["tokens_excluding_cache"], 105);
        assert_eq!(detail["tokens_partial"], false);
        assert_eq!(detail["partial"], true); // Price unknown, tokens complete.
        let no_cache = usage(Some(100), None, 15).detail();
        assert_eq!(no_cache["tokens"], 115);
        assert_eq!(no_cache["tokens_partial"], false);
        assert!(no_cache["tokens_excluding_cache"].is_null());
        let invalid = usage(Some(3), Some(4), 5).detail();
        assert_eq!(invalid["cache_partial"], true);
        assert!(invalid["cached_input"].is_null());
        assert_eq!(invalid["tokens"], 8);
        assert!(invalid["tokens_excluding_cache"].is_null());
    }

    #[test]
    fn unreported_calls_only_leave_holes_in_their_own_scope() {
        let mut journal = Journal::new("s".into(), 1, Coverage::Partial);
        let receipt = Usage {
            currency: Some("USD".into()),
            cost_nanos: Some(9_007_199_254_740_993),
            ..usage(Some(100), Some(10), 15)
        };
        let turn = Span {
            kind: Kind::Turn,
            id: "t".into(),
            turn: Some("t".into()),
            usage: Some(receipt.clone()),
            ..Default::default()
        };
        journal.upsert(turn);
        for (id, receipt) in [("request", Some(receipt)), ("omitted", None)] {
            journal.upsert(Span {
                kind: Kind::Model,
                id: id.into(),
                turn: Some("t".into()),
                usage: receipt,
                ..Default::default()
            });
        }
        let state = TraceState::default();
        let totals = &state.project(&journal)["totals"];
        assert_eq!(totals["tokens"], 115);
        assert_eq!(totals["tokens_excluding_cache"], 105);
        assert_eq!(totals["tokens_partial"], false);
        assert_eq!(totals["by_model_partial"], true);
        assert_eq!(totals["cost_nanos"], "9007199254740993");
        assert_eq!(totals["amounts"][0]["partial"], false);

        journal.upsert(Span {
            kind: Kind::Turn,
            id: "other".into(),
            ..Default::default()
        });
        let totals = &state.project(&journal)["totals"];
        assert_eq!(totals["tokens"], 115);
        assert!(totals["tokens_excluding_cache"].is_null());
        assert_eq!(totals["tokens_partial"], true);
        assert_eq!(totals["amounts"][0]["partial"], true);
        assert_eq!(totals["by_model"][0]["tokens_partial"], false);
    }
}
