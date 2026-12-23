use fasm::Expression::{self, And, Not, Or, Xor};

use fasm::{
    Constant, Design, Header, Instance, InstanceStatement, Item, Net, NetStatement,
    NetStatementKind, Number, ParseError, Pin, PipName, Place, Span, ValidationError, Value,
    ValueFormat, Version, is_name, is_site_name, parse, parse_design,
};
use rstest::rstest;

const V1: &str = "fasmpp 1\ndesign \"d\" part \"p\"\n\n";

fn lines(text: &str) -> Vec<Item> {
    (parse(text).unwrap().into_iter())
        .map(|line| Item::Line(line.into()))
        .collect()
}

fn instance_lines(text: &str) -> Vec<InstanceStatement> {
    (parse(text).unwrap().into_iter())
        .map(|line| InstanceStatement::Line(line.into()))
        .collect()
}

fn pin(instance: &str, name: &str) -> Pin {
    Pin {
        instance: instance.into(),
        name: name.into(),
    }
}

fn statement(kind: NetStatementKind) -> NetStatement {
    NetStatement {
        kind: Some(kind),
        comment: None,
        span: None,
    }
}

#[rstest]
#[case::empty("")]
#[case::blank_lines("\n\nA\n\n")]
#[case::comment("# c\nA.B[3:0] = 4'b1010 { a = \"b\" }\n")]
fn fasm_is_fasmpp(#[case] text: &str) {
    let design = parse_design(text).unwrap();
    assert_eq!(design.header, None);
    assert_eq!(design.items, lines(text));
}

fn finds_line(design: &Design, line: &str) -> bool {
    design.items.iter().any(|item| match item {
        Item::Line(parsed) => parsed.line == parse(line).unwrap()[0],
        Item::Instance(instance) => instance.statements == instance_lines(line),
        _ => false,
    })
}

#[rstest]
fn keywords_stay_usable_as_feature_names(
    #[values(
        "net", "inst", "design", "fasmpp", "pip", "inpin", "outpin", "gnd", "attr", "lut", "route",
        "include", "macro", "place", "reserve", "port"
    )]
    word: &str,
    #[values("", " = 1", ".A", "[3]", " # c", " { a = \"b\" }")] suffix: &str,
    #[values("@\n", "net \"n\" gnd {\n}\n@\n", "inst \"i\" S at X {\n  @\n}\n")] context: &str,
    #[values("", V1)] header: &str,
) {
    let line = format!("{word}{suffix}");
    let text = format!("{header}{}", context.replace('@', &line));
    assert!(finds_line(&parse_design(&text).unwrap(), &line), "{text}");
}

#[test]
fn statements_become_typed_items() {
    let text = "fasmpp 1\ndesign \"top\" part \"p\"\n\
                inst \"a\\\"b\" SLICEL at SLICE_X0Y0 {\n  AFF.ZINI\n}\n\
                net \"zero\" gnd {\n  inpin \"a\\\"b\" A1\n  pip T X -> Y\n}\n";
    let design = parse_design(text).unwrap();
    let expected = Design {
        header: Some(Header {
            version: Version::V1,
            name: "top".into(),
            part: "p".into(),
            version_comment: None,
            design_comment: None,
            span: None,
        }),
        items: vec![
            Item::Instance(Instance {
                name: "a\"b".into(),
                kind: "SLICEL".into(),
                place: Place::Site("SLICE_X0Y0".into()),
                comment: None,
                statements: instance_lines("AFF.ZINI"),
                closing_comment: None,
                span: None,
            }),
            Item::Net(Net {
                name: "zero".into(),
                constant: Some(Constant::Gnd),
                port: None,
                comment: None,
                statements: vec![
                    statement(NetStatementKind::Inpin(pin("a\"b", "A1"))),
                    statement(NetStatementKind::Pip(PipName {
                        tile: "T".into(),
                        source: "X".into(),
                        destination: "Y".into(),
                    })),
                ],
                closing_comment: None,
                span: None,
            }),
        ],
        ..Design::default()
    };
    assert_eq!(design, expected);
}

fn instance_spans(instance: &Instance) -> Vec<&Option<Span>> {
    let statements = instance.statements.iter().map(|statement| match statement {
        InstanceStatement::Line(line) => &line.span,
        InstanceStatement::Setting(setting) => &setting.span,
        InstanceStatement::Lut(lut) => &lut.span,
    });
    [&instance.span].into_iter().chain(statements).collect()
}

fn net_spans(net: &Net) -> Vec<&Option<Span>> {
    let statements = net.statements.iter().map(|statement| &statement.span);
    [&net.span].into_iter().chain(statements).collect()
}

fn spans(design: &Design) -> Vec<&Option<Span>> {
    (design.items.iter())
        .flat_map(|item| match item {
            Item::Line(line) => vec![&line.span],
            Item::Instance(instance) => instance_spans(instance),
            Item::Net(net) => net_spans(net),
            item => panic!("version 1 has no {item:?}"),
        })
        .collect()
}

#[rstest]
#[case::version_1(
    "A = 1 # a\r\ninst \"i\" S at X { # i\n  A # b\n  # c\n} # j\n\
     net \"n\" {\n\n  outpin \"i\" O # d\n  # e\n  inpin \"i\" I\n\tpip T A -> B #f\n}\n",
    &[
        (1, "A = 1 # a"),
        (2, "inst \"i\" S at X { # i\n  A # b\n  # c\n}"),
        (3, "A # b"),
        (4, "# c"),
        (6, "net \"n\" {\n\n  outpin \"i\" O # d\n  # e\n  inpin \"i\" I\n\tpip T A -> B #f\n}"),
        (8, "outpin \"i\" O"),
        (9, "# e"),
        (10, "inpin \"i\" I"),
        (11, "pip T A -> B"),
    ]
)]
fn every_statement_keeps_its_span(#[case] text: &str, #[case] expected: &[(u32, &str)]) {
    let design = parse_design(text).unwrap();
    let found: Vec<_> = (spans(&design).into_iter().flatten())
        .map(|span| (span.line, span.of(text).unwrap()))
        .collect();
    assert_eq!(found, expected);
}

#[rstest]
#[case::signal_net_without_outpin("net \"a\" {\n}\n")]
#[case::constant_net_with_outpin("net \"a\" gnd {\n  outpin \"x\" A\n}\n")]
#[case::instance_without_site("inst \"a\" SLICEL {\n}\n")]
#[case::header_without_design("fasmpp 1\nnet \"a\" gnd {\n}\n")]
#[case::header_after_a_line("A\nfasmpp 1\ndesign \"a\" part \"b\"\n")]
#[case::unclosed_instance("inst \"a\" S at X {\n  A\n")]
#[case::keyword_joined_to_a_name("net \"a\" gnd {\n  pipT X -> Y\n}\n")]
#[case::comment_before_outpin("net \"a\" {\n  # c\n  outpin \"x\" A\n}\n")]
#[case::setting_in_version_1("inst \"a\" S at X {\n  A: B\n}\n")]
#[case::equation_in_version_1("inst \"a\" S at X {\n  A.O = A1\n}\n")]
#[case::path_in_version_1("net \"a\" gnd {\n  T/A -> B\n}\n")]
#[case::instance_of_version_2_in_version_1("inst a = S(X)\n")]
#[case::net_of_version_2_in_version_1("net a = 1'b0 {\n}\n")]
#[case::import_in_version_1("import \"f\"\n")]
#[case::macro_in_version_1("macro m {\n}\n")]
#[case::reserve_in_version_1("reserve X\n")]
fn malformed_statements_are_rejected(#[case] text: &str) {
    assert!(matches!(parse_design(text), Err(ParseError::Syntax { .. })));
}

#[rstest]
#[case::missing("{", "'{' at line 1, column 15, expected a site name")]
#[case::leading_dot(".A {", "'.' at line 1, column 15, expected a site name")]
#[case::trailing_dot("X1Y2. {", "' ' at line 1, column 20, expected a name after `.`")]
#[case::double_dot("X1Y2..A {", "'.' at line 1, column 20, expected a name after `.`")]
#[case::digit_after_a_dot("X1Y2.0 {", "'0' at line 1, column 20, expected a name after `.`")]
#[case::space_before_a_dot("X1Y2 .A {", "'.' at line 1, column 20, expected {")]
fn malformed_site_name_is_rejected(#[case] site: &str, #[case] fault: &str) {
    let error = parse_design(&format!("inst \"i\" S at {site}\n}}\n")).unwrap_err();
    assert_eq!(error.to_string(), format!("unexpected {fault}"));
}

#[test]
fn unknown_version_is_rejected() {
    let error = parse_design("fasmpp 3\ndesign \"a\" part \"b\"\n").unwrap_err();
    let ParseError::Invalid { line: 1, error } = error else {
        panic!("{error}")
    };
    assert_eq!(
        error,
        ValidationError::UnsupportedVersion {
            version: "3".into()
        }
    );
}

#[test]
fn a_text_of_version_2_needs_a_device() {
    let error = parse_design("fasmpp 2\ndesign a for \"b\"\n").unwrap_err();
    let error_of_version_2 = ParseError::Invalid {
        line: 1,
        error: ValidationError::NeedsDevice,
    };
    assert_eq!(error, error_of_version_2);
}

#[rstest]
#[case::header_and_lines("fasmpp 1\ndesign \"a\\\\\" part \"p\"\n\nA\nB\n")]
#[case::instance_comment("inst \"i\" S at X {\n  # kept\n  A[1:0] = 2'b10\n}\n")]
#[case::dotted_site(
    "inst \"i\" LUT4 at X1Y2.A {\n}\n\ninst \"j\" FF at X1Y2.A.FF {\n  ENABLE\n}\n"
)]
#[case::signal_net("net \"n\" {\n  outpin \"i\" O\n  inpin \"j\" I\n  pip T A -> B\n}\n")]
#[case::constant_net_after_a_line("A\n\nnet \"n\" vcc {\n}\n")]
#[case::comments(
    "fasmpp 1 # j\ndesign \"d\" part \"p\" #k\n\n\
     inst \"i\" S at X { # a\n  # b\n  A # c\n} # l\n\n\
     net \"n\" { # d\n  outpin \"i\" O # e\n  # f\n  inpin \"j\" I # g\n  \
     # h\n  pip T A -> B #i\n  #\n} #\n"
)]
fn written_text_is_unchanged(#[case] text: &str) {
    let design = parse_design(text).unwrap();
    assert_eq!(design.to_string(), text);
    assert_eq!(parse_design(&design.to_string()).unwrap(), design);
}

#[rstest]
#[case::blank_lines_inside_blocks(
    "fasmpp 1\n\ndesign \"a\" part \"b\"\nnet \"n\" {\n\n  outpin \"i\" O\n\n  # r\n}\n",
    "fasmpp 1\ndesign \"a\" part \"b\"\n\nnet \"n\" {\n  outpin \"i\" O\n  # r\n}\n"
)]
#[case::compact_spelling(
    "inst \"i\"S at X{ # r\n}\nnet \"n\"gnd{\n  pip T A->B # r\n}",
    "inst \"i\" S at X { # r\n}\n\nnet \"n\" gnd {\n  pip T A -> B # r\n}\n"
)]
#[case::version_1_groups_the_statements_of_a_net(
    "net \"n\" {\n  outpin \"i\" O\n  pip T A -> B\n  inpin \"j\" I\n  pip T B -> C\n  inpin \"k\" I\n}\n",
    "net \"n\" {\n  outpin \"i\" O\n  inpin \"j\" I\n  inpin \"k\" I\n  pip T A -> B\n  pip T B -> C\n}\n"
)]
#[case::version_1_comment_stays_before_its_statement(
    "net \"n\" {\n  outpin \"i\" O\n  # a\n  pip T A -> B\n  # b\n  # c\n  inpin \"j\" I\n  # d\n}\n",
    "net \"n\" {\n  outpin \"i\" O\n  # b\n  # c\n  inpin \"j\" I\n  # a\n  pip T A -> B\n  # d\n}\n"
)]
fn other_spellings_are_normalised(#[case] text: &str, #[case] written: &str) {
    assert_eq!(parse_design(text).unwrap().to_string(), written);
}

#[rstest]
#[case::name("X1Y2", true, true)]
#[case::underscore("CLK_IN", true, true)]
#[case::dots("X1Y2.A.FF", false, true)]
#[case::empty("", false, false)]
#[case::digit_first("0A", false, false)]
#[case::digit_after_a_dot("X1Y2.0", false, false)]
#[case::dot_last("X1Y2.", false, false)]
#[case::dollar("$UserCLK", false, false)]
#[case::space("A B", false, false)]
#[case::space_last("A ", false, false)]
#[case::line_end("A\n", false, false)]
#[case::not_ascii("\u{c4}", false, false)]
fn a_name_is_one_that_survives_the_text(
    #[case] text: &str,
    #[case] name: bool,
    #[case] site_name: bool,
) {
    let survives = |statement: String| {
        parse_design(&statement).is_ok_and(|design| design.to_string() == statement)
    };
    let tile = format!("net \"n\" gnd {{\n  pip {text} A -> B\n}}\n");
    assert_eq!((is_name(text), survives(tile)), (name, name));
    let site = format!("inst \"i\" S at {text} {{\n}}\n");
    assert_eq!((is_site_name(text), survives(site)), (site_name, site_name));
}

#[rstest]
#[case::too_wide(
    ValueFormat::Hex,
    4,
    ValidationError::NumberTooWide { value: 16u8.into(), width: 4 }
)]
#[case::plain(ValueFormat::Plain, 8, ValidationError::PlainWithWidth { width: 8 })]
fn number_that_no_text_gives_is_rejected(
    #[case] format: ValueFormat,
    #[case] width: u64,
    #[case] error: ValidationError,
) {
    let bits = 16u8.into();
    assert_eq!(Number::new(Value { bits, format }, Some(width)), Err(error));
}

fn input(name: &str) -> Box<Expression> {
    Box::new(Expression::Input(name.into()))
}

#[rstest]
#[case::constant("1'b0", Expression::Constant(false))]
#[case::operators_from_tight_to_loose(
    "~A | B ^ C & D",
    Or(
        Box::new(Not(input("A"))),
        Box::new(Xor(input("B"), Box::new(And(input("C"), input("D")))))
    )
)]
#[case::and_groups_from_the_left(
    "A & B & C",
    And(Box::new(And(input("A"), input("B"))), input("C"))
)]
#[case::xor_groups_from_the_left(
    "A ^ B ^ C",
    Xor(Box::new(Xor(input("A"), input("B"))), input("C"))
)]
#[case::or_groups_from_the_left("A | B | C", Or(Box::new(Or(input("A"), input("B"))), input("C")))]
#[case::and_on_the_right("A & (B & C)", And(input("A"), Box::new(And(input("B"), input("C")))))]
#[case::xor_on_the_right("A ^ (B ^ C)", Xor(input("A"), Box::new(Xor(input("B"), input("C")))))]
#[case::or_on_the_right("A | (B | C)", Or(input("A"), Box::new(Or(input("B"), input("C")))))]
#[case::or_inside_and(
    "(A | B) & 1'b1",
    And(
        Box::new(Or(input("A"), input("B"))),
        Box::new(Expression::Constant(true))
    )
)]
#[case::xor_inside_and("A & (B ^ C)", And(input("A"), Box::new(Xor(input("B"), input("C")))))]
#[case::or_inside_xor("(A | B) ^ C", Xor(Box::new(Or(input("A"), input("B"))), input("C")))]
#[case::not_of_a_pair("~(A & B)", Not(Box::new(And(input("A"), input("B")))))]
#[case::double_not("~~A", Not(Box::new(Not(input("A")))))]
fn function_has_no_bracket_that_it_does_not_need(#[case] text: &str, #[case] function: Expression) {
    assert_eq!(function.to_string(), text);
}

#[rstest]
#[case::not(|inner| Not(inner), "~".repeat(10_000) + "A")]
#[case::left(|inner| And(inner, input("B")), "A".to_owned() + &" & B".repeat(10_000))]
#[case::right(
    |inner| Or(input("B"), inner),
    "B | (".repeat(9_999) + "B | A" + &")".repeat(9_999)
)]
fn function_of_any_depth_is_written(
    #[case] grow: fn(Box<Expression>) -> Expression,
    #[case] text: String,
) {
    let function = (0..10_000).fold(*input("A"), |inner, _| grow(Box::new(inner)));
    assert_eq!(function.to_string(), text);
}

#[test]
fn postorder_gives_operands_first() {
    let or = Or(input("B"), Box::new(Expression::Constant(true)));
    let function = And(Box::new(Not(input("A"))), Box::new(or));
    let parts: Vec<_> = (function.postorder().iter())
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        parts,
        ["A", "~A", "B", "1'b1", "B | 1'b1", "~A & (B | 1'b1)"]
    );
}
