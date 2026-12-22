//! Function-local checking is cached separately from whole-program effect inference.
use crate::{ast::*, stdlib};
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type Checked<T> = Result<T, Diagnostic>;
type Signatures = BTreeMap<String, (Vec<Type>, Type)>;

#[derive(Clone, Debug, Serialize)]
pub struct Call {
    pub name: String,
    pub span: Span,
    pub contract: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Facts {
    #[serde(skip)]
    source_span: Span,
    pub calls: Vec<Call>,
    pub effects: BTreeSet<&'static str>,
    pub locals: usize,
    pub mutable: usize,
    pub frame_units: usize,
    pub array_cells: usize,
    #[serde(skip)]
    direct: BTreeSet<&'static str>,
}

pub struct Index {
    pub facts: BTreeMap<String, Facts>,
    pub reused: Vec<String>,
    signatures: Signatures,
}

impl Index {
    /// Local typing depends on the function's own syntax and each resolved
    /// callee's parameter and return types. Effects are recomputed separately.
    fn reuse(&self, old: &str, f: &Function, src: &str, signatures: &Signatures) -> Option<Facts> {
        let cached = self.facts.get(&f.name)?;
        let from = cached.source_span;
        if old[from.start..from.end] != src[f.span.start..f.span.end]
            || cached
                .calls
                .iter()
                .any(|c| self.signatures.get(&c.name) != signatures.get(&c.name))
        {
            return None;
        }
        let mut facts = cached.clone();
        // The text is identical, so all stored positions have the same local
        // byte offset. Rebase before contract checks or subsequent renames.
        if from.start != f.span.start {
            for call in &mut facts.calls {
                call.span.start = f.span.start + (call.span.start - from.start);
                call.span.end = f.span.start + (call.span.end - from.start);
            }
        }
        Some(facts)
    }

    pub fn callers(&self, name: &str) -> Vec<&str> {
        self.facts
            .iter()
            .filter(|(_, f)| f.calls.iter().any(|c| c.name == name))
            .map(|(n, _)| n.as_str())
            .collect()
    }
}

fn error(code: &str, msg: impl Into<String>, span: Span, symbol: &str) -> Diagnostic {
    let mut d = Diagnostic::new(code, msg, span);
    d.symbol = Some(symbol.to_owned());
    d
}

pub fn analyze(p: &Program, src: &str, previous: Option<(&str, &Index)>) -> Checked<Index> {
    let mut signatures = Signatures::new();
    for f in &p.functions {
        let sig = (f.params.iter().map(|x| x.ty).collect(), f.ret);
        if stdlib::arity(&f.name).is_some() || signatures.insert(f.name.clone(), sig).is_some() {
            return Err(error(
                "E_DUP_FUNCTION",
                "function already defined",
                f.name_span,
                &f.name,
            ));
        }
    }
    if !matches!(signatures.get("main"), Some((params, Type::Int)) if params.is_empty()) {
        let at = p
            .functions
            .iter()
            .find(|f| f.name == "main")
            .map(|f| f.name_span)
            .unwrap_or_default();
        return Err(error("E_ENTRY", "expected fn main() -> int", at, "main"));
    }
    let mut index = Index {
        facts: BTreeMap::new(),
        reused: vec![],
        signatures,
    };
    let mut reverse: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut pending = VecDeque::new();
    for f in &p.functions {
        let reuse = previous.and_then(|(old, ix)| ix.reuse(old, f, src, &index.signatures));
        let mut facts = if let Some(cached) = reuse {
            index.reused.push(f.name.clone());
            cached
        } else {
            Checker {
                function: f,
                signatures: &index.signatures,
                vars: BTreeMap::new(),
                facts: Facts::default(),
                contract: false,
            }
            .check()?
        };
        facts.source_span = f.span;
        facts.effects.clone_from(&facts.direct);
        for call in &facts.calls {
            reverse
                .entry(call.name.clone())
                .or_default()
                .push(f.name.clone());
        }
        if !facts.effects.is_empty() {
            pending.push_back(f.name.clone());
        }
        index.facts.insert(f.name.clone(), facts);
    }
    while let Some(callee) = pending.pop_front() {
        let effects = index.facts[&callee].effects.clone();
        for caller in reverse.get(&callee).into_iter().flatten() {
            let dst = &mut index.facts.get_mut(caller).unwrap().effects;
            let before = dst.len();
            dst.extend(&effects);
            if dst.len() != before {
                pending.push_back(caller.clone());
            }
        }
    }
    for (name, facts) in &index.facts {
        for c in &facts.calls {
            if c.contract
                && (c.name == "arg"
                    || index
                        .facts
                        .get(&c.name)
                        .is_some_and(|f| !f.effects.is_empty()))
            {
                return Err(error(
                    "E_CONTRACT_EFFECT",
                    format!("{} can perform I/O in a contract", c.name),
                    c.span,
                    name,
                ));
            }
        }
    }
    Ok(index)
}

#[derive(Clone, Copy)]
struct Binding {
    ty: Type,
    mutable: bool,
    declaration: Option<Span>,
}

struct Checker<'a> {
    function: &'a Function,
    signatures: &'a Signatures,
    vars: BTreeMap<String, Binding>,
    facts: Facts,
    contract: bool,
}

impl Checker<'_> {
    fn err(&self, code: &str, msg: impl Into<String>, span: Span) -> Diagnostic {
        error(code, msg, span, &self.function.name)
    }

    // A conservative proxy for native frame width. Count even expressions
    // optimized away later, so acceptance is independent of optimization level.
    fn reserve(&mut self, span: Span) -> Checked<()> {
        self.reserve_units(1, span)
    }

    fn reserve_units(&mut self, units: usize, span: Span) -> Checked<()> {
        if units > 512 - self.facts.frame_units {
            return Err(self.err(
                "E_FRAME_LIMIT",
                "function exceeds 512 bindings, array cells and expression nodes combined",
                span,
            ));
        }
        self.facts.frame_units += units;
        Ok(())
    }

    fn bind(&mut self, n: &str, ty: Type, mutable: bool, span: Span, local: bool) -> Checked<()> {
        self.reserve(span)?;
        if n == "result" || self.vars.contains_key(n) {
            return Err(self.err(
                "E_BINDING",
                format!("reserved or already bound name '{n}'"),
                span,
            ));
        }
        self.vars.insert(
            n.into(),
            Binding {
                ty,
                mutable,
                declaration: local.then_some(span),
            },
        );
        if local {
            self.facts.locals += 1;
            self.facts.mutable += usize::from(mutable);
        }
        Ok(())
    }

    fn check(mut self) -> Checked<Facts> {
        let f = self.function;
        for param in &f.params {
            self.bind(&param.name, param.ty, false, param.span, false)?;
        }
        self.contract = true;
        for e in &f.requires {
            self.expect(e, Type::Bool)?;
        }
        self.vars.insert(
            "result".into(),
            Binding {
                ty: f.ret,
                mutable: false,
                declaration: None,
            },
        );
        for e in &f.ensures {
            self.expect(e, Type::Bool)?;
        }
        self.vars.remove("result");
        self.contract = false;
        if !self.block(&f.body)? {
            return Err(self.err("E_RETURN", "not all paths return a value", f.name_span));
        }
        Ok(self.facts)
    }

    fn block(&mut self, body: &[Stmt]) -> Checked<bool> {
        let mut declared = vec![];
        let mut returns = false;
        for s in body {
            if returns {
                return Err(self.err("E_UNREACHABLE", "statement after guaranteed return", s.span));
            }
            match &s.kind {
                StmtKind::Bind {
                    name,
                    mutable,
                    value,
                } => {
                    let ty = self.expr(value)?;
                    self.bind(name, ty, *mutable, s.span, true)?;
                    declared.push(name);
                }
                StmtKind::ArrayBind {
                    name,
                    mutable,
                    init,
                } => {
                    let cells = match init {
                        ArrayInit::List(items) => items.len(),
                        ArrayInit::Repeat { count, .. } => *count,
                    };
                    if cells == 0 {
                        return Err(self.err(
                            "E_ARRAY_SIZE",
                            "array must contain at least one element",
                            s.span,
                        ));
                    }
                    self.reserve_units(cells, s.span)?;
                    self.facts.array_cells += cells;
                    match init {
                        ArrayInit::List(items) => {
                            for item in items {
                                self.expect(item, Type::Int)?;
                            }
                        }
                        ArrayInit::Repeat { value, .. } => self.expect(value, Type::Int)?,
                    }
                    self.bind(name, Type::Array(cells), *mutable, s.span, true)?;
                    declared.push(name);
                }
                StmtKind::Store { name, index, value } => {
                    let binding = self.array(name, s.span)?;
                    self.require_mutable(name, binding, s.span)?;
                    self.expect(index, Type::Int)?;
                    self.expect(value, Type::Int)?;
                }
                StmtKind::Assign { name, value } => {
                    let b = self.lookup(name, s.span)?;
                    let ty = self.scalar(name, b, s.span)?;
                    self.require_mutable(name, b, s.span)?;
                    self.expect(value, ty)?;
                }
                StmtKind::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    self.expect(cond, Type::Bool)?;
                    let a = self.block(then_body)?;
                    let b = self.block(else_body)?;
                    returns = a && b;
                }
                StmtKind::While { cond, body } => {
                    self.expect(cond, Type::Bool)?;
                    self.block(body)?;
                }
                StmtKind::Print(e) => {
                    self.expect(e, Type::Int)?;
                    self.facts.direct.insert("stdout");
                }
                StmtKind::Assert(e) => self.expect(e, Type::Bool)?,
                StmtKind::Return(e) => {
                    self.expect(e, self.function.ret)?;
                    returns = true;
                }
            }
        }
        for n in declared {
            self.vars.remove(n);
        }
        Ok(returns)
    }

    fn lookup(&self, n: &str, at: Span) -> Checked<Binding> {
        self.vars
            .get(n)
            .copied()
            .ok_or_else(|| self.err("E_NAME", format!("unknown binding '{n}'"), at))
    }

    fn scalar(&self, name: &str, binding: Binding, at: Span) -> Checked<Type> {
        if let Type::Array(_) = binding.ty {
            return Err(self.err(
                "E_ARRAY_VALUE",
                format!("use '{name}' with an index or len"),
                at,
            ));
        }
        Ok(binding.ty)
    }

    fn array(&self, name: &str, at: Span) -> Checked<Binding> {
        let b = self.lookup(name, at)?;
        if !matches!(b.ty, Type::Array(_)) {
            return Err(self.err("E_ARRAY_REQUIRED", format!("'{name}' is not an array"), at));
        }
        Ok(b)
    }

    fn require_mutable(&self, name: &str, b: Binding, at: Span) -> Checked<()> {
        if b.mutable {
            return Ok(());
        }
        let mut d = self.err("E_IMMUTABLE", format!("cannot assign to '{name}'"), at);
        if let Some(at) = b.declaration {
            d.repair = Some(json!({"span":{"start":at.start,"end":at.start+3},
                "expected":"let","replacement":"var","confidence":"candidate"}));
        }
        Err(d)
    }

    fn expect(&mut self, e: &Expr, expected: Type) -> Checked<()> {
        let actual = self.expr(e)?;
        if actual == expected {
            return Ok(());
        }
        let mut d = self.err("E_TYPE", "type mismatch", e.span);
        d.expected = Some(format!("{expected:?}").to_lowercase());
        d.actual = Some(format!("{actual:?}").to_lowercase());
        Err(d)
    }

    fn expr(&mut self, e: &Expr) -> Checked<Type> {
        use Type::{Bool, Int};
        self.reserve(e.span)?;
        match &e.kind {
            ExprKind::Int(_) => Ok(Int),
            ExprKind::Bool(_) => Ok(Bool),
            ExprKind::Var(n) => self.scalar(n, self.lookup(n, e.span)?, e.span),
            ExprKind::Index { name, index } => {
                self.array(name, e.span)?;
                self.expect(index, Int)?;
                Ok(Int)
            }
            ExprKind::Unary { op, value } => {
                let t = if op == "!" { Bool } else { Int };
                self.expect(value, t)?;
                Ok(t)
            }
            ExprKind::Binary { op, left, right } => {
                let (input, output) = match op.as_str() {
                    "&&" | "||" => (Bool, Bool),
                    "==" | "!=" => {
                        let ty = self.expr(left)?;
                        self.expect(right, ty)?;
                        return Ok(Bool);
                    }
                    "<" | "<=" | ">" | ">=" => (Int, Bool),
                    _ => (Int, Int),
                };
                self.expect(left, input)?;
                self.expect(right, input)?;
                Ok(output)
            }
            ExprKind::Call {
                name,
                name_span,
                args,
            } => {
                let sig = self.signatures.get(name);
                let arity = sig
                    .map(|(p, _)| p.len())
                    .or_else(|| stdlib::arity(name))
                    .ok_or_else(|| {
                        self.err(
                            "E_FUNCTION",
                            format!("unknown function '{name}'"),
                            *name_span,
                        )
                    })?;
                if args.len() != arity {
                    let mut d = self.err(
                        "E_ARITY",
                        format!("wrong number of arguments for '{name}'"),
                        e.span,
                    );
                    d.expected = Some(arity.to_string());
                    d.actual = Some(args.len().to_string());
                    return Err(d);
                }
                if name == "len" {
                    let arg = &args[0];
                    let ExprKind::Var(array) = &arg.kind else {
                        return Err(self.err(
                            "E_ARRAY_REQUIRED",
                            "len expects an array name",
                            arg.span,
                        ));
                    };
                    self.reserve(arg.span)?;
                    self.array(array, arg.span)?;
                } else {
                    for (i, arg) in args.iter().enumerate() {
                        self.expect(arg, sig.map_or(Int, |s| s.0[i]))?;
                    }
                }
                self.facts.calls.push(Call {
                    name: name.clone(),
                    span: *name_span,
                    contract: self.contract,
                });
                if name == "arg" {
                    self.facts.direct.insert("argv");
                }
                Ok(sig.map_or(Int, |s| s.1))
            }
        }
    }
}
