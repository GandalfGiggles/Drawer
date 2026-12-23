//! Saving and opening, on their own thread, so that drawing never waits for a disk.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use canvas::Document;
use project::{Desk, EXTENSION, Saved};

use crate::studio::{Alarm, Message, Tell};

pub enum FileJob {
    Save {
        document: Document,
        state: u64,
        desk: Desk,
        path: PathBuf,
    },
    /// Beside the real file. The next save still goes to the real one.
    SaveCopy {
        document: Document,
        desk: Desk,
        beside: PathBuf,
    },
    Open {
        path: PathBuf,
        desk: Desk,
    },
    /// A new drawing has no file yet.
    Forget,
}

pub fn start(tell: Tell) -> (Sender<FileJob>, JoinHandle<()>) {
    let (sender, jobs) = channel();
    let thread = std::thread::Builder::new().name("files".to_owned());
    let thread = thread.spawn(move || work(&jobs, &tell)).expect("threads can be started");
    (sender, thread)
}

fn work(jobs: &Receiver<FileJob>, tell: &Tell) {
    let _alarm = Alarm::new(tell, "files");
    let mut last: Option<Saved> = None;
    // Ends when the window is gone, but not before everything is written.
    for job in jobs {
        match job {
            FileJob::Save { document, state, desk, path } => {
                let result = project::save(&document, &desk, &path, last.as_ref());
                let result = result.map(|saved| last = Some(saved)).map_err(|p| p.to_string());
                tell(Message::Saved { path, state, result });
            }
            FileJob::SaveCopy { document, desk, beside } => {
                let path = numbered(&beside);
                let result = project::save(&document, &desk, &path, None);
                let result = result.map(|_| ()).map_err(|problem| problem.to_string());
                tell(Message::CopySaved { path, result });
            }
            FileJob::Open { path, desk } => {
                let result = project::open(&path, desk).map_err(|problem| problem.to_string());
                let result = result.map(|opened| {
                    last = Some(opened.saved);
                    (Box::new(opened.document), opened.desk)
                });
                tell(Message::Opened { path, result });
            }
            FileJob::Forget => last = None,
        }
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
pub fn with_ending(path: PathBuf) -> PathBuf {
    if path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case(EXTENSION)) {
        return path;
    }
    let mut name = path.into_os_string();
    name.push(".");
    name.push(EXTENSION);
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
        let end = |name: &str| with_ending(name.into()).to_string_lossy().into_owned();
        assert_eq!(end("a.drawer"), "a.drawer");
        assert_eq!(end("a.Drawer"), "a.Drawer");
        assert_eq!(end("a"), "a.drawer");
        assert_eq!(end("version 1.5"), "version 1.5.drawer");
    }
}
