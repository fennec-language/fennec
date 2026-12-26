//! How far a program's generic functions can be copied. A generic function is copied for each set
//! of types it's used with, and everything that follows those copies, lowering and the checker's
//! walks alike, goes by these rules, so each stops where the others do:
//!
//! - **No type nests past [`DEEPEST_TYPE`].** A generic that calls itself with a bigger type each
//!   time, as `f[T]` calling `f(list[T])` does, would need a copy for every size.
//! - **A function one of whose copies was refused for that runs away**, and no new copy of it is
//!   made. Every copy already made would otherwise go on asking for more down to the same depth,
//!   each branch of a generic that calls itself in two ways doubling them.
//! - **A backstop that grows with the program**: [`COPIES_PER_FUNCTION`] for each function, and
//!   never fewer than [`LEAST_COPIES_ALLOWED`]. A chain of generics, each asking for copies of the
//!   next with two types, doubles them at every step well within the depth: a chain of 30 would ask
//!   for a billion. A program of ordinary generics asks for a few copies a function, so it never
//!   comes near.

use std::collections::{HashMap, HashSet};

use crate::types::Type;

/// How deeply a type a generic function is copied for can nest.
pub const DEEPEST_TYPE: usize = 32;

/// How many copies of generic functions the backstop allows for each function a program has.
pub const COPIES_PER_FUNCTION: usize = 16;

/// The least the backstop allows, for a program of only a few functions.
pub const LEAST_COPIES_ALLOWED: usize = 2000;

/// How deeply a type nests: 1 for one that holds nothing, and one more for each type that holds
/// another, whichever of its parts nests deepest.
#[must_use]
pub fn type_depth(ty: &Type) -> usize {
    let deepest = |types: &[Type]| types.iter().map(type_depth).max().unwrap_or(0);
    1 + match ty {
        Type::List(item)
        | Type::Array(item, _)
        | Type::Iterator(item, _)
        | Type::Set(item)
        | Type::Optional(item)
        | Type::Table(item)
        | Type::Id(item) => type_depth(item),
        Type::Dict(first, second) | Type::Result(first, second) => type_depth(first).max(type_depth(second)),
        Type::Tuple(items) | Type::Generic(_, items) | Type::Union(items) => deepest(items),
        Type::Arrow(params, returns) => deepest(params).max(type_depth(returns)),
        _ => 0,
    }
}

/// The most copies of generic functions a program of `functions` functions can ask for.
#[must_use]
pub fn most_copies(functions: usize) -> usize {
    (COPIES_PER_FUNCTION * functions).max(LEAST_COPIES_ALLOWED)
}

/// Why a copy of a generic function can't be made.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// One of its types nests past [`DEEPEST_TYPE`]: `param` would stand for `ty`, `depth` deep.
    TooDeep { param: String, ty: Type, depth: usize },
    /// One of the function's copies was refused for its depth, so no new one is made.
    RunsAway,
    /// It would be copy `copy`, past the backstop's `most` for a program of `functions` functions.
    TooMany { copy: usize, most: usize, functions: usize },
}

impl Refusal {
    /// Why a call to `base` can't be built, as the build says it.
    #[must_use]
    pub fn said(&self, base: &str) -> String {
        match self {
            Refusal::TooDeep { param, ty, depth } => format!(
                "would need a copy of `{base}` with `{param}` as `{ty}`, a type nested {depth} deep, \
                 past the {DEEPEST_TYPE} a copy can be: a generic that calls itself with a bigger \
                 type each time needs a copy for every size, so it can't be built"
            ),
            Refusal::RunsAway => format!(
                "would need another copy of `{base}`, which calls itself with a bigger type each \
                 time: one of its copies needs a type nested past the {DEEPEST_TYPE} a copy can \
                 be, so no more are made"
            ),
            Refusal::TooMany { copy, most, functions } => format!(
                "would need copy {copy} of a generic function, past the {most} a program of \
                 {functions} functions can ask for, {COPIES_PER_FUNCTION} for each: generics that \
                 ask for copies of each other with more than one type each can double them at \
                 every step, so it can't be built"
            ),
        }
    }
}

/// The copies made so far, as the rules count them, and the functions that run away.
#[derive(Debug, Default)]
pub struct Copies {
    made: usize,
    runaway: HashSet<String>,
}

impl Copies {
    /// Whether a copy of `base` with its type parameters standing for `given` is too deep to make.
    /// Asked of every copy, made already or not: one that is marks `base` as running away.
    pub fn too_deep<'a>(
        &mut self,
        base: &str,
        given: impl IntoIterator<Item = (&'a String, &'a Type)>,
    ) -> Option<Refusal> {
        let (param, ty) = given.into_iter().find(|(_, ty)| type_depth(ty) > DEEPEST_TYPE)?;
        self.runaway.insert(base.to_owned());
        Some(Refusal::TooDeep { param: param.clone(), ty: ty.clone(), depth: type_depth(ty) })
    }

    /// Whether a new copy of `base` can be made, in a program of `functions` functions, counting
    /// it if it can: not one of a function that runs away, nor one past the backstop.
    pub fn make(&mut self, base: &str, functions: usize) -> Result<(), Refusal> {
        if self.runaway.contains(base) {
            return Err(Refusal::RunsAway);
        }
        let most = most_copies(functions);
        if self.made >= most {
            return Err(Refusal::TooMany { copy: self.made + 1, most, functions });
        }
        self.made += 1;
        Ok(())
    }
}

/// Each generic function of a program's or a kit's that comes back to itself, through its own
/// calls, with a bigger type each time, as `grow[T]` calling `grow([value])` does: lowering would
/// need a copy for every size, so the check refuses it where it's written, at the call that makes
/// the type bigger, once for each function that does it. The standard library's own code is looked
/// at only in its own check, `Scope::Library`: it's not the program's to change.
pub(crate) fn growing(checker: &crate::checker::Checker) -> Vec<fennec_syntax::Diagnostic> {
    let mut graph = Graph::default();
    // Calls to generic functions, and to methods whose type, or which themselves, have type
    // parameters.
    let calls = checker.generic_calls.iter().chain(&checker.generic_method_calls);
    for (&(start, end), call) in calls {
        let written =
            checker.program.functions.get(&call.caller).is_some_and(|entry| checker.reports(entry.prelude));
        if !written {
            continue;
        }
        for (name, ty) in call.names.iter().zip(&call.types) {
            let ty = checker.settled(ty);
            let mut held = Vec::new();
            params_in(&ty, 0, &mut held);
            for (param, depth) in held {
                // A nested function's `T` from the function around it is that function's `T`.
                let owner = declaring(checker, &call.caller, &param);
                let from = graph.node(&owner, &param);
                let to = graph.node(&call.callee, name);
                let span = fennec_syntax::Span { start, end };
                graph.edges.push(Edge {
                    from,
                    to,
                    depth,
                    span,
                    call: (owner, call.callee.clone()),
                    name: name.clone(),
                    ty: ty.clone(),
                });
            }
        }
    }
    let mut said = HashSet::new();
    let mut found = Vec::new();
    for edge in &graph.edges {
        // A call that makes a type bigger can't be built when what it calls comes back to it.
        if edge.depth == 0 || !graph.reaches(edge.to, edge.from) || !said.insert(edge.call.0.clone()) {
            continue;
        }
        let (from, through) =
            (fennec_syntax::without_kits(&edge.call.0), fennec_syntax::without_kits(&edge.call.1));
        let message = if edge.call.0 == edge.call.1 {
            format!(
                "`{from}` calls itself with a bigger type each time: here its `{}` is `{}`, so it would need a copy for every size, and can't be built",
                edge.name, edge.ty
            )
        } else {
            format!(
                "`{from}` comes back to itself through `{through}` with a bigger type each time: here `{through}`'s `{}` is `{}`, so it would need a copy for every size, and can't be built",
                edge.name, edge.ty
            )
        };
        let help = "a type can't grow as a program runs: hold what nests in a type of its own, as `struct Nested:` with an `items: list[Nested]` field, or give it the same type each time";
        found.push(fennec_syntax::Diagnostic::new(message, edge.span).with_help(help));
    }
    found
}

/// Each generic struct, error or enum that holds itself with a bigger type each time, as
/// `Node[T]` with a `list[Node[list[T]]]` field does: it would need a type for every size, however
/// little of it a program uses, so the check refuses it at the field that makes the type bigger,
/// once for each type that does it. As in `growing`, the standard library's are looked at only in
/// its own check.
pub(crate) fn growing_types(checker: &crate::checker::Checker) -> Vec<fennec_syntax::Diagnostic> {
    let mut graph = Graph::default();
    for (owner, info) in &checker.program.types {
        if info.def.generics.is_empty() {
            continue;
        }
        let fields = info.def.fields.iter().map(|field| (None, field));
        let in_cases = info
            .def
            .cases
            .iter()
            .flat_map(|case| case.fields.iter().map(|field| (Some(case.name.as_str()), field)));
        for (case, field) in fields.chain(in_cases) {
            if let Some(ty) = checker.field_type_known(owner, case, &field.name) {
                let span = field.ty.as_ref().map_or(field.span, |written| written.span);
                types_given(checker, owner, &ty, span, &mut graph);
            }
        }
    }
    let mut said = HashSet::new();
    let mut found = Vec::new();
    for edge in &graph.edges {
        let written =
            checker.program.type_info(&edge.call.0).is_some_and(|info| checker.reports(info.prelude));
        if !written
            || edge.depth == 0
            || !graph.reaches(edge.to, edge.from)
            || !said.insert(edge.call.0.clone())
        {
            continue;
        }
        let (from, through) =
            (fennec_syntax::without_kits(&edge.call.0), fennec_syntax::without_kits(&edge.call.1));
        let holds = if edge.call.0 == edge.call.1 {
            format!("`{from}` holds itself")
        } else {
            format!("`{from}` holds itself through `{through}`")
        };
        let message = format!(
            "{holds} with a bigger type each time: here `{through}`'s `{}` is `{}`, so it would need a type for every size, and can't be built",
            edge.name, edge.ty
        );
        let help = "give it the same type each time, or hold what nests in a type of its own, as `struct Nested:` with an `items: list[Nested]` field";
        found.push(fennec_syntax::Diagnostic::new(message, edge.span).with_help(help));
    }
    found
}

/// Adds what each generic type in `ty`, a field of `owner`'s, is given that holds one of `owner`'s
/// type parameters.
fn types_given(
    checker: &crate::checker::Checker,
    owner: &str,
    ty: &Type,
    span: fennec_syntax::Span,
    graph: &mut Graph,
) {
    if let Type::Generic(name, args) = ty
        && let Some(info) = checker.program.type_info(name)
    {
        for (generic, arg) in info.def.generics.iter().zip(args) {
            let mut held = Vec::new();
            params_in(arg, 0, &mut held);
            for (param, depth) in held {
                let (from, to) = (graph.node(owner, &param), graph.node(name, &generic.name));
                graph.edges.push(Edge {
                    from,
                    to,
                    depth,
                    span,
                    call: (owner.to_owned(), name.clone()),
                    name: generic.name.clone(),
                    ty: arg.clone(),
                });
            }
        }
    }
    for child in ty.children() {
        types_given(checker, owner, child, span, graph);
    }
}

/// What a generic function does with what it takes that not every type can have done to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Apart {
    /// In a `shared` value.
    Shared,
    /// Read by a task from around it.
    Task,
    /// Sent on a channel, or received from one.
    Channel,
    /// As a dict's key or a set's item.
    Key,
}

/// Each call that gives a generic function a type it can't take, for what it does with it, itself or
/// through what it calls: a generator it keeps in a `shared` value, sends on a channel or gives a task, or a key a dict
/// can't find again. The check says so where the type is written out, but in the generic function
/// it's only `T`.
pub(crate) fn unfit_types(checker: &mut crate::checker::Checker) -> Vec<fennec_syntax::Diagnostic> {
    let mut kept: std::collections::BTreeSet<(String, String, Apart)> = std::collections::BTreeSet::new();
    for (function, ty, apart) in &checker.kept_apart {
        for param in params_kept(checker, ty) {
            kept.insert((declaring(checker, function, &param), param, *apart));
        }
    }
    if kept.is_empty() {
        return Vec::new();
    }
    let calls: Vec<_> = checker
        .generic_calls
        .iter()
        .chain(&checker.generic_method_calls)
        .map(|(at, call)| (*at, call.clone()))
        .collect();
    let does = |kept: &std::collections::BTreeSet<(String, String, Apart)>, callee: &str, param: &str| {
        [Apart::Shared, Apart::Task, Apart::Channel, Apart::Key]
            .into_iter()
            .filter(|apart| kept.contains(&(callee.to_owned(), param.to_owned(), *apart)))
            .collect::<Vec<_>>()
    };
    // What calls one of these with a type parameter of its own does the same with that one.
    loop {
        let had = kept.len();
        for (_, call) in &calls {
            for (name, ty) in call.names.iter().zip(&call.types) {
                for apart in does(&kept, &call.callee, name) {
                    for param in params_kept(checker, &checker.settled(ty)) {
                        kept.insert((declaring(checker, &call.caller, &param), param, apart));
                    }
                }
            }
        }
        if kept.len() == had {
            break;
        }
    }
    let mut found = std::collections::BTreeMap::new();
    for ((start, end), call) in &calls {
        let written =
            checker.program.functions.get(&call.caller).is_none_or(|entry| checker.reports(entry.prelude));
        if !written {
            continue;
        }
        for (name, ty) in call.names.iter().zip(&call.types) {
            let ty = checker.settled(ty);
            for apart in does(&kept, &call.callee, name) {
                let callee = fennec_syntax::without_kits(&call.callee);
                if let Some((message, help)) = unfit(checker, (&callee, name), &ty, apart) {
                    let span = fennec_syntax::Span { start: *start, end: *end };
                    found
                        .entry((*start, *end))
                        .or_insert_with(|| fennec_syntax::Diagnostic::new(message, span).with_help(help));
                }
            }
        }
    }
    found.into_values().collect()
}

/// Every type a program saves or loads. What a generic function saves holds its type parameters, as
/// `list[(T, int)]` does, so it's saved as what each call gives it, through as many generic functions
/// as there are between. Nothing grows without end on the way: `growing` refused that already.
pub(crate) fn saved_through_calls(checker: &crate::checker::Checker) -> std::collections::BTreeSet<Type> {
    let mut calls: HashMap<&str, Vec<&crate::generic_copies::Call>> = HashMap::new();
    for call in checker.generic_calls.values().chain(checker.generic_method_calls.values()) {
        calls.entry(&call.callee).or_default().push(call);
    }
    let mut saved = std::collections::BTreeSet::new();
    let mut seen = HashSet::new();
    let mut open: Vec<(String, Type)> =
        checker.saved_types.iter().map(|(function, ty)| (function.clone(), checker.settled(ty))).collect();
    while let Some((function, ty)) = open.pop() {
        if ty.has_params() && seen.insert((function.clone(), ty.clone())) {
            for call in calls.get(function.as_str()).into_iter().flatten() {
                let types = call.types.iter().map(|ty| checker.settled(ty));
                let given: Vec<(String, Type)> = call.names.iter().cloned().zip(types).collect();
                open.push((call.caller.clone(), ty.substitute(&given)));
            }
        }
        saved.insert(ty);
    }
    saved
}

/// Each call that gives a generic function a union it saves or loads in a tuple, as the `(T, int)` of
/// `json.dumps([(item, 1)])`, itself or through what it calls. A tuple can't be saved with a union in
/// it yet, which the check says where the type is written out.
pub(crate) fn unfit_tuples(checker: &mut crate::checker::Checker) -> Vec<fennec_syntax::Diagnostic> {
    let calls: Vec<((u32, u32), crate::generic_copies::Call)> = checker
        .generic_calls
        .iter()
        .chain(&checker.generic_method_calls)
        .map(|(at, call)| (*at, call.clone()))
        .collect();
    let written = |checker: &crate::checker::Checker, function: &str| {
        checker.program.functions.get(function).is_none_or(|entry| checker.reports(entry.prelude))
    };
    let mut open: Vec<(String, Type)> = checker
        .saved_types
        .iter()
        .filter(|(function, _)| written(checker, function))
        .map(|(function, ty)| (function.clone(), checker.settled(ty)))
        .filter(|(_, ty)| ty.has_params())
        .collect();
    let mut seen = HashSet::new();
    let mut found = std::collections::BTreeMap::new();
    while let Some((function, ty)) = open.pop() {
        if !seen.insert((function.clone(), ty.clone())) {
            continue;
        }
        for ((start, end), call) in calls.iter().filter(|(_, call)| call.callee == function) {
            let types = call.types.iter().map(|ty| checker.settled(ty));
            let given: Vec<(String, Type)> = call.names.iter().cloned().zip(types).collect();
            let wanted = ty.substitute(&given);
            if wanted.has_params() {
                open.push((call.caller.clone(), wanted));
                continue;
            }
            let Some(tuple) = saved_inside(checker, &wanted, &tuple_with_union, &mut HashSet::new()) else {
                continue;
            };
            let callee = fennec_syntax::without_kits(&call.callee);
            let message = format!(
                "`{callee}` saves or loads what it's given in a tuple, and `{tuple}` holds a union, which a tuple can't save yet"
            );
            let span = fennec_syntax::Span { start: *start, end: *end };
            found.entry((*start, *end)).or_insert_with(|| {
                fennec_syntax::Diagnostic::new(message, span).with_help("save it in a struct's field instead")
            });
        }
    }
    found.into_values().collect()
}

/// Whether a type is a tuple holding a union.
pub(crate) fn tuple_with_union(ty: &Type) -> bool {
    matches!(ty, Type::Tuple(items) if items.iter().any(crate::saving::holds_union))
}

/// The first type `wanted` says yes to in what's saved of a value of type `ty`, however deep. `seen`
/// has the program's types already looked in, and once nothing is found, each of them holds nothing
/// that's wanted.
pub(crate) fn saved_inside(
    checker: &mut crate::checker::Checker,
    ty: &Type,
    wanted: &dyn Fn(&Type) -> bool,
    seen: &mut HashSet<Type>,
) -> Option<Type> {
    if wanted(ty) {
        return Some(ty.clone());
    }
    let mut held: Vec<Type> = checker.held_in(ty).into_iter().cloned().collect();
    if let Type::Named(name) | Type::Generic(name, _) = ty {
        // One that says itself how it's saved may save nothing of what it holds.
        let by_hand = ["serialize", "deserialize"].iter().any(|method| {
            let found = checker.program.method(name, method);
            found.is_some_and(|(_, entry)| !entry.prelude && !entry.def.span.in_prelude())
        });
        if by_hand || !seen.insert(ty.clone()) {
            return None;
        }
        let given = checker.program.type_args(ty);
        for (case, field) in crate::saving::saved_fields(&checker.program, name) {
            held.push(checker.field_type(name, case.as_deref(), &field).substitute(&given));
        }
    }
    held.iter().find_map(|held| saved_inside(checker, held, wanted, seen))
}

/// Why `callee` can't be given `ty` for its type parameter `name`, if it can't, for what it does
/// with it.
fn unfit(
    checker: &mut crate::checker::Checker,
    (callee, name): (&str, &str),
    ty: &Type,
    apart: Apart,
) -> Option<(String, &'static str)> {
    if apart == Apart::Key {
        let (problem, help) = crate::keys::unfit_key(checker, ty)?;
        let message = format!(
            "`{callee}` uses what it's given as a dict key or set item: here its `{name}` is `{ty}`, which can't be one, because {problem}"
        );
        return Some((message, help));
    }
    if !checker.holds_generator(ty, &mut Vec::new()) {
        return None;
    }
    let does = match apart {
        Apart::Shared => "keeps what it's given in a `shared` value, which can't hold a generator yet",
        Apart::Channel => "sends what it's given on a channel, which can't carry a generator yet",
        _ => "gives a task what it's given, and a task can't take a generator from around it yet",
    };
    let message = format!("`{callee}` {does}: here its `{name}` is `{ty}`");
    Some((message, crate::launch::GENERATOR_HELP))
}

/// Each type parameter a value of type `ty` may hold a value of, as `Checker::holds_generator` looks
/// for a generator: a function that takes or gives one holds none.
fn params_kept(checker: &crate::checker::Checker, ty: &Type) -> Vec<String> {
    match ty {
        Type::Param(name) => vec![name.clone()],
        Type::Arrow(..) => Vec::new(),
        other => checker.held_in(other).into_iter().flat_map(|held| params_kept(checker, held)).collect(),
    }
}

/// The function whose own type parameter `param` is, seen from `function`: a nested function's
/// parameter from the function around it is that one's, however deep.
pub(crate) fn declaring(checker: &crate::checker::Checker, function: &str, param: &str) -> String {
    let mut key = function;
    while let Some(entry) = checker.program.functions.get(key)
        && entry.inherited.iter().any(|generic| generic.name == param)
        && let Some((outer, _)) = key.rsplit_once('.')
    {
        key = outer;
    }
    key.to_owned()
}

/// Each type parameter in `ty`, with how many types hold it there: 0 for `T` itself, 1 for the `T`
/// in `list[T]`.
fn params_in(ty: &Type, depth: usize, held: &mut Vec<(String, usize)>) {
    match ty {
        Type::Param(name) => held.push((name.clone(), depth)),
        other => {
            for child in other.children() {
                params_in(child, depth + 1, held);
            }
        }
    }
}

/// A call giving a callee's type parameter a type holding one of its caller's, or a field giving
/// a type's one holding one of its owner's.
struct Edge {
    from: usize,
    to: usize,
    /// How many types hold the caller's parameter in the one given: more than 0 makes it bigger.
    depth: usize,
    span: fennec_syntax::Span,
    /// The function or type whose type parameter grows, and the callee or the field's type.
    call: (String, String),
    /// The callee's parameter, and the type it's given.
    name: String,
    ty: Type,
}

/// Each function's or type's type parameters, and what gives one to another.
#[derive(Default)]
struct Graph {
    nodes: std::collections::BTreeMap<(String, String), usize>,
    edges: Vec<Edge>,
}

impl Graph {
    fn node(&mut self, owner: &str, param: &str) -> usize {
        let next = self.nodes.len();
        *self.nodes.entry((owner.to_owned(), param.to_owned())).or_insert(next)
    }

    /// Whether `goal` can be reached from `start` along the calls.
    fn reaches(&self, start: usize, goal: usize) -> bool {
        let mut seen = HashSet::new();
        let mut waiting = vec![start];
        while let Some(node) = waiting.pop() {
            if node == goal {
                return true;
            }
            if seen.insert(node) {
                waiting.extend(self.edges.iter().filter(|edge| edge.from == node).map(|edge| edge.to));
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{Copies, DEEPEST_TYPE, Refusal, most_copies, type_depth};
    use crate::types::Type;

    fn nested(depth: usize) -> Type {
        (1..depth).fold(Type::Int, |inner, _| Type::List(Box::new(inner)))
    }

    /// Each type that holds another counts, whichever of its parts nests deepest.
    #[test]
    fn a_types_depth_counts_what_holds_it() {
        assert_eq!(type_depth(&Type::Int), 1);
        assert_eq!(type_depth(&nested(3)), 3);
        let pair = Type::Tuple(vec![Type::Str, nested(4)]);
        assert_eq!(type_depth(&Type::Dict(Box::new(Type::Str), Box::new(pair))), 6);
    }

    /// A copy whose type nests past the depth is refused and marks its function as running away,
    /// whose new copies are then refused, while other functions' still are made. Past the backstop,
    /// which grows with the program, no copy is made.
    #[test]
    fn copies_stop_at_the_depth_the_runaway_mark_and_the_backstop() {
        let mut copies = Copies::default();
        let fine = ("T".to_owned(), nested(DEEPEST_TYPE));
        assert_eq!(copies.too_deep("grow", [(&fine.0, &fine.1)]), None);
        assert_eq!(copies.make("grow", 10), Ok(()));
        let deep = ("T".to_owned(), nested(DEEPEST_TYPE + 1));
        let refused = copies.too_deep("grow", [(&deep.0, &deep.1)]);
        assert!(
            matches!(refused, Some(Refusal::TooDeep { depth, .. }) if depth == DEEPEST_TYPE + 1),
            "{refused:?}"
        );
        assert_eq!(copies.make("grow", 10), Err(Refusal::RunsAway));
        assert_eq!(copies.make("other", 10), Ok(()));
        assert_eq!(most_copies(10), 2000);
        assert_eq!(most_copies(1000), 16_000);
        let mut many = Copies::default();
        for _ in 0..most_copies(10) {
            assert_eq!(many.make("each", 10), Ok(()));
        }
        assert_eq!(many.make("each", 10), Err(Refusal::TooMany { copy: 2001, most: 2000, functions: 10 }));
    }
}
