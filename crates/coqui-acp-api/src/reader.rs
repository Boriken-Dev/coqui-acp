//! What the account-side usage readers share: one bounded HTTPS read of a JSON document and the reading of an
//! RFC 3339 time. A reader of one vendor's plan limits builds on these and on [`UsageReport`](crate::UsageReport);
//! none of it knows a harness, a session or a launch.
//!
//! No message here carries a request's address, a header or a body: a credential sent in one never comes back in an
//! error.

use alloc::sync::Arc;
use core::fmt;
use core::time::Duration;
use std::io::Read;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use coqui_syshttp::Resolver;
use coqui_syshttp::tls::Tls;
use serde_json::Value;

/// The HTTP client library the readers use, so a host's [`AgentFactory`] names the same version.
pub use ureq;

/// The most of an answer that is read, in bytes.
pub const MAX_BODY_BYTES: u64 = 1 << 20;

/// Why a document could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReadError {
    /// The address is not a plain `http` or `https` one.
    BadAddress,
    /// The server could not be reached, or did not answer in time.
    Unreachable,
    /// The server answered this status instead of a document. A redirect is one: it is never followed, since the
    /// credential would go with it.
    Status(u16),
    /// The answer was not a JSON document, or was larger than [`MAX_BODY_BYTES`].
    Malformed,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadAddress => f.write_str("the address is not an http or https one"),
            Self::Unreachable => f.write_str("the server could not be reached"),
            Self::Status(code) => write!(f, "the server answered status {code}"),
            Self::Malformed => f.write_str("the server's answer was not the expected document"),
        }
    }
}

impl core::error::Error for ReadError {}

/// What one `GET` answered: its status, its headers and, when the body was a JSON document, the document.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Exchange {
    /// The status code.
    pub status: u16,
    /// The response headers, names lowercased, in the order sent. A header whose value is not text is left out.
    pub headers: Vec<(String, String)>,
    /// The body when it was a JSON document no larger than [`MAX_BODY_BYTES`], else `None`.
    pub document: Option<Value>,
}

impl Exchange {
    /// The value of the header `name` (any case), the first if it was sent more than once.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(each, _)| each.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// What a host installs to build the HTTP client every read here (and the readers of the harness crates) uses: it takes the
/// configuration the reader wants (redirects, status handling, timeouts) and returns the client to send it with. A host
/// that routes an account's traffic (a proxy, client certificates, its own certificate verifier) builds the client from
/// that configuration there.
///
/// It runs on the thread that makes the read, once for each read, so a host that keeps the account in force in a
/// thread-local sees it. An `Err` ends the read as [`ReadError::Unreachable`]; the text is not shown, since a read's errors
/// name nothing of its request.
///
/// `ureq` is built here without a TLS feature, so a factory that needs TLS builds its client with a library that brings
/// its own (as coqui-syshttp does) or enables one of `ureq`'s features itself.
pub type AgentFactory = fn(ureq::config::Config) -> Result<ureq::Agent, String>;

static FACTORY: OnceLock<AgentFactory> = OnceLock::new();

/// What the default clients share, made once for the process: a certificate chosen for a server, a PIN a keystore
/// refused and a proxy that did not answer are remembered from one read to the next.
static SYSTEM: OnceLock<(Resolver, Arc<Tls>)> = OnceLock::new();

/// Installs the factory every read builds its client with, for the whole process. A host does it once, at start, to
/// route an account's traffic its own way; nothing installed, a read uses the default client of [`agent`].
///
/// # Errors
///
/// The factory given, when one is already installed: it is never replaced.
pub fn install_agent(factory: AgentFactory) -> Result<(), AgentFactory> {
    FACTORY.set(factory)
}

/// The client for `config`: the installed factory's, else one that follows the system. The one place a reader of this
/// workspace builds a client for an address the person's account reaches.
///
/// The default client is coqui-syshttp's: servers are verified by the operating system against its own certificates
/// (none is built in), and requests take the system's proxy (the environment's proxy variables as they were at the first
/// read, else the operating system's settings), loopback always direct. The proxy and TLS settings of `config` are
/// not used by it; its timeouts, redirects and status handling are.
///
/// # Errors
///
/// [`ReadError::Unreachable`] when the installed factory refused, or the system's certificate verifier could not start.
/// A Unix system with no certificate store still gets a client: its `http` reads work and each `https` read fails.
pub fn agent(config: ureq::config::Config) -> Result<ureq::Agent, ReadError> {
    match FACTORY.get() {
        Some(factory) => factory(config).map_err(|_| ReadError::Unreachable),
        None => system_agent(config),
    }
}

fn system_agent(config: ureq::config::Config) -> Result<ureq::Agent, ReadError> {
    let (resolver, tls) = match SYSTEM.get() {
        Some(shared) => shared,
        None => {
            // Not remembered when it fails, so a later read tries again.
            let tls = Tls::builder().build().map_err(|_| ReadError::Unreachable)?;
            SYSTEM.get_or_init(|| (Resolver::system(), Arc::new(tls)))
        }
    };
    coqui_syshttp::ureq::AgentBuilder::new()
        .resolver(resolver.clone())
        .shared_tls(Arc::clone(tls))
        .config(config)
        .build()
        .map_err(|_| ReadError::Unreachable)
}

/// `GET`s `url` carrying `headers`, within `timeout` as a whole, and returns whatever status answered, with its headers:
/// a refusal (a 429 for one) carries the figures a reader wants. Redirects are not followed. The client is [`agent`]'s:
/// by default the system's certificates and proxy.
///
/// # Errors
///
/// [`ReadError::BadAddress`], [`ReadError::Unreachable`] or [`ReadError::Malformed`]; never a status, which is in the
/// [`Exchange`].
pub fn get_exchange(
    url: &str,
    headers: &[(&str, &str)],
    timeout: Duration,
) -> Result<Exchange, ReadError> {
    if !crate::is_http_url(url) {
        return Err(ReadError::BadAddress);
    }
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_global(Some(timeout))
        .build();
    let agent = agent(config)?;
    let mut request = agent.get(url).header("Accept", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut response = request.call().map_err(|error| match error {
        ureq::Error::BodyExceedsLimit(_) | ureq::Error::Protocol(_) | ureq::Error::Http(_) => {
            ReadError::Malformed
        }
        _ => ReadError::Unreachable,
    })?;
    let status = response.status().as_u16();
    let sent = response
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            Some((
                name.as_str().to_ascii_lowercase(),
                value.to_str().ok()?.to_owned(),
            ))
        })
        .collect();
    let mut body = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_BODY_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|_| ReadError::Unreachable)?;
    let document = if body.len() as u64 > MAX_BODY_BYTES {
        None
    } else {
        serde_json::from_slice(&body).ok()
    };
    Ok(Exchange {
        status,
        headers: sent,
        document,
    })
}

/// Reads the JSON document at `url` with a `GET` carrying `headers`, within `timeout` as a whole. Redirects are not
/// followed. The proxy settings of the environment apply, as they do to the program the account belongs to.
///
/// # Errors
///
/// [`ReadError`], saying nothing of the request but its status.
pub fn get_json(
    url: &str,
    headers: &[(&str, &str)],
    timeout: Duration,
) -> Result<Value, ReadError> {
    let exchange = get_exchange(url, headers, timeout)?;
    if exchange.status != 200 {
        return Err(ReadError::Status(exchange.status));
    }
    exchange.document.ok_or(ReadError::Malformed)
}

/// The time now, in Unix seconds.
#[must_use]
pub fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_secs()).ok())
        .unwrap_or(0)
}
