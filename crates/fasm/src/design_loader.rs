use crate::design::{
    CopyRef, Design, FileId, Include, Included, Item, MacroItem, Net, NetStatementKind, PortRef,
    RouteStart, Step, Version,
};
use crate::design_parser::parse_file;
use crate::error::ParseError;
use std::collections::HashSet;
use std::fmt::{self, Display, Formatter};
use std::path::{Path, PathBuf};
use std::{fs, io};
use thiserror::Error;

/// Why [`load_design`] cannot take a file.
#[derive(Debug, Error)]
pub enum LoadFault {
    #[error("the file cannot be read: {0}")]
    Read(#[from] io::Error),
    #[error(transparent)]
    Parse(#[from] ParseError),
    #[error("the file includes itself, as {}. Remove one of these `include` lines", chained(.0))]
    Cycle(Vec<PathBuf>),
    #[error(
        "an included file needs version {}, but this one has version {version}. Give it a header \
         with that version",
        Version::V2
    )]
    IncludedVersion { version: Version },
}

/// The file that [`load_design`] cannot take, and the `include` that names it unless it is the
/// main file.
#[derive(Debug, Error)]
pub struct LoadError {
    pub file: PathBuf,
    pub fault: LoadFault,
    pub included_by: Option<Box<IncludePlace>>,
}

/// The file and the line of an `include`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludePlace {
    pub file: PathBuf,
    pub line: u32,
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
        match &self.included_by {
            Some(place) => {
                let IncludePlace { file, line } = &**place;
                write!(f, ". {} includes it on line {line}", file.display())
            }
            None => Ok(()),
        }
    }
}

/// Text with the line ends that a file opened as text has in Python.
fn read_text(path: &Path) -> io::Result<String> {
    let text = fs::read_to_string(path)?;
    if !text.contains('\r') {
        return Ok(text);
    }
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// A path as the design writes it. `identity` is the one without links, which a pipe does not
/// have.
struct File {
    path: PathBuf,
    identity: Option<PathBuf>,
}

#[derive(Default)]
struct Loader {
    /// Each file by its [`FileId`]. One that is included twice is there once.
    files: Vec<File>,
    /// The file that is read now and those that lead to it.
    open: Vec<FileId>,
    /// The included files that are read, each with the prefix of its names.
    read: HashSet<(FileId, String)>,
    included: Vec<Included>,
}

impl Loader {
    /// The design in the file at `path`, with its `include` statements. `None` if the items of
    /// the file are already there with the same `prefix`.
    fn parse(
        &mut self,
        path: &Path,
        prefix: &str,
        is_included: bool,
    ) -> Result<Option<(FileId, Design)>, LoadFault> {
        let identity = match path.canonicalize() {
            Ok(identity) => Some(identity),
            Err(error) if is_included => return Err(error.into()),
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
            return Ok(None);
        }
        let design = parse_file(&read_text(path)?, file)?;
        let version = design.version();
        if is_included && version != Version::V2 {
            return Err(LoadFault::IncludedVersion { version });
        }
        if known.is_none() {
            let path = path.to_owned();
            self.files.push(File { path, identity });
            if is_included && let Some(header) = design.header.clone() {
                self.included.push(Included { header, file });
            }
        }
        Ok(Some((file, design)))
    }

    /// The design in the file at `path`, with the items of every file that it includes. Its
    /// names get `prefix` later.
    fn read(
        &mut self,
        path: &Path,
        prefix: &str,
        included_by: Option<Box<IncludePlace>>,
    ) -> Result<Design, LoadError> {
        let parsed = self.parse(path, prefix, included_by.is_some());
        let parsed = parsed.map_err(|fault| LoadError {
            file: path.to_owned(),
            fault,
            included_by,
        })?;
        let Some((file, mut design)) = parsed else {
            return Ok(Design::default());
        };
        if !(design.items.iter()).any(|item| matches!(item, Item::Include(_))) {
            return Ok(design);
        }
        self.open.push(file);
        for item in std::mem::take(&mut design.items) {
            match item {
                Item::Include(include) => {
                    design.items.extend(self.include(&include, path, prefix)?);
                }
                item => design.items.push(item),
            }
        }
        self.open.pop();
        Ok(design)
    }

    fn include(
        &mut self,
        include: &Include,
        from: &Path,
        outer: &str,
    ) -> Result<Vec<Item>, LoadError> {
        let folder = from.parent().expect("a file is in a folder");
        let span = (include.span.as_ref()).expect("a parsed statement has a span");
        let place = IncludePlace {
            file: from.to_owned(),
            line: span.line,
        };
        let prefix = (include.prefix.as_ref()).map_or_else(String::new, |name| format!("{name}/"));
        let full = format!("{outer}{prefix}");
        let included = self.read(&folder.join(&include.path), &full, Some(place.into()))?;
        let mut items = included.items;
        if !prefix.is_empty() {
            let mut add_prefix = |name: &mut String| name.insert_str(0, &prefix);
            for item in &mut items {
                each_name(item, &mut add_prefix);
            }
        }
        Ok(items)
    }
}

/// Gives every name of an instance, a net, a macro or a copy at the top level to `rename`,
/// where `item` defines it and where it uses it. The names in a macro belong to the macro.
fn each_name(item: &mut Item, rename: &mut impl FnMut(&mut String)) {
    match item {
        Item::Line(_) | Item::Include(_) | Item::Reserve(_) => {}
        Item::Instance(instance) => rename(&mut instance.name),
        Item::Net(net) => each_name_of_net(net, rename),
        Item::Place(place) => {
            rename(&mut place.macro_name);
            rename(&mut place.name);
        }
        Item::Chain(chain) => rename(&mut chain.array),
        Item::Macro(source) => {
            rename(&mut source.name);
            for item in &mut source.items {
                if let MacroItem::Place(place) = item {
                    rename(&mut place.macro_name);
                }
            }
        }
    }
}

fn copy_name(port: &mut PortRef) -> &mut String {
    match &mut port.placement {
        CopyRef::One(copy) | CopyRef::All(copy) => copy,
    }
}

fn each_name_of_net(net: &mut Net, rename: &mut impl FnMut(&mut String)) {
    rename(&mut net.name);
    for kind in (net.statements.iter_mut()).filter_map(|statement| statement.kind.as_mut()) {
        let route = match kind {
            NetStatementKind::Pip(_) => continue,
            NetStatementKind::Outpin(pin) | NetStatementKind::Inpin(pin) => {
                rename(&mut pin.instance);
                continue;
            }
            NetStatementKind::Route(route) => route,
        };
        match &mut route.start {
            RouteStart::Pin(pin) => rename(&mut pin.instance),
            RouteStart::Port(port) => rename(copy_name(port)),
            RouteStart::Wire(_) | RouteStart::Constant(_) => {}
        }
        for hop in &mut route.hops {
            match &mut hop.step {
                Step::Pin(pin) => rename(&mut pin.instance),
                Step::Port(port) => rename(copy_name(port)),
                Step::Wire { .. } | Step::Through { .. } => {}
            }
        }
    }
}

/// Reads a FASM++ file and puts the items of each file that it includes in the place of the
/// `include`. The path of an `include` is relative to the file that has it.
///
/// `include PATH as "cpu"` puts `cpu/` before the names of instances, nets, macros and copies
/// of that file. Names inside a macro stay. A file that is included again with the same prefix
/// adds nothing.
pub fn load_design(path: &Path) -> Result<Design, LoadError> {
    let mut loader = Loader::default();
    let design = loader.read(path, "", None)?;
    Ok(Design {
        files: loader.files.into_iter().map(|file| file.path).collect(),
        included: loader.included,
        ..design
    })
}
