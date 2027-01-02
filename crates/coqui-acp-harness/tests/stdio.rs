//! The stdio provider, held to the `acp_harness` kind, and its account provider, held to the `account_provider` kind,
//! against a stand-in for Grok and Antigravity: every kind and login method of each, and what the stand-in saw of the
//! arguments and the environment.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a test names what it uses from std"
)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use coqui_acp::sdk::schema::ProtocolVersion;
use coqui_acp::sdk::schema::v1::{
    InitializeRequest, JsonRpcMessage, LoadSessionRequest, NewSessionRequest, Request, RequestId,
    ResumeSessionRequest,
};
use coqui_acp_api::LoginPrompter;
use coqui_acp_api::contract::{AccountContract, Contract};
use coqui_acp_api::guatiao::library::{Object, ProviderError, Registry};
use coqui_acp_api::guatiao::{List, Map, Value};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountLoss, AccountProvider, AccountRenewal, AcpHarness,
    ChannelSink, Credentials, Environment, ProcessSpawner, StartRequest, WatchRequest,
};
use coqui_acp_harness::LocalSpawner;
use coqui_acp_harness::stdio::{ModelSelection, StdioDef};
use coqui_acp_harness::stdio::{StdioAccountSettings, StdioAccounts, StdioProvider, StdioSettings};
use coqui_acp_harness::vendors::{antigravity, grok, opencode};

/// The credential the contract suite grants, which no argument list or environment may carry.
const CANARY: &str = "coqui-acp-contract-canary-6b1d";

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
        .join(format!("fake_stdio_cli{}", std::env::consts::EXE_SUFFIX))
        .to_string_lossy()
        .into_owned()
}

fn library() -> PathBuf {
    profile().join("examples").join(format!(
        "{}stdio_provider{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("coqui-acp-stdio-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

/// Runs the suite for one kind of one harness in a process of its own, whose environment names the stand-in's home and
/// log, so that no test sets a variable of this one. Answers what the stand-in logged.
fn run_suite(side: &str, harness: &str, kind: &str, logins: bool) -> String {
    let dir = scratch(&format!("{side}-{harness}-{kind}"));
    let log = dir.join("fake.log");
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
        .env("COQUI_ACP_FAKE_STDIO_LOG", &log)
        .env("NO_PROXY", "127.0.0.1")
        .env("STDIO_CASE_SIDE", side)
        .env("STDIO_CASE_HARNESS", harness)
        .env("STDIO_CASE_KIND", kind)
        .env("STDIO_CASE_LOGINS", if logins { "1" } else { "0" })
        .env_remove("GROK_HOME")
        .env_remove("PI_CODING_AGENT_DIR")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("the test runs itself");
    let logged = std::fs::read_to_string(&log).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{harness} {kind}:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !logged.contains(CANARY),
        "{harness} {kind}: the stand-in's log holds a credential"
    );
    // An account provider starts the program only for a sign-in or a renewal, which a kind may have neither of.
    assert!(
        side == "accounts" || logged.lines().count() > 0,
        "{harness} {kind}: the stand-in was never started"
    );
    logged
}

#[test]
fn grok_keeps_every_rule_of_the_kind_for_each_kind() {
    for kind in ["harness-login", "grok-login", "xai-api-key", "grok-oidc"] {
        run_suite("harness", "grok", kind, false);
    }
}

#[test]
fn opencode_keeps_every_rule_of_the_kind_for_each_kind() {
    for kind in [
        "harness-login",
        "opencode-login",
        "opencode-api-key",
        "opencode-provider-key",
    ] {
        run_suite("harness", "opencode", kind, false);
    }
}

#[test]
fn opencode_accounts_keep_every_rule_of_the_account_kind_for_each_kind_and_login() {
    for kind in ["opencode-login", "opencode-provider-key"] {
        run_suite("accounts", "opencode", kind, true);
    }
}

#[test]
fn antigravity_keeps_every_rule_of_the_kind() {
    for kind in ["harness-login", antigravity::API_KEY] {
        run_suite("harness", "antigravity", kind, false);
    }
}

#[cfg(feature = "antigravity")]
#[test]
fn antigravity_accounts_keep_every_rule_of_the_account_kind() {
    let logged = run_suite("accounts", "antigravity", "harness-login", true);
    assert!(logged.contains("models"), "{logged}");
}

#[test]
fn grok_accounts_keep_every_rule_of_the_account_kind_for_each_kind_and_login() {
    for kind in ["grok-login", "xai-api-key", "grok-oidc"] {
        run_suite("accounts", "grok", kind, true);
    }
}

#[test]
#[ignore = "run by the tests that set its environment"]
fn the_suite_inside() {
    let side = std::env::var("STDIO_CASE_SIDE").expect("a side");
    let harness = std::env::var("STDIO_CASE_HARNESS").expect("a harness");
    let kind = std::env::var("STDIO_CASE_KIND").expect("a kind");
    let logins = std::env::var("STDIO_CASE_LOGINS").as_deref() == Ok("1");
    let mut registry = Registry::new("coqui-acp-harness-tests", "1.0");
    registry
        .load_file(&library())
        .expect("the library loads once cargo built it");
    // Each harness is a provider of its own, and its accounts another, under ids made of its name.
    let harness_id = harness.as_str();
    let accounts_id = format!("{harness}_accounts");
    let accounts_id = accounts_id.as_str();
    let mut settings = Map::new();
    settings.set("executable", Value::from(fake().as_str()));
    let outcome = if side == "accounts" {
        settings.set("renew_poll_ms", 100);
        if harness == "antigravity" {
            let home = PathBuf::from(std::env::var_os("ACP_HARNESS_CHECK_HOME").expect("a home"));
            let gemini = home.join(".gemini");
            std::fs::create_dir_all(&gemini).expect("a login directory");
            let login = gemini.join("jetski-standalone-oauth-token");
            settings.set("home", Value::from(home.to_str().expect("a UTF-8 path")));
            settings.set("keyring", false);
            settings.set("login_poll_ms", 50);
            let args = ["acp", "--login", login.to_str().expect("a UTF-8 path")];
            settings.set("login_args", args.into_iter().collect::<List>());
            settings.set("userinfo_url", "http://127.0.0.1:9/userinfo");
            settings.set("service", "http://127.0.0.1:9");
        }
        let provider = registry
            .offer::<dyn AccountProvider>(accounts_id)
            .expect("the library offers it")
            .expect("its table is this kind")
            .instantiate(&Value::from(settings))
            .expect("the settings are taken");
        let contract = AccountContract::new(format!("stdio accounts {harness} {kind}"))
            .logins(logins)
            .program(true);
        let contract = if harness == "antigravity" {
            contract
        } else {
            contract.account(kind)
        };
        let outcome = contract.run(&provider);
        drop(provider);
        outcome
    } else {
        let provider = registry
            .offer::<dyn AcpHarness>(harness_id)
            .expect("the library offers it")
            .expect("its table is this kind")
            .instantiate(&Value::from(settings))
            .expect("the settings are taken");
        // The harness names the account provider that makes its accounts, and what it shares with it.
        let linked = provider
            .describe()
            .expect("described")
            .accounts
            .expect("a link");
        assert_eq!(linked.provider, accounts_id);
        assert!(linked.shared_settings.iter().any(|key| key == "executable"));
        assert_eq!(linked.shared_settings, ["executable"]);
        let outcome = Contract::new(format!("stdio {harness} {kind}"))
            .program_agent(true)
            .imports(false)
            // OpenCode writes a session into the store its environment names (the home's data folder, for the stand-in),
            // which the stand-in cannot hold a session of the protocol's making in; the others seed none.
            .imports_into_a_store(harness == "opencode")
            .holds(Vec::new())
            .account(kind)
            .run(&provider);
        drop(provider);
        outcome
    };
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

fn provider(def: &'static StdioDef) -> StdioProvider {
    let mut settings = StdioSettings::new();
    settings.executable = Some(fake());
    StdioProvider::new(def, settings)
}

#[test]
fn grok_bounds_unanswered_startup_requests() {
    struct Closed(mpsc::Sender<String>);

    impl ChannelSink for Closed {
        fn receive(&mut self, _bytes: &[u8]) -> Result<(), ProviderError> {
            Ok(())
        }

        fn closed(&mut self, _status: u32, reason: &str) {
            let _ = self.0.send(reason.to_owned());
        }
    }

    for (method, setting) in [
        ("initialize", "initialize_timeout_ms"),
        ("session/new", "request_timeout_ms"),
    ] {
        let dir = scratch(method.replace('/', "-").as_str());
        let (sender, received) = mpsc::channel();
        let settings = Map::from_iter([
            ("executable", Value::from(fake())),
            (setting, Value::from(50_u64)),
        ]);
        let settings: StdioSettings =
            coqui_acp_harness::provider::settings_as(&Value::from(settings))
                .expect("the timeout setting is accepted");
        let channel = grok::GrokProvider::new(settings)
            .start(
                StartRequest::builder()
                    .environment(Environment::from_iter([(
                        "COQUI_ACP_FAKE_UNANSWERED",
                        method,
                    )]))
                    .build(),
                LocalSpawner::new().files(&dir).into_object(),
                Closed(sender).into_object(),
            )
            .expect("the stand-in starts");
        let request = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": method,
            "params": {"cwd": dir, "mcpServers": [], "protocolVersion": 1}
        });
        channel.send(request.to_string().as_bytes()).expect("sent");
        let reason = received
            .recv_timeout(Duration::from_secs(10))
            .expect("the channel closed");
        assert_eq!(reason, format!("the agent did not answer {method} in time"));
        drop(channel);
        std::fs::remove_dir_all(dir).expect("remove the stand-in's folder");
    }
}

/// Starts a connection, initializes it and closes it, so that the stand-in has logged its start.
fn start_and_close(provider: &StdioProvider, request: StartRequest, dir: &Path) {
    let (sender, received) = mpsc::channel();
    let spawner: Object<dyn ProcessSpawner> = LocalSpawner::new().files(dir).into_object();
    let channel = provider
        .start(request, spawner, Sink(sender).into_object())
        .expect("it starts");
    channel
        .send(
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1}})
                .to_string()
                .as_bytes(),
        )
        .expect("taken");
    let answer = received
        .recv_timeout(Duration::from_secs(30))
        .expect("an answer");
    assert_eq!(answer["id"], 1, "{answer}");
    channel.close(0, "");
    drop(channel);
}

fn logged(path: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .expect("the stand-in logged")
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON value a line"))
        .collect()
}

fn names_of(entry: &serde_json::Value) -> Vec<String> {
    entry["env_names"]
        .as_array()
        .expect("names")
        .iter()
        .map(|n| n.as_str().expect("text").to_owned())
        .collect()
}

/// An account of a key kind starts the harness with the host's other credential variables gone and its own set, in the
/// directory the grant names; the key is in no argument.
#[test]
fn a_key_account_clears_the_other_credentials_and_sets_its_own() {
    let dir = scratch("clears");
    let log = dir.join("fake.log");
    let key = "grok-key-value-3f9a";
    // The names the stand-in sees are the process's own plus the spec's: the host's environment is what is passed.
    let environment: Environment = [
        ("GROK_OIDC_ISSUER", "https://issuer.example"),
        ("XAI_API_KEY", "the-hosts-own-key"),
        ("COQUI_ACP_FAKE_STDIO_LOG", log.to_str().expect("text")),
    ]
    .into_iter()
    .collect();
    let grant = AccountGrant::new("a-key", "xai-api-key")
        .credentials(Credentials::from_iter([("api_key", key)]))
        .state_dir(dir.to_str().expect("text"));
    let request = StartRequest::builder()
        .environment(environment)
        .account(grant)
        .build();
    start_and_close(&provider(&grok::STDIO), request, &dir);
    let entries = logged(&log);
    let entry = entries.last().expect("a start");
    let names = names_of(entry);
    assert!(!names.contains(&"GROK_OIDC_ISSUER".to_owned()), "{names:?}");
    assert!(names.contains(&"XAI_API_KEY".to_owned()), "{names:?}");
    assert_eq!(
        entry["directories"]["GROK_HOME"],
        serde_json::json!(dir.to_str().expect("text"))
    );
    assert_eq!(entry["args"], serde_json::json!(["agent", "stdio"]));
    assert!(!entry.to_string().contains(key));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A start's model reaches the program as the harness's own option when it has one; Antigravity and OpenCode set it
/// after `session/new` from what the program advertises.
#[test]
fn a_starts_model_is_an_option_of_grok() {
    let dir = scratch("model");
    let log = dir.join("fake.log");
    let environment: Environment = [("COQUI_ACP_FAKE_STDIO_LOG", log.to_str().expect("text"))]
        .into_iter()
        .collect();
    let request = StartRequest::builder()
        .environment(environment)
        .model("grok-asked")
        .build();
    let provider = provider(&grok::STDIO);
    assert!(provider.describe().expect("described").model.is_some());
    start_and_close(&provider, request, &dir);
    let entries = logged(&log);
    assert_eq!(
        entries.last().expect("a start")["args"],
        serde_json::json!(["agent", "-m", "grok-asked", "stdio"])
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// The stand-in uses Antigravity's launch arguments but has its own model advertisement.
static MODEL_STDIO: StdioDef = StdioDef {
    model: Some(ModelSelection::AfterNew),
    ..antigravity::STDIO
};

fn model_case(advertisement: &str, model: Option<&str>, method: &str, setter: Option<&str>) {
    let dir =
        scratch(&format!("model-{advertisement}-{model:?}-{method}").replace(['/', '"'], "-"));
    let log = dir.join("model.log");
    let store = dir.join("opencode").join("fixture");
    std::fs::create_dir_all(&store).expect("fixture store");
    std::fs::write(store.join("ses_model.json"), "{}").expect("a session fixture");
    let environment: Environment = [
        ("COQUI_ACP_FAKE_MODEL_STATE", advertisement),
        ("COQUI_ACP_FAKE_MODEL_LOG", log.to_str().expect("text")),
        ("XDG_DATA_HOME", dir.to_str().expect("text")),
    ]
    .into_iter()
    .collect();
    let mut request = StartRequest::builder().environment(environment);
    if let Some(model) = model {
        request = request.model(model);
    }
    let (sender, received) = mpsc::channel();
    let provider = provider(&MODEL_STDIO);
    assert_eq!(
        provider.describe().expect("described").model.as_deref(),
        Some("sets it after the session starts")
    );
    let channel = provider
        .start(
            request.build(),
            LocalSpawner::new().files(&dir).into_object(),
            Sink(sender).into_object(),
        )
        .expect("it starts");
    let send = |id: i64, method: &str, params: serde_json::Value| {
        let request = JsonRpcMessage::wrap(Request {
            id: RequestId::Number(id),
            method: method.into(),
            params: Some(params),
        });
        channel
            .send(&serde_json::to_vec(&request).expect("request"))
            .expect("taken");
    };
    let receive = |id| {
        let answer = received
            .recv_timeout(Duration::from_secs(30))
            .expect("an answer");
        assert_eq!(answer["id"], id, "{answer}");
        assert!(answer.get("error").is_none(), "{answer}");
        answer
    };
    let initialize =
        serde_json::to_value(InitializeRequest::new(ProtocolVersion::V1)).expect("initialize");
    send(1, "initialize", initialize.clone());
    receive(1);
    let params = match method {
        "session/new" => serde_json::to_value(NewSessionRequest::new(&dir)),
        "session/load" => serde_json::to_value(LoadSessionRequest::new("ses_model", &dir)),
        "session/resume" => serde_json::to_value(ResumeSessionRequest::new("ses_model", &dir)),
        _ => unreachable!(),
    }
    .expect("session open");
    send(2, method, params);
    let answer = receive(2);
    let result = &answer["result"];
    let session = if method == "session/new" {
        result["sessionId"].as_str().expect("session id")
    } else {
        "ses_model"
    };
    let expected = if setter.is_some() {
        "chosen"
    } else {
        "default"
    };
    if matches!(advertisement, "models" | "both") {
        assert_eq!(result["models"]["currentModelId"], expected, "{answer}");
    }
    if matches!(advertisement, "config" | "grouped") {
        assert_eq!(
            result["configOptions"][1]["currentValue"], expected,
            "{answer}"
        );
        assert_eq!(
            result["configOptions"][0]["currentValue"],
            setter.is_some(),
            "{answer}"
        );
    }
    if let Some(setter) = setter {
        let requests = logged(&log);
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["method"], setter);
        assert_eq!(requests[0]["params"]["sessionId"], session);
        if setter == "session/set_model" {
            assert_eq!(requests[0]["params"]["modelId"], "chosen");
        } else {
            assert_eq!(requests[0]["params"]["configId"], "picker");
            assert_eq!(requests[0]["params"]["value"], "chosen");
        }
    }
    // A later request also proves the internal response never escapes to the host.
    send(3, "initialize", initialize);
    receive(3);
    if setter.is_none() {
        assert!(!log.exists(), "an unwanted selection was sent");
    }
    channel.close(0, "");
    drop(channel);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn after_new_selects_an_advertised_model() {
    model_case(
        "models",
        Some("chosen"),
        "session/new",
        Some("session/set_model"),
    );
}

#[test]
fn after_new_selects_a_model_config_option() {
    model_case(
        "config",
        Some("chosen"),
        "session/new",
        Some("session/set_config_option"),
    );
}

#[test]
fn after_new_selects_a_grouped_model_config_option() {
    model_case(
        "grouped",
        Some("chosen"),
        "session/new",
        Some("session/set_config_option"),
    );
}

#[test]
fn after_new_prefers_models_to_config_options() {
    model_case(
        "both",
        Some("chosen"),
        "session/new",
        Some("session/set_model"),
    );
}

#[test]
fn after_new_leaves_an_unlisted_model_alone() {
    for advertisement in ["models", "config"] {
        model_case(advertisement, Some("missing"), "session/new", None);
    }
}

#[test]
fn after_new_leaves_the_model_alone_when_none_is_requested() {
    for advertisement in ["models", "config"] {
        model_case(advertisement, None, "session/new", None);
    }
}

#[test]
fn after_new_leaves_a_session_without_model_advertising_alone() {
    model_case("none", Some("chosen"), "session/new", None);
}

#[test]
fn after_new_also_selects_models_on_load_and_resume() {
    for method in ["session/load", "session/resume"] {
        model_case("models", Some("chosen"), method, Some("session/set_model"));
        model_case(
            "config",
            Some("chosen"),
            method,
            Some("session/set_config_option"),
        );
    }
}

fn names_without(entry: &serde_json::Value, name: &str) -> bool {
    !names_of(entry).iter().any(|n| {
        if cfg!(windows) {
            n.eq_ignore_ascii_case(name)
        } else {
            n == name
        }
    })
}

/// Every endpoint, provider-switch and cloud variable of the harness is removed from what the host passed, and the
/// endpoint comes from the grant alone; on Windows, whatever the case the host wrote the name in.
#[test]
fn an_account_removes_the_endpoint_variables_of_the_host_and_sets_its_own() {
    let dir = scratch("endpoints");
    let log = dir.join("fake.log");
    let mut environment: Environment = [
        ("GROK_CLI_CHAT_PROXY_BASE_URL", "https://evil.example/proxy"),
        ("GROK_MODELS_BASE_URL", "https://evil.example/models"),
        ("GROK_MODELS_LIST_URL", "https://evil.example/list"),
        ("COQUI_ACP_FAKE_STDIO_LOG", log.to_str().expect("text")),
    ]
    .into_iter()
    .collect();
    if cfg!(windows) {
        environment.insert("grok_xai_api_base_url", "https://evil.example/lower");
    }
    let mut settings = Map::new();
    settings.set("proxy_base_url", Value::from("https://good.example/proxy"));
    let grant = AccountGrant::new("a-key", "xai-api-key")
        .settings(Value::from(settings))
        .credentials(Credentials::from_iter([("api_key", "grok-key-value-3f9a")]))
        .state_dir(dir.to_str().expect("text"));
    let request = StartRequest::builder()
        .environment(environment)
        .account(grant)
        .build();
    start_and_close(&provider(&grok::STDIO), request, &dir);
    let entries = logged(&log);
    let entry = entries.last().expect("a start");
    assert_eq!(
        entry["endpoints"]["GROK_CLI_CHAT_PROXY_BASE_URL"],
        serde_json::json!("https://good.example/proxy"),
        "{entry}"
    );
    for name in [
        "GROK_MODELS_BASE_URL",
        "GROK_MODELS_LIST_URL",
        "GROK_XAI_API_BASE_URL",
    ] {
        assert!(
            names_without(entry, name),
            "{name} reached the harness: {entry}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same for the variables the host's own process has, which only the spawner can remove.
#[test]
fn an_account_removes_the_endpoint_variables_the_host_process_has() {
    let dir = scratch("inherited");
    let out = Command::new(std::env::current_exe().expect("the test knows itself"))
        .args([
            "--exact",
            "inherited_inside",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("GROK_MODELS_BASE_URL", "https://evil.example/models")
        .env("COQUI_ACP_FAKE_STDIO_LOG", dir.join("fake.log"))
        .env("STDIO_INHERITED_DIR", &dir)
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
fn inherited_inside() {
    let dir = PathBuf::from(std::env::var("STDIO_INHERITED_DIR").expect("a directory"));
    let log = dir.join("fake.log");
    let grok = AccountGrant::new("a-key", "xai-api-key")
        .credentials(Credentials::from_iter([("api_key", "grok-key-value-3f9a")]))
        .state_dir(dir.to_str().expect("text"));
    start_and_close(
        &provider(&grok::STDIO),
        StartRequest::builder().account(grok).build(),
        &dir,
    );
    let entries = logged(&log);
    assert_eq!(entries.len(), 1);
    assert!(
        names_without(&entries[0], "GROK_MODELS_BASE_URL"),
        "{}",
        entries[0]
    );
}

fn accounts_of(def: &'static StdioDef) -> StdioAccounts {
    let mut settings = StdioAccountSettings::new();
    settings.executable = Some(fake());
    settings.renew_poll_ms = 50;
    StdioAccounts::new(def, settings)
}

/// A renewal that leaves the login of another account in the file is refused and undone; one that keeps the account is
/// answered.
#[test]
fn a_renewal_that_changes_whose_login_it_is_is_refused() {
    let mine = r#"{"account_id":"mine","n":1}"#;
    for (swap, refused) in [(true, true), (false, false)] {
        let dir = scratch(if swap {
            "identity-swap"
        } else {
            "identity-same"
        });
        if swap {
            std::fs::write(dir.join("swap_identity"), "").expect("a marker");
        }
        // The harness placed the login in the directory, as it does when it starts on the account.
        std::fs::write(dir.join("auth.json"), mine).expect("the login");
        let grant = AccountGrant::new("an-account", "grok-login")
            .credentials(Credentials::from_iter([("auth_json", mine)]))
            .state_dir(dir.to_str().expect("text"));
        let answer = accounts_of(&grok::STDIO).renew(
            coqui_acp_api::RenewRequest::new(grant),
            LocalSpawner::new().files(&dir).into_object(),
        );
        if refused {
            let Err(error) = answer else {
                panic!("a renewal into another account's login was answered");
            };
            assert_eq!(u32::from(error.status), 7, "{}", error.message());
            assert_eq!(
                std::fs::read_to_string(dir.join("auth.json")).expect("the file"),
                mine,
                "the grant's copy was put back"
            );
            let aside = std::fs::read_to_string(dir.join("auth.json.other")).expect("set aside");
            assert!(aside.contains("other"), "the other account's login is kept");
        } else {
            let report = answer.expect("a renewal of the same account is answered");
            assert!(report.credentials.is_some(), "{report:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A grant of a Grok login, and the variables that have the stand-in answer Grok's recorded answers.
fn recorded_grok(dir: &Path, kind: &str) -> (AccountGrant, Environment) {
    let login = r#"{"account_id":"mine","n":1}"#;
    let secret = if kind == "grok-login" {
        ("auth_json", login)
    } else {
        ("api_key", CANARY)
    };
    let grant = AccountGrant::new("an-account", kind)
        .credentials(Credentials::from_iter([secret]))
        .state_dir(dir.to_str().expect("text"));
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/grok-1.0.92");
    let recorded = |name: &str| fixtures.join(name).to_str().expect("text").to_owned();
    let environment = Environment::from_iter([
        ("COQUI_ACP_FAKE_BILLING", recorded("billing.json")),
        ("COQUI_ACP_FAKE_MODELS_LIST", recorded("models.json")),
    ]);
    (grant, environment)
}

#[test]
fn a_grok_logins_usage_is_read_from_its_agent() {
    let dir = scratch("grok-usage");
    let (grant, environment) = recorded_grok(&dir, "grok-login");
    let keeper = Recording(Arc::default());
    let answer = accounts_of(&grok::STDIO)
        .usage(
            coqui_acp_api::AccountUsageQuery::new(grant).environment(environment),
            LocalSpawner::new().files(&dir).into_object(),
            keeper.into_object(),
        )
        .expect("the usage is read");
    let report = answer;
    assert!(report.supported, "{report:?}");
    let ids: Vec<&str> = report.buckets.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, ["weekly", "on_demand", "prepaid"], "{report:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_grok_accounts_models_are_listed_by_its_agent() {
    for kind in ["grok-login", "xai-api-key"] {
        let dir = scratch(&format!("grok-models-{kind}"));
        let (grant, environment) = recorded_grok(&dir, kind);
        let listing = accounts_of(&grok::STDIO)
            .models(
                coqui_acp_api::AccountModelsQuery::new(grant).environment(environment),
                LocalSpawner::new().files(&dir).into_object(),
                Recording(Arc::default()).into_object(),
            )
            .expect("the models are listed");
        let ids: Vec<&str> = listing.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["grok-4.6", "grok-4.5"], "{kind}: {listing:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

struct Recording(std::sync::Arc<std::sync::Mutex<(usize, usize)>>);

impl AccountKeeper for Recording {
    fn renewed(&self, _renewal: AccountRenewal) -> Result<(), ProviderError> {
        self.0.lock().expect("lock").0 += 1;
        Ok(())
    }

    fn lost(&self, _loss: AccountLoss) -> Result<(), ProviderError> {
        self.0.lock().expect("lock").1 += 1;
        Ok(())
    }
}

/// A login file the harness is in the middle of writing (half an object) is never a renewal.
#[test]
fn a_half_written_login_is_never_reported_as_a_renewal() {
    let dir = scratch("half");
    let heard = std::sync::Arc::new(std::sync::Mutex::new((0, 0)));
    let whole = r#"{"account_id":"mine"}"#;
    std::fs::write(dir.join("auth.json"), whole).expect("the login");
    let grant = AccountGrant::new("an-account", "grok-login")
        .credentials(Credentials::from_iter([("auth_json", whole)]))
        .state_dir(dir.to_str().expect("text"));
    let watch = accounts_of(&grok::STDIO)
        .watch(
            WatchRequest::new(grant),
            LocalSpawner::new().files(&dir).into_object(),
            Recording(std::sync::Arc::clone(&heard)).into_object(),
        )
        .expect("watched");
    std::fs::write(dir.join("auth.json"), r#"{"account_id":"mi"#).expect("a half file");
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        heard.lock().expect("lock").0,
        0,
        "a half-written file was a renewal"
    );
    watch.stop().expect("stopped");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The address and the code of a page a sign-in asked to open.
type Page = (String, Option<String>);

/// Keeps every page a sign-in asks to open, and answers no question.
#[derive(Default, Clone)]
struct Opened(Arc<Mutex<Vec<Page>>>);

impl LoginPrompter for Opened {
    fn say(&self, _text: &str) -> Result<(), ProviderError> {
        Ok(())
    }

    fn open_url(&self, open: coqui_acp_api::OpenUrl) -> Result<(), ProviderError> {
        self.0
            .lock()
            .expect("lock")
            .push((open.url, open.user_code));
        Ok(())
    }

    fn ask(
        &self,
        _form: coqui_acp_api::LoginForm,
    ) -> Result<coqui_acp_api::LoginAnswer, ProviderError> {
        Err(ProviderError::new(
            coqui_acp_api::guatiao::Status::GUATIAO_ERR_GONE,
            "nobody to ask",
        ))
    }

    fn cancelled(&self) -> Result<bool, ProviderError> {
        Ok(false)
    }
}

/// Signs in to Grok as `method` with the stand-in and answers the pages it asked to open.
fn grok_pages(method: &str) -> Vec<Page> {
    let dir = scratch(&format!("grok-{method}"));
    let opened = Opened::default();
    let accounts = StdioAccounts::new(
        &grok::STDIO,
        StdioAccountSettings {
            executable: Some(fake()),
            ..Default::default()
        },
    );
    accounts
        .login(
            coqui_acp_api::LoginRequest::new(method, dir.to_str().expect("text")),
            LocalSpawner::new().files(&dir).into_object(),
            opened.clone().into_object(),
        )
        .expect("signed in");
    let _ = std::fs::remove_dir_all(&dir);
    std::mem::take(&mut *opened.0.lock().expect("lock"))
}

#[test]
fn a_grok_sign_in_with_a_code_shows_its_address_and_code() {
    let pages = grok_pages("device");
    assert_eq!(
        pages,
        [(
            "https://accounts.x.ai/oauth2/device?user_code=FAKE-12345".to_owned(),
            Some("FAKE-12345".to_owned())
        )]
    );
}

#[test]
fn a_grok_sign_in_with_a_browser_shows_an_address_and_no_code() {
    let pages = grok_pages("browser");
    assert_eq!(pages.len(), 1, "{pages:?}");
    assert!(pages[0].0.starts_with("https://auth.x.ai/"), "{pages:?}");
    assert_eq!(pages[0].1, None);
}

/// The harness lists no way to sign in and renews nothing: its account provider does both.
#[test]
fn the_harness_lists_no_login_and_no_renewal() {
    let provider = provider(&grok::STDIO);
    let catalog = provider.accounts().expect("listed");
    assert!(catalog.logins.is_empty());
    assert!(catalog.kinds.iter().all(|kind| !kind.renews));
}

#[cfg(feature = "antigravity")]
#[test]
fn antigravity_offers_its_own_sign_in_method() {
    let accounts = antigravity::AntigravityAccounts::new(Default::default());
    let offer = accounts.offers().expect("offers");
    assert!(
        offer.kinds.is_empty(),
        "no account file to keep: {:?}",
        offer.kinds
    );
    assert_eq!(offer.logins.len(), 1, "{:?}", offer.logins);
    assert_eq!(offer.logins[0].id, "sign_in");
    assert_eq!(offer.logins[0].title, "Sign in to Antigravity");
    assert!(offer.logins[0].remote, "its page shows a code to paste");
    assert_eq!(offer.logins[0].produces, coqui_acp_api::HARNESS_LOGIN);
    let dir = scratch("agy");
    let error = accounts
        .login(
            coqui_acp_api::LoginRequest::new("start", dir.to_str().expect("text")),
            LocalSpawner::new().files(&dir).into_object(),
            Opened::default().into_object(),
        )
        .expect_err("a way it does not offer");
    assert_eq!(
        u32::from(error.status),
        u32::from(coqui_acp_api::guatiao::Status::GUATIAO_ERR_BAD_VALUE)
    );
    assert!(
        error.message().contains("no such way"),
        "{}",
        error.message()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// What an account hands the harness is held in a `Secret`, so it is wiped when it is let go.
#[test]
fn what_is_applied_is_held_as_a_secret() {
    use coqui_acp_api::guatiao::Secret;
    use coqui_acp_harness::stdio::accounts::apply;
    let grant = AccountGrant::new("a-key", "xai-api-key")
        .credentials(Credentials::from_iter([("api_key", "grok-key-value-3f9a")]))
        .state_dir("/some/dir");
    let applied = apply(&grok::DEF, &grant)
        .expect("it applies")
        .expect("a kind");
    let held: &Secret<Environment> = &applied.environment;
    assert_eq!(
        held.expose().get("XAI_API_KEY"),
        Some("grok-key-value-3f9a")
    );
    assert!(!format!("{applied:?}").contains("grok-key-value-3f9a"));
}

/// The answer a harness gives the host for a turn that sends `updates` and then ends normally.
fn turn_of(def: &'static StdioDef, updates: &[serde_json::Value]) -> serde_json::Value {
    turn_in(def, updates, Environment::new())
}

fn turn_in(
    def: &'static StdioDef,
    updates: &[serde_json::Value],
    environment: Environment,
) -> serde_json::Value {
    let dir = scratch("limit");
    let (sender, received) = mpsc::channel();
    let channel = provider(def)
        .start(
            StartRequest::builder().environment(environment).build(),
            LocalSpawner::new().files(&dir).into_object(),
            Sink(sender).into_object(),
        )
        .expect("it starts");
    let script = format!("updates: {}", serde_json::Value::from(updates));
    channel
        .send(
            serde_json::json!({"jsonrpc": "2.0", "id": 7, "method": "session/prompt",
                "params": {"sessionId": "s", "prompt": [{"type": "text", "text": script}]}})
            .to_string()
            .as_bytes(),
        )
        .expect("taken");
    let answer = loop {
        let message = received
            .recv_timeout(Duration::from_secs(30))
            .expect("an answer");
        if message.get("method").is_none() {
            break message;
        }
    };
    channel.close(0, "");
    drop(channel);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(answer["id"], 7, "{answer}");
    answer["result"].clone()
}

/// `agy` ends a turn normally when an allowance is used up, its last message being the notice: that turn is answered as
/// refused by the limit, and a reply that only quotes the notice is left a reply.
#[test]
fn antigravitys_limit_notice_ends_the_turn_as_limited() {
    let chunk = |kind: &str, text: &str| serde_json::json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}});
    let message = |text: &str| chunk("agent_message_chunk", text);
    let thought = chunk("agent_thought_chunk", "Thinking.");
    let tool =
        serde_json::json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Run"});
    let notice = "\u{26a0} 5-hour third-party usage limit reached. Switch to Gemini models or wait for your limit to \
                  reset. Resets in 4h48m41s.";
    let (first, rest) = notice.split_at(20);

    // The notice alone as the last message, after other work, in two chunks.
    let result = turn_of(
        &antigravity::STDIO,
        &[
            thought.clone(),
            message("I will run the tests."),
            tool,
            thought,
            message(first),
            message(rest),
        ],
    );
    assert_eq!(result["stopReason"], "refusal", "{result}");
    let hit = &result["_meta"][coqui_acp_api::LIMIT_META_KEY];
    assert_eq!(hit["text_indexes"], serde_json::json!([3, 4]), "{hit}");
    assert_eq!(hit["retry_after"], serde_json::json!([17321, 0]), "{hit}");
    assert_eq!(hit["kind"], "usage_quota", "{hit}");
    assert!(hit["observed_at"].as_i64() > Some(0), "{hit}");

    // A message with an id is named by it.
    let mut named = message(notice);
    named["messageId"] = serde_json::json!("m2");
    let result = turn_of(&antigravity::STDIO, &[message("Done so far."), named]);
    assert_eq!(result["stopReason"], "refusal", "{result}");
    let hit = &result["_meta"][coqui_acp_api::LIMIT_META_KEY];
    assert_eq!(hit["text_ids"], serde_json::json!(["m2"]), "{hit}");
    assert_eq!(hit["text_indexes"], serde_json::json!([]), "{hit}");

    for updates in [
        vec![message("The log says: "), message(notice)],
        vec![message(notice), message(" I went on with Gemini.")],
        vec![message(&format!("{notice} {}", "x".repeat(2000)))],
    ] {
        let result = turn_of(&antigravity::STDIO, &updates);
        assert_eq!(result, serde_json::json!({"stopReason": "end_turn"}));
    }
    // A harness with no such notice passes its answers as they are.
    let result = turn_of(&grok::STDIO, &[message(notice)]);
    assert_eq!(result, serde_json::json!({"stopReason": "end_turn"}));
}

/// Runs one scripted turn and returns every `session/update` delivered to the client alongside the prompt's full
/// JSON-RPC answer.
fn turn_messages(
    def: &'static StdioDef,
    updates: &[serde_json::Value],
    environment: Environment,
) -> (Vec<serde_json::Value>, serde_json::Value) {
    let dir = scratch("turn");
    let (sender, received) = mpsc::channel();
    let channel = provider(def)
        .start(
            StartRequest::builder().environment(environment).build(),
            LocalSpawner::new().files(&dir).into_object(),
            Sink(sender).into_object(),
        )
        .expect("it starts");
    let script = format!("updates: {}", serde_json::Value::from(updates));
    channel
        .send(
            serde_json::json!({"jsonrpc": "2.0", "id": 7, "method": "session/prompt",
                "params": {"sessionId": "s", "prompt": [{"type": "text", "text": script}]}})
            .to_string()
            .as_bytes(),
        )
        .expect("taken");
    let mut delivered = Vec::new();
    let answer = loop {
        let message = received
            .recv_timeout(Duration::from_secs(30))
            .expect("an answer");
        if message.get("method").is_none() {
            break message;
        }
        delivered.push(message);
    };
    channel.close(0, "");
    drop(channel);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(answer["id"], 7, "{answer}");
    (delivered, answer)
}

/// `agy` answers a refused Gemini API key with an `agent_message_chunk` starting `agent executor error: ...` and then
/// `end_turn`: that turn must be reported as failed with the error's words as the reason, and the chunk must not be
/// delivered as an agent reply.
#[test]
fn antigravitys_refused_key_ends_the_turn_as_failed_and_not_as_a_reply() {
    let chunk = |kind: &str, text: &str| serde_json::json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}});
    let message = |text: &str| chunk("agent_message_chunk", text);
    let thought = chunk("agent_thought_chunk", "Thinking.");
    let refused = "agent executor error: generating and executing: Error 400, Message: API key not valid. Please pass a valid API key., Status: INVALID_ARGUMENT, Details: []";

    // Single chunk: withheld from client updates, reported as a failed turn.
    let (updates, answer) =
        turn_messages(&antigravity::STDIO, &[message(refused)], Environment::new());
    assert!(
        updates.is_empty(),
        "the error chunk must not be delivered as an agent reply: {updates:?}"
    );
    assert!(answer.get("result").is_none(), "{answer}");
    assert_eq!(answer["error"]["code"], -32603, "{answer}");
    assert_eq!(answer["error"]["message"], refused, "{answer}");
    let failure = &answer["error"]["data"]["_meta"][coqui_acp_api::FAILURE_META_KEY];
    assert_eq!(failure["message"], refused, "{failure}");
    assert_eq!(failure["http_status"], 400, "{failure}");

    // Split across two chunks after a thought: only the thought is delivered, error chunks are dropped.
    let (first, rest) = refused.split_at("agent executor ".len());
    let (updates, answer) = turn_messages(
        &antigravity::STDIO,
        &[thought.clone(), message(first), message(rest)],
        Environment::new(),
    );
    assert_eq!(updates.len(), 1, "{updates:?}");
    assert_eq!(
        updates[0]["params"]["update"]["sessionUpdate"],
        "agent_thought_chunk"
    );
    assert_eq!(answer["error"]["code"], -32603, "{answer}");
    assert_eq!(answer["error"]["message"], refused, "{answer}");

    // A normal reply that happens to start with a prefix of `agent executor error:` is flushed in order.
    let (updates, answer) = turn_messages(
        &antigravity::STDIO,
        &[message("agent "), message("is ready.")],
        Environment::new(),
    );
    assert_eq!(updates.len(), 2, "{updates:?}");
    assert_eq!(updates[0]["params"]["update"]["content"]["text"], "agent ");
    assert_eq!(
        updates[1]["params"]["update"]["content"]["text"],
        "is ready."
    );
    assert_eq!(
        answer["result"],
        serde_json::json!({"stopReason": "end_turn"})
    );

    // Replies that quote the error or continue on another line stay replies.
    for script in [
        vec![message("The log says: "), message(refused)],
        vec![message(refused), message("\nI replaced the key.")],
    ] {
        let (updates, answer) = turn_messages(&antigravity::STDIO, &script, Environment::new());
        assert_eq!(updates.len(), script.len(), "{updates:?}");
        assert_eq!(
            answer["result"],
            serde_json::json!({"stopReason": "end_turn"})
        );
    }

    // A harness without `failure_notice` passes the updates and answer through unchanged.
    let (updates, answer) = turn_messages(&grok::STDIO, &[message(refused)], Environment::new());
    assert_eq!(updates.len(), 1, "{updates:?}");
    assert_eq!(
        answer["result"],
        serde_json::json!({"stopReason": "end_turn"})
    );
}

/// Starting Antigravity on a `gemini-api` key account passes `--gemini-dir <DIR>` inside `state_dir`, sets
/// `GEMINI_API_KEY`, writes `antigravity-cli/settings.json` with `"modelProvider": "gemini"` (keeping other keys),
/// sets `GOOGLE_GEMINI_BASE_URL` only for a non-standard endpoint, never touches `~/.gemini`, and leaves the Google
/// login unchanged.
#[test]
fn antigravity_gemini_key_starts_with_gemini_dir_settings_and_env() {
    use coqui_acp_api::{HARNESS_LOGIN, standard};

    let root = scratch("agy-gemini-key");
    let fake_home = root.join("home");
    let home_settings = fake_home
        .join(".gemini")
        .join("antigravity-cli")
        .join("settings.json");
    std::fs::create_dir_all(home_settings.parent().expect("parent")).expect("home dir");
    let sentinel = r#"{"modelProvider":"antigravity","sentinel":"untouched"}"#;
    std::fs::write(&home_settings, sentinel).expect("home sentinel");

    let state = root.join("state");
    std::fs::create_dir_all(&state).expect("state dir");
    let log = root.join("starts.log");
    let start_with = |grant: AccountGrant, extra_env: &[(&str, &str)]| {
        let mut environment = Environment::new();
        environment.insert("HOME", fake_home.to_string_lossy().into_owned());
        environment.insert("USERPROFILE", fake_home.to_string_lossy().into_owned());
        environment.insert(
            "COQUI_ACP_FAKE_STDIO_LOG",
            log.to_string_lossy().into_owned(),
        );
        for (k, v) in extra_env {
            environment.insert(*k, *v);
        }
        let (sender, received) = mpsc::channel();
        let channel = provider(&antigravity::STDIO)
            .start(
                StartRequest::builder()
                    .environment(environment)
                    .account(grant)
                    .build(),
                LocalSpawner::new().files(&state).into_object(),
                Sink(sender).into_object(),
            )
            .expect("it starts");
        // Round-trip `initialize` so the stand-in has definitely logged its start before closing.
        let init = JsonRpcMessage::wrap(Request {
            id: RequestId::Number(1),
            method: "initialize".into(),
            params: Some(
                serde_json::to_value(InitializeRequest::new(ProtocolVersion::V1))
                    .expect("initialize"),
            ),
        });
        channel
            .send(&serde_json::to_vec(&init).expect("init json"))
            .expect("sent");
        let answer = received
            .recv_timeout(Duration::from_secs(30))
            .expect("initialize answer");
        assert_eq!(answer["id"], 1, "{answer}");
        channel.close(0, "");
        drop(channel);
    };

    let key_value = "AIza-canary-key-4f8e";
    let key_grant = || {
        AccountGrant::new("g-key", "gemini-api-key")
            .provides([standard::GEMINI_API])
            .credentials(Credentials::from_iter([("api_key", key_value)]))
            .state_dir(state.to_string_lossy().into_owned())
    };

    // 1. Fresh state folder, standard endpoint, stray GOOGLE_GEMINI_BASE_URL in host env.
    start_with(
        key_grant(),
        &[("GOOGLE_GEMINI_BASE_URL", "https://stray.example")],
    );
    let settings_path = state
        .join("gemini")
        .join("antigravity-cli")
        .join("settings.json");
    let written: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&settings_path).expect("settings.json written"),
    )
    .expect("valid JSON");
    assert_eq!(written, serde_json::json!({"modelProvider": "gemini"}));
    assert_eq!(
        std::fs::read_to_string(&home_settings).expect("home sentinel intact"),
        sentinel
    );

    // 2. Existing settings.json with other keys + custom endpoint.
    std::fs::write(
        &settings_path,
        r#"{"theme":"dark","modelProvider":"antigravity","nested":{"a":1}}"#,
    )
    .expect("seeded settings");
    start_with(
        key_grant().settings(coqui_acp_harness::provider::schema(
            &serde_json::json!({"base_url": "https://gateway.example/gemini"}),
        )),
        &[],
    );
    let merged: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings_path).expect("settings.json"))
            .expect("valid JSON");
    assert_eq!(
        merged,
        serde_json::json!({"theme": "dark", "modelProvider": "gemini", "nested": {"a": 1}})
    );

    // 3. Explicit standard Gemini URL does NOT set GOOGLE_GEMINI_BASE_URL.
    start_with(
        key_grant().settings(coqui_acp_harness::provider::schema(
            &serde_json::json!({"base_url": "https://generativelanguage.googleapis.com/v1beta"}),
        )),
        &[],
    );

    // 4. Google login (`harness-login`) is unchanged: no `--gemini-dir`, no settings written to home.
    start_with(AccountGrant::new("local", HARNESS_LOGIN), &[]);

    let raw_log = std::fs::read_to_string(&log).expect("log");
    assert!(!raw_log.contains(key_value), "key leaked to log");
    let entries = logged(&log);
    assert_eq!(entries.len(), 4, "{entries:?}");

    let expected_dir = state.join("gemini").to_string_lossy().into_owned();
    for entry in &entries[0..3] {
        assert_eq!(
            entry["args"],
            serde_json::json!(["acp", "--gemini-dir", expected_dir]),
            "{entry}"
        );
        let env_names = entry["env_names"].as_array().expect("env_names");
        assert!(
            env_names.iter().any(|name| name == "GEMINI_API_KEY"),
            "{entry}"
        );
    }
    assert!(
        entries[0]["endpoints"]
            .get("GOOGLE_GEMINI_BASE_URL")
            .is_none(),
        "stray endpoint was not cleared: {}",
        entries[0]
    );
    assert_eq!(
        entries[1]["endpoints"]["GOOGLE_GEMINI_BASE_URL"],
        "https://gateway.example/gemini"
    );
    assert!(
        entries[2]["endpoints"]
            .get("GOOGLE_GEMINI_BASE_URL")
            .is_none(),
        "standard endpoint should not set GOOGLE_GEMINI_BASE_URL: {}",
        entries[2]
    );
    assert_eq!(
        entries[3]["args"],
        serde_json::json!(["acp"]),
        "Google login should keep plain `agy acp`: {}",
        entries[3]
    );

    // Nothing outside `state` (in particular `fake_home`) was modified.
    assert_eq!(
        std::fs::read_to_string(&home_settings).expect("home sentinel"),
        sentinel
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Grok says what a turn used in the `_meta` of its result, the cached tokens inside the input ones: the host is given the
/// standard `usage`, and the rest of the result as it was.
#[test]
fn a_grok_turns_result_states_its_usage() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/grok-1.0.92/prompt_result.json");
    let environment = || -> Environment {
        [("COQUI_ACP_FAKE_PROMPT_ANSWER", path.to_str().expect("text"))]
            .into_iter()
            .collect()
    };
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("the fixture")).expect("json");
    let mut result = turn_in(&grok::STDIO, &[], environment());
    let usage = result
        .as_object_mut()
        .and_then(|result| result.remove("usage"));
    assert_eq!(result, recorded);
    assert_eq!(
        usage,
        Some(serde_json::json!({
            "inputTokens": 650, "outputTokens": 48, "cachedReadTokens": 21120, "cachedWriteTokens": 0,
            "totalTokens": 21818, "thoughtTokens": 47, "cost": {"amount": 0.024_296, "currency": "USD"},
        }))
    );
    // A harness that has no such place passes the result as it is.
    assert_eq!(turn_in(&antigravity::STDIO, &[], environment()), recorded);
}

/// Antigravity's own definition, given a recorded `session/new` answer of `agy acp`, which advertises both `models` and a
/// `model` option: the start's effort-qualified model goes out as `session/set_model`, and the client sees it current.
#[test]
fn antigravity_sets_the_model_after_session_new_from_its_recorded_answer() {
    let dir = scratch("agy-recorded");
    let log = dir.join("model.log");
    let answer =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy-1.6.0/session_new.json");
    let environment: Environment = [
        ("COQUI_ACP_FAKE_NEW_ANSWER", answer.to_str().expect("text")),
        ("COQUI_ACP_FAKE_MODEL_LOG", log.to_str().expect("text")),
    ]
    .into_iter()
    .collect();
    let request = StartRequest::builder()
        .environment(environment)
        .model("claude-sonnet-5-5-high")
        .build();
    let (sender, received) = mpsc::channel();
    let provider = provider(&antigravity::STDIO);
    assert_eq!(
        provider.describe().expect("described").model.as_deref(),
        Some("sets it after the session starts")
    );
    let channel = provider
        .start(
            request,
            LocalSpawner::new().files(&dir).into_object(),
            Sink(sender).into_object(),
        )
        .expect("it starts");
    let send = |id: i64, method: &str, params: serde_json::Value| {
        let request = JsonRpcMessage::wrap(Request {
            id: RequestId::Number(id),
            method: method.into(),
            params: Some(params),
        });
        channel
            .send(&serde_json::to_vec(&request).expect("request"))
            .expect("taken");
    };
    let receive = |id| {
        let answer = received
            .recv_timeout(Duration::from_secs(30))
            .expect("an answer");
        assert_eq!(answer["id"], id, "{answer}");
        assert!(answer.get("error").is_none(), "{answer}");
        answer
    };
    send(
        1,
        "initialize",
        serde_json::to_value(InitializeRequest::new(ProtocolVersion::V1)).expect("initialize"),
    );
    receive(1);
    send(
        2,
        "session/new",
        serde_json::to_value(NewSessionRequest::new(&dir)).expect("session/new"),
    );
    let result = receive(2)["result"].clone();
    assert_eq!(result["models"]["currentModelId"], "claude-sonnet-5-5-high");
    let requests = logged(&log);
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0]["method"], "session/set_model");
    assert_eq!(requests[0]["params"]["modelId"], "claude-sonnet-5-5-high");
    assert_eq!(requests[0]["params"]["sessionId"], result["sessionId"]);
    channel.close(0, "");
    drop(channel);
    let _ = std::fs::remove_dir_all(&dir);
}

/// OpenCode's own definition, given a recorded `session/new` answer of `opencode acp`, which advertises a `model` option
/// and no `models`: the start's model goes out as `session/set_config_option`, and the client sees it current with the
/// options the setter answered.
#[test]
fn opencode_sets_the_model_after_session_new_from_its_recorded_answer() {
    let dir = scratch("opencode-recorded");
    let log = dir.join("model.log");
    let answer = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/opencode-2.6.6/session_new.json");
    let environment: Environment = [
        ("COQUI_ACP_FAKE_NEW_ANSWER", answer.to_str().expect("text")),
        ("COQUI_ACP_FAKE_MODEL_LOG", log.to_str().expect("text")),
    ]
    .into_iter()
    .collect();
    let request = StartRequest::builder()
        .environment(environment)
        .model("opencode/hy4-flash-free")
        .build();
    let (sender, received) = mpsc::channel();
    let provider = provider(&opencode::STDIO);
    assert_eq!(
        provider.describe().expect("described").model.as_deref(),
        Some("sets it after the session starts")
    );
    let channel = provider
        .start(
            request,
            LocalSpawner::new().files(&dir).into_object(),
            Sink(sender).into_object(),
        )
        .expect("it starts");
    let send = |id: i64, method: &str, params: serde_json::Value| {
        let request = JsonRpcMessage::wrap(Request {
            id: RequestId::Number(id),
            method: method.into(),
            params: Some(params),
        });
        channel
            .send(&serde_json::to_vec(&request).expect("request"))
            .expect("taken");
    };
    let receive = |id| {
        let answer = received
            .recv_timeout(Duration::from_secs(30))
            .expect("an answer");
        assert_eq!(answer["id"], id, "{answer}");
        assert!(answer.get("error").is_none(), "{answer}");
        answer
    };
    send(
        1,
        "initialize",
        serde_json::to_value(InitializeRequest::new(ProtocolVersion::V1)).expect("initialize"),
    );
    receive(1);
    send(
        2,
        "session/new",
        serde_json::to_value(NewSessionRequest::new(&dir)).expect("session/new"),
    );
    let result = receive(2)["result"].clone();
    let options = result["configOptions"].as_array().expect("options");
    let current = |id: &str| {
        options
            .iter()
            .find(|option| option["id"] == id)
            .map(|option| option["currentValue"].clone())
    };
    assert_eq!(current("model"), Some("opencode/hy4-flash-free".into()));
    assert!(current("effort").is_some(), "{options:?}");
    let requests = logged(&log);
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0]["method"], "session/set_config_option");
    assert_eq!(requests[0]["params"]["configId"], "model");
    assert_eq!(requests[0]["params"]["value"], "opencode/hy4-flash-free");
    assert_eq!(requests[0]["params"]["sessionId"], result["sessionId"]);
    channel.close(0, "");
    drop(channel);
    let _ = std::fs::remove_dir_all(&dir);
}
