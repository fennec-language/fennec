//! `shared T` and `lock`: a value many tasks can reach, made from a plain value with
//! `shared scores = Scores()` and reached only inside `lock scores as current:`, to read it, or
//! `lock scores as ref current:`, to change it. Inside the block the name is what it holds.
//! Once checked, `lowering` writes these in as today's `shared` declarations and `with` blocks,
//! which the compiler already builds.

use fennec_syntax::{Diagnostic, Expr, ExprKind, Span, Stmt, WithName};

use crate::function::{FnCx, Origin};
use crate::infer::Hole;
use crate::stmt::Flow;
use crate::types::{Type, a};

/// The name `shared T` has as a type: a generic of one argument, what it holds.
pub(crate) const SHARED: &str = "shared";

/// What a `shared` type holds, if it's one.
pub(crate) fn held(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Generic(name, args) if name == SHARED => args.first(),
        _ => None,
    }
}

/// What a use of `object`, a `shared` value, outside a `lock` is told, with how to `lock` it.
pub(crate) fn reached(object: &Expr) -> (String, String) {
    let written = crate::loops::shown_place(object);
    let message = format!("`{written}` is `shared`, so it's reached inside a `lock`");
    let help = if matches!(object.kind, ExprKind::Name(_)) {
        format!("write `lock {written}:` around this to read it, or `lock ref {written}:` to change it")
    } else {
        format!(
            "write `lock {written} as current:` around this to read it, or `lock {written} as ref current:` to change it"
        )
    };
    (message, help)
}

/// Whether a `with` is a `lock` lowering wrote in, by the names it gives what it holds. One in a
/// `with` source's body is hidden where the source is written in, once for each source it's inside,
/// as `lines__lock__lend3`, and is a `lock` still.
pub(crate) fn lowered(names: &[WithName]) -> bool {
    !names.is_empty()
        && names
            .iter()
            .all(|held| crate::lend_lowering::before_hidden(&held.name).ends_with(crate::lock_lowering::HELD))
}

/// `shared T` for what a plain value of type `held` is.
pub(crate) fn shared(held: Type) -> Type {
    Type::Generic(SHARED.to_owned(), vec![held])
}

impl FnCx<'_> {
    /// `shared scores = Scores()`: `scores` is a new `shared` value holding what's given.
    pub(crate) fn shared_declaration(&mut self, name: &str, value: &Expr, at: Span) {
        let ty = self.expr(value);
        self.lent_not_shared(value, &ty);
        if self.checker.program.is_shared(&ty) {
            let message = format!("this is {} already, so `shared` here has nothing to do", a(&ty));
            self.error(
                Diagnostic::new(message, value.span)
                    .with_help("write `scores = ...` to give it another name"),
            );
        }
        // A `def` it holds, as `shared jobs = [one]` does, is held as its function type, so any other
        // that takes and gives back the same can go there too.
        // `shared best = None` holds an optional of what it's given later, as `mut best = None` does.
        let held = match self.checker.with_function_types(&ty) {
            Type::None => Type::Optional(Box::new(self.checker.fresh(at, Hole::None))),
            held => held,
        };
        if held.is_known() {
            self.shared_can_hold(&held, value.span);
        } else {
            self.pending_shared.push((held.clone(), value.span));
        }
        // Found again by where the name is, not the value: a loop's or a local's `ref` name is
        // written in as its place first, which has a span of its own.
        self.checker.shared_values.insert((at.start, at.end), held.clone());
        self.record(at, &shared(held.clone()));
        if !self.changes_constant(name, at) && self.lookup(name).is_some() {
            self.error(
                Diagnostic::new(format!("`{name}` already exists"), at)
                    .with_help("give the `shared` value a name of its own"),
            );
        }
        self.declare(name, shared(held), false, at);
    }

    /// What `shared names = []` holds, once what's put in it says.
    pub(crate) fn check_pending_shared(&mut self) {
        for (held, span) in std::mem::take(&mut self.pending_shared) {
            let held = self.checker.settled(&held);
            self.shared_can_hold(&held, span);
        }
    }

    /// Refuses what a `shared` value can't hold, given at `span`.
    fn shared_can_hold(&mut self, held: &Type, span: Span) {
        // What a `shared` value holds is kept where every task can reach it, and a generator
        // can't be kept there yet.
        self.kept_apart(held, crate::copies::Apart::Shared);
        if self.holds_generator(held, &mut Vec::new()) {
            self.error(
                Diagnostic::new("a `shared` value can't hold a generator yet", span)
                    .with_help(crate::launch::GENERATOR_HELP),
            );
        }
    }

    /// Notes a type parameter `held`, kept in a `shared` value or given a task, may hold, which a
    /// call may make a generator.
    pub(crate) fn kept_apart(&mut self, held: &Type, apart: crate::copies::Apart) {
        let held = self.checker.settled(held);
        if held.has_params() {
            self.checker.kept_apart.insert((self.key.clone(), held, apart));
        }
    }

    /// `lock a, b as ref x, ref y:`: each value is `shared`, and each name is what it holds for
    /// the block, to read, or with `ref` to change.
    pub(crate) fn lock_block(&mut self, value: &Expr, names: &[WithName], body: &[Stmt], used: bool) -> Flow {
        let ty = self.expr(value);
        let (items, types): (Vec<&Expr>, Vec<Type>) = match (&value.kind, ty) {
            (ExprKind::Tuple(items), Type::Tuple(types)) if names.len() != 1 => {
                (items.iter().collect(), types)
            }
            (_, ty) => (vec![value], vec![ty]),
        };
        self.no_value_locked_twice(&items, names);
        if let Some(outer) = self.lock.clone() {
            self.error(
                Diagnostic::new(format!("this `lock` waits for another lock {outer}"), value.span).with_help(
                    "take them in one `lock`, like `lock ref a, ref b:`, so they can't be taken in opposite orders",
                ),
            );
        }
        let mut inner = Vec::new();
        for (item, ty) in items.iter().zip(&types) {
            if let Some(held) = held(ty) {
                inner.push(held.clone());
                continue;
            }
            if !matches!(ty, Type::Unknown) {
                let message = format!("`lock` takes `shared` values, but this is {}", a(ty));
                let help = match ty {
                    Type::Optional(inner) if held(inner).is_some() => {
                        "it may be `None`, so check that first, as `if name is not None:`"
                    }
                    Type::Tuple(parts) if parts.iter().any(|part| held(part).is_some()) => {
                        "it holds `shared` values, so give each a name first, as `first, second = pair`, and `lock` those"
                    }
                    _ => "make it with `shared name = ...`, or use `with` for what's lent, like a file",
                };
                self.error(Diagnostic::new(message, item.span).with_help(help));
            }
            inner.push(Type::Unknown);
        }
        let written = fennec_syntax::dotted(value)
            .map_or_else(|| "a lock".to_owned(), |name| format!("`{name}`'s lock"));
        self.checker.note_takes_lock(&self.key.clone(), &written);
        for arrow in self.arrows_open.clone() {
            self.checker.values.locks.entry(arrow).or_insert_with(|| written.clone());
        }
        let shown: Vec<String> = names.iter().map(|held| format!("`{}`", held.name)).collect();
        let outer = self.lock.replace(format!(
            "while {} {} locked",
            shown.join(" and "),
            if shown.len() == 1 { "is" } else { "are" }
        ));
        self.push(false);
        for (held, ty) in names.iter().zip(inner) {
            // One that isn't `shared` is told so, and not that it can't be changed too.
            let changes = held.is_mut || ty == Type::Unknown;
            self.declare_as(&held.name, ty, changes, Origin::Locked, held.span);
        }
        let flow = self.stmts(body, used);
        if used && !flow.exits {
            self.gives_no_failing_generator("lock", &flow.ty, body, value.span);
        }
        self.pop();
        self.lock = outer;
        flow
    }

    /// Refuses a `lock` that names one value twice, by the same name or the same path, as
    /// `lock a, a` or `lock s.x, s.x`: it's one `shared` value, which one `lock` can't take twice.
    /// One the checker can't see is the same, as two items of one list, stops the program instead.
    fn no_value_locked_twice(&mut self, items: &[&Expr], names: &[WithName]) {
        let mut seen: Vec<(String, usize)> = Vec::new();
        for (at, item) in items.iter().enumerate() {
            let Some(path) = fennec_syntax::dotted(item) else { continue };
            let Some(&(_, first)) = seen.iter().find(|(seen, _)| *seen == path) else {
                seen.push((path, at));
                continue;
            };
            let message = format!("this `lock` takes `{path}` twice, but it's one `shared` value");
            let help = match names.get(first) {
                Some(held) if held.name == path => {
                    format!("take it once, as `lock ref {path}:`, and use it for both")
                }
                Some(held) => format!(
                    "take it once, as `lock {path} as ref {}:`, and use `{}` for both",
                    held.name, held.name
                ),
                None => format!("take `{path}` once"),
            };
            self.error(Diagnostic::new(message, item.span).with_help(help));
        }
    }

    /// Reports a `with` on a `shared` value, which is reached with `lock`, with the fix that says so.
    /// Returns whether it was one.
    pub(crate) fn with_on_shared(&mut self, ty: &Type, value: &Expr, at: Span, names: &[WithName]) -> bool {
        // Lowering writes each `lock` in as a `with` on a `shared` declaration, naming what it
        // holds `{name}__lock`, which a check of what it wrote takes as written.
        let first = !self.checker.again && !lowered(names);
        let locks = |ty: &Type| held(ty).is_some() || (first && self.checker.program.takes_lock(ty));
        let shared = match ty {
            Type::Tuple(types) => types.iter().any(locks),
            ty => locks(ty),
        };
        if shared {
            let keyword = Span { start: at.start, end: at.start + 4 };
            let example = match (&value.kind, names) {
                (ExprKind::Tuple(items), names) => {
                    let places: Vec<String> = items.iter().map(crate::loops::shown_place).collect();
                    let held: Vec<String> = names.iter().map(|held| format!("ref {}", held.name)).collect();
                    format!("lock {} as {}:", places.join(", "), held.join(", "))
                }
                (_, [held]) => {
                    format!("lock {} as ref {}:", crate::loops::shown_place(value), held.name)
                }
                _ => format!("lock {} as ref current:", crate::loops::shown_place(value)),
            };
            self.error(
                Diagnostic::new("a `shared` value is reached with `lock`, not `with`", value.span)
                    .with_help(format!("write `lock` in place of `with`: `{example}`"))
                    .with_fix(keyword, "lock"),
            );
        }
        shared
    }

    /// Reports reaching into a `shared` value outside a `lock`, through a field or a method.
    /// Returns whether it was one, so nothing more is said about it.
    pub(crate) fn outside_lock(&mut self, object: &Expr, ty: &Type, span: Span) -> bool {
        if held(ty).is_none() {
            return false;
        }
        let (message, help) = reached(object);
        self.error(Diagnostic::new(message, span).with_help(help));
        true
    }
}
