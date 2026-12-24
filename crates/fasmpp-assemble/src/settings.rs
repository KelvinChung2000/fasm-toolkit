use crate::PhysicalCell;
use crate::flat::same_value;
use crate::words::feature_bits;
use fasm::{Address, Line, Number, SetFeature, Value, ValueFormat};
use fasmpp::{InstanceStatement, Setting, SettingValue};
use fasmpp_elaborate::addressed;
use himbaechel_device::{Device, FeatureId, SettingKind, SiteId};
use num_bigint::BigUint;
use rustc_hash::FxHashMap;
use std::collections::{HashMap, HashSet};
use std::iter;

/// Turns each line of a cell into a setting, if exactly one says the same.
pub(crate) struct Settings<'d> {
    device: &'d Device,
    /// The number of lines that set bits of each feature.
    uses: FxHashMap<FeatureId, usize>,
}

const CHECKED: &str = "a design without faults has only known names";

fn full(feature: &SetFeature, site: SiteId, device: &Device) -> SetFeature {
    let name = device.site_feature(site, feature.feature());
    feature.renamed(name.expect(CHECKED))
}

fn sets_whole_word(feature: &SetFeature, width: u32) -> bool {
    feature.address().map_or(0, Address::low) == 0 && feature.width() == u64::from(width)
}

impl<'d> Settings<'d> {
    /// For a design without faults that has `plain` and `cells`.
    pub(crate) fn new(device: &'d Device, plain: &[Line], cells: &[PhysicalCell]) -> Self {
        let mut uses = FxHashMap::default();
        let mut count = |feature: &SetFeature| {
            let feature = device.find_feature(feature_bits(feature)).expect(CHECKED);
            *uses.entry(feature).or_insert(0) += 1;
        };
        for feature in plain.iter().filter_map(|line| line.set_feature.as_ref()) {
            count(feature);
        }
        for cell in cells {
            for feature in (cell.lines.iter()).filter_map(|line| line.set_feature.as_ref()) {
                count(&full(feature, cell.site, device));
            }
        }
        Self { device, uses }
    }

    /// The statements of the cell on `site` that has `lines`.
    pub(crate) fn statements(&self, site: SiteId, lines: Vec<Line>) -> Vec<InstanceStatement> {
        let candidates: Vec<_> = lines.iter().map(|line| self.setting(line, site)).collect();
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
        iter::zip(&lines, agreed)
            .map(|(line, setting)| match setting {
                Some(setting) => InstanceStatement::Setting(setting.clone()),
                None => InstanceStatement::Line(addressed(line).into_owned().into()),
            })
            .collect()
    }

    /// The setting that says the same as `line`, if there is exactly one.
    fn setting(&self, line: &Line, site: SiteId) -> Option<Setting> {
        let feature = line.set_feature.as_ref()?;
        let full = full(feature, site, self.device);
        let id = self.device.find_feature(feature_bits(&full));
        let id = id.expect(CHECKED);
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
            span: None,
        })
    }
}
