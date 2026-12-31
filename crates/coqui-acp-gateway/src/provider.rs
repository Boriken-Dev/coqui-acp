//! Signs in with a gateway key and reads its models.
#![allow(clippy::std_instead_of_core, reason = "a clock is std's")]

use alloc::string::{String, ToString as _};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::time::Duration;
use std::time::Instant;

use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::guatiao::{Provider, ToValue};
use coqui_acp_api::service::{CREDENTIAL, anthropic_models, key_form, key_of, openai_models};
use coqui_acp_api::standard::{ANTHROPIC_API, OPENAI_API};
use coqui_acp_api::{
    AccountKeeper, AccountModelsQuery, AccountOffer, AccountProvider, AccountProviderInfo,
    AccountRef, AccountUsage, AccountUsageQuery, AccountWatch, Credentials, LoginOutcome,
    LoginPrompter, LoginRequest, ModelListing, ProcessSpawner, RenewReport, RenewRequest,
    WatchRequest,
};
use coqui_acp_harness::login::{asked, supervise};

use crate::account::{ACCOUNT_KIND, Settings, offer};

const AUTH_TOKEN_CREDENTIAL: &str = "auth_token";

fn check_kind(kind: &str) -> Result<(), ProviderError> {
    if kind == ACCOUNT_KIND {
        Ok(())
    } else {
        Err(ProviderError::bad_value(
            "this provider keeps no account of that kind",
        ))
    }
}

/// The accounts that name an address and a key: the standards the address speaks are the account's own.
#[derive(Default, Debug, Clone, Copy, Provider)]
#[provider(
    AccountProvider,
    id = "api_gateway_accounts",
    name = "Another gateway",
    crate = ::coqui_acp_api::guatiao
)]
pub struct ApiGatewayAccounts;

impl coqui_acp_api::AccountProviderOffers for ApiGatewayAccounts {}

impl AccountProvider for ApiGatewayAccounts {
    fn describe(&self) -> Result<AccountProviderInfo, ProviderError> {
        let mut info = AccountProviderInfo::new("API gateway");
        info.description = "Accounts that name an address and a key and the standards the address speaks, for any gateway or proxy.".to_owned();
        Ok(info)
    }

    fn offers(&self) -> Result<AccountOffer, ProviderError> {
        Ok(offer())
    }

    fn provides(&self, account: AccountRef) -> Result<Vec<String>, ProviderError> {
        account.check_id()?;
        check_kind(&account.kind)?;
        // The account's own list: the address speaks whichever standards the person named.
        Ok(Settings::from_value(&account.settings)
            .map_err(|error| ProviderError::bad_value(&error.to_string()))?
            .standards)
    }

    fn login(
        &self,
        request: LoginRequest,
        spawner: Object<dyn ProcessSpawner>,
        prompter: Object<dyn LoginPrompter>,
    ) -> Result<LoginOutcome, ProviderError> {
        if request.method != ACCOUNT_KIND {
            return Err(ProviderError::bad_value(
                "an API gateway has no such way to sign in",
            ));
        }
        let settings = Settings::from_value(&request.inputs)
            .map_err(|error| ProviderError::bad_value(&error.to_string()))?;
        let label = settings
            .base_url
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .map(str::to_owned);
        let form = key_form(
            &format!(
                "Enter the key for {}",
                label.as_deref().unwrap_or("the gateway")
            ),
            "The key the gateway gave you. It is sent to that address only.",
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
                let mut outcome = LoginOutcome::new(ACCOUNT_KIND, credentials);
                outcome.settings = settings.to_value()?;
                outcome.label = label;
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
        request.account.check_id()?;
        check_kind(&request.account.kind)?;
        Err(ProviderError::unsupported(
            "a key you were given is not renewed here",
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
        check_kind(&request.account.kind)?;
        Err(ProviderError::unsupported(
            "a gateway key has no login to watch",
        ))
    }

    fn usage(
        &self,
        query: AccountUsageQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<AccountUsage, ProviderError> {
        drop((spawner, keeper));
        query.account.check_id()?;
        check_kind(&query.account.kind)?;
        let mut usage = AccountUsage::unsupported(
            "a gateway of unknown make reports no plan limits through a standard API",
        );
        usage.account = Some(query.account.id);
        Ok(usage)
    }

    fn signed_in(
        &self,
        _: coqui_acp_api::SignedInQuery,
    ) -> Result<coqui_acp_api::SignedInCheck, ProviderError> {
        Err(ProviderError::unsupported(
            "an address keeps no login of its own: it is signed in by its key",
        ))
    }

    fn models(
        &self,
        query: AccountModelsQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<ModelListing, ProviderError> {
        drop((spawner, keeper));
        let grant = query.account;
        grant.check_id()?;
        check_kind(&grant.kind)?;
        let standard = if grant.provides.iter().any(|each| each == OPENAI_API) {
            OPENAI_API
        } else if grant.provides.iter().any(|each| each == ANTHROPIC_API) {
            ANTHROPIC_API
        } else {
            return Ok(ModelListing::unknown(format!(
                "the address's models are listed through the OpenAI or Anthropic API, and this account is used as {}",
                if grant.provides.is_empty() {
                    "no standard".to_owned()
                } else {
                    grant.provides.join(", ")
                }
            )));
        };
        let settings = Settings::from_value_or(&grant.settings, &grant.provides)
            .map_err(|error| ProviderError::bad_value(&error.to_string()))?;
        let key = grant
            .credentials
            .expose()
            .get(CREDENTIAL)
            .ok_or_else(|| ProviderError::bad_value("the account holds no key"))?
            .to_string();
        let address = settings.address_for(standard);
        if standard == ANTHROPIC_API {
            let bearer = settings
                .by_standard
                .get(standard)
                .and_then(|entry| entry.credential.as_deref())
                == Some(AUTH_TOKEN_CREDENTIAL);
            Ok(anthropic_models(address, &key, bearer))
        } else {
            Ok(openai_models(address, &key))
        }
    }
}

coqui_acp_api::guatiao::local_providers!(
    id = "coqui-acp-gateway",
    version = env!("CARGO_PKG_VERSION"),
    providers = [ApiGatewayAccounts]
);

#[cfg(test)]
mod name_tests {
    use coqui_acp_api::guatiao::library::Registry;

    mod only_this {
        use super::super::ApiGatewayAccounts;
        coqui_acp_api::guatiao::local_providers!(
            id = "name-test",
            version = "0",
            providers = [ApiGatewayAccounts]
        );
    }

    #[test]
    fn the_provider_states_the_name_people_know() {
        let mut registry = Registry::new("test", "0");
        registry
            .register_local("name-test", only_this::library)
            .expect("registers");
        let provider = registry.provider("api_gateway_accounts").expect("offered");
        assert_eq!(provider.display_name(), "Another gateway");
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
