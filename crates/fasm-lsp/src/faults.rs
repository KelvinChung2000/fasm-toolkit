use crate::files::{Documents, Reader, Source, uri};
use crate::text::{Encoding, Text};
use crate::tree::Tree;
use fasm::{LoadError, LoadFault, ParseError};
use fasm_device::{Location, Via};
use ls_types::{Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, NumberOrString};
use std::ops::Range;
use std::path::PathBuf;

/// The most calls that a diagnostic names. A deep recursion has many more.
const MOST_CALLS: usize = 16;

/// A diagnostic and the path of its file without links.
pub(crate) type Found = (PathBuf, Diagnostic);

/// What the editor needs to find a place.
#[derive(Clone, Copy)]
pub(crate) struct Client<'a> {
    pub(crate) open: &'a Documents,
    pub(crate) encoding: Encoding,
}

fn severity(code: &str) -> DiagnosticSeverity {
    match code {
        "open-gap" => DiagnosticSeverity::INFORMATION,
        _ => DiagnosticSeverity::ERROR,
    }
}

/// The line at `index`, without the spaces around its text.
fn written_line(text: &Text, index: usize) -> Range<usize> {
    let line = text.line(index);
    let written = &text.as_ref()[line.clone()];
    let start = line.end - written.trim_start().len();
    start..(line.start + written.trim_end().len()).max(start)
}

/// The part of `bytes` on its first line. A fault of a block belongs to the line that opens it.
fn first_line(text: &Text, bytes: &Range<usize>) -> Range<usize> {
    let line = text.line(text.line_of(bytes.start));
    bytes.start..bytes.end.min(line.end)
}

fn place(text: &Text, line: Option<u32>, bytes: Option<&Range<u32>>) -> Range<usize> {
    match (bytes, line) {
        (Some(bytes), _) => first_line(text, &(bytes.start as usize..bytes.end as usize)),
        (None, Some(line)) => written_line(text, line as usize - 1),
        (None, None) => written_line(text, 0),
    }
}

impl Client<'_> {
    fn diagnostic(
        self,
        text: &Text,
        bytes: &Range<usize>,
        code: &str,
        message: String,
    ) -> Diagnostic {
        Diagnostic {
            range: text.range(bytes, self.encoding),
            severity: Some(severity(code)),
            code: Some(NumberOrString::String(code.to_owned())),
            source: Some("fasm-toolkit".to_owned()),
            message,
            ..Diagnostic::default()
        }
    }

    fn call(self, tree: &Tree, via: &Via) -> DiagnosticRelatedInformation {
        let Source { path, text } = tree.source(via.file.as_deref());
        let bytes = place(text, via.line, None);
        DiagnosticRelatedInformation {
            location: ls_types::Location::new(
                uri(path, self.open),
                text.range(&bytes, self.encoding),
            ),
            message: format!("this call, `{}`, has the fault", via.copy),
        }
    }

    pub(crate) fn design_fault(self, tree: &Tree, found: &fasm_device::Diagnostic) -> Found {
        let nowhere = Location {
            file: None,
            line: None,
            bytes: None,
            via: Vec::new(),
        };
        let location = found.location.as_ref().unwrap_or(&nowhere);
        let Source { path, text } = tree.source(location.file.as_deref());
        let bytes = place(text, location.line, location.bytes.as_ref());
        let calls = location.via.iter().take(MOST_CALLS);
        let calls: Vec<_> = calls.map(|via| self.call(tree, via)).collect();
        let diagnostic = Diagnostic {
            related_information: (!calls.is_empty()).then_some(calls),
            ..self.diagnostic(text, &bytes, found.fault.code(), found.to_string())
        };
        (path.clone(), diagnostic)
    }

    pub(crate) fn load_fault(self, reader: &Reader<'_>, error: &LoadError) -> Found {
        let (file, bytes, code) = match (&error.fault, &error.imported_by) {
            (LoadFault::Read(_) | LoadFault::Cycle(_), Some(import)) => {
                (&import.file, Some(&import.bytes), "load")
            }
            (LoadFault::Parse(ParseError::Syntax { .. }), _) => (&error.file, None, "syntax"),
            (LoadFault::Parse(ParseError::Invalid { .. }), _) => {
                (&error.file, None, "invalid-text")
            }
            (LoadFault::ImportedVersion { .. } | LoadFault::Read(_) | LoadFault::Cycle(_), _) => {
                (&error.file, None, "load")
            }
        };
        let Source { path, text } = &reader.sources[file];
        let bytes = match &error.fault {
            LoadFault::Parse(ParseError::Syntax { line, column, .. }) => {
                let line = text.line(line - 1);
                let before = text.as_ref()[line.clone()].chars().take(column - 1);
                line.start + before.map(char::len_utf8).sum::<usize>()..line.end
            }
            LoadFault::Parse(ParseError::Invalid { line, .. }) => written_line(text, line - 1),
            _ => place(text, None, bytes),
        };
        let message = error.fault.to_string();
        (path.clone(), self.diagnostic(text, &bytes, code, message))
    }
}
