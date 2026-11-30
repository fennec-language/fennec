//! Standard output's writer, with its reader held: what prints goes on until `ROOM` is waiting, and
//! then waits, with nothing lost.

use std::sync::{Condvar, Mutex, PoisonError};

/// Whether a test has the writer hold what it writes, as a reader that doesn't read would.
static HELD: Mutex<bool> = Mutex::new(false);
static LET_GO: Condvar = Condvar::new();

/// What the writer asks before each burst it writes, in tests: it waits while a test holds it.
pub(super) fn held_while_asked() {
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    while *held {
        held = LET_GO.wait(held).unwrap_or_else(PoisonError::into_inner);
    }
}

/// Holds the writer until it's dropped, panicking or not.
struct Holding;

impl Holding {
    fn start() -> Holding {
        *HELD.lock().unwrap_or_else(PoisonError::into_inner) = true;
        Holding
    }
}

impl Drop for Holding {
    fn drop(&mut self) {
        *HELD.lock().unwrap_or_else(PoisonError::into_inner) = false;
        LET_GO.notify_all();
    }
}

/// A thread that isn't a task, writing while nothing's read, goes on until `ROOM` bytes are
/// waiting, then waits for room; once its reader reads again it goes on, and everything it wrote
/// comes out, in order.
#[test]
fn a_thread_writing_to_a_reader_that_doesnt_read_waits_only_once_its_queue_is_full() {
    use super::{ROOM, Stream, full, wait_for_room, write_owned};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mark = crate::embed::written_mark();
    let holding = Holding::start();
    let line = |at: usize| format!("held writer {at:06} {}\n", "x".repeat(1000)).into_bytes();
    let lines = ROOM / line(0).len() + 50;
    let wrote = Arc::new(AtomicUsize::new(0));
    let writing = {
        let wrote = Arc::clone(&wrote);
        std::thread::spawn(move || {
            for at in 0..lines {
                write_owned(Stream::Out, line(at)).unwrap();
                wait_for_room();
                wrote.store(at + 1, Ordering::SeqCst);
            }
        })
    };
    // Room for about a megabyte: it gets that far, and no further.
    let started = std::time::Instant::now();
    while !full() {
        assert!(started.elapsed() < std::time::Duration::from_secs(30), "the queue never filled");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    let so_far = wrote.load(Ordering::SeqCst);
    assert!(so_far * line(0).len() >= ROOM - line(0).len() * 2, "it waited with {so_far} lines written");
    assert!(so_far < lines, "it never waited");
    drop(holding);
    writing.join().unwrap();
    let written = crate::embed::written_since(mark);
    let mine: Vec<&str> = written.lines().filter(|line| line.starts_with("held writer ")).collect();
    assert_eq!(mine.len(), lines);
    for (at, written) in mine.iter().enumerate() {
        assert!(written.starts_with(&format!("held writer {at:06} ")), "line {at} came as {written:.24}");
    }
}
