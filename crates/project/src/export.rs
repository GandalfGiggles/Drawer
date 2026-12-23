//! Writes the drawing as a picture that every other program can open.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use canvas::{Document, TILE, on_paper, see_through};
use rayon::prelude::*;

use crate::SaveError;
use crate::save::workers;

/// As a PNG, with the paper or see-through where nothing is drawn. An older file with this name
/// stays as it is until the new one is complete.
pub fn export(document: &Document, path: &Path, paper: bool) -> Result<(), SaveError> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = write(document, &part, paper)
        .and_then(|()| std::fs::rename(&part, path))
        .map_err(SaveError::from);
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

fn write(document: &Document, path: &Path, paper: bool) -> std::io::Result<()> {
    let [width, height] = [document.width() as usize, document.height() as usize];
    let mut file = BufWriter::new(File::create(path)?);
    let mut picture = png::Encoder::new(&mut file, document.width(), document.height());
    picture.set_color(if paper { png::ColorType::Rgb } else { png::ColorType::Rgba });
    picture.set_compression(png::Compression::Balanced);
    picture.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut picture = picture.write_header()?;
    let mut rows = picture.stream_writer()?;
    let across = width.div_ceil(TILE);
    // One row of tiles at a time, so a huge drawing needs little memory.
    for down in 0..height.div_ceil(TILE) {
        let tiles: Vec<_> = workers().install(|| {
            let look = |column| {
                let index = down * across + column;
                if paper { on_paper(document, index) } else { see_through(document, index) }
            };
            (0..across).into_par_iter().map(look).collect()
        });
        let mut row = Vec::with_capacity(width * 4);
        for y in 0..TILE.min(height - down * TILE) {
            row.clear();
            let pixels = tiles.iter().flat_map(|tile| &tile[y * TILE..][..TILE]).take(width);
            for pixel in pixels {
                row.extend_from_slice(&pixel.to_le_bytes()[..if paper { 3 } else { 4 }]);
            }
            rows.write_all(&row)?;
        }
    }
    rows.finish()?;
    picture.finish()?;
    file.flush()?;
    file.get_ref().sync_all()
}
