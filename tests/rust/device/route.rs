use fasmpp::{Design, Item, NetStatementKind, Step};
use fasmpp_assemble::{Unroutable, occupy};
use fasmpp_elaborate::DesignError;
use himbaechel_chipdb::chipdb::FormatVersion;
use himbaechel_device::{Device, NodeId, PipId, RouteSearch, SearchError, WholeDevice};
use rstest::rstest;

use crate::support::devices::{device, source_first_device};
use crate::support::names::TWO_TILE;

fn node(device: &Device, (tile, wire): (&str, &str)) -> NodeId {
    device.node(device.wire(device.tile(tile).unwrap(), wire).unwrap())
}

fn names(device: &Device, routes: impl Iterator<Item = Vec<PipId>>) -> Vec<Vec<String>> {
    let name = |pip| device.pip_name(pip).to_string();
    let mut routes: Vec<Vec<String>> = routes
        .map(|route| route.into_iter().map(name).collect())
        .collect();
    routes.sort();
    routes
}

const NET: &str = "a = SLICE_X2Y0 {}\nb = SLICE_X3Y0 {}\nq = a.AQ -> INT_X0Y0/B\n";
const BUFFER: &str = "buffer = BUFHCE_X1Y13 {}\n";

fn routes(
    device: &Device,
    design: &Design,
    (source, sink): ((&str, &str), (&str, &str)),
    max_pips: usize,
) -> Result<Vec<Vec<String>>, Unroutable> {
    let occupancy = occupy(design, device).unwrap();
    let search = occupancy.search(node(device, source), node(device, sink), max_pips)?;
    Ok(names(device, search.routes()))
}

fn in_int<'n>((source, sink): (&'n str, &'n str)) -> ((&'n str, &'n str), (&'n str, &'n str)) {
    (("INT_X0Y0", source), ("INT_X0Y0", sink))
}

#[rstest]
#[case::one_pip("", ("A", "C"), vec![vec!["INT_X0Y0/A -> C"]])]
#[case::through_a_site(
    "",
    ("LUT_OUT", "SPINE"),
    vec![vec!["INT_X0Y0/LUT_OUT -> CLK_IN", "INT_X0Y0/CLK_IN -> CLK_OUT", "INT_X0Y0/CLK_OUT -> SPINE"]],
)]
#[case::from_anywhere_on_the_net(
    NET,
    ("A", "C"),
    vec![vec!["INT_X0Y0/A -> C"], vec!["INT_X0Y0/B -> C"]],
)]
fn routes_with_the_fewest_pips(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] design: &str,
    #[case] ends: (&str, &str),
    #[case] expected: Vec<Vec<&str>>,
) {
    let design = TWO_TILE.design(design);
    assert_eq!(
        routes(&device, &design, in_int(ends), 10).unwrap(),
        expected
    );
}

#[rstest]
#[case::found("SPINE", 3, Ok(vec![vec!["INT_X0Y0/LUT_OUT -> CLK_IN", "INT_X0Y0/CLK_IN -> CLK_OUT", "INT_X0Y0/CLK_OUT -> SPINE"]]))]
#[case::too_long("SPINE", 2, Err(SearchError::TooLong { max_pips: 2 }))]
#[case::the_same_node("LUT_OUT", 3, Err(SearchError::AlreadyReached))]
fn whole_device_is_searched_without_a_design(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] sink: &str,
    #[case] max_pips: usize,
    #[case] expected: Result<Vec<Vec<&str>>, SearchError>,
) {
    let [source, sink] = ["LUT_OUT", sink].map(|wire| node(&device, ("INT_X0Y0", wire)));
    let search = RouteSearch::new(WholeDevice(&device), &[source], sink, max_pips);
    let found = search.map(|search| names(&device, search.routes()));
    let expected = expected.map(|routes| {
        let routes = routes.into_iter();
        routes
            .map(|route| route.into_iter().map(String::from).collect())
            .collect()
    });
    assert_eq!(found, expected);
}

#[rstest]
#[case::too_long("", ("LUT_OUT", "SPINE"), 2, "no route has 2 PIPs or fewer. PIPs that need features in other tiles are not searched")]
#[case::no_way("", ("SPINE", "A"), 10, "no route has 10 PIPs or fewer. PIPs that need features in other tiles are not searched")]
#[case::occupied_site(BUFFER, ("LUT_OUT", "SPINE"), 10, "no route has 10 PIPs or fewer. PIPs that need features in other tiles are not searched")]
#[case::already_reached(NET, ("A", "B"), 10, "the net already reaches the sink")]
#[case::driven_sink("INT_X0Y0.B.GND\n", ("A", "B"), 10, "INT_X0Y0.B.GND already drives the sink")]
fn unroutable_sink_is_rejected(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
    #[case] design: &str,
    #[case] ends: (&str, &str),
    #[case] max_pips: usize,
    #[case] fault: &str,
) {
    assert_eq!(
        routes(&device, &TWO_TILE.design(design), in_int(ends), max_pips)
            .unwrap_err()
            .to_string(),
        fault
    );
}

#[rstest]
fn pip_that_needs_other_tiles_is_not_searched(
    #[values(FormatVersion::V6, FormatVersion::V9)] version: FormatVersion,
) {
    let device = source_first_device(version);
    let tile = device.tile("X0Y0").unwrap();
    let wire = |name| device.wire(tile, name).unwrap();
    let pip = device.pip(wire("SPINE"), wire("CLK")).unwrap();
    assert!(device.needs_other_tiles(pip));
    let fault = routes(
        &device,
        &Design::default(),
        (("X0Y0", "SPINE"), ("X0Y0", "CLK")),
        10,
    )
    .unwrap_err();
    assert_eq!(fault, SearchError::TooLong { max_pips: 10 }.into());
}

#[rstest]
fn route_crosses_tiles_of_a_source_first_fabric(
    #[values(FormatVersion::V6, FormatVersion::V9)] version: FormatVersion,
) {
    let device = source_first_device(version);
    assert_eq!(
        routes(
            &device,
            &Design::default(),
            (("X0Y0", "Q"), ("X1Y0", "I0")),
            10
        )
        .unwrap(),
        [["X0Y0/Q -> OUT", "X1Y0/IN -> I0"]]
    );
}

#[rstest]
fn design_with_a_wrong_name_is_not_searched(device: Device) {
    let mut design = TWO_TILE.design("n = 1'b0 -> INT_X0Y0/B\n");
    let Item::Net(net) = &mut design.items[0] else {
        panic!("{design:?}")
    };
    let NetStatementKind::Route(route) = &mut net.statements[0].kind else {
        panic!("{design:?}")
    };
    route.hops[0].step = Step::Wire {
        tile: Some("INT_X0Y0".to_owned()),
        wire: "TYPO".to_owned(),
    };
    let Err(DesignError { diagnostics }) = occupy(&design, &device) else {
        panic!("occupy accepted a wire that the device lacks");
    };
    assert!(diagnostics[0].fault.to_string().contains("no wire 'TYPO'"));
}
