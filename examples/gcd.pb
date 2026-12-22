// Greatest common divisor of two nonnegative inputs.
fn gcd(a: int, b: int) -> int
requires a >= 0 && b >= 0;
ensures result >= 0;
ensures result == 0 || (a % result == 0 && b % result == 0);
{
    var x = a;
    var y = b;
    while y != 0 {
        let r = x % y;
        x = y;
        y = r;
    }
    return x;
}

fn main() -> int {
    return gcd(arg(0), arg(1));
}

fn test_zero() -> bool {
    return gcd(0, 0) == 0 && gcd(10, 0) == 10;
}

// Check symmetry and a brute-force greatest-divisor oracle on a finite grid.
fn test_small_pairs() -> bool {
    var a = 1;
    while a <= 50 {
        var b = 1;
        while b <= 50 {
            var d = min(a, b);
            while a % d != 0 || b % d != 0 { d = d - 1; }
            if gcd(a, b) != d || gcd(b, a) != d { return false; }
            b = b + 1;
        }
        a = a + 1;
    }
    return true;
}
