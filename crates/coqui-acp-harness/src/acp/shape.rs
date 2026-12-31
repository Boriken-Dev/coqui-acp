//! Events as ACP `session/update`s, in version 1's shapes or version 2's.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use base64::Engine as _;
use coqui_acp_api::FAILURE_META_KEY;
use serde_json::{Map, Value, json};

use super::{CHILD_META_KEY, ConfigOption, LIMIT_META_KEY, PLAN_ID, SELECTABLE_META_KEY};
use crate::event::{
    Child, Command, Content, Diff, Event, FileChange, PlanEntry, Terminal, ToolCall, ToolContent,
    ToolStatus, TurnEnd, Usage,
};

/// What a session's updates depend on: the tool calls announced, for version 1, and the turn's last usage.
#[derive(Debug, Default)]
pub(crate) struct Shapes {
    pub(crate) version: u8,
    max_tools: usize,
    /// Tool calls announced, oldest first, with the content version 1 sends whole each time.
    tools: VecDeque<String>,
    content: BTreeMap<String, Vec<Value>>,
    /// The bytes of each tool call's content in `content`, and how much is kept of any.
    content_bytes: BTreeMap<String, usize>,
    max_content_bytes: usize,
    max_content_items: usize,
    /// The tool call that shows each terminal, for version 1, which has no terminals of the agent's.
    terminals: BTreeMap<String, String>,
    /// The last usage of the running turn, which version 2 gives with its `idle`.
    pub(crate) usage: Option<Usage>,
    /// What the harness said of the running turn for its answer's `_meta`.
    pub(crate) meta: Map<String, Value>,
    /// What the running turn said, to tell which of it is a limit's own words.
    said: Said,
}

/// The most message and thought chunks of a turn kept to find a limit's words in; older ones are forgotten, and their positions
/// stay counted.
const MAX_SAID_CHUNKS: usize = 1024;

/// The most bytes of one chunk kept for that.
const MAX_SAID_CHUNK_BYTES: usize = 4096;

/// One message or thought chunk of the running turn.
#[derive(Debug)]
struct SaidChunk {
    /// Its position among the turn's message and thought chunks.
    index: u32,
    message: String,
    text: String,
}

/// The message and thought chunks of the running turn, and where its last tool call stands among them.
#[derive(Debug, Default)]
struct Said {
    chunks: VecDeque<SaidChunk>,
    /// How many chunks have been sent, the forgotten included.
    sent: u32,
    /// The value of `sent` at the last tool call: only what came after can be a limit's own words.
    at_tool: u32,
}

impl Said {
    fn chunk(&mut self, message: &str, text: &str) {
        let cut = (0..=MAX_SAID_CHUNK_BYTES.min(text.len()))
            .rev()
            .find(|at| text.is_char_boundary(*at))
            .unwrap_or(0);
        self.chunks.push_back(SaidChunk {
            index: self.sent,
            message: message.to_string(),
            text: text[..cut].to_string(),
        });
        self.sent += 1;
        while self.chunks.len() > MAX_SAID_CHUNKS {
            self.chunks.pop_front();
        }
    }
}

impl Shapes {
    pub(crate) fn new(version: u8, max_tools: usize) -> Self {
        Self {
            version,
            max_tools,
            max_content_bytes: usize::MAX,
            max_content_items: usize::MAX,
            ..Self::default()
        }
    }

    /// With bounds on the content version 1 sends whole each time.
    pub(crate) fn bounded(
        version: u8,
        max_tools: usize,
        max_content_bytes: usize,
        max_content_items: usize,
    ) -> Self {
        Self {
            max_content_bytes,
            max_content_items,
            ..Self::new(version, max_tools)
        }
    }

    /// Which of the ended turn's messages are the limit's own words, as the `messageId`s (version 2) or the positions among the turn's
    /// message and thought chunks (version 1, whose updates carry no ids): the first message after the last tool call whose text
    /// holds `limit` or is held by it, and every message after it ("please wait"). Forgets the turn's text.
    pub(crate) fn limit_text(&mut self, limit: Option<&str>) -> (Vec<String>, Vec<u32>) {
        let said = core::mem::take(&mut self.said);
        let wanted = limit.map(str::trim).filter(|text| !text.is_empty());
        let Some(wanted) = wanted.map(str::to_lowercase) else {
            return (Vec::new(), Vec::new());
        };
        // The messages after the last tool call, in the order they began, each with its chunks' text.
        let mut tail: Vec<(&str, String)> = Vec::new();
        for chunk in said
            .chunks
            .iter()
            .filter(|chunk| chunk.index >= said.at_tool)
        {
            match tail.iter_mut().find(|(id, _)| *id == chunk.message) {
                Some((_, text)) => text.push_str(&chunk.text),
                None => tail.push((&chunk.message, chunk.text.clone())),
            }
        }
        let named = tail.iter().position(|(_, text)| {
            let text = text.trim().to_lowercase();
            !text.is_empty() && (text.contains(&wanted) || wanted.contains(&text))
        });
        let Some(from) = named else {
            return (Vec::new(), Vec::new());
        };
        let ids: Vec<&str> = tail[from..].iter().map(|(id, _)| *id).collect();
        let indexes = said
            .chunks
            .iter()
            .filter(|chunk| chunk.index >= said.at_tool && ids.contains(&chunk.message.as_str()))
            .map(|chunk| chunk.index)
            .collect();
        (ids.into_iter().map(str::to_string).collect(), indexes)
    }

    /// The updates `event` becomes; none for what this version has no update for.
    pub(crate) fn updates(&mut self, event: &Event) -> Vec<Value> {
        let v2 = self.version >= 2;
        match event {
            Event::UserChunk { message, content } => vec![chunk(
                "user_message_chunk",
                message,
                content_block(content),
                v2,
            )],
            Event::UserEnd { message } if v2 => vec![ended("user_message", message)],
            Event::MessageChunk { message, text } => {
                self.said.chunk(message, text);
                vec![chunk("agent_message_chunk", message, text_block(text), v2)]
            }
            Event::MessageEnd { message } if v2 => vec![ended("agent_message", message)],
            Event::ThoughtChunk { message, text } => {
                self.said.chunk(message, text);
                vec![chunk("agent_thought_chunk", message, text_block(text), v2)]
            }
            Event::ThoughtEnd { message } if v2 => vec![ended("agent_thought", message)],
            Event::Tool(call) => {
                self.said.at_tool = self.said.sent;
                self.tool(call)
            }
            Event::Child(child) => vec![child_update(child)],
            Event::InChild {
                child,
                parent_tool_call,
                event,
            } => {
                let mut updates = self.updates(event);
                for update in &mut updates {
                    let mark = child_mark(child, parent_tool_call.as_deref());
                    if let Some(meta) = update.as_object_mut().map(|update| {
                        update
                            .entry("_meta")
                            .or_insert_with(|| Value::Object(Map::new()))
                    }) && let Some(meta) = meta.as_object_mut()
                    {
                        meta.insert(CHILD_META_KEY.into(), Value::Object(mark));
                    }
                }
                updates
            }
            Event::ToolChunk { id, content } => self.tool_chunk(id, content),
            Event::Terminal(terminal) => self.terminal(terminal),
            Event::Plan(entries) => vec![plan(entries, v2)],
            Event::Usage(usage) if usage.elsewhere => Vec::new(),
            Event::Usage(usage) => {
                self.usage = Some(usage.clone());
                usage_update(usage).into_iter().collect()
            }
            Event::TurnMeta(meta) => {
                for (key, value) in meta {
                    self.meta.insert(key.clone(), value.clone());
                }
                Vec::new()
            }
            Event::Commands(commands) => vec![available_commands(commands, v2)],
            Event::Options(options) => vec![json!({"sessionUpdate": "config_option_update",
                "configOptions": config_options(options, self.version)})],
            Event::Title(title) => {
                vec![json!({"sessionUpdate": "session_info_update", "title": title})]
            }
            Event::Notice { severity, title } if v2 => {
                vec![
                    json!({"sessionUpdate": "notice", "severity": severity.as_str(), "title": title}),
                ]
            }
            Event::Compaction { id, summary } if v2 => {
                let mut updates = Vec::new();
                if let Some(summary) = summary {
                    updates.push(
                        json!({"sessionUpdate": "compaction_summary_chunk", "compactionId": id,
                        "content": {"type": "text", "text": summary}}),
                    );
                }
                updates.push(json!({"sessionUpdate": "compaction_update", "compactionId": id, "status": "completed"}));
                updates
            }
            Event::Denied(tools) if v2 && !tools.is_empty() => {
                vec![json!({"sessionUpdate": "notice",
                "severity": "warning", "title": alloc::format!("The harness refused {}", tools.join(", "))})]
            }
            _ => Vec::new(),
        }
    }

    fn remember(&mut self, id: &str) -> bool {
        if self.tools.iter().any(|known| known == id) {
            return false;
        }
        if self.max_tools == 0 {
            return true;
        }
        if self.tools.len() >= self.max_tools
            && let Some(oldest) = self.tools.pop_front()
        {
            self.content.remove(&oldest);
            self.terminals.retain(|_, tool| *tool != oldest);
        }
        self.tools.push_back(id.to_string());
        true
    }

    fn tool(&mut self, call: &ToolCall) -> Vec<Value> {
        let v2 = self.version >= 2;
        let first = self.remember(&call.id);
        let mut update = Map::new();
        update.insert(
            "sessionUpdate".into(),
            json!(if first && !v2 {
                "tool_call"
            } else {
                "tool_call_update"
            }),
        );
        update.insert("toolCallId".into(), json!(call.id));
        if v2 && let Some(name) = &call.name {
            update.insert("name".into(), json!(name));
        }
        let title = call
            .title
            .clone()
            .or_else(|| (first && !v2).then(|| call.name.clone().unwrap_or_else(|| "Tool".into())));
        if let Some(title) = title {
            update.insert("title".into(), json!(title));
        }
        if let Some(kind) = call.kind {
            update.insert("kind".into(), json!(kind.as_str()));
        }
        if let Some(status) = call.status {
            update.insert("status".into(), json!(status_name(status, v2)));
        }
        if let Some(input) = &call.input {
            update.insert("rawInput".into(), input.clone());
        }
        if let Some(output) = &call.output {
            update.insert("rawOutput".into(), output.clone());
        }
        if let Some(locations) = &call.locations {
            let locations: Vec<Value> = locations
                .iter()
                .map(|location| match location.line {
                    Some(line) => json!({"path": location.path, "line": line}),
                    None => json!({"path": location.path}),
                })
                .collect();
            update.insert("locations".into(), Value::Array(locations));
        }
        if let Some(content) = &call.content {
            let mut items = Vec::new();
            for item in content {
                if let ToolContent::Terminal(terminal) = item {
                    self.terminals.insert(terminal.clone(), call.id.clone());
                }
                if let Some(item) = tool_content(item, v2) {
                    items.push(item);
                }
            }
            if !v2 {
                self.content.insert(call.id.clone(), items.clone());
            }
            update.insert("content".into(), Value::Array(items));
        }
        if matches!(
            call.status,
            Some(ToolStatus::Completed | ToolStatus::Failed | ToolStatus::Cancelled)
        ) {
            self.content.remove(&call.id);
            self.content_bytes.remove(&call.id);
        }
        vec![Value::Object(update)]
    }

    fn tool_chunk(&mut self, id: &str, content: &ToolContent) -> Vec<Value> {
        let v2 = self.version >= 2;
        let Some(item) = tool_content(content, v2) else {
            return Vec::new();
        };
        if v2 {
            return vec![
                json!({"sessionUpdate": "tool_call_content_chunk", "toolCallId": id, "content": item}),
            ];
        }
        let bytes = self.content_bytes.entry(id.to_string()).or_default();
        if *bytes == usize::MAX {
            return Vec::new();
        }
        let content = self.content.entry(id.to_string()).or_default();
        let size = item.to_string().len();
        if bytes.saturating_add(size) > self.max_content_bytes
            || content.len() >= self.max_content_items
        {
            *bytes = usize::MAX;
            content.push(json!({"type": "content",
                "content": {"type": "text", "text": "[the rest of this output was left out]"}}));
        } else {
            *bytes += size;
            content.push(item);
        }
        vec![
            json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "content": content.clone()}),
        ]
    }

    fn terminal(&mut self, terminal: &Terminal) -> Vec<Value> {
        if self.version >= 2 {
            let mut update = Map::new();
            update.insert("sessionUpdate".into(), json!("terminal_update"));
            update.insert("terminalId".into(), json!(terminal.id));
            if let Some(command) = &terminal.command {
                update.insert("command".into(), json!(command));
            }
            if let Some(output) = &terminal.output {
                let data = base64::engine::general_purpose::STANDARD.encode(output.as_bytes());
                update.insert("output".into(), json!({"data": data}));
            }
            if let Some(exit) = terminal.exit {
                update.insert(
                    "exitStatus".into(),
                    exit.map_or_else(|| json!({}), |code| json!({"exitCode": code})),
                );
            }
            return vec![Value::Object(update)];
        }
        // Version 1 shows a terminal's output as text of the tool call that runs it.
        let Some(output) = terminal.output.as_ref().filter(|output| !output.is_empty()) else {
            return Vec::new();
        };
        let Some(tool) = self.terminals.get(&terminal.id).cloned() else {
            return Vec::new();
        };
        self.tool_chunk(&tool, &ToolContent::Text(output.clone()))
    }
}

fn status_name(status: ToolStatus, v2: bool) -> &'static str {
    match status {
        ToolStatus::Cancelled if !v2 => "failed",
        other => other.as_str(),
    }
}

fn text_block(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

pub(crate) fn content_block(content: &Content) -> Value {
    match content {
        Content::Text(text) => text_block(text),
        Content::Image { mime_type, data } => {
            json!({"type": "image", "mimeType": mime_type, "data": data})
        }
        Content::ResourceLink { uri, name } => {
            json!({"type": "resource_link", "uri": uri, "name": name})
        }
        Content::Resource {
            uri,
            mime_type,
            text,
            blob,
        } => {
            let mut resource = Map::new();
            resource.insert("uri".into(), json!(uri));
            if let Some(mime_type) = mime_type {
                resource.insert("mimeType".into(), json!(mime_type));
            }
            if let Some(text) = text {
                resource.insert("text".into(), json!(text));
            }
            if let Some(blob) = blob {
                resource.insert("blob".into(), json!(blob));
            }
            json!({"type": "resource", "resource": resource})
        }
    }
}

fn chunk(kind: &str, message: &str, content: Value, v2: bool) -> Value {
    if v2 {
        json!({"sessionUpdate": kind, "messageId": message, "content": content})
    } else {
        json!({"sessionUpdate": kind, "content": content})
    }
}

/// A message's end carries no `content`: version 2 reads an empty array as clearing the message.
fn ended(kind: &str, message: &str) -> Value {
    json!({"sessionUpdate": kind, "messageId": message})
}

fn tool_content(content: &ToolContent, v2: bool) -> Option<Value> {
    Some(match content {
        ToolContent::Text(text) => json!({"type": "content", "content": text_block(text)}),
        ToolContent::Diff(diff) if v2 => diff_v2(diff),
        ToolContent::Diff(diff) => json!({"type": "diff", "path": diff.path,
            "oldText": diff.old_text, "newText": diff.new_text.clone().unwrap_or_default()}),
        ToolContent::Terminal(id) if v2 => json!({"type": "terminal", "terminalId": id}),
        ToolContent::Terminal(_) => return None,
    })
}

fn diff_v2(diff: &Diff) -> Value {
    let operation = match diff.change {
        FileChange::Add => "add",
        FileChange::Modify => "modify",
        FileChange::Delete => "delete",
    };
    let mut value = json!({"type": "diff", "changes": [{"operation": operation, "path": diff.path, "fileType": "text"}]});
    if let Some(patch) = &diff.patch {
        value["patch"] = json!({"format": "git_patch", "text": patch});
    }
    value
}

fn plan(entries: &[PlanEntry], v2: bool) -> Value {
    let entries: Vec<Value> = entries
        .iter()
        .map(|entry| json!({"content": entry.content, "status": entry.status.as_str(), "priority": "medium"}))
        .collect();
    if v2 {
        json!({"sessionUpdate": "plan_update", "plan": {"type": "items", "planId": PLAN_ID, "entries": entries}})
    } else {
        json!({"sessionUpdate": "plan", "entries": entries})
    }
}

fn usage_update(usage: &Usage) -> Option<Value> {
    let (Some(used), Some(size)) = (usage.context_used, usage.context_size) else {
        return None;
    };
    let mut update = json!({"sessionUpdate": "usage_update", "used": used, "size": size});
    if let Some(cost) = usage.cost_usd {
        update["cost"] = json!({"amount": cost, "currency": "USD"});
    }
    Some(update)
}

fn available_commands(commands: &[Command], v2: bool) -> Value {
    let commands: Vec<Value> = commands
        .iter()
        .map(|command| {
            let mut value = json!({"name": command.name, "description": command.description});
            if v2 {
                value["type"] = json!("command");
            }
            if let Some(hint) = &command.hint {
                value["input"] = if v2 {
                    json!({"type": "text", "hint": hint})
                } else {
                    json!({"hint": hint})
                };
            }
            value
        })
        .collect();
    json!({"sessionUpdate": "available_commands_update", "availableCommands": commands})
}

/// A turn's token counts as version 2 gives them with `idle`.
pub(crate) fn turn_usage(usage: &Usage) -> Value {
    let (input, output, cache_read, cache_write, reasoning) = match &usage.turn {
        Some(turn) => (
            turn.input,
            turn.output,
            turn.cache_read,
            turn.cache_write,
            turn.reasoning,
        ),
        None => (
            usage.input,
            usage.output,
            usage.cache_read,
            usage.cache_write,
            None,
        ),
    };
    let mut counts = json!({
        "inputTokens": input,
        "outputTokens": output,
        "cachedReadTokens": cache_read,
        "cachedWriteTokens": cache_write,
        "totalTokens": input.saturating_add(output).saturating_add(cache_read).saturating_add(cache_write),
    });
    if let Some(reasoning) = reasoning {
        counts["thoughtTokens"] = json!(reasoning);
    }
    if let Some(cost) = usage.turn_cost_micro_usd {
        #[allow(
            clippy::cast_precision_loss,
            reason = "the ACP money amount is in dollars"
        )]
        let amount = cost as f64 / 1_000_000.0;
        counts["cost"] = json!({"amount": amount, "currency": "USD"});
    }
    counts
}

/// What the `_meta` of a child's own says: which child, and the parent's tool call that started it when known.
pub(super) fn child_mark(id: &str, parent_tool_call: Option<&str>) -> Map<String, Value> {
    let mut mark = Map::new();
    mark.insert("id".into(), json!(id));
    if let Some(parent) = parent_tool_call {
        mark.insert("parentToolCallId".into(), json!(parent));
    }
    mark
}

/// The update that reports a child agent: a change to the parent's tool call that carries only the child's `_meta`.
fn child_update(child: &Child) -> Value {
    let mut mark = child_mark(&child.id, child.parent_tool_call.as_deref());
    for (key, value) in [
        ("title", &child.title),
        ("task", &child.task),
        ("result", &child.result),
        ("model", &child.model),
    ] {
        if let Some(value) = value {
            mark.insert(key.into(), json!(value));
        }
    }
    if let Some(state) = child.state {
        mark.insert("state".into(), json!(state.as_str()));
    }
    if let Some(usage) = &child.usage {
        let mut counts = Map::new();
        for (key, value) in [
            ("totalTokens", usage.total_tokens),
            ("toolUses", usage.tool_uses),
            ("durationMs", usage.duration_ms),
        ] {
            if let Some(value) = value {
                counts.insert(key.into(), json!(value));
            }
        }
        mark.insert("usage".into(), Value::Object(counts));
    }
    let carrier = child.parent_tool_call.as_ref().unwrap_or(&child.id);
    let mut update =
        json!({"sessionUpdate": "tool_call_update", "toolCallId": carrier, "_meta": {}});
    update["_meta"][CHILD_META_KEY] = Value::Object(mark);
    update
}

/// A turn answer's `_meta`: what the harness said of the turn, with the limit that refused it or
/// the failure that ended it.
pub(crate) fn answer_meta(end: &TurnEnd, said: &Map<String, Value>) -> Option<Value> {
    let mut meta = said.clone();
    let own = match end {
        TurnEnd::Stopped { .. } => None,
        TurnEnd::Limited(limit) => Some((LIMIT_META_KEY, serde_json::to_value(limit))),
        TurnEnd::Failed(failure) => Some((FAILURE_META_KEY, serde_json::to_value(failure))),
    };
    if let Some((key, value)) = own {
        meta.insert(key.into(), value.unwrap_or(Value::Null));
    }
    (!meta.is_empty()).then_some(Value::Object(meta))
}

/// Options as ACP selects: `id` in version 1, `configId` in version 2.
pub(crate) fn config_options(options: &[ConfigOption], version: u8) -> Value {
    Value::Array(
        options
            .iter()
            .map(|option| {
                let mut value = Map::new();
                value.insert(
                    (if version >= 2 { "configId" } else { "id" }).into(),
                    json!(option.id),
                );
                value.insert("name".into(), json!(option.name));
                if let Some(description) = &option.description {
                    value.insert("description".into(), json!(description));
                }
                if let Some(category) = &option.category {
                    value.insert("category".into(), json!(category));
                }
                value.insert("type".into(), json!("select"));
                value.insert("currentValue".into(), json!(option.current));
                let values: Vec<Value> = option
                    .values
                    .iter()
                    .map(|choice| {
                        let mut entry = json!({"value": choice.id, "name": choice.name});
                        if let Some(description) = &choice.description {
                            entry["description"] = json!(description);
                        }
                        let mut meta = choice.meta.clone();
                        if !choice.selectable {
                            meta.insert(SELECTABLE_META_KEY.into(), Value::Bool(false));
                        }
                        if !meta.is_empty() {
                            entry["_meta"] = Value::Object(meta);
                        }
                        entry
                    })
                    .collect();
                value.insert("options".into(), Value::Array(values));
                Value::Object(value)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_value_listed_only_because_it_is_in_use_says_so_in_its_meta() {
        let option = crate::mode::option(crate::mode::Mode::Bypass, &[crate::mode::Mode::Manual]);
        let wire = super::config_options(&[option], 2);
        let values = wire[0]["options"].as_array().unwrap();
        assert!(values[0].get("_meta").is_none());
        assert_eq!(values[1]["value"], "bypass");
        assert_eq!(values[1]["_meta"][super::SELECTABLE_META_KEY], false);
    }

    #[test]
    fn a_child_report_and_a_childs_own_update_carry_the_child_meta() {
        use crate::event::{Child, ChildState, ChildUsage, Event, ToolCall};
        let mut shapes = super::Shapes::new(2, 8);
        let mut child = Child::new("c1");
        child.parent_tool_call = Some("c1".into());
        child.title = Some("Alpha".into());
        child.state = Some(ChildState::Working);
        child.usage = Some(ChildUsage {
            total_tokens: Some(7),
            ..ChildUsage::default()
        });
        let reported = shapes.updates(&Event::Child(child));
        let mark = &reported[0]["_meta"][super::CHILD_META_KEY];
        assert_eq!(reported[0]["sessionUpdate"], "tool_call_update");
        assert_eq!(reported[0]["toolCallId"], "c1");
        assert_eq!(mark["id"], "c1");
        assert_eq!(mark["title"], "Alpha");
        assert_eq!(mark["state"], "working");
        assert_eq!(mark["usage"]["totalTokens"], 7);
        assert!(mark.get("result").is_none());

        let inside = shapes.updates(&Event::InChild {
            child: "c1".into(),
            parent_tool_call: Some("c1".into()),
            event: Box::new(Event::Tool(ToolCall::new("inner"))),
        });
        assert!(!inside.is_empty());
        for update in inside {
            assert_eq!(update["_meta"][super::CHILD_META_KEY]["id"], "c1");
            assert_eq!(
                update["_meta"][super::CHILD_META_KEY]["parentToolCallId"],
                "c1"
            );
        }
    }

    #[test]
    fn usage_of_another_thread_changes_neither_the_context_nor_the_turns_usage() {
        let mut shapes = super::Shapes::new(2, 8);
        let own = crate::event::Usage {
            input: 1,
            context_used: Some(5),
            context_size: Some(10),
            ..Default::default()
        };
        assert_eq!(
            shapes
                .updates(&crate::event::Event::Usage(own.clone()))
                .len(),
            1
        );
        let other = crate::event::Usage {
            input: 100,
            elsewhere: true,
            context_used: Some(99),
            context_size: Some(100),
            ..Default::default()
        };
        assert!(
            shapes
                .updates(&crate::event::Event::Usage(other))
                .is_empty()
        );
        assert_eq!(shapes.usage, Some(own));
    }

    #[test]
    fn counts_past_any_size_add_up_to_the_largest() {
        let usage = crate::event::Usage {
            input: u64::MAX,
            output: 1,
            ..Default::default()
        };
        assert_eq!(super::turn_usage(&usage)["totalTokens"], u64::MAX);
    }

    use super::*;
    use crate::event::{Location, ToolKind};

    fn edit() -> ToolCall {
        let mut call = ToolCall::new("t1");
        call.name = Some("Edit".into());
        call.title = Some("Edit notes.txt".into());
        call.kind = Some(ToolKind::Edit);
        call.status = Some(ToolStatus::Pending);
        call.locations = Some(vec![Location::new("/w/notes.txt", Some(2))]);
        let mut diff = Diff::new("/w/notes.txt", FileChange::Modify);
        diff.old_text = Some("two".into());
        diff.new_text = Some("three".into());
        diff.patch = Some("diff --git a/w/notes.txt b/w/notes.txt\n".into());
        call.content = Some(vec![ToolContent::Diff(diff)]);
        call
    }

    #[test]
    fn version_1_announces_a_tool_call_and_version_2_upserts_it() {
        let mut v1 = Shapes::new(1, 16);
        let first = v1.updates(&Event::Tool(edit()));
        assert_eq!(first[0]["sessionUpdate"], "tool_call");
        assert_eq!(
            first[0]["content"][0],
            json!({"type": "diff", "path": "/w/notes.txt", "oldText": "two", "newText": "three"})
        );
        assert!(
            first[0].get("name").is_none(),
            "version 1 has no name field"
        );
        let mut done = ToolCall::new("t1");
        done.status = Some(ToolStatus::Cancelled);
        let second = v1.updates(&Event::Tool(done.clone()));
        assert_eq!(second[0]["sessionUpdate"], "tool_call_update");
        assert_eq!(second[0]["status"], "failed", "version 1 has no cancelled");

        let mut v2 = Shapes::new(2, 16);
        let first = v2.updates(&Event::Tool(edit()));
        assert_eq!(first[0]["sessionUpdate"], "tool_call_update");
        assert_eq!(first[0]["name"], "Edit");
        assert_eq!(
            first[0]["content"][0]["changes"][0],
            json!({"operation": "modify", "path": "/w/notes.txt", "fileType": "text"})
        );
        assert_eq!(first[0]["content"][0]["patch"]["format"], "git_patch");
        assert_eq!(v2.updates(&Event::Tool(done))[0]["status"], "cancelled");
    }

    #[test]
    fn a_terminal_is_its_own_update_in_version_2_and_the_tools_text_in_version_1() {
        let mut call = ToolCall::new("b1");
        call.title = Some("echo hi".into());
        call.content = Some(vec![ToolContent::Terminal("b1".into())]);
        let mut output = Terminal::new("b1");
        output.output = Some("hi\n".into());
        output.exit = Some(Some(0));

        let mut v2 = Shapes::new(2, 16);
        v2.updates(&Event::Tool(call.clone()));
        let update = v2.updates(&Event::Terminal(output.clone()));
        assert_eq!(update[0]["sessionUpdate"], "terminal_update");
        assert_eq!(update[0]["output"]["data"], "aGkK");
        assert_eq!(update[0]["exitStatus"]["exitCode"], 0);

        let mut v1 = Shapes::new(1, 16);
        let announced = v1.updates(&Event::Tool(call));
        assert_eq!(
            announced[0]["content"],
            json!([]),
            "version 1 has no agent terminal"
        );
        let update = v1.updates(&Event::Terminal(output));
        assert_eq!(update[0]["content"][0]["content"]["text"], "hi\n");
    }

    #[test]
    fn version_2_chunks_carry_their_message_and_version_1_kinds_stay_version_1() {
        let mut v1 = Shapes::new(1, 16);
        let mut v2 = Shapes::new(2, 16);
        let chunk = Event::MessageChunk {
            message: "m1".into(),
            text: "hi".into(),
        };
        assert!(v1.updates(&chunk)[0].get("messageId").is_none());
        assert_eq!(v2.updates(&chunk)[0]["messageId"], "m1");
        let end = Event::MessageEnd {
            message: "m1".into(),
        };
        assert!(v1.updates(&end).is_empty());
        assert_eq!(
            v2.updates(&end)[0],
            json!({"sessionUpdate": "agent_message", "messageId": "m1"})
        );
        let notice = Event::Notice {
            severity: crate::event::Severity::Warning,
            title: "untested".into(),
        };
        assert!(v1.updates(&notice).is_empty());
        assert_eq!(v2.updates(&notice)[0]["sessionUpdate"], "notice");
        let entries = vec![PlanEntry::new("Read", crate::event::PlanStatus::Completed)];
        assert_eq!(
            v1.updates(&Event::Plan(entries.clone()))[0]["sessionUpdate"],
            "plan"
        );
        assert_eq!(
            v2.updates(&Event::Plan(entries))[0]["plan"]["planId"],
            PLAN_ID
        );
    }

    #[test]
    fn the_oldest_tool_past_the_limit_is_forgotten_and_announced_again() {
        let mut v1 = Shapes::new(1, 1);
        assert_eq!(
            v1.updates(&Event::Tool(ToolCall::new("a")))[0]["sessionUpdate"],
            "tool_call"
        );
        assert_eq!(
            v1.updates(&Event::Tool(ToolCall::new("b")))[0]["sessionUpdate"],
            "tool_call"
        );
        assert_eq!(
            v1.updates(&Event::Tool(ToolCall::new("a")))[0]["sessionUpdate"],
            "tool_call"
        );
        let update = v1.updates(&Event::Tool(ToolCall::new("a")));
        assert_eq!(update[0]["sessionUpdate"], "tool_call_update");
        assert!(
            update[0].get("title").is_none(),
            "an update has no title of its own"
        );
    }

    fn said(shapes: &mut super::Shapes, message: &str, text: &str) {
        shapes.updates(&Event::MessageChunk {
            message: message.into(),
            text: text.into(),
        });
    }

    #[test]
    fn the_messages_after_the_last_tool_call_that_say_the_limit_and_what_follows_are_named() {
        let mut shapes = super::Shapes::new(2, 8);
        said(&mut shapes, "m0", "You have hit your usage limit soon");
        shapes.updates(&Event::Tool(ToolCall::new("t1")));
        said(&mut shapes, "m1", "Working");
        said(&mut shapes, "m2", "You've hit your usage ");
        said(&mut shapes, "m2", "limit. Resets at 15:04.");
        said(&mut shapes, "m3", "Please wait.");
        // Words before the last tool call are the agent's own, however alike.
        let (ids, indexes) = shapes.limit_text(Some("hit your usage limit"));
        assert_eq!(ids, ["m2", "m3"]);
        assert_eq!(indexes, [2, 3, 4]);
        // The turn's text is forgotten once asked.
        assert_eq!(
            shapes.limit_text(Some("hit your usage limit")),
            (vec![], vec![])
        );
    }

    #[test]
    fn a_text_that_no_message_says_names_none_and_no_text_names_none() {
        let mut shapes = super::Shapes::new(1, 8);
        said(&mut shapes, "m1", "Working on it");
        assert_eq!(shapes.limit_text(Some("quota")), (vec![], vec![]));
        said(&mut shapes, "m1", "quota");
        assert_eq!(shapes.limit_text(None), (vec![], vec![]));
    }

    #[test]
    fn a_message_that_is_part_of_the_limit_text_is_found_too() {
        // The agent said less than the error's full text.
        let mut shapes = super::Shapes::new(1, 8);
        said(&mut shapes, "m1", "Usage limit reached");
        let (ids, indexes) = shapes.limit_text(Some(
            "Usage limit reached. Resets at 5pm. See the plan page.",
        ));
        assert_eq!((ids, indexes), (vec!["m1".to_owned()], vec![0]));
    }
}
