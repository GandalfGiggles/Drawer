//! Counts frames honestly. The time between two frames is measured, never the time that one
//! frame would have needed.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How far back the live numbers look.
const LOOK_BACK: Duration = Duration::from_secs(1);
/// Numbers that change with every frame can't be read.
const REFRESH: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStats {
    pub fps: f64,
    /// The longest time between two frames.
    pub slowest_ms: f64,
    /// How long it took to make a frame, on average. Waiting for the screen is not in it.
    pub work_ms: f64,
    /// How long the brush was busy for a frame, on average. That happens at the same time.
    pub brush_ms: f64,
    /// From the hand to the finished picture, on average. The screen itself comes on top.
    pub lag_ms: Option<f64>,
}

/// What one frame took.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Effort {
    pub work: Duration,
    pub brush: Duration,
    /// Only if there is something new from the hand in the frame.
    pub lag: Option<Duration>,
}

struct Tick {
    at: Instant,
    gap: Duration,
    effort: Effort,
}

#[derive(Default)]
pub struct FrameMeter {
    last: Option<Instant>,
    ticks: VecDeque<Tick>,
    shown: Option<(Instant, FrameStats)>,
}

impl FrameMeter {
    /// A frame went to the screen. Returns the time since the one before, if there was one.
    pub fn frame(&mut self, now: Instant, effort: Effort) -> Option<Duration> {
        let gap = now.duration_since(self.last.replace(now)?);
        self.ticks.push_back(Tick { at: now, gap, effort });
        while self.ticks.front().is_some_and(|t| now.duration_since(t.at) >= LOOK_BACK) {
            self.ticks.pop_front();
        }
        if self.shown.is_none_or(|(at, _)| now.duration_since(at) >= REFRESH) {
            self.shown = self.measure().map(|stats| (now, stats));
        }
        Some(gap)
    }

    /// Nothing is drawn for a while. The pause is not a slow frame.
    pub fn pause(&mut self) {
        *self = Self::default();
    }

    /// The numbers to show. They change four times a second.
    pub fn stats(&self) -> Option<FrameStats> {
        self.shown.map(|(_, stats)| stats)
    }

    fn measure(&self) -> Option<FrameStats> {
        let gaps: Duration = self.ticks.iter().map(|t| t.gap).sum();
        let work: Duration = self.ticks.iter().map(|t| t.effort.work).sum();
        let brush: Duration = self.ticks.iter().map(|t| t.effort.brush).sum();
        let lags = self.ticks.iter().filter_map(|t| t.effort.lag);
        let lag = lags.clone().sum::<Duration>().checked_div(lags.count() as u32);
        let slowest = self.ticks.iter().map(|t| t.gap).max()?;
        if gaps.is_zero() {
            return None;
        }
        let count = self.ticks.len() as f64;
        Some(FrameStats {
            fps: count / gaps.as_secs_f64(),
            slowest_ms: to_ms(slowest),
            work_ms: to_ms(work) / count,
            brush_ms: to_ms(brush) / count,
            lag_ms: lag.map(to_ms),
        })
    }
}

/// The result of a whole speed test.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    pub frames: usize,
    pub fps: f64,
    /// 99 of 100 frames were at least this quick.
    pub p99_ms: f64,
    pub slowest_ms: f64,
}

pub fn summarize(gaps: &[Duration]) -> Option<Summary> {
    let total: Duration = gaps.iter().sum();
    if total.is_zero() {
        return None;
    }
    let mut sorted = gaps.to_vec();
    sorted.sort_unstable();
    let p99 = (sorted.len() * 99).div_ceil(100) - 1;
    Some(Summary {
        frames: sorted.len(),
        fps: sorted.len() as f64 / total.as_secs_f64(),
        p99_ms: to_ms(sorted[p99]),
        slowest_ms: to_ms(sorted[sorted.len() - 1]),
    })
}

fn to_ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Effort = Effort { work: ms(2), brush: ms(1), lag: Some(ms(9)) };

    const fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn even_frames_give_their_rate() {
        let mut meter = FrameMeter::default();
        let start = Instant::now();
        for i in 0..100 {
            meter.frame(start + ms(5 * i), WORK);
        }
        let stats = meter.stats().unwrap();
        assert!(close(stats.fps, 200.0), "{stats:?}");
        assert!(close(stats.slowest_ms, 5.0), "{stats:?}");
        assert!(close(stats.work_ms, 2.0) && close(stats.brush_ms, 1.0), "{stats:?}");
        assert!(close(stats.lag_ms.unwrap(), 9.0), "{stats:?}");
    }

    #[test]
    fn one_slow_frame_is_seen() {
        let mut meter = FrameMeter::default();
        let mut now = Instant::now();
        for i in 0..200 {
            now += if i == 150 { ms(40) } else { ms(5) };
            meter.frame(now, WORK);
        }
        assert!(close(meter.stats().unwrap().slowest_ms, 40.0));
    }

    #[test]
    fn old_frames_are_forgotten() {
        let mut meter = FrameMeter::default();
        let mut now = Instant::now();
        for i in 0..400 {
            now += if i == 10 { ms(90) } else { ms(5) };
            meter.frame(now, WORK);
        }
        assert!(close(meter.stats().unwrap().slowest_ms, 5.0));
    }

    #[test]
    fn a_pause_is_not_a_slow_frame() {
        let mut meter = FrameMeter::default();
        let mut now = Instant::now();
        meter.frame(now, WORK);
        meter.pause();
        assert_eq!(meter.stats(), None);
        now += ms(5000);
        assert_eq!(meter.frame(now, WORK), None);
        now += ms(5);
        assert_eq!(meter.frame(now, WORK), Some(ms(5)));
        assert!(close(meter.stats().unwrap().slowest_ms, 5.0));
    }

    #[test]
    fn summary_finds_the_slowest_hundredth() {
        let mut gaps = vec![ms(5); 98];
        gaps.push(ms(8));
        gaps.push(ms(50));
        let summary = summarize(&gaps).unwrap();
        assert_eq!(summary.frames, 100);
        assert!(close(summary.p99_ms, 8.0), "{summary:?}");
        assert!(close(summary.slowest_ms, 50.0), "{summary:?}");
        assert_eq!(summarize(&[]), None);
    }
}
