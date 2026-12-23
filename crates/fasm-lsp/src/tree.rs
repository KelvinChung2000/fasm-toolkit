use crate::files::Source;
use fasm::{
    Chain, Design, FileId, Import, Instance, InstanceStatement, Item, Macro, MacroItem, Net,
    NetStatementKind, PipName, Role, Route, RouteEnd, Setting, Span, Step, Token, Tokenizer,
    unquoted,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// What a word of a statement stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Name<'t> {
    /// A keyword, or a name without more to say about it.
    Plain,
    /// The name that the statement gives to its instance, net, macro or port.
    Own,
    /// An instance or a copy.
    Instance(String),
    /// A site type or a macro.
    Kind(String),
    /// A pin of an instance, or a port of a copy.
    Pin {
        owner: String,
        name: String,
    },
    Site(String),
    Setting {
        instance: &'t Instance,
        setting: &'t Setting,
    },
    Pip(&'t PipName),
    File(&'t Import),
}

/// A step of a path.
#[derive(Debug, Clone)]
pub(crate) struct Hop<'t> {
    pub(crate) route: Cow<'t, Route>,
    pub(crate) index: usize,
}

/// What a statement says besides its words.
#[derive(Debug, Clone, Copy)]
enum Statement<'t> {
    Setting(&'t Instance, &'t Setting),
    Pip(&'t PipName),
    /// A net or a port on one line has its path in its first line.
    Path(&'t Route),
    Import(&'t Import),
    Chain(&'t Chain),
    /// Its words say everything.
    Words,
    /// Nothing is known about its words.
    Plain,
}

fn item_span(item: &Item) -> &Option<Span> {
    match item {
        Item::Line(line) => &line.span,
        Item::Instance(instance) => &instance.span,
        Item::Net(net) => &net.span,
        Item::Import(import) => &import.span,
        Item::Macro(source) => &source.span,
        Item::Chain(chain) => &chain.span,
        Item::Reserve(reserve) => &reserve.span,
    }
}

fn macro_item_span(item: &MacroItem) -> &Option<Span> {
    match item {
        MacroItem::Instance(instance) => &instance.span,
        MacroItem::Net(net) => &net.span,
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

/// The instances and nets that see each other: those of a macro, or those outside.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Scope<'t> {
    Macro(&'t Macro),
    Outside(&'t Design),
}

/// Whether `name` is `array` or one of its copies, as in `u[0]`.
fn is_of_array(name: &str, array: &str) -> bool {
    name.strip_prefix(array).is_some_and(|index| {
        let number = (index.strip_prefix('[')).and_then(|index| index.strip_suffix(']'));
        index.is_empty() || number.is_some_and(|number| number.parse::<u32>().is_ok())
    })
}

impl<'t> Scope<'t> {
    /// The instances, each with the prefix of the names in its file.
    pub(crate) fn instances(self) -> Box<dyn Iterator<Item = (&'t str, &'t Instance)> + 't> {
        match self {
            Self::Macro(source) => Box::new(source.items.iter().filter_map(|item| match item {
                MacroItem::Instance(instance) => Some(("", instance)),
                _ => None,
            })),
            Self::Outside(design) => Box::new((design.items_by_file()).filter_map(
                |(file, item)| match item {
                    Item::Instance(instance) => {
                        Some((file.map_or("", |file| &file.prefix), instance))
                    }
                    _ => None,
                },
            )),
        }
    }

    /// The instance, the copy or the array `name`, with the prefix of the names in its file.
    pub(crate) fn instance(self, name: &str) -> Option<(&'t str, &'t Instance)> {
        (self.instances().find(|(_, instance)| instance.name == name))
            .or_else(|| (self.instances()).find(|(_, instance)| is_of_array(name, &instance.name)))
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
    /// The step that the word belongs to, unless it names an instance.
    pub(crate) hop: Option<Hop<'t>>,
    pub(crate) bytes: Range<usize>,
    pub(crate) scope: Scope<'t>,
}

/// The step of `route` that the last of `words` is in, if it is after the start.
fn hop<'t>(route: &'t Route, words: &[Token], text: &str) -> Option<Hop<'t>> {
    let mut links = 0_usize;
    let mut ends = 0;
    let mut is_through = false;
    for Token { role, bytes } in words {
        match role {
            Role::Site => is_through = true,
            Role::Operator if is_through => is_through = false,
            Role::Operator if text[bytes.clone()].ends_with('>') => (links, ends) = (links + 1, 0),
            Role::Instance => ends += 1,
            _ => {}
        }
    }
    let index = links.checked_sub(1)?;
    let Step::Ends(list) = &route.hops[index].step else {
        let route = Cow::Borrowed(route);
        return Some(Hop { route, index });
    };
    let RouteEnd::Pin(pin) = &list[ends - 1] else {
        return None;
    };
    let mut route = route.clone();
    route.hops[index].step = Step::Pin(pin.clone());
    let route = Cow::Owned(route);
    Some(Hop { route, index })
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

    pub(crate) fn scope(&self, byte: usize) -> Scope<'_> {
        match find(&self.design.items, item_span, byte) {
            Some(Item::Macro(source)) => Scope::Macro(source),
            _ => Scope::Outside(&self.design),
        }
    }

    fn in_instance<'t>(
        &self,
        instance: &'t Instance,
        byte: usize,
    ) -> (Statement<'t>, &'t Option<Span>) {
        match find(&instance.statements, setting_span, byte) {
            Some(InstanceStatement::Setting(setting)) => {
                (Statement::Setting(instance, setting), &setting.span)
            }
            Some(InstanceStatement::Line(line)) => (Statement::Plain, &line.span),
            Some(InstanceStatement::Lut(lut)) => (Statement::Plain, &lut.span),
            None => (Statement::Words, &instance.span),
        }
    }

    fn in_net<'t>(&self, net: &'t Net, byte: usize) -> (Statement<'t>, &'t Option<Span>) {
        let Some(statement) = find(&net.statements, |statement| &statement.span, byte) else {
            return (Statement::Words, &net.span);
        };
        let kind = match &statement.kind {
            Some(NetStatementKind::Pip(pip)) => Statement::Pip(pip),
            Some(NetStatementKind::Route(route)) => Statement::Path(route),
            Some(NetStatementKind::Outpin(_) | NetStatementKind::Inpin(_)) => Statement::Words,
            None => Statement::Plain,
        };
        (kind, &statement.span)
    }

    /// The statement at `byte` of the main file. A block has only the line that opens it.
    fn statement(&self, byte: usize) -> Option<(Statement<'_>, &Option<Span>)> {
        Some(match find(&self.design.items, item_span, byte)? {
            Item::Line(_) => return None,
            Item::Instance(instance) => self.in_instance(instance, byte),
            Item::Net(net) => self.in_net(net, byte),
            Item::Import(import) => (Statement::Import(import), &import.span),
            Item::Chain(chain) => (Statement::Chain(chain), &chain.span),
            Item::Reserve(reserve) => (Statement::Words, &reserve.span),
            Item::Macro(source) => match find(&source.items, macro_item_span, byte) {
                Some(MacroItem::Instance(instance)) => self.in_instance(instance, byte),
                Some(MacroItem::Net(net)) => self.in_net(net, byte),
                Some(MacroItem::Chain(chain)) => (Statement::Chain(chain), &chain.span),
                Some(MacroItem::Comment(_)) => return None,
                None => (Statement::Words, &source.span),
            },
        })
    }

    /// The words of the line where `span` starts, and of the lines that go on with a list.
    fn words(&self, span: &Option<Span>) -> (&Source, Vec<Token>) {
        let file = (span.as_ref()).map_or(FileId::MAIN, |span| span.file);
        let source = &self.sources[file.0 as usize];
        let mut tokenizer = Tokenizer::new(self.design.version());
        let mut words = Vec::new();
        for index in source.text.line_of(bytes(span).start).. {
            let line = source.text.line(index);
            let tokens = tokenizer.line(&source.text.as_ref()[line.clone()]);
            words.extend(tokens.into_iter().map(|Token { role, bytes }| Token {
                role,
                bytes: line.start + bytes.start..line.start + bytes.end,
            }));
            if !tokenizer.is_in_list() {
                break;
            }
        }
        (source, words)
    }

    pub(crate) fn word(&self, byte: usize) -> Option<Word<'_>> {
        let scope = self.scope(byte);
        let (statement, span) = self.statement(byte)?;
        let whole = |name| {
            Some(Word {
                name,
                hop: None,
                bytes: bytes(span),
                scope,
            })
        };
        match statement {
            Statement::Plain => return None,
            Statement::Setting(instance, setting) => {
                return whole(Name::Setting { instance, setting });
            }
            Statement::Pip(pip) => return whole(Name::Pip(pip)),
            Statement::Path(_) | Statement::Import(_) | Statement::Chain(_) | Statement::Words => {}
        }
        let (source, words) = self.words(span);
        let text = source.text.as_ref();
        let at =
            (words.iter()).position(|word| word.bytes.start <= byte && byte <= word.bytes.end)?;
        let Token { role, bytes } = &words[at];
        let before = &words[..at];
        let written = |token: &Token| unquoted(&text[token.bytes.clone()]);
        let own = || written(&words[at]);
        let name = match (role, before.last().map(|word| word.role)) {
            (Role::Net | Role::Macro | Role::Port, _) => Name::Own,
            (Role::Instance, Some(Role::Keyword)) if text[words[0].bytes.clone()] == *"inst" => {
                Name::Own
            }
            (Role::Instance, _) => Name::Instance(own()),
            (Role::Kind, _) => Name::Kind(own()),
            (Role::Start, _) if scope.instance(&own()).is_some() => Name::Instance(own()),
            (Role::Site | Role::Start, _) => Name::Site(own()),
            (Role::Pin, Some(Role::Instance)) => Name::Pin {
                owner: written(&words[at - 1]),
                name: match statement {
                    Statement::Chain(chain) => {
                        let is_first = before.iter().all(|word| word.role != Role::Operator);
                        let slice = if is_first { &chain.from } else { &chain.to };
                        slice.ports().next().expect("a slice has a port")
                    }
                    _ => own(),
                },
            },
            (Role::String, Some(Role::Keyword)) => match statement {
                Statement::Import(import) if at == 1 => Name::File(import),
                _ => Name::Plain,
            },
            _ => Name::Plain,
        };
        let hop = match statement {
            Statement::Path(route) if *role != Role::Instance => hop(route, &words[..=at], text),
            _ => None,
        };
        Some(Word {
            name,
            hop,
            bytes: bytes.clone(),
            scope,
        })
    }

    /// The first word with `role` in the statement at `span`.
    fn word_of(&self, span: &Option<Span>, role: Role) -> Part<'_> {
        let (source, words) = self.words(span);
        let word = words.into_iter().find(|word| word.role == role);
        let bytes = word.expect("a statement has its name").bytes;
        Part { source, bytes }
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
        let (_, anchor) = Scope::Macro(source).instance(&source.anchor)?;
        Some(&anchor.kind)
    }

    /// The nets with a port in the macro that `name` is a copy of.
    pub(crate) fn ports<'t>(
        &'t self,
        scope: Scope<'t>,
        name: &str,
    ) -> Option<impl Iterator<Item = (&'t str, &'t Net)>> {
        let (prefix, instance) = scope.instance(name)?;
        let source = self.find_macro(&format!("{prefix}{}", instance.kind))?;
        Some(source.items.iter().filter_map(|item| match item {
            MacroItem::Net(net) => Some((net.port.as_ref()?.name.as_str(), net)),
            _ => None,
        }))
    }

    /// Where the thing that `word` names gets its name.
    pub(crate) fn definition(&self, word: &Word<'_>) -> Option<Part<'_>> {
        match &word.name {
            Name::Own => Some(Part {
                source: self.source(None),
                bytes: word.bytes.clone(),
            }),
            Name::Instance(name) => {
                let (_, instance) = word.scope.instance(name)?;
                Some(self.word_of(&instance.span, Role::Instance))
            }
            Name::Kind(name) => Some(self.word_of(&self.find_macro(name)?.span, Role::Macro)),
            Name::Pin { owner, name } => {
                let mut ports = self.ports(word.scope, owner)?;
                let (_, net) = ports.find(|(port, _)| port == name)?;
                Some(self.word_of(&net.span, Role::Port))
            }
            Name::File(import) => Some(Part {
                source: &self.sources[import.imported.as_ref()?.file.0 as usize],
                bytes: 0..0,
            }),
            Name::Plain | Name::Site(_) | Name::Setting { .. } | Name::Pip(_) => None,
        }
    }
}
