//! The Rust echo account provider, `examples/echo_account_provider.rs`, loaded from its file as a
//! host loads any provider and called as the kind, holds to the contract every `account_provider`
//! is held to, and the contract names each rule a provider breaks.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a test names what it uses from std"
)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use coqui_acp_api::contract::AccountContract;
use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::{Object, ProviderError, Registry};
use coqui_acp_api::guatiao::{Map, Value};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountModelsQuery, AccountOffer, AccountProvider,
    AccountProviderOffers, AccountProviderSlot, AccountRef, AccountUsage, AccountUsageQuery,
    AccountWatch, Credentials, Environment, HARNESS_LOGIN, LoginAnswer, LoginForm, LoginOutcome,
    LoginPrompter, LoginRequest, ModelInfo, ModelListing, OpenUrl, ProcessSpawner, RenewReport,
    RenewRequest, SessionCopyRequest, SignedInCheck, SignedInQuery, SignedInState, WatchRequest,
};

/// The profile folder, `target/<profile>`, which holds `examples/`. A test binary is in its `deps/`, or since Cargo 1.100
/// in its `build/<package>/<hash>/out/`.
fn profile() -> PathBuf {
    let tests = std::env::current_exe().expect("the test knows where it is");
    tests
        .ancestors()
        .skip(1)
        .find(|folder| folder.join("examples").is_dir())
        .expect("a test binary is below target/<profile>, which holds examples/")
        .to_path_buf()
}

/// The echo's library file, which `cargo test` builds beside the tests.
fn library() -> PathBuf {
    profile().join("examples").join(format!(
        "{}echo_account_provider{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ))
}

fn registry() -> Registry {
    let mut registry = Registry::new("coqui-acp-api-tests", "1.0");
    registry.load_file(&library()).unwrap_or_else(|error| {
        panic!("the library loads, once `cargo test` or `cargo build --examples` built it: {error}")
    });
    registry
}

fn instance(registry: &Registry, settings: Map) -> Arc<dyn AccountProvider> {
    let offer = registry
        .offer::<dyn AccountProvider>("echo_account_provider")
        .expect("the library offers it")
        .expect("its table is this crate's kind");
    Arc::new(
        offer
            .instantiate(&Value::from(settings))
            .expect("the settings fit the schema"),
    )
}

fn echo() -> (Registry, Arc<dyn AccountProvider>) {
    let registry = registry();
    let provider = instance(&registry, Map::new());
    (registry, provider)
}

#[test]
fn the_rust_echo_holds_to_the_contract() {
    let (_registry, provider) = echo();
    if let Err(failures) = AccountContract::new("the Rust echo").run(&*provider) {
        panic!("{failures}");
    }
}

#[test]
fn an_echo_with_no_logins_and_no_usage_holds_to_the_contract_run_that_way() {
    let registry = registry();
    let mut settings = Map::new();
    settings.set("logins", false);
    settings.set("usage", false);
    let provider = instance(&registry, settings);
    if let Err(failures) = AccountContract::new("the quiet echo")
        .logins(false)
        .run(&*provider)
    {
        panic!("{failures}");
    }
    // The same provider fails the default contract, which expects a login method.
    let failures = AccountContract::new("the quiet echo")
        .run(&*provider)
        .expect_err("a provider with no login method was held to offering one");
    assert!(
        failures.to_string().contains("lists no login method"),
        "{failures}"
    );
}

/// A host describes a configured provider by building an instance from its settings and asking it.
#[test]
fn a_configured_echo_describes_itself_as_configured() {
    let registry = registry();
    let mut settings = Map::new();
    settings.set("title", "Configured echo");
    let provider = instance(&registry, settings);
    assert_eq!(
        provider.describe().expect("described").title,
        "Configured echo"
    );
    let offer = registry
        .offer::<dyn AccountProvider>("echo_account_provider")
        .expect("the library offers it")
        .expect("its table is this crate's kind");
    let mut wrong = Map::new();
    wrong.set("titel", "a misspelled key");
    assert!(
        offer.instantiate(&Value::from(wrong)).is_err(),
        "a key the settings do not declare was taken"
    );
}

/// A provider that is the echo in everything but one rule it breaks.
struct Breaks {
    inner: Arc<dyn AccountProvider>,
    breaking: &'static str,
    /// A slot this one says it does not offer, as a provider built before the slot was added would.
    without: Option<AccountProviderSlot>,
    // Keeps the library loaded as long as the wrapper lives.
    _registry: Registry,
}

impl coqui_acp_api::AccountProviderWrapper for Breaks {
    const KNOWS: u32 = 0;

    fn inner(&self) -> &dyn AccountProvider {
        &*self.inner
    }

    fn has_slot(&self, slot: AccountProviderSlot) -> bool {
        self.without != Some(slot) && self.inner.has_slot(slot)
    }

    fn offers(&self) -> Result<AccountOffer, ProviderError> {
        let mut offer = self.inner.offers()?;
        if self.breaking == "provides nothing" {
            for kind in &mut offer.kinds {
                kind.provides.clear();
            }
        }
        if self.breaking == "usage for an unlisted kind" {
            offer.usage.push("no-such-kind".into());
        }
        if self.breaking == "ignores the account's standards" {
            let kind = offer
                .kinds
                .iter_mut()
                .find(|kind| kind.id == "echo-key")
                .expect("key kind");
            let mut schema =
                serde_json::to_value(guatiao_serde::Serializable::from(&kind.settings))
                    .expect("JSON schema");
            schema["properties"]["standards"] = serde_json::json!({
                "type": "array",
                "items": {"type": "string"},
                "x-provides": true
            });
            kind.settings = guatiao_serde::from_serde(schema).expect("Guatiao schema");
        }
        Ok(offer)
    }

    fn provides(&self, account: AccountRef) -> Result<Vec<String>, ProviderError> {
        match self.breaking {
            "provides what its kind does not say" => {
                let mut standards = self.inner.provides(account)?;
                standards.push("echo-extra".into());
                Ok(standards)
            }
            "provides nothing for a kind that provides" => Ok(Vec::new()),
            "provides for any kind" => Ok(vec!["echo-api".into()]),
            _ => self.inner.provides(account),
        }
    }

    fn login(
        &self,
        request: LoginRequest,
        spawner: Object<dyn ProcessSpawner>,
        prompter: Object<dyn LoginPrompter>,
    ) -> Result<LoginOutcome, ProviderError> {
        let mut outcome = self.inner.login(request, spawner, prompter)?;
        if self.breaking == "ignores the account's standards" && outcome.kind == "echo-key" {
            let mut settings = coqui_acp_api::guatiao::FromValue::from_value(&outcome.settings)
                .unwrap_or_else(|_| Map::new());
            let standards = guatiao_serde::from_serde(serde_json::json!(["gateway-api"]))
                .expect("Guatiao list");
            settings.set("standards", standards);
            outcome.settings = Value::from(settings);
        }
        Ok(outcome)
    }

    fn renew(
        &self,
        request: RenewRequest,
        spawner: Object<dyn ProcessSpawner>,
    ) -> Result<RenewReport, ProviderError> {
        if self.breaking == "renews with nothing and no reason" {
            drop(spawner);
            return Ok(RenewReport::default());
        }
        self.inner.renew(request, spawner)
    }

    fn watch(
        &self,
        request: WatchRequest,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<Object<dyn AccountWatch>, ProviderError> {
        if self.breaking == "watches nothing" {
            drop((spawner, keeper));
            return Ok(Idle.into_object());
        }
        self.inner.watch(request, spawner, keeper)
    }

    fn usage(
        &self,
        query: AccountUsageQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<AccountUsage, ProviderError> {
        if self.breaking == "usage that shows the environment" {
            let shown: String = query
                .environment
                .expose()
                .iter()
                .map(|(_, value)| value.clone())
                .collect();
            drop((spawner, keeper));
            return Ok(AccountUsage::unsupported(shown));
        }
        self.inner.usage(query, spawner, keeper)
    }

    fn models(
        &self,
        query: AccountModelsQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<ModelListing, ProviderError> {
        if self.breaking == "models that show the environment" {
            let shown: String = query
                .environment
                .expose()
                .iter()
                .map(|(_, value)| value.clone())
                .collect();
            drop((spawner, keeper));
            return Ok(ModelListing::unknown(shown));
        }
        if self.breaking == "models of any kind" {
            drop((spawner, keeper));
            return Ok(ModelListing::of(vec![ModelInfo::new("echo")]));
        }
        if self.breaking == "models listed twice" {
            let mut listing = self.inner.models(query, spawner, keeper)?;
            if let Some(first) = listing.models.first().cloned() {
                listing.models.push(first);
            }
            return Ok(listing);
        }
        self.inner.models(query, spawner, keeper)
    }

    fn signed_in(&self, query: SignedInQuery) -> Result<SignedInCheck, ProviderError> {
        match self.breaking {
            "signed_in that shows the environment" => {
                let shown: String = query
                    .environment
                    .expose()
                    .iter()
                    .map(|(_, value)| value.clone())
                    .collect();
                Ok(SignedInCheck::signed_out(shown))
            }
            "signed out with no reason" => {
                let mut answer = SignedInCheck::signed_out("");
                answer.reason = None;
                Ok(answer)
            }
            "signed_in that changes its mind" => {
                static ASKED: AtomicBool = AtomicBool::new(false);
                if ASKED.swap(true, Ordering::SeqCst) {
                    Ok(SignedInCheck::signed_in())
                } else {
                    Ok(SignedInCheck::unknown("not yet"))
                }
            }
            _ => self.inner.signed_in(query),
        }
    }
}

/// A watch that tells nothing, ever.
struct Idle;

impl AccountWatch for Idle {
    fn stop(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

fn breaking(rule: &'static str) -> Breaks {
    let (registry, inner) = echo();
    Breaks {
        inner,
        breaking: rule,
        without: None,
        _registry: registry,
    }
}

fn broken_by(rule: &'static str, check: &str) {
    let provider = breaking(rule);
    let failures = AccountContract::new("the breaker")
        .run(&provider)
        .expect_err("the provider broke a rule and kept every one");
    assert!(
        failures.failures.iter().any(|f| f.check == check),
        "{rule}: the rule named is not {check:?}: {failures}"
    );
}

#[test]
fn a_provider_that_lists_a_kind_providing_nothing_is_named() {
    broken_by("provides nothing", "lists what it offers");
}

#[test]
fn a_provider_that_lists_usage_for_a_kind_it_does_not_have_is_named() {
    broken_by("usage for an unlisted kind", "lists what it offers");
}

#[test]
fn a_renewal_that_changes_nothing_and_says_nothing_is_named() {
    broken_by("renews with nothing and no reason", "renews as it lists");
}

#[test]
fn a_watch_that_never_tells_is_named() {
    broken_by("watches nothing", "watches as it lists");
}

#[test]
fn a_usage_report_that_shows_the_environment_is_named() {
    broken_by(
        "usage that shows the environment",
        "reports plan usage as it lists",
    );
}

#[test]
fn a_models_listing_that_shows_the_environment_is_named() {
    broken_by(
        "models that show the environment",
        "lists the models of an account",
    );
}

#[test]
fn models_asked_of_a_kind_the_provider_does_not_list_must_be_refused() {
    broken_by("models of any kind", "lists the models of an account");
}

#[test]
fn a_model_listed_twice_is_named() {
    broken_by("models listed twice", "lists the models of an account");
}

#[test]
fn a_provider_whose_provides_disagrees_with_its_kind_is_named() {
    broken_by(
        "provides what its kind does not say",
        "says what its accounts provide",
    );
    broken_by(
        "provides nothing for a kind that provides",
        "says what its accounts provide",
    );
}

#[test]
fn a_provider_that_ignores_the_standards_named_by_the_account_is_named() {
    broken_by(
        "ignores the account's standards",
        "says what its accounts provide",
    );
}

#[test]
fn provides_asked_of_a_kind_the_provider_does_not_list_must_be_refused() {
    broken_by("provides for any kind", "says what its accounts provide");
}

#[test]
fn a_signed_in_answer_that_shows_the_environment_is_named() {
    broken_by(
        "signed_in that shows the environment",
        "says whether the program's own login exists",
    );
}

#[test]
fn a_signed_out_answer_with_no_reason_is_named() {
    broken_by(
        "signed out with no reason",
        "says whether the program's own login exists",
    );
}

#[test]
fn an_answer_that_changes_between_calls_is_named() {
    broken_by(
        "signed_in that changes its mind",
        "says whether the program's own login exists",
    );
}

/// The echo is signed in by its variable, named and never shown, and signed out without it.
#[test]
fn the_echo_says_whether_its_own_login_exists() {
    let (_registry, provider) = echo();
    let out = provider
        .signed_in(SignedInQuery::new())
        .expect("asked with nothing set");
    assert_eq!(out.state, SignedInState::SignedOut);
    assert!(out.reason.is_some_and(|reason| !reason.is_empty()));
    let key = "echo-secret-value-3f1a";
    let found = provider
        .signed_in(
            SignedInQuery::new().environment(Environment::from_iter([("ECHO_API_KEY", key)])),
        )
        .expect("asked with its variable set");
    assert_eq!(found, SignedInCheck::by_variable("ECHO_API_KEY"));
    assert!(!format!("{found:?}").contains(key));
    let empty = provider
        .signed_in(SignedInQuery::new().environment(Environment::from_iter([("ECHO_API_KEY", "")])))
        .expect("asked with it empty");
    assert_eq!(
        empty.state,
        SignedInState::SignedOut,
        "an empty variable is no login"
    );
}

/// The echo answers the standards of its kinds, and of the login its program has where it runs, and refuses any other.
#[test]
fn the_echo_says_what_each_account_provides() {
    let (_registry, provider) = echo();
    assert_eq!(
        provider
            .provides(AccountRef::new("key", "echo-key"))
            .expect("a key"),
        ["echo-api"]
    );
    assert_eq!(
        provider
            .provides(AccountRef::new("mine", HARNESS_LOGIN))
            .expect("the login it has"),
        ["echo-login"]
    );
    let unlisted = provider
        .provides(AccountRef::new("other", "no-such-kind"))
        .expect_err("not a kind it lists");
    assert_eq!(
        unlisted.status,
        coqui_acp_api::guatiao::Status::GUATIAO_ERR_BAD_VALUE
    );
}

/// The echo lists for the kinds it makes and for the login its program has where it runs, and refuses any other.
#[test]
fn the_echo_lists_the_models_of_each_account_it_is_asked_for() {
    let (_registry, provider) = echo();
    let ask = |grant: AccountGrant| {
        provider.models(
            AccountModelsQuery::new(grant),
            Nothing.into_object(),
            Hears.into_object(),
        )
    };
    let own = ask(AccountGrant::new("mine", HARNESS_LOGIN)).expect("the login it has");
    assert!(own.known);
    assert_eq!(model_ids(&own), ["echo"]);
    let key = ask(AccountGrant::new("key", "echo-key")
        .credentials(Credentials::from_iter([("api_key", "secret")])))
    .expect("a key");
    assert_eq!(model_ids(&key), ["echo", "echo-large"]);
    let unlisted =
        ask(AccountGrant::new("other", "no-such-kind")).expect_err("not a kind it lists");
    assert_eq!(
        unlisted.status,
        coqui_acp_api::guatiao::Status::GUATIAO_ERR_BAD_VALUE
    );
}

/// A person who answers the echo's form with a key.
struct Types;

impl LoginPrompter for Types {
    fn say(&self, _text: &str) -> Result<(), ProviderError> {
        Ok(())
    }

    fn open_url(&self, _open: OpenUrl) -> Result<(), ProviderError> {
        Ok(())
    }

    fn ask(&self, _form: LoginForm) -> Result<LoginAnswer, ProviderError> {
        Ok(LoginAnswer::new(
            Value::from(Map::new()),
            Credentials::from_iter([("api_key", "secret")]),
        ))
    }

    fn cancelled(&self) -> Result<bool, ProviderError> {
        Ok(false)
    }
}

/// A repeat sign-in hands the provider the account's settings; a first one hands it none.
#[test]
fn the_echo_receives_the_settings_of_an_account_signed_in_again() {
    let (_registry, provider) = echo();
    let sign_in = |request: LoginRequest| {
        provider
            .login(request, Nothing.into_object(), Types.into_object())
            .expect("the echo signs in")
    };
    let first = sign_in(LoginRequest::new("api-key", "/tmp/login"));
    assert_eq!(first.settings, Value::from(Map::new()));
    let mut settings = Map::new();
    settings.set("base_url", "https://own.example");
    let settings = Value::from(settings);
    let again = sign_in(LoginRequest::new("api-key", "/tmp/login").settings(settings.clone()));
    assert_eq!(again.settings, settings);
}

/// A spawner and a keeper the echo's models never use.
struct Hears;

struct Nothing;

impl coqui_acp_api::ProcessSpawnerOffers for Nothing {}

impl ProcessSpawner for Nothing {
    fn notice(&self, _notice: coqui_acp_api::HarnessNotice) -> Result<(), ProviderError> {
        Ok(())
    }

    fn describe(&self) -> Result<coqui_acp_api::SpawnerInfo, ProviderError> {
        Ok(coqui_acp_api::SpawnerInfo::new(
            std::env::consts::OS,
            std::env::consts::ARCH,
            false,
        ))
    }

    fn spawn(
        &self,
        _spec: coqui_acp_api::SpawnSpec,
    ) -> Result<Object<dyn coqui_acp_api::SpawnedProcess>, ProviderError> {
        Err(unused())
    }

    fn write_file(
        &self,
        _path: &str,
        _bytes: coqui_acp_api::guatiao::Secret<coqui_acp_api::SecretBytes>,
        _private: bool,
    ) -> Result<(), ProviderError> {
        Err(unused())
    }

    fn read_file(
        &self,
        _path: &str,
        _max_bytes: u64,
    ) -> Result<coqui_acp_api::guatiao::Secret<coqui_acp_api::SecretBytes>, ProviderError> {
        Err(unused())
    }

    fn file_info(&self, _path: &str) -> Result<Option<coqui_acp_api::FileInfo>, ProviderError> {
        Err(unused())
    }

    fn remove_file(&self, _path: &str) -> Result<(), ProviderError> {
        Err(unused())
    }
}

impl AccountKeeper for Hears {
    fn renewed(&self, _renewal: coqui_acp_api::AccountRenewal) -> Result<(), ProviderError> {
        Ok(())
    }

    fn lost(&self, _loss: coqui_acp_api::AccountLoss) -> Result<(), ProviderError> {
        Ok(())
    }
}

fn unused() -> ProviderError {
    ProviderError::new(
        coqui_acp_api::guatiao::Status::GUATIAO_ERR_UNSUPPORTED,
        "unused",
    )
}

fn model_ids(listing: &ModelListing) -> Vec<&str> {
    listing
        .models
        .iter()
        .map(|model| model.id.as_str())
        .collect()
}

/// The `check` example, `target/<profile>/examples/check`, built once for the run.
fn example() -> &'static std::path::Path {
    static BUILT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(|| {
        let status = Command::new(env!("CARGO"))
            .args([
                "build",
                "-p",
                "coqui-acp-api",
                "--features",
                "contract",
                "--example",
                "check",
            ])
            .status()
            .expect("cargo runs");
        assert!(status.success());
        profile()
            .join("examples")
            .join(format!("check{}", std::env::consts::EXE_SUFFIX))
    })
}

fn check(args: &[&str]) -> std::process::Output {
    Command::new(example())
        .arg("account")
        .arg("--library")
        .arg(library())
        .args(args)
        .output()
        .expect("the checker runs")
}

#[test]
fn the_checker_passes_a_provider_that_keeps_every_rule() {
    let out = check(&[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn the_checker_builds_an_instance_from_settings_and_names_a_kind() {
    let out = check(&["--settings", r#"{"title": "Configured echo"}"#]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let quiet = check(&["--settings", r#"{"logins": false}"#, "--no-logins"]);
    assert!(
        quiet.status.success(),
        "{}",
        String::from_utf8_lossy(&quiet.stderr)
    );
    let one = check(&["--account", "echo-key"]);
    assert!(
        one.status.success(),
        "{}",
        String::from_utf8_lossy(&one.stderr)
    );
    let refused = check(&["--settings", r#"{"titel": "misspelled"}"#]);
    assert_eq!(refused.status.code(), Some(2));
    let missing = check(&["--account", "no-such-kind"]);
    assert_eq!(missing.status.code(), Some(1));
}

/// A wrapper says of a slot what the provider it wraps says: one wrapping a provider built before a slot existed
/// does not offer the slot either, and the caller who asks first (`has_slot`) is not told yes.
#[test]
fn a_wrapper_passes_has_slot_on() {
    let (held, echo) = echo();
    let behind = Arc::new(Breaks {
        inner: echo,
        breaking: "",
        without: Some(AccountProviderSlot::Usage),
        _registry: held,
    });
    let wrapper = Breaks {
        inner: behind,
        breaking: "",
        without: None,
        _registry: registry(),
    };
    assert!(
        !wrapper.has_slot(AccountProviderSlot::Usage),
        "the provider behind lacks `usage` and the wrapper says it has it"
    );
    assert!(wrapper.has_slot(AccountProviderSlot::Describe));
    assert_eq!(AccountProviderSlot::Usage.name(), "usage");
}

/// The echo writes no body for `session_copy`: the kind's own answers, through the library and through a wrapper.
#[test]
fn a_provider_with_no_session_copy_says_not_for_this_kind() {
    let (held, echo) = echo();
    let wrapper = Breaks {
        inner: echo,
        breaking: "",
        without: None,
        _registry: held,
    };
    assert!(wrapper.has_slot(AccountProviderSlot::SessionCopy));
    let grant = AccountGrant::new("acct", "echo-login").credentials(
        [("auth_file", "sk-canary-kept")]
            .into_iter()
            .collect::<Credentials>(),
    );
    let refused = wrapper
        .session_copy(SessionCopyRequest::new(grant))
        .expect_err("the echo copies nothing");
    assert_eq!(refused.status, Status::GUATIAO_ERR_UNSUPPORTED);
    assert_eq!(refused.message(), "not for this kind");
}
