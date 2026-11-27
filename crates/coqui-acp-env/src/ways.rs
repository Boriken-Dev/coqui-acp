//! The ways an agent's work can be made to act in an environment, from the one that keeps the most of the agent to the one that
//! keeps the least. Each adapter crate declares the ways it supports ([`Ways`]); a host asks for "tools act in environment X" and
//! the adapter's preferred supported way is used, the others being fallbacks, and what cannot be done is refused with the reason.

/// One way to give an agent an environment, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Way {
    /// The agent's own environment backend speaks to the host: every built-in tool goes through it by construction, so a tool the
    /// agent adds later reaches the environment too, and the agent keeps its diff, checkpoints and prompt facts. A Codex exec-server
    /// registered through `environment/add`; a Pi extension over its tool operations.
    Native,
    /// The agent asks its client for `fs/*` and `terminal/*`, and the host answers from the environment ([`Served`](crate::Served),
    /// [`EnvLayer`](crate::EnvLayer)).
    Served,
    /// The agent's own tools are taken over by its hook: the stopgap for an agent with no backend of its own. It matches tool names,
    /// so a tool that is not listed is refused.
    TakeOver,
    /// The environment is offered as an MCP server the agent may use beside its own tools, which keep acting on the computer the
    /// agent runs on: the agent chooses them, nothing forces it to.
    Tools,
}

impl Way {
    /// Its name, as a setting or a message says it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Served => "served",
            Self::TakeOver => "take-over",
            Self::Tools => "tools",
        }
    }

    /// Whether the agent's own tools act in the environment by this way: a way that only offers tools leaves them where they are.
    #[must_use]
    pub const fn moves_own_tools(self) -> bool {
        !matches!(self, Self::Tools)
    }
}

/// The ways an adapter supports, in the order it prefers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ways(&'static [Way]);

impl Ways {
    /// These ways, the preferred first.
    #[must_use]
    pub const fn new(ways: &'static [Way]) -> Self {
        Self(ways)
    }

    /// The ways, the preferred first.
    #[must_use]
    pub const fn all(&self) -> &'static [Way] {
        self.0
    }

    /// Whether `way` is supported.
    #[must_use]
    pub fn supports(&self, way: Way) -> bool {
        self.0.contains(&way)
    }

    /// The preferred way.
    #[must_use]
    pub fn preferred(&self) -> Option<Way> {
        self.0.first().copied()
    }

    /// The first supported way the host can provide: `unavailable` lists those it cannot now (a Codex too old for environments, a hook
    /// the person turned off).
    #[must_use]
    pub fn pick(&self, unavailable: &[Way]) -> Option<Way> {
        self.0
            .iter()
            .copied()
            .find(|way| !unavailable.contains(way))
    }
}
