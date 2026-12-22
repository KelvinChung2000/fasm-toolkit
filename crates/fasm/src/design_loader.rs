use crate::design::{
    CopyRef, Design, FileId, Header, Include, Included, Item, MacroItem, Net, NetStatementKind,
    PortRef, RouteStart, Step, Version,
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

/// The file, the line and the bytes of an `include`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludePlace {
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
        match &self.included_by {
            Some(place) => {
                let IncludePlace { file, line, .. } = &**place;
                write!(f, ". {} includes it on line {line}", file.display())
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
    /// Each file by its [`FileId`]. One that is included twice is there once.
    files: Vec<File>,
    /// The file that is read now and those that lead to it.
    open: Vec<FileId>,
    /// The included files that are read, each with the prefix of its names.
    read: HashSet<(FileId, String)>,
}

impl<F: Files> Loader<F> {
    /// The design in the file at `path`, whose `include` statements are not read. It has no
    /// items if they are already there with the same `prefix`.
    fn parse(
        &mut self,
        path: &Path,
        prefix: &str,
        is_included: bool,
    ) -> Result<(FileId, Design), LoadFault> {
        let identity = match self.source.identity(path) {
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
            let header = self.files[place].header.clone();
            let items = Design::default();
            return Ok((file, Design { header, ..items }));
        }
        let design = parse_file(self.source.text(path)?.as_ref(), file)?;
        let version = design.version();
        if is_included && version != Version::V2 {
            return Err(LoadFault::IncludedVersion { version });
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

    /// The design in the file at `path`, whose `include` statements hold what they add. Its
    /// names get `prefix` later.
    fn read(
        &mut self,
        path: &Path,
        prefix: &str,
        included_by: Option<Box<IncludePlace>>,
    ) -> Result<(FileId, Design), LoadError> {
        let parsed = self.parse(path, prefix, included_by.is_some());
        let (file, mut design) = parsed.map_err(|fault| LoadError {
            file: path.to_owned(),
            fault,
            included_by,
        })?;
        self.open.push(file);
        for item in &mut design.items {
            if let Item::Include(include) = item {
                include.included = Some(self.include(include, path, prefix)?.into());
            }
        }
        self.open.pop();
        Ok((file, design))
    }

    fn include(
        &mut self,
        include: &Include,
        from: &Path,
        outer: &str,
    ) -> Result<Included, LoadError> {
        let folder = from.parent().expect("a file is in a folder");
        let span = (include.span.as_ref()).expect("a parsed statement has a span");
        let place = IncludePlace {
            file: from.to_owned(),
            line: span.line,
            bytes: (span.bytes.clone()).expect("a parsed statement has its bytes"),
        };
        let prefix = (include.prefix.as_ref()).map_or_else(String::new, |name| format!("{name}/"));
        let full = format!("{outer}{prefix}");
        let path = folder.join(&include.path);
        let (
            file,
            Design {
                header, mut items, ..
            },
        ) = self.read(&path, &full, Some(place.into()))?;
        if !prefix.is_empty() {
            let mut add_prefix = |name: &mut String| name.insert_str(0, &prefix);
            for item in &mut items {
                each_name(item, &mut add_prefix);
            }
        }
        Ok(Included {
            header: header.expect("a version 2 file has a header"),
            items,
            file,
        })
    }
}

/// Gives every name of an instance, a net, a macro or a copy at the top level to `rename`,
/// where `item` defines it and where it uses it. The names in a macro belong to the macro.
fn each_name(item: &mut Item, rename: &mut impl FnMut(&mut String)) {
    match item {
        Item::Line(_) | Item::Reserve(_) => {}
        Item::Include(include) => {
            let items = (include.included.iter_mut()).flat_map(|file| &mut file.items);
            items.for_each(|item| each_name(item, rename));
        }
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

/// Reads a FASM++ file and each file that it includes, whose items are in the `include`. The
/// path of an `include` is relative to the file that has it.
///
/// `include PATH as "cpu"` puts `cpu/` before the names of instances, nets, macros and copies
/// of that file. Names inside a macro stay. A file that is included again with the same prefix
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
