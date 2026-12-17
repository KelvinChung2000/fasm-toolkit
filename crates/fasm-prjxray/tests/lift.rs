use fasm_device::{LiftError, LiftWarning, lift};
use fasm_prjxray::PrjxrayDevice;
use rstest::{fixture, rstest};
use std::path::Path;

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
fn device() -> PrjxrayDevice {
    let database = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/two-tile");
    PrjxrayDevice::load(&database, "part-1").unwrap()
}

#[rstest]
fn nextpnr_fasm_becomes_instances_and_nets(device: PrjxrayDevice) {
    let lifted = lift(&fasm::parse(FASM).unwrap(), &device, "top").unwrap();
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
#[case::no_driver("INT_X0Y0.LONG1.LONG0\n", &["INT_X0Y0.LONG1.LONG0"], 1)]
#[case::loop_(
    "INT_X0Y0.LONG1.LONG0\nINT_X0Y0.LONG0.LONG1\n",
    &["INT_X0Y0.LONG1.LONG0", "INT_X0Y0.LONG0.LONG1"],
    2,
)]
fn routing_group(
    device: PrjxrayDevice,
    #[case] features: &str,
    #[case] statements: &[&str],
    #[case] undriven_pips: usize,
) {
    let lines = fasm::parse(&format!("# routing for net n\n{features}")).unwrap();
    let lifted = lift(&lines, &device, "top").unwrap();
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
fn fasm_without_net_comments_is_rejected(device: PrjxrayDevice) {
    let lines = fasm::parse("INT_X0Y0.B.A\n").unwrap();
    assert_eq!(lift(&lines, &device, "top").unwrap_err(), LiftError::NoNets);
}
