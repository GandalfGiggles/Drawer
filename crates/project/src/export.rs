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
    to_disk(file.get_ref())
}

/// Makes the disk really write the file. Many network drives on a Mac can't be asked to do that
/// all the way and say so, then they are asked for the ordinary thing.
#[cfg(target_os = "macos")]
fn to_disk(file: &File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    // Not supported (45, 102), or not for this kind of file (19, 22, 25).
    match file.sync_all() {
        Err(problem) if matches!(problem.raw_os_error(), Some(19 | 22 | 25 | 45 | 102)) => {
            unsafe extern "C" {
                fn fsync(file: std::ffi::c_int) -> std::ffi::c_int;
            }
            // SAFETY: this is how fsync(2) is declared, and `file` is open while it runs.
            match unsafe { fsync(file.as_raw_fd()) } {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        }
        result => result,
    }
}

#[cfg(not(target_os = "macos"))]
fn to_disk(file: &File) -> std::io::Result<()> {
    file.sync_all()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn a_drive_that_cant_flush_all_the_way_is_asked_for_less() {
        // Refuses it just as such a drive does, and takes the ordinary request.
        let file = File::options().write(true).open("/dev/null").unwrap();
        assert!(file.sync_all().is_err());
        to_disk(&file).unwrap();
    }
}
