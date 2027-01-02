//! Antigravity's stdio harness and its account provider.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::time::Duration;

use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::ProviderError;
use coqui_acp_api::{AccountGrant, Environment, MODEL_API, SignedInCheck, standard};
use serde_json::{Map, Value};

use crate::access::{Access, Approvals, Part, Sandbox, Target, Translation};
use crate::account::{FileState, Files};
use crate::stdio::accounts::{
    AcceptDef, Applied, Credential, Endpoint, HarnessDef, KindDef, Setting, SlotDef,
};
use crate::stdio::{FailureNotice, StdioDef, StdioSettings};

#[cfg(feature = "antigravity")]
mod accounts;
#[cfg(feature = "antigravity")]
pub use accounts::{AgySettings, AntigravityAccounts, SIGN_IN};

/// The kind that applies a `gemini-api` key account to Antigravity: `GEMINI_API_KEY` and `--gemini-dir` pointing into
/// the account's own state folder.
pub const API_KEY: &str = "antigravity-api-key";

/// The address of the Gemini API that Antigravity uses without `GOOGLE_GEMINI_BASE_URL`.
const GEMINI_API_URL: &str = "https://generativelanguage.googleapis.com/v1beta";

/// The folder inside the account's state directory handed to `agy acp --gemini-dir`.
const GEMINI_SUBDIR: &str = "gemini";

/// The settings file inside the account's state directory that tells `agy acp` to use the Gemini API.
const SETTINGS_FILE: &str = "gemini/antigravity-cli/settings.json";

/// Every variable Antigravity reads for a Gemini API key or its endpoint, so a start on an account removes them all.
const VARIABLES: &[&str] = &["GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"];

/// What Antigravity takes as an account.
pub static DEF: HarnessDef = HarnessDef {
    name: "Antigravity",
    program: "agy",
    args: &["acp"],
    kinds: &[KindDef {
        id: API_KEY,
        // A `gemini-api` account is made by `coqui-acp-gemini`, not by `antigravity_accounts`; this kind only applies
        // one to `agy acp`.
        provides: &[],
        title: "Gemini API key",
        description: "A Gemini API key in `GEMINI_API_KEY`, with Antigravity started on `--gemini-dir` inside the account's own state folder and `modelProvider` set to `gemini` so its Google login is not used.",
        credentials: &[Credential {
            key: "api_key",
            required: true,
        }],
        settings: &[Setting {
            name: "base_url",
            required: false,
            url: true,
            choices: &[],
            suggestions: &[],
            provides: &[],
        }],
        state_dir: true,
        rotates: false,
        history_portable: false,
        renews: false,
        endpoints: &[Endpoint {
            purpose: MODEL_API,
            key: Some("base_url"),
            default: Some(GEMINI_API_URL),
        }],
        notices: &[
            "the credential is in the environment of every program the agent runs",
            "the account has an Antigravity folder of its own inside its state directory, without the person's ~/.gemini settings",
        ],
        credential_variables: &[("api_key", "GEMINI_API_KEY")],
        setting_variables: &[("base_url", "GOOGLE_GEMINI_BASE_URL")],
        named_variable: None,
        home_variable: None,
        file: None,
        renew_unsupported: "a key is not renewed",
        key: true,
    }],
    accepts: &[AcceptDef {
        standard: standard::GEMINI_API,
        slots: &[SlotDef {
            credential: "api_key",
            kind: API_KEY,
            variable: Some("GEMINI_API_KEY"),
            file: None,
            base_url_setting: Some("base_url"),
            base_url_variable: Some("GOOGLE_GEMINI_BASE_URL"),
            dir_variable: None,
            settings: &[],
        }],
    }],
    own_standard: Some(standard::ANTIGRAVITY),
    variables: VARIABLES,
    renew_args: None,

    login_unsupported: "Antigravity sign-in requires the antigravity feature",
};

/// Joins a subdirectory name onto the spawner's `state_dir`, keeping the separator style `state_dir` uses.
fn child_path(dir: &str, name: &str) -> String {
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    let base = dir.trim_end_matches(['/', '\\']);
    alloc::format!("{base}{sep}{name}")
}

/// Prepares the account's own `--gemini-dir` inside `state_dir` and ensures `antigravity-cli/settings.json` sets
/// `"modelProvider": "gemini"` while keeping any other keys already in the file. Never reads or writes `~/.gemini`.
fn prepare_gemini_dir(
    grant: &AccountGrant,
    _applied: &mut Applied,
    files: &Files,
) -> Result<Vec<String>, ProviderError> {
    let dir = grant
        .state_dir
        .as_deref()
        .ok_or_else(|| ProviderError::bad_value("a Gemini API key account needs a state_dir"))?;
    let mut object = match files.state(SETTINGS_FILE)? {
        FileState::Missing => Map::new(),
        FileState::Text(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default(),
        FileState::Planted => {
            return Err(ProviderError::new(
                Status::GUATIAO_ERR_NOT_FOUND,
                "antigravity-cli/settings.json is not a regular file",
            ));
        }
    };
    let already = object.get("modelProvider").and_then(Value::as_str) == Some("gemini");
    if !already {
        object.insert(
            String::from("modelProvider"),
            Value::String(String::from("gemini")),
        );
        let serialized = serde_json::to_string_pretty(&Value::Object(object)).map_err(|_| {
            ProviderError::internal("could not serialize antigravity-cli/settings.json")
        })?;
        files.write(SETTINGS_FILE, &serialized)?;
    }
    Ok(vec![
        String::from("--gemini-dir"),
        child_path(dir, GEMINI_SUBDIR),
    ])
}

/// Whether Antigravity has a login: an entry in the keyring (`gemini`, `antigravity`) or a file under `.gemini` below the home that
/// holds a whole sign-in, as [`AgyLogin`](crate::antigravity::AgyLogin) reads it, and nothing is refreshed or requested.
#[cfg(feature = "antigravity")]
fn signed_in(environment: &Environment, wait: Duration) -> SignedInCheck {
    signed_in_with(environment, wait, crate::antigravity::Keyring::Os)
}

/// The signed-in check with the keyring `keyring` names, so that a test need not read the operating system's.
#[cfg(feature = "antigravity")]
#[must_use]
pub fn signed_in_with(
    environment: &Environment,
    wait: Duration,
    keyring: crate::antigravity::Keyring,
) -> SignedInCheck {
    use crate::antigravity::{Cause, LoginSettings, Step, has_stored_login};
    let Some(home) = crate::signed_in::home(environment) else {
        return SignedInCheck::unknown(
            "the home folder Antigravity keeps its login under could not be worked out",
        );
    };
    match has_stored_login(
        &LoginSettings::new()
            .home(home)
            .keyring(keyring)
            .keyring_timeout(wait),
    ) {
        Ok(true) => SignedInCheck::signed_in(),
        Ok(false) => SignedInCheck::signed_out(
            "Antigravity's keyring entry and its login files under .gemini hold no whole sign-in",
        ),
        Err(error) => SignedInCheck::unknown(match (error.step, error.cause) {
            (Step::Keyring, Cause::Io(std::io::ErrorKind::TimedOut)) => {
                String::from("the keyring did not answer in time")
            }
            (Step::Keyring, _) => String::from("the keyring could not be read"),
            _ => String::from("a login file could not be read"),
        }),
    }
}

/// Without the `antigravity` feature nothing here can read Antigravity's keyring.
#[cfg(not(feature = "antigravity"))]
fn signed_in(_environment: &Environment, _wait: Duration) -> SignedInCheck {
    SignedInCheck::unknown(
        "this build cannot read Antigravity's login (the `antigravity` feature is off)",
    )
}

/// How the stdio provider runs it.
pub static STDIO: StdioDef = StdioDef {
    accounts: &DEF,
    signed_in,
    // `agy acp` has no launch option for a model; it advertises the models in its `session/new` answer.
    model: Some(crate::stdio::ModelSelection::AfterNew),
    // `agy acp` ends a turn normally when an allowance is used up or its executor fails, its last message being the notice.
    limit_notice: Some(crate::agy_limit::limit_notice),
    failure_notice: Some(FailureNotice {
        prefix: crate::agy_limit::FAILURE_PREFIX,
        read: crate::agy_limit::failure_notice,
    }),
    turn_usage: None,
    reads: None,
    prepare_account: Some(prepare_gemini_dir),
    accounts_description: "Antigravity keeps its own login.",
    logins: alloc::vec::Vec::new,
    sign_in: None,
    session_ids: None,
    import: None,
    export: None,
    import_unsupported: "Antigravity keeps a conversation as a database of its own protobuf steps, which it does not document, so it cannot be seeded with a history it did not make; set replay_max_bytes to replay the history as context in the first prompt",
    export_unsupported: "Antigravity keeps each conversation as a SQLite database of protobuf steps in its own program's folder (conversations/<id>.db), a schema it does not publish and changes between releases, so this provider does not read one; a host that records the sessions it serves exports them from its own record",
};

crate::stdio_vendor! {
    @harness
    /// Antigravity, as a provider of `acp_harness` under the id `antigravity`: `agy acp`.
    harness: AntigravityProvider, id: "antigravity",
    accounts_id: "antigravity_accounts",
    def: STDIO, settings: StdioSettings,
}

#[cfg(not(feature = "antigravity"))]
crate::stdio_vendor! {
    @accounts
    /// Antigravity's automatic local account in builds without stored-login support.
    accounts: AntigravityAccounts, id: "antigravity_accounts",
    def: STDIO, account_settings: crate::stdio::StdioAccountSettings,
}

/// Antigravity's access settings in its words, under the AOS harness id `antigravity`.
pub const TARGET: Target = Target::new("antigravity", translate);

const fn translate(access: Access) -> Translation {
    let sandbox = match access.sandbox {
        Sandbox::Workspace => Part::args(
            &["--sandbox"],
            "`agy acp --sandbox`, which restricts its terminal",
        ),
        Sandbox::ReadOnly => Part::args(
            &["--sandbox"],
            "`agy acp --sandbox`, which restricts its terminal; Antigravity does not say it forbids every write",
        ),
        _ => Part::said("`agy acp` without --sandbox: its terminal is not restricted"),
    };
    let network = if access.network {
        Part::cannot("Antigravity has no network setting: its own applies")
    } else {
        Part::cannot("Antigravity has no network setting")
    };
    let approvals = match access.approvals {
        Approvals::Never => Part::args(
            &["--dangerously-skip-permissions"],
            "`agy acp --dangerously-skip-permissions`",
        ),
        Approvals::Edits => Part::cannot("Antigravity has no accept-edits setting"),
        _ => Part::said("Antigravity asks before it runs a tool, as it does by default"),
    };
    Translation::new(sandbox, network, approvals)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stdio::accounts::{apply, catalog};
    use coqui_acp_api::standard;
    use coqui_acp_api::{AccountGrant, Credentials, HARNESS_LOGIN};

    #[test]
    fn the_table_is_well_formed() {
        assert_eq!(TARGET.well_formed(), Ok(()));
    }

    #[test]
    fn the_standard_access_adds_no_argument() {
        assert!(Access::STANDARD.translate(&TARGET).args().is_empty());
    }

    #[test]
    fn the_sandbox_and_never_approvals_are_arguments() {
        let mut access = Access::STANDARD;
        access.sandbox = Sandbox::Workspace;
        access.approvals = Approvals::Never;
        let agy = access.translate(&TARGET);
        assert_eq!(
            agy.args(),
            vec!["--sandbox", "--dangerously-skip-permissions"]
        );
        assert!(agy.env().is_empty());
        assert_eq!(agy.json(), None);
    }

    #[test]
    fn its_own_login_and_gemini_api_key_are_accepted_and_other_standards_are_refused() {
        let catalog = catalog(&DEF);
        assert_eq!(catalog.kinds.len(), 2);
        assert_eq!(
            catalog.kind(HARNESS_LOGIN).expect("own").provides,
            [standard::ANTIGRAVITY]
        );
        assert!(catalog.kind(API_KEY).expect("applier").provides.is_empty());
        assert_eq!(catalog.accepts.len(), 1);
        assert_eq!(catalog.accepts[0].standard, standard::GEMINI_API);
        assert_eq!(
            catalog.credential_variables,
            ["GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"]
        );

        let key = AccountGrant::new("g", "gemini-api-key")
            .provides([standard::GEMINI_API])
            .credentials(Credentials::from_iter([("api_key", "AIza-canary-9b2d")]))
            .state_dir("/some/dir");
        let applied = apply(&DEF, &key).expect("accepted").expect("a kind");
        assert_eq!(
            applied.environment.expose().get("GEMINI_API_KEY"),
            Some("AIza-canary-9b2d")
        );
        assert_eq!(
            applied.environment.expose().get("GOOGLE_GEMINI_BASE_URL"),
            None
        );
        assert!(!alloc::format!("{applied:?}").contains("AIza-canary-9b2d"));

        // Standard Gemini endpoints leave GOOGLE_GEMINI_BASE_URL unset.
        for standard_url in [
            "https://generativelanguage.googleapis.com",
            "https://generativelanguage.googleapis.com/",
            "https://generativelanguage.googleapis.com/v1beta",
            "https://generativelanguage.googleapis.com/v1beta/",
        ] {
            let grant = key.clone().settings(crate::provider::schema(
                &serde_json::json!({"base_url": standard_url}),
            ));
            let applied = apply(&DEF, &grant).expect("accepted").expect("a kind");
            assert_eq!(
                applied.environment.expose().get("GOOGLE_GEMINI_BASE_URL"),
                None,
                "{standard_url}"
            );
        }

        // Another address sets GOOGLE_GEMINI_BASE_URL.
        let custom = key.settings(crate::provider::schema(
            &serde_json::json!({"base_url": "https://gateway.example/gemini"}),
        ));
        let applied = apply(&DEF, &custom).expect("accepted").expect("a kind");
        assert_eq!(
            applied.environment.expose().get("GOOGLE_GEMINI_BASE_URL"),
            Some("https://gateway.example/gemini")
        );

        // Google login stays unchanged (applied is None).
        let local = AccountGrant::new("local", HARNESS_LOGIN);
        assert!(apply(&DEF, &local).expect("local").is_none());

        // Other standards are refused.
        let other = AccountGrant::new("a", "someone-elses-kind")
            .provides([standard::XAI_API])
            .credentials(Credentials::from_iter([("api_key", "sk-canary-3b7c")]))
            .state_dir("/some/dir");
        let Err(error) = apply(&DEF, &other) else {
            panic!("an unaccepted standard was taken");
        };
        assert!(
            error.message().contains("gemini-api"),
            "{}",
            error.message()
        );
        assert!(!error.message().contains("sk-canary-3b7c"));
    }
}
