use crate::design::{Design, FileId, Item, LineStatement, Span};
use crate::files::{Files, LoadError, LoadFault, with_line_feeds};
use crate::language::{LoadedProgram, load_imports, parse_program};
use fasm::{NumberedLine, ParseError, ValidationError, numbered_lines, parse};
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

/// Whether `text` is FASM++ and not FASM. The first line that is not blank or a comment tells it:
/// `design` and a name start a program, but `design` alone is a feature.
pub fn is_program(text: &str) -> bool {
    const SPACES: [char; 2] = [' ', '\t'];
    let first = (text.lines())
        .map(|line| line.trim_start_matches(SPACES))
        .find(|line| !line.is_empty() && !line.starts_with('#'));
    let Some(after) = first.and_then(|line| line.strip_prefix("design")) else {
        return false;
    };
    let name = after.trim_start_matches(SPACES);
    let starts_name = |c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '`');
    name.len() < after.len() && name.starts_with(starts_name)
}

/// Fails if a place in `text` does not fit in a [`Span`](crate::Span).
pub(crate) fn check_length(text: &str) -> Result<(), ParseError> {
    if u32::try_from(text.len()).is_err() {
        return Err(ParseError::Invalid {
            line: 1,
            error: ValidationError::TextTooLong { bytes: text.len() },
        });
    }
    Ok(())
}

/// The lines of FASM in `text`, each with its place.
fn parse_lines(text: &str) -> Result<Vec<LineStatement>, ParseError> {
    check_length(text)?;
    let offset = |bytes| u32::try_from(bytes).expect("the text has at most `u32::MAX` bytes");
    let statement = |NumberedLine {
                         line,
                         number,
                         bytes,
                     }| LineStatement {
        line,
        span: Some(Span {
            line: offset(number),
            bytes: Some(offset(bytes.start)..offset(bytes.end)),
            file: FileId::MAIN,
            via: None,
        }),
    };
    numbered_lines(text)
        .map(|found| found.map(statement))
        .collect()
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
