//! Accounts for gateways that serve one or more model APIs.
//!
//! An account of kind [`KIND`] holds an address, the standards the gateway speaks and a key.
//! [`ApiGatewayAccounts`] makes these accounts and reads their OpenAI or Anthropic model listings.
//! A host registers [`library`] and reads the account's standards through
//! [`coqui_acp_api::AccountStandards`].
#![forbid(unsafe_code)]

extern crate alloc;

pub mod account;
mod provider;

pub use provider::{ApiGatewayAccounts, library};

/// The name this crate's library is registered under.
pub const LIBRARY: &str = "coqui-acp-gateway";

/// The id of the account kind.
pub const KIND: &str = account::ACCOUNT_KIND;
