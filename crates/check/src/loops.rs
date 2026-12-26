//! A collection can't change while a loop goes over it. Inside `for x in xs:`, nothing may
//! append to `xs`, remove from it, set one of its items, write through it with another `for mut`,
//! or pass it as `mut`, and neither may a function the body calls: each function's summary says
//! which places under its `mut` parameters it changes. The loop goes over a value made first,
//! `before = xs`, instead, or collects the changes and makes them after.
//!
//! A `ref` argument has its place to itself the same way: nothing else in the call can reach it,
//! not even another item of the same collection, as `f(ref xs[0], ref xs[2])` would.
//! Nor can an argument change what its call changes, like `self.items.append(self.grow())` where
//! `grow` appends to `self.items`: which change wins would be hidden in evaluation order.

use std::collections::HashMap;

use fennec_syntax::{Arg, CompKind, Diagnostic, Expr, ExprKind, FnDef, Span, Stmt, StmtKind};

use crate::Body;
use crate::builtins;
use crate::checker::Checker;
use crate::ref_names::RefNames;
use crate::stmt::followed;
use crate::types::Type;
pub(crate) use fennec_syntax::read::stmt_exprs as exprs;
use fennec_syntax::read::{all_cases, blocks_under, line_cases, stmt_exprs};

/// A step along a place: a field, or an index, which could be any item. In a summary the last step
/// can be a method an interface asks for, as `turn()`, which stands for what the method of the type
/// given there changes (`Loops::known`).
type Step = Option<String>;

/// The method a step stands for the changes of, if it's one an interface asks for.
fn asked_for(step: &Step) -> Option<&str> {
    step.as_ref()?.strip_suffix("()")
}

/// Whether two steps can go to the same place.
fn meet(a: &Step, b: &Step) -> bool {
    a.is_none() || b.is_none() || a == b || asked_for(a).is_some() || asked_for(b).is_some()
}

/// A place: a name and the steps after it, like `xs[i].hp`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Place {
    pub(crate) root: String,
    steps: Vec<Step>,
}

impl Place {
    /// Whether changing one can change the other: one is inside the other, where an index
    /// matches any item and different fields are different places.
    pub(crate) fn overlaps(&self, other: &Place) -> bool {
        self.root == other.root && self.steps.iter().zip(&other.steps).all(|(a, b)| meet(a, b))
    }

    /// Whether this is an item of `other`, or something in one, rather than all of it.
    pub(crate) fn is_in(&self, other: &Place) -> bool {
        self.steps.len() > other.steps.len()
            && self.overlaps(other)
            && self.steps.get(other.steps.len()).is_some_and(Option::is_none)
    }

    /// The name it starts from.
    pub(crate) fn root(&self) -> &str {
        &self.root
    }

    /// What `inner`, which starts from a name for this place, is.
    pub(crate) fn with(&self, inner: &Place) -> Place {
        self.under(&inner.steps)
    }

    /// This place, with `inner` read as a place under it.
    fn under(&self, inner: &[Step]) -> Place {
        Place { root: self.root.clone(), steps: self.steps.iter().chain(inner).cloned().collect() }
    }

    /// The place as it's written, with `[...]` for any index.
    fn shown(&self) -> String {
        let named = self.steps.iter().take_while(|step| asked_for(step).is_none());
        named.fold(self.root.clone(), |text, step| match step {
            Some(field) => format!("{text}.{field}"),
            None => format!("{text}[...]"),
        })
    }
}

/// The place an expression names, if it names one.
pub(crate) fn place(expr: &Expr) -> Option<Place> {
    match &expr.kind {
        ExprKind::Name(name) => Some(Place { root: name.clone(), steps: Vec::new() }),
        ExprKind::Attr { object, name, optional: false } => {
            let mut found = place(object)?;
            found.steps.push(Some(name.clone()));
            Some(found)
        }
        ExprKind::Index { object, .. } => {
            let mut found = place(object)?;
            found.steps.push(None);
            Some(found)
        }
        _ => None,
    }
}

/// The place an expression names where it's changed: as `place`, and the dict's value for the key where
/// `groups.setdefault(key, [])` puts one in, which is changed there.
fn changed_place(expr: &Expr) -> Option<Place> {
    let (object, step) = match &expr.kind {
        ExprKind::Attr { object, name, optional: false } => (object.as_ref(), Some(name.clone())),
        ExprKind::Index { object, .. } => (object.as_ref(), None),
        _ => match crate::put_first::put_in(expr) {
            Some(dict) => (dict, None),
            None => return place(expr),
        },
    };
    let mut found = changed_place(object)?;
    found.steps.push(step);
    Some(found)
}

/// The collections a loop goes over: `xs` in `for x in xs`, also through `enumerate(xs)`,
/// `reversed(xs)`, `zip(xs, ys)` and a dict's `keys()`, `values()` and `items()`. A slice is
/// a copy, so a loop over one goes over nothing that can change.
pub(crate) fn looped_over(iter: &Expr) -> Vec<(Place, &Expr)> {
    match &iter.kind {
        ExprKind::Call { callee, args } => match &callee.kind {
            ExprKind::Name(name) if matches!(name.as_str(), "enumerate" | "reversed" | "zip") => {
                args.iter().filter(|arg| arg.name.is_none()).flat_map(|arg| looped_over(&arg.value)).collect()
            }
            ExprKind::Attr { object, name, .. }
                if args.is_empty() && matches!(name.as_str(), "keys" | "values" | "items") =>
            {
                looped_over(object)
            }
            _ => Vec::new(),
        },
        _ => place(iter).map(|found| vec![(found, iter)]).unwrap_or_default(),
    }
}

/// `for key, ref value in d.items():` for a loop over `held`, a dict or a `Table`, that changes
/// one of its values, with the loop's own names where they say which is which: one over its keys,
/// or `held` itself, names the key; one over its values names the value.
fn keyed_loop(names: &[String], iter: &Expr, held: &Expr) -> String {
    let called = match &iter.kind {
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Attr { name, .. } => Some(name.as_str()),
            _ => None,
        },
        _ => None,
    };
    let (key, value) = match (called, names) {
        (Some("items"), [key, value]) => (Some(key.as_str()), Some(value.as_str())),
        (Some("values"), [value]) => (None, Some(value.as_str())),
        (Some("keys") | None, [key]) => (Some(key.as_str()), None),
        _ => (None, None),
    };
    crate::stmt::items_loop(key, value, held)
}

/// The help for a loop that changes what it walks, its size or its keys: loop over a copy, with
/// the change that makes one, `list(...)` around what's looped over.
fn loop_over_a_copy(found: Diagnostic, names: &[String], iter: &Expr) -> Diagnostic {
    let copy = fennec_syntax::short_text(iter)
        .map_or_else(|| "list(...)".to_owned(), |iter| format!("list({iter})"));
    let edits = vec![
        fennec_syntax::Edit {
            span: Span { start: iter.span.start, end: iter.span.start },
            text: "list(".to_owned(),
        },
        fennec_syntax::Edit { span: Span { start: iter.span.end, end: iter.span.end }, text: ")".to_owned() },
    ];
    found
        .with_help(format!(
            "a loop can't change what it walks: loop over a copy, as `for {} in {copy}:`, or collect the changes and make them after the loop",
            names.join(", ")
        ))
        .with_hint_edits(format!("loop over `{copy}`"), edits)
}

/// What a function changes under each of its `mut` parameters: the places relative to the
/// parameter, where an empty one is the whole parameter.
type Summary = HashMap<String, Vec<Vec<Step>>>;

/// What a function that calls itself changes under one parameter, in as few places as say it. One
/// that goes down a tree, as `grow(ref node.kids[0])` does, changes `node.name`,
/// `node.kids[...].name`, `node.kids[...].kids[...].name` and so on, and naming each would never
/// be done. So a place stops where it comes to a field it has been through already, at
/// `node.kids[...]`, which stands for all that's under it. A program has only so many fields, so
/// there are only so many places to name.
fn in_few_places(places: Vec<Vec<Step>>) -> Vec<Vec<Step>> {
    let mut cut: Vec<Vec<Step>> = places.into_iter().map(before_a_field_again).collect();
    cut.sort();
    // A place sorts right before all that's under it.
    cut.dedup_by(|later, kept| later.starts_with(kept));
    cut
}

/// The steps up to the first field that's there twice.
fn before_a_field_again(steps: Vec<Step>) -> Vec<Step> {
    let mut kept: Vec<Step> = Vec::new();
    for step in steps {
        if step.is_some() && kept.contains(&step) {
            break;
        }
        kept.push(step);
    }
    kept
}

/// A summary with each parameter's places in as few as say them.
fn summed_up(summary: Summary) -> Summary {
    summary.into_iter().map(|(param, places)| (param, in_few_places(places))).collect()
}

/// The summaries worked out for good, kept from one function's check to the next.
#[derive(Default)]
pub(crate) struct Settled(HashMap<String, Summary>);

struct Loops<'c, 's> {
    checker: &'c Checker,
    settled: &'s mut Settled,
    /// What's known so far of the functions whose summaries aren't settled yet.
    summaries: HashMap<String, Summary>,
    /// Those functions, in the order they were reached, each with where it is in `open`.
    open: Vec<String>,
    places: HashMap<String, usize>,
    /// The earliest place in `open` the function being worked out calls back into, directly or
    /// through what it calls.
    lowest: usize,
    /// How many calls have come back into a function not settled yet.
    calls_back: usize,
    /// The names the places in a call's arguments are said by, while those are checked.
    names: RefNames,
    problems: Vec<Diagnostic>,
}

/// Checks a body's loops, reporting each change to what a loop goes over.
pub(crate) fn check_body(
    checker: &Checker,
    settled: &mut Settled,
    key: &str,
    stmts: &[Stmt],
) -> Vec<Diagnostic> {
    let mut loops = Loops {
        checker,
        settled,
        summaries: HashMap::new(),
        open: Vec::new(),
        places: HashMap::new(),
        lowest: usize::MAX,
        calls_back: 0,
        names: RefNames::default(),
        problems: Vec::new(),
    };
    loops.loops_in(stmts, checker.typed.get(key));
    loops.local_refs_in(stmts, checker.typed.get(key));
    // What a `with` source changes after its `lend` comes after the block once that's written in,
    // where nothing written in the block is called by its name.
    if !checker.again {
        loops.nested_reads_in(stmts, checker.typed.get(key));
    }
    loops.ref_cases_in(stmts, checker.typed.get(key));
    loops.generators_in(stmts, checker.typed.get(key));
    let (placed, names) = crate::ref_names::as_places(stmts);
    loops.names = names;
    loops.arguments_changing_their_call(&placed, checker.typed.get(key));
    loops.problems
}

impl Loops<'_, '_> {
    /// Checks every loop in a block, and the loops inside them.
    fn loops_in(&mut self, stmts: &[Stmt], body: Option<&Body>) {
        for stmt in stmts {
            if let StmtKind::For { names, iter, is_mut, body: block } = &stmt.kind {
                let mut changes = self.changes_in(block, body);
                // Given a new value, a list isn't the one `for ref` puts each item back into.
                if *is_mut {
                    given_new_values(block, &mut changes);
                } else {
                    // Another loop goes on over what it started with when a name it's in is given a
                    // new value, and so when a place that stood for the name is.
                    let whole = given_for_a_name(block);
                    changes.retain(|(_, span)| !whole.contains(span));
                }
                for (looped, written) in looped_over(iter) {
                    let shown = shown_place(written);
                    for (changed, span) in changes.iter().filter(|(changed, _)| changed.overlaps(&looped)) {
                        let message = format!("you can't change `{shown}` while looping over it");
                        let found = Diagnostic::new(message, *span)
                            .also_at_the(fennec_syntax::Also::Loop, written.span);
                        // A change to an item, as `items[0] = 1`, is one `for ref` makes to each
                        // item it gives. One to what's looped over itself, as `append`, `remove`
                        // or a dict's new key, `for ref` can't make: a copy is looped over instead.
                        // A `for mut` over a copy would write to the copy.
                        let to_an_item = changed.steps.len() > looped.steps.len();
                        // A dict's values, or a `Table`'s, have no indexes: `.items()` changes each.
                        let by_key = body
                            .and_then(|body| body.expr(written.span))
                            .is_some_and(|ty| matches!(ty, Type::Dict(..) | Type::Table(_)));
                        self.problems.push(match (*is_mut, to_an_item) {
                            (true, _) => found.with_help(
                                "loop over indexes, or collect the changes and make them after the loop",
                            ),
                            (false, true) if by_key => found.with_help(format!(
                                "change each value where it is with `{}`",
                                keyed_loop(names, iter, written)
                            )),
                            (false, true) => found.with_help("use `for ref`, or loop over indexes"),
                            (false, false) => loop_over_a_copy(found, names, iter),
                        });
                    }
                }
            }
            let inner = blocks_under(stmt).into_iter().chain(line_cases(stmt));
            for block in inner.collect::<Vec<_>>() {
                self.loops_in(block, body);
            }
        }
    }

    /// Reports each change to what a `ref name = place` names, made another way while the name
    /// is in use: from the `ref` to the last statement in its block that uses it.
    fn local_refs_in(&mut self, stmts: &[Stmt], body: Option<&Body>) {
        for (at, stmt) in stmts.iter().enumerate() {
            if let Some((name, held)) = crate::ref_lowering::named_ref(stmt)
                && let Some(named) = place(held)
            {
                let rest = stmts.get(at + 1..).unwrap_or_default();
                let alive = rest
                    .iter()
                    .rposition(|later| mentions(later, name))
                    .map_or(&[][..], |last| rest.get(..=last).unwrap_or_default());
                let shown = place_text(held);
                let mut refs = Vec::new();
                refs_in(alive, &mut refs);
                // Giving the name it's in a new value changes the place too: the `ref` would
                // write into the new value (fennec#2828).
                let mut changes = self.changes_in(alive, body);
                given_new_values(alive, &mut changes);
                for (changed, span) in changes {
                    if !changed.overlaps(&named) {
                        continue;
                    }
                    let problem = match refs.iter().find(|(_, value)| *value == span) {
                        Some((other, _)) => Diagnostic::new(
                            format!("`{other}` is a second `ref` into `{}` while `{name}` is still in use", changed.shown()),
                            span,
                        )
                        .with_help(format!("one `ref` into a place at a time: declare `{other}` after the last line that uses `{name}`")),
                        None => Diagnostic::new(
                            format!("this changes `{}` while `{name}` is a `ref` to `{shown}`", changed.shown()),
                            span,
                        )
                        .with_help(format!("change it through `{name}`, or after the last line that uses `{name}`")),
                    };
                    self.problems.push(problem);
                }
            }
            for block in blocks_under(stmt) {
                self.local_refs_in(block, body);
            }
            for case in exprs(stmt).into_iter().flat_map(all_cases) {
                self.local_refs_in(case, body);
            }
        }
    }

    /// Reports each change, after a nested function is written, to a name around it that the
    /// function reads, in the rest of the block where it can be called by its name. The function
    /// holds what it reads as it was where it's written, so a call after the change would read
    /// what the name held before it (fennec#2827). A change before the function, on the turn of a
    /// loop it's written in, is read by the function made on that turn, and one handed on holds
    /// what it read, as any value does.
    fn nested_reads_in(&mut self, stmts: &[Stmt], body: Option<&Body>) {
        for (at, stmt) in stmts.iter().enumerate() {
            // What a crash in a `with` block runs is the compiler's, made from a source's `except:`
            // where it lends, and no program writes it.
            if let StmtKind::Def(def) = &stmt.kind
                && !def.name.starts_with(crate::lend_lowering::ON_CRASH)
            {
                self.changed_after(def, stmts.get(at + 1..).unwrap_or_default(), body);
            }
            let inner = blocks_under(stmt).into_iter().chain(line_cases(stmt));
            for block in inner.collect::<Vec<_>>() {
                self.nested_reads_in(block, body);
            }
        }
    }

    /// Reports each change, inside a `ref` case, to what its `match` is over, made another way
    /// than through the case's names, as a `for ref` body's is (fennec#2828). The case is put
    /// back where it matched as its body ends, so the change would be lost, or the place gone.
    fn ref_cases_in(&mut self, stmts: &[Stmt], body: Option<&Body>) {
        for stmt in stmts {
            if let StmtKind::Expr(Expr { kind: ExprKind::Match { subject, arms }, .. }) = &stmt.kind
                && let Some(matched) = place(subject)
            {
                for arm in arms.iter().filter(|arm| arm.pattern.holds_ref()) {
                    let mut changes = self.changes_in(&arm.body, body);
                    given_new_values(&arm.body, &mut changes);
                    let shown = place_text(subject);
                    for (_, span) in changes.iter().filter(|(changed, _)| changed.overlaps(&matched)) {
                        let message = format!(
                            "you can't change `{}` while a `ref` case changes `{shown}`",
                            matched.root
                        );
                        self.problems.push(
                            Diagnostic::new(message, *span)
                                .with_help("change it through the case's names, or after the `match`"),
                        );
                    }
                }
            }
            let inner = blocks_under(stmt).into_iter().chain(line_cases(stmt));
            for block in inner.collect::<Vec<_>>() {
                self.ref_cases_in(block, body);
            }
        }
    }

    /// Reports the first change in `after` to each name around `def` that it reads.
    fn changed_after(&mut self, def: &FnDef, after: &[Stmt], body: Option<&Body>) {
        let params: Vec<String> = def.params.iter().map(|param| param.name.clone()).collect();
        let mut reads = fennec_syntax::sight::used_from_outside(&def.body, &params);
        reads.remove(&def.name);
        let mut changes = self.changes_in(after, body);
        given_new_values(after, &mut changes);
        changes.sort_by_key(|(_, span)| span.start);
        for (changed, span) in changes {
            if !reads.remove(&changed.root) {
                continue;
            }
            let (name, function) = (&changed.root, &def.name);
            let message =
                format!("this changes `{name}` after `{function}` is written, and `{function}` reads it");
            self.problems.push(Diagnostic::new(message, span).with_help(format!(
                "a nested function holds what it reads as it is where the function is written: pass `{name}` to `{function}` as a parameter, or write `{function}` after the last change to `{name}`"
            )));
        }
    }

    /// Reports each call inside an argument that changes a place the call it's passed to also
    /// changes: what a method changing its value is called on, or a `ref` argument's place.
    fn arguments_changing_their_call(&mut self, stmts: &[Stmt], body: Option<&Body>) {
        for stmt in stmts {
            for expr in exprs(stmt) {
                self.argument_changes_in(expr, body);
            }
            for block in blocks_under(stmt) {
                self.arguments_changing_their_call(block, body);
            }
        }
    }

    fn argument_changes_in(&mut self, expr: &Expr, body: Option<&Body>) {
        if let ExprKind::Call { callee, args } = &expr.kind {
            self.receiver_given_again(callee, args, body);
            let held = self.call_changes(callee, args, body);
            if !held.is_empty() {
                for arg in args {
                    let mut changed = Vec::new();
                    self.written_changes(&arg.value, body, &mut changed);
                    for (place, written, span) in changed {
                        let Some((both, _)) = held.iter().find(|(held, held_written)| {
                            held.overlaps(&place) && !written_apart(held_written, written)
                        }) else {
                            continue;
                        };
                        let message = format!(
                            "this changes `{}`, which the call it's passed to changes too",
                            both.shown()
                        );
                        self.problems.push(Diagnostic::new(message, span).with_help(ARGUMENT_CHANGES_FIX));
                    }
                }
            }
        }
        if let ExprKind::Match { arms, .. } = &expr.kind {
            for arm in arms {
                self.arguments_changing_their_call(&arm.body, body);
            }
        }
        for inner in crate::effects::children(expr) {
            self.argument_changes_in(inner, body);
        }
    }

    /// Reports each argument that reaches a part of its receiver the `ref self` method changes,
    /// as `p.change(p)` and `b.grab(b.items)` would: the method can change or free what the
    /// argument is read from. A number is passed as its value, so `counter.add(counter.step)` is
    /// fine, and `unit.keep(unit.home)` is when `keep` leaves `home` alone.
    fn receiver_given_again(&mut self, callee: &Expr, args: &[Arg], body: Option<&Body>) {
        let ExprKind::Attr { object, name, .. } = &callee.kind else { return };
        let Some(called_on) = changed_place(object) else { return };
        let Some(body) = body else { return };
        let Some(owner) = body.expr(object.span).and_then(Type::type_name) else { return };
        let Some((key, entry)) = self.checker.program.method(owner, name) else { return };
        if !entry.def.params.first().is_some_and(|param| param.is_self && param.is_mut) {
            return;
        }
        let changes = self.summary(&key).remove("self").unwrap_or_default();
        for arg in args.iter().filter(|arg| !arg.is_mut && !passed_as_a_value(body.expr(arg.value.span))) {
            let Some(given) = place(&arg.value) else { continue };
            if changes.iter().any(|inner| called_on.under(inner).overlaps(&given))
                && !written_apart(&arg.value, object)
            {
                let (first, second) =
                    (written(&arg.value, false, &self.names), written(object, false, &self.names));
                let message = format!("{first} overlaps {second}, which this method changes");
                let message = self.names.told(message, [&arg.value, object]);
                self.problems.push(Diagnostic::new(message, arg.value.span).with_help(RECEIVER_FIX));
            }
        }
    }

    /// Reports each generator expression, like `sum(bump(ref count) for x in xs)`, that changes a
    /// name around it. Its items are made as they're asked for, so when each change happens would
    /// depend on what takes them: a generator only reads.
    fn generators_in(&mut self, stmts: &[Stmt], body: Option<&Body>) {
        for stmt in stmts {
            for expr in exprs(stmt) {
                self.generators_in_expr(expr, body);
            }
            for block in blocks_under(stmt) {
                self.generators_in(block, body);
            }
        }
    }

    fn generators_in_expr(&mut self, expr: &Expr, body: Option<&Body>) {
        if let ExprKind::Comprehension { kind: CompKind::Generator, elem, value, names, cond, .. } =
            &expr.kind
        {
            let mut changed = Vec::new();
            for part in std::iter::once(elem.as_ref()).chain(value.as_deref()).chain(cond.as_deref()) {
                self.written_changes(part, body, &mut changed);
                given_as_ref(part, &mut changed);
            }
            let around = changed.into_iter().find(|(place, _, _)| !names.contains(&place.root));
            if let Some((place, _, span)) = around {
                let message = format!("this generator changes `{}`, a name around it", place.root);
                self.problems.push(
                    Diagnostic::new(message, span).with_help(
                        "a generator only reads, since its items are made as they're asked for: change it in a loop",
                    ),
                );
            }
        }
        if let ExprKind::Match { arms, .. } = &expr.kind {
            for arm in arms {
                self.generators_in(&arm.body, body);
            }
        }
        for inner in crate::effects::children(expr) {
            self.generators_in_expr(inner, body);
        }
    }

    /// The places a call itself changes, apart from what its arguments do, each with the place
    /// as it's written: what it's called on, for a method that changes its value, and what it
    /// changes under each `ref` argument.
    fn call_changes<'e>(
        &mut self,
        callee: &'e Expr,
        args: &'e [Arg],
        body: Option<&Body>,
    ) -> Vec<(Place, &'e Expr)> {
        let mut held = Vec::new();
        if let ExprKind::Attr { object, name, .. } = &callee.kind
            && let Some(receiver) = changed_place(object)
        {
            for inner in self.method_changes(object, name, body) {
                held.push((receiver.under(&inner), object.as_ref()));
            }
        }
        let callee_key = self.function_key(callee, body);
        for (at, arg) in placed(args) {
            let Some(given) = place(&arg.value).filter(|_| arg.is_mut) else { continue };
            let ty = body.and_then(|body| body.expr(arg.value.span));
            let inner = callee_key.as_ref().and_then(|key| self.param_changes(key, (at, arg), ty));
            for inner in inner.unwrap_or_else(|| vec![Vec::new()]) {
                held.push((given.under(&inner), &arg.value));
            }
        }
        held
    }

    /// What the calls in an expression change, as `call_changes` gives it, with where each call is.
    fn written_changes<'e>(
        &mut self,
        expr: &'e Expr,
        body: Option<&Body>,
        found: &mut Vec<(Place, &'e Expr, Span)>,
    ) {
        if let ExprKind::Call { callee, args } = &expr.kind {
            found.extend(
                self.call_changes(callee, args, body)
                    .into_iter()
                    .map(|(place, written)| (place, written, expr.span)),
            );
        }
        for inner in crate::effects::children(expr) {
            self.written_changes(inner, body, found);
        }
    }

    /// Every place a block changes, with where, not counting a name given a new value.
    fn changes_in(&mut self, stmts: &[Stmt], body: Option<&Body>) -> Vec<(Place, Span)> {
        let mut found = Vec::new();
        for stmt in stmts {
            if let StmtKind::Assign { target, .. } = &stmt.kind {
                let targets = match &target.kind {
                    ExprKind::Tuple(items) => items.iter().collect(),
                    _ => vec![target],
                };
                for target in targets {
                    if let Some(changed) = place(target).filter(|_| !matches!(target.kind, ExprKind::Name(_)))
                    {
                        found.push((changed, target.span));
                    }
                }
            }
            // A `ref` can change what it names.
            if let Some((_, held)) = crate::ref_lowering::named_ref(stmt)
                && let Some(named) = place(held)
            {
                found.push((named, held.span));
            }
            // A `for mut` writes each item back, whatever its body does with it.
            if let StmtKind::For { iter, is_mut: true, .. } = &stmt.kind {
                let iter = crate::parallel::parallel_items(iter).unwrap_or(iter);
                for (looped, written) in looped_over(iter) {
                    found.push((looped.under(&[None]), written.span));
                }
            }
            for expr in exprs(stmt) {
                self.calls_in(expr, body, &mut found);
            }
            for block in blocks_under(stmt) {
                found.extend(self.changes_in(block, body));
            }
        }
        found
    }

    /// The places the calls in an expression change.
    fn calls_in(&mut self, expr: &Expr, body: Option<&Body>, found: &mut Vec<(Place, Span)>) {
        if let ExprKind::Call { callee, args } = &expr.kind {
            if let ExprKind::Attr { object, name, .. } = &callee.kind
                && let Some(receiver) = place(object)
            {
                for inner in self.method_changes(object, name, body) {
                    found.push((receiver.under(&inner), expr.span));
                }
            }
            let callee_key = self.function_key(callee, body);
            for (at, arg) in placed(args) {
                let Some(given) = place(&arg.value).filter(|_| arg.is_mut) else { continue };
                let ty = body.and_then(|body| body.expr(arg.value.span));
                let inner = callee_key.as_ref().and_then(|key| self.param_changes(key, (at, arg), ty));
                for inner in inner.unwrap_or_else(|| vec![Vec::new()]) {
                    found.push((given.under(&inner), arg.value.span));
                }
            }
        }
        if let ExprKind::Match { subject, arms } = &expr.kind {
            // A `ref` case is put back in what the `match` is over, whatever its body does with it.
            if arms.iter().any(|arm| arm.pattern.holds_ref())
                && let Some(matched) = place(subject)
            {
                found.push((matched, subject.span));
            }
            for arm in arms {
                found.extend(self.changes_in(&arm.body, body));
            }
        }
        for inner in crate::effects::children(expr) {
            self.calls_in(inner, body, found);
        }
    }

    /// What a method call changes under what it's called on.
    fn method_changes(&mut self, object: &Expr, method: &str, body: Option<&Body>) -> Vec<Vec<Step>> {
        let Some(ty) = body.and_then(|body| body.expr(object.span)) else { return Vec::new() };
        self.changes_by(ty, method)
    }

    /// What a method changes under a value of type `ty`: everything, for a built-in method that
    /// changes its value, and what the method's summary says for a `mut self` one, std's own for a
    /// built-in type included, as a list's `extend` and `remove`. A union's is what any of its
    /// members' changes, and one a type parameter's interface asks for is known where the type is.
    fn changes_by(&mut self, ty: &Type, method: &str) -> Vec<Vec<Step>> {
        if let Some(found) = builtins::method(ty, method) {
            return if found.changes { vec![Vec::new()] } else { Vec::new() };
        }
        let program = &self.checker.program;
        match ty {
            Type::Union(members) => {
                return members.iter().flat_map(|member| self.changes_by(member, method)).collect();
            }
            // One that isn't None there, as a check showed: the call is written on what it holds.
            Type::Optional(held) => return self.changes_by(held, method),
            Type::Param(_) => {
                let changes = |def: &FnDef| {
                    def.name == method
                        && def.params.first().is_some_and(|param| param.is_self && param.is_mut)
                };
                let asked =
                    program.interfaces.values().any(|interface| interface.methods.iter().any(changes));
                return if asked { vec![vec![Some(format!("{method}()"))]] } else { Vec::new() };
            }
            _ => {}
        }
        let Some(owner) = ty.method_owner() else { return Vec::new() };
        let Some((key, entry)) = program.method(owner, method) else { return Vec::new() };
        if !entry.def.params.first().is_some_and(|param| param.is_self && param.is_mut) {
            return Vec::new();
        }
        let found = self.summary(&key).get("self").cloned().unwrap_or_default();
        found.into_iter().flat_map(|steps| self.known(Some(ty), steps)).collect()
    }

    /// The places a summary's `steps` are under a value of type `ty`: where the last is a method an
    /// interface asks for, what that method of the type there changes. It stays as it is where the
    /// type isn't known, as in another function with a type parameter.
    fn known(&mut self, ty: Option<&Type>, mut steps: Vec<Step>) -> Vec<Vec<Step>> {
        let Some(method) = steps.last().and_then(asked_for).map(str::to_owned) else { return vec![steps] };
        let before = steps.get(..steps.len() - 1).unwrap_or_default();
        let Some(there) = ty.and_then(|ty| self.type_under(ty, before)) else { return vec![steps] };
        steps.pop();
        let changes = self.changes_by(&there, &method);
        changes.into_iter().map(|inner| steps.iter().cloned().chain(inner).collect()).collect()
    }

    /// The type of what `steps` go to in a value of type `ty`, where it's plain to see.
    fn type_under(&self, ty: &Type, steps: &[Step]) -> Option<Type> {
        let mut ty = ty.clone();
        for step in steps {
            ty = match (ty.without_none(), step) {
                (Type::List(item) | Type::Array(item, _) | Type::Dict(_, item) | Type::Table(item), None) => {
                    *item
                }
                (Type::Generic(owner, given), Some(field)) => {
                    let params = self.checker.program.type_params(&owner).into_iter();
                    let named: Vec<(String, Type)> = params.zip(given).collect();
                    self.checker.field_type_known(&owner, None, field)?.substitute(&named)
                }
                _ => return None,
            };
        }
        Some(ty)
    }

    /// The key of the function a call names, when it's one of the program's.
    fn function_key(&self, callee: &Expr, body: Option<&Body>) -> Option<String> {
        match &callee.kind {
            // The function the checker found the call names, as std's code calling the builtin
            // `round` beside a program's own `round` doesn't name the program's.
            ExprKind::Name(name) => match body.and_then(|body| body.expr(callee.span)) {
                Some(Type::Function(key)) => Some(key.clone()),
                Some(_) => None,
                None => self
                    .checker
                    .program
                    .functions
                    .get(name)
                    .filter(|entry| entry.prelude || !callee.span.in_prelude())
                    .map(|_| name.clone()),
            },
            ExprKind::Attr { object, name, .. } => {
                let owner = body.and_then(|body| body.expr(object.span))?.type_name()?;
                self.checker.program.method(owner, name).map(|(key, _)| key)
            }
            _ => None,
        }
    }

    /// What a function changes under the parameter an argument of type `ty` is given for, by
    /// position or name. A method's `self` comes first, so positions skip it.
    fn param_changes(
        &mut self,
        key: &str,
        (at, arg): (usize, &Arg),
        ty: Option<&Type>,
    ) -> Option<Vec<Vec<Step>>> {
        let def = &self.checker.program.functions.get(key)?.def;
        let skip = usize::from(def.takes_self());
        let param = match &arg.name {
            Some(name) => def.params.iter().find(|param| &param.name == name)?,
            None => def.params.get(at + skip)?,
        };
        let name = param.name.clone();
        let found = self.summary(key).get(&name).cloned().unwrap_or_default();
        Some(found.into_iter().flat_map(|steps| self.known(ty, steps)).collect())
    }

    /// What a function changes under each `mut` parameter, worked out once. Functions that
    /// call each other are worked out together, as one group: each pass over the group sees what
    /// the last found, until a pass finds nothing more, and then the whole group is settled.
    fn summary(&mut self, key: &str) -> Summary {
        if let Some(settled) = self.settled.0.get(key) {
            return settled.clone();
        }
        if let Some(&place) = self.places.get(key) {
            self.lowest = self.lowest.min(place);
            self.calls_back += 1;
            return self.summaries.get(key).cloned().unwrap_or_default();
        }
        if !self.checker.program.functions.contains_key(key) {
            return Summary::new();
        }
        let place = self.open.len();
        self.open.push(key.to_owned());
        self.places.insert(key.to_owned(), place);
        let outer = std::mem::replace(&mut self.lowest, place);
        let calls_back = self.calls_back;
        let found = self.worked_out(key);
        self.summaries.insert(key.to_owned(), found);
        let lowest = std::mem::replace(&mut self.lowest, outer);
        self.lowest = self.lowest.min(lowest);
        if lowest >= place {
            // One function alone needs another pass only when something called back into it.
            let again = self.open.len() > place + 1 || self.calls_back > calls_back;
            self.settle_group(place, again);
        }
        self.settled.0.get(key).or_else(|| self.summaries.get(key)).cloned().unwrap_or_default()
    }

    /// Works the group starting at `first` in `open` out again until nothing more is found,
    /// then settles it.
    fn settle_group(&mut self, first: usize, again: bool) {
        let group: Vec<String> = self.open.split_off(first);
        let mut grew = again;
        while grew {
            grew = false;
            for key in &group {
                let outer = std::mem::replace(&mut self.lowest, usize::MAX);
                let found = summed_up(self.worked_out(key));
                self.lowest = outer;
                if self.summaries.get(key) != Some(&found) {
                    self.summaries.insert(key.clone(), found);
                    grew = true;
                }
            }
        }
        for key in group {
            self.places.remove(&key);
            let found = self.summaries.remove(&key).unwrap_or_default();
            self.settled.0.insert(key, found);
        }
    }

    /// One pass over a function's body: what it changes under each `mut` parameter, given what's
    /// known so far of what it calls.
    fn worked_out(&mut self, key: &str) -> Summary {
        let checker = self.checker;
        let Some(entry) = checker.program.functions.get(key) else { return Summary::new() };
        let def = &entry.def;
        let mutable: Vec<&str> =
            def.params.iter().filter(|param| param.is_mut).map(|param| param.name.as_str()).collect();
        let mut summary = Summary::new();
        // A parameter given a new value, as `place = value` or `place += 1`, changes the place it was
        // given as much as `place.clear()` does.
        let mut changes = self.changes_in(&def.body, checker.typed.get(key));
        given_new_values(&def.body, &mut changes);
        for (changed, _) in changes {
            if mutable.contains(&changed.root.as_str()) {
                let found = summary.entry(changed.root).or_default();
                if !found.contains(&changed.steps) {
                    found.push(changed.steps);
                }
            }
        }
        summary
    }
}

/// Reports each `mut` argument whose place another argument of the same call can reach, in a
/// function's body or a nested function's. What a method is called on counts as an argument.
pub(crate) fn check_arguments(stmts: &[Stmt]) -> Vec<Diagnostic> {
    let mut problems = Vec::new();
    let (placed, names) = crate::ref_names::as_places(stmts);
    arguments_in_block(&placed, &names, &mut problems);
    problems
}

fn arguments_in_block(stmts: &[Stmt], names: &RefNames, problems: &mut Vec<Diagnostic>) {
    for stmt in stmts {
        for expr in exprs(stmt) {
            arguments_in(expr, names, problems);
        }
        for block in blocks_under(stmt) {
            arguments_in_block(block, names, problems);
        }
        if let StmtKind::Def(def) = &stmt.kind {
            arguments_in_block(&def.body, names, problems);
        }
    }
}

fn arguments_in(expr: &Expr, names: &RefNames, problems: &mut Vec<Diagnostic>) {
    if let ExprKind::Call { callee, args } = &expr.kind {
        overlapping_arguments(callee, args, names, problems);
    }
    if let ExprKind::Match { arms, .. } = &expr.kind {
        for arm in arms {
            arguments_in_block(&arm.body, names, problems);
        }
    }
    for inner in crate::effects::children(expr) {
        arguments_in(inner, names, problems);
    }
}

fn overlapping_arguments(callee: &Expr, args: &[Arg], names: &RefNames, problems: &mut Vec<Diagnostic>) {
    let receiver = match &callee.kind {
        ExprKind::Attr { object, .. } => place(object).map(|found| (found, object.as_ref())),
        _ => None,
    };
    let mut earlier: Vec<(Place, &Expr, bool)> = Vec::new();
    for arg in args {
        let Some(given) = place(&arg.value) else { continue };
        // Two `ref`s into one collection overlap however they're written, `xs[0]` and `xs[2]` too:
        // each has its place to itself. A value read beside a `ref` is apart when its index is
        // written as a different one.
        let clash = earlier.iter().find(|(other, written, is_mut)| {
            (arg.is_mut || *is_mut)
                && given.overlaps(other)
                && ((arg.is_mut && *is_mut) || !written_apart(&arg.value, written))
        });
        let held = receiver.as_ref().filter(|(called_on, _)| arg.is_mut && given.overlaps(called_on));
        if let Some((_, other, is_mut)) = clash {
            let (first, second) = (written(other, *is_mut, names), written(&arg.value, arg.is_mut, names));
            let message = names.told(format!("{first} and {second} overlap"), [other, &arg.value]);
            let items = arg.is_mut && *is_mut && first != second && given.steps.contains(&None);
            let fix = if items { ITEMS_FIX } else { OVERLAP_FIX };
            problems.push(Diagnostic::new(message, arg.value.span).with_help(fix));
        } else if let Some((_, called_on)) = held {
            let (first, second) = (written(&arg.value, true, names), written(called_on, false, names));
            let message = format!("{first} overlaps {second}, which this method is called on");
            let message = names.told(message, [&arg.value, called_on]);
            problems.push(Diagnostic::new(message, arg.value.span).with_help(OVERLAP_FIX));
        }
        earlier.push((given, &arg.value, arg.is_mut));
    }
    picked_by_a_mut_argument(callee, args, names, problems);
}

/// Every place an expression gives a call as `ref`, which the call may give a new value, with the
/// call's span.
fn given_as_ref<'e>(expr: &'e Expr, found: &mut Vec<(Place, &'e Expr, Span)>) {
    if let ExprKind::Call { args, .. } = &expr.kind {
        for arg in args.iter().filter(|arg| arg.is_mut) {
            if let Some(given) = place(&arg.value) {
                found.push((given, &arg.value, expr.span));
            }
        }
    }
    for inner in crate::effects::children(expr) {
        given_as_ref(inner, found);
    }
}

/// Whether two places are written with different indexes that are known as written, like `xs[0]`
/// and `xs[1]`, so they can't be one item. `xs[-1]` could be `xs[0]`, so an index counted from the
/// end isn't known.
fn written_apart(first: &Expr, second: &Expr) -> bool {
    steps_of(first).iter().zip(&steps_of(second)).any(|(one, other)| match (&one.kind, &other.kind) {
        (ExprKind::Int(one), ExprKind::Int(other)) => one != other,
        (ExprKind::Str(one), ExprKind::Str(other)) => one != other,
        _ => false,
    })
}

/// What each step along a place goes by, from its root: an index, or for a field the field's own
/// expression, which is never told apart here, since `Place::overlaps` compares fields.
fn steps_of(expr: &Expr) -> Vec<&Expr> {
    let (object, step) = match &expr.kind {
        ExprKind::Attr { object, .. } => (object, expr),
        ExprKind::Index { object, index } => (object, index.as_ref()),
        _ => return Vec::new(),
    };
    let mut steps = steps_of(object);
    steps.push(step);
    steps
}

/// `units[at].step(mut at)` and `f(mut xs[i], mut i)`: a `mut` argument changes what picks the
/// place another argument names, so which place that is would depend on when it's read.
fn picked_by_a_mut_argument(callee: &Expr, args: &[Arg], names: &RefNames, problems: &mut Vec<Diagnostic>) {
    let receiver = match &callee.kind {
        ExprKind::Attr { object, .. } => Some(object.as_ref()),
        _ => None,
    };
    let others = || receiver.into_iter().chain(args.iter().map(|arg| &arg.value));
    for arg in args.iter().filter(|arg| arg.is_mut) {
        let Some(changed) = place(&arg.value) else { continue };
        let picked = others().find(|other| {
            other.span != arg.value.span && place(other).is_some() && picks_with(other, &changed)
        });
        if let Some(other) = picked {
            let (first, second) = (written(&arg.value, true, names), written(other, false, names));
            let message = format!("{first} changes what picks {second}");
            problems.push(
                Diagnostic::new(message, arg.value.span)
                    .with_help("hold the index in another name, and give that name as `ref`"),
            );
        }
    }
}

/// Whether an index along a place reads `changed`.
fn picks_with(expr: &Expr, changed: &Place) -> bool {
    match &expr.kind {
        ExprKind::Attr { object, .. } => picks_with(object, changed),
        ExprKind::Index { object, index } => reads(index, changed) || picks_with(object, changed),
        _ => false,
    }
}

fn reads(expr: &Expr, changed: &Place) -> bool {
    place(expr).is_some_and(|found| found.overlaps(changed))
        || crate::effects::children(expr).into_iter().any(|inner| reads(inner, changed))
}

/// The rule behind each of these errors, said first in each one's help so they read as one rule:
/// `f(ref xs[i], ref xs[j])`, `bag.grab(bag.items)` and an argument that changes what its call
/// changes all reach one thing two ways while it changes.
macro_rules! one_way_in {
    ($fix:literal) => {
        concat!("a call has to be the only way to reach what it changes: ", $fix)
    };
}

const ARGUMENT_CHANGES_FIX: &str = one_way_in!(
    "make that change on the line before, keeping what it gives back in a name, and pass the name"
);

const OVERLAP_FIX: &str =
    one_way_in!("pass a value you made first, like `item = xs[j]`, or make the changes one at a time");

const RECEIVER_FIX: &str = one_way_in!("pass a value you made first, like `held = bag.items`");

/// Two `ref`s into one collection, at indexes written apart or not.
const ITEMS_FIX: &str = one_way_in!(
    "two items of one collection may be the same one, even at different indexes, so make the changes one at a time"
);

/// Whether a value is passed as itself, leaving nothing behind that the callee could change.
fn passed_as_a_value(ty: Option<&Type>) -> bool {
    matches!(ty, Some(Type::Bool | Type::Int | Type::Float | Type::Sized(_) | Type::None | Type::Unknown))
}

/// An argument that names a place, in backticks as it's written.
fn written(expr: &Expr, is_mut: bool, names: &RefNames) -> String {
    let word = if is_mut { "ref " } else { "" };
    format!("`{word}{}`", names.place_text(expr))
}

/// A place as it's written, with `...` for an index that's more than a short one.
pub(crate) fn shown_place(place: &Expr) -> String {
    fennec_syntax::short_text(place).unwrap_or_else(|| place_text(place))
}

pub(crate) fn place_text(expr: &Expr) -> String {
    match &expr.kind {
        ExprKind::Name(name) => name.clone(),
        ExprKind::Attr { object, name, .. } => format!("{}.{name}", place_text(object)),
        ExprKind::Index { object, index } => {
            let at = fennec_syntax::short_index(index).unwrap_or_else(|| "...".to_owned());
            format!("{}[{at}]", place_text(object))
        }
        // Changed where it is, it's the dict's value for that key.
        _ => match crate::put_first::put_in(expr) {
            Some(dict) => format!("{}[...]", place_text(dict)),
            None => "...".to_owned(),
        },
    }
}

/// Each argument of a call, with how many by position come before it: where one by position goes.
fn placed(args: &[Arg]) -> impl Iterator<Item = (usize, &Arg)> {
    args.iter().scan(0, |next, arg| {
        let at = *next;
        *next += usize::from(arg.name.is_none());
        Some((at, arg))
    })
}

/// Every statement in `body`, those in blocks inside it included, a `match` case's among them,
/// but not those in a `def` written inside it, which is walked as its own.
pub(crate) fn statements<'s>(body: &'s [Stmt], all: &mut Vec<&'s Stmt>) {
    for stmt in body {
        all.push(stmt);
        for body in blocks_under(stmt) {
            statements(body, all);
        }
        stmt_exprs(stmt).into_iter().flat_map(all_cases).for_each(|body| statements(body, all));
    }
}

/// Whether a statement uses a name anywhere in it.
fn mentions(stmt: &Stmt, name: &str) -> bool {
    let mut found = false;
    fennec_syntax::read::in_stmts(std::slice::from_ref(stmt), &mut |expr| {
        found |= matches!(&expr.kind, ExprKind::Name(named) if named == name);
    });
    found
}

/// Each name some statements give a new value, as `count = 2` or `count += 1` does, as a place
/// of the whole name, with where. A nested function's own statements are its own.
pub(crate) fn given_new_values(stmts: &[Stmt], found: &mut Vec<(Place, Span)>) {
    for stmt in stmts {
        if let StmtKind::Assign { target, .. } = &stmt.kind
            && stmt.kind.local_ref().is_none()
        {
            let targets = match &target.kind {
                ExprKind::Tuple(items) => items.iter().collect(),
                _ => vec![target],
            };
            for target in targets {
                if let ExprKind::Name(name) = &target.kind {
                    found.push((Place { root: name.clone(), steps: Vec::new() }, target.span));
                }
            }
        }
        let inner = blocks_under(stmt).into_iter().chain(line_cases(stmt));
        for block in inner.collect::<Vec<_>>() {
            given_new_values(block, found);
        }
    }
}

/// Where some statements give a new value to all of a place that a name stood for before it was
/// written in (`ref_lowering`).
fn given_for_a_name(stmts: &[Stmt]) -> Vec<Span> {
    let mut all = Vec::new();
    statements(stmts, &mut all);
    let mut found = Vec::new();
    for stmt in all {
        let StmtKind::Assign { target, .. } = &stmt.kind else { continue };
        let targets = match &target.kind {
            ExprKind::Tuple(items) => items.iter().collect(),
            _ => vec![target],
        };
        let stood = |target: &&Expr| !matches!(target.kind, ExprKind::Name(_)) && followed(target).is_some();
        found.extend(targets.into_iter().filter(stood).map(|target| target.span));
    }
    found
}

/// Each `ref name = place` in some statements, with the span of its place.
fn refs_in(stmts: &[Stmt], found: &mut Vec<(String, Span)>) {
    for stmt in stmts {
        if let Some((name, held)) = crate::ref_lowering::named_ref(stmt) {
            found.push((name.to_owned(), held.span));
        }
        for block in blocks_under(stmt).into_iter().chain(line_cases(stmt)) {
            refs_in(block, found);
        }
    }
}
