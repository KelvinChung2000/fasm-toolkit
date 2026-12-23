use crate::compile::{Checked, RoutedNet, check};
use crate::device::FeatureId;
use crate::flat::{Driver, Placement, same_value};
use crate::prepare::prepared;
use crate::route_writer::routes;
use crate::{DesignError, Device, Fault, SettingKind, SiteId, WireId};
use fasm::{
    Address, Design, Header, Instance, InstanceStatement, Item, Line, LineStatement, Net,
    NetStatement, NetStatementKind, Number, Pin, RouteStart, SetFeature, Setting, SettingValue,
    Value, ValueFormat, Version,
};
use num_bigint::BigUint;
use rustc_hash::FxHashMap;
use std::collections::{HashMap, HashSet};
use std::iter;

/// The version 2 form of a version 1 `design`, which compiles to the same bits. Each path of a
/// net becomes one statement, and a line of an instance becomes a setting if one says the same.
/// Comments go, because the text of a flat design has none, and so do nets without a path.
///
/// Fails with every fault that `design` has by the rules of version 2.
pub fn upgrade(design: &Design, device: &Device) -> Result<Design, DesignError> {
    let Some(header) = &design.header else {
        return Err(Fault::NoHeader.into());
    };
    if header.version == Version::V2 {
        return Err(Fault::AlreadyUpgraded.into());
    }
    let design = prepared(design, device)?;
    let checked = check(&design, device, Version::V2, drop)?.closed()?;
    let Checked {
        placement, nets, ..
    } = checked;
    let upgrader = Upgrader {
        device,
        placement,
        uses: uses(&design, device),
    };
    let mut routed = nets.iter();
    let items = (design.items.iter())
        .map(|item| match item {
            Item::Line(statement) => Item::Line(unplaced(statement)),
            Item::Instance(instance) => Item::Instance(upgrader.instance(instance)),
            Item::Net(net) => {
                let routed = routed.next();
                Item::Net(upgrader.net(net, routed.expect("the check gives every net")))
            }
            Item::Prohibit(_) => unreachable!("version 1 has no `prohibit`"),
        })
        .filter(|item| !matches!(item, Item::Net(net) if net.statements.is_empty()))
        .collect();
    Ok(Design {
        header: Some(Header {
            version: Version::V2,
            span: None,
            ..header.clone()
        }),
        items,
        files: design.files.clone(),
        calls: Vec::new(),
    })
}

struct Upgrader<'a> {
    device: &'a Device,
    placement: Placement<'a>,
    /// The number of lines that set bits of each feature.
    uses: FxHashMap<FeatureId, usize>,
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
                let site = device.site(&instance.site).expect(CHECKED);
                let lines = instance.statements.iter().map(line);
                for feature in lines.filter_map(|line| line.set_feature.as_ref()) {
                    count(&full(feature, site, device));
                }
            }
            Item::Net(_) | Item::Prohibit(_) => {}
        }
    }
    uses
}

const CHECKED: &str = "a design without faults has only known names";

fn line(statement: &InstanceStatement) -> &Line {
    match statement {
        InstanceStatement::Line(statement) => &statement.line,
        InstanceStatement::Setting(_) | InstanceStatement::Lut(_) => {
            unreachable!("an instance of version 1 has only lines")
        }
    }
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
        let site = self.device.site(&instance.site).expect(CHECKED);
        let lines = instance.statements.iter().map(line);
        let candidates: Vec<_> = (lines.clone())
            .map(|line| self.setting(line, site))
            .collect();
        let mut values: HashMap<&str, &SettingValue> = HashMap::new();
        let mut disputed: HashSet<&str> = HashSet::new();
        for setting in candidates.iter().flatten() {
            let first = values.entry(&setting.name).or_insert(&setting.value);
            if !same_value(first, &setting.value) {
                disputed.insert(&setting.name);
            }
        }
        let is_agreed = |setting: &&Setting| !disputed.contains(&*setting.name);
        let agreed = (candidates.iter()).map(|candidate| candidate.as_ref().filter(is_agreed));
        let statements = iter::zip(lines, agreed)
            .map(|(line, setting)| match setting {
                Some(setting) => InstanceStatement::Setting(setting.clone()),
                None => InstanceStatement::Line(line.addressed().into_owned().into()),
            })
            .collect();
        Instance {
            name: instance.name.clone(),
            kind: instance.kind.clone(),
            site: instance.site.clone(),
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
            (written.iter()).any(|route| matches!(route.start, RouteStart::Constant(_)));
        let outpin = match routed.driver {
            Driver::Pin { pin, .. } if written.is_empty() => {
                Some(NetStatementKind::Outpin(pin.clone()))
            }
            _ => None,
        };
        let kinds = written.into_iter().map(NetStatementKind::Route);
        let kinds = outpin.into_iter().chain(kinds);
        let statements = kinds.map(|kind| NetStatement {
            kind: Some(kind),
            comment: None,
            span: None,
        });
        Net {
            name: net.name.clone(),
            constant: match routed.driver {
                Driver::Constant(constant) if !starts_at_constant => Some(constant),
                Driver::Constant(_) | Driver::Pin { .. } => None,
            },
            comment: None,
            statements: statements.collect(),
            closing_comment: None,
            span: None,
        }
    }
}
