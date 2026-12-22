// Tiered discount in cents. Discard fractional cents.
fn discount(cents: int) -> int
requires cents >= 0;
ensures result >= 0 && result <= cents;
{
    if cents >= 10000 {
        return cents / 10;
    }
    return 0;
}

fn total(cents: int) -> int {
    return cents - discount(cents);
}

fn main() -> int {
    assert(total(9999) == 9999);
    assert(total(10000) == 9000);
    return total(arg(0));
}
