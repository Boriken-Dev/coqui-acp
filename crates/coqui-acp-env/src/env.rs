//! An environment as the host uses it: the provider behind the checks that refuse what it does not offer, the limits the host set
//! for it, and the file, program and capability calls the tools make, each in words an agent can read.

use std::sync::Arc;

use agentic_host::environment::State;
use agentic_host::files::{self, WriteOptions};
use agentic_host::guatiao::library::Object;
use agentic_host::model::{DirEntryModel, FileStat};
use agentic_host::path::{Rules, Syntax};
use agentic_host::vocab;
use agentic_host::{Directory, Environment, EnvironmentInfo, SpawnSpec, SpawnedProcess};

/// A part of an environment a tool needs, which the environment declares or lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part {
    /// Programs: the environment hands out a spawner.
    Exec,
    /// Interactive terminals: its spawner says it can give a terminal.
    Terminal,
    /// Reading files: its files part offers `read`.
    Read,
    /// Writing files: its files part offers `write`.
    Write,
    /// Listing folders: its files part offers `read`.
    List,
}

impl Part {
    /// The word an agent reads in a refusal.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Exec => "exec",
            Self::Terminal => "terminal",
            Self::Read => "fs.read",
            Self::Write => "fs.write",
            Self::List => "fs.list",
        }
    }

    /// Whether `info` declares this part, as far as its description says (state is judged apart).
    #[must_use]
    pub fn declared(self, info: &EnvironmentInfo) -> bool {
        let files = |word: &str| {
            info.files.as_ref().is_some_and(|files| {
                files.available && files.offers.iter().any(|each| each == word)
            })
        };
        match self {
            Self::Exec => info.spawner.is_some(),
            Self::Terminal => info
                .spawner
                .as_ref()
                .is_some_and(|spawner| spawner.terminal),
            Self::Read | Self::List => files(vocab::files::READ),
            Self::Write => files(vocab::files::WRITE),
        }
    }
}

/// The limits the host sets on one environment's tools. Every one is a setting with a default and no floor; `0` means no limit
/// where the field says so. They protect the host from a call that never ends or never stops writing, never the person from their
/// own files.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// How long the `exec` tool waits for a program, in seconds; `0` waits for ever. Default an hour.
    pub exec_seconds: u64,
    /// The longest message, and so the longest file read or written whole. Default 16 MiB.
    pub message_bytes: usize,
    /// What an agent's `terminal/create` keeps of a program's output when it names no limit. Default 1 MiB.
    pub output_bytes: usize,
    /// What the tools keep of an interactive terminal's output for the agent to read. Default 4 MiB.
    pub scrollback_bytes: usize,
    /// How many sessions of one connection are given the environment's tool server; `usize::MAX` for any number. Default 256.
    pub max_tool_sessions: usize,
    /// How long the hook that takes an agent's own tools over may take for its answer, in all, and how long a prompt waits for the
    /// hook to report that it is in force; `0` for as long as the agent's hook can wait. Default 30.
    pub hook_seconds: u64,
    /// How many requests of the hook's channel are handled at once; one past it is dropped, which refuses that call; `0` for any
    /// number. Default 16.
    pub hook_handlers: u64,
    /// How long a connection to the hook's channel has to send its request before its secret is checked, in milliseconds; `0` for as
    /// long as it takes. Default 1000.
    pub hook_read_ms: u64,
    /// How long a command the hook rewrote may wait for its `env-exec`, which covers the agent asking the person first; `0` for as
    /// long as the session lasts. Default 600.
    pub prepared_seconds: u64,
    /// How many commands the hook rewrote may wait at once; past it the oldest is dropped; `0` for any number. Default 256.
    pub max_prepared: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            exec_seconds: 3600,
            message_bytes: 16 * 1024 * 1024,
            output_bytes: 1024 * 1024,
            scrollback_bytes: 4 * 1024 * 1024,
            max_tool_sessions: 256,
            hook_seconds: 30,
            hook_handlers: 16,
            hook_read_ms: 1000,
            prepared_seconds: 600,
            max_prepared: 256,
        }
    }
}

macro_rules! setters {
    ($($field:ident: $type:ty),* $(,)?) => {
        impl Limits {
            $(
                #[doc = concat!("With `", stringify!($field), "` set.")]
                #[must_use]
                pub const fn $field(mut self, value: $type) -> Self {
                    self.$field = value;
                    self
                }
            )*
        }
    };
}

setters!(
    exec_seconds: u64,
    message_bytes: usize,
    output_bytes: usize,
    scrollback_bytes: usize,
    max_tool_sessions: usize,
    hook_seconds: u64,
    hook_handlers: u64,
    hook_read_ms: u64,
    prepared_seconds: u64,
    max_prepared: u64,
);

/// ProcessVariables the host gives every process an environment starts for the agent: its served `terminal/create`, the `exec` and
/// terminal tools, and the commands the take-over forwards. Resolved, in order (the last word on a name wins): `Some(value)` sets
/// it, `None` takes it out of the spawner's own. A variable the start itself names, in its own environment, keeps that value.
///
/// Values may be secrets: `Debug` shows the names and never a value.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProcessVariables(Vec<(String, Option<String>)>);

impl ProcessVariables {
    /// None.
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Sets `name` to `value`.
    #[must_use]
    pub fn set(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.0.push((name.into(), Some(value.into())));
        self
    }

    /// Takes `name` out of the spawner's own variables.
    #[must_use]
    pub fn remove(mut self, name: impl Into<String>) -> Self {
        self.0.push((name.into(), None));
        self
    }

    /// Whether there is nothing to give.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `spec` with these below its own variables: the spec's own `environment` wins on a name, and a variable it sets is never
    /// taken out.
    fn below(&self, mut spec: SpawnSpec) -> SpawnSpec {
        if self.0.is_empty() {
            return spec;
        }
        let mut merged: Vec<(String, Option<String>)> = Vec::new();
        for (name, value) in &self.0 {
            match merged.iter_mut().find(|(held, _)| held == name) {
                Some(held) => held.1.clone_from(value),
                None => merged.push((name.clone(), value.clone())),
            }
        }
        let mut variables = agentic_host::spawner::Environment::new();
        for (name, value) in &merged {
            match value {
                Some(value) => {
                    variables.insert(name.as_str(), value.as_str());
                }
                None => {
                    if !spec.remove_environment.contains(name) {
                        spec.remove_environment.push(name.clone());
                    }
                }
            }
        }
        for (name, value) in spec.environment.expose().iter() {
            variables.insert(name.as_str(), value.as_str());
        }
        spec.remove_environment
            .retain(|name| spec.environment.expose().get(name).is_none());
        spec.environment = agentic_host::guatiao::Secret::new(variables);
        spec
    }
}

impl core::fmt::Debug for ProcessVariables {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(|(name, value)| {
                if value.is_some() {
                    name.clone()
                } else {
                    format!("-{name}")
                }
            }))
            .finish()
    }
}

/// One environment as the host uses it.
pub struct Env {
    name: String,
    provider: Arc<dyn Environment>,
    limits: Limits,
    variables: Option<Arc<dyn Fn() -> ProcessVariables + Send + Sync>>,
}

impl core::fmt::Debug for Env {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Env")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Env {
    /// The environment `provider`, called `name` in the host, with the default limits.
    #[must_use]
    pub fn new(name: impl Into<String>, provider: Arc<dyn Environment>) -> Self {
        Self {
            name: name.into(),
            provider,
            limits: Limits::default(),
            variables: None,
        }
    }

    /// The same, giving every process started in it `variables` below the variables of the start itself.
    #[must_use]
    pub fn with_variables(self, variables: ProcessVariables) -> Self {
        self.with_variables_from(move || variables.clone())
    }

    /// The same, asking `source` for the variables at each start, so a value the host reads when the process starts (a secret, a
    /// list another part of the host changes) is current.
    #[must_use]
    pub fn with_variables_from(
        mut self,
        source: impl Fn() -> ProcessVariables + Send + Sync + 'static,
    ) -> Self {
        self.variables = Some(Arc::new(source));
        self
    }

    /// The variables every process started here is given now.
    #[must_use]
    pub fn variables(&self) -> ProcessVariables {
        self.variables
            .as_ref()
            .map_or_else(ProcessVariables::new, |source| source())
    }

    /// `spec` with this environment's variables below its own: what to start a process with through [`Env::spawner`] or
    /// [`Env::terminal_spawner`], which do not add them ([`Env::start`] does).
    #[must_use]
    pub fn given(&self, spec: SpawnSpec) -> SpawnSpec {
        match &self.variables {
            Some(source) => source().below(spec),
            None => spec,
        }
    }

    /// The same with `limits`.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Its name in the host.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its limits.
    #[must_use]
    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The provider.
    #[must_use]
    pub fn provider(&self) -> &Arc<dyn Environment> {
        &self.provider
    }

    /// What it says of itself now; one whose provider could not answer is described as down, with why.
    #[must_use]
    pub fn info(&self) -> EnvironmentInfo {
        match self.provider.describe() {
            Ok(info) => info,
            Err(error) => {
                let mut down = EnvironmentInfo::new(self.name.clone(), "", "");
                down.state = State::Down;
                down.detail = Some(error.to_string());
                down
            }
        }
    }

    /// Its description, when it can be used and declares `part`.
    ///
    /// # Errors
    ///
    /// In words, naming the capability: the environment is down or waiting, or does not declare it.
    pub fn needs(&self, part: Part) -> Result<EnvironmentInfo, String> {
        offered(&self.name, self.info(), part.word(), |info| {
            part.declared(info)
        })
    }

    /// Its description, when it can be used and offers the capability `name` of its own.
    ///
    /// # Errors
    ///
    /// As [`Self::needs`].
    pub fn needs_capability(&self, name: &str) -> Result<EnvironmentInfo, String> {
        offered(&self.name, self.info(), name, |info| info.offers(name))
    }

    fn syntax(info: &EnvironmentInfo) -> Syntax {
        info.syntax().unwrap_or_else(|| Syntax::of_os(&info.os))
    }

    /// The path rules of the environment, by its own operating system, whatever this computer runs.
    #[must_use]
    pub fn rules(info: &EnvironmentInfo) -> Rules {
        Rules::new(Self::syntax(info), Rules::for_os(&info.os).fold_case)
    }

    /// The spawner programs are started through there.
    ///
    /// # Errors
    ///
    /// The environment does not offer `exec`, or its provider refused.
    pub fn spawner(&self) -> Result<Object<dyn agentic_host::ProcessSpawner>, String> {
        self.needs(Part::Exec)?;
        self.provider
            .spawner()
            .map_err(|error| format!("environment {}: {error}", self.name))
    }

    /// The spawner a shell is started through, when the environment offers `terminal`.
    ///
    /// # Errors
    ///
    /// The environment does not offer `terminal`, or its provider refused.
    pub fn terminal_spawner(&self) -> Result<Object<dyn agentic_host::ProcessSpawner>, String> {
        self.needs(Part::Terminal)?;
        self.provider
            .spawner()
            .map_err(|error| format!("environment {}: {error}", self.name))
    }

    /// Starts `spec` there and hands over the process.
    ///
    /// # Errors
    ///
    /// The environment does not offer `exec`, or the spawner refused.
    pub fn start(&self, spec: SpawnSpec) -> Result<Object<dyn SpawnedProcess>, String> {
        let spawner = self.spawner()?;
        spawner
            .spawn(self.given(spec))
            .map_err(|error| format!("environment {}: {error}", self.name))
    }

    /// The directory `path` names in the environment's syntax, and the folder and last name it is made of, relative paths being
    /// taken from the environment's own working folder.
    fn split(&self, info: &EnvironmentInfo, path: &str) -> Result<(String, String), String> {
        let rules = Self::rules(info);
        let absolute = if path_is_absolute(path, rules.syntax) {
            path.to_owned()
        } else {
            let cwd = info.cwd.as_deref().ok_or_else(|| {
                format!(
                    "{path} is relative, and environment {} does not say its working folder: give the full path",
                    self.name
                )
            })?;
            let separator = if rules.syntax == Syntax::Windows {
                '\\'
            } else {
                '/'
            };
            format!("{}{separator}{path}", cwd.trim_end_matches(['/', '\\']))
        };
        rules.split(&absolute).ok_or_else(|| {
            format!(
                "{path} names no file in environment {}: give the path of a file",
                self.name
            )
        })
    }

    fn open_parent(&self, parent: &str) -> Result<Object<dyn Directory>, String> {
        self.provider
            .open_dir(parent)
            .map_err(|error| format!("environment {}: {error}", self.name))
    }

    /// A file's bytes.
    ///
    /// # Errors
    ///
    /// The environment does not offer `fs.read`, or the file cannot be read there.
    pub fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let info = self.needs(Part::Read)?;
        let (parent, name) = self.split(&info, path)?;
        let dir = self.open_parent(&parent)?;
        files::read_to_end(&*dir, &name, self.limits.message_bytes as u64).map_err(|error| {
            format!(
                "environment {}: {error} (a file is read into one message, at most max_message_bytes = {})",
                self.name, self.limits.message_bytes
            )
        })
    }

    /// Writes a file there, replacing one and making the folders above it.
    ///
    /// # Errors
    ///
    /// The environment does not offer `fs.write`, or the file cannot be written there.
    pub fn write(&self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let info = self.needs(Part::Write)?;
        let (parent, name) = self.split(&info, path)?;
        let rules = Self::rules(&info);
        // The folder above may not exist yet: write below the nearest one that does.
        let (mut dir_path, mut rest) = (parent, name);
        loop {
            match self.provider.open_dir(&dir_path) {
                Ok(dir) => {
                    let options = WriteOptions::default().parents(true);
                    return files::write_replacing(&*dir, &rest, bytes, options)
                        .map_err(|error| format!("environment {}: {error}", self.name));
                }
                Err(error) if files::failure_kind(&error) == Some(files::word::NOT_FOUND) => {
                    let Some((above, last)) = rules.split(&dir_path) else {
                        return Err(format!("environment {}: {error}", self.name));
                    };
                    rest = format!("{last}/{rest}");
                    dir_path = above;
                }
                Err(error) => return Err(format!("environment {}: {error}", self.name)),
            }
        }
    }

    /// A folder's entries, sorted by name.
    ///
    /// # Errors
    ///
    /// The environment does not offer `fs.list`, or the folder cannot be listed there.
    pub fn list(&self, path: &str) -> Result<Vec<DirEntryModel>, String> {
        let info = self.needs(Part::List)?;
        let rules = Self::rules(&info);
        let at = if path_is_absolute(path, rules.syntax) {
            path.to_owned()
        } else {
            let cwd = info.cwd.as_deref().ok_or_else(|| {
                format!(
                    "{path} is relative, and environment {} does not say its working folder: give the full path",
                    self.name
                )
            })?;
            let separator = if rules.syntax == Syntax::Windows {
                '\\'
            } else {
                '/'
            };
            if path == "." {
                cwd.to_owned()
            } else {
                format!("{}{separator}{path}", cwd.trim_end_matches(['/', '\\']))
            }
        };
        let dir = self.open_parent(&at)?;
        files::list(&*dir, ".", 256).map_err(|error| format!("environment {}: {error}", self.name))
    }

    /// What the file or folder at `path` is: its kind and size.
    ///
    /// # Errors
    ///
    /// The environment does not offer `fs.read`, or nothing is there.
    pub fn stat(&self, path: &str) -> Result<FileStat, String> {
        let info = self.needs(Part::Read)?;
        let (parent, name) = self.split(&info, path)?;
        let dir = self.open_parent(&parent)?;
        dir.stat(&name, false)
            .map_err(|error| format!("environment {}: {error}", self.name))
    }

    /// Makes the folder `path`, and the ones above it when `parents`.
    ///
    /// # Errors
    ///
    /// The environment does not offer `fs.write`, or the folder cannot be made there.
    pub fn create_dir(&self, path: &str, parents: bool) -> Result<(), String> {
        let info = self.needs(Part::Write)?;
        let (parent, name) = self.split(&info, path)?;
        let dir = self.open_parent(&parent)?;
        dir.create_dir(&name, None, parents)
            .map_err(|error| format!("environment {}: {error}", self.name))
    }

    /// Removes the file at `path`, or the folder with all it holds when `recursive`.
    ///
    /// # Errors
    ///
    /// The environment does not offer `fs.write`, or nothing can be removed there.
    pub fn remove(&self, path: &str, recursive: bool) -> Result<(), String> {
        let info = self.needs(Part::Write)?;
        let (parent, name) = self.split(&info, path)?;
        let dir = self.open_parent(&parent)?;
        let is_dir = dir
            .stat(&name, false)
            .is_ok_and(|stat| stat.kind == vocab::file_kind::DIR);
        let removed = match (is_dir, recursive) {
            (true, true) => dir.remove_dir_all(&name),
            (true, false) => dir.remove_dir(&name),
            (false, _) => dir.remove_file(&name),
        };
        removed.map_err(|error| format!("environment {}: {error}", self.name))
    }

    /// A capability of the environment's own, by its name.
    ///
    /// # Errors
    ///
    /// The environment does not offer `name`, or its provider refused.
    pub fn call(&self, name: &str, arguments: &str) -> Result<String, String> {
        self.needs_capability(name)?;
        self.provider
            .call(agentic_host::environment::Call::new(name, arguments))
            .map(|answer| answer.text)
            .map_err(|error| format!("environment {}: {error}", self.name))
    }
}

/// Whether `path` is absolute by `syntax`.
fn path_is_absolute(path: &str, syntax: Syntax) -> bool {
    match syntax {
        Syntax::Windows => {
            let bytes = path.as_bytes();
            path.starts_with(['/', '\\'])
                || (bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && (bytes[2] == b'/' || bytes[2] == b'\\'))
        }
        _ => path.starts_with('/'),
    }
}

/// `info`, when the environment `env` it describes can be used and `declares` the capability `word`.
///
/// # Errors
///
/// In words, naming the capability: the environment is down or waiting, or does not offer it.
pub fn offered(
    env: &str,
    info: EnvironmentInfo,
    word: &str,
    declares: impl Fn(&EnvironmentInfo) -> bool,
) -> Result<EnvironmentInfo, String> {
    match info.state {
        State::Ready => {}
        State::Waiting => {
            return Err(format!(
                "environment {env} is waiting: {}",
                info.detail
                    .as_deref()
                    .unwrap_or("it has not approved this host")
            ));
        }
        _ => {
            return Err(format!(
                "environment {env} is down: {}",
                info.detail.as_deref().unwrap_or("it cannot be reached")
            ));
        }
    }
    if declares(&info) {
        return Ok(info);
    }
    let mut has: Vec<&str> = [
        Part::Exec,
        Part::Terminal,
        Part::Read,
        Part::Write,
        Part::List,
    ]
    .into_iter()
    .filter(|part| part.declared(&info))
    .map(Part::word)
    .collect();
    has.extend(info.capabilities.iter().map(|each| each.name.as_str()));
    Err(format!(
        "environment {env} has no capability {word} (it offers {})",
        if has.is_empty() {
            "nothing".to_owned()
        } else {
            has.join(", ")
        }
    ))
}

/// The text a session's agent is given about the environments it has, so that it does not try what is not possible: for each, how
/// it is attached, what it offers and what it lacks of what an agent usually wants.
#[must_use]
pub fn briefing(attached: &[(Arc<Env>, Vec<String>)]) -> String {
    let mut text = String::from("Environments available in this session:\n");
    for (env, ways) in attached {
        let info = env.info();
        text.push_str(&format!(
            "- {} ({}, {}/{}, paths: {}): {}.\n",
            env.name(),
            info.title,
            info.os,
            info.arch,
            info.paths,
            ways.join("; ")
        ));
        if let Some(cwd) = &info.cwd {
            text.push_str(&format!("  Starts in: {cwd}.\n"));
        }
        if !info.shells.is_empty() {
            text.push_str(&format!("  Shells: {}.\n", info.shells.join(", ")));
        }
        match info.state {
            State::Ready => {}
            State::Waiting => text.push_str(&format!(
                "  Not usable yet: waiting. {}\n",
                info.detail.as_deref().unwrap_or("")
            )),
            _ => text.push_str(&format!(
                "  Not usable now: down. {}\n",
                info.detail.as_deref().unwrap_or("")
            )),
        }
        let mut offers: Vec<String> = [
            Part::Exec,
            Part::Terminal,
            Part::Read,
            Part::Write,
            Part::List,
        ]
        .into_iter()
        .filter(|part| part.declared(&info))
        .map(|part| part.word().to_owned())
        .collect();
        offers.extend(info.capabilities.iter().map(|each| {
            if each.facts.is_empty() {
                each.name.clone()
            } else {
                let facts: Vec<String> =
                    each.facts.iter().map(|(k, v)| format!("{k}={v}")).collect();
                format!("{} ({})", each.name, facts.join(", "))
            }
        }));
        text.push_str(&format!(
            "  Offers: {}.\n",
            if offers.is_empty() {
                "nothing".to_owned()
            } else {
                offers.join(", ")
            }
        ));
        let mut lacks: Vec<String> = Vec::new();
        if !Part::Exec.declared(&info) {
            lacks.push("no way to run a program here".to_owned());
        }
        if !Part::Terminal.declared(&info) {
            lacks.push("no interactive shell here".to_owned());
        }
        match (Part::Read.declared(&info), Part::Write.declared(&info)) {
            (false, false) => lacks.push("no files here".to_owned()),
            (true, false) => lacks.push("read-only files here".to_owned()),
            (false, true) => lacks.push("files can be written here and not read".to_owned()),
            (true, true) => {}
        }
        if !lacks.is_empty() {
            text.push_str(&format!("  Lacks: {}.\n", lacks.join("; ")));
        }
    }
    text.push_str(
        "Do not try what an environment lacks: the call is refused and names the missing capability.\n",
    );
    text
}

#[cfg(test)]
mod variable_tests {
    use super::ProcessVariables;
    use agentic_host::SpawnSpec;
    use agentic_host::spawner::Environment as Set;

    #[test]
    fn the_start_s_own_variables_win_and_a_removal_never_takes_one_it_sets() {
        let mut own = Set::new();
        own.insert("MINE", "own");
        own.insert("KEPT", "own");
        let given = ProcessVariables::new()
            .set("MINE", "given")
            .set("OTHER", "given")
            .remove("GONE")
            .remove("KEPT");
        let spec = given.below(SpawnSpec::new("p").environment(own));
        let held = spec.environment.expose();
        assert_eq!(held.get("MINE"), Some("own"));
        assert_eq!(held.get("OTHER"), Some("given"));
        assert_eq!(spec.remove_environment, ["GONE"]);
        let last = ProcessVariables::new()
            .set("A", "1")
            .remove("A")
            .set("A", "2");
        let spec = last.below(SpawnSpec::new("p"));
        assert_eq!(spec.environment.expose().get("A"), Some("2"));
        assert!(spec.remove_environment.is_empty());
    }

    #[test]
    fn debug_names_variables_and_shows_no_value() {
        let text = format!(
            "{:?}",
            ProcessVariables::new()
                .set("TOKEN", "hunter2")
                .remove("GONE")
        );
        assert!(
            text.contains("TOKEN") && text.contains("-GONE") && !text.contains("hunter2"),
            "{text}"
        );
    }
}
