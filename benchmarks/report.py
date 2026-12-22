"""Expose only checked medians as integers to the public benchmark job."""
import json
import os
from pathlib import Path

from analysis import ROOT, benchmark


def report(compiler):
    if not __debug__:
        raise SystemExit("Run with correctness assertions enabled")
    data = benchmark(compiler, 30)
    work = data["workload"]
    assert work["functions"] == 201 and work["static_success_and_diagnostics_match"]
    valid = data["measurements"]["valid"]
    values = [round(valid[name]["median_ms"] * 1000)
              for name in ("agent_validate_change", "fresh_check")]
    assert all(1 <= n <= 999999 for n in values)
    return data, values


if __name__ == "__main__":
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    results, (warm, fresh) = report((target / "release/pinkybit").resolve())
    raw = json.dumps(results, indent=2)
    print(raw)
    if os.environ.get("GITHUB_ACTIONS") == "true":
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
            print("### Pinkybit edit checks", file=summary)
            print(f"201 functions, 30 timed trials per case. Valid edit medians were {warm} µs "
                  f"in an open session and {fresh} µs with process startup. Both paths agreed "
                  "on the valid edit and the type error, including its location.", file=summary)
            print("\n```json\n" + raw + "\n```", file=summary)
        with open(os.environ["GITHUB_OUTPUT"], "a") as outputs:
            print(f"warm={warm}\nfresh={fresh}", file=outputs)
