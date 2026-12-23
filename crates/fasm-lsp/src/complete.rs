use crate::hover::{option_text, setting_values};
use crate::look_up::{LastProgram, Place, Words, bel_name, expression};
use crate::outline::{BlockKind, Outline, Role, last_value};
use crate::version1::{Lines, Wanted};
use fasm::Link;
use fasm::language::{Name, Token, TokenKind};
use fasm_device::{
    Device, LIBRARY, NamedValue, PinDirection, Reachable, SettingKind, SiteId, Subject, TileId,
    WireId,
};
use ls_types::{
    CompletionItem, CompletionItemKind, CompletionList, CompletionTextEdit, Documentation, TextEdit,
};
use std::collections::BTreeSet;
use std::ops::Range;

/// The most completions in one answer. The editor asks again when the text gets longer.
const MOST_ITEMS: usize = 500;

const TYPES: [&str; 14] = [
    "Int", "Bool", "Str", "Bits", "Loc", "Offset", "Bel", "Wire", "Pip", "Pin", "Net", "Macro",
    "Instance", "List",
];
const STATEMENTS: [&str; 5] = ["macro", "fn", "for", "if", "import"];

/// The order of the candidates in the list of the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// What only this place can have.
    Special,
    Name,
    Library,
    Keyword,
    Device,
}

struct Candidate {
    text: String,
    detail: Option<String>,
    summary: Option<&'static str>,
    kind: CompletionItemKind,
    rank: Rank,
}

impl Candidate {
    fn new(text: impl Into<String>, kind: CompletionItemKind, rank: Rank) -> Self {
        Self {
            text: text.into(),
            detail: None,
            summary: None,
            kind,
            rank,
        }
    }

    fn with(self, detail: impl Into<String>) -> Self {
        Self {
            detail: Some(detail.into()),
            ..self
        }
    }

    fn keyword(word: &str) -> Self {
        Self::new(word, CompletionItemKind::KEYWORD, Rank::Keyword)
    }

    fn into_item(self, range: ls_types::Range) -> CompletionItem {
        let new_text = self.text.clone();
        CompletionItem {
            sort_text: Some(format!("{}{}", self.rank as u8, self.text)),
            label: self.text,
            kind: Some(self.kind),
            detail: self.detail,
            documentation: self
                .summary
                .map(|text| Documentation::String(text.to_owned())),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit { range, new_text })),
            ..CompletionItem::default()
        }
    }
}

/// The name as a program writes it, or `None` if it cannot.
fn written(name: &str) -> Option<String> {
    Name::new(name).map(|name| name.to_string())
}

fn direction_text(direction: PinDirection) -> &'static str {
    match direction {
        PinDirection::Input => "input",
        PinDirection::Output => "output",
    }
}

fn pins(device: &Device, bel: SiteId) -> Vec<Candidate> {
    let pins = device.site_pins(bel).filter_map(|(name, direction)| {
        let pin = Candidate::new(written(name)?, CompletionItemKind::FIELD, Rank::Special);
        Some(pin.with(direction_text(direction)))
    });
    pins.collect()
}

fn wires(device: &Device, tile: TileId) -> Vec<Candidate> {
    let names = device.wire_names(tile).filter_map(written);
    names
        .map(|name| Candidate::new(name, CompletionItemKind::FIELD, Rank::Special))
        .collect()
}

fn bels(device: &Device, tile: TileId) -> Vec<Candidate> {
    let bels = device.sites_in(tile).filter_map(|bel| {
        let name = written(bel_name(device, bel))?;
        let bel_ = Candidate::new(name, CompletionItemKind::STRUCT, Rank::Special);
        Some(bel_.with(device.site_type(bel)))
    });
    bels.collect()
}

fn bel_types(device: &Device) -> Vec<Candidate> {
    let types: BTreeSet<_> = device.sites().map(|bel| device.site_type(bel)).collect();
    let types = types.into_iter().filter_map(written);
    types
        .map(|name| Candidate::new(name, CompletionItemKind::STRUCT, Rank::Special))
        .collect()
}

fn types() -> Vec<Candidate> {
    let types = TYPES.into_iter();
    types
        .map(|name| Candidate::new(name, CompletionItemKind::CLASS, Rank::Special))
        .collect()
}

/// The tiles, and the Bels that need no tile before their name.
fn device_names<'d>(device: &'d Device) -> impl Iterator<Item = Candidate> + 'd {
    let tiles = device.tiles().filter_map(|tile| {
        let name = written(device.tile_name(tile))?;
        let tile_ = Candidate::new(name, CompletionItemKind::VALUE, Rank::Device);
        Some(tile_.with(device.tile_type_name(tile)))
    });
    let has_own_name = |bel: &SiteId| bel_name(device, *bel) == device.site_name(*bel);
    let bels = device.sites().filter(has_own_name).filter_map(|bel| {
        let name = written(device.site_name(bel))?;
        let bel_ = Candidate::new(name, CompletionItemKind::STRUCT, Rank::Device);
        Some(bel_.with(device.site_type(bel)))
    });
    tiles.chain(bels)
}

/// The settings and the LUT outputs of a Bel.
fn entries(device: &Device, bel: SiteId) -> Vec<Candidate> {
    let settings = device.settings(bel).iter().map(|setting| {
        let entry = Candidate::new(&setting.name, CompletionItemKind::PROPERTY, Rank::Special);
        entry.with(setting_values(device, bel, setting).replace('`', ""))
    });
    let outputs = device.luts(bel).iter().flat_map(|lut| {
        lut.outputs.iter().map(|output| {
            let name = format!("{}.{}", lut.name, output.name);
            let entry = Candidate::new(name, CompletionItemKind::PROPERTY, Rank::Special);
            entry.with(format!("logic of {}", output.inputs.join(", ")))
        })
    });
    settings.chain(outputs).collect()
}

/// The options of a setting or the inputs of a LUT, for the entry `name`.
fn options(device: &Device, bel: SiteId, name: &str) -> Vec<Candidate> {
    if let Ok(setting) = device.setting(bel, name) {
        let SettingKind::Options(options) = &setting.value else {
            return Vec::new();
        };
        let options = options.iter().map(|(option, _)| option_text(option));
        return options
            .map(|name| Candidate::new(name, CompletionItemKind::ENUM_MEMBER, Rank::Special))
            .collect();
    }
    let outputs = device.luts(bel).iter().flat_map(|lut| {
        let outputs = lut.outputs.iter();
        outputs.map(move |output| (format!("{}.{}", lut.name, output.name), &output.inputs))
    });
    let mut outputs = outputs.filter(|(known, _)| known == name);
    let inputs = outputs.next().map(|(_, inputs)| inputs.as_slice());
    let inputs = inputs
        .unwrap_or_default()
        .iter()
        .filter_map(|name| written(name));
    inputs
        .map(|name| Candidate::new(name, CompletionItemKind::FIELD, Rank::Special).with("input"))
        .collect()
}

fn kind_of(role: Role) -> CompletionItemKind {
    match role {
        Role::Macro => CompletionItemKind::CONSTRUCTOR,
        Role::Function => CompletionItemKind::FUNCTION,
        Role::File => CompletionItemKind::MODULE,
        Role::Instance => CompletionItemKind::CLASS,
        Role::Cell => CompletionItemKind::STRUCT,
        Role::Net => CompletionItemKind::EVENT,
        _ => CompletionItemKind::VARIABLE,
    }
}

fn kind_of_subject(subject: &Subject) -> CompletionItemKind {
    kind_of(match subject {
        Subject::Macro => Role::Macro,
        Subject::Function => Role::Function,
        Subject::File => Role::File,
        Subject::Instance => Role::Instance,
        Subject::Bel(_) => Role::Cell,
        Subject::Net { .. } => Role::Net,
        Subject::Tile(_) | Subject::Wire(_) | Subject::Pip(_) | Subject::Pin(_) | Subject::Data => {
            Role::Variable
        }
    })
}

fn named(value: &NamedValue, rank: Rank) -> Option<Candidate> {
    let detail = match value.text.as_str() {
        "" => value.kind.clone(),
        text => format!("{} = {text}", value.kind),
    };
    let name = written(&value.name)?;
    Some(Candidate::new(name, kind_of_subject(&value.subject), rank).with(detail))
}

/// The place of a completion in a text of version 2.
struct Context<'a> {
    device: &'a Device,
    words: Words<'a>,
    last: Option<LastProgram<'a>>,
    /// Where the open statement starts in the tokens.
    statement: usize,
}

impl Context<'_> {
    fn tokens(&self) -> &[Token] {
        &self.words.outline.tokens
    }

    fn statement(&self) -> &[Token] {
        &self.tokens()[self.statement..]
    }

    fn is(&self, token: Option<&Token>, text: &str) -> bool {
        token.is_some_and(|token| self.words.text_of(token) == text)
    }

    /// What `value` is at this place, or what it is as far as the text alone tells.
    fn value(&self, value: &str) -> Option<Reachable> {
        let evaluated = self
            .last
            .as_ref()
            .and_then(|last| last.reach(self.device, self.words.byte, Some(&expression(value)?)));
        evaluated.or_else(|| {
            let subject = self.words.subject(self.device, value)?;
            Some(Reachable::PartsOf(NamedValue {
                name: value.to_owned(),
                kind: String::new(),
                text: String::new(),
                subject,
            }))
        })
    }

    fn subject(&self, value: &str) -> Option<Subject> {
        match self.value(value)? {
            Reachable::Names(_) => None,
            Reachable::PartsOf(value) => Some(value.subject),
        }
    }

    fn bel(&self, value: &str) -> Option<SiteId> {
        match self.subject(value)? {
            Subject::Bel(bel) => Some(bel),
            _ => None,
        }
    }

    /// What can be after `VALUE.` or `VALUE/`.
    fn parts(&self, is_wire: bool) -> Vec<Candidate> {
        let (_, before) = self
            .tokens()
            .split_last()
            .expect("a mark is before the place");
        let Some(value) = last_value(self.words.text, before) else {
            return Vec::new();
        };
        let device = self.device;
        match self.value(&self.words.text[value]) {
            Some(Reachable::Names(names)) if !is_wire => names
                .iter()
                .filter_map(|name| named(name, Rank::Special))
                .collect(),
            Some(Reachable::PartsOf(value)) => match value.subject {
                Subject::Tile(tile) if is_wire => wires(device, tile),
                Subject::Tile(tile) => bels(device, tile),
                Subject::Bel(bel) if !is_wire => pins(device, bel),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// The names that an expression can use.
    fn names(&self) -> Vec<Candidate> {
        let last = self.last.as_ref();
        let values = last.and_then(|last| last.reach(self.device, self.words.byte, None));
        let values = match values {
            Some(Reachable::Names(names)) => names,
            _ => Vec::new(),
        };
        let outline = &self.words.outline;
        let visible = outline
            .visible
            .iter()
            .map(|&index| &outline.definitions[index]);
        let own = self.statement().first().map(|first| first.start);
        let visible = visible.filter(|definition| Some(definition.bytes.start) != own);
        let from_text = visible.filter_map(|definition| {
            let value = values.iter().find(|value| value.name == definition.name);
            let is_callable = matches!(definition.role, Role::Macro | Role::Function);
            match value.filter(|_| !is_callable) {
                Some(value) => named(value, Rank::Name),
                None => {
                    let name = written(&definition.name)?;
                    let candidate = Candidate::new(name, kind_of(definition.role), Rank::Name);
                    Some(candidate.with(self.words.definition_text(definition)))
                }
            }
        });
        let mut names: Vec<_> = from_text.collect();
        let imported = values
            .iter()
            .filter(|value| outline.find(&value.name).is_none());
        names.extend(imported.filter_map(|value| named(value, Rank::Name)));
        names.extend(LIBRARY.iter().map(|function| {
            Candidate {
                summary: Some(function.summary),
                ..Candidate::new(function.name, CompletionItemKind::FUNCTION, Rank::Library)
                    .with(function.to_string())
            }
        }));
        names
    }

    fn general(&self) -> Vec<Candidate> {
        let mut names = self.names();
        names.extend(device_names(self.device));
        names
    }

    /// The wire at the end of the path before the last link.
    fn end_of_path(&self) -> Option<(WireId, TileId)> {
        let mut before = self.statement();
        let mut last = None;
        loop {
            let (link, path) = before.split_last()?;
            if !matches!(link.kind, TokenKind::Link(_)) {
                return None;
            }
            let value = last_value(self.words.text, path)?;
            let text = &self.words.text[value.clone()];
            let is_plain = path.last()?.start == value.start;
            let last = *last.get_or_insert(text);
            let subject = match text.split_once('/') {
                Some((tile, _)) if text != last => self.subject(&format!("{tile}/{last}")),
                _ => self.subject(text),
            };
            match subject {
                Some(Subject::Wire(wire)) => {
                    let tile = text.split_once('/')?.0;
                    let Some(Subject::Tile(tile)) = self.subject(tile) else {
                        return None;
                    };
                    return Some((wire, tile));
                }
                Some(Subject::Pin(pin)) if text == last => {
                    let tile = self.device.site_tile(pin.site);
                    return Some((self.device.pin(pin.site, &pin.name).ok()?, tile));
                }
                _ if is_plain => {
                    let count = path.partition_point(|token| token.end <= value.start);
                    before = &path[..count];
                }
                _ => return None,
            }
        }
    }

    /// The wires that a PIP reaches from the end of the path, and the input pins there.
    fn next_steps(&self) -> Vec<Candidate> {
        let Some((wire, tile)) = self.end_of_path() else {
            return Vec::new();
        };
        let device = self.device;
        let node = device.node(wire);
        let hops = device.downhill(node).into_iter().filter_map(|pip| {
            let name = device.pip_name(pip);
            let wire = written(&name.destination)?;
            let step = match name.tile == device.tile_name(tile) {
                true => wire,
                false => format!("{}/{wire}", written(&name.tile)?),
            };
            let step = Candidate::new(step, CompletionItemKind::FIELD, Rank::Special);
            Some(step.with(name.text(fasm::Version::V2)))
        });
        let ends = device.pins(node).into_iter();
        let ends = ends
            .filter(|pin| pin.direction == PinDirection::Input)
            .filter_map(|pin| {
                let tile = device.tile_name(device.site_tile(pin.site));
                let bel = bel_name(device, pin.site);
                let name = match device.site_name(pin.site) == bel {
                    true => format!("{}.{}", written(bel)?, written(&pin.name)?),
                    false => {
                        let [tile, bel, pin] = [tile, bel, &pin.name].map(written);
                        format!("{}.{}.{}", tile?, bel?, pin?)
                    }
                };
                Some(Candidate::new(name, CompletionItemKind::FIELD, Rank::Special).with("input"))
            });
        let mut steps: Vec<_> = hops.chain(ends).collect();
        steps.sort_by(|one, other| one.text.cmp(&other.text));
        steps.dedup_by(|one, other| one.text == other.text);
        steps
    }

    /// The types and the kinds of Bel in the first line of a macro or a function.
    fn signature(&self) -> Vec<Candidate> {
        let tokens = self.statement();
        let last = tokens.last();
        let owner = tokens.len().checked_sub(2).map(|owner| &tokens[owner]);
        let is_type = self.is(last, ":")
            || last.is_some_and(|last| last.kind == TokenKind::Link(Link::Path))
            || self.is(last, "<") && self.is(owner, "List");
        if is_type {
            types()
        } else if self.is(last, "<") && self.is(owner, "Bel") {
            bel_types(self.device)
        } else {
            Vec::new()
        }
    }

    fn entry(&self, bel: &Range<usize>) -> Vec<Candidate> {
        let bel = self.bel(&self.words.text[bel.clone()]);
        let tokens = self.statement();
        let Some(equals) = tokens.iter().position(|token| self.is(Some(token), "=")) else {
            let known = bel.map_or_else(Vec::new, |bel| entries(self.device, bel));
            let words = ["for", "if"].map(Candidate::keyword);
            let words = words.into_iter().filter(|_| tokens.is_empty());
            return known.into_iter().chain(words).collect();
        };
        let name = tokens[0].start..tokens[equals].start;
        let name = self.words.text[name].trim();
        let mut found = bel.map_or_else(Vec::new, |bel| options(self.device, bel, name));
        found.append(&mut self.names());
        found
    }

    /// Whether the place is in the name of an entry, which can have dots.
    fn is_name_of_entry(&self) -> bool {
        let blocks = self.words.outline.blocks.iter().rev();
        let mut blocks = blocks.skip_while(|block| matches!(block, BlockKind::For | BlockKind::If));
        let is_part =
            |token: &Token| token.kind == TokenKind::Name || self.words.text_of(token) == ".";
        matches!(blocks.next(), Some(BlockKind::Config(_))) && self.statement().iter().all(is_part)
    }

    fn candidates(&self) -> Vec<Candidate> {
        let tokens = self.statement();
        let first = tokens.first();
        if self.is(first, "macro") || self.is(first, "fn") {
            return self.signature();
        }
        let last = tokens.last();
        let is_condition = ["for", "if", "else"]
            .into_iter()
            .any(|word| self.is(first, word));
        let blocks = self.words.outline.blocks.iter().rev();
        let mut blocks = blocks.skip_while(|block| matches!(block, BlockKind::For | BlockKind::If));
        if let Some(BlockKind::Config(bel)) = blocks.next()
            && !is_condition
        {
            return self.entry(bel);
        }
        if self.is(last, ".") || self.is(last, "/") {
            return self.parts(self.is(last, "/"));
        }
        if last.is_some_and(|last| matches!(last.kind, TokenKind::Link(_))) {
            let mut steps = self.next_steps();
            steps.append(&mut self.general());
            return steps;
        }
        if self.is(first, "import") || self.is(last, "for") {
            return Vec::new();
        }
        if self.is(first, "for") && tokens.len() == 2 {
            return vec![Candidate::keyword("in")];
        }
        let mut found = self.general();
        if tokens.is_empty() {
            found.extend(STATEMENTS.map(Candidate::keyword));
            let blocks = &self.words.outline.blocks;
            if blocks.contains(&BlockKind::Function) {
                found.push(Candidate::keyword("return"));
            }
        }
        found
    }
}

impl Place {
    pub(crate) fn completions(&self, device: &Device) -> Option<CompletionList> {
        let (mut found, typed) = match self.is_program() {
            true => self.completions_of_name(device)?,
            false => self.completions_of_line(device)?,
        };
        let range = self.text.range(&typed, self.encoding);
        let typed = &self.text.as_ref()[typed];
        found.retain(|candidate| candidate.text.contains(typed));
        let is_incomplete = found.len() > MOST_ITEMS;
        found.sort_by_key(|candidate| candidate.rank);
        found.truncate(MOST_ITEMS);
        let items = found
            .into_iter()
            .map(|candidate| candidate.into_item(range));
        Some(CompletionList {
            is_incomplete,
            items: items.collect(),
        })
    }

    fn completions_of_line(&self, device: &Device) -> Option<(Vec<Candidate>, Range<usize>)> {
        let (wanted, typed) = Lines::new(self.text.as_ref()).wanted(device, self.byte())?;
        let found = match wanted {
            Wanted::PinOf(site) => pins(device, site),
            Wanted::Site(kind) => {
                let sites = device
                    .sites()
                    .filter(|site| device.site_type(*site) == kind);
                let candidate = |site| {
                    let name = device.site_name(site);
                    Candidate::new(name, CompletionItemKind::VALUE, Rank::Special)
                        .with(device.tile_name(device.site_tile(site)))
                };
                sites.map(candidate).collect()
            }
        };
        Some((found, typed))
    }

    fn completions_of_name(&self, device: &Device) -> Option<(Vec<Candidate>, Range<usize>)> {
        let (text, byte) = (self.text.as_ref(), self.byte());
        let start = start_of_name(text, byte)?;
        let outline = Outline::up_to(text, start, Some(device));
        let statement = match outline.open_statement {
            Some(start) => outline.tokens.partition_point(|token| token.start < start),
            None => outline.tokens.len(),
        };
        let context = Context {
            device,
            words: Words {
                text,
                byte,
                outline,
            },
            last: self.last_program(),
            statement,
        };
        let is_entry = context.is_name_of_entry();
        let start = match context.statement().first().filter(|_| is_entry) {
            Some(first) => first.start,
            None => start,
        };
        Some((context.candidates(), start..byte))
    }
}

/// Where the name that ends at `byte` starts. `None` in a comment, a number or a name of a file.
fn start_of_name(text: &str, byte: usize) -> Option<usize> {
    let line = text[..byte].rfind('\n').map_or(0, |end| end + 1);
    let last = fasm::language::tokens(&text[line..byte]).last();
    let Some(last) = last.filter(|last| line + last.end == byte) else {
        return Some(byte);
    };
    match last.kind {
        TokenKind::Comment | TokenKind::Number => None,
        TokenKind::Name | TokenKind::Keyword | TokenKind::Str => Some(line + last.start),
        TokenKind::Link(_) | TokenKind::Mark | TokenKind::LineEnd => Some(byte),
    }
}
