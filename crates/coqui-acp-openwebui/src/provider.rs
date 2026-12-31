//! The account provider of an Open WebUI server.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a clock is std's"
)]

use alloc::sync::Arc;
use core::time::Duration;
use std::collections::BTreeSet;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use coqui_acp_api::guatiao::ToValue as _;
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::guatiao::{FromValue as _, Provider};
use coqui_acp_api::service::http::Reply;
use coqui_acp_api::service::{key_form, key_of};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountModelsQuery, AccountOffer, AccountProvider,
    AccountProviderInfo, AccountRef, AccountUsage, AccountUsageQuery, AccountWatch,
    CapabilitiesSource, Credentials, LoginForm, LoginOutcome, LoginPrompter, LoginRequest,
    ModelInfo, ModelListing, ProcessSpawner, RenewReport, RenewRequest, SignedInCheck,
    SignedInQuery, UnknownKind, WatchRequest,
};
use coqui_acp_api::{Bucket, Coverage, Refill, Source, Unit};
use coqui_acp_harness::login::{asked, supervise};
use serde_json::{Value, json};

use crate::account::{self, API_KEY, KIND, LDAP, PASSWORD, SET_KEY, Settings, Who};
use crate::client::{detail, get, post};

/// `login refused: ` with what the server said, when it said something.
fn login_refused(what: &str, reply: &Reply) -> ProviderError {
    match detail(reply) {
        Some(said) => {
            ProviderError::bad_value(&format!("login refused: {what} (the server says: {said})"))
        }
        None => ProviderError::bad_value(&format!("login refused: {what}")),
    }
}

fn unreachable(error: &impl core::fmt::Display) -> ProviderError {
    ProviderError::bad_value(&format!("login refused: {error}"))
}

/// The address and the key of `grant`, read as an account of this kind.
fn key_of_grant(grant: &AccountGrant) -> Result<(String, String), ProviderError> {
    grant.check_id()?;
    if grant.kind != KIND {
        return Err(ProviderError::bad_value(
            "this provider keeps no account of that kind",
        ));
    }
    let settings = Settings::from_value(&grant.settings)
        .map_err(|why| ProviderError::bad_value(&why.to_string()))?;
    let key = grant
        .credentials
        .expose()
        .get(API_KEY)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| ProviderError::bad_value("the account holds no key"))?
        .to_owned();
    Ok((settings.address().to_owned(), key))
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// A time in Unix seconds as RFC 3339 in UTC.
fn rfc3339(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    // The civil date of a day count (Howard Hinnant's algorithm).
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Checks that `key` is accepted by the server's model list.
fn verify(base: &str, key: &str) -> Result<(), ProviderError> {
    let reply = get(&format!("{base}/models"), Some(key)).map_err(|why| unreachable(&why))?;
    match reply.status {
        200..=299 => Ok(()),
        401 | 403 => Err(login_refused(
            "the server did not accept it. The key may be wrong or revoked, API keys may be switched off for the server or for this user, or the server may limit the paths a key can call",
            &reply,
        )),
        other => Err(ProviderError::bad_value(&format!(
            "login refused: the server answered status {other} to its model list"
        ))),
    }
}

/// What the server offers before anyone signs in, from its public `/api/config`.
fn server_offers(base: &str, ldap: bool) -> Result<(), ProviderError> {
    let reply = get(&format!("{base}/config"), None).map_err(|why| unreachable(&why))?;
    if reply.status != 200 || !reply.body.is_object() {
        return Err(ProviderError::bad_value(
            "login refused: this address does not answer as an Open WebUI server does (its /api/config is missing)",
        ));
    }
    let features = reply.body.get("features");
    let on = |name: &str| {
        features
            .and_then(|features| features.get(name))
            .and_then(Value::as_bool)
    };
    if ldap && on("enable_ldap") == Some(false) {
        return Err(ProviderError::bad_value(
            "login refused: this server has no LDAP sign-in; use the email and password method or a key",
        ));
    }
    if !ldap && on("enable_login_form") == Some(false) {
        return Err(ProviderError::bad_value(
            "login refused: this server takes no password sign-in (it signs people in through a browser); make a key in Open WebUI, under Settings, Account, and use the key method",
        ));
    }
    Ok(())
}

/// A session the server made for a person.
struct Session {
    token: String,
    expires_at: Option<i64>,
}

/// Signs in with `user` and `password`, and answers the session, or says in words why there is none.
fn sign_in(base: &str, ldap: bool, user: &str, password: &str) -> Result<Session, ProviderError> {
    let (path, body) = if ldap {
        ("ldap", json!({"user": user, "password": password}))
    } else {
        ("signin", json!({"email": user, "password": password}))
    };
    let reply = post(&format!("{base}/v1/auths/{path}"), None, Some(&body))
        .map_err(|why| unreachable(&why))?;
    match reply.status {
        200..=299 => {}
        400 | 401 => {
            return Err(login_refused(
                if ldap {
                    "the user name or password was not accepted"
                } else {
                    "the email or password was not accepted"
                },
                &reply,
            ));
        }
        403 => {
            return Err(login_refused(
                "the server takes no password sign-in here; make a key in Open WebUI, under Settings, Account, and use the key method",
                &reply,
            ));
        }
        429 => {
            return Err(ProviderError::bad_value(
                "login refused: too many attempts; the server asks you to wait a few minutes",
            ));
        }
        other => {
            return Err(ProviderError::bad_value(&format!(
                "login refused: the server answered status {other}"
            )));
        }
    }
    match reply.body.get("next_step").and_then(Value::as_str) {
        Some("pending") => {
            return Err(ProviderError::bad_value(
                "login refused: the account is waiting for an administrator's approval",
            ));
        }
        Some("enroll" | "verify" | "recover" | "replace") => {
            return Err(ProviderError::bad_value(
                "login refused: the account uses two-factor sign-in, which a program cannot finish; make a key in Open WebUI, under Settings, Account, and use the key method",
            ));
        }
        Some(_) => {
            return Err(ProviderError::bad_value(
                "login refused: the server asks for a step this provider does not know",
            ));
        }
        None => {}
    }
    if reply.body.get("role").and_then(Value::as_str) == Some("pending") {
        return Err(ProviderError::bad_value(
            "login refused: the account is waiting for an administrator's approval",
        ));
    }
    let token = reply
        .body
        .get("token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| {
            ProviderError::bad_value("login refused: the server's answer holds no session")
        })?;
    Ok(Session {
        token: token.to_owned(),
        expires_at: reply.body.get("expires_at").and_then(Value::as_i64),
    })
}

/// Why an account holds a session instead of a key.
#[derive(Clone, Copy)]
enum Why {
    /// The server gives no keys, or not to this person.
    NoKeys,
    /// The account has a key, which the server shows only as a hint (`sk-…1e54`) and never again in full.
    Hidden,
}

/// What a session gets for a program: the account's key, or the session itself where there is no key to hold.
struct Held {
    key: String,
    expires_at: Option<i64>,
    session_only: Option<Why>,
}

fn has_key(reply: &Reply) -> bool {
    reply
        .body
        .get("api_key")
        .and_then(Value::as_str)
        .is_some_and(|key| !key.is_empty())
}

fn session_only(session: &Session, why: Why) -> Held {
    Held {
        key: session.token.clone(),
        expires_at: session.expires_at,
        session_only: Some(why),
    }
}

/// Whether `key` is the hint Open WebUI shows of a key it keeps (`sk-…1e54`): a real key is plain ASCII.
fn is_hint(key: &str) -> bool {
    !key.is_ascii()
}

/// Finds the account's key with `session`, making one only when it has none: making one replaces the one it has, which would
/// end it for every program the person gave it to. Open WebUI answers a read of an existing key with a hint, never the key, so
/// an account that has one keeps the session instead.
fn key_for(base: &str, session: &Session) -> Result<Held, ProviderError> {
    let url = format!("{base}/v1/auths/api_key");
    let bearer = Some(session.token.as_str());
    let existing = get(&url, bearer).map_err(|why| unreachable(&why))?;
    let reply = match existing.status {
        200..=299 if has_key(&existing) => {
            let hint = existing
                .body
                .get("api_key")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if is_hint(hint) {
                return Ok(session_only(session, Why::Hidden));
            }
            existing
        }
        200..=299 | 404 => {
            let made = post(&url, bearer, None).map_err(|why| unreachable(&why))?;
            match made.status {
                200..=299 if has_key(&made) => made,
                403 => return Ok(session_only(session, Why::NoKeys)),
                other => {
                    return Err(ProviderError::bad_value(&format!(
                        "login refused: the server made no key (status {other})"
                    )));
                }
            }
        }
        403 => return Ok(session_only(session, Why::NoKeys)),
        other => {
            return Err(ProviderError::bad_value(&format!(
                "login refused: the server would not give the account's key (status {other})"
            )));
        }
    };
    let key = reply
        .body
        .get("api_key")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok(Held {
        key: key.to_owned(),
        expires_at: None,
        session_only: None,
    })
}

fn host_of(base: &str) -> Option<String> {
    base.split("://")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .map(str::to_owned)
}

/// An Open WebUI server as an account provider.
#[derive(Default, Debug, Clone, Copy, Provider)]
#[provider(
    AccountProvider,
    id = "openwebui_accounts",
    name = "Open WebUI",
    crate = ::coqui_acp_api::guatiao
)]
pub struct OpenWebUiAccounts;

impl coqui_acp_api::AccountProviderOffers for OpenWebUiAccounts {}

impl AccountProvider for OpenWebUiAccounts {
    fn describe(&self) -> Result<AccountProviderInfo, ProviderError> {
        let mut info = AccountProviderInfo::new("Open WebUI");
        info.description = "Accounts on an Open WebUI server, signed in with a key, an email and password or LDAP, for every program that takes the OpenAI Chat Completions or Anthropic Messages API, with the account's models and token totals.".to_owned();
        Ok(info)
    }

    fn offers(&self) -> Result<AccountOffer, ProviderError> {
        Ok(account::offer())
    }

    fn provides(&self, account: AccountRef) -> Result<Vec<String>, ProviderError> {
        account.check_id()?;
        if account.kind != KIND {
            return Err(ProviderError::bad_value(
                "this provider keeps no account of that kind",
            ));
        }
        Ok(account::provides())
    }

    fn login(
        &self,
        request: LoginRequest,
        spawner: Object<dyn ProcessSpawner>,
        prompter: Object<dyn LoginPrompter>,
    ) -> Result<LoginOutcome, ProviderError> {
        let method = request.method.clone();
        if ![SET_KEY, PASSWORD, LDAP].contains(&method.as_str()) {
            return Err(ProviderError::bad_value(
                "Open WebUI has no such way to sign in",
            ));
        }
        let settings = Settings::from_value(&request.inputs)
            .map_err(|why| ProviderError::bad_value(&why.to_string()))?;
        let started = Instant::now();
        let timeout = Duration::from_millis(request.timeout_ms);
        supervise(
            Arc::new(spawner),
            prompter,
            request.timeout_ms,
            Box::new(move |_, prompter, _| {
                let base = settings.address().to_owned();
                let (held, label) = if method == SET_KEY {
                    let form = key_form(
                        "Enter the Open WebUI key",
                        "A key from Open WebUI, under Settings, Account, API keys. It is sent to the address of the account only.",
                    );
                    let answer = asked(prompter.ask(form))?;
                    let key = key_of(&answer)?;
                    verify(&base, &key)?;
                    (
                        Held {
                            key,
                            expires_at: None,
                            session_only: None,
                        },
                        host_of(&base),
                    )
                } else {
                    let ldap = method == LDAP;
                    // The server is asked what it offers before the person types a password, so a wrong address or a server
                    // that signs people in another way is told first.
                    server_offers(&base, ldap)?;
                    let form = LoginForm::new(
                        if ldap {
                            "Sign in to Open WebUI with LDAP"
                        } else {
                            "Sign in to Open WebUI"
                        },
                        account::sign_in_schema(),
                    );
                    let answer = asked(prompter.ask(form))?;
                    if started.elapsed() >= timeout {
                        return Err(ProviderError::gone("login timed out"));
                    }
                    let who = Who::from_value(&answer.values).map_err(|_| {
                        ProviderError::bad_value("login refused: nothing was entered")
                    })?;
                    let user = who.user.trim().to_owned();
                    let password = answer
                        .secrets
                        .expose()
                        .get("password")
                        .unwrap_or_default()
                        .to_owned();
                    if user.is_empty() || password.is_empty() {
                        return Err(ProviderError::bad_value(
                            "login refused: nothing was entered",
                        ));
                    }
                    let session = sign_in(&base, ldap, &user, &password)?;
                    drop(password);
                    let held = key_for(&base, &session)?;
                    verify(&base, &held.key)?;
                    match held.session_only {
                        Some(Why::NoKeys) => {
                            let _ = prompter.say(
                                "This server gives no API keys, so the account holds the session the sign-in made, which ends at a time the server chose. Sign in again then.",
                            );
                        }
                        Some(Why::Hidden) => {
                            let _ = prompter.say(
                                "This Open WebUI account already has an API key, which the server never shows again, and making a new one would end the old one for every program that uses it. So the account holds the session the sign-in made, which ends at a time the server chose: sign in again then, or use the key method with the key from Settings, Account.",
                            );
                        }
                        None => {}
                    }
                    (held, Some(user))
                };
                if started.elapsed() >= timeout {
                    return Err(ProviderError::gone("login timed out"));
                }
                let mut credentials = Credentials::new();
                credentials.insert(API_KEY, held.key);
                let mut outcome = LoginOutcome::new(KIND, credentials);
                outcome.settings = settings.to_value()?;
                outcome.label = label;
                outcome.expires_at = held.expires_at.map(rfc3339);
                outcome.checked = true;
                Ok(outcome)
            }),
        )
    }

    fn renew(
        &self,
        request: RenewRequest,
        spawner: Object<dyn ProcessSpawner>,
    ) -> Result<RenewReport, ProviderError> {
        drop(spawner);
        key_of_grant(&request.account)?;
        Err(ProviderError::unsupported(
            "an Open WebUI key never expires and no password is kept to sign in again: a session that ended is replaced by signing in again",
        ))
    }

    fn watch(
        &self,
        request: WatchRequest,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<Object<dyn AccountWatch>, ProviderError> {
        drop((spawner, keeper));
        request.account.check_id()?;
        if request.account.kind != KIND {
            return Err(ProviderError::bad_value(
                "this provider keeps no account of that kind",
            ));
        }
        Err(ProviderError::unsupported(
            "a key at a server is in no file a program renews, so there is nothing to watch",
        ))
    }

    fn signed_in(&self, _: SignedInQuery) -> Result<SignedInCheck, ProviderError> {
        Err(ProviderError::unsupported(
            "Open WebUI has no login the program keeps for itself",
        ))
    }

    fn usage(
        &self,
        query: AccountUsageQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<AccountUsage, ProviderError> {
        drop((spawner, keeper));
        let (base, key) = key_of_grant(&query.account)?;
        let reply = get(&format!("{base}/v1/users/usage"), Some(&key)).map_err(|why| {
            ProviderError::internal(&format!("the token totals could not be read: {why}"))
        })?;
        let mut usage = match reply.status {
            200..=299 => token_totals(&reply.body, now()).ok_or_else(|| {
                ProviderError::internal(
                    "the server's token totals are not in the shape Open WebUI writes",
                )
            })?,
            401 | 403 => {
                return Err(ProviderError::internal(
                    "the server refused the key (status 401 or 403): the sign-in may have ended",
                ));
            }
            404 | 405 => AccountUsage::unsupported(
                "this Open WebUI does not report a person's token totals (it is older than the version that does)",
            ),
            other => {
                return Err(ProviderError::internal(&format!(
                    "the token totals could not be read: the server answered status {other}"
                )));
            }
        };
        usage.account = Some(query.account.id.clone());
        Ok(usage)
    }

    fn models(
        &self,
        query: AccountModelsQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<ModelListing, ProviderError> {
        drop((spawner, keeper));
        let (base, key) = key_of_grant(&query.account)?;
        Ok(models(&base, &key))
    }
}

/// The token totals of Open WebUI's `GET /api/v1/users/usage` as buckets: no limit, since the server has none to report.
fn token_totals(body: &Value, observed_at: i64) -> Option<AccountUsage> {
    let totals = body.get("totals")?.as_object()?;
    let count =
        |from: &serde_json::Map<String, Value>, name: &str| from.get(name).and_then(Value::as_u64);
    let counter = |id: &str, label: &str, used: u64, models: Coverage, names: Vec<String>| {
        let mut bucket = Bucket::new(id);
        bucket.label = Some(label.to_owned());
        bucket.group = Some("Open WebUI".to_owned());
        bucket.models = models;
        bucket.model_names = names;
        bucket.unit = Unit::Tokens;
        bucket.used = Some(used);
        bucket.refill = Refill::Unknown;
        bucket.observed_at = observed_at;
        bucket.source = Source::Reported;
        bucket
    };
    let mut buckets = Vec::new();
    for (name, id, label) in [
        ("lifetime_tokens", "tokens", "Tokens used"),
        ("input_tokens", "input_tokens", "Input tokens"),
        ("output_tokens", "output_tokens", "Output tokens"),
    ] {
        if let Some(used) = count(totals, name) {
            buckets.push(counter(id, label, used, Coverage::All, Vec::new()));
        }
    }
    for model in body
        .get("top_models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(model) = model.as_object() else {
            continue;
        };
        let (Some(id), Some(used)) = (
            model.get("model_id").and_then(Value::as_str),
            count(model, "total_tokens"),
        ) else {
            continue;
        };
        buckets.push(counter(
            &format!("model:{id}"),
            "Tokens used by the model",
            used,
            Coverage::Only {
                models: vec![id.to_owned()],
            },
            vec![id.to_owned()],
        ));
    }
    let mut usage = AccountUsage::new();
    usage.sources = vec![Source::Reported];
    usage.observed_at = if buckets.is_empty() { 0 } else { observed_at };
    usage.buckets = buckets;
    Some(usage)
}

/// The models the account may use, as `GET /api/models` lists them for it.
fn models(base: &str, key: &str) -> ModelListing {
    let reply = match get(&format!("{base}/models"), Some(key)) {
        Ok(reply) => reply,
        Err(why) => return ModelListing::unavailable(UnknownKind::Failed, why.to_string()),
    };
    match reply.status {
        200..=299 => {}
        401 | 403 => {
            return ModelListing::unavailable(
                UnknownKind::Failed,
                "the server refused the key: sign in again",
            );
        }
        other => {
            return ModelListing::unavailable(
                UnknownKind::Failed,
                format!("the server answered status {other} to its model list"),
            );
        }
    }
    let Some(list) = reply.body.get("data").and_then(Value::as_array) else {
        return ModelListing::unavailable(
            UnknownKind::Failed,
            "the server's model list is not an Open WebUI one (no `data`)",
        );
    };
    let mut seen = BTreeSet::new();
    let mut models = Vec::new();
    for each in list {
        let Some(id) = each.get("id").and_then(Value::as_str) else {
            continue;
        };
        if !seen.insert(id.to_owned()) {
            continue;
        }
        let mut model = ModelInfo::new(id);
        model.name = each
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty() && *name != id)
            .map(str::to_owned);
        let meta = each.get("info").and_then(|info| info.get("meta"));
        model.description = meta
            .and_then(|meta| meta.get("description"))
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned);
        if meta
            .and_then(|meta| meta.get("capabilities"))
            .and_then(|capabilities| capabilities.get("vision"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            model = model.with_capabilities(["image_input"], CapabilitiesSource::Listed);
        }
        models.push(model);
    }
    ModelListing::read("the server's model list", list.len(), models)
}

coqui_acp_api::guatiao::local_providers!(
    id = "coqui-acp-openwebui",
    version = env!("CARGO_PKG_VERSION"),
    providers = [OpenWebUiAccounts]
);

#[cfg(test)]
mod tests {
    use super::rfc3339;

    #[test]
    fn a_time_is_written_as_rfc_3339() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_794_859_200), "2026-11-16T20:00:00Z");
        assert_eq!(rfc3339(1_709_164_800), "2024-02-29T00:00:00Z");
    }
}

#[cfg(test)]
mod name_tests {
    use coqui_acp_api::guatiao::library::Registry;

    mod only_this {
        use super::super::OpenWebUiAccounts;
        coqui_acp_api::guatiao::local_providers!(
            id = "name-test",
            version = "0",
            providers = [OpenWebUiAccounts]
        );
    }

    #[test]
    fn the_provider_states_the_name_people_know() {
        let mut registry = Registry::new("test", "0");
        registry
            .register_local("name-test", only_this::library)
            .expect("registers");
        let provider = registry.provider("openwebui_accounts").expect("offered");
        assert_eq!(provider.display_name(), "Open WebUI");
    }

    #[test]
    fn no_way_to_sign_in_is_described_for_somebody_who_writes_programs() {
        for method in crate::account::offer().logins {
            let words = method.description;
            assert!(
                !words.contains('`') && !words.contains("your application"),
                "{}: {words}",
                method.id
            );
        }
    }
}
