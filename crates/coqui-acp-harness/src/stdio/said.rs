//! The last message of a turn, read for a harness that says an allowance is used up only in words.

use alloc::string::{String, ToString};
use alloc::vec;

use coqui_acp_api::LIMIT_META_KEY;
use serde_json::{Map, Value};

use super::LimitNotice;

/// The most of a message read as a limit's notice, in bytes: a longer one is a reply.
const MAX_NOTICE: usize = 1024;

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
    pub(super) fn take(&mut self, update: &Value) {
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => self.chunk(update),
            Some("agent_thought_chunk") => {
                self.over = true;
                self.chunks = self.chunks.saturating_add(1);
            }
            Some("tool_call" | "tool_call_update" | "plan" | "user_message_chunk") => {
                self.over = true;
            }
            _ => {}
        }
    }

    fn chunk(&mut self, update: &Value) {
        let id = update.get("messageId").and_then(Value::as_str);
        if self.over || self.id.as_deref() != id {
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
    }

    /// Rewrites the turn's `answer` as a limit's refusal when the turn ended normally and `notice` reads its last message
    /// as one; says whether it did.
    pub(super) fn limited(&self, answer: &mut Value, notice: LimitNotice) -> bool {
        if self.reply {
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
}
