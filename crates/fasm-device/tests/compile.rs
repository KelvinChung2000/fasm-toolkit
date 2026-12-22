use fasm::{Design, Driver, Header, Instance, Item, Net, Pin, Pip, PipName};
use fasm_device::{DesignError, Device, compile};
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
fn device() -> Device {
    Device::from_bytes(&two_tile::file()).unwrap()
}

fn faults(device: &Device, text: &str) -> DesignError {
    compile(&fasm::parse_design(text).unwrap(), device).unwrap_err()
}

fn edited(old: &str, new: &str) -> String {
    assert!(DESIGN.contains(old), "{old}");
    DESIGN.replacen(old, new, 1)
}

#[rstest]
fn design_compiles_to_fasm(device: Device) {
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
    device: Device,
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
    let device = Device::from_bytes(&source_first::file()).unwrap();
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
fn suggestions_would_compile(device: Device, #[case] text: &str, #[case] suggestions: &[&str]) {
    let error = faults(&device, text);
    let found: Vec<_> = (error.diagnostics.iter())
        .flat_map(|diagnostic| diagnostic.fault.suggestions())
        .map(ToString::to_string)
        .collect();
    assert_eq!(found, suggestions);
}

fn instance(name: &str, site_type: &str, site: &str, features: &str) -> Item {
    Item::Instance(Instance {
        name: name.to_owned(),
        site_type: site_type.to_owned(),
        site: site.to_owned(),
        lines: fasm::parse(features).unwrap(),
        span: None,
    })
}

fn pin((instance, name): (&str, &str)) -> Pin {
    Pin {
        instance: instance.to_owned(),
        name: name.to_owned(),
        span: None,
    }
}

fn net(name: &str, driver: (&str, &str), sink: (&str, &str), pips: &[(&str, &str, &str)]) -> Item {
    Item::Net(Net {
        name: name.to_owned(),
        driver: Driver::Pin(pin(driver)),
        sinks: vec![pin(sink)],
        pips: pips
            .iter()
            .map(|&(tile, source, destination)| Pip {
                name: PipName {
                    tile: tile.to_owned(),
                    source: source.to_owned(),
                    destination: destination.to_owned(),
                },
                span: None,
            })
            .collect(),
        span: None,
    })
}

#[test]
fn design_on_a_source_first_fabric_compiles_to_fasm() {
    let device = Device::from_bytes(&source_first::file()).unwrap();
    let design = Design {
        header: Some(Header {
            name: "demo".to_owned(),
            part: "part-a".to_owned(),
        }),
        items: vec![
            instance("ff", "FF", "X0Y0.A.FF", "ENABLE\n"),
            instance("lut", "LUT4", "X1Y0.A", "INIT[15:0] = 16'h8000\n"),
            instance("sink", "FF", "X1Y0.A.FF", ""),
            net(
                "q",
                ("ff", "Q"),
                ("lut", "I0"),
                &[("X0Y0", "Q", "OUT"), ("X1Y0", "IN", "I0")],
            ),
            net("d", ("lut", "O"), ("sink", "D"), &[("X1Y0", "O", "D")]),
        ],
    };
    assert_eq!(
        fasm::to_text(compile(&design, &device).unwrap()),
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
