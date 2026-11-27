//! Pi's native way: the extension written for a launch, the channel it calls and what the channel does in the environment. The
//! channel is driven here as the extension drives it; a stand-in Pi (a Node program with Pi's tool factories replaced by ones that
//! call their operations) runs the written extension itself where Node is at hand.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use coqui_acp_env::policy::{Action, Call, CallPolicy};
use coqui_acp_env::testing::MemoryEnvironment;
use coqui_acp_env::{Env, Way};
use coqui_acp_pi::{ENVIRONMENT_SOURCE, ENVIRONMENT_WAYS, NativeTools};
use serde_json::{Value, json};

struct Refuses(Vec<&'static str>, Mutex<Vec<String>>);

impl CallPolicy for Refuses {
    fn judge(&self, call: &Call<'_>) -> Result<(), String> {
        let line = match call.action {
            Action::Read(path) => format!("read {path}"),
            Action::Write(path) => format!("write {path}"),
            Action::List(path) => format!("list {path}"),
            Action::Shell { command } => format!("shell {command}"),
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

fn start(
    build: impl FnOnce(MemoryEnvironment) -> MemoryEnvironment,
    policy: Arc<dyn CallPolicy>,
) -> (NativeTools, Arc<MemoryEnvironment>) {
    let memory = Arc::new(build(MemoryEnvironment::new()));
    let env = Arc::new(Env::new("lab", Arc::clone(&memory) as Arc<_>));
    (
        NativeTools::start(env, policy, None).expect("started"),
        memory,
    )
}

fn allow() -> Arc<dyn CallPolicy> {
    Arc::new(Refuses(Vec::new(), Mutex::new(Vec::new())))
}

/// One operation as the extension makes it: a connection, a request line, the lines that answer it.
fn ask(tools: &NativeTools, request: &Value) -> Vec<Value> {
    let (addr, token) = tools.channel();
    let mut stream = TcpStream::connect(addr).expect("connects");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut with_token = request.clone();
    with_token["token"] = json!(token);
    stream
        .write_all(format!("{with_token}\n").as_bytes())
        .unwrap();
    BufReader::new(stream)
        .lines()
        .map_while(Result::ok)
        .map(|line| serde_json::from_str(&line).unwrap())
        .collect()
}

fn one(tools: &NativeTools, request: &Value) -> Value {
    let mut lines = ask(tools, request);
    assert_eq!(lines.len(), 1, "{lines:?}");
    lines.remove(0)
}

#[test]
fn pi_is_given_an_environment_natively_and_tools_over_mcp() {
    assert_eq!(ENVIRONMENT_WAYS.all(), [Way::Native, Way::Tools]);
    assert!(!ENVIRONMENT_WAYS.supports(Way::TakeOver) && !ENVIRONMENT_WAYS.supports(Way::Served));
}

#[test]
fn the_extension_is_written_for_the_launch_and_goes_with_it() {
    let (tools, _) = start(|e| e, allow());
    let (addr, token) = tools.channel();
    let written = std::fs::read_to_string(tools.extension()).expect("written");
    for word in ["__CHANNEL__", "__CWD__", "__POSIX__", "__FACTS__"] {
        assert!(!written.contains(word), "{word} is replaced");
        assert!(
            ENVIRONMENT_SOURCE.contains(word),
            "{word} stands in the source"
        );
    }
    assert!(
        written.contains(&format!("\"port\":{}", addr.port())) && written.contains(token),
        "the channel is in it"
    );
    assert!(
        written.contains("const CWD = \"/work\";") && written.contains("const POSIX = true;"),
        "{}",
        &written[written.find("const CHANNEL").unwrap()..][..300]
    );
    let [flag, file] = tools.arguments();
    assert_eq!(
        (flag.to_str(), Path::new(&file)),
        (Some("-e"), tools.extension())
    );
    let dir = tools.directory().to_path_buf();
    drop(tools);
    assert!(!dir.exists(), "the private directory goes with the launch");
}

#[test]
fn a_request_without_the_token_is_dropped_unanswered() {
    let (tools, memory) = start(|e| e.with_file("/work/a", b"x"), allow());
    let (addr, _) = tools.channel();
    for line in [
        r#"{"op":"read","path":"/work/a"}"#,
        r#"{"token":"wrong","op":"read","path":"/work/a"}"#,
        "not json",
    ] {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream.write_all(format!("{line}\n").as_bytes()).unwrap();
        let mut answered = String::new();
        let _ = BufReader::new(stream).read_line(&mut answered);
        assert_eq!(answered, "", "{line}");
    }
    assert!(
        !memory.log().iter().any(|entry| entry.contains("/work/a")),
        "nothing reached the environment"
    );
}

#[test]
fn the_file_operations_of_pis_tools_act_in_the_environment() {
    let (tools, memory) = start(
        |e| {
            e.with_file("/work/a.txt", b"one two")
                .with_file("/work/sub/b.txt", b"b")
        },
        allow(),
    );
    let read = one(&tools, &json!({"op": "read", "path": "/work/a.txt"}));
    assert_eq!(
        data_encoding::BASE64
            .decode(read["b64"].as_str().unwrap().as_bytes())
            .unwrap(),
        b"one two"
    );
    assert_eq!(
        one(&tools, &json!({"op": "access", "path": "/work/a.txt"})),
        json!({})
    );
    assert!(
        one(&tools, &json!({"op": "access", "path": "/work/none"}))["error"]
            .as_str()
            .unwrap()
            .contains("not_found")
    );
    assert_eq!(
        one(&tools, &json!({"op": "exists", "path": "/work/a.txt"}))["exists"],
        true
    );
    assert_eq!(
        one(&tools, &json!({"op": "exists", "path": "/work/none"}))["exists"],
        false
    );
    assert_eq!(
        one(&tools, &json!({"op": "stat", "path": "/work/sub"}))["dir"],
        true
    );
    assert_eq!(
        one(&tools, &json!({"op": "readdir", "path": "/work"}))["names"],
        json!(["a.txt", "sub"])
    );
    one(&tools, &json!({"op": "mkdir", "path": "/work/made/deep"}));
    one(
        &tools,
        &json!({"op": "write", "path": "/work/made/deep/c.txt", "b64": data_encoding::BASE64.encode(b"written")}),
    );
    assert_eq!(
        memory.file("/work/made/deep/c.txt").as_deref(),
        Some(&b"written"[..])
    );
    assert!(
        one(&tools, &json!({"op": "nonesuch", "path": "/work"}))["error"]
            .as_str()
            .unwrap()
            .contains("not an operation")
    );
}

#[test]
fn a_command_runs_in_the_environment_streams_its_output_and_ends_with_its_status() {
    let (tools, memory) = start(|e| e.with_file("/work/notes", b"inside\n"), allow());
    let lines = ask(
        &tools,
        &json!({"op": "exec", "command": "cat notes", "cwd": "/work"}),
    );
    let output: Vec<u8> = lines
        .iter()
        .filter_map(|line| line["data"].as_str())
        .flat_map(|data| data_encoding::BASE64.decode(data.as_bytes()).unwrap())
        .collect();
    assert_eq!(output, b"inside\n");
    assert_eq!(lines.last().unwrap(), &json!({"done": true, "exitCode": 0}));
    assert!(
        memory
            .log()
            .iter()
            .any(|line| line == "spawn sh -c cat notes"),
        "{:?}",
        memory.log()
    );
    assert_eq!(
        ask(&tools, &json!({"op": "exec", "command": "exit 7"}))
            .last()
            .unwrap()["exitCode"],
        7
    );
    // A command past its timeout is ended and says so.
    let lines = ask(
        &tools,
        &json!({"op": "exec", "command": "hang", "timeout": 0.5}),
    );
    assert_eq!(
        lines.last().unwrap(),
        &json!({"done": true, "timedOut": true})
    );
}

#[test]
fn a_call_that_is_aborted_ends_the_command_it_started() {
    let (tools, memory) = start(|e| e, allow());
    let (addr, token) = tools.channel();
    {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .write_all(
                format!(
                    "{}\n",
                    json!({"token": token, "op": "exec", "command": "hang"})
                )
                .as_bytes(),
            )
            .unwrap();
        for _ in 0..100 {
            if memory.log().iter().any(|line| line == "spawn sh -c hang") {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            memory.log().iter().any(|line| line == "spawn sh -c hang"),
            "it started"
        );
        // The extension's abort is the connection ending.
    }
    // The channel is free again, which it is only once the command was ended: its handler ended with it.
    assert_eq!(
        ask(&tools, &json!({"op": "exec", "command": "echo after"}))
            .last()
            .unwrap()["exitCode"],
        0
    );
}

#[test]
fn what_the_hosts_policy_refuses_never_reaches_the_environment_and_a_refusal_is_the_answer() {
    let policy = Arc::new(Refuses(vec!["secret", "shell rm"], Mutex::new(Vec::new())));
    let (tools, memory) = start(
        |e| {
            e.with_file("/work/secret.txt", b"s")
                .with_file("/work/ok.txt", b"fine")
        },
        Arc::clone(&policy) as Arc<_>,
    );
    assert_eq!(
        one(&tools, &json!({"op": "read", "path": "/work/secret.txt"}))["error"],
        "refused read /work/secret.txt"
    );
    assert!(
        one(
            &tools,
            &json!({"op": "write", "path": "/work/secret.txt", "b64": ""})
        )["error"]
            .is_string()
    );
    assert!(ask(&tools, &json!({"op": "exec", "command": "rm -rf /"}))[0]["error"].is_string());
    assert!(one(&tools, &json!({"op": "read", "path": "/work/ok.txt"}))["b64"].is_string());
    assert_eq!(memory.file("/work/secret.txt").as_deref(), Some(&b"s"[..]));
    assert!(
        !memory
            .log()
            .iter()
            .any(|line| line.contains("secret") || line.contains("spawn sh -c rm")),
        "{:?}",
        memory.log()
    );
}

// ---------------------------------------------------------------------------------------------------------------------------------
// A stand-in Pi

/// Pi's tool factories as a stand-in has them: each tool calls its operations the way Pi's own does, and `find` and `grep` would
/// search this computer.
const STAND_IN_PI: &str = r#"
export function createReadTool(cwd, { operations } = {}) {
  return { name: "read", async execute(id, params) {
    const p = params.path.startsWith("/") ? params.path : `${cwd}/${params.path}`;
    await operations.access(p);
    return { text: (await operations.readFile(p)).toString() };
  } };
}
export function createWriteTool(cwd, { operations } = {}) {
  return { name: "write", async execute(id, params) {
    const p = params.path.startsWith("/") ? params.path : `${cwd}/${params.path}`;
    await operations.mkdir(p.slice(0, p.lastIndexOf("/")));
    await operations.writeFile(p, params.content);
    return { text: "written" };
  } };
}
export function createEditTool(cwd, { operations } = {}) {
  return { name: "edit", async execute(id, params) {
    const p = params.path.startsWith("/") ? params.path : `${cwd}/${params.path}`;
    await operations.access(p);
    let text = (await operations.readFile(p)).toString();
    for (const e of params.edits) text = text.replace(e.oldText, e.newText);
    await operations.writeFile(p, text);
    return { text: "edited" };
  } };
}
export function createLsTool(cwd, { operations } = {}) {
  return { name: "ls", async execute(id, params) {
    const p = params.path ?? cwd;
    if (!(await operations.exists(p))) throw new Error("not there");
    if (!(await operations.stat(p)).isDirectory()) throw new Error("not a directory");
    return { text: (await operations.readdir(p)).join("\n") };
  } };
}
export function createBashTool(cwd, { operations } = {}) {
  return { name: "bash", promptGuidelines: ["Use bash."], async execute(id, params, signal) {
    let out = "";
    const r = await operations.exec(params.command, cwd, { onData: (d) => { out += d.toString(); }, signal, timeout: params.timeout });
    return { text: out, exitCode: r.exitCode };
  } };
}
export function createFindTool() { return { name: "find", async execute() { return { text: "found on this computer" }; } }; }
export function createGrepTool() { return { name: "grep", async execute() { return { text: "grepped on this computer" }; } }; }
"#;

const DRIVER: &str = r#"
import extension from "./environment.ts";
const tools = {};
extension({ registerTool(tool) { tools[tool.name] = tool; }, on() {} });
const results = {};
const run = async (name, params) => {
  try { results[name] = await tools[name].execute("id", params); }
  catch (error) { results[name] = { error: String(error.message) }; }
};
await run("read", { path: "a.txt" });
await run("edit", { path: "a.txt", edits: [{ oldText: "two", newText: "TWO" }] });
await run("write", { path: "/work/out/new.txt", content: "fresh" });
await run("ls", { path: "/work" });
await run("bash", { command: "cat a.txt" });
await run("bash", { command: "exit 5" });
await run("find", { pattern: "*" });
await run("grep", { pattern: "x" });
console.log(JSON.stringify({ names: Object.keys(tools), results, guidelines: tools.bash.promptGuidelines }));
"#;

#[test]
#[ignore = "needs Node: COQUI_ACP_TEST_NODE names it"]
fn a_stand_in_pi_reads_edits_and_runs_commands_in_the_environment_through_the_written_extension() {
    let Some(node) = std::env::var_os("COQUI_ACP_TEST_NODE") else {
        panic!("COQUI_ACP_TEST_NODE names a node")
    };
    let (tools, memory) = start(|e| e.with_file("/work/a.txt", b"one two"), allow());
    let scratch = std::env::temp_dir().join(format!("coqui-acp-pi-env-{}", std::process::id()));
    let package = scratch.join("node_modules/@earendil-works/pi-coding-agent");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("package.json"),
        r#"{"name":"@earendil-works/pi-coding-agent","type":"module","main":"index.js"}"#,
    )
    .unwrap();
    std::fs::write(package.join("index.js"), STAND_IN_PI).unwrap();
    std::fs::write(scratch.join("package.json"), r#"{"type":"module"}"#).unwrap();
    std::fs::copy(tools.extension(), scratch.join("environment.ts")).unwrap();
    std::fs::write(scratch.join("driver.mjs"), DRIVER).unwrap();
    let run = std::process::Command::new(node)
        .arg("driver.mjs")
        .current_dir(&scratch)
        .output()
        .expect("node runs");
    let (out, err) = (
        String::from_utf8_lossy(&run.stdout).into_owned(),
        String::from_utf8_lossy(&run.stderr).into_owned(),
    );
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(run.status.success(), "{err}\n{out}");
    let seen: Value =
        serde_json::from_str(out.lines().last().unwrap()).expect("the driver's answer");
    assert_eq!(
        seen["names"],
        json!(["read", "write", "edit", "ls", "bash", "find", "grep"])
    );
    let result = |name: &str| &seen["results"][name];
    assert_eq!(result("read")["text"], "one two", "{seen}");
    assert_eq!(result("edit")["text"], "edited");
    assert_eq!(
        memory.file("/work/a.txt").as_deref(),
        Some(&b"one TWO"[..]),
        "the edit reached the environment, not this computer"
    );
    assert_eq!(
        memory.file("/work/out/new.txt").as_deref(),
        Some(&b"fresh"[..])
    );
    assert_eq!(result("ls")["text"], "a.txt\nout");
    // The last two runs of bash: the file's text through the environment, then the status.
    assert!(
        memory
            .log()
            .iter()
            .any(|line| line == "spawn sh -c cat a.txt")
            && memory.log().iter().any(|line| line == "spawn sh -c exit 5")
    );
    assert!(
        result("find")["error"]
            .as_str()
            .unwrap()
            .contains("run the search with bash"),
        "{seen}"
    );
    assert!(
        result("grep")["error"]
            .as_str()
            .unwrap()
            .contains("environment lab"),
        "{seen}"
    );
    assert!(
        seen["guidelines"][1]
            .as_str()
            .unwrap()
            .contains("environment lab (linux/x86_64, sh), starting in /work"),
        "{seen}"
    );
}
