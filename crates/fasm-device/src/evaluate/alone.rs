use super::fault::MOST_WORK;
use super::hardware::Parts;
use super::scopes::{Binding, Scope};
use super::values::{MacroValue, Value};
use super::{Body, Evaluator, on_large_stack};
use crate::fault::settled;
use crate::{DesignError, Device, PinDirection, SiteId, WireId};
use fasm::language::{Expression, LoadedProgram, TextRange, Type};
use fasm::{Design, FileId};
use rustc_hash::FxHashMap;
use std::rc::Rc;

/// A macro that is evaluated without the rest of its program, at one Bel after the other.
pub(crate) struct LoneMacro<'a> {
    evaluator: Evaluator<'a>,
    value: Rc<MacroValue<'a>>,
    range: TextRange,
}

/// What a macro makes at one Bel. `ends` has the pins and the wires that its body names, in the
/// order of the text.
pub(crate) struct PlacedMacro {
    pub(crate) design: Design,
    pub(crate) ends: Vec<NamedEnd>,
}

pub(crate) struct NamedEnd {
    pub(crate) name: String,
    /// The name and the number for `NAME[NUMBER]`.
    pub(crate) bit: Option<(String, i64)>,
    pub(crate) wire: WireId,
    /// `None` for a wire.
    pub(crate) pin: Option<PinDirection>,
}

/// Gives `run` the macro that `expression` names in the main file of `program`, such as
/// `column<stage, 4>`.
///
/// Fails with the faults of `program` or of `expression`, and for a macro without exactly one
/// parameter.
pub(crate) fn with_macro<T: Send>(
    program: &LoadedProgram,
    expression: &Expression,
    device: &Device,
    run: impl FnOnce(&mut LoneMacro<'_>) -> T + Send,
) -> Result<T, DesignError> {
    on_large_stack(|| {
        let mut evaluator = Evaluator::new(program, device)?;
        let module = evaluator.module(FileId::MAIN, "".into());
        let body = Body::of_file(module, None, "".into());
        evaluator.bodies.push(body);
        let range = expression.range;
        let value = evaluator.macro_value(expression);
        let value = value.and_then(|value| {
            let source = value.source;
            evaluator.check_count(&source.name.value, &source.parameters, 1, range)?;
            Ok(value)
        });
        settled(std::mem::take(&mut evaluator.found))?;
        evaluator.outer_nets = evaluator.parts.nets.len();
        Ok(run(&mut LoneMacro {
            evaluator,
            value: value.expect("a macro without a value is a fault"),
            range,
        }))
    })
}

impl LoneMacro<'_> {
    /// Whether `bel` has the type of the parameter.
    pub(crate) fn takes(&self, bel: SiteId) -> bool {
        let parameters = &self.value.source.parameters.items;
        match &parameters[0].value.kind.value {
            Type::Bel(Some(kind)) => self.evaluator.device.site_type(bel) == kind.as_str(),
            _ => true,
        }
    }

    pub(crate) fn at(&mut self, bel: SiteId) -> Result<PlacedMacro, DesignError> {
        let Self {
            evaluator,
            value,
            range,
        } = self;
        evaluator.parts = Parts::default();
        evaluator.span_calls.clear();
        evaluator.budget = Some(MOST_WORK);
        let arguments = vec![(Value::Bel(bel), *range)];
        let instance = evaluator.instance(value, arguments, *range, "".into());
        let design = evaluator.design()?;
        let Ok(Value::Instance(instance)) = instance else {
            unreachable!("a call of a macro without a fault gives an instance")
        };
        let mut ends = Vec::new();
        let Scope { names, .. } = &instance.names;
        for (name, binding) in in_text_order(names) {
            add_ends(name.to_owned(), None, binding, evaluator.device, &mut ends);
        }
        Ok(PlacedMacro { design, ends })
    }
}

fn in_text_order<'n, 'a>(
    names: &'n FxHashMap<&'a str, Binding<'a>>,
) -> Vec<(&'a str, &'n Binding<'a>)> {
    let mut names: Vec<_> = names
        .iter()
        .map(|(&name, binding)| (name, binding))
        .collect();
    names.sort_by_key(|(name, binding)| {
        let origin = binding.origin;
        (origin.file, origin.range.start, *name)
    });
    names
}

fn add_ends(
    name: String,
    bit: Option<(String, i64)>,
    binding: &Binding<'_>,
    device: &Device,
    ends: &mut Vec<NamedEnd>,
) {
    let (wire, pin) = match &binding.value {
        Some(Value::Pin(pin)) => (device.pin_wire(*pin), Some(device.pin_direction(*pin))),
        Some(Value::Wire(wire)) => (*wire, None),
        Some(Value::Group(group)) => {
            for (field, binding) in in_text_order(&group.fields) {
                add_ends(format!("{name}.{field}"), None, binding, device, ends);
            }
            for (&index, binding) in &group.items {
                let bit = Some((name.clone(), index));
                add_ends(format!("{name}[{index}]"), bit, binding, device, ends);
            }
            return;
        }
        _ => return,
    };
    ends.push(NamedEnd {
        name,
        bit,
        wire,
        pin,
    });
}
