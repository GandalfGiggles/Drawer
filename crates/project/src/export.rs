//! Writes the drawing as a picture that every other program can open.

use std::cell::RefCell;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use canvas::{Copied, Document, TILE, TilePixels, on_paper, see_through};
use image::codecs::jpeg::JpegEncoder;
use png::Compression;
use rayon::prelude::*;

use crate::SaveError;
use crate::save::workers;

/// The kinds of pictures that can be made of a drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportAs {
    /// A PNG with the paper. Every pixel stays as it is.
    #[default]
    Paper,
    /// The same without the paper, so it is see-through where nothing is drawn.
    SeeThrough,
    /// A JPEG with the paper. It is smaller, and nearly the same.
    Small,
}

impl ExportAs {
    /// What the names of such files end with. The first one is the usual one.
    pub fn endings(self) -> &'static [&'static str] {
        match self {
            Self::Paper | Self::SeeThrough => &["png"],
            Self::Small => &["jpg", "jpeg"],
        }
    }
}

/// From 1 to 100. Here a difference is hard to see, and the file is still small.
const QUALITY: u8 = 95;

/// An older file with this name stays as it is until the new one is complete.
pub fn export(document: &Document, path: &Path, how: ExportAs) -> Result<(), SaveError> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = write(document, &part, how)
        .and_then(|()| std::fs::rename(&part, path))
        .map_err(SaveError::from);
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// What is selected on the active layer, or all of it. Or of everything that is seen.
pub fn copy(document: &Document, as_seen: bool) -> Option<Copied> {
    workers().install(|| if as_seen { document.copied_as_seen() } else { document.copied() })
}

/// The same picture for other programs, see-through where nothing is. It is made quickly, so it
/// is bigger than it has to be.
pub fn png(document: &Document) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    put(document, &mut bytes, false, Compression::Fast)?;
    Ok(bytes)
}

fn write(document: &Document, path: &Path, how: ExportAs) -> std::io::Result<()> {
    let mut file = BufWriter::new(File::create(path)?);
    match how {
        ExportAs::Paper => put(document, &mut file, true, Compression::Balanced)?,
        ExportAs::SeeThrough => put(document, &mut file, false, Compression::Balanced)?,
        ExportAs::Small => {
            let picture = OnPaper { document, row: RefCell::default() };
            let mut encoder = JpegEncoder::new_with_quality(&mut file, QUALITY);
            encoder.encode_image(&picture).map_err(|problem| match problem {
                image::ImageError::IoError(problem) => problem,
                problem => std::io::Error::other(problem),
            })?;
        }
    }
    file.flush()?;
    to_disk(file.get_ref())
}

fn put(
    document: &Document,
    to: &mut impl Write,
    paper: bool,
    small: Compression,
) -> std::io::Result<()> {
    let [width, height] = [document.width() as usize, document.height() as usize];
    let mut picture = png::Encoder::new(to, document.width(), document.height());
    picture.set_color(if paper { png::ColorType::Rgb } else { png::ColorType::Rgba });
    picture.set_compression(small);
    picture.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut picture = picture.write_header()?;
    let mut rows = picture.stream_writer()?;
    // One row of tiles at a time, so a huge drawing needs little memory.
    for down in 0..height.div_ceil(TILE) {
        let tiles = row_of_tiles(document, down, paper);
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
    Ok(())
}

fn row_of_tiles(document: &Document, down: usize, paper: bool) -> Vec<Box<TilePixels>> {
    let across = (document.width() as usize).div_ceil(TILE);
    let look = |column| {
        let index = down * across + column;
        if paper { on_paper(document, index) } else { see_through(document, index) }
    };
    workers().install(|| (0..across).into_par_iter().map(look).collect())
}

/// The drawing for an encoder that goes through it once from the top to the bottom. It gets one
/// row of tiles at a time, so a huge drawing needs little memory.
struct OnPaper<'a> {
    document: &'a Document,
    /// Which row of tiles is there now.
    row: RefCell<Option<(usize, Vec<Box<TilePixels>>)>>,
}

impl image::GenericImageView for OnPaper<'_> {
    type Pixel = image::Rgb<u8>;

    fn dimensions(&self) -> (u32, u32) {
        (self.document.width(), self.document.height())
    }

    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        let (x, y) = (x as usize, y as usize);
        let mut row = self.row.borrow_mut();
        let there = row.take().filter(|(down, _)| *down == y / TILE);
        let (_, tiles) = row.insert(
            there.unwrap_or_else(|| (y / TILE, row_of_tiles(self.document, y / TILE, true))),
        );
        let [r, g, b, _] = tiles[x / TILE][y % TILE * TILE + x % TILE].to_le_bytes();
        image::Rgb([r, g, b])
    }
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
