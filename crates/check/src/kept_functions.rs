//! A `shared` value can't store a function that captures a `shared` value. The function holds what
//! it captures, so one stored in the value it captures holds the value that holds it, and neither
//! is ever freed.
//!
//! A function value's type doesn't say what it captures, so this follows each function that
//! captures one, an arrow function or a nested `def`, to every place it may go: the names it's
//! given to, the parameters it's passed for, what a function gives back and lends, and what's built
//! with it. One that may reach a place inside a `shared` value is refused, where it's stored, or
//! where it's passed to the function that stores it.
//!
//! What a name holds is followed whole, however it's reached and whatever line it's on: a list
//! given one such function may give it back anywhere the list is read. A function called through a
//! function value could be any that's used as a value, so what those take and give back is followed
//! together. Only a program with a `shared` value that can hold a function is looked at.

use std::collections::{BTreeMap, BTreeSet};

use fennec_syntax::read::{children, stmt_exprs};
use fennec_syntax::{Arg, Diagnostic, Expr, ExprKind, FnDef, Pattern, Span, Stmt, StmtKind, WithName};

use crate::checker::Checker;
use crate::types::Type;

/// Somewhere a function value may be.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    /// A name, by the key of the function it's read or written in, which may be inside the one it
    /// belongs to.
    Name(String, String),
    /// A nested `def` itself, by its key.
    Function(String),
    /// An arrow function itself, by its span.
    Arrow((u32, u32)),
    /// What a function gives back, yields, fails with or lends, by its key.
    Gives(String),
    /// What a source's caller puts in what it lends, by the source's key.
    PutInLent(String),
    /// What's passed to a function called through a function value, or by the standard library.
    Handed,
    /// What a function called through a function value gives back.
    GivenBack,
    /// Inside a `shared` value.
    Shared,
}

/// Where one place's functions go next.
#[derive(Clone, Debug)]
struct Step {
    from: Place,
    to: Place,
    span: Span,
    how: How,
}

/// How a function goes from one place to the next.
#[derive(Clone, Debug, PartialEq, Eq)]
enum How {
    /// It's put there, as `held.append(job)` puts one.
    Put,
    /// It's passed to a function, by its name.
    Passed(String),
    /// What's put in the first is in the second too, as what's put in a `ref` name or a parameter
    /// is, so the line that put it there says more.
    Same,
}

/// How a function got to a place: the first call it was passed to, and the last line that put it
/// somewhere.
#[derive(Clone, Copy, Default)]
struct Way<'s> {
    passed: Option<&'s Step>,
    put: Option<&'s Step>,
}

/// What a call calls.
enum Callee {
    /// One of these functions of the program's, by key: one, or each type's method of the name when
    /// which type it is can't be told.
    Own(Vec<String>),
    /// A struct, an error or an enum's case, built of what it's given.
    Builds,
    /// `launch`, which runs what it's given as a task.
    Launch,
    /// A builtin or a function of the standard library's.
    Library,
    /// A function value.
    Value,
}

/// The names a function binds, and the nested functions in it.
#[derive(Default)]
struct Bound {
    names: BTreeSet<String>,
    functions: BTreeSet<String>,
    /// The function it's inside, by its key.
    around: Option<String>,
}

/// Each function that captures a `shared` value and may be stored in one, refused where it is.
pub(crate) fn refused(checker: &mut Checker) -> Vec<Diagnostic> {
    let held: Vec<Type> = checker.shared_values.values().cloned().collect();
    let mut walk = Walk::new(checker);
    if !held.iter().any(|ty| walk.may_hold(ty)) {
        return Vec::new();
    }
    walk.program();
    walk.found()
}

struct Walk<'c> {
    checker: &'c mut Checker,
    /// Every expression's type, by its span.
    types: BTreeMap<(u32, u32), Type>,
    bound: BTreeMap<String, Bound>,
    steps: Vec<Step>,
    /// Each function that captures a `shared` value, with the name it captures it by.
    captures: BTreeMap<Place, String>,
    /// Each name read in a function, by the function's key and the read's span.
    reads: Vec<(String, String, Span)>,
    /// The functions of the program's that are used as values, by key.
    as_values: BTreeSet<String>,
    /// The function being walked, by its key.
    key: String,
    /// The names for what's locked here.
    locked: Vec<String>,
    /// The arrow functions this is inside, innermost last, with their parameters.
    arrows: Vec<((u32, u32), Vec<String>)>,
}

impl<'c> Walk<'c> {
    fn new(checker: &'c mut Checker) -> Self {
        let types = checker
            .typed
            .values()
            .flat_map(|body| body.exprs.iter().map(|(at, ty)| (*at, ty.clone())))
            .collect();
        Walk {
            checker,
            types,
            bound: BTreeMap::new(),
            steps: Vec::new(),
            captures: BTreeMap::new(),
            reads: Vec::new(),
            as_values: BTreeSet::new(),
            key: String::new(),
            locked: Vec::new(),
            arrows: Vec::new(),
        }
    }

    /// Follows every function and test of the program's own and its kits'.
    fn program(&mut self) {
        let functions: Vec<(String, FnDef)> = self
            .checker
            .program
            .functions
            .iter()
            .filter(|(_, entry)| !entry.prelude && !entry.nested)
            .map(|(key, entry)| (key.clone(), (*entry.def).clone()))
            .collect();
        for (key, def) in &functions {
            self.function(key, def, None);
        }
        for test in self.checker.program.tests.clone() {
            self.key = crate::program::test_key(&test.name);
            self.bound.insert(self.key.clone(), Bound::default());
            self.stmts(&test.body);
        }
        for (key, value) in self.values_outside() {
            self.key = key;
            self.bound.insert(self.key.clone(), Bound::default());
            self.expr(&value);
        }
        self.captured_by_functions();
        self.through_values();
    }

    /// Each value the program writes outside its functions, by the key it's checked by: a
    /// constant's, a field's default and a `where` rule, any of which can hold blocks.
    fn values_outside(&self) -> Vec<(String, Expr)> {
        let program = &self.checker.program;
        let constants = program.constants.iter().filter(|(_, entry)| !entry.prelude);
        let mut found: Vec<(String, Expr)> =
            constants.map(|(name, entry)| (format!("const {name}"), entry.value.clone())).collect();
        for (name, info) in program.types.iter().filter(|(_, info)| !info.prelude) {
            let cases = info.def.cases.iter().flat_map(|case| &case.fields);
            for value in
                info.def.fields.iter().chain(cases).flat_map(|field| field.default.iter().chain(&field.rule))
            {
                found.push((crate::holds::fields_key(name), value.clone()));
            }
        }
        found
    }

    fn function(&mut self, key: &str, def: &FnDef, around: Option<String>) {
        let outer = std::mem::replace(&mut self.key, key.to_owned());
        let locked = std::mem::take(&mut self.locked);
        let names = def.params.iter().map(|param| param.name.clone()).collect();
        self.bound.insert(key.to_owned(), Bound { names, functions: BTreeSet::new(), around });
        self.stmts(&def.body);
        self.locked = locked;
        self.key = outer;
    }

    fn stmts(&mut self, body: &[Stmt]) {
        for stmt in body {
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &Stmt) {
        for value in stmt_exprs(stmt) {
            self.expr(value);
        }
        match &stmt.kind {
            StmtKind::Assign { target, value, .. } => self.assign(stmt, target, value),
            StmtKind::Return(Some(value)) | StmtKind::Yield(value) | StmtKind::Fail(value) => {
                self.goes(value, &Place::Gives(self.key.clone()));
            }
            StmtKind::Lend { value, otherwise, .. } => {
                self.goes(value, &Place::Gives(self.key.clone()));
                if let Some(place) = self.place(value) {
                    self.same(Place::PutInLent(self.key.clone()), place, value.span);
                }
                self.stmts(otherwise);
            }
            StmtKind::If { branches, otherwise } => {
                for (_, body) in branches {
                    self.stmts(body);
                }
                self.stmts(otherwise.as_deref().unwrap_or_default());
            }
            StmtKind::While { body, .. } => self.stmts(body),
            StmtKind::For { names, is_mut, iter, body } => {
                self.names_for(names, iter, *is_mut);
                self.stmts(body);
            }
            StmtKind::With { value, names, body, lock } => self.with(value, names, body, *lock),
            StmtKind::OnFailure { cleanup, body, .. } => {
                self.stmts(cleanup);
                self.stmts(body);
            }
            StmtKind::Def(def) => {
                let key = self.checker.program.nested_in(&self.key, def);
                if let Some(bound) = self.bound.get_mut(&self.key) {
                    bound.functions.insert(def.name.clone());
                }
                self.function(&key, def, Some(self.key.clone()));
            }
            StmtKind::Expr(_)
            | StmtKind::Assert(_)
            | StmtKind::Return(None)
            | StmtKind::Break
            | StmtKind::Continue
            | StmtKind::Pass => {}
        }
    }

    /// `target = value`, `shared name = value` and `ref name = place`.
    fn assign(&mut self, stmt: &Stmt, target: &Expr, value: &Expr) {
        if let Some((name, place)) = crate::ref_lowering::named_ref(stmt) {
            self.names_for(&[name.to_owned()], place, true);
            return;
        }
        if let StmtKind::Assign { ty: Some(written), .. } = &stmt.kind
            && written.name == crate::lock::SHARED
            && written.args.is_empty()
        {
            self.bind(target);
            self.goes(value, &Place::Shared);
            return;
        }
        let targets = match &target.kind {
            ExprKind::Tuple(items) => items.iter().collect(),
            _ => vec![target],
        };
        for target in targets {
            self.bind(target);
            if let Some(place) = self.place(target) {
                self.goes(value, &place);
            }
        }
    }

    /// A target that's a name belongs to this function.
    fn bind(&mut self, target: &Expr) {
        if let ExprKind::Name(name) = &target.kind {
            self.bind_name(name);
        }
    }

    fn bind_name(&mut self, name: &str) {
        if let Some(bound) = self.bound.get_mut(&self.key) {
            bound.names.insert(name.to_owned());
        }
    }

    /// Names given what's in `value`: a loop's, a comprehension's or a `match` case's. With `ref`,
    /// what's put in them goes where `value` is.
    fn names_for(&mut self, names: &[String], value: &Expr, is_ref: bool) {
        for name in names {
            self.bind_name(name);
            let given = Place::Name(self.key.clone(), name.clone());
            self.goes(value, &given);
            if is_ref && let Some(place) = self.place(value) {
                self.same(given, place, value.span);
            }
        }
    }

    fn with(&mut self, value: &Expr, names: &[WithName], body: &[Stmt], lock: bool) {
        let depth = self.locked.len();
        if lock {
            for held in names {
                self.bind_name(&held.name);
                self.locked.push(held.name.clone());
            }
            self.stmts(body);
            self.locked.truncate(depth);
            return;
        }
        let written: Vec<String> = names.iter().map(|held| held.name.clone()).collect();
        self.names_for(&written, value, false);
        for opened in opened(value) {
            let ExprKind::Call { callee, args } = &opened.kind else { continue };
            // What's sent to a task arrives in the parameter of the arrow function that runs it, and
            // what's put in what a source lends arrives where the source has it.
            let into: Vec<Place> = match self.callee(callee) {
                Callee::Launch => args.iter().flat_map(|arg| self.params_of(&arg.value)).collect(),
                Callee::Own(keys) => keys.into_iter().map(Place::PutInLent).collect(),
                Callee::Builds | Callee::Library | Callee::Value => Vec::new(),
            };
            for name in &written {
                for place in &into {
                    self.same(Place::Name(self.key.clone(), name.clone()), place.clone(), value.span);
                }
            }
        }
        self.stmts(body);
    }

    /// The parameters of an arrow function written right there.
    fn params_of(&self, value: &Expr) -> Vec<Place> {
        let ExprKind::Lambda { params, .. } = &value.kind else { return Vec::new() };
        params.iter().map(|param| Place::Name(self.key.clone(), param.clone())).collect()
    }

    fn expr(&mut self, value: &Expr) {
        match &value.kind {
            ExprKind::Name(name) => self.read(name, value.span),
            ExprKind::Call { callee, args } => self.call(callee, args),
            ExprKind::Lambda { params, body } => {
                let at = (value.span.start, value.span.end);
                for param in params {
                    self.bind_name(param);
                    self.step(Place::Handed, Place::Name(self.key.clone(), param.clone()), value.span);
                }
                self.arrows.push((at, params.clone()));
                self.expr(body);
                self.arrows.pop();
                self.goes(body, &Place::GivenBack);
            }
            ExprKind::Comprehension { names, iter, .. } => self.names_for(names, iter, false),
            ExprKind::Match { subject, arms } => {
                for arm in arms {
                    self.pattern(&arm.pattern, subject);
                    if let Some(guard) = &arm.guard {
                        self.expr(guard);
                    }
                    self.stmts(&arm.body);
                }
            }
            _ => {}
        }
        for inner in children(value) {
            self.expr(inner);
        }
    }

    fn pattern(&mut self, pattern: &Pattern, subject: &Expr) {
        match pattern {
            Pattern::Bind(name) => self.names_for(std::slice::from_ref(name), subject, false),
            Pattern::RefBind(name) | Pattern::MutBind(name) => {
                self.names_for(std::slice::from_ref(name), subject, true);
            }
            Pattern::Variant { args: parts, .. }
            | Pattern::Tuple(parts)
            | Pattern::List { items: parts, .. }
            | Pattern::Or(parts) => {
                for part in parts {
                    self.pattern(part, subject);
                }
            }
            Pattern::Wildcard | Pattern::Literal(_) => {}
        }
    }

    /// A name read: each arrow function it's read in holds it, and so may each nested function
    /// (`captured_by_functions`).
    fn read(&mut self, name: &str, span: Span) {
        for at in (0..self.arrows.len()).rev() {
            let Some((arrow, params)) = self.arrows.get(at).cloned() else { return };
            if params.iter().any(|param| param == name) {
                return;
            }
            self.captured(name, span, self.key.clone(), Place::Arrow(arrow));
        }
        self.reads.push((self.key.clone(), name.to_owned(), span));
    }

    /// `function` captures `name`, as it's read at `span` in the function `key`.
    fn captured(&mut self, name: &str, span: Span, key: String, function: Place) {
        // What a lock lends is copied into a function that reads it, and holds nothing there.
        if self.locked.iter().any(|held| held == name) {
            return;
        }
        let Some(ty) = self.type_at(span) else { return };
        if self.checker.holds_a_shared(&ty) {
            self.captures.entry(function).or_insert_with(|| name.to_owned());
        } else {
            self.step(Place::Name(key, name.to_owned()), function, span);
        }
    }

    /// Each nested function captures the names read in it, or in a function inside it, that belong
    /// to a function around it.
    fn captured_by_functions(&mut self) {
        for (key, name, span) in std::mem::take(&mut self.reads) {
            let owner = self.owner(&key, &name);
            let mut inside = Some(key.clone());
            while let Some(function) = inside.filter(|function| Some(function) != owner.as_ref()) {
                inside = self.bound.get(&function).and_then(|bound| bound.around.clone());
                if owner.is_some() && inside.is_some() {
                    self.captured(&name, span, key.clone(), Place::Function(function));
                }
            }
        }
    }

    /// The function a name read in `key` belongs to: that one, or one around it.
    fn owner(&self, key: &str, name: &str) -> Option<String> {
        let mut at = key.to_owned();
        loop {
            let bound = self.bound.get(&at)?;
            if bound.names.contains(name) || bound.functions.contains(name) {
                return Some(at);
            }
            at.clone_from(bound.around.as_ref()?);
        }
    }

    fn call(&mut self, callee: &Expr, args: &[Arg]) {
        let on = match &callee.kind {
            ExprKind::Attr { object, .. } => Some(object.as_ref()),
            _ => None,
        };
        match self.callee(callee) {
            Callee::Own(keys) => {
                for key in keys {
                    self.passed(&key, on, args);
                }
            }
            Callee::Builds | Callee::Launch => {}
            which @ (Callee::Library | Callee::Value) => {
                let given = || on.into_iter().chain(args.iter().map(|arg| &arg.value));
                // A function given to the library is called with what else it's given.
                let calls =
                    matches!(which, Callee::Value) || args.iter().any(|arg| self.is_function(&arg.value));
                if calls {
                    for value in given() {
                        self.goes(value, &Place::Handed);
                    }
                }
                let changed =
                    on.into_iter().chain(args.iter().filter(|arg| arg.is_mut).map(|arg| &arg.value));
                for place in changed {
                    let Some(ty) = self.type_at(place.span) else { continue };
                    if !self.may_hold(&ty) {
                        continue;
                    }
                    let Some(into) = self.place(place) else { continue };
                    for arg in args.iter().filter(|arg| arg.value.span != place.span) {
                        self.goes(&arg.value, &into);
                    }
                }
            }
        }
    }

    /// What's passed to the program's function `key`, called on `on` when it's a method: each
    /// argument goes to its parameter, and what the function puts in one it takes with `ref`, or in
    /// a channel, comes back to where the argument is.
    fn passed(&mut self, key: &str, on: Option<&Expr>, args: &[Arg]) {
        let Some(entry) = self.checker.program.functions.get(key) else { return };
        let name = entry.def.name.clone();
        let takes_self = entry.def.takes_self();
        let params: Vec<(String, bool)> =
            entry.def.params.iter().map(|param| (param.name.clone(), param.is_mut)).collect();
        let (own, rest) = params.split_at(usize::from(takes_self));
        let mut matched: Vec<(&(String, bool), &Expr)> = own.iter().zip(on).collect();
        let mut positional = rest.iter();
        for arg in args {
            let param = match &arg.name {
                Some(name) => rest.iter().find(|(param, _)| param == name),
                None => positional.next(),
            };
            matched.extend(param.map(|param| (param, &arg.value)));
        }
        for ((param, is_mut), value) in matched {
            let into = Place::Name(key.to_owned(), param.clone());
            for from in self.functions_in(value) {
                self.steps.push(Step {
                    from,
                    to: into.clone(),
                    span: value.span,
                    how: How::Passed(name.clone()),
                });
            }
            let ty = self.type_at(value.span);
            if (*is_mut || ty.is_some_and(|ty| self.checker.holds_a_channel(&ty)))
                && let Some(place) = self.place(value)
            {
                self.same(into, place, value.span);
            }
        }
    }

    /// What a call to `callee` calls.
    fn callee(&mut self, callee: &Expr) -> Callee {
        match &callee.kind {
            ExprKind::Variant(_) => Callee::Builds,
            ExprKind::Index { object, .. } => self.callee(object),
            ExprKind::Name(name) => {
                let owner = self.owner(&self.key, name);
                match owner {
                    Some(owner) if self.bound.get(&owner).is_some_and(|own| own.functions.contains(name)) => {
                        Callee::Own(vec![format!("{owner}.{name}")])
                    }
                    Some(_) => Callee::Value,
                    None if name == "launch" => Callee::Launch,
                    None if self.checker.program.is_type_name(name) => Callee::Builds,
                    None => self.functions_called(name),
                }
            }
            ExprKind::Attr { object, name, .. } => {
                if matches!(&object.kind, ExprKind::Name(owner) if self.case_of(owner, name)) {
                    return Callee::Builds;
                }
                let ty = self.type_at(object.span);
                let owner = ty.as_ref().and_then(Type::method_owner);
                let method = owner.and_then(|owner| self.checker.program.method(owner, name));
                match (method, owner) {
                    (Some((key, entry)), _) if !entry.prelude => Callee::Own(vec![key]),
                    (Some(_), _) => Callee::Library,
                    (None, Some(owner)) if self.checker.program.type_info(owner).is_none() => Callee::Library,
                    (None, _) => self.functions_called(name),
                }
            }
            _ => Callee::Value,
        }
    }

    /// Whether `owner.name` is an enum's case.
    fn case_of(&self, owner: &str, name: &str) -> bool {
        let info = self.checker.program.type_info(owner);
        info.is_some_and(|info| info.def.cases.iter().any(|case| case.name == name))
    }

    /// The program's functions a call to `name` may call, by the last part of their keys, as a
    /// module's function, a method of a type parameter or one called on a type is written.
    fn functions_called(&self, name: &str) -> Callee {
        let suffix = format!(".{name}");
        let found: Vec<String> = self
            .checker
            .program
            .functions
            .iter()
            .filter(|(key, entry)| {
                !entry.prelude && !entry.nested && (*key == name || key.ends_with(&suffix))
            })
            .map(|(key, _)| key.clone())
            .collect();
        if found.is_empty() { Callee::Library } else { Callee::Own(found) }
    }

    /// What's used as a value can be called through it: with what any function value is called
    /// with, giving back what any may.
    fn through_values(&mut self) {
        for key in std::mem::take(&mut self.as_values) {
            let Some(entry) = self.checker.program.functions.get(&key) else { continue };
            let (params, span) = (entry.def.params.clone(), entry.def.span);
            for param in params {
                self.step(Place::Handed, Place::Name(key.clone(), param.name), span);
            }
            self.step(Place::Gives(key), Place::GivenBack, span);
        }
    }

    fn step(&mut self, from: Place, to: Place, span: Span) {
        self.steps.push(Step { from, to, span, how: How::Put });
    }

    /// What's put in `from` is in `to` too.
    fn same(&mut self, from: Place, to: Place, span: Span) {
        self.steps.push(Step { from, to, span, how: How::Same });
    }

    /// The functions `value` may hold go to `to`.
    fn goes(&mut self, value: &Expr, to: &Place) {
        for from in self.functions_in(value) {
            self.step(from, to.clone(), value.span);
        }
    }

    /// Where what's written to a place goes: its name's, or what the name's a lock's for.
    fn place(&self, place: &Expr) -> Option<Place> {
        let name = crate::place::changed_root(place)?;
        Some(if self.locked.iter().any(|held| held == name) {
            Place::Shared
        } else {
            Place::Name(self.key.clone(), name.to_owned())
        })
    }

    /// The places the functions `value` may hold come from.
    fn functions_in(&mut self, value: &Expr) -> Vec<Place> {
        let ty = self.type_at(value.span);
        if ty.as_ref().is_some_and(|ty| !self.may_hold(ty)) {
            return Vec::new();
        }
        match &value.kind {
            ExprKind::Lambda { .. } => vec![Place::Arrow((value.span.start, value.span.end))],
            // What's in a `shared` value already was looked at where it was put there.
            ExprKind::Name(name) if self.locked.iter().any(|held| held == name) => Vec::new(),
            ExprKind::Name(name) => {
                if let Some(Type::Function(key)) = ty {
                    self.as_values.insert(key);
                }
                vec![Place::Name(self.key.clone(), name.clone())]
            }
            ExprKind::Call { callee, args } => self.given_back(callee, args),
            // A comprehension holds what its item is made of, whose names it gave.
            ExprKind::Comprehension { elem, value, .. } => {
                let parts = std::iter::once(elem.as_ref()).chain(value.as_deref());
                parts.flat_map(|part| self.functions_in(part)).collect()
            }
            ExprKind::Match { arms, .. } => {
                let last = arms.iter().filter_map(|arm| arm.body.last());
                last.flat_map(|last| match &last.kind {
                    StmtKind::Expr(value) => self.functions_in(value),
                    _ => Vec::new(),
                })
                .collect()
            }
            _ => children(value).into_iter().flat_map(|part| self.functions_in(part)).collect(),
        }
    }

    /// The places the functions in what a call gives back come from.
    fn given_back(&mut self, callee: &Expr, args: &[Arg]) -> Vec<Place> {
        let which = self.callee(callee);
        let mut found = match &which {
            Callee::Own(keys) => return keys.iter().cloned().map(Place::Gives).collect(),
            Callee::Launch => return Vec::new(),
            Callee::Value => {
                let mut held = self.functions_in(callee);
                held.push(Place::GivenBack);
                held
            }
            Callee::Library => match &callee.kind {
                ExprKind::Attr { object, .. } => self.functions_in(object),
                _ => Vec::new(),
            },
            Callee::Builds => Vec::new(),
        };
        for arg in args {
            found.extend(self.functions_in(&arg.value));
        }
        found
    }

    fn type_at(&self, span: Span) -> Option<Type> {
        self.types.get(&(span.start, span.end)).map(|ty| self.checker.settled(ty))
    }

    fn is_function(&self, value: &Expr) -> bool {
        matches!(self.type_at(value.span), Some(Type::Arrow(..) | Type::Function(_)))
    }

    /// Whether a value of type `ty` can hold a function: a type parameter's can, as it may stand
    /// for one.
    fn may_hold(&mut self, ty: &Type) -> bool {
        ty.has_params() || self.checker.holds_a_function(ty)
    }

    /// The place itself, with a name's by the function it belongs to: a nested function's name is
    /// that function.
    fn settled(&self, place: &Place) -> Option<Place> {
        let Place::Name(key, name) = place else { return Some(place.clone()) };
        let owner = self.owner(key, name)?;
        let function = self.bound.get(&owner).is_some_and(|bound| bound.functions.contains(name));
        Some(if function {
            Place::Function(format!("{owner}.{name}"))
        } else {
            Place::Name(owner, name.clone())
        })
    }

    /// Follows each function that captures a `shared` value, and refuses it where it may be stored
    /// in one.
    fn found(&self) -> Vec<Diagnostic> {
        let mut next: BTreeMap<Place, Vec<(&Step, Place)>> = BTreeMap::new();
        for step in &self.steps {
            if let (Some(from), Some(to)) = (self.settled(&step.from), self.settled(&step.to)) {
                next.entry(from).or_default().push((step, to));
            }
        }
        let mut refused: BTreeMap<(u32, u32), Diagnostic> = BTreeMap::new();
        for (function, captured) in &self.captures {
            let mut reached: BTreeMap<Place, Way<'_>> = BTreeMap::from([(function.clone(), Way::default())]);
            let mut pending = vec![function.clone()];
            while let Some(place) = pending.pop() {
                let way = reached.get(&place).copied().unwrap_or_default();
                for (step, to) in next.get(&place).into_iter().flatten() {
                    let way = match step.how {
                        How::Put => Way { put: Some(step), ..way },
                        How::Passed(_) => Way { passed: way.passed.or(Some(step)), ..way },
                        How::Same => way,
                    };
                    if *to == Place::Shared {
                        let at = way.passed.or(way.put).unwrap_or(step);
                        refused.entry((at.span.start, at.span.end)).or_insert_with(|| stored(at, captured));
                    } else if !reached.contains_key(to) {
                        reached.insert(to.clone(), way);
                        pending.push(to.clone());
                    }
                }
            }
        }
        refused.into_values().collect()
    }
}

/// The calls a `with` opens, one for each value it takes.
fn opened(value: &Expr) -> Vec<&Expr> {
    match &value.kind {
        ExprKind::Tuple(items) => items.iter().flat_map(opened).collect(),
        ExprKind::Try { value, .. }
        | ExprKind::Else { value, .. }
        | ExprKind::Match { subject: value, .. } => opened(value),
        ExprKind::Call { .. } => vec![value],
        _ => Vec::new(),
    }
}

/// The error for a function that captures `captured` and is stored as `at` says.
fn stored(at: &Step, captured: &str) -> Diagnostic {
    let stores = match &at.how {
        How::Passed(name) => format!("`{name}` stores a function it's given here"),
        How::Put | How::Same => "this stores a function".to_owned(),
    };
    let message = format!(
        "{stores} in a `shared` value, and the function captures `{captured}`, which is `shared` too"
    );
    Diagnostic::new(message, at.span).with_help(
        "a function holds what it captures, so the two could hold each other and never be freed: have the function take the `shared` value as a parameter, and pass it where it's called",
    )
}
