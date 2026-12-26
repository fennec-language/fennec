//! Looping over things, and generators. A generator runs on a thread of its own, with names of
//! its own, and it and whoever reads it take turns: the reader asks for an item and waits, and
//! the generator runs to its next `yield` and waits. Only one of them ever runs, so a run is the
//! same every time.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use fennec_syntax::{Expr, ExprKind, FnDef, Span};

use super::{Binding, Flow, Interp, Run, Shared, crash, lost, unsupported};
use crate::value::{Cap, Held, Stream, Text, Value};

/// The most generators that may be running at once.
const MOST_GENERATORS: usize = 1_000;

/// Each generator's thread's stack.
const GENERATOR_STACK: usize = 64 << 20;

/// Where items come from, one at a time.
#[derive(Debug)]
pub(crate) enum Source {
    Items(std::vec::IntoIter<Value>),
    Gen(GenLink),
    /// `enumerate` over a generator.
    Numbered(Box<Source>, i64),
    /// `zip` with a generator.
    Paired(Box<Source>, Box<Source>),
    /// Another stream, read on from where it is, by `enumerate` or `zip`, which start it when
    /// they're first asked for an item, as compiled code's do: at the call, the place held here
    /// until then.
    /// Rests on: unpromised zip-and-enumerate-start-at-call.
    Of(Stream, Option<Span>),
    /// The lines of a file a `with` lent, read one at a time as they're asked for.
    Lines(FileLines),
}

/// Where a file's `lines()` reads from: the file system, the file's handle, and where `lines()`
/// was called, which a failure to read is said to be.
#[derive(Debug)]
pub(crate) struct FileLines {
    pub(crate) disk: Arc<Mutex<super::disk::Disk>>,
    pub(crate) handle: i64,
    pub(crate) span: Span,
    /// How many `parallel` rounds and launched tasks had started when it was made.
    pub(crate) made: u64,
}

/// What a reader asks of a generator stopped at a `yield`.
#[derive(Debug)]
pub(crate) enum Ask {
    /// Its next item.
    Next,
    /// That it leave: it goes on as if the `yield` were a `return`, so each `with` it's in runs
    /// its cleanup.
    Leave,
}

/// The reader's end of a generator.
#[derive(Debug)]
pub(crate) struct GenLink {
    resume: Option<Sender<Ask>>,
    items: Receiver<Msg>,
    done: bool,
    /// Whether it's been asked for an item, which starts it.
    started: bool,
    thread: Option<std::thread::JoinHandle<()>>,
    /// How many `parallel` rounds and launched tasks had started when it was made.
    made: u64,
    /// Whether it's a generator function's that can fail. Such a generator stays in the function
    /// that made it, so its last owner lets go of it where compiled code frees it.
    /// Rests on: unpromised generator-let-go-runs-cleanups-where-freed.
    can_fail: bool,
    /// Where its generator function is written, which a stop for its cleanup failing names, as
    /// compiled code's does.
    /// Rests on: unpromised generator-cleanup-failure-stops-naming-its-function.
    written_at: Span,
}

thread_local! {
    /// Whether what's let go of now is let go of where compiled code frees it: a function's names
    /// as it ends, or a name's value as it's given another.
    /// Rests on: unpromised generator-let-go-runs-cleanups-where-freed.
    static LETTING_GO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// What came of the generators let go of then, for the interpreter to act on.
    static LET_GO: std::cell::RefCell<Option<LetGo>> = const { std::cell::RefCell::new(None) };
    /// Which of `zip`'s two sides failed last, 0 or 1, for a loop to wrap the failure as that
    /// side's `? from` says.
    static FAILED_SIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Which of `zip`'s two sides failed since this was last asked, taking it.
pub(crate) fn failed_side() -> Option<usize> {
    FAILED_SIDE.with(std::cell::Cell::take)
}

/// Marks a failure as `zip`'s side `side`.
fn failed_on(side: usize, flow: Flow) -> Flow {
    FAILED_SIDE.with(|failed| failed.set(Some(side)));
    flow
}

/// What came of letting go of a generator partway, where it ran its cleanup.
pub(crate) enum LetGo {
    /// Its cleanup failed with this, which stops the program, as compiled code's free does, naming
    /// where the generator function is written.
    /// Rests on: unpromised generator-cleanup-failure-stops-naming-its-function.
    Failed(Value, Span),
    /// Something the oracle doesn't model came of it, or a budget gone past.
    Refused(super::Refusal),
    /// It ran its cleanup and ended.
    Ended,
}

/// Runs `let_go`, which lets go of a function's names or a name's value, as compiled code frees
/// them: a generator that can fail let go of partway leaves at its `yield`, running the cleanup
/// of each `with` it's in, then and there. What came of it, if one did.
/// Rests on: unpromised generator-let-go-runs-cleanups-where-freed.
pub(crate) fn letting_go(let_go: impl FnOnce()) -> Option<LetGo> {
    let before = LETTING_GO.with(|flag| flag.replace(true));
    let_go();
    LETTING_GO.with(|flag| flag.set(before));
    LET_GO.with(|slot| slot.borrow_mut().take())
}

/// What a generator sends its reader.
#[derive(Debug)]
pub(crate) enum Msg {
    Item(Value),
    End,
    Stopped(Flow),
}

/// The generator's end: where it sends items, and where it's asked for the next.
pub(crate) struct YieldSide {
    items: Sender<Msg>,
    resume: Receiver<Ask>,
}

impl Drop for GenLink {
    /// Letting go of a generator lets its thread go: it wakes, finds nobody asking, and ends,
    /// running nothing more of the program. One that can fail, let go of partway where compiled
    /// code frees it, leaves at its `yield` instead, running each `with`'s cleanup.
    /// Rests on: unpromised generator-let-go-runs-cleanups-where-freed.
    fn drop(&mut self) {
        if self.can_fail && self.started && !self.done && LETTING_GO.with(std::cell::Cell::get) {
            self.leave_for_good();
        }
        self.resume.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl GenLink {
    /// Lets it go for good as compiled code's free does, keeping what came of it. Two let go of at
    /// once run their cleanups in an order compiled code doesn't promise, so that's refused.
    /// Rests on: unpromised generator-let-go-runs-cleanups-where-freed.
    fn leave_for_good(&mut self) {
        let came = match self.let_go() {
            None => LetGo::Ended,
            Some(Flow::Fail(error, _)) => LetGo::Failed(error, self.written_at),
            Some(Flow::Unsupported(why)) => LetGo::Refused(why),
            Some(_) => LetGo::Refused("a generator let go of whose cleanup crashed".into()),
        };
        LET_GO.with(|slot| {
            let mut slot = slot.borrow_mut();
            let earlier = slot.take();
            *slot = Some(match earlier {
                None => came,
                Some(_) => LetGo::Refused(
                    "two generators let go of at once, whose cleanups run in an order compiled code doesn't promise"
                        .into(),
                ),
            });
        });
    }
}

/// Refuses reading, inside a `parallel` round or a launched task, something made before it started:
/// what runs beside it could read it too, each reading on from wherever the other left it.
fn read_in_round(shared: &Shared, made: u64) -> Run<()> {
    match shared.reads_since() {
        Some(started) if made < started => {
            unsupported("a generator made outside a `parallel` round or a launched task, read inside it")
        }
        _ => Ok(()),
    }
}

impl GenLink {
    fn next(&mut self, shared: &Shared) -> Run<Option<Value>> {
        read_in_round(shared, self.made)?;
        if self.done {
            return Ok(None);
        }
        let asked = self.resume.as_ref().is_some_and(|resume| resume.send(Ask::Next).is_ok());
        if !asked {
            self.done = true;
            return unsupported("a generator stopped");
        }
        self.started = true;
        match self.items.recv() {
            Ok(Msg::Item(value)) => Ok(Some(value)),
            Ok(Msg::End) => {
                self.done = true;
                Ok(None)
            }
            Ok(Msg::Stopped(flow)) => {
                self.done = true;
                Err(flow)
            }
            Err(_) => {
                self.done = true;
                unsupported("a generator's thread stopped")
            }
        }
    }
}

impl GenLink {
    /// Lets go of a generator stopped at a `yield`, as a loop it was made for does when it's left
    /// early: it leaves as if by `return`, running the cleanup of each `with` it's in. What it
    /// failed with or how it stopped as it left, if it didn't leave cleanly. One never started, or
    /// finished, has nothing to run.
    pub(crate) fn let_go(&mut self) -> Option<Flow> {
        if self.done || !self.started {
            return None;
        }
        self.done = true;
        let asked = self.resume.as_ref().is_some_and(|resume| resume.send(Ask::Leave).is_ok());
        if !asked {
            return Some(Flow::Unsupported("a generator stopped".into()));
        }
        match self.items.recv() {
            Ok(Msg::End | Msg::Stopped(Flow::Return(_))) => None,
            Ok(Msg::Stopped(flow)) => Some(flow),
            Ok(Msg::Item(_)) => Some(Flow::Unsupported("a generator gave an item as it was let go".into())),
            Err(_) => Some(Flow::Unsupported("a generator's thread stopped".into())),
        }
    }
}

/// Lets go of each generator a loop owns in what it reads, the last first: the one it goes over,
/// or each made right inside `enumerate` or `zip`, as each is held by nothing else. What each
/// failed with or how it stopped as it left goes in `failures`, in that order, with which of
/// `zip`'s arguments it is, from `at`.
pub(crate) fn let_go_owned(source: &Arc<Mutex<Source>>, failures: &mut Vec<(usize, Flow)>, at: usize) {
    if Arc::strong_count(source) > 1 {
        return;
    }
    let Ok(mut source) = source.lock() else {
        failures.push((at, Flow::Unsupported("a generator was lost".into())));
        return;
    };
    source.let_go(failures, at);
}

impl Source {
    fn let_go(&mut self, failures: &mut Vec<(usize, Flow)>, at: usize) {
        match self {
            Source::Gen(link) => failures.extend(link.let_go().map(|flow| (at, flow))),
            Source::Numbered(inner, _) => inner.let_go(failures, at),
            Source::Paired(first, second) => {
                second.let_go(failures, 1);
                first.let_go(failures, 0);
            }
            Source::Of(stream, _) => let_go_owned(&stream.source, failures, at),
            Source::Items(_) | Source::Lines(_) => {}
        }
    }

    fn next(&mut self, shared: &Shared) -> Run<Option<Value>> {
        match self {
            Source::Items(items) => Ok(items.next()),
            Source::Gen(link) => link.next(shared),
            Source::Numbered(inner, at) => match inner.next(shared)? {
                Some(item) => {
                    let numbered = Value::Tuple(Held::new(vec![Value::Int(*at), item]));
                    *at += 1;
                    Ok(Some(numbered))
                }
                None => Ok(None),
            },
            Source::Paired(left, right) => {
                let Some(first) = left.next(shared).map_err(|flow| failed_on(0, flow))? else {
                    return Ok(None);
                };
                let Some(second) = right.next(shared).map_err(|flow| failed_on(1, flow))? else {
                    return Ok(None);
                };
                Ok(Some(Value::Tuple(Held::new(vec![first, second]))))
            }
            Source::Of(stream, start) => {
                if let Some(at) = start.take() {
                    stream.start(at)?;
                }
                let Ok(mut source) = stream.source.lock() else { return lost("a generator was lost") };
                source.next(shared)
            }
            Source::Lines(lines) => {
                read_in_round(shared, lines.made)?;
                let Ok(mut disk) = lines.disk.lock() else { return lost("the file system was lost") };
                let read = disk.read_line(lines.handle);
                drop(disk);
                super::files::done(read, lines.span).map(|line| line.map(|text| Value::Str(text.into())))
            }
        }
    }
}

impl Stream {
    /// Starts going over it at `at`, which a generator allows once: a second start stops the
    /// program, in compiled code's words.
    /// Rests on: unpromised runtime-stop-words.
    pub(crate) fn start(&self, at: Span) -> Run<()> {
        if self.used.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return crash("this generator has already been used", at);
        }
        Ok(())
    }
}

/// What a generator expression goes over, worked out as it's made.
enum Over {
    /// The rounds of a `parallel` call, by the item each takes.
    Rounds(Vec<Value>),
    Items(Value),
}

/// What a loop goes over.
pub(crate) enum Items {
    List(std::vec::IntoIter<Value>),
    Stream(Stream),
    /// A task's inbox, read from its channel until it's closed and empty, waiting as it does.
    Channel(i64),
}

impl Interp {
    /// The items of something a loop goes over: a list's, a set's, a dict's keys, a string's
    /// characters, or a generator's, as they're asked for.
    pub(crate) fn items_of(&mut self, over: Value, span: Span) -> Run<Items> {
        Ok(Items::List(match over {
            Value::List(items) | Value::Tuple(items) | Value::Set(items) => items.into_iter(),
            Value::Dict(pairs) => pairs.into_iter().map(|(key, _)| key).collect::<Vec<_>>().into_iter(),
            Value::Str(text) => {
                text.chars().map(|c| Value::Str(Text::from(c.to_string()))).collect::<Vec<_>>().into_iter()
            }
            Value::Bytes(data) => {
                data.into_iter().map(|byte| Value::Int(i64::from(byte))).collect::<Vec<_>>().into_iter()
            }
            Value::Table(table) => {
                table.slots.into_iter().filter_map(|slot| slot.item).collect::<Vec<_>>().into_iter()
            }
            Value::Stream(stream) => {
                stream.start(span)?;
                return Ok(Items::Stream(stream));
            }
            Value::Channel(crate::value::Channel { sends: false, number }) => {
                return Ok(Items::Channel(number));
            }
            Value::Cap(Cap::Args(given)) => {
                given.iter().map(|arg| Value::Str(Text::from(arg.clone()))).collect::<Vec<_>>().into_iter()
            }
            Value::Instance(instance) => match self.program.method(&instance.ty, "iter") {
                Some(def) => {
                    let receiver = super::calls::Receiver::Value(Value::Instance(instance));
                    let made = self.call_def(def, None, Some(receiver), Vec::new(), span)?;
                    return self.items_of(made, span);
                }
                None => return unsupported(format!("looping over a {}", instance.ty)),
            },
            other => return unsupported(format!("looping over a {}", other.kind())),
        }))
    }

    pub(crate) fn next_item(&mut self, items: &mut Items) -> Run<Option<Value>> {
        self.tick()?;
        match items {
            Items::List(items) => Ok(items.next()),
            Items::Stream(stream) => {
                let Ok(mut source) = stream.source.lock() else { return lost("a generator was lost") };
                source.next(&self.shared)
            }
            Items::Channel(number) => {
                let (message, why) = self.channel_receive(*number, -1)?;
                Ok((why == 0).then_some(message))
            }
        }
    }

    /// Every item of something a loop goes over, at once.
    pub(crate) fn all_items(&mut self, over: Value, span: Span) -> Run<Vec<Value>> {
        let mut items = self.items_of(over, span)?;
        let mut all = Vec::new();
        while let Some(item) = self.next_item(&mut items)? {
            all.push(item);
            if all.len() > super::MOST_ITEMS {
                return super::past_budget("ran too long: a generator too long");
            }
        }
        Ok(all)
    }

    /// A stream over a source made here.
    pub(crate) fn stream_of(source: Source, shown: Option<String>) -> Value {
        let used = Arc::new(std::sync::atomic::AtomicBool::new(false));
        Value::Stream(Stream { source: Arc::new(Mutex::new(source)), shown, used })
    }

    /// Whether a loop's items come from a stream, a generator's among them.
    pub(crate) fn is_stream_items(items: &Items) -> bool {
        matches!(items, Items::Stream(_))
    }

    /// Whether a value is a stream, whose items are made as they're asked for.
    pub(crate) fn is_stream(value: &Value) -> bool {
        matches!(value, Value::Stream(_))
    }

    /// The source a stream reads, for `enumerate` and `zip` to read on from.
    pub(crate) fn source_of(&mut self, value: Value, span: Span) -> Run<Source> {
        match value {
            Value::Stream(stream) => Ok(Source::Of(stream, Some(span))),
            other => Ok(match self.items_of(other, span)? {
                Items::List(items) => Source::Items(items),
                // Its `iter` made it, for this alone, so it's started already.
                Items::Stream(stream) => Source::Of(stream, None),
                Items::Channel(_) => return unsupported("`enumerate` or `zip` over an inbox"),
            }),
        }
    }

    /// Calling a function that yields: a generator that runs its body when first asked.
    pub(crate) fn generator_from_def(
        &mut self,
        def: &'static FnDef,
        vars: Vec<(String, Binding)>,
        shown: Option<String>,
    ) -> Run<Value> {
        // The checker refuses a generator taking `ref` since #2273, so a program the oracle loads
        // never has one: this holds the line if that ever changes.
        if vars.iter().any(|(_, binding)| matches!(binding, Binding::Ref(_))) {
            return unsupported("a generator with a `ref` parameter");
        }
        let mut link = self.spawn(move |interp| {
            let previous = interp.push_frame(vars, None)?;
            let ran = interp.block(&def.body);
            interp.pop_frame(previous);
            match ran {
                Ok(()) | Err(Flow::Return(_)) => Ok(()),
                Err(other) => Err(other),
            }
        })?;
        link.can_fail = def.fails.is_some();
        link.written_at = def.span;
        Ok(Interp::stream_of(Source::Gen(link), shown))
    }

    /// A generator expression kept to use later: what it goes over is worked out now, as in Python,
    /// and what the rest of it reads is copied now, as it was made.
    pub(crate) fn generator_of(&mut self, expr: &'static Expr) -> Run<Value> {
        let ExprKind::Comprehension { elem, names, iter, cond, .. } = &expr.kind else {
            return unsupported("a generator that isn't one");
        };
        let mut reads: Vec<&'static Expr> = vec![elem];
        reads.extend(cond.as_deref());
        // The source first: what it changes by `ref`, the rest reads as changed.
        let over = match self.parallel_call(iter)? {
            Some(call) => Over::Rounds(self.parallel_items(call)?),
            None => Over::Items(self.eval(iter)?),
        };
        let captured = self.captured(&reads, &[])?;
        let shown = self.program.type_at(expr.span).map(super::calls::shown_type);
        let link = self.spawn(move |interp| {
            let vars = captured.into_iter().map(|(name, value)| (name, Binding::Value(value))).collect();
            let previous = interp.push_frame(vars, None)?;
            let ran = match over {
                Over::Rounds(items) => interp.yield_parallel(elem, names, items, cond.as_deref()),
                Over::Items(over) => {
                    interp.each_over(elem, names, (over, iter.span), cond.as_deref(), &mut |interp, item| {
                        interp.yield_value(item)?;
                        Ok(true)
                    })
                }
            };
            interp.pop_frame(previous);
            ran
        })?;
        Ok(Interp::stream_of(Source::Gen(link), shown))
    }

    /// Runs `each` on every item a generator expression makes, here and now, until it says to
    /// stop: for a builtin the expression is written straight into, which reads it at once.
    pub(crate) fn each_of(
        &mut self,
        elem: &'static Expr,
        names: &'static [String],
        iter: &'static Expr,
        cond: Option<&'static Expr>,
        each: &mut dyn FnMut(&mut Interp, Value) -> Run<bool>,
    ) -> Run<()> {
        let over = self.eval(iter)?;
        self.each_over(elem, names, (over, iter.span), cond, each)
    }

    /// `each_of` over what's already worked out, written at `at`.
    fn each_over(
        &mut self,
        elem: &'static Expr,
        names: &'static [String],
        (over, at): (Value, Span),
        cond: Option<&'static Expr>,
        each: &mut dyn FnMut(&mut Interp, Value) -> Run<bool>,
    ) -> Run<()> {
        let mut items = self.items_of(over, at)?;
        let mark = self.frame()?.vars.len();
        let ran = (|| {
            while let Some(item) = self.next_item(&mut items)? {
                self.bind_fresh(names, item)?;
                let keep = match cond {
                    Some(cond) => self.truth(cond)?,
                    None => true,
                };
                if keep {
                    let made = self.eval(elem)?;
                    if !each(self, made)? {
                        break;
                    }
                }
                if let Ok(frame) = self.frame_mut() {
                    frame.vars.truncate(mark);
                }
            }
            Ok(())
        })();
        if let Ok(frame) = self.frame_mut() {
            frame.vars.truncate(mark);
        }
        ran
    }

    /// Runs `body` on a thread of its own as a generator, which starts when it's first asked
    /// for an item.
    fn spawn(&mut self, body: impl FnOnce(&mut Interp) -> Run<()> + Send + 'static) -> Run<GenLink> {
        let shared = Arc::clone(&self.shared);
        if shared.threads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= MOST_GENERATORS {
            shared.threads.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return super::past_budget("ran too long: too many generators at once");
        }
        let actor = (self.actor, self.rounds_as.clone());
        let (items, read) = channel();
        let (resume, asked) = channel();
        let thread = std::thread::Builder::new().stack_size(GENERATOR_STACK).spawn(move || {
            super::walks_within(GENERATOR_STACK);
            generator_thread(&shared, actor, YieldSide { items, resume: asked }, body);
        });
        let Ok(thread) = thread else {
            self.shared.threads.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return unsupported("a generator's thread couldn't start");
        };
        let made = self.shared.rounds_started.load(std::sync::atomic::Ordering::SeqCst);
        Ok(GenLink {
            resume: Some(resume),
            items: read,
            done: false,
            started: false,
            thread: Some(thread),
            made,
            can_fail: false,
            written_at: Span::default(),
        })
    }

    /// In a generator: hands its reader an item, then waits to be asked for the next.
    pub(crate) fn yield_value(&mut self, value: Value) -> Run<()> {
        if self.holding > 0 {
            return unsupported("a `yield` inside a `lock`");
        }
        let Some(side) = &self.yields else { return unsupported("`yield` outside a generator") };
        if side.items.send(Msg::Item(value)).is_err() {
            return Err(Flow::Abandoned);
        }
        match side.resume.recv() {
            Ok(Ask::Next) => Ok(()),
            // Let go of by the loop it was made for: it leaves as a `return` here would.
            Ok(Ask::Leave) => Err(Flow::Return(Value::Unit)),
            Err(_) => Err(Flow::Abandoned),
        }
    }
}

fn generator_thread(
    shared: &Arc<Shared>,
    (actor, rounds_as): (usize, Vec<Option<usize>>),
    side: YieldSide,
    body: impl FnOnce(&mut Interp) -> Run<()>,
) {
    if matches!(side.resume.recv(), Ok(Ask::Next)) {
        let items = side.items.clone();
        let mut interp = Interp::new(Arc::clone(shared), Some(side));
        // It runs for whoever reads it, `main` or a task, and waits as they do, and for the
        // `parallel` round it was made in, if it was.
        interp.actor = actor;
        interp.rounds_as = rounds_as;
        match body(&mut interp) {
            Ok(()) => {
                let _ = items.send(Msg::End);
            }
            Err(Flow::Abandoned) => {}
            Err(other) => {
                let _ = items.send(Msg::Stopped(other));
            }
        }
    }
    shared.threads.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
}
