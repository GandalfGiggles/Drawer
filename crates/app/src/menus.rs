//! What stands in the menus File, Edit, Picture and Panels. On a Mac they are in the bar of the system,
//! elsewhere in a row of the window.

use canvas::{Edge, Turn};
use egui::{Button, MenuBar, Ui};

use crate::docks::Panel;
use crate::edit::Edit;
use crate::shared::Tool;
use crate::shortcuts::Shortcuts;
use crate::studio::Action;

/// Whether the window has the menus itself. The tests look at them there too.
pub const IN_WINDOW: bool = cfg!(any(test, not(target_os = "macos")));

pub const NAMES: [&str; 4] = ["File", "Edit", "Picture", "Panels"];

/// What the menus have to know.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Now {
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_selection: bool,
    /// By how much the edge of the selection moves.
    pub edge: usize,
    /// A question has to be answered first.
    pub asked: bool,
}

pub struct Entry {
    pub text: String,
    pub help: &'static str,
    pub on: bool,
    pub action: Action,
}

/// The entries of one of the menus. `None` is a line between two groups.
pub fn entries(menu: usize, now: Now) -> Vec<Option<Entry>> {
    let entry = |on: bool, text: &str, help: &'static str, action: Action| {
        Some(Entry { text: text.to_owned(), help, on: on && !now.asked, action })
    };
    let there = now.has_selection;
    match menu {
        0 => vec![
            entry(true, "New", "", Action::New),
            entry(true, "Open", "", Action::Open),
            None,
            entry(true, "Save", "", Action::Save),
            entry(true, "Save as", "", Action::SaveAs),
            entry(true, "Save a numbered copy", "", Action::SaveNumbered),
            None,
            entry(true, "Export", "As a picture for other programs", Action::Export),
            entry(true, "Export again", "In the same way as the last time", Action::ExportAgain),
            None,
            entry(
                true,
                "Add a picture",
                "As a new layer. Or drop the file into the window.",
                Action::Place,
            ),
        ],
        1 => {
            let edge = |text: &str| format!("{text} by {} px", now.edge);
            let fill = if there { "Fill it" } else { "Fill the whole layer" };
            let clear = if there { "Clear what is in it" } else { "Clear the layer" };
            vec![
                entry(now.can_undo, "Undo", "", Action::Undo),
                entry(now.can_redo, "Redo", "", Action::Redo),
                None,
                entry(true, "Cut", "Copies it and takes it away", Action::Cut),
                entry(true, "Copy", "What is selected on the layer, or all of it", Action::Copy),
                entry(true, "Copy as seen", "With all layers and the paper", Action::CopyAsSeen),
                entry(true, "Paste", "As a new layer", Action::Paste),
                None,
                entry(true, "Select all", "", Action::Edit(Edit::SelectAll)),
                entry(
                    true,
                    "Select what is painted",
                    "Everything on this layer. Then a brush stays inside of its shape, on any \
                     layer.",
                    Action::Edit(Edit::SelectPainted),
                ),
                entry(there, "Select nothing", "", Action::Edit(Edit::SelectNothing)),
                entry(
                    there,
                    "Turn around",
                    "What was not selected, and only that",
                    Action::Edit(Edit::InvertSelection),
                ),
                None,
                entry(
                    there,
                    &edge("Edge bigger"),
                    "How much is set beside the selection tools",
                    Action::Edit(Edit::Edge(Edge::Bigger(now.edge))),
                ),
                entry(
                    there,
                    &edge("Edge smaller"),
                    "How much is set beside the selection tools",
                    Action::Edit(Edit::Edge(Edge::Smaller(now.edge))),
                ),
                entry(
                    there,
                    &edge("Edge softer"),
                    "Makes a slope of the edge, so what is painted fades",
                    Action::Edit(Edit::Edge(Edge::Softer(now.edge))),
                ),
                None,
                entry(true, fill, "", Action::FillSelection),
                entry(true, clear, "", Action::Edit(Edit::Clear)),
            ]
        }
        3 => {
            let help = "Shows it, or closes it";
            let mut all: Vec<_> = Panel::ALL
                .into_iter()
                .map(|panel| entry(true, panel.name(), help, Action::Panel(panel)))
                .collect();
            all.extend([
                entry(true, "Thumbnail", help, Action::Thumbnail),
                None,
                entry(
                    true,
                    "All panels to their usual places",
                    "Nothing in them changes",
                    Action::UsualPanels,
                ),
            ]);
            all
        }
        _ => vec![
            entry(
                true,
                "Brightness and colors",
                "Of the layer, or of what is selected on it",
                Action::Use(Tool::Adjust),
            ),
            None,
            entry(
                true,
                "Crop",
                "Cuts off what is around a box. It begins at the selection.",
                Action::Use(Tool::Crop),
            ),
            entry(
                true,
                "Resize",
                "Makes the whole drawing bigger or smaller, with all layers",
                Action::Resize,
            ),
            None,
            entry(
                true,
                "Turn left",
                "The whole drawing, with all layers",
                Action::Edit(Edit::Turn(Turn::Left)),
            ),
            entry(
                true,
                "Turn right",
                "The whole drawing, with all layers",
                Action::Edit(Edit::Turn(Turn::Right)),
            ),
            entry(
                true,
                "Flip sideways",
                "The whole drawing, with all layers. To see it in a mirror only for a moment, \
                 use Mirror.",
                Action::Edit(Edit::Turn(Turn::Over)),
            ),
        ],
    }
}

/// The menus as a row in the window.
pub fn show(ui: &mut Ui, now: Now, keys: &Shortcuts, actions: &mut Vec<Action>) {
    MenuBar::new().ui(ui, |ui| {
        for (menu, name) in NAMES.into_iter().enumerate() {
            ui.menu_button(name, |ui| {
                for entry in entries(menu, now) {
                    let Some(Entry { text, help, on, action }) = entry else {
                        ui.separator();
                        continue;
                    };
                    let button = Button::new(text).shortcut_text(keys.key_of(&action));
                    let mut answer = ui.add_enabled(on, button);
                    if !help.is_empty() {
                        answer = answer.on_hover_text(help);
                    }
                    if answer.clicked() {
                        actions.push(action);
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menus_know_what_is_possible() {
        let all = |now| (0..NAMES.len()).flat_map(move |menu| entries(menu, now)).flatten();
        let on =
            |now: Now, action: &Action| all(now).any(|entry| entry.on && entry.action == *action);
        let now = Now { edge: 4, ..Now::default() };
        assert!(on(now, &Action::New) && !on(now, &Action::Undo) && !on(now, &Action::Redo));
        assert!(on(Now { can_undo: true, ..now }, &Action::Undo));
        let softer = Action::Edit(Edit::Edge(Edge::Softer(4)));
        assert!(!on(now, &softer) && on(Now { has_selection: true, ..now }, &softer));
        // Under a question nothing would happen.
        assert!(!all(Now { asked: true, ..now }).any(|entry| entry.on));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_shows_the_keys_in_its_menus() {
        let keys = Shortcuts::default();
        let key = |action: Action| keys.menu_key(&action);
        assert_eq!(key(Action::Undo), Some(("z".into(), [true, false, false])));
        assert_eq!(key(Action::SaveAs), Some(("s".into(), [true, true, false])));
        assert_eq!(key(Action::Edit(Edit::Clear)).unwrap().0, "\u{8}");
        assert_eq!(key(Action::FillSelection), None);
    }
}
