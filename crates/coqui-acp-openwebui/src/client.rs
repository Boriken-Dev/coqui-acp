//! The small HTTP client the provider speaks to an Open WebUI server with: JSON in and out, a bearer credential, no redirect
//! followed, and no message that carries a header, a body or an address.

use std::io::Read as _;

use coqui_acp_api::service::http::{self, Error, Reply};
use serde_json::Value;

/// The most of an answer that is read.
const ANSWER_LIMIT: u64 = 8 * 1024 * 1024;

/// The longest server explanation shown to the person.
const DETAIL_LIMIT: usize = 200;

fn read(
    response: coqui_acp_api::reader::ureq::http::Response<coqui_acp_api::reader::ureq::Body>,
) -> Result<Reply, Error> {
    let status = response.status().as_u16();
    let mut text = String::new();
    response
        .into_body()
        .into_reader()
        .take(ANSWER_LIMIT)
        .read_to_string(&mut text)
        .map_err(|error| Error::ResponseCutOff(error.to_string()))?;
    Ok(Reply::new(
        status,
        serde_json::from_str(&text).unwrap_or(Value::Null),
    ))
}

/// `GET url`, with `Authorization: Bearer` when a credential is given.
pub(crate) fn get(url: &str, bearer: Option<&str>) -> Result<Reply, Error> {
    let agent = http::agent()?;
    let mut request = agent.get(url).header("Accept", "application/json");
    let authorization;
    if let Some(credential) = bearer {
        authorization = format!("Bearer {credential}");
        request = request.header("Authorization", &authorization);
    }
    read(
        request
            .call()
            .map_err(|error| Error::RequestFailed(error.to_string()))?,
    )
}

/// `POST url` with `body` as JSON (none: an empty body), with `Authorization: Bearer` when a credential is given.
pub(crate) fn post(url: &str, bearer: Option<&str>, body: Option<&Value>) -> Result<Reply, Error> {
    let agent = http::agent()?;
    let mut request = agent
        .post(url)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json");
    let authorization;
    if let Some(credential) = bearer {
        authorization = format!("Bearer {credential}");
        request = request.header("Authorization", &authorization);
    }
    let text = body.map(Value::to_string).unwrap_or_default();
    read(
        request
            .send(text)
            .map_err(|error| Error::RequestFailed(error.to_string()))?,
    )
}

/// What the server says went wrong (FastAPI's `detail`), short and printable, or nothing.
pub(crate) fn detail(reply: &Reply) -> Option<String> {
    let text = reply.body.get("detail")?.as_str()?;
    let text: String = text
        .chars()
        .filter(|each| !each.is_control())
        .take(DETAIL_LIMIT)
        .collect();
    (!text.is_empty()).then_some(text)
}
