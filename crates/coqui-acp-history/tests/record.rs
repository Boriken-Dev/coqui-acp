//! A session recorded from the messages a client exchanges with any ACP agent: the history it builds
//! reads back, orders its turns, and holds v1 and v2 updates as the agent sent them.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

use coqui_acp_history::conversation::{Conversation, Item};
use coqui_acp_history::record::{Direction, SessionRecorder};
use coqui_acp_history::{Body, Document, Origin, Stop, StopReason};
use serde_json::{Value, json};

const ID: &str = "0b2e9a4c-7a35-4d2f-9f0e-0f4f3f1f2a11";
const SESSION: &str = "agent-session-7";

fn recorder() -> SessionRecorder {
    SessionRecorder::new(ID, Origin::new("stand-in"))
}

fn sent(recorder: &mut SessionRecorder, message: Value) {
    recorder.observe(Direction::Sent, &message);
}

fn received(recorder: &mut SessionRecorder, message: Value) {
    recorder.observe(Direction::Received, &message);
}

fn update(recorder: &mut SessionRecorder, update: Value) {
    received(
        recorder,
        json!({"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": SESSION, "update": update}}),
    );
}

fn chunk(kind: &str, text: &str) -> Value {
    json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}})
}

/// The opening of a session: initialize, then session/new.
fn open(recorder: &mut SessionRecorder, version: u64) {
    sent(
        recorder,
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {"protocolVersion": version}}),
    );
    received(
        recorder,
        json!({"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": version,
            "agentInfo": {"name": "stand-in", "version": "1.2.3"}}}),
    );
    sent(
        recorder,
        json!({"jsonrpc": "2.0", "id": 1, "method": "session/new",
            "params": {"cwd": "/work/project", "mcpServers": []}}),
    );
    received(
        recorder,
        json!({"jsonrpc": "2.0", "id": 1, "result": {"sessionId": SESSION,
            "modes": {"currentModeId": "ask", "availableModes": []}}}),
    );
}

fn prompt(recorder: &mut SessionRecorder, id: u64, text: &str) {
    sent(
        recorder,
        json!({"jsonrpc": "2.0", "id": id, "method": "session/prompt",
            "params": {"sessionId": SESSION, "prompt": [{"type": "text", "text": text}]}}),
    );
}

fn stop(recorder: &mut SessionRecorder, id: u64, reason: &str) {
    received(
        recorder,
        json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": reason}}),
    );
}

fn bodies(doc: &Document) -> Vec<&'static str> {
    doc.lines
        .iter()
        .map(|line| match &line.body {
            Body::Prompt { .. } => "prompt",
            Body::Update { .. } => "update",
            Body::Cancel => "cancel",
            Body::PermissionRequest { .. } => "request",
            Body::PermissionAnswer { .. } => "answer",
            Body::TurnEnd { .. } => "end",
            Body::Compaction { .. } => "compaction",
            _ => "other",
        })
        .collect()
}

#[test]
fn a_v1_session_is_recorded_whole_and_round_trips_through_export() {
    let mut rec = recorder();
    open(&mut rec, 1);
    prompt(&mut rec, 2, "fix the test");
    update(&mut rec, chunk("agent_thought_chunk", "look first"));
    update(&mut rec, chunk("agent_message_chunk", "Running "));
    update(&mut rec, chunk("agent_message_chunk", "it."));
    update(
        &mut rec,
        json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "cargo test",
            "kind": "execute", "status": "pending", "rawInput": {"command": "cargo test"}}),
    );
    update(
        &mut rec,
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
            "rawOutput": "1 failed"}),
    );
    update(
        &mut rec,
        json!({"sessionUpdate": "plan", "entries": [
            {"content": "fix it", "priority": "high", "status": "pending"}]}),
    );
    update(
        &mut rec,
        json!({"sessionUpdate": "current_mode_update", "currentModeId": "code"}),
    );
    stop(&mut rec, 2, "end_turn");

    let doc = rec.finish().expect("a recording is a history");
    assert_eq!(doc.header.id, ID);
    assert_eq!(doc.header.origin.harness, "stand-in");
    assert_eq!(doc.header.origin.version.as_deref(), Some("1.2.3"));
    assert_eq!(doc.header.origin.session_id.as_deref(), Some(SESSION));
    assert_eq!(doc.header.cwd.as_deref(), Some("/work/project"));
    assert_eq!(doc.header.acp_version, Some(1));
    assert_eq!(doc.header.mode.as_deref(), Some("code"));
    assert_eq!(
        bodies(&doc),
        [
            "prompt", "update", "update", "update", "update", "update", "update", "update", "end"
        ]
    );
    assert_eq!(
        doc.lines.last().map(|line| &line.body),
        Some(&Body::TurnEnd {
            stop: Stop::Acp(StopReason::EndTurn),
            error: None
        })
    );

    // Export and read back: the same history, and a conversation a writer can use.
    let text = doc.to_string().expect("it writes");
    let again: Document = text.parse().expect("what was written reads");
    assert_eq!(again.lines, doc.lines);
    let conversation = Conversation::of(&again, true);
    let kinds: Vec<&str> = conversation
        .items
        .iter()
        .map(|item| match item {
            Item::Prompt { .. } => "prompt",
            Item::Message { .. } => "message",
            Item::Thought { .. } => "thought",
            Item::Call { .. } => "call",
            Item::Result { .. } => "result",
            Item::Plan { .. } => "plan",
            Item::TurnEnd { .. } => "end",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "prompt", "thought", "message", "call", "result", "plan", "end"
        ]
    );
    let call = conversation.call("t1").expect("the call");
    assert_eq!(call.raw_input, Some(json!({"command": "cargo test"})));
    assert_eq!(call.raw_output, Some(json!("1 failed")));
}

#[test]
fn a_mode_the_client_set_is_recorded_when_the_agent_said_nothing() {
    let mut rec = recorder();
    open(&mut rec, 1);
    sent(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 5, "method": "session/set_mode",
            "params": {"sessionId": SESSION, "modeId": "plan"}}),
    );
    received(&mut rec, json!({"jsonrpc": "2.0", "id": 5, "result": {}}));
    let doc = rec.finish().unwrap();
    assert_eq!(doc.header.mode.as_deref(), Some("plan"));
    let Body::Update { update } = &doc.lines[0].body else {
        panic!("the mode change is an update: {:?}", doc.lines);
    };
    assert_eq!(update["sessionUpdate"], "current_mode_update");
    assert_eq!(update["currentModeId"], "plan");
}

#[test]
fn a_mode_the_agent_announced_is_not_recorded_twice() {
    let mut rec = recorder();
    open(&mut rec, 1);
    sent(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 5, "method": "session/set_mode",
            "params": {"sessionId": SESSION, "modeId": "plan"}}),
    );
    update(
        &mut rec,
        json!({"sessionUpdate": "current_mode_update", "currentModeId": "plan"}),
    );
    received(&mut rec, json!({"jsonrpc": "2.0", "id": 5, "result": {}}));
    let doc = rec.finish().unwrap();
    assert_eq!(doc.lines.len(), 1);
}

#[test]
fn a_cancel_and_a_permission_are_recorded_in_their_turn() {
    let mut rec = recorder();
    open(&mut rec, 1);
    prompt(&mut rec, 2, "delete it");
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 90, "method": "session/request_permission",
            "params": {"sessionId": SESSION, "toolCall": {"toolCallId": "t9"},
                "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]}}),
    );
    sent(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 90,
            "result": {"outcome": {"outcome": "selected", "optionId": "allow"}}}),
    );
    sent(
        &mut rec,
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": SESSION}}),
    );
    stop(&mut rec, 2, "cancelled");
    let doc = rec.finish().unwrap();
    assert_eq!(
        bodies(&doc),
        ["prompt", "request", "answer", "cancel", "end"]
    );
    doc.check().expect("the order rules hold");
    assert_eq!(
        doc.lines[2].body,
        Body::PermissionAnswer {
            tool_call_id: "t9".into(),
            outcome: json!({"outcome": "selected", "optionId": "allow"}),
        }
    );
}

/// A turn with one permission request, answered `allow` with `meta` as the response's `_meta`.
fn answered_with_meta(mut rec: SessionRecorder, meta: &Value) -> SessionRecorder {
    open(&mut rec, 1);
    prompt(&mut rec, 2, "delete it");
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 90, "method": "session/request_permission",
            "params": {"sessionId": SESSION, "toolCall": {"toolCallId": "t9"},
                "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]}}),
    );
    sent(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 90,
            "result": {"outcome": {"outcome": "selected", "optionId": "allow"}, "_meta": meta}}),
    );
    stop(&mut rec, 2, "end_turn");
    rec
}

fn allowed() -> Body {
    Body::PermissionAnswer {
        tool_call_id: "t9".into(),
        outcome: json!({"outcome": "selected", "optionId": "allow"}),
    }
}

#[test]
fn a_permission_answers_meta_is_kept_on_its_line_and_is_no_part_of_the_conversation() {
    let meta = json!({"example.org/how": {"by": "a person"}});
    let doc = answered_with_meta(recorder(), &meta).finish().unwrap();
    assert_eq!(doc.lines[2].body, allowed());
    assert_eq!(doc.lines[2].meta, Some(meta));

    let again: Document = doc.to_string().unwrap().parse().unwrap();
    assert_eq!(again.lines, doc.lines);
    let shown = format!("{:?}", Conversation::of(&again, true).items);
    assert!(!shown.contains("a person"), "{shown}");
}

#[test]
fn a_meta_the_line_cannot_hold_is_left_out_and_the_answer_stays() {
    let doc = answered_with_meta(recorder(), &json!("not an object"))
        .finish()
        .unwrap();
    assert_eq!(doc.lines[2].body, allowed());
    assert_eq!(doc.lines[2].meta, None);

    let long = json!({"example.org/how": "x".repeat(1000)});
    let rec = answered_with_meta(recorder().max_line_bytes(600), &long);
    assert_eq!(rec.skipped(), 1);
    let doc = rec.finish().unwrap();
    assert_eq!(doc.lines[2].body, allowed());
    assert_eq!(doc.lines[2].meta, None);
}

#[test]
fn a_failed_prompt_ends_its_turn_with_the_error_and_a_turn_cut_short_stays_open() {
    let mut rec = recorder();
    open(&mut rec, 1);
    prompt(&mut rec, 2, "one");
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32000, "message": "rate limited"}}),
    );
    prompt(&mut rec, 3, "two");
    let doc = rec.finish().unwrap();
    assert_eq!(bodies(&doc), ["prompt", "end", "prompt"]);
    assert_eq!(
        doc.lines[1].body,
        Body::TurnEnd {
            stop: Stop::Error,
            error: Some("rate limited".into())
        }
    );
    assert!(doc.check().unwrap().open_turn);
}

#[test]
fn another_sessions_updates_and_unknown_messages_are_not_recorded() {
    let mut rec = recorder();
    open(&mut rec, 1);
    prompt(&mut rec, 2, "hi");
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "someone-else", "update": chunk("agent_message_chunk", "no")}}),
    );
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "method": "x/unknown", "params": {}}),
    );
    received(&mut rec, json!("not a message"));
    update(&mut rec, json!({"no": "sessionUpdate"}));
    stop(&mut rec, 2, "end_turn");
    let doc = rec.finish().unwrap();
    assert_eq!(bodies(&doc), ["prompt", "end"]);
}

#[test]
fn a_v2_session_is_recorded_as_the_agent_sent_it() {
    let mut rec = recorder();
    open(&mut rec, 2);
    prompt(&mut rec, 2, "list files");
    update(
        &mut rec,
        json!({"sessionUpdate": "agent_thought", "messageId": "m0",
            "content": [{"type": "text", "text": "plan it"}]}),
    );
    update(
        &mut rec,
        json!({"sessionUpdate": "agent_message", "messageId": "m1",
            "content": [{"type": "text", "text": "I will list "}]}),
    );
    update(
        &mut rec,
        json!({"sessionUpdate": "agent_message", "messageId": "m1",
            "content": [{"type": "text", "text": "I will list them."}]}),
    );
    update(
        &mut rec,
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "name": "Bash",
            "title": "ls", "kind": "execute", "status": "in_progress",
            "rawInput": {"command": "ls"}}),
    );
    update(
        &mut rec,
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
            "rawOutput": "a b"}),
    );
    update(
        &mut rec,
        json!({"sessionUpdate": "plan_update", "plan": {"type": "items", "planId": "p1",
            "entries": [{"content": "list", "priority": "low", "status": "completed"}]}}),
    );
    stop(&mut rec, 2, "end_turn");
    let doc = rec.finish().unwrap();
    assert_eq!(doc.header.acp_version, Some(2));
    let text = doc.to_string().unwrap();
    let again: Document = text.parse().unwrap();
    assert_eq!(again.lines, doc.lines);
    let conversation = Conversation::of(&again, true);
    let messages: Vec<&str> = conversation
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Message { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        messages,
        ["I will list them."],
        "a v2 message replaces its earlier content"
    );
    assert!(
        conversation
            .items
            .iter()
            .any(|item| matches!(item, Item::Thought { text, .. } if text == "plan it"))
    );
    let call = conversation
        .call("t1")
        .expect("a v2 update announces the call");
    assert!(call.announced);
    assert_eq!(call.name.as_deref(), Some("Bash"));
    assert_eq!(call.raw_output, Some(json!("a b")));
    assert!(
        conversation
            .items
            .iter()
            .any(|item| matches!(item, Item::Plan { entries, .. } if entries.len() == 1))
    );
}

#[test]
fn a_v2_compaction_becomes_a_boundary_with_its_summary() {
    let mut rec = recorder();
    open(&mut rec, 2);
    prompt(&mut rec, 2, "go on");
    stop(&mut rec, 2, "end_turn");
    update(
        &mut rec,
        json!({"sessionUpdate": "compaction_summary_chunk", "compactionId": "c1",
            "content": {"type": "text", "text": "We fixed "}}),
    );
    update(
        &mut rec,
        json!({"sessionUpdate": "compaction_summary_chunk", "compactionId": "c1",
            "content": {"type": "text", "text": "the test."}}),
    );
    update(
        &mut rec,
        json!({"sessionUpdate": "compaction_update", "compactionId": "c1", "status": "completed"}),
    );
    let doc = rec.finish().unwrap();
    let boundary = doc
        .lines
        .iter()
        .find_map(|line| match &line.body {
            Body::Compaction { summary, .. } => Some(summary.clone()),
            _ => None,
        })
        .expect("a boundary");
    assert_eq!(boundary.as_deref(), Some("We fixed the test."));
    assert_eq!(doc.seed().summary, Some("We fixed the test."));
}

#[test]
fn a_time_given_is_kept_and_a_bad_one_refused() {
    let mut rec = recorder();
    open(&mut rec, 1);
    rec.observe_at(
        Direction::Sent,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "session/prompt",
            "params": {"sessionId": SESSION, "prompt": [{"type": "text", "text": "x"}]}}),
        Some("2026-11-12T10:00:00Z"),
    );
    rec.observe_at(
        Direction::Received,
        &json!({"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}),
        Some("not a time"),
    );
    let doc = rec.finish().unwrap();
    assert_eq!(doc.lines[0].at.as_deref(), Some("2026-11-12T10:00:00Z"));
    assert_eq!(doc.lines[1].at, None);
}

#[test]
fn an_update_too_large_for_the_bounds_is_skipped_and_counted() {
    let mut rec = recorder().max_line_bytes(256);
    open(&mut rec, 1);
    prompt(&mut rec, 2, "hi");
    update(&mut rec, chunk("agent_message_chunk", &"x".repeat(1000)));
    update(&mut rec, chunk("agent_message_chunk", "ok"));
    stop(&mut rec, 2, "end_turn");
    assert_eq!(rec.skipped(), 1);
    let doc = rec.finish().unwrap();
    assert_eq!(bodies(&doc), ["prompt", "update", "end"]);
}

#[test]
fn a_recording_stops_at_its_line_limit_and_says_so() {
    let mut rec = recorder().max_lines(4);
    open(&mut rec, 1);
    prompt(&mut rec, 2, "hi");
    for n in 0..10 {
        update(&mut rec, chunk("agent_message_chunk", &n.to_string()));
    }
    stop(&mut rec, 2, "end_turn");
    assert!(rec.truncated());
    let doc = rec.finish().unwrap();
    assert!(
        doc.lines.len() <= 3,
        "the header counts as a line: {}",
        doc.lines.len()
    );
    doc.check().expect("what was kept is a valid history");
}

fn nested(depth: usize) -> Value {
    let mut value = json!("x");
    for _ in 0..depth {
        value = json!({"a": value});
    }
    value
}

#[test]
fn an_update_the_writer_would_refuse_is_skipped_and_the_recording_still_finishes() {
    let mut rec = recorder();
    open(&mut rec, 1);
    prompt(&mut rec, 2, "hi");
    // Deeper than the writer's bounds, shallower than the parser's limit.
    update(
        &mut rec,
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "rawOutput": nested(70)}),
    );
    let wide: Vec<Value> = (0..600_000).map(|n| json!(n)).collect();
    update(
        &mut rec,
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "rawOutput": wide}),
    );
    update(&mut rec, chunk("agent_message_chunk", "kept"));
    stop(&mut rec, 2, "end_turn");
    assert_eq!(rec.skipped(), 2);
    let doc = rec.finish().expect("what was recorded can be exported");
    assert_eq!(bodies(&doc), ["prompt", "update", "end"]);
    doc.to_string().expect("it writes");
}

#[test]
fn a_header_value_the_format_refuses_is_dropped_not_fatal() {
    let mut rec = recorder();
    sent(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": 1}}),
    );
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 0,
            "agentInfo": {"name": "x", "version": "1.\u{7}2"}}}),
    );
    sent(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 1, "method": "session/new",
            "params": {"cwd": "relative/dir", "mcpServers": []}}),
    );
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s\u{7}1",
            "modes": {"currentModeId": "m\u{1}", "availableModes": []},
            "models": {"currentModelId": "mo\u{2}del"}}}),
    );
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s\u{7}1",
            "update": {"sessionUpdate": "current_mode_update", "currentModeId": "x\u{3}"}}}),
    );
    let doc = rec
        .finish()
        .expect("a refused value is dropped, the recording stays");
    assert_eq!(doc.header.origin.session_id, None);
    assert_eq!(doc.header.origin.version, None);
    assert_eq!(doc.header.mode, None);
    assert_eq!(doc.header.model, None);
    assert_eq!(doc.header.cwd, None);
    assert_eq!(doc.header.acp_version, None);
    // The session was still followed.
    assert_eq!(bodies(&doc), ["update"]);
}

#[test]
fn a_recording_stops_at_its_byte_limit_and_stays_importable() {
    let mut rec = recorder().max_total_bytes(3000);
    open(&mut rec, 1);
    prompt(&mut rec, 2, "hi");
    for _ in 0..40 {
        update(&mut rec, chunk("agent_message_chunk", &"y".repeat(200)));
    }
    stop(&mut rec, 2, "end_turn");
    assert!(rec.truncated());
    let doc = rec.finish().unwrap();
    let text = doc.to_string().unwrap();
    assert!(text.len() <= 3000, "{} bytes", text.len());
    text.parse::<Document>().expect("it reads back");
}

#[test]
fn only_the_session_the_recorder_saw_opened_is_followed() {
    let mut rec = recorder();
    // Before any open, nothing is anyone's.
    update(&mut rec, chunk("agent_message_chunk", "early"));
    prompt(&mut rec, 9, "early prompt");
    open(&mut rec, 1);
    // A second open does not move it.
    sent(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 7, "method": "session/new", "params": {"cwd": "/x", "mcpServers": []}}),
    );
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 7, "result": {"sessionId": "other"}}),
    );
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "other", "update": chunk("agent_message_chunk", "no")}}),
    );
    update(&mut rec, chunk("agent_message_chunk", "yes"));
    let doc = rec.finish().unwrap();
    assert_eq!(bodies(&doc), ["update"]);
    assert_eq!(doc.header.origin.session_id.as_deref(), Some(SESSION));
}

#[test]
fn a_session_given_to_the_constructor_is_the_only_one_followed() {
    let mut rec = recorder().session("fixed");
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": SESSION, "update": chunk("agent_message_chunk", "no")}}),
    );
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "fixed", "update": chunk("agent_message_chunk", "yes")}}),
    );
    let doc = rec.finish().unwrap();
    assert_eq!(bodies(&doc), ["update"]);
    assert_eq!(doc.header.origin.session_id.as_deref(), Some("fixed"));
}

#[test]
fn a_permission_asked_twice_for_one_call_is_recorded_once_and_answered_once() {
    let mut rec = recorder();
    open(&mut rec, 1);
    prompt(&mut rec, 2, "go");
    for id in [90, 91] {
        received(
            &mut rec,
            json!({"jsonrpc": "2.0", "id": id, "method": "session/request_permission",
                "params": {"sessionId": SESSION, "toolCall": {"toolCallId": "t9"},
                    "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]}}),
        );
    }
    for id in [91, 90] {
        sent(
            &mut rec,
            json!({"jsonrpc": "2.0", "id": id,
                "result": {"outcome": {"outcome": "selected", "optionId": "allow"}}}),
        );
    }
    stop(&mut rec, 2, "end_turn");
    let doc = rec.finish().unwrap();
    assert_eq!(bodies(&doc), ["prompt", "request", "answer", "end"]);
    doc.check().unwrap();
}

#[test]
fn a_recording_at_its_byte_limit_with_times_and_a_late_header_reads_back() {
    let limit = 20_000;
    let mut rec = recorder().max_total_bytes(limit);
    open(&mut rec, 1);
    let at = "2026-11-12T10:00:00.123456+02:00";
    rec.observe_at(
        Direction::Sent,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "session/prompt",
            "params": {"sessionId": SESSION, "prompt": [{"type": "text", "text": "x"}]}}),
        Some(at),
    );
    for n in 0..400 {
        rec.observe_at(
            Direction::Received,
            &json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": SESSION,
                "update": chunk("agent_message_chunk", &n.to_string())}}),
            Some(at),
        );
    }
    // A late, maximal header.
    rec.observe_at(
        Direction::Received,
        &json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": SESSION,
            "update": {"sessionUpdate": "current_mode_update", "currentModeId": "m".repeat(256)}}}),
        Some(at),
    );
    assert!(rec.truncated());
    let doc = rec.finish().unwrap();
    let bytes = doc.to_vec().unwrap();
    assert!(
        bytes.len() as u64 <= limit,
        "{} bytes over {limit}",
        bytes.len()
    );
    Document::from_slice(&bytes).expect("it reads back");
}

#[test]
fn a_failed_resume_does_not_make_its_session_the_one_followed() {
    let mut rec = recorder();
    sent(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 1, "method": "session/resume",
            "params": {"sessionId": "gone", "cwd": "/w", "mcpServers": []}}),
    );
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32002, "message": "no such session"}}),
    );
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "gone", "update": chunk("agent_message_chunk", "ghost")}}),
    );
    sent(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": "/w", "mcpServers": []}}),
    );
    received(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": SESSION}}),
    );
    update(&mut rec, chunk("agent_message_chunk", "real"));
    let doc = rec.finish().unwrap();
    assert_eq!(bodies(&doc), ["update"]);
    assert_eq!(doc.header.origin.session_id.as_deref(), Some(SESSION));
}

#[test]
fn a_resume_that_succeeds_is_followed_from_its_answer() {
    let mut rec = recorder();
    sent(
        &mut rec,
        json!({"jsonrpc": "2.0", "id": 1, "method": "session/resume",
            "params": {"sessionId": SESSION, "cwd": "/w", "mcpServers": []}}),
    );
    received(&mut rec, json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
    update(&mut rec, chunk("agent_message_chunk", "back"));
    let doc = rec.finish().unwrap();
    assert_eq!(bodies(&doc), ["update"]);
    assert_eq!(doc.header.origin.session_id.as_deref(), Some(SESSION));
}

#[test]
fn a_line_is_counted_with_its_time_to_the_byte() {
    use coqui_acp_history::Line;
    let at = "2026-11-12T10:00:00.123456+02:00";
    let update_value = chunk("agent_message_chunk", "exactly");
    let exact = Line::update(update_value.clone())
        .at(at)
        .to_json()
        .unwrap()
        .len() as u64;
    let message = json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": SESSION, "update": update_value}});
    for (limit, kept) in [(exact, 1), (exact - 1, 0)] {
        let mut rec = recorder().max_line_bytes(limit);
        open(&mut rec, 1);
        rec.observe_at(Direction::Received, &message, Some(at));
        assert_eq!(rec.skipped(), 1 - kept, "limit {limit}");
        assert_eq!(
            rec.finish().unwrap().lines.len() as u64,
            kept,
            "limit {limit}"
        );
    }
}

#[test]
fn a_recording_of_a_hundred_thousand_timed_lines_reads_back_at_the_default_limit() {
    let at = "2026-11-12T10:00:00.123456+02:00";
    let mut rec = recorder();
    open(&mut rec, 1);
    let message = json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": SESSION, "update": chunk("agent_message_chunk", &"y".repeat(100))}});
    for _ in 0..100_000 {
        rec.observe_at(Direction::Received, &message, Some(at));
    }
    assert!(
        rec.truncated(),
        "a hundred thousand lines are more than 16 MiB"
    );
    let doc = rec.finish().unwrap();
    let bytes = doc.to_vec().unwrap();
    assert!(bytes.len() as u64 <= coqui_acp_history::DEFAULT_DOCUMENT_MAX_TOTAL_BYTES);
    Document::from_slice(&bytes).expect("it reads back under the document limit");
}
