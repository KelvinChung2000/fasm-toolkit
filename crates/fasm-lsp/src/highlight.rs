use crate::files::is_program;
use crate::outline::{Outline, Role};
use crate::text::{Encoding, Text};
use crate::version1;
use fasm_device::Device;
use ls_types::{
    SemanticToken, SemanticTokenModifier, SemanticTokenType, SemanticTokens,
    SemanticTokensFullOptions, SemanticTokensLegend, SemanticTokensOptions,
};

const TYPES: [SemanticTokenType; 15] = [
    SemanticTokenType::KEYWORD,
    SemanticTokenType::COMMENT,
    SemanticTokenType::STRING,
    SemanticTokenType::NUMBER,
    SemanticTokenType::OPERATOR,
    SemanticTokenType::TYPE,
    SemanticTokenType::MACRO,
    SemanticTokenType::FUNCTION,
    SemanticTokenType::PARAMETER,
    SemanticTokenType::VARIABLE,
    SemanticTokenType::PROPERTY,
    SemanticTokenType::NAMESPACE,
    SemanticTokenType::STRUCT,
    SemanticTokenType::ENUM_MEMBER,
    SemanticTokenType::DECORATOR,
];

/// What is special to a design. A theme can give each of them its own colour.
const MODIFIERS: [SemanticTokenModifier; 8] = [
    SemanticTokenModifier::DEFAULT_LIBRARY,
    SemanticTokenModifier::new("cell"),
    SemanticTokenModifier::new("net"),
    SemanticTokenModifier::new("instance"),
    SemanticTokenModifier::new("wire"),
    SemanticTokenModifier::new("pin"),
    SemanticTokenModifier::new("link"),
    SemanticTokenModifier::new("gap"),
];

fn token_type(role: Role) -> (SemanticTokenType, Option<&'static str>) {
    let (kind, modifier) = match role {
        Role::Keyword => (SemanticTokenType::KEYWORD, None),
        Role::Comment => (SemanticTokenType::COMMENT, None),
        Role::String => (SemanticTokenType::STRING, None),
        Role::Number => (SemanticTokenType::NUMBER, None),
        Role::Operator => (SemanticTokenType::OPERATOR, None),
        Role::Link => (SemanticTokenType::OPERATOR, Some("link")),
        Role::Gap => (SemanticTokenType::KEYWORD, Some("gap")),
        Role::Type => (SemanticTokenType::TYPE, None),
        Role::Macro => (SemanticTokenType::MACRO, None),
        Role::Function => (SemanticTokenType::FUNCTION, None),
        Role::Library => (SemanticTokenType::FUNCTION, Some("defaultLibrary")),
        Role::Parameter => (SemanticTokenType::PARAMETER, None),
        Role::Variable | Role::File => (SemanticTokenType::VARIABLE, None),
        Role::Cell => (SemanticTokenType::VARIABLE, Some("cell")),
        Role::Net => (SemanticTokenType::VARIABLE, Some("net")),
        Role::Instance => (SemanticTokenType::VARIABLE, Some("instance")),
        Role::Member | Role::Setting | Role::Feature => (SemanticTokenType::PROPERTY, None),
        Role::Wire => (SemanticTokenType::PROPERTY, Some("wire")),
        Role::Pin => (SemanticTokenType::PROPERTY, Some("pin")),
        Role::Tile => (SemanticTokenType::NAMESPACE, None),
        Role::Bel => (SemanticTokenType::STRUCT, None),
        Role::Option => (SemanticTokenType::ENUM_MEMBER, None),
        Role::Annotation => (SemanticTokenType::DECORATOR, None),
    };
    (kind, modifier)
}

pub(crate) fn options() -> SemanticTokensOptions {
    SemanticTokensOptions {
        legend: SemanticTokensLegend {
            token_types: TYPES.to_vec(),
            token_modifiers: MODIFIERS.to_vec(),
        },
        full: Some(SemanticTokensFullOptions::Bool(true)),
        ..SemanticTokensOptions::default()
    }
}

/// The tokens of `text`, each with its distance from the one before it.
pub(crate) fn highlight(
    text: &Text,
    encoding: Encoding,
    device: Option<&Device>,
) -> SemanticTokens {
    let written = text.as_ref();
    let words = match is_program(written) {
        true => Outline::of(written, device).words,
        false => version1::words(written),
    };
    let mut data = Vec::with_capacity(words.len());
    let (mut last_line, mut line_start, mut last_start) = (0, 0, 0);
    for word in words {
        let bytes = word.bytes();
        let mut lines = 0;
        while let Some(end) = next_line(text, last_line, bytes.start) {
            (last_line, line_start, last_start) = (last_line + 1, end, end);
            lines += 1;
        }
        debug_assert!(line_start <= bytes.start);
        let (token_type, modifier) = token_type(word.role);
        let index = TYPES.iter().position(|known| *known == token_type);
        let modifier = modifier.map_or(0, |modifier| {
            let place = MODIFIERS
                .iter()
                .position(|known| known.as_str() == modifier);
            1 << place.expect("the legend has every modifier")
        });
        data.push(SemanticToken {
            delta_line: lines,
            delta_start: encoding.length(&written[last_start..bytes.start]) as u32,
            length: encoding.length(&written[bytes.clone()]) as u32,
            token_type: index.expect("the legend has every type") as u32,
            token_modifiers_bitset: modifier,
        });
        last_start = bytes.start;
    }
    SemanticTokens {
        result_id: None,
        data,
    }
}

/// The start of the line after `line`, if `byte` is not before it.
fn next_line(text: &Text, line: usize, byte: usize) -> Option<usize> {
    let next = text.line(line).end + 1;
    (next <= byte).then_some(next)
}
