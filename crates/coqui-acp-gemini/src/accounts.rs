//! Sign-in and models for a Gemini API-key account.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a clock is std's"
)]

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::time::Duration;
use std::time::Instant;

use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::guatiao::{Provider, Status};
use coqui_acp_api::service::{key_form, key_of};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountModelsQuery, AccountOffer, AccountProvider,
    AccountProviderInfo, AccountRef, AccountUsage, AccountUsageQuery, AccountWatch, Credentials,
    LoginOutcome, LoginPrompter, LoginRequest, ModelListing, ProcessSpawner, RenewReport,
    RenewRequest, SignedInCheck, SignedInQuery, WatchRequest,
};
use coqui_acp_harness::login::{asked, supervise};

use crate::CREDENTIAL;
use crate::account::{self, KIND, SET_KEY};
use crate::models::models;

fn check_kind(kind: &str) -> Result<(), ProviderError> {
    if kind != KIND {
        return Err(ProviderError::bad_value(
            "this provider keeps no account of that kind",
        ));
    }
    Ok(())
}

fn key_of_grant(grant: &AccountGrant) -> Result<&str, ProviderError> {
    grant.check_id()?;
    check_kind(&grant.kind)?;
    grant
        .credentials
        .expose()
        .get(CREDENTIAL)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| ProviderError::bad_value("the account holds no key"))
}

/// The `gemini_api_accounts` provider for keys that provide the Gemini API.
#[derive(Default, Debug, Clone, Copy, Provider)]
#[provider(
    AccountProvider,
    id = "gemini_api_accounts",
    name = "Gemini API key",
    crate = ::coqui_acp_api::guatiao
)]
pub struct GeminiAccounts;

impl coqui_acp_api::AccountProviderOffers for GeminiAccounts {}

impl AccountProvider for GeminiAccounts {
    fn describe(&self) -> Result<AccountProviderInfo, ProviderError> {
        let mut info = AccountProviderInfo::new("Gemini");
        info.description =
            "Gemini API keys for programs that take the Gemini API, with the key's models."
                .to_owned();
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
                "Gemini has no such way to sign in",
            ));
        }
        let form = key_form(
            "Enter the Gemini API key",
            "The key is sent to the Gemini API only.",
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
                Ok(LoginOutcome::new(KIND, credentials))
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
        key_of_grant(&query.account)?;
        let mut usage = AccountUsage::unsupported("the Gemini API reports no limits for a key");
        usage.account = Some(query.account.id);
        Ok(usage)
    }

    fn models(
        &self,
        query: AccountModelsQuery,
        _spawner: Object<dyn ProcessSpawner>,
        _keeper: Object<dyn AccountKeeper>,
    ) -> Result<ModelListing, ProviderError> {
        Ok(models(key_of_grant(&query.account)?))
    }
}

#[cfg(test)]
mod name_tests {
    use coqui_acp_api::guatiao::library::Registry;

    mod only_this {
        use super::super::GeminiAccounts;
        coqui_acp_api::guatiao::local_providers!(
            id = "name-test",
            version = "0",
            providers = [GeminiAccounts]
        );
    }

    #[test]
    fn the_provider_states_the_name_people_know() {
        let mut registry = Registry::new("test", "0");
        registry
            .register_local("name-test", only_this::library)
            .expect("registers");
        let provider = registry.provider("gemini_api_accounts").expect("offered");
        assert_eq!(provider.display_name(), "Gemini API key");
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
