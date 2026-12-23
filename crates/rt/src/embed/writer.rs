//! One writer for each of a live program's outputs, standard output and standard error (#2919).
//!
//! A thread that prints hands its lines to its output's queue and goes on: the writer, a thread of
//! its own, writes them in the order they came. A reader that's slow for a moment, as a busy disk or
//! a log collector is, holds nothing up, and a task that prints nothing never waits on one. When
//! each thread wrote what it printed itself, one write stuck on a full pipe held standard output,
//! and every thread that had printed stopped at its next wait: a server's ticks and accepts too.
//!
//! **Nothing's dropped.** Once `ROOM` bytes are waiting, what prints next waits for room
//! (`wait_for_room`): a task parks, so its worker goes on with the others, and a thread that isn't
//! a task, or holds a lock, waits. A reader that never reads holds only what prints.
//!
//! **Standard error has a queue and a writer of its own,** so a stuck standard output never holds
//! an error back. Where the two go to the same place, as a terminal or one file, they share one
//! queue, so they read there in the order they were said.
//!
//! **A run that ends writes everything queued first** (`finish`), and from then on writes at once:
//! an exit, a failure that ends it, a crash and running out of memory.
//!
//! A recording and its replay write at once, as before: what they log is the order bursts went
//! out. So does a runtime for a program with no tasks, which has only the one thread to hold.

use std::collections::VecDeque;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

/// Which output a burst is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Stream {
    Out,
    Err,
}

/// How many bytes may wait in a queue before what prints next waits for room.
pub(crate) const ROOM: usize = 1 << 20;

/// An output's queue, and what its writer and those waiting on it are told by.
struct Queue {
    inner: Mutex<Inner>,
    /// Told when there's a burst to write.
    work: Condvar,
    /// Told each time a burst has been written: for a thread waiting for room, or for all of it.
    written: Condvar,
    /// Whether `ROOM` bytes or more are waiting, read without the lock by everything that prints.
    full: AtomicBool,
}

struct Inner {
    bursts: VecDeque<(Stream, Vec<u8>)>,
    /// How many bytes are waiting, the burst being written among them.
    waiting: usize,
    /// How many bursts have been queued, and how many of those written.
    sent: u64,
    done: u64,
    /// Each output's failure to write, kept for the next write to it to say, as there's nothing
    /// where it happened to pass it to.
    failed_out: Option<std::io::Error>,
    failed_err: Option<std::io::Error>,
    /// What wakes each task parked for room.
    parked: Vec<Box<dyn FnOnce() + Send>>,
    /// Whether its writer has started.
    started: bool,
}

impl Queue {
    const fn new() -> Queue {
        Queue {
            inner: Mutex::new(Inner {
                bursts: VecDeque::new(),
                waiting: 0,
                sent: 0,
                done: 0,
                failed_out: None,
                failed_err: None,
                parked: Vec::new(),
                started: false,
            }),
            work: Condvar::new(),
            written: Condvar::new(),
            full: AtomicBool::new(false),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

static OUT: Queue = Queue::new();
static ERR: Queue = Queue::new();

/// Whether standard output may have a failure to write that nothing's said yet, read without the
/// lock by every print.
static UNSAID: AtomicBool = AtomicBool::new(false);

/// Set once a run is ending: everything's been written, and what comes after is written at once.
static FINISHED: AtomicBool = AtomicBool::new(false);

impl Inner {
    /// `stream`'s failure to write that nothing's said yet.
    fn failed(&mut self, stream: Stream) -> &mut Option<std::io::Error> {
        match stream {
            Stream::Out => &mut self.failed_out,
            Stream::Err => &mut self.failed_err,
        }
    }

    /// Keeps `stream`'s failure to write, unless it has an earlier one still to say.
    fn fail(&mut self, stream: Stream, failed: std::io::Error) {
        self.failed(stream).get_or_insert(failed);
        if stream == Stream::Out {
            UNSAID.store(true, Ordering::Release);
        }
    }
}

/// The queue `stream` goes through: standard output's for both where they go to the same place.
fn queue_for(stream: Stream) -> &'static Queue {
    match stream {
        Stream::Err if !one_place() => &ERR,
        _ => &OUT,
    }
}

/// Whether standard output and standard error go to the same place, so what's said on one and the
/// other reads in order only through one queue.
fn one_place() -> bool {
    static ONE: OnceLock<bool> = OnceLock::new();
    *ONE.get_or_init(same_file)
}

/// Whether the two outputs are one file: the same device and file number.
#[cfg(all(unix, not(test)))]
fn same_file() -> bool {
    use std::os::fd::AsFd as _;
    use std::os::unix::fs::MetadataExt as _;
    let file = |fd: std::os::fd::BorrowedFd<'_>| {
        fd.try_clone_to_owned().ok().and_then(|owned| std::fs::File::from(owned).metadata().ok())
    };
    match (file(std::io::stdout().as_fd()), file(std::io::stderr().as_fd())) {
        (Some(out), Some(err)) => out.dev() == err.dev() && out.ino() == err.ino(),
        _ => false,
    }
}

/// Windows has no file number to compare here, so the two keep their order through one queue.
#[cfg(all(not(unix), not(test)))]
fn same_file() -> bool {
    true
}

/// A test's standard output is `WRITTEN`, never standard error's place.
#[cfg(test)]
fn same_file() -> bool {
    false
}

/// Writes `bytes` to `stream`: through its queue, or at once in a recording or a replay, or once
/// the run is ending. A failure to write an earlier burst is said here, and `bytes` with it aren't.
pub(crate) fn write(stream: Stream, bytes: &[u8]) -> std::io::Result<()> {
    if crate::replay::active() || FINISHED.load(Ordering::Acquire) {
        return put(stream, bytes);
    }
    send(stream, bytes.to_vec())
}

/// `write`, of bytes already in a `Vec` of their own.
pub(crate) fn write_owned(stream: Stream, bytes: Vec<u8>) -> std::io::Result<()> {
    if crate::replay::active() || FINISHED.load(Ordering::Acquire) {
        return put(stream, &bytes);
    }
    send(stream, bytes)
}

/// Keeps standard output's failure to write, which came where there's nothing to pass it to, for
/// the next print to say.
pub(crate) fn keep_failure(failed: std::io::Error) {
    queue_for(Stream::Out).lock().fail(Stream::Out, failed);
}

/// Standard output's failure to write that nothing's said yet, if there is one: what each print
/// asks first. A program that prints a little between waits writes only at the waits, which have
/// nothing to pass a failure to, so its prints never met one, and it went on to its end and exited
/// with 0, its output lost.
#[inline]
pub(crate) fn unsaid() -> std::io::Result<()> {
    if !UNSAID.load(Ordering::Acquire) || !UNSAID.swap(false, Ordering::AcqRel) {
        return Ok(());
    }
    queue_for(Stream::Out).lock().failed(Stream::Out).take().map_or(Ok(()), Err)
}

/// Queues `bytes` for `stream`'s writer, without waiting, whatever's waiting already: this is
/// called with the runtime's state in use, where nothing can park. What printed waits for room
/// after (`wait_for_room`).
fn send(stream: Stream, bytes: Vec<u8>) -> std::io::Result<()> {
    let queue = queue_for(stream);
    let mut inner = queue.lock();
    if let Some(failed) = inner.failed(stream).take() {
        return Err(failed);
    }
    if bytes.is_empty() {
        return Ok(());
    }
    if !inner.started {
        let started =
            std::thread::Builder::new().name("fennec-output".to_owned()).spawn(move || write_on(queue));
        if started.is_err() {
            // No thread for a writer, as when the system has none to give: this burst is written
            // here, as before there were writers, and the next asks again.
            drop(inner);
            return put(stream, &bytes);
        }
        inner.started = true;
    }
    inner.waiting = inner.waiting.saturating_add(bytes.len());
    inner.sent += 1;
    inner.bursts.push_back((stream, bytes));
    queue.full.store(inner.waiting >= ROOM, Ordering::Release);
    queue.work.notify_one();
    Ok(())
}

/// A queue's writer: each burst in turn, for as long as the process runs.
fn write_on(queue: &'static Queue) {
    let mut inner = queue.lock();
    loop {
        let Some((stream, burst)) = inner.bursts.pop_front() else {
            inner = queue.work.wait(inner).unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        drop(inner);
        let wrote = put(stream, &burst);
        inner = queue.lock();
        if let Err(failed) = wrote {
            inner.fail(stream, failed);
        }
        inner.waiting = inner.waiting.saturating_sub(burst.len());
        inner.done += 1;
        let full = inner.waiting >= ROOM;
        queue.full.store(full, Ordering::Release);
        queue.written.notify_all();
        if !full && !inner.parked.is_empty() {
            let parked = std::mem::take(&mut inner.parked);
            drop(inner);
            for wake in parked {
                wake();
            }
            inner = queue.lock();
        }
    }
}

/// Has what printed wait while either queue is full: a task parks, so its worker goes on with
/// others, and a thread that can't park waits. With the runtime's state in use, as inside a
/// print, it doesn't wait yet: whatever called next once it's free does.
///
/// Asked in line whether either is full, as everything that prints asks.
#[inline]
pub(crate) fn wait_for_room() {
    if OUT.full.load(Ordering::Acquire) || ERR.full.load(Ordering::Acquire) {
        wait_for_room_now();
    }
}

#[inline(never)]
fn wait_for_room_now() {
    for queue in [&OUT, &ERR] {
        while queue.full.load(Ordering::Acquire) && !FINISHED.load(Ordering::Acquire) {
            if super::state_is_borrowed() {
                return;
            }
            let parked = super::serve::park_until_woken(|wake| {
                let mut inner = queue.lock();
                if inner.waiting < ROOM {
                    return false;
                }
                inner.parked.push(wake);
                true
            });
            if !parked {
                let mut inner = queue.lock();
                while inner.waiting >= ROOM {
                    inner = queue.written.wait(inner).unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }
}

/// Waits until everything queued for `stream` so far is written, and says whether its writes went
/// well: what `Stderr.flush()` waits for.
pub(crate) fn written(stream: Stream) -> std::io::Result<()> {
    let queue = queue_for(stream);
    let mut inner = queue.lock();
    let sent = inner.sent;
    while inner.done < sent {
        inner = queue.written.wait(inner).unwrap_or_else(PoisonError::into_inner);
    }
    inner.failed(stream).take().map_or(Ok(()), Err)
}

/// For a run that's ending: everything queued is written, and what's written after goes out at
/// once, as nothing would write it later.
pub(crate) fn finish() {
    // A test's runs end, and other tests' go on through the writers.
    #[cfg(not(test))]
    FINISHED.store(true, Ordering::Release);
    for queue in [&OUT, &ERR] {
        let mut inner = queue.lock();
        while inner.done < inner.sent {
            inner = queue.written.wait(inner).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Writes `bytes` to `stream` now, in one go, so nothing another thread writes lands among them.
fn put(stream: Stream, bytes: &[u8]) -> std::io::Result<()> {
    match stream {
        #[cfg(not(test))]
        Stream::Out => put_out(bytes),
        #[cfg(test)]
        Stream::Out => {
            put_out(bytes);
            Ok(())
        }
        Stream::Err => {
            let mut stderr = std::io::stderr().lock();
            stderr.write_all(bytes)?;
            stderr.flush()
        }
    }
}

#[cfg(not(test))]
fn put_out(bytes: &[u8]) -> std::io::Result<()> {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(bytes)?;
    stdout.flush()
}

/// A test's standard output, which can't fail.
#[cfg(test)]
fn put_out(bytes: &[u8]) {
    tests::held_while_asked();
    super::written_to_tests(bytes);
}

/// For tests: whether standard output's queue has waited for room.
#[cfg(test)]
pub(crate) fn full() -> bool {
    OUT.full.load(Ordering::Acquire)
}

#[cfg(test)]
pub(crate) mod tests;
