//! Finds a drawing again that got another name or another folder while it was open. On a Mac that
//! is allowed, and programs are expected to go on with the file, wherever it is.

use std::path::{Path, PathBuf};

/// Which file it is, whatever its name is.
#[cfg(target_os = "macos")]
pub struct Mark(Option<(u64, u64)>);

#[cfg(target_os = "macos")]
impl Mark {
    /// Of a file that is not there yet.
    pub const NONE: Self = Self(None);

    pub fn of(path: &Path) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self(std::fs::metadata(path).ok().map(|file| (file.dev(), file.ino())))
    }

    /// Where this file is now. The number can belong to another file by now, on some disks.
    pub fn path(&self) -> Option<PathBuf> {
        use std::ffi::{CStr, OsStr, c_int};
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;

        const F_GETPATH: c_int = 50;
        /// As long as a path can be.
        const MOST: usize = 1024;
        unsafe extern "C" {
            fn fcntl(file: c_int, what: c_int, ...) -> c_int;
        }

        let (disk, number) = self.0?;
        // On a Mac every file can be opened by its number too.
        let file = std::fs::File::open(format!("/.vol/{disk}/{number}")).ok()?;
        let mut path = [0u8; MOST];
        // SAFETY: the file is open, and this writes at most 1024 bytes with a 0 at the end.
        if unsafe { fcntl(file.as_raw_fd(), F_GETPATH, path.as_mut_ptr()) } == -1 {
            return None;
        }
        let path = CStr::from_bytes_until_nul(&path).ok()?;
        let path = PathBuf::from(OsStr::from_bytes(path.to_bytes()));
        // In the trash, or where a program that syncs folders keeps what it took away.
        let hidden = path.iter().any(|part| part.as_bytes().starts_with(b"."));
        (!hidden).then_some(path)
    }
}

#[cfg(not(target_os = "macos"))]
pub struct Mark;

#[cfg(not(target_os = "macos"))]
impl Mark {
    pub const NONE: Self = Self;

    pub fn of(_: &Path) -> Self {
        Self
    }

    pub fn path(&self) -> Option<PathBuf> {
        None
    }
}
