use crate::design::{FileId, Link, Number, Span};
use crate::design_parser::is_name;
use crate::error::ValidationError;
use crate::model::{Address, Annotation, SetFeature, Value, ValueFormat};
use std::borrow::Cow;
use std::iter;

/// A part of a text. `line` counts from one and is the line of `start`. The default is for a
/// tree that is built in code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TextRange {
    pub line: u32,
    pub start: u32,
    pub end: u32,
}

impl TextRange {
    pub fn in_file(self, file: FileId) -> Span {
        Span {
            line: self.line,
            bytes: Some(self.start..self.end),
            file,
            via: None,
        }
    }

    /// From the start of `self` to the end of `last`.
    pub fn through(self, last: Self) -> Self {
        Self {
            end: last.end,
            ..self
        }
    }
}

/// A value and its place. Equality ignores the place.
#[derive(Debug, Clone)]
pub struct Located<T> {
    pub value: T,
    pub range: TextRange,
}

impl<T> Located<T> {
    /// A value of a tree that is built in code.
    pub fn unplaced(value: T) -> Self {
        let range = TextRange::default();
        Self { value, range }
    }
}

impl<T: PartialEq> PartialEq for Located<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T: Eq> Eq for Located<T> {}

/// Adds `item` to a list that most often has no other one, and then needs no spare room.
pub(super) fn add<T>(list: &mut Vec<T>, item: T) {
    if list.is_empty() {
        list.reserve_exact(1);
    }
    list.push(item);
}

/// A list with at least one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonEmpty<T> {
    pub first: T,
    pub rest: Vec<T>,
}

impl<T> NonEmpty<T> {
    pub fn new(first: T) -> Self {
        Self {
            first,
            rest: Vec::new(),
        }
    }

    /// `None` without items.
    pub fn from_vec(items: Vec<T>) -> Option<Self> {
        let mut items = items.into_iter();
        let first = items.next()?;
        let rest = items.collect();
        Some(Self { first, rest })
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        iter::once(&self.first).chain(&self.rest)
    }

    pub fn last(&self) -> &T {
        self.rest.last().unwrap_or(&self.first)
    }
}

impl<T> From<NonEmpty<T>> for Vec<T> {
    fn from(list: NonEmpty<T>) -> Self {
        iter::once(list.first).chain(list.rest).collect()
    }
}

/// A name without its backticks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(Box<str>);

impl Name {
    /// `None` if `text` is empty or has a backtick or a line end, which no text can write.
    pub fn new(text: &str) -> Option<Self> {
        let is_writable = !text.is_empty() && !text.contains(['`', '\n', '\r']);
        is_writable.then(|| Self(text.into()))
    }

    /// `text` is what the parser reads as a name, so [`new`](Self::new) accepts it.
    pub(super) fn from_token(text: &str) -> Self {
        Self(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The text after a `#`.
pub type Comment = Located<Box<str>>;

/// A line without a statement. `Blank` stands for one or more blank lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Margin {
    Blank,
    Comment(Comment),
}

/// What an item or a block has beside its code. For an item, the lines above it and the comment
/// at its end. For a block, the lines above its closing bracket and the comment after its
/// opening bracket.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notes(Option<Box<(Vec<Margin>, Option<Comment>)>>);

impl Notes {
    pub fn new(lines: Vec<Margin>, comment: Option<Comment>) -> Self {
        let is_empty = lines.is_empty() && comment.is_none();
        Self((!is_empty).then(|| Box::new((lines, comment))))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub fn lines(&self) -> &[Margin] {
        self.0.as_ref().map_or(&[], |notes| &notes.0)
    }

    pub fn comment(&self) -> Option<&Comment> {
        self.0.as_ref().and_then(|notes| notes.1.as_ref())
    }
}

/// A statement of a block or an item of a list. Equality ignores `range`.
#[derive(Debug, Clone)]
pub struct Item<T> {
    pub value: T,
    pub range: TextRange,
    pub notes: Notes,
}

impl<T: PartialEq> PartialEq for Item<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value && self.notes == other.notes
    }
}

impl<T: Eq> Eq for Item<T> {}

/// The statements between `{ }`, or the items between `( )` or `[ ]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block<T> {
    pub items: Vec<Item<T>>,
    pub notes: Notes,
}

/// A file of version 2. `end` has the lines below the last statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub file: FileId,
    pub header: Header,
    pub imports: Vec<Item<Import>>,
    pub statements: Vec<Item<Statement>>,
    pub end: Vec<Margin>,
}

/// `fasmpp 2` and `design NAME for "PART"`. `notes` is that of the `design` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub version_comment: Option<Comment>,
    pub name: Located<Name>,
    pub part: Located<Box<str>>,
    pub notes: Notes,
}

/// `import "PATH" as NAME`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub path: Located<Box<str>>,
    pub name: Option<Located<Name>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Statement {
    Macro(Box<Macro>),
    Function(Box<Function>),
    For(Box<For<Statement>>),
    If(Box<If<Statement>>),
    Return(Expression),
    Assign(Assign),
    Path(Path),
    Call(Call),
    Configure(Configure),
    Feature(Box<Feature>),
}

/// `macro NAME<GENERICS>(PARAMETERS) { BODY }`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Macro {
    pub name: Located<Name>,
    pub generics: Vec<Parameter>,
    pub parameters: Block<Parameter>,
    pub body: Block<Statement>,
}

/// `fn NAME(PARAMETERS) -> RESULT { BODY }`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: Located<Name>,
    pub parameters: Block<Parameter>,
    pub result: Located<Type>,
    pub body: Block<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub name: Located<Name>,
    pub kind: Located<Type>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    Int,
    Bool,
    Str,
    /// A FASM value, such as `16'hFF`.
    Bits,
    Loc,
    Offset,
    /// `Bel` or `Bel<KIND>`
    Bel(Option<Name>),
    Wire,
    Pip,
    Pin,
    Net,
    Macro,
    Instance,
    List(Box<Type>),
}

/// `for NAME in OVER { BODY }`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct For<T> {
    pub name: Located<Name>,
    pub over: Expression,
    pub body: Block<T>,
}

/// `if CONDITION { BODY } else if CONDITION { BODY } else { OTHERWISE }`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct If<T> {
    pub branches: NonEmpty<Branch<T>>,
    pub otherwise: Option<Block<T>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch<T> {
    pub condition: Expression,
    pub body: Block<T>,
}

/// `TARGET = VALUE`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assign {
    pub target: Target,
    pub value: Assigned,
}

/// `NAME`, `NAME.FIELD` or `NAME[INDEX]`, with any number of steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: Located<Name>,
    pub steps: Vec<Located<TargetStep>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetStep {
    Field(Name),
    Index(Expression),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Assigned {
    Path(Path),
    /// `[PATH, PATH]`
    Paths(Block<Path>),
    Expression(Expression),
    Configure(Configure),
}

/// `START -> TO ~> TO`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    pub start: Expression,
    pub hops: NonEmpty<Hop>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hop {
    pub link: Link,
    pub to: Expression,
}

/// `FUNCTION(ARGUMENTS)`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub function: Expression,
    pub arguments: Block<Argument>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Argument {
    Expression(Expression),
    Path(Path),
}

/// `BEL { ENTRIES }`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Configure {
    pub bel: Expression,
    pub entries: Block<ConfigStatement>,
    /// Whether the text is that of a FASM feature with an annotation, such as `A.B { c = "d" }`,
    /// which is on one line.
    pub is_line: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigStatement {
    Entry(Entry),
    For(Box<For<ConfigStatement>>),
    If(Box<If<ConfigStatement>>),
}

/// `NAME.NAME[7:0] = VALUE { ANNOTATION = "TEXT" }`, where only the first name is required.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: NonEmpty<Located<Name>>,
    pub bits: Option<EntryBits>,
    pub value: Option<Expression>,
    pub annotations: Vec<Annotation>,
}

/// `[INDEX]` or `[HIGH:LOW]`
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryBits {
    Index(Expression),
    Range(Address),
}

/// A FASM feature with its full name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feature {
    pub set_feature: SetFeature,
    pub annotations: Vec<Annotation>,
}

pub type Expression = Located<ExpressionKind>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpressionKind {
    Name(Name),
    Int(i64),
    /// `4'b1010`
    Value(Box<Number>),
    Str(Box<str>),
    Bool(bool),
    List(Box<Block<Expression>>),
    /// `(COLUMNS, ROWS)`
    Offset(Box<[Expression; 2]>),
    Postfix(Box<Postfix>),
    Unary(UnaryOperator, Box<Expression>),
    Binary(Box<Binary>),
}

/// An expression and the steps that apply to it, from left to right. The parser never gives
/// `start` steps of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Postfix {
    pub start: Expression,
    pub steps: NonEmpty<Located<Step>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// `.NAME`
    Field(Name),
    /// `/NAME`
    Wire(Name),
    /// `[INDEX]`
    Index(Box<Expression>),
    /// `<ARGUMENTS>`
    Generics(Box<NonEmpty<Expression>>),
    /// `(ARGUMENTS)`
    Call(Box<Block<Argument>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOperator {
    Not,
    Negate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOperator {
    Or,
    Xor,
    And,
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Range,
    Add,
    Subtract,
    /// `~+`, to the next Bel of the same type
    Next,
    Multiply,
}

/// How tight an expression binds. A later one binds tighter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Level {
    Loosest,
    Or,
    Xor,
    And,
    Comparison,
    Range,
    Sum,
    Product,
    Unary,
    Postfix,
}

/// Operands with operators of one level between them, which apply from left to right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binary {
    first: Expression,
    rest: NonEmpty<(BinaryOperator, Expression)>,
}

impl Binary {
    pub fn first(&self) -> &Expression {
        &self.first
    }

    pub fn rest(&self) -> &NonEmpty<(BinaryOperator, Expression)> {
        &self.rest
    }

    pub(super) fn level(&self) -> Level {
        self.rest.first.0.level()
    }
}

impl BinaryOperator {
    /// Whether `< >` around the operator can be read in two ways.
    pub(super) fn has_angle(self) -> bool {
        matches!(
            self,
            Self::Less | Self::LessOrEqual | Self::Greater | Self::GreaterOrEqual
        )
    }

    pub(super) fn level(self) -> Level {
        match self {
            Self::Or => Level::Or,
            Self::Xor => Level::Xor,
            Self::And => Level::And,
            Self::Equal
            | Self::NotEqual
            | Self::Less
            | Self::LessOrEqual
            | Self::Greater
            | Self::GreaterOrEqual => Level::Comparison,
            Self::Range => Level::Range,
            Self::Add | Self::Subtract | Self::Next => Level::Sum,
            Self::Multiply => Level::Product,
        }
    }
}

impl Level {
    /// Whether `a OP b OP c` is an expression for operators of this level.
    pub(super) fn repeats(self) -> bool {
        !matches!(self, Self::Comparison | Self::Range)
    }
}

impl Expression {
    pub fn binary(left: Self, operator: BinaryOperator, right: Self) -> Self {
        let range = left.range.through(right.range);
        let level = operator.level();
        let binary = match left.value {
            ExpressionKind::Binary(mut binary) if binary.level() == level && level.repeats() => {
                add(&mut binary.rest.rest, (operator, right));
                binary
            }
            value => Box::new(Binary {
                first: Self {
                    value,
                    range: left.range,
                },
                rest: NonEmpty::new((operator, right)),
            }),
        };
        Self {
            value: ExpressionKind::Binary(binary),
            range,
        }
    }

    pub fn with_step(self, step: Located<Step>) -> Self {
        let range = self.range.through(step.range);
        let postfix = match self.value {
            ExpressionKind::Postfix(mut postfix) => {
                add(&mut postfix.steps.rest, step);
                postfix
            }
            value => Box::new(Postfix {
                start: Self {
                    value,
                    range: self.range,
                },
                steps: NonEmpty::new(step),
            }),
        };
        Self {
            value: ExpressionKind::Postfix(postfix),
            range,
        }
    }
}

impl Target {
    /// The target that spells `text`, such as `a.b[3]`, if it has only names without backticks
    /// and indices.
    pub fn plain(text: &str) -> Option<Self> {
        let mut root = None;
        let mut steps = Vec::new();
        for part in text.split('.') {
            let (field, indices) = part.split_at(part.find('[').unwrap_or(part.len()));
            let field = Name::new(field).filter(Name::is_plain)?;
            match root {
                None => root = Some(field),
                Some(_) => steps.push(Located::unplaced(TargetStep::Field(field))),
            }
            for index in indices.split_inclusive(']') {
                let digits = index.strip_prefix('[')?.strip_suffix(']')?;
                let index: i64 = digits.parse().ok()?;
                if index.to_string() != digits || index < 0 {
                    return None;
                }
                let index = Located::unplaced(ExpressionKind::Int(index));
                steps.push(Located::unplaced(TargetStep::Index(index)));
            }
        }
        let name = Located::unplaced(root?);
        Some(Self { name, steps })
    }
}

impl From<Target> for Expression {
    fn from(target: Target) -> Self {
        let start = Self {
            value: ExpressionKind::Name(target.name.value),
            range: target.name.range,
        };
        target.steps.into_iter().fold(start, |expression, step| {
            let value = match step.value {
                TargetStep::Field(name) => Step::Field(name),
                TargetStep::Index(index) => Step::Index(Box::new(index)),
            };
            expression.with_step(Located {
                value,
                range: step.range,
            })
        })
    }
}

impl Feature {
    /// Fails if `number` needs or declares more bits than `address` has.
    pub fn new(
        name: String,
        address: Option<Address>,
        number: Option<&Number>,
        annotations: Vec<Annotation>,
    ) -> Result<Self, ValidationError> {
        Ok(Self {
            set_feature: checked_feature(name, address, number)?,
            annotations,
        })
    }

    /// The feature that `place` spells, such as `TILE.PIP.A` or `TILE.INIT[3]`, or `None` if it
    /// is not the name of a FASM feature. `range` is the `[HIGH:LOW]` after `place`.
    pub(super) fn spelled(
        place: &Expression,
        range: Option<Address>,
        number: Option<&Number>,
        annotations: Vec<Annotation>,
    ) -> Option<Result<Self, ValidationError>> {
        let (name, bit) = spelled_name(place)?;
        if bit.is_some() && range.is_some() {
            return None;
        }
        Some(Self::new(name, bit.or(range), number, annotations))
    }
}

fn spelled_name(place: &Expression) -> Option<(String, Option<Address>)> {
    let (start, steps) = match &place.value {
        ExpressionKind::Postfix(postfix) => (&postfix.start, Some(&postfix.steps)),
        _ => (place, None),
    };
    let ExpressionKind::Name(first) = &start.value else {
        return None;
    };
    let mut names = vec![first.as_str()];
    let mut bit = None;
    for step in steps.into_iter().flat_map(NonEmpty::iter) {
        if bit.is_some() {
            return None;
        }
        match &step.value {
            Step::Field(name) => names.push(name.as_str()),
            Step::Index(index) => match index.value {
                ExpressionKind::Int(index) => bit = Some(Address::bit(u32::try_from(index).ok()?)),
                _ => return None,
            },
            _ => return None,
        }
    }
    (names.iter().all(|name| is_name(name))).then(|| (names.join("."), bit))
}

fn checked_feature(
    name: String,
    address: Option<Address>,
    number: Option<&Number>,
) -> Result<SetFeature, ValidationError> {
    let Some(number) = number else {
        return Ok(SetFeature::enabled(name, address));
    };
    let set_feature = SetFeature::assigned(name, address, number.value().clone())?;
    let width = set_feature.width();
    match number.width() {
        Some(declared) if declared > width => Err(ValidationError::DeclaredTooWide {
            declared,
            width,
            feature: set_feature.feature().to_owned(),
        }),
        _ => Ok(set_feature),
    }
}

impl ExpressionKind {
    /// The number that a literal stands for in FASM.
    pub fn literal(&self) -> Option<Cow<'_, Number>> {
        match self {
            Self::Int(int) => {
                let value = Value {
                    bits: u64::try_from(*int).ok()?.into(),
                    format: ValueFormat::Plain,
                };
                Number::new(value, None).ok().map(Cow::Owned)
            }
            Self::Value(number) => Some(Cow::Borrowed(number)),
            _ => None,
        }
    }
}

impl Statement {
    /// Whether the statement defines a macro or a function, which is known above it too.
    pub fn is_definition(&self) -> bool {
        matches!(self, Self::Macro(_) | Self::Function(_))
    }

    /// The FASM feature that the statement is if its first name is a tile, or `None` if it is
    /// not the text of a feature. The text of `A.B = 1` and `A.B { a = "b" }` does not say
    /// which one it is, so the parser gives an [`Assign`] and a [`Configure`].
    pub fn as_feature(&self) -> Option<Result<Feature, ValidationError>> {
        match self {
            Self::Feature(feature) => Some(Ok((**feature).clone())),
            Self::Assign(Assign { target, value }) => {
                let Assigned::Expression(expression) = value else {
                    return None;
                };
                let number = expression.value.literal()?;
                Feature::spelled(&target.clone().into(), None, Some(&number), Vec::new())
            }
            Self::Configure(Configure { bel, entries, .. }) => {
                let [item] = entries.items.as_slice() else {
                    return None;
                };
                let annotation = item.value.as_annotation()?;
                Feature::spelled(bel, None, None, vec![annotation])
            }
            _ => None,
        }
    }
}

impl ConfigStatement {
    fn as_annotation(&self) -> Option<Annotation> {
        let Self::Entry(Entry {
            name,
            bits: None,
            value: Some(value),
            annotations,
        }) = self
        else {
            return None;
        };
        let ExpressionKind::Str(text) = &value.value else {
            return None;
        };
        let first = name.first.value.as_str();
        let is_annotation = name.rest.is_empty() && annotations.is_empty() && is_name(first);
        is_annotation.then(|| Annotation::from_text(first, text))
    }
}
