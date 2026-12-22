use fasm_device::Hdl::{self, Verilog, Vhdl};
use fasm_device::stub;
use rstest::rstest;

mod common;
use common::names::{CELL, COLUMN, Names, ROW, anchored, codes};

const BUSES: &str = "\
net \"o1\" port \"o[1]\" at \"b\" Z {
}
net \"i\" port \"i\" at \"a\" I0 {
}
net \"o0\" port \"o[0]\" at \"a\" O {
}
net \"e0\" port \"e[0]\" at \"a\" I1 {
}
inst \"b\" PAD at PAD1 {
}";

const VERILOG: &str = "\
(* blackbox *)
module \\cell  (
  input ci,
  input en,
  output co
);
endmodule

(* blackbox *)
module m (
  output [1:0] o,
  input i,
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

entity cell is
  port (
    ci : in std_logic;
    en : in std_logic;
    co : out std_logic
  );
end entity;

architecture stub of cell is
  attribute syn_black_box : boolean;
  attribute syn_black_box of stub : architecture is true;
begin
end architecture;

library ieee;
use ieee.std_logic_1164.all;

entity m is
  port (
    o : out std_logic_vector(1 downto 0);
    i : in std_logic;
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

/// A macro whose ports are inputs.
fn with_ports(name: &str, ports: &[&str]) -> String {
    let quoted = |name: &str| format!("\"{}\"", name.replace('\\', "\\\\"));
    let nets = (ports.iter().enumerate()).map(|(index, port)| {
        let port = quoted(port);
        format!("net \"{index}\" port {port} at \"a\" I0 {{\n}}\n")
    });
    anchored(&nets.collect::<String>()).replace("\"m\"", &quoted(name))
}

#[rstest]
#[case::verilog(Verilog, VERILOG)]
#[case::vhdl(Vhdl, VHDL)]
fn stub_has_a_black_box_for_each_macro(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] hdl: Hdl,
    #[case] expected: &str,
) {
    let bare = with_ports("bare", &[]);
    let design = fabric.design(&[CELL, &anchored(BUSES), &bare].concat());
    let text = stub(&design, &fabric.device(), hdl).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(text, expected);
}

#[rstest]
#[case::plain("a_1", "a_1", "a_1")]
#[case::capitals("Sum", "Sum", "Sum")]
#[case::folder("cpu/alu", "\\cpu/alu ", "\\cpu/alu\\")]
#[case::digit_first("4bit", "\\4bit ", "\\4bit\\")]
#[case::dollar("a$b", "a$b", "\\a$b\\")]
#[case::underscore_first("_a", "_a", "\\_a\\")]
#[case::underscore_last("a_", "a_", "\\a_\\")]
#[case::two_underscores("a__b", "a__b", "\\a__b\\")]
#[case::word_of_verilog("reg", "\\reg ", "reg")]
#[case::word_of_vhdl("signal", "signal", "\\signal\\")]
#[case::word_of_vhdl_in_capitals("IN", "IN", "\\IN\\")]
#[case::name_that_the_stub_uses("std_logic", "std_logic", "\\std_logic\\")]
#[case::backslash("a\\b", "\\a\\b ", "\\a\\\\b\\")]
#[case::index_that_is_no_number("a[x]", "\\a[x] ", "\\a[x]\\")]
#[case::index_with_a_zero_before_it("a[01]", "\\a[01] ", "\\a[01]\\")]
#[case::bit_without_a_bus("[0]", "\\[0] ", "\\[0]\\")]
fn name_is_escaped_where_the_language_needs_it(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] name: &str,
    #[case] verilog: &str,
    #[case] vhdl: &str,
) {
    let design = fabric.design(&with_ports(name, &[name]));
    let text = |hdl| stub(&design, &fabric.device(), hdl).unwrap();
    let expected = format!("module {verilog} (\n  input {verilog}\n);");
    assert!(text(Verilog).contains(&expected), "{}", text(Verilog));
    let expected = format!("entity {vhdl} is\n  port (\n    {vhdl} : in std_logic\n  );");
    assert!(text(Vhdl).contains(&expected), "{}", text(Vhdl));
}

#[rstest]
fn vhdl_names_that_differ_in_case_are_escaped(#[values(COLUMN, ROW)] fabric: Names) {
    let macros = with_ports("Unit", &["a", "A", "b"]) + &with_ports("unit", &[]);
    let text = stub(&fabric.design(&macros), &fabric.device(), Vhdl).unwrap();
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
#[case::no_macros(
    String::new(),
    "the design has no macros, so it has no black boxes. Add a `macro`",
    "no-macros"
)]
#[case::missing_bit(
    with_ports("m", &["a[0]", "a[2]"]),
    "line 6: bus 'a' of macro 'm' has no port 'a[1]'. Number the ports of a bus from 0 without a gap",
    "bus-gap"
)]
#[case::missing_first_bit(
    with_ports("m", &["a[2]", "a[1]"]),
    "line 6: bus 'a' of macro 'm' has no port 'a[0]'. Number the ports of a bus from 0 without a gap",
    "bus-gap"
)]
#[case::scalar_and_bus(
    with_ports("m", &["a", "a[0]"]),
    "line 8: macro 'm' has the port 'a' and a bus with the same name. Rename one of them",
    "scalar-and-bus"
)]
#[case::bus_and_scalar(
    with_ports("m", &["a[0]", "a"]),
    "line 8: macro 'm' has the port 'a' and a bus with the same name. Rename one of them",
    "scalar-and-bus"
)]
#[case::bus_of_both_directions(
    with_ports("m", &["a[0]", "a[1]"]).replacen("I0", "O", 1),
    "line 8: bus 'a' of macro 'm' has inputs and outputs. Give the outputs a bus of their own",
    "mixed-bus"
)]
#[case::space_in_the_name_of_a_macro(
    with_ports("a b", &[]),
    "line 3: Verilog and VHDL tools cannot read the name 'a b'. Rename it with visible ASCII characters and no spaces",
    "unwritable-hdl-name"
)]
#[case::letter_that_is_not_ascii(
    with_ports("m", &["é[0]"]),
    "line 6: Verilog and VHDL tools cannot read the name 'é'. Rename it with visible ASCII characters and no spaces",
    "unwritable-hdl-name"
)]
#[case::fault_of_the_macro(
    anchored("inst \"b\" PAD at TYPO {\n}"),
    "line 6: the device has no site 'TYPO'",
    "unknown-site"
)]
fn macro_that_cannot_be_a_black_box(
    #[values(COLUMN, ROW)] fabric: Names,
    #[values(Verilog, Vhdl)] hdl: Hdl,
    #[case] items: String,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    let error = stub(&fabric.design(&items), &fabric.device(), hdl).unwrap_err();
    assert_eq!(
        (error.to_string(), codes(&error)),
        (fault.to_owned(), vec![code])
    );
}
