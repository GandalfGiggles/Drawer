//! What stays the same from one start to the next, whatever drawing is open. A small text file.

use render::FrameRate;

use crate::colors::{color_of, number};
use crate::docks::{Dock, Panel, Spot, WIDTHS};
use crate::shared::{
    BIGGEST_BRUSH, CROSSHAIR_SIZES, Middle, Picker, SMALLEST_BRUSH, Settings, Sliders,
};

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
    let place = settings.thumbnail_place.map(|place| place.map(|side| format!("{side:.0}")));
    format!(
        "frame rate = {rate}\nthinner when quick = {}\npen firmness = {:.3}\nown brush = {:x}\n\
         color panel = {}\nlast colors = {}\ncrosshair = {}\ncrosshair size = {}\n\
         brush ring = {}\nthumbnail = {}\nthumbnail gray = {}\nthumbnail place = {}\nselect size = {}\n\
         color picker = {}\ncolor sliders = {}\ncolor mixes = {}\n{}",
        yes(settings.speed_pressure),
        settings.firmness,
        settings.own,
        yes(settings.colors),
        recent.join(" "),
        settings.crosshair.middle.name(),
        settings.crosshair.size,
        yes(settings.crosshair.ring),
        yes(settings.thumbnail),
        yes(settings.thumbnail_gray),
        place.unwrap_or_default().join(" ").trim(),
        settings.select_size,
        settings.picker.name(),
        settings.color_sliders.name(),
        yes(settings.color_mixes),
        places(settings),
    )
}

/// Where the panels are, in a line for each.
fn places(settings: &Settings) -> String {
    let yes = if settings.layers { "yes" } else { "no" };
    let mut text = format!("layers panel = {yes}\n");
    for (panel, spot) in Panel::ALL.into_iter().zip(settings.spots) {
        let place: Vec<_> =
            spot.place.into_iter().flatten().map(|side| format!("{side:.0}")).collect();
        let place = [vec![spot.dock.name().to_owned()], place].concat().join(" ");
        text += &format!("place of {} = {place}\n", panel.name());
    }
    let widths = settings.widths.map(|wide| format!("{wide:.0}"));
    text + &format!("widths of panels = {}\n", widths.join(" "))
}

/// Four sides that can be somewhere on a screen.
fn four(sides: &str) -> Option<[f32; 4]> {
    let sides: Vec<f32> = sides.split_whitespace().map_while(|side| side.parse().ok()).collect();
    let fine = |side: &f32| (0.0..=20_000.0).contains(side);
    <[f32; 4]>::try_from(sides).ok().filter(|sides| sides.iter().all(fine))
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
            "crosshair" => {
                let crosshair = &mut settings.crosshair;
                crosshair.middle = Middle::from_name(value).unwrap_or(crosshair.middle);
            }
            "crosshair size" => {
                let size = value.parse().ok().filter(|size| CROSSHAIR_SIZES.contains(size));
                settings.crosshair.size = size.unwrap_or(settings.crosshair.size);
            }
            "select size" => {
                let sizes = SMALLEST_BRUSH..=BIGGEST_BRUSH;
                let size = value.parse().ok().filter(|size| sizes.contains(size));
                settings.select_size = size.unwrap_or(settings.select_size);
            }
            "brush ring" => settings.crosshair.ring = value != "no",
            "thumbnail" => settings.thumbnail = value == "yes",
            "thumbnail gray" => settings.thumbnail_gray = value == "yes",
            "thumbnail place" => {
                // Where it doesn't fit any more, the panels put it back into the window.
                settings.thumbnail_place = four(value).or(settings.thumbnail_place);
            }
            "color picker" => {
                let picker = Picker::ALL.into_iter().find(|picker| picker.name() == value);
                settings.picker = picker.unwrap_or(settings.picker);
            }
            "color sliders" => {
                let sliders = Sliders::ALL.into_iter().find(|sliders| sliders.name() == value);
                settings.color_sliders = sliders.unwrap_or(settings.color_sliders);
            }
            "color mixes" => settings.color_mixes = value == "yes",
            "layers panel" => settings.layers = value != "no",
            "widths of panels" => {
                let widths = value.split_whitespace().map(str::parse::<f32>);
                for ((to, new), range) in settings.widths.iter_mut().zip(widths).zip(WIDTHS) {
                    *to = new.ok().filter(|new| range.contains(new)).unwrap_or(*to);
                }
            }
            "color panel" => settings.colors = value != "no",
            "last colors" => {
                let colors = value.split_whitespace().filter_map(color_of);
                settings.recent.iter_mut().zip(colors).for_each(|(to, color)| *to = Some(color));
            }
            "own brush" => settings.own = u64::from_str_radix(value, 16).unwrap_or(settings.own),
            other => {
                let panel = Panel::ALL
                    .into_iter()
                    .find(|panel| other.strip_prefix("place of ") == Some(panel.name()));
                let (dock, place) = value.split_once(' ').unwrap_or((value, ""));
                let dock = Dock::ALL.into_iter().find(|there| there.name() == dock);
                if let Some((panel, dock)) = panel.zip(dock) {
                    settings.spots[panel as usize] = Spot { dock, place: four(place) };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::Crosshair;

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
                thumbnail: true,
                select_size: 35.0,
                picker: Picker::Triangle,
                color_sliders: Sliders::Rgb,
                color_mixes: true,
                layers: false,
                spots: [
                    Spot { dock: Dock::Free, place: Some([20.0, 300.0, 240.0, 180.0]) },
                    Spot { dock: Dock::Left, place: None },
                    Spot { dock: Dock::Right, place: Some([1.0, 2.0, 240.0, 180.0]) },
                ],
                widths: [230.0, 212.0, 300.0],
                thumbnail_gray: true,
                thumbnail_place: Some([20.0, 300.0, 240.0, 180.0]),
                crosshair: Crosshair { ring: false, middle: Middle::OpenCross, size: 21.5 },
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
             last colors = red 12 #\ncrosshair = moon\ncrosshair size = 900\ncrosshair size = NaN\n\
             thumbnail place = 1 2 3\nthumbnail place = 1 2 NaN 4\nthumbnail place = 1 -2 3 4\nselect size = 0\nselect size = x\n\
             color picker = star\ncolor sliders = 3\nplace of Color = sky\nplace of moon = left\n\
             widths of panels = 5 x 9000",
            &mut settings,
        );
        assert_eq!(settings, Settings::default());
    }
}
