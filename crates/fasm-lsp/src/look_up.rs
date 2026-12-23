use crate::text::{Difference, Encoding, Text};
use crate::tree::{Hop, Name, Part, Scope, Tree};
use fasm::{Direction, Role, Tokenizer, Version, Wanted};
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
    format!("{name}\n\n```fasm\n{}\n```", features.join("\n"))
}

fn hop_text(device: &Device, pips: &[PipId], version: Version) -> String {
    if pips.is_empty() {
        return "No PIP, because this step is on the node of the one before it".to_owned();
    }
    let pips: Vec<_> = pips
        .iter()
        .map(|pip| pip_text(device, *pip, version))
        .collect();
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
        let version = self.tree.design().version();
        let difference = self.difference();
        let word = self.tree.word(difference.to_old(self.byte())?)?;
        let (text, bytes) = match &word.name {
            Name::Site(site) => (site_text(device, device.site(site).ok()?), word.bytes),
            Name::Setting { instance, setting } => {
                let routing = Routing::new(device, word.scope.instances());
                let site = routing.site_of(&instance.name)?;
                let setting = device.setting(site, &setting.name).ok()?;
                (setting_text(device, site, setting), word.bytes)
            }
            Name::Pip(pip) => {
                let tile = device.tile(&pip.tile).ok()?;
                let source = device.wire(tile, &pip.source).ok()?;
                let destination = device.wire(tile, &pip.destination).ok()?;
                let pip = device.pip(source, destination).ok()?;
                (pip_text(device, pip, version), word.bytes)
            }
            Name::Plain
            | Name::Own
            | Name::Instance(_)
            | Name::Kind(_)
            | Name::Pin { .. }
            | Name::File(_) => {
                let Hop { route, index } = word.hop.as_ref()?;
                let routing = Routing::new(device, word.scope.instances());
                {
                    let pips = routing.pips(route, *index)?;
                    (hop_text(device, &pips, version), word.bytes)
                }
            }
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

    /// Where the instance is whose block has this place.
    fn enclosing_instance(&self) -> Option<fasm::Place> {
        let version = self.tree.design().version();
        for line in (0..self.text.line_of(self.byte())).rev() {
            let line = &self.text.as_ref()[self.text.line(line)];
            let mut tokens = Tokenizer::new(version).line(line);
            let comment = tokens.pop_if(|token| token.role == Role::Comment);
            let code = comment.map_or(line, |comment| &line[..comment.bytes.start]);
            if code.trim_start().starts_with('}') {
                return None;
            }
            if code.trim_end().ends_with('{') {
                return fasm::opened_instance(line, version);
            }
        }
        None
    }

    /// The names that a statement at this place can use, as the last design has them.
    fn scope(&self) -> Scope<'a> {
        let difference = self.difference();
        let byte = difference.to_old(self.byte());
        self.tree.scope(byte.unwrap_or(difference.old.start))
    }

    /// The sites for an instance of `kind`, which is a site type or a macro.
    fn sites(&self, device: &Device, kind: &str) -> Option<Vec<Candidate>> {
        let site_type = match device.has_site_type(kind) {
            true => kind,
            false => self.tree.anchor_type(kind)?,
        };
        let sites = device
            .sites()
            .filter(|site| device.site_type(*site) == site_type);
        let candidate = |site| Candidate {
            text: device.site_name(site).to_owned(),
            detail: Some(device.tile_name(device.site_tile(site)).to_owned()),
            kind: CompletionItemKind::VALUE,
        };
        Some(sites.map(candidate).collect())
    }

    /// The pins of an instance, or the ports of a copy.
    fn pins(&self, device: &Device, instance: &str) -> Option<Vec<Candidate>> {
        if let Some(ports) = self.tree.ports(self.scope(), instance) {
            let candidate = |(name, _): (&str, _)| Candidate {
                text: name.to_owned(),
                detail: Some("port".to_owned()),
                kind: CompletionItemKind::FIELD,
            };
            return Some(ports.map(candidate).collect());
        }
        let site = Routing::new(device, self.scope().instances()).site_of(instance)?;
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
        Some(device.site_pins(site).map(candidate).collect())
    }

    fn candidates(
        &self,
        device: &Device,
        wanted: &Wanted,
        place: Option<&fasm::Place>,
    ) -> Option<Vec<Candidate>> {
        let enclosing_site = || {
            let routing = Routing::new(device, self.scope().instances());
            routing.site_at(place?)
        };
        Some(match wanted {
            Wanted::Site { kind } => self.sites(device, kind)?,
            Wanted::Direction => {
                let directions = [
                    Direction::Up,
                    Direction::Down,
                    Direction::Left,
                    Direction::Right,
                ];
                let candidate = |direction: Direction| Candidate {
                    text: direction.to_string(),
                    detail: None,
                    kind: CompletionItemKind::KEYWORD,
                };
                directions.map(candidate).into()
            }
            Wanted::Setting => {
                let settings = device.settings(enclosing_site()?).iter();
                let candidate = |setting: &fasm_device::Setting| Candidate {
                    text: setting.name.clone(),
                    detail: None,
                    kind: CompletionItemKind::PROPERTY,
                };
                settings.map(candidate).collect()
            }
            Wanted::SettingValue { setting } => {
                let setting = device.setting(enclosing_site()?, setting).ok()?;
                let SettingKind::Options(options) = &setting.value else {
                    return None;
                };
                let candidate = |(option, _): &(String, _)| Candidate {
                    text: option_text(option),
                    detail: None,
                    kind: CompletionItemKind::ENUM_MEMBER,
                };
                options.iter().map(candidate).collect()
            }
            Wanted::Pin { instance } => self.pins(device, instance)?,
            Wanted::Wire { tile } => {
                let wires = device.wire_names(device.tile(tile).ok()?);
                let candidate = |wire: &str| Candidate {
                    text: wire.to_owned(),
                    detail: None,
                    kind: CompletionItemKind::FIELD,
                };
                let is_writable = |wire: &&str| fasm::is_name(wire);
                wires.filter(is_writable).map(candidate).collect()
            }
            Wanted::Step { start, hops } => {
                let routing = Routing::new(device, self.scope().instances());
                let steps = routing.next_steps(start, hops).into_iter();
                let candidate = |step: fasm_device::NextStep| {
                    let pips = step.pips.iter();
                    let pips: Vec<_> = pips
                        .map(|pip| device.pip_name(*pip).text(Version::V2))
                        .collect();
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
        let version = self.tree.design().version();
        let start = match version {
            Version::V1 => self.text.line(self.text.line_of(byte)).start,
            Version::V2 => fasm::statement_start(self.text.as_ref(), byte),
        };
        let enclosing = self.enclosing_instance();
        let statement = &self.text.as_ref()[start..byte];
        let (wanted, typed) = fasm::wanted(statement, version, enclosing.is_some())?;
        let typed = start + typed..byte;
        let range = self.text.range(&typed, self.encoding);
        let typed = &self.text.as_ref()[typed];
        let mut found = self.candidates(device, &wanted, enclosing.as_ref())?;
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
