//! The Model Context Protocol's tool types as structs: what `tools/list` answers ([`ToolList`], one [`ToolInfo`] each), what
//! `tools/call` takes ([`ToolCall`]) and what it answers ([`ToolResult`], its [`ToolContent`] blocks).
//!
//! A tool's arguments are a struct of the tool's own. [`ToolInfo::taking`] writes the tool's `inputSchema` from that struct's
//! schema, annotations the derive puts there (`writeOnly`, `x-…`) included, and [`ToolCall::arguments`] reads the call's arguments
//! into the same struct, refusing a wrong type naming the member. Only a tool whose schema arrives at runtime (a capability of a
//! remote environment) takes its arguments as a [`Carried`].

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use guatiao::schema::SchemaDoc;
use guatiao::value::types::Map;
use guatiao::{FromValue, Schema, ToValue, Value};
use serde::{Deserialize, Serialize};

use crate::jsonrpc::Carried;

const fn nothing<T>() -> Option<T> {
    None
}

/// One tool of an MCP server: what the agent is told of it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ToolInfo {
    /// The tool's name, as the agent calls it.
    pub name: String,
    /// What it does, for the agent.
    #[serde(default)]
    pub description: String,
    /// The JSON Schema of its arguments: an object schema.
    #[serde(rename = "inputSchema")]
    pub input_schema: Carried,
    /// What else the server says of the tool (`title`, `annotations`, `outputSchema`, `_meta`), kept as it came.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Carried>,
}

impl ToolInfo {
    /// A tool called `name` that `description` says, taking the arguments `input_schema` describes: for a tool whose schema is only
    /// known at runtime. A tool whose arguments are a struct is made with [`Self::taking`].
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: Carried,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            input_schema,
            extra: BTreeMap::new(),
        }
    }

    /// A tool called `name` that `description` says, taking the arguments `A` holds: its input schema is `A`'s, so the schema the
    /// agent is told and the struct [`ToolCall::arguments`] reads are one.
    ///
    /// # Errors
    ///
    /// When `A`'s schema cannot be written.
    pub fn taking<A: Schema>(
        name: impl Into<String>,
        description: impl Into<String>,
    ) -> Result<Self, String> {
        let schema = SchemaDoc::of::<A>().map_err(|why| why.to_string())?;
        Self::with_schema(name, description, &schema)
    }

    /// A tool whose input schema is `schema`: `A`'s schema, edited (a member dropped, a note added).
    ///
    /// # Errors
    ///
    /// When `schema` cannot be written.
    pub fn with_schema(
        name: impl Into<String>,
        description: impl Into<String>,
        schema: &SchemaDoc,
    ) -> Result<Self, String> {
        let value = schema.to_value().map_err(|why| why.to_string())?;
        Ok(Self::new(name, description, Carried::new(value)))
    }

    /// The input schema as a document that can be read and edited.
    ///
    /// # Errors
    ///
    /// When the input schema is not a schema.
    pub fn schema(&self) -> Result<SchemaDoc, String> {
        SchemaDoc::from_value(&self.input_schema).map_err(|why| why.to_string())
    }
}

/// What `tools/list` answers.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct ToolList {
    /// The tools.
    pub tools: Vec<ToolInfo>,
    /// Where the next page starts, when there is one.
    #[serde(
        rename = "nextCursor",
        default = "nothing",
        skip_serializing_if = "Option::is_none"
    )]
    pub next_cursor: Option<String>,
}

impl ToolList {
    /// A list of `tools`, whole.
    #[must_use]
    pub const fn new(tools: Vec<ToolInfo>) -> Self {
        Self {
            tools,
            next_cursor: None,
        }
    }
}

/// What `tools/call` takes: the tool and its arguments.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ToolCall {
    /// The tool's name.
    pub name: String,
    /// Its arguments, an object; none for a call that sent none.
    #[serde(default = "nothing", skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Carried>,
}

impl ToolCall {
    /// A call of `tool` with the arguments `arguments` holds.
    ///
    /// # Errors
    ///
    /// When `arguments` has a member that has no value form.
    pub fn new<A: ToValue>(tool: impl Into<String>, arguments: &A) -> Result<Self, String> {
        let value = arguments.to_value().map_err(|why| why.to_string())?;
        Ok(Self::raw(tool, Carried::new(value)))
    }

    /// A call of `tool` whose arguments are already a value: a tool whose schema arrives at runtime.
    #[must_use]
    pub fn raw(tool: impl Into<String>, arguments: Carried) -> Self {
        Self {
            name: tool.into(),
            arguments: Some(arguments),
        }
    }

    /// A call of `tool` with no arguments.
    #[must_use]
    pub fn bare(tool: impl Into<String>) -> Self {
        Self {
            name: tool.into(),
            arguments: None,
        }
    }

    /// The arguments read as the struct `A` the tool takes; no arguments are an object with no members.
    ///
    /// # Errors
    ///
    /// Why they do not fit, naming the member (`path: no value`, `limit is a string where an integer was needed`), in words the
    /// agent can act on.
    pub fn arguments<A: FromValue>(&self) -> Result<A, String> {
        let read = match &self.arguments {
            Some(arguments) => arguments.read::<A>(),
            None => A::from_value(&Value::from(Map::new())),
        };
        read.map_err(|why| alloc::format!("the arguments of {}: {why}", self.name))
    }
}

/// One block of what an MCP tool answered.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolContent {
    /// Text.
    Text {
        /// The text.
        text: String,
    },
    /// A picture.
    Image {
        /// The picture, in base 64.
        data: String,
        /// Its media type (`image/png`).
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
    /// A thing the agent may fetch by its address.
    ResourceLink {
        /// Where it is.
        uri: String,
        /// What it is called.
        name: String,
    },
}

/// What an MCP `tools/call` answers: the blocks of its content, and whether the call failed.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ToolResult {
    /// What the tool said.
    pub content: Vec<ToolContent>,
    /// Whether the call failed; a failed call still answers, in words the agent can act on.
    #[serde(rename = "isError", default)]
    pub is_error: bool,
}

impl ToolResult {
    /// An answer of one block of `text`.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self::one(ToolContent::Text { text: text.into() }, false)
    }

    /// A failed call, said as `text`.
    #[must_use]
    pub fn refused(text: impl Into<String>) -> Self {
        Self::one(ToolContent::Text { text: text.into() }, true)
    }

    /// An answer of one block of content; `is_error` marks a call that failed.
    #[must_use]
    pub fn one(block: ToolContent, is_error: bool) -> Self {
        Self {
            content: alloc::vec![block],
            is_error,
        }
    }

    /// The text of the first block, when it is text.
    #[must_use]
    pub fn first_text(&self) -> Option<&str> {
        match self.content.first() {
            Some(ToolContent::Text { text }) => Some(text),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[derive(ToValue, FromValue, Schema, Debug, PartialEq)]
    #[map(crate = ::guatiao)]
    struct Read {
        /// The file.
        path: String,
        /// The first line.
        line: Option<u64>,
        #[schema(write_only)]
        token: Option<String>,
    }

    #[test]
    fn a_tool_takes_the_schema_of_its_arguments() {
        let tool = ToolInfo::taking::<Read>("fs_read", "Reads a file.").unwrap();
        let written = serde_json::to_value(&tool).unwrap();
        assert_eq!(written["name"], "fs_read");
        assert_eq!(written["inputSchema"]["type"], "object");
        assert!(written["inputSchema"]["properties"]["path"].is_object());
        assert_eq!(written["inputSchema"]["required"], json!(["path"]));
        assert_eq!(
            written["inputSchema"]["properties"]["token"]["writeOnly"],
            true
        );
        let back: ToolInfo = serde_json::from_value(written).unwrap();
        assert_eq!(back, tool);
    }

    #[test]
    fn a_tool_keeps_what_the_server_said_beyond_its_known_fields() {
        let tool: ToolInfo = serde_json::from_value(json!({
            "name": "t", "inputSchema": {"type": "object"},
            "title": "T", "annotations": {"readOnlyHint": true},
        }))
        .unwrap();
        assert_eq!(tool.description, "");
        assert_eq!(tool.extra.len(), 2);
        let again = serde_json::to_value(&tool).unwrap();
        assert_eq!(again["annotations"]["readOnlyHint"], true);
        assert_eq!(again["title"], "T");
    }

    #[test]
    fn a_schema_is_edited_through_its_document() {
        let tool = ToolInfo::taking::<Read>("fs_read", "").unwrap();
        let mut doc = tool.schema().unwrap();
        doc.remove_property("line");
        let edited = ToolInfo::with_schema("fs_read", "", &doc).unwrap();
        let written = serde_json::to_value(&edited).unwrap();
        assert!(written["inputSchema"]["properties"]["line"].is_null());
    }

    #[test]
    fn arguments_are_read_into_the_struct_naming_the_member() {
        let call: ToolCall = serde_json::from_value(
            json!({"name": "fs_read", "arguments": {"path": "/a", "line": 3}}),
        )
        .unwrap();
        assert_eq!(
            call.arguments::<Read>().unwrap(),
            Read {
                path: "/a".into(),
                line: Some(3),
                token: None
            }
        );
        let wrong: ToolCall = serde_json::from_value(
            json!({"name": "fs_read", "arguments": {"path": "/a", "line": "x"}}),
        )
        .unwrap();
        let why = wrong.arguments::<Read>().unwrap_err();
        assert!(why.contains("fs_read") && why.contains("line"), "{why}");
        let none = ToolCall::bare("fs_read").arguments::<Read>().unwrap_err();
        assert!(none.contains("path"), "{none}");
    }

    #[test]
    fn a_call_is_made_from_the_struct_the_tool_takes() {
        let read = Read {
            path: "/a".into(),
            line: None,
            token: None,
        };
        let call = ToolCall::new("fs_read", &read).unwrap();
        assert_eq!(call.arguments::<Read>().unwrap(), read);
        let written = serde_json::to_value(&call).unwrap();
        assert_eq!(written["name"], "fs_read");
        assert_eq!(written["arguments"]["path"], "/a");
    }

    #[test]
    fn a_result_is_the_shape_tools_call_answers() {
        let ok = ToolResult::text("hi");
        assert_eq!(
            serde_json::to_value(&ok).unwrap(),
            json!({"content": [{"type": "text", "text": "hi"}], "isError": false})
        );
        let back: ToolResult = serde_json::from_value(serde_json::to_value(&ok).unwrap()).unwrap();
        assert_eq!(back, ok);
        assert!(ToolResult::refused("no").is_error);
        let mixed: ToolResult = serde_json::from_value(json!({"content": [
            {"type": "image", "data": "AA==", "mimeType": "image/png"},
            {"type": "resource_link", "uri": "file:///a", "name": "a"},
        ]}))
        .unwrap();
        assert!(!mixed.is_error);
        assert_eq!(mixed.content.len(), 2);
        assert_eq!(mixed.first_text(), None);
    }
}
