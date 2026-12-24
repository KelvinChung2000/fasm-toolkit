use fasm::{
    Address, Annotation, Line, Number, ParseError, SetFeature, ValidationError, Value, ValueFormat,
    parse, to_canonical_text, to_text,
};
use num_bigint::BigUint;
use rstest::rstest;

#[rstest]
#[case::enabled("A.B\n")]
#[case::explicit_one("A = 1\n")]
#[case::bit("A[17]\n")]
#[case::one_bit_range("A[17:17]\n")]
#[case::hex("A[63:32] = 32'hFF\n")]
#[case::binary("A[3:0] = 4'b1010\n")]
#[case::octal("A[7:0] = 8'o52\n")]
#[case::decimal("A[7:0] = 8'd42\n")]
#[case::annotated("A { .top = \"a \\\"b\\\" \\\\\", c = \"\" } # tail \n")]
#[case::annotation_only("{ a = \"b\" }\n")]
#[case::comments("#\n#  text\n")]
fn text_in_the_written_form_is_unchanged(#[case] text: &str) {
    assert_eq!(to_text(parse(text).unwrap()), text);
}

#[rstest]
#[case::unsized_value("A[7:0] = 'hff", "A[7:0] = 8'hFF\n")]
#[case::narrow_declared_width("A[7:0]=4'b1_0", "A[7:0] = 8'b10\n")]
#[case::spaced_tokens("\tA [ 7 : 0 ]  =  8 ' d 1 ", "A[7:0] = 8'd1\n")]
#[case::carriage_returns("A\r\n\r\nB\r", "A\nB\n")]
#[case::empty("", "\n")]
fn other_spellings_are_normalised(#[case] text: &str, #[case] written: &str) {
    assert_eq!(to_text(parse(text).unwrap()), written);
}

#[rstest]
#[case("Z[1] = 1\nA[0] = 1\nA[3:0] = 4'b0100", "A\nA[2]\nZ[1]\n")]
#[case("A[33:32] = 2'b11", "A[32]\nA[33]\n")]
#[case("A[7:0] = 8'b0\n# comment", "\n")]
#[case("A[4294967295:4294967294] = 2'b10", "A[4294967295]\n")]
fn canonical_text_has_one_sorted_line_per_set_bit(#[case] text: &str, #[case] canonical: &str) {
    assert_eq!(to_canonical_text(parse(text).unwrap()), canonical);
}

#[rstest]
#[case("A\nE..F", 2, 2)]
#[case("A[4:x] = 2", 1, 5)]
#[case("A[4:0]=5'hZ", 1, 11)]
#[case("A[1:0] = 'b", 1, 12)]
#[case("A =", 1, 4)]
#[case("A { x = \"C:\\tmp\" }", 1, 12)]
#[case("A { x = \"y\", }", 1, 12)]
#[case("A B", 1, 3)]
#[case("# é\né", 2, 1)]
fn a_syntax_error_names_its_place(
    #[case] text: &str,
    #[case] expected_line: usize,
    #[case] expected_column: usize,
) {
    let Err(ParseError::Syntax { line, column, .. }) = parse(text) else {
        panic!("{text:?} has a syntax error");
    };
    assert_eq!((line, column), (expected_line, expected_column));
}

#[rstest]
#[case("A = 2", "line 1: value 2 does not fit in width 1 for feature A")]
#[case("A\nA[0:3]", "line 2: address high (0) must be >= low (3)")]
#[case(
    "A[3:0] = 8'h1",
    "line 1: declared width 8 exceeds address width 4 for feature A"
)]
#[case(
    "A[3:0] = 1'd2",
    "line 1: value 2 does not fit in declared width 1 for feature A"
)]
#[case("A[4294967296]", "line 1: 4294967296 does not fit in 32 bits")]
#[case("A[7_:0]", "line 1: misplaced underscore in 7_")]
fn an_invalid_line_names_its_fault(#[case] text: &str, #[case] message: &str) {
    assert_eq!(parse(text).unwrap_err().to_string(), message);
}

#[rstest]
#[case("plain")]
#[case(r#"a "quoted" \ path"#)]
fn annotation_text_survives_its_escapes(#[case] text: &str) {
    let annotation = Annotation::from_text("note", text);
    let line = Line {
        annotations: vec![annotation.clone()],
        ..Line::default()
    };
    assert_eq!(annotation.text(), text);
    assert_eq!(parse(&line.to_string()).unwrap(), [line]);
}

#[rstest]
#[case("\"")]
#[case("\\")]
#[case("\\n")]
#[case("a\nb")]
fn an_unescaped_annotation_is_rejected(#[case] escaped: &str) {
    assert!(matches!(
        Annotation::from_escaped("note", escaped),
        Err(ValidationError::UnescapedAnnotation { .. })
    ));
}

#[test]
fn a_built_line_writes_like_a_parsed_one() {
    let value = Value {
        bits: BigUint::from(10u8),
        format: ValueFormat::Binary,
    };
    let address = Address::range(3, 0).unwrap();
    let set_feature = SetFeature::assigned("A.INIT", Some(address), value).unwrap();
    assert_eq!(
        parse("A.INIT[3:0] = 4'b1010").unwrap(),
        [Line::from(set_feature)]
    );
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
