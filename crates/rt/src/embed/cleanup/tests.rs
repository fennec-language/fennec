//! A crash held aside around its cleanup, as native code will on its way out of a function: on this
//! thread, then in launched tasks that are stopped while they clean up. A task's body can't
//! assert, as a panic in it would end the test run, so it notes what it saw for the test to check.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use fennec_syntax::Span;

use super::*;
use crate::embed::capabilities::clock_sleep;
use crate::embed::parallel::Pool;
use crate::embed::serve::{launch_end, launch_on};
use crate::embed::{Tables, fail_with, failed, finish, start};
use crate::packed::Element;

const SECONDS: i64 = 1_000_000_000;

fn tables() -> Tables {
    Tables { shapes: vec![Rc::new(Element::Str)], str_shape: 0, ..Tables::default() }
}

fn begin() {
    start(tables(), crate::Inputs::default());
}

/// These tests' own pool, whose workers' runtimes have these tests' tables.
fn pool() -> &'static Pool {
    static POOL: std::sync::OnceLock<&'static Pool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let setup: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {
            start(tables(), crate::Inputs::default());
        });
        crate::embed::parallel::with_setup(2, &setup)
    })
}

fn crash(message: &str) {
    fail_with(Diagnostic::new(message, Span::default()));
}

fn failure() -> Option<String> {
    with(|state| state.failure.as_ref().map(|failure| failure.message.clone()))
}

/// A `with launch` block's cleanup that catches nothing ends as any crash's cleanup does: what it
/// said is noted on the crash, which goes on, with no notes handed back.
#[test]
fn a_crash_nothing_catches_goes_on_as_after_any_cleanup() {
    begin();
    crash("the block crashed");
    let held = crash_hold();
    assert!(!failed());
    let said = with(|state| super::super::heap::text_address(state, "the well is dry"));
    let mut notes = -1;
    assert_eq!(crash_caught(held, said, &mut notes), 0, "not caught");
    assert_eq!(notes, 0, "no notes");
    assert!(failed());
    assert_eq!(
        failure().as_deref(),
        Some("the block crashed\nnote: the cleanup failed: the well is dry"),
        "what the cleanup said is noted, as `fennec_crash_note` notes it"
    );
    assert!(!threads::cleaning_up(), "the cleanup's over");
    finish();
}

#[test]
fn a_crash_is_held_aside_while_its_cleanup_runs_and_goes_on_after() {
    begin();
    crash("the block crashed");
    let held = crash_hold();
    assert!(!failed(), "the cleanup's calls run as normal");
    assert_eq!(failure(), None);
    crash_resume(held);
    assert!(failed());
    assert_eq!(failure().as_deref(), Some("the block crashed"));
    finish();
}

#[test]
fn a_cleanup_that_crashes_too_leaves_the_first_crash_going_on() {
    begin();
    crash("the block crashed");
    let held = crash_hold();
    crash("so did its cleanup");
    crash_resume(held);
    assert!(failed());
    assert_eq!(failure().as_deref(), Some("the block crashed"));
    finish();
}

#[test]
fn cleanups_nest_innermost_first_each_holding_its_own_crash() {
    begin();
    crash("the block crashed");
    let outer = crash_hold();
    crash("the inner cleanup's block crashed");
    let inner = crash_hold();
    crash_resume(inner);
    assert_eq!(failure().as_deref(), Some("the inner cleanup's block crashed"));
    crash_resume(outer);
    assert_eq!(failure().as_deref(), Some("the block crashed"));
    finish();
}

static IN_GRACE: AtomicI64 = AtomicI64::new(0);

/// Its long sleep is cut short by a stop, and its cleanup then sleeps a little, which the stop's
/// grace lets it.
extern "C" fn cleans_up_after_a_stop(_env: i64, _thread: i64) -> i64 {
    clock_sleep(10 * SECONDS);
    let cut = failed();
    let held = crash_hold();
    clock_sleep(SECONDS / 20);
    let cleaned = !failed();
    crash_resume(held);
    IN_GRACE.store(if cut && cleaned { 1 } else { 2 }, Ordering::SeqCst);
    0
}

#[test]
fn a_stopped_task_s_cleanup_may_still_wait_within_its_grace() {
    begin();
    let task = launch_on(pool(), cleans_up_after_a_stop, 0);
    let mut failure = 0;
    assert_eq!(launch_end(task, SECONDS / 100, 0, &mut failure), 0, "it ends quietly");
    assert_eq!(IN_GRACE.load(Ordering::SeqCst), 1);
    finish();
}

static HARD: AtomicI64 = AtomicI64::new(0);

/// A cleanup that would wait ten seconds, longer than the grace.
extern "C" fn cleans_up_too_long(_env: i64, _thread: i64) -> i64 {
    crash("the block crashed");
    let held = crash_hold();
    clock_sleep(10 * SECONDS);
    HARD.store(if failed() { 1 } else { 2 }, Ordering::SeqCst);
    crash_resume(held);
    0
}

#[test]
fn a_cleanup_that_outlasts_the_grace_is_stopped_hard() {
    begin();
    let task = launch_on(pool(), cleans_up_too_long, 0);
    let mut failure = 0;
    assert_eq!(launch_end(task, SECONDS / 100, 0, &mut failure), 0);
    assert_eq!(HARD.load(Ordering::SeqCst), 1, "its wait was cut short after the grace");
    finish();
}

/// A pool of one worker, for tasks that must share it.
fn one_worker() -> &'static Pool {
    static POOL: std::sync::OnceLock<&'static Pool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let setup: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {
            start(tables(), crate::Inputs::default());
        });
        crate::embed::parallel::with_setup(1, &setup)
    })
}

/// The order things happened in, across tasks.
static SEQUENCE: AtomicI64 = AtomicI64::new(1);
static CLEANUP_ENDED_AT: AtomicI64 = AtomicI64::new(0);
static OTHER_CUT_AT: AtomicI64 = AtomicI64::new(0);

/// Cleans up for 300 ms within its grace.
extern "C" fn cleans_up_a_while(_env: i64, _thread: i64) -> i64 {
    crash("the block crashed");
    let held = crash_hold();
    clock_sleep(3 * SECONDS / 10);
    CLEANUP_ENDED_AT.store(SEQUENCE.fetch_add(1, Ordering::SeqCst), Ordering::SeqCst);
    crash_resume(held);
    0
}

extern "C" fn sleeps_until_cut(_env: i64, _thread: i64) -> i64 {
    clock_sleep(10 * SECONDS);
    OTHER_CUT_AT.store(SEQUENCE.fetch_add(1, Ordering::SeqCst), Ordering::SeqCst);
    0
}

/// A cleanup waiting within its grace parks, rather than spin, so another task on its worker that's
/// stopped meanwhile is cut short while the cleanup still waits.
#[test]
fn a_cleanup_waiting_in_its_grace_leaves_its_worker_to_other_tasks() {
    begin();
    let cleaning = launch_on(one_worker(), cleans_up_a_while, 0);
    let other = launch_on(one_worker(), sleeps_until_cut, 0);
    // The cleaning task's stopped first, from another thread, so its cleanup's in its grace when
    // the other's stopped.
    let first = std::thread::spawn(move || {
        let mut failure = 0;
        launch_end(cleaning, SECONDS / 100, 0, &mut failure)
    });
    let mut failure = 0;
    assert_eq!(launch_end(other, SECONDS / 20, 0, &mut failure), 0);
    assert_eq!(first.join().unwrap(), 0);
    let (cut, ended) = (OTHER_CUT_AT.load(Ordering::SeqCst), CLEANUP_ENDED_AT.load(Ordering::SeqCst));
    assert!(cut > 0 && ended > 0);
    assert!(cut < ended, "the other task was cut short while the cleanup still waited");
    finish();
}

/// What a crash's cleanup gives back, how it failed or nothing, is let go of, and a failure is a
/// note under the crash's message, which comes back otherwise as it was.
#[test]
fn a_cleanup_s_failure_is_noted_on_the_crash_and_let_go_of() {
    begin();
    for (said, message) in [
        ("Refused(code=4)", "the first crash\nnote: the cleanup failed: Refused(code=4)"),
        ("", "the first crash"),
    ] {
        crash("the first crash");
        let number = crash_hold();
        let text = with(|state| crate::embed::heap::text_address(state, said));
        let at = u64::try_from(text).unwrap();
        crash_note(number, text);
        assert!(with(|state| state.heap.block(at).is_none()), "{said:?} let go of");
        crash_resume(number);
        assert!(failed());
        assert_eq!(failure().as_deref(), Some(message));
        let _ = crate::embed::take_failure();
    }
    finish();
}

extern "C" fn crashes_at_once(_env: i64, _thread: i64) -> i64 {
    crash("the task crashed");
    1
}

/// Sleeping in the block of a task that crashes, the code is woken and fails as stopped. In the
/// block's crash cleanup, its end gives back the crash, and the stop ends there: nothing goes on,
/// and the cleanup's over.
#[test]
fn a_stop_from_a_task_s_crash_ends_at_its_block() {
    begin();
    let task = launch_on(pool(), crashes_at_once, 0);
    clock_sleep(10 * SECONDS);
    assert_eq!(failure().as_deref(), Some(super::super::STOPPED_FAILURE), "the sleep was cut short");
    let held = crash_hold();
    let mut value = 0;
    assert_eq!(launch_end(task, -1, 1, &mut value), 1, "it crashed");
    let mut notes = -1;
    assert_eq!(crash_caught(held, 0, &mut notes), 1, "caught at the block");
    assert_eq!(notes, 0, "nothing noted");
    assert!(!failed());
    assert_eq!(failure(), None);
    assert!(!threads::cleaning_up(), "the cleanup's over");
    finish();
}

/// A cleanup that really crashes while the stop unwinds isn't caught at the block: its crash takes
/// the stop's place, and goes on.
#[test]
fn a_cleanup_that_crashes_while_a_stop_unwinds_is_not_caught() {
    begin();
    let task = launch_on(pool(), crashes_at_once, 0);
    clock_sleep(10 * SECONDS);
    assert_eq!(failure().as_deref(), Some(super::super::STOPPED_FAILURE));
    let held = crash_hold();
    let mut value = 0;
    assert_eq!(launch_end(task, -1, 1, &mut value), 1);
    crash("the cleanup crashed");
    let mut notes = -1;
    assert_eq!(crash_caught(held, 0, &mut notes), 0, "not caught");
    assert_eq!(notes, 0);
    assert!(failed());
    assert_eq!(failure().as_deref(), Some("the cleanup crashed"));
    finish();
}

/// A crash that isn't a stop is never caught at a block, though its task failed too.
#[test]
fn a_real_crash_in_a_block_whose_task_crashed_goes_on() {
    begin();
    let task = launch_on(pool(), crashes_at_once, 0);
    // Its crash has stopped this code by the time the block crashes, as it would have to be.
    let waited = std::time::Instant::now();
    while !threads::stopped() && waited.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    crash("the block crashed");
    let held = crash_hold();
    let mut value = 0;
    assert_eq!(launch_end(task, -1, 1, &mut value), 1);
    let mut notes = -1;
    assert_eq!(crash_caught(held, 0, &mut notes), 0);
    assert!(failed());
    assert_eq!(failure().as_deref(), Some("the block crashed"));
    finish();
}

/// What a cleanup said is a note on a crash nothing catches, as `fennec_crash_note` makes it, and
/// let go of, with nothing noted, on one caught at the block.
#[test]
fn what_a_cleanup_said_is_noted_only_on_a_crash_that_goes_on() {
    begin();
    crash("the block crashed");
    let held = crash_hold();
    let said = with(|state| super::super::heap::text_address(state, "the well is dry"));
    let mut notes = -1;
    assert_eq!(crash_caught(held, said, &mut notes), 0);
    assert_eq!(failure().as_deref(), Some("the block crashed\nnote: the cleanup failed: the well is dry"));
    finish();

    begin();
    let task = launch_on(pool(), crashes_at_once, 0);
    clock_sleep(10 * SECONDS);
    let held = crash_hold();
    let mut value = 0;
    assert_eq!(launch_end(task, -1, 1, &mut value), 1);
    let said = with(|state| super::super::heap::text_address(state, "the task crashed"));
    assert_eq!(crash_caught(held, said, &mut notes), 1);
    assert_eq!(notes, 0, "what it said isn't a note on itself");
    assert_eq!(failure(), None);
    finish();
}

/// Crashes once it's computed for a tenth of a second, with no wait a stop would cut short.
extern "C" fn crashes_after_computing(_env: i64, _thread: i64) -> i64 {
    std::thread::sleep(std::time::Duration::from_millis(100));
    crash("the task crashed");
    1
}

/// Two blocks' tasks crash: the stop passes the inner block, its task's failure unsaid at the outer
/// one, and carries the inner task's failure as a note of its own, not a cleanup's. The outer block
/// catches it, and hands that note back.
#[test]
fn a_stop_passing_an_inner_block_carries_its_task_s_failure_as_a_plain_note() {
    begin();
    let outer = launch_on(pool(), crashes_after_computing, 0);
    let inner = launch_on(pool(), crashes_at_once, 0);
    clock_sleep(10 * SECONDS);
    assert_eq!(failure().as_deref(), Some(super::super::STOPPED_FAILURE));
    // The outer task crashes too, as it's computing, not waiting, so nothing stops it.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let held = crash_hold();
    let mut value = 0;
    assert_eq!(launch_end(inner, -1, 1, &mut value), 1);
    let said = with(|state| super::super::heap::text_address(state, "the inner task crashed"));
    let mut notes = -1;
    assert_eq!(crash_caught(held, said, &mut notes), 0, "the outer task's crash is unsaid");
    assert!(failed());
    let held = crash_hold();
    assert_eq!(launch_end(outer, -1, 1, &mut value), 1);
    let said = with(|state| super::super::heap::text_address(state, "the outer task crashed"));
    assert_eq!(crash_caught(held, said, &mut notes), 1, "caught at the outer block");
    let noted =
        with(|state| state.heap.block(u64::try_from(notes).unwrap_or(0)).map(super::super::heap::block_text));
    assert_eq!(noted.as_deref(), Some("the inner task crashed"));
    finish();
}
