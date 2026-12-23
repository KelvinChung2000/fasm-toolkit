use crate::design::Design;
use crate::design_loader::{Disk, Files, LoadError, LoadFault};
use crate::design_parser::parse_design;
use crate::error::ParseError;
use crate::language::{LoadedProgram, load_program_from, parse_program};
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

/// Whether the first line of `text` is the header of FASM++ version 2.
pub fn is_program(text: &str) -> bool {
    let Some(rest) = text
        .trim_start_matches([' ', '\t'])
        .strip_prefix("fasmpp")
        .filter(|rest| rest.starts_with([' ', '\t']))
    else {
        return false;
    };
    let version = rest.trim_start_matches([' ', '\t']);
    let end = version.find(|digit: char| !digit.is_ascii_digit());
    version[..end.unwrap_or(version.len())].trim_start_matches('0') == "2"
}

/// `text`, which is FASM or FASM++, in the form that this crate writes.
pub fn format(text: &str) -> Result<String, ParseError> {
    match is_program(text) {
        true => Ok(parse_program(text, crate::FileId::MAIN)?.to_string()),
        false => Ok(parse_design(text)?.to_string()),
    }
}

/// The files on the disk, where the text of the main file is known. A pipe gives it only once.
struct AfterMain {
    main: Option<String>,
}

impl Files for AfterMain {
    fn identity(&mut self, path: &Path) -> io::Result<PathBuf> {
        Disk.identity(path)
    }

    fn text(&mut self, path: &Path) -> io::Result<impl AsRef<str>> {
        match self.main.take() {
            Some(main) => Ok(main),
            None => fs::read_to_string(path).map(crate::with_line_feeds),
        }
    }
}

/// Reads the file at `path` and, for a program, each file that it imports.
pub fn load_source(path: &Path) -> Result<Source, LoadError> {
    let failed = |fault: LoadFault| LoadError {
        file: path.to_owned(),
        fault,
        imported_by: None,
    };
    let text = fs::read_to_string(path).map_err(|error| failed(error.into()))?;
    let text = crate::with_line_feeds(text);
    if is_program(&text) {
        let files = AfterMain { main: Some(text) };
        return load_program_from(path, files).map(Source::Program);
    }
    let design = parse_design(&text).map_err(|error| failed(error.into()))?;
    Ok(Source::Design(design))
}
