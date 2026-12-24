use fasm::parse;
use fasmpp::{
    Design, Expression, Instance, InstanceStatement, Item, Net, NetStatement, NetStatementKind,
    Pin, Step,
};
use fasmpp_assemble::{compile, occupy};
use himbaechel_chipdb::chipdb::FormatVersion;
use himbaechel_device::{Constant, Device};
use rstest::rstest;
use std::collections::{HashMap, HashSet};

use crate::support::devices::{device, source_first_device};
use crate::support::names::{COLUMN, Names, ROW, SOURCE_FIRST, TWO_TILE, codes};
use crate::support::program::{mix, net};

impl Names {
    fn assert_faults(&self, statements: &str, faults: &str, expected: &[&str]) {
        let error = self.compiled(statements).unwrap_err();
        assert_eq!(error.to_string(), self.fill(faults));
        assert_eq!(codes(&error), expected);
    }

    fn assert_fasm(&self, statements: &str, fasm: &str) {
        let expected = self.fill(&format!("{{ part = \"PART\" }}\n{fasm}"));
        assert_eq!(self.compiled(statements).unwrap(), expected);
    }
}

#[rstest]
fn design_compiles_to_fasm(
    #[values(device(FormatVersion::V6), device(FormatVersion::V9))] device: Device,
) {
    let design = TWO_TILE.design(
        "INT_X0Y0.LUT.INIT[0]\n\
         ff = SLICE_X2Y0 {\n  AFF.ZINI\n}\n\
         lut = SLICE_X3Y0 {  # drives the clock\n  ALUT.INIT[1:0] = 2'b10\n}\n\
         q = ff.AQ -> INT_X0Y0/B -> C -> lut.AX\n\
         clk = lut.A -> BUFHCE_X1Y13.I -> BUFHCE_X1Y13.O\n",
    );
    assert_eq!(
        fasm::to_text(compile(&design, &device).unwrap()),
        "\
{ part = \"part-1\" }
INT_X0Y0.LUT.INIT[0]
INT_X0Y0.SLICEL_X0.AFF.ZINI
INT_X0Y0.SLICEL_X1.ALUT.INIT[1:0] = 2'b10
# net q
INT_X0Y0.B.A
INT_X0Y0.C.B
# net clk
INT_X0Y0.CLK_IN.LUT_OUT
INT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE
INT_X0Y0.BUFHCE.BUFHCE_X1Y1.ZINV_CE
"
    );
}

#[rstest]
fn design_on_a_source_first_fabric_compiles_to_fasm(
    #[values(FormatVersion::V6, FormatVersion::V9)] version: FormatVersion,
) {
    let design = SOURCE_FIRST.design(
        "ff = X0Y0.`A.FF` {\n  ENABLE\n}\n\
         lut = X1Y0.A {\n  INIT[15:0] = 16'h8000\n}\n\
         sink = X1Y0.`A.FF` {}\n\
         q = ff.Q -> X0Y0/OUT -> X1Y0/I0 -> lut.I0\n\
         d = lut.O -> sink.D\n",
    );
    let lines = compile(&design, &source_first_device(version)).unwrap();
    assert_eq!(
        fasm::to_text(lines),
        "\
{ part = \"part-b\" }
X0Y0.A.FF.ENABLE
X1Y0.A.INIT[15:0] = 16'h8000
# net q
X0Y0.Q.OUT
X1Y0.IN.I0
# net d
"
    );
}

#[rstest]
#[case::first("part-a", None)]
#[case::second("part-b", None)]
#[case::unknown(
    "other",
    Some("line 1: the design targets other, but the device serves part-a, part-b")
)]
fn header_of_a_device_with_two_parts(#[case] part: &str, #[case] fault: Option<&str>) {
    let mut design = SOURCE_FIRST.design("");
    design.header.as_mut().unwrap().part = part.to_owned();
    let compiled = compile(&design, &source_first_device(FormatVersion::V6));
    assert_eq!(
        compiled.err().map(|error| error.to_string()).as_deref(),
        fault
    );
}

#[rstest]
#[case::option("CLOCK = RISING", "TILE.CLOCK.RISING\n")]
#[case::option_with_two_features("LEVEL = \"1.8\"", "TILE.MIX_NAME.L0\nTILE.MIX_NAME.L1\n")]
#[case::option_without_features("LEVEL = \"1.0\"", "")]
#[case::option_twice("CLOCK = RISING\nCLOCK = RISING", "TILE.CLOCK.RISING\n")]
#[case::number("TABLE = 8'h2D", "TILE.MIX_NAME.INIT[7:0] = 8'h2D\n")]
#[case::number_without_a_width("TABLE = 45", "TILE.MIX_NAME.INIT[7:0] = 45\n")]
#[case::number_in_two_formats("TABLE = 8'h2D\nTABLE = 45", "TILE.MIX_NAME.INIT[7:0] = 8'h2D\n")]
#[case::equation("TABLE.LOW = I0 & ~I1", "TILE.MIX_NAME.INIT[7:0] = 8'h2\n")]
#[case::equation_above_bit_0("TABLE.HIGH = I0 & ~I1", "TILE.MIX_NAME.INIT[7:0] = 8'h40\n")]
#[case::two_outputs(
    "TABLE.LOW = I0 ^ I1\nTABLE.HIGH = I0 | I1",
    "TILE.MIX_NAME.INIT[7:0] = 8'hE6\n"
)]
#[case::constants(
    "TABLE.LOW = 1'b1\nTABLE.HIGH = 1'b0",
    "TILE.MIX_NAME.INIT[7:0] = 8'hF\n"
)]
#[case::equation_and_number_agree(
    "TABLE.LOW = I0\nCLOCK = RISING\nTABLE = 8'b10101010",
    "TILE.MIX_NAME.INIT[7:0] = 8'b10101010\nTILE.CLOCK.RISING\n"
)]
#[case::equation_and_line_agree(
    "TABLE.LOW = I0\nINIT[1]",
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
    "CLOCK = RISING { a = \"1\", b = \"2\" } # note",
    "TILE.CLOCK.RISING { a = \"1\", b = \"2\" }\n"
)]
#[case::option_with_two_features(
    "LEVEL = \"1.8\" { a = \"1\" }",
    "TILE.MIX_NAME.L0 { a = \"1\" }\nTILE.MIX_NAME.L1 { a = \"1\" }\n"
)]
#[case::option_without_features("LEVEL = \"1.0\" { a = \"1\" }", "")]
#[case::option_twice(
    "CLOCK = RISING { a = \"1\" }\nCLOCK = RISING { a = \"2\" }",
    "TILE.CLOCK.RISING { a = \"1\", a = \"2\" }\n"
)]
#[case::word_of_several_statements(
    "TABLE.LOW = I0 { a = \"1\" }\nTABLE.HIGH = I0 { b = \"2\", a = \"1\" }\n\
     TABLE = 8'hCA { c = \"3\" }",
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
    "SLICE_X3Y0",
    "ALUT.O6 = A1 & A2",
    "INT_X0Y0.SLICEL_X1.ALUT.INIT[3:0] = 4'h8\n"
)]
#[case::outputs_that_share_entries(
    TWO_TILE,
    "SLICE_X3Y0",
    "ALUT.O5 = ~A1\n  ALUT.O6 = ~A1 & ~A2",
    "INT_X0Y0.SLICEL_X1.ALUT.INIT[3:0] = 4'h1\n"
)]
#[case::four_inputs(
    SOURCE_FIRST,
    "X1Y0.A",
    "LUT.O = I0 & I1 & I2 & I3 | ~(I0 | I1 | I2 | I3)",
    "X1Y0.A.INIT[15:0] = 16'h8001\n"
)]
fn lut_of_each_size_compiles(
    #[case] fabric: Names,
    #[case] site: &str,
    #[case] statement: &str,
    #[case] fasm: &str,
) {
    fabric.assert_fasm(&format!("i = {site} {{\n  {statement}\n}}\n"), fasm);
}

/// `O5` is the half of `O6` where `A2` is low, and `HIGH` is the half where it is high.
fn slice(equations: &str) -> String {
    format!("i = SLICE_X3Y0 {{\n{equations}\n}}\n")
}

#[rstest]
#[case::low_half("ALUT.O5 = ~A1", "ALUT.O6 = A1", "4'h9")]
#[case::constant("ALUT.O5 = A1", "ALUT.O6 = 1'b0", "4'h2")]
#[case::number_of_both("ALUT.O5 = ~A1\nALUT.INIT = 4'h9", "ALUT.O6 = A1", "4'h9")]
#[case::input_that_is_not_needed("ALUT.O5 = ~A1", "ALUT.O6 = A1 & (A2 | ~A2)", "4'h9")]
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
#[case::function_of_the_input("ALUT.O5 = ~A1\nALUT.O6 = A1 & A2")]
#[case::half_where_the_input_is_high("ALUT.HIGH = ~A1\nALUT.O6 = A1")]
#[case::two_equations_of_one_output("ALUT.O6 = ~A1\nALUT.O6 = A1")]
fn outputs_that_both_hold_as_written(#[case] equations: &str) {
    let error = TWO_TILE.compiled(&slice(equations)).unwrap_err();
    assert_eq!(codes(&error), ["word-conflict"]);
}

const ZERO: &str = "zero = 1'b0 -> INT_X0Y0/LUT_IN2\n";

const ONE: &str = "one = 1'b1 -> INT_X0Y0/LUT_IN2 -> i.A2\n";

#[rstest]
#[case::net_that_drives_it("O6 = A1", ZERO, Some("zero"))]
#[case::net_that_ends_at_it("O6 = A1", "n = 1'b0 -> INT_X0Y0/GND -> LUT_IN2 -> i.A2\n", Some("n"))]
#[case::vcc_net("O6 = A1", ONE, None)]
#[case::same_value_in_both_halves("O6 = ~A1", ZERO, None)]
#[case::input_in_the_equation("O6 = A2 & A1 | ~A2 & ~A1", ZERO, None)]
fn input_that_must_be_high(#[case] equation: &str, #[case] net: &str, #[case] user: Option<&str>) {
    let design = slice(&format!("ALUT.O5 = ~A1\nALUT.{equation}")) + net;
    let Some(user) = user else {
        TWO_TILE.compiled(&design).unwrap();
        return;
    };
    let fault = format!(
        "line 4: output O6 of LUT ALUT of Bel SLICE_X3Y0 is right only while input A2 is high, \
         but net `{user}` uses that pin. Tie A2 to a `1'b1` net, or write A2 in the equation, \
         such as `A2 & f | ~A2 & g`"
    );
    TWO_TILE.assert_faults(&design, &fault, &["lut-input-not-high"]);
}

#[rstest]
fn feature_that_two_instances_share_is_written_once(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
) {
    let design = "mix = MIX_SITE {\n  CLOCK = RISING\n}\n\
                  pad = PAD_SITE {\n  CLOCK = RISING\n}\n";
    fabric.assert_fasm(design, "TILE.CLOCK.RISING\n");
}

#[rstest]
#[case::from_the_wire_named_last("pad.Z -> TILE/TWIN0 -> MEET -> pad.D", "TILE.TWIN0>MEET\n")]
#[case::wire_of_the_same_node("pad.Z -> TILE/TWIN0 -> TWIN1 -> MEET -> pad.D", "TILE.TWIN1>MEET\n")]
#[case::one_pip_from_the_node("pad.Z -> TILE/TWIN0 -> TWIN1 -> TAP", "TILE.TWIN0>TAP\n")]
#[case::inferred_way_to_a_wire("pad.Z -> TILE/TAP", "TILE.TWIN0>TAP\n")]
#[case::step_with_a_tile("pad.Z -> TILE/TWIN0 -> TILE/TAP", "TILE.TWIN0>TAP\n")]
#[case::through(
    "pad.Z -> MIX_SITE.I -> MIX_SITE.O -> TILE/TAP_OUT",
    "TILE.TWIN0>TAP\nTILE.MIX_NAME.BYPASS\n"
)]
#[case::start_wire_that_a_later_route_drives(
    "TILE/TAP -> MIX_SITE.I -> MIX_SITE.O\npad.Z -> TILE/TAP",
    "TILE.MIX_NAME.BYPASS\nTILE.TWIN0>TAP\n"
)]
#[case::pip_in_two_routes(
    "pad.Z -> TILE/TWIN0 -> TAP\npad.Z -> TILE/TWIN0 -> MEET\nTILE/TWIN0 -> TAP",
    "TILE.TWIN0>TAP\nTILE.TWIN0>MEET\n"
)]
fn route_compiles(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
    #[case] fasm: &str,
) {
    fabric.assert_fasm(&net(statements), &format!("# net n\n{fasm}"));
}

#[rstest]
fn pin_step_finds_the_way_in(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let design = mix("") + &net("pad.Z -> mix.I");
    fabric.assert_fasm(&design, "# net n\nTILE.TWIN0>TAP\n");
}

#[rstest]
#[case::wire_of_a_node_in_another_tile(
    SOURCE_FIRST,
    "ff = X0Y0.`A.FF` {}\nlut = X1Y0.A {}\n\
     n = ff.Q -> X0Y0/OUT -> X1Y0/IN -> I0 -> lut.I0\n",
    "# net n\nX0Y0.Q.OUT\nX1Y0.IN.I0\n"
)]
#[case::route_through_a_buffer(
    TWO_TILE,
    "lut = SLICE_X3Y0 {}\n\
     n = lut.A -> BUFHCE_X1Y13.I -> BUFHCE_X1Y13.O -> INT_X0Y0/SPINE\n",
    "# net n\nINT_X0Y0.CLK_IN.LUT_OUT\nINT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE\n\
     INT_X0Y0.BUFHCE.BUFHCE_X1Y1.ZINV_CE\nINT_X0Y0.SPINE.CLK_OUT\n"
)]
#[case::constant_of_the_net(
    TWO_TILE,
    "n = 1'b0 -> INT_X0Y0/B -> C\n",
    "# net n\nINT_X0Y0.B.GND\nINT_X0Y0.C.B\n"
)]
#[case::constant_of_the_route(TWO_TILE, "n = 1'b1 -> INT_X0Y0/B\n", "# net n\nINT_X0Y0.B.VCC\n")]
fn route_on_one_fabric_compiles(#[case] fabric: Names, #[case] design: &str, #[case] fasm: &str) {
    fabric.assert_fasm(design, fasm);
}

/// `MIX_I0` of `TILE2` is on one node with `MEET` of `TILE1`, where the PIPs of the node are.
/// `RAIL` is one node in all tiles, and each tile has a PIP that drives it.
#[rstest]
#[case::pip_of_another_tile("TILE1/TWIN0 -> TILE2/MIX_I0", "TILE1.TWIN0>MEET\n")]
#[case::pin_with_the_pip_of_another_tile("TILE1/TWIN0 -> mix.I0", "TILE1.TWIN0>MEET\n")]
#[case::pip_from_the_wire_named_last("TILE1/TWIN1 -> TILE2/MIX_I0", "TILE1.TWIN1>MEET\n")]
#[case::one_of_several_tiles("TILE1/TWIN0 -> TILE3/RAIL", "TILE1.RAIL.TWIN0\n")]
#[case::pip_of_the_tile_of_the_wire(
    "TILE1/RAIL -> TILE1/GOAL",
    "TILE1.RAIL.TWIN0\nTILE1.GOAL.RAIL\n"
)]
fn step_takes_the_pip_of_any_tile_of_the_node(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] steps: &str,
    #[case] fasm: &str,
) {
    let design = format!("mix = MIX2 {{}}\npad = PAD1 {{}}\nn = pad.Z -> {steps}\n");
    fabric.assert_fasm(&design, &format!("# net n\n{fasm}"));
}

#[rstest]
#[case::several_pips_of_another_tile(
    "TILE2/MIX_I0",
    "line 3: 2 PIPs lead from TILE1/PAD_OUT to TILE2/MIX_I0: TILE1/TWIN0 -> MEET, TILE1/TWIN1 -> MEET. Write the source wire of one of them as a step before it",
    "several-pips-for-step"
)]
#[case::no_pip_from_the_wire(
    "TILE1/TAP -> TILE2/MIX_I0",
    "line 3: no PIP leads from TILE1/TAP to TILE2/MIX_I0. Write the steps to one of the PIPs that drive TILE2/MIX_I0: TILE1/TWIN0 -> MEET, TILE1/TWIN1 -> MEET",
    "no-pip-for-step"
)]
fn faulty_step_lists_the_pips_of_each_tile(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] steps: &str,
    #[case] fault: &str,
    #[case] code: &str,
) {
    let design = format!("pad = PAD1 {{}}\nn = pad.Z -> {steps}\n");
    fabric.assert_faults(&design, fault, &[code]);
}

#[rstest]
#[case::unknown_name_with_a_value(
    "TYPO = 1",
    "line 3: Bel MIX_SITE has no setting, LUT output or feature `TYPO`. It has `CLOCK`, `TABLE`, `LEVEL`, `TABLE.LOW`, `TABLE.HIGH`, `INIT`, `L0`, `L1` and `BYPASS`",
    "unknown-entry"
)]
#[case::closest_setting(
    "TABL = 1",
    "line 3: Bel MIX_SITE has no setting, LUT output or feature `TABL`. The closest one is `TABLE`",
    "unknown-entry"
)]
#[case::closest_feature(
    "INITT = 1",
    "line 3: Bel MIX_SITE has no setting, LUT output or feature `INITT`. The closest one is `INIT`",
    "unknown-entry"
)]
#[case::unknown_option(
    "CLOCK = TYPO",
    "line 3: setting CLOCK of Bel MIX_SITE has no option TYPO. Its options are RISING, FALLING",
    "unknown-option"
)]
#[case::number_for_an_option(
    "CLOCK = 1",
    "line 3: setting CLOCK of Bel MIX_SITE has no option 1. Its options are RISING, FALLING",
    "unknown-option"
)]
#[case::unknown_quoted_option(
    "LEVEL = \"2.5\"",
    "line 3: setting LEVEL of Bel MIX_SITE has no option \"2.5\". Its options are \"1.0\", \"1.8\"",
    "unknown-option"
)]
#[case::option_for_a_number(
    "TABLE = \"RISING\"",
    "line 3: setting TABLE of Bel MIX_SITE is a number of 8 bits, not RISING",
    "option-for-number"
)]
#[case::number_too_wide(
    "TABLE = 256",
    "line 3: 256 does not fit in the 8 bits of setting TABLE of Bel MIX_SITE",
    "number-too-wide"
)]
#[case::width_too_wide(
    "TABLE = 9'h1",
    "line 3: 9'h1 does not fit in the 8 bits of setting TABLE of Bel MIX_SITE",
    "number-too-wide"
)]
#[case::setting_twice(
    "CLOCK = RISING\nCLOCK = FALLING",
    "line 4: setting CLOCK of cell `mix` is FALLING here, but RISING on line 3. Keep one of them",
    "setting-twice"
)]
#[case::unknown_lut(
    "TYPO.LOW = I0",
    "line 3: Bel MIX_SITE has no setting 'TYPO.LOW'. Its settings are CLOCK, TABLE, LEVEL",
    "unknown-setting"
)]
#[case::unknown_output(
    "TABLE.TYPO = I0",
    "line 3: LUT TABLE of Bel MIX_SITE has no output TYPO. Its outputs are LOW, HIGH",
    "unknown-lut-output"
)]
#[case::unknown_input(
    "TABLE.LOW = I0 & TYPO",
    "line 3: output LOW of LUT TABLE of Bel MIX_SITE has no input TYPO. Its inputs are I0, I1",
    "unknown-lut-input"
)]
#[case::equations_disagree(
    "TABLE.LOW = I0\nTABLE.LOW = I1",
    "line 4: `TABLE.LOW` and `TABLE.LOW` on line 3 disagree on bit 1 of TILE.MIX_NAME.INIT, which is entry 1 of LOW (I0=1, I1=0). Change one of them",
    "word-conflict"
)]
#[case::equation_after_a_number(
    "TABLE = 0\nTABLE.HIGH = I0",
    "line 4: `TABLE.HIGH` and `TABLE` on line 3 disagree on bit 6 of TILE.MIX_NAME.INIT, which is entry 2 of HIGH (I1=0, I0=1). Change one of them",
    "word-conflict"
)]
#[case::number_after_an_equation(
    "TABLE.HIGH = I0\nTABLE = 0",
    "line 4: `TABLE` and `TABLE.HIGH` on line 3 disagree on bit 6 of TILE.MIX_NAME.INIT, which is entry 2 of HIGH (I1=0, I0=1). Change one of them",
    "word-conflict"
)]
#[case::line_after_a_number(
    "TABLE = 0\nINIT[3:2] = 2'b10",
    "line 4: `TILE.MIX_NAME.INIT[3:2]` and `TABLE` on line 3 disagree on bit 3 of TILE.MIX_NAME.INIT. Change one of them",
    "word-conflict"
)]
#[case::unknown_feature(
    "TYPO",
    "line 3: tile type KIND has no feature 'MIX_NAME.TYPO' (from TILE.MIX_NAME.TYPO)",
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
    "TILE/TWIN0 -> TAP",
    "line 5: no net reaches wire TILE/TWIN0, where this path starts. Start it at a pin, or write a path to that wire",
    "no-net-at-wire"
)]
#[case::unknown_wire(
    "pad.Z -> TILE/TYPO",
    "line 5: tile TILE has no wire `TYPO`. Correct the name, or choose another tile",
    "unknown-wire"
)]
#[case::no_pip(
    "pad.Z -> TILE/MIX_I0",
    "line 5: no PIP leads from TILE/PAD_OUT to TILE/MIX_I0. The device has no PIP that drives TILE/MIX_I0. Choose another wire",
    "no-pip-for-step"
)]
#[case::no_pip_from_a_constant(
    "1'b0 -> TILE/TAP",
    "line 5: no PIP leads from 1'b0 to TILE/TAP. Write the steps to one of the PIPs that drive TILE/TAP: TILE/TWIN0 -> TAP",
    "no-pip-for-step"
)]
#[case::pips_from_elsewhere(
    "pad.Z -> TILE/TAP -> MEET",
    "line 5: no PIP leads from TILE/TAP to TILE/MEET. Write the steps to one of the PIPs that drive TILE/MEET: TILE/TWIN0 -> MEET, TILE/TWIN1 -> MEET",
    "no-pip-for-step"
)]
#[case::several_pips(
    "pad.Z -> TILE/MEET",
    "line 5: 2 PIPs lead from TILE/PAD_OUT to TILE/MEET: TILE/TWIN0 -> MEET, TILE/TWIN1 -> MEET. Write the source wire of one of them as a step before it",
    "several-pips-for-step"
)]
#[case::several_pips_to_a_pin(
    "pad.Z -> pad.D",
    "line 5: 2 PIPs lead from TILE/PAD_OUT to pad.D: TILE/TWIN0 -> MEET, TILE/TWIN1 -> MEET. Write the source wire of one of them as a step before it",
    "several-pips-for-step"
)]
#[case::hidden_through(
    "pad.Z -> TILE/TAP -> TAP_OUT",
    "line 5: PIP TILE/TAP -> TAP_OUT passes through a Bel. Write it in a path as `MIX_SITE.I -> MIX_SITE.O`",
    "hidden-through"
)]
#[case::site_without_paths(
    "pad.Z -> PAD_SITE.D -> PAD_SITE.Z",
    "line 5: Bel PAD_SITE has no path from D to Z. It has no paths. Choose another Bel",
    "no-path-through"
)]
#[case::unreached_start(
    "pad.Z -> TILE/TWIN0\nTILE/MEET -> MEET",
    "line 6: net `n` does not reach wire TILE/MEET. To connect it, add `TILE/TWIN0 -> MEET` or `TILE/TWIN1 -> MEET`",
    "unreached-wire"
)]
#[case::second_driver(
    "pad.Z -> TILE/TWIN0 -> MEET\npad.Z -> TILE/TWIN0 -> TWIN1 -> MEET",
    "line 6: PIP TILE/TWIN1 -> MEET of net `n` drives a wire that PIP TILE/TWIN0 -> MEET of net `n` already drives",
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

const TWO_CLOCKS: &str = "mix = MIX_SITE {\n  CLOCK = RISING\n}\n\
                          pad = PAD_SITE {\n  CLOCK = FALLING\n}\n";

#[rstest]
#[case::settings_of_two_instances(TWO_CLOCKS.to_owned(), "line 6: feature TILE.CLOCK.FALLING and TILE.CLOCK.RISING on line 3 disagree on bit 53 of tile TILE. Remove one of them", &["bit-conflict"])]
#[case::line_and_setting(
    format!("TILE.CLOCK.FALLING\n{}", mix("CLOCK = RISING")),
    "line 4: feature TILE.CLOCK.RISING and TILE.CLOCK.FALLING on line 2 disagree on bit 53 of tile TILE. Remove one of them",
    &["bit-conflict"]
)]
#[case::line_and_pip_disagree_on_two_bits(
    format!("TILE.CLOCK.GATED\n{}", net("pad.Z -> TILE/TWIN0 -> MEET")),
    "line 6: feature TILE.TWIN0>MEET and TILE.CLOCK.GATED on line 2 disagree on bit 50 of tile TILE. Remove one of them",
    &["bit-conflict"]
)]
#[case::unknown_feature_of_a_line(
    "TILE.TYPO\n".to_owned(),
    "line 2: tile type KIND has no feature 'TYPO' (from TILE.TYPO)",
    &["unknown-feature"]
)]
#[case::pin_behind_an_unreached_wire(
    net("pad.Z -> TILE/TWIN0\nTILE/MEET -> pad.D"),
    "line 6: net `n` does not reach pin pad.D. To connect it, add `TILE/TWIN0 -> MEET` or `TILE/TWIN1 -> MEET`",
    &["unreached-sink"]
)]
#[case::line_and_word(
    format!("TILE.MIX_NAME.INIT[5]\n{}", mix("TABLE = 1")),
    "line 2: `TILE.MIX_NAME.INIT[5]` and `TABLE` on line 4 disagree on bit 5 of TILE.MIX_NAME.INIT. Change one of them",
    &["word-conflict"]
)]
#[case::line_and_pip_drive_one_wire(
    format!("TILE.TWIN1>MEET\n{}", net("pad.Z -> TILE/TWIN0 -> MEET")),
    "line 6: PIP TILE/TWIN0 -> MEET of net `n` drives a wire that TILE.TWIN1>MEET already drives",
    &["second-driver"]
)]
#[case::through_a_used_site(
    mix("") + &net("pad.Z -> MIX_SITE.I -> MIX_SITE.O"),
    "line 8: PIP TILE/TAP -> TAP_OUT passes through the Bel of `mix`",
    &["through-used-site"]
)]
#[case::every_statement(
    mix("TYPO = 1\nCLOCK = TYPO") + &net("pad.Z -> TILE/TYPO"),
    "line 3: Bel MIX_SITE has no setting, LUT output or feature `TYPO`. It has `CLOCK`, `TABLE`, `LEVEL`, `TABLE.LOW`, `TABLE.HIGH`, `INIT`, `L0`, `L1` and `BYPASS`\nline 4: setting CLOCK of Bel MIX_SITE has no option TYPO. Its options are RISING, FALLING\nline 9: tile TILE has no wire `TYPO`. Correct the name, or choose another tile",
    &["unknown-entry", "unknown-option", "unknown-wire"]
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
fn lines_of_fasm_that_disagree(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let lines = parse(&fabric.fill("TILE.CLOCK.FALLING\nTILE.CLOCK.RISING\n")).unwrap();
    let design = Design {
        items: lines
            .into_iter()
            .map(|line| Item::Line(line.into()))
            .collect(),
        ..Design::default()
    };
    let error = compile(&design, &fabric.device()).unwrap_err();
    let fault = "feature TILE.CLOCK.RISING and TILE.CLOCK.FALLING disagree on bit 53 of tile TILE. \
                 Remove one of them";
    assert_eq!(error.to_string(), fabric.fill(fault));
    assert_eq!(codes(&error), ["bit-conflict"]);
}

#[rstest]
#[case::undocumented_pip(
    "n = 1'b1 -> TILE/C\n",
    "line 2: the database has no feature for PIP TILE/VCC -> C",
    "undocumented-pip"
)]
#[case::pip_from_an_unreached_wire(
    "ff = SLICE_X2Y0 {}\nn = [\n  ff.AQ -> TILE/A,\n  TILE/B -> C,\n]\n",
    "line 5: net `n` does not reach PIP TILE/B -> C. To connect it, add `TILE/A -> B`",
    "unreached-pip"
)]
fn faulty_route_on_one_fabric(#[case] design: &str, #[case] fault: &str, #[case] code: &str) {
    TWO_TILE.assert_faults(design, fault, &[code]);
}

#[rstest]
fn deep_equation_compiles(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let mut design = fabric.design(&mix("TABLE.LOW = I0"));
    let Item::Instance(instance) = &mut design.items[0] else {
        panic!("{design:?}")
    };
    let InstanceStatement::Lut(lut) = &mut instance.statements[0] else {
        panic!("{design:?}")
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
    let design = fabric.design(&net("pad.Z -> TILE/TAP"));
    let occupancy = occupy(&design, &device).unwrap();
    let tile = device.tile(&fabric.fill("TILE")).unwrap();
    let node = |wire| device.node(device.wire(tile, wire).unwrap());
    let driver = node("PAD_OUT");
    let expected = HashSet::from([driver, node("TWIN1"), node("TAP")]);
    assert_eq!(occupancy.reached, HashMap::from([(driver, expected)]));
    assert_eq!(occupancy.drivers.len(), 3);
}

#[rstest]
#[case::pin("pad.Z -> TILE/TAP", "pad", &["unknown-pin"])]
#[case::cell("pad.Z -> TILE/TAP", "typo", &["unknown-instance"])]
#[case::pin_of_a_net_with_a_gap("pad.Z ~> TILE/TAP", "pad", &["unknown-pin", "open-gap"])]
fn unknown_sink_is_a_fault(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] path: &str,
    #[case] instance: &str,
    #[case] expected: &[&str],
) {
    let (mut design, device) = (fabric.design(&net(path)), fabric.device());
    let Item::Net(net) = &mut design.items[1] else {
        panic!("{design:?}")
    };
    let sink = Pin {
        instance: instance.to_owned(),
        name: "TYPO".to_owned(),
    };
    net.statements.push(NetStatement {
        kind: NetStatementKind::Inpin(sink),
        span: None,
    });
    let error = compile(&design, &device).unwrap_err();
    assert_eq!(codes(&error), expected);
    assert_eq!(occupy(&design, &device).err(), Some(error));
}

#[rstest]
fn step_without_a_tile_is_a_fault(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let mut design = fabric.design(&net("pad.Z -> TILE/TAP"));
    let Item::Net(net) = &mut design.items[1] else {
        panic!("{design:?}")
    };
    let NetStatementKind::Route(route) = &mut net.statements[0].kind else {
        panic!("{design:?}")
    };
    route.hops[0].step = Step::Wire {
        tile: None,
        wire: "TAP".to_owned(),
    };
    let error = compile(&design, &fabric.device()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "line 5: wire TAP of the path has no tile. Write it as `TILE/TAP`"
    );
    assert_eq!(error.diagnostics[0].fault.code(), "step-without-tile");
}

#[rstest]
#[case::whole_route(
    "pad.Z ~> TILE/TAP",
    "line 5: the path from pad.Z to TILE/TAP is open. FILL"
)]
#[case::to_a_pin(
    "pad.Z -> TILE/TWIN0 ~> pad.D",
    "line 5: the path from TILE/TWIN0 to pad.D is open. FILL"
)]
#[case::to_a_path_through_a_site(
    "pad.Z ~> MIX_SITE.I -> MIX_SITE.O",
    "line 5: the path from pad.Z to MIX_SITE.I is open. FILL"
)]
#[case::two_gaps(
    "TILE/TWIN1 ~> TAP ~> MEET\npad.Z -> TILE/TWIN0",
    "line 5: the path from TILE/TWIN1 to TILE/TAP is open. FILL\n\
     line 5: the path from TILE/TAP to TILE/MEET is open. FILL"
)]
fn gap_is_a_fault(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
    #[case] faults: &str,
) {
    let (design, device) = (fabric.design(&net(statements)), fabric.device());
    let faults = fabric.fill(faults);
    let faults = faults.replace("FILL", "Write its steps");
    let error = compile(&design, &device).unwrap_err();
    assert_eq!(error.to_string(), faults);
    assert_eq!(codes(&error), vec!["open-gap"; faults.lines().count()]);
}

#[rstest]
#[case::cells(
    "`n/1` = `pad/1`.Z ~> `mix 1`.I",
    "line 4: the path from `pad/1`.Z to `mix 1`.I is open. Write its steps",
    "open-gap"
)]
#[case::net(
    "`n/1` = `pad/1`.Z -> TILE/TWIN0 -> MEET\nTILE.TWIN1>MEET",
    "line 4: PIP TILE/TWIN0 -> MEET of net `n/1` drives a wire that TILE.TWIN1>MEET already drives",
    "second-driver"
)]
fn fault_shows_names_as_a_program_writes_them(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
    #[case] fault: &str,
    #[case] code: &str,
) {
    let design = format!("`pad/1` = PAD_SITE {{}}\n`mix 1` = MIX_SITE {{}}\n{statements}\n");
    fabric.assert_faults(&design, fault, &[code]);
}

/// `O` of `MIX1` is on one node with `I1` of the tiles after it, so nothing is open between them.
#[rstest]
#[case::pin("n = d.O ~> m.I1", "n = d.O -> m.I1")]
#[case::list("n = d.O ~> [m.I1, e.I1]", "n = [d.O -> m.I1, d.O -> e.I1]")]
#[case::steps_on_the_node("n = d.O ~> TILE1/TAP_OUT ~> m.I1", "n = d.O -> TILE1/TAP_OUT -> m.I1")]
fn gap_between_two_names_of_one_node_is_not_open(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] gap: &str,
    #[case] path: &str,
) {
    let cells = "m = MIX2 {}\nd = MIX1 {}\ne = MIX3 {}\n";
    let [gap, path] = [gap, path].map(|net| fabric.compiled(&format!("{cells}{net}\n")).unwrap());
    assert_eq!(gap, path);
}

/// A design made in code can have a net that lists only its pins.
#[rstest]
fn net_of_pins_alone_has_a_gap_to_each_sink(#[values(COLUMN, ROW)] fabric: Names) {
    let mut design = fabric.design("src = PAD1 {}\nmix = MIX2 {}\nn = src.Z ~> mix.I0\n");
    let Some(Item::Net(net)) = design.items.last_mut() else {
        panic!("{design:?}")
    };
    let pin = |instance: &str, name: &str| Pin {
        instance: instance.to_owned(),
        name: name.to_owned(),
    };
    let kinds = [
        NetStatementKind::Outpin(pin("src", "Z")),
        NetStatementKind::Inpin(pin("mix", "I0")),
    ];
    let statements = kinds.map(|kind| NetStatement { kind, span: None });
    net.statements = statements.into();
    let error = compile(&design, &fabric.device()).unwrap_err();
    assert_eq!(codes(&error), ["open-gap"]);
}

#[rstest]
fn step_after_a_gap_is_read(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let design = fabric.design(&net("pad.Z ~> TILE/TAP -> MEET"));
    let error = compile(&design, &fabric.device()).unwrap_err();
    assert_eq!(codes(&error), ["open-gap", "no-pip-for-step"]);
}

#[rstest]
fn net_with_a_gap_still_uses_its_wires(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let device = fabric.device();
    let design = fabric.design(&net("pad.Z -> TILE/TWIN0 ~> pad.D"));
    let used = occupy(&design, &device).unwrap().drivers;
    assert_eq!(used.len(), 2);
}

/// The cell `mix` and `pad`, which drives the net `n`.
const CELLS: &str = "mix = MIX_SITE {}\npad = PAD_SITE {}\nn = pad.Z -> TILE/TAP -> mix.I\n";

fn instance(design: &mut Design, index: usize) -> &mut Instance {
    match &mut design.items[index] {
        Item::Instance(instance) => instance,
        other => panic!("{other:?}"),
    }
}

/// A program gives none of these faults, but a design that is made in code can have them.
#[rstest]
#[case::site(
    |design: &mut Design| instance(design, 0).site = "TYPO".to_owned(),
    "line 2: the device has no Bel 'TYPO'\nline 4: no cell is called `mix`",
    &["unknown-site", "unknown-instance"]
)]
#[case::site_type(
    |design: &mut Design| instance(design, 0).kind = "PAD".to_owned(),
    "line 2: Bel MIX_SITE is a MIX, not a PAD",
    &["wrong-site-type"]
)]
#[case::site_taken(
    |design: &mut Design| {
        let mut second = instance(design, 0).clone();
        second.name = "second".to_owned();
        design.items.push(Item::Instance(second));
    },
    "line 2: Bel MIX_SITE already holds `mix`",
    &["site-taken"]
)]
#[case::placed_twice(
    |design: &mut Design| instance(design, 1).name = "mix".to_owned(),
    "line 3: cell `mix` is placed twice\nline 4: no cell is called `pad`",
    &["placed-twice", "unknown-instance"]
)]
fn faulty_cell_of_a_design_made_in_code(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] edit: fn(&mut Design),
    #[case] faults: &str,
    #[case] expected: &[&str],
) {
    let mut design = fabric.design(CELLS);
    edit(&mut design);
    let error = compile(&design, &fabric.device()).unwrap_err();
    assert_eq!(error.to_string(), fabric.fill(faults));
    assert_eq!(codes(&error), expected);
}

fn outpin(name: &&str) -> NetStatement {
    NetStatement {
        kind: NetStatementKind::Outpin(Pin {
            instance: "pad".to_owned(),
            name: (*name).to_owned(),
        }),
        span: None,
    }
}

#[rstest]
#[case::none(None, &[], 0)]
#[case::two_outpins(None, &["Z", "D"], 2)]
#[case::outpin_and_constant(Some(Constant::Vcc), &["Z"], 2)]
fn net_without_exactly_one_driver_is_a_fault(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] constant: Option<Constant>,
    #[case] outpins: &[&str],
    #[case] drivers: usize,
) {
    let device = fabric.device();
    let mut design = fabric.design(CELLS);
    let Item::Net(net) = &mut design.items[2] else {
        panic!("{design:?}")
    };
    *net = Net {
        constant,
        statements: outpins.iter().map(outpin).collect(),
        ..net.clone()
    };
    let expected = format!(
        "line 4: net `n` has {drivers} drivers. Give it one driver, which is a pin or a constant"
    );
    assert_eq!(compile(&design, &device).unwrap_err().to_string(), expected);
    assert!(occupy(&design, &device).is_err());
}

#[rstest]
#[case::tie_off(
    "n = [1'b0 -> INT_X0Y0/LUT_IN2, INT_X0Y0/B -> C]\n",
    &["INT_X0Y0/GND -> B"]
)]
#[case::driven_by_a_later_net(
    "n = [1'b0 -> INT_X0Y0/LUT_IN2, INT_X0Y0/B -> C]\nv = 1'b1 -> INT_X0Y0/B\n",
    &[]
)]
#[case::undocumented(
    "x = SLICE_X3Y0 {}\nn = [1'b1 -> INT_X0Y0/LUT_IN2, INT_X0Y0/C -> x.AX]\n",
    &[]
)]
fn suggestions_would_compile(#[case] statements: &str, #[case] suggestions: &[&str]) {
    let error = TWO_TILE.compiled(statements).unwrap_err();
    let found: Vec<_> = (error.diagnostics.iter())
        .flat_map(|diagnostic| diagnostic.fault.suggestions())
        .map(|pip| pip.to_string())
        .collect();
    assert_eq!(found, suggestions, "{error}");
}
