use fasm::Expression::{self, And, Not, Or, Xor};
use fasm::{
    Annotation, Chain, Comment, Constant, CopyRef, Design, Header, Hop, Include, Instance,
    InstanceStatement, Item, Link, Lut, Macro, MacroItem, Net, NetStatement, NetStatementKind,
    Number, ParseError, Pin, PipName, Placement, Port, PortPlace, PortRef, PortSlice, Reserve,
    ReserveKind, Route, RouteStart, Setting, SettingValue, Span, Step, ValidationError, Value,
    ValueFormat, Version, WireName, is_name, is_site_name, parse, parse_design,
};
use rstest::rstest;

const V1: &str = "fasmpp 1\ndesign \"d\" part \"p\"\n\n";
const V2: &str = "fasmpp 2\ndesign \"d\" part \"p\"\n\n";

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

fn in_instance(header: &str, statement: &str) -> String {
    format!("{header}inst \"i\" S at X {{\n  {statement}\n}}\n")
}

fn in_net(header: &str, statement: &str) -> String {
    format!("{header}net \"n\" {{\n  {statement}\n}}\n")
}

fn only_instance_statement(text: &str) -> InstanceStatement {
    match parse_design(text).unwrap().items.remove(0) {
        Item::Instance(mut instance) => instance.statements.remove(0),
        item => panic!("{item:?}"),
    }
}

fn only_route(statement: &str) -> Route {
    let text = in_net(V2, statement);
    let Item::Net(mut net) = parse_design(&text).unwrap().items.remove(0) else {
        panic!("{text}")
    };
    match net.statements.remove(0).kind {
        Some(NetStatementKind::Route(route)) => route,
        kind => panic!("{kind:?}"),
    }
}

fn pin(instance: &str, name: &str) -> Pin {
    Pin {
        instance: instance.into(),
        name: name.into(),
    }
}

fn wire(tile: Option<&str>, wire: &str) -> Step {
    Step::Wire {
        tile: tile.map(Into::into),
        wire: wire.into(),
    }
}

fn through(site: &str, entry: &str, exit: &str) -> Step {
    Step::Through {
        site: site.into(),
        entry: entry.into(),
        exit: exit.into(),
    }
}

fn port(placement: CopyRef, port: &str) -> PortRef {
    PortRef {
        placement,
        port: port.into(),
    }
}

fn one(copy: &str) -> CopyRef {
    CopyRef::One(copy.into())
}

fn all(array: &str) -> CopyRef {
    CopyRef::All(array.into())
}

fn path(step: Step) -> Hop {
    let link = Link::Path;
    Hop { link, step }
}

fn gap(step: Step) -> Hop {
    let link = Link::Gap;
    Hop { link, step }
}

fn wire_name(tile: &str, wire: &str) -> WireName {
    WireName {
        tile: tile.into(),
        wire: wire.into(),
    }
}

fn only_item(statement: &str) -> Item {
    let mut design = parse_design(&format!("{V2}{statement}")).unwrap();
    assert_eq!(design.items.len(), 1);
    design.items.remove(0)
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

#[rstest]
fn keywords_stay_usable_as_feature_names(
    #[values(
        "net", "inst", "design", "fasmpp", "pip", "inpin", "outpin", "gnd", "attr", "lut", "route",
        "include", "macro", "place", "chain", "reserve", "port", "fixed"
    )]
    word: &str,
    #[values("", " = 1", ".A", "[3]", " # c", " { a = \"b\" }")] suffix: &str,
    #[values(
        "{0}\n",
        "net \"n\" gnd {{\n}}\n{0}\n",
        "inst \"i\" S at X {{\n  {0}\n}}\n"
    )]
    context: &str,
    #[values("", V1, V2)] header: &str,
) {
    let line = format!("{word}{suffix}");
    let context = context
        .replace("{0}", &line)
        .replace("{{", "{")
        .replace("}}", "}");
    let design = parse_design(&format!("{header}{context}")).unwrap();
    let found = design.items.iter().any(|item| match item {
        Item::Line(parsed) => parsed.line == parse(&line).unwrap()[0],
        Item::Instance(instance) => instance.statements == instance_lines(&line),
        _ => false,
    });
    assert!(found, "{line} in {context}");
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
                site_type: "SLICEL".into(),
                site: "SLICE_X0Y0".into(),
                comment: None,
                statements: instance_lines("AFF.ZINI"),
                closing_comment: None,
                span: None,
            }),
            Item::Net(Net {
                name: "zero".into(),
                constant: Some(Constant::Gnd),
                port: None,
                fixed: false,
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

#[test]
fn version_2_statements_become_typed_items() {
    let text = format!(
        "{V2}inst \"i\" SLICEL at SLICE_X0Y0 {{\n  attr AFFMUX = O6\n  \
         lut ALUT O6 = ~A1 # not\n  AFF.ZINI\n}}\n\
         net \"n\" {{\n  route \"i\" AQ -> T W\n  outpin \"i\" AQ\n}}\n"
    );
    let expected = Design {
        header: Some(Header {
            version: Version::V2,
            name: "d".into(),
            part: "p".into(),
            version_comment: None,
            design_comment: None,
            span: None,
        }),
        items: vec![
            Item::Instance(Instance {
                name: "i".into(),
                site_type: "SLICEL".into(),
                site: "SLICE_X0Y0".into(),
                comment: None,
                statements: vec![
                    InstanceStatement::Setting(Setting {
                        name: "AFFMUX".into(),
                        value: SettingValue::Option("O6".into()),
                        annotations: vec![],
                        comment: None,
                        span: None,
                    }),
                    InstanceStatement::Lut(Lut {
                        name: "ALUT".into(),
                        output: "O6".into(),
                        function: Not(input("A1")),
                        annotations: vec![],
                        comment: Some(" not".into()),
                        span: None,
                    }),
                    instance_lines("AFF.ZINI").remove(0),
                ],
                closing_comment: None,
                span: None,
            }),
            Item::Net(Net {
                name: "n".into(),
                constant: None,
                port: None,
                fixed: false,
                comment: None,
                statements: vec![
                    statement(NetStatementKind::Route(Route {
                        start: RouteStart::Pin(pin("i", "AQ")),
                        hops: vec![path(wire(Some("T"), "W"))],
                    })),
                    statement(NetStatementKind::Outpin(pin("i", "AQ"))),
                ],
                closing_comment: None,
                span: None,
            }),
        ],
        ..Design::default()
    };
    assert_eq!(parse_design(&text).unwrap(), expected);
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

fn macro_spans(source: &Macro) -> Vec<&Option<Span>> {
    let items = source.items.iter().flat_map(|item| match item {
        MacroItem::Instance(instance) => instance_spans(instance),
        MacroItem::Net(net) => net_spans(net),
        MacroItem::Place(place) => vec![&place.span],
        MacroItem::Chain(chain) => vec![&chain.span],
        MacroItem::Comment(comment) => vec![&comment.span],
    });
    [&source.span].into_iter().chain(items).collect()
}

fn spans(design: &Design) -> Vec<&Option<Span>> {
    (design.items.iter())
        .flat_map(|item| match item {
            Item::Line(line) => vec![&line.span],
            Item::Instance(instance) => instance_spans(instance),
            Item::Net(net) => net_spans(net),
            Item::Include(include) => vec![&include.span],
            Item::Macro(source) => macro_spans(source),
            Item::Place(place) => vec![&place.span],
            Item::Chain(chain) => vec![&chain.span],
            Item::Reserve(reserve) => vec![&reserve.span],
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
#[case::version_2(
    "fasmpp 2\ndesign \"d\" part \"p\"\ninst \"i\" S at X {\n  attr A = 1 # a\n  lut L O = A1  \n}\n\
     net \"n\" {\n  route T A -> B  # r\n}",
    &[
        (3, "inst \"i\" S at X {\n  attr A = 1 # a\n  lut L O = A1  \n}"),
        (4, "attr A = 1"),
        (5, "lut L O = A1"),
        (7, "net \"n\" {\n  route T A -> B  # r\n}"),
        (8, "route T A -> B"),
    ]
)]
#[case::macros(
    "fasmpp 2\ndesign \"d\" part \"p\"\ninclude \"f\" as \"x\" # i\nmacro \"m\" anchor \"i\" {\n  \
     # c\n  inst \"i\" S at X {\n    A\n  }\n  net \"n\" port \"n\" at T A {\n    route T A -> B\n  \
     }\n  place \"o\" as \"p\" at X # p\n  chain \"p\" a -> b # q\n} # m\n\
     place \"m\" as \"u\" at X, Y\nchain \"u\" a -> b\nreserve T to U except W # r\n",
    &[
        (3, "include \"f\" as \"x\""),
        (
            4,
            "macro \"m\" anchor \"i\" {\n  # c\n  inst \"i\" S at X {\n    A\n  }\n  \
             net \"n\" port \"n\" at T A {\n    route T A -> B\n  }\n  \
             place \"o\" as \"p\" at X # p\n  chain \"p\" a -> b # q\n}"
        ),
        (5, "# c"),
        (6, "inst \"i\" S at X {\n    A\n  }"),
        (7, "A"),
        (9, "net \"n\" port \"n\" at T A {\n    route T A -> B\n  }"),
        (10, "route T A -> B"),
        (12, "place \"o\" as \"p\" at X"),
        (13, "chain \"p\" a -> b"),
        (15, "place \"m\" as \"u\" at X, Y"),
        (16, "chain \"u\" a -> b"),
        (17, "reserve T to U except W"),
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
#[case::setting_in_version_1("inst \"a\" S at X {\n  attr A = B\n}\n")]
#[case::lut_in_version_1("inst \"a\" S at X {\n  lut A O = A1\n}\n")]
#[case::route_in_version_1("net \"a\" gnd {\n  route gnd -> T A\n}\n")]
#[case::include_in_version_1("include \"f\"\n")]
#[case::macro_in_version_1("macro \"m\" anchor \"i\" {\n}\n")]
#[case::place_in_version_1("place \"m\" as \"u\" at X\n")]
#[case::chain_in_version_1("chain \"u\" a -> b\n")]
#[case::reserve_in_version_1("reserve X\n")]
#[case::unclosed_macro("fasmpp 2\ndesign \"d\" part \"p\"\nmacro \"m\" anchor \"i\" {\n")]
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
#[case::version_2(
    r#"fasmpp 2
design "top" part "p"

inst "l0" SLICEL at SLICE_X64Y56 {
  attr AFFMUX = O6
  attr IO = "1.0"
  attr ALUT.INIT = 64'hF0F0
  lut ALUT O6 = A1 & ~A2 | A3 ^ (A4 | 0)
  AFF.ZINI
}

net "n" {
  route "l0" AQ -> INT_R_X41Y56 IMUX1 -> "l0" A3
  route INT_R_X41Y56 LOGIC_OUTS4 -> SE6BEG0 -> through OLOGIC_X1Y51 D1 OQ -> "io" O
}

net "z" gnd {
  route gnd -> INT_R_X41Y50 GFAN1 -> IMUX31
}
"#
)]
#[case::version_2_comments(
    "fasmpp 2 # j\ndesign \"d\" part \"p\" # k\n\n\
     inst \"i\" S at X { # a\n  # b\n  attr A = B # c\n  lut A O = 1 # d\n  F # e\n} # l\n\n\
     net \"n\" vcc { # f\n  # g\n  route vcc -> T A # h\n  # i\n} # m\n"
)]
#[case::version_2_net_keeps_its_order(
    "fasmpp 2\ndesign \"d\" part \"p\"\n\nnet \"n\" {\n  pip T A -> B\n  # c\n  \
     inpin \"i\" I\n  route T A -> C\n  outpin \"i\" O\n}\n\nnet \"open\" {\n}\n"
)]
#[case::macros(
    r#"fasmpp 2
design "top" part "p"

include "segment.fasmpp" # a
include "cpu.fasmpp" as "cpu"

macro "segment" anchor "l0" { # b
  # c
  inst "l0" SLICEL at SLICE_X10Y20 { # d
    # e
    attr A = B
  } # f
  net "en" port "en" at INT_L_X8Y20 BYP_ALT0 fixed { # g
    # h
    route INT_L_X8Y20 BYP_ALT0 -> "l0" A1 # i
  } # j
  net "q" port "q[0]" at "l0" AQ {
  }
  net "z" gnd port "z" at INT_L_X8Y20 GFAN0 fixed {
  }
  place "adder" as "add" at SLICE_X12Y20 # k
  chain "add" co -> ci # l
  # m
} # n

# o
place "segment" as "seg" at SLICE_X33Y82, X1Y2.A fixed # p
chain "seg" count_out[3:1] -> count_in[0:2] # q
chain "seg" a -> b[4]
reserve SLICE_X10Y20
reserve X1Y2.A
reserve INT_L_X2Y80 LH0 # r
reserve INT_L_X2Y80 to INT_R_X17Y90
reserve INT_L_X2Y80 to INT_R_X17Y90 except LH0, LV0 # s

net "clk" fixed {
  route "src" AQ -> INT_L_X8Y20 SE2BEG0 ~> port "seg[*]" "en" # t
  route port "seg[0]" "q[0]" ~> INT_L_X8Y20 LH0 -> LV0
}

net "z" gnd fixed {
}
"#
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
#[case::version_2_compact(
    "fasmpp 02\ndesign \"d\"part\"p\"\ninst \"i\"S at X{\n  attr A.B=4'b0_1#c\n  \
     attr C=\"O6\"\n  lut A O=~ (A1)&(A2|A3)\n}\nnet \"n\"{\n  route\"i\"O->T A->T B->U C\n}",
    "fasmpp 2\ndesign \"d\" part \"p\"\n\ninst \"i\" S at X {\n  attr A.B = 4'b1 #c\n  \
     attr C = O6\n  lut A O = ~A1 & (A2 | A3)\n}\n\nnet \"n\" {\n  route \"i\" O -> T A -> B -> U C\n}\n"
)]
#[case::macros(
    "fasmpp 2\ndesign \"d\" part \"p\"\ninclude \"f\"as\"x\"\n\nmacro \"m\"anchor\"i\"{\n\n\
     inst \"i\"S at X{\n}\nnet \"n\"port\"a\"at\"i\"Q fixed{\nroute\"i\"Q~>port\"u\"\"b\"\n}\n\n#c\n}\n\
     place \"m\"as\"u\"at X ,Y fixed\n\nchain \"u\"a[ 3 : 3 ]->b\nreserve T  to  U except A ,B",
    "fasmpp 2\ndesign \"d\" part \"p\"\n\ninclude \"f\" as \"x\"\n\nmacro \"m\" anchor \"i\" {\n  \
     inst \"i\" S at X {\n  }\n  net \"n\" port \"a\" at \"i\" Q fixed {\n    \
     route \"i\" Q ~> port \"u\" \"b\"\n  }\n  #c\n}\n\nplace \"m\" as \"u\" at X, Y fixed\n\
     chain \"u\" a[3] -> b\nreserve T to U except A, B\n"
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

fn plain(value: u32) -> SettingValue {
    number(value, ValueFormat::Plain, None)
}

fn number(value: u32, format: ValueFormat, width: Option<u64>) -> SettingValue {
    let bits = value.into();
    SettingValue::Number(Number::new(Value { bits, format }, width).unwrap())
}

fn option(text: &str) -> SettingValue {
    SettingValue::Option(text.into())
}

#[rstest]
#[case::word("AFFMUX = O6", "AFFMUX", option("O6"))]
#[case::dotted_name("IFF.ZINV_D.X = ON", "IFF.ZINV_D.X", option("ON"))]
#[case::quoted("IO = \"1.0\"", "IO", option("1.0"))]
#[case::quoted_number("N = \"42\"", "N", option("42"))]
#[case::quoted_empty("N = \"\"", "N", option(""))]
#[case::escaped("N = \"a\\\"\\\\ # b\"", "N", option("a\"\\ # b"))]
#[case::decimal("N = 42", "N", plain(42))]
#[case::hex("N = 64'hF0F0", "N", number(0xF0F0, ValueFormat::Hex, Some(64)))]
#[case::hex_without_width("N = 'hF0", "N", number(0xF0, ValueFormat::Hex, None))]
#[case::binary("N = 4'b101", "N", number(5, ValueFormat::Binary, Some(4)))]
#[case::octal("N = 6'o17", "N", number(15, ValueFormat::Octal, Some(6)))]
#[case::sized_decimal("N = 8'd42", "N", number(42, ValueFormat::Decimal, Some(8)))]
fn setting_survives_the_text(#[case] text: &str, #[case] name: &str, #[case] value: SettingValue) {
    let text = in_instance(V2, &format!("attr {text}"));
    let expected = InstanceStatement::Setting(Setting {
        name: name.into(),
        value,
        annotations: vec![],
        comment: None,
        span: None,
    });
    assert_eq!(only_instance_statement(&text), expected);
    assert_eq!(parse_design(&text).unwrap().to_string(), text);
}

#[rstest]
#[case::option("attr A = B")]
#[case::number("attr A = 4'h1")]
#[case::equation("lut L O = ~A | B")]
fn annotations_survive_the_text(
    #[case] statement: &str,
    #[values("", " # note")] comment: &str,
    #[values("{x=\"1\",y=\"a\\\"b\"}", "  { x = \"1\" , y = \"a\\\"b\" }")] written: &str,
) {
    let [first, second] = [("x", "1"), ("y", "a\"b")].map(|(n, t)| Annotation::from_text(n, t));
    let text = in_instance(V2, &format!("{statement}{written}{comment}"));
    let read = only_instance_statement(&text);
    let (InstanceStatement::Setting(Setting { annotations, .. })
    | InstanceStatement::Lut(Lut { annotations, .. })) = &read
    else {
        panic!("{text}")
    };
    assert_eq!(*annotations, [first.clone(), second.clone()]);
    let expected = in_instance(V2, &format!("{statement} {{ {first}, {second} }}{comment}"));
    assert_eq!(parse_design(&text).unwrap().to_string(), expected);
    let bare = in_instance(V2, &format!("{statement}{comment}"));
    assert_ne!(only_instance_statement(&bare), read);
}

#[rstest]
#[case::attr_without_a_name("attr 5 = A", "'5' at line 5, column 8, expected a setting name")]
#[case::attr_without_a_value(
    "attr A =",
    "end of line at line 5, column 11, expected an option, a quoted option or a number"
)]
#[case::attr_without_equals("attr A B", "'B' at line 5, column 10, expected =")]
#[case::bare_dot(
    "attr A = 1.0",
    "'.' at line 5, column 13, expected the end of the line"
)]
#[case::open_annotations(
    "attr A = B { x = \"1\"",
    "end of line at line 5, column 23, expected `,` or `}`"
)]
#[case::lut_without_an_output("lut A = A1", "'=' at line 5, column 9, expected a name")]
#[case::empty_function(
    "lut A O =",
    "end of line at line 5, column 12, expected a LUT input, `0`, `1`, `~` or `(`"
)]
#[case::operator_without_a_right_side(
    "lut A O = A1 & # c",
    "'#' at line 5, column 18, expected a LUT input, `0`, `1`, `~` or `(`"
)]
#[case::other_constant(
    "lut A O = 10",
    "'1' at line 5, column 13, expected a LUT input, `0`, `1`, `~` or `(`"
)]
#[case::open_parenthesis(
    "lut A O = (A1 | A2",
    "end of line at line 5, column 21, expected an operator or `)`"
)]
fn malformed_instance_statement_is_rejected(#[case] statement: &str, #[case] fault: &str) {
    let error = parse_design(&in_instance(V2, statement)).unwrap_err();
    assert_eq!(error.to_string(), format!("unexpected {fault}"));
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

#[test]
fn setting_wider_than_its_declared_width_is_rejected() {
    let error = parse_design(&in_instance(V2, "attr A = 4'h10")).unwrap_err();
    let (value, width) = (16u8.into(), 4);
    let expected = ValidationError::NumberTooWide { value, width };
    assert_eq!(
        error,
        ParseError::Invalid {
            line: 5,
            error: expected
        }
    );
}

fn input(name: &str) -> Box<Expression> {
    Box::new(Expression::Input(name.into()))
}

#[rstest]
#[case::constant("0", Expression::Constant(false))]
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
    "(A | B) & 1",
    And(
        Box::new(Or(input("A"), input("B"))),
        Box::new(Expression::Constant(true))
    )
)]
#[case::xor_inside_and("A & (B ^ C)", And(input("A"), Box::new(Xor(input("B"), input("C")))))]
#[case::or_inside_xor("(A | B) ^ C", Xor(Box::new(Or(input("A"), input("B"))), input("C")))]
#[case::not_of_a_pair("~(A & B)", Not(Box::new(And(input("A"), input("B")))))]
#[case::double_not("~~A", Not(Box::new(Not(input("A")))))]
fn function_survives_the_text(#[case] function: &str, #[case] expected: Expression) {
    let text = in_instance(V2, &format!("lut L O = {function}"));
    let InstanceStatement::Lut(lut) = only_instance_statement(&text) else {
        panic!("{text}")
    };
    assert_eq!(lut.function, expected);
    assert_eq!(parse_design(&text).unwrap().to_string(), text);
}

#[rstest]
#[case::parentheses("(", ")")]
#[case::not("~", "")]
#[case::both("~ (", ")")]
fn function_has_a_limit_on_nesting(#[case] open: &str, #[case] close: &str) {
    let levels = 256 / open.replace(' ', "").len();
    let nested = |levels: usize| {
        let function = format!("{}A{}", open.repeat(levels), close.repeat(levels));
        parse_design(&in_instance(
            V2,
            &format!("lut L O = {function} & {function}"),
        ))
    };
    assert!(nested(levels).is_ok());
    let error = nested(10_000).unwrap_err().to_string();
    let column = 13 + levels * open.len();
    let place = format!("unexpected '{}' at line 5, column {column}", &open[..1]);
    assert_eq!(
        error,
        format!("{place}, expected at most 256 levels of `~` and `(`")
    );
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
    let text = in_instance(V2, "lut L O = ~A & (B | 1)");
    let InstanceStatement::Lut(lut) = only_instance_statement(&text) else {
        panic!("{text}")
    };
    let parts: Vec<_> = lut
        .function
        .postorder()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(parts, ["A", "~A", "B", "1", "B | 1", "~A & (B | 1)"]);
}

#[rstest]
#[case::wire_after_a_pin_and_a_through(
    "route T A -> \"i\" P -> through X1Y2.A I O -> B",
    RouteStart::Wire(WireName { tile: "T".into(), wire: "A".into() }),
    vec![Step::Pin(pin("i", "P")), through("X1Y2.A", "I", "O"), wire(None, "B")]
)]
#[case::tile_called_through(
    "route through A -> through B C D -> through E -> through -> U F",
    RouteStart::Wire(WireName { tile: "through".into(), wire: "A".into() }),
    vec![through("B", "C", "D"), wire(Some("through"), "E"), wire(None, "through"), wire(Some("U"), "F")]
)]
#[case::tile_called_through_last(
    "route \"i\" O -> through A",
    RouteStart::Pin(pin("i", "O")),
    vec![wire(Some("through"), "A")]
)]
#[case::constant("route vcc -> T A", RouteStart::Constant(Constant::Vcc), vec![wire(Some("T"), "A")])]
#[case::tile_called_gnd(
    "route gnd A -> gnd",
    RouteStart::Wire(WireName { tile: "gnd".into(), wire: "A".into() }),
    vec![wire(None, "gnd")]
)]
#[case::ports(
    "route port \"u\" \"q\" -> T A -> port \"u[0]\" \"a[1]\"",
    RouteStart::Port(port(one("u"), "q")),
    vec![wire(Some("T"), "A"), Step::Port(port(one("u[0]"), "a[1]"))]
)]
#[case::port_of_all_copies(
    "route \"i\" O -> port \"u[*]\" \"a\"",
    RouteStart::Pin(pin("i", "O")),
    vec![Step::Port(port(all("u"), "a"))]
)]
#[case::tile_called_port(
    "route port A -> port B -> port",
    RouteStart::Wire(WireName { tile: "port".into(), wire: "A".into() }),
    vec![wire(Some("port"), "B"), wire(None, "port")]
)]
fn route_becomes_steps(
    #[case] text: &str,
    #[case] start: RouteStart,
    #[case] steps: Vec<Step>,
    #[values("", "   # c")] end: &str,
) {
    let hops = steps.into_iter().map(path).collect();
    assert_eq!(only_route(&format!("{text}{end}")), Route { start, hops });
}

#[test]
fn gap_belongs_to_the_hop_after_it() {
    let route = only_route("route T A ~> B -> through C ~> through X I O ~> \"i\" P");
    let hops = vec![
        gap(wire(None, "B")),
        path(wire(Some("through"), "C")),
        gap(through("X", "I", "O")),
        gap(Step::Pin(pin("i", "P"))),
    ];
    assert_eq!(route.hops, hops);
}

fn slice(name: &str, range: Option<(u32, u32)>) -> PortSlice {
    PortSlice {
        name: name.into(),
        range,
    }
}

fn placement(macro_name: &str, name: &str, sites: &[&str], fixed: bool) -> Placement {
    Placement {
        macro_name: macro_name.into(),
        name: name.into(),
        sites: sites.iter().map(|&site| site.into()).collect(),
        fixed,
        comment: None,
        span: None,
    }
}

fn chain(array: &str, from: PortSlice, to: PortSlice) -> Chain {
    Chain {
        array: array.into(),
        from,
        to,
        comment: None,
        span: None,
    }
}

fn include(path: &str, prefix: Option<&str>) -> Item {
    Item::Include(Include {
        path: path.into(),
        prefix: prefix.map(Into::into),
        comment: None,
        included: None,
        span: None,
    })
}

fn reserve(kind: ReserveKind) -> Item {
    Item::Reserve(Reserve {
        kind,
        comment: None,
        span: None,
    })
}

fn region(from: &str, to: &str, except: &[&str]) -> Item {
    reserve(ReserveKind::Region {
        from: from.into(),
        to: to.into(),
        except: except.iter().map(|&wire| wire.into()).collect(),
    })
}

#[rstest]
#[case::include("include \"a/b.fasmpp\"", include("a/b.fasmpp", None))]
#[case::include_as("include \"b.fasmpp\" as \"cpu\"", include("b.fasmpp", Some("cpu")))]
#[case::place("place \"m\" as \"u\" at X", Item::Place(placement("m", "u", &["X"], false)))]
#[case::place_array(
    "place \"m\" as \"u\" at X, X1Y2.A fixed",
    Item::Place(placement("m", "u", &["X", "X1Y2.A"], true))
)]
#[case::place_at_a_site_called_fixed(
    "place \"m\" as \"u\" at fixed",
    Item::Place(placement("m", "u", &["fixed"], false))
)]
#[case::chain(
    "chain \"u\" co -> ci",
    Item::Chain(chain("u", slice("co", None), slice("ci", None)))
)]
#[case::chain_slices(
    "chain \"u\" a[3:1] -> b[0:2]",
    Item::Chain(chain("u", slice("a", Some((3, 1))), slice("b", Some((0, 2)))))
)]
#[case::chain_one_bit(
    "chain \"u\" a[3] -> b",
    Item::Chain(chain("u", slice("a", Some((3, 3))), slice("b", None)))
)]
#[case::reserve_site("reserve X1Y2.A", reserve(ReserveKind::Site("X1Y2.A".into())))]
#[case::reserve_wire("reserve T W", reserve(ReserveKind::Wire(wire_name("T", "W"))))]
#[case::reserve_wire_called_to("reserve T to", reserve(ReserveKind::Wire(wire_name("T", "to"))))]
#[case::reserve_region("reserve T to U", region("T", "U", &[]))]
#[case::reserve_region_except("reserve T to U except A, B", region("T", "U", &["A", "B"]))]
fn statement_becomes_an_item(
    #[case] text: &str,
    #[case] expected: Item,
    #[values("", " # c")] end: &str,
) {
    let mut expected = expected;
    let comment = match &mut expected {
        Item::Include(include) => &mut include.comment,
        Item::Place(place) => &mut place.comment,
        Item::Chain(chain) => &mut chain.comment,
        Item::Reserve(reserve) => &mut reserve.comment,
        item => panic!("{item:?}"),
    };
    *comment = end.strip_prefix(" #").map(Into::into);
    assert_eq!(only_item(&format!("{text}{end}")), expected);
}

fn macro_net(name: &str, port: Port, fixed: bool) -> MacroItem {
    MacroItem::Net(Net {
        name: name.into(),
        constant: None,
        port: Some(port),
        fixed,
        comment: None,
        statements: vec![],
        closing_comment: None,
        span: None,
    })
}

#[test]
fn macro_holds_typed_items() {
    let text = "macro \"m\" anchor \"i\" { # a\n  inst \"i\" S at X {\n  }\n  \
                net \"n\" port \"a[0]\" at T W {\n  }\n  net \"q\" port \"q\" at \"i\" Q fixed {\n  }\n  \
                place \"o\" as \"p\" at Y\n  chain \"p\" a -> b\n  # c\n} # b\n";
    let expected = Macro {
        name: "m".into(),
        anchor: "i".into(),
        comment: Some(" a".into()),
        items: vec![
            MacroItem::Instance(Instance {
                name: "i".into(),
                site_type: "S".into(),
                site: "X".into(),
                comment: None,
                statements: vec![],
                closing_comment: None,
                span: None,
            }),
            macro_net(
                "n",
                Port {
                    name: "a[0]".into(),
                    at: PortPlace::Wire(wire_name("T", "W")),
                },
                false,
            ),
            macro_net(
                "q",
                Port {
                    name: "q".into(),
                    at: PortPlace::Pin(pin("i", "Q")),
                },
                true,
            ),
            MacroItem::Place(placement("o", "p", &["Y"], false)),
            MacroItem::Chain(chain("p", slice("a", None), slice("b", None))),
            MacroItem::Comment(Comment {
                text: " c".into(),
                span: None,
            }),
        ],
        closing_comment: Some(" b".into()),
        span: None,
    };
    assert_eq!(only_item(text), Item::Macro(expected));
}

#[rstest]
#[case::scalar(slice("a", None), &["a"])]
#[case::down(slice("a", Some((3, 1))), &["a[3]", "a[2]", "a[1]"])]
#[case::up(slice("a", Some((0, 2))), &["a[0]", "a[1]", "a[2]"])]
#[case::one_bit(slice("a", Some((4, 4))), &["a[4]"])]
fn slice_names_its_ports(#[case] slice: PortSlice, #[case] ports: &[&str]) {
    assert_eq!(slice.ports().collect::<Vec<_>>(), ports);
    assert_eq!(slice.port_count(), ports.len() as u64);
}

#[test]
fn port_count_of_the_widest_slice() {
    assert_eq!(slice("a", Some((u32::MAX, 0))).port_count(), 1 << 32);
}

const IN_MACRO: &str = "expected `inst`, `net`, `place`, `chain` or `}`, because a macro has \
                        nothing else";

#[rstest]
#[case::port_outside_a_macro(
    "net \"n\" port \"a\" at T W {\n}",
    "'p' at line 4, column 9, expected {, because only a net in a macro has a port"
)]
#[case::constant_port_outside_a_macro(
    "net \"n\" gnd port \"a\" at T W {\n}",
    "'p' at line 4, column 13, expected {, because only a net in a macro has a port"
)]
#[case::fixed_before_the_constant(
    "net \"n\" fixed gnd {\n}",
    "'g' at line 4, column 15, expected {"
)]
#[case::fixed_joined_to_a_name("net \"n\" fixedly {\n}", "'f' at line 4, column 9, expected {")]
#[case::port_without_a_place(
    "macro \"m\" anchor \"i\" {\nnet \"n\" port \"a\" {\n}\n}",
    "'{' at line 5, column 18, expected at"
)]
#[case::port_at_a_tile(
    "macro \"m\" anchor \"i\" {\nnet \"n\" port \"a\" at T {\n}\n}",
    "'{' at line 5, column 23, expected a name"
)]
#[case::macro_without_an_anchor("macro \"m\" {\n}", "'{' at line 4, column 11, expected anchor")]
#[case::line_in_a_macro(
    "macro \"m\" anchor \"i\" {\n  A.B\n}",
    &format!("'A' at line 5, column 3, {IN_MACRO}")
)]
#[case::include_in_a_macro(
    "macro \"m\" anchor \"i\" {\n  include \"f\"\n}",
    &format!("'i' at line 5, column 3, {IN_MACRO}")
)]
#[case::reserve_in_a_macro(
    "macro \"m\" anchor \"i\" {\n  reserve X\n}",
    &format!("'r' at line 5, column 3, {IN_MACRO}")
)]
#[case::macro_in_a_macro(
    "macro \"m\" anchor \"i\" {\n  macro \"o\" anchor \"i\" {\n  }\n}",
    &format!("'m' at line 5, column 3, {IN_MACRO}")
)]
#[case::include_without_a_name("include f", "'f' at line 4, column 9, expected a quoted name")]
#[case::include_with_an_empty_as(
    "include \"f\" as",
    "end of line at line 4, column 15, expected a quoted name"
)]
#[case::place_without_a_name("place \"m\" at X", "'a' at line 4, column 11, expected as")]
#[case::place_without_a_site(
    "place \"m\" as \"u\" at",
    "end of line at line 4, column 20, expected a site name"
)]
#[case::place_with_a_comma_at_the_end(
    "place \"m\" as \"u\" at X,",
    "end of line at line 4, column 23, expected a site name"
)]
#[case::sites_without_a_comma(
    "place \"m\" as \"u\" at X Y",
    "'Y' at line 4, column 23, expected the end of the line"
)]
#[case::chain_with_fewer_ports(
    "chain \"u\" a[3:1] -> b[1:0]",
    "'b' at line 4, column 21, expected as many ports as there are before the `->`"
)]
#[case::chain_of_a_bus_and_a_scalar(
    "chain \"u\" a[1:0] -> b",
    "'b' at line 4, column 21, expected as many ports as there are before the `->`"
)]
#[case::chain_with_a_gap("chain \"u\" a ~> b", "'~' at line 4, column 13, expected ->")]
#[case::chain_with_an_open_slice(
    "chain \"u\" a[3 -> b",
    "'-' at line 4, column 15, expected `:` or `]`"
)]
#[case::chain_with_a_wide_index(
    "chain \"u\" a[4294967296] -> b",
    "'4' at line 4, column 13, expected the number of a port, up to 4294967295"
)]
#[case::reserve_without_a_name("reserve 5", "'5' at line 4, column 9, expected a site name")]
#[case::reserve_with_an_empty_except(
    "reserve T to U except",
    "end of line at line 4, column 22, expected a name"
)]
#[case::wire_with_except(
    "reserve T W except A",
    "'e' at line 4, column 13, expected the end of the line"
)]
fn malformed_item_is_rejected(#[case] item: &str, #[case] fault: &str) {
    let error = parse_design(&format!("{V2}{item}\n")).unwrap_err();
    assert!(matches!(error, ParseError::Syntax { .. }), "{error}");
    assert_eq!(error.to_string(), format!("unexpected {fault}"));
}

const NO_TILE: &str = "expected a wire name, because the first wire of a route needs its tile, \
                       as in `TILE WIRE`";

#[rstest]
#[case::no_step("route \"i\" O", "end of line at line 5, column 14, expected ->")]
#[case::no_start("route -> T A", "'-' at line 5, column 9, expected a pin or a tile")]
#[case::arrow_without_a_step(
    "route T A -> B ->",
    "end of line at line 5, column 20, expected a pin, a wire or `through`"
)]
#[case::gap_without_a_step(
    "route T A ~>",
    "end of line at line 5, column 15, expected a pin, a wire or `through`"
)]
#[case::two_gaps(
    "route T A ~> ~> B",
    "'~' at line 5, column 16, expected a pin, a wire or `through`"
)]
#[case::copy_without_a_port(
    "route T A -> port \"u\"",
    "end of line at line 5, column 24, expected a quoted name"
)]
#[case::start_without_a_tile("route A -> T B", &format!("'-' at line 5, column 11, {NO_TILE}"))]
#[case::step_without_a_tile(
    "route \"i\" O -> A -> T B",
    &format!("'-' at line 5, column 20, {NO_TILE}")
)]
#[case::last_step_without_a_tile(
    "route gnd -> through X I O -> A",
    &format!("end of line at line 5, column 34, {NO_TILE}")
)]
#[case::through_without_an_exit(
    "route T A -> through X I",
    "end of line at line 5, column 27, expected a name"
)]
#[case::three_names(
    "route T A -> U B C",
    "'C' at line 5, column 20, expected the end of the line"
)]
#[case::unknown_statement(
    "routes T A -> B",
    "'r' at line 5, column 3, expected `outpin`, `inpin`, `pip`, `route` or `}`"
)]
fn malformed_net_statement_is_rejected(#[case] statement: &str, #[case] fault: &str) {
    let error = parse_design(&in_net(V2, statement)).unwrap_err();
    assert_eq!(error.to_string(), format!("unexpected {fault}"));
}
