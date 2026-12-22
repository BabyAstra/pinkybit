//! Lexer and recursive-descent parser for Pinkybit's text representation.

use crate::ast::*;

// Limits both parser recursion and recursive AST depth, including left-associated
// binary chains whose parsing alone would otherwise have constant stack depth.
const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Identifier,
    Integer,
    Fn,
    Int,
    Bool,
    True,
    False,
    Let,
    Var,
    If,
    Else,
    While,
    Return,
    Print,
    Assert,
    Requires,
    Ensures,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Colon,
    Semicolon,
    Comma,
    Arrow,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Assign,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Bang,
    And,
    Or,
    Eof,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Identifier => "identifier",
            Self::Integer => "integer",
            Self::Fn => "fn",
            Self::Int => "int",
            Self::Bool => "bool",
            Self::True => "true",
            Self::False => "false",
            Self::Let => "let",
            Self::Var => "var",
            Self::If => "if",
            Self::Else => "else",
            Self::While => "while",
            Self::Return => "return",
            Self::Print => "print",
            Self::Assert => "assert",
            Self::Requires => "requires",
            Self::Ensures => "ensures",
            Self::LParen => "(",
            Self::RParen => ")",
            Self::LBrace => "{",
            Self::RBrace => "}",
            Self::LBracket => "[",
            Self::RBracket => "]",
            Self::Colon => ":",
            Self::Semicolon => ";",
            Self::Comma => ",",
            Self::Arrow => "->",
            Self::Plus => "+",
            Self::Minus => "-",
            Self::Star => "*",
            Self::Slash => "/",
            Self::Percent => "%",
            Self::Assign => "=",
            Self::Equal => "==",
            Self::NotEqual => "!=",
            Self::Less => "<",
            Self::LessEqual => "<=",
            Self::Greater => ">",
            Self::GreaterEqual => ">=",
            Self::Bang => "!",
            Self::And => "&&",
            Self::Or => "||",
            Self::Eof => "end of input",
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: Kind,
    span: Span,
}

fn keyword(text: &str) -> Kind {
    match text {
        "fn" => Kind::Fn,
        "int" => Kind::Int,
        "bool" => Kind::Bool,
        "true" => Kind::True,
        "false" => Kind::False,
        "let" => Kind::Let,
        "var" => Kind::Var,
        "if" => Kind::If,
        "else" => Kind::Else,
        "while" => Kind::While,
        "return" => Kind::Return,
        "print" => Kind::Print,
        "assert" => Kind::Assert,
        "requires" => Kind::Requires,
        "ensures" => Kind::Ensures,
        _ => Kind::Identifier,
    }
}

fn lex(source: &str) -> Result<Vec<Token>, Diagnostic> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        let start = cursor;
        let byte = bytes[cursor];
        cursor += 1;
        let next = bytes.get(cursor).copied();
        let kind = match byte {
            b if b.is_ascii_whitespace() => continue,
            b'/' if next == Some(b'/') => {
                while cursor < bytes.len() && !matches!(bytes[cursor], b'\n' | b'\r') {
                    cursor += 1;
                }
                continue;
            }
            b if b.is_ascii_alphabetic() || b == b'_' => {
                while cursor < bytes.len()
                    && (bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'_')
                {
                    cursor += 1;
                }
                keyword(&source[start..cursor])
            }
            b if b.is_ascii_digit() => {
                while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                    cursor += 1;
                }
                Kind::Integer
            }
            b'(' => Kind::LParen,
            b')' => Kind::RParen,
            b'{' => Kind::LBrace,
            b'}' => Kind::RBrace,
            b'[' => Kind::LBracket,
            b']' => Kind::RBracket,
            b':' => Kind::Colon,
            b';' => Kind::Semicolon,
            b',' => Kind::Comma,
            b'+' => Kind::Plus,
            b'-' if next == Some(b'>') => {
                cursor += 1;
                Kind::Arrow
            }
            b'-' => Kind::Minus,
            b'*' => Kind::Star,
            b'/' => Kind::Slash,
            b'%' => Kind::Percent,
            b'=' if next == Some(b'=') => {
                cursor += 1;
                Kind::Equal
            }
            b'=' => Kind::Assign,
            b'!' if next == Some(b'=') => {
                cursor += 1;
                Kind::NotEqual
            }
            b'!' => Kind::Bang,
            b'<' if next == Some(b'=') => {
                cursor += 1;
                Kind::LessEqual
            }
            b'<' => Kind::Less,
            b'>' if next == Some(b'=') => {
                cursor += 1;
                Kind::GreaterEqual
            }
            b'>' => Kind::Greater,
            b'&' if next == Some(b'&') => {
                cursor += 1;
                Kind::And
            }
            b'|' if next == Some(b'|') => {
                cursor += 1;
                Kind::Or
            }
            _ => {
                let ch = source[start..].chars().next().unwrap();
                return Err(lexical_error(
                    ch,
                    Span {
                        start,
                        end: start + ch.len_utf8(),
                    },
                ));
            }
        };
        tokens.push(Token {
            kind,
            span: Span { start, end: cursor },
        });
    }
    tokens.push(Token {
        kind: Kind::Eof,
        span: Span {
            start: cursor,
            end: cursor,
        },
    });
    Ok(tokens)
}

/// Returns whether a name can be written as an identifier in source code.
pub fn is_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && keyword(name) == Kind::Identifier
}

fn lexical_error(ch: char, span: Span) -> Diagnostic {
    let mut diagnostic = Diagnostic::new(
        "E_LEX_CHARACTER",
        format!("Unexpected character {ch:?}"),
        span,
    );
    diagnostic.expected = Some(
        match ch {
            '&' => "&&",
            '|' => "||",
            _ => "Pinkybit token",
        }
        .into(),
    );
    diagnostic.actual = Some(ch.to_string());
    diagnostic
}

fn depth_error(span: Span) -> Diagnostic {
    Diagnostic::new(
        "E_PARSE_DEPTH",
        format!("Syntax nesting exceeds the limit of {MAX_DEPTH}"),
        span,
    )
}

fn integer_error(text: &str, span: Span) -> Diagnostic {
    let mut diagnostic = Diagnostic::new(
        "E_PARSE_INTEGER_RANGE",
        "Integer literal is outside the signed 64-bit range",
        span,
    );
    diagnostic.expected = Some(format!("{} to {}", i64::MIN, i64::MAX));
    diagnostic.actual = Some(text.into());
    diagnostic
}

fn array_length_error(text: &str, span: Span) -> Diagnostic {
    let mut diagnostic = Diagnostic::new(
        "E_PARSE_ARRAY_LENGTH_RANGE",
        "Array repeat count exceeds the supported integer range",
        span,
    );
    diagnostic.expected = Some(format!("0 to {}", usize::MAX));
    diagnostic.actual = Some(text.into());
    diagnostic
}

fn covering(first: Span, last: Span) -> Span {
    Span {
        start: first.start,
        end: last.end,
    }
}

struct ParsedExpr {
    expr: Expr,
    depth: usize,
}

impl ParsedExpr {
    fn new(kind: ExprKind, span: Span, depth: usize) -> Result<Self, Diagnostic> {
        if depth > MAX_DEPTH {
            return Err(depth_error(span));
        }
        Ok(Self {
            expr: Expr { kind, span },
            depth,
        })
    }
}

struct Parser<'s> {
    source: &'s str,
    tokens: Vec<Token>,
    cursor: usize,
}

/// Parses the entire source, including its contracts and statement bodies.
pub fn parse(source: &str) -> Result<Program, Diagnostic> {
    Parser {
        source,
        tokens: lex(source)?,
        cursor: 0,
    }
    .program()
}

impl<'s> Parser<'s> {
    fn current(&self) -> Token {
        self.tokens[self.cursor]
    }

    fn advance(&mut self) -> Token {
        let token = self.current();
        if token.kind != Kind::Eof {
            self.cursor += 1;
        }
        token
    }

    fn consume(&mut self, kind: Kind) -> Option<Token> {
        if self.current().kind == kind {
            Some(self.advance())
        } else {
            None
        }
    }

    fn text(&self, token: Token) -> &'s str {
        &self.source[token.span.start..token.span.end]
    }

    fn expect(&mut self, kind: Kind) -> Result<Token, Diagnostic> {
        self.consume(kind).ok_or_else(|| self.expected(kind.name()))
    }

    fn expected(&self, expected: &str) -> Diagnostic {
        let token = self.current();
        let actual = if token.kind == Kind::Eof {
            token.kind.name()
        } else {
            self.text(token)
        };
        let mut diagnostic = Diagnostic::new(
            "E_PARSE_EXPECTED",
            format!("Expected {expected}, found {actual:?}"),
            token.span,
        );
        diagnostic.expected = Some(expected.into());
        diagnostic.actual = Some(actual.into());
        diagnostic
    }

    fn program(mut self) -> Result<Program, Diagnostic> {
        let mut functions = Vec::new();
        while self.current().kind != Kind::Eof {
            functions.push(self.function()?);
        }
        Ok(Program { functions })
    }

    fn function(&mut self) -> Result<Function, Diagnostic> {
        let start = self.expect(Kind::Fn)?.span;
        let name = self.expect(Kind::Identifier)?;
        self.expect(Kind::LParen)?;
        let mut params = Vec::new();
        if self.current().kind != Kind::RParen {
            loop {
                let param = self.expect(Kind::Identifier)?;
                self.expect(Kind::Colon)?;
                let ty = self.ty()?;
                params.push(Param {
                    name: self.text(param).into(),
                    span: param.span,
                    ty,
                });
                if self.consume(Kind::Comma).is_none() {
                    break;
                }
            }
        }
        self.expect(Kind::RParen)?;
        self.expect(Kind::Arrow)?;
        let ret = self.ty()?;
        let mut requires = Vec::new();
        let mut ensures = Vec::new();
        while self.consume(Kind::Requires).is_some() {
            requires.push(self.expr(1)?);
            self.expect(Kind::Semicolon)?;
        }
        while self.consume(Kind::Ensures).is_some() {
            ensures.push(self.expr(1)?);
            self.expect(Kind::Semicolon)?;
        }
        let (body, end) = self.block(1)?;
        Ok(Function {
            name: self.text(name).into(),
            name_span: name.span,
            span: covering(start, end),
            params,
            ret,
            requires,
            ensures,
            body,
        })
    }

    fn ty(&mut self) -> Result<Type, Diagnostic> {
        match self.current().kind {
            Kind::Int => {
                self.advance();
                Ok(Type::Int)
            }
            Kind::Bool => {
                self.advance();
                Ok(Type::Bool)
            }
            _ => Err(self.expected("int or bool")),
        }
    }

    fn block(&mut self, depth: usize) -> Result<(Vec<Stmt>, Span), Diagnostic> {
        if depth > MAX_DEPTH {
            return Err(depth_error(self.current().span));
        }
        self.expect(Kind::LBrace)?;
        let mut body = Vec::new();
        while self.current().kind != Kind::RBrace {
            if self.current().kind == Kind::Eof {
                return Err(self.expected("}"));
            }
            body.push(self.statement(depth)?);
        }
        Ok((body, self.advance().span))
    }

    fn statement(&mut self, depth: usize) -> Result<Stmt, Diagnostic> {
        let start = self.current();
        let kind = match start.kind {
            Kind::Let | Kind::Var => {
                self.advance();
                let name = self.expect(Kind::Identifier)?;
                self.expect(Kind::Assign)?;
                if self.consume(Kind::LBracket).is_some() {
                    StmtKind::ArrayBind {
                        name: self.text(name).into(),
                        mutable: start.kind == Kind::Var,
                        init: self.array_init(depth + 1)?,
                    }
                } else {
                    StmtKind::Bind {
                        name: self.text(name).into(),
                        mutable: start.kind == Kind::Var,
                        value: self.expr(depth)?,
                    }
                }
            }
            Kind::Identifier => {
                self.advance();
                if self.consume(Kind::LBracket).is_some() {
                    let index = self.expr(depth + 1)?;
                    self.expect(Kind::RBracket)?;
                    self.expect(Kind::Assign)?;
                    StmtKind::Store {
                        name: self.text(start).into(),
                        index,
                        value: self.expr(depth)?,
                    }
                } else {
                    self.expect(Kind::Assign)?;
                    StmtKind::Assign {
                        name: self.text(start).into(),
                        value: self.expr(depth)?,
                    }
                }
            }
            Kind::Return => {
                self.advance();
                StmtKind::Return(self.expr(depth)?)
            }
            Kind::Print | Kind::Assert => {
                self.advance();
                self.expect(Kind::LParen)?;
                let value = self.expr(depth)?;
                self.expect(Kind::RParen)?;
                if start.kind == Kind::Print {
                    StmtKind::Print(value)
                } else {
                    StmtKind::Assert(value)
                }
            }
            Kind::If => {
                self.advance();
                let cond = self.expr(depth)?;
                let (then_body, mut end) = self.block(depth + 1)?;
                let else_body = if self.consume(Kind::Else).is_some() {
                    let (body, else_end) = self.block(depth + 1)?;
                    end = else_end;
                    body
                } else {
                    Vec::new()
                };
                return Ok(Stmt {
                    kind: StmtKind::If {
                        cond,
                        then_body,
                        else_body,
                    },
                    span: covering(start.span, end),
                });
            }
            Kind::While => {
                self.advance();
                let cond = self.expr(depth)?;
                let (body, end) = self.block(depth + 1)?;
                return Ok(Stmt {
                    kind: StmtKind::While { cond, body },
                    span: covering(start.span, end),
                });
            }
            _ => return Err(self.expected("statement")),
        };
        let end = self.expect(Kind::Semicolon)?.span;
        Ok(Stmt {
            kind,
            span: covering(start.span, end),
        })
    }

    fn array_init(&mut self, depth: usize) -> Result<ArrayInit, Diagnostic> {
        let value = self.expr(depth)?;
        let init = if self.consume(Kind::Semicolon).is_some() {
            let count = self.expect(Kind::Integer)?;
            let count = self
                .text(count)
                .parse::<usize>()
                .map_err(|_| array_length_error(self.text(count), count.span))?;
            ArrayInit::Repeat { value, count }
        } else {
            let mut values = vec![value];
            while self.consume(Kind::Comma).is_some() {
                values.push(self.expr(depth)?);
            }
            ArrayInit::List(values)
        };
        self.expect(Kind::RBracket)?;
        Ok(init)
    }

    fn expr(&mut self, depth: usize) -> Result<Expr, Diagnostic> {
        let parsed = self.binary(1, depth)?;
        if parsed.depth + depth - 1 > MAX_DEPTH {
            return Err(depth_error(parsed.expr.span));
        }
        Ok(parsed.expr)
    }

    // Left-associative precedence climbing. Higher numbers bind more tightly.
    fn binary(&mut self, min_precedence: u8, nesting: usize) -> Result<ParsedExpr, Diagnostic> {
        if nesting > MAX_DEPTH {
            return Err(depth_error(self.current().span));
        }
        let mut left = self.unary(nesting)?;
        while let Some(precedence) = precedence(self.current().kind) {
            if precedence < min_precedence {
                break;
            }
            let operator = self.advance();
            let right = self.binary(precedence + 1, nesting + 1)?;
            let depth = left.depth.max(right.depth) + 1;
            let span = covering(left.expr.span, right.expr.span);
            left = ParsedExpr::new(
                ExprKind::Binary {
                    op: self.text(operator).into(),
                    left: Box::new(left.expr),
                    right: Box::new(right.expr),
                },
                span,
                depth,
            )?;
        }
        Ok(left)
    }

    fn unary(&mut self, nesting: usize) -> Result<ParsedExpr, Diagnostic> {
        if nesting > MAX_DEPTH {
            return Err(depth_error(self.current().span));
        }
        let token = self.current();
        if matches!(token.kind, Kind::Minus | Kind::Bang) {
            self.advance();
            // i64::MIN is the only negative literal whose magnitude cannot be
            // represented as a positive literal. Treat it as one signed value.
            if token.kind == Kind::Minus && self.current().kind == Kind::Integer {
                let literal = self.current();
                let max_magnitude = i64::MAX as u64 + 1;
                match self.text(literal).parse::<u64>() {
                    Ok(magnitude) if magnitude == max_magnitude => {
                        self.advance();
                        return ParsedExpr::new(
                            ExprKind::Int(i64::MIN),
                            covering(token.span, literal.span),
                            1,
                        );
                    }
                    Ok(magnitude) if magnitude < max_magnitude => {}
                    _ => {
                        let span = covering(token.span, literal.span);
                        return Err(integer_error(&self.source[span.start..span.end], span));
                    }
                }
            }
            let value = self.unary(nesting + 1)?;
            let depth = value.depth + 1;
            let span = covering(token.span, value.expr.span);
            ParsedExpr::new(
                ExprKind::Unary {
                    op: self.text(token).into(),
                    value: Box::new(value.expr),
                },
                span,
                depth,
            )
        } else {
            self.primary(nesting)
        }
    }

    fn primary(&mut self, nesting: usize) -> Result<ParsedExpr, Diagnostic> {
        let token = self.current();
        let kind = match token.kind {
            Kind::Integer => {
                self.advance();
                ExprKind::Int(
                    self.text(token)
                        .parse::<i64>()
                        .map_err(|_| integer_error(self.text(token), token.span))?,
                )
            }
            Kind::True | Kind::False => {
                self.advance();
                ExprKind::Bool(token.kind == Kind::True)
            }
            Kind::Identifier => {
                self.advance();
                let name = self.text(token).into();
                if self.consume(Kind::LBracket).is_some() {
                    let index = self.binary(1, nesting + 1)?;
                    let end = self.expect(Kind::RBracket)?.span;
                    return ParsedExpr::new(
                        ExprKind::Index {
                            name,
                            index: Box::new(index.expr),
                        },
                        covering(token.span, end),
                        index.depth + 1,
                    );
                }
                if self.consume(Kind::LParen).is_none() {
                    ExprKind::Var(name)
                } else {
                    let mut args = Vec::new();
                    let mut depth = 1;
                    if self.current().kind != Kind::RParen {
                        loop {
                            let arg = self.binary(1, nesting + 1)?;
                            depth = depth.max(arg.depth + 1);
                            args.push(arg.expr);
                            if self.consume(Kind::Comma).is_none() {
                                break;
                            }
                        }
                    }
                    let end = self.expect(Kind::RParen)?.span;
                    return ParsedExpr::new(
                        ExprKind::Call {
                            name,
                            name_span: token.span,
                            args,
                        },
                        covering(token.span, end),
                        depth,
                    );
                }
            }
            Kind::LParen => {
                self.advance();
                let mut value = self.binary(1, nesting + 1)?;
                let end = self.expect(Kind::RParen)?.span;
                value.expr.span = covering(token.span, end);
                return Ok(value);
            }
            _ => return Err(self.expected("expression")),
        };
        ParsedExpr::new(kind, token.span, 1)
    }
}

fn precedence(kind: Kind) -> Option<u8> {
    Some(match kind {
        Kind::Or => 1,
        Kind::And => 2,
        Kind::Equal | Kind::NotEqual => 3,
        Kind::Less | Kind::LessEqual | Kind::Greater | Kind::GreaterEqual => 4,
        Kind::Plus | Kind::Minus => 5,
        Kind::Star | Kind::Slash | Kind::Percent => 6,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_function_syntax_and_spans() {
        let source = "// café\nfn compute(x: int, b: bool) -> int\n\
            requires x >= 0; requires b; ensures result >= 0; {\n\
            let a = 1; var v = 2; v = v + 3;\n\
            if x > a { return 1; } else { return 2; }\n\
            while v < 10 { v = v + 1; } print(x); assert(b); return min(x, v);\n}";
        let program = parse(source).unwrap();
        let function = &program.functions[0];
        assert_eq!(function.name, "compute");
        assert_eq!(
            &source[function.name_span.start..function.name_span.end],
            "compute"
        );
        assert_eq!(&source[function.span.start..function.span.start + 2], "fn");
        assert_eq!(function.span.end, source.len());
        assert_eq!(function.ret, Type::Int);
        assert_eq!(function.params[1].ty, Type::Bool);
        assert_eq!(function.requires.len(), 2);
        assert_eq!(function.ensures.len(), 1);
        assert_eq!(function.body.len(), 8);
        assert!(matches!(
            function.body[0].kind,
            StmtKind::Bind { mutable: false, .. }
        ));
        assert!(matches!(
            function.body[1].kind,
            StmtKind::Bind { mutable: true, .. }
        ));
        assert!(matches!(function.body[2].kind, StmtKind::Assign { .. }));
        assert!(matches!(function.body[3].kind, StmtKind::If { .. }));
        assert!(matches!(function.body[4].kind, StmtKind::While { .. }));
        assert!(matches!(function.body[5].kind, StmtKind::Print(_)));
        assert!(matches!(function.body[6].kind, StmtKind::Assert(_)));
        let StmtKind::Return(Expr {
            kind:
                ExprKind::Call {
                    name,
                    name_span,
                    args,
                },
            ..
        }) = &function.body[7].kind
        else {
            panic!("expected a call in the return statement");
        };
        assert_eq!(name, "min");
        assert_eq!(&source[name_span.start..name_span.end], "min");
        assert_eq!(args.len(), 2);
    }

    #[test]
    fn arrays_and_index_operands_keep_their_source_spans() {
        let source = "// café\nfn main() -> int { let a = [1, -2, 3]; var b = [a[0]; 100]; b[a[1] + 2] = a[b[3]]; return -b[0] * len(a); }";
        let program = parse(source).unwrap();
        let body = &program.functions[0].body;
        let text = |span: Span| &source[span.start..span.end];
        let StmtKind::ArrayBind {
            name,
            mutable: false,
            init: ArrayInit::List(values),
        } = &body[0].kind
        else {
            panic!("expected immutable array literal");
        };
        assert_eq!(name, "a");
        assert_eq!(text(body[0].span), "let a = [1, -2, 3];");
        assert_eq!(
            values
                .iter()
                .map(|value| text(value.span))
                .collect::<Vec<_>>(),
            ["1", "-2", "3"]
        );
        let StmtKind::ArrayBind {
            name,
            mutable: true,
            init: ArrayInit::Repeat { value, count },
        } = &body[1].kind
        else {
            panic!("expected mutable array repetition");
        };
        assert_eq!(name, "b");
        assert_eq!(*count, 100);
        assert_eq!(text(value.span), "a[0]");
        assert!(matches!(&value.kind, ExprKind::Index { name, index }
            if name == "a" && text(index.span) == "0"));

        let StmtKind::Store { name, index, value } = &body[2].kind else {
            panic!("expected an indexed assignment");
        };
        assert_eq!(name, "b");
        assert_eq!(text(body[2].span), "b[a[1] + 2] = a[b[3]];");
        assert_eq!(text(index.span), "a[1] + 2");
        assert_eq!(text(value.span), "a[b[3]]");
        let ExprKind::Binary { op, left, right } = &index.kind else {
            panic!("expected a sum as the store index");
        };
        assert_eq!(op, "+");
        assert!(matches!(&left.kind, ExprKind::Index { name, index }
            if name == "a" && text(index.span) == "1"));
        assert_eq!(text(right.span), "2");
        let ExprKind::Index { name, index } = &value.kind else {
            panic!("expected an indexed read");
        };
        assert_eq!(name, "a");
        assert_eq!(text(index.span), "b[3]");
        assert!(matches!(&index.kind, ExprKind::Index { name, index }
            if name == "b" && text(index.span) == "3"));

        let StmtKind::Return(Expr {
            kind: ExprKind::Binary { op, left, right },
            ..
        }) = &body[3].kind
        else {
            panic!("expected a product in the return statement");
        };
        assert_eq!(op, "*");
        assert!(matches!(&left.kind, ExprKind::Unary { op, value }
            if op == "-" && text(value.span) == "b[0]"));
        assert!(matches!(&right.kind, ExprKind::Call { name, args, .. }
            if name == "len" && matches!(&args[..], [Expr { kind: ExprKind::Var(name), .. }] if name == "a")));
    }

    #[test]
    fn malformed_array_syntax_reports_the_offending_token() {
        let prefix = "fn main() -> int { ";
        for (marked, expected) in [
            ("let a = [|]|;", "expression"),
            ("let a = [1,|]|;", "expression"),
            ("let a = [1; |-|2];", "integer"),
            ("let a = [1; |+|2];", "integer"),
            ("let a = [1; |n|];", "integer"),
            ("let a = [1; 2|+|3];", "]"),
            ("let a = [1, 2|;|3];", "]"),
            ("let a = [|[|1]];", "expression"),
            ("let a = [1] |+| 2;", ";"),
            ("a = |[|1];", "expression"),
            ("a[|]| = 1;", "expression"),
            ("a[1 |=| 2;", "]"),
            ("a[1]|[|2] = 3;", "="),
            ("return |[|1];", "expression"),
            ("return a[1]|[|2];", ";"),
            ("return f()|[|1];", ";"),
        ] {
            let (before, rest) = marked.split_once('|').unwrap();
            let (token, after) = rest.split_once('|').unwrap();
            let source = format!("{prefix}{before}{token}{after} }}");
            let diagnostic = parse(&source).unwrap_err();
            let start = prefix.len() + before.len();
            assert_eq!(diagnostic.code, "E_PARSE_EXPECTED", "{source}");
            assert_eq!(diagnostic.expected.as_deref(), Some(expected), "{source}");
            assert_eq!(
                diagnostic.span,
                Span {
                    start,
                    end: start + token.len(),
                },
                "{source}"
            );
        }
    }

    #[test]
    fn array_repetitions_parse_unsigned_counts_without_expansion() {
        let largest = usize::MAX;
        let source = format!(
            "fn main() -> int {{ let a = [1]; var b = [2; 0]; var c = [3; {largest}]; return 0; }}"
        );
        let program = parse(&source).unwrap();
        let body = &program.functions[0].body;
        assert!(matches!(&body[0].kind, StmtKind::ArrayBind {
            init: ArrayInit::List(values), .. } if values.len() == 1));
        for (stmt, expected) in body[1..3].iter().zip([0, largest]) {
            assert!(matches!(stmt.kind, StmtKind::ArrayBind {
                init: ArrayInit::Repeat { count, .. }, .. } if count == expected));
        }
        let oversized = format!("{largest}0");
        let source = format!("fn main() -> int {{ var a = [1; {oversized}]; return 0; }}");
        let diagnostic = parse(&source).unwrap_err();
        let start = source.find(&oversized).unwrap();
        assert_eq!(diagnostic.code, "E_PARSE_ARRAY_LENGTH_RANGE");
        assert_eq!(
            diagnostic.span,
            Span {
                start,
                end: start + oversized.len(),
            }
        );
    }

    #[test]
    fn array_indexing_and_initialization_share_the_depth_limit() {
        for (before, after, enclosing_depth) in [
            ("return ", ";", 1),
            ("let b = [", "]; return 0;", 2),
            ("var b = [", "; 2]; return 0;", 2),
            ("b[", "] = 1; return 0;", 2),
        ] {
            let count = MAX_DEPTH - enclosing_depth;
            let make_source = |count: usize| {
                format!(
                    "fn main() -> int {{ {before}{}0{}{after} }}",
                    "a[".repeat(count),
                    "]".repeat(count)
                )
            };
            assert!(parse(&make_source(count)).is_ok());
            let source = make_source(count + 1);
            let diagnostic = parse(&source).unwrap_err();
            let start = source.find('0').unwrap();
            assert_eq!(diagnostic.code, "E_PARSE_DEPTH");
            assert_eq!(
                diagnostic.span,
                Span {
                    start,
                    end: start + 1
                }
            );
        }
    }

    #[test]
    fn operators_bind_with_standard_precedence_and_left_associativity() {
        let program =
            parse("fn main() -> bool { return 1 - 2 - 3 * 4 == 5 || false && !true; }").unwrap();
        let StmtKind::Return(expr) = &program.functions[0].body[0].kind else {
            panic!()
        };
        let ExprKind::Binary { op, left, right } = &expr.kind else {
            panic!()
        };
        assert_eq!(op, "||");
        let ExprKind::Binary {
            op,
            left: arithmetic,
            ..
        } = &left.kind
        else {
            panic!()
        };
        assert_eq!(op, "==");
        let ExprKind::Binary {
            op,
            left: first_difference,
            right: product,
        } = &arithmetic.kind
        else {
            panic!()
        };
        assert_eq!(op, "-");
        assert!(matches!(&first_difference.kind, ExprKind::Binary { op, .. } if op == "-"));
        assert!(matches!(&product.kind, ExprKind::Binary { op, .. } if op == "*"));
        let ExprKind::Binary {
            op,
            right: negation,
            ..
        } = &right.kind
        else {
            panic!()
        };
        assert_eq!(op, "&&");
        assert!(matches!(&negation.kind, ExprKind::Unary { op, .. } if op == "!"));
    }

    #[test]
    fn signed_integer_limits_and_overflow() {
        let program = parse("fn min_int() -> int { return -9223372036854775808; }\nfn max_int() -> int { return 9223372036854775807; }").unwrap();
        assert!(matches!(
            &program.functions[0].body[0].kind,
            StmtKind::Return(Expr {
                kind: ExprKind::Int(i64::MIN),
                ..
            })
        ));
        assert!(matches!(
            &program.functions[1].body[0].kind,
            StmtKind::Return(Expr {
                kind: ExprKind::Int(i64::MAX),
                ..
            })
        ));
        let invalid = "fn main() -> int { return 9223372036854775808; }";
        let diagnostic = parse(invalid).unwrap_err();
        assert_eq!(diagnostic.code, "E_PARSE_INTEGER_RANGE");
        assert_eq!(
            &invalid[diagnostic.span.start..diagnostic.span.end],
            "9223372036854775808"
        );
        let invalid = "fn main() -> int { return -9223372036854775809; }";
        let diagnostic = parse(invalid).unwrap_err();
        assert_eq!(diagnostic.code, "E_PARSE_INTEGER_RANGE");
        assert_eq!(
            &invalid[diagnostic.span.start..diagnostic.span.end],
            "-9223372036854775809"
        );
    }

    #[test]
    fn precise_diagnostics_for_lexical_and_syntax_errors() {
        let source = "// état\nfn main() -> int { return π; }";
        let diagnostic = parse(source).unwrap_err();
        assert_eq!(diagnostic.code, "E_LEX_CHARACTER");
        assert_eq!(&source[diagnostic.span.start..diagnostic.span.end], "π");
        let source = "fn main() -> int { return 3 }";
        let diagnostic = parse(source).unwrap_err();
        assert_eq!(diagnostic.code, "E_PARSE_EXPECTED");
        assert_eq!(diagnostic.expected.as_deref(), Some(";"));
        assert_eq!(&source[diagnostic.span.start..diagnostic.span.end], "}");
        let source = "fn main() -> int { return 3;";
        let diagnostic = parse(source).unwrap_err();
        assert_eq!(
            diagnostic.span,
            Span {
                start: source.len(),
                end: source.len()
            }
        );
        assert_eq!(diagnostic.expected.as_deref(), Some("}"));
    }

    #[test]
    fn guards_deep_syntax_and_binary_chain() {
        let deep_expressions = [
            format!(
                "{}1{}",
                "(".repeat(MAX_DEPTH + 1),
                ")".repeat(MAX_DEPTH + 1)
            ),
            format!("{}1", "-".repeat(MAX_DEPTH + 1)),
            format!("1{}", "+ 1".repeat(MAX_DEPTH + 1)),
            format!(
                "{}1{}",
                "abs(".repeat(MAX_DEPTH + 1),
                ")".repeat(MAX_DEPTH + 1)
            ),
        ];
        for expression in deep_expressions {
            let source = format!("fn main() -> int {{ return {expression}; }}");
            assert_eq!(parse(&source).unwrap_err().code, "E_PARSE_DEPTH");
        }
        let source = format!(
            "fn main() -> int {{ {}return 0; {}}}",
            "if true {".repeat(MAX_DEPTH),
            "}".repeat(MAX_DEPTH)
        );
        assert_eq!(parse(&source).unwrap_err().code, "E_PARSE_DEPTH");
        // Statement and expression nesting consume the same depth budget.
        let source = format!(
            "fn main() -> int {{ {}return {}1{}; {}}}",
            "if true {".repeat(MAX_DEPTH - 1),
            "abs(".repeat(MAX_DEPTH - 1),
            ")".repeat(MAX_DEPTH - 1),
            "}".repeat(MAX_DEPTH - 1)
        );
        assert_eq!(parse(&source).unwrap_err().code, "E_PARSE_DEPTH");
        let source = format!(
            "fn main() -> int {{ {}return {}1{}; {}}}",
            "if true {".repeat(MAX_DEPTH / 2 - 1),
            "abs(".repeat(MAX_DEPTH / 2),
            ")".repeat(MAX_DEPTH / 2),
            "}".repeat(MAX_DEPTH / 2 - 1)
        );
        assert!(parse(&source).is_ok());
    }

    #[test]
    fn identifiers_follow_lexical_rules() {
        for valid in ["abc", "_", "_7abc", "arg", "result", "println"] {
            assert!(is_identifier(valid));
        }
        for invalid in [
            "", "7abc", "let", "assert", "int", "fn", "a b", "a-b", "é", "a!",
        ] {
            assert!(!is_identifier(invalid));
        }
    }
}
