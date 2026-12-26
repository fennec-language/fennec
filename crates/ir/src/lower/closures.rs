//! Arrow functions, nested functions and functions as values. Each is lifted to a function
//! of its own, whose first parameters are what it captures. Capturing copies, when the
//! closure is made, so it sees the values as they were then.

use std::collections::HashMap;

use fennec_check::Type;
use fennec_syntax::{Arg, Expr, ExprKind, FnDef, Span, visit};

use super::generics::FunctionInstance;
use super::{Lowered, Lowering, Tail, reachable};
use crate::{Function, InstKind, LocalId, Operand};

/// What a closure captures: a local of the function making it, under its name.
type Captures = Vec<(String, LocalId)>;

impl Lowering<'_> {
    /// The locals an arrow function or nested function reads from here, in the order it
    /// first names them. For a nested function it calls by name, those are what that one captures.
    pub(super) fn captures(&self, mut names: Vec<String>, own: &[&str]) -> Captures {
        let mut found: Captures = Vec::new();
        for name in names.drain(..) {
            if own.contains(&name.as_str()) {
                continue;
            }
            let read = match self.nested_named(&name) {
                Some(nested) => nested.captures.clone(),
                None => vec![name],
            };
            for name in read {
                if let Some(local) = self.lookup(&name)
                    && !found.iter().any(|(seen, _)| *seen == name)
                {
                    found.push((name, local));
                }
            }
        }
        found
    }

    /// What a `lock` around here holds, copied for a function written inside it: `held.count` in
    /// one reads a copy of `held` made now, where it's written, as it does any name around it. Its
    /// own read would take the lock again, which is held here, and later may hold something else.
    /// `each` goes over the function's expressions, and this gives a scope naming the copies.
    fn lock_copies(
        &mut self,
        each: impl FnOnce(&mut dyn FnMut(&mut Expr)),
    ) -> Lowered<HashMap<String, LocalId>> {
        let mut read: Vec<(String, LocalId, Span)> = Vec::new();
        each(&mut |seen| {
            let ExprKind::Attr { object, name, optional: false } = &seen.kind else { return };
            let ExprKind::Name(handle) = &object.kind else { return };
            let Some(local) = self.lookup(handle).filter(|local| self.locked.contains(local)) else {
                return;
            };
            let Some(held) = fennec_check::held_name(handle).filter(|_| name == "value") else { return };
            let held = held.to_owned();
            seen.kind = ExprKind::Name(held.clone());
            if !read.iter().any(|(before, ..)| *before == held) {
                read.push((held, local, seen.span));
            }
        });
        let mut copies = HashMap::new();
        for (held, handle, span) in read {
            let Type::Named(owner) = self.local_type(handle) else {
                return Err(format!("`{held}` isn't a lock's"));
            };
            let field = self.struct_fields(&owner)?.into_iter().find(|(name, _)| name == "value");
            let (field, ty) = field.ok_or_else(|| format!("`{owner}` has no `value`"))?;
            let dest = self.temporary(ty);
            self.emit(InstKind::GetField { dest, object: Operand::Local(handle), field }, span);
            copies.insert(held, dest);
        }
        Ok(copies)
    }

    /// The names a function written here reads, and what it captures for them: `each` goes over its
    /// expressions, and `own` are its parameters.
    fn captured(
        &mut self,
        own: &[&str],
        mut each: impl FnMut(&mut dyn FnMut(&mut Expr)),
    ) -> Lowered<(Vec<String>, Captures)> {
        let copies = self.lock_copies(&mut each)?;
        let mut names = Vec::new();
        each(&mut |seen| {
            if let ExprKind::Name(name) = &seen.kind {
                names.push(name.clone());
            }
        });
        self.scopes.push(copies);
        let captures = self.captures(names.clone(), own);
        self.scopes.pop();
        Ok((names, captures))
    }

    /// A closure of `function` over what it captures, as a value of type `ty`.
    pub(super) fn make_closure(
        &mut self,
        function: String,
        captures: &Captures,
        ty: Type,
        span: Span,
    ) -> LocalId {
        let dest = self.temporary(ty);
        let captures = captures.iter().map(|(_, local)| Operand::Local(*local)).collect();
        self.emit(InstKind::MakeClosure { dest, function, captures }, span);
        dest
    }

    /// `(x) => body`.
    /// `changes` says whoever calls it gets its first parameter back, changed.
    pub(super) fn arrow(
        &mut self,
        expr: &Expr,
        params: &[String],
        body: &Expr,
        changes: bool,
    ) -> Lowered<Operand> {
        let ty = self.ty(expr)?;
        let Type::Arrow(types, returns) = &ty else {
            return Err("an arrow function has another type".to_owned());
        };
        let mut written = body.clone();
        let own: Vec<&str> = params.iter().map(String::as_str).collect();
        let (_, captures) = self.captured(&own, |change| visit::in_expr(&mut written, change))?;
        let key = self.lifted_name("arrow");
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.clone(), subst: self.subst.clone() };
        let mut lifted = self.lifting(&instance, *returns.clone());
        for (name, local) in &captures {
            lifted.declare(name, self.local_type(*local));
        }
        for (param, ty) in params.iter().zip(types) {
            lifted.declare(param, ty.clone());
        }
        lifted.scopes.push(HashMap::new());
        let nothing = matches!(
            lifted.type_at(body.span),
            Some(Type::Unit) if gives_none(returns)
        );
        let drops = nothing || **returns == Type::Unit;
        lifted.tail_expr(&written, if drops { Tail::Drop } else { Tail::Return })?;
        if nothing {
            lifted.return_none(expr.span)?;
        }
        lifted.end_function(expr.span)?;
        let count = captures.len() + params.len();
        let mut_params = if changes { vec![captures.len()] } else { Vec::new() };
        self.lifted.extend(lifted.finished(count, mut_params));
        Ok(Operand::Local(self.make_closure(key, &captures, ty, expr.span)))
    }

    /// `def inner(...)` inside a function: its name holds a closure from here on.
    pub(super) fn nested(&mut self, def: &FnDef, span: Span) -> Lowered<()> {
        // Its signature is by the name it was checked with, which `own_apart` may have changed.
        let checked = fennec_syntax::sight::checked_as(&def.name);
        let key = self.nested_name(checked);
        // Two by one name in one function, in blocks of their own, are checked by keys of their own.
        let base = match self.body.name(def.span, checked) {
            Some(Type::Function(key)) => key.clone(),
            _ => format!("{}.{checked}", self.base),
        };
        let context = self.context;
        let raw = context.signatures.get(&base).ok_or("a nested function has no signature")?;
        let signature = context.instantiate(raw, &self.subst);
        if signature.params.iter().any(|param| param.is_mut) {
            return self.nested_by_name(def, (key, base), &signature.params, span);
        }
        let params = signature.params.iter().map(|param| param.ty.clone()).collect();
        let ty = Type::Arrow(params, Box::new(signature.returns.clone()));
        if !context.holds(&ty) {
            return Err("a nested function takes what the IR doesn't hold".to_owned());
        }
        let mut written = def.clone();
        let mut own: Vec<&str> = signature.params.iter().map(|param| param.name.as_str()).collect();
        own.push(def.name.as_str());
        let (names, captures) = self.captured(&own, |change| visit::in_function(&mut written, change))?;
        let mentions_itself = names.contains(&def.name);
        let held: Vec<(String, Type)> =
            captures.iter().map(|(name, local)| (name.clone(), self.local_type(*local))).collect();
        let itself = mentions_itself.then_some(&ty);
        let instance = FunctionInstance { base, name: key.clone(), subst: self.subst.clone() };
        let around = Around { held: &held, itself, by_name: &self.nested_direct };
        let made = Lowering::function(&instance, &written, context, around)?;
        self.lifted.extend(made);
        let closure = self.make_closure(key, &captures, ty.clone(), span);
        let local = self.declare(&def.name, ty);
        self.emit(InstKind::Copy { dest: local, value: Operand::Local(closure) }, span);
        Ok(())
    }

    /// A nested function's name in the IR: `main.job`, and `main.job#1` when it's lowered again, as
    /// one in the body of a loop is for each `yield` of what it goes over.
    fn nested_name(&self, name: &str) -> String {
        let key = format!("{}.{name}", self.name);
        let again = format!("{key}#");
        let before =
            self.lifted.iter().filter(|each| each.name == key || each.name.starts_with(&again)).count();
        if before == 0 { key } else { format!("{again}{before}") }
    }

    /// A nested function with a `ref` parameter: a closure's type can't say which parameters
    /// it changes, so it's lifted as any nested function is, what it captures first, and called by
    /// its name, as a function at the top is, with what it changes put back after (#2935).
    fn nested_by_name(
        &mut self,
        def: &FnDef,
        (key, base): (String, String),
        params: &[fennec_check::ParamType],
        span: Span,
    ) -> Lowered<()> {
        let mut written = def.clone();
        let own: Vec<&str> = params.iter().map(|param| param.name.as_str()).collect();
        let (_, captures) = self.captured(&own, |change| visit::in_function(&mut written, change))?;
        let held: Vec<(String, Type)> =
            captures.iter().map(|(name, local)| (name.clone(), self.local_type(*local))).collect();
        // What it captures comes first, as parameters no call names.
        let taken = held.iter().map(|(name, ty)| fennec_check::ParamType {
            name: format!("\0{name}"),
            ty: ty.clone(),
            is_mut: false,
            default: None,
        });
        let params = taken.chain(params.iter().cloned()).collect();
        let nested = NestedDirect {
            name: def.name.clone(),
            captures: captures.iter().map(|(name, _)| format!("\0{key}\0{name}")).collect(),
            key: key.clone(),
            params,
        };
        // It holds its own copy of each, as a closure does, from where it's written: what a `with`
        // source changes after its `lend` comes after a function its caller's block holds.
        let locals: Vec<LocalId> = captures
            .iter()
            .map(|(_, local)| {
                let own = self.temporary(self.local_type(*local));
                self.emit(InstKind::Copy { dest: own, value: Operand::Local(*local) }, span);
                own
            })
            .collect();
        self.name_captures(&nested, &locals);
        self.nested_direct.push(nested);
        // It's among them for its own body too, which may call it.
        let around = Around { held: &held, itself: None, by_name: &self.nested_direct };
        let instance = FunctionInstance { base, name: key, subst: self.subst.clone() };
        let made = Lowering::function(&instance, &written, self.context, around)?;
        self.lifted.extend(made);
        Ok(())
    }

    /// Gives what `nested` captures the names a call to it reads them by here, whatever else takes
    /// the names they were written with.
    pub(super) fn name_captures(&mut self, nested: &NestedDirect, locals: &[LocalId]) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.extend(nested.captures.iter().cloned().zip(locals.iter().copied()));
        }
    }

    /// The nested function with a `ref` parameter that a call names, if it's one: not a name a
    /// local has taken since.
    pub(super) fn nested_called(&self, callee: &Expr) -> Option<NestedDirect> {
        let ExprKind::Name(name) = &callee.kind else { return None };
        self.nested_named(name).cloned()
    }

    fn nested_named(&self, name: &str) -> Option<&NestedDirect> {
        if self.lookup(name).is_some() {
            return None;
        }
        self.nested_direct.iter().rev().find(|nested| nested.name == name)
    }

    /// A call to a nested function with a `ref` parameter, by its name: what it captures, then
    /// its arguments in the order they're written, each where its parameter is, as a call to a
    /// function at the top makes them; and what it changes is put back after.
    pub(super) fn call_nested(
        &mut self,
        nested: &NestedDirect,
        args: &[Arg],
        keep: Option<Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        let mut reads = super::order::Reads::default();
        for name in &nested.captures {
            let local =
                self.lookup(name).ok_or("a nested function is called out of sight of what it reads")?;
            reads.add(self, Operand::Local(local));
        }
        let first = nested.captures.len();
        let args = super::calls::with_defaults(args, &nested.params, first);
        let mut values: Vec<Option<Operand>> = vec![None; nested.params.len()];
        let mut write_backs = Vec::new();
        let receiver = (nested.key.as_str(), true, first, reads, None);
        self.direct_args(receiver, &nested.params, &args, (&mut values, &mut write_backs), span)?;
        let values: Option<Vec<Operand>> = values.into_iter().collect();
        let args = values.ok_or("a parameter of a nested function has no argument")?;
        let dest = keep.filter(|ty| *ty != Type::Unit).map(|ty| self.temporary(ty));
        self.emit(InstKind::Call { dest, function: nested.key.clone(), args }, span);
        self.write_back(write_backs, span)?;
        Ok(dest)
    }

    /// Inside a nested function that names itself, its name holds a closure of itself.
    pub(super) fn bind_itself(&mut self, key: &str, name: &str, ty: &Type, count: usize, span: Span) {
        let captures = (0..count).map(|at| Operand::Local(LocalId(at))).collect();
        let dest = self.declare(name, ty.clone());
        self.emit(InstKind::MakeClosure { dest, function: key.to_owned(), captures }, span);
    }

    /// A function named as a value.
    pub(super) fn function_value(&mut self, key: &str, expr: &Expr) -> Lowered<Operand> {
        let ty = self
            .context
            .arrow_of(key)
            .ok_or_else(|| format!("it passes `{key}`, which takes what the IR doesn't hold"))?;
        // One that takes or gives a generic type is lowered as a copy, as a call to it asks for.
        let raw = self.context.signatures.get(key);
        let function = if raw.is_some_and(super::generics::is_generic) {
            self.resolve(key, &[], None).ok_or_else(|| self.unresolved(key))?.0
        } else {
            key.to_owned()
        };
        Ok(Operand::Local(self.make_closure(function, &Vec::new(), ty, expr.span)))
    }

    /// A type as a value of it is held: a function named is its closure.
    pub(super) fn as_closure(&self, ty: Type) -> Option<Type> {
        match ty {
            Type::Function(key) => self.context.arrow_of(&key),
            held => Some(held),
        }
    }

    /// The type of a callee that's a value rather than a function by name.
    pub(super) fn closure_callee(&self, callee: &Expr) -> Option<Type> {
        let ty = match &callee.kind {
            // An optional closure known not to be `None` here is read as the closure, and so is a
            // union a `match` or an `is` narrowed to its function member.
            ExprKind::Name(name) => match self.lookup(name).map(|local| self.local_type(local)) {
                Some(Type::Optional(_) | Type::Union(_)) => self.as_closure(self.type_at(callee.span)?)?,
                Some(held) => held,
                // One kept in a constant, as `DOUBLE: (int) -> int = item => item * 2`.
                None if self.context.constants.contains_key(name.as_str()) => {
                    self.as_closure(self.type_at(callee.span)?)?
                }
                None => return None,
            },
            // One named through what declares it, as `tools.walk(5)`, is called by name, and a field
            // that holds one is a closure.
            ExprKind::Attr { .. } => self.type_at(callee.span)?,
            // A function taken from a list or a dict, as `steps[0](5)`, picked by a condition, as
            // `(walk if tired else run)(5)`, or given back by a call, as `make()(5)`, is typed as
            // the function it may be, which is called as a closure of its arrow's type.
            _ => self.as_closure(self.type_at(callee.span)?)?,
        };
        matches!(ty, Type::Arrow(..)).then_some(ty)
    }

    /// A closure where one of another type goes, which the checker has shown fits: it takes what
    /// the other takes, and what it gives back fits what the other gives, as an `Answer` where
    /// `(int) -> Answer?` goes. It's held by a closure of the wanted type, which hands on what
    /// it's given, calls it, and makes what it gives back fit.
    pub(super) fn fitted_closure(
        &mut self,
        value: Operand,
        from: &Type,
        to: &Type,
        span: Span,
    ) -> Lowered<Operand> {
        let (Type::Arrow(held, gives), Type::Arrow(wanted, returns)) = (from, to) else {
            return Err(format!("it gives {from} where {to} goes"));
        };
        // Numbered among this function's, as its arrows are, so text added above it renames nothing.
        let prefix = format!("{}.fitted#", self.name);
        let number = self.lifted.iter().filter(|function| function.name.starts_with(&prefix)).count();
        let key = format!("{prefix}{number}");
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.clone(), subst: self.subst.clone() };
        let mut lifted = self.lifting(&instance, *returns.clone());
        // No name a program can write, so nothing it's handed is hidden by one.
        let closure = lifted.declare("\0fitted", from.clone());
        let mut args = Vec::with_capacity(wanted.len());
        for (at, (wanted, held)) in wanted.iter().zip(held).enumerate() {
            let handed = lifted.declare(&format!("\0handed {at}"), wanted.clone());
            args.push(lifted.coerce(Operand::Local(handed), held, span)?);
        }
        lifted.scopes.push(HashMap::new());
        let dest = (**gives != Type::Unit).then(|| lifted.temporary(*gives.clone()));
        lifted.emit(InstKind::CallClosure { dest, closure: Operand::Local(closure), args }, span);
        match dest {
            // A generic's `() -> T` given back where its caller has one that gives nothing.
            Some(_) if **returns == Type::Unit => lifted.end_function(span)?,
            Some(back) => {
                let fitted = lifted.coerce(Operand::Local(back), returns, span)?;
                lifted.leave(Some(fitted), span)?;
            }
            None if gives_none(returns) => lifted.return_none(span)?,
            None => lifted.end_function(span)?,
        }
        self.lifted.extend(lifted.finished(1 + wanted.len(), Vec::new()));
        // What's captured is a local: a function named where a closure goes is one already.
        let held = match value {
            Operand::Local(local) => local,
            other => {
                let local = self.temporary(from.clone());
                self.emit(InstKind::Copy { dest: local, value: other }, span);
                local
            }
        };
        let captures = vec![("\0fitted".to_owned(), held)];
        Ok(Operand::Local(self.make_closure(key, &captures, to.clone(), span)))
    }

    /// Leaves a function that gives back `None` with it, where what it ran gave nothing.
    fn return_none(&mut self, span: Span) -> Lowered<()> {
        if !self.is_open() {
            return Ok(());
        }
        let returns = self.returns.clone();
        let value = self.coerce(Operand::None, &returns, span)?;
        self.leave(Some(value), span)
    }

    /// An argument where a parameter of type `wanted` goes. An arrow function written right
    /// there, giving back something narrower than the parameter's does, is lowered as giving the
    /// wider thing, so it's the closure wanted with nothing between: what its body gives is made
    /// to fit as it leaves.
    pub(super) fn expr_where(&mut self, expr: &Expr, wanted: &Type) -> Lowered<Operand> {
        let own = self.type_at(expr.span).and_then(|ty| self.held(&ty));
        let retype = matches!(expr.kind, ExprKind::Lambda { .. })
            && matches!(
                (&own, wanted),
                (Some(Type::Arrow(held, gives)), Type::Arrow(params, returns))
                    if held == params && gives != returns
                        && (**gives != Type::Unit || gives_none(returns))
            )
            && self.context.holds(wanted);
        if !retype {
            return self.expr(expr);
        }
        self.retyped.push((expr.span, wanted.clone()));
        let lowered = self.expr(expr);
        self.retyped.pop();
        lowered
    }

    /// A call to a closure. A closure's type has no names, but a nested function's call may name
    /// its arguments, as `scaled(5, by=3)`: each runs in the order it's written and lands in the
    /// parameter it names, by the nested function's signature.
    pub(super) fn call_closure(
        &mut self,
        callee: &Expr,
        ty: &Type,
        args: &[Arg],
        keep: Option<Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        let Type::Arrow(params, _) = ty else {
            return Err("it calls something other than a function".to_owned());
        };
        let slots = self.closure_slots(callee, args, params.len())?;
        // The function called is read first, then its arguments, left to right.
        let mut reads = super::order::Reads::default();
        let closure = self.expr(callee)?;
        reads.add(self, closure);
        for (arg, at) in args.iter().zip(&slots) {
            // A nested function with a `ref` parameter is called by its name (`call_nested`), and
            // a closure's type takes none, so nothing passes one here.
            if arg.is_mut {
                return Err("its call to a closure passes an argument with `ref`".to_owned());
            }
            let param = params.get(*at).ok_or("an argument to a closure matches no parameter")?;
            let value = self.expr_where(&arg.value, param)?;
            let value = self.coerce(value, param, arg.value.span)?;
            reads.add(self, value);
        }
        let mut read = reads.finish(self, span).into_iter();
        let closure = read.next().ok_or("its call to a closure lost the closure")?;
        let mut values: Vec<Option<Operand>> = vec![None; params.len()];
        for (at, value) in slots.into_iter().zip(read) {
            if let Some(slot) = values.get_mut(at) {
                *slot = Some(value);
            }
        }
        let values = values
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or("its call to a closure leaves a parameter without a value")?;
        let dest = keep.filter(|ty| *ty != Type::Unit).map(|ty| self.temporary(ty));
        self.emit(InstKind::CallClosure { dest, closure, args: values }, span);
        Ok(dest)
    }

    /// The parameter each of a closure call's arguments lands in: in order, or, for one that names
    /// it, the nested function's parameter of that name, which the checker typed the callee as.
    fn closure_slots(&self, callee: &Expr, args: &[Arg], count: usize) -> Lowered<Vec<usize>> {
        if args.iter().all(|arg| arg.name.is_none()) {
            return Ok((0..args.len()).collect());
        }
        let Some(Type::Function(key)) = self.type_at(callee.span) else {
            return Err("its call to a closure names an argument, and it isn't a nested function".to_owned());
        };
        let signature = self.context.signatures.get(&key).ok_or("a nested function has no signature")?;
        let names: Vec<&str> = signature.params.iter().map(|param| param.name.as_str()).collect();
        if names.len() != count {
            return Err("a nested function takes other parameters than its closure".to_owned());
        }
        args.iter()
            .enumerate()
            .map(|(position, arg)| match &arg.name {
                Some(name) => names.iter().position(|param| param == name).ok_or_else(|| {
                    format!("its call to a closure names `{name}`, which it has no parameter for")
                }),
                None => Ok(position),
            })
            .collect()
    }

    /// The finished function, and those lifted out of it. `params` counts its leading
    /// locals that are parameters.
    pub(super) fn finished(self, params: usize, mut_params: Vec<usize>) -> Vec<Function> {
        let mut functions = vec![Function {
            name: self.name.clone(),
            params,
            mut_params,
            returns: self.returns,
            locals: self.locals,
            blocks: reachable(self.blocks),
            counts: self.counts,
            places: self.places,
        }];
        functions.extend(self.lifted);
        functions
    }
}

/// A nested function with a `ref` parameter, called by its name: the function lifted for it,
/// what it captures, and its parameters, those it captures first. What it captures is by names of
/// its own (`name_captures`), which a function written after it captures in turn to call it.
#[derive(Clone)]
pub(super) struct NestedDirect {
    name: String,
    pub(super) key: String,
    captures: Vec<String>,
    params: Vec<fennec_check::ParamType>,
}

/// What's around a nested function being lifted, which a function at the top has none of.
#[derive(Clone, Copy, Default)]
pub(super) struct Around<'n> {
    /// What it captures, its first parameters.
    pub(super) held: &'n [(String, Type)],
    /// Its own type, where it names itself and a closure can hold it.
    pub(super) itself: Option<&'n Type>,
    /// The nested functions called by name that are in sight there.
    pub(super) by_name: &'n [NestedDirect],
}

/// Whether a function gives back `None`, or that or a failure: what one that gives nothing is
/// made to give where a generic's `() -> T` goes.
fn gives_none(returns: &Type) -> bool {
    match returns {
        Type::Result(ok, _) => **ok == Type::None,
        returns => *returns == Type::None,
    }
}
