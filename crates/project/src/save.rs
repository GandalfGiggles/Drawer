//! Saving. The first time everything is written, later only what has changed.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use canvas::{Document, LayerInfo, pack, preview};
use rayon::prelude::*;
use rusqlite::{Connection, ErrorCode, OpenFlags, Transaction, TransactionBehavior, params};

use crate::{APPLICATION, Desk, FORMAT, SaveError};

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

/// What is in a file, so that the next save can leave out what is still the same.
pub struct Saved {
    pub path: PathBuf,
    /// Made up for each file, and how often it was saved. If they are different in the file,
    /// then somebody else has changed or replaced it.
    pub(crate) id: i64,
    pub(crate) saves: i64,
    pub(crate) size: [u32; 2],
    /// For each layer and place, the stamp of the tile.
    pub(crate) stamps: HashMap<(u32, usize), u64>,
}

/// Writes a drawing to a file. `last` is what the last save or opening gave back. Until this is
/// finished the old file stays as it was, whatever happens.
pub fn save(
    document: &Document,
    desk: &Desk,
    path: &Path,
    last: Option<&Saved>,
) -> Result<Saved, SaveError> {
    let last = last.filter(|last| last.path == path);
    match last.map(|last| update(document, desk, last)).transpose() {
        Ok(Some(Some(saved))) => Ok(saved),
        Ok(_) => write_new(document, desk, path),
        // Somebody put something else there.
        Err(SaveError::Database(problem))
            if problem.sqlite_error_code() == Some(ErrorCode::NotADatabase) =>
        {
            write_new(document, desk, path)
        }
        Err(problem) => Err(problem),
    }
}

/// Beside the real one, so the old file is there until the new one is complete.
fn write_new(document: &Document, desk: &Desk, path: &Path) -> Result<Saved, SaveError> {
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
    let result = write_part(document, desk, &part, path).and_then(|saved| {
        std::fs::rename(&part, path)?;
        Ok(saved)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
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
    file.pragma_update(None, "user_version", FORMAT)?;
    let id = RandomState::new().build_hasher().finish() as i64;
    let size = [document.width(), document.height()];
    let empty = Saved { path: path.to_owned(), id, saves: 0, size, stamps: HashMap::new() };
    let changes = file.transaction()?;
    changes.execute_batch(TABLES)?;
    let saved = write_changes(&changes, document, desk, &empty)?;
    changes.commit()?;
    file.close().map_err(|(_, problem)| problem)?;
    Ok(saved)
}

/// Writes only what has changed. `None`: this is not the file from the last time any more.
fn update(document: &Document, desk: &Desk, last: &Saved) -> Result<Option<Saved>, SaveError> {
    if last.size != [document.width(), document.height()] {
        // Every tile has another place now.
        return Ok(None);
    }
    let Ok(mut file) = Connection::open_with_flags(&last.path, OpenFlags::SQLITE_OPEN_READ_WRITE)
    else {
        return Ok(None);
    };
    file.busy_timeout(Duration::from_secs(3))?;
    file.pragma_update(None, "synchronous", "FULL")?;
    // Only there on a Mac, where the disk otherwise only promises to write.
    file.pragma_update(None, "fullfsync", true)?;
    let number = |name: &str| -> Result<i64, rusqlite::Error> {
        file.query_row("SELECT value FROM info WHERE name = ?1", [name], |row| row.get(0))
    };
    if number("id").ok() != Some(last.id) || number("saves").ok() != Some(last.saves) {
        return Ok(None);
    }
    // An older kind of file has no place for some of what is there now.
    let format: i32 = file.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if format != FORMAT {
        return Ok(None);
    }
    // Space that nothing needs any more. Writing everything again gets rid of it.
    let pages: i64 = file.pragma_query_value(None, "page_count", |row| row.get(0))?;
    let unused: i64 = file.pragma_query_value(None, "freelist_count", |row| row.get(0))?;
    if unused > 1000 && unused > pages / 3 {
        return Ok(None);
    }
    let changes = file.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let saved = write_changes(&changes, document, desk, last)?;
    changes.commit()?;
    file.close().map_err(|(_, problem)| problem)?;
    Ok(Some(saved))
}

fn write_changes(
    file: &Transaction,
    document: &Document,
    desk: &Desk,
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
        let LayerInfo { id, name, shown, opacity, blend, locked } = &layer.info;
        file.execute(
            "INSERT INTO layers VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, place as i64, name, shown, f64::from(*opacity), blend.name(), locked],
        )?;
    }

    let saves = last.saves + 1;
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
    Ok(Saved { path: last.path.clone(), id: last.id, saves, size: last.size, stamps })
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
