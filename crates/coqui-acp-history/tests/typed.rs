//! The history types as serde and guatiao values: the on-disk format is untouched, and what crosses a typed channel
//! reads back as the document it was.

mod support;

use coqui_acp_history::{Body, Document, Header, Line, Origin, Stop, StopReason, Trigger};
use guatiao::{FromValue, ToValue};
use serde_json::{Value, json};
use support::{case_text, vectors};

fn documents() -> Vec<(String, Document)> {
    let cases = vectors("valid.json")["cases"].as_array().unwrap().clone();
    let all: Vec<_> = cases
        .iter()
        .filter_map(|case| {
            let name = case["name"].as_str().unwrap().to_owned();
            Document::from_slice(case_text(case).as_bytes())
                .ok()
                .map(|doc| (name, doc))
        })
        .collect();
    assert!(all.len() >= 20, "the vectors read: {}", all.len());
    all
}

#[test]
fn a_document_survives_serde_and_writes_the_same_bytes() {
    for (name, doc) in documents() {
        let value = serde_json::to_value(&doc).unwrap();
        let back: Document =
            serde_json::from_value(value.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(back, doc, "{name}");
        assert_eq!(back.to_vec().unwrap(), doc.to_vec().unwrap(), "{name}");
        // The text form is the envelope the file holds, line for line.
        for (line, written) in doc.lines.iter().zip(value["lines"].as_array().unwrap()) {
            let file: Value = serde_json::from_str(&line.to_json().unwrap()).unwrap();
            assert_eq!(*written, file, "{name}");
        }
    }
}

#[test]
fn a_document_survives_guatiao_values() {
    for (name, doc) in documents() {
        let value = doc.to_value().unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let back = Document::from_value(&value).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(back.to_vec().unwrap(), doc.to_vec().unwrap(), "{name}");
    }
}

#[test]
fn lines_bodies_and_their_parts_round_trip() {
    let lines = [
        Line::text_prompt("hello").at("2026-01-02T03:04:05Z"),
        Line::update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hi"}}))
            .meta(json!({"k": 1})),
        Line::turn_end(Stop::Acp(StopReason::EndTurn)),
        Line::turn_end(Stop::Error),
        Line::compaction("summary"),
        Line::new(Body::Cancel),
        Line::new(Body::Compaction {
            summary: None,
            trigger: Some(Trigger::Manual),
            pre_tokens: Some(7),
        }),
    ];
    for line in lines {
        let value = serde_json::to_value(&line).unwrap();
        assert_eq!(serde_json::from_value::<Line>(value).unwrap(), line);
        assert_eq!(Line::from_value(&line.to_value().unwrap()).unwrap(), line);
        let body = serde_json::to_value(&line.body).unwrap();
        assert_eq!(serde_json::from_value::<Body>(body).unwrap(), line.body);
    }
    for stop in [Stop::Acp(StopReason::Cancelled), Stop::Error] {
        let value = serde_json::to_value(stop).unwrap();
        assert_eq!(serde_json::from_value::<Stop>(value).unwrap(), stop);
    }
    assert!(serde_json::from_value::<Stop>(json!("nonsense")).is_err());
    assert!(serde_json::from_value::<Trigger>(json!("sometimes")).is_err());
}

#[test]
fn a_value_the_format_refuses_is_not_read_and_a_wrong_digest_is_caught() {
    assert!(serde_json::from_value::<Line>(json!({"method": "nonsense"})).is_err());
    assert!(serde_json::from_value::<Header>(json!({"format": "other"})).is_err());
    let mut doc = Document::new(Header::new(
        "0b2e9a4c-7a35-4d2f-9f0e-0f4f3f1f2a11",
        Origin::new("pi"),
    ));
    doc.lines.push(Line::text_prompt("hello"));
    doc.seal().unwrap();
    let mut value = serde_json::to_value(&doc).unwrap();
    assert!(serde_json::from_value::<Document>(value.clone()).is_ok());
    value["lines"][0]["params"]["prompt"][0]["text"] = json!("changed");
    assert!(serde_json::from_value::<Document>(value).is_err());
}
