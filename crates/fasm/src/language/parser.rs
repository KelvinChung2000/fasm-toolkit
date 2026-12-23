use super::cursor::{Cursor, Mode, Parsed};
use super::tree::{
    Argument, Assign, Assigned, BinaryOperator, Block, Branch, Call, ConfigStatement, Configure,
    Entry, EntryBits, Expression, ExpressionKind, Feature, For, Function, Header, Hop, If, Import,
    Item, Level, Located, Macro, Margin, Name, NonEmpty, Notes, Parameter, Path, Postfix, Program,
    Statement, Step, Target, TargetStep, Type, UnaryOperator, add,
};
use crate::design::{FileId, Link, Number};
use crate::design_parser::string;
use crate::error::{ParseError, ValidationError};
use crate::model::{Address, Annotation};
use crate::parser::{address, annotations, checked_address, number, value};

type Parse<'s, T> = fn(&mut Cursor<'s>) -> Parsed<T>;

const OPERAND: &str = "a name, a value, `[` or `(`";
const CONTINUATION: &str = "`=`, `->`, `~>` or `{`";
const ONE_OPERATOR: &str = "no second comparison or range. Put the first one in `( )`";
const SPACES: &str = "`,` or `>`. A comparison has spaces around `<`";
const AROUND: &str = "`( )` around a comparison in `< >`";
const TYPE: &str = "a type, which is `Int`, `Bool`, `Str`, `Bits`, `Loc`, `Offset`, `Bel`, `Bel<KIND>`, \
                    `Wire`, `Pip`, `Pin`, `Net`, `Macro`, `Instance` or `List<TYPE>`";

/// Parses a file of FASM++ version 2 whose spans refer to `file`. Returns the first fault.
pub fn parse_program(text: &str, file: FileId) -> Result<Program, ParseError> {
    if u32::try_from(text.len()).is_err() {
        return Err(ParseError::Invalid {
            line: 1,
            error: ValidationError::TextTooLong { bytes: text.len() },
        });
    }
    program(text, file).map_err(|error| *error)
}

/// Parses one expression, which is the whole of `text`. Its ranges are places in `text`.
pub fn parse_expression(text: &str) -> Result<Expression, ParseError> {
    let mut cursor = Cursor::new(text);
    let parsed = expression(&mut cursor).map_err(|error| *error)?;
    cursor.skip();
    match cursor.is_at_end() {
        true => Ok(parsed),
        false => Err(*cursor.fault("the end of the expression")),
    }
}

fn program(text: &str, file: FileId) -> Parsed<Program> {
    let mut cursor = Cursor::new(text);
    let header = header(&mut cursor)?;
    let mut imports = Vec::new();
    let mut lines = cursor.margin(true);
    while cursor.word() == "import" {
        imports.push(item(&mut cursor, lines, import)?);
        lines = cursor.margin(false);
    }
    let mut statements = Vec::new();
    while !cursor.is_at_end() {
        statements.push(item(&mut cursor, lines, statement)?);
        lines = cursor.margin(false);
    }
    Ok(Program {
        file,
        header,
        imports,
        statements,
        end: without_last_blank(lines),
    })
}

fn without_last_blank(mut lines: Vec<Margin>) -> Vec<Margin> {
    lines.pop_if(|line| *line == Margin::Blank);
    lines
}

fn header(cursor: &mut Cursor<'_>) -> Parsed<Header> {
    cursor.expect_word("fasmpp")?;
    cursor.skip();
    if cursor.digits() != "2" {
        return Err(cursor.fault("`2`"));
    }
    cursor.advance(1);
    let version_comment = cursor.end_of_statement()?;
    let lines = without_last_blank(cursor.margin(true));
    cursor.expect_word("design")?;
    let name = cursor.name()?;
    cursor.expect_word("for")?;
    let part = quoted(cursor, "the name of a part in double quotes")?;
    let comment = cursor.end_of_statement()?;
    Ok(Header {
        version_comment,
        name,
        part,
        notes: Notes::new(lines, comment),
    })
}

fn quoted(cursor: &mut Cursor<'_>, expected: &str) -> Parsed<Located<Box<str>>> {
    cursor.skip();
    if !cursor.is_at("\"") {
        return Err(cursor.fault(expected));
    }
    let start = cursor.position();
    let text = cursor.read(string)?;
    Ok(cursor.located(start, text.into()))
}

fn import(cursor: &mut Cursor<'_>) -> Parsed<Import> {
    cursor.expect_word("import")?;
    Ok(Import {
        path: quoted(cursor, "a path in double quotes")?,
        name: match cursor.eat_word("as") {
            true => Some(cursor.name()?),
            false => None,
        },
    })
}

/// A statement below `lines`, with the rest of its line.
fn item<'s, T>(
    cursor: &mut Cursor<'s>,
    lines: Vec<Margin>,
    parse: Parse<'s, T>,
) -> Parsed<Item<T>> {
    let start = cursor.position();
    let value = parse(cursor)?;
    let range = cursor.range_from(start);
    let comment = cursor.end_of_statement()?;
    Ok(Item {
        value,
        range,
        notes: Notes::new(lines, comment),
    })
}

fn braces<'s, T>(cursor: &mut Cursor<'s>, parse: Parse<'s, T>) -> Parsed<Block<T>> {
    cursor.expect("{", "`{`")?;
    let outer = cursor.enter(Mode::LINES)?;
    let comment = cursor.end_of_line();
    let mut items = Vec::new();
    loop {
        let lines = cursor.margin(items.is_empty());
        if cursor.eat("}") {
            cursor.leave(outer);
            let notes = Notes::new(without_last_blank(lines), comment);
            return Ok(Block { items, notes });
        }
        if cursor.is_at_end() {
            return Err(cursor.fault("`}`"));
        }
        add(&mut items, item(cursor, lines, parse)?);
    }
}

fn list<'s, T>(
    cursor: &mut Cursor<'s>,
    [open, close]: [&str; 2],
    parse: Parse<'s, T>,
) -> Parsed<Block<T>> {
    cursor.expect(open, format_args!("`{open}`"))?;
    let outer = cursor.enter(Mode::BRACKETS)?;
    let comment = cursor.end_of_line();
    let mut items: Vec<Item<T>> = Vec::new();
    let mut is_open = true;
    loop {
        let lines = cursor.margin(items.is_empty());
        if cursor.eat(close) {
            cursor.leave(outer);
            let notes = Notes::new(without_last_blank(lines), comment);
            return Ok(Block { items, notes });
        }
        if !is_open {
            let has_comment = |item: &Item<T>| item.notes.comment().is_some();
            return Err(match items.last().is_some_and(has_comment) {
                true => cursor.fault(format_args!(
                    "`{close}`. The comment of an item goes after its `,`"
                )),
                false => cursor.fault(format_args!("`,` or `{close}`")),
            });
        }
        let start = cursor.position();
        let value = parse(cursor)?;
        let range = cursor.range_from(start);
        is_open = cursor.eat(",");
        let comment = cursor.end_of_line();
        let notes = Notes::new(lines, comment);
        add(
            &mut items,
            Item {
                value,
                range,
                notes,
            },
        );
    }
}

/// The items between `<` and `>`.
fn angles<'s, T>(
    cursor: &mut Cursor<'s>,
    expected: &str,
    parse: Parse<'s, T>,
) -> Parsed<NonEmpty<T>> {
    cursor.expect("<", "`<`")?;
    let outer = cursor.enter(Mode {
        angles_compare: false,
        ..cursor.mode()
    })?;
    let mut items = NonEmpty::new(parse(cursor)?);
    while cursor.eat(",") {
        items.rest.push(parse(cursor)?);
    }
    cursor.expect(">", expected)?;
    cursor.leave(outer);
    Ok(items)
}

fn statement(cursor: &mut Cursor<'_>) -> Parsed<Statement> {
    Ok(match cursor.word() {
        "macro" => Statement::Macro(Box::new(macro_(cursor)?)),
        "fn" => Statement::Function(Box::new(function(cursor)?)),
        "for" => Statement::For(Box::new(for_(cursor, statement)?)),
        "if" => Statement::If(Box::new(if_(cursor, statement)?)),
        "return" => {
            cursor.expect_word("return")?;
            Statement::Return(expression(cursor)?)
        }
        "import" => return Err(cursor.fault("a statement. An `import` goes above all of them")),
        "else" => {
            return Err(cursor.fault("a statement. An `else` goes on the line of the `}` above"));
        }
        "true" | "false" | "" if !cursor.is_at("`") => {
            if !starts_primary(cursor) && !matches!(cursor.ahead(), [b'~' | b'-', ..]) {
                return Err(cursor.fault("a statement"));
            }
            let start = expression(cursor)?;
            effect(cursor, start)?
        }
        _ => named_statement(cursor)?,
    })
}

fn macro_(cursor: &mut Cursor<'_>) -> Parsed<Macro> {
    cursor.expect_word("macro")?;
    let name = cursor.name()?;
    let generics = match cursor.ahead().starts_with(b"<") {
        true => angles(cursor, "`,` or `>`", parameter)?.into(),
        false => Vec::new(),
    };
    Ok(Macro {
        name,
        generics,
        parameters: list(cursor, ["(", ")"], parameter)?,
        body: braces(cursor, statement)?,
    })
}

fn function(cursor: &mut Cursor<'_>) -> Parsed<Function> {
    cursor.expect_word("fn")?;
    let name = cursor.name()?;
    let parameters = list(cursor, ["(", ")"], parameter)?;
    cursor.expect("->", "`->` and the type of the result")?;
    Ok(Function {
        name,
        parameters,
        result: type_(cursor)?,
        body: braces(cursor, statement)?,
    })
}

fn parameter(cursor: &mut Cursor<'_>) -> Parsed<Parameter> {
    let name = cursor.name()?;
    cursor.expect(":", "`:` and a type")?;
    let kind = type_(cursor)?;
    Ok(Parameter { name, kind })
}

fn type_(cursor: &mut Cursor<'_>) -> Parsed<Located<Type>> {
    cursor.skip();
    let (at, start) = (cursor.clone(), cursor.position());
    let word = cursor.word();
    cursor.advance(word.len());
    let kind = match word {
        "Int" => Type::Int,
        "Bool" => Type::Bool,
        "Str" => Type::Str,
        "Bits" => Type::Bits,
        "Offset" => Type::Offset,
        "Loc" => Type::Loc,
        "Bel" if cursor.eat("<") => {
            let kind = cursor.name()?.value;
            cursor.expect(">", "`>`")?;
            Type::Bel(Some(kind))
        }
        "Bel" => Type::Bel(None),
        "Wire" => Type::Wire,
        "Pip" => Type::Pip,
        "Pin" => Type::Pin,
        "Net" => Type::Net,
        "Macro" => Type::Macro,
        "Instance" => Type::Instance,
        "List" => {
            cursor.expect("<", "`<` and the type of an item")?;
            let outer = cursor.enter(cursor.mode())?;
            let item = type_(cursor)?.value;
            cursor.expect(">", "`>`")?;
            cursor.leave(outer);
            Type::List(Box::new(item))
        }
        _ => return Err(at.fault(TYPE)),
    };
    Ok(cursor.located(start, kind))
}

fn for_<'s, T>(cursor: &mut Cursor<'s>, parse: Parse<'s, T>) -> Parsed<For<T>> {
    cursor.expect_word("for")?;
    let name = cursor.name()?;
    cursor.expect_word("in")?;
    Ok(For {
        name,
        over: expression(cursor)?,
        body: braces(cursor, parse)?,
    })
}

fn if_<'s, T>(cursor: &mut Cursor<'s>, parse: Parse<'s, T>) -> Parsed<If<T>> {
    let branch = |cursor: &mut Cursor<'s>| -> Parsed<Branch<T>> {
        cursor.expect_word("if")?;
        Ok(Branch {
            condition: expression(cursor)?,
            body: braces(cursor, parse)?,
        })
    };
    let mut branches = NonEmpty::new(branch(cursor)?);
    while cursor.eat_word("else") {
        cursor.skip();
        if cursor.word() != "if" {
            let otherwise = Some(braces(cursor, parse)?);
            return Ok(If {
                branches,
                otherwise,
            });
        }
        branches.rest.push(branch(cursor)?);
    }
    Ok(If {
        branches,
        otherwise: None,
    })
}

/// A statement that starts with a name: an assignment, a FASM feature or an effect.
fn named_statement(cursor: &mut Cursor<'_>) -> Parsed<Statement> {
    let target = target(cursor)?;
    let end = cursor.clone();
    if is_at_bit_range(cursor) {
        let range = bits(cursor)?;
        let number = match cursor.eat("=") {
            true => Some(fasm_number(cursor)?),
            false => None,
        };
        let annotations = optional_annotations(cursor)?;
        let feature = Feature::spelled(&target.into(), Some(range), number.as_ref(), annotations);
        return feature_statement(feature, &end, CONTINUATION);
    }
    if cursor.is_at_statement_end() {
        let feature = Feature::spelled(&target.into(), None, None, Vec::new());
        return feature_statement(feature, &end, CONTINUATION);
    }
    if !cursor.ahead().starts_with(b"==") && cursor.eat("=") {
        return assignment(cursor, target);
    }
    let start = steps(cursor, target.into())?;
    let start = operators(cursor, start, Level::Loosest)?;
    effect(cursor, start)
}

/// `None` stands for a text that spells no feature. It should have `expected` after `end`.
fn feature_statement(
    feature: Option<Result<Feature, ValidationError>>,
    end: &Cursor<'_>,
    expected: &str,
) -> Parsed<Statement> {
    match feature {
        Some(Ok(feature)) => Ok(Statement::Feature(Box::new(feature))),
        Some(Err(error)) => Err(end.invalid(error)),
        None => Err(end.fault_ahead(expected)),
    }
}

fn target(cursor: &mut Cursor<'_>) -> Parsed<Target> {
    let name = cursor.name()?;
    let mut steps = Vec::new();
    loop {
        let is_field = match cursor.ahead() {
            [b'.', next @ ..] if next.first() != Some(&b'.') => true,
            [b'[', ..] if !is_at_bit_range(cursor) => false,
            _ => return Ok(Target { name, steps }),
        };
        cursor.skip();
        let start = cursor.position();
        let value = match is_field {
            true => TargetStep::Field(after_mark(cursor)?),
            false => TargetStep::Index(group(cursor, ["[", "]"])?),
        };
        add(&mut steps, cursor.located(start, value));
    }
}

/// The name after a `.` or a `/`.
fn after_mark(cursor: &mut Cursor<'_>) -> Parsed<Name> {
    cursor.advance(1);
    Ok(cursor.name()?.value)
}

/// Whether the next token starts the `[HIGH:LOW]` of a FASM feature.
fn is_at_bit_range(cursor: &Cursor<'_>) -> bool {
    let mut ahead = cursor.clone();
    if !ahead.eat("[") {
        return false;
    }
    ahead.skip();
    let digits = ahead.digits();
    ahead.advance(digits.len());
    !digits.is_empty() && ahead.eat(":")
}

fn bits(cursor: &mut Cursor<'_>) -> Parsed<Address> {
    cursor.skip();
    let bits = cursor.read(address)?;
    checked_address(bits).map_err(|error| cursor.invalid(error))
}

fn fasm_number(cursor: &mut Cursor<'_>) -> Parsed<Number> {
    cursor.skip();
    if !matches!(cursor.ahead(), [b'0'..=b'9' | b'\'', ..]) {
        return Err(cursor.fault("a number, as in `4'b1010`"));
    }
    let number = cursor.read(value)?.number();
    number.map_err(|error| cursor.invalid(error))
}

fn optional_annotations(cursor: &mut Cursor<'_>) -> Parsed<Vec<Annotation>> {
    if !cursor.ahead().starts_with(b"{") {
        return Ok(Vec::new());
    }
    cursor.skip();
    cursor.read(annotations)
}

fn assignment(cursor: &mut Cursor<'_>, target: Target) -> Parsed<Statement> {
    if starts_path_list(cursor) {
        let value = Assigned::Paths(list(cursor, ["[", "]"], path)?);
        return Ok(Statement::Assign(Assign { target, value }));
    }
    let start = expression(cursor)?;
    let value = if link(cursor).is_some() {
        Assigned::Path(hops(cursor, start)?)
    } else if !cursor.ahead().starts_with(b"{") {
        Assigned::Expression(start)
    } else if let Some(number) = start.value.literal() {
        let end = cursor.clone();
        let annotations = optional_annotations(cursor)?;
        let feature = Feature::spelled(&target.into(), None, Some(&number), annotations);
        return feature_statement(feature, &end, "the end of the line");
    } else {
        Assigned::Configure(configure(cursor, start)?)
    };
    Ok(Statement::Assign(Assign { target, value }))
}

/// Whether the next token starts a `[PATH, PATH]`. The items of another list have no link.
fn starts_path_list(cursor: &Cursor<'_>) -> bool {
    let mut ahead = cursor.clone();
    if !ahead.eat("[") || ahead.enter(Mode::BRACKETS).is_err() {
        return false;
    }
    ahead.end_of_line();
    ahead.margin(true);
    expression(&mut ahead).is_ok() && link(&ahead).is_some()
}

/// The path, the call or the configuration that starts with `start`.
fn effect(cursor: &mut Cursor<'_>, start: Expression) -> Parsed<Statement> {
    if link(cursor).is_some() {
        return hops(cursor, start).map(Statement::Path);
    }
    if cursor.ahead().starts_with(b"{") {
        let end = cursor.clone();
        let line = annotations_of_line(cursor).map(|(annotations, after)| {
            let is_entry = matches!(&annotations[..], [annotation] if is_entry_name(annotation));
            let feature = Feature::spelled(&start, None, None, annotations);
            (is_entry, feature, after)
        });
        let is_line = match line {
            Some((false, feature, after)) => {
                *cursor = after;
                return feature_statement(feature, &end, "the end of the line");
            }
            Some((true, feature, _)) => feature.is_some(),
            None => false,
        };
        let configure = configure(cursor, start)?;
        return Ok(Statement::Configure(Configure {
            is_line,
            ..configure
        }));
    }
    match call(start) {
        Some(call) => Ok(Statement::Call(call)),
        None if cursor.ahead().starts_with(b"=") => Err(cursor.fault_ahead(
            "`->`, `~>` or `{`. Only a name with `.NAME` and `[INDEX]` can get a value",
        )),
        None => Err(cursor.fault_ahead(CONTINUATION)),
    }
}

/// The annotations in the `{ }` ahead and the text after them, if all of it is on one line.
fn annotations_of_line<'s>(cursor: &Cursor<'s>) -> Option<(Vec<Annotation>, Cursor<'s>)> {
    let mut ahead = cursor.clone();
    ahead.eat("{");
    if ahead.is_at_statement_end() {
        return None;
    }
    let mut end = cursor.clone();
    let annotations = optional_annotations(&mut end).ok()?;
    Some((annotations, end))
}

/// Whether the name of `annotation` can be that of an entry in a configuration.
fn is_entry_name(annotation: &Annotation) -> bool {
    Name::new(annotation.name()).is_some_and(|name| name.is_plain())
}

fn call(expression: Expression) -> Option<Call> {
    let ExpressionKind::Postfix(postfix) = expression.value else {
        return None;
    };
    let Postfix { start, mut steps } = *postfix;
    let last = steps.rest.pop();
    let (function, last) = match last {
        None => (start, steps.first),
        Some(last) => {
            let range = expression.range.through(steps.last().range);
            let value = ExpressionKind::Postfix(Box::new(Postfix { start, steps }));
            (Located { value, range }, last)
        }
    };
    let Step::Call(arguments) = last.value else {
        return None;
    };
    Some(Call {
        function,
        arguments: *arguments,
    })
}

fn configure(cursor: &mut Cursor<'_>, bel: Expression) -> Parsed<Configure> {
    let entries = braces(cursor, config_statement)?;
    Ok(Configure {
        bel,
        entries,
        is_line: false,
    })
}

fn config_statement(cursor: &mut Cursor<'_>) -> Parsed<ConfigStatement> {
    Ok(match cursor.word() {
        "for" => ConfigStatement::For(Box::new(for_(cursor, config_statement)?)),
        "if" => ConfigStatement::If(Box::new(if_(cursor, config_statement)?)),
        _ => ConfigStatement::Entry(entry(cursor)?),
    })
}

fn entry(cursor: &mut Cursor<'_>) -> Parsed<Entry> {
    let mut name = NonEmpty::new(cursor.name()?);
    while cursor.eat(".") {
        add(&mut name.rest, cursor.name()?);
    }
    Ok(Entry {
        name,
        bits: match cursor.ahead().starts_with(b"[") {
            true if is_at_bit_range(cursor) => Some(EntryBits::Range(bits(cursor)?)),
            true => Some(EntryBits::Index(group(cursor, ["[", "]"])?)),
            false => None,
        },
        value: match cursor.eat("=") {
            true => Some(expression(cursor)?),
            false => None,
        },
        annotations: optional_annotations(cursor)?,
    })
}

fn link(cursor: &Cursor<'_>) -> Option<Link> {
    match cursor.ahead() {
        [b'-', b'>', ..] => Some(Link::Path),
        [b'~', b'>', ..] => Some(Link::Gap),
        _ => None,
    }
}

fn path(cursor: &mut Cursor<'_>) -> Parsed<Path> {
    let start = expression(cursor)?;
    hops(cursor, start)
}

/// The path from `start` on.
fn hops(cursor: &mut Cursor<'_>, start: Expression) -> Parsed<Path> {
    let Some(first) = hop(cursor)? else {
        return Err(cursor.fault_ahead("`->` or `~>`"));
    };
    let mut hops = NonEmpty::new(first);
    while let Some(next) = hop(cursor)? {
        add(&mut hops.rest, next);
    }
    Ok(Path { start, hops })
}

fn hop(cursor: &mut Cursor<'_>) -> Parsed<Option<Hop>> {
    let Some(link) = link(cursor) else {
        return Ok(None);
    };
    cursor.skip();
    cursor.advance(2);
    let to = expression(cursor)?;
    Ok(Some(Hop { link, to }))
}

fn argument(cursor: &mut Cursor<'_>) -> Parsed<Argument> {
    let start = expression(cursor)?;
    match link(cursor) {
        Some(_) => hops(cursor, start).map(Argument::Path),
        None => Ok(Argument::Expression(start)),
    }
}

fn expression(cursor: &mut Cursor<'_>) -> Parsed<Expression> {
    let left = operand(cursor)?;
    operators(cursor, left, Level::Loosest)
}

/// `left` and the operators after it that bind tighter than `outer`.
fn operators(cursor: &mut Cursor<'_>, mut left: Expression, outer: Level) -> Parsed<Expression> {
    let mut last = None;
    while let Some((operator, length)) = operator(cursor) {
        let level = operator.level();
        if level <= outer {
            break;
        }
        if last == Some(level) && !level.repeats() {
            return Err(cursor.fault_ahead(ONE_OPERATOR));
        }
        if level == Level::Comparison && cursor.is_at("<") {
            return Err(cursor.fault("spaces around the `<` of a comparison"));
        }
        if operator.has_angle() && has_generics(&left) {
            return Err(cursor.fault_ahead(AROUND));
        }
        cursor.skip();
        cursor.advance(length);
        let right = operand(cursor)?;
        let right = operators(cursor, right, level)?;
        left = Expression::binary(left, operator, right);
        last = Some(level);
    }
    Ok(left)
}

fn operator(cursor: &Cursor<'_>) -> Option<(BinaryOperator, usize)> {
    let (operator, length) = match cursor.ahead() {
        [b'|', ..] => (BinaryOperator::Or, 1),
        [b'^', ..] => (BinaryOperator::Xor, 1),
        [b'&', ..] => (BinaryOperator::And, 1),
        [b'=', b'=', ..] => (BinaryOperator::Equal, 2),
        [b'!', b'=', ..] => (BinaryOperator::NotEqual, 2),
        [b'<', b'=', ..] => (BinaryOperator::LessOrEqual, 2),
        [b'<', ..] => (BinaryOperator::Less, 1),
        [b'>', b'=', ..] => (BinaryOperator::GreaterOrEqual, 2),
        [b'>', ..] => (BinaryOperator::Greater, 1),
        [b'.', b'.', ..] => (BinaryOperator::Range, 2),
        [b'+', ..] => (BinaryOperator::Add, 1),
        [b'-', b'>', ..] => return None,
        [b'-', ..] => (BinaryOperator::Subtract, 1),
        [b'~', b'+', ..] => (BinaryOperator::Next, 2),
        [b'*', ..] => (BinaryOperator::Multiply, 1),
        _ => return None,
    };
    let is_open = !operator.has_angle() || cursor.mode().angles_compare;
    is_open.then_some((operator, length))
}

/// An expression without a binary operator.
fn operand(cursor: &mut Cursor<'_>) -> Parsed<Expression> {
    cursor.skip();
    let start = cursor.position();
    let operator = match cursor.ahead() {
        [b'~', b'>', ..] | [b'-', b'>', ..] => return Err(cursor.fault(OPERAND)),
        [b'~', ..] => UnaryOperator::Not,
        [b'-', ..] => UnaryOperator::Negate,
        _ => {
            let first = primary(cursor)?;
            return steps(cursor, first);
        }
    };
    cursor.advance(1);
    let first = primary(cursor)?;
    let operand = Box::new(steps(cursor, first)?);
    Ok(cursor.located(start, ExpressionKind::Unary(operator, operand)))
}

/// `expression` with the steps after it.
fn steps(cursor: &mut Cursor<'_>, mut expression: Expression) -> Parsed<Expression> {
    loop {
        let start_of_step = cursor.ahead();
        let has_generics = cursor.is_at("<") && ends_with_name(&expression);
        if !matches!(start_of_step, [b'.' | b'/' | b'[' | b'(', ..]) && !has_generics
            || start_of_step.starts_with(b"..")
            || start_of_step.starts_with(b"<=")
        {
            return Ok(expression);
        }
        cursor.skip();
        let start = cursor.position();
        let step = match start_of_step[0] {
            b'.' => Step::Field(after_mark(cursor)?),
            b'/' => Step::Wire(after_mark(cursor)?),
            b'[' => Step::Index(Box::new(group(cursor, ["[", "]"])?)),
            b'(' => Step::Call(Box::new(list(cursor, ["(", ")"], argument)?)),
            _ => Step::Generics(Box::new(angles(cursor, SPACES, generic)?)),
        };
        expression = expression.with_step(cursor.located(start, step));
    }
}

fn ends_with_name(expression: &Expression) -> bool {
    match &expression.value {
        ExpressionKind::Name(_) => true,
        ExpressionKind::Postfix(postfix) => matches!(postfix.steps.last().value, Step::Field(_)),
        _ => false,
    }
}

/// An expression between `<` and `>`. Fails for a comparison with one of them.
fn generic(cursor: &mut Cursor<'_>) -> Parsed<Expression> {
    let expression = expression(cursor)?;
    let mut ahead = cursor.clone();
    let is_comparison = match cursor.ahead() {
        [b'<', ..] => true,
        [b'>', b'=', next @ ..] => next.first() != Some(&b'='),
        [b'>', ..] => {
            ahead.eat(">");
            starts_primary(&ahead) && !matches!(ahead.ahead(), [b'(' | b'[', ..])
        }
        _ => false,
    };
    match is_comparison {
        true => Err(cursor.fault_ahead(AROUND)),
        false => Ok(expression),
    }
}

/// Whether `expression` has a macro with `< >` as an operand, which nothing compares.
fn has_generics(expression: &Expression) -> bool {
    match &expression.value {
        ExpressionKind::Postfix(postfix) => {
            (postfix.steps.iter()).any(|step| matches!(step.value, Step::Generics(_)))
        }
        ExpressionKind::Unary(_, operand) => has_generics(operand),
        ExpressionKind::Binary(binary) => {
            let mut rest = binary.rest().iter().map(|(_, operand)| operand);
            has_generics(binary.first()) || rest.any(has_generics)
        }
        _ => false,
    }
}

/// The expression between two brackets.
fn group(cursor: &mut Cursor<'_>, [open, close]: [&str; 2]) -> Parsed<Expression> {
    cursor.expect(open, format_args!("`{open}`"))?;
    let outer = cursor.enter(Mode::BRACKETS)?;
    let inner = expression(cursor)?;
    cursor.expect(close, format_args!("an operator or `{close}`"))?;
    cursor.leave(outer);
    Ok(inner)
}

/// `(EXPRESSION)` or the offset `(COLUMNS, ROWS)`.
fn brackets(cursor: &mut Cursor<'_>) -> Parsed<Expression> {
    let start = cursor.position();
    cursor.expect("(", "`(`")?;
    let outer = cursor.enter(Mode::BRACKETS)?;
    let first = expression(cursor)?;
    let kind = if cursor.eat(",") {
        let rows = expression(cursor)?;
        cursor.expect(")", "an operator or `)`")?;
        ExpressionKind::Offset(Box::new([first, rows]))
    } else {
        cursor.expect(")", "an operator, `,` or `)`")?;
        first.value
    };
    cursor.leave(outer);
    Ok(cursor.located(start, kind))
}

fn starts_primary(cursor: &Cursor<'_>) -> bool {
    matches!(
        cursor.ahead(),
        [
            b'(' | b'[' | b'"' | b'\'' | b'`' | b'_' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z',
            ..,
        ]
    )
}

fn primary(cursor: &mut Cursor<'_>) -> Parsed<Expression> {
    cursor.skip();
    if !starts_primary(cursor) {
        return Err(cursor.fault(OPERAND));
    }
    let start = cursor.position();
    let kind = match cursor.ahead()[0] {
        b'(' => return brackets(cursor),
        b'[' => ExpressionKind::List(Box::new(list(cursor, ["[", "]"], expression)?)),
        b'"' => ExpressionKind::Str(cursor.read(string)?.into()),
        b'0'..=b'9' | b'\'' => literal(cursor)?,
        _ => match cursor.word() {
            word @ ("true" | "false") => {
                cursor.advance(word.len());
                ExpressionKind::Bool(word == "true")
            }
            _ => ExpressionKind::Name(cursor.name()?.value),
        },
    };
    Ok(cursor.located(start, kind))
}

fn literal(cursor: &mut Cursor<'_>) -> Parsed<ExpressionKind> {
    let digits = cursor.digits();
    let after = cursor.rest()[digits.len()..].trim_start_matches([' ', '\t']);
    if after.starts_with('\'') {
        return Ok(ExpressionKind::Value(Box::new(fasm_number(cursor)?)));
    }
    match number(digits, i64::BITS - 1) {
        Ok(int) => {
            cursor.advance(digits.len());
            Ok(ExpressionKind::Int(int))
        }
        Err(ValidationError::NumberTooLarge { .. }) => Err(cursor.fault(format_args!(
            "a number up to {}. Write a larger one as a FASM value, as in `64'hFF`",
            i64::MAX
        ))),
        Err(error) => Err(cursor.invalid(error)),
    }
}
