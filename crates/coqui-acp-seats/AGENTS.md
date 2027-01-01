# `coqui-acp-seats` — API header

Header-file-style reference for the `coqui-acp-seats` crate: every public item with its signature, contract and gotchas, so the crate can be used without reading its source. It ships inside the package and is self-contained. Development documentation lives with the source at <https://github.com/Boriken-Dev/coqui-acp>.

| Feature | Adds | Default |
| --- | --- | --- |
| `sqlite` | the operations (`Seats::hold`, `Held`, `Seats::tables`, `Seats::live`, `Seats::counts`) on SQLite: coqui-db's `sqlite` (rusqlite, bundled; needs a C compiler) | no |
| `postgres` | the same on PostgreSQL: coqui-db's `postgres` (tokio-postgres, rustls with ring) | no |
| `testing` | `Held::age`, for a caller's tests: with `sqlite` or `postgres`; nothing of it is in a build without it | no |

Neither database is chosen for the caller: a program turns on the one it keeps its data in, or both, and the code is the same on each. Without either the crate has its values (`Lifetime`, `Holder`, `Room`, `Seat`, `Error`) and the schema (`Seats::new`, `Seats::schema`), and no operation. MSRV Rust 1.89. Dependencies: `coqui-db` (its `records`, which bring `guatiao`) and `guatiao` (`derive`). No `unsafe` (`#![forbid(unsafe_code)]`), no `static`, no logger, nothing printed. Version `0.0.0-alpha.0`, not published; the API may change in any release before 1.0.

Everything is at the root: `Seats`, `Held`, `Lifetime`, `Holder`, `Room`, `Occupancy`, `Seat`, `Taken`, `Error`, `TakeError`, and `Timestamp` (guatiao's, re-exported: every instant here is one).

**What it is.** A seat is one run's place on one sign-in. The rows live in the caller's own database, so every process that opens that database counts the same seats: a cap of runs per sign-in holds across processes. A pick and the seat it takes are one write, under one lock, judged on the database's clock. The crate opens no database, reads no clock of its own and decides nothing: which account a run takes is the caller's `choose` (a pool's decision, for one), handed the counts.

## The tables (`Seats::schema`)

```rust
pub struct Seats;   // Debug, Clone, Default
impl Seats {
    pub fn new() -> Seats;
    pub fn schema(&self) -> &RecordSchema;           // coqui_db::records; the schema "coqui_acp_seats", version 1
    pub fn tables(&self) -> [&dyn AnyTable; 2];      // sqlite or postgres; seat_accounts, seats: what a write holds
}
```

A record schema of its own name and version, built with `require_hold()`:

| Table | Key | Columns |
| --- | --- | --- |
| `seats` | `run` | `run`, `account`, `holder`, `project` (may be empty), `since`, `expires`, `host`, `pid`, `pid_started`; indexed by (`account`, `expires`), `holder` and `host` |
| `seat_accounts` | `account` | `account`, `last_taken` (may be empty) |

`since`, `expires` and `last_taken` are instants as coqui-db keeps them (a `TimeSpec`: whole seconds in the column, nanoseconds in `<name>_nsec`). `account` names the sign-in a run uses, never the entry or pool that leads to it: two entries over one login give the same account, so they count as one. A `seat_accounts` row is made the first time its account is taken and keeps when it was last taken after its seats are gone.

**Joining the caller's database.** The tables go beside the caller's own, in the database it already has:

- a `records::Store`: `store.attach(seats.schema())`, once after opening; one `store.write` then writes the caller's tables and the seats together;
- a plain `coqui_db::Database`: `Store::with_database(database, seats.schema())`, then the caller's SQL through `RecordTx::sql`, or the caller's transaction through `RecordTx::within(tx, &store)`.

The schema keeps its own version under its own name, so it moves on by itself whatever version the caller's schema is at. The table names `seats` and `seat_accounts` must be free in that database.

## Writing (`Seats::hold`, `Held`; `sqlite` or `postgres`)

```rust
impl Seats {
    pub fn hold<'t, 'a>(&'t self, tx: &'t mut RecordTx<'a>, also: &[&dyn AnyTable]) -> Result<Held<'t, 'a>, Error>;
}
pub struct Held<'t, 'a>;   // Debug
impl<'a> Held<'_, 'a> {
    pub fn tx(&mut self) -> &mut RecordTx<'a>;
    pub fn take<S: AsRef<str>, R>(&mut self, run: &str, holder: &Holder, project: Option<&str>, lifetime: Lifetime,
                                  candidates: &[S], choose: impl FnMut(&Room) -> Result<usize, R>) -> Result<Taken, TakeError<R>>;
    pub fn keep(&mut self, run: &str, holder: &Holder, project: Option<&str>, account: &str, lifetime: Lifetime) -> Result<Seat, Error>;
    pub fn renew<S: AsRef<str>>(&mut self, holder: &str, runs: &[S], lifetime: Lifetime) -> Result<Vec<String>, Error>;
    pub fn release<S: AsRef<str>>(&mut self, holder: &str, runs: &[S]) -> Result<u64, Error>;
    pub fn drop_dead(&mut self, host: &str, is_alive: impl FnMut(u32, i64) -> bool) -> Result<Vec<Seat>, Error>;
    pub fn forget(&mut self, account: &str) -> Result<bool, Error>;
}
```

Every write goes through `hold`, in a write transaction (`Store::write`, or a `Database::write` with `RecordTx::within`): it takes both seat tables with `RecordTx::hold`, and `also` (the caller's own tables the same transaction writes) in the same statement, so it must be the transaction's first record write. Plain SQL through `RecordTx::sql` is no record write: a transaction may read, or lock a row, with it before `hold` (a lock it takes there is held while `hold` waits, so two writers that lock in opposite orders can deadlock, and PostgreSQL fails one as contended); any other record write before it makes `hold` fail. Writers that hold what they write never deadlock, whatever accounts they ask for and in whatever order; on PostgreSQL a second writer waits for the first to commit, on SQLite the write transaction already admits one writer. `Held::tx` gives the transaction back for the caller's own work in the same write. Errors of `hold`: `Database` (a `Usage` when it is not the first record write, or in a read).

**`take`** places `run` on one of `candidates` (accounts, in the caller's order; one may appear more than once, as two members over one login do). In the one write it reads the database's clock, removes every lapsed seat and `run`'s own earlier seat (so a run that takes again gives its old seat back and never counts itself), counts the live seats of each candidate and reads when each was last taken, hands those to `choose` as a `Room`, then inserts the seat on the candidate `choose` answers (by its index), `since` now and `expires` now plus the ttl, and marks the account taken now. `choose` must be pure: under `Store::write` it runs again with the transaction when PostgreSQL fails a run as contended (a deadlock with a writer that locked something of its own first), and that second run sees the other writer's seat in its counts, so it keeps nothing between calls and acts on nothing outside. Its `Err(R)` is the caller's refusal (a pool's `NoneLeft`) and comes back as `TakeError::Refused(R)`, the transaction rolled back. Errors: `BlankRun`, `BlankHolder`, `BlankHost`, `BlankAccount` (a blank candidate), `NoCandidates`, `ChoiceOutOfRange`, `TtlOutOfRange`, `Database`, each as `TakeError::Seats`.

**`keep`** puts `run` back on `account`, whatever the count: for a run that is still going on that account after its seat lapsed (a machine that slept past the ttl, a process that stalled), since it uses the account whether counted or not. It replaces the run's seat, whoever held it, `since` now; it does not move the account's last taken. Errors: `BlankRun`, `BlankHolder`, `BlankHost`, `BlankAccount`, `TtlOutOfRange`, `Database`.

**`renew`** moves `expires` to now plus the ttl on each of `runs` that `holder` holds and that has not lapsed, and answers the runs it did not renew, in the order given: lapsed, released, dropped, taken again under another holder, or never there. A lapsed seat is not brought back: once it lapsed another `take` may have counted its place free, so the holder decides (`keep` when the run goes on, else stop it). Errors: `BlankHolder`, `TtlOutOfRange`, `Database`.

**`release`** removes the seats of `runs` that `holder` holds, lapsed or not, and answers how many. Errors: `BlankHolder`, `Database`.

**`drop_dead`** removes the seats of `host`'s processes that `is_alive(pid, pid_started)` says are gone, and answers them; seats of every other host are never read. `is_alive` is asked once per process in the call; it is the caller's (the crate looks at no process) and must check the start time as well as the id, so a process that later took a dead one's id counts as dead. It runs inside the write: keep it quick, and, like `choose`, it may run again. Errors: `BlankHost`, `Database`.

**`forget`** removes what is kept of `account`: its `seat_accounts` row (when it was last taken) and any lapsed seats still on it, and answers whether there was a row. For an account the caller no longer offers. It is refused with `AccountInUse` while the account has a live seat, and removes nothing then; release or let the seats lapse first. A later `take` of the account makes its row anew, with no last-taken before it. Errors: `BlankAccount`, `AccountInUse`, `Database`.

## Seeing a seat lapse in a test (`Held::age`; `testing` with `sqlite` or `postgres`)

```rust
impl<'a> Held<'_, 'a> {
    pub fn age<S: AsRef<str>>(&mut self, runs: &[S], by: Duration) -> Result<u64, Error>;
}
```

Moves `since` and `expires` of each of `runs`' seats back by `by`, in the database, and answers how many seats it moved (a run with no seat counts none). A seat taken with a ttl of a minute and aged by 61 s has lapsed: `take`, `live`, `counts`, `renew` and `forget` all see it so, with no wait. The clock stays the database's: the function reads none of the caller's, so a lapse the test sees is the one a real wait would give. Like every write it goes through `hold`. Errors: `TtlOutOfRange` (an instant would fall before the first the database keeps), `Database`. For tests only: a program that turns `testing` on in its own build has a call that shortens seats.

## Reading (`Seats::live`, `Seats::counts`; `sqlite` or `postgres`)

```rust
impl Seats {
    pub fn live(&self, tx: &mut RecordTx<'_>) -> Result<Vec<Seat>, Error>;
    pub fn counts<S: AsRef<str>>(&self, tx: &mut RecordTx<'_>, accounts: &[S]) -> Result<Room, Error>;
}
```

Both work in a read (`Store::read`) or a write, and change nothing. `live` answers every seat that has not lapsed by the database's clock, by account then `since` then run. `counts` answers the `Room` `take` would hand `choose` for `accounts` now, without removing anything: what a listing of the accounts shows. Errors: `Database` (and `BlankAccount` for `counts`).

## Values

```rust
pub struct Lifetime;   // Debug, Clone, Copy, PartialEq, Eq
impl Lifetime {
    pub fn new(ttl: Duration, renew: Duration) -> Result<Lifetime, Error>;   // ZeroTtl; RenewalNotShorter when renew >= ttl
    pub fn ttl(&self) -> Duration;     // how long a seat lasts unless renewed
    pub fn renew(&self) -> Duration;   // how often its holder renews it
}

#[non_exhaustive] pub struct Holder { pub id: String, pub host: String, pub pid: u32, pub pid_started: i64 }   // Debug, Clone, PartialEq, Eq
Holder::new(id: impl Into<String>, host: impl Into<String>, pid: u32, pid_started: i64) -> Holder;

#[non_exhaustive] pub struct Room { pub now: Timestamp, pub accounts: Vec<Occupancy> }                         // Debug, Clone, PartialEq
#[non_exhaustive] pub struct Occupancy { pub account: String, pub active: u32, pub last_taken: Option<Timestamp> }   // Debug, Clone, PartialEq
#[non_exhaustive] pub struct Seat { pub run: String, pub account: String, pub holder: String, pub project: Option<String>,
                                    pub since: Timestamp, pub expires: Timestamp, pub host: String, pub pid: u32, pub pid_started: i64 }   // Debug, Clone, PartialEq; guatiao ToValue, FromValue, Schema
#[non_exhaustive] pub struct Taken { pub index: usize, pub seat: Seat }                                          // Debug, Clone, PartialEq
```

- `Lifetime` is checked once: a ttl of zero is no seat at all, and a renewal not shorter than the ttl lets a seat lapse before its holder renews it. Neither has a default; a caller that renews every 20 s with a ttl of 60 s survives two missed renewals.
- `Holder` is the process that answers for its runs: `id` its name in the `holder` column (one process, one id; a host serving several runs holds them all), `host` a stable id of the machine (the same after a restart, different on every machine sharing the database), `pid` and `pid_started` the process and when it started in the system's own count, so `drop_dead` can tell a process from a later one with the same id. Only `id` is matched by `renew` and `release`.
- `Room::now` is the database's clock, one instant for the whole write; `accounts` has one `Occupancy` per candidate in the candidates' order: `active` the live seats on that account (the asking run's own already removed), `last_taken` when it was last taken. An account given twice shows the same `active` and `last_taken` at both places, and a seat taken at either counts once. A pool's `Standing` is `Standing::new().active(o.active)` and, when there is one, `.last_used(t.seconds())`; its `Ask` is `Ask::new(room.now.seconds())`.
- `project` is stored as given and answered by `live`; it never appears in an error. It may be what only its caller reads (a name of its own, a digest, nothing).
- `Seat::pid` and `pid_started` are the holder's when the seat was taken or kept.

## Example: a pool's decision as `choose`

`Room` implements `coqui_acp_pool::Occupancy<T>` for any member payload. Pass it to `Switchboard::occupancy`.
Member ids default to account ids. When they differ, use `room.with_member_ids(ids)` with one id per candidate in the order
supplied to `counts` or `take`. The room answers its snapshot as read, so use `take` when the asking run must be excluded.
Unknown ids have zero live seats and no last-use time.

```rust
use core::time::Duration;

use coqui_acp_pool::{Ask, Member, Memory, Pool, Standing, decide};
use coqui_acp_seats::{Holder, Lifetime, Seats};
use coqui_db::records::Store;
use coqui_db::{Location, Settings};

let seats = Seats::new();
let store = Store::open(Location::memory(), seats.schema(), Settings::default())?;   // or attach it to yours
let pool = Pool::new("executor")
    .member(Member::new("first", "ana-claude").max_concurrent(1))
    .member(Member::new("second", "ana-codex").max_concurrent(1));
let accounts: Vec<&str> = pool.members.iter().map(|member| member.payload).collect();
let lifetime = Lifetime::new(Duration::from_secs(60), Duration::from_secs(20))?;
let holder = Holder::new("runner-7", "machine-id", 4242, 133_000_000);

let taken = store.write(|tx| {
    seats.hold(tx, &[])?.take("run-7", &holder, None, lifetime, &accounts, |room| {
        let standings: Vec<Standing> = room.accounts.iter().map(|o| {
            let standing = Standing::new().active(o.active);
            match o.last_taken { Some(at) => standing.last_used(at.seconds()), None => standing }
        }).collect();
        decide(&pool, &mut Memory::new(), &standings, &Ask::new(room.now.seconds())).map(|chosen| chosen.index)
    })
})?;
assert_eq!(taken.seat.account, "ana-claude");
```

A second run asking the same pool while `run-7` holds its seat gets `ana-codex`; a third gets `TakeError::Refused(NoneLeft)` naming both members `AtCapacity`.

## What a caller must do

- **Open one SQLite file from one account of the machine.** On Unix the file a store makes is its owner's alone (mode `0600`; `coqui_db::Settings::owner_only`, on by default), so processes of another user that share the seats need that setting off, or PostgreSQL. A file that is there keeps its permissions.
- **Renew** every `lifetime.renew()`, from a timer of its own, all its runs in one `renew`. A run `renew` answers is no longer counted.
- **Keep after a sleep.** When `renew` answers a run that is still going (the machine slept, the process stalled past the ttl), `keep` it on the account it really uses, over the cap if it must; otherwise stop the run. Never `take` for it again: that would pick by the counts and may move it.
- **Drop the dead** before a `take`, on each machine: `drop_dead(host, is_alive)` so a crashed holder's seats go at once instead of after the ttl. A dead holder on another machine is seen only by a caller there, or by its seats lapsing.
- **Release** a run's seat when it ends.
- Give the same `host` across restarts, and a `Holder::id` that no other live process uses.

## Errors

```rust
#[non_exhaustive] pub enum Error {
    ZeroTtl, RenewalNotShorter { renew: Duration, ttl: Duration }, TtlOutOfRange,
    BlankRun, BlankHolder, BlankHost, BlankAccount, NoCandidates, ChoiceOutOfRange { chosen: usize, candidates: usize },
    AccountInUse,
    Database(coqui_db::Error),
}   // Display, std::error::Error (source: the database's), From<coqui_db::Error>
#[non_exhaustive] pub enum TakeError<R> { Refused(R), Seats(Error) }   // Display, Error when R is; From<Error>, From<coqui_db::Error>
```

| Variant | Display |
| --- | --- |
| `ZeroTtl` | a seat's ttl is zero, so it would lapse as it is taken |
| `RenewalNotShorter` | a renewal every {renew:?} is not shorter than the ttl of {ttl:?}, so a seat would lapse before it is renewed |
| `TtlOutOfRange` | a seat's ttl reaches past the instants the database keeps (the year 9999) |
| `BlankRun` / `BlankHolder` / `BlankHost` / `BlankAccount` | a seat's run / holder / host / account is blank |
| `AccountInUse` | the account has a live seat, so what it keeps is not forgotten |
| `NoCandidates` | take was given no account to choose from |
| `ChoiceOutOfRange` | the choice answered candidate {chosen}, and there are {candidates} |
| `Database` | the seats' database: {its error} |

No message quotes a run, holder, host, account or project. `Database` keeps coqui-db's error whole (`kind()` says `Usage`, `TimedOut`, `Contended`, …). `TakeError::Refused` displays the refusal as `R` displays it.

## Environment variables

The crate reads none. Its tests read `COQUI_SQL_TEST_POSTGRES_URL`, a PostgreSQL server the tests make a schema of their own on and drop; without it the PostgreSQL tests are ignored, and run with `--ignored` they fail saying it is not set.

## Gotchas

- Two machines sharing one sign-in through databases of their own do not see each other's seats: the count is per database.
- Every instant is the database's (`RecordTx::now`, one per transaction, read after the hold); a caller's clock never enters, so a clock moved on one machine moves no seat. Two processes on one database agree because they read one clock.
- A lapsed seat stays in the table until a `take` removes it, and counts nowhere meanwhile; `live` and `counts` leave it out.
- `choose` and `is_alive` may run more than once per write (PostgreSQL contention under `Store::write`); `RecordTx::within` never runs them again, and its caller sees `Contended` itself.
- `hold` holds both tables for the whole write: every seat writer on one database waits for the one before. A write is a few statements; keep the caller's own work in it short.
- coqui-db's files backend (`files:` locations, which run no SQL) is not supported yet: only SQLite and PostgreSQL. Keep the seats' tables in a SQLite or PostgreSQL database.
