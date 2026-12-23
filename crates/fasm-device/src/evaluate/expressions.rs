use super::fault::{MOST_DEPTH, MOST_NUMBERS, ProgramFault, Role, closest_name};
use super::library::{self, LIBRARY, LibraryFunction, Run};
use super::offset::Offset;
use super::scopes::{Binding, Group, Key, Origin, Scope};
use super::values::{AnyOf, Callable, Instance, Kind, List, MacroValue, ModuleId, Value, depth_of};
use super::{BodyKind, Evaluated, Evaluator, Flow, Place, Reported, all};
use crate::fault::{Code, Spelled};
use fasm::FileId;
use fasm::language::{
    Argument, Binary, BinaryOperator, Block, Expression, ExpressionKind, Function, Located, Name,
    NonEmpty, Parameter, Postfix, Step, TextRange, UnaryOperator,
};
use std::rc::Rc;

/// A value for a parameter and its place in the text.
pub(super) type Given<'a> = (Value<'a>, TextRange);

/// The length of a text that takes one step to make.
const BYTES_OF_A_STEP: usize = 64;

/// `an Int` or `a Bel | Wire`.
fn one(kinds: &'static [Kind]) -> String {
    with_article(&AnyOf(kinds).to_string())
}

fn with_article(kind: &str) -> String {
    let article = if kind.starts_with(['I', 'O']) {
        "an"
    } else {
        "a"
    };
    format!("{article} {kind}")
}

fn parameter_list<'p>(parameters: impl Iterator<Item = &'p Parameter>) -> String {
    let texts: Vec<_> = parameters
        .map(|Parameter { name, kind }| format!("{}: {}", name.value, kind.value))
        .collect();
    texts.join(", ")
}

/// The part of `postfix` before its step `count`, for a fault.
pub(super) fn before_step(postfix: &Postfix, count: usize) -> String {
    let steps = postfix.steps.iter().take(count).cloned();
    let start = steps.fold(postfix.start.clone(), Expression::with_step);
    start.to_string()
}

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
    pub(super) fn file_of(&self, module: ModuleId) -> FileId {
        self.module_files[module.0]
    }

    pub(super) fn wrong_type(
        &mut self,
        range: TextRange,
        role: Role,
        expected: impl Into<String>,
        found: &Value<'a>,
    ) -> Reported {
        let fault = ProgramFault::WrongType {
            role,
            expected: expected.into(),
            found: found.described(self.device),
        };
        self.report(range, fault)
    }

    /// The value of `expression`, which a name or a parameter can get.
    pub(super) fn expression(&mut self, expression: &'a Expression) -> Evaluated<Value<'a>> {
        let value = self.part(expression)?;
        self.settled(value, expression)
    }

    fn settled(&mut self, value: Value<'a>, expression: &'a Expression) -> Evaluated<Value<'a>> {
        let range = expression.range;
        let name = || expression.to_string();
        let fault = match value {
            Value::Function(_) => ProgramFault::FunctionAsValue { name: name() },
            Value::Import(_) => ProgramFault::ImportAsValue { name: name() },
            Value::Group(group) => match group.items() {
                Some(items) => {
                    let values = items.map(|item| item.value.clone().ok_or(Reported));
                    let values = values.collect::<Evaluated<Vec<_>>>()?;
                    return self.shallow(values.into(), range);
                }
                None => ProgramFault::NotAList { name: name() },
            },
            value => return Ok(value),
        };
        Err(self.report(range, fault))
    }

    /// Fails for a value that is inside too many others.
    fn shallow(&mut self, value: Value<'a>, range: TextRange) -> Evaluated<Value<'a>> {
        match value.depth() > MOST_DEPTH {
            true => Err(self.report(range, ProgramFault::DeepValue)),
            false => Ok(value),
        }
    }

    pub(super) fn int(&mut self, expression: &'a Expression, role: Role) -> Evaluated<i64> {
        match self.expression(expression)? {
            Value::Int(int) => Ok(int),
            other => Err(self.wrong_type(expression.range, role, one(&[Kind::Int]), &other)),
        }
    }

    pub(super) fn bool(&mut self, expression: &'a Expression, role: Role) -> Evaluated<bool> {
        match self.expression(expression)? {
            Value::Bool(value) => Ok(value),
            other => Err(self.wrong_type(expression.range, role, one(&[Kind::Bool]), &other)),
        }
    }

    pub(super) fn list(
        &mut self,
        expression: &'a Expression,
        role: Role,
    ) -> Evaluated<Rc<List<'a>>> {
        match self.expression(expression)? {
            Value::List(list) => Ok(list),
            other => Err(self.wrong_type(expression.range, role, one(&[Kind::List(&[])]), &other)),
        }
    }

    /// The value of `expression` where another step can follow, so it can also be a function,
    /// a file or a group.
    pub(super) fn part(&mut self, expression: &'a Expression) -> Evaluated<Value<'a>> {
        Ok(match &expression.value {
            ExpressionKind::Name(name) => return self.name(name, expression.range),
            ExpressionKind::Int(int) => Value::Int(*int),
            ExpressionKind::Value(number) => Value::Bits(number),
            ExpressionKind::Str(text) => Value::Str((&**text).into()),
            ExpressionKind::Bool(value) => Value::Bool(*value),
            ExpressionKind::List(block) => {
                let items = block.items.iter();
                let values = all(items.map(|item| self.expression(&item.value)))?;
                return self.shallow(values.into(), expression.range);
            }
            ExpressionKind::Offset(offset) => {
                let [columns, rows] = &**offset;
                let columns = self.int(columns, Role::Offset);
                let rows = self.int(rows, Role::Offset)?;
                let columns = columns?;
                Value::Offset(Offset { columns, rows })
            }
            ExpressionKind::Postfix(postfix) => {
                let count = postfix.steps.rest.len() + 1;
                return self.steps(postfix, count);
            }
            ExpressionKind::Unary(operator, operand) => {
                return self.unary(*operator, operand, expression.range);
            }
            ExpressionKind::Binary(binary) => return self.binary(binary),
        })
    }

    pub(super) fn name(&mut self, name: &'a Name, range: TextRange) -> Evaluated<Value<'a>> {
        let value = self.named_value(name, range);
        if self.look.is_some() {
            self.note_name(name, range, value.as_ref().ok());
        }
        value
    }

    fn named_value(&mut self, name: &'a Name, range: TextRange) -> Evaluated<Value<'a>> {
        let text = name.as_str();
        if let Some(binding) = self.lookup(text) {
            return binding.value.clone().ok_or(Reported);
        }
        if let Some(function) = LibraryFunction::find(text) {
            return Ok(Value::Function(Callable::Library(function)));
        }
        if let Ok(tile) = self.device.tile(text) {
            return Ok(Value::Loc(tile));
        }
        if let Ok(bel) = self.device.site(text) {
            return Ok(Value::Bel(bel));
        }
        if self.is_partial() {
            return Err(Reported);
        }
        let similar = self.similar_name(text);
        let name = text.to_owned();
        Err(self.report(range, ProgramFault::UnknownName { name, similar }))
    }

    /// The defined name closest to `name`. A macro can miss one at each of many places, so the
    /// answer is kept.
    fn similar_name(&mut self, name: &'a str) -> Option<String> {
        if let Some(known) = self.similar.get(name) {
            return known.clone();
        }
        let device = self.device;
        let defined = self.visible().flat_map(|scope| scope.names.keys().copied());
        let similar = closest_name(
            name,
            (defined.chain(LIBRARY.iter().map(|function| function.name)))
                .chain(device.tiles().map(|tile| device.tile_name(tile)))
                .chain(device.sites().map(|bel| device.site_name(bel))),
        );
        self.similar.insert(name, similar.clone());
        similar
    }

    /// The value of the first `count` steps of `postfix`.
    fn steps(&mut self, postfix: &'a Postfix, count: usize) -> Evaluated<Value<'a>> {
        let mut value = self.part(&postfix.start)?;
        for (index, step) in postfix.steps.iter().take(count).enumerate() {
            let from = self.look.is_some().then(|| value.clone());
            let next = self.step(value, (postfix, index), step);
            if let Some(from) = from {
                self.note_step(&from, next.as_ref().ok(), (postfix, index));
            }
            value = next?;
        }
        Ok(value)
    }

    fn step(
        &mut self,
        from: Value<'a>,
        (postfix, index): (&'a Postfix, usize),
        step: &'a Located<Step>,
    ) -> Evaluated<Value<'a>> {
        let device = self.device;
        let range = postfix.start.range.through(step.range);
        let owner = || before_step(postfix, index);
        match (&step.value, from) {
            (Step::Field(name), Value::Loc(tile)) => {
                let bel = library::bel_of(device, tile, name.as_str());
                self.reporting(range, bel).map(Value::Bel)
            }
            (Step::Field(name), Value::Bel(bel)) => {
                let pin = library::pin_of(device, bel, name.as_str());
                self.reporting(range, pin)
            }
            (Step::Field(name), Value::Instance(instance)) => {
                let owner = || format!("instance {}", Code(&owner()));
                self.field(instance.names.part(name.as_str()), name, owner, range)
            }
            (Step::Field(name), Value::Import(module)) => {
                let part = self.modules[module.0].part(name.as_str());
                self.field(part, name, || format!("file {}", Code(&owner())), range)
            }
            (Step::Field(name), Value::Group(group)) => {
                self.group_part(&group, Key::Field(name.as_str()), owner, range)
            }
            (Step::Field(name), other) => {
                let name = name.to_string();
                let kinds = &[Kind::Loc, Kind::Bel, Kind::Instance];
                Err(self.wrong_type(range, Role::Field { name }, one(kinds), &other))
            }
            (Step::Wire(name), Value::Loc(tile)) => {
                let wire = library::wire_of(device, tile, name.as_str());
                self.reporting(range, wire)
            }
            (Step::Wire(name), other) => {
                let name = name.to_string();
                Err(self.wrong_type(range, Role::Wire { name }, one(&[Kind::Loc]), &other))
            }
            (Step::Index(index), Value::List(list)) => {
                let index = self.int(index, Role::Index)?;
                let item = u64::try_from(index).ok();
                let item = item.and_then(|index| list.item(index, device));
                item.ok_or_else(|| {
                    let fault = ProgramFault::UnknownItem {
                        list: owner(),
                        index,
                        count: list.len(device),
                    };
                    self.report(range, fault)
                })
            }
            (Step::Index(index), Value::Group(group)) => {
                let index = self.int(index, Role::Index)?;
                self.group_part(&group, Key::Index(index), owner, range)
            }
            (Step::Index(_), other) => {
                let expected = one(&[Kind::List(&[])]);
                Err(self.wrong_type(range, Role::Indexed, expected, &other))
            }
            (Step::Generics(arguments), Value::Macro(value)) if value.generics.is_empty() => {
                self.with_generics(&value, arguments, range)
            }
            (Step::Generics(_), other) => {
                let expected = "a Macro that has none yet";
                Err(self.wrong_type(range, Role::Generics, expected, &other))
            }
            (Step::Call(arguments), callee) => self.call(callee, arguments, owner, range),
        }
    }

    fn field(
        &mut self,
        part: Result<Value<'a>, Option<Vec<String>>>,
        name: &'a Name,
        owner: impl FnOnce() -> String,
        range: TextRange,
    ) -> Evaluated<Value<'a>> {
        part.map_err(|known| match known {
            None => Reported,
            Some(known) => {
                let owner = owner();
                let name = name.as_str().to_owned();
                self.report(range, ProgramFault::UnknownField { owner, name, known })
            }
        })
    }

    fn group_part(
        &mut self,
        group: &Group<'a>,
        key: Key<'a>,
        owner: impl FnOnce() -> String,
        range: TextRange,
    ) -> Evaluated<Value<'a>> {
        if let Some(binding) = group.get(key) {
            return binding.value.clone().ok_or(Reported);
        }
        if self.is_partial() {
            return Err(Reported);
        }
        let fault = match (key, group.items()) {
            (Key::Index(index), Some(items)) => ProgramFault::UnknownItem {
                list: owner(),
                index,
                count: items.count() as u64,
            },
            _ => {
                let indices = group.items.keys().map(|index| format!("[{index}]"));
                let mut known: Vec<_> = group.fields.keys().map(|&name| name.to_owned()).collect();
                known.sort_unstable();
                known.extend(indices);
                ProgramFault::UnknownField {
                    owner: Code(&owner()).to_string(),
                    name: match key {
                        Key::Field(name) => name.to_owned(),
                        Key::Index(index) => format!("[{index}]"),
                    },
                    known,
                }
            }
        };
        Err(self.report(range, fault))
    }

    fn unary(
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

    fn binary(&mut self, binary: &'a Binary) -> Evaluated<Value<'a>> {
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

    /// The values between the brackets of a call.
    pub(super) fn arguments(&mut self, block: &'a Block<Argument>) -> Evaluated<Vec<Given<'a>>> {
        all(block.items.iter().map(|item| {
            let value = match &item.value {
                Argument::Expression(expression) => self.expression(expression)?,
                Argument::Path(path) => self.path_argument(path, item.range)?,
            };
            Ok((value, item.range))
        }))
    }

    fn call(
        &mut self,
        callee: Value<'a>,
        arguments: &'a Block<Argument>,
        name: impl FnOnce() -> String,
        range: TextRange,
    ) -> Evaluated<Value<'a>> {
        match callee {
            Value::Function(Callable::Library(function)) => {
                if function.result.is_none() {
                    let function = function.name.to_owned();
                    return Err(self.report(range, ProgramFault::NoResult { function }));
                }
                let arguments = self.arguments(arguments)?;
                self.library(function, arguments, range)
            }
            Value::Function(Callable::Program { source, module }) => {
                let arguments = self.arguments(arguments)?;
                self.function(source, module, arguments, range)
            }
            Value::Macro(_) => {
                Err(self.report(range, ProgramFault::UnnamedInstance { name: name() }))
            }
            other => Err(self.not_callable(&other, range)),
        }
    }

    pub(super) fn not_callable(&mut self, value: &Value<'a>, range: TextRange) -> Reported {
        self.wrong_type(range, Role::Called, "a function or a macro", value)
    }

    /// Runs a function of the library. The result of a statement has no use.
    pub(super) fn library(
        &mut self,
        function: &'static LibraryFunction,
        arguments: Vec<Given<'a>>,
        range: TextRange,
    ) -> Evaluated<Value<'a>> {
        let parameters = function.parameters;
        if arguments.len() != parameters.len() {
            let fault = ProgramFault::WrongCount {
                function: function.name.to_owned(),
                expected: parameters.len(),
                parameters: function.parameter_list(),
                found: arguments.len(),
            };
            return Err(self.report(range, fault));
        }
        if self.is_repeated() {
            let lengths = arguments.iter().map(|(value, _)| match value {
                Value::List(list) => list.steps(self.device),
                _ => 0,
            });
            let steps = lengths.sum();
            self.work(steps, range)?;
        }
        let mut values = Vec::with_capacity(arguments.len());
        for ((value, range), parameter) in arguments.into_iter().zip(parameters) {
            if !value.fits(parameter.kinds, self.device) {
                let role = Role::Parameter {
                    function: function.name.to_owned(),
                    name: parameter.name.to_owned(),
                };
                return Err(self.wrong_type(range, role, one(parameter.kinds), &value));
            }
            values.push(value);
        }
        match function.run {
            Run::Compute(run) => {
                let result = run(self.device, &values);
                self.reporting(range, result)
            }
            Run::Prohibit => {
                let value = values.pop().expect("the number of arguments is right");
                self.prohibit(&value, range)?;
                Ok(value)
            }
        }
    }

    /// The scope with `values` for `parameters`, which have the same number.
    fn given(
        &mut self,
        callee: &'a Name,
        file: FileId,
        parameters: impl Iterator<Item = &'a Parameter>,
        values: Vec<Given<'a>>,
        scope: &mut Scope<'a>,
    ) -> Evaluated<()> {
        for (Parameter { name, kind }, (value, range)) in parameters.zip(values) {
            if !value.has_type(&kind.value, self.device) {
                let role = Role::Parameter {
                    function: callee.as_str().to_owned(),
                    name: name.value.as_str().to_owned(),
                };
                let expected = with_article(&kind.value.to_string());
                return Err(self.wrong_type(range, role, expected, &value));
            }
            let binding = Binding {
                value: Some(value),
                origin: Origin {
                    file,
                    range: name.range,
                },
            };
            scope.names.insert(name.value.as_str(), binding);
        }
        Ok(())
    }

    pub(super) fn check_count(
        &mut self,
        callee: &'a Name,
        parameters: &'a Block<Parameter>,
        found: usize,
        range: TextRange,
    ) -> Evaluated<()> {
        let expected = parameters.items.len();
        if found == expected {
            return Ok(());
        }
        let fault = ProgramFault::WrongCount {
            function: callee.as_str().to_owned(),
            expected,
            parameters: parameter_list(parameters.items.iter().map(|item| &item.value)),
            found,
        };
        Err(self.report(range, fault))
    }

    fn function(
        &mut self,
        source: &'a Function,
        module: ModuleId,
        arguments: Vec<Given<'a>>,
        range: TextRange,
    ) -> Evaluated<Value<'a>> {
        let Function {
            name,
            parameters,
            result,
            body,
        } = source;
        self.check_count(&name.value, parameters, arguments.len(), range)?;
        self.work(body.items.len(), range)?;
        let mut scope = Scope::default();
        let parameters = parameters.items.iter().map(|item| &item.value);
        self.given(
            &name.value,
            self.file_of(module),
            parameters,
            arguments,
            &mut scope,
        )?;
        let text: Rc<str> = format!("{}(...)", name.value).into();
        let names = (text, "".into(), None);
        self.open(BodyKind::Function, module, names, scope, range)?;
        let before = self.found.len();
        let flow = self.block(body);
        let value = match flow {
            Flow::Return(Some(value)) if value.has_type(&result.value, self.device) => Ok(value),
            Flow::Return(Some(value)) => {
                let function = name.value.as_str().to_owned();
                let expected = with_article(&result.value.to_string());
                Err(self.wrong_type(result.range, Role::Result { function }, expected, &value))
            }
            Flow::Return(None) => Err(Reported),
            Flow::Next if self.found.len() > before => Err(Reported),
            Flow::Next => {
                let function = name.value.as_str().to_owned();
                Err(self.report(name.range, ProgramFault::NoReturn { function }))
            }
        };
        self.bodies.pop();
        value
    }

    fn with_generics(
        &mut self,
        value: &MacroValue<'a>,
        arguments: &'a NonEmpty<Expression>,
        range: TextRange,
    ) -> Evaluated<Value<'a>> {
        let source = value.source;
        let values = all(arguments.iter().map(|argument| self.expression(argument)))?;
        self.check_generics(value, values.len(), range)?;
        let given = values
            .iter()
            .cloned()
            .zip(arguments.iter().map(|argument| argument.range));
        let file = self.file_of(value.module);
        let generics = source.generics.iter();
        self.given(
            &source.name.value,
            file,
            generics,
            given.collect(),
            &mut Scope::default(),
        )?;
        let depth = depth_of(&values);
        let value = MacroValue {
            source,
            module: value.module,
            generics: values,
            depth,
        };
        self.shallow(Value::Macro(value.into()), range)
    }

    fn check_generics(
        &mut self,
        value: &MacroValue<'a>,
        found: usize,
        range: TextRange,
    ) -> Evaluated<()> {
        let generics = &value.source.generics;
        if found == generics.len() {
            return Ok(());
        }
        let fault = ProgramFault::WrongGenerics {
            function: value.source.name.value.as_str().to_owned(),
            expected: generics.len(),
            parameters: parameter_list(generics.iter()),
            found,
        };
        Err(self.report(range, fault))
    }

    /// The macro that `expression` names.
    pub(super) fn macro_value(
        &mut self,
        expression: &'a Expression,
    ) -> Evaluated<Rc<MacroValue<'a>>> {
        let range = expression.range;
        match self.expression(expression)? {
            Value::Macro(value) => {
                self.check_generics(&value, value.generics.len(), range)?;
                Ok(value)
            }
            other => Err(self.wrong_type(range, Role::Placed, one(&[Kind::Macro]), &other)),
        }
    }

    /// The value for a name, which can be an instance of a macro.
    pub(super) fn assigned(
        &mut self,
        expression: &'a Expression,
        place: &Place<'a>,
    ) -> Evaluated<Value<'a>> {
        let ExpressionKind::Postfix(postfix) = &expression.value else {
            return self.expression(expression);
        };
        let last = postfix.steps.last();
        let Step::Call(arguments) = &last.value else {
            return self.expression(expression);
        };
        let count = postfix.steps.rest.len();
        let callee = self.steps(postfix, count)?;
        let range = expression.range;
        if let Value::Macro(value) = callee {
            let arguments = self.arguments(arguments)?;
            return self.instance(&value, arguments, range, Some(place));
        }
        let value = self.step(callee, (postfix, count), last)?;
        self.settled(value, expression)
    }

    /// Runs the body of a macro, whose cells and nets are below the name of `place`.
    pub(super) fn instance(
        &mut self,
        value: &MacroValue<'a>,
        arguments: Vec<Given<'a>>,
        range: TextRange,
        place: Option<&Place<'a>>,
    ) -> Evaluated<Value<'a>> {
        let source = value.source;
        let callee = &source.name.value;
        self.check_generics(value, value.generics.len(), range)?;
        self.check_count(callee, &source.parameters, arguments.len(), range)?;
        self.work(source.body.items.len(), range)?;
        let file = self.file_of(value.module);
        let mut scope = Scope::default();
        let generics = value.generics.iter().map(|value| (value.clone(), range));
        self.given(
            callee,
            file,
            source.generics.iter(),
            generics.collect(),
            &mut scope,
        )?;
        let parameters = source.parameters.items.iter().map(|item| &item.value);
        self.given(callee, file, parameters, arguments, &mut scope)?;
        let call = format!("{callee}(...)");
        let (text, name, in_loop) = match place {
            Some(Place { full, name, .. }) => {
                let text = format!("{} = {call}", Spelled(full));
                (text, full.clone(), name.in_loop.clone())
            }
            None => (call, "".into(), None),
        };
        let names = (text.into(), name.clone(), in_loop);
        self.open(BodyKind::Macro, value.module, names, scope, range)?;
        self.block(&source.body);
        let body = self.bodies.pop().expect("the call has a body");
        let [_, names] = <[_; 2]>::try_from(body.scopes).expect("every loop has ended");
        let depth = 1 + names.depth();
        let instance = Instance { name, names, depth };
        self.shallow(Value::Instance(instance.into()), range)
    }
}
