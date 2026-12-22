use crate::design::{
    Constant, Design, Expression, Instance, InstanceStatement, Item, Lut, Net, NetStatement,
    NetStatementKind, Pin, PipName, Route, RouteStart, Setting, SettingValue, Step, Version,
    WireName,
};
use crate::design_parser::is_name;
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

impl Display for RouteStart {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pin(pin) => pin.fmt(f),
            Self::Wire(wire) => wire.fmt(f),
            Self::Constant(constant) => constant.fmt(f),
        }
    }
}

/// The path without the keyword. A step names its tile only when the tile changes.
impl Display for Route {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        self.start.fmt(f)?;
        let mut current = match &self.start {
            RouteStart::Wire(start) => Some(&start.tile),
            RouteStart::Pin(_) | RouteStart::Constant(_) => None,
        };
        for step in &self.steps {
            f.write_str(" -> ")?;
            match step {
                Step::Pin(pin) => pin.fmt(f)?,
                Step::Through { site, entry, exit } => write!(f, "through {site} {entry} {exit}")?,
                Step::Wire { tile, wire } => {
                    if let Some(tile) = tile
                        && current != Some(tile)
                    {
                        write!(f, "{tile} ")?;
                        current = Some(tile);
                    }
                    f.write_str(wire)?;
                }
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
            Self::Setting(setting) => write!(f, "{setting}{}", after(&setting.comment)),
            Self::Lut(lut) => write!(f, "{lut}{}", after(&lut.comment)),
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

fn write_instance(f: &mut Formatter<'_>, instance: &Instance) -> fmt::Result {
    writeln!(
        f,
        "inst {} {} at {} {{{}",
        Quoted(&instance.name),
        instance.site_type,
        instance.site,
        after(&instance.comment)
    )?;
    for statement in &instance.statements {
        writeln!(f, "  {statement}")?;
    }
    writeln!(f, "}}{}", after(&instance.closing_comment))
}

fn write_net(f: &mut Formatter<'_>, net: &Net, version: Version) -> fmt::Result {
    write!(f, "net {} ", Quoted(&net.name))?;
    if let Some(constant) = net.constant {
        write!(f, "{constant} ")?;
    }
    writeln!(f, "{{{}", after(&net.comment))?;
    let statements = match version {
        Version::V1 => grouped(&net.statements),
        Version::V2 => net.statements.iter().collect(),
    };
    for statement in statements {
        writeln!(f, "  {statement}")?;
    }
    writeln!(f, "}}{}", after(&net.closing_comment))
}

/// FASM++ text that parses to the same design. Version 1 writes the `inpin` statements of
/// a net before its `pip` statements, and a route leaves out a tile that does not change.
/// Items are apart by a blank line, but lines next to each other stay together.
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
            let is_line = matches!(item, Item::Line(_));
            if written && !(is_line && after_line) {
                writeln!(f)?;
            }
            match item {
                Item::Line(statement) => writeln!(f, "{}", statement.line)?,
                Item::Instance(instance) => write_instance(f, instance)?,
                Item::Net(net) => write_net(f, net, self.version())?,
            }
            written = true;
            after_line = is_line;
        }
        Ok(())
    }
}
