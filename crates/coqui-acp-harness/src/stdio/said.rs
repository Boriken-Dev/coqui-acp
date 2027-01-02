//! The last message of a turn, read for a harness that says an allowance is used up or its executor failed only in
//! words.

use alloc::string::{String, ToString};
use alloc::vec;

use coqui_acp_api::{FAILURE_META_KEY, LIMIT_META_KEY};
use serde_json::{Map, Value};

use super::{FailureNotice, LimitNotice};

/// The most of a message read as a limit's notice, in bytes: a longer one is a reply.
const MAX_LIMIT_NOTICE: usize = 1024;
/// The most of a message kept to check as an executor error, in bytes: a longer one is a reply.
const MAX_NOTICE: usize = 4096;

/// JSON-RPC internal error code, matching [`crate::acp`] for a failed turn.
const INTERNAL_ERROR: i64 = -32603;

/// What taking one `session/update` means for chunks held back as a possible failure notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HoldAction {
    /// Deliver any held chunks, then deliver this update.
    FlushAndSend,
    /// Deliver any previously held chunks (from an earlier message), then hold this update.
    FlushThenHold,
    /// Hold this update alongside the chunks already held for this message.
    Hold,
}

/// What one turn has said last, built from the program's updates.
#[derive(Default)]
pub(super) struct LastMessage {
    text: String,
    id: Option<String>,
    /// A thought, a tool call or a plan followed it: the next chunk begins another message.
    over: bool,
    /// Longer than a notice, or holding what is not text.
    reply: bool,
    /// The turn's agent message and thought chunks so far.
    chunks: u32,
    /// The positions of the message's first and last chunk among them.
    first: u32,
    last: u32,
}

impl LastMessage {
    /// Takes in the `update` of one `session/update` of the turn's session.
    pub(super) fn take(&mut self, update: &Value, failure_prefix: Option<&str>) -> HoldAction {
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => self.chunk(update, failure_prefix),
            Some("agent_thought_chunk") => {
                self.over = true;
                self.chunks = self.chunks.saturating_add(1);
                HoldAction::FlushAndSend
            }
            Some("tool_call" | "tool_call_update" | "plan" | "user_message_chunk") => {
                self.over = true;
                HoldAction::FlushAndSend
            }
            _ => HoldAction::FlushAndSend,
        }
    }

    fn chunk(&mut self, update: &Value, failure_prefix: Option<&str>) -> HoldAction {
        let id = update.get("messageId").and_then(Value::as_str);
        let started = self.over || self.id.as_deref() != id;
        if started {
            self.text.clear();
            self.id = id.map(ToString::to_string);
            self.over = false;
            self.reply = false;
            self.first = self.chunks;
        }
        let text = update
            .pointer("/content/text")
            .and_then(Value::as_str)
            .filter(|_| update.pointer("/content/type").and_then(Value::as_str) == Some("text"));
        match text {
            Some(text) if !self.reply && self.text.len() + text.len() <= MAX_NOTICE => {
                self.text.push_str(text);
            }
            _ => self.reply = true,
        }
        self.last = self.chunks;
        self.chunks = self.chunks.saturating_add(1);

        let hold = failure_prefix.is_some_and(|prefix| self.may_be_failure(prefix));
        match (started, hold) {
            (_, false) => HoldAction::FlushAndSend,
            (true, true) => HoldAction::FlushThenHold,
            (false, true) => HoldAction::Hold,
        }
    }

    fn may_be_failure(&self, prefix: &str) -> bool {
        if self.reply {
            return false;
        }
        let trimmed = self.text.trim_start();
        if trimmed.trim_end().contains('\n') {
            return false;
        }
        prefix.starts_with(trimmed) || trimmed.starts_with(prefix)
    }

    /// Rewrites the turn's `answer` as a limit's refusal when the turn ended normally and `notice` reads its last message
    /// as one; says whether it did.
    pub(super) fn limited(&self, answer: &mut Value, notice: LimitNotice) -> bool {
        if self.reply || self.text.len() > MAX_LIMIT_NOTICE {
            return false;
        }
        let Some(result) = answer
            .get_mut("result")
            .and_then(Value::as_object_mut)
            .filter(|result| result.get("stopReason").and_then(Value::as_str) == Some("end_turn"))
        else {
            return false;
        };
        let Some(mut hit) = notice(&self.text) else {
            return false;
        };
        crate::acp::stamp(&mut hit, crate::acp::now());
        match &self.id {
            Some(id) => hit.text_ids = vec![id.clone()],
            None => hit.text_indexes = (self.first..=self.last).collect(),
        }
        let Ok(hit) = serde_json::to_value(&hit) else {
            return false;
        };
        result.insert("stopReason".to_string(), Value::from("refusal"));
        let meta = result
            .entry("_meta")
            .or_insert_with(|| Value::Object(Map::new()));
        if !meta.is_object() {
            *meta = Value::Object(Map::new());
        }
        meta[LIMIT_META_KEY] = hit;
        true
    }

    /// Rewrites the turn's `answer` as a failed turn when the turn ended normally and `notice` reads its last message as
    /// an executor error; says whether it did.
    pub(super) fn failed(&self, answer: &mut Value, notice: FailureNotice) -> bool {
        if self.reply {
            return false;
        }
        let is_end_turn = answer
            .get("result")
            .and_then(Value::as_object)
            .is_some_and(|result| {
                result.get("stopReason").and_then(Value::as_str) == Some("end_turn")
            });
        if !is_end_turn {
            return false;
        }
        let Some(failure) = (notice.read)(&self.text) else {
            return false;
        };
        let Ok(failure_json) = serde_json::to_value(&failure) else {
            return false;
        };
        let Some(object) = answer.as_object_mut() else {
            return false;
        };
        let result = object.remove("result");
        let mut meta = result
            .as_ref()
            .and_then(|result| result.get("_meta"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        meta.insert(FAILURE_META_KEY.to_string(), failure_json);
        let mut data = Map::new();
        data.insert("_meta".to_string(), Value::Object(meta));
        if let Some(usage) = result
            .as_ref()
            .and_then(|result| result.get("usage"))
            .filter(|usage| !usage.is_null())
        {
            data.insert("usage".to_string(), usage.clone());
        }
        let mut error = Map::new();
        error.insert("code".to_string(), Value::from(INTERNAL_ERROR));
        error.insert("message".to_string(), Value::from(failure.message));
        error.insert("data".to_string(), Value::Object(data));
        object.insert("error".to_string(), Value::Object(error));
        true
    }
}
