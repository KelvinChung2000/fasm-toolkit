use super::{source_first, two_tile};
use fasm::Design;
use fasm_device::Device;
use himbaechel_chipdb::chipdb::FormatVersion;

/// The names that differ between the two fabrics. A text calls them `PART`, `TILE`,
/// `MIX_SITE`, `PAD_SITE`, `MIX_NAME` and `KIND`, and the feature of a PIP `source>destination`.
pub struct Names {
    file: fn(FormatVersion) -> Vec<u8>,
    words: [(&'static str, &'static str); 6],
    source_first: bool,
}

pub const TWO_TILE: Names = Names {
    file: two_tile::file,
    words: [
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
    words: [
        ("PART", "part-b"),
        ("TILE", "X0Y0"),
        ("MIX_SITE", "X0Y0.M"),
        ("PAD_SITE", "X0Y0.P"),
        ("MIX_NAME", "M"),
        ("KIND", "LOGIC"),
    ],
    source_first: true,
};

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
        let text = format!("fasmpp 2\ndesign \"d\" part \"PART\"\n{statements}");
        fasm::parse_design(&self.fill(&text)).unwrap()
    }
}

pub fn mix(statements: &str) -> String {
    format!("inst \"mix\" MIX at MIX_SITE {{\n{statements}\n}}\n")
}

pub fn net(statements: &str) -> String {
    format!(
        "inst \"pad\" PAD at PAD_SITE {{\n}}\n\
         net \"n\" {{\n{statements}\n}}\n"
    )
}
