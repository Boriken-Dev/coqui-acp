//! Sign-in, models and usage for an OpenAI API-key account.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a clock is std's"
)]

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::time::Duration;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::guatiao::{Provider, Status, ToValue as _};
use coqui_acp_api::key_usage::{KeySources, read_key};
use coqui_acp_api::reader::ReadError;
use coqui_acp_api::service::{key_form, key_of, models_url, openai_models};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountModelsQuery, AccountOffer, AccountProvider,
    AccountProviderInfo, AccountRef, AccountUsage, AccountUsageQuery, AccountWatch, Credentials,
    LoginOutcome, LoginPrompter, LoginRequest, ModelListing, ProcessSpawner, RenewReport,
    RenewRequest, SignedInCheck, SignedInQuery, WatchRequest,
};
use coqui_acp_harness::login::{asked, supervise};

use crate::account::{self, KIND, SET_KEY, Settings};
use crate::{ADDRESS, CREDENTIAL};

fn check_kind(kind: &str) -> Result<(), ProviderError> {
    if kind != KIND {
        return Err(ProviderError::bad_value(
            "this provider keeps no account of that kind",
        ));
    }
    Ok(())
}

fn key_of_grant(grant: &AccountGrant) -> Result<(Settings, &str), ProviderError> {
    grant.check_id()?;
    check_kind(&grant.kind)?;
    let settings = Settings::read(&grant.settings)?;
    let key = grant
        .credentials
        .expose()
        .get(CREDENTIAL)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| ProviderError::bad_value("the account holds no key"))?;
    Ok((settings, key))
}

/// The `openai_accounts` provider for keys that provide the OpenAI API.
#[derive(Default, Debug, Clone, Copy, Provider)]
#[provider(
    AccountProvider,
    id = "openai_accounts",
    name = "OpenAI API key",
    crate = ::coqui_acp_api::guatiao
)]
pub struct OpenAiAccounts;

impl coqui_acp_api::AccountProviderOffers for OpenAiAccounts {}

impl AccountProvider for OpenAiAccounts {
    fn describe(&self) -> Result<AccountProviderInfo, ProviderError> {
        let mut info = AccountProviderInfo::new("OpenAI");
        info.description = "OpenAI API keys for Codex and other programs that take the OpenAI API, with the key's models and rate limits.".to_owned();
        Ok(info)
    }

    fn offers(&self) -> Result<AccountOffer, ProviderError> {
        Ok(account::offer())
    }

    fn provides(&self, account: AccountRef) -> Result<Vec<String>, ProviderError> {
        account.check_id()?;
        check_kind(&account.kind)?;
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
                "OpenAI has no such way to sign in",
            ));
        }
        let settings = Settings::read(&request.inputs)?;
        let form = key_form(
            "Enter the OpenAI API key",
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
                credentials.insert(CREDENTIAL, key_of(&answer)?);
                let mut outcome = LoginOutcome::new(KIND, credentials);
                outcome.settings = settings.to_value()?;
                outcome.label = settings.label();
                Ok(outcome)
            }),
        )
    }

    fn renew(
        &self,
        request: RenewRequest,
        _spawner: Object<dyn ProcessSpawner>,
    ) -> Result<RenewReport, ProviderError> {
        key_of_grant(&request.account)?;
        Err(ProviderError::new(
            Status::GUATIAO_ERR_UNSUPPORTED,
            "an API key is replaced by entering a new key",
        ))
    }

    fn watch(
        &self,
        request: WatchRequest,
        _spawner: Object<dyn ProcessSpawner>,
        _keeper: Object<dyn AccountKeeper>,
    ) -> Result<Object<dyn AccountWatch>, ProviderError> {
        request.account.check_id()?;
        check_kind(&request.account.kind)?;
        Err(ProviderError::new(
            Status::GUATIAO_ERR_UNSUPPORTED,
            "an API key has no login file to watch",
        ))
    }

    fn signed_in(&self, _: SignedInQuery) -> Result<SignedInCheck, ProviderError> {
        Err(ProviderError::new(
            Status::GUATIAO_ERR_UNSUPPORTED,
            "an API key has no login the program keeps for itself",
        ))
    }

    fn usage(
        &self,
        query: AccountUsageQuery,
        _spawner: Object<dyn ProcessSpawner>,
        _keeper: Object<dyn AccountKeeper>,
    ) -> Result<AccountUsage, ProviderError> {
        let (settings, key) = key_of_grant(&query.account)?;
        let base = settings.address();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
            });
        let bearer = format!("Bearer {key}");
        let headers = [("Authorization", bearer.as_str())];
        let url = models_url(base);
        let mut sources = KeySources::new(&url, &headers, now);
        if base != ADDRESS {
            sources = sources.gateway(base, key);
        }
        match read_key(&sources) {
            Ok(mut report) => {
                report.account = Some(query.account.id);
                Ok(AccountUsage::from_report(report))
            }
            Err(ReadError::Status(code @ (401 | 403))) => Err(ProviderError::new(
                Status::GUATIAO_ERR_GONE,
                &format!("the provider refused the key (status {code})"),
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
        _spawner: Object<dyn ProcessSpawner>,
        _keeper: Object<dyn AccountKeeper>,
    ) -> Result<ModelListing, ProviderError> {
        let (settings, key) = key_of_grant(&query.account)?;
        Ok(openai_models(settings.address(), key))
    }
}

#[cfg(test)]
mod name_tests {
    use coqui_acp_api::guatiao::library::Registry;

    mod only_this {
        use super::super::OpenAiAccounts;
        coqui_acp_api::guatiao::local_providers!(
            id = "name-test",
            version = "0",
            providers = [OpenAiAccounts]
        );
    }

    #[test]
    fn the_provider_states_the_name_people_know() {
        let mut registry = Registry::new("test", "0");
        registry
            .register_local("name-test", only_this::library)
            .expect("registers");
        let provider = registry.provider("openai_accounts").expect("offered");
        assert_eq!(provider.display_name(), "OpenAI API key");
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
