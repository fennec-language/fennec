//! What a value can do, by one rule (`docs/language.md`, "Plain values and handles"). A plain
//! value is a number, bool, text, bytes, `None`, or a tuple, list, set, dict, struct or enum made
//! only of plain values: it copies, compares, keys, prints, saves and crosses to a task. A handle
//! is a function, a generator, a capability, an open resource, a channel's end or a `shared`
//! value: it's passed, held and used through its methods. A value that holds a handle is one.
//!
//! [`HANDLE_TYPES`] is the one list of the standard library's handle types, by kind. Every rule
//! about a handle asks [`Checker::handle_of`] or [`Checker::holds`], rather than naming types.

use crate::checker::Checker;
use crate::types::Type;

/// What kind of handle a value is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Handle {
    /// A function as a value: a named one, an arrow, or a parameter's.
    Function,
    /// A generator, which makes its items one at a time and is used once.
    Generator,
    /// How a program reaches outside itself: one of the eleven `main` is given.
    Capability,
    /// What the runtime keeps open for this run: a file, a database, a transaction, a network
    /// connection, server or socket, or a pool's borrowed item.
    Resource,
    /// A channel, or one of its ends.
    ChannelEnd,
    /// A `shared` value a program declares, which takes a lock.
    Shared,
}

impl Handle {
    /// How a message names one.
    pub(crate) fn said(self) -> &'static str {
        match self {
            Handle::Function => "a function",
            Handle::Generator => "a generator",
            Handle::Capability => "a capability",
            Handle::Resource => "an open resource",
            Handle::ChannelEnd => "a channel's end",
            Handle::Shared => "a `shared` value",
        }
    }
}

/// The standard library's handle types, each with its kind and how a message names it: the eleven
/// capabilities, the open resources and a channel's ends. A `shared` declaration of the library's, as a `Connection`, is
/// a resource too, found by being one (see [`Checker::handle_of`]).
pub(crate) const HANDLE_TYPES: [(&str, Handle, &str); 18] = [
    ("Stdout", Handle::Capability, "a `Stdout`"),
    ("Stderr", Handle::Capability, "a `Stderr`"),
    ("Stdin", Handle::Capability, "a `Stdin`"),
    ("Args", Handle::Capability, "an `Args`"),
    ("Fs", Handle::Capability, "an `Fs`"),
    ("Clock", Handle::Capability, "a `Clock`"),
    ("Process", Handle::Capability, "a `Process`"),
    ("Entropy", Handle::Capability, "an `Entropy`"),
    ("Net", Handle::Capability, "a `Net`"),
    ("Env", Handle::Capability, "an `Env`"),
    ("Signals", Handle::Capability, "a `Signals`"),
    ("File", Handle::Resource, "a `File`"),
    ("Database", Handle::Resource, "a `Database`"),
    ("Transaction", Handle::Resource, "a `Transaction`"),
    ("Borrowed", Handle::Resource, "a `Borrowed`"),
    ("Channel", Handle::ChannelEnd, "a `Channel`"),
    ("Sender", Handle::ChannelEnd, "a `Sender`"),
    ("Inbox", Handle::ChannelEnd, "an `Inbox`"),
];

/// The kind of the standard library's handle type `name`, if it's one.
pub(crate) fn handle_type(name: &str) -> Option<Handle> {
    HANDLE_TYPES.iter().find(|(type_name, ..)| *type_name == name).map(|(_, kind, _)| *kind)
}

/// Whether `name` is one of the eleven capabilities.
pub(crate) fn is_capability(name: &str) -> bool {
    handle_type(name) == Some(Handle::Capability)
}

/// The eleven capabilities' names, in the table's order, which is how a help lists them.
pub(crate) fn capabilities() -> impl Iterator<Item = &'static str> {
    HANDLE_TYPES.iter().filter(|(_, kind, _)| *kind == Handle::Capability).map(|(name, ..)| *name)
}

/// How a message names the capability `name`, as "an `Fs`", if it's one.
pub(crate) fn capability_named(name: &str) -> Option<&'static str> {
    HANDLE_TYPES
        .iter()
        .find(|(row, kind, _)| *row == name && *kind == Handle::Capability)
        .map(|(.., said)| *said)
}

/// Whether a test can receive the capability `name`: any but standard input and the arguments,
/// which a test isn't started with.
pub(crate) fn test_receives(name: &str) -> bool {
    is_capability(name) && !matches!(name, "Stdin" | "Args")
}

/// Capabilities as a help lists them, each with its usual name: "`stdout: Stdout`, ... and
/// `net: Net`".
pub(crate) fn listed(names: impl Iterator<Item = &'static str>) -> String {
    let each: Vec<String> = names.map(|name| format!("`{}: {name}`", name.to_lowercase())).collect();
    match each.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

impl Checker {
    /// The kind of handle a value of `ty` is itself, if it's one: not what it holds.
    pub(crate) fn handle_of(&self, ty: &Type) -> Option<Handle> {
        match ty {
            Type::Function(_) | Type::Arrow(..) => Some(Handle::Function),
            Type::Iterator(..) => Some(Handle::Generator),
            // The library's own `shared` declarations, as a `Connection`, take no lock: each is a
            // resource the runtime keeps open. A program's take one.
            _ if self.program.is_shared(ty) => {
                Some(if self.library_shared(ty) { Handle::Resource } else { Handle::Shared })
            }
            Type::Named(name) | Type::Generic(name, _) => {
                // `Clock`, `Process`, `Entropy` and `Args` have no declaration in the library to find,
                // so what isn't declared is the library's too, and only a program's own type isn't.
                let kind = handle_type(name)?;
                self.program.type_info(name).is_none_or(|info| info.prelude).then_some(kind)
            }
            _ => None,
        }
    }

    /// Whether `ty` is a `shared` declaration of the standard library's.
    fn library_shared(&self, ty: &Type) -> bool {
        let (Type::Named(name) | Type::Generic(name, _)) = ty else { return false };
        self.program.type_info(name).is_some_and(|info| info.def.shared && info.prelude)
    }

    /// The first handle a value of `ty` is or holds that `wanted` takes, however deep: in a
    /// field, a case's field, an item, a member or a type argument.
    pub(crate) fn handle_where(&mut self, ty: &Type, wanted: &dyn Fn(Handle) -> bool) -> Option<Handle> {
        self.handle_within(ty, wanted, &mut Vec::new())
    }

    /// Whether a value of `ty` is or holds a handle of `kind`.
    pub(crate) fn holds(&mut self, ty: &Type, kind: Handle) -> bool {
        self.handle_where(ty, &|found| found == kind).is_some()
    }

    /// [`Checker::handle_where`], with `seen` holding the types looked inside, each once: a type can
    /// hold itself, and one held in many places has nothing new there.
    fn handle_within(
        &mut self,
        ty: &Type,
        wanted: &dyn Fn(Handle) -> bool,
        seen: &mut Vec<String>,
    ) -> Option<Handle> {
        let ty = self.settled(ty);
        if let Some(kind) = self.handle_of(&ty).filter(|kind| wanted(*kind)) {
            return Some(kind);
        }
        for child in self.held_in(&ty) {
            if let Some(kind) = self.handle_within(&child.clone(), wanted, seen) {
                return Some(kind);
            }
        }
        let (Type::Named(name) | Type::Generic(name, _)) = &ty else { return None };
        if seen.contains(name) || handle_type(name).is_some() {
            return None;
        }
        let def = self.program.type_info(name)?.def.clone();
        seen.push(name.clone());
        let fields = def.fields.iter().map(|field| (None, field));
        let in_cases = def
            .cases
            .iter()
            .flat_map(|case| case.fields.iter().map(|field| (Some(case.name.as_str()), field)));
        let mut found = None;
        for (case, field) in fields.chain(in_cases) {
            let held = self.field_type(name, case, &field.name);
            found = self.handle_within(&held, wanted, seen);
            if found.is_some() {
                break;
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::HANDLE_TYPES;

    /// The table and the library agree: each struct of the library's that holds what the runtime
    /// keeps open, by a field marked `@handle`, is a row, unless it's a `shared` declaration, which
    /// is a resource by being one; and each row is a type the library declares.
    #[test]
    fn the_table_names_each_handle_type_the_library_declares() {
        let mut declared = Vec::new();
        for module in fennec_syntax::prelude_modules().unwrap() {
            for item in &module.items {
                let fennec_syntax::Item::Struct(def) = item else { continue };
                let name = def.name.rsplit('.').next().unwrap_or(&def.name).to_owned();
                if !def.shared && def.fields.iter().any(fennec_syntax::Field::is_handle) {
                    assert!(
                        HANDLE_TYPES.iter().any(|(row, ..)| *row == name),
                        "`{name}` holds an `@handle` field, so it's a row of HANDLE_TYPES"
                    );
                }
                declared.push(name);
            }
        }
        for (row, kind, _) in HANDLE_TYPES {
            // The capabilities the checker provides itself, as `Clock`, aren't declared in the library.
            let provided = kind == super::Handle::Capability && !declared.iter().any(|name| name == row);
            assert!(
                provided || declared.iter().any(|name| name == row),
                "`{row}` is a row, but the library has no such type"
            );
        }
    }
}
