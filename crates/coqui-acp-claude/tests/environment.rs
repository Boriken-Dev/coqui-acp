//! Claude Code's take-over: what its hook says of each of its tools, how the hook is given to it, and that a session request carries
//! the plugin through the `_meta` the adapter reads.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

use std::path::Path;
use std::sync::Arc;

use coqui_acp_claude::environment::{ClaudeHooks, ENVIRONMENT_WAYS, PLUGIN};
use coqui_acp_env::hook::{HookCommand, HookKind, HookVendor, HooksRequest};
use coqui_acp_env::intercept::{Forwarder, Scope, Verdict, evaluate, rewritten};
use coqui_acp_env::link::AgentTools;
use coqui_acp_env::policy::{Action, AllowAll, Call, CallPolicy, Decision};
use coqui_acp_env::testing::MemoryEnvironment;
use coqui_acp_env::{Env, Link, Said, Way};
use serde_json::{Value, json};

fn env() -> Arc<Env> {
    Arc::new(Env::new("box", Arc::new(MemoryEnvironment::new())))
}

fn verdict(payload: &Value) -> Verdict {
    let env = env();
    evaluate(
        &ClaudeHooks::hook(),
        &Scope::new(env.name(), &env.info()).session(Some("s")),
        &AllowAll,
        payload,
        &mut |shell, command| rewritten("\"host\" hook-forward", "ID", shell, command),
    )
}

fn tool(name: &str) -> Value {
    json!({"tool_name": name, "tool_input": {"command": "ls", "file_path": "/w/a"}, "permission_mode": "default"})
}

#[test]
fn claude_code_takes_over_and_offers_tools_and_nothing_else() {
    assert_eq!(ENVIRONMENT_WAYS.all(), [Way::TakeOver, Way::Tools]);
    assert!(!ENVIRONMENT_WAYS.supports(Way::Native) && !ENVIRONMENT_WAYS.supports(Way::Served));
    assert_eq!(
        ENVIRONMENT_WAYS.pick(&[Way::TakeOver]),
        Some(Way::Tools),
        "with its hooks off it falls back to the tools"
    );
}

#[test]
fn every_tool_claude_code_has_is_run_in_the_environment_refused_with_the_way_or_let_through() {
    for shell in ["Bash", "PowerShell", "Monitor"] {
        assert!(
            matches!(verdict(&tool(shell)), Verdict::Rewrite(_)),
            "{shell}"
        );
    }
    for file in [
        "Read",
        "Write",
        "Edit",
        "MultiEdit",
        "NotebookEdit",
        "Grep",
        "Glob",
        "LS",
    ] {
        let Verdict::Deny(why) = verdict(&tool(file)) else {
            panic!("{file} is refused")
        };
        assert!(why.contains("env_box"), "{file}: {why}");
    }
    for passes in [
        "Task",
        "Agent",
        "TodoWrite",
        "AskUserQuestion",
        "WebFetch",
        "WebSearch",
        "BashOutput",
        "mcp__env_box__fs_read",
    ] {
        assert_eq!(verdict(&tool(passes)), Verdict::Pass, "{passes}");
    }
    // A tool Claude Code gains later is refused, not let through.
    assert!(matches!(verdict(&tool("SomethingNew")), Verdict::Deny(_)));
}

/// Refuses what reads `.env` and asks about what writes `notes`.
struct Protects;

impl CallPolicy for Protects {
    fn judge(&self, _: &Call<'_>) -> Result<(), String> {
        Ok(())
    }

    fn decide(&self, call: &Call<'_>) -> Decision {
        match call.action {
            Action::Read(path) if path.ends_with(".env") => {
                Decision::Deny(format!("{path} is protected"))
            }
            Action::Write(path) if path.ends_with("notes") => {
                Decision::Ask(format!("write {path}?"))
            }
            _ => Decision::Allow,
        }
    }
}

#[test]
fn claude_codes_calls_to_the_environments_tools_are_judged_whatever_its_mode() {
    let env = env();
    let policy = |tool: &str, mode: &str, input: Value| {
        evaluate(
            &ClaudeHooks::hook(),
            &Scope::new(env.name(), &env.info()),
            &Protects,
            &json!({"tool_name": tool, "tool_input": input, "permission_mode": mode}),
            &mut |shell, command| rewritten("\"host\" hook-forward", "ID", shell, command),
        )
    };
    for mode in [
        "default",
        "acceptEdits",
        "auto",
        "plan",
        "dontAsk",
        "bypassPermissions",
    ] {
        assert_eq!(
            policy("mcp__env_box__fs_read", mode, json!({"path": "/w/.env"})),
            Verdict::Deny("/w/.env is protected".to_owned()),
            "{mode}"
        );
        assert!(
            matches!(
                policy(
                    "mcp__env_box__fs_write",
                    mode,
                    json!({"path": "/w/notes", "content": "x"})
                ),
                Verdict::Ask { .. }
            ),
            "{mode}"
        );
        assert_eq!(
            policy("mcp__env_box__fs_read", mode, json!({"path": "/w/a"})),
            Verdict::Pass,
            "{mode}"
        );
    }
    // A server that is not an environment's is the person's own and is not judged here.
    assert_eq!(
        policy(
            "mcp__github__fs_read",
            "default",
            json!({"path": "/w/.env"})
        ),
        Verdict::Pass
    );
}

#[test]
fn a_claude_code_older_than_the_hooks_failure_handling_is_refused_and_a_current_one_is_taken_over()
{
    assert_eq!(ClaudeHooks::hook().min_version.as_deref(), Some("2.1.295"));
    assert_eq!(
        ClaudeHooks::hook().home_variable.as_deref(),
        Some("CLAUDE_CONFIG_DIR")
    );
    assert_eq!(
        ClaudeHooks::hook().call_name_at.as_deref(),
        Some("/claudeCode/toolName"),
        "where the adapter puts a call's tool name"
    );
    for (title, refused) in [
        ("Claude Code 2.1.294", true),
        ("Claude Code 2.1.295", false),
    ] {
        let link = Link::builder()
            .serve(env())
            .agent(AgentTools::Own {
                harness: "claude".to_owned(),
                vendor: Some(Arc::new(ClaudeHooks)),
                forwarder: Some(Forwarder::new("host")),
            })
            .build()
            .expect("built")
            .expect("a link");
        let _ = link.client_said(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1}})
                .to_string()
                .into_bytes(),
        );
        link.agent_said(
            json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1, "agentInfo": {"name": "claude-agent-acp", "title": title}}})
                .to_string()
                .as_bytes(),
        );
        let said = link.client_said(
            json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": "/w", "mcpServers": []}})
                .to_string()
                .into_bytes(),
        );
        assert_eq!(matches!(said, Said::Answered(_)), refused, "{title}");
    }
}

#[test]
fn claude_codes_hook_has_an_ask_answer_that_makes_it_ask_the_person_in_every_mode() {
    let hook = ClaudeHooks::hook();
    let ask = hook.ask.as_deref().expect("an ask answer");
    let answered: Value = serde_json::from_str(ask).expect("JSON");
    assert_eq!(answered["hookSpecificOutput"]["permissionDecision"], "ask");
    let text = coqui_acp_env::intercept::answer(
        &hook,
        Verdict::Ask {
            reason: "push to main".to_owned(),
            input: None,
        },
    )
    .expect("an answer");
    let answered: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(
        answered["hookSpecificOutput"]["permissionDecisionReason"],
        "push to main"
    );
}

#[test]
fn the_pre_tool_hook_blocks_on_any_failure_and_the_start_hook_only_reports() {
    let request = HooksRequest::new(
        vec![
            HookCommand::new(HookKind::PreTool, "fwd env-tool"),
            HookCommand::new(HookKind::Start, "fwd env-start"),
        ],
        30,
    );
    let delivery = ClaudeHooks
        .hooks_delivery(&request)
        .expect("Claude Code takes hooks");
    let file = |path: &str| {
        let text = &delivery
            .files
            .iter()
            .find(|file| file.path == path)
            .expect(path)
            .text;
        serde_json::from_str::<Value>(text).expect("JSON")
    };
    let hooks = file("hooks/hooks.json");
    let pre = &hooks["hooks"]["PreToolUse"][0];
    assert_eq!(pre["matcher"], "*");
    assert_eq!(pre["hooks"][0]["command"], "fwd env-tool || exit 2");
    assert_eq!(pre["hooks"][0]["onFailure"], "block");
    assert_eq!(
        pre["hooks"][0]["timeout"], 35,
        "a margin past the forwarder's own budget"
    );
    let start = &hooks["hooks"]["SessionStart"][0]["hooks"][0];
    assert_eq!(start["command"], "fwd env-start");
    assert!(
        start.get("onFailure").is_none()
            && hooks["hooks"]["SessionStart"][0].get("matcher").is_none()
    );
    assert_eq!(file(".claude-plugin/plugin.json")["name"], PLUGIN);
}

#[test]
fn a_session_request_loads_the_plugin_through_the_claude_code_meta() {
    let link = Link::builder()
        .serve(env())
        .agent(AgentTools::Own {
            harness: "claude".to_owned(),
            vendor: Some(Arc::new(ClaudeHooks)),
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
    let plugin = &sent["params"]["_meta"]["claudeCode"]["options"]["plugins"][0];
    assert_eq!(plugin["type"], "local");
    let path = plugin["path"].as_str().expect("a path");
    assert_ne!(path, "{path}", "the folder's own path is put in");
    assert!(Path::new(path).join(".claude-plugin/plugin.json").is_file());
    let hooks = std::fs::read_to_string(Path::new(path).join("hooks/hooks.json")).expect("hooks");
    assert!(
        hooks.contains("hook-forward") && hooks.contains("env-tool") && hooks.contains("onFailure"),
        "{hooks}"
    );
}
