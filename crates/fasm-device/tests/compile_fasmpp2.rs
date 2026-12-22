use fasm::{Expression, InstanceStatement, Item, NetStatementKind, Step, Version};
use fasm_device::{compile, occupy, upgrade};
use rstest::rstest;
use std::collections::{HashMap, HashSet};

mod common;
use common::names::{Names, SOURCE_FIRST, TWO_TILE, codes, mix, net};

impl Names {
    /// The FASM of a design with `statements`, or its faults and their codes.
    fn compile(&self, statements: &str) -> Result<String, (String, Vec<&'static str>)> {
        compile(&self.design(statements), &self.device())
            .map(fasm::to_text)
            .map_err(|error| {
                let codes = (error.diagnostics.iter()).map(|found| found.fault.code());
                (error.to_string(), codes.collect())
            })
    }

    fn assert_faults(&self, statements: &str, faults: &str, codes: &[&str]) {
        let expected = self.fill(faults);
        assert_eq!(self.compile(statements), Err((expected, codes.to_vec())));
    }

    fn assert_fasm(&self, statements: &str, fasm: &str) {
        let expected = self.fill(&format!("{{ part = \"PART\" }}\n{fasm}"));
        assert_eq!(self.compile(statements), Ok(expected));
    }
}

#[rstest]
#[case::option("attr CLOCK = RISING", "TILE.CLOCK.RISING\n")]
#[case::option_with_two_features("attr LEVEL = \"1.8\"", "TILE.MIX_NAME.L0\nTILE.MIX_NAME.L1\n")]
#[case::option_without_features("attr LEVEL = \"1.0\"", "")]
#[case::option_twice("attr CLOCK = RISING\nattr CLOCK = RISING", "TILE.CLOCK.RISING\n")]
#[case::number("attr TABLE = 8'h2D", "TILE.MIX_NAME.INIT[7:0] = 8'h2D\n")]
#[case::number_without_a_width("attr TABLE = 45", "TILE.MIX_NAME.INIT[7:0] = 45\n")]
#[case::number_in_two_formats(
    "attr TABLE = 8'h2D\nattr TABLE = 45",
    "TILE.MIX_NAME.INIT[7:0] = 8'h2D\n"
)]
#[case::equation("lut TABLE LOW = I0 & ~I1", "TILE.MIX_NAME.INIT[7:0] = 8'h2\n")]
#[case::equation_above_bit_0("lut TABLE HIGH = I0 & ~I1", "TILE.MIX_NAME.INIT[7:0] = 8'h40\n")]
#[case::two_outputs(
    "lut TABLE LOW = I0 ^ I1\nlut TABLE HIGH = I0 | I1",
    "TILE.MIX_NAME.INIT[7:0] = 8'hE6\n"
)]
#[case::constants(
    "lut TABLE LOW = 1\nlut TABLE HIGH = 0",
    "TILE.MIX_NAME.INIT[7:0] = 8'hF\n"
)]
#[case::equation_and_number_agree(
    "lut TABLE LOW = I0\nattr CLOCK = RISING\nattr TABLE = 8'b10101010",
    "TILE.MIX_NAME.INIT[7:0] = 8'b10101010\nTILE.CLOCK.RISING\n"
)]
#[case::equation_and_line_agree(
    "lut TABLE LOW = I0\nINIT[1]",
    "TILE.MIX_NAME.INIT[7:0] = 8'hA\nTILE.MIX_NAME.INIT[1]\n"
)]
fn instance_compiles(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
    #[case] fasm: &str,
) {
    fabric.assert_fasm(&mix(statements), fasm);
}

#[rstest]
#[case::option(
    "attr CLOCK = RISING { a = \"1\", b = \"2\" } # note",
    "TILE.CLOCK.RISING { a = \"1\", b = \"2\" }\n"
)]
#[case::option_with_two_features(
    "attr LEVEL = \"1.8\" { a = \"1\" }",
    "TILE.MIX_NAME.L0 { a = \"1\" }\nTILE.MIX_NAME.L1 { a = \"1\" }\n"
)]
#[case::option_without_features("attr LEVEL = \"1.0\" { a = \"1\" }", "")]
#[case::option_twice(
    "attr CLOCK = RISING { a = \"1\" }\nattr CLOCK = RISING { a = \"2\" }",
    "TILE.CLOCK.RISING { a = \"1\", a = \"2\" }\n"
)]
#[case::word_of_several_statements(
    "lut TABLE LOW = I0 { a = \"1\" }\nlut TABLE HIGH = I0 { b = \"2\", a = \"1\" }\n\
     attr TABLE = 8'hCA { c = \"3\" }",
    "TILE.MIX_NAME.INIT[7:0] = 8'hCA { a = \"1\", b = \"2\", c = \"3\" }\n"
)]
fn annotations_go_to_the_lines_of_their_statements(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
    #[case] fasm: &str,
) {
    fabric.assert_fasm(&mix(statements), fasm);
}

#[rstest]
#[case::two_inputs(
    TWO_TILE,
    "SLICEL at SLICE_X3Y0",
    "lut ALUT O6 = A1 & A2",
    "INT_X0Y0.SLICEL_X1.ALUT.INIT[3:0] = 4'h8\n"
)]
#[case::outputs_that_share_entries(
    TWO_TILE,
    "SLICEL at SLICE_X3Y0",
    "lut ALUT O5 = ~A1\n  lut ALUT O6 = ~A1 & ~A2",
    "INT_X0Y0.SLICEL_X1.ALUT.INIT[3:0] = 4'h1\n"
)]
#[case::four_inputs(
    SOURCE_FIRST,
    "LUT4 at X1Y0.A",
    "lut LUT O = I0 & I1 & I2 & I3 | ~(I0 | I1 | I2 | I3)",
    "X1Y0.A.INIT[15:0] = 16'h8001\n"
)]
fn lut_of_each_size_compiles(
    #[case] fabric: Names,
    #[case] site: &str,
    #[case] statement: &str,
    #[case] fasm: &str,
) {
    fabric.assert_fasm(&format!("inst \"i\" {site} {{\n  {statement}\n}}\n"), fasm);
}

/// `O5` is the half of `O6` where `A2` is low, and `HIGH` is the half where it is high.
fn slice(equations: &str) -> String {
    format!("inst \"i\" SLICEL at SLICE_X3Y0 {{\n{equations}\n}}\n")
}

#[rstest]
#[case::low_half("lut ALUT O5 = ~A1", "lut ALUT O6 = A1", "4'h9")]
#[case::constant("lut ALUT O5 = A1", "lut ALUT O6 = 0", "4'h2")]
#[case::number_of_both("lut ALUT O5 = ~A1\nattr ALUT.INIT = 4'h9", "lut ALUT O6 = A1", "4'h9")]
#[case::input_that_is_not_needed("lut ALUT O5 = ~A1", "lut ALUT O6 = A1 & (A2 | ~A2)", "4'h9")]
fn output_leaves_the_low_half_to_a_smaller_one(
    #[case] first: &str,
    #[case] second: &str,
    #[case] init: &str,
) {
    let fasm = format!("INT_X0Y0.SLICEL_X1.ALUT.INIT[3:0] = {init}\n");
    for equations in [[first, second], [second, first]] {
        TWO_TILE.assert_fasm(&slice(&equations.join("\n")), &fasm);
    }
}

#[rstest]
#[case::function_of_the_input("lut ALUT O5 = ~A1\nlut ALUT O6 = A1 & A2")]
#[case::half_where_the_input_is_high("lut ALUT HIGH = ~A1\nlut ALUT O6 = A1")]
#[case::two_equations_of_one_output("lut ALUT O6 = ~A1\nlut ALUT O6 = A1")]
fn outputs_that_both_hold_as_written(#[case] equations: &str) {
    let (_, codes) = TWO_TILE.compile(&slice(equations)).unwrap_err();
    assert_eq!(codes, ["word-conflict"]);
}

const ZERO: &str = "net \"zero\" gnd {\n  route gnd -> INT_X0Y0 LUT_IN2\n}\n";
const ONE: &str = "net \"one\" vcc {\n  route vcc -> INT_X0Y0 LUT_IN2 -> \"i\" A2\n}\n";

#[rstest]
#[case::net_that_drives_it("O6 = A1", ZERO, Some("zero"))]
#[case::net_that_ends_at_it(
    "O6 = A1",
    "net \"n\" gnd {\n  pip INT_X0Y0 GND -> LUT_IN2\n  inpin \"i\" A2\n}\n",
    Some("n")
)]
#[case::vcc_net("O6 = A1", ONE, None)]
#[case::same_value_in_both_halves("O6 = ~A1", ZERO, None)]
#[case::input_in_the_equation("O6 = A2 & A1 | ~A2 & ~A1", ZERO, None)]
fn input_that_must_be_high(#[case] equation: &str, #[case] net: &str, #[case] user: Option<&str>) {
    let design = slice(&format!("lut ALUT O5 = ~A1\nlut ALUT {equation}")) + net;
    let Some(user) = user else {
        TWO_TILE.compile(&design).unwrap();
        return;
    };
    let fault = format!(
        "line 5: output O6 of LUT ALUT of site SLICE_X3Y0 is right only while input A2 is high, \
         but net '{user}' uses that pin. Tie A2 to a `vcc` net, or write A2 in the equation, \
         such as `A2 & f | ~A2 & g`"
    );
    TWO_TILE.assert_faults(&design, &fault, &["lut-input-not-high"]);
}

#[rstest]
fn feature_that_two_instances_share_is_written_once(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
) {
    let design = "inst \"mix\" MIX at MIX_SITE {\n  attr CLOCK = RISING\n}\n\
                  inst \"pad\" PAD at PAD_SITE {\n  attr CLOCK = RISING\n}\n";
    fabric.assert_fasm(design, "TILE.CLOCK.RISING\n");
}

#[rstest]
#[case::from_the_wire_named_last(
    "route \"pad\" Z -> TILE TWIN0 -> MEET -> \"pad\" D",
    "TILE.TWIN0>MEET\n"
)]
#[case::wire_of_the_same_node(
    "route \"pad\" Z -> TILE TWIN0 -> TWIN1 -> MEET -> \"pad\" D",
    "TILE.TWIN1>MEET\n"
)]
#[case::one_pip_from_the_node("route \"pad\" Z -> TILE TWIN0 -> TWIN1 -> TAP", "TILE.TWIN0>TAP\n")]
#[case::inferred_way_to_a_wire("route \"pad\" Z -> TILE TAP", "TILE.TWIN0>TAP\n")]
#[case::step_with_a_tile("route \"pad\" Z -> TILE TWIN0 -> TILE TAP", "TILE.TWIN0>TAP\n")]
#[case::through(
    "route \"pad\" Z -> through MIX_SITE I O -> TILE TAP_OUT",
    "TILE.TWIN0>TAP\nTILE.MIX_NAME.BYPASS\n"
)]
#[case::start_wire_that_the_net_reaches(
    "outpin \"pad\" Z\nroute TILE TWIN0 -> TAP",
    "TILE.TWIN0>TAP\n"
)]
#[case::start_wire_that_a_later_route_drives(
    "route TILE TAP -> through MIX_SITE I O\nroute \"pad\" Z -> TILE TAP",
    "TILE.MIX_NAME.BYPASS\nTILE.TWIN0>TAP\n"
)]
#[case::outpin_after_its_route("route \"pad\" Z -> TILE TAP\noutpin \"pad\" Z", "TILE.TWIN0>TAP\n")]
#[case::pip_in_two_routes(
    "route \"pad\" Z -> TILE TWIN0 -> TAP\nroute \"pad\" Z -> TILE TWIN0 -> MEET\n\
     pip TILE TWIN0 -> TAP",
    "TILE.TWIN0>TAP\nTILE.TWIN0>MEET\n"
)]
#[case::unused_driver("outpin \"pad\" Z", "")]
fn route_compiles(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
    #[case] fasm: &str,
) {
    fabric.assert_fasm(&net(statements), &format!("# net n\n{fasm}"));
}

#[rstest]
fn pin_step_finds_the_way_in(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let design = mix("") + &net("route \"pad\" Z -> \"mix\" I");
    fabric.assert_fasm(&design, "# net n\nTILE.TWIN0>TAP\n");
}

#[rstest]
#[case::wire_of_a_node_in_another_tile(
    SOURCE_FIRST,
    "inst \"ff\" FF at X0Y0.A.FF {\n}\ninst \"lut\" LUT4 at X1Y0.A {\n}\n\
     net \"n\" {\n  route \"ff\" Q -> X0Y0 OUT -> X1Y0 IN -> I0 -> \"lut\" I0\n}\n",
    "# net n\nX0Y0.Q.OUT\nX1Y0.IN.I0\n"
)]
#[case::route_through_a_buffer(
    TWO_TILE,
    "inst \"lut\" SLICEL at SLICE_X3Y0 {\n}\n\
     net \"n\" {\n  route \"lut\" A -> through BUFHCE_X1Y13 I O -> INT_X0Y0 SPINE\n}\n",
    "# net n\nINT_X0Y0.CLK_IN.LUT_OUT\nINT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE\n\
     INT_X0Y0.BUFHCE.BUFHCE_X1Y1.ZINV_CE\nINT_X0Y0.SPINE.CLK_OUT\n"
)]
#[case::constant_of_the_net(
    TWO_TILE,
    "net \"n\" gnd {\n  route gnd -> INT_X0Y0 B -> C\n}\n",
    "# net n\nINT_X0Y0.B.GND\nINT_X0Y0.C.B\n"
)]
#[case::constant_of_the_route(
    TWO_TILE,
    "net \"n\" {\n  route vcc -> INT_X0Y0 B\n}\n",
    "# net n\nINT_X0Y0.B.VCC\n"
)]
#[case::start_wire_that_a_default_pip_drives(
    TWO_TILE,
    "net \"n\" vcc {\n  route INT_X0Y0 B -> C\n}\n",
    "# net n\nINT_X0Y0.C.B\nINT_X0Y0.B.VCC\n"
)]
#[case::start_wire_of_a_constant(
    TWO_TILE,
    "net \"n\" gnd {\n  route INT_X0Y0 GND -> B\n}\n",
    "# net n\nINT_X0Y0.B.GND\n"
)]
fn route_on_one_fabric_compiles(#[case] fabric: Names, #[case] design: &str, #[case] fasm: &str) {
    fabric.assert_fasm(design, fasm);
}

#[rstest]
#[case::unknown_setting(
    "attr TYPO = 1",
    "line 4: site MIX_SITE has no setting 'TYPO'. Its settings are CLOCK, TABLE, LEVEL",
    "unknown-setting"
)]
#[case::unknown_option(
    "attr CLOCK = TYPO",
    "line 4: setting CLOCK of site MIX_SITE has no option TYPO. Its options are RISING, FALLING",
    "unknown-option"
)]
#[case::number_for_an_option(
    "attr CLOCK = 1",
    "line 4: setting CLOCK of site MIX_SITE has no option 1. Its options are RISING, FALLING",
    "unknown-option"
)]
#[case::unknown_quoted_option(
    "attr LEVEL = \"2.5\"",
    "line 4: setting LEVEL of site MIX_SITE has no option \"2.5\". Its options are \"1.0\", \"1.8\"",
    "unknown-option"
)]
#[case::option_for_a_number(
    "attr TABLE = RISING",
    "line 4: setting TABLE of site MIX_SITE is a number of 8 bits, not RISING",
    "option-for-number"
)]
#[case::number_too_wide(
    "attr TABLE = 256",
    "line 4: 256 does not fit in the 8 bits of setting TABLE of site MIX_SITE",
    "number-too-wide"
)]
#[case::width_too_wide(
    "attr TABLE = 9'h1",
    "line 4: 9'h1 does not fit in the 8 bits of setting TABLE of site MIX_SITE",
    "number-too-wide"
)]
#[case::setting_twice(
    "attr CLOCK = RISING\nattr CLOCK = FALLING",
    "line 5: setting CLOCK of instance 'mix' is FALLING here, but RISING on line 4. Keep one of them",
    "setting-twice"
)]
#[case::unknown_lut(
    "lut TYPO LOW = I0",
    "line 4: site MIX_SITE has no LUT 'TYPO'. Its LUTs are TABLE",
    "unknown-lut"
)]
#[case::unknown_output(
    "lut TABLE TYPO = I0",
    "line 4: LUT TABLE of site MIX_SITE has no output TYPO. Its outputs are LOW, HIGH",
    "unknown-lut-output"
)]
#[case::unknown_input(
    "lut TABLE LOW = I0 & TYPO",
    "line 4: output LOW of LUT TABLE of site MIX_SITE has no input TYPO. Its inputs are I0, I1",
    "unknown-lut-input"
)]
#[case::equations_disagree(
    "lut TABLE LOW = I0\nlut TABLE LOW = I1",
    "line 5: `lut TABLE LOW` and `lut TABLE LOW` on line 4 disagree on bit 1 of TILE.MIX_NAME.INIT, which is entry 1 of LOW (I0=1, I1=0). Change one of them",
    "word-conflict"
)]
#[case::equation_after_a_number(
    "attr TABLE = 0\nlut TABLE HIGH = I0",
    "line 5: `lut TABLE HIGH` and `attr TABLE` on line 4 disagree on bit 6 of TILE.MIX_NAME.INIT, which is entry 2 of HIGH (I1=0, I0=1). Change one of them",
    "word-conflict"
)]
#[case::number_after_an_equation(
    "lut TABLE HIGH = I0\nattr TABLE = 0",
    "line 5: `attr TABLE` and `lut TABLE HIGH` on line 4 disagree on bit 6 of TILE.MIX_NAME.INIT, which is entry 2 of HIGH (I1=0, I0=1). Change one of them",
    "word-conflict"
)]
#[case::line_after_a_number(
    "attr TABLE = 0\nINIT[3:2] = 2'b10",
    "line 5: `TILE.MIX_NAME.INIT[3:2]` and `attr TABLE` on line 4 disagree on bit 3 of TILE.MIX_NAME.INIT. Change one of them",
    "word-conflict"
)]
#[case::unknown_feature(
    "TYPO",
    "line 4: tile type KIND has no feature 'MIX_NAME.TYPO' (from TILE.MIX_NAME.TYPO)",
    "unknown-feature"
)]
fn faulty_instance(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
    #[case] fault: &str,
    #[case] code: &str,
) {
    fabric.assert_faults(&mix(statements), fault, &[code]);
}

#[rstest]
#[case::no_driver(
    "route TILE TWIN0 -> TAP",
    "line 5: net 'n' has 0 drivers. Give it one outpin, or make it a gnd or vcc net",
    "not-one-driver"
)]
#[case::two_drivers(
    "outpin \"pad\" Z\nroute gnd -> TILE TAP",
    "line 5: net 'n' has 2 drivers. Give it one outpin, or make it a gnd or vcc net",
    "not-one-driver"
)]
#[case::driver_without_an_instance(
    "route \"typo\" Z -> TILE TAP",
    "line 6: no instance is called 'typo'",
    "unknown-instance"
)]
#[case::sink_without_an_instance(
    "route \"pad\" Z -> \"typo\" D",
    "line 6: no instance is called 'typo'",
    "unknown-instance"
)]
#[case::unknown_pin(
    "route \"pad\" Z -> \"pad\" TYPO",
    "line 6: site PAD_SITE has no routable pin 'TYPO'",
    "unknown-pin"
)]
#[case::unknown_wire(
    "route \"pad\" Z -> TILE TYPO",
    "line 6: tile TILE has no wire 'TYPO'",
    "unknown-wire"
)]
#[case::unknown_tile(
    "route \"pad\" Z -> TYPO TAP",
    "line 6: the device has no tile 'TYPO'",
    "unknown-tile"
)]
#[case::unknown_site(
    "route \"pad\" Z -> through TYPO I O",
    "line 6: the device has no site 'TYPO'",
    "unknown-site"
)]
#[case::no_pip(
    "route \"pad\" Z -> TILE MIX_I0",
    "line 6: no PIP leads from TILE PAD_OUT to TILE MIX_I0. The device has no PIP that drives TILE MIX_I0. Choose another wire",
    "no-pip-for-step"
)]
#[case::no_pip_from_a_constant(
    "route gnd -> TILE TAP",
    "line 6: no PIP leads from gnd to TILE TAP. Write the steps to one of the PIPs that drive TILE TAP: TILE TWIN0 -> TAP",
    "no-pip-for-step"
)]
#[case::pips_from_elsewhere(
    "route \"pad\" Z -> TILE TAP -> MEET",
    "line 6: no PIP leads from TILE TAP to TILE MEET. Write the steps to one of the PIPs that drive TILE MEET: TILE TWIN0 -> MEET, TILE TWIN1 -> MEET",
    "no-pip-for-step"
)]
#[case::several_pips(
    "route \"pad\" Z -> TILE MEET",
    "line 6: 2 PIPs lead from TILE PAD_OUT to TILE MEET: TILE TWIN0 -> MEET, TILE TWIN1 -> MEET. Write the source wire of one of them as a step before it",
    "several-pips-for-step"
)]
#[case::several_pips_to_a_pin(
    "route \"pad\" Z -> \"pad\" D",
    "line 6: 2 PIPs lead from TILE PAD_OUT to \"pad\" D: TILE TWIN0 -> MEET, TILE TWIN1 -> MEET. Write the source wire of one of them as a step before it",
    "several-pips-for-step"
)]
#[case::hidden_through(
    "route \"pad\" Z -> TILE TAP -> TAP_OUT",
    "line 6: PIP TILE TAP -> TAP_OUT passes through a site. Write it in a route as the step `through MIX_SITE I O`",
    "hidden-through"
)]
#[case::hidden_through_pip(
    "route \"pad\" Z -> TILE TAP\npip TILE TAP -> TAP_OUT",
    "line 7: PIP TILE TAP -> TAP_OUT passes through a site. Write it in a route as the step `through MIX_SITE I O`",
    "hidden-through"
)]
#[case::no_path_between_the_pins(
    "route \"pad\" Z -> through MIX_SITE I I0",
    "line 6: site MIX_SITE has no path from I to I0. Its paths are `through MIX_SITE I O`",
    "no-path-through"
)]
#[case::site_without_paths(
    "route \"pad\" Z -> through PAD_SITE D Z",
    "line 6: site PAD_SITE has no path from D to Z. It has no paths. Choose another site",
    "no-path-through"
)]
#[case::unreached_start(
    "route \"pad\" Z -> TILE TWIN0\nroute TILE MEET -> MEET",
    "line 7: net 'n' does not reach wire TILE MEET. To connect it, add pip TILE TWIN0 -> MEET or pip TILE TWIN1 -> MEET",
    "unreached-wire"
)]
#[case::unreached_pip(
    "outpin \"pad\" Z\nroute TILE TAP -> through MIX_SITE I O",
    "line 7: net 'n' does not reach PIP TILE TAP -> TAP_OUT",
    "unreached-pip"
)]
#[case::unreached_sink(
    "outpin \"pad\" Z\ninpin \"pad\" D\npip TILE PAD_OUT -> TWIN0",
    "line 7: net 'n' does not reach inpin \"pad\" D. To connect it, add pip TILE TWIN0 -> MEET or pip TILE TWIN1 -> MEET",
    "unreached-sink"
)]
#[case::second_driver(
    "route \"pad\" Z -> TILE TWIN0 -> MEET\nroute \"pad\" Z -> TILE TWIN0 -> TWIN1 -> MEET",
    "line 7: PIP TILE TWIN1 -> MEET of net 'n' drives a wire that PIP TILE TWIN0 -> MEET of net 'n' already drives",
    "second-driver"
)]
fn faulty_route(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
    #[case] fault: &str,
    #[case] code: &str,
) {
    fabric.assert_faults(&net(statements), fault, &[code]);
}

const TWO_CLOCKS: &str = "inst \"mix\" MIX at MIX_SITE {\n  attr CLOCK = RISING\n}\n\
                          inst \"pad\" PAD at PAD_SITE {\n  attr CLOCK = FALLING\n}\n";

#[rstest]
#[case::settings_of_two_instances(TWO_CLOCKS.to_owned(), "line 7: feature TILE.CLOCK.FALLING and TILE.CLOCK.RISING on line 4 disagree on bit 53 of tile TILE. Remove one of them", &["bit-conflict"])]
#[case::line_and_setting(
    format!("TILE.CLOCK.FALLING\n{}", mix("attr CLOCK = RISING")),
    "line 5: feature TILE.CLOCK.RISING and TILE.CLOCK.FALLING on line 3 disagree on bit 53 of tile TILE. Remove one of them",
    &["bit-conflict"]
)]
#[case::line_and_pip_disagree_on_two_bits(
    format!("TILE.CLOCK.GATED\n{}", net("route \"pad\" Z -> TILE TWIN0 -> MEET")),
    "line 7: feature TILE.TWIN0>MEET and TILE.CLOCK.GATED on line 3 disagree on bit 50 of tile TILE. Remove one of them",
    &["bit-conflict"]
)]
#[case::line_and_word(
    format!("TILE.MIX_NAME.INIT[5]\n{}", mix("attr TABLE = 1")),
    "line 3: `TILE.MIX_NAME.INIT[5]` and `attr TABLE` on line 5 disagree on bit 5 of TILE.MIX_NAME.INIT. Change one of them",
    &["word-conflict"]
)]
#[case::line_and_pip_drive_one_wire(
    format!("TILE.TWIN1>MEET\n{}", net("route \"pad\" Z -> TILE TWIN0 -> MEET")),
    "line 7: PIP TILE TWIN0 -> MEET of net 'n' drives a wire that TILE.TWIN1>MEET already drives",
    &["second-driver"]
)]
#[case::through_a_used_site(
    mix("") + &net("route \"pad\" Z -> through MIX_SITE I O"),
    "line 9: PIP TILE TAP -> TAP_OUT passes through the site of 'mix'",
    &["through-used-site"]
)]
#[case::every_statement(
    mix("attr TYPO = 1\nattr CLOCK = TYPO") + &net("route \"pad\" Z -> TILE TYPO"),
    "line 4: site MIX_SITE has no setting 'TYPO'. Its settings are CLOCK, TABLE, LEVEL\nline 5: setting CLOCK of site MIX_SITE has no option TYPO. Its options are RISING, FALLING\nline 10: tile TILE has no wire 'TYPO'",
    &["unknown-setting", "unknown-option", "unknown-wire"]
)]
fn statements_that_disagree(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] design: String,
    #[case] faults: &str,
    #[case] codes: &[&str],
) {
    fabric.assert_faults(&design, faults, codes);
}

#[rstest]
fn undocumented_pip_of_a_route_is_a_fault() {
    TWO_TILE.assert_faults(
        "net \"n\" vcc {\n  route vcc -> TILE C\n}\n",
        "line 4: the database has no feature for PIP TILE VCC -> C",
        &["undocumented-pip"],
    );
}

#[rstest]
fn version_1_does_not_compare_bits(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let text = fabric.fill("TILE.CLOCK.RISING\nTILE.CLOCK.FALLING\n");
    let design = fasm::parse_design(&text).unwrap();
    let lines = compile(&design, &fabric.device()).unwrap();
    assert_eq!(fasm::to_text(lines), text);
}

#[rstest]
fn deep_equation_compiles(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let mut design = fabric.design(&mix("lut TABLE LOW = I0"));
    let Item::Instance(instance) = &mut design.items[0] else {
        panic!("{design}")
    };
    let InstanceStatement::Lut(lut) = &mut instance.statements[0] else {
        panic!("{design}")
    };
    lut.function = (0..10_000).fold(lut.function.clone(), |function, _| {
        Expression::Not(Box::new(function))
    });
    let lines = compile(&design, &fabric.device()).unwrap();
    let table = fabric.fill("TILE.MIX_NAME.INIT[7:0] = 8'hA");
    assert_eq!(lines[1].to_string(), table);
}

#[rstest]
fn route_occupies_the_nodes_it_reaches(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let device = fabric.device();
    let design = fabric.design(&net("route \"pad\" Z -> TILE TAP"));
    let occupancy = occupy(&design, &device).unwrap();
    let tile = device.tile(&fabric.fill("TILE")).unwrap();
    let node = |wire| device.node(device.wire(tile, wire).unwrap());
    let driver = node("PAD_OUT");
    let expected = HashSet::from([driver, node("TWIN1"), node("TAP")]);
    assert_eq!(occupancy.reached, HashMap::from([(driver, expected)]));
    assert_eq!(occupancy.drivers.len(), 3);
}

#[rstest]
fn step_without_a_tile_is_a_fault(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let mut design = fabric.design(&net("route \"pad\" Z -> TILE TAP"));
    let Item::Net(net) = &mut design.items[1] else {
        panic!("{design}")
    };
    let Some(NetStatementKind::Route(route)) = &mut net.statements[0].kind else {
        panic!("{design}")
    };
    route.hops[0].step = Step::Wire {
        tile: None,
        wire: "TAP".to_owned(),
    };
    let error = compile(&design, &fabric.device()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "line 6: wire TAP of the route has no tile. Write its tile before it"
    );
    assert_eq!(error.diagnostics[0].fault.code(), "step-without-tile");
}

#[rstest]
#[case::whole_route(
    "route \"pad\" Z ~> TILE TAP",
    "line 6: the route from \"pad\" Z to TILE TAP is open. FILL"
)]
#[case::to_a_pin(
    "route \"pad\" Z -> TILE TWIN0 ~> \"pad\" D",
    "line 6: the route from TILE TWIN0 to \"pad\" D is open. FILL"
)]
#[case::to_a_path_through_a_site(
    "route \"pad\" Z ~> through MIX_SITE I O",
    "line 6: the route from \"pad\" Z to MIX_SITE I is open. FILL"
)]
#[case::two_gaps(
    "route TILE TWIN1 ~> TAP ~> MEET\noutpin \"pad\" Z",
    "line 6: the route from TILE TWIN1 to TILE TAP is open. FILL\n\
     line 6: the route from TILE TAP to TILE MEET is open. FILL"
)]
#[case::pin_of_a_net_without_a_path(
    "inpin \"pad\" D # far\noutpin \"pad\" Z",
    "line 6: the route from \"pad\" Z to \"pad\" D is open. FILL"
)]
fn gap_is_a_fault(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
    #[case] faults: &str,
) {
    let (design, device) = (fabric.design(&net(statements)), fabric.device());
    let faults = fabric.fill(faults);
    let faults = faults.replace("FILL", "Run `route` to fill it, or write its steps");
    for error in [
        compile(&design, &device).unwrap_err(),
        upgrade(&design, &device).unwrap_err(),
    ] {
        assert_eq!(error.to_string(), faults);
        assert_eq!(codes(&error), vec!["open-gap"; faults.lines().count()]);
    }
}

#[rstest]
fn step_after_a_gap_is_read(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let design = fabric.design(&net("route \"pad\" Z ~> TILE TAP -> MEET"));
    let error = compile(&design, &fabric.device()).unwrap_err();
    assert_eq!(codes(&error), ["open-gap", "no-pip-for-step"]);
}

#[rstest]
fn net_with_a_gap_still_uses_its_wires(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let device = fabric.device();
    let design = fabric.design(&net("route \"pad\" Z -> TILE TWIN0 ~> \"pad\" D"));
    let used = occupy(&design, &device).unwrap().drivers;
    assert_eq!(used.len(), 2);
}

#[rstest]
fn fixed_net_compiles_as_any_other(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let free = net("route \"pad\" Z -> TILE TAP");
    let fixed = free.replace("net \"n\" {", "net \"n\" fixed {");
    assert_eq!(fabric.compile(&fixed), fabric.compile(&free));
    let upgraded = upgrade(&fabric.design(&fixed), &fabric.device()).unwrap();
    assert!(upgraded.to_string().contains("net \"n\" fixed {"));
}

#[rstest]
fn new_statement_in_version_1_is_a_fault(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let mut design = fabric.design("net \"z\" gnd fixed {\n}\nreserve MIX_SITE\n");
    design.header.as_mut().unwrap().version = Version::V1;
    let needed = "needs FASM++ 2. Give the design a header with that version";
    assert_eq!(
        compile(&design, &fabric.device()).unwrap_err().to_string(),
        format!("line 3: `fixed` {needed}\nline 5: `reserve` {needed}")
    );
}
