//! Saving. The first time everything is written, later only what has changed.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use canvas::{Document, Folder, LayerInfo, pack, preview};
use rayon::prelude::*;
use rusqlite::{Connection, ErrorCode, OpenFlags, Transaction, TransactionBehavior, params};

use crate::moved::Mark;
use crate::{APPLICATION, Desk, FORMAT, PLAIN_FORMAT, SaveError};

/// The longest side of the small picture in the file.
const PREVIEW_SIDE: u32 = 512;
/// So many tiles are packed, then written, then the next ones. Keeps the memory small.
const AT_ONCE: usize = 256;

const TABLES: &str = "
    CREATE TABLE info (name TEXT PRIMARY KEY, value) WITHOUT ROWID;
    CREATE TABLE layers (
        id INTEGER PRIMARY KEY,
        place INTEGER NOT NULL,
        name TEXT NOT NULL,
        shown INTEGER NOT NULL,
        opacity REAL NOT NULL,
        blend TEXT NOT NULL,
        locked INTEGER NOT NULL
    );
    CREATE TABLE tiles (
        layer INTEGER NOT NULL,
        row INTEGER NOT NULL,
        col INTEGER NOT NULL,
        pixels BLOB NOT NULL,
        PRIMARY KEY (layer, row, col)
    );
    CREATE TABLE preview (png BLOB NOT NULL);
";

/// What the newest kind of file has besides.
const FOLDER_TABLES: &str = "
    ALTER TABLE layers ADD COLUMN clipped INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE layers ADD COLUMN folder INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE folders (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        shown INTEGER NOT NULL,
        opacity REAL NOT NULL
    );
";

/// The oldest kind of file that has a place for everything in this drawing.
fn format_for(document: &Document) -> i32 {
    let clipped = document.layers.iter().any(|layer| layer.info.clipped);
    if clipped || !document.folders.is_empty() { FORMAT } else { PLAIN_FORMAT }
}

/// What is in a file, so that the next save can leave out what is still the same.
pub struct Saved {
    pub path: PathBuf,
    /// Somebody else had changed the file since the last time. Here is what they left.
    pub other: Option<PathBuf>,
    pub(crate) mark: Mark,
    /// Made up for each file, and anew for each save of it. If they are different in the file,
    /// then somebody else has changed or replaced it.
    pub(crate) id: i64,
    pub(crate) saves: i64,
    pub(crate) size: [u32; 2],
    /// For each layer and place, the stamp of the tile.
    pub(crate) stamps: HashMap<(u32, usize), u64>,
}

impl Saved {
    /// So that a later run of Drawer can tell whether the file is still the same.
    pub fn note(&self) -> String {
        format!("{} {}", self.id, self.saves)
    }

    /// From what `note` gave. The next save writes everything, but as always it keeps what
    /// somebody else has put there.
    pub fn from_note(path: &Path, note: &str) -> Option<Self> {
        let (id, saves) = note.split_once(' ')?;
        let (id, saves) = (id.parse().ok()?, saves.parse().ok()?);
        let (path, mark) = (path.to_owned(), Mark::of(path));
        Some(Self { path, other: None, mark, id, saves, size: [0; 2], stamps: HashMap::new() })
    }

    /// Whether the file at this place is still as it was then. `None` if that can't be found out.
    pub fn is_at(&self, path: &Path) -> Option<bool> {
        use ErrorCode::{CannotOpen, DatabaseBusy, DatabaseLocked};
        use ErrorCode::{PermissionDenied, ReadOnly, SystemIoFailure};
        // With writing allowed, because a save that was cut off is taken back now.
        let file = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .or_else(|_| Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY));
        match file.and_then(|file| numbers(&file)) {
            Ok(there) => Some(there == [self.id, self.saves]),
            Err(problem) => match problem.sqlite_error_code() {
                Some(
                    CannotOpen | DatabaseBusy | DatabaseLocked | PermissionDenied | ReadOnly
                    | SystemIoFailure,
                ) => None,
                // It is no drawing.
                _ => Some(false),
            },
        }
    }
}

/// The made-up numbers in a file: its own, and the one of its last save.
fn numbers(file: &Connection) -> Result<[i64; 2], rusqlite::Error> {
    let number = |name: &str| {
        file.query_row("SELECT value FROM info WHERE name = ?1", [name], |row| row.get(0))
    };
    Ok([number("id")?, number("saves")?])
}

/// Writes a drawing to a file. `last` is what the last save or opening gave back, or nothing if
/// the user just chose this place. Until this is finished the old file stays as it was, whatever
/// happens. If the file was moved since then, it is saved where it is now.
pub fn save(
    document: &Document,
    desk: &Desk,
    path: &Path,
    last: Option<&Saved>,
) -> Result<Saved, SaveError> {
    let last = last.filter(|last| last.path == path);
    let moved = last.filter(|_| !path.exists()).and_then(moved_to);
    let path = moved.as_deref().unwrap_or(path);
    match last.map_or(Ok(None), |last| update(document, desk, path, last)) {
        Ok(Some(saved)) => Ok(saved),
        Ok(None) => write_new(document, desk, path, last),
        Err(SaveError::Database(problem))
            if problem.sqlite_error_code() == Some(ErrorCode::NotADatabase) =>
        {
            write_new(document, desk, path, last)
        }
        Err(problem) => Err(problem),
    }
}

/// Where the file of the last save is now, if it is still that file.
fn moved_to(last: &Saved) -> Option<PathBuf> {
    let path = last.mark.path()?;
    let file = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let id = file.query_row("SELECT value FROM info WHERE name = 'id'", [], |row| row.get(0));
    (id == Ok(last.id)).then_some(path)
}

/// Beside the real one, so the old file is there until the new one is complete. If it is not the
/// one from the last time any more, it gets another name.
fn write_new(
    document: &Document,
    desk: &Desk,
    path: &Path,
    last: Option<&Saved>,
) -> Result<Saved, SaveError> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    // Left over, if Drawer was stopped in the middle of an earlier save.
    match std::fs::remove_file(&part) {
        Err(problem) if problem.kind() != std::io::ErrorKind::NotFound => {
            return Err(problem.into());
        }
        _ => {}
    }
    let result = write_part(document, desk, &part, path).and_then(|mut saved| {
        settle(path)?;
        // Only now, because writing takes a while. Whoever chose this place knows what is there.
        if last.is_some_and(|last| last.is_at(path) != Some(true)) && path.is_file() {
            let other = beside(path);
            std::fs::rename(path, &other)?;
            saved.other = Some(other);
        }
        if let Err(problem) = std::fs::rename(&part, path) {
            if let Some(other) = saved.other {
                let _ = std::fs::rename(other, path);
            }
            return Err(problem.into());
        }
        saved.mark = Mark::of(path);
        Ok(saved)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// `cat.drawer` becomes `cat (other version).drawer`, or gets a number if that is there already.
fn beside(path: &Path) -> PathBuf {
    let mut name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    // No disk takes more than 255 bytes, with all that is added.
    while name.len() > 220 {
        name.pop();
    }
    let ending = path.extension().unwrap_or_default().to_string_lossy();
    let numbers = std::iter::once(String::new()).chain((2u32..).map(|number| format!(" {number}")));
    numbers
        .map(|number| path.with_file_name(format!("{name} (other version{number}).{ending}")))
        .find(|path| !path.exists())
        .expect("some number is free")
}

/// A save that was cut off leaves a journal beside the file, with what was there before. Whoever
/// opens the file puts that back, and a new file in the same place would get it too and be
/// destroyed. So the old file is settled before it is replaced.
fn settle(path: &Path) -> Result<(), SaveError> {
    let mut journal = path.as_os_str().to_owned();
    journal.push("-journal");
    let journal = PathBuf::from(journal);
    if !journal.exists() {
        return Ok(());
    }
    if path.is_file() {
        let file = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        file.busy_timeout(Duration::from_secs(3))?;
        // The first read takes the journal back.
        match file.pragma_query_value(None, "application_id", |row| row.get::<_, i32>(0)) {
            Ok(_) => return Ok(()),
            Err(problem)
                if matches!(
                    problem.sqlite_error_code(),
                    Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
                ) => {}
            Err(problem) => return Err(problem.into()),
        }
    }
    // It belongs to a file that is gone or can't be read any more.
    std::fs::remove_file(journal)?;
    Ok(())
}

fn write_part(
    document: &Document,
    desk: &Desk,
    part: &Path,
    path: &Path,
) -> Result<Saved, SaveError> {
    let mut file = Connection::open(part)?;
    // Nobody needs this file if it does not get finished.
    file.pragma_update_and_check(None, "journal_mode", "OFF", |_| Ok(()))?;
    file.pragma_update(None, "synchronous", "FULL")?;
    file.pragma_update(None, "application_id", APPLICATION)?;
    let format = format_for(document);
    file.pragma_update(None, "user_version", format)?;
    let id = made_up();
    let size = [document.width(), document.height()];
    let (path, mark, stamps) = (path.to_owned(), Mark::NONE, HashMap::new());
    let empty = Saved { path, other: None, mark, id, saves: 0, size, stamps };
    // On a Mac this is what makes the disk write it, before it takes the place of the old file.
    file.pragma_update(None, "fullfsync", true)?;
    let changes = file.transaction()?;
    changes.execute_batch(TABLES)?;
    if format == FORMAT {
        changes.execute_batch(FOLDER_TABLES)?;
    }
    let saved = write_changes(&changes, document, desk, &empty.path, &empty)?;
    changes.commit()?;
    file.close().map_err(|(_, problem)| problem)?;
    Ok(saved)
}

/// Writes only what has changed. Nothing comes back if this is not the file from the last time
/// any more, or if everything has to be written again.
fn update(
    document: &Document,
    desk: &Desk,
    path: &Path,
    last: &Saved,
) -> Result<Option<Saved>, SaveError> {
    let Ok(mut file) = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE) else {
        return Ok(None);
    };
    file.busy_timeout(Duration::from_secs(3))?;
    // Waits until the journal is really gone too. If it came back after a power cut, it would
    // take this save back.
    file.pragma_update(None, "synchronous", "EXTRA")?;
    // Only there on a Mac, where the disk otherwise only promises to write.
    file.pragma_update(None, "fullfsync", true)?;
    let same = |file: &Connection| numbers(file).ok() == Some([last.id, last.saves]);
    // Every tile has another place if the size is another one.
    if !same(&file) || last.size != [document.width(), document.height()] {
        return Ok(None);
    }
    // An older kind of file has no place for some of what is there now, and an older Drawer can't
    // open a newer one, even if nothing in it is new any more.
    let format: i32 = file.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if format != format_for(document) {
        return Ok(None);
    }
    // Space that nothing needs any more. Writing everything again gets rid of it.
    let pages: i64 = file.pragma_query_value(None, "page_count", |row| row.get(0))?;
    let unused: i64 = file.pragma_query_value(None, "freelist_count", |row| row.get(0))?;
    if unused > 1000 && unused > pages / 3 {
        return Ok(None);
    }
    let changes = file.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // A second Drawer can have saved while this one waited for its turn.
    if !same(&changes) {
        return Ok(None);
    }
    let saved = write_changes(&changes, document, desk, path, last)?;
    changes.commit()?;
    file.close().map_err(|(_, problem)| problem)?;
    // A program that syncs folders can have put another file here while this one was written to.
    // Then the drawing is not in it. Windows does not allow that.
    if cfg!(unix) && saved.is_at(path) == Some(false) {
        return Ok(None);
    }
    Ok(Some(saved))
}

fn write_changes(
    file: &Transaction,
    document: &Document,
    desk: &Desk,
    path: &Path,
    last: &Saved,
) -> Result<Saved, SaveError> {
    let mut stamps = HashMap::new();
    let mut changed = Vec::new();
    for layer in &document.layers {
        for (index, tile) in layer.tiles.filled() {
            let key = (layer.info.id, index);
            if last.stamps.get(&key) == Some(&tile.stamp()) {
                stamps.insert(key, tile.stamp());
            } else if !tile.is_empty() {
                stamps.insert(key, tile.stamp());
                changed.push((layer.info.id, layer.tiles.place(index), tile));
            }
        }
    }

    let mut put = file.prepare("INSERT OR REPLACE INTO tiles VALUES (?1, ?2, ?3, ?4)")?;
    for some in changed.chunks(AT_ONCE) {
        let packed: Vec<Vec<u8>> =
            workers().install(|| some.par_iter().map(|(.., tile)| pack(tile.pixels())).collect());
        for (&(layer, (column, row), _), packed) in some.iter().zip(packed) {
            put.execute(params![layer, row as i64, column as i64, packed])?;
        }
    }
    let across = document.width().div_ceil(canvas::TILE as u32) as usize;
    let mut remove =
        file.prepare("DELETE FROM tiles WHERE layer = ?1 AND row = ?2 AND col = ?3")?;
    for &(layer, index) in last.stamps.keys().filter(|key| !stamps.contains_key(key)) {
        remove.execute(params![layer, (index / across) as i64, (index % across) as i64])?;
    }

    file.execute("DELETE FROM layers", [])?;
    for (place, layer) in document.layers.iter().enumerate() {
        let LayerInfo { id, name, shown, opacity, blend, locked, clipped, folder } = &layer.info;
        file.execute(
            "INSERT INTO layers (id, place, name, shown, opacity, blend, locked)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, place as i64, name, shown, f64::from(*opacity), blend.name(), locked],
        )?;
        if format_for(document) == FORMAT {
            let more = "UPDATE layers SET clipped = ?2, folder = ?3 WHERE id = ?1";
            file.execute(more, params![id, clipped, folder])?;
        }
    }
    if format_for(document) == FORMAT {
        file.execute("DELETE FROM folders", [])?;
        for Folder { id, name, shown, opacity } in &document.folders {
            let one = params![id, name, shown, f64::from(*opacity)];
            file.execute("INSERT INTO folders VALUES (?1, ?2, ?3, ?4)", one)?;
        }
    }

    // Not a count: two copies of a drawing that are each saved once more would count the same.
    let saves = made_up();
    let mut put = file.prepare("INSERT OR REPLACE INTO info VALUES (?1, ?2)")?;
    put.execute(params!["id", last.id])?;
    put.execute(params!["saves", saves])?;
    put.execute(params!["drawer", env!("CARGO_PKG_VERSION")])?;
    put.execute(params!["width", document.width()])?;
    put.execute(params!["height", document.height()])?;
    put.execute(params!["paper", color_text(document.paper)])?;
    put.execute(params!["active_layer", document.layers.get(document.active).map(|l| l.info.id)])?;
    put.execute(params!["brush", desk.brush.kind.name()])?;
    put.execute(params!["brush_own", desk.own as i64])?;
    put.execute(params!["brush_size", f64::from(desk.brush.size)])?;
    put.execute(params!["brush_opacity", f64::from(desk.brush.opacity)])?;
    put.execute(params!["brush_color", color_text(desk.brush.color)])?;
    // The last save could have had one, and this one has none.
    file.execute("DELETE FROM info WHERE name GLOB 'view_*'", [])?;
    if let Some(view) = desk.view {
        put.execute(params!["view_x", view.middle[0]])?;
        put.execute(params!["view_y", view.middle[1]])?;
        put.execute(params!["view_zoom", view.zoom])?;
        put.execute(params!["view_angle", view.angle])?;
    }

    file.execute("DELETE FROM preview", [])?;
    file.execute("INSERT INTO preview VALUES (?1)", [small_picture(document)])?;
    let (path, mark) = (path.to_owned(), Mark::of(path));
    Ok(Saved { path, mark, other: None, id: last.id, saves, size: last.size, stamps })
}

/// A number that no other file and no other save has.
fn made_up() -> i64 {
    RandomState::new().build_hasher().finish() as i64
}

pub(crate) fn color_text([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn small_picture(document: &Document) -> Vec<u8> {
    let (width, height, pixels) = workers().install(|| preview(document, PREVIEW_SIDE));
    let mut file = Vec::new();
    let mut picture = png::Encoder::new(&mut file, width, height);
    picture.set_color(png::ColorType::Rgb);
    picture.set_compression(png::Compression::Fast);
    // Writing to memory can't fail.
    let mut picture = picture.write_header().expect("the size is right");
    picture.write_image_data(&pixels).expect("the pixels are complete");
    picture.finish().expect("nothing is missing");
    file
}

/// Threads only for packing. They are not those of the brushes, so that drawing never has to
/// wait for a save.
pub(crate) fn workers() -> &'static rayon::ThreadPool {
    static WORKERS: OnceLock<rayon::ThreadPool> = OnceLock::new();
    WORKERS.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .thread_name(|i| format!("packing {i}"))
            .build()
            .expect("two threads can be started")
    })
}
