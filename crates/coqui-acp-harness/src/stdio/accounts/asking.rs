//! One question to a harness's agent outside a session: the agent is started, `initialize`d, asked one method and ended.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::time::Duration;
use std::io;
use std::time::Instant;

use serde_json::{Value, json};

use crate::cli::{Cli, Next};
use crate::lines::{Line, parse};
use crate::process::{Launch, Spawn};

/// The most an agent may write before its answer.
const MAX_ANSWER: usize = 4 << 20;

/// What came of a question.
#[derive(Debug)]
pub enum Asked {
    /// The method's result.
    Answer(Value),
    /// The agent refused: its own message.
    Refused(String),
    /// The program is not there to start.
    NotInstalled,
    /// There was no answer, and why.
    Failed(&'static str),
}

/// Starts `launch` and asks it `method`, within `limit` for the whole of it. The agent is ended before this returns.
pub(super) fn ask(spawn: &dyn Spawn, launch: &Launch, method: &str, limit: Duration) -> Asked {
    let deadline = Instant::now() + limit;
    let agent = match Cli::start(spawn, launch) {
        Ok(agent) => agent,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Asked::NotInstalled,
        Err(_) => return Asked::Failed("the agent could not be started"),
    };
    let mut talk = Talk {
        agent: &agent,
        deadline,
        pending: Vec::new(),
        read: 0,
    };
    let start = json!({"protocolVersion": 1, "clientCapabilities": {}});
    let asked = match talk.call(1, "initialize", &start) {
        Asked::Answer(_) => talk.call(2, method, &json!({})),
        other => other,
    };
    agent.kill();
    asked
}

struct Talk<'a> {
    agent: &'a Cli,
    deadline: Instant,
    /// What was read and not taken yet: the start of a line.
    pending: Vec<u8>,
    read: usize,
}

impl Talk<'_> {
    /// Calls `method` and waits for its answer; everything else the agent writes meanwhile is passed over.
    fn call(&mut self, id: u64, method: &str, params: &Value) -> Asked {
        let call = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let mut line = call.to_string().into_bytes();
        line.push(b'\n');
        if self.agent.write(&line).is_err() {
            return Asked::Failed("the agent ended before it answered");
        }
        loop {
            while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.pending.drain(..=end).collect();
                if let Some(Line::Json(mut message)) = parse(&line)
                    && message["id"] == id
                    && message.get("method").is_none()
                {
                    return match message.get("error") {
                        Some(error) => Asked::Refused(
                            error["message"]
                                .as_str()
                                .unwrap_or("it gave no reason")
                                .to_string(),
                        ),
                        None => Asked::Answer(message["result"].take()),
                    };
                }
            }
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Asked::Failed("the agent did not answer in time");
            }
            match self.agent.next(left.min(Duration::from_millis(200))) {
                Next::Piece(piece) if !piece.error => {
                    self.read += piece.bytes.len();
                    if self.read > MAX_ANSWER {
                        return Asked::Failed("the agent wrote more than an answer may be");
                    }
                    self.pending.extend_from_slice(&piece.bytes);
                }
                Next::Piece(_) | Next::Idle => {}
                Next::Ended => return Asked::Failed("the agent ended before it answered"),
            }
        }
    }
}
