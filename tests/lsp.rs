use serde_json::{json, Value};
use std::io::{BufRead, Cursor, Read, Write};
use std::process::{Command, Stdio};

const URI: &str = "file:///pinkybit-lsp-fixture.pb";
const SOURCE: &str = "// fee(🦀) remains\r\nfn fee(x: int) -> int { return x; }\r\nfn total(fee: int) -> int requires fee(fee) >= 0; { return fee(fee); }\r\nfn main() -> int { return total(10); }";

fn request(id: u32, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn notify(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": method, "params": params})
}

fn open(source: &str, version: u32) -> Value {
    notify(
        "textDocument/didOpen",
        json!({"textDocument": {
            "uri": URI, "languageId": "pinkybit", "version": version, "text": source
        }}),
    )
}

fn change(source: &str, version: u32) -> Value {
    notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": URI, "version": version},
            "contentChanges": [{"text": source}]
        }),
    )
}

fn close() -> Value {
    notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": URI}}),
    )
}

fn position(line: u32, character: usize) -> Value {
    json!({"line": line, "character": character})
}

fn range(line: u32, start: usize, end: usize) -> Value {
    json!({"start": position(line, start), "end": position(line, end)})
}

fn symbol(id: u32, method: &str, span: &Value) -> Value {
    request(
        id,
        method,
        json!({
            "textDocument": {"uri": URI}, "position": span["start"]
        }),
    )
}

fn references(id: u32, span: &Value, include_declaration: bool) -> Value {
    let mut message = symbol(id, "textDocument/references", span);
    message["params"]["context"] = json!({"includeDeclaration": include_declaration});
    message
}

fn rename(id: u32, span: &Value, name: &str) -> Value {
    let mut message = symbol(id, "textDocument/rename", span);
    message["params"]["newName"] = json!(name);
    message
}

fn location(span: &Value) -> Value {
    json!({"uri": URI, "range": span})
}

fn frame(output: &mut Vec<u8>, body: &[u8]) {
    write!(output, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
    output.extend_from_slice(body);
}

fn session(messages: Vec<Value>, malformed: bool) -> Vec<Value> {
    let mut bytes = Vec::new();
    for message in messages {
        frame(&mut bytes, &serde_json::to_vec(&message).unwrap());
    }
    if malformed {
        frame(&mut bytes, b"{");
    }
    frame(
        &mut bytes,
        &serde_json::to_vec(&request(99, "shutdown", Value::Null)).unwrap(),
    );
    frame(
        &mut bytes,
        &serde_json::to_vec(&notify("exit", Value::Null)).unwrap(),
    );

    let mut child = Command::new(env!("CARGO_BIN_EXE_pinkybit"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&bytes));
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let mut reader = Cursor::new(output.stdout);
    let mut messages = Vec::new();
    while reader.position() < reader.get_ref().len() as u64 {
        let mut length = None;
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0, "truncated header");
            assert!(line.ends_with("\r\n"), "unframed stdout: {line:?}");
            if line == "\r\n" {
                break;
            }
            let (name, value) = line.split_once(':').unwrap();
            if name.eq_ignore_ascii_case("Content-Length") {
                assert!(length.is_none());
                length = Some(value.trim().parse::<usize>().unwrap());
            }
        }
        let mut body = vec![0_u8; length.expect("missing Content-Length")];
        reader.read_exact(&mut body).unwrap();
        let message: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(message["jsonrpc"], "2.0");
        messages.push(message);
    }
    assert_eq!(
        messages.pop().unwrap(),
        json!({"jsonrpc":"2.0", "id":99, "result":null})
    );
    messages
}

fn reply(message: &Value, id: u32) -> &Value {
    assert_eq!(message["id"], id, "{message}");
    assert!(message.get("error").is_none(), "{message}");
    message.get("result").expect("missing result")
}

fn initialization(message: &Value, prepare_support: bool) {
    let capabilities = &reply(message, 1)["capabilities"];
    assert_eq!(capabilities["textDocumentSync"]["change"], 1);
    assert_eq!(capabilities["textDocumentSync"]["openClose"], true);
    if let Some(encoding) = capabilities.get("positionEncoding") {
        assert_eq!(encoding, "utf-16");
    }
    assert_eq!(capabilities["definitionProvider"], true);
    assert_eq!(capabilities["referencesProvider"], true);
    assert_eq!(capabilities["hoverProvider"], true);
    assert_eq!(capabilities["documentSymbolProvider"], true);
    if prepare_support {
        assert_eq!(capabilities["renameProvider"]["prepareProvider"], true);
    } else {
        assert_eq!(capabilities["renameProvider"], true);
    }
}

fn diagnostics(message: &Value, version: Option<u32>) -> &[Value] {
    assert_eq!(
        message["method"], "textDocument/publishDiagnostics",
        "{message}"
    );
    assert!(message.get("id").is_none());
    assert_eq!(message["params"]["uri"], URI);
    if let Some(version) = version {
        assert_eq!(message["params"]["version"], version);
    } else {
        assert!(message["params"].get("version").is_none());
    }
    message["params"]["diagnostics"].as_array().unwrap()
}

fn assert_unordered(actual: &Value, expected: &[Value]) {
    let actual = actual.as_array().unwrap();
    assert_eq!(actual.len(), expected.len());
    for value in expected {
        assert!(actual.contains(value), "missing {value} in {actual:?}");
    }
}

#[test]
fn function_navigation_and_rename_only_touch_checked_function_symbols() {
    let declaration = range(1, 3, 6);
    let contract = range(2, 35, 38);
    let body = range(2, 59, 62);
    let parameter = range(2, 9, 12);
    let comment = range(0, 3, 6);
    let replies = session(
        vec![
            request(
                1,
                "initialize",
                json!({"processId":null,"rootUri":null,"capabilities":{"textDocument":{"rename":{"prepareSupport":true}}}}),
            ),
            notify("initialized", json!({})),
            open(SOURCE, 1),
            symbol(2, "textDocument/definition", &body),
            symbol(3, "textDocument/definition", &parameter),
            references(4, &declaration, true),
            references(5, &contract, false),
            symbol(6, "textDocument/prepareRename", &contract),
            symbol(7, "textDocument/prepareRename", &parameter),
            symbol(8, "textDocument/prepareRename", &comment),
            rename(9, &body, "cost"),
            rename(10, &declaration, "total"),
            symbol(11, "textDocument/definition", &body),
            symbol(14, "textDocument/hover", &body),
            request(
                15,
                "textDocument/documentSymbol",
                json!({"textDocument":{"uri":URI}}),
            ),
            close(),
            symbol(12, "textDocument/definition", &body),
            request(13, "textDocument/unknown", json!({})),
        ],
        true,
    );
    assert_eq!(replies.len(), 18, "{replies:?}");
    initialization(&replies[0], true);
    assert!(diagnostics(&replies[1], Some(1)).is_empty());
    assert_eq!(reply(&replies[2], 2), &location(&declaration));
    assert!(reply(&replies[3], 3).is_null());
    assert_unordered(
        reply(&replies[4], 4),
        &[location(&declaration), location(&contract), location(&body)],
    );
    assert_unordered(
        reply(&replies[5], 5),
        &[location(&contract), location(&body)],
    );
    assert_eq!(reply(&replies[6], 6), &contract);
    assert!(reply(&replies[7], 7).is_null());
    assert!(reply(&replies[8], 8).is_null());

    let workspace_edit = reply(&replies[9], 9);
    assert!(workspace_edit.get("documentChanges").is_none());
    assert_unordered(
        &workspace_edit["changes"][URI],
        &[
            json!({"range": declaration, "newText": "cost"}),
            json!({"range": contract, "newText": "cost"}),
            json!({"range": body, "newText": "cost"}),
        ],
    );
    assert_eq!(replies[10]["id"], 10);
    assert_eq!(replies[10]["error"]["code"], -32803);
    assert_eq!(reply(&replies[11], 11), &location(&declaration));
    assert_eq!(
        reply(&replies[12], 14),
        &json!({"range":body,"contents":{"kind":"plaintext","value":"fn fee(x: int) -> int"}})
    );
    assert_eq!(
        reply(&replies[13], 15),
        &json!([
            {"name":"fee","kind":12,"location":location(&declaration)},
            {"name":"total","kind":12,"location":location(&range(2, 3, 8))},
            {"name":"main","kind":12,"location":location(&range(3, 3, 7))}
        ])
    );
    assert!(diagnostics(&replies[14], None).is_empty());
    assert_eq!(replies[15]["id"], 12);
    assert_eq!(replies[15]["error"]["code"], -32602);
    assert_eq!(replies[16]["id"], 13);
    assert_eq!(replies[16]["error"]["code"], -32601);
    assert_eq!(replies[17]["id"], Value::Null);
    assert_eq!(replies[17]["error"]["code"], -32700);
}

#[test]
fn invalid_buffers_recover_and_stale_changes_do_not_replace_newer_text() {
    let invalid = "// 🦀\r\nfn main() -> int { return 🦀; }";
    let valid =
        "// 🦀\r\nfn main() -> int { return helper(); }\r\nfn helper() -> int { return 7; }";
    let broken = valid.replace("return 7", "return true");
    let call = range(1, 26, 32);
    let declaration = range(2, 3, 9);
    let replies = session(
        vec![
            request(
                1,
                "initialize",
                json!({"processId":null,"rootUri":null,"capabilities": {"workspace": {"workspaceEdit": {"documentChanges": true}}}}),
            ),
            notify("initialized", json!({})),
            open(invalid, 10),
            change(valid, 11),
            symbol(2, "textDocument/definition", &call),
            change(&broken, 12),
            symbol(3, "textDocument/definition", &call),
            references(4, &call, true),
            change(valid, 13),
            change(&broken, 12),
            change(&broken, 13),
            symbol(5, "textDocument/definition", &call),
            rename(6, &call, "value"),
            close(),
        ],
        false,
    );
    assert_eq!(replies.len(), 11, "{replies:?}");
    initialization(&replies[0], false);
    let diagnostic = diagnostics(&replies[1], Some(10));
    assert_eq!(diagnostic.len(), 1);
    assert_eq!(diagnostic[0]["code"], "E_LEX_CHARACTER");
    assert_eq!(diagnostic[0]["range"], range(1, 26, 28));
    assert!(diagnostics(&replies[2], Some(11)).is_empty());
    assert_eq!(reply(&replies[3], 2), &location(&declaration));
    let diagnostic = diagnostics(&replies[4], Some(12));
    assert_eq!(diagnostic.len(), 1);
    assert_eq!(diagnostic[0]["code"], "E_TYPE");
    assert_eq!(diagnostic[0]["range"], range(2, 28, 32));
    assert!(reply(&replies[5], 3).is_null());
    assert_eq!(reply(&replies[6], 4), &json!([]));
    assert!(diagnostics(&replies[7], Some(13)).is_empty());
    assert_eq!(reply(&replies[8], 5), &location(&declaration));
    let workspace_edit = reply(&replies[9], 6);
    assert!(workspace_edit.get("changes").is_none());
    let changes = workspace_edit["documentChanges"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0]["textDocument"],
        json!({"uri": URI, "version": 13})
    );
    assert_unordered(
        &changes[0]["edits"],
        &[
            json!({"range": call, "newText": "value"}),
            json!({"range": declaration, "newText": "value"}),
        ],
    );
    assert!(diagnostics(&replies[10], None).is_empty());
}
