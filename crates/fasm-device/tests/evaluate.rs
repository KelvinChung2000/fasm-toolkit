use fasm::language::{LoadedProgram, load_program, parse_expression, parse_program};
use fasm::{Design, FileId};
use fasm_device::{
    DesignError, LIBRARY, NameMeaning, NamedValue, Reachable, RouteOptions, Subject, compile,
    evaluate, evaluate_macro, flat_program, name_at, names_at, route,
};
use rstest::rstest;
use std::fs;

mod common;
use common::names::{COLUMN, Names, ROW, codes};

const HEADER: &str = "fasmpp 2\ndesign d for \"PART\"\n\n";

/// A cell on line 5 and a macro that puts `N` of them in a line.
const STAGE: &str = "\
macro stage(at: Bel<MIX>) {
  mix = at {
    TABLE.LOW = I0
  }
  d = mix.I0
  q = mix.O
}
macro line<M: Macro, N: Int>(base: Bel) {
  for i in 0..N {
    s[i] = M(AHEAD(base, i))
    if i > 0 {
      s[i - 1].q ~> s[i].d
    }
  }
  d = s[0].d
  q = s[N - 1].q
}
";

fn program(fabric: &Names, statements: &str) -> LoadedProgram {
    let text = fabric.fill(&format!("{HEADER}{statements}"));
    parse_program(&text, FileId::MAIN).unwrap().into()
}

fn evaluated(fabric: &Names, statements: &str) -> Result<Design, DesignError> {
    evaluate(&program(fabric, statements), &fabric.device())
}

/// The statements of the flat text of `design`. A program with that text has the same one.
#[track_caller]
fn flat(design: &Design, fabric: &Names) -> String {
    let device = fabric.device();
    let flat = flat_program(design, &device).unwrap();
    let text = flat.program.to_string();
    let again = parse_program(&text, FileId::MAIN).unwrap();
    let again = evaluate(&again.into(), &device).unwrap();
    assert_eq!(flat_program(&again, &device).unwrap(), flat, "{text}");
    text.strip_prefix(&fabric.fill(HEADER)).unwrap().to_owned()
}

#[rstest]
#[case::loop_of_a_macro(
    &format!("{STAGE}pad = PAD1 {{}}\nl = line<stage, 3>(MIX1)\npad.Z ~> l.d\n"),
    "pad = PAD1 {}\n\
     l.s[0].mix = MIX1 {\n  TABLE.LOW = I0\n}\n\
     l.s[1].mix = MIX2 {\n  TABLE.LOW = I0\n}\n\
     l.s[2].mix = MIX3 {\n  TABLE.LOW = I0\n}\n\n\
     l.s[0].mix.O ~> l.s[1].mix.I0\n\
     l.s[1].mix.O ~> l.s[2].mix.I0\n\
     pad.Z ~> l.s[0].mix.I0\n"
)]
#[case::configuration(
    "on = true\nedge = \"FALLING\"\nbits = 8'h0F\nwidth = 3\n\
     MIX1 {\n  CLOCK = edge\n  LEVEL = \"1.8\"\n  L0\n  TABLE.HIGH = ~I0 & on ^ I1 { a = \"b\" }\n}\n\
     MIX2 {\n  CLOCK = RISING { a = \"b\" }\n  TABLE = bits\n}\n\
     MIX3 {\n  TABLE = width\n  for i in 0..8 {\n    if mod(i, 4) == 0 {\n      INIT[i] = 1\n    }\n  }\n}\n\
     MIX4 {\n  INIT[5:4] = 2'b10\n}\n",
    "MIX1 {\n  CLOCK = FALLING\n  LEVEL = \"1.8\"\n  L0\n  \
       TABLE.HIGH = ~I0 & 1'b1 ^ I1 { a = \"b\" }\n}\n\
     MIX2 {\n  CLOCK = RISING { a = \"b\" }\n  TABLE = 8'hF\n}\n\
     MIX3 {\n  TABLE = 3\n  INIT[0] = 1\n  INIT[4] = 1\n}\n\
     MIX4 {\n  INIT[5:4] = 2'b10\n}\n"
)]
#[case::second_name_of_a_bel(
    "a = MIX1\nb = a {}\nc = b\nc.O ~> MIX2.I0\n",
    "b = MIX1 {}\nMIX2 {}\n\nb.O ~> MIX2.I0\n"
)]
#[case::steps_of_a_path(
    "n = PAD1.Z -> TILE1/TWIN0 -> TAP -> MIX1.I -> MIX1.O\n\
     n ~> [MIX2.I0, MIX2.I1]\n\
     TILE1/TAP -> TAP_OUT ~> [PAD3.D, TILE3/RAIL]\n\
     for p in pips(TILE2) {\n  if name(p) == \"TWIN0 -> MEET\" {\n    PAD2.Z -> p\n  }\n}\n",
    "PAD1 {}\nMIX2 {}\nPAD3 {}\nPAD2 {}\n\n\
     n = [\n  PAD1.Z -> TILE1/TWIN0 -> TAP -> MIX1.I -> MIX1.O,\n  PAD1.Z ~> MIX2.I0,\n  \
       PAD1.Z ~> MIX2.I1,\n  TILE1/TAP -> TAP_OUT ~> PAD3.D,\n  \
       TILE1/TAP_OUT ~> TILE3/RAIL,\n]\n\
     PAD2.Z -> TILE2/TWIN0 -> MEET\n"
)]
#[case::values(
    "fn even(n: Int) -> Int {\n  if n <= 0 | n > 7 {\n    return 0\n  }\n  \
       return div(n, 2) * 2 + mod(-7, 4) - 1\n}\n\
     s[0] = MIX1\ns[1] = MIX2\n\
     for i in 0..len(s) {\n  s[i] {\n    INIT[even(i + 3)] = 1\n  }\n}\n\
     for m in s {\n  m.O ~> wire(loc(m), \"RA\" + \"IL\")\n}\n\
     for b in bels(region(TILE3, TILE4)) {\n  if kind(b) == \"PAD\" {\n    b {}\n  }\n}\n",
    "MIX1 {\n  INIT[2] = 1\n}\nMIX2 {\n  INIT[4] = 1\n}\nPAD3 {}\nPAD4 {}\n\n\
     MIX1.O ~> TILE1/RAIL\nMIX2.O ~> TILE2/RAIL\n"
)]
#[case::constants(
    "1'b0 ~> MIX1.I0\n1'b0 ~> [MIX2.I0, MIX2.I1]\none = 1'b1 ~> MIX1.I1\none ~> MIX3.I0\n",
    "MIX1 {}\nMIX2 {}\nMIX3 {}\n\n\
     1'b0 ~> MIX1.I0\ngnd = [1'b0 ~> MIX2.I0, 1'b0 ~> MIX2.I1]\n\
     one = [1'b1 ~> MIX1.I1, 1'b1 ~> MIX3.I0]\n"
)]
#[case::wire_beside_the_bel_of_a_macro(
    "macro tap(at: Bel<MIX>) {\n  c = at {}\n  entry = AHEAD(loc(at), 1)/TWIN0\n  \
       entry ~> c.I0\n}\n\
     a = tap(MIX1)\nb = tap(MIX2)\nPAD4.Z ~> a.entry\nPAD4.Z ~> b.entry\n",
    "a.c = MIX1 {}\nb.c = MIX2 {}\nPAD4 {}\n\n\
     TILE2/TWIN0 ~> a.c.I0\nTILE3/TWIN0 ~> b.c.I0\nPAD4.Z ~> TILE2/TWIN0\n\
     PAD4.Z ~> TILE3/TWIN0\n"
)]
#[case::names_of_a_macro_and_of_its_file(
    "a = MIX1\nmacro m() {\n  a = MIX2 {}\n  b.c[2] = MIX3 {}\n  a.O ~> b.c[2].I0\n}\n\
     x[1].y = m()\na {}\nx[1].y.b.c[2].O ~> x[1].y.a.I0\n",
    "x[1].y.a = MIX2 {}\nx[1].y.b.c[2] = MIX3 {}\nMIX1 {}\n\n\
     x[1].y.a.O ~> x[1].y.b.c[2].I0\nx[1].y.b.c[2].O ~> x[1].y.a.I0\n"
)]
#[case::prohibited_parts(
    "prohibit(MIX1)\nprohibit(TILE1/TAP)\nprohibit(TILE1/TWIN0 -> TAP)\n\
     prohibit(region(TILE2, TILE3))\nprohibit([MIX4, TILE4/TAP])\n",
    "prohibit(MIX1)\nprohibit(TILE1/TAP)\nprohibit(TILE1/TWIN0 -> TAP)\n\
     prohibit(region(TILE2, TILE3))\nprohibit(MIX4)\nprohibit(TILE4/TAP)\n"
)]
#[case::lines_of_fasm(
    "TILE1.TWIN0>MEET\nTILE1.TWIN0>TAP { a = \"b\" }\nTILE1.MIX_NAME.INIT[3:0] = 4'b1010\n\
     TILE1.MIX_NAME.L0 = 1\n",
    "TILE1.TWIN0>MEET\nTILE1.TWIN0>TAP { a = \"b\" }\nTILE1.MIX_NAME.INIT[3:0] = 4'b1010\n\
     TILE1.MIX_NAME.L0 = 1\n"
)]
fn program_gives_a_flat_design(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] text: &str,
    #[case] expected: &str,
) {
    let design = evaluated(&fabric, text).unwrap_or_else(|error| panic!("{error}"));
    let text = flat(&design, &fabric);
    assert_eq!(text, fabric.fill(expected));
    assert_eq!(evaluated(&fabric, &text).unwrap(), design);
}

#[rstest]
#[case::unknown_name(
    "x = y",
    "line 4: no name is called `y`. Define it above this line",
    &["unknown-name"]
)]
#[case::unknown_name_like_no_other(
    "one = 1\ntwo = on",
    "line 5: no name is called `on`. Define it above this line",
    &["unknown-name"]
)]
#[case::name_twice(
    "a = MIX1\na = MIX2",
    "line 5: `a` already has a value on line 4. Choose another name",
    &["name-twice"]
)]
#[case::name_of_the_library(
    "up = 1",
    "line 4: `up` is a function of the library, so it cannot get a value. Choose another name",
    &["taken-name"]
)]
#[case::name_of_a_tile(
    "TILE1 = 1",
    "line 4: `TILE1` is a tile of the device, so it cannot get a value. Choose another name",
    &["taken-name"]
)]
#[case::parameter_twice(
    "macro m(a: Int, a: Int) {\n}",
    "line 4: `a` already has a value on line 4. Choose another name",
    &["name-twice"]
)]
#[case::name_of_a_bel(
    "`MIX1` = PAD1 {}",
    "line 4: `MIX1` is a Bel of the device, so it cannot get a value. Choose another name",
    &["taken-name"]
)]
#[case::wrong_argument(
    "fn f(n: Int) -> Int {\n  return n\n}\nx = f(true)",
    "line 7: parameter `n` of `f` needs an Int, but this is the Bool true",
    &["wrong-type"]
)]
#[case::wrong_result(
    "fn f() -> List<Bel> {\n  return [1]\n}\nx = f()",
    "line 4 (via inst f on line 7): `f` must return a List<Bel>, but this is a List",
    &["wrong-type"]
)]
#[case::no_return(
    "fn f(n: Int) -> Int {\n  if n > 1 {\n    return n\n  }\n}\nx = f(1)",
    "line 4 (via inst f on line 9): `f` ends without a `return`. Add one",
    &["no-return"]
)]
#[case::wrong_count(
    "x = f(1)\nfn f() -> Int {\n  return 1\n}",
    "line 4: `f` takes 0 arguments, but this call has 1",
    &["wrong-count"]
)]
#[case::wrong_type_of_a_bel(
    "macro m(at: Bel<PAD>) {\n}\nx = m(MIX1)",
    "line 6: parameter `at` of `m` needs a Bel<PAD>, but this is the Bel<MIX> MIX1",
    &["wrong-type"]
)]
#[case::no_generics(
    "macro m<N: Int>() {\n}\nx = m()",
    "line 6: macro `m` takes 1 argument in `< >` (N: Int), but this one has 0",
    &["wrong-generics"]
)]
#[case::wrong_generic(
    "macro m<N: Int>() {\n}\nx = m<MIX1>()",
    "line 6: parameter `N` of `m` needs an Int, but this is the Bel<MIX> MIX1",
    &["wrong-type"]
)]
#[case::generics_without_parameters(
    "macro m() {\n}\nx = m<1>()",
    "line 6: macro `m` takes 0 arguments in `< >`, but this one has 1",
    &["wrong-generics"]
)]
#[case::condition_that_is_a_number(
    "if 1 {\n}",
    "line 4: the condition of an `if` needs a Bool, but this is the Int 1",
    &["wrong-type"]
)]
#[case::loop_over_a_number(
    "for i in 3 {\n}",
    "line 4: a `for` needs a List, but this is the Int 3",
    &["wrong-type"]
)]
#[case::compared_types(
    "x = 1 == true",
    "line 4: `==` compares two values of one type, but these are the Int 1 and the Bool true",
    &["different-types"]
)]
#[case::number_and_text(
    "x = 1 + \"a\"",
    "line 4: the right side of `+` needs an Int, but this is the Str \"a\"",
    &["wrong-type"]
)]
#[case::text_and_number(
    "x = \"a\" + 1",
    "line 4: the right side of `+` needs a Str, but this is the Int 1",
    &["wrong-type"]
)]
#[case::overflow(
    "x = 9223372036854775807 + 1",
    "line 4: the result of `+` does not fit in 64 bits. Use smaller numbers",
    &["overflow"]
)]
#[case::division_by_zero(
    "x = div(1, 0)",
    "line 4: the second number of `div` is 0. Use another one",
    &["division-by-zero"]
)]
#[case::missing_argument_of_the_library(
    "x = up(1)",
    "line 4: `up` takes 2 arguments (from: Loc | Bel, by: Int), but this call has 1",
    &["wrong-count"]
)]
#[case::index_beyond_the_end(
    "x = [1, 2][2]",
    "line 4: `[1, 2]` has no item 2. Its items are 0 to 1",
    &["unknown-item"]
)]
#[case::function_without_a_call(
    "x = up",
    "line 4: `up` is a function, not a value. Call it, as in `up(...)`",
    &["function-as-value"]
)]
#[case::name_after_a_number(
    "x = 1\ny = x.z",
    "line 5: `.z` needs a Loc | Bel | Instance, but this is the Int 1",
    &["wrong-type"]
)]
#[case::call_of_a_number(
    "x = 1(2)",
    "line 4: a call needs a function or a macro, but this is the Int 1",
    &["wrong-type"]
)]
#[case::names_with_a_gap(
    "s[0] = 1\ns[2] = 1\nx = len(s)",
    "line 6: `s` is not a list, because its names are not the numbers from 0 on without a \
     gap. Name one of its parts",
    &["not-a-list"]
)]
#[case::unknown_part_of_a_group(
    "s.a = 1\nx = s.b",
    "line 5: `s` has no name `b`. It has only `a`",
    &["unknown-field"]
)]
#[case::unknown_name_of_an_instance(
    "macro m() {\n  k = 1\n}\ni = m()\nx = i.z",
    "line 8: instance `i` has no name `z`. It has only `k`",
    &["unknown-field"]
)]
#[case::steps_out_of_the_bels(
    "x = AHEAD(MIX4, 1)",
    "line 4: the steps AHEAD from MIX4 need a MIX at step 1, but the last one is at step 0. \
     Choose another start or fewer steps",
    &["too-few-sites"]
)]
#[case::steps_out_of_the_grid(
    "x = AHEAD(TILE4, 2)",
    "line 4: tile TILE4 has no tile 2 steps AHEAD, because the last one is at step 1. Choose \
     another start or fewer steps",
    &["outside-grid"]
)]
#[case::unknown_pin(
    "x = MIX1.NO",
    "line 4: Bel MIX1 has no pin `NO`. It has `I`, `O`, `I0` and `I1`",
    &["unknown-pin"]
)]
#[case::unknown_wire(
    "x = TILE1/TWINO",
    "line 4: tile TILE1 has no wire `TWINO`. The closest one is `TWIN0`",
    &["unknown-wire"]
)]
#[case::macro_in_a_block(
    "for i in 0..1 {\n  macro m() {\n  }\n}",
    "line 5: a `macro` is only possible at file level. Move it out of the block",
    &["nested-definition"]
)]
#[case::return_at_file_level(
    "return 1",
    "line 4: a `return` is only possible in a `fn`. Give the value a name in place of it",
    &["return-outside-function"]
)]
#[case::hardware_in_a_function(
    "fn f() -> Int {\n  MIX1 {}\n  return 1\n}\nx = f()",
    "line 5 (via inst f on line 8): a `fn` only computes a value, so the configuration of a \
     Bel is not possible. Use a `macro`",
    &["hardware-in-function"]
)]
#[case::instance_without_a_name(
    "macro m() {\n}\nm()",
    "line 6: an instance of macro `m` needs a name. Write `NAME = m(...)`",
    &["unnamed-instance"]
)]
#[case::result_without_a_name(
    "fn f() -> Int {\n  return 1\n}\nf()",
    "line 7: the result of `f` is not used. Write `NAME = f(...)`",
    &["unused-result"]
)]
#[case::name_for_a_statement(
    "x = prohibit(MIX1)",
    "line 4: `prohibit` gives no value. Write the call on a line of its own",
    &["no-result"]
)]
#[case::bel_configured_twice(
    "macro m(at: Bel) {\n  at {}\n}\na = m(MIX1)\nb = m(MIX1)",
    "line 5 (via inst b on line 8): Bel MIX1 is already configured on line 5 (via inst a on \
     line 7). Put all its entries there",
    &["configured-twice"]
)]
#[case::name_of_two_cells_in_a_loop(
    "for m in [MIX1, MIX2] {\n  c = m {}\n}",
    "line 5: `c` is already the name of another cell on line 5. In a loop, write `c[m]`",
    &["shared-name"]
)]
#[case::name_of_two_nets_in_a_loop(
    "for m in [MIX1, MIX2] {\n  c = m.O ~> PAD1.D\n}",
    "line 5: `c` is already the name of another net on line 5. In a loop, write `c[m]`",
    &["shared-name"]
)]
#[case::two_names_for_one_net(
    "a = MIX1.O ~> MIX2.I0\nb = MIX1.O ~> MIX2.I1",
    "line 5: this net is already called `a` on line 4. Remove the name `b`",
    &["two-net-names"]
)]
#[case::two_drivers(
    "a = MIX1.O ~> MIX2.I0\nb = [MIX2.O ~> MIX2.I1, a ~> MIX3.I0]",
    "line 5: this net starts at MIX1.O and at MIX2.O. Make a net for each of them\nline 5: \
     this net is already called `a` on line 4. Remove the name `b`",
    &["two-drivers", "two-net-names"]
)]
#[case::no_net_at_the_start(
    "TILE1/TAP ~> MIX2.I1",
    "line 4: no net reaches wire TILE1/TAP, where this path starts. Start it at a pin, or \
     write a path to that wire",
    &["no-net-at-wire"]
)]
#[case::wire_or_value(
    "RAIL = 1\nMIX1.O -> TILE1/TAP_OUT ~> RAIL",
    "line 5: `RAIL` is a value and also wire TILE1/RAIL. Write `TILE1/RAIL` for the wire",
    &["ambiguous-name"]
)]
#[case::option_or_value(
    "RISING = \"FALLING\"\nMIX1 {\n  CLOCK = RISING\n}",
    "line 6: `RISING` is a value and also an option of CLOCK. Write the option in double \
     quotes",
    &["ambiguous-name"]
)]
#[case::input_or_value(
    "I0 = true\nMIX1 {\n  TABLE.LOW = I0\n}",
    "line 6: `I0` is a value and also an input of TABLE. Rename the value",
    &["ambiguous-name"]
)]
#[case::list_inside_a_path(
    "MIX1.O ~> [MIX2.I0] ~> MIX3.I0",
    "line 4: only the last step of a path can be a list. Write a path for each item",
    &["list-inside-path"]
)]
#[case::empty_end(
    "MIX1.O ~> bels([])",
    "line 4: the path ends at a list without items. Remove it, or add an item",
    &["empty-end"]
)]
#[case::constant_inside_a_path(
    "MIX1.O ~> 1'b0",
    "line 4: a constant can only start a path. Write a path from it for this part",
    &["constant-inside-path"]
)]
#[case::number_in_a_path(
    "MIX1.O ~> 3",
    "line 4: a step of a path needs a Pin, a Wire or a Pip, but this is the Int 3",
    &["wrong-type"]
)]
#[case::unknown_wire_after_a_wire(
    "MIX1.O -> TILE1/TAP_OUT -> TAP_OUTT",
    "line 4: tile TILE1 has no wire `TAP_OUTT`. The closest one is `TAP_OUT`",
    &["unknown-wire"]
)]
#[case::path_as_an_argument(
    "prohibit(MIX1.O ~> MIX2.I0)",
    "line 4: a path as an argument is one PIP inside a tile. Make a net for a longer path",
    &["path-argument"]
)]
#[case::no_path_through_a_bel(
    "MIX1.I0 -> MIX1.O",
    "line 4: site MIX1 has no path from I0 to O. Its paths are `MIX1(I -> O)`",
    &["no-path-through"]
)]
#[case::line_without_a_tile(
    "NO.A.B[3:0]",
    "line 4: `NO` is not a tile of the device, so this line is not a FASM feature. Correct it",
    &["not-a-feature"]
)]
#[case::line_with_a_text(
    "TILE1.A = \"b\"",
    "line 4: `TILE1` is a tile, so this line must be a FASM feature with a number as its \
     value",
    &["not-a-feature-value"]
)]
#[case::configured_tile(
    "TILE1 {}",
    "line 4: `{ }` configures a Bel, but this is the Loc TILE1",
    &["wrong-type"]
)]
#[case::unknown_option(
    "MIX1 {\n  CLOCK = RISIN\n}",
    "line 5: setting CLOCK of site MIX1 has no option RISIN. Its options are RISING, FALLING",
    &["unknown-option"]
)]
#[case::unknown_setting(
    "MIX1 {\n  CLOK = RISING\n}",
    "line 5: site MIX1 has no setting 'CLOK'. Its settings are CLOCK, TABLE, LEVEL",
    &["unknown-setting"]
)]
#[case::wrong_type_of_a_setting(
    "MIX1 {\n  CLOCK = true\n}",
    "line 5: setting CLOCK needs a Str, a FASM value or an Int that is not negative, but \
     this is the Bool true",
    &["wrong-type"]
)]
#[case::unknown_input(
    "MIX1 {\n  TABLE.LOW = A1\n}",
    "line 5: output LOW of LUT TABLE of site MIX1 has no input A1. Its inputs are I0, I1",
    &["unknown-lut-input"]
)]
#[case::unknown_output(
    "MIX1 {\n  TABLE.O = I0\n}",
    "line 5: LUT TABLE of site MIX1 has no output O. Its outputs are LOW, HIGH",
    &["unknown-lut-output"]
)]
#[case::wrong_function(
    "MIX1 {\n  TABLE.LOW = 3\n}",
    "line 5: the function of a LUT needs an input of the LUT, a Bool, `1'b0` or `1'b1`, but \
     this is the Int 3",
    &["wrong-type"]
)]
#[case::wrong_value_of_a_feature(
    "MIX1 {\n  INIT[1] = MIX1\n}",
    "line 5: feature INIT needs a FASM value or an Int that is not negative, but this is the \
     Bel<MIX> MIX1",
    &["wrong-type"]
)]
#[case::negative_bit(
    "MIX1 {\n  INIT[-1] = 1\n}",
    "line 5: an index needs an Int from 0 to 4294967295, but this is the Int -1",
    &["wrong-type"]
)]
#[case::value_that_does_not_fit(
    "MIX1 {\n  L0 = 2\n}",
    "line 5: value 2 does not fit in width 1 for feature L0",
    &["invalid-feature"]
)]
#[case::import_that_is_not_read(
    "import \"lib.fasmpp\"\nx = y",
    "line 4: the file 'lib.fasmpp' is not read. Read the design with `load_design`",
    &["unread-import"]
)]
fn wrong_program_names_the_fault(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] text: &str,
    #[case] fault: &str,
    #[case] expected: &[&str],
) {
    let error = evaluated(&fabric, text).unwrap_err();
    assert_eq!(
        (error.to_string(), codes(&error)),
        (fabric.fill(fault), expected.to_vec())
    );
}

#[rstest]
#[case::use_of_a_faulty_name("a = b\nc = a\nd = c.e + 1\nf = 1 + true\n", &["unknown-name", "wrong-type"])]
#[case::first_step_of_a_loop("for i in 0..9 {\n  a[i] = b\n}\nc = a[3]\n", &["unknown-name"])]
#[case::names_that_a_fault_leaves_out("if a {\n  b = 1\n}\nc = b\n", &["unknown-name"])]
#[case::every_entry("MIX1 {\n  A = B\n  CLOCK = C\n}\n", &["unknown-setting", "unknown-option"])]
#[case::path_that_a_fault_leaves_out(
    "MIX1.O ~> a -> TILE1/TAP\nTILE1/TAP ~> MIX1.I0\n",
    &["unknown-name"]
)]
#[case::recursion_without_an_end(
    "fn f(n: Int) -> Int {\n  return f(n + 1)\n}\na = f(0)\n",
    &["deep-calls"]
)]
#[case::list_of_lists_without_an_end(
    "a[0] = []\nfor i in 1..70000 {\n  a[i] = [a[i - 1]]\n}\n",
    &["deep-value"]
)]
#[case::long_range("a = 0..16777216\nb = 0..16777217\n", &["long-range"])]
fn evaluation_goes_on_after_a_fault(#[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(codes(&evaluated(&COLUMN, text).unwrap_err()), expected);
}

#[rstest]
#[case::with_a_name(
    "import \"lib.fasmpp\" as lib\nimport \"lib.fasmpp\" as lib\na = lib.m(MIX2)\n\
     a.c.O ~> lib.top.I0\n",
    "lib.top = MIX1 {}\na.c = MIX2 {\n  L1\n}\n\na.c.O ~> lib.top.I0\n"
)]
#[case::without_a_name(
    "import \"lib.fasmpp\"\nimport \"other.fasmpp\"\na = m(MIX2)\na.c.O ~> top.I0\nb = more\n",
    "top = MIX1 {}\na.c = MIX2 {\n  L1\n}\n\na.c.O ~> top.I0\n"
)]
fn import_brings_the_names_of_a_file(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] main: &str,
    #[case] expected: &str,
) {
    let folder = tempfile::tempdir().unwrap();
    let lib = "bit = 1\ntop = MIX1 {}\nmacro m(at: Bel) {\n  c = at {\n    L1 = bit\n  }\n}\n";
    let files = [
        ("main.fasmpp", main),
        ("lib.fasmpp", &lib.replace("L1 = bit", "L1")),
        ("other.fasmpp", "import \"lib.fasmpp\"\nmore = bit + 1\n"),
    ];
    for (name, statements) in files {
        let text = fabric.fill(&format!("{HEADER}{statements}"));
        fs::write(folder.path().join(name), text).unwrap();
    }
    let program = load_program(&folder.path().join("main.fasmpp")).unwrap();
    let design = evaluate(&program, &fabric.device()).unwrap();
    assert_eq!(flat(&design, &fabric), fabric.fill(expected));
}

#[rstest]
#[case::bel("MIX2", "unused {}", "reserved-site")]
#[case::bel_that_a_path_passes(
    "MIX1",
    "PAD1.Z -> TILE1/TWIN0 -> TAP -> MIX1.I -> MIX1.O",
    "reserved-site"
)]
#[case::wire("TILE1/TWIN0", "PAD1.Z -> TILE1/TWIN0 -> TAP", "reserved-wire")]
#[case::pip("TILE1/TWIN0 -> TAP", "PAD1.Z -> TILE1/TWIN0 -> TAP", "prohibited-pip")]
#[case::region(
    "region(TILE1, TILE1)",
    "PAD1.Z -> TILE1/TWIN0 -> TAP",
    "reserved-site"
)]
fn prohibited_part_is_not_for_a_macro_either(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] part: &str,
    #[case] use_of_it: &str,
    #[case] code: &str,
) {
    let statement = use_of_it.replace("unused", "MIX2");
    let text = format!("prohibit({part})\nmacro m() {{\n  {statement}\n}}\na = m()\n");
    let design = evaluated(&fabric, &text).unwrap();
    let error = compile(&design, &fabric.device()).unwrap_err();
    assert!(codes(&error).contains(&code), "{error}");
}

#[rstest]
fn gap_goes_around_a_prohibited_pip(#[values(COLUMN, ROW)] fabric: Names) {
    let device = fabric.device();
    let routed = |prohibit: &str| {
        let text = format!("{prohibit}\nPAD1.Z ~> TILE2/GOAL\n");
        let design = evaluated(&fabric, &text).unwrap();
        let routed = route(&design, &device, &RouteOptions::default()).unwrap();
        flat(&routed, &fabric).lines().last().unwrap().to_owned()
    };
    let direct = "PAD1.Z -> TILE1/RAIL -> TILE2/GOAL";
    assert_eq!(routed(""), fabric.fill(direct));
    let around = "PAD1.Z -> TILE1/EAST -> TILE2/GOAL";
    assert_eq!(routed("prohibit(TILE2/RAIL -> GOAL)"), fabric.fill(around));
}

#[rstest]
fn macro_is_evaluated_at_each_bel(#[values(COLUMN, ROW)] fabric: Names) {
    let device = fabric.device();
    let program = program(&fabric, &format!("{STAGE}other = MIX1 {{}}\n"));
    let bels = ["MIX1", "MIX3", "MIX4", "PAD1"];
    let bels = bels.map(|bel| device.site(&fabric.fill(bel)).unwrap());
    let expression = parse_expression("line<stage, 2>").unwrap();
    let designs = evaluate_macro(&program, &expression, &device, &bels).unwrap();
    let found: Vec<_> = designs
        .iter()
        .map(|design| match design {
            Ok(design) => Ok(flat(design, &fabric).lines().last().unwrap().to_owned()),
            Err(error) => Err(codes(error)),
        })
        .collect();
    assert_eq!(
        found,
        [
            Ok("s[0].mix.O ~> s[1].mix.I0".to_owned()),
            Ok("s[0].mix.O ~> s[1].mix.I0".to_owned()),
            Err(vec!["too-few-sites"]),
            Err(vec!["wrong-type"]),
        ]
    );
    let wrong = parse_expression("line").unwrap();
    let error = evaluate_macro(&program, &wrong, &device, &bels).unwrap_err();
    assert_eq!(codes(&error), ["wrong-generics"]);
}

#[rstest]
#[case::net_of_the_file("n ~> at.I0", "outer-net")]
#[case::bel_of_the_file("top.O ~> at.I0", "")]
fn macro_at_a_bel_is_without_its_file(#[case] statement: &str, #[case] code: &str) {
    let device = COLUMN.device();
    let text =
        format!("top = MIX1 {{}}\nn = top.O ~> MIX2.I0\nmacro m(at: Bel) {{\n  {statement}\n}}\n");
    let bel = device.site(&COLUMN.fill("MIX3")).unwrap();
    let expression = parse_expression("m").unwrap();
    let designs = evaluate_macro(&program(&COLUMN, &text), &expression, &device, &[bel]).unwrap();
    match &designs[..] {
        [Ok(design)] => assert_eq!((design.items.len(), code), (3, "")),
        [Err(error)] => assert_eq!(codes(error), [code]),
        _ => panic!("there is one design for each Bel"),
    }
}

#[rstest]
#[case::statements_of_version_1(
    "inst \"core/cell_with_a_long_name$1\" MIX at MIX1 {\n  L0\n}\ninst \"pad\" PAD at PAD1 {\n}\n\
     net \"n[0]\" {\n  outpin \"pad\" Z\n  pip TILE1 PAD_OUT -> TWIN0\n  pip TILE1 TWIN0 -> TAP\n  inpin \"core/cell_with_a_long_name$1\" I\n}\n",
    "`core/cell_with_a_long_name$1` = MIX1 {\n  L0\n}\npad = PAD1 {}\n\n\
     n[0] = [\n  pad.Z -> TILE1/PAD_OUT,\n  TILE1/PAD_OUT -> TWIN0,\n  TILE1/TWIN0 -> TAP,\n  TILE1/TAP -> `core/cell_with_a_long_name$1`.I,\n]\n",
    &[]
)]
#[case::names_that_no_program_can_define(
    "inst \"a\" MIX at MIX1 {\n}\ninst \"a.b\" PAD at PAD1 {\n}\ninst \"up\" PAD at PAD2 {\n}\n\
     net \"a\" {\n  outpin \"a.b\" Z\n  pip TILE1 PAD_OUT -> TWIN0\n  pip TILE1 TWIN0 -> TAP\n  inpin \"a\" I\n}\n\
     net \"up.x\" {\n  outpin \"up\" Z\n  pip TILE2 PAD_OUT -> TWIN0\n  pip TILE2 TWIN0 -> TAP\n}\n",
    "a = MIX1 {}\n`a.b` = PAD1 {}\nPAD2 {}\n\n\
     `a.b`.Z -> TILE1/PAD_OUT\nTILE1/PAD_OUT -> TWIN0\nTILE1/TWIN0 -> TAP\nTILE1/TAP -> a.I\n\
     `up.x` = [PAD2.Z -> TILE2/PAD_OUT, TILE2/PAD_OUT -> TWIN0, TILE2/TWIN0 -> TAP]\n",
    &[("up", "PAD2"), ("a", "a.b.Z")]
)]
fn older_design_has_a_text(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: &str,
    #[case] expected: &str,
    #[case] renamed: &[(&str, &str)],
) {
    let text = format!("fasmpp 1\ndesign \"d\" part \"PART\"\n{items}");
    let design = fasm::parse_design(&fabric.fill(&text)).unwrap();
    let device = fabric.device();
    let flat = flat_program(&design, &device).unwrap();
    let names = flat
        .renamed
        .iter()
        .map(|lost| (&*lost.name, lost.new_name.clone()));
    let names: Vec<_> = names.collect();
    let renamed = renamed.iter().map(|&(name, new)| (name, fabric.fill(new)));
    assert_eq!(names, renamed.collect::<Vec<_>>());
    let text = flat.program.to_string();
    assert_eq!(text, fabric.fill(&format!("{HEADER}{expected}")));
    let program = parse_program(&text, FileId::MAIN).unwrap();
    let evaluated = evaluate(&program.into(), &device).unwrap();
    let fasm = |design| fasm::to_canonical_text(compile(design, &device).unwrap());
    assert_eq!(fasm(&evaluated), fasm(&design));
}

#[test]
fn library_lists_each_function() {
    let signatures: Vec<_> = LIBRARY.iter().map(ToString::to_string).collect();
    assert_eq!(signatures[0], "up(from: Loc | Bel, by: Int) -> Loc | Bel");
    assert_eq!(
        signatures.last().unwrap(),
        "prohibit(what: Bel | Wire | Pip | List<Bel | Wire | Pip>)"
    );
}

/// A text of a mebibyte, which costs more steps than a name.
const LONG_TEXT: &str = "\
fn long(n: Int) -> Str {
  if n == 0 {
    return \"0123456789012345678901234567890123456789012345678901234567890123\"
  }
  return long(n - 1) + long(n - 1)
}
t = long(14)
";

#[rstest]
#[case::loop_of_a_file("for i in 0..2000 {\n  x = t + t\n}\ny = NONE\n")]
#[case::calls_in_calls(
    "fn f(n: Int, t: Str) -> Int {\n  if n == 0 {\n    x = t + t\n    return 1\n  }\n  \
     return f(n - 1, t) + f(n - 1, t)\n}\nx = f(30, t)\n"
)]
#[case::calls_in_a_loop(
    "macro m(t: Str) {\n  x = t + t\n}\nfor i in 0..2000 {\n  a[i] = m(t)\n}\n"
)]
fn long_run_ends_with_one_fault(#[values(COLUMN, ROW)] fabric: Names, #[case] statements: &str) {
    let statements = &format!("{LONG_TEXT}{statements}");
    let error = evaluated(&fabric, statements).unwrap_err();
    assert_eq!(codes(&error), ["long-run"], "{error}");
    let text = error.diagnostics[0].fault.to_string();
    assert_eq!(
        text,
        "the loops and calls take more than 16777216 steps, which is the limit. Use shorter \
         ranges, or end a recursion earlier"
    );
}

/// The program without its `§`, and the byte where that was.
fn marked(fabric: &Names, statements: &str) -> (LoadedProgram, u32) {
    let text = fabric.fill(&format!("{HEADER}{statements}"));
    let (before, after) = text.split_once('§').unwrap();
    let program = parse_program(&format!("{before}{after}"), FileId::MAIN).unwrap();
    (program.into(), before.len() as u32)
}

/// Each value as `NAME: TYPE = VALUE`.
fn typed(values: &[NamedValue]) -> Vec<String> {
    let typed = |NamedValue {
                     name, kind, text, ..
                 }: &NamedValue| format!("{name}: {kind} = {text}");
    values.iter().map(typed).collect()
}

#[rstest]
#[case::variable("a = 1\nb = §a + 1\n", &["a: Int = 1"], Some("a = 1"), 0)]
#[case::own_name("§a = \"x\"\n", &["a: Str = \"x\""], Some("a = "), 0)]
#[case::parameter_of_one_call(
    "macro m(n: Int) {\n  x = §n\n}\nu = m(3)\n",
    &["n: Int = 3"], Some("n: Int"), 1
)]
#[case::first_values_of_many_calls(
    "macro m(n: Int) {\n  x = §n\n}\nfor i in 0..9 {\n  u[i] = m(div(i, 2) * 2)\n}\n",
    &["n: Int = 0", "n: Int = 2", "n: Int = 4", "n: Int = 6"], Some("n: Int"), 9
)]
#[case::name_in_an_instance(
    "macro m() {\n  q = MIX1.O\n}\nu = m()\nx = u.§q\n",
    &["u.q: Pin = MIX1.O"], Some("q = MIX1"), 0
)]
#[case::device("x = §MIX2\n", &["MIX2: Bel<MIX> = MIX2"], None, 0)]
fn name_at_a_place_has_its_values(
    #[case] statements: &str,
    #[case] expected: &[&str],
    #[case] origin: Option<&str>,
    #[case] calls: usize,
) {
    let fabric = COLUMN;
    let (program, byte) = marked(&fabric, statements);
    let found = name_at(&program, &fabric.device(), FileId::MAIN, byte).unwrap();
    let values = found.meanings.iter().map(|meaning| match meaning {
        NameMeaning::Value(value) => value.clone(),
        other => panic!("{other:?} is not a value"),
    });
    let expected: Vec<_> = expected.iter().map(|text| fabric.fill(text)).collect();
    assert_eq!(typed(&values.collect::<Vec<_>>()), expected);
    assert_eq!(found.calls, calls);
    let text = fabric.fill(&format!("{HEADER}{}", statements.replace('§', "")));
    let start = found.origin.map(|(_, range)| range.start as usize);
    let origin = origin.map(|origin| fabric.fill(origin));
    assert_eq!(start, origin.map(|origin| text.find(&origin).unwrap()));
}

#[rstest]
#[case::driver_of_a_net("pad = PAD1 {}\n§n = pad.Z ~> MIX1.I\n", Some("PAD1.Z"))]
#[case::driver_after_the_name(
    "§n = TILE1/TWIN0 ~> MIX1.I\nPAD1.Z ~> TILE1/TWIN0\n",
    Some("PAD1.Z")
)]
#[case::no_driver("§n = TILE1/TWIN0 ~> MIX1.I\n", None)]
fn name_of_a_net_has_its_driver(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] statements: &str,
    #[case] expected: Option<&str>,
) {
    let (program, byte) = marked(&fabric, statements);
    let found = name_at(&program, &fabric.device(), FileId::MAIN, byte).unwrap();
    let [NameMeaning::Value(value)] = &found.meanings[..] else {
        panic!("{found:?} has not one value");
    };
    let driver = expected.map(|driver| fabric.fill(driver));
    assert_eq!(value.subject, Subject::Net { driver });
}

#[rstest]
#[case::file_level("a = 1\n§\nb = 2\n", None, "a: Int = 1")]
#[case::end_of_the_file("a = 1\nb = 2\n§", None, "a: Int = 1, b: Int = 2")]
#[case::macro_that_is_called(
    "macro m(n: Int) {\n  x = n\n  §\n}\nu = m(3)\n",
    None,
    "m: Macro = m, n: Int = 3, x: Int = 3"
)]
#[case::first_turn_of_a_loop("for i in 5..9 {\n  x[i] = i§\n}\n", None, "i: Int = 5")]
#[case::instance(
    "macro m() {\n  d = MIX1.I\n  q = MIX1.O\n}\nu = m()\n§",
    Some("u"),
    "d: Pin = MIX1.I, q: Pin = MIX1.O"
)]
fn names_at_a_place_have_their_values(
    #[case] statements: &str,
    #[case] owner: Option<&str>,
    #[case] expected: &str,
) {
    let fabric = COLUMN;
    let (program, byte) = marked(&fabric, statements);
    let owner = owner.map(|owner| parse_expression(owner).unwrap());
    let device = fabric.device();
    let found = names_at(&program, &device, FileId::MAIN, byte, owner.as_ref()).unwrap();
    let Reachable::Names(names) = found else {
        panic!("{found:?} is not a list of names");
    };
    assert_eq!(typed(&names).join(", "), fabric.fill(expected));
}

#[rstest]
#[case::macro_without_a_call("macro m(n: Int) {\n  x = §n\n}\n")]
#[case::keyword("§for i in 0..2 {\n}\n")]
fn name_that_no_evaluation_reads_has_no_value(#[case] statements: &str) {
    let (program, byte) = marked(&COLUMN, statements);
    assert_eq!(
        name_at(&program, &COLUMN.device(), FileId::MAIN, byte),
        None
    );
}
