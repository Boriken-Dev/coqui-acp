//! A host's installed client factory sees every read, and a read still has the reader's own semantics through it.
#![cfg(feature = "reader")]
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a test names what it uses from std"
)]

use std::cell::Cell;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use coqui_acp_api::reader::{ReadError, get_exchange, get_json, install_agent};

static BUILT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static REFUSE: Cell<bool> = const { Cell::new(false) };
}

fn factory(config: ureq::config::Config) -> Result<ureq::Agent, String> {
    BUILT.fetch_add(1, Ordering::SeqCst);
    if REFUSE.with(Cell::get) {
        return Err("the route refused".to_owned());
    }
    Ok(ureq::Agent::new_with_config(config))
}

/// A loopback server that answers one request with `status` and `body`, and sends back what it read.
fn serve_once(status: &str, extra: &str, body: &str) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/usage", listener.local_addr().expect("address"));
    let reply = format!(
        "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut buffer = [0u8; 4096];
        let read = stream.read(&mut buffer).expect("read");
        stream.write_all(reply.as_bytes()).expect("write");
        String::from_utf8_lossy(&buffer[..read]).into_owned()
    });
    (url, handle)
}

#[test]
fn an_installed_factory_builds_the_client_of_each_read() {
    install_agent(factory).expect("first install");
    assert!(
        install_agent(factory).is_err(),
        "a second install does not replace the first"
    );

    let (url, server) = serve_once("200 OK", "", r#"{"ok":true}"#);
    let before = BUILT.load(Ordering::SeqCst);
    let document = get_json(&url, &[("x-key", "secret")], Duration::from_secs(5)).expect("read");
    assert_eq!(document["ok"], true);
    assert_eq!(BUILT.load(Ordering::SeqCst), before + 1);
    let request = server.join().expect("server").to_ascii_lowercase();
    assert!(request.contains("x-key: secret"));
    assert!(request.contains("accept: application/json"));

    // A refusal keeps its status and headers, and a redirect is not followed, through the factory's client too.
    let (url, server) = serve_once("429 Too Many Requests", "Retry-After: 7\r\n", "{}");
    let exchange = get_exchange(&url, &[], Duration::from_secs(5)).expect("exchange");
    server.join().expect("server");
    assert_eq!(exchange.status, 429);
    assert_eq!(exchange.header("retry-after"), Some("7"));
    let (url, server) = serve_once("302 Found", "Location: http://127.0.0.1:9/\r\n", "");
    let exchange = get_exchange(&url, &[], Duration::from_secs(5)).expect("exchange");
    server.join().expect("server");
    assert_eq!(exchange.status, 302);

    // A factory that refuses ends the read as unreachable, with no request sent.
    REFUSE.with(|refuse| refuse.set(true));
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/usage", listener.local_addr().expect("address"));
    listener.set_nonblocking(true).expect("nonblocking");
    assert_eq!(
        get_json(&url, &[], Duration::from_secs(5)).unwrap_err(),
        ReadError::Unreachable
    );
    assert!(listener.accept().is_err(), "nothing connected");
    REFUSE.with(|refuse| refuse.set(false));
}
