//! What the name at a place in a program refers to.
//!
//! A walk through the code to that place keeps track of the names each block declares, so a
//! name finds the declaration it sees. Names are never redeclared in Fennec, so the first
//! declaration in scope is the one. A name declared nowhere in scope is one of the program's
//! top-level names, which a kit's files share.
//!
//! For `object.name`, what `name` is depends on the object's type. When the program checks,
//! its typed tree says; while it has mistakes, every member with that name is a candidate.

use fennec_syntax::{
    Arg, Expr, ExprKind, FStrPart, Field, FnDef, Generic, Item, MatchArm, Module, Pattern, Sources, Span,
    Stmt, StmtKind, TypeDef, TypeExpr,
};

/// What a name at a place refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// A name declared in a function: a parameter, an assignment, a loop's names, a nested
    /// `def`. `name_at` is where its name is written; `declared` is what declares it, as the
    /// typed tree keys it; `function` is the key of the function it's declared in.
    Local { name: String, name_at: Span, declared: Span, function: String },
    /// One of the program's top-level names: a function, type, constant or alias.
    Global(String),
    /// What an import from the standard library brings in: `loads` of its module `json`.
    Library { module: String, name: String },
    /// `.Case`: a case of the enum `of` says.
    Case { name: String, of: CaseOf },
    /// `object.name`, read in the function with key `function`.
    Member { object: Span, name: String, function: String },
    /// `Type.name`: a named constructor, a method or an enum case of a type named directly.
    TypeMember { owner: String, name: String },
    /// A kit's module, as `physics` in `physics.step` names it.
    Module(String),
    /// A parameter of the function with key `function`, as `limit=` names it at a call.
    Param { function: String, name: String },
    /// A field of an enum or error case, as `.Group(parts=...)` names it.
    CaseField { case: String, of: CaseOf, name: String },
    /// A parameter of `object.method`, as `name=` names it at a call, read in the function with
    /// key `function`.
    MethodParam { object: Span, method: String, name: String, function: String },
}

/// Which enum a case is of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CaseOf {
    /// The one with this name, as `Shape` in `Shape.Circle`.
    Named(String),
    /// The type of the value at `value`, in the function with key `function`: what a `match` is
    /// over, or `.Circle` itself.
    Typed { value: Span, function: String },
    /// Whichever has a case with the name.
    Any,
}

impl Target {
    /// Whether where this is declared depends on a value's type, as `unit.hp` does on what `unit`
    /// is. Any other is found by its name.
    pub(crate) fn by_type(&self) -> bool {
        matches!(
            self,
            Target::Member { .. }
                | Target::MethodParam { .. }
                | Target::Case { .. }
                | Target::CaseField { .. }
        )
    }

    /// The name as it's written.
    pub(crate) fn name(&self) -> &str {
        match self {
            Target::Local { name, .. }
            | Target::Global(name)
            | Target::Library { name, .. }
            | Target::Case { name, .. }
            | Target::Member { name, .. }
            | Target::TypeMember { name, .. }
            | Target::Module(name)
            | Target::Param { name, .. }
            | Target::CaseField { name, .. }
            | Target::MethodParam { name, .. } => name,
        }
    }
}

/// What the name at `at` refers to, if there's a name there.
pub(crate) fn target(module: &Module, sources: &Sources, at: u32) -> Option<Target> {
    finder(module, sources, at).found
}

/// What completing at a place needs to know about it.
pub(crate) struct Around {
    /// The names in scope where a name is written at the place, outermost first, each with what
    /// declares it.
    pub(crate) names: Vec<(String, Span)>,
    /// The innermost expression that ends at the place, with the key of the function it's in.
    pub(crate) ending: Option<(Span, String)>,
}

/// What's around `at`, for completing there.
pub(crate) fn around(module: &Module, sources: &Sources, at: u32) -> Around {
    let finder = finder(module, sources, at);
    Around { names: finder.seen, ending: finder.ending }
}

fn finder<'a>(module: &'a Module, sources: &'a Sources, at: u32) -> Finder<'a> {
    let mut finder = Finder {
        at,
        sources,
        module,
        scopes: Vec::new(),
        function: String::new(),
        owner: None,
        fields: Vec::new(),
        found: None,
        seen: Vec::new(),
        ending: None,
    };
    for item in &module.items {
        finder.item(item);
        if finder.found.is_some() {
            break;
        }
    }
    finder
}

/// Where `name` is written within `span`, as a whole word. The span itself when it isn't.
pub(crate) fn name_in(sources: &Sources, span: Span, name: &str) -> Span {
    written_in(sources, span, name).unwrap_or(span)
}

/// Where `name` is first written within `span`, as a whole word, if it is.
fn written_in(sources: &Sources, span: Span, name: &str) -> Option<Span> {
    let (_, text, base) = sources.file_at(span)?;
    let local = |at: u32| usize::try_from(at.saturating_sub(base)).unwrap_or(0);
    let written = text.get(local(span.start)..local(span.end).min(text.len()))?;
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let found = written.match_indices(name).find(|(at, _)| {
        let before = written.get(..*at).and_then(|text| text.chars().next_back());
        let after = written.get(at + name.len()..).and_then(|text| text.chars().next());
        !before.is_some_and(word) && !after.is_some_and(word)
    });
    let start = span.start.saturating_add(u32::try_from(found?.0).ok()?);
    Some(Span { start, end: start.saturating_add(u32::try_from(name.len()).ok()?) })
}

/// The name `except why:` gives the failure, where it's written and the block
/// that sees it. The name comes before the block, where the one case's span starts, as the last
/// word of that name on the line.
fn failure_written<'e>(sources: &Sources, handler: &'e Expr) -> Option<(&'e str, Span, &'e [Stmt])> {
    let (name, body) = handler.failure_named()?;
    let ExprKind::Match { arms, .. } = &handler.kind else { return None };
    let at = name_before(sources, arms.first()?.span.start, name)?;
    Some((name, at, body))
}

/// Where `name` is last written as a word on the line before `at`, if it is.
fn name_before(sources: &Sources, at: u32, name: &str) -> Option<Span> {
    let (_, text, base) = sources.file_at(Span { start: at, end: at })?;
    let end = usize::try_from(at.checked_sub(base)?).ok()?;
    let line = text.get(..end)?.rfind('\n').map_or(0, |newline| newline + 1);
    let written = text.get(line..end)?;
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let (offset, _) = written.rmatch_indices(name).find(|(found, _)| {
        let before = written.get(..*found).and_then(|text| text.chars().next_back());
        let after = written.get(found + name.len()..).and_then(|text| text.chars().next());
        !before.is_some_and(word) && !after.is_some_and(word)
    })?;
    let start = base + u32::try_from(line + offset).ok()?;
    Some(Span { start, end: start + u32::try_from(name.len()).ok()? })
}

/// The part of an import that lists the names it brings in: what follows `import`, past the
/// module's path, which may hold the same words.
pub(crate) fn imported_names(sources: &Sources, span: Span) -> Span {
    let Some((_, text, base)) = sources.file_at(span) else { return span };
    let local = |at: u32| usize::try_from(at.saturating_sub(base)).unwrap_or(0);
    let Some(written) = text.get(local(span.start)..local(span.end).min(text.len())) else { return span };
    let Some(at) = written.find(" import ") else { return span };
    let start = span.start.saturating_add(u32::try_from(at + " import ".len()).unwrap_or(0));
    Span { start, end: span.end }
}

/// What `name`, listed by `import`, is: the standard library's, or one of the program's own.
pub(crate) fn listed_name(import: &fennec_syntax::Import, name: &str) -> Target {
    library_name(import, name).unwrap_or_else(|| Target::Global(name.to_owned()))
}

fn library_name(import: &fennec_syntax::Import, name: &str) -> Option<Target> {
    match import.module.as_slice() {
        [std, module] if std == "std" => {
            Some(Target::Library { module: module.clone(), name: name.to_owned() })
        }
        _ => None,
    }
}

fn local(name: &str, name_at: Span, declared: Span, function: String) -> Target {
    Target::Local { name: name.to_owned(), name_at, declared, function }
}

struct Finder<'a> {
    at: u32,
    sources: &'a Sources,
    module: &'a Module,
    /// The names each open block declares, innermost last: name, where it's written, what
    /// declares it, and the key of the function it's in.
    scopes: Vec<Vec<(String, Span, Span, String)>>,
    /// The key of the function being walked, as the typed tree keys it.
    function: String,
    /// The type whose methods or fields are being walked, which `Self` is.
    owner: Option<String>,
    /// The fields a `where` rule can name, while the walk is in one.
    fields: Vec<(String, Target)>,
    found: Option<Target>,
    /// The names in scope when something was found, outermost first.
    seen: Vec<(String, Span)>,
    /// The innermost expression ending at the place, with its function's key.
    ending: Option<(Span, String)>,
}

impl Finder<'_> {
    fn contains(&self, span: Span) -> bool {
        span.start <= self.at && self.at <= span.end
    }

    fn found(&mut self, target: Target) {
        if self.found.is_none() {
            self.found = Some(target);
            self.seen = self
                .scopes
                .iter()
                .flatten()
                .map(|(name, _, declared, _)| (name.clone(), *declared))
                .collect();
        }
    }

    /// Declares `name`, written somewhere in `declared`. On the name itself, that's what the
    /// place refers to. One that isn't written there is the compiler's own, as what
    /// `except NotFound():` handles is, and nothing can be on it.
    fn declare(&mut self, name: &str, declared: Span) {
        if let Some(name_at) = written_in(self.sources, declared, name) {
            self.declare_at(name, name_at, declared);
        }
    }

    /// Declares `name`, written at `name_at`, in `declared`.
    fn declare_at(&mut self, name: &str, name_at: Span, declared: Span) {
        if self.contains(name_at) {
            self.found(local(name, name_at, declared, self.function.clone()));
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((name.to_owned(), name_at, declared, self.function.clone()));
        }
    }

    /// What declares `name` here: the innermost block that does, since a comprehension's name, or an
    /// arrow function's, can be one a block around it has too.
    fn lookup(&self, name: &str) -> Option<Target> {
        let (name, name_at, span, function) = self
            .scopes
            .iter()
            .rev()
            .find_map(|scope| scope.iter().find(|(declared, ..)| declared == name))?;
        Some(local(name, *name_at, *span, function.clone()))
    }

    /// On the name a declaration in `span` declares, that declaration is what's there.
    fn names(&mut self, span: Span, name: &str, target: impl FnOnce() -> Target) {
        if written_in(self.sources, span, name).is_some_and(|written| self.contains(written)) {
            self.found(target());
        }
    }

    /// The type parameters of a function, a type or an `extend`, with what bounds them.
    fn generics(&mut self, generics: &[Generic]) {
        for generic in generics {
            self.declare(&generic.name, generic.span);
            generic.bounds.iter().for_each(|bound| self.type_expr(Some(bound)));
        }
    }

    fn resolve(&self, name: &str) -> Target {
        let field = || self.fields.iter().find(|(field, _)| field == name).map(|(_, target)| target.clone());
        self.lookup(name).or_else(field).unwrap_or_else(|| self.top_level(name))
    }

    /// The top-level name `name` is: the standard library's, when this file imports it from there.
    fn top_level(&self, name: &str) -> Target {
        let file = |at: u32| self.sources.file_at(Span { start: at, end: at }).map(|(path, ..)| path);
        let here = file(self.at);
        let listed = self.module.items.iter().find_map(|item| match item {
            Item::Import(import)
                if import.bound().any(|names| names == (name, name)) && file(import.span.start) == here =>
            {
                library_name(import, name)
            }
            _ => None,
        });
        listed.unwrap_or_else(|| Target::Global(name.to_owned()))
    }

    fn scoped(&mut self, walk: impl FnOnce(&mut Self)) {
        self.scopes.push(Vec::new());
        walk(self);
        self.scopes.pop();
    }

    fn item(&mut self, item: &Item) {
        match item {
            Item::Function(def) => {
                self.names(def.span, &def.name, || Target::Global(def.name.clone()));
                self.function(def, def.name.clone());
            }
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                self.names(def.span, &def.name, || Target::Global(def.name.clone()));
                self.owner = Some(def.name.clone());
                self.scoped(|finder| finder.type_def(def));
            }
            Item::Interface(interface) => {
                self.names(interface.span, &interface.name, || Target::Global(interface.name.clone()));
                self.methods(&interface.name, &interface.methods);
            }
            Item::Extend(extension) => {
                self.names(extension.span, &extension.name, || Target::Global(extension.name.clone()));
                self.owner = Some(extension.name.clone());
                self.scoped(|finder| {
                    finder.generics(&extension.generics);
                    finder.methods(&extension.name, &extension.methods);
                });
            }
            Item::TypeAlias { name, ty, span } => {
                self.names(*span, name, || Target::Global(name.clone()));
                self.type_expr(Some(ty));
            }
            Item::Const { name, ty, value, span } => {
                self.names(*span, name, || Target::Global(name.clone()));
                self.type_expr(ty.as_ref());
                self.expr(value);
            }
            Item::Test(test) => {
                self.function = format!("test \"{}\"", test.name);
                self.scoped(|finder| {
                    for capability in &test.capabilities {
                        finder.type_expr(capability.ty.as_ref());
                        finder.declare(&capability.name, capability.span);
                    }
                    for input in &test.inputs {
                        finder.type_expr(input.ty.as_ref());
                        finder.declare(&input.name, input.span);
                    }
                    finder.type_expr(test.fails.as_ref());
                    finder.block(&test.body);
                });
            }
            Item::Import(import) => self.import(import),
            Item::Stmt(_) => {}
        }
    }

    /// What a struct, an enum or an error holds.
    fn type_def(&mut self, def: &TypeDef) {
        self.generics(&def.generics);
        let member = |name: &str| Target::TypeMember { owner: def.name.clone(), name: name.to_owned() };
        for (span, name) in def.fields.iter().map(|field| (field.span, &field.name)) {
            self.names(span, name, || member(name));
        }
        for (span, name) in def.cases.iter().map(|case| (case.span, &case.name)) {
            self.names(span, name, || member(name));
        }
        for case in &def.cases {
            for field in &case.fields {
                let target = || Target::CaseField {
                    case: case.name.clone(),
                    of: CaseOf::Named(def.name.clone()),
                    name: field.name.clone(),
                };
                self.names(field.span, &field.name, target);
            }
        }
        self.function = format!("fields of {}", def.name);
        let named = |name: &str| Target::TypeMember { owner: def.name.clone(), name: name.to_owned() };
        self.fields(&def.fields, &named);
        for case in &def.cases {
            let named = |name: &str| Target::CaseField {
                case: case.name.clone(),
                of: CaseOf::Named(def.name.clone()),
                name: name.to_owned(),
            };
            self.fields(&case.fields, &named);
        }
        self.methods(&def.name, &def.methods);
    }

    /// The methods of `owner`, in its declaration or an `extend`.
    fn methods(&mut self, owner: &str, methods: &[FnDef]) {
        for method in methods {
            let member = || Target::TypeMember { owner: owner.to_owned(), name: method.name.clone() };
            self.names(method.span, &method.name, member);
            self.function(method, self.method_key(owner, method));
        }
    }

    /// The key of a method, which for an operator defined again, for another type on its right, says
    /// which it is.
    fn method_key(&self, owner: &str, method: &FnDef) -> String {
        if method.name.starts_with(|first: char| first.is_alphanumeric() || first == '_') {
            return format!("{owner}.{}", method.name);
        }
        let mut keyed = fennec_check::keyed_functions(&self.module.items).into_iter();
        let own = keyed.find(|(_, def)| def.span == method.span);
        own.map_or_else(|| format!("{owner}.{}", method.name), |(key, _)| key)
    }

    /// The fields of a type or of a case, which `named` gives by name: a `where` rule names them.
    fn fields(&mut self, fields: &[Field], named: &dyn Fn(&str) -> Target) {
        for field in fields {
            self.type_expr(field.ty.as_ref());
            field.default.iter().for_each(|default| self.expr(default));
            self.fields = fields.iter().map(|field| (field.name.clone(), named(&field.name))).collect();
            field.rule.iter().for_each(|rule| self.expr(rule));
            self.fields.clear();
        }
    }

    /// The names an import brings in.
    fn import(&mut self, import: &fennec_syntax::Import) {
        // A name brought in is the program's top-level name it names, so finding its uses,
        // or renaming it, reaches the import too.
        let names = imported_names(self.sources, import.span);
        for name in &import.names {
            self.names(names, name, || listed_name(import, name));
        }
    }

    /// Walks a function with key `key`. A nested function sees the names around it.
    fn function(&mut self, def: &FnDef, key: String) {
        let outer = std::mem::replace(&mut self.function, key);
        self.scoped(|finder| {
            finder.generics(&def.generics);
            for param in &def.params {
                finder.type_expr(param.ty.as_ref());
                finder.declare(&param.name, param.span);
            }
            finder.type_expr(def.ret.as_ref());
            finder.type_expr(def.fails.as_ref());
            finder.block(&def.body);
        });
        self.function = outer;
    }

    fn block(&mut self, body: &[Stmt]) {
        self.scoped(|finder| body.iter().for_each(|stmt| finder.stmt(stmt)));
    }

    fn stmt(&mut self, stmt: &Stmt) {
        if self.found.is_some() {
            return;
        }
        match &stmt.kind {
            StmtKind::Expr(expr) | StmtKind::Fail(expr) | StmtKind::Yield(expr) | StmtKind::Assert(expr) => {
                self.expr(expr);
            }
            StmtKind::Lend { value, otherwise, .. } => {
                self.expr(value);
                self.block(otherwise);
            }
            StmtKind::Return(value) => value.iter().for_each(|expr| self.expr(expr)),
            StmtKind::Assign { target, op, value, ty, .. } => {
                self.expr(value);
                self.type_expr(ty.as_ref());
                self.assign_target(target, op.is_none());
            }
            StmtKind::If { branches, otherwise } => {
                for (cond, body) in branches {
                    self.expr(cond);
                    self.block(body);
                }
                if let Some(body) = otherwise {
                    self.block(body);
                }
            }
            StmtKind::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            StmtKind::For { names, iter, body, .. } => {
                self.expr(iter);
                self.scoped(|finder| {
                    for name in names {
                        finder.declare(name, stmt.span);
                    }
                    finder.block(body);
                });
            }
            StmtKind::With { value, names, body, lock } => {
                self.expr(value);
                self.scoped(|finder| {
                    for held in names {
                        // `lock scores:` holds what `scores` does under the name it has.
                        match finder.lookup(&held.name) {
                            Some(Target::Local { name_at, .. }) if *lock => {
                                finder.declare_at(&held.name, name_at, held.span);
                            }
                            _ => finder.declare(&held.name, held.span),
                        }
                    }
                    finder.block(body);
                });
            }
            StmtKind::Def(def) => {
                self.declare(&def.name, def.span);
                self.function(def, format!("{}.{}", self.function, def.name));
            }
            StmtKind::OnFailure { body, .. } => self.block(body),
            StmtKind::Break | StmtKind::Continue | StmtKind::Pass => {}
        }
    }

    /// The target of an assignment. A plain `name = value` declares the name, unless it's
    /// already declared and this changes it.
    fn assign_target(&mut self, target: &Expr, plain: bool) {
        match &target.kind {
            ExprKind::Name(name) if plain && self.lookup(name).is_none() => self.declare(name, target.span),
            ExprKind::Tuple(items) => items.iter().for_each(|item| self.assign_target(item, plain)),
            _ => self.expr(target),
        }
    }

    fn type_expr(&mut self, ty: Option<&TypeExpr>) {
        let Some(ty) = ty.filter(|ty| self.contains(ty.span)) else { return };
        // A type from another module, like `map.Map`, is written with the module in front.
        let written = self.written(ty.span).unwrap_or_default();
        let path = written
            .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '.'))
            .unwrap_or(written.len());
        let module =
            written.get(..path).and_then(|head| head.strip_suffix(ty.name.as_str())?.strip_suffix('.'));
        let width = |text: &str| u32::try_from(text.len()).unwrap_or(0);
        let name_start = ty.span.start.saturating_add(module.map_or(0, |module| width(module) + 1));
        match module {
            Some(module) if !module.is_empty() && self.at < name_start.saturating_sub(1) => {
                self.found(Target::Module(module.to_owned()));
            }
            // Brackets, as a tuple's or a function type's, name nothing themselves.
            _ if written
                .get(module.map_or(0, |module| module.len() + 1)..)
                .is_some_and(|rest| rest.starts_with(ty.name.as_str()))
                && self.at <= name_start.saturating_add(width(&ty.name)) =>
            {
                let target = self.lookup(&ty.name).unwrap_or_else(|| self.top_level(&ty.name));
                self.found(target);
            }
            _ => {}
        }
        ty.args.iter().for_each(|arg| self.type_expr(Some(arg)));
    }

    /// The text `span` covers.
    fn written(&self, span: Span) -> Option<&str> {
        let (_, text, base) = self.sources.file_at(span)?;
        let local = |at: u32| usize::try_from(at.saturating_sub(base)).unwrap_or(0);
        text.get(local(span.start)..local(span.end))
    }

    fn expr(&mut self, expr: &Expr) {
        if self.found.is_some() || !self.contains(expr.span) {
            return;
        }
        if expr.span.end == self.at {
            self.ending = Some((expr.span, self.function.clone()));
        }
        match &expr.kind {
            ExprKind::Name(name) => match self.module_before(expr.span, name) {
                Some(module) => self.found(Target::Module(module)),
                None => self.found(self.resolve(name)),
            },
            ExprKind::Variant(name) => {
                self.found(Target::Case { name: name.clone(), of: self.typed(expr) });
            }
            ExprKind::Attr { object, name, .. } => self.attr(expr.span, object, name),
            ExprKind::Call { callee, args } => self.call(expr, callee, args),
            ExprKind::Comprehension { elem, value, names, iter, cond, .. } => {
                self.expr(iter);
                // Its names are written after `for`, and may be used before it.
                let after_for = self.after_for(expr.span);
                self.scoped(|finder| {
                    for name in names {
                        finder.declare(name, after_for);
                    }
                    for part in [Some(elem), value.as_ref(), cond.as_ref()].into_iter().flatten() {
                        finder.expr(part);
                    }
                });
            }
            ExprKind::Lambda { params, body } => self.scoped(|finder| {
                for param in params {
                    finder.declare(param, expr.span);
                }
                finder.expr(body);
            }),
            ExprKind::Else { value, default, .. } => self.or_else(value, default),
            ExprKind::Match { subject, arms } => {
                self.expr(subject);
                for arm in arms {
                    self.arm(arm, arm.span, subject);
                }
            }
            _ => children(expr, &mut |child| self.expr(child)),
        }
    }

    /// A call: a `name=` of its own, or what's in it.
    fn call(&mut self, call: &Expr, callee: &Expr, args: &[Arg]) {
        for arg in args {
            let Some(name) = &arg.name else { continue };
            let width = u32::try_from(name.len()).unwrap_or(0);
            let start = arg.value.span.start;
            let before = Span { start: start.saturating_sub(width + 3), end: start };
            if written_in(self.sources, before, name).is_some_and(|written| self.contains(written)) {
                if let Some(target) = self.named_argument(call, name) {
                    self.found(target);
                }
                return;
            }
        }
        // A template string is written in as the call that builds it, at places nothing's written
        // at, but for the values in its `{}`s.
        if self.written(callee.span).is_some_and(|text| text.starts_with("t\"")) {
            for arg in args {
                if let ExprKind::List(values) = &arg.value.kind {
                    for value in values {
                        self.expr(value);
                    }
                }
            }
            return;
        }
        // `.Circle(size=2)` has a type, and `.Circle` in it none of its own.
        if let ExprKind::Variant(name) = &callee.kind
            && self.contains(callee.span)
        {
            self.found(Target::Case { name: name.clone(), of: self.typed(call) });
        }
        children(call, &mut |child| self.expr(child));
    }

    /// `value else default` and `value except why:`.
    fn or_else(&mut self, value: &Expr, default: &Expr) {
        self.expr(value);
        // `except why:` names the failure before the block, declared by what failed, as the
        // checker records its type.
        if let Some((name, at, body)) = failure_written(self.sources, default) {
            self.scoped(|finder| {
                finder.declare_at(name, at, value.span);
                finder.block(body);
            });
        } else if let Some(arm) = one_case(default) {
            self.arm(arm, Span { start: default.span.start, ..arm.span }, value);
        } else {
            self.expr(default);
        }
    }

    /// One case of a `match` over `over`, whose pattern is written from the start of `span` to its
    /// body.
    fn arm(&mut self, arm: &MatchArm, span: Span, over: &Expr) {
        if !self.contains(span) {
            return;
        }
        let end = arm.guard.as_ref().map(|guard| guard.span.start);
        let end = end.or_else(|| arm.body.first().map(|first| first.span.start)).unwrap_or(span.end);
        self.scoped(|finder| {
            finder.pattern(&arm.pattern, Some(over), Some(arm.span), &mut Span { end, ..span });
            if let Some(guard) = &arm.guard {
                finder.expr(guard);
            }
            finder.block(&arm.body);
        });
    }

    /// `object.name`: on the name, a member; anywhere else, whatever's there in the object.
    fn attr(&mut self, span: Span, object: &Expr, name: &str) {
        let name_start = span.end.saturating_sub(u32::try_from(name.len()).unwrap_or(0));
        if self.at < name_start {
            self.expr(object);
            return;
        }
        self.found(match self.type_named(object) {
            Some(owner) => Target::TypeMember { owner, name: name.to_owned() },
            None => {
                Target::Member { object: object.span, name: name.to_owned(), function: self.function.clone() }
            }
        });
    }

    /// The module a name was reached through, when it's written `module.name` and the place
    /// is on the module: loading a kit leaves `physics.step` as the name `step`, written where
    /// `physics.step` is.
    fn module_before(&self, span: Span, name: &str) -> Option<String> {
        let module = self.written(span)?.strip_suffix(name)?.strip_suffix('.')?;
        let path = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '.';
        let on_it = self.at < span.start.saturating_add(u32::try_from(module.len()).unwrap_or(0));
        (!module.is_empty() && module.chars().all(path) && on_it).then(|| module.to_owned())
    }

    /// What `name=` names at a call of `callee`: a field of a type it builds, a field of a case
    /// it makes, or a parameter of a function it calls.
    fn named_argument(&self, call: &Expr, name: &str) -> Option<Target> {
        let ExprKind::Call { callee, args } = &call.kind else { return None };
        // `Box[int](item=3)` and `first[int](from=items)` say the types a call is with.
        let callee = match &callee.kind {
            ExprKind::Index { object, .. } => object,
            _ => callee,
        };
        let name = name.to_owned();
        if let Some(owner) = self.type_named(callee) {
            return Some(Target::TypeMember { owner, name });
        }
        match &callee.kind {
            ExprKind::Name(made) if self.lookup(made).is_none() && self.is_case(made) => {
                Some(Target::CaseField { case: made.clone(), of: self.typed(call), name })
            }
            // `copy(ash, health=50)` names a field of what it copies.
            ExprKind::Name(copy) if copy == "copy" && self.lookup(copy).is_none() && !self.defines(copy) => {
                let object = args.first()?.value.span;
                Some(Target::Member { object, name, function: self.function.clone() })
            }
            ExprKind::Variant(case) => {
                Some(Target::CaseField { case: case.clone(), of: self.typed(call), name })
            }
            ExprKind::Name(function) => Some(Target::Param { function: function.clone(), name }),
            ExprKind::Attr { object, name: method, .. } => Some(match self.type_named(object) {
                Some(owner) if self.is_case(method) => {
                    Target::CaseField { case: method.clone(), of: CaseOf::Named(owner), name }
                }
                Some(owner) => Target::Param { function: format!("{owner}.{method}"), name },
                None => Target::MethodParam {
                    object: object.span,
                    method: method.clone(),
                    name,
                    function: self.function.clone(),
                },
            }),
            _ => None,
        }
    }

    /// The enum of a case, as the type of the value `expr` works out to says.
    fn typed(&self, expr: &Expr) -> CaseOf {
        CaseOf::Typed { value: expr.span, function: self.function.clone() }
    }

    /// The type an expression names itself, as `Shape` in `Shape.unit()` does, and `Self` in a
    /// type's own methods, with the types in its brackets or not.
    fn type_named(&self, expr: &Expr) -> Option<String> {
        match &expr.kind {
            ExprKind::Name(name) if name == "Self" => self.owner.clone(),
            ExprKind::Name(name) if self.lookup(name).is_none() && self.is_type(name) => Some(name.clone()),
            ExprKind::Index { object, .. } => self.type_named(object),
            _ => None,
        }
    }

    /// Whether the program has a function of its own with this name.
    fn defines(&self, name: &str) -> bool {
        self.module.items.iter().any(|item| matches!(item, Item::Function(def) if def.name == name))
    }

    fn is_case(&self, name: &str) -> bool {
        self.items().any(|item| match item {
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                def.cases.iter().any(|case| case.name == name)
            }
            _ => false,
        })
    }

    /// The part of a comprehension from its `for` on, where its names are written.
    fn after_for(&self, span: Span) -> Span {
        // The comprehension's own `for` is the outermost one: one inside it is another's.
        let at = self.written(span).and_then(|text| {
            let mut depth = 0_usize;
            let mut outermost: Option<(usize, usize)> = None;
            for (at, ch) in text.char_indices() {
                match ch {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => depth = depth.saturating_sub(1),
                    ' ' if text.get(at..).is_some_and(|rest| rest.starts_with(" for "))
                        && outermost.is_none_or(|(_, least)| depth < least) =>
                    {
                        outermost = Some((at, depth));
                    }
                    _ => {}
                }
            }
            outermost.map(|(at, _)| at)
        });
        at.map_or(span, |at| Span {
            start: span.start.saturating_add(u32::try_from(at).unwrap_or(0)),
            end: span.end,
        })
    }

    /// Whether `name` is a struct, enum or error type, the program's or the standard library's.
    fn is_type(&self, name: &str) -> bool {
        self.items().any(|item| match item {
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => def.name == name,
            _ => false,
        })
    }

    /// The program's items, then the standard library's.
    fn items(&self) -> impl Iterator<Item = &Item> {
        let library = crate::library::library().modules.iter().flat_map(|(_, module)| &module.items);
        self.module.items.iter().chain(library)
    }

    /// Walks a pattern of a `match` over `over`, whose words come in `rest` in the order it holds them: `rest` starts after
    /// the last one found. `arm` declares the names it binds, but for the later sides of a `|`, which
    /// bind the names the first does.
    fn pattern(&mut self, pattern: &Pattern, over: Option<&Expr>, arm: Option<Span>, rest: &mut Span) {
        match pattern {
            Pattern::Bind(name) | Pattern::RefBind(name) | Pattern::MutBind(name) => {
                let Some(at) = self.next_word(rest, name) else { return };
                if let Some(arm) = arm {
                    self.declare_at(name, at, arm);
                } else if self.contains(at) {
                    self.found(self.resolve(name));
                }
            }
            Pattern::Variant { name, dotted, args, fields } => {
                let variant = self.variant(name, *dotted, over, rest);
                for (at, arg) in args.iter().enumerate() {
                    if let Some(field) = fields.get(at)
                        && let Some(written) = self.next_word(rest, field)
                        && self.contains(written)
                    {
                        self.found(match &variant {
                            Target::Case { name: case, of } => {
                                Target::CaseField { case: case.clone(), of: of.clone(), name: field.clone() }
                            }
                            named => {
                                Target::TypeMember { owner: named.name().to_owned(), name: field.clone() }
                            }
                        });
                    }
                    self.pattern(arg, None, arm, rest);
                }
            }
            Pattern::Tuple(args) => {
                let over = match over.map(|over| &over.kind) {
                    Some(ExprKind::Tuple(items)) => items.as_slice(),
                    _ => &[],
                };
                for (at, arg) in args.iter().enumerate() {
                    self.pattern(arg, over.get(at), arm, rest);
                }
            }
            Pattern::List { items, .. } => {
                for item in items {
                    self.pattern(item, None, arm, rest);
                }
            }
            Pattern::Or(alternatives) => {
                for (at, alternative) in alternatives.iter().enumerate() {
                    self.pattern(alternative, over, arm.filter(|_| at == 0), rest);
                }
            }
            Pattern::Literal(expr) => {
                self.expr(expr);
                rest.start = rest.start.max(expr.span.end);
            }
            Pattern::Wildcard => {}
        }
    }

    /// The case or the type a pattern names, with what's in front of it: `Shape` in
    /// `Shape.Circle(size)`, or a module. Gives what the last word is.
    fn variant(&mut self, name: &str, dotted: bool, over: Option<&Expr>, rest: &mut Span) -> Target {
        let mut of = over.map_or(CaseOf::Any, |over| self.typed(over));
        let (before, last) = name.rsplit_once('.').map_or((None, name), |(front, last)| (Some(front), last));
        for part in before.iter().flat_map(|before| before.split('.')) {
            let named = self.is_type(part);
            if self.next_word(rest, part).is_some_and(|written| self.contains(written)) {
                self.found(if named {
                    Target::Global(part.to_owned())
                } else {
                    Target::Module(part.to_owned())
                });
            }
            if named {
                of = CaseOf::Named(part.to_owned());
            }
        }
        let target = if dotted || matches!(of, CaseOf::Named(_)) || !self.is_type(last) {
            Target::Case { name: last.to_owned(), of }
        } else {
            Target::Global(last.to_owned())
        };
        if self.next_word(rest, last).is_some_and(|written| self.contains(written)) {
            self.found(target.clone());
        }
        target
    }

    /// Where `name` is next written in `rest`, which starts after it from here on.
    fn next_word(&self, rest: &mut Span, name: &str) -> Option<Span> {
        let written = written_in(self.sources, *rest, name)?;
        rest.start = written.end;
        Some(written)
    }
}

/// The case of `except NotFound(): 0`, whose pattern is written before the case's span starts. The
/// compiler puts it in a `match` of its own, over a failure with a name nobody can write.
fn one_case(handler: &Expr) -> Option<&MatchArm> {
    let ExprKind::Match { arms, .. } = &handler.kind else { return None };
    let [MatchArm { pattern: Pattern::Bind(failure), body, .. }] = arms.as_slice() else { return None };
    let [Stmt { kind: StmtKind::Expr(matched), .. }] = body.as_slice() else { return None };
    let ExprKind::Match { subject, arms } = &matched.kind else { return None };
    match (&subject.kind, arms.as_slice()) {
        (ExprKind::Name(over), [arm]) if over == failure => Some(arm),
        _ => None,
    }
}

/// Calls `visit` on each expression directly inside `expr`, for the kinds that declare
/// nothing.
fn children(expr: &Expr, visit: &mut dyn FnMut(&Expr)) {
    match &expr.kind {
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => items.iter().for_each(visit),
        ExprKind::Dict(pairs) => pairs.iter().for_each(|(key, value)| {
            visit(key);
            visit(value);
        }),
        ExprKind::FStr(parts) => parts.iter().for_each(|part| {
            if let FStrPart::Expr { expr, .. } = part {
                visit(expr);
            }
        }),
        ExprKind::Unary { expr, .. } => visit(expr),
        ExprKind::Binary { lhs, rhs, .. } => {
            visit(lhs);
            visit(rhs);
        }
        ExprKind::Cond { then, cond, otherwise } => {
            visit(then);
            visit(cond);
            visit(otherwise);
        }
        ExprKind::Else { value, default, .. } => {
            visit(value);
            visit(default);
        }
        ExprKind::Try { value, context } => {
            visit(value);
            if let Some(context) = context {
                visit(context);
            }
        }
        ExprKind::Call { callee, args } => {
            visit(callee);
            for arg in args {
                visit(&arg.value);
            }
        }
        ExprKind::Index { object, index } => {
            visit(object);
            visit(index);
        }
        ExprKind::Slice { object, start, end } => {
            visit(object);
            start.iter().chain(end).for_each(|part| visit(part));
        }
        _ => {}
    }
}
