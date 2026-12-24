use super::expressions::{Given, one, with_article};
use super::fault::{MOST_NUMBERS, ProgramFault, Role};
use super::offset::Offset;
use super::values::{Kind, List, Value};
use super::{Evaluated, Evaluator, Reported};
use fasmpp::language::{Binary, BinaryOperator, Expression, TextRange, UnaryOperator};
use std::rc::Rc;

/// The length of a text that takes one step to make.
const BYTES_OF_A_STEP: usize = 64;

/// Calculates with two numbers. `None` if the result does not fit.
type Calculate = fn(i64, i64) -> Option<i64>;

fn offset_of(value: &Value<'_>) -> Option<Offset> {
    match value {
        Value::Offset(offset) => Some(*offset),
        _ => None,
    }
}

/// The place of both sides with the operator between them.
fn whole([left, right]: &[Given<'_>; 2]) -> TextRange {
    left.1.through(right.1)
}

impl<'a> Evaluator<'a> {
    pub(super) fn unary(
        &mut self,
        operator: UnaryOperator,
        operand: &'a Expression,
        range: TextRange,
    ) -> Evaluated<Value<'a>> {
        match operator {
            UnaryOperator::Not => self
                .bool(operand, Role::Not)
                .map(|value| Value::Bool(!value)),
            UnaryOperator::Negate => {
                let negative = match self.expression(operand)? {
                    Value::Int(int) => int.checked_neg().map(Value::Int),
                    Value::Offset(offset) => offset.times(-1).map(Value::Offset),
                    other => {
                        let expected = one(&[Kind::Int, Kind::Offset]);
                        return Err(self.wrong_type(operand.range, Role::Negate, expected, &other));
                    }
                };
                negative.ok_or_else(|| self.overflow(BinaryOperator::Subtract, range))
            }
        }
    }

    fn overflow(&mut self, operator: BinaryOperator, range: TextRange) -> Reported {
        let operation = operator.to_string();
        self.report(range, ProgramFault::Overflow { operation })
    }

    pub(super) fn binary(&mut self, binary: &'a Binary) -> Evaluated<Value<'a>> {
        let first = binary.first();
        let mut left = (self.expression(first)?, first.range);
        for (operator, right) in binary.rest().iter() {
            let sides = [left, (self.expression(right)?, right.range)];
            let range = whole(&sides);
            left = (self.apply(*operator, sides)?, range);
        }
        Ok(left.0)
    }

    fn apply(&mut self, operator: BinaryOperator, sides: [Given<'a>; 2]) -> Evaluated<Value<'a>> {
        match operator {
            BinaryOperator::Or => self.truth(operator, sides, |left, right| left | right),
            BinaryOperator::Xor => self.truth(operator, sides, |left, right| left ^ right),
            BinaryOperator::And => self.truth(operator, sides, |left, right| left & right),
            BinaryOperator::Equal => self.is_equal(operator, sides).map(Value::Bool),
            BinaryOperator::NotEqual => {
                (self.is_equal(operator, sides)).map(|is_equal| Value::Bool(!is_equal))
            }
            BinaryOperator::Less => self.compared(operator, sides, |left, right| left < right),
            BinaryOperator::LessOrEqual => {
                self.compared(operator, sides, |left, right| left <= right)
            }
            BinaryOperator::Greater => self.compared(operator, sides, |left, right| left > right),
            BinaryOperator::GreaterOrEqual => {
                self.compared(operator, sides, |left, right| left >= right)
            }
            BinaryOperator::Range => self.range_of(sides),
            BinaryOperator::Add if matches!(sides[0].0, Value::Str(_)) => self.joined_text(sides),
            BinaryOperator::Add => self.sum(operator, sides, i64::checked_add),
            BinaryOperator::Subtract => self.sum(operator, sides, i64::checked_sub),
            BinaryOperator::Multiply => self.product(sides),
            BinaryOperator::Next => self.next_bel(sides),
        }
    }

    fn truth(
        &mut self,
        operator: BinaryOperator,
        sides: [Given<'a>; 2],
        combine: fn(bool, bool) -> bool,
    ) -> Evaluated<Value<'a>> {
        let bool = |value: &Value<'a>| match value {
            Value::Bool(value) => Some(*value),
            _ => None,
        };
        let [left, right] = self.operands(operator, sides, Kind::Bool, bool)?;
        Ok(Value::Bool(combine(left, right)))
    }

    fn is_equal(&mut self, operator: BinaryOperator, sides: [Given<'a>; 2]) -> Evaluated<bool> {
        let range = whole(&sides);
        let [(left, _), (right, _)] = sides;
        left.same(&right).ok_or_else(|| {
            let fault = match left.is_comparable() && right.is_comparable() {
                true => ProgramFault::DifferentTypes {
                    operator,
                    left: left.described(self.device),
                    right: right.described(self.device),
                },
                false => ProgramFault::NotComparable { operator },
            };
            self.report(range, fault)
        })
    }

    fn compared(
        &mut self,
        operator: BinaryOperator,
        sides: [Given<'a>; 2],
        compare: fn(i64, i64) -> bool,
    ) -> Evaluated<Value<'a>> {
        let [left, right] = self.ints(operator, sides)?;
        Ok(Value::Bool(compare(left, right)))
    }

    fn range_of(&mut self, sides: [Given<'a>; 2]) -> Evaluated<Value<'a>> {
        let range = whole(&sides);
        let [start, end] = self.ints(BinaryOperator::Range, sides)?;
        let list = List::Range(start..end);
        let count = list.len(self.device);
        if count > MOST_NUMBERS {
            return Err(self.report(range, ProgramFault::LongRange { count }));
        }
        Ok(Value::List(Rc::new(list)))
    }

    fn joined_text(&mut self, sides: [Given<'a>; 2]) -> Evaluated<Value<'a>> {
        let range = whole(&sides);
        let text = |value: &Value<'a>| match value {
            Value::Str(text) => Some(text.clone()),
            _ => None,
        };
        let [left, right] = self.operands(BinaryOperator::Add, sides, Kind::Str, text)?;
        self.work((left.len() + right.len()) / BYTES_OF_A_STEP, range)?;
        Ok(Value::Str([&*left, &*right].concat().into()))
    }

    /// Two numbers, or a place or an offset that an offset moves.
    fn sum(
        &mut self,
        operator: BinaryOperator,
        sides: [Given<'a>; 2],
        calculate: Calculate,
    ) -> Evaluated<Value<'a>> {
        let start = match sides[0].0 {
            Value::Offset(offset) => offset,
            Value::Loc(_) | Value::Bel(_) => Offset::default(),
            _ => return self.arithmetic(operator, sides, calculate),
        };
        let range = whole(&sides);
        let [(left, _), right] = sides;
        let by = self.operand(right, Role::Right(operator), Kind::Offset, offset_of)?;
        let offset = start.join(by, calculate);
        let offset = offset.ok_or_else(|| self.overflow(operator, range))?;
        let device = self.device;
        let moved = match left {
            Value::Loc(tile) => {
                (offset.tile_from(device, tile, device.tile_name(tile))).map(Value::Loc)
            }
            Value::Bel(bel) => offset.bel_from(device, bel).map(Value::Bel),
            _ => Ok(Value::Offset(offset)),
        };
        self.reporting(range, moved)
    }

    fn product(&mut self, sides: [Given<'a>; 2]) -> Evaluated<Value<'a>> {
        let operator = BinaryOperator::Multiply;
        let range = whole(&sides);
        let product = match &sides {
            [(Value::Offset(offset), _), (Value::Int(count), _)]
            | [(Value::Int(count), _), (Value::Offset(offset), _)] => offset.times(*count),
            [(Value::Offset(_), _), (other, range)] => {
                let role = Role::Right(operator);
                return Err(self.wrong_type(*range, role, one(&[Kind::Int]), other));
            }
            _ => return self.arithmetic(operator, sides, i64::checked_mul),
        };
        (product.map(Value::Offset)).ok_or_else(|| self.overflow(operator, range))
    }

    fn next_bel(&mut self, sides: [Given<'a>; 2]) -> Evaluated<Value<'a>> {
        let operator = BinaryOperator::Next;
        let range = whole(&sides);
        let [left, right] = sides;
        let bel = |value: &Value<'a>| match value {
            Value::Bel(bel) => Some(*bel),
            _ => None,
        };
        let bel = self.operand(left, Role::Left(operator), Kind::Bel, bel)?;
        let by = self.operand(right, Role::Right(operator), Kind::Offset, offset_of)?;
        let next = by.next_bel(self.device, bel);
        self.reporting(range, next).map(Value::Bel)
    }

    fn arithmetic(
        &mut self,
        operator: BinaryOperator,
        sides: [Given<'a>; 2],
        calculate: Calculate,
    ) -> Evaluated<Value<'a>> {
        let range = whole(&sides);
        let [left, right] = self.ints(operator, sides)?;
        let result = calculate(left, right).map(Value::Int);
        result.ok_or_else(|| self.overflow(operator, range))
    }

    fn ints(&mut self, operator: BinaryOperator, sides: [Given<'a>; 2]) -> Evaluated<[i64; 2]> {
        let int = |value: &Value<'a>| match value {
            Value::Int(int) => Some(*int),
            _ => None,
        };
        self.operands(operator, sides, Kind::Int, int)
    }

    fn operands<T>(
        &mut self,
        operator: BinaryOperator,
        [left, right]: [Given<'a>; 2],
        kind: Kind,
        read: impl Fn(&Value<'a>) -> Option<T>,
    ) -> Evaluated<[T; 2]> {
        Ok([
            self.operand(left, Role::Left(operator), kind, &read)?,
            self.operand(right, Role::Right(operator), kind, &read)?,
        ])
    }

    fn operand<T>(
        &mut self,
        (value, range): Given<'a>,
        role: Role,
        kind: Kind,
        read: impl Fn(&Value<'a>) -> Option<T>,
    ) -> Evaluated<T> {
        read(&value).ok_or_else(|| {
            let expected = with_article(&kind.to_string());
            self.wrong_type(range, role, expected, &value)
        })
    }
}
