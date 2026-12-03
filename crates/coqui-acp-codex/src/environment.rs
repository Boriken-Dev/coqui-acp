//! How Codex is given an environment to work in: its **native** backend.
//!
//! Codex's app server works in *environments*, each an exec-server it reaches over a WebSocket: every shell command, file read and
//! write, patch and skill goes through that server by construction, so a tool Codex adds later reaches the environment too. A host
//! registers one with `environment/add` and names it in `thread/start`'s `environments` (Codex 0.166.0 and later; experimental, so
//! the app server's `initialize` must say `experimentalApi`). [`ExecServer`] is that server, in this process, on a loopback port behind
//! a bearer, over an environment of `coqui-acp-env`; [`CodexEnvironment`] says how a launch uses it.
//!
//! What it speaks is the exec-server's own JSON-RPC (no `jsonrpc` member): `initialize`, `process/start|read|write|signal|terminate`
//! with `process/output|exited|closed` notifications, and `fs/readFile|writeFile|createDirectory|getMetadata|readDirectory|
//! canonicalize|remove|copy|open|readBlock|writeBlock|close`. A method it does not have (`fs/walk`, `fs/watchMissing`, the capability
//! discovery, `http/request`) is answered `-32601`, and the processes' output is one stream: the environment's spawner merges a
//! program's standard error into its standard output. Every call is put to the host's [`CallPolicy`] first.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "threads, sockets and the clock are std's"
)]

use std::collections::{BTreeMap, HashMap};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use coqui_acp_env::agentic_host::spawner::{Environment as Variables, ErrorOutput, TerminalSize};
use coqui_acp_env::agentic_host::{SpawnSpec, vocab};
use coqui_acp_env::policy::{Action, Call, CallPolicy};
use coqui_acp_env::private::random_hex;
use coqui_acp_env::remote::{Remote, code_of};
use coqui_acp_env::{Env, Way, Ways};
use serde_json::{Value, json};

/// The ways Codex can be given an environment, the preferred first: its own exec-server backend, then the take-over of its tools by
/// a `PreToolUse` hook ([`crate::take_over`]), which is what a host without the backend uses, then the environment's tools over MCP.
/// It asks its client for no `fs/*` or `terminal/*`.
pub const ENVIRONMENT_WAYS: Ways = Ways::new(&[Way::Native, Way::TakeOver, Way::Tools]);

/// The Codex version that has `environment/add` and `thread/start.environments`.
pub const FIRST_VERSION: &str = "0.166.0";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An environment a launch's thread works in, through [`ExecServer`].
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CodexEnvironment {
    /// The id the app server knows it by.
    pub id: String,
    /// The server's WebSocket address, `ws://127.0.0.1:PORT`.
    pub url: String,
    /// The bearer the server wants, which the app server sends on every connection.
    pub bearer: String,
    /// The thread's working directory there, in the environment's own syntax.
    pub cwd: String,
}

impl core::fmt::Debug for CodexEnvironment {
    /// Never the bearer.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CodexEnvironment")
            .field("id", &self.id)
            .field("url", &self.url)
            .field("cwd", &self.cwd)
            .finish_non_exhaustive()
    }
}

impl CodexEnvironment {
    /// The environment `id` served at `url` behind `bearer`, in which threads start in `cwd`.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        url: impl Into<String>,
        bearer: impl Into<String>,
        cwd: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            url: url.into(),
            bearer: bearer.into(),
            cwd: cwd.into(),
        }
    }

    /// The `environment/add` request's parameters.
    #[must_use]
    pub fn add_params(&self) -> Value {
        json!({"environmentId": self.id, "execServerUrl": self.url, "authBearerToken": self.bearer})
    }

    /// Whether a thread that was opened again (`thread/resume`'s answer) runs in this environment. `thread/resume` takes no
    /// `environments`, so a thread opened again keeps what Codex holds for it; one that does not name this environment first
    /// would run its commands on the machine Codex runs on. A session whose answer does not name it goes on to name it on each
    /// turn ([`thread_environments`](Self::thread_environments)) and confirms it with [`check_turn`](Self::check_turn).
    ///
    /// # Errors
    ///
    /// The reason, when the answer's `thread.environments` does not name this environment first.
    pub fn check_resumed(&self, opened: &Value) -> Result<(), String> {
        let first = opened
            .pointer("/thread/environments/0/environmentId")
            .and_then(Value::as_str);
        if first == Some(self.id.as_str()) {
            return Ok(());
        }
        Err(format!(
            "this thread would run in {}, not in the environment `{}` it was given: `thread/resume` cannot name an environment,              so a thread opened again with one is refused; start a new thread",
            first.map_or_else(
                || "Codex's local environment".to_owned(),
                |other| format!("the environment `{other}`")
            ),
            self.id
        ))
    }

    /// Whether a Codex of `version` takes `environments` on `turn/start`, which is how a thread opened again is given this
    /// environment (`thread/resume` has none). An unknown version passes: the first turn is checked with
    /// [`check_turn`](Self::check_turn).
    ///
    /// # Errors
    ///
    /// The reason, when `version` is earlier than [`FIRST_VERSION`].
    pub fn check_version(&self, version: Option<&str>) -> Result<(), String> {
        let number = |text: &str| -> Option<Vec<u64>> {
            text.split('-')
                .next()?
                .split('.')
                .map(|part| part.parse().ok())
                .collect()
        };
        match (version.and_then(number), number(FIRST_VERSION)) {
            (Some(found), Some(first)) if found < first => Err(format!(
                "this thread would run in Codex's local environment, not in the environment `{}` it was given: Codex {} takes no environment on `turn/start` either (Codex {FIRST_VERSION} does); start a new thread",
                self.id,
                version.unwrap_or_default()
            )),
            _ => Ok(()),
        }
    }

    /// Whether a thread opened again that was given this environment on its turns now runs in it (`thread/read`'s answer, taken
    /// after the first `turn/start`, lists the thread's current environments, primary first).
    ///
    /// # Errors
    ///
    /// The reason, when the answer does not name this environment first.
    pub fn check_turn(&self, read: &Value) -> Result<(), String> {
        let first = read
            .pointer("/thread/environments/0/environmentId")
            .and_then(Value::as_str);
        if first == Some(self.id.as_str()) {
            return Ok(());
        }
        Err(format!(
            "this thread runs in {}, not in the environment `{}` it was given: this Codex did not take the `environments` of `turn/start`; start a new thread",
            first.map_or_else(
                || "Codex's local environment".to_owned(),
                |other| format!("the environment `{other}`")
            ),
            self.id
        ))
    }

    /// The `environments` of `thread/start`, and of each `turn/start` of a thread opened again: this one, as the current
    /// environment.
    #[must_use]
    pub fn thread_environments(&self) -> Value {
        json!([{"environmentId": self.id, "cwd": self.cwd}])
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// WebSocket

/// SHA-1 (RFC 3174), which a WebSocket handshake's accept key is made with.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in message.as_chunks::<64>().0 {
        let mut w = [0_u32; 80];
        for (slot, word) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, next);
        }
        for (slot, add) in state.iter_mut().zip([a, b, c, d, e]) {
            *slot = slot.wrapping_add(add);
        }
    }
    let mut out = [0_u8; 20];
    for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *chunk = word.to_be_bytes();
    }
    out
}

const BASE64: data_encoding::Encoding = data_encoding::BASE64;

/// The `Sec-WebSocket-Accept` of `key` (RFC 6455).
fn accept_key(key: &str) -> String {
    BASE64.encode(&sha1(
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ))
}

/// Whether two strings are the same, taking as long for any two of the same length.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0_u8, |all, (x, y)| all | (x ^ y))
            == 0
}

/// What a connection's reader found.
enum Frame {
    Text(Vec<u8>),
    Ping(Vec<u8>),
    Close,
}

/// Reads one message, joining its fragments; pings and closes come as they are.
fn read_frame(stream: &mut impl Read, limit: usize) -> io::Result<Frame> {
    let mut message: Vec<u8> = Vec::new();
    loop {
        let mut head = [0_u8; 2];
        stream.read_exact(&mut head)?;
        let (fin, opcode) = (head[0] & 0x80 != 0, head[0] & 0x0F);
        let masked = head[1] & 0x80 != 0;
        let mut length = u64::from(head[1] & 0x7F);
        if length == 126 {
            let mut more = [0_u8; 2];
            stream.read_exact(&mut more)?;
            length = u64::from(u16::from_be_bytes(more));
        } else if length == 127 {
            let mut more = [0_u8; 8];
            stream.read_exact(&mut more)?;
            length = u64::from_be_bytes(more);
        }
        if !masked || length > limit as u64 || message.len() as u64 + length > limit as u64 {
            return Err(io::Error::other("a frame the server does not take"));
        }
        let mut key = [0_u8; 4];
        stream.read_exact(&mut key)?;
        let mut payload = vec![0_u8; usize::try_from(length).map_err(io::Error::other)?];
        stream.read_exact(&mut payload)?;
        for (at, byte) in payload.iter_mut().enumerate() {
            *byte ^= key[at % 4];
        }
        match opcode {
            0x8 => return Ok(Frame::Close),
            0x9 => return Ok(Frame::Ping(payload)),
            0xA => {}
            0x1 | 0x0 => {
                message.extend_from_slice(&payload);
                if fin {
                    return Ok(Frame::Text(message));
                }
            }
            _ => {
                return Err(io::Error::other(
                    "a frame of a kind the server does not take",
                ));
            }
        }
    }
}

fn write_frame(stream: &mut impl Write, opcode: u8, payload: &[u8]) -> io::Result<()> {
    let mut head = vec![0x80 | opcode];
    match payload.len() {
        0..=125 => head.push(payload.len() as u8),
        126..=65535 => {
            head.push(126);
            head.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        }
        _ => {
            head.push(127);
            head.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
    }
    stream.write_all(&head)?;
    stream.write_all(payload)?;
    stream.flush()
}

/// One connection's writing end, shared by the thread that answers and the threads that report.
#[derive(Clone)]
struct Wire(Arc<Mutex<TcpStream>>);

impl Wire {
    fn send(&self, value: &Value) {
        let text = value.to_string();
        let _ = write_frame(&mut *lock(&self.0), 0x1, text.as_bytes());
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// Paths

/// `file:` URI of a path in the environment's syntax.
fn to_uri(path: &str, windows: bool) -> String {
    let mut out = String::from("file://");
    let path = path.replace('\\', "/");
    if windows && !path.starts_with('/') {
        out.push('/');
    }
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~:".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The path a `file:` URI names, in the environment's syntax.
fn from_uri(uri: &str, windows: bool) -> Result<String, String> {
    let rest = uri
        .strip_prefix("file://")
        .ok_or("a path must be a file: URI")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let mut bytes = Vec::new();
    let mut at = rest.bytes();
    while let Some(byte) = at.next() {
        if byte == b'%' {
            let (high, low) = (at.next(), at.next());
            let hex = |digit: Option<u8>| digit.and_then(|d| char::from(d).to_digit(16));
            match (hex(high), hex(low)) {
                (Some(high), Some(low)) => bytes.push((high * 16 + low) as u8),
                _ => return Err("a bad escape in a file: URI".to_owned()),
            }
        } else {
            bytes.push(byte);
        }
    }
    let text = String::from_utf8(bytes).map_err(|_| "a path that is not text".to_owned())?;
    // `file:///C:/x` is `C:/x`.
    let drive = text.as_bytes();
    if windows
        && drive.len() >= 3
        && drive[0] == b'/'
        && drive[1].is_ascii_alphabetic()
        && drive[2] == b':'
    {
        return Ok(text[1..].to_owned());
    }
    Ok(text)
}

// ---------------------------------------------------------------------------------------------------------------------------------
// Processes

/// One chunk of a process's output, kept for `process/read`.
struct Chunk {
    seq: u64,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct Progress {
    chunks: Vec<Chunk>,
    next: u64,
    exit: Option<i32>,
    closed: bool,
}

struct Proc {
    remote: Remote,
    progress: Mutex<Progress>,
    changed: Condvar,
    tty: bool,
    pipe_stdin: bool,
}

struct Handle {
    path: String,
    write: bool,
}

/// What a connection holds.
struct Connection {
    env: Arc<Env>,
    policy: Arc<dyn CallPolicy>,
    wire: Wire,
    processes: Mutex<HashMap<String, Arc<Proc>>>,
    handles: Mutex<BTreeMap<String, Handle>>,
    pumps: Mutex<Vec<JoinHandle<()>>>,
    windows: bool,
}

type Answer = Result<Value, (i64, String)>;

const INVALID_PARAMS: i64 = -32602;
const METHOD_NOT_FOUND: i64 = -32601;
const FAILED: i64 = -32603;

fn text<'a>(params: &'a Value, key: &str) -> Result<&'a str, (i64, String)> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or((INVALID_PARAMS, format!("{key} is text")))
}

fn failed(why: String) -> (i64, String) {
    let code = if why.contains(" has no capability ") {
        METHOD_NOT_FOUND
    } else {
        FAILED
    };
    (code, why)
}

fn decode(chunk: &str) -> Result<Vec<u8>, (i64, String)> {
    BASE64
        .decode(chunk.as_bytes())
        .map_err(|_| (INVALID_PARAMS, "a chunk is base64".to_owned()))
}

impl Connection {
    fn path(&self, params: &Value, key: &str) -> Result<String, (i64, String)> {
        from_uri(text(params, key)?, self.windows).map_err(|why| (INVALID_PARAMS, why))
    }

    fn judge(&self, action: Action<'_>) -> Result<(), (i64, String)> {
        let info = self.env.info();
        self.policy
            .judge(&Call::new(self.env.name(), &info, action))
            .map_err(|why| (FAILED, why))
    }

    fn dispatch(self: &Arc<Self>, method: &str, params: &Value) -> Answer {
        match method {
            "initialize" => Ok(self.initialize()),
            "environment/info" => Ok(self.environment_info()),
            "environment/status" => Ok(json!({"status": "ready"})),
            "process/start" => self.start(params),
            "process/read" => self.read(params),
            "process/write" => self.write(params),
            "process/signal" => self.signal(params),
            "process/terminate" => self.terminate(params),
            "fs/readFile" => {
                let path = self.path(params, "path")?;
                self.judge(Action::Read(&path))?;
                let bytes = self.env.read(&path).map_err(failed)?;
                Ok(json!({"dataBase64": BASE64.encode(&bytes)}))
            }
            "fs/writeFile" => {
                let path = self.path(params, "path")?;
                let bytes = decode(text(params, "dataBase64")?)?;
                self.judge(Action::Write(&path))?;
                self.env.write(&path, &bytes).map_err(failed)?;
                Ok(json!({}))
            }
            "fs/createDirectory" => {
                let path = self.path(params, "path")?;
                self.judge(Action::Write(&path))?;
                let parents = params
                    .get("recursive")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                self.env.create_dir(&path, parents).map_err(failed)?;
                Ok(json!({}))
            }
            "fs/getMetadata" => {
                let path = self.path(params, "path")?;
                self.judge(Action::Read(&path))?;
                let stat = self.env.stat(&path).map_err(failed)?;
                Ok(json!({
                    "isDirectory": stat.kind == vocab::file_kind::DIR,
                    "isFile": stat.kind == vocab::file_kind::FILE,
                    "isSymlink": stat.kind == vocab::file_kind::SYMLINK,
                    "size": stat.size,
                    "createdAtMs": stat.created.map_or(0, |time| time.secs.saturating_mul(1000)),
                    "modifiedAtMs": stat.modified.map_or(0, |time| time.secs.saturating_mul(1000)),
                }))
            }
            "fs/readDirectory" => {
                let path = self.path(params, "path")?;
                self.judge(Action::List(&path))?;
                let entries = self.env.list(&path).map_err(failed)?;
                Ok(json!({"entries": entries.iter().map(|entry| {
                    let kind = entry.stat.as_ref().map_or("", |stat| stat.kind.as_str());
                    json!({"fileName": entry.name, "isDirectory": kind == vocab::file_kind::DIR, "isFile": kind == vocab::file_kind::FILE})
                }).collect::<Vec<_>>()}))
            }
            "fs/canonicalize" => {
                let path = self.path(params, "path")?;
                self.judge(Action::Read(&path))?;
                self.env.stat(&path).map_err(failed)?;
                Ok(json!({"path": to_uri(&path, self.windows)}))
            }
            "fs/remove" => {
                let path = self.path(params, "path")?;
                self.judge(Action::Write(&path))?;
                let force = params
                    .get("force")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let recursive = params
                    .get("recursive")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match self.env.remove(&path, recursive) {
                    Ok(()) => Ok(json!({})),
                    Err(_) if force && self.env.stat(&path).is_err() => Ok(json!({})),
                    Err(why) => Err(failed(why)),
                }
            }
            "fs/copy" => {
                let (from, to) = (
                    self.path(params, "sourcePath")?,
                    self.path(params, "destinationPath")?,
                );
                if params
                    .get("recursive")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    return Err((
                        METHOD_NOT_FOUND,
                        "a recursive copy is not served here: copy each file".to_owned(),
                    ));
                }
                self.judge(Action::Read(&from))?;
                self.judge(Action::Write(&to))?;
                let bytes = self.env.read(&from).map_err(failed)?;
                self.env.write(&to, &bytes).map_err(failed)?;
                Ok(json!({}))
            }
            "fs/open" => {
                let (id, path) = (
                    text(params, "handleId")?.to_owned(),
                    self.path(params, "path")?,
                );
                let write = params.get("mode").and_then(Value::as_str) == Some("replace");
                self.judge(if write {
                    Action::Write(&path)
                } else {
                    Action::Read(&path)
                })?;
                if write {
                    self.env.write(&path, b"").map_err(failed)?;
                } else {
                    self.env.stat(&path).map_err(failed)?;
                }
                lock(&self.handles).insert(id.clone(), Handle { path, write });
                Ok(json!({"handleId": id}))
            }
            "fs/readBlock" => {
                let handles = lock(&self.handles);
                let handle = handles
                    .get(text(params, "handleId")?)
                    .ok_or((INVALID_PARAMS, "no such handle".to_owned()))?;
                let (offset, len) = (
                    params.get("offset").and_then(Value::as_u64).unwrap_or(0),
                    params.get("len").and_then(Value::as_u64).unwrap_or(0),
                );
                let bytes = self.env.read(&handle.path).map_err(failed)?;
                let from = usize::try_from(offset)
                    .unwrap_or(usize::MAX)
                    .min(bytes.len());
                let to = from
                    .saturating_add(usize::try_from(len).unwrap_or(usize::MAX))
                    .min(bytes.len());
                Ok(json!({"chunk": BASE64.encode(&bytes[from..to]), "eof": to == bytes.len()}))
            }
            "fs/writeBlock" => {
                let handles = lock(&self.handles);
                let handle = handles
                    .get(text(params, "handleId")?)
                    .ok_or((INVALID_PARAMS, "no such handle".to_owned()))?;
                if !handle.write {
                    return Err((INVALID_PARAMS, "the handle was opened to read".to_owned()));
                }
                let offset =
                    usize::try_from(params.get("offset").and_then(Value::as_u64).unwrap_or(0))
                        .unwrap_or(usize::MAX);
                let chunk = decode(text(params, "chunk")?)?;
                let mut bytes = self.env.read(&handle.path).map_err(failed)?;
                if offset > bytes.len() {
                    return Err((
                        INVALID_PARAMS,
                        "a block past the end of the file".to_owned(),
                    ));
                }
                bytes.truncate(offset);
                bytes.extend_from_slice(&chunk);
                self.env.write(&handle.path, &bytes).map_err(failed)?;
                Ok(json!({}))
            }
            "fs/close" => {
                lock(&self.handles).remove(text(params, "handleId")?);
                Ok(json!({}))
            }
            other => Err((METHOD_NOT_FOUND, format!("{other} is not served here"))),
        }
    }

    fn environment_info(&self) -> Value {
        let info = self.env.info();
        let windows = info.os == "windows";
        let shell = info.shells.first().cloned().unwrap_or_else(|| {
            if windows {
                "cmd".to_owned()
            } else {
                "sh".to_owned()
            }
        });
        let mut out = json!({
            "shell": {"name": shell, "path": shell},
            "executorVersion": "0.0.0",
            "platformOs": info.os,
        });
        if let Some(cwd) = &info.cwd {
            out["cwd"] = json!(to_uri(cwd, windows));
        }
        if let Some(home) = &info.home {
            out["userHomeDir"] = json!(to_uri(home, windows));
        }
        out
    }

    fn initialize(&self) -> Value {
        json!({"sessionId": random_hex().unwrap_or_default(), "environmentInfo": self.environment_info()})
    }

    fn start(self: &Arc<Self>, params: &Value) -> Answer {
        let id = text(params, "processId")?.to_owned();
        let argv: Vec<&str> = params
            .get("argv")
            .and_then(Value::as_array)
            .map(|argv| argv.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let Some((program, args)) = argv.split_first() else {
            return Err((INVALID_PARAMS, "argv is empty".to_owned()));
        };
        let cwd = if params.get("cwd").and_then(Value::as_str).is_some() {
            Some(self.path(params, "cwd")?)
        } else {
            None
        };
        let owned: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        self.judge(Action::run(program, &owned, cwd.as_deref()))?;
        if lock(&self.processes).contains_key(&id) {
            return Err((INVALID_PARAMS, format!("the process {id} exists")));
        }
        let mut spec = SpawnSpec::new(*program);
        for arg in args {
            spec = spec.arg(*arg);
        }
        if let Some(cwd) = &cwd {
            spec = spec.cwd(cwd.clone());
        }
        if let Some(env) = params.get("env").and_then(Value::as_object) {
            let mut variables = Variables::new();
            for (name, value) in env {
                if let Some(value) = value.as_str() {
                    variables.insert(name.clone(), value);
                }
            }
            spec = spec.environment(variables);
        }
        let tty = params.get("tty").and_then(Value::as_bool).unwrap_or(false);
        if tty {
            spec = spec.terminal(TerminalSize::new(24, 80));
        }
        spec = spec.error_output(ErrorOutput::Merged);
        let remote = Remote::new(self.env.start(spec).map_err(failed)?);
        let process = Arc::new(Proc {
            remote: remote.clone(),
            progress: Mutex::new(Progress {
                next: 1,
                ..Progress::default()
            }),
            changed: Condvar::new(),
            tty,
            pipe_stdin: params
                .get("pipeStdin")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
        lock(&self.processes).insert(id.clone(), Arc::clone(&process));
        let (connection, pumped) = (Arc::clone(self), Arc::clone(&process));
        let pump = std::thread::Builder::new()
            .name("coqui-acp-codex-process".to_owned())
            .spawn(move || connection.pump(&id, &pumped))
            .map_err(|error| (FAILED, error.to_string()))?;
        lock(&self.pumps).push(pump);
        Ok(json!({"processId": text(params, "processId")?, "sandboxType": "none"}))
    }

    /// Reports a process's output as it comes, then how it ended, then that it is gone.
    fn pump(&self, id: &str, process: &Proc) {
        let stream = if process.tty { "pty" } else { "stdout" };
        let mut output = process.remote.output();
        let mut buf = [0_u8; 8192];
        while let Ok(n) = output.read(&mut buf)
            && n > 0
        {
            let seq = {
                let mut progress = lock(&process.progress);
                let seq = progress.next;
                progress.next += 1;
                progress.chunks.push(Chunk {
                    seq,
                    bytes: buf[..n].to_vec(),
                });
                process.changed.notify_all();
                seq
            };
            self.wire.send(&json!({"method": "process/output", "params": {
                "processId": id, "seq": seq, "stream": stream, "chunk": BASE64.encode(&buf[..n]),
            }}));
        }
        let code = loop {
            match process.remote.exit(200) {
                Ok(exit) if exit.running => {}
                Ok(exit) => break code_of(&exit),
                Err(_) => break -1,
            }
        };
        let seq = {
            let mut progress = lock(&process.progress);
            let seq = progress.next;
            progress.next += 1;
            progress.exit = Some(code);
            process.changed.notify_all();
            seq
        };
        self.wire
            .send(&json!({"method": "process/exited", "params": {
                "processId": id, "seq": seq, "exitCode": code, "sandboxDenied": false,
            }}));
        let seq = {
            let mut progress = lock(&process.progress);
            let seq = progress.next;
            progress.next += 1;
            progress.closed = true;
            process.changed.notify_all();
            seq
        };
        self.wire
            .send(&json!({"method": "process/closed", "params": {"processId": id, "seq": seq}}));
    }

    fn process(&self, params: &Value) -> Result<Arc<Proc>, (i64, String)> {
        let id = text(params, "processId")?;
        lock(&self.processes)
            .get(id)
            .cloned()
            .ok_or((INVALID_PARAMS, format!("no process {id}")))
    }

    fn read(&self, params: &Value) -> Answer {
        let process = self.process(params)?;
        let after = params.get("afterSeq").and_then(Value::as_u64).unwrap_or(0);
        let budget = params
            .get("maxBytes")
            .and_then(Value::as_u64)
            .map_or(usize::MAX, |max| usize::try_from(max).unwrap_or(usize::MAX));
        let until = Instant::now()
            + Duration::from_millis(params.get("waitMs").and_then(Value::as_u64).unwrap_or(0));
        let mut progress = lock(&process.progress);
        while progress.chunks.iter().all(|chunk| chunk.seq <= after) && progress.exit.is_none() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            progress = process
                .changed
                .wait_timeout(progress, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let (mut chunks, mut used) = (Vec::new(), 0_usize);
        for chunk in progress.chunks.iter().filter(|chunk| chunk.seq > after) {
            if !chunks.is_empty() && used.saturating_add(chunk.bytes.len()) > budget {
                break;
            }
            used = used.saturating_add(chunk.bytes.len());
            chunks.push(json!({"seq": chunk.seq, "stream": if process.tty { "pty" } else { "stdout" }, "chunk": BASE64.encode(&chunk.bytes)}));
        }
        Ok(json!({
            "chunks": chunks,
            "nextSeq": progress.next,
            "exited": progress.exit.is_some(),
            "exitCode": progress.exit,
            "closed": progress.closed,
            "failure": Value::Null,
            "sandboxDenied": false,
        }))
    }

    fn write(&self, params: &Value) -> Answer {
        let Ok(process) = self.process(params) else {
            return Ok(json!({"status": "unknownProcess"}));
        };
        if !process.tty && !process.pipe_stdin {
            return Ok(json!({"status": "stdinClosed"}));
        }
        process
            .remote
            .write(&decode(text(params, "chunk")?)?)
            .map_err(|error| (FAILED, error.to_string()))?;
        Ok(json!({"status": "accepted"}))
    }

    fn signal(&self, params: &Value) -> Answer {
        let process = self.process(params)?;
        // The spawner has no signals: an interrupt is the terminal's own key, and a program with no terminal cannot be interrupted.
        if process.tty {
            process
                .remote
                .write(&[0x03])
                .map_err(|error| (FAILED, error.to_string()))?;
            Ok(json!({}))
        } else {
            Err((
                METHOD_NOT_FOUND,
                "a program with no terminal takes no signal here".to_owned(),
            ))
        }
    }

    fn terminate(&self, params: &Value) -> Answer {
        let Ok(process) = self.process(params) else {
            return Ok(json!({"running": false}));
        };
        let running = lock(&process.progress).exit.is_none();
        let _ = process.remote.kill();
        Ok(json!({"running": running}))
    }

    /// Serves one connection until it closes, then ends every process it started.
    fn serve(self: &Arc<Self>, stream: &mut TcpStream, limit: usize) {
        loop {
            let frame = match read_frame(stream, limit) {
                Ok(Frame::Text(bytes)) => bytes,
                Ok(Frame::Ping(payload)) => {
                    let _ = write_frame(&mut *lock(&self.wire.0), 0xA, &payload);
                    continue;
                }
                Ok(Frame::Close) | Err(_) => break,
            };
            let Ok(message) = serde_json::from_slice::<Value>(&frame) else {
                self.wire
                    .send(&json!({"id": -1, "error": {"code": -32600, "message": "not JSON"}}));
                continue;
            };
            let Some(method) = message.get("method").and_then(Value::as_str) else {
                continue;
            };
            let Some(id) = message.get("id").cloned() else {
                if method != "initialized" {
                    self.wire.send(&json!({"id": -1, "error": {"code": -32600, "message": "only initialized is a notification here"}}));
                }
                continue;
            };
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            let answer = match self.dispatch(method, &params) {
                Ok(result) => json!({"id": id, "result": result}),
                Err((code, why)) => json!({"id": id, "error": {"code": code, "message": why}}),
            };
            self.wire.send(&answer);
        }
        for process in lock(&self.processes).values() {
            let _ = process.remote.kill();
        }
        for pump in core::mem::take(&mut *lock(&self.pumps)) {
            let _ = pump.join();
        }
    }
}

/// Reads an HTTP request's head, up to its blank line.
fn read_head(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 8192 || stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    String::from_utf8(head).ok()
}

/// The upgrade: the bearer is checked first, and nothing is answered to a connection that does not hold it.
fn upgrade(stream: &mut TcpStream, bearer: &str) -> bool {
    let Some(head) = read_head(stream) else {
        return false;
    };
    let header = |name: &str| {
        head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    let given =
        header("authorization").and_then(|value| value.strip_prefix("Bearer ").map(str::to_owned));
    if !given.is_some_and(|given| same(&given, bearer)) {
        let _ = stream.write_all(
            b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return false;
    }
    let (Some(key), true) = (
        header("sec-websocket-key"),
        header("upgrade").is_some_and(|value| value.eq_ignore_ascii_case("websocket")),
    ) else {
        let _ = stream.write_all(
            b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return false;
    };
    let answer = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept_key(&key)
    );
    stream.write_all(answer.as_bytes()).is_ok()
}

/// A Codex exec-server over an environment, on a loopback port behind a bearer. It ends, with every process it started, when dropped.
pub struct ExecServer {
    addr: SocketAddr,
    bearer: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    connections: Arc<AtomicU64>,
}

impl core::fmt::Debug for ExecServer {
    /// Never the bearer.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ExecServer")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

impl ExecServer {
    /// Serves `env` for the app server, each call put to `policy` first.
    ///
    /// # Errors
    ///
    /// No loopback port can be opened, or there is no random source for the bearer.
    pub fn start(env: Arc<Env>, policy: Arc<dyn CallPolicy>) -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let bearer = random_hex()?;
        let (stop, connections) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU64::new(0)),
        );
        let thread = {
            let (stop, bearer, connections) =
                (Arc::clone(&stop), bearer.clone(), Arc::clone(&connections));
            std::thread::Builder::new()
                .name("coqui-acp-codex-exec-server".to_owned())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((mut stream, from)) => {
                                if !from.ip().is_loopback()
                                    || stream.set_nonblocking(false).is_err()
                                {
                                    continue;
                                }
                                let (env, policy, bearer) =
                                    (Arc::clone(&env), Arc::clone(&policy), bearer.clone());
                                let connections = Arc::clone(&connections);
                                let _ = std::thread::Builder::new()
                                    .name("coqui-acp-codex-exec-connection".to_owned())
                                    .spawn(move || {
                                        if !upgrade(&mut stream, &bearer) {
                                            return;
                                        }
                                        let _ = stream.set_read_timeout(None);
                                        let Ok(writer) = stream.try_clone() else {
                                            return;
                                        };
                                        connections.fetch_add(1, Ordering::SeqCst);
                                        let limit =
                                            env.limits().message_bytes.saturating_add(64 * 1024);
                                        let windows = env.info().os == "windows";
                                        let connection = Arc::new(Connection {
                                            env,
                                            policy,
                                            wire: Wire(Arc::new(Mutex::new(writer))),
                                            processes: Mutex::new(HashMap::new()),
                                            handles: Mutex::new(BTreeMap::new()),
                                            pumps: Mutex::new(Vec::new()),
                                            windows,
                                        });
                                        connection.serve(&mut stream, limit);
                                    });
                            }
                            Err(_) => std::thread::sleep(Duration::from_millis(20)),
                        }
                    }
                })?
        };
        Ok(Self {
            addr,
            bearer,
            stop,
            thread: Some(thread),
            connections,
        })
    }

    /// Its address for `environment/add`: `ws://127.0.0.1:PORT`.
    #[must_use]
    pub fn url(&self) -> String {
        format!("ws://{}", self.addr)
    }

    /// The bearer an app server must send.
    #[must_use]
    pub fn bearer(&self) -> &str {
        &self.bearer
    }

    /// How many connections were upgraded so far.
    #[must_use]
    pub fn connections(&self) -> u64 {
        self.connections.load(Ordering::SeqCst)
    }

    /// The environment Codex is given, called `id`, in which its threads start in `cwd`.
    #[must_use]
    pub fn environment(&self, id: &str, cwd: &str) -> CodexEnvironment {
        CodexEnvironment::new(id, self.url(), &self.bearer, cwd)
    }
}

impl Drop for ExecServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_handshake_key_of_rfc_6455_is_made() {
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
        assert_eq!(
            data_encoding::HEXLOWER.encode(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
    }

    #[test]
    fn a_path_and_its_file_uri_go_either_way() {
        assert_eq!(to_uri("/work/a b.txt", false), "file:///work/a%20b.txt");
        assert_eq!(
            from_uri("file:///work/a%20b.txt", false).expect("a path"),
            "/work/a b.txt"
        );
        assert_eq!(to_uri("C:\\w\\x", true), "file:///C:/w/x");
        assert_eq!(from_uri("file:///C:/w/x", true).expect("a path"), "C:/w/x");
        assert!(from_uri("/work", false).is_err());
        assert!(from_uri("file:///a%zz", false).is_err());
    }
}
