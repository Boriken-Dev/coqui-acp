//! The OpenAI API-key account provider.
#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

extern crate alloc;

mod account;
mod accounts;

pub use account::KIND;
pub use accounts::OpenAiAccounts;
pub use coqui_acp_api::service::CREDENTIAL;

/// The name this crate's library is registered under.
pub const LIBRARY: &str = "coqui-acp-openai";

/// OpenAI's API base URL when the account does not specify an endpoint.
pub const ADDRESS: &str = "https://api.openai.com/v1";

coqui_acp_api::guatiao::local_providers!(
    id = "coqui-acp-openai",
    version = env!("CARGO_PKG_VERSION"),
    providers = [OpenAiAccounts]
);
