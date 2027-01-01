//! The two tables, their schema, and the reads.

use coqui_db::records::{RecordSchema, Table};

use crate::values::{Seat, Taking};

/// The schema's name in the caller's database, and its version.
const SCHEMA: &str = "coqui_acp_seats";
const VERSION: i64 = 1;

/// The tables `seats` and `seat_accounts`, and the record schema that makes them.
#[derive(Debug, Clone)]
#[cfg_attr(
    not(any(feature = "sqlite", feature = "postgres")),
    expect(dead_code, reason = "only the operations read the tables")
)]
pub struct Seats {
    pub(crate) seats: Table<Seat>,
    pub(crate) accounts: Table<Taking>,
    schema: RecordSchema,
}

impl Default for Seats {
    fn default() -> Self {
        Self::new()
    }
}

impl Seats {
    /// The tables as declared, and their schema: `coqui_acp_seats`, version 1.
    #[must_use]
    pub fn new() -> Self {
        let seats = Table::new::<Seat>("seats")
            .key(&["run"])
            .index(&["account", "expires"])
            .index(&["holder"])
            .index(&["host"]);
        let accounts = Table::new::<Taking>("seat_accounts").key(&["account"]);
        // Every write must hold both tables before it reads what it decides on.
        let schema = RecordSchema::builder(SCHEMA, VERSION)
            .table(&accounts)
            .table(&seats)
            .require_hold()
            .build()
            .expect("the seats' schema is declared well formed");
        Self {
            seats,
            accounts,
            schema,
        }
    }

    /// The record schema, to open a store with or to attach to the caller's.
    #[must_use]
    pub const fn schema(&self) -> &RecordSchema {
        &self.schema
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
mod read {
    use alloc::collections::BTreeMap;
    use alloc::string::String;
    use alloc::vec::Vec;

    use coqui_db::Value;
    use coqui_db::records::{AnyTable, Filter, Order, RecordTx};
    use guatiao::Timestamp;

    use super::Seats;
    use crate::error::Error;
    use crate::values::{Occupancy, Room, Seat};

    impl Seats {
        /// Both tables, as a write holds them: for a caller holding them itself beside its own.
        #[must_use]
        pub fn tables(&self) -> [&dyn AnyTable; 2] {
            [&self.accounts, &self.seats]
        }

        /// Every seat that has not lapsed by the database's clock, by account, then `since`, then run. Changes nothing.
        ///
        /// # Errors
        ///
        /// [`Error::Database`].
        pub fn live(&self, tx: &mut RecordTx<'_>) -> Result<Vec<Seat>, Error> {
            let now = tx.now()?;
            let found = tx.find(
                &self.seats,
                &Filter::ge("expires", Value::from(now)),
                &Order::asc("account").then_asc("since"),
                usize::MAX,
            )?;
            Ok(found.into_iter().map(|stored| stored.row).collect())
        }

        /// The [`Room`] a take would hand `choose` for `accounts` now, without removing anything.
        ///
        /// # Errors
        ///
        /// [`Error::BlankAccount`]; [`Error::Database`].
        pub fn counts<S: AsRef<str>>(
            &self,
            tx: &mut RecordTx<'_>,
            accounts: &[S],
        ) -> Result<Room, Error> {
            let now = tx.now()?;
            self.room(tx, accounts, now)
        }

        /// Each of `accounts`' live seats at `now`, and when it was last taken.
        pub(crate) fn room<S: AsRef<str>>(
            &self,
            tx: &mut RecordTx<'_>,
            accounts: &[S],
            now: Timestamp,
        ) -> Result<Room, Error> {
            if accounts
                .iter()
                .any(|account| account.as_ref().trim().is_empty())
            {
                return Err(Error::BlankAccount);
            }
            let names = || accounts.iter().map(AsRef::as_ref);
            let live = tx.find(
                &self.seats,
                &Filter::in_list("account", names()).and(Filter::ge("expires", Value::from(now))),
                &Order::by_key(),
                usize::MAX,
            )?;
            let mut active = BTreeMap::<String, u32>::new();
            for seat in live {
                *active.entry(seat.row.account).or_default() += 1;
            }
            let taken: BTreeMap<String, Option<Timestamp>> = tx
                .find(
                    &self.accounts,
                    &Filter::in_list("account", names()),
                    &Order::by_key(),
                    usize::MAX,
                )?
                .into_iter()
                .map(|stored| (stored.row.account, stored.row.last_taken))
                .collect();
            let accounts = names()
                .map(|account| Occupancy {
                    account: account.into(),
                    active: active.get(account).copied().unwrap_or(0),
                    last_taken: taken.get(account).copied().flatten(),
                })
                .collect();
            Ok(Room {
                now,
                accounts,
                members: None,
            })
        }
    }
}
