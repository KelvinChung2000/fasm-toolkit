use fasm::language::parse_program;
use fasm::{Design, FileId, parse_design};
use fasm_device::{Device, NodeId, WireDriver, compile, evaluate, occupy, upgrade, write_design};
use himbaechel_chipdb::chipdb::FormatVersion;
use himbaechel_chipdb::chipdb::fabric::{Fabric, FabricPip, FabricTileType, FabricWire};
use himbaechel_chipdb::fasm_section::{
    FasmSection, Feature, Pin, PinDirection, Pip, PipKind, Site, Tile, TileType, with_fasm_section,
};
use rstest::rstest;
use std::collections::HashMap;

mod common;
use common::names::{Names, SOURCE_FIRST, TWO_TILE, codes};

const V1: &str = "fasmpp 1\ndesign \"d\" part \"PART\"\n";

/// What drives each node, without the version that the design is written in.
fn drivers(design: &Design, device: &Device) -> HashMap<NodeId, String> {
    let drivers = occupy(design, device).unwrap().drivers.into_iter();
    let named = drivers.map(|(node, driver)| match driver {
        WireDriver::Outpin { pin, .. } => (node, pin.to_string()),
        WireDriver::Pip { pip, net, .. } => (node, format!("{pip} of {net}")),
        WireDriver::Feature(_) => (node, driver.to_string()),
    });
    named.collect()
}

fn instance(name: &str, site_type: &str, site: &str, statements: &str) -> String {
    format!("inst \"{name}\" {site_type} at {site} {{\n{statements}}}\n")
}

impl Names {
    /// Upgrades `items` of version 1. The text of the result has the bits and the PIPs of the
    /// input.
    fn assert_upgrades(&self, items: &str, expected: &str) {
        let device = self.device();
        let design = parse_design(&self.fill(&(V1.to_owned() + items))).unwrap();
        let text = self.written(&upgrade(&design, &device).unwrap());
        assert_eq!(text, self.fill(expected));
        let upgraded = self.design(&text);
        assert_eq!(text, self.written(&upgraded));
        let [before, after] = [&design, &upgraded].map(|design| compile(design, &device).unwrap());
        assert_eq!(
            fasm::to_canonical_text(&before),
            fasm::to_canonical_text(&after)
        );
        let [before, after] = [&design, &upgraded].map(|design| drivers(design, &device));
        assert_eq!(before, after);
    }
}

#[rstest]
#[case::pip_without_bits_is_left_out(
    "outpin \"pad\" Z\npip TILE PAD_OUT -> TWIN0\npip TILE TWIN0 -> TAP",
    "pad.Z -> TILE/TAP"
)]
#[case::wire_that_two_pips_drive_needs_one_more_step(
    "outpin \"pad\" Z\ninpin \"pad\" D\npip TILE PAD_OUT -> TWIN0\npip TILE TWIN0 -> MEET",
    "pad.Z -> TILE/TWIN0 -> MEET -> pad.D"
)]
#[case::pip_from_another_wire_of_the_node_names_its_source(
    "outpin \"pad\" Z\ninpin \"pad\" D\npip TILE PAD_OUT -> TWIN0\npip TILE TWIN1 -> MEET",
    "pad.Z -> TILE/TWIN0 -> TWIN1 -> MEET -> pad.D"
)]
#[case::pip_through_a_bel(
    "outpin \"pad\" Z\npip TILE TAP -> TAP_OUT\npip TILE TWIN0 -> TAP\npip TILE PAD_OUT -> TWIN0",
    "pad.Z -> TILE/TAP -> MIX_SITE.I -> MIX_SITE.O"
)]
#[case::branch_starts_at_the_wire_where_it_leaves(
    "outpin \"pad\" Z\ninpin \"pad\" D\npip TILE PAD_OUT -> TWIN0\npip TILE TWIN0 -> TAP\n\
     pip TILE TWIN0 -> MEET",
    "[pad.Z -> TILE/TWIN0 -> MEET -> pad.D, TILE/TWIN0 -> TAP]"
)]
#[case::unused_driver("outpin \"pad\" Z", "pad.Z -> TILE/PAD_OUT")]
#[case::comments(
    "outpin \"pad\" Z # a\n# b\npip TILE PAD_OUT -> TWIN0 # c\npip TILE TWIN0 -> TAP",
    "pad.Z -> TILE/TAP"
)]
fn pips_of_a_net_become_paths(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
    #[case] paths: &str,
) {
    let before =
        instance("pad", "PAD", "PAD_SITE", "") + &format!("net \"n\" {{\n{statements}\n}}\n");
    fabric.assert_upgrades(&before, &format!("pad = PAD_SITE {{}}\n\nn = {paths}\n"));
}

#[rstest]
#[case::pip_without_bits_is_named_if_the_reader_would_take_another(
    TWO_TILE,
    ("SLICEL", "SLICE_X3Y0"),
    "net \"n\" vcc {\n  inpin \"s\" AX\n  pip INT_X0Y0 VCC -> B\n  pip INT_X0Y0 B -> C\n}\n",
    "n = 1'b1 -> INT_X0Y0/B -> s.AX\n"
)]
#[case::constant_with_a_pip_that_has_bits(
    TWO_TILE,
    ("SLICEL", "SLICE_X3Y0"),
    "net \"n\" gnd {\n  pip INT_X0Y0 GND -> B\n  pip INT_X0Y0 B -> C\n  inpin \"s\" AX\n}\n",
    "n = 1'b0 -> INT_X0Y0/B -> s.AX\n"
)]
#[case::pip_from_another_wire_of_a_tie_off(
    TWO_TILE,
    ("SLICEL", "SLICE_X3Y0"),
    "net \"n\" gnd {\n  pip INT_X0Y0 GND -> B\n  pip INT_X0Y0 STRAP -> STRAP_OUT\n}\n",
    "n = [1'b0 -> INT_X0Y0/B, 1'b0 -> INT_X0Y0/GND -> STRAP_OUT]\n"
)]
#[case::unused_constant(
    TWO_TILE,
    ("SLICEL", "SLICE_X3Y0"),
    "net \"n\" gnd {\n}\n",
    ""
)]
#[case::path_through_a_buffer(
    TWO_TILE,
    ("SLICEL", "SLICE_X3Y0"),
    "net \"n\" {\n  outpin \"s\" A\n  pip INT_X0Y0 LUT_OUT -> CLK_IN\n  \
     pip INT_X0Y0 CLK_IN -> CLK_OUT\n  pip INT_X0Y0 CLK_OUT -> SPINE\n}\n",
    "n = s.A -> BUFHCE_X1Y13.I -> BUFHCE_X1Y13.O -> INT_X0Y0/SPINE\n"
)]
fn net_of_one_fabric_becomes_paths(
    #[case] fabric: Names,
    #[case] (site_type, site): (&str, &str),
    #[case] net: &str,
    #[case] expected: &str,
) {
    let before = instance("s", site_type, site, "") + net;
    let expected = format!("s = {site} {{}}\n\n{expected}");
    fabric.assert_upgrades(&before, &format!("{}\n", expected.trim_end()));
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
#[case::on_the_node_of_the_driver(0, "", "buf.Z -> two.B")]
#[case::on_a_node_behind_a_pip(1, "  pip X0Y0 OUT -> MID\n", "X0Y0/MID -> two.B")]
fn a_branch_starts_at_a_name_that_fasmpp_can_write(
    #[case] on: usize,
    #[case] pip: &str,
    #[case] branch: &str,
) {
    let text = format!(
        "{}inst \"buf\" BUF at BUF_0 {{\n}}\ninst \"two\" TWO at TWO_0 {{\n}}\n\
         net \"n\" {{\n  outpin \"buf\" Z\n  inpin \"two\" A\n  inpin \"two\" B\n{pip}}}\n",
        V1
    );
    let device = device_with_an_unwritable_wire(on);
    let upgraded = upgrade(&parse_design(&text).unwrap(), &device).unwrap();
    let written = write_design(&upgraded, &device).unwrap().text;
    assert!(written.contains(branch), "{written}");
    let program = parse_program(&written, FileId::MAIN).unwrap().into();
    assert_eq!(evaluate(&program, &device).unwrap(), upgraded);
}

#[rstest]
fn node_in_two_tiles_has_a_name_in_each() {
    let before = instance("ff", "FF", "X0Y0.A.FF", "")
        + &instance("s", "LUT4", "X1Y0.A", "")
        + "net \"n\" {\n  outpin \"ff\" Q\n  inpin \"s\" I0\n  inpin \"s\" I3\n  \
           pip X0Y0 Q -> OUT\n  pip X1Y0 IN -> I0\n  pip X1Y0 IN -> I3\n}\n";
    let after = "ff = X0Y0.`A.FF` {}\ns = X1Y0.A {}\n\n\
                 n = [ff.Q -> X0Y0/OUT -> X1Y0/I0 -> s.I0, X1Y0/IN -> I3 -> s.I3]\n";
    SOURCE_FIRST.assert_upgrades(&before, after);
}

#[rstest]
#[case::whole_word("MIX", "INIT[7:0] = 8'h2D # a", "TABLE = 8'h2D")]
#[case::plain_number("MIX", "INIT[7:0] = 45", "TABLE = 45")]
#[case::zero("MIX", "INIT[7:0] = 8'h0", "TABLE = 8'h0")]
#[case::part_of_a_word("MIX", "INIT[3:0] = 4'hF", "INIT[3:0] = 4'hF")]
#[case::word_in_two_lines("MIX", "INIT[7:0] = 8'h1\n  INIT[1]", "INIT[7:0] = 8'h1\n  INIT[1]")]
#[case::option_with_two_features("MIX", "L0\n  L1", "L0\n  L1")]
#[case::option_with_one_feature("PAD", "FAST # a", "SPEED = FAST")]
#[case::explicit_one("PAD", "SLOW = 1", "SPEED = SLOW")]
#[case::explicit_zero("PAD", "SLOW = 0", "SLOW[0] = 0")]
#[case::option_twice("PAD", "FAST\n  FAST", "SPEED = FAST\n  SPEED = FAST")]
#[case::two_options_of_one_setting("PAD", "FAST\n  SLOW", "FAST\n  SLOW")]
#[case::feature_of_two_settings("PAD", "KEEPER", "KEEPER")]
#[case::annotation("PAD", "FAST { a = \"b\" }", "SPEED = FAST { a = \"b\" }")]
#[case::annotation_of_a_word(
    "MIX",
    "INIT[7:0] = 8'h2D { a = \"b\", c = \"d\" }",
    "TABLE = 8'h2D { a = \"b\", c = \"d\" }"
)]
fn line_becomes_an_entry_that_says_the_same(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] site_type: &str,
    #[case] lines: &str,
    #[case] entries: &str,
) {
    let site = format!("{site_type}_SITE");
    let before = instance("i", site_type, &site, &format!("  {lines}\n"));
    fabric.assert_upgrades(&before, &format!("i = {site} {{\n  {entries}\n}}\n"));
}

#[rstest]
fn lines_outside_cells_and_nets_stay(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let lines = "TILE.CLOCK.RISING\nTILE.MIX_NAME.INIT[1]\n";
    let before = instance("mix", "MIX", "MIX_SITE", "  INIT[7:0] = 8'h1\n");
    let after = "\nmix = MIX_SITE {\n  INIT[7:0] = 8'h1\n}\n";
    fabric.assert_upgrades(&[lines, &before].concat(), &[lines, after].concat());
}

#[rstest]
#[case::no_header(
    "",
    "TILE.CLOCK.RISING\n",
    "the design has no header. Start it with `fasmpp 1` and a `design` line, or lift it if it is \
     the FASM of nextpnr",
    &["no-header"]
)]
#[case::every_fault_of_version_1(
    V1,
    "TILE.TYPO\nnet \"n\" {\n  outpin \"typo\" Z\n}\n",
    "line 3: tile type KIND has no feature 'TYPO' (from TILE.TYPO)\nline 5: no cell is called 'typo'",
    &["unknown-feature", "unknown-instance"]
)]
#[case::bits_that_disagree(
    V1,
    "TILE.CLOCK.RISING\nTILE.CLOCK.FALLING\n",
    "line 4: feature TILE.CLOCK.FALLING and TILE.CLOCK.RISING on line 3 disagree on bit 53 of tile TILE. \
     Remove one of them",
    &["bit-conflict"]
)]
fn faulty_design(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] header: &str,
    #[case] items: &str,
    #[case] faults: &str,
    #[case] expected: &[&str],
) {
    let design = parse_design(&fabric.fill(&(header.to_owned() + items))).unwrap();
    let error = upgrade(&design, &fabric.device()).unwrap_err();
    assert_eq!(
        (error.to_string(), codes(&error)),
        (fabric.fill(faults), expected.to_vec())
    );
}

#[rstest]
fn version_2_is_a_fault(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let error = upgrade(&fabric.design("mix = MIX_SITE {}\n"), &fabric.device()).unwrap_err();
    assert_eq!(
        (error.to_string().as_str(), codes(&error)),
        (
            "the design already has version 2. Use the design as it is",
            vec!["already-upgraded"]
        )
    );
}
