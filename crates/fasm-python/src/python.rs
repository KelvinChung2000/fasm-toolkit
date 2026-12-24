//! Conversions that every part of the module shares.

use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyString, PyTuple};

pub fn unexpected(source: &Bound<'_, PyAny>, wanted: &str) -> PyErr {
    PyTypeError::new_err(format!("{source:?} is not {wanted}"))
}

/// The attribute of a Python object, as the type that its place needs.
macro_rules! field {
    ($source:expr, $name:literal) => {
        $crate::python::read_field($source, pyo3::intern!($source.py(), $name))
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
