//! `with launch(...)`: a task run beside its caller until the `with` block ends. The arrow is
//! the call you'd write anyway, and a parameter of it typed `Inbox[T]` makes the channel: the
//! task gets the receiving end, and the `as` name the sending end, a `Sender[T]`. `stop_after=`
//! and `inbox_size=` are `launch`'s own. The block fails with the task's errors and `Crashed`.
//!
//! Once checked, it's written in as a `with` source made for it (see `source`), so it runs as
//! any source does, around `std.intrinsics`' `launch` and `launch_end`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use fennec_syntax::{Arg, Diagnostic, Expr, ExprKind, FnDef, Item, Span, Stmt, WithName};

use crate::function::FnCx;
use crate::infer::Hole;
use crate::types::{Type, a};

/// What to do instead of handing a generator to a task or a `shared` value.
pub(crate) const GENERATOR_HELP: &str = "keep its items with `list(...)` first, as `items = list(made)`, and hand on the list, or make the generator where it's used";

/// What a `with launch(...)` was checked to be, for lowering to write in.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Launch {
    /// What its inbox takes, when the task has one.
    pub(crate) message: Option<Type>,
    /// What the task's call gives back, which nothing reads.
    pub(crate) value: Type,
    /// What the task can fail with, when it can.
    pub(crate) error: Option<Type>,
    /// Whether the task's call can fail itself, rather than only a `?` in what it's given.
    pub(crate) call_fails: bool,
    /// The arrow, as written: the task's call, and the name of its inbox, when it has one.
    pub(crate) task: Expr,
}

impl Launch {
    /// Each type it holds.
    pub(crate) fn types(&self) -> Vec<&Type> {
        self.message.iter().chain(std::iter::once(&self.value)).chain(self.error.iter()).collect()
    }

    /// Each type it holds, settled once the check is done.
    pub(crate) fn settled(&self, settle: &dyn Fn(&Type) -> Type) -> Launch {
        Launch {
            message: self.message.as_ref().map(settle),
            value: settle(&self.value),
            error: self.error.as_ref().map(settle),
            call_fails: self.call_fails,
            task: self.task.clone(),
        }
    }
}

impl FnCx<'_> {
    /// `launch(task, stop_after=..., inbox_size=...)`, as what a `with` takes: what it lends,
    /// the task's `Sender[T]` or nothing, failing with the task's errors and `Crashed`.
    pub(crate) fn launch(&mut self, args: &[Arg], span: Span) -> Type {
        if !self.with_values.contains(&(span.start, span.end)) {
            self.error(
                Diagnostic::new("`launch` is only ever written as `with launch(...)`", span)
                    .with_help("a task runs until its `with` block ends: `with launch(() => work(...))?:`"),
            );
            return Type::Unknown;
        }
        if let Some(held) = self.lock.clone() {
            self.error(
                Diagnostic::new(
                    format!("a `with launch` waits for its task where it ends, so not {held}"),
                    span,
                )
                .with_help("launch it before taking the lock, or after"),
            );
        }
        let Some((task, sized)) = self.launch_options(args, span) else { return Type::Unknown };
        let ExprKind::Lambda { params, body } = &task.kind else {
            self.expr(task);
            self.error(not_an_arrow(task));
            return Type::Unknown;
        };
        if params.len() > 1 {
            self.error(
                Diagnostic::new("a task takes at most one parameter, its inbox", task.span).with_help(
                    "pass anything else it needs inside the arrow: `(inbox) => work(inbox, speakers)`",
                ),
            );
        }
        let inbox: Vec<Type> = params
            .first()
            .map(|name| self.checker.fresh(task.span, Hole::TypeParam(name.clone())))
            .into_iter()
            .collect();
        self.no_question_mark(body);
        let outer = self.task_arrow.replace((task.span.start, task.span.end));
        let arrow = self.lambda(params, body, (&inbox, None), task.span);
        self.task_arrow = outer;
        self.no_generator_taken(params, body);
        let call_fails = self.fails_itself(body);
        let returns = match arrow {
            Type::Arrow(_, returns) => self.checker.settled(&returns),
            _ => Type::Unknown,
        };
        let message = self.inbox_message(inbox.first(), task.span);
        if let (Some(at), None) = (sized, &message) {
            self.error(
                Diagnostic::new("this task takes no inbox, so it has no `inbox_size=`", at).with_help(
                    "give the task a parameter typed `Inbox[Message]`, or leave `inbox_size=` out",
                ),
            );
        }
        let (value, error) = match returns {
            Type::Result(value, error) => (*value, Some(*error)),
            value => (value, None),
        };
        if self.checker.program.type_info("Crashed").is_none() {
            self.error(
                Diagnostic::new("`with launch` fails with `Crashed`, from `std.concurrent`", span)
                    .with_help("write `from std.concurrent import Crashed`"),
            );
        }
        let fails = with_crashed(error.as_ref());
        let launch = Launch { message: message.clone(), value, error, call_fails, task: task.clone() };
        self.checker.launches.insert((span.start, span.end), launch);
        let lent = message.map_or(Type::Unit, |message| Type::Generic("Sender".to_owned(), vec![message]));
        Type::result(Type::Generic(crate::lend::WITH.to_owned(), vec![lent]), fails)
    }

    /// A task's call takes no `?`: `launch` takes its failure as the task's own, and the `?` on the
    /// `with` line passes it up.
    fn no_question_mark(&mut self, body: &Expr) {
        if let ExprKind::Try { value, context: None } = &body.kind {
            let at = Span { start: value.span.end, end: body.span.end };
            self.error(
                Diagnostic::new(
                    "a task's call takes no `?`: `launch` takes its failure as the task's own, and the `?` on the `with` line passes it up",
                    at,
                )
                .with_help("take the `?` off: `fennec fix` makes this change")
                .with_fix(at, ""),
            );
        }
    }

    /// Whether an expression just checked can fail itself, rather than only a `?` inside it.
    fn fails_itself(&self, expr: &Expr) -> bool {
        let checked = self.exprs.iter().rev().find(|(at, _)| *at == expr.span);
        checked.is_some_and(|(_, ty)| matches!(self.checker.settled(ty), Type::Result(..)))
    }

    /// A task can't take a generator from around it yet: what the task reads from around it is
    /// kept where both can reach it, as a `shared` value's insides are, and a generator can't be
    /// kept there. One made inside the task is fine.
    fn no_generator_taken(&mut self, params: &[String], body: &Expr) {
        let mut read: Vec<(String, Span)> = Vec::new();
        fennec_syntax::read::in_expr(body, &mut |expr| {
            if let ExprKind::Name(name) = &expr.kind
                && !params.contains(name)
                && !read.iter().any(|(had, _)| had == name)
            {
                read.push((name.clone(), expr.span));
            }
        });
        for (name, at) in read {
            if let Some(held) = self.captured_generators.get(&name).cloned() {
                self.error(
                    Diagnostic::new(
                        format!(
                            "a task can't take `{name}`, a function that captures `{held}`, which holds a generator, from around it yet"
                        ),
                        at,
                    )
                    .with_help(GENERATOR_HELP),
                );
                continue;
            }
            let Some((ty, _)) = self.lookup(&name) else { continue };
            self.kept_apart(&ty, crate::copies::Apart::Task);
            if self.holds_generator(&self.checker.settled(&ty), &mut Vec::new()) {
                self.error(
                    Diagnostic::new(
                        format!("a task can't take `{name}`, which holds a generator, from around it yet"),
                        at,
                    )
                    .with_help(GENERATOR_HELP),
                );
            }
        }
    }

    /// Notes a local given a function that captures a generator, so a task can't take it: an arrow
    /// function, a name that holds one, or either in an `if` or a list. Once noted, a name stays
    /// so whatever it's given later, as `handle_closures` does: the later value may be given on one
    /// path only.
    pub(crate) fn note_function_value(&mut self, target: &Expr, value: &Expr) {
        let ExprKind::Name(name) = &target.kind else { return };
        let Some((ty, _)) = self.lookup(name) else { return };
        if !self.checker.holds_function_value(&ty) {
            return;
        }
        let mut reads = Vec::new();
        fennec_syntax::read::in_expr(value, &mut |expr| match &expr.kind {
            ExprKind::Lambda { params, body } => {
                fennec_syntax::read::in_expr(body, &mut |expr| {
                    if let ExprKind::Name(read) = &expr.kind
                        && !params.contains(read)
                    {
                        reads.push(read.clone());
                    }
                });
            }
            ExprKind::Name(held) if self.captured_generators.contains_key(held) => reads.push(held.clone()),
            _ => {}
        });
        if let Some(held) = self.generator_among(reads) {
            self.captured_generators.insert(name.clone(), held);
        }
    }

    /// Notes a function written inside this one that captures a generator, so a task can't take it.
    pub(crate) fn note_nested_function(&mut self, def: &FnDef) {
        let params: Vec<String> = def.params.iter().map(|param| param.name.clone()).collect();
        let own = fennec_syntax::sight::bound_in(&def.body, &params);
        let mut reads = Vec::new();
        fennec_syntax::read::in_stmts(&def.body, &mut |expr| {
            if let ExprKind::Name(read) = &expr.kind
                && !own.contains(read)
            {
                reads.push(read.clone());
            }
        });
        if let Some(held) = self.generator_among(reads) {
            self.captured_generators.insert(def.name.clone(), held);
        }
    }

    /// The first of `reads`, names a function reads from around it, that holds a generator, or that
    /// names a function capturing one, by what's captured.
    fn generator_among(&mut self, reads: Vec<String>) -> Option<String> {
        for read in reads {
            if let Some(held) = self.captured_generators.get(&read) {
                return Some(held.clone());
            }
            let Some((ty, _)) = self.lookup(&read) else { continue };
            if self.holds_generator(&self.checker.settled(&ty), &mut Vec::new()) {
                return Some(read);
            }
        }
        None
    }

    /// `Checker::holds_generator`, for code being checked.
    pub(crate) fn holds_generator(&mut self, ty: &Type, seen: &mut Vec<String>) -> bool {
        self.checker.holds_generator(ty, seen)
    }

    /// A channel can't carry a generator yet, for the reason a task can't take one: what's sent is
    /// kept where both ends reach it. Said once for each type of message, at the first value of a
    /// channel's type or of one of its ends'.
    pub(crate) fn no_generator_sent(&mut self, exprs: &BTreeMap<(u32, u32), Type>) {
        let mut seen = BTreeSet::new();
        for ((start, end), ty) in exprs {
            let Type::Generic(_, held) = ty else { continue };
            let ([message], Some(crate::values::Handle::ChannelEnd)) =
                (held.as_slice(), self.checker.handle_of(ty))
            else {
                continue;
            };
            self.kept_apart(message, crate::copies::Apart::Channel);
            let message = self.checker.settled(message);
            if self.holds_generator(&message, &mut Vec::new()) && seen.insert(message) {
                let span = Span { start: *start, end: *end };
                self.error(
                    Diagnostic::new("a channel can't carry a generator yet", span).with_help(GENERATOR_HELP),
                );
            }
        }
    }

    /// The task and where `inbox_size=` is given, checking `launch`'s options.
    fn launch_options<'a>(&mut self, args: &'a [Arg], span: Span) -> Option<(&'a Expr, Option<Span>)> {
        let mut task = None;
        let mut sized = None;
        for arg in args {
            match arg.name.as_deref() {
                None if task.is_none() => task = Some(&arg.value),
                // Each is said where it's given, as `clock.sleep(0.1)` says its argument: once the
                // source is written in, a float there was the compiler's mistake to report.
                Some(option @ ("stop_after" | "inbox_size")) => {
                    let wanted = if option == "stop_after" { Type::named("Duration") } else { Type::Int };
                    let given = self.expr_as(&arg.value, &wanted);
                    if !self.checker.fits(&wanted, &given) {
                        self.mismatched(&format!("`{option}`"), &wanted, &given, arg.value.span);
                    }
                    if option == "inbox_size" {
                        sized = Some(arg.value.span);
                    }
                }
                _ => {
                    self.expr(&arg.value);
                    let message = "`launch` takes the task, then `stop_after=` and `inbox_size=`";
                    let help = "pass anything else the task needs inside its arrow: `(inbox) => work(inbox, speakers)`";
                    self.error(Diagnostic::new(message, arg.value.span).with_help(help));
                }
            }
        }
        let Some(task) = task else {
            self.error(
                Diagnostic::new("`launch` takes the task to run, as an arrow", span).with_help(
                    "write the call you'd make anyway: `with launch(() => autosave(rooms, fs))?:`",
                ),
            );
            return None;
        };
        Some((task, sized))
    }

    /// What the task's inbox takes, from the type its parameter settled to.
    fn inbox_message(&mut self, inbox: Option<&Type>, span: Span) -> Option<Type> {
        match inbox.map(|ty| self.checker.settled(ty)) {
            Some(Type::Generic(name, held)) if name == "Inbox" && held.len() == 1 => held.into_iter().next(),
            Some(other) if other.is_known() => {
                let message =
                    format!("a task's parameter is its inbox, an `Inbox[T]`, but this is {}", a(&other));
                self.error(Diagnostic::new(message, span).with_help(
                    "type the task's parameter `Inbox[Message]`, or pass the value inside the arrow instead",
                ));
                None
            }
            _ => None,
        }
    }

    /// `with launch(...) as name:` where the task takes no inbox is refused, saying so: `as` names
    /// the sending end of a task's inbox, and there's none. Says which of a `with`'s names are.
    pub(crate) fn names_no_inbox(&mut self, names: &[WithName], items: &[&Expr], body: &[Stmt]) -> Vec<bool> {
        let nothing: Vec<bool> =
            items.iter().map(|item| self.launched_with_no_inbox(item).is_some()).collect();
        let mut read: Vec<&str> = Vec::new();
        fennec_syntax::read::in_stmts(body, &mut |expr| {
            if let ExprKind::Name(name) = &expr.kind {
                read.extend(names.iter().map(|held| held.name.as_str()).filter(|held| held == name));
            }
        });
        // Every value of a `with` is named or none is, so names come off only together.
        let unnamed = nothing.iter().all(|nothing| *nothing) && read.is_empty();
        for (held, item) in names.iter().zip(items) {
            let Some(gives) = self.launched_with_no_inbox(item) else { continue };
            let message = format!("this task takes no inbox, so `as {}` has nothing to name", held.name);
            let refused = Diagnostic::new(message, held.span);
            self.error(if read.contains(&held.name.as_str()) {
                let example =
                    if gives.is_known() && gives != Type::Unit { gives.to_string() } else { "int".to_owned() };
                refused.with_help(format!(
                    "a task gives back no result, and `as` names the sending end of its inbox. To get a value back, send it on a channel, as `with channel[{example}](size=1) as results:`"
                ))
            } else if !unnamed {
                refused.with_help("launch it in a `with` of its own, with no `as`")
            } else if held.span.start == item.span.end + 4 {
                refused
                    .with_help(format!("take `as {}` off: `fennec fix` makes this change", held.name))
                    .with_fix(Span { start: item.span.end, end: held.span.end }, "")
            } else {
                // Not ` as name` right after the launch, as where that's in brackets.
                refused.with_help(format!("take `as {}` off", held.name))
            });
        }
        nothing
    }

    /// What the task of a `with` value that launches one gives back, where the task takes no inbox.
    fn launched_with_no_inbox(&mut self, value: &Expr) -> Option<Type> {
        let call = match &value.kind {
            ExprKind::Try { value, .. } => value,
            _ => value,
        };
        let launch = self.checker.launches.get(&(call.span.start, call.span.end))?;
        // A parameter that isn't an inbox is refused already.
        if !matches!(&launch.task.kind, ExprKind::Lambda { params, .. } if params.is_empty()) {
            return None;
        }
        let gives = launch.value.clone();
        Some(self.checker.settled(&gives))
    }
}

/// A task's errors and `Crashed`, which every task can end with.
fn with_crashed(error: Option<&Type>) -> Type {
    let mut names = match error {
        Some(Type::Named(name)) => vec![name.clone()],
        Some(Type::Errors(names)) => names.clone(),
        _ => Vec::new(),
    };
    names.push("Crashed".to_owned());
    names.sort();
    names.dedup();
    match names.as_slice() {
        [one] => Type::named(one),
        _ => Type::Errors(names),
    }
}

/// The `with` source a checked `with launch(...)` is written in as, around the intrinsics: it
/// makes the channel, starts the task with the receiving end, lends the sending end, and where
/// the block ends closes the channel, waits for the task and gives back how it ended. A block
/// that fails cuts the task short at once.
///
/// Its code is the same text for every launch, read as the standard library's, with a slot where
/// each type goes; the checked types are put in as written types built straight from them, never
/// as text, so a program's type named like the library's, a dependency's, or any other the
/// checker holds under a name a program can't write comes through as it is.
pub(crate) fn source(launch: &Launch) -> Option<crate::lend_lowering::Source> {
    let mut module = fennec_syntax::parse_prelude(&source_text(launch.message.is_some())).ok()?;
    // `intrinsics.launch` is the intrinsic's own name, as the standard library's calls to it are.
    fennec_syntax::visit::exprs_mut(&mut module, &mut |expr| {
        if let ExprKind::Attr { object, name, optional: false } = &expr.kind
            && let ExprKind::Name(module) = &object.kind
            && module == "intrinsics"
        {
            expr.kind = ExprKind::Name(format!("intrinsics.{name}"));
        }
        // A `_` is a hidden name of its own, as a program's are once loaded, which lowering
        // numbers apart at each place the `else:` is written in.
        if matches!(&expr.kind, ExprKind::Name(name) if name == "_") {
            expr.kind = ExprKind::Name(format!("_{}", fennec_syntax::visit::HIDDEN));
        }
    });
    // What `launch_end` gives back on a failure: the task's error, or `Crashed` for a task that
    // can't fail, whose code 2 never comes.
    let ended = launch.error.clone().unwrap_or_else(|| Type::named("Crashed"));
    let fails = with_crashed(launch.error.as_ref());
    let mut slots = vec![(ENDED, ended), (FAILS, fails)];
    slots.extend(launch.message.clone().map(|message| (MESSAGE, message)));
    let mut items = module.items.into_iter();
    let Some(Item::Function(mut def)) = items.next() else { return None };
    crate::slots::fill(&mut def, &slots)?;
    let inbox = match items.next() {
        Some(Item::Function(mut maker)) => {
            crate::slots::fill(&mut maker, &slots)?;
            let Some(fennec_syntax::StmtKind::Return(Some(made))) =
                maker.body.into_iter().next().map(|stmt| stmt.kind)
            else {
                return None;
            };
            Some(made)
        }
        _ => None,
    };
    let ExprKind::Lambda { .. } = &launch.task.kind else { return None };
    // The task's call is written with no `?`, its failure being the task's own: what runs passes
    // it up from the closure started. A `?` in what the call's given passes its own up as it is.
    let mut arrow = launch.task.clone();
    if launch.call_fails
        && let ExprKind::Lambda { body, .. } = &mut arrow.kind
        && !matches!(body.kind, ExprKind::Try { .. })
    {
        let span = body.span;
        let call = std::mem::replace(body.as_mut(), Expr { kind: ExprKind::None, span });
        // One past the call, where a `?` would be, so the two have places of their own.
        let at = Span { start: span.start, end: span.end + 1 };
        **body = Expr { kind: ExprKind::Try { value: Box::new(call), context: None }, span: at };
    }
    let task = Task { arrow, inbox };
    let lent =
        launch.message.clone().map_or(Type::Int, |message| Type::Generic("Sender".to_owned(), vec![message]));
    Some(crate::lend_lowering::Source {
        def: Arc::new(def),
        method: false,
        gives: Type::Generic(crate::lend::WITH.to_owned(), vec![lent]),
        generics: Vec::new(),
        task: Some(task),
        lends_copy: false,
    })
}

/// The slots in the source's text, each where one checked type goes: what the inbox takes, what
/// `launch_end` gives back on a failure, and what the source fails with.
const MESSAGE: &str = "Message__slot";
const ENDED: &str = "Ended__slot";
const FAILS: &str = "Fails__slot";

/// A `launch(...)` call with its task taken out, leaving `launch`'s own options to give the
/// source written in for it.
pub(crate) fn options_only(call: &Expr) -> Expr {
    let mut options = call.clone();
    if let ExprKind::Call { args, .. } = &mut options.kind {
        args.retain(|arg| arg.name.is_some());
    }
    options
}

/// The text of the source written in for a `with launch(...)`, the same for every launch with an
/// inbox, and for every one without: a slot stands where each type goes (see `fill`). With an
/// inbox, a second function after it holds the inbox the task is given, made from the channel.
fn source_text(inbox: bool) -> String {
    // With an inbox, the channel is made first and closed and let go of where the block ends.
    let channel = |line: &str| inbox.then(|| line.to_owned());
    // The task stays as written, in the caller's code: its arrow is the closure started, with
    // its inbox written in, where the placeholder is. It's taken out of the call's arguments.
    let (params, lends, lent) = if inbox {
        (
            "stop_after: Duration? = None, inbox_size = 16",
            format!("Sender[{MESSAGE}]"),
            format!("Sender[{MESSAGE}](_channel=channel__made)"),
        )
    } else {
        ("stop_after: Duration? = None", "int".to_owned(), "0".to_owned())
    };
    let lines = [
        Some(format!("def launched__({params}) -> with {lends} fails {FAILS}:")),
        channel("    channel__made = intrinsics.channel_new(inbox_size)"),
        Some("    mut nanos__made = -1".to_owned()),
        // A negative one has already run out: -1 would be no limit at all.
        Some("    if stop_after is not None: nanos__made = max(stop_after.nanos, 0)".to_owned()),
        // With its inbox, which closes when the task ends, as nothing reads it then.
        Some(format!(
            "    started__made = intrinsics.launch(task__placeholder, {})",
            if inbox { "channel__made" } else { "0" }
        )),
        // Above the `lend`, since its `except:` is written in at each place the block can fail.
        Some("    mut cut__made = 0".to_owned()),
        Some(format!("    lend {lent} except:")),
        // The channel's closed first, so a task reading its inbox ends as it would anyway.
        channel("        intrinsics.channel_close(channel__made)"),
        Some(format!("        cut_failed__made = intrinsics.launch_end[{ENDED}](started__made, -1, True, ref cut__made)")),
        channel("        intrinsics.channel_free(channel__made)"),
        // A task that failed or crashed is why the block failed, as by a send it closed: what
        // comes out where the block ends is the task's failure, as when it ends on its own. It's
        // failed with from inside a `match`, which a cleanup's failures being notes on the block's
        // own doesn't look into (see `lend_lowering::cleanup_fails`), so it fails the block instead.
        Some("        match cut__made:".to_owned()),
        Some("            case 1:".to_owned()),
        Some("                fail Crashed(reason=\"the task crashed\")".to_owned()),
        Some("            case 2:".to_owned()),
        Some("                cut_failure__made = cut_failed__made else fail Crashed(reason=\"the task crashed\")".to_owned()),
        Some("                fail cut_failure__made".to_owned()),
        Some("            case _:".to_owned()),
        Some("                pass".to_owned()),
        channel("    intrinsics.channel_close(channel__made)"),
        Some("    mut why__made = 0".to_owned()),
        Some(format!(
            "    failed__made = intrinsics.launch_end[{ENDED}](started__made, nanos__made, False, ref why__made)"
        )),
        channel("    intrinsics.channel_free(channel__made)"),
        Some("    if why__made == 1: fail Crashed(reason=\"the task crashed\")".to_owned()),
        Some("    if why__made == 2:".to_owned()),
        Some("        failure__made = failed__made else fail Crashed(reason=\"the task crashed\")".to_owned()),
        Some("        fail failure__made".to_owned()),
        channel(""),
        channel(&format!("def inbox__made(channel__made: int) -> Inbox[{MESSAGE}]:")),
        channel(&format!("    return Inbox[{MESSAGE}](_channel=channel__made)")),
    ];
    lines.into_iter().flatten().map(|line| line + "\n").collect()
}

/// A `with launch(...)`'s task: its arrow, and what makes its inbox from the source's channel,
/// when it has one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Task {
    arrow: Expr,
    inbox: Option<Expr>,
}

impl crate::checker::HoldsSpan for Task {
    fn holds_span(&self, hit: &dyn Fn(Span) -> bool) -> bool {
        let Task { arrow, inbox } = self;
        arrow.holds_span(hit) || inbox.holds_span(hit)
    }
}

impl Task {
    /// Writes the task's arrow in as the closure the source starts, where its placeholder is, with
    /// its inbox, when it has one, as the receiving end of the channel the source made. It's
    /// written in once the source's own names are hidden, each as `hidden` gives it, so a name of
    /// the caller's the arrow reads is the caller's: none of the source's can take it.
    pub(crate) fn written_in(&self, body: &mut [Stmt], hidden: &dyn Fn(&str) -> String) -> Option<()> {
        let ExprKind::Lambda { params, body: arrow } = &self.arrow.kind else { return None };
        let mut called = arrow.as_ref().clone();
        if let (Some(name), Some(inbox)) = (params.first(), &self.inbox) {
            // The inbox reads the source's channel by its hidden name.
            let mut inbox = inbox.clone();
            fennec_syntax::visit::in_expr(&mut inbox, &mut |expr| {
                if let ExprKind::Name(read) = &mut expr.kind
                    && read == "channel__made"
                {
                    *read = hidden(read);
                }
            });
            // Each use of the arrow's parameter that means it, not one under something inside
            // that names it again.
            fennec_syntax::sight::uses_in_sight_of_expr(
                &mut called,
                std::slice::from_ref(name),
                &mut |expr| {
                    *expr = inbox.clone();
                },
            );
        }
        let closure = Expr {
            kind: ExprKind::Lambda { params: Vec::new(), body: Box::new(called) },
            span: self.arrow.span,
        };
        let mut placed = false;
        fennec_syntax::visit::in_stmts(body, &mut |expr| {
            if matches!(&expr.kind, ExprKind::Name(name) if name == "task__placeholder") {
                *expr = closure.clone();
                placed = true;
            }
        });
        placed.then_some(())
    }
}

impl crate::checker::Checker {
    /// Whether a value of type `ty` is, or holds, a generator: an `Iterator`, among its items,
    /// members or fields, however deep. `seen` stops a type that holds itself.
    pub(crate) fn holds_generator(&mut self, ty: &Type, seen: &mut Vec<String>) -> bool {
        if matches!(ty, Type::Generic(..)) {
            let held: Vec<Type> = self.held_in(ty).into_iter().cloned().collect();
            if held.iter().any(|held| self.holds_generator(held, seen)) {
                return true;
            }
        }
        match ty {
            Type::Iterator(..) => true,
            Type::List(item)
            | Type::Array(item, _)
            | Type::Set(item)
            | Type::Optional(item)
            | Type::Table(item) => self.holds_generator(item, seen),
            Type::Dict(key, value) | Type::Result(key, value) => {
                self.holds_generator(key, seen) || self.holds_generator(value, seen)
            }
            Type::Tuple(items) | Type::Union(items) => {
                items.iter().any(|item| self.holds_generator(item, seen))
            }
            Type::Named(owner) | Type::Generic(owner, _) => {
                if seen.contains(owner) {
                    return false;
                }
                seen.push(owner.clone());
                let Some(info) = self.program.type_info(owner) else { return false };
                let mut fields: Vec<(Option<String>, String)> =
                    info.def.fields.iter().map(|field| (None, field.name.clone())).collect();
                for case in &info.def.cases {
                    fields.extend(
                        case.fields.iter().map(|field| (Some(case.name.clone()), field.name.clone())),
                    );
                }
                let args = self.program.type_args(ty);
                fields.into_iter().any(|(case, field)| {
                    let held = self.field_type(owner, case.as_deref(), &field).substitute(&args);
                    let held = self.settled(&held);
                    self.holds_generator(&held, seen)
                })
            }
            _ => false,
        }
    }
}

/// What `launch(work(job))` and `launch(work)` are told: the task is an arrow, which makes the call.
fn not_an_arrow(task: &Expr) -> Diagnostic {
    let problem = Diagnostic::new("`launch` takes an arrow: the call you'd write anyway", task.span);
    let written = fennec_syntax::short_text(task);
    match (&task.kind, written) {
        (ExprKind::Call { .. }, Some(call)) => {
            let start = Span { start: task.span.start, end: task.span.start };
            problem.with_hint(format!("write `with launch(() => {call})?:`"), start, "() => ")
        }
        (ExprKind::Name(_) | ExprKind::Attr { .. }, Some(name)) => problem.with_help(format!(
            "write the call, as `with launch(() => {name}(...))?:`, or `(inbox) => {name}(inbox, ...)` for a task with an inbox"
        )),
        _ => problem.with_help(
            "write `() => work(...)`, or `(inbox) => work(inbox, ...)` for a task with an inbox",
        ),
    }
}
