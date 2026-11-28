//! What the agent's hook makes of a call to the tools of an environment's MCP server (`mcp__env_NAME__fs_read`): the policy judges
//! it, as it will when the tool runs, but before the agent's own rules and mode have had their say, so a refusal or a question
//! reaches the person in every mode, bypass included.
//!
//! An agent applies its own rules to the tool a rule names, so a rule on its file or shell tool never matches the MCP tools through
//! which a session reaches an environment, and where those run unasked (a server the person allowed, a mode that asks about
//! nothing) a policy would not be heard at all.

use agentic_host::EnvironmentInfo;
use serde_json::{Map, Value};

use crate::intercept::{Scope, Verdict};
use crate::patch;
use crate::policy::{Action, Call, CallPolicy, Decision, text_list};

/// What a tool of an environment's server is about to do, in owned form: one tool call can be several things at once.
#[derive(Debug, PartialEq, Eq)]
enum Target {
    Read(String),
    Write(String),
    List(String),
    Run {
        program: String,
        args: Vec<String>,
        cwd: Option<String>,
    },
    Terminal(Option<String>),
    Typed(String),
    Capability(String),
}

impl Target {
    fn action(&self) -> Action<'_> {
        match self {
            Self::Read(path) => Action::Read(path),
            Self::Write(path) => Action::Write(path),
            Self::List(path) => Action::List(path),
            Self::Run { program, args, cwd } => Action::run(program, args, cwd.as_deref()),
            Self::Terminal(cwd) => Action::Terminal {
                cwd: cwd.as_deref(),
            },
            Self::Typed(command) => Action::Shell { command },
            Self::Capability(name) => Action::Capability(name),
        }
    }
}

/// What a call of `tool` with `input` does, in the order the tool judges it. A call whose input cannot be read does nothing here:
/// the tool refuses it when it runs.
fn targets(tool: &str, input: &Map<String, Value>, info: &EnvironmentInfo) -> Vec<Target> {
    let text = |key: &str| input.get(key).and_then(Value::as_str).map(str::to_owned);
    match tool {
        "fs_read" => text("path").map(Target::Read).into_iter().collect(),
        "fs_list" => text("path").map(Target::List).into_iter().collect(),
        "fs_write" => text("path").map(Target::Write).into_iter().collect(),
        "edit" => text("path")
            .into_iter()
            .flat_map(|path| [Target::Read(path.clone()), Target::Write(path)])
            .collect(),
        "apply_patch" => text("patch")
            .and_then(|text| patch::parse(&text).ok())
            .map(|patch| {
                patch
                    .paths()
                    .into_iter()
                    .map(|path| Target::Write(path.to_owned()))
                    .collect()
            })
            .unwrap_or_default(),
        "exec" => match (text("program"), text_list(input.get("args"))) {
            (Some(program), Ok(args)) => vec![Target::Run {
                program,
                args,
                cwd: text("cwd"),
            }],
            _ => Vec::new(),
        },
        "terminal_open" => vec![Target::Terminal(text("cwd"))],
        "terminal_send" => text("text").map(Target::Typed).into_iter().collect(),
        other => other
            .strip_prefix("call_")
            .and_then(|word| {
                info.capabilities
                    .iter()
                    .find(|each| each.name.replace('.', "_") == word)
            })
            .map(|found| Target::Capability(found.name.clone()))
            .into_iter()
            .collect(),
    }
}

/// What the policy makes of a call of `tool` with `input` in the environment `env` (as `info` described it): a refusal, a question,
/// or nothing when every part of it is allowed. The first refusal wins over any question.
pub(crate) fn judge(
    policy: &dyn CallPolicy,
    (env, info): (&str, &EnvironmentInfo),
    (scope, mode): (&Scope<'_>, Option<&str>),
    (tool, input): (&str, &Map<String, Value>),
) -> Option<Verdict> {
    let mut asked = None;
    for target in targets(tool, input, info) {
        let call = Call::new(env, info, target.action())
            .session(scope.session)
            .folders(scope.agent_home, scope.project)
            .agent_mode(mode);
        match policy.decide(&call) {
            Decision::Allow => {}
            Decision::Deny(why) => return Some(Verdict::Deny(why)),
            Decision::Ask(why) => {
                asked.get_or_insert(why);
            }
        }
    }
    asked.map(|reason| Verdict::Ask {
        reason,
        input: None,
    })
}
