//! The account of an Open WebUI server: what the person names, and the kind and sign-in methods that say so to a host.
//!
//! The kind provides `openai-api` and `anthropic-api`, both at the account's address, which ends in `/api`. Its one credential is
//! `api_key`: a key Open WebUI made, or, where the server hands out none or the account already has one, the session token a sign-in returned.

use alloc::string::String;
use alloc::vec::Vec;

use coqui_acp_api::guatiao::{FromValue, Schema, ToValue, Value};
use coqui_acp_api::service::{AddressError, check_address};
use coqui_acp_api::standard::{ANTHROPIC_API, OPENAI_API};
use coqui_acp_api::{
    ASK, AUTH, AccountKindInfo, AccountOffer, EndpointSlot, LoginMethodInfo, MODEL_API,
};

/// The id of the account kind.
pub const KIND: &str = "openwebui";

/// The sign-in that takes a key the person made in Open WebUI.
pub const SET_KEY: &str = "openwebui-key";

/// The sign-in with an email and password.
pub const PASSWORD: &str = "openwebui-password";

/// The sign-in through the server's LDAP.
pub const LDAP: &str = "openwebui-ldap";

/// The key of the credentials that holds the key (or session token) a program sends.
pub const API_KEY: &str = "api_key";

/// The setting that holds the address the key is sent to.
pub const BASE_URL: &str = "base_url";

/// The path of the server's API under its address.
pub const API_PATH: &str = "/api";

/// The settings of an account: where the key is sent.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct Settings {
    /// The server's address, which `from_value` completes with `/api`.
    #[schema(
        title = "Address",
        description = "The Open WebUI server, such as `https://chat.example.com`. Programs are given its `/api`.",
        format = "uri",
        destination = "origin"
    )]
    pub base_url: String,
}

/// The settings and the key of an account: what the kind's schema describes.
#[derive(Schema)]
#[expect(
    dead_code,
    reason = "a form is only its schema: the derive reads the fields"
)]
#[map(crate = ::coqui_acp_api::guatiao)]
struct Form {
    /// The key Open WebUI made, or the session a sign-in returned.
    #[schema(title = "Key", sensitive)]
    api_key: String,
    #[map(flatten)]
    settings: Settings,
}

/// What a sign-in with an identity and a password asks.
#[derive(Schema)]
#[expect(
    dead_code,
    reason = "a form is only its schema: the derive reads the fields"
)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub(crate) struct SignInForm {
    /// The email, or the LDAP user name.
    #[schema(title = "Email or user name")]
    pub(crate) user: String,
    /// The password.
    #[schema(title = "Password", sensitive)]
    pub(crate) password: String,
}

/// The non-secret part of the answer to a [`SignInForm`].
#[derive(FromValue)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub(crate) struct Who {
    pub(crate) user: String,
}

/// Why an account's settings could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The settings are not the shape the kind takes: a key it lacks, a value that is not text.
    Shape(String),
    /// The address is not one a key may be sent to.
    InvalidAddress(AddressError),
    /// The address carries a query or a fragment, which no API address does.
    QueryOrFragment,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Shape(why) => write!(f, "the settings are refused: {why}"),
            Self::InvalidAddress(error) => error.fmt(f),
            Self::QueryOrFragment => f.write_str("the address has a query or a fragment"),
        }
    }
}

impl core::error::Error for Error {}

/// What a person typed as the server's address, as the one form the account keeps: the server's address, any path it is served
/// under, and `/api`. `https://host`, `https://host/`, `https://host/api` and `https://host/api/v1` are the same account.
///
/// # Errors
///
/// An address that is not `http(s)` with a host and no login in it, or that has a query or fragment.
pub fn api_address(typed: &str) -> Result<String, Error> {
    let typed = typed.trim();
    check_address(typed).map_err(Error::InvalidAddress)?;
    if typed.contains(['?', '#']) {
        return Err(Error::QueryOrFragment);
    }
    let mut root = typed.trim_end_matches('/');
    root = root.strip_suffix("/v1").unwrap_or(root);
    root = root.trim_end_matches('/');
    root = root.strip_suffix(API_PATH).unwrap_or(root);
    Ok(format!("{}{API_PATH}", root.trim_end_matches('/')))
}

impl Settings {
    /// Reads the settings from a table, completing the address to the API's.
    ///
    /// # Errors
    ///
    /// A value that is not text, a key the kind lacks, or an address [`api_address`] refuses.
    pub fn from_value(table: &Value) -> Result<Self, Error> {
        let written = <Self as FromValue>::from_value(table)
            .map_err(|error| Error::Shape(error.to_string()))?;
        Ok(Self {
            base_url: api_address(&written.base_url)?,
        })
    }

    /// The address the key is sent to: the server's `/api`.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.base_url
    }
}

/// The schema of the account's settings, and of its key.
///
/// # Panics
///
/// Never: the schema of a derived type builds.
#[must_use]
pub fn settings_schema() -> Value {
    Form::schema().expect("a derived schema builds")
}

/// What a sign-in asks before it runs: the address.
///
/// # Panics
///
/// Never: the schema of a derived type builds.
#[must_use]
pub fn inputs_schema() -> Value {
    Settings::schema().expect("a derived schema builds")
}

/// The form a sign-in with an identity and a password shows.
///
/// # Panics
///
/// Never: the schema of a derived type builds.
#[must_use]
pub(crate) fn sign_in_schema() -> Value {
    SignInForm::schema().expect("a derived schema builds")
}

/// The standards the kind provides.
#[must_use]
pub fn provides() -> Vec<String> {
    vec![OPENAI_API.to_owned(), ANTHROPIC_API.to_owned()]
}

fn method(id: &str, title: &str, description: &str) -> LoginMethodInfo {
    let mut method = LoginMethodInfo::new(id, title, KIND);
    method.description = description.to_owned();
    method.inputs = inputs_schema();
    method.steps = vec![ASK.to_owned()];
    method.remote = true;
    method
}

/// The kind and the ways to make an account of it.
#[must_use]
pub fn offer() -> AccountOffer {
    let mut kind = AccountKindInfo::new(KIND, "Open WebUI").key(true);
    kind.description = "An Open WebUI server, as the OpenAI Chat Completions and Anthropic Messages APIs under its `/api`: the models the person may use there, workspace models and connections together, with their workspace settings applied. The OpenAI Responses API (Codex) is not served there.".to_owned();
    kind.settings = settings_schema();
    kind.endpoints = vec![
        EndpointSlot::new(MODEL_API).key(BASE_URL),
        EndpointSlot::new(AUTH).key(BASE_URL),
    ];
    kind.history_portable = true;
    kind.provides = provides();
    kind.notices = vec![
        "the key is sent to the address named here, in the environment of every program that runs on the account".to_owned(),
        "the key is the one Open WebUI shows in Settings, Account: revoking it there ends it everywhere".to_owned(),
    ];
    let mut offer = AccountOffer::new();
    offer.kinds = vec![kind];
    offer.logins = vec![
        method(
            SET_KEY,
            "Use an Open WebUI key",
            "Takes a key made in Open WebUI (Settings, Account, API keys), asked in the form only your application reads and kept as a secret. This is the way in for a server that signs people in only through a browser (single sign-on), and for an account with two-factor sign-in.",
        ),
        method(
            PASSWORD,
            "Sign in with email and password",
            "Signs in once and keeps an API key, which the server makes when the account has none; the password is not kept. Where the server gives no keys, or the account already has one (the server never shows it again), the session it returns is kept until it ends.",
        ),
        method(
            LDAP,
            "Sign in with LDAP",
            "As the email and password sign-in, with the user name and password of the server's LDAP, where it has one.",
        ),
    ];
    offer.usage = vec![KIND.to_owned()];
    offer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kind_provides_both_apis_and_has_three_ways_in() {
        let offer = offer();
        let kind = offer.kind(KIND).expect("the kind");
        assert_eq!(kind.provides, [OPENAI_API, ANTHROPIC_API]);
        assert!(!kind.renews && !kind.rotates && !kind.state_dir);
        assert_eq!(offer.usage, [KIND]);
        let ids: Vec<&str> = offer.logins.iter().map(|way| way.id.as_str()).collect();
        assert_eq!(ids, [SET_KEY, PASSWORD, LDAP]);
        assert!(offer.logins.iter().all(|way| way.produces == KIND));
    }

    #[test]
    fn every_spelling_of_the_address_is_the_same_account() {
        for typed in [
            "https://chat.example.com",
            " https://chat.example.com/ ",
            "https://chat.example.com/api",
            "https://chat.example.com/api/",
            "https://chat.example.com/api/v1",
        ] {
            assert_eq!(
                api_address(typed).as_deref(),
                Ok("https://chat.example.com/api")
            );
        }
        assert_eq!(
            api_address("https://example.com/webui/api/v1").as_deref(),
            Ok("https://example.com/webui/api")
        );
    }

    #[test]
    fn an_address_with_a_login_a_query_or_no_web_scheme_is_refused() {
        assert!(matches!(
            api_address("https://me:secret@chat.example.com"),
            Err(Error::InvalidAddress(AddressError::HasCredentials))
        ));
        assert_eq!(
            api_address("https://chat.example.com/?a=b"),
            Err(Error::QueryOrFragment)
        );
        assert!(api_address("ftp://chat.example.com").is_err());
    }
}

#[cfg(test)]
mod destination_tests {
    use coqui_acp_api::guatiao::schema::{SchemaRef, UnredactError, inline_refs, unredact};
    use coqui_acp_api::guatiao::{Map, Value};

    fn table(address: &str, key: &str) -> Value {
        let mut table = Map::new();
        table.set("base_url", address);
        table.set("api_key", key);
        table.into()
    }

    #[test]
    fn a_changed_address_asks_for_the_key_again() {
        let schema = inline_refs(&super::settings_schema()).expect("the schema's references");
        let schema = SchemaRef::new(&schema).expect("a schema");
        let stored = table("https://one.example/api", "kept");
        // Another path of the same server keeps the key.
        let same = unredact(
            schema,
            &table("https://one.example/other", "***"),
            &stored,
            "***",
        )
        .expect("the same server");
        assert_eq!(same, table("https://one.example/other", "kept"));
        for changed in [
            "https://two.example/api",
            "http://one.example/api",
            "https://one.example:8443/api",
        ] {
            match unredact(schema, &table(changed, "***"), &stored, "***") {
                Err(UnredactError::Refused(bound)) => {
                    let named: Vec<_> = bound
                        .iter()
                        .map(|bound| (bound.key.as_str(), bound.by.as_deref()))
                        .collect();
                    assert_eq!(named, [("api_key", Some("base_url"))], "{changed}");
                }
                other => panic!("{changed}: {other:?}"),
            }
        }
    }
}
