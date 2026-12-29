//! A service's model list against a loopback address: a list that names no model is a failed listing that says why.
#![cfg(feature = "service")]
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a test names what it uses from std"
)]

use std::io::{Read as _, Write as _};
use std::net::TcpListener;

use coqui_acp_api::service::{anthropic_models, openai_models};
use coqui_acp_api::{ModelInfo, ModelListing, UnknownKind};

/// An address that answers its requests with `pages`, in order, and the last one from then on.
fn serving(pages: &'static [&'static str]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        for (index, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { return };
            let mut bytes = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => bytes.extend_from_slice(&chunk[..n]),
                }
            }
            let body = pages[index.min(pages.len() - 1)];
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    address
}

/// What both formats answer for an address that serves `pages`.
fn both(pages: &'static [&'static str]) -> [ModelListing; 2] {
    [
        openai_models(&serving(pages), "key"),
        anthropic_models(&serving(pages), "key", false),
    ]
}

fn failed_because(listing: &ModelListing, words: &str) {
    assert!(!listing.known && listing.models.is_empty(), "{listing:?}");
    assert_eq!(listing.unknown_kind, Some(UnknownKind::Failed));
    assert_eq!(listing.unknown_because.as_deref(), Some(words));
}

fn ids(listing: &ModelListing) -> Vec<&str> {
    assert!(listing.known, "{listing:?}");
    listing.models.iter().map(|m| m.id.as_str()).collect()
}

#[test]
fn an_empty_list_is_a_failed_listing_that_says_it_was_empty() {
    for listing in both(&[r#"{"data":[]}"#]) {
        failed_because(&listing, "the address's model list is empty");
    }
}

#[test]
fn a_list_whose_entries_have_no_id_is_a_failed_listing_that_says_so() {
    for listing in both(&[r#"{"data":[{"name":"a"},{"id":""},{"id":7}]}"#]) {
        failed_because(
            &listing,
            "no entry of the address's model list has an id (3 read)",
        );
    }
}

#[test]
fn the_entries_with_an_id_are_listed_beside_those_without() {
    for listing in both(&[r#"{"data":[{"name":"a"},{"id":"one"},{"id":""},{"id":"two"}]}"#]) {
        assert_eq!(ids(&listing), ["one", "two"]);
    }
}

#[test]
fn an_empty_page_after_one_with_models_is_the_end_of_the_list() {
    let listing = anthropic_models(
        &serving(&[
            r#"{"data":[{"id":"one"}],"has_more":true,"last_id":"one"}"#,
            r#"{"data":[],"has_more":false}"#,
        ]),
        "key",
        false,
    );
    assert_eq!(ids(&listing), ["one"]);
}

#[test]
fn the_entries_of_every_page_are_counted() {
    let listing = anthropic_models(
        &serving(&[
            r#"{"data":[{"name":"a"}],"has_more":true,"last_id":"a"}"#,
            r#"{"data":[],"has_more":false}"#,
        ]),
        "key",
        false,
    );
    failed_because(
        &listing,
        "no entry of the address's model list has an id (1 read)",
    );
}

#[test]
fn a_provider_still_says_in_its_own_words_that_it_offers_no_model() {
    let own = ModelListing::unavailable(UnknownKind::Failed, "this plan includes no model");
    failed_because(&own, "this plan includes no model");
    // The shared check keeps a list that has a model as it is.
    let read = ModelListing::read("the list", 1, vec![ModelInfo::new("one")]);
    assert_eq!(read, ModelListing::of(vec![ModelInfo::new("one")]));
}
