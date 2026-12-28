//! What the default client trusts: the system's certificates and nothing built in. Every server here is on loopback
//! and its certificate is made by the test; none is added to any store.
#![cfg(feature = "reader")]
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a test names what it uses from std"
)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use coqui_acp_api::reader::{ReadError, agent, get_exchange, ureq};
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
use rustls::pki_types::PrivatePkcs8KeyDer;

/// An HTTPS server for `127.0.0.1` under a certificate of an authority of its own.
struct Server {
    address: SocketAddr,
    /// The authority's certificate, PEM.
    #[cfg_attr(
        any(windows, target_vendor = "apple"),
        allow(dead_code, reason = "read by the Unix test only")
    )]
    authority: String,
    /// For each connection, the request head that arrived, or why the handshake ended.
    seen: Receiver<Result<String, String>>,
}

impl Server {
    fn url(&self) -> String {
        format!("https://{}/usage", self.address)
    }

    #[allow(
        deprecated,
        reason = "rustls deprecates its ring provider from 0.23.48, and the family stays on ring"
    )]
    fn start() -> Self {
        let authority_key = KeyPair::generate().expect("key");
        let mut authority = CertificateParams::new(Vec::new()).expect("params");
        authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        authority
            .distinguished_name
            .push(DnType::CommonName, "Test authority");
        let authority_certificate = authority.self_signed(&authority_key).expect("authority");
        let issuer = Issuer::new(authority, authority_key);
        let key = KeyPair::generate().expect("key");
        let certificate = CertificateParams::new(vec!["127.0.0.1".to_owned()])
            .expect("params")
            .signed_by(&key, &issuer)
            .expect("certificate");
        let config = Arc::new(
            rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_no_client_auth()
            .with_single_cert(
                vec![
                    certificate.der().clone(),
                    authority_certificate.der().clone(),
                ],
                PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            )
            .expect("server configuration"),
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        let (sender, seen) = channel();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let connection =
                    rustls::ServerConnection::new(Arc::clone(&config)).expect("connection");
                let mut tls = rustls::StreamOwned::new(connection, stream);
                let mut head = [0u8; 4096];
                let outcome = match tls.read(&mut head) {
                    Ok(read) => {
                        let body = r#"{"plan":"max"}"#;
                        let _ = write!(
                            tls,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        tls.conn.send_close_notify();
                        let _ = tls.flush();
                        Ok(String::from_utf8_lossy(&head[..read]).into_owned())
                    }
                    Err(error) => Err(error.to_string()),
                };
                if sender.send(outcome).is_err() {
                    return;
                }
            }
        });
        Self {
            address,
            authority: authority_certificate.pem(),
            seen,
        }
    }
}

#[test]
fn a_certificate_the_system_does_not_trust_is_refused() {
    let server = Server::start();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .build();
    let error = agent(config)
        .expect("the default client")
        .get(server.url())
        .call()
        .expect_err("the certificate is not trusted");
    assert!(
        error.to_string().contains("invalid peer certificate"),
        "{error}"
    );
    let outcome = server
        .seen
        .recv_timeout(Duration::from_secs(20))
        .expect("the server was reached");
    assert!(outcome.is_err(), "no request was sent: {outcome:?}");
    assert_eq!(
        get_exchange(&server.url(), &[], Duration::from_secs(20)).unwrap_err(),
        ReadError::Unreachable
    );
}

#[test]
fn a_server_that_never_answers_the_handshake_ends_at_the_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("https://{}/usage", listener.local_addr().expect("address"));
    let started = Instant::now();
    assert_eq!(
        get_exchange(&url, &[], Duration::from_millis(500)).unwrap_err(),
        ReadError::Unreachable
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

/// The system's certificates are what is trusted: a Unix system names them in `SSL_CERT_FILE`, so the server's
/// authority can be one of them for a single process. Elsewhere only the operating system's store says, and no test
/// adds to it.
#[cfg(all(unix, not(target_vendor = "apple"), not(target_os = "android")))]
#[test]
fn an_authority_among_the_systems_certificates_is_trusted() {
    const URL: &str = "COQUI_ACP_TEST_TRUSTED_URL";
    if let Ok(url) = std::env::var(URL) {
        let read = get_exchange(&url, &[], Duration::from_secs(20)).expect("read");
        assert_eq!(read.status, 200);
        assert_eq!(read.document.expect("a document")["plan"], "max");
        return;
    }
    let server = Server::start();
    let store = std::env::temp_dir().join(format!("coqui-acp-roots-{}.pem", std::process::id()));
    std::fs::write(&store, &server.authority).expect("write");
    let status = std::process::Command::new(std::env::current_exe().expect("this test"))
        .args([
            "--exact",
            "an_authority_among_the_systems_certificates_is_trusted",
        ])
        .env(URL, server.url())
        .env("SSL_CERT_FILE", &store)
        .env_remove("SSL_CERT_DIR")
        .status()
        .expect("run");
    let _ = std::fs::remove_file(&store);
    assert!(status.success(), "the read in the child process failed");
}
