//! Pinkybit compiler and JSON Lines driver.
#![allow(clippy::result_large_err)] // Keep the first diagnostic self-contained.
mod agent;
mod ast;
mod backend;
mod check;
mod lsp;
mod parser;
#[path = "../stdlib/mod.rs"]
mod stdlib;
mod transport;

use ast::{Diagnostic, Program, Span};
use serde_json::json;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::{env, fs};

const HELP: &str = "pinkybit check|test|emit-c|ast FILE
pinkybit inspect FILE [FUNCTION]
pinkybit build FILE -o NEW_PATH
pinkybit run FILE [INTEGER...]
pinkybit agent FILE
pinkybit lsp
Use - for source on stdin except with agent.";

fn fail(code: &str, msg: impl Into<String>) -> Diagnostic {
    Diagnostic::new(code, msg, Span::default())
}

fn io_err(error: io::Error) -> Diagnostic {
    fail("E_IO", error.to_string())
}

fn compile(program: &Program, tests: &[&ast::Function], path: &Path) -> Result<(), Diagnostic> {
    let mut child = Command::new("clang")
        .args(["-std=c11", "-O3", "-x", "c", "-", "-o"])
        .arg(path)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| fail("E_BACKEND", format!("cannot start clang: {e}")))?;
    let write = child
        .stdin
        .take()
        .unwrap()
        .write_all(backend::emit(program, tests).as_bytes());
    let result = child.wait_with_output().map_err(io_err)?;
    if !result.status.success() {
        return Err(fail("E_BACKEND", String::from_utf8_lossy(&result.stderr)));
    }
    write.map_err(io_err)
}

fn driver(args: &[String]) -> Result<u8, Diagnostic> {
    match args {
        [cmd] if cmd == "lsp" => return lsp::serve().map_err(io_err),
        [cmd] if cmd == "--version" => {
            println!("pinkybit {}", env!("CARGO_PKG_VERSION"));
            return Ok(0);
        }
        [] => {
            println!("{HELP}");
            return Ok(0);
        }
        [cmd] if cmd == "--help" || cmd == "-h" => {
            println!("{HELP}");
            return Ok(0);
        }
        _ => {}
    }
    let usage = || fail("E_USAGE", HELP);
    let [cmd, file, rest @ ..] = args else {
        return Err(usage());
    };
    let src = if file == "-" {
        if cmd == "agent" {
            return Err(usage());
        }
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).map_err(io_err)?;
        text
    } else {
        fs::read_to_string(file).map_err(io_err)?
    };
    let state = agent::State::new(src, None)?;
    match (cmd.as_str(), rest) {
        ("check", []) => println!(
            "{}",
            json!({"ok":true,"functions":state.program.functions.len()})
        ),
        ("emit-c", []) => print!("{}", backend::emit(&state.program, &[])),
        ("ast", []) => println!("{}", serde_json::to_string(&state.program).unwrap()),
        ("inspect", []) => println!("{}", state.summary()),
        ("inspect", [symbol]) => println!("{}", state.inspect(symbol)?),
        ("agent", []) => agent::serve(state)?,
        ("build", [flag, out]) if flag == "-o" => {
            let path = Path::new(out);
            if path.symlink_metadata().is_ok() {
                return Err(fail("E_EXISTS", "output path already exists"));
            }
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let scratch = tempfile::tempdir_in(parent).map_err(io_err)?;
            let binary = scratch.path().join("program");
            compile(&state.program, &[], &binary)?;
            // Publish only a finished binary. Linking fails if a racing writer won.
            fs::hard_link(binary, path).map_err(io_err)?;
        }
        ("run", params) | ("test", params) => {
            let tests = if cmd == "test" {
                if !params.is_empty() {
                    return Err(usage());
                }
                state.tests()?
            } else {
                vec![]
            };
            let scratch = tempfile::tempdir().map_err(io_err)?;
            let binary = scratch.path().join("program");
            compile(&state.program, &tests, &binary)?;
            let status = Command::new(binary).args(params).status().map_err(io_err)?;
            if !tests.is_empty() && status.success() {
                println!("{}", json!({"ok":true, "passed":tests.len()}));
            }
            return Ok(status.code().unwrap_or(1) as u8);
        }
        _ => return Err(usage()),
    }
    Ok(0)
}

fn main() -> ExitCode {
    let args = env::args_os()
        .skip(1)
        .map(|a| {
            a.into_string()
                .map_err(|_| fail("E_USAGE", "arguments must be UTF-8"))
        })
        .collect::<Result<Vec<_>, _>>();
    match args.and_then(|args| driver(&args)) {
        Ok(code) => code.into(),
        Err(d) => {
            eprintln!("{}", serde_json::to_string(&d).unwrap());
            ExitCode::from(2)
        }
    }
}
