use crate::Fault;
use crate::fault::{Faults, Named};
use fasm::{
    Chain, Design, Hop, Instance, Item, Macro, MacroItem, Net, NetStatementKind, Placement, Port,
    RouteStart, Span, Step,
};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::iter;

fn names_port(net: &Net) -> bool {
    net.statements.iter().any(|statement| {
        let Some(NetStatementKind::Route(route)) = &statement.kind else {
            return false;
        };
        let is_port = |hop: &Hop| matches!(hop.step, Step::Port(_));
        matches!(route.start, RouteStart::Port(_)) || route.hops.iter().any(is_port)
    })
}

/// The name of the statement in `item` that elaboration writes out, if there is one.
pub(crate) fn macro_statement(item: &Item) -> Option<(&'static str, Option<&Span>)> {
    let (statement, span) = match item {
        Item::Line(_) | Item::Instance(_) | Item::Reserve(_) => return None,
        Item::Net(net) if net.port.is_none() && !names_port(net) => return None,
        Item::Net(net) => ("port", &net.span),
        Item::Include(include) => ("include", &include.span),
        Item::Macro(source) => ("macro", &source.span),
        Item::Place(place) => ("place", &place.span),
        Item::Chain(chain) => ("chain", &chain.span),
    };
    Some((statement, span.as_ref()))
}

/// A statement of a design or of a macro.
#[derive(Clone, Copy)]
pub(crate) enum Part<'a> {
    Instance(&'a Instance),
    Net(&'a Net),
    Place(&'a Placement),
    Chain(&'a Chain),
    /// One that stays as it is.
    Kept(&'a Item),
}

fn parts_of_design(design: &Design) -> Vec<Part<'_>> {
    let parts = design.all_items().filter_map(|item| match item {
        Item::Line(_) | Item::Reserve(_) => Some(Part::Kept(item)),
        Item::Instance(instance) => Some(Part::Instance(instance)),
        Item::Net(net) => Some(Part::Net(net)),
        Item::Place(place) => Some(Part::Place(place)),
        Item::Chain(chain) => Some(Part::Chain(chain)),
        Item::Macro(_) | Item::Include(_) => None,
    });
    parts.collect()
}

pub(crate) fn parts_of_macro(source: &Macro) -> Vec<Part<'_>> {
    let parts = source.items.iter().filter_map(|item| match item {
        MacroItem::Instance(instance) => Some(Part::Instance(instance)),
        MacroItem::Net(net) => Some(Part::Net(net)),
        MacroItem::Place(place) => Some(Part::Place(place)),
        MacroItem::Chain(chain) => Some(Part::Chain(chain)),
        MacroItem::Comment(_) => None,
    });
    parts.collect()
}

pub(crate) fn ports_of(source: &Macro) -> impl Iterator<Item = (&Net, &Port)> {
    source.items.iter().filter_map(|item| match item {
        MacroItem::Net(net) => net.port.as_ref().map(|port| (net, port)),
        _ => None,
    })
}

pub(crate) fn instances_of(source: &Macro) -> impl Iterator<Item = &Instance> {
    source.items.iter().filter_map(|item| match item {
        MacroItem::Instance(instance) => Some(instance),
        _ => None,
    })
}

pub(crate) fn anchor_of(source: &Macro) -> Option<&Instance> {
    instances_of(source).find(|instance| instance.name == source.anchor)
}

/// The names of the copies that `place` makes.
pub(crate) fn copy_names(place: &Placement) -> Vec<String> {
    match place.sites.len() {
        1 => vec![place.name.clone()],
        count => (0..count)
            .map(|index| format!("{}[{index}]", place.name))
            .collect(),
    }
}

/// The names of one kind in a design or a macro, and where the first one of each is.
struct Names<'a> {
    kind: Named,
    first: HashMap<String, Option<&'a Span>>,
}

impl<'a> Names<'a> {
    fn new(kind: Named) -> Self {
        Self {
            kind,
            first: HashMap::new(),
        }
    }

    /// Returns whether `name` is new, and reports it if not.
    fn add(&mut self, name: String, span: Option<&'a Span>, faults: &mut Faults<'a>) -> bool {
        let entry = match self.first.entry(name) {
            Entry::Vacant(entry) => {
                entry.insert(span);
                return true;
            }
            Entry::Occupied(entry) => entry,
        };
        let fault = Fault::DeclaredTwice {
            kind: self.kind,
            name: entry.key().clone(),
            other: entry.get().map(|span| faults.sources.locate(span)),
        };
        faults.report(fault, span);
        false
    }
}

/// How far the search for cycles is with a macro.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    Open,
    Done,
}

/// The macros of a design. None of them places itself.
pub(crate) struct Macros<'a> {
    by_name: HashMap<&'a str, &'a Macro>,
    /// In the order of the text.
    pub(crate) sources: Vec<&'a Macro>,
    /// The parts of the design itself.
    pub(crate) top: Vec<Part<'a>>,
    /// The parts of each macro that nothing places.
    pub(crate) unplaced: Vec<Vec<Part<'a>>>,
}

impl<'a> Macros<'a> {
    /// Finds the macros and checks the names that the design and its macros state. Returns
    /// `None` if a fault leaves nothing to write out.
    pub(crate) fn read(design: &'a Design, faults: &mut Faults<'a>) -> Option<Self> {
        for item in design.all_items() {
            if let Item::Include(include) = item
                && include.included.is_none()
            {
                let path = include.path.clone();
                faults.report(Fault::UnreadInclude { path }, include.span.as_ref());
            }
        }
        if !faults.found.is_empty() {
            return None;
        }
        let sources = design.all_items().filter_map(|item| match item {
            Item::Macro(source) => Some(source),
            _ => None,
        });
        let sources: Vec<_> = sources.collect();
        let mut names = Names::new(Named::Macro);
        let mut macros = Self {
            by_name: HashMap::new(),
            sources,
            top: parts_of_design(design),
            unplaced: Vec::new(),
        };
        for source in &macros.sources {
            if names.add(source.name.clone(), source.span.as_ref(), faults) {
                macros.by_name.insert(&source.name, source);
            }
        }
        let bodies: Vec<_> = (macros.sources.iter())
            .map(|source| parts_of_macro(source))
            .collect();
        macros.check_design(faults);
        for (source, parts) in iter::zip(&macros.sources, &bodies) {
            macros.check_places(parts, faults);
            check_macro(source, faults);
        }
        if macros.has_cycles(faults) {
            return None;
        }
        let placed: HashSet<_> = (iter::once(&macros.top).chain(&bodies).flatten())
            .filter_map(|part| match part {
                Part::Place(place) => Some(place.macro_name.as_str()),
                _ => None,
            })
            .collect();
        macros.unplaced = (iter::zip(&macros.sources, bodies))
            .filter(|(source, _)| !placed.contains(source.name.as_str()))
            .map(|(_, parts)| parts)
            .collect();
        Some(macros)
    }

    pub(crate) fn get(&self, name: &str) -> Option<&'a Macro> {
        self.by_name.get(name).copied()
    }

    pub(crate) fn unknown(&self, name: &str) -> Fault {
        let mut known: Vec<_> = self.by_name.keys().map(|&name| name.to_owned()).collect();
        known.sort_unstable();
        Fault::UnknownMacro {
            name: name.to_owned(),
            known,
        }
    }

    fn check_design(&self, faults: &mut Faults<'a>) {
        self.check_places(&self.top, faults);
        for part in &self.top {
            if let Part::Net(net) = part
                && let Some(port) = &net.port
            {
                let fault = Fault::PortOutsideMacro {
                    net: net.name.clone(),
                    port: port.name.clone(),
                };
                faults.report(fault, net.span.as_ref());
            }
        }
    }

    fn check_places(&self, parts: &[Part<'a>], faults: &mut Faults<'a>) {
        let mut names = Names::new(Named::Copy);
        for part in parts {
            let Part::Place(place) = part else {
                continue;
            };
            let span = place.span.as_ref();
            (copy_names(place).into_iter()).all(|name| names.add(name, span, faults));
            if self.get(&place.macro_name).is_none() {
                faults.report(self.unknown(&place.macro_name), span);
            }
        }
    }

    /// Reports each `place` that makes a macro place itself.
    fn has_cycles(&self, faults: &mut Faults<'a>) -> bool {
        let before = faults.found.len();
        let mut visits = HashMap::new();
        for source in &self.sources {
            self.find_cycles(source, &mut visits, &mut Vec::new(), faults);
        }
        faults.found.len() > before
    }

    /// `path` has the macros that lead to `source`.
    fn find_cycles(
        &self,
        source: &'a Macro,
        visits: &mut HashMap<&'a str, Visit>,
        path: &mut Vec<&'a str>,
        faults: &mut Faults<'a>,
    ) {
        if visits.contains_key(source.name.as_str()) {
            return;
        }
        visits.insert(&source.name, Visit::Open);
        path.push(&source.name);
        for part in parts_of_macro(source) {
            let Part::Place(place) = part else {
                continue;
            };
            let name = place.macro_name.as_str();
            if visits.get(name) == Some(&Visit::Open) {
                let open = path.iter().skip_while(|&&open| open != name).copied();
                let chain = open.chain([name]).map(str::to_owned).collect();
                faults.report(Fault::MacroCycle(chain), place.span.as_ref());
            } else if let Some(next) = self.get(name) {
                self.find_cycles(next, visits, path, faults);
            }
        }
        path.pop();
        visits.insert(&source.name, Visit::Done);
    }
}

fn check_macro<'a>(source: &'a Macro, faults: &mut Faults<'a>) {
    let mut names = Names::new(Named::Port);
    for (net, port) in ports_of(source) {
        names.add(port.name.clone(), net.span.as_ref(), faults);
    }
    if anchor_of(source).is_none() {
        let known = instances_of(source).map(|instance| instance.name.clone());
        let fault = Fault::UnknownAnchor {
            name: source.name.clone(),
            anchor: source.anchor.clone(),
            known: known.collect(),
        };
        faults.report(fault, source.span.as_ref());
    }
}
