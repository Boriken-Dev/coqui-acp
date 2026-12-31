//! The account provider of an Anthropic API key.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a clock is std's"
)]

use alloc::sync::Arc;
use core::time::Duration;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use coqui_acp_api::guatiao::ToValue as _;
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::guatiao::{Provider, Status};
use coqui_acp_api::key_usage::{KeySources, read_key};
use coqui_acp_api::reader::ReadError;
use coqui_acp_api::service::{anthropic_models, key_form, key_of};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountModelsQuery, AccountOffer, AccountProvider,
    AccountProviderInfo, AccountRef, AccountUsage, AccountUsageQuery, AccountWatch, Credentials,
    LoginOutcome, LoginPrompter, LoginRequest, ModelListing, ProcessSpawner, RenewReport,
    RenewRequest, SignedInCheck, SignedInQuery, WatchRequest,
};
use coqui_acp_harness::login::{asked, supervise};

use crate::account::{self, API_KEY, KIND, SET_KEY, Settings};

/// The version header every Anthropic API request carries.
const API_VERSION: &str = "2023-06-01";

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

/// An Anthropic API key as an account.
#[derive(Default, Debug, Clone, Copy, Provider)]
#[provider(
    AccountProvider,
    id = "anthropic_accounts",
    name = "Anthropic API key",
    crate = ::coqui_acp_api::guatiao
)]
pub struct AnthropicAccounts;

impl coqui_acp_api::AccountProviderOffers for AnthropicAccounts {}

impl AccountProvider for AnthropicAccounts {
    fn describe(&self) -> Result<AccountProviderInfo, ProviderError> {
        let mut info = AccountProviderInfo::new("Anthropic");
        info.description = "Accounts on an Anthropic API key, for Claude Code and every other program that takes the Anthropic API, with the key's models and rate limits.".to_owned();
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
        if request.method != SET_KEY {
            return Err(ProviderError::bad_value(
                "Anthropic has no such way to sign in",
            ));
        }
        let settings = Settings::from_value(&request.inputs)
            .map_err(|why| ProviderError::bad_value(&why.to_string()))?;
        let form = key_form(
            "Enter the Anthropic API key",
            "The key is sent to the address of the account only.",
        );
        let started = Instant::now();
        let timeout = Duration::from_millis(request.timeout_ms);
        supervise(
            Arc::new(spawner),
            prompter,
            request.timeout_ms,
            Box::new(move |_, prompter, _| {
                let answer = asked(prompter.ask(form))?;
                if started.elapsed() >= timeout {
                    return Err(ProviderError::gone("login timed out"));
                }
                let mut credentials = Credentials::new();
                credentials.insert(API_KEY, key_of(&answer)?);
                let mut outcome = LoginOutcome::new(KIND, credentials);
                outcome.settings = settings.to_value()?;
                outcome.label = settings.base_url.as_deref().and_then(|url| {
                    url.split("://")
                        .nth(1)
                        .and_then(|rest| rest.split('/').next())
                        .map(str::to_owned)
                });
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
            "an API key is replaced by entering a new key",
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
            "an API key is in no file a program renews, so there is nothing to watch",
        ))
    }

    fn signed_in(&self, _: SignedInQuery) -> Result<SignedInCheck, ProviderError> {
        Err(ProviderError::unsupported(
            "an API key has no login the program keeps for itself",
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
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
            });
        let base = base.trim_end_matches('/');
        let headers = [
            ("x-api-key", key.as_str()),
            ("anthropic-version", API_VERSION),
        ];
        let url = format!("{base}/v1/models?limit=1");
        let mut sources = KeySources::new(&url, &headers, now);
        // Anthropic's own address has no key-information route; a gateway behind a `base_url` may.
        if Settings::from_value(&query.account.settings)
            .map_err(|why| ProviderError::bad_value(&why.to_string()))?
            .base_url
            .is_some()
        {
            sources = sources.gateway(base, &key);
        }
        match read_key(&sources) {
            Ok(mut report) => {
                report.account = Some(query.account.id.clone());
                Ok(AccountUsage::from_report(report))
            }
            Err(ReadError::Status(401 | 403)) => Err(ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                "the provider refused the key (status 401 or 403)",
            )),
            Err(why) => Err(ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                &format!("the key's rate limits could not be read: {why}"),
            )),
        }
    }

    fn models(
        &self,
        query: AccountModelsQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<ModelListing, ProviderError> {
        drop((spawner, keeper));
        let (base, key) = key_of_grant(&query.account)?;
        Ok(anthropic_models(&base, &key, false))
    }
}

coqui_acp_api::guatiao::local_providers!(
    id = "coqui-acp-anthropic",
    version = env!("CARGO_PKG_VERSION"),
    providers = [AnthropicAccounts]
);

#[cfg(test)]
mod name_tests {
    use coqui_acp_api::guatiao::library::Registry;

    mod only_this {
        use super::super::AnthropicAccounts;
        coqui_acp_api::guatiao::local_providers!(
            id = "name-test",
            version = "0",
            providers = [AnthropicAccounts]
        );
    }

    #[test]
    fn the_provider_states_the_name_people_know() {
        let mut registry = Registry::new("test", "0");
        registry
            .register_local("name-test", only_this::library)
            .expect("registers");
        let provider = registry.provider("anthropic_accounts").expect("offered");
        assert_eq!(provider.display_name(), "Anthropic API key");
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
