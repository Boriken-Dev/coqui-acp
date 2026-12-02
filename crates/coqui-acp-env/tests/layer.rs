//! The connection layer end to end. The test is the client on one side and the agent's driver on the other: the layer wraps the
//! channel to the client, so what the driver receives is what the client sent after the layer rewrote it, and what the driver sends
//! is either answered by the host (the agent's own calls) or goes on to the client.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "tests name what they use from std"
)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{Recorder, environment, pair};
use coqui_acp_env::link::{ToolOffer, ToolTransport};
use coqui_acp_env::mcp::Access;
use coqui_acp_env::{EnvLayer, Link, Placement, ToolHost};
use coqui_transport::Channel;
use serde_json::{Value, json};

/// A host that serves tool servers nowhere: it records what was offered and hands back an entry naming the bearer.
#[derive(Default)]
struct Offers {
    made: std::sync::Mutex<Vec<(String, Arc<Access>, ToolTransport)>>,
    live: Arc<AtomicUsize>,
}

struct Guard(Arc<AtomicUsize>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl ToolHost for Offers {
    fn offer(
        &self,
        name: &str,
        access: Arc<Access>,
        transport: ToolTransport,
    ) -> Result<ToolOffer, String> {
        self.live.fetch_add(1, Ordering::SeqCst);
        self.made
            .lock()
            .expect("lock")
            .push((name.to_owned(), access, transport));
        let entry = match transport {
            ToolTransport::Http => {
                json!({"type": "http", "name": name, "url": "http://127.0.0.1:1/mcp", "headers": [{"name": "Authorization", "value": "Bearer t"}]})
            }
            _ => json!({"name": name, "command": "host", "args": ["mcp-bridge"]}),
        };
        Ok(ToolOffer::new(
            entry,
            Box::new(Guard(Arc::clone(&self.live))),
        ))
    }
}

fn driver_receives(layer: &impl Channel) -> Value {
    let bytes = layer
        .receive(Some(Duration::from_secs(10)))
        .expect("in time")
        .expect("a message");
    serde_json::from_slice(&bytes).expect("JSON")
}

#[test]
fn a_session_gets_the_environments_it_asked_for_in_the_ways_the_host_gives() {
    let (lab, memory) = environment("lab", |e| e.with_file("/work/notes.txt", b"line1\nline2\n"));
    let (far, _) = environment("far", |e| e);
    let policy = Recorder::refusing(&[]);
    let host = Arc::new(Offers::default());
    let link = Link::builder()
        .serve(lab)
        .tool(far)
        .policy(Arc::clone(&policy) as Arc<_>)
        .tool_host(Arc::clone(&host) as Arc<_>)
        .build()
        .expect("built")
        .expect("a link");
    let (client, host_end) = pair();
    let layer = EnvLayer::new(&host_end, Some(&link));

    // `initialize`: the client's own claims are replaced by what the environment served offers.
    client.say(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": false}, "terminal": false}}}));
    let init = driver_receives(&layer);
    assert_eq!(
        init["params"]["clientCapabilities"]["fs"],
        json!({"readTextFile": true, "writeTextFile": true})
    );
    assert_eq!(init["params"]["clientCapabilities"]["terminal"], true);
    // The agent says it takes MCP servers over HTTP; its answer goes on to the client.
    layer
        .send(json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1, "agentCapabilities": {"mcpCapabilities": {"http": true}}}}).to_string().as_bytes())
        .expect("sent");
    assert_eq!(client.next()["id"], 1);

    // A session request gains the environment offered as tools, and no plugin: nothing is taken over.
    client.say(&json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": "/work", "mcpServers": [{"name": "theirs", "command": "x"}]}}));
    let request = driver_receives(&layer);
    let servers = request["params"]["mcpServers"].as_array().expect("servers");
    assert_eq!(
        servers.len(),
        2,
        "the client's own server stays: {servers:?}"
    );
    assert_eq!(servers[1]["name"], "env_far");
    assert_eq!(servers[1]["headers"][0]["value"], "Bearer t");
    assert_eq!(host.live.load(Ordering::SeqCst), 1, "one bearer is live");
    layer
        .send(
            json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s1"}})
                .to_string()
                .as_bytes(),
        )
        .expect("sent");
    assert_eq!(client.next()["result"]["sessionId"], "s1");
    assert_eq!(
        policy.opened.lock().expect("lock").as_slice(),
        ["s1"],
        "the policy learns of the session"
    );
    // The tool server's access is bound to that session, so what it asks the policy is asked for s1.
    let (_, access, _) = host.made.lock().expect("lock").remove(0);
    let _ = access.call(
        "fs_read",
        &coqui_acp_env::mcp::FsReadArgs {
            path: "/work/notes.txt".to_owned(),
            ..Default::default()
        },
    );
    assert!(
        policy
            .seen()
            .contains(&"read /work/notes.txt [s1]".to_owned()),
        "{:?}",
        policy.seen()
    );

    // The first prompt of the session is told what environments it has; the second is not.
    client.say(&json!({"jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": {"sessionId": "s1", "prompt": [{"type": "text", "text": "hi"}]}}));
    let prompt = driver_receives(&layer);
    let blocks = prompt["params"]["prompt"].as_array().expect("blocks");
    assert_eq!(blocks.len(), 2);
    let told = blocks[0]["text"].as_str().expect("text");
    assert!(
        told.contains("- lab (Memory, linux/x86_64, paths: posix)")
            && told.contains("served from here"),
        "{told}"
    );
    assert!(
        told.contains("- far") && told.contains("MCP server env_far"),
        "{told}"
    );
    client.say(&json!({"jsonrpc": "2.0", "id": 4, "method": "session/prompt", "params": {"sessionId": "s1", "prompt": [{"type": "text", "text": "again"}]}}));
    assert_eq!(
        driver_receives(&layer)["params"]["prompt"]
            .as_array()
            .expect("blocks")
            .len(),
        1
    );

    // The agent's own file call is answered by the host from the environment and never reaches the client.
    layer
        .send(json!({"jsonrpc": "2.0", "id": 90, "method": "fs/read_text_file", "params": {"sessionId": "s1", "path": "/work/notes.txt", "line": 2}}).to_string().as_bytes())
        .expect("sent");
    let answer = driver_receives(&layer);
    assert_eq!(
        answer,
        json!({"jsonrpc": "2.0", "id": 90, "result": {"content": "line2\n"}})
    );
    assert!(
        client.quiet(Duration::from_millis(200)),
        "the client heard nothing of it"
    );
    // A request the host does not serve goes on to the client.
    layer
        .send(json!({"jsonrpc": "2.0", "id": 91, "method": "session/request_permission", "params": {}}).to_string().as_bytes())
        .expect("sent");
    assert_eq!(client.next()["method"], "session/request_permission");
    assert!(
        memory
            .log()
            .iter()
            .any(|line| line == "open /work/notes.txt")
    );

    // Closing the session ends its bearers; the connection ending ends the rest.
    client.say(&json!({"jsonrpc": "2.0", "id": 5, "method": "session/close", "params": {"sessionId": "s1"}}));
    driver_receives(&layer);
    assert_eq!(
        host.live.load(Ordering::SeqCst),
        0,
        "the session's bearer ended"
    );
    assert_eq!(policy.closed.lock().expect("lock").as_slice(), ["s1"]);
    assert!(
        policy
            .heard
            .lock()
            .expect("lock")
            .contains(&"client session/prompt".to_owned())
    );
}

#[test]
fn a_session_the_agent_refused_to_open_leaves_no_bearer_behind() {
    let (far, _) = environment("far", |e| e);
    let host = Arc::new(Offers::default());
    let link = Link::builder()
        .tool(far)
        .tool_host(Arc::clone(&host) as Arc<_>)
        .build()
        .expect("built")
        .expect("a link");
    let (client, host_end) = pair();
    let layer = EnvLayer::new(&host_end, Some(&link));
    client.say(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
    driver_receives(&layer);
    layer
        .send(json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"mcpCapabilities": {"http": true}}}}).to_string().as_bytes())
        .expect("sent");
    client.next();
    client.say(&json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {}}));
    driver_receives(&layer);
    assert_eq!(host.live.load(Ordering::SeqCst), 1);
    layer
        .send(
            json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32000, "message": "no"}})
                .to_string()
                .as_bytes(),
        )
        .expect("sent");
    client.next();
    assert_eq!(
        host.live.load(Ordering::SeqCst),
        0,
        "a session that was not opened has no use for its bearer"
    );
}

#[test]
fn an_agent_that_takes_only_stdio_servers_is_given_one_in_the_shape_of_its_version() {
    let (far, _) = environment("far", |e| e);
    let host = Arc::new(Offers::default());
    let link = Link::builder()
        .tool(far)
        .tool_host(Arc::clone(&host) as Arc<_>)
        .build()
        .expect("built")
        .expect("a link");
    let (client, host_end) = pair();
    let layer = EnvLayer::new(&host_end, Some(&link));
    client.say(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
    driver_receives(&layer);
    // Version 1 agents take stdio servers without saying so.
    layer
        .send(json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1, "agentCapabilities": {}}}).to_string().as_bytes())
        .expect("sent");
    client.next();
    client.say(&json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {}}));
    let request = driver_receives(&layer);
    assert_eq!(request["params"]["mcpServers"][0]["command"], "host");
    assert_eq!(
        host.made.lock().expect("lock")[0].2,
        ToolTransport::Stdio { version: 1 }
    );
}

#[test]
fn what_a_connection_asks_for_in_its_first_message_is_read_and_a_wrong_shape_is_refused_in_words() {
    let key = "dev.example/environments";
    let first = |meta: Value| {
        json!({"method": "initialize", "params": {"_meta": {key: meta}}})
            .to_string()
            .into_bytes()
    };
    let placement = Placement::in_message(
        &first(json!({"run": "a", "serve": "b", "tools": ["c", "d"]})),
        key,
    )
    .expect("read");
    assert_eq!(
        (
            placement.run.as_deref(),
            placement.serve.as_deref(),
            placement.tools.len()
        ),
        (Some("a"), Some("b"), 2)
    );
    assert!(!placement.is_plain());
    assert!(
        Placement::in_message(b"{\"method\":\"initialize\"}", key)
            .expect("none")
            .is_plain()
    );
    for wrong in [
        json!({"run": 3}),
        json!({"tools": "x"}),
        json!({"tools": [1]}),
        json!({"serve": ""}),
    ] {
        let why = Placement::in_message(&first(wrong.clone()), key).expect_err(&wrong.to_string());
        assert!(why.contains(key), "{why}");
    }
}

#[test]
fn with_no_link_the_layer_passes_everything_on_and_a_connection_with_nothing_to_give_has_no_link() {
    assert!(Link::builder().build().expect("built").is_none());
    let (client, host_end) = pair();
    let layer = EnvLayer::new(&host_end, None);
    client.say(&json!({"id": 1, "method": "initialize"}));
    assert_eq!(driver_receives(&layer)["method"], "initialize");
    layer.send(b"{\"id\":1}").expect("sent");
    assert_eq!(client.next()["id"], 1);
    let (far, _) = environment("far", |e| e);
    let why = Link::builder()
        .tool(far)
        .build()
        .expect_err("no host to serve tools");
    assert!(why.contains("serves no tools"), "{why}");
}
