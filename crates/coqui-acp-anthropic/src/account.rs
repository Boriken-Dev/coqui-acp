//! The account of an Anthropic API key: what the person names, and the kind and sign-in method that say so to a host.
//!
//! The kind provides `anthropic-api`. Its one credential is `api_key`, which no setting holds; its one setting is the address the
//! key is sent to, which is Anthropic's own when absent.

use alloc::string::String;
use alloc::vec::Vec;

use coqui_acp_api::guatiao::{FromValue, Schema, ToValue, Value};
use coqui_acp_api::service::check_address;
use coqui_acp_api::standard::ANTHROPIC_API;
use coqui_acp_api::{AccountKindInfo, AccountOffer, EndpointSlot, LoginMethodInfo, MODEL_API};

/// The id of the account kind.
pub const KIND: &str = "anthropic-api-key";

/// The sign-in that takes a key.
pub const SET_KEY: &str = "api-key";

/// The key of the credentials that holds the key a program sends.
pub const API_KEY: &str = "api_key";

/// The setting that holds the address the key is sent to.
pub const BASE_URL: &str = "base_url";

/// Anthropic's own address, where the key goes when the account names none.
pub const ADDRESS: &str = "https://api.anthropic.com";

/// The settings of an account: where the key is sent.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq, Default)]
#[map(crate = ::coqui_acp_api::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct Settings {
    /// An Anthropic-API address in place of Anthropic's own, such as a gateway's.
    #[schema(
        title = "Address",
        description = "Where the key is sent, in place of `https://api.anthropic.com`: a gateway that serves the Anthropic Messages API. Leave empty for Anthropic.",
        format = "uri",
        destination = "origin"
    )]
    pub base_url: Option<String>,
}

/// The settings and the key of an account: what the kind's schema describes.
#[derive(Schema)]
#[expect(
    dead_code,
    reason = "a form is only its schema: the derive reads the fields"
)]
#[map(crate = ::coqui_acp_api::guatiao)]
struct Form {
    /// The Anthropic API key.
    #[schema(title = "Key", sensitive)]
    api_key: String,
    #[map(flatten)]
    settings: Settings,
}

/// Why an account's settings could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The settings are not the shape the kind takes: a key it lacks, a value that is not text.
    Shape(String),
    /// The address is not one a key may be sent to.
    InvalidAddress(coqui_acp_api::service::AddressError),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Shape(why) => write!(f, "the settings are refused: {why}"),
            Self::InvalidAddress(error) => error.fmt(f),
        }
    }
}

impl core::error::Error for Error {}

impl Settings {
    /// Reads the settings from a table. An empty or absent address is Anthropic's own; a trailing `/` is dropped.
    ///
    /// # Errors
    ///
    /// A value that is not text, a key the kind lacks, or an address that is not `http(s)` with a host and no login in it.
    pub fn from_value(table: &Value) -> Result<Self, Error> {
        let written = <Self as FromValue>::from_value(table)
            .map_err(|error| Error::Shape(error.to_string()))?;
        let base_url = match written
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
        {
            Some(given) => {
                check_address(given).map_err(Error::InvalidAddress)?;
                Some(given.trim_end_matches('/').to_owned())
            }
            None => None,
        };
        Ok(Self { base_url })
    }

    /// The address the key is sent to.
    #[must_use]
    pub fn address(&self) -> &str {
        self.base_url.as_deref().unwrap_or(ADDRESS)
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

/// The standards the kind provides.
#[must_use]
pub fn provides() -> Vec<String> {
    vec![ANTHROPIC_API.to_owned()]
}

/// The kind and the one way to make an account of it.
#[must_use]
pub fn offer() -> AccountOffer {
    let mut kind = AccountKindInfo::new(KIND, "Anthropic API key").key(true);
    kind.description = "A key for the Anthropic API, read by Claude Code and any other program that takes the Anthropic Messages API; it takes the place of a subscription login.".to_owned();
    kind.settings = settings_schema();
    kind.endpoints = vec![
        EndpointSlot::new(MODEL_API)
            .key(BASE_URL)
            .default_url(ADDRESS),
    ];
    kind.history_portable = true;
    kind.provides = provides();
    kind.notices = vec![
        "the key is sent to the address named here, in the environment of every program that runs on the account".to_owned(),
        "the person's own user settings (apiKeyHelper, an env block) are not loaded by Claude Code, as a stored login in its configuration directory could outrank the key".to_owned(),
    ];
    let mut set_key = LoginMethodInfo::new(SET_KEY, "Use an Anthropic API key", KIND);
    set_key.description = "Takes a key, asked in the form only your application reads and kept as a secret. Nothing is called: the models list shows at once whether the key works.".to_owned();
    set_key.inputs = inputs_schema();
    set_key.remote = true;
    let mut offer = AccountOffer::new();
    offer.kinds = vec![kind];
    offer.logins = vec![set_key];
    offer.usage = vec![KIND.to_owned()];
    offer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kind_provides_the_anthropic_api_and_has_one_way_in() {
        let offer = offer();
        let kind = offer.kind(KIND).expect("the kind");
        assert_eq!(kind.provides, [ANTHROPIC_API]);
        assert!(!kind.renews && !kind.rotates && !kind.state_dir);
        assert_eq!(offer.usage, [KIND]);
        assert_eq!(offer.logins.len(), 1);
        assert_eq!(offer.logins[0].id, SET_KEY);
        assert_eq!(offer.logins[0].produces, KIND);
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
