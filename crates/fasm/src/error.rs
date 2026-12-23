use crate::design::Version;
use crate::design_writer::ChosenName;
use num_bigint::BigUint;
use thiserror::Error;

/// A FASM part that reads correctly but breaks a rule of the format.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ValidationError {
    #[error("address high ({high}) must be >= low ({low})")]
    ReversedAddress { high: u32, low: u32 },
    #[error("misplaced underscore in {digits}")]
    MisplacedUnderscore { digits: String },
    #[error("{digits} does not fit in {bits} bits")]
    NumberTooLarge { digits: String, bits: u32 },
    #[error("value {value} does not fit in width {width} for feature {feature}")]
    ValueTooWide {
        value: BigUint,
        width: u64,
        feature: String,
    },
    #[error("declared width {declared} exceeds address width {width} for feature {feature}")]
    DeclaredTooWide {
        declared: u64,
        width: u64,
        feature: String,
    },
    #[error("value {value} does not fit in declared width {declared} for feature {feature}")]
    ValueExceedsDeclared {
        value: BigUint,
        declared: u64,
        feature: String,
    },
    #[error(
        "annotation {name} has an unescaped value {value:?}; build it with Annotation::from_text"
    )]
    UnescapedAnnotation { name: String, value: String },
    #[error("value {value} does not fit in its declared width {width}. Declare a larger width")]
    NumberTooWide { value: BigUint, width: u64 },
    #[error("a plain decimal cannot declare the width {width}. Use a format with a radix")]
    PlainWithWidth { width: u64 },
    #[error(
        "FASM++ version {version} is not supported, only {} and {}",
        Version::V1,
        Version::V2
    )]
    UnsupportedVersion { version: String },
    #[error(
        "a design of FASM++ version {} needs a device. Read the file with \
         `load_design(path, device)`",
        Version::V2
    )]
    NeedsDevice,
    #[error(
        "the text has {bytes} bytes, but a FASM++ file has at most {}. Split it with `import`",
        u32::MAX
    )]
    TextTooLong { bytes: usize },
    #[error("macro {} has no instance that it is placed by. Add an `inst`", ChosenName(.name))]
    NoInstance { name: String },
    #[error(
        "macro {} has {count} instances. Name the one that it is placed by, as in \
         `macro {}<{}> {{`",
        ChosenName(.name),
        ChosenName(.name),
        ChosenName(.first)
    )]
    SeveralInstances {
        name: String,
        count: usize,
        first: String,
    },
}

/// The first fault in a FASM text. Lines and columns count from one, columns in characters.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ParseError {
    #[error("unexpected {found} at line {line}, column {column}, expected {expected}")]
    Syntax {
        line: usize,
        column: usize,
        found: String,
        expected: String,
    },
    #[error("line {line}: {error}")]
    Invalid { line: usize, error: ValidationError },
}
