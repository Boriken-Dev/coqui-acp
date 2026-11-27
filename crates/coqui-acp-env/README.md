# coqui-acp-env

[![Version](https://img.shields.io/crates/v/coqui-acp-env.svg)](https://crates.io/crates/coqui-acp-env)
[![Rust version](https://img.shields.io/crates/msrv/coqui-acp-env.svg)](https://crates.io/crates/coqui-acp-env)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/coqui-acp/blob/main/LICENSE)
[![Docs](https://img.shields.io/docsrs/coqui-acp-env)](https://docs.rs/coqui-acp-env)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/coqui-acp/test.yml)](https://github.com/Boriken-Dev/coqui-acp/actions/workflows/test.yml)

**Where an Agent Client Protocol agent's work acts.** An `agentic_host::Environment` is a place: a machine reached over a link, a
container, a virtual machine, a device. The agent runs on one computer and its file and shell work happens in another. This crate
gives an agent that place in the ways harnesses allow, with no policy of its own: the host decides every call.

## Features

- **Served:** the host, as the ACP client, answers the agent's `fs/read_text_file`, `fs/write_text_file` and `terminal/*` from the
  environment, and advertises in `clientCapabilities` only what the environment declares (`Served`, `EnvLayer`).
- **Tools:** one MCP server per environment, `env_NAME`, with `exec`, `terminal_*`, `fs_read`, `fs_write`, `edit`, `apply_patch`,
  `fs_list` and `call_NAME` for each capability of the environment's own, each only when the environment declares what it needs
  (`mcp::Access`). The host serves it behind a bearer wherever it likes (`ToolHost`).
- **Take-over:** an agent that does its own file and shell work has its tools turned by a hook of its own: a command is rewritten to
  run in the environment and decides nothing, a file tool is refused with the way to do the same, every other tool is refused. Every
  failure refuses the call and nothing runs on the host (`intercept`, with the forwarder as a library function).
- **`CallPolicy`:** the seam where a host's permission modes, its gate or its list of protected places decide each call.
- **Ways:** each adapter crate declares the ways it supports and which it prefers (`Ways`): `coqui-acp-codex` and `coqui-acp-pi`
  have a native backend (a Codex exec-server, a Pi extension), `coqui-acp-claude` the take-over.

Every limit is a `Limits` value with a default and no floor. The crate is synchronous, has no HTTP server and names no kind of
environment, harness or configuration file. The `testing` feature adds an in-memory environment that stands in for a real one.

See `AGENTS.md` for the API and `docs/environments.md` for the design.
