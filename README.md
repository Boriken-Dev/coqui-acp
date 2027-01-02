# coqui-acp

[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/coqui-acp/blob/main/LICENSE)
[![Docs](https://img.shields.io/badge/docs-online-blue.svg)](https://boriken-dev.github.io/coqui-acp/)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/coqui-acp/test.yml)](https://github.com/Boriken-Dev/coqui-acp/actions/workflows/test.yml)

**Use any [Agent Client Protocol](https://agentclientprotocol.com) agent, from any program, over any distance.** A session library for Rust and Dart. It builds on the protocol's own SDK and knows nothing of the application above it. The command that puts a stdio agent on the network under a proven identity, `coqui-acp-bridge`, lives in [Boriken-Dev/agentic-peer](https://github.com/Boriken-Dev/agentic-peer).

| Path | What it is |
| --- | --- |
| `crates/coqui-acp` | the Rust library |
| `crates/coqui-acp-api` | the Guatiao kinds: an agent driver (`acp_harness`), its accounts, usage and the spawner its programs start through |
| `crates/coqui-acp-gemini` | Gemini API-key accounts with model listings |
| `crates/coqui-acp-openai` | OpenAI API-key accounts with model listings and usage |
| `crates/coqui-acp-anthropic` | Anthropic API-key accounts with model listings and usage |
| `crates/coqui-acp-openwebui` | Open WebUI accounts (a key, or an email and password or LDAP sign-in) with model listings and token totals |
| `crates/coqui-acp-litellm` | LiteLLM proxy accounts with SSO, virtual keys, model listings and usage |
| `crates/coqui-acp-gateway` | API gateway accounts with per-standard endpoints and credentials, and model listings |
| `crates/coqui-acp-claude` | [Claude Code as an ACP agent](docs/harnesses.md), over its stream-json protocol, and a command of the same name |
| `crates/coqui-acp-codex` | [Codex as an ACP agent](docs/harnesses.md), over its app server, and a command of the same name |
| `crates/coqui-acp-pi` | [Pi as an ACP agent](docs/harnesses.md), over its RPC mode, and a command of the same name |
| `crates/coqui-acp-harness` | what those translators share, and Grok, Antigravity and OpenCode as providers over their own ACP: process trees, bounded lines, neutral events, and an ACP agent in versions 1 and 2 |
| `crates/coqui-acp-history` | one file format for a session's history: write, read, bound, redact, and move it between harnesses |
| `crates/coqui-acp-hub` | one live session served to any number of attached clients, with no I/O of its own |
| `crates/coqui-acp-secrets` | the host side of secret prompts: a handle store, the tools that request and use a secret, and the person's approval |
| `crates/coqui-acp-pool` | the policy that picks which agent, account and model serves a session or task, and moves a running session on when its usage runs out: strategies, caps, the cleaner of a carried history, and the seams a host implements |
| `crates/coqui-acp-seats` | the count of runs on each sign-in, shared by every process of one database: seats taken, renewed, kept and released in one write on SQLite or PostgreSQL, the pick left to the caller (a pool's decision) |
| `crates/coqui-acp-env` | where an agent's work acts: an `agentic-host` environment served as the client's `fs/*` and `terminal/*`, offered as MCP tools, or reached by taking over the agent's own tools, each call decided by the host's `CallPolicy`; each adapter says which ways it supports |
| `crates/coqui-acp-page` | a person's agents from a Rust page compiled to WebAssembly |
| `crates/coqui-acp-provider` | [agents as Guatiao providers](docs/provider.md), in any language, and a facade serving one over ACP |
| `examples/provider-python` | an echo agent written in Python, through that facade |
| `bindings/dart/coqui_acp` | the Dart client, for browsers and Flutter |
| `bindings/dart/coqui_acp_chat` | the state of an agent chat built from the client's updates, in pure Dart: messages, tool calls, permissions, the prompt queue and several attached clients |
| `bindings/dart/coqui_acp_chat_ui` | Flutter widgets for an agent chat over it: transcript, cards, queue, composer, a renderer registry and `ChatLook`, for web and desktop |
| `bindings/js` | the page side of [ACP in the browser](docs/browser.md), its scope and its conformance checks |
| `vectors/conversations.json`, `vectors/describe.json`, `vectors/elicitation.json` | scripted conversations, descriptions of agents, and an agent's questions as forms, which both clients must pass |
| `docs/memory.md`, `vectors/memory/`, `tools/memory_ref.py` | the [shared memory tools](docs/memory.md) an agent keeps what it remembers of a person with, their conformance cases and a reference model that runs them |
| `docs/` | the wire profiles |

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
(cd bindings/dart/coqui_acp && dart analyze && dart test)
(cd bindings/dart/coqui_acp_chat && dart analyze && dart test)
(cd bindings/dart/coqui_acp_chat_ui && flutter analyze && flutter test)
(cd bindings/js && npm test)
```

## License

MPL-2.0; see [LICENSE](https://github.com/Boriken-Dev/coqui-acp/blob/main/LICENSE).
