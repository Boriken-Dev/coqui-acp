//! The Pi provider, held to the `acp_harness` kind against a stand-in for `pi --mode rpc`.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a test names what it uses from std"
)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc;

use coqui_acp_api::contract::Contract;
use coqui_acp_api::guatiao::library::{Object, ProviderError, Registry};
use coqui_acp_api::guatiao::{Map, Secret, Status, Value};
use coqui_acp_api::{
    AcpHarness, ChannelSink, ProcessSpawner, READ_ONLY, Requirement, SpawnSpec, SpawnedProcess,
    SpawnerInfo, StartRequest,
};
use coqui_acp_harness::{ConnectionSettings, LocalSpawner, Mode};
use coqui_acp_pi::{PiProvider, ProviderSettings};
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
        .join(format!("fake_pi{}", std::env::consts::EXE_SUFFIX))
        .to_string_lossy()
        .into_owned()
}

fn library() -> PathBuf {
    profile().join("examples").join(format!(
        "{}pi_provider{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("coqui-acp-pi-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

fn provider() -> PiProvider {
    PiProvider::new(ProviderSettings {
        executable: fake(),
        ..ProviderSettings::default()
    })
}

struct Sink(mpsc::Sender<serde_json::Value>);

impl ChannelSink for Sink {
    fn receive(&mut self, bytes: &[u8]) -> Result<(), ProviderError> {
        let _ = self.0.send(serde_json::from_slice(bytes).expect("JSON"));
        Ok(())
    }

    fn closed(&mut self, _status: u32, _reason: &str) {}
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
        .env_remove("PI_CODING_AGENT_DIR")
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
    let mut registry = Registry::new("coqui-acp-pi-tests", "1.0");
    registry
        .load_file(&library())
        .expect("the library loads once cargo built it");
    let mut settings = Map::new();
    settings.set("executable", Value::from(fake().as_str()));
    let harness = registry
        .offer::<dyn AcpHarness>("pi")
        .expect("the library offers it")
        .expect("its table is this kind")
        .instantiate(&Value::from(settings))
        .expect("the settings are taken");
    let outcome = Contract::new("pi")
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

#[test]
fn it_says_what_pi_takes_and_that_it_reports_no_usage() {
    let info = provider().describe().expect("described");
    assert_eq!(info.title, "Pi");
    assert_eq!(info.versions, vec![1, 2]);
    assert!(!info.usage.reports(), "Pi reports no allowances");
    assert!(
        info.cache_lifetime
            .is_some_and(|text| text.starts_with("ignored"))
    );
    assert!(
        info.cache_choices.is_empty(),
        "no lifetime, Off included, is offered"
    );
    assert!(info.takes.resume && info.takes.load && info.takes.images);
    assert!(
        !info.takes.mcp_http && !info.takes.mcp_sse,
        "Pi reads its MCP servers from its own configuration"
    );
    assert!(info.resumes_wider);
    let link = info.accounts.expect("it declares its account provider");
    assert_eq!(link.provider, "pi_accounts");
    assert_eq!(link.shared_settings, ["executable", "node", "script"]);
    let one = ProviderSettings {
        connection: ConnectionSettings {
            max_acp_version: 1,
            ..ConnectionSettings::default()
        },
        ..ProviderSettings::default()
    };
    assert_eq!(PiProvider::new(one).describe().unwrap().versions, vec![1]);
}

#[test]
fn nothing_is_held_and_each_requirement_is_refused_by_name() {
    let provider = provider();
    let refusal = |names: &[&str]| {
        provider
            .refusal(
                names.iter().map(|n| Requirement::new(*n)).collect(),
                Secret::default(),
                None,
            )
            .expect("answered")
    };
    assert!(refusal(&[READ_ONLY]).is_some_and(|why| why.contains("read_only")));
    assert!(refusal(&["no_commands"]).is_some_and(|why| why.contains("no_commands")));
    assert_eq!(refusal(&[]), None);
    let (sender, _received) = mpsc::channel();
    let started = provider.start(
        StartRequest::builder()
            .requirement(Requirement::new(READ_ONLY))
            .build(),
        spawner(),
        Sink(sender).into_object(),
    );
    assert!(matches!(started, Err(error) if error.status == Status::GUATIAO_ERR_UNSUPPORTED));
}

/// A spawner that says its programs run elsewhere.
struct Remote(Object<dyn ProcessSpawner>);

impl ProcessSpawner for Remote {
    fn notice(&self, notice: coqui_acp_api::HarnessNotice) -> Result<(), ProviderError> {
        self.0.notice(notice)
    }

    fn describe(&self) -> Result<SpawnerInfo, ProviderError> {
        let mut info = self.0.describe()?;
        info.local = false;
        Ok(info)
    }

    fn spawn(&self, spec: SpawnSpec) -> Result<Object<dyn SpawnedProcess>, ProviderError> {
        self.0.spawn(spec)
    }

    fn write_file(
        &self,
        path: &str,
        bytes: Secret<coqui_acp_api::SecretBytes>,
        private: bool,
    ) -> Result<(), ProviderError> {
        self.0.write_file(path, bytes, private)
    }

    fn read_file(
        &self,
        path: &str,
        max_bytes: u64,
    ) -> Result<Secret<coqui_acp_api::SecretBytes>, ProviderError> {
        self.0.read_file(path, max_bytes)
    }

    fn file_info(&self, path: &str) -> Result<Option<coqui_acp_api::FileInfo>, ProviderError> {
        self.0.file_info(path)
    }

    fn remove_file(&self, path: &str) -> Result<(), ProviderError> {
        self.0.remove_file(path)
    }
}

/// Starts a connection on `request`, opens one session in `dir` and closes it, so that the stand-in has logged its start.
fn open_session(provider: &PiProvider, request: StartRequest, dir: &std::path::Path) {
    let (sender, received) = mpsc::channel();
    let channel = provider
        .start(request, spawner(), Sink(sender).into_object())
        .expect("it starts");
    let answer = |id: u64| loop {
        let message = received
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("an answer");
        if message["id"] == id && message.get("method").is_none() {
            break message;
        }
    };
    channel
        .send(
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1}})
                .to_string()
                .as_bytes(),
        )
        .expect("taken");
    answer(1);
    channel
        .send(
            serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "session/new",
                "params": {"cwd": dir.to_string_lossy(), "mcpServers": []}})
            .to_string()
            .as_bytes(),
        )
        .expect("taken");
    let opened = answer(2);
    assert!(opened["result"]["sessionId"].is_string(), "{opened}");
    channel.close(0, "");
}

#[test]
fn a_starts_model_is_the_model_pi_is_started_with_over_the_configured_one() {
    for (configured, asked, expected) in [
        (None, Some("stub/stub-fast"), Some("stub/stub-fast")),
        (
            Some("stub/stub-think"),
            Some("stub/stub-fast"),
            Some("stub/stub-fast"),
        ),
        (Some("stub/stub-think"), None, Some("stub/stub-think")),
        (None, None, None),
    ] {
        let dir = scratch("model");
        let log = dir.join("start.jsonl");
        let mut builder = StartRequest::builder().environment(
            [
                ("PI_CODING_AGENT_DIR", dir.to_string_lossy().into_owned()),
                ("COQUI_ACP_FAKE_PI_LOG", log.to_string_lossy().into_owned()),
            ]
            .into_iter()
            .collect::<coqui_acp_api::Environment>(),
        );
        if let Some(model) = asked {
            builder = builder.model(model);
        }
        let provider = PiProvider::new(ProviderSettings {
            executable: fake(),
            model: configured.map(str::to_string),
            // The scratch directory lies under the home this test runs in.
            allow_credential_roots: true,
            ..ProviderSettings::default()
        });
        open_session(&provider, builder.build(), &dir);
        let text = std::fs::read_to_string(&log).expect("the stand-in logged its start");
        let started: serde_json::Value =
            serde_json::from_str(text.lines().last().expect("a start")).expect("a log line");
        let args: Vec<&str> = started["args"]
            .as_array()
            .expect("arguments")
            .iter()
            .filter_map(|arg| arg.as_str())
            .collect();
        let at = args.iter().position(|arg| *arg == "--model");
        assert_eq!(
            at.map(|at| args[at + 1]),
            expected,
            "{configured:?} {asked:?}: {args:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_spawner_that_runs_programs_elsewhere_is_refused_because_the_gate_is_a_local_file() {
    let (sender, _received) = mpsc::channel();
    let Err(error) = provider().start(
        StartRequest::new(),
        Remote(spawner()).into_object(),
        Sink(sender).into_object(),
    ) else {
        panic!("a remote spawner was taken");
    };
    assert_eq!(error.status, Status::GUATIAO_ERR_UNSUPPORTED);
    assert!(
        error.message().contains("permission gate"),
        "{}",
        error.message()
    );
}

#[test]
fn it_lists_the_account_kinds_it_moved_from_the_stdio_provider_and_no_login() {
    let catalog = provider().accounts().expect("listed");
    let ids: Vec<&str> = catalog.kinds.iter().map(|k| k.id.as_str()).collect();
    assert_eq!(ids, ["harness-login", "pi-api-key", "pi-oauth"]);
    assert!(
        catalog.logins.is_empty(),
        "Pi signs in only inside its terminal"
    );
    let key = catalog.kind("pi-api-key").expect("listed");
    assert!(key.state_dir && !key.rotates && !key.renews);
    let oauth = catalog.kind("pi-oauth").expect("listed");
    assert!(oauth.state_dir && oauth.rotates && !oauth.renews);
    assert!(
        catalog
            .credential_variables
            .iter()
            .any(|name| name == "PI_CODING_AGENT_DIR")
    );
    assert!(
        catalog
            .credential_variables
            .iter()
            .any(|name| name == "ANTHROPIC_API_KEY")
    );
}

#[test]
#[cfg(not(feature = "history"))]
fn an_import_and_an_export_answer_unsupported_with_a_reason_without_the_history_feature() {
    use coqui_acp_api::{SessionExport, SessionImport};

    let provider = provider();
    let imported = provider.import_session(
        SessionImport::new("3a3a3a3a-3a3a-4a3a-8a3a-3a3a3a3a3a3a", "/w", ""),
        spawner(),
    );
    assert!(matches!(imported, Err(error) if error.status == Status::GUATIAO_ERR_UNSUPPORTED));
    let exported = provider.export_session(
        SessionExport::new("3a3a3a3a-3a3a-4a3a-8a3a-3a3a3a3a3a3a", "/w"),
        spawner(),
    );
    assert!(matches!(exported, Err(error) if error.status == Status::GUATIAO_ERR_UNSUPPORTED));
}

fn settings_from(text: &str) -> Result<ProviderSettings, guatiao_serde::Error> {
    json::from_str_as::<ProviderSettings>(text, Presentation::new())
}

#[test]
fn the_settings_are_read_by_id_and_a_mode_that_is_none_is_refused() {
    let settings = settings_from(r#"{"executable": "p", "mode": "accept_edits", "modes": ["plan", "bypass"], "allow_bypass": true}"#)
        .expect("read");
    assert_eq!(settings.mode, Some(Mode::AcceptEdits));
    assert_eq!(
        settings.connection.modes,
        Some(vec![Mode::Plan, Mode::Bypass])
    );
    assert!(settings_from(r#"{"mode": "yolo"}"#).is_err());
    assert_eq!(settings_from("{}").unwrap().executable, "pi");
}

#[test]
fn node_and_script_are_settings_and_the_program_is_the_node() {
    let settings = settings_from(r#"{"node": "/n/node", "script": "/p/cli.js"}"#).expect("read");
    assert_eq!(settings.node.as_deref(), Some("/n/node"));
    assert_eq!(settings.script.as_deref(), Some("/p/cli.js"));
    assert_eq!(settings.executable, "pi");
    let none = settings_from("{}").unwrap();
    assert!(none.node.is_none() && none.script.is_none());
    let provider = PiProvider::new(settings);
    assert_eq!(provider.program().unwrap().as_deref(), Some("/n/node"));
}
