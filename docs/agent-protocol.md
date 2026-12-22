# Agent session protocol v0.1

Start `pinkybit agent FILE` with a valid program. Send one UTF-8 JSON object per line on stdin. Each line receives a flushed JSON response on stdout. A client can keep the process alive. Initial compilation errors go to stderr with exit status 2. Malformed commands inside a session return a failed response and leave the session open.

The envelope contains `ok`, `revision` and either `result` or `diagnostic`. A revision is the lowercase SHA-256 digest of the complete source bytes. Include the last observed `revision` string at the request's top level for optimistic concurrency. If omitted, the operation targets the current session snapshot. A mismatch returns `E_STALE`. Sessions never watch or write the original file. A client persisting changes should check the file revision separately.

## Operations

| Request action | Fields and result |
|---|---|
| `list_symbols` | Sorted function names and revision |
| `get_source` | Complete current source in `result.source` |
| `inspect_symbol` | `target` returns the declared signature, byte locations, contract text, callers, dependencies, effects and storage estimates |
| `inspect_callers`, `inspect_dependencies` | `target` returns direct caller or callee names, including contract calls. Dependencies may include builtins |
| `explain_type`, `inspect_effects`, `inspect_memory` | `target` returns the signature, transitive I/O set or local and frame counts respectively |
| `rename_symbol` | `target`, `new_name`. Changes the function declaration and resolved calls, including recursion. Rejects main, collisions, reserved builtin names and invalid identifiers |
| `create_function` | `source` with exactly one function. Appends it between newlines |
| `replace_function` | `target`, `source` with a single same-named function. Replaces the span from fn through the closing brace. Outer trivia in the replacement is ignored |
| `validate_change` | `edits` array of one or more rename, create or replace objects. Checks a candidate without applying it |
| `apply_transaction` | Same input, atomically switches the session to the checked snapshot |
| `rollback_change` | Restores the preceding applied snapshot once. No redo or persistent history |

By default replacement requires unchanged parameter names, types, return type and exact predicate expression text in order. Set `preserve_contracts` to false for an intentional interface change. Preserving predicate text cannot guarantee the behavior of functions mentioned in a predicate. All edits in a batch target the base revision. Overlapping spans are an error. Mutually dependent creations can be checked together.

A standalone edit applies immediately after the same validation as a batch. The response includes `applied`, `candidate_revision`, `checks`, `affected` and `reused`. Affected names cover edit targets, rename destinations, direct callers of renamed or replaced functions, creations and changes in inferred effects. This list does not predict every downstream behavior change. Reuse refers to cached function-local checking. Effects are recomputed. The checks do not execute tests, contracts or native code.

Use the optional top-level Boolean `compact` on JSON edits and validation requests to replace the potentially large `reused` list with `reused_count`. This keeps errors intact and leaves read-only queries unchanged. Reuse requires identical source bytes for the function and matching signatures for its direct dependencies. A shifted function keeps its cached facts with rebased call locations.

The compact request `rename OLD NEW` is an unguarded standalone rename with compact output. The JSON form supports revision checks and batching. For example, run the following against `examples/invoice.pb` in one session.

```jsonl
{"action":"list_symbols"}
{"action":"validate_change","edits":[{"action":"rename_symbol","target":"total","new_name":"due"}]}
{"action":"apply_transaction","edits":[{"action":"rename_symbol","target":"total","new_name":"due"},{"action":"create_function","source":"fn net(x: int) -> int { return due(x); }"}]}
{"action":"inspect_callers","target":"due"}
{"action":"rollback_change"}
{"action":"replace_function","target":"total","source":"fn total(cents: int) -> int { return max(0, cents - discount(cents)); }"}
{"action":"get_source"}
```

## Error locations

A span is a zero-based, half-open UTF-8 byte interval. `0..0` may denote a request or global error. Compiler diagnostics include a stable code, message, span, optional symbol, expected/actual fields and an optional repair. For `E_IMMUTABLE` a local declaration may carry the candidate replacement `let` → `var`. Confirm the old text and recheck the change before adopting it.

For invalid replacement syntax, `origin.kind` is `fragment` and `origin.edit` indexes the submitted edits from zero. When the assembled program fails checking, the origin is `candidate`. Its offsets refer to the provisional text after applying all nonoverlapping changes, while the envelope revision still identifies the unchanged base. Never apply candidate byte positions to the old source blindly.

Examples of failures include `E_REQUEST` for invalid commands or duplicate fields, `E_SYMBOL` for unknown functions, `E_OVERLAP`, `E_CONTRACT_CHANGE`, `E_TYPE`, `E_CONTRACT_EFFECT` and `E_UNDO`. Native failures use `PINKYBIT_RUNTIME_*` codes with the enclosing symbol, message and source span on stderr. There is one diagnostic per failure.
