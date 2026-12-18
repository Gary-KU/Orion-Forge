//! Compile with rustc -g -C opt-level=0. Two separate executable source lines.
#[inline(never)]
fn calculate(left: i32) -> i32 {
    let right = std::hint::black_box(11_i32);
    let sum = left + right; // breakpoint
    let result = sum * 2;
    std::hint::black_box(result)
}

fn main() {
    assert_eq!(calculate(7), 36);
}
