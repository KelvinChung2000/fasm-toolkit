use crate::design::Number;
use crate::error::{ParseError, ValidationError};
use crate::model::{Address, Annotation, Line, SetFeature, Value, ValueFormat};
use num_bigint::BigUint;
use winnow::ascii::{line_ending, space0};
use winnow::combinator::{
    alt, cut_err, delimited, eof, opt, preceded, repeat, separated, terminated,
};
use winnow::error::{ContextError, ErrMode, StrContext, StrContextValue};
use winnow::prelude::*;
use winnow::token::{one_of, take_till, take_while};

pub(crate) struct ValueText<'s> {
    pub declared: Option<&'s str>,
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

pub(crate) fn feature_name<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    (identifier, repeat::<_, _, (), _, _>(0.., ('.', identifier)))
        .take()
        .parse_next(input)
}

pub(crate) fn decimal<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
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

fn annotation_value<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    let part = alt((
        take_while(1.., |c| !matches!(c, '"' | '\\' | '\n')),
        "\\\"",
        "\\\\",
    ));
    delimited(
        '"'.context(expected("a quoted value")),
        repeat::<_, _, (), _, _>(0.., part).take(),
        '"'.context(expected("`\"`, `\\\"` or `\\\\`")),
    )
    .parse_next(input)
}

pub(crate) fn annotation_name<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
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
    let value = cut_err(annotation_value).parse_next(input)?;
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

fn line<'s>(input: &mut &'s str) -> ModalResult<LineText<'s>> {
    let feature = delimited(space0, opt(set_feature), space0).parse_next(input)?;
    let annotations = terminated(opt(annotations), space0).parse_next(input)?;
    let comment = opt(preceded('#', take_till(0.., ['\n', '\r']))).parse_next(input)?;
    alt((line_ending.void(), (opt('\r'), eof).void()))
        .context(expected("the end of the line"))
        .parse_next(input)?;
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
        if declared > set_feature.width() {
            return Err(ValidationError::DeclaredTooWide {
                declared,
                width: set_feature.width(),
                feature: self.name.to_owned(),
            });
        }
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

/// Parses FASM text and leaves out blank lines. Returns the first fault in the text.
pub fn parse(text: &str) -> Result<Vec<Line>, ParseError> {
    let mut rest = text;
    let mut lines = Vec::new();
    let mut number = 0;
    while !rest.is_empty() {
        number += 1;
        let line = parse_line(&mut rest, number)?;
        if !line.is_blank() {
            lines.push(line);
        }
    }
    Ok(lines)
}
