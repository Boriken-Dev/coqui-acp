//! The Claude Code provider, held to the `acp_harness` kind against a stand-in for Claude Code.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a test names what it uses from std"
)]

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use coqui_acp_api::contract::Contract;
use coqui_acp_api::guatiao::library::{Object, ProviderError, Registry};
use coqui_acp_api::guatiao::{FromValue, Map, Status, ToValue, Value};
use coqui_acp_api::{
    AcpHarness, CacheLifetime, Channel, ChannelSink, HarnessNotice, NO_PROJECT_MCP, NoticeKind,
    ProcessSpawner, READ_ONLY, Requirement, StartRequest,
};
use coqui_acp_claude::{ClaudeProvider, ProviderSettings, SettingSource};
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
        .join(format!("fake_claude{}", std::env::consts::EXE_SUFFIX))
        .to_string_lossy()
        .into_owned()
}

fn library() -> PathBuf {
    profile().join("examples").join(format!(
        "{}claude_provider{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("coqui-acp-claude-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

fn provider() -> ClaudeProvider {
    ClaudeProvider::new(ProviderSettings {
        executable: fake(),
        ..ProviderSettings::default()
    })
}

/// The suite, run in a process of its own whose environment names the stand-in's configuration directory, so that no
/// test sets a variable of this one.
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
        .env_remove("CLAUDE_CONFIG_DIR")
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
    let mut registry = Registry::new("coqui-acp-claude-tests", "1.0");
    registry
        .load_file(&library())
        .expect("the library loads once cargo built it");
    let mut settings = Map::new();
    settings.set("executable", Value::from(fake().as_str()));
    let harness = registry
        .offer::<dyn AcpHarness>("claude")
        .expect("the library offers it")
        .expect("its table is this kind")
        .instantiate(&Value::from(settings))
        .expect("the settings are taken");
    let outcome = Contract::new("claude")
        .program_agent(true)
        .imports(cfg!(feature = "history"))
        .holds(vec![Requirement::new(NO_PROJECT_MCP)])
        .run(&harness);
    drop(harness);
    drop(registry);
    if let Err(failures) = outcome {
        panic!("{failures}");
    }
}

struct Sink(mpsc::Sender<serde_json::Value>);

impl ChannelSink for Sink {
    fn receive(&mut self, bytes: &[u8]) -> Result<(), ProviderError> {
        let _ = self.0.send(serde_json::from_slice(bytes).expect("JSON"));
        Ok(())
    }

    fn closed(&mut self, _status: u32, _reason: &str) {}
}

fn answer_to(received: &mpsc::Receiver<serde_json::Value>, id: u64) -> serde_json::Value {
    loop {
        let message = received
            .recv_timeout(Duration::from_secs(30))
            .expect("an answer");
        if message["id"] == id && message.get("method").is_none() {
            return message;
        }
    }
}

/// Starts a connection and opens one session in `cwd`.
fn connect(
    provider: &ClaudeProvider,
    request: StartRequest,
    cwd: &Path,
) -> (Object<dyn Channel>, mpsc::Receiver<serde_json::Value>) {
    let (channel, received, _opened) = connect_opened(provider, request, cwd);
    (channel, received)
}

/// [`connect`], with the answer to `session/new` as well.
fn connect_opened(
    provider: &ClaudeProvider,
    request: StartRequest,
    cwd: &Path,
) -> (
    Object<dyn Channel>,
    mpsc::Receiver<serde_json::Value>,
    serde_json::Value,
) {
    connect_through(provider, request, cwd, LocalSpawner::new().into_object())
}

/// [`connect_opened`] on `spawner`.
fn connect_through(
    provider: &ClaudeProvider,
    request: StartRequest,
    cwd: &Path,
    spawner: Object<dyn ProcessSpawner>,
) -> (
    Object<dyn Channel>,
    mpsc::Receiver<serde_json::Value>,
    serde_json::Value,
) {
    let (sender, received) = mpsc::channel();
    let channel = provider
        .start(request, spawner, Sink(sender).into_object())
        .expect("it starts");
    let send =
        |message: serde_json::Value| channel.send(message.to_string().as_bytes()).expect("taken");
    send(
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1}}),
    );
    answer_to(&received, 1);
    send(
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "session/new",
        "params": {"cwd": cwd.to_string_lossy(), "mcpServers": []}}),
    );
    let opened = answer_to(&received, 2);
    assert!(opened["result"]["sessionId"].is_string(), "{opened}");
    (channel, received, opened)
}

fn logged(path: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("a log line"))
        .collect()
}

#[test]
fn a_cache_lifetime_sets_claude_codes_variables_and_default_leaves_them() {
    for (lifetime, expected, off) in [
        (CacheLifetime::Short, Some("5m"), None),
        (CacheLifetime::Long, Some("1h"), None),
        (CacheLifetime::Off, None, Some("1")),
        (CacheLifetime::Default, None, None),
    ] {
        let dir = scratch("cache");
        let log = dir.join("log.jsonl");
        let request = StartRequest::builder()
            .environment(
                [
                    ("CLAUDE_CONFIG_DIR", dir.to_string_lossy().into_owned()),
                    (
                        "COQUI_ACP_FAKE_CLAUDE_LOG",
                        log.to_string_lossy().into_owned(),
                    ),
                ]
                .into_iter()
                .collect::<coqui_acp_api::Environment>(),
            )
            .cache_lifetime(lifetime)
            .build();
        let (channel, _received) = connect(&provider(), request, &dir);
        channel.close(0, "");
        let started = logged(&log);
        let ttl = &started.last().expect("it was started")["ttl"];
        for name in [
            "CLAUDE_CODE_PROMPT_CACHE_TTL",
            "CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL",
        ] {
            assert_eq!(ttl[name].as_str(), expected, "{name} for {lifetime:?}");
        }
        assert_eq!(
            ttl["DISABLE_PROMPT_CACHING"].as_str(),
            off,
            "DISABLE_PROMPT_CACHING for {lifetime:?}"
        );
        drop(channel);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_starts_model_is_the_model_claude_code_is_started_with_over_the_configured_one() {
    for (configured, asked, expected) in [
        (None, Some("opus"), Some("--model=opus")),
        (Some("sonnet"), Some("opus"), Some("--model=opus")),
        (Some("sonnet"), None, Some("--model=sonnet")),
        (None, None, None),
    ] {
        let dir = scratch("model");
        let log = dir.join("log.jsonl");
        let mut builder = StartRequest::builder().environment(
            [
                ("CLAUDE_CONFIG_DIR", dir.to_string_lossy().into_owned()),
                (
                    "COQUI_ACP_FAKE_CLAUDE_LOG",
                    log.to_string_lossy().into_owned(),
                ),
            ]
            .into_iter()
            .collect::<coqui_acp_api::Environment>(),
        );
        if let Some(model) = asked {
            builder = builder.model(model);
        }
        let provider = ClaudeProvider::new(ProviderSettings {
            executable: fake(),
            model: configured.map(str::to_string),
            ..ProviderSettings::default()
        });
        let (channel, _received) = connect(&provider, builder.build(), &dir);
        channel.close(0, "");
        let started = logged(&log);
        let args: Vec<&str> = started.last().expect("it was started")["args"]
            .as_array()
            .expect("arguments")
            .iter()
            .filter_map(|arg| arg.as_str())
            .collect();
        let models: Vec<&&str> = args
            .iter()
            .filter(|arg| arg.starts_with("--model"))
            .collect();
        assert_eq!(
            models.first().map(|arg| **arg),
            expected,
            "{configured:?} {asked:?}: {args:?}"
        );
        assert!(models.len() <= 1, "{args:?}");
        drop(channel);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn it_describes_what_it_does_with_the_cache_hint_and_the_usage_it_reports() {
    let info = provider().describe().expect("described");
    assert_eq!(info.versions, vec![1, 2]);
    assert!(info.usage.reports() && info.usage.needs_turn);
    let text = info.cache_lifetime.expect("it says what it does");
    assert!(
        text.contains("CLAUDE_CODE_PROMPT_CACHE_TTL") && text.contains("5m") && text.contains("1h")
    );
    assert_eq!(
        info.cache_choices,
        [
            CacheLifetime::Off,
            CacheLifetime::Short,
            CacheLifetime::Long
        ]
    );
    let link = info.accounts.expect("it declares its account provider");
    assert_eq!(link.provider, "claude_accounts");
    assert_eq!(link.shared_settings, ["executable"]);
    assert!(info.takes.resume && info.takes.load && info.takes.images);
}

#[test]
fn it_holds_what_it_can_and_refuses_the_rest_with_the_reason() {
    let provider = provider();
    let refusal = |names: &[&str]| {
        provider.refusal(
            names.iter().map(|n| Requirement::new(*n)).collect(),
            coqui_acp_api::guatiao::Secret::default(),
            None,
        )
    };
    assert_eq!(refusal(&[NO_PROJECT_MCP]).expect("answered"), None);
    assert_eq!(refusal(&["mcp_only"]).expect("answered"), None);
    assert_eq!(
        refusal(&["mcp_only", NO_PROJECT_MCP]).expect("answered"),
        None
    );
    let why = refusal(&[NO_PROJECT_MCP, READ_ONLY]).expect("answered");
    assert!(why.is_some_and(|why| why.contains("read_only")));
    assert!(
        refusal(&["no_such_requirement"])
            .expect("answered")
            .is_some()
    );
}

#[test]
#[cfg(not(feature = "history"))]
fn what_it_does_not_do_yet_is_refused_unsupported_with_a_reason() {
    let provider = provider();
    let spawner = || -> Object<dyn ProcessSpawner> { LocalSpawner::new().into_object() };
    let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
    let error = provider
        .import_session(
            coqui_acp_api::SessionImport::new(id, "/", String::new()),
            spawner(),
        )
        .expect_err("refused");
    assert_eq!(error.status, Status::GUATIAO_ERR_UNSUPPORTED);
    assert!(!error.message().is_empty());
    let error = provider
        .export_session(coqui_acp_api::SessionExport::new(id, "/"), spawner())
        .expect_err("refused");
    assert_eq!(error.status, Status::GUATIAO_ERR_UNSUPPORTED);
}

#[test]
fn it_lists_the_account_kinds_it_measured_and_the_ways_to_sign_in() {
    let catalog = provider().accounts().expect("listed");
    let ids: Vec<&str> = catalog.kinds.iter().map(|k| k.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "harness-login",
            "claude-login",
            "claude-console",
            "claude-oauth-token",
            "anthropic-api-key",
            "anthropic-auth-token"
        ]
    );
    // The harness signs no one in and renews nothing; its account provider lists the ways to sign in.
    assert!(catalog.logins.is_empty());
    let login = catalog.kind("claude-login").expect("listed");
    assert!(login.rotates && login.state_dir && !login.history_portable && !login.renews);
    let offered = coqui_acp_claude::accounts::offer();
    let methods: Vec<&str> = offered.logins.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(methods, ["subscription", "console"]);
    assert!(offered.kind("anthropic-api-key").is_none());
    assert!(offered.kind("anthropic-auth-token").is_none());
    let login = offered.kind("claude-login").expect("listed");
    assert!(login.rotates && login.state_dir && login.renews);
    assert!(offered.kind("harness-login").is_none());
    let key = catalog.kind("anthropic-api-key").expect("listed");
    assert!(!key.rotates && !key.state_dir && key.history_portable);
    let grant = coqui_acp_api::AccountRef::new("a", "no-such-kind");
    let error = provider()
        .refusal(
            Vec::new(),
            coqui_acp_api::guatiao::Secret::default(),
            Some(grant),
        )
        .expect_err("a kind it does not list");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
}

fn settings_from(text: &str) -> Result<ProviderSettings, guatiao_serde::Error> {
    json::from_str_as::<ProviderSettings>(text, Presentation::new())
}

/// The environment that points the stand-in at `dir` and its log at `log`.
fn stand_in_environment(dir: &Path, log: &Path) -> coqui_acp_api::Environment {
    [
        ("CLAUDE_CONFIG_DIR", dir.to_string_lossy().into_owned()),
        (
            "COQUI_ACP_FAKE_CLAUDE_LOG",
            log.to_string_lossy().into_owned(),
        ),
    ]
    .into_iter()
    .collect()
}

/// The ids of the `mode` option a session was opened with.
fn offered_modes(opened: &serde_json::Value) -> Vec<String> {
    opened["result"]["configOptions"]
        .as_array()
        .and_then(|options| options.iter().find(|option| option["id"] == "mode"))
        .and_then(|option| option["options"].as_array())
        .expect("a session shows its modes")
        .iter()
        .map(|value| value["value"].as_str().expect("an id").to_string())
        .collect()
}

/// The arguments of the stand-in's last start.
fn last_arguments(log: &Path) -> Vec<String> {
    logged(log).last().expect("it was started")["args"]
        .as_array()
        .expect("arguments")
        .iter()
        .map(|arg| arg.as_str().expect("text").to_string())
        .collect()
}

#[test]
fn modes_and_setting_sources_are_written_as_snake_case_lists_and_round_trip() {
    let settings = settings_from(
        r#"{"modes": ["plan", "accept_edits", "bypass"], "setting_sources": ["user", "local"]}"#,
    )
    .expect("read");
    assert_eq!(
        settings.connection.modes,
        Some(vec![Mode::Plan, Mode::AcceptEdits, Mode::Bypass])
    );
    assert_eq!(
        settings.setting_sources,
        Some(vec![SettingSource::User, SettingSource::Local])
    );
    let written = settings.to_value().expect("written");
    let again = ProviderSettings::from_value(&written).expect("read again");
    assert_eq!(again.to_value().expect("written"), written);
    assert_eq!(again.connection.modes, settings.connection.modes);
    assert_eq!(again.setting_sources, settings.setting_sources);

    let none = settings_from("{}").expect("read");
    assert!(none.connection.modes.is_none() && none.setting_sources.is_none());
    let empty = settings_from(r#"{"setting_sources": []}"#).expect("read");
    assert_eq!(empty.setting_sources, Some(Vec::new()));
}

/// The limits a connection and a session hold to are keys of the same settings, written flat, and what is left out
/// keeps its default.
#[test]
fn connection_and_session_limits_are_flat_keys_with_the_defaults_left_alone() {
    let settings = settings_from(
        r#"{"max_sessions": 3, "max_prompt_bytes": 100, "cancel_grace_ms": 0, "permission_timeout_ms": 50,
            "initialize_timeout_ms": 7, "request_timeout_ms": 8, "max_transcript_bytes": 9, "max_tasks": 10}"#,
    )
    .expect("read");
    assert_eq!(settings.connection.max_sessions, 3);
    assert_eq!(settings.connection.max_requests, 32);
    let serving = settings.connection.serving();
    assert_eq!(serving.max_prompt_bytes, 100);
    assert_eq!(serving.cancel_grace, Duration::ZERO);
    assert_eq!(serving.permission_timeout, Some(Duration::from_millis(50)));
    let session = settings.session.settings();
    assert_eq!(session.initialize_timeout, Duration::from_millis(7));
    assert_eq!(session.control_timeout, Duration::from_millis(8));
    assert_eq!(session.max_transcript_bytes, 9);
    assert_eq!(session.parser.max_tasks, 10);
    let none = settings_from("{}").expect("read");
    assert_eq!(
        none.session.settings().version_wait,
        Duration::from_secs(10)
    );
    assert_eq!(none.connection.serving().max_prompt_bytes, 16 * 1024 * 1024);
    let written = settings.to_value().expect("written");
    let again = ProviderSettings::from_value(&written).expect("read again");
    assert_eq!(again.session, settings.session);
    assert_eq!(again.connection, settings.connection);
}

/// A limit in the settings is the connection's: a prompt past `max_prompt_bytes` is refused, and one under it is not.
#[test]
fn a_prompt_limit_in_the_settings_reaches_the_connection() {
    let dir = scratch("prompt-limit");
    let log = dir.join("log.jsonl");
    let settings = ProviderSettings {
        executable: fake(),
        connection: ConnectionSettings {
            max_prompt_bytes: Some(200),
            ..ConnectionSettings::default()
        },
        ..ProviderSettings::default()
    };
    let request = StartRequest::builder()
        .environment(stand_in_environment(&dir, &log))
        .build();
    let (channel, received, opened) = connect_opened(&ClaudeProvider::new(settings), request, &dir);
    let session = opened["result"]["sessionId"].as_str().expect("a session");
    channel
        .send(
            serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "session/prompt",
                "params": {"sessionId": session, "prompt": [{"type": "text", "text": "x".repeat(500)}]}})
            .to_string()
            .as_bytes(),
        )
        .expect("taken");
    let answer = answer_to(&received, 3);
    assert_eq!(answer["error"]["code"], -32602, "{answer}");
    channel.close(0, "");
    drop(channel);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_mode_or_a_setting_source_it_does_not_know_is_refused() {
    for text in [
        r#"{"setting_sources": ["user", "global"]}"#,
        r#"{"setting_sources": ["User"]}"#,
        r#"{"modes": ["yolo"]}"#,
        r#"{"modes": ["acceptEdits"]}"#,
        r#"{"modes": "plan"}"#,
    ] {
        assert!(settings_from(text).is_err(), "{text} was taken");
    }
}

#[test]
fn what_the_settings_name_reaches_the_command_line_and_the_modes_a_client_may_choose() {
    for (allow_bypass, modes) in [
        (false, vec!["manual", "accept_edits", "auto", "plan"]),
        (
            true,
            vec!["manual", "accept_edits", "auto", "plan", "bypass"],
        ),
    ] {
        let dir = scratch("settings");
        let log = dir.join("log.jsonl");
        let provider = ClaudeProvider::new(ProviderSettings {
            executable: fake(),
            connection: ConnectionSettings {
                allow_bypass,
                modes: Some(vec![Mode::AcceptEdits, Mode::Auto, Mode::Bypass]),
                ..ConnectionSettings::default()
            },
            setting_sources: Some(vec![SettingSource::User, SettingSource::Project]),
            ..ProviderSettings::default()
        });
        let request = StartRequest::builder()
            .environment(stand_in_environment(&dir, &log))
            .build();
        let (channel, _received, opened) = connect_opened(&provider, request, &dir);
        channel.close(0, "");
        assert!(
            last_arguments(&log)
                .iter()
                .any(|arg| arg == "--setting-sources=user,project")
        );
        // Bypass is the allow_bypass switch's alone, whatever `modes` names.
        assert_eq!(offered_modes(&opened), modes, "allow_bypass {allow_bypass}");
        drop(channel);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn an_empty_list_of_setting_sources_loads_none_and_absent_leaves_the_flag_off() {
    for (sources, flag) in [(Some(Vec::new()), Some("--setting-sources=")), (None, None)] {
        let dir = scratch("sources");
        let log = dir.join("log.jsonl");
        let provider = ClaudeProvider::new(ProviderSettings {
            executable: fake(),
            setting_sources: sources,
            ..ProviderSettings::default()
        });
        let request = StartRequest::builder()
            .environment(stand_in_environment(&dir, &log))
            .build();
        let (channel, _received) = connect(&provider, request, &dir);
        channel.close(0, "");
        let args = last_arguments(&log);
        let found = args
            .iter()
            .find(|arg| arg.starts_with("--setting-sources"))
            .map(String::as_str);
        assert_eq!(found, flag, "{args:?}");
        drop(channel);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// What the spawner was told, waited for until `done` holds of it.
fn heard_until(
    heard: &Arc<Mutex<Vec<HarnessNotice>>>,
    done: impl Fn(&[HarnessNotice]) -> bool,
) -> Vec<HarnessNotice> {
    for _ in 0..600 {
        let now = heard.lock().expect("the list").clone();
        if done(&now) {
            return now;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!(
        "the notices never came: {:?}",
        heard.lock().expect("the list")
    );
}

#[test]
fn an_untested_version_and_an_exit_reach_the_spawner_as_notices() {
    let dir = scratch("notices");
    let heard = Arc::new(Mutex::new(Vec::new()));
    let hearing = Arc::clone(&heard);
    let spawner = LocalSpawner::new()
        .notices(move |notice| hearing.lock().expect("the list").push(notice))
        .into_object();
    let request = StartRequest::builder()
        .environment(
            [
                ("CLAUDE_CONFIG_DIR", dir.to_string_lossy().into_owned()),
                ("COQUI_ACP_FAKE_CLAUDE_VERSION", "9.9.9".to_owned()),
            ]
            .into_iter()
            .collect::<coqui_acp_api::Environment>(),
        )
        .build();
    let (channel, received, opened) = connect_through(&provider(), request, &dir, spawner);
    let session = opened["result"]["sessionId"].as_str().expect("a session");
    let version = heard_until(&heard, |all| {
        all.iter().any(|n| n.kind == NoticeKind::Notice)
    });
    let text = &version
        .iter()
        .find(|n| n.kind == NoticeKind::Notice)
        .expect("a version notice")
        .text;
    assert!(text.contains("9.9.9"), "{text}");
    channel
        .send(
            serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "session/prompt",
                "params": {"sessionId": session, "prompt": [{"type": "text", "text": "die"}]}})
            .to_string()
            .as_bytes(),
        )
        .expect("taken");
    let all = heard_until(&heard, |all| {
        all.iter().any(|n| n.kind == NoticeKind::Exited)
    });
    let exit = all
        .iter()
        .find(|n| n.kind == NoticeKind::Exited)
        .expect("an exit");
    assert!(
        exit.text.contains("exited") && !exit.text.contains("last output"),
        "{}",
        exit.text
    );
    let _ = answer_to(&received, 3);
    channel.close(0, "");
    drop(channel);
    let _ = std::fs::remove_dir_all(&dir);
}
