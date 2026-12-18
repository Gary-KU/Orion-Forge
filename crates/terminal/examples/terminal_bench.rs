//! Reproducible parser and frame collection microbenchmark, without PTY I/O or GUI.
use alacritty_terminal::{
    Term,
    event::VoidListener,
    term::{Config, test::TermSize},
    vte::ansi::Processor,
};
use forge_terminal::Frame;
use std::{hint::black_box, time::Instant};

fn terminal() -> Term<VoidListener> {
    Term::new(
        Config {
            scrolling_history: 4000,
            ..Config::default()
        },
        &TermSize::new(120, 40),
        VoidListener,
    )
}

fn median(mut run: impl FnMut()) -> f64 {
    run();
    let mut samples = [0.; 7];
    for s in &mut samples {
        let start = Instant::now();
        run();
        *s = start.elapsed().as_secs_f64();
    }
    samples.sort_by(f64::total_cmp);
    samples[3]
}

// Count every emitted scalar and control without touching a screen. The
// checksum is observed, so code generation cannot elide printable text.
#[derive(Default)]
struct Count(u64);
impl alacritty_terminal::vte::Perform for Count {
    fn print(&mut self, ch: char) {
        self.0 = self.0.wrapping_add(ch as u64);
    }
    fn execute(&mut self, b: u8) {
        self.0 = self.0.wrapping_add(b as u64);
    }
}
fn parser_speed(name: &str, line: &str) {
    let bytes = line.repeat(1024 * 1024 / line.len());
    let mut vte = alacritty_terminal::vte::Parser::new();
    let mut count = Count::default();
    let parse_seconds = median(|| {
        for chunk in bytes.as_bytes().chunks(16384) {
            vte.advance(&mut count, black_box(chunk));
        }
        black_box(count.0);
    });
    println!(
        "VTE only {name}: {:.2} MB/s",
        bytes.len() as f64 / 1_000_000. / parse_seconds
    );
    let mut term = terminal();
    let mut parser: Processor = Processor::default();
    let seconds = median(|| {
        for chunk in bytes.as_bytes().chunks(16384) {
            parser.advance(&mut term, black_box(chunk));
        }
        black_box(&term);
    });
    println!(
        "{name:<10} {:>9.2} MiB/s ({} B/sample)",
        bytes.len() as f64 / 1048576. / seconds,
        bytes.len()
    );
}

fn frames(full: bool, scroll: bool) -> f64 {
    let mut term = terminal();
    let mut parser: Processor = Processor::default();
    let row = "\x1b[32mSUCCESS\x1b[0m build.rs::build_project   你好  1280 files   213 ms\r\n";
    parser.advance(&mut term, row.repeat(40).as_bytes());
    let mut frame = Frame::default();
    frame.refresh(&mut term, false);
    let edits = if scroll {
        [row.as_bytes(); 2]
    } else {
        [
            b"\r\x1b[36mprogress: 41%\x1b[0m".as_slice(),
            b"\r\x1b[36mprogress: 42%\x1b[0m".as_slice(),
        ]
    };
    const COUNT: usize = 1000;
    let seconds = median(|| {
        for i in 0..COUNT {
            parser.advance(&mut term, black_box(edits[i % 2]));
            if full {
                frame = Frame::capture(&term, false);
            } else {
                frame.refresh(&mut term, false);
            }
            black_box(&frame);
        }
    });
    assert_eq!(frame, Frame::capture(&term, false));
    seconds * 1e6 / COUNT as f64
}

fn main() {
    parser_speed(
        "ASCII",
        "[INFO] compiling workspace: 148 files read, 142 unchanged, 6 updated\r\n",
    );
    parser_speed(
        "UTF-8",
        "成功编译终端组件，保留组合字符 e\u{301}，支持宽字符和中文输出。\r\n",
    );
    parser_speed(
        "ANSI",
        "\x1b[1;32mSUCCESS\x1b[0m \x1b[38;2;73;138;220mcompiler\x1b[0m took \x1b[33m123ms\x1b[0m\r\n",
    );
    for scroll in [false, true] {
        let full = frames(true, scroll);
        let incremental = frames(false, scroll);
        println!(
            "{}: full {:.3} us, incremental {:.3} us, {:.2}x",
            if scroll { "scroll" } else { "one row" },
            full,
            incremental,
            full / incremental
        );
    }
}
