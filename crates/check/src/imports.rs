//! Standard library types that exist only once imported, like `Deque` from
//! `std.collections`. Using one without its import is reported once, where it's first used.

use std::collections::BTreeSet;

use fennec_syntax::{
    Diagnostic, Expr, ExprKind, FStrPart, FnDef, Item, Module, Span, Stmt, StmtKind, TypeExpr,
};

use crate::messages::unknown_name;
use crate::program::Program;

struct Uses<'p> {
    program: &'p Program,
    reported: BTreeSet<String>,
    found: Vec<Diagnostic>,
}

/// The standard library types `module` uses without importing them.
pub(crate) fn unimported(module: &Module, program: &Program) -> Vec<Diagnostic> {
    unimported_but(module, program, &|_| false)
}

/// `unimported`, looking at no function or method that `passed` says was looked at already.
pub(crate) fn unimported_but(
    module: &Module,
    program: &Program,
    passed: &dyn Fn(&FnDef) -> bool,
) -> Vec<Diagnostic> {
    let mut uses = Uses { program, reported: BTreeSet::new(), found: Vec::new() };
    for item in &module.items {
        match item {
            Item::Function(def) if passed(def) => {}
            Item::Function(def) => uses.function(def),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                for field in def.fields.iter().chain(def.cases.iter().flat_map(|case| &case.fields)) {
                    uses.type_expr(field.ty.as_ref());
                    uses.expr(field.default.as_ref());
                    uses.expr(field.rule.as_ref());
                }
                for method in def.methods.iter().filter(|method| !passed(method)) {
                    uses.function(method);
                }
            }
            Item::TypeAlias { ty, .. } => uses.type_expr(Some(ty)),
            Item::Const { ty, value, .. } => {
                uses.type_expr(ty.as_ref());
                uses.expr(Some(value));
            }
            Item::Test(test) => {
                for input in &test.inputs {
                    uses.type_expr(input.ty.as_ref());
                }
                uses.stmts(&test.body);
            }
            Item::Extend(extension) => {
                for method in extension.methods.iter().filter(|method| !passed(method)) {
                    uses.function(method);
                }
            }
            Item::Stmt(stmt) => uses.stmt(stmt),
            Item::Interface(_) | Item::Import(_) => {}
        }
    }
    uses.found
}

impl Uses<'_> {
    fn name(&mut self, name: &str, span: Span) {
        // Only a type has to be imported, and a type's name starts with a capital, as
        // `importable_type` holds: most names are locals and functions, which this leaves at once
        // rather than looking each up as a type first.
        if !name.starts_with(|c: char| c.is_ascii_uppercase()) {
            return;
        }
        // A standard library source written in where it's used names its own types, and what
        // lowering writes in names the types the checker found, like a source's `T`, or what a
        // `shared` name holds, which is on no span: another file's function can give a type this
        // one never names.
        if span.in_prelude() || span == Span::default() || crate::lend_lowering::written_in(span) {
            return;
        }
        let defined_here = self.program.type_info(name).is_some_and(|info| !info.prelude);
        // `importable_type` reads through a module's source for the name, so what's quick comes first.
        if defined_here
            || self.program.imported_by(span, |imports| imports.types.get(name)).is_some()
            || self.std_constant(name)
            || fennec_syntax::importable_type(name).is_none()
            || !self.reported.insert(name.to_owned())
        {
            return;
        }
        self.found.push(unknown_name(name, span));
    }

    /// Whether `name` is one of std's constants, which is said where it's used without its import,
    /// as any name is: this check is for types.
    fn std_constant(&self, name: &str) -> bool {
        let suffix = format!(".{name}");
        self.program.constants.iter().any(|(key, entry)| entry.prelude && key.ends_with(&suffix))
    }

    fn function(&mut self, def: &FnDef) {
        for param in &def.params {
            self.type_expr(param.ty.as_ref());
        }
        self.type_expr(def.ret.as_ref());
        self.type_expr(def.fails.as_ref());
        self.stmts(&def.body);
    }

    fn type_expr(&mut self, ty: Option<&TypeExpr>) {
        let Some(ty) = ty else { return };
        self.name(&ty.name, ty.span);
        for arg in &ty.args {
            self.type_expr(Some(arg));
        }
    }

    fn stmts(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::Expr(value)
            | StmtKind::Fail(value)
            | StmtKind::Yield(value)
            | StmtKind::Assert(value) => {
                self.expr(Some(value));
            }
            StmtKind::Return(value) => self.expr(value.as_ref()),
            StmtKind::Assign { target, ty, value, .. } => {
                self.expr(Some(target));
                self.type_expr(ty.as_ref());
                self.expr(Some(value));
            }
            StmtKind::If { branches, otherwise } => {
                for (cond, body) in branches {
                    self.expr(Some(cond));
                    self.stmts(body);
                }
                self.stmts(otherwise.as_deref().unwrap_or_default());
            }
            StmtKind::While { cond: value, body }
            | StmtKind::For { iter: value, body, .. }
            | StmtKind::With { value, body, .. }
            | StmtKind::Lend { value, otherwise: body, .. } => {
                self.expr(Some(value));
                self.stmts(body);
            }
            StmtKind::OnFailure { cleanup, body, .. } => {
                self.stmts(cleanup);
                self.stmts(body);
            }
            StmtKind::Def(def) => self.function(def),
            StmtKind::Break | StmtKind::Continue | StmtKind::Pass => {}
        }
    }

    fn exprs<'e>(&mut self, exprs: impl IntoIterator<Item = &'e Expr>) {
        for expr in exprs {
            self.expr(Some(expr));
        }
    }

    fn expr(&mut self, expr: Option<&Expr>) {
        let Some(expr) = expr else { return };
        match &expr.kind {
            ExprKind::Name(name) => self.name(name, expr.span),
            ExprKind::Int(_)
            | ExprKind::Bytes(_)
            | ExprKind::Folder(_)
            | ExprKind::Duration(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::None
            | ExprKind::Variant(_) => {}
            ExprKind::FStr(parts) => self.exprs(parts.iter().filter_map(|part| match part {
                FStrPart::Expr { expr, .. } => Some(expr),
                FStrPart::Text(_) => None,
            })),
            ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => self.exprs(items),
            ExprKind::Dict(pairs) => self.exprs(pairs.iter().flat_map(|(key, value)| [key, value])),
            ExprKind::Comprehension { elem, value, iter, cond, .. } => {
                self.exprs(
                    [Some(elem), value.as_ref(), Some(iter), cond.as_ref()]
                        .into_iter()
                        .flatten()
                        .map(AsRef::as_ref),
                );
            }
            ExprKind::Unary { expr: inner, .. }
            | ExprKind::Attr { object: inner, .. }
            | ExprKind::Lambda { body: inner, .. } => {
                self.expr(Some(inner));
            }
            ExprKind::Binary { lhs, rhs, .. }
            | ExprKind::Index { object: lhs, index: rhs }
            | ExprKind::Else { value: lhs, default: rhs, .. } => self.exprs([lhs.as_ref(), rhs.as_ref()]),
            ExprKind::Cond { then, cond, otherwise } => {
                self.exprs([then.as_ref(), cond.as_ref(), otherwise.as_ref()]);
            }
            ExprKind::Try { value, context } => {
                self.expr(Some(value));
                self.expr(context.as_deref());
            }
            ExprKind::Call { callee, args } => {
                self.expr(Some(callee));
                self.exprs(args.iter().map(|arg| &arg.value));
            }
            ExprKind::Slice { object, start, end } => {
                self.expr(Some(object));
                self.expr(start.as_deref());
                self.expr(end.as_deref());
            }
            ExprKind::Match { subject, arms } => {
                self.expr(Some(subject));
                for arm in arms {
                    self.expr(arm.guard.as_ref());
                    self.stmts(&arm.body);
                }
            }
        }
    }
}
