use fasm::{
    Files, NetStatementKind, Place, Role, Route, Steps, Token, Tokenizer, Version, Wanted,
    load_design_from, opened_instance, statement_start, wanted,
};
use rstest::rstest;
use std::io;
use std::path::{Path, PathBuf};

/// The text of the only file.
struct Memory(String);

impl Files for Memory {
    fn identity(&mut self, path: &Path) -> io::Result<PathBuf> {
        Ok(path.to_owned())
    }

    fn text(&mut self, _: &Path) -> io::Result<impl AsRef<str>> {
        Ok(self.0.clone())
    }
}

/// The path in `text`.
fn route(text: &str) -> Route {
    let text = format!("fasmpp 2\ndesign d for \"p\"\nnet n {{\n{text}\n}}\n");
    let design = load_design_from(Path::new("d.fasmpp"), Memory(text)).unwrap();
    let Some(fasm::Item::Net(net)) = design.items.into_iter().next() else {
        panic!("the design has a net");
    };
    match net.statements.into_iter().next().unwrap().kind {
        Some(NetStatementKind::Route(route)) => route,
        kind => panic!("{kind:?} is not a path"),
    }
}

fn step(text: &str) -> Wanted {
    let Route { start, mut hops } = route(&format!("{text} -> TILE/LAST"));
    hops.pop();
    Wanted::Step { start, hops }
}

fn pin(instance: &str) -> Wanted {
    let instance = instance.to_owned();
    Wanted::Pin { instance }
}

fn site(kind: &str) -> Wanted {
    let kind = kind.to_owned();
    Wanted::Site { kind }
}

fn wire(tile: &str) -> Wanted {
    let tile = tile.to_owned();
    Wanted::Wire { tile }
}

fn value(setting: &str) -> Wanted {
    let setting = setting.to_owned();
    Wanted::SettingValue { setting }
}

fn assert_wanted(
    (version, is_in_instance): (Version, bool),
    [before, typed]: [&str; 2],
    expected: &Wanted,
) {
    let text = format!("{before}{typed}");
    let (found, start) = wanted(&text, version, is_in_instance).unwrap();
    assert_eq!(found, *expected);
    assert_eq!(text[start..].trim_start(), typed.trim_start());
}

#[rstest]
#[case::site("  inst a = MIX(", "X0.Y", site("MIX"))]
#[case::site_of_a_quoted_kind("inst a = \"a b\"(", "", site("a b"))]
#[case::first_site_of_an_array("inst u = m([", "X", site("m"))]
#[case::next_site_of_an_array("inst u = m([A.B, ", "", site("m"))]
#[case::site_on_the_next_line("inst u = m([\n  A.B,\n  ", "X1", site("m"))]
#[case::start_of_the_steps("inst u = m<4, up: 1>(", "X", site("m"))]
#[case::direction("inst u = m<", "", Wanted::Direction)]
#[case::direction_after_a_count("inst u = m<4, ", "u", Wanted::Direction)]
#[case::outpin("  outpin a.", "O", pin("a"))]
#[case::inpin("inpin \"a\\\"b\".", "", pin("a\"b"))]
#[case::start_of_a_path("cpu/a.", "", pin("cpu/a"))]
#[case::start_of_a_net("net n = a.", "I", pin("a"))]
#[case::pin_of_a_port("port p = a.", "I", pin("a"))]
#[case::pin_after_a_gap("a.O ~> b.", "I", pin("b"))]
#[case::port_of_every_copy("a.O ~> b[*].", "I", pin("b"))]
#[case::port_in_a_list("net n = a.O ~> [b.I, c[*].I, d.", "I", pin("d"))]
#[case::port_in_a_list_on_the_next_line("net n = a.O ~> [\n  b.I,\n  c.", "", pin("c"))]
#[case::wire("T/", "W", wire("T"))]
#[case::wire_after_a_gap("a.O ~> T/", "", wire("T"))]
#[case::wire_of_a_pip("pip T/", "W", wire("T"))]
#[case::wire_of_a_reservation("reserve T/", "W", wire("T"))]
#[case::first_step("a.O -> ", "T", step("a.O"))]
#[case::first_step_of_a_net("net n = a.O -> ", "T/", step("a.O"))]
#[case::first_step_of_a_constant("net n = 1'b1 -> ", "", step("1'b1"))]
#[case::second_step("a.O -> T/W ->", " N", step("a.O -> T/W"))]
#[case::step_after_a_site("T/W -> X.S(I -> O) -> ", "", step("T/W -> X.S(I -> O)"))]
#[case::pin_as_a_step("T/W -> ", "b.I", step("T/W"))]
fn a_partial_statement_tells_what_it_needs(
    #[case] before: &str,
    #[case] typed: &str,
    #[case] expected: Wanted,
) {
    assert_wanted((Version::V2, false), [before, typed], &expected);
}

#[rstest]
#[case::setting("  ", "CLO", Wanted::Setting)]
#[case::dotted_setting("  ", "A.B", Wanted::Setting)]
#[case::setting_value("A.B: ", "\"1.", value("A.B"))]
#[case::first_letter_of_a_value("A:", " B", value("A"))]
fn a_partial_line_of_an_instance_tells_what_it_needs(
    #[case] before: &str,
    #[case] typed: &str,
    #[case] expected: Wanted,
) {
    assert_wanted((Version::V2, true), [before, typed], &expected);
}

#[rstest]
#[case::site("  inst \"a\" MIX at ", "X0.Y", site("MIX"))]
#[case::outpin("  outpin \"a\" ", "O", pin("a"))]
#[case::inpin("inpin \"a\\\"b\" ", "", pin("a\"b"))]
fn a_partial_statement_of_version_1_tells_what_it_needs(
    #[case] before: &str,
    #[case] typed: &str,
    #[case] expected: Wanted,
) {
    assert_wanted((Version::V1, false), [before, typed], &expected);
}

#[rstest]
#[case::empty("")]
#[case::keyword("res")]
#[case::name_of_an_instance("inst \"a")]
#[case::kind("inst a = MI")]
#[case::after_the_site("inst a = MIX(X) ")]
#[case::comment("a.O -> # W")]
#[case::fault_before_it("a -> ")]
#[case::tile_after_a_gap("a.O ~> T")]
#[case::version_1("inst \"a\" MIX at ")]
fn nothing_is_wanted(#[case] text: &str) {
    assert_eq!(wanted(text, Version::V2, false), None);
}

#[rstest]
#[case::annotation(Version::V2, "A: B { c")]
#[case::equation(Version::V2, "A.O = A1 & ")]
#[case::comment(Version::V2, "A: # c")]
#[case::version_1(Version::V1, "A")]
fn nothing_is_wanted_in_an_instance(#[case] version: Version, #[case] text: &str) {
    assert_eq!(wanted(text, version, true), None);
}

#[rstest]
#[case::one_line("A\ninst i = S(X)", "inst")]
#[case::list("A\ninst u = m([\n  X,\n  Y", "inst")]
#[case::end_of_a_list("A\nnet n = a.b ~> [\n  X.a,\n]", "net n")]
#[case::first_line("inst", "inst")]
fn a_statement_starts_before_its_list(#[case] text: &str, #[case] start: &str) {
    assert!(text[statement_start(text, text.len())..].starts_with(start));
}

fn steps(count: Option<u32>, start: &str) -> Place {
    Place::Steps(Steps {
        count: count.map(|count| count.try_into().unwrap()),
        direction: fasm::Direction::Up,
        distance: 1.try_into().unwrap(),
        start: start.to_owned(),
    })
}

#[rstest]
#[case::site("  inst a = MIX(X0.M) { # c", Some(Place::Site("X0.M".to_owned())))]
#[case::steps("inst a = MIX<up: 1>(b) {", Some(steps(None, "b")))]
#[case::no_brace("inst a = MIX(X0.M)", None)]
#[case::other_statement("net a {", None)]
fn a_line_opens_an_instance(#[case] line: &str, #[case] expected: Option<Place>) {
    assert_eq!(opened_instance(line, Version::V2), expected);
}

#[rstest]
#[case::instance("  inst \"a\" MIX at X0.M { # c", Some(Place::Site("X0.M".to_owned())))]
#[case::no_brace("inst \"a\" MIX at X0.M", None)]
#[case::other_statement("net \"a\" {", None)]
fn a_line_of_version_1_opens_an_instance(#[case] line: &str, #[case] expected: Option<Place>) {
    assert_eq!(opened_instance(line, Version::V1), expected);
}

fn assert_roles(version: Version, line: &str, expected: &[(Role, &str)]) {
    let found: Vec<_> = (Tokenizer::new(version).line(line).into_iter())
        .map(|token| (token.role, &line[token.bytes]))
        .collect();
    assert_eq!(found, expected);
}

#[rstest]
#[case::version(
    "fasmpp 2 # é",
    &[(Role::Keyword, "fasmpp"), (Role::Number, "2"), (Role::Comment, "# é")]
)]
#[case::design(
    "design d for \"p#\"",
    &[(Role::Keyword, "design"), (Role::String, "d"), (Role::Keyword, "for"), (Role::String, "\"p#\"")]
)]
#[case::import(
    "import \"a.fasmpp\" as a",
    &[(Role::Keyword, "import"), (Role::String, "\"a.fasmpp\""), (Role::Keyword, "as"), (Role::String, "a")]
)]
#[case::instance(
    "inst \"a \\\"b\" = MIX(X0.M) {",
    &[(Role::Keyword, "inst"), (Role::Instance, "\"a \\\"b\""), (Role::Operator, "="), (Role::Kind, "MIX"), (Role::Site, "X0.M")]
)]
#[case::array(
    "inst u[0] = m([X, Y.A])",
    &[(Role::Keyword, "inst"), (Role::Instance, "u[0]"), (Role::Operator, "="), (Role::Kind, "m"), (Role::Site, "X"), (Role::Site, "Y.A")]
)]
#[case::steps(
    "inst u = m<4, up: 1>(v[3])",
    &[(Role::Keyword, "inst"), (Role::Instance, "u"), (Role::Operator, "="), (Role::Kind, "m"), (Role::Number, "4"), (Role::Keyword, "up"), (Role::Number, "1"), (Role::Start, "v[3]")]
)]
#[case::net(
    "net n {",
    &[(Role::Keyword, "net"), (Role::Net, "n")]
)]
#[case::constant_net(
    "net n = 1'b0 {",
    &[(Role::Keyword, "net"), (Role::Net, "n"), (Role::Operator, "="), (Role::Constant, "1'b0")]
)]
#[case::net_with_a_path(
    "net n = a.O ~> b.I # c",
    &[(Role::Keyword, "net"), (Role::Net, "n"), (Role::Operator, "="), (Role::Instance, "a"), (Role::Pin, "O"), (Role::Operator, "~>"), (Role::Instance, "b"), (Role::Pin, "I"), (Role::Comment, "# c")]
)]
#[case::port_at_a_pin(
    "port p = a.I as n {",
    &[(Role::Keyword, "port"), (Role::Port, "p"), (Role::Operator, "="), (Role::Instance, "a"), (Role::Pin, "I"), (Role::Keyword, "as"), (Role::Net, "n")]
)]
#[case::port_at_a_wire(
    "port p[0] = T/W 1'b1 {",
    &[(Role::Keyword, "port"), (Role::Port, "p[0]"), (Role::Operator, "="), (Role::Tile, "T"), (Role::Wire, "W"), (Role::Constant, "1'b1")]
)]
#[case::macro_statement(
    "macro m<a> {",
    &[(Role::Keyword, "macro"), (Role::Macro, "m"), (Role::Instance, "a")]
)]
#[case::macro_without_an_anchor(
    "macro \"m n\" {",
    &[(Role::Keyword, "macro"), (Role::Macro, "\"m n\"")]
)]
#[case::reserve_a_site(
    "reserve X.A",
    &[(Role::Keyword, "reserve"), (Role::Site, "X.A")]
)]
#[case::reserve_a_wire(
    "reserve T/W",
    &[(Role::Keyword, "reserve"), (Role::Tile, "T"), (Role::Wire, "W")]
)]
#[case::reserve_a_region(
    "reserve T..U except [A, B]",
    &[(Role::Keyword, "reserve"), (Role::Tile, "T"), (Role::Operator, ".."), (Role::Tile, "U"), (Role::Keyword, "except"), (Role::Wire, "A"), (Role::Wire, "B")]
)]
#[case::option(
    "  A.B: C { cell = \"u{\", .k = \"\" } # c",
    &[(Role::Setting, "A.B"), (Role::SettingOption, "C"), (Role::Annotation, "cell"), (Role::Operator, "="), (Role::String, "\"u{\""), (Role::Annotation, ".k"), (Role::Operator, "="), (Role::String, "\"\""), (Role::Comment, "# c")]
)]
#[case::quoted_option(
    "A: \"1.0\"",
    &[(Role::Setting, "A"), (Role::SettingOption, "\"1.0\"")]
)]
#[case::number(
    "A: 8 'h F0",
    &[(Role::Setting, "A"), (Role::Number, "8 'h F0")]
)]
#[case::equation(
    "A.O6 = I1 & ~(I2 | 1'b0) ^ I3",
    &[(Role::Lut, "A"), (Role::LutOutput, "O6"), (Role::Operator, "="), (Role::LutInput, "I1"), (Role::Operator, "&"), (Role::Operator, "~"), (Role::LutInput, "I2"), (Role::Operator, "|"), (Role::Constant, "1'b0"), (Role::Operator, "^"), (Role::LutInput, "I3")]
)]
#[case::outpin(
    "outpin a.O",
    &[(Role::Keyword, "outpin"), (Role::Instance, "a"), (Role::Pin, "O")]
)]
#[case::inpin(
    "inpin a.\"I\"",
    &[(Role::Keyword, "inpin"), (Role::Instance, "a"), (Role::Pin, "\"I\"")]
)]
#[case::pip(
    "pip T/A->B",
    &[(Role::Keyword, "pip"), (Role::Tile, "T"), (Role::Wire, "A"), (Role::Operator, "->"), (Role::Wire, "B")]
)]
#[case::path(
    "a.O ~> T/W -> V -> X.S(I -> O) -> u[0].p",
    &[(Role::Instance, "a"), (Role::Pin, "O"), (Role::Operator, "~>"), (Role::Tile, "T"), (Role::Wire, "W"), (Role::Operator, "->"), (Role::Wire, "V"), (Role::Operator, "->"), (Role::Site, "X.S"), (Role::Pin, "I"), (Role::Operator, "->"), (Role::Pin, "O"), (Role::Operator, "->"), (Role::Instance, "u[0]"), (Role::Pin, "p")]
)]
#[case::path_from_a_constant(
    "1'b0 -> T/W",
    &[(Role::Constant, "1'b0"), (Role::Operator, "->"), (Role::Tile, "T"), (Role::Wire, "W")]
)]
#[case::path_to_ends(
    "a.O ~> [u[*].p, v[0]/a.b]",
    &[(Role::Instance, "a"), (Role::Pin, "O"), (Role::Operator, "~>"), (Role::Instance, "u"), (Role::Pin, "p"), (Role::Instance, "v[0]/a"), (Role::Pin, "b")]
)]
#[case::names_called_as_keywords(
    "net/pip -> outpin -> inst.port",
    &[(Role::Tile, "net"), (Role::Wire, "pip"), (Role::Operator, "->"), (Role::Wire, "outpin"), (Role::Operator, "->"), (Role::Instance, "inst"), (Role::Pin, "port")]
)]
#[case::closing_brace(
    "} # c",
    &[(Role::Comment, "# c")]
)]
#[case::fasm(
    "A.INIT[3:0] = 4'b1010 { a = \"b\" } # c",
    &[(Role::Feature, "A.INIT"), (Role::Number, "3"), (Role::Number, "0"), (Role::Operator, "="), (Role::Number, "4'b1010"), (Role::Annotation, "a"), (Role::Operator, "="), (Role::String, "\"b\""), (Role::Comment, "# c")]
)]
#[case::feature_called_net(
    "net # c",
    &[(Role::Feature, "net"), (Role::Comment, "# c")]
)]
#[case::feature_that_starts_as_a_keyword(
    "inst.A",
    &[(Role::Feature, "inst.A")]
)]
#[case::open_quote(
    "inst \"a # b",
    &[(Role::Keyword, "inst"), (Role::Instance, "\"a # b")]
)]
#[case::missing_kind(
    "inst a = (X) # c",
    &[(Role::Keyword, "inst"), (Role::Instance, "a"), (Role::Operator, "="), (Role::Site, "X"), (Role::Comment, "# c")]
)]
#[case::fault_in_the_middle(
    "T/A -> B => \"#\" # c",
    &[(Role::Tile, "T"), (Role::Wire, "A"), (Role::Operator, "->"), (Role::Wire, "B"), (Role::Comment, "# c")]
)]
#[case::number_without_digits(
    "A: 4'h",
    &[(Role::Setting, "A"), (Role::Number, "4")]
)]
fn each_part_of_a_line_has_its_role(#[case] line: &str, #[case] expected: &[(Role, &str)]) {
    assert_roles(Version::V2, line, expected);
}

#[rstest]
#[case::version(
    "fasmpp 1",
    &[(Role::Keyword, "fasmpp"), (Role::Number, "1")]
)]
#[case::design(
    "design \"d\" part \"p#\"",
    &[(Role::Keyword, "design"), (Role::String, "\"d\""), (Role::Keyword, "part"), (Role::String, "\"p#\"")]
)]
#[case::instance(
    "inst \"a \\\"b\" MIX at X0.M {",
    &[(Role::Keyword, "inst"), (Role::Instance, "\"a \\\"b\""), (Role::Kind, "MIX"), (Role::Keyword, "at"), (Role::Site, "X0.M")]
)]
#[case::net(
    "net \"n\" gnd {",
    &[(Role::Keyword, "net"), (Role::Net, "\"n\""), (Role::Constant, "gnd")]
)]
#[case::outpin(
    "outpin \"a\" O",
    &[(Role::Keyword, "outpin"), (Role::Instance, "\"a\""), (Role::Pin, "O")]
)]
#[case::inpin(
    "inpin \"a\" I",
    &[(Role::Keyword, "inpin"), (Role::Instance, "\"a\""), (Role::Pin, "I")]
)]
#[case::pip(
    "pip T A->B",
    &[(Role::Keyword, "pip"), (Role::Tile, "T"), (Role::Wire, "A"), (Role::Operator, "->"), (Role::Wire, "B")]
)]
#[case::fasm(
    "A[3] = 1",
    &[(Role::Feature, "A"), (Role::Number, "3"), (Role::Operator, "="), (Role::Number, "1")]
)]
#[case::feature_called_net(
    "net = 1",
    &[(Role::Feature, "net"), (Role::Operator, "="), (Role::Number, "1")]
)]
#[case::missing_name(
    "inst MIX at X # c",
    &[(Role::Keyword, "inst"), (Role::Kind, "MIX"), (Role::Keyword, "at"), (Role::Site, "X"), (Role::Comment, "# c")]
)]
#[case::fault_in_the_middle(
    "pip T A => \"#\" # c",
    &[(Role::Keyword, "pip"), (Role::Tile, "T"), (Role::Wire, "A"), (Role::Comment, "# c")]
)]
fn each_part_of_a_line_of_version_1_has_its_role(
    #[case] line: &str,
    #[case] expected: &[(Role, &str)],
) {
    assert_roles(Version::V1, line, expected);
}

#[test]
fn a_list_goes_on_in_the_next_lines() {
    let mut tokenizer = Tokenizer::new(Version::V2);
    let mut roles = |line: &str| {
        let tokens = tokenizer.line(line).into_iter();
        let roles: Vec<_> = tokens.map(|Token { role, .. }| role).collect();
        (roles, tokenizer.is_in_list())
    };
    let opening = vec![
        Role::Keyword,
        Role::Instance,
        Role::Operator,
        Role::Kind,
        Role::Site,
    ];
    assert_eq!(roles("inst u = m([X,"), (opening, true));
    assert_eq!(roles("  Y, Z,"), (vec![Role::Site, Role::Site], true));
    assert_eq!(roles("]) # c"), (vec![Role::Comment], false));
    assert_eq!(roles("Y"), (vec![Role::Feature], false));
}

#[test]
fn the_header_sets_the_version_of_the_lines_after_it() {
    let mut tokenizer = Tokenizer::new(Version::V1);
    tokenizer.line("fasmpp 2");
    assert_eq!(tokenizer.line("A: B")[0].role, Role::Setting);
    tokenizer.line("fasmpp 1");
    assert_eq!(tokenizer.line("net \"n\" gnd {")[2].role, Role::Constant);
}

/// The source of a test has the lines of its designs as they are.
#[rstest]
#[case::version_1(include_str!("../../../tests/data/blinky.fasmpp"))]
#[case::plain_fasm(include_str!("../../../tests/data/many.fasm"))]
#[case::examples(include_str!("../../../README.md"))]
#[case::designs(include_str!("design.rs"))]
#[case::imported_designs(include_str!("load.rs"))]
#[case::statements(include_str!("cursor.rs"))]
fn tokens_of_each_start_of_a_line_are_apart(
    #[case] text: &str,
    #[values(Version::V1, Version::V2)] version: Version,
) {
    for line in text.lines() {
        for (end, _) in line.char_indices().chain([(line.len(), ' ')]) {
            let start = &line[..end];
            let mut last = 0;
            for token in Tokenizer::new(version).line(start) {
                assert!(last <= token.bytes.start, "{start}");
                assert!(!start[token.bytes.clone()].is_empty(), "{start}");
                last = token.bytes.end;
            }
        }
    }
}
