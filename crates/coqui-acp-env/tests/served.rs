//! An agent's own file and terminal calls answered from an environment: what the host advertises, what the stand-in environment
//! received, and what a refusal names.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "tests name what they use from std"
)]

mod common;

use std::sync::Arc;

use agentic_host::environment::State;
use common::{Recorder, environment};
use coqui_acp_env::Served;
use serde_json::json;

fn call(
    served: &Served,
    method: &str,
    params: &serde_json::Value,
) -> Result<serde_json::Value, (i64, String)> {
    served.answer(method, params)
}

#[test]
fn only_what_the_environment_declares_is_advertised() {
    let (full, _) = environment("box", |e| e);
    assert_eq!(
        Served::new(full).client_capabilities(),
        json!({"fs": {"readTextFile": true, "writeTextFile": true}, "terminal": true})
    );
    let (read_only, _) = environment("ro", |e| e.read_only().without_exec());
    assert_eq!(
        Served::new(read_only).client_capabilities(),
        json!({"fs": {"readTextFile": true, "writeTextFile": false}, "terminal": false})
    );
    let (down, _) = environment("down", |e| e.in_state(State::Down, "unplugged"));
    assert_eq!(
        Served::new(down).client_capabilities(),
        json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}),
        "an environment that is down offers nothing"
    );
}

#[test]
fn a_file_is_read_by_line_and_limit_and_written_with_the_folders_above_it() {
    let (env, memory) = environment("box", |e| {
        e.with_file("/work/a.txt", b"one\ntwo\nthree\nfour\n")
    });
    let served = Served::new(env);
    let whole = call(
        &served,
        "fs/read_text_file",
        &json!({"path": "/work/a.txt"}),
    )
    .expect("read");
    assert_eq!(whole["content"], "one\ntwo\nthree\nfour\n");
    let part = call(
        &served,
        "fs/read_text_file",
        &json!({"path": "/work/a.txt", "line": 2, "limit": 2}),
    )
    .expect("read");
    assert_eq!(part["content"], "two\nthree\n");
    // A relative path is taken from the environment's own working folder.
    let relative = call(
        &served,
        "fs/read_text_file",
        &json!({"path": "a.txt", "limit": 1}),
    )
    .expect("read");
    assert_eq!(relative["content"], "one\n");
    call(
        &served,
        "fs/write_text_file",
        &json!({"path": "/work/deep/er/new.txt", "content": "hello"}),
    )
    .expect("written");
    assert_eq!(
        memory.file("/work/deep/er/new.txt").as_deref(),
        Some(&b"hello"[..])
    );
    let why = call(
        &served,
        "fs/read_text_file",
        &json!({"path": "/work/none.txt"}),
    )
    .expect_err("missing");
    assert!(why.1.contains("not_found"), "{why:?}");
}

#[test]
fn a_call_the_environment_cannot_do_is_refused_naming_what_it_lacks() {
    let (env, _) = environment("ro", |e| {
        e.read_only().without_exec().with_file("/work/a", b"x")
    });
    let served = Served::new(env);
    let (code, why) = call(
        &served,
        "fs/write_text_file",
        &json!({"path": "/work/a", "content": "y"}),
    )
    .expect_err("refused");
    assert_eq!(
        code, -32601,
        "a missing capability is a method the client lacks"
    );
    assert!(why.contains("no capability fs.write"), "{why}");
    assert!(why.contains("fs.read"), "it says what it does offer: {why}");
    let (code, why) =
        call(&served, "terminal/create", &json!({"command": "echo"})).expect_err("refused");
    assert_eq!(code, -32601);
    assert!(why.contains("no capability exec"), "{why}");
    let (code, why) = call(&served, "fs/delete", &json!({})).expect_err("unknown");
    assert_eq!(code, -32601, "{why}");
}

#[test]
fn a_terminal_runs_in_the_environment_keeps_its_output_and_reports_how_it_ended() {
    let (env, memory) = environment("box", |e| e.with_file("/work/notes", b"from the file\n"));
    let served = Served::new(env);
    let created = call(
        &served,
        "terminal/create",
        &json!({"command": "sh", "args": ["-c", "cat notes"], "cwd": "/work"}),
    )
    .expect("created");
    let by = json!({"terminalId": created["terminalId"]});
    let exit = call(&served, "terminal/wait_for_exit", &by).expect("exited");
    assert_eq!(exit["exitCode"], 0);
    let output = call(&served, "terminal/output", &by).expect("output");
    assert_eq!(output["output"], "from the file\n");
    assert_eq!(output["exitStatus"]["exitCode"], 0);
    call(&served, "terminal/release", &by).expect("released");
    assert!(
        call(&served, "terminal/output", &by).is_err(),
        "a released terminal is gone"
    );
    assert!(
        memory
            .log()
            .iter()
            .any(|line| line == "spawn sh -c cat notes"),
        "{:?}",
        memory.log()
    );
    // A program that fails ends with its status, and one the environment does not have is refused with its words.
    let failed = call(&served, "terminal/create", &json!({"command": "fail"})).expect("created");
    let exit = call(
        &served,
        "terminal/wait_for_exit",
        &json!({"terminalId": failed["terminalId"]}),
    )
    .expect("exited");
    assert_eq!(exit["exitCode"], 3);
    let (_, why) =
        call(&served, "terminal/create", &json!({"command": "nonesuch"})).expect_err("not found");
    assert!(why.contains("not_found"), "{why}");
}

#[test]
fn a_terminal_keeps_only_the_latest_bytes_the_limit_allows_and_says_it_cut() {
    let (env, _) = environment("box", |e| e);
    let served = Served::new(env);
    let created = call(
        &served,
        "terminal/create",
        &json!({"command": "echo", "args": ["0123456789"], "outputByteLimit": 4}),
    )
    .expect("created");
    let by = json!({"terminalId": created["terminalId"]});
    call(&served, "terminal/wait_for_exit", &by).expect("exited");
    let output = call(&served, "terminal/output", &by).expect("output");
    assert_eq!(output["truncated"], true);
    assert_eq!(output["output"], "789\n");
}

#[test]
fn ending_the_served_tools_kills_what_the_agent_left_running() {
    let (env, _) = environment("box", |e| e);
    let served = Served::new(env);
    let created = call(&served, "terminal/create", &json!({"command": "hang"})).expect("created");
    let by = json!({"terminalId": created["terminalId"]});
    assert!(
        call(&served, "terminal/output", &by)
            .expect("output")
            .get("exitStatus")
            .is_none(),
        "still running"
    );
    served.end_all();
    assert!(
        call(&served, "terminal/output", &by).is_err(),
        "the terminal is gone"
    );
}

#[test]
fn the_hosts_policy_judges_every_served_call_and_a_refusal_reaches_the_agent_in_its_words() {
    let (env, memory) = environment("box", |e| {
        e.with_file("/work/secret", b"s")
            .with_file("/work/ok", b"fine")
    });
    let policy = Recorder::refusing(&["secret"]);
    let served = Served::new(env).with_policy(Arc::clone(&policy) as Arc<_>);
    let (_, why) = call(
        &served,
        "fs/read_text_file",
        &json!({"path": "/work/secret", "sessionId": "s1"}),
    )
    .expect_err("refused");
    assert_eq!(why, "the policy refuses read /work/secret");
    call(
        &served,
        "fs/read_text_file",
        &json!({"path": "/work/ok", "sessionId": "s1"}),
    )
    .expect("allowed");
    call(
        &served,
        "terminal/create",
        &json!({"command": "echo", "args": ["a", "b"], "cwd": "/work"}),
    )
    .expect("created");
    assert_eq!(
        policy.seen(),
        [
            "read /work/secret [s1]",
            "read /work/ok [s1]",
            "run echo a b in /work [-]"
        ]
    );
    assert!(
        !memory.log().iter().any(|line| line.contains("secret")),
        "a refused call never reached the environment"
    );
}

fn printed(served: &Served, name: &str, explicit: Option<(&str, &str)>) -> String {
    let mut params = json!({"command": "sh", "args": ["-c", format!("printenv {name}")]});
    if let Some((variable, value)) = explicit {
        params["env"] = json!([{"name": variable, "value": value}]);
    }
    let created = call(served, "terminal/create", &params).expect("created");
    let by = json!({"terminalId": created["terminalId"]});
    call(served, "terminal/wait_for_exit", &by).expect("exited");
    let output = call(served, "terminal/output", &by).expect("output");
    output["output"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn a_served_process_gets_the_variables_the_host_gave_and_its_own_win() {
    let memory = Arc::new(coqui_acp_env::testing::MemoryEnvironment::new());
    let env = Arc::new(
        coqui_acp_env::Env::new("box", memory).with_variables(
            coqui_acp_env::ProcessVariables::new()
                .set("FROM_EXTENSION", "given")
                .set("SHARED", "extension"),
        ),
    );
    let served = Served::new(env);
    assert_eq!(printed(&served, "FROM_EXTENSION", None), "given\n");
    assert_eq!(printed(&served, "SHARED", None), "extension\n");
    assert_eq!(
        printed(&served, "SHARED", Some(("SHARED", "caller"))),
        "caller\n",
        "a variable the call names keeps its value"
    );
    assert_eq!(
        printed(&served, "FROM_EXTENSION", Some(("OTHER", "x"))),
        "given\n"
    );
}

#[test]
fn a_source_of_variables_is_asked_at_each_start() {
    let memory = Arc::new(coqui_acp_env::testing::MemoryEnvironment::new());
    let turn = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&turn);
    let env = Arc::new(
        coqui_acp_env::Env::new("box", memory).with_variables_from(move || {
            let now = counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            coqui_acp_env::ProcessVariables::new().set("ROUND", now.to_string())
        }),
    );
    let served = Served::new(env);
    let first = printed(&served, "ROUND", None);
    let second = printed(&served, "ROUND", None);
    assert_ne!(first, second, "{first:?} {second:?}");
}

#[test]
fn with_no_variables_given_a_served_process_is_unchanged() {
    let (env, _) = environment("box", |e| e);
    let served = Served::new(env);
    assert_eq!(printed(&served, "FROM_EXTENSION", None), "");
    assert_eq!(
        printed(&served, "SHARED", Some(("SHARED", "caller"))),
        "caller\n"
    );
}
