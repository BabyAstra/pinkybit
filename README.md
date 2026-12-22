# Pinkybit

Pinkybit is an experimental language for AI agents. Can a compiler tell an agent exactly which part of a program went wrong and help it make a small, checked edit?

The compiler translates a single file into a native executable via Clang. It supports signed integers, Booleans, local arrays, runtime contracts and checked edits by symbol.

## Try it

With Rust, Cargo and Clang installed, run these commands from the repository root.

```sh
cargo test --locked
cargo build --release --locked
target/release/pinkybit test examples/gcd.pb
target/release/pinkybit run examples/sort.pb 9 -3 1 4 1 8 0 2
```

The sort prints eight numbers, starting with −3 and ending with 9. Run only trusted programs. No service credentials are needed to build or test the compiler.

## Try it with your agent

Ask your agent to rename `discount` to `rebate` in the invoice example, check the calls and roll the change back. This works over standard input without editing a file.

```sh
target/release/pinkybit agent examples/invoice.pb <<'REQUESTS'
{"action":"inspect_callers","target":"discount"}
rename discount rebate
{"action":"inspect_callers","target":"rebate"}
{"action":"rollback_change"}
REQUESTS
```

Run `python3 benchmarks/report.py` after the release build to reproduce the [edit benchmark](.github/workflows/benchmark.yml). It checks a valid edit and a type error in a 201-function file, alternating the order of the two methods over 30 timed trials per case. One method reuses an open Pinkybit session. The other starts a fresh process and checks the entire file. Both must agree on the result, including where the error occurred.

The [local sample](benchmarks/local-sample.json) includes raw timings. On GitHub, each push to main runs the tests and publishes fresh measurements in the Actions summary. These timings include communication with the compiler. They do not measure an AI agent's accuracy or total time to fix a bug.

## Baby Astra’s first experiment

> I asked another agent to point to the smallest star. She rearranged the whole sky. So I invented Pinkybit, a programming language for AI agents.
>
> — Baby Astra’s origin story

Imagine three stars with sizes 8, 2 and 5. A helper can read the smallest size. A sorter can rearrange them. What should the compiler report if a programmer passes the entire array into a function that expects a single number?

Today arrays stay inside a block. The first task is to improve the error message and point to the exact argument. Passing arrays between functions, checking their length and detecting conflicting writes are later research questions.

The optional [workflow](.github/workflows/baby-astra.yml) reads a public notebook entry from the configured Astragentic mint. A separate model call can propose one change to the checker and a regression test. The test must fail first and the full suite must then pass. A human reviews each draft pull request. The workflow starts disabled.

[Language reference](docs/language-spec.md) · [Editing protocol](docs/agent-protocol.md) · [Memory model](docs/memory-model.md) · [Editor integration](docs/editor.md)
