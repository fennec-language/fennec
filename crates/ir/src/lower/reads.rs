//! What a generator over a loop's items reads of the names around it, and whether the loop's body
//! changes one. A generator reads them as they were when it was made, so its loops can only be written
//! in place of it where nothing changes them on the way.

use fennec_syntax::{Arg, CompKind, Expr, ExprKind, Pattern, Stmt, StmtKind, read};

use super::Lowering;
use super::calls::owner_name;
use super::parallel::assigned_roots;

/// The names around it that what makes a generator's items reads: each generator expression's item and
/// `if`, one passed to a yield function, `enumerate` or `zip` included. What it goes over and a call's
/// other arguments are worked out once, before the first item.
pub(super) fn of_items<'e>(iter: &'e Expr, found: &mut Vec<&'e str>) {
    match &iter.kind {
        ExprKind::Comprehension { kind: CompKind::Generator, elem, names, iter, cond, .. } => {
            let mut read = Vec::new();
            std::iter::once(&**elem).chain(cond.as_deref()).for_each(|value| names_of(value, &mut read));
            found.extend(read.into_iter().filter(|name| !names.iter().any(|own| own == name)));
            of_items(iter, found);
        }
        ExprKind::Call { args, .. } => args.iter().for_each(|arg| of_items(&arg.value, found)),
        ExprKind::Try { value, .. } => of_items(value, found),
        _ => {}
    }
}

fn names_of<'e>(value: &'e Expr, found: &mut Vec<&'e str>) {
    read::in_expr(value, &mut |inner| {
        if let ExprKind::Name(name) = &inner.kind {
            found.push(name);
        }
    });
}

/// Whether changing what's written here changes one of `names`: it's one, or a part of one.
fn within(place: &Expr, names: &[&str]) -> bool {
    let mut roots = Vec::new();
    assigned_roots(place, &mut roots);
    roots.iter().any(|root| names.contains(root))
}

/// Whether a pattern names a part of what's matched to change it there.
fn changes_in_place(pattern: &Pattern) -> bool {
    match pattern {
        Pattern::RefBind(_) | Pattern::MutBind(_) => true,
        Pattern::Variant { args: parts, .. }
        | Pattern::Tuple(parts)
        | Pattern::List { items: parts, .. }
        | Pattern::Or(parts) => parts.iter().any(changes_in_place),
        Pattern::Bind(_) | Pattern::Wildcard | Pattern::Literal(_) => false,
    }
}

impl Lowering<'_> {
    /// Whether a loop over `iter` can be written in place of its generators, as far as the names they
    /// read go: neither the loop nor what's worked out after one of them changes a name it reads.
    pub(super) fn reads_the_same(&self, names: &[String], iter: &Expr, body: &[Stmt]) -> bool {
        let mut read = Vec::new();
        of_items(iter, &mut read);
        let changed = |name: &String| read.contains(&name.as_str());
        !names.iter().any(changed)
            && (read.is_empty() || !self.turn_changes(body, &read))
            && !self.changed_after(iter)
    }

    /// Whether an argument of a call `iter` gets its items from changes a name one before it reads, as
    /// `bump(ref k)` does in `times((n * k for n in items), bump(ref k))`.
    fn changed_after(&self, iter: &Expr) -> bool {
        match &iter.kind {
            ExprKind::Comprehension { iter, .. } | ExprKind::Try { value: iter, .. } => {
                self.changed_after(iter)
            }
            ExprKind::Call { args, .. } => {
                let mut read = Vec::new();
                args.iter().any(|arg| {
                    let changes = !read.is_empty()
                        && (arg.is_mut && within(&arg.value, &read) || self.value_changes(&arg.value, &read));
                    of_items(&arg.value, &mut read);
                    changes || self.changed_after(&arg.value)
                })
            }
            _ => false,
        }
    }

    /// Whether what a loop runs for an item changes one of `names`: its body, or what goes in the
    /// collections the comprehensions being lowered make, which their loops' bodies only stand for.
    pub(super) fn turn_changes(&self, body: &[Stmt], names: &[&str]) -> bool {
        self.body_changes(body, names)
            || self.fills.iter().any(|fill| {
                self.value_changes(&fill.elem, names)
                    || fill.value.as_ref().is_some_and(|value| self.value_changes(value, names))
            })
    }

    /// Whether a loop's body changes one of `names`, at any depth.
    pub(super) fn body_changes(&self, body: &[Stmt], names: &[&str]) -> bool {
        body.iter().any(|stmt| {
            let here = match &stmt.kind {
                StmtKind::Assign { target, .. } => within(target, names),
                StmtKind::For { names: items, is_mut, iter, .. } => {
                    items.iter().any(|item| names.contains(&item.as_str()))
                        || (*is_mut && within(iter, names))
                }
                StmtKind::With { value, names: held, .. } => {
                    held.iter().any(|held| held.is_mut) && within(value, names)
                }
                _ => false,
            };
            here || read::stmt_exprs(stmt).into_iter().any(|value| self.value_changes(value, names))
                || read::blocks_under(stmt).into_iter().any(|block| self.body_changes(block, names))
        })
    }

    /// Whether working a value out changes one of `names`: by `ref`, by a method that changes what
    /// it's called on, or in a `match`'s case.
    pub(super) fn value_changes(&self, value: &Expr, names: &[&str]) -> bool {
        let here = match &value.kind {
            ExprKind::Call { callee, args } => {
                let by_ref = |arg: &Arg| arg.is_mut && within(&arg.value, names);
                args.iter().any(by_ref)
                    || match &callee.kind {
                        // A function written inside another can't change its names but by `ref`.
                        ExprKind::Name(_) => false,
                        ExprKind::Attr { object, name, .. } => {
                            within(object, names) && self.method_changes(object, name)
                        }
                        _ => true,
                    }
            }
            ExprKind::Match { subject, arms } => arms.iter().any(|arm| {
                (changes_in_place(&arm.pattern) && within(subject, names))
                    || self.body_changes(&arm.body, names)
            }),
            _ => false,
        };
        here || read::children(value).into_iter().any(|inner| self.value_changes(inner, names))
    }

    /// Whether a method changes what it's called on, or might.
    fn method_changes(&self, object: &Expr, name: &str) -> bool {
        let Some(ty) = self.type_at(object.span) else { return true };
        fennec_check::builtin_method_changes(&ty, name).unwrap_or_else(|| {
            owner_name(&ty)
                .map(|owner| self.context.base_key(&format!("{owner}.{name}")))
                .and_then(|key| self.context.signatures.get(&key))
                .and_then(|signature| signature.params.first())
                .is_none_or(|own| own.is_mut)
        })
    }
}
