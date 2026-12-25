//! What can be said on the command line: a drawing to open. The rest is only for testing.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use render::FrameRate;

use crate::shared::Tool;

pub const LONGEST_TEST: u64 = 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// The drawing to open.
    pub open: Option<PathBuf>,
    pub frame_rate: FrameRate,
    pub fullscreen: bool,
    /// Draws by itself, measures for a while, writes a report to this file and closes.
    pub speed_test: Option<(PathBuf, Duration)>,
    /// Without a window, the picture is as big as this.
    pub no_window: Option<[u32; 2]>,
    /// Without a window: draws a small picture and writes what the window would show.
    pub demo: Option<PathBuf>,
    pub brush: Option<f32>,
    pub kind: brush::Kind,
    /// The file of a brush that somebody made, to begin with.
    pub own: Option<PathBuf>,
    /// Where autosave puts its files. `None`: no autosave.
    pub recovery: Option<PathBuf>,
    /// Threads that paint, such as 2 to see how a weaker computer does.
    pub threads: Option<usize>,
    pub canvas: [u32; 2],
    /// So many layers, all of them full, to see how fast that is.
    pub layers: u32,
    /// The speed test moves the active layer or changes its colors instead of drawing.
    pub tool: Tool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            open: None,
            frame_rate: FrameRate::MatchScreen,
            fullscreen: false,
            speed_test: None,
            no_window: None,
            demo: None,
            brush: None,
            kind: brush::Kind::Ink,
            own: None,
            recovery: None,
            threads: None,
            canvas: [4000, 4000],
            layers: 1,
            tool: Tool::Draw,
        }
    }
}

impl Options {
    pub fn parse(words: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut words = words.into_iter();
        let mut options = Self::default();
        let mut report = None;
        let mut length = 5;
        while let Some(word) = words.next() {
            let name = word.to_str().unwrap_or_default();
            let mut value = || words.next().ok_or(format!("{name} needs something after it"));
            match name {
                "--unlimited" => options.frame_rate = FrameRate::Unlimited,
                "--fps" => {
                    options.frame_rate = FrameRate::Fixed(number(name, &value()?, 10, 1000)?)
                }
                "--fullscreen" => options.fullscreen = true,
                "--speed-test" => report = Some(PathBuf::from(value()?)),
                "--seconds" => length = number(name, &value()?, 1, LONGEST_TEST)?,
                "--no-window" => options.no_window = Some(size(name, &value()?)?),
                "--demo" => options.demo = Some(value()?.into()),
                "--brush" => options.brush = Some(number(name, &value()?, 1.0, 2000.0)?),
                "--own" => options.own = Some(value()?.into()),
                "--kind" => {
                    let kind = value()?.to_str().and_then(brush::Kind::from_name);
                    options.kind = kind.ok_or("--kind needs ink, soft, textured or pencil")?;
                }
                "--threads" => options.threads = Some(number(name, &value()?, 1, 16)?),
                "--layers" => options.layers = number(name, &value()?, 1, 100)?,
                "--move" => options.tool = Tool::Move,
                "--adjust" => options.tool = Tool::Adjust,
                "--canvas" => options.canvas = size(name, &value()?)?,
                _ if name.starts_with("--") => return Err(format!("don't know {name}")),
                // Old versions of macOS add the number of the process when they open an app.
                _ if cfg!(target_os = "macos") && name.starts_with("-psn_") => {}
                _ => options.open = Some(word.into()),
            }
        }
        options.speed_test = report.map(|file| (file, Duration::from_secs(length)));
        Ok(options)
    }
}

fn number<T: FromStr + PartialOrd + std::fmt::Display>(
    name: &str,
    word: &OsStr,
    least: T,
    most: T,
) -> Result<T, String> {
    let number = word.to_str().and_then(|word| word.parse().ok());
    let number = number.filter(|number| (&least..=&most).contains(&number));
    number.ok_or_else(|| format!("{name} needs a number from {least} to {most}"))
}

/// Such as 4000x3000.
fn size(name: &str, word: &OsStr) -> Result<[u32; 2], String> {
    let (width, height) = word
        .to_str()
        .and_then(|word| word.split_once('x'))
        .ok_or(format!("{name} needs a size"))?;
    let side = |word: &str| number(name, OsStr::new(word), 1, canvas::MAX_SIDE);
    Ok([side(width)?, side(height)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(words: &[&str]) -> Result<Options, String> {
        Options::parse(words.iter().map(OsString::from))
    }

    #[test]
    fn a_drawing_can_be_opened() {
        assert_eq!(parse(&[]).unwrap(), Options::default());
        let options = parse(&["my cat.drawer"]).unwrap();
        assert_eq!(options.open, Some(PathBuf::from("my cat.drawer")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_process_number_of_an_old_mac_is_not_taken_for_a_drawing() {
        assert_eq!(parse(&["-psn_0_12345"]).unwrap(), Options::default());
    }

    #[test]
    fn a_speed_test_is_understood() {
        let options = parse(&["--speed-test", "a.txt", "--seconds", "3", "--unlimited"]).unwrap();
        assert_eq!(options.speed_test, Some((PathBuf::from("a.txt"), Duration::from_secs(3))));
        assert_eq!(options.frame_rate, FrameRate::Unlimited);
        let options =
            parse(&["--no-window", "3840x2160", "--brush", "50", "--fps", "144"]).unwrap();
        assert_eq!((options.no_window, options.brush), (Some([3840, 2160]), Some(50.0)));
        assert_eq!(options.frame_rate, FrameRate::Fixed(144));
    }

    #[test]
    fn mistakes_are_refused() {
        for words in [
            &["--speed-test"][..],
            &["--seconds", "0"],
            &["--seconds", "x"],
            &["--no"],
            &["--brush", "NaN"],
            &["--threads", "0"],
            &["--kind", "oil"],
            &["--canvas", "100"],
            &["--canvas", "0x5"],
        ] {
            assert!(parse(words).is_err(), "{words:?}");
        }
    }
}
