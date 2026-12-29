//! Sign-in forms, addresses and model lists for API-key account providers.

use alloc::string::{String, ToString as _};
use alloc::vec::Vec;
use core::fmt;

use guatiao::Status;
use guatiao::library::ProviderError;
use serde_json::Value;

use crate::{LoginAnswer, LoginForm, ModelInfo, ModelListing, UnknownKind, is_http_url};

pub mod http;

/// The credential in a service's API-key form.
pub const CREDENTIAL: &str = "api_key";

/// A form titled `title` with one required secret text field under `name`.
#[must_use]
pub fn secret_form(title: &str, name: &str, label: &str, what: &str) -> LoginForm {
    LoginForm::secret_described(title, name, label, what)
}

/// A form titled `title` asking for an API key, with `what` as the field description.
#[must_use]
pub fn key_form(title: &str, what: &str) -> LoginForm {
    secret_form(title, CREDENTIAL, "Key", what)
}

/// The API key in `answer`, with surrounding whitespace removed.
///
/// # Errors
///
/// `BAD_VALUE` when the key is missing or blank.
pub fn key_of(answer: &LoginAnswer) -> Result<String, ProviderError> {
    let key = answer
        .secrets
        .expose()
        .get(CREDENTIAL)
        .unwrap_or_default()
        .trim();
    if key.is_empty() {
        return Err(ProviderError::new(
            Status::GUATIAO_ERR_BAD_VALUE,
            "login refused: nothing was entered",
        ));
    }
    Ok(key.to_owned())
}

/// Why an API address is unsuitable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AddressError {
    /// The input is missing an HTTP(S) scheme or contains whitespace or a control character.
    InvalidUrl,
    /// The address has no valid authority.
    InvalidAuthority,
    /// The authority contains user information.
    HasCredentials,
}

impl fmt::Display for AddressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidUrl => "the address must start with https:// or http:// and contain no whitespace or control characters",
            Self::InvalidAuthority => "the address names no valid host",
            Self::HasCredentials => "the address holds a login: enter the key in the key field",
        })
    }
}

impl core::error::Error for AddressError {}

/// Checks that `url` is an HTTP(S) address with a host and no user information.
///
/// # Errors
///
/// The invalid part, without repeating the address.
pub fn check_address(url: &str) -> Result<(), AddressError> {
    if !is_http_url(url) {
        return Err(AddressError::InvalidUrl);
    }
    let authority = url
        .split_once("://")
        .expect("HTTP scheme checked")
        .1
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.contains('@') {
        return Err(AddressError::HasCredentials);
    }
    if authority.is_empty() || authority.starts_with(':') || authority.contains('\\') {
        return Err(AddressError::InvalidAuthority);
    }
    Ok(())
}

/// The address of the model list of an OpenAI-API address `base`: `/v1/models`, or `/models` when `base` already ends in `/v1`.
#[must_use]
pub fn models_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.ends_with("/v1") {
        format!("{base}/models")
    } else {
        format!("{base}/v1/models")
    }
}

const ANTHROPIC_VERSION: &str = "2023-06-01";

/// The most models Anthropic's model list gives in one page; it lists twenty unless asked for more.
const ANTHROPIC_PAGE: u32 = 1000;

fn list_models(
    base: &str,
    headers: &[(&str, &str)],
    format_name: &str,
    paged: bool,
) -> ModelListing {
    if let Err(why) = check_address(base) {
        return ModelListing::unavailable(UnknownKind::Failed, why.to_string());
    }
    let mut models = Vec::new();
    let mut rows = 0;
    let mut after: Option<String> = None;
    loop {
        let mut url = models_url(base);
        if paged {
            url.push_str(&format!("?limit={ANTHROPIC_PAGE}"));
            if let Some(after) = &after {
                url.push_str("&after_id=");
                url.extend(percent_encoding::utf8_percent_encode(
                    after,
                    percent_encoding::NON_ALPHANUMERIC,
                ));
            }
        }
        let reply = match http::get_json_with(&url, headers) {
            Ok(reply) => reply,
            Err(why) => return ModelListing::unavailable(UnknownKind::Failed, why.to_string()),
        };
        if !(200..300).contains(&reply.status) {
            return ModelListing::unavailable(
                UnknownKind::Failed,
                format!("the address answered {} to its model list", reply.status),
            );
        }
        let Some(list) = reply.body.get("data").and_then(Value::as_array) else {
            return ModelListing::unavailable(
                UnknownKind::Failed,
                format!("the address's model list is not an {format_name} one (no `data`)"),
            );
        };
        rows += list.len();
        models.extend(list.iter().filter_map(|each| {
            let id = each.get("id").and_then(Value::as_str)?;
            let mut model = ModelInfo::new(id);
            if let Some(name) = each.get("display_name").and_then(Value::as_str)
                && !name.is_empty()
            {
                model.name = Some(name.to_owned());
            }
            Some(model)
        }));
        // A page says there is more and where it ended; an address that does not page answers whole and says neither.
        let next = reply
            .body
            .get("last_id")
            .and_then(Value::as_str)
            .filter(|_| paged && reply.body.get("has_more").and_then(Value::as_bool) == Some(true))
            .filter(|last| after.as_deref() != Some(*last));
        match next {
            Some(last) => after = Some(last.to_owned()),
            None => break,
        }
    }
    ModelListing::read("the address's model list", rows, models)
}

/// The models an OpenAI-API address serves, as its `GET /v1/models` lists them with `key`.
///
/// Anything it cannot say is an unknown with the reason (the address does not answer, refuses the key, answers what is not a list,
/// lists nothing or nothing with an id: [`ModelListing::read`]), never a guess.
#[must_use]
pub fn openai_models(base: &str, key: &str) -> ModelListing {
    let authorization = format!("Bearer {key}");
    list_models(base, &[("Authorization", &authorization)], "OpenAI", false)
}

/// The models an Anthropic-API address serves, as its `GET /v1/models` lists them, page after page while it says there is more, with `key` (sent as `Authorization: Bearer`
/// when `bearer` is set, else `x-api-key`) and `anthropic-version: 2023-06-01`.
///
/// Anything it cannot say is an unknown with the reason (the address does not answer, refuses the key, answers what is not a list,
/// lists nothing or nothing with an id over all its pages: [`ModelListing::read`]), never a guess.
#[must_use]
pub fn anthropic_models(base: &str, key: &str, bearer: bool) -> ModelListing {
    let authorization;
    let headers = if bearer {
        authorization = format!("Bearer {key}");
        [
            ("Authorization", authorization.as_str()),
            ("anthropic-version", ANTHROPIC_VERSION),
        ]
    } else {
        [("x-api-key", key), ("anthropic-version", ANTHROPIC_VERSION)]
    };
    list_models(base, &headers, "Anthropic", true)
}

#[cfg(test)]
mod tests {
    use super::{AddressError, check_address};

    #[test]
    fn an_address_uses_a_web_scheme_and_keeps_the_login_out_of_the_authority() {
        for url in [
            "https://gateway.example/v1",
            "https://gateway.example/path@v1",
            "http://[::1]:8080",
        ] {
            assert_eq!(check_address(url), Ok(()));
        }
        assert_eq!(
            check_address("https://user:secret@gateway.example/v1"),
            Err(AddressError::HasCredentials)
        );
        assert_eq!(
            check_address("https:///v1"),
            Err(AddressError::InvalidAuthority)
        );
        for url in [
            "https://gate way.example",
            "https://gateway.example/\n",
            "ftp://host",
        ] {
            assert_eq!(check_address(url), Err(AddressError::InvalidUrl));
        }
    }
}
