//! What a value of a type holds values of, for rules about what's inside a value: whether it can be
//! compared, be a dict's key, be shown or go to another task. A type can name another and hold none
//! of it. An `Id[Unit]` is a number, and so is a program's own `struct Slot[T]:` whose one field is
//! an `int`: a `Slot[Unit]` can be a key whatever a `Unit` is.

use crate::checker::Checker;
use crate::types::Type;

/// A type's parameters, by name and in order, and what its fields and its cases' fields hold.
pub(crate) struct Parts {
    pub(crate) generics: Vec<String>,
    pub(crate) fields: Vec<Type>,
}

/// The types directly inside `ty` that a value of it holds values of. `parts` gives those of a type
/// by its name, or nothing for one whose arguments all count.
pub(crate) fn held<'t>(ty: &'t Type, parts: &dyn Fn(&str) -> Option<Parts>) -> Vec<&'t Type> {
    match ty {
        Type::Id(_) => Vec::new(),
        Type::Generic(name, args) => {
            let Some(of) = parts(name) else { return args.iter().collect() };
            let kept = |at: usize| {
                of.generics.get(at).is_none_or(|param| {
                    let mut open = vec![(name.clone(), param.clone())];
                    of.fields.iter().any(|field| mentions(field, param, parts, &mut open))
                })
            };
            args.iter().enumerate().filter(|(at, _)| kept(*at)).map(|(_, arg)| arg).collect()
        }
        other => other.children(),
    }
}

/// Whether a value of type `ty` holds one of `param`'s. `open` has each type parameter being looked
/// at: a type that holds itself holds nothing more there.
fn mentions(
    ty: &Type,
    param: &str,
    parts: &dyn Fn(&str) -> Option<Parts>,
    open: &mut Vec<(String, String)>,
) -> bool {
    match ty {
        Type::Param(name) => name == param,
        // One that isn't worked out may hold anything.
        Type::Unknown | Type::Var(_) => true,
        Type::Id(_) => false,
        Type::Generic(name, args) => {
            let Some(of) = parts(name) else {
                return args.iter().any(|arg| mentions(arg, param, parts, open));
            };
            args.iter().enumerate().any(|(at, arg)| {
                if !mentions(arg, param, parts, open) {
                    return false;
                }
                let Some(own) = of.generics.get(at) else { return true };
                let key = (name.clone(), own.clone());
                if open.contains(&key) {
                    return false;
                }
                open.push(key);
                of.fields.iter().any(|field| mentions(field, own, parts, open))
            })
        }
        other => other.children().into_iter().any(|child| mentions(child, param, parts, open)),
    }
}

impl Checker {
    /// The types directly inside `ty` that a value of it holds values of: see [`held`]. The standard
    /// library's own types count as holding all they name, as a `Sender[Unit]` does, whose messages
    /// the runtime keeps.
    pub(crate) fn held_in<'t>(&self, ty: &'t Type) -> Vec<&'t Type> {
        held(ty, &|name| {
            let info = self.program.type_info(name).filter(|info| !info.prelude)?;
            let own = info.def.fields.iter().map(|field| (None, field));
            let in_cases = info
                .def
                .cases
                .iter()
                .flat_map(|case| case.fields.iter().map(|field| (Some(case.name.as_str()), field)));
            let fields = own
                .chain(in_cases)
                .map(|(case, field)| self.field_type_known(name, case, &field.name).unwrap_or(Type::Unknown))
                .collect();
            Some(Parts { generics: self.program.type_params(name), fields })
        })
    }
}
