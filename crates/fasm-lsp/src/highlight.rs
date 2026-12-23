use crate::text::{Encoding, Text};
use fasm::{Role, Token, Tokenizer, Version};
use ls_types::{
    SemanticToken, SemanticTokenType, SemanticTokens, SemanticTokensFullOptions,
    SemanticTokensLegend, SemanticTokensOptions,
};

const TYPES: [SemanticTokenType; 13] = [
    SemanticTokenType::KEYWORD,
    SemanticTokenType::COMMENT,
    SemanticTokenType::STRING,
    SemanticTokenType::NUMBER,
    SemanticTokenType::OPERATOR,
    SemanticTokenType::TYPE,
    SemanticTokenType::VARIABLE,
    SemanticTokenType::NAMESPACE,
    SemanticTokenType::FUNCTION,
    SemanticTokenType::PROPERTY,
    SemanticTokenType::PARAMETER,
    SemanticTokenType::ENUM_MEMBER,
    SemanticTokenType::DECORATOR,
];

fn token_type(role: Role) -> SemanticTokenType {
    match role {
        Role::Keyword => SemanticTokenType::KEYWORD,
        Role::Comment => SemanticTokenType::COMMENT,
        Role::String | Role::Instance | Role::Net | Role::Macro | Role::Port => {
            SemanticTokenType::STRING
        }
        Role::Number => SemanticTokenType::NUMBER,
        Role::Operator => SemanticTokenType::OPERATOR,
        Role::Kind => SemanticTokenType::TYPE,
        Role::Site | Role::Start => SemanticTokenType::VARIABLE,
        Role::Tile => SemanticTokenType::NAMESPACE,
        Role::Wire | Role::Lut => SemanticTokenType::FUNCTION,
        Role::Pin | Role::LutOutput | Role::Setting | Role::Feature => SemanticTokenType::PROPERTY,
        Role::LutInput => SemanticTokenType::PARAMETER,
        Role::SettingOption | Role::Constant => SemanticTokenType::ENUM_MEMBER,
        Role::Annotation => SemanticTokenType::DECORATOR,
    }
}

pub(crate) fn options() -> SemanticTokensOptions {
    SemanticTokensOptions {
        legend: SemanticTokensLegend {
            token_types: TYPES.to_vec(),
            token_modifiers: Vec::new(),
        },
        full: Some(SemanticTokensFullOptions::Bool(true)),
        ..SemanticTokensOptions::default()
    }
}

/// The tokens of `text`, each with its distance from the one before it.
pub(crate) fn highlight(text: &Text, encoding: Encoding) -> SemanticTokens {
    let mut data = Vec::new();
    let mut last_line = 0;
    let mut tokenizer = Tokenizer::new(Version::V1);
    for (line, content) in text.as_ref().split('\n').enumerate() {
        let mut last_start = 0;
        for Token { role, bytes } in tokenizer.line(content) {
            let token_type = token_type(role);
            let index = TYPES.iter().position(|known| *known == token_type);
            data.push(SemanticToken {
                delta_line: (line - last_line) as u32,
                delta_start: encoding.length(&content[last_start..bytes.start]) as u32,
                length: encoding.length(&content[bytes.clone()]) as u32,
                token_type: index.expect("the legend has every type") as u32,
                token_modifiers_bitset: 0,
            });
            (last_line, last_start) = (line, bytes.start);
        }
    }
    SemanticTokens {
        result_id: None,
        data,
    }
}
