//! Antigravity's stdio harness and its account provider.

#[cfg(feature = "antigravity")]
use alloc::string::String;
use core::time::Duration;

use coqui_acp_api::{Environment, SignedInCheck};

use crate::access::{Access, Approvals, Part, Sandbox, Target, Translation};
use crate::stdio::StdioDef;
use crate::stdio::StdioSettings;
use crate::stdio::accounts::HarnessDef;

#[cfg(feature = "antigravity")]
mod accounts;
#[cfg(feature = "antigravity")]
pub use accounts::{AgySettings, AntigravityAccounts, SIGN_IN};

/// What Antigravity takes as an account.
pub static DEF: HarnessDef = HarnessDef {
    name: "Antigravity",
    program: "agy",
    args: &["acp"],
    kinds: &[],
    accepts: &[],
    own_standard: Some(coqui_acp_api::standard::ANTIGRAVITY),
    variables: &[],
    renew_args: None,

    login_unsupported: "Antigravity sign-in requires the antigravity feature",
};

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
    // `agy acp` ends a turn normally when an allowance is used up, its last message being the notice.
    limit_notice: Some(crate::agy_limit::limit_notice),
    turn_usage: None,
    reads: None,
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
    fn its_own_login_provides_its_standard_and_nothing_else_is_taken() {
        let catalog = catalog(&DEF);
        assert_eq!(catalog.kinds.len(), 1);
        assert_eq!(
            catalog.kind(HARNESS_LOGIN).expect("own").provides,
            [standard::ANTIGRAVITY]
        );
        assert!(catalog.accepts.is_empty());
        let grant = AccountGrant::new("a", "someone-elses-kind")
            .provides([standard::XAI_API])
            .credentials(Credentials::from_iter([("api_key", "sk-canary-3b7c")]))
            .state_dir("/some/dir");
        let Err(error) = apply(&DEF, &grant) else {
            panic!("a key was taken");
        };
        assert!(error.message().contains("none"), "{}", error.message());
    }
}
