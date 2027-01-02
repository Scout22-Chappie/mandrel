//! Opt-in wall-clock events. No changes to protocol payloads or assets.
use std::{sync::LazyLock, time::Instant};

pub static ENABLED: LazyLock<bool> = LazyLock::new(|| std::env::var_os("MANDREL_PERF").is_some());

pub struct Span(&'static str, Option<Instant>);

#[inline]
pub fn span(label: &'static str) -> Span {
    Span(label, ENABLED.then(Instant::now))
}

pub fn event(label: &str, value: u64) {
    if *ENABLED {
        eprintln!("mandrel.perf {label} {value}");
    }
}
impl Drop for Span {
    fn drop(&mut self) {
        if let Some(t) = self.1 {
            event(self.0, t.elapsed().as_nanos() as u64);
        }
    }
}
