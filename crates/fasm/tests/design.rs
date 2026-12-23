use fasm::Expression::{self, And, Not, Or};

use fasm::{Number, ValidationError, Value, ValueFormat, is_name, is_site_name};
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
