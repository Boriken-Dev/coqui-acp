//! The settings and offer for an OpenAI API-key account.

use alloc::string::String;
use alloc::vec::Vec;

use coqui_acp_api::guatiao::library::ProviderError;
use coqui_acp_api::guatiao::{FromValue, Schema, Status, ToValue, Value};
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
        format = "uri"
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

pub(crate) fn refused(why: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, why)
}

impl Settings {
    pub(crate) fn read(value: &Value) -> Result<Self, ProviderError> {
        let mut settings = Self::from_value(value).map_err(|why| refused(&why.to_string()))?;
        settings.base_url = settings
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(|url| {
                check_address(url).map_err(|why| refused(&why.to_string()))?;
                if url.contains(['?', '#']) {
                    return Err(refused("the API base URL takes no query or fragment"));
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
