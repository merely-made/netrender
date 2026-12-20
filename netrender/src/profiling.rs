use std::time::Duration;
mod thread_cpu;
pub use thread_cpu::{ThreadCpuStamp, current_thread_cpu_time};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

#[derive(Debug, Clone)]
pub struct NamedSpan {
    pub name: &'static str,
    pub duration: Duration,
}

#[derive(Debug, Clone)]
pub struct FrameTimings {
    pub total: Duration,
    pub spans: Vec<NamedSpan>,
}

impl FrameTimings {
    pub fn empty() -> Self {
        Self {
            total: Duration::ZERO,
            spans: Vec::new(),
        }
    }

    pub fn record(&mut self, name: &'static str, duration: Duration) {
        self.spans.push(NamedSpan { name, duration });
    }

    pub fn span(&self, name: &str) -> Option<Duration> {
        self.spans
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.duration)
    }
}

pub struct Span {
    name: &'static str,
    started: Instant,
}

impl Span {
    pub fn start(name: &'static str) -> Self {
        Self {
            name,
            started: Instant::now(),
        }
    }

    pub fn stop_recording(self, timings: &mut FrameTimings) {
        let duration = self.started.elapsed();
        timings.record(self.name, duration);
    }

    pub fn stop(self) -> Duration {
        self.started.elapsed()
    }
}
