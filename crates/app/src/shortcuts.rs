//! Which key does what, as the user wants it. What they did not change is as in `keys.rs`.

use std::fmt::Write;

use canvas::Turn;
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey};

use crate::edit::Edit;
use crate::keys::{self, ALT, COMMAND};
use crate::shared::Tool;
use crate::studio::Action;

/// Something that can have a key.
pub struct Shortcut {
    /// Its name in the file of the settings. Never changes.
    id: &'static str,
    pub name: &'static str,
    pub action: Action,
    /// The key that it has at first, as in the file. Empty: none.
    usual: &'static str,
}

const fn of(id: &'static str, name: &'static str, action: Action, usual: &'static str) -> Shortcut {
    Shortcut { id, name, action, usual }
}

/// The key that clears. On a keyboard of a Mac, the big one for it is really called Backspace.
const DELETE: &str = if cfg!(target_os = "macos") { "Backspace" } else { "Delete" };

/// All of them, in groups.
pub static ALL: &[(&str, &[Shortcut])] = &[
    (
        "Drawing",
        &[
            of("ink", "Ink", Action::Choose(brush::Kind::Ink), "1"),
            of("soft", "Soft", Action::Choose(brush::Kind::Soft), "2"),
            of("textured", "Textured", Action::Choose(brush::Kind::Textured), "3"),
            of("pencil", "Pencil", Action::Choose(brush::Kind::Pencil), "4"),
            of("own brush", "My last brush", Action::Choose(brush::Kind::Own), "5"),
            of("brush", "Brush", Action::Brush, "b"),
            of("eraser", "Eraser on and off", Action::Eraser, "e"),
            of("smudge", "Smudge on and off", Action::Smudge, "s"),
            of("smaller", "Smaller brush", Action::Smaller, "["),
            of("bigger", "Bigger brush", Action::Bigger, "]"),
            of("pick", "Pick a color", Action::Pick, "i"),
            of("color before", "The color before", Action::ColorBefore, "x"),
            of("fill", "Fill", Action::Use(Tool::Fill), "g"),
        ],
    ),
    (
        "View",
        &[
            of("gray", "Black and white", Action::Gray, "k"),
            of("thumbnail", "Thumbnail", Action::Thumbnail, "n"),
            of("thumbnail gray", "Thumbnail in black and white", Action::ThumbnailGray, ""),
            of("mirror", "Mirror", Action::Mirror, "h"),
            of("alone", "Only the drawing, without bars", Action::Alone, "Tab"),
            of("fit", "The whole drawing", Action::Fit, "Command+0"),
            of("full size", "100%", Action::FullSize, "Command+1"),
            of("zoom in", "Zoom in", Action::ZoomIn, "Command+="),
            of("zoom out", "Zoom out", Action::ZoomOut, "Command+-"),
        ],
    ),
    (
        "Undo and copy",
        &[
            of("undo", "Undo", Action::Undo, "Command+z"),
            of("redo", "Redo", Action::Redo, "Command+Shift+z"),
            of("copy", "Copy", Action::Copy, "Command+c"),
            of("copy as seen", "Copy as seen", Action::CopyAsSeen, "Command+Shift+c"),
            of("cut", "Cut", Action::Cut, "Command+x"),
            of("paste", "Paste", Action::Paste, "Command+v"),
            of("clear", "Clear", Action::Edit(Edit::Clear), DELETE),
        ],
    ),
    (
        "Selecting and moving",
        &[
            of("box", "Box", Action::Use(Tool::Box), "m"),
            of("ellipse", "Ellipse", Action::Use(Tool::Ellipse), ""),
            of("lasso", "Lasso", Action::Use(Tool::Lasso), "l"),
            of("polygon", "Polygon", Action::Use(Tool::Polygon), ""),
            of("paint selection", "Paint a selection", Action::Use(Tool::Paint), ""),
            of("wand", "Wand", Action::Use(Tool::Wand), "w"),
            of("move", "Move, scale and turn", Action::Use(Tool::Move), "v"),
            of("warp", "Warp", Action::Warp, "Command+Shift+t"),
            of("select all", "Select all", Action::Edit(Edit::SelectAll), "Command+a"),
            of("select nothing", "Select nothing", Action::Edit(Edit::SelectNothing), "Command+d"),
            of(
                "invert selection",
                "Turn the selection around",
                Action::Edit(Edit::InvertSelection),
                "Command+Shift+i",
            ),
            of("select painted", "Select what is painted", Action::Edit(Edit::SelectPainted), ""),
            of("fill selection", "Fill the selection", Action::FillSelection, ""),
        ],
    ),
    (
        "Layers",
        &[
            of("new layer", "New layer", Action::Edit(Edit::NewLayer), "Command+Shift+n"),
            of("copy layer", "Copy the layer", Action::Edit(Edit::CopyLayer), "Command+j"),
            of("merge down", "Merge down", Action::Edit(Edit::MergeDown), ""),
            of("delete layer", "Remove the layer", Action::Edit(Edit::DeleteLayer), ""),
            of("lock layer", "Lock the layer (alpha lock)", Action::LockLayer, ""),
            of("clip layer", "Clip the layer to the one below", Action::ClipLayer, "Command+Alt+g"),
            of("new folder", "Put the layer in a new folder", Action::NewFolder, "Command+g"),
        ],
    ),
    (
        "The whole drawing",
        &[
            of("adjust", "Brightness and colors", Action::Use(Tool::Adjust), "Command+u"),
            of("crop", "Crop", Action::Use(Tool::Crop), "c"),
            of("resize", "Resize", Action::Resize, "Command+Alt+i"),
            of("turn left", "Turn left", Action::Edit(Edit::Turn(Turn::Left)), ""),
            of("turn right", "Turn right", Action::Edit(Edit::Turn(Turn::Right)), ""),
            of("flip", "Flip sideways", Action::Edit(Edit::Turn(Turn::Over)), ""),
        ],
    ),
    (
        "Files",
        &[
            of("new", "New", Action::New, "Command+n"),
            of("open", "Open", Action::Open, "Command+o"),
            of("save", "Save", Action::Save, "Command+s"),
            of("save as", "Save as", Action::SaveAs, "Command+Shift+s"),
            of("save numbered", "Save a numbered copy", Action::SaveNumbered, "Command+Alt+s"),
            of("export", "Export", Action::Export, "Command+Shift+e"),
            of("export again", "Export again", Action::ExportAgain, "Command+e"),
            of("place", "Add a picture", Action::Place, "Command+Shift+o"),
        ],
    ),
];

pub fn all() -> impl Iterator<Item = &'static Shortcut> {
    ALL.iter().flat_map(|(_, group)| group.iter())
}

/// Keys without a letter that can be chosen. The names stand in the file of the settings.
const NAMED: &[(&str, NamedKey)] = &[
    ("Tab", NamedKey::Tab),
    ("Delete", NamedKey::Delete),
    ("Backspace", NamedKey::Backspace),
    ("Insert", NamedKey::Insert),
    ("Home", NamedKey::Home),
    ("End", NamedKey::End),
    ("PageUp", NamedKey::PageUp),
    ("PageDown", NamedKey::PageDown),
    ("F1", NamedKey::F1),
    ("F2", NamedKey::F2),
    ("F3", NamedKey::F3),
    ("F4", NamedKey::F4),
    ("F5", NamedKey::F5),
    ("F6", NamedKey::F6),
    ("F7", NamedKey::F7),
    ("F8", NamedKey::F8),
    ("F9", NamedKey::F9),
    ("F10", NamedKey::F10),
    ("F11", NamedKey::F11),
    ("F12", NamedKey::F12),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Main {
    /// What the key writes if nothing else is held, as a small letter.
    Letter(char),
    Named(NamedKey),
}

/// A key, and what is held with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    command: bool,
    shift: bool,
    alt: bool,
    main: Main,
}

impl Combo {
    /// `None`: this is no key for that, such as `Shift` alone.
    fn pressed(key: &Key, modifiers: ModifiersState) -> Option<Self> {
        let main = match key {
            Key::Character(text) => {
                let mut letters = text.chars().flat_map(char::to_lowercase);
                let letter = letters.next().filter(|letter| !letter.is_whitespace())?;
                letters.next().is_none().then_some(Main::Letter(letter))?
            }
            Key::Named(name) => Main::Named(NAMED.iter().find(|(_, there)| there == name)?.1),
            _ => return None,
        };
        let command = keys::command(modifiers);
        Some(Self { command, shift: modifiers.shift_key(), alt: modifiers.alt_key(), main })
    }

    /// As it stands in the file, the same on every system.
    fn write(self) -> String {
        self.with_names("Command", "Alt", |main| match main {
            Main::Letter(letter) => letter.to_string(),
            Main::Named(key) => named(key).to_owned(),
        })
    }

    fn read(text: &str) -> Option<Self> {
        let mut rest = text.trim();
        let mut holds = |name: &str| {
            let after = rest.strip_prefix(name).and_then(|rest| rest.strip_prefix('+'));
            rest = after.unwrap_or(rest);
            after.is_some()
        };
        let (command, shift, alt) = (holds("Command"), holds("Shift"), holds("Alt"));
        let mut letters = rest.chars();
        let main = match (letters.next()?, letters.next()) {
            (letter, None) if !letter.is_whitespace() => Main::Letter(letter),
            _ => Main::Named(NAMED.iter().find(|(name, _)| *name == rest)?.1),
        };
        Some(Self { command, shift, alt, main })
    }

    /// As the user reads it.
    fn show(self) -> String {
        self.with_names(COMMAND, ALT, |main| match main {
            Main::Letter(letter) => letter.to_uppercase().to_string(),
            // As these keys are called on a Mac.
            Main::Named(NamedKey::Backspace) if cfg!(target_os = "macos") => "Delete".to_owned(),
            Main::Named(NamedKey::Delete) if cfg!(target_os = "macos") => "Fn+Delete".to_owned(),
            Main::Named(key) => named(key).to_owned(),
        })
    }

    fn with_names(self, command: &str, alt: &str, main: impl Fn(Main) -> String) -> String {
        let mut text = String::new();
        for (held, name) in [(self.command, command), (self.shift, "Shift"), (self.alt, alt)] {
            if held {
                text = text + name + "+";
            }
        }
        text + &main(self.main)
    }
}

fn named(key: NamedKey) -> &'static str {
    NAMED.iter().find(|(_, there)| *there == key).map_or("", |(name, _)| name)
}

/// Why this can't be the key of something, if so.
fn refused(key: &Key, modifiers: ModifiersState) -> Option<String> {
    let command = keys::command(modifiers);
    let letter = |wanted: &str| matches!(key, Key::Character(l) if l.eq_ignore_ascii_case(wanted));
    let other = if cfg!(target_os = "macos") {
        modifiers.control_key().then_some("Control")
    } else {
        modifiers.super_key().then_some("The Windows key")
    };
    if let Some(other) = other {
        return Some(format!("{other} belongs to the system. Take {COMMAND} instead."));
    }
    let text = match key {
        Key::Named(NamedKey::Space) => "Space is held to move the drawing.",
        _ if !command && letter("r") => "R is held to turn the drawing.",
        Key::Named(NamedKey::Enter) => "This key always ends a tool.",
        Key::Named(
            NamedKey::ArrowLeft | NamedKey::ArrowRight | NamedKey::ArrowUp | NamedKey::ArrowDown,
        ) => "The arrows always move what you hold.",
        _ if modifiers.alt_key() && !command => {
            return Some(format!("{ALT} alone takes colors. Hold {COMMAND} too."));
        }
        _ => return None,
    };
    Some(text.to_owned())
}

/// The keys as they are now.
#[derive(Clone, Default)]
pub struct Shortcuts {
    /// What was changed, by the place in the list. `None` inside: it has no key any more.
    changed: Vec<(usize, Option<Combo>)>,
    /// This one gets the next key that is pressed.
    pub waiting: Option<usize>,
    /// What the user should know about the last change.
    pub said: String,
}

impl Shortcuts {
    /// What the user wants with this key. See `keys::action`.
    pub fn action(
        &self,
        key: &Key,
        code: Option<KeyCode>,
        modifiers: ModifiersState,
    ) -> Option<Action> {
        let system =
            if cfg!(target_os = "macos") { modifiers.control_key() } else { modifiers.super_key() };
        if let Some(combo) = Combo::pressed(key, modifiers).filter(|_| !system) {
            let given = |combo: Combo| {
                self.changed.iter().find(|(_, given)| *given == Some(combo)).map(|(i, _)| *i)
            };
            // A letter alone also counts while `Shift` is held, as the usual ones do.
            let without = Combo { shift: false, ..combo };
            let found = given(combo).or_else(|| given(without).filter(|_| !combo.command));
            if let Some(shortcut) = found.and_then(|index| all().nth(index)) {
                return Some(shortcut.action.clone());
            }
        }
        // The usual key does nothing any more if another one was chosen.
        let action = keys::action(key, code, modifiers)?;
        let index = all().position(|shortcut| shortcut.action == action);
        index.is_none_or(|index| !self.is_changed(index)).then_some(action)
    }

    pub fn is_changed(&self, index: usize) -> bool {
        self.changed.iter().any(|(i, _)| *i == index)
    }

    fn combo(&self, index: usize) -> Option<Combo> {
        match self.changed.iter().find(|(i, _)| *i == index) {
            Some((_, combo)) => *combo,
            None => usual(index),
        }
    }

    /// How the key is called that something has. Empty: it has none.
    pub fn key(&self, index: usize) -> String {
        self.combo(index).map(Combo::show).unwrap_or_default()
    }

    /// For the menus of a Mac: the letter, and whether `Command`, `Shift` and `Option` are held.
    #[cfg(target_os = "macos")]
    pub fn menu_key(&self, action: &Action) -> Option<(String, [bool; 3])> {
        let combo = self.combo(all().position(|shortcut| shortcut.action == *action)?)?;
        let letter = match combo.main {
            Main::Letter(letter) => letter,
            Main::Named(NamedKey::Tab) => '\t',
            Main::Named(NamedKey::Backspace) => '\u{8}',
            // As AppKit calls them.
            Main::Named(NamedKey::Delete) => '\u{f728}',
            Main::Named(NamedKey::Insert) => '\u{f727}',
            Main::Named(NamedKey::Home) => '\u{f729}',
            Main::Named(NamedKey::End) => '\u{f72b}',
            Main::Named(NamedKey::PageUp) => '\u{f72c}',
            Main::Named(NamedKey::PageDown) => '\u{f72d}',
            Main::Named(key) => {
                let number: u32 = named(key).strip_prefix('F')?.parse().ok()?;
                char::from_u32(0xf703 + number)?
            }
        };
        Some((letter.to_string(), [combo.command, combo.shift, combo.alt]))
    }

    pub fn key_of(&self, action: &Action) -> String {
        let index = all().position(|shortcut| shortcut.action == *action);
        index.map(|index| self.key(index)).unwrap_or_default()
    }

    /// Something gets another key, or none. What had that key until now loses it.
    pub fn give(&mut self, index: usize, combo: Option<Combo>) {
        self.said.clear();
        for (other, shortcut) in all().enumerate().filter(|(other, _)| *other != index) {
            if combo.is_some() && self.combo(other) == combo {
                self.put(other, None);
                self.said = format!("\"{}\" had this key and has none now.", shortcut.name);
            }
        }
        self.put(index, combo);
        self.waiting = None;
    }

    fn put(&mut self, index: usize, combo: Option<Combo>) {
        self.changed.retain(|(i, _)| *i != index);
        if combo != usual(index) {
            self.changed.push((index, combo));
        }
    }

    /// The key that it had at first.
    pub fn give_usual(&mut self, index: usize) {
        self.give(index, usual(index));
    }

    pub fn all_usual(&mut self) {
        *self = Self::default();
    }

    pub fn is_usual(&self) -> bool {
        self.changed.is_empty()
    }

    /// A key was pressed while one is waited for.
    pub fn hear(&mut self, key: &Key, modifiers: ModifiersState) {
        let Some(index) = self.waiting else { return };
        if *key == Key::Named(NamedKey::Escape) {
            self.waiting = None;
            self.said.clear();
        } else if let Some(why) = refused(key, modifiers) {
            self.said = why;
        } else if let Some(combo) = Combo::pressed(key, modifiers) {
            self.give(index, Some(combo));
        }
    }

    /// Lines for the file of the settings. Only what was changed is in it.
    pub fn write(&self) -> String {
        let mut text = String::new();
        for (index, shortcut) in all().enumerate().filter(|(index, _)| self.is_changed(*index)) {
            let key = self.combo(index).map_or("none".to_owned(), Combo::write);
            let _ = writeln!(text, "key {} = {key}", shortcut.id);
        }
        text
    }

    pub fn read(text: &str) -> Self {
        let mut keys = Self::default();
        for (name, value) in text.lines().filter_map(|line| line.split_once(" = ")) {
            let Some(id) = name.strip_prefix("key ") else { continue };
            let Some(index) = all().position(|shortcut| shortcut.id == id) else { continue };
            let combo = Combo::read(value);
            if combo.is_some() || value.trim() == "none" {
                keys.put(index, combo);
            }
        }
        keys
    }
}

fn usual(index: usize) -> Option<Combo> {
    all().nth(index).and_then(|shortcut| Combo::read(shortcut.usual))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: ModifiersState = ModifiersState::empty();
    const SHIFT: ModifiersState = ModifiersState::SHIFT;
    const COMMAND: ModifiersState =
        if cfg!(target_os = "macos") { ModifiersState::SUPER } else { ModifiersState::CONTROL };

    fn letter(letter: &str) -> Key {
        Key::Character(letter.into())
    }

    fn place(id: &str) -> usize {
        all().position(|shortcut| shortcut.id == id).unwrap()
    }

    fn press(keys: &Shortcuts, text: &str, modifiers: ModifiersState) -> Option<Action> {
        keys.action(&letter(text), None, modifiers)
    }

    fn change(keys: &mut Shortcuts, id: &str, key: &Key, modifiers: ModifiersState) {
        keys.waiting = Some(place(id));
        keys.hear(key, modifiers);
    }

    #[test]
    fn the_list_says_what_the_keys_really_do() {
        let keys = Shortcuts::default();
        for (index, shortcut) in all().enumerate() {
            assert_eq!(place(shortcut.id), index, "{} is there twice", shortcut.id);
            let same = all().filter(|other| other.action == shortcut.action).count();
            assert_eq!(same, 1, "{}", shortcut.id);
            let Some(combo) = usual(index) else {
                assert_eq!(shortcut.usual, "");
                continue;
            };
            assert_eq!(combo.write(), shortcut.usual);
            let mut held = NONE;
            held.set(COMMAND, combo.command);
            held.set(SHIFT, combo.shift);
            held.set(ModifiersState::ALT, combo.alt);
            let key = match combo.main {
                Main::Letter(l) => letter(&l.to_string()),
                Main::Named(key) => Key::Named(key),
            };
            assert_eq!(keys.action(&key, None, held).as_ref(), Some(&shortcut.action));
            // No two have the same one.
            assert!((0..index).all(|other| usual(other) != Some(combo)), "{}", shortcut.id);
        }
        assert!(keys.is_usual() && keys.write().is_empty());
    }

    #[test]
    fn another_key_replaces_the_usual_one() {
        let mut keys = Shortcuts::default();
        change(&mut keys, "eraser", &letter("Q"), NONE);
        assert_eq!((keys.waiting, keys.said.as_str()), (None, ""));
        assert_eq!(press(&keys, "q", NONE), Some(Action::Eraser));
        assert_eq!(press(&keys, "Q", SHIFT), Some(Action::Eraser));
        assert_eq!(press(&keys, "q", COMMAND), None);
        assert_eq!(press(&keys, "e", NONE), None);
        assert_eq!(keys.key_of(&Action::Eraser), "Q");
        // The others are as before, also those that no list has.
        assert_eq!(press(&keys, "e", COMMAND), Some(Action::ExportAgain));
        assert_eq!(press(&keys, "y", COMMAND), Some(Action::Redo));
        let left = keys.action(&Key::Named(NamedKey::ArrowLeft), None, SHIFT);
        assert_eq!(left, Some(Action::Nudge([-10, 0])));

        // `Shift` can make a difference, and keys without a letter work too.
        change(&mut keys, "lock layer", &letter("Q"), SHIFT);
        assert_eq!(press(&keys, "Q", SHIFT), Some(Action::LockLayer));
        assert_eq!(press(&keys, "q", NONE), Some(Action::Eraser));
        change(&mut keys, "undo", &Key::Named(NamedKey::F5), NONE);
        let f5 = keys.action(&Key::Named(NamedKey::F5), None, NONE);
        assert_eq!(f5, Some(Action::Undo));
        assert_eq!(press(&keys, "z", COMMAND), None);
        keys.give(place("undo"), None);
        assert_eq!(keys.action(&Key::Named(NamedKey::F5), None, NONE), None);
        assert_eq!(keys.key_of(&Action::Undo), "");
        keys.give_usual(place("undo"));
        assert_eq!(press(&keys, "z", COMMAND), Some(Action::Undo));
        keys.all_usual();
        assert_eq!(press(&keys, "e", NONE), Some(Action::Eraser));
    }

    #[test]
    fn a_key_does_only_one_thing() {
        let mut keys = Shortcuts::default();
        change(&mut keys, "gray", &letter("b"), NONE);
        assert_eq!(press(&keys, "b", NONE), Some(Action::Gray));
        assert!(keys.said.contains("\"Brush\""), "{}", keys.said);
        assert_eq!(keys.key_of(&Action::Brush), "");
        // Who takes the usual one back gets it from whoever has it.
        keys.give_usual(place("brush"));
        assert_eq!(press(&keys, "b", NONE), Some(Action::Brush));
        assert_eq!((keys.key_of(&Action::Gray).as_str(), press(&keys, "k", NONE)), ("", None));
        // The second key of something goes without a word, because the first one stays.
        change(&mut keys, "gray", &letter("y"), COMMAND);
        assert_eq!((press(&keys, "y", COMMAND), keys.said.as_str()), (Some(Action::Gray), ""));
        assert_eq!(press(&keys, "z", COMMAND | SHIFT), Some(Action::Redo));
    }

    #[test]
    fn some_keys_are_taken_for_ever() {
        let mut keys = Shortcuts::default();
        let system =
            if cfg!(target_os = "macos") { ModifiersState::CONTROL } else { ModifiersState::SUPER };
        for (key, held) in [
            (letter("r"), NONE),
            (letter("R"), SHIFT),
            (Key::Named(NamedKey::Space), NONE),
            (Key::Named(NamedKey::Enter), NONE),
            (Key::Named(NamedKey::ArrowUp), NONE),
            (letter("q"), ModifiersState::ALT),
            (letter("q"), system),
        ] {
            change(&mut keys, "eraser", &key, held);
            // It goes on waiting, and says why.
            assert!(keys.waiting.is_some() && !keys.said.is_empty(), "{key:?}");
        }
        // Whoever presses `Shift` first is not ready yet.
        change(&mut keys, "eraser", &Key::Named(NamedKey::Shift), SHIFT);
        assert!(keys.waiting.is_some());
        change(&mut keys, "eraser", &Key::Named(NamedKey::Escape), NONE);
        assert!(keys.waiting.is_none() && keys.is_usual());
        change(&mut keys, "eraser", &letter("r"), COMMAND);
        assert_eq!(press(&keys, "r", COMMAND), Some(Action::Eraser));
    }

    #[test]
    fn keys_are_remembered() {
        let mut keys = Shortcuts::default();
        for (id, key, held) in [
            ("eraser", letter("q"), NONE),
            ("save", letter("="), COMMAND | SHIFT | ModifiersState::ALT),
            ("alone", Key::Named(NamedKey::F12), SHIFT),
            ("undo", letter("+"), COMMAND),
            ("pick", letter("\u{fc}"), NONE),
        ] {
            change(&mut keys, id, &key, held);
        }
        keys.give(place("mirror"), None);
        let text = keys.write();
        assert!(text.contains("key save = Command+Shift+Alt+=\n"), "{text}");
        assert!(text.contains("key mirror = none\n"), "{text}");
        let again = Shortcuts::read(&format!("pen firmness = 0.5\n{text}"));
        assert_eq!(again.write(), text);
        for index in 0..all().count() {
            assert_eq!(again.key(index), keys.key(index));
        }
        // Nonsense changes nothing.
        let text = "key = q\nkey moon = q\nkey eraser = Command+\nkey undo = F99\nkey undo =\n";
        assert!(Shortcuts::read(text).is_usual());
    }
}
