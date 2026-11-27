//! How Pi is given an environment to work in: its **native** backend.
//!
//! Pi builds each of its file and shell tools over an *operations* backend (`createReadTool(cwd, {operations})`, `BashOperations`,
//! ...), and a tool an extension registers under a built-in's name replaces it. [`NativeTools`] writes one such extension for a launch
//! ([`ENVIRONMENT_SOURCE`], loaded with `-e`) whose operations call this program over a loopback channel behind a token, and serves
//! that channel from an environment of `coqui-acp-env`. Pi keeps its rendering, its diffs and its truncation, and a built-in that goes
//! through its operations reaches the environment by construction. The extension fails closed: an operation that cannot reach the host
//! or is refused by it throws, and nothing falls back to this computer. Pi's `find` and `grep` search with programs of the computer
//! it runs on, which the operations do not cover, so the extension has them refuse and say to search with `bash`.
//!
//! The channel is JSON lines: a request is one line holding the `token`, an `op` and its arguments; the answer is one line, or for
//! `exec` lines of `{"data": BASE64}` and then a last one with the `exitCode` (or `timedOut`); a refusal is `{"error": TEXT}`. A
//! connection that ends while a command runs ends the command. Every operation is put to the host's [`CallPolicy`] first.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "threads, sockets and the clock are std's"
)]

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use coqui_acp_env::agentic_host::spawner::ErrorOutput;
use coqui_acp_env::agentic_host::{SpawnSpec, vocab};
use coqui_acp_env::policy::{Action, Call, CallPolicy};
use coqui_acp_env::private::{Private, random_hex};
use coqui_acp_env::remote::{Remote, code_of};
use coqui_acp_env::{Env, Way, Ways};
use serde_json::{Value, json};

/// The ways Pi can be given an environment, the preferred first: its own operations backend, then the environment's tools over MCP.
/// Its tools are its own, so it asks its client for no `fs/*` or `terminal/*`.
pub const ENVIRONMENT_WAYS: Ways = Ways::new(&[Way::Native, Way::Tools]);

/// The extension's source: TypeScript that is also JavaScript, which Pi loads itself. `__CHANNEL__`, `__CWD__`, `__POSIX__` and
/// `__FACTS__` stand where a launch's own values go.
pub const ENVIRONMENT_SOURCE: &str = include_str!("environment.ts");

/// The file the extension is written to.
const FILE: &str = "environment.ts";
/// The longest request line the channel reads, besides the file a write carries.
const ENVELOPE: usize = 64 * 1024;

/// Whether two strings are the same, taking as long for any two of the same length.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0_u8, |all, (x, y)| all | (x ^ y))
            == 0
}

/// What the channel's connections share.
struct Shared {
    env: Arc<Env>,
    policy: Arc<dyn CallPolicy>,
    token: String,
}

/// The extension for one launch of Pi, and the channel it calls. Both end when this is dropped, and the extension's file is removed.
pub struct NativeTools {
    addr: SocketAddr,
    token: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    private: Private,
    extension: PathBuf,
}

impl core::fmt::Debug for NativeTools {
    /// Never the token.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NativeTools")
            .field("addr", &self.addr)
            .field("extension", &self.extension)
            .finish_non_exhaustive()
    }
}

/// `value` as a JavaScript literal: JSON, with the two line separators JavaScript used to read as line ends written out.
fn literal(value: &Value) -> String {
    value
        .to_string()
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

impl NativeTools {
    /// Serves `env` to Pi: opens the channel and writes the extension, in a private directory of its own. `cwd` is where Pi's tools
    /// start there; the environment's own working folder when it names none.
    ///
    /// # Errors
    ///
    /// The channel cannot be opened or the extension cannot be written, or the environment names no working folder and none was given.
    pub fn start(
        env: Arc<Env>,
        policy: Arc<dyn CallPolicy>,
        cwd: Option<&str>,
    ) -> io::Result<Self> {
        let info = env.info();
        let cwd = cwd
            .map(str::to_owned)
            .or_else(|| info.cwd.clone())
            .ok_or_else(|| io::Error::other("the environment names no working folder: give one"))?;
        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let token = random_hex()?;
        let posix = info
            .syntax()
            .is_none_or(|syntax| syntax == coqui_acp_env::agentic_host::path::Syntax::Posix);
        let source = ENVIRONMENT_SOURCE
            .replace(
                "__CHANNEL__",
                &literal(&json!({"host": "127.0.0.1", "port": addr.port(), "token": token})),
            )
            .replace("__CWD__", &literal(&json!(cwd)))
            .replace("__POSIX__", &literal(&json!(posix)))
            .replace(
                "__FACTS__",
                &literal(&json!({
                    "name": env.name(),
                    "os": info.os,
                    "arch": info.arch,
                    "shell": info.shells.first().map_or("sh", String::as_str),
                })),
            );
        let private = Private::new("coqui-acp-pi-environment");
        let extension = private.ensure()?.join(FILE);
        std::fs::write(&extension, source)?;
        let shared = Arc::new(Shared {
            env,
            policy,
            token: token.clone(),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("coqui-acp-pi-environment".to_owned())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((stream, from)) => {
                                if !from.ip().is_loopback()
                                    || stream.set_nonblocking(false).is_err()
                                {
                                    continue;
                                }
                                let shared = Arc::clone(&shared);
                                let _ = std::thread::Builder::new()
                                    .name("coqui-acp-pi-environment-call".to_owned())
                                    .spawn(move || serve(&stream, &shared));
                            }
                            Err(_) => std::thread::sleep(Duration::from_millis(20)),
                        }
                    }
                })?
        };
        Ok(Self {
            addr,
            token,
            stop,
            thread: Some(thread),
            private,
            extension,
        })
    }

    /// The extension's file, for Pi's `-e`.
    #[must_use]
    pub fn extension(&self) -> &Path {
        &self.extension
    }

    /// The arguments that load the extension: `-e` and its file. A launch's `extra_args` takes them.
    #[must_use]
    pub fn arguments(&self) -> [std::ffi::OsString; 2] {
        ["-e".into(), self.extension.clone().into_os_string()]
    }

    /// The channel's address, and the token a request holds.
    #[must_use]
    pub fn channel(&self) -> (SocketAddr, &str) {
        (self.addr, &self.token)
    }

    /// The private directory the extension is in.
    #[must_use]
    pub fn directory(&self) -> &Path {
        self.private.path()
    }
}

impl Drop for NativeTools {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn reply(stream: &TcpStream, value: &Value) {
    let mut out = value.to_string().into_bytes();
    out.push(b'\n');
    let _ = (&*stream).write_all(&out);
}

fn text<'a>(request: &'a Value, key: &str) -> Result<&'a str, String> {
    request
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{key} is text"))
}

/// One connection: its request line, checked against the token, and the operation it names.
fn serve(stream: &TcpStream, shared: &Shared) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let limit = shared.env.limits().message_bytes.saturating_add(ENVELOPE) as u64;
    let mut line = Vec::new();
    let mut reader = BufReader::new(stream);
    if reader
        .by_ref()
        .take(limit)
        .read_until(b'\n', &mut line)
        .is_err()
        || line.last() != Some(&b'\n')
    {
        return;
    }
    let Ok(request) = serde_json::from_slice::<Value>(&line) else {
        return;
    };
    // A request that does not hold the token is dropped unanswered.
    if !request
        .get("token")
        .and_then(Value::as_str)
        .is_some_and(|given| same(given, &shared.token))
    {
        return;
    }
    let _ = stream.set_read_timeout(None);
    let done = match request.get("op").and_then(Value::as_str) {
        Some("exec") => exec(stream, shared, &request),
        Some(op) => operate(shared, op, &request).map(|answer| reply(stream, &answer)),
        None => Err("op is text".to_owned()),
    };
    if let Err(why) = done {
        reply(stream, &json!({"error": why}));
    }
}

fn judge(shared: &Shared, action: Action<'_>) -> Result<(), String> {
    let info = shared.env.info();
    shared
        .policy
        .judge(&Call::new(shared.env.name(), &info, action))
}

/// A file or folder operation: the answer, or why it was refused.
fn operate(shared: &Shared, op: &str, request: &Value) -> Result<Value, String> {
    let env = &shared.env;
    let path = text(request, "path")?;
    match op {
        "read" => {
            judge(shared, Action::Read(path))?;
            Ok(json!({"b64": data_encoding::BASE64.encode(&env.read(path)?)}))
        }
        "access" => {
            judge(shared, Action::Read(path))?;
            env.stat(path)?;
            Ok(json!({}))
        }
        "exists" => {
            judge(shared, Action::Read(path))?;
            Ok(json!({"exists": env.stat(path).is_ok()}))
        }
        "stat" => {
            judge(shared, Action::Read(path))?;
            Ok(json!({"dir": env.stat(path)?.kind == vocab::file_kind::DIR}))
        }
        "readdir" => {
            judge(shared, Action::List(path))?;
            Ok(
                json!({"names": env.list(path)?.into_iter().map(|entry| entry.name).collect::<Vec<_>>()}),
            )
        }
        "write" => {
            let bytes = data_encoding::BASE64
                .decode(text(request, "b64")?.as_bytes())
                .map_err(|_| "b64 is base64".to_owned())?;
            judge(shared, Action::Write(path))?;
            env.write(path, &bytes)?;
            Ok(json!({}))
        }
        "mkdir" => {
            judge(shared, Action::Write(path))?;
            env.create_dir(path, true)?;
            Ok(json!({}))
        }
        other => Err(format!("{other} is not an operation of this channel")),
    }
}

/// The program and the arguments that run `command` in an environment whose first shell is `shell`.
fn shell_command(shell: &str, os: &str) -> (String, Vec<&'static str>) {
    match shell {
        "powershell" | "pwsh" => (shell.to_owned(), vec!["-NoProfile", "-Command"]),
        "cmd" => ("cmd.exe".to_owned(), vec!["/c"]),
        "" if os == "windows" => ("cmd.exe".to_owned(), vec!["/c"]),
        "" => ("sh".to_owned(), vec!["-c"]),
        other => (other.to_owned(), vec!["-c"]),
    }
}

/// Runs a command, sending its output as it comes and then how it ended; a connection that ends first ends the command.
fn exec(stream: &TcpStream, shared: &Shared, request: &Value) -> Result<(), String> {
    let command = text(request, "command")?;
    let cwd = request.get("cwd").and_then(Value::as_str);
    judge(shared, Action::Shell { command })?;
    let info = shared.env.needs(coqui_acp_env::Part::Exec)?;
    let (program, args) = shell_command(info.shells.first().map_or("", String::as_str), &info.os);
    let mut spec = SpawnSpec::new(program);
    for arg in args {
        spec = spec.arg(arg);
    }
    spec = spec.arg(command).error_output(ErrorOutput::Merged);
    if let Some(cwd) = cwd {
        spec = spec.cwd(cwd);
    }
    let process = Remote::new(shared.env.start(spec)?);
    drop(process.input());
    let gone = Arc::new(AtomicBool::new(false));
    let pump = {
        let (process, gone, sink) = (
            process.clone(),
            Arc::clone(&gone),
            stream.try_clone().map_err(|error| error.to_string())?,
        );
        std::thread::Builder::new()
            .name("coqui-acp-pi-environment-output".to_owned())
            .spawn(move || {
                let mut output = process.output();
                let mut buf = [0_u8; 8192];
                while let Ok(n) = output.read(&mut buf)
                    && n > 0
                {
                    let mut line = json!({"data": data_encoding::BASE64.encode(&buf[..n])})
                        .to_string()
                        .into_bytes();
                    line.push(b'\n');
                    if (&sink).write_all(&line).is_err() {
                        gone.store(true, Ordering::SeqCst);
                        return;
                    }
                }
            })
            .map_err(|error| error.to_string())?
    };
    // Pi sends nothing after its request: its end is the call having been aborted.
    let watcher = stream.try_clone().ok().and_then(|mut watched| {
        let gone = Arc::clone(&gone);
        std::thread::Builder::new()
            .name("coqui-acp-pi-environment-peer".to_owned())
            .spawn(move || {
                let mut byte = [0_u8; 1];
                let _ = watched.read(&mut byte);
                gone.store(true, Ordering::SeqCst);
            })
            .ok()
    });
    let (started, limit) = (
        Instant::now(),
        request
            .get("timeout")
            .and_then(Value::as_f64)
            .filter(|seconds| *seconds > 0.0),
    );
    let mut timed_out = false;
    loop {
        match process.exit(200) {
            Ok(exit) if !exit.running => break,
            Ok(_) => {}
            Err(_) => {
                let _ = process.kill();
                break;
            }
        }
        if gone.load(Ordering::SeqCst) {
            let _ = process.kill();
            break;
        }
        if limit.is_some_and(|seconds| started.elapsed().as_secs_f64() >= seconds) {
            timed_out = true;
            let _ = process.kill();
            break;
        }
    }
    let _ = pump.join();
    let code = process.exit(0).map_or(-1, |exit| code_of(&exit));
    if timed_out {
        reply(stream, &json!({"done": true, "timedOut": true}));
    } else {
        reply(stream, &json!({"done": true, "exitCode": code}));
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
    if let Some(watcher) = watcher {
        let _ = watcher.join();
    }
    Ok(())
}
