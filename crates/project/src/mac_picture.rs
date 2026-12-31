//! Pictures that Drawer can't read itself, but every Mac can: photos of an iPhone (HEIC), TIFF, GIF
//! and the raw files of cameras. The system reads them, so no library is needed.

use std::ffi::c_void;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{NonNull, null};

use canvas::MAX_SIDE;
use image::metadata::Orientation;
use image::{DynamicImage, RgbaImage};
use objc2::rc::autoreleasepool;

use crate::OpenError;
use crate::picture::{MOST_BYTES, to_usual_colors};

/// Something that belongs to the system.
type Ref = *const c_void;

#[repr(C)]
struct Rect {
    corner: [f64; 2],
    size: [f64; 2],
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(thing: Ref);
    fn CFEqual(one: Ref, other: Ref) -> u8;
    fn CFDataCreate(allocator: Ref, bytes: *const u8, length: isize) -> Ref;
    fn CFDataGetBytePtr(data: Ref) -> *const u8;
    fn CFDataGetLength(data: Ref) -> isize;
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: Ref,
        path: *const u8,
        length: isize,
        is_folder: u8,
    ) -> Ref;
    fn CFDictionaryGetValue(dictionary: Ref, key: Ref) -> Ref;
    fn CFNumberGetValue(number: Ref, kind: isize, value: *mut i64) -> u8;
    fn CFStringGetCString(text: Ref, to: *mut u8, room: isize, encoding: u32) -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: Ref;
    fn CGColorSpaceCreateWithName(name: Ref) -> Ref;
    fn CGColorSpaceGetModel(colors: Ref) -> i32;
    fn CGColorSpaceCopyICCData(colors: Ref) -> Ref;
    fn CGBitmapContextCreate(
        pixels: *mut c_void,
        width: usize,
        height: usize,
        bits_of_a_part: usize,
        bytes_of_a_row: usize,
        colors: Ref,
        layout: u32,
    ) -> Ref;
    fn CGContextSetBlendMode(context: Ref, mode: i32);
    fn CGContextDrawImage(context: Ref, place: Rect, image: Ref);
    fn CGImageGetWidth(image: Ref) -> usize;
    fn CGImageGetHeight(image: Ref) -> usize;
    fn CGImageGetBitsPerComponent(image: Ref) -> usize;
    fn CGImageGetColorSpace(image: Ref) -> Ref;
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    static kCGImagePropertyOrientation: Ref;
    static kCGImagePropertyPixelWidth: Ref;
    static kCGImagePropertyPixelHeight: Ref;
    fn CGImageSourceCreateWithURL(url: Ref, options: Ref) -> Ref;
    fn CGImageSourceCreateWithData(data: Ref, options: Ref) -> Ref;
    fn CGImageSourceGetType(source: Ref) -> Ref;
    fn CGImageSourceGetPrimaryImageIndex(source: Ref) -> usize;
    fn CGImageSourceCopyPropertiesAtIndex(source: Ref, index: usize, options: Ref) -> Ref;
    fn CGImageSourceCreateImageAtIndex(source: Ref, index: usize, options: Ref) -> Ref;
}

/// `kCFNumberSInt64Type`.
const WHOLE_NUMBER: isize = 4;
/// `kCFStringEncodingUTF8`.
const UTF8: u32 = 0x0800_0100;
/// `kCGColorSpaceModelRGB`.
const RED_GREEN_BLUE: i32 = 1;
/// `kCGBlendModeCopy`: whatever was there before does not count.
const COPY: i32 = 17;
/// `kCGImageAlphaPremultipliedLast` and `kCGBitmapByteOrder32Big`: red, green, blue, alpha.
const RGBA: u32 = 1 | 4 << 12;

/// No picture has such a pixel: it can't be seen, but it has a color. Where one is left, the system
/// could not read the file. It does not say so.
const UNTOUCHED: [u8; 4] = [1, 1, 1, 0];

/// Something of the system that is let go at the end.
struct Owned(NonNull<c_void>);

impl Owned {
    fn new(thing: Ref) -> Option<Self> {
        NonNull::new(thing.cast_mut()).map(Self)
    }

    fn get(&self) -> Ref {
        self.0.as_ptr()
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: it came from a function with "Create" or "Copy" in its name, so it belongs to
        // Drawer, and nobody uses it after this.
        unsafe { CFRelease(self.get()) };
    }
}

/// It lies as it was photographed, and its colors are those that every screen shows.
pub fn read(path: &Path) -> Result<RgbaImage, OpenError> {
    // The system leaves things behind that go away with this.
    autoreleasepool(|_| open(path))
}

/// The same with what would be in the file.
pub fn read_bytes(bytes: &[u8]) -> Result<RgbaImage, OpenError> {
    autoreleasepool(|_| {
        // SAFETY: the bytes are copied, and the length is theirs.
        let data =
            Owned::new(unsafe { CFDataCreate(null(), bytes.as_ptr(), bytes.len() as isize) });
        let data = data.ok_or(OpenError::TooBig)?;
        // SAFETY: data, and no options. The source keeps the data for as long as it needs it.
        let source = Owned::new(unsafe { CGImageSourceCreateWithData(data.get(), null()) });
        decode(&source.ok_or(OpenError::UnknownPicture)?)
    })
}

fn open(path: &Path) -> Result<RgbaImage, OpenError> {
    let name = path.as_os_str().as_bytes();
    // SAFETY: the bytes live longer than the call, and the length is theirs.
    let url = Owned::new(unsafe {
        CFURLCreateFromFileSystemRepresentation(null(), name.as_ptr(), name.len() as isize, 0)
    });
    let url = url.ok_or(OpenError::NotFound)?;
    // SAFETY: a file address, and no options.
    let source = Owned::new(unsafe { CGImageSourceCreateWithURL(url.get(), null()) });
    decode(&source.ok_or(OpenError::UnknownPicture)?)
}

fn decode(source: &Owned) -> Result<RgbaImage, OpenError> {
    // Files of other drawing programs, and papers with many pages, are something else.
    let kind = kind_of(source).ok_or(OpenError::UnknownPicture)?;
    if ["com.adobe.photoshop-image", "com.adobe.pdf"].contains(&kind.as_str()) {
        return Err(OpenError::UnknownPicture);
    }
    // SAFETY: a source that lives longer than this, and an index that the system named itself.
    let (index, about) = unsafe {
        let index = CGImageSourceGetPrimaryImageIndex(source.get());
        (index, Owned::new(CGImageSourceCopyPropertiesAtIndex(source.get(), index, null())))
    };
    let about = about.ok_or_else(broken)?;
    // SAFETY: names that the system has for as long as the program runs.
    let [wide, high, turned] = unsafe {
        [kCGImagePropertyPixelWidth, kCGImagePropertyPixelHeight, kCGImagePropertyOrientation]
    }
    .map(|name| number(&about, name));
    // Asked before, because reading a huge one would need much memory.
    fits(wide.unwrap_or(1), high.unwrap_or(1))?;
    // SAFETY: as above.
    let image = Owned::new(unsafe { CGImageSourceCreateImageAtIndex(source.get(), index, null()) });
    let mut picture = DynamicImage::from(pixels_of(&image.ok_or_else(broken)?)?);
    if let Some(turned) = turned.and_then(|n| Orientation::from_exif(n.try_into().ok()?)) {
        picture.apply_orientation(turned);
    }
    Ok(picture.into_rgba8())
}

/// How the system calls this kind of file, such as "public.heic".
fn kind_of(source: &Owned) -> Option<String> {
    let mut text = [0_u8; 128];
    // SAFETY: the name belongs to the source, which lives longer. The room is as big as it says,
    // and the last byte of it stays 0.
    let there = unsafe {
        let kind = CGImageSourceGetType(source.get());
        !kind.is_null()
            && CFStringGetCString(kind, text.as_mut_ptr(), text.len() as isize, UTF8) != 0
    };
    let text = text.split(|&byte| byte == 0).next()?;
    there.then(|| String::from_utf8_lossy(text).into_owned())
}

fn broken() -> OpenError {
    OpenError::Damaged("a part of it is missing".to_owned())
}

fn number(about: &Owned, name: Ref) -> Option<i64> {
    let mut value = 0;
    // SAFETY: a dictionary and a name of it. All three values that are asked for are numbers.
    unsafe {
        let number = CFDictionaryGetValue(about.get(), name);
        (!number.is_null() && CFNumberGetValue(number, WHOLE_NUMBER, &mut value) != 0)
            .then_some(value)
    }
}

fn fits(width: i64, height: i64) -> Result<(), OpenError> {
    let side = 1..=i64::from(MAX_SIDE);
    let small = side.contains(&width)
        && side.contains(&height)
        && width as u64 * height as u64 * 4 <= MOST_BYTES;
    small.then_some(()).ok_or(OpenError::TooBig)
}

fn pixels_of(image: &Owned) -> Result<RgbaImage, OpenError> {
    // SAFETY: a name that the system has for as long as the program runs.
    let usual = Owned::new(unsafe { CGColorSpaceCreateWithName(kCGColorSpaceSRGB) });
    let usual = usual.ok_or_else(broken)?;
    // SAFETY: the colors belong to the image, which lives longer than this.
    let own = unsafe { CGImageGetColorSpace(image.get()) };
    // The strong colors of phones become usual ones in the same way as in every other picture.
    if let Some(profile) = profile_of(image, own, &usual)
        && let Ok(mut picture) = drawn(image, own)
        && to_usual_colors(&mut picture, &profile)
    {
        return Ok(picture);
    }
    drawn(image, usual.get())
}

/// What the colors of a picture mean, if they are not the usual ones. Only for simple pictures:
/// the system knows best what to do with all others, such as those for printing or with HDR.
fn profile_of(image: &Owned, own: Ref, usual: &Owned) -> Option<Vec<u8>> {
    // SAFETY: all of it lives longer than this, and the bytes are copied while they are there.
    unsafe {
        let simple = !own.is_null()
            && CGColorSpaceGetModel(own) == RED_GREEN_BLUE
            && CGImageGetBitsPerComponent(image.get()) == 8;
        if !simple || CFEqual(own, usual.get()) != 0 {
            return None;
        }
        let profile = Owned::new(CGColorSpaceCopyICCData(own))?;
        let (bytes, length) = (CFDataGetBytePtr(profile.get()), CFDataGetLength(profile.get()));
        (!bytes.is_null())
            .then(|| std::slice::from_raw_parts(bytes, length.max(0) as usize).to_vec())
    }
}

/// The picture with these colors.
fn drawn(image: &Owned, colors: Ref) -> Result<RgbaImage, OpenError> {
    // SAFETY: an image that lives longer than this.
    let [width, height] = unsafe { [CGImageGetWidth(image.get()), CGImageGetHeight(image.get())] };
    fits(width as i64, height as i64)?;
    let mut pixels = UNTOUCHED.repeat(width * height);
    // SAFETY: there are as many bytes as rows of this length need, and they live longer than the
    // context, which is let go before anybody else looks at them.
    let context = Owned::new(unsafe {
        CGBitmapContextCreate(pixels.as_mut_ptr().cast(), width, height, 8, width * 4, colors, RGBA)
    });
    let context = context.ok_or_else(broken)?;
    let everything = Rect { corner: [0.0; 2], size: [width as f64, height as f64] };
    // SAFETY: both live longer than the calls.
    unsafe {
        CGContextSetBlendMode(context.get(), COPY);
        CGContextDrawImage(context.get(), everything, image.get());
    }
    drop(context);
    // The system has the colors multiplied with alpha, Drawer has not.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        if *pixel == UNTOUCHED {
            return Err(broken());
        }
        let alpha = u32::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            for part in &mut pixel[..3] {
                *part = ((u32::from(*part) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    RgbaImage::from_raw(width as u32, height as u32, pixels).ok_or(OpenError::TooBig)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;

    use canvas::{Document, pixel_parts};
    use image::Rgba;
    use moxcms::ColorProfile;

    use super::*;
    use crate::{open_picture, read_picture};

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("drawer-mac-picture-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        /// The picture as a file of this kind. A tool of the Mac makes it.
        fn made(&self, picture: &RgbaImage, kind: &str) -> PathBuf {
            let [from, to] = ["png", kind].map(|ending| self.0.join(format!("made.{ending}")));
            picture.save(&from).unwrap();
            let mut sips = Command::new("/usr/bin/sips");
            sips.args(["-s", "format", kind]).arg(&from).arg("--out").arg(&to);
            let done = sips.output().unwrap();
            assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
            to
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Red on the left, blue on the right.
    fn halves(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, _| {
            Rgba(if x < width / 2 { [220, 30, 30, 255] } else { [30, 30, 220, 255] })
        })
    }

    fn look(document: &Document, x: usize, y: usize) -> [u8; 4] {
        pixel_parts(document.layers[0].tiles.pixel(x, y))
    }

    /// A simple TIFF: all pixels in one piece, with alpha.
    fn tiff([width, height]: [u32; 2], color: [u8; 4], turned: u32, profile: &[u8]) -> Vec<u8> {
        let mut pixels = color.repeat((width * height) as usize);
        // The upper left corner is green, to see how it lies. Beside it is nothing.
        pixels[..4].copy_from_slice(&[0, 200, 0, 255]);
        pixels[7] = 0;
        const PARTS: u32 = 12;
        let after = 8 + 2 + PARTS * 12 + 4;
        let (bits, picture) = (after, after + 8);
        let colors = picture + pixels.len() as u32;
        let mut file = b"II*\0\x08\0\0\0".to_vec();
        file.extend((PARTS as u16).to_le_bytes());
        for (name, kind, count, value) in [
            (256, 4, 1, width),
            (257, 4, 1, height),
            (258, 3, 4, bits),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, picture),
            (274, 3, 1, turned),
            (277, 3, 1, 4),
            (278, 4, 1, height),
            (279, 4, 1, pixels.len() as u32),
            (338, 3, 1, 2),
            (34675, 7, profile.len() as u32, colors),
        ] {
            let (name, kind): (u16, u16) = (name, kind);
            file.extend([name.to_le_bytes(), kind.to_le_bytes()].concat());
            file.extend([count.to_le_bytes(), value.to_le_bytes()].concat());
        }
        file.extend([0; 4]);
        file.extend([8, 0].repeat(4));
        file.extend(pixels);
        file.extend(profile);
        file
    }

    #[test]
    fn photos_of_phones_and_scanners_open() {
        let folder = Folder::new("kinds");
        for kind in ["heic", "tiff", "gif"] {
            let path = folder.made(&halves(300, 170), kind);
            // The name says something else. The content counts.
            let odd = path.with_extension("txt");
            std::fs::rename(&path, &odd).unwrap();
            // From the clipboard it comes without a file.
            let bytes = std::fs::read(&odd).unwrap();
            for document in [open_picture(&odd), read_picture(&bytes)].map(Result::unwrap) {
                assert_eq!([document.width(), document.height()], [300, 170], "{kind}");
                for (x, color) in [(5, [220, 30, 30, 255]), (290, [30, 30, 220, 255])] {
                    let seen = look(&document, x, 160);
                    let near = seen.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 8);
                    assert!(near, "{kind} {seen:?}");
                }
            }
            assert!(read_picture(&bytes[..bytes.len() / 2]).is_err());
        }
    }

    #[test]
    fn they_stand_upright_with_the_usual_colors_and_can_be_seen_through() {
        let folder = Folder::new("upright");
        let path = folder.0.join("a.tif");
        let strong = ColorProfile::new_display_p3().encode().unwrap();
        // 6: held upright, so it has to be turned clockwise.
        std::fs::write(&path, tiff([30, 10], [200, 100, 60, 128], 6, &strong)).unwrap();
        let document = open_picture(&path).unwrap();
        assert_eq!([document.width(), document.height()], [10, 30]);
        let corner = look(&document, 9, 0);
        assert!(corner[1] > 190 && corner[0] < 40, "{corner:?}");
        assert_eq!(look(&document, 9, 1), [0; 4]);
        // The same color, said in the usual way, has more red and less blue. This is exact.
        let [r, g, b, alpha] = look(&document, 3, 20);
        assert_eq!(alpha, 128);
        let near = [r, g, b].iter().zip([215_u8, 93, 47]).all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(near, "{r} {g} {b}");
    }

    /// The numbers in it are inks. Read as anything else, all of it is nearly black.
    #[test]
    fn a_picture_for_a_printer_keeps_its_colors() {
        let inks = "/System/Library/ColorSync/Profiles/Generic CMYK Profile.icc";
        let folder = Folder::new("inks");
        let [from, to] = ["png", "jpg"].map(|ending| folder.0.join(format!("made.{ending}")));
        // Stronger ones can't be printed.
        let colors = [[170, 70, 60, 255], [255, 255, 255, 255], [128, 128, 128, 255]];
        let picture = RgbaImage::from_fn(300, 60, |x, _| Rgba(colors[x as usize / 100]));
        // Without alpha, which inks don't have.
        DynamicImage::from(picture).into_rgb8().save(&from).unwrap();
        let mut sips = Command::new("/usr/bin/sips");
        sips.args(["-s", "format", "jpeg", "-s", "formatOptions", "95", "--matchTo", inks]);
        let done = sips.arg(&from).arg("--out").arg(&to).output().unwrap();
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        let document = open_picture(&to).unwrap();
        for (i, color) in colors.into_iter().enumerate() {
            let seen = look(&document, i * 100 + 50, 30);
            assert!(seen.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 8), "{seen:?} {color:?}");
        }
        // Where the system can't be asked, the library has made these colors already.
        let mut picture = RgbaImage::from_pixel(4, 4, Rgba(colors[0]));
        assert!(!to_usual_colors(&mut picture, &std::fs::read(inks).unwrap()));
        assert_eq!(picture.get_pixel(1, 1), &Rgba(colors[0]));
    }

    #[test]
    fn broken_and_strange_files_are_refused() {
        let folder = Folder::new("broken");
        for kind in ["heic", "tiff", "gif"] {
            let path = folder.made(&halves(900, 700), kind);
            let whole = std::fs::read(&path).unwrap();
            for part in [0, 3, 40, whole.len() / 2, whole.len() - whole.len() / 10] {
                std::fs::write(&path, &whole[..part]).unwrap();
                assert!(open_picture(&path).is_err(), "{part} of {} {kind}", whole.len());
            }
        }
        // It says that it is bigger than it is.
        let path = folder.0.join("wrong.tif");
        let mut wrong = tiff([20, 20], [9; 4], 1, &[]);
        wrong[18..22].copy_from_slice(&900_u32.to_le_bytes());
        std::fs::write(&path, wrong).unwrap();
        assert!(open_picture(&path).is_err());
        let path = folder.made(&halves(MAX_SIDE + 1, 20), "tiff");
        assert!(matches!(open_picture(&path), Err(OpenError::TooBig)));
        // Files of other drawing programs.
        let path = folder.made(&halves(30, 30), "psd");
        assert!(matches!(open_picture(&path), Err(OpenError::UnknownPicture)));
    }
}
