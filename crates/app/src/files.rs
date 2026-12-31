//! Saving and opening, on their own thread, so that drawing never waits for a disk.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use canvas::{Copied, Document};
use project::{Desk, EXTENSION, ExportAs, Saved};

#[cfg(target_os = "macos")]
use crate::clipboard::Ready;
use crate::edit::can_paint;
use crate::recovery::Recovery;
use crate::remember::FILE;
#[cfg(target_os = "macos")]
use crate::shared::lock;
use crate::shelf::{self, OwnBrush};
use crate::studio::{Alarm, Message, Tell};

pub enum FileJob {
    Save {
        /// Which drawing of this run it is, for the answer.
        drawing: u64,
        document: Document,
        state: u64,
        desk: Desk,
        path: PathBuf,
        /// The user just picked the place.
        chosen: bool,
    },
    /// Beside the real file. The next save still goes to the real one.
    SaveCopy {
        document: Document,
        desk: Desk,
        beside: PathBuf,
    },
    /// As a picture for other programs.
    Export {
        document: Document,
        path: PathBuf,
        how: ExportAs,
    },
    Open {
        path: PathBuf,
        desk: Desk,
    },
    /// A picture that becomes a layer, with its middle at this place of the drawing, or in the
    /// middle of the drawing.
    Place(PathBuf, Option<[f64; 2]>),
    /// A picture that becomes the tip of a new brush.
    ReadTip(PathBuf),
    /// Copies what is selected on the active layer, or in everything that is seen.
    Copy {
        document: Document,
        as_seen: bool,
        /// Only a Mac can give it to other programs until now.
        #[cfg(target_os = "macos")]
        ready: Ready,
    },
    /// What was copied last comes back.
    Paste,
    /// The picture of another program, as it would be in a file.
    #[cfg(target_os = "macos")]
    PasteThis(Vec<u8>),
    /// Another drawing takes the place of this one, and it has no file yet.
    Forget,
    /// The file that the drawing has now. Not every drawing that was read takes the place of this
    /// one, so the files thread can't know by itself.
    Known(Box<Saved>),
    /// Autosave. `original` is the file of the user.
    Recover {
        document: Document,
        desk: Desk,
        original: Option<PathBuf>,
    },
    /// Nothing is unsaved any more.
    ClearRecovery,
    /// The settings that stay for the next start.
    Remember(String),
    /// A brush that the user made or changed.
    KeepBrush(OwnBrush),
    DeleteBrush(u64),
    /// Drawer has to stop, but not because the user wanted to.
    KeepRecovery,
    /// Opens what a crash left behind.
    Restore {
        desk: Desk,
    },
    DeleteOrphan,
    /// What was restored is the drawing that is here now, so the next autosave holds it. Until
    /// then an autosave is about another one, and it may wait long for an answer.
    TookOver,
}

pub fn start(tell: Tell, folder: Option<PathBuf>) -> (Sender<FileJob>, JoinHandle<()>) {
    let (sender, jobs) = channel();
    let thread = std::thread::Builder::new().name("files".to_owned());
    let thread = thread
        .spawn(move || work(&jobs, &tell, folder.as_deref()))
        .expect("threads can be started");
    (sender, thread)
}

fn work(jobs: &Receiver<FileJob>, tell: &Tell, folder: Option<&Path>) {
    let _alarm = Alarm::new(tell, "files");
    let mut last: Option<Saved> = None;
    let (mut recovery, mut orphan) = match folder.map(Recovery::start).transpose() {
        Ok(found) => found.map_or((None, None), |(recovery, orphan)| (Some(recovery), orphan)),
        Err(problem) => {
            tell(Message::Recovered(Err(problem.to_string())));
            (None, None)
        }
    };
    if let Some(orphan) = &orphan {
        tell(Message::Found { name: orphan.name(), minutes: orphan.age.as_secs() / 60 });
    }
    let (mut restored, mut keep) = (false, false);
    let mut copied: Option<Copied> = None;
    // Ends when the window is gone, but not before everything is written.
    for job in jobs {
        match job {
            FileJob::Save { drawing, document, state, desk, path, chosen } => {
                // Whatever is at a chosen place gets replaced, and it is not looked for elsewhere.
                let known = last.as_ref().filter(|_| !chosen);
                let (path, result) = match project::save(&document, &desk, &path, known) {
                    Ok(saved) => {
                        let saved = last.insert(saved);
                        (saved.path.clone(), Ok(saved.other.clone()))
                    }
                    Err(problem) => (path, Err(problem.to_string())),
                };
                tell(Message::Saved { drawing, path, state, result });
            }
            FileJob::SaveCopy { document, desk, beside } => {
                let path = numbered(&beside);
                let result = project::save(&document, &desk, &path, None);
                let result = result.map(|_| ()).map_err(|problem| problem.to_string());
                tell(Message::CopySaved { path, result });
            }
            FileJob::Export { document, path, how } => {
                let result = project::export(&document, &path, how);
                let result = result.map_err(|problem| problem.to_string());
                tell(Message::Exported { path, result });
            }
            FileJob::Open { path, .. } if path.is_file() && !project::is_drawing(&path) => {
                let result = project::open_picture(&path).map_err(|p| p.to_string());
                let (result, middle) = (result.map(Box::new), None);
                tell(Message::Picture { path, result, place: false, middle });
            }
            FileJob::Place(path, middle) => {
                let result = project::open_picture(&path).map_err(|p| p.to_string());
                let result = result.map(Box::new);
                tell(Message::Picture { path, result, place: true, middle });
            }
            FileJob::ReadTip(path) => {
                let picture = project::open_picture(&path).map_err(|p| p.to_string());
                let tip = picture.and_then(|picture| {
                    let nothing = "There is no shape in this picture. It has only one color.";
                    crate::stamp::tip_of(&picture).ok_or_else(|| nothing.to_owned())
                });
                tell(Message::TipRead { path, tip });
            }
            FileJob::Copy {
                document,
                as_seen,
                #[cfg(target_os = "macos")]
                ready,
            } => {
                let seen = if as_seen { Ok(()) } else { can_paint(&document) };
                let new = seen.and_then(|()| {
                    project::copy(&document, as_seen).ok_or("There is nothing to copy")
                });
                tell(Message::Copied(new.map(|new| {
                    #[cfg(target_os = "macos")]
                    if let Ok(png) = project::png(&new.picture) {
                        *lock(&ready) = Some(png);
                    }
                    copied = Some(new);
                })));
            }
            FileJob::Paste => tell(Message::Pasted(Ok(copied.clone().map(Box::new)))),
            #[cfg(target_os = "macos")]
            FileJob::PasteThis(bytes) => {
                let result = project::read_picture(&bytes).map_err(|p| p.to_string());
                let new = |picture| Some(Box::new(Copied { picture, home: None }));
                tell(Message::Pasted(result.map(new)));
            }
            FileJob::Open { path, desk } => {
                let result = project::open(&path, desk).map_err(|problem| problem.to_string());
                let result = result
                    .map(|opened| (Box::new(opened.document), opened.desk, Box::new(opened.saved)));
                tell(Message::Opened { path, result });
            }
            FileJob::Forget => last = None,
            FileJob::Known(saved) => last = Some(*saved),
            FileJob::Recover { document, desk, original } => {
                let Some(recovery) = &mut recovery else { continue };
                let known = last.as_ref().filter(|last| original.as_ref() == Some(&last.path));
                let result = recovery.save(&document, &desk, original.as_deref(), known);
                // Only now is the restored drawing safe in a file of this Drawer.
                if result.is_ok()
                    && std::mem::take(&mut restored)
                    && let Some(orphan) = orphan.take()
                {
                    orphan.delete();
                }
                tell(Message::Recovered(result));
            }
            FileJob::ClearRecovery => recovery.iter_mut().for_each(Recovery::clear),
            FileJob::Remember(text) => {
                if let Some(folder) = folder {
                    let (file, new) =
                        (folder.with_file_name(FILE), folder.with_file_name("settings.new"));
                    // If it does not work, the next start only has the old settings.
                    let _ = std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &file));
                }
            }
            FileJob::KeepBrush(_) | FileJob::DeleteBrush(_) => {
                let Some(folder) = folder.map(|folder| folder.with_file_name(shelf::FOLDER)) else {
                    continue;
                };
                let result = match &job {
                    FileJob::KeepBrush(brush) => shelf::keep(&folder, brush),
                    FileJob::DeleteBrush(id) => shelf::delete(&folder, *id),
                    _ => Ok(()),
                };
                if let Err(problem) = result {
                    tell(Message::BrushesNotKept(problem.to_string()));
                }
            }
            FileJob::KeepRecovery => keep = true,
            FileJob::Restore { desk } => {
                let Some(orphan) = &mut orphan else { continue };
                let opened = project::open(&orphan.drawing, desk);
                let result = opened.map_err(|problem| problem.to_string());
                let result = result.map(|opened| (Box::new(opened.document), opened.desk));
                let (original, outdated) = (orphan.original.clone(), orphan.outdated);
                let known = orphan.known.take().map(Box::new);
                tell(Message::Restored { original, outdated, known, result });
            }
            FileJob::TookOver => restored = true,
            FileJob::DeleteOrphan => {
                if let Some(orphan) = orphan.take() {
                    orphan.delete();
                }
            }
        }
    }
    if let Some(recovery) = recovery.filter(|_| !keep) {
        recovery.finish();
    }
}

/// `cat.drawer` becomes `cat 2.drawer`, or the next number that is free.
fn numbered(path: &Path) -> PathBuf {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = match name.rsplit_once(' ') {
        Some((name, number)) if number.parse::<u32>().is_ok() => name.to_owned(),
        _ => name.into_owned(),
    };
    (2u32..)
        .map(|number| path.with_file_name(format!("{name} {number}.{EXTENSION}")))
        .find(|path| !path.exists())
        .expect("some number is free")
}

/// What was chosen in the window of the system, with the right ending.
pub fn with_ending(path: PathBuf, right: &[&str]) -> PathBuf {
    let is_right = |ending: &OsStr| right.iter().any(|right| ending.eq_ignore_ascii_case(right));
    if path.extension().is_some_and(is_right) {
        return path;
    }
    let mut name = path.into_os_string();
    name.push(".");
    name.push(right[0]);
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_get_the_next_free_number() {
        let folder = std::env::temp_dir().join(format!("drawer-numbers-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let cat = folder.join("my cat.drawer");
        assert_eq!(numbered(&cat), folder.join("my cat 2.drawer"));
        std::fs::write(folder.join("my cat 2.drawer"), "").unwrap();
        assert_eq!(numbered(&cat), folder.join("my cat 3.drawer"));
        assert_eq!(numbered(&folder.join("my cat 2.drawer")), folder.join("my cat 3.drawer"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn names_end_correctly() {
        let end =
            |name: &str| with_ending(name.into(), &[EXTENSION]).to_string_lossy().into_owned();
        assert_eq!(end("a.drawer"), "a.drawer");
        assert_eq!(end("a.Drawer"), "a.Drawer");
        assert_eq!(end("a"), "a.drawer");
        assert_eq!(with_ending("a.b".into(), &["png"]), PathBuf::from("a.b.png"));
        let small = |name: &str| with_ending(name.into(), ExportAs::Small.endings());
        for (name, right) in [("a", "a.jpg"), ("a.JPEG", "a.JPEG"), ("a.png", "a.png.jpg")] {
            assert_eq!(small(name), PathBuf::from(right));
        }
        assert_eq!(end("version 1.5"), "version 1.5.drawer");
    }
}
