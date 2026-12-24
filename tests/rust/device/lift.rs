use fasmpp_assemble::{LiftError, LiftWarning, compile, lift};
use fasmpp_elaborate::write_design;
use himbaechel_chipdb::chipdb::FormatVersion;
use himbaechel_chipdb::chipdb::fabric::{Fabric, FabricPip, FabricTileType, FabricWire};
use himbaechel_chipdb::fasm_section::{
    FasmSection, Feature, Pin, PinDirection, Pip, PipKind, Site, Tile, TileType, with_fasm_section,
};
use himbaechel_device::Device;
use rstest::rstest;

use crate::support::devices::device;
use crate::support::names::{Names, SOURCE_FIRST, TWO_TILE};
use crate::support::{source_first, two_tile};

const FASM: &str = "\
# nextpnr-himbaechel
INT_X0Y0.LUT.INIT[0]
INT_X0Y0.SLICEL_X0.AFF.ZINI
# routing for net unrouted
# routing for net q
INT_X0Y0.C.B
INT_X0Y0.B.A
";

const SOURCE_FIRST_FASM: &str = "\
X0Y0.A.FF.ENABLE
X1Y0.A.INIT[15:0] = 16'h8000
# routing for net q
X0Y0.Q.OUT
X1Y0.IN.I0
";

impl Names {
    /// Lifts `fasm`. The text of the result is `expected`, and it has the bits of `fasm`.
    fn assert_lifts(&self, fasm: &str, expected: &str) {
        let device = self.device();
        let lines = fasm::parse(&self.fill(fasm)).unwrap();
        let part = self.fill("PART");
        let lifted = lift(&lines, &device, "d", Some(&part)).unwrap();
        assert_eq!(lifted.warnings, []);
        let text = self.written(&lifted.design);
        assert_eq!(text, self.fill(expected));
        assert_eq!(self.design(&text), lifted.design);
        let compiled = compile(&lifted.design, &device).unwrap();
        assert_eq!(
            fasm::to_canonical_text(&compiled),
            fasm::to_canonical_text(&lines)
        );
    }
}

#[rstest]
#[case::one_net_per_driver(
    "INT_X0Y0.B.A\nINT_X0Y0.CLK_IN.LUT_OUT\n",
    "BUFHCE_X1Y13 {}\nSLICE_X2Y0 {}\nSLICE_X3Y0 {}\n\n`n@SLICE_X2Y0.AQ` = SLICE_X2Y0.AQ -> INT_X0Y0/B\n`n@SLICE_X3Y0.A` = SLICE_X3Y0.A -> BUFHCE_X1Y13.I\n",
    0
)]
#[case::permanent_pip_and_route_through(
    "INT_X0Y0.SPINE.CLK_OUT\nINT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE\nINT_X0Y0.BUFHCE.BUFHCE_X1Y1.ZINV_CE\n",
    "SLICE_X3Y0 {}\n\nn = SLICE_X3Y0.A -> BUFHCE_X1Y13.I -> BUFHCE_X1Y13.O -> INT_X0Y0/SPINE\n",
    0
)]
#[case::default_pip(
    "INT_X0Y0.C.B\n",
    "SLICE_X3Y0 {}\n\nn = 1'b1 -> INT_X0Y0/B -> SLICE_X3Y0.AX\n",
    0
)]
#[case::bits_of_one_feature(
    "INT_X0Y0.B.A\nINT_X0Y0.LUT.INIT[0]\nINT_X0Y0.LUT.INIT[1]\n",
    "SLICE_X2Y0 {}\n\nINT_X0Y0.LUT.INIT[0]\nINT_X0Y0.LUT.INIT[1]\n\nn = SLICE_X2Y0.AQ -> INT_X0Y0/B\n",
    0
)]
#[case::no_driver("INT_X0Y0.LONG1.LONG0\n", "INT_X0Y0.LONG1.LONG0\n", 1)]
#[case::loop_(
    "INT_X0Y0.LONG1.LONG0\nINT_X0Y0.LONG0.LONG1\n",
    "INT_X0Y0.LONG1.LONG0\nINT_X0Y0.LONG0.LONG1\n",
    2
)]
fn routing_group(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] features: &str,
    #[case] statements: &str,
    #[case] undriven_pips: usize,
) {
    let lines = fasm::parse(&format!("# routing for net n\n{features}")).unwrap();
    let lifted = lift(&lines, &device, "d", None).unwrap();
    assert_eq!(TWO_TILE.written(&lifted.design), statements);
    let expected: Vec<LiftWarning> = (undriven_pips > 0)
        .then(|| LiftWarning::NoDriver {
            net: "n".into(),
            pips: undriven_pips,
        })
        .into_iter()
        .collect();
    assert_eq!(lifted.warnings, expected);
}

#[rstest]
#[case::pip("INT_X0Y0.C.B", "INT_X0Y0.B.A")]
#[case::other_feature("INT_X0Y0.LUT.INIT[0]", "INT_X0Y0.C.B\nINT_X0Y0.B.A")]
fn net_comment_can_be_on_the_line_of_a_feature(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] first: &str,
    #[case] others: &str,
) {
    let comment = "# routing for net q";
    let [beside, above] = [
        format!("{first}  {comment}\n{others}\n"),
        format!("{comment}\n{first}\n{others}\n"),
    ]
    .map(|text| {
        let lines = fasm::parse(&text).unwrap();
        lift(&lines, &device, "top", None).unwrap()
    });
    assert_eq!(beside, above);
}

#[rstest]
fn fasm_without_net_comments_is_rejected(device: Device) {
    let lines = fasm::parse("INT_X0Y0.B.A\n").unwrap();
    assert_eq!(
        lift(&lines, &device, "top", None).unwrap_err(),
        LiftError::NoNets
    );
}

#[rstest]
#[case::the_only_part(two_tile::file(FormatVersion::V6), "", None, Ok("part-1"))]
#[case::first_of_two(
    source_first::file(FormatVersion::V6),
    "",
    Some("part-a"),
    Ok("part-a")
)]
#[case::second_of_two(
    source_first::file(FormatVersion::V6),
    "",
    Some("part-b"),
    Ok("part-b")
)]
#[case::not_given(
    source_first::file(FormatVersion::V6),
    "",
    None,
    Err("the device serves part-a, part-b. Pass one of them as the part")
)]
#[case::unknown(
    two_tile::file(FormatVersion::V6),
    "",
    Some("other"),
    Err("the device has no part 'other'. It serves part-1")
)]
#[case::of_the_fasm(
    source_first::file(FormatVersion::V6),
    "{ part = \"part-b\" }\n",
    None,
    Ok("part-b")
)]
#[case::given_and_of_the_fasm(
    two_tile::file(FormatVersion::V6),
    "{ part = \"part-1\" }\n",
    Some("part-1"),
    Ok("part-1")
)]
#[case::other_than_the_fasm(
    source_first::file(FormatVersion::V6),
    "{ part = \"part-b\" }\n",
    Some("part-a"),
    Err("the FASM is for part 'part-b', not 'part-a'. Pass the part of the FASM, or leave it out")
)]
#[case::unknown_in_the_fasm(
    two_tile::file(FormatVersion::V6),
    "{ part = \"other\" }\n",
    None,
    Err("the device has no part 'other'. It serves part-1")
)]
#[case::annotation_of_a_feature(
    two_tile::file(FormatVersion::V6),
    "INT_X0Y0.LUT.INIT[0] { part = \"other\" }\n",
    None,
    Ok("part-1")
)]
fn header_names_a_part_of_the_device(
    #[case] file: Vec<u8>,
    #[case] text: &str,
    #[case] part: Option<&str>,
    #[case] expected: Result<&str, &str>,
) {
    let device = Device::from_bytes(&file).unwrap();
    let lines = fasm::parse(&format!("{text}# routing for net n\n")).unwrap();
    let written = lift(&lines, &device, "top", part)
        .map(|lifted| lifted.design.header.unwrap().part)
        .map_err(|error| error.to_string());
    assert_eq!(written, expected.map(str::to_owned).map_err(str::to_owned));
}

#[rstest]
#[case::two_tile(
    two_tile::file(FormatVersion::V6),
    "part-1",
    FASM,
    r#"design top for "part-1"

SLICE_X2Y0 {
  AFF.ZINI = ON
}
SLICE_X3Y0 {}

INT_X0Y0.LUT.INIT[0]

q = SLICE_X2Y0.AQ -> INT_X0Y0/B -> SLICE_X3Y0.AX
"#
)]
#[case::source_first(
    source_first::file(FormatVersion::V6),
    "part-a",
    SOURCE_FIRST_FASM,
    r#"design top for "part-a"

X0Y0.`A.FF` {
  ENABLE = ON
}
X1Y0.A {
  INIT = 16'h8000
}

q = X0Y0.`A.FF`.Q -> X0Y0/OUT -> X1Y0/I0 -> X1Y0.A.I0
"#
)]
fn nextpnr_fasm_becomes_cells_and_paths(
    #[case] file: Vec<u8>,
    #[case] part: &str,
    #[case] fasm: &str,
    #[case] text: &str,
) {
    let device = Device::from_bytes(&file).unwrap();
    let lifted = lift(&fasm::parse(fasm).unwrap(), &device, "top", Some(part)).unwrap();
    assert_eq!(write_design(&lifted.design, &device).unwrap().text, text);
    assert_eq!(lifted.warnings, []);
}

#[rstest]
#[case::two_tile(two_tile::file(FormatVersion::V6), "INT_X0Y0", "part-1")]
#[case::source_first(source_first::file_with_pads(FormatVersion::V6), "X0Y0", "part-a")]
fn design_with_a_fault_is_an_error(#[case] file: Vec<u8>, #[case] tile: &str, #[case] part: &str) {
    let device = Device::from_bytes(&file).unwrap();
    let fasm = format!("{tile}.CLOCK.RISING\n{tile}.CLOCK.FALLING\n# routing for net n\n");
    let error = lift(&fasm::parse(&fasm).unwrap(), &device, "top", Some(part)).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!(
            "the lifted design does not compile. Correct these faults in the FASM, or pass the \
             chip database that it was written for.\n\
             feature {tile}.CLOCK.FALLING and {tile}.CLOCK.RISING disagree on bit 53 of tile \
             {tile}. Remove one of them"
        )
    );
}

#[rstest]
#[case::path_ends_at_the_pin(
    "TILE.TWIN0>MEET",
    "PAD_SITE {}\n\nn = PAD_SITE.Z -> TILE/TWIN0 -> MEET -> PAD_SITE.D\n"
)]
#[case::pip_from_another_wire_of_the_node_names_its_source(
    "TILE.TWIN1>MEET",
    "PAD_SITE {}\n\nn = PAD_SITE.Z -> TILE/TWIN0 -> TWIN1 -> MEET -> PAD_SITE.D\n"
)]
#[case::branch_starts_at_the_wire_where_it_leaves(
    "TILE.TWIN0>TAP\nTILE.TWIN0>MEET",
    "MIX_SITE {}\nPAD_SITE {}\n\nn = [PAD_SITE.Z -> TILE/TAP -> MIX_SITE.I, TILE/TWIN0 -> MEET -> PAD_SITE.D]\n"
)]
fn pips_of_a_net_become_paths(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] features: &str,
    #[case] text: &str,
) {
    fabric.assert_lifts(&format!("# routing for net n\n{features}\n"), text);
}

#[rstest]
#[case::tie_off(
    "INT_X0Y0.C.B\nINT_X0Y0.B.GND",
    "SLICE_X3Y0 {}\n\nn = 1'b0 -> INT_X0Y0/B -> SLICE_X3Y0.AX\n"
)]
#[case::pip_from_another_wire_of_a_tie_off(
    "INT_X0Y0.STRAP_OUT.STRAP\nINT_X0Y0.B.GND",
    "n = [1'b0 -> INT_X0Y0/B, 1'b0 -> INT_X0Y0/GND -> STRAP_OUT]\n"
)]
fn net_of_a_constant_becomes_paths(#[case] features: &str, #[case] text: &str) {
    TWO_TILE.assert_lifts(&format!("# routing for net n\n{features}\n"), text);
}

#[rstest]
fn node_in_two_tiles_has_a_name_in_each() {
    SOURCE_FIRST.assert_lifts(
        "# routing for net n\nX0Y0.Q.OUT\nX1Y0.IN.I0\nX1Y0.IN.I3\n",
        "X0Y0.`A.FF` {}\nX1Y0.A {}\n\nn = [X0Y0.`A.FF`.Q -> X0Y0/OUT -> X1Y0/I0 -> X1Y0.A.I0, X1Y0/IN -> I3 -> X1Y0.A.I3]\n",
    );
}

/// `BUF` drives `OUT`, and the only PIP goes from `OUT` to `MID`. The pins of `TWO` are on a
/// wire that no PIP has and that FASM++ cannot name. It is on the node of `on`.
fn device_with_an_unwritable_wire(on: usize) -> Device {
    let wire = |wire| FabricWire { tile: 0, wire };
    let fabric = Fabric {
        known_ids: vec![],
        tile_types: vec![FabricTileType {
            name: "TILE".to_owned(),
            wires: ["OUT", "MID", "$IN"].map(str::to_owned).into(),
            pips: vec![FabricPip {
                source: 0,
                destination: 1,
            }],
            bels: vec![],
        }],
        grid: vec![vec![0]],
        nodes: vec![vec![wire(on), wire(2)]],
    };
    let site = |site_type: &str, pins: &[(&str, u32, PinDirection)]| Site {
        site_type: site_type.to_owned(),
        prefix: None,
        pins: (pins.iter())
            .map(|&(name, wire, direction)| Pin {
                name: name.to_owned(),
                wire,
                direction,
                constant: None,
            })
            .collect(),
        luts: vec![],
        settings: vec![],
    };
    let section = FasmSection {
        known_ids: vec![],
        parts: vec!["PART".to_owned()],
        tiles: vec![Tile {
            name: "X0Y0".to_owned(),
            tile_type: 0,
            sites: ["BUF_0", "TWO_0"].map(str::to_owned).into(),
        }],
        tile_types: vec![TileType {
            chip_type: 0,
            pips: vec![Some(Pip {
                kind: PipKind::Always,
                elsewhere: false,
                through: None,
                feature: Some(0),
                needs: vec![],
            })],
            sites: vec![
                site("BUF", &[("Z", 0, PinDirection::Output)]),
                site(
                    "TWO",
                    &[("A", 2, PinDirection::Input), ("B", 2, PinDirection::Input)],
                ),
            ],
            features: vec![Feature {
                name: "OUT.MID".to_owned(),
                width: 1,
                bits: vec![],
            }],
        }],
    };
    let file = with_fasm_section(&fabric.to_bytes(FormatVersion::V6), &section).expect("fits");
    Device::from_bytes(&file).expect("the names of the PIP are good")
}

#[rstest]
#[case::on_the_node_of_the_driver(0, "BUF_0.Z -> TWO_0.B")]
#[case::on_a_node_behind_a_pip(1, "X0Y0/MID -> TWO_0.B")]
fn a_branch_starts_at_a_name_that_fasmpp_can_write(#[case] on: usize, #[case] branch: &str) {
    let device = device_with_an_unwritable_wire(on);
    let lines = fasm::parse("# routing for net n\nX0Y0.OUT.MID\n").unwrap();
    let lifted = lift(&lines, &device, "top", None).unwrap();
    let text = write_design(&lifted.design, &device).unwrap().text;
    assert!(text.contains(branch), "{text}");
}

#[rstest]
#[case::whole_word("MIX", &["INIT[7:0] = 8'h2D"], "TABLE = 8'h2D")]
#[case::plain_number("MIX", &["INIT[7:0] = 45"], "TABLE = 45")]
#[case::zero("MIX", &["INIT[7:0] = 8'h0"], "TABLE = 8'h0")]
#[case::part_of_a_word("MIX", &["INIT[3:0] = 4'hF"], "INIT[3:0] = 4'hF")]
#[case::word_in_two_lines("MIX", &["INIT[7:0] = 8'h1", "INIT[1]"], "INIT[7:0] = 8'h1\n  INIT[1]")]
#[case::option_with_two_features("MIX", &["L0", "L1"], "L0\n  L1")]
#[case::option_with_one_feature("PAD", &["FAST"], "SPEED = FAST")]
#[case::explicit_one("PAD", &["SLOW = 1"], "SPEED = SLOW")]
#[case::explicit_zero("PAD", &["SLOW = 0"], "SLOW[0] = 0")]
#[case::option_twice("PAD", &["FAST", "FAST"], "SPEED = FAST\n  SPEED = FAST")]
#[case::two_options_of_one_setting("PAD", &["FAST", "SLOW"], "FAST\n  SLOW")]
#[case::feature_of_two_settings("PAD", &["KEEPER"], "KEEPER")]
#[case::annotation("PAD", &["FAST { a = \"b\" }"], "SPEED = FAST { a = \"b\" }")]
#[case::annotation_of_a_word(
    "MIX",
    &["INIT[7:0] = 8'h2D { a = \"b\", c = \"d\" }"],
    "TABLE = 8'h2D { a = \"b\", c = \"d\" }"
)]
fn line_becomes_an_entry_that_says_the_same(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] site_type: &str,
    #[case] lines: &[&str],
    #[case] entries: &str,
) {
    let device = fabric.device();
    let name = format!("{site_type}_SITE");
    let site = device.site(&fabric.fill(&name)).unwrap();
    let features = lines
        .iter()
        .map(|line| device.site_feature(site, line).unwrap() + "\n");
    let fasm = features.collect::<String>() + "# routing for net n\n";
    fabric.assert_lifts(&fasm, &format!("{name} {{\n  {entries}\n}}\n"));
}

#[rstest]
fn lines_outside_cells_and_nets_stay(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    fabric.assert_lifts(
        "TILE.CLOCK.RISING\nTILE.MIX_NAME.INIT[7:0] = 8'h1\n# routing for net n\n",
        "MIX_SITE {\n  TABLE = 8'h1\n}\n\nTILE.CLOCK.RISING\n",
    );
}
