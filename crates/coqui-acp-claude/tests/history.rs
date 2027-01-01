//! Claude Code's transcript as a standard history, and back: the recorded sessions round-trip with
//! nothing lost, a compaction keeps its summary, and an import keeps the rules for hostile histories.
#![cfg(feature = "history")]
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

mod support;

use coqui_acp_claude::history::{ImportOptions, export, export_file, import, import_file};
use coqui_acp_history::{
    Body, Document, Header, Line, Origin, Stop, StopReason, THINKING, TOOL_AS_NOTE,
};
use serde_json::{Value, json};
use support::{Scratch, fixtures};

const ID: &str = "0b2e9a4c-7a35-4d2f-9f0e-0f4f3f1f2a11";

fn fixture(name: &str) -> String {
    std::fs::read_to_string(fixtures().join(name)).unwrap()
}

fn values(text: &str) -> Vec<Value> {
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// What the model is given by a transcript: each message of the person or the assistant, as
/// `role` and content blocks, in order. What Claude Code keeps beside it (ids, times, the
/// permission it recorded) is not part of it.
fn conversation(text: &str) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for value in values(text) {
        let kind = value["type"].as_str().unwrap_or_default();
        if !matches!(kind, "user" | "assistant") || value["isSidechain"] == json!(true) {
            continue;
        }
        let content = &value["message"]["content"];
        let blocks = match content {
            Value::String(text) => vec![json!({"type": "text", "text": text})],
            Value::Array(blocks) => blocks.clone(),
            _ => Vec::new(),
        };
        for block in blocks {
            out.push((kind.to_owned(), block));
        }
    }
    out
}

/// The lines of a history without what only shows a tool's result (its diff or text), which is made from what
/// Claude Code keeps beside the conversation and is not part of it.
fn shown_alike(doc: &Document) -> Vec<Line> {
    doc.lines
        .iter()
        .cloned()
        .map(|mut line| {
            if let Body::Update { update } = &mut line.body
                && update["sessionUpdate"] == "tool_call_update"
            {
                update.as_object_mut().unwrap().remove("content");
            }
            line
        })
        .collect()
}

fn methods(doc: &Document) -> Vec<&'static str> {
    doc.lines.iter().map(|line| line.body.method()).collect()
}

fn updates(doc: &Document, kind: &str) -> Vec<Value> {
    doc.lines
        .iter()
        .filter_map(|line| match &line.body {
            Body::Update { update } if update["sessionUpdate"] == kind => Some(update.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_recorded_transcript_exports_as_a_history_with_its_tools_and_turns() {
    let doc = export(&fixture("turn.transcript.jsonl"), ID).unwrap();
    assert_eq!(doc.header.id, ID);
    assert_eq!(doc.header.origin.harness, "claude");
    assert_eq!(doc.header.origin.version.as_deref(), Some("2.1.318"));
    assert_eq!(
        doc.header.origin.session_id.as_deref(),
        Some("6f2c1b0e-0000-4000-8000-00000000c0de")
    );
    assert_eq!(doc.header.cwd.as_deref(), Some("C:\\coqui-fx\\w"));
    assert!(doc.header.digest.is_some());
    doc.check().unwrap();
    let methods = methods(&doc);
    assert_eq!(
        methods.iter().filter(|m| **m == "session/prompt").count(),
        2
    );
    assert_eq!(
        methods.iter().filter(|m| **m == "history/turn_end").count(),
        2
    );
    assert_eq!(methods.last(), Some(&"history/turn_end"));

    // Every tool call of the recording, with the kind, name and input it has natively.
    let calls = updates(&doc, "tool_call");
    let names: Vec<&str> = calls
        .iter()
        .map(|call| call["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["TodoWrite", "Read", "Edit", "Bash", "Write", "Grep"]
    );
    let by_name = |name: &str| calls.iter().find(|call| call["name"] == name).unwrap();
    assert_eq!(by_name("Edit")["kind"], "edit");
    assert_eq!(
        by_name("Edit")["rawInput"],
        json!({"replace_all": false, "file_path": "C:/coqui-fx/w/notes.txt", "old_string": "two", "new_string": "three"})
    );
    assert_eq!(by_name("Bash")["kind"], "execute");
    assert_eq!(by_name("Grep")["kind"], "search");
    assert_eq!(
        by_name("Read")["locations"],
        json!([{"path": "C:/coqui-fx/w/notes.txt"}])
    );

    // Their results: the output as the model was given it, and how each ended.
    let results = updates(&doc, "tool_call_update");
    assert_eq!(results.len(), 6);
    let read = results
        .iter()
        .find(|r| r["toolCallId"] == "toolu_standin_002_0")
        .unwrap();
    assert_eq!(read["status"], "completed");
    assert_eq!(read["rawOutput"], "1\tone\n2\ttwo\n3\t");
    let refused = results
        .iter()
        .find(|r| r["toolCallId"] == "toolu_standin_004_0")
        .unwrap();
    assert_eq!(refused["status"], "failed");
    assert_eq!(refused["rawOutput"], "The person refused this.");
    let edit = results
        .iter()
        .find(|r| r["toolCallId"] == "toolu_standin_003_0")
        .unwrap();
    assert_eq!(edit["content"][0]["type"], "diff");

    // The thinking keeps its signature where only Claude Code reads it.
    let thought = doc
        .lines
        .iter()
        .find(|line| matches!(&line.body, Body::Update { update } if update["sessionUpdate"] == "agent_thought_chunk"))
        .unwrap();
    assert_eq!(
        thought.meta.as_ref().unwrap()["dev.boriken.history/native"]["signature"],
        "c3RhbmQtaW4="
    );
    // The first prompt carries its three blocks.
    let Body::Prompt { prompt } = &doc.lines[0].body else {
        panic!("the first line is a prompt")
    };
    let kinds: Vec<&str> = prompt
        .iter()
        .map(|block| block["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["text", "image", "text"]);
}

#[test]
fn steer_transcript_keeps_a_queued_command_once() {
    use coqui_acp_claude::harness::event::{Content, Event};
    let attachment = include_str!("fixtures/steer_merged.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["way"] == "transcript")
        .unwrap()["line"]
        .clone();
    let duplicate = json!({"type": "user", "uuid": attachment["attachment"]["source_uuid"],
        "message": {"role": "user", "content": attachment["attachment"]["prompt"]}});
    let first = json!({"type": "user", "message": {"role": "user", "content": "First"}});
    let answer = json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": "BANANA"}]}});
    for middle in [
        vec![&attachment],
        vec![&attachment, &duplicate],
        vec![&duplicate, &attachment],
    ] {
        let rows: Vec<_> = std::iter::once(&first)
            .chain(middle)
            .chain(std::iter::once(&answer))
            .collect();
        let text = rows
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let doc = export(&text, ID).unwrap();
        let words = doc
            .lines
            .iter()
            .filter(|line| match &line.body {
                Body::Update { update } => update["content"]["text"] == "Also reply BANANA.",
                Body::Prompt { prompt } => prompt
                    .iter()
                    .any(|block| block["text"] == "Also reply BANANA."),
                _ => false,
            })
            .count();
        assert_eq!(words, 1);
        let (mut parser, _) = support::parser_of();
        let users = rows.into_iter().flat_map(|line| parser.history(line))
            .filter(|event| matches!(event, Event::UserChunk {content: Content::Text(text), ..} if text == "Also reply BANANA."))
            .count();
        assert_eq!(users, 1);
    }
}

#[test]
fn a_recorded_session_goes_from_claude_to_claude_with_nothing_lost() {
    let original = fixture("turn.transcript.jsonl");
    let doc = export(&original, ID).unwrap();
    let imported = import(&doc, "C:\\coqui-fx\\w", ID, &ImportOptions::default()).unwrap();
    assert!(imported.report.is_empty(), "{:?}", imported.report);
    assert!(!imported.closed_turn && imported.closed_calls == 0);
    // Every message the model is given, block for block.
    assert_eq!(conversation(&imported.text), conversation(&original));
    // And a history made of it is the history it came from.
    let again = export(&imported.text, ID).unwrap();
    assert_eq!(shown_alike(&again), shown_alike(&doc));
    // Claude Code can follow the chain: one root, every other line the child of the one before.
    let lines = values(&imported.text);
    assert_eq!(lines[0]["parentUuid"], Value::Null);
    for pair in lines.windows(2) {
        assert_eq!(pair[1]["parentUuid"], pair[0]["uuid"]);
    }
    assert!(
        lines
            .iter()
            .all(|line| line["sessionId"] == ID && line["cwd"] == "C:\\coqui-fx\\w")
    );
    assert!(
        lines
            .iter()
            .all(|line| matches!(line["type"].as_str(), Some("user" | "assistant")))
    );
}

#[test]
fn a_compaction_keeps_its_summary_and_seeds_the_session() {
    let original = fixture("compact.transcript.jsonl");
    let doc = export(&original, ID).unwrap();
    let summary = doc
        .lines
        .iter()
        .find_map(|line| match &line.body {
            Body::Compaction { summary, .. } => summary.clone(),
            _ => None,
        })
        .expect("the compaction has its summary");
    assert!(summary.starts_with("This session is being continued"));
    let imported = import(&doc, "C:\\coqui-fx\\w", ID, &ImportOptions::default()).unwrap();
    let lines = values(&imported.text);
    assert_eq!(lines[0]["subtype"], "compact_boundary");
    assert_eq!(lines[0]["compactMetadata"]["trigger"], "manual");
    assert_eq!(lines[1]["isCompactSummary"], true);
    assert_eq!(lines[1]["message"]["content"], summary.as_str());
    assert_eq!(imported.seeded_from.as_ref().unwrap().line, 4);
    // What came before the boundary is the summary now: nothing of it is written.
    assert!(!imported.text.contains("First answer."));
    // The summary goes to its own slot and nowhere else.
    assert_eq!(imported.text.matches(&summary[..40]).count(), 1);
    // Seeding without it is every line, and writes no summary.
    let options = ImportOptions::default().use_summary(false);
    let whole = import(&doc, "C:\\coqui-fx\\w", ID, &options).unwrap();
    assert!(whole.text.contains("First answer."));
    assert!(!whole.text.contains("isCompactSummary"));
    assert_eq!(whole.report.count("summary_missing"), 0);
}

/// A history of one turn: a prompt, a tool call with `tool`'s name and input, its result.
fn history(origin: &str, name: &str, input: Value, output: Value) -> Document {
    let mut doc = Document::new(Header::new(ID, Origin::new(origin)));
    doc.lines.push(Line::text_prompt("Run it."));
    doc.lines.push(Line::update(
        json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "hmm"}}),
    ));
    doc.lines.push(Line::update(
        json!({"sessionUpdate": "tool_call", "toolCallId": "call:1/../x", "name": name,
        "title": name, "kind": "other", "status": "pending", "rawInput": input}),
    ));
    doc.lines.push(Line::update(
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "call:1/../x",
        "status": "completed", "rawOutput": output}),
    ));
    doc.lines.push(Line::update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Done."}})));
    doc.lines
        .push(Line::turn_end(Stop::Acp(StopReason::EndTurn)));
    doc
}

#[test]
fn another_harnesss_tools_become_claudes_or_a_note_and_its_thinking_is_dropped() {
    let shell = history(
        "codex",
        "shell_command",
        json!({"command": "echo hi", "workdir": "/w", "timeout_ms": 5000}),
        json!("hi\n"),
    );
    let imported = import(&shell, "/w", ID, &ImportOptions::default()).unwrap();
    let lines = values(&imported.text);
    let call = lines
        .iter()
        .find(|l| l["message"]["content"][0]["type"] == "tool_use")
        .unwrap();
    assert_eq!(call["message"]["content"][0]["name"], "Bash");
    assert_eq!(
        call["message"]["content"][0]["input"],
        json!({"command": "echo hi", "timeout": 5000})
    );
    // A call id Claude Code would not take is made one it does.
    assert_eq!(call["message"]["content"][0]["id"], "call_1____x");
    let result = lines
        .iter()
        .find(|l| l["message"]["content"][0]["type"] == "tool_result")
        .unwrap();
    assert_eq!(
        result["message"]["content"][0]["tool_use_id"],
        "call_1____x"
    );
    assert_eq!(result["message"]["content"][0]["content"], "hi\n");
    assert_eq!(imported.report.count(THINKING), 1);
    assert_eq!(imported.report.count(TOOL_AS_NOTE), 0);

    let patch = history(
        "codex",
        "apply_patch",
        json!({"input": "*** Begin Patch\n*** End Patch\n"}),
        json!("done"),
    );
    let imported = import(&patch, "/w", ID, &ImportOptions::default()).unwrap();
    assert_eq!(imported.report.count(TOOL_AS_NOTE), 1);
    assert!(imported.text.contains("[Tool call: apply_patch"));
    assert!(!imported.text.contains("tool_use"));
}

#[test]
fn an_import_ends_what_the_history_left_open_and_grants_nothing() {
    let mut doc = Document::new(Header::new(ID, Origin::new("claude")));
    doc.lines.push(Line::text_prompt("Do it."));
    doc.lines.push(Line::update(
        json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "name": "Bash",
        "title": "ls", "kind": "execute", "status": "in_progress", "rawInput": {"command": "ls"}}),
    ));
    doc.lines.push(Line::new(Body::PermissionRequest {
        tool_call: json!({"toolCallId": "t1"}),
        options: vec![
            json!({"optionId": "allow_always", "name": "Always", "kind": "allow_always"}),
        ],
    }));
    doc.lines.push(Line::new(Body::PermissionAnswer {
        tool_call_id: "t1".into(),
        outcome: json!({"outcome": "selected", "optionId": "allow_always"}),
    }));
    let imported = import(&doc, "/w", ID, &ImportOptions::default()).unwrap();
    assert!(imported.closed_turn);
    assert_eq!(imported.closed_calls, 1);
    let lines = values(&imported.text);
    // The call has a result that says it did not run, and the turn ends interrupted.
    let result = lines
        .iter()
        .find(|l| l["message"]["content"][0]["type"] == "tool_result")
        .unwrap();
    assert_eq!(result["message"]["content"][0]["is_error"], true);
    assert_eq!(
        lines.last().unwrap()["message"]["content"],
        "[Request interrupted by user]"
    );
    // No grant, no rule, no snapshot.
    for forbidden in [
        "allow_always",
        "permission",
        "file-history-snapshot",
        "updatedPermissions",
    ] {
        assert!(!imported.text.contains(forbidden), "{forbidden}");
    }
}

#[test]
fn a_session_is_written_where_resume_finds_it_and_never_over_one() {
    let doc = export(&fixture("turn.transcript.jsonl"), ID).unwrap();
    let scratch = Scratch::new("history-files");
    let config = scratch.0.join("config");
    let cwd = scratch.0.join("work");
    let imported = import_file(&config, &cwd, ID, &doc, &ImportOptions::default()).unwrap();
    // A name the history holds is no path: the file is where the host's id and directory say.
    let path = coqui_acp_claude::transcript(&config, &cwd, ID).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), imported.text);
    let again = import_file(&config, &cwd, ID, &doc, &ImportOptions::default());
    assert!(again.is_err(), "an import never overwrites");
    // And it reads back as the history it was written from.
    let back = export_file(&config, &cwd, ID, 1 << 20).unwrap();
    assert_eq!(shown_alike(&back), shown_alike(&doc));
    assert!(
        export_file(&config, &cwd, ID, 100).is_err(),
        "a transcript past the bound is refused"
    );
    assert!(import(&doc, "/w", "../../x", &ImportOptions::default()).is_err());
}

// ------------------------------------------------------------------------------------------
// The provider
// ------------------------------------------------------------------------------------------

mod through_the_provider {
    use super::*;
    use coqui_acp_api::guatiao::library::Object;
    use coqui_acp_api::{
        AcpHarness, Environment, ProcessSpawner, SessionExport, SessionImport, line_too_large,
    };
    use coqui_acp_claude::{ClaudeProvider, ProviderSettings};
    use coqui_acp_harness::LocalSpawner;

    fn spawner() -> Object<dyn ProcessSpawner> {
        LocalSpawner::new().into_object()
    }

    /// A seeded transcript names the version a setting gives, and the newest tested one only when none is given.
    #[test]
    fn a_seeded_transcript_names_the_version_the_settings_give() {
        let text = export(&fixture("turn.transcript.jsonl"), ID)
            .unwrap()
            .to_string()
            .unwrap();
        for (setting, written) in [(Some("9.9.9"), "9.9.9"), (None, "2.1.318")] {
            let scratch = Scratch::new("provider-history-version");
            let work = scratch.0.join("work");
            let config = scratch.0.join("home");
            let mut environment = Environment::new();
            environment.insert("CLAUDE_CONFIG_DIR", config.to_string_lossy());
            let settings = ProviderSettings {
                import_version: setting.map(str::to_owned),
                ..ProviderSettings::default()
            };
            ClaudeProvider::new(settings)
                .import_session(
                    SessionImport::new(ID, work.to_string_lossy(), text.clone())
                        .environment(environment),
                    spawner(),
                )
                .expect("imported");
            let transcript = coqui_acp_claude::transcript(&config, &work, ID).expect("written");
            let first: Value = serde_json::from_str(
                std::fs::read_to_string(transcript)
                    .unwrap()
                    .lines()
                    .find(|line| line.contains("\"version\""))
                    .expect("a line naming a version"),
            )
            .unwrap();
            assert_eq!(first["version"], written);
        }
    }

    #[test]
    fn a_host_seeds_a_session_and_reads_it_back_in_pages() {
        let scratch = Scratch::new("provider-history");
        let work = scratch.0.join("work");
        let mut environment = Environment::new();
        environment.insert(
            "CLAUDE_CONFIG_DIR",
            scratch.0.join("home").to_string_lossy(),
        );
        let provider = ClaudeProvider::new(ProviderSettings::default());
        // A host seeds a session at its own UUID with no history: it is taken, empty, and read back as a history with
        // nothing in it. Starting it is the agent's business, which the contract suite holds to the kind.
        let empty_id = "22222222-3333-4444-8555-666666666666";
        let empty = |id: &str| {
            provider.import_session(
                SessionImport::new(id, work.to_string_lossy(), String::new())
                    .environment(environment.clone()),
                spawner(),
            )
        };
        assert!(
            empty(empty_id)
                .expect("an empty seed")
                .seeded_from
                .is_none()
        );
        assert!(empty(empty_id).is_err(), "the id names a session now");
        let header_only = provider
            .export_session(
                SessionExport::new(empty_id, work.to_string_lossy())
                    .environment(environment.clone()),
                spawner(),
            )
            .expect("an empty history");
        assert_eq!(header_only.text.lines().count(), 1);
        assert!(header_only.next.is_none());
        let doc = export(&fixture("turn.transcript.jsonl"), ID).unwrap();
        let text = doc.to_string().unwrap();
        let work_text = work.to_string_lossy().into_owned();
        let seed = |text: String| {
            provider.import_session(
                SessionImport::new(ID, &work_text, text).environment(environment.clone()),
                spawner(),
            )
        };
        let report = seed(text.clone()).expect("imported");
        assert!(report.seeded_from.is_some());
        assert!(report.losses.is_empty(), "{:?}", report.losses);
        assert!(!report.replayed(), "a native import is not a replay");
        assert!(seed(text).is_err(), "the id names a session now");
        let mut joined = String::new();
        let mut after: Option<String> = None;
        loop {
            let mut ask = SessionExport::new(ID, &work_text)
                .environment(environment.clone())
                .max_bytes(3000);
            if let Some(after) = &after {
                ask = ask.after(after.clone());
            }
            let page = provider.export_session(ask, spawner()).expect("a page");
            assert!(page.text.len() <= 3000 && page.text.ends_with('\n'));
            joined.push_str(&page.text);
            match page.next {
                Some(next) => after = Some(next),
                None => break,
            }
        }
        let back: coqui_acp_history::Document = joined.parse().expect("a history");
        assert_eq!(back.header.id, ID);
        assert_eq!(back.header.origin.harness, "claude");
        assert!(
            back.lines
                .iter()
                .any(|line| line.body.method() == "session/prompt")
        );
        let small = provider
            .export_session(
                SessionExport::new(ID, &work_text)
                    .environment(environment.clone())
                    .max_bytes(20),
                spawner(),
            )
            .expect_err("too small");
        assert!(line_too_large(small.message()).is_some());
        let other = "11111111-2222-4333-8444-555555555555";
        let missing = provider
            .export_session(
                SessionExport::new(other, &work_text).environment(environment),
                spawner(),
            )
            .expect_err("no such session");
        assert_eq!(
            missing.status,
            coqui_acp_api::guatiao::Status::GUATIAO_ERR_NOT_FOUND
        );
    }
}

/// A symbolic link made at `link` to `target`; `false` where the platform or the account cannot make one.
fn linked(target: &std::path::Path, link: &std::path::Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_dir(target, link);
    #[cfg(not(any(unix, windows)))]
    let made: std::io::Result<()> = Err(std::io::Error::other("no links"));
    made.is_ok()
}

#[test]
fn an_import_refuses_a_project_directory_that_is_a_link_and_names_it() {
    let doc = export(&fixture("turn.transcript.jsonl"), ID).unwrap();
    let scratch = Scratch::new("history-link");
    let real = scratch.0.join("real");
    let link = scratch.0.join("link");
    std::fs::create_dir_all(&real).unwrap();
    if !linked(&real, &link) {
        return;
    }
    let refused = import_file(
        &scratch.0.join("config"),
        &link,
        ID,
        &doc,
        &ImportOptions::default(),
    )
    .expect_err("a link is refused");
    assert!(
        refused.to_string().contains(&link.display().to_string()),
        "{refused}"
    );
    assert!(!scratch.0.join("config").exists(), "nothing was written");
    import_file(
        &scratch.0.join("config"),
        &real,
        ID,
        &doc,
        &ImportOptions::default(),
    )
    .expect("the directory itself is fine");
}

#[cfg(unix)]
#[test]
fn an_import_writes_files_and_folders_only_its_owner_can_open() {
    use std::os::unix::fs::PermissionsExt;
    let doc = export(&fixture("turn.transcript.jsonl"), ID).unwrap();
    let scratch = Scratch::new("history-mode");
    import_file(
        &scratch.0.join("config"),
        &scratch.0.join("work"),
        ID,
        &doc,
        &ImportOptions::default(),
    )
    .unwrap();
    let mode =
        |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let mut path =
        coqui_acp_claude::transcript(&scratch.0.join("config"), &scratch.0.join("work"), ID)
            .unwrap();
    assert_eq!(mode(&path), 0o600, "{path:?}");
    while path.pop()
        && path.starts_with(scratch.0.join("config"))
        && path != scratch.0.join("config")
    {
        assert_eq!(mode(&path), 0o700, "{path:?}");
    }
}
