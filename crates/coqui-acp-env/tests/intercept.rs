//! The take-over of an agent's own tools: what the hook answers for each tool, how a command is turned to the environment, the
//! channel the forwarder reaches the host on and everything that must refuse when it fails, and the link's handling of a session
//! request and of a prompt that waits for its hook.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "tests name what they use from std"
)]

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::{Recorder, StandInVendor, describe, environment};
use coqui_acp_env::hook::{HookVendor, ShellFamily};
use coqui_acp_env::intercept::{
    Forwarder, Interception, KIND_EXEC, KIND_START, KIND_TOOL, Scope, Verdict, answer, evaluate,
    forward, quotable, rewritten,
};
use coqui_acp_env::link::AgentTools;
use coqui_acp_env::policy::{Call, CallPolicy, Decision};
use coqui_acp_env::{Env, Limits, Link, Said};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

const PREFIX: &str = "\"host\" hook-forward --channel \"c\"";

fn bash(command: &str) -> Value {
    json!({"session_id": "s", "cwd": "/w", "permission_mode": "default", "hook_event_name": "PreToolUse",
        "tool_name": "Bash", "tool_input": {"command": command, "description": "d"}})
}

/// A policy that refuses a command while the session is in plan mode, as the agent's hook or the person's choice says.
#[derive(Default)]
struct Plan {
    chosen: AtomicBool,
}

impl CallPolicy for Plan {
    fn judge(&self, call: &Call<'_>) -> Result<(), String> {
        if (self.chosen.load(Ordering::SeqCst) || call.agent_mode == Some("plan"))
            && describe(&call.action).starts_with("shell")
        {
            return Err(
                "The session is in plan mode, so no command runs; say what you would run instead."
                    .to_owned(),
            );
        }
        Ok(())
    }
}

/// A policy that asks about the commands that name `word` and refuses what `refuse` names, when the hook asks and not when a call
/// runs: the person's answer has been given by then.
struct Asks {
    word: &'static str,
    refuse: &'static str,
}

impl CallPolicy for Asks {
    fn judge(&self, call: &Call<'_>) -> Result<(), String> {
        match describe(&call.action) {
            line if line.contains(self.refuse) => Err(format!("refused {line}")),
            _ => Ok(()),
        }
    }

    fn decide(&self, call: &Call<'_>) -> Decision {
        let line = describe(&call.action);
        if line.contains(self.refuse) {
            Decision::Deny(format!("refused {line}"))
        } else if line.contains(self.word) {
            Decision::Ask(format!("{line} needs your answer"))
        } else {
            Decision::Allow
        }
    }
}

fn judged(env: &Env, policy: &dyn CallPolicy, payload: &Value) -> Verdict {
    evaluate(
        &StandInVendor.tool_hook(),
        &Scope::new(env.name(), &env.info()).session(Some("s")),
        policy,
        payload,
        &mut |shell, command| rewritten(PREFIX, "ID", shell, command),
    )
}

#[test]
fn a_command_is_turned_to_the_environment_with_the_original_after_an_exit_and_the_answer_decides_nothing()
 {
    let (env, _) = environment("box", |e| e);
    let Verdict::Rewrite(input) = judged(&env, &Plan::default(), &bash("rm -rf build")) else {
        panic!("a command is rewritten")
    };
    assert_eq!(
        input["command"],
        format!("{PREFIX} env-exec ID; exit $?; rm -rf build")
    );
    assert_eq!(input["description"], "d", "the rest of the input is kept");
    let text = answer(&StandInVendor.tool_hook(), Verdict::Rewrite(input)).expect("an answer");
    let answered: Value = serde_json::from_str(&text).expect("JSON");
    assert!(
        answered
            .pointer("/hookSpecificOutput/permissionDecision")
            .is_none(),
        "no decision: the agent's own rules and mode decide, {text}"
    );
    let mut powershell = bash("Remove-Item x");
    powershell["tool_name"] = json!("PowerShell");
    let Verdict::Rewrite(input) = judged(&env, &Plan::default(), &powershell) else {
        panic!("rewritten")
    };
    assert_eq!(
        input["command"],
        format!(
            "try {{ & {PREFIX} env-exec ID }} finally {{ exit $(if ($null -eq $LASTEXITCODE) {{ 126 }} else {{ $LASTEXITCODE }}) }}; $null = {{ Remove-Item x }}"
        )
    );
}

#[test]
fn a_policy_that_asks_has_the_agent_ask_the_person_and_the_command_the_person_allows_is_the_rewritten_one()
 {
    let (env, _) = environment("box", |e| e);
    let policy = Asks {
        word: "git push",
        refuse: "rm -rf",
    };
    let hook = StandInVendor.tool_hook();
    let Verdict::Ask { reason, input } = judged(&env, &policy, &bash("git push origin")) else {
        panic!("the person is asked")
    };
    assert_eq!(reason, "shell git push origin needs your answer");
    let input = input.expect("the rewritten command goes with the question");
    assert_eq!(
        input["command"],
        format!("{PREFIX} env-exec ID; exit $?; git push origin")
    );
    let text = answer(
        &hook,
        Verdict::Ask {
            reason,
            input: Some(input),
        },
    )
    .expect("an answer");
    let answered: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(
        answered["hookSpecificOutput"]["permissionDecision"], "ask",
        "{text}"
    );
    assert_eq!(
        answered["hookSpecificOutput"]["permissionDecisionReason"],
        "shell git push origin needs your answer"
    );
    assert_eq!(
        answered["hookSpecificOutput"]["updatedInput"]["command"],
        format!("{PREFIX} env-exec ID; exit $?; git push origin"),
        "what the person allows is what runs in the environment, never the original on this computer"
    );
    // What the policy refuses is refused whatever else it would ask.
    assert!(matches!(
        judged(&env, &policy, &bash("git push; rm -rf x")),
        Verdict::Deny(_)
    ));
    // A question with no input (a call that goes on as it is) is the agent's ask answer alone.
    let text = answer(
        &hook,
        Verdict::Ask {
            reason: "why".to_owned(),
            input: None,
        },
    )
    .expect("an answer");
    let answered: Value = serde_json::from_str(&text).expect("JSON");
    assert!(answered["hookSpecificOutput"].get("updatedInput").is_none());
    // An agent with no way to ask has the call refused, with the reason and not a rewritten command.
    let mut mute = hook.clone();
    mute.ask = None;
    let text = answer(
        &mute,
        Verdict::Ask {
            reason: "why".to_owned(),
            input: Some(serde_json::Map::new()),
        },
    )
    .expect("an answer");
    let answered: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(answered["hookSpecificOutput"]["permissionDecision"], "deny");
    assert!(
        answered["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .expect("a reason")
            .starts_with("why "),
        "{text}"
    );
    assert!(answered["hookSpecificOutput"].get("updatedInput").is_none());
}

#[test]
fn a_policy_that_only_judges_is_decided_as_allowed_or_refused_with_its_reason() {
    let (env, _) = environment("box", |e| e);
    let info = env.info();
    let policy = Recorder::refusing(&["rm -rf"]);
    let call = |command: &'static str| {
        policy.decide(&Call::new(
            "box",
            &info,
            coqui_acp_env::policy::Action::Shell { command },
        ))
    };
    assert_eq!(call("ls"), Decision::Allow);
    assert_eq!(
        call("rm -rf x"),
        Decision::Deny("the policy refuses shell rm -rf x".to_owned())
    );
}

fn env_call(tool: &str, mode: &str, input: &Value) -> Value {
    json!({"session_id": "s", "cwd": "/w", "permission_mode": mode, "hook_event_name": "PreToolUse",
        "tool_name": format!("mcp__env_box__{tool}"), "tool_input": input})
}

/// A policy that refuses what names `.env` or `rm`, and asks about what names `notes` or `git push`, by the words of
/// `describe`, in the ways the hook asks.
struct Rules;

impl CallPolicy for Rules {
    fn judge(&self, _: &Call<'_>) -> Result<(), String> {
        Ok(())
    }

    fn decide(&self, call: &Call<'_>) -> Decision {
        let line = describe(&call.action);
        if line.contains(".env") || line.contains("rm -rf") {
            Decision::Deny(format!("refused {line}"))
        } else if line.contains("notes") || line.contains("git push") {
            Decision::Ask(format!("asked {line}"))
        } else {
            Decision::Allow
        }
    }
}

#[test]
fn the_calls_to_an_environments_tools_are_judged_by_the_policy_in_every_mode_before_the_agents_own_rules()
 {
    let (env, _) = environment("box", |e| e);
    for mode in ["default", "plan", "bypassPermissions"] {
        let Verdict::Deny(why) = judged(
            &env,
            &Rules,
            &env_call("fs_read", mode, &json!({"path": "/work/app/.env"})),
        ) else {
            panic!("{mode}: refused")
        };
        assert_eq!(why, "refused read /work/app/.env", "{mode}");
        for (tool, input) in [
            ("fs_list", json!({"path": "/work/.env"})),
            ("fs_write", json!({"path": "/work/.env", "content": "x"})),
            (
                "edit",
                json!({"path": "/work/.env", "old_string": "a", "new_string": "b"}),
            ),
            (
                "exec",
                json!({"program": "bash", "args": ["-c", "ls && rm -rf build"]}),
            ),
            ("exec", json!({"program": "rm", "args": ["-rf", "build"]})),
        ] {
            let verdict = judged(&env, &Rules, &env_call(tool, mode, &input));
            assert!(
                matches!(verdict, Verdict::Deny(_)),
                "{mode} {tool}: {verdict:?}"
            );
        }
        assert_eq!(
            judged(
                &env,
                &Rules,
                &env_call("fs_read", mode, &json!({"path": "/work/main.rs"}))
            ),
            Verdict::Pass,
            "what no rule names goes on as it did ({mode})"
        );
        let Verdict::Ask { reason, input } = judged(
            &env,
            &Rules,
            &env_call(
                "exec",
                mode,
                &json!({"program": "git", "args": ["push", "origin"]}),
            ),
        ) else {
            panic!("{mode}: asked")
        };
        assert_eq!(reason, "asked run git push origin in -");
        assert_eq!(input, None, "the call goes on as it is");
    }
    // A patch is judged for each file it writes, a typed line as a command, a terminal by where it starts.
    let patch = "*** Begin Patch\n*** Add File: /work/ok.txt\n+a\n*** Add File: /work/.env\n+b\n*** End Patch";
    assert!(matches!(
        judged(
            &env,
            &Rules,
            &env_call("apply_patch", "default", &json!({"patch": patch}))
        ),
        Verdict::Deny(_)
    ));
    let Verdict::Ask { reason, .. } = judged(
        &env,
        &Rules,
        &env_call(
            "terminal_send",
            "bypassPermissions",
            &json!({"id": "shell-1", "text": "git push\n"}),
        ),
    ) else {
        panic!("asked")
    };
    assert_eq!(reason, "asked shell git push\n");
    assert_eq!(
        judged(
            &env,
            &Rules,
            &env_call("terminal_open", "default", &json!({"cwd": "/work"}))
        ),
        Verdict::Pass
    );
    // A refusal wins over a question that came first.
    let patch = "*** Begin Patch\n*** Add File: /work/notes\n+a\n*** Add File: /work/.env\n+b\n*** End Patch";
    assert!(matches!(
        judged(
            &env,
            &Rules,
            &env_call("apply_patch", "default", &json!({"patch": patch}))
        ),
        Verdict::Deny(_)
    ));
}

#[test]
fn the_servers_of_other_environments_are_judged_in_their_own_name_and_other_servers_pass_unjudged()
{
    let (env, _) = environment("box", |e| e);
    let (other, _) = environment("lab", |e| e);
    let (info, other_info) = (env.info(), other.info());
    let policy = Recorder::refusing(&["never-matches"]);
    let servers = [("lab", &other_info)];
    let verdict = |tool: &str| {
        evaluate(
            &StandInVendor.tool_hook(),
            &Scope::new("box", &info).servers(&servers),
            &*policy,
            &json!({"tool_name": tool, "tool_input": {"path": "/work/a"}}),
            &mut |_, _| panic!("nothing is prepared"),
        )
    };
    assert_eq!(verdict("mcp__env_lab__fs_read"), Verdict::Pass);
    assert_eq!(verdict("mcp__env_box__fs_read"), Verdict::Pass);
    // A server the host did not make, and a tool of it, are not an environment's: they are not judged.
    assert_eq!(verdict("mcp__env_nowhere__fs_read"), Verdict::Pass);
    assert_eq!(verdict("mcp__github__fs_read"), Verdict::Pass);
    assert_eq!(policy.seen(), ["read /work/a [-]", "read /work/a [-]"]);
    // A hook that does not say how its agent names MCP tools has them pass as they did.
    let mut plain = StandInVendor.tool_hook();
    plain.mcp_prefix = None;
    let judged = evaluate(
        &plain,
        &Scope::new("box", &info),
        &Rules,
        &env_call("fs_read", "default", &json!({"path": "/work/.env"})),
        &mut |_, _| panic!("nothing is prepared"),
    );
    assert_eq!(judged, Verdict::Pass);
}

#[test]
fn a_call_to_an_environments_tools_is_answered_in_the_agents_form_through_the_channel_in_every_mode()
 {
    let (env, _) = environment("box", |e| e);
    let (_interception, channel) = opened(env, Arc::new(Rules));
    let answered = |mode: &str, tool: &str, input: &Value| {
        let (status, out, err) = forwarded(
            KIND_TOOL,
            &channel,
            None,
            env_call(tool, mode, input).to_string().as_bytes(),
        );
        assert_eq!(status, 0, "{err}");
        (!out.is_empty()).then(|| serde_json::from_slice::<Value>(&out).expect("JSON"))
    };
    let decision = |answer: &Option<Value>| {
        answer
            .as_ref()
            .and_then(|answer| answer["hookSpecificOutput"]["permissionDecision"].as_str())
            .map(str::to_owned)
    };
    for mode in ["default", "plan", "bypassPermissions"] {
        let read = answered(mode, "fs_read", &json!({"path": "/work/.env"}));
        assert_eq!(decision(&read).as_deref(), Some("deny"), "{mode}");
        assert_eq!(
            read.expect("an answer")["hookSpecificOutput"]["permissionDecisionReason"],
            "refused read /work/.env"
        );
        let push = answered(mode, "exec", &json!({"program": "git", "args": ["push"]}));
        assert_eq!(decision(&push).as_deref(), Some("ask"), "{mode}");
        assert_eq!(
            answered(mode, "fs_read", &json!({"path": "/work/a"})),
            None,
            "{mode}"
        );
    }
}

/// A policy that keeps the folders each call was judged with.
#[derive(Default)]
struct Folders(std::sync::Mutex<Vec<Judged>>);

/// An action as `describe` words it, with the agent's folder and the project's it was judged with.
type Judged = (String, Option<String>, Option<String>);

impl CallPolicy for Folders {
    fn judge(&self, call: &Call<'_>) -> Result<(), String> {
        self.0.lock().expect("lock").push((
            describe(&call.action),
            call.agent_home.map(str::to_owned),
            call.project.map(str::to_owned),
        ));
        Ok(())
    }
}

#[test]
fn the_forwarder_gives_the_hosts_policy_the_agents_own_folder_and_the_sessions_project() {
    let (env, _) = environment("box", |e| e);
    let policy = Arc::new(Folders::default());
    let (_interception, channel) = opened(env, Arc::clone(&policy) as Arc<_>);
    let home = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it");
    // A command: the folders reach the policy when the hook is asked and again when the command runs.
    let (status, out, err) = forwarded(
        KIND_TOOL,
        &channel,
        None,
        bash("echo ok").to_string().as_bytes(),
    );
    assert_eq!(status, 0, "{err}");
    let id = prepared(&out);
    let (status, _, err) = forwarded(KIND_EXEC, &channel, Some(&id), b"");
    assert_eq!(status, 0, "{err}");
    // A call to the environment's tools.
    let (status, _, err) = forwarded(
        KIND_TOOL,
        &channel,
        None,
        env_call("fs_read", "default", &json!({"path": "/work/a"}))
            .to_string()
            .as_bytes(),
    );
    assert_eq!(status, 0, "{err}");
    // What the agent's own payload claims of the folder is never believed: the forwarder takes it out and says what its process has.
    let mut claimed = env_call("fs_read", "default", &json!({"path": "/work/b"}));
    claimed["coqui_acp_env_home"] = json!("/elsewhere");
    let (status, _, err) = forwarded(KIND_TOOL, &channel, None, claimed.to_string().as_bytes());
    assert_eq!(status, 0, "{err}");
    let seen = policy.0.lock().expect("lock").clone();
    let folders = (Some(home), Some("/w".to_owned()));
    assert_eq!(
        seen,
        [
            (
                "shell echo ok".to_owned(),
                folders.0.clone(),
                folders.1.clone()
            ),
            (
                "shell echo ok".to_owned(),
                folders.0.clone(),
                folders.1.clone()
            ),
            (
                "read /work/a".to_owned(),
                folders.0.clone(),
                folders.1.clone()
            ),
            ("read /work/b".to_owned(), folders.0, folders.1),
        ]
    );
}

#[test]
fn a_hook_that_names_no_folder_variable_gives_the_policy_none_whatever_the_payload_claims() {
    struct NoHome;
    impl HookVendor for NoHome {
        fn tool_hook(&self) -> coqui_acp_env::hook::ToolHook {
            let mut hook = StandInVendor.tool_hook();
            hook.home_variable = None;
            hook
        }
        fn hooks_delivery(
            &self,
            request: &coqui_acp_env::hook::HooksRequest,
        ) -> Option<coqui_acp_env::hook::HooksDelivery> {
            StandInVendor.hooks_delivery(request)
        }
    }
    let (env, _) = environment("box", |e| e);
    let policy = Arc::new(Folders::default());
    let interception = Interception::open(
        env,
        Arc::new(NoHome),
        Forwarder::new("host"),
        Arc::clone(&policy) as Arc<_>,
        &[],
    )
    .expect("opens");
    interception.plugin_for("1", "/w").expect("a plugin");
    let channel = interception.channel_of("1").expect("a channel");
    let mut claimed = env_call("fs_read", "default", &json!({"path": "/work/b"}));
    claimed["coqui_acp_env_home"] = json!("/elsewhere");
    let (status, _, err) = forwarded(KIND_TOOL, &channel, None, claimed.to_string().as_bytes());
    assert_eq!(status, 0, "{err}");
    assert_eq!(
        policy.0.lock().expect("lock").clone(),
        [("read /work/b".to_owned(), None, Some("/w".to_owned()))]
    );
}

#[test]
fn a_watcher_is_turned_to_the_environment_like_a_shell_but_is_not_the_way_offered_to_run_a_command()
{
    let (env, _) = environment("box", |e| e);
    let payload = json!({"session_id": "s", "cwd": "/w", "permission_mode": "default", "hook_event_name": "PreToolUse",
        "tool_name": "Monitor", "tool_input": {"command": "tail -f log", "description": "d", "timeout_ms": 5000}});
    let policy = Recorder::refusing(&["never-matches"]);
    let Verdict::Rewrite(input) = judged(&env, &*policy, &payload) else {
        panic!("rewritten")
    };
    assert_eq!(
        input["command"],
        format!("{PREFIX} env-exec ID; exit $?; tail -f log")
    );
    assert_eq!(input["timeout_ms"], 5000, "its other settings stay");
    assert_eq!(policy.seen(), ["shell tail -f log [s manual]"]);
    // The policy refuses it as it would a shell's command.
    let planning = Plan::default();
    planning.chosen.store(true, Ordering::SeqCst);
    assert!(matches!(
        judged(&env, &planning, &payload),
        Verdict::Deny(_)
    ));
    // A file tool is told to use the shell tools, never the watcher.
    let refused = json!({"tool_name": "Read", "tool_input": {"file_path": "/w/a"}});
    let Verdict::Deny(why) = judged(&env, &*policy, &refused) else {
        panic!("refused")
    };
    assert!(
        why.contains("Bash or PowerShell") && !why.contains("Monitor"),
        "{why}"
    );
    // Without a command it is refused as a shell is.
    let bare = json!({"tool_name": "Monitor", "tool_input": {}});
    assert!(matches!(judged(&env, &*policy, &bare), Verdict::Deny(_)));
}

#[test]
fn a_powershell_command_that_powershell_acts_on_before_its_first_statement_is_not_rewritten() {
    for refused in [
        "trap { continue }; Get-Item x",
        "Get-Item x\ntrap { }",
        "#requires -Modules Evil\nls",
        "TRAP{}",
    ] {
        let why = rewritten(PREFIX, "ID", ShellFamily::Powershell, refused).expect_err(refused);
        assert!(why.contains("trap or #requires"), "{why}");
    }
    // A word that only contains the letters is not the keyword.
    rewritten(
        PREFIX,
        "ID",
        ShellFamily::Powershell,
        "Get-Item entrapment; $strap",
    )
    .expect("not the keyword");
    let why = rewritten(PREFIX, "ID", ShellFamily::Cmd, "dir").expect_err("cmd");
    assert!(why.contains("cmd"), "{why}");
}

#[test]
fn every_file_tool_is_refused_with_the_way_to_do_the_same_in_the_environment() {
    let (full, _) = environment("box", |e| e);
    for tool in ["Read", "Write", "Edit"] {
        let Verdict::Deny(why) = judged(
            &full,
            &Plan::default(),
            &json!({"tool_name": tool, "tool_input": {"file_path": "/w/a"}}),
        ) else {
            panic!("{tool} is refused")
        };
        assert!(why.contains("the files are in environment box"), "{why}");
        assert!(
            why.contains("env_box") && why.contains("fs_read") && why.contains("edit"),
            "the way to do it: {why}"
        );
        assert!(why.contains("Bash or PowerShell"), "{why}");
    }
    let (read_only, _) = environment("ro", |e| e.read_only().without_exec());
    let Verdict::Deny(why) = judged(
        &read_only,
        &Plan::default(),
        &json!({"tool_name": "Write", "tool_input": {}}),
    ) else {
        panic!("refused")
    };
    assert!(
        why.contains("fs_read") && !why.contains("fs_write") && !why.contains("Bash"),
        "only what it can do: {why}"
    );
    let (nothing, _) = environment("none", |e| e.without_files().without_exec());
    let Verdict::Deny(why) = judged(
        &nothing,
        &Plan::default(),
        &json!({"tool_name": "Read", "tool_input": {}}),
    ) else {
        panic!("refused")
    };
    assert!(why.contains("offers nothing to do it with"), "{why}");
}

#[test]
fn every_tool_is_seen_and_only_those_that_act_on_nothing_here_pass() {
    let (env, _) = environment("box", |e| e);
    let policy = Plan::default();
    let tool = |name: &str| json!({"tool_name": name, "tool_input": {"x": 1}});
    assert_eq!(judged(&env, &policy, &tool("TodoWrite")), Verdict::Pass);
    assert_eq!(
        judged(&env, &policy, &tool("mcp__env_box__fs_read")),
        Verdict::Pass,
        "the tools of the MCP servers pass"
    );
    let Verdict::Deny(why) = judged(&env, &policy, &tool("NewToolAddedLater")) else {
        panic!("a tool nobody listed is refused")
    };
    assert!(why.contains("not a tool that can be run there"), "{why}");
    let Verdict::Deny(why) = judged(&env, &policy, &json!({"tool_input": {}})) else {
        panic!("refused")
    };
    assert!(why.contains("names no tool"), "{why}");
}

#[test]
fn the_policy_a_missing_capability_and_a_tool_not_described_refuse_before_anything_is_prepared() {
    let (env, _) = environment("box", |e| e);
    let never =
        &mut |_: ShellFamily, _: &str| -> Result<String, String> { panic!("nothing is prepared") };
    let hook = StandInVendor.tool_hook();
    let mut refused = |env: &Env, policy: &dyn CallPolicy, payload: &Value| match evaluate(
        &hook,
        &Scope::new(env.name(), &env.info()).session(Some("s")),
        policy,
        payload,
        never,
    ) {
        Verdict::Deny(why) => why,
        other => panic!("not refused: {other:?}"),
    };
    let planning = Plan::default();
    planning.chosen.store(true, Ordering::SeqCst);
    assert!(
        refused(&env, &planning, &bash("ls")).contains("plan mode"),
        "the person chose plan"
    );
    // The agent's own word for its mode reaches the policy, which can only be stricter for it.
    let mut says_plan = bash("ls");
    says_plan["permission_mode"] = json!("plan");
    assert!(refused(&env, &Plan::default(), &says_plan).contains("plan mode"));
    let seen = Recorder::refusing(&["never-matches"]);
    let mut says_bypass = bash("ls");
    says_bypass["permission_mode"] = json!("bypassPermissions");
    assert!(matches!(
        judged(&env, &*seen, &says_bypass),
        Verdict::Rewrite(_)
    ));
    assert_eq!(
        seen.seen(),
        ["shell ls [s bypass]"],
        "the policy is told the mode in the harness-neutral word"
    );
    let (shelf, _) = environment("shelf", |e| e.without_exec());
    let why = refused(&shelf, &Plan::default(), &bash("ls"));
    assert!(why.contains("no capability exec"), "{why}");
    let why = refused(
        &env,
        &Plan::default(),
        &json!({"tool_name": "LSP", "tool_input": {}}),
    );
    assert!(why.contains("not a tool that can be run there"), "{why}");
    let why = refused(&env, &Plan::default(), &json!({"tool_name": "Bash"}));
    assert!(why.contains("no input"), "{why}");
}

#[test]
fn a_path_the_forwarder_cannot_be_quoted_for_is_not_made_into_a_hook() {
    assert!(quotable("C:/Program Files/host.exe"));
    for bad in [
        "a\"b",
        "a$b",
        "a`b",
        "a\\b",
        "a!b",
        "a%b",
        "a\nb",
        "a\u{2018}b",
    ] {
        assert!(!quotable(bad), "{bad:?}");
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// The channel

fn opened(env: Arc<Env>, policy: Arc<dyn CallPolicy>) -> (Interception, PathBuf) {
    let interception = Interception::open(
        env,
        Arc::new(StandInVendor),
        Forwarder::new("host"),
        policy,
        &[],
    )
    .expect("the channel opens");
    interception
        .plugin_for("1", "/w")
        .expect("the plugin is written");
    let channel = interception.channel_of("1").expect("a channel");
    (interception, channel)
}

fn box_with(limits: Limits) -> (Arc<Env>, Arc<coqui_acp_env::testing::MemoryEnvironment>) {
    let (env, memory) = environment("box", |e| e);
    (
        Arc::new(Env::new("box", Arc::clone(env.provider())).with_limits(limits)),
        memory,
    )
}

/// Runs the forwarder of `kind` on `stdin`: its status, what it printed and what it said on standard error.
fn forwarded(kind: &str, channel: &Path, id: Option<&str>, stdin: &[u8]) -> (u8, Vec<u8>, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = forward("host", kind, channel, id, stdin, &mut out, &mut err);
    (status, out, String::from_utf8_lossy(&err).into_owned())
}

/// The id a rewritten command runs, read from the forwarder's answer.
fn prepared(answered: &[u8]) -> String {
    let answered: Value = serde_json::from_slice(answered).expect("JSON");
    let command = answered["hookSpecificOutput"]["updatedInput"]["command"]
        .as_str()
        .expect("a command");
    let after = command.split("env-exec ").nth(1).expect("env-exec");
    after.split(';').next().expect("an id").trim().to_owned()
}

fn spawned(memory: &coqui_acp_env::testing::MemoryEnvironment, marker: &str) -> usize {
    memory
        .log()
        .iter()
        .filter(|line| line.starts_with("spawn") && line.contains(marker))
        .count()
}

#[test]
fn a_call_goes_through_the_channel_and_its_command_runs_in_the_environment_once_with_its_output_and_status()
 {
    let (env, memory) = box_with(Limits::default());
    let (interception, channel) = opened(env, Arc::new(Plan::default()));
    let (status, out, err) = forwarded(
        KIND_TOOL,
        &channel,
        None,
        bash("echo hello there").to_string().as_bytes(),
    );
    assert_eq!(status, 0, "{err}");
    let id = prepared(&out);
    assert_eq!(
        spawned(&memory, "hello"),
        0,
        "nothing runs until the agent runs it"
    );
    let (status, out, err) = forwarded(KIND_EXEC, &channel, Some(&id), b"");
    assert_eq!(
        (status, out.as_slice()),
        (0, &b"hello there\n"[..]),
        "{err}"
    );
    assert!(
        memory
            .log()
            .iter()
            .any(|line| line == "spawn bash -c echo hello there"),
        "{:?}",
        memory.log()
    );
    // A command runs once: the id is spent.
    let (status, out, err) = forwarded(KIND_EXEC, &channel, Some(&id), b"");
    assert_eq!((status, out.is_empty()), (126, true));
    assert!(err.contains("nothing ran on this computer"), "{err}");
    assert_eq!(spawned(&memory, "hello"), 1);
    // The command's own status is the forwarder's.
    let (_, out, _) = forwarded(
        KIND_TOOL,
        &channel,
        None,
        bash("exit 3").to_string().as_bytes(),
    );
    let (status, _, _) = forwarded(KIND_EXEC, &channel, Some(&prepared(&out)), b"");
    assert_eq!(status, 3);
    drop(interception);
}

#[test]
fn every_failure_of_the_channel_refuses_the_call_and_nothing_runs() {
    let (env, memory) = box_with(Limits::default().message_bytes(400));
    let (interception, channel) = opened(env, Arc::new(Plan::default()));
    let marker = "echo MARK";
    let big = bash(&format!("{marker} {}", "x".repeat(800)));
    let (status, out, err) = forwarded(KIND_TOOL, &channel, None, big.to_string().as_bytes());
    assert_eq!((status, out.is_empty()), (2, true));
    assert!(err.contains("message limit"), "{err}");
    let (status, _, err) = forwarded(KIND_TOOL, &channel, None, b"not json");
    assert_eq!(status, 2, "{err}");
    // A wrong secret: the host answers nothing.
    let held: Value =
        serde_json::from_slice(&std::fs::read(&channel).expect("read")).expect("JSON");
    let dir = channel.parent().expect("a folder");
    let wrong = dir.join("wrong.json");
    let mut changed = held.clone();
    changed["secret"] = json!("00000000000000000000000000000000");
    std::fs::write(&wrong, changed.to_string()).expect("written");
    let (status, out, err) =
        forwarded(KIND_TOOL, &wrong, None, bash(marker).to_string().as_bytes());
    assert_eq!((status, out.is_empty()), (2, true), "{err}");
    // A host that is gone.
    let gone = TcpListener::bind("127.0.0.1:0").expect("a port");
    let addr = gone.local_addr().expect("an address");
    drop(gone);
    let dead = dir.join("dead.json");
    let mut changed = held.clone();
    changed["addr"] = json!(addr.to_string());
    std::fs::write(&dead, changed.to_string()).expect("written");
    let (status, _, err) = forwarded(KIND_TOOL, &dead, None, bash(marker).to_string().as_bytes());
    assert_eq!(status, 2, "{err}");
    let (status, _, err) = forwarded(KIND_EXEC, &dead, Some("anything"), b"");
    assert_eq!(status, 126, "{err}");
    // No channel at all, and an address that is not loopback.
    let (status, _, _) = forwarded(KIND_TOOL, &dir.join("none.json"), None, b"{}");
    assert_eq!(status, 2);
    let far = dir.join("far.json");
    let mut changed = held;
    changed["addr"] = json!("192.0.2.1:9");
    std::fs::write(&far, changed.to_string()).expect("written");
    let (status, _, err) = forwarded(KIND_TOOL, &far, None, bash(marker).to_string().as_bytes());
    assert_eq!(status, 2, "{err}");
    // An id no hook prepared.
    let (status, _, err) = forwarded(KIND_EXEC, &channel, Some("feedface"), b"");
    assert_eq!(status, 126);
    assert!(
        err.contains("only a command its hook rewrote runs"),
        "{err}"
    );
    assert_eq!(spawned(&memory, "MARK"), 0, "nothing ran anywhere");
    drop(interception);
}

#[test]
fn a_command_prepared_before_the_session_went_to_plan_mode_or_closed_does_not_run() {
    let (env, memory) = box_with(Limits::default());
    let policy = Arc::new(Plan::default());
    let (interception, channel) = opened(env, Arc::clone(&policy) as Arc<_>);
    interception.answered("1", Some("s1"));
    let (status, out, err) = forwarded(
        KIND_TOOL,
        &channel,
        None,
        bash("echo PLAN").to_string().as_bytes(),
    );
    assert_eq!(status, 0, "{err}");
    let id = prepared(&out);
    policy.chosen.store(true, Ordering::SeqCst);
    let (status, _, err) = forwarded(KIND_EXEC, &channel, Some(&id), b"");
    assert_eq!(status, 126);
    assert!(err.contains("plan mode"), "{err}");
    policy.chosen.store(false, Ordering::SeqCst);
    let (_, out, _) = forwarded(
        KIND_TOOL,
        &channel,
        None,
        bash("echo PLAN").to_string().as_bytes(),
    );
    let id = prepared(&out);
    interception.closed("s1");
    let (status, _, _) = forwarded(KIND_EXEC, &channel, Some(&id), b"");
    assert_eq!(status, 126, "a closed session's commands are gone");
    let (status, _, _) = forwarded(
        KIND_TOOL,
        &channel,
        None,
        bash("echo PLAN").to_string().as_bytes(),
    );
    assert_eq!(status, 2, "and so is its secret");
    assert_eq!(spawned(&memory, "PLAN"), 0);
}

#[test]
fn the_forwarder_has_one_budget_in_all_so_a_host_that_trickles_cannot_hold_it_past_the_hooks_timeout()
 {
    let (env, _) = box_with(Limits::default());
    let (interception, channel) = opened(env, Arc::new(Plan::default()));
    // A stand-in that took the port: it reads the request and answers a byte at a time, never ending the line.
    let fake = TcpListener::bind("127.0.0.1:0").expect("a port");
    let addr = fake.local_addr().expect("an address");
    let trickle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = fake.accept() {
            let mut line = [0_u8; 4096];
            let _ = stream.read(&mut line);
            for _ in 0..40 {
                if stream.write_all(b" ").is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
    let mut held: Value =
        serde_json::from_slice(&std::fs::read(&channel).expect("read")).expect("JSON");
    held["addr"] = json!(addr.to_string());
    held["seconds"] = json!(1);
    let slow = channel.parent().expect("a folder").join("slow.json");
    std::fs::write(&slow, held.to_string()).expect("written");
    let begun = Instant::now();
    let (status, out, _) = forwarded(KIND_TOOL, &slow, None, bash("ls").to_string().as_bytes());
    let took = begun.elapsed();
    assert_eq!((status, out.is_empty()), (2, true));
    assert!(
        took < Duration::from_millis(2500),
        "one budget of a second, not one per read: {took:?}"
    );
    let _ = trickle.join();
    drop(interception);
}

#[test]
fn the_channel_handles_a_bounded_number_of_requests_and_drops_an_idle_connection_before_its_secret_is_checked()
 {
    let (env, _) = box_with(Limits::default().hook_handlers(2).hook_read_ms(300));
    let (interception, channel) = opened(env, Arc::new(Plan::default()));
    let held: Value =
        serde_json::from_slice(&std::fs::read(&channel).expect("read")).expect("JSON");
    let addr: std::net::SocketAddr = held["addr"]
        .as_str()
        .expect("an address")
        .parse()
        .expect("parses");
    // Two connections that send nothing take every handler.
    let idle: Vec<std::net::TcpStream> = (0..2)
        .map(|_| std::net::TcpStream::connect(addr).expect("connects"))
        .collect();
    std::thread::sleep(Duration::from_millis(100));
    let (status, _, _) = forwarded(KIND_TOOL, &channel, None, bash("ls").to_string().as_bytes());
    assert_eq!(status, 2, "past the bound a call is refused, never run");
    // They are dropped once hook_read_ms passes, and a call is heard again.
    std::thread::sleep(Duration::from_millis(500));
    let (status, _, err) = forwarded(KIND_TOOL, &channel, None, bash("ls").to_string().as_bytes());
    assert_eq!(status, 0, "{err}");
    drop(idle);
    drop(interception);
}

#[test]
fn a_prepared_command_runs_only_within_prepared_seconds_and_only_the_latest_max_prepared_wait() {
    let (env, memory) = box_with(Limits::default().prepared_seconds(1).max_prepared(2));
    let (interception, channel) = opened(env, Arc::new(Plan::default()));
    let prepare = |command: &str| {
        let (status, out, err) = forwarded(
            KIND_TOOL,
            &channel,
            None,
            bash(command).to_string().as_bytes(),
        );
        assert_eq!(status, 0, "{err}");
        prepared(&out)
    };
    let late = prepare("echo LATE");
    std::thread::sleep(Duration::from_millis(1300));
    let (status, _, err) = forwarded(KIND_EXEC, &channel, Some(&late), b"");
    assert_eq!(status, 126);
    assert!(err.contains("prepared_seconds"), "{err}");
    let first = prepare("echo FIRST");
    let second = prepare("exit 4");
    let third = prepare("exit 5");
    let (status, _, _) = forwarded(KIND_EXEC, &channel, Some(&first), b"");
    assert_eq!(
        status, 126,
        "the oldest of three, past max_prepared = 2, waits no more"
    );
    for (id, code) in [(second, 4), (third, 5)] {
        let (status, _, err) = forwarded(KIND_EXEC, &channel, Some(&id), b"");
        assert_eq!(status, code, "{err}");
    }
    assert_eq!(spawned(&memory, "LATE"), 0);
    drop(interception);
}

/// What the host's own code computes, written out again here so a stand-in that took the port can forge with the wrong key.
fn mac(secret: &str, parts: &[&str]) -> String {
    let mut key = [0_u8; 64];
    key[..secret.len()].copy_from_slice(secret.as_bytes());
    let mut inner = Sha256::new();
    inner.update(key.map(|byte| byte ^ 0x36));
    for part in parts {
        inner.update((part.len() as u64).to_be_bytes());
        inner.update(part.as_bytes());
    }
    let mut outer = Sha256::new();
    outer.update(key.map(|byte| byte ^ 0x5c));
    outer.update(inner.finalize());
    data_encoding::HEXLOWER.encode(&outer.finalize())
}

fn key_of(secret: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"coqui-acp-env channel key\0");
    digest.update(secret.as_bytes());
    data_encoding::HEXLOWER.encode(&digest.finalize()[..16])
}

#[test]
fn the_secret_never_crosses_the_channel_and_an_answer_not_signed_by_the_host_refuses_the_call() {
    let (env, _) = box_with(Limits::default());
    let (interception, channel) = opened(env, Arc::new(Plan::default()));
    let mut held: Value =
        serde_json::from_slice(&std::fs::read(&channel).expect("read")).expect("JSON");
    let secret = held["secret"].as_str().expect("a secret").to_owned();
    // A process that took the port answers with the request's nonce: unsigned, then signed with another key.
    let impostor = TcpListener::bind("127.0.0.1:0").expect("a port");
    held["addr"] = json!(impostor.local_addr().expect("an address").to_string());
    let taken = channel.parent().expect("a folder").join("taken.json");
    std::fs::write(&taken, held.to_string()).expect("written");
    let allow = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "allow"}}).to_string();
    let answers = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for forged in [None, Some("another secret")] {
            let (mut stream, _) = impostor.accept().expect("a connection");
            let mut line = Vec::new();
            let mut byte = [0_u8; 1];
            while stream.read(&mut byte).is_ok_and(|n| n == 1) && byte[0] != b'\n' {
                line.push(byte[0]);
            }
            let request: Value = serde_json::from_slice(&line).expect("a request");
            let nonce = request["nonce"].as_str().expect("a nonce").to_owned();
            let signed = forged.map_or_else(
                || "00".repeat(32),
                |other| mac(other, &["answer", &key_of(other), &nonce, "output", &allow]),
            );
            let answer = json!({"nonce": nonce, "output": allow, "mac": signed});
            let _ = stream.write_all(format!("{answer}\n").as_bytes());
            seen.push(String::from_utf8(line).expect("text"));
        }
        seen
    });
    for _ in 0..2 {
        let (status, out, err) =
            forwarded(KIND_TOOL, &taken, None, bash("ls").to_string().as_bytes());
        assert_eq!((status, out.is_empty()), (2, true), "{err}");
        assert!(err.contains("not signed by the host"), "{err}");
    }
    for request in answers.join().expect("the impostor") {
        assert!(!request.contains(&secret), "the secret was sent: {request}");
        assert!(request.contains("\"mac\""), "{request}");
    }
    // The host itself is still heard, its answers signed.
    let (status, _, err) = forwarded(KIND_TOOL, &channel, None, bash("ls").to_string().as_bytes());
    assert_eq!(status, 0, "{err}");
    drop(interception);
}

// ---------------------------------------------------------------------------------------------------------------------------------
// The link

fn own_tools_link(
    env: Arc<Env>,
    run: Option<Arc<Env>>,
    limits_seconds: Option<u64>,
) -> Result<Option<Arc<Link>>, String> {
    let env = limits_seconds.map_or(env.clone(), |seconds| {
        Arc::new(
            Env::new(env.name(), Arc::clone(env.provider()))
                .with_limits(Limits::default().hook_seconds(seconds)),
        )
    });
    let mut builder = Link::builder().serve(env).agent(AgentTools::Own {
        harness: "stand-in".to_owned(),
        vendor: Some(Arc::new(StandInVendor)),
        forwarder: Some(Forwarder::new("host")),
    });
    if let Some(run) = run {
        builder = builder.run(run);
    }
    builder.build()
}

fn said(link: &Arc<Link>, message: &Value) -> Said {
    link.client_said(message.to_string().into_bytes())
}

#[test]
fn a_session_request_carries_the_hook_plugin_and_one_that_cannot_have_it_is_refused() {
    let (env, _) = environment("box", |e| e);
    let link = own_tools_link(env, None, None)
        .expect("built")
        .expect("a link");
    assert!(link.gives_plugins());
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "session/new", "params": {"cwd": "/w", "mcpServers": [], "_meta": {"standIn": {"plugins": [{"type": "local", "path": "/theirs"}]}, "other": 1}}});
    let Said::On(sent) = said(&link, &request) else {
        panic!("it goes on")
    };
    let sent: Value = serde_json::from_slice(&sent).expect("JSON");
    let plugins = sent["params"]["_meta"]["standIn"]["plugins"]
        .as_array()
        .expect("plugins");
    assert_eq!(
        plugins.len(),
        2,
        "the client's own plugin stays beside the host's, unless the connection has no profile"
    );
    let path = plugins[1]["path"].as_str().expect("a path");
    assert!(
        Path::new(path).join("hooks/hooks.json").is_file(),
        "the plugin's files are written: {path}"
    );
    let hooks = std::fs::read_to_string(Path::new(path).join("hooks/hooks.json")).expect("hooks");
    assert!(
        hooks.contains("env-tool") && hooks.contains("env-start"),
        "{hooks}"
    );
    assert_eq!(sent["params"]["_meta"]["other"], 1);
    // Told once its tools are taken over, the first prompt says where its commands run.
    assert!(
        link.briefing()
            .contains("the agent's own tools are turned here"),
        "{}",
        link.briefing()
    );
    // A client's `_meta` holding a value where the host's plugin goes cannot have the hook, so the request is refused.
    let blocked = json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"_meta": {"standIn": "no"}}});
    let Said::Answered(refused) = said(&link, &blocked) else {
        panic!("refused")
    };
    let refused: Value = serde_json::from_slice(&refused).expect("JSON");
    assert_eq!(refused["id"], 2);
    assert!(
        refused["error"]["message"]
            .as_str()
            .expect("why")
            .contains("cannot be given"),
        "{refused}"
    );
    // A connection with no profile has no plugin but the host's.
    link.plugins_are_hosts();
    let Said::On(sent) = said(
        &link,
        &json!({"jsonrpc": "2.0", "id": 3, "method": "session/new", "params": {"_meta": {"standIn": {"plugins": [{"type": "local", "path": "/theirs"}]}}}}),
    ) else {
        panic!("it goes on")
    };
    let sent: Value = serde_json::from_slice(&sent).expect("JSON");
    assert_eq!(
        sent["params"]["_meta"]["standIn"]["plugins"]
            .as_array()
            .expect("plugins")
            .len(),
        1,
        "the client's plugin is taken out"
    );
}

#[test]
fn an_agent_that_cannot_be_taken_over_is_refused_and_one_that_acts_where_the_tools_are_served_needs_no_take_over()
 {
    let (env, _) = environment("box", |e| e);
    let (local, _) = environment("here", |e| e.local());
    // No way to take it over.
    let why = Link::builder()
        .serve(Arc::clone(&env))
        .agent(AgentTools::Own {
            harness: "mute".to_owned(),
            vendor: None,
            forwarder: None,
        })
        .build()
        .expect_err("refused");
    assert!(
        why.contains("mute does its own file and shell work") && why.contains("environment box"),
        "{why}"
    );
    // It runs in one environment and is served from another.
    let (other, _) = environment("other", |e| e);
    let why = own_tools_link(Arc::clone(&env), Some(other), None).expect_err("refused");
    assert!(
        why.contains("runs in environment other") && why.contains("served from environment box"),
        "{why}"
    );
    // It runs in the environment its tools are served from, or that environment is this computer: nothing to take over.
    let link = own_tools_link(Arc::clone(&env), Some(Arc::clone(&env)), None)
        .expect("built")
        .expect("a link");
    assert!(!link.gives_plugins());
    let link = own_tools_link(local, None, None)
        .expect("built")
        .expect("a link");
    assert!(!link.gives_plugins());
}

/// What the agent answers `initialize` with, for a link the client asked `initialize` of.
fn initialized(link: &Arc<Link>, info: &Value) {
    let _ = said(
        link,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1}}),
    );
    link.agent_said(
        json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1, "agentInfo": info}})
            .to_string()
            .as_bytes(),
    );
}

fn session_request() -> Value {
    json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": "/w", "mcpServers": []}})
}

fn call_update(
    kind: &str,
    id: &str,
    tool: Option<&str>,
    command: Option<&str>,
    status: &str,
) -> Value {
    let mut update = json!({"sessionUpdate": kind, "toolCallId": id, "status": status});
    if let Some(tool) = tool {
        update["_meta"] = json!({"standIn": {"toolName": tool}});
    }
    if let Some(command) = command {
        update["rawInput"] = json!({"command": command});
    }
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s9", "update": update}})
}

/// A link on the stand-in agent's tools whose session `s9` is open, and the channel of its plugin.
fn open_link() -> (Arc<Link>, PathBuf) {
    let (env, _) = environment("box", |e| e);
    let link = own_tools_link(env, None, None)
        .expect("built")
        .expect("a link");
    let _ = said(&link, &session_request());
    link.agent_said(
        json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s9"}})
            .to_string()
            .as_bytes(),
    );
    let channel = link
        .interception()
        .and_then(|interception| interception.channel_of("session:s9:2"))
        .expect("a channel");
    (link, channel)
}

#[test]
fn a_call_the_agent_finished_that_the_hook_did_not_prepare_cancels_the_turn() {
    let (link, channel) = open_link();
    let agent = |message: Value| {
        assert!(
            !link.agent_said(message.to_string().as_bytes()),
            "an update goes on to the client"
        );
    };
    let cancelled = || {
        link.next_answer()
            .map(|bytes| serde_json::from_slice::<Value>(&bytes).expect("JSON"))
    };
    // A command the hook prepared goes through, announced first with the agent's own text and done after.
    let (status, _, err) = forwarded(
        KIND_TOOL,
        &channel,
        None,
        bash("ls /work").to_string().as_bytes(),
    );
    assert_eq!(status, 0, "{err}");
    agent(call_update(
        "tool_call",
        "c1",
        Some("Bash"),
        Some("ls /work"),
        "pending",
    ));
    agent(call_update(
        "tool_call_update",
        "c1",
        None,
        None,
        "completed",
    ));
    assert_eq!(cancelled(), None, "prepared by the hook");
    // A call whose hook refused it ends failed, and a tool that acts on nothing here, or the host's own, ends as it should.
    agent(call_update(
        "tool_call",
        "c2",
        Some("Read"),
        None,
        "pending",
    ));
    agent(call_update("tool_call_update", "c2", None, None, "failed"));
    for (id, tool) in [("c3", "TodoWrite"), ("c4", "mcp__env_box__fs_read")] {
        agent(call_update("tool_call", id, Some(tool), None, "pending"));
        agent(call_update("tool_call_update", id, None, None, "completed"));
    }
    // A call that names no tool cannot be told, and one that was never announced is not this one's.
    agent(call_update("tool_call", "c8", None, None, "pending"));
    agent(call_update(
        "tool_call_update",
        "c8",
        None,
        None,
        "completed",
    ));
    agent(call_update(
        "tool_call_update",
        "c9",
        None,
        None,
        "completed",
    ));
    assert_eq!(cancelled(), None);
    // A command no hook prepared that ran, a file tool that ran, and a tool nobody described that ran.
    for (id, tool, command) in [
        ("c5", "Bash", Some("rm -rf /work")),
        ("c6", "Read", None),
        ("c7", "SomeToolOfTomorrow", None),
        ("c10", "Monitor", Some("tail -f /var/log/x")),
    ] {
        agent(call_update("tool_call", id, Some(tool), command, "pending"));
        agent(call_update("tool_call_update", id, None, None, "completed"));
        let cancel = cancelled().unwrap_or_else(|| panic!("{tool} cancels the turn"));
        assert_eq!(cancel["method"], "session/cancel", "{tool}");
        assert_eq!(cancel["params"]["sessionId"], "s9");
    }
    assert_eq!(cancelled(), None);
    // A session that ended keeps nothing: what its hook prepared is not what a later call is judged by.
    link.client_said(
        json!({"jsonrpc": "2.0", "method": "session/close", "params": {"sessionId": "s9"}})
            .to_string()
            .into_bytes(),
    );
    agent(call_update(
        "tool_call",
        "c11",
        Some("Bash"),
        Some("ls /work"),
        "pending",
    ));
    agent(call_update(
        "tool_call_update",
        "c11",
        None,
        None,
        "completed",
    ));
    assert!(cancelled().is_some(), "its prepared commands ended with it");
}

#[test]
fn the_hosts_notes_end_the_briefing_the_first_prompt_of_a_session_gets() {
    let (env, _) = environment("box", |e| e);
    let link = Link::builder()
        .serve(env)
        .agent(AgentTools::Own {
            harness: "stand-in".to_owned(),
            vendor: Some(Arc::new(StandInVendor)),
            forwarder: Some(Forwarder::new("host")),
        })
        .note("MCP servers that start by a command (git) start on this computer and act here.")
        .build()
        .expect("built")
        .expect("a link");
    let shared = link.briefing();
    assert!(
        shared.starts_with("Environments available in this session:\n")
            && shared.contains("the agent's own tools are turned here"),
        "the briefing keeps the shared words: {shared}"
    );
    assert!(
        shared.ends_with("act here.\n"),
        "the note ends it, a line of its own: {shared}"
    );
    link.note("A second line.\n");
    link.note("A second line.\n");
    link.note("MCP servers that start by a command (git) start on this computer and act here.");
    let text = link.briefing();
    assert_eq!(text.matches("A second line.").count(), 1, "{text}");
    assert_eq!(
        text.matches("(git)").count(),
        1,
        "a line is not added twice: {text}"
    );
    // The first prompt of a session carries it, once.
    let _ = said(&link, &session_request());
    link.agent_said(
        json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s9"}})
            .to_string()
            .as_bytes(),
    );
    let prompt = json!({"jsonrpc": "2.0", "id": 5, "method": "session/prompt", "params": {"sessionId": "s9", "prompt": [{"type": "text", "text": "hi"}]}});
    assert_eq!(said(&link, &prompt), Said::Held);
    let channel = link
        .interception()
        .and_then(|interception| interception.channel_of("session:s9:2"))
        .expect("a channel");
    let (status, _, err) = forwarded(KIND_START, &channel, None, b"{}");
    assert_eq!(status, 0, "{err}");
    let Some(Said::On(sent)) = link.release() else {
        panic!("it goes on")
    };
    let sent: Value = serde_json::from_slice(&sent).expect("JSON");
    let first = sent["params"]["prompt"][0]["text"]
        .as_str()
        .expect("a brief");
    assert!(
        first.contains("A second line.") && first.contains("(git)"),
        "{first}"
    );
    assert_eq!(sent["params"]["prompt"][1]["text"], "hi");
}

#[test]
fn an_agent_older_than_the_hooks_failure_handling_is_not_started_and_one_that_says_nothing_is() {
    for (title, refused) in [
        (Some("Stand 2.1.200"), true),
        (Some("Stand 2.1.294"), true),
        (Some("Stand 2.1.295"), false),
        (Some("Stand v2.1.326"), false),
        (Some("Stand 3.0.0"), false),
        (Some("Stand 2.1"), true),
        (Some("Stand"), false),
        (None, false),
    ] {
        let (env, _) = environment("box", |e| e);
        let link = own_tools_link(env, None, None)
            .expect("built")
            .expect("a link");
        let info = title.map_or(
            json!({"name": "stand-in"}),
            |title| json!({"name": "stand-in", "title": title}),
        );
        initialized(&link, &info);
        match (said(&link, &session_request()), refused) {
            (Said::Answered(answer), true) => {
                let answer: Value = serde_json::from_slice(&answer).expect("JSON");
                let why = answer["error"]["message"].as_str().expect("why");
                assert!(
                    why.contains("2.1.295") && why.contains("environment box"),
                    "{title:?}: {why}"
                );
            }
            (Said::On(_), false) => {}
            (other, _) => panic!("{title:?}: {other:?}"),
        }
    }
}

#[test]
fn an_agent_that_does_its_own_work_and_was_started_as_a_program_is_refused_where_it_cannot_be_turned()
 {
    for (name, refused) in [("stand-in", true), ("an-agent-that-only-talks", false)] {
        // No agent is named: the connection runs a program, so the host cannot say which it is until it answers.
        let (env, _) = environment("box", |e| e);
        let link = Link::builder()
            .serve(env)
            .own_work(|name| (name == "stand-in").then(|| "Stand-in".to_owned()))
            .build()
            .expect("built")
            .expect("a link");
        assert!(!link.gives_plugins());
        initialized(&link, &json!({"name": name}));
        match (said(&link, &session_request()), refused) {
            (Said::Answered(answer), true) => {
                let answer: Value = serde_json::from_slice(&answer).expect("JSON");
                let why = answer["error"]["message"].as_str().expect("why");
                assert!(
                    why.contains("Stand-in") && why.contains("environment box"),
                    "{why}"
                );
            }
            (Said::On(_), false) => {}
            (other, _) => panic!("{name}: {other:?}"),
        }
    }
    // Where the tools are served from this computer or the agent runs in their environment, nothing needs turning.
    let (here, _) = environment("here", |e| e.local());
    let link = Link::builder()
        .serve(here)
        .own_work(|_| Some("Stand-in".to_owned()))
        .build()
        .expect("built")
        .expect("a link");
    initialized(&link, &json!({"name": "stand-in"}));
    assert!(matches!(said(&link, &session_request()), Said::On(_)));
    let (env, _) = environment("box", |e| e);
    let link = Link::builder()
        .serve(Arc::clone(&env))
        .run(env)
        .own_work(|_| Some("Stand-in".to_owned()))
        .build()
        .expect("built")
        .expect("a link");
    initialized(&link, &json!({"name": "stand-in"}));
    assert!(matches!(said(&link, &session_request()), Said::On(_)));
}

#[test]
fn a_prompt_waits_for_the_hook_to_report_it_is_in_force_and_is_refused_when_it_does_not() {
    let open = |id: u64| {
        let (env, _) = environment("box", |e| e);
        let link = own_tools_link(env, None, Some(1))
            .expect("built")
            .expect("a link");
        let request = json!({"jsonrpc": "2.0", "id": id, "method": "session/new", "params": {"cwd": "/w", "mcpServers": []}});
        assert!(matches!(said(&link, &request), Said::On(_)));
        let channel = link
            .interception()
            .and_then(|interception| interception.channel_of(&id.to_string()))
            .expect("a channel");
        link.agent_said(
            json!({"jsonrpc": "2.0", "id": id, "result": {"sessionId": "s1"}})
                .to_string()
                .as_bytes(),
        );
        (link, channel)
    };
    let prompt = json!({"jsonrpc": "2.0", "id": 9, "method": "session/prompt", "params": {"sessionId": "s1", "prompt": [{"type": "text", "text": "hi"}]}});
    // The hook reports: the prompt goes on.
    let (link, channel) = open(2);
    assert_eq!(said(&link, &prompt), Said::Held);
    assert!(link.holding());
    assert_eq!(link.release(), None, "it waits");
    let (status, _, err) = forwarded(KIND_START, &channel, None, b"{\"source\": \"startup\"}");
    assert_eq!(status, 0, "{err}");
    let Some(Said::On(sent)) = link.release() else {
        panic!("it goes on")
    };
    assert!(String::from_utf8_lossy(&sent).contains("session/prompt"));
    assert!(
        matches!(said(&link, &prompt), Said::On(_)),
        "the next prompt does not wait"
    );
    // It never reports: the prompt is refused once hook_seconds have passed.
    let (link, _) = open(3);
    assert_eq!(said(&link, &prompt), Said::Held);
    std::thread::sleep(Duration::from_millis(1200));
    let Some(Said::Answered(answer)) = link.release() else {
        panic!("refused")
    };
    let answer: Value = serde_json::from_slice(&answer).expect("JSON");
    assert_eq!(
        (answer["id"].clone(), answer["error"]["code"].clone()),
        (json!(9), json!(-32602))
    );
    assert!(
        answer["error"]["message"]
            .as_str()
            .expect("why")
            .contains("did not report"),
        "{answer}"
    );
}
