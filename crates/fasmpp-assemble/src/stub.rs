use crate::hdl_words;
use crate::macros::{places, ports};
use fasmpp::language::{Expression, LoadedProgram};
use fasmpp_elaborate::{DesignError, Fault};
use himbaechel_device::{Device, PinDirection};
use indexmap::IndexMap;
use itertools::Itertools;
use std::iter;

/// A language that a stub can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hdl {
    Verilog,
    /// VHDL-93 or later.
    Vhdl,
}

struct HdlPort {
    name: String,
    direction: PinDirection,
    /// `None` for a scalar.
    width: Option<usize>,
}

/// A port, or one bit of a bus.
struct Member {
    name: String,
    bit: Option<(String, i64)>,
    direction: PinDirection,
}

/// The port that the `members` of a bus make, in the order of their numbers.
fn bus(
    source: &str,
    name: String,
    members: &[(i64, PinDirection)],
) -> Result<HdlPort, DesignError> {
    let (_, direction) = members[0];
    let source = source.to_owned();
    if members.iter().any(|(_, other)| *other != direction) {
        let (name, bus) = (source, name);
        return Err(Fault::MixedBus { name, bus }.into());
    }
    let expected = (0..).zip(members).find(|(bit, (found, _))| bit != found);
    if let Some((missing, _)) = expected {
        let (name, bus) = (source, name);
        return Err(Fault::BusGap { name, bus, missing }.into());
    }
    Ok(HdlPort {
        name,
        direction,
        width: Some(members.len()),
    })
}

/// The ports of a macro in the order of the text, where a bus has the place of its first bit.
fn hdl_ports(source: &str, members: Vec<Member>) -> Result<Vec<HdlPort>, DesignError> {
    let mut ports = Vec::with_capacity(members.len());
    let mut members = members.into_iter().peekable();
    while let Some(Member {
        name,
        bit,
        direction,
    }) = members.next()
    {
        ports.push(match bit {
            None => HdlPort {
                name,
                direction,
                width: None,
            },
            Some((of, first)) => {
                let is_same = |other: &Member| {
                    let bit = other.bit.as_ref();
                    bit.is_some_and(|(other, _)| *other == of)
                };
                let mut bits = vec![(first, direction)];
                while let Some(Member {
                    bit: Some((_, bit)),
                    direction,
                    ..
                }) = members.next_if(is_same)
                {
                    bits.push((bit, direction));
                }
                bus(source, of, &bits)?
            }
        });
    }
    Ok(ports)
}

fn check_name(name: &str) -> Result<(), DesignError> {
    if name.is_empty() || !name.chars().all(|letter| letter.is_ascii_graphic()) {
        return Err(Fault::UnwritableHdlName(name.to_owned()).into());
    }
    Ok(())
}

/// The name of the black box for a macro. `column<stage, 4>` gives `column_stage_4`.
fn black_box_name(expression: &str) -> String {
    let is_other = |letter: char| !letter.is_ascii_alphanumeric() && letter != '_';
    let mut parts = expression.split(is_other).filter(|part| !part.is_empty());
    parts.join("_")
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

    fn port(self, port: &HdlPort, identifier: &str) -> String {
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

    fn black_box(self, name: &str, ports: &[HdlPort]) -> String {
        let names: Vec<_> = ports.iter().map(|port| port.name.as_str()).collect();
        let lines: Vec<_> = (ports.iter())
            .map(|port| self.port(port, &self.identifier(&port.name, &names)))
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

/// One black box for each macro in `macros`, such as `column<stage, 4>`, which gives
/// `column_stage_4`. Its ports are the names in the body of the macro for a pin or a wire that a
/// net outside can join. The names `a[0]` to `a[3]` are the bus `a`. A name that the language
/// does not allow is escaped.
///
/// Fails if a macro fits at no Bel, or has a bus that lacks a bit.
pub fn stub(
    program: &LoadedProgram,
    macros: &[Expression],
    device: &Device,
    hdl: Hdl,
) -> Result<String, DesignError> {
    let mut sources: IndexMap<String, String> = IndexMap::new();
    for source in macros {
        let second = source.to_string();
        let name = black_box_name(&second);
        check_name(&name)?;
        if let Some(first) = sources.insert(name.clone(), second.clone()) {
            return Err(Fault::SameBlackBox {
                name,
                first,
                second,
            }
            .into());
        }
    }
    let names: Vec<_> = sources.keys().map(String::as_str).collect();
    let mut boxes = Vec::with_capacity(macros.len());
    for (source, (name, text)) in iter::zip(macros, &sources) {
        let members = places(program, source, device, 1, |_, placed, checked| {
            let ports = ports(placed, checked, device).into_iter();
            let members = ports.map(|(end, direction)| Member {
                name: end.name.clone(),
                bit: end.bit.clone(),
                direction,
            });
            members.collect::<Vec<_>>()
        })?;
        let members = members.into_iter().next().expect("the macro fits at a Bel");
        let ports = hdl_ports(text, members)?;
        for port in &ports {
            check_name(&port.name)?;
        }
        boxes.push(hdl.black_box(&hdl.identifier(name, &names), &ports));
    }
    Ok(boxes.join("\n"))
}
