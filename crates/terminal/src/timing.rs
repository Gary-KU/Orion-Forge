//! Opt-in diagnostics. No text, host names or input values are collected.
//! Keep the leading read of a burst, not the last read before presentation.
use std::{sync::Mutex, time::Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameTiming {
    pub read: Instant,
    pub wake: Option<Instant>,
    pub pull: Instant,
    pub ready: Instant,
}

#[derive(Default)]
struct Pending {
    first: Option<Instant>,
    wake: Option<Instant>,
}

pub(super) struct Trace(Option<Mutex<Pending>>);
impl Trace {
    pub fn new() -> Self {
        Self(
            (std::env::var_os("FORGETERM_FRAME_TIMING").as_deref() == Some("1".as_ref()))
                .then(Mutex::default),
        )
    }
    pub fn enabled(&self) -> bool {
        self.0.is_some()
    }
    pub fn received(&self, at: Instant) {
        if let Some(pending) = &self.0 {
            pending.lock().unwrap().first.get_or_insert(at);
        }
    }
    pub fn wake(&self) {
        if let Some(pending) = &self.0 {
            let mut p = pending.lock().unwrap();
            if p.first.is_some() {
                p.wake.get_or_insert_with(Instant::now);
            }
        }
    }
    pub fn pull(&self) -> Option<FrameTiming> {
        let mut pending = self.0.as_ref()?.lock().unwrap();
        let first = pending.first.take()?;
        let now = Instant::now();
        Some(FrameTiming {
            read: first,
            wake: pending.wake.take(),
            pull: now,
            ready: now,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timing_consumes_only_the_leading_read_and_does_not_invent_a_wake() {
        let t = Trace(Some(Mutex::default()));
        t.wake();
        let at = Instant::now();
        t.received(at);
        t.received(Instant::now());
        let frame = t.pull().unwrap();
        assert_eq!(frame.read, at);
        assert!(frame.wake.is_none());
        assert!(t.pull().is_none());
        t.received(Instant::now());
        t.wake();
        let frame = t.pull().unwrap();
        assert!(frame.read <= frame.wake.unwrap() && frame.wake.unwrap() <= frame.pull);
    }
}
