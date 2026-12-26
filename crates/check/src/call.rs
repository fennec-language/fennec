//! Calls: functions, methods, named constructors and operators, and building structs,
//! errors and enum cases. Arguments are matched to parameters or fields, positionally and by
//! name, and `mut` has to be written exactly where a parameter changes.

use fennec_syntax::{Arg, CompKind, Diagnostic, Expr, ExprKind, Field, Generic, Span, UnaryOp};

use crate::ParamType;
use crate::builtins;
use crate::expr::Member;
use crate::function::{FnCx, Origin};
use crate::generic::Chosen;
use crate::infer::Hole;
use crate::messages::no_method;
use crate::program::TypeKind;
use crate::stmt::path;
use crate::types::{Type, a, a_named};

/// A method call: `object.method(args)`.
#[derive(Clone, Copy)]
struct MethodCall<'a> {
    object: &'a Expr,
    method: &'a str,
    /// The types written in brackets for the method's own type parameters.
    types: &'a [Type],
    args: &'a [Arg],
    span: Span,
}

/// What's being built: a type, or one case of an enum, with the types filled in for the
/// type's parameters.
struct Target<'a> {
    name: &'a str,
    case: Option<&'a str>,
    given: Vec<(String, Type)>,
}

const MUT_ARG: &str = "only a name, or a field or item of one, can be passed with `ref`";

impl FnCx<'_> {
    /// Whether this is one of the functions on built-in types, `str.from_code(n)` and
    /// `bytes.fromhex(text)`.
    fn is_built_in_function(&self, object: &Expr, name: &str) -> bool {
        matches!(&object.kind, ExprKind::Name(owner) if self.lookup(owner).is_none()
            && matches!((owner.as_str(), name), ("str", "from_code") | ("bytes", "fromhex")))
    }

    fn built_in_function(&mut self, name: &str, args: &[Arg], span: Span) -> Type {
        if name == "from_code" { self.char_from_code(args, span) } else { self.bytes_from_hex(args, span) }
    }

    /// What's called with types given and isn't a type or a function of this module's: `json.loads[T]`,
    /// a module's generic function like `pack.loads[T]`, checked as the function's own name with
    /// them, or a method with types for its own type parameters, like `src.field[int]()`.
    fn called_with_types(
        &mut self,
        (object, index): (&Expr, &Expr),
        callee_span: Span,
        args: &[Arg],
        span: Span,
    ) -> Option<Type> {
        if let Some(builtin) = self.loads(object) {
            return Some(self.typed_loads(&builtin, index, args, span));
        }
        let ExprKind::Attr { object: owner, name, .. } = &object.kind else {
            return self.typed_method_call(object, index, args, span);
        };
        let Some(Member::Name(member)) = self.module_member(owner, name, object.span) else {
            // `choir.singers[0]("La")`: brackets after a field take an item out of what it holds.
            let held = self.peek_type(owner);
            if self.has_field(&held, name) {
                return None;
            }
            return self.typed_method_call(object, index, args, span);
        };
        let named = Expr { kind: ExprKind::Name(member), span: object.span };
        let given = Expr {
            kind: ExprKind::Index { object: Box::new(named), index: Box::new(index.clone()) },
            span: callee_span,
        };
        Some(self.call(&given, args, span))
    }

    /// A generator right inside what uses it is worked out here, in order, as a loop would be.
    fn note_generator_worked_out_here(&mut self, callee: &Expr, args: &[Arg]) {
        if let (ExprKind::Name(name), Some(first)) = (&callee.kind, args.first())
            && matches!(name.as_str(), "sum" | "min" | "max" | "sorted" | "list" | "set" | "any" | "all")
            && matches!(first.value.kind, ExprKind::Comprehension { kind: CompKind::Generator, .. })
        {
            self.worked_out_here.insert((first.value.span.start, first.value.span.end));
        }
    }

    pub(crate) fn call(&mut self, callee: &Expr, args: &[Arg], span: Span) -> Type {
        self.closure_locks_again(callee);
        self.note_generator_worked_out_here(callee, args);
        if let Some(values) = template_values(callee, args) {
            self.template_values.insert((values.span.start, values.span.end));
        }
        self.no_password_in_imported_url(callee, args);
        if let Some(rest) = self.loads_with_type(callee, args) {
            self.ignore_args(rest);
            return Type::Unknown;
        }
        match &callee.kind {
            ExprKind::Attr { object, name, .. } if self.is_built_in_function(object, name) => {
                return self.built_in_function(name, args, span);
            }
            ExprKind::Attr { object, name, optional } => {
                return match self.module_member(object, name, callee.span) {
                    Some(Member::Name(member)) => {
                        self.no_password_in_written_url(&member, args);
                        self.call(&Expr { kind: ExprKind::Name(member), span: callee.span }, args, span)
                    }
                    Some(Member::Missing) => {
                        self.ignore_args(args);
                        Type::Unknown
                    }
                    None => self.method_call(object, name, (*optional, callee.span), (&[], args), span),
                };
            }
            ExprKind::Variant(name) => return self.dotted_case(name, callee.span, args, span),
            ExprKind::Index { object, index } => {
                if let Some(made) = self.made_collection(callee, (object, index), args, span) {
                    return made;
                }
                if let Some(type_name) = self.as_type_name(object) {
                    if self.checker.program.type_info(type_name).is_some() {
                        let types = self.types_in(index);
                        return self.construct_with(type_name, (args, &types), span);
                    }
                    return self.construct_builtin(type_name, Some(index), args, span);
                }
                if let ExprKind::Name(name) = &object.kind
                    && let Some(returns) = self.call_named_with_types((name, object.span), index, args, span)
                {
                    return returns;
                }
                if let Some(returns) = self.called_with_types((object, index), callee.span, args, span) {
                    return returns;
                }
            }
            ExprKind::Name(name) if self.lookup(name).is_none() => {
                if let Some(returns) = self.call_by_name(name, callee, args, span) {
                    return returns;
                }
            }
            _ => {}
        }
        // A function value called right here is followed by the call (see `note_value_call`).
        let outer = self.direct_read;
        self.direct_read = Some((callee.span.start, callee.span.end));
        let said = self.checker.diagnostics.len();
        let callee_ty = self.expr(callee);
        self.direct_read = outer;
        self.no_such_function(callee, said);
        let gives = match callee_ty {
            Type::Function(key) => {
                let name = crate::messages::own_name(&key).to_owned();
                self.call_function(&key, &name, args, span)
            }
            Type::Arrow(params, returns) => self.call_value(callee, (params, *returns), args, span),
            // One still to be worked out is reported where it comes from.
            Type::Unknown | Type::Var(_) => {
                self.ignore_args(args);
                Type::Unknown
            }
            other => self.not_a_function(&other, callee, args),
        };
        // A nested function can put what it reads into a place it's given with `ref`.
        for arg in args.iter().filter(|arg| arg.is_mut) {
            self.lent_put(&arg.value, &[callee]);
        }
        gives
    }

    /// A call through a function value, as `work()` with `work: () -> nothing`.
    fn call_value(
        &mut self,
        callee: &Expr,
        (params, returns): (Vec<Type>, Type),
        args: &[Arg],
        span: Span,
    ) -> Type {
        self.note_value_call(callee, span);
        // A type like `(int, int) -> int` has no names in it.
        if let Some((name, arg)) = args.iter().find_map(|arg| Some((arg.name.as_ref()?, arg))) {
            let message = format!("a function held as a value has no names for its arguments, as `{name}=`");
            self.unusable(
                Diagnostic::new(message, arg.value.span)
                    .with_help(format!("take `{name}=` off, and give the arguments in order")),
                args,
            );
            return returns;
        }
        let params: Vec<ParamType> =
            params.into_iter().enumerate().map(|(at, ty)| argument_param(at, ty)).collect();
        // Through a function value, what's called can't be followed by its parameters.
        self.calling.push(String::new());
        self.bind_args("this function", &params, args, span);
        self.calling.pop();
        returns
    }

    /// `f[int](...)`, where `f` is a function of the program's or one imported from std, and no
    /// local. A `with` source's own, written into its caller where something there names it too
    /// (`sight::outer`), is the top-level one.
    fn call_named_with_types(
        &mut self,
        (written, at): (&str, Span),
        index: &Expr,
        args: &[Arg],
        span: Span,
    ) -> Option<Type> {
        let meant = fennec_syntax::sight::outer(written);
        if meant.is_some() {
            self.note_outer();
        } else if self.lookup(written).is_some() {
            return None;
        }
        let name = meant.unwrap_or(written);
        if self.names_function(name) {
            let types = self.types_in(index);
            self.record(at, &Type::Function(name.to_owned()));
            return Some(self.call_with_types(name, name, (args, &types), span));
        }
        let function = self.std_function(name, at)?;
        let types = self.types_in(index);
        self.record(at, &Type::Function(function.clone()));
        Some(self.call_with_types(&function, name, (args, &types), span))
    }

    /// A call to a name that isn't a local: a function, a type or a builtin.
    fn call_by_name(&mut self, name: &str, callee: &Expr, args: &[Arg], span: Span) -> Option<Type> {
        // A `with` source's own function, written into its caller where something there names it
        // too, is the top-level one.
        let meant = fennec_syntax::sight::outer(name);
        if meant.is_some() {
            self.note_outer();
        }
        let name = meant.unwrap_or(name);
        if let Some(refused) = self.test_only_function(name, span) {
            self.error(refused);
        }
        if self.names_function(name) {
            self.record(callee.span, &Type::Function(name.to_owned()));
            return Some(self.call_function(name, name, args, span));
        }
        if let Some(function) = self.std_function(name, callee.span) {
            self.record(callee.span, &Type::Function(function.clone()));
            return Some(self.call_function(&function, name, args, span));
        }
        if self.checker.program.is_type_name(name) {
            return Some(self.construct(name, args, span));
        }
        if let Some(builtin) = self.checker.program.imported(name, callee.span).cloned() {
            // Written in by its own name, as `math.sqrt`: what a file imports is its own, and
            // nothing after the check looks a name up by what another file imports.
            self.checker.std_names.insert((callee.span.start, callee.span.end), builtin.clone());
            return Some(self.call_builtin(&builtin, args, span));
        }
        if matches!(name, "len" | "abs") || builtins::is_builtin(name) {
            return Some(self.call_global(name, callee, args, span));
        }
        // `with launch(...)`, the one place `launch` is written.
        if name == "launch" {
            return Some(self.launch(args, span));
        }
        None
    }

    /// `failure_of` is only for tests: anywhere else a failure is named where it happens, with
    /// `except why:`. The standard library's own code may still call it.
    fn test_only_function(&self, name: &str, span: Span) -> Option<Diagnostic> {
        let entry = self.checker.program.functions.get(name)?;
        if name != "failure_of" || !entry.prelude || self.in_a_test() || self.checker.lets_off(span) {
            return None;
        }
        let help = "outside a test, name a failure where it happens with `x = f() except why:`; a test checks one with `assert f() fails Oops()`";
        Some(Diagnostic::new("`failure_of` is only for tests", span).with_help(help))
    }

    /// `json.loads` or `toml.loads`, imported by module or by name, without being called.
    pub(crate) fn loads(&mut self, callee: &Expr) -> Option<String> {
        let builtin = match &callee.kind {
            ExprKind::Attr { object, name, .. } => match self.module_member(object, name, callee.span)? {
                Member::Name(member) => member,
                Member::Missing => return None,
            },
            // An import's name, or the builtin's own once it's written in.
            ExprKind::Name(name) if self.lookup(name).is_none() => {
                self.checker.program.imported(name, callee.span).cloned().unwrap_or_else(|| name.clone())
            }
            _ => return None,
        };
        matches!(builtin.as_str(), "json.loads" | "toml.loads").then_some(builtin)
    }

    /// An argument's type. An arrow function gets its parameters' types from `params`.
    pub(crate) fn arg_value(&mut self, arg: &Arg, params: &[Type]) -> Type {
        self.arg_as(arg, params, None)
    }

    /// An argument's type, where a value of type `expected` goes, if that's known.
    pub(crate) fn arg_as(&mut self, arg: &Arg, params: &[Type], expected: Option<&Type>) -> Type {
        if arg.is_mut {
            self.mut_place(&arg.value, MUT_ARG);
        }
        if let Some(expected) = expected
            && self.arrow_of_several(&arg.value, expected)
        {
            return Type::Unknown;
        }
        if let (ExprKind::Lambda { params: names, body }, Some(expected)) = (&arg.value.kind, expected)
            && !names.is_empty()
            && let expected = self.checker.settled(expected)
            && is_plain(&expected)
        {
            self.error(crate::messages::arrow_for_a_value(&expected, arg.value.span));
            self.lambda(names, body, (&vec![Type::Unknown; names.len()], None), arg.value.span);
            return Type::Unknown;
        }
        match (&arg.value.kind, expected) {
            (ExprKind::Lambda { params: names, body }, _) => {
                let expected_now = expected.map(|expected| self.checker.settled(expected).without_none());
                let (takes, gives) = match expected_now {
                    // The function type it goes to was refused, which is told there.
                    Some(Type::Unknown) => (vec![Type::Unknown; names.len()], None),
                    Some(goes) if let Some(Type::Arrow(takes, returns)) = goes.arrow_member() => {
                        (takes, Some(*returns))
                    }
                    _ => (Vec::new(), None),
                };
                // A field's value comes with no types for its parameters, so the field's say them.
                let params = if params.is_empty() { &takes } else { params };
                let ty = self.lambda(names, body, (params, gives.as_ref()), arg.value.span);
                self.failing_arrow(body, &ty, expected);
                match self.widened_arrow(&ty, expected) {
                    Some(widened) => {
                        self.record(arg.value.span, &widened);
                        widened
                    }
                    None => ty,
                }
            }
            // A function named as a value fails as its own type says, so one failing fewer ways
            // than the function type it's given for is written in as an arrow calling it.
            (ExprKind::Name(_), Some(expected)) => {
                let ty = self.expr_as(&arg.value, expected);
                let arrow = match &ty {
                    Type::Function(key) => self.checker.signature(key).map(|signature| {
                        let params = signature.params.iter().map(|param| param.ty.clone()).collect();
                        Type::Arrow(params, Box::new(signature.returns))
                    }),
                    other => Some(other.clone()),
                };
                if let Some(Type::Arrow(params, _)) =
                    arrow.and_then(|arrow| self.widened_arrow(&arrow, Some(expected)))
                {
                    let at = (arg.value.span.start, arg.value.span.end);
                    self.checker.widened_values.insert(at, params.len());
                }
                ty
            }
            (_, Some(expected)) => self.expr_as(&arg.value, expected),
            (_, None) => self.expr(&arg.value),
        }
    }

    /// Refuses an arrow function written where a union of several function types goes, as
    /// `Shown | Measured`: which one it is, and so what its parameters are, can't be told. Its body
    /// is checked with its parameters' types unknown, so nothing else is said about it. Says
    /// whether it was one.
    pub(crate) fn arrow_of_several(&mut self, value: &Expr, wanted: &Type) -> bool {
        let ExprKind::Lambda { params, body } = &value.kind else { return false };
        let Type::Union(members) = self.checker.settled(wanted).without_none() else { return false };
        let arrows: Vec<String> = members
            .iter()
            .filter(|member| matches!(member, Type::Arrow(..)))
            .map(|arrow| format!("`{arrow}`"))
            .collect();
        let shown = match arrows.as_slice() {
            [] | [_] => return false,
            [first, second] => format!("either {first} or {second}"),
            [rest @ .., last] => format!("any of {} and {last}", rest.join(", ")),
        };
        let message = format!("this arrow could be {shown}, so what its parameters are can't be told");
        let help = "write a nested `def` with its parameters' types, and pass it by its name";
        self.error(Diagnostic::new(message, value.span).with_help(help));
        self.lambda(params, body, (&vec![Type::Unknown; params.len()], None), value.span);
        true
    }

    /// An arrow function that fails fewer ways than the function type it's given for, as one
    /// failing with `Refused` where `() -> str fails Refused | Shut` goes, typed as failing all of
    /// its ways: it's made as that function, whose `?`s pass each failure up as one of them, as a
    /// `def`'s do.
    pub(crate) fn widened_arrow(&mut self, ty: &Type, takes: Option<&Type>) -> Option<Type> {
        let Type::Arrow(params, returns) = ty else { return None };
        let Type::Result(value, error) = self.checker.settled(returns) else { return None };
        let Type::Arrow(_, wanted) = self.checker.settled(takes?) else { return None };
        let Type::Result(_, wider) = self.checker.settled(&wanted) else { return None };
        let (error, wider) = (self.checker.settled(&error), self.checker.settled(&wider));
        (wider.is_known() && error.is_known() && error != wider && self.checker.fits(&wider, &error))
            .then(|| Type::Arrow(params.clone(), Box::new(Type::Result(value, Box::new(wider)))))
    }

    /// Refuses an arrow function whose `?` passes a failure up, given to a builtin, as `sorted`'s
    /// `key=`: none takes one that fails, so nothing there is told to expect a failure. One whose
    /// body gives back what can fail as it is was refused for that already.
    fn failing_arrow(&mut self, body: &Expr, ty: &Type, takes: Option<&Type>) {
        let Type::Arrow(_, returns) = ty else { return };
        if !matches!(self.checker.settled(returns), Type::Result(..))
            || self
                .recorded(body.span)
                .is_some_and(|ty| matches!(self.checker.settled(&ty), Type::Result(..)))
        {
            return;
        }
        // Where a parameter's type says what it takes, its check says so.
        if takes.is_some() {
            return;
        }
        self.error(
            Diagnostic::new(
                "this arrow function can fail, but where it's passed takes one that can't",
                body.span,
            )
            .with_help("handle the failure inside it with `except`, or write a loop, which can use `?`"),
        );
    }

    /// Has a name that nothing gives, called as a function, told of as one. Only what was said since
    /// there were `said` mistakes is looked at.
    fn no_such_function(&mut self, callee: &Expr, said: usize) {
        let ExprKind::Name(name) = &callee.kind else { return };
        for problem in self.checker.diagnostics.iter_mut().skip(said) {
            if problem.span == callee.span
                && problem.help.as_ref().is_some_and(|help| {
                    help.starts_with("give it a value first") && help.ends_with("check the spelling")
                })
            {
                problem.help = Some(format!("write it, as `def {name}(...):`, or check the spelling"));
            }
        }
    }

    /// Checks arguments to something that takes anything, as what was refused does. A type there,
    /// as in Python's `isinstance(shape, Circle)`, says nothing more, and what an arrow function is
    /// given can't be told, which isn't its own mistake.
    pub(crate) fn ignore_args(&mut self, args: &[Arg]) {
        for arg in args {
            // Whether what's in a `t"..."` goes together is for what would have taken it.
            if let ExprKind::Call { callee, args } = &arg.value.kind
                && let Some(ExprKind::List(values)) = template_values(callee, args).map(|list| &list.kind)
            {
                for value in values {
                    self.expr(value);
                }
                continue;
            }
            let takes = match &arg.value.kind {
                // `next(iter(items))`, where `next` was told what to write for both.
                ExprKind::Call { callee, args }
                    if matches!(&callee.kind, ExprKind::Name(name) if name == "iter")
                        && !self.checker.program.functions.contains_key("iter") =>
                {
                    self.ignore_args(args);
                    continue;
                }
                ExprKind::Name(name)
                    if self.lookup(name).is_none()
                        && (self.checker.program.is_type_name(name)
                            || crate::program::is_built_in_type(name)) =>
                {
                    continue;
                }
                ExprKind::Lambda { params, .. } => vec![Type::Unknown; params.len()],
                _ => Vec::new(),
            };
            // Nor whether a function named here is held as a value, which `modify` doesn't do.
            let outer = self.direct_read;
            if matches!(arg.value.kind, ExprKind::Name(_)) {
                self.direct_read = Some((arg.value.span.start, arg.value.span.end));
            }
            self.arg_as(arg, &takes, Some(&Type::Unknown));
            self.direct_read = outer;
        }
    }

    pub(crate) fn call_function(&mut self, key: &str, name: &str, args: &[Arg], span: Span) -> Type {
        self.call_with_types(key, name, (args, &[]), span)
    }

    /// Calls a function, with the types for its type parameters that are written in
    /// brackets, as in `largest[int](xs)`.
    pub(crate) fn call_with_types(
        &mut self,
        key: &str,
        name: &str,
        given: (&[Arg], &[Type]),
        span: Span,
    ) -> Type {
        self.call_through(key, name, given, 0, span)
    }

    /// Calls a function, as `call_with_types` does, where the first `through` types written are
    /// those of the type a static method is called through: `int` in `Deque[int].of(items)`.
    fn call_through(
        &mut self,
        key: &str,
        name: &str,
        given: (&[Arg], &[Type]),
        through: usize,
        span: Span,
    ) -> Type {
        let (args, types) = given;
        let Some(signature) = self.checker.signature(key) else {
            self.ignore_args(args);
            return Type::Unknown;
        };
        let entry = self.checker.program.functions.get(key);
        let own = entry.map_or(types.len(), |entry| written_generics(&entry.def.generics) + through);
        if !self.takes_types(name, own, types, span) {
            self.ignore_args(args);
            return Type::Unknown;
        }
        let declared = signature.params.clone();
        let (signature, chosen, given) = self.instantiate(key, &signature, None, types, span);
        if !chosen.is_empty() {
            self.note_given(key, &given, span);
            let (names, types) = given.into_iter().unzip();
            let call = crate::generic_copies::Call {
                caller: self.key.clone(),
                callee: key.to_owned(),
                types,
                names,
            };
            self.checker.generic_calls.insert((span.start, span.end), call);
        }
        if let Some(what) = crate::waits::intrinsic_waits(key) {
            self.note_wait(what, span);
        }
        self.note_lock_call(key, name, span);
        if self.checker.program.functions.get(key).is_some_and(|entry| !entry.prelude) {
            let values: Vec<&Expr> = args.iter().map(|arg| &arg.value).collect();
            self.note_handed(crate::holds::To::Function(key.to_owned()), span, &values);
        }
        self.calling.push(key.to_owned());
        self.bind_args(name, &signature.params, args, span);
        self.calling.pop();
        self.makers_given(name, &declared, args);
        self.check_bounds(chosen, span);
        self.note_source(key, &signature.returns, false, span);
        signature.returns
    }

    /// Each argument given to a parameter declared to take a function whose result what's called
    /// works out (`FnCx::maker_given`), matched to its parameter as `bind_args` matches them.
    fn makers_given(&mut self, called: &str, declared: &[ParamType], args: &[Arg]) {
        let mut next = 0;
        for arg in args {
            let at = if let Some(name) = &arg.name {
                declared.iter().position(|param| &param.name == name)
            } else {
                next += 1;
                Some(next - 1)
            };
            let Some(param) = at.and_then(|at| declared.get(at)) else { continue };
            let ty = self.recorded(arg.value.span).unwrap_or(Type::Unknown);
            self.maker_given(called, param, &ty, arg.value.span);
        }
    }

    /// Matches arguments to parameters, positionally and by name. A place given with `ref` can be
    /// given what the other arguments are, so what a `with` lent among them is held to its block.
    fn bind_args(&mut self, function: &str, params: &[ParamType], args: &[Arg], span: Span) {
        self.bind_args_to(function, params, args, span);
        if self.any_lent() {
            let values: Vec<&Expr> = args.iter().filter(|arg| !arg.is_mut).map(|arg| &arg.value).collect();
            for arg in args.iter().filter(|arg| arg.is_mut) {
                self.lent_put(&arg.value, &values);
            }
        }
    }

    /// Reports a call that gives more by place than there are parameters, where the first ones
    /// aren't what the parameters take: `hurt(9, ref one, 1)` for `hurt(ref stats, damage)`. The one
    /// too many isn't the last, so each after it would be told that it's of another's type.
    fn one_too_many(&mut self, function: &str, params: &[ParamType], args: &[Arg], span: Span) -> bool {
        let placed: Vec<&Arg> = args.iter().filter(|arg| arg.name.is_none()).collect();
        if placed.len() <= params.len()
            || params.iter().any(|param| !self.checker.settled(&param.ty).is_known())
        {
            return false;
        }
        let misplaced = placed.iter().zip(params).any(|(arg, param)| {
            if matches!(arg.value.kind, ExprKind::Lambda { .. }) {
                return !self.takes_function(&param.ty);
            }
            let ty = self.peek_type(&arg.value);
            ty.is_known() && !self.checker.fits(&param.ty, &ty)
        });
        if misplaced {
            let count = params.len();
            let names: Vec<String> = params.iter().map(|param| format!("`{}`", param.name)).collect();
            let takes = if names.is_empty() { "no arguments".to_owned() } else { names.join(", ") };
            let message = format!(
                "`{function}` takes {count} argument{}, but this gives it {}",
                if count == 1 { "" } else { "s" },
                args.len()
            );
            self.error(Diagnostic::new(message, span).with_help(format!("`{function}` takes {takes}")));
        }
        misplaced
    }

    /// `bind_args`, all but what's lent.
    fn bind_args_to(&mut self, function: &str, params: &[ParamType], args: &[Arg], span: Span) {
        if self.one_too_many(function, params, args, span) {
            return self.ignore_args(args);
        }
        let mut given = vec![false; params.len()];
        let mut unmatched_args = false;
        // The arguments so far, each with its parameter and its type.
        let mut passed = Vec::new();
        for (position, arg) in args.iter().enumerate() {
            let at = match &arg.name {
                Some(name) => params.iter().position(|param| &param.name == name),
                None => Some(position),
            };
            let found = at.and_then(|at| params.get(at).map(|param| (at, param)));
            if let (None, Some((_, param))) = (&arg.name, found)
                && param.default.is_some()
            {
                self.error(passed_by_name(&param.name, &arg.value));
            }
            // An arrow function passed for a function parameter receives its parameters' types,
            // as it does for a union's one function member.
            let receives = match found.and_then(|(_, param)| self.checker.settled(&param.ty).arrow_member()) {
                Some(Type::Arrow(receives, _)) => receives,
                _ => Vec::new(),
            };
            // A function value passed for a function parameter of a function called by name is
            // followed to where that function calls it (see `note_passed_function`); one passed
            // through a function value, or to an interface's method, isn't.
            let followed = found.is_some_and(|(_, param)| self.takes_function(&param.ty))
                && self.calling.last().is_some_and(|callee| !callee.is_empty());
            let outer = self.direct_read;
            if followed {
                self.direct_read = Some((arg.value.span.start, arg.value.span.end));
            }
            let ty =
                self.making(&arg.value, |cx| cx.arg_as(arg, &receives, found.map(|(_, param)| &param.ty)));
            self.direct_read = outer;
            let gives_nothing = self.needs_a_value("this argument would be", &arg.value);
            let ty = if gives_nothing { Type::Unknown } else { ty };
            let ty = self.widened(params, &mut passed, (found.map(|(at, _)| at), arg, ty));
            self.handle_passed(&arg.value, &ty);
            if arg.is_mut
                && let Some(callee) = self.calling.last().filter(|callee| !callee.is_empty()).cloned()
            {
                self.note_lent(&arg.value, &callee);
            }
            if let Some((_, param)) = found {
                if self.takes_function(&param.ty) {
                    self.note_passed_function(&param.name, &arg.value);
                } else if self.is_generator(&param.ty) {
                    self.note_passed_generator(&param.name, &arg.value, span);
                }
            }
            let Some((at, param)) = found else {
                let names: Vec<&str> = params.iter().map(|param| param.name.as_str()).collect();
                self.error(unmatched(function, ("parameter", "argument"), &names, arg));
                unmatched_args = true;
                continue;
            };
            if let Some(slot) = given.get_mut(at) {
                if *slot {
                    self.error(given_twice(&format!("`{}`", param.name), &param.name, arg));
                }
                *slot = true;
            }
            self.check_mut_arg(function, param, arg, params);
            if param.is_mut && arg.is_mut {
                self.check_ref_arg(param, &ty, &arg.value);
                // What it was declared to hold, however it's narrowed here: the checker takes back
                // what it knows of it after the call (`narrow_after_ref`).
                let declared = self.declared_ref(&arg.value).unwrap_or_else(|| ty.clone());
                self.check_ref_holds_the_same(function, param, &declared, arg.value.span);
            } else {
                self.check_arg(param, &ty, arg.value.span);
            }
        }
        // An argument with a misspelled name is most likely the missing one.
        let mut left_out = Vec::new();
        for (param, given) in params.iter().zip(given) {
            if let (false, Some(default)) = (given, &param.default) {
                // What's written in for it is typed here, as lowering reads its type.
                self.record(default.span, &param.ty);
                left_out.push((param.name.clone(), plain_default(default)));
            } else if !given && !unmatched_args {
                let wanted = a(&self.checker.settled(&param.ty));
                self.error(missing_argument(function, &param.name, &wanted, unnamed(param), span));
            }
        }
        if !left_out.is_empty() {
            self.checker.defaults.insert((span.start, span.end), left_out);
        }
    }

    fn check_mut_arg(&mut self, function: &str, param: &ParamType, arg: &Arg, params: &[ParamType]) {
        let span = arg.value.span;
        match (param.is_mut, arg.is_mut) {
            (true, false) => self.error(
                Diagnostic::new(
                    format!("`{function}` changes `{}`, so it has to be passed with `ref`", param.name),
                    span,
                )
                .with_help("write `ref` before the argument, so readers can see it changes"),
            ),
            (false, true) => {
                let diagnostic = Diagnostic::new(
                    format!(
                        "`{function}` doesn't change `{}`, so it shouldn't be passed with `ref`",
                        param.name
                    ),
                    span,
                );
                // It's most likely meant for what the function does change.
                self.error(match params.iter().find(|other| other.is_mut) {
                    Some(changed) => diagnostic.with_help(format!(
                        "did you mean to put `ref` on `{}`, which `{function}` does change?",
                        changed.name
                    )),
                    None => diagnostic.with_help("take `ref` off the argument"),
                });
            }
            // What it's given to can make it `None`, or another member of its union, whatever a
            // check for `None` or an `is` said before: it holds what it was declared to again. So
            // does a tuple known to hold an `int` where an `int | str` goes. A parameter of the
            // member it's known to hold can only give it back as that member.
            (true, true) => {
                if let Some(name) = &path(&arg.value)
                    && let Some(declared) = self.declared_type(name)
                {
                    let takes = self.checker.settled(&param.ty);
                    let held = self.lookup(name).map(|(held, _)| held);
                    let other = held.is_some_and(|held| !self.checker.fits(&held, &takes));
                    if takes.maybe_none() || other {
                        self.holds_now(name, declared, arg.value.span);
                    }
                }
            }
            (false, false) => {}
        }
    }

    /// What a place passed with `ref` was declared to hold, as `declared_place` says, or a
    /// `list[LiteralStr]`, as a `Template`'s pieces are, which a function taking a `list[str]`
    /// could put any text in (`literal.rs`).
    fn declared_ref(&mut self, place: &Expr) -> Option<Type> {
        self.declared_place(place).or_else(|| self.stored_type(place).filter(Type::has_literal))
    }

    /// The type an argument goes by, the last of those in `passed` with it. A type parameter is
    /// what the first argument it's worked out from is known to hold where it's passed. One that
    /// comes after may not fit that, as in `trade(ref shape, ref text)`, with a `Circle` in one
    /// name and a `str` in the other, both declared `Circle | str`. So it's then all that a place
    /// passed with `ref` was declared to hold, as one written `Circle | str` would be (#2873).
    fn widened<'a>(
        &mut self,
        params: &[ParamType],
        passed: &mut Vec<(usize, &'a Arg, Type)>,
        (at, arg, ty): (Option<usize>, &'a Arg, Type),
    ) -> Type {
        let Some(at) = at else { return ty };
        passed.push((at, arg, ty.clone()));
        if params.get(at).is_none_or(|param| self.checker.fits(&param.ty, &ty)) {
            return ty;
        }
        for (at, arg, _) in passed.iter() {
            let Some(ParamType { ty: Type::Var(id), is_mut: true, .. }) = params.get(*at) else { continue };
            let Some(declared) = arg.is_mut.then(|| self.declared_place(&arg.value)).flatten() else {
                continue;
            };
            let before = self.checker.settle_again(*id, Some(declared.clone()));
            let all: Vec<Type> = passed.iter().map(|given| self.goes_by(params, *id, given)).collect();
            let all_fit = passed.iter().zip(&all).all(|((at, _, _), goes)| {
                params.get(*at).is_none_or(|param| {
                    self.checker.fits(&param.ty, goes)
                        && (!param.is_mut || self.checker.holds_the_same(&param.ty, goes))
                })
            });
            if !all_fit {
                self.checker.settle_again(*id, before);
                continue;
            }
            for ((at, arg, was), goes) in passed.iter_mut().zip(all) {
                if arg.is_mut && params.get(*at).is_some_and(|param| param.ty == Type::Var(*id)) {
                    // Lowering reads the type here to choose the function's copy, and passes the
                    // whole place.
                    self.record(arg.value.span, &goes);
                    // It holds any of what it was declared to again, once it's passed.
                    if let Some(name) = &path(&arg.value)
                        && let Some(declared) = self.declared_type(name)
                    {
                        self.holds_now(name, declared, arg.value.span);
                    }
                }
                *was = goes;
            }
            return passed.last().map_or(ty, |(_, _, goes)| goes.clone());
        }
        ty
    }

    /// The type an argument goes by with type parameter `id` as wide as a place was declared: all
    /// its own place was, when it's passed with `ref` as that, and otherwise what it is.
    fn goes_by(&mut self, params: &[ParamType], id: u32, (at, arg, ty): &(usize, &Arg, Type)) -> Type {
        let is_it = arg.is_mut && params.get(*at).is_some_and(|param| param.ty == Type::Var(id));
        is_it.then(|| self.declared_place(&arg.value)).flatten().unwrap_or_else(|| ty.clone())
    }

    /// What a place passed with `ref` was declared to hold: a name's declared type, and a field's
    /// or an item's of that, however what's in it is narrowed where it's passed.
    fn declared_place(&mut self, place: &Expr) -> Option<Type> {
        // A name's, or that of a place one stood for.
        if let Some(declared) = crate::stmt::followed(place).and_then(|path| self.declared_type(&path)) {
            return Some(declared);
        }
        match &place.kind {
            ExprKind::Attr { object, name, .. } => {
                // A field is reached only where what holds it is known not to be None, and one of a
                // type with type parameters is what they're given as.
                let owner = self.declared_place(object)?;
                let owner = self.checker.settled(&owner).without_none();
                let given = self.checker.program.type_args(&owner);
                let owner_name = owner.type_name()?;
                Some(self.checker.field_type(owner_name, None, name).substitute(&given))
            }
            ExprKind::Index { object, .. } => {
                let held = self.declared_place(object)?;
                match self.checker.settled(&held).without_none() {
                    Type::List(item) | Type::Array(item, _) => Some(*item),
                    Type::Dict(_, value) => Some(*value),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// What's passed with `ref` is changed where it is, so it has to be all the parameter is, not
    /// only something that fits it: a `list[int]` given where `ref items: list[int?]` goes could
    /// be given a `None` its own type can't hold (#2596).
    fn check_ref_holds_the_same(&mut self, function: &str, param: &ParamType, actual: &Type, span: Span) {
        if !self.checker.fits(&param.ty, actual) || self.checker.holds_the_same(&param.ty, actual) {
            return;
        }
        let (expected, actual) = (self.checker.settled(&param.ty), self.checker.settled(actual));
        // A function that can't fail goes where one that fails does only where it's copied.
        let could_put_in = if self.checker.takes_a_failing_function(&expected, &actual) {
            "a function that fails, which"
        } else {
            "what"
        };
        let message = format!(
            "`{function}` changes `{}`, {}, so it could put in {could_put_in} this, {}, can't hold",
            param.name,
            a(&expected),
            a(&actual)
        );
        let help = format!(
            "what's passed with `ref` has to be exactly what the parameter is: make this {}",
            a(&expected)
        );
        self.error(Diagnostic::new(message, span).with_help(help));
    }

    pub(crate) fn check_arg(&mut self, param: &ParamType, actual: &Type, span: Span) {
        if !self.checker.fits(&param.ty, actual) {
            let expected = self.checker.settled(&param.ty);
            // `name.startswith(("a", "b"))`.
            if expected == Type::Str
                && let (which @ ("prefix" | "suffix"), Type::Tuple(_)) = (param.name.as_str(), actual)
            {
                let method = if which == "prefix" { "startswith" } else { "endswith" };
                let message = format!("`{method}` looks for one text, but this is {}", a(actual));
                let help = format!("ask for each, as `name.{method}(\"a\") or name.{method}(\"b\")`");
                self.error(Diagnostic::new(message, span).with_help(help));
                return;
            }
            let said = if unnamed(param) { param.name.clone() } else { format!("`{}`", param.name) };
            self.mismatched(&said, &expected, actual, span);
        }
    }

    /// A call of `callee`, a value of type `ty`, which isn't a function, or might be None.
    fn not_a_function(&mut self, ty: &Type, callee: &Expr, args: &[Arg]) -> Type {
        if matches!(ty, Type::Optional(held) if matches!(**held, Type::Function(_) | Type::Arrow(..))) {
            return self.unusable(crate::messages::might_be_none(callee.span), args);
        }
        let help = match ty {
            // `work: ()`, for a function that takes and gives back nothing.
            Type::Tuple(items) if items.is_empty() => crate::messages::NOTHING_HELP,
            _ => "only a function can be called: take the `(...)` off to use the value as it is",
        };
        let message = format!("{} can't be called", a(ty));
        self.unusable(Diagnostic::new(message, callee.span).with_help(help), args)
    }

    /// `check_arg`, for what's passed with `ref`: a place that's changed where it is, which a
    /// conversion or an `else` would make a new value of, and `ref float(speed)` can't be passed.
    fn check_ref_arg(&mut self, param: &ParamType, actual: &Type, place: &Expr) {
        let said = self.checker.diagnostics.len();
        self.check_arg(param, actual, place.span);
        let expected = self.checker.settled(&param.ty);
        let actual = self.checker.settled(actual);
        let same_kind =
            matches!((&expected, &actual), (Type::Generic(one, _), Type::Generic(other, _)) if one == other);
        if same_kind {
            return;
        }
        let Some(found) = self.checker.diagnostics.get_mut(said) else { return };
        found.hint = None;
        found.fixes.clear();
        found.help = if actual.maybe_none() && !expected.maybe_none() {
            crate::messages::missing_place(place, place.span).help
        } else if matches!(actual, Type::Result(..)) {
            Some("handle the failure where the value is made, with `?` or `except why:`, so that what's passed with `ref` is the value alone".to_owned())
        } else {
            let wanted = a(&expected);
            let named = match &place.kind {
                ExprKind::Name(name) => format!("make `{name}` {wanted} where it's declared, or "),
                _ => String::new(),
            };
            Some(format!(
                "`ref` changes a value where it is, so it can't be converted on the way: {named}pass a name that holds {wanted}"
            ))
        };
    }

    /// An operator defined by a value's type, like `def +` or `def []`, called with one
    /// argument.
    pub(crate) fn call_operator(&mut self, receiver: &Type, key: &str, arg: &Type, span: Span) -> Type {
        self.note_operator(key, span, [receiver, arg]);
        self.note_lock_call(key, operator_of(key), span);
        let Some(signature) = self.method_signature(receiver, key) else { return Type::Unknown };
        let operator = operator_of(key).to_owned();
        if let Some(param) = signature.params.get(1)
            && !self.checker.fits(&param.ty, arg)
        {
            // What stands in the brackets, or before `in`, is what the operator's own name for it
            // says.
            if matches!(operator.as_str(), "[]" | "[]mut" | "in") {
                self.check_arg(param, arg, span);
            } else {
                let expected = self.checker.settled(&param.ty);
                self.mismatched(&format!("the right side of `{operator}`"), &expected, arg, span);
            }
            // What it gives is no guide to what was meant, as `Time - Duration` for a `Time`.
            return Type::Unknown;
        }
        let declared = self.checker.declared_params(key);
        for (param, given) in declared.iter().zip([receiver, arg]) {
            self.maker_given(&operator, param, given, span);
        }
        signature.returns
    }

    /// Which of a type's definitions of an operator a use of it calls: the one defined for exactly
    /// the type on the right, when the type has one again for another, or else its first, `key`.
    /// `None` when that's a value that was refused: which it was meant for can't be told, nor what
    /// it would give.
    pub(crate) fn operator_for(&mut self, receiver: &Type, key: String, right: &Type) -> Option<String> {
        let again = format!("{key}{}", crate::extend::OTHER_RIGHT);
        let others: Vec<String> = self
            .checker
            .program
            .functions
            .range(again.clone()..)
            .map(|(found, _)| found)
            .take_while(|found| found.starts_with(&again))
            .cloned()
            .collect();
        if others.is_empty() {
            return Some(key);
        }
        let right = self.checker.settled(right);
        if right.has_refused() {
            return None;
        }
        for each in std::iter::once(key.clone()).chain(others) {
            let takes = self
                .method_signature(receiver, &each)
                .and_then(|signature| signature.params.get(1).map(|param| param.ty.clone()));
            if takes.is_some_and(|takes| self.checker.settled(&takes) == right) {
                return Some(each);
            }
        }
        Some(key)
    }

    /// An operator on a value of a type parameter, from one of its interfaces, like `def +`
    /// in `T: Addable`. `None` when none of them has it.
    pub(crate) fn interface_operator(
        &mut self,
        left: &Type,
        method: &str,
        right: &Type,
        span: Span,
    ) -> Option<Type> {
        let Type::Param(name) = left else { return None };
        let (_, def) = self.bound_method(name, method)?;
        self.note_interface_operator(method, span, [left, right]);
        self.note_run_inside(left, method, span);
        let signature = self.interface_method(&def, left);
        if let Some(param) = signature.params.get(1) {
            self.check_arg(param, right, span);
        }
        Some(signature.returns)
    }

    /// What a method is called on. What's put in a list says what it holds, so that isn't reading it
    /// too early (`Early`).
    fn receiver(&mut self, object: &Expr, method: &str) -> Type {
        let read = self.checker.early.read;
        let ty = self.expr(object);
        if matches!(method, "append" | "add" | "insert" | "extend") {
            self.checker.early.read = read;
        }
        ty
    }

    /// `object.method(...)`. `step` is where `object.method` is written, which an `else` may
    /// make optional.
    fn method_call(
        &mut self,
        object: &Expr,
        method: &str,
        (optional, step): (bool, Span),
        (types, args): (&[Type], &[Arg]),
        span: Span,
    ) -> Type {
        if let Some(type_name) = self.as_type_name(object) {
            return self.static_call(type_name, method, args, span);
        }
        if let ExprKind::Name(held) = &object.kind
            && let Some((ty, _)) = self.lookup(held)
            && let Some(field) = self.field_get(&ty, method, args, span)
        {
            self.expr(object);
            return field;
        }
        // `u8.from(x)` and `int.parse(text)`: a function on a number type, from the standard
        // library.
        if let ExprKind::Name(size) = &object.kind
            && self.lookup(size).is_none()
            && (crate::types::Num::named(size).is_some() || matches!(size.as_str(), "int" | "float"))
        {
            let size = size.clone();
            return self.static_call(&size, method, args, span);
        }
        // `Deque[int].of(items)`: a static method, with the type's parameters written.
        if let ExprKind::Index { object: written, index } = &object.kind
            && let Some(type_name) = self.as_type_name(written)
            && self.checker.program.type_info(type_name).is_some()
        {
            // A static method's type parameters start with its type's, so they're given first.
            let types = self.types_in(index);
            let through = self.checker.program.type_info(type_name).map_or(0, |info| info.def.generics.len());
            if types.len() != through {
                let takes = if through == 1 { "1 type".to_owned() } else { format!("{through} types") };
                let message =
                    format!("`{type_name}` takes {takes} in brackets, but this gives {}", types.len());
                let params: Vec<String> = self
                    .checker
                    .program
                    .type_info(type_name)
                    .map(|info| info.def.generics.iter().map(|generic| generic.name.clone()).collect())
                    .unwrap_or_default();
                let help = format!(
                    "write one type for each of its parameters, as `{type_name}[{}]`",
                    params.join(", ")
                );
                self.error(Diagnostic::new(message, index.span).with_help(help));
                self.ignore_args(args);
                return Type::Unknown;
            }
            // `Choice[int].Picked(7)`: a case of a generic enum, with its parameters written.
            let is_case = self
                .checker
                .program
                .type_info(type_name)
                .is_some_and(|info| info.def.cases.iter().any(|case| case.name == method));
            if is_case {
                return self.construct_variant_with(Some(type_name), method, (args, &types), span);
            }
            return match self.checker.program.method(type_name, method) {
                Some((key, entry)) if !entry.def.takes_self() => {
                    self.call_through(&key, method, (args, &types), through, span)
                }
                _ => self.static_call(type_name, method, args, span),
            };
        }
        if let ExprKind::Name(param) = &object.kind
            && self.lookup(param).is_none()
            && self.generics.iter().any(|generic| generic.name == *param)
        {
            return self.static_on_param(param, method, (types, args), span);
        }
        let ty = self.receiver(object, method);
        if self.outside_lock(object, &ty, span) {
            self.ignore_args(args);
            return Type::Unknown;
        }
        // What a method that changes its value puts there is written into whatever holds it.
        if matches!(object.kind, ExprKind::Attr { .. } | ExprKind::Index { .. })
            && self.changes_value(&ty, method)
        {
            let values: Vec<&Expr> = args.iter().map(|arg| &arg.value).collect();
            self.note_into(object, span, &values);
        }
        let ty = if method == "expect" { ty } else { self.failing_step(ty, object.span, step) };
        let optional = optional || self.chained_step(&ty, step);
        let call = MethodCall { object, method, types, args, span };
        if !optional && let Some(held) = self.function_held(object, &ty, method, step) {
            return self.call_held(&call, held, step);
        }
        self.method_putting(&call, &ty, optional)
    }

    /// A call of the function in a field, which is written in as one of a name for it.
    fn call_held(&mut self, call: &MethodCall<'_>, held: (Vec<Type>, Type), step: Span) -> Type {
        let MethodCall { object, method, args, span, .. } = *call;
        let name = method.to_owned();
        let kind = ExprKind::Attr { object: Box::new(object.clone()), name, optional: false };
        self.checker.field_calls.insert((span.start, span.end));
        self.call_value(&Expr { kind, span: step }, held, args, span)
    }

    /// What the function in `object`'s field `name` takes and gives, where the field holds one and is
    /// called right there, as `button.on_click()`. A type's field and method never share a name.
    fn function_held(
        &mut self,
        object: &Expr,
        ty: &Type,
        name: &str,
        step: Span,
    ) -> Option<(Vec<Type>, Type)> {
        let (Type::Named(owner) | Type::Generic(owner, _)) = ty else { return None };
        if !self.checker.program.type_info(owner)?.def.fields.iter().any(|field| field.name == name) {
            return None;
        }
        // A field checked for None, as in `if button.on_click is not None:`, is what it holds, and so
        // is one a `ref` name stood for, where the name was.
        let checked = path(object).and_then(|path| self.lookup(&format!("{path}.{name}")));
        let kind =
            ExprKind::Attr { object: Box::new(object.clone()), name: name.to_owned(), optional: false };
        let stood_for = self.known_in_place(&Expr { kind, span: step });
        let field = if let Some(held) = stood_for.or(checked.map(|(held, _)| held)) {
            held
        } else {
            self.checker.field_type(owner, None, name).substitute(&self.checker.program.type_args(ty))
        };
        let field = self.checker.with_function_types(&field);
        let Type::Arrow(params, returns) = &field else { return None };
        self.private_member(owner, name, step);
        self.record(step, &field);
        Some((params.clone(), returns.as_ref().clone()))
    }

    /// Whether the type a program declared as `ty` has a field called `name`.
    fn has_field(&self, ty: &Type, name: &str) -> bool {
        let declared = ty.type_name().and_then(|owner| self.checker.program.type_info(owner));
        declared.is_some_and(|info| info.def.fields.iter().any(|field| field.name == name))
    }

    /// What to say of a call of a field that isn't a function there: one that may be `None`, one
    /// reached through what may be missing in a chain before `else`, or one that's a plain value.
    /// `None` where the type has no such field.
    fn field_called(&mut self, call: &MethodCall<'_>, ty: &Type) -> Option<Diagnostic> {
        let owner = ty.type_name()?;
        let name = call.method;
        if !self.has_field(ty, name) {
            return None;
        }
        let field =
            self.checker.field_type(owner, None, name).substitute(&self.checker.program.type_args(ty));
        let field = self.checker.settled(&field);
        let from = crate::loops::shown_place(call.object);
        // An item is read again by its index, so checking one says nothing of the next read.
        let first = |place: &str| match fennec_syntax::dotted(call.object) {
            Some(_) => format!("check it first, as `if {place} is not None:`"),
            None => {
                format!("give it a name, as `found = {place}`, and check that with `if found is not None:`")
            }
        };
        let (message, help) = match &field {
            Type::Optional(held) if matches!(**held, Type::Arrow(..)) => {
                (format!("the function in `{name}` might be None"), first(&format!("{from}.{name}")))
            }
            Type::Arrow(..) => (
                format!(
                    "`{from}` might be None, and an `else` after the call of a field's function doesn't cover that"
                ),
                first(&from),
            ),
            _ => (
                format!("`{name}` is a field of {}, and {} can't be called", a(ty), a(&field)),
                "take the `(...)` off to use the value as it is".to_owned(),
            ),
        };
        Some(Diagnostic::new(message, call.object.span.to(call.span)).with_help(help))
    }

    /// `method_on`, and what a method that changes its value, or a channel's `send`, is given goes
    /// into it, which what a `with` lent can't do from inside its block (see `lent.rs`).
    fn method_putting(&mut self, call: &MethodCall<'_>, ty: &Type, optional: bool) -> Type {
        let gives = self.method_on(call, ty, optional);
        if self.any_lent()
            && (self.changes_value(ty, call.method) || sends(&self.checker.settled(ty), call.method))
        {
            let values: Vec<&Expr> = call.args.iter().map(|arg| &arg.value).collect();
            self.lent_put(call.object, &values);
        }
        gives
    }

    fn method_on(&mut self, call: &MethodCall<'_>, ty: &Type, optional: bool) -> Type {
        let MethodCall { object, method, args, span, .. } = *call;
        match ty {
            Type::None if optional => {
                self.ignore_args(args);
                Type::None
            }
            Type::Optional(inner) if optional => Type::or_none(self.method_on(call, inner, false)),
            ty if ty.maybe_none() => {
                // `len(x)` calls `x`'s own, but an `else` after it doesn't cover `x`, as it does
                // after `x.len()`.
                let given = span.start < object.span.start;
                let problem = self.changed_since_checked(object, object.span).unwrap_or_else(|| {
                    if given {
                        crate::messages::might_be_none(object.span)
                    } else {
                        crate::messages::missing_place(object, object.span)
                    }
                });
                self.unusable(problem, args)
            }
            Type::Result(value, _) if method == "expect" => {
                self.expect_reason(args, span);
                value.as_ref().clone()
            }
            Type::Result(..) => self.unusable(crate::messages::result_used(object, ty), args),
            Type::Named(name) | Type::Generic(name, _) if self.checker.program.type_info(name).is_some() => {
                self.receive_from_every(object, method, span);
                // A field whose default says no type has been reported already.
                if self.has_field(ty, method) && self.checker.field_type(name, None, method) == Type::Unknown
                {
                    self.ignore_args(args);
                    return Type::Unknown;
                }
                if let Some(problem) = self.field_called(call, ty) {
                    return self.unusable(problem, args);
                }
                match self.checker.program.method(name, method) {
                    // `(5s).seconds()`: what makes one from a number, for what gives the number.
                    Some((_, entry))
                        if args.is_empty()
                            && !entry.def.takes_self()
                            && let Some(help) = crate::habits::std_type_help(ty, method) =>
                    {
                        let made = format!("`{method}` makes {} from a number, and this is one", a(ty));
                        self.unusable(Diagnostic::new(made, span).with_help(help), args)
                    }
                    Some((key, entry)) => {
                        let takes_self = entry.def.takes_self();
                        self.call_method(call, ty, (&key, takes_self))
                    }
                    // What the language gives each `error` type that doesn't write its own: its
                    // words, and its notes.
                    None if is_errors_own(method) && self.checker.is_error_type(ty) => {
                        self.note_method((object, ty), method, args, span)
                    }
                    // A route written with a method, as `router.get(...)`, checked against its
                    // handler here and written in as a call to `handle`.
                    None if crate::routes::is_route(self.checker, name, method) => {
                        self.route_call(object, method, args, span)
                    } // Methods written in Rust, like `Regex`'s.
                    None => self.builtin_method(object, ty, method, args, span),
                }
            }
            Type::Param(name) => self.interface_call(call, name),
            // A failure that's one of several errors has words and notes too: each error does.
            Type::Errors(_) if is_errors_own(method) => self.note_method((object, ty), method, args, span),
            Type::Union(members) => self.union_method(call, members),
            Type::Unknown | Type::Var(_) => {
                self.ignore_args(args);
                Type::Unknown
            }
            // Methods the standard library writes in Fennec for a built-in type, like
            // `str.startswith`; the rest are built in.
            ty if let Some(found) = self.std_method(ty, method) => {
                self.call_method(call, ty, (&found.0, found.1))
            }
            _ => self.builtin_method(object, ty, method, args, span),
        }
    }

    /// A method of a union, which it has when every type in it does, giving back the same type
    /// on each. Which one runs depends on the member it holds.
    fn union_method(&mut self, call: &MethodCall<'_>, members: &[Type]) -> Type {
        let union = Type::Union(members.to_vec());
        if let Some(missing) = members.iter().find(|member| !self.has_method(member, call.method)) {
            let message =
                format!("{} has no method `{}`, so {} doesn't either", a(missing), call.method, a(&union));
            let having = members.iter().find(|member| self.has_method(member, call.method));
            if let Some((help, at)) =
                having.and_then(|member| self.asked_again(call.object, &member.to_string()))
            {
                let problem = Diagnostic::new(message, call.object.span.to(call.span))
                    .with_help(help)
                    .also_at_the(fennec_syntax::Also::Changed, at);
                return self.unusable(problem, call.args);
            }
            let named = crate::stmt::followed(call.object).and(fennec_syntax::dotted(call.object));
            // Only a type of the program's own can be given a method.
            let own = missing
                .type_name()
                .and_then(|name| self.checker.program.type_info(name))
                .is_some_and(|info| !info.prelude);
            let help = match having {
                Some(other) => {
                    let narrowed = match (named, other) {
                        // `is` can't ask for one that takes types in brackets.
                        (Some(named), Type::Generic(owner, _)) => {
                            format!("narrow it first, with `match {named}:` and `case {owner}():`")
                        }
                        (Some(named), _) => format!("narrow it first, as `if {named} is {other}:`"),
                        (None, _) => crate::expr::named_first(call.object, &[other.to_string()], true),
                    };
                    if own {
                        format!("give {} a `def {}(self)` too, or {narrowed}", a(missing), call.method)
                    } else {
                        narrowed
                    }
                }
                None if own => format!("give {} a `def {}(self)`", a(missing), call.method),
                None => "ask which of them it is first, then call a method that one has".to_owned(),
            };
            return self.unusable(
                Diagnostic::new(message, call.object.span.to(call.span)).with_help(help),
                call.args,
            );
        }
        let Some((first, rest)) = members.split_first() else { return Type::Unknown };
        let dispatch = match self.union_source(call, &union, first) {
            UnionSource::Dispatched(dispatch) => Some(dispatch),
            UnionSource::Refused => {
                self.ignore_args(call.args);
                return Type::Unknown;
            }
            UnionSource::NotOne => None,
        };
        let returns = self.method_on(call, first, false);
        let report = std::mem::replace(&mut self.report, false);
        let others: Vec<Type> = rest.iter().map(|member| self.method_on(call, member, false)).collect();
        self.report = report;
        // Each member's own method is what may run, so each is handed what the call gives.
        for member in rest {
            let Some(owner) = member.type_name() else { continue };
            let Some((key, entry)) = self.checker.program.method(owner, call.method) else { continue };
            if !entry.prelude {
                let values: Vec<&Expr> =
                    std::iter::once(call.object).chain(call.args.iter().map(|arg| &arg.value)).collect();
                self.note_handed(crate::holds::To::Function(key), call.span, &values);
            }
        }
        let settled = self.checker.settled(&returns);
        if others.iter().any(|other| self.checker.settled(other) != settled) {
            let message =
                format!("`{}` gives back different types on the types in {}", call.method, a(&union));
            self.error(
                Diagnostic::new(message, call.span)
                    .with_help("give each the same return type, or use `is` or `match` to tell them apart"),
            );
            return Type::Unknown;
        }
        // Each member's source is written in under an `is` for it, so none is kept for the call.
        if let Some(dispatch) = dispatch {
            let at = (call.span.start, call.span.end);
            self.checker.sources.remove(&at);
            self.checker.union_sources.insert(at, dispatch);
        }
        returns
    }

    /// A `with` source every member of a union has. Called on a name whose members are named
    /// types, the `with` is written in once for each member, under an `is` for it, where that
    /// member's own source runs. Called on anything else, as a field, it's refused: `is` doesn't
    /// narrow it.
    fn union_source(&mut self, call: &MethodCall<'_>, union: &Type, first: &Type) -> UnionSource {
        let Some(owner) = first.type_name() else { return UnionSource::NotOne };
        let Some((_, entry)) = self.checker.program.method(owner, call.method) else {
            return UnionSource::NotOne;
        };
        if entry.def.ret.as_ref().is_none_or(|ret| ret.name != crate::lend::WITH) {
            return UnionSource::NotOne;
        }
        let Type::Union(members) = union else { return UnionSource::NotOne };
        let types: Option<Vec<String>> = members
            .iter()
            .map(|member| match member {
                Type::Named(name) => Some(name.clone()),
                _ => None,
            })
            .collect();
        // A name, or a field reached from one, as `holder.db`: what `is` narrows.
        let path = path(call.object).filter(|path| !path.contains(['@', '[']));
        if let (Some(path), Some(members)) = (&path, types) {
            return UnionSource::Dispatched(crate::union_sources::Dispatch { path: path.clone(), members });
        }
        // A member that's a generic type's, as `Box[int]`, isn't one `is` names.
        let (message, help) = if let Some(held) = &path {
            (
                format!(
                    "`{}` is a `with` source each type in {} has, and which one runs can't be chosen as the program runs yet",
                    call.method,
                    a(union)
                ),
                format!(
                    "narrow it first, with `match {held}:` and `case {owner}():`, where it runs that type's source"
                ),
            )
        } else {
            let last = match &call.object.kind {
                ExprKind::Attr { name, .. } => name.as_str(),
                _ => "held",
            };
            let whole = fennec_syntax::short_text(call.object).unwrap_or_else(|| "...".to_owned());
            (
                format!(
                    "`{}` is a `with` source each type in {} has, called on what `is` can't narrow",
                    call.method,
                    a(union)
                ),
                format!(
                    "give it a name first, as `{last} = {whole}`, and call it on that: the source of the type it holds runs"
                ),
            )
        };
        self.error(Diagnostic::new(message, call.object.span.to(call.span)).with_help(help));
        UnionSource::Refused
    }

    /// Whether a type has a method by this name, its own or one std gives it, or a built-in one.
    pub(crate) fn has_method(&self, ty: &Type, method: &str) -> bool {
        let own = ty.type_name().is_some_and(|name| self.checker.program.method(name, method).is_some());
        let errors_own =
            is_errors_own(method) && (matches!(ty, Type::Errors(_)) || self.checker.is_error_type(ty));
        own || errors_own || self.std_method(ty, method).is_some() || builtins::method(ty, method).is_some()
    }

    /// The method the standard library gives a built-in type, if it has one by that name,
    /// and whether it takes `self`.
    fn std_method(&self, ty: &Type, method: &str) -> Option<(String, bool)> {
        let owner = ty.method_owner()?;
        self.checker.program.method(owner, method).map(|(key, entry)| (key, entry.def.takes_self()))
    }

    /// `T.make()`: a function with no `self` that an interface among a type parameter's bounds
    /// gives it. Each copy of the generic calls the one its type has.
    fn static_on_param(
        &mut self,
        param: &str,
        method: &str,
        (types, args): (&[Type], &[Arg]),
        span: Span,
    ) -> Type {
        // Any type's function of this name could be the one called, inside a lock or not, as for
        // a method called on a value of the type parameter in `interface_call`.
        let any = format!("*.{method}");
        self.checker.own_callers.entry(any.clone()).or_default().insert(self.key.clone());
        self.note_lock_call(&any, method, span);
        let owner = Type::Param(param.to_owned());
        let Some((_, def)) = self.bound_method(param, method) else {
            let message = format!("`{param}` has nothing called `{method}`");
            let has = format!("Has{}", crate::messages::as_type_name(method));
            let help = format!(
                "`{param}` could be any type: write `{param}: {has}`, with an `interface {has}:` that has a `def {method}(...)`"
            );
            return self.unusable(Diagnostic::new(message, span).with_help(help), args);
        };
        if def.takes_self() {
            let message = format!("`{method}` needs {} to call it on", a_named(param));
            let help = format!("call it on a value of type `{param}`, as `value.{method}(...)`");
            return self.unusable(Diagnostic::new(message, span).with_help(help), args);
        }
        if !self.takes_types(method, written_generics(&def.generics), types, span) {
            self.ignore_args(args);
            return Type::Unknown;
        }
        let signature = self.interface_method_with(&def, &owner, types, span);
        // Any type's function of this name could be the one called, so what's passed can't be
        // followed by its parameters.
        self.calling.push(String::new());
        self.bind_args(method, &signature.params, args, span);
        self.calling.pop();
        signature.returns
    }

    /// A `with` source of a type parameter's interface, as `self.db.transaction()` for `D:
    /// Database`, called in a method: refused. A generic function runs the source of each type it's
    /// called with, from a copy made for that type, and a method has no copy of its own.
    fn no_interface_source_in_a_method(&mut self, param: &str, method: &str, span: Span) {
        let Some(entry) = self.checker.program.functions.get(&self.key) else { return };
        let Some(owner) = entry.owner.as_deref() else { return };
        let name = entry.def.name.rsplit('.').next().unwrap_or(&entry.def.name).to_owned();
        let shown = owner.rsplit(fennec_syntax::KIT_MARK).next().unwrap_or(owner).to_owned();
        let bound = self.bounds_of(param).first().cloned().unwrap_or_else(|| "Interface".to_owned());
        let message = format!(
            "`{method}` is a `with` source of `{param}`'s interface, which runs from a generic function, not from a method like `{shown}.{name}`"
        );
        let generic_owner =
            self.checker.program.type_info(owner).is_some_and(|info| !info.def.generics.is_empty());
        let takes = if generic_owner { format!("{shown}[{param}]") } else { shown.clone() };
        let help = format!(
            "write it as a generic function, as `def {name}[{param}: {bound}](value: {takes}, ...)`, which runs the source of the type it's called with"
        );
        self.error(Diagnostic::new(message, span).with_help(help));
    }

    /// A method called on a value of a type parameter, which has the methods of its
    /// interfaces and no others.
    fn interface_call(&mut self, call: &MethodCall<'_>, name: &str) -> Type {
        let MethodCall { object, method, types, args, span } = *call;
        // Any type's method of this name could be the one called, inside a lock or not: what any
        // of them waits on or locks reaches this function (see `up_the_calls`).
        let any = format!("*.{method}");
        self.checker.own_callers.entry(any.clone()).or_default().insert(self.key.clone());
        self.note_lock_call(&any, method, span);
        let owner = Type::Param(name.to_owned());
        let Some((_, def)) = self.bound_method(name, method) else {
            let help = match self.bounds_of(name).as_slice() {
                [] => {
                    let has = format!("Has{}", crate::messages::as_type_name(method));
                    format!(
                        "`{name}` could be any type: write `{name}: {has}`, with an `interface {has}:` that has a `def {method}(self)`"
                    )
                }
                bounds => {
                    format!("`{}` has no `{method}` method; add it to the interface", bounds.join("` or `"))
                }
            };
            let message = no_method(&owner, method, span).message;
            return self.unusable(Diagnostic::new(message, span).with_help(help), args);
        };
        if !self.takes_types(method, written_generics(&def.generics), types, span) {
            self.ignore_args(args);
            return Type::Unknown;
        }
        let signature = self.interface_method_with(&def, &owner, types, span);
        let gives = match &signature.returns {
            Type::Result(value, _) => value.as_ref(),
            other => other,
        };
        if crate::lend::lent(gives).is_some() {
            self.checker.generic_sources.insert(self.key.clone());
            self.no_interface_source_in_a_method(name, method, span);
        }
        if signature.params.first().is_some_and(|param| param.is_mut) {
            let what = format!("`{method}` changes its value, so call it on something held in a mut name");
            self.mut_place(object, &what);
        }
        let values: Vec<&Expr> = std::iter::once(object).chain(args.iter().map(|arg| &arg.value)).collect();
        self.note_handed(crate::holds::To::Interface(method.to_owned()), span, &values);
        // Any type's method of this name could be the one called, so what's passed can't be
        // followed by its parameters.
        self.calling.push(String::new());
        self.bind_args(method, signature.params.get(1..).unwrap_or_default(), args, span);
        self.calling.pop();
        signature.returns
    }

    /// `src.field[int](0)`: a method, with types for its own type parameters.
    fn typed_method_call(&mut self, method: &Expr, index: &Expr, args: &[Arg], span: Span) -> Option<Type> {
        let ExprKind::Attr { object: receiver, name, optional } = &method.kind else { return None };
        if self.module_member(receiver, name, method.span).is_some() || self.as_type_name(receiver).is_some()
        {
            return None;
        }
        let types = self.types_in(index);
        Some(self.method_call(receiver, name, (*optional, method.span), (&types, args), span))
    }

    /// Whether a method call writes no more types in brackets than the method has type
    /// parameters of its own, reporting it when it writes more.
    fn takes_types(&mut self, method: &str, own: usize, types: &[Type], span: Span) -> bool {
        if types.len() <= own {
            return true;
        }
        let takes = match own {
            0 => "no types in brackets".to_owned(),
            1 => "1 type in brackets".to_owned(),
            several => format!("{several} types in brackets"),
        };
        let help = if own == 0 {
            format!("remove the brackets: `{method}` has no type parameters of its own")
        } else {
            "write its type parameters' types in order, or leave them out to work them out".to_owned()
        };
        self.error(
            Diagnostic::new(format!("`{method}` takes {takes}, but this gives {}", types.len()), span)
                .with_help(help),
        );
        false
    }

    /// What a type has to call by its name, for a name it doesn't have: its cases and its
    /// functions with no `self`, or how to give it one.
    pub(crate) fn type_has(&self, type_name: &str, method: &str) -> Option<String> {
        let mut has: Vec<String> = Vec::new();
        if let Some(info) = self.checker.program.type_info(type_name) {
            has.extend(info.def.cases.iter().map(|case| format!("`{type_name}.{}`", case.name)));
            has.extend(
                info.def
                    .methods
                    .iter()
                    .filter(|def| !def.takes_self())
                    .map(|def| format!("`{type_name}.{}(...)`", def.name)),
            );
        }
        let names = has.iter().map(|name| name.trim_matches('`'));
        match crate::messages::spelled_most_like(&format!("{type_name}.{method}"), names) {
            Some(similar) => Some(format!("did you mean `{similar}`?")),
            None if has.is_empty() => None,
            None => Some(format!("write one of {}", has.join(", "))),
        }
    }

    /// The case of an enum spelled most like `case`, or how to add one.
    fn nearest_case(&self, case: &str) -> String {
        let cases: Vec<String> = self
            .checker
            .program
            .types
            .values()
            .filter(|info| info.kind == TypeKind::Enum)
            // Never a std module's own enum, which the program can't name: `fail .Now` in a `main`
            // was offered `PgMessage.Row`, of `std.postgres`'s inside (fennec#2821).
            .filter(|info| !(info.prelude && fennec_syntax::std_private_type(&info.def.name)))
            .flat_map(|info| {
                info.def.cases.iter().map(move |known| format!("{}.{}", info.def.name, known.name))
            })
            .collect();
        let short = cases.iter().map(|full| full.rsplit_once('.').map_or(full.as_str(), |(_, name)| name));
        match crate::messages::spelled_most_like(case, short) {
            Some(similar) => {
                let owner = cases
                    .iter()
                    .find(|full| full.ends_with(&format!(".{similar}")))
                    .cloned()
                    .unwrap_or_default();
                format!("did you mean `.{similar}`, as `{owner}`?")
            }
            None => format!("add it to an enum, as `{case}` on a line of its own under `enum Name:`"),
        }
    }

    /// Reports why a value can't be used, still checking the arguments.
    pub(crate) fn unusable(&mut self, diagnostic: Diagnostic, args: &[Arg]) -> Type {
        self.error(diagnostic);
        self.ignore_args(args);
        Type::Unknown
    }

    /// `result.expect("reason")`: the value, or stop the program with the reason.
    fn expect_reason(&mut self, args: &[Arg], span: Span) {
        let types: Vec<Type> = args.iter().map(|arg| self.arg_value(arg, &[])).collect();
        if !matches!(types.as_slice(), [Type::Str | Type::Unknown]) {
            self.error(
                Diagnostic::new("`expect` needs a reason this can't fail", span)
                    .with_help("write it as a string, like `.expect(\"the file was just written\")`"),
            );
            return;
        }
        // A reason with nothing in it says nothing to whoever reads the program, or the crash.
        if let [Arg { value, .. }] = args
            && let ExprKind::Str(reason) = &value.kind
            && reason.trim().is_empty()
        {
            self.error(
                Diagnostic::new("say why this can't fail", value.span)
                    .with_help("the reason is what a reader trusts, and what the crash says if it's wrong, like `.expect(\"the file was just written\")`"),
            );
        }
    }

    /// What the language gives every error that doesn't write its own:
    /// - `failure.message()`, its words, which are the failure as it prints when it has no
    ///   `def message`;
    /// - `failure.notes()`, the notes it carries, as Python's exceptions do;
    /// - `failure.add_note(text)`, which adds one and so needs the error in a mut name;
    /// - `failure.with_note(text)`, a copy of it carrying one more.
    fn note_method(&mut self, (object, ty): (&Expr, &Type), method: &str, args: &[Arg], span: Span) -> Type {
        if matches!(method, "notes" | "message") {
            if !args.is_empty() {
                self.error(
                    Diagnostic::new(format!("`{method}()` takes nothing"), span)
                        .with_help(format!("call it as `{method}()`")),
                );
                self.ignore_args(args);
            }
            return if method == "notes" { Type::list(Type::Str) } else { Type::Str };
        }
        if let [Arg { name: None, value, .. }] = args {
            let given = self.expr_as(value, &Type::Str);
            if !self.checker.fits(&Type::Str, &given) {
                let message = format!("`{method}` takes the note's text, a str, but this is {}", a(&given));
                self.error(
                    Diagnostic::new(message, value.span)
                        .with_help("write it as text, like `f\"while {what}\"`"),
                );
            }
        } else {
            self.error(
                Diagnostic::new(format!("`{method}` takes the note's text"), span)
                    .with_help(format!("give it one str, like `{method}(f\"while {{what}}\")`")),
            );
            self.ignore_args(args);
        }
        if method == "with_note" {
            return ty.clone();
        }
        self.mut_place(object, "`add_note` changes its error, so call it on something held in a mut name");
        Type::Unit
    }

    /// Calls a method on a value of type `receiver`. A `mut self` method needs its value in
    /// a mut place.
    fn call_method(&mut self, call: &MethodCall<'_>, receiver: &Type, method_key: (&str, bool)) -> Type {
        let MethodCall { object, method, types, args, span } = *call;
        let (key, takes_self) = method_key;
        // A `ref self` method on a `list[LiteralStr]`, as `extend`, puts in only what the list
        // was declared to hold (`literal.rs`), though reading it gives a `list[str]`.
        let changes =
            self.checker.program.functions.get(key).is_some_and(|entry| {
                entry.def.params.first().is_some_and(|param| param.is_self && param.is_mut)
            });
        let stored = if changes { self.stored_type(object).filter(Type::has_literal) } else { None };
        let stored = stored.map(|stored| self.checker.settled(&stored));
        let receiver = stored.as_ref().unwrap_or(receiver);
        self.note_lock_call(key, method, span);
        self.locks_again(object, receiver, &format!("calling `{method}`"));
        self.method_on_holder(object, receiver, method);
        if let Some(owner) = receiver.type_name() {
            self.private_member(owner, method, object.span.to(span));
        }
        if !self.extension_fits(receiver, key, method, span) {
            self.ignore_args(args);
            return Type::Unknown;
        }
        let own =
            self.checker.program.functions.get(key).map_or(0, |entry| written_generics(&entry.def.generics));
        if !self.takes_types(method, own, types, span) {
            self.ignore_args(args);
            return Type::Unknown;
        }
        let Some(signature) = self.method_signature_with(receiver, key, types, span) else {
            self.ignore_args(args);
            return Type::Unknown;
        };
        let params =
            if takes_self { signature.params.get(1..).unwrap_or_default() } else { &signature.params };
        // A `shared` value's method takes its lock, so any name for the handle can call it.
        if takes_self
            && signature.params.first().is_some_and(|param| param.is_mut)
            && !self.checker.program.is_shared(receiver)
        {
            let what = format!("`{method}` changes its value, so call it on something held in a mut name");
            self.mut_place(object, &what);
        } else if takes_self
            && signature.params.first().is_some_and(|param| param.is_mut)
            && let ExprKind::Name(name) = &object.kind
            && self.origin(name) == Some(Origin::Locked)
            && self.lookup(name).is_some_and(|(_, is_mut)| !is_mut)
        {
            self.error(
                Diagnostic::new(
                    format!("`{name}` is locked to read, and `{method}` changes it"),
                    object.span,
                )
                .with_help(format!("lock it to write with `as ref {name}`")),
            );
        }
        if self.checker.program.functions.get(key).is_some_and(|entry| !entry.prelude) {
            let given = args.iter().map(|arg| &arg.value);
            let values: Vec<&Expr> =
                if takes_self { std::iter::once(object).chain(given).collect() } else { given.collect() };
            self.note_handed(crate::holds::To::Function(key.to_owned()), span, &values);
        }
        self.calling.push(key.to_owned());
        self.bind_args(method, params, args, span);
        self.calling.pop();
        let declared = self.checker.declared_params(key);
        let (receiver_param, declared) = match declared.split_first() {
            Some((first, rest)) if takes_self => (Some(first.clone()), rest.to_vec()),
            _ => (None, declared),
        };
        if let Some(receiver_param) = receiver_param {
            self.maker_given(method, &receiver_param, receiver, object.span);
        }
        self.makers_given(method, &declared, args);
        self.note_source(key, &signature.returns, takes_self, span);
        signature.returns
    }

    /// A global function: a builtin, or `len(x)` or `abs(x)`, which call `x`'s own method.
    fn call_global(&mut self, name: &str, callee: &Expr, args: &[Arg], span: Span) -> Type {
        if matches!(name, "len" | "abs") {
            self.method_as_function(name, callee, args, span)
        } else {
            self.call_builtin(name, args, span)
        }
    }

    /// `len(x)` or `abs(x)`: a builtin that asks a value about itself, so it calls the value's
    /// own `def len` or `def abs`, as `str(x)` calls `def str`. It's written in as `x.len()`.
    fn method_as_function(&mut self, name: &str, callee: &Expr, args: &[Arg], span: Span) -> Type {
        let plain = matches!(args, [arg] if arg.name.is_none() && !arg.is_mut);
        let ([arg], true) = (args, plain) else {
            self.ignore_args(args);
            self.error(Diagnostic::new(format!("`{name}` takes one value: `{name}(x)`"), span));
            return if name == "len" { Type::Int } else { Type::Unknown };
        };
        // A value has a length, not its type.
        if let Some(type_name) = self.as_type_name(&arg.value) {
            self.error(self.checker.program.type_as_value(type_name, arg.value.span));
            return if name == "len" { Type::Int } else { Type::Unknown };
        }
        self.checker.method_calls.insert((span.start, span.end));
        self.method_call(&arg.value, name, (false, callee.span), (&[], &[]), span)
    }

    /// Whether a method from a conditional extension, like `count` from
    /// `extend list[T: Eq]:`, exists for this receiver: its type's arguments have to fit the
    /// extension's bounds. Reports it when they don't.
    fn extension_fits(&mut self, receiver: &Type, key: &str, method: &str, span: Span) -> bool {
        let Some(entry) = self.checker.program.functions.get(key) else { return true };
        let wanted: Vec<(String, Vec<String>)> = entry
            .extension
            .iter()
            .map(|generic| {
                (generic.name.clone(), generic.bounds.iter().map(|bound| bound.name.clone()).collect())
            })
            .collect();
        for ((param, bounds), arg) in wanted.into_iter().zip(receiver.type_args()) {
            let arg = self.checker.settled(&arg);
            if !arg.is_known() {
                continue;
            }
            // What a dict or a set is keyed by, `K` in a generic type's `dict[K, int]`, is a key
            // already, so its methods written in Fennec ask no more of it than `places[key]` does.
            let keyed = matches!((receiver, &arg), (Type::Dict(..) | Type::Set(_), Type::Param(_)));
            for bound in bounds.into_iter().filter(|bound| !(keyed && bound == "Hashable")) {
                if let Err((_, fix)) = self.fits_bound(&arg, &bound) {
                    let given = match &arg {
                        Type::Param(name) if *name == param => format!("but `{param}` could be any type"),
                        Type::Param(name) => {
                            format!("but here `{param}` is `{name}`, which could be any type")
                        }
                        other => format!("but here `{param}` is {}", crate::generic::show(other)),
                    };
                    let message = format!("`{method}` needs `{param}` to fit `{bound}`, {given}");
                    self.error(Diagnostic::new(message, span).with_help(fix));
                    return false;
                }
            }
        }
        true
    }

    /// `Type.name(...)`: an enum case, or a named constructor.
    fn static_call(&mut self, type_name: &str, method: &str, args: &[Arg], span: Span) -> Type {
        let is_case = self
            .checker
            .program
            .type_info(type_name)
            .is_some_and(|info| info.def.cases.iter().any(|case| case.name == method));
        if is_case {
            return self.construct_variant(Some(type_name), method, args, span);
        }
        match self.checker.program.method(type_name, method) {
            Some((key, entry)) if !entry.def.takes_self() => self.call_function(&key, method, args, span),
            Some(_) => {
                let message = format!("`{method}` needs {} to call it on", a_named(type_name));
                let help = format!("call it on {}, as `value.{method}(...)`", a(&Type::named(type_name)));
                self.unusable(Diagnostic::new(message, span).with_help(help), args)
            }
            None => {
                let message = format!("`{type_name}` has nothing called `{method}`");
                let help = crate::habits::made_by_std(type_name, method)
                    .map(str::to_owned)
                    .or_else(|| self.type_has(type_name, method))
                    .unwrap_or_else(|| format!("give `{type_name}` a `def {method}(...)` with no `self`"));
                self.unusable(Diagnostic::new(message, span).with_help(help), args)
            }
        }
    }

    /// The types written in brackets after a generic function or type: `int` in
    /// `largest[int]`, `str, int` in `Pair[str, int]`.
    fn types_in(&mut self, index: &Expr) -> Vec<Type> {
        // Several types are a tuple of them, starting where the first does; a tuple that starts
        // at its own `(`, as in `loads[(int, Parcel)]`, is one type, as `Expr::as_type` reads it.
        let written = match &index.kind {
            ExprKind::Tuple(items)
                if items.first().is_some_and(|first| first.span.start == index.span.start) =>
            {
                items.iter().map(Expr::as_type).collect::<Option<Vec<_>>>()
            }
            _ => index.as_type().map(|ty| vec![ty]),
        };
        let Some(written) = written else {
            self.error(Diagnostic::new("write types in the brackets, like `[int]`", index.span));
            return Vec::new();
        };
        let types: Vec<Type> = written.iter().map(|ty| self.resolve(ty)).collect();
        // For compilers, since a function's body may be the only thing that uses them.
        self.record(index.span, &Type::Tuple(types.clone()));
        types
    }

    /// Calls a type to build a value: `Enemy(position=p)`, `NotFound(path)`.
    pub(crate) fn construct(&mut self, type_name: &str, args: &[Arg], span: Span) -> Type {
        self.construct_with(type_name, (args, &[]), span)
    }

    /// Builds a value, with the types for the type's parameters that are written in
    /// brackets, as in `Deque[int]()`. The others are worked out from the fields given.
    pub(crate) fn construct_with(&mut self, type_name: &str, given: (&[Arg], &[Type]), span: Span) -> Type {
        let (args, types) = given;
        let Some(info) = self.checker.program.type_info(type_name) else {
            return self.construct_builtin(type_name, None, args, span);
        };
        if !info.def.cases.is_empty() {
            let cases: Vec<String> =
                info.def.cases.iter().map(|case| format!("`{type_name}.{}`", case.name)).collect();
            let what = if info.kind == TypeKind::Enum { "is an enum" } else { "has cases" };
            let diagnostic = Diagnostic::new(format!("`{type_name}` {what}, so pick one of its cases"), span)
                .with_help(format!("write one of {}", cases.join(", ")));
            return self.unusable(diagnostic, args);
        }
        let (fields, generics) = (info.def.fields.clone(), info.def.generics.clone());
        if types.len() > generics.len() {
            let written: Vec<&str> = generics.iter().map(|generic| generic.name.as_str()).collect();
            let message = format!(
                "`{type_name}` takes {} type arguments, but this gives it {}",
                generics.len(),
                types.len()
            );
            let help = if written.is_empty() {
                format!("it's written `{type_name}(...)`, with no type in brackets")
            } else {
                format!("it's written `{type_name}[{}](...)`", written.join(", "))
            };
            self.error(Diagnostic::new(message, span).with_help(help));
        }
        let mut given = Vec::new();
        let mut chosen = Vec::new();
        for (at, generic) in generics.iter().enumerate() {
            let ty = match types.get(at) {
                Some(ty) => ty.clone(),
                None => self.checker.fresh(span, Hole::TypeParam(generic.name.clone())),
            };
            let bounds = generic.bounds.iter().map(|bound| bound.name.clone()).collect();
            chosen.push(Chosen { ty: ty.clone(), bounds });
            given.push((generic.name.clone(), ty));
        }
        let built = match given.as_slice() {
            [] => Type::named(type_name),
            given => Type::Generic(type_name.to_owned(), given.iter().map(|(_, ty)| ty.clone()).collect()),
        };
        self.private_fields_given(type_name, &fields, args, span);
        self.build(&Target { name: type_name, case: None, given }, &fields, args, span);
        self.check_bounds(chosen, span);
        crate::stdlib::construct(self, type_name, args);
        // A value that breaks a `where` rule stops the program, as a bug. One from outside comes in
        // through a load, which fails cleanly: built in its own `deserialize` the compiler or std
        // wrote, breaking a rule is a failure the load passes on. A default for one of its fields,
        // as `gauge = Gauge(level=0)`, is built as anywhere else.
        if self.loading(type_name) && fields.iter().any(|field| field.rule.is_some()) {
            return Type::result(built, Type::named("InvalidValue"));
        }
        built
    }

    /// `Table[Enemy]()` and `SoaList[Particle]()`.
    /// Whether an expression is `list`, `dict` or `set`, the built-in collections.
    /// `list[str]()` and the like, or `array[float, 16]()`, when the name is the builtin's.
    fn made_collection(
        &mut self,
        callee: &Expr,
        (object, index): (&Expr, &Expr),
        args: &[Arg],
        span: Span,
    ) -> Option<Type> {
        let ExprKind::Name(name) = &object.kind else { return None };
        if self.lookup(name).is_some() {
            return None;
        }
        match name.as_str() {
            "list" | "dict" | "set" => Some(self.empty_collection(callee, args, span)),
            "array" | "array.new" => Some(self.filled_array(callee, index, args, span)),
            _ => None,
        }
    }

    /// `list[str]()`, `dict[str, int]()` or `set[int]()`: an empty collection that says its type.
    /// It's written in as `[]`, `{}` or `set()`, with the type known.
    fn empty_collection(&mut self, callee: &Expr, args: &[Arg], span: Span) -> Type {
        let Some(written) = callee.as_type() else {
            self.error(Diagnostic::new("write the types it holds as names, like `list[str]()`", callee.span));
            return Type::Unknown;
        };
        if !args.is_empty() {
            let message =
                format!("`{}()` makes an empty one, so it takes nothing", crate::program::written(&written));
            let filled = match args {
                [Arg { name: None, value, .. }] => Some(value).filter(|value| is_filled(value)),
                _ => None,
            };
            let help = match filled {
                Some(_) => {
                    format!("give the name its type, as `items: {} = ...`", crate::program::written(&written))
                }
                None => "fill it in afterwards, or write the items in `[...]`".to_owned(),
            };
            self.error(Diagnostic::new(message, span).with_help(help));
            let Some(items) = filled else {
                self.ignore_args(args);
                return Type::Unknown;
            };
            let ty = self.resolve(&written);
            self.expr_as(items, &ty);
            return ty;
        }
        let ty = self.resolve(&written);
        if !ty.is_known() {
            return ty;
        }
        ty
    }

    /// `array[float, 16]()`: an array filled with its element's zero. It's written in as
    /// `array.new[float, 16](0.0)`, with the zero checked here like any other expression, and
    /// checked again in that form.
    fn filled_array(&mut self, callee: &Expr, index: &Expr, args: &[Arg], span: Span) -> Type {
        if let ExprKind::Index { object, .. } = &callee.kind
            && let ExprKind::Name(name) = &object.kind
            && name == "array.new"
        {
            let renamed = Expr { kind: ExprKind::Name("array".to_owned()), span: object.span };
            let written = Expr {
                kind: ExprKind::Index { object: Box::new(renamed), index: Box::new(index.clone()) },
                span: callee.span,
            };
            let ty = written.as_type().map_or(Type::Unknown, |written| self.resolve(&written));
            if let (Type::Array(item, _), [zero]) = (&ty, args) {
                let got = self.expr_as(&zero.value, item);
                if !self.checker.fits(item, &got) {
                    self.mismatched("this array's zero", item, &got, zero.value.span);
                }
            }
            return ty;
        }
        let Some(written) = callee.as_type() else {
            self.error(Diagnostic::new("write an array's type like `array[float, 16]()`", callee.span));
            self.ignore_args(args);
            return Type::Unknown;
        };
        if !args.is_empty() {
            let message =
                format!("`{}()` fills it with zeros, so it takes nothing", crate::program::written(&written));
            self.error(
                Diagnostic::new(message, span)
                    .with_help("set the items afterwards, or write them in `[...]` where an array goes"),
            );
            self.ignore_args(args);
            return Type::Unknown;
        }
        let ty = self.resolve(&written);
        let Type::Array(item, _) = &ty else { return ty };
        let item_written = match &index.kind {
            ExprKind::Tuple(parts) => parts.first().unwrap_or(index),
            _ => index,
        };
        let Some(zero) = self.zero_of(item, item_written, callee.span) else {
            let message = format!("{} has no zero to fill an array with", a(item));
            let help = match item.as_ref() {
                Type::Named(name) | Type::Generic(name, _)
                    if self
                        .checker
                        .program
                        .type_info(name)
                        .is_some_and(|info| info.kind == TypeKind::Struct && !info.def.shared) =>
                {
                    format!(
                        "give every field of `{name}` a default, or write the items out: `[first, second, ...]`"
                    )
                }
                _ => "write the items out where the array goes: `[first, second, ...]`".to_owned(),
            };
            self.error(Diagnostic::new(message, span).with_help(help));
            return Type::Unknown;
        };
        self.expr(&zero);
        self.checker.array_zeros.insert((span.start, span.end), zero);
        ty
    }

    /// What an array of `item` starts out holding: 0, 0.0, False, "", None, an array of zeros,
    /// or a struct made with all its defaults. A sized number's is 0, or 0.0 for an `f32`, which
    /// fits where its type goes. It takes the span of the array's type, which is never checked as
    /// an expression, so its type has a place of its own.
    fn zero_of(&mut self, item: &Type, written: &Expr, at: Span) -> Option<Expr> {
        let kind = match item {
            Type::Int => ExprKind::Int(0),
            Type::Sized(num) if !num.is_float() => ExprKind::Int(0),
            Type::Float | Type::Sized(_) => ExprKind::Float(0.0),
            Type::Bool => ExprKind::Bool(false),
            Type::Str => ExprKind::Str(String::new()),
            Type::Optional(_) => ExprKind::None,
            Type::Array(..) => ExprKind::Call { callee: Box::new(written.clone()), args: Vec::new() },
            Type::Named(name) | Type::Generic(name, _) => {
                let info = self.checker.program.type_info(name)?;
                let all_defaults = info.kind == TypeKind::Struct
                    && !info.def.shared
                    && info.def.fields.iter().all(|field| field.default.is_some());
                if !all_defaults {
                    return None;
                }
                ExprKind::Call { callee: Box::new(written.clone()), args: Vec::new() }
            }
            _ => return None,
        };
        Some(Expr { kind, span: at })
    }

    fn construct_builtin(&mut self, type_name: &str, item: Option<&Expr>, args: &[Arg], span: Span) -> Type {
        let has_item = item.is_some();
        let item = match item.map(|item| (item.as_type(), item.span)) {
            Some((Some(written), _)) => self.resolve(&written),
            Some((None, at)) => {
                let message =
                    format!("write the type `{type_name}` holds as a name, like `{type_name}[Enemy]`");
                self.error(Diagnostic::new(message, at));
                Type::Unknown
            }
            None => Type::Unknown,
        };
        let types: Vec<Type> = args.iter().map(|arg| self.arg_value(arg, &[])).collect();
        match (type_name, types.as_slice()) {
            ("Table", []) if has_item => Type::Table(Box::new(item)),
            ("SoaList", []) if has_item => Type::list(item),
            _ => {
                let (message, help) = match type_name {
                    "Table" | "SoaList" => (
                        format!("`{type_name}` is made with its item's type and nothing else"),
                        format!("it's written `{type_name}[T]()`"),
                    ),
                    _ => (
                        format!("`{type_name}` isn't made by calling it"),
                        format!(
                            "{} comes from what makes one, as a `Table`'s `add` gives an `Id`",
                            a_named(type_name)
                        ),
                    ),
                };
                self.error(Diagnostic::new(message, span).with_help(help));
                Type::Unknown
            }
        }
    }

    /// Notes the enum a leading-dot case is of, where nothing says its type and the program can name
    /// only one with it, `.Error` beside the `LogLevel` it never imported. What runs has that enum's
    /// name written in: std's own is imported there, and the dot alone would mean either.
    pub(crate) fn one_enum_meant(&mut self, case: &str, at: Span) {
        if let [owner] = self.checker.program.enums_meant_by_case(case, at).as_slice()
            && self.checker.program.enums_with_case(case, at).len() > 1
        {
            self.checker.cases.insert((at.start, at.end), owner.clone());
        }
    }

    /// A leading-dot case, its name at `at`, where nothing says its type.
    pub(crate) fn dotted_case(&mut self, case: &str, at: Span, args: &[Arg], span: Span) -> Type {
        self.one_enum_meant(case, at);
        self.construct_variant(None, case, args, span)
    }

    /// Builds an enum case, like `.Circle(radius=1.0)` or `Shape.Circle(1.0)`. Without a
    /// type, the case's name has to belong to exactly one enum.
    pub(crate) fn construct_variant(
        &mut self,
        enum_name: Option<&str>,
        case: &str,
        args: &[Arg],
        span: Span,
    ) -> Type {
        self.construct_variant_with(enum_name, case, (args, &[]), span)
    }

    /// `Choice[int].Nothing`: a case with no fields of a generic enum, its parameters' types written
    /// in brackets.
    pub(crate) fn written_case(&mut self, type_name: &str, index: &Expr, case: &str, span: Span) -> Type {
        let types = self.types_in(index);
        self.construct_variant_with(Some(type_name), case, (&[], &types), span)
    }

    /// The same, with the enum's type parameters' types as written, as `Choice[int].Picked(7)`. A
    /// generic enum's case is of the enum with its parameters, each worked out from the case's
    /// arguments or where the case goes when it isn't written, as a generic struct's are.
    pub(crate) fn construct_variant_with(
        &mut self,
        enum_name: Option<&str>,
        case: &str,
        (args, types): (&[Arg], &[Type]),
        span: Span,
    ) -> Type {
        let owners = match enum_name {
            Some(name) => vec![name.to_owned()],
            None => self.checker.program.enums_meant_by_case(case, span),
        };
        let owner = match owners.as_slice() {
            [owner] => owner.clone(),
            [] => {
                let help = self.nearest_case(case);
                return self.unusable(
                    Diagnostic::new(format!("no enum has a case called `{case}`"), span).with_help(help),
                    args,
                );
            }
            several => {
                let choices: Vec<String> = several.iter().map(|owner| format!("`{owner}.{case}`")).collect();
                let diagnostic =
                    Diagnostic::new(format!("more than one enum has a case called `{case}`"), span)
                        .with_help(format!("say which one: {}", choices.join(" or ")));
                return self.unusable(diagnostic, args);
            }
        };
        let (fields, generics) = self
            .checker
            .program
            .type_info(&owner)
            .map(|info| {
                let fields = info.def.cases.iter().find(|c| c.name == case).map(|c| c.fields.clone());
                (fields.unwrap_or_default(), info.def.generics.clone())
            })
            .unwrap_or_default();
        let mut given = Vec::new();
        let mut chosen = Vec::new();
        for (at, generic) in generics.iter().enumerate() {
            let ty = match types.get(at) {
                Some(ty) => ty.clone(),
                None => self.checker.fresh(span, Hole::TypeParam(generic.name.clone())),
            };
            let bounds = generic.bounds.iter().map(|bound| bound.name.clone()).collect();
            chosen.push(Chosen { ty: ty.clone(), bounds });
            given.push((generic.name.clone(), ty));
        }
        let built = match given.as_slice() {
            [] => Type::Named(owner.clone()),
            given => Type::Generic(owner.clone(), given.iter().map(|(_, ty)| ty.clone()).collect()),
        };
        self.build(&Target { name: &owner, case: Some(case), given }, &fields, args, span);
        self.check_bounds(chosen, span);
        built
    }

    /// Building a type from outside its file when one of its `_` fields has no default, which
    /// only code in its file can set: it's built through one of its named constructors.
    fn built_elsewhere(&self, type_name: &str, field: &str, span: Span) -> Diagnostic {
        let message = format!(
            "`{type_name}` is built through its named constructors: only code in its file can set `{field}`"
        );
        let named: Vec<String> = self
            .checker
            .program
            .type_info(type_name)
            .map(|info| {
                crate::privacy::named_constructors(&info.def)
                    .iter()
                    .map(|name| format!("`{type_name}.{name}(...)`"))
                    .collect()
            })
            .unwrap_or_default();
        let help = if named.is_empty() {
            format!("`{field}` has no default, and `{type_name}` has no named constructor yet")
        } else {
            format!("use {}", named.join(" or "))
        };
        Diagnostic::new(message, span).with_help(help)
    }

    /// Whether this is the `deserialize` of `type_name` that the compiler or the standard library
    /// wrote: a load, where a value that breaks a `where` rule fails the load rather than stopping
    /// the program.
    fn loading(&self, type_name: &str) -> bool {
        self.key.strip_suffix(".deserialize") == Some(type_name)
            && self.checker.program.functions.get(&self.key).is_some_and(|entry| entry.def.span.in_prelude())
    }

    /// Matches arguments to fields, positionally and by name.
    fn build(&mut self, target: &Target<'_>, fields: &[Field], args: &[Arg], span: Span) {
        let Target { name: type_name, case, .. } = *target;
        if self.checker.program.type_info(type_name).is_some_and(|info| !info.prelude) {
            let values: Vec<&Expr> = args.iter().map(|arg| &arg.value).collect();
            self.note_handed(crate::holds::To::Type(type_name.to_owned()), span, &values);
        }
        let display = case.map_or_else(|| type_name.to_owned(), |case| format!("{type_name}.{case}"));
        let mut given = vec![false; fields.len()];
        let mut unmatched_args = false;
        // From outside the type, its automatic constructor sets only its public fields, so
        // values given by position go to those.
        let outside = !self.inside(type_name, span);
        let settable: Vec<usize> = (0..fields.len())
            .filter(|&at| !(outside && fields.get(at).is_some_and(|field| field.name.starts_with('_'))))
            .collect();
        for (position, arg) in args.iter().enumerate() {
            let at = match &arg.name {
                Some(name) => fields.iter().position(|field| &field.name == name),
                None => settable.get(position).copied(),
            };
            // A value given by position that skips a `_` field is written in by its field's name,
            // so what runs the program puts it where the check did.
            if arg.name.is_none()
                && at != Some(position)
                && let Some(field) = at.and_then(|at| fields.get(at))
            {
                self.checker
                    .field_args
                    .insert((arg.value.span.start, arg.value.span.end), field.name.clone());
            }
            let expected = at
                .and_then(|at| fields.get(at))
                .map(|field| self.checker.field_type(type_name, case, &field.name).substitute(&target.given));
            // An arrow function takes its parameters' types from the field it's given for.
            let takes = expected.as_ref().map(|ty| self.checker.settled(ty).without_none());
            let takes = match takes.as_ref().and_then(Type::arrow_member) {
                Some(Type::Arrow(params, _)) => params,
                _ => Vec::new(),
            };
            let mut ty = self.arg_as(arg, &takes, expected.as_ref());
            if self.needs_a_value(&format!("`{display}` would hold"), &arg.value) {
                ty = Type::Unknown;
            }
            if arg.is_mut {
                let message = "building a value doesn't change its arguments, so don't pass `ref`";
                self.error(Diagnostic::new(message, arg.value.span).with_help("take `ref` off the argument"));
            }
            let Some((field, slot)) = at.and_then(|at| fields.get(at).zip(given.get_mut(at))) else {
                let names: Vec<&str> = settable
                    .iter()
                    .filter_map(|&at| fields.get(at))
                    .map(|field| field.name.as_str())
                    .collect();
                let mut problem = unmatched(&display, ("field", "value"), &names, arg);
                // `Deque(jobs)`, Python's way to make one from a list.
                if names.is_empty() && self.checker.program.method(type_name, "of").is_some() {
                    let help = format!("write `{display}.of(items)` for one made from a list");
                    problem = problem.with_help(help);
                }
                self.error(problem);
                unmatched_args = true;
                continue;
            };
            if *slot {
                self.error(given_twice("this field", &field.name, arg));
            }
            *slot = true;
            let expected = expected.unwrap_or(Type::Unknown);
            if !self.checker.fits(&expected, &ty) {
                let expected = self.checker.settled(&expected);
                self.mismatched(&format!("`{}`", field.name), &expected, &ty, arg.value.span);
            }
        }
        for (field, given) in fields.iter().zip(given) {
            if !given && field.default.is_none() && !unmatched_args {
                let problem = if outside && field.name.starts_with('_') {
                    self.built_elsewhere(type_name, &field.name, span)
                } else {
                    let asked = case.filter(|_| args.is_empty());
                    let own = Type::Named(type_name.to_owned());
                    let never_ends =
                        case.is_none() && self.checker.field_type(type_name, case, &field.name) == own;
                    left_out(&display, &field.name, (asked, fields.len()), never_ends, span)
                };
                self.error(problem);
            }
        }
    }
}

/// An argument for a parameter or field, `what`, that has one already.
fn given_twice(what: &str, name: &str, arg: &Arg) -> Diagnostic {
    Diagnostic::new(format!("{what} is given twice"), arg.value.span)
        .with_help(format!("keep one `{name}=...` and take the other out"))
}

/// How many type parameters can be written in brackets: the program's own, not the ones it has
/// for parameters typed by an interface.
fn written_generics(generics: &[Generic]) -> usize {
    generics.iter().filter(|generic| !generic.is_hidden()).count()
}

/// An argument that matches no parameter or field. `nouns` names what's being matched and
/// what's being passed, like `("parameter", "argument")`.
fn unmatched(owner: &str, nouns: (&str, &str), names: &[&str], arg: &Arg) -> Diagnostic {
    let (matched, passed) = nouns;
    let listed: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    let help = if listed.is_empty() {
        format!("`{owner}` takes no {passed}s")
    } else {
        format!("`{owner}` takes {}", listed.join(", "))
    };
    let message = match &arg.name {
        Some(name) => format!("`{owner}` has no {matched} called `{name}`"),
        None => {
            format!("`{owner}` takes {} {passed}{}", names.len(), if names.len() == 1 { "" } else { "s" })
        }
    };
    Diagnostic::new(message, arg.value.span).with_help(help)
}

/// A default as a literal, so a negative number needs no types to read.
fn plain_default(default: &Expr) -> Expr {
    let kind = match &default.kind {
        ExprKind::Unary { op: UnaryOp::Neg, expr } => match expr.kind {
            ExprKind::Int(value) => ExprKind::Int(value.wrapping_neg()),
            ExprKind::Float(value) => ExprKind::Float(-value),
            _ => default.kind.clone(),
        },
        other => other.clone(),
    };
    Expr { kind, span: default.span }
}

/// A parameter of something called by value, whose type doesn't name its parameters.
fn argument_param(at: usize, ty: Type) -> ParamType {
    ParamType { name: format!("argument {}", at + 1), ty, is_mut: false, default: None }
}

/// Whether a type is a builtin one that no function goes in, or that or `None`.
fn is_plain(ty: &Type) -> bool {
    matches!(
        ty.clone().without_none(),
        Type::Bool
            | Type::Int
            | Type::Float
            | Type::Sized(_)
            | Type::Str
            | Type::LiteralStr
            | Type::Bytes
            | Type::List(_)
            | Type::Array(..)
            | Type::Set(_)
            | Type::Dict(..)
            | Type::Tuple(_)
    )
}

/// A call that leaves out an argument with no default, which takes `wanted`.
fn missing_argument(function: &str, name: &str, wanted: &str, unnamed: bool, span: Span) -> Diagnostic {
    if unnamed {
        return Diagnostic::new(format!("{function} is missing its {name}"), span)
            .with_help(format!("pass it {wanted}"));
    }
    Diagnostic::new(format!("`{function}` is missing its `{name}` argument"), span)
        .with_help(format!("pass it, as `{name}=` and {wanted}"))
}

/// Whether a parameter is one of a function held as a value, which has no names for them.
fn unnamed(param: &ParamType) -> bool {
    param.name.contains(' ')
}

/// What a method called on a union is, as a `with` source.
enum UnionSource {
    /// Not a `with` source.
    NotOne,
    /// One written in once for each member.
    Dispatched(crate::union_sources::Dispatch),
    /// One that can't be, which is said.
    Refused,
}

/// Whether `method` is a channel's `send`, which puts what it's given where another task takes it.
fn sends(ty: &Type, method: &str) -> bool {
    method == "send"
        && ty.type_name().is_some_and(|name| matches!(name.rsplit('.').next(), Some("Channel" | "Sender")))
}

/// The methods the language gives every error that doesn't write its own.
pub const FAILURE_METHODS: [&str; 4] = ["message", "notes", "add_note", "with_note"];

/// Whether a method is one the language gives every error that doesn't write its own.
pub(crate) fn is_errors_own(method: &str) -> bool {
    FAILURE_METHODS.contains(&method)
}

/// The list a `t"..."` holds its values in, in the call the parser writes one as: an argument that
/// has no source of its own, so its callee stands where the whole string does.
fn template_values<'a>(callee: &Expr, args: &'a [Arg]) -> Option<&'a Expr> {
    let named = |name: &str| args.iter().find(|arg| arg.name.as_deref() == Some(name)).map(|arg| &arg.value);
    let values = named("values").filter(|_| named("format_specs").is_some())?;
    (matches!(&callee.kind, ExprKind::Name(name) if name == "Template")
        && values.span.start == callee.span.start)
        .then_some(values)
}

/// An argument given by place for a parameter with a default, which is passed by name: said with
/// the argument, as `times=3`, with the change that names it.
fn passed_by_name(name: &str, given: &Expr) -> Diagnostic {
    let shown = fennec_syntax::short_text(given).unwrap_or_else(|| "...".to_owned());
    let start = Span { start: given.span.start, end: given.span.start };
    Diagnostic::new(format!("`{name}` has a default, so it's passed by name"), given.span)
        .with_help(format!("write `{name}={shown}`"))
        .with_hint(format!("write `{name}=` before it"), start, format!("{name}="))
}

/// A field left out where `shown` is made. A case written with no brackets, as in
/// `effect is Effect.Haste` or `effect == .Haste`, asks which case it is, so `asked` has that case.
/// `never_ends` is whether the field holds another of the same, as `next` in a `struct Node:` with a
/// `next: Node`, which no program can make one of.
fn left_out(
    shown: &str,
    field: &str,
    (asked, fields): (Option<&str>, usize),
    never_ends: bool,
    span: Span,
) -> Diagnostic {
    let pass = format!("pass it, like `{shown}({field}=...)`");
    let help = match asked {
        _ if never_ends => format!(
            "a `{shown}` that always holds another never ends: write its type as `{shown}?`, and pass `None` for the last"
        ),
        Some(case) => {
            let fields = vec!["_"; fields].join(", ");
            format!("{pass}; to ask whether a value is one, `match` it, with `case .{case}({fields}):`")
        }
        None => pass,
    };
    Diagnostic::new(format!("`{shown}` needs a value for `{field}`"), span).with_help(help)
}

/// The operator a type's method by `key` is, as `+` for `Vec.+`.
fn operator_of(key: &str) -> &str {
    let written = key.split(crate::extend::OTHER_RIGHT).next().unwrap_or(key);
    written.rsplit('.').next().unwrap_or(written)
}

/// Whether an expression is a list, a dict or a set with its items written out.
fn is_filled(expr: &Expr) -> bool {
    matches!(expr.kind, ExprKind::List(_) | ExprKind::Dict(_) | ExprKind::Set(_))
}
