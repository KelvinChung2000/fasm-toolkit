use super::parser::parse_program;
use super::tree::{Item, Program};
use crate::design::FileId;
use crate::files::{Files, ImportPlace, LoadError, LoadFault};
use std::path::{Path, PathBuf};

/// A program and every file that it imports, each once and by its [`FileId`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedProgram {
    files: Vec<LoadedFile>,
}

/// A file of a program. `imports` has the file of each `import` in its text, or `None` for one
/// that is not read. `path` is `None` for a text without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedFile {
    pub path: Option<PathBuf>,
    pub program: Program,
    pub imports: Vec<Option<FileId>>,
}

impl LoadedProgram {
    /// The main file.
    pub fn main(&self) -> &Program {
        &self.files[0].program
    }

    /// The files in the order of their IDs, with the main file first.
    pub fn files(&self) -> &[LoadedFile] {
        &self.files
    }
}

/// A program of one text, whose imports are not read.
impl From<Program> for LoadedProgram {
    fn from(program: Program) -> Self {
        let imports = vec![None; program.imports.len()];
        let file = LoadedFile {
            path: None,
            program,
            imports,
        };
        Self { files: vec![file] }
    }
}

struct OpenFile {
    path: PathBuf,
    /// The path without links, which a pipe does not have.
    identity: Option<PathBuf>,
    program: Option<Program>,
    imports: Vec<Option<FileId>>,
}

struct Loader<F> {
    source: F,
    /// Each file by its [`FileId`]. One that is still open has no program.
    files: Vec<OpenFile>,
}

impl<F: Files> Loader<F> {
    /// Reads the file that an `import` names, unless it is already read.
    fn import(&mut self, path: PathBuf, place: ImportPlace) -> Result<FileId, LoadError> {
        let failed = |fault| LoadError {
            file: path.clone(),
            fault,
            imported_by: Some(place.clone().into()),
        };
        let identity = self.source.identity(&path);
        let identity = identity.map_err(|error| failed(error.into()))?;
        let is_known = |file: &OpenFile| file.identity.as_ref() == Some(&identity);
        if let Some(known) = self.files.iter().position(is_known) {
            if self.files[known].program.is_some() {
                return Ok(file_id(known));
            }
            let open = self.files[known..]
                .iter()
                .filter(|file| file.program.is_none());
            let open = open.map(|file| file.path.clone()).chain([path.clone()]);
            return Err(failed(LoadFault::Cycle(open.collect())));
        }
        let program = self.parse(&path, file_id(self.files.len()));
        let program = program.map_err(failed)?;
        self.add(path, Some(identity), program)
    }

    /// Adds a file and reads each file that it imports.
    fn add(
        &mut self,
        path: PathBuf,
        identity: Option<PathBuf>,
        program: Program,
    ) -> Result<FileId, LoadError> {
        let place = self.files.len();
        self.files.push(OpenFile {
            path: path.clone(),
            identity,
            program: None,
            imports: Vec::new(),
        });
        for Item { value, range, .. } in &program.imports {
            let folder = path.parent().expect("a file is in a folder");
            let by = ImportPlace {
                file: path.clone(),
                line: range.line,
                bytes: range.start..range.end,
            };
            let imported = self.import(folder.join(&*value.path.value), by)?;
            self.files[place].imports.push(Some(imported));
        }
        self.files[place].program = Some(program);
        Ok(file_id(place))
    }

    fn parse(&mut self, path: &Path, file: FileId) -> Result<Program, LoadFault> {
        let text = self.source.text(path)?;
        Ok(parse_program(text.as_ref(), file)?)
    }
}

fn file_id(place: usize) -> FileId {
    FileId(u32::try_from(place).expect("fewer files than `u32::MAX`"))
}

/// Reads each file that `main` imports, where `path` is the file of `main`. The path of an
/// `import` is relative to the file that has it.
pub(crate) fn load_imports(
    path: &Path,
    main: Program,
    mut source: impl Files,
) -> Result<LoadedProgram, LoadError> {
    let identity = source.identity(path).ok();
    let mut loader = Loader {
        source,
        files: Vec::new(),
    };
    loader.add(path.to_owned(), identity, main)?;
    let files = loader.files.into_iter().map(|file| LoadedFile {
        path: Some(file.path),
        program: file.program.expect("every file is read to its end"),
        imports: file.imports,
    });
    Ok(LoadedProgram {
        files: files.collect(),
    })
}
