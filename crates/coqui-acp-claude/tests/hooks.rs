//! The hook plugin through a real session: the stand-in `fake_claude` fails a turn as Claude Code does (an error `result`, then
//! the `StopFailure` hook of the plugin it was given, posted a moment later), and the turn's end carries what the hook said.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

mod support;

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use coqui_acp_api::usage::{LimitHit, LimitKind};
use coqui_acp_claude::harness::event::{Content, Event, TurnEnd};
use coqui_acp_claude::plugin::META_STOP_ERROR;
use coqui_acp_claude::{
    ClaudeLaunch, ClaudeSession, ClaudeSettings, HookSettings, PlainSpawn, SessionStart,
};
use support::Scratch;

fn fake() -> PathBuf {
    let tests = std::env::current_exe().unwrap();
    let profile = tests
        .ancestors()
        .skip(1)
        .find(|folder| folder.join("examples").is_dir())
        .expect("a test binary is below target/<profile>, which holds examples/")
        .to_path_buf();
    profile
        .join("examples")
        .join(format!("fake_claude{}", std::env::consts::EXE_SUFFIX))
}

struct Run {
    session: ClaudeSession,
    events: mpsc::Receiver<Event>,
    _scratch: Scratch,
}

fn start(name: &str, hooks: Option<HookSettings>) -> Run {
    let scratch = Scratch::new(name);
    let cwd = scratch.0.join("w");
    std::fs::create_dir_all(&cwd).unwrap();
    let mut launch = ClaudeLaunch::new(&cwd);
    launch.executable = fake().into();
    launch.session = SessionStart::New("6f2c1b0e-0000-4000-8000-00000000b00c".into());
    launch
        .env
        .insert("CLAUDE_CONFIG_DIR".into(), scratch.0.join("c").into());
    let mut settings = ClaudeSettings::new();
    settings.hooks = hooks;
    let (sender, events) = mpsc::channel();
    let session = ClaudeSession::start(&launch, &PlainSpawn, settings, move |event| {
        sender.send(event).is_ok()
    })
    .expect("the stand-in starts");
    Run {
        session,
        events,
        _scratch: scratch,
    }
}

impl Run {
    /// Sends `text` and returns every event up to the turn's end.
    fn turn(&self, text: &str) -> Vec<Event> {
        self.session.prompt(&[Content::Text(text.into())]).unwrap();
        let mut seen = Vec::new();
        loop {
            let event = self
                .events
                .recv_timeout(Duration::from_secs(20))
                .expect("the turn did not end");
            let ended = matches!(event, Event::TurnEnd(_));
            seen.push(event);
            if ended {
                return seen;
            }
        }
    }
}

fn end_of(events: &[Event]) -> &TurnEnd {
    events
        .iter()
        .find_map(|event| match event {
            Event::TurnEnd(end) => Some(end),
            _ => None,
        })
        .unwrap()
}

fn limit_of(events: &[Event]) -> &LimitHit {
    match end_of(events) {
        TurnEnd::Limited(hit) => hit,
        other => panic!("limited, not {other:?}"),
    }
}

fn stop_error(events: &[Event]) -> Option<serde_json::Value> {
    events.iter().find_map(|event| match event {
        Event::TurnMeta(meta) => meta.get(META_STOP_ERROR).cloned(),
        _ => None,
    })
}

#[test]
fn a_prompt_too_long_turn_ends_as_a_context_window_limit_with_the_hooks_error() {
    let run = start("long", Some(HookSettings::new()));
    let events = run.turn("fail long");
    let hit = limit_of(&events);
    assert_eq!(hit.kind, Some(LimitKind::ContextWindow));
    assert_eq!(hit.continuable, Some(false));
    let said = stop_error(&events).expect("the hook's error is recorded before the end");
    assert_eq!(said["error"], "invalid_request");
    assert!(
        said["details"]
            .as_str()
            .unwrap()
            .contains("prompt is too long")
    );
}

/// The words of a full window are no limit where Claude Code's `terminal_reason` does not say it: the model may have written them.
#[test]
fn a_failed_turn_that_only_has_the_words_of_a_full_window_stays_a_failure() {
    let run = start("words", Some(HookSettings::new()));
    let events = run.turn("fail words");
    assert!(matches!(end_of(&events), TurnEnd::Failed(_)), "{events:?}");
    assert_eq!(stop_error(&events).unwrap()["error"], "invalid_request");
}

/// A prompt too long with no plugin is still a context window limit, from the `terminal_reason` Claude Code writes itself.
#[test]
fn without_the_plugin_the_terminal_reason_alone_states_the_context_window() {
    let run = start("long-plain", None);
    let events = run.turn("fail long");
    assert_eq!(limit_of(&events).kind, Some(LimitKind::ContextWindow));
    assert!(stop_error(&events).is_none());
}

#[test]
fn a_rate_limit_failure_is_the_apis_rate_limit_and_waits_for_the_hook() {
    let run = start("rate", Some(HookSettings::new()));
    let events = run.turn("fail 429");
    let hit = limit_of(&events);
    assert_eq!(hit.kind, Some(LimitKind::RateLimit));
    assert_eq!(hit.continuable, Some(true));
    assert_eq!(stop_error(&events).unwrap()["error"], "rate_limit");
    // A later turn does not see the first one's failure.
    let next = run.turn("hello");
    assert!(matches!(end_of(&next), TurnEnd::Stopped { .. }));
    assert!(stop_error(&next).is_none());
}

#[test]
fn a_server_error_stays_a_failure_and_records_the_error() {
    let run = start("server", Some(HookSettings::new()));
    let events = run.turn("fail 529");
    assert!(matches!(end_of(&events), TurnEnd::Failed(_)), "{events:?}");
    assert_eq!(stop_error(&events).unwrap()["error"], "server_error");
}

#[test]
fn a_402_ends_as_a_credit_limit_at_once_with_no_hook_to_wait_for() {
    let mut hooks = HookSettings::new();
    hooks.wait = Duration::from_secs(30);
    let run = start("credit", Some(hooks));
    let began = Instant::now();
    let events = run.turn("fail 402");
    assert!(
        began.elapsed() < Duration::from_secs(15),
        "Claude Code sends no hook for a 402"
    );
    assert_eq!(limit_of(&events).kind, Some(LimitKind::Credit));
    assert!(stop_error(&events).is_none());
}

#[test]
fn a_hook_that_never_comes_costs_only_the_wait() {
    let mut hooks = HookSettings::new();
    hooks.wait = Duration::from_millis(150);
    let run = start("late", Some(hooks));
    let events = run.turn("fail 529 nohook");
    assert!(matches!(end_of(&events), TurnEnd::Failed(_)));
    assert!(stop_error(&events).is_none());
}
