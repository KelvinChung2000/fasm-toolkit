use crate::look_up::{LastProgram, Place, Words};
use crate::outline::Role;
use crate::version1::{Found, Lines};
use fasm::Version;
use fasm_device::{
    Device, LIBRARY, NameMeaning, NameUse, NamedValue, PinDirection, PipId, PipKind, Setting,
    SettingKind, SiteId, Subject,
};
use ls_types::{Hover, HoverContents, MarkupContent, MarkupKind};
use std::ops::Range;

/// The most names of one kind in the text about a Bel.
const MOST_NAMES: usize = 16;

fn code(language: &str, text: &str) -> String {
    format!("```{language}\n{text}\n```")
}

fn pip_text(device: &Device, pip: PipId, version: Version) -> String {
    let name = format!("PIP `{}`", device.pip_name(pip).text(version));
    let features = match device.configuration(pip) {
        Ok(features) => features,
        Err(unsupported) => return format!("{name}: {unsupported}"),
    };
    let without_bits = match device.kind(pip) {
        PipKind::Programmable | PipKind::Undocumented => None,
        PipKind::Always => Some("it is a permanent connection"),
        PipKind::Default => Some("it connects when nothing else drives the destination"),
        PipKind::Hint => Some("it is a router hint"),
    };
    if let Some(reason) = without_bits.filter(|_| features.is_empty()) {
        return format!("{name} has no features, because {reason}");
    }
    let features: Vec<_> = features.iter().map(|feature| feature.to_string()).collect();
    format!("{name}\n\n{}", code("fasm", &features.join("\n")))
}

fn site_text(device: &Device, site: SiteId, version: Version) -> String {
    let tile = device.site_tile(site);
    let name = match version {
        Version::V1 => "Site",
        Version::V2 => "Bel",
    };
    format!(
        "{name} `{}` of type `{}`, in tile `{}` of type `{}`",
        device.site_name(site),
        device.site_type(site),
        device.tile_name(tile),
        device.tile_type_name(tile),
    )
}

/// `TITLE: ` and the first of `names`, or nothing if there is none.
fn names_text(title: &str, names: impl Iterator<Item = String>) -> Option<String> {
    let names: Vec<_> = names.collect();
    let first: Vec<_> = names
        .iter()
        .take(MOST_NAMES)
        .map(|name| format!("`{name}`"))
        .collect();
    let more = match names.len().saturating_sub(MOST_NAMES) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    (!names.is_empty()).then(|| format!("{title}: {}{more}", first.join(", ")))
}

/// The type, the pins and the settings of a Bel, each on a line.
fn bel_text(device: &Device, bel: SiteId) -> String {
    let pins = |wanted| {
        let pins = device.site_pins(bel);
        pins.filter(move |(_, direction)| *direction == wanted)
            .map(|(name, _)| name.to_owned())
    };
    let outputs = device.luts(bel).iter().flat_map(|lut| {
        let outputs = lut.outputs.iter();
        outputs.map(|output| format!("{}.{}", lut.name, output.name))
    });
    let settings = device
        .settings(bel)
        .iter()
        .map(|setting| setting.name.clone());
    let parts = [
        Some(site_text(device, bel, Version::V2)),
        names_text("Inputs", pins(PinDirection::Input)),
        names_text("Outputs", pins(PinDirection::Output)),
        names_text("LUT outputs", outputs),
        names_text("Settings", settings),
    ];
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    parts.join("\n\n")
}

/// The option as a design writes it, with quotes if it needs them.
pub(crate) fn option_text(option: &str) -> String {
    fasm::SettingValue::Option(option.to_owned()).to_string()
}

/// The values that a setting can have.
pub(crate) fn setting_values(device: &Device, bel: SiteId, setting: &Setting) -> String {
    match &setting.value {
        SettingKind::Word(feature) => {
            format!("a number of {} bits", device.feature_width(bel, *feature))
        }
        SettingKind::Options(options) => {
            let options = options
                .iter()
                .map(|(option, _)| format!("`{}`", option_text(option)));
            options.collect::<Vec<_>>().join(", ")
        }
    }
}

/// More about the part of the device or of the program that a name stands for.
fn subject_text(device: &Device, subject: &Subject) -> Option<String> {
    match subject {
        Subject::Tile(tile) => {
            let bels = device.sites_in(*tile);
            let bels = bels.map(|bel| device.site_name(bel).to_owned());
            let (name, kind) = (device.tile_name(*tile), device.tile_type_name(*tile));
            let parts = [
                Some(format!("Tile `{name}` of type `{kind}`")),
                names_text("Bels", bels),
            ];
            Some(parts.into_iter().flatten().collect::<Vec<_>>().join("\n\n"))
        }
        Subject::Bel(bel) => Some(bel_text(device, *bel)),
        Subject::Pip(pip) => Some(pip_text(device, *pip, Version::V2)),
        Subject::Pin(pin) => {
            let direction = match pin.direction {
                PinDirection::Input => "Input",
                PinDirection::Output => "Output",
            };
            let (name, kind) = (device.site_name(pin.site), device.site_type(pin.site));
            Some(format!(
                "{direction} `{}` of Bel `{name}` of type `{kind}`",
                pin.name
            ))
        }
        Subject::Net {
            driver: Some(driver),
        } => Some(format!("The driver is `{driver}`")),
        Subject::Net { driver: None } => Some("The net has no driver".to_owned()),
        Subject::Wire(_)
        | Subject::Macro
        | Subject::Function
        | Subject::Instance
        | Subject::File
        | Subject::Data => None,
    }
}

fn setting_text(device: &Device, meaning: &NameMeaning) -> Option<String> {
    match meaning {
        NameMeaning::Value(_) => None,
        NameMeaning::Setting { bel, name } => {
            let setting = device.setting(*bel, name).ok()?;
            let values = setting_values(device, *bel, setting);
            Some(format!("Setting `{name}`: {values}"))
        }
        NameMeaning::LutOutput { bel, lut, output } => {
            let known = device.lut(*bel, lut).ok()?;
            let known = known.outputs.iter().find(|known| known.name == *output)?;
            let inputs = known.inputs.iter().cloned();
            names_text(&format!("Output `{output}` of LUT `{lut}`, inputs"), inputs)
        }
        NameMeaning::Way(pip) => Some(pip_text(device, *pip, Version::V2)),
    }
}

/// `name: TYPE = VALUE`, or the first values if the name `written` has several.
fn values_text(written: &str, values: &[&NamedValue], calls: usize) -> Option<String> {
    let first = values.first()?;
    let mut kinds: Vec<_> = values.iter().map(|value| value.kind.as_str()).collect();
    kinds.dedup();
    let kinds = kinds.join(" | ");
    if let [value] = values {
        let value = match value.text.is_empty() || value.text == value.name {
            true => format!("{}: {kinds}", value.name),
            false => format!("{}: {kinds} = {}", value.name, value.text),
        };
        let value = code("fasmpp", &value);
        return Some(match calls {
            0 | 1 => value,
            calls => format!("{value}\n\nThe same in {calls} calls"),
        });
    }
    let has_one_name = values.iter().all(|value| value.name == first.name);
    let name = if has_one_name { &first.name } else { written };
    let calls = match calls {
        0 => String::new(),
        1 => " in 1 call".to_owned(),
        calls => format!(" in {calls} calls"),
    };
    let mut texts: Vec<_> = values
        .iter()
        .map(|value| format!("`{}`", value.text))
        .collect();
    texts.dedup();
    let typed = code("fasmpp", &format!("{name}: {kinds}"));
    Some(format!(
        "{typed}\n\nFirst values{calls}: {}",
        texts.join(", ")
    ))
}

fn name_text(
    device: &Device,
    last: &LastProgram<'_>,
    written: &str,
    name: &NameUse,
) -> Option<String> {
    let values = name.meanings.iter().filter_map(|meaning| match meaning {
        NameMeaning::Value(value) => Some(value),
        _ => None,
    });
    let values: Vec<_> = values.collect();
    let statement = || name.origin.and_then(|origin| last.statement(origin));
    let signature = match &values[..] {
        [value, ..] if matches!(value.subject, Subject::Macro | Subject::Function) => {
            statement().filter(|text| text.starts_with("macro ") || text.starts_with("fn "))
        }
        [value] if value.subject == Subject::Instance => statement().and_then(|text| {
            let (_, call) = text.split_once('=')?;
            Some(format!("{}: {} = {}", value.name, value.kind, call.trim()))
        }),
        _ => None,
    };
    let mut parts = Vec::new();
    parts.extend(
        (signature.map(|text| code("fasmpp", &text)))
            .or_else(|| values_text(written, &values, name.calls)),
    );
    if let [value] = values[..] {
        parts.extend(subject_text(device, &value.subject));
    }
    let settings = name
        .meanings
        .iter()
        .filter_map(|meaning| setting_text(device, meaning));
    let mut settings: Vec<_> = settings.collect();
    settings.dedup();
    parts.append(&mut settings);
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

impl Place {
    pub(crate) fn hover(&self, device: &Device) -> Option<Hover> {
        let (text, bytes) = match self.is_program() {
            true => self.hover_of_name(device)?,
            false => self.hover_of_line(device)?,
        };
        Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: text,
            }),
            range: Some(self.text.range(&bytes, self.encoding)),
        })
    }

    fn hover_of_line(&self, device: &Device) -> Option<(String, Range<usize>)> {
        let (found, bytes) = Lines::new(self.text.as_ref()).found(device, self.byte())?;
        let text = match found {
            Found::Site(site) => site_text(device, site, Version::V1),
            Found::Pip([tile, source, destination]) => {
                let tile = device.tile(&tile).ok()?;
                let source = device.wire(tile, &source).ok()?;
                let destination = device.wire(tile, &destination).ok()?;
                pip_text(device, device.pip(source, destination).ok()?, Version::V1)
            }
        };
        Some((text, bytes))
    }

    fn hover_of_name(&self, device: &Device) -> Option<(String, Range<usize>)> {
        let words = self.words(Some(device));
        let (_, word) = words.outline.word_at(words.byte)?;
        let bytes = word.bytes();
        let written = &words.text[bytes.clone()];
        let definition = words.outline.definition_of(word);
        let text = match word.role {
            Role::Keyword | Role::Comment | Role::Operator | Role::Link | Role::Gap => return None,
            Role::Library => {
                let function = LIBRARY.iter().find(|function| function.name == written)?;
                let signature = code("fasmpp", &function.to_string());
                format!("{signature}\n\n{}", function.summary)
            }
            Role::Macro | Role::Function if let Some(definition) = definition => {
                code("fasmpp", words.definition_text(definition))
            }
            _ => {
                let last = self.last_program();
                let evaluated = last.as_ref().and_then(|last| {
                    let name = last.name(device, bytes.start)?;
                    name_text(device, last, written, &name)
                });
                evaluated.or_else(|| self.text_without_values(device, &words, &bytes))?
            }
        };
        Some((text, bytes))
    }

    /// What the text alone tells about a name that no evaluation reads.
    fn text_without_values(
        &self,
        device: &Device,
        words: &Words<'_>,
        bytes: &Range<usize>,
    ) -> Option<String> {
        let (_, word) = words.outline.word_at(bytes.start)?;
        if let Some(definition) = words.outline.definition_of(word) {
            return Some(code("fasmpp", words.definition_text(definition)));
        }
        let value = words.value_up_to(bytes.end)?;
        match words.subject(device, value)? {
            Subject::Wire(_) => Some(format!("Wire `{value}`")),
            subject => subject_text(device, &subject),
        }
    }
}
