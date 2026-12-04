//! The account kind of an Anthropic API key.
//!
//! The kind [`KIND`] provides the `anthropic-api` standard, so Claude Code and every other program that accepts it runs on the same
//! key. A person makes one by **setting a key**; [`AnthropicAccounts`] is the account provider: `models` from `GET /v1/models`,
//! `usage` from the rate-limit headers of that same read and, behind a `base_url`, the gateway's budget for the key. [`library`] is
//! what a host registers.
#![forbid(unsafe_code)]

extern crate alloc;

pub mod account;
mod provider;

pub use provider::{AnthropicAccounts, library};

/// The name this crate's library is registered under.
pub const LIBRARY: &str = "coqui-acp-anthropic";

/// The id of the account kind.
pub const KIND: &str = account::KIND;
