use crate::design::{
    Chain, Constant, CopyRef, Design, Expression, Hop, Include, Instance, InstanceStatement, Item,
    Link, Lut, Macro, MacroItem, Net, NetStatement, NetStatementKind, Pin, PipName, Placement,
    Port, PortPlace, PortRef, PortSlice, ReserveKind, Route, RouteStart, Setting, SettingValue,
    Step, Version, WireName,
};
use crate::design_parser::is_name;
use crate::writer::write_end;
use std::fmt::{self, Display, Formatter};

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
        f.write_str(self.keyword())
    }
}

impl Display for PipName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} -> {}", self.tile, self.source, self.destination)
    }
}

impl Display for WireName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.tile, self.wire)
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

impl Display for Pin {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", Quoted(&self.instance), self.name)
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
        write!(f, "attr {} = {}", self.name, self.value)
    }
}

impl Display for Lut {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "lut {} {} = {}", self.name, self.output, self.function)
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
                    write!(f, "{}", u8::from(*value))?;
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

/// The name as it is between the quotes, such as `seg[*]`.
impl Display for CopyRef {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::One(name) => f.write_str(name),
            Self::All(array) => write!(f, "{array}[*]"),
        }
    }
}

impl Display for PortRef {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let copy = self.placement.to_string();
        write!(f, "port {} {}", Quoted(&copy), Quoted(&self.port))
    }
}

impl Display for Port {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "port {} at ", Quoted(&self.name))?;
        match &self.at {
            PortPlace::Wire(wire) => wire.fmt(f),
            PortPlace::Pin(pin) => pin.fmt(f),
        }
    }
}

impl Display for PortSlice {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)?;
        match self.range {
            None => Ok(()),
            Some((first, last)) if first == last => write!(f, "[{first}]"),
            Some((first, last)) => write!(f, "[{first}:{last}]"),
        }
    }
}

impl Display for Include {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "include {}", Quoted(&self.path))?;
        match &self.prefix {
            Some(prefix) => write!(f, " as {}", Quoted(prefix)),
            None => Ok(()),
        }
    }
}

impl Display for Placement {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let (source, name) = (Quoted(&self.macro_name), Quoted(&self.name));
        let sites = self.sites.join(", ");
        let fixed = if self.fixed { " fixed" } else { "" };
        write!(f, "place {source} as {name} at {sites}{fixed}")
    }
}

impl Display for Chain {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let array = Quoted(&self.array);
        write!(f, "chain {array} {} -> {}", self.from, self.to)
    }
}

impl Display for ReserveKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Site(site) => write!(f, "reserve {site}"),
            Self::Wire(wire) => write!(f, "reserve {wire}"),
            Self::Region { from, to, except } => {
                write!(f, "reserve {from} to {to}")?;
                if !except.is_empty() {
                    write!(f, " except {}", except.join(", "))?;
                }
                Ok(())
            }
        }
    }
}

impl Display for RouteStart {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pin(pin) => pin.fmt(f),
            Self::Wire(wire) => wire.fmt(f),
            Self::Constant(constant) => constant.fmt(f),
            Self::Port(port) => port.fmt(f),
        }
    }
}

impl Display for Step {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pin(pin) => pin.fmt(f),
            Self::Port(port) => port.fmt(f),
            Self::Through { site, entry, exit } => write!(f, "through {site} {entry} {exit}"),
            Self::Wire { tile, wire } => {
                if let Some(tile) = tile {
                    write!(f, "{tile} ")?;
                }
                f.write_str(wire)
            }
        }
    }
}

/// The path without the keyword. A step names its tile only when the tile changes.
impl Display for Route {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        self.start.fmt(f)?;
        let mut current = match &self.start {
            RouteStart::Wire(start) => Some(&start.tile),
            RouteStart::Pin(_) | RouteStart::Constant(_) | RouteStart::Port(_) => None,
        };
        for Hop { link, step } in &self.hops {
            write!(f, " {link} ")?;
            match step {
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
    }
}

impl Display for NetStatementKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Outpin(pin) => write!(f, "outpin {pin}"),
            Self::Inpin(pin) => write!(f, "inpin {pin}"),
            Self::Pip(pip) => write!(f, "pip {pip}"),
            Self::Route(route) => write!(f, "route {route}"),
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
            Self::Line(statement) => statement.line.fmt(f),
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

impl Display for NetStatement {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match (&self.kind, &self.comment) {
            (Some(kind), comment) => write!(f, "{kind}{}", after(comment)),
            (None, Some(comment)) => write!(f, "#{comment}"),
            (None, None) => Ok(()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Outpin,
    Inpin,
    Path,
}

/// The statements in the order of version 1: `outpin`, `inpin`, then `pip`. A comment
/// on its own line stays before the statement that follows it, but after the `outpin`.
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

fn write_instance(f: &mut Formatter<'_>, instance: &Instance, indent: &str) -> fmt::Result {
    writeln!(
        f,
        "{indent}inst {} {} at {} {{{}",
        Quoted(&instance.name),
        instance.site_type,
        instance.site,
        after(&instance.comment)
    )?;
    for statement in &instance.statements {
        writeln!(f, "{indent}  {statement}")?;
    }
    writeln!(f, "{indent}}}{}", after(&instance.closing_comment))
}

fn write_net(f: &mut Formatter<'_>, net: &Net, version: Version, indent: &str) -> fmt::Result {
    write!(f, "{indent}net {} ", Quoted(&net.name))?;
    if let Some(constant) = net.constant {
        write!(f, "{constant} ")?;
    }
    if let Some(port) = &net.port {
        write!(f, "{port} ")?;
    }
    if net.fixed {
        f.write_str("fixed ")?;
    }
    writeln!(f, "{{{}", after(&net.comment))?;
    let statements = match version {
        Version::V1 => grouped(&net.statements),
        Version::V2 => net.statements.iter().collect(),
    };
    for statement in statements {
        writeln!(f, "{indent}  {statement}")?;
    }
    writeln!(f, "{indent}}}{}", after(&net.closing_comment))
}

fn write_macro(f: &mut Formatter<'_>, source: &Macro) -> fmt::Result {
    let (name, anchor) = (Quoted(&source.name), Quoted(&source.anchor));
    let comment = after(&source.comment);
    writeln!(f, "macro {name} anchor {anchor} {{{comment}")?;
    for item in &source.items {
        match item {
            MacroItem::Instance(instance) => write_instance(f, instance, "  ")?,
            MacroItem::Net(net) => write_net(f, net, Version::V2, "  ")?,
            MacroItem::Place(place) => writeln!(f, "  {place}{}", after(&place.comment))?,
            MacroItem::Chain(chain) => writeln!(f, "  {chain}{}", after(&chain.comment))?,
            MacroItem::Comment(comment) => writeln!(f, "  #{}", comment.text)?,
        }
    }
    writeln!(f, "}}{}", after(&source.closing_comment))
}

/// FASM++ text that parses to the same design. Version 1 writes the `inpin` statements of
/// a net before its `pip` statements, and a route leaves out a tile that does not change.
/// Items are apart by a blank line, but items of one line next to each other stay together.
impl Display for Design {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut written = false;
        if let Some(header) = &self.header {
            writeln!(
                f,
                "fasmpp {}{}",
                header.version,
                after(&header.version_comment)
            )?;
            writeln!(
                f,
                "design {} part {}{}",
                Quoted(&header.name),
                Quoted(&header.part),
                after(&header.design_comment)
            )?;
            written = true;
        }
        let mut after_line = false;
        for item in &self.items {
            let is_line = !matches!(item, Item::Instance(_) | Item::Net(_) | Item::Macro(_));
            if written && !(is_line && after_line) {
                writeln!(f)?;
            }
            match item {
                Item::Line(statement) => writeln!(f, "{}", statement.line)?,
                Item::Instance(instance) => write_instance(f, instance, "")?,
                Item::Net(net) => write_net(f, net, self.version(), "")?,
                Item::Include(include) => writeln!(f, "{include}{}", after(&include.comment))?,
                Item::Macro(source) => write_macro(f, source)?,
                Item::Place(place) => writeln!(f, "{place}{}", after(&place.comment))?,
                Item::Chain(chain) => writeln!(f, "{chain}{}", after(&chain.comment))?,
                Item::Reserve(reserve) => {
                    writeln!(f, "{}{}", reserve.kind, after(&reserve.comment))?;
                }
            }
            written = true;
            after_line = is_line;
        }
        Ok(())
    }
}
