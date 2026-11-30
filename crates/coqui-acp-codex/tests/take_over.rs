//! Codex's take-over: what its hook says of each of its tools, the hook as a session request carries it, and that stand-in payloads of
//! Codex's `exec_command` and `apply_patch` reach the environment (or are refused with the way to it) through the channel.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

use std::path::Path;
use std::sync::Arc;

use coqui_acp_codex::ENVIRONMENT_WAYS;
use coqui_acp_codex::take_over::{
    CHANNEL_VARIABLE, CodexHooks, FIRST_VERSION, META_KEY, read_meta,
};
use coqui_acp_env::hook::{HookCommand, HookKind, HookVendor, HooksRequest};
use coqui_acp_env::intercept::{
    Forwarder, Interception, KIND_EXEC, KIND_TOOL, Scope, Verdict, answer, evaluate, forward,
    rewritten,
};
use coqui_acp_env::link::AgentTools;
use coqui_acp_env::policy::{AllowAll, CallPolicy};
use coqui_acp_env::testing::MemoryEnvironment;
use coqui_acp_env::{Env, Link, Said, Way};
use serde_json::{Value, json};

fn memory_env() -> (Arc<Env>, Arc<MemoryEnvironment>) {
    let memory = Arc::new(MemoryEnvironment::new());
    (Arc::new(Env::new("box", memory.clone())), memory)
}

fn verdict(payload: &Value) -> Verdict {
    let (env, _) = memory_env();
    evaluate(
        &CodexHooks::hook(),
        &Scope::new(env.name(), &env.info()).session(Some("s")),
        &AllowAll,
        payload,
        &mut |shell, command| rewritten("\"host\" hook-forward", "ID", shell, command),
    )
}

/// Codex's `PreToolUse` input, as `codex app-server` 0.166.0 gives a hook (measured).
fn payload(tool: &str, input: &Value, mode: &str) -> Value {
    json!({"session_id": "s", "turn_id": "t", "transcript_path": null, "cwd": "/w", "hook_event_name": "PreToolUse",
        "model": "m", "permission_mode": mode, "tool_name": tool, "tool_input": input, "tool_use_id": "call_1"})
}

#[test]
fn codex_is_taken_over_natively_by_its_hook_or_given_tools() {
    assert_eq!(
        ENVIRONMENT_WAYS.all(),
        [Way::Native, Way::TakeOver, Way::Tools]
    );
    assert_eq!(
        ENVIRONMENT_WAYS.pick(&[Way::Native]),
        Some(Way::TakeOver),
        "a Codex too old for environments is taken over by its hook"
    );
}

#[test]
fn exec_command_is_rewritten_apply_patch_is_refused_with_the_way_and_what_touches_nothing_goes() {
    let Verdict::Rewrite(input) = verdict(&payload(
        "Bash",
        &json!({"command": "echo hi > a.txt"}),
        "default",
    )) else {
        panic!("a command is rewritten")
    };
    let command = input["command"].as_str().expect("a command");
    assert!(
        command.contains("env-exec") && command.contains("echo hi > a.txt"),
        "{command}"
    );
    let text = answer(&CodexHooks::hook(), Verdict::Rewrite(input)).expect("an answer");
    let answered: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(
        answered["hookSpecificOutput"]["permissionDecision"], "allow",
        "Codex takes a rewritten input only with a decision, which does not grant"
    );
    assert_eq!(
        answered["hookSpecificOutput"]["hookEventName"], "PreToolUse",
        "{answered}"
    );
    assert!(
        answered["hookSpecificOutput"]["updatedInput"]["command"]
            .as_str()
            .is_some_and(|text| text.contains("env-exec")),
        "{answered}"
    );

    let Verdict::Deny(why) = verdict(&payload(
        "apply_patch",
        &json!({"command": "*** Begin Patch\n*** Add File: p.txt\n+x\n*** End Patch\n"}),
        "default",
    )) else {
        panic!("apply_patch is refused")
    };
    assert!(
        why.contains("env_box") && why.contains("apply_patch"),
        "{why}"
    );

    for passes in ["mcp__other__tool", "mcp__env_box__fs_read"] {
        assert!(
            matches!(
                verdict(&payload(passes, &json!({}), "default")),
                Verdict::Pass
            ),
            "{passes}"
        );
    }
    for refused in ["view_image", "spawn_agent", "extension_echo", "write_stdin"] {
        assert!(
            matches!(
                verdict(&payload(refused, &json!({}), "default")),
                Verdict::Deny(_)
            ),
            "{refused}"
        );
    }
    let deny = answer(&CodexHooks::hook(), Verdict::Deny("why".to_owned())).expect("an answer");
    let deny: Value = serde_json::from_str(&deny).expect("JSON");
    assert_eq!(deny["hookSpecificOutput"]["permissionDecision"], "deny");
    assert_eq!(
        deny["hookSpecificOutput"]["permissionDecisionReason"],
        "why"
    );
}

#[test]
fn the_hook_reads_codexs_permission_modes_and_has_no_ask_answer() {
    let hook = CodexHooks::hook();
    assert!(hook.ask.is_none(), "Codex's PreToolUse takes no ask");
    assert_eq!(hook.min_version.as_deref(), Some(FIRST_VERSION));
    assert!(hook.started_by_answer);
    let word = |word: &str| {
        hook.modes
            .iter()
            .find(|each| each.word == word)
            .map(|each| each.mode.as_str())
    };
    assert_eq!(word("default"), Some("manual"));
    assert_eq!(word("acceptEdits"), Some("accept_edits"));
    assert_eq!(word("plan"), Some("plan"));
    assert_eq!(word("bypassPermissions"), Some("bypass"));
    assert_eq!(word("dontAsk"), Some("dont_ask"));
}

fn request(channel: &str) -> HooksRequest {
    HooksRequest::new(
        vec![
            HookCommand::new(
                HookKind::PreTool,
                format!("\"C:/host/canoa.exe\" hook-forward --channel \"{channel}\" env-tool"),
            ),
            HookCommand::new(
                HookKind::Start,
                format!("\"C:/host/canoa.exe\" hook-forward --channel \"{channel}\" env-start"),
            ),
        ],
        30,
    )
}

#[test]
fn the_command_names_the_session_by_a_variable_so_one_hash_serves_every_session_and_every_failure_blocks()
 {
    let first = CodexHooks
        .hooks_delivery(&request("C:/priv/a1/channel.json"))
        .expect("a delivery");
    let second = CodexHooks
        .hooks_delivery(&request("C:/priv/b2/channel.json"))
        .expect("a delivery");
    assert_eq!(
        first.meta, second.meta,
        "the command is the same for two sessions"
    );
    assert!(first.files.is_empty());
    let hook = &first.meta[META_KEY]["hooks"]["PreToolUse"];
    assert_eq!(hook.as_array().map(Vec::len), Some(1));
    let handler = &hook[0]["hooks"][0];
    assert_eq!(handler["type"], "command");
    assert_eq!(
        handler["timeout"], 35,
        "five seconds past the forwarder's budget"
    );
    let posix = handler["command"].as_str().expect("a command");
    assert!(
        posix.starts_with("\"C:/host/canoa.exe\" hook-forward --channel \"${COQUI_ACP_HOOK_DIR}/channel.json\" env-tool")
            && posix.contains("|| {")
            && posix.ends_with("exit 2; }"),
        "{posix}"
    );
    assert!(
        !posix.contains("a1") && !posix.contains("env-start"),
        "{posix}"
    );
    let windows = handler["commandWindows"].as_str().expect("a command");
    assert!(
        windows.contains("& \"C:/host/canoa.exe\" hook-forward --channel \"$env:COQUI_ACP_HOOK_DIR/channel.json\" env-tool")
            && windows.contains("catch")
            && windows.contains("exit 2"),
        "{windows}"
    );
    assert_eq!(first.meta[META_KEY]["env"][CHANNEL_VARIABLE], "{path}");

    // A command that is not the forwarder's own form is not turned into a hook.
    for bad in [
        "host hook-forward env-tool",
        "host --channel \"C:/x/other.json\" env-tool",
        "host --channel \"channel.json\" env-tool",
    ] {
        let one = HooksRequest::new(vec![HookCommand::new(HookKind::PreTool, bad)], 30);
        assert!(CodexHooks.hooks_delivery(&one).is_none(), "{bad}");
    }
    assert!(
        CodexHooks
            .hooks_delivery(&HooksRequest::new(Vec::new(), 30))
            .is_none()
    );
}

#[test]
fn a_session_request_carries_the_hook_in_the_codex_meta_with_the_variable_naming_the_folder() {
    let link = Link::builder()
        .serve(memory_env().0)
        .agent(AgentTools::Own {
            harness: "codex".to_owned(),
            vendor: Some(Arc::new(CodexHooks)),
            forwarder: Some(Forwarder::new("host")),
        })
        .build()
        .expect("built")
        .expect("a link");
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "session/new", "params": {"cwd": "/w", "mcpServers": []}});
    let Said::On(sent) = link.client_said(request.to_string().into_bytes()) else {
        panic!("it goes on")
    };
    let sent: Value = serde_json::from_slice(&sent).expect("JSON");
    let meta = sent["params"]["_meta"].as_object().expect("a _meta");
    let (groups, folder) = read_meta(meta).expect("read").expect("a hook");
    assert_eq!(groups.as_array().map(Vec::len), Some(1));
    assert_ne!(folder, "{path}", "the folder's own path is put in");
    assert!(
        Path::new(&folder).join("channel.json").is_file(),
        "the variable names the folder the channel file is in"
    );
    let command = groups[0]["hooks"][0]["command"]
        .as_str()
        .expect("a command");
    assert!(
        command.contains("hook-forward") && command.contains("env-tool"),
        "{command}"
    );
}

#[test]
fn only_the_one_hook_and_the_one_variable_are_taken_from_a_request() {
    let meta = |value: Value| value.as_object().cloned().expect("an object");
    assert_eq!(read_meta(&meta(json!({}))).expect("ok"), None);
    assert_eq!(read_meta(&meta(json!({"other": 1}))).expect("ok"), None);
    let good = |hooks: Value, env: Value| meta(json!({"codex": {"hooks": hooks, "env": env}}));
    let handler = json!({"type": "command", "command": "x"});
    let ok = good(
        json!({"PreToolUse": [{"hooks": [handler.clone()]}]}),
        json!({CHANNEL_VARIABLE: "/d"}),
    );
    assert!(read_meta(&ok).expect("ok").is_some());
    for (hooks, env) in [
        (
            json!({"PostToolUse": [{"hooks": [handler.clone()]}]}),
            json!({CHANNEL_VARIABLE: "/d"}),
        ),
        (
            json!({"PreToolUse": [{"hooks": [handler.clone()]}], "SessionStart": []}),
            json!({CHANNEL_VARIABLE: "/d"}),
        ),
        (
            json!({"PreToolUse": [{"hooks": [handler.clone()]}, {"hooks": [handler.clone()]}]}),
            json!({CHANNEL_VARIABLE: "/d"}),
        ),
        (
            json!({"PreToolUse": [{"hooks": [handler.clone(), handler.clone()]}]}),
            json!({CHANNEL_VARIABLE: "/d"}),
        ),
        (
            json!({"PreToolUse": [{"hooks": [{"type": "mcp_tool"}]}]}),
            json!({CHANNEL_VARIABLE: "/d"}),
        ),
        (
            json!({"PreToolUse": [{"hooks": [handler.clone()]}]}),
            json!({"CODEX_HOME": "/d"}),
        ),
        (
            json!({"PreToolUse": [{"hooks": [handler.clone()]}]}),
            json!({CHANNEL_VARIABLE: "/d", "PATH": "/x"}),
        ),
        (
            json!({"PreToolUse": [{"hooks": [handler.clone()]}]}),
            json!({}),
        ),
    ] {
        assert!(
            read_meta(&good(hooks.clone(), env.clone())).is_err(),
            "{hooks} {env}"
        );
    }
}

/// An interception of `CodexHooks` over the memory environment, with one session request's channel.
fn opened(
    policy: Arc<dyn CallPolicy>,
) -> (Interception, std::path::PathBuf, Arc<MemoryEnvironment>) {
    let (env, memory) = memory_env();
    let interception = Interception::open(
        env,
        Arc::new(CodexHooks),
        Forwarder::new("host"),
        policy,
        &[],
    )
    .expect("the channel opens");
    interception
        .plugin_for("1", "/w")
        .expect("the hook is written");
    let channel = interception.channel_of("1").expect("a channel");
    (interception, channel, memory)
}

fn forwarded(kind: &str, channel: &Path, id: Option<&str>, stdin: &[u8]) -> (u8, Vec<u8>, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = forward("host", kind, channel, id, stdin, &mut out, &mut err);
    (status, out, String::from_utf8_lossy(&err).into_owned())
}

#[test]
fn a_stand_in_exec_command_payload_runs_in_the_environment_and_a_stand_in_apply_patch_payload_is_refused_there()
 {
    let (interception, channel, memory) = opened(Arc::new(AllowAll));
    let call = payload("Bash", &json!({"command": "echo through-codex"}), "default");
    let (status, out, err) = forwarded(KIND_TOOL, &channel, None, call.to_string().as_bytes());
    assert_eq!(status, 0, "{err}");
    let answered: Value = serde_json::from_slice(&out).expect("JSON");
    assert_eq!(
        answered["hookSpecificOutput"]["permissionDecision"],
        "allow"
    );
    let command = answered["hookSpecificOutput"]["updatedInput"]["command"]
        .as_str()
        .expect("a command");
    let id: String = command
        .split("env-exec ")
        .nth(1)
        .expect("env-exec")
        .chars()
        .take_while(char::is_ascii_hexdigit)
        .collect();
    assert!(
        !memory
            .log()
            .iter()
            .any(|line| line.contains("through-codex")),
        "nothing runs until Codex runs the rewritten command"
    );
    let (status, out, err) = forwarded(KIND_EXEC, &channel, Some(&id), b"");
    assert_eq!(
        (status, out.as_slice()),
        (0, &b"through-codex\n"[..]),
        "{err}"
    );
    assert!(
        memory
            .log()
            .iter()
            .any(|line| line.starts_with("spawn") && line.contains("echo through-codex")),
        "{:?}",
        memory.log()
    );

    let patch = payload(
        "apply_patch",
        &json!({"command": "*** Begin Patch\n*** Add File: p.txt\n+x\n*** End Patch\n"}),
        "default",
    );
    let (status, out, err) = forwarded(KIND_TOOL, &channel, None, patch.to_string().as_bytes());
    assert_eq!(status, 0, "{err}");
    let answered: Value = serde_json::from_slice(&out).expect("JSON");
    assert_eq!(answered["hookSpecificOutput"]["permissionDecision"], "deny");
    assert!(
        answered["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .is_some_and(|why| why.contains("env_box") && why.contains("apply_patch")),
        "{answered}"
    );
    assert!(
        !memory.log().iter().any(|line| line.contains("p.txt")),
        "a refused patch touches nothing"
    );
    drop(interception);
}

#[test]
fn the_answer_to_the_session_request_says_the_hook_is_in_force_so_no_start_hook_is_needed() {
    let (interception, _, _) = opened(Arc::new(AllowAll));
    assert!(!interception.started("sess"), "not before the answer");
    interception.answered("1", Some("sess"));
    assert!(interception.started("sess"));
    let _ = KIND_EXEC;
}
