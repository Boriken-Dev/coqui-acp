//! The Codex provider, held to the `acp_harness` kind against a stand-in for Codex's app server.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a test names what it uses from std"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use coqui_acp_api::ChannelSink;
use coqui_acp_api::contract::Contract;
use coqui_acp_api::guatiao::library::{Object, ProviderError, Registry};
use coqui_acp_api::guatiao::{FromValue, Map, Status, ToValue, Value};
use coqui_acp_api::{AcpHarness, ProcessSpawner, READ_ONLY, Requirement};
use coqui_acp_codex::{CodexProvider, ProviderSettings};
use coqui_acp_harness::{ConnectionSettings, LocalSpawner, Mode};
use guatiao_serde::Presentation;
use guatiao_serde::text::json;

fn profile() -> PathBuf {
    let tests = std::env::current_exe().expect("the test knows where it is");
    tests
        .ancestors()
        .skip(1)
        .find(|folder| folder.join("examples").is_dir())
        .expect("a test binary is below target/<profile>, which holds examples/")
        .to_path_buf()
}

fn fake() -> String {
    profile()
        .join("examples")
        .join(format!("fake_codex{}", std::env::consts::EXE_SUFFIX))
        .to_string_lossy()
        .into_owned()
}

fn library() -> PathBuf {
    profile().join("examples").join(format!(
        "{}codex_provider{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("coqui-acp-codex-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

fn provider() -> CodexProvider {
    CodexProvider::new(ProviderSettings {
        executable: fake(),
        ..ProviderSettings::default()
    })
}

fn spawner() -> Object<dyn ProcessSpawner> {
    LocalSpawner::new().into_object()
}

/// The suite, run in a process of its own whose environment names the stand-in's home, so that no test sets a variable
/// of this one.
#[test]
fn the_provider_keeps_every_rule_of_the_kind_against_the_stand_in() {
    let dir = scratch("contract");
    let out = Command::new(std::env::current_exe().expect("the test knows itself"))
        .args([
            "--exact",
            "the_suite_inside",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("HOME", &dir)
        .env("USERPROFILE", &dir)
        .env("ACP_HARNESS_CHECK_HOME", &dir)
        .env_remove("CODEX_HOME")
        .output()
        .expect("the test runs itself");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
#[ignore = "run by the test that sets its environment"]
fn the_suite_inside() {
    let mut registry = Registry::new("coqui-acp-codex-tests", "1.0");
    registry
        .load_file(&library())
        .expect("the library loads once cargo built it");
    let mut settings = Map::new();
    settings.set("executable", Value::from(fake().as_str()));
    let harness = registry
        .offer::<dyn AcpHarness>("codex")
        .expect("the library offers it")
        .expect("its table is this kind")
        .instantiate(&Value::from(settings))
        .expect("the settings are taken");
    let outcome = Contract::new("codex")
        .program_agent(true)
        .imports(cfg!(feature = "history"))
        .holds(Vec::new())
        .run(&harness);
    drop(harness);
    drop(registry);
    if let Err(failures) = outcome {
        panic!("{failures}");
    }
}

/// The model option the session a connection started on `request` opens has chosen.
fn chosen_model(
    provider: &CodexProvider,
    request: coqui_acp_api::StartRequest,
    dir: &Path,
) -> String {
    let (sender, received) = std::sync::mpsc::channel();
    let channel = provider
        .start(request, spawner(), Sink(sender).into_object())
        .expect("it starts");
    let answer = |id: u64| loop {
        let bytes = received
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("an answer");
        let message: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
        if message["id"] == id && message.get("method").is_none() {
            break message;
        }
    };
    let send =
        |message: serde_json::Value| channel.send(message.to_string().as_bytes()).expect("taken");
    send(
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1}}),
    );
    answer(1);
    send(
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "session/new",
        "params": {"cwd": dir.to_string_lossy(), "mcpServers": []}}),
    );
    let opened = answer(2);
    channel.close(0, "");
    let options = opened["result"]["configOptions"]
        .as_array()
        .unwrap_or_else(|| panic!("config options in {opened}"));
    let model = options
        .iter()
        .find(|option| option["id"] == "model")
        .unwrap_or_else(|| panic!("a model option in {opened}"));
    model["currentValue"].as_str().expect("a value").to_string()
}

#[test]
fn a_starts_model_is_the_model_of_the_threads_codex_is_asked_to_start() {
    for (configured, asked, expected) in [
        (None, Some("gpt-asked"), "gpt-asked"),
        (Some("gpt-configured"), Some("gpt-asked"), "gpt-asked"),
        (Some("gpt-configured"), None, "gpt-configured"),
    ] {
        let dir = scratch("model");
        let home = dir.join("home");
        std::fs::create_dir_all(&home).expect("a home");
        let mut builder = coqui_acp_api::StartRequest::builder().environment(
            [("CODEX_HOME", home.to_string_lossy().into_owned())]
                .into_iter()
                .collect::<coqui_acp_api::Environment>(),
        );
        if let Some(model) = asked {
            builder = builder.model(model);
        }
        let provider = CodexProvider::new(ProviderSettings {
            executable: fake(),
            model: configured.map(str::to_string),
            ..ProviderSettings::default()
        });
        assert_eq!(
            chosen_model(&provider, builder.build(), &dir),
            expected,
            "{configured:?} {asked:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn it_says_the_cache_hint_is_ignored_and_that_usage_needs_no_turn() {
    let info = provider().describe().expect("described");
    assert_eq!(info.versions, vec![1, 2]);
    assert!(info.usage.reports() && !info.usage.needs_turn);
    assert!(
        info.cache_lifetime
            .is_some_and(|text| text.starts_with("ignored"))
    );
    assert!(
        info.cache_choices.is_empty(),
        "no lifetime, Off included, is offered"
    );
    assert!(info.takes.resume && info.takes.load && !info.takes.mcp_sse);
    let link = info.accounts.expect("it declares its account provider");
    assert_eq!(link.provider, "codex_accounts");
    assert_eq!(link.shared_settings, ["executable"]);
}

#[test]
fn nothing_is_held_and_read_only_is_refused_with_why_it_is_not_the_sandbox_alone() {
    let provider = provider();
    let refusal = |names: &[&str]| {
        provider
            .refusal(
                names.iter().map(|n| Requirement::new(*n)).collect(),
                coqui_acp_api::guatiao::Secret::default(),
                None,
            )
            .expect("answered")
    };
    assert!(refusal(&[READ_ONLY]).is_some_and(|why| why.contains("read_only")));
    assert!(refusal(&["no_commands"]).is_some_and(|why| why.contains("no_commands")));
    assert!(
        refusal(&["mcp_only"])
            .is_some_and(|why| why.contains("Codex cannot be held to `mcp_only`"))
    );
    assert_eq!(refusal(&[]), None);
    let request = coqui_acp_api::StartRequest::builder()
        .requirement(Requirement::new(READ_ONLY))
        .build();
    let (sender, _received) = std::sync::mpsc::channel();
    let started = provider.start(request, spawner(), Sink(sender).into_object());
    assert!(matches!(started, Err(error) if error.status == Status::GUATIAO_ERR_UNSUPPORTED));
}

#[test]
fn it_lists_the_account_kinds_it_measured_and_refuses_what_it_does_not_apply() {
    let catalog = provider().accounts().expect("listed");
    let ids: Vec<&str> = catalog.kinds.iter().map(|k| k.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "harness-login",
            "codex-chatgpt",
            "codex-api-key",
            "codex-access-token"
        ]
    );
    // The harness signs no one in and renews nothing; its account provider lists the ways to sign in.
    assert!(catalog.logins.is_empty());
    let chatgpt = catalog.kind("codex-chatgpt").expect("listed");
    assert!(chatgpt.rotates && chatgpt.state_dir && !chatgpt.history_portable && !chatgpt.renews);
    let offered = coqui_acp_codex::accounts::offer();
    let methods: Vec<&str> = offered.logins.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(methods, ["chatgpt", "chatgpt-device", "access-token"]);
    assert!(offered.kind("codex-api-key").is_none());
    let chatgpt = offered.kind("codex-chatgpt").expect("listed");
    assert!(chatgpt.rotates && chatgpt.state_dir && chatgpt.renews);
    assert!(offered.kind("harness-login").is_none());
}

struct Sink(std::sync::mpsc::Sender<Vec<u8>>);

impl ChannelSink for Sink {
    fn receive(&mut self, bytes: &[u8]) -> Result<(), ProviderError> {
        let _ = self.0.send(bytes.to_vec());
        Ok(())
    }

    fn closed(&mut self, _status: u32, _reason: &str) {}
}

struct Frames(std::sync::mpsc::Sender<serde_json::Value>);

impl ChannelSink for Frames {
    fn receive(&mut self, bytes: &[u8]) -> Result<(), ProviderError> {
        let _ = self.0.send(serde_json::from_slice(bytes).expect("JSON"));
        Ok(())
    }

    fn closed(&mut self, _status: u32, _reason: &str) {}
}

fn settings_from(text: &str) -> Result<ProviderSettings, guatiao_serde::Error> {
    json::from_str_as::<ProviderSettings>(text, Presentation::new())
}

/// The ids of the `mode` option of a session opened on a provider with `settings`, over a connection in `dir`.
fn modes_offered(settings: ProviderSettings, dir: &Path) -> Vec<String> {
    let (sender, received) = std::sync::mpsc::channel();
    let request = coqui_acp_api::StartRequest::builder()
        .environment(
            [("CODEX_HOME", dir.to_string_lossy().into_owned())]
                .into_iter()
                .collect::<coqui_acp_api::Environment>(),
        )
        .build();
    let channel = CodexProvider::new(settings)
        .start(request, spawner(), Frames(sender).into_object())
        .expect("it starts");
    let ask = |id: u64, method: &str, params: serde_json::Value| {
        let message =
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        channel.send(message.to_string().as_bytes()).expect("taken");
        loop {
            let answer = received
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("an answer");
            if answer["id"] == id && answer.get("method").is_none() {
                return answer;
            }
        }
    };
    ask(1, "initialize", serde_json::json!({"protocolVersion": 1}));
    let opened = ask(
        2,
        "session/new",
        serde_json::json!({"cwd": dir.to_string_lossy(), "mcpServers": []}),
    );
    channel.close(0, "");
    opened["result"]["configOptions"]
        .as_array()
        .and_then(|options| options.iter().find(|option| option["id"] == "mode"))
        .and_then(|option| option["options"].as_array())
        .expect("a session shows its modes")
        .iter()
        .map(|value| value["value"].as_str().expect("an id").to_string())
        .collect()
}

#[test]
fn modes_are_written_as_a_snake_case_list_and_round_trip() {
    let settings = settings_from(r#"{"modes": ["plan", "accept_edits", "bypass"]}"#).expect("read");
    assert_eq!(
        settings.connection.modes,
        Some(vec![Mode::Plan, Mode::AcceptEdits, Mode::Bypass])
    );
    let written = settings.to_value().expect("written");
    let again = ProviderSettings::from_value(&written).expect("read again");
    assert_eq!(again.to_value().expect("written"), written);
    assert_eq!(again.connection.modes, settings.connection.modes);
    assert!(
        settings_from("{}")
            .expect("read")
            .connection
            .modes
            .is_none()
    );
    assert_eq!(
        settings_from(r#"{"modes": []}"#)
            .expect("read")
            .connection
            .modes,
        Some(Vec::new())
    );
}

/// The limits a connection and a session hold to are keys of the same settings, written flat, and what is left out
/// keeps its default.
#[test]
fn connection_and_session_limits_are_flat_keys_with_the_defaults_left_alone() {
    let settings = settings_from(
        r#"{"max_sessions": 3, "max_prompt_bytes": 100, "initialize_timeout_ms": 7, "request_timeout_ms": 8,
            "max_history_turns": 9, "list_models": false}"#,
    )
    .expect("read");
    assert_eq!(settings.connection.max_sessions, 3);
    assert_eq!(settings.connection.serving().max_prompt_bytes, 100);
    let session = settings.session.settings();
    assert_eq!(
        session.initialize_timeout,
        std::time::Duration::from_millis(7)
    );
    assert_eq!(session.request_timeout, std::time::Duration::from_millis(8));
    assert_eq!(session.max_history_turns, 9);
    assert!(!session.list_models);
    let none = settings_from("{}").expect("read");
    assert_eq!(
        none.session.settings().initialize_timeout,
        std::time::Duration::from_secs(20)
    );
    let written = settings.to_value().expect("written");
    let again = ProviderSettings::from_value(&written).expect("read again");
    assert_eq!(again.session, settings.session);
    assert_eq!(again.connection, settings.connection);
}

/// A `config` entry reaches Codex as `--config key=value`, its value read as JSON when it is JSON and as text
/// otherwise, and a provider with none passes none.
#[test]
fn the_configuration_the_settings_name_reaches_codexs_command_line() {
    let dir = scratch("config");
    let log = dir.join("log.jsonl");
    let mut settings = ProviderSettings {
        executable: fake(),
        ..ProviderSettings::default()
    };
    settings
        .config
        .insert("shell_environment_policy.inherit".into(), "none".into());
    settings.config.insert(
        "shell_environment_policy.exclude".into(),
        r#"["AGENTS_*"]"#.into(),
    );
    settings
        .config
        .insert("tool_output_token_limit".into(), "4000".into());
    let (sender, received) = std::sync::mpsc::channel();
    let request = coqui_acp_api::StartRequest::builder()
        .environment(
            [
                ("CODEX_HOME", dir.to_string_lossy().into_owned()),
                (
                    "COQUI_ACP_FAKE_CODEX_LOG",
                    log.to_string_lossy().into_owned(),
                ),
            ]
            .into_iter()
            .collect::<coqui_acp_api::Environment>(),
        )
        .build();
    let channel = CodexProvider::new(settings)
        .start(request, spawner(), Frames(sender).into_object())
        .expect("it starts");
    let send =
        |message: serde_json::Value| channel.send(message.to_string().as_bytes()).expect("taken");
    let until = |id: u64| loop {
        let answer = received
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("an answer");
        if answer["id"] == id && answer.get("method").is_none() {
            break answer;
        }
    };
    send(
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1}}),
    );
    until(1);
    send(
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "session/new",
        "params": {"cwd": dir.to_string_lossy(), "mcpServers": []}}),
    );
    until(2);
    channel.close(0, "");
    let started: serde_json::Value = serde_json::from_str(
        std::fs::read_to_string(&log)
            .expect("it was started")
            .lines()
            .last()
            .expect("a start"),
    )
    .expect("a log line");
    let args: Vec<&str> = started["args"]
        .as_array()
        .expect("arguments")
        .iter()
        .map(|arg| arg.as_str().expect("text"))
        .collect();
    for expected in [
        "--config=shell_environment_policy.inherit=\"none\"",
        "--config=shell_environment_policy.exclude=[\"AGENTS_*\"]",
        "--config=tool_output_token_limit=4000",
    ] {
        assert!(args.contains(&expected), "{expected} in {args:?}");
    }
    drop(channel);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_mode_it_does_not_know_is_refused() {
    for text in [
        r#"{"modes": ["yolo"]}"#,
        r#"{"modes": ["acceptEdits"]}"#,
        r#"{"modes": "plan"}"#,
    ] {
        assert!(settings_from(text).is_err(), "{text} was taken");
    }
}

#[test]
fn the_modes_it_names_widen_what_a_client_may_choose_and_bypass_needs_its_switch() {
    for (allow_bypass, expected) in [
        (false, vec!["manual", "accept_edits", "auto", "plan"]),
        (
            true,
            vec!["manual", "accept_edits", "auto", "plan", "bypass"],
        ),
    ] {
        let dir = scratch("modes");
        let offered = modes_offered(
            ProviderSettings {
                executable: fake(),
                approval_policy: Some("on-request".into()),
                sandbox: Some("workspace-write".into()),
                connection: ConnectionSettings {
                    allow_bypass,
                    modes: Some(vec![Mode::Auto, Mode::Bypass]),
                    ..ConnectionSettings::default()
                },
                ..ProviderSettings::default()
            },
            &dir,
        );
        assert_eq!(offered, expected, "allow_bypass {allow_bypass}");
        let narrow = modes_offered(
            ProviderSettings {
                executable: fake(),
                approval_policy: Some("on-request".into()),
                sandbox: Some("workspace-write".into()),
                connection: ConnectionSettings {
                    allow_bypass,
                    ..ConnectionSettings::default()
                },
                ..ProviderSettings::default()
            },
            &dir,
        );
        let mut base: Vec<&str> = vec!["manual", "accept_edits", "plan"];
        if allow_bypass {
            base.push("bypass");
        }
        assert_eq!(narrow, base, "allow_bypass {allow_bypass}, no modes");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
