use crate::text::Text;
use crate::tree::Syntax;
use fasm::language::load_program_from;
use fasm::{Files, LoadError};
use ls_types::Uri;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::{fs, io};

/// A file that is open in the editor.
#[derive(Debug, Clone)]
pub(crate) struct Document {
    pub(crate) uri: Uri,
    pub(crate) version: i32,
    pub(crate) text: Text,
}

/// The open files, each by the path without links.
pub(crate) type Documents = BTreeMap<PathBuf, Document>;

/// The path that is the same for every name of one file, which may be not on the disk yet.
fn identity(path: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(path).or_else(|error| match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => Ok(dunce::canonicalize(folder)?.join(name)),
        _ => Err(error),
    })
}

/// The path of a new document in [`Documents`]. If the file is already open with another name,
/// it is the path with that name, and if it is not a file, it is the URI.
pub(crate) fn new_path(uri: &Uri, open: &Documents) -> PathBuf {
    let is_file = uri.scheme().as_str() == "file";
    let Some(written) = uri.to_file_path().filter(|_| is_file) else {
        return PathBuf::from(uri.as_str());
    };
    identity(&written)
        .ok()
        .filter(|path| !open.contains_key(path))
        .unwrap_or_else(|| written.into_owned())
}

pub(crate) fn uri(path: &Path, open: &Documents) -> Uri {
    match open.get(path) {
        Some(document) => document.uri.clone(),
        None => Uri::from_file_path(path).expect("a path without links is absolute"),
    }
}

/// A file by its path without links, with the text that the design has from it.
#[derive(Debug, Clone)]
pub(crate) struct Source {
    pub(crate) path: PathBuf,
    pub(crate) text: Text,
}

/// What was read for a design: the open text of a file, or `None` for one on the disk.
pub(crate) type Reads = HashMap<PathBuf, Option<Text>>;

/// Gives the open text of a file, or the one on the disk if it is not open.
pub(crate) struct Reader<'a> {
    pub(crate) open: &'a Documents,
    pub(crate) reads: Reads,
    /// Each file by the path that the design writes.
    pub(crate) sources: HashMap<PathBuf, Source>,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(open: &'a Documents) -> Self {
        Self {
            open,
            reads: Reads::new(),
            sources: HashMap::new(),
        }
    }

    pub(crate) fn load(&mut self, path: &Path) -> Result<Syntax, LoadError> {
        let failed = |fault| LoadError {
            file: path.to_owned(),
            fault,
            imported_by: None,
        };
        let text = self.text(path).map_err(|error| failed(error.into()))?;
        if is_program(text.as_ref()) {
            return load_program_from(path, self).map(Syntax::Program);
        }
        let design = fasm::parse_design(text.as_ref());
        design
            .map(Syntax::Lines)
            .map_err(|error| failed(error.into()))
    }
}

/// Whether the first line of `text` says that it is version 2.
pub(crate) fn is_program(text: &str) -> bool {
    let mut words = text.lines().next().unwrap_or_default().split_whitespace();
    words.next() == Some("fasmpp") && words.next() == Some("2")
}

impl Reader<'_> {
    fn identity(&self, path: &Path) -> io::Result<PathBuf> {
        match self.open.contains_key(path) {
            true => Ok(path.to_owned()),
            false => identity(path),
        }
    }

    fn text(&mut self, written: &Path) -> io::Result<Text> {
        let path = Reader::identity(self, written)?;
        let open = self.open.get(&path).map(|document| document.text.clone());
        self.reads.insert(path.clone(), open.clone());
        let text = match open {
            Some(text) => text,
            None => Text::new(fs::read_to_string(&path)?),
        };
        let source = Source {
            path,
            text: text.clone(),
        };
        self.sources.insert(written.to_owned(), source);
        Ok(text)
    }
}

impl Files for &mut Reader<'_> {
    fn identity(&mut self, path: &Path) -> io::Result<PathBuf> {
        Reader::identity(self, path)
    }

    fn text(&mut self, written: &Path) -> io::Result<impl AsRef<str>> {
        Reader::text(self, written)
    }
}
