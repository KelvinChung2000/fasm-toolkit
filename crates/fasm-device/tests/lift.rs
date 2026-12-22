use fasm_device::{Device, LiftError, LiftWarning, lift};
use himbaechel_chipdb::chipdb::FormatVersion;
use rstest::{fixture, rstest};

mod common;
use common::{source_first, two_tile};

const FASM: &str = "\
# nextpnr-himbaechel
INT_X0Y0.LUT.INIT[0]
INT_X0Y0.SLICEL_X0.AFF.ZINI
# routing for net unrouted
# routing for net q
INT_X0Y0.C.B
INT_X0Y0.B.A
";

const FASMPP: &str = r#"fasmpp 1
design "top" part "part-1"

inst "SLICE_X2Y0" SLICEL at SLICE_X2Y0 {
  AFF.ZINI
}

inst "SLICE_X3Y0" SLICEL at SLICE_X3Y0 {
}

INT_X0Y0.LUT.INIT[0]

net "q" {
  outpin "SLICE_X2Y0" AQ
  inpin "SLICE_X3Y0" AX
  pip INT_X0Y0 A -> B
  pip INT_X0Y0 B -> C
}
"#;

#[fixture]
fn device(#[default(FormatVersion::V6)] version: FormatVersion) -> Device {
    Device::from_bytes(&two_tile::file(version)).unwrap()
}

#[rstest]
fn nextpnr_fasm_becomes_instances_and_nets(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
) {
    let lifted = lift(&fasm::parse(FASM).unwrap(), &device, "top", None).unwrap();
    assert_eq!(lifted.design.to_string(), FASMPP);
    assert_eq!(lifted.warnings, []);
}

#[rstest]
#[case::one_net_per_driver(
    "INT_X0Y0.B.A\nINT_X0Y0.CLK_IN.LUT_OUT\n",
    &[
        r#"net "n@SLICE_X2Y0.AQ" {"#,
        r#"  outpin "SLICE_X2Y0" AQ"#,
        "  pip INT_X0Y0 A -> B",
        r#"net "n@SLICE_X3Y0.A" {"#,
        r#"  outpin "SLICE_X3Y0" A"#,
        r#"  inpin "BUFHCE_X1Y13" I"#,
        "  pip INT_X0Y0 LUT_OUT -> CLK_IN",
    ],
    0,
)]
#[case::permanent_pip_and_route_through(
    "INT_X0Y0.SPINE.CLK_OUT\nINT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE\nINT_X0Y0.BUFHCE.BUFHCE_X1Y1.ZINV_CE\n",
    &[
        r#"net "n" {"#,
        r#"  outpin "SLICE_X3Y0" A"#,
        "  pip INT_X0Y0 LUT_OUT -> CLK_IN",
        "  pip INT_X0Y0 CLK_IN -> CLK_OUT",
        "  pip INT_X0Y0 CLK_OUT -> SPINE",
    ],
    0,
)]
#[case::default_pip(
    "INT_X0Y0.C.B\n",
    &[r#"net "n" vcc {"#, r#"  inpin "SLICE_X3Y0" AX"#, "  pip INT_X0Y0 VCC -> B", "  pip INT_X0Y0 B -> C"],
    0,
)]
#[case::bits_of_one_feature(
    "INT_X0Y0.B.A\nINT_X0Y0.LUT.INIT[0]\nINT_X0Y0.LUT.INIT[1]\n",
    &["INT_X0Y0.LUT.INIT[0]", "INT_X0Y0.LUT.INIT[1]", r#"net "n" {"#, r#"  outpin "SLICE_X2Y0" AQ"#, "  pip INT_X0Y0 A -> B"],
    0,
)]
#[case::no_driver("INT_X0Y0.LONG1.LONG0\n", &["INT_X0Y0.LONG1.LONG0"], 1)]
#[case::loop_(
    "INT_X0Y0.LONG1.LONG0\nINT_X0Y0.LONG0.LONG1\n",
    &["INT_X0Y0.LONG1.LONG0", "INT_X0Y0.LONG0.LONG1"],
    2,
)]
fn routing_group(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] features: &str,
    #[case] statements: &[&str],
    #[case] undriven_pips: usize,
) {
    let lines = fasm::parse(&format!("# routing for net n\n{features}")).unwrap();
    let lifted = lift(&lines, &device, "top", None).unwrap();
    let text = lifted.design.to_string();
    let start = statements
        .iter()
        .map(|line| text.find(line).unwrap())
        .min()
        .unwrap();
    let written: Vec<&str> = text[start..]
        .lines()
        .filter(|line| !["", "}"].contains(line))
        .collect();
    assert_eq!(written, statements);
    assert_eq!(fasm::parse_design(&text).unwrap(), lifted.design);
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
fn nextpnr_fasm_of_a_source_first_fabric_becomes_a_design(
    #[values(FormatVersion::V6, FormatVersion::V9)] version: FormatVersion,
) {
    let device = Device::from_bytes(&source_first::file(version)).unwrap();
    let fasm = "\
X0Y0.A.FF.ENABLE
X1Y0.A.INIT[15:0] = 16'h8000
# routing for net q
X0Y0.Q.OUT
X1Y0.IN.I0
";
    let lifted = lift(&fasm::parse(fasm).unwrap(), &device, "top", Some("part-a")).unwrap();
    let text = lifted.design.to_string();
    assert_eq!(
        text,
        r#"fasmpp 1
design "top" part "part-a"

inst "X0Y0.A.FF" FF at X0Y0.A.FF {
  ENABLE
}

inst "X1Y0.A" LUT4 at X1Y0.A {
  INIT[15:0] = 16'h8000
}

net "q" {
  outpin "X0Y0.A.FF" Q
  inpin "X1Y0.A" I0
  pip X0Y0 Q -> OUT
  pip X1Y0 IN -> I0
}
"#
    );
    assert_eq!(fasm::parse_design(&text).unwrap(), lifted.design);
    assert_eq!(lifted.warnings, []);
}
