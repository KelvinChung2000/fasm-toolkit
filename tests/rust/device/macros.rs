use fasmpp::language::parse_expression;
use fasmpp_assemble::{Footprint, anchors, compile, footprint};
use fasmpp_elaborate::DesignError;
use himbaechel_device::PinDirection;
use rstest::rstest;

use crate::support::names::{COLUMN, Names, ROW, codes};
use crate::support::program::{LONG_TEXT, STAGE};

/// Every site of the grid that has a name in both fabrics.
const SITES: &str = "MIX0 MIX1 PAD1 MIX2 PAD2 MIX3 PAD3 MIX4 PAD4 LAST_SITE";

impl Names {
    fn anchors_of(&self, expression: &str, source: &str) -> Result<String, DesignError> {
        let device = self.device();
        let expression = parse_expression(expression).unwrap();
        let bels = anchors(&self.program(source), &expression, &device)?;
        let names: Vec<_> = bels.into_iter().map(|bel| device.site_name(bel)).collect();
        Ok(names.join(" "))
    }

    fn footprint_of(&self, source: &str, bel: &str) -> Result<Footprint, DesignError> {
        let device = self.device();
        let bel = device.site(&self.fill(bel)).unwrap();
        footprint(
            &self.program(source),
            &parse_expression("m").unwrap(),
            bel,
            &device,
        )
    }

    /// Whether a call of `expression` at `bel` compiles, a gap apart.
    fn fits(&self, expression: &str, source: &str, bel: &str) -> bool {
        let design = self.evaluated(&format!("{source}u = {expression}({bel})\n"));
        let result = design.and_then(|design| compile(&design, &self.device()));
        result.map_or_else(
            |error| codes(&error).iter().all(|code| *code == "open-gap"),
            |_| true,
        )
    }
}

/// A macro `m` with `statements`, whose parameter `at` is a `MIX`.
fn at_a_mix(statements: &str) -> String {
    format!("macro m(at: Bel<MIX>) {{\n{statements}\n}}\n")
}

#[rstest]
#[case::bel_alone("stage", STAGE.to_owned(), "MIX1 MIX2 MIX3 MIX4")]
#[case::gaps("line<stage, 3>", STAGE.to_owned(), "MIX1 MIX2")]
#[case::path(
    "m",
    at_a_mix("a = at {}\nb = at ~+ STRIDE {}\na.O -> loc(at)/TAP_OUT -> b.I1"),
    "MIX1"
)]
#[case::rest_of_the_file(
    "stage",
    format!("prohibit(MIX2)\nc = MIX1 {{}}\n{STAGE}"),
    "MIX1 MIX2 MIX3 MIX4"
)]
#[case::long_run_at_each_bel(
    "m",
    LONG_TEXT.to_owned() + &at_a_mix("for i in 0..150 {\n  x = t + t\n}\na = at {}"),
    "MIX0 MIX1 MIX2 MIX3 MIX4"
)]
#[case::name_of_the_file("m", "c = MIX1 {}\n".to_owned() + &at_a_mix("at.O ~> c.I0"), "MIX1 MIX2 MIX3 MIX4")]
fn anchors_are_the_bels_where_a_call_fits(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] expression: &str,
    #[case] source: String,
    #[case] bels: &str,
) {
    assert_eq!(
        fabric.anchors_of(expression, &source).unwrap(),
        fabric.fill(bels)
    );
}

#[rstest]
#[case::stage("stage")]
#[case::line("line<stage, 3>")]
fn anchors_agree_with_a_design(#[values(COLUMN, ROW)] fabric: Names, #[case] expression: &str) {
    let fits = SITES.split(' ').map(|bel| fabric.fill(bel));
    let fits: Vec<_> = fits
        .filter(|bel| fabric.fits(expression, STAGE, bel))
        .collect();
    assert_eq!(
        fabric.anchors_of(expression, STAGE).unwrap(),
        fits.join(" ")
    );
}

#[rstest]
#[case::unknown_macro("n", String::new(), "", &["unknown-name"])]
#[case::macro_without_its_arguments("line", STAGE.to_owned(), "", &["wrong-generics"])]
#[case::two_parameters("m", "macro m(a: Bel, b: Bel) {}\n".to_owned(), "", &["wrong-count"])]
#[case::no_bel_of_the_type("m", "macro m(a: Bel<TYPO>) {}\n".to_owned(), "", &["no-bel-of-type"])]
#[case::too_long(
    "line<stage, 9>",
    STAGE.to_owned(),
    "macro `line<stage, 9>` fits at no Bel. The other faults here are those at MIX1. Correct the \
     macro, or give it other arguments\n\
     line 11 (via line(...)): the grid has only 3 more MIX from MIX1 in the direction of \
     FOUR_ON. Start at another Bel, or use a smaller offset",
    &["no-anchor", "too-few-bels"]
)]
#[case::fault_that_the_most_bels_have(
    "m",
    at_a_mix("a = at {}\nloc(at)/TAP_OUT -> a.TYPO"),
    "",
    &["no-anchor", "unknown-pin"]
)]
#[case::net_of_the_file(
    "m",
    "n = MIX1.O ~> MIX2.I0\n".to_owned() + &at_a_mix("n ~> at.I0"),
    "",
    &["no-anchor", "outer-net"]
)]
fn macro_that_fits_nowhere_is_a_fault(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] expression: &str,
    #[case] source: String,
    #[case] text: &str,
    #[case] expected: &[&str],
) {
    let error = fabric.anchors_of(expression, &source).unwrap_err();
    assert_eq!(codes(&error)[..expected.len()], *expected, "{error}");
    if !text.is_empty() {
        assert!(error.to_string().starts_with(&fabric.fill(text)), "{error}");
    }
}

#[rstest]
#[case::cells_and_pips(
    "b = at ~+ STRIDE {}\na = at {}\nc = PAD3 {}\nc.Z -> TILE3/TWIN0 -> MEET",
    "MIX2 MIX1 PAD3",
    &["TILE3/PAD_OUT -> TWIN0", "TILE3/TWIN0 -> MEET"]
)]
#[case::path_through_a_bel(
    "PAD2.Z -> TILE2/TWIN0 -> TAP -> MIX2.I -> MIX2.O",
    "PAD2 MIX2",
    &["TILE2/PAD_OUT -> TWIN0", "TILE2/TWIN0 -> TAP", "TILE2/TAP -> TAP_OUT"]
)]
fn footprint_has_the_sites_and_pips_of_a_macro(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] statements: &str,
    #[case] sites: &str,
    #[case] pips: &[&str],
) {
    let device = fabric.device();
    let found = fabric.footprint_of(&at_a_mix(statements), "MIX1").unwrap();
    let names: Vec<_> = (found.sites.iter())
        .map(|&site| device.site_name(site))
        .collect();
    assert_eq!(names.join(" "), fabric.fill(sites));
    let names = found.pips.iter().map(|&pip| device.pip_name(pip));
    let names: Vec<_> = names.map(|name| name.to_string()).collect();
    let expected: Vec<_> = pips.iter().map(|pip| fabric.fill(pip)).collect();
    assert_eq!(names, expected);
}

/// The ports of a macro at `MIX2` as `name wire direction`.
#[rstest]
#[case::output_pin("p = at.O", "p TAP_OUT out")]
#[case::input_pin("p = at.I0", "p MIX_I0 in")]
#[case::input_pin_that_the_macro_drives(
    "b = PAD2 {}\nd = b.D\np = b.Z\np -> TILE2/TWIN0 -> MEET -> d",
    "p PAD_OUT out"
)]
#[case::wire_that_the_macro_drives("p = loc(at)/TAP_OUT\nat.O -> loc(at)/TAP_OUT", "p TAP_OUT out")]
#[case::free_wire("p = loc(at)/TWIN0", "p TWIN0 in")]
#[case::wire_of_an_output_pin("p = loc(at)/PAD_OUT", "p PAD_OUT out")]
#[case::order_of_the_text("z = at.I1\nb = at.O", "z MIX_I1 in, b TAP_OUT out")]
#[case::group("p.q[1] = at.I1\np.q[0] = at.I0", "p.q[0] MIX_I0 in, p.q[1] MIX_I1 in")]
#[case::names_that_are_no_ports("l = [at.I0]\nn = 3\nw = at", "")]
fn port_has_its_wire_and_its_direction(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] statements: &str,
    #[case] ports: &str,
) {
    let device = fabric.device();
    let source = at_a_mix(&format!("at {{}}\n{statements}"));
    let found = fabric.footprint_of(&source, "MIX2").unwrap().ports;
    let found: Vec<_> = (found.iter())
        .map(|port| (port.name.as_str(), port.wire, port.direction))
        .collect();
    let tile = device.tile(&fabric.fill("TILE2")).unwrap();
    let expected: Vec<_> = (ports.split_terminator(", "))
        .map(|port| {
            let [name, wire, direction] = port.split(' ').collect::<Vec<_>>().try_into().unwrap();
            let direction = match direction {
                "in" => PinDirection::Input,
                _ => PinDirection::Output,
            };
            (name, device.wire(tile, wire).unwrap(), direction)
        })
        .collect();
    assert_eq!(found, expected);
}

#[rstest]
#[case::bel_of_another_type("", "PAD2", &["wrong-type"])]
#[case::bel_where_it_does_not_fit("at ~+ STRIDE {}", "MIX4", &["too-few-bels"])]
#[case::gap("b = PAD1 {}\nb.Z ~> at.I0", "MIX2", &["open-gap"])]
fn footprint_needs_a_macro_without_a_fault(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] statements: &str,
    #[case] bel: &str,
    #[case] expected: &[&str],
) {
    let error = fabric.footprint_of(&at_a_mix(statements), bel).unwrap_err();
    assert_eq!(codes(&error), expected);
}
