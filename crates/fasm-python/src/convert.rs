use crate::FasmValidationError;
use fasm::{Address, Annotation, Line, SetFeature, Value, ValueFormat};
use num_bigint::BigUint;
use pyo3::exceptions::PyTypeError;
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyString, PyTuple};

pub fn unexpected(source: &Bound<'_, PyAny>, wanted: &str) -> PyErr {
    PyTypeError::new_err(format!("{source:?} is not {wanted}"))
}

/// The attribute of a Python object, as the type that its place needs.
macro_rules! field {
    ($source:expr, $name:literal) => {
        $crate::convert::read_field($source, pyo3::intern!($source.py(), $name))
    };
}
pub(crate) use field;

pub fn read_field<'py, T: FromPyObjectOwned<'py>>(
    source: &Bound<'py, PyAny>,
    name: &Bound<'py, PyString>,
) -> PyResult<T> {
    source.getattr(name)?.extract().map_err(Into::into)
}

pub fn read_all<'py, T>(
    items: &Bound<'py, PyAny>,
    read: impl Fn(&Bound<'py, PyAny>) -> PyResult<T>,
) -> PyResult<Vec<T>> {
    items.try_iter()?.map(|item| read(&item?)).collect()
}

pub fn tuple<'py, T>(
    py: Python<'py>,
    items: impl IntoIterator<Item = T>,
    convert: impl FnMut(T) -> PyResult<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyTuple>> {
    let items: Vec<_> = items.into_iter().map(convert).collect::<PyResult<_>>()?;
    PyTuple::new(py, items)
}

/// The members of a Python enum, each with the Rust value for it.
pub struct Members<T>(Vec<(T, Py<PyAny>)>);

impl<T: Copy + PartialEq> Members<T> {
    pub fn load<'py, const N: usize>(
        class: &Bound<'py, PyAny>,
        names: [(T, &Bound<'py, PyString>); N],
    ) -> PyResult<Self> {
        let members = (names.into_iter())
            .map(|(value, name)| Ok((value, class.getattr(name)?.unbind())))
            .collect::<PyResult<_>>()?;
        Ok(Self(members))
    }

    pub fn member<'py>(&self, py: Python<'py>, value: T) -> &Bound<'py, PyAny> {
        let (_, member) = (self.0.iter())
            .find(|(known, _)| *known == value)
            .expect("every value has a member");
        member.bind(py)
    }

    pub fn find(&self, source: &Bound<'_, PyAny>) -> Option<T> {
        (self.0.iter()).find_map(|(value, member)| member.is(source).then_some(*value))
    }

    pub fn read(&self, source: &Bound<'_, PyAny>, wanted: &str) -> PyResult<T> {
        self.find(source).ok_or_else(|| unexpected(source, wanted))
    }
}

/// The Python line classes, which are tuples, and the members of `ValueFormat`.
pub struct LineTypes {
    new_tuple: Py<PyAny>,
    line: Py<PyAny>,
    feature: Py<PyAny>,
    annotation: Py<PyAny>,
    pub formats: Members<ValueFormat>,
}

impl LineTypes {
    /// Looks the classes up once per process, because callers convert one line per call.
    pub fn load(py: Python<'_>) -> PyResult<&'static Self> {
        static LOADED: PyOnceLock<LineTypes> = PyOnceLock::new();
        LOADED.get_or_try_init(py, || {
            let model = py.import("fasm_toolkit.model")?;
            Ok(Self {
                new_tuple: py.get_type::<PyTuple>().getattr("__new__")?.unbind(),
                line: model.getattr("FasmLine")?.unbind(),
                feature: model.getattr("FasmFeature")?.unbind(),
                annotation: model.getattr("Annotation")?.unbind(),
                formats: Members::load(
                    &model.getattr("ValueFormat")?,
                    [
                        (ValueFormat::Plain, intern!(py, "PLAIN")),
                        (ValueFormat::Decimal, intern!(py, "VERILOG_DECIMAL")),
                        (ValueFormat::Hex, intern!(py, "VERILOG_HEX")),
                        (ValueFormat::Binary, intern!(py, "VERILOG_BINARY")),
                        (ValueFormat::Octal, intern!(py, "VERILOG_OCTAL")),
                    ],
                )?,
            })
        })
    }

    pub fn read_format(&self, member: &Bound<'_, PyAny>) -> PyResult<ValueFormat> {
        (self.formats.find(member))
            .ok_or_else(|| PyTypeError::new_err(format!("{member} is not a ValueFormat")))
    }

    pub fn set_feature<'py>(
        &self,
        py: Python<'py>,
        set_feature: &SetFeature,
    ) -> PyResult<Bound<'py, PyAny>> {
        let address = set_feature.address();
        let value = set_feature.value();
        let fields = (
            set_feature.feature(),
            address.map(Address::low),
            address.and_then(Address::high),
            value.map_or_else(|| BigUint::from(1u8), |value| value.bits.clone()),
            value.map(|value| self.formats.member(py, value.format)),
        );
        self.new_tuple.bind(py).call1((&self.feature, fields))
    }

    pub fn annotations<'py>(
        &self,
        py: Python<'py>,
        annotations: &[Annotation],
    ) -> PyResult<Bound<'py, PyTuple>> {
        tuple(py, annotations, |annotation| {
            let fields = (annotation.name(), annotation.escaped());
            self.new_tuple.bind(py).call1((&self.annotation, fields))
        })
    }

    pub fn line<'py>(&self, py: Python<'py>, line: &Line) -> PyResult<Bound<'py, PyAny>> {
        let set_feature = (line.set_feature.as_ref())
            .map(|set_feature| self.set_feature(py, set_feature))
            .transpose()?;
        let annotations = (!line.annotations.is_empty())
            .then(|| self.annotations(py, &line.annotations))
            .transpose()?;
        let fields = (set_feature, annotations, line.comment.as_deref());
        self.new_tuple.bind(py).call1((&self.line, fields))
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
    types: &LineTypes,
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
pub fn read_feature(types: &LineTypes, source: &Bound<'_, PyAny>) -> PyResult<FeatureParts> {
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
pub fn read_line<'py>(types: &LineTypes, source: &Bound<'py, PyAny>) -> PyResult<Line> {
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
