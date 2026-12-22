use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

const BASE: &str = "// fee(á) stays here\nfn fee(x: int) -> int requires x >= 0; ensures result >= 0; { return x; }\nfn total(fee: int) -> int { return fee(fee); }\nfn main() -> int { return total(10); }";

fn session(source: &str, lines: &[&str]) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.pb");
    std::fs::write(&path, source).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_pinkybit"))
        .arg("agent")
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{}", lines.join("\n")).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    let replies: Vec<Value> = String::from_utf8(result.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(replies.len(), lines.len());
    replies
}

#[test]
fn rename_tracks_only_function_references_and_rejects_stale_requests() {
    let r = session(
        BASE,
        &[
            r#"{"action":"inspect_symbol","target":"fee"}"#,
            r#"{"action":"validate_change","edits":[{"action":"rename_symbol","target":"fee","new_name":"cost"}]}"#,
            "rename fee cost",
            r#"{"action":"get_source"}"#,
            r#"{"action":"rollback_change","revision":"stale"}"#,
            r#"{"action":"inspect_dependencies","target":"total"}"#,
            r#"{"action":"rollback_change"}"#,
            r#"{"action":"rollback_change"}"#,
        ],
    );
    assert_eq!(r[0]["result"]["callers"], json!(["total"]));
    assert_eq!(r[1]["result"]["applied"], false);
    assert_eq!(r[1]["revision"], r[0]["revision"]);
    assert_eq!(r[1]["result"]["candidate_revision"], r[2]["revision"]);
    assert_ne!(r[2]["revision"], r[0]["revision"]);
    assert_eq!(
        r[3]["result"]["source"],
        BASE.replace("fn fee(", "fn cost(")
            .replace("return fee(", "return cost(")
    );
    assert_eq!(r[4]["diagnostic"]["code"], "E_STALE");
    assert_eq!(r[5]["result"], json!(["cost"]));
    assert_eq!(r[6]["revision"], r[0]["revision"]);
    assert_eq!(r[7]["diagnostic"]["code"], "E_UNDO");
}

#[test]
fn bad_edits_never_publish_partial_results_or_consume_undo() {
    let r = session(
        BASE,
        &[
            r#"{"action":"rename_symbol","target":"total","new_name":"sum"}"#,
            r#"{"action":"apply_transaction","edits":[{"action":"rename_symbol","target":"sum","new_name":"value"},{"action":"create_function","source":"fn bad() -> int { return true; }"}]}"#,
            r#"{"action":"replace_function","target":"fee","source":"fn fee(x: int) -> int { return x; }"}"#,
            r#"{"action":"replace_function","target":"sum","source":"fn sum("}"#,
            r#"{"action":"apply_transaction","edits":[{"action":"rename_symbol","target":"sum","new_name":"sum1"},{"action":"rename_symbol","target":"sum","new_name":"sum2"}]}"#,
            r#"{"action":"rename_symbol","target":"sum","target":"fee","new_name":"other"}"#,
            r#"{"action":"apply_transaction","edits":[{"action":"rename_symbol","target":"sum","target":"fee","new_name":"other"}]}"#,
            r#"{"action":"rollback_change","edits":[]}"#,
            r#"{"action":"rollback_change","revision":null}"#,
            "{",
            r#"{"action":"rollback_change"}"#,
            r#"{"action":"get_source"}"#,
        ],
    );
    assert_eq!(r[0]["ok"], true);
    for (reply, code) in r[1..10].iter().zip([
        "E_TYPE",
        "E_CONTRACT_CHANGE",
        "E_PARSE_EXPECTED",
        "E_OVERLAP",
        "E_REQUEST",
        "E_REQUEST",
        "E_REQUEST",
        "E_REQUEST",
        "E_REQUEST",
    ]) {
        assert_eq!(reply["diagnostic"]["code"], code, "{reply}");
        assert_eq!(reply["revision"], r[0]["revision"]);
    }
    assert_eq!(r[1]["diagnostic"]["origin"]["kind"], "candidate");
    assert_eq!(
        r[3]["diagnostic"]["origin"],
        json!({"kind":"fragment","edit":0})
    );
    assert_eq!(r[10]["ok"], true);
    assert_eq!(r[11]["result"]["source"], BASE);
}

#[test]
fn mutually_dependent_creations_are_checked_together() {
    let r = session(
        BASE,
        &[
            r#"{"action":"apply_transaction","edits":[{"action":"create_function","source":"fn a() -> int { return b(); }"},{"action":"create_function","source":"fn b() -> int { return a(); }"}]}"#,
            r#"{"action":"inspect_callers","target":"b"}"#,
            r#"{"action":"inspect_dependencies","target":"b"}"#,
        ],
    );
    assert_eq!(r[0]["ok"], true);
    assert_eq!(r[1]["result"], json!(["a"]));
    assert_eq!(r[2]["result"], json!(["a"]));
}

#[test]
fn unchanged_callers_get_new_transitive_effects_and_contract_checks() {
    let src="fn f() -> int {           return 1; } fn g() -> int { return f(); } fn main() -> int { return g(); }";
    let edit = r#"{"action":"replace_function","target":"f","source":"fn f() -> int { print(1); return 1; }"}"#;
    let r = session(
        src,
        &[
            edit,
            r#"{"action":"inspect_effects","target":"main"}"#,
            r#"{"action":"replace_function","target":"f","source":"fn f() -> int {           return 1; }"}"#,
            r#"{"action":"inspect_effects","target":"main"}"#,
        ],
    );
    assert_eq!(r[0]["result"]["reused"], json!(["g", "main"]));
    assert_eq!(r[0]["result"]["affected"], json!(["f", "g", "main"]));
    assert_eq!(r[1]["result"], json!(["stdout"]));
    assert_eq!(r[3]["result"], json!([]));
    let src = src.replace(
        "int { return g(); }",
        "int requires g() > 0; { return g(); }",
    );
    let r = session(&src, &[edit]);
    assert_eq!(r[0]["diagnostic"]["code"], "E_CONTRACT_EFFECT");
}

#[test]
fn array_expressions_preserve_calls_effects_and_rollback() {
    let src="fn f(x: int) -> int { print(x); return x; } fn main() -> int { var a = [f(1); 4]; a[f(0)] = f(3); let b = [f(0), f(1)]; return a[b[f(0)]] + len(a); }";
    let r = session(
        src,
        &[
            r#"{"action":"inspect_symbol","target":"main"}"#,
            "rename f probe",
            r#"{"action":"get_source"}"#,
            r#"{"action":"replace_function","target":"main","source":"fn main() -> int { let x = [1]; x[0] = 4; return x[0]; }"}"#,
            r#"{"action":"rollback_change"}"#,
            r#"{"action":"get_source"}"#,
        ],
    );
    assert_eq!(r[0]["result"]["memory"]["array_cells"], 6);
    assert_eq!(r[0]["result"]["effects"], json!(["stdout"]));
    assert_eq!(r[0]["result"]["dependencies"], json!(["f", "len"]));
    assert_eq!(r[2]["result"]["source"], src.replace("f(", "probe("));
    assert_eq!(r[3]["diagnostic"]["code"], "E_IMMUTABLE");
    assert_eq!(r[5]["result"]["source"], src);
}

#[test]
fn shifted_call_sites_are_rebased_for_renames_and_contract_errors() {
    // The edits first grow, then shrink a function before two cached calls.
    let src="fn f() -> int { return 1; }\nfn g() -> int requires f() > 0; { let a = [f()]; return a[0]; }\nfn main() -> int { return g(); }";
    let wider = "fn f() -> int { // naïve 🦀\n return 123; }";
    let grow = json!({"action":"replace_function","target":"f","source":wider}).to_string();
    let shrink = "fn f()->int{return 2;}";
    let reduce = json!({"action":"replace_function","compact":true,"target":"f","source":shrink})
        .to_string();
    let effect = "fn f() -> int { print(1); return 1; }";
    let impure = json!({"action":"replace_function","target":"f","source":effect}).to_string();
    let r = session(
        src,
        &[
            &grow,
            &impure,
            &reduce,
            "rename f sum",
            r#"{"action":"get_source"}"#,
            r#"{"action":"rollback_change"}"#,
            r#"{"action":"get_source"}"#,
        ],
    );
    assert_eq!(r[0]["result"]["reused"], json!(["g", "main"]));
    let candidate = src.replacen("fn f() -> int { return 1; }", effect, 1);
    let at = candidate.find("requires f").unwrap() + "requires ".len();
    assert_eq!(r[1]["diagnostic"]["code"], "E_CONTRACT_EFFECT");
    assert_eq!(r[1]["diagnostic"]["span"], json!({"start":at,"end":at+1}));
    assert_eq!(r[1]["revision"], r[0]["revision"]);
    assert_eq!(r[2]["result"]["reused_count"], 2);
    assert!(r[2]["result"].get("reused").is_none());
    let short = src.replacen("fn f() -> int { return 1; }", shrink, 1);
    assert_eq!(r[4]["result"]["source"], short.replace("f(", "sum("));
    assert_eq!(r[6]["result"]["source"], short);
}

#[test]
fn signature_changes_invalidate_direct_users_but_keep_unrelated_facts() {
    let src = "fn f() -> int { return 7; } fn g() -> bool { return f() == f(); } fn main() -> int { if g() { return 1; } return 0; }";
    let r = session(
        src,
        &[
            r#"{"action":"replace_function","target":"f","source":"fn f() -> bool { return false; }","preserve_contracts":false}"#,
            r#"{"action":"replace_function","target":"f","source":"fn f(n: int) -> bool { return false; }","preserve_contracts":false}"#,
            r#"{"action":"create_function","source":"fn other() -> int { return 4; }"}"#,
            r#"{"action":"rollback_change","compact":"false"}"#,
            r#"{"action":"rollback_change"}"#,
            r#"{"action":"inspect_symbol","target":"f"}"#,
        ],
    );
    assert_eq!(r[0]["result"]["reused"], json!(["main"]));
    assert_eq!(r[1]["diagnostic"]["code"], "E_ARITY");
    assert_eq!(r[1]["diagnostic"]["symbol"], "g");
    assert_eq!(r[1]["revision"], r[0]["revision"]);
    assert_eq!(r[2]["result"]["reused"], json!(["f", "g", "main"]));
    assert_eq!(r[3]["diagnostic"]["code"], "E_REQUEST");
    assert_eq!(r[4]["revision"], r[0]["revision"]);
    assert_eq!(r[5]["result"]["return"], "bool");
}
