//! Codex's native way: a stand-in app server, written here as a WebSocket client, speaks to the exec-server that serves an environment
//! (the in-memory stand-in), and a session started with an environment tells the app server about it as Codex 0.166.0 expects.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use coqui_acp_codex::{
    CodexEnvironment, CodexLaunch, CodexSession, CodexSettings, ENVIRONMENT_WAYS, ExecServer,
    PlainSpawn, ThreadStart,
};
use coqui_acp_env::policy::{Action, Call, CallPolicy};
use coqui_acp_env::testing::MemoryEnvironment;
use coqui_acp_env::{Env, Way};
use serde_json::{Value, json};
use support::{Scratch, replaying};

const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

/// What a policy refuses: any call whose words hold one of these.
struct Refuses(Vec<&'static str>, Mutex<Vec<String>>);

impl CallPolicy for Refuses {
    fn judge(&self, call: &Call<'_>) -> Result<(), String> {
        let line = match call.action {
            Action::Read(path) => format!("read {path}"),
            Action::Write(path) => format!("write {path}"),
            Action::List(path) => format!("list {path}"),
            Action::Run { program, .. } => format!("run {program}"),
            _ => "other".to_owned(),
        };
        self.1.lock().unwrap().push(line.clone());
        if self.0.iter().any(|word| line.contains(word)) {
            Err(format!("refused {line}"))
        } else {
            Ok(())
        }
    }
}

/// The app server's end of the exec-server's connection.
struct AppServer {
    stream: TcpStream,
    next: i64,
    notifications: Vec<Value>,
}

impl AppServer {
    fn connect(server: &ExecServer, bearer: &str) -> Result<Self, String> {
        let mut stream = TcpStream::connect(server.url().trim_start_matches("ws://"))
            .map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let request = format!(
            "GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {KEY}\r\nSec-WebSocket-Version: 13\r\nAuthorization: Bearer {bearer}\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut head = Vec::new();
        let mut byte = [0_u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if stream.read(&mut byte).map_err(|e| e.to_string())? == 0 {
                return Err("closed".to_owned());
            }
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        if !head.starts_with("HTTP/1.1 101") {
            return Err(head);
        }
        assert!(
            head.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
            "the accept key of RFC 6455: {head}"
        );
        Ok(Self {
            stream,
            next: 0,
            notifications: Vec::new(),
        })
    }

    fn send(&mut self, value: &Value) {
        let payload = value.to_string().into_bytes();
        let mask = [1_u8, 2, 3, 4];
        let mut frame = vec![0x81];
        match payload.len() {
            0..=125 => frame.push(0x80 | payload.len() as u8),
            _ => {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
            }
        }
        frame.extend_from_slice(&mask);
        frame.extend(
            payload
                .iter()
                .enumerate()
                .map(|(at, byte)| byte ^ mask[at % 4]),
        );
        self.stream.write_all(&frame).unwrap();
    }

    fn receive(&mut self) -> Value {
        let mut head = [0_u8; 2];
        self.stream.read_exact(&mut head).expect("a frame");
        let mut length = usize::from(head[1] & 0x7F);
        if length == 126 {
            let mut more = [0_u8; 2];
            self.stream.read_exact(&mut more).unwrap();
            length = usize::from(u16::from_be_bytes(more));
        }
        let mut payload = vec![0_u8; length];
        self.stream.read_exact(&mut payload).unwrap();
        serde_json::from_slice(&payload).expect("JSON")
    }

    /// A request's answer; notifications on the way are kept.
    fn call(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(&json!({"id": id, "method": method, "params": params}));
        loop {
            let message = self.receive();
            if message.get("id") == Some(&json!(id)) {
                return message;
            }
            self.notifications.push(message);
        }
    }

    /// Notifications until one is `method` for `process`.
    fn until(&mut self, method: &str, process: &str) -> Value {
        loop {
            if let Some(at) = self
                .notifications
                .iter()
                .position(|n| n["method"] == method && n["params"]["processId"] == process)
            {
                return self.notifications.remove(at);
            }
            let message = self.receive();
            self.notifications.push(message);
        }
    }

    fn output_of(&self, process: &str) -> String {
        let mut text = Vec::new();
        for note in self
            .notifications
            .iter()
            .filter(|n| n["method"] == "process/output" && n["params"]["processId"] == process)
        {
            text.extend(
                data_encoding::BASE64
                    .decode(note["params"]["chunk"].as_str().unwrap().as_bytes())
                    .unwrap(),
            );
        }
        String::from_utf8(text).unwrap()
    }
}

fn served(
    build: impl FnOnce(MemoryEnvironment) -> MemoryEnvironment,
    policy: Arc<dyn CallPolicy>,
) -> (ExecServer, Arc<MemoryEnvironment>) {
    let memory = Arc::new(build(MemoryEnvironment::new()));
    let env = Arc::new(Env::new("lab", Arc::clone(&memory) as Arc<_>));
    (
        ExecServer::start(env, policy).expect("the server starts"),
        memory,
    )
}

fn open(server: &ExecServer) -> AppServer {
    let mut app = AppServer::connect(server, server.bearer()).expect("connected");
    let init = app.call("initialize", json!({"clientName": "stand-in app server"}));
    assert_eq!(
        init["result"]["environmentInfo"]["cwd"], "file:///work",
        "{init}"
    );
    assert_eq!(init["result"]["environmentInfo"]["platformOs"], "linux");
    app.send(&json!({"method": "initialized", "params": {}}));
    app
}

fn allow() -> Arc<dyn CallPolicy> {
    Arc::new(Refuses(Vec::new(), Mutex::new(Vec::new())))
}

#[test]
fn codex_is_given_an_environment_natively_and_tools_over_mcp() {
    assert_eq!(
        ENVIRONMENT_WAYS.all(),
        [Way::Native, Way::TakeOver, Way::Tools]
    );
    assert_eq!(
        ENVIRONMENT_WAYS.pick(&[Way::Native]),
        Some(Way::TakeOver),
        "a Codex too old for environments is taken over by its hook"
    );
    assert_eq!(
        ENVIRONMENT_WAYS.pick(&[Way::Native, Way::TakeOver]),
        Some(Way::Tools),
        "with its hooks off too it gets the tools"
    );
}

#[test]
fn only_a_connection_with_the_bearer_is_upgraded() {
    let (server, _) = served(|e| e, allow());
    for wrong in ["", "nope", &format!("{}x", server.bearer())] {
        assert!(AppServer::connect(&server, wrong).is_err(), "{wrong:?}");
    }
    let _held = AppServer::connect(&server, server.bearer()).expect("the right bearer is upgraded");
    for _ in 0..100 {
        if server.connections() == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        server.connections(),
        1,
        "only the upgraded connection counts"
    );
}

#[test]
fn a_process_starts_in_the_environment_streams_its_output_and_reports_how_it_ended() {
    let (server, memory) = served(|e| e.with_file("/work/notes", b"inside\n"), allow());
    let mut app = open(&server);
    let started = app.call(
        "process/start",
        json!({"processId": "p1", "argv": ["sh", "-c", "cat notes"], "cwd": "file:///work",
        "env": {"A": "1"}, "tty": false, "pipeStdin": false, "arg0": null}),
    );
    assert_eq!(started["result"]["processId"], "p1", "{started}");
    let exited = app.until("process/exited", "p1");
    assert_eq!(exited["params"]["exitCode"], 0);
    let closed = app.until("process/closed", "p1");
    assert!(closed["params"]["seq"].as_u64().unwrap() > exited["params"]["seq"].as_u64().unwrap());
    assert_eq!(app.output_of("p1"), "inside\n");
    assert!(
        memory
            .log()
            .iter()
            .any(|line| line == "spawn sh -c cat notes"),
        "{:?}",
        memory.log()
    );
    // A read returns what was buffered, after a cursor.
    let read = app.call(
        "process/read",
        json!({"processId": "p1", "afterSeq": null, "maxBytes": 65536, "waitMs": 0}),
    );
    assert_eq!(read["result"]["exited"], true);
    assert_eq!(read["result"]["closed"], true);
    assert_eq!(read["result"]["chunks"][0]["stream"], "stdout");
    let after = read["result"]["chunks"][0]["seq"].as_u64().unwrap();
    let later = app.call(
        "process/read",
        json!({"processId": "p1", "afterSeq": after, "waitMs": 0}),
    );
    assert!(
        later["result"]["chunks"].as_array().unwrap().is_empty(),
        "nothing newer than the cursor"
    );
    // The same id is refused while it exists, and a program the environment lacks is refused with its words.
    let again = app.call("process/start", json!({"processId": "p1", "argv": ["echo"], "cwd": "file:///work", "env": {}, "tty": false}));
    assert_eq!(again["error"]["code"], -32602);
    let missing = app.call("process/start", json!({"processId": "p2", "argv": ["nonesuch"], "cwd": "file:///work", "env": {}, "tty": false}));
    assert!(
        missing["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not_found"),
        "{missing}"
    );
    let empty = app.call(
        "process/start",
        json!({"processId": "p3", "argv": [], "cwd": "file:///work", "env": {}, "tty": false}),
    );
    assert_eq!(empty["error"]["code"], -32602);
}

#[test]
fn a_terminal_process_takes_input_and_a_terminate_ends_one_that_never_ends() {
    let (server, _) = served(|e| e, allow());
    let mut app = open(&server);
    app.call(
        "process/start",
        json!({"processId": "t", "argv": ["cat"], "cwd": "file:///work", "env": {}, "tty": true}),
    );
    let written = app.call("process/write", json!({"processId": "t", "chunk": data_encoding::BASE64.encode(b"typed\n"), "writeId": "w1"}));
    assert_eq!(written["result"]["status"], "accepted");
    let read = app.call("process/read", json!({"processId": "t", "waitMs": 2000}));
    assert_eq!(read["result"]["chunks"][0]["stream"], "pty", "{read}");
    assert_eq!(
        app.call(
            "process/write",
            json!({"processId": "nope", "chunk": "", "writeId": "w"})
        )["result"]["status"],
        "unknownProcess"
    );
    let ended = app.call("process/terminate", json!({"processId": "t"}));
    assert_eq!(ended["result"]["running"], true);
    app.until("process/exited", "t");
    // A program with no terminal and no piped input takes no writes.
    app.call("process/start", json!({"processId": "h", "argv": ["hang"], "cwd": "file:///work", "env": {}, "tty": false, "pipeStdin": false}));
    assert_eq!(
        app.call(
            "process/write",
            json!({"processId": "h", "chunk": "", "writeId": "w"})
        )["result"]["status"],
        "stdinClosed"
    );
    app.call("process/terminate", json!({"processId": "h"}));
    assert_eq!(
        app.call("process/terminate", json!({"processId": "gone"}))["result"]["running"],
        false
    );
}

#[test]
fn files_are_read_written_listed_and_removed_through_the_environment() {
    let (server, memory) = served(
        |e| {
            e.with_file("/work/a.txt", b"hello")
                .with_file("/work/sub/b.txt", b"b")
        },
        allow(),
    );
    let mut app = open(&server);
    let read = app.call("fs/readFile", json!({"path": "file:///work/a.txt"}));
    assert_eq!(
        data_encoding::BASE64
            .decode(read["result"]["dataBase64"].as_str().unwrap().as_bytes())
            .unwrap(),
        b"hello",
        "{read}"
    );
    app.call("fs/writeFile", json!({"path": "file:///work/new/c.txt", "dataBase64": data_encoding::BASE64.encode(b"written")}));
    assert_eq!(
        memory.file("/work/new/c.txt").as_deref(),
        Some(&b"written"[..])
    );
    let meta = app.call("fs/getMetadata", json!({"path": "file:///work/a.txt"}));
    assert_eq!(
        (
            meta["result"]["isFile"].clone(),
            meta["result"]["size"].clone()
        ),
        (json!(true), json!(5)),
        "{meta}"
    );
    let listing = app.call("fs/readDirectory", json!({"path": "file:///work"}));
    let names: Vec<&str> = listing["result"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["fileName"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["a.txt", "new", "sub"], "{listing}");
    assert_eq!(
        app.call("fs/canonicalize", json!({"path": "file:///work/a.txt"}))["result"]["path"],
        "file:///work/a.txt"
    );
    app.call(
        "fs/createDirectory",
        json!({"path": "file:///work/made/er", "recursive": true}),
    );
    app.call("fs/copy", json!({"sourcePath": "file:///work/a.txt", "destinationPath": "file:///work/copy.txt", "recursive": false}));
    assert_eq!(
        memory.file("/work/copy.txt").as_deref(),
        Some(&b"hello"[..])
    );
    app.call("fs/remove", json!({"path": "file:///work/copy.txt"}));
    assert!(memory.file("/work/copy.txt").is_none());
    let missing = app.call("fs/readFile", json!({"path": "file:///work/none"}));
    assert!(
        missing["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not_found"),
        "{missing}"
    );
    let native = app.call("fs/readFile", json!({"path": "/work/a.txt"}));
    assert_eq!(
        native["error"]["code"], -32602,
        "a native path is refused: only file: URIs"
    );
    // A handle reads in blocks and writes at offsets.
    app.call(
        "fs/open",
        json!({"handleId": "h", "path": "file:///work/a.txt", "mode": "read"}),
    );
    let block = app.call(
        "fs/readBlock",
        json!({"handleId": "h", "offset": 1, "len": 3}),
    );
    assert_eq!(
        data_encoding::BASE64
            .decode(block["result"]["chunk"].as_str().unwrap().as_bytes())
            .unwrap(),
        b"ell"
    );
    assert_eq!(block["result"]["eof"], false);
    app.call("fs/close", json!({"handleId": "h"}));
    app.call(
        "fs/open",
        json!({"handleId": "w", "path": "file:///work/blocks.txt", "mode": "replace"}),
    );
    app.call(
        "fs/writeBlock",
        json!({"handleId": "w", "offset": 0, "chunk": data_encoding::BASE64.encode(b"one ")}),
    );
    app.call(
        "fs/writeBlock",
        json!({"handleId": "w", "offset": 4, "chunk": data_encoding::BASE64.encode(b"two")}),
    );
    assert_eq!(
        memory.file("/work/blocks.txt").as_deref(),
        Some(&b"one two"[..])
    );
    // A method the server does not have says so.
    let walk = app.call("fs/walk", json!({"path": "file:///work", "options": {}}));
    assert_eq!(walk["error"]["code"], -32601, "{walk}");
}

#[test]
fn what_the_hosts_policy_refuses_never_reaches_the_environment() {
    let policy = Arc::new(Refuses(vec!["secret", "run rm"], Mutex::new(Vec::new())));
    let (server, memory) = served(
        |e| {
            e.with_file("/work/secret.txt", b"s")
                .with_file("/work/ok.txt", b"fine")
        },
        Arc::clone(&policy) as Arc<_>,
    );
    let mut app = open(&server);
    let refused = app.call("fs/readFile", json!({"path": "file:///work/secret.txt"}));
    assert_eq!(refused["error"]["message"], "refused read /work/secret.txt");
    assert!(
        app.call(
            "fs/writeFile",
            json!({"path": "file:///work/secret2", "dataBase64": ""})
        )["error"]
            .is_object()
    );
    assert!(app.call("process/start", json!({"processId": "r", "argv": ["rm", "-rf"], "cwd": "file:///work", "env": {}, "tty": false}))["error"].is_object());
    assert!(app.call("fs/readFile", json!({"path": "file:///work/ok.txt"}))["result"].is_object());
    assert!(
        !memory
            .log()
            .iter()
            .any(|line| line.contains("secret") || line.starts_with("spawn rm")),
        "{:?}",
        memory.log()
    );
}

#[test]
fn a_connection_that_closes_ends_every_process_it_started() {
    let (server, memory) = served(|e| e, allow());
    {
        let mut app = open(&server);
        app.call("process/start", json!({"processId": "h", "argv": ["hang"], "cwd": "file:///work", "env": {}, "tty": false}));
    }
    // A new connection has none of the old one's processes.
    let mut again = open(&server);
    assert_eq!(
        again.call("process/terminate", json!({"processId": "h"}))["result"]["running"],
        false
    );
    assert!(memory.log().iter().any(|line| line == "spawn hang"));
}

// ---------------------------------------------------------------------------------------------------------------------------------
// The session

fn inputs_of(scratch: &Scratch, launch: &CodexLaunch) -> Vec<Value> {
    let kept = scratch.0.join("inputs.jsonl");
    let mut launch = launch.clone();
    launch
        .env
        .insert("COQUI_ACP_CODEX_INPUTS".into(), kept.clone().into());
    let (sender, _events) = std::sync::mpsc::channel();
    let session = CodexSession::start(&launch, &PlainSpawn, CodexSettings::new(), move |event| {
        sender.send(event).is_ok()
    });
    drop(session.expect("the session starts"));
    std::fs::read_to_string(kept)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn a_session_with_an_environment_tells_the_app_server_to_use_it_and_one_without_does_not() {
    let scratch = Scratch::new("env-session");
    let mut launch = replaying(Some("turn"), &scratch.0);
    launch.environment = Some(CodexEnvironment::new(
        "lab",
        "ws://127.0.0.1:9",
        "bearer-text",
        "/work",
    ));
    let inputs = inputs_of(&scratch, &launch);
    let method = |name: &str| {
        inputs
            .iter()
            .find(|input| input["method"] == name)
            .unwrap_or_else(|| panic!("no {name} in {inputs:?}"))
    };
    assert_eq!(
        method("initialize")["params"]["capabilities"],
        json!({"experimentalApi": true})
    );
    let add = method("environment/add");
    assert_eq!(
        add["params"],
        json!({"environmentId": "lab", "execServerUrl": "ws://127.0.0.1:9", "authBearerToken": "bearer-text"})
    );
    assert_eq!(
        method("thread/start")["params"]["environments"],
        json!([{"environmentId": "lab", "cwd": "/work"}])
    );
    let order: Vec<&str> = inputs
        .iter()
        .filter_map(|input| input["method"].as_str())
        .collect();
    let at = |name: &str| order.iter().position(|each| *each == name).unwrap();
    assert!(
        at("initialize") < at("initialized")
            && at("initialized") < at("environment/add")
            && at("environment/add") < at("thread/start"),
        "{order:?}"
    );
    assert!(
        !format!("{:?}", launch).contains("bearer-text"),
        "a debug print never shows the bearer"
    );

    // The control: no environment, none of it.
    let plain = replaying(Some("turn"), &scratch.0);
    let _ = std::fs::remove_file(scratch.0.join("inputs.jsonl"));
    let inputs = inputs_of(&scratch, &plain);
    assert_eq!(
        inputs
            .iter()
            .find(|input| input["method"] == "initialize")
            .unwrap()["params"]["capabilities"],
        json!({})
    );
    assert!(
        inputs
            .iter()
            .all(|input| input["method"] != "environment/add")
    );
    assert!(
        inputs
            .iter()
            .find(|input| input["method"] == "thread/start")
            .unwrap()["params"]
            .get("environments")
            .is_none()
    );
}

// ---------------------------------------------------------------------------------------------------------------------------------
// A thread opened again

fn resumed_in(
    scratch: &Scratch,
    environment: Option<CodexEnvironment>,
    load: bool,
) -> Result<CodexSession, coqui_acp_codex::Error> {
    let mut launch = replaying(Some("resume"), &scratch.0);
    let thread = support::recorded_thread("resume");
    launch.thread = if load {
        ThreadStart::Load(thread)
    } else {
        ThreadStart::Resume(thread)
    };
    launch.environment = environment;
    let (sender, _events) = std::sync::mpsc::channel();
    CodexSession::start(&launch, &PlainSpawn, CodexSettings::new(), move |event| {
        sender.send(event).is_ok()
    })
}

#[test]
fn a_thread_opened_again_with_an_environment_is_refused_when_it_would_run_locally() {
    let scratch = Scratch::new("env-resume");
    let environment = || CodexEnvironment::new("lab", "ws://127.0.0.1:9", "bearer-text", "/work");
    for load in [false, true] {
        // The recorded answer names the thread's local environment: no remote shell may be given there silently.
        let refused = resumed_in(&scratch, Some(environment()), load)
            .expect_err("a resume that would run locally is refused");
        let text = refused.to_string();
        assert!(
            matches!(refused, coqui_acp_codex::Error::Refused(_)),
            "{text}"
        );
        assert!(
            text.contains("`lab`") && text.contains("start a new thread"),
            "{text}"
        );
    }
    // The control: no environment, the thread opens as it always did.
    let plain = resumed_in(&scratch, None, false).expect("a local-only thread opens");
    drop(plain);
}

#[test]
fn an_answer_that_names_the_environment_first_is_accepted_and_any_other_is_not() {
    let lab = CodexEnvironment::new("lab", "ws://127.0.0.1:9", "bearer", "/work");
    let named = |first: Value| json!({"thread": {"environments": [first]}});
    let entry =
        |id: &str| json!({"environmentId": id, "cwd": "/work", "runtimeWorkspaceRoots": []});
    assert!(lab.check_resumed(&named(entry("lab"))).is_ok());
    assert!(lab.check_resumed(&named(entry("local"))).is_err());
    assert!(
        lab.check_resumed(&json!({"thread": {"environments": []}}))
            .is_err()
    );
    assert!(
        lab.check_resumed(&json!({"thread": {"environments": null}}))
            .is_err()
    );
    assert!(lab.check_resumed(&json!({"thread": {}})).is_err());
}

// ---------------------------------------------------------------------------------------------------------------------------------
// A thread opened again, given its environment on each turn

/// Resumes the recorded thread of a Codex that says it is `version`, prompts twice and answers the lines written to it
/// and what each prompt did. `ignores`: a Codex that does not read `environments` from `turn/start`.
fn prompted_again(
    scratch: &Scratch,
    environment: Option<CodexEnvironment>,
    version: &str,
    ignores: bool,
) -> (Vec<Value>, Vec<Result<(), coqui_acp_codex::Error>>) {
    use coqui_acp_codex::harness::event::Content;
    let kept = scratch.0.join("inputs.jsonl");
    let _ = std::fs::remove_file(&kept);
    let mut launch = replaying(Some("resume"), &scratch.0);
    launch.thread = ThreadStart::Resume(support::recorded_thread("resume"));
    launch.environment = environment;
    launch
        .env
        .insert("COQUI_ACP_CODEX_INPUTS".into(), kept.clone().into());
    launch
        .env
        .insert("COQUI_ACP_CODEX_VERSION".into(), version.into());
    if ignores {
        launch
            .env
            .insert("COQUI_ACP_CODEX_IGNORE_ENVIRONMENTS".into(), "1".into());
    }
    let (sender, _events) = std::sync::mpsc::channel();
    let session = CodexSession::start(&launch, &PlainSpawn, unconfirmed(), move |event| {
        sender.send(event).is_ok()
    })
    .expect("a thread opened again with a Codex that takes environments on turns starts");
    let results = ["one", "two"]
        .map(|text| session.prompt(&[Content::Text(text.into())]))
        .into();
    drop(session);
    let inputs = std::fs::read_to_string(kept)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (inputs, results)
}

fn lab() -> CodexEnvironment {
    CodexEnvironment::new("lab", "ws://127.0.0.1:9", "bearer-text", "/work")
}

#[test]
fn a_thread_opened_again_names_its_environment_on_every_turn_and_runs_there() {
    let scratch = Scratch::new("env-turns");
    let (inputs, results) = prompted_again(&scratch, Some(lab()), "0.166.0", false);
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    let turns: Vec<&Value> = inputs
        .iter()
        .filter(|input| input["method"] == "turn/start")
        .collect();
    assert_eq!(turns.len(), 2);
    for turn in turns {
        assert_eq!(
            turn["params"]["environments"],
            json!([{"environmentId": "lab", "cwd": "/work"}])
        );
    }
    // It was read back once, after the first turn, and trusted from then on.
    assert_eq!(
        inputs
            .iter()
            .filter(|input| input["method"] == "thread/read")
            .count(),
        1
    );
    assert!(
        inputs
            .iter()
            .all(|input| input["method"] != "turn/interrupt")
    );
}

#[test]
fn a_codex_that_ignores_the_turns_environments_is_refused_with_its_reason_and_the_turn_is_stopped()
{
    let scratch = Scratch::new("env-ignored");
    let (inputs, results) = prompted_again(&scratch, Some(lab()), "0.166.0", true);
    let first = results[0]
        .as_ref()
        .expect_err("the first prompt is refused");
    let text = first.to_string();
    assert!(
        matches!(first, coqui_acp_codex::Error::Refused(_)),
        "{text}"
    );
    assert!(
        text.contains("`lab`")
            && text.contains("environment `local`")
            && text.contains("start a new thread"),
        "{text}"
    );
    assert!(
        matches!(&results[1], Err(coqui_acp_codex::Error::Refused(again)) if *again == text),
        "{results:?}"
    );
    let methods: Vec<&str> = inputs
        .iter()
        .filter_map(|input| input["method"].as_str())
        .collect();
    assert_eq!(
        methods.iter().filter(|name| **name == "turn/start").count(),
        1,
        "no second turn is started: {methods:?}"
    );
}

#[test]
fn a_codex_before_environments_on_turns_refuses_the_resume_at_the_start() {
    let scratch = Scratch::new("env-old");
    let mut launch = replaying(Some("resume"), &scratch.0);
    launch.thread = ThreadStart::Resume(support::recorded_thread("resume"));
    launch.environment = Some(lab());
    let (sender, _events) = std::sync::mpsc::channel();
    let refused = CodexSession::start(&launch, &PlainSpawn, unconfirmed(), move |event| {
        sender.send(event).is_ok()
    })
    .expect_err("0.164.0 cannot name it, whatever the setting");
    let text = refused.to_string();
    assert!(
        matches!(refused, coqui_acp_codex::Error::Refused(_)),
        "{text}"
    );
    assert!(
        text.contains("0.164.0") && text.contains("start a new thread"),
        "{text}"
    );
}

#[test]
fn a_thread_opened_again_with_no_environment_is_as_it_was() {
    let scratch = Scratch::new("env-none");
    let (inputs, results) = prompted_again(&scratch, None, "0.166.0", false);
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    for input in &inputs {
        assert!(
            input["method"] != "thread/read" && input["method"] != "turn/interrupt",
            "{input}"
        );
        if input["method"] == "turn/start" {
            assert!(input["params"].get("environments").is_none());
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// The first turn's permission requests wait for the environment

/// Like `prompted_again`, with a Codex that asks to run a command the moment each turn starts and a host that allows
/// whatever it is asked at once. Answers the lines written to the app server, in order, and the requests the host saw.
fn asked_at_once(scratch: &Scratch, ignores: bool) -> (Vec<Value>, usize) {
    use coqui_acp_codex::harness::event::{Content, Event, Outcome};
    let kept = scratch.0.join("inputs.jsonl");
    let _ = std::fs::remove_file(&kept);
    let mut launch = replaying(Some("resume"), &scratch.0);
    launch.thread = ThreadStart::Resume(support::recorded_thread("resume"));
    launch.environment = Some(lab());
    for (name, value) in [
        (
            "COQUI_ACP_CODEX_INPUTS",
            kept.to_string_lossy().into_owned(),
        ),
        ("COQUI_ACP_CODEX_VERSION", "0.166.0".into()),
        ("COQUI_ACP_CODEX_ASK_ON_TURN", "1".into()),
        (
            "COQUI_ACP_CODEX_THREAD_STATE",
            "on-request,workspaceWrite,user".into(),
        ),
    ] {
        launch.env.insert(name.into(), value.into());
    }
    if ignores {
        launch
            .env
            .insert("COQUI_ACP_CODEX_IGNORE_ENVIRONMENTS".into(), "1".into());
    }
    let (sender, events) = std::sync::mpsc::channel();
    let host = std::thread::spawn(move || {
        let mut seen = 0;
        for event in events {
            if let Event::Permission(request) = event {
                seen += 1;
                let allow = request.options[0].id.clone();
                let _ = request.responder.answer(Outcome::Selected(allow));
            }
        }
        seen
    });
    let session = CodexSession::start(&launch, &PlainSpawn, unconfirmed(), move |event| {
        sender.send(event).is_ok()
    })
    .expect("starts");
    for text in ["one", "two"] {
        let _ = session.prompt(&[Content::Text(text.into())]);
    }
    // The answers to the requests are written by a thread of the session: let them land before it ends.
    for _ in 0..100 {
        let written = std::fs::read_to_string(&kept).unwrap_or_default();
        if written.lines().any(|line| {
            serde_json::from_str::<Value>(line)
                .is_ok_and(|v| v["id"] == "ask-1" && v.get("result").is_some())
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(session);
    let seen = host.join().unwrap();
    let inputs = std::fs::read_to_string(kept)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (inputs, seen)
}

fn at(inputs: &[Value], wanted: impl Fn(&Value) -> bool) -> usize {
    inputs
        .iter()
        .position(wanted)
        .unwrap_or_else(|| panic!("not written: {inputs:?}"))
}

#[test]
fn a_command_the_first_turn_asks_to_run_waits_for_the_environment_and_is_put_to_the_host_once_confirmed()
 {
    let scratch = Scratch::new("env-ask");
    let (inputs, seen) = asked_at_once(&scratch, false);
    let turns: Vec<&Value> = inputs
        .iter()
        .filter(|i| i["method"] == "turn/start")
        .collect();
    assert_eq!(
        turns[0]["params"]["approvalPolicy"], "untrusted",
        "Codex asks before it runs anything"
    );
    assert_eq!(
        turns[1]["params"]["approvalPolicy"], "on-request",
        "the thread's own policy is back"
    );
    assert_eq!(turns[1]["params"]["approvalsReviewer"], "user");
    assert_eq!(seen, 2, "both turns' requests reached the host");
    let read = at(&inputs, |i| i["method"] == "thread/read");
    let first = at(&inputs, |i| i["id"] == "ask-1");
    assert!(
        read < first,
        "the host saw the request only after the read-back: {inputs:?}"
    );
    assert_eq!(inputs[first]["result"]["decision"], "accept");
}

#[test]
fn a_command_the_first_turn_asks_to_run_is_refused_when_codex_ignored_the_environment() {
    let scratch = Scratch::new("env-ask-ignored");
    let (inputs, seen) = asked_at_once(&scratch, true);
    assert_eq!(seen, 0, "the host was never asked");
    let read = at(&inputs, |i| i["method"] == "thread/read");
    let first = at(&inputs, |i| i["id"] == "ask-1");
    assert!(read < first, "{inputs:?}");
    assert_ne!(
        inputs[first]["result"]["decision"], "accept",
        "{:?}",
        inputs[first]
    );
    assert!(
        inputs.iter().all(|i| i["id"] != "ask-2"),
        "no second turn ran"
    );
}

/// The settings with `resume_unconfirmed_environment` on, which the tests that resume into a remote environment need.
fn unconfirmed() -> CodexSettings {
    let mut settings = CodexSettings::new();
    settings.resume_unconfirmed_environment = true;
    settings
}

#[test]
fn a_thread_opened_again_into_an_environment_is_refused_at_the_start_unless_the_setting_is_on() {
    let scratch = Scratch::new("env-off");
    let kept = scratch.0.join("inputs.jsonl");
    let mut launch = replaying(Some("resume"), &scratch.0);
    launch.thread = ThreadStart::Resume(support::recorded_thread("resume"));
    launch.environment = Some(lab());
    launch
        .env
        .insert("COQUI_ACP_CODEX_INPUTS".into(), kept.clone().into());
    launch
        .env
        .insert("COQUI_ACP_CODEX_VERSION".into(), "0.166.0".into());
    let (sender, _events) = std::sync::mpsc::channel();
    let refused = CodexSession::start(&launch, &PlainSpawn, CodexSettings::new(), move |event| {
        sender.send(event).is_ok()
    })
    .expect_err("off by default");
    let text = refused.to_string();
    assert!(
        matches!(refused, coqui_acp_codex::Error::Refused(_)),
        "{text}"
    );
    assert!(
        text.contains("resume_unconfirmed_environment") && text.contains("`lab`"),
        "{text}"
    );
    let written = std::fs::read_to_string(kept).unwrap_or_default();
    assert!(
        !written.contains("turn/start"),
        "no turn was sent: {written}"
    );
}
