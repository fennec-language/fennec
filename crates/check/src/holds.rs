//! What each kit a program depends on holds. The compiler works out every capability the program's
//! code hands to each kit, and `kit.lock` records what each was accepted as holding, in its `holds`
//! lines. A check stops where a kit would now receive what its line doesn't list, until a person
//! accepts it with `fennec update`, which shows the change and writes it: nothing here offers a fix.
//!
//! A kit receives, worked out from the values' types once every function is checked:
//!
//! - What's handed to another kit's function or method, the value it's called on included, and
//!   what's handed to the building of another kit's struct, error or enum case. Operators, `for`,
//!   `str` and `with` on another kit's value hand over only that value, handed over when it was
//!   built.
//! - In a generic function, each value as its type is in each copy the program makes: a value of
//!   type `S` handed on is an `Fs` in the copy called with an `Fs`, though no code names `Fs`.
//! - A function handed over holds what it captures: nothing for a named function, what an arrow
//!   function or a nested `def` reads from around it, and, for one whose making can't be seen,
//!   everything the program's code holds.
//! - What the parameters take of another kit's function used as a value, which whoever holds it
//!   can call with that, and of an arrow function a kit makes, which is called with that: the
//!   standard library's code calls functions it's handed with values it was handed. One kept in a
//!   constant, or as a field's default, is made where the constant's read or the type's built.
//! - Whatever can be put in what another kit's code gives back and still reaches: what its source
//!   lends, which it has again once the block ends, and a `shared` value, a channel's end, a pool
//!   or what a pool lends, however deep in what a call, a function it makes or a generator gives
//!   back. A plain value given back is a copy it never sees again.
//!
//! The kits a dependency depends on are counted too, as the compiler sees the whole program. Code
//! handed back to the program's own kit, and the standard library, aren't counted: the program's
//! own code is the person's, and std's is Fennec's.

use std::collections::{BTreeMap, BTreeSet};

use fennec_syntax::{Diagnostic, ExprKind, KIT_MARK, Span};

use crate::checker::Checker;
use crate::function::FnCx;
use crate::types::Type;

/// Where the values a call, a build or a write hands over go.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum To {
    /// A function or method, by its key.
    Function(String),
    /// A struct, error or enum being built, by its name.
    Type(String),
    /// A method of a type parameter, by its name: whose it is depends on the copy of the function
    /// the call is in.
    Interface(String),
    /// A place written to, by the places it's inside, outermost last: each kit whose value one of
    /// them is gets what's written there, as its code reads it later.
    Into(Vec<(u32, u32)>),
    /// A place lent with `ref` to a function, by the places it's inside: each kit whose value one of
    /// them is, but the function's own, gets what the place's type can hold, which the function
    /// may write there.
    Lent(Vec<(u32, u32)>, String),
}

impl To {
    /// What tells this apart from another hand-over at the same place, as a union's members' methods.
    fn key(&self) -> String {
        match self {
            To::Function(key) => key.clone(),
            To::Type(name) => format!("type {name}"),
            To::Interface(method) => format!("*.{method}"),
            To::Into(_) => "into".to_owned(),
            To::Lent(_, callee) => format!("lent to {callee}"),
        }
    }
}

/// One value handed over.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Value {
    pub(crate) span: Span,
    /// The arrow function it is, or that the local name it's read from holds, by its span.
    pub(crate) arrow: Option<(u32, u32)>,
    /// Its type, when it's handed over where its expression isn't to hand, as an operator's.
    pub(crate) ty: Option<Type>,
    /// The arguments of the call it's made by, for an iterator a generator gives back right there.
    pub(crate) made_by: Vec<(u32, u32)>,
    /// What the call it's made by calls, by where that's written.
    pub(crate) maker: Option<(u32, u32)>,
}

impl Value {
    /// A value known only by its type, with nothing to say how it was made.
    fn of(ty: Type) -> Value {
        Value { span: Span::default(), arrow: None, ty: Some(ty), made_by: Vec::new(), maker: None }
    }
}

/// The values one call or build hands over.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Handed {
    pub(crate) to: To,
    pub(crate) values: Vec<Value>,
}

/// An arrow function, by what it reads from around it and what its parameters take.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Arrow {
    /// Where it reads names that aren't its own parameters.
    pub(crate) reads: Vec<Span>,
    pub(crate) params: Vec<Type>,
}

/// The calls, builds and writes in one function, by span and where each hands to.
pub(crate) type Calls = BTreeMap<((u32, u32), String), Handed>;

/// What the program's code hands from kit to kit, noted as it's checked.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Handovers {
    /// Each call, build or write, by the function it's in, its span, and where it hands to.
    pub(crate) handed: BTreeMap<String, Calls>,
    /// Each arrow function, by the function it's in and its span.
    pub(crate) arrows: BTreeMap<String, BTreeMap<(u32, u32), Arrow>>,
}

impl crate::checker::HoldsSpan for Handovers {
    // Named in full, so a field added later can't be left out of what's looked through.
    fn holds_span(&self, hit: &dyn Fn(Span) -> bool) -> bool {
        let Handovers { handed, arrows } = self;
        let value = |value: &Value| {
            let Value { span, arrow, ty: _, made_by, maker } = value;
            hit(*span) || arrow.holds_span(hit) || made_by.holds_span(hit) || maker.holds_span(hit)
        };
        let to = |to: &To| match to {
            To::Function(_) | To::Type(_) | To::Interface(_) => false,
            To::Into(places) | To::Lent(places, _) => places.holds_span(hit),
        };
        handed.values().flatten().any(|((at, _), handed)| {
            let Handed { to: going, values } = handed;
            at.holds_span(hit) || to(going) || values.iter().any(value)
        }) || arrows.values().flatten().any(|(at, arrow)| {
            let Arrow { reads, params: _ } = arrow;
            at.holds_span(hit) || reads.iter().any(|read| hit(*read))
        })
    }
}

impl Handovers {
    /// Adds what one function's check found it hands over.
    pub(crate) fn add(&mut self, other: &Handovers) {
        // Named in full, so a field added to `Handovers` can't be left out of what's carried over.
        let Handovers { handed, arrows } = other;
        for (key, calls) in handed {
            self.handed.entry(key.clone()).or_default().extend(calls.clone());
        }
        for (key, arrows) in arrows {
            self.arrows.entry(key.clone()).or_default().extend(arrows.clone());
        }
    }

    /// The same, with every type in it settled, for a later check to carry over.
    pub(crate) fn settled(mut self, settle: &dyn Fn(&Type) -> Type) -> Handovers {
        for calls in self.handed.values_mut() {
            for handed in calls.values_mut() {
                for value in &mut handed.values {
                    value.ty = value.ty.as_ref().map(settle);
                }
            }
        }
        for arrows in self.arrows.values_mut() {
            for arrow in arrows.values_mut() {
                arrow.params = arrow.params.iter().map(settle).collect();
            }
        }
        self
    }
}

/// The places a place is inside, itself first: `bag.items[0]`, `bag.items`, then `bag`.
fn places_of(place: &fennec_syntax::Expr) -> Vec<(u32, u32)> {
    let mut places = Vec::new();
    let mut at = place;
    loop {
        places.push((at.span.start, at.span.end));
        match &at.kind {
            ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => at = object,
            _ => return places,
        }
    }
}

impl FnCx<'_> {
    /// Notes the values a call or build at `span` hands to `to`: `values` are the arguments, and
    /// the value a method is called on before them. A function checked again notes the same
    /// values, so the last check's are kept.
    pub(crate) fn note_handed(&mut self, to: To, span: Span, values: &[&fennec_syntax::Expr]) {
        let values: Vec<Value> = values
            .iter()
            .map(|value| Value {
                span: value.span,
                arrow: self.arrow_in(value),
                ty: None,
                made_by: made_by(value),
                maker: maker(value),
            })
            .collect();
        self.note_values(to, span, values);
    }

    /// Notes what an operator hands to the method it calls: the value it's on, and what's on the
    /// right, by their types.
    pub(crate) fn note_operator(&mut self, key: &str, span: Span, operands: [&Type; 2]) {
        if self.checker.program.functions.get(key).is_none_or(|entry| entry.prelude) {
            return;
        }
        let values = operands
            .into_iter()
            .map(|ty| Value::of(ty.clone()))
            .map(|value| Value { span, ..value })
            .collect();
        self.note_values(To::Function(key.to_owned()), span, values);
    }

    /// Notes an operator on a value of a type parameter: it calls the method of whatever type the
    /// parameter is in each copy, with both sides, as a method call on one does.
    pub(crate) fn note_interface_operator(&mut self, method: &str, span: Span, operands: [&Type; 2]) {
        let values = operands.into_iter().map(|ty| Value { span, ..Value::of(ty.clone()) }).collect();
        self.note_values(To::Interface(method.to_owned()), span, values);
    }

    /// Notes a write into a place, or one lent with `ref`: whatever kit's value the place is in
    /// gets what's written, or for a place lent, what its type can hold.
    pub(crate) fn note_written(&mut self, place: &fennec_syntax::Expr, value: &fennec_syntax::Expr) {
        let places = places_of(place);
        // A name on its own is the function's own, not a place inside a value.
        if places.len() > 1 {
            self.note_handed(To::Into(places), value.span, &[value]);
        }
    }

    /// Notes a method that changes its value called on a place inside another: what it's given is
    /// written into whatever holds the place.
    pub(crate) fn note_into(
        &mut self,
        place: &fennec_syntax::Expr,
        span: Span,
        values: &[&fennec_syntax::Expr],
    ) {
        self.note_handed(To::Into(places_of(place)), span, values);
    }

    /// Whether calling `method` on a value of type `ty` changes it: a builtin's that does, or a
    /// method that takes `ref self`, its type's own or one the standard library adds to a built-in
    /// type, as `list.extend` and `dict.update`.
    pub(crate) fn changes_value(&self, ty: &Type, method: &str) -> bool {
        let ty = self.checker.settled(ty);
        if crate::builtins::method(&ty, method).is_some_and(|found| found.changes) {
            return true;
        }
        ty.method_owner()
            .and_then(|name| self.checker.program.method(name, method))
            .is_some_and(|(_, entry)| entry.def.params.first().is_some_and(|param| param.is_mut))
    }

    /// Notes a place lent with `ref` to `callee`, which may write into it.
    pub(crate) fn note_lent(&mut self, place: &fennec_syntax::Expr, callee: &str) {
        self.note_handed(To::Lent(places_of(place), callee.to_owned()), place.span, &[place]);
    }

    fn note_values(&mut self, to: To, span: Span, values: Vec<Value>) {
        // A round's check of what lowering rewrote judges no handover: `refused` holds the
        // program as written to its kits' lists, in the first check.
        if !self.report || self.checker.again {
            return;
        }
        let calls = self.checker.handovers.handed.entry(self.key.clone()).or_default();
        let handed = calls
            .entry(((span.start, span.end), to.key()))
            .or_insert_with(|| Handed { to, values: Vec::new() });
        for value in values {
            match handed.values.iter_mut().find(|had| had.span == value.span && had.ty == value.ty) {
                Some(had) => *had = value,
                None => handed.values.push(value),
            }
        }
    }

    /// The arrow function a value is, or that the local name it reads was declared with, when
    /// that's all the name can hold (see `local_arrow`). By the binding the name reads here: a name
    /// declared again, as by unpacking or a loop, holds something else.
    fn arrow_in(&self, value: &fennec_syntax::Expr) -> Option<(u32, u32)> {
        match &value.kind {
            ExprKind::Lambda { .. } => Some((value.span.start, value.span.end)),
            ExprKind::Name(name) => self.local_arrow(name),
            _ => None,
        }
    }

    /// Notes an arrow function: the names it reads from around it, and what it takes.
    pub(crate) fn note_arrow_made(
        &mut self,
        span: Span,
        params: &[String],
        body: &fennec_syntax::Expr,
        takes: &[Type],
    ) {
        // As for `note_values`: nothing reads it after the first check.
        if !self.report || self.checker.again {
            return;
        }
        let mut reads = Vec::new();
        fennec_syntax::read::in_expr(body, &mut |expr| {
            if let ExprKind::Name(name) = &expr.kind
                && !params.contains(name)
            {
                reads.push(expr.span);
            }
        });
        let arrows = self.checker.handovers.arrows.entry(self.key.clone()).or_default();
        arrows.insert((span.start, span.end), Arrow { reads, params: takes.to_vec() });
    }
}

/// Every part of a type, the type itself first.
fn visit(ty: &Type, look: &mut dyn FnMut(&Type)) {
    look(ty);
    for child in ty.children() {
        visit(child, look);
    }
}

/// The arguments of the call a value is made by, if it's a call.
fn made_by(value: &fennec_syntax::Expr) -> Vec<(u32, u32)> {
    match &value.kind {
        ExprKind::Call { args, .. } => {
            args.iter().map(|arg| (arg.value.span.start, arg.value.span.end)).collect()
        }
        _ => Vec::new(),
    }
}

/// What the call a value is made by calls, if it's a call.
fn maker(value: &fennec_syntax::Expr) -> Option<(u32, u32)> {
    match &value.kind {
        ExprKind::Call { callee, .. } => Some((callee.span.start, callee.span.end)),
        _ => None,
    }
}

/// What a constant's value is checked under, before its name.
const CONST: &str = "const ";

/// What a type's field defaults are checked under, before its name.
const FIELDS: &str = "fields of ";

/// Whether what's checked under `key` is outside any function: a constant's value, or a type's
/// field defaults and `where` rules.
pub(crate) fn outside_a_function(key: &str) -> bool {
    key.starts_with(CONST) || key.starts_with(FIELDS)
}

/// The key a constant's value is checked under.
pub(crate) fn const_key(name: &str) -> String {
    format!("{CONST}{name}")
}

/// The key a type's field defaults are checked under.
pub(crate) fn fields_key(name: &str) -> String {
    format!("{FIELDS}{name}")
}

/// Whose code a function is: a kit the program depends on, the program's own, or the standard
/// library's.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kit {
    Std,
    Own,
    Named(String),
}

/// A type's parameters as they are in one copy of a generic function.
type Given = Vec<(String, Type)>;

/// Places in the source, by where they start and end.
type Spans = BTreeSet<(u32, u32)>;

/// What a value holds, and how it's held, to say so.
#[derive(Clone, Debug, Default)]
struct Held {
    capabilities: BTreeSet<&'static str>,
    /// The type it's held in, when it isn't a capability itself.
    inside: Option<Type>,
    /// Whether it's a function, which holds what it captures.
    function: bool,
    /// Whether it's a function whose making can't be seen, which may hold anything the program's
    /// code holds.
    unseen: bool,
}

/// The capability a value of a standard library type is, by the name `kit.lock` gives it: a `File`
/// and a `Database` reach a file or storage already open, as an `Fs` reaches every file.
fn held_as(name: &str) -> Option<&'static str> {
    let found = match name {
        "Database" | "Transaction" | "PgDatabase" | "PgPool" | "PgTransaction" => "Database",
        other => other,
    };
    fennec_syntax::HOLDABLE.iter().copied().find(|holdable| *holdable == found)
}

/// Works out what the program's code hands each kit, and refuses each capability a kit would now
/// receive that `kit.lock` doesn't list for it, where it's first handed over. A module checked only
/// to work this out keeps what it found, for `fennec update` to write, and refuses nothing.
pub(crate) fn refused(checker: &mut Checker) -> Vec<Diagnostic> {
    // A program with no kit besides its own hands nothing over.
    let program = &checker.program;
    let mut names = program.functions.keys().chain(program.types.keys()).chain(program.constants.keys());
    if !names.any(|name| name.contains(KIT_MARK)) {
        return Vec::new();
    }
    let mut walk = Walk::new(checker);
    walk.run();
    let received = std::mem::take(&mut walk.received);
    if walk.checker.holds.only_worked_out {
        walk.checker.worked_out = received
            .into_iter()
            .map(|(kit, held)| {
                let held = held
                    .into_iter()
                    .map(|(capability, receipt)| (capability.to_owned(), receipt.span))
                    .collect();
                (kit, held)
            })
            .collect();
        return Vec::new();
    }
    newly_received(&walk.checker.holds, received)
}

/// One capability a kit receives where it's first handed over, and how.
#[derive(Clone, Debug)]
struct Receipt {
    span: Span,
    how: How,
}

/// How a kit receives a capability.
#[derive(Clone, Debug)]
enum How {
    /// In a value another kit's code hands it, `None` for the program's own.
    Handed { by: Option<String>, held: Held },
    /// Through its function, used as a value.
    AsValue { function: String },
    /// Through an arrow function it makes, which is called with what it takes.
    Made,
    /// Through what its code gives back and still reaches, as a `shared` value or what its source
    /// lends, which whatever's put in it comes back to: `what` is that, and `lends` says it's lent.
    PutBack { what: String, lends: bool, by: Option<String> },
    /// Anything, as the walk went past the most copies it follows, here.
    PastTheBound,
}

/// One place a kit is first handed what `kit.lock` doesn't list, and everything new it's handed there.
type Place = (Receipt, Vec<&'static str>);

/// An error for each place a kit is first handed what `kit.lock` doesn't list for it, with every
/// such capability first handed there.
fn newly_received(
    lock: &fennec_syntax::Holds,
    received: BTreeMap<String, BTreeMap<&'static str, Receipt>>,
) -> Vec<Diagnostic> {
    let accepted = &lock.accepted;
    // Each place a kit is first handed something new, with everything new first handed there.
    let mut places: BTreeMap<((u32, u32), String), Place> = BTreeMap::new();
    for (kit, held) in received {
        let listed: Vec<&str> = accepted
            .iter()
            .filter(|(had, _)| *had == kit)
            .flat_map(|(_, held)| held.iter().map(String::as_str))
            .collect();
        for (capability, receipt) in held {
            if listed.contains(&capability) {
                continue;
            }
            let place = places
                .entry(((receipt.span.start, receipt.span.end), kit.clone()))
                .or_insert_with(|| (receipt.clone(), Vec::new()));
            place.1.push(capability);
        }
    }
    let mut found: Vec<Diagnostic> = places
        .into_iter()
        .map(|((_, kit), (receipt, capabilities))| {
            let moved = lock.moved.contains(&kit);
            unaccepted((&kit, moved), &receipt, &capabilities)
        })
        .collect();
    found.sort_by(|first, second| {
        (first.span.start, &first.message).cmp(&(second.span.start, &second.message))
    });
    found
}

/// The error for a kit that would now receive `capabilities`, first handed over as `receipt` says,
/// and whether `kit.lock`'s line for it was accepted for another source. It never has a fix: what a
/// kit holds is accepted by a person, with `fennec update --accept`.
fn unaccepted((kit, moved): (&str, bool), receipt: &Receipt, capabilities: &[&'static str]) -> Diagnostic {
    let listed = listed(capabilities);
    let unlisted = "which kit.lock doesn't list for it";
    let (message, unseen) = match &receipt.how {
        How::Handed { by, held } => {
            let what = if held.unseen {
                format!(
                    "a function here whose making can't be seen, so it may hold anything the program holds: {listed}"
                )
            } else if held.function {
                format!("a function that holds {listed} here")
            } else {
                match &held.inside {
                    Some(inside) => format!("{listed}, in {}, here", with_article(&inside.to_string())),
                    None => format!("{listed} here"),
                }
            };
            let from = by.as_ref().map(|by| format!(", from `{by}`'s code")).unwrap_or_default();
            (format!("`{kit}` would now receive {what}{from}, {unlisted}"), held.unseen)
        }
        How::AsValue { function } => (
            format!(
                "`{kit}.{}` takes {listed} and is used here as a value, so `{kit}` would now receive {listed}, {unlisted}",
                fennec_syntax::without_kits(function)
            ),
            false,
        ),
        How::Made => (
            format!(
                "`{kit}` makes a function here that takes {listed}, so it would now receive {listed}, {unlisted}"
            ),
            false,
        ),
        How::PutBack { what, lends, by } => {
            let gives = if *lends { "lends" } else { "gives back" };
            let from = by.as_ref().map(|by| format!(", to `{by}`'s code")).unwrap_or_default();
            (
                format!(
                    "`{kit}` {gives} {} here{from}, which its own code still reaches, so it would now receive {listed} put in it, {unlisted}",
                    with_article(what)
                ),
                false,
            )
        }
        How::PastTheBound => (
            format!(
                "`{kit}` would now receive anything the program holds, {listed}, {unlisted}: past the copies of generic functions a program of its size can ask for, here, what's handed where can't be followed"
            ),
            false,
        ),
    };
    let accept = "a dependency receiving a capability is a change a person accepts: `fennec update --accept` shows what each kit would now hold and records it in kit.lock, to be reviewed with this change. Nothing here is fixed for you";
    let help = if unseen {
        format!(
            "write the function where it's handed over, as an arrow function or a nested `def`, and only what it reads counts. Otherwise, {accept}"
        )
    } else {
        accept.to_owned()
    };
    // What a kit holds belongs to where it comes from, not to its name.
    let help = if moved {
        format!(
            "kit.lock's line for `{kit}` was accepted for another source of it, so it holds nothing until it's accepted again. {help}"
        )
    } else {
        help
    };
    Diagnostic::new(message, receipt.span).with_kind(fennec_syntax::Kind::Receives).with_help(help)
}

/// The walk over every copy of every function the program checks.
struct Walk<'c> {
    checker: &'c mut Checker,
    handovers: Handovers,
    /// What each kit receives, by kit and capability, where it's first handed over.
    received: BTreeMap<String, BTreeMap<&'static str, Receipt>>,
    /// What each type holds, once worked out.
    held: BTreeMap<Type, BTreeSet<&'static str>>,
    /// Everything the program's code holds, once worked out: what a function whose making can't
    /// be seen may hold.
    everything: Option<BTreeSet<&'static str>>,
    /// Set while `everything` is being worked out, when a function or a type parameter in a type
    /// adds nothing to it, and what types hold isn't kept, as it's not yet whole.
    gathering: bool,
    /// The copies of functions looked at, by key and what their type parameters are.
    seen: BTreeSet<(String, Given)>,
    /// Each type's methods, by its name.
    methods: BTreeMap<String, Vec<String>>,
    /// The nested functions whose captures are being worked out, so one that calls itself ends.
    capturing: BTreeSet<String>,
    /// The constants each function, constant or type's fields read, by `const_key`, once looked for.
    constants: BTreeMap<String, Vec<String>>,
}

impl<'c> Walk<'c> {
    fn new(checker: &'c mut Checker) -> Self {
        let handovers = std::mem::take(&mut checker.handovers);
        let mut methods: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (key, entry) in &checker.program.functions {
            if let Some(owner) = &entry.owner
                && !entry.prelude
            {
                methods.entry(owner.clone()).or_default().push(key.clone());
            }
        }
        Walk {
            checker,
            handovers,
            received: BTreeMap::new(),
            held: BTreeMap::new(),
            everything: None,
            gathering: false,
            seen: BTreeSet::new(),
            methods,
            capturing: BTreeSet::new(),
            constants: BTreeMap::new(),
        }
    }

    fn run(&mut self) {
        // The program's own functions, and every method, which a value of its type may have called
        // where nothing names it, as `str` by printing it. What a dependency's function does counts
        // once something reaches it, as each copy reaches what it calls and names.
        let mut queue: Vec<(String, Given)> = Vec::new();
        for (key, entry) in &self.checker.program.functions {
            let reachable = self.kit_of(key) == Kit::Own || entry.owner.is_some();
            if !entry.prelude && reachable && !self.is_generic(key) {
                queue.push((key.clone(), Vec::new()));
            }
        }
        for test in &self.checker.program.tests {
            queue.push((crate::program::test_key(&test.name), Vec::new()));
        }
        for (name, entry) in &self.checker.program.constants {
            if !entry.prelude && kit_by_name(name) == Kit::Own {
                queue.push((const_key(name), Vec::new()));
            }
        }
        // Copies of generic functions go by the rules lowering's do (`crate::copies`): one it can't
        // make is never built, so it hands nothing over, and isn't followed. Past the backstop,
        // what's handed where can't be followed.
        let mut copies = crate::copies::Copies::default();
        let functions = self.checker.program.functions.len();
        while let Some((key, given)) = queue.pop() {
            if !given.is_empty() {
                let given_by_name = given.iter().map(|(name, ty)| (name, ty));
                if copies.too_deep(&key, given_by_name).is_some() {
                    continue;
                }
            }
            if !self.seen.insert((key.clone(), given.clone())) {
                continue;
            }
            if !given.is_empty() {
                match copies.make(&key, functions) {
                    Ok(()) => {}
                    Err(crate::copies::Refusal::TooMany { .. }) => {
                        self.past_the_bound(&key);
                        return;
                    }
                    Err(_) => continue,
                }
            }
            queue.extend(self.copy(&key, &given));
        }
    }

    /// Past the bound, what's handed where can't be followed, so every kit may receive anything the
    /// program holds, from the copy the walk stopped at. Nothing is passed over unsaid.
    fn past_the_bound(&mut self, key: &str) {
        let span = self.checker.program.functions.get(key).map(|entry| entry.def.span).unwrap_or_default();
        let everything = self.everything();
        for kit in self.kits() {
            self.receive(&kit, &everything, span, &How::PastTheBound);
        }
    }

    /// Every kit the program depends on, by name.
    fn kits(&self) -> BTreeSet<String> {
        let program = &self.checker.program;
        let kits = program.functions.keys().map(|key| self.kit_of(key));
        let types = program.types.keys().map(|name| self.kit_of_type(name));
        let constants = program.constants.keys().map(|name| self.kit_of(&const_key(name)));
        kits.chain(types)
            .chain(constants)
            .filter_map(|kit| match kit {
                Kit::Named(name) => Some(name),
                _ => None,
            })
            .collect()
    }

    /// Notes that `kit` receives each of `capabilities` at `span`, as `how` says, keeping the first
    /// place in the source for each.
    fn receive(&mut self, kit: &str, capabilities: &BTreeSet<&'static str>, span: Span, how: &How) {
        let held = self.received.entry(kit.to_owned()).or_default();
        for capability in capabilities {
            let receipt = Receipt { span, how: how.clone() };
            match held.get(capability) {
                Some(had) if (had.span.start, had.span.end) <= (span.start, span.end) => {}
                _ => {
                    held.insert(capability, receipt);
                }
            }
        }
    }

    /// Whether a function has type parameters of its own, or from the function or type it's in.
    fn is_generic(&self, key: &str) -> bool {
        let Some(entry) = self.checker.program.functions.get(key) else { return false };
        !entry.def.generics.is_empty()
            || !entry.inherited.is_empty()
            || !entry.extension.is_empty()
            || entry
                .owner
                .as_deref()
                .and_then(|owner| self.checker.program.type_info(owner))
                .is_some_and(|info| !info.def.generics.is_empty())
    }

    /// Looks at one copy of a function, giving back the copies of generic functions it calls.
    fn copy(&mut self, key: &str, given: &Given) -> Vec<(String, Given)> {
        let from = self.kit_of(key);
        let mut copies = Vec::new();
        let calls = self.handovers.handed.get(key).cloned().unwrap_or_default();
        for ((span, _), handed) in &calls {
            let span = Span { start: span.0, end: span.1 };
            if matches!(handed.to, To::Into(_) | To::Lent(..)) {
                self.written((key, given), &from, handed);
                continue;
            }
            // What's built has what its fields default to, an arrow function among them.
            if let To::Type(name) = &handed.to {
                let args = match self.type_at(key, given, span) {
                    Some(Type::Generic(_, args)) => args,
                    _ => Vec::new(),
                };
                copies.push((fields_key(name), self.type_given(name, args)));
            }
            for (to, callee) in self.receivers(key, given, handed) {
                if let Kit::Named(to) = &to
                    && from != Kit::Named(to.clone())
                {
                    for value in &handed.values {
                        self.hand_over((key, given), (&from, to), value);
                    }
                    self.given_back((key, given), (&from, to), span);
                }
                if let Some(callee) = callee {
                    let given = if self.is_generic(&callee) {
                        self.given_to(key, given, span, &callee, handed)
                    } else {
                        Vec::new()
                    };
                    copies.push((callee, given));
                }
            }
        }
        copies.extend(self.generic_methods(key, given));
        if let Kit::Named(kit) = &from {
            self.arrows_made(key, given, &kit.clone());
        }
        self.functions_as_values(key, given);
        copies.extend(self.named_functions(key, given));
        copies.extend(self.constants_read(key).into_iter().map(|constant| (constant, Vec::new())));
        copies
    }

    /// The constants a function, another constant or a type's fields read, by `const_key`: what one
    /// makes, as an arrow function, is there for whoever reads it.
    fn constants_read(&mut self, key: &str) -> Vec<String> {
        if let Some(found) = self.constants.get(key) {
            return found.clone();
        }
        let mut found = BTreeSet::new();
        let constants = &self.checker.program.constants;
        self.look_in(key, &mut |expr| {
            if let ExprKind::Name(name) = &expr.kind
                && constants.get(name).is_some_and(|entry| !entry.prelude)
            {
                found.insert(const_key(name));
            }
        });
        let found: Vec<String> = found.into_iter().collect();
        self.constants.insert(key.to_owned(), found.clone());
        found
    }

    /// Calls `look` on every expression written in a function, a test, a constant's value or a
    /// type's field defaults, by its key.
    fn look_in(&self, key: &str, look: &mut dyn FnMut(&fennec_syntax::Expr)) {
        let program = &self.checker.program;
        if let Some(entry) = program.functions.get(key) {
            fennec_syntax::read::in_function(&entry.def, look);
        } else if let Some(test) = program.test(key) {
            fennec_syntax::read::in_stmts(&test.body, look);
        } else if let Some(entry) = key.strip_prefix(CONST).and_then(|name| program.constants.get(name)) {
            fennec_syntax::read::in_expr(&entry.value, look);
        } else if let Some(info) = key.strip_prefix(FIELDS).and_then(|name| program.type_info(name)) {
            let cases = info.def.cases.iter().flat_map(|case| &case.fields);
            for default in info.def.fields.iter().chain(cases).filter_map(|field| field.default.as_ref()) {
                fennec_syntax::read::in_expr(default, look);
            }
        }
    }

    /// A type's parameters, as `args` gives them.
    fn type_given(&self, name: &str, args: Vec<Type>) -> Given {
        let Some(info) = self.checker.program.type_info(name) else { return Vec::new() };
        info.def.generics.iter().map(|generic| generic.name.clone()).zip(args).collect()
    }

    /// The copies of the methods of each generic type of a kit's that a copy of a function has a
    /// value of, as the value has its parameters: the standard library's code may call one where
    /// nothing names it, as printing a value calls its `str`.
    fn generic_methods(&self, key: &str, given: &Given) -> Vec<(String, Given)> {
        let Some(body) = self.checker.typed.get(key) else { return Vec::new() };
        let mut made: BTreeSet<(String, Vec<Type>)> = BTreeSet::new();
        for (_, ty) in body.exprs() {
            let mut look = |part: &Type| {
                if let Type::Generic(name, args) = part
                    && self.methods.contains_key(name)
                {
                    made.insert((name.clone(), args.clone()));
                }
            };
            // A type with nothing left to settle, in a copy given no types, is looked at as it is:
            // settling and filling it in would only make the same type again.
            if given.is_empty() && !ty.has_var() {
                visit(ty, &mut look);
            } else {
                visit(&self.checker.settled(ty).substitute(given), &mut look);
            }
        }
        let mut copies = Vec::new();
        for (name, args) in made {
            let given = self.type_given(&name, args);
            for method in self.methods.get(&name).into_iter().flatten() {
                copies.push((method.clone(), given.clone()));
            }
        }
        copies
    }

    /// What a write into a place, or a place lent with `ref`, gives each kit whose value the place
    /// is in.
    fn written(&mut self, (key, given): (&str, &Given), from: &Kit, handed: &Handed) {
        let (places, lent_to) = match &handed.to {
            To::Into(places) => (places, None),
            To::Lent(places, callee) => (places, Some(callee.clone())),
            _ => return,
        };
        let mut kits = BTreeSet::new();
        for place in places {
            let at = Span { start: place.0, end: place.1 };
            if let Some(ty) = self.type_at(key, given, at)
                && let Some(name) = ty.type_name()
                && let Kit::Named(kit) = self.kit_of_type(name)
            {
                kits.insert(kit);
            }
        }
        for kit in kits {
            if *from == Kit::Named(kit.clone()) {
                continue;
            }
            match &lent_to {
                // The kit's own code writing into its own value hands it nothing new.
                Some(callee) if self.kit_of(callee) == Kit::Named(kit.clone()) => {}
                Some(_) => {
                    for value in &handed.values {
                        let ty = self.type_at(key, given, value.span).unwrap_or(Type::Unknown);
                        let held = self.type_held(&ty);
                        let by = match from {
                            Kit::Named(by) => Some(by.clone()),
                            _ => None,
                        };
                        let capabilities = held.capabilities.clone();
                        self.receive(&kit, &capabilities, value.span, &How::Handed { by, held });
                    }
                }
                None => {
                    for value in &handed.values {
                        self.hand_over((key, given), (from, &kit), value);
                    }
                }
            }
        }
    }

    /// The copies of the functions a function names as values, which whatever's handed them can
    /// call: a nested one with the type parameters of the copy it's in.
    fn named_functions(&self, key: &str, given: &Given) -> Vec<(String, Given)> {
        let Some(body) = self.checker.typed.get(key) else { return Vec::new() };
        let named: BTreeSet<&String> = body
            .exprs()
            .filter_map(|(_, ty)| match ty {
                Type::Function(function) => Some(function),
                _ => None,
            })
            .collect();
        named
            .into_iter()
            .filter_map(|function| {
                let entry = self.checker.program.functions.get(function)?;
                // One with type parameters of its own is reached by its calls, which say what they are.
                let own_generics = !entry.def.generics.is_empty() || !entry.extension.is_empty();
                let owner_generic = entry
                    .owner
                    .as_deref()
                    .and_then(|owner| self.checker.program.type_info(owner))
                    .is_some_and(|info| !info.def.generics.is_empty());
                if entry.prelude || own_generics || owner_generic {
                    return None;
                }
                let inherited = given
                    .iter()
                    .filter(|(name, _)| entry.inherited.iter().any(|generic| &generic.name == name));
                Some((function.clone(), inherited.cloned().collect()))
            })
            .collect()
    }

    /// Whose code a call or build hands its values to, and the function called, when it's one. A
    /// method of a type parameter is the method of each member of a union it may be, and when
    /// what it's called on can't be told, it may be any kit's.
    fn receivers(&mut self, key: &str, given: &Given, handed: &Handed) -> Vec<(Kit, Option<String>)> {
        match &handed.to {
            To::Function(callee) => vec![(self.kit_of(callee), Some(callee.clone()))],
            To::Type(name) => vec![(self.kit_of_type(name), None)],
            To::Into(_) | To::Lent(..) => Vec::new(),
            To::Interface(method) => {
                let ty = handed.values.first().and_then(|object| self.value_type(key, given, object));
                let mut found = Vec::new();
                let mut owners = vec![ty.unwrap_or(Type::Unknown)];
                while let Some(ty) = owners.pop() {
                    match ty {
                        Type::Union(members) => owners.extend(members),
                        Type::Param(_) | Type::Unknown => {
                            found.extend(self.kits().into_iter().map(|kit| (Kit::Named(kit), None)));
                        }
                        ty => match ty.type_name() {
                            Some(owner) => {
                                let callee = format!("{owner}.{method}");
                                let kit = self.kit_of_type(owner);
                                let known = self.checker.program.functions.contains_key(&callee);
                                found.push((kit, known.then_some(callee)));
                            }
                            // A method of a type of the language's own is the standard library's.
                            None => found.push((Kit::Std, None)),
                        },
                    }
                }
                found
            }
        }
    }

    /// The types a generic function's parameters are where it's called, in this copy of its caller.
    fn given_to(&mut self, key: &str, given: &Given, span: Span, callee: &str, handed: &Handed) -> Given {
        let mut chosen: Given = Vec::new();
        if let Some(entry) = self.checker.program.functions.get(callee)
            && let Some(call) = self.checker.generic_calls.get(&(span.start, span.end))
        {
            // Its parameters in the order a call chooses them: the type's, the function's it's in,
            // then its own.
            let names = self.checker.program.generics_of(entry).into_iter().map(|generic| generic.name);
            chosen.extend(names.zip(call.types.iter().map(|ty| self.checker.settled(ty).substitute(given))));
        }
        // A method of a generic type has the type's parameters as the value it's called on has them.
        let owner = self.checker.program.functions.get(callee).and_then(|entry| entry.owner.clone());
        if let (Some(owner), Some(object)) = (owner, handed.values.first())
            && let Some(Type::Generic(_, args)) = self.type_at(key, given, object.span)
            && let Some(info) = self.checker.program.type_info(&owner)
        {
            chosen.extend(info.def.generics.iter().map(|generic| generic.name.clone()).zip(args));
        }
        // A nested function has the type parameters of the function it's in.
        if let Some(entry) = self.checker.program.functions.get(callee)
            && !entry.inherited.is_empty()
        {
            chosen.extend(
                given
                    .iter()
                    .filter(|(name, _)| entry.inherited.iter().any(|generic| &generic.name == name))
                    .cloned(),
            );
        }
        chosen
    }

    /// A value's type, as it is in this copy of the function it's in.
    fn type_at(&self, key: &str, given: &Given, span: Span) -> Option<Type> {
        let ty = self.checker.typed.get(key)?.expr(span)?;
        Some(self.checker.settled(ty).substitute(given))
    }

    /// Refuses a value handed from one kit's code to another's that holds what the line for it
    /// Notes what a value handed from one kit's code to another's gives the kit it's handed to.
    fn hand_over(&mut self, (key, given): (&str, &Given), (from, to): (&Kit, &str), value: &Value) {
        let held = match self.value_type(key, given, value) {
            // A value of the kit's own type was handed to it when it was built, from wherever that was.
            Some(ty)
                if ty.type_name().is_some_and(|name| self.kit_of_type(name) == Kit::Named(to.to_owned())) =>
            {
                return;
            }
            Some(ty) => self.value_held((key, given), &ty, value),
            // A value whose type can't be found may hold anything.
            None => Held { capabilities: self.everything(), unseen: true, ..Held::default() },
        };
        let by = match from {
            Kit::Named(by) => Some(by.clone()),
            _ => None,
        };
        let capabilities = held.capabilities.clone();
        self.receive(to, &capabilities, value.span, &How::Handed { by, held });
    }

    /// What a call into another kit's code gives back that the kit's own code still reaches
    /// afterwards: a `shared` value, a channel's end it can receive from, a pool, or what its
    /// source lends, which it has again once the block ends. Whatever the caller puts in one, the
    /// kit receives, so it receives everything one can hold, as a place lent with `ref` gives
    /// what its type can hold.
    fn given_back(&mut self, (key, given): (&str, &Given), (from, to): (&Kit, &str), span: Span) {
        let Some(returned) = self.type_at(key, given, span) else { return };
        let Some((what, capabilities)) = self.put_back(&returned, &mut BTreeSet::new()) else { return };
        if capabilities.is_empty() {
            return;
        }
        let lends = crate::lend::lent(&what).is_some();
        let what = crate::lend::lent(&what).cloned().unwrap_or(what).to_string();
        let by = match from {
            Kit::Named(by) => Some(by.clone()),
            _ => None,
        };
        self.receive(to, &capabilities, span, &How::PutBack { what, lends, by });
    }

    /// The first value in a type that whoever gave it still reaches, with every capability any
    /// such value in it can hold: what a source lends, a `shared` value, a channel's end that
    /// can be sent on, and a pool or what it lends. A function's is what it gives back, as
    /// calling it later can give one; what it's handed is counted where it's made. `seen` holds the
    /// types looked at, each once: another place holding one adds nothing.
    fn put_back(&mut self, ty: &Type, seen: &mut BTreeSet<Type>) -> Option<(Type, BTreeSet<&'static str>)> {
        let ty = self.checker.settled(ty);
        if !seen.insert(ty.clone()) {
            return None;
        }
        // std's `shared` declarations, as `Connection`, hold nothing a caller puts in: one given
        // back is a capability the kit was handed, counted where it was handed over.
        let reached = match &ty {
            Type::Generic(name, args) if reached_again(name, self.checker.program.type_info(name)) => {
                args.first().cloned()
            }
            _ => None,
        };
        if let Some(reached) = reached {
            let capabilities = self.capabilities_in(&reached, &mut BTreeSet::new());
            return Some((ty, capabilities));
        }
        let mut parts: Vec<Type> = match &ty {
            Type::Arrow(_, returns) => vec![returns.as_ref().clone()],
            other => self.checker.held_in(other).into_iter().cloned().collect(),
        };
        if let Type::Named(name) | Type::Generic(name, _) = &ty
            && let Some(info) = self.checker.program.type_info(name)
        {
            let def = info.def.clone();
            let args = match &ty {
                Type::Generic(_, args) => args.clone(),
                _ => Vec::new(),
            };
            let given: Given = def.generics.iter().map(|generic| generic.name.clone()).zip(args).collect();
            let fields: Vec<(Option<String>, String)> = def
                .fields
                .iter()
                .map(|field| (None, field.name.clone()))
                .chain(def.cases.iter().flat_map(|case| {
                    case.fields.iter().map(|field| (Some(case.name.clone()), field.name.clone()))
                }))
                .collect();
            for (case, field) in fields {
                parts.push(self.checker.field_type(name, case.as_deref(), &field).substitute(&given));
            }
        }
        let mut found: Option<(Type, BTreeSet<&'static str>)> = None;
        for part in parts {
            if let Some((what, capabilities)) = self.put_back(&part, seen) {
                match &mut found {
                    Some((_, had)) => had.extend(capabilities),
                    None => found = Some((what, capabilities)),
                }
            }
        }
        found
    }

    /// A value's type, as this copy of the function it's in has it.
    fn value_type(&self, key: &str, given: &Given, value: &Value) -> Option<Type> {
        match &value.ty {
            Some(ty) => Some(self.checker.settled(ty).substitute(given)),
            None => self.type_at(key, given, value.span),
        }
    }

    /// What a function's parameters take, which whoever calls it hands it. A function or an
    /// iterator it takes may hold anything the program holds: whoever calls it can't be seen.
    fn taken(&mut self, params: &[Type], given: &Given) -> BTreeSet<&'static str> {
        let mut takes = BTreeSet::new();
        for param in params {
            let param = self.checker.settled(param).substitute(given);
            takes.extend(self.type_held(&param).capabilities);
        }
        takes
    }

    /// Notes what each arrow function a kit makes takes, which the kit receives: whatever it's
    /// handed to calls it with that.
    fn arrows_made(&mut self, key: &str, given: &Given, kit: &str) {
        let arrows = self.handovers.arrows.get(key).cloned().unwrap_or_default();
        for (span, arrow) in arrows {
            let takes = self.taken(&arrow.params, given);
            self.receive(kit, &takes, Span { start: span.0, end: span.1 }, &How::Made);
        }
    }

    /// Notes what each kit's function used as a value, not called, takes, which that kit receives:
    /// whoever holds it can call it with that, its own kit's code handing it out included.
    fn functions_as_values(&mut self, key: &str, given: &Given) {
        let Some(body) = self.checker.typed.get(key) else { return };
        // With no value typed a function, there's nothing to note: where it calls and names would
        // be found for nothing.
        if !body.exprs().any(|(_, ty)| matches!(ty, Type::Function(_))) {
            return;
        }
        let (called, naming) = self.function_names(key);
        let named: Vec<(Span, String)> = body
            .exprs()
            .filter(|(span, _)| {
                let at = (span.start, span.end);
                !called.contains(&at) && naming.contains(&at)
            })
            .filter_map(|(span, ty)| match ty {
                Type::Function(function) => Some((span, function.clone())),
                _ => None,
            })
            .collect();
        for (span, function) in named {
            let Kit::Named(to) = self.kit_of(&function) else { continue };
            let Some(signature) = self.checker.signature(&function) else { continue };
            let params: Vec<Type> = signature.params.into_iter().map(|param| param.ty).collect();
            let takes = self.taken(&params, given);
            self.receive(&to, &takes, span, &How::AsValue { function });
        }
    }

    /// The spans of what's called in a function, and of each name written there that names a
    /// function, rather than a local holding one.
    fn function_names(&self, key: &str) -> (Spans, Spans) {
        let mut spans = BTreeSet::new();
        let mut naming = BTreeSet::new();
        let mut look = |expr: &fennec_syntax::Expr| {
            if let ExprKind::Call { callee, .. } = &expr.kind {
                spans.insert((callee.span.start, callee.span.end));
                if let ExprKind::Index { object, .. } = &callee.kind {
                    spans.insert((object.span.start, object.span.end));
                }
            }
            // A name of a function, or of a nested `def` by its own short name: what's typed a
            // function where it's read.
            if let ExprKind::Name(_) = &expr.kind {
                naming.insert((expr.span.start, expr.span.end));
            }
        };
        self.look_in(key, &mut look);
        (spans, naming)
    }

    /// What a value of type `ty` holds: for an arrow function, what it reads from around it; for
    /// an iterator a generator call made right there, what the call was given. Any other function
    /// or iterator may hold anything the program holds.
    fn value_held(&mut self, (key, given): (&str, &Given), ty: &Type, value: &Value) -> Held {
        match ty {
            Type::Arrow(..) => {
                let made = value.arrow.and_then(|arrow| self.handovers.arrows.get(key)?.get(&arrow).cloned());
                let mut held = match made {
                    Some(made) => {
                        let mut held = Held::default();
                        for read in &made.reads {
                            if let Some(read) = self.type_at(key, given, *read) {
                                let captured = self.value_held((key, given), &read, &Value::of(read.clone()));
                                held.capabilities.extend(captured.capabilities);
                            }
                        }
                        held
                    }
                    None => Held { capabilities: self.everything(), unseen: true, ..Held::default() },
                };
                held.function = true;
                held
            }
            Type::Function(function) => {
                let mut held = Held { capabilities: self.captured_by(function), ..Held::default() };
                held.function = true;
                held
            }
            Type::Iterator(..) if value.ty.is_none() && self.made_at_top(key, given, value) => {
                let mut held = Held { function: true, ..Held::default() };
                for given_to in &value.made_by {
                    let at = Span { start: given_to.0, end: given_to.1 };
                    if let Some(arg) = self.type_at(key, given, at) {
                        held.capabilities.extend(
                            self.value_held((key, given), &arg, &Value::of(arg.clone())).capabilities,
                        );
                    }
                }
                held
            }
            Type::Iterator(..) => Held { capabilities: self.everything(), unseen: true, ..Held::default() },
            other => self.type_held(other),
        }
    }

    /// Whether an iterator is made right there by a call to a function at the top of a file, which
    /// holds only what the call gives it. A method's or a nested function's may hold anything.
    fn made_at_top(&self, key: &str, given: &Given, value: &Value) -> bool {
        let Some(maker) = value.maker else { return false };
        let Some(Type::Function(function)) = self.type_at(key, given, Span { start: maker.0, end: maker.1 })
        else {
            return false;
        };
        self.checker.program.functions.get(&function).is_some_and(|entry| entry.owner.is_none())
            && self.checker.outermost(&function) == function
    }

    /// What a named function captures: nothing for one at the top of a file, and for a nested
    /// `def`, what it reads that isn't its own.
    fn captured_by(&mut self, function: &str) -> BTreeSet<&'static str> {
        let nested = self.checker.program.functions.get(function).is_some_and(|entry| entry.owner.is_none())
            && self.checker.outermost(function) != function;
        // One at the top of a file captures nothing; one already being looked at, as a function
        // that calls itself, adds nothing more.
        if !nested || !self.capturing.insert(function.to_owned()) {
            return BTreeSet::new();
        }
        let held = self.captures_of(function);
        self.capturing.remove(function);
        held
    }

    fn captures_of(&mut self, function: &str) -> BTreeSet<&'static str> {
        let Some(body) = self.checker.typed.get(function) else { return BTreeSet::new() };
        let own: BTreeSet<&str> = body.names().map(|(_, name, _)| name).collect();
        let Some(entry) = self.checker.program.functions.get(function) else { return BTreeSet::new() };
        let mut reads = Vec::new();
        fennec_syntax::read::in_function(&entry.def, &mut |expr| {
            if let ExprKind::Name(name) = &expr.kind
                && !own.contains(name.as_str())
                && !entry.def.params.iter().any(|param| &param.name == name)
            {
                reads.push(expr.span);
            }
        });
        let types: Vec<Type> = reads.iter().filter_map(|span| body.expr(*span).cloned()).collect();
        let mut held = BTreeSet::new();
        for ty in types {
            let ty = self.checker.settled(&ty);
            held.extend(self.value_held((function, &Vec::new()), &ty, &Value::of(ty.clone())).capabilities);
        }
        held
    }

    /// Everything the program's code holds: what a function whose making can't be seen may hold.
    fn everything(&mut self) -> BTreeSet<&'static str> {
        if let Some(everything) = &self.everything {
            return everything.clone();
        }
        if self.gathering {
            return BTreeSet::new();
        }
        self.gathering = true;
        let types: BTreeSet<Type> = self
            .checker
            .typed
            .iter()
            .filter(|(key, _)| self.checker.program.functions.get(*key).is_none_or(|entry| !entry.prelude))
            .flat_map(|(_, body)| body.exprs().map(|(_, ty)| self.checker.settled(ty)))
            .filter(|ty| !matches!(ty, Type::Arrow(..)))
            .collect();
        let mut everything = BTreeSet::new();
        for ty in types {
            everything.extend(self.type_held(&ty).capabilities);
        }
        self.gathering = false;
        self.everything = Some(everything.clone());
        everything
    }

    /// What a value of a type holds, in it or anything inside it: its fields, its cases' fields,
    /// the types it's given, and what a function in it may hold.
    fn type_held(&mut self, ty: &Type) -> Held {
        let capabilities = self.capabilities_in(ty, &mut BTreeSet::new());
        let inside = ty.type_name().is_none_or(|name| held_as(name).is_none()).then(|| ty.clone());
        Held { capabilities, inside, ..Held::default() }
    }

    /// `type_held`'s capabilities. `seen` holds the types looked at, each once: another place
    /// holding one adds nothing.
    fn capabilities_in(&mut self, ty: &Type, seen: &mut BTreeSet<Type>) -> BTreeSet<&'static str> {
        if let Some(held) = self.held.get(ty) {
            return held.clone();
        }
        let mut held = BTreeSet::new();
        let outermost = seen.is_empty();
        if !seen.insert(ty.clone()) {
            return held;
        }
        match ty {
            Type::Named(name) | Type::Generic(name, _) if held_as(name).is_some() => {
                held.extend(held_as(name));
            }
            // A function or an iterator inside a value may hold anything: what it captures can't be
            // seen from here. A named one holds what it captures. A type parameter left unknown
            // may be anything the program holds too.
            Type::Arrow(..) | Type::Iterator(..) | Type::Param(_) => held.extend(self.everything()),
            Type::Function(function) => {
                let function = function.clone();
                held.extend(self.captured_by(&function));
            }
            // A failure from one of several holds what each of its errors does.
            Type::Errors(names) => {
                for name in names.clone() {
                    held.extend(self.capabilities_in(&Type::named(&name), seen));
                }
            }
            _ => {}
        }
        for child in self.checker.held_in(ty) {
            if !matches!(ty, Type::Arrow(..)) {
                held.extend(self.capabilities_in(&child.clone(), seen));
            }
        }
        if let Type::Named(name) | Type::Generic(name, _) = ty
            && let Some(info) = self.checker.program.type_info(name)
        {
            let def = info.def.clone();
            // A field typed by the type's own parameter holds what it's given: what `ty` says.
            let args = match ty {
                Type::Generic(_, args) => args.clone(),
                _ => Vec::new(),
            };
            let given: Given = def.generics.iter().map(|generic| generic.name.clone()).zip(args).collect();
            let fields: Vec<(Option<String>, String)> = def
                .fields
                .iter()
                .map(|field| (None, field.name.clone()))
                .chain(def.cases.iter().flat_map(|case| {
                    case.fields.iter().map(|field| (Some(case.name.clone()), field.name.clone()))
                }))
                .collect();
            for (case, field) in fields {
                let field = self.checker.field_type(name, case.as_deref(), &field).substitute(&given);
                // Its own parameters are what `ty` gives them, which the children have already.
                if !matches!(field, Type::Param(_)) {
                    held.extend(self.capabilities_in(&field, seen));
                }
            }
        }
        if outermost && !self.gathering {
            self.held.insert(ty.clone(), held.clone());
        }
        held
    }

    /// Whose code a function is, by its key, or a constant's value or a type's field defaults, by
    /// theirs.
    fn kit_of(&self, key: &str) -> Kit {
        if key.starts_with("test \"") {
            return Kit::Own;
        }
        if let Some(name) = key.strip_prefix(CONST) {
            let library = self.checker.program.constants.get(name).is_none_or(|entry| entry.prelude);
            return if library { Kit::Std } else { kit_by_name(name) };
        }
        if let Some(name) = key.strip_prefix(FIELDS) {
            return self.kit_of_type(name);
        }
        if self.checker.program.functions.get(key).is_some_and(|entry| entry.prelude) {
            return Kit::Std;
        }
        kit_by_name(key)
    }

    /// Whose code a type is, by its name.
    fn kit_of_type(&self, name: &str) -> Kit {
        if self.checker.program.type_info(name).is_none_or(|info| info.prelude) {
            return Kit::Std;
        }
        kit_by_name(name)
    }
}

/// The kit a name in the merged program belongs to: the part before its kit's mark, or the
/// program's own when it has none.
/// Whether a value of a type of this name is still reached by whoever gave it: what a source
/// lends and a `shared` value, and the standard library's channel ends that can be sent on, a
/// pool, and what a pool lends. Values of other types are copies.
fn reached_again(name: &str, info: Option<&crate::program::TypeInfo>) -> bool {
    match name {
        crate::lend::WITH | crate::lock::SHARED => true,
        "Channel" | "Sender" | "Pool" | "Borrowed" => info.is_some_and(|info| info.prelude),
        _ => false,
    }
}

fn kit_by_name(name: &str) -> Kit {
    match name.split_once(KIT_MARK) {
        Some((kit, _)) if !kit.is_empty() && kit.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
            Kit::Named(kit.to_owned())
        }
        _ => Kit::Own,
    }
}

/// Capabilities as a message lists them: "an `Fs`", "a `Clock` and an `Fs`".
fn listed(capabilities: &[&'static str]) -> String {
    let each: Vec<String> = capabilities.iter().map(|capability| with_article(capability)).collect();
    joined(&each)
}

/// A name in backticks, after "a" or "an" as it's said: "an `Fs`", "a `File`", "an `Env`", "a
/// `Unit`".
fn with_article(name: &str) -> String {
    // `Fs` is said letter by letter, "eff-ess".
    let said_with_a_vowel = name.starts_with("Fs") || crate::types::starts_with_a_vowel_sound(name);
    format!("{} `{name}`", if said_with_a_vowel { "an" } else { "a" })
}

/// Items as a sentence lists them: "a, b and c".
pub(crate) fn joined(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod said_with {
    use super::with_article;

    /// A capability or type in a kit's message takes the article it's said with: `Fs` is said
    /// letter by letter, and `Unit` starts with "you".
    #[test]
    fn a_name_in_backticks_takes_the_article_it_is_said_with() {
        let cases = [
            ("Fs", "an `Fs`"),
            ("Env", "an `Env`"),
            ("File", "a `File`"),
            ("Unit", "a `Unit`"),
            ("Owl", "an `Owl`"),
        ];
        for (name, said) in cases {
            assert_eq!(with_article(name), said);
        }
    }
}
