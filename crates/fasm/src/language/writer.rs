use super::cursor::is_reserved;
use super::tree::{
    Argument, Assign, Assigned, Binary, BinaryOperator, Block, Branch, Call, Comment,
    ConfigStatement, Configure, Entry, EntryBits, Expression, ExpressionKind, Feature, For,
    Function, Header, Hop, If, Import, Item, Level, Macro, Margin, Name, Parameter, Path, Postfix,
    Program, Statement, Step, Target, TargetStep, Type, UnaryOperator,
};
use crate::design::Link;
use crate::design_writer::Quoted;
use crate::model::Annotation;
use crate::parser::is_word;
use std::fmt::{self, Display, Formatter, Write};

/// The most columns of a line with a list. A longer list has one item on each line.
const WIDTH: usize = 100;
const INDENT: &str = "  ";

/// The formatted text of the file. A comment keeps its place and its text.
impl Display for Program {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut writer = Writer::default();
        writer.program(self)?;
        f.write_str(&writer.text)
    }
}

/// The text on one line.
impl Display for Expression {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut writer = Writer {
            limit: Some(usize::MAX),
            ..Writer::default()
        };
        writer.expression(self)?;
        f.write_str(&writer.text)
    }
}

impl Name {
    /// Whether a program writes the name without backticks.
    pub fn is_plain(&self) -> bool {
        let text = self.as_str();
        text.chars().all(is_word)
            && !text.starts_with(|first: char| first.is_ascii_digit())
            && !is_reserved(text)
    }
}

/// The name in backticks if it needs them.
impl Display for Name {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let text = self.as_str();
        match self.is_plain() {
            true => f.write_str(text),
            false => write!(f, "`{text}`"),
        }
    }
}

impl Display for Type {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Int => "Int",
            Self::Bool => "Bool",
            Self::Str => "Str",
            Self::Bits => "Bits",
            Self::Offset => "Offset",
            Self::Loc => "Loc",
            Self::Bel(None) => "Bel",
            Self::Bel(Some(kind)) => return write!(f, "Bel<{kind}>"),
            Self::Wire => "Wire",
            Self::Pip => "Pip",
            Self::Pin => "Pin",
            Self::Net => "Net",
            Self::Macro => "Macro",
            Self::Instance => "Instance",
            Self::List(item) => return write!(f, "List<{item}>"),
        })
    }
}

impl Display for BinaryOperator {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.text().trim())
    }
}

impl BinaryOperator {
    fn text(self) -> &'static str {
        match self {
            Self::Or => " | ",
            Self::Xor => " ^ ",
            Self::And => " & ",
            Self::Equal => " == ",
            Self::NotEqual => " != ",
            Self::Less => " < ",
            Self::LessOrEqual => " <= ",
            Self::Greater => " > ",
            Self::GreaterOrEqual => " >= ",
            Self::Range => "..",
            Self::Add => " + ",
            Self::Subtract => " - ",
            Self::Next => " ~+ ",
            Self::Multiply => " * ",
        }
    }
}

/// `limit` is the last column of a list on one line. A write fails where the text needs more.
#[derive(Default)]
struct Writer {
    text: String,
    indent: usize,
    column: usize,
    limit: Option<usize>,
}

impl Write for Writer {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.column += text.chars().count();
        if self.limit.is_some_and(|limit| self.column > limit) {
            return Err(fmt::Error);
        }
        self.text.push_str(text);
        Ok(())
    }
}

impl Writer {
    fn end_line(&mut self, comment: Option<&Comment>) -> fmt::Result {
        if let Some(comment) = comment {
            write!(self, " #{}", comment.value)?;
        }
        self.text.push('\n');
        self.column = 0;
        Ok(())
    }

    fn start_line(&mut self) -> fmt::Result {
        (0..self.indent).try_for_each(|_| self.write_str(INDENT))
    }

    fn margin(&mut self, lines: &[Margin]) -> fmt::Result {
        for line in lines {
            if let Margin::Comment(comment) = line {
                self.start_line()?;
                write!(self, "#{}", comment.value)?;
            }
            self.end_line(None)?;
        }
        Ok(())
    }

    /// Each item on a line of its own, with `end` after it.
    fn items<T>(
        &mut self,
        items: &[Item<T>],
        end: &str,
        write: fn(&mut Self, &T) -> fmt::Result,
    ) -> fmt::Result {
        for item in items {
            self.margin(item.notes.lines())?;
            self.start_line()?;
            write(self, &item.value)?;
            self.write_str(end)?;
            self.end_line(item.notes.comment())?;
        }
        Ok(())
    }

    fn lines<T>(
        &mut self,
        [open, close]: [&str; 2],
        block: &Block<T>,
        end: &str,
        write: fn(&mut Self, &T) -> fmt::Result,
    ) -> fmt::Result {
        self.write_str(open)?;
        self.end_line(block.notes.comment())?;
        self.indent += 1;
        self.items(&block.items, end, write)?;
        self.margin(block.notes.lines())?;
        self.indent -= 1;
        self.start_line()?;
        self.write_str(close)
    }

    fn braces<T>(
        &mut self,
        block: &Block<T>,
        write: fn(&mut Self, &T) -> fmt::Result,
    ) -> fmt::Result {
        match block.items.is_empty() && block.notes.is_empty() {
            true => self.write_str("{}"),
            false => self.lines(["{", "}"], block, "", write),
        }
    }

    /// On one line if it fits and has no comment and no blank line.
    fn list<T>(
        &mut self,
        [open, close]: [&str; 2],
        block: &Block<T>,
        write: fn(&mut Self, &T) -> fmt::Result,
    ) -> fmt::Result {
        if self.limit.is_some() {
            return self.one_line([open, close], block, write);
        }
        let start = (self.text.len(), self.column);
        self.limit = Some(WIDTH);
        let fits = self.one_line([open, close], block, write).is_ok();
        self.limit = None;
        if fits {
            return Ok(());
        }
        self.text.truncate(start.0);
        self.column = start.1;
        self.lines([open, close], block, ",", write)
    }

    fn one_line<T>(
        &mut self,
        [open, close]: [&str; 2],
        block: &Block<T>,
        write: fn(&mut Self, &T) -> fmt::Result,
    ) -> fmt::Result {
        if !block.notes.is_empty() || block.items.iter().any(|item| !item.notes.is_empty()) {
            return Err(fmt::Error);
        }
        self.write_str(open)?;
        self.separated(block.items.iter().map(|item| &item.value), write)?;
        self.write_str(close)
    }

    fn separated<'t, T: 't>(
        &mut self,
        items: impl Iterator<Item = &'t T>,
        write: fn(&mut Self, &T) -> fmt::Result,
    ) -> fmt::Result {
        for (index, item) in items.enumerate() {
            if index > 0 {
                self.write_str(", ")?;
            }
            write(self, item)?;
        }
        Ok(())
    }

    fn program(&mut self, program: &Program) -> fmt::Result {
        let Program {
            file: _,
            header,
            imports,
            statements,
            end,
        } = program;
        self.header(header)?;
        if !(imports.is_empty() && statements.is_empty() && end.is_empty()) {
            self.end_line(None)?;
        }
        self.items(imports, "", Self::import)?;
        self.items(statements, "", Self::statement)?;
        self.margin(end)
    }

    fn header(&mut self, header: &Header) -> fmt::Result {
        self.write_str("fasmpp 2")?;
        self.end_line(header.version_comment.as_ref())?;
        self.margin(header.notes.lines())?;
        let (name, part) = (&header.name.value, Quoted(&header.part.value));
        write!(self, "design {name} for {part}")?;
        self.end_line(header.notes.comment())
    }

    fn import(&mut self, import: &Import) -> fmt::Result {
        write!(self, "import {}", Quoted(&import.path.value))?;
        match &import.name {
            Some(name) => write!(self, " as {}", name.value),
            None => Ok(()),
        }
    }

    fn statement(&mut self, statement: &Statement) -> fmt::Result {
        match statement {
            Statement::Macro(statement) => self.macro_(statement),
            Statement::Function(statement) => self.function(statement),
            Statement::For(statement) => self.for_(statement, Self::statement),
            Statement::If(statement) => self.if_(statement, Self::statement),
            Statement::Return(value) => {
                self.write_str("return ")?;
                self.expression(value)
            }
            Statement::Assign(assign) => self.assign(assign),
            Statement::Path(path) => self.path(path),
            Statement::Call(Call {
                function,
                arguments,
            }) => {
                self.operand(function, Level::Unary)?;
                self.list(["(", ")"], arguments, Self::argument)
            }
            Statement::Configure(configure) => self.configure(configure),
            Statement::Feature(feature) => self.feature(feature),
        }
    }

    fn macro_(&mut self, statement: &Macro) -> fmt::Result {
        write!(self, "macro {}", statement.name.value)?;
        if !statement.generics.is_empty() {
            self.write_str("<")?;
            self.separated(statement.generics.iter(), Self::parameter)?;
            self.write_str(">")?;
        }
        self.list(["(", ")"], &statement.parameters, Self::parameter)?;
        self.write_str(" ")?;
        self.braces(&statement.body, Self::statement)
    }

    fn function(&mut self, statement: &Function) -> fmt::Result {
        write!(self, "fn {}", statement.name.value)?;
        self.list(["(", ")"], &statement.parameters, Self::parameter)?;
        write!(self, " -> {} ", statement.result.value)?;
        self.braces(&statement.body, Self::statement)
    }

    fn parameter(&mut self, parameter: &Parameter) -> fmt::Result {
        write!(self, "{}: {}", parameter.name.value, parameter.kind.value)
    }

    fn for_<T>(
        &mut self,
        statement: &For<T>,
        write: fn(&mut Self, &T) -> fmt::Result,
    ) -> fmt::Result {
        write!(self, "for {} in ", statement.name.value)?;
        self.expression(&statement.over)?;
        self.write_str(" ")?;
        self.braces(&statement.body, write)
    }

    fn if_<T>(
        &mut self,
        statement: &If<T>,
        write: fn(&mut Self, &T) -> fmt::Result,
    ) -> fmt::Result {
        let mut keyword = "if ";
        for Branch { condition, body } in statement.branches.iter() {
            self.write_str(keyword)?;
            self.expression(condition)?;
            self.write_str(" ")?;
            self.braces(body, write)?;
            keyword = " else if ";
        }
        if let Some(otherwise) = &statement.otherwise {
            self.write_str(" else ")?;
            self.braces(otherwise, write)?;
        }
        Ok(())
    }

    fn assign(&mut self, Assign { target, value }: &Assign) -> fmt::Result {
        self.target(target)?;
        self.write_str(" = ")?;
        match value {
            Assigned::Path(path) => self.path(path),
            Assigned::Paths(paths) => self.list(["[", "]"], paths, Self::path),
            Assigned::Expression(expression) => self.expression(expression),
            Assigned::Configure(configure) => self.configure(configure),
        }
    }

    fn target(&mut self, target: &Target) -> fmt::Result {
        write!(self, "{}", target.name.value)?;
        for step in &target.steps {
            match &step.value {
                TargetStep::Field(name) => write!(self, ".{name}")?,
                TargetStep::Index(index) => self.index(index)?,
            }
        }
        Ok(())
    }

    fn index(&mut self, index: &Expression) -> fmt::Result {
        self.write_str("[")?;
        self.expression(index)?;
        self.write_str("]")
    }

    fn path(&mut self, path: &Path) -> fmt::Result {
        self.expression(&path.start)?;
        for Hop { link, to } in path.hops.iter() {
            self.write_str(match link {
                Link::Path => " -> ",
                Link::Gap => " ~> ",
            })?;
            self.expression(to)?;
        }
        Ok(())
    }

    fn argument(&mut self, argument: &Argument) -> fmt::Result {
        match argument {
            Argument::Expression(expression) => self.expression(expression),
            Argument::Path(path) => self.path(path),
        }
    }

    fn configure(&mut self, configure: &Configure) -> fmt::Result {
        let Configure {
            bel,
            entries,
            is_line,
        } = configure;
        self.expression(bel)?;
        self.write_str(" ")?;
        if *is_line {
            self.write_str("{ ")?;
            self.separated(
                entries.items.iter().map(|item| &item.value),
                Self::config_statement,
            )?;
            return self.write_str(" }");
        }
        self.braces(entries, Self::config_statement)
    }

    fn config_statement(&mut self, statement: &ConfigStatement) -> fmt::Result {
        match statement {
            ConfigStatement::Entry(entry) => self.entry(entry),
            ConfigStatement::For(statement) => self.for_(statement, Self::config_statement),
            ConfigStatement::If(statement) => self.if_(statement, Self::config_statement),
        }
    }

    fn entry(&mut self, entry: &Entry) -> fmt::Result {
        write!(self, "{}", entry.name.first.value)?;
        for name in &entry.name.rest {
            write!(self, ".{}", name.value)?;
        }
        match &entry.bits {
            Some(EntryBits::Index(index)) => self.index(index)?,
            Some(EntryBits::Range(address)) => write!(self, "{address}")?,
            None => {}
        }
        if let Some(value) = &entry.value {
            self.write_str(" = ")?;
            self.expression(value)?;
        }
        self.annotations(&entry.annotations)
    }

    fn feature(&mut self, feature: &Feature) -> fmt::Result {
        let set_feature = &feature.set_feature;
        for (index, name) in set_feature.feature().split('.').enumerate() {
            let dot = if index > 0 { "." } else { "" };
            match is_reserved(name) {
                true => write!(self, "{dot}`{name}`")?,
                false => write!(self, "{dot}{name}")?,
            }
        }
        if let Some(address) = set_feature.address() {
            write!(self, "{address}")?;
        }
        if let Some(value) = set_feature.value() {
            write!(self, " = {}", value.sized(set_feature.width()))?;
        }
        self.annotations(&feature.annotations)
    }

    fn annotations(&mut self, annotations: &[Annotation]) -> fmt::Result {
        let Some((first, rest)) = annotations.split_first() else {
            return Ok(());
        };
        write!(self, " {{ {first}")?;
        for annotation in rest {
            write!(self, ", {annotation}")?;
        }
        self.write_str(" }")
    }

    fn expression(&mut self, expression: &Expression) -> fmt::Result {
        self.operand(expression, Level::Loosest)
    }

    /// An item between `<` and `>`, where a comparison with one of them needs `( )`.
    fn generic(&mut self, expression: &Expression) -> fmt::Result {
        self.within(expression, Level::Loosest, false)
    }

    /// `expression` in `( )` unless it binds tighter than `outer`.
    fn operand(&mut self, expression: &Expression, outer: Level) -> fmt::Result {
        self.within(expression, outer, true)
    }

    fn within(
        &mut self,
        expression: &Expression,
        outer: Level,
        angles_compare: bool,
    ) -> fmt::Result {
        let is_closed = |binary: &Binary| !angles_compare && binary.rest().first.0.has_angle();
        let needs_brackets =
            matches!(&expression.value, ExpressionKind::Binary(binary) if is_closed(binary));
        let level = match &expression.value {
            ExpressionKind::Binary(binary) => binary.level(),
            ExpressionKind::Unary(..) => Level::Unary,
            ExpressionKind::Int(int) if int.is_negative() => Level::Unary,
            _ => Level::Postfix,
        };
        if level <= outer || needs_brackets {
            self.write_str("(")?;
            self.expression(expression)?;
            return self.write_str(")");
        }
        match &expression.value {
            ExpressionKind::Name(name) => write!(self, "{name}"),
            ExpressionKind::Int(int) => write!(self, "{int}"),
            ExpressionKind::Value(number) => {
                write!(self, "{}", number.value().literal(number.width()))
            }
            ExpressionKind::Str(text) => write!(self, "{}", Quoted(text)),
            ExpressionKind::Bool(bool) => write!(self, "{bool}"),
            ExpressionKind::List(items) => self.list(["[", "]"], items, Self::expression),
            ExpressionKind::Offset(offset) => {
                let [columns, rows] = &**offset;
                self.write_str("(")?;
                self.expression(columns)?;
                self.write_str(", ")?;
                self.expression(rows)?;
                self.write_str(")")
            }
            ExpressionKind::Postfix(postfix) => self.postfix(postfix),
            ExpressionKind::Unary(operator, operand) => {
                self.write_str(match operator {
                    UnaryOperator::Not => "~",
                    UnaryOperator::Negate => "-",
                })?;
                self.operand(operand, Level::Unary)
            }
            ExpressionKind::Binary(binary) => self.binary(binary, angles_compare),
        }
    }

    fn binary(&mut self, binary: &Binary, angles_compare: bool) -> fmt::Result {
        let level = binary.level();
        self.within(binary.first(), level, angles_compare)?;
        for (operator, operand) in binary.rest().iter() {
            self.write_str(operator.text())?;
            self.within(operand, level, angles_compare)?;
        }
        Ok(())
    }

    fn postfix(&mut self, Postfix { start, steps }: &Postfix) -> fmt::Result {
        self.operand(start, Level::Unary)?;
        steps.iter().try_for_each(|step| match &step.value {
            Step::Field(name) => write!(self, ".{name}"),
            Step::Wire(name) => write!(self, "/{name}"),
            Step::Index(index) => self.index(index),
            Step::Generics(arguments) => {
                self.write_str("<")?;
                self.separated(arguments.iter(), Self::generic)?;
                self.write_str(">")
            }
            Step::Call(arguments) => self.list(["(", ")"], arguments, Self::argument),
        })
    }
}
