//! A crash inside a `with` runs its source's cleanup, `lend x except:` and the rest of the source, as a
//! failure of the block would, before the crash goes on out. Native code reaches that cleanup on its
//! way out of the function, at its one failure exit, innermost first, beside the rollback of locks.
//!
//! The crash is held aside while the cleanup runs (`hold`), so the cleanup's own calls run as
//! normal, and put back after (`resume`). It's held by a number native code keeps in its frame,
//! not by the thread: a cleanup may park, a rollback over the network say, and other tasks run on
//! the thread meanwhile.

use std::collections::HashMap;
use std::io::Write as _;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, PoisonError};

use fennec_syntax::Diagnostic;

use super::{set_failed, threads, with};

/// The crashes held aside while their cleanups run, by the number native code keeps.
static HELD: Mutex<Option<HashMap<i64, Held>>> = Mutex::new(None);
static NEXT: AtomicI64 = AtomicI64::new(1);

/// A crash held aside: its failure, and its call chain so far.
type Held = (Option<Diagnostic>, fennec_syntax::Trace);

fn held<T>(use_it: impl FnOnce(&mut HashMap<i64, Held>) -> T) -> T {
    use_it(HELD.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(HashMap::new))
}

/// `fennec_crash_hold()`: a crash's cleanup starts. The crash is taken aside, and the failure flag
/// cleared, until `fennec_crash_resume` is given the number this gives back. A stop doesn't cut the
/// cleanup's waits short until its grace is up (see `serve::launch`).
pub extern "C" fn crash_hold() -> i64 {
    let failure = super::take_failure();
    set_failed(0);
    threads::cleaning(true);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    held(|held| held.insert(number, failure));
    number
}

/// `fennec_crash_resume(held)`: the cleanup's ended, and the crash goes on. If the cleanup crashed
/// too, that's reported here, and the first crash is the one that goes on. A stop, or a cancel of
/// a server's round, that cut the cleanup short isn't a crash of the cleanup: the crash goes on
/// with nothing said. A round has no grace, so every wait in its cleanup said its cleanup crashed
/// when its server stopped (#1948).
pub extern "C" fn crash_resume(number: i64) {
    let crash = held(|held| held.remove(&number)).unwrap_or_default();
    threads::cleaning(false);
    let again = with(|state| state.failure.take());
    // A replay that couldn't follow its recording says where, as it ends: a cleanup after that
    // doesn't follow either, and saying so here named the cleanup's call, not the cause.
    let followed = crate::replay::divergence().is_none();
    if let Some(again) = again.filter(|again| again.message != super::STOPPED_FAILURE && followed) {
        super::write_kept_output();
        let _ = writeln!(std::io::stderr(), "error: {} (while cleaning up after a crash)", again.message);
    }
    super::put_failure(crash);
    set_failed(1);
}

/// `fennec_crash_caught(held, said, notes)`: a `with launch` block's crash cleanup has ended, saying
/// `said`, a string's block or 0, which it takes over. Gives back 1 when the crash ends at that
/// block, as a stop its task's failure caused, with the crash's notes handed back in `notes` and
/// `said` let go of, and 0 when it goes on: `said` is noted on it, as `fennec_crash_note` notes it,
/// and it goes on as `fennec_crash_resume` has it. Nothing catches a crash yet, so it always goes
/// on: `notes` is left 0.
pub extern "C" fn crash_caught(number: i64, said: i64, notes: &mut i64) -> i64 {
    *notes = 0;
    if said != 0 {
        crash_note(number, said);
    }
    crash_resume(number);
    0
}

/// `fennec_crash_note(held, text)`: the cleanup of the crash `fennec_crash_hold` gave back `held`
/// for ended, giving back `text`, a string's block it lets go of: how it failed, or nothing when it
/// didn't. A failure is a note on the crash, under its message, as a failed block's cleanup is on
/// its failure.
pub extern "C" fn crash_note(number: i64, text: i64) {
    let Ok(at) = u64::try_from(text) else { return };
    let note = with(|state| {
        let note = state.heap.block(at).map(super::heap::block_text);
        super::heap::release(state, at);
        note
    });
    let Some(note) = note.filter(|note| !note.is_empty()) else { return };
    held(|held| {
        if let Some((Some(crash), _)) = held.get_mut(&number) {
            crash.message.push_str("\nnote: the cleanup failed: ");
            crash.message.push_str(&note.replace('\n', "\n  "));
        }
    });
}

#[cfg(test)]
mod tests;
