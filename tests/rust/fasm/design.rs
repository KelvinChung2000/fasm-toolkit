use fasm::Expression::{self, And, Not, Or};
use fasm::{Number, Pin, SettingValue, ValidationError, Value, ValueFormat};
use fasm_device::{is_name, is_site_name};
use rstest::rstest;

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
fn names_that_need_no_backticks(#[case] text: &str, #[case] name: bool, #[case] site_name: bool) {
    assert_eq!((is_name(text), is_site_name(text)), (name, site_name));
}

#[rstest]
#[case::names("ff", "Q", "ff.Q")]
#[case::parts_of_an_instance("sr.s[0].ff", "Q", "sr.s[0].ff.Q")]
#[case::space("a b", "Q", "`a b`.Q")]
#[case::digit_first("0A", "Q", "`0A`.Q")]
#[case::part_in_backticks("lib.`a b`", "Q", "lib.`a b`.Q")]
#[case::reserved_words("if", "in", "`if`.`in`")]
#[case::dot_in_the_name_of_the_pin("ff", "A.B", "ff.`A.B`")]
fn a_pin_prints_as_a_program_writes_it(
    #[case] instance: String,
    #[case] name: String,
    #[case] text: &str,
) {
    assert_eq!(Pin { instance, name }.to_string(), text);
}

#[rstest]
#[case::name("O6", "O6")]
#[case::number("1.0", "\"1.0\"")]
#[case::reserved_word("if", "\"if\"")]
fn an_option_prints_as_a_program_writes_it(#[case] option: String, #[case] text: &str) {
    assert_eq!(SettingValue::Option(option).to_string(), text);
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

#[test]
fn postorder_gives_operands_first() {
    let constant = Expression::Constant(true);
    let or = Or(input("B"), Box::new(constant.clone()));
    let not = Not(input("A"));
    let function = And(Box::new(not.clone()), Box::new(or.clone()));
    assert_eq!(
        function.postorder(),
        [&*input("A"), &not, &*input("B"), &constant, &or, &function]
    );
}
