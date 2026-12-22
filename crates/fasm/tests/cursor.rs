use fasm::{NetStatementKind, Role, Route, Wanted, names, opened_instance, tokens, wanted};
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

#[rstest]
#[case::version("fasmpp 2 # é", &[(Role::Keyword, "fasmpp"), (Role::Number, "2"), (Role::Comment, "# é")])]
#[case::design(
    "design \"d\" part \"p#\"",
    &[(Role::Keyword, "design"), (Role::String, "\"d\""), (Role::Keyword, "part"), (Role::String, "\"p#\"")]
)]
#[case::include(
    "include \"a.fasmpp\" as \"a\"",
    &[(Role::Keyword, "include"), (Role::String, "\"a.fasmpp\""), (Role::Keyword, "as"), (Role::String, "\"a\"")]
)]
#[case::instance(
    "inst \"a \\\"b\" MIX at X0.M {",
    &[
        (Role::Keyword, "inst"),
        (Role::Instance, "\"a \\\"b\""),
        (Role::SiteType, "MIX"),
        (Role::Keyword, "at"),
        (Role::Site, "X0.M"),
    ]
)]
#[case::net("net \"n\" gnd fixed {", &[(Role::Keyword, "net"), (Role::Net, "\"n\""), (Role::Constant, "gnd"), (Role::Keyword, "fixed")])]
#[case::port_at_a_pin(
    "net \"n\" port \"p\" at \"a\" I {",
    &[
        (Role::Keyword, "net"),
        (Role::Net, "\"n\""),
        (Role::Keyword, "port"),
        (Role::Port, "\"p\""),
        (Role::Keyword, "at"),
        (Role::Instance, "\"a\""),
        (Role::Pin, "I"),
    ]
)]
#[case::port_at_a_wire(
    "net \"n\" vcc port \"p\" at T W fixed {",
    &[
        (Role::Keyword, "net"),
        (Role::Net, "\"n\""),
        (Role::Constant, "vcc"),
        (Role::Keyword, "port"),
        (Role::Port, "\"p\""),
        (Role::Keyword, "at"),
        (Role::Tile, "T"),
        (Role::Wire, "W"),
        (Role::Keyword, "fixed"),
    ]
)]
#[case::macro_statement(
    "macro \"m\" anchor \"a\" {",
    &[(Role::Keyword, "macro"), (Role::Macro, "\"m\""), (Role::Keyword, "anchor"), (Role::Instance, "\"a\"")]
)]
#[case::place(
    "place \"m\" as \"u\" at X, Y.A fixed",
    &[
        (Role::Keyword, "place"),
        (Role::Macro, "\"m\""),
        (Role::Keyword, "as"),
        (Role::Copy, "\"u\""),
        (Role::Keyword, "at"),
        (Role::Site, "X"),
        (Role::Site, "Y.A"),
        (Role::Keyword, "fixed"),
    ]
)]
#[case::chain(
    "chain \"u\" o[3:1] -> i",
    &[
        (Role::Keyword, "chain"),
        (Role::Copy, "\"u\""),
        (Role::Port, "o"),
        (Role::Number, "3"),
        (Role::Number, "1"),
        (Role::Operator, "->"),
        (Role::Port, "i"),
    ]
)]
#[case::reserve_a_site("reserve X.A", &[(Role::Keyword, "reserve"), (Role::Site, "X.A")])]
#[case::reserve_a_wire("reserve T to", &[(Role::Keyword, "reserve"), (Role::Tile, "T"), (Role::Wire, "to")])]
#[case::reserve_a_region(
    "reserve T to U except A, B",
    &[
        (Role::Keyword, "reserve"),
        (Role::Tile, "T"),
        (Role::Keyword, "to"),
        (Role::Tile, "U"),
        (Role::Keyword, "except"),
        (Role::Wire, "A"),
        (Role::Wire, "B"),
    ]
)]
#[case::option(
    "  attr A.B = C { cell = \"u{\", .k = \"\" } # c",
    &[
        (Role::Keyword, "attr"),
        (Role::Setting, "A.B"),
        (Role::Operator, "="),
        (Role::SettingOption, "C"),
        (Role::Annotation, "cell"),
        (Role::Operator, "="),
        (Role::String, "\"u{\""),
        (Role::Annotation, ".k"),
        (Role::Operator, "="),
        (Role::String, "\"\""),
        (Role::Comment, "# c"),
    ]
)]
#[case::quoted_option("attr A = \"1.0\"", &[(Role::Keyword, "attr"), (Role::Setting, "A"), (Role::Operator, "="), (Role::SettingOption, "\"1.0\"")])]
#[case::number("attr A = 8 'h F0", &[(Role::Keyword, "attr"), (Role::Setting, "A"), (Role::Operator, "="), (Role::Number, "8 'h F0")])]
#[case::lut(
    "lut A O6 = I1 & ~(I2 | 0) ^ I3",
    &[
        (Role::Keyword, "lut"),
        (Role::Lut, "A"),
        (Role::LutOutput, "O6"),
        (Role::Operator, "="),
        (Role::LutInput, "I1"),
        (Role::Operator, "&"),
        (Role::Operator, "~"),
        (Role::LutInput, "I2"),
        (Role::Operator, "|"),
        (Role::Number, "0"),
        (Role::Operator, "^"),
        (Role::LutInput, "I3"),
    ]
)]
#[case::outpin("outpin \"a\" O", &[(Role::Keyword, "outpin"), (Role::Instance, "\"a\""), (Role::Pin, "O")])]
#[case::inpin("inpin \"a\" I", &[(Role::Keyword, "inpin"), (Role::Instance, "\"a\""), (Role::Pin, "I")])]
#[case::pip(
    "pip T A->B",
    &[(Role::Keyword, "pip"), (Role::Tile, "T"), (Role::Wire, "A"), (Role::Operator, "->"), (Role::Wire, "B")]
)]
#[case::route(
    "route \"a\" O ~> T W -> V -> through X.S I O -> port \"u[0]\" \"p\"",
    &[
        (Role::Keyword, "route"),
        (Role::Instance, "\"a\""),
        (Role::Pin, "O"),
        (Role::Operator, "~>"),
        (Role::Tile, "T"),
        (Role::Wire, "W"),
        (Role::Operator, "->"),
        (Role::Wire, "V"),
        (Role::Operator, "->"),
        (Role::Keyword, "through"),
        (Role::Site, "X.S"),
        (Role::Pin, "I"),
        (Role::Pin, "O"),
        (Role::Operator, "->"),
        (Role::Keyword, "port"),
        (Role::Copy, "\"u[0]\""),
        (Role::Port, "\"p\""),
    ]
)]
#[case::route_from_a_constant(
    "route gnd -> T W",
    &[(Role::Keyword, "route"), (Role::Constant, "gnd"), (Role::Operator, "->"), (Role::Tile, "T"), (Role::Wire, "W")]
)]
#[case::tiles_called_as_keywords(
    "route vcc W -> through W -> port W",
    &[
        (Role::Keyword, "route"),
        (Role::Tile, "vcc"),
        (Role::Wire, "W"),
        (Role::Operator, "->"),
        (Role::Tile, "through"),
        (Role::Wire, "W"),
        (Role::Operator, "->"),
        (Role::Tile, "port"),
        (Role::Wire, "W"),
    ]
)]
#[case::closing_brace("} # c", &[(Role::Comment, "# c")])]
#[case::fasm(
    "A.INIT[3:0] = 4'b1010 { a = \"b\" } # c",
    &[
        (Role::Feature, "A.INIT"),
        (Role::Number, "3"),
        (Role::Number, "0"),
        (Role::Operator, "="),
        (Role::Number, "4'b1010"),
        (Role::Annotation, "a"),
        (Role::Operator, "="),
        (Role::String, "\"b\""),
        (Role::Comment, "# c"),
    ]
)]
#[case::feature_called_attr("attr = 1", &[(Role::Feature, "attr"), (Role::Operator, "="), (Role::Number, "1")])]
#[case::feature_called_net("net # c", &[(Role::Feature, "net"), (Role::Comment, "# c")])]
#[case::feature_that_starts_as_a_keyword("lut.A", &[(Role::Feature, "lut.A")])]
#[case::open_quote("inst \"a # b", &[(Role::Keyword, "inst"), (Role::Instance, "\"a # b")])]
#[case::missing_name(
    "inst MIX at X # c",
    &[(Role::Keyword, "inst"), (Role::SiteType, "MIX"), (Role::Keyword, "at"), (Role::Site, "X"), (Role::Comment, "# c")]
)]
#[case::fault_in_the_middle(
    "route T A => \"#\" # c",
    &[(Role::Keyword, "route"), (Role::Tile, "T"), (Role::Wire, "A"), (Role::Comment, "# c")]
)]
#[case::number_without_digits("A = 4'h", &[(Role::Feature, "A"), (Role::Operator, "="), (Role::Number, "4")])]
fn each_part_of_a_line_has_its_role(#[case] line: &str, #[case] expected: &[(Role, &str)]) {
    let found: Vec<_> = (tokens(line).into_iter())
        .map(|token| (token.role, &line[token.bytes]))
        .collect();
    assert_eq!(found, expected);
}

/// The source of a test has the lines of its designs as they are.
#[rstest]
#[case::version_1(include_str!("../../../tests/data/blinky.fasmpp"))]
#[case::plain_fasm(include_str!("../../../tests/data/many.fasm"))]
#[case::examples(include_str!("../../../README.md"))]
#[case::designs(include_str!("design.rs"))]
#[case::included_designs(include_str!("load.rs"))]
#[case::statements(include_str!("cursor.rs"))]
fn tokens_of_each_start_of_a_line_are_apart(#[case] text: &str) {
    for line in text.lines() {
        for (end, _) in line.char_indices().chain([(line.len(), ' ')]) {
            let start = &line[..end];
            let mut last = 0;
            for token in tokens(start) {
                assert!(last <= token.bytes.start, "{start}");
                assert!(!start[token.bytes.clone()].is_empty(), "{start}");
                last = token.bytes.end;
            }
        }
    }
}
