//! The contract other programs are built against: the kinds' hashes and description, the models'
//! keys and schemas, and the requirement names a harness matches on.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core,
    reason = "a test names what it uses from std"
)]

use std::path::PathBuf;

use coqui_acp_api::guatiao::{FromValue, Map, Schema, Value};
use coqui_acp_api::{
    Accepted, AcceptedSlot, AccountCatalog, AccountGrant, AccountKeeperVtable, AccountKindInfo,
    AccountLoss, AccountModelsQuery, AccountOffer, AccountProviderInfo, AccountProviderVtable,
    AccountRef, AccountRenewal, AccountUsage, AccountUsageQuery, AccountWatchVtable, AccountsLink,
    AcpHarnessVtable, Bucket, CacheLifetime, CapabilitiesSource, ChannelSinkVtable, ChannelVtable,
    Credentials, EndpointSlot, ErrorOutput, ExportPage, FileInfo, HarnessInfo, HarnessNotice,
    HistoryLoss, ImportReport, LimitHit, LinkState, LoginAnswer, LoginForm, LoginMethodInfo,
    LoginOutcome, LoginPrompterVtable, LoginRequest, ModelInfo, ModelLimits, ModelListing,
    ModelSpend, NAMES, NonDefault, NoticeKind, OpenUrl, ProcessExit, ProcessSpawnerVtable,
    RenewReport, RenewRequest, Requirement, SeedPoint, SessionCopy, SessionCopyRequest,
    SessionExport, SessionImport, SessionQuery, SessionRecordFile, SignedInCheck, SignedInQuery,
    SignedInState, SpawnSpec, SpawnedProcessVtable, SpawnerInfo, Spend, StandardSettings,
    StartRequest, Takes, TakesRenewed, TerminalSize, TurnFailure, UnknownKind, UsageReport,
    UsageSupport, WatchRequest,
};
use guatiao_serde::Serializable;
use serde_json::Value as Json;

fn file(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)
}

fn pretty(value: &Json) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("written");
    text.push('\n');
    text
}

/// Compares `fresh` with the committed file, writing it first when asked to.
fn committed(path: &str, fresh: &str) {
    let path = file(path);
    if std::env::var_os("COQUI_ACP_API_WRITE_KINDS").is_some() {
        std::fs::write(&path, fresh).expect("the file is written");
    }
    let committed = std::fs::read_to_string(&path).expect("the file is committed");
    assert!(committed == fresh, "regenerate {}", path.display());
}

/// The harness kind and every object kind its slots name, as one document, so a provider in another
/// language has every kind its `start` names.
fn rendered() -> String {
    let document = format!(
        "{{\"kinds\":[{},{},{},{},{},{},{},{},{}]}}",
        AcpHarnessVtable::description(),
        ChannelVtable::description(),
        ChannelSinkVtable::description(),
        ProcessSpawnerVtable::description(),
        SpawnedProcessVtable::description(),
        AccountKeeperVtable::description(),
        LoginPrompterVtable::description(),
        AccountProviderVtable::description(),
        AccountWatchVtable::description()
    );
    pretty(&serde_json::from_str(&document).expect("a kind's description is JSON"))
}

/// Regenerate with `COQUI_ACP_API_WRITE_KINDS=1 cargo test -p coqui-acp-api --test kinds`.
#[test]
fn the_committed_description_is_what_this_build_describes() {
    committed("include/coqui_acp_api.kinds.json", &rendered());
}

fn schema_of<T: Schema>() -> Json {
    let value = T::schema().expect("a model describes itself");
    serde_json::to_value(Serializable::from(&value)).expect("a schema is JSON")
}

/// Every model as `(name, schema)`, in the order the header lists them.
fn schemas() -> Vec<(&'static str, Json)> {
    vec![
        ("StartRequest", schema_of::<StartRequest>()),
        ("Requirement", schema_of::<Requirement>()),
        ("SessionQuery", schema_of::<SessionQuery>()),
        ("SessionImport", schema_of::<SessionImport>()),
        ("SessionExport", schema_of::<SessionExport>()),
        ("ExportPage", schema_of::<ExportPage>()),
        ("SpawnSpec", schema_of::<SpawnSpec>()),
        ("TerminalSize", schema_of::<TerminalSize>()),
        ("HarnessInfo", schema_of::<HarnessInfo>()),
        ("Takes", schema_of::<Takes>()),
        ("ModelListing", schema_of::<ModelListing>()),
        ("UnknownKind", schema_of::<UnknownKind>()),
        ("CapabilitiesSource", schema_of::<CapabilitiesSource>()),
        ("ModelInfo", schema_of::<ModelInfo>()),
        ("SessionRecordFile", schema_of::<SessionRecordFile>()),
        ("NonDefault", schema_of::<NonDefault>()),
        ("ImportReport", schema_of::<ImportReport>()),
        ("SeedPoint", schema_of::<SeedPoint>()),
        ("HistoryLoss", schema_of::<HistoryLoss>()),
        ("SpawnerInfo", schema_of::<SpawnerInfo>()),
        ("ProcessExit", schema_of::<ProcessExit>()),
        ("LinkState", schema_of::<LinkState>()),
        ("ErrorOutput", schema_of::<ErrorOutput>()),
        ("NoticeKind", schema_of::<NoticeKind>()),
        ("HarnessNotice", schema_of::<HarnessNotice>()),
        ("UsageReport", schema_of::<UsageReport>()),
        ("Bucket", schema_of::<Bucket>()),
        ("LimitHit", schema_of::<LimitHit>()),
        ("TurnFailure", schema_of::<TurnFailure>()),
        ("Spend", schema_of::<Spend>()),
        ("ModelSpend", schema_of::<ModelSpend>()),
        ("UsageSupport", schema_of::<UsageSupport>()),
        ("CacheLifetime", schema_of::<CacheLifetime>()),
        ("AccountsLink", schema_of::<AccountsLink>()),
        ("FileInfo", schema_of::<FileInfo>()),
        ("Credentials", schema_of::<Credentials>()),
        ("AccountGrant", schema_of::<AccountGrant>()),
        ("AccountRef", schema_of::<AccountRef>()),
        ("AccountCatalog", schema_of::<AccountCatalog>()),
        ("Accepted", schema_of::<Accepted>()),
        ("AcceptedSlot", schema_of::<AcceptedSlot>()),
        ("AccountKindInfo", schema_of::<AccountKindInfo>()),
        ("EndpointSlot", schema_of::<EndpointSlot>()),
        ("LoginMethodInfo", schema_of::<LoginMethodInfo>()),
        ("LoginRequest", schema_of::<LoginRequest>()),
        ("LoginOutcome", schema_of::<LoginOutcome>()),
        ("RenewRequest", schema_of::<RenewRequest>()),
        ("RenewReport", schema_of::<RenewReport>()),
        ("SessionCopyRequest", schema_of::<SessionCopyRequest>()),
        ("SessionCopy", schema_of::<SessionCopy>()),
        ("TakesRenewed", schema_of::<TakesRenewed>()),
        ("AccountRenewal", schema_of::<AccountRenewal>()),
        ("AccountLoss", schema_of::<AccountLoss>()),
        ("OpenUrl", schema_of::<OpenUrl>()),
        ("LoginForm", schema_of::<LoginForm>()),
        ("LoginAnswer", schema_of::<LoginAnswer>()),
        ("AccountProviderInfo", schema_of::<AccountProviderInfo>()),
        ("AccountOffer", schema_of::<AccountOffer>()),
        ("WatchRequest", schema_of::<WatchRequest>()),
        ("AccountUsageQuery", schema_of::<AccountUsageQuery>()),
        ("AccountModelsQuery", schema_of::<AccountModelsQuery>()),
        ("AccountUsage", schema_of::<AccountUsage>()),
        ("SignedInQuery", schema_of::<SignedInQuery>()),
        ("SignedInState", schema_of::<SignedInState>()),
        ("SignedInCheck", schema_of::<SignedInCheck>()),
        ("ModelLimits", schema_of::<ModelLimits>()),
    ]
}

/// Regenerated as the kinds are.
#[test]
fn the_committed_schemas_are_what_this_build_describes() {
    let document: serde_json::Map<String, Json> = schemas()
        .into_iter()
        .map(|(name, schema)| (name.to_owned(), schema))
        .collect();
    committed(
        "include/coqui_acp_api.schemas.json",
        &pretty(&Json::Object(document)),
    );
}

/// Adding, removing or renaming a key of a model breaks providers already built: a request model
/// refuses a key it does not declare, and an answer's reader drops one. This names every key, so
/// changing one is a decision.
#[test]
fn every_models_keys_are_pinned() {
    let pinned: [(&str, &[&str], &[&str]); 58] = [
        (
            "StartRequest",
            &[
                "account",
                "cache_lifetime",
                "environment",
                "model",
                "requirements",
                "working_roots",
            ],
            &[],
        ),
        (
            "AccountsLink",
            &["provider", "shared_settings"],
            &["provider"],
        ),
        ("Requirement", &["name", "value"], &["name"]),
        (
            "SessionQuery",
            &["environment", "session_id", "working_directory"],
            &["session_id", "working_directory"],
        ),
        (
            "SessionImport",
            &[
                "account",
                "environment",
                "history",
                "session_id",
                "working_directory",
            ],
            &["session_id", "working_directory"],
        ),
        (
            "SessionExport",
            &[
                "account",
                "after",
                "environment",
                "max_bytes",
                "session_id",
                "working_directory",
            ],
            &["session_id", "working_directory"],
        ),
        ("ExportPage", &["next", "text"], &["text"]),
        ("ImportReport", &["compacted", "losses", "seeded_from"], &[]),
        ("SeedPoint", &["digest", "line"], &["line"]),
        (
            "HistoryLoss",
            &["count", "detail", "kind"],
            &["count", "kind"],
        ),
        (
            "SpawnSpec",
            &[
                "args",
                "clear_environment",
                "cwd",
                "environment",
                "error_output",
                "program",
                "remove_environment",
                "terminal",
            ],
            &["program"],
        ),
        ("TerminalSize", &["cols", "rows"], &["cols", "rows"]),
        (
            "HarnessInfo",
            &[
                "accounts",
                "cache_choices",
                "cache_lifetime",
                "model",
                "resumes_wider",
                "takes",
                "title",
                "usage",
                "versions",
            ],
            &["title", "versions"],
        ),
        (
            "Takes",
            &[
                "additional_directories",
                "audio",
                "embedded_context",
                "images",
                "load",
                "mcp_http",
                "mcp_sse",
                "resume",
                "system_prompt",
            ],
            &[],
        ),
        (
            "ModelListing",
            &[
                "known",
                "models",
                "signed_out",
                "unknown_because",
                "unknown_kind",
            ],
            &["known"],
        ),
        (
            "ModelInfo",
            &[
                "capabilities",
                "capabilities_from",
                "default_effort",
                "description",
                "efforts",
                "id",
                "is_default",
                "limits",
                "name",
                "resolved",
                "version",
            ],
            &["id"],
        ),
        (
            "ModelLimits",
            &[
                "audio_in_formats",
                "audio_out_formats",
                "context_tokens",
                "dimensions",
                "dimensions_adjustable",
                "max_audio_bytes",
                "max_input_tokens",
                "max_output_tokens",
                "styles",
                "voices",
            ],
            &[],
        ),
        (
            "SessionRecordFile",
            &["format", "path"],
            &["format", "path"],
        ),
        (
            "NonDefault",
            &["default", "setting", "value"],
            &["default", "setting", "value"],
        ),
        (
            "SpawnerInfo",
            &[
                "arch",
                "ends_with_host",
                "files",
                "kills_escaped",
                "local",
                "os",
                "separate_error",
                "survives_link_loss",
                "terminal",
            ],
            &["arch", "local", "os"],
        ),
        ("ProcessExit", &["code", "running", "signal"], &["running"]),
        ("LinkState", &["drops", "up"], &["drops", "up"]),
        ("HarnessNotice", &["kind", "text"], &["kind", "text"]),
        (
            "UsageReport",
            &[
                "account",
                "buckets",
                "limit",
                "observed_at",
                "read_failure",
                "revision",
                "sources",
                "spend",
                "supported",
                "unsupported_because",
            ],
            &["observed_at", "revision", "supported"],
        ),
        (
            "Bucket",
            &[
                "evidence",
                "group",
                "id",
                "label",
                "limit",
                "model_names",
                "models",
                "observed_at",
                "refill",
                "remaining",
                "source",
                "status",
                "unit",
                "used",
            ],
            &[
                "id",
                "models",
                "observed_at",
                "refill",
                "source",
                "status",
                "unit",
            ],
        ),
        (
            "LimitHit",
            &[
                "bucket",
                "continuable",
                "kind",
                "observed_at",
                "resets_at",
                "retry_after",
                "source",
                "text",
                "text_ids",
                "text_indexes",
            ],
            &["observed_at", "source"],
        ),
        (
            "TurnFailure",
            &["details", "http_status", "kind", "message", "name"],
            &["message"],
        ),
        (
            "Spend",
            &[
                "by_model",
                "cache_read",
                "cache_write",
                "cost_micro_usd",
                "input",
                "output",
                "reasoning",
                "session_id",
            ],
            &["cache_read", "cache_write", "input", "output", "session_id"],
        ),
        (
            "ModelSpend",
            &[
                "cache_read",
                "cache_write",
                "cost_micro_usd",
                "input",
                "model",
                "output",
            ],
            &["cache_read", "cache_write", "input", "model", "output"],
        ),
        (
            "UsageSupport",
            &["needs_session", "needs_turn", "sources", "spend"],
            &[],
        ),
        ("FileInfo", &["len", "modified_ms"], &["len", "modified_ms"]),
        (
            "AccountGrant",
            &[
                "credentials",
                "id",
                "kind",
                "provides",
                "revision",
                "settings",
                "state_dir",
            ],
            &["id", "kind"],
        ),
        (
            "AccountRef",
            &[
                "id",
                "kind",
                "provides",
                "revision",
                "settings",
                "state_dir",
            ],
            &["id", "kind"],
        ),
        (
            "AccountCatalog",
            &[
                "accepts",
                "credential_variables",
                "kinds",
                "logins",
                "secret_variables",
            ],
            &[],
        ),
        ("Accepted", &["slots", "standard"], &["standard"]),
        (
            "AcceptedSlot",
            &[
                "base_url_setting",
                "base_url_variable",
                "credential",
                "dir_variable",
                "file",
                "kind",
                "settings",
                "variable",
            ],
            &["credential", "kind"],
        ),
        (
            "AccountKindInfo",
            &[
                "description",
                "endpoints",
                "history_portable",
                "id",
                "key",
                "notices",
                "provides",
                "renews",
                "rotates",
                "settings",
                "state_dir",
                "takes_renewed",
                "title",
            ],
            &["id", "title"],
        ),
        ("EndpointSlot", &["default", "key", "purpose"], &["purpose"]),
        (
            "LoginMethodInfo",
            &[
                "description",
                "id",
                "inputs",
                "produces",
                "remote",
                "steps",
                "title",
            ],
            &["id", "produces", "title"],
        ),
        (
            "LoginRequest",
            &["inputs", "method", "settings", "state_dir", "timeout_ms"],
            &["method", "state_dir"],
        ),
        (
            "LoginOutcome",
            &[
                "checked",
                "credentials",
                "expires_at",
                "kind",
                "label",
                "settings",
            ],
            &["kind"],
        ),
        ("RenewRequest", &["account"], &["account"]),
        ("SessionCopyRequest", &["account"], &["account"]),
        (
            "SessionCopy",
            &["credentials", "expires_at"],
            &["credentials"],
        ),
        (
            "RenewReport",
            &["credentials", "expires_at", "not_renewed_because"],
            &[],
        ),
        (
            "AccountRenewal",
            &[
                "credentials",
                "expires_at",
                "from_revision",
                "id",
                "sequence",
            ],
            &["credentials", "from_revision", "id", "sequence"],
        ),
        (
            "AccountLoss",
            &["id", "reason", "sequence"],
            &["id", "reason", "sequence"],
        ),
        ("OpenUrl", &["expires_ms", "url", "user_code"], &["url"]),
        ("LoginForm", &["schema", "title"], &["title"]),
        ("LoginAnswer", &["secrets", "values"], &[]),
        ("AccountProviderInfo", &["description", "title"], &["title"]),
        ("AccountOffer", &["kinds", "local", "logins", "usage"], &[]),
        ("WatchRequest", &["account"], &["account"]),
        (
            "AccountUsageQuery",
            &["account", "environment"],
            &["account"],
        ),
        (
            "AccountModelsQuery",
            &["account", "environment"],
            &["account"],
        ),
        (
            "AccountUsage",
            &[
                "account",
                "buckets",
                "observed_at",
                "revision",
                "sources",
                "supported",
                "unsupported_because",
            ],
            &["observed_at", "revision", "supported"],
        ),
        ("SignedInQuery", &["environment"], &[]),
        (
            "SignedInCheck",
            &["reason", "state", "variable"],
            &["state"],
        ),
    ];
    let schemas = schemas();
    assert_eq!(pinned.len(), 58);
    for (name, keys, required) in pinned {
        let schema = &schemas
            .iter()
            .find(|(n, _)| *n == name)
            .expect("every pinned model has a schema")
            .1;
        let mut found: Vec<&str> = schema["properties"]
            .as_object()
            .expect("a model is an object")
            .keys()
            .map(String::as_str)
            .collect();
        found.sort_unstable();
        assert_eq!(found, keys, "{name}'s keys");
        let mut needed: Vec<&str> = schema["required"]
            .as_array()
            .map(|r| r.iter().filter_map(Json::as_str).collect())
            .unwrap_or_default();
        needed.sort_unstable();
        assert_eq!(needed, required, "{name}'s required keys");
        assert_eq!(schema["additionalProperties"], false, "{name} is sealed");
    }
    assert_eq!(
        schemas
            .iter()
            .find(|(n, _)| *n == "ErrorOutput")
            .expect("described")
            .1["enum"],
        serde_json::json!(["separate", "merged", "discarded"])
    );
    assert_eq!(
        schemas
            .iter()
            .find(|(n, _)| *n == "CacheLifetime")
            .expect("described")
            .1["enum"],
        serde_json::json!(["default", "off", "short", "long"])
    );
    assert_eq!(
        schemas
            .iter()
            .find(|(n, _)| *n == "UnknownKind")
            .expect("described")
            .1["enum"],
        serde_json::json!(["not_installed", "failed"])
    );
    assert_eq!(
        schemas
            .iter()
            .find(|(n, _)| *n == "NoticeKind")
            .expect("described")
            .1["enum"],
        serde_json::json!(["exited", "notice", "fault"])
    );
}

/// What a host sends a provider refuses a key it does not declare, so an older provider never
/// starts without a narrowing a newer host added.
#[test]
fn a_request_with_a_key_nobody_declared_is_refused() {
    let mut start = Map::new();
    start.set("narrower_than_you_know", true);
    assert!(StartRequest::from_value(&Value::from(start)).is_err());
    let mut requirement = Map::new();
    requirement.set("name", "read_only");
    requirement.set("scope", "everything");
    assert!(Requirement::from_value(&Value::from(requirement)).is_err());
    let mut query = Map::new();
    query.set("session_id", "0f8fad5b-d9cb-469f-a165-70867728950e");
    query.set("working_directory", "/");
    query.set("history", true);
    assert!(SessionQuery::from_value(&Value::from(query)).is_err());
    let mut import = Map::new();
    import.set("session_id", "0f8fad5b-d9cb-469f-a165-70867728950e");
    import.set("working_directory", "/");
    import.set("history_format", "another");
    assert!(SessionImport::from_value(&Value::from(import)).is_err());
    let mut export = Map::new();
    export.set("session_id", "0f8fad5b-d9cb-469f-a165-70867728950e");
    export.set("working_directory", "/");
    export.set("page", 2);
    assert!(SessionExport::from_value(&Value::from(export)).is_err());
    let mut spec = Map::new();
    spec.set("program", "sh");
    spec.set("sandbox", "strict");
    assert!(SpawnSpec::from_value(&Value::from(spec)).is_err());
    let grant = |extra: Option<(&str, bool)>| {
        let mut grant = Map::new();
        grant.set("id", "account-1");
        grant.set("kind", "harness-login");
        if let Some((key, value)) = extra {
            grant.set(key, value);
        }
        Value::from(grant)
    };
    assert!(AccountGrant::from_value(&grant(None)).is_ok());
    assert!(AccountGrant::from_value(&grant(Some(("plaintext", true)))).is_err());
    assert!(AccountRef::from_value(&grant(Some(("credentials", true)))).is_err());
    let mut login = Map::new();
    login.set("method", "subscription");
    login.set("state_dir", "/tmp/login");
    assert!(LoginRequest::from_value(&Value::from(login.clone())).is_ok());
    login.set("browser", "firefox");
    assert!(LoginRequest::from_value(&Value::from(login)).is_err());
    let mut renew = Map::new();
    renew.set("account", grant(None));
    renew.set("force", true);
    assert!(RenewRequest::from_value(&Value::from(renew)).is_err());
    let mut copy = Map::new();
    copy.set("account", grant(None));
    assert!(SessionCopyRequest::from_value(&Value::from(copy.clone())).is_ok());
    copy.set("lifetime_ms", 10);
    assert!(SessionCopyRequest::from_value(&Value::from(copy)).is_err());
    let mut watch = Map::new();
    watch.set("account", grant(None));
    assert!(WatchRequest::from_value(&Value::from(watch.clone())).is_ok());
    watch.set("interval_ms", 10);
    assert!(WatchRequest::from_value(&Value::from(watch)).is_err());
    let mut account_usage = Map::new();
    account_usage.set("account", grant(None));
    assert!(AccountUsageQuery::from_value(&Value::from(account_usage.clone())).is_ok());
    account_usage.set("session_id", "0f8fad5b-d9cb-469f-a165-70867728950e");
    assert!(AccountUsageQuery::from_value(&Value::from(account_usage)).is_err());
    let mut account_models = Map::new();
    account_models.set("account", grant(None));
    assert!(AccountModelsQuery::from_value(&Value::from(account_models.clone())).is_ok());
    account_models.set("filter", "all");
    assert!(AccountModelsQuery::from_value(&Value::from(account_models)).is_err());
}

/// Tokens a session or a run spent are ACP's, never an account's: the account's usage has no field
/// for them, and a report that names one is not read.
#[test]
fn an_accounts_usage_has_no_place_for_a_sessions_tokens() {
    let schema = schema_of::<AccountUsage>();
    let keys: Vec<&str> = schema["properties"]
        .as_object()
        .expect("a model is an object")
        .keys()
        .map(String::as_str)
        .collect();
    assert!(
        !keys.contains(&"spend") && !keys.contains(&"limit"),
        "{keys:?}"
    );
    let mut report = Map::new();
    report.set("supported", true);
    report.set("revision", 1_u64);
    report.set("observed_at", 0_i64);
    assert!(AccountUsage::from_value(&Value::from(report.clone())).is_ok());
    let plain = AccountUsage::from_value(&Value::from(report.clone())).expect("read");
    // An answer's reader skips a key it does not know, so a session's tokens are dropped, never kept.
    report.set("spend", true);
    assert_eq!(
        AccountUsage::from_value(&Value::from(report)).expect("read"),
        plain
    );
}

/// A credential is a secret wherever it crosses: its schema says so, for `redact` and forms, and
/// its `Debug` names the keys and never a value.
#[test]
fn every_credential_is_marked_sensitive() {
    for (name, schema) in schemas() {
        for key in ["credentials", "secrets"] {
            if let Some(credentials) = schema["properties"].get(key) {
                assert_eq!(credentials["x-sensitive"], true, "{name}.{key}");
                assert_eq!(credentials["writeOnly"], true, "{name}.{key}");
                assert_eq!(
                    credentials["additionalProperties"]["type"], "string",
                    "{name}.{key}"
                );
            }
        }
    }
    let grant = AccountGrant::new("account-1", "kind")
        .credentials(Credentials::from_iter([("api_key", "do-not-print-me")]));
    let shown = format!("{grant:?} {:?}", grant.credentials.expose());
    assert!(!shown.contains("do-not-print-me"), "{shown}");
    assert!(shown.contains("api_key"), "{shown}");
}

/// An account's settings may hold a secret: the `Debug` of everything that carries them names them
/// and shows no value.
#[test]
fn no_debug_text_holds_a_settings_value() {
    let mut settings = Map::new();
    settings.set("base_url", "https://host.example/?key=do-not-print-me");
    let settings = Value::from(settings);
    let grant = AccountGrant::new("account-1", "kind").settings(settings.clone());
    let request = LoginRequest::new("method", "/tmp/login").settings(settings.clone());
    let mut outcome = LoginOutcome::new("kind", Credentials::new());
    outcome.settings = settings;
    for shown in [
        format!("{grant:?}"),
        format!("{:?}", grant.reference()),
        format!("{request:?}"),
        format!("{outcome:?}"),
    ] {
        assert!(!shown.contains("do-not-print-me"), "{shown}");
        assert!(shown.contains("base_url"), "{shown}");
    }
    let shown = format!(
        "{:?}",
        AccountGrant::new("account-1", "kind").settings(Value::from("do-not-print-me"))
    );
    assert!(!shown.contains("do-not-print-me"), "{shown}");
    let mut applied = StandardSettings::default();
    applied.base_url = Some("https://host.example/?key=do-not-print-me".into());
    let shown = format!("{applied:?}");
    assert!(!shown.contains("do-not-print-me"), "{shown}");
}

/// The answers to a sign-in may hold a password: the `Debug` of the request names them and shows no
/// value.
#[test]
fn no_debug_text_holds_a_sign_ins_answers() {
    let mut inputs = Map::new();
    inputs.set("password", "do-not-print-me");
    let request = LoginRequest::new("password", "/tmp/login").inputs(Value::from(inputs));
    let shown = format!("{request:?}");
    assert!(!shown.contains("do-not-print-me"), "{shown}");
    assert!(shown.contains("\"password\""), "{shown}");
}

/// A grant and a catalog read back as they were written, credentials included.
#[test]
fn a_grant_crosses_whole() {
    use coqui_acp_api::guatiao::ToValue;
    let grant = AccountGrant::new("account-1", "echo-login")
        .credentials(Credentials::from_iter([("auth_file", "{}")]))
        .state_dir("/tmp/account-1")
        .revision(7);
    let value = grant.to_value().expect("written");
    assert_eq!(AccountGrant::from_value(&value).expect("read"), grant);
    let bare = Map::new();
    assert!(
        AccountGrant::from_value(&Value::from(bare)).is_err(),
        "a grant needs an id and a kind"
    );
}

/// The environment is a secret wherever it crosses: its schema says so, for `redact` and forms.
#[test]
fn every_environment_is_marked_sensitive() {
    for (name, schema) in schemas() {
        if let Some(environment) = schema["properties"].get("environment") {
            assert_eq!(environment["x-sensitive"], true, "{name}");
            assert_eq!(environment["writeOnly"], true, "{name}");
            assert_eq!(
                environment["additionalProperties"]["type"], "string",
                "{name}"
            );
        }
    }
}

/// Changing a slot, a model's name or a kind's name breaks every built provider. This names the
/// numbers, so doing that is a decision.
#[test]
fn the_kinds_hashes_are_pinned() {
    assert_eq!(AcpHarnessVtable::FLOOR_HASH, HARNESS_HASH);
    assert_eq!(ChannelVtable::FLOOR_HASH, CHANNEL_HASH);
    assert_eq!(ChannelSinkVtable::FLOOR_HASH, SINK_HASH);
    assert_eq!(ProcessSpawnerVtable::FLOOR_HASH, SPAWNER_HASH);
    assert_eq!(SpawnedProcessVtable::FLOOR_HASH, PROCESS_HASH);
    assert_eq!(AccountKeeperVtable::FLOOR_HASH, KEEPER_HASH);
    assert_eq!(LoginPrompterVtable::FLOOR_HASH, PROMPTER_HASH);
    assert_eq!(AccountProviderVtable::FLOOR_HASH, ACCOUNT_PROVIDER_HASH);
    assert_eq!(AccountWatchVtable::FLOOR_HASH, ACCOUNT_WATCH_HASH);
}

const HARNESS_HASH: u32 = 2434889077;
const CHANNEL_HASH: u32 = 3787630980;
const SINK_HASH: u32 = 4115266557;
const SPAWNER_HASH: u32 = 4038904472;
const PROCESS_HASH: u32 = 3306532587;
const KEEPER_HASH: u32 = 708146915;
const PROMPTER_HASH: u32 = 2606822037;
const ACCOUNT_PROVIDER_HASH: u32 = 1302121229;
const ACCOUNT_WATCH_HASH: u32 = 589148782;

const HASHES: [(&str, u32); 9] = [
    ("acp_harness", HARNESS_HASH),
    ("channel", CHANNEL_HASH),
    ("channel_sink", SINK_HASH),
    ("process_spawner", SPAWNER_HASH),
    ("spawned_process", PROCESS_HASH),
    ("account_keeper", KEEPER_HASH),
    ("login_prompter", PROMPTER_HASH),
    ("account_provider", ACCOUNT_PROVIDER_HASH),
    ("account_watch", ACCOUNT_WATCH_HASH),
];

#[test]
fn the_api_header_says_those_hashes() {
    let header = std::fs::read_to_string(file("AGENTS.md")).expect("the header ships");
    for (kind, hash) in HASHES {
        assert!(
            header.contains(&hash.to_string()),
            "AGENTS.md lacks {kind}'s {hash}"
        );
    }
}

#[test]
fn the_python_kinds_carry_those_hashes() {
    let module = std::fs::read_to_string(file("python/coqui_acp_api_kinds.py"))
        .expect("the Python kinds are committed");
    for (kind, hash) in HASHES {
        assert!(
            module.contains(&format!("kind=\"{kind}\", floor_hash={hash}")),
            "python/coqui_acp_api_kinds.py lacks {kind} at {hash}: regenerate it"
        );
    }
}

/// A harness matches these as text, in every language: renaming one breaks every harness.
#[test]
fn the_requirement_names_are_pinned() {
    assert_eq!(
        NAMES,
        [
            "read_only",
            "no_commands",
            "answer_only",
            "no_project_settings",
            "no_project_mcp",
            "mcp_only",
            "files_under",
            "read_only_paths",
            "denied_paths",
            "network",
            "sandboxed_scripts",
            "only_skills",
        ]
    );
    let header = std::fs::read_to_string(file("AGENTS.md")).expect("the header ships");
    for name in NAMES {
        assert!(
            header.contains(&format!("`{name}`")),
            "AGENTS.md lacks {name}"
        );
    }
}

#[test]
fn a_kind_description_without_key_reads_as_not_a_key_and_the_builder_sets_it() {
    let mut older = Map::new();
    older.set("id", "a-login");
    older.set("title", "A login");
    let read =
        AccountKindInfo::from_value(&Value::from(older)).expect("an older description reads");
    assert!(!read.key);
    assert!(!AccountKindInfo::new("a", "A").key);
    let key = AccountKindInfo::new("k", "K").key(true);
    assert!(key.key);
    let written = coqui_acp_api::guatiao::ToValue::to_value(&key).expect("it writes");
    let again = AccountKindInfo::from_value(&written).expect("it reads back");
    assert!(again.key);
}

#[test]
fn mcp_only_is_a_name_with_no_value_that_round_trips() {
    use coqui_acp_api::{MCP_ONLY, Narrowing};
    assert_eq!(MCP_ONLY, "mcp_only");
    let requirement = Requirement::from(Narrowing::McpOnly);
    assert_eq!(requirement, Requirement::new("mcp_only"));
    assert_eq!(requirement.narrowing(), Ok(Narrowing::McpOnly));
    let both = Narrowing::read_all(&[Requirement::new("no_project_mcp"), requirement])
        .expect("both at once");
    assert_eq!(both, [Narrowing::NoProjectMcp, Narrowing::McpOnly]);
    assert!(
        Requirement::with_value("mcp_only", "x")
            .narrowing()
            .is_err()
    );
}
