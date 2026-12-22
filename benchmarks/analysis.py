#!/usr/bin/env python3
"""Compare Pinkybit agent validation roundtrips with fresh static checks."""

import argparse
import hashlib
import json
import math
import platform
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
FUNCTION_COUNT = 200
TARGET = "work_0100"


def digest(source):
    return hashlib.sha256(source.encode()).hexdigest()


def program():
    functions = {
        f"work_{i:04d}": f"fn work_{i:04d}(x: int) -> int {{ return x + 1; }}"
        for i in range(FUNCTION_COUNT)
    }
    original_function = functions[TARGET]
    source = "\n".join([*functions.values(), "fn main() -> int { return 0; }"]) + "\n"
    expected_reuse = (set(functions) - {TARGET}) | {"main"}
    return source, original_function, expected_reuse


def case(source, original_function, expression):
    replacement = original_function.replace("x + 1", expression)
    candidate = source.replace(original_function, replacement)
    # Equal widths keep byte offsets stable for every unchanged function.
    assert len(candidate.encode()) == len(source.encode())
    request = {
        "action": "validate_change",
        "edits": [
            {
                "action": "replace_function",
                "target": TARGET,
                "source": replacement,
                "preserve_contracts": True,
            }
        ],
    }
    return candidate, json.dumps(request) + "\n"


def agent_roundtrip(agent, request):
    start = time.perf_counter_ns()
    agent.stdin.write(request)
    agent.stdin.flush()
    line = agent.stdout.readline()
    if not line:
        raise RuntimeError("The agent ended without a response")
    response = json.loads(line)
    return time.perf_counter_ns() - start, response


def fresh_check(compiler, source):
    start = time.perf_counter_ns()
    checked = subprocess.run(
        [compiler, "check", "-"],
        input=source,
        text=True,
        capture_output=True,
        timeout=30,
    )
    response = json.loads(checked.stdout if checked.returncode == 0 else checked.stderr)
    return time.perf_counter_ns() - start, checked.returncode, response


def verify(name, source, revision, expected_reuse, agent_result, fresh_code, fresh_result):
    assert agent_result["revision"] == revision, "Validation changed the base revision"
    if name == "valid":
        assert agent_result["ok"] and fresh_code == 0
        assert fresh_result == {"ok": True, "functions": FUNCTION_COUNT + 1}
        result = agent_result["result"]
        assert result["applied"] is False
        assert result["candidate_revision"] == digest(source)
        assert len(result["reused"]) == FUNCTION_COUNT
        assert set(result["reused"]) == expected_reuse
        assert result["affected"] == [TARGET]
        assert result["checks"] == ["parse", "types", "effects"]
    else:
        assert not agent_result["ok"] and fresh_code == 2
        diagnostic = agent_result["diagnostic"].copy()
        assert diagnostic.pop("origin") == {"kind": "candidate"}
        assert diagnostic == fresh_result, "Static diagnostics differ"
        assert diagnostic["code"] == "E_TYPE"
        assert diagnostic["symbol"] == TARGET
        assert diagnostic["expected"] == "int" and diagnostic["actual"] == "bool"
        span = diagnostic["span"]
        assert source.encode()[span["start"] : span["end"]] == b"false"


def summarize(samples_ns):
    ordered = sorted(samples_ns)
    return {
        "median_ms": statistics.median(samples_ns) / 1e6,
        "p95_ms": ordered[math.ceil(0.95 * len(ordered)) - 1] / 1e6,
        "min_ms": ordered[0] / 1e6,
        "max_ms": ordered[-1] / 1e6,
        "samples_ms": [sample / 1e6 for sample in samples_ns],
    }


def benchmark(compiler, runs):
    source, original_function, expected_reuse = program()
    revision = digest(source)
    cases = {
        "valid": case(source, original_function, "x + 2"),
        "type_error": case(source, original_function, "false"),
    }
    timings = {
        name: {"agent_validate_change": [], "fresh_check": []}
        for name in cases
    }
    with tempfile.TemporaryDirectory(prefix="pinkybit-analysis-") as directory:
        path = Path(directory) / "base.pb"
        path.write_text(source)
        with subprocess.Popen(
            [compiler, "agent", path],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        ) as agent:
            try:
                # First pass warms the session and fresh process path.
                # Alternate case and execution order in recorded passes.
                for iteration in range(-1, runs):
                    names = list(cases) if iteration % 2 == 0 else list(reversed(cases))
                    for name in names:
                        candidate, request = cases[name]
                        if iteration % 2 == 0:
                            agent_ns, agent_result = agent_roundtrip(agent, request)
                            fresh_ns, fresh_code, fresh_result = fresh_check(compiler, candidate)
                        else:
                            fresh_ns, fresh_code, fresh_result = fresh_check(compiler, candidate)
                            agent_ns, agent_result = agent_roundtrip(agent, request)
                        verify(
                            name,
                            candidate,
                            revision,
                            expected_reuse,
                            agent_result,
                            fresh_code,
                            fresh_result,
                        )
                        if iteration >= 0:
                            timings[name]["agent_validate_change"].append(agent_ns)
                            timings[name]["fresh_check"].append(fresh_ns)
            finally:
                agent.stdin.close()
            assert agent.wait(timeout=30) == 0

    version = subprocess.check_output([compiler, "--version"], text=True).strip()
    return {
        "compiler": version,
        "environment": {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "python": platform.python_version(),
        },
        "workload": {
            "functions": FUNCTION_COUNT + 1,
            "source_bytes": len(source.encode()),
            "target": TARGET,
            "warmup_passes": 1,
            "samples_per_case_and_method": runs,
            "unchanged_functions_reused_on_valid_change": FUNCTION_COUNT,
            "replacements_preserve_byte_width": True,
            "static_success_and_diagnostics_match": True,
            "agent_diagnostic_origin": "candidate",
        },
        "measurements": {
            case_name: {method: summarize(samples) for method, samples in methods.items()}
            for case_name, methods in timings.items()
        },
        "scope": (
            "Static analysis wall-clock latency only. Agent measurements use an already "
            "started process and pre-serialized semantic change; fresh checks start a process "
            "and read the complete candidate source from stdin. Both include IPC and JSON "
            "response decoding. Results combine process, parsing, caching, and protocol costs; "
            "they do not isolate cache speed or measure native compilation."
        ),
    }


def main():
    if not __debug__:
        raise SystemExit("Benchmarks require correctness checks enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "target/release/pinkybit")
    parser.add_argument("--runs", type=int, default=30)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    if not args.compiler.is_file():
        parser.error("release compiler not found; run cargo build --release first")
    print(json.dumps(benchmark(args.compiler.resolve(), args.runs), indent=2))


if __name__ == "__main__":
    main()
