//! Opens pictures of other programs, such as photos.

use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Read, Seek};
use std::path::Path;

use canvas::{Document, MAX_SIDE, TILE, Tile, pixel};
use image::error::ImageError;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use moxcms::{ColorProfile, Layout, TransformOptions};

use crate::{EXTENSION, OpenError};

/// What the names of pictures end with.
#[cfg(not(target_os = "macos"))]
pub const PICTURES: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp"];
/// A Mac reads the others itself.
#[cfg(target_os = "macos")]
pub const PICTURES: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "bmp", "heic", "heif", "avif", "tif", "tiff", "gif", "jxl",
    "jp2", "dng", "cr2", "cr3", "nef", "nrw", "arw", "raf", "orf", "rw2", "pef", "srw",
];
/// Memory for reading one. Enough for 200 million pixels.
pub(crate) const MOST_BYTES: u64 = 1 << 30;

/// Whether this is a file of Drawer and not a picture. The name can be wrong, the begin of the
/// file is not.
pub fn is_drawing(path: &Path) -> bool {
    let mut begin = [0; 16];
    let read = File::open(path).and_then(|mut file| file.read_exact(&mut begin));
    let named = path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case(EXTENSION));
    (read.is_ok() && &begin == b"SQLite format 3\0") || named
}

/// The picture as a drawing with one layer. It lies as it was photographed, and its colors are
/// those that every screen shows.
pub fn open_picture(path: &Path) -> Result<Document, OpenError> {
    if !path.is_file() {
        return Err(OpenError::NotFound);
    }
    let file = File::open(path)?;
    let picture = match read(BufReader::new(file)) {
        // Such as a photo of an iPhone.
        #[cfg(target_os = "macos")]
        Err(OpenError::UnknownPicture) => crate::mac_picture::read(path)?,
        picture => picture?,
    };
    into_document(&picture)
}

/// The same with a picture that is in no file, such as one from the clipboard.
pub fn read_picture(bytes: &[u8]) -> Result<Document, OpenError> {
    let picture = match read(Cursor::new(bytes)) {
        #[cfg(target_os = "macos")]
        Err(OpenError::UnknownPicture) => crate::mac_picture::read_bytes(bytes)?,
        picture => picture?,
    };
    into_document(&picture)
}

fn broken(problem: std::io::Error) -> OpenError {
    OpenError::Damaged(problem.to_string())
}

fn read(file: impl BufRead + Seek) -> Result<RgbaImage, OpenError> {
    use ImageFormat::{Bmp, Jpeg, Png, WebP};
    let mut reader = ImageReader::new(file).with_guessed_format().map_err(broken)?;
    // Other libraries can switch on more kinds. On a Mac the one for the clipboard does it with
    // TIFF, which the system reads much better, and the raw files of many cameras begin like one.
    if !matches!(reader.format(), Some(Bmp | Jpeg | Png | WebP)) {
        return Err(OpenError::UnknownPicture);
    }
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(MAX_SIDE), Some(MAX_SIDE));
    limits.max_alloc = Some(MOST_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    // Without these it is still a picture.
    let turned = decoder.orientation().ok();
    let profile = decoder.icc_profile().ok().flatten();
    // The library only guesses how inks look on top of each other. A Mac knows.
    #[cfg(target_os = "macos")]
    if profile.as_deref().is_some_and(is_about_inks) {
        return Err(OpenError::UnknownPicture);
    }
    let mut picture = DynamicImage::from_decoder(decoder)?;
    if let Some(turned) = turned {
        picture.apply_orientation(turned);
    }
    let mut picture = picture.into_rgba8();
    if let Some(profile) = profile {
        to_usual_colors(&mut picture, &profile);
    }
    Ok(picture)
}

/// Phones and some cameras use colors that are stronger than usual. If their profile makes no
/// sense, the colors stay as they are. Returns whether it does.
pub(crate) fn to_usual_colors(picture: &mut RgbaImage, profile: &[u8]) -> bool {
    if is_about_inks(profile) {
        // But these are red, green and blue by now.
        return false;
    }
    let Ok(profile) = ColorProfile::new_from_slice(profile) else { return false };
    let usual = ColorProfile::new_srgb();
    let options = TransformOptions::default();
    let Ok(change) = profile.create_transform_8bit(Layout::Rgba, &usual, Layout::Rgba, options)
    else {
        return false;
    };
    let across = picture.width() as usize * 4;
    let mut row = vec![0; across];
    for pixels in picture.chunks_exact_mut(across) {
        if change.transform(pixels, &mut row).is_err() {
            return false;
        }
        pixels.copy_from_slice(&row);
    }
    true
}

/// Whether this is the profile of a picture for a printer.
fn is_about_inks(profile: &[u8]) -> bool {
    profile.get(16..20) == Some(b"CMYK")
}

fn into_document(picture: &RgbaImage) -> Result<Document, OpenError> {
    let (width, height) = picture.dimensions();
    let mut document = Document::without_layers(width, height).map_err(|_| OpenError::TooBig)?;
    let tiles = &mut document.add_layer(1, "Picture".to_owned()).tiles;
    let (width, height) = (width as usize, height as usize);
    for index in 0..tiles.len() {
        let (column, row) = tiles.place(index);
        let mut tile = Tile::empty();
        let pixels = Tile::change(&mut tile);
        for y in 0..TILE.min(height - row * TILE) {
            let from = &picture.as_raw()[((row * TILE + y) * width + column * TILE) * 4..];
            let count = TILE.min(width - column * TILE);
            for (to, from) in pixels[y * TILE..][..count].iter_mut().zip(from.as_chunks().0) {
                // What can't be seen has no color.
                *to = if from[3] == 0 { 0 } else { pixel(*from) };
            }
        }
        tiles.set(index, Some(tile).filter(|tile| !tile.is_empty()));
    }
    Ok(document)
}

impl From<ImageError> for OpenError {
    fn from(problem: ImageError) -> Self {
        match problem {
            ImageError::Unsupported(_) => Self::UnknownPicture,
            ImageError::Limits(_) => Self::TooBig,
            ImageError::IoError(_) => Self::Damaged("it ends too early".to_owned()),
            problem => Self::Damaged(problem.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use canvas::pixel_parts;
    use image::codecs::jpeg::JpegEncoder;
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder, Rgba};

    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("drawer-picture-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn look(document: &Document, x: usize, y: usize) -> [u8; 4] {
        pixel_parts(document.layers[0].tiles.pixel(x, y))
    }

    /// Red on the left, blue on the right.
    fn halves(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, _| {
            Rgba(if x < width / 2 { [220, 30, 30, 255] } else { [30, 30, 220, 255] })
        })
    }

    #[test]
    fn every_kind_of_picture_opens() {
        let folder = Folder::new("kinds");
        let picture = halves(300, 170);
        for ending in ["png", "jpg", "webp", "bmp"] {
            // The name says something else. The content counts.
            let path = folder.0.join(format!("cat.{ending}.txt"));
            let format = image::ImageFormat::from_extension(ending).unwrap();
            if ending == "jpg" {
                DynamicImage::from(picture.clone())
                    .into_rgb8()
                    .save_with_format(&path, format)
                    .unwrap();
            } else {
                picture.save_with_format(&path, format).unwrap();
            }
            assert!(!is_drawing(&path));
            let document = open_picture(&path).unwrap();
            assert_eq!([document.width(), document.height()], [300, 170], "{ending}");
            for (x, color) in [(5, [220, 30, 30, 255]), (290, [30, 30, 220, 255])] {
                let seen = look(&document, x, 160);
                assert!(
                    seen.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 6),
                    "{ending} {seen:?}"
                );
            }
            // Nothing beyond the edge.
            assert_eq!((look(&document, 300, 5), look(&document, 5, 170)), ([0; 4], [0; 4]));
        }
    }

    #[test]
    fn photos_stand_upright() {
        let folder = Folder::new("upright");
        let path = folder.0.join("photo.jpg");
        let mut file = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut file, 95);
        // What a phone writes if it was held upright: "turn this clockwise".
        let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        encoder.set_exif_metadata(exif.to_vec()).unwrap();
        let picture = DynamicImage::from(halves(300, 100)).into_rgb8();
        encoder.write_image(&picture, 300, 100, ExtendedColorType::Rgb8).unwrap();
        std::fs::write(&path, file).unwrap();
        let document = open_picture(&path).unwrap();
        assert_eq!([document.width(), document.height()], [100, 300]);
        let (top, bottom) = (look(&document, 50, 10), look(&document, 50, 290));
        assert!(top[0] > 200 && top[2] < 60 && bottom[2] > 200 && bottom[0] < 60);
    }

    #[test]
    fn strong_colors_of_phones_are_understood() {
        let folder = Folder::new("colors");
        let path = folder.0.join("photo.png");
        let picture = RgbaImage::from_pixel(20, 20, Rgba([200, 100, 60, 128]));
        let mut file = Vec::new();
        let mut encoder = PngEncoder::new(&mut file);
        encoder.set_icc_profile(ColorProfile::new_display_p3().encode().unwrap()).unwrap();
        encoder.write_image(&picture, 20, 20, ExtendedColorType::Rgba8).unwrap();
        std::fs::write(&path, &file).unwrap();
        let [r, g, b, alpha] = look(&open_picture(&path).unwrap(), 5, 5);
        // The same color, said in the usual way, has more red and less blue.
        assert!((208..=222).contains(&r) && (90..=99).contains(&g) && b < 56, "{r} {g} {b}");
        assert_eq!(alpha, 128);
    }

    /// `cargo test --release -p project -- --ignored --nocapture how_long_photos`
    #[test]
    #[ignore = "measures"]
    fn how_long_photos_take() {
        let folder = Folder::new("time");
        let noise = |x: u32, y: u32| ((x * 7919 + y * 104_729) % 251 % 32) as u8;
        let photo = image::RgbImage::from_fn(6000, 4000, |x, y| {
            image::Rgb([(x / 24) as u8, (y / 16) as u8, 100 + noise(x, y)])
        });
        let time = |what: &str, begun: std::time::Instant| {
            println!("{what}: {:.0} ms", begun.elapsed().as_secs_f64() * 1000.0);
        };
        for ending in ["jpg", "png", "webp"] {
            let path = folder.0.join(format!("photo.{ending}"));
            photo.save(&path).unwrap();
            let begun = std::time::Instant::now();
            open_picture(&path).unwrap();
            time(&format!("open 6000x4000 {ending}"), begun);
        }
        let photo = into_document(&DynamicImage::from(photo).into_rgba8()).unwrap();
        // As many as Drawer uses at most.
        let workers = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
        workers.install(|| {
            for (wide, high) in [(3000, 2000), (1500, 1000), (9000, 6000)] {
                let begun = std::time::Instant::now();
                photo.resized(wide, high).unwrap();
                time(&format!("resize to {wide}x{high}"), begun);
            }
            let begun = std::time::Instant::now();
            photo.cropped([301, 203, 5303, 3507]);
            time("crop", begun);
            let mut photo = photo.clone();
            let colors = canvas::Adjust { brightness: 0.4, hue: 20.0, ..Default::default() };
            let begun = std::time::Instant::now();
            canvas::adjust(&mut photo, &colors);
            time("new colors", begun);
        });
    }

    #[test]
    fn whatever_is_no_picture_is_refused() {
        let folder = Folder::new("broken");
        let path = folder.0.join("a.png");
        assert!(matches!(open_picture(&path), Err(OpenError::NotFound)));
        std::fs::write(&path, "This is not a picture.").unwrap();
        assert!(matches!(open_picture(&path), Err(OpenError::UnknownPicture)));
        std::fs::write(&path, "").unwrap();
        assert!(open_picture(&path).is_err());
        let mut whole = Vec::new();
        let picture = halves(200, 200);
        PngEncoder::new(&mut whole)
            .write_image(&picture, 200, 200, ExtendedColorType::Rgba8)
            .unwrap();
        std::fs::write(&path, &whole[..whole.len() / 2]).unwrap();
        assert!(matches!(open_picture(&path), Err(OpenError::Damaged(_))));
        // It says that it is huge, but isn't.
        whole[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
        std::fs::write(&path, &whole).unwrap();
        assert!(open_picture(&path).is_err());
        assert!(is_drawing(Path::new("nowhere/a.Drawer")) && !is_drawing(&path));
    }
}
