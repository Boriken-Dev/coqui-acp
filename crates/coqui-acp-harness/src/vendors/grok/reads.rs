//! What Grok's agent answers of an account outside a session: `_x.ai/billing`, the plan's credits, and
//! `_x.ai/models/list`, the models it may run. Both take no parameters and wrap their answer in a second `result`.
//!
//! It also reads what a turn used, which Grok says in the `_meta` of the turn's result.
//!
//! Billing states the credits used of the current period as a percentage. An answer without one states a monthly allowance
//! and its use in cents of a dollar, which is read in its place. An amount of nothing is written `{}`.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::time::Duration;

use coqui_acp_api::{
    Bucket, Coverage, HARNESS_LOGIN, ModelInfo, ModelLimits, ModelListing, Refill, Status, Unit,
    rfc3339_seconds,
};
use serde_json::Value;

use super::LOGIN;
use crate::event::{TurnTokens, Usage};
use crate::stdio::AccountReads;

/// Millionths of a dollar in a cent.
const MICRO_USD_PER_CENT: u64 = 10_000;

/// The ticks Grok counts a turn's cost in, 10^10 to a dollar, in a millionth of one.
const TICKS_PER_MICRO_USD: u64 = 10_000;

/// The two questions and how their answers are read.
pub(super) static READS: AccountReads = AccountReads {
    args: &["agent", "stdio"],
    usage_kinds: &[HARNESS_LOGIN, LOGIN],
    usage_unsupported: "Grok reports a plan's usage only for a login with grok.com",
    usage_method: "_x.ai/billing",
    usage: buckets,
    models_method: "_x.ai/models/list",
    models,
};

/// What a turn used, from the `_meta.usage` of its result: `inputTokens` holds the cached ones too, and `outputTokens`
/// the reasoning ones.
pub(super) fn turn_usage(result: &Value) -> Option<Usage> {
    let said = result.pointer("/_meta/usage")?;
    let count = |name: &str| said[name].as_u64();
    let (input, output) = (count("inputTokens")?, count("outputTokens")?);
    let cache_read = count("cachedReadTokens").unwrap_or(0);
    let cache_write = count("cacheCreationTokens").unwrap_or(0);
    Some(Usage {
        turn: Some(TurnTokens {
            input: input.saturating_sub(cache_read.saturating_add(cache_write)),
            output,
            cache_read,
            cache_write,
            reasoning: count("reasoningTokens"),
        }),
        turn_cost_micro_usd: count("costUsdTicks")
            .map(|ticks| ticks.saturating_add(TICKS_PER_MICRO_USD / 2) / TICKS_PER_MICRO_USD),
        ..Usage::default()
    })
}

/// The answer itself, out of the wrapping that extension methods give it.
fn unwrapped(answer: &Value) -> &Value {
    answer.get("result").unwrap_or(answer)
}

fn buckets(answer: &Value, now: i64) -> Vec<Bucket> {
    let config = &unwrapped(answer)["config"];
    if !config.is_object() {
        return Vec::new();
    }
    let mut buckets = Vec::new();
    if let Some(credits) = credits(config).or_else(|| monthly(config)) {
        buckets.push(credits);
    }
    let on_demand = cents(&config["onDemandUsed"]).zip(cents(&config["onDemandCap"]));
    if let Some((used, cap)) = on_demand.filter(|(_, cap)| *cap > 0) {
        let mut bucket = money("on_demand", "Pay as you go", used, cap);
        bucket.refill = Refill::FixedWindow {
            length: None,
            resets_at: time(&config["currentPeriod"]["end"])
                .or_else(|| time(&config["billingPeriodEnd"])),
        };
        buckets.push(bucket);
    }
    if let Some(balance) = cents(&config["prepaidBalance"]).filter(|balance| *balance > 0) {
        let mut bucket = Bucket::new("prepaid");
        bucket.label = Some("Prepaid credits".to_string());
        bucket.unit = Unit::MicroUsd;
        bucket.remaining = Some(balance);
        bucket.status = Status::Ok;
        bucket.refill = Refill::Never;
        buckets.push(bucket);
    }
    for bucket in &mut buckets {
        bucket.models = Coverage::All;
        bucket.observed_at = now;
    }
    buckets
}

/// The credits of the current period, stated as a percentage of the plan's.
fn credits(config: &Value) -> Option<Bucket> {
    let used = permille(config["creditUsagePercent"].as_f64()?);
    let period = &config["currentPeriod"];
    let (id, label) = match period["type"].as_str() {
        Some("USAGE_PERIOD_TYPE_WEEKLY") => ("weekly", "Weekly"),
        Some("USAGE_PERIOD_TYPE_MONTHLY") => ("monthly", "Monthly"),
        _ => ("credits", "Credits"),
    };
    let mut bucket = Bucket::new(id);
    bucket.label = Some(label.to_string());
    bucket.unit = Unit::Permille;
    bucket.limit = Some(1000);
    bucket.used = Some(used);
    bucket.status = status(used, 1000);
    bucket.refill = window(&period["start"], &period["end"]);
    Some(bucket)
}

/// The monthly allowance, stated in money.
fn monthly(config: &Value) -> Option<Bucket> {
    let limit = cents(&config["monthlyLimit"]).filter(|limit| *limit > 0)?;
    let mut bucket = money("monthly", "Monthly", cents(&config["used"])?, limit);
    bucket.refill = window(&config["billingPeriodStart"], &config["billingPeriodEnd"]);
    Some(bucket)
}

/// An allowance of money; what was spent past it counts as all of it.
fn money(id: &str, label: &str, used: u64, limit: u64) -> Bucket {
    let mut bucket = Bucket::new(id);
    bucket.label = Some(label.to_string());
    bucket.unit = Unit::MicroUsd;
    bucket.limit = Some(limit);
    bucket.used = Some(used.min(limit));
    bucket.status = status(used, limit);
    bucket
}

fn status(used: u64, limit: u64) -> Status {
    if used >= limit {
        Status::Exhausted
    } else {
        Status::Ok
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=1000 first"
)]
fn permille(percent: f64) -> u64 {
    (percent * 10.0).round().clamp(0.0, 1000.0) as u64
}

/// An amount in millionths of a dollar: `{"val": CENTS}`, and `{}` for none.
fn cents(amount: &Value) -> Option<u64> {
    let amount = amount.as_object()?;
    match amount.get("val") {
        Some(cents) => cents.as_u64()?.checked_mul(MICRO_USD_PER_CENT),
        None => Some(0),
    }
}

fn time(text: &Value) -> Option<i64> {
    rfc3339_seconds(text.as_str()?).filter(|at| *at > 0)
}

fn window(start: &Value, end: &Value) -> Refill {
    let (start, end) = (time(start), time(end));
    Refill::FixedWindow {
        length: start
            .zip(end)
            .and_then(|(start, end)| u64::try_from(end - start).ok())
            .filter(|length| *length > 0)
            .map(Duration::from_secs),
        resets_at: end,
    }
}

fn models(answer: &Value) -> ModelListing {
    let answer = unwrapped(answer);
    let Some(rows) = answer["availableModels"].as_array() else {
        return ModelListing::unknown("Grok answered no list of models");
    };
    let current = answer["currentModelId"].as_str();
    ModelListing::of(rows.iter().filter_map(|row| model(row, current)).collect())
}

fn model(row: &Value, current: Option<&str>) -> Option<ModelInfo> {
    let text = |value: &Value| {
        value
            .as_str()
            .filter(|text| !text.is_empty())
            .map(String::from)
    };
    let id = text(&row["modelId"])?;
    let about = &row["_meta"];
    let efforts = about["reasoningEfforts"].as_array();
    let mut model = ModelInfo::new(id.clone());
    model.name = text(&row["name"]);
    model.description = text(&row["description"]);
    model.is_default = current == Some(id.as_str());
    model.efforts = efforts
        .into_iter()
        .flatten()
        .filter_map(|effort| text(&effort["value"]))
        .collect();
    model.default_effort = efforts
        .into_iter()
        .flatten()
        .find(|effort| effort["default"] == true)
        .and_then(|effort| text(&effort["value"]));
    if let Some(tokens) = about["totalContextTokens"]
        .as_u64()
        .filter(|tokens| *tokens > 0)
    {
        let mut limits = ModelLimits::default();
        limits.context_tokens = Some(tokens);
        model.limits = Some(limits);
    }
    Some(model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn recorded(text: &str) -> Value {
        serde_json::from_str(text).expect("a recorded answer")
    }

    #[test]
    fn credits_of_the_period_are_read_with_what_is_paid_beside_them() {
        let answer = recorded(include_str!(
            "../../../tests/fixtures/grok-1.0.92/billing.json"
        ));
        let read = buckets(&answer, 77);
        let [weekly, on_demand, prepaid] = read.as_slice() else {
            panic!("{read:?}");
        };
        assert_eq!(
            (weekly.id.as_str(), weekly.unit.clone()),
            ("weekly", Unit::Permille)
        );
        assert_eq!((weekly.used, weekly.limit), (Some(425), Some(1000)));
        assert_eq!(weekly.status, Status::Ok);
        assert_eq!(
            weekly.refill,
            Refill::FixedWindow {
                length: Some(Duration::from_secs(7 * 86_400)),
                resets_at: Some(1_780_876_800),
            }
        );
        assert_eq!(
            (on_demand.used, on_demand.limit),
            (Some(3_000_000), Some(50_000_000))
        );
        assert_eq!((prepaid.used, prepaid.remaining), (None, Some(12_500_000)));
        assert!(read.iter().all(|bucket| bucket.observed_at == 77));
    }

    #[test]
    fn a_monthly_allowance_is_read_when_no_percentage_is_stated() {
        let answer = recorded(include_str!(
            "../../../tests/fixtures/grok-1.0.92/billing_monthly.json"
        ));
        let read = buckets(&answer, 1);
        assert_eq!(read[0].id, "monthly");
        assert_eq!(
            (read[0].used, read[0].limit),
            (Some(12_340_000), Some(20_000_000))
        );
        let over = json!({"config": {"monthlyLimit": {"val": 5}, "used": {"val": 9}}});
        assert_eq!(buckets(&over, 1)[0].used, Some(50_000));
        assert_eq!(buckets(&over, 1)[0].status, Status::Exhausted);
    }

    #[test]
    fn an_account_without_billing_has_no_buckets() {
        assert!(buckets(&json!({"result": {"config": null}}), 1).is_empty());
        assert!(
            buckets(
                &json!({"config": {"onDemandCap": {}, "prepaidBalance": {}}}),
                1
            )
            .is_empty()
        );
    }

    #[test]
    fn the_models_are_read_with_their_efforts_and_the_default() {
        let answer = recorded(include_str!(
            "../../../tests/fixtures/grok-1.0.92/models.json"
        ));
        let listing = models(&answer);
        assert!(listing.known);
        let [first, second] = listing.models.as_slice() else {
            panic!("{listing:?}");
        };
        assert_eq!(first.id, "grok-4.6");
        assert!(first.is_default && !second.is_default);
        assert_eq!(first.efforts, ["xhigh", "high", "medium", "low"]);
        assert_eq!(first.default_effort.as_deref(), Some("high"));
        assert_eq!(
            first
                .limits
                .as_ref()
                .and_then(|limits| limits.context_tokens),
            Some(500_000)
        );
        assert!(!models(&json!({})).known);
    }
}
