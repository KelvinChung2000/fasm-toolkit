//! The names and the blocks of a program of version 2, as its text alone tells them.
//!
//! The text can have faults, so this does not use the parser. The evaluator knows the values.

use fasm::Link;
use fasm::language::{Token, TokenKind, tokens};
use fasm_device::{Device, LIBRARY, LibraryFunction};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// What a part of a text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Keyword,
    Comment,
    String,
    Number,
    Operator,
    Link,
    Gap,
    Type,
    Macro,
    Function,
    Library,
    Parameter,
    Variable,
    Cell,
    Net,
    Instance,
    File,
    /// A name of an instance, a group or an imported file.
    Member,
    Tile,
    Bel,
    Wire,
    Pin,
    Setting,
    /// The option of a setting, or the input of a LUT.
    Option,
    Annotation,
    Feature,
}

/// What can follow a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Loc,
    Bel,
    Pin,
    Macro,
    Instance,
    File,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Word {
    start: u32,
    end: u32,
    pub(crate) role: Role,
    /// The place in [`Outline::definitions`] of the name that the word is.
    definition: Option<u32>,
}

impl Word {
    pub(crate) fn new(bytes: Range<usize>, role: Role) -> Self {
        let offset = |byte| u32::try_from(byte).expect("an open text has at most `u32::MAX` bytes");
        Self {
            start: offset(bytes.start),
            end: offset(bytes.end),
            role,
            definition: None,
        }
    }

    pub(crate) fn bytes(&self) -> Range<usize> {
        self.start as usize..self.end as usize
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Definition {
    pub(crate) name: String,
    pub(crate) role: Role,
    pub(crate) bytes: Range<usize>,
    /// The text that tells what the name is, such as the signature of a macro.
    pub(crate) statement: Range<usize>,
    shape: Shape,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlockKind {
    File,
    Macro,
    Function,
    For,
    If,
    /// The entries for the Bel that this part of the text names.
    Config(Range<usize>),
}

struct Block {
    kind: BlockKind,
    /// The names of the block, unless they belong to the one around it.
    names: Option<HashMap<String, usize>>,
}

/// The words of a text, in its order, and the names that it defines.
pub(crate) struct Outline {
    pub(crate) words: Vec<Word>,
    pub(crate) definitions: Vec<Definition>,
    /// The blocks that are open at the end of the text.
    pub(crate) blocks: Vec<BlockKind>,
    /// The names that a statement at the end of the text can use.
    pub(crate) visible: Vec<usize>,
    /// Where the last statement starts, if it is not finished.
    pub(crate) open_statement: Option<usize>,
    pub(crate) tokens: Vec<Token>,
}

impl Outline {
    pub(crate) fn of(text: &str, device: Option<&Device>) -> Self {
        Self::up_to(text, text.len(), device)
    }

    /// The outline of the text before `end`. A macro or a function can be below that.
    pub(crate) fn up_to(text: &str, end: usize, device: Option<&Device>) -> Self {
        let mut tokens: Vec<_> = tokens(text).collect();
        let (definitions, names) = callables(text, &tokens);
        tokens.truncate(tokens.partition_point(|token| token.end <= end));
        let reader = Reader {
            text,
            device,
            words: Vec::with_capacity(tokens.len()),
            tokens,
            at: 0,
            definitions,
            blocks: vec![Block {
                kind: BlockKind::File,
                names: Some(names),
            }],
            open_statement: None,
            has_opened: false,
        };
        reader.read()
    }

    /// The word at `byte`, or the one that ends there.
    pub(crate) fn word_at(&self, byte: usize) -> Option<(usize, &Word)> {
        let count = self
            .words
            .partition_point(|word| word.bytes().start <= byte);
        let last = count.checked_sub(1)?;
        let word = &self.words[last];
        (byte <= word.bytes().end).then_some((last, word))
    }

    pub(crate) fn definition_of(&self, word: &Word) -> Option<&Definition> {
        word.definition
            .map(|index| &self.definitions[index as usize])
    }

    pub(crate) fn find(&self, name: &str) -> Option<&Definition> {
        let mut visible = self.visible.iter().map(|&index| &self.definitions[index]);
        visible.find(|definition| definition.name == name)
    }
}

/// The value that ends with the last of `tokens`, such as `s[i - 1].q`.
pub(crate) fn last_value(text: &str, tokens: &[Token]) -> Option<Range<usize>> {
    let is = |token: &Token, marks: &[&str]| marks.contains(&&text[token.bytes()]);
    let end = tokens.last()?.end;
    let mut first = tokens.len() - 1;
    loop {
        let mut depth = 0_usize;
        while is(&tokens[first], &[")", "]", ">"]) || depth > 0 {
            if is(&tokens[first], &[")", "]", ">"]) {
                depth += 1;
            } else if is(&tokens[first], &["(", "[", "<"]) {
                depth -= 1;
            }
            let has_owner = first > 0 && tokens[first - 1].end == tokens[first].start;
            if depth == 0 && !has_owner {
                return Some(tokens[first].start..end);
            }
            first = first.checked_sub(1)?;
        }
        if tokens[first].kind != TokenKind::Name {
            return None;
        }
        let has_owner = first > 1 && is(&tokens[first - 1], &[".", "/"]);
        if !has_owner {
            return Some(tokens[first].start..end);
        }
        first -= 2;
    }
}

/// A name without its backticks.
pub(crate) fn plain(name: &str) -> &str {
    name.trim_matches('`')
}

/// The macros and functions, which are known above their lines too.
fn callables(text: &str, tokens: &[Token]) -> (Vec<Definition>, HashMap<String, usize>) {
    let mut definitions = Vec::new();
    let mut names = HashMap::new();
    for (index, pair) in tokens.windows(2).enumerate() {
        let [keyword, name] = pair else { continue };
        let (role, shape) = match (keyword.kind, &text[keyword.bytes()]) {
            (TokenKind::Keyword, "macro") => (Role::Macro, Shape::Macro),
            (TokenKind::Keyword, "fn") => (Role::Function, Shape::Other),
            _ => continue,
        };
        if name.kind == TokenKind::Name {
            let written = plain(&text[name.bytes()]).to_owned();
            names.entry(written.clone()).or_insert(definitions.len());
            definitions.push(Definition {
                name: written,
                role,
                bytes: name.bytes(),
                statement: keyword.start..signature_end(text, &tokens[index + 1..]),
                shape,
            });
        }
    }
    (definitions, names)
}

/// The end of the first line of a macro or a function, whose brackets can have more lines.
fn signature_end(text: &str, tokens: &[Token]) -> usize {
    let (mut depth, mut end) = (0_usize, tokens[0].end);
    for token in tokens {
        match &text[token.bytes()] {
            "{" => break,
            "(" => depth += 1,
            ")" => depth = depth.saturating_sub(1),
            _ if depth == 0 && matches!(token.kind, TokenKind::LineEnd | TokenKind::Comment) => {
                break;
            }
            _ => {}
        }
        end = token.end;
    }
    end
}

/// What an expression has.
#[derive(Default)]
struct Facts {
    is_path: bool,
    /// What the only value of the expression is.
    shape: Option<Shape>,
}

/// The part of an expression between two brackets, or all of it.
struct Level {
    close: Option<&'static str>,
    /// What the value before the next token is.
    shape: Option<Shape>,
    has_wire: bool,
}

struct Reader<'t> {
    text: &'t str,
    device: Option<&'t Device>,
    tokens: Vec<Token>,
    at: usize,
    words: Vec<Word>,
    definitions: Vec<Definition>,
    blocks: Vec<Block>,
    open_statement: Option<usize>,
    /// Whether the statement opened a block, so that another one can follow in its line.
    has_opened: bool,
}

impl<'t> Reader<'t> {
    fn read(mut self) -> Outline {
        self.header();
        while let Some(token) = self.peek() {
            match token.kind {
                TokenKind::LineEnd => self.at += 1,
                TokenKind::Comment => self.push(Role::Comment),
                _ if self.is_next("}") => {
                    self.at += 1;
                    if self.blocks.len() > 1 {
                        self.blocks.pop();
                    }
                }
                _ => {
                    self.open_statement = Some(token.start);
                    self.has_opened = false;
                    self.statement();
                    if !self.has_opened {
                        self.end_of_statement();
                    }
                }
            }
        }
        let names = self
            .blocks
            .iter()
            .rev()
            .filter_map(|block| block.names.as_ref());
        let mut visible: Vec<usize> = names.flat_map(|names| names.values().copied()).collect();
        let mut known = HashSet::new();
        visible.retain(|&index| known.insert(self.definitions[index].name.as_str()));
        visible.sort_unstable();
        Outline {
            visible,
            words: self.words,
            definitions: self.definitions,
            blocks: self.blocks.into_iter().map(|block| block.kind).collect(),
            open_statement: self.open_statement,
            tokens: self.tokens,
        }
    }

    fn peek(&self) -> Option<Token> {
        self.tokens.get(self.at).copied()
    }

    fn text_of(&self, token: Token) -> &'t str {
        &self.text[token.bytes()]
    }

    fn is_next(&self, text: &str) -> bool {
        self.is_at(self.at, text)
    }

    fn is_at(&self, place: usize, text: &str) -> bool {
        let token = self.tokens.get(place);
        token.is_some_and(|token| {
            matches!(token.kind, TokenKind::Mark | TokenKind::Keyword)
                && self.text_of(*token) == text
        })
    }

    fn is_kind(&self, kind: TokenKind) -> bool {
        self.peek().is_some_and(|token| token.kind == kind)
    }

    /// Makes a word of the next token.
    fn push(&mut self, role: Role) {
        self.push_name(role, None);
    }

    fn push_name(&mut self, role: Role, definition: Option<usize>) {
        self.words.push(Word {
            definition: definition.map(|index| index as u32),
            ..Word::new(self.tokens[self.at].bytes(), role)
        });
        self.at += 1;
    }

    fn skip(&mut self, mark: &str) -> bool {
        let is_next = self.is_next(mark);
        self.at += usize::from(is_next);
        is_next
    }

    fn operator(&mut self, mark: &str) -> bool {
        let is_next = self.is_next(mark);
        if is_next {
            self.push(Role::Operator);
        }
        is_next
    }

    fn keyword(&mut self, word: &str) -> bool {
        let is_next = self.is_next(word);
        if is_next {
            self.push(Role::Keyword);
        }
        is_next
    }

    fn lookup(&self, name: &str) -> Option<usize> {
        let names = self
            .blocks
            .iter()
            .rev()
            .filter_map(|block| block.names.as_ref());
        names.into_iter().find_map(|names| names.get(name).copied())
    }

    fn is_in_config(&self) -> bool {
        let kinds = self.blocks.iter().rev().map(|block| &block.kind);
        let mut own = kinds.skip_while(|kind| matches!(kind, BlockKind::For | BlockKind::If));
        matches!(own.next(), Some(BlockKind::Config(_)))
    }

    fn open(&mut self, kind: BlockKind, names: Option<HashMap<String, usize>>) {
        if self.skip("{") {
            self.has_opened = true;
            self.open_statement = None;
            self.blocks.push(Block { kind, names });
        }
    }

    fn header(&mut self) {
        let is_word =
            |this: &Self, word: &str| this.peek().is_some_and(|token| this.text_of(token) == word);
        if !is_word(self, "fasmpp") {
            return;
        }
        self.push(Role::Keyword);
        self.end_of_statement();
        while let Some(token) = self.peek() {
            match token.kind {
                TokenKind::LineEnd => self.at += 1,
                TokenKind::Comment => self.push(Role::Comment),
                _ => break,
            }
        }
        if is_word(self, "design") {
            self.push(Role::Keyword);
            self.end_of_statement();
        }
    }

    /// Gives a role to what is left of the line, which has a fault if it is a statement.
    fn end_of_statement(&mut self) {
        while let Some(token) = self.peek() {
            match token.kind {
                TokenKind::LineEnd => {
                    self.open_statement = None;
                    return;
                }
                TokenKind::Comment => {
                    self.open_statement = None;
                    self.push(Role::Comment);
                }
                TokenKind::Str => self.push(Role::String),
                TokenKind::Number => self.push(Role::Number),
                TokenKind::Keyword => self.push(Role::Keyword),
                TokenKind::Link(link) => self.push(role_of(link)),
                TokenKind::Name => self.push(Role::Variable),
                TokenKind::Mark if self.is_next("}") => {
                    self.open_statement = None;
                    return;
                }
                TokenKind::Mark if self.is_next("=") => self.push(Role::Operator),
                TokenKind::Mark => self.at += 1,
            }
        }
    }

    fn statement(&mut self) {
        let is_in_config = self.is_in_config();
        if self.is_next("macro") || self.is_next("fn") {
            self.callable();
        } else if self.is_next("for") {
            self.for_();
        } else if self.is_next("if") || self.is_next("else") {
            self.keyword("else");
            if self.keyword("if") {
                self.expression(false);
            }
            self.open(BlockKind::If, None);
        } else if self.keyword("return") {
            self.expression(false);
        } else if self.keyword("import") {
            if self.is_kind(TokenKind::Str) {
                self.push(Role::String);
            }
            if self.keyword("as") {
                self.define(Role::File, Shape::File);
            }
        } else if is_in_config {
            self.entry();
        } else {
            self.named();
        }
    }

    /// The text of the statement from its start to the last token, without what follows.
    fn statement_text(&self) -> Range<usize> {
        let start = self.open_statement.unwrap_or(0);
        let last = self.tokens[..self.at].last();
        start..last.map_or(start, |token| token.end.max(start))
    }

    /// Makes a word and a definition of the next token, if that is a name.
    fn define(&mut self, role: Role, shape: Shape) -> Option<usize> {
        let token = self.peek().filter(|token| token.kind == TokenKind::Name)?;
        let index = self.definitions.len();
        self.push_name(role, Some(index));
        let definition = Definition {
            name: plain(self.text_of(token)).to_owned(),
            role,
            bytes: token.bytes(),
            statement: self.statement_text(),
            shape,
        };
        self.add(definition);
        Some(index)
    }

    /// Adds a name to the inner block that has names.
    fn add(&mut self, definition: Definition) {
        let index = self.definitions.len();
        let mut names = self
            .blocks
            .iter_mut()
            .rev()
            .filter_map(|block| block.names.as_mut());
        let names = names.next().expect("a file has names");
        names.insert(definition.name.clone(), index);
        self.definitions.push(definition);
    }

    fn callable(&mut self) {
        let kind = match self.is_next("macro") {
            true => BlockKind::Macro,
            false => BlockKind::Function,
        };
        self.push(Role::Keyword);
        let name = self.peek().filter(|token| token.kind == TokenKind::Name);
        let known = name.and_then(|name| {
            let start = name.start;
            (self.definitions.iter()).position(|known| known.bytes.start == start)
        });
        if let Some(known) = known {
            self.push_name(self.definitions[known].role, Some(known));
        }
        self.blocks.push(Block {
            kind: kind.clone(),
            names: Some(HashMap::new()),
        });
        if self.skip("<") {
            self.parameters(">");
        }
        if self.skip("(") {
            self.parameters(")");
        }
        if self.is_kind(TokenKind::Link(Link::Path)) {
            self.push(Role::Operator);
            self.type_();
        }
        let parameters = self.blocks.pop().and_then(|block| block.names);
        self.open(kind, parameters);
    }

    fn parameters(&mut self, close: &str) {
        while let Some(token) = self.peek() {
            match token.kind {
                TokenKind::Name => {
                    let defined = self.define(Role::Parameter, Shape::Other);
                    if self.skip(":") {
                        let start = token.start;
                        let shape = self.type_();
                        let end = self.tokens[self.at - 1].end;
                        let index = defined.expect("the token is a name");
                        self.definitions[index].shape = shape;
                        self.definitions[index].statement = start..end;
                    }
                }
                TokenKind::Comment => self.push(Role::Comment),
                TokenKind::LineEnd if !self.is_at_statement(self.at + 1) => self.at += 1,
                TokenKind::Mark if self.is_next(",") => self.at += 1,
                _ => {
                    self.skip(close);
                    return;
                }
            }
        }
    }

    /// A type such as `List<Bel<LUT4>>`. The answer is what a value of it is.
    fn type_(&mut self) -> Shape {
        let Some(first) = self.peek().filter(|token| token.kind == TokenKind::Name) else {
            return Shape::Other;
        };
        let shape = match self.text_of(first) {
            "Loc" => Shape::Loc,
            "Bel" => Shape::Bel,
            "Macro" => Shape::Macro,
            "Instance" => Shape::Instance,
            _ => Shape::Other,
        };
        let mut levels = 0;
        loop {
            if self.is_kind(TokenKind::Name) {
                self.push(Role::Type);
            } else if self.skip("<") {
                levels += 1;
            } else if levels > 0 && self.skip(">") {
                levels -= 1;
            } else {
                return shape;
            }
        }
    }

    fn for_(&mut self) {
        self.keyword("for");
        let name = self.peek().filter(|token| token.kind == TokenKind::Name);
        self.blocks.push(Block {
            kind: BlockKind::For,
            names: Some(HashMap::new()),
        });
        let defined = name.and_then(|_| self.define(Role::Variable, Shape::Other));
        let names = self.blocks.pop().and_then(|block| block.names);
        if self.keyword("in") {
            self.expression(false);
        }
        if let Some(defined) = defined {
            self.definitions[defined].statement = self.statement_text();
        }
        self.open(BlockKind::For, names);
    }

    /// `NAME.NAME[BITS] = VALUE { ANNOTATIONS }`
    fn entry(&mut self) {
        while self.is_kind(TokenKind::Name) {
            self.push(Role::Setting);
            if !self.skip(".") {
                break;
            }
        }
        if self.is_next("[") {
            self.expression(false);
        }
        if self.operator("=") {
            self.expression(true);
        }
        self.annotations();
    }

    fn annotations(&mut self) {
        if !self.skip("{") {
            return;
        }
        while let Some(token) = self.peek() {
            match token.kind {
                TokenKind::Name => self.push(Role::Annotation),
                TokenKind::Str => self.push(Role::String),
                TokenKind::Mark if self.is_next("=") => self.push(Role::Operator),
                TokenKind::Mark if self.is_next(",") || self.is_next(".") => self.at += 1,
                _ => {
                    self.skip("}");
                    return;
                }
            }
        }
    }

    /// A statement that starts with a name or a value.
    fn named(&mut self) {
        let (first, place) = (self.tokens[self.at], self.words.len());
        let start = self.at;
        let facts = self.expression(false);
        let is_name = first.kind == TokenKind::Name;
        if is_name && self.is_next("=") {
            return self.assignment(first, place, self.at > start + 1);
        }
        if self.is_next("{") {
            return self.open_after(start);
        }
        let ends = [TokenKind::LineEnd, TokenKind::Comment];
        let is_open = self.peek().is_none_or(|token| !ends.contains(&token.kind));
        let is_known = self
            .words
            .get(place)
            .is_some_and(|word| word.definition.is_some());
        let has_parts = self.at > start + 1;
        let is_call = (start..self.at).any(|at| self.is_at(at, "(") || self.is_at(at, "/"));
        if is_name && has_parts && !is_known && !is_call && !facts.is_path && !is_open {
            self.feature(place);
        }
    }

    /// Gives the words from `place` on the roles of a FASM feature.
    fn feature(&mut self, place: usize) {
        for word in &mut self.words[place..] {
            if !matches!(word.role, Role::Number | Role::Operator) {
                word.role = Role::Feature;
            }
        }
        self.words[place].role = Role::Tile;
    }

    /// The part of an assignment from the `=` on. `place` is that of the word `first`.
    fn assignment(&mut self, first: Token, place: usize, has_steps: bool) {
        let name = plain(self.text_of(first)).to_owned();
        let is_tile = match self.device {
            Some(device) => device.tile(&name).is_ok(),
            None => self.words[place].role == Role::Tile,
        };
        let targets = self.words.len();
        self.push(Role::Operator);
        let start = self.at;
        let facts = self.expression(false);
        let is_number = self.at == start + 1 && self.tokens[start].kind == TokenKind::Number;
        if is_tile && has_steps && is_number {
            self.feature_of(place, targets);
            return self.annotations();
        }
        let is_config = self.is_next("{");
        let (role, shape) = match (is_config, facts.is_path, facts.shape) {
            (true, ..) => (Role::Cell, Shape::Bel),
            (_, true, _) => (Role::Net, Shape::Other),
            (_, _, Some(Shape::Instance)) => (Role::Instance, Shape::Instance),
            (_, _, shape) => (Role::Variable, shape.unwrap_or(Shape::Other)),
        };
        let known = self.lookup(&name).filter(|_| has_steps);
        let index = known.unwrap_or(self.definitions.len());
        if known.is_none() {
            self.add_target(
                Definition {
                    name,
                    role,
                    bytes: first.bytes(),
                    statement: self.statement_text(),
                    shape,
                },
                has_steps,
            );
        }
        self.words[place].role = self.definitions[index].role;
        self.words[place].definition = Some(index as u32);
        if is_config {
            self.open_after(start);
        }
    }

    /// Opens the block of the Bel that the tokens from `start` name, if there is a name.
    fn open_after(&mut self, start: usize) {
        let kind = match self.at > start {
            true => BlockKind::Config(self.tokens[start].start..self.tokens[self.at - 1].end),
            false => BlockKind::If,
        };
        self.open(kind, None);
    }

    fn feature_of(&mut self, place: usize, end: usize) {
        for word in &mut self.words[place + 1..end] {
            if word.role != Role::Number {
                word.role = Role::Feature;
            }
        }
    }

    /// A name with steps belongs to the macro or the file around the loops.
    fn add_target(&mut self, definition: Definition, has_steps: bool) {
        if !has_steps {
            return self.add(definition);
        }
        let loops = (self.blocks.iter().rev())
            .take_while(|block| matches!(block.kind, BlockKind::For | BlockKind::If))
            .count();
        let index = self.definitions.len();
        let owner = self.blocks.len() - loops - 1;
        let names = self.blocks[owner].names.as_mut();
        let names = names.expect("a statement with a target is in a file, a macro or a function");
        names.insert(definition.name.clone(), index);
        self.definitions.push(definition);
    }

    /// Whether the tokens from `place` on can only start a new statement, so an open bracket
    /// before them has a fault.
    fn is_at_statement(&self, place: usize) -> bool {
        let mut at = place;
        while (self.tokens.get(at)).is_some_and(|token| token.kind == TokenKind::LineEnd) {
            at += 1;
        }
        let Some(token) = self.tokens.get(at) else {
            return false;
        };
        match token.kind {
            TokenKind::Keyword => !matches!(self.text_of(*token), "true" | "false"),
            TokenKind::Mark => self.text_of(*token) == "}",
            TokenKind::Name => {
                let line = self.tokens[at..].iter();
                let line = line.take_while(|token| {
                    !matches!(token.kind, TokenKind::LineEnd | TokenKind::Link(_))
                });
                line.into_iter().any(|token| self.text_of(*token) == "=")
            }
            _ => false,
        }
    }

    /// Reads an expression or a path up to a token that cannot belong to it. `has_options`
    /// tells that an unknown name is an option of a setting or an input of a LUT.
    fn expression(&mut self, has_options: bool) -> Facts {
        let mut facts = Facts::default();
        let mut is_single = true;
        let mut levels = vec![Level {
            close: None,
            shape: None,
            has_wire: false,
        }];
        while let Some(token) = self.peek() {
            let count = levels.len();
            let level = levels.last_mut().expect("an expression has a level");
            match token.kind {
                TokenKind::LineEnd if count > 1 && !self.is_at_statement(self.at + 1) => {
                    self.at += 1;
                }
                TokenKind::Comment if count > 1 => self.push(Role::Comment),
                TokenKind::LineEnd | TokenKind::Comment => break,
                TokenKind::Str | TokenKind::Number => {
                    level.shape = Some(Shape::Other);
                    self.push(match token.kind {
                        TokenKind::Str => Role::String,
                        _ => Role::Number,
                    });
                }
                TokenKind::Keyword => match self.text_of(token) {
                    "true" | "false" => {
                        level.shape = Some(Shape::Other);
                        self.push(Role::Keyword);
                    }
                    _ => break,
                },
                TokenKind::Link(link) => {
                    level.shape = None;
                    facts.is_path |= levels.iter().all(|level| level.close != Some(")"));
                    self.push(role_of(link));
                }
                TokenKind::Name => {
                    let (role, shape, definition) = self.start_of_value(token, level, has_options);
                    level.has_wire |= role == Role::Wire;
                    level.shape = Some(shape);
                    self.push_name(role, definition);
                }
                TokenKind::Mark => match self.text_of(token) {
                    "." | "/" if level.shape.is_some() => self.part(token, level),
                    open @ ("(" | "[" | "<") => {
                        let is_after_name = self.at > 0 && {
                            let last = self.tokens[self.at - 1];
                            last.kind == TokenKind::Name && last.end == token.start
                        };
                        if open == "<" && !is_after_name {
                            level.shape = None;
                            is_single = false;
                            self.push(Role::Operator);
                            continue;
                        }
                        let has_wire = level.has_wire;
                        self.at += 1;
                        levels.push(Level {
                            close: Some(match open {
                                "(" => ")",
                                "[" => "]",
                                _ => ">",
                            }),
                            shape: None,
                            has_wire,
                        });
                    }
                    close if level.close == Some(close) => {
                        self.at += 1;
                        levels.pop();
                        let level = levels.last_mut().expect("the outer level has no bracket");
                        level.shape = Some(match (close, level.shape) {
                            (")", Some(Shape::Macro)) => Shape::Instance,
                            (_, shape) => shape.unwrap_or(Shape::Other),
                        });
                    }
                    "," if count > 1 => {
                        level.shape = None;
                        self.at += 1;
                    }
                    ":" if level.close == Some("]") => self.at += 1,
                    "=" | "{" | "}" | ")" | "]" | "," | ":" => break,
                    "&" | "|" | "^" | "~" | "+" | "~+" | "-" | "*" | ".." | "==" | "!=" | "<="
                    | ">=" | ">" => {
                        level.shape = None;
                        is_single &= count > 1;
                        self.push(Role::Operator);
                    }
                    _ => self.at += 1,
                },
            }
        }
        facts.shape = levels[0].shape.filter(|_| is_single);
        facts
    }

    /// The `.NAME` or `/NAME` after a value.
    fn part(&mut self, mark: Token, level: &mut Level) {
        self.at += 1;
        let is_wire = self.text_of(mark) == "/";
        let name = self.peek().filter(|token| token.kind == TokenKind::Name);
        if name.is_none() {
            level.shape = None;
            return;
        }
        let is_called = self.is_at(self.at + 1, "(") || self.is_at(self.at + 1, "<");
        let (role, shape) = match level.shape {
            _ if is_wire => (Role::Wire, Shape::Other),
            Some(Shape::Loc) => (Role::Bel, Shape::Bel),
            Some(Shape::Bel) => (Role::Pin, Shape::Pin),
            _ if is_called => (Role::Macro, Shape::Macro),
            _ => (Role::Member, Shape::Other),
        };
        level.has_wire |= is_wire;
        level.shape = Some(shape);
        self.push(role);
    }

    /// The meaning of a name that nothing is before.
    fn start_of_value(
        &self,
        token: Token,
        level: &Level,
        has_options: bool,
    ) -> (Role, Shape, Option<usize>) {
        let name = plain(self.text_of(token));
        if let Some(index) = self.lookup(name) {
            let Definition { role, shape, .. } = self.definitions[index];
            return (role, shape, Some(index));
        }
        let is_followed_by = |text| self.is_at(self.at + 1, text);
        let has_parts = [".", "/", "(", "<"].into_iter().any(is_followed_by);
        let (role, shape) = if has_options && !has_parts {
            (Role::Option, Shape::Other)
        } else if LIBRARY
            .iter()
            .any(|function: &LibraryFunction| function.name == name)
        {
            let shape = match name {
                "loc" => Shape::Loc,
                "bel" => Shape::Bel,
                "pin" => Shape::Pin,
                _ => Shape::Other,
            };
            (Role::Library, shape)
        } else if let Some(device) = self.device {
            match (device.tile(name), device.site(name)) {
                (Ok(_), _) => (Role::Tile, Shape::Loc),
                (_, Ok(_)) => (Role::Bel, Shape::Bel),
                _ if level.has_wire => (Role::Wire, Shape::Other),
                _ if is_followed_by("(") || is_followed_by("<") => (Role::Macro, Shape::Macro),
                _ => (Role::Variable, Shape::Other),
            }
        } else if is_followed_by(".") || is_followed_by("/") {
            (Role::Tile, Shape::Loc)
        } else if level.has_wire {
            (Role::Wire, Shape::Other)
        } else if is_followed_by("(") || is_followed_by("<") {
            (Role::Macro, Shape::Macro)
        } else if is_followed_by("{") {
            (Role::Bel, Shape::Bel)
        } else {
            (Role::Variable, Shape::Other)
        };
        (role, shape, None)
    }
}

fn role_of(link: Link) -> Role {
    match link {
        Link::Path => Role::Link,
        Link::Gap => Role::Gap,
    }
}
