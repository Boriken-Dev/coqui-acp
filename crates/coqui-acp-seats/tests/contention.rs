//! A take that PostgreSQL fails as contended runs again, and its second `choose` sees the other writer's seat.
#![cfg(feature = "postgres")]
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "threads, channels and atomics are std's"
)]

mod support;

use core::sync::atomic::{AtomicUsize, Ordering};
use core::time::Duration;
use std::sync::Mutex;
use std::sync::mpsc;
use std::thread;

use coqui_acp_pool::NoneLeft;
use coqui_acp_seats::{Seats, TakeError, Taken};
use support::{holder, live, minute, open, runs};

const WAIT: Duration = Duration::from_secs(20);

/// Locks the one row of the test's own `gate` table, in plain SQL.
fn lock_gate(tx: &mut coqui_db::records::RecordTx<'_>) -> coqui_db::Result<u64> {
    tx.sql(|plain| plain.execute("UPDATE gate SET id = id WHERE id = 1", &[]))
}

#[test]
#[ignore = "needs COQUI_SQL_TEST_POSTGRES_URL, a PostgreSQL server the tests may make schemas on"]
fn a_take_failed_as_contended_runs_again_and_its_choose_sees_the_other_seat() {
    let fixture = support::postgres();
    let seats = Seats::new();
    let (writer, other) = (open(&fixture, &seats), open(&fixture, &seats));
    writer
        .database()
        .unwrap()
        .write(|tx| {
            tx.batch("CREATE TABLE gate (id INTEGER PRIMARY KEY); INSERT INTO gate VALUES (1)")
        })
        .unwrap();

    // The other writer holds the gate, then asks for the seat tables the writer holds while it waits on the gate: a cycle.
    // The writer began waiting first, so the server fails the writer, which runs again.
    let (locked_sender, locked) = mpsc::channel::<()>();
    let (writer_holds_sender, writer_holds) = mpsc::channel::<()>();
    let writer_holds = Mutex::new(writer_holds);
    let writer_runs = AtomicUsize::new(0);
    let other_runs = AtomicUsize::new(0);
    let seen = Mutex::new(Vec::<u32>::new());

    let (got, got_other): (Taken, Taken) = thread::scope(|scope| {
        let other_thread = scope.spawn(|| {
            other
                .write(|tx| {
                    other_runs.fetch_add(1, Ordering::SeqCst);
                    lock_gate(tx)?;
                    locked_sender.send(()).unwrap();
                    writer_holds
                        .lock()
                        .unwrap()
                        .recv_timeout(WAIT)
                        .expect("the writer holds the seat tables");
                    // The writer is waiting on the gate by now; this wait comes after it.
                    thread::sleep(Duration::from_millis(400));
                    seats.hold(tx, &[])?.take(
                        "other-run",
                        &holder("runner-other"),
                        None,
                        minute(),
                        &["ana-claude"],
                        |_| Ok::<_, NoneLeft>(0),
                    )
                })
                .expect("the other take commits")
        });
        locked
            .recv_timeout(WAIT)
            .expect("the other writer locks the gate");
        let taken = writer
            .write(|tx| {
                let run = writer_runs.fetch_add(1, Ordering::SeqCst);
                let taken: Taken = seats.hold(tx, &[])?.take(
                    "writer-run",
                    &holder("runner-writer"),
                    None,
                    minute(),
                    &["ana-claude"],
                    |room| {
                        seen.lock().unwrap().push(room.accounts[0].active);
                        Ok::<_, NoneLeft>(0)
                    },
                )?;
                if run == 0 {
                    writer_holds_sender.send(()).unwrap();
                }
                lock_gate(tx)?;
                Ok::<_, TakeError<NoneLeft>>(taken)
            })
            .expect("the writer's take commits");
        (taken, other_thread.join().unwrap())
    });

    assert_eq!(
        writer_runs.load(Ordering::SeqCst),
        2,
        "the first run was failed as contended and the write ran again"
    );
    assert_eq!(
        other_runs.load(Ordering::SeqCst),
        1,
        "the other was never failed"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        [0, 1],
        "choose ran twice: the first run saw no seat, the second the other writer's"
    );
    assert_eq!(
        (got.seat.run.as_str(), got_other.seat.run.as_str()),
        ("writer-run", "other-run")
    );
    assert_eq!(runs(&live(&writer, &seats)), ["other-run", "writer-run"]);
}
