# coqui-acp-seats

[![Version](https://img.shields.io/crates/v/coqui-acp-seats.svg)](https://crates.io/crates/coqui-acp-seats)
[![Rust version](https://img.shields.io/crates/msrv/coqui-acp-seats.svg)](https://crates.io/crates/coqui-acp-seats)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/coqui-acp/blob/main/LICENSE)
[![Docs](https://img.shields.io/docsrs/coqui-acp-seats)](https://docs.rs/coqui-acp-seats)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/coqui-acp/test.yml)](https://github.com/Boriken-Dev/coqui-acp/actions/workflows/test.yml)

**The count of runs on each sign-in, shared by every process of one database.** A seat is one run's place on one account; the
seats live in two tables of the caller's own SQLite or PostgreSQL database, through coqui-db's records, so a cap of runs per account
holds across processes. A pick and the seat it takes are one write under one lock, judged on the database's clock; which account is
picked is the caller's choice (a `coqui-acp-pool` decision, for one), handed the counts.

## Features

- `Seats::schema`: the tables `seats` and `seat_accounts`, a record schema of its own that joins the caller's store (`Store::attach`).
- `Held::take`: removes lapsed seats and the run's own earlier one, counts each candidate account's live seats and last use, asks the
  caller's `choose`, and records the seat, all in one write.
- `Held::renew` answers the runs no longer held; `Held::keep` puts a run back on the account it really uses after a sleep, over the cap
  if it must; `Held::release`; `Held::drop_dead` removes the seats of one machine's dead processes (an id used again counts as dead).
- `Seats::live` and `Seats::counts`: what is held now, read without changing anything.
- Every refusal is a typed `Error` with its own words; no message quotes a run, account or project.

## Installation

Not published: `publish = false` until a release is chosen. Turn on the database the program keeps its data in; neither is chosen for it.

| Feature | Adds | Default |
| --- | --- | --- |
| `sqlite` | the operations on SQLite (coqui-db's `sqlite`: rusqlite, bundled, needs a C compiler) | no |
| `postgres` | the operations on PostgreSQL (coqui-db's `postgres`) | no |

## Quick start

```rust
# #[cfg(feature = "sqlite")]
# fn main() -> Result<(), Box<dyn core::error::Error>> {
use core::time::Duration;

use coqui_acp_pool::{Ask, Member, Memory, Pool, Standing, decide};
use coqui_acp_seats::{Holder, Lifetime, Seats};
use coqui_db::records::Store;
use coqui_db::{Location, Settings};

let seats = Seats::new();
let store = Store::open(Location::memory(), seats.schema(), Settings::default())?;
let pool = Pool::new("executor")
    .member(Member::new("first", "ana-claude").max_concurrent(1))
    .member(Member::new("second", "ana-codex").max_concurrent(1));
let accounts: Vec<&str> = pool.members.iter().map(|member| member.payload).collect();
let lifetime = Lifetime::new(Duration::from_secs(60), Duration::from_secs(20))?;
let holder = Holder::new("runner-7", "machine-id", 4242, 133_000_000);

let taken = store.write(|tx| {
    seats.hold(tx, &[])?.take("run-7", &holder, None, lifetime, &accounts, |room| {
        let standings: Vec<Standing> = room
            .accounts
            .iter()
            .map(|o| {
                let standing = Standing::new().active(o.active);
                match o.last_taken {
                    Some(at) => standing.last_used(at.seconds()),
                    None => standing,
                }
            })
            .collect();
        decide(&pool, &mut Memory::new(), &standings, &Ask::new(room.now.seconds()))
            .map(|chosen| chosen.index)
    })
})?;
assert_eq!(taken.seat.account, "ana-claude");

// The runner renews from a timer, and keeps what is no longer held when it is still running.
let lost = store.write(|tx| seats.hold(tx, &[])?.renew("runner-7", &["run-7"], lifetime))?;
assert!(lost.is_empty());
store.write(|tx| seats.hold(tx, &[])?.release("runner-7", &["run-7"]))?;
# Ok(())
# }
# #[cfg(not(feature = "sqlite"))]
# fn main() {}
```

## API overview

| Item | Purpose |
| --- | --- |
| `Seats` | the tables and their schema; `hold` begins a write, `live` and `counts` read |
| `Held` | a write holding the seat tables: `take`, `keep`, `renew`, `release`, `drop_dead` |
| `Lifetime` | a seat's ttl and its renewal, checked together |
| `Holder` | the process answering for its runs: id, machine, process id and start |
| `Room`, `Occupancy` | what `choose` is handed: the database's time, and each account's live seats and last use |
| `Seat`, `Taken` | a seat as stored, and the one a `take` made with the candidate it went to |
| `Error`, `TakeError` | the refusals, and a take's own refusal or one of them |

The shipped `AGENTS.md` is the full reference: each function with its errors, how the tables join a caller's schema, and what a caller
must do (renew, keep after a sleep, drop the dead, release).

## Development

```sh
cargo fmt --all --check
cargo clippy -p coqui-acp-seats --all-targets --features sqlite,postgres -- -D warnings
cargo test -p coqui-acp-seats --features sqlite,postgres
COQUI_SQL_TEST_POSTGRES_URL=postgres://postgres@127.0.0.1:5432/postgres?sslmode=disable \
  cargo test -p coqui-acp-seats --features sqlite,postgres -- --ignored
RUSTDOCFLAGS="-D warnings" cargo doc -p coqui-acp-seats --no-deps --all-features
```

## License

MPL-2.0; see [LICENSE](https://github.com/Boriken-Dev/coqui-acp/blob/main/LICENSE).
