use crate::design::Number;
use crate::model::{Address, Annotation, Line, SetFeature, Value, ValueFormat, escaped};
use std::borrow::Borrow;
use std::fmt::{self, Display, Formatter, Write};

impl Display for Address {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self.high() {
            Some(high) => write!(f, "[{high}:{}]", self.low()),
            None => write!(f, "[{}]", self.low()),
        }
    }
}

impl Value {
    /// The value as text that declares `width` bits, such as `8'h2A`.
    pub fn sized(&self, width: u64) -> impl Display {
        self.literal(Some(width))
    }

    /// The value as text, such as `'h2A` without a `width`. Plain text never has one.
    fn literal(&self, width: Option<u64>) -> impl Display {
        fmt::from_fn(move |f| {
            if let (Some(width), true) = (width, self.format != ValueFormat::Plain) {
                write!(f, "{width}")?;
            }
            match self.format {
                ValueFormat::Plain => write!(f, "{}", self.bits),
                ValueFormat::Decimal => write!(f, "'d{}", self.bits),
                ValueFormat::Hex => write!(f, "'h{:X}", self.bits),
                ValueFormat::Binary => write!(f, "'b{:b}", self.bits),
                ValueFormat::Octal => write!(f, "'o{:o}", self.bits),
            }
        })
    }
}

impl Display for Number {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        self.value().literal(self.width()).fmt(f)
    }
}

impl Display for SetFeature {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.feature())?;
        if let Some(address) = self.address() {
            write!(f, "{address}")?;
        }
        if let Some(value) = self.value() {
            write!(f, " = {}", value.sized(self.width()))?;
        }
        Ok(())
    }
}

pub(crate) struct Quoted<'a>(pub(crate) &'a str);

impl Display for Quoted<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "\"{}\"", escaped(self.0))
    }
}

impl Display for Annotation {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{} = \"{}\"", self.name(), self.escaped())
    }
}

/// Writes the annotations and the comment of a line, with `gap` before the first of them.
pub(crate) fn write_end(
    f: &mut Formatter<'_>,
    mut gap: &str,
    annotations: &[Annotation],
    comment: &Option<String>,
) -> fmt::Result {
    if let Some((first, rest)) = annotations.split_first() {
        write!(f, "{gap}{{ {first}")?;
        for annotation in rest {
            write!(f, ", {annotation}")?;
        }
        f.write_str(" }")?;
        gap = " ";
    }
    if let Some(comment) = comment {
        write!(f, "{gap}#{comment}")?;
    }
    Ok(())
}

impl Display for Line {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut gap = "";
        if let Some(set_feature) = &self.set_feature {
            write!(f, "{set_feature}")?;
            gap = " ";
        }
        write_end(f, gap, &self.annotations, &self.comment)
    }
}

/// Writes the lines as FASM text, with one newline for no lines.
pub fn to_text<L: Borrow<Line>>(lines: impl IntoIterator<Item = L>) -> String {
    let mut text = String::new();
    for line in lines {
        writeln!(text, "{}", line.borrow()).expect("a String accepts every write");
    }
    if text.is_empty() {
        text.push('\n');
    }
    text
}

/// Writes one line per set bit, sorted and without duplicates.
pub fn to_canonical_text<L: Borrow<Line>>(lines: impl IntoIterator<Item = L>) -> String {
    let mut features = Vec::new();
    for line in lines {
        if let Some(set_feature) = &line.borrow().set_feature {
            features.extend(set_feature.set_bits().map(|bit| bit.to_string()));
        }
    }
    features.sort_unstable();
    features.dedup();
    features.join("\n") + "\n"
}
