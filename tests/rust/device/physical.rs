use fasmpp::{Header, Pin};
use fasmpp_assemble::{NetDriver, PhysicalCell, PhysicalNet, PhysicalNetlist, assemble, compile};
use fasmpp_elaborate::write_design;
use himbaechel_chipdb::chipdb::FormatVersion;
use himbaechel_device::{Constant, Device};
use rstest::rstest;

use crate::support::devices::device;
use crate::support::names::{TWO_TILE, codes};

fn cell(device: &Device, name: &str, site: &str, lines: &str) -> PhysicalCell {
    PhysicalCell {
        name: name.to_owned(),
        site: device.site(site).unwrap(),
        lines: fasm::parse(lines).unwrap(),
    }
}

fn pin(text: &str) -> Pin {
    let (instance, name) = text.rsplit_once('.').unwrap();
    Pin {
        instance: instance.to_owned(),
        name: name.to_owned(),
    }
}

/// The net `n`. Each of `pips` is `SOURCE>DESTINATION` in `INT_X0Y0`.
fn net(device: &Device, driver: &str, sinks: &[&str], pips: &[&str]) -> PhysicalNet {
    let tile = device.tile("INT_X0Y0").unwrap();
    let pip = |pip: &&str| {
        let (source, destination) = pip.split_once('>').unwrap();
        let [source, destination] =
            [source, destination].map(|wire| device.wire(tile, wire).unwrap());
        device.pip(source, destination).unwrap()
    };
    PhysicalNet {
        name: "n".to_owned(),
        driver: match driver {
            "1'b0" => NetDriver::Constant(Constant::Gnd),
            _ => NetDriver::Pin(pin(driver)),
        },
        sinks: sinks.iter().map(|sink| pin(sink)).collect(),
        pips: pips.iter().map(pip).collect(),
    }
}

/// Four cells, where `ff` has `lines`, with `nets` and a line of plain FASM.
fn netlist(device: &Device, lines: &str, nets: Vec<PhysicalNet>) -> PhysicalNetlist {
    PhysicalNetlist {
        header: Header {
            name: "d".to_owned(),
            part: "part-1".to_owned(),
            span: None,
        },
        cells: vec![
            cell(device, "ff", "SLICE_X2Y0", lines),
            cell(device, "lut$1", "SLICE_X3Y0", "ALUT.INIT[0]"),
            cell(device, "pad", "PAD_X0Y0", "FAST"),
            cell(device, "mix", "MIX_X0Y0", "INIT[7:0] = 8'h2D"),
        ],
        nets,
        lines: fasm::parse("INT_X0Y0.CLOCK.RISING").unwrap(),
    }
}

#[rstest]
#[case::pin(
    "ff.AQ",
    &["lut$1.AX"],
    &["B>C", "A>B"],
    "n = ff.AQ -> INT_X0Y0/B -> `lut$1`.AX",
    "INT_X0Y0.B.A\nINT_X0Y0.C.B\n"
)]
#[case::constant(
    "1'b0",
    &["lut$1.A2"],
    &["GND>LUT_IN2"],
    "n = 1'b0 -> INT_X0Y0/LUT_IN2 -> `lut$1`.A2",
    "INT_X0Y0.LUT_IN2.GND\n"
)]
#[case::several_sinks(
    "pad.Z",
    &["pad.D", "mix.I"],
    &["PAD_OUT>TWIN0", "TWIN0>MEET", "TWIN0>TAP"],
    "n = [pad.Z -> INT_X0Y0/TWIN0 -> MEET -> pad.D, INT_X0Y0/TWIN0 -> TAP -> mix.I]",
    "INT_X0Y0.MEET.TWIN0\nINT_X0Y0.TAP.TWIN0\n"
)]
#[case::driver_alone("ff.AQ", &[], &[], "n = ff.AQ -> INT_X0Y0/A", "")]
fn a_netlist_becomes_a_design_with_its_features(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] driver: &str,
    #[case] sinks: &[&str],
    #[case] pips: &[&str],
    #[case] path: &str,
    #[case] features: &str,
) {
    let nets = vec![net(&device, driver, sinks, pips)];
    let design = assemble(netlist(&device, "AFF.ZINI", nets), &device).unwrap();
    let text = TWO_TILE.written(&design);
    let expected = format!(
        "ff = SLICE_X2Y0 {{\n  AFF.ZINI = ON\n}}\n\
         `lut$1` = SLICE_X3Y0 {{\n  ALUT.INIT[0]\n}}\n\
         pad = PAD_X0Y0 {{\n  SPEED = FAST\n}}\n\
         mix = MIX_X0Y0 {{\n  TABLE = 8'h2D\n}}\n\n\
         INT_X0Y0.CLOCK.RISING\n\n\
         {path}\n"
    );
    assert_eq!(text, expected);
    assert_eq!(write_design(&design, &device).unwrap().renamed, []);
    let compiled = compile(&TWO_TILE.design(&text), &device).unwrap();
    let features = format!(
        "INT_X0Y0.SLICEL_X0.AFF.ZINI\n\
         INT_X0Y0.SLICEL_X1.ALUT.INIT[0]\n\
         INT_X0Y0.PAD_Y0.FAST\n\
         INT_X0Y0.MIX_Y0.INIT[7:0] = 8'h2D\n\
         INT_X0Y0.CLOCK.RISING\n\
         {features}"
    );
    assert_eq!(
        fasm::to_canonical_text(&compiled),
        fasm::to_canonical_text(fasm::parse(&features).unwrap())
    );
}

#[rstest]
#[case::unknown_feature("NOPE", "ff.AQ", &[], &[], "unknown-feature")]
#[case::unknown_driver_pin("", "ff.NOPE", &["lut$1.AX"], &["A>B", "B>C"], "unknown-pin")]
#[case::unknown_sink_pin("", "ff.AQ", &["lut$1.NOPE"], &["A>B"], "unknown-pin")]
#[case::unknown_cell("", "ff.AQ", &["SLICE_X3Y0.AX"], &["A>B", "B>C"], "unknown-instance")]
#[case::unreached_sink("", "ff.AQ", &["lut$1.AX"], &["A>B"], "unreached-sink")]
#[case::unreached_sink_of_a_constant("", "1'b0", &["lut$1.A2"], &[], "unreached-sink")]
#[case::unreached_pip("", "ff.AQ", &["lut$1.AX"], &["A>C", "TWIN0>TAP"], "unreached-pip")]
#[case::two_drivers_of_a_wire("", "ff.AQ", &["lut$1.AX"], &["A>C", "A>B", "B>C"], "second-driver")]
fn a_netlist_with_a_fault_is_an_error(
    device: Device,
    #[case] lines: &str,
    #[case] driver: &str,
    #[case] sinks: &[&str],
    #[case] pips: &[&str],
    #[case] code: &str,
) {
    let nets = vec![net(&device, driver, sinks, pips)];
    let error = assemble(netlist(&device, lines, nets), &device).unwrap_err();
    assert_eq!(codes(&error), [code]);
}

#[rstest]
#[case::two_cells_on_a_site("other", "SLICE_X2Y0", "part-1", "site-taken")]
#[case::two_cells_with_a_name("ff", "TIEOFF_X0Y0", "part-1", "placed-twice")]
#[case::part_of_another_device("other", "TIEOFF_X0Y0", "part-2", "wrong-part")]
fn a_placement_with_a_fault_is_an_error(
    device: Device,
    #[case] name: &str,
    #[case] site: &str,
    #[case] part: &str,
    #[case] code: &str,
) {
    let mut netlist = netlist(&device, "", vec![]);
    netlist.header.part = part.to_owned();
    netlist.cells.push(cell(&device, name, site, ""));
    let error = assemble(netlist, &device).unwrap_err();
    assert_eq!(codes(&error), [code]);
}
