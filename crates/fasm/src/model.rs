use crate::error::ValidationError;
use num_bigint::BigUint;
use std::borrow::Cow;

/// How a value is written in the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValueFormat {
    /// `42`
    Plain,
    /// `8'd42`
    Decimal,
    /// `8'h2A`
    Hex,
    /// `8'b101010`
    Binary,
    /// `8'o52`
    Octal,
}

/// One bit `[low]` or a range `[high:low]`. `[17]` and `[17:17]` are different.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Address {
    low: u32,
    high: Option<u32>,
}

impl Address {
    pub fn bit(index: u32) -> Self {
        Self {
            low: index,
            high: None,
        }
    }

    /// Fails if `high` is below `low`.
    pub fn range(high: u32, low: u32) -> Result<Self, ValidationError> {
        if high < low {
            return Err(ValidationError::ReversedAddress { high, low });
        }
        Ok(Self {
            low,
            high: Some(high),
        })
    }

    pub fn low(self) -> u32 {
        self.low
    }

    /// The top of a range, or `None` for one bit.
    pub fn high(self) -> Option<u32> {
        self.high
    }

    pub fn width(self) -> u64 {
        self.high
            .map_or(1, |high| u64::from(high) - u64::from(self.low) + 1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Value {
    pub bits: BigUint,
    pub format: ValueFormat,
}

/// A feature assignment such as `feature[31:0] = 42`. Its value always fits its address.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SetFeature {
    feature: String,
    address: Option<Address>,
    value: Option<Value>,
}

impl SetFeature {
    /// A feature without a value, which sets it to one.
    pub fn enabled(feature: impl Into<String>, address: Option<Address>) -> Self {
        Self {
            feature: feature.into(),
            address,
            value: None,
        }
    }

    /// Fails if `value` needs more bits than `address` has.
    pub fn assigned(
        feature: impl Into<String>,
        address: Option<Address>,
        value: Value,
    ) -> Result<Self, ValidationError> {
        let feature = feature.into();
        let width = address.map_or(1, Address::width);
        if value.bits.bits() > width {
            return Err(ValidationError::ValueTooWide {
                value: value.bits,
                width,
                feature,
            });
        }
        Ok(Self {
            feature,
            address,
            value: Some(value),
        })
    }

    /// Fails if the value declares more bits than the address has.
    pub(crate) fn check_declared(&self, declared: u64) -> Result<(), ValidationError> {
        let width = self.width();
        if declared > width {
            return Err(ValidationError::DeclaredTooWide {
                declared,
                width,
                feature: self.feature.clone(),
            });
        }
        Ok(())
    }

    pub fn feature(&self) -> &str {
        &self.feature
    }

    /// The same address and value under another feature name.
    pub fn renamed(&self, feature: impl Into<String>) -> Self {
        Self {
            feature: feature.into(),
            ..self.clone()
        }
    }

    pub fn address(&self) -> Option<Address> {
        self.address
    }

    /// The value as written, or `None` when the text has no `=`.
    pub fn value(&self) -> Option<&Value> {
        self.value.as_ref()
    }

    pub fn width(&self) -> u64 {
        self.address.map_or(1, Address::width)
    }

    /// One feature per set bit, lowest first. Bit zero has no address.
    pub fn set_bits(&self) -> impl Iterator<Item = SetFeature> {
        let low = self.address.map_or(0, Address::low);
        let one = BigUint::from(1u8);
        let bits = self.value.as_ref().map_or(one, |value| value.bits.clone());
        (low..=u32::MAX)
            .zip(0..bits.bits())
            .filter(move |&(_, offset)| bits.bit(offset))
            .map(|(index, _)| {
                let address = (index != 0).then(|| Address::bit(index));
                SetFeature::enabled(self.feature.as_str(), address)
            })
    }
}

/// A `name = "value"` annotation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Annotation {
    name: String,
    escaped: String,
}

impl Annotation {
    /// Builds an annotation from plain text and adds the escapes.
    pub fn from_text(name: impl Into<String>, text: &str) -> Self {
        Self {
            name: name.into(),
            escaped: text.replace('\\', "\\\\").replace('"', "\\\""),
        }
    }

    /// Takes the text between the quotes as a file holds it. Fails if an escape is missing.
    pub fn from_escaped(
        name: impl Into<String>,
        escaped: impl Into<String>,
    ) -> Result<Self, ValidationError> {
        let (name, escaped) = (name.into(), escaped.into());
        let mut characters = escaped.chars();
        while let Some(character) = characters.next() {
            let valid = match character {
                '"' | '\n' => false,
                '\\' => matches!(characters.next(), Some('"' | '\\')),
                _ => true,
            };
            if !valid {
                return Err(ValidationError::UnescapedAnnotation {
                    name,
                    value: escaped,
                });
            }
        }
        Ok(Self { name, escaped })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The text between the quotes as a file holds it.
    pub fn escaped(&self) -> &str {
        &self.escaped
    }

    /// The value with its escapes resolved.
    pub fn text(&self) -> String {
        let mut characters = self.escaped.chars();
        std::iter::from_fn(|| match characters.next() {
            Some('\\') => characters.next(),
            character => character,
        })
        .collect()
    }
}

/// One FASM line. The comment leaves out the `#`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Line {
    pub set_feature: Option<SetFeature>,
    pub annotations: Vec<Annotation>,
    pub comment: Option<String>,
}

impl Line {
    /// The same line with the address `[0]` if it has a value and no address. An instance of
    /// FASM++ 2 needs it, because `NAME = VALUE` is an equation there.
    pub fn addressed(&self) -> Cow<'_, Self> {
        let bare = (self.set_feature.as_ref()).filter(|feature| feature.address.is_none());
        let Some((feature, value)) = bare.and_then(|feature| Some((feature, feature.value()?)))
        else {
            return Cow::Borrowed(self);
        };
        let address = Some(Address::bit(0));
        let feature = SetFeature::assigned(feature.feature(), address, value.clone());
        Cow::Owned(Self {
            set_feature: Some(feature.expect("a value of one bit fits one bit")),
            ..self.clone()
        })
    }

    pub(crate) fn is_blank(&self) -> bool {
        self.set_feature.is_none() && self.annotations.is_empty() && self.comment.is_none()
    }
}

impl From<SetFeature> for Line {
    fn from(set_feature: SetFeature) -> Self {
        Self {
            set_feature: Some(set_feature),
            ..Self::default()
        }
    }
}
