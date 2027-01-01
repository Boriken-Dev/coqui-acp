use super::*;

fn replay(recording: &str) -> (Parser, Vec<Event>) {
    let mut parser = Parser::new(Arc::new(|_| Ok(())), 64);
    parser.names_prompts();
    let mut events = Vec::new();
    for row in recording
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
    {
        let line = &row["line"];
        match row["way"].as_str().unwrap() {
            "in:P1" => parser.prompting_as(line["uuid"].as_str().unwrap()),
            way if way.starts_with("in:P") => {
                let text = line["message"]["content"][0]["text"].as_str().unwrap();
                parser
                    .write_steer(
                        line["uuid"].as_str().unwrap().into(),
                        "correction",
                        vec![Content::Text(text.into())],
                        line["message"]["content"].as_array().unwrap().clone(),
                    )
                    .unwrap();
            }
            "out" => events.extend(parser.line(line)),
            "probe" if line == "ending the process tree" => {
                events.extend(parser.take_undelivered())
            }
            _ => {}
        }
    }
    (parser, events)
}

fn outcomes(events: &[Event]) -> Vec<SteerOutcome> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Steered {
                id,
                outcome,
                content,
            } => {
                assert_eq!(id, "correction");
                assert_eq!(content.is_empty(), *outcome == SteerOutcome::NotTaken);
                Some(*outcome)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn steer_recorded_merged() {
    let (_, events) = replay(include_str!("../tests/fixtures/steer_merged.jsonl"));
    assert_eq!(outcomes(&events), [SteerOutcome::Now]);
    let delivered = events
        .iter()
        .position(|event| matches!(event, Event::Steered { .. }))
        .unwrap();
    let end = events
        .iter()
        .position(|event| matches!(event, Event::TurnEnd(_)))
        .unwrap();
    assert!(delivered < end);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::OwnTurnEnd(_)))
    );
}

#[test]
fn steer_recorded_after_turn() {
    let (mut parser, events) = replay(include_str!("../tests/fixtures/steer_after_turn.jsonl"));
    assert_eq!(outcomes(&events), [SteerOutcome::AfterTurn]);
    let order: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::TurnEnd(_) => Some("prompt end"),
            Event::OwnTurnStart => Some("next turn"),
            Event::Steered { .. } => Some("user"),
            Event::OwnTurnEnd(_) => Some("next end"),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["prompt end", "next turn", "user", "next end"]);
    assert!(!parser.delivering_steers());
    parser.prompting_as("another");
    assert!(
        parser
            .line(
                &json!({"type": "result", "subtype": "success", "user_message_uuids": ["another"]})
            )
            .iter()
            .any(|event| matches!(event, Event::TurnEnd(_)))
    );
}

#[test]
fn steer_recorded_cancelled() {
    let (mut parser, events) = replay(include_str!("../tests/fixtures/steer_cancelled.jsonl"));
    assert_eq!(outcomes(&events), [SteerOutcome::NotTaken]);
    assert!(!parser.delivering_steers());
    assert!(parser.take_undelivered().is_empty());
}

#[test]
fn steer_recorded_program_gone() {
    let (mut parser, events) = replay(include_str!("../tests/fixtures/steer_program_gone.jsonl"));
    assert_eq!(outcomes(&events), [SteerOutcome::NotTaken]);
    assert!(parser.take_undelivered().is_empty());
}
