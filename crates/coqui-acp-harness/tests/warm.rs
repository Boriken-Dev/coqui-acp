//! `drop_all` reaches the warm processes of every pool in the process, in a process of its own so that no other test's pool
//! is stopped with them.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use coqui_acp_harness::{
    Launch, Maker, WarmKey, WarmPolicy, WarmPool, Warmed, drop_all, drop_all_within,
};

/// `drop_all` reaches the pools of every test here, so they take turns.
fn alone() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Toy(Arc<AtomicBool>);

impl Warmed for Toy {
    fn ready(&self) -> bool {
        !self.0.load(Ordering::SeqCst)
    }
    fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn drop_all_stops_the_warm_processes_of_every_pool() {
    let _alone = alone();
    let policy = WarmPolicy::new(1, Duration::from_secs(60));
    let key = WarmKey::new(&policy, &Launch::new("agent"));
    let stops = [
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    ];
    let pools = [WarmPool::new(), WarmPool::new()];
    for (pool, stop) in pools.iter().zip(&stops) {
        let stop = Arc::clone(stop);
        let make: Maker<Toy> = Arc::new(move || Ok(Toy(Arc::clone(&stop))));
        pool.fill(&key, &policy, &make);
    }
    let limit = Instant::now() + Duration::from_secs(10);
    while pools.iter().any(|pool| pool.ready(&key) == 0) {
        assert!(Instant::now() < limit, "the processes start");
        std::thread::sleep(Duration::from_millis(10));
    }
    drop_all();
    assert!(stops.iter().all(|stop| stop.load(Ordering::SeqCst)));
    assert!(pools.iter().all(|pool| pool.ready(&key) == 0));
}

/// Stands for a program that is slow to end: `stop` says it was told, then lasts until `end` returns.
struct Slow {
    told: Arc<AtomicUsize>,
    ended: Arc<AtomicUsize>,
    end: Arc<dyn Fn() + Send + Sync>,
}

impl Warmed for Slow {
    fn ready(&self) -> bool {
        true
    }
    fn stop(&self) {
        self.told.fetch_add(1, Ordering::SeqCst);
        (self.end)();
        self.ended.fetch_add(1, Ordering::SeqCst);
    }
}

/// Two pools with three slow programs each, all ready.
struct SlowPools {
    pools: [WarmPool<Slow>; 2],
    told: Arc<AtomicUsize>,
    ended: Arc<AtomicUsize>,
}

const SLOW: usize = 6;

fn slow_pools(end: impl Fn() + Send + Sync + 'static) -> SlowPools {
    let slow = SlowPools {
        pools: [WarmPool::new(), WarmPool::new()],
        told: Arc::default(),
        ended: Arc::default(),
    };
    let policy = WarmPolicy::new(SLOW / 2, Duration::from_secs(60));
    let key = WarmKey::new(&policy, &Launch::new("slow"));
    let end: Arc<dyn Fn() + Send + Sync> = Arc::new(end);
    let (told, ended) = (Arc::clone(&slow.told), Arc::clone(&slow.ended));
    let make: Maker<Slow> = Arc::new(move || {
        Ok(Slow {
            told: Arc::clone(&told),
            ended: Arc::clone(&ended),
            end: Arc::clone(&end),
        })
    });
    for pool in &slow.pools {
        pool.fill(&key, &policy, &make);
    }
    until("the slow programs start", || {
        slow.pools.iter().all(|pool| pool.ready(&key) == SLOW / 2)
    });
    slow
}

fn until(what: &str, done: impl Fn() -> bool) {
    let limit = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < limit, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn drop_all_takes_about_as_long_as_the_slowest_program() {
    let _alone = alone();
    const ONE: Duration = Duration::from_millis(500);
    let slow = slow_pools(|| std::thread::sleep(ONE));
    let began = Instant::now();
    drop_all();
    let took = began.elapsed();
    assert_eq!(
        slow.ended.load(Ordering::SeqCst),
        SLOW,
        "it waits for all of them"
    );
    assert!(took >= ONE, "{took:?}");
    assert!(took < ONE * 3, "{SLOW} programs took {took:?}");
}

#[test]
fn drop_all_within_tells_every_program_and_waits_no_longer_than_it_is_given() {
    let _alone = alone();
    let released = Arc::new(AtomicBool::new(false));
    let gate = Arc::clone(&released);
    let slow = slow_pools(move || {
        until("the test lets them end", || gate.load(Ordering::SeqCst));
    });
    let began = Instant::now();
    assert_eq!(drop_all_within(Duration::from_millis(200)), SLOW);
    let took = began.elapsed();
    assert!(took >= Duration::from_millis(200), "{took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
    until("every one is told while none has ended", || {
        slow.told.load(Ordering::SeqCst) == SLOW
    });
    assert_eq!(slow.ended.load(Ordering::SeqCst), 0);
    // Those left go on ending by themselves, and are not counted again.
    released.store(true, Ordering::SeqCst);
    until("they end", || slow.ended.load(Ordering::SeqCst) == SLOW);
    assert_eq!(drop_all_within(Duration::ZERO), 0);
}

#[test]
fn drop_all_within_of_a_pool_leaves_the_other_pools_alone() {
    let _alone = alone();
    let slow = slow_pools(|| {});
    assert_eq!(slow.pools[0].drop_all_within(Duration::from_secs(10)), 0);
    assert_eq!(slow.ended.load(Ordering::SeqCst), SLOW / 2);
}
