# Environments: where an agent's work acts

An agent can run on one computer and do its work on another: a machine over SSH, a container, a virtual machine, an Android device, a
node of the person's own. `coqui-acp-env` gives an agent such a place, an `agentic_host::Environment`, in the ways its harness
allows, and decides nothing itself: every call is put to the host's `CallPolicy` first, which is where a host's permission modes, its
gate or its list of protected places belong.

## The four ways

An adapter says which it supports and which it prefers (`Ways`, `ENVIRONMENT_WAYS`), and a host takes the first it can provide.

| Way | What happens | Why it ranks where it does |
| --- | --- | --- |
| **Native** | The harness's own environment backend talks to the host. Every built-in tool goes through it by construction, so a tool the harness adds later reaches the environment too, and the harness keeps its diffs and checkpoints. | The only way that keeps the harness whole. |
| **Served** | The agent asks its client for `fs/*` and `terminal/*`, and the host answers from the environment, advertising only what the environment declares. | Needs an agent that asks its client. |
| **Take-over** | The agent's own tools are turned by a hook of its own: a command is rewritten to run in the environment, a file tool is refused with the way to do the same there. | A stopgap: it matches tool names, so a tool nobody listed is refused. |
| **Tools** | The environment is an MCP server the agent may use beside its own tools. | Nothing forces the agent to use it, and its own tools keep acting where it runs. |

| Adapter | Ways |
| --- | --- |
| `coqui-acp-codex` | native (an exec-server over `environment/add`, Codex 0.166.0 and later), tools |
| `coqui-acp-pi` | native (a generated extension over Pi's tool operations), tools |
| `coqui-acp-claude` | take-over, tools |

## Native

**Codex.** The host runs `ExecServer`, a WebSocket server on a loopback port behind a bearer that speaks Codex's exec-server protocol
(`process/*`, `fs/*`) over the environment. `CodexLaunch::environment` makes the session say `experimentalApi` in `initialize`, register
the server with `environment/add`, and start its thread with `environments` naming it. Its output is one stream (the spawner merges
standard error), and `fs/walk`, `fs/watchMissing`, capability discovery and `http/request` are not served. The protocol is experimental and
unversioned.

**Pi.** `NativeTools` writes an extension for the launch (`-e`) that registers `read`, `write`, `edit`, `ls` and `bash` over Pi's
operations backend, whose operations call the host over a loopback channel behind a token. Any failure throws: nothing falls back to the
computer Pi runs on. `find` and `grep` search with programs of that computer, which the operations do not cover, so the extension has
them refuse and say to search with `bash`.

## Served, tools and take-over

A `Link` is one connection's use of environments: `EnvLayer` wraps the channel to the client, the link advertises what the environment
serves in `initialize`, gives each session request the environments' tool servers and the take-over's plugin, and tells each session's
first prompt what environments it has. The host serves a tool server where it likes (`ToolHost`): loopback HTTP behind a bearer, or a
stdio shim.

The take-over's rules: it changes where a command runs, never whether it may; a command is rewritten and answered with no decision, so the
agent's own mode and the person's rules still judge it; every failure refuses the call (a forwarder that cannot reach the host, an answer
not signed for the request, a command nobody prepared, a prompt whose hook never reported it was in force); and the channel's secret never
crosses it. A policy may answer `Ask`, which has the agent ask the person whatever its mode and rules say; the calls to an environment's own MCP tools are put to the policy at the hook in every mode, so a refusal or a question reaches the person where the agent's own rules would let them run unasked; a call the agent reports done that its hook did not prepare cancels the turn; an agent older than the hook's `min_version`, or found to do its own work with no take-over made for it, is refused; and the host's notes end the briefing.

## What is not here

No configuration, no list of environments, harnesses or accounts, no HTTP server, no `glob` or `grep` tool (the shared kinds have no
search), no loader of tool definitions from files. A host makes an `Env` from a provider it loaded and sets its `Limits`.
