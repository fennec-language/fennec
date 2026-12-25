//! What a `match`'s cases leave out, however deep it's told apart: a case inside a case, as
//! `.Took(_, .Key)`, the parts of a tuple between them, and a value that may be `None`.
//!
//! A pattern that takes only part of a case, as `.Took(_, .Key)`, still counts: with one for each
//! other item, the two take every `.Took`. Each way a value of a type can be made is tried in turn,
//! keeping the cases that take it, and then the parts it's made of, until a case takes every one or
//! some way is left that none does.

use fennec_syntax::{Expr, ExprKind, Pattern, Span};

use crate::function::FnCx;
use crate::pattern::{alternatives, always_matches, member_called, of_length};
use crate::program::TypeKind;
use crate::types::Type;

/// How many ways of making a value are tried before the cases are taken to leave something out.
/// Cases that go through every pair of twenty others are well inside it.
const MOST_TRIED: u32 = 50_000;

/// One way a value can be made: how it's written in a `case`, and the types of what it holds.
struct Way {
    form: Form,
    holds: Vec<Type>,
}

enum Form {
    /// `True`, `False` or `None`.
    Plain(ExprKind),
    /// An enum's case, with its fields' names.
    Case {
        owner: String,
        name: String,
        fields: Vec<String>,
    },
    /// A struct or an error with no cases, with its fields' names.
    Struct {
        name: String,
        fields: Vec<String>,
    },
    Tuple,
    /// A list of so many items, or of at least that many: then the ones past them go at the place here.
    List {
        more_at: Option<usize>,
    },
    /// One type of a union, or one error of several, and whether its name alone says which it is: with
    /// a `Box[int]` and a `Box[str]` there, `Box` could be either.
    Member(Type, bool),
    /// What a value that may be `None` is when it isn't.
    Given,
}

impl FnCx<'_> {
    /// Whether `patterns` between them match every value of type `ty`.
    pub(crate) fn covers(&mut self, ty: &Type, patterns: &[&Pattern]) -> bool {
        let rows = patterns.iter().map(|pattern| vec![*pattern]).collect();
        self.left_out(std::slice::from_ref(ty), rows, &mut MOST_TRIED.clone()).is_none()
    }

    /// Each value of type `ty` that `patterns` leave out, as a `case` would write it: one for each
    /// way the type is made, as each case of an enum. `None` when the type isn't told apart that way,
    /// as an int isn't, or what's left is no part of it that a case could name.
    pub(crate) fn cases_left(&mut self, ty: &Type, patterns: &[&Pattern]) -> Option<Vec<String>> {
        let rows: Vec<Vec<&Pattern>> = patterns.iter().map(|pattern| vec![*pattern]).collect();
        let mut tries = MOST_TRIED;
        let mut left = Vec::new();
        for way in self.ways(ty, &rows)? {
            let (types, kept) = narrowed(&way, &[], &rows, &self.checker.program);
            let Some(parts) = self.left_out(&types, kept, &mut tries) else { continue };
            let nothing_held = parts.iter().all(|part| part == "_" || part.ends_with("()"));
            left.push(match way.form {
                // A type of a union that no case names goes by its own name, as `Square` or `str`.
                Form::Member(member, _) if nothing_held => member.to_string(),
                Form::Struct { .. } if nothing_held => return None,
                form => written(&form, &parts),
            });
        }
        // Out of tries, what was found last may be taken after all.
        if tries == 0 {
            return None;
        }
        // `(_, _)` says no more than that some are left out, where `[]` and `[_]` say how many items.
        let says_something = |case: &String| {
            case != "_"
                && case != "[*_]"
                && !(case.starts_with('(') && case.chars().all(|c| "_(), []*".contains(c)))
        };
        left.iter().all(says_something).then_some(left)
    }

    /// Values of `types`, side by side, that none of `rows` takes, each a pattern for each type:
    /// how a `case` would write them.
    fn left_out(&mut self, types: &[Type], rows: Vec<Vec<&Pattern>>, tries: &mut u32) -> Option<Vec<String>> {
        if rows.iter().any(|row| row.iter().all(|pattern| always_matches(pattern))) {
            return None;
        }
        let Some((ty, rest)) = types.split_first() else { return Some(Vec::new()) };
        if *tries == 0 {
            return Some(vec!["_".to_owned(); types.len()]);
        }
        *tries -= 1;
        let rows: Vec<Vec<&Pattern>> = rows
            .into_iter()
            .filter_map(|row| {
                let (first, others) = row.split_first().map(|(first, others)| (*first, others.to_vec()))?;
                Some(alternatives(first).into_iter().map(move |one| {
                    std::iter::once(one).chain(others.iter().copied()).collect::<Vec<&Pattern>>()
                }))
            })
            .flatten()
            .collect();
        let whole = |row: &Vec<&Pattern>| row.first().is_some_and(|first| always_matches(first));
        let ways = if rows.iter().all(whole) { None } else { self.ways(ty, &rows) };
        let Some(ways) = ways else {
            // Nothing tells one value from another here, so only a case that takes any of them helps.
            let kept = rows.iter().filter(|row| whole(row)).map(|row| row.iter().skip(1).copied().collect());
            let parts = self.left_out(rest, kept.collect(), tries)?;
            return Some(std::iter::once("_".to_owned()).chain(parts).collect());
        };
        for way in ways {
            let (types, kept) = narrowed(&way, rest, &rows, &self.checker.program);
            if let Some(mut parts) = self.left_out(&types, kept, tries) {
                let others = parts.split_off(way.holds.len());
                return Some(std::iter::once(written(&way.form, &parts)).chain(others).collect());
            }
        }
        None
    }

    /// The ways a value of type `ty` can be made, when there are so many and no more. `rows` say how
    /// long a list has to be before a longer one is matched as it is.
    fn ways(&mut self, ty: &Type, rows: &[Vec<&Pattern>]) -> Option<Vec<Way>> {
        let plain = |kind| Way { form: Form::Plain(kind), holds: Vec::new() };
        let ty = self.checker.settled(ty);
        Some(match &ty {
            Type::Bool => vec![plain(ExprKind::Bool(true)), plain(ExprKind::Bool(false))],
            Type::Optional(inner) => {
                vec![plain(ExprKind::None), Way { form: Form::Given, holds: vec![(**inner).clone()] }]
            }
            Type::Tuple(items) => vec![Way { form: Form::Tuple, holds: items.clone() }],
            Type::Union(members) => {
                let program = &self.checker.program;
                let one = |member: &Type| {
                    let info = member.type_name().and_then(|owner| program.type_info(owner));
                    // An enum in a union is taken whole, as `Mood()`: its cases can't be named there.
                    let whole = info.is_some_and(|info| !info.def.cases.is_empty());
                    let holds = if whole { Vec::new() } else { vec![member.clone()] };
                    let alone =
                        |name| members.iter().filter(|one| one.type_name() == Some(name)).count() == 1;
                    let named = member.type_name().is_none_or(alone);
                    Way { form: Form::Member(member.clone(), named), holds }
                };
                members.iter().map(one).collect()
            }
            Type::Errors(names) => {
                let one = |name: &String| {
                    let member = Type::Named(name.clone());
                    Way { form: Form::Member(member.clone(), true), holds: vec![member] }
                };
                names.iter().map(one).collect()
            }
            Type::List(item) => {
                let (longest, more_at) = longest(rows);
                let of_length = |length| Way {
                    form: Form::List { more_at: (length == longest).then_some(more_at) },
                    holds: vec![(**item).clone(); length],
                };
                (0..=longest).map(of_length).collect()
            }
            Type::Named(owner) | Type::Generic(owner, _) => {
                let info = self.checker.program.type_info(owner)?;
                let kind = info.kind;
                let cases: Vec<String> = info.def.cases.iter().map(|case| case.name.clone()).collect();
                if cases.is_empty() {
                    if !matches!(kind, TypeKind::Struct | TypeKind::Error) {
                        return None;
                    }
                    let (fields, holds) = self.parts_of(owner, None, &ty);
                    return Some(vec![Way { form: Form::Struct { name: owner.clone(), fields }, holds }]);
                }
                let mut ways = Vec::new();
                for name in cases {
                    let (fields, holds) = self.parts_of(owner, Some(&name), &ty);
                    ways.push(Way { form: Form::Case { owner: owner.clone(), name, fields }, holds });
                }
                ways
            }
            _ => return None,
        })
    }

    /// The names and types of the fields of `owner`, or of one of its cases, in a value of type `ty`.
    fn parts_of(&mut self, owner: &str, case: Option<&str>, ty: &Type) -> (Vec<String>, Vec<Type>) {
        let given = self.checker.program.type_args(ty);
        let holds = self.case_fields(owner, case).iter().map(|field| field.substitute(&given)).collect();
        (self.field_names(owner, case), holds)
    }
}

/// `rows` that take a value made in `way`, with the patterns of what it holds in place of its own,
/// and the types those are matched against.
fn narrowed<'p>(
    way: &Way,
    rest: &[Type],
    rows: &[Vec<&'p Pattern>],
    program: &crate::program::Program,
) -> (Vec<Type>, Vec<Vec<&'p Pattern>>) {
    let types = way.holds.iter().chain(rest).cloned().collect();
    let kept = rows.iter().filter_map(|row| {
        let (first, others) = row.split_first()?;
        Some(parts_taken(way, first, program)?.into_iter().chain(others.iter().copied()).collect())
    });
    (types, kept.collect())
}

/// The patterns `pattern` has for what a value made in `way` holds, when it can take one.
fn parts_taken<'p>(
    way: &Way,
    pattern: &'p Pattern,
    program: &crate::program::Program,
) -> Option<Vec<&'p Pattern>> {
    let any = || vec![&Pattern::Wildcard; way.holds.len()];
    if always_matches(pattern) {
        return Some(any());
    }
    let by_field = |fields: &[String], args: &'p [Pattern], given: &[String]| {
        let mut parts = any();
        for (at, arg) in args.iter().enumerate() {
            let place = match given.get(at) {
                Some(field) => fields.iter().position(|name| name == field),
                None => Some(at),
            };
            // A field that isn't there has been reported.
            if let Some(part) = place.and_then(|place| parts.get_mut(place)) {
                *part = arg;
            }
        }
        parts
    };
    match (&way.form, pattern) {
        (Form::Plain(kind), Pattern::Literal(Expr { kind: written, .. })) => (kind == written).then(Vec::new),
        (
            Form::Case { owner, name, fields },
            Pattern::Variant { name: written, args, fields: given, dotted },
        ) => {
            let (of, case) = written.rsplit_once('.').unwrap_or(("", written));
            let of_owner =
                of.is_empty() || of == owner || of == fennec_syntax::rename::shown_type_name(owner);
            if case == name && of_owner {
                return Some(by_field(fields, args, given));
            }
            // The type's own name takes each of its cases, as `Closed()` does of an error with some.
            (!dotted && written == owner && args.iter().all(always_matches)).then(any)
        }
        // One of several errors is asked about with the cases for them all, so the name has to be its.
        (
            Form::Struct { name, fields },
            Pattern::Variant { name: written, args, fields: given, dotted: false },
        ) => member_called(&[Type::Named(name.clone())], written).map(|_| by_field(fields, args, given)),
        (Form::Tuple, Pattern::Tuple(parts)) if parts.len() == way.holds.len() => {
            Some(parts.iter().collect())
        }
        (Form::List { .. }, Pattern::List { items, rest }) => of_length(items, *rest, way.holds.len()),
        (Form::Given, Pattern::Literal(Expr { kind: ExprKind::None, .. })) => None,
        (Form::Given, _) => Some(vec![pattern]),
        (Form::Member(member, named), _) => takes_member((member, *named), pattern, program)
            .then(|| way.holds.iter().map(|_| pattern).collect()),
        _ => None,
    }
}

/// Whether `pattern` can match the type `member` of a union: it names it, or one of its cases, or is
/// a list's items or a value written out, which go on to be matched against what it holds.
fn takes_member(
    (member, named): (&Type, bool),
    pattern: &Pattern,
    program: &crate::program::Program,
) -> bool {
    match pattern {
        Pattern::Variant { name, .. } if !named => member.to_string() == *name,
        Pattern::Variant { name, .. } => {
            member_called(std::slice::from_ref(member), name).is_some()
                || member.type_name().and_then(|owner| program.type_info(owner)).is_some_and(|info| {
                    let case = name.rsplit_once('.').map_or(name.as_str(), |(_, case)| case);
                    info.def.cases.iter().any(|known| known.name == case)
                })
        }
        Pattern::List { .. } => matches!(member, Type::List(_)),
        _ => true,
    }
}

/// The longest list the patterns first in `rows` have to be tried with: past the longest without a
/// `*`, and once a `*` has something to take in each that has one, a longer list is matched as this
/// one is. With it, where the items a longer one adds go.
fn longest(rows: &[Vec<&Pattern>]) -> (usize, usize) {
    let lists = || {
        rows.iter().filter_map(|row| match row.first() {
            Some(Pattern::List { items, rest }) => Some((items.len(), *rest)),
            _ => None,
        })
    };
    let fixed = lists().filter(|(_, rest)| rest.is_none()).map(|(items, _)| items + 1).max();
    let before = lists().filter_map(|(_, rest)| rest).max().unwrap_or(0);
    let after = lists().filter_map(|(items, rest)| Some(items - rest? - 1)).max().unwrap_or(0);
    let longest = fixed.unwrap_or(0).max(before + after);
    (longest, longest - after)
}

/// A value made in `form` of `parts`, as a `case` writes it: the fields that matter by name.
fn written(form: &Form, parts: &[String]) -> String {
    let by_name = |fields: &[String]| {
        let named = fields.iter().zip(parts).filter(|(_, part)| *part != "_");
        named.map(|(field, part)| format!("{field}={part}")).collect::<Vec<_>>().join(", ")
    };
    match form {
        Form::Plain(kind) => {
            let at = Span { start: 0, end: 0 };
            fennec_syntax::short_text(&Expr { kind: kind.clone(), span: at })
                .unwrap_or_else(|| "_".to_owned())
        }
        Form::Case { name, fields, .. } => match by_name(fields) {
            held if held.is_empty() => format!(".{name}"),
            held => format!(".{name}({held})"),
        },
        Form::Struct { name, fields } => {
            format!("{}({})", fennec_syntax::rename::shown_type_name(name), by_name(fields))
        }
        Form::Tuple => format!("({})", parts.join(", ")),
        Form::List { more_at } => {
            let mut items = parts.to_vec();
            if let Some(at) = more_at {
                items.insert(*at, "*_".to_owned());
            }
            format!("[{}]", items.join(", "))
        }
        Form::Member(member, _) if parts.is_empty() => {
            let name = member.type_name().unwrap_or_default();
            format!("{}()", fennec_syntax::rename::shown_type_name(name))
        }
        Form::Member(..) | Form::Given => parts.concat(),
    }
}
