//! A field's default that builds its own type, as `struct Node:` with `next = Node()`, or builds
//! one whose default builds it back. Each value made needs another made first, without end: the
//! compiler writes each default into the call that leaves it out, so it would write them forever
//! (fennec#2832). A default that leaves no field to its own default, as `Node(next=None)` for an
//! optional `next`, ends.

use std::collections::BTreeMap;

use fennec_syntax::{Diagnostic, Expr, ExprKind, Span};

use crate::checker::Checker;

/// A field with a default, by its type's name and its own, as `("Node", "next")`, or its case's
/// for an enum's, as `("Tree.Leaf", "size")`.
type Slot = (String, String);

impl Checker {
    /// Reports each field whose default, through the defaults it leaves to the types it builds,
    /// comes back to itself.
    pub(crate) fn check_defaults_end(&mut self) {
        let mut defaults: BTreeMap<Slot, (&Expr, Span)> = BTreeMap::new();
        for info in self.program.types.values().filter(|info| self.reports(info.prelude)) {
            let def = &info.def;
            for field in &def.fields {
                if let Some(default) = &field.default {
                    defaults.insert((def.name.clone(), field.name.clone()), (default, field.span));
                }
            }
            for case in &def.cases {
                for field in &case.fields {
                    if let Some(default) = &field.default {
                        let owner = format!("{}.{}", def.name, case.name);
                        defaults.insert((owner, field.name.clone()), (default, field.span));
                    }
                }
            }
        }
        let mut leads: BTreeMap<&Slot, Vec<Slot>> = BTreeMap::new();
        for (slot, (default, _)) in &defaults {
            let mut built = Vec::new();
            fennec_syntax::read::in_expr(default, &mut |seen| built.extend(self.left_to_defaults(seen)));
            leads.insert(slot, built.into_iter().filter(|led| defaults.contains_key(led)).collect());
        }
        let mut problems = Vec::new();
        for (slot, (_, span)) in &defaults {
            if comes_back(slot, &leads) {
                let (owner, field) = slot;
                let made = owner.split('.').next().unwrap_or(owner);
                let message = format!(
                    "`{owner}.{field}`'s default builds a value whose defaults build another, without end"
                );
                problems.push(Diagnostic::new(message, *span).with_help(format!(
                    "make `{field}` optional with `None` as its default, or give it no default, so {} is built only when it's given one",
                    crate::types::a_named(made)
                )));
            }
        }
        self.diagnostics.extend(problems);
    }

    /// The fields a call building a struct, or an enum's case, leaves to their defaults: each it
    /// doesn't give, by name or by position.
    fn left_to_defaults(&self, expr: &Expr) -> Vec<Slot> {
        let ExprKind::Call { callee, args } = &expr.kind else { return Vec::new() };
        let (owner, fields) = match &callee.kind {
            ExprKind::Name(name) => match self.program.type_info(name) {
                Some(info) if info.def.cases.is_empty() => (name.clone(), &info.def.fields),
                _ => return Vec::new(),
            },
            ExprKind::Attr { object, name: case, .. } => {
                let ExprKind::Name(name) = &object.kind else { return Vec::new() };
                let Some(found) = self
                    .program
                    .type_info(name)
                    .and_then(|info| info.def.cases.iter().find(|written| written.name == *case))
                else {
                    return Vec::new();
                };
                (format!("{name}.{case}"), &found.fields)
            }
            _ => return Vec::new(),
        };
        let by_position = args.iter().filter(|arg| arg.name.is_none()).count();
        fields
            .iter()
            .enumerate()
            .filter(|(at, field)| {
                *at >= by_position && !args.iter().any(|arg| arg.name.as_deref() == Some(field.name.as_str()))
            })
            .map(|(_, field)| (owner.clone(), field.name.clone()))
            .collect()
    }
}

/// Whether following what `start`'s default leaves to other defaults comes back to it.
fn comes_back(start: &Slot, leads: &BTreeMap<&Slot, Vec<Slot>>) -> bool {
    let mut seen: Vec<&Slot> = Vec::new();
    let mut pending: Vec<&Slot> = leads.get(start).map(|led| led.iter().collect()).unwrap_or_default();
    while let Some(slot) = pending.pop() {
        if slot == start {
            return true;
        }
        if seen.contains(&slot) {
            continue;
        }
        seen.push(slot);
        pending.extend(leads.get(slot).into_iter().flatten());
    }
    false
}
