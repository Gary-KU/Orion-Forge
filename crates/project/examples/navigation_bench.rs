//! Reproducible hot-filesystem latency. Fixture creation and assertions are untimed.
use forge_project::{css, search, tree};
use std::{fs, path::Path, sync::atomic::AtomicBool, time::Instant};

fn measure(name: &str, expected: usize, mut run: impl FnMut() -> usize) {
    assert_eq!(run(), expected);
    let mut times = [0; 21];
    for sample in &mut times {
        let start = Instant::now();
        let actual = run();
        *sample = start.elapsed().as_micros();
        assert_eq!(actual, expected);
    }
    times.sort_unstable();
    println!(
        "{name} n=21 hits={expected} p50_us={} p95_us={} max_us={}",
        times[10], times[19], times[20]
    );
}

fn main() {
    let fixture = tempfile::Builder::new()
        .prefix("forge-nav-")
        .tempdir()
        .unwrap();
    let root = &fixture.path().canonicalize().unwrap();
    let cancel = AtomicBool::new(false);
    let mut files = Vec::new();
    for group in 0..32 {
        let dir = root.join(format!("module-{group}"));
        fs::create_dir(&dir).unwrap();
        for n in 0..32 {
            let rule = if n == 0 {
                ".a{color:var(--accent)}"
            } else {
                ".b{color:var(--other)}"
            };
            let path = dir.join(format!("view-{n}.css"));
            fs::write(&path, rule).unwrap();
            files.push(path);
        }
    }
    println!("fixture directories=32 css_files=1024 warmup=1");
    if std::env::args().any(|a| a == "--profile") {
        measure("path_checks", 1024, || {
            files.iter().filter(|file| css::allowed(root, file)).count()
        });
        measure("read_only", 1024, || {
            files
                .iter()
                .filter(|file| !fs::read(file).unwrap().is_empty())
                .count()
        });
        return;
    }
    measure("flat_search_cap", 100, || {
        search(root, "", &cancel).unwrap().len()
    });
    measure("tree_root", 32, || {
        tree::list(root, Path::new(""), &cancel).unwrap().len()
    });
    measure("tree_child", 32, || {
        tree::list(root, Path::new("module-12"), &cancel)
            .unwrap()
            .len()
    });
    measure("css_references", 32, || {
        css::references(root, "--accent", &cancel).unwrap().len()
    });
}
