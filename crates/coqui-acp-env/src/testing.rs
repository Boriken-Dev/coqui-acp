//! A stand-in environment for tests (feature `testing`): files held in memory and a few scripted programs, behind the real
//! [`Environment`] kind, so what a test drives is the code a host drives, and nothing real is touched or spent.
//!
//! The programs it runs, by name (`sh`, `bash`, `pwsh` and `cmd` run their `-c` or `-Command` text the same way, or line by line
//! from standard input when started on a terminal): `echo ARGS`, `cat [PATH]` (with no path it echoes its input until closed),
//! `printenv NAME`, `pwd`, `exit N`, `true`, `false`, `fail` (exits 3) and `hang` (runs until it is killed, also as a shell's whole command). Any other program is
//! not found. Paths are POSIX and absolute; a folder exists while a file is below it or it was made.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use agentic_host::environment::{Call, CallAnswer, Capability, State};
use agentic_host::files::{self, DirReader, Directory, File};
use agentic_host::guatiao::library::{Object, ProviderError};
use agentic_host::guatiao::{Secret, Status};
use agentic_host::model::{DirEntryModel, FileStat, OpenModel, SourceInfo, TimeModel};
use agentic_host::spawner::{
    FileInfo, HarnessNotice, LinkState, ProcessExit, ProcessSpawner, READ_TIMED_OUT, SecretBytes,
    SpawnedProcess, SpawnerInfo, TerminalSize,
};
use agentic_host::{Environment, EnvironmentInfo, SpawnSpec, vocab};

use crate::lock;

/// The files and the record of what reached the environment.
#[derive(Default)]
struct Mem {
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    dirs: Mutex<BTreeSet<String>>,
    log: Mutex<Vec<String>>,
}

impl Mem {
    fn note(&self, line: String) {
        lock(&self.log).push(line);
    }

    fn is_dir(&self, path: &str) -> bool {
        if path == "/" || lock(&self.dirs).contains(path) {
            return true;
        }
        let prefix = format!("{path}/");
        lock(&self.files)
            .keys()
            .any(|file| file.starts_with(&prefix))
            || lock(&self.dirs).iter().any(|dir| dir.starts_with(&prefix))
    }
}

/// `base` joined with `relative`, with `.` and `..` folded.
fn join(base: &str, relative: &str) -> Result<String, ProviderError> {
    let mut names: Vec<&str> = if relative.starts_with('/') {
        Vec::new()
    } else {
        base.split('/').filter(|n| !n.is_empty()).collect()
    };
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if names.pop().is_none() {
                    return Err(files::failure(files::word::OUTSIDE, "above the root"));
                }
            }
            name => names.push(name),
        }
    }
    Ok(format!("/{}", names.join("/")))
}

struct MemDir {
    mem: Arc<Mem>,
    at: String,
}

impl Directory for MemDir {
    fn open_dir(&self, relative: &str) -> Result<Object<dyn Directory>, ProviderError> {
        let at = join(&self.at, relative)?;
        if !self.mem.is_dir(&at) {
            return Err(files::failure(
                files::word::NOT_FOUND,
                &format!("{at} is not a folder"),
            ));
        }
        Ok(MemDir {
            mem: Arc::clone(&self.mem),
            at,
        }
        .into_object())
    }

    fn stat(&self, relative: &str, _follow: bool) -> Result<FileStat, ProviderError> {
        let at = join(&self.at, relative)?;
        if let Some(bytes) = lock(&self.mem.files).get(&at) {
            return Ok(FileStat::new(vocab::file_kind::FILE, bytes.len() as u64));
        }
        if self.mem.is_dir(&at) {
            return Ok(FileStat::new(vocab::file_kind::DIR, 0));
        }
        Err(files::failure(
            files::word::NOT_FOUND,
            &format!("{at} is not there"),
        ))
    }

    fn read_dir(&self, relative: &str) -> Result<Object<dyn DirReader>, ProviderError> {
        let at = join(&self.at, relative)?;
        if !self.mem.is_dir(&at) {
            return Err(files::failure(
                files::word::NOT_FOUND,
                &format!("{at} is not a folder"),
            ));
        }
        self.mem.note(format!("list {at}"));
        let prefix = if at == "/" {
            "/".to_owned()
        } else {
            format!("{at}/")
        };
        let mut seen: BTreeMap<String, FileStat> = BTreeMap::new();
        for (path, bytes) in lock(&self.mem.files).iter() {
            if let Some(rest) = path.strip_prefix(&prefix) {
                match rest.split_once('/') {
                    None => {
                        seen.insert(
                            rest.to_owned(),
                            FileStat::new(vocab::file_kind::FILE, bytes.len() as u64),
                        );
                    }
                    Some((name, _)) => {
                        seen.entry(name.to_owned())
                            .or_insert_with(|| FileStat::new(vocab::file_kind::DIR, 0));
                    }
                }
            }
        }
        for dir in lock(&self.mem.dirs).iter() {
            if let Some(rest) = dir.strip_prefix(&prefix) {
                let name = rest.split('/').next().unwrap_or(rest);
                seen.entry(name.to_owned())
                    .or_insert_with(|| FileStat::new(vocab::file_kind::DIR, 0));
            }
        }
        let entries = seen
            .into_iter()
            .map(|(name, stat)| DirEntryModel::new(&name, Some(stat)))
            .collect();
        Ok(Entries(Mutex::new(Some(entries))).into_object())
    }

    fn open_file(
        &self,
        relative: &str,
        options: OpenModel,
    ) -> Result<Object<dyn File>, ProviderError> {
        let at = join(&self.at, relative)?;
        let parent_is_there = {
            let parent =
                at.rsplit_once('/').map_or(
                    "/",
                    |(parent, _)| if parent.is_empty() { "/" } else { parent },
                );
            self.mem.is_dir(parent)
        };
        {
            let mut held = lock(&self.mem.files);
            let there = held.contains_key(&at);
            if options.create_new && there {
                return Err(files::failure(files::word::EXISTS, &format!("{at} exists")));
            }
            if !(there || options.create || options.create_new) {
                return Err(files::failure(
                    files::word::NOT_FOUND,
                    &format!("{at} is not there"),
                ));
            }
            if !there {
                if !parent_is_there {
                    return Err(files::failure(
                        files::word::NOT_FOUND,
                        &format!("the folder above {at} is not there"),
                    ));
                }
                held.insert(at.clone(), Vec::new());
            } else if options.truncate {
                held.insert(at.clone(), Vec::new());
            }
        }
        self.mem.note(format!(
            "open {at}{}",
            if options.write { " for writing" } else { "" }
        ));
        Ok(MemFile {
            mem: Arc::clone(&self.mem),
            at,
        }
        .into_object())
    }

    fn create_dir(
        &self,
        relative: &str,
        _mode: Option<u32>,
        parents: bool,
    ) -> Result<(), ProviderError> {
        let at = join(&self.at, relative)?;
        if !parents {
            let parent =
                at.rsplit_once('/').map_or(
                    "/",
                    |(parent, _)| if parent.is_empty() { "/" } else { parent },
                );
            if !self.mem.is_dir(parent) {
                return Err(files::failure(
                    files::word::NOT_FOUND,
                    &format!("{parent} is not a folder"),
                ));
            }
        }
        lock(&self.mem.dirs).insert(at);
        Ok(())
    }

    fn remove_dir(&self, _relative: &str) -> Result<(), ProviderError> {
        Err(ProviderError::unsupported(
            "the stand-in removes no folders",
        ))
    }

    fn remove_dir_all(&self, _relative: &str) -> Result<(), ProviderError> {
        Err(ProviderError::unsupported(
            "the stand-in removes no folders",
        ))
    }

    fn remove_file(&self, relative: &str) -> Result<(), ProviderError> {
        let at = join(&self.at, relative)?;
        self.mem.note(format!("remove {at}"));
        lock(&self.mem.files)
            .remove(&at)
            .map(drop)
            .ok_or_else(|| files::failure(files::word::NOT_FOUND, &format!("{at} is not there")))
    }

    fn rename(&self, from: &str, to: &str, overwrite: bool) -> Result<(), ProviderError> {
        let (from, to) = (join(&self.at, from)?, join(&self.at, to)?);
        let mut held = lock(&self.mem.files);
        if !overwrite && held.contains_key(&to) {
            return Err(files::failure(files::word::EXISTS, &format!("{to} exists")));
        }
        let bytes = held.remove(&from).ok_or_else(|| {
            files::failure(files::word::NOT_FOUND, &format!("{from} is not there"))
        })?;
        held.insert(to, bytes);
        Ok(())
    }

    fn symlink(
        &self,
        _target: &str,
        _link: &str,
        _to_directory: bool,
    ) -> Result<(), ProviderError> {
        Err(ProviderError::unsupported("the stand-in makes no links"))
    }

    fn read_link(&self, _relative: &str) -> Result<String, ProviderError> {
        Err(ProviderError::unsupported("the stand-in makes no links"))
    }

    fn set_times(
        &self,
        _relative: &str,
        _accessed: Option<TimeModel>,
        _modified: Option<TimeModel>,
    ) -> Result<(), ProviderError> {
        Ok(())
    }

    fn set_mode(&self, _relative: &str, _mode: u32) -> Result<(), ProviderError> {
        Ok(())
    }

    fn set_readonly(&self, _relative: &str, _readonly: bool) -> Result<(), ProviderError> {
        Ok(())
    }
}

struct Entries(Mutex<Option<Vec<DirEntryModel>>>);

impl DirReader for Entries {
    fn next(&self, _max: u64) -> Result<Vec<DirEntryModel>, ProviderError> {
        Ok(lock(&self.0).take().unwrap_or_default())
    }
}

struct MemFile {
    mem: Arc<Mem>,
    at: String,
}

impl agentic_host::FileOffers for MemFile {}

impl File for MemFile {
    fn read_at(&self, offset: u64, dst: &mut [u8]) -> Result<u64, ProviderError> {
        let held = lock(&self.mem.files);
        let bytes = held
            .get(&self.at)
            .ok_or_else(|| files::failure(files::word::NOT_FOUND, "the file went"))?;
        let from = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        let count = dst.len().min(bytes.len() - from);
        dst[..count].copy_from_slice(&bytes[from..from + count]);
        Ok(count as u64)
    }

    fn write_at(&self, offset: u64, data: &[u8]) -> Result<u64, ProviderError> {
        let mut held = lock(&self.mem.files);
        let bytes = held
            .get_mut(&self.at)
            .ok_or_else(|| files::failure(files::word::NOT_FOUND, "the file went"))?;
        let from = usize::try_from(offset).unwrap_or(usize::MAX);
        if bytes.len() < from + data.len() {
            bytes.resize(from + data.len(), 0);
        }
        bytes[from..from + data.len()].copy_from_slice(data);
        Ok(data.len() as u64)
    }

    fn set_len(&self, len: u64) -> Result<(), ProviderError> {
        if let Some(bytes) = lock(&self.mem.files).get_mut(&self.at) {
            bytes.resize(usize::try_from(len).unwrap_or(0), 0);
        }
        Ok(())
    }

    fn sync(&self) -> Result<(), ProviderError> {
        Ok(())
    }

    fn stat(&self) -> Result<FileStat, ProviderError> {
        let len = lock(&self.mem.files).get(&self.at).map_or(0, Vec::len);
        Ok(FileStat::new(vocab::file_kind::FILE, len as u64))
    }

    fn set_modified(&self, _time: TimeModel) -> Result<(), ProviderError> {
        Ok(())
    }

    fn set_mode(&self, _mode: u32) -> Result<(), ProviderError> {
        Ok(())
    }
}

/// What a program run so far has written and whether it ended.
#[derive(Default)]
struct Run {
    output: VecDeque<u8>,
    input: VecDeque<u8>,
    input_closed: bool,
    exit: Option<(Option<i64>, Option<i64>)>,
    killed: bool,
}

struct Process {
    state: Arc<(Mutex<Run>, Condvar)>,
}

impl Process {
    fn finish(state: &(Mutex<Run>, Condvar), code: i64) {
        let mut run = lock(&state.0);
        if run.exit.is_none() {
            run.exit = Some((Some(code), None));
        }
        state.1.notify_all();
    }
}

impl agentic_host::SpawnedProcessOffers for Process {}

impl SpawnedProcess for Process {
    fn write(&self, bytes: &[u8]) -> Result<(), ProviderError> {
        let mut run = lock(&self.state.0);
        run.input.extend(bytes);
        self.state.1.notify_all();
        Ok(())
    }

    fn close_input(&self) -> Result<(), ProviderError> {
        lock(&self.state.0).input_closed = true;
        self.state.1.notify_all();
        Ok(())
    }

    fn read(&self, dst: &mut [u8], timeout_ms: u64) -> Result<i64, ProviderError> {
        let until = Instant::now() + Duration::from_millis(timeout_ms);
        let mut run = lock(&self.state.0);
        loop {
            if !run.output.is_empty() {
                let count = dst.len().min(run.output.len());
                for slot in dst.iter_mut().take(count) {
                    *slot = run.output.pop_front().unwrap_or(0);
                }
                return Ok(count as i64);
            }
            if run.exit.is_some() {
                return Ok(0);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(READ_TIMED_OUT);
            }
            run = self
                .state
                .1
                .wait_timeout(run, left)
                .map_or_else(|poisoned| poisoned.into_inner().0, |(run, _)| run);
        }
    }

    fn read_error(&self, _dst: &mut [u8], _timeout_ms: u64) -> Result<i64, ProviderError> {
        Ok(0)
    }

    fn resize(&self, _size: TerminalSize) -> Result<(), ProviderError> {
        Ok(())
    }

    fn wait(&self, timeout_ms: u64) -> Result<ProcessExit, ProviderError> {
        let until = Instant::now() + Duration::from_millis(timeout_ms);
        let mut run = lock(&self.state.0);
        loop {
            if let Some((code, signal)) = run.exit {
                return Ok(ProcessExit::ended(code, signal));
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(ProcessExit::running());
            }
            run = self
                .state
                .1
                .wait_timeout(run, left)
                .map_or_else(|poisoned| poisoned.into_inner().0, |(run, _)| run);
        }
    }

    fn kill(&self) -> Result<(), ProviderError> {
        let mut run = lock(&self.state.0);
        run.killed = true;
        if run.exit.is_none() {
            run.exit = Some((None, Some(9)));
        }
        self.state.1.notify_all();
        Ok(())
    }

    fn link(&self) -> Result<LinkState, ProviderError> {
        Ok(LinkState::up())
    }
}

/// Runs one line of the stand-in's shell; the status, and what it wrote.
fn run_line(mem: &Mem, line: &str, env: &BTreeMap<String, String>, cwd: &str) -> (i64, String) {
    let words: Vec<&str> = line.split_whitespace().collect();
    match words.as_slice() {
        [] | ["true"] => (0, String::new()),
        ["false"] => (1, String::new()),
        ["exit", code] => (code.parse().unwrap_or(2), String::new()),
        ["exit"] => (0, String::new()),
        ["echo", rest @ ..] => (0, format!("{}\n", rest.join(" "))),
        ["pwd"] => (0, format!("{cwd}\n")),
        ["printenv", name] => env
            .get(*name)
            .map_or((1, String::new()), |value| (0, format!("{value}\n"))),
        ["cat", paths @ ..] => {
            let mut out = String::new();
            for path in paths {
                let Ok(at) = join(cwd, path) else {
                    return (1, format!("cat: {path}\n"));
                };
                match lock(&mem.files).get(&at) {
                    Some(bytes) => out.push_str(&String::from_utf8_lossy(bytes)),
                    None => return (1, format!("cat: {path}: not found\n")),
                }
            }
            (0, out)
        }
        _ => (127, format!("{line}: not found\n")),
    }
}

fn start(mem: &Arc<Mem>, spec: &SpawnSpec) -> Result<Object<dyn SpawnedProcess>, ProviderError> {
    let mut argv = vec![spec.program.clone()];
    argv.extend(spec.args.iter().cloned());
    mem.note(format!("spawn {}", argv.join(" ")));
    let env: BTreeMap<String, String> = spec
        .environment
        .expose()
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let cwd = spec.cwd.clone().unwrap_or_else(|| "/work".to_owned());
    let state: Arc<(Mutex<Run>, Condvar)> = Arc::default();
    let name = spec
        .program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(&spec.program)
        .trim_end_matches(".exe")
        .to_owned();
    let interactive = spec.terminal.is_some();
    let shell = matches!(
        name.as_str(),
        "sh" | "bash" | "zsh" | "pwsh" | "cmd" | "powershell"
    );
    if !shell
        && !matches!(
            name.as_str(),
            "echo" | "cat" | "printenv" | "pwd" | "exit" | "true" | "false" | "fail" | "hang"
        )
    {
        return Err(ProviderError::new(
            Status::GUATIAO_ERR_NOT_FOUND,
            &format!(
                "not_found: {} is not a program of the stand-in",
                spec.program
            ),
        ));
    }
    let worker = {
        let (state, mem, args) = (Arc::clone(&state), Arc::clone(mem), spec.args.clone());
        move || {
            let say = |text: &str| {
                let mut run = lock(&state.0);
                run.output.extend(text.as_bytes());
                state.1.notify_all();
            };
            match name.as_str() {
                "fail" => Process::finish(&state, 3),
                "hang" => {
                    let mut run = lock(&state.0);
                    while !run.killed {
                        run = state
                            .1
                            .wait(run)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                    }
                }
                "cat" if args.is_empty() => {
                    let mut run = lock(&state.0);
                    loop {
                        if !run.input.is_empty() {
                            let taken: Vec<u8> = run.input.drain(..).collect();
                            run.output.extend(taken);
                            state.1.notify_all();
                        } else if run.input_closed || run.killed {
                            break;
                        }
                        run = state
                            .1
                            .wait(run)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                    }
                    drop(run);
                    Process::finish(&state, 0);
                }
                _ if shell && interactive => {
                    loop {
                        let line = {
                            let mut run = lock(&state.0);
                            loop {
                                if let Some(end) = run.input.iter().position(|b| *b == b'\n') {
                                    let line: Vec<u8> = run.input.drain(..=end).collect();
                                    break Some(String::from_utf8_lossy(&line).trim().to_owned());
                                }
                                if run.input_closed || run.killed {
                                    break None;
                                }
                                run = state
                                    .1
                                    .wait(run)
                                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                            }
                        };
                        let Some(line) = line else { break };
                        if line.starts_with("exit") {
                            let (code, _) = run_line(&mem, &line, &env, &cwd);
                            Process::finish(&state, code);
                            return;
                        }
                        let (_, out) = run_line(&mem, &line, &env, &cwd);
                        say(&out);
                    }
                    Process::finish(&state, 0);
                }
                _ if shell
                    && args
                        .iter()
                        .skip_while(|arg| !matches!(arg.as_str(), "-c" | "-Command" | "/c"))
                        .nth(1)
                        .is_some_and(|line| line.trim() == "hang") =>
                {
                    let mut run = lock(&state.0);
                    while !run.killed {
                        run = state
                            .1
                            .wait(run)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                    }
                }
                _ => {
                    let line = if shell {
                        args.iter()
                            .skip_while(|arg| !matches!(arg.as_str(), "-c" | "-Command" | "/c"))
                            .nth(1)
                            .cloned()
                            .unwrap_or_default()
                    } else {
                        format!("{name} {}", args.join(" "))
                    };
                    let (code, out) = run_line(&mem, &line, &env, &cwd);
                    say(&out);
                    Process::finish(&state, code);
                }
            }
        }
    };
    std::thread::spawn(worker);
    Ok(Process { state }.into_object())
}

struct Spawner {
    mem: Arc<Mem>,
}

impl agentic_host::ProcessSpawnerOffers for Spawner {}

impl ProcessSpawner for Spawner {
    fn describe(&self) -> Result<SpawnerInfo, ProviderError> {
        let mut info = SpawnerInfo::new("linux", "x86_64", false);
        info.terminal = true;
        Ok(info)
    }

    fn spawn(&self, spec: SpawnSpec) -> Result<Object<dyn SpawnedProcess>, ProviderError> {
        start(&self.mem, &spec)
    }

    fn write_file(
        &self,
        _path: &str,
        _bytes: Secret<SecretBytes>,
        _private: bool,
    ) -> Result<(), ProviderError> {
        Err(ProviderError::unsupported(
            "the stand-in keeps no private files",
        ))
    }

    fn read_file(
        &self,
        _path: &str,
        _max_bytes: u64,
    ) -> Result<Secret<SecretBytes>, ProviderError> {
        Err(ProviderError::unsupported(
            "the stand-in keeps no private files",
        ))
    }

    fn file_info(&self, _path: &str) -> Result<Option<FileInfo>, ProviderError> {
        Err(ProviderError::unsupported(
            "the stand-in keeps no private files",
        ))
    }

    fn remove_file(&self, _path: &str) -> Result<(), ProviderError> {
        Err(ProviderError::unsupported(
            "the stand-in keeps no private files",
        ))
    }

    fn notice(&self, _notice: HarnessNotice) -> Result<(), ProviderError> {
        Ok(())
    }
}

/// An in-memory environment: files, a few scripted programs and a record of what reached it.
pub struct MemoryEnvironment {
    mem: Arc<Mem>,
    info: Mutex<EnvironmentInfo>,
    capability_answer: Mutex<Option<String>>,
}

impl core::fmt::Debug for MemoryEnvironment {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("MemoryEnvironment")
    }
}

impl Default for MemoryEnvironment {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryEnvironment {
    /// A Linux environment that runs programs, opens terminals, reads and writes files below `/`, and starts in `/work`.
    #[must_use]
    pub fn new() -> Self {
        let mut info = EnvironmentInfo::new("Memory", "linux", "x86_64");
        info.cwd = Some("/work".to_owned());
        info.home = Some("/home/me".to_owned());
        info.shells = vec!["sh".to_owned()];
        let mut spawner = SpawnerInfo::new("linux", "x86_64", false);
        spawner.terminal = true;
        info.spawner = Some(spawner);
        info.files = Some(SourceInfo::new(
            "memory",
            &[vocab::files::READ, vocab::files::WRITE],
            &[],
        ));
        let mem = Arc::new(Mem::default());
        lock(&mem.dirs).insert("/work".to_owned());
        Self {
            mem,
            info: Mutex::new(info),
            capability_answer: Mutex::new(None),
        }
    }

    /// With the file `path` holding `bytes`.
    #[must_use]
    pub fn with_file(self, path: &str, bytes: &[u8]) -> Self {
        lock(&self.mem.files).insert(path.to_owned(), bytes.to_vec());
        self
    }

    /// With no way to run programs.
    #[must_use]
    pub fn without_exec(self) -> Self {
        lock(&self.info).spawner = None;
        self
    }

    /// With files that cannot be written.
    #[must_use]
    pub fn read_only(self) -> Self {
        lock(&self.info).files = Some(SourceInfo::new(
            "memory",
            &[vocab::files::READ],
            &[vocab::files::WRITE],
        ));
        self
    }

    /// With no files.
    #[must_use]
    pub fn without_files(self) -> Self {
        lock(&self.info).files = None;
        self
    }

    /// Standing in `state`, with `detail` saying why.
    #[must_use]
    pub fn in_state(self, state: State, detail: &str) -> Self {
        {
            let mut info = lock(&self.info);
            info.state = state;
            info.detail = Some(detail.to_owned());
        }
        self
    }

    /// Whose paths are the host's own (it shares the host's files).
    #[must_use]
    pub fn local(self) -> Self {
        lock(&self.info).local = true;
        self
    }

    /// Offering the capability `name` of its own, which answers `answer`.
    #[must_use]
    pub fn with_capability(self, name: &str, help: &str, answer: &str) -> Self {
        lock(&self.info)
            .capabilities
            .push(Capability::new(name).help(help));
        *lock(&self.capability_answer) = Some(answer.to_owned());
        self
    }

    /// The file `path`, when it is there.
    #[must_use]
    pub fn file(&self, path: &str) -> Option<Vec<u8>> {
        lock(&self.mem.files).get(path).cloned()
    }

    /// Writes the file `path` as the host's own code would not.
    pub fn put(&self, path: &str, bytes: &[u8]) {
        lock(&self.mem.files).insert(path.to_owned(), bytes.to_vec());
    }

    /// What reached the environment, in order: `spawn PROGRAM ARGS`, `open PATH`, `list PATH`, `remove PATH`.
    #[must_use]
    pub fn log(&self) -> Vec<String> {
        lock(&self.mem.log).clone()
    }
}

impl Environment for MemoryEnvironment {
    fn describe(&self) -> Result<EnvironmentInfo, ProviderError> {
        Ok(lock(&self.info).clone())
    }

    fn spawner(&self) -> Result<Object<dyn ProcessSpawner>, ProviderError> {
        if lock(&self.info).spawner.is_none() {
            return Err(ProviderError::unsupported(
                "this environment runs no programs",
            ));
        }
        Ok(Spawner {
            mem: Arc::clone(&self.mem),
        }
        .into_object())
    }

    fn open_dir(&self, path: &str) -> Result<Object<dyn Directory>, ProviderError> {
        if lock(&self.info).files.is_none() {
            return Err(ProviderError::unsupported(
                "this environment serves no files",
            ));
        }
        let at = join("/", path)?;
        if !self.mem.is_dir(&at) {
            return Err(files::failure(
                files::word::NOT_FOUND,
                &format!("{at} is not a folder"),
            ));
        }
        Ok(MemDir {
            mem: Arc::clone(&self.mem),
            at,
        }
        .into_object())
    }

    fn call(&self, request: Call) -> Result<CallAnswer, ProviderError> {
        self.mem
            .note(format!("call {} {}", request.capability, request.arguments));
        lock(&self.capability_answer)
            .clone()
            .map(CallAnswer::new)
            .ok_or_else(|| ProviderError::unsupported("the stand-in offers no capability"))
    }
}
