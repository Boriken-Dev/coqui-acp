# Shared memory tools

**Draft, version 1.** Five MCP tools through which an agent keeps, finds and forgets what it remembers of
a person, served by the host that runs the agent: `memory_search`, `memory_read`, `memory_write`,
`memory_forget` and `memory_versions`. The tool names, their schemas, their results and the rules below
are the contract; the storage, who may do what, the person's approval and the audit log stay the host's.
A host keeps them behind two interfaces, `MemoryStore` and `MemoryHost`, so the rules are written once.

The key words MUST, MUST NOT, SHOULD and MAY are as in [RFC 2119](https://www.rfc-editor.org/rfc/rfc2119).
`vectors/memory/` holds the conformance cases; `tools/memory_ref.py` is a reference model that runs
every case.

## What it protects

A memory outlives the conversation that wrote it, so text an attacker placed in one conversation can
steer every later one. The surface therefore:

- refuses a change made from a revision that has moved on, so nothing written meanwhile is lost;
- refuses characters that render as nothing, so a person reading a memory sees every character of it;
- marks what an exposed agent writes, and keeps a marked memory out of the context a new conversation
  starts with until a person clears it;
- fences every result as data, so nothing stored can close the fence and pose as an instruction;
- answers a memory the caller may not read exactly as one that does not exist.

It does not decide who may read or write a scope, which inputs expose an agent, or how a person
approves a change: those are the host's (`MemoryHost`).

## Terms

- **Memory**: one record: an ID, a scope, a kind, a title, an optional one-line summary, topics, a text,
  a revision, times, who made its current revision, and its marks.
- **Scope**: an opaque host string naming whose memories these are (`person:p1`, `global`, a directory).
- **Kind**: what a memory is, from the host's list; `memory` unless the host keeps others. A host MAY
  keep only `memory`; then every other kind is refused `invalid` and nothing is ever retired.
- **Revision**: a whole number, 1 for a new memory and one more for each kept change.
- **Mark** (exposure source): a string saying what exposed the writer, such as `tool:WebFetch`.
- **Caller**: who calls a tool, as the host knows them: an agent acting for a person, or the person.
- **Right**: what a caller may do to a scope, as the host decides per call: `write` (applied at once),
  `ask` (applied once the person allows it, during the call), `propose` (kept for a person to decide
  later) or none.
- **Proposal**: a write or forget the host keeps for a person to accept instead of applying it; a host
  option, for hosts that keep proposals.

## The memory record

| Member | Type | Rule |
| --- | --- | --- |
| `id` | string | Assigned by the store; never reused for another memory. |
| `scope` | string | The host's canonical scope ([Scope](#scope)). |
| `kind` | string | `[A-Za-z0-9_-]`, 1 to `name_bytes` bytes, one of the host's kinds. |
| `title` | string | One line: not blank, at most `name_bytes` bytes, no control character (General_Category Cc). Titles may repeat. |
| `summary` | string or null | One line saying what the memory is for: not blank, at most `summary_bytes` bytes, no control character. |
| `topics` | array of strings | At most `topics` entries, each a name as `title` is. |
| `text` | string | Not blank, at most `text_bytes` bytes, no U+0000. Line breaks and tabs are allowed. |
| `revision` | integer | 1 or more. |
| `created_ms`, `updated_ms` | integer | Unix time in milliseconds. |
| `updated_by` | string or null | Who made the current revision, as the host names callers. |
| `exposures` | array of strings | Its marks, sorted by UTF-8 bytes, distinct. `exposed` in a result is whether it holds any. |

"Blank" is empty or only White_Space characters. Lengths in bytes are UTF-8 lengths.

**Limits** are the host's, with these defaults; a host MAY raise or lower each, and a vector names any
it changes:

| Limit | Default | Bounds |
| --- | --- | --- |
| `name_bytes` | 256 | A kind, title, topic |
| `summary_bytes` | 1,024 | A summary |
| `text_bytes` | 262,144 | A text |
| `topics` | 16 | Topics of one memory |
| `scope_entries` | 1,024 | Current memories in one scope |
| `versions` | 8 | Prior revisions kept of one memory |
| `proposals` | 64 | Proposals waiting in one scope |
| `search_results` | 50 | Memories one search answers |
| `query_bytes` | 4,096 | A search's `words` |
| `source_bytes` | 128 | One mark |
| `context_bytes` | 8,192 | The starting summaries block |

A host MAY also bound the bytes of a scope; a write past it is refused `full`.

## Fencing and canonical JSON

Every successful result is one JSON value, sent as the MCP result's only `text` content, fenced:

```text
<FENCE tool="TOOL">
JSON
</FENCE>
```

`FENCE` is the host's element name (`[a-z][a-z0-9-]*`, default `memory-data`), `TOOL` the tool's name, and
the three parts are joined by one line feed each, with none after the closing tag. `JSON` is the value in
**canonical JSON**:

- no whitespace outside strings; object members in the order this document lists them, every listed
  member present (an absent optional value is `null`);
- strings in UTF-8 as they are, except `"` as `\"`, `\` as `\\`, U+0008, U+0009, U+000A, U+000C and U+000D
  as `\b`, `\t`, `\n`, `\f` and `\r`, every other character below U+0020 as `\u00xx` in lower-case hex, and
  **every `<` as `\u003c`**, so nothing a memory holds can close the element;
- integers in decimal; no other numbers occur.

A host MAY bound a result to `result_chars` Unicode scalar values: a `JSON` longer than that is cut to its
first `result_chars` and followed by `\n... (cut: the result was longer; narrow the request)`.

A refusal is not fenced ([Errors](#errors-and-refusals)). `vectors/memory/fence.json` holds exact texts.

## The tools

Every tool's input is a JSON object whose schema refuses a property it does not list
(`additionalProperties: false`); a missing required property, a property of the wrong type or an unknown
one is refused `invalid`. An integer is a JSON integer: `"2"`, `2.0` and `true` are not. A host MAY add
optional input properties of its own, listed in its schema, and MAY append members of its own after the
listed ones in a result; a client MUST NOT need them.

Annotations: `memory_search`, `memory_read` and `memory_versions` are `readOnlyHint: true`;
`memory_write` is `readOnlyHint: false, destructiveHint: false` (the prior revision is kept);
`memory_forget` is `readOnlyHint: false, destructiveHint: true`. All are `openWorldHint: false`. The ACP
tool kind of each call is `search`, `read`, `read`, `edit` and `delete` respectively.

### `memory_search`

Finds memories by whole words, or lists the newest.

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "words": {"type": "string", "description": "Words to look for in the title, summary, topics and text; a memory holding any of them matches, best first. Left out, the newest are listed."},
    "kind": {"type": "string", "description": "Only memories of this kind."},
    "topics": {"type": "array", "items": {"type": "string"}, "description": "Only memories on each of these topics, whatever their case."},
    "title": {"type": "string", "description": "Only memories whose title holds each of these words."},
    "scope": {"type": "string", "description": "Only this scope; left out, every scope you may read."}
  }
}
```

Result:

```json
{"memories": [{"id": "m1", "scope": "person:p1", "kind": "memory", "title": "…", "summary": "…", "topics": [], "revision": 2, "updated_ms": 1765700000100, "exposed": false}], "total": 1}
```

1. `words` longer than `query_bytes` bytes is refused `invalid`.
2. `scope`, when given, is resolved by the host ([Scope](#scope)).
3. The candidates are the current memories of every scope the caller reads (only `scope` when given),
   less every memory the host says the caller may not read. **Nothing is ranked, counted or cut before
   this filter**, so no answer rests on a memory the caller cannot see. A scope the caller does not read
   gives no candidates: an empty answer, not a refusal.
4. They are ranked ([Ranking](#ranking)). `total` is how many matched; `memories` the first
   `search_results` of them, without their text.
5. Each memory in `memories` that is marked exposes the caller ([Exposure marks](#exposure-marks)); one cut
   off does not.

### `memory_read`

```json
{"type": "object", "additionalProperties": false, "required": ["id"], "properties": {"id": {"type": "string", "description": "The memory's ID, as memory_search gave it."}}}
```

Result: the whole record.

```json
{"id": "m1", "scope": "person:p1", "kind": "memory", "title": "…", "summary": null, "topics": [], "text": "…", "revision": 2, "created_ms": 1765700000000, "updated_ms": 1765700000100, "updated_by": "person:p1", "exposed": false, "exposures": []}
```

A memory that is not there, is not current (forgotten, retired, or a proposal), or that the caller may not
read is refused `not_found`, the same refusal for each. Reading a marked memory exposes the caller.

### `memory_write`

Keeps a new memory, or a new revision of one.

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["title", "text"],
  "properties": {
    "id": {"type": "string", "description": "The memory to change; leave it out for a new one."},
    "revision": {"type": "integer", "minimum": 1, "description": "The revision you read; required with id, and only with id."},
    "scope": {"type": "string", "description": "For a new memory, where it goes; the host's default when left out. With id, only its own scope."},
    "kind": {"type": "string", "description": "For a new memory, its kind; memory when left out. With id, only its own kind."},
    "title": {"type": "string", "description": "A short title; it may repeat."},
    "summary": {"type": ["string", "null"], "description": "One line saying what it is for."},
    "topics": {"type": "array", "items": {"type": "string"}, "description": "Free words a search uses; the whole new list."},
    "text": {"type": "string", "description": "The whole new text."}
  }
}
```

A write is the **whole** new revision: a `summary` left out or `null` leaves the memory without one, and
`topics` left out leaves none.

Result, when kept (with the right `write`, or `ask` once the person allows it):

```json
{"outcome": "kept", "id": "m1", "scope": "person:p1", "revision": 3}
```

and when the host makes it a proposal ([Rights and proposals](#rights-and-proposals)):

```json
{"outcome": "proposed", "proposal": "x1", "id": "m3", "scope": "global"}
```

with `id` null for a proposed new memory.

**Order of checks.** A write is checked in this order, and the first that fails is the refusal; nothing
is shown before step 9 and nothing is audited or stored before step 10:

1. The input against the schema: `invalid`.
2. Hidden characters in every string of the input ([Hidden characters](#hidden-characters)):
   `hidden_character`.
3. `id` without `revision`, or `revision` without `id`: `invalid`.
4. With `id`: the memory is found as `memory_read` finds it, else `not_found`; a `scope` that resolves to
   another scope, or a `kind` other than its own, is `invalid`. Without `id`: the scope is `scope`
   resolved, or the host's default for the caller; the kind is `kind` or `memory`.
5. The caller's right in that scope (`MemoryHost::right`): none is `forbidden`.
6. With `id`: `revision` not the memory's current revision is `stale`, carrying the current one.
7. The new record against [its rules](#the-memory-record), the kind against the host's kinds: `invalid`.
8. Room: a new memory in a scope already holding `scope_entries` current memories, or a proposal in a
   scope where `proposals` already wait, is `full`. A change replaces, so it needs no room.
9. With the right `ask`: the host shows the diff item on the tool call and asks the person
   (`MemoryHost::ask`), waiting within the call; anything but an allow is `declined`.
10. The audit record: one the host cannot write is `failed`, and nothing is done.
11. The store's write, which checks the revision again atomically (a write that lost a race, for
    example while the person was asked, is `stale`).

**What is kept.** A new memory is revision 1 with `created_ms` and `updated_ms` the time now. A change is
the read revision plus one, keeps its ID, scope, kind and `created_ms`, and takes `updated_ms` now and
`updated_by` the caller. The revision it replaces is kept as a prior revision; past `versions` of them the
oldest go, and with `versions` 0 none is kept. Its marks follow [Exposure marks](#exposure-marks).

**The tool call shows the change** ([The diff item](#the-diff-item)).

### `memory_forget`

```json
{"type": "object", "additionalProperties": false, "required": ["id", "revision"], "properties": {"id": {"type": "string"}, "revision": {"type": "integer", "minimum": 1, "description": "The revision you read."}}}
```

Result: `{"outcome": "forgotten", "id": "m1"}`, `{"outcome": "retired", "id": "m3"}`, or
`{"outcome": "proposed", "proposal": "x1", "id": "m3", "scope": "global"}`.

Checks, in order: the schema (`invalid`); the memory found as `memory_read` finds it (`not_found`); the
caller's right in its scope (`forbidden`); `revision` its current revision (`stale`); for a proposal, room
(`full`); with the right `ask`, the person's answer (`declined`); the audit record (`failed`). Then a kind the host forgets (`MemoryHost`, `memory` at least) is
removed with every prior revision, for good; any other kind is **retired**: it leaves the current
memories (no longer searched, read or summarised) and stays on the host's record.

### `memory_versions`

```json
{"type": "object", "additionalProperties": false, "required": ["id"], "properties": {"id": {"type": "string"}}}
```

Result: the current revision number and the kept prior revisions, newest first.

```json
{"id": "m1", "revision": 2, "versions": [{"revision": 1, "title": "…", "summary": null, "topics": [], "text": "…", "updated_ms": 1765700000000, "updated_by": "agent:assistant", "exposed": false, "exposures": []}]}
```

The memory is found as `memory_read` finds it (`not_found` otherwise). A marked memory, and each marked
prior revision shown, exposes the caller.

## Revision-checked writes

A change and a forget name the revision they were made from. The store applies one only while the memory
is still at that revision, as one atomic compare-and-swap; otherwise nothing changes and the refusal says
where it is now:

```json
{"error": "stale", "revision": 2, "message": "The memory changed since it was read, so nothing was saved: it is at revision 2. Read it again and make the change from what it holds now."}
```

The caller reads it again and makes its change from what it holds now. A proposal is checked the same way
when it is made, and again when it is accepted; an `ask` is checked before the person is asked, and again
by the store's write after they answer.

## Hidden characters

`memory_write` refuses these code points in any string of its input (`id`, `scope`, `kind`, `title`,
`summary`, each topic, `text`), save the emoji exceptions below:

| Code points | What they are |
| --- | --- |
| U+00AD | Soft hyphen |
| U+061C | Arabic letter mark |
| U+115F, U+1160 | Hangul choseong and jungseong fillers |
| U+180E | Mongolian vowel separator |
| U+200B to U+200F | Zero width space, non-joiner and joiner; left-to-right and right-to-left marks |
| U+202A to U+202E | Directional embeddings, pop and overrides |
| U+2060 to U+2064 | Word joiner; invisible function application, times, separator and plus |
| U+2066 to U+2069 | Directional isolates and their pop |
| U+20E3 | Combining enclosing keycap |
| U+3164 | Hangul filler |
| U+FE00 to U+FE0F | Variation selectors 1 to 16 |
| U+FEFF | Zero width no-break space (byte order mark) |
| U+FFA0 | Halfwidth Hangul filler |
| U+E0000 to U+E007F | Tags |
| U+E0100 to U+E01EF | Variation selectors 17 to 256 |

No other code point is refused (U+2065, U+180B to U+180D and U+00A0 are accepted).

**Emoji exceptions.** Three, decided from the code points around the character alone (a pure function
of the string), so that a red heart (U+2764 U+FE0F), a family (U+1F468 U+200D U+1F469 U+200D U+1F467)
and a keycap (`1` U+FE0F U+20E3) can be written:

- **U+FE0E and U+FE0F** are allowed directly after an Extended_Pictographic code point (the Unicode
  emoji property). After anything else (a letter, another selector, a skin-tone modifier, or nothing)
  they are refused, save the keycap below.
- **Keycaps.** U+FE0F is also allowed after `0` to `9`, `#` or `*`, but only when U+20E3 directly
  follows it; and **U+20E3** is allowed only there, directly after such a U+FE0F. So `1` U+FE0F U+20E3,
  `#` U+FE0F U+20E3 and `*` U+FE0F U+20E3 are allowed; `1` U+FE0F alone, `1` U+FE0E U+20E3, a letter's
  U+FE0F U+20E3, and U+20E3 anywhere else (alone, straight after a digit, after a pictograph's U+FE0F)
  are refused.
- **U+200D** is allowed only between two Extended_Pictographic code points. One U+FE0F or one skin-tone
  modifier (U+1F3FB to U+1F3FF) may sit between the first of them and the U+200D, never two: a heart on
  fire (U+2764 U+FE0F U+200D U+1F525) and a runner with a skin tone (U+1F3C3 U+1F3FD U+200D U+2640
  U+FE0F) are allowed; U+200D at either end, next to a letter, or twice in a row is refused.

Every other code point of the table stays refused wherever it is: tags (so a subdivision flag is
refused), direction controls, U+200B, U+FE00 to U+FE0D and U+E0100 to U+E01EF, even between emoji.

The fields are checked in the order listed above (topics in their order), whatever order the input object
lists them in, and each field from its start; the first refused character found is named:

```json
{"error": "hidden_character", "at": "input.topics[1]", "code_point": "U+00AD", "message": "input.topics[1] holds a hidden character (U+00AD); write it without one"}
```

`code_point` is `U+` and at least four upper-case hex digits. A host SHOULD refuse the same set, with the
same exceptions, on every other path a memory is written by an agent. `tools/memory_ref.py` carries a table of
Extended_Pictographic covering only the ranges the vectors use; an implementation reads the whole
property from its Unicode data.

## Exposure marks

A mark is data: a string naming what exposed the writer. **Which inputs expose a caller is the host's
decision**, given by `MemoryHost::exposed`; this surface only carries the marks and acts on them.

**Sources.** A host names its own, and SHOULD use these forms where they fit:

| Source | When |
| --- | --- |
| `tool:<server>/<tool>` | The caller read the result of a tool whose results others can write (a web fetch, a search, an inbox), named by its MCP server and tool |
| `page:<origin>` | The caller read a web page, named by its origin (`https://example.com`) |
| `task:<id>` | The caller is working on a task (an issue, a ticket, a brief) whose text someone else wrote |
| `memory:<id>` | The caller was shown a marked memory: the one source this surface adds itself |

`memory:<id>` is the default; a host MAY name it differently (`MemoryHost::source_of`). A host may have
other sources of its own (a message from another agent, a reply on an issue). A source is cut to
`source_bytes` bytes at a character boundary.

**When a caller is exposed.** A caller's sources are what `MemoryHost::exposed` answers, plus
`memory:<id>` for each marked memory, or marked prior revision, a call shows it: each memory in
`memory_search`'s `memories`, the one `memory_read` answers, and those `memory_versions` answers. The
surface tells the host each new source (`MemoryHost::saw_marked`); the host keeps it for the rest of that
caller's conversation or run.

**What a write carries.**

- A memory written by a caller carries the caller's sources.
- A change by anyone but a person acting for themselves also keeps every mark the memory already held
  (the union, sorted, distinct).
- A change by **a person acting for themselves** (`MemoryHost::in_person`) carries only their own
  sources, normally none: it **clears** the marks, and the host audits that (`memory.mark_cleared`).
- A proposal carries the marks its write would have; accepting it applies them. A write the person
  allows under `ask` carries them too: allowing an agent's text is not writing it oneself.
- A host MAY bound the marks one memory keeps, but MUST keep at least one on a memory an exposed caller
  wrote.

**What a mark does.** A marked memory is still found by `memory_search` and read by `memory_read`, with
`exposed: true`, and reading it exposes the reader. It is **left out of the starting summaries block until
a person clears it** ([The starting summaries block](#the-starting-summaries-block)): the builder takes
the marks as a filter. So a new conversation does not start exposed, and an attacker's memory never
reaches it unasked.

## Scope

A scope is an **opaque host string**. The surface never parses one: it compares scopes by exact string
equality, passes them to the host, and shows them in results as the host gave them. A host MAY accept
aliases (`person` for the caller's own) and resolves an input scope to its canonical string
(`MemoryHost::resolve_scope`) before any other use, refusing one it does not know `invalid`. Where a new
memory goes when no scope is given is the host's (`MemoryHost::default_scope`). Which scopes a caller
reads, and what it may do in each, are the host's.

## Ranking

Ranking is a pure function of the candidates and the query.

**Words.** The words of a text are its maximal runs of characters that are Alphabetic (the Unicode derived
property) or of General_Category Nd, Nl or No, each then lower-cased by the full Unicode lower-case
mapping (Final_Sigma applied within the word). Everything else separates words. So `api-gateway.example.com:8443`
holds `api`, `gateway`, `example`, `com` and `8443`; `snake_case` holds `snake` and `case`; `İstanbul`
lowers to `i̇stanbul` (U+0307 stays: the run is split before lowering). Implementations use the Unicode
version of their platform; the vectors use only characters stable across versions.

**Terms.** The terms of a query are the distinct words of `words`, in the order first written.

**Filters.** A memory is a candidate only when each given filter holds:

- `scope`: equal to the memory's scope;
- `kind`: equal to its kind;
- `topics`: each one, lower-cased whole by the same mapping, equals one of its topics lower-cased whole;
- `title`: each word of `title` is a word of its title.

**Score.** For a candidate, *head* is the set of words of its title, its summary and each topic, and
*body* the set of words of its text. *anywhere* is how many terms are in head or body; *in_head* how many
are in head. With terms, a candidate whose *anywhere* is 0 is dropped. Each term counts once however often
it is asked or written.

**Order.** By *anywhere*, more first; then *in_head*, more first; then `updated_ms`, newest first; then
`id` by UTF-8 bytes, ascending. With no terms every candidate is kept, so the order is newest first.

A store's index (full-text search, a scan) only proposes candidates: it MUST propose at least every current
memory of the asked scopes holding one of the terms, and the ranking above decides, so a search answers
the same on every store.

## The starting summaries block

When a conversation or run starts, the host MAY give the agent a block of its newest memories' summaries,
so it knows what it can read without a search. The block is a pure function of the memories, the scope
order, a lead line, the fence name and a budget in bytes (default `context_bytes`, and no more than the
agent's context leaves):

1. Take the current memories the caller may read whose scope is in the scope order (the host lists, for
   example, the person's scope and then `global`). Let *m* be how many of them are marked, and **leave
   out every marked one**.
2. Order the rest by the scope's place in the scope order, then `updated_ms` newest first, then `id` by
   UTF-8 bytes. Let *n* be how many there are.
3. With no memory at all (*n* + *m* = 0), or a budget of 0, there is no block.
4. The block of *k* is the lead and a line feed (nothing when the lead is empty), then the fenced value
   with tool `memory_search`:

   ```json
   {"memories": [{"id": "…", "scope": "…", "kind": "…", "title": "…", "summary": null, "revision": 1}], "not_shown": 0, "marked_not_shown": 0}
   ```

   holding the first *k* in order, with `not_shown` = *n* − *k* and `marked_not_shown` = *m*.
5. With *n* ≥ 1: for *k* = 1, 2, …, *n*, stop at the **first** *k* whose block is longer than the budget
   in UTF-8 bytes; a later, smaller entry is not tried. The block is the last *k* that fit; when even
   *k* = 1 does not fit, there is no block.
6. With *n* = 0 (every memory marked): the block of *k* = 0, which lists none and only counts them, if it
   fits; else no block.

`marked_not_shown` tells the agent how many marked memories it was not given, never which: no title, ID
or summary of one is in the block, so it can still search for them, and reading one then exposes it. The
lead is the host's (for example `Your memory, newest first; read one with memory_read when you need
it.`). A block holds no marked memory, so reading it exposes nobody. It is never cut by `result_chars`.

## The diff item

A `memory_write` or `memory_forget` that changes, or proposes or asks to change, a memory's text shows it
on the **ACP tool call**: the host that serves the tool and relays the session adds to that call's content
(a `tool_call_update`, or the `toolCall` of the permission request under `ask`) one ACP `diff` content
item:

```json
{"type": "diff", "path": "/srv/memory/person:p1/m1.md", "oldText": "She likes tables.", "newText": "She prefers answers as tables."}
```

`oldText` and `newText` are the memory's `text` only: no front matter, title, summary or topics, even
when the host stores the memory as a file holding them.

- A new memory: `oldText` null, `newText` its text.
- A change: `oldText` the text it replaces, `newText` the new text.
- A forget of a kind the host forgets: `oldText` its text, `newText` the empty string (ACP version 1 has no
  delete, and `newText` is required).
- A retirement: no item.
- A proposal: the item its write would have, so the person sees what is asked; for a proposed new memory
  the path names the proposal.
- Under `ask`: the item is shown with the permission request, before the person answers; it stays shown
  when they decline, or when the audit then fails. Any other refused call shows no item.

`path` is the host's (`MemoryHost::diff_path(scope, id)`): the memory's real file path when the host keeps
memories as files, which ACP expects to be absolute; a host without files gives an absolute path of its
own choosing. The vectors' host uses `/srv/memory/{scope}/{id}.md`.

The item is for the person's client: the agent's result does not carry the texts. **Agents do not
forward an MCP result's `_meta` into ACP**, so the item cannot reach the session through the agent. The
host attaches it itself: the process that serves the tool and relays ACP matches the ACP tool call to
the MCP call by session, tool name and the canonical JSON of the input (the `rawInput` the agent
reports). A host whose relay is another process that sees the MCP traffic MAY instead pass the item in
the MCP result's `_meta` under `dev.boriken.coqui.acp/tool_call_content` (an array of content items) for
the relay to attach; this key is optional, and nothing else depends on it.

In ACP version 2 the same change is coqui-acp's `ToolContent::Diff` (`change` add, modify or delete,
`old_text`, `new_text`, optionally a git `patch` of the old text into the new), which coqui-acp renders as
version 2's `changes` and `patch`.

## Rights and proposals

The host decides, per caller and scope, what a write or forget does (`MemoryHost::right`):

| Right | What happens |
| --- | --- |
| `write` | Applied at once: audited, stored, shown. |
| `ask` | The person is asked during the call, and the change is applied or refused on their answer. |
| `propose` | Kept as a proposal for a person to decide later; nothing changes now. |
| (none) | Refused `forbidden`. |

A host offers the rights it can carry out: `propose` only if it keeps proposals, `ask` only if it can
reach the person while the call waits.

**`ask`.** After every check up to the room (steps 1 to 8), the host shows the diff item and asks the
person (`MemoryHost::ask`), for example with an ACP `session/request_permission` whose `toolCall` is the
memory tool's call (its `toolCallId`), carrying the item. The call waits for the answer. **Allow**: the
change is audited and stored as a `write` would be, and answers `kept`, `forgotten` or `retired`.
**Anything else** (reject, cancel, no answer within the host's time): refused `declined`, nothing changed
or audited. The store's write checks the revision again, so a change made meanwhile is `stale`.

**`propose`**: for example an agent's change to a shared scope, kept until an administrator decides. A
proposal:

- changes nothing a tool can see: `memory_search`, `memory_read`, `memory_versions` and the summaries block
  answer as before, and a proposal's ID is not a memory's;
- is checked as the write would be (steps 1 to 8), including the revision, then audited
  (`memory.proposed`) and kept by the host with: its ID, scope, kind, target (the memory changed or
  forgotten, or null for a new one), base revision, whether it forgets, the title, summary, topics and
  text, the marks, who proposed it and when;
- answers `{"outcome": "proposed", "proposal": ID, "id": target, "scope": scope}` and shows the diff item;
- counts against `proposals` in its scope.

Accepting, rejecting and expiring proposals is the host's, outside this surface. An accepted proposal is
applied as its target's next revision from its base revision, and is refused if the target moved on
(the person sees `stale` and decides again); an accepted forget forgets or retires the target. A host
MUST NOT apply a proposal without a person's decision.

## Errors and refusals

A refusal is an MCP result with `isError: true` whose `text` content is one canonical-JSON object, not
fenced: `error`, the members its code carries, then `message`, a sentence for the agent (its wording is
the host's).

| `error` | Carries | When |
| --- | --- | --- |
| `invalid` | `at` (optional) | The input does not meet its schema or a record rule, or names an unknown kind or scope |
| `hidden_character` | `at`, `code_point` | A string of `memory_write`'s input holds a hidden character |
| `not_found` | | No such current memory, or one the caller may not read: one answer for both |
| `forbidden` | | The caller may not change that scope |
| `stale` | `revision` | The memory is no longer at the revision named |
| `full` | | The scope holds `scope_entries` memories or its byte bound, or `proposals` wait in it |
| `declined` | | Under `ask`, the person did not allow the change; nothing was done |
| `failed` | | The store or the audit log failed; nothing was done |

A refused call changes nothing and exposes nobody, and shows no diff item except the one an `ask` showed
before the person declined or the audit failed. `not_found`'s message MUST NOT
differ between a memory that is not there and one the caller may not read, nor say which.

## `MemoryStore` and `MemoryHost`

A host implements two interfaces; the library holds the tools, the checks above, the ranking, the block
builder and the fencing. Every operation reads what it needs afresh for the call and fails closed.

**`MemoryStore`**: where memories are kept.

| Operation | Takes | Answers |
| --- | --- | --- |
| `candidates` | scopes, terms | Every current memory of those scopes that may hold one of the terms (all of them when there are none): a superset is fine, the library filters and ranks. |
| `read` | ID | The current memory, or none. |
| `write` | a record, the expected revision or none | None expected: creates it at revision 1 (refused if the ID exists). Expected *r*: replaces the memory only while it is at *r*, as one atomic step, at *r* + 1, keeping the replaced revision and dropping the oldest past `versions`; else `stale` with the current revision, or `not_found`. `full` past a bound. |
| `forget` | ID, expected revision | Removes it and its prior revisions while it is at that revision; else `stale` or `not_found`. |
| `retire` | ID, expected revision, who, when | Takes it out of the current memories and keeps it on record, under the same check. |
| `versions` | ID | Its prior revisions, newest first. |
| `count` | scope | How many current memories it holds (and its bytes, when the host bounds them). |

**`MemoryHost`**: who is asking, and what the host decides.

| Operation | Answers |
| --- | --- |
| `readable_scopes(caller)` | The scopes the caller reads. |
| `may_read(caller, memory)` | Whether the caller reads this memory within them (finer rules: compartments, sharing). |
| `right(caller, scope)` | `write` (applied at once), `ask` (applied once the person allows it), `propose` (kept for a person) or `refused`. |
| `ask(caller, call, item)` | Asks the person, during the call, to allow the change the diff item shows (for example an ACP permission request tied to the tool call); answers allow or not. Needed only by a host that answers `ask`. |
| `in_person(caller)` | Whether a person is acting for themselves, so a change clears marks. Never true for an agent. |
| `exposed(caller)` | The caller's exposure sources now: whether a source exposes it is the host's decision. |
| `saw_marked(caller, source)` | Keeps a new source on the caller (`memory:<id>`), for its later writes. |
| `source_of(id)` | The source for having seen memory `id`; default `memory:<id>`. |
| `by(caller)` | How a record names the caller (`updated_by`, a proposal's author). |
| `resolve_scope(caller, text)`, `default_scope(caller)` | The canonical scope of an input; where a new memory goes. |
| `kinds()`, `forgets(kind)` | The kinds kept; whether a kind is forgotten (else retired). `memory` is always kept and forgotten; a host MAY keep no other. |
| `audit(caller, action, scope, target)` | Records `memory.write`, `memory.forget`, `memory.proposed` or `memory.mark_cleared` on the memory or proposal ID **before** the act; a failure refuses the call `failed`. |
| `propose(caller, proposal)` | Keeps a proposal and answers its ID; `full` past `proposals`. Needed only by a host that answers `propose`. |
| `diff_path(scope, id)` | The diff item's `path`: the memory's real file path, or an absolute path of the host's choosing. |
| `show(call, item)` | Attaches the diff item to the ACP tool call. |
| `now_ms()`, `limits()` | The time, and the limits above. |

## Test vectors

`vectors/memory/` holds plain JSON files, each `{"why", "host"?, "cases": [...]}`; every case has a `name`
and a `why`.

| File | Cases | What |
| --- | --- | --- |
| `memory_search.json` | 13 | Words, listing, aliases, each filter, an unread scope, the cut, the query bound, an unknown property, hidden memories left out before counting |
| `memory_read.json` | 7 | A read, a marked read exposing the caller, the one `not_found` for absent, unreadable and other scopes |
| `memory_write.json` | 36 | New and changed memories, stale revisions, revision and id rules, scope and kind echoes, bounds, the rights `write`, `propose` (new, change, stale, full) and `ask` (allowed, declined, stale, failed audit), a host keeping only `memory`, room, kept versions, a hidden character, a failing audit |
| `memory_forget.json` | 12 | Forget, retire, proposed forget and retirement, `ask` allowed and declined, stale, rights, a failing audit |
| `memory_versions.json` | 4 | Prior revisions, none, a marked prior revision exposing the caller |
| `exposure.json` | 7 | Marks carried, kept, joined and cleared; a proposal's marks; a source cut to bytes |
| `hidden_characters.json` | 75 | Both ends of every refused range, near misses accepted, each side of each emoji exception (keycaps included), field order and paths |
| `ranking.json` | 22 | The word splitter (7) and the order (15) |
| `summaries_block.json` | 19 | Exact blocks at and one byte under each edge, marked memories left out and counted, every memory marked, no skipping, escaping, bytes not characters |
| `fence.json` | 5 | Exact fenced texts: compact JSON, `<` escaped, control characters, the cut, a host's element name |

A **tool case** (the first six files) is a host, a state, one call and its effects. The file's `host`
gives `fence`, `kinds`, `forgets`, `diff_path` (a template whose `{scope}` and `{id}` are replaced) and
`limits`; a case's `host` is merged over it. `state` holds `now_ms`,
`next_ids` (the IDs the store assigns, in order), `next_proposals` (the proposal IDs the host assigns),
`memories` (sorted by ID), `versions` (prior revisions by memory ID, newest first), `proposals`, `retired`
and `caller`: `by`, `in_person`, `reads`, `cannot_read` (memories hidden within those scopes), `writes`
(each scope's right: `write`, `propose` or `ask`; a scope not named is refused), `answer` (the person's
answer to an `ask`: `allow`, anything else declines), `exposed`, `aliases`, `default_scope` and, to make
the audit fail, `audit_fails`. `expect` holds `result` (the value, compared as JSON) or `error` (the members
the refusal must carry; `message_example` is one wording, not compared), and, when they differ from
nothing or no change: `state` (the whole state after), `caller_exposed` (the caller's sources after),
`tool_call_content` (the ACP items attached) and `audit` (the records, in order, as
`[action, scope, target]`).

The **pure cases** are `hidden` (memory_write's arguments, and the refusal or null), `words_of` and `rank`
(memories, a query, the IDs best first), `block` (memories, the scope order, lead, fence and budget, and
the exact text or null with the IDs shown, `not_shown`, `marked_not_shown` and its bytes) and `fence` (name, tool, value,
`result_chars`, and the exact text).

`tools/memory_ref.py` runs them all: `python -I tools/memory_ref.py vectors/memory`.

