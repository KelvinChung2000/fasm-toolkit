use crate::design::{FileId, LineStatement, Number, Span};
use crate::error::{ParseError, ValidationError};
use crate::model::{Address, Annotation, Line, SetFeature, Value, ValueFormat, unescaped};
use num_bigint::BigUint;
use std::ops::Range;
use winnow::ascii::{line_ending, space0};
use winnow::combinator::{
    alt, cut_err, delimited, eof, opt, preceded, repeat, separated, terminated,
};
use winnow::error::{ContextError, ErrMode, StrContext, StrContextValue};
use winnow::prelude::*;
use winnow::token::{one_of, take_till, take_while};

pub(crate) struct ValueText<'s> {
    declared: Option<&'s str>,
    digits: &'s str,
    radix: u32,
    format: ValueFormat,
}

struct FeatureText<'s> {
    name: &'s str,
    address: Option<(&'s str, Option<&'s str>)>,
    value: Option<ValueText<'s>>,
}

struct LineText<'s> {
    feature: Option<FeatureText<'s>>,
    annotations: Vec<Annotation>,
    comment: Option<&'s str>,
}

pub(crate) fn expected(description: &'static str) -> StrContext {
    StrContext::Expected(StrContextValue::Description(description))
}

pub(crate) fn is_word(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

pub(crate) fn identifier<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    (
        one_of(|c: char| c.is_ascii_alphabetic()),
        take_while(0.., is_word),
    )
        .take()
        .parse_next(input)
}

/// Whether FASM++ can write `text` as the name of a tile, wire, pin or site type.
pub fn is_name(text: &str) -> bool {
    identifier.parse(text).is_ok()
}

/// Whether FASM++ can write `text` as the name of a site, which can have dots.
pub fn is_site_name(text: &str) -> bool {
    site_name.parse(text).is_ok()
}

pub(crate) fn site_name(input: &mut &str) -> ModalResult<String> {
    let segment = cut_err(identifier.context(expected("a name after `.`")));
    (
        identifier.context(expected("a site name")),
        repeat::<_, _, (), _, _>(0.., ('.', segment)),
    )
        .take()
        .map(str::to_owned)
        .parse_next(input)
}

fn feature_name<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    (identifier, repeat::<_, _, (), _, _>(0.., ('.', identifier)))
        .take()
        .parse_next(input)
}

fn decimal<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    (
        one_of(|c: char| c.is_ascii_digit()),
        take_while(0.., |c: char| c.is_ascii_digit() || c == '_'),
    )
        .take()
        .context(expected("a decimal number"))
        .parse_next(input)
}

pub(crate) fn address<'s>(input: &mut &'s str) -> ModalResult<(&'s str, Option<&'s str>)> {
    preceded(
        '[',
        cut_err(terminated(
            (
                delimited(space0, decimal, space0),
                opt(preceded(':', cut_err(delimited(space0, decimal, space0)))),
            ),
            ']'.context(expected("`:` or `]`")),
        )),
    )
    .parse_next(input)
}

fn radix(input: &mut &str) -> ModalResult<(u32, ValueFormat)> {
    alt((
        'h'.value((16, ValueFormat::Hex)),
        'b'.value((2, ValueFormat::Binary)),
        'd'.value((10, ValueFormat::Decimal)),
        'o'.value((8, ValueFormat::Octal)),
    ))
    .context(expected("one of the radixes `h`, `b`, `d` and `o`"))
    .parse_next(input)
}

fn radix_digits<'s>(radix: u32) -> impl ModalParser<&'s str, &'s str, ContextError> {
    take_while(1.., move |c: char| c.is_digit(radix) || c == '_')
        .verify(|digits: &str| digits.contains(|c| c != '_'))
        .context(expected("digits of the radix"))
}

pub(crate) fn value<'s>(input: &mut &'s str) -> ModalResult<ValueText<'s>> {
    let leading = terminated(opt(decimal), space0).parse_next(input)?;
    if opt('\'').parse_next(input)?.is_some() {
        let (radix, format) = delimited(space0, radix, space0).parse_next(input)?;
        let digits = radix_digits(radix).parse_next(input)?;
        return Ok(ValueText {
            declared: leading,
            digits,
            radix,
            format,
        });
    }
    let digits = match leading {
        Some(digits) => digits,
        None => decimal.context(expected("`'`")).parse_next(input)?,
    };
    Ok(ValueText {
        declared: None,
        digits,
        radix: 10,
        format: ValueFormat::Plain,
    })
}

fn set_feature<'s>(input: &mut &'s str) -> ModalResult<FeatureText<'s>> {
    let name = terminated(feature_name, space0).parse_next(input)?;
    let address = terminated(opt(address), space0).parse_next(input)?;
    let value = opt(preceded(('=', space0), cut_err(value))).parse_next(input)?;
    Ok(FeatureText {
        name,
        address,
        value,
    })
}

/// The text between quotes, with its escapes.
fn quoted<'s>(description: &'static str) -> impl ModalParser<&'s str, &'s str, ContextError> {
    let part = alt((
        take_while(1.., |c| !matches!(c, '"' | '\\' | '\n')),
        "\\\"",
        "\\\\",
    ));
    delimited(
        '"'.context(expected(description)),
        repeat::<_, _, (), _, _>(0.., part).take(),
        '"'.context(expected("`\"`, `\\\"` or `\\\\`")),
    )
}

pub(crate) fn string(input: &mut &str) -> ModalResult<String> {
    quoted("a quoted name").map(unescaped).parse_next(input)
}

fn annotation_name<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    (
        one_of(|c: char| c.is_ascii_alphabetic() || c == '.'),
        take_while(0.., is_word),
    )
        .take()
        .context(expected("an annotation name"))
        .parse_next(input)
}

fn annotation(input: &mut &str) -> ModalResult<Annotation> {
    let name = annotation_name.parse_next(input)?;
    cut_err((space0, '='.context(expected("`=`")), space0)).parse_next(input)?;
    let value = cut_err(quoted("a quoted value")).parse_next(input)?;
    Ok(Annotation::from_escaped(name, value).expect("the grammar accepts escaped text only"))
}

pub(crate) fn annotations(input: &mut &str) -> ModalResult<Vec<Annotation>> {
    delimited(
        ('{', space0),
        cut_err(separated(1.., annotation, (space0, ',', space0))),
        cut_err((space0, '}'.context(expected("`,` or `}`")))),
    )
    .parse_next(input)
}

pub(crate) fn comment<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    preceded('#', take_till(0.., ['\n', '\r'])).parse_next(input)
}

fn end_of_line(input: &mut &str) -> ModalResult<()> {
    alt((line_ending.void(), (opt('\r'), eof).void())).parse_next(input)
}

pub(crate) fn end_of_statement<'s>(input: &mut &'s str) -> ModalResult<Option<&'s str>> {
    delimited(
        space0,
        opt(comment),
        end_of_line.context(expected("the end of the line")),
    )
    .parse_next(input)
}

fn line<'s>(input: &mut &'s str) -> ModalResult<LineText<'s>> {
    let feature = delimited(space0, opt(set_feature), space0).parse_next(input)?;
    let annotations = opt(annotations).parse_next(input)?;
    let comment = end_of_statement.parse_next(input)?;
    Ok(LineText {
        feature,
        annotations: annotations.unwrap_or_default(),
        comment,
    })
}

pub(crate) fn number<T: std::str::FromStr>(text: &str, bits: u32) -> Result<T, ValidationError> {
    if text.ends_with('_') || text.contains("__") {
        let digits = text.to_owned();
        return Err(ValidationError::MisplacedUnderscore { digits });
    }
    let digits = text.replace('_', "");
    digits
        .parse()
        .map_err(|_| ValidationError::NumberTooLarge { digits, bits })
}

impl ValueText<'_> {
    pub(crate) fn value(&self) -> Value {
        let digits = self.digits.replace('_', "");
        let bits = BigUint::parse_bytes(digits.as_bytes(), self.radix)
            .expect("the grammar accepts digits of the radix only");
        Value {
            bits,
            format: self.format,
        }
    }

    pub(crate) fn number(&self) -> Result<Number, ValidationError> {
        let width = self.declared.map(|digits| number(digits, u64::BITS));
        Number::new(self.value(), width.transpose()?)
    }
}

pub(crate) fn checked_address(
    (first, low): (&str, Option<&str>),
) -> Result<Address, ValidationError> {
    let first = number(first, u32::BITS)?;
    match low {
        None => Ok(Address::bit(first)),
        Some(low) => Address::range(first, number(low, u32::BITS)?),
    }
}

impl FeatureText<'_> {
    fn validate(&self) -> Result<SetFeature, ValidationError> {
        let address = self.address.map(checked_address).transpose()?;
        let Some(text) = &self.value else {
            return Ok(SetFeature::enabled(self.name, address));
        };
        let value = text.value();
        let used = value.bits.bits();
        let set_feature = SetFeature::assigned(self.name, address, value)?;
        let Some(declared) = text.declared else {
            return Ok(set_feature);
        };
        let declared = number(declared, u64::BITS)?;
        set_feature.check_declared(declared)?;
        if declared != 0 && used > declared {
            return Err(ValidationError::ValueExceedsDeclared {
                value: text.value().bits,
                declared,
                feature: self.name.to_owned(),
            });
        }
        Ok(set_feature)
    }
}

impl LineText<'_> {
    fn validate(self) -> Result<Line, ValidationError> {
        Ok(Line {
            set_feature: self.feature.map(|text| text.validate()).transpose()?,
            annotations: self.annotations,
            comment: self.comment.map(str::to_owned),
        })
    }
}

pub(crate) fn syntax_error(
    start: &str,
    rest: &str,
    line: usize,
    error: ErrMode<ContextError>,
) -> ParseError {
    let expected = error
        .into_inner()
        .expect("a parser of complete text never asks for more")
        .context()
        .filter_map(|context| match context {
            StrContext::Expected(value) => Some(value.to_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" or ");
    unexpected(start, rest, line, expected)
}

/// The fault of a line that has `start` as its text, where the text `rest` is wrong.
pub(crate) fn unexpected(start: &str, rest: &str, line: usize, expected: String) -> ParseError {
    let read = &start[..start.len() - rest.len()];
    ParseError::Syntax {
        line,
        column: read.chars().count() + 1,
        found: match rest.chars().next() {
            None | Some('\n') => "end of line".to_owned(),
            Some(character) => format!("{character:?}"),
        },
        expected,
    }
}

/// Whether `text` is FASM++ and not FASM. The first line that is not blank or a comment tells it:
/// `design` and a name start a program, but `design` alone is a feature.
pub fn is_program(text: &str) -> bool {
    const SPACES: [char; 2] = [' ', '\t'];
    let first = (text.lines())
        .map(|line| line.trim_start_matches(SPACES))
        .find(|line| !line.is_empty() && !line.starts_with('#'));
    let Some(after) = first.and_then(|line| line.strip_prefix("design")) else {
        return false;
    };
    let name = after.trim_start_matches(SPACES);
    let starts_name = |c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '`');
    name.len() < after.len() && name.starts_with(starts_name)
}

/// Fails if a place in `text` does not fit in a [`Span`](crate::Span).
pub(crate) fn check_length(text: &str) -> Result<(), ParseError> {
    if u32::try_from(text.len()).is_err() {
        return Err(ParseError::Invalid {
            line: 1,
            error: ValidationError::TextTooLong { bytes: text.len() },
        });
    }
    Ok(())
}

pub(crate) fn parse_line(rest: &mut &str, number: usize) -> Result<Line, ParseError> {
    let start = *rest;
    let parsed = line(rest).map_err(|error| syntax_error(start, rest, number, error))?;
    parsed.validate().map_err(|error| ParseError::Invalid {
        line: number,
        error,
    })
}

/// The lines of FASM in `text` that are not blank, each with its number and its bytes.
fn numbered_lines(
    text: &str,
) -> impl Iterator<Item = Result<(Line, usize, Range<usize>), ParseError>> {
    let mut rest = text;
    let mut number = 0;
    std::iter::from_fn(move || {
        while !rest.is_empty() {
            let start = rest;
            number += 1;
            let line = match parse_line(&mut rest, number) {
                Ok(line) if line.is_blank() => continue,
                Ok(line) => line,
                Err(error) => return Some(Err(error)),
            };
            let written = &start[..start.len() - rest.len()];
            let content = written.trim_start_matches([' ', '\t']);
            let first = text.len() - rest.len() - content.len();
            return Some(Ok((line, number, first..first + content.trim_end().len())));
        }
        None
    })
}

/// Parses FASM text and leaves out blank lines. Returns the first fault in the text.
pub fn parse(text: &str) -> Result<Vec<Line>, ParseError> {
    let lines = numbered_lines(text);
    lines.map(|found| Ok(found?.0)).collect()
}

/// Does the same as [`parse`], and gives each line its place.
pub(crate) fn parse_lines(text: &str) -> Result<Vec<LineStatement>, ParseError> {
    check_length(text)?;
    let offset = |bytes| u32::try_from(bytes).expect("the text has at most `u32::MAX` bytes");
    let statement = |(line, number, bytes): (Line, usize, Range<usize>)| LineStatement {
        line,
        span: Some(Span {
            line: offset(number),
            bytes: Some(offset(bytes.start)..offset(bytes.end)),
            file: FileId::MAIN,
            via: None,
        }),
    };
    numbered_lines(text)
        .map(|found| found.map(statement))
        .collect()
}
