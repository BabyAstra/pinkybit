//! Lower checked ASTs to ordered, three-address instructions and emit native C11.
use crate::ast::{ArrayInit, Expr, ExprKind, Function, Program, Span, Stmt, StmtKind};
use std::fmt::Write as _;

type Operand = String;

enum Value {
    Operand(Operand),
    Not(Operand),
    Compare(String, Operand, Operand),
    Length(String),
    CheckedIndex(String, Operand, Span),
    Index(String, Operand),
    Call {
        function: String,
        args: Vec<Operand>,
        checked_at: Option<Span>,
    },
}

enum Check {
    Requires,
    Ensures,
    Assert,
}

impl Check {
    fn diagnostic(&self) -> (&'static str, &'static str) {
        match self {
            Self::Requires => ("PINKYBIT_RUNTIME_PRECONDITION", "precondition failed"),
            Self::Ensures => ("PINKYBIT_RUNTIME_POSTCONDITION", "postcondition failed"),
            Self::Assert => ("PINKYBIT_RUNTIME_ASSERT", "assertion failed"),
        }
    }
}

enum Instruction {
    Bind(String, Value),
    Assign(String, Operand),
    ArrayList(String, Vec<Operand>),
    ArrayRepeat(String, Operand, usize),
    Store {
        array: String,
        index: Operand,
        value: Operand,
    },
    If {
        cond: Operand,
        then_body: Vec<Instruction>,
        else_body: Vec<Instruction>,
    },
    While {
        cond_setup: Vec<Instruction>,
        cond: Operand,
        body: Vec<Instruction>,
    },
    Return(Operand),
    Print(Operand, Span),
    Check(Check, Operand, Span),
}

struct LoweredBody {
    preconditions: Vec<Instruction>,
    body: Vec<Instruction>,
    postconditions: Vec<Instruction>,
}

fn local(name: &str) -> String {
    // The checker reserves 'result' for postconditions.
    if name == "result" {
        "pinkybit_result".into()
    } else {
        format!("pinkybit_var_{name}")
    }
}

fn function_name(name: &str) -> String {
    format!("pinkybit_fn_{name}")
}

fn array_length(array: &str) -> String {
    format!("(sizeof({array}) / sizeof({array}[0]))")
}

fn int_literal(value: i64) -> String {
    match value {
        i64::MIN => "INT64_MIN".into(),
        value if value < 0 => format!("(-INT64_C({}))", -value),
        value => format!("INT64_C({value})"),
    }
}

fn string_literal(value: &str) -> String {
    let mut result = String::from("\"");
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            result.push(char::from(byte));
        } else {
            write!(result, "\\{byte:03o}").unwrap();
        }
    }
    result.push('"');
    result
}

#[derive(Default)]
struct Lowerer {
    next_temp: usize,
}

impl Lowerer {
    fn fresh(&mut self) -> String {
        let name = format!("pinkybit_t{}", self.next_temp);
        self.next_temp += 1;
        name
    }

    fn bind(&mut self, value: Value, out: &mut Vec<Instruction>) -> Operand {
        let name = self.fresh();
        out.push(Instruction::Bind(name.clone(), value));
        name
    }

    fn checked_index(&mut self, array: &str, index: &Expr, out: &mut Vec<Instruction>) -> Operand {
        let operand = self.expression(index, out);
        // Only a checked temporary can reach a subscript, even for literals.
        self.bind(Value::CheckedIndex(array.into(), operand, index.span), out)
    }

    fn expression(&mut self, expr: &Expr, out: &mut Vec<Instruction>) -> Operand {
        let value = match &expr.kind {
            ExprKind::Int(value) => return int_literal(*value),
            ExprKind::Bool(value) => return (*value as i64).to_string(),
            ExprKind::Var(name) => Value::Operand(local(name)),
            ExprKind::Index { name, index } => {
                let array = local(name);
                let index = self.checked_index(&array, index, out);
                Value::Index(array, index)
            }
            ExprKind::Call { name, args, .. } if name == "len" => {
                let ExprKind::Var(array) = &args[0].kind else {
                    unreachable!("checked len operand");
                };
                Value::Length(local(array))
            }
            ExprKind::Call { name, args, .. } => {
                let args = args.iter().map(|arg| self.expression(arg, out)).collect();
                let (function, checked_at) = match name.as_str() {
                    "arg" | "abs" => (format!("pinkybit_{name}"), Some(expr.span)),
                    "min" | "max" => (format!("pinkybit_{name}"), None),
                    _ => (function_name(name), None),
                };
                Value::Call {
                    function,
                    args,
                    checked_at,
                }
            }
            ExprKind::Unary { op, value } => {
                let operand = self.expression(value, out);
                match op.as_str() {
                    "!" => Value::Not(operand),
                    "-" => Value::Call {
                        function: "pinkybit_sub".into(),
                        args: vec![int_literal(0), operand],
                        checked_at: Some(expr.span),
                    },
                    _ => unreachable!("checked unary operator"),
                }
            }
            ExprKind::Binary { op, left, right } => {
                let a = self.expression(left, out);
                if op == "&&" || op == "||" {
                    // The right operand executes only when the left does not
                    // decide the result, including any calls or safety traps.
                    let result = self.bind(Value::Operand(a.clone()), out);
                    let mut evaluate_right = Vec::new();
                    let b = self.expression(right, &mut evaluate_right);
                    evaluate_right.push(Instruction::Assign(result.clone(), b));
                    let (then_body, else_body) = if op == "&&" {
                        (evaluate_right, Vec::new())
                    } else {
                        (Vec::new(), evaluate_right)
                    };
                    out.push(Instruction::If {
                        cond: a,
                        then_body,
                        else_body,
                    });
                    return result;
                }
                let b = self.expression(right, out);
                match op.as_str() {
                    "+" | "-" | "*" | "/" | "%" => {
                        let function = match op.as_str() {
                            "+" => "pinkybit_add",
                            "-" => "pinkybit_sub",
                            "*" => "pinkybit_mul",
                            "/" => "pinkybit_div",
                            "%" => "pinkybit_rem",
                            _ => unreachable!(),
                        };
                        Value::Call {
                            function: function.into(),
                            args: vec![a, b],
                            checked_at: Some(expr.span),
                        }
                    }
                    "==" | "!=" | "<" | "<=" | ">" | ">=" => Value::Compare(op.clone(), a, b),
                    _ => unreachable!("checked binary operator"),
                }
            }
        };
        self.bind(value, out)
    }

    fn block(&mut self, stmts: &[Stmt]) -> Vec<Instruction> {
        let mut out = Vec::new();
        for stmt in stmts {
            let instruction = match &stmt.kind {
                StmtKind::Bind { name, value, .. } => {
                    let rhs = self.expression(value, &mut out);
                    Instruction::Bind(local(name), Value::Operand(rhs))
                }
                StmtKind::Assign { name, value } => {
                    let rhs = self.expression(value, &mut out);
                    Instruction::Assign(local(name), rhs)
                }
                StmtKind::ArrayBind { name, init, .. } => match init {
                    ArrayInit::List(values) => {
                        // Evaluate every element before the C initializer.
                        let operands = values
                            .iter()
                            .map(|value| self.expression(value, &mut out))
                            .collect();
                        Instruction::ArrayList(local(name), operands)
                    }
                    ArrayInit::Repeat { value, count } => {
                        let operand = self.expression(value, &mut out);
                        Instruction::ArrayRepeat(local(name), operand, *count)
                    }
                },
                StmtKind::Store { name, index, value } => {
                    let array = local(name);
                    // Finish the index check before any RHS calls or traps.
                    let index = self.checked_index(&array, index, &mut out);
                    let value = self.expression(value, &mut out);
                    Instruction::Store {
                        array,
                        index,
                        value,
                    }
                }
                StmtKind::If {
                    cond,
                    then_body,
                    else_body,
                } => Instruction::If {
                    cond: self.expression(cond, &mut out),
                    then_body: self.block(then_body),
                    else_body: self.block(else_body),
                },
                StmtKind::While { cond, body } => {
                    let mut cond_setup = Vec::new();
                    Instruction::While {
                        cond: self.expression(cond, &mut cond_setup),
                        cond_setup,
                        body: self.block(body),
                    }
                }
                StmtKind::Return(expr) => Instruction::Return(self.expression(expr, &mut out)),
                StmtKind::Print(expr) => {
                    Instruction::Print(self.expression(expr, &mut out), stmt.span)
                }
                StmtKind::Assert(expr) => {
                    Instruction::Check(Check::Assert, self.expression(expr, &mut out), expr.span)
                }
            };
            out.push(instruction);
        }
        out
    }

    fn function(mut self, function: &Function) -> LoweredBody {
        let mut preconditions = Vec::new();
        for expr in &function.requires {
            let value = self.expression(expr, &mut preconditions);
            preconditions.push(Instruction::Check(Check::Requires, value, expr.span));
        }
        let body = self.block(&function.body);
        let mut postconditions = Vec::new();
        for expr in &function.ensures {
            let value = self.expression(expr, &mut postconditions);
            postconditions.push(Instruction::Check(Check::Ensures, value, expr.span));
        }
        LoweredBody {
            preconditions,
            body,
            postconditions,
        }
    }
}

struct Emitter<'a> {
    out: &'a mut String,
    indent: usize,
    symbol: String,
}

impl Emitter<'_> {
    fn line(&mut self, line: impl AsRef<str>) {
        writeln!(self.out, "{}{}", "    ".repeat(self.indent), line.as_ref()).unwrap();
    }

    fn location(&self, span: Span) -> String {
        format!("{}, {}, {}", self.symbol, span.start, span.end)
    }

    fn value(&self, value: &Value) -> String {
        match value {
            Value::Operand(operand) => operand.clone(),
            Value::Not(operand) => format!("!{operand}"),
            Value::Compare(op, left, right) => format!("{left} {op} {right}"),
            Value::Length(array) => format!("(int64_t){}", array_length(array)),
            Value::CheckedIndex(array, index, span) => format!(
                "pinkybit_check_index({index}, {}, {})",
                array_length(array),
                self.location(*span)
            ),
            Value::Index(array, index) => format!("{array}[{index}]"),
            Value::Call {
                function,
                args,
                checked_at,
            } => {
                let mut args = args.clone();
                if let Some(span) = checked_at {
                    args.push(self.location(*span));
                }
                format!("{function}({})", args.join(", "))
            }
        }
    }

    fn block(&mut self, instructions: &[Instruction]) {
        self.indent += 1;
        self.instructions(instructions);
        self.indent -= 1;
    }

    fn instructions(&mut self, instructions: &[Instruction]) {
        for instruction in instructions {
            match instruction {
                Instruction::Bind(name, value) => {
                    self.line(format!("int64_t {name} = {};", self.value(value)));
                }
                Instruction::Assign(name, operand) => self.line(format!("{name} = {operand};")),
                Instruction::ArrayList(name, operands) => self.line(format!(
                    "int64_t {name}[{}] = {{{}}};",
                    operands.len(),
                    operands.join(", ")
                )),
                Instruction::ArrayRepeat(name, operand, count) => {
                    self.line(format!("int64_t {name}[{count}];"));
                    self.line(format!(
                        "for (size_t pinkybit_index = 0; pinkybit_index < {}; ++pinkybit_index) {{",
                        array_length(name)
                    ));
                    self.indent += 1;
                    self.line(format!("{name}[pinkybit_index] = {operand};"));
                    self.indent -= 1;
                    self.line("}");
                }
                Instruction::Store {
                    array,
                    index,
                    value,
                } => {
                    self.line(format!("{array}[{index}] = {value};"));
                }
                Instruction::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    self.line(format!("if ({cond}) {{"));
                    self.block(then_body);
                    if !else_body.is_empty() {
                        self.line("} else {");
                        self.block(else_body);
                    }
                    self.line("}");
                }
                Instruction::While {
                    cond_setup,
                    cond,
                    body,
                } => {
                    self.line("for (;;) {");
                    self.indent += 1;
                    self.instructions(cond_setup);
                    self.line(format!("if (!{cond}) break;"));
                    self.instructions(body);
                    self.indent -= 1;
                    self.line("}");
                }
                Instruction::Return(operand) => {
                    self.line(format!("pinkybit_result = {operand};"));
                    self.line("goto pinkybit_epilogue;");
                }
                Instruction::Print(operand, span) => {
                    self.line(format!("pinkybit_print({operand}, {});", self.location(*span)))
                }
                Instruction::Check(check, cond, span) => {
                    let (code, message) = check.diagnostic();
                    self.line(format!(
                        "if (!{cond}) pinkybit_fail(\"{code}\", \"{message}\", {});",
                        self.location(*span)
                    ));
                }
            }
        }
    }
}

fn signature(function: &Function) -> String {
    let params = function
        .params
        .iter()
        .map(|param| format!("int64_t {}", local(&param.name)))
        .collect::<Vec<_>>()
        .join(", ");
    let params = if params.is_empty() { "void" } else { &params };
    format!("static int64_t {}({params})", function_name(&function.name))
}

/// Emit standalone C11 containing the runtime and checked functions.
pub fn emit(program: &Program, tests: &[&Function]) -> String {
    let mut out = String::from(include_str!("../runtime/native.c"));
    out.push('\n');
    for function in &program.functions {
        writeln!(out, "{};", signature(function)).unwrap();
    }
    for function in &program.functions {
        writeln!(out, "\n{} {{", signature(function)).unwrap();
        let lowered = Lowerer::default().function(function);
        let mut emitter = Emitter {
            out: &mut out,
            indent: 1,
            symbol: string_literal(&function.name),
        };
        emitter.line(format!(
            "pinkybit_enter({});",
            emitter.location(function.name_span)
        ));
        emitter.instructions(&lowered.preconditions);
        emitter.line("int64_t pinkybit_result;");
        emitter.line("{");
        emitter.block(&lowered.body);
        emitter.line("}");
        // The checker rejects paths with no return. Keep failure defined if
        // an invalid AST bypasses that contract.
        emitter.line(format!(
            "pinkybit_fail(\"PINKYBIT_RUNTIME_INTERNAL\", \"missing return\", {});",
            emitter.location(function.span)
        ));
        emitter.line("pinkybit_epilogue:;");
        emitter.instructions(&lowered.postconditions);
        emitter.line("pinkybit_leave();");
        emitter.line("return pinkybit_result;");
        out.push_str("}\n");
    }
    out.push_str("\nint main(int argc, char **argv) {\n    pinkybit_init(argc, argv);\n");
    if tests.is_empty() {
        let main = program
            .functions
            .iter()
            .find(|f| f.name == "main")
            .expect("checked program entry point");
        writeln!(
            out,
            "    pinkybit_print(pinkybit_fn_main(), \"main\", {}, {});",
            main.name_span.start, main.name_span.end
        )
        .unwrap();
    } else {
        for test in tests {
            writeln!(out, r#"    if (!{}()) pinkybit_fail("PINKYBIT_RUNTIME_TEST", "test returned false", {}, {}, {});"#,
                function_name(&test.name), string_literal(&test.name), test.name_span.start, test.name_span.end).unwrap();
        }
    }
    out.push_str("    return 0;\n}\n");
    out
}
