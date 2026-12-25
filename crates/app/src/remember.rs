//! What stays the same from one start to the next, whatever drawing is open. A small text file.

use render::FrameRate;

use crate::colors::{color_of, number};
use crate::shared::Settings;

/// The name of the file.
pub const FILE: &str = "settings.txt";

pub fn write(settings: &Settings) -> String {
    let rate = match settings.frame_rate {
        FrameRate::MatchScreen => "match screen".to_owned(),
        FrameRate::BatterySaver => "battery saver".to_owned(),
        FrameRate::Unlimited => "unlimited".to_owned(),
        FrameRate::Fixed(rate) => rate.to_string(),
    };
    let yes = |on| if on { "yes" } else { "no" };
    let recent: Vec<_> = settings.recent.into_iter().flatten().map(number).collect();
    format!(
        "frame rate = {rate}\nthinner when quick = {}\npen firmness = {:.3}\nown brush = {:x}\n\
         color panel = {}\nlast colors = {}\n",
        yes(settings.speed_pressure),
        settings.firmness,
        settings.own,
        yes(settings.colors),
        recent.join(" "),
    )
}

/// Whatever is missing or makes no sense stays as it is.
pub fn read(text: &str, settings: &mut Settings) {
    for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
        let value = value.trim();
        match name.trim() {
            "frame rate" => {
                settings.frame_rate = match value {
                    "match screen" => FrameRate::MatchScreen,
                    "battery saver" => FrameRate::BatterySaver,
                    "unlimited" => FrameRate::Unlimited,
                    number => match number.parse() {
                        Ok(rate @ 10..=1000) => FrameRate::Fixed(rate),
                        _ => settings.frame_rate,
                    },
                }
            }
            "thinner when quick" => settings.speed_pressure = value == "yes",
            "pen firmness" => {
                if let Ok(firmness @ -1.0..=1.0) = value.parse::<f32>() {
                    settings.firmness = firmness;
                }
            }
            "color panel" => settings.colors = value != "no",
            "last colors" => {
                let colors = value.split_whitespace().filter_map(color_of);
                settings.recent.iter_mut().zip(colors).for_each(|(to, color)| *to = Some(color));
            }
            "own brush" => settings.own = u64::from_str_radix(value, 16).unwrap_or(settings.own),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_remembered() {
        for frame_rate in [
            FrameRate::MatchScreen,
            FrameRate::BatterySaver,
            FrameRate::Unlimited,
            FrameRate::Fixed(180),
        ] {
            let usual = Settings::default();
            let mut recent = usual.recent;
            (recent[0], recent[1]) = (Some([200, 30, 40]), Some([0; 3]));
            let before = Settings {
                frame_rate,
                speed_pressure: true,
                firmness: -0.25,
                own: u64::MAX,
                colors: false,
                recent,
                ..usual
            };
            let mut after = usual;
            read(&write(&before), &mut after);
            assert_eq!(after, before);
        }
    }

    #[test]
    fn nonsense_changes_nothing() {
        let mut settings = Settings::default();
        read(
            "frame rate = 5\npen firmness = NaN\nhello\n= =\nown brush = x\npen firmness = 7\n\
             last colors = red 12 #",
            &mut settings,
        );
        assert_eq!(settings, Settings::default());
    }
}
