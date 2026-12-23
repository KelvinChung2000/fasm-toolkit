use crate::design::{Design, FileId};
use crate::design_parser::parse_design;
use crate::error::ParseError;
use crate::files::{Files, LoadError, LoadFault, with_line_feeds};
use crate::language::{LoadedProgram, load_imports, parse_program};
use crate::parser::is_program;
use std::path::{Path, PathBuf};
use std::{fs, io};

/// What a FASM or FASM++ file has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Lines of FASM, or a design of version 1.
    Design(Design),
    /// A program of version 2, with the files that it imports. It needs a device to be a design.
    Program(LoadedProgram),
}

/// `text`, which is FASM or FASM++, in the form that this crate writes.
pub fn format(text: &str) -> Result<String, ParseError> {
    match is_program(text) {
        true => Ok(parse_program(text, FileId::MAIN)?.to_string()),
        false => Ok(parse_design(text)?.to_string()),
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
        let design = parse_design(text.as_ref());
        return design
            .map(Source::Design)
            .map_err(|error| failed(error.into()));
    }
    let program = parse_program(text.as_ref(), FileId::MAIN);
    let program = program.map_err(|error| failed(error.into()))?;
    drop(text);
    load_imports(path, program, files).map(Source::Program)
}
