use crate::design::{
    Design, FileId, Header, Import, Imported, Item, Net, NetStatementKind, Pin, RouteEnd,
    RouteStart, Step, Version,
};
use crate::design_parser::parse_file;
use crate::error::ParseError;
use std::collections::HashSet;
use std::fmt::{self, Display, Formatter};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::{fs, io};
use thiserror::Error;

/// Where [`load_design_from`] gets its files.
pub trait Files {
    /// The path that is the same for every name of one file.
    fn identity(&mut self, path: &Path) -> io::Result<PathBuf>;

    /// The text of the file at `path`, whose only line end is `\n`.
    fn text(&mut self, path: &Path) -> io::Result<impl AsRef<str>>;
}

/// The files on the disk.
#[derive(Debug, Clone, Copy, Default)]
pub struct Disk;

impl Files for Disk {
    fn identity(&mut self, path: &Path) -> io::Result<PathBuf> {
        path.canonicalize()
    }

    fn text(&mut self, path: &Path) -> io::Result<impl AsRef<str>> {
        fs::read_to_string(path).map(with_line_feeds)
    }
}

/// `text` with a `\n` for each `\r\n` and each `\r`.
pub fn with_line_feeds(text: String) -> String {
    if !text.contains('\r') {
        return text;
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Why [`load_design`] cannot take a file.
#[derive(Debug, Error)]
pub enum LoadFault {
    #[error("the file cannot be read: {0}")]
    Read(#[from] io::Error),
    #[error(transparent)]
    Parse(#[from] ParseError),
    #[error("the file imports itself, as {}. Remove one of these `import` lines", chained(.0))]
    Cycle(Vec<PathBuf>),
    #[error(
        "an imported file needs version {}, but this one has version {version}. Give it a header \
         with that version",
        Version::V2
    )]
    ImportedVersion { version: Version },
}

/// The file that [`load_design`] cannot take, and the `import` that names it unless it is the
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

/// A path as the design writes it. `identity` is the one without links, which a pipe does not
/// have.
struct File {
    path: PathBuf,
    identity: Option<PathBuf>,
    header: Option<Header>,
}

struct Loader<F> {
    source: F,
    /// Each file by its [`FileId`]. One that is imported twice is there once.
    files: Vec<File>,
    /// The file that is read now and those that lead to it.
    open: Vec<FileId>,
    /// The imported files that are read, each with the prefix of its names.
    read: HashSet<(FileId, String)>,
}

impl<F: Files> Loader<F> {
    /// The design in the file at `path`, whose `import` statements are not read. It has no
    /// items if they are already there with the same `prefix`.
    fn parse(
        &mut self,
        path: &Path,
        prefix: &str,
        is_imported: bool,
    ) -> Result<(FileId, Design), LoadFault> {
        let identity = match self.source.identity(path) {
            Ok(identity) => Some(identity),
            Err(error) if is_imported => return Err(error.into()),
            Err(_) => None,
        };
        let known = (self.files.iter())
            .position(|known| known.identity.is_some() && known.identity == identity);
        let place = known.unwrap_or(self.files.len());
        let file = FileId(u32::try_from(place).expect("fewer files than `u32::MAX`"));
        if let Some(first) = self.open.iter().position(|open| *open == file) {
            let open = self.open[first..].iter();
            let open = open.map(|open| self.files[open.0 as usize].path.clone());
            return Err(LoadFault::Cycle(open.chain([path.to_owned()]).collect()));
        }
        if !self.read.insert((file, prefix.to_owned())) {
            let header = self.files[place].header.clone();
            let items = Design::default();
            return Ok((file, Design { header, ..items }));
        }
        let design = parse_file(self.source.text(path)?.as_ref(), file)?;
        let version = design.version();
        if is_imported && version != Version::V2 {
            return Err(LoadFault::ImportedVersion { version });
        }
        if known.is_none() {
            self.files.push(File {
                path: path.to_owned(),
                identity,
                header: design.header.clone(),
            });
        }
        Ok((file, design))
    }

    /// The design in the file at `path`, whose `import` statements hold what they add. Its
    /// names get `prefix` later.
    fn read(
        &mut self,
        path: &Path,
        prefix: &str,
        imported_by: Option<Box<ImportPlace>>,
    ) -> Result<(FileId, Design), LoadError> {
        let parsed = self.parse(path, prefix, imported_by.is_some());
        let (file, mut design) = parsed.map_err(|fault| LoadError {
            file: path.to_owned(),
            fault,
            imported_by,
        })?;
        self.open.push(file);
        for item in &mut design.items {
            if let Item::Import(import) = item {
                import.imported = Some(self.import(import, path, prefix)?.into());
            }
        }
        self.open.pop();
        Ok((file, design))
    }

    fn import(&mut self, import: &Import, from: &Path, outer: &str) -> Result<Imported, LoadError> {
        let folder = from.parent().expect("a file is in a folder");
        let span = (import.span.as_ref()).expect("a parsed statement has a span");
        let place = ImportPlace {
            file: from.to_owned(),
            line: span.line,
            bytes: (span.bytes.clone()).expect("a parsed statement has its bytes"),
        };
        let prefix = match &import.prefix {
            Some(prefix) => format!("{outer}{prefix}/"),
            None => outer.to_owned(),
        };
        let path = folder.join(&import.path);
        let (file, design) = self.read(&path, &prefix, Some(place.into()))?;
        let mut items = design.items;
        if !prefix.is_empty() {
            for item in &mut items {
                add_prefix(item, &prefix);
            }
        }
        Ok(Imported {
            header: design.header.expect("a version 2 file has a header"),
            items,
            file,
            prefix,
        })
    }
}

/// Puts `prefix` before every name that `item` gives to an instance, a net or a macro, and
/// before the names of the instances that it uses. The names in a macro belong to the macro.
fn add_prefix(item: &mut Item, prefix: &str) {
    let add = |name: &mut String| name.insert_str(0, prefix);
    match item {
        Item::Line(_) | Item::Reserve(_) | Item::Import(_) => {}
        Item::Instance(instance) => add(&mut instance.name),
        Item::Net(net) => {
            add(&mut net.name);
            pins_of(net).for_each(|pin| add(&mut pin.instance));
        }
        Item::Chain(chain) => add(&mut chain.array),
        Item::Macro(source) => add(&mut source.name),
    }
}

fn pins_of(net: &mut Net) -> impl Iterator<Item = &mut Pin> {
    let kinds = (net.statements.iter_mut()).filter_map(|statement| statement.kind.as_mut());
    kinds.flat_map(|kind| match kind {
        NetStatementKind::Pip(_) => Vec::new(),
        NetStatementKind::Outpin(pin) | NetStatementKind::Inpin(pin) => vec![pin],
        NetStatementKind::Route(route) => {
            let start = match &mut route.start {
                RouteStart::Pin(pin) => Some(pin),
                RouteStart::Wire(_) | RouteStart::Constant(_) => None,
            };
            let hops = (route.hops.iter_mut()).flat_map(|hop| match &mut hop.step {
                Step::Pin(pin) => vec![pin],
                Step::Ends(ends) => ends.iter_mut().map(RouteEnd::pin_mut).collect(),
                Step::Wire { .. } | Step::Through { .. } => Vec::new(),
            });
            start.into_iter().chain(hops).collect()
        }
    })
}

/// Reads a FASM++ file and each file that it imports, whose items are in the `import`. The
/// path of an `import` is relative to the file that has it.
///
/// `import PATH as cpu` puts `cpu/` before the names of instances, nets, macros and copies
/// of that file. Names inside a macro stay. A file that is imported again with the same prefix
/// adds nothing.
pub fn load_design(path: &Path) -> Result<Design, LoadError> {
    load_design_from(path, Disk)
}

/// Does the work of [`load_design`] on the files of `source`, such as those open in an editor.
pub fn load_design_from(path: &Path, source: impl Files) -> Result<Design, LoadError> {
    let mut loader = Loader {
        source,
        files: Vec::new(),
        open: Vec::new(),
        read: HashSet::new(),
    };
    let (_, design) = loader.read(path, "", None)?;
    Ok(Design {
        files: loader.files.into_iter().map(|file| file.path).collect(),
        ..design
    })
}
