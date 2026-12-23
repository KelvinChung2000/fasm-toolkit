use fasm::{Design, Version, load_design, parse_design};
use fasm_device::{Device, NodeId, WireDriver, compile, occupy, upgrade};
use himbaechel_chipdb::chipdb::FormatVersion;
use himbaechel_chipdb::chipdb::fabric::{Fabric, FabricPip, FabricTileType, FabricWire};
use himbaechel_chipdb::fasm_section::{
    FasmSection, Feature, Pin, PinDirection, Pip, PipKind, Site, Tile, TileType, with_fasm_section,
};
use rstest::rstest;
use std::collections::HashMap;
use std::fs;

mod common;
use common::names::{COLUMN, Names, ROW, SOURCE_FIRST, TWO_TILE, mix, net};

fn header(version: Version) -> String {
    match version {
        Version::V1 => "fasmpp 1\ndesign \"d\" part \"PART\"\n".to_owned(),
        Version::V2 => "fasmpp 2\ndesign d for \"PART\"\n".to_owned(),
    }
}

/// What drives each node, without the version that the design is written in.
fn drivers(design: &Design, device: &Device) -> HashMap<NodeId, String> {
    let drivers = occupy(design, device).unwrap().drivers.into_iter();
    let named = drivers.map(|(node, driver)| match driver {
        WireDriver::Outpin { pin, .. } => (node, pin.to_string()),
        WireDriver::Pip { pip, net, .. } => (node, format!("{pip} of {net}")),
        WireDriver::Feature(_) | WireDriver::Port(_) => (node, driver.to_string()),
    });
    named.collect()
}

/// An instance in the form of version 1.
fn old_instance(name: &str, site_type: &str, site: &str, statements: &str) -> String {
    format!("inst \"{name}\" {site_type} at {site} {{\n{statements}}}\n")
}

/// An instance in the form of version 2.
fn instance(name: &str, site_type: &str, site: &str, statements: &str) -> String {
    format!("inst {name} = {site_type}({site}) {{\n{statements}}}\n")
}

impl Names {
    /// Upgrades `items` of `version`. The result has the bits and the PIPs of the input, and
    /// another upgrade does not change it.
    fn assert_upgrades(&self, version: Version, items: &str, expected: &str) {
        let device = self.device();
        let text = self.fill(&(header(version) + items));
        let design = parse_design(&text).unwrap();
        let upgraded = upgrade(&design, &device).unwrap();
        let expected = parse_design(&self.fill(&(header(Version::V2) + expected))).unwrap();
        assert_eq!(upgraded.to_string(), expected.to_string());
        assert_eq!(upgraded, expected);
        assert_eq!(upgrade(&upgraded, &device).unwrap(), upgraded);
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
#[case::pip_through_a_site(
    "outpin \"pad\" Z\npip TILE TAP -> TAP_OUT\npip TILE TWIN0 -> TAP\npip TILE PAD_OUT -> TWIN0",
    "pad.Z -> TILE/TAP -> MIX_SITE(I -> O)"
)]
#[case::branch_starts_at_the_wire_where_it_leaves(
    "outpin \"pad\" Z\ninpin \"pad\" D\npip TILE PAD_OUT -> TWIN0\npip TILE TWIN0 -> TAP\n\
     pip TILE TWIN0 -> MEET",
    "pad.Z -> TILE/TWIN0 -> MEET -> pad.D\n  TILE/TWIN0 -> TAP"
)]
#[case::unused_driver("outpin \"pad\" Z", "outpin pad.Z")]
#[case::comments(
    "outpin \"pad\" Z # a\n# b\npip TILE PAD_OUT -> TWIN0 # c\n# d\npip TILE TWIN0 -> TAP # e\n\
     # f\npip TILE TWIN0 -> MEET\ninpin \"pad\" D # g\n# h",
    "# a\n  # b\n  # c\n  # f\n  pad.Z -> TILE/TWIN0 -> MEET -> pad.D # g\n  \
     # d\n  TILE/TWIN0 -> TAP # e\n  # h"
)]
#[case::comment_of_an_unused_driver("outpin \"pad\" Z # a\n# b", "outpin pad.Z # a\n  # b")]
fn paths_of_a_net_become_routes(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
    #[case] routes: &str,
) {
    let before =
        old_instance("pad", "PAD", "PAD_SITE", "") + &format!("net \"n\" {{\n{statements}\n}}\n");
    let after = instance("pad", "PAD", "PAD_SITE", "") + &format!("net n {{\n{routes}\n}}\n");
    fabric.assert_upgrades(Version::V1, &before, &after);
}

#[rstest]
#[case::pin("outpin pad.Z\npip TILE/PAD_OUT -> TWIN0\npip TILE/TWIN0 -> TAP\ninpin mix.I")]
#[case::steps_that_are_not_needed("pad.Z -> TILE/TWIN0 -> TWIN1 -> TAP -> mix.I")]
#[case::routes_from_the_end("TILE/TAP -> mix.I\nTILE/TWIN0 -> TAP\noutpin pad.Z")]
fn version_2_gets_the_same_form(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
) {
    let items = mix("") + &net(statements);
    let expected = mix("") + &net("pad.Z -> TILE/TAP -> mix.I");
    fabric.assert_upgrades(Version::V2, &items, &expected);
}

#[rstest]
#[case::pip_without_bits_is_named_if_the_reader_would_take_another(
    TWO_TILE,
    ("SLICEL", "SLICE_X3Y0"),
    "net \"n\" vcc {\n  inpin \"s\" AX\n  pip INT_X0Y0 VCC -> B\n  pip INT_X0Y0 B -> C\n}\n",
    "net n {\n  1'b1 -> INT_X0Y0/B -> s.AX\n}\n"
)]
#[case::constant_with_a_pip_that_has_bits(
    TWO_TILE,
    ("SLICEL", "SLICE_X3Y0"),
    "net \"n\" gnd {\n  pip INT_X0Y0 GND -> B\n  pip INT_X0Y0 B -> C\n  inpin \"s\" AX\n}\n",
    "net n {\n  1'b0 -> INT_X0Y0/B -> s.AX\n}\n"
)]
#[case::pip_from_another_wire_of_a_tie_off(
    TWO_TILE,
    ("SLICEL", "SLICE_X3Y0"),
    "net \"n\" gnd {\n  pip INT_X0Y0 GND -> B\n  pip INT_X0Y0 STRAP -> STRAP_OUT\n}\n",
    "net n {\n  1'b0 -> INT_X0Y0/B\n  1'b0 -> INT_X0Y0/GND -> STRAP_OUT\n}\n"
)]
#[case::unused_constant(
    TWO_TILE,
    ("SLICEL", "SLICE_X3Y0"),
    "net \"n\" gnd {\n  # a\n}\n",
    "net n = 1'b0 {\n  # a\n}\n"
)]
#[case::path_through_a_buffer(
    TWO_TILE,
    ("SLICEL", "SLICE_X3Y0"),
    "net \"n\" {\n  outpin \"s\" A\n  pip INT_X0Y0 LUT_OUT -> CLK_IN\n  \
     pip INT_X0Y0 CLK_IN -> CLK_OUT\n  pip INT_X0Y0 CLK_OUT -> SPINE\n}\n",
    "net n {\n  s.A -> BUFHCE_X1Y13(I -> O) -> INT_X0Y0/SPINE\n}\n"
)]
#[case::node_in_two_tiles(
    SOURCE_FIRST,
    ("LUT4", "X1Y0.A"),
    "inst \"ff\" FF at X0Y0.A.FF {\n}\nnet \"n\" {\n  outpin \"ff\" Q\n  inpin \"s\" I0\n  \
     inpin \"s\" I3\n  pip X0Y0 Q -> OUT\n  pip X1Y0 IN -> I0\n  pip X1Y0 IN -> I3\n}\n",
    "inst ff = FF(X0Y0.A.FF) {\n}\n\nnet n {\n  \
     ff.Q -> X0Y0/OUT -> X1Y0/I0 -> s.I0\n  X1Y0/IN -> I3 -> s.I3\n}\n"
)]
fn net_of_one_fabric_becomes_routes(
    #[case] fabric: Names,
    #[case] (site_type, site): (&str, &str),
    #[case] net: &str,
    #[case] expected: &str,
) {
    let before = old_instance("s", site_type, site, "") + net;
    let after = instance("s", site_type, site, "") + expected;
    fabric.assert_upgrades(Version::V1, &before, &after);
}

#[rstest]
#[case::constant_of_a_route(
    "net n {\n  1'b1 -> INT_X0Y0/B\n}\n",
    "net n {\n  1'b1 -> INT_X0Y0/B\n}\n"
)]
#[case::comment_of_a_route_that_ends_at_a_wire(
    "net n {\n  1'b0 -> INT_X0Y0/B -> C # a\n}\n",
    "net n {\n  1'b0 -> INT_X0Y0/B -> C # a\n}\n"
)]
#[case::comment_of_a_route_without_pips(
    "net n = 1'b0 {\n  # a\n  1'b0 -> INT_X0Y0/GND # b\n  # c\n}\n",
    "net n = 1'b0 {\n  # a\n  # b\n  # c\n}\n"
)]
fn net_of_version_2_gets_one_form(#[case] net: &str, #[case] expected: &str) {
    TWO_TILE.assert_upgrades(Version::V2, net, expected);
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
        header(Version::V1)
    );
    let device = device_with_an_unwritable_wire(on);
    let upgraded = upgrade(&parse_design(&text).unwrap(), &device).unwrap();
    let written = upgraded.to_string();
    assert!(written.contains(branch), "{written}");
    assert_eq!(parse_design(&written).unwrap(), upgraded);
}

#[rstest]
#[case::whole_word("MIX", "INIT[7:0] = 8'h2D # a", "TABLE: 8'h2D # a")]
#[case::plain_number("MIX", "INIT[7:0] = 45", "TABLE: 45")]
#[case::zero("MIX", "INIT[7:0] = 8'h0", "TABLE: 8'h0")]
#[case::part_of_a_word("MIX", "INIT[3:0] = 4'hF", "INIT[3:0] = 4'hF")]
#[case::word_in_two_lines("MIX", "INIT[7:0] = 8'h1\n  INIT[1]", "INIT[7:0] = 8'h1\n  INIT[1]")]
#[case::option_with_two_features("MIX", "L0\n  L1", "L0\n  L1")]
#[case::option_with_one_feature("PAD", "FAST # a", "SPEED: FAST # a")]
#[case::explicit_one("PAD", "SLOW = 1", "SPEED: SLOW")]
#[case::explicit_zero("PAD", "SLOW = 0", "SLOW[0] = 0")]
#[case::option_twice("PAD", "FAST\n  FAST", "SPEED: FAST\n  SPEED: FAST")]
#[case::two_options_of_one_setting("PAD", "FAST\n  SLOW", "FAST\n  SLOW")]
#[case::feature_of_two_settings("PAD", "KEEPER", "KEEPER")]
#[case::annotation("PAD", "FAST { a = \"b\" } # c", "SPEED: FAST { a = \"b\" } # c")]
#[case::annotation_of_a_word(
    "MIX",
    "INIT[7:0] = 8'h2D { a = \"b\", c = \"d\" }",
    "TABLE: 8'h2D { a = \"b\", c = \"d\" }"
)]
#[case::own_comment("PAD", "# a\n  FAST", "# a\n  SPEED: FAST")]
fn line_becomes_a_setting_that_says_the_same(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] site_type: &str,
    #[case] lines: &str,
    #[case] statements: &str,
) {
    let site = format!("{site_type}_SITE");
    let before = old_instance("i", site_type, &site, &format!("  {lines}\n"));
    let after = instance("i", site_type, &site, &format!("  {statements}\n"));
    fabric.assert_upgrades(Version::V1, &before, &after);
}

#[rstest]
fn statements_outside_instances_and_nets_stay(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let top = "# a\nTILE.CLOCK.RISING # b\nTILE.MIX_NAME.INIT[1]\n\n";
    let before = "inst \"mix\" MIX at MIX_SITE { # c\n  INIT[7:0] = 8'h1\n} # d\n\n\
                  inst \"pad\" PAD at PAD_SITE {\n  FAST\n}\n";
    let after = "inst mix = MIX(MIX_SITE) { # c\n  INIT[7:0] = 8'h1\n} # d\n\n\
                 inst pad = PAD(PAD_SITE) {\n  SPEED: FAST\n}\n";
    fabric.assert_upgrades(Version::V1, &[top, before].concat(), &[top, after].concat());
}

#[rstest]
fn version_2_keeps_its_settings_and_equations(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let items = mix("  TABLE.LOW = I0 # a\n  CLOCK: RISING\n  INIT[7:0] = 8'hAA")
        + "\ninst pad = PAD(PAD_SITE) {\n  SPEED: SLOW\n  FAST\n}\n";
    let expected = items.replace("INIT[7:0] =", "TABLE:");
    fabric.assert_upgrades(Version::V2, &items, &expected);
}

#[rstest]
#[case::no_header(
    None,
    "TILE.CLOCK.RISING\n",
    "the design has no header. Start it with `fasmpp 1` and a `design` line, or lift it if it is \
     the FASM of nextpnr",
    &["no-header"]
)]
#[case::every_fault_of_version_1(
    Some(Version::V1),
    "TILE.TYPO\nnet \"n\" {\n  outpin \"typo\" Z\n}\n",
    "line 3: tile type KIND has no feature 'TYPO' (from TILE.TYPO)\nline 5: no instance is called 'typo'",
    &["unknown-feature", "unknown-instance"]
)]
#[case::bits_that_disagree(
    Some(Version::V1),
    "TILE.CLOCK.RISING\nTILE.CLOCK.FALLING\n",
    "line 4: feature TILE.CLOCK.FALLING and TILE.CLOCK.RISING on line 3 disagree on bit 53 of tile TILE. \
     Remove one of them",
    &["bit-conflict"]
)]
fn faulty_design(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] version: Option<Version>,
    #[case] items: &str,
    #[case] faults: &str,
    #[case] codes: &[&str],
) {
    let header = version.map_or_else(String::new, header);
    let design = parse_design(&fabric.fill(&(header + items))).unwrap();
    let error = upgrade(&design, &fabric.device()).unwrap_err();
    assert_eq!(error.to_string(), fabric.fill(faults));
    let found: Vec<_> = (error.diagnostics.iter())
        .map(|found| found.fault.code())
        .collect();
    assert_eq!(found, codes);
}

#[rstest]
fn upgrade_changes_the_main_file_only(#[values(COLUMN, ROW)] fabric: Names) {
    let library = "\
TILE1.MIX_NAME.INIT[1]
net low = 1'b0 {
}
macro m<a> {
  inst a = PAD(PAD1) {
    FAST
  }
  net n {
    outpin a.Z
    pip TILE1/PAD_OUT -> TWIN0
  }
}
inst u = m(PAD2)
";
    let before = "\
# top
import \"library.fasmpp\" # cells
inst mix = MIX(MIX1) {
  INIT[7:0] = 8'h1
}
inst pad = PAD(PAD1) {
  FAST
}
net n {
  outpin pad.Z
  pip TILE1/PAD_OUT -> TWIN0
  pip TILE1/TWIN0 -> TAP
}
";
    let after = before.replace("  FAST", "  SPEED: FAST").replace(
        "  outpin pad.Z\n  pip TILE1/PAD_OUT -> TWIN0\n  pip TILE1/TWIN0 -> TAP",
        "  pad.Z -> TILE1/TAP",
    );
    let folder = tempfile::tempdir().unwrap();
    let files = [("top.fasmpp", before), ("library.fasmpp", library)];
    let path = fabric.write_files(folder.path(), &files);
    let device = fabric.device();
    let bits = || {
        let lines = compile(&load_design(&path).unwrap(), &device);
        fasm::to_canonical_text(lines.unwrap_or_else(|error| panic!("{error}")))
    };
    let expected = bits();
    let upgraded = upgrade(&load_design(&path).unwrap(), &device);
    let upgraded = upgraded
        .unwrap_or_else(|error| panic!("{error}"))
        .to_string();
    assert_eq!(upgraded, fabric.design(&after).to_string());
    fs::write(&path, upgraded).unwrap();
    assert_eq!(bits(), expected);
}
