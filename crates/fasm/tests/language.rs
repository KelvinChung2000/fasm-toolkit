use fasm::language::{
    Assigned, BinaryOperator, ConfigStatement, EntryBits, Expression, ExpressionKind, Name,
    Program, Statement, Step, TargetStep, TextRange, Token, TokenKind, Type, parse_expression,
    parse_program, tokens,
};
use fasm::{Annotation, FileId, Link, ParseError};
use rstest::rstest;
use std::thread;

const HEADER: &str = "fasmpp 2\ndesign d for \"p\"\n\n";

const EXAMPLE: &str = r#"fasmpp 2
design shift for "eFPGA"

macro stage(at: Bel<FABULOUS_LC>) {
  ff = at {
    LUT.O = I0
    FF = ON { cell = "u_shift/q_reg" }
  }
  d = ff.I0
  q = ff.O
}

macro column<M: Macro, N: Int>(base: Bel) {
  for i in 0..N {
    s[i] = M(base + (0, -i))
    if i > 0 {
      s[i - 1].q ~> s[i].d
    }
  }
  d = s[0].d
  q = s[N - 1].q
}

din = X0Y14.B {}
dout = X0Y14.A {}
sr = column<stage, 4>(X1Y13.A)

din.O ~> sr.d
sr.q ~> dout.I
1'b0 ~> dout.T
1'b1 ~> din.T
prohibit(region(X2Y1, X3Y14))
"#;

fn program(statements: &str) -> Program {
    let text = format!("{HEADER}{statements}");
    parse_program(&text, FileId::MAIN).unwrap_or_else(|error| panic!("{error}\n{statements}"))
}

fn formatted(statements: &str) -> String {
    let text = program(statements).to_string();
    text.strip_prefix(HEADER).unwrap().to_owned()
}

fn fault(text: &str) -> String {
    parse_program(text, FileId::MAIN).unwrap_err().to_string()
}

fn only_statement(text: &str) -> Statement {
    let [item] = <[_; 1]>::try_from(program(text).statements).unwrap();
    item.value
}

fn value(text: &str) -> Expression {
    match only_statement(&format!("x = {text}")) {
        Statement::Assign(assign) => match assign.value {
            Assigned::Expression(value) => value,
            value => panic!("{value:?}"),
        },
        statement => panic!("{statement:?}"),
    }
}

/// The text is in the form of the formatter, so the formatter does not change it.
#[rstest]
#[case::example(EXAMPLE.strip_prefix("fasmpp 2\ndesign shift for \"eFPGA\"\n\n").unwrap())]
#[case::import("import \"lib/a.fasmpp\"\nimport \"b\\\"c\" as b # why\n\na = b.c\n")]
#[case::types(
    "macro m(a: Int, b: Bool, c: Str, d: Loc, e: Bel, f: Wire, g: Pip, h: Pin, i: Bits) {}\n\
     macro n(a: Net, b: Macro, c: Instance, e: Offset, d: List<List<Bel<SLICEL>>>) {}\n"
)]
#[case::function("fn half(n: Int) -> Int {\n  return div(n, 2)\n}\n")]
#[case::function_without_parameters("fn one() -> Int {\n  return 1\n}\n")]
#[case::branches("if a {\n  b = 1\n} else if c {\n  b = 2\n} else {\n  b = 3\n}\n")]
#[case::targets("a = 1\na.b = 2\na[0].b[i + 1] = 3\n")]
#[case::path("SLICE_X0Y1.A1 -> SLICE_X0Y1.A -> X1Y1/B ~> [a.I, b.I]\n")]
#[case::named_path("n = a.O -> X1Y1/B -> C\n")]
#[case::named_paths("n = [a.O -> X1Y1/B, X1Y1/B ~> b.I]\n")]
#[case::values("a = [1, 16'hFF, 4'b1010, 'd5, 8'o17, \"t \\\\ \\\"\", true, false, []]\n")]
#[case::steps("a = lib.m<M<1>, (a > b), N - 1>(X1Y1/A -> B, c)[0].d\n")]
#[case::equality_in_generics("a = M<i == 0, a != b & c, [d == e]>(b)\n")]
#[case::order_in_generics("a = M<(i < 0), (i >= 0), ~(i > 0), [i <= 0], a == (b < c)>(b)\n")]
#[case::operators("a = -b * c + d..e == f & ~g ^ h | i\n")]
#[case::needed_brackets("a = ((b | c) & d == (e & f) - (g - h))..1\n")]
#[case::entries(
    "a {\n  A\n  B.C\n  D[3]\n  E[7:0] = 8'hF0 { x = \"y\", .z = \"\" }\n  F = \"1.0\"\n}\n"
)]
#[case::annotation("X.A.B { c = \"d\" }\nX { c = \"\\\"\" } # e\n")]
#[case::text_entry("X.A.B {\n  c = \"d\"\n}\nu = X.A {\n  c = \"d\"\n}\n")]
#[case::entry_blocks(
    "a {\n  for i in 0..2 {\n    A = i\n  }\n  if b {\n    C\n  } else {\n    D\n  }\n}\n"
)]
#[case::offsets("a = (0, -1)\nb = c + (i * 2, 1 + d) {\n  E\n}\nf = m<(0, 1), 2>(b ~+ (1, 0))\n")]
#[case::call("prohibit(X1Y1/A -> B)\n")]
#[case::backticks("`u_core/q[3]` = `for`.`a b`/`é`\n")]
#[case::features("INT_X0Y0.PIP.A\nX.INIT[3:0] = 4'b1010 { a = \"b\" }\nX.B[2]\nX.B = 1\n")]
#[case::feature_with_a_reserved_word("X.`in`[1:0] = 2'b11\n")]
#[case::comments("# a\n\n# b\nx = 1 # c\ny {\n  # d\n  Z # e\n\n  # f\n} # g\n\n# h\n")]
#[case::comments_at_brackets("if a { # b\n  c = 1\n} else { # d\n} # e\n")]
#[case::comments_in_a_list("a = f( # b\n  # c\n  d, # e\n\n  g -> h, # i\n  # j\n)\n")]
fn formatted_text_is_unchanged(#[case] text: &str) {
    assert_eq!(formatted(text), text);
}

#[rstest]
#[case::spaces("\ta  =X1Y1 . A{}\t#b\n", "a = X1Y1.A {} #b\n")]
#[case::blank_lines("\n\na = 1\n\n\n \nb = 2\n\n\n", "a = 1\n\nb = 2\n")]
#[case::blank_lines_in_a_block("a {\n\n  B\n\n\n  C\n\n}", "a {\n  B\n\n  C\n}\n")]
#[case::carriage_returns("a = 1\r\n\r\nb = [\r\n1]\r", "a = 1\n\nb = [1]\n")]
#[case::one_line_block("if a { b = 1 }", "if a {\n  b = 1\n}\n")]
#[case::free_newlines("a = f(\n  b\n    + 1,\n)\n", "a = f(b + 1)\n")]
#[case::redundant_brackets("a = ((b * c) + (d))\n", "a = b * c + d\n")]
#[case::brackets_of_an_offset("a = ((0,(-1)))*(2)", "a = (0, -1) * 2\n")]
#[case::underscores("a = 1_000\nb = 16'hF_F\n", "a = 1000\nb = 16'hFF\n")]
#[case::unneeded_backticks("`a`.`b` = 1", "a.b = 1\n")]
#[case::equality_in_generics("a = M<(i == 0)>(b)", "a = M<i == 0>(b)\n")]
#[case::one_line_of_a_cell("a[i] { b = \"c\" }", "a[i] {\n  b = \"c\"\n}\n")]
#[case::comment_after_the_last_item("a = [\n  b # c\n]\n", "a = [\n  b, # c\n]\n")]
fn other_spellings_are_normalised(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(formatted(text), expected);
    assert_eq!(formatted(expected), expected);
    assert_eq!(program(text), program(expected));
}

#[rstest]
#[case::at_the_limit(94, true)]
#[case::above_the_limit(95, false)]
fn a_list_has_one_line_up_to_100_columns(#[case] length: usize, #[case] has_one_line: bool) {
    let name = "n".repeat(length);
    let expected = match has_one_line {
        true => format!("a = [{name}]\n"),
        false => format!("a = [\n  {name},\n]\n"),
    };
    let text = format!("a = [{name}]");
    assert_eq!(text.len() <= 100, has_one_line);
    assert_eq!(formatted(&text), expected);
}

#[test]
fn a_header_keeps_its_comments() {
    let text = "fasmpp 2 # a\n# b\ndesign `for it` for \"p\\\"\" # c\n";
    let program = parse_program(text, FileId::MAIN).unwrap();
    assert_eq!(program.header.name.value.as_str(), "for it");
    assert_eq!(&*program.header.part.value, "p\"");
    assert_eq!(program.to_string(), text);
}

#[rstest]
#[case("a | b ^ c", "a | (b ^ c)")]
#[case("a ^ b & c", "a ^ (b & c)")]
#[case("a & b == c", "a & (b == c)")]
#[case("a < b..c", "a < (b..c)")]
#[case("0..a + b", "0..(a + b)")]
#[case("a - b * c", "a - (b * c)")]
#[case("a + (0, 1) * b", "a + ((0, 1) * b)")]
#[case("a ~+ b * c", "a ~+ (b * c)")]
#[case("-a * b", "(-a) * b")]
#[case("~a.b", "~(a.b)")]
#[case("a - b + c", "(a - b) + c")]
fn an_operator_binds_as_the_grammar_says(#[case] text: &str, #[case] same: &str) {
    assert_eq!(value(text), value(same));
}

#[rstest]
#[case("a - (b - c)", "a - b - c")]
#[case("(a | b) & c", "a | b & c")]
#[case("(-a).b", "-a.b")]
fn brackets_change_the_order(#[case] text: &str, #[case] other: &str) {
    assert_ne!(value(text), value(other));
    assert_eq!(formatted(&format!("x = {text}")), format!("x = {text}\n"));
}

#[test]
fn operators_of_one_level_are_one_list() {
    let ExpressionKind::Binary(sum) = value("a + b - c").value else {
        panic!("a sum");
    };
    let operators: Vec<_> = sum.rest().iter().map(|(operator, _)| *operator).collect();
    assert_eq!(operators, [BinaryOperator::Add, BinaryOperator::Subtract]);
}

#[test]
fn a_name_has_its_steps_in_order() {
    let ExpressionKind::Postfix(postfix) = value("lib.m<4>(b)[0]/W").value else {
        panic!("steps");
    };
    let steps: Vec<_> = postfix.steps.iter().map(|step| &step.value).collect();
    assert!(matches!(
        steps[..],
        [
            Step::Field(_),
            Step::Generics(_),
            Step::Call(_),
            Step::Index(_),
            Step::Wire(_)
        ]
    ));
}

#[test]
fn an_assignment_has_a_target() {
    let Statement::Assign(assign) = only_statement("a.b[0] = c -> d ~> e") else {
        panic!("an assignment");
    };
    assert_eq!(assign.target.name.value.as_str(), "a");
    let steps: Vec<_> = assign.target.steps.iter().map(|step| &step.value).collect();
    assert!(matches!(
        steps[..],
        [TargetStep::Field(_), TargetStep::Index(_)]
    ));
    let Assigned::Path(path) = assign.value else {
        panic!("a path");
    };
    let links: Vec<_> = path.hops.iter().map(|hop| hop.link).collect();
    assert_eq!(links, [Link::Path, Link::Gap]);
}

#[test]
fn a_parameter_has_a_type() {
    let Statement::Macro(statement) = only_statement("macro m<N: Int>(a: List<Bel<LC>>) {}") else {
        panic!("a macro");
    };
    assert_eq!(statement.generics[0].kind.value, Type::Int);
    let bel = Type::Bel(Name::new("LC"));
    let parameter = &statement.parameters.items[0].value;
    assert_eq!(parameter.kind.value, Type::List(Box::new(bel)));
}

#[rstest]
#[case::bit_range("X.A[3:0]", "X.A[3:0]")]
#[case::enabled("X.A", "X.A")]
#[case::bit("X.A[3]", "X.A[3]")]
#[case::value_with_annotations("X.A = 1'b1 { a = \"b\" }", "X.A = 1'b1")]
#[case::two_annotations("X.A { a = \"b\", c = \"d\" }", "X.A")]
#[case::dotted_annotation("X.A { .a = \"b\" }", "X.A")]
#[case::reserved_annotation("X.A { for = \"b\" }", "X.A")]
fn a_text_that_only_fasm_has_is_a_feature(#[case] text: &str, #[case] set_feature: &str) {
    let Statement::Feature(feature) = only_statement(text) else {
        panic!("{text} is a feature");
    };
    assert_eq!(feature.set_feature.to_string(), set_feature);
}

#[rstest]
#[case::value("X.A = 1", "X.A = 1")]
#[case::fasm_value("X.A.B = 1'b1", "X.A.B = 1'b1")]
#[case::bit("X.A[7] = 'h0", "X.A[7] = 1'h0")]
#[case::annotation("X.A { a = \"\\\"\" }", "X.A { a = \"\\\"\" }")]
#[case::settled("X.A[7:4] = 4'hF", "X.A[7:4] = 4'hF")]
fn a_statement_can_be_read_as_a_feature(#[case] text: &str, #[case] expected: &str) {
    let feature = only_statement(text).as_feature().unwrap().unwrap();
    let annotations = feature.annotations.iter().map(Annotation::to_string);
    let annotations = annotations.map(|text| format!(" {{ {text} }}"));
    let written = feature.set_feature.to_string() + &annotations.collect::<String>();
    assert_eq!(written, expected);
}

#[rstest]
#[case::expression("X.A = 1 + 1")]
#[case::name("X.A = b")]
#[case::computed_index("X.A[i] = 1")]
#[case::name_after_an_index("X[0].A = 1")]
#[case::name_that_fasm_does_not_have("X.`a b` = 1")]
#[case::configuration("X.A {}")]
#[case::option("X.A {\n  B = C\n}")]
#[case::two_entries("X.A {\n  B = \"c\"\n  D = \"e\"\n}")]
#[case::path("X.A -> X.B")]
fn another_statement_is_not_a_feature(#[case] text: &str) {
    assert_eq!(only_statement(text).as_feature(), None);
}

#[rstest]
#[case("X.A = 2", "value 2 does not fit in width 1 for feature X.A")]
#[case(
    "X.A[0] = 2'b1",
    "declared width 2 exceeds address width 1 for feature X.A"
)]
fn a_feature_checks_its_value(#[case] text: &str, #[case] message: &str) {
    let feature = only_statement(text).as_feature().unwrap();
    assert_eq!(feature.unwrap_err().to_string(), message);
}

#[rstest]
fn a_reserved_word_is_a_name_in_backticks_only(
    #[values(
        "import", "as", "macro", "fn", "for", "in", "if", "else", "return", "true", "false"
    )]
    word: &str,
) {
    let text = format!("`{word}` = a.`{word}`\n");
    assert_eq!(formatted(&text), text);
    let message = fault(&format!("{HEADER}a.{word} = 1"));
    let expected = format!(
        "unexpected {:?} at line 4, column 3, expected a name. `{word}` is a reserved word, so \
         put it in backticks",
        word.chars().next().unwrap()
    );
    assert_eq!(message, expected);
}

#[rstest]
fn a_word_of_the_header_is_a_name(#[values("fasmpp", "design")] word: &str) {
    let text = format!("{word} = {word}.a\n");
    assert_eq!(formatted(&text), text);
}

#[rstest]
#[case("a", true)]
#[case("a b", true)]
#[case("", false)]
#[case("a`", false)]
#[case("a\n", false)]
fn a_name_is_a_text_that_backticks_can_hold(#[case] text: &str, #[case] is_name: bool) {
    assert_eq!(Name::new(text).is_some(), is_name);
}

#[test]
fn a_part_of_the_tree_knows_its_place() {
    let text = format!("{HEADER}# é\nab = [\n  c.d -> x,\n  `e` -> f, # g\n] # h\n");
    let program = parse_program(&text, FileId(3)).unwrap();
    let place = |range: TextRange| {
        let span = range.in_file(program.file);
        assert_eq!(span.file, FileId(3));
        let bytes = span.bytes.unwrap();
        let written = &text[bytes.start as usize..bytes.end as usize];
        (span.line, written.to_owned())
    };
    let item = &program.statements[0];
    let Statement::Assign(assign) = &item.value else {
        panic!("an assignment");
    };
    let Assigned::Paths(paths) = &assign.value else {
        panic!("paths");
    };
    let (line, whole) = place(item.range);
    assert_eq!(line, 5);
    assert!(whole.starts_with("ab = [") && whole.ends_with(']'));
    assert_eq!(place(assign.target.name.range), (5, "ab".into()));
    assert_eq!(place(paths.items[0].range), (6, "c.d -> x".into()));
    let second = &paths.items[1];
    assert_eq!(place(second.value.start.range), (7, "`e`".into()));
    assert_eq!(
        place(second.notes.comment().unwrap().range),
        (7, "# g".into())
    );
}

#[rstest]
#[case::index("i + 1")]
#[case::range("3:0")]
fn an_entry_is_not_a_statement(#[case] bits: &str) {
    let text = format!("a.b {{\n  X.Y[{bits}] = 1'b1\n}}");
    assert_eq!(formatted(&text), format!("{text}\n"));
    let Statement::Configure(configure) = only_statement(&text) else {
        panic!("a configuration");
    };
    let ConfigStatement::Entry(entry) = &configure.entries.items[0].value else {
        panic!("an entry");
    };
    let names: Vec<_> = entry.name.iter().map(|name| name.value.as_str()).collect();
    assert_eq!(names, ["X", "Y"]);
    match entry.bits.as_ref().unwrap() {
        EntryBits::Index(index) => assert_eq!(index, &value(bits)),
        EntryBits::Range(range) => assert_eq!(range.to_string(), format!("[{bits}]")),
    }
}

#[rstest]
#[case("column<stage, 4>")]
#[case(" lib.stage ")]
fn an_expression_has_a_text_of_its_own(#[case] text: &str) {
    assert_eq!(parse_expression(text).unwrap(), value(text));
}

#[test]
fn an_expression_ends_with_its_text() {
    let fault = parse_expression("a b").unwrap_err().to_string();
    assert_eq!(
        fault,
        "unexpected 'b' at line 1, column 3, expected the end of the expression"
    );
}

#[rstest]
#[case::groups("x = ", "(", "a", ")")]
#[case::operators("x = ", "a | a ^ a & a == a..a + a * (", "a", ")")]
#[case::calls("", "f(", "a", ")")]
#[case::lists("x = ", "[", "", "]")]
#[case::generics("x = ", "M<", "a", ">")]
#[case::types("fn f() -> ", "List<", "Int", ">")]
#[case::blocks("", "if a {\n", "", "}\n")]
#[case::entries("a ", "{\nif a ", "{}", "}")]
fn brackets_nest_up_to_256_levels(
    #[case] start: &str,
    #[case] open: &str,
    #[case] inner: &str,
    #[case] close: &str,
) {
    let text = |levels: usize| {
        let (open, close) = (open.repeat(levels), close.repeat(levels));
        let end = if start.starts_with("fn") { " {}" } else { "" };
        format!("{HEADER}{start}{open}{inner}{close}{end}\n")
    };
    let expected = "expected at most 256 levels of brackets. Move a part to a macro, a function \
                    or a name";
    let check = || {
        let program = parse_program(&text(255), FileId::MAIN).unwrap();
        let written = program.to_string();
        assert_eq!(parse_program(&written, FileId::MAIN).unwrap(), program);
        let message = fault(&text(100_000));
        assert!(message.ends_with(expected), "{message}");
    };
    let megabytes = if cfg!(debug_assertions) { 4 } else { 2 };
    thread::scope(|scope| {
        let thread = thread::Builder::new().stack_size(megabytes << 20);
        thread.spawn_scoped(scope, check).unwrap();
    });
}

#[rstest]
#[case::operators("x = a", " + a", "\n")]
#[case::steps("x = a", ".a", "\n")]
#[case::hops("a", " -> a", "\n")]
#[case::branches("if a {}", " else if a {}", "\n")]
fn a_long_row_does_not_nest(#[case] start: &str, #[case] part: &str, #[case] end: &str) {
    let text = format!("{start}{}{end}", part.repeat(100_000));
    assert_eq!(formatted(&text), text);
}

#[rstest]
#[case::empty("", "end of line at line 1, column 1, expected `fasmpp`")]
#[case::plain_fasm("A.B\n", "'A' at line 1, column 1, expected `fasmpp`")]
#[case::version_1("fasmpp 1\n", "'1' at line 1, column 8, expected `2`")]
#[case::no_design("fasmpp 2\n\na = 1", "'a' at line 3, column 1, expected `design`")]
#[case::no_part(
    "fasmpp 2\ndesign d\n",
    "end of line at line 2, column 9, expected `for`"
)]
#[case::part_without_quotes(
    "fasmpp 2\ndesign d for p",
    "'p' at line 2, column 14, expected the name of a part in double quotes"
)]
fn a_faulty_header_names_its_place(#[case] text: &str, #[case] message: &str) {
    assert_eq!(fault(text), format!("unexpected {message}"));
}

#[rstest]
#[case::import_without_quotes(
    "import f",
    "'f' at line 4, column 8, expected a path in double quotes"
)]
#[case::late_import(
    "a = 1\nimport \"f\"",
    "'i' at line 5, column 1, expected a statement. An `import` goes above all of them"
)]
#[case::late_else(
    "if a {\n}\nelse {\n}",
    "'e' at line 6, column 1, expected a statement. An `else` goes on the line of the `}` above"
)]
#[case::closing_brace("}", "'}' at line 4, column 1, expected a statement")]
#[case::open_block("if a {\n", "end of line at line 5, column 1, expected `}`")]
#[case::close_comparison(
    "if i<4 {\n}",
    "'{' at line 4, column 8, expected `,` or `>`. A comparison has spaces around `<`"
)]
#[case::close_comparison_or_equal(
    "if i<=4 {\n}",
    "'<' at line 4, column 5, expected spaces around the `<` of a comparison"
)]
#[case::close_comparison_after_an_index(
    "if s[0]<4 {\n}",
    "'<' at line 4, column 8, expected spaces around the `<` of a comparison"
)]
#[case::two_comparisons(
    "a = b == c == d",
    "'=' at line 4, column 12, expected no second comparison or range. Put the first one in `( )`"
)]
#[case::two_ranges(
    "a = 1..2..3",
    "'.' at line 4, column 9, expected no second comparison or range. Put the first one in `( )`"
)]
#[case::two_unary_operators(
    "a = ~~b",
    "'~' at line 4, column 6, expected a name, a value, `[` or `(`"
)]
#[case::operator_at_the_end(
    "a = b +\n  c",
    "end of line at line 4, column 8, expected a name, a value, `[` or `(`"
)]
#[case::two_values("a = b c", "'c' at line 4, column 7, expected the end of the line")]
#[case::open_group(
    "a = (b",
    "end of line at line 4, column 7, expected an operator, `,` or `)`"
)]
#[case::list_without_a_comma("a = [b c]", "'c' at line 4, column 8, expected `,` or `]`")]
#[case::comment_before_a_comma(
    "a = [b # c\n, d]",
    "',' at line 5, column 1, expected `]`. The comment of an item goes after its `,`"
)]
#[case::path_in_a_list("a = [b, c -> d]", "'-' at line 4, column 11, expected `,` or `]`")]
#[case::item_in_a_list_of_paths(
    "a = [b -> c, d]",
    "']' at line 4, column 15, expected `->` or `~>`"
)]
#[case::path_as_a_generic_argument(
    "M<a -> b>(c)",
    "'-' at line 4, column 5, expected `,` or `>`. A comparison has spaces around `<`"
)]
#[case::less_in_generics(
    "a = M<i < 0>(b)",
    "'<' at line 4, column 9, expected `( )` around a comparison in `< >`"
)]
#[case::less_or_equal_in_generics(
    "a = M<i <= 0>(b)",
    "'<' at line 4, column 9, expected `( )` around a comparison in `< >`"
)]
#[case::greater_in_generics(
    "a = M<i > 0>(b)",
    "'>' at line 4, column 9, expected `( )` around a comparison in `< >`"
)]
#[case::greater_or_equal_in_generics(
    "a = M<i >= 0>(b)",
    "'>' at line 4, column 9, expected `( )` around a comparison in `< >`"
)]
#[case::greater_than_a_group_in_generics(
    "a = M<i > (0)>(b)",
    "'>' at line 4, column 14, expected `( )` around a comparison in `< >`"
)]
#[case::greater_than_a_negative_value_in_generics(
    "a = M<i > -1>(b)",
    "'>' at line 4, column 13, expected `( )` around a comparison in `< >`"
)]
#[case::path_without_an_end(
    "a ->",
    "end of line at line 4, column 5, expected a name, a value, `[` or `(`"
)]
#[case::block_after_a_path("a -> b {", "'{' at line 4, column 8, expected the end of the line")]
#[case::name_only(
    "s[i]",
    "end of line at line 4, column 5, expected `=`, `->`, `~>` or `{`"
)]
#[case::old_instance(
    "inst u = A(B)",
    "'u' at line 4, column 6, expected `=`, `->`, `~>` or `{`"
)]
#[case::wire_as_a_target(
    "a/b = 3",
    "'=' at line 4, column 5, expected `->`, `~>` or `{`. Only a name with `.NAME` and `[INDEX]` \
     can get a value"
)]
#[case::offset_of_three_numbers(
    "a = (1, 2, 3)",
    "',' at line 4, column 10, expected an operator or `)`"
)]
#[case::bit_range_of_a_value("a = b[3:0]", "':' at line 4, column 8, expected an operator or `]`")]
#[case::bit_range_after_an_index(
    "s[i][3:0] = 1",
    "'[' at line 4, column 5, expected `=`, `->`, `~>` or `{`"
)]
#[case::annotations_after_an_index(
    "s[i] = 1 { a = \"b\" }",
    "'{' at line 4, column 10, expected the end of the line"
)]
#[case::name_as_the_value_of_bits(
    "A.B[3:0] = x",
    "'x' at line 4, column 12, expected a number, as in `4'b1010`"
)]
#[case::large_number(
    "a = 9223372036854775808",
    "'9' at line 4, column 5, expected a number up to 9223372036854775807. Write a larger one as \
     a FASM value, as in `64'hFF`"
)]
#[case::open_text(
    "a = \"b",
    "end of line at line 4, column 7, expected `\"`, `\\\"` or `\\\\`"
)]
#[case::open_backtick(
    "`a = 1",
    "end of line at line 4, column 7, expected a backtick at the end of the name"
)]
#[case::empty_backticks(
    "`` = 1",
    "'`' at line 4, column 2, expected a name between the backticks"
)]
#[case::entry_with_a_colon(
    "a {\n  B: C\n}",
    "':' at line 5, column 4, expected the end of the line"
)]
#[case::macro_without_parameters("macro m {\n}", "'{' at line 4, column 9, expected `(`")]
#[case::parameter_without_a_type(
    "macro m(a) {}",
    "')' at line 4, column 10, expected `:` and a type"
)]
#[case::unknown_type(
    "macro m(a: Tile) {}",
    "'T' at line 4, column 12, expected a type, which is `Int`, `Bool`, `Str`, `Bits`, `Loc`, \
     `Offset`, `Bel`, `Bel<KIND>`, `Wire`, `Pip`, `Pin`, `Net`, `Macro`, `Instance` or `List<TYPE>`"
)]
#[case::list_without_an_item_type(
    "macro m(a: List) {}",
    "')' at line 4, column 16, expected `<` and the type of an item"
)]
#[case::function_without_a_result(
    "fn f() {}",
    "'{' at line 4, column 8, expected `->` and the type of the result"
)]
fn a_syntax_error_names_its_place(#[case] text: &str, #[case] message: &str) {
    assert_eq!(
        fault(&format!("{HEADER}{text}")),
        format!("unexpected {message}")
    );
}

#[rstest]
#[case("a = 1__0", "misplaced underscore in 1__0")]
#[case(
    "a = 1'd2",
    "value 2 does not fit in its declared width 1. Declare a larger width"
)]
#[case("X.A[0:3]", "address high (0) must be >= low (3)")]
#[case("X.A[4294967296:0]", "4294967296 does not fit in 32 bits")]
#[case("X.A[1:0] = 7", "value 7 does not fit in width 2 for feature X.A")]
#[case(
    "X.A[1:0] = 3'b1",
    "declared width 3 exceeds address width 2 for feature X.A"
)]
fn an_invalid_part_names_its_line(#[case] text: &str, #[case] message: &str) {
    let error = parse_program(&format!("{HEADER}\n{text}"), FileId::MAIN).unwrap_err();
    assert!(
        matches!(&error, ParseError::Invalid { line: 5, .. }),
        "{error:?}"
    );
    assert_eq!(error.to_string(), format!("line 5: {message}"));
}

/// The text is that of the tokens and of the spaces between them.
#[rstest]
#[case::name_with_backticks("`a b/c`.x", &[TokenKind::Name, TokenKind::Mark, TokenKind::Name])]
#[case::value("4'b10_1 .. 3", &[TokenKind::Number, TokenKind::Mark, TokenKind::Number])]
#[case::links("a->b ~> c", &[
    TokenKind::Name, TokenKind::Link(Link::Path), TokenKind::Name, TokenKind::Link(Link::Gap),
    TokenKind::Name,
])]
#[case::reserved_word("for forest # in\r\n", &[
    TokenKind::Keyword, TokenKind::Name, TokenKind::Comment, TokenKind::LineEnd,
])]
#[case::open_text("x = \"a\\\" b\n}", &[
    TokenKind::Name, TokenKind::Mark, TokenKind::Str, TokenKind::LineEnd, TokenKind::Mark,
])]
#[case::other_characters("é ` '", &[TokenKind::Mark, TokenKind::Name])]
fn tokens_cover_a_text_with_faults(#[case] text: &str, #[case] expected: &[TokenKind]) {
    let found: Vec<Token> = tokens(text).collect();
    let kinds: Vec<_> = found.iter().map(|token| token.kind).collect();
    assert_eq!(kinds, expected);
    let mut end = 0;
    for token in found {
        assert!(text[end..token.start].chars().all(|space| space == ' '));
        end = token.end;
    }
    assert_eq!(end, text.len());
}
