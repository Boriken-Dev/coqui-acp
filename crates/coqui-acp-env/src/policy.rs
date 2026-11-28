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
    /// Start a program with these arguments, in this working folder when one is named. [`Action::run`] makes it, with the script
    /// found.
    Run {
        /// The program.
        program: &'a str,
        /// Its arguments, as the caller gave them.
        args: &'a [String],
        /// Where it starts.
        cwd: Option<&'a str>,
        /// For a shell started with a script of its own (`sh -c "..."`, `pwsh -Command ...`, `cmd /c ...`): the script, which is
        /// the argument after the flag. A policy that judges the commands a line holds reads it here, since the program's own name
        /// says nothing of them.
        script: Option<&'a str>,
    },
    /// Run this command text: through the agent's own shell tool, which the take-over turned to the environment, or typed into a
    /// terminal the environment's tools opened.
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

/// What a policy says of a call the agent's hook asks about, before the agent's own rules and mode decide it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Decision {
    /// The call may go on.
    Allow,
    /// The person is to be asked about the call, whatever the agent's mode and rules say, for this reason. An agent whose hook has
    /// no way to ask ([`ToolHook::ask`](crate::hook::ToolHook::ask)) has the call refused with the reason instead.
    Ask(String),
    /// The call is refused, for this reason.
    Deny(String),
}

/// The arguments `value` holds, a list of text; absent is none.
///
/// # Errors
///
/// `args are text`: the value is not a list of text.
pub(crate) fn text_list(value: Option<&Value>) -> Result<Vec<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or("args are text".to_owned())
            })
            .collect(),
        Some(_) => Err("args are text".to_owned()),
    }
}

/// The shells whose argument after a flag is a script of commands.
const SHELLS: [&str; 8] = [
    "sh",
    "bash",
    "zsh",
    "dash",
    "ash",
    "pwsh",
    "powershell",
    "cmd",
];
/// The flags after which a shell's script is the next argument.
const SCRIPT_FLAGS: [&str; 4] = ["-c", "-command", "/c", "-commandwithargs"];

impl<'a> Action<'a> {
    /// Start `program` with `args` in `cwd`; `script` is the one a shell is given when `program` is a shell and `args` hold a flag
    /// that is followed by one (`bash -c "ls && rm x"`), found with the path's folders and an `.exe` ending taken off the name and the
    /// flag's case ignored.
    #[must_use]
    pub fn run(program: &'a str, args: &'a [String], cwd: Option<&'a str>) -> Self {
        let name = program
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(program)
            .to_lowercase();
        let name = name.strip_suffix(".exe").unwrap_or(&name);
        let script = SHELLS
            .contains(&name)
            .then(|| {
                args.iter()
                    .position(|arg| SCRIPT_FLAGS.contains(&arg.to_lowercase().as_str()))
                    .and_then(|at| args.get(at + 1))
                    .map(String::as_str)
            })
            .flatten();
        Self::Run {
            program,
            args,
            cwd,
            script,
        }
    }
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
    /// The folder the agent keeps its own settings in (its config home), as the agent's process names it for its hook, when the
    /// adapter says which variable does ([`ToolHook::home_variable`](crate::hook::ToolHook::home_variable)) and the process has
    /// it set. A policy that applies the person's own rules for the agent reads them from here, and from the project's folder
    /// ([`Self::project`]).
    pub agent_home: Option<&'a str>,
    /// The folder the session works in on the computer the agent runs on, where the agent reads a project's own settings, when the
    /// session request named one.
    pub project: Option<&'a str>,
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
            agent_home: None,
            project: None,
            action,
        }
    }

    /// The same call for `session`.
    #[must_use]
    pub const fn session(mut self, session: Option<&'a str>) -> Self {
        self.session = session;
        self
    }

    /// The same call with the agent's own folder and the session's project folder.
    #[must_use]
    pub const fn folders(mut self, agent_home: Option<&'a str>, project: Option<&'a str>) -> Self {
        self.agent_home = agent_home;
        self.project = project;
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
    /// Whether `call` may go ahead, asked as the call is about to run: by a tool, by a served `fs/*` or `terminal/*` call, and by
    /// the forwarder's `env-exec` for a command the hook rewrote. Nobody can be asked here: a call that needs the person's
    /// answer is refused, or allowed when the person has already given it.
    ///
    /// # Errors
    ///
    /// The reason it may not, in words for the agent, which reads it as the tool's refusal.
    fn judge(&self, call: &Call<'_>) -> Result<(), String>;

    /// What the policy makes of `call` when the agent's hook asks about it, before the agent's own rules and mode decide it (in
    /// every mode, bypass included): the calls of the environment's MCP tools and the commands of the agent's shell tool. The
    /// answer [`Decision::Ask`] has the agent ask the person, and the call then comes to [`Self::judge`] as it runs.
    ///
    /// The default is [`Self::judge`]: allowed, or refused with its reason.
    fn decide(&self, call: &Call<'_>) -> Decision {
        match self.judge(call) {
            Ok(()) => Decision::Allow,
            Err(why) => Decision::Deny(why),
        }
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    fn script(program: &str, args: &[&str]) -> Option<String> {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let Action::Run { script, .. } = Action::run(program, &args, None) else {
            panic!("a run")
        };
        script.map(str::to_owned)
    }

    #[test]
    fn a_shell_given_a_script_carries_it_and_a_program_that_is_not_a_shell_does_not() {
        assert_eq!(
            script("bash", &["-c", "ls && rm -rf build"]).as_deref(),
            Some("ls && rm -rf build")
        );
        assert_eq!(script("/bin/sh", &["-c", "ls"]).as_deref(), Some("ls"));
        assert_eq!(
            script(r"C:\Windows\System32\cmd.EXE", &["/C", "dir"]).as_deref(),
            Some("dir")
        );
        assert_eq!(
            script("pwsh", &["-NoProfile", "-Command", "Get-Item x"]).as_deref(),
            Some("Get-Item x")
        );
        assert_eq!(
            script("bash", &["build.sh"]),
            None,
            "a script file is not text"
        );
        assert_eq!(
            script("bash", &["-c"]),
            None,
            "a flag with nothing after it"
        );
        assert_eq!(script("git", &["-c", "x=y", "push"]), None);
        assert_eq!(script("make", &[]), None);
    }

    #[test]
    fn the_arguments_are_a_list_of_text() {
        assert_eq!(text_list(None), Ok(Vec::new()));
        assert_eq!(
            text_list(Some(&serde_json::json!(["a", "b"]))),
            Ok(vec!["a".to_owned(), "b".to_owned()])
        );
        assert!(text_list(Some(&serde_json::json!(["a", 1]))).is_err());
        assert!(text_list(Some(&serde_json::json!("a"))).is_err());
    }
}
