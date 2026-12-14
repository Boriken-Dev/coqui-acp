"""Reference model of the shared memory tool surface in memory.md, and a checker of vectors/memory/.

Run `python -I tools/memory_ref.py [VECTORS_DIR]` (default: vectors/memory): every case of every file is
run against this model and any difference is printed; the exit status is the number of failing cases
(0 when all pass).

The word splitter takes Unicode letters (L*) and numbers (N*). The spec says Alphabetic, which
also holds Other_Alphabetic marks Python cannot name; no vector uses one.
"""

import copy
import json
import pathlib
import sys
import unicodedata

# Every code point memory_write refuses (memory.md, "Hidden characters"), as inclusive ranges.
HIDDEN = [
    (0x00AD, 0x00AD), (0x061C, 0x061C), (0x115F, 0x1160), (0x180E, 0x180E),
    (0x200B, 0x200F), (0x202A, 0x202E), (0x2060, 0x2064), (0x2066, 0x2069), (0x20E3, 0x20E3),
    (0x3164, 0x3164), (0xFE00, 0xFE0F), (0xFEFF, 0xFEFF), (0xFFA0, 0xFFA0),
    (0xE0000, 0xE007F), (0xE0100, 0xE01EF),
]

# Extended_Pictographic (Unicode emoji-data), only the ranges the vectors use: an implementation
# reads the whole property from its Unicode data.
PICTOGRAPHIC = [
    (0x00A9, 0x00A9), (0x00AE, 0x00AE), (0x2640, 0x2640), (0x2642, 0x2642), (0x2763, 0x2767),
    (0x1F3C3, 0x1F3C3), (0x1F400, 0x1F53D), (0x1F680, 0x1F6FF),
]
PRESENTATION = (0xFE0E, 0xFE0F)
ZWJ = 0x200D
EMOJI_PRESENTATION = 0xFE0F
SKIN_TONES = (0x1F3FB, 0x1F3FF)
KEYCAP = 0x20E3
KEYCAP_BASES = "0123456789#*"

CUT_NOTE = "\n... (cut: the result was longer; narrow the request)"
NOT_FOUND = "There is no such memory."


def is_hidden(ch):
    """Whether `ch` is in the hidden set at all, whatever surrounds it."""
    cp = ord(ch)
    return any(lo <= cp <= hi for lo, hi in HIDDEN)


def is_pictographic(cp):
    return any(lo <= cp <= hi for lo, hi in PICTOGRAPHIC)


def refused_at(text, i):
    """Whether the character at `i` of `text` is refused: in the hidden set, and not one of the
    emoji exceptions."""
    cp = ord(text[i])
    if not is_hidden(text[i]):
        return False
    before = ord(text[i - 1]) if i > 0 else None
    if cp in PRESENTATION:
        if before is not None and is_pictographic(before):
            return False
        # A keycap: 0-9, # or * then U+FE0F then U+20E3.
        keycap = (cp == EMOJI_PRESENTATION and i > 0 and text[i - 1] in KEYCAP_BASES
                  and i + 1 < len(text) and ord(text[i + 1]) == KEYCAP)
        return not keycap
    if cp == KEYCAP:
        return not (i > 1 and ord(text[i - 1]) == EMOJI_PRESENTATION and text[i - 2] in KEYCAP_BASES)
    if cp == ZWJ:
        after = ord(text[i + 1]) if i + 1 < len(text) else None
        if after is None or not is_pictographic(after) or before is None:
            return True
        if is_pictographic(before):
            return False
        between = before == EMOJI_PRESENTATION or SKIN_TONES[0] <= before <= SKIN_TONES[1]
        return not (between and i > 1 and is_pictographic(ord(text[i - 2])))
    return True


def is_word_char(ch):
    return unicodedata.category(ch)[0] in ("L", "N")


def words(text):
    out, cur = [], []
    for ch in text:
        if is_word_char(ch):
            cur.append(ch)
        elif cur:
            out.append("".join(cur).lower())
            cur = []
    if cur:
        out.append("".join(cur).lower())
    return out


def terms_of(text):
    seen, out = set(), []
    for w in words(text):
        if w not in seen:
            seen.add(w)
            out.append(w)
    return out


def canonical(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).replace("<", "\\u003c")


def fence(name, tool, value, result_chars=None):
    body = canonical(value)
    if result_chars is not None and len(body) > result_chars:
        body = body[:result_chars] + CUT_NOTE
    return f'<{name} tool="{tool}">\n{body}\n</{name}>'


def id_key(memory):
    return memory["id"].encode("utf-8")


def admits(memory, query):
    if "scope" in query and query["scope"] != memory["scope"]:
        return False
    if "kind" in query and query["kind"] != memory["kind"]:
        return False
    held = {t.lower() for t in memory["topics"]}
    if any(t.lower() not in held for t in query.get("topics", [])):
        return False
    titled = set(words(memory["title"]))
    return all(w in titled for w in terms_of(query.get("title", "")))


def rank(memories, query):
    terms = terms_of(query.get("words", ""))
    ranked = []
    for m in memories:
        if not admits(m, query):
            continue
        head = set(words(m["title"])) | set(words(m["summary"] or ""))
        for t in m["topics"]:
            head |= set(words(t))
        body = set(words(m["text"]))
        in_head = sum(1 for t in terms if t in head)
        anywhere = sum(1 for t in terms if t in head or t in body)
        if terms and anywhere == 0:
            continue
        ranked.append((anywhere, in_head, m))
    ranked.sort(key=lambda r: (-r[0], -r[1], -r[2]["updated_ms"], id_key(r[2])))
    return [r[2] for r in ranked]


def summary_entry(m):
    return {"id": m["id"], "scope": m["scope"], "kind": m["kind"], "title": m["title"],
            "summary": m["summary"], "revision": m["revision"]}


def summaries_block(memories, scopes, lead, fence_name, budget):
    """Answers (block or None, ids shown, not_shown, marked_not_shown)."""
    listed = [m for m in memories if m["scope"] in scopes]
    marked = sum(1 for m in listed if m["exposures"])
    pool = [m for m in listed if not m["exposures"]]
    pool.sort(key=lambda m: (scopes.index(m["scope"]), -m["updated_ms"], id_key(m)))
    none = (None, [], 0, 0)
    if not listed or budget == 0:
        return none
    prefix = lead + "\n" if lead else ""

    def block_of(k):
        value = {"memories": [summary_entry(m) for m in pool[:k]], "not_shown": len(pool) - k,
                 "marked_not_shown": marked}
        text = prefix + fence(fence_name, "memory_search", value)
        fits = budget is None or len(text.encode("utf-8")) <= budget
        return (text, [m["id"] for m in pool[:k]], len(pool) - k, marked) if fits else None

    if not pool:
        # Every memory is marked: the block only counts them.
        return block_of(0) or none
    best = none
    for k in range(1, len(pool) + 1):
        block = block_of(k)
        if block is None:
            break
        best = block
    return best


def hidden_problem(arguments):
    """The first hidden character of memory_write's arguments, in schema order."""
    fields = []
    for key in ("id", "scope", "kind", "title", "summary"):
        if isinstance(arguments.get(key), str):
            fields.append((f"input.{key}", arguments[key]))
    topics = arguments.get("topics")
    if isinstance(topics, list):
        for i, t in enumerate(topics):
            if isinstance(t, str):
                fields.append((f"input.topics[{i}]", t))
    if isinstance(arguments.get("text"), str):
        fields.append(("input.text", arguments["text"]))
    for at, text in fields:
        for i, ch in enumerate(text):
            if refused_at(text, i):
                cp = f"U+{ord(ch):04X}"
                return {"error": "hidden_character", "at": at, "code_point": cp,
                        "message": f"{at} holds a hidden character ({cp}); write it without one"}
    return None


SCHEMAS = {
    "memory_search": ({}, {"words": "string", "kind": "string", "topics": "strings",
                           "title": "string", "scope": "string"}),
    "memory_read": ({"id": "string"}, {}),
    "memory_write": ({"title": "string", "text": "string"},
                     {"id": "string", "revision": "revision", "scope": "string",
                      "kind": "string", "summary": "string_or_null", "topics": "strings"}),
    "memory_forget": ({"id": "string", "revision": "revision"}, {}),
    "memory_versions": ({"id": "string"}, {}),
}


def type_ok(kind, value):
    if kind == "string":
        return isinstance(value, str)
    if kind == "string_or_null":
        return value is None or isinstance(value, str)
    if kind == "strings":
        return isinstance(value, list) and all(isinstance(v, str) for v in value)
    if kind == "revision":
        return isinstance(value, int) and not isinstance(value, bool) and value >= 1
    raise AssertionError(kind)


class Refused(Exception):
    def __init__(self, error, **fields):
        super().__init__(error)
        self.value = {"error": error, **fields}


def invalid(message):
    return Refused("invalid", message=message)


class Model:
    """One host, its store and one caller, as a vector's state gives them."""

    def __init__(self, host, state):
        self.host = host
        self.limits = host["limits"]
        self.state = copy.deepcopy(state)
        self.caller = self.state.pop("caller")
        self.seen = []
        self.audit = []
        self.content = []

    # MemoryHost
    def reads(self, m):
        return m["scope"] in self.caller["reads"] and m["id"] not in self.caller.get("cannot_read", [])

    def right(self, scope):
        return self.caller.get("writes", {}).get(scope, "refused")

    def resolve(self, text):
        return self.caller.get("aliases", {}).get(text, text)

    def source(self, memory_id):
        raw = ("memory:" + memory_id).encode("utf-8")[: self.limits["source_bytes"]]
        return raw.decode("utf-8", errors="ignore")

    def saw(self, memories):
        for m in memories:
            if m["exposures"]:
                s = self.source(m["id"])
                if s not in self.seen:
                    self.seen.append(s)

    def exposed(self):
        return sorted(set(self.caller.get("exposed", [])) | set(self.seen))

    def do_audit(self, action, scope, target):
        if self.caller.get("audit_fails"):
            raise Refused("failed", message="The change could not be audited, so it was not made.",
                          shown=list(self.content))
        self.audit.append([action, scope, target])

    def new_id(self):
        return self.state["next_ids"].pop(0)

    def new_proposal_id(self):
        return self.state["next_proposals"].pop(0)

    def diff(self, scope, memory_id, old, new):
        # The host's own path of the memory (its file, for a store of files), from its template.
        path = self.host["diff_path"].replace("{scope}", scope).replace("{id}", memory_id)
        self.content.append({"type": "diff", "path": path, "oldText": old, "newText": new})

    def ask(self):
        """The person's answer to an `ask` right, given while the call waits."""
        if self.caller.get("answer") != "allow":
            raise Refused("declined", message="The person declined the change; nothing was done.",
                          shown=list(self.content))

    # MemoryStore
    def find(self, memory_id):
        for m in self.state["memories"]:
            if m["id"] == memory_id and self.reads(m):
                return m
        raise Refused("not_found", message=NOT_FOUND)

    def marks(self, held):
        marks = set(self.exposed())
        if not self.caller.get("in_person"):
            marks |= set(held)
        return sorted(marks)

    def check_record(self, kind, title, summary, topics, text):
        lim = self.limits

        def named(s):
            return (s.strip() != "" and len(s.encode()) <= lim["name_bytes"]
                    and not any(unicodedata.category(c) == "Cc" for c in s))

        if kind not in self.host["kinds"]:
            raise invalid("A kind is one of " + ", ".join(self.host["kinds"]) + ".")
        if not named(title):
            raise invalid(f"A title is one line of 1 to {lim['name_bytes']} bytes.")
        if summary is not None and (summary.strip() == "" or len(summary.encode()) > lim["summary_bytes"]
                                    or any(unicodedata.category(c) == "Cc" for c in summary)):
            raise invalid(f"A summary is one line of 1 to {lim['summary_bytes']} bytes.")
        if len(topics) > lim["topics"] or not all(named(t) for t in topics):
            raise invalid("Topics are names in bounds.")
        if text.strip() == "" or len(text.encode()) > lim["text_bytes"] or "\0" in text:
            raise invalid(f"A text is 1 to {lim['text_bytes']} bytes.")

    def proposals_in(self, scope):
        return sum(1 for p in self.state["proposals"] if p["scope"] == scope)

    def check_proposal_room(self, scope):
        if self.proposals_in(scope) >= self.limits["proposals"]:
            raise Refused("full", message="Too many proposals wait in this scope.")

    # Tools
    def call(self, tool, args):
        if tool not in SCHEMAS:
            raise invalid(f"There is no tool {tool}.")
        required, optional = SCHEMAS[tool]
        if not isinstance(args, dict):
            raise invalid("The input is an object.")
        for key in args:
            if key not in required and key not in optional:
                raise invalid(f"input.{key} is not a property of {tool}.")
        for key, kind in required.items():
            if key not in args:
                raise invalid(f"input.{key} is required.")
        for key, value in args.items():
            if not type_ok(required.get(key) or optional.get(key), value):
                raise invalid(f"input.{key} has the wrong type.")
        return getattr(self, tool)(args)

    def memory_search(self, args):
        if len(args.get("words", "").encode()) > self.limits["query_bytes"]:
            raise invalid(f"A search asks for at most {self.limits['query_bytes']} bytes.")
        query = dict(args)
        if "scope" in query:
            query["scope"] = self.resolve(query["scope"])
        readable = [m for m in self.state["memories"] if self.reads(m)]
        ranked = rank(readable, query)
        hits = ranked[: self.limits["search_results"]]
        self.saw(hits)
        return {"memories": [{"id": m["id"], "scope": m["scope"], "kind": m["kind"],
                              "title": m["title"], "summary": m["summary"], "topics": m["topics"],
                              "revision": m["revision"], "updated_ms": m["updated_ms"],
                              "exposed": bool(m["exposures"])} for m in hits],
                "total": len(ranked)}

    @staticmethod
    def view(m):
        return {"id": m["id"], "scope": m["scope"], "kind": m["kind"], "title": m["title"],
                "summary": m["summary"], "topics": m["topics"], "text": m["text"],
                "revision": m["revision"], "created_ms": m["created_ms"],
                "updated_ms": m["updated_ms"], "updated_by": m["updated_by"],
                "exposed": bool(m["exposures"]), "exposures": m["exposures"]}

    def memory_read(self, args):
        m = self.find(args["id"])
        self.saw([m])
        return self.view(m)

    def memory_versions(self, args):
        m = self.find(args["id"])
        prior = self.state["versions"].get(m["id"], [])
        self.saw([m])
        self.saw(prior)
        return {"id": m["id"], "revision": m["revision"],
                "versions": [{"revision": v["revision"], "title": v["title"], "summary": v["summary"],
                              "topics": v["topics"], "text": v["text"], "updated_ms": v["updated_ms"],
                              "updated_by": v["updated_by"], "exposed": bool(v["exposures"]),
                              "exposures": v["exposures"]} for v in prior]}

    def memory_write(self, args):
        problem = hidden_problem(args)
        if problem:
            raise Refused(**{"error": problem.pop("error")}, **problem)
        has_id, has_rev = "id" in args, "revision" in args
        if has_id and not has_rev:
            raise invalid("input.revision is required with input.id.")
        if has_rev and not has_id:
            raise invalid("input.revision is only for a change to input.id.")
        title, text = args["title"], args["text"]
        summary, topics = args.get("summary"), args.get("topics", [])
        if has_id:
            current = self.find(args["id"])
            if "scope" in args and self.resolve(args["scope"]) != current["scope"]:
                raise invalid("A memory keeps its scope.")
            if "kind" in args and args["kind"] != current["kind"]:
                raise invalid("A memory keeps its kind.")
            scope, kind = current["scope"], current["kind"]
        else:
            current = None
            scope = self.resolve(args["scope"]) if "scope" in args else self.caller["default_scope"]
            kind = args.get("kind", "memory")
        right = self.right(scope)
        if right == "refused":
            raise Refused("forbidden", message=f"You may not change what is kept in {scope}.")
        if current is not None and args["revision"] != current["revision"]:
            raise Refused("stale", revision=current["revision"],
                          message=f"The memory changed since it was read, so nothing was saved: it is at "
                                  f"revision {current['revision']}. Read it again and make the change "
                                  f"from what it holds now.")
        self.check_record(kind, title, summary, topics, text)
        held = current["exposures"] if current else []
        marks = self.marks(held)
        now = self.state["now_ms"]
        by = self.caller["by"]
        if right == "propose":
            self.check_proposal_room(scope)
            proposal_id = self.new_proposal_id()
            self.do_audit("memory.proposed", scope, proposal_id)
            self.state["proposals"].append({
                "proposal": proposal_id, "scope": scope, "kind": kind,
                "target": current["id"] if current else None,
                "base": current["revision"] if current else None, "forget": False,
                "title": title, "summary": summary, "topics": topics, "text": text,
                "exposures": marks, "by": by, "created_ms": now})
            self.diff(scope, current["id"] if current else proposal_id,
                      current["text"] if current else None, text)
            return {"outcome": "proposed", "proposal": proposal_id,
                    "id": current["id"] if current else None, "scope": scope}
        if current is None:
            in_scope = sum(1 for m in self.state["memories"] if m["scope"] == scope)
            if in_scope >= self.limits["scope_entries"]:
                raise Refused("full", message="This scope is full, so nothing was kept: forget something first.")
            memory_id = self.new_id()
            if right == "ask":
                self.diff(scope, memory_id, None, text)
                self.ask()
            self.do_audit("memory.write", scope, memory_id)
            record = {"id": memory_id, "scope": scope, "kind": kind, "title": title, "summary": summary,
                      "topics": topics, "text": text, "revision": 1, "created_ms": now,
                      "updated_ms": now, "updated_by": by, "exposures": marks}
            self.state["memories"].append(record)
            self.state["memories"].sort(key=id_key)
            if right == "write":
                self.diff(scope, memory_id, None, text)
            return {"outcome": "kept", "id": memory_id, "scope": scope, "revision": 1}
        if right == "ask":
            self.diff(scope, current["id"], current["text"], text)
            self.ask()
        self.do_audit("memory.write", scope, current["id"])
        if current["exposures"] and not marks:
            self.do_audit("memory.mark_cleared", scope, current["id"])
        prior = copy.deepcopy(current)
        kept = self.state["versions"].setdefault(current["id"], [])
        kept.insert(0, prior)
        del kept[self.limits["versions"]:]
        if not kept:
            del self.state["versions"][current["id"]]
        current.update({"title": title, "summary": summary, "topics": topics, "text": text,
                        "revision": current["revision"] + 1, "updated_ms": now, "updated_by": by,
                        "exposures": marks})
        if right == "write":
            self.diff(scope, current["id"], prior["text"], text)
        return {"outcome": "kept", "id": current["id"], "scope": scope, "revision": current["revision"]}

    def memory_forget(self, args):
        current = self.find(args["id"])
        scope = current["scope"]
        right = self.right(scope)
        if right == "refused":
            raise Refused("forbidden", message=f"You may not change what is kept in {scope}.")
        if args["revision"] != current["revision"]:
            raise Refused("stale", revision=current["revision"],
                          message=f"The memory changed since it was read, so nothing was forgotten: it is "
                                  f"at revision {current['revision']}.")
        forgets = current["kind"] in self.host["forgets"]
        if right == "propose":
            self.check_proposal_room(scope)
            proposal_id = self.new_proposal_id()
            self.do_audit("memory.proposed", scope, proposal_id)
            self.state["proposals"].append({
                "proposal": proposal_id, "scope": scope, "kind": current["kind"],
                "target": current["id"], "base": current["revision"], "forget": True,
                "title": current["title"], "summary": current["summary"], "topics": [], "text": "",
                "exposures": self.marks([]), "by": self.caller["by"], "created_ms": self.state["now_ms"]})
            if forgets:
                self.diff(scope, current["id"], current["text"], "")
            return {"outcome": "proposed", "proposal": proposal_id, "id": current["id"], "scope": scope}
        if right == "ask":
            if forgets:
                self.diff(scope, current["id"], current["text"], "")
            self.ask()
        self.do_audit("memory.forget", scope, current["id"])
        self.state["memories"].remove(current)
        if forgets:
            self.state["versions"].pop(current["id"], None)
            if right == "write":
                self.diff(scope, current["id"], current["text"], "")
            return {"outcome": "forgotten", "id": current["id"]}
        current["updated_ms"] = self.state["now_ms"]
        current["updated_by"] = self.caller["by"]
        self.state["retired"].append(current)
        return {"outcome": "retired", "id": current["id"]}


def run_tool_case(host, case):
    model = Model(host, case["state"])
    try:
        outcome = {"result": model.call(case["call"]["tool"], case["call"]["arguments"])}
    except Refused as refused:
        value = dict(refused.value)
        # An `ask` showed its diff on the permission card before a decline or a failed audit; any
        # other refusal shows nothing.
        shown = value.pop("shown", [])
        outcome = {"error": value}
        # A refused call changes nothing.
        model = Model(host, case["state"])
        model.content = shown
    after = dict(model.state)
    caller_after = model.exposed()
    return outcome, after, caller_after, model.content, model.audit


def merge_host(base, override):
    host = copy.deepcopy(base)
    for key, value in (override or {}).items():
        if key == "limits":
            host["limits"].update(value)
        else:
            host[key] = value
    return host


def check_file(path):
    doc = json.loads(path.read_text(encoding="utf-8"))
    failures = 0
    for case in doc["cases"]:
        problems = []
        if "call" in case:
            host = merge_host(doc["host"], case.get("host"))
            outcome, after, exposed, content, audit = run_tool_case(host, case)
            expect = case["expect"]
            before = {k: v for k, v in case["state"].items() if k != "caller"}
            if "result" in expect:
                if outcome.get("result") != expect["result"]:
                    problems.append(f"result {outcome}")
            else:
                got = outcome.get("error")
                if got is None or any(got.get(k) != v for k, v in expect["error"].items()):
                    problems.append(f"error {outcome}")
            if expect.get("state", before) != after:
                problems.append(f"state {json.dumps(after, ensure_ascii=False)}")
            if expect.get("caller_exposed", sorted(case["state"]["caller"].get("exposed", []))) != exposed:
                problems.append(f"caller_exposed {exposed}")
            if expect.get("tool_call_content", []) != content:
                problems.append(f"tool_call_content {content}")
            if expect.get("audit", []) != audit:
                problems.append(f"audit {audit}")
        elif "rank" in case:
            got = [m["id"] for m in rank(case["memories"], case["rank"])]
            if got != case["expect"]:
                problems.append(f"order {got}")
        elif "words_of" in case:
            if words(case["words_of"]) != case["expect"]:
                problems.append(f"words {words(case['words_of'])}")
        elif "block" in case:
            b = case["block"]
            text, shown, not_shown, marked = summaries_block(case["memories"], b["scopes"], b["lead"],
                                                             b["fence"], b["budget"])
            e = case["expect"]
            if (text != e["text"] or shown != e["shown"] or not_shown != e["not_shown"]
                    or marked != e["marked_not_shown"]):
                problems.append(f"block {text!r} {shown} {not_shown} {marked}")
            if text is not None and len(text.encode("utf-8")) != e["bytes"]:
                problems.append(f"bytes {len(text.encode('utf-8'))}")
        elif "hidden" in case:
            got = hidden_problem(case["hidden"])
            want = case["expect"]
            if (got is None) != (want is None) or (want and any(got.get(k) != v for k, v in want.items())):
                problems.append(f"hidden {got}")
        elif "fence" in case:
            f = case["fence"]
            got = fence(f["name"], f["tool"], f["value"], f.get("result_chars"))
            if got != case["expect"]:
                problems.append(f"fence {got!r}")
        else:
            problems.append("unknown case shape")
        if problems:
            failures += 1
            print(f"FAIL {path.name} {case['name']}: " + "; ".join(problems))
    return failures, len(doc["cases"])


def main():
    root = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else pathlib.Path(__file__).resolve().parent.parent / "vectors" / "memory"
    failures = total = 0
    for path in sorted(root.glob("*.json")):
        f, n = check_file(path)
        failures += f
        total += n
        print(f"{path.name}: {n - f}/{n}")
    print(f"{total - failures}/{total} cases pass")
    return failures


if __name__ == "__main__":
    sys.exit(main())
