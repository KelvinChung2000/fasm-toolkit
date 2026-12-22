use fasm::{Constant, Item, Net};
use fasm_device::{DesignError, Device, compile, occupy};
use himbaechel_chipdb::chipdb::FormatVersion;
use rstest::{fixture, rstest};

mod common;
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
    "the design targets other, but the device is part-1"
)]
#[case::plain_feature(
    "LUT.INIT[0]",
    "LUT.TYPO",
    "tile type INT has no feature 'LUT.TYPO' (from INT_X0Y0.LUT.TYPO)"
)]
#[case::instance_feature(
    "  AFF.ZINI",
    "  AFF.TYPO",
    "line 4: tile type INT has no feature 'SLICEL_X0.AFF.TYPO' (from INT_X0Y0.SLICEL_X0.AFF.TYPO)"
)]
#[case::site(
    "SLICE_X2Y0",
    "SLICE_X9Y9",
    "line 4: the device has no site 'SLICE_X9Y9'"
)]
#[case::site_type(
    "SLICEL at SLICE_X2Y0",
    "SLICEM at SLICE_X2Y0",
    "line 4: site SLICE_X2Y0 is a SLICEL, not a SLICEM"
)]
#[case::site_taken(
    "SLICE_X3Y0",
    "SLICE_X2Y0",
    "line 7: site SLICE_X2Y0 already holds 'ff'"
)]
#[case::placed_twice("inst \"lut\"", "inst \"ff\"", "line 7: instance 'ff' is placed twice")]
#[case::unknown_instance(
    "inpin \"lut\"",
    "inpin \"typo\"",
    "line 12: no instance is called 'typo'"
)]
#[case::second_driver(
    "inpin",
    "pip INT_X0Y0 VCC -> B\n  inpin",
    "line 14: PIP INT_X0Y0 A -> B of net 'q' drives a wire that PIP INT_X0Y0 VCC -> B of net 'q' already drives"
)]
#[case::missing_pip(
    "  pip INT_X0Y0 A -> B\n",
    "",
    "line 13: net 'q' does not reach PIP INT_X0Y0 B -> C. To connect it, add pip INT_X0Y0 A -> B"
)]
#[case::reversed_pip(
    "A -> B",
    "B -> A",
    "line 13: the device has no PIP from INT_X0Y0/B to INT_X0Y0/A"
)]
#[case::through_used_site(
    "LUT_OUT -> CLK_IN",
    "LUT_IN -> LUT_OUT",
    "line 18: PIP INT_X0Y0 LUT_IN -> LUT_OUT passes through the site of 'lut'"
)]
fn faulty_design_does_not_compile(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] old: &str,
    #[case] new: &str,
    #[case] fault: &str,
) {
    let text = faults(&device, &edited(old, new)).to_string();
    assert!(text.contains(fault), "{text}");
}

#[rstest]
#[case::first("part-a", None)]
#[case::second("part-b", None)]
#[case::unknown(
    "other",
    Some("the design targets other, but the device serves part-a, part-b")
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
    assert_eq!(lines, [Some(4), Some(12)]);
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

const VERSION_2_FAULT: &str = "FASM++ 2 does not compile yet. Write the design as FASM++ 1, with \
                               `outpin`, `inpin` and `pip` in nets and FASM features in instances";

#[rstest]
#[case::two_tile(
    device(FormatVersion::V6),
    "part \"part-1\"\ninst \"i\" SLICEL at SLICE_X2Y0 {\n  attr TYPO = 1\n  lut TYPO O = A1\n}\n"
)]
#[case::source_first(
    source_first_device(),
    "part \"part-a\"\nnet \"n\" {\n  route X0Y0 TYPO -> TYPO\n}\nX0Y0.TYPO\n"
)]
#[case::other_part(source_first_device(), "part \"typo\"\n")]
fn version_2_is_one_fault(#[case] device: Device, #[case] text: &str) {
    let text = format!("fasmpp 2\ndesign \"d\" {text}");
    let design = fasm::parse_design(&text).unwrap();
    let compiled = compile(&design, &device).unwrap_err();
    assert_eq!(compiled.to_string(), VERSION_2_FAULT);
    assert_eq!(occupy(&design, &device).err(), Some(compiled));
}

#[rstest]
#[case::two_tile(device(FormatVersion::V6), "SLICEL at SLICE_X2Y0")]
#[case::source_first(source_first_device(), "FF at X0Y0.A.FF")]
fn version_2_statement_in_a_version_1_design_is_a_fault(
    #[case] device: Device,
    #[case] site: &str,
) {
    let mut design = fasm::parse_design(&format!(
        "fasmpp 2\ndesign \"d\" part \"p\"\ninst \"i\" {site} {{\n  attr A = B\n  \
         lut A O = A1\n}}\nnet \"n\" gnd {{\n  route gnd -> T A\n}}\n"
    ))
    .unwrap();
    design.header = None;
    let error = compile(&design, &device).unwrap_err();
    let expected = [4, 5, 8].map(|line| format!("line {line}: {VERSION_2_FAULT}"));
    assert_eq!(error.to_string(), expected.join("\n"));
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
        "line 3: net 'n' has {drivers} drivers. Give it one outpin, or make it a gnd or vcc net"
    );
    assert_eq!(compile(&design, &device).unwrap_err().to_string(), expected);
    assert!(occupy(&design, &device).is_err());
}
