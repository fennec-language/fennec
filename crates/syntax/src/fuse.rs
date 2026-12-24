//! Fusing generators: a stage used once becomes part of what uses it, so a chain of them runs
//! as one plain loop, in the same order as asking for each item in turn. Nothing here depends
//! on how a program runs, and a backend that can't fuse something still gets a correct program.
//!
//! Two steps. [`stored_stages`] moves a stage kept in a name to where that name is used.
//! [`expand`] turns a `for` over a stage written in place into loops with no generator in them.

mod stored;

pub use stored::stored_stages;

use crate::Span;
use crate::ast::{Arg, BinOp, CompKind, Expr, ExprKind, FnDef, Stmt, StmtKind};
use crate::{read, visit};

/// Copies of a yield function's body this big or bigger stay generators.
const MOST_COPIED: usize = 400;

/// The hidden name for something of a stage, unique to where it's written.
fn hidden(what: &str, span: Span) -> String {
    format!("\0{what}{}", span.start)
}

/// A span covering nothing, for what fusing writes itself: the checker has no type for it, so
/// nothing reads the type of what's written at the same place by mistake.
fn written_here(span: Span) -> Span {
    Span { start: span.start, end: span.start }
}

fn name_at(name: &str, span: Span) -> Expr {
    Expr { kind: ExprKind::Name(name.to_owned()), span }
}

fn binding(name: &str, value: Expr, declare_mut: bool) -> Stmt {
    let span = value.span;
    let target = name_at(name, span);
    Stmt { kind: StmtKind::Assign { target, op: None, value, declare_mut, ty: None }, span }
}

/// Whether a function is a generator: it has a `yield` of its own.
pub fn has_yield(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| {
        matches!(stmt.kind, StmtKind::Yield(_))
            || read::blocks_under(stmt).into_iter().chain(read::line_cases(stmt)).any(has_yield)
    })
}

fn mentions(value: &Expr, found: &mut Vec<String>) {
    let mut value = value.clone();
    visit::in_expr(&mut value, &mut |inner| {
        if let ExprKind::Name(name) = &inner.kind {
            found.push(name.clone());
        }
    });
}

/// Every name some statements mention, with how many times.
pub fn names_in(body: &[Stmt]) -> Vec<String> {
    let mut found = Vec::new();
    let mut copy = body.to_vec();
    visit::in_stmts(&mut copy, &mut |inner| {
        if let ExprKind::Name(name) = &inner.kind {
            found.push(name.clone());
        }
    });
    found
}

fn is_generator_expression(value: &Expr) -> bool {
    matches!(&value.kind, ExprKind::Comprehension { kind: CompKind::Generator, .. })
}

/// Whether a value is a stage: a generator expression, or a call to a yield function.
fn is_stage(value: &Expr, generators: &dyn Fn(&str) -> bool) -> bool {
    match &value.kind {
        ExprKind::Call { callee, .. } => {
            matches!(&callee.kind, ExprKind::Name(name) if generators(name))
        }
        _ => is_generator_expression(value),
    }
}

/// Keeps what a stage works out when it's made in hidden names, so moving the stage doesn't
/// move that too.
fn hoist_sources(
    stage: &mut Expr,
    steady: &dyn Fn(&str) -> bool,
    generators: &dyn Fn(&str) -> bool,
    out: &mut Vec<Stmt>,
) {
    let hoist = |value: &mut Expr, out: &mut Vec<Stmt>| {
        if is_stage(value, generators) {
            hoist_sources(value, steady, generators, out);
            return;
        }
        let stays = simply_read(value, steady);
        if !stays && !is_constant(value) {
            let span = value.span;
            let name = hidden("source", span);
            let worked_out = std::mem::replace(value, name_at(&name, span));
            out.push(binding(&name, worked_out, false));
        }
    };
    match &mut stage.kind {
        ExprKind::Comprehension { iter, .. } => hoist(iter, out),
        ExprKind::Call { args, .. } => {
            for arg in args {
                hoist(&mut arg.value, out);
            }
        }
        _ => {}
    }
}

/// Whether working this out later gives the same as now, at no cost: a name that keeps its
/// value, or a `range` of those.
fn simply_read(value: &Expr, steady: &dyn Fn(&str) -> bool) -> bool {
    match &value.kind {
        ExprKind::Name(name) => steady(name),
        ExprKind::Call { callee, args } => {
            is_name(callee, "range")
                && args
                    .iter()
                    .all(|arg| !arg.is_mut && (simply_read(&arg.value, steady) || is_constant(&arg.value)))
        }
        _ => false,
    }
}

fn is_constant(value: &Expr) -> bool {
    matches!(
        value.kind,
        ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::Str(_) | ExprKind::None
    )
}

fn is_name(value: &Expr, name: &str) -> bool {
    matches!(&value.kind, ExprKind::Name(other) if other == name)
}

/// Plain statements for a `for` over a stage.
pub struct Expansion {
    pub stmts: Vec<Stmt>,
    /// The yield function copied in, whose types are under its own name.
    pub copied: Option<String>,
    /// The hidden names its parameters are bound to, with the parameter each is: they hold what
    /// they're given as the parameter's type, which can be wider than the argument's.
    pub params: Vec<(String, String)>,
}

impl Expansion {
    /// About how much code it is.
    pub fn size(&self) -> usize {
        size(&self.stmts)
    }
}

/// What [`expand`] needs to know about where the loop is.
pub struct Surroundings<'a> {
    /// A yield function that can be copied in.
    pub generator: &'a dyn Fn(&str) -> Option<FnDef>,
    /// Whether a name is a local here, hiding anything global of that name.
    pub is_local: &'a dyn Fn(&str) -> bool,
    /// The key of a method of what an expression gives, which `generator` looks up.
    pub method: &'a dyn Fn(&Expr, &str) -> Option<String>,
}

/// `for names in iter: body` with no generator, if `iter` is a stage that can be fused.
pub fn expand(names: &[String], iter: &Expr, body: &[Stmt], around: &Surroundings<'_>) -> Option<Expansion> {
    match &iter.kind {
        ExprKind::Comprehension {
            kind: CompKind::Generator, elem, names: inner, iter: source, cond, ..
        } => {
            let stmts = fused_expression(names, (elem, inner, source, cond.as_deref()), body, iter.span)?;
            Some(Expansion { stmts, copied: None, params: Vec::new() })
        }
        ExprKind::Try { value, context: None } => called(names, value, body, around),
        ExprKind::Call { .. } => {
            enumerated(names, iter, body, around).or_else(|| called(names, iter, body, around))
        }
        // `for x in items[i]` where `[]` yields: the method's body copied in, like a call.
        ExprKind::Index { object, index } => {
            let key = (around.method)(object, "[]")?;
            let args =
                [object, index].map(|value| Arg { name: None, is_mut: false, value: (**value).clone() });
            copied_in(names, (&key, &args, iter.span), body, around)
        }
        // `for x in value` where its type yields its items with `def iter`: that method's
        // body copied in, as if the loop called it.
        _ => {
            let key = (around.method)(iter, "iter")?;
            let args = [Arg { name: None, is_mut: false, value: iter.clone() }];
            copied_in(names, (&key, &args, iter.span), body, around)
        }
    }
}

/// `for at, item in enumerate(stage)`: a loop over the stage, keeping count.
fn enumerated(names: &[String], iter: &Expr, body: &[Stmt], around: &Surroundings<'_>) -> Option<Expansion> {
    let ExprKind::Call { callee, args } = &iter.kind else { return None };
    let (ExprKind::Name(called), [Arg { name: None, is_mut: false, value: stage }], [at, item]) =
        (&callee.kind, args.as_slice(), names)
    else {
        return None;
    };
    let generators = |name: &str| (around.generator)(name).is_some();
    if called != "enumerate" || (around.is_local)(called) || !is_stage(stage, &generators) {
        return None;
    }
    let span = written_here(iter.span);
    let (count, each) = (hidden("count", iter.span), hidden("each", iter.span));
    let zero = Expr { kind: ExprKind::Int(0), span };
    let one = Expr { kind: ExprKind::Int(1), span };
    let target = name_at(&count, span);
    let counted = StmtKind::Assign { target, op: Some(BinOp::Add), value: one, declare_mut: false, ty: None };
    let mut looped = vec![binding(at, name_at(&count, span), true), Stmt { kind: counted, span }];
    looped.push(binding(item, name_at(&each, span), true));
    looped.extend_from_slice(body);
    let kind = StmtKind::For { names: vec![each], is_mut: false, iter: stage.clone(), body: looped };
    Some(Expansion {
        stmts: vec![binding(&count, zero, true), Stmt { kind, span }],
        copied: None,
        params: Vec::new(),
    })
}

/// Makes `names` hold an item, then runs what the loop runs for it.
fn item_then_body(names: &[String], item: Expr, body: &[Stmt]) -> Vec<Stmt> {
    let span = item.span;
    let mut stmts = Vec::with_capacity(body.len() + 1);
    if let [name] = names {
        stmts.push(binding(name, item, true));
    } else {
        let items = names.iter().map(|name| name_at(name, span)).collect();
        let target = Expr { kind: ExprKind::Tuple(items), span };
        let kind = StmtKind::Assign { target, op: None, value: item, declare_mut: true, ty: None };
        stmts.push(Stmt { kind, span });
    }
    stmts.extend_from_slice(body);
    stmts
}

/// Names a copy has to change, and what to.
type Renames = Vec<(String, String)>;

type GeneratorParts<'a> = (&'a Expr, &'a [String], &'a Expr, Option<&'a Expr>);

fn fused_expression(
    names: &[String],
    (elem, inner, source, cond): GeneratorParts<'_>,
    body: &[Stmt],
    span: Span,
) -> Option<Vec<Stmt>> {
    let (mut elem, mut cond) = (elem.clone(), cond.cloned());
    if rebinds(&elem, inner) || cond.as_ref().is_some_and(|cond| rebinds(cond, inner)) {
        return None;
    }
    let fresh: Vec<String> = inner.iter().map(|name| hidden(name, span)).collect();
    let renamed: Vec<(String, String)> = inner.iter().cloned().zip(fresh.iter().cloned()).collect();
    rename_in(&mut elem, &renamed);
    if let Some(cond) = &mut cond {
        rename_in(cond, &renamed);
    }
    let run = item_then_body(names, elem, body);
    let looped = match cond {
        Some(cond) => {
            vec![Stmt { kind: StmtKind::If { branches: vec![(cond, run)], otherwise: None }, span }]
        }
        None => run,
    };
    let kind = StmtKind::For { names: fresh, is_mut: false, iter: source.clone(), body: looped };
    Some(vec![Stmt { kind, span }])
}

/// Whether something inside an expression binds one of these names again, so changing what
/// they're called would need to know about scopes.
fn rebinds(value: &Expr, names: &[String]) -> bool {
    let mut found = false;
    let mut value = value.clone();
    visit::in_expr(&mut value, &mut |inner| match &inner.kind {
        ExprKind::Comprehension { names: bound, .. } => {
            found |= bound.iter().any(|name| names.contains(name));
        }
        ExprKind::Lambda { .. } | ExprKind::Match { .. } => found = true,
        _ => {}
    });
    found
}

fn rename_in(value: &mut Expr, renamed: &[(String, String)]) {
    visit::in_expr(value, &mut |inner| rename_one(inner, renamed));
}

fn rename_one(inner: &mut Expr, renamed: &[(String, String)]) {
    if let ExprKind::Name(name) = &mut inner.kind
        && let Some((_, fresh)) = renamed.iter().find(|(from, _)| from == name)
    {
        fresh.clone_into(name);
    }
}

/// A `for` over a call to a yield function: its body, with each `yield` running the loop's.
fn called(names: &[String], call: &Expr, body: &[Stmt], around: &Surroundings<'_>) -> Option<Expansion> {
    let ExprKind::Call { callee, args } = &call.kind else { return None };
    match &callee.kind {
        ExprKind::Name(key) if !(around.is_local)(key) => {
            copied_in(names, (key, args, call.span), body, around)
        }
        // `object.method(args)`, the object being the method's `self`.
        ExprKind::Attr { object, name, optional: false } => {
            let key = (around.method)(object, name)?;
            let mut with_self = vec![Arg { name: None, is_mut: false, value: (**object).clone() }];
            with_self.extend(args.iter().cloned());
            copied_in(names, (&key, &with_self, call.span), body, around)
        }
        _ => None,
    }
}

/// A `for` over a call to a yield function or method, with these arguments: its body, with
/// each `yield` running the loop's.
fn copied_in(
    names: &[String],
    (key, args, span): (&str, &[Arg], Span),
    body: &[Stmt],
    around: &Surroundings<'_>,
) -> Option<Expansion> {
    let def = (around.generator)(key)?;
    let mut locals = Vec::new();
    if !can_copy(&def.body, &mut locals) || !def.generics.is_empty() || args.len() != def.params.len() {
        return None;
    }
    if yields(&def.body).saturating_mul(size(body).max(1)) + size(&def.body) >= MOST_COPIED {
        return None;
    }
    locals.extend(def.params.iter().map(|param| param.name.clone()));
    locals.sort();
    locals.dedup();
    // What the body means by a global has to mean the same in the loop's function.
    let free = names_in(&def.body);
    if free.iter().any(|name| !locals.contains(name) && (around.is_local)(name)) {
        return None;
    }
    let Bound { mut stmts, renamed, stages } = bind_params(&def, args, span, &locals, around)?;
    let params = renamed
        .iter()
        .filter(|(from, _)| def.params.iter().any(|param| param.name == *from))
        .map(|(from, fresh)| (fresh.clone(), from.clone()))
        .collect();
    let staged: Vec<String> = stages.iter().map(|(param, _)| param.clone()).collect();
    let mut copy = def.body.clone();
    rename_stmts(&mut copy, &renamed, &staged);
    for (param, stage) in stages {
        if let Some(slot) = source_slot(&mut copy, &param) {
            *slot = stage;
        }
    }
    let leaving = exits_loop(body);
    let stop = hidden("stop", span);
    let written = written_here(span);
    let run = if leaving { one_time_body(body, &stop, written) } else { body.to_vec() };
    let stopping = leaving.then_some(stop.as_str());
    replace_yields(&mut copy, names, &run, stopping, written);
    if leaving {
        stmts.push(binding(&stop, Expr { kind: ExprKind::Bool(false), span: written }, true));
        copy.push(Stmt { kind: StmtKind::Break, span: written });
        let always = Expr { kind: ExprKind::Bool(true), span: written };
        stmts.push(Stmt { kind: StmtKind::While { cond: always, body: copy }, span: written });
    } else {
        stmts.extend(copy);
    }
    Some(Expansion { stmts, copied: Some(key.to_owned()), params })
}

/// A loop's body that can leave early, as a loop that runs once. `continue` ends the body,
/// and `break` also says to stop, which each loop around it checks.
fn one_time_body(body: &[Stmt], stop: &str, span: Span) -> Vec<Stmt> {
    let mut once = body.to_vec();
    rewrite_exits(&mut once, stop);
    once.push(Stmt { kind: StmtKind::Break, span });
    let always = Expr { kind: ExprKind::Bool(true), span };
    vec![Stmt { kind: StmtKind::While { cond: always, body: once }, span }]
}

fn rewrite_exits(body: &mut Vec<Stmt>, stop: &str) {
    let mut at = 0;
    while at < body.len() {
        let Some(stmt) = body.get_mut(at) else { return };
        let span = stmt.span;
        visit::line_cases(stmt, &mut |cases| rewrite_exits(cases, stop));
        match &mut stmt.kind {
            StmtKind::Continue => stmt.kind = StmtKind::Break,
            StmtKind::Break => {
                let target = name_at(stop, span);
                let value = Expr { kind: ExprKind::Bool(true), span };
                let kind = StmtKind::Assign { target, op: None, value, declare_mut: false, ty: None };
                body.insert(at, Stmt { kind, span });
                at += 1;
            }
            StmtKind::If { branches, otherwise } => {
                for (_, body) in branches {
                    rewrite_exits(body, stop);
                }
                if let Some(body) = otherwise {
                    rewrite_exits(body, stop);
                }
            }
            StmtKind::With { body, .. } | StmtKind::OnFailure { body, .. } => rewrite_exits(body, stop),
            _ => {}
        }
        at += 1;
    }
}

/// A call to a function whose body is copied in.
struct Bound {
    /// Gives its parameters their values, and works out what each stage passed in needs, left to right
    /// as the call does.
    stmts: Vec<Stmt>,
    /// Hidden names for its locals.
    renamed: Renames,
    /// The parameters given a stage, each with it: it goes where the parameter's loop is.
    stages: Vec<(String, Expr)>,
}

/// Whether each stage in a call's arguments can be read once the call is made: it reads the names
/// around the call only then, so nothing worked out after it in the call may change one of them.
fn read_later(args: &[Arg], around: &Surroundings<'_>) -> bool {
    let generators = |name: &str| (around.generator)(name).is_some();
    args.iter().enumerate().all(|(at, arg)| {
        !is_stage(&arg.value, &generators)
            || (!args.iter().skip(at + 1).any(|later| may_change_names(&later.value, around))
                && stage_args(&arg.value).is_none_or(|args| read_later(args, around)))
    })
}

/// The arguments of the call a stage's items come from, if they come from one.
fn stage_args(stage: &Expr) -> Option<&[Arg]> {
    match &stage.kind {
        ExprKind::Comprehension { iter, .. } => stage_args(iter),
        ExprKind::Call { args, .. } => Some(args),
        _ => None,
    }
}

/// Whether what a call works out for this argument could change a name of the loop's function: by
/// `ref`, by a method that changes what it's called on, or by calling a function kept in a name.
fn may_change_names(value: &Expr, around: &Surroundings<'_>) -> bool {
    let generators = |name: &str| (around.generator)(name).is_some();
    if is_stage(value, &generators) {
        // Only what a stage goes over is worked out when it's made.
        return match &value.kind {
            ExprKind::Comprehension { iter, .. } => may_change_names(iter, around),
            ExprKind::Call { args, .. } => {
                args.iter().any(|arg| arg.is_mut || may_change_names(&arg.value, around))
            }
            _ => true,
        };
    }
    let mut found = false;
    visit::in_expr(&mut value.clone(), &mut |inner| {
        if let ExprKind::Call { callee, args } = &inner.kind {
            found |= args.iter().any(|arg| arg.is_mut);
            found |= !matches!(&callee.kind, ExprKind::Name(name) if !(around.is_local)(name));
        }
    });
    found
}

/// What copying a function's body in for this call needs, or `None` where it can't be.
fn bind_params(
    def: &FnDef,
    args: &[Arg],
    span: Span,
    locals: &[String],
    around: &Surroundings<'_>,
) -> Option<Bound> {
    let generators = |name: &str| (around.generator)(name).is_some();
    let renamed = locals.iter().map(|name| (name.clone(), hidden(name, span))).collect::<Vec<_>>();
    let (mut stmts, mut stages) = (Vec::new(), Vec::new());
    if !read_later(args, around) {
        return None;
    }
    for (param, arg) in def.params.iter().zip(args) {
        if param.is_mut || arg.is_mut || arg.name.is_some() {
            return None;
        }
        if is_stage(&arg.value, &generators) {
            // It has to be used exactly once, as the source of a loop.
            if !used_once_as_source(&def.body, &param.name) {
                return None;
            }
            let mut stage = arg.value.clone();
            hoist_sources(&mut stage, &|_| true, &generators, &mut stmts);
            stages.push((param.name.clone(), stage));
            continue;
        }
        let (_, fresh) = renamed.iter().find(|(from, _)| *from == param.name)?;
        stmts.push(binding(fresh, arg.value.clone(), false));
    }
    Some(Bound { stmts, renamed, stages })
}

fn used_once_as_source(body: &[Stmt], param: &str) -> bool {
    let used = names_in(body).iter().filter(|name| *name == param).count();
    used == 1 && source_slot(&mut body.to_vec(), param).is_some()
}

/// Where a `for` directly over this name is, outside any other loop.
fn source_slot<'a>(body: &'a mut [Stmt], param: &str) -> Option<&'a mut Expr> {
    for stmt in body {
        match &mut stmt.kind {
            StmtKind::For { iter, is_mut: false, .. } => {
                if is_name(iter, param) {
                    return Some(iter);
                }
                if let ExprKind::Call { callee, args } = &mut iter.kind
                    && is_name(callee, "enumerate")
                    && let [Arg { name: None, is_mut: false, value }] = args.as_mut_slice()
                    && is_name(value, param)
                {
                    return Some(value);
                }
            }
            StmtKind::If { branches, otherwise } => {
                for (_, body) in branches {
                    if let Some(slot) = source_slot(body, param) {
                        return Some(slot);
                    }
                }
                if let Some(slot) = source_slot(otherwise.as_deref_mut().unwrap_or_default(), param) {
                    return Some(slot);
                }
            }
            _ => {}
        }
    }
    None
}

/// Gives a function's locals their hidden names, leaving parameters a stage takes the place of.
fn rename_stmts(body: &mut [Stmt], renamed: &[(String, String)], keep: &[String]) {
    let renamed: Vec<(String, String)> =
        renamed.iter().filter(|(from, _)| !keep.contains(from)).cloned().collect();
    visit::in_stmts(body, &mut |inner| rename_one(inner, &renamed));
    rename_for_names(body, &renamed);
}

fn rename_for_names(body: &mut [Stmt], renamed: &[(String, String)]) {
    for stmt in body {
        match &mut stmt.kind {
            StmtKind::For { names, body, .. } => {
                for name in names {
                    if let Some((_, fresh)) = renamed.iter().find(|(from, _)| from == name) {
                        fresh.clone_into(name);
                    }
                }
                rename_for_names(body, renamed);
            }
            StmtKind::While { body, .. } => rename_for_names(body, renamed),
            StmtKind::If { branches, otherwise } => {
                for (_, body) in branches {
                    rename_for_names(body, renamed);
                }
                rename_for_names(otherwise.as_deref_mut().unwrap_or_default(), renamed);
            }
            _ => {}
        }
    }
}

/// Whether a function's body is one this can copy, gathering the names it declares.
fn can_copy(body: &[Stmt], locals: &mut Vec<String>) -> bool {
    body.iter().all(|stmt| match &stmt.kind {
        StmtKind::With { .. } | StmtKind::OnFailure { .. } | StmtKind::Def(_) | StmtKind::Return(_) => false,
        StmtKind::If { branches, otherwise } => {
            branches.iter().all(|(cond, body)| plain(cond) && can_copy(body, locals))
                && can_copy(otherwise.as_deref().unwrap_or_default(), locals)
        }
        StmtKind::While { cond, body } => plain(cond) && can_copy(body, locals),
        StmtKind::For { names, is_mut, iter, body } => {
            locals.extend(names.iter().cloned());
            !is_mut && plain(iter) && can_copy(body, locals)
        }
        StmtKind::Assign { target, value, .. } => {
            target_names(target, locals);
            plain(value)
        }
        StmtKind::Expr(value)
        | StmtKind::Yield(value)
        | StmtKind::Fail(value)
        | StmtKind::Assert(value)
        | StmtKind::Lend { value, .. } => plain(value),
        StmtKind::Break | StmtKind::Continue | StmtKind::Pass => true,
    })
}

fn target_names(target: &Expr, locals: &mut Vec<String>) {
    match &target.kind {
        ExprKind::Name(name) => locals.push(name.clone()),
        ExprKind::Tuple(items) => {
            for item in items {
                target_names(item, locals);
            }
        }
        _ => {}
    }
}

/// Whether an expression has nothing that binds names of its own.
fn plain(value: &Expr) -> bool {
    let mut found = true;
    let mut value = value.clone();
    visit::in_expr(&mut value, &mut |inner| {
        if matches!(
            inner.kind,
            ExprKind::Lambda { .. } | ExprKind::Match { .. } | ExprKind::Comprehension { .. }
        ) {
            found = false;
        }
    });
    found
}

fn yields(body: &[Stmt]) -> usize {
    body.iter()
        .map(|stmt| match &stmt.kind {
            StmtKind::Yield(_) => 1,
            StmtKind::If { branches, otherwise } => {
                branches.iter().map(|(_, body)| yields(body)).sum::<usize>()
                    + yields(otherwise.as_deref().unwrap_or_default())
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } => yields(body),
            _ => 0,
        })
        .sum()
}

/// About how much code statements are.
fn size(body: &[Stmt]) -> usize {
    let mut count = body.len();
    let mut copy = body.to_vec();
    visit::in_stmts(&mut copy, &mut |_| count += 1);
    count
}

/// Whether a loop's body has a `break` or `continue` of its own, on a line or written in one, as
/// `item = first(items) else continue`. Copied inside the yield function's loops, those would mean
/// something else.
fn exits_loop(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| {
        read::line_cases(stmt).into_iter().any(exits_loop)
            || match &stmt.kind {
                StmtKind::Break | StmtKind::Continue => true,
                StmtKind::If { branches, otherwise } => {
                    branches.iter().any(|(_, body)| exits_loop(body))
                        || otherwise.as_deref().is_some_and(exits_loop)
                }
                StmtKind::With { body, .. } | StmtKind::OnFailure { body, .. } => exits_loop(body),
                _ => false,
            }
    })
}

/// Each `yield` becomes a scope with the item in the loop's names, running the loop's body.
/// When that can stop everything, whatever it's inside goes on to stop too.
fn replace_yields(body: &mut Vec<Stmt>, names: &[String], run: &[Stmt], stop: Option<&str>, span: Span) {
    let mut at = 0;
    while at < body.len() {
        let Some(stmt) = body.get_mut(at) else { return };
        let mut check = false;
        match &mut stmt.kind {
            StmtKind::Yield(value) => {
                let item = item_then_body(names, value.clone(), run);
                let always = Expr { kind: ExprKind::Bool(true), span: stmt.span };
                stmt.kind = StmtKind::If { branches: vec![(always, item)], otherwise: None };
                check = true;
            }
            StmtKind::If { branches, otherwise } => {
                for (_, body) in branches {
                    replace_yields(body, names, run, stop, span);
                }
                if let Some(body) = otherwise {
                    replace_yields(body, names, run, stop, span);
                }
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } => {
                check = yields(body) > 0;
                replace_yields(body, names, run, stop, span);
            }
            _ => {}
        }
        if let (true, Some(stop)) = (check, stop) {
            let leave = Stmt { kind: StmtKind::Break, span };
            let kind = StmtKind::If { branches: vec![(name_at(stop, span), vec![leave])], otherwise: None };
            body.insert(at + 1, Stmt { kind, span });
            at += 1;
        }
        at += 1;
    }
}

#[cfg(test)]
mod tests {
    use crate::{Item, Stmt};

    /// The statements of a loop's body, written as a function's.
    fn body(lines: &str) -> Vec<Stmt> {
        let source = format!("def f():\n{lines}");
        let module = crate::parse(&source).unwrap();
        let Some(Item::Function(def)) = module.items.into_iter().next() else {
            panic!("no function: {source}")
        };
        def.body
    }

    /// A way out counts wherever it's written in a line, and one inside another loop's body, or in
    /// an arrow function, is that one's own.
    #[test]
    fn a_way_out_is_seen_wherever_its_written() {
        let exits = |lines: &str| super::exits_loop(&body(lines));
        assert!(exits("    if a:\n        break\n"));
        assert!(exits("    with a() as b:\n        continue\n"));
        assert!(exits("    x = a() else continue\n"));
        assert!(exits("    print(1, (a() else break) + 2)\n"));
        assert!(exits("    if (a() else break) > 1:\n        pass\n"));
        assert!(exits("    for x in range(a() else break):\n        pass\n"));
        assert!(exits("    while (a() else continue) > 1:\n        pass\n"));
        assert!(exits(
            "    match a:\n        case 1:\n            x = b() else break\n        case _:\n            pass\n"
        ));
        assert!(!exits("    x = a() else 1\n"));
        assert!(!exits("    x = a() else return\n"));
        assert!(!exits("    for x in a:\n        y = b() else break\n        continue\n"));
        assert!(!exits("    while a:\n        break\n"));
    }

    /// In the one-time loop a body is copied into, each `continue` leaves it, and each `break` says
    /// to stop first. A `continue` written in a line stayed one, and went round for ever.
    #[test]
    fn every_way_out_leaves_the_one_time_loop() {
        let written = |lines: &str| {
            let mut copy = body(lines);
            super::rewrite_exits(&mut copy, "stop");
            let shown = format!("{copy:?}");
            let count = |what: &str| shown.matches(what).count();
            (count("kind: Continue"), count("Name(\"stop\")"), count("kind: Break"))
        };
        assert_eq!(written("    x = a() else continue\n"), (0, 0, 1));
        assert_eq!(written("    x = a() else break\n"), (0, 1, 1));
        assert_eq!(written("    if (a() else break) > (b() else continue):\n        break\n"), (0, 2, 3));
        assert_eq!(written("    for x in range(a() else break):\n        continue\n"), (1, 1, 1));
        assert_eq!(written("    with a() as b:\n        continue\n"), (0, 0, 1));
    }
}
