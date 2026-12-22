use crate::FasmValidationError;
use fasm::{Address, Annotation, Line, SetFeature, Value, ValueFormat};
use num_bigint::BigUint;
use pyo3::exceptions::PyTypeError;
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::PyTuple;

/// The Python line classes, which are tuples, and the members of `ValueFormat`.
pub struct LineTypes<'py> {
    new_tuple: Bound<'py, PyAny>,
    line: Bound<'py, PyAny>,
    feature: Bound<'py, PyAny>,
    annotation: Bound<'py, PyAny>,
    formats: [(ValueFormat, Bound<'py, PyAny>); 5],
}

struct LoadedTypes {
    new_tuple: Py<PyAny>,
    line: Py<PyAny>,
    feature: Py<PyAny>,
    annotation: Py<PyAny>,
    formats: [(ValueFormat, Py<PyAny>); 5],
}

impl LoadedTypes {
    fn load(py: Python<'_>) -> PyResult<Self> {
        let model = py.import("fasm_toolkit.model")?;
        let format = model.getattr("ValueFormat")?;
        let member = |name| PyResult::Ok(format.getattr(name)?.unbind());
        Ok(Self {
            new_tuple: py.get_type::<PyTuple>().getattr("__new__")?.unbind(),
            line: model.getattr("FasmLine")?.unbind(),
            feature: model.getattr("FasmFeature")?.unbind(),
            annotation: model.getattr("Annotation")?.unbind(),
            formats: [
                (ValueFormat::Plain, member("PLAIN")?),
                (ValueFormat::Decimal, member("VERILOG_DECIMAL")?),
                (ValueFormat::Hex, member("VERILOG_HEX")?),
                (ValueFormat::Binary, member("VERILOG_BINARY")?),
                (ValueFormat::Octal, member("VERILOG_OCTAL")?),
            ],
        })
    }
}

impl<'py> LineTypes<'py> {
    /// Looks the classes up once per process, because callers convert one line per call.
    pub fn load(py: Python<'py>) -> PyResult<Self> {
        static LOADED: PyOnceLock<LoadedTypes> = PyOnceLock::new();
        let loaded = LOADED.get_or_try_init(py, || LoadedTypes::load(py))?;
        Ok(Self {
            new_tuple: loaded.new_tuple.bind(py).clone(),
            line: loaded.line.bind(py).clone(),
            feature: loaded.feature.bind(py).clone(),
            annotation: loaded.annotation.bind(py).clone(),
            formats: loaded
                .formats
                .each_ref()
                .map(|(format, member)| (*format, member.bind(py).clone())),
        })
    }

    pub fn read_format(&self, member: &Bound<'py, PyAny>) -> PyResult<ValueFormat> {
        self.formats
            .iter()
            .find(|(_, known)| known.is(member))
            .map(|(format, _)| *format)
            .ok_or_else(|| PyTypeError::new_err(format!("{member} is not a ValueFormat")))
    }

    pub fn format_member(&self, format: ValueFormat) -> &Bound<'py, PyAny> {
        self.formats
            .iter()
            .find_map(|(known, member)| (*known == format).then_some(member))
            .expect("every format has a member")
    }

    pub fn set_feature(&self, set_feature: &SetFeature) -> PyResult<Bound<'py, PyAny>> {
        let address = set_feature.address();
        let value = set_feature.value();
        let fields = (
            set_feature.feature(),
            address.map(Address::low),
            address.and_then(Address::high),
            value.map_or_else(|| BigUint::from(1u8), |value| value.bits.clone()),
            value.map(|value| self.format_member(value.format)),
        );
        self.new_tuple.call1((&self.feature, fields))
    }

    fn annotation(&self, annotation: &Annotation) -> PyResult<Bound<'py, PyAny>> {
        let fields = (annotation.name(), annotation.escaped());
        self.new_tuple.call1((&self.annotation, fields))
    }

    pub fn annotations(&self, annotations: &[Annotation]) -> PyResult<Bound<'py, PyTuple>> {
        let annotations: Vec<_> = annotations
            .iter()
            .map(|annotation| self.annotation(annotation))
            .collect::<PyResult<_>>()?;
        PyTuple::new(self.line.py(), annotations)
    }

    pub fn line(&self, line: &Line) -> PyResult<Bound<'py, PyAny>> {
        let set_feature = line
            .set_feature
            .as_ref()
            .map(|set_feature| self.set_feature(set_feature))
            .transpose()?;
        let annotations = (!line.annotations.is_empty())
            .then(|| self.annotations(&line.annotations))
            .transpose()?;
        let fields = (set_feature, annotations, line.comment.as_deref());
        self.new_tuple.call1((&self.line, fields))
    }
}

/// A Python feature whose address and value are valid, but whose format may be absent.
pub struct FeatureParts {
    set_feature: SetFeature,
    has_format: bool,
}

impl FeatureParts {
    /// The feature to write. Fails if a value other than one has no format.
    pub fn written(self, source: &Bound<'_, PyAny>) -> PyResult<SetFeature> {
        if self.has_format {
            return Ok(self.set_feature);
        }
        if let Some(Value { bits, .. }) = self.set_feature.value()
            && *bits != BigUint::from(1u8)
        {
            return Err(FasmValidationError::new_err(format!(
                "value {bits} needs a value_format: {source}"
            )));
        }
        Ok(SetFeature::enabled(
            self.set_feature.feature(),
            self.set_feature.address(),
        ))
    }

    /// The feature for uses that do not write its value.
    pub fn any_format(self) -> SetFeature {
        self.set_feature
    }
}

fn read_parts<'py>(
    types: &LineTypes<'py>,
    source: &Bound<'py, PyAny>,
) -> PyResult<Option<FeatureParts>> {
    type Parts<'py> = (
        String,
        Option<u32>,
        Option<u32>,
        BigUint,
        Option<Bound<'py, PyAny>>,
    );
    let (feature, start, end, bits, format): Parts<'py> = source.extract()?;
    let address = match (start, end) {
        (None, None) => None,
        (None, Some(_)) => return Ok(None),
        (Some(low), None) => Some(Address::bit(low)),
        (Some(low), Some(high)) => match Address::range(high, low) {
            Ok(address) => Some(address),
            Err(_) => return Ok(None),
        },
    };
    let has_format = format.is_some();
    let format = format
        .map(|member| types.read_format(&member))
        .transpose()?
        .unwrap_or(ValueFormat::Plain);
    Ok(
        SetFeature::assigned(feature, address, Value { bits, format })
            .ok()
            .map(|set_feature| FeatureParts {
                set_feature,
                has_format,
            }),
    )
}

/// Reads a `FasmFeature`. Its own `checked_width` reports a malformed one.
pub fn read_feature<'py>(
    types: &LineTypes<'py>,
    source: &Bound<'py, PyAny>,
) -> PyResult<FeatureParts> {
    let read = read_parts(types, source);
    if let Ok(Some(parts)) = read {
        return Ok(parts);
    }
    source.call_method0(intern!(source.py(), "checked_width"))?;
    Err(read.err().unwrap_or_else(|| {
        FasmValidationError::new_err(format!("cannot write the feature {source}"))
    }))
}

/// Reads an `Annotation`. Fails if its value has a character that needs an escape.
pub fn read_annotation((name, escaped): (String, String)) -> PyResult<Annotation> {
    Annotation::from_escaped(name, escaped)
        .map_err(|error| FasmValidationError::new_err(error.to_string()))
}

pub fn read_annotations(annotations: Vec<(String, String)>) -> PyResult<Vec<Annotation>> {
    annotations.into_iter().map(read_annotation).collect()
}

/// Reads a `FasmLine` to write it.
pub fn read_line<'py>(types: &LineTypes<'py>, source: &Bound<'py, PyAny>) -> PyResult<Line> {
    type Parts<'py> = (
        Option<Bound<'py, PyAny>>,
        Option<Vec<(String, String)>>,
        Option<String>,
    );
    let (set_feature, annotations, comment): Parts<'py> = source.extract()?;
    let set_feature = set_feature
        .map(|set_feature| read_feature(types, &set_feature)?.written(&set_feature))
        .transpose()?;
    Ok(Line {
        set_feature,
        annotations: read_annotations(annotations.unwrap_or_default())?,
        comment,
    })
}
