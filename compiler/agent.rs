//! An editor session owns immutable, type-checked snapshots. No source file writes.
use crate::{ast::*, check, fail, io_err, parser, stdlib};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io::{self, BufRead, Write};

pub struct State {
    source: String,
    pub program: Program,
    index: check::Index,
    revision: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    RenameSymbol {
        target: String,
        new_name: String,
    },
    ReplaceFunction {
        target: String,
        source: String,
        #[serde(default = "yes")]
        preserve_contracts: bool,
    },
    CreateFunction {
        source: String,
    },
}

fn yes() -> bool {
    true
}

fn request_error(msg: impl Into<String>) -> Diagnostic {
    fail("E_REQUEST", msg)
}

fn contract_text<'a>(f: &Function, src: &'a str) -> (Vec<&'a str>, Vec<&'a str>) {
    let extract = |e: &Expr| &src[e.span.start..e.span.end];
    (
        f.requires.iter().map(extract).collect(),
        f.ensures.iter().map(extract).collect(),
    )
}

fn single(src: &str, position: usize) -> Result<Function, Diagnostic> {
    let mut p = parser::parse(src).map_err(|mut d| {
        d.origin = Some(json!({"kind":"fragment","edit":position}));
        d
    })?;
    if p.functions.len() != 1 {
        return Err(request_error("expected exactly one function"));
    }
    Ok(p.functions.pop().unwrap())
}

impl State {
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Only user functions are addressable. A local may have the same spelling.
    pub fn function_at(&self, byte: usize) -> Option<(&Function, Span)> {
        let hits = |span: Span| span.start <= byte && byte < span.end;
        let owner = self.program.functions.iter().find(|f| hits(f.span))?;
        if hits(owner.name_span) {
            return Some((owner, owner.name_span));
        }
        let call = self.index.facts[&owner.name]
            .calls
            .iter()
            .find(|c| hits(c.span))?;
        Some((self.function(&call.name).ok()?, call.span))
    }

    pub fn references(&self, name: &str) -> impl Iterator<Item = (&str, Span)> {
        let name = name.to_owned();
        self.index
            .facts
            .iter()
            .flat_map(|(n, facts)| facts.calls.iter().map(move |c| (n.as_str(), c)))
            .filter(move |(_, c)| c.name == name)
            .map(|(n, c)| (n, c.span))
    }

    /// The editor owns applying the returned edits. Validate the complete
    /// proposed snapshot through exactly the same path as an agent request.
    pub fn check_rename(&self, target: &str, new_name: &str) -> Result<(), Diagnostic> {
        self.edit(vec![Edit::RenameSymbol {
            target: target.into(),
            new_name: new_name.into(),
        }])?;
        Ok(())
    }

    pub fn new(source: String, previous: Option<&Self>) -> Result<Self, Diagnostic> {
        let program = parser::parse(&source)?;
        let index = check::analyze(
            &program,
            &source,
            previous.map(|s| (s.source.as_str(), &s.index)),
        )?;
        let revision = format!("{:x}", Sha256::digest(source.as_bytes()));
        Ok(Self {
            source,
            program,
            index,
            revision,
        })
    }

    fn function(&self, n: &str) -> Result<&Function, Diagnostic> {
        self.program
            .functions
            .iter()
            .find(|f| f.name == n)
            .ok_or_else(|| {
                let mut d = fail("E_SYMBOL", format!("unknown function '{n}'"));
                d.symbol = Some(n.to_owned());
                d
            })
    }

    pub fn tests(&self) -> Result<Vec<&Function>, Diagnostic> {
        let mut tests = vec![];
        for f in self
            .program
            .functions
            .iter()
            .filter(|f| f.name.starts_with("test_"))
        {
            if !f.params.is_empty()
                || f.ret != Type::Bool
                || !self.index.facts[&f.name].effects.is_empty()
            {
                let mut d = Diagnostic::new(
                    "E_TEST",
                    "tests must be zero-argument bool functions without I/O",
                    f.name_span,
                );
                d.symbol = Some(f.name.clone());
                return Err(d);
            }
            tests.push(f);
        }
        if tests.is_empty() {
            return Err(fail("E_TEST", "no test_ functions found"));
        }
        Ok(tests)
    }

    pub fn summary(&self) -> Value {
        json!({"revision": self.revision, "symbols": self.index.facts.keys().collect::<Vec<_>>()})
    }

    pub fn inspect(&self, n: &str) -> Result<Value, Diagnostic> {
        let f = self.function(n)?;
        let facts = &self.index.facts[n];
        let deps: BTreeSet<_> = facts.calls.iter().map(|c| &c.name).collect();
        let (pre, post) = contract_text(f, &self.source);
        Ok(
            json!({"name": n, "span": f.span, "params":f.params, "return": f.ret,
            "callers":self.index.callers(n), "dependencies":deps, "effects":facts.effects,
            "memory":{"locals":facts.locals,"mutable":facts.mutable,"frame_units":facts.frame_units,
                "array_cells": facts.array_cells},
            "contracts":{"requires":pre, "ensures":post, "enforcement":"runtime"},
            "revision":self.revision}),
        )
    }

    // All operations resolve against one snapshot. Reject overlapping changes
    // instead of letting the application order change the target of an edit.
    fn edit(&self, edits: Vec<Edit>) -> Result<(Self, BTreeSet<String>), Diagnostic> {
        if edits.is_empty() {
            return Err(request_error("empty transaction"));
        }
        let mut patches = vec![];
        let mut added = String::new();
        let mut affected = BTreeSet::new();
        for (i, edit) in edits.into_iter().enumerate() {
            match edit {
                Edit::RenameSymbol { target, new_name } => {
                    let f = self.function(&target)?;
                    if target == "main"
                        || !parser::is_identifier(&new_name)
                        || stdlib::arity(&new_name).is_some()
                        || self.index.facts.contains_key(&new_name)
                    {
                        return Err(request_error(
                            "cannot rename entry point or use invalid or occupied name",
                        ));
                    }
                    patches.push((f.name_span, new_name.clone()));
                    affected.insert(target.clone());
                    affected.insert(new_name.clone());
                    for (n, span) in self.references(&target) {
                        affected.insert(n.to_owned());
                        patches.push((span, new_name.clone()));
                    }
                }
                Edit::CreateFunction { source } => {
                    let new = single(&source, i)?;
                    affected.insert(new.name);
                    added.push('\n');
                    added.push_str(&source);
                    added.push('\n');
                }
                Edit::ReplaceFunction {
                    target,
                    source,
                    preserve_contracts,
                } => {
                    let f = self.function(&target)?;
                    let new = single(&source, i)?;
                    if new.name != target {
                        return Err(request_error("replacement must keep the requested name"));
                    }
                    if preserve_contracts
                        && (f.ret != new.ret
                            || !f
                                .params
                                .iter()
                                .map(|p| (&p.name, p.ty))
                                .eq(new.params.iter().map(|p| (&p.name, p.ty)))
                            || contract_text(f, &self.source) != contract_text(&new, &source))
                    {
                        return Err(fail(
                            "E_CONTRACT_CHANGE",
                            "signature or contract differs from original",
                        ));
                    }
                    affected.extend(self.index.callers(&target).into_iter().map(str::to_owned));
                    affected.insert(target);
                    patches.push((f.span, source[new.span.start..new.span.end].to_owned()));
                }
            }
        }
        patches.sort_by_key(|(span, _)| span.start);
        let mut cursor = 0;
        let mut out = String::new();
        for (span, text) in patches {
            if span.start < cursor {
                return Err(fail("E_OVERLAP", "overlapping edits in transaction"));
            }
            out.push_str(&self.source[cursor..span.start]);
            out.push_str(&text);
            cursor = span.end;
        }
        out.push_str(&self.source[cursor..]);
        out.push_str(&added);
        let next = Self::new(out, Some(self)).map_err(|mut d| {
            d.origin = Some(json!({"kind":"candidate"}));
            d
        })?;
        // Effects can change even in unedited, transitively dependent bodies.
        for (n, facts) in &next.index.facts {
            if self
                .index
                .facts
                .get(n)
                .is_none_or(|old| facts.effects != old.effects)
            {
                affected.insert(n.clone());
            }
        }
        Ok((next, affected))
    }
}

struct Session {
    state: State,
    undo: Option<State>,
}

// Deserialize directly into typed fields. Decoding via Value first would
// silently discard duplicate fields before transaction validation.
#[derive(Deserialize)]
struct Request {
    #[serde(default)]
    compact: bool,
    #[serde(default, deserialize_with = "present_revision")]
    revision: Option<String>,
    #[serde(flatten)]
    command: Command,
}

fn present_revision<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Command {
    Single(Edit),
    Control(Control),
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Control {
    ListSymbols {},
    GetSource {},
    RollbackChange {},
    InspectSymbol { target: String },
    InspectDependencies { target: String },
    InspectCallers { target: String },
    InspectEffects { target: String },
    InspectMemory { target: String },
    ExplainType { target: String },
    ApplyTransaction { edits: Vec<Edit> },
    ValidateChange { edits: Vec<Edit> },
}

impl Session {
    fn request(&mut self, line: &str) -> Result<Value, Diagnostic> {
        let request: Request = if line.starts_with("rename ") {
            let mut fields = line.split_whitespace().skip(1);
            let (Some(target), Some(new_name), None) =
                (fields.next(), fields.next(), fields.next())
            else {
                return Err(request_error("expected rename OLD NEW"));
            };
            Request {
                compact: true,
                revision: None,
                command: Command::Single(Edit::RenameSymbol {
                    target: target.into(),
                    new_name: new_name.into(),
                }),
            }
        } else {
            serde_json::from_str(line).map_err(|e| request_error(e.to_string()))?
        };
        if request.revision.is_some_and(|r| r != self.state.revision) {
            return Err(fail("E_STALE", "revision differs from current snapshot"));
        }
        use Control::*;
        let s = &self.state;
        let (edits, apply) = match request.command {
            Command::Single(edit) => (vec![edit], true),
            Command::Control(ctrl) => match ctrl {
                ListSymbols {} => return Ok(s.summary()),
                GetSource {} => return Ok(json!({"source":s.source})),
                InspectSymbol { target } => return s.inspect(&target),
                InspectDependencies { target } => {
                    return Ok(s.inspect(&target)?["dependencies"].take())
                }
                InspectCallers { target } => return Ok(s.inspect(&target)?["callers"].take()),
                InspectEffects { target } => return Ok(s.inspect(&target)?["effects"].take()),
                InspectMemory { target } => return Ok(s.inspect(&target)?["memory"].take()),
                ExplainType { target } => {
                    let f = s.function(&target)?;
                    return Ok(json!({"params":f.params,"return":f.ret}));
                }
                RollbackChange {} => {
                    self.state = self
                        .undo
                        .take()
                        .ok_or_else(|| fail("E_UNDO", "no previous snapshot"))?;
                    return Ok(self.state.summary());
                }
                ApplyTransaction { edits } => (edits, true),
                ValidateChange { edits } => (edits, false),
            },
        };
        let (next, affected) = self.state.edit(edits)?;
        let mut result = json!({"applied":apply, "candidate_revision":next.revision,
            "affected":affected, "checks":["parse","types","effects"]});
        if request.compact {
            result["reused_count"] = json!(next.index.reused.len());
        } else {
            result["reused"] = json!(next.index.reused);
        }
        if apply {
            self.undo = Some(std::mem::replace(&mut self.state, next));
        }
        Ok(result)
    }
}

pub fn serve(state: State) -> Result<(), Diagnostic> {
    let mut session = Session { state, undo: None };
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let response = match session.request(&line.map_err(io_err)?) {
            Ok(data) => json!({"ok":true,"revision":session.state.revision,"result":data}),
            Err(d) => json!({"ok":false,"revision":session.state.revision,"diagnostic":d}),
        };
        writeln!(stdout, "{response}").map_err(io_err)?;
        stdout.flush().map_err(io_err)?;
    }
    Ok(())
}
