//! The fonts inside Drawer have the letters of Europe. A Mac has fonts for all others, such as those
//! of Hindi, Arabic and Chinese. Without them the names of layers, brushes and files would be boxes
//! in these languages.

use std::ffi::c_void;
use std::ptr::{NonNull, null};
use std::sync::Arc;

use egui::epaint::text::{FallbackRequest, FontInsert, FontPriority, InsertFontFamily};
use egui::{FontData, FontFamily};
use objc2::rc::{Retained, autoreleasepool};
use objc2_foundation::{NSData, NSDataReadingOptions, NSString, NSURL};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::DrawSettings;
use skrifa::outline::pen::SvgPen;
use skrifa::raw::FileRef;
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider};

/// Something that belongs to the system.
type Ref = *const c_void;

/// A part of a text.
#[repr(C)]
struct Part {
    from: isize,
    length: isize,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(thing: Ref);
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontURLAttribute: Ref;
    fn CTFontCreateUIFontForLanguage(kind: u32, size: f64, language: Ref) -> Ref;
    fn CTFontCreateForString(font: Ref, text: Ref, part: Part) -> Ref;
    fn CTFontCopyAttribute(font: Ref, name: Ref) -> Ref;
    fn CTFontCopyPostScriptName(font: Ref) -> Ref;
}

/// `kCTFontUIFontSystem`: the font of menus and buttons.
const USUAL: u32 = 2;

/// The font that the system uses for Chinese can't be drawn by egui, but these can. Each has its
/// file and its name. The last one is plain, but it has the letters of nearly every language.
const OTHERS: [[&str; 2]; 2] = [
    ["/System/Library/Fonts/Hiragino Sans GB.ttc", "HiraginoSansGB-W3"],
    ["/System/Library/Fonts/Supplemental/Arial Unicode.ttf", "ArialUnicodeMS"],
];

/// A font of the system.
struct Font(NonNull<c_void>);

impl Font {
    fn new(font: Ref) -> Option<Self> {
        NonNull::new(font.cast_mut()).map(Self)
    }

    /// The one that the system would use for this text.
    fn of(text: &str) -> Option<Self> {
        let text = NSString::from_str(text);
        let whole = Part { from: 0, length: text.length() as isize };
        // SAFETY: a font of any size without a special language.
        let usual = Self::new(unsafe { CTFontCreateUIFontForLanguage(USUAL, 13.0, null()) })?;
        // SAFETY: a font, a text and its whole length. A `NSString` is a `CFString` too.
        Self::new(unsafe { CTFontCreateForString(usual.get(), (&raw const *text).cast(), whole) })
    }

    fn get(&self) -> Ref {
        self.0.as_ptr()
    }

    fn file(&self) -> Option<Retained<NSString>> {
        // SAFETY: this is the address of a file, and a `CFURL` is a `NSURL` too. It belongs to
        // Drawer, because the name of the function has "Copy" in it.
        let file: Option<Retained<NSURL>> = unsafe {
            Retained::from_raw(
                CTFontCopyAttribute(self.get(), kCTFontURLAttribute).cast_mut().cast(),
            )
        };
        // SAFETY: only read.
        unsafe { file?.path() }
    }

    fn name(&self) -> Option<String> {
        // SAFETY: a `CFString` is a `NSString` too, and it belongs to Drawer like the file.
        let name: Option<Retained<NSString>> =
            unsafe { Retained::from_raw(CTFontCopyPostScriptName(self.get()).cast_mut().cast()) };
        Some(name?.to_string())
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: it came from a function with "Create" in its name, and nobody uses it after this.
        unsafe { CFRelease(self.get()) };
    }
}

/// The content of a file. Only the parts that are used come into the memory, because some of these
/// fonts are very big.
struct Content(Retained<NSData>);

impl AsRef<[u8]> for Content {
    fn as_ref(&self) -> &[u8] {
        self.0.bytes()
    }
}

/// egui asks for a font when none of those it has can draw what `request` says. It keeps the answer.
pub fn find(request: &FallbackRequest) -> Option<FontInsert> {
    let letter = request.cluster.chars().next()?;
    autoreleasepool(|_| {
        let usual = Font::of(request.cluster);
        let usual = usual.and_then(|font| Some((font.file()?, font.name()?)));
        let others = OTHERS.map(|[file, name]| (NSString::from_str(file), name.to_owned()));
        let mut fonts = usual.into_iter().chain(others);
        fonts.find_map(|(file, name)| open(&file, name, letter, request.family))
    })
}

/// Only if the font can draw the letter.
fn open(file: &NSString, name: String, letter: char, family: &FontFamily) -> Option<FontInsert> {
    // SAFETY: only opens a file. Those of the system never change, so they can stay where they are.
    let content = unsafe {
        NSData::dataWithContentsOfFile_options_error(
            file,
            NSDataReadingOptions::NSDataReadingMappedIfSafe,
        )
    };
    let content = Content(content.ok()?);
    let fonts = match FileRef::new(content.as_ref()).ok()? {
        FileRef::Font(_) => 1,
        FileRef::Collection(fonts) => fonts.len(),
    };
    let font = |index| FontRef::from_index(content.as_ref(), index);
    let is_it = |font: FontRef| {
        let names = font.localized_strings(StringId::POSTSCRIPT_NAME);
        names.into_iter().any(|found| found.chars().eq(name.chars()))
    };
    let index = (0..fonts).find(|&index| font(index).is_ok_and(is_it)).unwrap_or(0);
    if !can_draw(&font(index).ok()?, letter) {
        return None;
    }
    let families =
        vec![InsertFontFamily { family: family.clone(), priority: FontPriority::Lowest }];
    Some(FontInsert::new(&name, FontData::from_blob(Arc::new(content), index), families))
}

/// An emoji is a small photo, and all that its outline has are two dots. egui would leave a gap.
fn can_draw(font: &FontRef, letter: char) -> bool {
    let Some(glyph) = font.charmap().map(letter).and_then(|id| font.outline_glyphs().get(id))
    else {
        return false;
    };
    let mut outline = SvgPen::new();
    let how = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
    let is_drawn = glyph.draw(how, &mut outline).is_ok();
    // Straight lines, and two kinds of bent ones.
    is_drawn && (letter.is_whitespace() || outline.to_string().contains(['L', 'Q', 'C']))
}

#[cfg(test)]
mod tests {
    use egui::FontId;

    #[test]
    fn names_in_other_languages_can_be_read() {
        let context = crate::panel_thread::context();
        drop(context.run_ui(egui::RawInput::default(), |_| {}));
        for text in [
            "मेरी बिल्ली",
            "আমার বিড়াল",
            "என் பூனை",
            "મારી બિલાડી",
            "ਮੇਰੀ ਬਿੱਲੀ",
            "నా పిల్లి",
            "قطتي",
            "میری بلی",
            "החתול שלי",
            "我的貓",
            "我的猫",
            "わたしのねこ",
            "ネコ",
            "내 고양이",
            "แมวของฉัน",
            // A Mac writes this narrow space into the names of its screenshots.
            "Screenshot 2026-12-24 at 6.23.27\u{202f}PM",
        ] {
            for font in [FontId::proportional(14.0), FontId::monospace(12.0)] {
                assert!(context.fonts_mut(|fonts| fonts.has_glyphs(&font, text)), "{text}");
            }
        }
        // It stays a box. That is better than a gap.
        let font = FontId::proportional(14.0);
        assert!(!context.fonts_mut(|fonts| fonts.has_glyph(&font, '😀')));
    }
}
