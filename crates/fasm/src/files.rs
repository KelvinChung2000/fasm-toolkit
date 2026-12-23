use crate::error::ParseError;
use std::fmt::{self, Display, Formatter};
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Where a loader gets its files.
pub trait Files {
    /// The path that is the same for every name of one file.
    fn identity(&mut self, path: &Path) -> io::Result<PathBuf>;

    /// The text of the file at `path`, whose only line end is `\n`.
    fn text(&mut self, path: &Path) -> io::Result<impl AsRef<str>>;
}

/// `text` with a `\n` for each `\r\n` and each `\r`.
pub fn with_line_feeds(text: String) -> String {
    if !text.contains('\r') {
        return text;
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Why a file cannot be loaded.
#[derive(Debug, Error)]
pub enum LoadFault {
    #[error("the file cannot be read: {0}")]
    Read(#[from] io::Error),
    #[error(transparent)]
    Parse(#[from] ParseError),
    #[error("the file imports itself, as {}. Remove one of these `import` lines", chained(.0))]
    Cycle(Vec<PathBuf>),
}

/// The file that cannot be loaded, and the `import` that names it unless it is the
/// main file.
#[derive(Debug, Error)]
pub struct LoadError {
    pub file: PathBuf,
    pub fault: LoadFault,
    pub imported_by: Option<Box<ImportPlace>>,
}

/// The file, the line and the bytes of an `import`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPlace {
    pub file: PathBuf,
    pub line: u32,
    pub bytes: Range<u32>,
}

fn chained(files: &[PathBuf]) -> String {
    let files: Vec<_> = (files.iter())
        .map(|file| file.display().to_string())
        .collect();
    files.join(" -> ")
}

impl Display for LoadError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file.display(), self.fault)?;
        match &self.imported_by {
            Some(place) => {
                let ImportPlace { file, line, .. } = &**place;
                write!(f, ". {} imports it on line {line}", file.display())
            }
            None => Ok(()),
        }
    }
}
