// Sort eight signed CLI inputs in place and emit one value per line.
fn main() -> int {
    var values = [arg(0), arg(1), arg(2), arg(3), arg(4), arg(5), arg(6), arg(7)];
    var i = 1;
    while i < len(values) {
        let key = values[i];
        var j = i;
        while j > 0 && values[j - 1] > key {
            values[j] = values[j - 1];
            j = j - 1;
        }
        values[j] = key;
        i = i + 1;
    }
    i = 0;
    while i < len(values) - 1 {
        assert(values[i] <= values[i + 1]);
        print(values[i]);
        i = i + 1;
    }
    return values[i];
}
