//! Measures the frames of a few seconds and writes down what it saw.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use render::{Effort, summarize};

/// The first frames load things. They say nothing about drawing.
const WARM_UP: Duration = Duration::from_secs(1);

pub struct SpeedTest {
    file: PathBuf,
    length: Duration,
    begun: Option<Instant>,
    gaps: Vec<Duration>,
    work: Vec<Duration>,
    brush: Vec<Duration>,
    lag: Vec<Duration>,
    /// Until the graphics chip was done. Only without a window: a screen does not tell.
    done: Vec<Duration>,
}

impl SpeedTest {
    pub fn new(file: PathBuf, length: Duration) -> Self {
        let (gaps, work, brush, lag, done) = Default::default();
        Self { file, length, begun: None, gaps, work, brush, lag, done }
    }

    /// Returns whether the test is over.
    pub fn frame(
        &mut self,
        now: Instant,
        gap: Option<Duration>,
        effort: Effort,
        done: Option<Duration>,
    ) -> bool {
        let time = now.duration_since(*self.begun.get_or_insert(now));
        if time < WARM_UP {
            return false;
        }
        if let Some(gap) = gap {
            self.gaps.push(gap);
            self.work.push(effort.work);
            self.brush.push(effort.brush);
            self.lag.extend(effort.lag);
            self.done.extend(done);
        }
        time >= WARM_UP + self.length
    }

    pub fn write(&self, about: &str) -> Result<(), Box<dyn std::error::Error>> {
        let frames = summarize(&self.gaps).ok_or("the speed test saw no frames")?;
        let mut report = format!(
            "{about}\nframes: {}\nfps: {:.1}\nbetween frames, 99%: {:.2} ms\n\
             between frames, slowest: {:.2} ms\n",
            frames.frames, frames.fps, frames.p99_ms, frames.slowest_ms,
        );
        let parts = [
            ("picture", &self.work),
            ("brush", &self.brush),
            ("lag", &self.lag),
            ("graphics chip done after", &self.done),
        ];
        for (name, times) in parts {
            if let Some(sum) = summarize(times) {
                report += &format!(
                    "{name}, average / 99% / slowest: {:.2} / {:.2} / {:.2} ms\n",
                    1000.0 / sum.fps,
                    sum.p99_ms,
                    sum.slowest_ms,
                );
            }
        }
        std::fs::write(&self.file, report)?;
        Ok(())
    }
}
