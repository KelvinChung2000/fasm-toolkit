use fasm_assemble::{RouteOptions, compile, route};
use fasm_device::Constant;
use fasm_elaborate::{
    DesignError, FlatProgram, Hardware, LIBRARY, NameMeaning, NamedValue, Reachable, Subject,
    evaluate, flat_program, load_design, name_at, names_at,
};
use fasmpp::language::{LoadedProgram, parse_expression, parse_program};
use fasmpp::{Design, FileId, Item, Net, NetStatement, NetStatementKind, Pin, RouteStart, Step};
use rstest::rstest;
use std::fs;

use crate::support::names::{COLUMN, Names, ROW, codes};
use crate::support::program::{HEADER, LONG_TEXT, STAGE};

/// The design of a program whose first statement is on line 3.
fn evaluated(fabric: &Names, statements: &str) -> Result<Design, DesignError> {
    fabric.evaluated(&format!("\n{statements}"))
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
    fabric.written(design)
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
#[case::bits(
    "macro table<init: Bits>(at: Bel<MIX>) {\n  t = at {\n    TABLE = init\n  }\n}\n\
     fn first(of: List<Bits>) -> Bits {\n  return of[0]\n}\n\
     u = table<8'hAA>(MIX1)\nones = [4'hF, 'd1]\nlow = 1'b0\n\
     MIX2 {\n  INIT[3:0] = first(ones)\n  if 8'h0F == 4'hF & 1'b1 != low {\n    TABLE.HIGH = low\n  }\n}\n\
     low ~> MIX1.I0\n",
    "u.t = MIX1 {\n  TABLE = 8'hAA\n}\nMIX2 {\n  INIT[3:0] = 4'hF\n  TABLE.HIGH = 1'b0\n}\n\n\
     1'b0 ~> u.t.I0\n"
)]
#[case::equality_in_generics(
    "macro m<is_first: Bool, N: Int>(at: Bel) {\n  if is_first {\n    c = at {}\n  }\n}\n\
     for i in 0..3 {\n  u[i] = m<i == 0, 1>(MIX1)\n  v[i] = m<i != 0 & (i < 2), 1>(MIX2)\n}\n",
    "u[0].c = MIX1 {}\nv[1].c = MIX2 {}\n"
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
#[case::offsets(
    "macro row<N: Int, by: Offset>(base: Bel<MIX>) {\n  for i in 0..N {\n    \
       c[i] = base + by * i {}\n  }\n}\n\
     r = row<2, STRIDE>(MIX3)\nback = MIX3 - STRIDE\nback {}\n\
     step = -STRIDE + 2 * STRIDE\nif step == STRIDE & step != (0, 0) {\n  \
       PAD1.Z ~> (TILE1 + step)/TWIN0 ~> (MIX1 + (0, 0)).I0\n}\n",
    "r.c[0] = MIX3 {}\nr.c[1] = MIX4 {}\nMIX2 {}\nPAD1 {}\nMIX1 {}\n\nPAD1.Z ~> TILE2/TWIN0 ~> MIX1.I0\n"
)]
#[case::next_bels(
    "FIRST_KNOB ~+ STRIDE {}\nNEXT_KNOB ~+ -STRIDE {}\nMIX4 ~+ STRIDE * -3 {}\n\
     MIX2 ~+ (0, 0) {}\n",
    "NEXT_KNOB {}\nFIRST_KNOB {}\nMIX1 {}\nMIX2 {}\n"
)]
#[case::constants(
    "1'b0 ~> MIX1.I0\n1'b0 ~> [MIX2.I0, MIX2.I1]\none = 1'b1 ~> MIX1.I1\none ~> MIX3.I0\n",
    "MIX1 {}\nMIX2 {}\nMIX3 {}\n\n\
     1'b0 ~> MIX1.I0\ngnd = [1'b0 ~> MIX2.I0, 1'b0 ~> MIX2.I1]\n\
     one = [1'b1 ~> MIX1.I1, 1'b1 ~> MIX3.I0]\n"
)]
#[case::wire_beside_the_bel_of_a_macro(
    "macro tap(at: Bel<MIX>) {\n  c = at {}\n  entry = (loc(at) + STRIDE)/TWIN0\n  \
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
    let design = fabric
        .evaluated(text)
        .unwrap_or_else(|error| panic!("{error}"));
    let text = flat(&design, &fabric);
    assert_eq!(text, fabric.fill(expected));
    assert_eq!(evaluated(&fabric, &text).unwrap(), design);
}

#[rstest]
#[case::unknown_name(
    "x = y",
    "line 3: no name is called `y`. Define it above this line",
    &["unknown-name"]
)]
#[case::unknown_name_like_no_other(
    "one = 1\ntwo = on",
    "line 4: no name is called `on`. Define it above this line",
    &["unknown-name"]
)]
#[case::name_twice(
    "a = MIX1\na = MIX2",
    "line 4: `a` already has a value on line 3. Choose another name",
    &["name-twice"]
)]
#[case::name_below_a_value(
    "x = 7\nx.y = 3",
    "line 4: `x` already has a value on line 3. Choose another name",
    &["name-twice"]
)]
#[case::name_two_steps_below_a_value(
    "x[0].`y/z` = 7\nx[0].`y/z`.a[1] = 3",
    "line 4: x[0].`y/z` already has a value on line 3. Choose another name",
    &["name-twice"]
)]
#[case::name_of_the_library(
    "loc = 1",
    "line 3: `loc` is a function of the library, so it cannot get a value. Choose another name",
    &["taken-name"]
)]
#[case::name_of_a_tile(
    "TILE1 = 1",
    "line 3: `TILE1` is a tile of the device, so it cannot get a value. Choose another name",
    &["taken-name"]
)]
#[case::parameter_twice(
    "macro m(a: Int, a: Int) {\n}",
    "line 3: `a` already has a value on line 3. Choose another name",
    &["name-twice"]
)]
#[case::name_of_a_bel(
    "`MIX1` = PAD1 {}",
    "line 3: `MIX1` is a Bel of the device, so it cannot get a value. Choose another name",
    &["taken-name"]
)]
#[case::wrong_argument(
    "fn f(n: Int) -> Int {\n  return n\n}\nx = f(true)",
    "line 6: parameter `n` of `f` needs an Int, but this is the Bool true",
    &["wrong-type"]
)]
#[case::wrong_result(
    "fn f() -> List<Bel> {\n  return [1]\n}\nx = f()",
    "line 3 (via f(...) on line 6): `f` must return a List<Bel>, but this is a List",
    &["wrong-type"]
)]
#[case::no_return(
    "fn f(n: Int) -> Int {\n  if n > 1 {\n    return n\n  }\n}\nx = f(1)",
    "line 3 (via f(...) on line 8): `f` ends without a `return`. Add one",
    &["no-return"]
)]
#[case::wrong_count(
    "x = f(1)\nfn f() -> Int {\n  return 1\n}",
    "line 3: `f` takes 0 arguments, but this call has 1",
    &["wrong-count"]
)]
#[case::wrong_type_of_a_bel(
    "macro m(at: Bel<PAD>) {\n}\nx = m(MIX1)",
    "line 5: parameter `at` of `m` needs a Bel<PAD>, but this is the Bel<MIX> MIX1",
    &["wrong-type"]
)]
#[case::no_generics(
    "macro m<N: Int>() {\n}\nx = m()",
    "line 5: macro `m` takes 1 argument in `< >` (N: Int), but this one has 0",
    &["wrong-generics"]
)]
#[case::wrong_generic(
    "macro m<N: Int>() {\n}\nx = m<MIX1>()",
    "line 5: parameter `N` of `m` needs an Int, but this is the Bel<MIX> MIX1",
    &["wrong-type"]
)]
#[case::generics_without_parameters(
    "macro m() {\n}\nx = m<1>()",
    "line 5: macro `m` takes 0 arguments in `< >`, but this one has 1",
    &["wrong-generics"]
)]
#[case::condition_that_is_a_number(
    "if 1 {\n}",
    "line 3: the condition of an `if` needs a Bool, but this is the Int 1",
    &["wrong-type"]
)]
#[case::loop_over_a_number(
    "for i in 3 {\n}",
    "line 3: a `for` needs a List, but this is the Int 3",
    &["wrong-type"]
)]
#[case::compared_types(
    "x = 1 == true",
    "line 3: `==` compares two values of one type, but these are the Int 1 and the Bool true",
    &["different-types"]
)]
#[case::compared_lists(
    "x = [1] == [1]",
    "line 3: `==` cannot compare lists, nets, macros and instances. Compare two values of one \
     type, which is Int, Bool, Str, Bits, Loc, Offset, Bel, Wire, Pip or Pin",
    &["not-comparable"]
)]
#[case::number_and_list(
    "x = 1 != [1]",
    "line 3: `!=` cannot compare lists, nets, macros and instances. Compare two values of one \
     type, which is Int, Bool, Str, Bits, Loc, Offset, Bel, Wire, Pip or Pin",
    &["not-comparable"]
)]
#[case::bits_and_number(
    "x = 4'h1 == 1",
    "line 3: `==` compares two values of one type, but these are the Bits 4'h1 and the Int 1",
    &["different-types"]
)]
#[case::number_for_bits(
    "macro m(n: Bits) {\n}\nx = m(1)",
    "line 5: parameter `n` of `m` needs a Bits, but this is the Int 1",
    &["wrong-type"]
)]
#[case::sum_of_bits(
    "x = 4'h1 + 4'h1",
    "line 3: the left side of `+` needs an Int, but this is the Bits 4'h1",
    &["wrong-type"]
)]
#[case::number_and_text(
    "x = 1 + \"a\"",
    "line 3: the right side of `+` needs an Int, but this is the Str \"a\"",
    &["wrong-type"]
)]
#[case::text_and_number(
    "x = \"a\" + 1",
    "line 3: the right side of `+` needs a Str, but this is the Int 1",
    &["wrong-type"]
)]
#[case::overflow(
    "x = 9223372036854775807 + 1",
    "line 3: the result of `+` does not fit in 64 bits. Use smaller numbers",
    &["overflow"]
)]
#[case::division_by_zero(
    "x = div(1, 0)",
    "line 3: the second number of `div` is 0. Use another one",
    &["division-by-zero"]
)]
#[case::missing_argument_of_the_library(
    "x = wire(TILE1)",
    "line 3: `wire` takes 2 arguments (at: Loc, name: Str), but this call has 1",
    &["wrong-count"]
)]
#[case::index_beyond_the_end(
    "x = [1, 2][2]",
    "line 3: `[1, 2]` has no item 2. Its items are 0 to 1",
    &["unknown-item"]
)]
#[case::function_without_a_call(
    "x = loc",
    "line 3: `loc` is a function, not a value. Call it, as in `loc(...)`",
    &["function-as-value"]
)]
#[case::name_after_a_number(
    "x = 1\ny = x.z",
    "line 4: `.z` needs a Loc | Bel | Instance, but this is the Int 1",
    &["wrong-type"]
)]
#[case::call_of_a_number(
    "x = 1(2)",
    "line 3: a call needs a function or a macro, but this is the Int 1",
    &["wrong-type"]
)]
#[case::names_with_a_gap(
    "s[0] = 1\ns[2] = 1\nx = len(s)",
    "line 5: `s` is not a list, because its names are not the numbers from 0 on without a \
     gap. Name one of its parts",
    &["not-a-list"]
)]
#[case::unknown_part_of_a_group(
    "s.a = 1\nx = s.b",
    "line 4: `s` has no name `b`. It has only `a`",
    &["unknown-field"]
)]
#[case::unknown_name_of_an_instance(
    "macro m() {\n  k = 1\n}\ni = m()\nx = i.z",
    "line 7: instance `i` has no name `z`. It has only `k`",
    &["unknown-field"]
)]
#[case::next_bel_after_the_last(
    "x = MIX2 ~+ STRIDE * 3",
    "line 3: the grid has only 2 more MIX from MIX2 in the direction of THREE_ON. Start at another \
     Bel, or use a smaller offset",
    &["too-few-bels"]
)]
#[case::next_bel_in_two_directions(
    "x = MIX1 ~+ (3, -2)",
    "line 3: `~+` goes along the columns or along the rows, but (3, -2) does both. Write one `~+` \
     for each",
    &["two-directions"]
)]
#[case::next_of_a_tile(
    "x = TILE1 ~+ STRIDE",
    "line 3: the left side of `~+` needs a Bel, but this is the Loc TILE1",
    &["wrong-type"]
)]
#[case::number_for_the_next_bel(
    "x = MIX1 ~+ 1",
    "line 3: the right side of `~+` needs an Offset, but this is the Int 1",
    &["wrong-type"]
)]
#[case::offset_out_of_the_grid(
    "x = TILE1 + (-9, -9)",
    "line 3: TILE1 moved by (-9, -9) is at CORNER, but the grid of the device has EDGES. Use \
     another offset",
    &["outside-device"]
)]
#[case::offset_to_a_tile_without_the_bel(
    "x = MIX4 + STRIDE",
    "line 3: MIX4 moved by STRIDE is in tile LAST, which has no MIX at the same place. Use another \
     offset",
    &["no-bel-at-offset"]
)]
#[case::number_for_an_offset(
    "x = MIX1 + 1",
    "line 3: the right side of `+` needs an Offset, but this is the Int 1",
    &["wrong-type"]
)]
#[case::text_in_an_offset(
    "x = (1, \"a\")",
    "line 3: a number of an offset needs an Int, but this is the Str \"a\"",
    &["wrong-type"]
)]
#[case::offset_times_an_offset(
    "x = STRIDE * STRIDE",
    "line 3: the right side of `*` needs an Int, but this is the Offset STRIDE",
    &["wrong-type"]
)]
#[case::overflow_of_an_offset(
    "x = (9223372036854775807, 0) * 2",
    "line 3: the result of `*` does not fit in 64 bits. Use smaller numbers",
    &["overflow"]
)]
#[case::unknown_pin(
    "x = MIX1.NO",
    "line 3: Bel MIX1 has no pin `NO`. It has `I`, `O`, `I0` and `I1`",
    &["unknown-pin"]
)]
#[case::unknown_wire(
    "x = TILE1/TWINO",
    "line 3: tile TILE1 has no wire `TWINO`. The closest one is `TWIN0`",
    &["unknown-wire"]
)]
#[case::macro_in_a_block(
    "for i in 0..1 {\n  macro m() {\n  }\n}",
    "line 4: a `macro` is only possible at file level. Move it out of the block",
    &["nested-definition"]
)]
#[case::return_at_file_level(
    "return 1",
    "line 3: a `return` is only possible in a `fn`. Give the value a name in place of it",
    &["return-outside-function"]
)]
#[case::hardware_in_a_function(
    "fn f() -> Int {\n  MIX1 {}\n  return 1\n}\nx = f()",
    "line 4 (via f(...) on line 7): a `fn` only computes a value, so the configuration of a \
     Bel is not possible. Use a `macro`",
    &["hardware-in-function"]
)]
#[case::instance_without_a_name(
    "macro m() {\n}\nm()",
    "line 5: an instance of macro `m` needs a name. Write `NAME = m(...)`",
    &["unnamed-instance"]
)]
#[case::result_without_a_name(
    "fn f() -> Int {\n  return 1\n}\nf()",
    "line 6: the result of `f` is not used. Write `NAME = f(...)`",
    &["unused-result"]
)]
#[case::name_for_a_statement(
    "x = prohibit(MIX1)",
    "line 3: `prohibit` gives no value. Write the call on a line of its own",
    &["no-result"]
)]
#[case::bel_configured_twice(
    "macro m(at: Bel) {\n  at {}\n}\na = m(MIX1)\nb = m(MIX1)",
    "line 4 (via b = m(...) on line 7): Bel MIX1 is already configured on line 4 (via a = m(...) on \
     line 6). Put all its entries there",
    &["configured-twice"]
)]
#[case::name_of_two_cells_in_a_loop(
    "for m in [MIX1, MIX2] {\n  c = m {}\n}",
    "line 4: `c` is already the name of another cell on line 4. In a loop, write `c[m]`",
    &["shared-name"]
)]
#[case::name_of_two_nets_in_a_loop(
    "for m in [MIX1, MIX2] {\n  c = m.O ~> PAD1.D\n}",
    "line 4: `c` is already the name of another net on line 4. In a loop, write `c[m]`",
    &["shared-name"]
)]
#[case::name_of_two_instances_in_a_loop(
    "macro m(at: Bel) {\n  c = at {}\n}\nfor b in [MIX1, MIX2] {\n  u = m(b)\n}",
    "line 4 (via u = m(...) on line 7): `u.c` is already the name of another cell on line 4 (via \
     u = m(...) on line 7). In a loop, write `u[b]`",
    &["shared-name"]
)]
#[case::name_of_two_nets_of_instances_in_a_loop(
    "macro m(at: Bel) {\n  n = at.O ~> PAD1.D\n}\nfor b in [MIX1, MIX2] {\n  u = m(b)\n}",
    "line 4 (via u = m(...) on line 7): `u.n` is already the name of another net on line 4 (via \
     u = m(...) on line 7). In a loop, write `u[b]`",
    &["shared-name"]
)]
#[case::name_of_an_instance_in_an_instance_in_a_loop(
    "macro m(at: Bel) {\n  c = at {}\n}\nmacro n(at: Bel) {\n  v = m(at)\n}\n\
     for b in [MIX1, MIX2] {\n  `u/x` = n(b)\n}",
    "line 4 (via `u/x.v` = m(...) on line 7, `u/x` = n(...) on line 10): `u/x.v.c` is already \
     the name of another cell on line 4 (via `u/x.v` = m(...) on line 7, `u/x` = n(...) on \
     line 10). In a loop, write `u/x`[b]",
    &["shared-name"]
)]
#[case::name_of_two_instances_in_a_loop_of_a_macro(
    "macro m(at: Bel) {\n  c = at {}\n}\n\
     macro n() {\n  for b in [MIX1, MIX2] {\n    v = m(b)\n  }\n}\nu = n()",
    "line 4 (via u.v = m(...) on line 8, u = n(...) on line 11): `u.v.c` is already the name \
     of another cell on line 4 (via u.v = m(...) on line 8, u = n(...) on line 11). In a \
     loop, write `v[b]`",
    &["shared-name"]
)]
#[case::name_with_backticks_in_a_loop(
    "for m in [MIX1, MIX2] {\n  `c/x` = m {}\n}",
    "line 4: `c/x` is already the name of another cell on line 4. In a loop, write `c/x`[m]",
    &["shared-name"]
)]
#[case::call_of_an_instance_with_backticks(
    "macro `m/x`() {\n}\nx = `m/x`()()",
    "line 5: an instance of macro `m/x` needs a name. Write NAME = `m/x`(...)",
    &["unnamed-instance"]
)]
#[case::name_of_an_instance_with_backticks(
    "macro m() {\n  `b c` = 1\n}\n`k/1` = m()\nx = `k/1`.z",
    "line 7: instance `k/1` has no name `z`. It has only `b c`",
    &["unknown-field"]
)]
#[case::two_names_for_one_net(
    "a = MIX1.O ~> MIX2.I0\nb = MIX1.O ~> MIX2.I1",
    "line 4: this net is already called `a` on line 3. Remove the name `b`",
    &["two-net-names"]
)]
#[case::two_drivers(
    "a = MIX1.O ~> MIX2.I0\nb = [MIX2.O ~> MIX2.I1, a ~> MIX3.I0]",
    "line 4: this net starts at MIX1.O and at MIX2.O. Make a net for each of them\nline 4: \
     this net is already called `a` on line 3. Remove the name `b`",
    &["two-drivers", "two-net-names"]
)]
#[case::no_net_at_the_start(
    "TILE1/TAP ~> MIX2.I1",
    "line 3: no net reaches wire TILE1/TAP, where this path starts. Start it at a pin, or \
     write a path to that wire",
    &["no-net-at-wire"]
)]
#[case::wire_or_value(
    "RAIL = 1\nMIX1.O -> TILE1/TAP_OUT ~> RAIL",
    "line 4: `RAIL` is a value and also wire TILE1/RAIL. Write `TILE1/RAIL` for the wire",
    &["ambiguous-name"]
)]
#[case::option_or_value(
    "RISING = \"FALLING\"\nMIX1 {\n  CLOCK = RISING\n}",
    "line 5: `RISING` is a value and also an option of CLOCK. Write the option in double \
     quotes",
    &["ambiguous-name"]
)]
#[case::input_or_value(
    "I0 = true\nMIX1 {\n  TABLE.LOW = I0\n}",
    "line 5: `I0` is a value and also an input of TABLE. Rename the value",
    &["ambiguous-name"]
)]
#[case::list_inside_a_path(
    "MIX1.O ~> [MIX2.I0] ~> MIX3.I0",
    "line 3: only the last step of a path can be a list. Write a path for each item",
    &["list-inside-path"]
)]
#[case::empty_end(
    "MIX1.O ~> bels([])",
    "line 3: the path ends at a list without items. Remove it, or add an item",
    &["empty-end"]
)]
#[case::constant_inside_a_path(
    "MIX1.O ~> 1'b0",
    "line 3: a constant can only start a path. Write a path from it for this part",
    &["constant-inside-path"]
)]
#[case::number_in_a_path(
    "MIX1.O ~> 3",
    "line 3: a step of a path needs a Pin, a Wire or a Pip, but this is the Int 3",
    &["wrong-type"]
)]
#[case::unknown_wire_after_a_wire(
    "MIX1.O -> TILE1/TAP_OUT -> TAP_OUTT",
    "line 3: tile TILE1 has no wire `TAP_OUTT`. The closest one is `TAP_OUT`",
    &["unknown-wire"]
)]
#[case::path_as_an_argument(
    "prohibit(MIX1.O ~> MIX2.I0)",
    "line 3: a path as an argument is one PIP inside a tile. Make a net for a longer path",
    &["path-argument"]
)]
#[case::no_path_through_a_bel(
    "MIX1.I0 -> MIX1.O",
    "line 3: Bel MIX1 has no path from I0 to O. Its paths are `MIX1.I -> MIX1.O`",
    &["no-path-through"]
)]
#[case::line_without_a_tile(
    "NO.A.B[3:0]",
    "line 3: `NO` is not a tile of the device, so this line is not a FASM feature. Correct it",
    &["not-a-feature"]
)]
#[case::line_with_a_text(
    "TILE1.A = \"b\"",
    "line 3: `TILE1` is a tile, so this line must be a FASM feature with a number as its \
     value",
    &["not-a-feature-value"]
)]
#[case::configured_tile(
    "TILE1 {}",
    "line 3: `{ }` configures a Bel, but this is the Loc TILE1",
    &["wrong-type"]
)]
#[case::unknown_option(
    "MIX1 {\n  CLOCK = RISIN\n}",
    "line 4: setting CLOCK of Bel MIX1 has no option RISIN. Its options are RISING, FALLING",
    &["unknown-option"]
)]
#[case::unknown_setting(
    "MIX1 {\n  CLOK = RISING\n}",
    "line 4: Bel MIX1 has no setting 'CLOK'. Its settings are CLOCK, TABLE, LEVEL",
    &["unknown-setting"]
)]
#[case::wrong_type_of_a_setting(
    "MIX1 {\n  CLOCK = true\n}",
    "line 4: setting CLOCK needs a Str, a Bits or an Int that is not negative, but \
     this is the Bool true",
    &["wrong-type"]
)]
#[case::unknown_input(
    "MIX1 {\n  TABLE.LOW = A1\n}",
    "line 4: output LOW of LUT TABLE of Bel MIX1 has no input A1. Its inputs are I0, I1",
    &["unknown-lut-input"]
)]
#[case::unknown_output(
    "MIX1 {\n  TABLE.O = I0\n}",
    "line 4: LUT TABLE of Bel MIX1 has no output O. Its outputs are LOW, HIGH",
    &["unknown-lut-output"]
)]
#[case::wrong_function(
    "MIX1 {\n  TABLE.LOW = 3\n}",
    "line 4: the function of a LUT needs an input of the LUT, a Bool, `1'b0` or `1'b1`, but \
     this is the Int 3",
    &["wrong-type"]
)]
#[case::wrong_value_of_a_feature(
    "MIX1 {\n  INIT[1] = MIX1\n}",
    "line 4: feature INIT needs a Bits or an Int that is not negative, but this is the \
     Bel<MIX> MIX1",
    &["wrong-type"]
)]
#[case::negative_bit(
    "MIX1 {\n  INIT[-1] = 1\n}",
    "line 4: an index needs an Int from 0 to 4294967295, but this is the Int -1",
    &["wrong-type"]
)]
#[case::value_that_does_not_fit(
    "MIX1 {\n  L0 = 2\n}",
    "line 4: value 2 does not fit in width 1 for feature L0",
    &["invalid-feature"]
)]
#[case::import_that_is_not_read(
    "import \"lib.fasmpp\"\nx = y",
    "line 3: the file 'lib.fasmpp' is not read. Read the design with `load_design`",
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
    let design = load_design(&folder.path().join("main.fasmpp"), &fabric.device()).unwrap();
    assert_eq!(flat(&design, &fabric), fabric.fill(expected));
}

#[rstest]
#[case::bel("MIX2", "unused {}", "prohibited-site")]
#[case::bel_that_a_path_passes(
    "MIX1",
    "PAD1.Z -> TILE1/TWIN0 -> TAP -> MIX1.I -> MIX1.O",
    "prohibited-site"
)]
#[case::wire("TILE1/TWIN0", "PAD1.Z -> TILE1/TWIN0 -> TAP", "prohibited-wire")]
#[case::pip("TILE1/TWIN0 -> TAP", "PAD1.Z -> TILE1/TWIN0 -> TAP", "prohibited-pip")]
#[case::region(
    "region(TILE1, TILE1)",
    "PAD1.Z -> TILE1/TWIN0 -> TAP",
    "prohibited-site"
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

/// `format` finds nothing to change in what `elaborate` and `route` write.
#[rstest]
fn format_keeps_the_flat_text(#[values(COLUMN, ROW)] fabric: Names) {
    let statements = "\
        TILE1.TWIN0>MEET\nTILE1.TWIN0>TAP { a = \"b\" }\nTILE1.TWIN1>MEET { in = \"\\\"\" }\n\
        TILE2.MIX_NAME.L0 { .a = \"\", b = \"c\" }\nTILE1.MIX_NAME.INIT[3:0] = 4'b1010 { a = \"b\" }\n\
        TILE1.MIX_NAME.INIT[7]\nTILE1.MIX_NAME.L1 = 1\n\
        `u/a b` = MIX2 {\n  LEVEL = \"1.8\"\n}\n\
        u[0].c = MIX3 {\n  CLOCK = RISING { a = \"b\" }\n  TABLE.LOW = I0\n  TABLE.HIGH = 1'b0\n  L0\n  \
          INIT[3:0] = 4'hF\n}\n\
        PAD1 {}\n\
        PAD1.Z -> TILE1/TWIN0 -> TAP -> MIX1.I -> MIX1.O\n\
        `n 1` = PAD2.Z ~> [`u/a b`.I0, u[0].c.I0]\n\
        1'b0 ~> MIX4.I0\none = 1'b1 ~> [MIX4.I1, u[0].c.I1]\n\
        prohibit(MIX1)\nprohibit(TILE4/TAP)\nprohibit(TILE4/TWIN0 -> TAP)\n\
        prohibit(region(TILE2, TILE3))\n";
    let design = evaluated(&fabric, statements).unwrap_or_else(|error| panic!("{error}"));
    let device = fabric.device();
    let text = flat_program(&design, &device).unwrap().program.to_string();
    let program = parse_program(&text, FileId::MAIN).unwrap();
    assert_eq!(program.to_string(), text);
}

/// The design with other names, as code that makes a design can choose them.
fn with_names(mut design: Design, names: &[(&str, &str)]) -> Design {
    let rename = |name: &mut String| {
        if let Some((_, new)) = names.iter().find(|(old, _)| old == name) {
            *name = (*new).to_owned();
        }
    };
    for item in &mut design.items {
        match item {
            Item::Instance(instance) => rename(&mut instance.name),
            Item::Net(net) => {
                rename(&mut net.name);
                for statement in &mut net.statements {
                    let NetStatementKind::Route(route) = &mut statement.kind else {
                        continue;
                    };
                    if let RouteStart::Pin(pin) = &mut route.start {
                        rename(&mut pin.instance);
                    }
                    for hop in &mut route.hops {
                        if let Step::Pin(pin) = &mut hop.step {
                            rename(&mut pin.instance);
                        }
                    }
                }
            }
            Item::Line(_) | Item::Prohibit(_) => {}
        }
    }
    design
}

#[rstest]
fn design_with_names_that_no_program_can_define_has_a_text(#[values(COLUMN, ROW)] fabric: Names) {
    let design = fabric.design(
        "c1 = MIX1 {}\nc2 = PAD1 {}\nc3 = PAD2 {}\n\
         n1 = c2.Z -> TILE1/TAP -> c1.I\nn2 = c3.Z -> TILE2/TAP\n",
    );
    let names = [
        ("c1", "a"),
        ("c2", "a.b"),
        ("c3", "loc"),
        ("n1", "a"),
        ("n2", "loc.x"),
    ];
    let design = with_names(design, &names);
    let device = fabric.device();
    let flat = flat_program(&design, &device).unwrap();
    let renamed = (flat.renamed.iter()).map(|lost| (&*lost.name, lost.new_name.clone()));
    assert_eq!(
        renamed.collect::<Vec<_>>(),
        [("loc", fabric.fill("PAD2")), ("a", "a.b.Z".to_owned())]
    );
    let text = flat.program.to_string();
    let expected = "a = MIX1 {}\n`a.b` = PAD1 {}\nPAD2 {}\n\n\
                    `a.b`.Z -> TILE1/TAP -> a.I\n`loc.x` = PAD2.Z -> TILE2/TAP\n";
    assert_eq!(text, fabric.fill(&format!("{HEADER}\n{expected}")));
    let program = parse_program(&text, FileId::MAIN).unwrap();
    let evaluated = evaluate(&program.into(), &device).unwrap();
    let fasm = |design| fasm::to_canonical_text(compile(design, &device).unwrap());
    assert_eq!(fasm(&evaluated), fasm(&design));
}

#[rstest]
#[case::net_called_like_a_cell_in_backticks("core-1", "core-1", &["`core-1`.Z"])]
#[case::net_called_like_its_pin("core-1", "`core-1`.Z", &[])]
#[case::net_called_like_a_pin_of_a_renamed_cell("loc", "loc.Z", &["PAD1"])]
fn renamed_parts_have_the_names_of_the_text(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] cell: &str,
    #[case] net: &str,
    #[case] new_names: &[&str],
) {
    let mut design = evaluated(&fabric, "c = PAD1 {}\nn = c.Z -> TILE1/TWIN0\n").unwrap();
    let [Item::Instance(instance), Item::Net(flat_net)] = &mut design.items[..] else {
        panic!("{design:?}")
    };
    cell.clone_into(&mut instance.name);
    net.clone_into(&mut flat_net.name);
    let NetStatementKind::Route(route) = &mut flat_net.statements[0].kind else {
        panic!("{design:?}")
    };
    route.start = RouteStart::Pin(Pin {
        instance: cell.to_owned(),
        name: "Z".to_owned(),
    });
    let device = fabric.device();
    let FlatProgram { program, renamed } = flat_program(&design, &device).unwrap();
    let new_name = |kind, name: &str| {
        let part = (renamed.iter()).find(|part| (part.kind, &*part.name) == (kind, name));
        part.map_or_else(|| name.to_owned(), |part| part.new_name.clone())
    };
    let found: Vec<_> = renamed.iter().map(|part| part.new_name.clone()).collect();
    let expected: Vec<_> = new_names.iter().map(|name| fabric.fill(name)).collect();
    assert_eq!(found, expected);
    let again = evaluate(&program.into(), &device).unwrap();
    let [Item::Instance(instance), Item::Net(flat_net)] = &again.items[..] else {
        panic!("{again:?}")
    };
    assert_eq!(instance.name, new_name(Hardware::Cell, cell));
    assert_eq!(flat_net.name, new_name(Hardware::Net, net));
}

#[rstest]
#[case::one(&["I0"])]
#[case::two(&["I0", "I1"])]
fn constant_net_of_pins_alone_stays_one_net(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] sinks: &[&str],
) {
    let mut design = evaluated(&fabric, "c = MIX1 {}\n").unwrap();
    let statements = sinks.iter().map(|sink| NetStatement {
        kind: NetStatementKind::Inpin(Pin {
            instance: "c".to_owned(),
            name: (*sink).to_owned(),
        }),
        span: None,
    });
    design.items.push(Item::Net(Net {
        name: "1'b0".to_owned(),
        constant: Some(Constant::Gnd),
        statements: statements.collect(),
        span: None,
    }));
    let device = fabric.device();
    let program = flat_program(&design, &device).unwrap().program;
    let again = evaluate(&program.into(), &device).unwrap();
    let [Item::Instance(_), Item::Net(net)] = &again.items[..] else {
        panic!("{again:?}")
    };
    assert_eq!((&*net.name, net.statements.len()), ("1'b0", sinks.len()));
}

#[test]
fn library_lists_each_function() {
    let signatures: Vec<_> = LIBRARY.iter().map(ToString::to_string).collect();
    assert_eq!(signatures[0], "loc(of: Bel | Wire | Pip | Pin) -> Loc");
    assert_eq!(
        signatures.last().unwrap(),
        "prohibit(what: Bel | Wire | Pip | List<Bel | Wire | Pip>)"
    );
}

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
#[case::bits("a = 8'h0F\nb = §a\n", &["a: Bits = 8'hF"], Some("a = "), 0)]
#[case::offset("a = (0, 1) * 2\nb = §a\n", &["a: Offset = (0, 2)"], Some("a = "), 0)]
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
