//! All shortcuts, in one place.

use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey};

use crate::edit::Edit;
use crate::shared::Tool;
use crate::studio::Action;

/// `Ctrl` on Windows, `Cmd` on a Mac.
pub fn command(modifiers: ModifiersState) -> bool {
    if cfg!(target_os = "macos") { modifiers.super_key() } else { modifiers.control_key() }
}

/// How the command key is called.
pub const COMMAND: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };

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
            ("t", false, false) => Some(Action::Use(Tool::Move)),
            _ => None,
        };
    }
    if alt {
        return None;
    }
    match key {
        Key::Named(NamedKey::Enter) => return Some(Action::PutDown),
        Key::Named(NamedKey::Escape) => return Some(Action::PutBack),
        Key::Named(NamedKey::Delete) => return Some(Action::Edit(Edit::Clear)),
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
        ("b", _) => Some(Action::Brush),
        ("i", _) => Some(Action::Pick),
        ("g", _) => Some(Action::Use(Tool::Fill)),
        ("m", _) => Some(Action::Use(Tool::Box)),
        ("l", _) => Some(Action::Use(Tool::Lasso)),
        ("w", _) => Some(Action::Use(Tool::Wand)),
        ("c", _) => Some(Action::Use(Tool::Crop)),
        ("v", _) => Some(Action::Use(Tool::Move)),
        ("[", _) | (_, Some(KeyCode::BracketLeft)) => Some(Action::Smaller),
        ("]", _) | (_, Some(KeyCode::BracketRight)) => Some(Action::Bigger),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(letter: &str, modifiers: ModifiersState) -> Option<Action> {
        action(&Key::Character(letter.into()), None, modifiers)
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
        assert_eq!(press("s", ModifiersState::empty()), None);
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
        assert_eq!(press("c", command), None);
        assert_eq!(press("u", command), Some(Action::Use(Tool::Adjust)));
        assert_eq!(press("i", command | alt), Some(Action::Resize));
        assert_eq!(press("O", command | shift), Some(Action::Place));
        assert_eq!(press("e", command), Some(Action::ExportAgain));
        assert_eq!(press("N", command | shift), Some(Action::Edit(Edit::NewLayer)));
        let delete = action(&Key::Named(NamedKey::Delete), None, ModifiersState::empty());
        assert_eq!(delete, Some(Action::Edit(Edit::Clear)));
        let german = action(
            &Key::Character("+".into()),
            Some(KeyCode::BracketRight),
            ModifiersState::empty(),
        );
        assert_eq!(german, Some(Action::Bigger));
    }
}
