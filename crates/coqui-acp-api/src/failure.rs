//! Why a turn ended in an error, as data a host reads instead of matching the words.

use alloc::string::String;

use guatiao::{FromValue, Schema, ToValue};
use serde::{Deserialize, Serialize};

use crate::usage::open_names;

/// The `_meta` key of a turn that ended in an error: in the error's `data._meta` (ACP version 1),
/// or the `idle` update's `_meta` (version 2). Its value is a [`TurnFailure`].
pub const FAILURE_META_KEY: &str = "dev.boriken.coqui.acp/failure";

/// What kind of failure ended a turn, for what a host does about it.
#[derive(ToValue, FromValue, Schema, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao, rename_all = "snake_case")]
#[serde(from = "String", into = "String")]
#[non_exhaustive]
pub enum FailureKind {
    /// The model's service stopped the work under a policy of its own. The same work stops again
    /// with this model; another maker's model may take it.
    Policy,
    /// A kind a newer writer named.
    #[map(other)]
    Other(String),
}

open_names!(FailureKind { Policy => "policy" });

/// A turn that ended in an error. A limit is not one: it ends the turn as a refusal with a
/// [`LimitHit`](crate::usage::LimitHit).
#[derive(ToValue, FromValue, Schema, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct TurnFailure {
    /// The harness's words, for people; they are the ACP error's message.
    pub message: String,
    /// The harness's own name for the error, as it wrote it (Codex's `codexErrorInfo`), known to
    /// this version or not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What kind of failure it is, when it is one a host acts on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<FailureKind>,
    /// The HTTP status of the request to the model's service that failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    /// What the harness says beyond its message, for people.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

impl TurnFailure {
    /// A failure with its words and nothing else known.
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            name: None,
            kind: None,
            http_status: None,
            details: None,
        }
    }
}

impl From<String> for TurnFailure {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

impl From<&str> for TurnFailure {
    fn from(message: &str) -> Self {
        Self::new(message)
    }
}
