use serde_json::Value;
use std::io::Write;
use std::process::{Command, Output, Stdio};

fn check(source: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pinkybit"))
        .args(["check", "-"])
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

fn valid(source: &str) {
    let output = check(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["ok"], true);
}

fn invalid(source: &str, code: &str) -> Value {
    let output = check(source);
    assert!(!output.status.success(), "expected {code}: {source}");
    let diagnostic: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(diagnostic["code"], code, "{source}");
    assert!(!diagnostic["message"].as_str().unwrap().is_empty());
    diagnostic
}

fn selection<'a>(source: &'a str, span: &Value) -> &'a str {
    let start = span["start"].as_u64().unwrap() as usize;
    let end = span["end"].as_u64().unwrap() as usize;
    &source[start..end]
}

#[test]
fn scoped_bindings_and_mutability() {
    valid("fn main() -> int { var n = 0; if true { let x = 1; n = x; } else { let x = 2; n = x; } let x = 3; while n < x { n = n + 1; } return n; }");
    for (body, code) in [
        ("if true { let x = 1; } return x;", "E_NAME"),
        (
            "if true { let x = 1; } else { return x; } return 0;",
            "E_NAME",
        ),
        ("while true { let x = 1; } return x;", "E_NAME"),
        ("let x = x; return x;", "E_NAME"),
        ("let x = 1; let x = 2; return x;", "E_BINDING"),
        ("let x = 1; if true { let x = 2; } return x;", "E_BINDING"),
        ("let result = 1; return 0;", "E_BINDING"),
        ("return result;", "E_NAME"),
    ] {
        invalid(&format!("fn main() -> int {{ {body} }}"), code);
    }
}

#[test]
fn diagnostics_have_utf8_byte_spans_and_applicable_repairs() {
    let source = "// café\nfn main() -> int { let x = 1; x = 2; return x; }";
    let diagnostic = invalid(source, "E_IMMUTABLE");
    assert_eq!(diagnostic["symbol"], "main");
    assert_eq!(selection(source, &diagnostic["span"]), "x = 2;");
    let repair = &diagnostic["repair"];
    assert_eq!(selection(source, &repair["span"]), "let");
    assert_eq!(repair["expected"], "let");
    assert_eq!(repair["replacement"], "var");
    let start = repair["span"]["start"].as_u64().unwrap() as usize;
    let end = repair["span"]["end"].as_u64().unwrap() as usize;
    let mut repaired = source.to_owned();
    repaired.replace_range(start..end, repair["replacement"].as_str().unwrap());
    valid(&repaired);

    let source = "fn f(x: int) -> int { x = 1; return x; } fn main() -> int { return f(0); }";
    let diagnostic = invalid(source, "E_IMMUTABLE");
    assert_eq!(diagnostic["symbol"], "f");
    assert!(diagnostic["repair"].is_null());
}

#[test]
fn global_signatures_support_forward_calls_and_reject_invalid_ones() {
    valid("fn main() -> int { return f(2); } fn f(n: int) -> int { if n == 0 { return 0; } else { return g(n - 1); } } fn g(n: int) -> int { return f(n); }");
    for (source, code) in [
        ("fn f() -> int { return 0; }", "E_ENTRY"),
        ("fn main(x: int) -> int { return x; }", "E_ENTRY"),
        ("fn main() -> bool { return true; }", "E_ENTRY"),
        (
            "fn main() -> int { return 0; } fn main() -> int { return 1; }",
            "E_DUP_FUNCTION",
        ),
        (
            "fn abs(x: int) -> int { return x; } fn main() -> int { return 0; }",
            "E_DUP_FUNCTION",
        ),
        ("fn main() -> int { return missing(); }", "E_FUNCTION"),
        (
            "fn f(x: int, x: bool) -> int { return 0; } fn main() -> int { return 0; }",
            "E_BINDING",
        ),
    ] {
        invalid(source, code);
    }
    let diagnostic = invalid("fn main() -> int { return min(1); }", "E_ARITY");
    assert_eq!(diagnostic["expected"], "2");
    assert_eq!(diagnostic["actual"], "1");
}

#[test]
fn contracts_check_scope_and_transitive_io_effects() {
    valid("fn positive(n: int) -> bool { return n > 0; } fn f(n: int) -> int requires positive(n); ensures positive(result); { return abs(n); } fn main() -> int { return f(2); }");
    invalid(
        "fn main() -> int requires result == 0; { return 0; }",
        "E_NAME",
    );
    invalid(
        "fn main() -> int ensures x == 0; { let x = 0; return x; }",
        "E_NAME",
    );
    let diagnostic = invalid(
        "fn main() -> int requires arg(0) == 0; { return 0; }",
        "E_CONTRACT_EFFECT",
    );
    assert_eq!(diagnostic["symbol"], "main");
    let source = "fn main() -> int ensures indirect(); { return 0; } fn indirect() -> bool { return helper(); } fn helper() -> bool { print(1); return indirect(); }";
    let diagnostic = invalid(source, "E_CONTRACT_EFFECT");
    assert_eq!(diagnostic["symbol"], "main");
    assert_eq!(selection(source, &diagnostic["span"]), "indirect");
    invalid(
        "fn f() -> bool { return arg(0) == 0; } fn main() -> int requires f(); { return 0; }",
        "E_CONTRACT_EFFECT",
    );
}

#[test]
fn boolean_types_and_return_analysis() {
    valid("fn f(x: bool) -> bool { return x != false && !false; } fn main() -> int { if f(true) { return 1; } else { return 0; } }");
    let source = "fn main() -> int { return true; }";
    let diagnostic = invalid(source, "E_TYPE");
    assert_eq!(diagnostic["expected"], "int");
    assert_eq!(diagnostic["actual"], "bool");
    assert_eq!(selection(source, &diagnostic["span"]), "true");
    for (source, code) in [
        (
            "fn main() -> int { if 1 { return 1; } return 0; }",
            "E_TYPE",
        ),
        ("fn main() -> int { assert(1); return 0; }", "E_TYPE"),
        ("fn main() -> int { return true + 1; }", "E_TYPE"),
        (
            "fn main() -> int { assert(1 == true); return 0; }",
            "E_TYPE",
        ),
        (
            "fn f(x: bool) -> int { return 1; } fn main() -> int { return f(0); }",
            "E_TYPE",
        ),
        ("fn main() -> int { if true { return 1; } }", "E_RETURN"),
        ("fn main() -> int { while false { return 1; } }", "E_RETURN"),
        (
            "fn main() -> int { if true { return 1; } else { return 2; } return 3; }",
            "E_UNREACHABLE",
        ),
    ] {
        invalid(source, code);
    }
}

#[test]
fn native_frame_budget_counts_parameters_bindings_and_expressions() {
    // One parameter, 170 argument-reading lets (three units each), one return
    // expression: exactly 512 units. Adding one more let requires 515 units.
    let with_bindings = |count| {
        let bindings: String = (0..count)
            .map(|i| format!("let v_{i} = arg({i});\n"))
            .collect();
        format!(
            "fn wide(n: int) -> int {{ {bindings} return n; }} fn main() -> int {{ return 0; }}"
        )
    };
    valid(&with_bindings(170));
    let diagnostic = invalid(&with_bindings(171), "E_FRAME_LIMIT");
    assert_eq!(diagnostic["symbol"], "wide");

    // A wide recursive function with values live across its recursive call used
    // to exhaust the native stack before the runtime call-depth check.
    let bindings: String = (0..4000)
        .map(|i| format!("let v_{i} = arg({i});\n"))
        .collect();
    let updates: String = (0..4000).map(|i| format!("acc = acc + v_{i};\n")).collect();
    let source = format!("fn recur(n: int) -> int {{ if n == 600 {{ return 0; }} {bindings} var acc = recur(n + 1); {updates} return acc; }} fn main() -> int {{ return recur(0); }}");
    let diagnostic = invalid(&source, "E_FRAME_LIMIT");
    assert_eq!(diagnostic["symbol"], "recur");
}

#[test]
fn arrays_are_local_initialized_and_budgeted() {
    for (body, code, location) in [
        (
            "let a = [0; 0]; return 1;",
            "E_ARRAY_SIZE",
            "let a = [0; 0];",
        ),
        ("var a = [0; 512]; return 1;", "E_FRAME_LIMIT", "0"),
        ("let a = [1, false]; return 1;", "E_TYPE", "false"),
        ("let a = [false; 2]; return 1;", "E_TYPE", "false"),
        ("let a = [a[0]]; return 0;", "E_NAME", "a[0]"),
        ("let a = [1]; return a[false];", "E_TYPE", "false"),
        ("var a = [1]; a[true] = 2; return 0;", "E_TYPE", "true"),
        ("var a = [1]; a[0] = false; return 0;", "E_TYPE", "false"),
        ("let a = 1; return a[0];", "E_ARRAY_REQUIRED", "a[0]"),
        (
            "var a = 1; a[0] = 1; return 0;",
            "E_ARRAY_REQUIRED",
            "a[0] = 1;",
        ),
        ("let a = 2; return len(a);", "E_ARRAY_REQUIRED", "a"),
        ("return len(1 + 1);", "E_ARRAY_REQUIRED", "1 + 1"),
        ("return len();", "E_ARITY", "len()"),
        ("var a = [1]; a = 3; return 0;", "E_ARRAY_VALUE", "a = 3;"),
        ("let a = [1]; let b = a; return 0;", "E_ARRAY_VALUE", "a"),
        ("let a = [1]; return abs(a);", "E_ARRAY_VALUE", "a"),
        ("let a = [1]; return a;", "E_ARRAY_VALUE", "a"),
        (
            "let a = [1]; assert(a == a); return 0;",
            "E_ARRAY_VALUE",
            "a",
        ),
        ("if true { let a = [1]; } return a[0];", "E_NAME", "a[0]"),
    ] {
        let source = format!("fn main() -> int {{ {body} }}");
        let d = invalid(&source, code);
        assert_eq!(selection(&source, &d["span"]), location, "{body}");
    }
    // A repeat count as large as usize must not overflow the frame calculation.
    let huge = format!(
        "fn main() -> int {{ var a = [1; {}]; return 0; }}",
        usize::MAX
    );
    invalid(&huge, "E_FRAME_LIMIT");
    valid("fn main() -> int { let a = [1; 509]; return 1; }");
    let source = "fn main() -> int { let a = [2]; a[0] = 5; return a[0]; }";
    let d = invalid(source, "E_IMMUTABLE");
    assert_eq!(selection(source, &d["span"]), "a[0] = 5;");
    assert_eq!(selection(source, &d["repair"]["span"]), "let");
    valid(&source.replacen("let", d["repair"]["replacement"].as_str().unwrap(), 1));
}
