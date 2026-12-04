//! With no factory installed a read uses the plain client, as it always did.
#![cfg(feature = "reader")]
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a test names what it uses from std"
)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

use coqui_acp_api::reader::{ReadError, agent, get_json};

#[test]
fn a_read_with_no_factory_installed_reaches_the_server() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/usage", listener.local_addr().expect("address"));
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut buffer = [0u8; 4096];
        let _ = stream.read(&mut buffer).expect("read");
        let body = r#"{"plan":"max"}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("write");
    });
    let document = get_json(&url, &[], Duration::from_secs(5)).expect("read");
    server.join().expect("server");
    assert_eq!(document["plan"], "max");
    assert!(agent(ureq::Agent::config_builder().build()).is_ok());
    assert_eq!(
        get_json("ftp://example.invalid/", &[], Duration::from_secs(1)).unwrap_err(),
        ReadError::BadAddress
    );
}
