use super::values::Value;
use fasmpp::FileId;
use fasmpp::language::TextRange;
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;
use std::rc::Rc;

/// The part of a text that a name got its value from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Origin {
    pub(super) file: FileId,
    pub(super) range: TextRange,
}

/// The value of a name. It is `None` if the statement that gives it has a fault.
#[derive(Debug, Clone)]
pub(super) struct Binding<'a> {
    pub(super) value: Option<Value<'a>>,
    pub(super) origin: Origin,
}

/// The names of a file, a call or a step of a loop.
#[derive(Debug, Default)]
pub(super) struct Scope<'a> {
    pub(super) names: FxHashMap<&'a str, Binding<'a>>,
    /// Whether a fault left out names.
    pub(super) is_partial: bool,
}

/// The values with a common start of their names, such as `s[0]` and `s[1].d`.
#[derive(Debug, Clone, Default)]
pub(super) struct Group<'a> {
    pub(super) fields: FxHashMap<&'a str, Binding<'a>>,
    pub(super) items: BTreeMap<i64, Binding<'a>>,
}

/// A step from a group to one of its parts.
#[derive(Debug, Clone, Copy)]
pub(super) enum Key<'a> {
    Field(&'a str),
    Index(i64),
}

impl<'a> Group<'a> {
    pub(super) fn get(&self, key: Key<'_>) -> Option<&Binding<'a>> {
        match key {
            Key::Field(name) => self.fields.get(name),
            Key::Index(index) => self.items.get(&index),
        }
    }

    fn add(&mut self, keys: &[Key<'a>], binding: Binding<'a>) {
        let (key, rest) = keys.split_first().expect("a part of a group has a key");
        let part = match key {
            Key::Field(name) => self.fields.get_mut(name),
            Key::Index(index) => self.items.get_mut(index),
        };
        if let Some(part) = part {
            return part.add(rest, binding);
        }
        let part = binding.below(rest);
        match key {
            Key::Field(name) => self.fields.insert(name, part),
            Key::Index(index) => self.items.insert(*index, part),
        };
    }

    /// How many lists and instances are inside each other.
    pub(super) fn depth(&self) -> u32 {
        let parts = self.fields.values().chain(self.items.values());
        parts.map(Binding::depth).max().unwrap_or(0)
    }

    /// The items if they are all that the group has and their numbers have no gap.
    pub(super) fn items(&self) -> Option<impl Iterator<Item = &Binding<'a>>> {
        let ends = self
            .items
            .first_key_value()
            .zip(self.items.last_key_value());
        let is_list = self.fields.is_empty()
            && ends.is_some_and(|((first, _), (last, _))| {
                *first == 0 && usize::try_from(*last).is_ok_and(|last| last + 1 == self.items.len())
            });
        is_list.then(|| self.items.values())
    }
}

impl<'a> Binding<'a> {
    /// The binding inside a new group for each of `keys`.
    pub(super) fn below(self, keys: &[Key<'a>]) -> Self {
        let mut binding = self;
        for key in keys.iter().rev() {
            let mut group = Group::default();
            let origin = binding.origin;
            match key {
                Key::Field(name) => group.fields.insert(name, binding),
                Key::Index(index) => group.items.insert(*index, binding),
            };
            binding = Binding {
                value: Some(Value::Group(Rc::new(group))),
                origin,
            };
        }
        binding
    }

    /// The binding that leaves no place for a new one below `keys`, and the number of the keys
    /// that lead to it.
    pub(super) fn conflict(&self, keys: &[Key<'a>]) -> Option<(&Self, usize)> {
        let mut binding = self;
        for (count, key) in keys.iter().enumerate() {
            let Some(Value::Group(group)) = &binding.value else {
                return Some((binding, count));
            };
            binding = group.get(*key)?;
        }
        Some((binding, keys.len()))
    }

    /// Adds `binding` below `keys`, where nothing is in [`conflict`](Self::conflict) with it.
    pub(super) fn add(&mut self, keys: &[Key<'a>], binding: Binding<'a>) {
        let Some(Value::Group(group)) = &mut self.value else {
            unreachable!("only a group has room for a part")
        };
        Rc::make_mut(group).add(keys, binding);
    }

    fn depth(&self) -> u32 {
        self.value.as_ref().map_or(0, Value::depth)
    }
}

impl<'a> Scope<'a> {
    /// The value of `name`, or every name of the scope. An error without names is for a name
    /// that a fault can have left out.
    pub(super) fn part(&self, name: &str) -> Result<Value<'a>, Option<Vec<String>>> {
        match self.names.get(name) {
            Some(binding) => binding.value.clone().ok_or(None),
            None if self.is_partial => Err(None),
            None => {
                let mut known: Vec<_> = self.names.keys().map(|&name| name.to_owned()).collect();
                known.sort_unstable();
                Err(Some(known))
            }
        }
    }

    pub(super) fn depth(&self) -> u32 {
        self.names.values().map(Binding::depth).max().unwrap_or(0)
    }
}
