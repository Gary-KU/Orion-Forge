//! Run with cargo run --release --locked -p forge-editor --example syntax_bench.
//! Measure complete analysis calls on identical immutable source snapshots.
//! Viewport consistency is checked outside the timed section.
use forge_editor::{Document, Syntax, SyntaxInput, analyze};
use std::{hint::black_box, path::Path, time::Instant};

fn timed(path: &Path, input: SyntaxInput, old: Option<&Syntax>) -> (Syntax, f64) {
    let start = Instant::now();
    let result = black_box(analyze(path, input, old).unwrap());
    (result, start.elapsed().as_secs_f64() * 1e3)
}

fn bench(path: &str, line: &str, col: usize) {
    const ROWS: usize = 1024;
    const SAMPLES: usize = 31;
    let path = Path::new(path);
    let source = line.repeat(ROWS);
    let mut doc = Document::from_remote(&source).unwrap();
    let mut prev = analyze(path, doc.syntax_input().unwrap(), None).unwrap();
    let mut full = Vec::new();
    let mut inc = Vec::new();
    for i in 0..SAMPLES + 4 {
        let row = (i * 137 + 17) % ROWS;
        doc.set_cursor(row, col);
        doc.delete();
        doc.insert(if i % 2 == 0 { "2" } else { "3" });
        let input = doc.syntax_input().unwrap();
        // Alternate order to reduce bias from always measuring one path first.
        let ((new, a), (updated, b)) = if i % 2 == 0 {
            (
                timed(path, input.clone(), None),
                timed(path, input, Some(&prev)),
            )
        } else {
            let second = timed(path, input.clone(), Some(&prev));
            (timed(path, input, None), second)
        };
        assert!(updated.is_incremental());
        for y in row.saturating_sub(1)..=(row + 1).min(ROWS - 1) {
            assert_eq!(new.line(y), updated.line(y));
        }
        if i >= 4 {
            full.push(a);
            inc.push(b);
        }
        prev = updated;
    }
    full.sort_by(f64::total_cmp);
    inc.sort_by(f64::total_cmp);
    println!(
        "{} rows={ROWS} bytes={} samples={SAMPLES} full_p50_ms={:.4} inc_p50_ms={:.4} full_p95_ms={:.4} inc_p95_ms={:.4} ratio={:.2}x",
        path.display(),
        source.len(),
        full[15],
        inc[15],
        full[29],
        inc[29],
        full[15] / inc[15]
    );
}

fn main() {
    let rust = "fn sample() -> u32 { 1 + 45 } // 示例\n";
    let css = ".example { color: #123; margin: 1px; }\n";
    bench("fixture.rs", rust, rust.find('1').unwrap());
    bench("fixture.css", css, css.find("1px").unwrap());
}
