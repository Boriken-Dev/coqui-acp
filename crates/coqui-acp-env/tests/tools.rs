//! An environment offered as MCP tools: a tool for each capability it declares and nothing else, every call put to the host's policy
//! first, and every refusal in words an agent can act on.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "tests name what they use from std"
)]

mod common;

use std::sync::Arc;

use agentic_host::environment::State;
use common::{Recorder, environment};
use coqui_acp_api::guatiao::value::types::Map;
use coqui_acp_api::mcp::{ToolCall, ToolResult};
use coqui_acp_env::mcp::{
    Access, ApplyPatchArgs, CapabilityArgs, EditArgs, ExecArgs, FsListArgs, FsReadArgs,
    TerminalCloseArgs, TerminalOpenArgs, TerminalReadArgs, TerminalSendArgs, server_name,
};
use serde_json::json;

fn names(access: &Access) -> Vec<String> {
    access
        .list()
        .tools
        .into_iter()
        .map(|tool| tool.name)
        .collect()
}

fn text(result: &ToolResult) -> (bool, String) {
    (
        result.is_error,
        result.first_text().expect("text").to_owned(),
    )
}

fn read(path: &str) -> FsReadArgs {
    FsReadArgs {
        path: path.to_owned(),
        ..FsReadArgs::default()
    }
}

fn exec(program: &str, args: &[&str]) -> ExecArgs {
    ExecArgs {
        program: program.to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        cwd: None,
    }
}

fn edit(path: &str, old: &str, new: &str, all: bool) -> EditArgs {
    EditArgs {
        path: path.to_owned(),
        old_string: old.to_owned(),
        new_string: new.to_owned(),
        replace_all: all,
    }
}

fn patch(text: &str) -> ApplyPatchArgs {
    ApplyPatchArgs {
        patch: text.to_owned(),
    }
}

fn folder(path: &str) -> FsListArgs {
    FsListArgs {
        path: path.to_owned(),
    }
}

fn sent(id: &str, text: &str) -> TerminalSendArgs {
    TerminalSendArgs {
        id: id.to_owned(),
        text: text.to_owned(),
    }
}

#[test]
fn a_server_has_a_tool_for_each_thing_the_environment_declares_and_none_it_does_not() {
    let (full, _) = environment("box", |e| {
        e.with_capability("screen.capture", "Takes a picture of the screen.", "png")
    });
    let mut all = names(&Access::new(full));
    all.sort();
    assert_eq!(
        all,
        [
            "apply_patch",
            "call_screen_capture",
            "edit",
            "exec",
            "fs_list",
            "fs_read",
            "fs_write",
            "terminal_close",
            "terminal_open",
            "terminal_read",
            "terminal_send"
        ]
    );
    let (read_only, _) = environment("ro", |e| e.read_only().without_exec());
    let mut some = names(&Access::new(read_only));
    some.sort();
    assert_eq!(
        some,
        ["fs_list", "fs_read"],
        "no write, edit, patch, exec or terminal"
    );
    let (down, _) = environment("down", |e| {
        e.in_state(State::Waiting, "approve this host there")
    });
    assert!(
        names(&Access::new(down)).is_empty(),
        "a waiting environment offers no tool"
    );
    assert_eq!(server_name("my env.1"), "env_my_env_1");
}

#[test]
fn files_are_read_listed_edited_and_patched_as_bytes_through_the_environment() {
    let (env, memory) = environment("box", |e| {
        e.with_file("/work/a.txt", b"alpha\n\xffbeta\nalpha\n")
            .with_file("/work/sub/b.txt", b"b")
    });
    let access = Access::new(env);
    let (error, listing) = text(&access.call("fs_list", &folder("/work")));
    assert!(!error, "{listing}");
    assert_eq!(listing, "a.txt 18\nsub/");
    let (_, why) = text(&access.call("edit", &edit("/work/a.txt", "alpha", "ALPHA", false)));
    assert!(
        why.contains("2 times"),
        "an ambiguous edit is refused: {why}"
    );
    let (error, done) = text(&access.call("edit", &edit("/work/a.txt", "alpha", "ALPHA", true)));
    assert!(!error, "{done}");
    assert_eq!(
        memory.file("/work/a.txt").as_deref(),
        Some(&b"ALPHA\n\xffbeta\nALPHA\n"[..]),
        "the bytes it did not change stay"
    );
    let patch = "*** Begin Patch\n*** Update File: /work/sub/b.txt\n-b\n+B\n*** Add File: /work/c.txt\n+new\n*** End Patch";
    let (error, done) = text(&access.call("apply_patch", &self::patch(patch)));
    assert!(!error, "{done}");
    assert_eq!(done, "written /work/sub/b.txt\nwritten /work/c.txt");
    assert_eq!(
        memory.file("/work/sub/b.txt").as_deref(),
        Some(&b"B"[..]),
        "a file with no last line ending keeps none"
    );
    assert_eq!(memory.file("/work/c.txt").as_deref(), Some(&b"new\n"[..]));
    let (error, why) = text(&access.call("fs_read", &read("/work/none")));
    assert!(error && why.contains("not_found"), "{why}");
}

#[test]
fn a_program_runs_to_its_exit_and_one_that_never_ends_is_ended_at_the_limit() {
    let (env, _) = environment("box", |e| e);
    let slow = Arc::new(
        coqui_acp_env::Env::new("slow", Arc::clone(env.provider()))
            .with_limits(coqui_acp_env::Limits::default().exec_seconds(1)),
    );
    let access = Access::new(env);
    let (error, out) = text(&access.call("exec", &exec("echo", &["hi", "there"])));
    assert!(!error, "{out}");
    assert_eq!(out, "exit: 0\nhi there\n");
    let (_, out) = text(&access.call("exec", &exec("fail", &[])));
    assert!(out.starts_with("exit: 3"), "{out}");
    let (error, why) = text(&Access::new(slow).call("exec", &exec("hang", &[])));
    assert!(
        error && why.contains("longer than 1 seconds") && why.contains("environment slow"),
        "{why}"
    );
}

#[test]
fn a_terminal_is_opened_typed_into_read_and_closed() {
    let (env, _) = environment("box", |e| e);
    let access = Access::new(env);
    let (error, id) = text(&access.call("terminal_open", &TerminalOpenArgs::default()));
    assert!(!error, "{id}");
    let (error, said) = text(&access.call("terminal_send", &sent(&id, "echo typed\n")));
    assert!(!error, "{said}");
    let (_, read) = text(&access.call(
        "terminal_read",
        &TerminalReadArgs {
            id: id.clone(),
            wait_ms: Some(100),
        },
    ));
    assert_eq!(read, "typed\n");
    let (_, again) = text(&access.call(
        "terminal_read",
        &TerminalReadArgs {
            id: id.clone(),
            wait_ms: Some(10),
        },
    ));
    assert_eq!(again, "", "a read takes what was written");
    text(&access.call("terminal_close", &TerminalCloseArgs { id: id.clone() }));
    let (error, why) = text(&access.call("terminal_send", &sent(&id, "x")));
    assert!(error && why.contains("no such terminal"), "{why}");
}

#[test]
fn a_capability_of_the_environments_own_is_a_tool_and_a_missing_tool_is_named() {
    let (env, memory) = environment("box", |e| {
        e.with_capability("screen.capture", "Takes a picture.", "png-bytes")
    });
    let access = Access::new(env);
    let (error, out) = text(&access.call("call_screen_capture", &monitor_one()));
    assert!(!error, "{out}");
    assert_eq!(out, "png-bytes");
    assert!(
        memory
            .log()
            .iter()
            .any(|line| line == r#"call screen.capture {"monitor":1}"#),
        "{:?}",
        memory.log()
    );
    let (error, why) = text(&access.call("call_snapshots", &CapabilityArgs::default()));
    assert!(error && why.contains("no capability snapshots"), "{why}");
    let (error, why) = text(&access.call("nonesuch", &CapabilityArgs::default()));
    assert!(error && why.contains("no tool nonesuch"), "{why}");
}

#[test]
fn a_program_is_judged_with_its_arguments_and_the_script_a_shell_was_given() {
    let (env, memory) = environment("box", |e| e);
    let policy = Recorder::refusing(&["rm -rf"]);
    let access = Access::with_policy(env, Arc::clone(&policy) as Arc<_>);
    let (error, why) = text(&access.call(
        "exec",
        &ExecArgs {
            cwd: Some("/work".to_owned()),
            ..exec("sh", &["-c", "echo hi && rm -rf build"])
        },
    ));
    assert!(
        error && why.contains("refuses run sh -c echo hi && rm -rf build"),
        "{why}"
    );
    let (error, _) = text(&access.call("exec", &exec("echo", &["fine"])));
    assert!(!error);
    // What is typed into a terminal is a command too.
    let (_, id) = text(&access.call("terminal_open", &TerminalOpenArgs::default()));
    let (error, why) = text(&access.call("terminal_send", &sent(&id, "rm -rf x\n")));
    assert!(error && why.contains("refuses shell rm -rf x"), "{why}");
    // What comes off the wire is read into the tool's struct, and the member that does not fit is named.
    let wrong: ToolCall = serde_json::from_value(
        json!({"name": "exec", "arguments": {"program": "echo", "args": [1]}}),
    )
    .expect("a call");
    let (error, why) = text(&access.answer(&wrong));
    assert!(
        error && why.contains("the arguments of exec") && why.contains("args"),
        "{why}"
    );
    let missing: ToolCall = serde_json::from_value(json!({"name": "fs_read"})).expect("a call");
    let (error, why) = text(&access.answer(&missing));
    assert!(error && why.contains("path"), "{why}");
    assert_eq!(
        policy.seen()[0],
        "run sh -c echo hi && rm -rf build [script echo hi && rm -rf build] in /work [-]"
    );
    assert!(!memory.log().iter().any(|line| line.contains("rm -rf")));
}

#[test]
fn every_call_is_put_to_the_hosts_policy_with_the_session_the_bearer_was_given_to() {
    let (env, memory) = environment("box", |e| {
        e.with_file("/work/secret.txt", b"s")
            .with_file("/work/ok.txt", b"fine")
    });
    let policy = Recorder::refusing(&["secret", "rm"]);
    let access = Access::with_policy(env, Arc::clone(&policy) as Arc<_>);
    access.opened("s7");
    let (error, why) = text(&access.call("fs_read", &read("/work/secret.txt")));
    assert!(
        error && why == "the policy refuses read /work/secret.txt",
        "{why}"
    );
    let (error, _) = text(&access.call("edit", &edit("/work/secret.txt", "s", "t", false)));
    assert!(error);
    assert_eq!(memory.file("/work/secret.txt").as_deref(), Some(&b"s"[..]));
    let (error, why) = text(&access.call(
        "exec",
        &ExecArgs {
            cwd: Some("/work".to_owned()),
            ..exec("rm", &[])
        },
    ));
    assert!(error && why.contains("refuses run rm"), "{why}");
    let patch = "*** Begin Patch\n*** Add File: /work/secret-new.txt\n+x\n*** End Patch";
    let (error, _) = text(&access.call("apply_patch", &self::patch(patch)));
    assert!(
        error,
        "a patch naming a place the policy refuses writes nothing"
    );
    assert!(memory.file("/work/secret-new.txt").is_none());
    text(&access.call("fs_read", &read("/work/ok.txt")));
    text(&access.call("fs_list", &folder("/work")));
    let seen = policy.seen();
    assert_eq!(seen[0], "read /work/secret.txt [s7]");
    assert!(
        seen.contains(&"run rm in /work [s7]".to_owned()),
        "{seen:?}"
    );
    assert!(seen.contains(&"list /work [s7]".to_owned()), "{seen:?}");
    assert!(
        !memory.log().iter().any(|line| line.starts_with("spawn rm")),
        "a refused program is never started: {:?}",
        memory.log()
    );
}

/// The arguments of the stand-in environment's `screen.capture`: a capability's shape is the environment's own, so a map.
fn monitor_one() -> CapabilityArgs {
    let mut arguments = Map::new();
    arguments.set("monitor", 1);
    CapabilityArgs {
        arguments: Some(arguments),
    }
}

#[test]
fn a_tools_schema_is_its_arguments_structs() {
    let (env, _) = environment("box", |e| e);
    let list = Access::new(env).list();
    let exec = list
        .tools
        .iter()
        .find(|tool| tool.name == "exec")
        .expect("exec");
    let schema = serde_json::to_value(&exec.input_schema).expect("a schema");
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["required"], json!(["program"]));
    assert_eq!(schema["properties"]["args"]["type"], "array");
    let wire = serde_json::to_value(&list).expect("a list");
    assert!(wire["tools"][0]["inputSchema"].is_object(), "{wire}");
}

#[test]
fn the_exec_and_terminal_tools_start_processes_with_the_variables_the_host_gave() {
    let memory = Arc::new(coqui_acp_env::testing::MemoryEnvironment::new());
    let env = Arc::new(
        coqui_acp_env::Env::new("box", memory)
            .with_variables(coqui_acp_env::ProcessVariables::new().set("FROM_EXTENSION", "given")),
    );
    let access = Access::new(env);
    let (error, out) = text(&access.call(
        "exec",
        &ExecArgs {
            program: "printenv".to_owned(),
            args: vec!["FROM_EXTENSION".to_owned()],
            cwd: None,
        },
    ));
    assert!(!error && out.contains("given"), "{out}");
    let (_, id) = text(&access.call("terminal_open", &TerminalOpenArgs::default()));
    text(&access.call("terminal_send", &sent(&id, "printenv FROM_EXTENSION\n")));
    let (_, read) = text(&access.call(
        "terminal_read",
        &TerminalReadArgs {
            id,
            wait_ms: Some(100),
        },
    ));
    assert_eq!(read, "given\n");
}
