//! `match`: the names each `case` binds, its guard, and whether the cases cover every case
//! of an enum. A guarded case never counts toward covering one.
//! Matching a result looks through `Ok`: `case Ok(x)` and `case x` bind the value, and
//! `case Err(e)` or `case NotFound(path)` the error.

use fennec_syntax::{Diagnostic, Expr, ExprKind, MatchArm, Pattern, Span};

use crate::function::FnCx;
use crate::named::POSITIONAL;
use crate::program::TypeKind;
use crate::types::{Type, a};

impl FnCx<'_> {
    /// The case of `owners` spelled most like `name`, or what their cases are.
    fn cases_help(&self, owners: &[String], name: &str) -> String {
        let cases: Vec<String> = owners
            .iter()
            .filter_map(|owner| self.checker.program.type_info(owner))
            .flat_map(|info| info.def.cases.iter().map(|case| case.name.clone()))
            .collect();
        match crate::messages::spelled_most_like(name, cases.iter().map(String::as_str)) {
            Some(similar) => format!("did you mean `.{similar}`?"),
            None if cases.is_empty() => "match it by its fields instead, as `case value:`".to_owned(),
            None => {
                let shown: Vec<String> = cases.iter().map(|case| format!("`.{case}`")).collect();
                format!("its cases are {}", shown.join(", "))
            }
        }
    }

    /// A `match`. `wanted` is the type expected of its value, if any, which each case's
    /// value is expected to have too.
    pub(crate) fn match_expr(
        &mut self,
        subject: &Expr,
        arms: &[MatchArm],
        span: Span,
        wanted: Option<Type>,
    ) -> Type {
        self.whole_union(subject, arms);
        let ty = self.expr(subject);
        self.needs_a_value("this `match` would look at", subject);
        let outer = std::mem::replace(&mut self.tail, wanted);
        self.track_place(subject);
        if let Some(path) = crate::stmt::path(subject) {
            self.track_union(&path, subject.span);
        }
        let before = self.snapshot();
        let mut paths = Vec::new();
        let mut values = Vec::new();
        let mut written = Vec::new();
        // The errors earlier cases took all of, which a later `case Err(name)` or `case _:` can't
        // hold, and the cases taken of each error with cases, which is taken once all of its are.
        let mut taken: Vec<String> = Vec::new();
        let mut cases_taken: Vec<(String, String)> = Vec::new();
        // The members of a union earlier cases took all of, which a later `case _:` doesn't hold.
        let mut members_taken: Vec<Type> = Vec::new();
        self.result_cases_gone(arms);
        for arm in arms {
            self.push(false);
            self.narrow_to_case(subject, &arm.pattern);
            let said = self.checker.diagnostics.len();
            self.note_undotted_case(&arm.pattern, &ty, arm.header());
            let left = self.without_taken(&ty, &taken);
            // A case naming what an earlier one took is matched against the whole type, as before.
            let names_taken = alternatives(&arm.pattern).iter().any(|pattern| {
                matches!(pattern, Pattern::Variant { name, dotted: false, .. } if taken.contains(name))
            });
            self.bind_pattern(&arm.pattern, if names_taken { &ty } else { &left }, arm.header());
            self.lent_bound(subject, &ty);
            self.ref_case_reaches(subject, arm);
            if let Some(case) = one_line_case(subject, arm) {
                self.said_of_case(said, arm.header(), case);
            }
            self.narrow_to_left(subject, arm, (&ty, &left));
            self.narrow_to_members_left(subject, arm, &ty, &members_taken);
            if arm.guard.is_none() {
                for pattern in alternatives(&arm.pattern) {
                    taken.extend(self.error_taken(pattern, &ty));
                    cases_taken.extend(self.case_taken(pattern, &ty));
                    members_taken.extend(self.member_taken(pattern, &ty));
                }
                taken.extend(self.every_case_taken(&ty, &cases_taken, &taken));
            }
            if let Some(guard) = &arm.guard {
                self.guard(guard);
            }
            let flow = self.stmts(&arm.body, true);
            self.pop();
            if !flow.exits {
                paths.push(self.snapshot());
                values.push(flow.ty);
                let mut last = Vec::new();
                crate::expect::given_last(&arm.body, &mut last);
                written.push(last);
            }
            self.restore(&before);
        }
        self.tail = outer;
        self.merge(&paths);
        // A `match` that might take no case goes on past it from where it started, so a source
        // has lent after it only if it had before it.
        if !self.takes_every_case(&ty, arms) && before.lent == crate::function::Lending::NotYet {
            self.lent_here = crate::function::Lending::NotYet;
        }
        self.check_cases(&ty, arms, subject.span);
        let refs = arms.iter().any(|arm| arm.pattern.holds_ref());
        if refs {
            self.ref_cases(subject, arms, &ty, span);
        }
        if values.is_empty() {
            return Type::Unit;
        }
        self.whole_beside_floats(&written, &mut values);
        let value = self.join_or_report(&values, span, "the cases of this `match` give");
        let statement = self.statement_matches.contains(&(span.start, span.end));
        if refs && statement && !matches!(self.checker.settled(&value), Type::Unit | Type::Unknown) {
            self.error(
                Diagnostic::new("a `match` with a `ref` case gives back nothing", span)
                    .with_help(
                        "take the value off each case's last line, and give it back on a line after the `match`, as `total`",
                    ),
            );
        }
        value
    }

    /// The names a `ref` case binds are the subject's own parts, so what's changed through one is
    /// changed in the subject.
    fn ref_case_reaches(&mut self, subject: &Expr, arm: &MatchArm) {
        if arm.pattern.holds_ref()
            && let Some(root) = crate::place::root(subject)
        {
            for name in self.innermost_names() {
                self.reaches_into(&name, root);
            }
        }
    }

    /// Reports the first `case Ok` or `case Err` a program wrote: one is enough to say they're gone.
    fn result_cases_gone(&mut self, arms: &[MatchArm]) {
        let gone = arms.iter().find(|arm| {
            crate::gone::written_by_hand(arm.span)
                && alternatives(&arm.pattern).iter().any(|pattern| {
                    matches!(pattern, Pattern::Variant { name, dotted: false, .. } if name == "Ok" || name == "Err")
                })
        });
        if let Some(arm) = gone {
            self.error(crate::gone::result_case(arm.header()));
        }
    }

    /// The member of a union a `case Table(rows):` takes all of: one named by its type, with
    /// nothing but names and `_` inside.
    fn member_taken(&self, pattern: &Pattern, subject: &Type) -> Option<Type> {
        let Type::Union(members) = self.checker.settled(subject) else { return None };
        let Pattern::Variant { name, dotted: false, args, .. } = pattern else { return None };
        if !args.iter().all(always_matches) {
            return None;
        }
        member_called(&members, name).cloned()
    }

    /// `case _:` after cases that took all of some members of a union: the subject holds what's
    /// left inside it, as `is` narrows it, so `case _:` after `case Table(rows):` on a
    /// `Table | (int) -> str` can call it.
    fn narrow_to_members_left(&mut self, subject: &Expr, arm: &MatchArm, ty: &Type, taken: &[Type]) {
        if !matches!(arm.pattern, Pattern::Wildcard) || arm.guard.is_some() || taken.is_empty() {
            return;
        }
        let Type::Union(members) = self.checker.settled(ty) else { return };
        let left: Vec<Type> = members.into_iter().filter(|member| !taken.contains(member)).collect();
        let narrowed = match left.as_slice() {
            [] => return,
            [one] => one.clone(),
            _ => Type::Union(left),
        };
        // The arm's end puts back what the subject held before it.
        if let Some(path) = crate::stmt::path(subject)
            && let Some(binding) = self.binding_mut(&path)
        {
            binding.ty = narrowed;
        }
    }

    /// A name last given one member of its union, matched against another, as `case Dot(at=_):` after
    /// `held = 4`, is matched as the union it is, as `is` tells its members apart whatever it was
    /// last given.
    fn whole_union(&mut self, subject: &Expr, arms: &[MatchArm]) {
        let Some(path) = crate::stmt::followed(subject) else { return };
        let (Some(whole), Some((held, _))) = (self.union_of(&path), self.lookup(&path)) else { return };
        let (Type::Union(members), held) = (&whole, self.checker.settled(&held)) else { return };
        let names_another = arms.iter().flat_map(|arm| alternatives(&arm.pattern)).any(|pattern| {
            matches!(pattern, Pattern::Variant { name, dotted: false, .. }
                if member_called(members, name).is_some_and(|member| *member != held))
        });
        if members.contains(&held) && names_another {
            self.set_type(&path, whole);
        }
    }

    /// A case naming a member of the union its subject holds, as `case Circle(radius=_):`,
    /// narrows the subject to that member inside the case, as `is` does.
    fn narrow_to_case(&mut self, subject: &Expr, pattern: &Pattern) {
        let Some(path) = crate::stmt::path(subject) else { return };
        let Pattern::Variant { name, dotted: false, .. } = pattern else { return };
        // A generic type is named without its arguments, as `Box` for the union's `Box[int]`.
        if let Some(Type::Union(members)) = self.union_of(&path)
            && let Some(member @ Type::Generic(..)) = member_called(&members, name)
        {
            if let Some(binding) = self.binding_mut(&path) {
                binding.ty = member.clone();
            }
            return;
        }
        self.narrow_members(&[(path, name.clone(), true)]);
    }

    /// `case _:` after cases that took all of some errors of a union: the subject holds what's left
    /// inside it, as a `case name:` there would, so `except why:`'s `case _: fail why` passes up only
    /// what the earlier cases left.
    fn narrow_to_left(&mut self, subject: &Expr, arm: &MatchArm, (ty, left): (&Type, &Type)) {
        if !matches!(arm.pattern, Pattern::Wildcard) || arm.guard.is_some() {
            return;
        }
        let (Type::Named(_) | Type::Errors(_), Type::Errors(_)) = (left, self.checker.settled(ty)) else {
            return;
        };
        // The arm's end puts back what the subject held before it.
        if let Some(path) = crate::stmt::path(subject)
            && let Some(binding) = self.binding_mut(&path)
        {
            binding.ty = left.clone();
        }
    }

    /// A `match` with a `ref` case changes what it's over: it's a statement of its own, over a
    /// place held in a mut name, and each `ref` is a field of the case it's in, beside names,
    /// `_`s and literals, so the case can be put back whole where it ends.
    fn ref_cases(&mut self, subject: &Expr, arms: &[MatchArm], ty: &Type, span: Span) {
        if !self.statement_matches.contains(&(span.start, span.end)) {
            self.error(
                Diagnostic::new("a `match` with a `ref` case is a statement of its own", span)
                    .with_help("write it on a line of its own, as `match item:`, not after `=` or `return`"),
            );
        }
        if plain_place(subject) {
            self.mut_place(
                subject,
                "a `ref` case changes what the `match` is over, so it has to be held in a mut name",
            );
            self.root_kept(subject, arms);
        } else {
            self.error(
                Diagnostic::new(
                    "a `ref` case changes what the `match` is over, which has to be a place",
                    subject.span,
                )
                .with_help(
                    "match a name, a field or an item at a name's position, like `match ui[widget_id].kind:`",
                ),
            );
        }
        let owner = self.checker.settled(ty).type_name().map(str::to_owned);
        let mut cases = Vec::new();
        for arm in arms {
            let Pattern::Variant { name, args, .. } = &arm.pattern else {
                if arm.pattern.holds_ref() {
                    self.error(
                        Diagnostic::new("`ref` names a field of the case it's in", arm.header()).with_help(
                            ref_help(
                                &arm.pattern,
                                "write it inside a case's parentheses, like `case .Button(ref clicks):`",
                            ),
                        ),
                    );
                }
                cases.push(None);
                continue;
            };
            if !args.iter().any(|arg| matches!(arg, Pattern::RefBind(_))) {
                if arm.pattern.holds_ref() {
                    self.error(
                        Diagnostic::new("`ref` names a field of the case it's in", arm.header()).with_help(ref_help(
                            &arm.pattern,
                            "write it right inside the case's parentheses, like `case .Button(ref clicks):`",
                        )),
                    );
                }
                cases.push(None);
                continue;
            }
            if args.iter().any(|arg| {
                !matches!(
                    arg,
                    Pattern::RefBind(_) | Pattern::Bind(_) | Pattern::Wildcard | Pattern::Literal(_)
                )
            }) {
                self.error(
                    Diagnostic::new(
                        "a case with a `ref` matches its other fields by name, `_` or a literal",
                        arm.header(),
                    )
                    .with_help("name the field, as `ref target`, and match what's inside it in the case's body, as `match target:`"),
                );
            }
            // A `ref` names a field of one of an enum's cases, which the case is rebuilt from to
            // put it back: anything else has no such fields.
            let fields = owner.as_ref().and_then(|owner| self.enum_case_fields(owner, name));
            if fields.is_none() {
                let message = format!(
                    "a `ref` case changes a field of one of an enum's cases, and this `match` is over {}",
                    a(&self.checker.settled(ty))
                );
                self.error(Diagnostic::new(message, arm.header()).with_help(
                    "change what it holds through its own fields, or with `ref` on a name, as `ref held = items[at]`",
                ));
            }
            cases.push(fields);
        }
        self.checker.ref_matches.insert((span.start, span.end), cases);
    }

    /// A `ref` case is put back into the name its place is in, so no case can give that name to
    /// something else.
    fn root_kept(&mut self, subject: &Expr, arms: &[MatchArm]) {
        let Some(root) = place_root(subject) else { return };
        for arm in arms.iter().filter(|arm| arm.pattern.holds_ref()) {
            if pattern_names(&arm.pattern).iter().any(|bound| bound == root) {
                let message = format!(
                    "`{root}` holds what this `match` changes, so a case can't name something else `{root}`"
                );
                self.error(Diagnostic::new(message, arm.header()).with_help("give it a name of its own"));
            }
        }
    }

    /// A result's type with the errors `taken` by earlier cases left out of its error, when that
    /// leaves one: `case Err(error)` after `case Err(TimedOut(...))` on `fails SqlError | TimedOut`
    /// holds a `SqlError`.
    fn without_taken(&self, subject: &Type, taken: &[String]) -> Type {
        let settled = self.checker.settled(subject);
        let left = |members: &[String]| -> Option<Type> {
            let left: Vec<String> =
                members.iter().filter(|member| !taken.contains(member)).cloned().collect();
            match left.as_slice() {
                [] => None,
                [one] => Some(Type::Named(one.clone())),
                _ if left.len() < members.len() => Some(Type::Errors(left)),
                _ => None,
            }
        };
        match &settled {
            Type::Result(value, error) => match error.as_ref() {
                Type::Errors(members) => left(members)
                    .map_or_else(|| subject.clone(), |error| Type::Result(value.clone(), Box::new(error))),
                _ => subject.clone(),
            },
            // What `except why:` names when a call can fail several ways: its cases, whose
            // later cases hold what the earlier ones left.
            Type::Errors(members) => left(members).unwrap_or_else(|| subject.clone()),
            _ => subject.clone(),
        }
    }

    /// The error a `case Err(X(...))` takes all of: a plain error `X` of the result's union, with
    /// nothing but names and `_` inside.
    fn error_taken(&self, pattern: &Pattern, subject: &Type) -> Option<String> {
        let plain =
            |taken: &str| self.checker.program.type_info(taken).is_some_and(|info| info.def.cases.is_empty());
        match self.checker.settled(subject) {
            Type::Result(_, error) => {
                let Type::Errors(members) = *error else { return None };
                let Pattern::Variant { name, dotted: false, args, .. } = pattern else { return None };
                let [Pattern::Variant { name: taken, dotted: false, args: inner, .. }] = args.as_slice()
                else {
                    return None;
                };
                (name == "Err" && plain(taken) && members.contains(taken) && inner.iter().all(always_matches))
                    .then(|| taken.clone())
            }
            // `case Gone(path):` on what failed one of several ways takes all of `Gone`.
            Type::Errors(members) => {
                let Pattern::Variant { name: taken, dotted: false, args: inner, .. } = pattern else {
                    return None;
                };
                (plain(taken) && members.contains(taken) && inner.iter().all(always_matches))
                    .then(|| taken.clone())
            }
            _ => None,
        }
    }

    /// The case of an error with cases that a `case .Closed():` takes all of, on what failed one of
    /// several ways: the error whose case it is, and the case, with nothing but names and `_` inside.
    fn case_taken(&self, pattern: &Pattern, subject: &Type) -> Option<(String, String)> {
        let Type::Errors(members) = self.checker.settled(subject) else { return None };
        let Pattern::Variant { name: case, dotted: true, args, .. } = pattern else { return None };
        if !args.iter().all(always_matches) {
            return None;
        }
        let mut owners = members.iter().filter(|member| {
            self.checker
                .program
                .type_info(member)
                .is_some_and(|info| info.def.cases.iter().any(|found| found.name == *case))
        });
        let (Some(owner), None) = (owners.next(), owners.next()) else { return None };
        Some((owner.clone(), case.clone()))
    }

    /// The errors with cases every one of whose cases has been taken, and that aren't taken yet.
    fn every_case_taken(
        &self,
        subject: &Type,
        cases_taken: &[(String, String)],
        taken: &[String],
    ) -> Vec<String> {
        let Type::Errors(members) = self.checker.settled(subject) else { return Vec::new() };
        members
            .into_iter()
            .filter(|member| !taken.contains(member))
            .filter(|member| {
                self.checker.program.type_info(member).is_some_and(|info| {
                    !info.def.cases.is_empty()
                        && info.def.cases.iter().all(|case| {
                            cases_taken.iter().any(|(owner, name)| owner == member && *name == case.name)
                        })
                })
            })
            .collect()
    }

    /// Puts what's been said of a one-line `except`'s case since `from` where the case is written.
    /// The arm made for it starts at its `:`, after the case, so what's said of an arm would be
    /// shown under what it gives, and a fix would change that.
    fn said_of_case(&mut self, from: usize, arm: Span, case: Span) {
        for said in self.checker.diagnostics.iter_mut().skip(from).filter(|said| said.span == arm) {
            said.span = case;
            // The fix goes where `case ` would end. Without one, it's worked out from the text.
            said.fixes.clear();
        }
    }

    /// Notes a `case` that names a case of the enum or error being matched without its dot, each
    /// alternative of an or-pattern on its own: `case Open(r) | Shut(r):` is two. On a result, a
    /// name with no dot means a case of the error and a dot means one of the value, so a dot
    /// wouldn't mean the same there, and nothing's noted.
    fn note_undotted_case(&mut self, pattern: &Pattern, subject: &Type, span: Span) {
        // An alternative's place in the text isn't in the tree, so its fix is worked out from
        // the text afterwards, by `add_pattern_fixes`; a whole pattern starts after `case `.
        let alone = !matches!(pattern, Pattern::Or(_));
        for alternative in alternatives(pattern) {
            self.note_undotted_alternative(alternative, subject, span, alone);
        }
    }

    fn note_undotted_alternative(&mut self, pattern: &Pattern, subject: &Type, span: Span, alone: bool) {
        let Pattern::Variant { name, dotted: false, .. } = pattern else { return };
        let (Type::Named(owner) | Type::Generic(owner, _)) = self.checker.settled(subject) else { return };
        // `case Kind.One:` where the type is known is written `case .One:`.
        if let Some((written, case)) = name.rsplit_once('.') {
            let shown = fennec_syntax::rename::shown_type_name(&owner);
            if written != shown && written != owner {
                return;
            }
            if self.checker.lets_off(span) {
                return;
            }
            let start = span.start + 5;
            let prefix = u32::try_from(written.len()).unwrap_or(0) + 1;
            let message = format!("the type here is known, so write this case as `.{case}`");
            let said = Diagnostic::new(message, span)
                .with_help("`fennec fix` makes this change")
                .with_kind(fennec_syntax::Kind::Undotted { case: case.to_string() });
            self.error(if alone { said.with_fix(Span { start, end: start + prefix }, ".") } else { said });
            return;
        }
        let info = self.checker.program.type_info(&owner);
        if info.is_some_and(|info| info.def.cases.iter().any(|case| case.name == *name)) {
            if self.checker.lets_off(span) {
                return;
            }
            // The pattern starts after `case` and its one space, as `fennec fmt` writes it.
            let start = span.start + 5;
            let message = format!("the type here is known, so write this case as `.{name}`");
            let said = Diagnostic::new(message, span)
                .with_help("`fennec fix` makes this change")
                .with_kind(fennec_syntax::Kind::Undotted { case: name.clone() });
            self.error(if alone { said.with_fix(Span { start, end: start }, ".") } else { said });
        }
    }

    /// `assert load(text) fails Oops(line=3)`: what's asserted can fail, and the pattern is a case
    /// of what it fails with, its names seen only in it.
    pub(crate) fn assert_fails(&mut self, value: &Expr, pattern: &Pattern, span: Span) {
        let ty = self.expr(value);
        let error = match self.checker.settled(&ty) {
            Type::Result(_, error) => *error,
            Type::Unknown => Type::Unknown,
            other => {
                let message = "this can't fail, so `assert ... fails` has nothing to check";
                self.error(
                    Diagnostic::new(message, value.span)
                        .with_help(format!("it gives {}: compare it with `==` instead", a(&other))),
                );
                Type::Unknown
            }
        };
        self.push(false);
        self.bind_pattern(pattern, &error, span);
        self.pop();
        if pattern.holds_ref() {
            self.error(
                Diagnostic::new("`ref` has nothing to change in `assert ... fails`", span)
                    .with_help("name the field, as `Oops(line)`, or leave it out"),
            );
        }
    }

    fn bind_pattern(&mut self, pattern: &Pattern, subject: &Type, span: Span) {
        let subject = &self.checker.settled(subject);
        let (value, error) = match subject {
            Type::Result(value, error) => (value.as_ref().clone(), error.as_ref().clone()),
            other => (other.clone(), Type::Unknown),
        };
        match pattern {
            Pattern::Wildcard => {}
            Pattern::Literal(literal) => {
                // `case 0.5:` over an `f32` is an `f32`, as `small == 0.5` is.
                let ty = if crate::expect::sizes_literals(&value) && crate::expect::number_literal(literal) {
                    self.expr_as(literal, &value)
                } else {
                    self.expr(literal)
                };
                if !self.checker.fits(&value, &ty) && !self.checker.fits(&ty, &value) {
                    let message =
                        format!("this case can't match: the value is {}, and this is {}", a(&value), a(&ty));
                    let help = format!("write {} here instead, or `case _:` for anything else", a(&value));
                    self.error(Diagnostic::new(message, literal.span).with_help(help));
                }
            }
            Pattern::Bind(name) => self.declare(name, value, false, span),
            // A name for the field itself, which the case's body may change: the `match` is over
            // a place it changes, checked where the `match` is. Once the case is written in, it's
            // a name the body may change, whose value the case is put back with.
            Pattern::RefBind(name) | Pattern::MutBind(name) => self.declare(name, value, true, span),
            Pattern::Or(alternatives) => self.bind_alternatives(alternatives, subject, span),
            Pattern::Tuple(patterns) => {
                let items = match value {
                    Type::Tuple(items) if items.len() == patterns.len() => items,
                    Type::Unknown => vec![Type::Unknown; patterns.len()],
                    other => {
                        let (message, help) = match other {
                            Type::List(_) => (
                                format!("this pattern is a tuple, but the value is {}", a(&other)),
                                "write a list's items in square brackets, as `case [first, second]:`"
                                    .to_owned(),
                            ),
                            Type::Tuple(items) => (
                                format!(
                                    "this pattern has {} parts, but the value has {}, so it can't match",
                                    patterns.len(),
                                    items.len()
                                ),
                                format!(
                                    "write {} parts, one for each, or `_` for those it doesn't need",
                                    items.len()
                                ),
                            ),
                            other => (
                                format!("this pattern is a tuple, but the value is {}", a(&other)),
                                "match it with one name, as `case value:`, or a value, as `case 3:`"
                                    .to_owned(),
                            ),
                        };
                        self.error(Diagnostic::new(message, span).with_help(help));
                        vec![Type::Unknown; patterns.len()]
                    }
                };
                for (pattern, item) in patterns.iter().zip(&items) {
                    self.bind_pattern(pattern, item, span);
                }
            }
            Pattern::List { items, rest } => self.bind_items((items, *rest), &value, span),
            Pattern::Variant { name, dotted: false, args, .. } if name == "Ok" || name == "Err" => {
                if !matches!(subject, Type::Result(..) | Type::Unknown) {
                    let message = format!("this is {}, not a result, so it has no `{name}` case", a(subject));
                    self.error(Diagnostic::new(message, span));
                }
                let inner = if name == "Ok" { value } else { error };
                for arg in args {
                    self.bind_pattern(arg, &inner, span);
                }
            }
            Pattern::Variant { name, dotted, .. } => {
                let failure =
                    matches!(subject, Type::Result(..)) && !dotted && self.failure_side(name, &error);
                self.bind_variant(pattern, if failure { &error } else { &value }, span);
            }
        }
    }

    /// `["go", way]` or `[first, *more]`: each part bound to an item of the list, and the one with the
    /// `*`, at `rest`, to a list of those the others leave. Over a `str | list[str]`, the list in it.
    fn bind_items(&mut self, (items, rest): (&[Pattern], Option<usize>), value: &Type, span: Span) {
        let list = listed(value).cloned();
        let item = match &list {
            Some(Type::List(item)) => item.as_ref().clone(),
            _ => Type::Unknown,
        };
        if list.is_none() && value.is_known() {
            let message = format!("this pattern is a list's items, but the value is {}", a(value));
            let several = |members: &[Type]| members.iter().any(|member| matches!(member, Type::List(_)));
            let help = match value.without_none() {
                Type::Tuple(_) => "write a tuple's items in round brackets, as `case (first, second):`",
                Type::Array(..) => "read an array's items by their places, as `cells[0]`",
                Type::Named(name) if name == "Args" => {
                    "make a list of the arguments first, as `match list(args):`"
                }
                Type::Union(members) if several(&members) => {
                    "it can be more than one kind of list, which a `case` can't tell apart"
                }
                _ => "match it with one name, as `case value:`, or a value, as `case 3:`",
            };
            self.error(Diagnostic::new(message, span).with_help(help));
        }
        for (at, pattern) in items.iter().enumerate() {
            let held = if rest == Some(at) { list.as_ref().unwrap_or(&Type::Unknown) } else { &item };
            self.bind_pattern(pattern, held, span);
        }
    }

    /// `.Circle(r)`, `IoError(reason=why)` or `Point(x, _)`: each part bound to its field, found by
    /// position or by the name it's given.
    fn bind_variant(&mut self, pattern: &Pattern, target: &Type, span: Span) {
        let Pattern::Variant { name, dotted, args, fields: given } = pattern else { return };
        let dotted = *dotted;
        let said = self.checker.diagnostics.len();
        let owner = self.variant_owner(name, dotted, target, span);
        if !dotted {
            self.another_types_pattern(name, target, span);
        }
        if self.checker.diagnostics.len() == said {
            self.case_that_cant_match(name, dotted, target, span);
        }
        let fields = owner.as_ref().map(|(owner, case)| self.field_names(owner, case.as_deref()));
        // A generic type's fields are of the types its parameters are in what's matched, as
        // `value` in `.Picked(value)` is an `int` over a `Choice[int]`.
        let matched = match self.checker.settled(target).without_none() {
            Type::Union(members) => member_called(&members, name).cloned().unwrap_or(Type::Unknown),
            other => other,
        };
        let mut params = self.checker.program.type_args(&matched);
        // What isn't of the type the pattern names has nothing to say its parameters are.
        if params.is_empty()
            && let Some((owner, _)) = &owner
        {
            let unknown = self.checker.program.type_params(owner).into_iter();
            params = unknown.map(|param| (param, Type::Unknown)).collect();
        }
        let types = owner.as_ref().map(|(owner, case)| {
            self.case_fields(owner, case.as_deref())
                .iter()
                .map(|ty| ty.substitute(&params))
                .collect::<Vec<_>>()
        });
        if let Some((owner, _)) = &owner
            && given.is_empty()
            && !args.is_empty()
        {
            self.positional_elsewhere(owner, name, fields.as_deref().unwrap_or_default(), span);
        }
        if let Some(fields) = &fields
            && given.is_empty()
            && args.len() > fields.len()
        {
            let message =
                format!("this pattern has {} parts, but the value has {} fields", args.len(), fields.len());
            let named: Vec<String> = fields.iter().map(|field| format!("{field}=_")).collect();
            let help = format!("write one part for each field, by name, as `{name}({})`", named.join(", "));
            self.error(Diagnostic::new(message, span).with_help(help));
        }
        // Where each part goes among the fields: by position, or by the name it's given.
        let places: Vec<Option<usize>> = if given.is_empty() {
            (0..args.len()).map(Some).collect()
        } else {
            given.iter().map(|field| self.named_place(name, field, fields.as_deref(), span)).collect()
        };
        if !given.is_empty()
            && let Some(fields) = &fields
        {
            self.checker.named_patterns.insert((span.start, span.end, name.to_owned()), fields.clone());
        }
        let types = types.unwrap_or_default();
        // A struct's or error's `_` fields can't be read from outside it, here either.
        let private = self.checker.program.type_info(name).is_some_and(|_| !dotted);
        for (arg, place) in args.iter().zip(places) {
            if private
                && let Some(field) = place.and_then(|at| fields.as_ref().and_then(|fields| fields.get(at)))
                && !matches!(arg, Pattern::Wildcard)
            {
                self.private_member(name, &field.clone(), span);
            }
            let field = place.and_then(|at| types.get(at)).cloned().unwrap_or(Type::Unknown);
            self.bind_pattern(arg, &field, span);
        }
    }

    /// Reports an enum's case written over a value that can never be it, as `.Late(by)` over an `int`,
    /// or that can be another type too, as over a `Kind | int`.
    fn case_that_cant_match(&mut self, name: &str, dotted: bool, target: &Type, span: Span) {
        let value = self.checker.settled(target).without_none();
        let case = name.rsplit_once('.').map_or(name, |(_, case)| case);
        let (message, help) = match &value {
            // A mistake said already, or what's worked out where it's known. An error's own cases
            // are looked up by the name of each it can be, and a type's by `variant_owner`.
            Type::Unknown | Type::Var(_) | Type::Param(_) | Type::Errors(_) | Type::Result(..) => return,
            Type::Named(held) | Type::Generic(held, _)
                if self.checker.program.type_info(held).is_none_or(|info| !info.def.cases.is_empty()) =>
            {
                return;
            }
            Type::Union(members) => {
                let having = members.iter().find(|member| {
                    let info = member.type_name().and_then(|held| self.checker.program.type_info(held));
                    info.is_some_and(|info| info.def.cases.iter().any(|known| known.name == case))
                });
                match having {
                    Some(member) => (
                        format!(
                            "`.{case}` is a case of {}, and the value here can be another type too",
                            a(member)
                        ),
                        format!("check which it is first, as `if value is {member}:`, and `match` it there"),
                    ),
                    None if dotted => (
                        format!(
                            "this case can't match: the value is {}, which is never `.{case}`",
                            a(&value)
                        ),
                        "write one of its types here instead, or `case _:` for anything else".to_owned(),
                    ),
                    None => return,
                }
            }
            _ if dotted => (
                format!("this case can't match: {} has no cases, so it's never `.{case}`", a(&value)),
                format!("write {} here instead, or `case _:` for anything else", a(&value)),
            ),
            _ => return,
        };
        self.error(Diagnostic::new(message, span).with_help(help));
    }

    /// Reports a pattern that names a type the value never is, as `case Circle(_)` over a `Square`,
    /// or `except NotFound():` on a call that fails with a `ParseError`.
    fn another_types_pattern(&mut self, name: &str, target: &Type, span: Span) {
        let target = self.checker.settled(target).without_none();
        let owners = match &target {
            Type::Named(owner) | Type::Generic(owner, _) => vec![owner.clone()],
            Type::Errors(owners) => owners.clone(),
            Type::Union(members) => {
                members.iter().filter_map(|member| member.type_name().map(str::to_owned)).collect()
            }
            Type::Unknown | Type::Param(_) => return,
            _ => Vec::new(),
        };
        let (written, case) = name.rsplit_once('.').unwrap_or((name, name));
        let fits = owners.iter().any(|owner| {
            let Some(info) = self.checker.program.type_info(owner) else { return true };
            owner == name || owner == written || info.def.cases.iter().any(|known| known.name == case)
        });
        if fits {
            return;
        }
        let message = format!("this case can't match: the value is {}, never `{name}`", a(&target));
        let help = match owners
            .iter()
            .find(|owner| self.checker.program.type_info(owner).is_some_and(|info| info.def.cases.is_empty()))
        {
            Some(owner) => format!("write one it can be, as `{owner}()`, or take the case out"),
            None => "take the case out, or write one the value can be".to_owned(),
        };
        self.error(Diagnostic::new(message, span).with_help(help));
    }

    /// Where the field a pattern names is among its type's fields, reporting a name it doesn't have.
    fn named_place(
        &mut self,
        variant: &str,
        field: &str,
        names: Option<&[String]>,
        span: Span,
    ) -> Option<usize> {
        let names = names?;
        let place = names.iter().position(|name| name == field);
        if place.is_none() {
            let has = if names.is_empty() {
                "has no fields".to_owned()
            } else {
                let listed: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
                format!("has {}", listed.join(", "))
            };
            let help = match crate::messages::spelled_most_like(field, names.iter().map(String::as_str)) {
                Some(similar) => format!("did you mean `{similar}=`?"),
                None => match names.first() {
                    Some(first) => format!("match one of its fields, as `{first}=_`"),
                    None => format!("match it with no fields, as `{variant}()`"),
                },
            };
            self.error(
                Diagnostic::new(format!("`{variant}` has no field `{field}`: it {has}"), span)
                    .with_help(help),
            );
        }
        place
    }

    /// A pattern matching another kit's type by position. A kit can add a field with a default
    /// to a type it exports without breaking anyone who builds or matches it, so outside the
    /// kit a pattern names the fields it reads, and `fennec fix` adds the names.
    fn positional_elsewhere(&mut self, owner: &str, variant: &str, names: &[String], span: Span) {
        let elsewhere = self.checker.program.type_info(owner).is_some_and(|info| info.prelude);
        if !elsewhere || span.in_prelude() {
            return;
        }
        let message = format!("`{variant}` {POSITIONAL}");
        let help = crate::named::help(variant, names);
        let kind = fennec_syntax::Kind::Positional {
            // As the message says it, a name from another kit dotted.
            variant: variant.replace(fennec_syntax::KIT_MARK, "."),
            fields: names.to_vec(),
        };
        self.error(Diagnostic::new(message, span).with_help(help).with_kind(kind));
    }

    /// `a | b`: each alternative has to bind the same names, with the same types.
    fn bind_alternatives(&mut self, alternatives: &[Pattern], subject: &Type, span: Span) {
        let mut bound: Vec<Vec<(String, Type)>> = Vec::new();
        for alternative in alternatives {
            self.push(false);
            self.bind_pattern(alternative, subject, span);
            let mut names = self.bound_here();
            names.sort_by(|a, b| a.0.cmp(&b.0));
            bound.push(names);
            self.pop();
        }
        let Some((first, rest)) = bound.split_first() else { return };
        // After a mistake in what they bind, each name is still bound, as unknown, so a use of it
        // says nothing more and never reads a name from outside the `case`.
        let every: Vec<String> = bound.iter().flatten().map(|(name, _)| name.clone()).collect();
        for other in rest {
            let only_some = first
                .iter()
                .map(|(name, _)| name)
                .filter(|name| !other.iter().any(|(bound, _)| bound == *name))
                .chain(
                    other
                        .iter()
                        .map(|(name, _)| name)
                        .filter(|name| !first.iter().any(|(bound, _)| bound == *name)),
                )
                .next();
            if let Some(name) = only_some {
                let message = format!("`{name}` is bound by only some of the alternatives of this `case`");
                self.error(Diagnostic::new(message, span).with_help(format!(
                    "bind `{name}` in every alternative, or write `_` in its place in all of them"
                )));
                self.declare_unknown(&every, span);
                return;
            }
            for ((name, ty), (_, other_ty)) in first.iter().zip(other) {
                if !self.checker.fits(ty, other_ty) || !self.checker.fits(other_ty, ty) {
                    let message =
                        format!("`{name}` is {} in one alternative and {} in another", a(ty), a(other_ty));
                    let help = "write the alternatives as cases of their own, each with its own body, as `case .Square(side):`";
                    self.error(Diagnostic::new(message, span).with_help(help));
                    self.declare_unknown(&every, span);
                    return;
                }
            }
        }
        for (name, ty) in first.clone() {
            self.declare(&name, ty, false, span);
        }
    }

    /// Each of `names` bound once, as a type a mistake already said has left unknown.
    fn declare_unknown(&mut self, names: &[String], span: Span) {
        let mut done: Vec<&String> = Vec::new();
        for name in names {
            if !done.contains(&name) {
                self.declare(name, Type::Unknown, false, span);
                done.push(name);
            }
        }
    }

    /// A `case`'s guard: a bool that can't change anything, so it never passes `mut`. What
    /// it shows isn't None stays shown in the case's body.
    fn guard(&mut self, guard: &Expr) {
        self.condition(guard, "if");
        if let Some(span) = mut_arg(guard) {
            self.error(
                Diagnostic::new("a guard can't change anything, so it can't pass `ref`", span)
                    .with_help("take `ref` off the guard's call, and make the change in the case's body"),
            );
        }
        self.track(guard);
        self.narrow(&crate::stmt::not_none(guard, true));
        self.narrow_members(&crate::stmt::members(guard, true));
    }

    /// The field types of what a `case` names: a case of the enum being matched, an error or
    /// struct type, or a case of whichever enum has it.
    /// The type, and its case if it has cases, that a pattern like `.Circle(...)` or `IoError(...)`
    /// matches.
    fn variant_owner(
        &mut self,
        name: &str,
        dotted: bool,
        subject: &Type,
        span: Span,
    ) -> Option<(String, Option<String>)> {
        // `case Err(SqlError.Failed(reason))`: the type and its case, written out.
        if let Some((written, case)) = name.rsplit_once('.')
            && self
                .checker
                .program
                .type_info(written)
                .is_some_and(|info| info.def.cases.iter().any(|known| known.name == case))
        {
            return Some((written.to_owned(), Some(case.to_owned())));
        }
        // Over a `Shape?`, a case is one of a `Shape`'s.
        let subject = &subject.without_none();
        // `case Err(.Bad(text))` on a result that fails with `ParseError | RangeError`.
        if let Type::Errors(owners) = subject {
            let having: Vec<String> = owners
                .iter()
                .filter(|owner| {
                    self.checker
                        .program
                        .type_info(owner)
                        .is_some_and(|info| info.def.cases.iter().any(|case| case.name == name))
                })
                .cloned()
                .collect();
            if let [owner] = having.as_slice() {
                return Some((owner.clone(), Some(name.to_owned())));
            }
            // `.NotFound` where `IoError` and `NetError` both have one: it could be either.
            if dotted && having.len() > 1 {
                self.error(crate::messages::shared_case(&having, name, span));
                return None;
            }
            if dotted {
                let message = format!("none of `{}` has a case called `{name}`", owners.join(" | "));
                let help = self.cases_help(owners, name);
                self.error(Diagnostic::new(message, span).with_help(help));
                return None;
            }
        }
        // A generic enum's case, as `.Picked(value)` over a `Choice[int]`, is its enum's.
        if let Type::Named(owner) | Type::Generic(owner, _) = subject
            && self.checker.program.type_info(owner).is_some_and(|info| !info.def.cases.is_empty())
        {
            let has_case = self
                .checker
                .program
                .type_info(owner)
                .is_some_and(|info| info.def.cases.iter().any(|case| case.name == name));
            if has_case {
                return Some((owner.clone(), Some(name.to_owned())));
            }
            if dotted {
                let help = self.cases_help(std::slice::from_ref(owner), name);
                self.error(
                    Diagnostic::new(format!("`{owner}` has no case called `{name}`"), span).with_help(help),
                );
                return None;
            }
        }
        let kind = self.checker.program.type_info(name).map(|info| info.kind);
        if !dotted && matches!(kind, Some(TypeKind::Struct | TypeKind::Error)) {
            return Some((name.to_owned(), None));
        }
        match self.checker.program.enums_meant_by_case(name, span).as_slice() {
            [owner] if dotted && *subject == Type::Unknown => Some((owner.clone(), Some(name.to_owned()))),
            _ => None,
        }
    }

    /// The names of a type's fields, or of one of its cases', in order.
    /// The fields of one of an enum's cases, by name, when `owner` is an enum with such a case.
    fn enum_case_fields(&self, owner: &str, case: &str) -> Option<Vec<String>> {
        let info = self.checker.program.type_info(owner)?;
        let found = info.def.cases.iter().find(|known| known.name == case)?;
        Some(found.fields.iter().map(|field| field.name.clone()).collect())
    }

    fn field_names(&self, owner: &str, case: Option<&str>) -> Vec<String> {
        self.checker
            .program
            .type_info(owner)
            .map(|info| match case {
                Some(case) => info
                    .def
                    .cases
                    .iter()
                    .find(|c| c.name == case)
                    .map(|c| c.fields.iter().map(|field| field.name.clone()).collect())
                    .unwrap_or_default(),
                None => info.def.fields.iter().map(|field| field.name.clone()).collect(),
            })
            .unwrap_or_default()
    }

    fn case_fields(&mut self, owner: &str, case: Option<&str>) -> Vec<Type> {
        let names = self.field_names(owner, case);
        names.iter().map(|field| self.checker.field_type(owner, case, field)).collect()
    }

    /// A `match` over a union has to handle each type in it, as `case Circle(...)` does, or have
    /// `case _`.
    fn check_members(&mut self, members: &[Type], arms: &[MatchArm], span: Span) {
        let unguarded: Vec<&Pattern> = arms
            .iter()
            .filter(|arm| arm.guard.is_none())
            .flat_map(|arm| alternatives(&arm.pattern))
            .collect();
        if unguarded.iter().any(|pattern| matches!(pattern, Pattern::Wildcard | Pattern::Bind(_))) {
            return;
        }
        let covered: Vec<&str> = unguarded
            .iter()
            .filter_map(|pattern| match pattern {
                Pattern::Variant { name, args, dotted: false, .. } if args.iter().all(always_matches) => {
                    Some(name.as_str())
                }
                _ => None,
            })
            .collect();
        let missing: Vec<String> = members
            .iter()
            .filter(|member| !covered.iter().any(|name| member_called(members, name) == Some(*member)))
            .filter(|member| !matches!(member, Type::List(_)) || !self.covers(member, &unguarded))
            .map(ToString::to_string)
            .collect();
        if missing.is_empty() {
            return;
        }
        let named: Vec<String> = missing.iter().map(|member| format!("`{member}`")).collect();
        self.error(
            Diagnostic::new(format!("this `match` doesn't handle {}", named.join(" or ")), span)
                .with_help("add a case for each type in the union, or `case _:` for everything else"),
        );
    }

    /// Whether a `match` takes every value of what it's over: it has a case that always matches,
    /// or it's over what [`Self::check_cases`] holds to a case for each, refused when one's
    /// missing, or over a `bool` with a case for each.
    fn takes_every_case(&mut self, subject: &Type, arms: &[MatchArm]) -> bool {
        let unguarded: Vec<&Pattern> = arms
            .iter()
            .filter(|arm| arm.guard.is_none())
            .flat_map(|arm| alternatives(&arm.pattern))
            .collect();
        if unguarded.iter().any(|pattern| always_matches(pattern)) {
            return true;
        }
        let held = |wanted: bool| {
            unguarded.iter().any(
                |pattern| matches!(pattern, Pattern::Literal(Expr { kind: ExprKind::Bool(value), .. }) if *value == wanted),
            )
        };
        match self.checker.settled(subject) {
            Type::Result(..) | Type::Union(_) | Type::Errors(_) => true,
            Type::Named(owner) | Type::Generic(owner, _) => {
                self.checker.program.type_info(&owner).is_some_and(|info| !info.def.cases.is_empty())
            }
            Type::Bool => held(true) && held(false),
            list @ Type::List(_) => self.covers(&list, &unguarded),
            _ => false,
        }
    }

    /// A `match` over an enum has to handle every case, or have `case _`.
    fn check_cases(&mut self, subject: &Type, arms: &[MatchArm], span: Span) {
        let subject = &self.checker.settled(subject);
        if let Type::Result(value, error) = subject {
            return self.check_result_cases(value, error, arms, span);
        }
        if let Type::Union(members) = subject {
            return self.check_members(members, arms, span);
        }
        // What `except why:` names when a call can fail several ways: each has a case, or `_`.
        if let Type::Errors(members) = subject {
            let unguarded: Vec<&Pattern> = arms
                .iter()
                .filter(|arm| arm.guard.is_none())
                .flat_map(|arm| alternatives(&arm.pattern))
                .collect();
            let missing: Vec<String> = members
                .iter()
                .filter(|member| !self.covers(&Type::named(member.as_str()), &unguarded))
                .map(|member| format!("`{}`", fennec_syntax::rename::shown_type_name(member)))
                .collect();
            if !missing.is_empty() {
                let help = "add a case for each error it can fail with, or `case _:` for everything else";
                if let Some(problem) = self.unhandled(&missing.join(" or "), span, help) {
                    self.error(problem);
                }
            }
            return;
        }
        // A generic enum, as `Choice[int]`, has its enum's cases.
        let (Type::Named(owner) | Type::Generic(owner, _)) = subject else {
            return self.check_whole(subject, arms, span);
        };
        let Some(info) = self.checker.program.type_info(owner).filter(|info| !info.def.cases.is_empty())
        else {
            return self.check_whole(subject, arms, span);
        };
        // A guarded case might not be taken, so it covers nothing.
        let unguarded: Vec<&Pattern> = arms
            .iter()
            .filter(|arm| arm.guard.is_none())
            .flat_map(|arm| alternatives(&arm.pattern))
            .collect();
        if unguarded.iter().any(|pattern| matches!(pattern, Pattern::Wildcard | Pattern::Bind(_))) {
            return;
        }
        let covered: Vec<&str> = unguarded
            .iter()
            .filter_map(|pattern| match pattern {
                // `case Light.Red:` handles `Red`: it's refused for how it's written, by
                // `note_undotted_case`, and that's its one mistake.
                Pattern::Variant { name, args, .. } if args.iter().all(always_matches) => {
                    Some(name.rsplit_once('.').map_or(name.as_str(), |(_, case)| case))
                }
                _ => None,
            })
            .collect();
        let missing: Vec<&str> = info
            .def
            .cases
            .iter()
            .map(|case| case.name.as_str())
            .filter(|case| !covered.contains(case))
            .collect();
        if missing.is_empty() {
            return;
        }
        let named: Vec<String> = missing.iter().map(|case| format!("`{owner}.{case}`")).collect();
        let cases: Vec<String> = missing.iter().map(|case| format!("`case .{case}:`")).collect();
        let help = format!("add {}, or `case _:` for everything else", cases.join(" and "));
        if let Some(problem) = self.unhandled(&named.join(" or "), span, &help) {
            self.error(problem);
        }
    }

    /// A `match` over what has no cases to list, as a bool, a number, text, a tuple, an optional or
    /// a struct, takes every value: a bool has a case for `True` and one for `False`, and anything
    /// else a case that matches whatever it's given, as `case _:` or `case other:` does. One that
    /// doesn't would stop the program at a value no case takes (fennec#2831).
    fn check_whole(&mut self, subject: &Type, arms: &[MatchArm], span: Span) {
        if !subject.is_known() || self.takes_every_case(subject, arms) {
            return;
        }
        // A struct's or an error's case whose fields all match anything takes every value of it,
        // and so does one naming a type parameter, as `except E():` does.
        let is_struct = matches!(subject, Type::Named(_) | Type::Generic(..) | Type::Param(_));
        let whole_struct =
            arms.iter().filter(|arm| arm.guard.is_none()).flat_map(|arm| alternatives(&arm.pattern)).any(
                |pattern| matches!(pattern, Pattern::Variant { args, .. } if args.iter().all(always_matches)),
            );
        if is_struct && whole_struct {
            return;
        }
        let guarded = if arms.iter().any(|arm| arm.guard.is_some()) {
            ": a case with `if` might not be taken"
        } else {
            ""
        };
        let (missing, help) = if *subject == Type::Bool {
            let has = |wanted: bool| {
                arms.iter().filter(|arm| arm.guard.is_none()).flat_map(|arm| alternatives(&arm.pattern)).any(
                    |pattern| matches!(pattern, Pattern::Literal(Expr { kind: ExprKind::Bool(value), .. }) if *value == wanted),
                )
            };
            let left: &[&str] = match (has(true), has(false)) {
                (true, _) => &["False"],
                (_, true) => &["True"],
                _ => &["True", "False"],
            };
            let named: Vec<String> = left.iter().map(|value| format!("`{value}`")).collect();
            let cases: Vec<String> = left.iter().map(|value| format!("`case {value}:`")).collect();
            (
                named.join(" or "),
                format!("add {}, or `case _:` for everything else{guarded}", cases.join(" and ")),
            )
        } else {
            (format!("every {subject}"), format!("add `case _:` for the values the cases leave out{guarded}"))
        };
        if let Some(problem) = self.unhandled(&missing, span, &help) {
            self.error(problem);
        }
    }

    /// That a `match` leaves `missing` out, or the `except` whose cases it's written in as: then
    /// the cases go under `except why:`, and a `case _:` there uses `why`.
    fn unhandled(&self, missing: &str, span: Span, help: &str) -> Option<Diagnostic> {
        if self.is_refused_except(span) {
            return None;
        }
        if self.is_except_subject(span) {
            return Some(Diagnostic::new(format!("this `except` doesn't handle {missing}"), span).with_help(
                "handle every case it can fail with: write `except why:` with a `case` arm for each, or a `case _:` that uses `why`",
            ));
        }
        Some(Diagnostic::new(format!("this `match` doesn't handle {missing}"), span).with_help(help))
    }
}

impl FnCx<'_> {
    /// A `match` over what a call that can fail gives back has to handle its value and its
    /// failure, or have `case _`: one with only `case Ok(data):` would stop the program at a
    /// failure.
    fn check_result_cases(&mut self, value: &Type, error: &Type, arms: &[MatchArm], span: Span) {
        let unguarded: Vec<&Pattern> = arms
            .iter()
            .filter(|arm| arm.guard.is_none())
            .flat_map(|arm| alternatives(&arm.pattern))
            .collect();
        // Only `_` matches either side: a name, like `case found:`, is bound to the value.
        if unguarded.iter().any(|pattern| matches!(pattern, Pattern::Wildcard)) {
            return;
        }
        // `Ok(x)` and `.Case(...)` are the value's cases, and `Err(e)`, `IoError(...)` and a case
        // of what it fails with, `NotFound(path)`, the failure's, as `bind_pattern` reads them.
        let mut values = Vec::new();
        let mut failures = Vec::new();
        for pattern in unguarded {
            match pattern {
                Pattern::Variant { name, dotted: false, args, .. } if name == "Ok" || name == "Err" => {
                    let side = if name == "Ok" { &mut values } else { &mut failures };
                    match args.as_slice() {
                        [] => side.push(&Pattern::Wildcard),
                        [one] => side.extend(alternatives(one)),
                        _ => {}
                    }
                }
                Pattern::Variant { name, dotted: false, .. } if self.failure_side(name, error) => {
                    failures.push(pattern);
                }
                _ => values.push(pattern),
            }
        }
        if !self.covers(value, &values) {
            self.error(
                Diagnostic::new("this `match` doesn't handle the value it gives when it works", span)
                    .with_help("add `case Ok(value):`, or `case _:` for everything else"),
            );
        }
        if !self.covers(error, &failures) {
            self.error(
                Diagnostic::new("this `match` doesn't handle the failure", span).with_help(
                    "add `case Err(error):`, a case for each error it can fail with, or `case _:` for everything else",
                ),
            );
        }
    }

    /// Whether an undotted name in a `case` over a result is the failure's: an error type, or a case
    /// of one it fails with. Lowering reads it the same way.
    fn failure_side(&self, name: &str, error: &Type) -> bool {
        let failing = match error {
            Type::Named(one) => vec![one.as_str()],
            Type::Errors(names) => names.iter().map(String::as_str).collect(),
            _ => Vec::new(),
        };
        self.checker.is_error_type(&Type::named(name))
            || failing.into_iter().any(|owner| {
                self.checker
                    .program
                    .type_info(owner)
                    .is_some_and(|info| info.def.cases.iter().any(|case| case.name == name))
            })
    }

    /// Whether a type is a struct, a generic one's copies included.
    fn is_struct(&self, ty: &Type) -> bool {
        let info = ty.type_name().and_then(|name| self.checker.program.type_info(name));
        info.is_some_and(|info| info.kind == TypeKind::Struct)
    }

    /// Whether `patterns` match every value of type `ty`: one that matches anything, every case
    /// of an enum, every type of a union, or the one type of a struct or error.
    fn covers(&self, ty: &Type, patterns: &[&Pattern]) -> bool {
        if patterns.iter().any(|pattern| always_matches(pattern)) {
            return true;
        }
        let whole: Vec<&str> = patterns
            .iter()
            .filter_map(|pattern| match pattern {
                Pattern::Variant { name, args, .. } if args.iter().all(always_matches) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        match ty {
            Type::Unknown => true,
            Type::Errors(names) => names.iter().all(|name| {
                whole.contains(&name.as_str()) || self.covers(&Type::Named(name.clone()), patterns)
            }),
            Type::Union(members) => members.iter().all(|member| {
                whole.iter().any(|name| member_called(members, name) == Some(member))
                    || (!self.is_struct(member) && self.covers(member, patterns))
            }),
            Type::Named(owner) | Type::Generic(owner, _) => match self.checker.program.type_info(owner) {
                // A case is named on its own, `.Stuck`, or with its type, `Shut.Stuck`.
                Some(info) if !info.def.cases.is_empty() => info.def.cases.iter().all(|case| {
                    whole.iter().any(|written| {
                        let (owner_written, case_written) = written.rsplit_once('.').unwrap_or(("", written));
                        case_written == case.name
                            && (owner_written.is_empty()
                                || owner_written == owner.as_str()
                                || owner_written == fennec_syntax::rename::shown_type_name(owner))
                    })
                }),
                _ => whole.contains(&owner.as_str()),
            },
            Type::Bool => {
                let literal = |value: bool| {
                    patterns.iter().any(|pattern| {
                        matches!(pattern, Pattern::Literal(expr) if expr.kind == ExprKind::Bool(value))
                    })
                };
                literal(true) && literal(false)
            }
            Type::List(item) => self.covers_lists(item, patterns),
            _ => false,
        }
    }

    /// Whether `patterns` match every list of `item`s: one of each length, as `[]` and
    /// `[first, *rest]` do between them.
    fn covers_lists(&self, item: &Type, patterns: &[&Pattern]) -> bool {
        let lists: Vec<(&[Pattern], Option<usize>)> = patterns
            .iter()
            .flat_map(|pattern| alternatives(pattern))
            .filter_map(|pattern| match pattern {
                Pattern::List { items, rest } => Some((items.as_slice(), *rest)),
                _ => None,
            })
            .collect();
        // Past the longest without a `*`, and once a `*` has something to take in every pattern
        // that has one, a longer list is matched as this one is.
        let fixed = lists.iter().filter(|(_, rest)| rest.is_none()).map(|(items, _)| items.len() + 1);
        let before = lists.iter().filter_map(|(_, rest)| *rest).max().unwrap_or(0);
        let after = lists.iter().filter_map(|(items, rest)| Some(items.len() - (*rest)? - 1)).max();
        let longest = fixed.max().unwrap_or(0).max(before + after.unwrap_or(0));
        (0..=longest).all(|length| {
            let rows: Vec<Vec<&Pattern>> =
                lists.iter().filter_map(|(items, rest)| of_length(items, *rest, length)).collect();
            // One pattern takes them all, or several do that differ in one item, as `[True]` and
            // `[False]` do.
            rows.iter().any(|row| row.iter().all(|part| always_matches(part)))
                || (0..length).any(|column| {
                    let differing: Vec<&Pattern> = rows
                        .iter()
                        .filter(|row| {
                            row.iter().enumerate().all(|(at, part)| at == column || always_matches(part))
                        })
                        .filter_map(|row| row.get(column).copied())
                        .flat_map(alternatives)
                        .collect();
                    !differing.is_empty() && self.covers(item, &differing)
                })
        })
    }
}

/// The pattern each item of a list of `length` is matched by, or nothing when the list has too many
/// or too few for them.
fn of_length(items: &[Pattern], rest: Option<usize>, length: usize) -> Option<Vec<&Pattern>> {
    let Some(rest) = rest else { return (items.len() == length).then(|| items.iter().collect()) };
    let taken = (length + 1).checked_sub(items.len())?;
    let (before, after) = (items.get(..rest)?, items.get(rest + 1..)?);
    Some(before.iter().chain(std::iter::repeat_n(&Pattern::Wildcard, taken)).chain(after).collect())
}

/// The list a pattern of a list's items matches in a value of type `ty`: the value itself, one that
/// may be `None`, or the one list of a union.
fn listed(ty: &Type) -> Option<&Type> {
    match ty {
        Type::List(_) => Some(ty),
        Type::Optional(inner) => listed(inner),
        Type::Union(members) => {
            let mut lists = members.iter().filter(|member| matches!(member, Type::List(_)));
            lists.next().filter(|_| lists.next().is_none())
        }
        _ => None,
    }
}

/// The member of a union that a `case` names: `Circle`, or `Box` for a `Box[int]`, a generic type
/// being named without its arguments. With a `Box[str]` in the union too, `Box` could be either, so
/// it's neither.
fn member_called<'m>(members: &'m [Type], name: &str) -> Option<&'m Type> {
    let mut called = members.iter().filter(|member| member.type_name() == Some(name));
    let one = called.next().filter(|_| called.next().is_none());
    one.or_else(|| members.iter().find(|member| member.to_string() == name))
}

/// Whether a pattern matches anything, so a case using it covers every value of that case.
fn always_matches(pattern: &Pattern) -> bool {
    match pattern {
        Pattern::Wildcard | Pattern::Bind(_) | Pattern::RefBind(_) | Pattern::MutBind(_) => true,
        Pattern::Tuple(patterns) => patterns.iter().all(always_matches),
        Pattern::Or(patterns) => patterns.iter().any(always_matches),
        Pattern::Literal(_) | Pattern::Variant { .. } | Pattern::List { .. } => false,
    }
}

/// What to do about a `ref` that names no field of its case: `otherwise`, or for an item of a list,
/// how to change one.
fn ref_help(pattern: &Pattern, otherwise: &'static str) -> &'static str {
    fn in_list(pattern: &Pattern) -> bool {
        match pattern {
            Pattern::List { items, .. } => items.iter().any(Pattern::holds_ref),
            Pattern::Variant { args: parts, .. } | Pattern::Tuple(parts) | Pattern::Or(parts) => {
                parts.iter().any(in_list)
            }
            _ => false,
        }
    }
    if in_list(pattern) { "change a list's item by its place, as `items[0] = value`" } else { otherwise }
}

/// The patterns a `case` tries: each alternative of `a | b`, or the one pattern.
fn alternatives(pattern: &Pattern) -> Vec<&Pattern> {
    match pattern {
        Pattern::Or(patterns) => patterns.iter().flat_map(alternatives).collect(),
        other => vec![other],
    }
}

/// Where an expression passes something with `mut`, if it does.
fn mut_arg(expr: &Expr) -> Option<Span> {
    if let ExprKind::Call { args, .. } = &expr.kind
        && let Some(arg) = args.iter().find(|arg| arg.is_mut)
    {
        return Some(arg.value.span);
    }
    crate::effects::children(expr).into_iter().find_map(mut_arg)
}

/// Whether an expression is a place that reads the same each time: a name, a field of one, or an
/// item at a position written as a name or a number, as the case is put back there where it ends.
/// The name a place is in: `ui` in `ui[widget_id].kind`.
fn place_root(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name),
        ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => place_root(object),
        _ => None,
    }
}

/// The names a pattern binds, a `ref` name's included.
pub(crate) fn pattern_names(pattern: &Pattern) -> Vec<String> {
    match pattern {
        Pattern::Bind(name) | Pattern::RefBind(name) | Pattern::MutBind(name) => vec![name.clone()],
        Pattern::Variant { args: parts, .. }
        | Pattern::Tuple(parts)
        | Pattern::List { items: parts, .. }
        | Pattern::Or(parts) => parts.iter().flat_map(pattern_names).collect(),
        Pattern::Wildcard | Pattern::Literal(_) => Vec::new(),
    }
}

fn plain_place(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name(_) => true,
        ExprKind::Attr { object, optional: false, .. } => plain_place(object),
        ExprKind::Index { object, index } => {
            plain_place(object) && matches!(index.kind, ExprKind::Name(_) | ExprKind::Int(_))
        }
        _ => false,
    }
}

/// Where the case of a one-line `except InvalidValue(): 8080` is written, from its `except`: its arm
/// is of a `match` over a failure whose name nobody can write, which covers the `except`.
fn one_line_case(subject: &Expr, arm: &MatchArm) -> Option<Span> {
    let ExprKind::Name(name) = &subject.kind else { return None };
    let hidden = name.contains(fennec_syntax::visit::HIDDEN) && subject.span.start < arm.span.start;
    hidden.then_some(Span { start: subject.span.start, end: arm.span.start })
}
