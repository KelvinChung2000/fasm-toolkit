use crate::design::{
    Constant, Design, Header, Instance, InstanceStatement, Item, Net, NetStatement,
    NetStatementKind, Pin, PipName, SettingValue, Version, WireName,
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

pub(crate) struct Quoted<'a>(pub(crate) &'a str);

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

fn starts_plain(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$')
}

/// Whether `name` needs no quotes in a fault. Its brackets are in pairs.
fn is_plain(name: &str) -> bool {
    let depth = name.bytes().try_fold(0_usize, |depth, byte| match byte {
        b'[' => Some(depth + 1),
        b']' => depth.checked_sub(1),
        b'.' | b'/' => Some(depth),
        _ => starts_plain(byte).then_some(depth),
    });
    name.bytes().next().is_some_and(starts_plain) && depth == Some(0)
}

/// `name`, in quotes only if it needs them.
fn chosen(name: &str, is_plain: bool) -> impl Display {
    fmt::from_fn(move |f| match is_plain {
        true => f.write_str(name),
        false => Quoted(name).fmt(f),
    })
}

impl Display for Pin {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let Self { instance, name } = self;
        let instance = chosen(instance, is_plain(instance));
        let name = chosen(name, is_plain(name) && !name.contains(['.', '/']));
        write!(f, "{instance}.{name}")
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

fn after(comment: &Option<String>) -> impl Display {
    fmt::from_fn(move |f| match comment {
        Some(comment) => write!(f, " #{comment}"),
        None => Ok(()),
    })
}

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
        Some(NetStatementKind::Route(_)) => return Err(fmt::Error),
        None => {
            let hash = if statement.comment.is_some() { "#" } else { "" };
            let comment = statement.comment.as_deref().unwrap_or_default();
            return writeln!(f, "{hash}{comment}");
        }
    }
    writeln!(f, "{}", after(&statement.comment))
}

fn write_net(f: &mut Formatter<'_>, net: &Net) -> fmt::Result {
    write!(f, "net {} ", Quoted(&net.name))?;
    if let Some(constant) = net.constant {
        write!(f, "{} ", constant.keyword())?;
    }
    writeln!(f, "{{{}", after(&net.comment))?;
    for statement in grouped(&net.statements) {
        f.write_str("  ")?;
        write_statement(f, statement)?;
    }
    writeln!(f, "}}{}", after(&net.closing_comment))
}

fn write_instance(f: &mut Formatter<'_>, instance: &Instance) -> fmt::Result {
    let Instance {
        name, kind, site, ..
    } = instance;
    let comment = after(&instance.comment);
    writeln!(f, "inst {} {kind} at {site} {{{comment}", Quoted(name))?;
    for statement in &instance.statements {
        match statement {
            InstanceStatement::Line(statement) => writeln!(f, "  {}", statement.line)?,
            InstanceStatement::Setting(_) | InstanceStatement::Lut(_) => return Err(fmt::Error),
        }
    }
    writeln!(f, "}}{}", after(&instance.closing_comment))
}

fn write_header(f: &mut Formatter<'_>, header: &Header) -> fmt::Result {
    if header.version == Version::V2 {
        return Err(fmt::Error);
    }
    writeln!(f, "fasmpp 1{}", after(&header.version_comment))?;
    let (name, part) = (Quoted(&header.name), Quoted(&header.part));
    let comment = after(&header.design_comment);
    writeln!(f, "design {name} part {part}{comment}")
}

/// FASM or FASM++ version 1 that parses to the same design. The `inpin` statements of a net are
/// before its `pip` statements. Fails for version 2 and for one of the
/// [`newer_parts`](Design::newer_parts).
impl Display for Design {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if let Some(header) = &self.header {
            write_header(f, header)?;
        }
        let mut before: Option<&Item> = None;
        for item in &self.items {
            let are_lines = matches!((before, item), (Some(Item::Line(_)), Item::Line(_)));
            if !are_lines && (before.is_some() || self.header.is_some()) {
                writeln!(f)?;
            }
            match item {
                Item::Line(statement) => writeln!(f, "{}", statement.line)?,
                Item::Instance(instance) => write_instance(f, instance)?,
                Item::Net(net) => write_net(f, net)?,
                Item::Prohibit(_) => return Err(fmt::Error),
            }
            before = Some(item);
        }
        Ok(())
    }
}
