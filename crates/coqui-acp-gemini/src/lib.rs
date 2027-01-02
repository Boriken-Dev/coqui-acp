//! The Gemini API-key account provider.
#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

extern crate alloc;

mod account;
mod accounts;
mod models;

pub use account::KIND;
pub use accounts::GeminiAccounts;
pub use coqui_acp_api::service::CREDENTIAL;

/// The name this crate's library is registered under.
pub const LIBRARY: &str = "coqui-acp-gemini";

/// The address of the Gemini API.
pub const ADDRESS: &str = "https://generativelanguage.googleapis.com/v1beta";

coqui_acp_api::guatiao::local_providers!(
    id = "coqui-acp-gemini",
    version = env!("CARGO_PKG_VERSION"),
    providers = [GeminiAccounts]
);
