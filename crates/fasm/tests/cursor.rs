use fasm::{NetStatementKind, Route, Wanted, names, opened_instance, wanted};
use rstest::rstest;

/// `route` with the steps in `text`.
fn route(text: &str) -> Route {
    let text = format!("fasmpp 2\ndesign \"d\" part \"p\"\nnet \"n\" {{\nroute {text}\n}}\n");
    let design = fasm::parse_design(&text).unwrap();
    let Some(fasm::Item::Net(net)) = design.items.into_iter().next() else {
        panic!("the design has a net");
    };
    match net.statements.into_iter().next().unwrap().kind {
        Some(NetStatementKind::Route(route)) => route,
        kind => panic!("{kind:?} is not a route"),
    }
}

fn step(text: &str) -> Wanted {
    let Route { start, mut hops } = route(&format!("{text} -> TILE LAST"));
    hops.pop();
    Wanted::Step { start, hops }
}

fn pin(instance: &str) -> Wanted {
    let instance = instance.to_owned();
    Wanted::Pin { instance }
}

#[rstest]
#[case::site("  inst \"a\" MIX at ", "X0.Y", Wanted::Site { site_type: "MIX".to_owned() })]
#[case::copy_site("place \"m\" as \"u\" at ", "X", Wanted::CopySite { macro_name: "m".to_owned() })]
#[case::second_copy_site(
    "place \"m\" as \"u\" at A.B, ",
    "",
    Wanted::CopySite { macro_name: "m".to_owned() }
)]
#[case::setting("  attr ", "CLO", Wanted::Setting)]
#[case::dotted_setting("  attr ", "A.B", Wanted::Setting)]
#[case::setting_value("attr A.B = ", "\"1.", Wanted::SettingValue { setting: "A.B".to_owned() })]
#[case::outpin("  outpin \"a\" ", "O", pin("a"))]
#[case::inpin("inpin \"a\\\"b\" ", "", pin("a\"b"))]
#[case::start_of_a_route("route \"a\" ", "", pin("a"))]
#[case::pin_of_a_port("net \"n\" vcc port \"p\" at \"a\" ", "I", pin("a"))]
#[case::pin_after_a_gap("route \"a\" O ~> \"b\" ", "I", pin("b"))]
#[case::first_step("route \"a\" O -> ", "T", step("\"a\" O"))]
#[case::second_step("route \"a\" O -> T W ->", " N", step("\"a\" O -> T W"))]
#[case::pin_as_a_step("route T W -> ", "\"b\" I", step("T W"))]
fn a_partial_statement_tells_what_it_needs(
    #[case] before: &str,
    #[case] typed: &str,
    #[case] expected: Wanted,
) {
    let (found, start) = wanted(&format!("{before}{typed}")).unwrap();
    assert_eq!(found, expected);
    assert_eq!(
        format!("{before}{typed}")[start..].trim_start(),
        typed.trim_start()
    );
}

#[rstest]
#[case::empty("")]
#[case::keyword("rou")]
#[case::name_of_an_instance("inst \"a")]
#[case::after_the_site("inst \"a\" MIX at X ")]
#[case::comment("route \"a\" O -> # W")]
#[case::annotation("attr A = B { c")]
#[case::fault_before_it("route \"a\" -> ")]
#[case::wire_after_a_gap("route \"a\" O ~> T")]
fn nothing_is_wanted(#[case] text: &str) {
    assert_eq!(wanted(text), None);
}

#[rstest]
#[case::instance("inst \"a b\" MIX at X0.M { # c", &["inst", "\"a b\"", "MIX", "at", "X0.M"])]
#[case::route(
    "route \"a\" O ~> T W->through X.S I O -> port \"u[0]\" \"p\"",
    &["route", "\"a\"", "O", "T", "W", "through", "X.S", "I", "O", "port", "\"u[0]\"", "\"p\""]
)]
#[case::chain("chain \"u\" o[3:0] -> i[7:4]", &["chain", "\"u\"", "o", "i"])]
#[case::escaped_quote("net \"a\\\"b\" {", &["net", "\"a\\\"b\""])]
#[case::mark_in_a_name("net \"a#b\" gnd {#d", &["net", "\"a#b\"", "gnd"])]
fn names_come_in_the_order_of_the_text(#[case] statement: &str, #[case] expected: &[&str]) {
    let found: Vec<_> = names(statement).map(|name| &statement[name]).collect();
    assert_eq!(found, expected);
}

#[rstest]
#[case::instance("  inst \"a\" MIX at X0.M { # c", Some(("MIX", "X0.M")))]
#[case::no_brace("inst \"a\" MIX at X0.M", None)]
#[case::other_statement("net \"a\" {", None)]
fn a_line_opens_an_instance(#[case] line: &str, #[case] expected: Option<(&str, &str)>) {
    let found = opened_instance(line);
    let found = found
        .as_ref()
        .map(|(site_type, site)| (site_type.as_str(), site.as_str()));
    assert_eq!(found, expected);
}
