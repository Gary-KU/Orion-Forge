//! Compile with rustc -g -C opt-level=0. Step once between breakpoints.
#[inline(never)]
fn calculate(left: i32) -> i32 {
    let right = std::hint::black_box(11_i32);
    let sum = left + right; // breakpoint
    let result = sum * 2;
    let checked = result + 1; // second breakpoint
    std::hint::black_box(checked) - 1
}

fn main() {
    assert_eq!(calculate(7), 36);
}
