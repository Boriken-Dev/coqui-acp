//! What a transaction may do before `hold`: plain SQL, never another record write.
#![cfg(any(feature = "sqlite", feature = "postgres"))]

mod support;

use coqui_acp_pool::NoneLeft;
use coqui_acp_seats::{Error, Seats, TakeError};
use coqui_db::records::{Filter, RecordSchema, Store, Table};
use coqui_db::{ErrorKind, Settings, Value};
use guatiao::{FromValue, Schema, ToValue};
use support::{holder, live, minute, open, pool, runs, take};

/// A table of the caller's own, beside the seats'.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
struct Note {
    id: String,
}

fn callers(fixture: &support::Fixture, seats: &Seats, notes: &Table<Note>) -> Store {
    let schema = RecordSchema::builder("caller_notes", 1)
        .table(notes)
        .build()
        .expect("a well formed schema");
    let mut store = Store::open(fixture.location.clone(), &schema, Settings::default())
        .expect("the caller's store opens");
    store.attach(seats.schema()).expect("the seats attach");
    store
}

on_each_database!(
    sql_may_read_and_lock_a_row_before_hold_and_hold_still_works,
    |fixture| {
        let seats = Seats::new();
        let (first, other) = (open(&fixture, &seats), open(&fixture, &seats));
        let pool = pool(&["ana-claude"], None);
        take(&first, &seats, "a", &holder("runner-a"), minute(), &pool).unwrap();

        let taken = other
            .write(|tx| {
                // A read, then a lock on the row a write is about to meet, both in plain SQL.
                let seen = tx.sql(|plain| plain.query("SELECT run FROM seats", &[]))?;
                assert_eq!(seen.len(), 1);
                let locked = tx.sql(|plain| {
                    plain.execute(
                        "UPDATE seats SET host = host WHERE run = $1",
                        &[Value::from("a")],
                    )
                })?;
                assert_eq!(locked, 1, "the row is there to lock");
                let mut held = seats.hold(tx, &[])?;
                held.take(
                    "b",
                    &holder("runner-b"),
                    None,
                    minute(),
                    &["ana-claude"],
                    |room| {
                        assert_eq!(room.accounts[0].active, 1, "a's seat counts");
                        Ok::<_, NoneLeft>(0)
                    },
                )
            })
            .unwrap();
        assert_eq!(taken.seat.run, "b");
        assert_eq!(runs(&live(&first, &seats)), ["a", "b"]);
    }
);

on_each_database!(hold_is_refused_after_another_record_write, |fixture| {
    let seats = Seats::new();
    let notes = Table::new::<Note>("notes").key(&["id"]);
    let store = callers(&fixture, &seats, &notes);

    // Plain SQL first does not stand in for the hold's place: the caller's own record write does.
    let refused = store.write(|tx| {
        tx.sql(|plain| plain.query("SELECT run FROM seats", &[]))?;
        tx.put(&notes, &Note { id: "n".into() })?;
        seats.hold(tx, &[]).map(|_| ())
    });
    assert!(
        matches!(&refused, Err(Error::Database(error)) if error.kind() == ErrorKind::Usage),
        "{refused:?}"
    );
    let stored = store
        .read::<_, coqui_db::Error>(|tx| tx.count(&notes, &Filter::all()))
        .unwrap();
    assert_eq!(stored, 0, "the refused write is rolled back");

    // Held first, with the caller's table beside it, the same write is fine.
    store
        .write(|tx| {
            let mut held = seats.hold(tx, &[&notes])?;
            held.tx().put(&notes, &Note { id: "n".into() })?;
            held.take(
                "a",
                &holder("runner-a"),
                None,
                minute(),
                &["ana-claude"],
                |_| Ok::<_, NoneLeft>(0),
            )
        })
        .map_err(|error: TakeError<NoneLeft>| error)
        .unwrap();
    assert_eq!(runs(&live(&store, &seats)), ["a"]);
});
