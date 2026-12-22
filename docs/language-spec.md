# Pinkybit 0.1

A program is UTF-8 text with one or more uniquely named functions. ASCII identifiers match `[A-Za-z_][A-Za-z_0-9]*` excluding keywords. Whitespace separates tokens. A double slash starts a comment through the end of the line. Identifiers are case sensitive. Function declarations can appear in any order, including mutual recursion.

```text
function  = "fn" name "(" [parameter {"," parameter}] ")" "->" type
            {"requires" expr ";"} {"ensures" expr ";"} block
parameter = name ":" type
type      = "int" | "bool"
block     = "{" {statement} "}"
statement = ("let" | "var") name "=" (expr | array) ";"
          | name ["[" expr "]"] "=" expr ";"
          | "if" expr block ["else" block] | "while" expr block
          | "return" expr ";" | ("assert" | "print") "(" expr ")" ";"
array     = "[" expr ({"," expr} | ";" unsigned_integer) "]"
atom      = integer | "true" | "false" | name | "(" expr ")"
          | name "[" expr "]"
          | name "(" [expr {"," expr}] ")"
```

Expressions use atoms and these operators in descending precedence. Unary `!` and `-` nest rightward. All binary levels associate left.

| Operators | Types |
|---|---|
| `!`, unary `-` | bool to bool, int to int respectively |
| `* / %` | int × int → int |
| `+ -` | int × int → int |
| `< <= > >=` | int × int → bool |
| `== !=` | two values of the same type → bool |
| `&&` | bool × bool → bool |
| `||` | bool × bool → bool |

Evaluate operands and arguments left to right. Short-circuit conjunction and disjunction. Integers are signed 64-bit decimal values. The negative minimum literal is supported. Division truncates toward zero and remainder follows the dividend. Overflow traps on all builds, including negation, absolute value and both division and remainder of the minimum by -1. Zero divisors trap. No implicit conversions exist.

Parameters and `let` bindings are immutable. Only `var` permits assignment, with the original inferred type. A binding lives to its block's end. No local may shadow another live local or parameter. Functions have a separate namespace. Conditions and assertions require bool. Every path must return the declared type. The checker treats loops as possibly skipped and rejects statements after guaranteed returns.

Preconditions run in order at entry. Postconditions see immutable parameters and the special value `result`, reserved against local binding. Both require bool and prohibit direct or transitive I/O. They may trap, recurse or diverge. Failed assertions and contracts terminate the program. No static verification of their truth occurs.

The required entry is `fn main() -> int`. The process prints its return value as a decimal line, then exits successfully. Explicit `print(x);` emits another integer line. Builtins `abs(x)`, `min(a,b)`, `max(a,b)` and `arg(i)` take and return integers. The first CLI argument has index zero. Optional leading signs are allowed. Missing, invalid and out-of-range arguments trap.

`pinkybit test` runs functions named with the `test_` prefix in declaration order instead of calling main. Each must have zero arguments, return bool and have no inferred I/O. The first false result or trap stops the suite. Missing tests or invalid signatures fail the command. See [gcd.pb](../examples/gcd.pb) for a bounded property check.

## Local arrays

An array is a fixed, nonempty sequence of signed integers. Only a declaration can construct one. In `let a = [f(1), f(2)];` the expressions run once each from left to right. In `var b = [f(3); 16];` the value runs once and is copied into every cell. The length after the semicolon must be a positive decimal integer literal. The new name comes into scope after initialization. Entering the block again reinitializes the array.

`len(a)` returns the number of cells as an int. A read `a[i]` checks the signed index against the half-open interval from zero to the length. A store `b[i] = value;` requires a mutable array. It evaluates and checks the index once before evaluating the right-hand side. On failure the program exits with `PINKYBIT_RUNTIME_BOUNDS`, the index expression span, signed actual index and expected bounds. Even literal indices follow runtime reachability and short-circuit rules.

There is no whole-array assignment, equality, copying, argument passing or return. Each declared cell counts toward the [frame budget](memory-model.md). See the [sort example](../examples/sort.pb).
