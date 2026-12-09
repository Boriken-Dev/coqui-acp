//! The bounds and waits of a Claude Code session, as the settings a provider's configuration holds.

use coqui_acp_api::guatiao::{FromValue, Schema, ToValue};
use coqui_acp_harness::SessionLimits;

use crate::plugin::{HookSettings, RoleAgent};
use crate::session::ClaudeSettings;

/// How a Claude Code session reads its program's output, waits for it and ends it: [`SessionLimits`] and what only
/// this translator bounds. Every value is optional and any value is taken; absent, [`ClaudeSettings::new`]'s.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct SessionSettings {
    /// The limits every translator has.
    #[map(flatten)]
    pub limits: SessionLimits,
    /// The largest transcript a load replays, in bytes. Default 64 MiB.
    pub max_transcript_bytes: Option<u64>,
    /// The longest title made from a tool's input, in bytes. Default 256.
    pub max_tool_title_bytes: Option<u64>,
    /// The messages remembered as streamed, so their whole copy is not told again. Default 64.
    pub max_streamed_messages: Option<u64>,
    /// The entries of the plan the Task tools keep, the oldest dropped past it. Default 1024.
    pub max_tasks: Option<u64>,
    /// The longest task or result text a subagent's report carries, in bytes. Default 16384.
    pub max_child_text_bytes: Option<u64>,
    /// Whether each session loads the hook plugin (Claude Code's own events reported to the adapter over loopback). Default
    /// off. Needs a Claude Code that runs on this machine.
    pub hook_plugin: Option<bool>,
    /// How long a failed turn waits for its `StopFailure` hook, in milliseconds. Default 500.
    pub hook_wait_ms: Option<u64>,
    /// The largest hook request the listener reads, in bytes. Default 1 MiB.
    pub hook_max_body_bytes: Option<u64>,
    /// With the hook plugin: whether it carries the skill `coqui-acp:delegate`. Default off.
    pub hook_delegate_skill: Option<bool>,
    /// With the hook plugin: subagent definitions, run as `coqui-acp:<name>` on Claude models. Default none.
    pub hook_roles: Option<Vec<HookRole>>,
    /// With the hook plugin: text every compaction is told to keep in its summary. Default none.
    pub hook_compact_instructions: Option<String>,
}

/// A subagent definition of the hook plugin.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct HookRole {
    /// Its name: lower-case letters, digits and dashes, starting with a letter. A name that is not one is left out.
    pub name: String,
    /// When Claude Code should use it, one line.
    pub description: String,
    /// A model alias or id; Claude Code's own when absent.
    pub model: Option<String>,
    /// Its instructions.
    pub instructions: String,
}

impl SessionSettings {
    /// The session's settings: [`ClaudeSettings::new`]'s, with the values given here over them.
    #[must_use]
    pub fn settings(&self) -> ClaudeSettings {
        let mut settings = ClaudeSettings::new();
        let limits = &self.limits;
        SessionLimits::bytes(limits.max_line_bytes, &mut settings.max_line);
        SessionLimits::count(limits.tail_lines, &mut settings.tail_lines);
        SessionLimits::count(limits.tail_line_bytes, &mut settings.tail_line_bytes);
        SessionLimits::millis(
            limits.initialize_timeout_ms,
            &mut settings.initialize_timeout,
        );
        SessionLimits::millis(limits.request_timeout_ms, &mut settings.control_timeout);
        SessionLimits::millis(limits.exit_wait_ms, &mut settings.exit_wait);
        SessionLimits::millis(limits.exit_poll_ms, &mut settings.exit_poll);
        SessionLimits::millis(limits.close_wait_ms, &mut settings.close_wait);
        SessionLimits::count(limits.max_tools, &mut settings.max_tools);
        SessionLimits::count(limits.max_queued_writes, &mut settings.max_queued_writes);
        SessionLimits::count(limits.title_bytes, &mut settings.title_bytes);
        SessionLimits::millis(limits.version_wait_ms, &mut settings.version_wait);
        SessionLimits::bytes(limits.version_bytes, &mut settings.version_bytes);
        settings.warm = limits.warm();
        SessionLimits::bytes(
            self.max_transcript_bytes,
            &mut settings.max_transcript_bytes,
        );
        SessionLimits::count(
            self.max_tool_title_bytes,
            &mut settings.parser.max_title_bytes,
        );
        SessionLimits::count(
            self.max_streamed_messages,
            &mut settings.parser.max_streamed,
        );
        SessionLimits::count(self.max_tasks, &mut settings.parser.max_tasks);
        SessionLimits::count(
            self.max_child_text_bytes,
            &mut settings.parser.max_child_text_bytes,
        );
        if self.hook_plugin == Some(true) {
            let mut hooks = HookSettings::new();
            SessionLimits::millis(self.hook_wait_ms, &mut hooks.wait);
            SessionLimits::count(self.hook_max_body_bytes, &mut hooks.max_body);
            hooks.content.delegate_skill = self.hook_delegate_skill == Some(true);
            hooks
                .content
                .compact_instructions
                .clone_from(&self.hook_compact_instructions);
            for role in self.hook_roles.iter().flatten() {
                let mut agent = RoleAgent::new(&role.name, &role.description, &role.instructions);
                agent.model.clone_from(&role.model);
                hooks.content.roles.push(agent);
            }
            settings.hooks = Some(hooks);
        }
        settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::time::Duration;

    /// A session section with nothing in it is the session defaults; each value given reaches its own limit.
    #[test]
    fn nothing_given_keeps_the_defaults_and_each_value_reaches_its_limit() {
        let defaults = ClaudeSettings::new();
        let none = SessionSettings::default().settings();
        assert_eq!(none.initialize_timeout, defaults.initialize_timeout);
        assert_eq!(none.max_transcript_bytes, defaults.max_transcript_bytes);
        assert_eq!(none.parser, defaults.parser);
        let mut given = SessionSettings::default();
        given.limits.initialize_timeout_ms = Some(7);
        given.limits.request_timeout_ms = Some(8);
        given.limits.version_wait_ms = Some(0);
        given.max_transcript_bytes = Some(9);
        given.max_tasks = Some(10);
        given.limits.warm_ahead = Some(2);
        given.limits.warm_idle_ms = Some(11);
        let settings = given.settings();
        assert_eq!(settings.warm.ahead, 2);
        assert_eq!(settings.warm.idle, Duration::from_millis(11));
        assert_eq!(none.warm.ahead, 0, "warming is off until the host asks");
        assert_eq!(settings.initialize_timeout, Duration::from_millis(7));
        assert_eq!(settings.control_timeout, Duration::from_millis(8));
        assert_eq!(settings.version_wait, Duration::ZERO);
        assert_eq!(settings.max_transcript_bytes, 9);
        assert_eq!(settings.parser.max_tasks, 10);
        assert_eq!(settings.parser.max_streamed, defaults.parser.max_streamed);
        assert!(none.hooks.is_none(), "no plugin until the host asks");
        given.hook_plugin = Some(true);
        given.hook_wait_ms = Some(12);
        let hooks = given.settings().hooks.expect("the plugin is on");
        assert_eq!(hooks.wait, Duration::from_millis(12));
        assert_eq!(hooks.max_body, HookSettings::new().max_body);
        assert!(!hooks.content.delegate_skill && hooks.content.roles.is_empty());
        given.hook_delegate_skill = Some(true);
        given.hook_compact_instructions = Some("Keep the role.".into());
        given.hook_roles = Some(vec![HookRole {
            name: "planner".into(),
            description: "Plans".into(),
            model: Some("haiku".into()),
            instructions: "Plan.".into(),
        }]);
        let content = given.settings().hooks.unwrap().content;
        assert!(content.delegate_skill);
        assert_eq!(
            content.compact_instructions.as_deref(),
            Some("Keep the role.")
        );
        assert_eq!(content.roles[0].model.as_deref(), Some("haiku"));
    }
}
