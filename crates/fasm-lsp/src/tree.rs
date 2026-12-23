use crate::files::Source;
use fasm::language::LoadedProgram;
use fasm::{Design, FileId};
use fasm_device::{DesignError, Device, Diagnostic, diagnose, evaluate};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The text of a file after the parser.
#[derive(Debug)]
pub(crate) enum Syntax {
    /// Version 1 or plain FASM.
    Lines(Design),
    Program(LoadedProgram),
}

/// A file that was read, with the texts of the files that it imports.
#[derive(Debug)]
pub(crate) struct Tree {
    syntax: Syntax,
    /// Each file by its [`FileId`], with the path that the file has in a fault.
    sources: Vec<(PathBuf, Source)>,
}

impl Tree {
    /// `sources` has each file by the path that the program writes.
    pub(crate) fn new(syntax: Syntax, main: &Path, mut sources: HashMap<PathBuf, Source>) -> Self {
        let paths = match &syntax {
            Syntax::Lines(_) => vec![main.to_owned()],
            Syntax::Program(program) => {
                let paths = program.files().iter().map(|file| file.path.clone());
                paths
                    .map(|path| path.expect("a file that was read has a path"))
                    .collect()
            }
        };
        let read = |path: PathBuf| {
            let source = sources.remove(&path);
            (path, source.expect("the text of each file was read"))
        };
        let sources = paths.into_iter().map(read).collect();
        Self { syntax, sources }
    }

    /// The program, if the file is of version 2.
    pub(crate) fn program(&self) -> Option<&LoadedProgram> {
        match &self.syntax {
            Syntax::Lines(_) => None,
            Syntax::Program(program) => Some(program),
        }
    }

    pub(crate) fn sources(&self) -> impl Iterator<Item = &Source> {
        self.sources.iter().map(|(_, source)| source)
    }

    /// The file that a fault calls `written`, or the main file.
    pub(crate) fn source(&self, written: Option<&Path>) -> &Source {
        let place = written.map_or(Some(0), |written| {
            self.sources.iter().position(|(path, _)| path == written)
        });
        &self.sources[place.expect("a fault is in a file of the design")].1
    }

    pub(crate) fn file(&self, file: FileId) -> &Source {
        &self.sources[file.0 as usize].1
    }

    pub(crate) fn diagnose(&self, device: &Device) -> Vec<Diagnostic> {
        match &self.syntax {
            Syntax::Lines(design) => diagnose(design, device),
            Syntax::Program(program) => match evaluate(program, device) {
                Ok(design) => diagnose(&design, device),
                Err(DesignError { diagnostics }) => diagnostics,
            },
        }
    }
}
