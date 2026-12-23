use crate::compile::{Checked, RoutedNet, check};
use crate::device::FeatureId;
use crate::elaborate::{ByAddress, expand};
use crate::fault::{Faults, Sources, settled};
use crate::flat::{Driver, ELABORATED, Placement, same_value, site_of};
use crate::macros::macro_statement;
use crate::route_writer::{Written, routes};
use crate::{DesignError, Device, Fault, NodeId, SettingKind, SiteId, WireId};
use fasm::{
    Address, Design, Header, Import, Instance, InstanceStatement, Item, Line, LineStatement, Lut,
    Net, NetStatement, NetStatementKind, Number, Pin, RouteStart, SetFeature, Setting,
    SettingValue, Step, Value, ValueFormat, Version,
};
use num_bigint::BigUint;
use rustc_hash::FxHashMap;
use std::collections::{HashMap, HashSet};
use std::iter;

/// The FASM++ 2 form of `design`, which compiles to the same bits. Each path of a net becomes
/// one statement, and a line of an instance becomes a setting if one says the same.
///
/// Comments stay, and an imported file stays as it is. Fails with every fault that `design` has
/// by the rules of version 2, and for macros and copies outside an imported file.
pub fn upgrade(design: &Design, device: &Device) -> Result<Design, DesignError> {
    let Some(header) = &design.header else {
        return Err(Fault::NoHeader.into());
    };
    let mut faults = Faults::new(Sources::of(design));
    let own = (design.items.iter()).filter(|item| !matches!(item, Item::Import(_)));
    let version = design.version();
    for (statement, span) in own.filter_map(|item| macro_statement(item, version, device)) {
        faults.report(Fault::NeedsElaboration { statement }, span);
    }
    settled(faults.found)?;
    let elaborated = expand(design, device)?;
    let checked = check(&elaborated, device, Version::V2, drop)?.closed()?;
    let Checked {
        placement, nets, ..
    } = checked;
    let upgrader = Upgrader {
        device,
        placement,
        uses: uses(&elaborated.design, device),
    };
    let sources = elaborated.sources.iter().map(|&net| ByAddress(net));
    let routed: HashMap<_, _> = iter::zip(sources, &nets).collect();
    let items = (design.items.iter())
        .map(|item| match item {
            Item::Line(statement) => Item::Line(unplaced(statement)),
            Item::Instance(instance) => Item::Instance(upgrader.instance(instance)),
            Item::Net(net) => {
                let routed = routed.get(&ByAddress(net));
                let routed = routed.expect("a design without faults has every net");
                Item::Net(upgrader.net(net, routed))
            }
            Item::Reserve(_) | Item::Prohibit(_) => item.clone(),
            Item::Import(import) => Item::Import(Import {
                span: None,
                ..import.clone()
            }),
            Item::Macro(_) => {
                unreachable!("macros are faults")
            }
        })
        .collect();
    Ok(Design {
        header: Some(Header {
            version: Version::V2,
            span: None,
            ..header.clone()
        }),
        items,
        files: design.files.clone(),
        copies: Vec::new(),
    })
}

struct Upgrader<'a> {
    device: &'a Device,
    placement: Placement<'a>,
    /// The number of lines that set bits of each feature.
    uses: FxHashMap<FeatureId, usize>,
}

/// The comments that go with a statement of the upgraded net.
#[derive(Default)]
struct Comments {
    before: Vec<String>,
    after: Option<String>,
}

/// The statement without its place in the old text.
fn unplaced(statement: &LineStatement) -> LineStatement {
    statement.line.clone().into()
}

fn uses(design: &Design, device: &Device) -> FxHashMap<FeatureId, usize> {
    let mut uses = FxHashMap::default();
    let mut count = |feature: &SetFeature| {
        let feature = device.find_feature(feature).expect(CHECKED);
        *uses.entry(feature).or_insert(0) += 1;
    };
    for item in &design.items {
        match item {
            Item::Line(statement) => {
                statement.line.set_feature.iter().for_each(&mut count);
            }
            Item::Instance(instance) => {
                let site = device.site(site_of(instance)).expect(CHECKED);
                for feature in features(instance) {
                    count(&full(feature, site, device));
                }
            }
            Item::Net(_)
            | Item::Import(_)
            | Item::Macro(_)
            | Item::Reserve(_)
            | Item::Prohibit(_) => {}
        }
    }
    uses
}

const CHECKED: &str = "a design without faults has only known names";

fn features(instance: &Instance) -> impl Iterator<Item = &SetFeature> {
    (instance.statements.iter()).filter_map(|statement| match statement {
        InstanceStatement::Line(statement) => statement.line.set_feature.as_ref(),
        InstanceStatement::Setting(_) | InstanceStatement::Lut(_) => None,
    })
}

fn full(feature: &SetFeature, site: SiteId, device: &Device) -> SetFeature {
    let name = device.site_feature(site, feature.feature());
    feature.renamed(name.expect(CHECKED))
}

fn sets_whole_word(feature: &SetFeature, width: u32) -> bool {
    feature.address().map_or(0, Address::low) == 0 && feature.width() == u64::from(width)
}

impl Upgrader<'_> {
    fn instance(&self, instance: &Instance) -> Instance {
        let site = self.device.site(site_of(instance)).expect(CHECKED);
        let candidates: Vec<_> = (instance.statements.iter())
            .map(|statement| match statement {
                InstanceStatement::Line(statement) => self.setting(&statement.line, site),
                InstanceStatement::Setting(_) | InstanceStatement::Lut(_) => None,
            })
            .collect();
        let stated = (instance.statements.iter()).filter_map(|statement| match statement {
            InstanceStatement::Setting(setting) => Some(setting),
            InstanceStatement::Line(_) | InstanceStatement::Lut(_) => None,
        });
        let mut values: HashMap<&str, &SettingValue> = HashMap::new();
        let mut disputed: HashSet<&str> = HashSet::new();
        for setting in candidates.iter().flatten().chain(stated) {
            let first = values.entry(&setting.name).or_insert(&setting.value);
            if !same_value(first, &setting.value) {
                disputed.insert(&setting.name);
            }
        }
        let is_agreed = |setting: &&Setting| !disputed.contains(&*setting.name);
        let statements = iter::zip(&instance.statements, &candidates)
            .map(|(statement, candidate)| match statement {
                InstanceStatement::Line(statement) => match candidate.as_ref().filter(is_agreed) {
                    Some(setting) => InstanceStatement::Setting(setting.clone()),
                    None => InstanceStatement::Line(statement.line.addressed().into_owned().into()),
                },
                InstanceStatement::Setting(setting) => InstanceStatement::Setting(Setting {
                    span: None,
                    ..setting.clone()
                }),
                InstanceStatement::Lut(lut) => InstanceStatement::Lut(Lut {
                    span: None,
                    ..lut.clone()
                }),
            })
            .collect();
        Instance {
            name: instance.name.clone(),
            kind: instance.kind.clone(),
            place: instance.place.clone(),
            comment: instance.comment.clone(),
            statements,
            closing_comment: instance.closing_comment.clone(),
            span: None,
        }
    }

    /// The setting that says the same as `line`, if there is exactly one.
    fn setting(&self, line: &Line, site: SiteId) -> Option<Setting> {
        let feature = line.set_feature.as_ref()?;
        let id = (self.device.find_feature(&full(feature, site, self.device))).expect(CHECKED);
        let mut found = self.device.settings(site).iter().flat_map(|setting| {
            let options = match &setting.value {
                SettingKind::Options(options) => options.as_slice(),
                SettingKind::Word(_) => &[],
            };
            let word = matches!(setting.value, SettingKind::Word(word) if word == id.index);
            (options.iter())
                .filter(|(_, features)| *features == [id.index])
                .map(|(option, _)| Some(option))
                .chain(word.then_some(None))
                .map(move |option| (setting, option))
        });
        let (Some((setting, option)), None) = (found.next(), found.next()) else {
            return None;
        };
        let width = self.device.feature_data(id).width;
        let one = Value {
            bits: BigUint::from(1u8),
            format: ValueFormat::Plain,
        };
        let value = feature.value().unwrap_or(&one);
        let value = match option {
            Some(option) => (width == 1 && feature.address().is_none() && value.bits == one.bits)
                .then(|| SettingValue::Option(option.clone())),
            None => (sets_whole_word(feature, width) && self.uses[&id] == 1).then(|| {
                let written_width = (value.format != ValueFormat::Plain).then_some(width.into());
                let number = Number::new(value.clone(), written_width);
                SettingValue::Number(number.expect("the value of a line fits its feature"))
            }),
        }?;
        Some(Setting {
            name: setting.name.clone(),
            value,
            annotations: line.annotations.clone(),
            comment: line.comment.clone(),
            span: None,
        })
    }

    fn pin(&self, pin: &Pin) -> WireId {
        self.placement.pin(pin, self.device).expect(CHECKED)
    }

    fn net(&self, net: &Net, routed: &RoutedNet<'_>) -> Net {
        let sinks = (routed.sinks.iter()).map(|sink| (sink.part, self.pin(sink.part)));
        let written = routes(self.device, routed, sinks);
        let starts_at_constant =
            (written.iter()).any(|written| matches!(written.route.start, RouteStart::Constant(_)));
        let has_comments = (net.statements.iter()).any(|statement| statement.comment.is_some());
        let (mut comments, last) = match has_comments {
            true => self.comments(net, &written),
            false => Default::default(),
        };
        let outpin = match routed.driver {
            Driver::Pin { pin, .. } if written.is_empty() => {
                Some(NetStatementKind::Outpin(pin.clone()))
            }
            _ => None,
        };
        let kinds = written
            .into_iter()
            .map(|written| NetStatementKind::Route(written.route));
        let mut statements = Vec::new();
        for (place, kind) in outpin.into_iter().chain(kinds).enumerate() {
            let Comments { before, after } = comments.remove(&place).unwrap_or_default();
            statements.extend(before.into_iter().map(own_line));
            statements.push(NetStatement {
                kind: Some(kind),
                comment: after,
                span: None,
            });
        }
        let Comments { before, after } = comments.remove(&0).unwrap_or_default();
        let without_statement = before.into_iter().chain(after).chain(last);
        statements.extend(without_statement.map(own_line));
        Net {
            name: net.name.clone(),
            constant: match routed.driver {
                Driver::Constant(constant) if !starts_at_constant => Some(constant),
                Driver::Constant(_) | Driver::Pin { .. } | Driver::Port { .. } => None,
            },
            port: None,
            comment: net.comment.clone(),
            statements,
            closing_comment: net.closing_comment.clone(),
            span: None,
        }
    }

    /// The comments of `net` by the place of the route that they go with, and those after the
    /// last statement. A comment goes with the route that holds the end of its statement.
    fn comments(
        &self,
        net: &Net,
        written: &[Written<'_>],
    ) -> (HashMap<usize, Comments>, Vec<String>) {
        let node = |wire| self.device.node(wire);
        let mut holders: HashMap<NodeId, usize> = HashMap::new();
        for (place, route) in written.iter().enumerate() {
            for &pip in &route.pips {
                holders.insert(node(self.device.endpoints(pip).1), place);
            }
        }
        let mut comments: HashMap<usize, Comments> = HashMap::new();
        let mut waiting = Vec::new();
        for statement in &net.statements {
            let Some(kind) = &statement.kind else {
                waiting.extend(statement.comment.clone());
                continue;
            };
            let (place, is_whole) = (self.end(kind)).map_or((0, false), |end| {
                let of_pin = (end.pin)
                    .and_then(|pin| written.iter().position(|route| route.sink == Some(pin)));
                let place = (of_pin.or_else(|| holders.get(&node(end.wire)).copied())).unwrap_or(0);
                let route = written.get(place);
                let is_whole = route.is_none_or(|route| node(route.end) == node(end.wire));
                (place, is_whole)
            });
            let of_route = comments.entry(place).or_default();
            of_route.before.append(&mut waiting);
            match &statement.comment {
                Some(comment) if is_whole && of_route.after.is_none() => {
                    of_route.after = Some(comment.clone());
                }
                comment => of_route.before.extend(comment.clone()),
            }
        }
        (comments, waiting)
    }

    /// Where a statement ends. A route without steps, which no text gives, has no end.
    fn end<'s>(&self, kind: &'s NetStatementKind) -> Option<End<'s>> {
        let device = self.device;
        let at_pin = |pin| End {
            wire: self.pin(pin),
            pin: Some(pin),
        };
        let at_wire = |tile: &str, wire: &str| End {
            wire: (device.tile(tile).and_then(|tile| device.wire(tile, wire))).expect(CHECKED),
            pin: None,
        };
        let route = match kind {
            NetStatementKind::Outpin(pin) | NetStatementKind::Inpin(pin) => {
                return Some(at_pin(pin));
            }
            NetStatementKind::Pip(pip) => return Some(at_wire(&pip.tile, &pip.destination)),
            NetStatementKind::Route(route) => route,
        };
        Some(match &route.hops.last()?.step {
            Step::Ends(_) => unreachable!("{ELABORATED}"),
            Step::Pin(pin) => at_pin(pin),
            Step::Through { site, exit, .. } => End {
                wire: (device.site(site).and_then(|site| device.pin(site, exit))).expect(CHECKED),
                pin: None,
            },
            Step::Wire { wire, .. } => {
                let first = match &route.start {
                    RouteStart::Wire(start) => Some(&start.tile),
                    RouteStart::Pin(_) | RouteStart::Constant(_) => None,
                };
                let named = route.hops.iter().rev().find_map(|hop| match &hop.step {
                    Step::Wire { tile, .. } => tile.as_ref(),
                    Step::Pin(_) | Step::Through { .. } | Step::Ends(_) => None,
                });
                at_wire(named.or(first).expect(CHECKED), wire)
            }
        })
    }
}

/// Where a statement of a net ends.
struct End<'s> {
    wire: WireId,
    pin: Option<&'s Pin>,
}

fn own_line(comment: String) -> NetStatement {
    NetStatement {
        kind: None,
        comment: Some(comment),
        span: None,
    }
}
