fn prime(n: int) -> bool {
    if n < 2 { return false; }
    var i = 2;
    while i <= n / i {
        if n % i == 0 { return false; }
        i = i + 1;
    }
    return true;
}

fn main() -> int {
    let limit = arg(0);
    var n = 2;
    var count = 0;
    while n < limit {
        if prime(n) { count = count + 1; }
        n = n + 1;
    }
    return count;
}
