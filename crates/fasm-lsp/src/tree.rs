use crate::files::Source;
use fasm::{
    Chain, CopyRef, Design, FileId, Include, Instance, InstanceStatement, Item, Macro, MacroItem,
    Net, NetStatementKind, Pin, PipName, Placement, PortPlace, PortRef, Reserve, ReserveKind,
    Route, RouteStart, Setting, Span, Step,
};
use std::collections::HashMap;
use std::iter;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// What a word of a statement stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Name<'t> {
    /// A keyword, or a name without more to say about it.
    Plain,
    /// The name that the statement gives to its instance, net, macro, copy or port.
    Own,
    Instance(&'t str),
    Macro(&'t str),
    Copy(&'t str),
    Port {
        copy: &'t str,
        port: String,
    },
    Site(&'t str),
    Setting {
        site: &'t str,
        setting: &'t Setting,
    },
    Pip(&'t PipName),
    Hop {
        route: &'t Route,
        index: usize,
    },
    File(&'t Include),
}

#[derive(Debug, Clone, Copy)]
enum Statement<'t> {
    Instance(&'t Instance),
    Setting(&'t Instance, &'t Setting),
    Net(&'t Net),
    InNet(&'t NetStatementKind),
    Include(&'t Include),
    Macro(&'t Macro),
    Place(&'t Placement),
    Chain(&'t Chain),
    Reserve(&'t Reserve),
}

fn of_pin(pin: &Pin) -> [Name<'_>; 2] {
    [Name::Instance(&pin.instance), Name::Plain]
}

fn of_port(port: &PortRef) -> [Name<'_>; 3] {
    let (CopyRef::One(copy) | CopyRef::All(copy)) = &port.placement;
    let port = port.port.clone();
    [Name::Plain, Name::Copy(copy), Name::Port { copy, port }]
}

fn of_route(route: &Route) -> Vec<Name<'_>> {
    let mut names = vec![Name::Plain];
    match &route.start {
        RouteStart::Pin(pin) => names.extend(of_pin(pin)),
        RouteStart::Wire(_) => names.extend([Name::Plain, Name::Plain]),
        RouteStart::Constant(_) => names.push(Name::Plain),
        RouteStart::Port(port) => names.extend(of_port(port)),
    }
    for (index, hop) in route.hops.iter().enumerate() {
        let hop_name = Name::Hop { route, index };
        match &hop.step {
            Step::Pin(pin) => names.extend([Name::Instance(&pin.instance), hop_name]),
            Step::Wire { tile, .. } => {
                names.extend(tile.is_some().then(|| hop_name.clone()));
                names.push(hop_name);
            }
            Step::Through { site, .. } => names.extend([
                hop_name.clone(),
                Name::Site(site),
                hop_name.clone(),
                hop_name,
            ]),
            Step::Port(port) => names.extend(of_port(port)),
        }
    }
    names
}

impl<'t> Statement<'t> {
    /// What the statement stands for as a whole, whatever its words are.
    fn whole(self) -> Option<Name<'t>> {
        match self {
            Self::Setting(instance, setting) => {
                let site = &instance.site;
                Some(Name::Setting { site, setting })
            }
            Self::InNet(NetStatementKind::Pip(pip)) => Some(Name::Pip(pip)),
            _ => None,
        }
    }

    /// The names in the order of [`fasm::names`], without the last ones that are plain.
    fn names(self) -> Vec<Name<'t>> {
        match self {
            Self::Instance(instance) => vec![
                Name::Plain,
                Name::Own,
                Name::Plain,
                Name::Plain,
                Name::Site(&instance.site),
            ],
            Self::Net(net) => {
                let mut names = vec![Name::Plain, Name::Own];
                names.extend(net.constant.map(|_| Name::Plain));
                if let Some(port) = &net.port {
                    names.extend([Name::Plain, Name::Own, Name::Plain]);
                    if let PortPlace::Pin(pin) = &port.at {
                        names.extend(of_pin(pin));
                    }
                }
                names
            }
            Self::InNet(NetStatementKind::Outpin(pin) | NetStatementKind::Inpin(pin)) => {
                let [instance, name] = of_pin(pin);
                vec![Name::Plain, instance, name]
            }
            Self::InNet(NetStatementKind::Route(route)) => of_route(route),
            Self::Include(include) => vec![Name::Plain, Name::File(include)],
            Self::Macro(source) => vec![
                Name::Plain,
                Name::Own,
                Name::Plain,
                Name::Instance(&source.anchor),
            ],
            Self::Place(place) => {
                let mut names = vec![Name::Plain, Name::Macro(&place.macro_name)];
                names.extend([Name::Plain, Name::Own, Name::Plain]);
                names.extend(place.sites.iter().map(|site| Name::Site(site)));
                names
            }
            Self::Chain(chain) => {
                let copy = chain.array.as_str();
                let mut names = vec![Name::Plain, Name::Copy(copy)];
                names.extend([&chain.from, &chain.to].map(|slice| {
                    let port = slice.ports().next().expect("a slice has a port");
                    Name::Port { copy, port }
                }));
                names
            }
            Self::Setting(..) | Self::InNet(NetStatementKind::Pip(_)) => Vec::new(),
            Self::Reserve(reserve) => match &reserve.kind {
                ReserveKind::Site(site) => vec![Name::Plain, Name::Plain, Name::Site(site)],
                ReserveKind::Wire(_) | ReserveKind::Region { .. } => Vec::new(),
            },
        }
    }
}

fn item_span(item: &Item) -> &Option<Span> {
    match item {
        Item::Line(line) => &line.span,
        Item::Instance(instance) => &instance.span,
        Item::Net(net) => &net.span,
        Item::Include(include) => &include.span,
        Item::Macro(source) => &source.span,
        Item::Place(place) => &place.span,
        Item::Chain(chain) => &chain.span,
        Item::Reserve(reserve) => &reserve.span,
    }
}

fn macro_item_span(item: &MacroItem) -> &Option<Span> {
    match item {
        MacroItem::Instance(instance) => &instance.span,
        MacroItem::Net(net) => &net.span,
        MacroItem::Place(place) => &place.span,
        MacroItem::Chain(chain) => &chain.span,
        MacroItem::Comment(comment) => &comment.span,
    }
}

fn setting_span(statement: &InstanceStatement) -> &Option<Span> {
    match statement {
        InstanceStatement::Line(line) => &line.span,
        InstanceStatement::Setting(setting) => &setting.span,
        InstanceStatement::Lut(lut) => &lut.span,
    }
}

fn bytes(span: &Option<Span>) -> Range<usize> {
    let bytes = span.as_ref().and_then(|span| span.bytes.as_ref());
    let bytes = bytes.expect("a parsed statement has its bytes");
    bytes.start as usize..bytes.end as usize
}

/// The one of `items` that has `byte`, or that ends there. They are in the order of the text.
fn find<T>(items: &[T], span: impl Fn(&T) -> &Option<Span>, byte: usize) -> Option<&T> {
    let after = items.partition_point(|item| bytes(span(item)).start <= byte);
    let item = &items[after.checked_sub(1)?];
    (byte <= bytes(span(item)).end).then_some(item)
}

/// The instances, nets and copies that see each other: those of a macro, or those outside.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Scope<'t> {
    Macro(&'t Macro),
    Outside(&'t Design),
}

impl<'t> Scope<'t> {
    pub(crate) fn instances(self) -> Box<dyn Iterator<Item = &'t Instance> + 't> {
        match self {
            Self::Macro(source) => Box::new(source.items.iter().filter_map(|item| match item {
                MacroItem::Instance(instance) => Some(instance),
                _ => None,
            })),
            Self::Outside(design) => Box::new(design.all_items().filter_map(|item| match item {
                Item::Instance(instance) => Some(instance),
                _ => None,
            })),
        }
    }

    pub(crate) fn instance(self, name: &str) -> Option<&'t Instance> {
        self.instances().find(|instance| instance.name == name)
    }

    /// The `place` of the copy `name`, which is one of an array if it is `NAME[INDEX]`.
    fn place(self, name: &str) -> Option<&'t Placement> {
        let is_named = |place: &&Placement| {
            let index = name.strip_prefix(place.name.as_str());
            index.is_some_and(|index| {
                let number = index
                    .strip_prefix('[')
                    .and_then(|index| index.strip_suffix(']'));
                index.is_empty() || number.is_some_and(|number| number.parse::<u32>().is_ok())
            })
        };
        match self {
            Self::Macro(source) => (source.items.iter())
                .filter_map(|item| match item {
                    MacroItem::Place(place) => Some(place),
                    _ => None,
                })
                .find(is_named),
            Self::Outside(design) => design
                .all_items()
                .filter_map(|item| match item {
                    Item::Place(place) => Some(place),
                    _ => None,
                })
                .find(is_named),
        }
    }
}

/// A part of the text of a file.
#[derive(Debug, Clone)]
pub(crate) struct Part<'t> {
    pub(crate) source: &'t Source,
    pub(crate) bytes: Range<usize>,
}

/// The word at a place of the main file, or the statement if it stands for one thing.
#[derive(Debug, Clone)]
pub(crate) struct Word<'t> {
    pub(crate) name: Name<'t>,
    pub(crate) bytes: Range<usize>,
    pub(crate) scope: Scope<'t>,
}

/// A design that was read, with the texts that it came from.
#[derive(Debug)]
pub(crate) struct Tree {
    design: Design,
    /// Each file by its [`FileId`].
    sources: Vec<Source>,
}

impl Tree {
    /// `sources` has each file by the path that the design writes.
    pub(crate) fn new(design: Design, mut sources: HashMap<PathBuf, Source>) -> Self {
        let read = |path| {
            sources
                .remove(path)
                .expect("the text of each file was read")
        };
        let sources = design.files.iter().map(read).collect();
        Self { design, sources }
    }

    pub(crate) fn design(&self) -> &Design {
        &self.design
    }

    pub(crate) fn sources(&self) -> &[Source] {
        &self.sources
    }

    /// The file that the design calls `written`, or the main file.
    pub(crate) fn source(&self, written: Option<&Path>) -> &Source {
        let place = written.map_or(Some(0), |written| {
            self.design.files.iter().position(|file| file == written)
        });
        &self.sources[place.expect("a fault is in a file of the design")]
    }

    fn main_text(&self) -> &str {
        self.sources[FileId::MAIN.0 as usize].text.as_ref()
    }

    pub(crate) fn scope(&self, byte: usize) -> Scope<'_> {
        match find(&self.design.items, item_span, byte) {
            Some(Item::Macro(source)) => Scope::Macro(source),
            _ => Scope::Outside(&self.design),
        }
    }

    /// Whether `byte` is on the line that opens the block.
    fn is_opening(&self, block: &Option<Span>, byte: usize) -> bool {
        !self.main_text()[bytes(block).start..byte].contains('\n')
    }

    fn in_instance<'t>(
        &self,
        instance: &'t Instance,
        byte: usize,
    ) -> Option<(Statement<'t>, &'t Option<Span>)> {
        if self.is_opening(&instance.span, byte) {
            return Some((Statement::Instance(instance), &instance.span));
        }
        match find(&instance.statements, setting_span, byte)? {
            InstanceStatement::Setting(setting) => {
                Some((Statement::Setting(instance, setting), &setting.span))
            }
            InstanceStatement::Line(_) | InstanceStatement::Lut(_) => None,
        }
    }

    fn in_net<'t>(&self, net: &'t Net, byte: usize) -> Option<(Statement<'t>, &'t Option<Span>)> {
        if self.is_opening(&net.span, byte) {
            return Some((Statement::Net(net), &net.span));
        }
        let statement = find(&net.statements, |statement| &statement.span, byte)?;
        let kind = statement.kind.as_ref()?;
        Some((Statement::InNet(kind), &statement.span))
    }

    /// The statement at `byte` of the main file, and its bytes. A block has only the line that
    /// opens it.
    fn statement(&self, byte: usize) -> Option<(Statement<'_>, Range<usize>)> {
        let (statement, span) = match find(&self.design.items, item_span, byte)? {
            Item::Line(_) => return None,
            Item::Instance(instance) => self.in_instance(instance, byte)?,
            Item::Net(net) => self.in_net(net, byte)?,
            Item::Include(include) => (Statement::Include(include), &include.span),
            Item::Place(place) => (Statement::Place(place), &place.span),
            Item::Chain(chain) => (Statement::Chain(chain), &chain.span),
            Item::Reserve(reserve) => (Statement::Reserve(reserve), &reserve.span),
            Item::Macro(source) if self.is_opening(&source.span, byte) => {
                (Statement::Macro(source), &source.span)
            }
            Item::Macro(source) => match find(&source.items, macro_item_span, byte)? {
                MacroItem::Instance(instance) => self.in_instance(instance, byte)?,
                MacroItem::Net(net) => self.in_net(net, byte)?,
                MacroItem::Place(place) => (Statement::Place(place), &place.span),
                MacroItem::Chain(chain) => (Statement::Chain(chain), &chain.span),
                MacroItem::Comment(_) => return None,
            },
        };
        Some((statement, self.opening(span).bytes))
    }

    /// The part of a statement that is on its first line.
    fn opening(&self, span: &Option<Span>) -> Part<'_> {
        let file = (span.as_ref()).map_or(FileId::MAIN, |span| span.file);
        let source = &self.sources[file.0 as usize];
        let Range { start, end } = bytes(span);
        let line = source.text.line(source.text.line_of(start));
        Part {
            source,
            bytes: start..end.min(line.end),
        }
    }

    pub(crate) fn word(&self, byte: usize) -> Option<Word<'_>> {
        let (statement, bytes) = self.statement(byte)?;
        let names = fasm::names(&self.main_text()[bytes.clone()])
            .map(|name| bytes.start + name.start..bytes.start + name.end);
        let (name, word) = match statement.whole() {
            Some(name) => (name, bytes),
            None => iter::zip(statement.names(), names)
                .find(|(_, word)| word.start <= byte && byte <= word.end)?,
        };
        Some(Word {
            name,
            bytes: word,
            scope: self.scope(byte),
        })
    }

    /// The word at `index` of a statement.
    fn word_of(&self, span: &Option<Span>, index: usize) -> Part<'_> {
        let Part { source, bytes } = self.opening(span);
        let name = fasm::names(&source.text.as_ref()[bytes.clone()]).nth(index);
        let name = name.expect("a statement has its names");
        Part {
            source,
            bytes: bytes.start + name.start..bytes.start + name.end,
        }
    }

    fn find_macro(&self, name: &str) -> Option<&Macro> {
        self.design.all_items().find_map(|item| match item {
            Item::Macro(source) if source.name == name => Some(source),
            _ => None,
        })
    }

    /// The type of the sites that a copy of the macro `name` can have.
    pub(crate) fn anchor_type(&self, name: &str) -> Option<&str> {
        let source = self.find_macro(name)?;
        let anchor = Scope::Macro(source).instance(&source.anchor)?;
        Some(&anchor.site_type)
    }

    /// Where the thing that `word` names gets its name.
    pub(crate) fn definition(&self, word: &Word<'_>) -> Option<Part<'_>> {
        const NAME: usize = 1;
        const NAME_OF_COPY: usize = 3;
        match &word.name {
            Name::Own => Some(Part {
                source: self.source(None),
                bytes: word.bytes.clone(),
            }),
            Name::Instance(name) => {
                let instance = word.scope.instance(name)?;
                Some(self.word_of(&instance.span, NAME))
            }
            Name::Macro(name) => Some(self.word_of(&self.find_macro(name)?.span, NAME)),
            Name::Copy(name) => Some(self.word_of(&word.scope.place(name)?.span, NAME_OF_COPY)),
            Name::Port { copy, port } => {
                let source = self.find_macro(&word.scope.place(copy)?.macro_name)?;
                let net = source.items.iter().find_map(|item| match item {
                    MacroItem::Net(net) => (net.port.as_ref())
                        .is_some_and(|known| known.name == *port)
                        .then_some(net),
                    _ => None,
                })?;
                let index = NAME + 2 + usize::from(net.constant.is_some());
                Some(self.word_of(&net.span, index))
            }
            Name::File(include) => Some(Part {
                source: &self.sources[include.included.as_ref()?.file.0 as usize],
                bytes: 0..0,
            }),
            Name::Plain
            | Name::Site(_)
            | Name::Setting { .. }
            | Name::Pip(_)
            | Name::Hop { .. } => None,
        }
    }
}
