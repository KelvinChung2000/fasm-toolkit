use super::{BlockKind, Definition, Outline, Role, Shape, Word, configured, plain, role_of};
use fasm::Link;
use fasm::language::{Token, TokenKind, tokens};
use fasm_device::Device;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

struct Block {
    kind: BlockKind,
    /// The names of the block, unless they belong to the one around it.
    names: Option<HashMap<String, usize>>,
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

pub(super) struct Reader<'t> {
    text: &'t str,
    pub(super) device: Option<&'t Device>,
    pub(super) tokens: Vec<Token>,
    pub(super) at: usize,
    words: Vec<Word>,
    pub(super) definitions: Vec<Definition>,
    blocks: Vec<Block>,
    open_statement: Option<usize>,
    /// Whether the statement opened a block, so that another one can follow in its line.
    has_opened: bool,
}

impl<'t> Reader<'t> {
    pub(super) fn new(text: &'t str, end: usize, device: Option<&'t Device>) -> Self {
        let mut tokens: Vec<_> = tokens(text).collect();
        let (definitions, names) = callables(text, &tokens);
        tokens.truncate(tokens.partition_point(|token| token.end <= end));
        Self {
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
        }
    }

    pub(super) fn read(mut self) -> Outline {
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
        let names = self.names().flat_map(HashMap::values);
        let mut visible: Vec<usize> = names.copied().collect();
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

    pub(super) fn peek(&self) -> Option<Token> {
        self.tokens.get(self.at).copied()
    }

    pub(super) fn text_of(&self, token: Token) -> &'t str {
        &self.text[token.bytes()]
    }

    fn is_next(&self, text: &str) -> bool {
        self.is_at(self.at, text)
    }

    pub(super) fn is_at(&self, place: usize, text: &str) -> bool {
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
    pub(super) fn push(&mut self, role: Role) {
        self.push_name(role, None);
    }

    pub(super) fn push_name(&mut self, role: Role, definition: Option<usize>) {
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

    /// The names of each block, from the inner one out.
    fn names(&self) -> impl Iterator<Item = &HashMap<String, usize>> {
        (self.blocks.iter().rev()).filter_map(|block| block.names.as_ref())
    }

    pub(super) fn lookup(&self, name: &str) -> Option<usize> {
        self.names().find_map(|names| names.get(name).copied())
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
        let is_in_config = configured(self.blocks.iter().map(|block| &block.kind)).is_some();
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
                self.define(Role::File, Shape::Other);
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
        self.add(definition, false);
        Some(index)
    }

    /// Adds a name to the inner block that has names. One with steps belongs to the macro or
    /// the file around the loops.
    fn add(&mut self, definition: Definition, has_steps: bool) {
        let names = (self.blocks.iter_mut().rev())
            .filter(|block| !has_steps || block.kind != BlockKind::For)
            .find_map(|block| block.names.as_mut())
            .expect("a file has names");
        names.insert(definition.name.clone(), self.definitions.len());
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
            self.add(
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

    /// Whether the tokens from `place` on can only start a new statement, so an open bracket
    /// before them has a fault.
    pub(super) fn is_at_statement(&self, place: usize) -> bool {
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
}
