use crate::design::{Design, FileId, Item};
use crate::error::ParseError;
use crate::files::{Files, LoadError, LoadFault, with_line_feeds};
use crate::language::{LoadedProgram, load_imports, parse_program};
use crate::parser::{is_program, parse, parse_lines};
use std::path::{Path, PathBuf};
use std::{fs, io};

/// What a FASM or FASM++ file has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Lines of FASM, which are a design without a header.
    Fasm(Design),
    /// A program, with the files that it imports. It needs a device to be a design.
    Program(LoadedProgram),
}

/// `text`, which is FASM or FASM++, in the form that this crate writes.
pub fn format(text: &str) -> Result<String, ParseError> {
    match is_program(text) {
        true => Ok(parse_program(text, FileId::MAIN)?.to_string()),
        false => Ok(parse(text)?
            .iter()
            .map(|line| format!("{line}\n"))
            .collect()),
    }
}

/// The files on the disk.
struct Disk;

impl Files for Disk {
    fn identity(&mut self, path: &Path) -> io::Result<PathBuf> {
        path.canonicalize()
    }

    fn text(&mut self, path: &Path) -> io::Result<impl AsRef<str>> {
        fs::read_to_string(path).map(with_line_feeds)
    }
}

/// Reads the file at `path` and, for a program, each file that it imports. The path of an
/// `import` is relative to the file that has it.
pub fn load_source(path: &Path) -> Result<Source, LoadError> {
    load_source_from(path, Disk)
}

/// Does the same as [`load_source`] with the files that `files` has, such as those open in an
/// editor. Takes the text of the main file only once, as a pipe needs.
pub fn load_source_from(path: &Path, mut files: impl Files) -> Result<Source, LoadError> {
    let failed = |fault: LoadFault| LoadError {
        file: path.to_owned(),
        fault,
        imported_by: None,
    };
    let text = files.text(path).map_err(|error| failed(error.into()))?;
    if !is_program(text.as_ref()) {
        let lines = parse_lines(text.as_ref()).map_err(|error| failed(error.into()))?;
        return Ok(Source::Fasm(Design {
            items: lines.into_iter().map(Item::Line).collect(),
            ..Design::default()
        }));
    }
    let program = parse_program(text.as_ref(), FileId::MAIN);
    let program = program.map_err(|error| failed(error.into()))?;
    drop(text);
    load_imports(path, program, files).map(Source::Program)
}
