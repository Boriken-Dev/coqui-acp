//! The writes: each inside a transaction that holds both seat tables before it reads.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use coqui_db::Value;
use coqui_db::records::{AnyTable, Expr, Filter, Order, RecordTx};
use guatiao::Timestamp;

use crate::error::{Error, TakeError};
use crate::tables::Seats;
use crate::values::{Holder, Lifetime, Room, Seat, Taken, Taking};

/// A write transaction holding both seat tables: the only way to change a seat.
pub struct Held<'t, 'a> {
    seats: &'t Seats,
    tx: &'t mut RecordTx<'a>,
}

impl fmt::Debug for Held<'_, '_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Held").finish_non_exhaustive()
    }
}

impl Seats {
    /// Holds both seat tables, and `also` (the caller's own tables this transaction writes), in one statement: the
    /// transaction's first record write.
    ///
    /// # Errors
    ///
    /// [`Error::Database`]: `Usage` in a read, or after another record write in the transaction.
    pub fn hold<'t, 'a>(
        &'t self,
        tx: &'t mut RecordTx<'a>,
        also: &[&dyn AnyTable],
    ) -> Result<Held<'t, 'a>, Error> {
        let mut tables: Vec<&dyn AnyTable> = self.tables().to_vec();
        tables.extend_from_slice(also);
        tx.hold(&tables)?;
        Ok(Held { seats: self, tx })
    }
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

fn check_holder(holder: &Holder) -> Result<(), Error> {
    if blank(&holder.id) {
        return Err(Error::BlankHolder);
    }
    if blank(&holder.host) {
        return Err(Error::BlankHost);
    }
    Ok(())
}

impl<'a> Held<'_, 'a> {
    /// The transaction, for the caller's own work in the same write.
    pub fn tx(&mut self) -> &mut RecordTx<'a> {
        self.tx
    }

    /// Places `run` on the candidate `choose` picks from the [`Room`] of `candidates`, in this one write.
    ///
    /// Lapsed seats and `run`'s own earlier seat are removed first, so the counts leave the run out. `choose` may run again
    /// with the transaction (PostgreSQL contention under `Store::write`): it must keep nothing and act on nothing outside.
    ///
    /// # Errors
    ///
    /// [`TakeError::Refused`] with what `choose` refused; [`TakeError::Seats`] with [`Error::BlankRun`],
    /// [`Error::BlankHolder`], [`Error::BlankHost`], [`Error::BlankAccount`], [`Error::NoCandidates`],
    /// [`Error::ChoiceOutOfRange`], [`Error::TtlOutOfRange`] or [`Error::Database`].
    pub fn take<S: AsRef<str>, R>(
        &mut self,
        run: &str,
        holder: &Holder,
        project: Option<&str>,
        lifetime: Lifetime,
        candidates: &[S],
        mut choose: impl FnMut(&Room) -> Result<usize, R>,
    ) -> Result<Taken, TakeError<R>> {
        if blank(run) {
            return Err(Error::BlankRun.into());
        }
        check_holder(holder)?;
        if candidates.is_empty() {
            return Err(Error::NoCandidates.into());
        }
        if candidates.iter().any(|account| blank(account.as_ref())) {
            return Err(Error::BlankAccount.into());
        }
        let now = self.tx.now()?;
        let expires = lifetime.after(now)?;
        let seats = &self.seats.seats;
        self.tx.delete(seats, &[Value::from(run)])?;
        self.tx
            .delete_where(seats, &Filter::lt("expires", Value::from(now)))?;
        let room = self.seats.room(self.tx, candidates, now)?;
        let index = choose(&room).map_err(TakeError::Refused)?;
        let Some(chosen) = room.accounts.get(index) else {
            return Err(Error::ChoiceOutOfRange {
                chosen: index,
                candidates: room.accounts.len(),
            }
            .into());
        };
        let account = chosen.account.clone();
        let seat = self.place(run, holder, project, &account, now, expires)?;
        self.tx.put(
            &self.seats.accounts,
            &Taking {
                account,
                last_taken: Some(now),
            },
        )?;
        Ok(Taken { index, seat })
    }

    /// Writes `run`'s seat on `account`, in place of any it had.
    fn place(
        &mut self,
        run: &str,
        holder: &Holder,
        project: Option<&str>,
        account: &str,
        since: Timestamp,
        expires: Timestamp,
    ) -> Result<Seat, Error> {
        let seat = Seat {
            run: run.into(),
            account: account.into(),
            holder: holder.id.clone(),
            project: project.map(Into::into),
            since,
            expires,
            host: holder.host.clone(),
            pid: holder.pid,
            pid_started: holder.pid_started,
        };
        self.tx.put(&self.seats.seats, &seat)?;
        Ok(seat)
    }

    /// Puts `run` back on `account` whatever the count, in place of any seat it had, whoever held it.
    ///
    /// # Errors
    ///
    /// [`Error::BlankRun`], [`Error::BlankHolder`], [`Error::BlankHost`], [`Error::BlankAccount`],
    /// [`Error::TtlOutOfRange`], [`Error::Database`].
    pub fn keep(
        &mut self,
        run: &str,
        holder: &Holder,
        project: Option<&str>,
        account: &str,
        lifetime: Lifetime,
    ) -> Result<Seat, Error> {
        if blank(run) {
            return Err(Error::BlankRun);
        }
        check_holder(holder)?;
        if blank(account) {
            return Err(Error::BlankAccount);
        }
        let now = self.tx.now()?;
        let expires = lifetime.after(now)?;
        self.place(run, holder, project, account, now, expires)
    }

    /// Moves the lapse of each of `runs` that `holder` holds and that has not lapsed to the ttl from now; answers the others,
    /// in the order given.
    ///
    /// # Errors
    ///
    /// [`Error::BlankHolder`], [`Error::TtlOutOfRange`], [`Error::Database`].
    pub fn renew<S: AsRef<str>>(
        &mut self,
        holder: &str,
        runs: &[S],
        lifetime: Lifetime,
    ) -> Result<Vec<String>, Error> {
        if blank(holder) {
            return Err(Error::BlankHolder);
        }
        if runs.is_empty() {
            return Ok(Vec::new());
        }
        let now = self.tx.now()?;
        let expires = lifetime.after(now)?;
        let held = Filter::eq("holder", holder)
            .and(Filter::in_list("run", runs.iter().map(AsRef::as_ref)))
            .and(Filter::ge("expires", Value::from(now)));
        self.tx.update_where(
            &self.seats.seats,
            &held,
            &[("expires", Expr::value(Value::from(expires)))],
        )?;
        let renewed: BTreeSet<String> = self
            .tx
            .find(&self.seats.seats, &held, &Order::by_key(), usize::MAX)?
            .into_iter()
            .map(|stored| stored.row.run)
            .collect();
        Ok(runs
            .iter()
            .map(AsRef::as_ref)
            .filter(|run| !renewed.contains(*run))
            .map(Into::into)
            .collect())
    }

    /// Removes the seats of `runs` that `holder` holds, lapsed or not; answers how many.
    ///
    /// # Errors
    ///
    /// [`Error::BlankHolder`], [`Error::Database`].
    pub fn release<S: AsRef<str>>(&mut self, holder: &str, runs: &[S]) -> Result<u64, Error> {
        if blank(holder) {
            return Err(Error::BlankHolder);
        }
        if runs.is_empty() {
            return Ok(0);
        }
        let mine = Filter::eq("holder", holder)
            .and(Filter::in_list("run", runs.iter().map(AsRef::as_ref)));
        Ok(self.tx.delete_where(&self.seats.seats, &mine)?)
    }

    /// Removes what is kept of `account`, its last-taken row and any lapsed seats; answers whether there was a row. A later
    /// [`take`](Self::take) makes it anew.
    ///
    /// # Errors
    ///
    /// [`Error::BlankAccount`]; [`Error::AccountInUse`] while the account has a live seat, nothing removed;
    /// [`Error::Database`].
    pub fn forget(&mut self, account: &str) -> Result<bool, Error> {
        if blank(account) {
            return Err(Error::BlankAccount);
        }
        let now = self.tx.now()?;
        let seats = &self.seats.seats;
        let on_it = Filter::eq("account", account);
        let live = on_it.clone().and(Filter::ge("expires", Value::from(now)));
        if !self.tx.find(seats, &live, &Order::by_key(), 1)?.is_empty() {
            return Err(Error::AccountInUse);
        }
        // What is left on it has lapsed.
        self.tx.delete_where(seats, &on_it)?;
        Ok(self
            .tx
            .delete(&self.seats.accounts, &[Value::from(account)])?)
    }

    /// Removes the seats of `host`'s processes that `is_alive(pid, pid_started)` says are gone; answers them. Seats of other
    /// hosts are never read. `is_alive` is asked once per process, and may run again with the transaction.
    ///
    /// # Errors
    ///
    /// [`Error::BlankHost`], [`Error::Database`].
    pub fn drop_dead(
        &mut self,
        host: &str,
        mut is_alive: impl FnMut(u32, i64) -> bool,
    ) -> Result<Vec<Seat>, Error> {
        if blank(host) {
            return Err(Error::BlankHost);
        }
        let here = self.tx.find(
            &self.seats.seats,
            &Filter::eq("host", host),
            &Order::by_key(),
            usize::MAX,
        )?;
        let mut alive = BTreeMap::<(u32, i64), bool>::new();
        let mut dead = Vec::new();
        for stored in here {
            let process = (stored.row.pid, stored.row.pid_started);
            if !*alive
                .entry(process)
                .or_insert_with(|| is_alive(process.0, process.1))
            {
                dead.push(stored.row);
            }
        }
        if !dead.is_empty() {
            let runs = dead.iter().map(|seat| seat.run.as_str());
            self.tx
                .delete_where(&self.seats.seats, &Filter::in_list("run", runs))?;
        }
        Ok(dead)
    }

    /// Moves `since` and `expires` of each of `runs`' seats back by `by`, in the database, so a test sees a seat lapse
    /// without waiting; answers how many seats it moved. The clock stays the database's: nothing is read from the
    /// caller's.
    ///
    /// # Errors
    ///
    /// [`Error::TtlOutOfRange`] when an instant would fall before the first the database keeps; [`Error::Database`].
    #[cfg(feature = "testing")]
    pub fn age<S: AsRef<str>>(
        &mut self,
        runs: &[S],
        by: core::time::Duration,
    ) -> Result<u64, Error> {
        const NANOS: u32 = 1_000_000_000;
        let back = |at: Timestamp| -> Result<Timestamp, Error> {
            let whole = i64::try_from(by.as_secs()).map_err(|_| Error::TtlOutOfRange)?;
            let (nanos, borrow) = match at.nanoseconds().checked_sub(by.subsec_nanos()) {
                Some(nanos) => (nanos, 0),
                None => (at.nanoseconds() + NANOS - by.subsec_nanos(), 1),
            };
            let seconds = at
                .seconds()
                .checked_sub(whole)
                .and_then(|seconds| seconds.checked_sub(borrow))
                .ok_or(Error::TtlOutOfRange)?;
            Timestamp::from_unix(seconds, nanos).map_err(|_| Error::TtlOutOfRange)
        };
        let found = self.tx.find(
            &self.seats.seats,
            &Filter::in_list("run", runs.iter().map(AsRef::as_ref)),
            &Order::by_key(),
            usize::MAX,
        )?;
        let mut moved = 0;
        for stored in found {
            let mut seat = stored.row;
            seat.since = back(seat.since)?;
            seat.expires = back(seat.expires)?;
            self.tx.put(&self.seats.seats, &seat)?;
            moved += 1;
        }
        Ok(moved)
    }
}
