use crate::fault::{Faults, Sources, settled};
use crate::{DesignError, Device, Renamed, evaluate, flat_program};
use fasm::{Design, LoadError, Source, Version, load_source};
use std::path::Path;
use thiserror::Error;

/// Why [`load_design`] gives no design.
#[derive(Debug, Error)]
pub enum ReadError {
    #[error(transparent)]
    Load(#[from] LoadError),
    #[error(transparent)]
    Design(#[from] DesignError),
}

/// The flat design in the file at `path`, which is FASM or FASM++. A program of version 2 is
/// evaluated on `device`. Its gaps stay open.
pub fn load_design(path: &Path, device: &Device) -> Result<Design, ReadError> {
    match load_source(path)? {
        Source::Design(design) => Ok(design),
        Source::Program(program) => Ok(evaluate(&program, device)?),
    }
}

/// The text of a flat design.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenDesign {
    pub text: String,
    /// The cells and the nets that have another name in the text.
    pub renamed: Vec<Renamed>,
}

/// Writes `design` in the language of its version. Version 2 has no place for comments, so its
/// text is without them. [`load_design`] reads the same design from the text.
///
/// Fails for a part that the version does not have.
pub fn write_design(design: &Design, device: &Device) -> Result<WrittenDesign, DesignError> {
    if design.version() == Version::V1 {
        let mut faults = Faults::new(Sources::of(design));
        faults.report_newer_parts(design);
        settled(faults.found)?;
        return Ok(WrittenDesign {
            text: design.to_string(),
            renamed: Vec::new(),
        });
    }
    let flat = flat_program(design, device)?;
    Ok(WrittenDesign {
        text: flat.program.to_string(),
        renamed: flat.renamed,
    })
}
