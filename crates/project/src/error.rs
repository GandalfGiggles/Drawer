//! What can go wrong, in words for the user.

use std::fmt;

#[derive(Debug)]
pub enum SaveError {
    File(std::io::Error),
    Database(rusqlite::Error),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use rusqlite::ErrorCode;
        match self {
            Self::File(problem) => problem.fmt(f),
            Self::Database(problem) => match problem.sqlite_error_code() {
                Some(ErrorCode::DiskFull) => f.write_str("the disk is full"),
                Some(ErrorCode::ReadOnly | ErrorCode::PermissionDenied) => {
                    f.write_str("the file or its folder can't be written to")
                }
                Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
                    f.write_str("another program is using the file")
                }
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
    NotADrawing,
    Newer,
    /// Neither a drawing nor a picture that Drawer knows.
    UnknownPicture,
    TooBig,
    Damaged(String),
    Database(rusqlite::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("there is no such file"),
            Self::NotADrawing => f.write_str("this is not a Drawer file"),
            Self::Newer => f.write_str("this file was made with a newer version of Drawer"),
            Self::UnknownPicture => {
                f.write_str("Drawer can open drawings, and PNG, JPEG, WebP and BMP pictures")
            }
            Self::TooBig => f.write_str("the picture is too big"),
            Self::Damaged(what) => write!(f, "the file is damaged: {what}"),
            Self::Database(problem) => problem.fmt(f),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<rusqlite::Error> for OpenError {
    fn from(problem: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode;
        if matches!(problem, rusqlite::Error::InvalidColumnType(..)) {
            return Self::Damaged("something in it makes no sense".to_owned());
        }
        match problem.sqlite_error_code() {
            Some(ErrorCode::NotADatabase) => Self::NotADrawing,
            Some(ErrorCode::CannotOpen) => Self::NotFound,
            Some(ErrorCode::DatabaseCorrupt) => Self::Damaged("it can't be read".to_owned()),
            _ => Self::Database(problem),
        }
    }
}
