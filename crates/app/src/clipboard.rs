//! The clipboard of a Mac: pictures for other programs, and theirs for Drawer.

use std::path::{Path, PathBuf};
#[cfg(test)]
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardTypePNG};
use objc2_foundation::{NSArray, NSData, NSString, NSURL};

use crate::shared::lock;

/// What can be pasted. Many programs offer the same picture in several ways, so the best comes
/// first. Files are before that: Finder also offers the picture of their icon.
const KINDS: [&str; 8] = [
    "public.file-url",
    "public.png",
    "public.jpeg",
    "public.heic",
    "org.webmproject.webp",
    "public.tiff",
    "com.microsoft.bmp",
    "com.compuserve.gif",
];

/// Something of another program.
#[derive(Debug, PartialEq)]
pub enum Found {
    /// Pictures that were copied in Finder.
    Files(Vec<PathBuf>),
    /// What would be in the file.
    Picture(Vec<u8>),
}

/// Where a finished copy waits for the window, as a PNG.
pub type Ready = Arc<Mutex<Option<Vec<u8>>>>;

pub struct Clipboard {
    /// So many copies are still being made.
    coming: u32,
    ready: Ready,
    /// The number of the change that Drawer made. Every program counts it up.
    own: Option<isize>,
    /// Tests leave the clipboard of the user alone.
    #[cfg(test)]
    board: Rc<Board>,
}

/// A test takes its clipboard away again.
#[cfg(test)]
struct Board(Retained<NSPasteboard>);

#[cfg(test)]
impl Drop for Board {
    fn drop(&mut self) {
        // SAFETY: this is how it is declared, and nobody uses the clipboard after this.
        let () = unsafe { objc2::msg_send![&self.0, releaseGlobally] };
    }
}

impl Clipboard {
    pub fn new() -> Self {
        Self {
            coming: 0,
            ready: Ready::default(),
            own: None,
            #[cfg(test)]
            board: Rc::new(Board(Self::new_board())),
        }
    }

    /// As another program sees it, also when Drawer is gone.
    #[cfg(test)]
    pub fn of_others(&self) -> Self {
        Self { board: Rc::clone(&self.board), ..Self::new() }
    }

    /// One that nobody else knows. The Mac can make up a name for it, but it gives the same one to
    /// two tests that ask at the same moment.
    #[cfg(test)]
    fn new_board() -> Retained<NSPasteboard> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("drawer-test-{}-{number}", std::process::id());
        // SAFETY: any name will do.
        unsafe { NSPasteboard::pasteboardWithName(&NSString::from_str(&name)) }
    }

    #[cfg(test)]
    fn board(&self) -> Option<Retained<NSPasteboard>> {
        Some(self.board.0.clone())
    }

    /// As another program does it.
    #[cfg(test)]
    pub fn put_other(&self, kind: &str, bytes: &[u8]) {
        // SAFETY: bytes with a name.
        unsafe {
            self.board.0.clearContents();
            let kind = NSString::from_str(kind);
            assert!(self.board.0.setData_forType(Some(&NSData::with_bytes(bytes)), &kind));
        }
    }

    /// There is none if nobody is logged in.
    #[cfg(not(test))]
    fn board(&self) -> Option<Retained<NSPasteboard>> {
        use objc2::{ClassType, msg_send_id};
        // SAFETY: this is how it is declared, except that it can be missing.
        unsafe { msg_send_id![NSPasteboard::class(), generalPasteboard] }
    }

    /// Something is being copied, and will be ready there. `put` has to follow.
    pub fn expect(&mut self) -> Ready {
        self.coming += 1;
        Arc::clone(&self.ready)
    }

    /// For other programs, if there was something to copy.
    pub fn put(&mut self) {
        self.coming = self.coming.saturating_sub(1);
        let Some(png) = lock(&self.ready).take() else { return };
        self.own = autoreleasepool(|_| {
            let board = self.board()?;
            let data = NSData::with_bytes(&png);
            // SAFETY: a PNG that is called one. The number is the one of this change.
            unsafe {
                let change = board.clearContents();
                board.setData_forType(Some(&data), NSPasteboardTypePNG).then_some(change)
            }
        });
    }

    /// Whether the newest copy was made by Drawer. This does not read what is there.
    pub fn is_own(&self) -> bool {
        // SAFETY: only asks for a number.
        let now = || autoreleasepool(|_| self.board().map(|board| unsafe { board.changeCount() }));
        self.coming > 0 || self.own.is_some() && now() == self.own
    }

    /// The picture that another program put there. Nothing but pictures is ever read.
    pub fn look(&self) -> Option<Found> {
        autoreleasepool(|_| {
            let board = self.board()?;
            let kinds = NSArray::from_vec(KINDS.map(NSString::from_str).to_vec());
            // SAFETY: names of kinds, and then one of them.
            unsafe {
                let kind = board.availableTypeFromArray(&kinds)?;
                if &*kind == NSPasteboardTypeFileURL {
                    return Some(Found::Files(files(&board)))
                        .filter(|f| *f != Found::Files(vec![]));
                }
                Some(Found::Picture(board.dataForType(&kind)?.bytes().to_vec()))
            }
        })
    }
}

/// The files that could be pictures. Nothing is read here: a file that is only in the cloud would
/// have to come first, and the window would stand still until then.
fn files(board: &NSPasteboard) -> Vec<PathBuf> {
    // SAFETY: each of them is an address, or it is left out.
    let items = unsafe { board.pasteboardItems() };
    let path = |address: &NSString| unsafe {
        // Finder says only the number of the file. This finds its name.
        Some(PathBuf::from(NSURL::URLWithString(address)?.filePathURL()?.path()?.to_string()))
    };
    let items = items.iter().flat_map(|items| items.iter());
    items
        .filter_map(|item| path(&*unsafe { item.stringForType(NSPasteboardTypeFileURL) }?))
        .filter(|path| path.is_file() && !is_drawing(path))
        .collect()
}

fn is_drawing(path: &Path) -> bool {
    path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case(project::EXTENSION))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawer_knows_what_is_its_own() {
        let mut clipboard = Clipboard::new();
        assert!(!clipboard.is_own());
        assert_eq!(clipboard.look(), None);
        let ready = clipboard.expect();
        assert!(clipboard.is_own());
        *lock(&ready) = Some(b"a picture".to_vec());
        clipboard.put();
        assert!(clipboard.is_own());
        assert_eq!(clipboard.look(), Some(Found::Picture(b"a picture".to_vec())));
        clipboard.put_other("public.jpeg", b"a photo");
        assert!(!clipboard.is_own());
        assert_eq!(clipboard.look(), Some(Found::Picture(b"a photo".to_vec())));
        // There was nothing to copy, so the photo is still the newest.
        clipboard.expect();
        clipboard.put();
        assert!(!clipboard.is_own());
        *lock(&clipboard.expect()) = Some(b"another".to_vec());
        clipboard.put();
        assert!(clipboard.is_own());
    }

    #[test]
    fn only_pictures_are_read() {
        let clipboard = Clipboard::new();
        clipboard.put_other("public.utf8-plain-text", b"a password");
        assert_eq!(clipboard.look(), None);
    }

    #[test]
    fn files_from_finder_count_if_they_are_no_drawings() {
        let folder = std::env::temp_dir().join(format!("drawer-clipboard-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // With a space and other letters, as names have them.
        let [picture, drawing] = ["my cät.png", "my cät.drawer"].map(|name| folder.join(name));
        let clipboard = Clipboard::new();
        for file in [&picture, &drawing] {
            std::fs::write(file, b"something").unwrap();
            // SAFETY: the address of a file.
            let address = unsafe {
                NSURL::fileURLWithPath(&NSString::from_str(file.to_str().unwrap()))
                    .absoluteString()
                    .unwrap()
            };
            clipboard.put_other(KINDS[0], address.to_string().as_bytes());
            // The same file, however the system writes its name.
            let real = |file: &PathBuf| file.canonicalize().unwrap();
            match clipboard.look() {
                Some(Found::Files(found)) if file == &picture => {
                    assert_eq!(found.iter().map(real).collect::<Vec<_>>(), [real(&picture)]);
                }
                found => assert!(found.is_none() && file == &drawing, "{found:?}"),
            }
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
