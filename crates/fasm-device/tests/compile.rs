use fasm::{Constant, Item, Net};
use fasm_device::{DesignError, Device, compile, occupy};
use himbaechel_chipdb::chipdb::FormatVersion;
use rstest::{fixture, rstest};

mod common;
use common::names::{Names, SOURCE_FIRST, TWO_TILE};
use common::{source_first, two_tile};

const DESIGN: &str = r#"fasmpp 1
design "demo" part "part-1"
INT_X0Y0.LUT.INIT[0]
inst "ff" SLICEL at SLICE_X2Y0 {
  AFF.ZINI
}
inst "lut" SLICEL at SLICE_X3Y0 {  # drives the clock
  ALUT.INIT[1:0] = 2'b10
}
net "q" {
  outpin "ff" AQ
  inpin "lut" AX
  pip INT_X0Y0 A -> B
  pip INT_X0Y0 B -> C  # no bits
}
net "clk" {
  outpin "lut" A
  pip INT_X0Y0 LUT_OUT -> CLK_IN
  pip INT_X0Y0 CLK_IN -> CLK_OUT
}
"#;

const FASM: &str = "\
INT_X0Y0.LUT.INIT[0]
INT_X0Y0.SLICEL_X0.AFF.ZINI
INT_X0Y0.SLICEL_X1.ALUT.INIT[1:0] = 2'b10
# net q
INT_X0Y0.B.A
INT_X0Y0.C.B
# net clk
INT_X0Y0.CLK_IN.LUT_OUT
INT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE
INT_X0Y0.BUFHCE.BUFHCE_X1Y1.ZINV_CE
";

#[fixture]
fn device(#[default(FormatVersion::V6)] version: FormatVersion) -> Device {
    Device::from_bytes(&two_tile::file(version)).unwrap()
}

fn faults(device: &Device, text: &str) -> DesignError {
    compile(&fasm::parse_design(text).unwrap(), device).unwrap_err()
}

fn edited(old: &str, new: &str) -> String {
    assert!(DESIGN.contains(old), "{old}");
    DESIGN.replacen(old, new, 1)
}

#[rstest]
fn design_compiles_to_fasm(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
) {
    let lines = compile(&fasm::parse_design(DESIGN).unwrap(), &device).unwrap();
    assert_eq!(fasm::to_text(lines), FASM);
}

#[rstest]
#[case::part(
    "part \"part-1\"",
    "part \"other\"",
    "the design targets other, but the device is part-1",
    "wrong-part"
)]
#[case::plain_feature(
    "LUT.INIT[0]",
    "LUT.TYPO",
    "tile type INT has no feature 'LUT.TYPO' (from INT_X0Y0.LUT.TYPO)",
    "unknown-feature"
)]
#[case::instance_feature(
    "  AFF.ZINI",
    "  AFF.TYPO",
    "line 5: tile type INT has no feature 'SLICEL_X0.AFF.TYPO' (from INT_X0Y0.SLICEL_X0.AFF.TYPO)",
    "unknown-feature"
)]
#[case::site(
    "SLICE_X2Y0",
    "SLICE_X9Y9",
    "line 4: the device has no Bel 'SLICE_X9Y9'",
    "unknown-site"
)]
#[case::site_type(
    "SLICEL at SLICE_X2Y0",
    "SLICEM at SLICE_X2Y0",
    "line 4: Bel SLICE_X2Y0 is a SLICEL, not a SLICEM",
    "wrong-site-type"
)]
#[case::site_taken(
    "SLICE_X3Y0",
    "SLICE_X2Y0",
    "line 7: Bel SLICE_X2Y0 already holds 'ff'",
    "site-taken"
)]
#[case::placed_twice(
    "inst \"lut\"",
    "inst \"ff\"",
    "line 7: cell 'ff' is placed twice",
    "placed-twice"
)]
#[case::unknown_instance(
    "inpin \"lut\"",
    "inpin \"typo\"",
    "line 12: no cell is called 'typo'",
    "unknown-instance"
)]
#[case::second_driver(
    "inpin",
    "pip INT_X0Y0 VCC -> B\n  inpin",
    "line 14: PIP INT_X0Y0 A -> B of net 'q' drives a wire that PIP INT_X0Y0 VCC -> B of net 'q' already drives",
    "second-driver"
)]
#[case::missing_pip(
    "  pip INT_X0Y0 A -> B\n",
    "",
    "line 13: net 'q' does not reach PIP INT_X0Y0 B -> C. To connect it, add pip INT_X0Y0 A -> B",
    "unreached-pip"
)]
#[case::reversed_pip(
    "A -> B",
    "B -> A",
    "line 13: the device has no PIP from INT_X0Y0/B to INT_X0Y0/A",
    "unknown-pip"
)]
#[case::through_used_site(
    "LUT_OUT -> CLK_IN",
    "LUT_IN -> LUT_OUT",
    "line 18: PIP INT_X0Y0 LUT_IN -> LUT_OUT passes through the Bel of 'lut'",
    "through-used-site"
)]
fn faulty_design_does_not_compile(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] old: &str,
    #[case] new: &str,
    #[case] fault: &str,
    #[case] code: &str,
) {
    let error = faults(&device, &edited(old, new));
    let text = error.to_string();
    assert!(text.contains(fault), "{text}");
    let codes = (error.diagnostics.iter()).map(|found| found.fault.code());
    assert!(codes.collect::<Vec<_>>().contains(&code), "{error:?}");
}

#[rstest]
#[case::first("part-a", None)]
#[case::second("part-b", None)]
#[case::unknown(
    "other",
    Some("line 2: the design targets other, but the device serves part-a, part-b")
)]
fn header_of_a_device_with_two_parts(#[case] part: &str, #[case] fault: Option<&str>) {
    let device = Device::from_bytes(&source_first::file(FormatVersion::V6)).unwrap();
    let text = format!("fasmpp 1\ndesign \"top\" part \"{part}\"\n");
    let compiled = compile(&fasm::parse_design(&text).unwrap(), &device);
    assert_eq!(
        compiled.err().map(|error| error.to_string()).as_deref(),
        fault
    );
}

#[rstest]
fn every_fault_is_listed_by_line(device: Device) {
    let text = DESIGN
        .replace("AFF.ZINI", "AFF.TYPO")
        .replace("inpin \"lut\"", "inpin \"x\"");
    let lines: Vec<_> = (faults(&device, &text).diagnostics.iter())
        .map(|diagnostic| diagnostic.line())
        .collect();
    assert_eq!(lines, [Some(5), Some(12)]);
}

#[rstest]
#[case::tie_off("net \"n\" gnd {\n  pip INT_X0Y0 B -> C\n}\n", &["INT_X0Y0 GND -> B"])]
#[case::driven_by_a_later_net(
    "net \"n\" gnd {\n  pip INT_X0Y0 B -> C\n}\nnet \"v\" vcc {\n  pip INT_X0Y0 VCC -> B\n}\n",
    &[]
)]
#[case::undocumented(
    "inst \"x\" SLICEL at SLICE_X3Y0 {\n}\nnet \"n\" vcc {\n  inpin \"x\" AX\n}\n",
    &[]
)]
fn suggestions_would_compile(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] text: &str,
    #[case] suggestions: &[&str],
) {
    let error = faults(&device, text);
    let found: Vec<_> = (error.diagnostics.iter())
        .flat_map(|diagnostic| diagnostic.fault.suggestions())
        .map(ToString::to_string)
        .collect();
    assert_eq!(found, suggestions);
}

#[rstest]
fn design_on_a_source_first_fabric_compiles_to_fasm(
    #[values(FormatVersion::V6, FormatVersion::V9)] version: FormatVersion,
) {
    let device = Device::from_bytes(&source_first::file(version)).unwrap();
    let design = r#"fasmpp 1
design "demo" part "part-a"
inst "ff" FF at X0Y0.A.FF {
  ENABLE
}
inst "lut" LUT4 at X1Y0.A {
  INIT[15:0] = 16'h8000
}
inst "sink" FF at X1Y0.A.FF {
}
net "q" {
  outpin "ff" Q
  inpin "lut" I0
  pip X0Y0 Q -> OUT
  pip X1Y0 IN -> I0
}
net "d" {
  outpin "lut" O
  inpin "sink" D
  pip X1Y0 O -> D
}
"#;
    let lines = compile(&fasm::parse_design(design).unwrap(), &device).unwrap();
    assert_eq!(
        fasm::to_text(lines),
        "\
X0Y0.A.FF.ENABLE
X1Y0.A.INIT[15:0] = 16'h8000
# net q
X0Y0.Q.OUT
X1Y0.IN.I0
# net d
"
    );
}

#[fixture]
fn source_first_device() -> Device {
    Device::from_bytes(&source_first::file(FormatVersion::V6)).unwrap()
}

#[rstest]
fn version_2_statement_in_a_version_1_design_is_a_fault(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
) {
    let statements = "mix = MIX_SITE {\n  CLOCK = RISING\n  TABLE.LOW = I0\n}\n\
                      n = 1'b0 ~> mix.I0\nprohibit(TILE/TAP)\n";
    let mut design = fabric.design(statements);
    design.header = None;
    let error = compile(&design, &fabric.device()).unwrap_err();
    let found: Vec<_> = (error.diagnostics.iter())
        .map(|found| (found.line(), found.fault.to_string()))
        .collect();
    let needed = |line, statement| {
        let way_out = "needs FASM++ 2. Give the design a header with that version";
        (Some(line), format!("`{statement}` {way_out}"))
    };
    let expected = [
        needed(4, "SETTING = VALUE"),
        needed(5, "LUT.OUTPUT = FUNCTION"),
        needed(7, "START -> STEP"),
        (
            Some(7),
            "net 'n' has 0 drivers. Give it one driver, which is a pin or a constant".to_owned(),
        ),
        needed(8, "prohibit(...)"),
    ];
    assert_eq!(found, expected);
}

#[rstest]
#[case::none(|net: &mut Net| net.statements.clear(), 0)]
#[case::two_outpins(|net: &mut Net| net.statements.extend(net.statements.clone()), 2)]
#[case::outpin_and_constant(|net: &mut Net| net.constant = Some(Constant::Vcc), 2)]
fn net_without_exactly_one_driver_is_a_fault(
    #[values(
        (device(FormatVersion::V6), "SLICEL at SLICE_X2Y0", "AQ"),
        (source_first_device(), "FF at X0Y0.A.FF", "Q")
    )]
    fabric: (Device, &str, &str),
    #[case] edit: fn(&mut Net),
    #[case] drivers: usize,
) {
    let (device, site, pin) = fabric;
    let text = format!("inst \"i\" {site} {{\n}}\nnet \"n\" {{\n  outpin \"i\" {pin}\n}}\n");
    let mut design = fasm::parse_design(&text).unwrap();
    assert!(compile(&design, &device).is_ok());
    let Item::Net(net) = &mut design.items[1] else {
        panic!("{text}")
    };
    edit(net);
    let expected = format!(
        "line 3: net 'n' has {drivers} drivers. Give it one driver, which is a pin or a constant"
    );
    assert_eq!(compile(&design, &device).unwrap_err().to_string(), expected);
    assert!(occupy(&design, &device).is_err());
}
