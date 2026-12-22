//! Builtins. The backend lowers len directly, the others use runtime/native.c.
pub fn arity(name: &str) -> Option<usize> {
    match name {
        "abs" | "arg" | "len" => Some(1),
        "min" | "max" => Some(2),
        _ => None,
    }
}
