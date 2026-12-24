//! Nothing may wait inside a lock: a task that pauses while holding one stops every other task
//! that wants it, and two can stop each other for good. A lock body is checked for what it calls
//! directly, and each function for what it waits on: network calls, sleeping, channels, a
//! `parallel`. Once every function is checked, the waits are followed up the call graph across
//! the whole program, so a call inside a lock to something that waits however many calls down
//! is refused where the lock is.
//!
//! Locks are followed the same way: one lock is never taken inside another, so a call inside a
//! lock to something that takes one, however many calls down, is refused too, and two tasks can't
//! each hold a lock the other wants.

use std::collections::{BTreeMap, BTreeSet};

use fennec_syntax::{CompKind, Diagnostic, Expr, ExprKind, Span};

use crate::checker::Checker;
use crate::function::{FnCx, Origin};
use crate::types::Type;

/// What a function waits on that calls a function value it can't follow: one held in a list or a
/// field, say, which could be any function at all.
const UNFOLLOWED: &str = "a function value that can't be followed";

/// What to do instead, on every message about a lock taken inside another.
const TOGETHER: &str =
    "take them in one `lock`, like `lock ref a, ref b:`, so they can't be taken in opposite orders";

/// What a function that shows a `shared` value takes, as a message says it.
const SHOWN: &str = "the lock of a `shared` value it shows";

/// What to do instead of taking the lock `what` inside another.
fn instead_of_taking(what: &str) -> &'static str {
    if what == SHOWN {
        "a `shared` value is shown under its lock, which a lock body can't take again: show it after the block, or show what the lock's name holds"
    } else {
        TOGETHER
    }
}

/// What to do instead, on every message about waiting inside a lock.
const WAIT_FIRST: &str = "do the waiting first, then take the lock: a task that waits while it holds one stops every task that wants it";

/// A call made inside a lock body, to be judged once every function is checked.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LockCall {
    /// The function called, or `*.method` for an interface's method, any type's.
    callee: String,
    /// How the call is written, for its message.
    name: String,
    span: Span,
    /// The lock held, as a message says it: "while `x` is locked".
    held: String,
}

/// What's followed through function values. A function that calls one of its function parameters
/// waits on whatever it's given, so what each call passes for that parameter is judged where it's
/// passed: an arrow function by what its body waits on, a named function by what it calls, and a
/// parameter of the caller's as that function's parameter, called the same way.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Values {
    /// Each function parameter a function calls, by the function's key and the parameter's name,
    /// with the lock held where it's called inside one.
    called: Vec<(String, String, Option<String>)>,
    /// What's passed for a function parameter, at each call.
    passed: Vec<Passed>,
    /// What each arrow function waits on itself, by span, and each generator a name or a parameter
    /// holds (see `Making`). So with `calls` below.
    waits: BTreeMap<(u32, u32), String>,
    /// The functions each arrow function calls, by span. `None` stands for a function value
    /// whose function can't be known.
    calls: BTreeMap<(u32, u32), BTreeSet<Option<String>>>,
    /// What each arrow function locks itself, by span.
    pub(crate) locks: BTreeMap<(u32, u32), String>,
    /// Each call inside a lock to an arrow function a local name holds, and each read there of a
    /// generator one holds: its span, what happens to the name, as "`go` is called", where, and
    /// the lock held.
    local_calls: Vec<((u32, u32), String, Span, String)>,
    /// Each function parameter a nested function calls, captured from the function it's in: the
    /// nested function's key, then the parameter's, by its function's key and its name. Calling
    /// the nested function inside a lock, or one inside the same function that calls it, calls
    /// the parameter inside it.
    through: Vec<(String, ParamKey)>,
    /// Each arrow function a nested function reads from around it, by the nested function's key
    /// and the arrow's span: the nested function does what the arrow's own body does, and calls
    /// each parameter the arrow hands on to one that calls it.
    pub(crate) captured_arrows: Vec<(String, (u32, u32))>,
    /// Each type parameter whose value a function shows, by the function's key and the parameter's
    /// name, with the lock held where it's shown inside one: a call that gives it a type holding a
    /// `shared` value takes that value's lock.
    shown: Vec<(String, String, Option<String>)>,
}

impl Values {
    /// A parameter of `owner`'s that the nested function `nested` reads: it's called through the
    /// nested function, wherever that's called.
    pub(crate) fn note_captured_param(&mut self, nested: &str, owner: String, name: &str) {
        self.through.push((nested.to_owned(), (owner.clone(), name.to_owned())));
        self.called.push((owner, name.to_owned(), None));
    }
}

impl Values {
    /// Adds what one function's check followed.
    pub(crate) fn add(&mut self, other: &Values) {
        // Named in full, so a field added to `Values` can't be left out of what's carried over.
        let Values { called, passed, waits, calls, locks, local_calls, through, captured_arrows, shown } =
            other;
        self.called.extend(called.iter().cloned());
        self.passed.extend(passed.iter().cloned());
        self.waits.extend(waits.clone());
        for (at, calls) in calls {
            self.calls.entry(*at).or_default().extend(calls.iter().cloned());
        }
        self.locks.extend(locks.clone());
        self.local_calls.extend(local_calls.iter().cloned());
        self.through.extend(through.iter().cloned());
        self.captured_arrows.extend(captured_arrows.iter().cloned());
        self.shown.extend(shown.iter().cloned());
    }
}

/// A function's parameter, by the function's key and the parameter's name.
type ParamKey = (String, String);

/// A function value passed for a function parameter.
#[derive(Clone, Debug, PartialEq)]
struct Passed {
    /// The function called, by key, and its name and the parameter's, for messages.
    callee: String,
    name: String,
    param: String,
    /// What the function does with it, for messages: "calls" or "loops over".
    does: &'static str,
    given: Given,
    span: Span,
    /// The lock held where the call is, as a message says it.
    held: Option<String>,
}

impl Passed {
    /// What's done with it while the lock `held` is, as a message starts.
    fn said(&self, held: &str) -> String {
        format!("`{}` {} `{}` {held}, and ", self.name, self.does, self.param)
    }
}

/// What a function value passed is.
#[derive(Clone, Debug, PartialEq)]
enum Given {
    /// An arrow function, by span, and whether it's written right there, where it was checked as
    /// running under the lock held there.
    Arrow((u32, u32), bool),
    Function(String),
    /// The caller's own parameter, by the caller's key and the parameter's name.
    Param(String, String),
    Unknown,
}

/// A call or a generator expression whose generator does nothing until it's looped over. What it
/// does then is kept in `Values` by its span, as what an arrow function does is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Making {
    /// The whole value's span.
    key: (u32, u32),
    runs: Runs,
}

/// What of a `Making` runs later.
#[derive(Clone, Copy, Debug)]
enum Runs {
    /// A call itself, or a name read that holds a generator, but not the call's arguments, which
    /// are worked out when it's made.
    At(Span),
    /// A generator expression, but for what it loops over.
    Within(Span, Span),
}

impl Making {
    /// What `value` may make a generator with, when it's a call or a generator expression. One of
    /// those runs what it loops over too, when that's a generator.
    pub(crate) fn of(value: &Expr) -> Vec<Making> {
        let mut makings = Vec::new();
        let (mut looped, key) = (value, key_of(value));
        loop {
            match &looped.kind {
                ExprKind::Try { value, .. } => looped = value,
                ExprKind::Comprehension { kind: CompKind::Generator, iter, .. } => {
                    makings.push(Making { key, runs: Runs::Within(looped.span, iter.span) });
                    looped = iter;
                }
                ExprKind::Call { .. } | ExprKind::Name(_) => {
                    makings.push(Making { key, runs: Runs::At(looped.span) });
                    return makings;
                }
                _ => return makings,
            }
        }
    }

    /// Whether what's written at `span` runs when the generator is looped over.
    fn runs(self, span: Span) -> bool {
        let within = |outer: Span| outer.start <= span.start && span.end <= outer.end;
        match self.runs {
            Runs::At(at) => span == at,
            Runs::Within(whole, first) => within(whole) && !within(first),
        }
    }
}

/// What a generator that `value` makes is kept by, whatever `?` passes up from making it.
fn key_of(value: &Expr) -> (u32, u32) {
    match &value.kind {
        ExprKind::Try { value, .. } => key_of(value),
        _ => (value.span.start, value.span.end),
    }
}

impl crate::checker::HoldsSpan for LockCall {
    fn holds_span(&self, hit: &dyn Fn(Span) -> bool) -> bool {
        let LockCall { callee: _, name: _, span, held: _ } = self;
        hit(*span)
    }
}

impl crate::checker::HoldsSpan for Values {
    // Named in full, so a field added later can't be left out of what's looked through.
    fn holds_span(&self, hit: &dyn Fn(Span) -> bool) -> bool {
        let Values {
            called: _,
            passed,
            waits,
            calls,
            locks,
            local_calls,
            through: _,
            captured_arrows,
            shown: _,
        } = self;
        passed.iter().any(|passed| {
            let Passed { callee: _, name: _, param: _, does: _, given, span, held: _ } = passed;
            hit(*span) || matches!(given, Given::Arrow(arrow, _) if arrow.holds_span(hit))
        }) || waits.holds_span(hit)
            || calls.holds_span(hit)
            || locks.holds_span(hit)
            || local_calls.iter().any(|(arrow, _, at, _)| arrow.holds_span(hit) || hit(*at))
            || captured_arrows.iter().any(|(_, arrow)| arrow.holds_span(hit))
    }
}

/// What a function value does, as a lock held while it's called sees it.
enum Verdict {
    Waits(String),
    Locks(String),
    /// It's a function value whose function can't be known, or calls one.
    Unknown,
    Fine,
}

impl Verdict {
    /// The problem with calling what's at `span` inside a lock, said after `said`.
    fn problem(self, said: &str, span: Span) -> Option<Diagnostic> {
        Some(match self {
            Verdict::Waits(what) => {
                Diagnostic::new(format!("{said}this waits on {what}"), span).with_help(WAIT_FIRST)
            }
            Verdict::Locks(what) => {
                let help = instead_of_taking(&what);
                Diagnostic::new(format!("{said}this takes {what}"), span).with_help(help)
            }
            Verdict::Unknown => Diagnostic::new(
                format!("{said}what this holds can't be known, so it can't be shown not to wait"),
                span,
            )
            .with_help("pass an arrow function or a `def` by name, so what it does can be checked"),
            Verdict::Fine => return None,
        })
    }
}

/// What a method of a capability waits on, if it waits.
fn capability_waits(owner: &str, method: &str) -> bool {
    match owner {
        "Net" | "Connection" | "Server" | "UdpSocket" => true,
        "Clock" => method == "sleep",
        "Signals" => method == "wait",
        "Process" => method == "run",
        "Stdin" => matches!(method, "read" | "read_line" | "read_chunk" | "lines"),
        _ => false,
    }
}

/// What a standard library intrinsic waits on, said as a program knows it, if it waits.
pub(crate) fn intrinsic_waits(key: &str) -> Option<&'static str> {
    match key {
        "intrinsics.channel_send" => Some("a channel's `send`"),
        "intrinsics.channel_receive" => Some("a channel's `receive`"),
        "intrinsics.launch_end" => Some("the end of a `with launch`"),
        _ => None,
    }
}

impl FnCx<'_> {
    /// Notes that the code being checked waits on `what`: refused here inside a lock, and kept
    /// for whatever calls this function inside one.
    pub(crate) fn note_wait(&mut self, what: &str, span: Span) {
        self.not_under_lock(&format!("{what} waits"), span, WAIT_FIRST);
        let key = self.key.clone();
        self.checker.note_waits(&key, what);
        for arrow in &self.arrows_open {
            self.checker.values.waits.entry(*arrow).or_insert_with(|| what.to_owned());
        }
        for making in self.making.iter().filter(|making| making.runs(span)) {
            self.checker.values.waits.entry(making.key).or_insert_with(|| what.to_owned());
        }
    }

    /// Notes that the code being checked shows a value of type `ty`, which takes the lock of each
    /// `shared` value in it, for whatever calls this function inside a lock.
    pub(crate) fn note_shown(&mut self, ty: &Type, span: Span) {
        let mut params = BTreeSet::new();
        let shared = self.checker.shown_inside(ty, &mut params);
        for param in params {
            let owner = crate::copies::declaring(self.checker, &self.key, &param);
            self.checker.values.shown.push((owner, param, self.lock.clone()));
        }
        if shared && self.lock.is_none() {
            self.checker.note_takes_lock(&self.key.clone(), SHOWN);
            let runs_in: Vec<(u32, u32)> =
                self.arrows_open.iter().copied().chain(self.made_with(span)).collect();
            for at in runs_in {
                self.checker.values.locks.entry(at).or_insert_with(|| SHOWN.to_owned());
            }
        }
    }

    /// Checks a value with what a generator it makes does kept by its span.
    pub(crate) fn making<T>(&mut self, value: &Expr, check: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.making.len();
        self.making.extend(Making::of(value));
        let checked = check(self);
        self.making.truncate(outer);
        checked
    }

    /// Keeps the generator a name that isn't `mut` is declared with on the name's binding.
    pub(crate) fn keep_generator(&mut self, target: &Expr, value: &Expr) {
        let (ExprKind::Name(name), None) = (&target.kind, &self.lock) else { return };
        let generator = match &value.kind {
            ExprKind::Name(read) => self.local_generator(read),
            _ => Making::of(value).first().map(|making| making.key),
        };
        let Some(generator) = generator else { return };
        if !self.lookup(name).is_some_and(|(ty, _)| self.is_generator(&ty)) {
            return;
        }
        if let Some(binding) = self.binding_mut(name)
            && binding.origin == Origin::Local
            && !binding.is_mut
        {
            binding.generator = Some(generator);
        }
    }

    pub(crate) fn is_generator(&mut self, ty: &Type) -> bool {
        matches!(self.checker.settled(ty), Type::Iterator(..))
    }

    /// Has each of `outer`, arrow functions and generators by span, do what `generator` does.
    fn runs_generator(&mut self, generator: (u32, u32), outer: &[(u32, u32)]) {
        let values = &mut self.checker.values;
        for outer in outer {
            if let Some(what) = values.waits.get(&generator).cloned() {
                values.waits.entry(*outer).or_insert(what);
            }
            if let Some(what) = values.locks.get(&generator).cloned() {
                values.locks.entry(*outer).or_insert(what);
            }
            let calls = values.calls.get(&generator).cloned().unwrap_or_default();
            values.calls.entry(*outer).or_default().extend(calls);
        }
    }

    /// The generators being made that what's at `span` runs in.
    fn made_with(&self, span: Span) -> impl Iterator<Item = (u32, u32)> {
        self.making.iter().filter(move |making| making.runs(span)).map(|making| making.key)
    }

    /// A name holding a generator, read: whatever loops over it from here runs what's left of it,
    /// so inside a lock it's judged as a call there is, and in an arrow function or another
    /// generator it's something that does. A parameter's is what each caller passes.
    pub(crate) fn note_generator_read(&mut self, name: &str, ty: &Type, span: Span) {
        let runs_in: Vec<(u32, u32)> = self.arrows_open.iter().copied().chain(self.made_with(span)).collect();
        if !self.report || (self.lock.is_none() && runs_in.is_empty()) || !self.is_generator(ty) {
            return;
        }
        if let Some(generator) = self.local_generator(name) {
            self.runs_generator(generator, &runs_in);
            if let Some(held) = self.lock.clone() {
                self.checker.values.local_calls.push((generator, format!("`{name}` runs"), span, held));
            }
        } else if let Some((owner, param)) = self.param_key(name)
            && self.lock.is_some()
        {
            self.checker.values.called.push((owner, param, self.lock.clone()));
        }
    }

    /// What's passed for a parameter that takes a generator, of the function whose arguments are
    /// being matched, in the call at `call`: a generator that call makes loops over it. One that
    /// can't be followed is left alone.
    pub(crate) fn note_passed_generator(&mut self, param: &str, value: &Expr, call: Span) {
        let Some(callee) = self.calling.last().cloned().filter(|callee| !callee.is_empty()) else { return };
        if !self.report {
            return;
        }
        let given = match &value.kind {
            ExprKind::Name(name) => self
                .local_generator(name)
                .map(|at| Given::Arrow(at, false))
                .or_else(|| self.param_key(name).map(|(owner, param)| Given::Param(owner, param))),
            _ => Making::of(value).first().map(|making| Given::Arrow(making.key, true)),
        };
        let Some(given) = given else { return };
        if let Given::Arrow(generator, _) = given {
            let made: Vec<(u32, u32)> = self.made_with(call).collect();
            self.runs_generator(generator, &made);
        }
        self.checker.values.passed.push(Passed {
            name: callee.rsplit('.').next().unwrap_or_default().to_owned(),
            callee,
            param: param.to_owned(),
            does: "loops over",
            given,
            span: value.span,
            held: self.lock.clone(),
        });
    }

    /// A function parameter, of a function's type or an optional one, read where the read isn't
    /// followed (see `direct_read`): kept in a list or a field, returned, unwrapped into another
    /// name, matched, or passed where what's passed isn't followed. Wherever it's called from
    /// then, it counts as called right here, with the lock held here, as a nested function's read
    /// of one does (see `captured_values`). An alias of one, `job = work`, is the parameter.
    pub(crate) fn note_function_read(&mut self, name: &str, span: Span) {
        if self.direct_read == Some((span.start, span.end)) {
            return;
        }
        let Some((owner, param)) = self.param_key(name) else { return };
        if !self.declared_type(name).is_some_and(|ty| self.takes_function(&ty)) {
            return;
        }
        // In an arrow function, as a call there is, it's something the arrow may call that can't
        // be followed.
        if !self.arrows_open.is_empty() {
            for arrow in &self.arrows_open {
                self.checker.values.calls.entry(*arrow).or_default().insert(None);
            }
            return;
        }
        if owner != self.key {
            self.checker.values.through.push((self.key.clone(), (owner.clone(), param.clone())));
        }
        self.checker.values.called.push((owner, param, self.lock.clone()));
    }

    /// A call through a function value, as `work()` with `work: () -> nothing`. A parameter is
    /// followed to what each caller passes for it; anything else can't be known, so inside a
    /// lock it's refused.
    pub(crate) fn note_value_call(&mut self, callee: &Expr, span: Span) {
        // A parameter of this function, or of one around it that a nested function captured it
        // from, by its function's key.
        let param = match &callee.kind {
            ExprKind::Name(name) => self.param_key(name),
            _ => None,
        };
        let held = self.lock.clone();
        // An arrow function a local name was declared with, when the name isn't `mut`: one that is
        // can hold another value by now than the arrow it was given.
        if let ExprKind::Name(name) = &callee.kind
            && let Some(arrow) = self.local_arrow(name)
        {
            for open in &self.arrows_open {
                self.checker.values.calls.entry(*open).or_default().insert(None);
            }
            if let Some(held) = held
                && self.report
            {
                self.checker.values.local_calls.push((arrow, format!("`{name}` is called"), span, held));
            }
            return;
        }
        match param {
            Some((owner, name)) if self.arrows_open.is_empty() => {
                if owner != self.key {
                    self.checker.values.through.push((self.key.clone(), (owner.clone(), name.clone())));
                }
                self.checker.values.called.push((owner, name, held));
            }
            _ => {
                for arrow in &self.arrows_open {
                    self.checker.values.calls.entry(*arrow).or_default().insert(None);
                }
                // Outside a lock, and not in an arrow function, which may never run here, this
                // function may wait on whatever the value does: called inside a lock, it's refused
                // for it, as the call would be inside one.
                if held.is_none() && self.arrows_open.is_empty() {
                    self.checker.unfollowed.insert(self.key.clone());
                }
                if let Some(held) = held
                    && self.report
                {
                    let named = match &callee.kind {
                        ExprKind::Name(name) => format!("`{name}`"),
                        _ => "this function value".to_owned(),
                    };
                    self.error(
                        Diagnostic::new(
                            format!("what {named} holds can't be known here, so it can't be shown not to wait {held}"),
                            span,
                        )
                        .with_help("call a `def` by name, or take the function as a parameter, so what each caller passes can be checked"),
                    );
                }
            }
        }
    }

    /// Whether a parameter of type `ty` is a function's, or an optional one's, which is called once
    /// it's narrowed: what's passed for either is followed to where it's called.
    pub(crate) fn takes_function(&mut self, ty: &Type) -> bool {
        match self.checker.settled(ty) {
            Type::Arrow(..) => true,
            Type::Optional(inner) => matches!(self.checker.settled(&inner), Type::Arrow(..)),
            _ => false,
        }
    }

    /// What's passed for a function parameter of the function whose arguments are being matched.
    pub(crate) fn note_passed_function(&mut self, param: &str, value: &Expr) {
        let Some(callee) = self.calling.last().cloned().filter(|callee| !callee.is_empty()) else { return };
        if !self.report {
            return;
        }
        let given = match &value.kind {
            // Nothing, for an optional one: there's no function to call.
            ExprKind::None => return,
            ExprKind::Lambda { .. } => Given::Arrow((value.span.start, value.span.end), true),
            // A parameter of this function, of one around it that a nested function captured, or one
            // a local name holds.
            ExprKind::Name(name) if let Some((owner, param)) = self.param_key(name) => {
                Given::Param(owner, param)
            }
            ExprKind::Name(name) if let Some(arrow) = self.local_arrow(name) => Given::Arrow(arrow, false),
            ExprKind::Name(name) => match self.lookup(name) {
                Some((Type::Function(key), _)) => Given::Function(key),
                None if self.names_function(name) => Given::Function(name.clone()),
                _ => Given::Unknown,
            },
            _ => Given::Unknown,
        };
        let name = callee.rsplit('.').next().unwrap_or_default().to_owned();
        self.checker.values.passed.push(Passed {
            callee,
            name,
            param: param.to_owned(),
            does: "calls",
            given,
            span: value.span,
            held: self.lock.clone(),
        });
    }

    /// Notes the wait of a capability's method that has one.
    pub(crate) fn note_capability_wait(&mut self, ty: &Type, name: &str, span: Span) {
        if let Some(owner) = ty.type_name().filter(|owner| capability_waits(owner, name)) {
            self.note_wait(&format!("`{owner}.{name}`"), span);
        }
    }

    /// Notes each type's own `method` that something done with a value of type `ty` runs: its `str`
    /// when it's shown, and its `==` or `<` when it's compared, in it or anything inside it, as a list
    /// of them is. One of a type parameter may be any type's, as a method called on one is, but for
    /// text: what's shown of one is followed to each call that says its type (`note_shown`).
    pub(crate) fn note_run_inside(&mut self, ty: &Type, method: &str, span: Span) {
        let mut keys = BTreeSet::new();
        self.checker.own_methods_inside(ty, method, method != "str", &mut Vec::new(), &mut keys);
        for key in keys {
            self.checker.own_callers.entry(key.clone()).or_default().insert(self.key.clone());
            self.note_lock_call(&key, method, span);
        }
    }

    /// Keeps a call made inside a lock body, for when every function's waits are known.
    pub(crate) fn note_lock_call(&mut self, callee: &str, name: &str, span: Span) {
        for arrow in &self.arrows_open {
            self.checker.values.calls.entry(*arrow).or_default().insert(Some(callee.to_owned()));
        }
        for making in self.making.iter().filter(|making| making.runs(span)) {
            self.checker.values.calls.entry(making.key).or_default().insert(Some(callee.to_owned()));
        }
        if let Some(held) = self.lock.clone()
            && self.report
        {
            self.checker.lock_calls.push(LockCall {
                callee: callee.to_owned(),
                name: name.to_owned(),
                span,
                held,
            });
        }
    }
}

/// A call that gives a function's type parameters types, by its span.
type GenericCall = ((u32, u32), crate::generic_copies::Call);

/// A span, as the checker keys what it finds by it.
fn place_of(span: Span) -> (u32, u32) {
    (span.start, span.end)
}

impl Checker {
    /// Whether showing a value of type `ty` shows a `shared` value in it, and, in `params`, each
    /// type parameter whose value it shows. A type with its own `def str` shows what that does, which
    /// is followed as a call of it, but may show anything it's given.
    fn shown_inside(&mut self, ty: &Type, params: &mut BTreeSet<String>) -> bool {
        let ty = self.settled(ty);
        match &ty {
            Type::Param(name) => {
                params.insert(name.clone());
                return false;
            }
            Type::Arrow(..) => return false,
            _ => {}
        }
        let shows = |checker: &Checker, ty: &Type| {
            let own = || ty.method_owner().is_some_and(|name| checker.program.method(name, "str").is_some());
            if checker.program.is_shared(ty) { Some(true) } else { own().then_some(false) }
        };
        let mut shared = self.type_holds(&ty, &shows, &mut Vec::new());
        for child in ty.children() {
            shared |= self.shown_inside(child, params);
        }
        shared
    }

    /// Each type parameter whose value a function shows, itself or through what it calls, with the
    /// lock held where it's shown inside one: one it gives another function that shows it is shown
    /// by both.
    fn params_shown(&mut self, calls: &[GenericCall]) -> BTreeMap<ParamKey, Option<String>> {
        let mut shown: BTreeMap<ParamKey, Option<String>> = BTreeMap::new();
        for (function, param, held) in &self.values.shown {
            let known = shown.entry((function.clone(), param.clone())).or_default();
            if known.is_none() {
                known.clone_from(held);
            }
        }
        let locked: BTreeMap<(u32, u32), String> =
            self.lock_calls.iter().map(|call| (place_of(call.span), call.held.clone())).collect();
        let mut grew = !shown.is_empty();
        while grew {
            grew = false;
            for (at, call) in calls {
                for (name, ty) in call.names.iter().zip(&call.types) {
                    let Some(held) = shown.get(&(call.callee.clone(), name.clone())) else { continue };
                    let held = held.clone().or_else(|| locked.get(at).cloned());
                    let mut params = BTreeSet::new();
                    self.shown_inside(ty, &mut params);
                    for param in params {
                        let key = (crate::copies::declaring(self, &call.caller, &param), param);
                        if shown.get(&key).is_none_or(|known| known.is_none() && held.is_some()) {
                            shown.insert(key, held.clone());
                            grew = true;
                        }
                    }
                }
            }
        }
        shown
    }

    /// Follows each type parameter a function shows to the calls that give it a type: the caller
    /// takes the lock of a `shared` value in it, and runs each type's own `def str` there. Each call
    /// that has a `shared` value shown, by its span, with those where a lock is held in what's called
    /// reported.
    fn shown_through_calls(&mut self) -> BTreeSet<(u32, u32)> {
        let mut showing = BTreeSet::new();
        if self.values.shown.is_empty() {
            return showing;
        }
        let calls: Vec<GenericCall> = self
            .generic_calls
            .iter()
            .chain(&self.generic_method_calls)
            .map(|(at, call)| (*at, call.clone()))
            .collect();
        let shown = self.params_shown(&calls);
        let locked: BTreeMap<(u32, u32), String> =
            self.lock_calls.iter().map(|call| (place_of(call.span), call.held.clone())).collect();
        for (at, call) in &calls {
            let span = Span { start: at.0, end: at.1 };
            let name = call.callee.rsplit('.').next().unwrap_or_default();
            for (param, ty) in call.names.iter().zip(&call.types) {
                let Some(held) = shown.get(&(call.callee.clone(), param.clone())) else { continue };
                let mut own = BTreeSet::new();
                self.own_methods_inside(ty, "str", false, &mut Vec::new(), &mut own);
                let shared = self.shown_inside(ty, &mut BTreeSet::new());
                if !shared && own.is_empty() {
                    continue;
                }
                if shared {
                    showing.insert(*at);
                    self.note_takes_lock(&call.caller, SHOWN);
                    if let Some(held) = held {
                        let message =
                            format!("`{name}` shows what it's given {held}, and this takes {SHOWN}");
                        let problem = Diagnostic::new(message, span).with_help(instead_of_taking(SHOWN));
                        self.diagnostics.push(problem);
                    }
                }
                for callee in &own {
                    self.own_callers.entry(callee.clone()).or_default().insert(call.caller.clone());
                    if let Some(held) = held.as_ref().or_else(|| locked.get(at)) {
                        let (callee, name, held) = (callee.clone(), name.to_owned(), held.clone());
                        self.lock_calls.push(LockCall { callee, name, span, held });
                    }
                }
                let callee = Some(call.callee.clone());
                for (outer, made) in &mut self.values.calls {
                    if within_arrow(*outer, span) && made.contains(&callee) {
                        made.extend(own.iter().cloned().map(Some));
                        if shared {
                            self.values.locks.entry(*outer).or_insert_with(|| SHOWN.to_owned());
                        }
                    }
                }
            }
        }
        showing
    }

    /// The keys of each program type's own `method` in `ty` or anything inside it, for
    /// `note_run_inside`. One that has its own runs that, and whatever it does with what it holds.
    fn own_methods_inside(
        &mut self,
        ty: &Type,
        method: &str,
        params: bool,
        seen: &mut Vec<String>,
        keys: &mut BTreeSet<String>,
    ) {
        let ty = self.settled(ty);
        for child in ty.children() {
            self.own_methods_inside(child, method, params, seen, keys);
        }
        let owner = match &ty {
            Type::Param(_) if params => {
                keys.insert(format!("*.{method}"));
                return;
            }
            Type::Named(owner) | Type::Generic(owner, _) if !seen.contains(owner) => owner.clone(),
            _ => return,
        };
        seen.push(owner.clone());
        if let Some((key, entry)) = self.program.method(&owner, method) {
            if !entry.prelude {
                keys.insert(key);
            }
            return;
        }
        let Some(info) = self.program.type_info(&owner) else { return };
        let mut fields: Vec<(Option<String>, String)> =
            info.def.fields.iter().map(|field| (None, field.name.clone())).collect();
        for case in &info.def.cases {
            fields.extend(case.fields.iter().map(|field| (Some(case.name.clone()), field.name.clone())));
        }
        for (case, field) in fields {
            let held = self.field_type(&owner, case.as_deref(), &field);
            self.own_methods_inside(&held, method, false, seen, keys);
        }
    }

    /// Notes that the function `key` takes a lock itself: a nested function by its own key, so it's
    /// counted where it's called, not wherever the function around it is.
    pub(crate) fn note_takes_lock(&mut self, key: &str, what: &str) {
        self.takes_locks.entry(key.to_owned()).or_insert_with(|| what.to_owned());
    }

    /// Each function that does what `own` says some do, itself or through what it calls, with
    /// what the first one found does, by their own keys.
    fn up_the_calls(&self, own: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let mut found = own.clone();
        let mut pending: Vec<String> = found.keys().cloned().collect();
        while let Some(key) = pending.pop() {
            let what = found.get(&key).cloned().unwrap_or_default();
            // A type's method is called by every call of an interface's method of its name, on a
            // value of a type parameter, as `napper.nap(clock)`.
            let through_interface = self
                .program
                .functions
                .get(&key)
                .filter(|entry| entry.owner.is_some())
                .and_then(|_| key.rsplit_once('.'))
                .and_then(|(_, method)| self.own_callers.get(&format!("*.{method}")));
            let callers = self.own_callers.get(&key).into_iter().chain(through_interface).flatten();
            for caller in callers {
                if !found.contains_key(caller) {
                    found.insert(caller.clone(), what.clone());
                    pending.push(caller.clone());
                }
            }
        }
        found
    }

    /// What a call reaches in `found`: its function's, or for an interface's method, any type's.
    fn reached(&self, found: &BTreeMap<String, String>, callee: &str) -> Option<String> {
        match callee.strip_prefix("*.") {
            Some(method) => {
                let suffix = format!(".{method}");
                // A type's method, not a function written inside another that has its name.
                let method_of_a_type =
                    |key: &str| self.program.functions.get(key).is_some_and(|entry| entry.owner.is_some());
                found
                    .iter()
                    .find(|(key, _)| key.ends_with(&suffix) && method_of_a_type(key))
                    .map(|(_, what)| what.clone())
            }
            None => found.get(callee).cloned(),
        }
    }

    /// Reports each function value passed for a parameter that's called inside a lock, there or
    /// in what it's handed on to, and each arrow function a local name holds called inside one,
    /// when it waits, locks, or can't be known.
    fn values_under_locks(&mut self, waiting: &BTreeMap<String, String>, locking: &BTreeMap<String, String>) {
        let values = std::mem::take(&mut self.values);
        let (called, locked) = params_called(&values, &self.lock_calls, &self.own_callers);
        self.handed_on_by_value(&values, &called);
        // What runs inside a lock with nothing wrong of its own, by span: a generator runs the
        // function values given to the call that made it, which are judged after.
        let mut runs: Vec<((u32, u32), &str)> = Vec::new();
        for passed in &values.passed {
            let target = (passed.callee.clone(), passed.param.clone());
            let held =
                locked.get(&target).or_else(|| passed.held.as_ref().filter(|_| called.contains(&target)));
            let Some(held) = held else { continue };
            // An arrow function written inside a lock was checked as running there.
            if matches!(passed.given, Given::Arrow(_, true)) && passed.held.is_some() {
                continue;
            }
            let verdict = self.verdict(&values, &passed.given, waiting, locking);
            if let Some(problem) = verdict.problem(&passed.said(held), passed.span) {
                self.diagnostics.push(problem);
            } else if let Given::Arrow(at, _) = passed.given {
                runs.push((at, held));
            }
        }
        for (arrow, does, span, held) in &values.local_calls {
            let said = format!("{does} {held}, and ");
            let verdict = self.verdict(&values, &Given::Arrow(*arrow, false), waiting, locking);
            if let Some(problem) = verdict.problem(&said, *span) {
                self.diagnostics.push(problem);
            } else {
                runs.push((*arrow, held));
            }
        }
        for passed in &values.passed {
            let target = (passed.callee.clone(), passed.param.clone());
            if passed.held.is_some() || locked.contains_key(&target) || !called.contains(&target) {
                continue;
            }
            let Some((_, held)) = runs.iter().find(|(at, _)| within_arrow(*at, passed.span)) else {
                continue;
            };
            let verdict = self.verdict(&values, &passed.given, waiting, locking);
            if let Some(problem) = verdict.problem(&passed.said(held), passed.span) {
                self.diagnostics.push(problem);
            }
        }
    }

    /// A function that calls what it's given, called through a function value, would be given
    /// what can't be followed: it's called only by name.
    fn handed_on_by_value(&mut self, values: &Values, called: &BTreeSet<ParamKey>) {
        for passed in &values.passed {
            let Given::Function(key) = &passed.given else { continue };
            if !called.contains(&(passed.callee.clone(), passed.param.clone())) {
                continue;
            }
            let Some((_, param)) = called.iter().find(|(function, _)| function == key) else { continue };
            let name = key.rsplit('.').next().unwrap_or_default();
            self.diagnostics.push(
                Diagnostic::new(
                    format!("`{name}` calls the function it's given as `{param}`, so it's called only by name, where what it's given can be checked"),
                    passed.span,
                )
                .with_help(format!("pass an arrow function that calls it, like `() => {name}(...)`")),
            );
        }
    }

    /// What a function value passed does, as a lock held while it's called sees it.
    fn verdict(
        &self,
        values: &Values,
        given: &Given,
        waiting: &BTreeMap<String, String>,
        locking: &BTreeMap<String, String>,
    ) -> Verdict {
        match given {
            Given::Function(key) => match (self.reached(waiting, key), self.reached(locking, key)) {
                (Some(what), _) => Verdict::Waits(what),
                (None, Some(what)) => Verdict::Locks(what),
                (None, None) => Verdict::Fine,
            },
            Given::Arrow(at, _) => {
                if let Some(what) = values.waits.get(at) {
                    return Verdict::Waits(what.clone());
                }
                let calls = values.calls.get(at);
                for callee in calls.into_iter().flatten() {
                    match callee {
                        None => return Verdict::Unknown,
                        Some(key) => {
                            if let Some(what) = self.reached(waiting, key) {
                                return Verdict::Waits(what);
                            }
                        }
                    }
                }
                if let Some(what) = values.locks.get(at) {
                    return Verdict::Locks(what.clone());
                }
                let locks = calls.into_iter().flatten().flatten().find_map(|key| self.reached(locking, key));
                locks.map_or(Verdict::Fine, Verdict::Locks)
            }
            Given::Param(..) => Verdict::Fine,
            Given::Unknown => Verdict::Unknown,
        }
    }

    /// Has each nested function that reads an arrow function from around it do what the arrow's
    /// own body does, as if it called it: wait on what it waits on, take the lock it takes, and
    /// call what it calls. An arrow that calls what can't be known leaves the nested function
    /// counting for the whole of the function it's written in, where the arrow's body was checked.
    fn follow_captured_arrows(&mut self) {
        for (nested, arrow) in self.values.captured_arrows.clone() {
            if let Some(what) = self.values.waits.get(&arrow).cloned() {
                self.waits.entry(nested.clone()).or_insert(what);
            }
            if let Some(what) = self.values.locks.get(&arrow).cloned() {
                self.takes_locks.entry(nested.clone()).or_insert(what);
            }
            for call in self.values.calls.get(&arrow).cloned().into_iter().flatten() {
                let callees = match call {
                    // An interface's method, as `*.nap`, is each type's method of that name, as
                    // `reached` finds one inside a lock.
                    Some(callee) => match callee.strip_prefix("*.").map(str::to_owned) {
                        Some(method) => self.methods_named(&method),
                        None => vec![callee],
                    },
                    // What can't be known counts as all the function around does.
                    None => vec![
                        nested
                            .rsplit_once('.')
                            .map_or_else(|| nested.clone(), |(around, _)| around.to_owned()),
                    ],
                };
                for callee in callees {
                    self.own_callers.entry(callee).or_default().insert(nested.clone());
                }
            }
        }
    }

    /// Every type's method called `method`, by key: not a function written inside another that
    /// has its name.
    fn methods_named(&self, method: &str) -> Vec<String> {
        let suffix = format!(".{method}");
        self.program
            .functions
            .iter()
            .filter(|(key, entry)| key.ends_with(&suffix) && entry.owner.is_some())
            .map(|(key, _)| key.clone())
            .collect()
    }

    fn note_waits(&mut self, key: &str, what: &str) {
        self.waits.entry(key.to_owned()).or_insert_with(|| what.to_owned());
    }

    /// Reports each call inside a lock to something that waits, following what waits up the
    /// call graph from what waits itself.
    pub(crate) fn waits_under_locks(&mut self) {
        let showing = self.shown_through_calls();
        self.follow_captured_arrows();
        let mut waiting = self.up_the_calls(&self.waits);
        // What can't be followed, where nothing known to wait is reached: a known wait says more.
        let unfollowed = self.unfollowed.iter().map(|key| (key.clone(), UNFOLLOWED.to_owned())).collect();
        for (key, what) in self.up_the_calls(&unfollowed) {
            waiting.entry(key).or_insert(what);
        }
        let locking = self.up_the_calls(&self.takes_locks);
        self.lock_verdicts = lock_verdicts(&waiting, &locking);
        self.values_under_locks(&waiting, &locking);
        for call in std::mem::take(&mut self.lock_calls) {
            if let Some(what) = self.reached(&waiting, &call.callee) {
                let message = format!("`{}` waits on {what} {}", call.name, call.held);
                self.diagnostics.push(Diagnostic::new(message, call.span).with_help(WAIT_FIRST));
            } else if let Some(what) = self
                .reached(&locking, &call.callee)
                .or_else(|| showing.contains(&place_of(call.span)).then(|| SHOWN.to_owned()))
            {
                let message = format!("`{}` takes {what} {}", call.name, call.held);
                let help = instead_of_taking(&what);
                self.diagnostics.push(Diagnostic::new(message, call.span).with_help(help));
            }
        }
    }
}

/// What each function waits on and locks, as one line each: a function that does neither isn't
/// there.
fn lock_verdicts(
    waiting: &BTreeMap<String, String>,
    locking: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut verdicts: BTreeMap<String, String> =
        waiting.iter().map(|(key, what)| (key.clone(), format!("waits on {what}"))).collect();
    for (key, what) in locking {
        let takes = format!("takes {what}");
        verdicts
            .entry(key.clone())
            .and_modify(|verdict| *verdict = format!("{verdict}; {takes}"))
            .or_insert(takes);
    }
    verdicts
}

/// The function parameters called at all, and those called inside a lock, with the lock: a
/// parameter handed on to one is called as that one is, and one a nested function calls is called
/// inside each lock of `lock_calls` that calls the nested function, or one inside the same function
/// that calls it, by `own_callers`, and inside each lock that the nested function, passed by name
/// or called through an arrow function, is called in.
fn params_called(
    values: &Values,
    lock_calls: &[LockCall],
    own_callers: &BTreeMap<String, BTreeSet<String>>,
) -> (BTreeSet<ParamKey>, BTreeMap<ParamKey, String>) {
    let mut following = Following {
        values,
        own_callers,
        called: values.called.iter().map(|(key, param, _)| (key.clone(), param.clone())).collect(),
        locked: values
            .called
            .iter()
            .filter_map(|(key, param, held)| Some(((key.clone(), param.clone()), held.clone()?)))
            .collect(),
        through: values.through.clone(),
    };
    loop {
        let mut grew = following.handed_on_by_captured_arrows();
        grew |= following.through_lock_calls(lock_calls);
        grew |= following.passed_values();
        grew |= following.handed_on();
        if !grew {
            return (following.called, following.locked);
        }
    }
}

/// What `params_called` has found so far, grown until a round adds nothing.
struct Following<'a> {
    values: &'a Values,
    own_callers: &'a BTreeMap<String, BTreeSet<String>>,
    called: BTreeSet<ParamKey>,
    locked: BTreeMap<ParamKey, String>,
    /// `values.through`, and each parameter a captured arrow function hands on.
    through: Vec<(String, ParamKey)>,
}

impl Following<'_> {
    /// A captured arrow function that hands a parameter on, as `go = () => run(work)` read by
    /// `later`: the nested function calls the parameter through it, as if it handed it on.
    fn handed_on_by_captured_arrows(&mut self) -> bool {
        let mut grew = false;
        for (nested, at) in &self.values.captured_arrows {
            for passed in &self.values.passed {
                let Given::Param(key, param) = &passed.given else { continue };
                let entry = (nested.clone(), (key.clone(), param.clone()));
                if within_arrow(*at, passed.span) && self.is_called(passed) && !self.through.contains(&entry)
                {
                    self.through.push(entry);
                    grew = true;
                }
            }
        }
        grew
    }

    /// Each parameter a nested function calls, called inside each lock that calls the nested
    /// function, or one inside the same function that calls it.
    fn through_lock_calls(&mut self, lock_calls: &[LockCall]) -> bool {
        let mut grew = false;
        for (nested, param) in &self.through {
            if self.locked.contains_key(param) {
                continue;
            }
            let reaching = callers_inside(nested, &format!("{}.", param.0), self.own_callers);
            if let Some(call) = lock_calls.iter().find(|call| reaching.contains(&call.callee)) {
                self.locked.insert(param.clone(), call.held.clone());
                grew = true;
            }
        }
        grew
    }

    /// Each function value passed for a parameter called inside a lock, or passed inside one for a
    /// parameter called at all, and each arrow function a local name holds called inside one.
    /// - A nested function passed by name, as `run(step)`: so is each parameter it, or a nested
    ///   function it calls, calls from around it.
    /// - An arrow function: so is each function it calls, with what that calls from around it,
    ///   and each parameter it hands on to one that calls it.
    fn passed_values(&mut self) -> bool {
        let mut grew = false;
        let mut arrows: Vec<((u32, u32), String)> = Vec::new();
        for passed in &self.values.passed {
            let Some(held) = self.held_for(passed) else { continue };
            match &passed.given {
                Given::Function(function) => grew |= self.lock_captured_params(function, &held),
                Given::Arrow(at, _) => arrows.push((*at, held)),
                Given::Param(..) | Given::Unknown => {}
            }
        }
        arrows.extend(self.values.local_calls.iter().map(|(arrow, _, _, held)| (*arrow, held.clone())));
        for (at, held) in &arrows {
            for callee in self.values.calls.get(at).into_iter().flatten().flatten() {
                grew |= self.lock_captured_params(callee, held);
            }
            for passed in &self.values.passed {
                let Given::Param(key, param) = &passed.given else { continue };
                let mine = (key.clone(), param.clone());
                if within_arrow(*at, passed.span)
                    && self.is_called(passed)
                    && !self.locked.contains_key(&mine)
                {
                    self.locked.insert(mine, held.clone());
                    grew = true;
                }
            }
        }
        grew
    }

    /// A parameter handed on to one: called as that one is.
    fn handed_on(&mut self) -> bool {
        let mut grew = false;
        for passed in &self.values.passed {
            let Given::Param(key, param) = &passed.given else { continue };
            let mine = (key.clone(), param.clone());
            if self.is_called(passed) && self.called.insert(mine.clone()) {
                grew = true;
            }
            if let Some(held) = self.held_for(passed)
                && !self.locked.contains_key(&mine)
            {
                self.locked.insert(mine, held);
                grew = true;
            }
        }
        grew
    }

    /// Whether the parameter a value is passed for is called.
    fn is_called(&self, passed: &Passed) -> bool {
        self.called.contains(&(passed.callee.clone(), passed.param.clone()))
    }

    /// The lock a value passed is called inside: the one its parameter is called inside, or the
    /// one held where it's passed, for a parameter that's called at all.
    fn held_for(&self, passed: &Passed) -> Option<String> {
        let target = (passed.callee.clone(), passed.param.clone());
        self.locked
            .get(&target)
            .cloned()
            .or_else(|| passed.held.clone().filter(|_| self.called.contains(&target)))
    }

    /// See `lock_captured_params`.
    fn lock_captured_params(&mut self, function: &str, held: &str) -> bool {
        lock_captured_params(function, held, &self.through, self.own_callers, &mut self.locked)
    }
}

/// Locks each parameter that `function`, called inside the lock `held`, calls from around it:
/// itself a nested function that calls the parameter, or one that calls one, written inside the
/// parameter's own function. Whether any wasn't locked before.
fn lock_captured_params(
    function: &str,
    held: &str,
    through: &[(String, ParamKey)],
    own_callers: &BTreeMap<String, BTreeSet<String>>,
    locked: &mut BTreeMap<ParamKey, String>,
) -> bool {
    let mut grew = false;
    for (nested, param) in through {
        if !locked.contains_key(param)
            && callers_inside(nested, &format!("{}.", param.0), own_callers).contains(function)
        {
            locked.insert(param.clone(), held.to_owned());
            grew = true;
        }
    }
    grew
}

/// Whether `span` is inside the arrow function written at `arrow`.
fn within_arrow(arrow: (u32, u32), span: Span) -> bool {
    arrow.0 <= span.start && span.end <= arrow.1
}

/// `nested`, and every function that calls it, however many calls up, of those written inside the
/// function whose keys start with `inside`: the calls that reach it from within that function.
fn callers_inside(
    nested: &str,
    inside: &str,
    own_callers: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut found = BTreeSet::from([nested.to_owned()]);
    let mut pending = vec![nested.to_owned()];
    while let Some(key) = pending.pop() {
        for caller in own_callers.get(&key).into_iter().flatten() {
            if caller.starts_with(inside) && found.insert(caller.clone()) {
                pending.push(caller.clone());
            }
        }
    }
    found
}
