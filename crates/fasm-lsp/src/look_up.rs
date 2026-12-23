use crate::files::{Documents, Source, is_program, uri};
use crate::outline::{Definition, Outline, Role, Word, last_value, plain};
use crate::text::{Difference, Encoding, Text};
use crate::tree::Tree;
use crate::version1::Lines;
use fasm::FileId;
use fasm::language::{Expression, LoadedProgram, TextRange, Token, parse_expression};
use fasm_device::{Device, Reachable, SiteId, SitePin, Subject, name_at, names_at};
use ls_types::{Location, Position};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

/// The most definitions that a name goes through to a Bel.
const MOST_NAMES: usize = 8;

/// A place in an open file, and what the server knows about the file.
pub(crate) struct Place {
    pub(crate) text: Text,
    pub(crate) position: Position,
    pub(crate) encoding: Encoding,
    /// The last design that was read from the file, if there is one.
    pub(crate) tree: Option<Arc<Tree>>,
    pub(crate) path: PathBuf,
    pub(crate) open: Documents,
}

/// The last program that was read from the file, which can be older than the text.
pub(crate) struct LastProgram<'a> {
    tree: &'a Tree,
    program: &'a LoadedProgram,
    pub(crate) difference: Difference,
}

fn bytes(range: TextRange) -> Range<usize> {
    range.start as usize..range.end as usize
}

impl LastProgram<'_> {
    /// What the name at `byte` of the new text stands for, and its place in that text.
    pub(crate) fn name(&self, device: &Device, byte: usize) -> Option<fasm_device::NameUse> {
        let byte = self.difference.to_old(byte)?;
        name_at(self.program, device, FileId::MAIN, byte as u32)
    }

    /// The names that a statement at `byte` of the new text can use, or the parts of `owner`.
    pub(crate) fn reach(
        &self,
        device: &Device,
        byte: usize,
        owner: Option<&Expression>,
    ) -> Option<Reachable> {
        let byte = self.difference.to_old(byte);
        let byte = byte.unwrap_or(self.difference.old.start) as u32;
        names_at(self.program, device, FileId::MAIN, byte, owner)
    }

    /// The text of the name that is defined at `range`, such as the signature of a macro.
    pub(crate) fn statement(&self, (file, range): (FileId, TextRange)) -> Option<String> {
        let source = self.tree.file(file).text.as_ref();
        let outline = Outline::of(source, None);
        let start = range.start as usize;
        let mut definitions = outline.definitions.iter();
        let definition = definitions.find(|definition| definition.bytes.start == start)?;
        Some(source[definition.statement.clone()].to_owned())
    }

    /// The files that the main file imports with the path `written`, or with no name.
    fn imports(&self, written: Option<&str>) -> impl Iterator<Item = &Source> {
        let main = &self.program.files()[0];
        let imports = main.program.imports.iter().zip(&main.imports);
        let wanted = imports.filter(move |(import, _)| match written {
            Some(written) => *import.value.path.value == *written,
            None => import.value.name.is_none(),
        });
        wanted.filter_map(|(_, file)| Some(self.tree.file((*file)?)))
    }

    /// The file that the main file imports as `name`.
    fn import_as(&self, name: &str) -> Option<&Source> {
        let main = &self.program.files()[0];
        let mut imports = main.program.imports.iter().zip(&main.imports);
        let (_, file) = imports.find(|(import, _)| {
            let known = import.value.name.as_ref();
            known.is_some_and(|known| known.value.as_str() == name)
        })?;
        Some(self.tree.file((*file)?))
    }
}

/// The words of a text of version 2 and the place in it.
pub(crate) struct Words<'a> {
    pub(crate) text: &'a str,
    pub(crate) byte: usize,
    pub(crate) outline: Outline,
}

impl<'a> Words<'a> {
    pub(crate) fn definition_text(&self, definition: &Definition) -> &'a str {
        &self.text[definition.statement.clone()]
    }

    pub(crate) fn text_of(&self, token: &Token) -> &'a str {
        &self.text[token.bytes()]
    }

    pub(crate) fn value_up_to(&self, end: usize) -> Option<&'a str> {
        let tokens = &self.outline.tokens;
        let count = tokens.partition_point(|token| token.end <= end);
        Some(&self.text[last_value(self.text, &tokens[..count])?])
    }

    /// The part of the device that `value` names, as far as the text alone tells.
    pub(crate) fn subject(&self, device: &Device, value: &str) -> Option<Subject> {
        self.subject_after(device, value, MOST_NAMES)
    }

    fn subject_after(&self, device: &Device, value: &str, names: usize) -> Option<Subject> {
        let value = value.trim();
        if let Some(subject) = device_part(device, value) {
            return Some(subject);
        }
        let definition = self.outline.find(plain(value)).filter(|_| names > 0)?;
        let statement = self.definition_text(definition);
        if definition.role == Role::Parameter {
            let (_, kind) = statement.split_once("Bel<")?;
            let kind = plain(kind.split_once('>')?.0);
            let bels = device.sites().filter(|bel| device.site_type(*bel) == kind);
            return bels
                .max_by_key(|bel| device.settings(*bel).len())
                .map(Subject::Bel);
        }
        let (_, value) = statement.split_once('=')?;
        self.subject_after(device, value, names - 1)
    }
}

/// The tile, Bel, wire or pin with the name `text`.
fn device_part(device: &Device, text: &str) -> Option<Subject> {
    if let Some((tile, wire)) = text.split_once('/') {
        let wire = device.wire(device.tile(plain(tile)).ok()?, plain(wire));
        return wire.ok().map(Subject::Wire);
    }
    if let Ok(tile) = device.tile(plain(text)) {
        return Some(Subject::Tile(tile));
    }
    if let Some(bel) = bel(device, text) {
        return Some(Subject::Bel(bel));
    }
    let (owner, name) = text.rsplit_once('.')?;
    let site = bel(device, owner)?;
    let mut pins = device.site_pins(site);
    let (name, direction) = pins.find(|(pin, _)| *pin == plain(name))?;
    Some(Subject::Pin(SitePin {
        site,
        name: name.to_owned(),
        direction,
    }))
}

fn bel(device: &Device, text: &str) -> Option<SiteId> {
    device.site(plain(text)).ok().or_else(|| {
        let (tile, name) = text.split_once('.')?;
        let mut bels = device.sites_in(device.tile(plain(tile)).ok()?);
        bels.find(|bel| bel_name(device, *bel) == plain(name))
    })
}

/// The name of a Bel after that of its tile.
pub(crate) fn bel_name(device: &Device, bel: SiteId) -> &str {
    let (name, tile) = (device.site_name(bel), device.site_tile(bel));
    let short = name.strip_prefix(device.tile_name(tile));
    short
        .and_then(|rest| rest.strip_prefix('.'))
        .unwrap_or(name)
}

/// A value that the evaluator can read on its own.
pub(crate) fn expression(value: &str) -> Option<Expression> {
    parse_expression(value).ok()
}

impl Place {
    pub(crate) fn byte(&self) -> usize {
        self.text.byte(self.position, self.encoding)
    }

    pub(crate) fn is_program(&self) -> bool {
        is_program(self.text.as_ref())
    }

    pub(crate) fn last_program(&self) -> Option<LastProgram<'_>> {
        let tree = self.tree.as_deref()?;
        Some(LastProgram {
            tree,
            program: tree.program()?,
            difference: Difference::between(tree.source(None).text.as_ref(), self.text.as_ref()),
        })
    }

    pub(crate) fn words(&self, device: Option<&Device>) -> Words<'_> {
        let text = self.text.as_ref();
        Words {
            text,
            byte: self.byte(),
            outline: Outline::of(text, device),
        }
    }

    pub(crate) fn definition(&self, device: Option<&Device>) -> Option<Location> {
        if !self.is_program() {
            let found = Lines::new(self.text.as_ref()).definition(self.byte())?;
            return Some(self.location_here(&found));
        }
        let words = self.words(device);
        let (place, word) = words.outline.word_at(words.byte)?;
        if let Some(definition) = words.outline.definition_of(word) {
            return Some(self.location_here(&definition.bytes));
        }
        let last = self.last_program()?;
        if word.role == Role::String {
            let written = words.text[word.bytes()].trim_matches('"');
            let mut files = last.imports(Some(written));
            return files.next().map(|source| self.location(source, 0..0));
        }
        let evaluated = device.and_then(|device| last.name(device, word.bytes().start));
        if let Some((file, range)) = evaluated.and_then(|name| name.origin) {
            return Some(self.location(last.tree.file(file), bytes(range)));
        }
        self.imported(&last, &words, place, word)
    }

    /// The definition in an imported file, as far as the texts alone tell.
    fn imported(
        &self,
        last: &LastProgram<'_>,
        words: &Words<'_>,
        place: usize,
        word: &Word,
    ) -> Option<Location> {
        let name = plain(&words.text[word.bytes()]);
        let owner = place
            .checked_sub(1)
            .map(|owner| &words.outline.words[owner]);
        let owner = owner.filter(|owner| {
            words.text[owner.bytes().end..word.bytes().start] == *"." && owner.role == Role::File
        });
        let files: Vec<_> = match owner {
            Some(owner) => (last.import_as(plain(&words.text[owner.bytes()])))
                .into_iter()
                .collect(),
            None => last.imports(None).collect(),
        };
        files.into_iter().find_map(|source| {
            let outline = Outline::of(source.text.as_ref(), None);
            let definition = outline.find(name)?;
            Some(self.location(source, definition.bytes.clone()))
        })
    }

    fn location_here(&self, bytes: &Range<usize>) -> Location {
        let range = self.text.range(bytes, self.encoding);
        Location::new(uri(&self.path, &self.open), range)
    }

    /// Where a part of a file that was read is in the text that the editor has now.
    fn location(&self, source: &Source, bytes: Range<usize>) -> Location {
        let open = self.open.get(&source.path);
        let now = open.map_or(&source.text, |open| &open.text);
        let difference = Difference::between(source.text.as_ref(), now.as_ref());
        let bytes = difference.to_new(bytes.start)..difference.to_new(bytes.end);
        Location::new(
            uri(&source.path, &self.open),
            now.range(&bytes, self.encoding),
        )
    }
}
