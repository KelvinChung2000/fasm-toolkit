use crate::text::{Difference, Encoding, Text};
use crate::tree::{Name, Part, Tree};
use fasm::Wanted;
use fasm_device::{Device, PinDirection, PipId, PipKind, Routing, SettingKind, SiteId};
use ls_types::{
    CompletionItem, CompletionItemKind, CompletionList, Hover, HoverContents, MarkupContent,
    MarkupKind, Position, TextEdit,
};

/// The most completions in one answer. The editor asks again when the text gets longer.
const MOST_ITEMS: usize = 500;

/// A place in an open file, and the last design that was read from the file.
pub(crate) struct Place<'a> {
    pub(crate) text: &'a Text,
    pub(crate) position: Position,
    pub(crate) encoding: Encoding,
    pub(crate) tree: &'a Tree,
}

fn pip_text(device: &Device, pip: PipId) -> String {
    let name = format!("PIP `{}`", device.pip_name(pip));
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
    format!("{name}\n\n```fasm\n{}\n```", features.join("\n"))
}

fn hop_text(device: &Device, pips: &[PipId]) -> String {
    if pips.is_empty() {
        return "No PIP, because this step is on the node of the one before it".to_owned();
    }
    let pips: Vec<_> = pips.iter().map(|pip| pip_text(device, *pip)).collect();
    pips.join("\n\n")
}

fn site_text(device: &Device, site: SiteId) -> String {
    let tile = device.site_tile(site);
    format!(
        "Site `{}` of type `{}`, in tile `{}` of type `{}`",
        device.site_name(site),
        device.site_type(site),
        device.tile_name(tile),
        device.tile_type_name(tile),
    )
}

fn setting_text(device: &Device, site: SiteId, setting: &fasm_device::Setting) -> String {
    let values = match &setting.value {
        SettingKind::Word(feature) => {
            format!("a number of {} bits", device.feature_width(site, *feature))
        }
        SettingKind::Options(options) => {
            let options: Vec<_> = (options.iter())
                .map(|(option, _)| format!("`{}`", option_text(option)))
                .collect();
            options.join(", ")
        }
    };
    format!("Setting `{}`: {values}", setting.name)
}

/// The option as a design writes it, with quotes if it needs them.
fn option_text(option: &str) -> String {
    fasm::SettingValue::Option(option.to_owned()).to_string()
}

struct Candidate {
    text: String,
    detail: Option<String>,
    kind: CompletionItemKind,
}

impl<'a> Place<'a> {
    fn byte(&self) -> usize {
        self.text.byte(self.position, self.encoding)
    }

    fn difference(&self) -> Difference {
        Difference::between(self.tree.source(None).text.as_ref(), self.text.as_ref())
    }

    pub(crate) fn definition(&self) -> Option<Part<'a>> {
        let byte = self.difference().to_old(self.byte())?;
        self.tree.definition(&self.tree.word(byte)?)
    }

    pub(crate) fn hover(&self, device: &Device) -> Option<Hover> {
        let difference = self.difference();
        let word = self.tree.word(difference.to_old(self.byte())?)?;
        let (text, bytes) = match &word.name {
            Name::Site(site) => (site_text(device, device.site(site).ok()?), word.bytes),
            Name::Setting { site, setting } => {
                let site = device.site(site).ok()?;
                let setting = device.setting(site, &setting.name).ok()?;
                (setting_text(device, site, setting), word.bytes)
            }
            Name::Pip(pip) => {
                let tile = device.tile(&pip.tile).ok()?;
                let source = device.wire(tile, &pip.source).ok()?;
                let destination = device.wire(tile, &pip.destination).ok()?;
                let pip = device.pip(source, destination).ok()?;
                (pip_text(device, pip), word.bytes)
            }
            Name::Hop { route, index } => {
                let routing = Routing::new(device, word.scope.instances());
                (hop_text(device, &routing.pips(route, *index)?), word.bytes)
            }
            Name::Plain
            | Name::Own
            | Name::Instance(_)
            | Name::Macro(_)
            | Name::Copy(_)
            | Name::Port { .. }
            | Name::File(_) => return None,
        };
        let bytes = difference.to_new(bytes.start)..difference.to_new(bytes.end);
        Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: text,
            }),
            range: Some(self.text.range(&bytes, self.encoding)),
        })
    }

    /// The site of the instance whose block has this place.
    fn enclosing_site(&self, device: &Device) -> Option<SiteId> {
        let line = self.text.line_of(self.byte());
        let lines = (0..line).rev();
        let (_, site) = lines
            .map(|line| &self.text.as_ref()[self.text.line(line)])
            .take_while(|line| !line.trim_start().starts_with('}'))
            .find_map(fasm::opened_instance)?;
        device.site(&site).ok()
    }

    /// The instances that a net at this place can name, as the last design has them.
    fn scope(&self) -> crate::tree::Scope<'a> {
        let difference = self.difference();
        let byte = difference.to_old(self.byte());
        self.tree.scope(byte.unwrap_or(difference.old.start))
    }

    fn candidates(&self, device: &Device, wanted: &Wanted) -> Option<Vec<Candidate>> {
        let sites = |site_type: &str| {
            let sites = device
                .sites()
                .filter(|site| device.site_type(*site) == site_type);
            let candidate = |site| Candidate {
                text: device.site_name(site).to_owned(),
                detail: Some(device.tile_name(device.site_tile(site)).to_owned()),
                kind: CompletionItemKind::VALUE,
            };
            sites.map(candidate).collect()
        };
        Some(match wanted {
            Wanted::Site { site_type } => sites(site_type),
            Wanted::CopySite { macro_name } => sites(self.tree.anchor_type(macro_name)?),
            Wanted::Setting => {
                let site = self.enclosing_site(device)?;
                let settings = device.settings(site).iter();
                let candidate = |setting: &fasm_device::Setting| Candidate {
                    text: setting.name.clone(),
                    detail: None,
                    kind: CompletionItemKind::PROPERTY,
                };
                settings.map(candidate).collect()
            }
            Wanted::SettingValue { setting } => {
                let site = self.enclosing_site(device)?;
                let SettingKind::Options(options) = &device.setting(site, setting).ok()?.value
                else {
                    return None;
                };
                let candidate = |(option, _): &(String, _)| Candidate {
                    text: option_text(option),
                    detail: None,
                    kind: CompletionItemKind::ENUM_MEMBER,
                };
                options.iter().map(candidate).collect()
            }
            Wanted::Pin { instance } => {
                let instance = self.scope().instance(instance)?;
                let pins = device.site_pins(device.site(&instance.site).ok()?);
                let candidate = |(name, direction): (&str, _)| {
                    let direction = match direction {
                        PinDirection::Input => "input",
                        PinDirection::Output => "output",
                    };
                    Candidate {
                        text: name.to_owned(),
                        detail: Some(direction.to_owned()),
                        kind: CompletionItemKind::FIELD,
                    }
                };
                pins.map(candidate).collect()
            }
            Wanted::Step { start, hops } => {
                let routing = Routing::new(device, self.scope().instances());
                let steps = routing.next_steps(start, hops).into_iter();
                let candidate = |step: fasm_device::NextStep| {
                    let pips = step
                        .pips
                        .iter()
                        .map(|pip| device.pip_name(*pip).to_string());
                    let pips: Vec<_> = pips.collect();
                    Candidate {
                        text: step.step.to_string(),
                        detail: Some(pips.join(", ")).filter(|pips| !pips.is_empty()),
                        kind: CompletionItemKind::FIELD,
                    }
                };
                steps.map(candidate).collect()
            }
        })
    }

    pub(crate) fn completions(&self, device: &Device) -> Option<CompletionList> {
        let byte = self.byte();
        let line = self.text.line(self.text.line_of(byte));
        let (wanted, typed) = fasm::wanted(&self.text.as_ref()[line.start..byte])?;
        let typed = line.start + typed..byte;
        let range = self.text.range(&typed, self.encoding);
        let typed = &self.text.as_ref()[typed];
        let mut found = self.candidates(device, &wanted)?;
        found.retain(|candidate| candidate.text.contains(typed));
        let items = found.iter().take(MOST_ITEMS).map(|candidate| {
            let new_text = candidate.text.clone();
            CompletionItem {
                label: candidate.text.clone(),
                kind: Some(candidate.kind),
                detail: candidate.detail.clone(),
                text_edit: Some(TextEdit { range, new_text }.into()),
                ..CompletionItem::default()
            }
        });
        Some(CompletionList {
            is_incomplete: found.len() > MOST_ITEMS,
            items: items.collect(),
        })
    }
}
