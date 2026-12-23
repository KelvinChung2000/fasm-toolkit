use crate::elaborate::ByAddress;
use crate::fault::{Faults, Named};
use crate::layout::{Layout, Sites, copy_names, is_array};
use crate::{Device, Fault};
use fasm::{
    Chain, Design, Imported, Instance, Item, Macro, MacroItem, Net, NetStatementKind, Place, Port,
    Span, Step, Version,
};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::iter;

fn has_ends(net: &Net) -> bool {
    net.statements.iter().any(|statement| {
        matches!(&statement.kind, Some(NetStatementKind::Route(route))
            if route.hops.iter().any(|hop| matches!(hop.step, Step::Ends(_))))
    })
}

/// The statement in `item` that elaboration writes out, if there is one.
pub(crate) fn macro_statement<'a>(
    item: &'a Item,
    version: Version,
    device: &Device,
) -> Option<(&'static str, Option<&'a Span>)> {
    let (statement, span) = match item {
        Item::Line(_) | Item::Reserve(_) => return None,
        Item::Instance(Instance {
            place, kind, span, ..
        }) => match place {
            Place::Sites(_) => ("inst NAME = MACRO([SITE])", span),
            Place::Steps(_) => ("inst NAME = TYPE<STEP>(START)", span),
            Place::Site(_) if version == Version::V1 || device.has_site_type(kind) => return None,
            Place::Site(_) => ("inst NAME = MACRO(SITE)", span),
        },
        Item::Net(net) if net.port.is_some() => ("port", &net.span),
        Item::Net(net) if has_ends(net) => ("~> [END, END]", &net.span),
        Item::Net(_) => return None,
        Item::Import(import) => ("import", &import.span),
        Item::Macro(source) => ("macro", &source.span),
        Item::Chain(chain) => ("chain", &chain.span),
    };
    Some((statement, span.as_ref()))
}

/// What the text puts after the `=` of an instance.
#[derive(Clone, Copy)]
pub(crate) enum Kind<'a> {
    SiteType,
    Macro(&'a Macro),
    /// Neither, which is a fault.
    Unknown,
}

/// An instance, with what its names refer to.
pub(crate) struct Placed<'a> {
    pub(crate) instance: &'a Instance,
    /// What the names of its file start with.
    prefix: &'a str,
    pub(crate) kind: Kind<'a>,
    pub(crate) sites: Sites,
}

impl Placed<'_> {
    pub(crate) fn names(&self) -> Vec<String> {
        copy_names(self.instance, self.sites.len())
    }
}

/// A statement of a design or of a macro.
pub(crate) enum Part<'a> {
    Instance(Placed<'a>),
    Net(&'a Net),
    Chain(&'a Chain),
    /// One that stays as it is.
    Kept(&'a Item),
}

pub(crate) fn ports_of(source: &Macro) -> impl Iterator<Item = (&Net, &Port)> {
    source.items.iter().filter_map(|item| match item {
        MacroItem::Net(net) => net.port.as_ref().map(|port| (net, port)),
        _ => None,
    })
}

fn instances<'p, 'a>(parts: &'p [Part<'a>]) -> impl Iterator<Item = &'p Placed<'a>> {
    parts.iter().filter_map(|part| match part {
        Part::Instance(placed) => Some(placed),
        _ => None,
    })
}

/// The names of a design or a macro, and where the first one of each is.
#[derive(Default)]
struct Names<'a> {
    first: HashMap<String, (Named, Option<&'a Span>)>,
}

impl<'a> Names<'a> {
    /// Returns whether `name` is new, and reports it if not. Two instances of site types are for
    /// [`check`](crate::compile::check) to report.
    fn add(
        &mut self,
        kind: Named,
        name: String,
        span: Option<&'a Span>,
        faults: &mut Faults<'a>,
    ) -> bool {
        let entry = match self.first.entry(name) {
            Entry::Vacant(entry) => {
                entry.insert((kind, span));
                return true;
            }
            Entry::Occupied(entry) => entry,
        };
        let (other_kind, other) = *entry.get();
        if (kind, other_kind) == (Named::Instance, Named::Instance) {
            return false;
        }
        let fault = Fault::DeclaredTwice {
            kind: if kind == other_kind {
                kind
            } else {
                Named::Instance
            },
            name: entry.key().clone(),
            other: other.map(|span| faults.sources.locate(span)),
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
    bodies: HashMap<ByAddress<'a, Macro>, Vec<Part<'a>>>,
    /// The macros that nothing places.
    pub(crate) unplaced: Vec<&'a Macro>,
}

fn prefix_of(file: Option<&Imported>) -> &str {
    file.map_or("", |file| &file.prefix)
}

impl<'a> Macros<'a> {
    /// Finds the macros and checks the names that the design and its macros state. Returns
    /// `None` if a fault leaves nothing to write out.
    pub(crate) fn read(
        design: &'a Design,
        device: &Device,
        faults: &mut Faults<'a>,
    ) -> Option<Self> {
        for item in design.all_items() {
            if let Item::Import(import) = item
                && import.imported.is_none()
            {
                let path = import.path.clone();
                faults.report(Fault::UnreadImport { path }, import.span.as_ref());
            }
        }
        if !faults.found.is_empty() {
            return None;
        }
        let sources = design
            .items_by_file()
            .filter_map(|(file, item)| match item {
                Item::Macro(source) => Some((prefix_of(file), source)),
                _ => None,
            });
        let sources: Vec<_> = sources.collect();
        let mut macros = Self {
            by_name: HashMap::new(),
            sources: sources.iter().map(|&(_, source)| source).collect(),
            top: Vec::new(),
            bodies: HashMap::new(),
            unplaced: Vec::new(),
        };
        let mut names = Names::default();
        for &(prefix, source) in &sources {
            let span = source.span.as_ref();
            if device.has_site_type(&source.name[prefix.len()..]) {
                let name = source.name[prefix.len()..].to_owned();
                faults.report(Fault::MacroIsSiteType(name), span);
            }
            if names.add(Named::Macro, source.name.clone(), span, faults) {
                macros.by_name.insert(&source.name, source);
            }
        }
        macros.top = macros.parts_of_design(design, device);
        macros.bodies = (sources.iter())
            .map(|&(prefix, source)| {
                let parts = macros.parts_of_macro(source, prefix, device);
                (ByAddress(source), parts)
            })
            .collect();
        macros.check_design(faults);
        for &(_, source) in &sources {
            macros.check_instances(macros.body(source), faults);
            macros.check_macro(source, faults);
        }
        if macros.has_cycles(faults) {
            return None;
        }
        let placed: HashSet<_> = (iter::once(&macros.top).chain(macros.bodies.values()))
            .flat_map(|parts| instances(parts))
            .filter_map(|placed| match placed.kind {
                Kind::Macro(source) => Some(ByAddress(source)),
                Kind::SiteType | Kind::Unknown => None,
            })
            .collect();
        macros.unplaced = (macros.sources.iter().copied())
            .filter(|source| !placed.contains(&ByAddress(source)))
            .collect();
        Some(macros)
    }

    fn placed(
        &self,
        instance: &'a Instance,
        prefix: &'a str,
        layout: &mut Layout,
        device: &Device,
    ) -> Part<'a> {
        let kind = if device.has_site_type(&instance.kind) {
            Kind::SiteType
        } else {
            (self.by_name.get(&*format!("{prefix}{}", instance.kind)))
                .map_or(Kind::Unknown, |source| Kind::Macro(source))
        };
        Part::Instance(Placed {
            instance,
            prefix,
            kind,
            sites: layout.add(instance, prefix, device),
        })
    }

    fn parts_of_design(&self, design: &'a Design, device: &Device) -> Vec<Part<'a>> {
        let mut layouts: HashMap<_, Layout> = HashMap::new();
        let parts = design
            .items_by_file()
            .filter_map(|(file, item)| match item {
                Item::Line(_) | Item::Reserve(_) => Some(Part::Kept(item)),
                Item::Instance(instance) => {
                    let layout = layouts.entry(file.map(ByAddress)).or_default();
                    Some(self.placed(instance, prefix_of(file), layout, device))
                }
                Item::Net(net) => Some(Part::Net(net)),
                Item::Chain(chain) => Some(Part::Chain(chain)),
                Item::Macro(_) | Item::Import(_) => None,
            });
        parts.collect()
    }

    /// The names of the instances in a macro have no prefix, but those of the macros have.
    fn parts_of_macro(&self, source: &'a Macro, prefix: &'a str, device: &Device) -> Vec<Part<'a>> {
        let mut layout = Layout::default();
        let parts = source.items.iter().filter_map(|item| match item {
            MacroItem::Instance(instance) => {
                Some(self.placed(instance, prefix, &mut layout, device))
            }
            MacroItem::Net(net) => Some(Part::Net(net)),
            MacroItem::Chain(chain) => Some(Part::Chain(chain)),
            MacroItem::Comment(_) => None,
        });
        parts.collect()
    }

    pub(crate) fn get(&self, name: &str) -> Option<&'a Macro> {
        self.by_name.get(name).copied()
    }

    pub(crate) fn body(&self, source: &'a Macro) -> &[Part<'a>] {
        &self.bodies[&ByAddress(source)]
    }

    /// The instance that a copy of `source` is placed by.
    pub(crate) fn anchor(&self, source: &'a Macro) -> Option<&Placed<'a>> {
        instances(self.body(source)).find(|placed| placed.instance.name == source.anchor)
    }

    /// The macros that a file whose names start with `prefix` can use, as it writes them.
    fn known(&self, prefix: &str) -> Vec<String> {
        let mut known: Vec<_> = (self.by_name.keys())
            .filter_map(|name| name.strip_prefix(prefix))
            .map(str::to_owned)
            .collect();
        known.sort_unstable();
        known
    }

    pub(crate) fn unknown(&self, name: &str) -> Fault {
        Fault::UnknownMacro {
            name: name.to_owned(),
            known: self.known(""),
        }
    }

    fn check_design(&self, faults: &mut Faults<'a>) {
        self.check_instances(&self.top, faults);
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

    fn check_instances(&self, parts: &[Part<'a>], faults: &mut Faults<'a>) {
        let mut names = Names::default();
        for placed in instances(parts) {
            let Instance {
                name,
                kind,
                place,
                statements,
                span,
                ..
            } = placed.instance;
            let (name, kind, span) = (name.clone(), kind.clone(), span.as_ref());
            let named = match placed.kind {
                Kind::SiteType => Named::Instance,
                Kind::Macro(_) | Kind::Unknown => Named::Copy,
            };
            let base = is_array(place).then(|| name.clone());
            (base.into_iter().chain(placed.names()))
                .all(|name| names.add(named, name, span, faults));
            match placed.kind {
                Kind::SiteType if is_array(place) => {
                    faults.report(Fault::ArrayOfSites { name, kind }, span);
                }
                Kind::Macro(_) if !statements.is_empty() => {
                    faults.report(Fault::CopyWithBody { name, kind }, span);
                }
                Kind::Unknown => {
                    let known = self.known(placed.prefix);
                    faults.report(Fault::UnknownKind { name: kind, known }, span);
                }
                Kind::SiteType | Kind::Macro(_) => {}
            }
        }
    }

    fn check_macro(&self, source: &'a Macro, faults: &mut Faults<'a>) {
        let mut names = Names::default();
        for (net, port) in ports_of(source) {
            names.add(Named::Port, port.name.clone(), net.span.as_ref(), faults);
        }
        if self.anchor(source).is_none() {
            let known = instances(self.body(source)).map(|placed| placed.instance.name.clone());
            let fault = Fault::UnknownAnchor {
                name: source.name.clone(),
                anchor: source.anchor.clone(),
                known: known.collect(),
            };
            faults.report(fault, source.span.as_ref());
        }
    }

    /// Reports each `inst` that makes a macro place itself.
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
        visits: &mut HashMap<ByAddress<'a, Macro>, Visit>,
        path: &mut Vec<&'a Macro>,
        faults: &mut Faults<'a>,
    ) {
        let place = ByAddress(source);
        if visits.contains_key(&place) {
            return;
        }
        visits.insert(place, Visit::Open);
        path.push(source);
        for placed in instances(self.body(source)) {
            let Kind::Macro(next) = placed.kind else {
                continue;
            };
            if visits.get(&ByAddress(next)) == Some(&Visit::Open) {
                let open = path.iter().skip_while(|open| !std::ptr::eq(**open, next));
                let chain = open.copied().chain([next]).map(|open| open.name.clone());
                let fault = Fault::MacroCycle(chain.collect());
                faults.report(fault, placed.instance.span.as_ref());
            } else {
                self.find_cycles(next, visits, path, faults);
            }
        }
        path.pop();
        visits.insert(place, Visit::Done);
    }
}
