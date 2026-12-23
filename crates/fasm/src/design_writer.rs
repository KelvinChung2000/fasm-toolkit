use crate::design::{
    Chain, Constant, Design, Direction, Expression, Hop, Import, Instance, InstanceStatement, Item,
    LineStatement, Link, Lut, Macro, MacroItem, Net, NetStatement, NetStatementKind, Pin, PipName,
    Place, Port, PortPlace, PortSlice, ReserveKind, Route, RouteEnd, RouteStart, Setting,
    SettingValue, Step, Steps, Version, WireName,
};
use crate::design_parser::is_name;
use crate::grammar::{EVERY_COPY, is_plain, is_plain_pin};
use crate::writer::write_end;
use std::fmt::{self, Display, Formatter};
use std::mem;

impl Display for Version {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::V1 => "1",
            Self::V2 => "2",
        })
    }
}

impl Display for Constant {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Gnd => "1'b0",
            Self::Vcc => "1'b1",
        })
    }
}

impl PipName {
    /// The PIP as a design of `version` writes it.
    pub fn text(&self, version: Version) -> String {
        let Self {
            tile,
            source,
            destination,
        } = self;
        match version {
            Version::V1 => format!("{tile} {source} -> {destination}"),
            Version::V2 => format!("{tile}/{source} -> {destination}"),
        }
    }
}

/// The text of version 1.
impl Display for PipName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text(Version::V1))
    }
}

impl Display for WireName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.tile, self.wire)
    }
}

struct Quoted<'a>(&'a str);

impl Display for Quoted<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        for character in self.0.chars() {
            if matches!(character, '"' | '\\') {
                f.write_str("\\")?;
            }
            write!(f, "{character}")?;
        }
        f.write_str("\"")
    }
}

/// A name that the design chooses. It has quotes only when it needs them.
pub(crate) struct ChosenName<'a>(pub(crate) &'a str);

impl Display for ChosenName<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match is_plain(self.0) {
            true => f.write_str(self.0),
            false => Quoted(self.0).fmt(f),
        }
    }
}

/// The name of a pin or a port after its `.`.
struct PinName<'a>(&'a str);

impl Display for PinName<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match is_plain_pin(self.0) {
            true => f.write_str(self.0),
            false => Quoted(self.0).fmt(f),
        }
    }
}

impl Display for Pin {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", ChosenName(&self.instance), PinName(&self.name))
    }
}

impl Display for RouteEnd {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pin(pin) => pin.fmt(f),
            Self::EveryCopy(Pin { instance, name }) => {
                write!(f, "{}{EVERY_COPY}.{}", ChosenName(instance), PinName(name))
            }
        }
    }
}

impl Display for Direction {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.keyword())
    }
}

/// An option gets quotes only when it is not a name.
impl Display for SettingValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Option(option) if is_name(option) => f.write_str(option),
            Self::Option(option) => Quoted(option).fmt(f),
            Self::Number(number) => number.value().literal(number.width()).fmt(f),
        }
    }
}

impl Display for Setting {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.name, self.value)
    }
}

impl Display for Lut {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{} = {}", self.name, self.output, self.function)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Binding {
    Or,
    Xor,
    And,
    Not,
    Atom,
}

impl Expression {
    fn binding(&self) -> Binding {
        match self {
            Self::Constant(_) | Self::Input(_) => Binding::Atom,
            Self::Not(_) => Binding::Not,
            Self::And(..) => Binding::And,
            Self::Xor(..) => Binding::Xor,
            Self::Or(..) => Binding::Or,
        }
    }
}

enum Token<'e> {
    Text(&'static str),
    /// A function that needs parentheses if it binds looser than this.
    Function(&'e Expression, Binding),
}

/// The function with as few parentheses as possible. Operators group from the left.
impl Display for Expression {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut pending = vec![Token::Function(self, Binding::Or)];
        while let Some(token) = pending.pop() {
            let (function, loosest) = match token {
                Token::Function(function, loosest) => (function, loosest),
                Token::Text(text) => {
                    f.write_str(text)?;
                    continue;
                }
            };
            let binding = function.binding();
            if binding < loosest {
                f.write_str("(")?;
                pending.push(Token::Text(")"));
            }
            let (left, operator, right, tighter) = match function {
                Self::Constant(value) => {
                    write!(f, "1'b{}", u8::from(*value))?;
                    continue;
                }
                Self::Input(name) => {
                    f.write_str(name)?;
                    continue;
                }
                Self::Not(operand) => {
                    f.write_str("~")?;
                    pending.push(Token::Function(operand, Binding::Not));
                    continue;
                }
                Self::And(left, right) => (left, " & ", right, Binding::Not),
                Self::Xor(left, right) => (left, " ^ ", right, Binding::And),
                Self::Or(left, right) => (left, " | ", right, Binding::Xor),
            };
            pending.extend([
                Token::Function(right, tighter),
                Token::Text(operator),
                Token::Function(left, binding),
            ]);
        }
        Ok(())
    }
}

impl Display for Link {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Path => "->",
            Self::Gap => "~>",
        })
    }
}

impl Display for PortPlace {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wire(wire) => wire.fmt(f),
            Self::Pin(pin) => pin.fmt(f),
        }
    }
}

impl Display for Port {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "port {} = {}", ChosenName(&self.name), self.at)
    }
}

impl Display for PortSlice {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self.name.contains('[') {
            true => Quoted(&self.name).fmt(f)?,
            false => PinName(&self.name).fmt(f)?,
        }
        match self.range {
            None => Ok(()),
            Some((first, last)) if first == last => write!(f, "[{first}]"),
            Some((first, last)) => write!(f, "[{first}:{last}]"),
        }
    }
}

impl Display for Import {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "import {}", Quoted(&self.path))?;
        match &self.prefix {
            Some(prefix) => write!(f, " as {}", ChosenName(prefix)),
            None => Ok(()),
        }
    }
}

impl Display for Chain {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let array = ChosenName(&self.array);
        write!(f, "chain {array}.{} -> {array}.{}", self.from, self.to)
    }
}

const MOST_COLUMNS: usize = 100;

/// `[ITEM, ITEM]` after `before` and in front of `after`. With an `indent`, it has a line for
/// each item if one line would be too long.
fn write_list<T: Display>(
    f: &mut Formatter<'_>,
    before: &str,
    items: &[T],
    after: &str,
    indent: Option<&str>,
) -> fmt::Result {
    let items: Vec<_> = items.iter().map(ToString::to_string).collect();
    let line = format!("{before}[{}]{after}", items.join(", "));
    match indent {
        Some(indent) if indent.len() + line.chars().count() > MOST_COLUMNS => {
            writeln!(f, "{before}[")?;
            for item in items {
                writeln!(f, "{indent}  {item},")?;
            }
            write!(f, "{indent}]{after}")
        }
        _ => f.write_str(&line),
    }
}

fn write_reserve(f: &mut Formatter<'_>, kind: &ReserveKind, indent: Option<&str>) -> fmt::Result {
    match kind {
        ReserveKind::Site(site) => write!(f, "reserve {site}"),
        ReserveKind::Wire(wire) => write!(f, "reserve {wire}"),
        ReserveKind::Region { from, to, except } => {
            let region = format!("reserve {from}..{to}");
            match except.as_slice() {
                [] => f.write_str(&region),
                [wire] => write!(f, "{region} except {wire}"),
                wires => write_list(f, &format!("{region} except "), wires, "", indent),
            }
        }
    }
}

impl Display for ReserveKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write_reserve(f, self, None)
    }
}

impl Display for Steps {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let Self {
            count,
            direction,
            distance,
            start,
        } = self;
        f.write_str("<")?;
        if let Some(count) = count {
            write!(f, "{count}, ")?;
        }
        write!(f, "{direction}: {distance}>({})", ChosenName(start))
    }
}

fn write_place(
    f: &mut Formatter<'_>,
    before: &str,
    place: &Place,
    after: &str,
    indent: Option<&str>,
) -> fmt::Result {
    match place {
        Place::Site(site) => write!(f, "{before}({site}){after}"),
        Place::Sites(sites) => write_list(
            f,
            &format!("{before}("),
            sites,
            &format!("){after}"),
            indent,
        ),
        Place::Steps(steps) => write!(f, "{before}{steps}{after}"),
    }
}

/// The text after the name of the site type or the macro.
impl Display for Place {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write_place(f, "", self, "", None)
    }
}

impl Display for RouteStart {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pin(pin) => pin.fmt(f),
            Self::Wire(wire) => wire.fmt(f),
            Self::Constant(constant) => constant.fmt(f),
        }
    }
}

impl Display for Step {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pin(pin) => pin.fmt(f),
            Self::Through { site, entry, exit } => write!(f, "{site}({entry} -> {exit})"),
            Self::Wire { tile, wire } => {
                if let Some(tile) = tile {
                    write!(f, "{tile}/")?;
                }
                f.write_str(wire)
            }
            Self::Ends(ends) => match ends.as_slice() {
                [end @ RouteEnd::EveryCopy(_)] => end.fmt(f),
                ends => write_list(f, "", ends, "", None),
            },
        }
    }
}

/// Writes `route` after `before`. A step names its tile only when the tile changes.
fn write_route(
    f: &mut Formatter<'_>,
    before: &str,
    route: &Route,
    indent: Option<&str>,
) -> fmt::Result {
    let path = fmt::from_fn(|f| {
        write!(f, "{before}{}", route.start)?;
        let mut current = match &route.start {
            RouteStart::Wire(start) => Some(&start.tile),
            RouteStart::Pin(_) | RouteStart::Constant(_) => None,
        };
        for Hop { link, step } in &route.hops {
            write!(f, " {link} ")?;
            match step {
                Step::Ends(_) => {}
                Step::Wire { tile, wire } if tile.is_none() || current == tile.as_ref() => {
                    f.write_str(wire)?;
                }
                _ => step.fmt(f)?,
            }
            if let Step::Wire {
                tile: Some(tile), ..
            } = step
            {
                current = Some(tile);
            }
        }
        Ok(())
    });
    match route.hops.last() {
        Some(Hop {
            step: step @ Step::Ends(ends),
            ..
        }) => match ends.as_slice() {
            [RouteEnd::EveryCopy(_)] => write!(f, "{path}{step}"),
            ends => write_list(f, &path.to_string(), ends, "", indent),
        },
        _ => path.fmt(f),
    }
}

impl Display for Route {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write_route(f, "", self, None)
    }
}

impl Display for NetStatementKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Outpin(pin) => write!(f, "outpin {pin}"),
            Self::Inpin(pin) => write!(f, "inpin {pin}"),
            Self::Pip(pip) => write!(f, "pip {}", pip.text(Version::V2)),
            Self::Route(route) => route.fmt(f),
        }
    }
}

fn after(comment: &Option<String>) -> impl Display {
    fmt::from_fn(move |f| match comment {
        Some(comment) => write!(f, " #{comment}"),
        None => Ok(()),
    })
}

impl Display for InstanceStatement {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Line(LineStatement { line, .. }) => line.addressed().fmt(f),
            Self::Setting(setting) => {
                write!(f, "{setting}")?;
                write_end(f, " ", &setting.annotations, &setting.comment)
            }
            Self::Lut(lut) => {
                write!(f, "{lut}")?;
                write_end(f, " ", &lut.annotations, &lut.comment)
            }
        }
    }
}

fn write_statement(
    f: &mut Formatter<'_>,
    statement: &NetStatement,
    indent: Option<&str>,
) -> fmt::Result {
    match (&statement.kind, &statement.comment) {
        (Some(NetStatementKind::Route(route)), comment) => {
            write_route(f, "", route, indent)?;
            write!(f, "{}", after(comment))
        }
        (Some(kind), comment) => write!(f, "{kind}{}", after(comment)),
        (None, Some(comment)) => write!(f, "#{comment}"),
        (None, None) => Ok(()),
    }
}

impl Display for NetStatement {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write_statement(f, self, None)
    }
}

fn write_instance(f: &mut Formatter<'_>, instance: &Instance, indent: &str) -> fmt::Result {
    let is_open = !instance.statements.is_empty() || instance.closing_comment.is_some();
    let head = format!(
        "{indent}inst {} = {}",
        ChosenName(&instance.name),
        ChosenName(&instance.kind)
    );
    let brace = if is_open { " {" } else { "" };
    write_place(f, &head, &instance.place, brace, Some(indent))?;
    writeln!(f, "{}", after(&instance.comment))?;
    if !is_open {
        return Ok(());
    }
    for statement in &instance.statements {
        writeln!(f, "{indent}  {statement}")?;
    }
    writeln!(f, "{indent}}}{}", after(&instance.closing_comment))
}

/// The path of a net that fits on the line of its name.
fn only_route(net: &Net) -> Option<&Route> {
    if net.constant.is_some() || net.closing_comment.is_some() {
        return None;
    }
    match net.statements.as_slice() {
        [
            NetStatement {
                kind: Some(NetStatementKind::Route(route)),
                comment: None,
                ..
            },
        ] => Some(route),
        _ => None,
    }
}

fn write_net(f: &mut Formatter<'_>, net: &Net, indent: &str) -> fmt::Result {
    f.write_str(indent)?;
    if let Some(port) = &net.port {
        write!(f, "{port}")?;
        if net.name != port.name {
            write!(f, " as {}", ChosenName(&net.name))?;
        }
        if net.constant.is_none() && net.statements.is_empty() && net.closing_comment.is_none() {
            return writeln!(f, "{}", after(&net.comment));
        }
        if let Some(constant) = net.constant {
            write!(f, " {constant}")?;
        }
    } else {
        let head = format!("net {}", ChosenName(&net.name));
        if let Some(route) = only_route(net) {
            write_route(f, &format!("{head} = "), route, Some(indent))?;
            return writeln!(f, "{}", after(&net.comment));
        }
        f.write_str(&head)?;
        if let Some(constant) = net.constant {
            write!(f, " = {constant}")?;
        }
    }
    writeln!(f, " {{{}", after(&net.comment))?;
    let inner = format!("{indent}  ");
    for statement in &net.statements {
        f.write_str(&inner)?;
        write_statement(f, statement, Some(&inner))?;
        writeln!(f)?;
    }
    writeln!(f, "{indent}}}{}", after(&net.closing_comment))
}

fn write_macro(f: &mut Formatter<'_>, source: &Macro) -> fmt::Result {
    let mut instances = source.items.iter().filter_map(|item| match item {
        MacroItem::Instance(instance) => Some(&instance.name),
        _ => None,
    });
    let is_implied = instances.next() == Some(&source.anchor) && instances.next().is_none();
    write!(f, "macro {}", ChosenName(&source.name))?;
    if !is_implied {
        write!(f, "<{}>", ChosenName(&source.anchor))?;
    }
    writeln!(f, " {{{}", after(&source.comment))?;
    for item in &source.items {
        match item {
            MacroItem::Instance(instance) => write_instance(f, instance, "  ")?,
            MacroItem::Net(net) => write_net(f, net, "  ")?,
            MacroItem::Chain(chain) => writeln!(f, "  {chain}{}", after(&chain.comment))?,
            MacroItem::Comment(comment) => writeln!(f, "  #{}", comment.text)?,
        }
    }
    writeln!(f, "}}{}", after(&source.closing_comment))
}

fn write_item(f: &mut Formatter<'_>, item: &Item) -> fmt::Result {
    match item {
        Item::Line(statement) => writeln!(f, "{}", statement.line),
        Item::Instance(instance) => write_instance(f, instance, ""),
        Item::Net(net) => write_net(f, net, ""),
        Item::Import(import) => writeln!(f, "{import}{}", after(&import.comment)),
        Item::Macro(source) => write_macro(f, source),
        Item::Chain(chain) => writeln!(f, "{chain}{}", after(&chain.comment)),
        Item::Reserve(reserve) => {
            write_reserve(f, &reserve.kind, Some(""))?;
            writeln!(f, "{}", after(&reserve.comment))
        }
    }
}

/// Whether a blank line is between two items of version 2. Items of one kind stay together, and
/// so do a comment and the item after it.
fn are_apart(before: &Item, item: &Item) -> bool {
    let is_comment = matches!(before, Item::Line(LineStatement { line, .. })
        if line.set_feature.is_none() && line.annotations.is_empty());
    let is_same_kind = mem::discriminant(before) == mem::discriminant(item);
    match is_same_kind {
        true => matches!(item, Item::Macro(_)),
        false => !is_comment,
    }
}

/// The text of version 1.
mod v1 {
    use super::{Quoted, after};
    use crate::design::{
        Header, Instance, InstanceStatement, Item, Net, NetStatement, NetStatementKind, Pin, Place,
    };
    use std::fmt::{self, Display, Formatter};

    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Group {
        Outpin,
        Inpin,
        Path,
    }

    /// The statements in their order: `outpin`, `inpin`, then `pip`. A comment on its own line
    /// stays before the statement that follows it, but after the `outpin`.
    fn grouped(statements: &[NetStatement]) -> Vec<&NetStatement> {
        let mut next = Group::Path;
        let mut ordered: Vec<_> = (statements.iter().rev())
            .map(|statement| {
                let group = match &statement.kind {
                    Some(NetStatementKind::Outpin(_)) => Group::Outpin,
                    Some(NetStatementKind::Inpin(_)) => Group::Inpin,
                    Some(NetStatementKind::Pip(_) | NetStatementKind::Route(_)) => Group::Path,
                    None => next.max(Group::Inpin),
                };
                next = group;
                (group, statement)
            })
            .collect();
        ordered.reverse();
        ordered.sort_by_key(|(group, _)| *group);
        ordered
            .into_iter()
            .map(|(_, statement)| statement)
            .collect()
    }

    fn pin(pin: &Pin) -> impl Display {
        fmt::from_fn(move |f| write!(f, "{} {}", Quoted(&pin.instance), pin.name))
    }

    fn write_statement(f: &mut Formatter<'_>, statement: &NetStatement) -> fmt::Result {
        match &statement.kind {
            Some(NetStatementKind::Outpin(outpin)) => write!(f, "outpin {}", pin(outpin))?,
            Some(NetStatementKind::Inpin(inpin)) => write!(f, "inpin {}", pin(inpin))?,
            Some(NetStatementKind::Pip(pip)) => write!(f, "pip {pip}")?,
            None | Some(NetStatementKind::Route(_)) => return writeln!(f, "{statement}"),
        }
        writeln!(f, "{}", after(&statement.comment))
    }

    fn write_net(f: &mut Formatter<'_>, net: &Net) -> fmt::Result {
        write!(f, "net {} ", Quoted(&net.name))?;
        if let Some(constant) = net.constant {
            write!(f, "{} ", constant.keyword())?;
        }
        if let Some(port) = &net.port {
            write!(f, "{port} ")?;
        }
        writeln!(f, "{{{}", after(&net.comment))?;
        for statement in grouped(&net.statements) {
            f.write_str("  ")?;
            write_statement(f, statement)?;
        }
        writeln!(f, "}}{}", after(&net.closing_comment))
    }

    fn write_instance(f: &mut Formatter<'_>, instance: &Instance) -> fmt::Result {
        write!(f, "inst {} {} ", Quoted(&instance.name), instance.kind)?;
        match &instance.place {
            Place::Site(site) => write!(f, "at {site}")?,
            place => write!(f, "{place}")?,
        }
        writeln!(f, " {{{}", after(&instance.comment))?;
        for statement in &instance.statements {
            match statement {
                InstanceStatement::Line(statement) => writeln!(f, "  {}", statement.line)?,
                statement => writeln!(f, "  {statement}")?,
            }
        }
        writeln!(f, "}}{}", after(&instance.closing_comment))
    }

    pub(super) fn write_design_line(f: &mut Formatter<'_>, header: &Header) -> fmt::Result {
        let (name, part) = (Quoted(&header.name), Quoted(&header.part));
        writeln!(
            f,
            "design {name} part {part}{}",
            after(&header.design_comment)
        )
    }

    /// Version 1 has no other items.
    pub(super) fn write_item(f: &mut Formatter<'_>, item: &Item) -> fmt::Result {
        match item {
            Item::Instance(instance) => write_instance(f, instance),
            Item::Net(net) => write_net(f, net),
            item => super::write_item(f, item),
        }
    }

    /// Whether a blank line is between two items. Only lines next to each other stay together.
    pub(super) fn are_apart(before: &Item, item: &Item) -> bool {
        !matches!((before, item), (Item::Line(_), Item::Line(_)))
    }
}

/// FASM++ text that parses to the same design. Version 1 writes the `inpin` statements of a net
/// before its `pip` statements. A route leaves out a tile that does not change.
impl Display for Design {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let version = self.version();
        if let Some(header) = &self.header {
            let comment = after(&header.version_comment);
            writeln!(f, "fasmpp {version}{comment}")?;
            match version {
                Version::V1 => v1::write_design_line(f, header)?,
                Version::V2 => writeln!(
                    f,
                    "design {} for {}{}",
                    ChosenName(&header.name),
                    Quoted(&header.part),
                    after(&header.design_comment)
                )?,
            }
        }
        let are_apart = |before, item| match version {
            Version::V1 => v1::are_apart(before, item),
            Version::V2 => are_apart(before, item),
        };
        let mut before = None;
        for item in &self.items {
            if before.map_or(self.header.is_some(), |before| are_apart(before, item)) {
                writeln!(f)?;
            }
            match version {
                Version::V1 => v1::write_item(f, item)?,
                Version::V2 => write_item(f, item)?,
            }
            before = Some(item);
        }
        Ok(())
    }
}
