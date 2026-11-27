//! The seam where a host decides: every call a tool makes on an environment is put to a [`CallPolicy`] first, which allows it or
//! refuses it with a reason the agent reads. A host's permission modes, a gate, a list of protected places are policies; this crate
//! has none, and what an environment may do is what it declares and what the policy grants.

use agentic_host::EnvironmentInfo;
use serde_json::Value;

/// What a tool is about to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Action<'a> {
    /// Read the file at this path, in the environment's syntax.
    Read(&'a str),
    /// Write (replace or create) the file at this path.
    Write(&'a str),
    /// List the folder at this path.
    List(&'a str),
    /// Start a program, in this working folder when one is named.
    Run {
        /// The program.
        program: &'a str,
        /// Where it starts.
        cwd: Option<&'a str>,
    },
    /// Run this command text through the agent's own shell tool, which the take-over turned to the environment.
    Shell {
        /// The command as the agent wrote it.
        command: &'a str,
    },
    /// Open an interactive terminal, in this working folder when one is named.
    Terminal {
        /// Where it starts.
        cwd: Option<&'a str>,
    },
    /// Use a capability of the environment's own, by name.
    Capability(&'a str),
}

/// One call to judge: what is asked, where, and for which session.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Call<'a> {
    /// The ACP session the call belongs to, when the host knows it.
    pub session: Option<&'a str>,
    /// The environment's name in the host.
    pub environment: &'a str,
    /// What the environment said of itself when the call was made: its path syntax, its home, whether it is the host's own machine.
    pub info: &'a EnvironmentInfo,
    /// The permission mode the agent says the session is in, as its hook reports it (a harness-neutral id such as `plan`,
    /// `accept_edits` or `bypass`), when it says. It can only make a policy stricter: a policy that does not read it is not wrong.
    pub agent_mode: Option<&'a str>,
    /// What is asked.
    pub action: Action<'a>,
}

impl<'a> Call<'a> {
    /// `action` asked of `environment` described by `info`, for no session and with no mode reported.
    #[must_use]
    pub const fn new(environment: &'a str, info: &'a EnvironmentInfo, action: Action<'a>) -> Self {
        Self {
            session: None,
            environment,
            info,
            agent_mode: None,
            action,
        }
    }

    /// The same call for `session`.
    #[must_use]
    pub const fn session(mut self, session: Option<&'a str>) -> Self {
        self.session = session;
        self
    }

    /// The same call with the mode the agent reports.
    #[must_use]
    pub const fn agent_mode(mut self, mode: Option<&'a str>) -> Self {
        self.agent_mode = mode;
        self
    }
}

/// How a host decides each call, and how it follows the connection to do it.
///
/// Every method takes `&self` and may be called from several threads. The defaulted ones do nothing, so a policy that judges alone
/// need not follow sessions.
pub trait CallPolicy: Send + Sync {
    /// Whether `call` may go ahead.
    ///
    /// # Errors
    ///
    /// The reason it may not, in words for the agent, which reads it as the tool's refusal.
    fn judge(&self, call: &Call<'_>) -> Result<(), String>;

    /// The agent opened (or loaded) `session`.
    fn session_opened(&self, session: &str) {
        let _ = session;
    }

    /// `session` ended.
    fn session_closed(&self, session: &str) {
        let _ = session;
    }

    /// A message the client sent the agent, parsed, before it goes on: a policy that follows the person's choice of mode reads it
    /// here. It cannot change the message.
    fn client_said(&self, message: &Value) {
        let _ = message;
    }

    /// A message the agent sent the client, parsed, before it goes on.
    fn agent_said(&self, message: &Value) {
        let _ = message;
    }
}

/// The policy that allows every call: what the environment declares and grants is all that limits a tool.
#[derive(Debug, Default, Clone, Copy)]
pub struct AllowAll;

impl CallPolicy for AllowAll {
    fn judge(&self, _call: &Call<'_>) -> Result<(), String> {
        Ok(())
    }
}
