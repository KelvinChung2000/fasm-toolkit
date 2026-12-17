use fasm_device::{DesignError, RouteSearch, Routing, Unroutable, occupy};
use fasm_prjxray::PrjxrayDevice;
use rstest::{fixture, rstest};

mod common;
use common::{database, edited_database};

const INSTANCES: &str =
    "inst \"a\" SLICEL at SLICE_X2Y0 {\n}\ninst \"b\" SLICEL at SLICE_X3Y0 {\n}\n";
const NET: &str = "net \"q\" {\n  outpin \"a\" AQ\n  pip INT_X0Y0 A -> B\n}\n";
const BUFFER: &str = "inst \"buffer\" BUFHCE at BUFHCE_X1Y13 {\n}\n";

#[fixture]
fn device() -> PrjxrayDevice {
    PrjxrayDevice::load(&database(), "part-1").unwrap()
}

fn routes(
    device: &PrjxrayDevice,
    design: &str,
    (source, sink): (&str, &str),
    max_pips: usize,
) -> Result<Vec<Vec<String>>, Unroutable> {
    let node = |name| device.node(device.wire(device.tile("INT_X0Y0").unwrap(), name).unwrap());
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
    device: PrjxrayDevice,
    #[case] design: &str,
    #[case] ends: (&str, &str),
    #[case] expected: Vec<Vec<&str>>,
) {
    assert_eq!(routes(&device, design, ends, 10).unwrap(), expected);
}

#[rstest]
#[case::too_long("", ("LUT_OUT", "SPINE"), 2, "no route outside the clock network has 2 PIPs or fewer")]
#[case::no_way("", ("SPINE", "A"), 10, "no route outside the clock network has 10 PIPs or fewer")]
#[case::occupied_site(BUFFER, ("LUT_OUT", "SPINE"), 10, "no route outside the clock network has 10 PIPs or fewer")]
#[case::already_reached(&format!("{INSTANCES}{NET}"), ("A", "B"), 10, "the net already reaches the sink")]
#[case::driven_sink("INT_X0Y0.B.GND\n", ("A", "B"), 10, "INT_X0Y0.B.GND already drives the sink")]
fn unroutable_sink_is_rejected(
    device: PrjxrayDevice,
    #[case] design: &str,
    #[case] ends: (&str, &str),
    #[case] max_pips: usize,
    #[case] fault: &str,
) {
    assert_eq!(
        routes(&device, design, ends, max_pips)
            .unwrap_err()
            .to_string(),
        fault
    );
}

#[test]
fn clock_tiles_are_not_searched() {
    let copy = edited_database(|path, text| {
        let name = path
            .to_str()
            .unwrap()
            .replace("INT", "CLK_INT")
            .replace("int", "clk_int");
        let text = format!("\n{text}")
            .replace("\"INT\"", "\"CLK_INT\"")
            .replace("\nINT.", "\nCLK_INT.");
        (name.into(), text[1..].to_string())
    });
    let device = PrjxrayDevice::load(copy.path(), "part-1").unwrap();
    let fault = routes(&device, "", ("A", "C"), 10).unwrap_err();
    assert_eq!(fault, Unroutable::TooLong { max_pips: 10 });
}

#[rstest]
fn design_with_a_wrong_name_is_not_searched(device: PrjxrayDevice) {
    let design = fasm::parse_design("net \"n\" gnd {\n  pip INT_X0Y0 A -> TYPO\n}\n").unwrap();
    let Err(DesignError { diagnostics }) = occupy(&design, &device) else {
        panic!("occupy accepted a wire that the device lacks");
    };
    assert!(diagnostics[0].fault.to_string().contains("no wire 'TYPO'"));
}
