//! Names used again, told apart. A block can give a name that's already in sight to something
//! else for as long as the block runs, as `for unit in units:` does inside a function whose
//! parameter is `unit`. Each such name gets one nobody can write, `unit'1`, before the program's
//! checked, so nothing that goes by a name's spelling takes one for the other. A message shows it
//! as it was written.

use std::collections::BTreeSet;

use crate::ast::{Expr, ExprKind, FStrPart, FnDef, Item, MatchArm, Module, Pattern, Stmt, StmtKind};
use crate::visit::HIDDEN;

/// Gives each name a block uses again, while it's still in sight as something else, a name of its
/// own. What's an error only because the two are one name stays one: a second `mut` or `shared`,
/// and a `ref` into what it would hide.
pub fn reused_apart(module: &mut Module) {
    let top = top_names(module);
    let new = || Names { top: &top, in_sight: Vec::new(), left: Vec::new(), withs: 0, made: 0 };
    let function = |def: &mut FnDef| new().function(def);
    for item in &mut module.items {
        match item {
            Item::Function(def) => function(def),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                def.methods.iter_mut().for_each(function);
            }
            Item::Extend(extension) => extension.methods.iter_mut().for_each(function),
            Item::Interface(interface) => interface.methods.iter_mut().for_each(function),
            Item::Test(test) => {
                let mut names = new();
                for param in test.capabilities.iter().chain(&test.inputs) {
                    names.keep(&param.name);
                }
                names.block(&mut test.body);
            }
            Item::Const { value, .. } => new().expr(value),
            Item::TypeAlias { .. } | Item::Import(_) | Item::Stmt(_) => {}
        }
    }
}

/// A local's name as the program writes it: `unit` for the `unit'1` that `reused_apart` gives it.
#[must_use]
pub fn as_written(name: &str) -> &str {
    match name.split_once(HIDDEN) {
        Some((written, made)) if written != "_" && made.bytes().all(|b| b.is_ascii_digit()) => written,
        _ => name,
    }
}

/// The names the module's functions and constants have, those it imports among them.
fn top_names(module: &Module) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for item in &module.items {
        match item {
            Item::Function(def) => _ = names.insert(def.name.clone()),
            Item::Const { name, .. } => _ = names.insert(name.clone()),
            Item::Import(import) => names.extend(import.bound().map(|(_, bound)| bound.to_owned())),
            _ => {}
        }
    }
    names
}

/// The names in sight at one place in a function.
struct Names<'t> {
    /// The module's own functions and constants. One a `with` block gives to something else is told
    /// apart too, as the function is what it names again after the block.
    top: &'t BTreeSet<String>,
    /// Each name as it's written, with the one it goes by, innermost last.
    in_sight: Vec<(String, String)>,
    /// The names a `with` block has given to something, which are out of sight after it. A source's
    /// body is written in around the block, with nothing to end those, so the same name after it,
    /// in another `with` block say, is told apart too.
    left: Vec<String>,
    /// How many `with` blocks this is inside.
    withs: usize,
    /// How many of the function's names have been given another.
    made: usize,
}

impl Names<'_> {
    fn goes_by(&self, name: &str) -> Option<&str> {
        self.in_sight.iter().rev().find(|(written, _)| written == name).map(|(_, by)| by.as_str())
    }

    /// Puts a name in sight as it's written: a parameter's, which a call can say.
    fn keep(&mut self, name: &str) {
        self.in_sight.push((name.to_owned(), name.to_owned()));
    }

    /// Puts a name in sight that's one with the name already there, for an error that says so.
    fn same(&mut self, name: &mut String) {
        let by = self.goes_by(name).unwrap_or(name).to_owned();
        self.in_sight.push((std::mem::replace(name, by.clone()), by));
    }

    /// Puts a name in sight that's something new from here on.
    fn new_name(&mut self, name: &mut String) {
        // A name made here before, when it's all told apart again, is in sight as what it goes by.
        let taken =
            self.is_left(name) || self.in_sight.iter().any(|(written, by)| written == name || by == name);
        // Nor are `_` and what the checker leaves for its next check, `ref . = place`, names.
        if !taken || name == "_" || name.starts_with(&format!("_{HIDDEN}")) || name.starts_with('.') {
            return self.keep(name);
        }
        self.made += 1;
        let by = format!("{name}{HIDDEN}{}", self.made);
        self.in_sight.push((std::mem::replace(name, by.clone()), by));
    }

    /// `new_name`, or `same` where it's among `reaches`: a `ref` into what it would hide.
    fn new_name_past(&mut self, name: &mut String, reaches: Option<&[String]>) {
        if reaches.is_some_and(|reaches| reaches.contains(name)) {
            self.same(name);
        } else {
            self.new_name(name);
        }
    }

    fn new_names(&mut self, names: &mut [String]) {
        for name in names {
            self.new_name(name);
        }
    }

    /// Walks what `inside` does, then takes what it put in sight out again.
    fn within(&mut self, inside: impl FnOnce(&mut Self)) {
        let outside = self.in_sight.len();
        inside(self);
        self.in_sight.truncate(outside);
    }

    fn function(&mut self, def: &mut FnDef) {
        for param in &mut def.params {
            if let Some(default) = &mut param.default {
                self.expr(default);
            }
        }
        self.within(|names| {
            def.params.iter().for_each(|param| names.keep(&param.name));
            names.block(&mut def.body);
        });
    }

    fn block(&mut self, body: &mut [Stmt]) {
        self.within(|names| body.iter_mut().for_each(|stmt| names.stmt(stmt)));
    }

    fn stmt(&mut self, stmt: &mut Stmt) {
        let is_ref = stmt.kind.local_ref().is_some();
        match &mut stmt.kind {
            StmtKind::Expr(value)
            | StmtKind::Return(Some(value))
            | StmtKind::Fail(value)
            | StmtKind::Yield(value)
            | StmtKind::Assert(value) => self.expr(value),
            StmtKind::Assign { target, value, .. } if is_ref => {
                let reaches = roots(value);
                self.expr(value);
                if let ExprKind::Name(name) = &mut target.kind {
                    self.new_name_past(name, Some(&reaches));
                }
            }
            StmtKind::Assign { target, value, .. } => {
                self.expr(value);
                self.given(target);
            }
            StmtKind::If { branches, otherwise } => {
                for (cond, body) in branches {
                    self.expr(cond);
                    self.block(body);
                }
                self.block(otherwise.as_deref_mut().unwrap_or_default());
            }
            StmtKind::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            StmtKind::For { names: items, iter, body, .. } => {
                self.expr(iter);
                self.within(|names| {
                    names.new_names(items);
                    names.block(body);
                });
            }
            // `lock ref scores:` names what `scores` holds, inside, by the same name.
            StmtKind::With { value, names: held, body, lock } => {
                let reaches = lock.then(|| roots(value));
                self.expr(value);
                self.within(|names| {
                    for held in held {
                        names.new_name_past(&mut held.name, reaches.as_deref());
                    }
                    names.within(|names| {
                        let outside = names.in_sight.len();
                        names.withs += usize::from(!*lock);
                        for stmt in body {
                            names.stmt(stmt);
                        }
                        names.withs -= usize::from(!*lock);
                        let given = names.in_sight.iter().skip(outside).map(|(_, by)| by.clone());
                        names.left.extend(given);
                    });
                });
            }
            StmtKind::Def(def) => {
                self.given_first(&mut def.name);
                self.function(def);
            }
            StmtKind::OnFailure { name, cleanup, body } => {
                self.within(|names| {
                    names.keep(name);
                    names.block(cleanup);
                });
                self.block(body);
            }
            StmtKind::Lend { value, otherwise, .. } => {
                self.expr(value);
                self.block(otherwise);
            }
            StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue | StmtKind::Pass => {}
        }
    }

    /// Puts a name in sight that nothing in sight has, unless it's one a `with` block left.
    fn given_first(&mut self, name: &mut String) {
        if self.is_left(name) { self.new_name(name) } else { self.keep(name) }
    }

    /// Whether a name given here would be one with another past its `with` block, or a block before.
    fn is_left(&self, name: &str) -> bool {
        self.left.iter().any(|left| left == name) || (self.withs > 0 && self.top.contains(name))
    }

    /// What an assignment is to: a name in sight, or a new one, which stays in sight for the rest
    /// of its block.
    fn given(&mut self, target: &mut Expr) {
        match &mut target.kind {
            ExprKind::Name(name) if self.goes_by(name).is_none() => self.given_first(name),
            ExprKind::Tuple(targets) => targets.iter_mut().for_each(|target| self.given(target)),
            _ => self.expr(target),
        }
    }

    fn exprs<'e>(&mut self, values: impl IntoIterator<Item = &'e mut Expr>) {
        for value in values {
            self.expr(value);
        }
    }

    fn expr(&mut self, value: &mut Expr) {
        match &mut value.kind {
            ExprKind::Name(name) => {
                if let Some(by) = self.goes_by(name) {
                    by.to_owned().clone_into(name);
                }
            }
            ExprKind::Comprehension { elem, value, names: items, iter, cond, .. } => {
                self.expr(iter);
                self.within(|names| {
                    names.new_names(items);
                    for part in [Some(elem), value.as_mut(), cond.as_mut()].into_iter().flatten() {
                        names.expr(part);
                    }
                });
            }
            ExprKind::Lambda { params, body } => self.within(|names| {
                names.new_names(params);
                names.expr(body);
            }),
            ExprKind::Match { subject, arms } => {
                let reaches = roots(subject);
                self.expr(subject);
                for arm in arms {
                    self.arm(arm, &reaches);
                }
            }
            ExprKind::FStr(parts) => {
                for part in parts {
                    if let FStrPart::Expr { expr, .. } = part {
                        self.expr(expr);
                    }
                }
            }
            ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
                self.exprs(items);
            }
            ExprKind::Dict(items) => {
                for (key, value) in items {
                    self.expr(key);
                    self.expr(value);
                }
            }
            ExprKind::Unary { expr, .. } => self.expr(expr),
            ExprKind::Binary { lhs, rhs, .. } => self.exprs([&mut **lhs, &mut **rhs]),
            ExprKind::Cond { then, cond, otherwise } => {
                self.exprs([&mut **cond, &mut **then, &mut **otherwise]);
            }
            ExprKind::Else { value, default, .. } => self.exprs([&mut **value, &mut **default]),
            ExprKind::Try { value, context } => {
                self.expr(value);
                self.exprs(context.iter_mut().map(|context| &mut **context));
            }
            ExprKind::Call { callee, args } => {
                self.expr(callee);
                for arg in args {
                    self.expr(&mut arg.value);
                }
            }
            ExprKind::Attr { object, .. } => self.expr(object),
            ExprKind::Index { object, index } => self.exprs([&mut **object, &mut **index]),
            ExprKind::Slice { object, start, end } => {
                self.expr(object);
                self.exprs(start.iter_mut().chain(end).map(|bound| &mut **bound));
            }
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Duration(_)
            | ExprKind::Bytes(_)
            | ExprKind::Folder(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::None
            | ExprKind::Variant(_) => {}
        }
    }

    /// One case of a `match`. With a `ref` in it, it can't name a part after what the match is
    /// over, `reaches`.
    fn arm(&mut self, arm: &mut MatchArm, reaches: &[String]) {
        let reaches = arm.pattern.holds_ref().then_some(reaches);
        self.within(|names| {
            let outside = names.in_sight.len();
            names.pattern(&mut arm.pattern, outside, reaches);
            arm.guard.iter_mut().for_each(|guard| names.expr(guard));
            names.block(&mut arm.body);
        });
    }

    fn pattern(&mut self, pattern: &mut Pattern, outside: usize, reaches: Option<&[String]>) {
        match pattern {
            Pattern::Bind(name) | Pattern::RefBind(name) | Pattern::MutBind(name) => {
                // Each alternative of a `|` names the same parts.
                let here = self.in_sight.iter().skip(outside).find(|(written, _)| written == name);
                match here {
                    Some((_, by)) => by.clone_into(name),
                    None => self.new_name_past(name, reaches),
                }
            }
            Pattern::Literal(value) => self.expr(value),
            Pattern::Variant { args: parts, .. }
            | Pattern::Tuple(parts)
            | Pattern::List { items: parts, .. }
            | Pattern::Or(parts) => {
                for part in parts {
                    self.pattern(part, outside, reaches);
                }
            }
            Pattern::Wildcard => {}
        }
    }
}

/// The names of what a place is in, or each of several: `units` for `units[at].name`.
fn roots(place: &Expr) -> Vec<String> {
    match &place.kind {
        ExprKind::Name(name) => vec![name.clone()],
        ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => roots(object),
        ExprKind::Tuple(places) => places.iter().flat_map(roots).collect(),
        _ => Vec::new(),
    }
}
