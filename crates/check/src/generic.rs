//! Generic functions and types. Each use of something generic fills in its type parameters:
//! a value's own, like `int` in `Deque[int]`, the types written in brackets, as in
//! `largest[int](xs)`, or else types worked out from the arguments. Each type parameter's
//! bounds say what the types filled in have to be able to do, and inside the generic code,
//! all a value of a type parameter can do.
//!
//! Interfaces are fitted by having their methods. `Eq`, `Hashable`, `Ordered` and `Format`
//! are built in and fitted automatically, wherever `==`, hashing, `<` and printing work.

use fennec_syntax::{Diagnostic, FnDef, Generic, Span, TypeExpr};

use crate::function::FnCx;
use crate::infer::Hole;
use crate::messages::SHARED_COMPARED_FIX;
use crate::types::{Type, a};
use crate::{ParamType, Signature};

/// A type filled in for a type parameter, and the bounds it has to fit.
pub(crate) struct Chosen {
    pub(crate) ty: Type,
    pub(crate) bounds: Vec<String>,
}

impl FnCx<'_> {
    /// A function's signature for one use. A method called on `receiver` takes its type's
    /// parameters from it; the others are `explicit` types, in order, or new variables.
    /// Returns the signature, each type filled in, to check against its bounds, and each type
    /// parameter but the ones it inherits with the type it stands for, in order.
    pub(crate) fn instantiate(
        &mut self,
        key: &str,
        signature: &Signature,
        receiver: Option<&Type>,
        explicit: &[Type],
        span: Span,
    ) -> (Signature, Vec<Chosen>, Vec<(String, Type)>) {
        let Some(entry) = self.checker.program.functions.get(key) else {
            return (signature.clone(), Vec::new(), Vec::new());
        };
        let owner = self.checker.program.owner_params(entry);
        let generics = self.checker.program.generics_of(entry);
        let inherited: Vec<String> = entry.inherited.iter().map(|generic| generic.name.clone()).collect();
        let from_receiver = match receiver {
            Some(receiver) if entry.def.takes_self() => receiver.type_args(),
            _ => Vec::new(),
        };
        let mut given = Vec::new();
        let mut chosen = Vec::new();
        let mut explicit = explicit.iter();
        for (at, generic) in generics.iter().enumerate() {
            if inherited.contains(&generic.name) {
                continue;
            }
            let ty = if at < owner.len()
                && let Some(ty) = from_receiver.get(at)
            {
                ty.clone()
            } else {
                let ty = match explicit.next() {
                    Some(ty) => ty.clone(),
                    None => self.checker.fresh(span, Hole::TypeParam(generic.name.clone())),
                };
                let bounds = generic.bounds.iter().map(|bound| bound.name.clone()).collect();
                chosen.push(Chosen { ty: ty.clone(), bounds });
                ty
            };
            given.push((generic.name.clone(), ty));
        }
        let params = signature
            .params
            .iter()
            .map(|param| ParamType { ty: param.ty.substitute(&given), ..param.clone() })
            .collect();
        let returns = signature.returns.substitute(&given);
        (Signature { params, returns, ..signature.clone() }, chosen, given)
    }

    /// Notes what a call to `key` gives the function's own type parameters, which its check's end
    /// has to know: a parameter may say nothing of one, as `list[T] | str` doesn't, given a `str`.
    pub(crate) fn note_given(&mut self, key: &str, given: &[(String, Type)], span: Span) {
        let Some(entry) = self.checker.program.functions.get(key) else { return };
        let own = given.iter().filter(|(name, _)| entry.def.generics.iter().any(|own| own.name == *name));
        let own = own.map(|(_, ty)| ty.clone()).collect();
        self.given_types.insert((span.start, span.end), own);
    }

    /// Checks the types filled in fit their bounds. One not worked out yet is checked when
    /// the function's check ends.
    pub(crate) fn check_bounds(&mut self, chosen: Vec<Chosen>, span: Span) {
        for Chosen { ty, bounds } in chosen {
            let settled = self.checker.settled(&ty);
            if !settled.is_known() {
                self.pending_bounds.push((ty, bounds, span));
                continue;
            }
            for bound in bounds {
                if let Err((why, fix)) = self.fits_bound(&settled, &bound) {
                    let an = if crate::types::starts_with_a_vowel_sound(&bound) { "an" } else { "a" };
                    let message = format!("{} isn't {an} `{bound}`: {why}", show(&settled));
                    self.error(Diagnostic::new(message, span).with_help(fix));
                }
            }
        }
    }

    /// Checks the bounds left until the end of the function's check.
    pub(crate) fn check_pending_bounds(&mut self) {
        let pending = std::mem::take(&mut self.pending_bounds);
        for (ty, bounds, span) in pending {
            if self.checker.settled(&ty).is_known() {
                self.check_bounds(vec![Chosen { ty, bounds }], span);
            }
        }
        self.pending_bounds.clear();
    }

    /// Whether a type fits a bound: a built-in interface, or one the program declares.
    pub(crate) fn fits_bound(&mut self, ty: &Type, bound: &str) -> Result<(), (String, String)> {
        if let Type::Param(name) = ty {
            let bounds = self.bounds_of(name);
            let implied =
                bound == "Eq" && bounds.iter().any(|given| given == "Hashable" || given == "Ordered");
            let has_order = bound == "Ordered" && self.bound_method(name, "<").is_some();
            return if bounds.iter().any(|given| given == bound) || implied || has_order || bound == "Format" {
                Ok(())
            } else {
                Err((
                    format!("`{name}` could be any type"),
                    format!("write `{name}: {bound}` where `{name}` is declared"),
                ))
            };
        }
        // A `shared` value is never compared: `list.index`, `remove(item)` and `count` and a
        // generic's `==` on one would read what it holds outside the lock that makes it true.
        if bound == "Eq" && self.checker.shows_shared(&self.checker.settled(ty)) {
            let what = if self.checker.program.is_shared(ty) {
                "a `shared` value can't be compared".to_owned()
            } else {
                format!("{} holds a `shared` value, which can't be compared", show(ty))
            };
            return Err((what, SHARED_COMPARED_FIX.to_owned()));
        }
        // A handle isn't a plain value, and nor is what holds one (`values.rs`), so neither is
        // compared or hashed, but where a type's own `def ==` decides. A handle alone is said
        // below, as a type that can't be.
        if matches!(bound, "Eq" | "Hashable") {
            let settled = self.checker.settled(ty);
            let own = bound == "Eq"
                && settled
                    .method_owner()
                    .is_some_and(|name| self.checker.program.method(name, "==").is_some());
            if self.checker.handle_of(&settled).is_none()
                && !own
                && let Some(kind) = self.checker.handle_where(&settled, &|_| true)
            {
                let cant = if bound == "Eq" { "compared with `==`" } else { "hashed" };
                return Err((
                    format!("{} holds {}, so it can't be {cant}", show(ty), kind.said()),
                    "compare or key it by what else it holds, one field at a time".to_owned(),
                ));
            }
        }
        // Not being in a dict or set already means missing, so neither holds an optional.
        if bound == "Hashable" && matches!(self.checker.settled(ty), Type::Optional(_) | Type::None) {
            return Err((
                format!("{} can't be a dict's key or a set's item", show(ty)),
                "leave out what's `None` first".to_owned(),
            ));
        }
        let fits = match bound {
            "Eq" => self.checker.handle_of(ty).is_none(),
            "Format" => !matches!(ty, Type::Function(_) | Type::Arrow(..)),
            "Hashable" => self.is_hashable(ty),
            "Ordered" => self.is_ordered(ty),
            _ => return self.fits_interface_or_says_why(ty, bound),
        };
        if fits {
            return Ok(());
        }
        let fix = match bound {
            "Ordered" => self.order_help(ty),
            _ => "use a type made of numbers, text, bytes, bools, lists, tuples and structs of those"
                .to_owned(),
        };
        let cant = match bound {
            "Ordered" => "ordered",
            "Eq" => "compared with `==`",
            _ => "hashed",
        };
        Err((format!("{} can't be {cant}", show(ty)), fix))
    }

    /// How to give an order to what has none. A tuple or a list is ordered by its items, so it's the
    /// item without an order that needs one, and only a declared type can be given one.
    fn order_help(&self, ty: &Type) -> String {
        let part = self.part_without_order(ty);
        let declared = part.type_name().is_some_and(|name| self.checker.program.type_info(name).is_some());
        match (declared, part == ty) {
            (true, true) => format!("define `def <(self, other: ...)` for {}", show(ty)),
            (true, false) => {
                format!("{0} has no order: define `def <(self, other: ...)` for {0}", show(part))
            }
            (false, _) => format!(
                "{} has no order: say what to order by instead, as `key=(item) => item.name` does",
                show(part)
            ),
        }
    }

    /// The part of a tuple or a list that `<` can't compare, or the type itself.
    fn part_without_order<'t>(&self, ty: &'t Type) -> &'t Type {
        match ty {
            Type::Tuple(items) => items
                .iter()
                .find(|item| !self.is_ordered(item))
                .map_or(ty, |item| self.part_without_order(item)),
            Type::List(item) => self.part_without_order(item),
            _ => ty,
        }
    }

    /// Whether values of a type can be put in order with `<`.
    pub(crate) fn is_ordered(&self, ty: &Type) -> bool {
        match ty {
            Type::Int
            | Type::Float
            | Type::Sized(_)
            | Type::Str
            | Type::Bytes
            | Type::Bool
            | Type::Unknown
            | Type::Var(_) => true,
            Type::Tuple(items) => items.iter().all(|item| self.is_ordered(item)),
            Type::List(item) => self.is_ordered(item),
            Type::Param(name) => {
                self.bounds_of(name).iter().any(|bound| bound == "Ordered")
                    || self.bound_method(name, "<").is_some()
            }
            other => other.type_name().is_some_and(|name| self.checker.program.method(name, "<").is_some()),
        }
    }

    /// Whether values of a type can be dict keys and set items: any plain value, so a list, set or
    /// dict of those too, and no function or `Table`, or what holds one.
    fn is_hashable(&self, ty: &Type) -> bool {
        match ty {
            // A handle isn't a plain value (`values.rs`).
            ty if self.checker.handle_of(ty).is_some() => false,
            Type::Table(_) | Type::Function(_) | Type::Arrow(..) => false,
            Type::Param(name) => self.bounds_of(name).iter().any(|bound| bound == "Hashable"),
            other => self.checker.held_in(other).iter().all(|child| self.is_hashable(child)),
        }
    }

    /// Whether a type has every method an interface asks for, or why not and what to do.
    /// Whether a type fits an interface. For saving and loading, what's wrong is further down: what
    /// a type holds, since its methods are generated from what it holds.
    fn fits_interface_or_says_why(&mut self, ty: &Type, interface: &str) -> Result<(), (String, String)> {
        let fits = self.fits_interface(ty, interface);
        // A field whose type was refused is told there, and nothing's written to save it.
        if fits.is_err()
            && matches!(interface, "Serializable" | "Deserializable")
            && self.holds_refused(ty, &mut Vec::new())
        {
            return Ok(());
        }
        if fits.is_err()
            && matches!(interface, "Serializable" | "Deserializable")
            && let Some((place, what, field, owner)) = crate::saving::what_stops_saving(self.checker, ty)
        {
            if what == crate::saving::PRIVATE_WITHOUT_DEFAULT {
                return Err((
                    format!("`{place}` is {what}, so `{owner}` can't be saved"),
                    format!(
                        "give `{field}` a default, which a load gives it, or write `def serialize` and `def deserialize` for `{owner}`"
                    ),
                ));
            }
            return Err((
                format!("`{place}` is {what}, which can't be saved"),
                format!(
                    "`@skip` the field `{field}`, with a default, or write `def serialize` and `def deserialize` for `{owner}`"
                ),
            ));
        }
        fits
    }

    /// Whether a type, or what one of its fields holds, was refused. `seen` holds the declared types
    /// looked into.
    fn holds_refused(&mut self, ty: &Type, seen: &mut Vec<String>) -> bool {
        if ty.has_refused() {
            return true;
        }
        if let Some(name) = ty.type_name()
            && !seen.iter().any(|before| before == name)
            && let Some(info) = self.checker.program.type_info(name)
        {
            seen.push(name.to_owned());
            let def = info.def.clone();
            let own = def.fields.iter().map(|field| (None, field));
            let in_cases = def
                .cases
                .iter()
                .flat_map(|case| case.fields.iter().map(|field| (Some(case.name.as_str()), field)));
            for (case, field) in own.chain(in_cases) {
                let held = self.checker.field_type(name, case, &field.name);
                if self.holds_refused(&held, seen) {
                    return true;
                }
            }
        }
        ty.children().iter().any(|child| self.holds_refused(child, seen))
    }

    /// Why a value of this type can't be saved for what it is or holds, whatever has the methods, and
    /// what to do: an optional of an optional, a tuple holding a union, or a union whose members'
    /// names don't tell them apart.
    fn unsaved(&mut self, ty: &Type) -> Option<(String, String)> {
        if let Type::Optional(inner) = ty
            && matches!(**inner, Type::Optional(_))
        {
            return Some((
                format!(
                    "`{ty}` is an optional of an optional, which can't be saved: `null` can't tell `None` from an optional holding `None`"
                ),
                "save a struct or an enum that says which it is".to_owned(),
            ));
        }
        if matches!(ty, Type::Named(_) | Type::Tuple(_)) {
            return None;
        }
        // One a generic type holds has no union in its `T` where the type is written.
        let unknown = std::cell::Cell::new(false);
        let refused = |held: &Type| {
            unknown.set(unknown.get() || *held == Type::Unknown);
            crate::copies::tuple_with_union(held) || crate::saving::not_told_apart(held).is_some()
        };
        // Types that hold each other are each asked about, and each reaches all the others.
        let mut seen = std::mem::take(&mut self.checker.asked.saved_whole);
        let found = crate::copies::saved_inside(self.checker, ty, &refused, &mut seen);
        if found.is_none() && !unknown.get() {
            self.checker.asked.saved_whole = seen;
        }
        let found = found?;
        let Some((why, help)) = crate::saving::not_told_apart(&found) else {
            return Some((
                format!("it holds `{found}`, a tuple holding a union, which can't be saved yet"),
                "save it in a struct's field instead".to_owned(),
            ));
        };
        let within = if found == *ty { String::new() } else { format!("it holds `{found}`, and ") };
        Some((format!("{within}{why}"), help))
    }

    pub(crate) fn fits_interface(&mut self, ty: &Type, interface: &str) -> Result<(), (String, String)> {
        // One of a tuple's items or a union's types can be a type parameter, which fits by its bounds.
        if matches!(ty, Type::Param(_)) {
            return self.fits_bound(ty, interface);
        }
        if matches!(interface, "Serializable" | "Deserializable") {
            self.checker.saved_types.insert((self.key.clone(), ty.clone()));
            if let Some(why) = self.unsaved(ty) {
                return Err(why);
            }
        }
        // A tuple saves and loads as an array of its items, when each of them does (see
        // `tuple_lowering`).
        if let Type::Tuple(items) = ty
            && matches!(interface, "Serializable" | "Deserializable")
            && !items.is_empty()
        {
            if items.len() == 1 {
                return Err((
                    format!("`{ty}` is a tuple of one item, which can't be saved yet"),
                    "save the item itself".to_owned(),
                ));
            }
            if items.iter().any(crate::saving::holds_union) {
                return Err((
                    format!("`{ty}` holds a union, which a tuple can't save yet"),
                    "save it in a struct's field instead".to_owned(),
                ));
            }
            // An item that's always `None` saves as missing.
            for item in items.iter().filter(|item| **item != Type::None) {
                self.fits_interface(item, interface)
                    .map_err(|(why, fix)| (format!("`{item}` is one of its items, and {why}"), fix))?;
            }
            return Ok(());
        }
        // A union fits an interface every type in it fits: a call through it goes to whichever
        // member it holds.
        if let Type::Union(members) = ty {
            for member in members {
                self.fits_interface(member, interface)
                    .map_err(|(why, fix)| (format!("`{member}` is one of its types, and {why}"), fix))?;
            }
            return Ok(());
        }
        // One of the standard library's types that saves by its fields has its methods written once the
        // program is known to save it (see `saving::library_pairs`).
        if matches!(interface, "Serializable" | "Deserializable")
            && let Some(name) = ty.type_name()
            && self.checker.saves_by_its_fields(name, interface == "Deserializable")
        {
            for arg in ty.type_args() {
                self.fits_interface(&arg, interface)?;
            }
            return Ok(());
        }
        let methods = self.checker.program.interfaces.get(interface).map(|found| found.methods.clone());
        for wanted in methods.unwrap_or_default() {
            // A generic method fits when it does for the same stand-ins in each position, which
            // promise only what the interface's method says of them.
            let stand_ins: Vec<Generic> = wanted
                .generics
                .iter()
                .enumerate()
                .map(|(at, generic)| Generic { name: format!("{}'{at}", wanted.name), ..generic.clone() })
                .collect();
            let in_scope = self.generics.len();
            self.generics.extend(stand_ins.iter().cloned());
            let types: Vec<Type> =
                stand_ins.iter().map(|generic| Type::Param(generic.name.clone())).collect();
            let fits = self.method_fits(ty, &wanted, &types);
            self.generics.truncate(in_scope);
            fits?;
        }
        Ok(())
    }

    /// Whether a type has a method as an interface writes it, with these types for its type
    /// parameters.
    fn method_fits(&mut self, ty: &Type, wanted: &FnDef, types: &[Type]) -> Result<(), (String, String)> {
        let expected = self.interface_method_with(wanted, ty, types, Span::default());
        let wanted_text = signature_text(wanted);
        // Only a type of this kit's own can be given one.
        let info = ty.method_owner().and_then(|owner| self.checker.program.type_info(owner));
        let ours = info.is_some_and(|info| !info.prelude);
        let fix = if ours {
            format!("give {} the method `def {wanted_text}`", show(ty))
        } else {
            format!("pass a type that has it, as one of your own with `def {wanted_text}`")
        };
        let missing = (format!("it has no `{wanted_text}`"), fix.clone());
        let key = ty
            .method_owner()
            .and_then(|owner| self.checker.program.method(owner, &wanted.name).map(|(key, _)| key));
        let actual = if let Some(key) = key {
            self.extension_bounds_fit(ty, &key)?;
            let Some(signature) = self.checker.signature(&key) else { return Ok(()) };
            // A function with no `self` has no value to read its type's parameters from.
            let takes_self = self.checker.program.functions.get(&key).is_some_and(|f| f.def.takes_self());
            let given = if takes_self { types.to_vec() } else { [ty.type_args(), types.to_vec()].concat() };
            let (actual, chosen, _) = self.instantiate(&key, &signature, Some(ty), &given, Span::default());
            for Chosen { ty: chosen, bounds } in chosen {
                let chosen = self.checker.settled(&chosen);
                let asks_more =
                    chosen.is_known() && bounds.iter().any(|bound| self.fits_bound(&chosen, bound).is_err());
                if asks_more {
                    return Err((
                        format!(
                            "it has no `{wanted_text}`. Its `{}` asks more of its type parameters",
                            wanted.name
                        ),
                        fix,
                    ));
                }
            }
            actual
        } else if let Some(actual) = crate::builtins::engine_signature(ty, &wanted.name) {
            actual
        } else if let Some(actual) = self.errors_own_signature(ty, &wanted.name) {
            actual
        } else {
            return Err(missing);
        };
        // A method that changes its value doesn't fit one that says it won't: a plain name could
        // change through the interface. One that doesn't change it fits either.
        let changes = actual.params.first().is_some_and(|param| param.is_mut);
        if wanted.takes_self() && changes && !wanted.params.first().is_some_and(|param| param.is_mut) {
            let help =
                format!("write `ref self` in the interface's `{}`, or don't change `self` here", wanted.name);
            return Err((format!("it has no `{wanted_text}`. Its `{}` changes `self`", wanted.name), help));
        }
        let first = usize::from(wanted.takes_self());
        let takes = actual.params.len() == expected.params.len()
            && actual.params.iter().zip(&expected.params).skip(first).all(|(actual, expected)| {
                actual.is_mut == expected.is_mut && self.checker.fits(&actual.ty, &expected.ty)
            });
        if !takes {
            return Err((
                format!("it has no `{wanted_text}`. Its `{}` takes other arguments", wanted.name),
                fix,
            ));
        }
        if !self.checker.fits(&expected.returns, &actual.returns) {
            let returns = a(&self.checker.settled(&actual.returns));
            return Err((format!("it has no `{wanted_text}`. Its `{}` returns {returns}", wanted.name), fix));
        }
        Ok(())
    }

    /// What the language gives every error, and every `fails A | B`, that reads it and takes
    /// nothing more: `message()`, its words, and `notes()`. An error that writes its own `def
    /// message` has it as a method of its type, found before this (#2343).
    fn errors_own_signature(&self, ty: &Type, method: &str) -> Option<Signature> {
        let returns = match method {
            "message" => Type::Str,
            "notes" => Type::list(Type::Str),
            _ => return None,
        };
        if !matches!(ty, Type::Errors(_)) && !self.checker.is_error_type(ty) {
            return None;
        }
        let this = ParamType { name: "self".to_owned(), ty: ty.clone(), is_mut: false, default: None };
        Some(Signature {
            params: vec![this],
            returns,
            can_fail: false,
            generator: false,
            generics: Vec::new(),
        })
    }

    /// Whether what a type holds fits the bounds the extension giving it `key` asks for, like
    /// `T: Serializable` in `extend list[T: Serializable]:`.
    fn extension_bounds_fit(&mut self, ty: &Type, key: &str) -> Result<(), (String, String)> {
        let Some(entry) = self.checker.program.functions.get(key) else { return Ok(()) };
        let wanted: Vec<Vec<String>> = entry
            .extension
            .iter()
            .map(|generic| generic.bounds.iter().map(|bound| bound.name.clone()).collect())
            .collect();
        for (bounds, arg) in wanted.into_iter().zip(ty.type_args()) {
            let arg = self.checker.settled(&arg);
            for bound in bounds.iter().filter(|_| arg.is_known()) {
                self.fits_bound(&arg, bound)
                    .map_err(|(why, fix)| (format!("it holds {}, and {why}", show(&arg)), fix))?;
            }
        }
        Ok(())
    }

    /// A method's signature for a value of type `receiver`, with its type's parameters
    /// filled in from the value.
    pub(crate) fn method_signature(&mut self, receiver: &Type, key: &str) -> Option<Signature> {
        self.method_signature_with(receiver, key, &[], Span::default())
    }

    /// Like `method_signature`, with the types written in brackets for the method's own type
    /// parameters, as in `src.field[int](0)`.
    pub(crate) fn method_signature_with(
        &mut self,
        receiver: &Type,
        key: &str,
        explicit: &[Type],
        span: Span,
    ) -> Option<Signature> {
        let signature = self.checker.signature(key)?;
        let (signature, chosen, given) = self.instantiate(key, &signature, Some(receiver), explicit, span);
        self.check_bounds(chosen, span);
        // A method with type parameters, its type's or its own, is followed for growth as a
        // generic function is: `Boxed(value=[self.value]).grow(n - 1)` gives `T` a bigger type.
        if !given.is_empty() && span != Span::default() {
            self.note_given(key, &given, span);
            let (names, types) = given.into_iter().unzip();
            let call = crate::generic_copies::Call {
                caller: self.key.clone(),
                callee: key.to_owned(),
                types,
                names,
            };
            self.checker.generic_method_calls.insert((span.start, span.end), call);
        }
        Some(signature)
    }

    /// The interfaces a type parameter in scope has to fit.
    pub(crate) fn bounds_of(&self, name: &str) -> Vec<String> {
        self.generics
            .iter()
            .filter(|generic| generic.name == name)
            .flat_map(|generic| generic.bounds.iter().map(|bound| bound.name.clone()))
            .collect()
    }

    /// The signature an interface gives a method, for a value of type `owner`, which is what
    /// `Self` means in it. A method that doesn't write its return type gives back nothing.
    pub(crate) fn interface_method(&mut self, method: &FnDef, owner: &Type) -> Signature {
        self.interface_method_with(method, owner, &[], Span::default())
    }

    /// Like `interface_method`, with the method's own type parameters given: by the types
    /// written in brackets at a call, in order, and otherwise worked out from the arguments.
    pub(crate) fn interface_method_with(
        &mut self,
        method: &FnDef,
        owner: &Type,
        explicit: &[Type],
        span: Span,
    ) -> Signature {
        let mut own = vec![("Self".to_owned(), owner.clone())];
        let mut chosen = Vec::new();
        for (at, generic) in method.generics.iter().enumerate() {
            let ty = match explicit.get(at) {
                Some(ty) => ty.clone(),
                None => self.checker.fresh(span, Hole::TypeParam(generic.name.clone())),
            };
            let bounds = generic.bounds.iter().map(|bound| bound.name.clone()).collect();
            chosen.push(Chosen { ty: ty.clone(), bounds });
            own.push((generic.name.clone(), ty));
        }
        self.check_bounds(chosen, span);
        let names: Vec<String> = own.iter().map(|(name, _)| name.clone()).collect();
        let resolve = |cx: &mut Self, ty: &TypeExpr| {
            let written = cx.checker.program.resolve_in(ty, &names);
            written.unwrap_or(Type::Unknown).substitute(&own)
        };
        let params = method
            .params
            .iter()
            .map(|param| ParamType {
                name: param.name.clone(),
                ty: match &param.ty {
                    Some(ty) => resolve(self, ty),
                    None if param.is_self => owner.clone(),
                    None => self.checker.program.default_type(param).unwrap_or(Type::Unknown),
                },
                is_mut: param.is_mut,
                default: param.default.clone(),
            })
            .collect();
        let value = method.ret.as_ref().map_or(Type::Unit, |ret| resolve(self, ret));
        // `-> T fails E` gives back a `T`, or fails with an `E`.
        let returns = match &method.fails {
            Some(error) => Type::result(value, resolve(self, error)),
            None => value,
        };
        // An interface's `-> Iterator[T] fails E` is a generator that fails with an `E`, as each
        // type's own method has to be: `Reader.lines` is.
        let returns = crate::checker::failing_items(returns, true);
        let generics = method.generics.iter().map(|generic| generic.name.clone()).collect();
        Signature { params, returns, can_fail: method.fails.is_some(), generator: false, generics }
    }

    /// The method an interface among a type parameter's bounds gives it.
    pub(crate) fn bound_method(&self, name: &str, method: &str) -> Option<(String, FnDef)> {
        self.bounds_of(name).into_iter().find_map(|interface| {
            let found =
                self.checker.program.interfaces.get(&interface)?.methods.iter().find(|m| m.name == method)?;
            Some((interface.clone(), found.clone()))
        })
    }
}

/// A method's signature as an interface writes it: `area(self) -> float`.
fn signature_text(def: &FnDef) -> String {
    let params: Vec<String> = def
        .params
        .iter()
        .map(|param| {
            let prefix = if param.is_mut { "ref " } else { "" };
            match &param.ty {
                Some(ty) => format!("{prefix}{}: {}", param.name, crate::program::written(ty)),
                None => format!("{prefix}{}", param.name),
            }
        })
        .collect();
    let ret = def.ret.as_ref().map(|ret| format!(" -> {}", crate::program::written(ret))).unwrap_or_default();
    let written: Vec<&Generic> = def.generics.iter().filter(|generic| !generic.is_hidden()).collect();
    let generics = if written.is_empty() {
        String::new()
    } else {
        format!("[{}]", written.iter().map(|generic| generic.name.as_str()).collect::<Vec<_>>().join(", "))
    };
    let fails = def
        .fails
        .as_ref()
        .map(|error| format!(" fails {}", crate::program::written(error)))
        .unwrap_or_default();
    format!("{}{generics}({}){ret}{fails}", def.name, params.join(", "))
}

/// A type for a message: `Rock`, or "an int".
pub(crate) fn show(ty: &Type) -> String {
    match ty {
        Type::Named(name) | Type::Param(name) => format!("`{name}`"),
        Type::Generic(..) => format!("`{ty}`"),
        other => a(other),
    }
}
