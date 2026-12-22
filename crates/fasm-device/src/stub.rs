use crate::elaborate::{Alone, Library};
use crate::fault::{Faults, Sources, settled};
use crate::macros::ports_of;
use crate::{DesignError, Device, Fault, PinDirection, hdl_words};
use fasm::{Design, Span};
use indexmap::IndexMap;
use std::iter;

/// A language that a stub can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hdl {
    Verilog,
    /// VHDL-93 or later.
    Vhdl,
}

/// A port, or one bit of a bus.
struct Member<'a> {
    /// `None` for a scalar.
    bit: Option<u32>,
    direction: PinDirection,
    span: Option<&'a Span>,
}

struct HdlPort<'a> {
    name: &'a str,
    direction: PinDirection,
    /// `None` for a scalar.
    width: Option<usize>,
}

/// The bus and the bit of a name such as `a[3]`. Any other name is that of a scalar.
fn bus_and_bit(name: &str) -> (&str, Option<u32>) {
    let split = || {
        let (bus, bit) = name.strip_suffix(']')?.rsplit_once('[')?;
        let number = bit.parse::<u32>().ok()?;
        (!bus.is_empty() && number.to_string() == bit).then_some((bus, Some(number)))
    };
    split().unwrap_or((name, None))
}

/// The port of the macro `source` that `members` make, or a fault and its place.
fn join<'a>(
    source: &str,
    port: &'a str,
    members: &[Member<'a>],
) -> Result<HdlPort<'a>, (Box<Fault>, Option<&'a Span>)> {
    let first = &members[0];
    let (name, bus) = (source.to_owned(), port.to_owned());
    let bits: Vec<_> = members.iter().filter_map(|member| member.bit).collect();
    let of_another_kind = |member: &&Member| member.bit.is_some() != first.bit.is_some();
    if let Some(member) = members.iter().find(of_another_kind) {
        return Err((Fault::ScalarAndBus { name, port: bus }.into(), member.span));
    }
    let of_another_direction = |member: &&Member| member.direction != first.direction;
    if let Some(member) = members.iter().find(of_another_direction) {
        return Err((Fault::MixedBus { name, bus }.into(), member.span));
    }
    let mut expected = (0..).zip(&bits).map(|(bit, _)| bit);
    if let Some(missing) = expected.find(|bit| !bits.contains(bit)) {
        return Err((Fault::BusGap { name, bus, missing }.into(), first.span));
    }
    Ok(HdlPort {
        name: port,
        direction: first.direction,
        width: first.bit.map(|_| bits.len()),
    })
}

fn check_name(name: &str, span: Option<&Span>, faults: &mut Faults<'_>) {
    if name.is_empty() || !name.chars().all(|letter| letter.is_ascii_graphic()) {
        faults.report(Fault::UnwritableHdlName(name.to_owned()), span);
    }
}

/// The ports of a macro in the order of the text, where a bus has the place of its first bit.
fn hdl_ports<'a>(alone: &'a Alone<'a>, faults: &mut Faults<'_>) -> Vec<HdlPort<'a>> {
    let mut members: IndexMap<&str, Vec<Member>> = IndexMap::new();
    for ((net, _), port) in iter::zip(ports_of(alone.source), &alone.ports) {
        let (name, bit) = bus_and_bit(&port.name);
        members.entry(name).or_default().push(Member {
            bit,
            direction: port.direction,
            span: net.span.as_ref(),
        });
    }
    let mut ports = Vec::with_capacity(members.len());
    for (name, members) in &members {
        check_name(name, members[0].span, faults);
        match join(&alone.source.name, name, members) {
            Ok(port) => ports.push(port),
            Err((fault, span)) => faults.report(fault, span),
        }
    }
    ports
}

impl Hdl {
    /// `name`, escaped if the language does not allow it next to `siblings`, which has it too.
    fn identifier(self, name: &str, siblings: &[&str]) -> String {
        let has_only = |others: &str| {
            let is_allowed =
                |letter: char| letter.is_ascii_alphanumeric() || others.contains(letter);
            name.chars().all(is_allowed)
        };
        match self {
            Self::Verilog => {
                let is_plain = !name
                    .starts_with(|first: char| first.is_ascii_digit() || first == '$')
                    && has_only("_$")
                    && !hdl_words::VERILOG.contains(&name);
                match is_plain {
                    true => name.to_owned(),
                    false => format!("\\{name} "),
                }
            }
            Self::Vhdl => {
                let same = |other: &&&str| other.eq_ignore_ascii_case(name);
                let is_plain = name.starts_with(|first: char| first.is_ascii_alphabetic())
                    && has_only("_")
                    && !name.contains("__")
                    && !name.ends_with('_')
                    && !hdl_words::VHDL.iter().any(|word| same(&word))
                    && siblings.iter().filter(same).count() == 1;
                match is_plain {
                    true => name.to_owned(),
                    false => format!("\\{}\\", name.replace('\\', "\\\\")),
                }
            }
        }
    }

    fn port(self, port: &HdlPort<'_>, identifier: &str) -> String {
        let last_bit = port.width.map(|width| width - 1);
        match self {
            Self::Verilog => {
                let direction = match port.direction {
                    PinDirection::Input => "input",
                    PinDirection::Output => "output",
                };
                let range = last_bit.map_or_else(String::new, |last| format!("[{last}:0] "));
                format!("  {direction} {range}{identifier}")
            }
            Self::Vhdl => {
                let direction = match port.direction {
                    PinDirection::Input => "in",
                    PinDirection::Output => "out",
                };
                let range =
                    last_bit.map_or_else(String::new, |last| format!("_vector({last} downto 0)"));
                format!("    {identifier} : {direction} std_logic{range}")
            }
        }
    }

    fn black_box(self, name: &str, ports: &[HdlPort<'_>]) -> String {
        let names: Vec<_> = ports.iter().map(|port| port.name).collect();
        let lines: Vec<_> = (ports.iter())
            .map(|port| self.port(port, &self.identifier(port.name, &names)))
            .collect();
        match self {
            Self::Verilog => {
                let ports = match lines.as_slice() {
                    [] => String::new(),
                    _ => format!("\n{}\n", lines.join(",\n")),
                };
                format!("(* blackbox *)\nmodule {name} ({ports});\nendmodule\n")
            }
            Self::Vhdl => {
                let ports = match lines.as_slice() {
                    [] => String::new(),
                    _ => format!("  port (\n{}\n  );\n", lines.join(";\n")),
                };
                format!(
                    "library ieee;\nuse ieee.std_logic_1164.all;\n\n\
                     entity {name} is\n{ports}end entity;\n\n\
                     architecture stub of {name} is\n  \
                     attribute syn_black_box : boolean;\n  \
                     attribute syn_black_box of stub : architecture is true;\n\
                     begin\nend architecture;\n"
                )
            }
        }
    }
}

/// One black box for each macro of `design`, with its name and its ports. The ports `a[0]` to
/// `a[3]` are the bus `a`. A name that the language does not allow is escaped.
///
/// Fails with the faults of [`elaborate`](crate::elaborate), or if a macro cannot be a black
/// box, such as one with a bus that lacks a bit.
pub fn stub(design: &Design, device: &Device, hdl: Hdl) -> Result<String, DesignError> {
    let macros = Library::read(design, device)?.write_all()?;
    let mut faults = Faults::new(Sources::of(design));
    if macros.is_empty() {
        faults.report(Fault::NoMacros, None);
    }
    let names: Vec<_> = (macros.iter())
        .map(|alone| alone.source.name.as_str())
        .collect();
    let mut boxes = Vec::with_capacity(macros.len());
    for (alone, name) in iter::zip(&macros, &names) {
        check_name(name, alone.source.span.as_ref(), &mut faults);
        let ports = hdl_ports(alone, &mut faults);
        boxes.push(hdl.black_box(&hdl.identifier(name, &names), &ports));
    }
    settled(faults.found)?;
    Ok(boxes.join("\n"))
}
