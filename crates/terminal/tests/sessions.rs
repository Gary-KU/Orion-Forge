//! Explicit resource test. Run serially, not as part of a normal cargo test.
#![cfg(windows)]
use forge_terminal::{Frame, Terminal};
use std::thread::sleep;
use std::time::{Duration, Instant};

fn text(frame: &Frame) -> String {
    frame
        .lines
        .iter()
        .flatten()
        .map(|r| r.text.as_str())
        .collect()
}
#[test]
#[ignore = "starts 100 real ConPTY sessions"]
fn hundred_live_sessions() {
    const N: usize = 100;
    let start = Instant::now();
    let cmd = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32")
        .join("cmd.exe");
    let args = ["/d", "/q", "/k"].map(String::from);
    let mut all = Vec::with_capacity(N);
    for _ in 0..N {
        all.push(
            Terminal::spawn(cmd.to_str().unwrap(), &args, &std::env::temp_dir(), 90, 24).unwrap(),
        );
    }
    for term in &mut all {
        assert!(term.send(b"set /a 876500+21\r"));
    }
    let mut frames = vec![Frame::default(); N];
    let mut ready = [false; N];
    let deadline = Instant::now() + Duration::from_secs(30);
    while ready.contains(&false) {
        for (i, t) in all.iter().enumerate() {
            if !ready[i] && t.changed() {
                t.update_frame(&mut frames[i]);
                assert!(!frames[i].exited, "unexpected exit {}", text(&frames[i]));
                ready[i] = text(&frames[i]).contains("876521");
            }
        }
        assert!(
            Instant::now() < deadline,
            "only {} ready; first frame {:?}",
            ready.iter().filter(|r| **r).count(),
            text(&frames[0]).trim()
        );
        sleep(Duration::from_millis(1));
    }
    println!(
        "{} concurrently live shells ready in {:?}",
        N,
        start.elapsed()
    );
    let mut sent = Vec::new();
    for (i, t) in all.iter_mut().enumerate() {
        sent.push(Instant::now());
        assert!(t.send(format!("set /a 250000+{}\r", i + 101).as_bytes()));
    }
    let mut latency = [0u64; N];
    let deadline = Instant::now() + Duration::from_secs(15);
    while latency.contains(&0) {
        for (i, t) in all.iter().enumerate() {
            if latency[i] == 0 && t.changed() {
                t.update_frame(&mut frames[i]);
                if text(&frames[i]).contains(&(250101 + i).to_string()) {
                    latency[i] = sent[i].elapsed().as_micros().max(1) as u64;
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "missing output for {} tabs",
            latency.iter().filter(|t| **t == 0).count()
        );
        sleep(Duration::from_millis(1));
    }
    latency.sort_unstable();
    println!(
        "us enqueue to observed arithmetic result, p50={} p95={} p99={} max={}",
        latency[49], latency[94], latency[98], latency[99]
    );
    for t in &mut all {
        assert!(t.send(b"exit\r"));
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    while all.iter().any(|t| !t.snapshot().exited) {
        assert!(Instant::now() < deadline, "exit timeout");
        sleep(Duration::from_millis(5));
    }
}
