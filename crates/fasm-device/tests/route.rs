use fasm_device::{DesignError, Device, RouteSearch, Unroutable, occupy};
use himbaechel_chipdb::chipdb::FormatVersion;
use rstest::{fixture, rstest};

mod common;
use common::{source_first, two_tile};

const INSTANCES: &str =
    "inst \"a\" SLICEL at SLICE_X2Y0 {\n}\ninst \"b\" SLICEL at SLICE_X3Y0 {\n}\n";
const NET: &str = "net \"q\" {\n  outpin \"a\" AQ\n  pip INT_X0Y0 A -> B\n}\n";
const BUFFER: &str = "inst \"buffer\" BUFHCE at BUFHCE_X1Y13 {\n}\n";

#[fixture]
fn device(#[default(FormatVersion::V6)] version: FormatVersion) -> Device {
    Device::from_bytes(&two_tile::file(version)).unwrap()
}

fn routes(
    device: &Device,
    design: &str,
    (source, sink): ((&str, &str), (&str, &str)),
    max_pips: usize,
) -> Result<Vec<Vec<String>>, Unroutable> {
    let node = |(tile, wire)| device.node(device.wire(device.tile(tile).unwrap(), wire).unwrap());
    let occupancy = occupy(&fasm::parse_design(design).unwrap(), device).unwrap();
    let search = RouteSearch::new(node(source), node(sink), &occupancy, max_pips)?;
    let mut routes: Vec<Vec<String>> = search
        .routes()
        .map(|route| {
            route
                .into_iter()
                .map(|pip| device.pip_name(pip).to_string())
                .collect()
        })
        .collect();
    routes.sort();
    Ok(routes)
}

fn in_int<'n>((source, sink): (&'n str, &'n str)) -> ((&'n str, &'n str), (&'n str, &'n str)) {
    (("INT_X0Y0", source), ("INT_X0Y0", sink))
}

#[rstest]
#[case::one_pip("", ("A", "C"), vec![vec!["INT_X0Y0 A -> C"]])]
#[case::through_a_site(
    "",
    ("LUT_OUT", "SPINE"),
    vec![vec!["INT_X0Y0 LUT_OUT -> CLK_IN", "INT_X0Y0 CLK_IN -> CLK_OUT", "INT_X0Y0 CLK_OUT -> SPINE"]],
)]
#[case::from_anywhere_on_the_net(
    &format!("{INSTANCES}{NET}"),
    ("A", "C"),
    vec![vec!["INT_X0Y0 A -> C"], vec!["INT_X0Y0 B -> C"]],
)]
fn routes_with_the_fewest_pips(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] design: &str,
    #[case] ends: (&str, &str),
    #[case] expected: Vec<Vec<&str>>,
) {
    assert_eq!(routes(&device, design, in_int(ends), 10).unwrap(), expected);
}

#[rstest]
#[case::too_long("", ("LUT_OUT", "SPINE"), 2, "no route has 2 PIPs or fewer. PIPs that need features in other tiles are not searched")]
#[case::no_way("", ("SPINE", "A"), 10, "no route has 10 PIPs or fewer. PIPs that need features in other tiles are not searched")]
#[case::occupied_site(BUFFER, ("LUT_OUT", "SPINE"), 10, "no route has 10 PIPs or fewer. PIPs that need features in other tiles are not searched")]
#[case::already_reached(&format!("{INSTANCES}{NET}"), ("A", "B"), 10, "the net already reaches the sink")]
#[case::driven_sink("INT_X0Y0.B.GND\n", ("A", "B"), 10, "INT_X0Y0.B.GND already drives the sink")]
fn unroutable_sink_is_rejected(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] design: &str,
    #[case] ends: (&str, &str),
    #[case] max_pips: usize,
    #[case] fault: &str,
) {
    assert_eq!(
        routes(&device, design, in_int(ends), max_pips)
            .unwrap_err()
            .to_string(),
        fault
    );
}

#[rstest]
fn pip_that_needs_other_tiles_is_not_searched(
    #[values(FormatVersion::V6, FormatVersion::V9)] version: FormatVersion,
) {
    let device = Device::from_bytes(&source_first::file(version)).unwrap();
    let tile = device.tile("X0Y0").unwrap();
    let wire = |name| device.wire(tile, name).unwrap();
    let pip = device.pip(wire("SPINE"), wire("CLK")).unwrap();
    assert!(device.needs_other_tiles(pip));
    let fault = routes(&device, "", (("X0Y0", "SPINE"), ("X0Y0", "CLK")), 10).unwrap_err();
    assert_eq!(fault, Unroutable::TooLong { max_pips: 10 });
}

#[rstest]
fn route_crosses_tiles_of_a_source_first_fabric(
    #[values(FormatVersion::V6, FormatVersion::V9)] version: FormatVersion,
) {
    let device = Device::from_bytes(&source_first::file(version)).unwrap();
    assert_eq!(
        routes(&device, "", (("X0Y0", "Q"), ("X1Y0", "I0")), 10).unwrap(),
        [["X0Y0 Q -> OUT", "X1Y0 IN -> I0"]]
    );
}

#[rstest]
fn design_with_a_wrong_name_is_not_searched(device: Device) {
    let design = fasm::parse_design("net \"n\" gnd {\n  pip INT_X0Y0 A -> TYPO\n}\n").unwrap();
    let Err(DesignError { diagnostics }) = occupy(&design, &device) else {
        panic!("occupy accepted a wire that the device lacks");
    };
    assert!(diagnostics[0].fault.to_string().contains("no wire 'TYPO'"));
}
