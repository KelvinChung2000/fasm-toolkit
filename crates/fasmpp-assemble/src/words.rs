use fasm::{Address, SetFeature, Value, ValueFormat};
use fasmpp::{Expression, Span};
use fasmpp_elaborate::fault::Sources;
use fasmpp_elaborate::{Fault, TableEntry};
use himbaechel_chipdb::fasm_section::LutOutput;
use himbaechel_device::{Device, FeatureBits, FeatureId};
use num_bigint::BigUint;
use rustc_hash::FxHashMap;
use std::fmt::{self, Display, Formatter};

fn ones(width: u64) -> BigUint {
    (BigUint::from(1u8) << width) - 1u8
}

/// The entries of a table over `inputs` inputs where the one at `place` is high.
fn high_entries(place: usize, inputs: usize) -> BigUint {
    let mut entries = BigUint::ZERO;
    for entry in (0..1u64 << inputs).filter(|entry| entry >> place & 1 == 1) {
        entries.set_bit(entry, true);
    }
    entries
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
            Self::Setting(name) => f.write_str(name),
            Self::Equation { lut, output } => write!(f, "{lut}.{}", output.name),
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

/// The line that switches the feature `name` on.
pub(crate) fn enabled(name: String) -> SetFeature {
    SetFeature::enabled(name, None)
}

/// The bits that `feature` sets.
pub(crate) fn feature_bits(feature: &SetFeature) -> FeatureBits<'_> {
    FeatureBits {
        name: feature.feature(),
        low: feature.address().map_or(0, Address::low),
        width: feature.width(),
    }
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

    /// The inputs that must be high if this equation leaves the entries of `other` to it, or
    /// `None` if both hold as written. This one can if it does not depend on the inputs that
    /// only it has, and `other` has the entries where they are low.
    pub(crate) fn inputs_above(&self, other: &Claim<'a>) -> Option<Vec<&'a str>> {
        let (
            Giver::Equation { lut, output },
            Giver::Equation {
                lut: other_lut,
                output: smaller,
            },
        ) = (&self.giver, &other.giver)
        else {
            return None;
        };
        if lut != other_lut
            || self.given == other.given
            || &self.given & &other.given != other.given
        {
            return None;
        }
        let inputs = output.inputs.iter().enumerate();
        inputs
            .filter(|(_, input)| !smaller.inputs.contains(input))
            .map(|(place, input)| {
                let high = high_entries(place, output.inputs.len()) << output.first_bit;
                let changes = (&self.value ^ (&self.value >> (1u64 << place))) & &self.given;
                let is_free = &changes & &high == changes && &high & &other.given == BigUint::ZERO;
                is_free.then_some(input.as_str())
            })
            .collect()
    }

    /// The lowest bit that both give and that is not the same.
    pub(crate) fn first_difference(&self, other: &Claim<'_>) -> Option<u64> {
        ((&self.value ^ &other.value) & &self.given & &other.given).trailing_zeros()
    }

    /// Gives nothing for the bits of `entries` any more.
    pub(crate) fn leave(&mut self, entries: &BigUint) {
        self.given ^= &self.given & entries;
        self.value &= &self.given;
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
            if let Some(bit) = claim.first_difference(other) {
                return Err(Fault::WordConflict {
                    statement: claim.giver.to_string(),
                    other: other.giver.to_string(),
                    other_place: self.sources.place(other.span),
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
    let all = ones(1 << inputs.len());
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
                high_entries(place, inputs.len())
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
