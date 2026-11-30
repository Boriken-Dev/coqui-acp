//! A session given a hook by its client: the hook goes to the app server as a flag, the app server is asked for the hook's hash, the one
//! line for it is written to the config.toml of the session's own `CODEX_HOME`, and the session is refused when the hook is still not
//! trusted. Every test uses a home of its own; the person's is never read.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

mod support;

use std::path::Path;

use coqui_acp_codex::harness::Settings;
use coqui_acp_codex::take_over::{CHANNEL_VARIABLE, META_KEY};
use coqui_acp_codex::{CodexAgent, CodexLaunch};
use serde_json::{Value, json};
use support::{Peer, Scratch, fixtures, replay_program};

const KEY: &str = r"C:\<session-flags>\config.toml:pre_tool_use:0:0";
const HASH: &str = "sha256:4940b41523e276db410f0fa9647a53d6f1701ab02d89a325290b200003683362";

/// The agent over the replaying stand-in, with a home of its own and the hooks the stand-in lists in `listing`.
fn agent(scratch: &Path, listing: &Value, plugins: bool) -> CodexAgent {
    let mut defaults = CodexLaunch::new(".");
    defaults.executable = replay_program().into();
    let env = &mut defaults.env;
    env.insert(
        "COQUI_ACP_CODEX_REPLAY".into(),
        fixtures().join("turn").into(),
    );
    env.insert("CODEX_HOME".into(), scratch.join("home").into());
    env.insert(
        "COQUI_ACP_CODEX_INPUTS".into(),
        scratch.join("inputs.jsonl").into(),
    );
    env.insert(
        "COQUI_ACP_CODEX_ARGS".into(),
        scratch.join("args.json").into(),
    );
    let file = scratch.join("hooks.json");
    std::fs::write(&file, listing.to_string()).expect("the listing is written");
    env.insert("COQUI_ACP_CODEX_HOOKS".into(), file.into());
    CodexAgent::new().defaults(defaults).client_plugins(plugins)
}

fn listing() -> Value {
    json!([{"key": KEY, "currentHash": HASH, "eventName": "preToolUse", "source": "sessionFlags"}])
}

fn hook_meta(folder: &Path) -> Value {
    json!({META_KEY: {
        "hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "echo hook", "timeout": 35}]}]},
        "env": {CHANNEL_VARIABLE: folder.to_string_lossy()},
    }})
}

fn open(scratch: &Scratch, listing: &Value, plugins: bool) -> Value {
    let mut peer = Peer::serve(agent(&scratch.0, listing, plugins), Settings::new());
    let answer = peer.request(
        "initialize",
        json!({"protocolVersion": 2, "capabilities": {}, "info": {"name": "test", "version": "0"}}),
    );
    assert_eq!(answer["result"]["protocolVersion"], 2);
    peer.request(
        "session/new",
        json!({"cwd": scratch.0.to_string_lossy(), "_meta": hook_meta(&scratch.0.join("session"))}),
    )
}

fn config(scratch: &Scratch) -> Option<String> {
    std::fs::read_to_string(scratch.0.join("home").join("config.toml")).ok()
}

fn expected_table() -> String {
    format!("[hooks.state.'{KEY}']\ntrusted_hash = \"{HASH}\"\n")
}

fn methods(scratch: &Scratch) -> Vec<String> {
    std::fs::read_to_string(scratch.0.join("inputs.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|input| input["method"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn the_hook_is_a_flag_its_hash_is_asked_for_and_its_one_line_is_written_before_the_thread_starts() {
    let scratch = Scratch::new("trust-flow");
    std::fs::create_dir_all(scratch.0.join("home")).expect("a home");
    let before =
        "# the person's own\nmodel = \"gpt\"\n\n[projects.'C:\\work']\ntrust_level = \"trusted\"\n";
    std::fs::write(scratch.0.join("home").join("config.toml"), before).expect("written");
    let opened = open(&scratch, &listing(), true);
    assert!(opened["result"]["sessionId"].is_string(), "{opened}");
    let text = config(&scratch).expect("the file");
    assert_eq!(text, format!("{before}\n{}", expected_table()), "{text}");
    let order = methods(&scratch);
    let at = |name: &str| {
        order
            .iter()
            .position(|each| each == name)
            .unwrap_or(usize::MAX)
    };
    assert!(
        at("initialize") < at("hooks/list") && at("hooks/list") < at("thread/start"),
        "{order:?}"
    );
    assert_eq!(
        order.iter().filter(|each| *each == "hooks/list").count(),
        2,
        "once for the hash, once to check it is trusted: {order:?}"
    );
    let args: Vec<String> =
        serde_json::from_slice(&std::fs::read(scratch.0.join("args.json")).expect("args"))
            .expect("JSON");
    assert!(
        args.iter().any(|arg| arg.starts_with("--config=hooks.PreToolUse=[{")
            && arg.contains("echo hook")),
        "{args:?}"
    );
}

#[test]
fn a_hook_already_trusted_writes_nothing_and_a_file_with_no_home_is_made() {
    let scratch = Scratch::new("trust-twice");
    let opened = open(&scratch, &listing(), true);
    assert!(opened["result"]["sessionId"].is_string(), "{opened}");
    assert_eq!(
        config(&scratch),
        Some(expected_table()),
        "the home had none"
    );
    let again = Scratch::new("trust-twice-b");
    std::fs::create_dir_all(again.0.join("home")).expect("a home");
    std::fs::write(again.0.join("home").join("config.toml"), expected_table()).expect("written");
    let opened = open(&again, &listing(), true);
    assert!(opened["result"]["sessionId"].is_string(), "{opened}");
    assert_eq!(config(&again), Some(expected_table()), "kept as it was");
    assert_eq!(
        methods(&again)
            .iter()
            .filter(|each| *each == "hooks/list")
            .count(),
        1,
        "trusted at the first look"
    );
}

#[test]
fn a_client_without_leave_a_hook_listed_in_another_number_or_a_file_it_cannot_edit_starts_no_session()
 {
    // The agent takes no hook unless the host said so.
    let scratch = Scratch::new("trust-no-leave");
    let refused = open(&scratch, &listing(), false);
    assert!(
        refused["error"]["message"]
            .as_str()
            .is_some_and(|why| why.contains("takes no hooks")),
        "{refused}"
    );
    assert_eq!(config(&scratch), None);
    assert!(methods(&scratch).is_empty(), "no app server was started");

    // Codex lists none, or two, of the one hook given.
    for (name, listed) in [
        ("none", json!([])),
        ("two", {
            let mut both = listing();
            both.as_array_mut()
                .expect("a list")
                .push(listing()[0].clone());
            both
        }),
    ] {
        let scratch = Scratch::new(&format!("trust-lists-{name}"));
        let refused = open(&scratch, &listed, true);
        assert!(
            refused["error"]["message"].as_str().is_some_and(
                |why| why.contains("not in force") && why.contains("hooks given by flag")
            ),
            "{name}: {refused}"
        );
        assert_eq!(config(&scratch), None, "{name}: nothing is written");
        assert!(
            !methods(&scratch).contains(&"thread/start".to_owned()),
            "{name}: no thread"
        );
    }

    // A config.toml it cannot be sure of is left as it is.
    let scratch = Scratch::new("trust-odd");
    std::fs::create_dir_all(scratch.0.join("home")).expect("a home");
    let odd = "hooks = { state = {} }\n";
    std::fs::write(scratch.0.join("home").join("config.toml"), odd).expect("written");
    let refused = open(&scratch, &listing(), true);
    assert!(
        refused["error"]["message"]
            .as_str()
            .is_some_and(|why| why.contains("left as it is")),
        "{refused}"
    );
    assert_eq!(config(&scratch).as_deref(), Some(odd));
}
