//! Conversions that every part of the module shares.

use pyo3::prelude::*;
use pyo3::types::{PyString, PyTuple};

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
}
