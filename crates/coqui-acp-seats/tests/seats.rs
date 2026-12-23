//! Seats on both databases, each test with two connections of its own.
#![cfg(any(feature = "sqlite", feature = "postgres"))]
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "threads, barriers and the files read are std's"
)]

mod support;

use core::time::Duration;
use std::sync::Barrier;
use std::thread;

use coqui_acp_pool::{NoneLeft, Reason};
use coqui_acp_seats::{Error, Holder, Seats, TakeError};
use coqui_db::ErrorKind;
use support::{HOST, holder, lapse, live, minute, open, pool, runs, take};

/// Whether `outcome` is the pool's refusal of an account at its cap.
fn at_capacity(outcome: &Result<coqui_acp_seats::Taken, TakeError<NoneLeft>>) -> bool {
    matches!(outcome, Err(TakeError::Refused(none)) if none.reasons.iter().all(|skipped| {
        matches!(skipped.reason, Reason::AtCapacity { active: 1, max: 1 })
    }))
}

on_each_database!(
    cap_one_two_takes_at_once_one_gets_the_seat_and_the_other_is_told,
    |fixture| {
        let seats = Seats::new();
        let (first, second_store) = (open(&fixture, &seats), open(&fixture, &seats));
        let pool = pool(&["ana-claude"], Some(1));
        for round in 0..5 {
            let barrier = Barrier::new(2);
            let (a, b) = (holder("runner-a"), holder("runner-b"));
            let (run_a, run_b) = (format!("a-{round}"), format!("b-{round}"));
            let (got_a, got_b) = thread::scope(|scope| {
                let one = scope.spawn(|| {
                    barrier.wait();
                    take(&first, &seats, &run_a, &a, minute(), &pool)
                });
                let two = scope.spawn(|| {
                    barrier.wait();
                    take(&second_store, &seats, &run_b, &b, minute(), &pool)
                });
                (one.join().unwrap(), two.join().unwrap())
            });
            assert!(
                got_a.is_ok() != got_b.is_ok(),
                "one take gets the seat: {got_a:?} {got_b:?}"
            );
            let (winner, loser, loser_run, loser_store) = if got_a.is_ok() {
                (a, b, &run_b, &second_store)
            } else {
                (b, a, &run_a, &first)
            };
            assert!(
                at_capacity(if got_a.is_ok() { &got_b } else { &got_a }),
                "the other is told the account is at its cap"
            );
            assert_eq!(live(&first, &seats).len(), 1);

            // The loser gets it once the first releases.
            let winner_run = live(&first, &seats)[0].run.clone();
            let released = first
                .write(|tx| seats.hold(tx, &[])?.release(&winner.id, &[&winner_run]))
                .unwrap();
            assert_eq!(released, 1);
            let taken = take(loser_store, &seats, loser_run, &loser, minute(), &pool).unwrap();
            assert_eq!(
                (taken.index, taken.seat.account.as_str()),
                (0, "ana-claude")
            );
            loser_store
                .write(|tx| seats.hold(tx, &[])?.release(&loser.id, &[loser_run]))
                .unwrap();
        }
    }
);

on_each_database!(
    cap_one_the_loser_gets_the_seat_once_the_first_lapses,
    |fixture| {
        let seats = Seats::new();
        let (first, other) = (open(&fixture, &seats), open(&fixture, &seats));
        let pool = pool(&["ana-claude"], Some(1));
        take(&first, &seats, "a", &holder("runner-a"), minute(), &pool).unwrap();
        let refused = take(&other, &seats, "b", &holder("runner-b"), minute(), &pool);
        assert!(at_capacity(&refused), "{refused:?}");
        lapse(&first, &seats, &["a"]);
        assert!(live(&other, &seats).is_empty(), "a lapsed seat is not live");
        let taken = take(&other, &seats, "b", &holder("runner-b"), minute(), &pool).unwrap();
        assert_eq!(taken.seat.run, "b");
        let stored = coqui_db::testing::rows(first.database().unwrap(), "seats", &["run"]).unwrap();
        let stored: Vec<String> = stored.iter().map(|row| row.text(0).unwrap()).collect();
        assert_eq!(
            stored,
            ["b"],
            "the lapsed seat was removed, not only left out"
        );
    }
);

on_each_database!(
    a_run_that_takes_again_gives_its_earlier_seat_back,
    |fixture| {
        let seats = Seats::new();
        let (first, other) = (open(&fixture, &seats), open(&fixture, &seats));
        let pool = pool(&["ana-claude", "ana-codex"], Some(1));
        let runner = holder("runner-a");
        assert_eq!(
            take(&first, &seats, "a", &runner, minute(), &pool)
                .unwrap()
                .seat
                .account,
            "ana-claude"
        );
        // Its own seat is not counted against it: it takes the first account again, and holds one seat.
        assert_eq!(
            take(&other, &seats, "a", &runner, minute(), &pool)
                .unwrap()
                .seat
                .account,
            "ana-claude"
        );
        assert_eq!(runs(&live(&first, &seats)), ["a"]);
        assert_eq!(
            take(&other, &seats, "b", &holder("runner-b"), minute(), &pool)
                .unwrap()
                .seat
                .account,
            "ana-codex"
        );
    }
);

on_each_database!(keep_puts_a_run_back_over_the_cap, |fixture| {
    let seats = Seats::new();
    let (first, other) = (open(&fixture, &seats), open(&fixture, &seats));
    let pool = pool(&["ana-claude"], Some(1));
    take(&first, &seats, "a", &holder("runner-a"), minute(), &pool).unwrap();
    let kept = other
        .write(|tx| {
            seats
                .hold(tx, &[])?
                .keep("b", &holder("runner-b"), Some("p"), "ana-claude", minute())
        })
        .unwrap();
    assert_eq!(
        (kept.account.as_str(), kept.project.as_deref()),
        ("ana-claude", Some("p"))
    );
    let room = first
        .read(|tx| seats.counts(tx, &["ana-claude", "ana-codex"]))
        .unwrap();
    assert_eq!(
        room.accounts.iter().map(|o| o.active).collect::<Vec<_>>(),
        [2, 0]
    );
    let refused = take(&first, &seats, "c", &holder("runner-c"), minute(), &pool);
    assert!(
        matches!(&refused, Err(TakeError::Refused(none))
            if matches!(none.reasons[0].reason, Reason::AtCapacity { active: 2, max: 1 })),
        "two seats on a cap of one: {refused:?}"
    );
});

on_each_database!(renew_answers_what_is_no_longer_held, |fixture| {
    let seats = Seats::new();
    let (first, other) = (open(&fixture, &seats), open(&fixture, &seats));
    let pool = pool(&["ana-claude"], None);
    let runner = holder("runner-a");
    let before = take(&first, &seats, "held", &runner, minute(), &pool)
        .unwrap()
        .seat;
    take(&first, &seats, "released", &runner, minute(), &pool).unwrap();
    take(&first, &seats, "lapsed", &runner, minute(), &pool).unwrap();
    take(
        &other,
        &seats,
        "theirs",
        &holder("runner-b"),
        minute(),
        &pool,
    )
    .unwrap();
    first
        .write(|tx| seats.hold(tx, &[])?.release(&runner.id, &["released"]))
        .unwrap();
    lapse(&first, &seats, &["lapsed"]);
    let asked = ["lapsed", "held", "never", "released", "theirs"];
    let lost = other
        .write(|tx| seats.hold(tx, &[])?.renew(&runner.id, &asked, minute()))
        .unwrap();
    assert_eq!(
        lost,
        ["lapsed", "never", "released", "theirs"],
        "in the order given"
    );
    let after = live(&first, &seats);
    let held = after.iter().find(|seat| seat.run == "held").unwrap();
    assert!(held.expires > before.expires, "the lapse moved on");
    assert_eq!(held.since, before.since, "a renewal is not a new seat");
    assert!(
        !runs(&after).contains(&"lapsed"),
        "a lapsed seat is not brought back"
    );
});

on_each_database!(
    a_ttl_of_zero_and_a_renewal_not_shorter_are_refused,
    |fixture| {
        let seats = Seats::new();
        let store = open(&fixture, &seats);
        let zero = coqui_acp_seats::Lifetime::new(Duration::ZERO, Duration::ZERO).unwrap_err();
        assert!(matches!(zero, Error::ZeroTtl));
        assert_eq!(
            zero.to_string(),
            "a seat's ttl is zero, so it would lapse as it is taken"
        );
        let same = coqui_acp_seats::Lifetime::new(Duration::from_secs(60), Duration::from_secs(60))
            .unwrap_err();
        assert!(matches!(same, Error::RenewalNotShorter { .. }));
        assert_eq!(
            same.to_string(),
            "a renewal every 60s is not shorter than the ttl of 60s, so a seat would lapse before it is renewed"
        );
        // So no seat with such a lifetime can be written at all.
        assert!(live(&store, &seats).is_empty());
    }
);

on_each_database!(
    drop_dead_touches_only_its_own_hosts_seats_and_an_id_used_again_is_dead,
    |fixture| {
        let seats = Seats::new();
        let (first, other) = (open(&fixture, &seats), open(&fixture, &seats));
        let pool = pool(&["ana-claude"], None);
        take(
            &first,
            &seats,
            "alive",
            &Holder::new("runner-a", HOST, 10, 100),
            minute(),
            &pool,
        )
        .unwrap();
        take(
            &first,
            &seats,
            "reused",
            &Holder::new("runner-b", HOST, 11, 200),
            minute(),
            &pool,
        )
        .unwrap();
        take(
            &other,
            &seats,
            "elsewhere",
            &Holder::new("runner-c", "host-b", 11, 200),
            minute(),
            &pool,
        )
        .unwrap();
        let mut asked = Vec::new();
        let dropped = other
            .write(|tx| {
                asked.clear();
                seats.hold(tx, &[])?.drop_dead(HOST, |pid, started| {
                    asked.push((pid, started));
                    // Process 11 lives, but it started at 999: not the one that took the seat.
                    matches!((pid, started), (10, 100) | (11, 999))
                })
            })
            .unwrap();
        assert_eq!(runs(&dropped), ["reused"]);
        assert_eq!(
            asked,
            [(10, 100), (11, 200)],
            "only this host's processes are asked, once each"
        );
        assert_eq!(runs(&live(&first, &seats)), ["alive", "elsewhere"]);
    }
);

on_each_database!(
    two_accounts_asked_in_opposite_orders_never_deadlock,
    |fixture| {
        let seats = Seats::new();
        let (first, other) = (open(&fixture, &seats), open(&fixture, &seats));
        let forward = pool(&["ana-claude", "ana-codex"], None);
        let backward = pool(&["ana-codex", "ana-claude"], None);
        let barrier = Barrier::new(2);
        let work = |store: &coqui_db::records::Store,
                    pool: &coqui_acp_pool::Pool<&'static str>,
                    name: &str| {
            let runner = holder(name);
            barrier.wait();
            for turn in 0..25 {
                let run = format!("{name}-{turn}");
                take(store, &seats, &run, &runner, minute(), pool)
                    .expect("a take that neither waits forever nor fails");
                store
                    .write(|tx| {
                        seats
                            .hold(tx, &[])?
                            .keep(&run, &runner, None, "ana-codex", minute())
                    })
                    .expect("a keep beside it");
                store
                    .write(|tx| seats.hold(tx, &[])?.release(&runner.id, &[&run]))
                    .expect("a release");
            }
        };
        thread::scope(|scope| {
            scope.spawn(|| work(&first, &forward, "forward"));
            scope.spawn(|| work(&other, &backward, "backward"));
        });
        assert!(live(&first, &seats).is_empty());
    }
);

on_each_database!(
    the_database_clock_decides_and_a_caller_clock_never_enters,
    |fixture| {
        let seats = Seats::new();
        let (first, other) = (open(&fixture, &seats), open(&fixture, &seats));
        let mut seen = None;
        let (taken, now) = first
            .write(|tx| {
                let mut held = seats.hold(tx, &[])?;
                let taken = held.take(
                    "a",
                    &holder("runner-a"),
                    None,
                    minute(),
                    &["ana-claude"],
                    |room| {
                        seen = Some(room.now);
                        Ok::<_, NoneLeft>(0)
                    },
                )?;
                let now = held.tx().now()?;
                Ok::<_, TakeError<NoneLeft>>((taken, now))
            })
            .unwrap();
        assert_eq!(
            seen,
            Some(now),
            "choose is handed the transaction's instant"
        );
        assert_eq!(taken.seat.since, now);
        assert_eq!(
            taken.seat.expires.seconds() - now.seconds(),
            60,
            "the ttl counts from the database's instant"
        );
        let room = other.read(|tx| seats.counts(tx, &["ana-claude"])).unwrap();
        assert_eq!(room.accounts[0].last_taken, Some(now));
        // Nothing in the crate reads the caller's clock: no instant enters but the database's.
        for file in ["lib.rs", "tables.rs", "values.rs", "write.rs", "error.rs"] {
            let path = format!("{}/src/{file}", env!("CARGO_MANIFEST_DIR"));
            let source = std::fs::read_to_string(&path).unwrap();
            for clock in ["SystemTime", "Instant", "std::time", "chrono", "time::now"] {
                assert!(!source.contains(clock), "{file} names {clock}");
            }
        }
    }
);

on_each_database!(
    every_refusal_is_its_own_error_and_nothing_is_written,
    |fixture| {
        let seats = Seats::new();
        let store = open(&fixture, &seats);
        let runner = holder("runner-a");
        let attempt = |run: &str, holder: &Holder, candidates: &[&str], index: usize| {
            store.write(|tx| {
                seats
                    .hold(tx, &[])?
                    .take(run, holder, None, minute(), candidates, |_| {
                        Ok::<_, NoneLeft>(index)
                    })
            })
        };
        let words = |outcome: Result<coqui_acp_seats::Taken, TakeError<NoneLeft>>| match outcome {
            Err(TakeError::Seats(error)) => error.to_string(),
            other => panic!("not a refusal of the seats: {other:?}"),
        };
        assert_eq!(
            words(attempt(" ", &runner, &["x"], 0)),
            "a seat's run is blank"
        );
        assert_eq!(
            words(attempt("a", &holder(""), &["x"], 0)),
            "a seat's holder is blank"
        );
        assert_eq!(
            words(attempt("a", &Holder::new("r", "", 1, 1), &["x"], 0)),
            "a seat's host is blank"
        );
        assert_eq!(
            words(attempt("a", &runner, &["x", ""], 0)),
            "a seat's account is blank"
        );
        assert_eq!(
            words(attempt("a", &runner, &[], 0)),
            "take was given no account to choose from"
        );
        assert_eq!(
            words(attempt("a", &runner, &["x", "y"], 2)),
            "the choice answered candidate 2, and there are 2"
        );
        assert!(live(&store, &seats).is_empty());
        // A write that holds after another record write is the database's refusal.
        let late = store.write(|tx| {
            seats.hold(tx, &[])?.release("runner-a", &["a"])?;
            seats.hold(tx, &[]).map(|_| ())
        });
        assert!(matches!(late, Err(Error::Database(error)) if error.kind() == ErrorKind::Usage));
    }
);

/// What `forget` answers, and what is left of `account`'s row and seats.
fn forget(store: &coqui_db::records::Store, seats: &Seats, account: &str) -> Result<bool, Error> {
    store.write(|tx| seats.hold(tx, &[])?.forget(account))
}

fn last_taken(
    store: &coqui_db::records::Store,
    seats: &Seats,
) -> Option<coqui_acp_seats::Timestamp> {
    let room = store.read(|tx| seats.counts(tx, &["ana-claude"])).unwrap();
    room.accounts[0].last_taken
}

on_each_database!(
    forget_is_refused_while_the_account_has_a_live_seat_and_then_removes_its_row,
    |fixture| {
        let seats = Seats::new();
        let (first, other) = (open(&fixture, &seats), open(&fixture, &seats));
        let pool = pool(&["ana-claude", "ana-codex"], None);
        assert!(
            !forget(&first, &seats, "ana-claude").unwrap(),
            "no row, nothing forgotten"
        );
        let runner = holder("runner-a");
        let taken = take(&first, &seats, "a", &runner, minute(), &pool).unwrap();
        assert_eq!(taken.seat.account, "ana-claude");
        let before = last_taken(&first, &seats);
        assert!(before.is_some());

        let refused = forget(&other, &seats, "ana-claude").unwrap_err();
        assert!(matches!(refused, Error::AccountInUse), "{refused:?}");
        assert_eq!(
            refused.to_string(),
            "the account has a live seat, so what it keeps is not forgotten"
        );
        assert_eq!(
            last_taken(&first, &seats),
            before,
            "a refusal removes nothing"
        );
        assert_eq!(runs(&live(&first, &seats)), ["a"]);
        // Another account's row is not in the way.
        assert!(!forget(&other, &seats, "ana-codex").unwrap());
        assert!(matches!(
            forget(&other, &seats, " ").unwrap_err(),
            Error::BlankAccount
        ));

        first
            .write(|tx| seats.hold(tx, &[])?.release(&runner.id, &["a"]))
            .unwrap();
        assert!(
            forget(&other, &seats, "ana-claude").unwrap(),
            "there was a row"
        );
        assert_eq!(last_taken(&first, &seats), None);
        assert!(
            !forget(&other, &seats, "ana-claude").unwrap(),
            "and now there is none"
        );

        // A later take makes the row anew.
        let again = take(&other, &seats, "b", &holder("runner-b"), minute(), &pool).unwrap();
        assert_eq!(again.seat.account, "ana-claude");
        assert_eq!(last_taken(&first, &seats), Some(again.seat.since));
    }
);

on_each_database!(
    forget_takes_lapsed_seats_of_the_account_with_it,
    |fixture| {
        let seats = Seats::new();
        let store = open(&fixture, &seats);
        let pool = pool(&["ana-claude"], None);
        take(
            &store,
            &seats,
            "lapsed",
            &holder("runner-a"),
            minute(),
            &pool,
        )
        .unwrap();
        take(&store, &seats, "kept", &holder("runner-b"), minute(), &pool).unwrap();
        lapse(&store, &seats, &["lapsed"]);
        // One live seat is enough to refuse, whatever has lapsed beside it.
        assert!(matches!(
            forget(&store, &seats, "ana-claude").unwrap_err(),
            Error::AccountInUse
        ));
        store
            .write(|tx| seats.hold(tx, &[])?.release("runner-b", &["kept"]))
            .unwrap();
        assert!(forget(&store, &seats, "ana-claude").unwrap());
        let stored = coqui_db::testing::rows(store.database().unwrap(), "seats", &["run"]).unwrap();
        assert!(stored.is_empty(), "the lapsed seat went with the account");
    }
);

on_each_database!(
    one_account_given_twice_shows_the_same_count_and_a_choice_of_either_counts_once,
    |fixture| {
        let seats = Seats::new();
        let (first, other) = (open(&fixture, &seats), open(&fixture, &seats));
        let pool = pool(&["ana-claude"], None);
        take(&first, &seats, "a", &holder("runner-a"), minute(), &pool).unwrap();
        let twice = ["ana-claude", "ana-claude"];
        let counts = |store: &coqui_db::records::Store| {
            let room = store.read(|tx| seats.counts(tx, &twice)).unwrap();
            room.accounts.iter().map(|o| o.active).collect::<Vec<_>>()
        };
        assert_eq!(counts(&other), [1, 1], "the same account, the same count");

        for (index, live_after) in [(0_usize, 2), (1, 3)] {
            let run = format!("b-{index}");
            let seen = std::cell::RefCell::new(Vec::new());
            let taken = other
                .write(|tx| {
                    seats.hold(tx, &[])?.take(
                        &run,
                        &holder("runner-b"),
                        None,
                        minute(),
                        &twice,
                        |room| {
                            *seen.borrow_mut() =
                                room.accounts.iter().map(|o| o.active).collect::<Vec<_>>();
                            Ok::<_, NoneLeft>(index)
                        },
                    )
                })
                .unwrap();
            assert_eq!(
                seen.into_inner(),
                [live_after - 1, live_after - 1],
                "both candidates show the one count"
            );
            assert_eq!(taken.index, index);
            assert_eq!(taken.seat.account, "ana-claude");
            assert_eq!(
                counts(&first),
                [live_after, live_after],
                "the seat counts once, whichever candidate took it"
            );
            assert_eq!(live(&first, &seats).len(), live_after as usize);
        }
    }
);
