//! Bounded JSON requests through the client supplied by [`crate::reader`].

use core::fmt;
use core::time::Duration;
use std::io::Read as _;

use serde_json::Value;

/// Why a gateway HTTP request failed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The host's network configuration could not be applied.
    NetworkSetup(String),
    /// The remote address did not answer in time or refused the connection.
    RequestFailed(String),
    /// Reading the response body failed before the response finished.
    ResponseCutOff(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NetworkSetup(error) => write!(f, "the network could not be set up: {error}"),
            Self::RequestFailed(error) => write!(f, "the address did not answer: {error}"),
            Self::ResponseCutOff(error) => write!(f, "the answer was cut off: {error}"),
        }
    }
}

impl core::error::Error for Error {}

/// How long one request may take, from the first byte sent to the last read.
pub const WAIT: Duration = Duration::from_secs(30);

/// The most of an answer that is read: more is cut, and is no JSON.
const ANSWER_LIMIT: u64 = 8 * 1024 * 1024;

/// What an address answered.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Reply {
    /// The HTTP status.
    pub status: u16,
    /// The body as JSON; `null` when it was empty or not JSON.
    pub body: Value,
}

impl Reply {
    /// An answer with this status and body.
    #[must_use]
    pub const fn new(status: u16, body: Value) -> Self {
        Self { status, body }
    }
}

/// Builds a client with redirects disabled, HTTP statuses returned as data and a [`WAIT`] timeout.
///
/// # Errors
///
/// The network's own settings cannot be applied.
pub fn agent() -> Result<ureq::Agent, Error> {
    let config = ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(WAIT))
        .build();
    crate::reader::agent(config).map_err(|error| Error::NetworkSetup(error.to_string()))
}

fn read(response: ureq::http::Response<ureq::Body>) -> Result<Reply, Error> {
    let status = response.status().as_u16();
    let mut text = String::new();
    response
        .into_body()
        .into_reader()
        .take(ANSWER_LIMIT)
        .read_to_string(&mut text)
        .map_err(|error| Error::ResponseCutOff(error.to_string()))?;
    Ok(Reply {
        status,
        body: serde_json::from_str(&text).unwrap_or(Value::Null),
    })
}

fn failed(error: &ureq::Error) -> Error {
    Error::RequestFailed(error.to_string())
}

/// `GET url` with `headers` (after `Accept: application/json`).
///
/// # Errors
///
/// The address did not answer in time, refused the connection, or sent an answer that was cut off. A status is not an error.
pub fn get_json_with(url: &str, headers: &[(&str, &str)]) -> Result<Reply, Error> {
    let agent = agent()?;
    let mut request = agent.get(url).header("Accept", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    read(request.call().map_err(|error| failed(&error))?)
}

/// `GET url`, with `Authorization: Bearer KEY` when a key is given.
///
/// # Errors
///
/// The address did not answer in time, refused the connection, or sent an answer that was cut off. A status is not an error.
pub fn get_json(url: &str, bearer: Option<&str>) -> Result<Reply, Error> {
    match bearer {
        Some(key) => {
            let authorization = format!("Bearer {key}");
            get_json_with(url, &[("Authorization", &authorization)])
        }
        None => get_json_with(url, &[]),
    }
}

/// `POST url` with `fields` as a form (`application/x-www-form-urlencoded`).
///
/// # Errors
///
/// As [`get_json`].
pub fn post_form(url: &str, fields: &[(&str, &str)]) -> Result<Reply, Error> {
    let agent = agent()?;
    let body = fields
        .iter()
        .map(|(name, value)| {
            format!(
                "{}={}",
                percent_encoding::utf8_percent_encode(name, FORM),
                percent_encoding::utf8_percent_encode(value, FORM)
            )
        })
        .collect::<Vec<_>>()
        .join("&");
    let request = agent
        .post(url)
        .header("Accept", "application/json")
        .header("Content-Type", "application/x-www-form-urlencoded");
    read(request.send(body).map_err(|error| failed(&error))?)
}

/// `POST url` with `body` as JSON.
///
/// # Errors
///
/// As [`get_json`].
pub fn post_json(url: &str, body: &Value) -> Result<Reply, Error> {
    let agent = agent()?;
    let request = agent
        .post(url)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json");
    read(
        request
            .send(body.to_string())
            .map_err(|error| failed(&error))?,
    )
}

/// What a form value escapes: everything but the unreserved characters.
const FORM: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');
