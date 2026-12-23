#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]

extern crate alloc;

mod error;
mod tables;
mod values;
#[cfg(any(feature = "sqlite", feature = "postgres"))]
mod write;

pub use error::{Error, TakeError};
pub use guatiao::Timestamp;
pub use tables::Seats;
pub use values::{Holder, Lifetime, Occupancy, Room, Seat, Taken};
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub use write::Held;
