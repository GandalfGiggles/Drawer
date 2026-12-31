//! Opening. A file can come from anywhere and be damaged, so everything in it is checked.

use std::collections::HashMap;
use std::fs::File;
use std::path::Path;

use brush::{Brush, Kind};
use canvas::{Blend, Document, Folder, Tile, View, unpack};
use rayon::prelude::*;
use rusqlite::types::FromSql;
use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::moved::Mark;
use crate::save::workers;
use crate::{APPLICATION, Desk, FORMAT, OpenError, Saved};

const MOST_LAYERS: i64 = 10_000;
/// Tiles that are read before they are unpacked.
const AT_ONCE: usize = 256;

pub struct Opened {
    pub document: Document,
    pub desk: Desk,
    /// For the next save.
    pub saved: Saved,
}

fn damaged(what: &str) -> OpenError {
    OpenError::Damaged(what.to_owned())
}

/// The brush of a new drawing is in `desk`, in case the file has none.
pub fn open(path: &Path, desk: Desk) -> Result<Opened, OpenError> {
    if !path.is_file() {
        return Err(OpenError::NotFound);
    }
    // SQLite would not say why it can't be read.
    File::open(path)?;
    // With writing allowed, because a save that was cut off is taken back now.
    let file = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .or_else(|_| Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY))?;
    file.pragma_update(None, "trusted_schema", false)?;
    // All in one look, so that a second Drawer can't save in between. The tiles of one version
    // with the numbers of another would be taken for what is in the file.
    let file = file.unchecked_transaction()?;
    let number = |name| file.pragma_query_value(None, name, |row| row.get::<_, i32>(0));
    if number("application_id")? != APPLICATION {
        return Err(OpenError::NotADrawing);
    }
    let format = number("user_version")?;
    if format > FORMAT {
        return Err(OpenError::Newer);
    }

    let side = |name| {
        let side = info::<i64>(&file, name)?.and_then(|side| u32::try_from(side).ok());
        side.ok_or_else(|| damaged("it has no size"))
    };
    let mut document = Document::without_layers(side("width")?, side("height")?)
        .map_err(|problem| OpenError::Damaged(problem.to_string()))?;
    if let Some(paper) = info::<String>(&file, "paper")? {
        document.paper = read_color(&paper).ok_or_else(|| damaged("the paper has no color"))?;
    }
    read_layers(&file, &mut document, format)?;
    let stamps = read_tiles(&file, &mut document)?;

    let id = info(&file, "id")?.unwrap_or_default();
    let saves = info(&file, "saves")?.unwrap_or_default();
    let desk = read_desk(&file, desk)?;
    let size = [document.width(), document.height()];
    let (path, mark) = (path.to_owned(), Mark::of(path));
    let saved = Saved { path, mark, other: None, id, saves, size, stamps };
    Ok(Opened { document, desk, saved })
}

fn info<T: FromSql>(file: &Connection, name: &str) -> Result<Option<T>, OpenError> {
    let value = file.query_row("SELECT value FROM info WHERE name = ?1", [name], |row| row.get(0));
    match value.optional() {
        Err(rusqlite::Error::InvalidColumnType(..)) => Err(damaged("a setting makes no sense")),
        result => Ok(result?),
    }
}

fn read_color(text: &str) -> Option<[u8; 3]> {
    let digits = text.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

fn read_layers(file: &Connection, document: &mut Document, format: i32) -> Result<(), OpenError> {
    let count: i64 = file.query_row("SELECT count(*) FROM layers", [], |row| row.get(0))?;
    if !(1..=MOST_LAYERS).contains(&count) {
        return Err(damaged("it has no layers"));
    }
    // The first kind of file knew nothing but names.
    let more = match format {
        ..2 => "",
        2 => ", shown, opacity, blend, locked",
        _ => ", shown, opacity, blend, locked, clipped, folder",
    };
    let mut layers = file.prepare(&format!("SELECT id, name{more} FROM layers ORDER BY place"))?;
    let mut rows = layers.query([])?;
    while let Some(row) = rows.next()? {
        let id = u32::try_from(row.get::<_, i64>(0)?).map_err(|_| damaged("a layer is wrong"))?;
        let info = &mut document.add_layer(id, row.get(1)?).info;
        if format >= 2 {
            (info.shown, info.locked) = (row.get(2)?, row.get(5)?);
            info.opacity = row.get::<_, f64>(3)? as f32;
            let blend = Blend::from_name(&row.get::<_, String>(4)?);
            info.blend = blend.ok_or_else(|| damaged("a layer is wrong"))?;
            if !(0.0..=1.0).contains(&info.opacity) {
                return Err(damaged("a layer is wrong"));
            }
        }
        if format >= 3 {
            info.clipped = row.get(6)?;
            let folder = u32::try_from(row.get::<_, i64>(7)?);
            info.folder = folder.map_err(|_| damaged("a layer is wrong"))?;
        }
    }
    if format >= 3 {
        read_folders(file, document)?;
    }
    let active = info::<i64>(file, "active_layer")?;
    let active = document.layers.iter().position(|layer| Some(i64::from(layer.info.id)) == active);
    document.active = active.unwrap_or(document.layers.len() - 1);
    Ok(())
}

fn read_folders(file: &Connection, document: &mut Document) -> Result<(), OpenError> {
    let mut folders = file.prepare("SELECT id, name, shown, opacity FROM folders ORDER BY id")?;
    let mut rows = folders.query([])?;
    let wrong = || damaged("a folder is wrong");
    while let Some(row) = rows.next()? {
        let id = u32::try_from(row.get::<_, i64>(0)?).ok().filter(|&id| id > 0);
        let opacity = row.get::<_, f64>(3)? as f32;
        if !(0.0..=1.0).contains(&opacity) || document.folders.len() as i64 >= MOST_LAYERS {
            return Err(wrong());
        }
        let folder =
            Folder { id: id.ok_or_else(wrong)?, name: row.get(1)?, shown: row.get(2)?, opacity };
        document.folders.push(folder);
    }
    // The layers of each lie together, and each has some.
    let runs = document.layers.chunk_by(|a, b| a.info.folder == b.info.folder);
    let mut there: Vec<_> = runs.map(|run| run[0].info.folder).filter(|&id| id > 0).collect();
    there.sort_unstable();
    if !there.iter().eq(document.folders.iter().map(|folder| &folder.id)) {
        return Err(wrong());
    }
    Ok(())
}

fn read_tiles(
    file: &Connection,
    document: &mut Document,
) -> Result<HashMap<(u32, usize), u64>, OpenError> {
    let mut stamps = HashMap::new();
    let mut tiles = file.prepare("SELECT layer, row, col, pixels FROM tiles")?;
    let mut rows = tiles.query([])?;
    let mut some: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    loop {
        let row = rows.next()?;
        let end = row.is_none();
        if let Some(row) = row {
            let number = |column| -> Result<usize, OpenError> {
                usize::try_from(row.get::<_, i64>(column)?).map_err(|_| damaged("a wrong place"))
            };
            let layer = number(0)?;
            let layer = document.layers.iter().position(|l| l.info.id as usize == layer);
            let layer = layer.ok_or_else(|| damaged("a part belongs to no layer"))?;
            let index = document.layers[layer].tiles.index(number(2)?, number(1)?);
            let index = index.ok_or_else(|| damaged("a part is outside of the drawing"))?;
            some.push((layer, index, row.get(3)?));
        }
        if end || some.len() == AT_ONCE {
            let unpacked: Result<Vec<_>, _> = workers().install(|| {
                let tile = |packed: &[u8]| Ok(Tile::from_pixels(&*unpack(packed)?));
                some.par_iter().map(|(.., packed)| tile(packed)).collect()
            });
            let unpacked = unpacked
                .map_err(|problem: canvas::BadTile| OpenError::Damaged(problem.to_string()))?;
            for ((layer, index, _), tile) in some.drain(..).zip(unpacked) {
                let layer = &mut document.layers[layer];
                stamps.insert((layer.info.id, index), tile.stamp());
                layer.tiles.set(index, Some(tile));
            }
        }
        if end {
            return Ok(stamps);
        }
    }
}

/// None of this is worth refusing a drawing for.
fn read_desk(file: &Connection, usual: Desk) -> Result<Desk, OpenError> {
    let number = |name, least: f64, most: f64| -> Result<Option<f64>, OpenError> {
        Ok(info::<f64>(file, name)?.filter(|value| (least..=most).contains(value)))
    };
    let far = f64::from(canvas::MAX_SIDE) * 4.0;
    let view = (
        number("view_x", -far, far)?,
        number("view_y", -far, far)?,
        number("view_zoom", 0.001, 1000.0)?,
        number("view_angle", -10.0, 10.0)?,
    );
    let view = match view {
        (Some(x), Some(y), Some(zoom), Some(angle)) => {
            Some(View { middle: [x, y], zoom, angle, mirrored: false })
        }
        _ => None,
    };
    let size = number("brush_size", 0.1, 5000.0)?.map(|size| size as f32);
    let color = info::<String>(file, "brush_color")?.and_then(|text| read_color(&text));
    let kind = info::<String>(file, "brush")?.and_then(|name| Kind::from_name(&name));
    let opacity = number("brush_opacity", 0.0, 1.0)?.map(|opacity| opacity as f32);
    let brush = Brush {
        kind: kind.unwrap_or(usual.brush.kind),
        size: size.unwrap_or(usual.brush.size),
        opacity: opacity.unwrap_or(usual.brush.opacity),
        color: color.unwrap_or(usual.brush.color),
        erases: false,
        smudges: false,
        recipe: usual.brush.recipe,
    };
    let own = info::<i64>(file, "brush_own")?.unwrap_or_default() as u64;
    Ok(Desk { view, brush, own })
}
