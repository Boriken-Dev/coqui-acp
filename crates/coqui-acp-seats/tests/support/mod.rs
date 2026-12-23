//! What the test binaries share: a database on each kind, opened twice, and a pool's decision as `choose`.
#![allow(dead_code, reason = "each test binary uses some of these")]
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "the environment and temporary folders are std's"
)]

use core::time::Duration;

use coqui_acp_pool::{Ask, Member, Memory, NoneLeft, Pool, Standing, decide};
use coqui_acp_seats::{Holder, Lifetime, Room, Seat, Seats, TakeError, Taken};
use coqui_db::records::Store;
use coqui_db::{Location, Settings};

/// The variable naming a PostgreSQL server the tests may make schemas on, as coqui-db's own tests read it.
pub const POSTGRES_URL: &str = "COQUI_SQL_TEST_POSTGRES_URL";

/// A database's location, and what keeps it: a folder for SQLite, a schema for PostgreSQL.
pub struct Fixture {
    pub location: Location,
    _guard: Guard,
}

enum Guard {
    Folder(tempfile::TempDir),
    #[cfg(feature = "postgres")]
    Schema(coqui_db::testing::TestSchema),
}

/// A SQLite file in a folder of its own.
pub fn sqlite() -> Fixture {
    let folder = tempfile::tempdir().expect("a temporary folder");
    let location = Location::file(&folder.path().join("seats.sqlite3"));
    Fixture {
        location,
        _guard: Guard::Folder(folder),
    }
}

/// A schema of its own on the server `COQUI_SQL_TEST_POSTGRES_URL` names; run without it, a failure, never a pass.
#[cfg(feature = "postgres")]
pub fn postgres() -> Fixture {
    let server = match std::env::var(POSTGRES_URL) {
        Ok(url) if !url.is_empty() => url,
        _ => panic!(
            "{POSTGRES_URL} is not set: name a PostgreSQL server the tests may make schemas on"
        ),
    };
    let schema =
        coqui_db::testing::TestSchema::create(&server).expect("a schema on the test server");
    Fixture {
        location: schema.location(),
        _guard: Guard::Schema(schema),
    }
}

/// Runs `$body` with `$fixture` bound to a fresh database, once on SQLite and once on PostgreSQL, the second ignored unless
/// asked for, since it needs a server.
#[macro_export]
macro_rules! on_each_database {
    ($name:ident, |$fixture:ident| $body:block) => {
        mod $name {
            #[allow(unused_imports)]
            use super::*;

            #[cfg(feature = "sqlite")]
            #[test]
            fn on_sqlite() {
                let $fixture = $crate::support::sqlite();
                $body
            }

            #[cfg(feature = "postgres")]
            #[test]
            #[ignore = "needs COQUI_SQL_TEST_POSTGRES_URL, a PostgreSQL server the tests may make schemas on"]
            fn on_postgres() {
                let $fixture = $crate::support::postgres();
                $body
            }
        }
    };
}

/// A store on `fixture` with the seats' tables: a connection of its own each time.
pub fn open(fixture: &Fixture, seats: &Seats) -> Store {
    Store::open(
        fixture.location.clone(),
        seats.schema(),
        Settings::default(),
    )
    .expect("the store opens")
}

pub const HOST: &str = "host-a";

/// A holder on `HOST`.
pub fn holder(id: &str) -> Holder {
    Holder::new(id, HOST, 4242, 1_000)
}

/// A minute, renewed every 20 s.
pub fn minute() -> Lifetime {
    Lifetime::new(Duration::from_secs(60), Duration::from_secs(20)).unwrap()
}

/// Makes `runs`' seats lapse now, without a wait: the database moves them past their ttl of a minute.
pub fn lapse(store: &Store, seats: &Seats, runs: &[&str]) {
    let moved = store
        .write(|tx| seats.hold(tx, &[])?.age(runs, Duration::from_secs(61)))
        .unwrap();
    assert_eq!(moved, runs.len() as u64, "every run had a seat to age");
}

/// A pool of one member on each account, each with a cap of `cap` runs when given.
pub fn pool(accounts: &[&'static str], cap: Option<u32>) -> Pool<&'static str> {
    accounts
        .iter()
        .fold(Pool::new("executor"), |pool, account| {
            let member = Member::new(*account, *account);
            pool.member(match cap {
                Some(cap) => member.max_concurrent(cap),
                None => member,
            })
        })
}

/// The pool's decision over what the seats say.
pub fn decision(pool: &Pool<&'static str>, room: &Room) -> Result<usize, NoneLeft> {
    let standings: Vec<Standing> = room
        .accounts
        .iter()
        .map(|occupancy| {
            let standing = Standing::new().active(occupancy.active);
            match occupancy.last_taken {
                Some(at) => standing.last_used(at.seconds()),
                None => standing,
            }
        })
        .collect();
    decide(
        pool,
        &mut Memory::new(),
        &standings,
        &Ask::new(room.now.seconds()),
    )
    .map(|chosen| chosen.index)
}

/// `run` takes a seat among the pool's accounts, the pool deciding.
pub fn take(
    store: &Store,
    seats: &Seats,
    run: &str,
    holder: &Holder,
    lifetime: coqui_acp_seats::Lifetime,
    pool: &Pool<&'static str>,
) -> Result<Taken, TakeError<NoneLeft>> {
    let accounts: Vec<&str> = pool.members.iter().map(|member| member.payload).collect();
    store.write(|tx| {
        seats
            .hold(tx, &[])?
            .take(run, holder, None, lifetime, &accounts, |room| {
                decision(pool, room)
            })
    })
}

/// Every live seat.
pub fn live(store: &Store, seats: &Seats) -> Vec<Seat> {
    store.read(|tx| seats.live(tx)).unwrap()
}

/// The runs of `seats`, in their order.
pub fn runs(seats: &[Seat]) -> Vec<&str> {
    seats.iter().map(|seat| seat.run.as_str()).collect()
}
