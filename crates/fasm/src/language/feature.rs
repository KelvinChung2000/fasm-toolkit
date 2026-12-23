use super::tree::{
    Assign, Assigned, ConfigStatement, Configure, Entry, Expression, ExpressionKind, Feature,
    NonEmpty, Statement, Step,
};
use crate::design::Number;
use crate::error::ValidationError;
use crate::model::{Address, Annotation, SetFeature};
use crate::parser::is_name;
use std::borrow::Cow;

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
    if let Some(declared) = number.width() {
        set_feature.check_declared(declared)?;
    }
    Ok(set_feature)
}

impl ExpressionKind {
    /// The number that a literal stands for in FASM.
    pub fn literal(&self) -> Option<Cow<'_, Number>> {
        match self {
            Self::Int(int) => Number::from_int(*int).map(Cow::Owned),
            Self::Value(number) => Some(Cow::Borrowed(number)),
            _ => None,
        }
    }
}

impl Statement {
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
