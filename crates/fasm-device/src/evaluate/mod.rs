//! The evaluation of a program of FASM++ version 2 on a device.
//!
//! [`evaluate`] gives a flat [`Design`], which has an instance for each cell and a net for each
//! driver, and no macros. The other files have the values, the scopes, the expressions, the
//! library, the cells and the nets.

mod alone;
mod expressions;
mod fault;
mod hardware;
mod library;
mod look;
mod nets;
mod offset;
mod scopes;
mod text;
mod values;

pub(crate) use alone::{NamedEnd, PlacedMacro, with_macro};
pub use fault::{Hardware, Meaning, Owner, ProgramFault, Role};
pub use library::{LIBRARY, LibraryFunction, LibraryParameter};
pub use look::{NameMeaning, NameUse, NamedValue, Reachable, Subject, name_at, names_at};
pub use offset::Offset;
pub use text::{FlatProgram, Renamed, flat_program};
pub use values::Kind;

use crate::fault::{Location, Sources, settled};
use crate::{DesignError, Device, Diagnostic, Fault};
use fasm::language::{
    Assign, Assigned, Block, Call, Configure, Expression, ExpressionKind, Feature, For, If, Import,
    Item, LoadedProgram, Name, Parameter, Statement, Step, Target, TargetStep, TextRange,
};
use fasm::{CallId, Design, FileId, Header, Span, ValidationError, Version};
use fault::{MOST_CALLS, MOST_STEPS, MOST_WORK};
use hardware::Parts;
use look::{Look, Moment};
use scopes::{Binding, Key, Origin, Scope};
use std::collections::HashMap;
use std::iter;
use std::path::PathBuf;
use std::rc::Rc;
use std::thread;
use values::{Callable, MacroValue, ModuleId, Value};

/// The stack for the deepest program: 256 calls, each at 256 levels of brackets.
const STACK: usize = 1 << 29;

/// The fault is already in the list of the evaluator.
#[derive(Debug, Clone, Copy)]
struct Reported;

type Evaluated<T> = Result<T, Reported>;

/// The values, or `Reported` if one has a fault. It evaluates every value first, so that each one
/// reports its fault.
fn all<T>(values: impl Iterator<Item = Evaluated<T>>) -> Evaluated<Vec<T>> {
    let values: Vec<_> = values.collect();
    values.into_iter().collect()
}

/// What comes after a statement.
enum Flow<'a> {
    Next,
    /// A `return`, without a value if its expression has a fault.
    Return(Option<Value<'a>>),
}

#[derive(Clone, Copy)]
enum BodyKind {
    File,
    Macro,
    Function,
}

/// The statements that run now: those of a file or of a call.
struct Body<'a> {
    kind: BodyKind,
    module: ModuleId,
    /// `None` for an expression that is not part of a file.
    file: Option<FileId>,
    /// The start of the name of each cell, net and instance.
    base: Rc<str>,
    /// The scope of the parameters and that of the body, then one for each open loop. A file has
    /// only the loops, and its names are in its module.
    scopes: Vec<Scope<'a>>,
    /// The variable of each open loop.
    loops: Vec<&'a Name>,
    frame: Rc<Frame>,
    /// The text of the call and where it is, or `None` for a file.
    call: Option<(Rc<str>, Option<Origin>)>,
    /// The call in `span_calls`, once a span needs it.
    id: Option<CallId>,
}

/// A file or a call in the order of the evaluation, with the ones around it.
#[derive(Default)]
struct Frame {
    /// The number of the call, or 0 for a file.
    number: usize,
    /// The name of the instance with the variable of the loop around it as an index.
    in_loop: Option<String>,
    outer: Option<Rc<Frame>>,
}

impl Frame {
    /// The outermost call that has started after the one with `number`.
    fn first_after(&self, number: usize) -> Option<&Self> {
        let frames = iter::successors(Some(self), |frame| frame.outer.as_deref());
        frames.take_while(|frame| frame.number > number).last()
    }
}

/// Where an assignment puts its value.
struct Place<'a> {
    root: &'a str,
    keys: Vec<Key<'a>>,
    origin: Origin,
    /// The name of the cell, net or instance that the value makes.
    full: Rc<str>,
    name: NamePlace,
}

/// Where a program gives a name.
#[derive(Clone)]
struct NamePlace {
    /// The target with the variable of the loop as an index.
    in_loop: Option<String>,
    frame: Rc<Frame>,
}

impl NamePlace {
    /// The target that is new in each step of a loop, where a part from the call with the number
    /// `other` has the name already.
    fn loop_name(&self, other: usize) -> Option<&str> {
        let call = self.frame.first_after(other);
        call.map_or(&self.in_loop, |call| &call.in_loop).as_deref()
    }
}

struct Evaluator<'a> {
    device: &'a Device,
    program: &'a LoadedProgram,
    /// The names of each file, once for each name that it is imported under.
    modules: Vec<Scope<'a>>,
    /// The file of each module.
    module_files: Vec<FileId>,
    known_modules: HashMap<(FileId, Rc<str>), ModuleId>,
    /// The closest name to each unknown one.
    similar: HashMap<&'a str, Option<String>>,
    bodies: Vec<Body<'a>>,
    files: Vec<PathBuf>,
    /// The calls that spans refer to.
    span_calls: Vec<fasm::Call>,
    found: Vec<Diagnostic>,
    parts: Parts,
    /// The number of nets that are not in `parts`, because only a macro is evaluated.
    outer_nets: usize,
    /// The number of calls so far.
    calls: usize,
    /// The steps that the loops and calls can still take. `None` ends the evaluation.
    budget: Option<u64>,
    /// What a tool wants to know, and `None` when the design is evaluated.
    look: Option<Box<Look<'a>>>,
}

fn joined(base: &str, name: &str) -> Rc<str> {
    match base {
        "" => name.into(),
        _ => format!("{base}.{name}").into(),
    }
}

/// Evaluates `program` on `device`. The result has instances at one site, nets with paths,
/// lines of FASM and what the program prohibits.
///
/// Fails with every fault that the evaluation finds. A path with a gap is not a fault.
pub fn evaluate(program: &LoadedProgram, device: &Device) -> Result<Design, DesignError> {
    on_large_stack(|| {
        let mut evaluator = Evaluator::new(program, device)?;
        evaluator.module(FileId::MAIN, "".into());
        evaluator.design()
    })
}

fn on_large_stack<T: Send>(run: impl FnOnce() -> T + Send) -> T {
    thread::scope(|scope| {
        let thread = thread::Builder::new().stack_size(STACK);
        let running = thread.spawn_scoped(scope, run);
        let running = running.expect("the system can start a thread");
        running
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

impl<'a> Body<'a> {
    fn of_file(module: ModuleId, file: Option<FileId>, base: Rc<str>) -> Self {
        Self {
            kind: BodyKind::File,
            module,
            file,
            base,
            scopes: Vec::new(),
            loops: Vec::new(),
            frame: Rc::default(),
            call: None,
            id: None,
        }
    }
}

impl<'a> Evaluator<'a> {
    fn new(program: &'a LoadedProgram, device: &'a Device) -> Result<Self, DesignError> {
        let paths = (program.files().iter()).map(|file| file.path.clone().unwrap_or_default());
        let evaluator = Self {
            device,
            program,
            modules: Vec::new(),
            module_files: Vec::new(),
            known_modules: HashMap::new(),
            similar: HashMap::new(),
            bodies: Vec::new(),
            files: paths.collect(),
            span_calls: Vec::new(),
            found: Vec::new(),
            parts: Parts::default(),
            outer_nets: 0,
            calls: 0,
            budget: Some(MOST_WORK),
            look: None,
        };
        let wrong = (0..).zip(program.files()).filter(|(_, file)| {
            let part = &*file.program.header.part.value;
            !device.parts().iter().any(|known| known == part)
        });
        let faults = wrong.map(|(id, file)| {
            let part = &file.program.header.part;
            let origin = Origin {
                file: FileId(id),
                range: part.range,
            };
            Diagnostic {
                fault: Fault::WrongPart {
                    design: part.value.to_string(),
                    parts: device.parts().to_vec(),
                },
                location: Some(evaluator.location(origin)),
            }
        });
        settled(faults.collect())?;
        Ok(evaluator)
    }

    fn sources(&self) -> Sources<'_> {
        Sources {
            files: &self.files,
            calls: &self.span_calls,
        }
    }

    fn location(&self, origin: Origin) -> Location {
        (self.sources()).locate(&origin.range.in_file(origin.file))
    }

    fn body(&mut self) -> &mut Body<'a> {
        self.bodies.last_mut().expect("a statement has a body")
    }

    fn origin(&mut self, range: TextRange) -> Option<Origin> {
        self.body().file.map(|file| Origin { file, range })
    }

    /// The span of `range`, with the chain of calls that lead to it.
    fn span(&mut self, range: TextRange) -> Option<Span> {
        let is_ready = |body: &Body<'_>| body.id.is_some() || body.call.is_none();
        let first = self.bodies.iter().rposition(is_ready).unwrap_or(0);
        for index in first..self.bodies.len() {
            let via = index.checked_sub(1).and_then(|outer| self.bodies[outer].id);
            let body = &mut self.bodies[index];
            if let (None, Some((text, origin))) = (body.id, &body.call) {
                let span = origin.map(|Origin { file, range }| Span {
                    via,
                    ..range.in_file(file)
                });
                body.id = Some(CallId::new(self.span_calls.len()));
                self.span_calls.push(fasm::Call {
                    text: text.to_string(),
                    span,
                });
            }
        }
        let body = self.body();
        let (file, via) = (body.file?, body.id);
        Some(Span {
            via,
            ..range.in_file(file)
        })
    }

    fn report(&mut self, range: TextRange, fault: impl Into<Fault>) -> Reported {
        let span = self.span(range);
        self.report_at(span.as_ref(), fault)
    }

    fn report_at(&mut self, span: Option<&Span>, fault: impl Into<Fault>) -> Reported {
        let location = self.sources().place(span);
        self.found.push(Diagnostic {
            fault: fault.into(),
            location,
        });
        Reported
    }

    fn reporting<T>(
        &mut self,
        range: TextRange,
        result: Result<T, impl Into<Fault>>,
    ) -> Evaluated<T> {
        result.map_err(|fault| self.report(range, fault))
    }

    /// Runs `file` once for each `base`, and the files that it imports before it.
    fn module(&mut self, file: FileId, base: Rc<str>) -> ModuleId {
        let key = (file, base.clone());
        if let Some(&known) = self.known_modules.get(&key) {
            return known;
        }
        let loaded = &self.program.files()[file.0 as usize];
        let imports: Vec<_> = (loaded.program.imports.iter().zip(&loaded.imports))
            .map(|(import, &file)| {
                let base = match &import.value.name {
                    Some(name) => joined(&base, name.value.as_str()),
                    None => base.clone(),
                };
                (import, file.map(|file| self.module(file, base)))
            })
            .collect();
        let module = ModuleId(self.modules.len());
        self.known_modules.insert(key, module);
        self.modules.push(Scope::default());
        self.module_files.push(file);
        self.bodies.push(Body::of_file(module, Some(file), base));
        for (import, imported) in imports {
            self.import(import, imported);
        }
        let statements = &loaded.program.statements;
        for Item { value, .. } in statements {
            self.definition(value, module);
        }
        for item in statements {
            if !matches!(item.value, Statement::Macro(_) | Statement::Function(_)) {
                self.statement(item);
            }
            if self.budget.is_none() || file == FileId::MAIN && self.is_answered_by(item.range) {
                self.budget = None;
                break;
            }
        }
        self.bodies.pop();
        module
    }

    fn import(&mut self, import: &'a Item<Import>, imported: Option<ModuleId>) {
        let range = import.range;
        let Some(imported) = imported else {
            let path = import.value.path.value.to_string();
            self.report(range, Fault::UnreadImport { path });
            self.scope().is_partial = true;
            return;
        };
        let origin = Origin {
            file: self.body().file.expect("an import is in a file"),
            range,
        };
        let names: Vec<_> = match &import.value.name {
            Some(name) => {
                let value = Some(Value::Import(imported));
                vec![(name.value.as_str(), Binding { value, origin })]
            }
            None => {
                self.scope().is_partial |= self.modules[imported.0].is_partial;
                let names = self.modules[imported.0].names.iter();
                names.map(|(name, value)| (*name, value.clone())).collect()
            }
        };
        for (name, binding) in names {
            let known = self.scope().names.get(name);
            let is_same = known.is_some_and(|known| match (&known.value, &binding.value) {
                (Some(Value::Import(known)), Some(Value::Import(new))) => known == new,
                _ => known.origin == binding.origin,
            });
            if !is_same && self.check_new(name, range).is_ok() {
                self.scope().names.insert(name, binding);
            }
        }
    }

    /// Defines a macro or a function, which is known above its line too.
    fn definition(&mut self, statement: &'a Statement, module: ModuleId) {
        let (name, value) = match statement {
            Statement::Macro(source) => {
                let parameters = source.parameters.items.iter().map(|item| &item.value);
                self.check_parameters(source.generics.iter().chain(parameters));
                let value = MacroValue {
                    source,
                    module,
                    generics: None,
                    depth: 1,
                };
                (&source.name, Value::Macro(value.into()))
            }
            Statement::Function(source) => {
                self.check_parameters(source.parameters.items.iter().map(|item| &item.value));
                let function = Callable::Program { source, module };
                (&source.name, Value::Function(function))
            }
            _ => return,
        };
        if self.check_new(name.value.as_str(), name.range).is_ok() {
            let binding = Binding {
                value: Some(value),
                origin: self.origin(name.range).expect("a definition is in a file"),
            };
            self.scope().names.insert(name.value.as_str(), binding);
        }
    }

    fn check_parameters(&mut self, parameters: impl Iterator<Item = &'a Parameter>) {
        let mut known: HashMap<&str, TextRange> = HashMap::new();
        for Parameter { name, .. } in parameters {
            let (text, range) = (name.value.as_str(), name.range);
            let fault = match (known.insert(text, range), taken(text, self.device)) {
                (Some(other), _) => {
                    let other = self.origin(other).map(|other| self.location(other));
                    let name = text.to_owned();
                    ProgramFault::NameTwice { name, other }
                }
                (None, Some(owner)) => ProgramFault::TakenName {
                    name: text.to_owned(),
                    owner,
                },
                (None, None) => continue,
            };
            self.report(range, fault);
        }
    }

    /// The scope of the whole body, without its loops.
    fn scope(&mut self) -> &mut Scope<'a> {
        let body = self.bodies.last_mut().expect("a statement has a body");
        match body.kind {
            BodyKind::File => &mut self.modules[body.module.0],
            BodyKind::Macro | BodyKind::Function => &mut body.scopes[1],
        }
    }

    /// The scopes where a name has its value, the inner one first.
    fn visible(&self) -> impl Iterator<Item = &Scope<'a>> {
        let body = self.bodies.last().expect("a statement has a body");
        (body.scopes.iter().rev()).chain([&self.modules[body.module.0]])
    }

    fn lookup(&self, name: &str) -> Option<&Binding<'a>> {
        self.visible().find_map(|scope| scope.names.get(name))
    }

    /// The value of `name` in this body, which a new one cannot have too.
    fn own(&self, name: &str) -> Option<&Binding<'a>> {
        let body = self.bodies.last().expect("a statement has a body");
        let own = match body.kind {
            BodyKind::File => body.scopes.len() + 1,
            BodyKind::Macro | BodyKind::Function => body.scopes.len(),
        };
        (self.visible().take(own)).find_map(|scope| scope.names.get(name))
    }

    fn is_partial(&self) -> bool {
        self.visible().any(|scope| scope.is_partial)
    }

    /// Fails if `name` cannot get a value.
    fn check_new(&mut self, name: &str, range: TextRange) -> Evaluated<()> {
        if let Some(binding) = self.own(name) {
            let other = Some(self.location(binding.origin));
            let name = name.to_owned();
            return Err(self.report(range, ProgramFault::NameTwice { name, other }));
        }
        let Some(owner) = taken(name, self.device) else {
            return Ok(());
        };
        let name = name.to_owned();
        Err(self.report(range, ProgramFault::TakenName { name, owner }))
    }

    /// The place that `target` names, which has no value yet.
    fn place(&mut self, target: &'a Target) -> Evaluated<Place<'a>> {
        let root = target.name.value.as_str();
        let range = match target.steps.last() {
            Some(last) => target.name.range.through(last.range),
            None => target.name.range,
        };
        if target.steps.len() > MOST_STEPS {
            return Err(self.report(range, ProgramFault::LongName));
        }
        let mut keys = Vec::with_capacity(target.steps.len());
        let mut text = root.to_owned();
        let mut spelled = vec![target.name.value.to_string()];
        for step in &target.steps {
            let (key, part) = match &step.value {
                TargetStep::Field(name) => {
                    text.extend([".", name.as_str()]);
                    (Key::Field(name.as_str()), format!(".{name}"))
                }
                TargetStep::Index(index) => {
                    let index = self.int(index, Role::Index)?;
                    text += &format!("[{index}]");
                    (Key::Index(index), format!("[{index}]"))
                }
            };
            keys.push(key);
            spelled.push(part);
        }
        let group = self.scope().names.get(root).filter(|_| !keys.is_empty());
        let conflict = group.map(|group| {
            let conflict = group.conflict(&keys);
            conflict.map(|(binding, count)| (binding.value.is_some(), binding.origin, count))
        });
        match conflict {
            None => self.check_new(root, range)?,
            Some(None) => {}
            Some(Some((false, ..))) => return Err(Reported),
            Some(Some((true, origin, count))) => {
                let other = Some(self.location(origin));
                let name = spelled[..=count].concat();
                return Err(self.report(range, ProgramFault::NameTwice { name, other }));
            }
        }
        let body = self.body();
        let variable = body.loops.last();
        let in_loop = variable.map(|variable| format!("{}[{variable}]", spelled.concat()));
        Ok(Place {
            root,
            keys,
            full: joined(&body.base, &text),
            name: NamePlace {
                in_loop,
                frame: body.frame.clone(),
            },
            origin: self.origin(range).expect("an assignment is in a file"),
        })
    }

    fn bind(&mut self, place: &Place<'a>, value: Option<Value<'a>>) {
        let Place {
            root, keys, origin, ..
        } = place;
        let binding = Binding {
            value,
            origin: *origin,
        };
        let body = self.bodies.last_mut().expect("a statement has a body");
        let scope = match (keys.as_slice(), body.loops.is_empty()) {
            ([], false) => body.scopes.last_mut().expect("a loop has a scope"),
            _ => self.scope(),
        };
        match scope.names.get_mut(root) {
            Some(group) => group.add(keys, binding),
            None => {
                scope.names.insert(root, binding.below(keys));
            }
        }
    }

    fn block(&mut self, block: &'a Block<Statement>) -> Flow<'a> {
        for item in &block.items {
            let flow = self.statement(item);
            if matches!(flow, Flow::Return(_)) {
                return flow;
            }
        }
        Flow::Next
    }

    /// Runs a statement. A fault leaves the others to run.
    fn statement(&mut self, item: &'a Item<Statement>) -> Flow<'a> {
        if self.look.is_none() {
            return self.run(item);
        }
        self.reach(Moment::before(item.range));
        let flow = self.run(item);
        self.reach(Moment::after(item.range));
        flow
    }

    fn run(&mut self, item: &'a Item<Statement>) -> Flow<'a> {
        let range = item.range;
        let _ = match &item.value {
            Statement::Macro(_) => {
                Err(self.report(range, ProgramFault::NestedDefinition { keyword: "macro" }))
            }
            Statement::Function(_) => {
                Err(self.report(range, ProgramFault::NestedDefinition { keyword: "fn" }))
            }
            Statement::For(statement) => return self.each(statement, &mut Self::block),
            Statement::If(statement) => return self.choose(statement, &mut Self::block),
            Statement::Return(value) => return self.return_(value, range),
            Statement::Assign(assign) => self.assign(assign, item),
            Statement::Path(path) => self.net(None, [(path, range)], range).map(drop),
            Statement::Call(call) => self.call_statement(call, range),
            Statement::Configure(configure) => match self.annotated_feature(configure, item) {
                Some(feature) => self.feature(feature, range),
                None => self.configure(configure, None, range).map(drop),
            },
            Statement::Feature(feature) => self.feature(Ok((**feature).clone()), range),
        };
        Flow::Next
    }

    /// Runs the block of `statement` for each item. A fault ends the loop, because the next
    /// items most often have the same one.
    fn each<T>(
        &mut self,
        statement: &'a For<T>,
        run: &mut dyn FnMut(&mut Self, &'a Block<T>) -> Flow<'a>,
    ) -> Flow<'a> {
        let For { name, over, body } = statement;
        let list = self.list(over, Role::Loop);
        let is_new = self.check_new(name.value.as_str(), name.range);
        let (Ok(list), Ok(())) = (list, is_new) else {
            self.scope().is_partial = true;
            return Flow::Next;
        };
        let origin = self.origin(name.range).expect("a loop is in a file");
        let before = self.found.len();
        self.body().loops.push(&name.value);
        let mut flow = Flow::Next;
        for value in list.values(self.device) {
            if self.work(body.items.len(), name.range).is_err() {
                self.scope().is_partial = true;
                break;
            }
            let mut scope = Scope::default();
            let value = Some(value);
            let binding = Binding { value, origin };
            if self.look.is_some() {
                self.note_binding(name.value.as_str(), name.range, &binding);
            }
            scope.names.insert(name.value.as_str(), binding);
            self.body().scopes.push(scope);
            flow = run(self, body);
            self.body().scopes.pop();
            if self.found.len() > before {
                self.scope().is_partial = true;
                break;
            }
            if matches!(flow, Flow::Return(_)) {
                break;
            }
        }
        self.body().loops.pop();
        flow
    }

    fn choose<T>(
        &mut self,
        statement: &'a If<T>,
        run: &mut dyn FnMut(&mut Self, &'a Block<T>) -> Flow<'a>,
    ) -> Flow<'a> {
        for branch in statement.branches.iter() {
            match self.bool(&branch.condition, Role::Condition) {
                Ok(true) => return run(self, &branch.body),
                Ok(false) => {}
                Err(Reported) => {
                    self.scope().is_partial = true;
                    return Flow::Next;
                }
            }
        }
        match &statement.otherwise {
            Some(otherwise) => run(self, otherwise),
            None => Flow::Next,
        }
    }

    fn return_(&mut self, value: &'a Expression, range: TextRange) -> Flow<'a> {
        if !matches!(self.body().kind, BodyKind::Function) {
            self.report(range, ProgramFault::ReturnOutsideFunction);
            return Flow::Next;
        }
        Flow::Return(self.expression(value).ok())
    }

    fn assign(&mut self, assign: &'a Assign, item: &'a Item<Statement>) -> Evaluated<()> {
        let root = &assign.target.name;
        if !assign.target.steps.is_empty() && self.device.tile(root.value.as_str()).is_ok() {
            let feature = item.value.as_feature().ok_or_else(|| {
                let name = root.value.as_str().to_owned();
                self.report(item.range, ProgramFault::NotAFeatureValue { name })
            })?;
            return self.feature(feature, item.range);
        }
        let place = match self.place(&assign.target) {
            Ok(place) => place,
            Err(reported) => {
                self.scope().is_partial = true;
                return Err(reported);
            }
        };
        let range = item.range;
        let value = match &assign.value {
            Assigned::Path(path) => self.net(Some(&place), [(path, range)], range),
            Assigned::Paths(paths) => {
                let paths = paths.items.iter().map(|item| (&item.value, item.range));
                self.net(Some(&place), paths, range)
            }
            Assigned::Expression(expression) => self.assigned(expression, &place),
            Assigned::Configure(configure) => self.configure(configure, Some(&place), range),
        };
        if self.look.is_some() {
            self.note_target(&place, value.as_ref().ok());
        }
        self.bind(&place, value.as_ref().ok().cloned());
        value.map(drop)
    }

    fn call_statement(&mut self, call: &'a Call, range: TextRange) -> Evaluated<()> {
        let callee = self.callee(&call.function)?;
        if let Value::Function(Callable::Library(function)) = callee
            && function.result.is_empty()
        {
            let arguments = self.arguments(&call.arguments)?;
            return self.library(function, arguments, range).map(drop);
        }
        let function = call.function.to_string();
        Err(match callee {
            Value::Macro(_) => self.report(range, ProgramFault::UnnamedInstance { name: function }),
            Value::Function(_) => self.report(range, ProgramFault::UnusedResult { function }),
            other => self.not_callable(&other, call.function.range),
        })
    }

    /// The feature that `item` is if its text is that of a feature with an annotation, as in
    /// `TILE.A { b = "c" }`. If the tile has a Bel `A`, it is a configuration.
    fn annotated_feature(
        &self,
        configure: &'a Configure,
        item: &'a Item<Statement>,
    ) -> Option<Result<Feature, ValidationError>> {
        let ExpressionKind::Postfix(postfix) = &configure.bel.value else {
            return None;
        };
        let ExpressionKind::Name(name) = &postfix.start.value else {
            return None;
        };
        let tile = self.device.tile(name.as_str()).ok()?;
        let is_bel = match (&postfix.steps.first.value, postfix.steps.rest.as_slice()) {
            (Step::Field(name), []) => library::bel_of(self.device, tile, name.as_str()).is_ok(),
            _ => false,
        };
        (!is_bel).then(|| item.value.as_feature()).flatten()
    }

    /// A line of FASM, whose first name must be a tile.
    fn feature(
        &mut self,
        feature: Result<Feature, ValidationError>,
        range: TextRange,
    ) -> Evaluated<()> {
        self.allow_hardware("a FASM feature", range)?;
        let feature = self.reporting(range, feature.map_err(ProgramFault::from))?;
        let name = feature.set_feature.feature();
        let name = name.split_once('.').map_or(name, |(tile, _)| tile);
        if self.device.tile(name).is_err() {
            let name = name.to_owned();
            return Err(self.report(range, ProgramFault::NotAFeature { name }));
        }
        let span = self.span(range);
        self.parts.line(feature, span);
        Ok(())
    }

    /// Counts one turn of a loop or one call with `statements` in its body. Fails when the program
    /// takes too many steps, and reports that once.
    fn work(&mut self, statements: usize, range: TextRange) -> Evaluated<()> {
        let left = self.budget.ok_or(Reported)?;
        self.budget = left.checked_sub(1 + statements as u64);
        match self.budget {
            Some(_) => Ok(()),
            None => Err(self.report(range, ProgramFault::LongRun)),
        }
    }

    /// Whether the statements that run now can run again.
    fn is_repeated(&mut self) -> bool {
        let body = self.body();
        body.call.is_some() || !body.loops.is_empty()
    }

    /// Fails in a `fn`.
    fn allow_hardware(&mut self, statement: &'static str, range: TextRange) -> Evaluated<()> {
        match self.body().kind {
            BodyKind::File | BodyKind::Macro => Ok(()),
            BodyKind::Function => {
                Err(self.report(range, ProgramFault::HardwareInFunction { statement }))
            }
        }
    }

    /// Opens a body for a call, whose first scope has the parameters.
    fn open(
        &mut self,
        kind: BodyKind,
        module: ModuleId,
        (text, base, in_loop): (Rc<str>, Rc<str>, Option<String>),
        parameters: Scope<'a>,
        range: TextRange,
    ) -> Evaluated<()> {
        if self.bodies.len() > MOST_CALLS {
            return Err(self.report(range, ProgramFault::DeepCalls));
        }
        let origin = self.origin(range);
        self.calls += 1;
        let frame = Frame {
            number: self.calls,
            in_loop,
            outer: Some(self.body().frame.clone()),
        };
        self.bodies.push(Body {
            kind,
            module,
            file: Some(self.file_of(module)),
            base,
            scopes: vec![parameters, Scope::default()],
            loops: Vec::new(),
            frame: frame.into(),
            call: Some((text, origin)),
            id: None,
        });
        if self.look.is_some() {
            self.note_parameters();
        }
        Ok(())
    }

    /// The design of the parts so far, or their faults.
    fn design(&mut self) -> Result<Design, DesignError> {
        let items = self.items();
        settled(std::mem::take(&mut self.found))?;
        let header = &self.program.main().header;
        Ok(Design {
            header: Some(Header {
                version: Version::V2,
                name: header.name.value.as_str().to_owned(),
                part: header.part.value.to_string(),
                version_comment: None,
                design_comment: None,
                span: Some(header.name.range.in_file(FileId::MAIN)),
            }),
            items,
            files: self.files.clone(),
            calls: std::mem::take(&mut self.span_calls),
        })
    }
}

/// What `name` stands for in every program, if it does.
fn taken(name: &str, device: &Device) -> Option<Owner> {
    if LibraryFunction::find(name).is_some() {
        return Some(Owner::Library);
    }
    if device.tile(name).is_ok() {
        return Some(Owner::Tile);
    }
    device.site(name).is_ok().then_some(Owner::Bel)
}
