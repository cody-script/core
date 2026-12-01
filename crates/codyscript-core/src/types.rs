//! Types: what a program says its values are. A program declares them by
//! name in `types` — objects, lists and maps of other types, written in the
//! shapes of the data they describe — and checks values against them with
//! `is` and `problems`; a host checks values against them with
//! [`CompiledProgram::problems`](crate::CompiledProgram::problems).
//!
//! Checking walks the value with an explicit stack, as running does: a value
//! however deep (a host's, or one a program built in a loop) can't overflow
//! it.

use std::collections::HashSet;
use std::sync::Arc;

use crate::error::Issue;
use crate::expression::kind;
use crate::value::Value;

/// Problems `problems` reports, at most: past them, it stops looking. (`is`
/// stops at the first.)
pub(crate) const MAX_PROBLEMS: usize = 100;

/// The types every program has, by name.
pub(crate) const BUILT_IN: &[(&str, Type)] = &[
    ("any", Type::Any),
    ("null", Type::Null),
    ("boolean", Type::Boolean),
    ("number", Type::Number),
    ("integer", Type::Integer),
    ("string", Type::String),
    ("list", Type::List),
    ("object", Type::Object),
];

/// A type, as a program writes it: a name, `T?`, or an `obj`, `list` or
/// `map` of other types.
#[derive(Clone, Debug)]
pub(crate) enum Type {
    /// Any value at all, `null` included.
    Any,
    Null,
    Boolean,
    Number,
    /// A whole number (`2`, or `2.0`).
    Integer,
    String,
    /// Any list.
    List,
    /// Any object.
    Object,
    /// A type the program declares, by its index in [`TypeDef`]s.
    Named(usize),
    /// `T?`: a `T` or `null` — and, as an object's field, one it may leave out.
    Optional(Box<Type>),
    /// `{ "obj": { <field>: <type>, … } }`: an object with these fields, and
    /// no others.
    Obj(Box<Obj>),
    /// `{ "list": <type> }`: a list whose every item is one.
    ListOf(Box<Type>),
    /// `{ "map": <type> }`: an object whose every field's value is one.
    MapOf(Box<Type>),
}

/// An `obj` type's fields, in the order written — problems follow it — and
/// by name, so that checking an object's keys takes a lookup each, however
/// many fields there are.
#[derive(Clone, Debug)]
pub(crate) struct Obj {
    pub fields: Vec<(Arc<str>, Type)>,
    names: HashSet<Arc<str>>,
}

impl Obj {
    pub(crate) fn new(fields: Vec<(Arc<str>, Type)>) -> Self {
        let names = fields.iter().map(|(name, _)| Arc::clone(name)).collect();
        Obj { fields, names }
    }
}

/// A type the program declares (`types`), by name.
#[derive(Clone, Debug)]
pub(crate) struct TypeDef {
    pub name: String,
    pub ty: Type,
    /// Where its chain of names (`"A": "B"`, `"B": "C?"`, …) ends — the
    /// type that holds something — and whether a `?` is on the way: worked
    /// out once, by [`link`], so a check never walks a chain.
    pub end: usize,
    pub optional: bool,
}

/// `ty` without its `?`, and whether it had one.
fn unwrap_optional(ty: &Type) -> (&Type, bool) {
    match ty {
        Type::Optional(inner) => (inner, true),
        other => (other, false),
    }
}

/// What `ty` is under its names and `?`s, and whether a `?` makes it
/// optional: `null` will do, and — as an object's field — nothing at all.
/// (`any` and `null` take `null` too, but only a `?` lets a field be left
/// out.)
fn resolve<'t>(defs: &'t [TypeDef], ty: &'t Type) -> (&'t Type, bool) {
    let (ty, optional) = unwrap_optional(ty);
    match ty {
        Type::Named(i) => {
            let def = &defs[*i];
            let (end, _) = unwrap_optional(&defs[def.end].ty);
            (end, optional || def.optional)
        }
        other => (other, optional),
    }
}

/// Follows each declared type's chain of names (`"A": "B"`, `"B": "C?"`)
/// to where it ends, recording that in each ([`TypeDef::end`]) — once, so
/// any number of types costs as many steps. Returns those that are only
/// themselves, whose chain comes back to them, in the order declared; when
/// there are any, nothing is recorded.
pub(crate) fn link(defs: &mut [TypeDef]) -> Vec<usize> {
    let next = |ty: &Type| match unwrap_optional(ty).0 {
        Type::Named(i) => Some(*i),
        _ => None,
    };
    // Each type is walked onto once: a walk stops at a type an earlier one
    // walked, or back on itself — a loop.
    let (new, walking, walked) = (0u8, 1u8, 2u8);
    let mut state = vec![new; defs.len()];
    let mut only_itself = vec![false; defs.len()];
    for start in 0..defs.len() {
        let mut path = Vec::new();
        let mut at = Some(start);
        while let Some(i) = at {
            at = None;
            if state[i] == new {
                state[i] = walking;
                path.push(i);
                at = next(&defs[i].ty);
            } else if state[i] == walking {
                let from = path.iter().position(|&p| p == i).unwrap_or(0);
                for &p in &path[from..] {
                    only_itself[p] = true;
                }
            }
        }
        for p in path {
            state[p] = walked;
        }
    }
    let looped: Vec<usize> = (0..defs.len()).filter(|&i| only_itself[i]).collect();
    if !looped.is_empty() {
        return looped;
    }
    let mut ends: Vec<Option<(usize, bool)>> = vec![None; defs.len()];
    for start in 0..defs.len() {
        let mut path = Vec::new();
        let mut at = start;
        let (end, mut optional) = loop {
            if let Some(known) = ends[at] {
                break known;
            }
            path.push(at);
            match next(&defs[at].ty) {
                Some(i) => at = i,
                None => break (at, false),
            }
        };
        for &p in path.iter().rev() {
            optional |= unwrap_optional(&defs[p].ty).1;
            ends[p] = Some((end, optional));
        }
    }
    for (def, linked) in defs.iter_mut().zip(ends) {
        (def.end, def.optional) = linked.unwrap_or((0, false));
    }
    Vec::new()
}

/// What a value of `ty` is, for messages: `a string`, `Todo`, `a list or null`.
fn describe(defs: &[TypeDef], ty: &Type) -> String {
    match ty {
        Type::Any => "anything".into(),
        Type::Null => "null".into(),
        Type::Boolean => "a boolean".into(),
        Type::Number => "a number".into(),
        Type::Integer => "an integer".into(),
        Type::String => "a string".into(),
        Type::List | Type::ListOf(_) => "a list".into(),
        Type::Object | Type::Obj(_) | Type::MapOf(_) => "an object".into(),
        Type::Named(i) => defs[*i].name.clone(),
        Type::Optional(inner) => format!("{} or null", describe(defs, inner)),
    }
}

/// Where a value is, inside the one checked: a JSON Pointer, kept as a chain
/// of steps and only written out for a problem.
enum Step<'v> {
    Root,
    Field(usize, &'v str),
    Item(usize, usize),
}

fn pointer(steps: &[Step<'_>], mut at: usize) -> String {
    let mut parts = Vec::new();
    loop {
        match steps[at] {
            Step::Root => break,
            Step::Field(parent, key) => {
                parts.push(key.replace('~', "~0").replace('/', "~1"));
                at = parent;
            }
            Step::Item(parent, i) => {
                parts.push(i.to_string());
                at = parent;
            }
        }
    }
    parts.iter().rev().map(|part| format!("/{part}")).collect()
}

/// What's wrong with `value` as a `ty` — nothing, if it is one — in the
/// order found (each field in the order its type lists them): the first
/// `limit`, after which it stops looking (`is` needs only one). `step` is
/// called once for each value looked at, and may stop the check (a run's
/// step limit); nothing else it does grows with the value.
pub(crate) fn problems<E>(
    defs: &[TypeDef],
    value: &Value,
    ty: &Type,
    limit: usize,
    mut step: impl FnMut() -> Result<(), E>,
) -> Result<Vec<Issue>, E> {
    let mut found = Vec::new();
    let mut steps = vec![Step::Root];
    let mut pending = vec![(value, ty, 0)];
    while let Some((value, written, at)) = pending.pop() {
        step()?;
        let (ty, optional) = resolve(defs, written);
        if optional && value.is_null() {
            continue;
        }
        let fits = match (ty, value) {
            (Type::Any, _)
            | (Type::Null, Value::Null)
            | (Type::Boolean, Value::Bool(_))
            | (Type::Number, Value::Number(_))
            | (Type::String, Value::String(_))
            | (Type::List, Value::Array(_))
            | (Type::Object, Value::Object(_)) => true,
            (Type::Integer, Value::Number(n)) => {
                let n = n.as_f64();
                n.is_finite() && n.fract() == 0.0
            }
            (Type::ListOf(item), Value::Array(items)) => {
                for (i, value) in items.iter().enumerate().rev() {
                    steps.push(Step::Item(at, i));
                    pending.push((value, item, steps.len() - 1));
                }
                true
            }
            (Type::MapOf(of), Value::Object(map)) => {
                let fields: Vec<_> = map.iter().collect();
                for (key, value) in fields.into_iter().rev() {
                    steps.push(Step::Field(at, key));
                    pending.push((value, of, steps.len() - 1));
                }
                true
            }
            (Type::Obj(obj), Value::Object(map)) => {
                // Fields it has that the type hasn't, then those it lacks,
                // then what's in each it has, in the type's order (the first
                // pushed last, so checked first) — up to the limit: an
                // object's keys are the type's (each a value looked at, so a
                // step) or unknown, so this looks at no more of them than
                // that.
                for (key, _) in map {
                    if found.len() == limit {
                        break;
                    }
                    if !obj.names.contains(key) {
                        steps.push(Step::Field(at, key));
                        found.push(Issue {
                            path: pointer(&steps, steps.len() - 1),
                            message: format!("Unknown field \"{key}\""),
                        });
                    }
                }
                for (name, field) in &obj.fields {
                    if found.len() == limit {
                        break;
                    }
                    // An optional field may be left out.
                    if !map.contains_key(name) && !resolve(defs, field).1 {
                        found.push(Issue {
                            path: pointer(&steps, at),
                            message: format!("Missing field \"{name}\""),
                        });
                    }
                }
                if found.len() < limit {
                    for (name, field) in obj.fields.iter().rev() {
                        if let Some(value) = map.get(name) {
                            steps.push(Step::Field(at, name));
                            pending.push((value, field, steps.len() - 1));
                        }
                    }
                }
                true
            }
            _ => false,
        };
        if !fits {
            found.push(Issue {
                path: pointer(&steps, at),
                message: format!("Expected {}, got {}", describe(defs, written), kind(value)),
            });
        }
        if found.len() >= limit {
            break;
        }
    }
    Ok(found)
}

/// A problem as a value, for `problems`: `{ "path": …, "message": … }`.
pub(crate) fn as_value(issue: Issue) -> Value {
    let mut map = crate::value::Map::new();
    map.insert("path", Value::String(issue.path));
    map.insert("message", Value::String(issue.message));
    Value::Object(map)
}
