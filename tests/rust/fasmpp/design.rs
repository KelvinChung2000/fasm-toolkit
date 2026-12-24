use fasmpp::Expression::{self, And, Not, Or};
use fasmpp::{Pin, SettingValue};
use rstest::rstest;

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
