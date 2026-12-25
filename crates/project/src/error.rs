//! What can go wrong, in words for the user.

use std::fmt;
use std::io::ErrorKind;

use rusqlite::ErrorCode;
use rusqlite::ffi::{SQLITE_IOERR_DELETE, SQLITE_READONLY_ROLLBACK};

const IN_USE: &str = "another program is using the file";

#[derive(Debug)]
pub enum SaveError {
    File(std::io::Error),
    Database(rusqlite::Error),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (full, refused) = ("the disk is full", "the file or its folder can't be written to");
        match self {
            Self::File(problem) => match problem.kind() {
                ErrorKind::StorageFull => f.write_str(full),
                ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => f.write_str(refused),
                _ => problem.fmt(f),
            },
            Self::Database(problem) => match problem.sqlite_error_code() {
                Some(ErrorCode::DiskFull) => f.write_str(full),
                Some(ErrorCode::ReadOnly | ErrorCode::PermissionDenied | ErrorCode::CannotOpen) => {
                    f.write_str(refused)
                }
                Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => f.write_str(IN_USE),
                _ => problem.fmt(f),
            },
        }
    }
}

impl std::error::Error for SaveError {}

impl From<std::io::Error> for SaveError {
    fn from(problem: std::io::Error) -> Self {
        Self::File(problem)
    }
}

impl From<rusqlite::Error> for SaveError {
    fn from(problem: rusqlite::Error) -> Self {
        Self::Database(problem)
    }
}

#[derive(Debug)]
pub enum OpenError {
    NotFound,
    File(std::io::Error),
    NotADrawing,
    Newer,
    /// Neither a drawing nor a picture that Drawer knows.
    UnknownPicture,
    TooBig,
    /// What the last save has done has to be taken back first, but nothing can be written there.
    CutOff,
    Damaged(String),
    Database(rusqlite::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("there is no such file"),
            Self::File(problem) if problem.kind() == ErrorKind::PermissionDenied => {
                f.write_str("Drawer is not allowed to read this file")
            }
            Self::File(problem) => problem.fmt(f),
            Self::NotADrawing => f.write_str("this is not a Drawer file"),
            Self::Newer => f.write_str("this file was made with a newer version of Drawer"),
            Self::UnknownPicture if cfg!(target_os = "macos") => {
                f.write_str("Drawer can open drawings, and most kinds of photos and pictures")
            }
            Self::UnknownPicture => {
                f.write_str("Drawer can open drawings, and PNG, JPEG, WebP and BMP pictures")
            }
            Self::TooBig => f.write_str("the picture is too big"),
            Self::CutOff => f.write_str(
                "its last save was cut off, and here Drawer is not allowed to repair it",
            ),
            Self::Damaged(what) => write!(f, "the file is damaged: {what}"),
            Self::Database(problem) => match problem.sqlite_error_code() {
                Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => f.write_str(IN_USE),
                _ => problem.fmt(f),
            },
        }
    }
}

impl std::error::Error for OpenError {}

impl From<std::io::Error> for OpenError {
    fn from(problem: std::io::Error) -> Self {
        Self::File(problem)
    }
}

impl From<rusqlite::Error> for OpenError {
    fn from(problem: rusqlite::Error) -> Self {
        if matches!(problem, rusqlite::Error::InvalidColumnType(..)) {
            return Self::Damaged("something in it makes no sense".to_owned());
        }
        let more = problem.sqlite_error().map(|problem| problem.extended_code.get());
        match problem.sqlite_error_code() {
            Some(ErrorCode::NotADatabase) => Self::NotADrawing,
            Some(ErrorCode::CannotOpen) => Self::NotFound,
            Some(ErrorCode::DatabaseCorrupt) => Self::Damaged("it can't be read".to_owned()),
            // The first is about the file, the second about its folder.
            _ if matches!(more, Some(SQLITE_READONLY_ROLLBACK | SQLITE_IOERR_DELETE)) => {
                Self::CutOff
            }
            _ => Self::Database(problem),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The computer with the other program could be anywhere, so waiting for one is too slow here.
    #[test]
    fn a_file_that_is_in_use_is_called_that() {
        use rusqlite::ffi::{Error, SQLITE_BUSY, SQLITE_LOCKED};
        for code in [SQLITE_BUSY, SQLITE_LOCKED] {
            let problem = || rusqlite::Error::SqliteFailure(Error::new(code), None);
            assert_eq!(OpenError::from(problem()).to_string(), IN_USE);
            assert_eq!(SaveError::from(problem()).to_string(), IN_USE);
        }
    }
}
