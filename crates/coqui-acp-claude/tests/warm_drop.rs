//! `drop_all` stops the Claude Code processes kept ahead. In a test binary of its own, as it stops every pool of the process.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

mod support;

use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use coqui_acp_claude::harness::{
    Exit, Launch, PlainSpawn, Process, Spawn, Spawned, WarmPolicy, drop_all,
};
use coqui_acp_claude::{ClaudeAgent, ClaudeSettings};
use support::{Scratch, replaying};

/// `drop_all` stops the processes of every test here, so they take turns.
fn alone() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn drop_all_stops_every_process_kept_ahead() {
    let _alone = alone();
    let scratch = Scratch::new("drop");
    let mut defaults = replaying(None, &scratch.0);
    defaults
        .env
        .insert("CLAUDE_CONFIG_DIR".into(), scratch.0.clone().into());
    let mut settings = ClaudeSettings::new();
    settings.warm = WarmPolicy::new(2, Duration::from_secs(60));
    let agent = ClaudeAgent::new().defaults(defaults).settings(settings);
    agent.prewarm(&scratch.0);
    let limit = Instant::now() + Duration::from_secs(20);
    while agent.warm_ready(&scratch.0) < 2 {
        assert!(Instant::now() < limit, "two processes become warm");
        std::thread::sleep(Duration::from_millis(10));
    }
    drop_all();
    assert_eq!(agent.warm_ready(&scratch.0), 0);
}

const SLOW: Duration = Duration::from_millis(800);

/// Starts programs here whose kill takes [`SLOW`], as one passed on to another machine may.
#[derive(Default)]
struct SlowToEnd {
    ended: Arc<AtomicUsize>,
}

struct SlowProcess {
    inner: Box<dyn Process>,
    ended: Arc<AtomicUsize>,
}

impl Spawn for SlowToEnd {
    fn spawn(&self, launch: &Launch) -> io::Result<Spawned> {
        let mut spawned = PlainSpawn.spawn(launch)?;
        spawned.process = Box::new(SlowProcess {
            inner: spawned.process,
            ended: Arc::clone(&self.ended),
        });
        Ok(spawned)
    }
}

impl Process for SlowProcess {
    fn kill(&self) -> io::Result<()> {
        std::thread::sleep(SLOW);
        self.inner.kill()?;
        self.ended.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn try_wait(&self) -> io::Result<Option<Exit>> {
        self.inner.try_wait()
    }
}

#[test]
fn drop_all_ends_programs_that_are_slow_to_end_together() {
    const PROGRAMS: usize = 4;
    let _alone = alone();
    let scratch = Scratch::new("drop-slow");
    let mut defaults = replaying(None, &scratch.0);
    defaults
        .env
        .insert("CLAUDE_CONFIG_DIR".into(), scratch.0.clone().into());
    let mut settings = ClaudeSettings::new();
    settings.warm = WarmPolicy::new(PROGRAMS, Duration::from_secs(60));
    let spawn = SlowToEnd::default();
    let ended = Arc::clone(&spawn.ended);
    let agent = ClaudeAgent::new()
        .defaults(defaults)
        .settings(settings)
        .spawn(Arc::new(spawn));
    agent.prewarm(&scratch.0);
    let limit = Instant::now() + Duration::from_secs(20);
    while agent.warm_ready(&scratch.0) < PROGRAMS {
        assert!(Instant::now() < limit, "the processes become warm");
        std::thread::sleep(Duration::from_millis(10));
    }
    let began = Instant::now();
    drop_all();
    let took = began.elapsed();
    assert_eq!(ended.load(Ordering::SeqCst), PROGRAMS);
    assert!(took < SLOW * 2, "{PROGRAMS} programs took {took:?}");
}
