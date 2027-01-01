use super::*;

fn replay(recording: &str) -> Vec<Event> {
    let mut parser = Parser::new(Arc::new(|_| Ok(())), 64);
    let mut events = Vec::new();
    for row in recording
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
    {
        let line = &row["line"];
        if line["method"] == "turn/steer" {
            let params = &line["params"];
            parser.track_steer(
                id_text(&line["id"]),
                params["clientUserMessageId"].as_str().unwrap(),
                vec![Content::Text(
                    params["input"][0]["text"].as_str().unwrap().into(),
                )],
            );
        } else if row["way"] == "out" {
            events.extend(parser.line(line));
        }
    }
    assert!(parser.take_undelivered().is_empty());
    events
}

fn outcomes(events: &[Event]) -> Vec<SteerOutcome> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Steered {
                outcome, content, ..
            } => {
                assert_eq!(content.is_empty(), *outcome == SteerOutcome::NotTaken);
                Some(*outcome)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn steer_recorded_accepted() {
    let events = replay(include_str!("../tests/fixtures/steer_accepted.jsonl"));
    assert_eq!(outcomes(&events), [SteerOutcome::Now]);
}

#[test]
fn steer_recorded_refused() {
    let events = replay(include_str!("../tests/fixtures/steer_refused.jsonl"));
    assert_eq!(
        outcomes(&events),
        [SteerOutcome::NotTaken, SteerOutcome::NotTaken]
    );
}

#[test]
fn steer_recorded_interrupted() {
    let events = replay(include_str!("../tests/fixtures/steer_interrupted.jsonl"));
    assert_eq!(outcomes(&events), [SteerOutcome::Now]);
    assert!(matches!(
        events.last(),
        Some(Event::TurnEnd(TurnEnd::Stopped {
            stop: Stop::Cancelled,
            ..
        }))
    ));
}
