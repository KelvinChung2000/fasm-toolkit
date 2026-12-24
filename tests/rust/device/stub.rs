use fasmpp::language::parse_expression;
use fasmpp_assemble::Hdl::{self, Verilog, Vhdl};
use fasmpp_assemble::stub;
use fasmpp_elaborate::DesignError;
use rstest::rstest;

use crate::support::names::{COLUMN, Names, ROW, codes};

const MACROS: &str = "\
macro cell<K: Str, N: Int>(at: Bel<MIX>) {
  mix = at {}
  ci = mix.I0
  en = mix.I1
  co = mix.O
}
macro m(at: Bel<MIX>) {
  a = at {}
  b = PAD1 {}
  i = a.I0
  o[1] = b.Z
  o[0] = a.O
  e[0] = a.I1
  inner = b.D
  b.Z -> TILE1/TWIN0 -> MEET -> inner
}
macro bare(at: Bel) {}
";

const VERILOG: &str = "\
(* blackbox *)
module cell_MIX_2 (
  input ci,
  input en,
  output co
);
endmodule

(* blackbox *)
module m (
  input i,
  output [1:0] o,
  input [0:0] e
);
endmodule

(* blackbox *)
module bare ();
endmodule
";

const VHDL: &str = "\
library ieee;
use ieee.std_logic_1164.all;

entity cell_MIX_2 is
  port (
    ci : in std_logic;
    en : in std_logic;
    co : out std_logic
  );
end entity;

architecture stub of cell_MIX_2 is
  attribute syn_black_box : boolean;
  attribute syn_black_box of stub : architecture is true;
begin
end architecture;

library ieee;
use ieee.std_logic_1164.all;

entity m is
  port (
    i : in std_logic;
    o : out std_logic_vector(1 downto 0);
    e : in std_logic_vector(0 downto 0)
  );
end entity;

architecture stub of m is
  attribute syn_black_box : boolean;
  attribute syn_black_box of stub : architecture is true;
begin
end architecture;

library ieee;
use ieee.std_logic_1164.all;

entity bare is
end entity;

architecture stub of bare is
  attribute syn_black_box : boolean;
  attribute syn_black_box of stub : architecture is true;
begin
end architecture;
";

/// A macro `name` whose ports are the names in `ports`, all inputs.
fn with_ports(name: &str, ports: &[&str]) -> String {
    let ports = ports.iter().map(|port| format!("  {port} = at.I0\n"));
    format!(
        "macro {name}(at: Bel<MIX>) {{\n{}}}\n",
        ports.collect::<String>()
    )
}

fn stub_of(fabric: &Names, source: &str, macros: &[&str], hdl: Hdl) -> Result<String, DesignError> {
    let macros = macros.iter().map(|text| parse_expression(text).unwrap());
    let macros: Vec<_> = macros.collect();
    stub(&fabric.program(source), &macros, &fabric.device(), hdl)
}

#[rstest]
#[case::verilog(Verilog, VERILOG)]
#[case::vhdl(Vhdl, VHDL)]
fn stub_has_a_black_box_for_each_macro(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] hdl: Hdl,
    #[case] expected: &str,
) {
    let macros = ["cell<\"MIX\", 2>", "m", "bare"];
    assert_eq!(stub_of(&fabric, MACROS, &macros, hdl).unwrap(), expected);
}

#[rstest]
#[case::plain("a_1", "a_1", "a_1")]
#[case::capitals("Sum", "Sum", "Sum")]
#[case::underscore_first("_a", "_a", "\\_a\\")]
#[case::underscore_last("a_", "a_", "\\a_\\")]
#[case::two_underscores("a__b", "a__b", "\\a__b\\")]
#[case::word_of_verilog("reg", "\\reg ", "reg")]
#[case::word_of_vhdl("signal", "signal", "\\signal\\")]
#[case::word_of_vhdl_in_capitals("IN", "IN", "\\IN\\")]
#[case::name_that_the_stub_uses("std_logic", "std_logic", "\\std_logic\\")]
fn name_is_escaped_where_the_language_needs_it(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] name: &str,
    #[case] verilog: &str,
    #[case] vhdl: &str,
) {
    let source = with_ports(name, &[name]);
    let text = |hdl| stub_of(&fabric, &source, &[name], hdl).unwrap();
    let expected = format!("module {verilog} (\n  input {verilog}\n);");
    assert!(text(Verilog).contains(&expected), "{}", text(Verilog));
    let expected = format!("entity {vhdl} is\n  port (\n    {vhdl} : in std_logic\n  );");
    assert!(text(Vhdl).contains(&expected), "{}", text(Vhdl));
}

#[rstest]
#[case::field_of_a_group("a.b", "\\a.b ", "\\a.b\\")]
#[case::folder("`a/b`", "\\a/b ", "\\a/b\\")]
#[case::dollar("`a$b`", "a$b", "\\a$b\\")]
#[case::digit_first("`4bit`", "\\4bit ", "\\4bit\\")]
#[case::backslash("`a\\b`", "\\a\\b ", "\\a\\\\b\\")]
fn port_is_escaped_where_the_language_needs_it(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] port: &str,
    #[case] verilog: &str,
    #[case] vhdl: &str,
) {
    let source = with_ports("m", &[port]);
    let text = |hdl| stub_of(&fabric, &source, &["m"], hdl).unwrap();
    let expected = format!("module m (\n  input {verilog}\n);");
    assert!(text(Verilog).contains(&expected), "{}", text(Verilog));
    let expected = format!("entity m is\n  port (\n    {vhdl} : in std_logic\n  );");
    assert!(text(Vhdl).contains(&expected), "{}", text(Vhdl));
}

#[rstest]
fn vhdl_names_that_differ_in_case_are_escaped(#[values(COLUMN, ROW)] fabric: Names) {
    let source = with_ports("Unit", &["a", "A", "b"]) + &with_ports("unit", &[]);
    let text = stub_of(&fabric, &source, &["Unit", "unit"], Vhdl).unwrap();
    for expected in [
        "entity \\Unit\\ is",
        "entity \\unit\\ is",
        "\\a\\ : in",
        "\\A\\ : in",
        " b : in",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

#[rstest]
#[case::missing_bit(
    with_ports("m", &["a[0]", "a[2]"]),
    &["m"],
    "bus `a` of macro `m` has no port `a[1]`. Number the ports of a bus from 0 without a gap",
    "bus-gap"
)]
#[case::missing_first_bit(
    with_ports("m", &["a[2]", "a[1]"]),
    &["m"],
    "bus `a` of macro `m` has no port `a[0]`. Number the ports of a bus from 0 without a gap",
    "bus-gap"
)]
#[case::bus_of_both_directions(
    with_ports("m", &["a[0]", "a[1]"]).replacen("I0", "O", 1),
    &["m"],
    "bus `a` of macro `m` has inputs and outputs. Give the outputs a bus of their own",
    "mixed-bus"
)]
#[case::space_in_the_name_of_a_port(
    with_ports("m", &["`a b`"]),
    &["m"],
    "Verilog and VHDL tools cannot read the name `a b`. Rename it with visible ASCII characters and no spaces",
    "unwritable-hdl-name"
)]
#[case::letter_that_is_not_ascii(
    with_ports("m", &["`é`[0]"]),
    &["m"],
    "Verilog and VHDL tools cannot read the name `é`. Rename it with visible ASCII characters and no spaces",
    "unwritable-hdl-name"
)]
#[case::two_macros_with_one_name(
    "macro m<N: Int>(at: Bel) {}\nmacro m_1(at: Bel) {}\n".to_owned(),
    &["m<1>", "m_1"],
    "macros `m<1>` and `m_1` both give a black box called m_1. Write them to two files",
    "same-black-box"
)]
#[case::unknown_macro(
    String::new(),
    &["m"],
    "no name is called `m`. Define it above this line",
    "unknown-name"
)]
fn macro_that_cannot_be_a_black_box(
    #[values(COLUMN, ROW)] fabric: Names,
    #[values(Verilog, Vhdl)] hdl: Hdl,
    #[case] source: String,
    #[case] macros: &[&str],
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    let error = stub_of(&fabric, &source, macros, hdl).unwrap_err();
    assert_eq!(
        (error.to_string(), codes(&error)),
        (fault.to_owned(), vec![code])
    );
}
