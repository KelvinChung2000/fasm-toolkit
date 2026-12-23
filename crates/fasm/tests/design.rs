use fasm::Expression::{self, And, Not, Or, Xor};
use fasm::{
    Annotation, Chain, Comment, Constant, Design, Direction, Header, Hop, Import, Instance,
    InstanceStatement, Item, Link, Lut, Macro, MacroItem, Net, NetStatement, NetStatementKind,
    Number, ParseError, Pin, PipName, Place, Port, PortPlace, PortSlice, Reserve, ReserveKind,
    Route, RouteEnd, RouteStart, Setting, SettingValue, Span, Step, Steps, ValidationError, Value,
    ValueFormat, Version, WireName, is_name, is_site_name, parse, parse_design,
};
use rstest::rstest;
use std::num::NonZeroU32;

const V1: &str = "fasmpp 1\ndesign \"d\" part \"p\"\n\n";
const V2: &str = "fasmpp 2\ndesign d for \"p\"\n\n";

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

fn in_instance(statement: &str) -> String {
    format!("{V2}inst i = S(X) {{\n  {statement}\n}}\n")
}

fn in_net(statement: &str) -> String {
    format!("{V2}net n {{\n  {statement}\n}}\n")
}

fn only_instance_statement(text: &str) -> InstanceStatement {
    match parse_design(text).unwrap().items.remove(0) {
        Item::Instance(mut instance) => instance.statements.remove(0),
        item => panic!("{item:?}"),
    }
}

fn only_route(statement: &str) -> Route {
    let text = in_net(statement);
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

fn every_copy(array: &str, port: &str) -> RouteEnd {
    RouteEnd::EveryCopy(pin(array, port))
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
        "include", "macro", "place", "chain", "reserve", "port"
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

#[rstest]
fn version_2_keywords_stay_usable_as_feature_names(
    #[values(
        "net", "inst", "design", "fasmpp", "pip", "inpin", "outpin", "import", "macro", "chain",
        "reserve", "port", "as", "for", "except", "up"
    )]
    word: &str,
    #[values("", "[3:0] = 4'b1010", ".A", "[3]", " # c", " { a = \"b\" }")] suffix: &str,
    #[values("@\n", "net n = 1'b0 {\n}\n@\n", "inst i = S(X) {\n  @\n}\n")] context: &str,
) {
    let line = format!("{word}{suffix}");
    let text = format!("{V2}{}", context.replace('@', &line));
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

#[test]
fn version_2_statements_become_typed_items() {
    let text = format!(
        "{V2}inst i = SLICEL(SLICE_X0Y0) {{\n  AFFMUX: O6\n  \
         ALUT.O6 = ~A1 # not\n  AFF.ZINI\n}}\n\
         net n {{\n  i.AQ -> T/W\n  outpin i.AQ\n}}\n"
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
                kind: "SLICEL".into(),
                place: Place::Site("SLICE_X0Y0".into()),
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
            Item::Import(import) => vec![&import.span],
            Item::Macro(source) => macro_spans(source),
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
    "fasmpp 2\ndesign d for \"p\"\ninst i = S(X) {\n  A: 1 # a\n  L.O = A1  \n}\n\
     net n {\n  T/A -> B  # r\n}\ninst j = S(Y) # s\nnet o = T/C ~> [\n  i.A,\n  j.A,\n]",
    &[
        (3, "inst i = S(X) {\n  A: 1 # a\n  L.O = A1  \n}"),
        (4, "A: 1"),
        (5, "L.O = A1"),
        (7, "net n {\n  T/A -> B  # r\n}"),
        (8, "T/A -> B"),
        (10, "inst j = S(Y)"),
        (11, "net o = T/C ~> [\n  i.A,\n  j.A,\n]"),
        (11, "T/C ~> [\n  i.A,\n  j.A,\n]"),
    ]
)]
#[case::macros(
    "fasmpp 2\ndesign d for \"p\"\nimport \"f\" as x # i\nmacro m<i> {\n  \
     # c\n  inst i = S(X) {\n    A\n  }\n  port n = T/A {\n    T/A -> B\n  \
     }\n  inst p = o(X) # p\n  chain p.a -> p.b # q\n} # m\n\
     inst u = m([\n  X,\n  Y,\n])\nchain u.a -> u.b\nreserve T..U except [W] # r\n",
    &[
        (3, "import \"f\" as x"),
        (
            4,
            "macro m<i> {\n  # c\n  inst i = S(X) {\n    A\n  }\n  \
             port n = T/A {\n    T/A -> B\n  }\n  \
             inst p = o(X) # p\n  chain p.a -> p.b # q\n}"
        ),
        (5, "# c"),
        (6, "inst i = S(X) {\n    A\n  }"),
        (7, "A"),
        (9, "port n = T/A {\n    T/A -> B\n  }"),
        (10, "T/A -> B"),
        (12, "inst p = o(X)"),
        (13, "chain p.a -> p.b"),
        (15, "inst u = m([\n  X,\n  Y,\n])"),
        (19, "chain u.a -> u.b"),
        (20, "reserve T..U except [W]"),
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
#[case::chain_in_version_1("chain u.a -> u.b\n")]
#[case::reserve_in_version_1("reserve X\n")]
#[case::instance_of_version_1_in_version_2(&format!("{V2}inst \"a\" S at X {{\n}}\n"))]
#[case::constant_of_version_1_in_version_2(&format!("{V2}net \"a\" gnd {{\n}}\n"))]
#[case::header_of_version_1_in_version_2("fasmpp 2\ndesign \"d\" part \"p\"\n")]
#[case::unclosed_macro(&format!("{V2}macro m {{\n"))]
#[case::unclosed_net(&format!("{V2}net n {{\n"))]
#[case::unclosed_list(&format!("{V2}inst u = m([X,\n"))]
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
design top for "p"

inst l0 = SLICEL(SLICE_X64Y56) {
  AFFMUX: O6
  IO: "1.0"
  ALUT.INIT: 64'hF0F0
  ALUT.O6 = A1 & ~A2 | A3 ^ (A4 | 1'b0)
  AFF.ZINI
}
inst io = OLOGIC(OLOGIC_X1Y51)

net n {
  l0.AQ -> INT_R_X41Y56/IMUX1 -> l0.A3
  INT_R_X41Y56/LOGIC_OUTS4 -> SE6BEG0 -> OLOGIC_X1Y51(D1 -> OQ) -> io.O
}
net m = l0.AQ -> INT_R_X41Y56/IMUX1 # a
net z = 1'b0 -> INT_R_X41Y50/GFAN1 -> IMUX31
net y = 1'b1 {
  INT_L_X2Y20/VCC_WIRE -> IMUX_L1
}
"#
)]
#[case::version_2_comments(
    "fasmpp 2 # j\ndesign d for \"p\" # k\n\n\
     inst i = S(X) { # a\n  # b\n  A: B # c\n  A.O = 1'b1 # d\n  F # e\n} # l\n\n\
     net n = 1'b1 { # f\n  # g\n  1'b1 -> T/A # h\n  # i\n} # m\n"
)]
#[case::version_2_net_keeps_its_order(
    "fasmpp 2\ndesign d for \"p\"\n\nnet n {\n  pip T/A -> B\n  # c\n  \
     inpin i.I\n  T/A -> C\n  outpin i.O\n}\nnet open {\n}\n"
)]
#[case::names_that_need_quotes(
    "fasmpp 2\ndesign \"my design\" for \"p\"\n\n\
     inst \"it\\\"s\" = \"a macro\"(X)\ninst u.v/w[3] = S(X1Y2.A)\ninst $0 = S(X)\n\n\
     net \"a b\" = \"it\\\"s\".A1 ~> u.v/w[3].\"odd.port\"\n\
     net \"-\" = $0.\"\" ~> \"a[\"[*].q\n"
)]
#[case::macros(
    r#"fasmpp 2
design top for "p"

import "segment.fasmpp" # a
import "cpu.fasmpp" as cpu

macro segment<l0> { # b
  # c
  inst l0 = SLICEL(SLICE_X10Y20) { # d
    # e
    A: B
  } # f
  port en = INT_L_X8Y20/BYP_ALT0 { # g
    # h
    INT_L_X8Y20/BYP_ALT0 -> l0.A1 # i
  } # j
  port q[0] = l0.AQ as q
  port z = INT_L_X8Y20/GFAN0 1'b0 {
  }
  inst add = adder(SLICE_X12Y20) # k
  chain add.co -> add.ci # l
  # m
} # n

macro one {
  inst l0 = SLICEL(SLICE_X10Y20)
}

# o
inst seg = segment([SLICE_X33Y82, X1Y2.A]) # p
inst sr = one<4, up: 1>(SLICE_X33Y82)
inst next = one<right: 12>(sr[3])
inst near = SLICEL<down: 1>(next)

chain seg.count_out[3:1] -> seg.count_in[0:2] # q
chain seg.a -> seg.b[4]

reserve SLICE_X10Y20
reserve X1Y2.A
reserve INT_L_X2Y80/LH0 # r
reserve INT_L_X2Y80..INT_R_X17Y90
reserve INT_L_X2Y80..INT_R_X17Y90 except [LH0, LV0] # s

net clk {
  src.AQ -> INT_L_X8Y20/SE2BEG0 ~> seg[*].en # t
  seg[0].q[0] ~> INT_L_X8Y20/LH0 -> LV0
}
net ends = src.AQ ~> [seg[*].en, near.A1]
net z = 1'b0 {
}
"#
)]
#[case::long_lists(
    r#"fasmpp 2
design top for "p"

inst seg = segment([
  SLICE_X100Y100,
  SLICE_X100Y101,
  SLICE_X100Y102,
  SLICE_X100Y103,
  SLICE_X100Y104,
  SLICE_X100Y105,
]) # a

net inputs = 1'b1 ~> [
  a_long_name_of_an_instance_0.I,
  a_long_name_of_an_instance_1.I,
  a_long_name_of_an_instance_2.I,
] # b
net more {
  1'b1 ~> [
    a_long_name_of_an_instance_0.I,
    a_long_name_of_an_instance_1.I,
    a_long_name_of_an_instance_2.I,
  ] # c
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
    "fasmpp 02\ndesign \"d\"for\"p\"\ninst i=S( X ){\n  A.B:4'b0_1#c\n  \
     C: \"O6\"\n  A.O=~ (A1)&(A2|A3)\n}\nnet n{\n  i.O->T/A->T/B->U/C\n}",
    "fasmpp 2\ndesign d for \"p\"\n\ninst i = S(X) {\n  A.B: 4'b1 #c\n  \
     C: O6\n  A.O = ~A1 & (A2 | A3)\n}\n\nnet n = i.O -> T/A -> B -> U/C\n"
)]
#[case::macros(
    "fasmpp 2\ndesign d for \"p\"\nimport \"f\"as\"x\"\n\nmacro m<i>{\n\n\
     inst i=S(X){\n}\nport a=i.Q as n{\ni.Q~>u.b\n}\n\n#c\n}\n\
     inst u=m([X ,\n\nY,])\ninst v=m([Z])\ninst w=m<2,up:1>( u[1] )\n\n\
     chain u.a[ 3 : 3 ]->u.b\nreserve T..U except [\nA,]",
    "fasmpp 2\ndesign d for \"p\"\n\nimport \"f\" as x\n\nmacro m {\n  \
     inst i = S(X)\n  port a = i.Q as n {\n    \
     i.Q ~> u.b\n  }\n  #c\n}\n\ninst u = m([X, Y])\n\
     inst v = m([Z])\ninst w = m<2, up: 1>(u[1])\n\n\
     chain u.a[3] -> u.b\n\nreserve T..U except A\n"
)]
#[case::names_that_need_no_quotes(
    "fasmpp 2\ndesign \"d\" for \"p\"\ninst \"i[0]\" = \"S\"(X)\nnet \"n\" = \"i[0]\".\"A1\" -> \"u\"[*].a",
    "fasmpp 2\ndesign d for \"p\"\n\ninst i[0] = S(X)\n\nnet n = i[0].A1 -> u[*].a\n"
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
#[case::word("AFFMUX: O6", "AFFMUX", option("O6"))]
#[case::dotted_name("IFF.ZINV_D.X: ON", "IFF.ZINV_D.X", option("ON"))]
#[case::quoted("IO: \"1.0\"", "IO", option("1.0"))]
#[case::quoted_number("N: \"42\"", "N", option("42"))]
#[case::quoted_empty("N: \"\"", "N", option(""))]
#[case::escaped("N: \"a\\\"\\\\ # b\"", "N", option("a\"\\ # b"))]
#[case::decimal("N: 42", "N", plain(42))]
#[case::hex("N: 64'hF0F0", "N", number(0xF0F0, ValueFormat::Hex, Some(64)))]
#[case::hex_without_width("N: 'hF0", "N", number(0xF0, ValueFormat::Hex, None))]
#[case::binary("N: 4'b101", "N", number(5, ValueFormat::Binary, Some(4)))]
#[case::octal("N: 6'o17", "N", number(15, ValueFormat::Octal, Some(6)))]
#[case::sized_decimal("N: 8'd42", "N", number(42, ValueFormat::Decimal, Some(8)))]
fn setting_survives_the_text(#[case] text: &str, #[case] name: &str, #[case] value: SettingValue) {
    let text = in_instance(text);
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
#[case::option("A: B")]
#[case::number("A: 4'h1")]
#[case::equation("L.O = ~A | B")]
fn annotations_survive_the_text(
    #[case] statement: &str,
    #[values("", " # note")] comment: &str,
    #[values("{x=\"1\",y=\"a\\\"b\"}", "  { x = \"1\" , y = \"a\\\"b\" }")] written: &str,
) {
    let [first, second] = [("x", "1"), ("y", "a\"b")].map(|(n, t)| Annotation::from_text(n, t));
    let text = in_instance(&format!("{statement}{written}{comment}"));
    let read = only_instance_statement(&text);
    let (InstanceStatement::Setting(Setting { annotations, .. })
    | InstanceStatement::Lut(Lut { annotations, .. })) = &read
    else {
        panic!("{text}")
    };
    assert_eq!(*annotations, [first.clone(), second.clone()]);
    let expected = in_instance(&format!("{statement} {{ {first}, {second} }}{comment}"));
    assert_eq!(parse_design(&text).unwrap().to_string(), expected);
    let bare = in_instance(&format!("{statement}{comment}"));
    assert_ne!(only_instance_statement(&bare), read);
}

#[rstest]
#[case::setting_without_a_name("5: A", "'5' at line 5, column 3, expected a setting name")]
#[case::setting_without_a_value(
    "A:",
    "end of line at line 5, column 5, expected an option, a quoted option or a number"
)]
#[case::setting_with_two_values("A: B C", "'C' at line 5, column 8, expected the end of the line")]
#[case::bare_dot("A: 1.0", "'.' at line 5, column 7, expected the end of the line")]
#[case::open_annotations(
    "A: B { x = \"1\"",
    "end of line at line 5, column 17, expected `,` or `}`"
)]
#[case::equation_without_an_output(
    "A = A1",
    "' ' at line 5, column 4, expected `.` and an output, as in `LUT.OUTPUT = FUNCTION`"
)]
#[case::empty_function(
    "A.O =",
    "end of line at line 5, column 8, expected a LUT input, `1'b0`, `1'b1`, `~` or `(`"
)]
#[case::operator_without_a_right_side(
    "A.O = A1 & # c",
    "'#' at line 5, column 14, expected a LUT input, `1'b0`, `1'b1`, `~` or `(`"
)]
#[case::other_constant(
    "A.O = 1'b10",
    "'1' at line 5, column 9, expected a LUT input, `1'b0`, `1'b1`, `~` or `(`"
)]
#[case::constant_without_a_width(
    "A.O = 1",
    "'1' at line 5, column 9, expected a LUT input, `1'b0`, `1'b1`, `~` or `(`"
)]
#[case::open_parenthesis(
    "A.O = (A1 | A2",
    "end of line at line 5, column 17, expected an operator or `)`"
)]
fn malformed_instance_statement_is_rejected(#[case] statement: &str, #[case] fault: &str) {
    let error = parse_design(&in_instance(statement)).unwrap_err();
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
    let error = parse_design(&in_instance("A: 4'h10")).unwrap_err();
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
fn function_survives_the_text(#[case] function: &str, #[case] expected: Expression) {
    let text = in_instance(&format!("L.O = {function}"));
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
        parse_design(&in_instance(&format!("L.O = {function} & {function}")))
    };
    assert!(nested(levels).is_ok());
    let error = nested(10_000).unwrap_err().to_string();
    let column = 9 + levels * open.len();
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
    let text = in_instance("L.O = ~A & (B | 1'b1)");
    let InstanceStatement::Lut(lut) = only_instance_statement(&text) else {
        panic!("{text}")
    };
    let parts: Vec<_> = lut
        .function
        .postorder()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        parts,
        ["A", "~A", "B", "1'b1", "B | 1'b1", "~A & (B | 1'b1)"]
    );
}

#[rstest]
#[case::wire_after_a_pin_and_a_through(
    "T/A -> i.P -> X1Y2.A(I -> O) -> B",
    RouteStart::Wire(wire_name("T", "A")),
    vec![Step::Pin(pin("i", "P")), through("X1Y2.A", "I", "O"), wire(None, "B")]
)]
#[case::constant("1'b1 -> T/A", RouteStart::Constant(Constant::Vcc), vec![wire(Some("T"), "A")])]
#[case::keywords_as_names(
    "net/pip -> outpin -> inst.port -> inpin",
    RouteStart::Wire(wire_name("net", "pip")),
    vec![wire(None, "outpin"), Step::Pin(pin("inst", "port")), wire(None, "inpin")]
)]
#[case::names_with_brackets_and_slashes(
    "cpu/u[0].q[1] -> T/A -> u[0]/l0.A1",
    RouteStart::Pin(pin("cpu/u[0]", "q[1]")),
    vec![wire(Some("T"), "A"), Step::Pin(pin("u[0]/l0", "A1"))]
)]
#[case::dotted_instance(
    "a.b.C -> d.e.F",
    RouteStart::Pin(pin("a.b", "C")),
    vec![Step::Pin(pin("d.e", "F"))]
)]
#[case::quoted_names(
    "\"T/A\".b -> i.\"p.q\"",
    RouteStart::Pin(pin("T/A", "b")),
    vec![Step::Pin(pin("i", "p.q"))]
)]
#[case::port_of_every_copy(
    "i.O -> u[*].a",
    RouteStart::Pin(pin("i", "O")),
    vec![Step::Ends(vec![every_copy("u", "a")])]
)]
#[case::ends(
    "i.O -> [ j.I,\n u[*].a[0], \"k l\".I,\n]",
    RouteStart::Pin(pin("i", "O")),
    vec![Step::Ends(vec![
        RouteEnd::Pin(pin("j", "I")),
        every_copy("u", "a[0]"),
        RouteEnd::Pin(pin("k l", "I")),
    ])]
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
    let route = only_route("T/A ~> B -> U/C ~> X(I -> O) ~> i.P");
    let hops = vec![
        gap(wire(None, "B")),
        path(wire(Some("U"), "C")),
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

fn instance(name: &str, kind: &str, place: Place) -> Instance {
    Instance {
        name: name.into(),
        kind: kind.into(),
        place,
        comment: None,
        statements: vec![],
        closing_comment: None,
        span: None,
    }
}

fn site(name: &str) -> Place {
    Place::Site(name.into())
}

fn sites(names: &[&str]) -> Place {
    Place::Sites(names.iter().map(|&name| name.into()).collect())
}

fn steps(count: Option<u32>, direction: Direction, distance: u32, start: &str) -> Place {
    let nonzero = |number| NonZeroU32::new(number).unwrap();
    Place::Steps(Steps {
        count: count.map(nonzero),
        direction,
        distance: nonzero(distance),
        start: start.into(),
    })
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

fn import(path: &str, prefix: Option<&str>) -> Item {
    Item::Import(Import {
        path: path.into(),
        prefix: prefix.map(Into::into),
        comment: None,
        imported: None,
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
#[case::import("import \"a/b.fasmpp\"", import("a/b.fasmpp", None))]
#[case::import_as("import \"b.fasmpp\" as cpu", import("b.fasmpp", Some("cpu")))]
#[case::instance("inst u = m(X)", Item::Instance(instance("u", "m", site("X"))))]
#[case::array(
    "inst u = m([X, X1Y2.A])",
    Item::Instance(instance("u", "m", sites(&["X", "X1Y2.A"])))
)]
#[case::array_of_one("inst u = m([X])", Item::Instance(instance("u", "m", sites(&["X"]))))]
#[case::step_down(
    "inst u = m<down: 2>(X1Y2.A)",
    Item::Instance(instance("u", "m", steps(None, Direction::Down, 2, "X1Y2.A")))
)]
#[case::step_from_a_copy(
    "inst u = m<right: 1>(v[3])",
    Item::Instance(instance("u", "m", steps(None, Direction::Right, 1, "v[3]")))
)]
#[case::copies_by_steps(
    "inst u = m<4, up: 1>(\"a b\")",
    Item::Instance(instance("u", "m", steps(Some(4), Direction::Up, 1, "a b")))
)]
#[case::copies_to_the_left(
    "inst u = m < 4 , left : 10 > ( X )",
    Item::Instance(instance("u", "m", steps(Some(4), Direction::Left, 10, "X")))
)]
#[case::chain(
    "chain u.co -> u.ci",
    Item::Chain(chain("u", slice("co", None), slice("ci", None)))
)]
#[case::chain_slices(
    "chain u.a[3:1] -> u.b[0:2]",
    Item::Chain(chain("u", slice("a", Some((3, 1))), slice("b", Some((0, 2)))))
)]
#[case::chain_one_bit(
    "chain u.a[3] -> u.b",
    Item::Chain(chain("u", slice("a", Some((3, 3))), slice("b", None)))
)]
#[case::reserve_site("reserve X1Y2.A", reserve(ReserveKind::Site("X1Y2.A".into())))]
#[case::reserve_wire("reserve T/W", reserve(ReserveKind::Wire(wire_name("T", "W"))))]
#[case::reserve_region("reserve T..U", region("T", "U", &[]))]
#[case::reserve_region_except_one("reserve T..U except A", region("T", "U", &["A"]))]
#[case::reserve_region_except("reserve T..U except [A, B]", region("T", "U", &["A", "B"]))]
fn statement_becomes_an_item(
    #[case] text: &str,
    #[case] expected: Item,
    #[values("", " # c")] end: &str,
) {
    let mut expected = expected;
    let comment = match &mut expected {
        Item::Import(import) => &mut import.comment,
        Item::Instance(instance) => &mut instance.comment,
        Item::Chain(chain) => &mut chain.comment,
        Item::Reserve(reserve) => &mut reserve.comment,
        item => panic!("{item:?}"),
    };
    *comment = end.strip_prefix(" #").map(Into::into);
    assert_eq!(only_item(&format!("{text}{end}")), expected);
}

fn macro_net(name: &str, port: Port) -> MacroItem {
    MacroItem::Net(Net {
        name: name.into(),
        constant: None,
        port: Some(port),
        comment: None,
        statements: vec![],
        closing_comment: None,
        span: None,
    })
}

#[test]
fn macro_holds_typed_items() {
    let text = "macro m<i> { # a\n  inst i = S(X) {\n  }\n  \
                port a[0] = T/W as n {\n  }\n  port q = i.Q\n  \
                inst p = o(Y)\n  chain p.a -> p.b\n  # c\n} # b\n";
    let expected = Macro {
        name: "m".into(),
        anchor: "i".into(),
        comment: Some(" a".into()),
        items: vec![
            MacroItem::Instance(instance("i", "S", site("X"))),
            macro_net(
                "n",
                Port {
                    name: "a[0]".into(),
                    at: PortPlace::Wire(wire_name("T", "W")),
                },
            ),
            macro_net(
                "q",
                Port {
                    name: "q".into(),
                    at: PortPlace::Pin(pin("i", "Q")),
                },
            ),
            MacroItem::Instance(instance("p", "o", site("Y"))),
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

#[test]
fn port_on_one_line_has_the_path_from_its_place() {
    let text = "macro m {\n  inst i = S(X)\n  port q = i.Q -> T/W\n}\n";
    let Item::Macro(source) = only_item(text) else {
        panic!("{text}")
    };
    let route = Route {
        start: RouteStart::Pin(pin("i", "Q")),
        hops: vec![path(wire(Some("T"), "W"))],
    };
    let at = PortPlace::Pin(pin("i", "Q"));
    let port = Port {
        name: "q".into(),
        at,
    };
    let MacroItem::Net(mut net) = macro_net("q", port) else {
        unreachable!()
    };
    net.statements = vec![statement(NetStatementKind::Route(route))];
    assert_eq!(source.items[1], MacroItem::Net(net));
}

#[rstest]
#[case::only_instance("macro m {\n  inst i = S(X)\n  port q = i.Q\n}\n", "i")]
#[case::named("macro m<j> {\n  inst i = S(X)\n  inst j = S(Y)\n}\n", "j")]
fn macro_has_an_anchor(#[case] text: &str, #[case] anchor: &str) {
    let Item::Macro(source) = only_item(text) else {
        panic!("{text}")
    };
    assert_eq!(source.anchor, anchor);
}

#[rstest]
#[case::no_instance(
    "macro m {\n  # c\n}",
    "line 4: macro m has no instance that it is placed by. Add an `inst`"
)]
#[case::several_instances(
    "macro m {\n  inst i = S(X)\n  inst \"j k\" = S(Y)\n}",
    "line 4: macro m has 2 instances. Name the one that it is placed by, as in `macro m<i> {`"
)]
fn macro_without_an_anchor_is_rejected(#[case] text: &str, #[case] fault: &str) {
    let error = parse_design(&format!("{V2}{text}\n")).unwrap_err();
    assert_eq!(error.to_string(), fault);
}

const IN_MACRO: &str = "expected `inst`, `net`, `port`, `chain` or `}`, because a macro has \
                        nothing else";

#[rstest]
#[case::port_outside_a_macro(
    "port a = T/W {\n}",
    "'p' at line 4, column 1, expected another statement, because only a macro has a port"
)]
#[case::port_without_a_place("macro m {\nport a {\n}\n}", "'{' at line 5, column 8, expected =")]
#[case::port_at_a_tile(
    "macro m {\nport a = T {\n}\n}",
    "'T' at line 5, column 10, expected a pin or a wire with its tile, as in `INSTANCE.PIN` or `TILE/WIRE`"
)]
#[case::line_in_a_macro("macro m {\n  A.B\n}", &format!("'A' at line 5, column 3, {IN_MACRO}"))]
#[case::import_in_a_macro(
    "macro m {\n  import \"f\"\n}",
    &format!("'i' at line 5, column 3, {IN_MACRO}")
)]
#[case::reserve_in_a_macro(
    "macro m {\n  reserve X\n}",
    &format!("'r' at line 5, column 3, {IN_MACRO}")
)]
#[case::macro_in_a_macro(
    "macro m {\n  macro o {\n  }\n}",
    &format!("'m' at line 5, column 3, {IN_MACRO}")
)]
#[case::macro_without_a_brace("macro m", "end of line at line 4, column 8, expected `<` or `{`")]
#[case::macro_with_an_open_anchor("macro m<i {\n}", "'{' at line 4, column 11, expected >")]
#[case::import_without_a_name("import f", "'f' at line 4, column 8, expected a quoted name")]
#[case::import_with_an_empty_as(
    "import \"f\" as",
    "end of line at line 4, column 14, expected a name"
)]
#[case::instance_without_a_kind("inst u", "end of line at line 4, column 7, expected =")]
#[case::instance_without_a_place(
    "inst u = m",
    "end of line at line 4, column 11, expected `<` or `(`"
)]
#[case::instance_without_a_site(
    "inst u = m()",
    "')' at line 4, column 12, expected a site, as in `TYPE(SITE)`, or a list of sites"
)]
#[case::instance_with_a_quoted_site(
    "inst u = m(\"X\")",
    "'\"' at line 4, column 12, expected a site, as in `TYPE(SITE)`, or a list of sites"
)]
#[case::empty_list_of_sites("inst u = m([])", "']' at line 4, column 13, expected a site name")]
#[case::sites_without_brackets("inst u = m(X, Y)", "',' at line 4, column 13, expected )")]
#[case::sites_without_a_comma(
    "inst u = m([X Y])",
    "'Y' at line 4, column 15, expected `,` or `]`. A comment goes after the list"
)]
#[case::comment_in_a_list(
    "inst u = m([\n  X, # c\n  Y\n])",
    "'#' at line 5, column 6, expected a site name"
)]
#[case::steps_from_a_list(
    "inst u = m<up: 1>([X, Y])",
    "'[' at line 4, column 19, expected a site or an instance to start from"
)]
#[case::steps_from_nothing(
    "inst u = m<up: 1>()",
    "')' at line 4, column 19, expected a site or an instance to start from"
)]
#[case::count_without_a_step(
    "inst u = m<4>(X)",
    "'>' at line 4, column 13, expected `,` and a step such as `up: 1`"
)]
#[case::count_of_zero(
    "inst u = m<0, up: 1>(X)",
    "'0' at line 4, column 12, expected a number from 1 to 4294967295"
)]
#[case::step_of_zero(
    "inst u = m<up: 0>(X)",
    "'0' at line 4, column 16, expected a number from 1 to 4294967295"
)]
#[case::step_without_a_distance("inst u = m<up>(X)", "'>' at line 4, column 14, expected :")]
#[case::unknown_direction(
    "inst u = m<north: 1>(X)",
    "'n' at line 4, column 12, expected `up`, `down`, `left` or `right`"
)]
#[case::two_steps(
    "inst u = m<up: 1, left: 1>(X)",
    "',' at line 4, column 17, expected >"
)]
#[case::text_after_an_instance(
    "inst u = m(X) A",
    "'A' at line 4, column 15, expected the end of the line"
)]
#[case::chain_with_fewer_ports(
    "chain u.a[3:1] -> u.b[1:0]",
    "'u' at line 4, column 19, expected as many ports as there are before the `->`"
)]
#[case::chain_of_a_bus_and_a_scalar(
    "chain u.a[1:0] -> u.b",
    "'u' at line 4, column 19, expected as many ports as there are before the `->`"
)]
#[case::chain_with_a_gap("chain u.a ~> u.b", "'~' at line 4, column 11, expected ->")]
#[case::chain_of_two_arrays(
    "chain u.a -> v.b",
    "'v' at line 4, column 14, expected the array from before the `->`, because a chain joins the copies of one array"
)]
#[case::chain_of_a_name(
    "chain u -> v",
    "'u' at line 4, column 7, expected ports of an array, as in `ARRAY.PORT` or `ARRAY.PORT[3:1]`"
)]
#[case::chain_with_an_open_slice(
    "chain u.a[3 -> u.b",
    "'-' at line 4, column 13, expected `:` or `]`"
)]
#[case::chain_with_a_wide_index(
    "chain u.a[4294967296] -> u.b",
    "'4' at line 4, column 11, expected the number of a port, up to 4294967295"
)]
#[case::reserve_without_a_name("reserve 5", "'5' at line 4, column 9, expected a site name")]
#[case::reserve_with_an_empty_except(
    "reserve T..U except",
    "end of line at line 4, column 20, expected a name"
)]
#[case::reserve_without_a_second_tile(
    "reserve T..",
    "end of line at line 4, column 12, expected a tile after the `..`"
)]
#[case::wire_with_except(
    "reserve T/W except A",
    "'e' at line 4, column 13, expected the end of the line"
)]
#[case::net_without_a_path("net n", "end of line at line 4, column 6, expected `=` or `{`")]
#[case::net_with_an_empty_path(
    "net n =",
    "end of line at line 4, column 8, expected a pin or a wire"
)]
#[case::net_with_a_path_and_a_body(
    "net n = a.b -> c.d {\n}",
    "'{' at line 4, column 20, expected the end of the line"
)]
fn malformed_item_is_rejected(#[case] item: &str, #[case] fault: &str) {
    let error = parse_design(&format!("{V2}{item}\n")).unwrap_err();
    assert!(matches!(error, ParseError::Syntax { .. }), "{error}");
    assert_eq!(error.to_string(), format!("unexpected {fault}"));
}

const NO_TILE: &str = "expected the tile of the wire, as in `TILE/WIRE`, because the path has \
                       no wire before it";

#[rstest]
#[case::no_step("i.O", "end of line at line 5, column 6, expected `->` or `~>`")]
#[case::no_start(
    "-> T/A",
    "'-' at line 5, column 3, expected `outpin`, `inpin`, `pip`, a path or `}`"
)]
#[case::arrow_without_a_step(
    "T/A -> B ->",
    "end of line at line 5, column 14, expected a pin or a wire"
)]
#[case::gap_without_a_step("T/A ~>", "end of line at line 5, column 9, expected a pin or a wire")]
#[case::two_gaps("T/A ~> ~> B", "'~' at line 5, column 10, expected a pin or a wire")]
#[case::instance_without_a_pin(
    "T/A -> \"u\"",
    "end of line at line 5, column 13, expected `.` and a pin or a port"
)]
#[case::pin_with_a_dot_first("T/A -> .u", "'.' at line 5, column 10, expected a pin or a wire")]
#[case::empty_pin(
    "T/A -> u.",
    "end of line at line 5, column 12, expected a pin or a port after the `.`"
)]
#[case::array_without_a_port(
    "T/A -> u[*]",
    "end of line at line 5, column 14, expected `.` and a pin or a port"
)]
#[case::start_without_a_tile("A -> T/B", &format!("'A' at line 5, column 3, {NO_TILE}"))]
#[case::step_without_a_tile("i.O -> A -> T/B", &format!("'A' at line 5, column 10, {NO_TILE}"))]
#[case::last_step_without_a_tile(
    "1'b0 -> X(I -> O) -> A",
    &format!("'A' at line 5, column 24, {NO_TILE}")
)]
#[case::through_without_an_exit("T/A -> X(I)", "')' at line 5, column 13, expected ->")]
#[case::through_as_the_start(
    "X(I -> O) -> T/A",
    "'X' at line 5, column 3, expected a pin, a port, a wire, `1'b0` or `1'b1`, because no path starts inside a site"
)]
#[case::every_copy_as_the_start(
    "u[*].q -> T/A",
    "'u' at line 5, column 3, expected one copy, because a path starts at one port"
)]
#[case::every_copy_in_the_middle(
    "T/A -> u[*].a -> B",
    "' ' at line 5, column 16, expected the end of the path, because it has several ends"
)]
#[case::ends_in_the_middle(
    "T/A -> [u.a, v.a] -> B",
    "' ' at line 5, column 20, expected the end of the path, because it has several ends"
)]
#[case::wire_in_a_list(
    "T/A -> [u.a, B]",
    "'B' at line 5, column 16, expected a pin or a port"
)]
#[case::two_steps_without_an_arrow(
    "T/A -> U/B C",
    "'C' at line 5, column 14, expected the end of the line"
)]
#[case::outpin_of_every_copy(
    "outpin u[*].q",
    "'u' at line 5, column 10, expected a pin, as in `INSTANCE.PIN`"
)]
#[case::inpin_of_a_wire(
    "inpin T/A",
    "'T' at line 5, column 9, expected a pin, as in `INSTANCE.PIN`"
)]
#[case::pip_without_a_tile(
    "pip A -> B",
    "' ' at line 5, column 8, expected `/` and a wire, as in `TILE/WIRE`"
)]
fn malformed_net_statement_is_rejected(#[case] statement: &str, #[case] fault: &str) {
    let error = parse_design(&in_net(statement)).unwrap_err();
    assert_eq!(error.to_string(), format!("unexpected {fault}"));
}
