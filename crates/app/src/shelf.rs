//! The brushes that the user made. Each one is a small text file, so it can be copied to another
//! computer.

use std::fmt::Write;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::path::{Path, PathBuf};

use brush::{Grain, Recipe, Shape, Tip};

use crate::shared::{BIGGEST_BRUSH, SMALLEST_BRUSH};

/// The folder beside the settings.
pub const FOLDER: &str = "brushes";
const ENDING: &str = "brush";
/// A real one is much smaller.
const BIGGEST_FILE: u64 = 1_000_000;

#[derive(Clone, Debug, PartialEq)]
pub struct OwnBrush {
    /// Stays the same when the name changes. Never 0.
    pub id: u64,
    pub name: String,
    /// In which folder of the panel it is. Empty: in none. A folder is there as long as a brush
    /// is in it.
    pub folder: String,
    pub recipe: Recipe,
    pub size: f32,
    pub opacity: f32,
}

impl OwnBrush {
    pub fn new(shelf: &[Self], name: String, recipe: Recipe, size: f32, opacity: f32) -> Self {
        let mut ids = std::iter::repeat_with(|| RandomState::new().build_hasher().finish());
        let free = |id: &u64| *id != 0 && shelf.iter().all(|brush| brush.id != *id);
        let id = ids.find(free).expect("there are more numbers than brushes");
        Self { id, name, folder: String::new(), recipe, size, opacity }
    }

    fn write(&self) -> String {
        let recipe = &self.recipe;
        let shape = match recipe.shape {
            Shape::Round => "round",
            Shape::Square => "square",
            Shape::Drawn(_) => "drawn",
        };
        let grain = match recipe.grain {
            Grain::Fine => "fine",
            Grain::Rough => "rough",
        };
        let [name, folder] = [&self.name, &self.folder].map(|text| text.replace(['\r', '\n'], " "));
        let mut text = format!("name = {name}\nshape = {shape}\npaper = {grain}\n");
        if !folder.is_empty() {
            let _ = writeln!(text, "folder = {folder}");
        }
        for (name, value) in [
            ("size", self.size),
            ("opacity", self.opacity),
            ("hardness", recipe.hardness),
            ("height", recipe.height),
            ("angle", recipe.angle),
            ("turning", recipe.turning),
            ("spacing", recipe.spacing),
            ("scatter", recipe.scatter),
            ("depth", recipe.depth),
            ("flow", recipe.flow),
            ("thinner", recipe.thinner),
            ("fainter", recipe.fainter),
        ] {
            let _ = writeln!(text, "{name} = {value}");
        }
        if let Shape::Drawn(tip) = recipe.shape {
            text.push_str("tip = ");
            for pixel in tip.pixels() {
                let _ = write!(text, "{pixel:02x}");
            }
            text.push('\n');
        }
        text
    }

    /// `None`, if it is not a brush. What is missing in one is as in a new brush.
    fn read(id: u64, text: &str) -> Option<Self> {
        let (mut name, mut tip, mut drawn) = (None, None, false);
        let mut folder = String::new();
        let (mut recipe, mut size, mut opacity) = (Recipe::NEW, 30.0, 1.0);
        for (what, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let value = value.trim();
            let number = value.parse::<f32>().ok().filter(|number| number.is_finite());
            let place = match what.trim() {
                "name" => {
                    name = Some(value.to_owned());
                    continue;
                }
                "folder" => {
                    folder = value.to_owned();
                    continue;
                }
                "shape" => {
                    drawn = value == "drawn";
                    recipe.shape = if value == "square" { Shape::Square } else { Shape::Round };
                    continue;
                }
                "paper" => {
                    recipe.grain = if value == "rough" { Grain::Rough } else { Grain::Fine };
                    continue;
                }
                "tip" => {
                    tip = from_hex(value).and_then(|pixels| Tip::new(&pixels));
                    continue;
                }
                "size" => &mut size,
                "opacity" => &mut opacity,
                "hardness" => &mut recipe.hardness,
                "height" => &mut recipe.height,
                "angle" => &mut recipe.angle,
                "turning" => &mut recipe.turning,
                "spacing" => &mut recipe.spacing,
                "scatter" => &mut recipe.scatter,
                "depth" => &mut recipe.depth,
                "flow" => &mut recipe.flow,
                "thinner" => &mut recipe.thinner,
                "fainter" => &mut recipe.fainter,
                _ => continue,
            };
            *place = number.unwrap_or(*place);
        }
        if let Some(tip) = tip.filter(|_| drawn) {
            recipe.shape = Shape::Drawn(tip);
        }
        Some(Self {
            id,
            name: name?,
            folder,
            recipe: recipe.checked(),
            size: size.clamp(SMALLEST_BRUSH, BIGGEST_BRUSH),
            opacity: opacity.clamp(0.01, 1.0),
        })
    }
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digit = |digit: u8| char::from(digit).to_digit(16);
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    let bytes = pairs.iter().map(|&[a, b]| Some((digit(a)? * 16 + digit(b)?) as u8));
    if rest.is_empty() { bytes.collect() } else { None }
}

fn file(folder: &Path, id: u64) -> PathBuf {
    folder.join(format!("{id:016x}.{ENDING}"))
}

pub fn read_one(path: &Path) -> Option<OwnBrush> {
    let id = u64::from_str_radix(path.file_stem()?.to_str()?, 16).ok()?;
    let fits = std::fs::metadata(path).ok()?.len() <= BIGGEST_FILE;
    if id == 0 || !fits || !path.extension()?.eq_ignore_ascii_case(ENDING) {
        return None;
    }
    OwnBrush::read(id, &std::fs::read_to_string(path).ok()?)
}

/// Everything in the folder that is a brush. Nothing else in it is touched.
pub fn read_all(folder: &Path) -> Vec<OwnBrush> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut brushes: Vec<_> = files.filter_map(|file| read_one(&file.path())).collect();
    brushes.sort_by_key(|brush| (brush.name.to_lowercase(), brush.id));
    // The same number written in two ways.
    brushes.dedup_by_key(|brush| brush.id);
    brushes
}

/// The old file stays until the new one is complete.
pub fn keep(folder: &Path, brush: &OwnBrush) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let file = file(folder, brush.id);
    let new = file.with_extension("new");
    std::fs::write(&new, brush.write())?;
    std::fs::rename(&new, &file)
}

pub fn delete(folder: &Path, id: u64) -> std::io::Result<()> {
    match std::fs::remove_file(file(folder, id)) {
        Err(problem) if problem.kind() != std::io::ErrorKind::NotFound => Err(problem),
        _ => Ok(()),
    }
}

/// The folders in the order of the alphabet.
pub fn folders(shelf: &[OwnBrush]) -> Vec<String> {
    let all = shelf.iter().map(|brush| &brush.folder).filter(|folder| !folder.is_empty());
    let mut folders: Vec<_> = all.cloned().collect();
    folders.sort_by_key(|folder| (folder.to_lowercase(), folder.clone()));
    folders.dedup();
    folders
}

/// "Folder 1", or the next number that is free.
pub fn free_folder(shelf: &[OwnBrush]) -> String {
    let there = folders(shelf);
    let mut names = (1u32..).map(|number| format!("Folder {number}"));
    names.find(|name| !there.contains(name)).expect("some number is free")
}

/// Gives a folder another name. Without a name, its brushes are in no folder any more. Two
/// folders never become one by that: `false` if there is another one with this name.
pub fn rename_folder(shelf: &mut [OwnBrush], old: &str, new: &str) -> bool {
    let new = new.trim();
    let same = |folder: &String| folder != old && folder.to_lowercase() == new.to_lowercase();
    if old.is_empty() || folders(shelf).iter().any(same) {
        return false;
    }
    for brush in shelf.iter_mut().filter(|brush| brush.folder == old) {
        new.clone_into(&mut brush.folder);
    }
    true
}

/// "Brush 1", or the next number that is free.
pub fn free_name(shelf: &[OwnBrush]) -> String {
    let mut names = (1u32..).map(|number| format!("Brush {number}"));
    names.find(|name| shelf.iter().all(|brush| brush.name != *name)).expect("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some() -> [OwnBrush; 2] {
        let pixels: Vec<u8> = (0..Tip::SIDE * Tip::SIDE).map(|i| (i * 7 % 251) as u8).collect();
        let leaf = Recipe {
            shape: Shape::Drawn(Tip::new(&pixels).unwrap()),
            angle: -33.3,
            scatter: 0.123_456_79,
            grain: Grain::Rough,
            ..Recipe::NEW
        };
        let round = Recipe { thinner: 0.0, fainter: 1.0, ..Recipe::NEW };
        [
            OwnBrush {
                id: 7,
                name: "A = \u{e4} leaf".into(),
                folder: "Trees = \u{e4}".into(),
                recipe: leaf,
                size: 12.5,
                opacity: 0.3,
            },
            OwnBrush {
                id: u64::MAX,
                name: String::new(),
                folder: String::new(),
                recipe: round,
                size: 1.0,
                opacity: 1.0,
            },
        ]
    }

    #[test]
    fn brushes_come_back_as_they_were() {
        let folder = std::env::temp_dir().join(format!("drawer-shelf-{}", std::process::id()));
        assert!(read_all(&folder).is_empty());
        for brush in some() {
            keep(&folder, &brush).unwrap();
        }
        std::fs::write(folder.join("0000000000000009.brush"), "this is no brush").unwrap();
        std::fs::write(folder.join("notes.txt"), "name = x").unwrap();
        let [leaf, round] = some();
        assert_eq!(read_all(&folder), [round, leaf.clone()]);
        delete(&folder, leaf.id).unwrap();
        delete(&folder, leaf.id).unwrap();
        assert_eq!(read_all(&folder).len(), 1);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn nonsense_does_no_harm() {
        let read = |text| OwnBrush::read(1, text);
        assert!(read("").is_none());
        let odd =
            read("name = x\nsize = NaN\nflow = -5\nshape = drawn\ntip = 12\nspacing = 0\n=\n");
        let odd = odd.unwrap();
        assert_eq!((odd.recipe.shape, odd.size), (Shape::Round, 30.0));
        assert!(odd.recipe.flow > 0.0 && odd.recipe.spacing > 0.0);
    }

    #[test]
    fn folders_have_an_order_and_never_melt_together() {
        let mut shelf = Vec::new();
        for folder in ["skin", "", "Hair", "skin", "Folder 1"] {
            let mut brush = OwnBrush::new(&shelf, String::new(), Recipe::NEW, 1.0, 1.0);
            brush.folder = folder.into();
            shelf.push(brush);
        }
        let of_each = |shelf: &[OwnBrush]| -> Vec<String> {
            shelf.iter().map(|brush| brush.folder.clone()).collect()
        };
        assert_eq!(folders(&shelf), ["Folder 1", "Hair", "skin"]);
        assert_eq!(free_folder(&shelf), "Folder 2");
        // On the way from "skin" to "Hairs" nobody wants to stop at "hair".
        assert!(!rename_folder(&mut shelf, "skin", "hair "));
        assert!(!rename_folder(&mut shelf, "", "Loose"));
        assert_eq!(of_each(&shelf), ["skin", "", "Hair", "skin", "Folder 1"]);
        // But a small letter can become a big one.
        assert!(rename_folder(&mut shelf, "skin", " Skin "));
        assert_eq!(of_each(&shelf), ["Skin", "", "Hair", "Skin", "Folder 1"]);
        assert!(rename_folder(&mut shelf, "Skin", " "));
        assert_eq!(of_each(&shelf), ["", "", "Hair", "", "Folder 1"]);
    }

    #[test]
    fn brushes_from_before_the_folders_are_in_none() {
        let old = OwnBrush::read(1, "name = x\nsize = 3\n").unwrap();
        assert_eq!(old.folder, "");
        // And what is in none is written as before.
        assert!(!old.write().contains("folder"));
    }

    #[test]
    fn new_brushes_get_free_names_and_numbers() {
        let mut shelf = some().to_vec();
        shelf[0].name = "Brush 1".into();
        assert_eq!(free_name(&shelf), "Brush 2");
        let new = OwnBrush::new(&shelf, String::new(), Recipe::NEW, 1.0, 1.0);
        assert!(new.id != 0 && shelf.iter().all(|brush| brush.id != new.id));
    }
}
