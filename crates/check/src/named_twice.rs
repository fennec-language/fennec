//! One name given to two things in the same place: `def move(x: int, x: int)`, a struct's two
//! fields called `size`, `for key, key in table.items()`, `copy(point, x=1, x=2)`. Only one of
//! them could ever be read, so it's a compile error, found from how the program is written, before
//! anything's typed.

use std::collections::{BTreeMap, HashSet};

use fennec_syntax::{Case, Diagnostic, ExprKind, Field, FnDef, Generic, Item, Module, Param, Pattern, Span};
use fennec_syntax::{StmtKind, TypeDef};

use crate::loops::statements;
use crate::old_forms::{bodies_of, by_hand, every_def};

/// Each name found twice, by where the second is, so one that's reached two ways is said once.
#[derive(Default)]
struct Found(BTreeMap<(u32, u32, String), Diagnostic>);

/// Each name `module` gives to two things in one place.
pub(crate) fn refused(module: &Module) -> Vec<Diagnostic> {
    let mut found = Found::default();
    for item in &module.items {
        match item {
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => found.in_type(def),
            Item::Interface(interface) => {
                let methods = interface.methods.iter().map(|method| (method.name.as_str(), method.span));
                found.look(methods, &format!("`{}` has two methods", interface.name), "keep one of them");
                interface.methods.iter().for_each(|method| found.in_def(method));
            }
            Item::Extend(extension) => found.type_parameters(&extension.generics, &extension.name),
            Item::Test(test) => {
                let given = test.capabilities.iter().chain(&test.inputs);
                found.parameters(given, "this test");
            }
            _ => {}
        }
    }
    for def in every_def(module) {
        found.in_def(def);
    }
    found.in_bodies(module);
    found.in_expressions(module);
    found.0.into_values().collect()
}

impl Found {
    /// Reports the second of two in `names` that are the same: `has` says what holds them and what
    /// they are, as "`Point` has two fields".
    fn look<'n>(&mut self, names: impl IntoIterator<Item = (&'n str, Span)>, has: &str, help: &str) {
        let mut seen = HashSet::new();
        for (name, span) in names {
            if name != "_" && !seen.insert(name) {
                self.add(name, Diagnostic::new(format!("{has} called `{name}`"), span).with_help(help));
            }
        }
    }

    /// Adds what's wrong with the second `name`, unless the compiler wrote it.
    fn add(&mut self, name: &str, refusal: Diagnostic) {
        let span = refusal.span;
        if by_hand(span) {
            self.0.entry((span.start, span.end, name.to_owned())).or_insert(refusal);
        }
    }

    /// `look`, for the names one line gives to the parts of a value, which are at `span`.
    fn parts<'n>(&mut self, names: impl IntoIterator<Item = &'n str>, span: Span, has: &str) {
        let names = names.into_iter().map(|name| (name, span));
        self.look(names, has, "give each its own name, or write `_` for one you don't need");
    }

    fn type_parameters(&mut self, generics: &[Generic], owner: &str) {
        let names = generics.iter().map(|generic| (generic.name.as_str(), generic.span));
        self.look(names, &format!("`{owner}` has two type parameters"), "give each its own name");
    }

    fn parameters<'n>(&mut self, params: impl IntoIterator<Item = &'n Param>, owner: &str) {
        let names = params.into_iter().map(|param| (param.name.as_str(), param.span));
        self.look(names, &format!("{owner} has two parameters"), "give each its own name");
    }

    fn fields(&mut self, fields: &[Field], owner: &str) {
        let names = fields.iter().map(|field| (field.name.as_str(), field.span));
        self.look(names, &format!("`{owner}` has two fields"), "give each its own name");
    }

    fn in_def(&mut self, def: &FnDef) {
        self.type_parameters(&def.generics, &def.name);
        self.parameters(&def.params, &format!("`{}`", def.name));
    }

    fn in_type(&mut self, def: &TypeDef) {
        self.type_parameters(&def.generics, &def.name);
        self.fields(&def.fields, &def.name);
        let cases = def.cases.iter().map(|case| (case.name.as_str(), case.span));
        self.look(cases, &format!("`{}` has two cases", def.name), "keep one of them");
        def.cases.iter().for_each(|Case { name, fields, .. }| self.fields(fields, name));
    }

    /// What each statement names: a `for`'s, an unpacking's and a `with`'s.
    fn in_bodies(&mut self, module: &Module) {
        for body in bodies_of(module) {
            let mut stmts = Vec::new();
            statements(body, &mut stmts);
            for stmt in stmts {
                match &stmt.kind {
                    StmtKind::For { names, iter, .. } => {
                        let line = Span { end: iter.span.end, ..stmt.span };
                        self.parts(names.iter().map(String::as_str), line, "this `for` has two names");
                    }
                    StmtKind::Assign { target, .. } => {
                        if let ExprKind::Tuple(targets) = &target.kind {
                            let names = targets.iter().filter_map(|part| match &part.kind {
                                ExprKind::Name(name) => Some(name.as_str()),
                                _ => None,
                            });
                            self.parts(names, target.span, "this line sets two names");
                        }
                    }
                    StmtKind::With { names, lock, .. } => {
                        let (block, help) = if *lock {
                            (
                                "lock",
                                "a `lock` takes each value once: take one of them out, or give it its own name",
                            )
                        } else {
                            ("with", "give each its own name")
                        };
                        let names = names.iter().map(|name| (name.name.as_str(), name.span));
                        self.look(names, &format!("this `{block}` has two names"), help);
                    }
                    _ => {}
                }
            }
        }
    }

    /// What each expression names: an arrow function's parameters, a comprehension's, a case's, and
    /// the arguments a call gives by name.
    fn in_expressions(&mut self, module: &Module) {
        fennec_syntax::read::exprs(module, &mut |expr| match &expr.kind {
            ExprKind::Lambda { params, .. } => {
                let names = params.iter().map(String::as_str);
                self.parts(names, expr.span, "this function has two parameters");
            }
            ExprKind::Comprehension { names, .. } => {
                self.parts(names.iter().map(String::as_str), expr.span, "this `for` has two names");
            }
            ExprKind::Call { args, .. } => {
                let mut given = HashSet::new();
                for arg in args {
                    if let Some(name) = &arg.name
                        && !given.insert(name)
                    {
                        let refusal = Diagnostic::new(format!("`{name}` is given twice"), arg.value.span)
                            .with_help(format!("keep one `{name}=...` and take the other out"));
                        self.add(name, refusal);
                    }
                }
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    let mut names = Vec::new();
                    bound(&arm.pattern, &mut names);
                    self.parts(names, arm.header(), "this case has two names");
                }
            }
            _ => {}
        });
    }
}

/// The names a pattern binds, one for each place it writes one. The alternatives of `A(x) | B(x)`
/// bind the same names, so those of the first stand for all.
fn bound<'p>(pattern: &'p Pattern, names: &mut Vec<&'p str>) {
    match pattern {
        Pattern::Bind(name) | Pattern::RefBind(name) | Pattern::MutBind(name) => names.push(name),
        Pattern::Variant { args: parts, .. } | Pattern::Tuple(parts) | Pattern::List { items: parts, .. } => {
            for part in parts {
                bound(part, names);
            }
        }
        Pattern::Or(alternatives) => alternatives.iter().take(1).for_each(|first| bound(first, names)),
        Pattern::Wildcard | Pattern::Literal(_) => {}
    }
}
