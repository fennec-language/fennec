//! Walking every expression of a module to change it in place, as the kit loader and the
//! checker do when they work out which enum a leading-dot case like `.Int(value)` belongs to.

use std::collections::{BTreeSet, HashSet};

use crate::ast::{
    BinOp, Expr, ExprKind, FStrPart, FnDef, Generic, Item, MatchArm, Module, Pattern, Stmt, StmtKind,
    TypeDef, TypeExpr, UnaryOp,
};

/// Calls `change` on every expression in `module`, outer ones before the ones inside them.
pub fn exprs_mut(module: &mut Module, change: &mut dyn FnMut(&mut Expr)) {
    for item in &mut module.items {
        match item {
            Item::Function(def) => function(def, change),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => type_def(def, change),
            Item::Interface(interface) => functions(&mut interface.methods, change),
            Item::Extend(extension) => functions(&mut extension.methods, change),
            Item::Test(test) => stmts(&mut test.body, change),
            Item::Const { value, .. } => expr(value, change),
            Item::Stmt(stmt) => self::stmt(stmt, change),
            Item::Import(_) | Item::TypeAlias { .. } => {}
        }
    }
}

/// Calls `edit` on every function and method in a module.
pub fn functions_mut(module: &mut Module, edit: &mut dyn FnMut(&mut FnDef)) {
    for item in &mut module.items {
        match item {
            Item::Function(def) => edit(def),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                def.methods.iter_mut().for_each(&mut *edit);
            }
            Item::Extend(extension) => extension.methods.iter_mut().for_each(&mut *edit),
            _ => {}
        }
    }
}

/// Calls `edit` on each value a module writes outside its functions and tests: a constant's, a
/// field's default and a `where` rule. A `match` in one holds statements, as a function does.
pub fn values_mut(module: &mut Module, edit: &mut dyn FnMut(&mut Expr)) {
    for item in &mut module.items {
        match item {
            Item::Const { value, .. } => edit(value),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                let cases = def.cases.iter_mut().flat_map(|case| case.fields.iter_mut());
                for field in def.fields.iter_mut().chain(cases) {
                    field.default.iter_mut().chain(field.rule.iter_mut()).for_each(&mut *edit);
                }
            }
            _ => {}
        }
    }
}

/// Calls `edit` on the statements of every function, method and test in a module, and on those of
/// each outermost `match` case in a value outside them, which `values_mut` finds: everywhere a module
/// holds statements a pass over them has to reach.
pub fn blocks_mut(module: &mut Module, edit: &mut dyn FnMut(&mut Vec<Stmt>)) {
    functions_mut(module, &mut |def| edit(&mut def.body));
    for item in &mut module.items {
        if let Item::Test(test) = item {
            edit(&mut test.body);
        }
    }
    values_mut(module, &mut |value| all_outer_cases(value, edit));
}

/// The interfaces every type that can fits automatically.
pub const BUILT_IN_INTERFACES: [&str; 4] = ["Eq", "Hashable", "Ordered", "Format"];

/// The interfaces a set of modules declares, with the built-in ones.
pub fn interface_names<'m>(modules: impl IntoIterator<Item = &'m Module>) -> HashSet<String> {
    let declared = modules.into_iter().flat_map(|module| &module.items).filter_map(|item| match item {
        Item::Interface(interface) => Some(interface.name.clone()),
        _ => None,
    });
    declared.chain(BUILT_IN_INTERFACES.map(str::to_owned)).collect()
}

/// Gives each parameter whose type is an interface a type parameter of its own, bound by that
/// interface: `def save(mut out: Serializer)` becomes `def save[Serializer'1: Serializer](mut out:
/// Serializer'1)`. A call is then copied for each type it's given, like any generic, and the
/// hidden name can't be written, so nothing else can use it.
pub fn interface_params<S: std::hash::BuildHasher>(module: &mut Module, interfaces: &HashSet<String, S>) {
    for item in &mut module.items {
        let (methods, owner) = match item {
            Item::Function(def) => (std::slice::from_mut(def), &[][..]),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                (&mut def.methods[..], &def.generics[..])
            }
            Item::Interface(interface) => (&mut interface.methods[..], &[][..]),
            Item::Extend(extension) => (&mut extension.methods[..], &extension.generics[..]),
            _ => continue,
        };
        for def in methods {
            hide_interface_params(def, owner, interfaces);
        }
    }
}

fn hide_interface_params<S: std::hash::BuildHasher>(
    def: &mut FnDef,
    owner: &[Generic],
    interfaces: &HashSet<String, S>,
) {
    let in_scope =
        |def: &FnDef, name: &str| def.generics.iter().chain(owner).any(|generic| generic.name == name);
    let mut made = 0;
    for at in 0..def.params.len() {
        let Some(ty) = def.params.get(at).and_then(|param| param.ty.clone()) else { continue };
        if !ty.args.is_empty() || ty.optional || !interfaces.contains(&ty.name) || in_scope(def, &ty.name) {
            continue;
        }
        made += 1;
        let hidden = format!("{}{HIDDEN}{made}", ty.name);
        def.generics.push(Generic { name: hidden.clone(), bounds: vec![ty], span: def.span });
        if let Some(written) = def.params.get_mut(at).and_then(|param| param.ty.as_mut()) {
            written.name = hidden;
        }
    }
}

/// What marks a type parameter the program didn't write, which can't be written in source.
pub const HIDDEN: char = '\'';

/// Calls `change` on every expression in a module, with the names the function it's in binds
/// itself, which shadow anything of the same name outside it: its parameters, and every local,
/// loop, `with`, lambda, comprehension and pattern name in it. A test's are its own too, and
/// outside a function there are none.
pub fn exprs_in_scope_mut<S: std::hash::BuildHasher + Default>(
    module: &mut Module,
    change: &mut dyn FnMut(&mut Expr, &HashSet<String, S>),
) {
    let none = HashSet::default();
    for item in &mut module.items {
        match item {
            Item::Function(def) => scoped(def, change),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                let fields =
                    def.fields.iter_mut().chain(def.cases.iter_mut().flat_map(|case| case.fields.iter_mut()));
                for field in fields {
                    for value in field.default.iter_mut().chain(field.rule.iter_mut()) {
                        expr(value, &mut |found| change(found, &none));
                    }
                }
                def.methods.iter_mut().for_each(|def| scoped(def, change));
            }
            Item::Interface(interface) => interface.methods.iter_mut().for_each(|def| scoped(def, change)),
            Item::Extend(extension) => extension.methods.iter_mut().for_each(|def| scoped(def, change)),
            Item::Test(test) => {
                let mut bound: HashSet<String, S> =
                    test.capabilities.iter().chain(&test.inputs).map(|param| param.name.clone()).collect();
                bound_in(&test.body, &mut bound);
                stmts(&mut test.body, &mut |found| change(found, &bound));
            }
            Item::Const { value, .. } => expr(value, &mut |found| change(found, &none)),
            Item::Stmt(each) => stmt(each, &mut |found| change(found, &none)),
            Item::Import(_) | Item::TypeAlias { .. } => {}
        }
    }
}

/// A function's expressions, each with the names the function binds.
fn scoped<S: std::hash::BuildHasher + Default>(
    def: &mut FnDef,
    change: &mut dyn FnMut(&mut Expr, &HashSet<String, S>),
) {
    let mut bound: HashSet<String, S> = def.params.iter().map(|param| param.name.clone()).collect();
    bound_in(&def.body, &mut bound);
    function(def, &mut |found| change(found, &bound));
}

/// Every name statements bind themselves, in nested blocks too, but not in their expressions: those
/// inside a `match` are reached through it.
fn stmt_binds<S: std::hash::BuildHasher>(body: &[Stmt], bound: &mut HashSet<String, S>) {
    for each in body {
        match &each.kind {
            StmtKind::Assign { target, .. } => bound_target(target, bound),
            StmtKind::For { names, body, .. } => {
                bound.extend(names.iter().cloned());
                stmt_binds(body, bound);
            }
            StmtKind::With { names, body, .. } => {
                bound.extend(names.iter().map(|held| held.name.clone()));
                stmt_binds(body, bound);
            }
            StmtKind::OnFailure { name, cleanup, body } => {
                bound.insert(name.clone());
                stmt_binds(cleanup, bound);
                stmt_binds(body, bound);
            }
            StmtKind::While { body, .. } => stmt_binds(body, bound),
            StmtKind::If { branches, otherwise } => {
                for (_, body) in branches {
                    stmt_binds(body, bound);
                }
                if let Some(body) = otherwise {
                    stmt_binds(body, bound);
                }
            }
            StmtKind::Lend { otherwise, .. } => stmt_binds(otherwise, bound),
            StmtKind::Def(def) => {
                bound.insert(def.name.clone());
                bound.extend(def.params.iter().map(|param| param.name.clone()));
                stmt_binds(&def.body, bound);
            }
            _ => {}
        }
    }
}

/// Every name some statements bind, in them and in what's inside them.
fn bound_in<S: std::hash::BuildHasher>(body: &[Stmt], bound: &mut HashSet<String, S>) {
    stmt_binds(body, bound);
    // What expressions bind: a lambda's parameters, a comprehension's names, a case's pattern.
    crate::read::in_stmts(body, &mut |found| match &found.kind {
        ExprKind::Lambda { params, .. } => bound.extend(params.iter().cloned()),
        ExprKind::Comprehension { names, .. } => bound.extend(names.iter().cloned()),
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                bound_pattern(&arm.pattern, bound);
                stmt_binds(&arm.body, bound);
            }
        }
        _ => {}
    });
}

fn bound_target<S: std::hash::BuildHasher>(target: &Expr, bound: &mut HashSet<String, S>) {
    match &target.kind {
        ExprKind::Name(name) => {
            bound.insert(name.clone());
        }
        ExprKind::Tuple(items) => items.iter().for_each(|item| bound_target(item, bound)),
        _ => {}
    }
}

fn bound_pattern<S: std::hash::BuildHasher>(pattern: &Pattern, bound: &mut HashSet<String, S>) {
    match pattern {
        Pattern::Bind(name) | Pattern::RefBind(name) | Pattern::MutBind(name) => {
            bound.insert(name.clone());
        }
        Pattern::Variant { args: patterns, .. }
        | Pattern::Tuple(patterns)
        | Pattern::List { items: patterns, .. }
        | Pattern::Or(patterns) => {
            for pattern in patterns {
                bound_pattern(pattern, bound);
            }
        }
        Pattern::Wildcard | Pattern::Literal(_) => {}
    }
}

/// Calls `change` on an expression and every expression inside it.
pub fn in_expr(value: &mut Expr, change: &mut dyn FnMut(&mut Expr)) {
    expr(value, change);
}

/// Calls `change` on every expression in a function's body.
pub fn in_function(def: &mut FnDef, change: &mut dyn FnMut(&mut Expr)) {
    function(def, change);
}

/// Calls `change` on every expression in some statements.
pub fn in_stmts(body: &mut [Stmt], change: &mut dyn FnMut(&mut Expr)) {
    stmts(body, change);
}

/// The expressions a statement is written with, but not those in the blocks inside it.
pub fn stmt_exprs(each: &mut Stmt) -> Vec<&mut Expr> {
    match &mut each.kind {
        StmtKind::Expr(value)
        | StmtKind::Return(Some(value))
        | StmtKind::Yield(value)
        | StmtKind::Assert(value)
        | StmtKind::Fail(value)
        | StmtKind::While { cond: value, .. }
        | StmtKind::For { iter: value, .. }
        | StmtKind::With { value, .. }
        | StmtKind::Lend { value, .. } => vec![value],
        StmtKind::Assign { target, value, .. } => vec![target, value],
        StmtKind::If { branches, .. } => branches.iter_mut().map(|(cond, _)| cond).collect(),
        _ => Vec::new(),
    }
}

/// Calls `each` on the blocks written in a statement's own line, as `read::line_cases` finds them.
pub fn line_cases(stmt: &mut Stmt, each: &mut dyn FnMut(&mut Vec<Stmt>)) {
    for value in stmt_exprs(stmt) {
        outer_cases(value, each);
    }
}

/// Calls `each` on the cases of every `match` in `value`, an `else`'s block among them, but not of
/// one inside another's case, which `each` reaches through that case, nor one in a lambda, which
/// leaves only the lambda.
///
/// The `match`es are told apart by where they are, worked out before `each` changes anything, so
/// one `each` adds isn't walked. Spans won't do: a pass that writes code in can give two `match`es
/// one span, as the cases under `except why:` once had. Only cases are changed in between, and no
/// outer `match` is inside one, so each stays where it was until it's reached, and nothing moved
/// can be where it is.
pub fn outer_cases(value: &mut Expr, each: &mut dyn FnMut(&mut Vec<Stmt>)) {
    outer_cases_and(value, false, each);
}

/// As `outer_cases`, with those in a lambda too: for a walk that changes every statement, going on
/// into each case for the ones inside it. One that took every `match` and went on into its cases
/// would reach a deep one twice as often for each level.
pub fn all_outer_cases(value: &mut Expr, each: &mut dyn FnMut(&mut Vec<Stmt>)) {
    outer_cases_and(value, true, each);
}

fn outer_cases_and(value: &mut Expr, lambdas: bool, each: &mut dyn FnMut(&mut Vec<Stmt>)) {
    let place = |expr: &Expr| std::ptr::from_ref(expr).addr();
    let mut inner = Vec::new();
    let mut outer = Vec::new();
    // Only read here, though the walk takes it to change.
    in_expr(value, &mut |expr| {
        let at = place(expr);
        match &mut expr.kind {
            ExprKind::Match { arms, .. } => {
                outer.push(at);
                for arm in arms {
                    in_stmts(&mut arm.body, &mut |deeper| {
                        if matches!(deeper.kind, ExprKind::Match { .. }) {
                            inner.push(place(deeper));
                        }
                    });
                }
            }
            ExprKind::Lambda { body, .. } if !lambdas => {
                in_expr(body, &mut |deeper| {
                    if matches!(deeper.kind, ExprKind::Match { .. }) {
                        inner.push(place(deeper));
                    }
                });
            }
            _ => {}
        }
    });
    outer.retain(|at| !inner.contains(at));
    if outer.is_empty() {
        return;
    }
    in_expr(value, &mut |expr| {
        let at = place(expr);
        if let ExprKind::Match { arms, .. } = &mut expr.kind
            && let Some(found) = outer.iter().position(|outside| *outside == at)
        {
            outer.swap_remove(found);
            for arm in arms {
                each(&mut arm.body);
            }
        }
    });
}

/// Calls `change` on each type written in some statements: each local's declared type, and each
/// nested function's, in nested blocks and `match` cases too.
pub fn written_types_in(body: &mut [Stmt], change: &mut dyn FnMut(&mut TypeExpr)) {
    stmt_types(body, change);
    stmts(body, &mut |value| {
        if let ExprKind::Match { arms, .. } = &mut value.kind {
            for arm in arms {
                stmt_types(&mut arm.body, change);
            }
        }
    });
}

/// The types statements write, not their expressions': those inside a `match` are reached through
/// it.
fn stmt_types(body: &mut [Stmt], change: &mut dyn FnMut(&mut TypeExpr)) {
    for each in body {
        match &mut each.kind {
            StmtKind::Assign { ty: Some(ty), .. } => change(ty),
            StmtKind::If { branches, otherwise } => {
                for (_, body) in branches {
                    stmt_types(body, change);
                }
                stmt_types(otherwise.as_deref_mut().unwrap_or_default(), change);
            }
            StmtKind::With { body, .. }
            | StmtKind::While { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::Lend { otherwise: body, .. } => stmt_types(body, change),
            StmtKind::OnFailure { cleanup, body, .. } => {
                stmt_types(cleanup, change);
                stmt_types(body, change);
            }
            StmtKind::Def(def) => {
                for ty in def
                    .ret
                    .iter_mut()
                    .chain(def.fails.iter_mut())
                    .chain(def.params.iter_mut().filter_map(|param| param.ty.as_mut()))
                {
                    change(ty);
                }
                stmt_types(&mut def.body, change);
            }
            StmtKind::Expr(_)
            | StmtKind::Assign { .. }
            | StmtKind::Return(_)
            | StmtKind::Fail(_)
            | StmtKind::Yield(_)
            | StmtKind::Assert(_)
            | StmtKind::Break
            | StmtKind::Continue
            | StmtKind::Pass => {}
        }
    }
}

/// Writes in each call of `spans`, of a function a field holds, as one of a name for that function:
/// `button.on_click(at)` as a `match` over `button.on_click` whose one case names it and calls it.
/// An `except` after the call goes in the case with it, as it has to follow a call. Whether there
/// were any.
pub fn fields_called(module: &mut Module, spans: &BTreeSet<(u32, u32)>) -> bool {
    if spans.is_empty() {
        return false;
    }
    let mut written = false;
    exprs_mut(module, &mut |whole| {
        let Some(call) = handled_call(whole) else { return };
        let span = call.span;
        let ExprKind::Call { callee, .. } = &mut call.kind else { return };
        let ExprKind::Attr { object, name, .. } = &callee.kind else { return };
        if !spans.contains(&(span.start, span.end)) {
            return;
        }
        // Expressions are told apart by span: what's written in here has those of `.on_click(at)`
        // and `.on_click`, which nothing else has.
        let start = object.span.end;
        let named = crate::Span { start, end: callee.span.end };
        let held = format!("{name}{HIDDEN}at{start}");
        let holder = Box::new(Expr { kind: ExprKind::Name(held.clone()), span: named });
        let subject = std::mem::replace(callee, holder);
        call.span = crate::Span { start, end: span.end };
        let inner = crate::Span { start, end: whole.span.end };
        let kind = std::mem::replace(&mut whole.kind, ExprKind::Bool(false));
        let body = vec![Stmt { kind: StmtKind::Expr(Expr { kind, span: inner }), span: inner }];
        let arm = MatchArm { pattern: Pattern::Bind(held), guard: None, body, span: inner };
        whole.kind = ExprKind::Match { subject, arms: vec![arm] };
        written = true;
    });
    if written {
        stmts_mut(module, &mut thrown_away_inside);
    }
    written
}

/// `_ = button.check(at) except why:` as [`fields_called`] leaves it, `_ = match button.check:`, with
/// the `_ =` put in the case, beside the call: an `except` block on it needn't give a value there.
fn thrown_away_inside(each: &mut Stmt) {
    let StmtKind::Assign { target, op: None, value, .. } = &mut each.kind else { return };
    if !matches!(&target.kind, ExprKind::Name(name) if name == "_" || name.starts_with(&format!("_{HIDDEN}")))
    {
        return;
    }
    let ExprKind::Match { arms, .. } = &mut value.kind else { return };
    let [MatchArm { pattern: Pattern::Bind(held), body, .. }] = arms.as_mut_slice() else { return };
    let [inner] = body.as_mut_slice() else { return };
    if !held.contains(&format!("{HIDDEN}at")) || !matches!(inner.kind, StmtKind::Expr(_)) {
        return;
    }
    let nothing = || Expr { kind: ExprKind::Bool(false), span: each.span };
    let mut whole = std::mem::replace(value, nothing());
    let ExprKind::Match { arms, .. } = &mut whole.kind else { return };
    let Some(inner) = arms.first_mut().and_then(|arm| arm.body.first_mut()) else { return };
    let StmtKind::Expr(call) = &mut inner.kind else { return };
    let call = std::mem::replace(call, nothing());
    let mut assigned = std::mem::replace(&mut each.kind, StmtKind::Expr(nothing()));
    if let StmtKind::Assign { value, .. } = &mut assigned {
        *value = call;
    }
    inner.kind = assigned;
    each.kind = StmtKind::Expr(whole);
}

/// Calls `edit` on every statement of `module`, those in its functions, its tests and the cases of
/// its `match`es, outer ones first.
fn stmts_mut(module: &mut Module, edit: &mut dyn FnMut(&mut Stmt)) {
    fn nested(body: &mut [Stmt], edit: &mut dyn FnMut(&mut Stmt)) {
        for each in body {
            edit(each);
            match &mut each.kind {
                StmtKind::If { branches, otherwise } => {
                    for (_, body) in branches {
                        nested(body, edit);
                    }
                    nested(otherwise.as_deref_mut().unwrap_or_default(), edit);
                }
                StmtKind::OnFailure { cleanup, body, .. } => {
                    nested(cleanup, edit);
                    nested(body, edit);
                }
                StmtKind::Def(def) => nested(&mut def.body, edit),
                StmtKind::With { body, .. }
                | StmtKind::While { body, .. }
                | StmtKind::For { body, .. }
                | StmtKind::Lend { otherwise: body, .. } => nested(body, edit),
                _ => {}
            }
        }
    }
    functions_mut(module, &mut |def| nested(&mut def.body, edit));
    for item in &mut module.items {
        if let Item::Test(test) = item {
            nested(&mut test.body, edit);
        }
    }
    exprs_mut(module, &mut |value| {
        if let ExprKind::Match { arms, .. } = &mut value.kind {
            for arm in arms {
                nested(&mut arm.body, edit);
            }
        }
    });
}

/// The call an expression is, or the one its `except`s handle.
fn handled_call(expr: &mut Expr) -> Option<&mut Expr> {
    match &expr.kind {
        ExprKind::Call { .. } => Some(expr),
        ExprKind::Else { except: true, .. } => match &mut expr.kind {
            ExprKind::Else { value, .. } => handled_call(value),
            _ => None,
        },
        _ => None,
    }
}

/// Calls `edit` on each written type that has a default beside it: a field's, a case's field's and a
/// parameter's, a nested function's too.
pub fn typed_defaults(module: &mut Module, edit: &mut dyn FnMut(&mut TypeExpr, &Expr)) {
    fn params(def: &mut FnDef, edit: &mut dyn FnMut(&mut TypeExpr, &Expr)) {
        for param in &mut def.params {
            if let (Some(ty), Some(default)) = (&mut param.ty, &param.default) {
                edit(ty, default);
            }
        }
        nested(&mut def.body, edit);
        stmts(&mut def.body, &mut |value| {
            if let ExprKind::Match { arms, .. } = &mut value.kind {
                for arm in arms {
                    nested(&mut arm.body, edit);
                }
            }
        });
    }
    fn nested(body: &mut [Stmt], edit: &mut dyn FnMut(&mut TypeExpr, &Expr)) {
        for each in body {
            match &mut each.kind {
                StmtKind::Def(def) => params(def, edit),
                StmtKind::If { branches, otherwise } => {
                    for (_, body) in branches {
                        nested(body, edit);
                    }
                    nested(otherwise.as_deref_mut().unwrap_or_default(), edit);
                }
                StmtKind::OnFailure { cleanup, body, .. } => {
                    nested(cleanup, edit);
                    nested(body, edit);
                }
                StmtKind::With { body, .. }
                | StmtKind::While { body, .. }
                | StmtKind::For { body, .. }
                | StmtKind::Lend { otherwise: body, .. } => nested(body, edit),
                _ => {}
            }
        }
    }
    for item in &mut module.items {
        if let Item::Struct(def) | Item::Enum(def) | Item::Error(def) = item {
            for field in def.fields.iter_mut().chain(def.cases.iter_mut().flat_map(|case| &mut case.fields)) {
                if let (Some(ty), Some(default)) = (&mut field.ty, &field.default) {
                    edit(ty, default);
                }
            }
        }
    }
    functions_mut(module, &mut |def| params(def, edit));
}

/// Changes every span in some statements through `moved`: each statement's, each expression's,
/// each `with` name's, each `match` case's, and each nested function's and its parameters', so a
/// copy of them can be given spans of its own. Each span is changed once.
pub fn respan_stmts(body: &mut [Stmt], moved: &mut dyn FnMut(crate::Span) -> crate::Span) {
    stmt_spans(body, moved);
    stmts(body, &mut |value| {
        value.span = moved(value.span);
        if let ExprKind::Match { arms, .. } = &mut value.kind {
            for arm in arms {
                arm.span = moved(arm.span);
                stmt_spans(&mut arm.body, moved);
            }
        }
    });
}

/// The spans of statements and what they declare, not their expressions': those inside a
/// `match` are reached through it.
fn stmt_spans(body: &mut [Stmt], moved: &mut dyn FnMut(crate::Span) -> crate::Span) {
    for each in body {
        each.span = moved(each.span);
        match &mut each.kind {
            StmtKind::If { branches, otherwise } => {
                for (_, body) in branches {
                    stmt_spans(body, moved);
                }
                stmt_spans(otherwise.as_deref_mut().unwrap_or_default(), moved);
            }
            StmtKind::With { names, body, .. } => {
                for name in names {
                    name.span = moved(name.span);
                }
                stmt_spans(body, moved);
            }
            StmtKind::While { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::Lend { otherwise: body, .. } => {
                stmt_spans(body, moved);
            }
            StmtKind::OnFailure { cleanup, body, .. } => {
                stmt_spans(cleanup, moved);
                stmt_spans(body, moved);
            }
            StmtKind::Def(def) => {
                def.span = moved(def.span);
                for param in &mut def.params {
                    param.span = moved(param.span);
                }
                stmt_spans(&mut def.body, moved);
            }
            StmtKind::Expr(_)
            | StmtKind::Assign { .. }
            | StmtKind::Return(_)
            | StmtKind::Fail(_)
            | StmtKind::Yield(_)
            | StmtKind::Assert(_)
            | StmtKind::Break
            | StmtKind::Continue
            | StmtKind::Pass => {}
        }
    }
}

/// Writes out the type of each field whose default makes a type with its type arguments, like
/// `Table[Unit]()` or `list[str]()`, for what reads a field's type from what's written.
pub fn type_fields_from_defaults(module: &mut Module) {
    for item in &mut module.items {
        let (Item::Struct(def) | Item::Error(def)) = item else { continue };
        for field in def.fields.iter_mut().filter(|field| field.ty.is_none()) {
            let Some(default) = &field.default else { continue };
            if let ExprKind::Call { callee, .. } = &default.kind
                && matches!(callee.kind, ExprKind::Index { .. })
            {
                field.ty = callee.as_type();
            }
        }
    }
}

/// Makes `list[str]()`, `dict[str, int]()` or `set[int]()` the empty `[]`, `{}` or `set()`, whose
/// type the checker has already worked out.
pub fn empty_collection(made: &mut Expr) {
    let ExprKind::Call { callee, .. } = &made.kind else { return };
    let ExprKind::Index { object, .. } = &callee.kind else { return };
    let ExprKind::Name(name) = &object.kind else { return };
    made.kind = match name.as_str() {
        "list" => ExprKind::List(Vec::new()),
        "dict" => ExprKind::Dict(Vec::new()),
        _ => ExprKind::Call {
            callee: Box::new(Expr { kind: ExprKind::Name("set".to_owned()), span: object.span }),
            args: Vec::new(),
        },
    };
}

/// Makes `array[float, 16]()` into `array.new[float, 16](0.0)`: the builtin that fills an
/// array with copies of its element's zero. Nothing written can name it.
pub fn filled_array(made: &mut Expr, zero: &Expr) {
    let ExprKind::Call { callee, args } = &mut made.kind else { return };
    let ExprKind::Index { object, .. } = &mut callee.kind else { return };
    object.kind = ExprKind::Name("array.new".to_owned());
    args.push(crate::ast::Arg { name: None, is_mut: false, value: zero.clone() });
}

/// Makes `a != b` into `not (a == b)`, for a type whose `def ==` decides both.
pub fn not_of_equals(compare: &mut Expr) {
    let ExprKind::Binary { op: op @ BinOp::NotEq, .. } = &mut compare.kind else { return };
    *op = BinOp::Eq;
    let equals = Expr { kind: compare.kind.clone(), span: compare.span };
    compare.kind = ExprKind::Unary { op: UnaryOp::Not, expr: Box::new(equals) };
}

/// `len(x)` or `abs(x)`: reads `x.len()` or `x.abs()`, the method the builtin calls. The method is
/// where the builtin's name is written.
pub fn method_of_call(call: &mut Expr) {
    let ExprKind::Call { callee, args } = &mut call.kind else { return };
    let ExprKind::Name(name) = &callee.kind else { return };
    let [arg] = args.as_mut_slice() else { return };
    let at = arg.value.span;
    let object = std::mem::replace(&mut arg.value, Expr { kind: ExprKind::None, span: at });
    let method = ExprKind::Attr { object: Box::new(object), name: name.clone(), optional: false };
    **callee = Expr { kind: method, span: callee.span };
    args.clear();
}

/// The case a leading dot names, as `Red` in `.Red`, or in one `name_enum` gave its enum, whose name
/// covers no source.
#[must_use]
pub fn dotted_case(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Variant(case) => Some(case),
        ExprKind::Attr { object, name, optional: false }
            if object.span.start == object.span.end && matches!(object.kind, ExprKind::Name(_)) =>
        {
            Some(name)
        }
        _ => None,
    }
}

/// Makes a leading-dot case name its enum: `.Int(value)` becomes `ExprKind.Int(value)`.
/// Anything but a leading-dot case is left as it is. One a kit's loading already gave an enum
/// takes this one in its place.
pub fn name_enum(case: &mut Expr, owner: &str) {
    let Some(name) = dotted_case(case).map(str::to_owned) else { return };
    // The enum's name isn't written, so it covers no source: just where the dot is.
    let at = crate::Span { start: case.span.start, end: case.span.start };
    let object = Box::new(Expr { kind: ExprKind::Name(owner.to_owned()), span: at });
    case.kind = ExprKind::Attr { object, name, optional: false };
}

/// Writes the defaults a call leaves out into it, by name. Each keeps the span it has where its
/// parameter is declared, which the checker gives its type in the calling function: two defaults
/// can't share one span, or one's type would stand for both.
pub fn add_defaults(call: &mut Expr, defaults: &[(String, Expr)]) {
    if let ExprKind::Call { args, .. } = &mut call.kind {
        for (name, default) in defaults {
            // A call may have it already: one in a source's body, written in where it's used, is
            // given it in the source and in each copy, which each have spans of their own.
            if args.iter().any(|arg| arg.name.as_deref() == Some(name.as_str())) {
                continue;
            }
            args.push(crate::ast::Arg { name: Some(name.clone()), is_mut: false, value: default.clone() });
        }
    }
}

/// Where a program first narrows a capability with `only`, if it does. Native code carries a
/// capability as its kind alone, so a narrowed one would quietly become the whole capability
/// again: until a capability carries what it allows natively, LLVM refuses such a
/// program. A method of the program's own called `only` counts
/// too, which only costs speed.
pub fn calls_only(module: &Module) -> Option<crate::Span> {
    let mut found = None;
    let mut copy = module.clone();
    exprs_mut(&mut copy, &mut |expr| {
        if let ExprKind::Call { callee, .. } = &expr.kind
            && let ExprKind::Attr { name, .. } = &callee.kind
            && name == "only"
        {
            found = found.or(Some(expr.span));
        }
    });
    found
}

/// Gives a call to `sum` of floats its start: `sum(xs)` becomes `sum(xs, start=0.0)`.
pub fn add_float_start(call: &mut Expr) {
    let at = crate::Span { start: call.span.end, end: call.span.end };
    if let ExprKind::Call { args, .. } = &mut call.kind {
        let value = Expr { kind: ExprKind::Float(0.0), span: at };
        args.push(crate::ast::Arg { name: Some("start".to_owned()), is_mut: false, value });
    }
}

/// Writes `start=0` into a `sum` call, for a sum of integers of a size that's empty.
pub fn add_int_start(call: &mut Expr) {
    let at = crate::Span { start: call.span.end, end: call.span.end };
    if let ExprKind::Call { args, .. } = &mut call.kind {
        let value = Expr { kind: ExprKind::Int(0), span: at };
        args.push(crate::ast::Arg { name: Some("start".to_owned()), is_mut: false, value });
    }
}

/// Gives a generator expression the type printing it shows, in the slot only dict
/// comprehensions otherwise use.
pub fn name_generator_type(comprehension: &mut Expr, shown: &str) {
    let span = comprehension.span;
    if let ExprKind::Comprehension { value, .. } = &mut comprehension.kind {
        *value = Some(Box::new(Expr { kind: ExprKind::Str(shown.to_owned()), span }));
    }
}

fn type_def(def: &mut TypeDef, change: &mut dyn FnMut(&mut Expr)) {
    let fields = def.fields.iter_mut().chain(def.cases.iter_mut().flat_map(|case| case.fields.iter_mut()));
    for field in fields {
        for value in field.default.iter_mut().chain(field.rule.iter_mut()) {
            expr(value, change);
        }
    }
    functions(&mut def.methods, change);
}

fn functions(defs: &mut [FnDef], change: &mut dyn FnMut(&mut Expr)) {
    for def in defs {
        function(def, change);
    }
}

fn function(def: &mut FnDef, change: &mut dyn FnMut(&mut Expr)) {
    stmts(&mut def.body, change);
}

fn stmts(body: &mut [Stmt], change: &mut dyn FnMut(&mut Expr)) {
    for stmt in body {
        self::stmt(stmt, change);
    }
}

fn stmt(stmt: &mut Stmt, change: &mut dyn FnMut(&mut Expr)) {
    match &mut stmt.kind {
        StmtKind::Expr(value)
        | StmtKind::Fail(value)
        | StmtKind::Yield(value)
        | StmtKind::Assert(value)
        | StmtKind::Return(Some(value)) => expr(value, change),
        StmtKind::Lend { value, otherwise, .. } => {
            expr(value, change);
            stmts(otherwise, change);
        }
        StmtKind::Assign { target, value, .. } => {
            expr(target, change);
            expr(value, change);
        }
        StmtKind::If { branches, otherwise } => {
            for (cond, body) in branches {
                expr(cond, change);
                stmts(body, change);
            }
            stmts(otherwise.as_deref_mut().unwrap_or_default(), change);
        }
        StmtKind::While { cond: value, body }
        | StmtKind::For { iter: value, body, .. }
        | StmtKind::With { value, body, .. } => {
            expr(value, change);
            stmts(body, change);
        }
        StmtKind::OnFailure { cleanup, body, .. } => {
            stmts(cleanup, change);
            stmts(body, change);
        }
        StmtKind::Def(def) => function(def, change),
        StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue | StmtKind::Pass => {}
    }
}

fn expr(value: &mut Expr, change: &mut dyn FnMut(&mut Expr)) {
    change(value);
    match &mut value.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Duration(_)
        | ExprKind::Bytes(_)
        | ExprKind::Folder(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::None
        | ExprKind::Name(_)
        | ExprKind::Variant(_) => {}
        ExprKind::FStr(parts) => {
            for part in parts {
                if let FStrPart::Expr { expr: inner, .. } = part {
                    expr(inner, change);
                }
            }
        }
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
            for item in items {
                expr(item, change);
            }
        }
        ExprKind::Dict(pairs) => {
            for (key, item) in pairs {
                expr(key, change);
                expr(item, change);
            }
        }
        ExprKind::Comprehension { elem, value: item, iter, cond, .. } => {
            for inner in [elem, iter].into_iter().chain(item).chain(cond) {
                expr(inner, change);
            }
        }
        ExprKind::Unary { expr: inner, .. }
        | ExprKind::Attr { object: inner, .. }
        | ExprKind::Lambda { body: inner, .. } => expr(inner, change),
        ExprKind::Binary { lhs: first, rhs: second, .. }
        | ExprKind::Else { value: first, default: second, .. }
        | ExprKind::Index { object: first, index: second } => {
            expr(first, change);
            expr(second, change);
        }
        ExprKind::Cond { then, cond, otherwise } => {
            for inner in [then, cond, otherwise] {
                expr(inner, change);
            }
        }
        ExprKind::Try { value: inner, context } => {
            expr(inner, change);
            if let Some(context) = context {
                expr(context, change);
            }
        }
        ExprKind::Call { callee, args } => {
            expr(callee, change);
            for arg in args {
                expr(&mut arg.value, change);
            }
        }
        ExprKind::Slice { object, start, end } => {
            expr(object, change);
            for inner in start.iter_mut().chain(end.iter_mut()) {
                expr(inner, change);
            }
        }
        ExprKind::Match { subject, arms } => {
            expr(subject, change);
            for arm in arms {
                pattern(&mut arm.pattern, change);
                if let Some(guard) = &mut arm.guard {
                    expr(guard, change);
                }
                stmts(&mut arm.body, change);
            }
        }
    }
}

fn pattern(pattern: &mut Pattern, change: &mut dyn FnMut(&mut Expr)) {
    match pattern {
        Pattern::Literal(value) => expr(value, change),
        Pattern::Variant { args, .. }
        | Pattern::Tuple(args)
        | Pattern::List { items: args, .. }
        | Pattern::Or(args) => {
            for arg in args {
                self::pattern(arg, change);
            }
        }
        Pattern::Wildcard | Pattern::Bind(_) | Pattern::RefBind(_) | Pattern::MutBind(_) => {}
    }
}
