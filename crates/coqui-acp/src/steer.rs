//! ACP requests and delivery notices for adding to a running turn.

use alloc::string::String;
use alloc::vec::Vec;

use agent_client_protocol::schema::v1::ContentBlock;
use guatiao::{FromValue, Schema, ToValue};
use guatiao_serde::Serde;

/// The key in capability or session `_meta`, set to the supported version.
pub const CAPABILITY: &str = "dev.boriken.coqui.acp/steer";
/// The version of this extension, independent of the ACP version.
pub const VERSION: u32 = 1;
/// The request to write a message to a running turn.
pub const METHOD: &str = "_coqui_acp/steer";
/// The notification of the message's disposition.
pub const NOTIFICATION: &str = "_coqui_acp/steered";

/// The request parameters. Blocks have the same shape as those of `session/prompt`.
#[derive(Clone, Debug, ToValue, FromValue, Schema)]
pub struct Request<Prompt = Serde<Vec<ContentBlock>>> {
    /// The session with a running turn.
    #[map(rename = "sessionId")]
    pub session_id: String,
    /// The client's correlation id.
    pub id: String,
    /// The blocks to deliver.
    pub prompt: Prompt,
}

/// What happened to a written steer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ToValue, FromValue, Schema)]
pub enum Outcome {
    /// The running turn took the message.
    #[map(rename = "now")]
    Now,
    /// A later turn took the message.
    #[map(rename = "afterTurn")]
    AfterTurn,
    /// The message is the caller's again.
    #[map(rename = "notTaken")]
    NotTaken,
}

/// The notification parameters, sent once per successful request.
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema)]
pub struct Steered {
    /// The session that received the request.
    #[map(rename = "sessionId")]
    pub session_id: String,
    /// The client's correlation id.
    pub id: String,
    /// The disposition.
    pub outcome: Outcome,
}
