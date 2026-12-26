//! Names across a kit's files. Every file of a kit shares one set of top-level names, and a
//! file uses another file's names only after importing them: `from enemies import spawn`,
//! or `import enemies` and then `enemies.spawn`. Uses of the second kind are rewritten to the
//! plain name, so the merged module reads like one file.
//!
//! A kit's dependencies are merged in too. Each kit's names are its own: everything a dependency
//! defines has its kit's name put in front of it in the merged module, joined by a mark no program
//! can write, and another kit reaches only what it marks `export`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use fennec_syntax::{
    Diagnostic, Expr, ExprKind, FStrPart, FnDef, Generic, Item, Module, Pattern, Span, Stmt, StmtKind,
    TypeExpr,
};

use crate::load::{File, is_std};
use crate::names::{Looking, Reads, gather};

/// A file's rewriting from the load before, and what it read of the other files' names.
pub(crate) struct Before {
    pub(crate) module: Arc<Module>,
    pub(crate) reads: Arc<Reads>,
}

/// What `resolve` gives back: what each file's rewriting read of the other files' names, when
/// noting, and how many files took their rewriting from the load before.
pub(crate) struct Resolved {
    pub(crate) reads: Vec<Option<Arc<Reads>>>,
    pub(crate) kept: usize,
}

/// Checks every file's imports and the names it uses from other files.
///
/// `before` holds, by file, a rewriting from the load before of a file that's as it was then, in
/// a load of the same files in the same order. It's taken when the other files' names answer all
/// it read as they did then, since it would come out the same. With `noting`, what each file's
/// rewriting read is given back for the load after.
pub(crate) fn resolve(
    files: &mut [File],
    errors: &mut Vec<Diagnostic>,
    mut before: Vec<Option<Before>>,
    noting: bool,
) -> Resolved {
    let kit = gather(files, errors);
    let index: HashMap<String, usize> =
        files.iter().enumerate().map(|(at, file)| (file.name.clone(), at)).collect();
    let mut resolved = Resolved { reads: Vec::with_capacity(files.len()), kept: 0 };
    for (at, file) in files.iter_mut().enumerate() {
        if let Some(before) = before.get_mut(at).and_then(Option::take)
            && before.reads.hold(&kit)
        {
            file.module = before.module;
            resolved.reads.push(Some(before.reads));
            resolved.kept += 1;
            continue;
        }
        let mut scope = Resolver {
            kit: Looking::new(&kit, noting),
            file: at,
            imported: HashMap::new(),
            renamed: HashMap::new(),
            bound: HashSet::new(),
            modules: HashMap::new(),
            std_modules: HashSet::new(),
            locals: Locals::default(),
            errors: &mut *errors,
        };
        for item in &file.module.items {
            let Item::Import(import) = item else { continue };
            if is_std(import) {
                for (bound, original) in std_bound(import) {
                    scope.bind_import(&bound, &original, import.span);
                }
                scope.std_modules.extend(std_aliases(import));
                continue;
            }
            let module = import.module.join(".");
            // `from game import physics` binds the module `game.physics`, when there is one.
            let mut names = Vec::new();
            for (name, bound) in import.bound() {
                match index.get(&format!("{module}.{name}")) {
                    Some(&from) => {
                        scope.bind_import(bound, name, import.span);
                        scope.modules.insert(bound.to_owned(), from);
                    }
                    None => names.push((name.to_owned(), bound.to_owned())),
                }
            }
            if let Some(&from) = index.get(&module)
                && (import.names.is_empty() || !names.is_empty())
            {
                scope.import(&module, &names, import.alias.as_deref(), from, import.span);
            }
        }
        // A module the load before kept is copied here, as it was before this rewriting.
        let module = Arc::make_mut(&mut file.module);
        for item in &mut module.items {
            scope.item(item);
        }
        if !file.prefix.is_empty() {
            for item in &mut module.items {
                name_with_prefix(item, &file.prefix);
            }
        }
        resolved.reads.push(scope.kit.into_reads().map(Arc::new));
    }
    resolved
}

/// What's wrong with a name a file imports from the standard library that another of the kit's files
/// declares.
fn clashes_with_std(name: &str, declared: &str, span: Span) -> Diagnostic {
    let renamed = format!("rename the one in {declared}");
    let is_type = name.starts_with(|c: char| c.is_ascii_uppercase());
    let help =
        if is_type { renamed } else { format!("{renamed}, or give the import another name with `as`") };
    Diagnostic::new(format!("`{name}` is imported here, and {declared} defines a `{name}` too"), span)
        .with_help(format!("a kit's files share one set of top-level names: {help}"))
}

/// Renames what an item defines to what the merged module calls it.
fn name_with_prefix(item: &mut Item, prefix: &str) {
    let name = match item {
        Item::Function(def) => &mut def.name,
        Item::Struct(def) | Item::Enum(def) | Item::Error(def) => &mut def.name,
        Item::Interface(interface) => &mut interface.name,
        Item::TypeAlias { name, .. } | Item::Const { name, .. } => name,
        Item::Extend(_) | Item::Import(_) | Item::Test(_) | Item::Stmt(_) => return,
    };
    *name = format!("{prefix}{name}");
}

/// The names in sight of the code being walked that the function there binds itself, innermost
/// last, and how many times each is there.
#[derive(Default)]
struct Locals {
    names: Vec<String>,
    counts: HashMap<String, usize>,
}

impl Locals {
    fn bind(&mut self, name: &str) {
        self.names.push(name.to_owned());
        *self.counts.entry(name.to_owned()).or_default() += 1;
    }

    fn contains(&self, name: &str) -> bool {
        self.counts.get(name).is_some_and(|&count| count > 0)
    }

    /// Takes the names bound since there were `kept` out of sight.
    fn leave(&mut self, kept: usize) {
        for name in self.names.drain(kept..) {
            if let Some(count) = self.counts.get_mut(&name) {
                *count -= 1;
            }
        }
    }
}

/// Walks one file, checking the names it uses, each as what's in sight where it's written, as the
/// checker reads it (`fennec_syntax::sight`): a comprehension's names end with it, a block's with
/// the block, and a name means an import until it's given a value.
struct Resolver<'a> {
    /// The other files' names, through what notes what's read of them.
    kit: Looking<'a>,
    file: usize,
    /// Names brought in by `from module import name`, and the file each is from.
    imported: HashMap<String, usize>,
    /// What each name imported with `as` stands for: `make` for `spawn` after
    /// `from enemies import spawn as make`. Uses are rewritten to the name it stands for.
    renamed: HashMap<String, String>,
    /// Every name this file's imports bind.
    bound: HashSet<String>,
    /// Modules brought in whole by `import module`.
    modules: HashMap<String, usize>,
    /// Standard library modules imported whole, by the name they're used under, like
    /// `std.json` or `json`. The checker resolves their names.
    std_modules: HashSet<String>,
    locals: Locals,
    errors: &'a mut Vec<Diagnostic>,
}

impl Resolver<'_> {
    /// Notes a name an import binds, reporting one that's bound twice, defined in this file
    /// too, or one the language provides everywhere taken with `as`: a builtin's, as a local's
    /// can't be either (fennec#2832), or the two engines would each call a different one.
    fn bind_import(&mut self, bound: &str, original: &str, span: Span) {
        if bound != original
            && (fennec_check::provided_everywhere(bound) || fennec_check::reserved_name(bound))
        {
            self.errors.push(
                Diagnostic::new(format!("`{bound}` is a name the language provides everywhere"), span)
                    .with_help("pick another name after `as`"),
            );
        } else if !self.bound.insert(bound.to_owned()) {
            self.errors.push(
                Diagnostic::new(format!("`{bound}` is imported twice in this file"), span)
                    .with_help("give one of them another name with `as`"),
            );
        } else if self.kit.defines(self.file, bound) {
            self.errors.push(
                Diagnostic::new(format!("`{bound}` is already defined in this file"), span)
                    .with_help("give the import another name with `as`"),
            );
        }
    }

    fn import(
        &mut self,
        module: &str,
        names: &[(String, String)],
        alias: Option<&str>,
        from: usize,
        span: Span,
    ) {
        if names.is_empty() {
            let bound = alias.unwrap_or(module);
            self.bind_import(bound, module, span);
            self.modules.insert(bound.to_owned(), from);
        }
        for (name, bound) in names {
            if self.kit.provides(self.file, from, name) {
                self.bind_import(bound, name, span);
                self.imported.insert(bound.clone(), from);
                let merged = self.kit.merged(from, name);
                if *bound != merged {
                    self.renamed.insert(bound.clone(), merged);
                }
            } else {
                let problem = self.missing(module, name, from, span);
                self.errors.push(problem);
            }
        }
    }

    /// Why a module has no `name` for this file to use.
    fn missing(&self, module: &str, name: &str, owner: usize, span: Span) -> Diagnostic {
        if self.kit.defines(owner, name) {
            return Diagnostic::new(format!("`{module}` doesn't export `{name}`"), span)
                .with_help(self.kit.listing(self.file, owner));
        }
        Diagnostic::new(format!("`{module}` has nothing called `{name}`"), span)
            .with_help(self.kit.listing(self.file, owner))
    }

    /// Checks the bounds of type parameters.
    fn bounds(&mut self, generics: &mut [Generic]) {
        for bound in generics.iter_mut().flat_map(|generic| generic.bounds.iter_mut()) {
            self.ty(bound);
        }
    }

    fn item(&mut self, item: &mut Item) {
        match item {
            Item::Function(def) => self.def(def),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                let params: Vec<String> = def.generics.iter().map(|generic| generic.name.clone()).collect();
                // A field's rule reads the type's fields by name. Nothing else does: a method reads
                // them through `self`.
                let fields: Vec<String> = def.fields.iter().map(|field| field.name.clone()).collect();
                self.inside(&params, |this| {
                    this.bounds(&mut def.generics);
                    for field in def
                        .fields
                        .iter_mut()
                        .chain(def.cases.iter_mut().flat_map(|case| case.fields.iter_mut()))
                    {
                        this.optional_ty(field.ty.as_mut());
                        if let Some(default) = &mut field.default {
                            this.expr(default);
                        }
                        if let Some(rule) = &mut field.rule {
                            this.inside(&fields, |this| this.expr(rule));
                        }
                    }
                    for method in &mut def.methods {
                        this.def(method);
                    }
                });
            }
            Item::Interface(interface) => {
                for method in &mut interface.methods {
                    self.def(method);
                }
            }
            // The type has to be one this file can see, like any other name it uses, and one its
            // own kit declares: another kit's type keeps the methods its kit gave it.
            Item::Extend(extension) => {
                self.qualified(&mut extension.name, extension.span);
                self.own_kits_type(&extension.name, extension.span);
                let params: Vec<String> =
                    extension.generics.iter().map(|generic| generic.name.clone()).collect();
                self.inside(&params, |this| {
                    this.bounds(&mut extension.generics);
                    for method in &mut extension.methods {
                        this.def(method);
                    }
                });
            }
            Item::TypeAlias { ty, .. } => self.ty(ty),
            Item::Const { ty, value, .. } => {
                self.optional_ty(ty.as_mut());
                self.expr(value);
            }
            Item::Test(test) => {
                for input in &mut test.inputs {
                    self.optional_ty(input.ty.as_mut());
                }
                let inputs: Vec<String> = test.inputs.iter().map(|input| input.name.clone()).collect();
                self.inside(&inputs, |this| this.stmts(&mut test.body));
            }
            Item::Import(_) | Item::Stmt(_) => {}
        }
    }

    /// Walks what sees `names` too, which are out of sight after it.
    fn inside<N: AsRef<str>>(&mut self, names: &[N], walk: impl FnOnce(&mut Self)) {
        let kept = self.locals.names.len();
        for name in names {
            self.locals.bind(name.as_ref());
        }
        walk(self);
        self.locals.leave(kept);
    }

    fn def(&mut self, def: &mut FnDef) {
        let generics: Vec<String> = def.generics.iter().map(|generic| generic.name.clone()).collect();
        self.inside(&generics, |this| {
            this.bounds(&mut def.generics);
            for param in &mut def.params {
                this.optional_ty(param.ty.as_mut());
                if let Some(default) = &mut param.default {
                    this.expr(default);
                }
            }
            this.optional_ty(def.ret.as_mut());
            this.optional_ty(def.fails.as_mut());
            let params: Vec<String> = def.params.iter().map(|param| param.name.clone()).collect();
            this.inside(&params, |this| this.stmts(&mut def.body));
        });
    }

    /// A block: the names it gives end with it.
    fn stmts(&mut self, stmts: &mut [Stmt]) {
        self.inside::<&str>(&[], |this| {
            for stmt in stmts {
                this.stmt(stmt);
            }
        });
    }

    fn stmt(&mut self, stmt: &mut Stmt) {
        match &mut stmt.kind {
            StmtKind::Expr(expr) | StmtKind::Fail(expr) | StmtKind::Yield(expr) | StmtKind::Assert(expr) => {
                self.expr(expr);
            }
            StmtKind::Lend { value, otherwise, .. } => {
                self.expr(value);
                self.stmts(otherwise);
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
            }
            StmtKind::Assign { target, value, ty, op, .. } => {
                self.optional_ty(ty.as_mut());
                // The value is worked out first, so in `total = total(items)` it's the import's.
                self.expr(value);
                if op.is_none() {
                    self.bind_target(target);
                }
                self.expr(target);
            }
            StmtKind::If { branches, otherwise } => {
                for (cond, body) in branches {
                    self.expr(cond);
                    self.stmts(body);
                }
                if let Some(body) = otherwise {
                    self.stmts(body);
                }
            }
            StmtKind::While { cond, body } => {
                self.expr(cond);
                self.stmts(body);
            }
            StmtKind::For { names, iter, body, .. } => {
                self.expr(iter);
                self.inside(names, |this| this.stmts(body));
            }
            StmtKind::OnFailure { name, cleanup, body } => {
                self.inside(std::slice::from_ref(name), |this| this.stmts(cleanup));
                self.stmts(body);
            }
            StmtKind::With { value, names, body, .. } => {
                self.expr(value);
                let names: Vec<&str> = names.iter().map(|held| held.name.as_str()).collect();
                self.inside(&names, |this| this.stmts(body));
            }
            StmtKind::Def(def) => {
                self.locals.bind(&def.name);
                self.def(def);
            }
            StmtKind::Break | StmtKind::Continue | StmtKind::Pass => {}
        }
    }

    /// Binds the names an assignment declares: `name = ...` and `a, b = ...`.
    fn bind_target(&mut self, target: &Expr) {
        match &target.kind {
            ExprKind::Name(name) => self.locals.bind(name),
            ExprKind::Tuple(items) => {
                for item in items {
                    self.bind_target(item);
                }
            }
            _ => {}
        }
    }

    fn expr(&mut self, expr: &mut Expr) {
        if self.member(expr) || self.named_case(expr) {
            return;
        }
        let span = expr.span;
        match &mut expr.kind {
            ExprKind::Int(_)
            | ExprKind::Bytes(_)
            | ExprKind::Folder(_)
            | ExprKind::Duration(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::None
            | ExprKind::Variant(_) => {}
            ExprKind::Name(name) => self.name_in_place(name, span),
            ExprKind::FStr(parts) => {
                for part in parts {
                    if let FStrPart::Expr { expr, .. } = part {
                        self.expr(expr);
                    }
                }
            }
            ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
                self.exprs(items.iter_mut());
            }
            ExprKind::Dict(pairs) => self.exprs(pairs.iter_mut().flat_map(|(key, value)| [key, value])),
            // What it goes over is worked out before its names are bound.
            ExprKind::Comprehension { elem, value, names, iter, cond, .. } => {
                self.expr(iter);
                self.inside(names, |this| {
                    this.exprs(
                        std::iter::once(elem.as_mut()).chain(value.as_deref_mut()).chain(cond.as_deref_mut()),
                    );
                });
            }
            ExprKind::Unary { expr, .. } => self.expr(expr),
            ExprKind::Binary { lhs: first, rhs: second, .. }
            | ExprKind::Else { value: first, default: second, .. }
            | ExprKind::Index { object: first, index: second } => {
                self.exprs([first, second].into_iter().map(AsMut::as_mut));
            }
            ExprKind::Cond { then, cond, otherwise } => {
                self.exprs([then, cond, otherwise].into_iter().map(AsMut::as_mut));
            }
            ExprKind::Try { value, context } => {
                self.exprs([value.as_mut()].into_iter().chain(context.as_deref_mut()));
            }
            ExprKind::Call { callee, args } => {
                self.expr(callee);
                self.exprs(args.iter_mut().map(|arg| &mut arg.value));
            }
            ExprKind::Attr { object, .. } => self.expr(object),
            ExprKind::Slice { object, start, end } => {
                self.exprs(
                    [object.as_mut()].into_iter().chain(start.as_deref_mut()).chain(end.as_deref_mut()),
                );
            }
            ExprKind::Lambda { params, body } => self.inside(params, |this| this.expr(body)),
            ExprKind::Match { subject, arms } => {
                self.expr(subject);
                for arm in arms {
                    let header = arm.header();
                    let mut names = Vec::new();
                    self.pattern(&mut arm.pattern, header, &mut names);
                    self.inside(&names, |this| {
                        if let Some(guard) = &mut arm.guard {
                            this.expr(guard);
                        }
                        this.stmts(&mut arm.body);
                    });
                }
            }
        }
    }

    /// Writes the enum into a leading-dot case when only one enum this file can see has a
    /// case by that name. Returns whether it did.
    fn named_case(&self, expr: &mut Expr) -> bool {
        let ExprKind::Variant(case) = &expr.kind else { return false };
        let Some(owner) = self.only_visible(case) else { return false };
        fennec_syntax::visit::name_enum(expr, &owner);
        true
    }

    /// The one enum this file can see with a case called `case`, when enums in other files
    /// have a case by that name too. A leading-dot case looks only at the enums its file
    /// declares or imports, so a file the kit adds can't make it ambiguous.
    fn only_visible(&self, case: &str) -> Option<String> {
        let owners = self.kit.cases(case)?;
        if owners.len() < 2 {
            return None;
        }
        let visible: Vec<&(String, usize)> = owners
            .iter()
            .filter(|(owner, file)| {
                *file == self.file
                    || self.imported.get(owner) == Some(file)
                    || self.modules.values().any(|module| module == file)
            })
            .collect();
        match visible.as_slice() {
            [(owner, file)] => Some(self.kit.merged(*file, owner)),
            _ => None,
        }
    }

    fn exprs<'e>(&mut self, exprs: impl Iterator<Item = &'e mut Expr>) {
        for expr in exprs {
            self.expr(expr);
        }
    }

    /// What a case names from outside it, and in `names`, the names it binds for its guard and body.
    fn pattern(&mut self, pattern: &mut Pattern, span: Span, names: &mut Vec<String>) {
        match pattern {
            Pattern::Wildcard => {}
            Pattern::Bind(name) | Pattern::RefBind(name) | Pattern::MutBind(name) => names.push(name.clone()),
            Pattern::Literal(expr) => self.expr(expr),
            Pattern::Variant { name, dotted, args, .. } => {
                if !*dotted {
                    self.qualified(name, span);
                }
                for arg in args {
                    self.pattern(arg, span, names);
                }
            }
            Pattern::Tuple(items) | Pattern::List { items, .. } | Pattern::Or(items) => {
                for item in items {
                    self.pattern(item, span, names);
                }
            }
        }
    }

    /// The name a use stands for when it's an import's `as` name, or one a dependency defines, so
    /// the merged module uses the name it's defined under. A name in sight that the function binds
    /// itself hides the import.
    fn original(&mut self, used: &str) -> Option<String> {
        if self.locals.contains(used) {
            return None;
        }
        self.renamed
            .get(used)
            .cloned()
            .or_else(|| self.kit.defines(self.file, used).then(|| self.kit.merged(self.file, used)))
    }

    /// A top-level name of the merged module, written where something in sight may name it too: in
    /// `added(items)` under `for total in rows:`, where `added` stands for `total`.
    fn past_locals(&self, merged: String) -> String {
        if self.locals.contains(&merged) { fennec_syntax::sight::as_outer(&merged) } else { merged }
    }

    /// A name read in an expression, given back its original spelling when it has one.
    fn name_in_place(&mut self, name: &mut String, span: Span) {
        let used = name.clone();
        self.name(&used, span);
        if let Some(original) = self.original(&used) {
            *name = self.past_locals(original);
        }
    }

    /// Refuses extending `name`, as the merged module calls it, when another kit declares it: an
    /// extension there would change what that kit's own code does with its type, as `==` or `len`.
    fn own_kits_type(&mut self, name: &str, span: Span) {
        let Some(owner) = self.kit.owner(name) else { return };
        if !self.kit.apart(self.file, owner) {
            return;
        }
        let shown = name.rsplit(fennec_syntax::KIT_MARK).next().unwrap_or(name);
        let kit = self.kit.prefix(owner).unwrap_or("");
        let declared = match kit.strip_suffix(fennec_syntax::KIT_MARK) {
            Some(kit) => format!("the kit `{kit}`"),
            None => "the program's own kit".to_owned(),
        };
        self.errors.push(
            Diagnostic::new(format!("`{shown}` is declared in {declared}, so only that kit can extend it"), span)
                .with_help("an extension adds methods to one of this kit's own types; write a function that takes it instead"),
        );
    }

    /// Checks a name the file uses: it must be its own, imported, or not the kit's at all.
    fn name(&mut self, name: &str, span: Span) {
        if self.locals.contains(name) || self.kit.defines(self.file, name) || self.imported.contains_key(name)
        {
            return;
        }
        if let Some(owner) = self.kit.owner(&self.kit.merged(self.file, name)) {
            // Importing it from the other file too would only bind it twice.
            if self.bound.contains(name) {
                self.errors.push(clashes_with_std(name, self.kit.shown(owner), span));
                return;
            }
            let import = format!("from {} import {name}", self.kit.name(owner));
            let mut problem = Diagnostic::new(
                format!("`{name}` is defined in {}, which this file doesn't import", self.kit.shown(owner)),
                span,
            )
            .with_help(format!("add `{import}` at the top of this file"));
            // After the file's last import, when it has one.
            if let Some(at) = self.kit.imports_end(self.file) {
                problem = problem.with_fix(at, format!("\n{import}"));
            }
            self.errors.push(problem);
            return;
        }
        // A dependency reaches its own kit's names, what it imports and the language's. The
        // program's own names have no prefix in the merged module, so one a dependency writes
        // without defining it would be read as the program's, private ones included. A name the
        // language gives everywhere, like `round`, is the language's in a dependency, whatever
        // the program defines: the checker and lowering never reach the program's from there.
        if self.kit.is_dependency(self.file)
            && let Some(owner) = self.kit.owner(name)
            && self.kit.apart(self.file, owner)
            && !fennec_check::provided_everywhere(name)
            && !fennec_check::reserved_name(name)
        {
            self.errors.push(Diagnostic::new(format!("`{name}` doesn't exist"), span));
        }
    }

    /// Rewrites `module.name`, for a module imported whole, to `name`. Returns whether
    /// `expr` was one.
    fn member(&mut self, expr: &mut Expr) -> bool {
        let ExprKind::Attr { object, name, optional: false } = &expr.kind else { return false };
        let Some((module, owner)) = self.module(object) else {
            if let ExprKind::Name(short) = &object.kind
                && !self.locals.contains(short)
                && let Some(problem) = self.short_form(short, name, expr.span)
            {
                self.errors.push(problem);
                return true;
            }
            return false;
        };
        if self.kit.provides(self.file, owner, name) {
            expr.kind = ExprKind::Name(self.past_locals(self.kit.merged(owner, name)));
        } else {
            let problem = self.missing(&module, name, owner, expr.span);
            self.errors.push(problem);
        }
        true
    }

    /// The mistake of writing `physics.Body` after `import game.physics`, which binds `game`.
    fn short_form(&self, short: &str, member: &str, span: Span) -> Option<Diagnostic> {
        let full =
            self.modules.keys().find(|path| path.rsplit_once('.').is_some_and(|(_, last)| last == short))?;
        let (parent, _) = full.rsplit_once('.')?;
        let package = full.split('.').next().unwrap_or_default();
        Some(Diagnostic::new(format!("`{short}` isn't imported here"), span).with_help(format!(
            "`import {full}` binds `{package}`, so write `{full}.{member}`, or import it with `from {parent} import {short}`"
        )))
    }

    /// The module imported whole that `expr` names, like `physics` or `game.physics`.
    fn module(&self, expr: &Expr) -> Option<(String, usize)> {
        let path = dotted(expr)?;
        let first = path.split('.').next().unwrap_or_default();
        if self.locals.contains(first) {
            return None;
        }
        let owner = *self.modules.get(&path)?;
        Some((path, owner))
    }

    fn optional_ty(&mut self, ty: Option<&mut TypeExpr>) {
        if let Some(ty) = ty {
            self.ty(ty);
        }
    }

    /// Checks a written type, rewriting `physics.Body` to `Body`.
    fn ty(&mut self, ty: &mut TypeExpr) {
        self.qualified(&mut ty.name, ty.span);
        for arg in &mut ty.args {
            self.ty(arg);
        }
    }

    /// Checks a type or case name, rewriting `physics.Body` to `Body`.
    fn qualified(&mut self, name: &mut String, span: Span) {
        let Some((module, member)) = name.rsplit_once('.') else {
            let used = name.clone();
            self.name(&used, span);
            if let Some(original) = self.original(&used) {
                *name = original;
            }
            return;
        };
        if self.std_modules.contains(module) {
            return;
        }
        // `Kind.One` or `SqlError.Failed` in a `case`: a type this file declares or imports, under the
        // name it has here, and one of its cases, which the checker reads.
        if !module.contains('.')
            && !self.modules.contains_key(module)
            && (self.bound.contains(module) || self.kit.defines(self.file, module))
        {
            if let Some(original) = self.original(module) {
                *name = format!("{original}.{member}");
            }
            return;
        }
        // `ParseError.NotANumber`: a type, not a module, which the checker says has no such case.
        if module.starts_with(char::is_uppercase) && !module.contains('.') {
            let used = module.to_owned();
            self.name(&used, span);
            return;
        }
        // `physics.Kind.One`: one of the cases of a type in a module imported whole.
        if let Some((module, ty)) = module.rsplit_once('.')
            && let Some(&owner) = self.modules.get(module)
            && self.kit.provides(self.file, owner, ty)
        {
            *name = format!("{}.{member}", self.kit.merged(owner, ty));
            return;
        }
        match self.modules.get(module) {
            Some(&owner) if self.kit.provides(self.file, owner, member) => {
                *name = self.kit.merged(owner, member);
            }
            Some(&owner) => {
                let problem = self.missing(module, member, owner, span);
                self.errors.push(problem);
            }
            None => {
                let problem = self.short_form(module, member, span).unwrap_or_else(|| {
                    Diagnostic::new(format!("`{module}` isn't imported here"), span)
                        .with_help(format!("add `import {module}` at the top of this file"))
                });
                self.errors.push(problem);
            }
        }
    }
}

/// The names a standard library import binds to modules: `std.json` for `import std.json`,
/// and `json` for `from std import json`.
/// The names a standard library module is used under after an import: `json` after
/// `from std import json`, `std.json` after `import std.json`, `j` after `as j`.
fn std_aliases(import: &fennec_syntax::Import) -> Vec<String> {
    match (import.module.as_slice(), &import.alias) {
        ([_], _) => import.bound().map(|(_, bound)| bound.to_owned()).collect(),
        (_, Some(alias)) if import.names.is_empty() => vec![alias.clone()],
        (module, None) if import.names.is_empty() => vec![module.join(".")],
        _ => Vec::new(),
    }
}

/// Each name a standard library import binds, with what it stands for. `import std.json`
/// binds `std`, as in Python, which any number of imports can share, so it isn't listed.
fn std_bound(import: &fennec_syntax::Import) -> Vec<(String, String)> {
    match &import.alias {
        _ if !import.names.is_empty() => {
            import.bound().map(|(name, bound)| (bound.to_owned(), name.to_owned())).collect()
        }
        Some(alias) => vec![(alias.clone(), import.module.join("."))],
        None => Vec::new(),
    }
}

/// `a.b.c` for a chain of names and attributes.
fn dotted(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name.clone()),
        ExprKind::Attr { object, name, optional: false } => Some(format!("{}.{name}", dotted(object)?)),
        _ => None,
    }
}
