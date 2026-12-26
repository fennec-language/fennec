//! Which values hold numbers of a size of their own. A value here is an `i64` or an `f64` whatever
//! its type, so a `u8` past 255 wouldn't fail, a `u64` past the largest `int` would show as a
//! negative one, and an `f32` would keep digits it hasn't got. Such numbers are only moved about,
//! compared and have their bits worked on here: a constant that does more with them is worked out
//! when the program starts, as native code does it.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use fennec_check::{Num, Type};
use fennec_syntax::{BinOp, UnaryOp};

use super::{Ran, not_here};
use crate::{Function, InstKind, Operand, Program};

/// What a type holds, at any depth.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Holds {
    /// A number of a size of its own.
    sized: bool,
    /// An `f32`, two of which can be equal where what holds them here isn't.
    single: bool,
}

impl Holds {
    fn with(self, other: Holds) -> Holds {
        Holds { sized: self.sized || other.sized, single: self.single || other.single }
    }
}

/// What each function's locals hold, or nothing for one with no number of a size of its own,
/// found the first time it's called.
#[derive(Default)]
pub(super) struct Sizes<'p> {
    /// The types of each struct's, error's and enum's fields, by its name.
    fields: HashMap<&'p str, Vec<&'p Type>>,
    /// By the function's address, as a constant and a function may share a name.
    locals: HashMap<*const Function, Rc<Vec<Holds>>>,
}

impl<'p> Sizes<'p> {
    pub(super) fn new(program: &'p Program) -> Self {
        let mut fields: HashMap<&str, Vec<&Type>> = HashMap::new();
        for def in program.structs.iter().chain(&program.errors) {
            fields.entry(&def.name).or_default().extend(def.fields.iter().map(|(_, ty)| ty));
        }
        for def in &program.enums {
            let all = def.cases.iter().flat_map(|case| &case.fields).map(|(_, ty)| ty);
            fields.entry(&def.name).or_default().extend(all);
        }
        Sizes { fields, locals: HashMap::new() }
    }

    pub(super) fn of(&mut self, function: &'p Function) -> Rc<Vec<Holds>> {
        if let Some(found) = self.locals.get(&std::ptr::from_ref(function)) {
            return Rc::clone(found);
        }
        let each = function.locals.iter().map(|local| self.held(&local.ty, &mut HashSet::new()));
        let mut found: Vec<Holds> = each.collect();
        if !found.iter().any(|holds| holds.sized) {
            found.clear();
        }
        let found = Rc::new(found);
        self.locals.insert(std::ptr::from_ref(function), Rc::clone(&found));
        found
    }

    fn held(&self, ty: &Type, seen: &mut HashSet<String>) -> Holds {
        let mut holds = Holds::default();
        let _ = ty.replaced(&mut |part| {
            match part {
                Type::Sized(size) => {
                    holds = holds.with(Holds { sized: true, single: *size == Num::F32 });
                }
                Type::Named(_) | Type::Generic(..) => {
                    let name = part.to_string();
                    if let Some(fields) = self.fields.get(name.as_str())
                        && seen.insert(name)
                    {
                        for field in fields {
                            holds = holds.with(self.held(field, seen));
                        }
                    }
                }
                _ => {}
            }
            None
        });
        holds
    }
}

/// What `operand` holds, by what the locals do.
fn holds(locals: &[Holds], operand: &Operand) -> Holds {
    match operand {
        Operand::Local(local) => locals.get(local.0).copied().unwrap_or_default(),
        _ => Holds::default(),
    }
}

fn all<'a>(locals: &[Holds], operands: impl IntoIterator<Item = &'a Operand>) -> Holds {
    operands.into_iter().fold(Holds::default(), |so_far, operand| so_far.with(holds(locals, operand)))
}

/// The builtins that only move, count or pick by place what they're given.
fn only_moves(name: &str) -> bool {
    name.rsplit('.').next() == Some("len")
        || matches!(
            name,
            "copy"
                | "Ok"
                | "Err"
                | "len"
                | "list"
                | "reversed"
                | "enumerate"
                | "zip"
                | "dict.get"
                | "dict.keys"
                | "keys"
                | "dict.values"
                | "values"
                | "dict.items"
                | "items"
                | "list.append"
                | "list.extend"
                | "list.insert"
                | "list.pop"
                | "list.reverse"
                | "dict.update"
        )
}

/// The builtins that also tell equal items apart from others.
fn only_compares(name: &str) -> bool {
    matches!(name, "set" | "set.add" | "set.update" | "set.contains" | "dict.contains" | "list.contains")
}

/// Stops at an instruction that does more with a number of a size of its own than is done here.
pub(super) fn done_here(function: &Function, locals: &[Holds], inst: &InstKind) -> Ran<()> {
    if locals.is_empty() {
        return Ok(());
    }
    let (given, allowed) = match inst {
        InstKind::Unary { op, value, .. } => (holds(locals, value), *op == UnaryOp::BitNot),
        InstKind::Binary { op, lhs, rhs, .. } => {
            let given = all(locals, [lhs, rhs]);
            let allowed = match op {
                BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Is | BinOp::IsNot => true,
                BinOp::Eq | BinOp::NotEq | BinOp::In | BinOp::NotIn => !given.single,
                BinOp::Add => matches!(type_of(function, lhs), Some(Type::List(_))),
                _ => false,
            };
            (given, allowed)
        }
        InstKind::Format { parts, .. } => {
            let values = parts.iter().filter_map(|part| match part {
                crate::FormatPart::Value { value, .. } => Some(value),
                crate::FormatPart::Text(_) => None,
            });
            (all(locals, values), false)
        }
        InstKind::MakeSet { items, .. } => {
            let given = all(locals, items);
            (given, !given.single)
        }
        InstKind::Builtin { name, args, .. } => {
            let given = all(locals, args);
            (given, only_moves(name) || only_compares(name) && !given.single)
        }
        _ => return Ok(()),
    };
    if given.sized && !allowed { not_here("arithmetic on a number of a size of its own") } else { Ok(()) }
}

/// Whether `operand` is or holds a number of a size of its own, which only native code shows as it is.
pub(super) fn sized(locals: &[Holds], operand: &Operand) -> bool {
    holds(locals, operand).sized
}

/// The type of an operand that's a local.
pub(super) fn type_of<'f>(function: &'f Function, operand: &Operand) -> Option<&'f Type> {
    let Operand::Local(local) = operand else { return None };
    function.locals.get(local.0).map(|local| &local.ty)
}

/// `~n` for an integer of the size `ty` says: a `u8`'s has 8 bits, and is never below 0.
pub(super) fn flipped(n: i64, ty: Option<&Type>) -> i64 {
    match ty {
        Some(Type::Sized(Num::U8)) => !n & i64::from(u8::MAX),
        Some(Type::Sized(Num::U16)) => !n & i64::from(u16::MAX),
        Some(Type::Sized(Num::U32)) => !n & i64::from(u32::MAX),
        _ => !n,
    }
}
