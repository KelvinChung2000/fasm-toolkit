use fasm::{Item, NetStatementKind};
use fasm_device::{Routing, diagnose};
use rstest::rstest;

mod common;
use common::names::{COLUMN, Names, ROW, SOURCE_FIRST, TWO_TILE, anchored, mix, net};

#[rstest]
#[case::nothing(mix("attr CLOCK = RISING"), &[])]
#[case::gap(net("route \"pad\" Z ~> TILE MEET"), &["open-gap"])]
#[case::gap_and_fault(
    mix("attr CLOCK = BLUE") + &net("route \"pad\" Z ~> TILE MEET"),
    &["unknown-option", "open-gap"]
)]
#[case::fault_in_the_body(net("outpin \"pad\" Z\ninpin \"pad\" D\npip TILE PAD_OUT -> TWIN0"), &["unreached-sink"])]
#[case::pin_without_a_path(net("outpin \"pad\" Z\ninpin \"pad\" D"), &["open-gap"])]
#[case::unknown_driver(net("inpin \"pad\" D\noutpin \"typo\" Z"), &["unknown-instance"])]
#[case::unknown_pin(net("outpin \"pad\" Z\ninpin \"typo\" D"), &["unknown-instance"])]
fn every_fault_is_found(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: String,
    #[case] codes: &[&str],
) {
    let found = diagnose(&fabric.design(&statements), &fabric.device());
    let found: Vec<_> = found.iter().map(|found| found.fault.code()).collect();
    assert_eq!(found, codes);
}

/// `compile` has to close the chain first, so it does not get to the other fault.
#[rstest]
fn a_fault_behind_an_open_chain_is_found(#[values(COLUMN, ROW)] fabric: Names) {
    let ends = "net \"i\" port \"i\" at \"a\" I0 {\n}\nnet \"o\" port \"o\" at \"a\" O {\n}";
    let statements = anchored(ends)
        + "place \"m\" as \"u\" at MIX2, MIX4\nchain \"u\" o -> i\n\
           inst \"p\" PAD at PAD1 {\nattr CLOCK = BLUE\n}\n\
           net \"in\" {\nroute \"p\" Z ~> port \"u[0]\" \"i\"\n}\n";
    let found = diagnose(&fabric.design(&statements), &fabric.device());
    let codes: Vec<_> = found.iter().map(|found| found.fault.code()).collect();
    assert_eq!(codes, ["open-chain", "unknown-option", "open-gap"]);
}

#[rstest]
#[case::lines_only("TILE.CLOCK.RISING\n", &[])]
#[case::with_an_instance("inst \"mix\" MIX at MIX_SITE {\n}\n", &["no-header"])]
fn a_text_without_a_header_is_plain_fasm(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] text: &str,
    #[case] codes: &[&str],
) {
    let design = fasm::parse_design(&fabric.fill(text)).unwrap();
    let found = diagnose(&design, &fabric.device());
    let found: Vec<_> = found.iter().map(|found| found.fault.code()).collect();
    assert_eq!(found, codes);
}

#[rstest]
#[case::after_a_pin("\"pad\" Z -> TILE TWIN0", 0, &["TILE TWIN0", "TILE TAP", "\"mix\" I"])]
#[case::after_a_wire(
    "\"pad\" Z -> TILE TWIN0 -> TAP",
    1,
    &["MEET", "TAP", "\"pad\" D", "\"mix\" I"]
)]
#[case::through_a_site("\"pad\" Z -> TILE TAP -> through MIX_SITE I O", 1, &["through MIX_SITE I O", "\"mix\" I"])]
#[case::after_a_constant("vcc -> TILE MEET", 0, &[])]
#[case::after_a_fault("\"none\" Z -> TILE TWIN0", 0, &[])]
fn next_steps_are_those_that_compile_takes(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] route: &str,
    #[case] hops: usize,
    #[case] expected: &[&str],
) {
    let device = fabric.device();
    let statements = mix("") + &net(&format!("route {route}"));
    let design = fabric.design(&statements);
    let instances = || {
        design.items.iter().filter_map(|item| match item {
            Item::Instance(instance) => Some(instance),
            _ => None,
        })
    };
    let Some(Item::Net(net)) = design.items.last() else {
        panic!("the last item is the net");
    };
    let Some(NetStatementKind::Route(route)) = &net.statements[0].kind else {
        panic!("the net has a route");
    };
    let routing = Routing::new(&device, instances());
    let steps = routing.next_steps(&route.start, &route.hops[..hops]);
    let found: Vec<_> = steps.iter().map(|step| step.step.to_string()).collect();
    let expected: Vec<_> = expected.iter().map(|step| fabric.fill(step)).collect();
    assert_eq!(found, expected);
    let known = routing.pips(route, hops);
    let taken = steps.iter().find(|step| step.step == route.hops[hops].step);
    if let Some(taken) = taken {
        assert_eq!(Some(&taken.pips), known.as_ref());
    }
}
