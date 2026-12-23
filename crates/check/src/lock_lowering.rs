//! Writes `shared T` and `lock` in as what the compiler builds today, once a program checks:
//! each `shared T` is given a `shared` declaration holding one field, `value: T`, which the
//! written `shared T` then means, so every message still says what was written, and
//! `lock x as ref s:` becomes `with x as ref s__lock:` with each `s` read as `s__lock.value`.
//! `shared s = e` builds one around `e`. It's the only place that knows how they're run, so a
//! native `shared T`, and the rollback a crash in a lock takes, can replace it alone.

use std::collections::BTreeMap;

use fennec_syntax::{
    Arg, Expr, ExprKind, Field, FnDef, Item, Module, Span, Stmt, StmtKind, TypeDef, TypeExpr,
};

use crate::lock::SHARED;
use crate::types::Type;

/// What a lowering found to write in: the type each `shared` type it made holds, by its name.
struct Lowering<'d> {
    /// The type each `shared name = value` holds, by the name's span.
    declared: &'d BTreeMap<(u32, u32), Type>,
    made: BTreeMap<String, TypeExpr>,
    /// What each type alias the program declares stands for.
    aliases: BTreeMap<String, TypeExpr>,
    /// Whether anything was written in.
    changed: bool,
}

/// What ends the name a lowered `lock` gives what it holds: `s__lock` for `lock x as ref s:`.
pub(crate) const HELD: &str = "__lock";

/// The name a `lock` gave what it holds, by its handle's: `s` for `s__lock`.
pub fn held_name(handle: &str) -> Option<&str> {
    handle.strip_suffix(HELD)
}

/// Lowers every `shared T`, `shared s = e` and `lock` in `module`, saying whether there were any.
pub(crate) fn lower(module: &mut Module, declared: &BTreeMap<(u32, u32), Type>) -> bool {
    let aliases = module.items.iter().filter_map(|item| match item {
        Item::TypeAlias { name, ty, .. } => Some((name.clone(), ty.clone())),
        _ => None,
    });
    let aliases = aliases.collect();
    let mut lowering = Lowering { declared, made: BTreeMap::new(), aliases, changed: false };
    for item in &mut module.items {
        match item {
            Item::Function(def) => lowering.function(def),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => lowering.type_def(def),
            Item::Extend(extension) => extension.methods.iter_mut().for_each(|def| lowering.function(def)),
            Item::Interface(interface) => interface.methods.iter_mut().for_each(|def| lowering.function(def)),
            Item::Test(test) => {
                for param in test.capabilities.iter_mut().chain(&mut test.inputs) {
                    lowering.written(param.ty.as_mut());
                }
                lowering.stmts(&mut test.body);
            }
            Item::TypeAlias { ty, .. } => lowering.written(Some(ty)),
            Item::Const { ty, .. } => lowering.written(ty.as_mut()),
            Item::Stmt(stmt) => lowering.stmts(std::slice::from_mut(stmt)),
            Item::Import(_) => {}
        }
    }
    // A declaration made by an earlier lowering of the same program is there already.
    let declared: Vec<String> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Struct(def) => Some(def.name.clone()),
            _ => None,
        })
        .collect();
    lowering.made.retain(|name, _| !declared.contains(name));
    let changed = lowering.changed || !lowering.made.is_empty();
    if !lowering.made.is_empty() {
        crate::lend_lowering::past_std_written(module);
    }
    for (name, held) in lowering.made {
        let value = Field {
            name: "value".to_owned(),
            ty: Some(held),
            default: None,
            rule: None,
            annotations: Vec::new(),
            span: Span::default(),
        };
        module.items.push(Item::Struct(TypeDef {
            name,
            generics: Vec::new(),
            fields: vec![value],
            cases: Vec::new(),
            methods: shown().into_iter().collect(),
            shared: true,
            span: Span::default(),
        }));
    }
    changed
}

/// How a `shared` value is shown, printed, in an f-string, by `str` or in a failed `assert`: as
/// what it holds, read under its lock, which a method of a `shared` declaration takes. Inside a
/// lock body nothing can show one, as nothing can pass one to a call there, so showing it never
/// waits on a lock its own thread holds.
fn shown() -> Option<FnDef> {
    let text = "struct Shown:\n    def str(self, ref out: StrWriter):\n        out.value(self.value)\n";
    let parsed = crate::lend_lowering::parsed_as_std(text)?;
    match parsed.items.into_iter().next()? {
        Item::Struct(mut def) => def.methods.pop(),
        _ => None,
    }
}

/// The name of the `shared` declaration that holds a `held`, made from how it's written.
pub(crate) fn made_name(held: &str) -> String {
    fennec_syntax::shared_declaration(held)
}

impl Lowering<'_> {
    /// The `shared` declaration holding a `held`, made the first time it's asked for.
    fn made(&mut self, held: TypeExpr) -> String {
        let name = made_name(&crate::program::written(&held));
        self.made.entry(name.clone()).or_insert(held);
        name
    }

    fn type_def(&mut self, def: &mut TypeDef) {
        for field in def.fields.iter_mut().chain(def.cases.iter_mut().flat_map(|case| &mut case.fields)) {
            self.written(field.ty.as_mut());
        }
        for method in &mut def.methods {
            self.function(method);
        }
    }

    fn function(&mut self, def: &mut FnDef) {
        for param in &mut def.params {
            self.written(param.ty.as_mut());
        }
        self.written(def.ret.as_mut());
        self.written(def.fails.as_mut());
        self.stmts(&mut def.body);
    }

    /// The declaration for each `shared T`, here or anywhere inside a written type. What's
    /// written means that declaration once it exists, by the types its aliases stand for, so a
    /// `shared Shape` is the `shared Circle | Square` a value given to it is.
    fn written(&mut self, ty: Option<&mut TypeExpr>) {
        let Some(ty) = ty else { return };
        for arg in &mut ty.args {
            self.written(Some(arg));
        }
        if ty.name == SHARED
            && let [held] = ty.args.as_mut_slice()
        {
            *held = meant(held, &self.aliases, ALIASES_WITHIN);
            self.made(held.clone());
        }
    }

    /// The `value` of `shared name = value`, given to the declaration that holds its type.
    fn shared_made(&mut self, name: Span, value: &mut Expr, ty: &mut Option<TypeExpr>) {
        // The held type, written in as a written type built from it, never as text, so a
        // program's own type the checker holds under a name no source can write, as
        // `Log'`, comes through as it is.
        let held = self.declared.get(&(name.start, name.end));
        if let Some(held) = held.and_then(|held| held.written(Span::default())) {
            let made = self.made(held);
            // Types are found by span, so what's made has spans of its own: the call
            // runs from the name to the value's end, and its callee is empty.
            let span = value.span;
            let given = std::mem::replace(value, Expr { kind: ExprKind::None, span });
            let at = Span { start: name.start, end: name.start };
            let callee = Box::new(Expr { kind: ExprKind::Name(made), span: at });
            let arg = Arg { name: Some("value".to_owned()), is_mut: false, value: given };
            // A value written in, as a `ref` name's place is, is in no text to run to.
            let whole = if crate::lend_lowering::written_in(span) {
                crate::lend_lowering::here(span)
            } else {
                Span { start: name.start, end: span.end }
            };
            *value = Expr { kind: ExprKind::Call { callee, args: vec![arg] }, span: whole };
            *ty = None;
        }
    }

    fn stmts(&mut self, body: &mut [Stmt]) {
        for stmt in body {
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &mut Stmt) {
        match &mut stmt.kind {
            StmtKind::Assign { target, value, ty, .. } => {
                let shared = ty.as_ref().is_some_and(|ty| ty.name == SHARED && ty.args.is_empty());
                if shared {
                    self.shared_made(target.span, value, ty);
                } else {
                    self.written(ty.as_mut());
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

/// How many aliases one may stand for in turn. The checker refuses one that stands for itself.
const ALIASES_WITHIN: usize = 64;

/// A written type with what each alias in it stands for in its place, and a union's types in one
/// order, however it was written: the type the checker holds, written.
fn meant(ty: &TypeExpr, aliases: &BTreeMap<String, TypeExpr>, within: usize) -> TypeExpr {
    if let (Some(alias), [], Some(within)) =
        (aliases.get(&ty.name), ty.args.as_slice(), within.checked_sub(1))
    {
        let held = meant(alias, aliases, within);
        return TypeExpr { optional: ty.optional || held.optional, span: ty.span, ..held };
    }
    let mut args: Vec<TypeExpr> = ty.args.iter().map(|arg| meant(arg, aliases, within)).collect();
    if ty.name == "|" {
        let (unions, others): (Vec<_>, Vec<_>) =
            args.into_iter().partition(|arg| arg.name == "|" && !arg.optional);
        args = others.into_iter().chain(unions.into_iter().flat_map(|union| union.args)).collect();
        args.sort_by_key(crate::program::written);
    }
    TypeExpr { args, ..ty.clone() }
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
