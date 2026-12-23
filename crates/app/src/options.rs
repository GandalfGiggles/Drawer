//! What can be said on the command line. Only for testing: the app itself has settings.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use render::FrameRate;

const DEFAULT_TEST: Duration = Duration::from_secs(5);
const LONGEST_TEST: u64 = 60;

#[derive(Debug, PartialEq)]
pub struct Options {
    pub frame_rate: FrameRate,
    pub fullscreen: bool,
    /// Measures for a while, writes a report to this file and closes.
    pub speed_test: Option<(PathBuf, Duration)>,
}

impl Options {
    pub fn parse(words: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut words = words.into_iter();
        let mut frame_rate = FrameRate::MatchScreen;
        let mut fullscreen = false;
        let mut report = None;
        let mut length = DEFAULT_TEST;
        while let Some(word) = words.next() {
            match word.to_str() {
                Some("--unlimited") => frame_rate = FrameRate::Unlimited,
                Some("--fullscreen") => fullscreen = true,
                Some("--speed-test") => {
                    report = Some(PathBuf::from(words.next().ok_or("--speed-test needs a file")?));
                }
                Some("--seconds") => {
                    let seconds = words.next().and_then(|s| s.to_str()?.parse::<u64>().ok());
                    let seconds = seconds.filter(|s| (1..=LONGEST_TEST).contains(s));
                    length = Duration::from_secs(seconds.ok_or("--seconds needs 1 to 60")?);
                }
                _ => return Err(format!("don't know {}", word.display())),
            }
        }
        Ok(Self { frame_rate, fullscreen, speed_test: report.map(|file| (file, length)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(words: &[&str]) -> Result<Options, String> {
        Options::parse(words.iter().map(OsString::from))
    }

    #[test]
    fn nothing_said_is_an_ordinary_start() {
        let options = parse(&[]).unwrap();
        assert_eq!(options.frame_rate, FrameRate::MatchScreen);
        assert!(!options.fullscreen && options.speed_test.is_none());
    }

    #[test]
    fn a_speed_test_is_understood() {
        let options = parse(&["--speed-test", "a.txt", "--seconds", "3", "--unlimited"]).unwrap();
        assert_eq!(options.speed_test, Some((PathBuf::from("a.txt"), Duration::from_secs(3))));
        assert_eq!(options.frame_rate, FrameRate::Unlimited);
    }

    #[test]
    fn mistakes_are_refused() {
        for words in [&["--speed-test"][..], &["--seconds", "0"], &["--seconds", "x"], &["--no"]] {
            assert!(parse(words).is_err(), "{words:?}");
        }
    }
}
