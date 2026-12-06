//! A replacement started through the spawner of a connection that has ended does not hold the pool: the start ends at once
//! and the next `fill` starts a process without waiting out the retries.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use coqui_acp_harness::{Launch, Maker, WarmKey, WarmPolicy, WarmPool, Warmed};

struct Toy;

impl Warmed for Toy {
    fn ready(&self) -> bool {
        true
    }
    fn stop(&self) {}
}

/// A maker that starts through a connection: it fails as a spawner does once its connection ended.
fn through(open: &Arc<AtomicBool>, calls: &Arc<AtomicUsize>) -> Maker<Toy> {
    let open = Arc::clone(open);
    let calls = Arc::clone(calls);
    Arc::new(move || {
        calls.fetch_add(1, Ordering::SeqCst);
        if open.load(Ordering::SeqCst) {
            Ok(Toy)
        } else {
            Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the connection has ended",
            ))
        }
    })
}

#[test]
fn a_refill_through_an_ended_connection_frees_the_pool_at_once() {
    let policy = WarmPolicy::new(1, Duration::from_secs(60));
    let key = WarmKey::new(&policy, &Launch::new("agent"));
    let pool = WarmPool::new();

    // The connection that asks `session/new` takes the warm process, and ends before its replacement starts.
    let first = Arc::new(AtomicBool::new(true));
    let first_calls = Arc::new(AtomicUsize::new(0));
    pool.fill(&key, &policy, &through(&first, &first_calls));
    let limit = Instant::now() + Duration::from_secs(10);
    while pool.ready(&key) == 0 {
        assert!(Instant::now() < limit, "the first process starts");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(pool.take(&key, &policy).is_some());
    first.store(false, Ordering::SeqCst);
    pool.fill(&key, &policy, &through(&first, &first_calls));

    // Past the first tries of a retry that would go on for seconds.
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(pool.ready(&key), 0);
    let before = first_calls.load(Ordering::SeqCst);

    // The next ask, from a live connection, is served by a process started at once.
    let second = Arc::new(AtomicBool::new(true));
    let second_calls = Arc::new(AtomicUsize::new(0));
    pool.fill(&key, &policy, &through(&second, &second_calls));
    let limit = Instant::now() + Duration::from_millis(250);
    while pool.ready(&key) == 0 {
        assert!(
            Instant::now() < limit,
            "the pool is held by the ended connection's retries"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        before <= 3,
        "the ended connection's maker is tried once in each of its forms, not retried ({before})"
    );
}
