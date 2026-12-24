use crate::{DesignError, Renamed, evaluate, flat_program};
use fasmpp::{Design, Item, LoadError, Source, load_source};
use himbaechel_device::Device;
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

/// The flat design in the file at `path`, which is FASM or FASM++. A program is evaluated on
/// `device`. Its gaps stay open.
pub fn load_design(path: &Path, device: &Device) -> Result<Design, ReadError> {
    match load_source(path)? {
        Source::Fasm(design) => Ok(design),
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

/// Writes `design`, which is FASM if it has only lines and no header. FASM++ has no place for
/// comments, so its text is without them. [`load_design`] reads the same design from the text.
///
/// Fails for a name that `device` lacks.
pub fn write_design(design: &Design, device: &Device) -> Result<WrittenDesign, DesignError> {
    let lines = design.items.iter().map(|item| match item {
        Item::Line(statement) => Some(format!("{}\n", statement.line)),
        Item::Instance(_) | Item::Net(_) | Item::Prohibit(_) => None,
    });
    if design.header.is_none()
        && let Some(text) = lines.collect()
    {
        return Ok(WrittenDesign {
            text,
            renamed: Vec::new(),
        });
    }
    let flat = flat_program(design, device)?;
    Ok(WrittenDesign {
        text: flat.program.to_string(),
        renamed: flat.renamed,
    })
}
