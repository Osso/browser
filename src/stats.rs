//! Frame rate and per-frame cost, logged every five seconds.

use std::time::{Duration, Instant};

pub struct FrameStats {
    stage: &'static str,
    since: Option<Instant>,
    frames: u32,
    cost: Duration,
}

impl FrameStats {
    pub fn new(stage: &'static str) -> Self {
        Self {
            stage,
            since: None,
            frames: 0,
            cost: Duration::ZERO,
        }
    }

    pub fn record(&mut self, cost: Duration) {
        let since = *self.since.get_or_insert_with(Instant::now);
        self.frames += 1;
        self.cost += cost;
        let elapsed = since.elapsed();
        if elapsed >= Duration::from_secs(5) {
            log::info!(
                "{}: {:.1} frames/s, {:.2} ms/frame",
                self.stage,
                f64::from(self.frames) / elapsed.as_secs_f64(),
                self.cost.as_secs_f64() * 1000.0 / f64::from(self.frames),
            );
            *self = Self::new(self.stage);
        }
    }
}
