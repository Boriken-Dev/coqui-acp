//! The account kind of an Open WebUI server.
//!
//! The kind [`KIND`] provides the `openai-api` and `anthropic-api` standards at the server's `/api`, so Claude Code and every other
//! program that accepts either runs on the person's account. A person makes one with **a key**, or by **signing in** with an email
//! and password or through LDAP, which makes (or reads) the account's key and keeps that instead of the password. [`OpenWebUiAccounts`]
//! is the account provider: `models` from `GET /api/models`, `usage` as the token totals the server keeps for the person. [`library`] is
//! what a host registers.
#![forbid(unsafe_code)]

extern crate alloc;

pub mod account;
mod client;
mod provider;
#[cfg(feature = "standin")]
pub mod standin;

pub use provider::{OpenWebUiAccounts, library};

/// The name this crate's library is registered under.
pub const LIBRARY: &str = "coqui-acp-openwebui";

/// The id of the account kind.
pub const KIND: &str = account::KIND;
