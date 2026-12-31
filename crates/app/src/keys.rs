//! All shortcuts, in one place.

use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey};

use crate::edit::Edit;
use crate::shared::Tool;
use crate::studio::Action;

/// `Ctrl` on Windows, `Cmd` on a Mac.
pub fn command(modifiers: ModifiersState) -> bool {
    if cfg!(target_os = "macos") { modifiers.super_key() } else { modifiers.control_key() }
}

/// The tablet driver of a Mac says with each move of the pen that every key is down, and leaves it
/// to the system to put in the real ones. Should the system ever leave it like that, the pen still
/// draws. Nobody holds all of them.
pub fn really_held(modifiers: ModifiersState) -> ModifiersState {
    let made_up = cfg!(target_os = "macos") && modifiers.is_all();
    if made_up { ModifiersState::empty() } else { modifiers }
}

/// The letter that the shortcuts of a Mac go by. While `Cmd` is held, a layout has a table of its
/// own: QWERTY on a Russian, Greek or Hindi keyboard, and on "Dvorak - QWERTY ⌘". A letter that no
/// shortcut has, such as a Russian one, is read there without `Cmd` too.
#[cfg(target_os = "macos")]
pub fn of_a_mac(key: Key, command: bool, with_command: impl FnOnce() -> Option<String>) -> Key {
    let Key::Character(letter) = &key else { return key };
    if !command && letter.is_ascii() {
        return key;
    }
    match with_command() {
        Some(other) if !other.is_empty() => Key::Character(other.into()),
        _ => key,
    }
}

/// How the command key is called.
pub const COMMAND: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };

/// How the other key is called that changes what the mouse does.
pub const ALT: &str = if cfg!(target_os = "macos") { "Option" } else { "Alt" };

/// How the key that ends a line is called.
pub const ENTER: &str = if cfg!(target_os = "macos") { "Return" } else { "Enter" };

/// `key` is the letter as if nothing else was pressed, `code` the place on the keyboard.
pub fn action(key: &Key, code: Option<KeyCode>, modifiers: ModifiersState) -> Option<Action> {
    let letter = match key {
        Key::Character(letter) => letter.to_lowercase(),
        _ => String::new(),
    };
    let (shift, alt) = (modifiers.shift_key(), modifiers.alt_key());
    if command(modifiers) {
        return match (letter.as_str(), shift, alt) {
            ("z", false, false) => Some(Action::Undo),
            ("z", true, false) | ("y", false, false) => Some(Action::Redo),
            ("s", false, false) => Some(Action::Save),
            ("s", true, false) => Some(Action::SaveAs),
            ("s", false, true) => Some(Action::SaveNumbered),
            ("o", false, false) => Some(Action::Open),
            ("n", false, false) => Some(Action::New),
            ("0", _, false) => Some(Action::Fit),
            ("1", _, false) => Some(Action::FullSize),
            ("+" | "=", _, false) => Some(Action::ZoomIn),
            ("-", _, false) => Some(Action::ZoomOut),
            ("e", false, false) => Some(Action::ExportAgain),
            ("e", true, false) => Some(Action::Export),
            ("a", false, false) => Some(Action::Edit(Edit::SelectAll)),
            ("d", false, false) => Some(Action::Edit(Edit::SelectNothing)),
            ("i", true, false) => Some(Action::Edit(Edit::InvertSelection)),
            ("j", false, false) => Some(Action::Edit(Edit::CopyLayer)),
            ("n", true, false) => Some(Action::Edit(Edit::NewLayer)),
            ("o", true, false) => Some(Action::Place),
            ("u", false, false) => Some(Action::Use(Tool::Adjust)),
            ("i", false, true) => Some(Action::Resize),
            ("g", false, true) => Some(Action::ClipLayer),
            ("g", false, false) => Some(Action::NewFolder),
            ("t", false, false) => Some(Action::Use(Tool::Move)),
            ("t", true, false) => Some(Action::Warp),
            ("c", false, false) => Some(Action::Copy),
            ("c", true, false) => Some(Action::CopyAsSeen),
            ("x", false, false) => Some(Action::Cut),
            ("v", false, false) => Some(Action::Paste),
            _ => None,
        };
    }
    if alt {
        return None;
    }
    let far = if shift { 10 } else { 1 };
    if let Some(by) = arrow(key, far).filter(|_| !modifiers.control_key()) {
        return Some(Action::Nudge(by));
    }
    match key {
        Key::Named(NamedKey::Tab) if modifiers.is_empty() => return Some(Action::Alone),
        Key::Named(NamedKey::Enter) => return Some(Action::PutDown),
        Key::Named(NamedKey::Escape) => return Some(Action::PutBack),
        Key::Named(NamedKey::Delete) => return Some(Action::Edit(Edit::Clear)),
        // The key "delete" of a Mac keyboard is this one.
        Key::Named(NamedKey::Backspace) if cfg!(target_os = "macos") => {
            return Some(Action::Edit(Edit::Clear));
        }
        _ => {}
    }
    // Where these signs are hard to type, the keys at the same place work too.
    if letter == "5" {
        return Some(Action::Choose(brush::Kind::Own));
    }
    if let Some(kind) = "1234".find(letter.as_str()).filter(|_| letter.len() == 1) {
        return Some(Action::Choose(brush::Kind::ALL[kind]));
    }
    match (letter.as_str(), code) {
        ("e", _) => Some(Action::Eraser),
        ("s", _) => Some(Action::Smudge),
        ("b", _) => Some(Action::Brush),
        ("i", _) => Some(Action::Pick),
        ("x", _) => Some(Action::ColorBefore),
        ("g", _) => Some(Action::Use(Tool::Fill)),
        ("m", _) => Some(Action::Use(Tool::Box)),
        ("l", _) => Some(Action::Use(Tool::Lasso)),
        ("w", _) => Some(Action::Use(Tool::Wand)),
        ("c", _) => Some(Action::Use(Tool::Crop)),
        ("v", _) => Some(Action::Use(Tool::Move)),
        ("h", _) => Some(Action::Mirror),
        ("k", _) => Some(Action::Gray),
        ("n", _) => Some(Action::Thumbnail),
        ("[", _) | (_, Some(KeyCode::BracketLeft)) => Some(Action::Smaller),
        ("]", _) | (_, Some(KeyCode::BracketRight)) => Some(Action::Bigger),
        _ => None,
    }
}

/// So far to the side that the key says.
fn arrow(key: &Key, far: i32) -> Option<[i32; 2]> {
    match key {
        Key::Named(NamedKey::ArrowLeft) => Some([-far, 0]),
        Key::Named(NamedKey::ArrowRight) => Some([far, 0]),
        Key::Named(NamedKey::ArrowUp) => Some([0, -far]),
        Key::Named(NamedKey::ArrowDown) => Some([0, far]),
        _ => None,
    }
}

/// Whether the key is meant for the field that somebody writes into, and not for the drawing.
pub fn for_field(action: &Action, command: bool) -> bool {
    use Action::{Copy, Cut, Paste, Redo, Undo};
    // Every Mac selects the text with it.
    let all = cfg!(target_os = "macos") && matches!(action, Action::Edit(Edit::SelectAll));
    !command || all || matches!(action, Undo | Redo | Copy | Cut | Paste)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(letter: &str, modifiers: ModifiersState) -> Option<Action> {
        action(&Key::Character(letter.into()), None, modifiers)
    }

    #[test]
    fn a_field_keeps_what_belongs_to_writing() {
        // Letters write, but with the command key they are for the drawing.
        assert!(for_field(&Action::Eraser, false));
        assert!(!for_field(&Action::Save, true));
        for action in [Action::Undo, Action::Redo, Action::Copy, Action::Cut, Action::Paste] {
            assert!(for_field(&action, true), "{action:?}");
        }
        let all = for_field(&Action::Edit(Edit::SelectAll), true);
        assert_eq!(all, cfg!(target_os = "macos"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_reads_shortcuts_where_its_programs_do() {
        let key = |letter: &str| Key::Character(letter.into());
        // The key Z without and with `Cmd`, as the layouts of a Mac say: Russian, Hindi, and
        // "Dvorak - QWERTY ⌘".
        for plain in ["\u{44f}", "\u{902}", ";"] {
            let seen = of_a_mac(key(plain), true, || Some("z".into()));
            let undo = action(&seen, None, ModifiersState::SUPER);
            assert_eq!(undo, Some(Action::Undo), "{plain}");
        }
        // Without `Cmd` only letters that no shortcut has are read there, such as the Russian E.
        let seen = of_a_mac(key("\u{443}"), false, || Some("e".into()));
        assert_eq!(action(&seen, None, ModifiersState::empty()), Some(Action::Eraser));
        // Others stay as they are on the key, and so does one without anything else.
        assert_eq!(of_a_mac(key("a"), false, || unreachable!()), key("a"));
        assert_eq!(of_a_mac(key("\u{fc}"), true, || None), key("\u{fc}"));
        let enter = Key::Named(NamedKey::Enter);
        assert_eq!(of_a_mac(enter.clone(), true, || unreachable!()), enter);
    }

    #[test]
    fn all_keys_at_once_come_from_the_tablet_driver_of_a_mac() {
        let all = ModifiersState::all();
        let held = if cfg!(target_os = "macos") { ModifiersState::empty() } else { all };
        assert_eq!(really_held(all), held);
        for some in [ModifiersState::empty(), ModifiersState::ALT, all - ModifiersState::SHIFT] {
            assert_eq!(really_held(some), some);
        }
    }

    #[test]
    fn shortcuts_do_what_they_say() {
        let command =
            if cfg!(target_os = "macos") { ModifiersState::SUPER } else { ModifiersState::CONTROL };
        let (shift, alt) = (ModifiersState::SHIFT, ModifiersState::ALT);
        assert_eq!(press("z", command), Some(Action::Undo));
        assert_eq!(press("Z", command | shift), Some(Action::Redo));
        assert_eq!(press("s", command), Some(Action::Save));
        assert_eq!(press("S", command | shift), Some(Action::SaveAs));
        assert_eq!(press("s", command | alt), Some(Action::SaveNumbered));
        assert_eq!(press("s", ModifiersState::empty()), Some(Action::Smudge));
        assert_eq!(press("[", ModifiersState::empty()), Some(Action::Smaller));
        for (key, kind) in ["1", "2", "3", "4"].into_iter().zip(brush::Kind::ALL) {
            assert_eq!(press(key, ModifiersState::empty()), Some(Action::Choose(kind)));
        }
        assert_eq!(press("", ModifiersState::empty()), None);
        assert_eq!(press("5", ModifiersState::empty()), Some(Action::Choose(brush::Kind::Own)));
        assert_eq!(press("6", ModifiersState::empty()), None);
        assert_eq!(press("1", command), Some(Action::FullSize));
        assert_eq!(press("e", ModifiersState::empty()), Some(Action::Eraser));
        assert_eq!(press("b", ModifiersState::empty()), Some(Action::Brush));
        assert_eq!(press("i", ModifiersState::empty()), Some(Action::Pick));
        assert_eq!(press("g", ModifiersState::empty()), Some(Action::Use(Tool::Fill)));
        assert_eq!(press("c", ModifiersState::empty()), Some(Action::Use(Tool::Crop)));
        assert_eq!(press("c", command), Some(Action::Copy));
        assert_eq!(press("C", command | shift), Some(Action::CopyAsSeen));
        assert_eq!(press("x", command), Some(Action::Cut));
        assert_eq!(press("x", ModifiersState::empty()), Some(Action::ColorBefore));
        assert_eq!(press("v", command), Some(Action::Paste));
        assert_eq!(press("v", ModifiersState::empty()), Some(Action::Use(Tool::Move)));
        assert_eq!(press("h", ModifiersState::empty()), Some(Action::Mirror));
        assert_eq!(press("k", ModifiersState::empty()), Some(Action::Gray));
        assert_eq!(press("k", command), None);
        assert_eq!(press("u", command), Some(Action::Use(Tool::Adjust)));
        assert_eq!(press("i", command | alt), Some(Action::Resize));
        assert_eq!(press("O", command | shift), Some(Action::Place));
        assert_eq!(press("e", command), Some(Action::ExportAgain));
        assert_eq!(press("N", command | shift), Some(Action::Edit(Edit::NewLayer)));
        let tab = |modifiers| action(&Key::Named(NamedKey::Tab), None, modifiers);
        assert_eq!(tab(ModifiersState::empty()), Some(Action::Alone));
        // These go from one program or window to the next.
        assert_eq!([ModifiersState::CONTROL, shift, alt, command].map(tab), [const { None }; 4]);
        let left = |modifiers| action(&Key::Named(NamedKey::ArrowLeft), None, modifiers);
        assert_eq!(left(ModifiersState::empty()), Some(Action::Nudge([-1, 0])));
        assert_eq!(left(shift), Some(Action::Nudge([-10, 0])));
        assert_eq!([ModifiersState::CONTROL, alt, command].map(left), [const { None }; 3]);
        let delete = action(&Key::Named(NamedKey::Delete), None, ModifiersState::empty());
        assert_eq!(delete, Some(Action::Edit(Edit::Clear)));
        let backspace = Key::Named(NamedKey::Backspace);
        let clears = cfg!(target_os = "macos").then_some(Action::Edit(Edit::Clear));
        assert_eq!(action(&backspace, None, ModifiersState::empty()), clears);
        assert_eq!(action(&backspace, None, command), None);
        let german = action(
            &Key::Character("+".into()),
            Some(KeyCode::BracketRight),
            ModifiersState::empty(),
        );
        assert_eq!(german, Some(Action::Bigger));
    }
}
