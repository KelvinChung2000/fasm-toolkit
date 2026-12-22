use fasm::{
    Constant, Design, Driver, Header, Instance, Item, Net, ParseError, Pin, Pip, PipName,
    ValidationError, is_name, is_site_name, parse, parse_design,
};
use rstest::rstest;

fn lines(text: &str) -> Vec<Item> {
    parse(text).unwrap().into_iter().map(Item::Line).collect()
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
    #[values("net", "inst", "design", "fasmpp", "pip", "inpin", "outpin", "gnd")] word: &str,
    #[values("", " = 1", ".A", "[3]", " # c")] suffix: &str,
    #[values(
        "{0}\n",
        "net \"n\" gnd {{\n}}\n{0}\n",
        "inst \"i\" S at X {{\n  {0}\n}}\n"
    )]
    context: &str,
) {
    let line = format!("{word}{suffix}");
    let design = parse_design(
        &context
            .replace("{0}", &line)
            .replace("{{", "{")
            .replace("}}", "}"),
    )
    .unwrap();
    let found = design.items.iter().any(|item| match item {
        Item::Line(parsed) => *parsed == parse(&line).unwrap()[0],
        Item::Instance(instance) => instance.lines == parse(&line).unwrap(),
        Item::Net(_) => false,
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
            name: "top".into(),
            part: "p".into(),
        }),
        items: vec![
            Item::Instance(Instance {
                name: "a\"b".into(),
                site_type: "SLICEL".into(),
                site: "SLICE_X0Y0".into(),
                lines: parse("AFF.ZINI").unwrap(),
                span: None,
            }),
            Item::Net(Net {
                name: "zero".into(),
                driver: Driver::Constant(Constant::Gnd),
                sinks: vec![Pin {
                    instance: "a\"b".into(),
                    name: "A1".into(),
                    span: None,
                }],
                pips: vec![Pip {
                    name: PipName {
                        tile: "T".into(),
                        source: "X".into(),
                        destination: "Y".into(),
                    },
                    span: None,
                }],
                span: None,
            }),
        ],
    };
    assert_eq!(design, expected);
    let Item::Net(net) = &design.items[1] else {
        unreachable!()
    };
    let span = net.span.clone().unwrap();
    let start = text.find("net").unwrap();
    assert_eq!(
        (span.line, &text[span.bytes.unwrap()]),
        (6, text[start..].trim_end())
    );
    assert_eq!(net.pips[0].span.as_ref().unwrap().line, 8);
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
    let error = parse_design("fasmpp 2\ndesign \"a\" part \"b\"\n").unwrap_err();
    let ParseError::Invalid { line: 1, error } = error else {
        panic!("{error}")
    };
    assert_eq!(
        error,
        ValidationError::UnsupportedVersion {
            version: "2".into()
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
fn written_text_is_unchanged(#[case] text: &str) {
    assert_eq!(parse_design(text).unwrap().to_string(), text);
}

#[rstest]
#[case::blank_lines_inside_blocks(
    "fasmpp 1\n\ndesign \"a\" part \"b\"\nnet \"n\" {\n\n  outpin \"i\" O\n\n  # r\n}\n",
    "fasmpp 1\ndesign \"a\" part \"b\"\n\nnet \"n\" {\n  outpin \"i\" O\n}\n"
)]
#[case::compact_spelling(
    "inst \"i\"S at X{ # r\n}\nnet \"n\"gnd{\n  pip T A->B # r\n}",
    "inst \"i\" S at X {\n}\n\nnet \"n\" gnd {\n  pip T A -> B\n}\n"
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
