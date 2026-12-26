//! Writes `shared T` and `lock` in as what the compiler builds today, once a program checks:
//! one `shared` declaration, `Shared__[T]`, holds one field, `value: T`, and a written `shared T`
//! then means it given that type, so every message still says what was written, and
//! `lock x as ref s:` becomes `with x as ref s__lock:` with each `s` read as `s__lock.value`.
//! `shared s = e` builds one around `e`. It's the only place that knows how they're run, so a
//! native `shared T`, and the rollback a crash in a lock takes, can replace it alone.

use std::collections::BTreeMap;

use fennec_syntax::{
    Arg, Expr, ExprKind, Field, FnDef, Generic, Item, Module, SHARED_DECLARATION, Span, Stmt, StmtKind,
    TypeDef, TypeExpr,
};

use crate::lock::SHARED;
use crate::types::Type;

/// What a lowering writes in, and what it found.
struct Lowering<'d> {
    /// The type each `shared name = value` holds, by the name's span.
    declared: &'d BTreeMap<(u32, u32), Type>,
    /// Whether a `shared` type or value is written, which needs the declaration.
    holds: bool,
    /// Whether anything was written in.
    changed: bool,
}

/// What ends the name a lowered `lock` gives what it holds: `s__lock` for `lock x as ref s:`.
pub(crate) const HELD: &str = "__lock";

/// The name a `lock` gave what it holds, by its handle's: `s` for `s__lock`.
pub fn held_name(handle: &str) -> Option<&str> {
    handle.strip_suffix(HELD)
}

/// A place as the program writes it, its names as they were before anything told them apart: `mine`
/// for `mine__lend1`, whose `with` source was written in where it's called, `unit` for `unit'1`, and
/// `log[at]` for `log__lock.value[at]`, what a `lock` holds.
#[must_use]
pub fn place_as_written(place: &str) -> String {
    let in_name = |c: char| c.is_alphanumeric() || c == '_' || c == fennec_syntax::visit::HIDDEN;
    let mut shown = String::with_capacity(place.len());
    let mut rest = place;
    while !rest.is_empty() {
        let (name, after) = rest.split_at(rest.find(|c| !in_name(c)).unwrap_or(rest.len()));
        let name = fennec_syntax::reused::as_written(crate::lend_lowering::before_hidden(name));
        rest = after;
        if let Some(held) = held_name(name) {
            shown.push_str(held);
            rest = after.strip_prefix(".value").unwrap_or(after);
        } else {
            shown.push_str(name);
        }
        let between = rest.find(in_name).unwrap_or(rest.len());
        shown.push_str(rest.get(..between).unwrap_or_default());
        rest = rest.get(between..).unwrap_or_default();
    }
    shown
}

/// Lowers every `shared T`, `shared s = e` and `lock` in `module`, saying whether there were any.
pub(crate) fn lower(module: &mut Module, declared: &BTreeMap<(u32, u32), Type>) -> bool {
    let mut lowering = Lowering { declared, holds: false, changed: false };
    for item in &mut module.items {
        match item {
            Item::Function(def) => lowering.function(def),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => lowering.type_def(def),
            Item::Extend(extension) => extension.methods.iter_mut().for_each(|def| lowering.function(def)),
            Item::Interface(interface) => interface.methods.iter_mut().for_each(|def| lowering.function(def)),
            Item::Test(test) => {
                for param in test.capabilities.iter_mut().chain(&mut test.inputs) {
                    lowering.written(param.ty.as_ref());
                }
                lowering.stmts(&mut test.body);
            }
            Item::TypeAlias { ty, .. } => lowering.written(Some(ty)),
            Item::Const { ty, value, .. } => {
                lowering.written(ty.as_ref());
                lowering.exprs(value);
            }
            Item::Stmt(stmt) => lowering.stmts(std::slice::from_mut(stmt)),
            Item::Import(_) => {}
        }
    }
    // The declaration an earlier lowering of the same program made is there already.
    let is_made = |item: &Item| matches!(item, Item::Struct(def) if def.name == SHARED_DECLARATION);
    if !lowering.holds || module.items.iter().any(is_made) {
        return lowering.changed;
    }
    crate::lend_lowering::past_std_written(module);
    module.items.push(Item::Struct(declaration()));
    true
}

/// `shared struct Shared__[T]`, holding `value: T`: what every `shared T` is.
fn declaration() -> TypeDef {
    let span = Span::default();
    let held = "T".to_owned();
    let value = Field {
        name: "value".to_owned(),
        ty: Some(TypeExpr { name: held.clone(), args: Vec::new(), optional: false, span }),
        default: None,
        rule: None,
        annotations: Vec::new(),
        span,
    };
    TypeDef {
        name: SHARED_DECLARATION.to_owned(),
        generics: vec![Generic { name: held, bounds: Vec::new(), span }],
        fields: vec![value],
        cases: Vec::new(),
        methods: shown(),
        shared: true,
        span,
    }
}

/// How a `shared` value is shown, printed, in an f-string, by `str` or in a failed `assert`: as
/// what it holds, read under its lock, which a method of a `shared` declaration takes. Inside
/// another value, as a list or a struct, it's shown by `SHARED_WITHIN`, as what it holds shows
/// there: text in quotes. Inside a lock body nothing can show one, as nothing can pass one to a call
/// there, so showing it never waits on a lock its own thread holds.
fn shown() -> Vec<FnDef> {
    let within = fennec_syntax::SHARED_WITHIN;
    let text = format!(
        "struct Shown:\n    def str(self, ref out: StrWriter):\n        out.value(self.value)\n    def {within}(self, ref out: StrWriter):\n        out.write(repr(self.value))\n"
    );
    let parsed = crate::lend_lowering::parsed_as_std(&text);
    match parsed.and_then(|parsed| parsed.items.into_iter().next()) {
        Some(Item::Struct(def)) => def.methods,
        _ => Vec::new(),
    }
}

impl Lowering<'_> {
    fn type_def(&mut self, def: &mut TypeDef) {
        for field in def.fields.iter_mut().chain(def.cases.iter_mut().flat_map(|case| &mut case.fields)) {
            self.written(field.ty.as_ref());
            field.default.iter_mut().chain(field.rule.iter_mut()).for_each(|value| self.exprs(value));
        }
        for method in &mut def.methods {
            self.function(method);
        }
    }

    fn function(&mut self, def: &mut FnDef) {
        for param in &mut def.params {
            self.written(param.ty.as_ref());
        }
        self.written(def.ret.as_ref());
        self.written(def.fails.as_ref());
        self.stmts(&mut def.body);
    }

    /// Whether a written type holds a `shared T`, here or anywhere inside it.
    fn written(&mut self, ty: Option<&TypeExpr>) {
        let Some(ty) = ty else { return };
        self.holds |= ty.name == SHARED;
        ty.args.iter().for_each(|arg| self.written(Some(arg)));
    }

    fn stmts(&mut self, body: &mut [Stmt]) {
        for stmt in body {
            self.stmt(stmt);
        }
    }

    /// `shared name = value` as `name: shared T = Shared__(value=value)`, where `T` is what the
    /// checker found it holds.
    fn made(&mut self, target: Span, value: &mut Expr, ty: &mut Option<TypeExpr>) {
        // The held type, written in as a written type built from it, never as text, so a program's
        // own type the checker holds under a name no source can write, as `Log'`, comes through as
        // it is.
        let held = self.declared.get(&(target.start, target.end));
        let Some(held) = held.and_then(|held| held.written(Span::default())) else { return };
        self.holds = true;
        // Types are found by span, so what's made has spans of its own: the call runs from the name
        // to the value's end, and its callee is empty.
        let span = value.span;
        let given = std::mem::replace(value, Expr { kind: ExprKind::None, span });
        let at = Span { start: target.start, end: target.start };
        let callee = Box::new(Expr { kind: ExprKind::Name(SHARED_DECLARATION.to_owned()), span: at });
        let arg = Arg { name: Some("value".to_owned()), is_mut: false, value: given };
        // A value written in, as a `ref` name's place is, is in no text to run to.
        let whole = if crate::lend_lowering::written_in(span) {
            crate::lend_lowering::here(span)
        } else {
            Span { start: target.start, end: span.end }
        };
        *value = Expr { kind: ExprKind::Call { callee, args: vec![arg] }, span: whole };
        *ty = Some(TypeExpr {
            name: SHARED.to_owned(),
            args: vec![held],
            optional: false,
            span: Span::default(),
        });
    }

    fn stmt(&mut self, stmt: &mut Stmt) {
        match &mut stmt.kind {
            StmtKind::Assign { target, value, ty, .. } => {
                let shared = ty.as_ref().is_some_and(|ty| ty.name == SHARED && ty.args.is_empty());
                if shared {
                    self.made(target.span, value, ty);
                } else {
                    self.written(ty.as_ref());
                }
                self.exprs(value);
            }
            StmtKind::With { value, names, body, lock } => {
                self.exprs(value);
                if std::mem::take(lock) {
                    self.changed = true;
                    let renamed: Vec<(String, String)> = names
                        .iter()
                        .map(|held| (held.name.clone(), format!("{}{HELD}", held.name)))
                        .collect();
                    for (held, (_, handle)) in names.iter_mut().zip(&renamed) {
                        held.name.clone_from(handle);
                    }
                    // Each use of a held name means what's locked, but not a use under something
                    // in the block that names it again.
                    let held: Vec<String> = renamed.iter().map(|(held, _)| held.clone()).collect();
                    fennec_syntax::sight::uses_in_sight(body, &held, &mut |expr| {
                        if let ExprKind::Name(name) = &expr.kind
                            && let Some((_, handle)) = renamed.iter().find(|(held, _)| held == name)
                        {
                            let at = handle_span(expr.span);
                            let object = Box::new(Expr { kind: ExprKind::Name(handle.clone()), span: at });
                            expr.kind = ExprKind::Attr { object, name: "value".to_owned(), optional: false };
                        }
                    });
                }
                self.stmts(body);
            }
            StmtKind::If { branches, otherwise } => {
                for (cond, body) in branches {
                    self.exprs(cond);
                    self.stmts(body);
                }
                if let Some(otherwise) = otherwise {
                    self.stmts(otherwise);
                }
            }
            StmtKind::While { cond, body } => {
                self.exprs(cond);
                self.stmts(body);
            }
            StmtKind::For { iter, body, .. } => {
                self.exprs(iter);
                self.stmts(body);
            }
            StmtKind::OnFailure { cleanup, body, .. } => {
                self.stmts(cleanup);
                self.stmts(body);
            }
            StmtKind::Def(def) => self.function(def),
            StmtKind::Expr(value)
            | StmtKind::Fail(value)
            | StmtKind::Yield(value)
            | StmtKind::Assert(value)
            | StmtKind::Return(Some(value)) => self.exprs(value),
            StmtKind::Lend { value, otherwise, .. } => {
                self.exprs(value);
                self.stmts(otherwise);
            }
            StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue | StmtKind::Pass => {}
        }
    }

    /// The statements in a `match`'s arms, anywhere in `value`.
    fn exprs(&mut self, value: &mut Expr) {
        fennec_syntax::visit::all_outer_cases(value, &mut |body| self.stmts(body));
    }
}

/// Where a lowered lock's handle is, read in place of the name at `named`: empty at the name's
/// start, so its type, found by span, isn't the value's. A name another lowering wrote in, like a
/// local `ref`'s place, is empty already, so its handle gets a span of its own.
fn handle_span(named: Span) -> Span {
    if named.start == named.end {
        crate::lend_lowering::here(named)
    } else {
        Span { start: named.start, end: named.start }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_place_is_shown_as_the_program_writes_it() {
        for (place, written) in [
            ("mine__lend1", "mine"),
            ("unit'1.tags", "unit.tags"),
            ("log__lock.value", "log"),
            ("log__lock__lend2.value.rows[at'3].name", "log.rows[at].name"),
            ("held.value", "held.value"),
            ("rows[...][0]", "rows[...][0]"),
        ] {
            assert_eq!(super::place_as_written(place), written);
        }
    }
}
