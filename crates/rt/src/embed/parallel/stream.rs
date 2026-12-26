//! Ordered streams: `(f(x) for x in parallel(xs))`, read in order while workers run ahead.
//!
//! The list's positions are cut into chunks as for a comprehension: of about 16 KB of items, or
//! fewer where each takes a loop or a call to make.
//! Workers run the chunks ahead of the reader, at most a window of them: twice the pool's
//! threads. The reader takes each chunk's items as a list of its own, in order, and taking one
//! lets the workers start another, so a slow reader holds them back rather than results piling
//! up. A chunk no worker has started when the reader gets to it, the reader runs itself, so a
//! stream too small for threads, or read on a worker, never waits for one.
//!
//! A stream is a number native code holds, looked up in the reading thread's table of its
//! streams, so a number the runtime didn't give out reads as a stream that has ended. The list
//! and `env` belong to the reader, who keeps them until it ends the stream.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use fennec_syntax::Diagnostic;

use super::super::table::Table;
use super::super::{State, attempt, guarded, heap, lists, set_failed, threads, with};
use super::{MapBody, Weight, extent, number, pool};

/// Where a chunk is.
enum Slot {
    /// Not started: whichever thread gets to it first runs it.
    Waiting,
    Running,
    /// Run: its items (0 when it failed), what a worker made that the reader adopts, and its
    /// failure.
    Done {
        items: i64,
        made: Vec<Box<[u64]>>,
        failure: Option<Diagnostic>,
    },
}

/// The chunks from the next one the reader takes, up to the window's end.
struct Chunks {
    /// The number of the chunk at the front of `slots`.
    first: usize,
    slots: VecDeque<Slot>,
    /// Whether the reader has ended the stream, so chunks not started never will be.
    ended: bool,
}

impl Chunks {
    fn slot(&mut self, at: usize) -> Option<&mut Slot> {
        at.checked_sub(self.first).and_then(|i| self.slots.get_mut(i))
    }
}

struct Stream {
    body: MapBody,
    /// The closure the reader's own chunks run, and the copy of it that the workers' do.
    env: i64,
    copy: i64,
    /// What the copy is and holds, which the workers read while the reader goes on with its own
    /// blocks. `None` when none run ahead, and once the stream has ended.
    lent: Mutex<Option<Arc<Table>>>,
    element: i64,
    length: usize,
    chunk: usize,
    /// How many chunks run ahead of the reader on the pool: 0 when none do.
    window: usize,
    /// The thread reading the stream, which adopts what the chunks make.
    reader: u16,
    /// The capture of the test reading the stream, if a test is, for what its chunks print.
    capture: Option<Arc<crate::fakes::Capture>>,
    /// The stream, as a task of the one reading it, for naming its chunks' entries in a recording
    /// or a replay: each chunk as a `parallel` call's range is, by where it starts. `None` in a
    /// normal run.
    task: Option<crate::replay::Task>,
    /// In a replay, the chunks that ran in the recording, the ones the reader took and any that
    /// ran ahead of it: only those run, and all of them do, so what they did happens again.
    /// `None` otherwise.
    recorded: Option<Vec<usize>>,
    chunks: Mutex<Chunks>,
    /// In a replay, whether the recording said a stop or a cancel cut a chunk short: the reader
    /// was then, and its end is to be as quiet as the run's (#1949).
    chunks_stopped: std::sync::atomic::AtomicBool,
    /// Signalled whenever a chunk is done.
    done: Condvar,
}

/// What a stream's entry saying which of its chunks ran is called, in a recording or a replay.
const RAN: &str = "ran";

thread_local! {
    /// This thread's streams, by the number native code holds.
    static STREAMS: RefCell<HashMap<i64, Arc<Stream>>> = RefCell::new(HashMap::new());
    static NEXT: Cell<i64> = const { Cell::new(1) };
}

impl Stream {
    /// On the reader, in a replay: marks it as its recording said a chunk was cut short, if one was.
    fn stopped_as_its_chunk_was(&self) {
        if self.chunks_stopped.load(std::sync::atomic::Ordering::Acquire) {
            crate::replay::mark_stopped();
        }
    }

    fn lock(&self) -> MutexGuard<'_, Chunks> {
        self.chunks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn count(&self) -> usize {
        self.length.div_ceil(self.chunk)
    }

    /// Runs chunk `at` on this thread, unless another thread has started it or the stream has
    /// ended. In a replay, a chunk the recording never ran is left for the reader, who runs only
    /// the ones it takes.
    fn run(&self, at: usize, by_reader: bool) {
        if !by_reader && self.recorded.as_ref().is_some_and(|ran| !ran.contains(&at)) {
            return;
        }
        {
            let mut chunks = self.lock();
            let ended = chunks.ended;
            let Some(slot) = chunks.slot(at) else { return };
            if ended || !matches!(slot, Slot::Waiting) {
                return;
            }
            *slot = Slot::Running;
        }
        let done = self.make(at);
        // Kept even once the stream has ended, for the reader ending it to free.
        if let Some(slot) = self.lock().slot(at) {
            *slot = done;
        }
        self.done.notify_all();
    }

    /// Chunk `at`'s items, made on this thread.
    fn make(&self, at: usize) -> Slot {
        let from = at * self.chunk;
        let to = (from + self.chunk).min(self.length);
        let since = threads::made_scope_starts();
        // What was running printed goes out first, under its own name, as a range's does.
        if crate::replay::active() {
            super::super::write_kept_output();
        }
        let mut was = crate::replay::range(self.task.as_ref(), from);
        crate::replay::swap(&mut was);
        let mut capture = self.capture.clone();
        super::super::swap_capture(&mut capture);
        // A worker reads the copy lent for it, never the reader's blocks, which it's changing.
        let lent = (threads::index() != self.reader).then(|| self.lent());
        let away = lent.is_some();
        if let Some(lent) = lent {
            pool::range_starts(lent);
        }
        let mut items = lists::new(self.element, number(to - from));
        let thread = i64::from(threads::index());
        // A chunk the reader runs while a failure of its own is on its way out, as a replay's
        // chunks run at the stream's end are, runs with the flag clear, and the reader's failure
        // is put back after: the chunk's checks mustn't see it, nor its failure take its place.
        let pending = super::super::failed().then(|| with(|state| state.failure.take()));
        set_failed(0);
        let mut failure = None;
        let env = if away { self.copy } else { self.env };
        let mut code = (self.body)(env, number(from), number(to), thread, items);
        if away {
            code |= Self::ends_away(items, code);
        }
        if code != 0 {
            heap::free(items);
            items = 0;
            failure = with(|state| state.failure.take());
            set_failed(0);
        }
        if let Some(held) = pending {
            with(|state| state.failure = held);
            set_failed(1);
        }
        threads::made_scope_ends(!away);
        let made = if away { threads::hand_over(since) } else { Vec::new() };
        if away {
            // How its owners changed comes to nothing: what's kept of it was copied.
            pool::range_ends();
        }
        // What it printed is written before the reader can see it's done, so what the reader
        // prints after the stream comes after it, as for a range, and under the chunk's own name
        // in a recording or a replay.
        super::super::write_kept_output();
        super::super::swap_capture(&mut capture);
        crate::replay::swap(&mut was);
        if was.as_ref().is_some_and(crate::replay::Task::was_stopped) {
            self.chunks_stopped.store(true, std::sync::atomic::Ordering::Release);
        }
        Slot::Done { items, made, failure }
    }

    /// What's lent to the workers, while the stream runs.
    fn lent(&self) -> Option<Arc<Table>> {
        self.lent.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Ends a chunk's body on a worker, which gave back `code`: what `items` hold of what's lent
    /// is copied, as the reader keeps them past the loan. 1 if that failed.
    fn ends_away(items: i64, code: i64) -> i64 {
        // Generators let go of partway are closed here, where they ran.
        heap::run_abandons();
        if code != 0 {
            // Temporaries of the call it failed in go while their blocks are this thread's.
            with(|state| {
                state.temps.clear();
                state.let_go();
            });
            return 0;
        }
        if with(|state| state.heap.keeps_lent()) {
            return attempt(|state: &mut State| {
                guarded::copy_lent_in(state, items.cast_unsigned())?;
                Ok(0)
            });
        }
        0
    }

    /// Starts chunk `at` on the pool.
    fn start(self: &Arc<Self>, at: usize) {
        let stream = Arc::clone(self);
        pool::spawn(move || stream.run(at, false));
    }

    /// The next chunk, once it's done: run here if no thread has started it. With it taken,
    /// the window moves on by one, and the chunk now at its end starts on the pool.
    fn take(self: &Arc<Self>) -> Option<Slot> {
        // For a test, the reader leaves every chunk in its window to the workers, and waits for
        // them all, so chunks always run ahead of it. Not on a worker, which might be the one a
        // chunk waits for, nor in a replay, where only the chunks the recording ran are run.
        let waits =
            self.window > 0 && pool::streams_run_ahead() && !pool::on_worker() && self.recorded.is_none();
        let mut chunks = self.lock();
        loop {
            if chunks.ended {
                return None;
            }
            if waits && chunks.slots.iter().any(|slot| !matches!(slot, Slot::Done { .. })) {
                super::super::write_kept_output();
                chunks = self.done.wait(chunks).unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            let at = chunks.first;
            match chunks.slots.front() {
                None => return None,
                Some(Slot::Waiting) => {
                    drop(chunks);
                    self.run(at, true);
                    chunks = self.lock();
                }
                Some(Slot::Running) => {
                    // What's been printed comes out before this thread waits.
                    super::super::write_kept_output();
                    chunks = self.done.wait(chunks).unwrap_or_else(PoisonError::into_inner);
                }
                Some(Slot::Done { .. }) => break,
            }
        }
        let taken = chunks.slots.pop_front();
        chunks.first += 1;
        let next = chunks.first + chunks.slots.len();
        let more = next < self.count();
        if more {
            chunks.slots.push_back(Slot::Waiting);
        }
        drop(chunks);
        if more && self.window > 0 {
            self.start(next);
        }
        taken
    }
}

/// Starts the stream of what `body` makes of a list's items, whose number is given back, and its
/// first chunks on the pool.
pub(super) fn start(list: i64, (body, env): (MapBody, i64), element: i64, weight: Weight) -> i64 {
    let task = crate::replay::child();
    let (length, words) = with(|state| extent(state, list)).unwrap_or((0, 1));
    let window = pool::window(length, length * words, weight == Weight::Heavy);
    // What holds something that can't be copied, as a generator, is the reader's alone to run.
    let copied = if window > 0 { super::copied_to_lend(env) } else { None };
    let window = if copied.is_some() { window } else { 0 };
    let (copy, lent) = copied.map_or((0, None), |(copy, table)| (copy, Some(Arc::new(*table))));
    let chunk = weight.chunk(length, words);
    let ahead = window.max(1).min(length.div_ceil(chunk));
    let slots = (0..ahead).map(|_| Slot::Waiting).collect();
    let stream = Arc::new(Stream {
        body,
        env,
        copy,
        lent: Mutex::new(lent),
        element,
        length,
        chunk,
        window,
        reader: threads::index(),
        capture: super::super::capture_here(),
        recorded: task
            .as_ref()
            .and_then(|task| crate::replay::logged_numbers(&task.name(), RAN))
            .map(|ran| ran.into_iter().filter_map(|at| usize::try_from(at).ok()).collect()),
        task,
        chunks: Mutex::new(Chunks { first: 0, slots, ended: false }),
        chunks_stopped: std::sync::atomic::AtomicBool::new(false),
        done: Condvar::new(),
    });
    if window > 0 {
        // What the reader printed before the stream comes out before anything its chunks print,
        // as for a range: a worker writes its chunk's output as soon as the chunk is done.
        super::super::write_kept_output();
        (0..ahead).for_each(|at| stream.start(at));
    }
    let number = NEXT.get();
    NEXT.set(number + 1);
    STREAMS.with_borrow_mut(|streams| streams.insert(number, stream));
    number
}

/// `fennec_stream_next(stream, out) -> i64`: the next chunk's items, in order, as a list
/// owned once by the reader, written into `out`, or 0 once there are no more. Gives back 0, or
/// 1 when the chunk failed, after every chunk before it was read. A stream that failed has no
/// more.
pub extern "C" fn stream_next(stream: i64, out: &mut i64) -> i64 {
    *out = 0;
    let Some(stream) = STREAMS.with_borrow(|streams| streams.get(&stream).cloned()) else { return 0 };
    let Some(Slot::Done { items, made, failure }) = stream.take() else { return 0 };
    adopt(made);
    stream.stopped_as_its_chunk_was();
    let Some(failure) = failure else {
        *out = items;
        return 0;
    };
    stream.lock().ended = true;
    attempt(|_: &mut State| -> Result<i64, Diagnostic> { Err(failure) }).max(1)
}

/// `fennec_stream_end(stream)`: ends a stream, read to its end or not. Chunks not started
/// never will be; the reader waits for those running, and frees what every chunk not read
/// made.
pub extern "C" fn stream_end(stream: i64) {
    let Some(stream) = STREAMS.with_borrow_mut(|streams| streams.remove(&stream)) else { return };
    stream.stopped_as_its_chunk_was();
    let mut chunks = stream.lock();
    chunks.ended = true;
    super::super::write_kept_output();
    while chunks.slots.iter().any(|slot| matches!(slot, Slot::Running)) {
        chunks = stream.done.wait(chunks).unwrap_or_else(PoisonError::into_inner);
    }
    let first = chunks.first;
    let slots = std::mem::take(&mut chunks.slots);
    drop(chunks);
    let ran_ahead: Vec<usize> = slots
        .iter()
        .enumerate()
        .filter(|(_, slot)| matches!(slot, Slot::Done { .. }))
        .map(|(at, _)| first + at)
        .collect();
    // In a recording, which chunks ran: those the reader took, and those that ran ahead of it.
    if let Some(task) = &stream.task {
        let ran: Vec<u64> =
            (0..first).chain(ran_ahead.iter().copied()).filter_map(|at| u64::try_from(at).ok()).collect();
        crate::replay::log_numbers(&task.name(), RAN, &ran);
    }
    // In a replay, the chunks that ran ahead in the recording and haven't here run now, so what
    // they did happens again.
    let behind: Vec<usize> = stream
        .recorded
        .iter()
        .flatten()
        .copied()
        .filter(|at| *at >= first && !ran_ahead.contains(at))
        .collect();
    for at in behind {
        if let Slot::Done { items, made, .. } = stream.make(at) {
            adopt(made);
            if items != 0 {
                heap::free(items);
            }
        }
    }
    for slot in slots {
        if let Slot::Done { items, made, .. } = slot {
            adopt(made);
            if items != 0 {
                heap::free(items);
            }
        }
    }
    let lent = stream.lent.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(lent) = lent {
        // The copy is the reader's to let go of, now nothing else reads it.
        adopt(super::sole(lent).into_blocks().collect());
        if stream.copy != 0 {
            with(|state| heap::release(state, stream.copy.cast_unsigned()));
        }
    }
}

/// Takes over blocks a chunk's thread handed over. A worker's are listed as what's running there
/// makes is, to be handed over in turn if they outlive it.
fn adopt(made: Vec<Box<[u64]>>) {
    if pool::on_worker() {
        with(|state| state.heap.adopt_made(made));
    } else {
        threads::adopt(made);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI64, Ordering};

    use super::super::super::{finish, heap, lists, start, with};

    fn begin() {
        super::super::set_test_worker_setup();
        start(super::super::test_worker_tables(), crate::Inputs::default());
    }

    /// Enough items to run on the pool.
    const ITEMS: i64 = 100_000;

    fn live() -> usize {
        with(|state| state.heap.live())
    }

    /// Writes each position as its item.
    fn write_positions(from: i64, to: i64, out: i64) {
        with(|state| {
            let Some(block) = state.heap.block_mut(out.cast_unsigned()) else { return };
            for (at, position) in (from..to).enumerate() {
                if let Some(word) = block.get_mut(lists::LIST_HEADER_WORDS + at) {
                    *word = position.cast_unsigned();
                }
            }
        });
    }

    fn items_of(list: i64) -> Vec<u64> {
        with(|state| state.heap.block(list.cast_unsigned()).map(|block| lists::items(block, 1).to_vec()))
            .unwrap_or_default()
    }

    /// Reads up to `chunks` chunks, freeing each: the items read, and whether it failed.
    fn read(stream: i64, chunks: usize) -> (Vec<u64>, bool) {
        let mut items = Vec::new();
        for _ in 0..chunks {
            let mut chunk = 0;
            if super::stream_next(stream, &mut chunk) != 0 {
                return (items, true);
            }
            if chunk == 0 {
                break;
            }
            items.extend(items_of(chunk));
            heap::free(chunk);
        }
        (items, false)
    }

    static THREADS: Mutex<Vec<i64>> = Mutex::new(Vec::new());

    /// Which thread is reading, for the bodies: what a body is given is a closure, or 0.
    static READER: AtomicI64 = AtomicI64::new(-1);

    /// Writes the positions, noting the thread. The first chunk waits until a thread other
    /// than the reader has run one, so the test doesn't hang on whether the workers or the reader
    /// get to the chunks first.
    extern "C" fn positions(_env: i64, from: i64, to: i64, thread: i64, out: i64) -> i64 {
        write_positions(from, to, out);
        let reader = READER.load(Ordering::Relaxed);
        THREADS.lock().unwrap().push(thread);
        for _ in 0..10_000 {
            if from != 0 || THREADS.lock().unwrap().iter().any(|ran| *ran != reader) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        0
    }

    #[test]
    fn a_stream_gives_its_items_in_order_while_workers_run_ahead() {
        begin();
        let before = live();
        let list = lists::new(0, ITEMS);
        let here = i64::from(super::threads::index());
        READER.store(here, Ordering::Relaxed);
        let stream = super::super::parallel_stream(list, positions, 0, 0);
        let (items, failed) = read(stream, usize::MAX);
        assert!(!failed);
        assert!(items.iter().copied().eq(0..ITEMS.cast_unsigned()));
        super::stream_end(stream);
        // Chunks ran on the pool's workers, and the reader adopted their items.
        assert!(THREADS.lock().unwrap().iter().any(|thread| *thread != here));
        heap::free(list);
        assert_eq!(live(), before);
        finish();
    }

    /// The furthest chunk `paced` has started, by where it starts.
    static FURTHEST: AtomicI64 = AtomicI64::new(0);

    extern "C" fn paced(_env: i64, from: i64, to: i64, _thread: i64, out: i64) -> i64 {
        write_positions(from, to, out);
        FURTHEST.fetch_max(from, Ordering::Relaxed);
        0
    }

    #[test]
    fn a_slow_reader_holds_the_workers_back() {
        begin();
        let before = live();
        let list = lists::new(0, ITEMS);
        let stream = super::super::parallel_stream(list, paced, 0, 0);
        let (items, _) = read(stream, 3);
        // However long the workers have, they don't run more than a window past the reader.
        std::thread::sleep(std::time::Duration::from_millis(50));
        let window = super::pool::window(1, usize::MAX / 2, false);
        let chunk = i64::try_from(super::super::chunk(1)).unwrap();
        let furthest_chunk = usize::try_from(FURTHEST.load(Ordering::Relaxed) / chunk).unwrap();
        assert!(window > 0 && furthest_chunk < 3 + window, "chunk {furthest_chunk} started, window {window}");
        assert_eq!(items.len(), 3 * super::super::chunk(1));
        // Ending it early frees what the chunks not read made.
        super::stream_end(stream);
        heap::free(list);
        assert_eq!(live(), before);
        finish();
    }

    extern "C" fn fails_twice(_env: i64, from: i64, to: i64, _thread: i64, out: i64) -> i64 {
        write_positions(from, to, out);
        let at = [90_000, 70_000].into_iter().find(|at| (from..to).contains(at));
        let Some(at) = at else { return 0 };
        super::attempt(|_: &mut super::State| -> Result<i64, super::Diagnostic> {
            Err(super::Diagnostic::new(format!("failed at {at}"), fennec_syntax::Span::default()))
        });
        1
    }

    #[test]
    fn a_stream_fails_where_its_first_failing_chunk_is_read() {
        begin();
        let before = live();
        let list = lists::new(0, ITEMS);
        let stream = super::super::parallel_stream(list, fails_twice, 0, 0);
        let (items, failed) = read(stream, usize::MAX);
        assert!(failed);
        // Every chunk before the failing one was read, in order, and nothing after.
        let chunk = super::super::chunk(1);
        assert_eq!(items.len(), 70_000 / chunk * chunk);
        assert_eq!(read(stream, usize::MAX), (Vec::new(), false));
        super::stream_end(stream);
        heap::free(list);
        assert_eq!(live(), before);
        let (_, failure, _) = finish();
        assert!(failure.is_some_and(|failure| failure.message == "failed at 70000"));
    }

    static HEAVY_READER: AtomicI64 = AtomicI64::new(-1);
    static HEAVY: Mutex<Vec<(i64, i64)>> = Mutex::new(Vec::new());

    /// Writes the positions, noting where it starts and its thread. The first chunk waits, as
    /// `positions`' does, for a thread other than the reader to have run one.
    extern "C" fn heavy(_env: i64, from: i64, to: i64, thread: i64, out: i64) -> i64 {
        write_positions(from, to, out);
        let reader = HEAVY_READER.load(Ordering::Relaxed);
        HEAVY.lock().unwrap().push((from, thread));
        for _ in 0..10_000 {
            if from != 0 || HEAVY.lock().unwrap().iter().any(|(_, ran)| *ran != reader) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        0
    }

    /// However few its items: a stream once went by their number alone, so eight that took a second
    /// each took eight.
    #[test]
    fn a_stream_of_a_few_heavy_items_runs_ahead_an_item_a_chunk() {
        begin();
        let before = live();
        let list = lists::new(0, 8);
        let here = i64::from(super::threads::index());
        HEAVY_READER.store(here, Ordering::Relaxed);
        let stream = super::super::parallel_stream_heavy(list, heavy, 0, 0);
        let (items, failed) = read(stream, usize::MAX);
        super::stream_end(stream);
        assert!(!failed && items.iter().copied().eq(0..8));
        let mut ran = HEAVY.lock().unwrap().clone();
        ran.sort_unstable();
        assert!(ran.iter().map(|(from, _)| *from).eq(0..8), "{ran:?}");
        assert!(ran.iter().any(|(_, thread)| *thread != here), "{ran:?}");
        heap::free(list);
        assert_eq!(live(), before);
        finish();
    }

    static SMALL: Mutex<Vec<i64>> = Mutex::new(Vec::new());

    extern "C" fn small(_env: i64, from: i64, to: i64, thread: i64, out: i64) -> i64 {
        write_positions(from, to, out);
        SMALL.lock().unwrap().push(thread);
        0
    }

    #[test]
    fn a_small_stream_runs_on_its_reader_and_a_stranger_s_number_has_ended() {
        begin();
        let list = lists::new(0, 100);
        let stream = super::super::parallel_stream(list, small, 0, 0);
        let (items, _) = read(stream, usize::MAX);
        assert!(items.iter().copied().eq(0..100));
        super::stream_end(stream);
        let here = i64::from(super::threads::index());
        assert!(SMALL.lock().unwrap().iter().all(|thread| *thread == here));
        let mut chunk = 7;
        assert_eq!(super::stream_next(stream, &mut chunk), 0);
        assert_eq!(chunk, 0);
        super::stream_end(12_345);
        heap::free(list);
        finish();
    }
}
