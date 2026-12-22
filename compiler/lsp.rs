//! Single-file language server. Source of truth is the open editor buffer.
use crate::{agent::State, ast::Span, transport};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io;

type Reply = Result<Value, (i32, String)>;

struct Lines(Vec<usize>);

impl Lines {
    fn new(src: &str) -> Self {
        let mut starts = vec![0];
        let bytes = src.as_bytes();
        for (i, b) in bytes.iter().enumerate() {
            if *b == b'\n' || (*b == b'\r' && bytes.get(i + 1) != Some(&b'\n')) {
                starts.push(i + 1);
            }
        }
        Self(starts)
    }

    fn position(&self, src: &str, at: usize) -> Value {
        let row = self.0.partition_point(|&b| b <= at) - 1;
        let col = src[self.0[row]..at].encode_utf16().count();
        json!({"line":row,"character":col})
    }

    fn range(&self, src: &str, span: Span) -> Value {
        json!({"start":self.position(src,span.start),"end":self.position(src,span.end)})
    }

    fn offset(&self, src: &str, pos: &Value) -> Option<usize> {
        let row = usize::try_from(pos["line"].as_u64()?).ok()?;
        let col = usize::try_from(pos["character"].as_u64()?).ok()?;
        let start = *self.0.get(row)?;
        let end = self.0.get(row + 1).copied().unwrap_or(src.len());
        let line = src[start..end].trim_end_matches(['\r', '\n']);
        let mut units = 0;
        for (byte, ch) in line.char_indices() {
            if units == col {
                return Some(start + byte);
            }
            units += ch.len_utf16();
            if units > col {
                return None;
            } // inside a surrogate pair
        }
        Some(start + line.len())
    }
}

struct Buffer {
    version: i32,
    lines: Lines,
    checked: Option<State>,
}

#[derive(Default)]
struct Server {
    initialized: bool,
    shutdown: bool,
    versioned_edits: bool,
    docs: BTreeMap<String, Buffer>,
}

fn invalid() -> (i32, String) {
    (-32602, "invalid document or request parameters".into())
}

fn diagnostics(uri: &str, params: Value) -> Value {
    let mut params = params;
    params["uri"] = json!(uri);
    json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":params})
}

impl Server {
    fn notify(&mut self, method: &str, p: &mut Value) -> Option<Value> {
        let uri = p["textDocument"]["uri"].as_str()?.to_owned();
        if method == "textDocument/didClose" {
            self.docs.remove(&uri)?;
            return Some(diagnostics(&uri, json!({"diagnostics":[]})));
        }
        let version = i32::try_from(p["textDocument"]["version"].as_i64()?).ok()?;
        let previous = self.docs.get(&uri);
        let text = match method {
            "textDocument/didOpen" if previous.is_none() => {
                p.get_mut("textDocument")?.get_mut("text")?.take()
            }
            "textDocument/didChange" if version > previous?.version => {
                let change = p.get_mut("contentChanges")?.as_array_mut()?.last_mut()?;
                if change.get("range").is_some() {
                    return None;
                }
                change.get_mut("text")?.take()
            }
            _ => return None,
        };
        let Value::String(source) = text else {
            return None;
        };
        let lines = Lines::new(&source);
        // Keep invalid buffers open, but never answer queries with stale facts.
        let (checked, errors) =
            match State::new(source.clone(), previous.and_then(|b| b.checked.as_ref())) {
                Ok(state) => (Some(state), vec![]),
                Err(d) => {
                    let message = match (&d.expected, &d.actual) {
                        (Some(expected), Some(actual))
                            if d.code == "E_TYPE" || d.code == "E_ARITY" =>
                        {
                            format!("{} (expected {expected}, got {actual})", d.message)
                        }
                        _ => d.message.clone(),
                    };
                    (
                        None,
                        vec![json!({"range":lines.range(&source,d.span),"severity":1,
                    "code":d.code,"source":"pinkybit","message":message,"data":d})],
                    )
                }
            };
        self.docs.insert(
            uri.clone(),
            Buffer {
                version,
                lines,
                checked,
            },
        );
        Some(diagnostics(
            &uri,
            json!({"version":version,"diagnostics":errors}),
        ))
    }

    fn request(&mut self, method: &str, p: &Value) -> Reply {
        if self.shutdown {
            return Err((-32600, "server shut down".into()));
        }
        if method == "initialize" {
            if self.initialized {
                return Err((-32600, "already initialized".into()));
            }
            self.initialized = true;
            self.versioned_edits =
                p["capabilities"]["workspace"]["workspaceEdit"]["documentChanges"] == true;
            let rename = if p["capabilities"]["textDocument"]["rename"]["prepareSupport"] == true {
                json!({"prepareProvider":true})
            } else {
                json!(true)
            };
            return Ok(json!({
                "serverInfo":{"name":"pinkybit","version":env!("CARGO_PKG_VERSION")},
                "capabilities":{"textDocumentSync":{"openClose":true,"change":1},
                     "positionEncoding":"utf-16","definitionProvider":true,"referencesProvider":true,
                     "documentSymbolProvider":true,"hoverProvider":true,"renameProvider":rename}
            }));
        }
        if !self.initialized {
            return Err((-32002, "server not initialized".into()));
        }
        if method == "shutdown" {
            self.shutdown = true;
            return Ok(Value::Null);
        }
        if !matches!(
            method,
            "textDocument/definition"
                | "textDocument/references"
                | "textDocument/hover"
                | "textDocument/documentSymbol"
                | "textDocument/prepareRename"
                | "textDocument/rename"
        ) {
            return Err((-32601, "method not found".into()));
        }
        let uri = p["textDocument"]["uri"].as_str().ok_or_else(invalid)?;
        let doc = self.docs.get(uri).ok_or_else(invalid)?;
        let empty = || match method {
            "textDocument/rename" => Err((-32803, "no renamable function at this position".into())),
            "textDocument/references" | "textDocument/documentSymbol" => Ok(json!([])),
            _ => Ok(Value::Null),
        };
        let Some(state) = doc.checked.as_ref() else {
            return empty();
        };
        let src = state.source();
        let range = |s| doc.lines.range(src, s);
        let location = |s| json!({"uri":uri,"range":range(s)});
        if method == "textDocument/documentSymbol" {
            return Ok(Value::Array(
                state
                    .program
                    .functions
                    .iter()
                    .map(|f| json!({"name":f.name,"kind":12,"location":location(f.name_span)}))
                    .collect(),
            ));
        }
        let at = doc.lines.offset(src, &p["position"]).ok_or_else(invalid)?;
        let Some((function, hit)) = state.function_at(at) else {
            return empty();
        };
        let name = &function.name;
        match method {
            "textDocument/definition" => Ok(location(function.name_span)),
            "textDocument/hover" => {
                let params = function
                    .params
                    .iter()
                    .map(|p| format!("{}: {}", p.name, format!("{:?}", p.ty).to_lowercase()))
                    .collect::<Vec<_>>()
                    .join(", ");
                let signature = format!(
                    "fn {name}({params}) -> {}",
                    format!("{:?}", function.ret).to_lowercase()
                );
                Ok(json!({"range":range(hit),"contents":{"kind":"plaintext","value":signature}}))
            }
            "textDocument/prepareRename" if name != "main" => Ok(range(hit)),
            "textDocument/prepareRename" => Ok(Value::Null),
            "textDocument/references" | "textDocument/rename" => {
                let mut spans: Vec<_> = state.references(name).map(|(_, span)| span).collect();
                if method == "textDocument/rename" || p["context"]["includeDeclaration"] == true {
                    spans.push(function.name_span);
                }
                spans.sort_by_key(|s| s.start);
                if method == "textDocument/references" {
                    return Ok(Value::Array(spans.into_iter().map(location).collect()));
                }
                let new_name = p["newName"].as_str().ok_or_else(invalid)?;
                state
                    .check_rename(name, new_name)
                    .map_err(|d| (-32803, d.message))?;
                let edits: Vec<_> = spans
                    .into_iter()
                    .map(|s| json!({"range":range(s),"newText":new_name}))
                    .collect();
                if self.versioned_edits {
                    Ok(
                        json!({"documentChanges":[{"textDocument":{"uri":uri,"version":doc.version},"edits":edits}]}),
                    )
                } else {
                    Ok(json!({"changes":{(uri):edits}}))
                }
            }
            _ => unreachable!("filtered request method"),
        }
    }
}

fn response(id: Value, reply: Reply) -> Value {
    match reply {
        Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
        Err((code, message)) => {
            json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
        }
    }
}

pub fn serve() -> io::Result<u8> {
    let mut server = Server::default();
    let mut reader = io::stdin().lock();
    let mut writer = io::stdout().lock();
    while let Some(bytes) = transport::read_frame(&mut reader)? {
        let mut msg: Value = match serde_json::from_slice(&bytes) {
            Ok(msg) => msg,
            Err(_) => {
                transport::write_frame(
                    &mut writer,
                    &response(Value::Null, Err((-32700, "parse error".into()))),
                )?;
                continue;
            }
        };
        let id = msg.get("id").cloned();
        if msg["jsonrpc"] != "2.0"
            || !msg["method"].is_string()
            || id.as_ref().is_some_and(|x| !x.is_string() && !x.is_i64())
        {
            transport::write_frame(
                &mut writer,
                &response(Value::Null, Err((-32600, "invalid request".into()))),
            )?;
            continue;
        }
        let mut params = msg
            .get_mut("params")
            .map(Value::take)
            .unwrap_or(Value::Null);
        let method = msg["method"].as_str().unwrap();
        if let Some(id) = id {
            transport::write_frame(&mut writer, &response(id, server.request(method, &params)))?;
        } else if method == "exit" {
            return Ok(u8::from(!server.shutdown));
        } else if server.initialized && !server.shutdown {
            if let Some(notification) = server.notify(method, &mut params) {
                transport::write_frame(&mut writer, &notification)?;
            }
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_changes_cannot_destroy_the_open_snapshot() {
        let mut server = Server::default();
        let uri = "untitled:test";
        let mut open = json!({"textDocument":{"uri":uri,"version":1,"text":"// first\rfn main() -> int { return 1; }"}});
        server.notify("textDocument/didOpen", &mut open).unwrap();
        for value in [
            json!("oops"),
            json!(null),
            json!({"range":{},"text":"partial"}),
        ] {
            let mut change =
                json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[value]});
            assert!(server
                .notify("textDocument/didChange", &mut change)
                .is_none());
            assert_eq!(server.docs[uri].version, 1);
            assert!(server.docs[uri].checked.is_some());
        }
    }
    #[test]
    fn positions_roundtrip_utf16_and_all_line_endings() {
        let src = "x🦀y\r\nα\rz\n";
        let lines = Lines::new(src);
        for at in [0, 1, 5, 6, 8, 10, 11, 12, 13] {
            assert_eq!(lines.offset(src, &lines.position(src, at)), Some(at));
        }
        assert_eq!(lines.offset(src, &json!({"line":0,"character":2})), None);
        assert_eq!(
            lines.offset(src, &json!({"line":0,"character":99})),
            Some(6)
        );
    }
}
