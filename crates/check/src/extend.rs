//! `extend Name:`, which adds methods to one of the program's own types from anywhere in
//! the kit. An extension's methods are the type's, exactly like the ones in its declaration.
//! A generic type's extension names its parameters, `extend Box[T]:`, and a bound on one,
//! `extend list[T: Eq]:`, makes its methods exist only where the type's arguments fit.

use std::collections::BTreeMap;

use fennec_syntax::{Diagnostic, Extension, FnDef, Generic, Item};

use crate::program::{FnEntry, Program, unknown_type};
use crate::types::Type;

impl Program {
    /// Adds an extension's methods to its type, once every type is known. The standard
    /// library's own code may extend its own types, built-in ones included.
    pub(crate) fn add_extension<'m>(
        &mut self,
        extension: &'m Extension,
        prelude: bool,
        hold: &impl crate::program::Holds<'m>,
    ) {
        let name = &extension.name;
        let problem = match self.type_info(name) {
            // What `saving::library_pairs` writes for one is the library's too, by its spans.
            Some(info) if info.prelude && !prelude && !extension.span.in_prelude() => {
                Some(not_own(name, "is from the standard library", extension))
            }
            Some(_) => None,
            None if crate::program::is_built_in_type(name) && !prelude => {
                Some(not_own(name, "is built in", extension))
            }
            None if Type::built_in(name).is_some() || built_in_params(name).is_some() => None,
            None if self.is_interface(name) => Some(
                Diagnostic::new(format!("`{name}` is an interface, so it can't be extended"), extension.span)
                    .with_help(format!("declare its methods in `interface {name}:`")),
            ),
            None => Some(unknown_type(name, extension.span)),
        };
        if let Some(problem) = problem {
            self.problems.push(problem);
            return;
        }
        // With its parameters written wrong, a user type's extension still adds its methods,
        // with the declaration's parameters, so their calls aren't reported too.
        if let Some(problem) = self.wrong_params(extension) {
            self.problems.push(problem);
            if self.type_info(name).is_some() {
                for method in &extension.methods {
                    self.add_method(name, method, prelude, &[], hold);
                }
            }
            return;
        }
        for bound in extension.generics.iter().flat_map(|generic| &generic.bounds) {
            if !self.is_interface(&bound.name) {
                self.problems.push(
                    Diagnostic::new(format!("`{}` isn't an interface", bound.name), bound.span).with_help(
                        "a type parameter can be bound to an interface, like `T: Ordered` or `T: Shape`",
                    ),
                );
            }
        }
        for method in &extension.methods {
            // A protocol method takes what the protocol passes, as one in the type's body does.
            let error = self.types.get(name).is_some_and(|info| info.kind == crate::program::TypeKind::Error);
            if !prelude && let Some(problem) = self.protocol_problem((name, error), method) {
                self.problems.push(problem);
                continue;
            }
            self.add_method(name, method, prelude, &extension.generics, hold);
        }
    }

    /// An extension that doesn't name its type's parameters as the type declares them.
    fn wrong_params(&self, extension: &Extension) -> Option<Diagnostic> {
        let name = &extension.name;
        let written: Vec<&str> = extension.generics.iter().map(|generic| generic.name.as_str()).collect();
        let declared: Vec<String> = match built_in_params(name) {
            Some(params) if written.len() == params.len() => return None,
            Some(params) => params.iter().map(|param| (*param).to_owned()).collect(),
            None => self.type_params(name),
        };
        if written == declared {
            return None;
        }
        let diagnostic = if declared.is_empty() {
            Diagnostic::new(
                format!("`{name}` isn't generic, so its extension takes no type parameters"),
                extension.span,
            )
            .with_help(format!("write `extend {name}:`"))
        } else {
            Diagnostic::new(
                format!("`{name}` is generic, so its extension names its type parameters"),
                extension.span,
            )
            .with_help(format!("write `extend {name}[{}]:`", declared.join(", ")))
        };
        Some(diagnostic)
    }

    /// Adds one method to a type, unless the type already has a method of that name.
    /// `extension` is its extension's type parameters, if it comes from one of a generic type.
    pub(crate) fn add_method<'m>(
        &mut self,
        type_name: &str,
        method: &'m FnDef,
        prelude: bool,
        extension: &[Generic],
        hold: &impl crate::program::Holds<'m>,
    ) {
        let plain = format!("{type_name}.{}", method.name);
        let first = self.functions.get(&plain).map(|existing| existing.def.clone());
        let key = method_key(type_name, method, first.as_deref());
        if let Some(existing) = self.functions.get(&key) {
            // A std module's function has a key a program's type and method can spell: its own
            // can't take it, or std's code would call the program's.
            if !prelude && existing.prelude && existing.owner.is_none() {
                let message = format!(
                    "`{key}` is the standard library's own name, so a type called `{type_name}` can't have a method called `{}`",
                    method.name
                );
                let help = format!(
                    "call the type something else: `std.{type_name}`'s functions are named `{type_name}.` too"
                );
                self.problems.push(Diagnostic::new(message, method.span).with_help(help));
                return;
            }
            let problem = match operator_right(method) {
                Some(right) => Diagnostic::new(
                    format!("`{type_name}` already has a `{}` taking {right} on its right", method.name),
                    method.span,
                )
                .with_help("an operator is defined once for each type on its right: take another type, or remove one"),
                None => Diagnostic::new(
                    format!("`{type_name}` already has a method called `{}`", method.name),
                    method.span,
                )
                .with_help("rename one of them"),
            }
            .also_at(existing.def.span);
            self.problems.push(problem);
            return;
        }
        let field = self.types.get(type_name).and_then(|info| {
            info.def.fields.iter().find(|field| field.name == method.name).map(|field| field.span)
        });
        if let Some(field) = field {
            let message = format!("`{type_name}` has a field called `{}`, so no method can be", method.name);
            self.problems.push(
                Diagnostic::new(message, method.span)
                    .with_help(format!("rename one of them, so `.{}()` means one thing", method.name))
                    .also_at(field),
            );
        }
        let owner = Some(type_name.to_owned());
        let entry = FnEntry {
            def: hold.function(method),
            owner,
            prelude,
            inherited: Vec::new(),
            extension: extension.to_vec(),
            nested: false,
        };
        self.functions.insert(key, entry);
    }
}

/// What starts the end of the key of an operator defined again for another type on its right.
pub(crate) const OTHER_RIGHT: &str = "@";

/// The key a method of `owner` is known by, `first` being the method of its name it has already,
/// if any. An operator may be defined again for another type on its right, as in `Mat4 * Mat4`
/// and `Mat4 * Vec4`: the first has the operator's own key, and each other one's ends with the
/// type it takes, `Mat4.*@Vec4`.
pub(crate) fn method_key(owner: &str, method: &FnDef, first: Option<&FnDef>) -> String {
    let key = format!("{owner}.{}", method.name);
    match (first, operator_right(method)) {
        (Some(first), Some(other)) if operator_right(first).is_some_and(|right| right != other) => {
            format!("{key}{OTHER_RIGHT}{other}")
        }
        _ => key,
    }
}

/// Every function and method in `items`, by the key the checker gives it, in the order they're
/// written. A type's own methods count as before those of its extensions, wherever each is written,
/// since the checker takes an extension once every type is known: an operator of an `extend` above
/// its type, or in a file that comes first, is still the one defined again.
#[must_use]
pub fn keyed_functions(items: &[Item]) -> Vec<(String, &FnDef)> {
    fn written(item: &Item) -> (&str, &[FnDef], bool) {
        match item {
            Item::Function(def) => ("", std::slice::from_ref(def), false),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => (&def.name, &def.methods, false),
            Item::Extend(extension) => (&extension.name, &extension.methods, true),
            _ => ("", &[], false),
        }
    }
    // Only an operator's key depends on what came before it.
    let mut first: BTreeMap<(&str, &str), &FnDef> = BTreeMap::new();
    for extending in [false, true] {
        for (owner, methods, _) in items.iter().map(written).filter(|(_, _, extends)| *extends == extending) {
            for method in methods.iter().filter(|method| operator_right(method).is_some()) {
                first.entry((owner, method.name.as_str())).or_insert(method);
            }
        }
    }
    items
        .iter()
        .map(written)
        .flat_map(|(owner, methods, _)| methods.iter().map(move |method| (owner, method)))
        .map(|(owner, method)| match owner {
            "" => (method.name.clone(), method),
            _ => (method_key(owner, method, first.get(&(owner, method.name.as_str())).copied()), method),
        })
        .collect()
}

/// The type an operator method takes on its right, as written, if it's an operator.
fn operator_right(method: &FnDef) -> Option<String> {
    let operator = method.name.chars().next().is_some_and(|first| !first.is_alphanumeric() && first != '_')
        && !method.name.starts_with('[');
    let right = method.params.get(1)?.ty.as_ref()?;
    operator.then(|| crate::program::written(right))
}

/// An extension of a type that isn't one of the program's own.
fn not_own(name: &str, why: &str, extension: &Extension) -> Diagnostic {
    Diagnostic::new(format!("`{name}` {why}, so it can't be extended"), extension.span).with_help(format!(
        "an extension adds methods to one of this kit's own types; write a function that takes a `{name}` instead"
    ))
}

/// The type parameters of a generic built-in type the standard library extends, as its
/// help suggests naming them.
fn built_in_params(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "list" | "set" | "Optional" | "Id" | "Table" => Some(&["T"]),
        "dict" => Some(&["K", "V"]),
        _ => None,
    }
}
