//! Measures the frames of a few seconds and writes down what it saw.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use render::summarize;

/// The first frames load things. They say nothing about drawing.
const WARM_UP: Duration = Duration::from_secs(1);

pub struct SpeedTest {
    file: PathBuf,
    length: Duration,
    begun: Option<Instant>,
    gaps: Vec<Duration>,
    work: Vec<Duration>,
}

impl SpeedTest {
    pub fn new(file: PathBuf, length: Duration) -> Self {
        Self { file, length, begun: None, gaps: Vec::new(), work: Vec::new() }
    }

    /// Returns whether the test is over.
    pub fn frame(&mut self, now: Instant, gap: Option<Duration>, work: Duration) -> bool {
        let time = now.duration_since(*self.begun.get_or_insert(now));
        if time < WARM_UP {
            return false;
        }
        if let Some(gap) = gap {
            self.gaps.push(gap);
            self.work.push(work);
        }
        time >= WARM_UP + self.length
    }

    pub fn write(&self, about: &str) -> Result<(), Box<dyn std::error::Error>> {
        let frames = summarize(&self.gaps).ok_or("the speed test saw no frames")?;
        let work = summarize(&self.work).ok_or("the speed test saw no work")?;
        let report = format!(
            "{about}\nframes: {}\nfps: {:.1}\nbetween frames, 99%: {:.2} ms\n\
             between frames, slowest: {:.2} ms\nwork, average: {:.2} ms\nwork, 99%: {:.2} ms\n\
             work, slowest: {:.2} ms\n",
            frames.frames,
            frames.fps,
            frames.p99_ms,
            frames.slowest_ms,
            1000.0 / work.fps,
            work.p99_ms,
            work.slowest_ms,
        );
        std::fs::write(&self.file, report)?;
        Ok(())
    }
}
