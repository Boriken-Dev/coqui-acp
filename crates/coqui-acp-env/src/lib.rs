//! Where an agent's work acts. An [`agentic_host::Environment`] is a place: a machine, a container, a device. This crate gives an
//! Agent Client Protocol agent that place in the ways the harnesses offer, and keeps no policy of its own: the host decides each
//! call through [`CallPolicy`].
//!
//! The ways, from the one that keeps the most of the harness to the one that keeps the least ([`Way`]): the harness's **native**
//! environment backend (a Codex exec-server, a Pi extension), the client's **served** `fs/*` and `terminal/*` methods answered from
//! the environment ([`Served`], [`EnvLayer`]), the **take-over** of the agent's own tools by its hook ([`intercept`]), and the
//! environment's **tools** offered over MCP ([`mcp`]). An adapter crate says which it supports; [`Ways::pick`] chooses.
//!
//! Nothing here names a kind of environment, a harness or a host's configuration: the host builds an [`Env`] from a provider it
//! loaded and hands it the limits it wants ([`Limits`]).
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "threads, locks, sockets and the clock are std's"
)]

pub mod env;
pub mod hook;
mod hooked;
pub mod intercept;
pub mod layer;
pub mod link;
pub mod mcp;
pub mod patch;
pub mod policy;
pub mod private;
pub mod remote;
pub mod served;
#[cfg(feature = "testing")]
pub mod testing;
pub mod ways;

pub use agentic_host;
pub use env::{Env, Limits, Part, ProcessVariables, briefing};
pub use layer::EnvLayer;
pub use link::{Link, Placement, Said, ToolHost};
pub use policy::{Action, AllowAll, Call, CallPolicy, Decision};
pub use served::Served;
pub use ways::{Way, Ways};

use std::sync::{Mutex, MutexGuard, PoisonError};

/// A lock, taken whether or not a thread panicked while it held it.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
