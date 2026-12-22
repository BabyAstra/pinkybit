use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn pinkybit(args: &[&str], source: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pinkybit"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start Pinkybit");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(source.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn assert_stdout(output: Output, expected: &str) {
    assert!(
        output.status.success(),
        "unexpected failure: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn native_execution_orders_calls_and_skips_short_circuits() {
    let source = r#"
fn effect(value: int) -> int {
    print(value);
    return value;
}
fn bool_effect(value: int) -> bool {
    print(value);
    return value > 0;
}
fn pair(a: int, b: int) -> int
    requires a > 0;
    ensures result > a;
{
    return a + b;
}
fn switch(n: int) -> bool {
    print(n + 10);
    return n < 5;
}
fn main() -> int {
    let static = pair(effect(4), effect(9));
    let delta = effect(2) - effect(1);
    assert(true || (1 / 0 == 0));
    assert(!(false && (1 / 0 == 0)));
    assert(true || bool_effect(99));
    assert(!(false && bool_effect(98)));
    assert(bool_effect(3) && bool_effect(7));
    var i = 0;
    var sum = 0;
    while switch(i) {
        let value = i;
        sum = sum + value;
        i = i + 1;
    }
    return static + delta + sum + arg(0);
}
"#;
    assert_stdout(
        pinkybit(&["run", "-", "5"], source),
        "4\n9\n2\n1\n3\n7\n10\n11\n12\n13\n14\n15\n29\n",
    );
}

const TRAPS: &str = r#"
// Unicode comment: ž. Runtime locations must count source bytes.
fn recurse() -> int {
    return recurse();
}
fn needs_positive(n: int) -> int
    requires n > 0;
{
    return n;
}
fn checked_result(n: int) -> int
    ensures result > n;
{
    if n == 0 {
        return n;
    } else {
        return n + 1;
    }
}
fn main() -> int {
    let choice = arg(0);
    if choice == 1 { return 9223372036854775807 + 1; }
    if choice == 2 { return -9223372036854775808 - 1; }
    if choice == 3 { return 9223372036854775807 * 2; }
    if choice == 4 { return 1 / 0; }
    if choice == 5 { return 1 % 0; }
    if choice == 6 { return -9223372036854775808 / -1; }
    if choice == 7 { return -9223372036854775808 % -1; }
    if choice == 8 { return -(-9223372036854775808); }
    if choice == 9 { return abs(-9223372036854775808); }
    if choice == 10 { return needs_positive(0); }
    if choice == 11 { return checked_result(0); }
    if choice == 12 { assert(false); }
    if choice == 13 { return recurse(); }
    if choice == 14 { return arg(-1); }
    if choice == 15 { return min(max(-4, -5), -1); }
    if choice == 16 { return checked_result(3); }
    if choice == 17 { return -9223372036854775808 / 2; }
    if choice == 18 { print(99); return 0; }
    return arg(1);
}
"#;

fn execute(path: &Path, args: &[&str]) -> Output {
    Command::new(path)
        .args(args)
        .output()
        .expect("run native program")
}

#[cfg(unix)]
fn execute_with_closed_stdout(path: &Path, args: &[&str]) -> Output {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    let (writer, reader) = UnixStream::pair().unwrap();
    drop(reader);
    Command::new(path)
        .args(args)
        .stdout(Stdio::from(OwnedFd::from(writer)))
        .output()
        .expect("run native program with failed output stream")
}

fn assert_trap(output: Output, code: &str, symbol: &str, expression: &str) {
    assert!(!output.status.success(), "expected runtime trap {code}");
    let diagnostic: Value = serde_json::from_slice(&output.stderr).unwrap_or_else(|error| {
        panic!(
            "invalid runtime diagnostic: {error}: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    assert_eq!(diagnostic["code"], format!("PINKYBIT_RUNTIME_{code}"));
    assert_eq!(diagnostic["symbol"], symbol);
    assert!(!diagnostic["message"].as_str().unwrap().is_empty());
    let start = diagnostic["span"]["start"].as_u64().unwrap() as usize;
    let end = diagnostic["span"]["end"].as_u64().unwrap() as usize;
    assert!(start < end);
    assert_eq!(TRAPS.get(start..end), Some(expression));
    assert_eq!(Some(start), TRAPS.find(expression));
}

#[test]
fn native_runtime_traps_have_stable_codes_symbols_and_byte_spans() {
    let dir = tempfile::tempdir().expect("create fresh test directory");
    let path = dir.path().join("program");
    let build = pinkybit(&["build", "-", "-o", path.to_str().unwrap()], TRAPS);
    assert!(
        build.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    for (args, expected) in [
        (vec!["0", "-9223372036854775808"], "-9223372036854775808\n"),
        (vec!["0", "+9223372036854775807"], "9223372036854775807\n"),
        (vec!["0", "-000"], "0\n"),
        (vec!["15"], "-4\n"),
        (vec!["16"], "4\n"),
        (vec!["17"], "-4611686018427387904\n"),
    ] {
        assert_stdout(execute(&path, &args), expected);
    }
    for (args, code, symbol, expression) in [
        (vec![], "ARG", "main", "arg(0)"),
        (vec!["0"], "ARG", "main", "arg(1)"),
        (vec!["0", " 3"], "ARG", "main", "arg(1)"),
        (vec!["0", "9223372036854775808"], "ARG", "main", "arg(1)"),
        (vec!["0", "-9223372036854775809"], "ARG", "main", "arg(1)"),
        (vec!["1"], "OVERFLOW", "main", "9223372036854775807 + 1"),
        (vec!["2"], "OVERFLOW", "main", "-9223372036854775808 - 1"),
        (vec!["3"], "OVERFLOW", "main", "9223372036854775807 * 2"),
        (vec!["4"], "DIV_ZERO", "main", "1 / 0"),
        (vec!["5"], "DIV_ZERO", "main", "1 % 0"),
        (vec!["6"], "OVERFLOW", "main", "-9223372036854775808 / -1"),
        (vec!["7"], "OVERFLOW", "main", "-9223372036854775808 % -1"),
        (vec!["8"], "OVERFLOW", "main", "-(-9223372036854775808)"),
        (vec!["9"], "OVERFLOW", "main", "abs(-9223372036854775808)"),
        (vec!["10"], "PRECONDITION", "needs_positive", "n > 0"),
        (vec!["11"], "POSTCONDITION", "checked_result", "result > n"),
        (vec!["12"], "ASSERT", "main", "false"),
        (vec!["13"], "CALL_DEPTH", "recurse", "recurse"),
        (vec!["14"], "ARG", "main", "arg(-1)"),
    ] {
        assert_trap(execute(&path, &args), code, symbol, expression);
    }
    #[cfg(unix)]
    {
        assert_trap(
            execute_with_closed_stdout(&path, &["18"]),
            "OUTPUT",
            "main",
            "print(99);",
        );
        assert_trap(
            execute_with_closed_stdout(&path, &["16"]),
            "OUTPUT",
            "main",
            "main",
        );
    }
}

#[test]
fn language_tests_are_discovered_and_do_not_run_main() {
    assert_stdout(
        pinkybit(&["test", "-"], include_str!("../examples/gcd.pb")),
        "{\"ok\":true,\"passed\":2}\n",
    );
    for (source, code) in [
        ("fn main() -> int { return 1; }", "E_TEST"),
        (
            "fn test_io() -> bool { return arg(0)>0; } fn main() -> int { return 1; }",
            "E_TEST",
        ),
        (
            "fn test_false() -> bool { return false; } fn main() -> int { return 1; }",
            "PINKYBIT_RUNTIME_TEST",
        ),
    ] {
        let out = pinkybit(&["test", "-"], source);
        assert!(!out.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stderr).unwrap()["code"],
            code
        );
    }
}

#[test]
fn existing_build_outputs_are_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("existing");
    std::fs::write(&path, "original").unwrap();
    let out = pinkybit(
        &["build", "-", "-o", path.to_str().unwrap()],
        "fn main() -> int { return 1; }",
    );
    assert!(!out.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stderr).unwrap()["code"],
        "E_EXISTS"
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
}

#[test]
fn arrays_sequence_calls_check_indices_before_values_and_stay_local() {
    let source = r#"// é
fn log(x: int) -> int { print(x); return x; }
fn main() -> int {
    let perm = [log(1), log(0)];
    var a = [log(8); 2];
    a[log(arg(0))] = log(7);
    assert(len(a) == 2 && len(perm) == 2);
    assert(true || a[99] > 0);
    var i = 0;
    while i < 2 {
        var local = [i; 1];
        assert(local[0] == i);
        local[0] = 9;
        i = i + 1;
    }
    print(a[perm[log(0)]]);
    return a[log(arg(1))];
}"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arrays");
    assert_stdout(
        pinkybit(&["build", "-", "-o", path.to_str().unwrap()], source),
        "",
    );
    assert_stdout(execute(&path, &["0", "0"]), "1\n0\n8\n0\n7\n0\n8\n0\n7\n");
    for index in ["-9223372036854775808", "-1", "2", "9223372036854775807"] {
        for store in [true, false] {
            let (args, expr, prefix) = if store {
                ([index, "0"], "log(arg(0))", "1\n0\n8\n")
            } else {
                (["0", index], "log(arg(1))", "1\n0\n8\n0\n7\n0\n8\n")
            };
            let output = execute(&path, &args);
            assert!(!output.status.success());
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                format!("{prefix}{index}\n")
            );
            let d: Value = serde_json::from_slice(&output.stderr).unwrap();
            assert_eq!(d["code"], "PINKYBIT_RUNTIME_BOUNDS");
            assert_eq!(d["actual"], index.parse::<i64>().unwrap());
            assert_eq!(
                d["expected"],
                serde_json::json!({"min":0, "max_exclusive":2})
            );
            assert_eq!(d["symbol"], "main");
            assert_eq!(d["message"], format!("array index {index} outside [0, 2)"));
            let at = source.find(expr).unwrap();
            assert_eq!(
                d["span"],
                serde_json::json!({"start":at,"end":at+expr.len()})
            );
        }
    }
}

#[test]
fn native_sort_matches_reference_across_signed_extremes_and_duplicates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sort");
    assert_stdout(
        pinkybit(
            &["build", "-", "-o", path.to_str().unwrap()],
            include_str!("../examples/sort.pb"),
        ),
        "",
    );
    let mut cases = vec![
        [i64::MAX, 0, -1, i64::MIN, 42, 42, 0, i64::MAX],
        [42; 8],
        [7, 6, 5, 4, 3, 2, 1, 0],
        [-5, -4, -3, -2, -1, 0, 1, 2],
    ];
    let mut state = 17u64;
    for _ in 0..16 {
        cases.push(std::array::from_fn(|_| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            state as i64
        }));
    }
    for mut case in cases {
        let result = Command::new(&path)
            .args(case.map(|n| n.to_string()))
            .output()
            .unwrap();
        case.sort();
        assert_stdout(
            result,
            &case.iter().map(|n| format!("{n}\n")).collect::<String>(),
        );
    }
}
