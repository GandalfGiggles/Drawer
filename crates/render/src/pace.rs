//! How many pictures a second.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameRate {
    /// One frame for every refresh of the screen that the window is on.
    MatchScreen,
    /// This many frames a second.
    Fixed(u32),
    /// Half of what the screen can do, and never more than 60.
    BatterySaver,
    /// As many as possible. Only useful to see how much room is left.
    Unlimited,
}

impl FrameRate {
    /// The limit that Drawer has to keep by itself. `None`: the screen sets the pace, or nothing.
    fn limit(self, screen_hz: Option<f64>) -> Option<f64> {
        match self {
            Self::MatchScreen | Self::Unlimited => None,
            Self::Fixed(rate) => Some(f64::from(rate.max(1))),
            Self::BatterySaver => Some(screen_hz.map_or(60.0, |hz| (hz / 2.0).clamp(24.0, 60.0))),
        }
    }

    /// Whether frames wait for the screen. Then no picture is ever torn, but there can't be
    /// more of them than the screen shows.
    pub(crate) fn waits_for_screen(self, screen_hz: Option<f64>) -> bool {
        match self {
            Self::Unlimited => false,
            rate => rate.limit(screen_hz).is_none_or(|limit| limit <= screen_hz.unwrap_or(60.0)),
        }
    }
}

/// Keeps frames apart.
#[derive(Default)]
pub struct Pace {
    next: Option<Instant>,
}

impl Pace {
    /// When the next frame should begin. `now` is when somebody wanted one.
    pub fn next(&mut self, now: Instant, rate: FrameRate, screen_hz: Option<f64>) -> Instant {
        let Some(limit) = rate.limit(screen_hz) else {
            self.next = None;
            return now;
        };
        let gap = Duration::from_secs_f64(1.0 / limit);
        // After a pause, or if a frame took too long, there is nothing to catch up on.
        let begin = self.next.filter(|&next| next + gap > now).unwrap_or(now);
        self.next = Some(begin + gap);
        begin
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: Option<f64> = Some(160.0);

    #[test]
    fn a_fixed_rate_is_kept() {
        let start = Instant::now();
        let mut pace = Pace::default();
        let mut now = start;
        for i in 0..100 {
            // Waking up is never exact.
            now = pace.next(now, FrameRate::Fixed(100), HZ).max(now) + Duration::from_micros(300);
            let wanted = start + Duration::from_millis(10 * i);
            assert!(now - wanted < Duration::from_micros(400), "{i}");
        }
        // After a pause it goes on at once, and does not hurry.
        now += Duration::from_secs(3);
        assert_eq!(pace.next(now, FrameRate::Fixed(100), HZ), now);
        assert_eq!(pace.next(now, FrameRate::Fixed(100), HZ), now + Duration::from_millis(10));
    }

    #[test]
    fn only_more_than_the_screen_can_show_may_tear() {
        let waits = |rate: FrameRate| rate.waits_for_screen(HZ);
        assert!(waits(FrameRate::MatchScreen) && waits(FrameRate::BatterySaver));
        assert!(waits(FrameRate::Fixed(60)) && waits(FrameRate::Fixed(160)));
        assert!(!waits(FrameRate::Fixed(240)) && !waits(FrameRate::Unlimited));
        assert_eq!(FrameRate::BatterySaver.limit(Some(60.0)), Some(30.0));
        assert_eq!(FrameRate::BatterySaver.limit(HZ), Some(60.0));
    }
}
