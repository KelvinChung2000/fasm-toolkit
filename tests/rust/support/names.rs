use super::{source_first, two_tile};
use fasmpp_elaborate::DesignError;
use himbaechel_chipdb::chipdb::FormatVersion;
use himbaechel_device::Device;

/// The names that differ between the two fabrics. A text calls them `PART`, `TILE`,
/// `MIX_SITE`, `PAD_SITE`, `MIX_NAME` and `KIND`, and the feature of a PIP `source>destination`.
/// In a grid, the inner tiles are `TILE1` to `TILE4` with the sites `MIX1` and `PAD1` to `MIX4`
/// and `PAD4`. The first tile has the site `MIX0`, and the last tile is `LAST` with `LAST_SITE`
/// in the place of `MIX`. `STRIDE` is the offset from `MIX1` to `MIX2`.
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
        ("FIRST_KNOB", "KNOB_X0Y0"),
        ("NEXT_KNOB", "KNOB_X0Y5"),
        ("STRIDE", "(0, 1)"),
        ("THREE_ON", "(0, 3)"),
        ("FOUR_ON", "(0, 4)"),
        ("CORNER", "column -9 and row -8"),
        ("EDGES", "columns 0 to 0 and rows 0 to 5"),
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
        ("FIRST_KNOB", "X0Y0.K0"),
        ("NEXT_KNOB", "X5Y0.K0"),
        ("STRIDE", "(1, 0)"),
        ("THREE_ON", "(3, 0)"),
        ("FOUR_ON", "(4, 0)"),
        ("CORNER", "column -8 and row -9"),
        ("EDGES", "columns 0 to 5 and rows 0 to 0"),
    ],
    source_first: true,
};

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
}
