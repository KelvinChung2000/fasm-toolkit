use super::{source_first, two_tile};
use fasm::Design;
use fasm_device::{DesignError, Device};
use himbaechel_chipdb::chipdb::FormatVersion;
use std::fs;
use std::path::{Path, PathBuf};

/// The names that differ between the two fabrics. A text calls them `PART`, `TILE`,
/// `MIX_SITE`, `PAD_SITE`, `MIX_NAME` and `KIND`, and the feature of a PIP `source>destination`.
/// In a grid, the inner tiles are `TILE1` to `TILE4` with the sites `MIX1` and `PAD1` to `MIX4`
/// and `PAD4`. The first tile has the site `MIX0`, and the last tile is `LAST` with `LAST_SITE`
/// in the place of `MIX`. `AHEAD` is the direction from `MIX1` to `MIX2`, `BEHIND` is the other
/// way, and `ASIDE` leads out of the grid.
pub struct Names {
    file: fn(FormatVersion) -> Vec<u8>,
    words: &'static [(&'static str, &'static str)],
    source_first: bool,
}

pub const TWO_TILE: Names = Names {
    file: two_tile::file,
    words: &[
        ("PART", "part-1"),
        ("TILE", "INT_X0Y0"),
        ("MIX_SITE", "MIX_X0Y0"),
        ("PAD_SITE", "PAD_X0Y0"),
        ("MIX_NAME", "MIX_Y0"),
        ("KIND", "INT"),
    ],
    source_first: false,
};

pub const SOURCE_FIRST: Names = Names {
    file: source_first::file_with_pads,
    words: &[
        ("PART", "part-b"),
        ("TILE", "X0Y0"),
        ("MIX_SITE", "X0Y0.M"),
        ("PAD_SITE", "X0Y0.P"),
        ("MIX_NAME", "M"),
        ("KIND", "LOGIC"),
    ],
    source_first: true,
};

pub const COLUMN: Names = Names {
    file: two_tile::grid,
    words: &[
        ("PART", "part-1"),
        ("TILE", "INT_X0Y"),
        ("MIX0", "MIX_X0Y0"),
        ("MIX1", "MIX_X0Y1"),
        ("MIX2", "MIX_X0Y2"),
        ("MIX3", "MIX_X0Y3"),
        ("MIX4", "MIX_X0Y4"),
        ("PAD1", "PAD_X0Y1"),
        ("PAD2", "PAD_X0Y2"),
        ("PAD3", "PAD_X0Y3"),
        ("PAD4", "PAD_X0Y4"),
        ("MIX_NAME", "MIX_Y0"),
        ("LAST_SITE", "KNOB_X4Y5"),
        ("LAST", "ODD_X0Y5"),
        ("GRID", "1 by 6"),
        ("PLACE_7", "column 0, row 6"),
        ("AHEAD", "down"),
        ("BEHIND", "up"),
        ("ASIDE", "right"),
    ],
    source_first: false,
};

pub const ROW: Names = Names {
    file: source_first::grid,
    words: &[
        ("PART", "part-b"),
        ("TILE1", "X1Y0"),
        ("TILE2", "X2Y0"),
        ("TILE3", "X3Y0"),
        ("TILE4", "X4Y0"),
        ("MIX0", "X0Y0.M"),
        ("MIX1", "X1Y0.M"),
        ("MIX2", "X2Y0.M"),
        ("MIX3", "X3Y0.M"),
        ("MIX4", "X4Y0.M"),
        ("PAD1", "X1Y0.P"),
        ("PAD2", "X2Y0.P"),
        ("PAD3", "X3Y0.P"),
        ("PAD4", "X4Y0.P"),
        ("MIX_NAME", "M"),
        ("LAST_SITE", "X5Y0.K2"),
        ("LAST", "X5Y0"),
        ("GRID", "6 by 1"),
        ("PLACE_7", "column 6, row 0"),
        ("AHEAD", "right"),
        ("BEHIND", "left"),
        ("ASIDE", "down"),
    ],
    source_first: true,
};

/// A cell that is written in the first inner tile. `co` is on one node with `ci` of a copy in
/// the next tile, and `en` is an input that the first inner tile can drive.
pub const CELL: &str = "\
macro cell<mix> {
  inst mix = MIX(MIX1) {
    CLOCK: RISING
  }
  inst pad = PAD(PAD1) {
  }
  port ci = mix.I0 {
  }
  port en = mix.I1 {
  }
  port co = TILE1/MEET {
    pad.Z -> TILE1/TWIN0 -> MEET
  }
}
";

/// A macro `m` with `parts`, anchored at a `MIX` in the first inner tile.
pub fn anchored(parts: &str) -> String {
    format!("macro m<a> {{\ninst a = MIX(MIX1) {{\n}}\n{parts}\n}}\n")
}

pub fn codes(error: &DesignError) -> Vec<&'static str> {
    let codes = error.diagnostics.iter().map(|found| found.fault.code());
    codes.collect()
}

impl Names {
    pub fn device(&self) -> Device {
        Device::from_bytes(&(self.file)(FormatVersion::V6)).unwrap()
    }

    pub fn fill(&self, text: &str) -> String {
        let text = (self.words.iter()).fold(text.to_owned(), |text, (word, name)| {
            text.replace(word, name)
        });
        ["TWIN0>MEET", "TWIN1>MEET", "TWIN0>TAP"]
            .iter()
            .fold(text, |text, pip| {
                let (source, destination) = pip.split_once('>').unwrap();
                let name = match self.source_first {
                    true => format!("{source}.{destination}"),
                    false => format!("{destination}.{source}"),
                };
                text.replace(pip, &name)
            })
    }

    pub fn design(&self, statements: &str) -> Design {
        let text = format!("fasmpp 2\ndesign d for \"PART\"\n{statements}");
        fasm::parse_design(&self.fill(&text)).unwrap()
    }

    /// Writes a design with these statements for each name of a file. Returns the path of the
    /// first one.
    pub fn write_files(&self, folder: &Path, files: &[(&str, &str)]) -> PathBuf {
        for (name, statements) in files {
            fs::write(folder.join(name), self.design(statements).to_string()).unwrap();
        }
        folder.join(files[0].0)
    }
}

pub fn mix(statements: &str) -> String {
    format!("inst mix = MIX(MIX_SITE) {{\n{statements}\n}}\n")
}

pub fn net(statements: &str) -> String {
    format!(
        "inst pad = PAD(PAD_SITE) {{\n}}\n\
         net n {{\n{statements}\n}}\n"
    )
}
