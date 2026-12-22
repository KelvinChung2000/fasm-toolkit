use crate::device::FeatureId;
use crate::fault::Sources;
use crate::{Device, Fault, TableEntry};
use fasm::{Address, Expression, SetFeature, Span, Value, ValueFormat};
use himbaechel_chipdb::fasm_section::LutOutput;
use num_bigint::BigUint;
use rustc_hash::FxHashMap;
use std::fmt::{self, Display, Formatter};

fn ones(width: u64) -> BigUint {
    (BigUint::from(1u8) << width) - 1u8
}

/// The statement that gives bits of a word.
#[derive(Debug, Clone)]
pub(crate) enum Giver<'a> {
    Setting(&'a str),
    Equation { lut: &'a str, output: &'a LutOutput },
    Line(&'a SetFeature),
}

impl Display for Giver<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Setting(name) => write!(f, "attr {name}"),
            Self::Equation { lut, output } => write!(f, "lut {lut} {}", output.name),
            Self::Line(feature) => {
                f.write_str(feature.feature())?;
                feature.address().map_or(Ok(()), |address| address.fmt(f))
            }
        }
    }
}

/// What one statement says about a word: the bits of `value` where `given` is set.
#[derive(Debug, Clone)]
pub(crate) struct Claim<'a> {
    pub(crate) giver: Giver<'a>,
    pub(crate) given: BigUint,
    pub(crate) value: BigUint,
    pub(crate) span: Option<&'a Span>,
}

impl<'a> Claim<'a> {
    pub(crate) fn setting(
        name: &'a str,
        value: &Value,
        width: u32,
        span: Option<&'a Span>,
    ) -> Self {
        Self {
            giver: Giver::Setting(name),
            given: ones(width.into()),
            value: value.bits.clone(),
            span,
        }
    }

    /// `table` holds one bit for each entry of `output`.
    pub(crate) fn equation(
        lut: &'a str,
        output: &'a LutOutput,
        table: BigUint,
        span: Option<&'a Span>,
    ) -> Self {
        Self {
            giver: Giver::Equation { lut, output },
            given: ones(1 << output.inputs.len()) << output.first_bit,
            value: table << output.first_bit,
            span,
        }
    }

    /// A feature without a value says nothing about the bits that it does not set.
    pub(crate) fn line(feature: &'a SetFeature, span: Option<&'a Span>) -> Self {
        let low = feature.address().map_or(0, Address::low);
        let (given, value) = match feature.value() {
            Some(value) => (ones(feature.width()), value.bits.clone()),
            None => (BigUint::from(1u8), BigUint::from(1u8)),
        };
        Self {
            giver: Giver::Line(feature),
            given: given << low,
            value: value << low,
            span,
        }
    }

    fn entry(&self, bit: u64) -> Option<TableEntry> {
        let Giver::Equation { output, .. } = &self.giver else {
            return None;
        };
        Some(TableEntry {
            output: output.name.clone(),
            index: bit - u64::from(output.first_bit),
            inputs: output.inputs.clone(),
        })
    }
}

/// The value of a feature that settings and LUT equations give together.
#[derive(Debug, Default)]
struct Word<'a> {
    value: BigUint,
    format: Option<ValueFormat>,
    claims: Vec<Claim<'a>>,
}

/// The words of a design. Every statement about a word must agree with the others.
#[derive(Debug)]
pub(crate) struct Words<'a> {
    sources: Sources<'a>,
    words: FxHashMap<FeatureId, Word<'a>>,
}

impl<'a> Words<'a> {
    pub(crate) fn new(sources: Sources<'a>) -> Self {
        Self {
            sources,
            words: FxHashMap::default(),
        }
    }

    /// Fails if a statement about `feature` gives another value to a bit of `claim`.
    pub(crate) fn check(
        &self,
        feature: FeatureId,
        claim: &Claim<'_>,
        device: &Device,
    ) -> Result<(), Box<Fault>> {
        let claims = (self.words.get(&feature)).map_or(&[][..], |word| &word.claims);
        for other in claims {
            let differing = (&other.value ^ &claim.value) & &other.given & &claim.given;
            if let Some(bit) = differing.trailing_zeros() {
                return Err(Fault::WordConflict {
                    statement: claim.giver.to_string(),
                    other: other.giver.to_string(),
                    other_place: other.span.map(|span| self.sources.locate(span)),
                    feature: device.feature_full_name(feature),
                    bit,
                    entry: claim.entry(bit).or_else(|| other.entry(bit)),
                }
                .into());
            }
        }
        Ok(())
    }

    /// Adds `claim` to the word of `feature`. Returns whether it is the first one.
    pub(crate) fn add(
        &mut self,
        feature: FeatureId,
        claim: Claim<'a>,
        format: Option<ValueFormat>,
        device: &Device,
    ) -> Result<bool, Box<Fault>> {
        self.check(feature, &claim, device)?;
        let word = self.words.entry(feature).or_default();
        word.value |= &claim.value;
        word.format = word.format.or(format);
        word.claims.push(claim);
        Ok(word.claims.len() == 1)
    }

    pub(crate) fn value(&self, feature: FeatureId) -> &BigUint {
        &self.words[&feature].value
    }

    /// The line that sets the whole of `feature`.
    pub(crate) fn set_feature(&self, feature: FeatureId, device: &Device) -> SetFeature {
        let word = &self.words[&feature];
        let width = device.feature_data(feature).width;
        let address = (width > 1).then(|| Address::range(width - 1, 0).expect("0 is the lowest"));
        let value = Value {
            bits: word.value.clone(),
            format: word.format.unwrap_or(ValueFormat::Hex),
        };
        SetFeature::assigned(device.feature_full_name(feature), address, value)
            .expect("every claim fits the width of the feature")
    }
}

/// The value of `function` for each entry of a table over `inputs`. Fails with the inputs
/// that are not in `inputs`.
pub(crate) fn table<'e>(
    function: &'e Expression,
    inputs: &[String],
) -> Result<BigUint, Vec<&'e str>> {
    let entries = 1u64 << inputs.len();
    let all = ones(entries);
    let mut unknown = Vec::new();
    let mut values: Vec<BigUint> = Vec::new();
    for part in function.postorder() {
        let mut operand = || values.pop().expect("the operands come first");
        let value = match part {
            Expression::Constant(false) => BigUint::ZERO,
            Expression::Constant(true) => all.clone(),
            Expression::Input(name) => {
                let Some(place) = inputs.iter().position(|input| input == name) else {
                    if !unknown.contains(&name.as_str()) {
                        unknown.push(name.as_str());
                    }
                    values.push(BigUint::ZERO);
                    continue;
                };
                let mut value = BigUint::ZERO;
                for entry in (0..entries).filter(|entry| entry >> place & 1 == 1) {
                    value.set_bit(entry, true);
                }
                value
            }
            Expression::Not(_) => operand() ^ &all,
            Expression::And(..) => operand() & operand(),
            Expression::Xor(..) => operand() ^ operand(),
            Expression::Or(..) => operand() | operand(),
        };
        values.push(value);
    }
    if !unknown.is_empty() {
        return Err(unknown);
    }
    Ok(values.pop().expect("a function has at least one part"))
}
