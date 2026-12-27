//! The settings and offer for an OpenAI API-key account.

use alloc::string::String;
use alloc::vec::Vec;

use coqui_acp_api::guatiao::library::ProviderError;
use coqui_acp_api::guatiao::{FromValue, Schema, ToValue, Value};
use coqui_acp_api::reader::ureq::http::uri::Authority;
use coqui_acp_api::service::check_address;
use coqui_acp_api::standard::OPENAI_API;
use coqui_acp_api::{AccountKindInfo, AccountOffer, EndpointSlot, LoginMethodInfo, MODEL_API};

use crate::ADDRESS;

/// The id of the account kind.
pub const KIND: &str = "openai-api-key";
pub(crate) const SET_KEY: &str = "api-key";
const BASE_URL: &str = "base_url";

#[derive(ToValue, FromValue, Schema)]
#[map(crate = ::coqui_acp_api::guatiao, deny_unknown_fields)]
pub(crate) struct Settings {
    #[schema(
        title = "Address",
        description = "The OpenAI-compatible API base URL the key is sent to. Leave empty for https://api.openai.com/v1.",
        format = "uri",
        destination = "origin"
    )]
    pub(crate) base_url: Option<String>,
}

#[derive(Schema)]
#[expect(dead_code, reason = "the derive reads the fields for the form")]
#[map(crate = ::coqui_acp_api::guatiao)]
struct Form {
    #[schema(title = "Key", sensitive)]
    api_key: String,
    #[map(flatten)]
    settings: Settings,
}

impl Settings {
    pub(crate) fn read(value: &Value) -> Result<Self, ProviderError> {
        let mut settings =
            Self::from_value(value).map_err(|why| ProviderError::bad_value(&why.to_string()))?;
        settings.base_url = settings
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(|url| {
                check_address(url).map_err(|why| ProviderError::bad_value(&why.to_string()))?;
                if url.contains(['?', '#']) {
                    return Err(ProviderError::bad_value(
                        "the API base URL takes no query or fragment",
                    ));
                }
                Ok(url.trim_end_matches('/').to_owned())
            })
            .transpose()?;
        Ok(settings)
    }

    pub(crate) fn address(&self) -> &str {
        self.base_url.as_deref().unwrap_or(ADDRESS)
    }

    pub(crate) fn label(&self) -> Option<String> {
        let (scheme, rest) = self.base_url.as_deref()?.split_once("://")?;
        let authority = rest.split('/').next()?.parse::<Authority>().ok()?;
        let host = authority.host().to_ascii_lowercase();
        Some(match (scheme, authority.port_u16()) {
            ("http", Some(80)) | ("https", Some(443)) | (_, None) => host,
            (_, Some(port)) => format!("{host}:{port}"),
        })
    }
}

pub(crate) fn provides() -> Vec<String> {
    vec![OPENAI_API.to_owned()]
}

pub(crate) fn offer() -> AccountOffer {
    let mut kind = AccountKindInfo::new(KIND, "OpenAI API key").key(true);
    kind.description = "A key for Codex and other programs that take the OpenAI API.".to_owned();
    kind.settings = Form::schema().expect("a derived schema builds");
    kind.endpoints = vec![
        EndpointSlot::new(MODEL_API)
            .key(BASE_URL)
            .default_url(ADDRESS),
    ];
    kind.history_portable = true;
    kind.provides = provides();
    kind.notices = vec![
        "each program that runs on the account sends the key to the address named here".to_owned(),
    ];
    let mut login = LoginMethodInfo::new(SET_KEY, "Use an OpenAI API key", KIND);
    login.description = "Enter the key in a form only your application reads. The account store keeps it as a secret, and the models list shows whether it works.".to_owned();
    login.inputs = Settings::schema().expect("a derived schema builds");
    login.remote = true;
    let mut offer = AccountOffer::new();
    offer.kinds = vec![kind];
    offer.logins = vec![login];
    offer.usage = vec![KIND.to_owned()];
    offer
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
        let schema = inline_refs(
            &<super::Form as coqui_acp_api::guatiao::Schema>::schema().expect("a schema"),
        )
        .expect("the schema's references");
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
