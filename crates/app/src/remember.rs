//! What stays the same from one start to the next, whatever drawing is open. A small text file.

use render::FrameRate;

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
    format!(
        "frame rate = {rate}\nthinner when quick = {}\npen firmness = {:.3}\nown brush = {:x}\n",
        if settings.speed_pressure { "yes" } else { "no" },
        settings.firmness,
        settings.own,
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
            let before = Settings {
                frame_rate,
                speed_pressure: true,
                firmness: -0.25,
                own: u64::MAX,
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
            "frame rate = 5\npen firmness = NaN\nhello\n= =\nown brush = x\npen firmness = 7",
            &mut settings,
        );
        assert_eq!(settings, Settings::default());
    }
}
