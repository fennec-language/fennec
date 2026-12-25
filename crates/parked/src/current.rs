//! The running task's yielder, for `park` to reach from deep in a call: native code calling
//! the runtime, calling a socket's read. This is the only `unsafe` in Fennec's own crates
//! outside exporting the runtime's functions by name and calling into the system.
//!
//! corosensei hands a task its `Yielder` only as an argument to the task's first function. To
//! suspend from further down, the task keeps a pointer to it in a thread-local, `CURRENT`,
//! next to the task's number. Following that pointer is the one `unsafe` here. It's sound
//! because of these invariants:
//!
//! 1. **`CURRENT` is written only by a running task, to its own yielder, and by `Running`.**
//!    (`RUNNING`'s stack is also rewritten by `with_stack`, while a task's work runs on another
//!    stack, which leaves `CURRENT` alone.)
//!    A task writes it when it starts (`enter`) and each time it's resumed, right after its
//!    `suspend` returns. `Running`, the guard around every resume, writes back what was there
//!    before once the task stops running.
//! 2. **`CURRENT` never outlives the task running.** `Running` takes `CURRENT` out before a
//!    task runs and puts back what was there when it suspends or ends. So once a task stops
//!    running, `CURRENT` is what it was before: nothing, or the task that resumed it, which
//!    runs again from there.
//! 3. **A yielder lives as long as its task's stack.** corosensei keeps it on the task's
//!    stack. A started task is never dropped before it ends (`Task`'s `Drop` stops the
//!    process otherwise), and corosensei is built without unwinding, so a task's stack is
//!    never unwound from outside it.
//! 4. **It never crosses threads.** `CURRENT` and `RUNNING` are thread-locals, and a task's
//!    coroutine isn't `Send`, so it's resumed only on the thread that made it.
//!
//! Before following the pointer, and again once resumed, `check` confirms three things against
//! what only `Running` records, in `RUNNING`: that `CURRENT`'s task is the one last resumed on
//! this thread, by a number no other task on the thread ever has; that the code checking is
//! running on that task's own stack; and that the yielder is on that stack too. If any fails,
//! an invariant is broken, and the process stops with a message rather than switching onto the
//! wrong stack. The checks are a few compares, kept in release builds.

use std::cell::Cell;
use std::io::Write as _;

use corosensei::Yielder;

use crate::{Request, TaskId, Wake};

/// The yielder corosensei gives a task: woken with a `Wake`, suspending with a `Request`.
pub(crate) type TaskYielder = Yielder<Wake, Request>;

/// Where a task's stack is: from its lowest address, its limit, up to its base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bounds {
    pub(crate) low: usize,
    pub(crate) high: usize,
}

/// The running task, with a pointer to its yielder.
#[derive(Clone, Copy)]
pub(crate) struct Current {
    task: TaskId,
    yielder: *const TaskYielder,
}

/// The task last resumed on this thread, where its stack is, and whether it was cancelled.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Resumed {
    task: TaskId,
    stack: Bounds,
    cancelled: bool,
}

thread_local! {
    /// The task running on this thread and its yielder (invariants 1 and 2).
    static CURRENT: Cell<Option<Current>> = const { Cell::new(None) };
    /// The task resumed on this thread, written only by `Running`.
    static RUNNING: Cell<Option<Resumed>> = const { Cell::new(None) };
}

/// The lowest address of the stack of the task resumed on this thread, if one is.
pub(crate) fn stack_low() -> Option<usize> {
    RUNNING.get().map(|resumed| resumed.stack.low)
}

/// How big the stack of the task resumed on this thread is, if one is.
pub(crate) fn stack_size() -> Option<usize> {
    RUNNING.get().map(|resumed| resumed.stack.high.saturating_sub(resumed.stack.low))
}

/// A task running, from its resume until it suspends or ends. Dropping it puts back what was
/// running before.
pub(crate) struct Running {
    current: Option<Current>,
    resumed: Option<Resumed>,
}

impl Running {
    /// Marks `task`, whose stack is `stack`, as about to run. Its `CURRENT` is written by the
    /// task itself once it's on its own stack.
    pub(crate) fn start(task: TaskId, stack: Bounds, cancelled: bool) -> Running {
        Running {
            current: CURRENT.replace(None),
            resumed: RUNNING.replace(Some(Resumed { task, stack, cancelled })),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        CURRENT.set(self.current);
        RUNNING.set(self.resumed);
    }
}

/// Runs `work` with the running task's stack recorded as `stack`, where `work` runs, then puts
/// back what was recorded, however `work` ends. `CURRENT` is untouched, so a park meanwhile stops
/// the process: `check` finds the task's yielder off the stack recorded.
pub(crate) fn with_stack<R>(stack: Bounds, work: impl FnOnce() -> R) -> R {
    struct Back(Option<Resumed>);
    impl Drop for Back {
        fn drop(&mut self) {
            RUNNING.set(self.0);
        }
    }
    let before = RUNNING.get();
    let _back = Back(before);
    RUNNING.set(before.map(|resumed| Resumed { stack, ..resumed }));
    work()
}

/// Called by a task first thing on its own stack, with the yielder corosensei gave it.
pub(crate) fn enter(task: TaskId, yielder: &TaskYielder) {
    let current = Current { task, yielder };
    check(current);
    CURRENT.set(Some(current));
}

/// Whether the task running on this thread has been cancelled.
pub(crate) fn is_cancelled() -> bool {
    RUNNING.get().is_some_and(|resumed| resumed.cancelled)
}

/// Suspends the running task, asking for `request`, until it's resumed with a `Wake`. With no
/// task running here, it gives back `None` and the caller waits as a plain thread would. A
/// cancelled task isn't suspended again: it's told at once that it was cancelled.
pub(crate) fn suspend(request: Request) -> Option<Wake> {
    let current = CURRENT.get()?;
    check(current);
    if RUNNING.get().is_some_and(|resumed| resumed.cancelled) {
        return Some(Wake::Cancelled);
    }
    // SAFETY: `current.yielder` was written by `current.task` and points to its own yielder
    // (invariant 1). `check` just confirmed that task is the one running on this thread, and
    // that this code and the yielder are on its stack. A running task's stack is alive, and its yielder with it
    // (invariant 3), on this thread (invariant 4). So this is a shared borrow of a live
    // `Yielder`, as corosensei's own `&Yielder` is. It's held across the switch: while the task
    // is suspended, the borrow sits on the task's own stack, which stays alive and untouched
    // until the task is resumed or ends (invariant 3), and nothing else uses it meanwhile.
    let yielder = unsafe { &*current.yielder };
    let wake = yielder.suspend(request);
    // Resumed: `Running` has taken `CURRENT` out and marked this task as the one running.
    check(current);
    CURRENT.set(Some(current));
    Some(wake)
}

/// Where on the stack this runs: the real stack pointer, as the runtime's depth limits read it. Not
/// a local's address: under the address sanitizer's `detect_stack_use_after_return`, a local whose
/// address is taken lives on a stack the sanitizer keeps elsewhere, which failed the stack check.
#[cfg(not(miri))]
fn here() -> usize {
    psm::stack_pointer().addr()
}

/// Where on the stack this runs, under Miri: a local's address. Miri runs no assembly, so psm
/// leaves out its stack pointer there, and Miri has no sanitizer's stack to put a local on.
#[cfg(miri)]
#[inline(never)]
fn here() -> usize {
    let marker = 0_u8;
    std::hint::black_box(&raw const marker).addr()
}

/// Stops the process unless `current`'s task is the one last resumed on this thread, and this
/// code and its yielder are on that task's stack, which would mean an invariant above is
/// broken.
fn check(current: Current) {
    let resumed = RUNNING.get();
    let on_its_stack =
        |at: usize| resumed.is_some_and(|resumed| (resumed.stack.low..resumed.stack.high).contains(&at));
    let (here, yielder) = (on_its_stack(here()), on_its_stack(current.yielder.addr()));
    if resumed.map(|resumed| resumed.task) != Some(current.task) || !here || !yielder {
        let task = current.task;
        let running = resumed.map(|resumed| resumed.task);
        let place = match (here, yielder) {
            (false, _) => "on another stack",
            (true, false) => "with a yielder off its stack",
            (true, true) => "on its stack",
        };
        stop(&format!(
            "parked task {task} tried to run while the thread's running task was {running:?}, {place}"
        ));
    }
}

/// Stops the process with a message, rather than run on with an invariant broken.
pub(crate) fn stop(why: &str) -> ! {
    let message = format!("fennec: {why}; stopping rather than switching onto the wrong stack\n");
    let _ = std::io::stderr().write_all(message.as_bytes());
    std::process::abort();
}

/// For tests: what this thread's records hold, to break an invariant with.
#[cfg(test)]
pub(crate) fn records() -> (Option<Current>, Option<Resumed>) {
    (CURRENT.get(), RUNNING.get())
}

/// For tests: overwrites this thread's records, as a broken invariant would.
#[cfg(test)]
pub(crate) fn overwrite(current: Option<Current>, resumed: Option<Resumed>) {
    CURRENT.set(current);
    RUNNING.set(resumed);
}

/// For tests: points the running task's record at a yielder somewhere else, as a broken
/// invariant would.
#[cfg(test)]
pub(crate) fn move_yielder(to: *const TaskYielder) {
    CURRENT.set(CURRENT.get().map(|current| Current { yielder: to, ..current }));
}

/// For tests: marks another task as running, as a broken invariant would.
#[cfg(test)]
pub(crate) fn pretend_running(task: TaskId) {
    let stack = RUNNING.get().map_or(Bounds { low: 0, high: 0 }, |resumed| resumed.stack);
    RUNNING.set(Some(Resumed { task, stack, cancelled: false }));
}
