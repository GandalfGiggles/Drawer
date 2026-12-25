//! Autosave. It goes to a file of its own, never to the one of the user, and is there only while
//! something is unsaved. If Drawer or the computer crashes, the next Drawer finds it.
//!
//! Each running Drawer has a `.lock` file that it holds on to. If nobody holds one any more, its
//! Drawer has crashed. Inside is where the drawing was saved last, and after a zero how to tell
//! whether somebody else has changed that file since then.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use canvas::Document;
use project::{Desk, EXTENSION, Saved};

pub struct Recovery {
    drawing: PathBuf,
    lock: PathBuf,
    held: File,
    saved: Option<Saved>,
}

/// What a crashed Drawer left behind.
pub struct Orphan {
    pub drawing: PathBuf,
    lock: PathBuf,
    /// Held, so that a second Drawer does not find it too.
    held: File,
    /// The file of the user, if there was one.
    pub original: Option<PathBuf>,
    /// That file as the crashed Drawer knew it, if it did.
    pub known: Option<Saved>,
    /// Somebody has saved that file since then, so it holds newer work.
    pub outdated: bool,
    pub age: Duration,
}

fn open_lock(path: &Path, new: bool) -> std::io::Result<File> {
    OpenOptions::new().read(true).write(true).create_new(new).open(path)
}

impl Recovery {
    /// Also returns the newest thing that a crash left behind.
    pub fn start(folder: &Path) -> std::io::Result<(Self, Option<Orphan>)> {
        std::fs::create_dir_all(folder)?;
        let orphan = find_orphan(folder);
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let name = format!("{time}-{}", std::process::id());
        let lock = folder.join(format!("{name}.lock"));
        let held = open_lock(&lock, true)?;
        held.lock()?;
        let drawing = folder.join(format!("{name}.{EXTENSION}"));
        Ok((Self { drawing, lock, held, saved: None }, orphan))
    }

    pub fn save(
        &mut self,
        document: &Document,
        desk: &Desk,
        original: Option<&Path>,
        known: Option<&Saved>,
    ) -> Result<(), String> {
        let mut text = original.map(|path| path.to_string_lossy()).unwrap_or_default().into_owned();
        if let Some(known) = known {
            text = format!("{text}\0{}", known.note());
        }
        let mut note = || {
            self.held.set_len(0)?;
            self.held.seek(SeekFrom::Start(0))?;
            self.held.write_all(text.as_bytes())
        };
        note().map_err(|problem: std::io::Error| problem.to_string())?;
        let saved = project::save(document, desk, &self.drawing, self.saved.as_ref());
        self.saved = Some(saved.map_err(|problem| problem.to_string())?);
        Ok(())
    }

    /// Everything is safe somewhere else.
    pub fn clear(&mut self) {
        self.saved = None;
        let _ = std::fs::remove_file(&self.drawing);
    }

    /// Drawer closes as it should.
    pub fn finish(mut self) {
        self.clear();
        drop(self.held);
        let _ = std::fs::remove_file(&self.lock);
    }
}

impl Orphan {
    pub fn name(&self) -> String {
        let name = self.original.as_ref().and_then(|path| path.file_stem());
        name.map_or("a new drawing".to_owned(), |name| name.to_string_lossy().into_owned())
    }

    pub fn delete(self) {
        let _ = std::fs::remove_file(&self.drawing);
        drop(self.held);
        let _ = std::fs::remove_file(&self.lock);
    }
}

fn find_orphan(folder: &Path) -> Option<Orphan> {
    let locks = std::fs::read_dir(folder).ok()?.filter_map(|file| Some(file.ok()?.path()));
    let mut newest: Option<Orphan> = None;
    for lock in locks.filter(|path| path.extension().is_some_and(|ending| ending == "lock")) {
        let Ok(mut held) = open_lock(&lock, false) else { continue };
        // Somebody holds it: that Drawer is still running.
        if held.try_lock().is_err() {
            continue;
        }
        let drawing = lock.with_extension(EXTENSION);
        let Ok(about) = std::fs::metadata(&drawing) else {
            // It crashed with nothing unsaved.
            drop(held);
            let _ = std::fs::remove_file(&lock);
            continue;
        };
        let mut text = String::new();
        let _ = held.read_to_string(&mut text);
        let (original, note) = text.split_once('\0').unwrap_or((&text, ""));
        let original = (!original.is_empty()).then(|| PathBuf::from(original));
        let known = original.as_ref().and_then(|file| Saved::from_note(file, note));
        let written = |file: &std::fs::Metadata| file.modified().ok();
        let age = written(&about).and_then(|time| time.elapsed().ok()).unwrap_or_default();
        // Looked at now, because opening either of them can touch it.
        let theirs = original.as_ref().and_then(|file| std::fs::metadata(file).ok());
        let both = theirs.as_ref().and_then(written).zip(written(&about));
        let later = both.is_some_and(|(theirs, ours)| theirs > ours);
        // A program that syncs folders can put a newer version there with an old time.
        let same =
            known.as_ref().zip(original.as_ref()).and_then(|(known, file)| known.is_at(file));
        let outdated = same.map_or(later, |same| !same);
        // Older ones stay for the next start.
        if newest.as_ref().is_none_or(|newest| age < newest.age) {
            newest = Some(Orphan { drawing, lock, held, original, known, outdated, age });
        }
    }
    newest
}
