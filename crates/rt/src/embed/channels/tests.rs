//! Channels on one thread, then between launched tasks and the code that launched them, the way
//! generated code will use them. A task's body can't assert, as a panic in it would end the test
//! run, so it notes what it saw for the test to check.

use std::rc::Rc;
use std::sync::atomic::AtomicI64;

use super::*;
use crate::embed::parallel::Pool;
use crate::embed::serve::{launch_end, launch_on};
use crate::embed::{Tables, finish, lists, start};
use crate::packed::Element;

/// The kind of item of a list of strings.
const LINES: i64 = 0;
const FOREVER: i64 = -1;
const MILLISECOND: i64 = 1_000_000;
/// How long the tests' tasks wait for each other at most, so a wake that's lost fails a test rather
/// than hang it. Under Miri, two minutes: its threads take turns on one of the host's, so a wait by
/// the clock ran out while the others were being run. Eight threads sending through a channel of
/// one gave up after 10 s with none of them asleep, on 1 core and on 4.
const PATIENCE: i64 = if cfg!(miri) { 120_000 } else { 10_000 } * MILLISECOND;

fn tables() -> Tables {
    let strings = Rc::new(Element::Str);
    Tables { shapes: vec![Rc::new(Element::Str)], elements: vec![strings], str_shape: 0, ..Tables::default() }
}

fn begin() {
    start(tables(), crate::Inputs::default());
}

/// These tests' own pool, whose workers' runtimes have these tests' tables.
fn pool() -> &'static Pool {
    static POOL: std::sync::OnceLock<&'static Pool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| pool_of(2))
}

/// A pool of `workers` for one test alone, which can then say what mail they have.
fn pool_of(workers: usize) -> &'static Pool {
    let setup: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {
        start(tables(), crate::Inputs::default());
    });
    crate::embed::parallel::with_setup(workers, &setup)
}

fn launch(body: crate::embed::serve::TaskBody) -> i64 {
    launch_on(pool(), body, 0)
}

/// Waits for a task to end, without stopping it.
fn end(task: i64) -> i64 {
    let mut failure = 0;
    launch_end(task, FOREVER, 0, &mut failure)
}

fn list(items: &[&str]) -> i64 {
    with(|state| lists::list_of_strings(state, LINES, items))
}

fn lines(list: i64) -> Vec<String> {
    let read = with(|state| Some(heap::read_block(state, u64::try_from(list).unwrap()))).unwrap();
    let crate::value::Value::List(items) = read else { panic!("not a list") };
    items
        .iter()
        .map(|item| match item {
            crate::value::Value::Str(text) => text.to_string(),
            other => panic!("not a string: {other:?}"),
        })
        .collect()
}

fn blocks() -> usize {
    with(|state| state.heap.blocks.len())
}

fn receive(channel: i64, timeout_ns: i64) -> (i64, i64) {
    let mut value = 0;
    let got = channel_receive(channel, timeout_ns, &mut value);
    (got, value)
}

#[test]
fn messages_come_out_in_order_and_a_full_or_empty_channel_times_out() {
    begin();
    let channel = channel_new(2);
    assert_eq!(channel_send(channel, 1, 0, FOREVER), DONE);
    assert_eq!(channel_send(channel, 2, 0, FOREVER), DONE);
    assert_eq!(channel_send(channel, 3, 0, MILLISECOND), TIMED_OUT, "it's full");
    assert_eq!(receive(channel, FOREVER), (DONE, 1));
    assert_eq!(receive(channel, FOREVER), (DONE, 2));
    assert_eq!(receive(channel, MILLISECOND), (TIMED_OUT, 0), "it's empty");
    channel_free(channel);
    finish();
}

/// How many messages receivers have taken off `channel`'s queue ahead of time and not received yet.
fn ahead(channel: i64) -> usize {
    find(channel).unwrap().ahead.0.count.load(Ordering::SeqCst)
}

/// A receiver takes every message there is off the queue at once, and they count toward what the
/// channel holds until they're received: whatever's sent and received, it's full, empty and in
/// order when a plain queue of its size would be.
#[test]
fn it_holds_as_many_as_its_size_and_no_more_whatever_was_taken_ahead() {
    begin();
    let mut random = 7_u64;
    let mut most_ahead = 0;
    for size in 1..=9 {
        let channel = channel_new(size);
        let mut model = std::collections::VecDeque::new();
        let mut full = 0;
        for next in 0..if cfg!(miri) { 60 } else { 600 } {
            random = random.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            // More is sent than received for a while, then the other way round, and so on.
            if (random >> 40) % 5 < if next / 30 % 2 == 0 { 3 } else { 2 } {
                let sent = channel_send(channel, next, 0, 0);
                if model.len() < usize::try_from(size).unwrap() {
                    assert_eq!(sent, DONE, "{} of {size} held", model.len());
                    model.push_back(next);
                } else {
                    assert_eq!(sent, TIMED_OUT, "it's full, holding {size}");
                    full += 1;
                }
            } else {
                assert_eq!(
                    receive(channel, 0),
                    model.pop_front().map_or((TIMED_OUT, 0), |next| (DONE, next))
                );
            }
            most_ahead = most_ahead.max(ahead(channel));
        }
        assert!(full > 0, "a channel of {size} was never full");
        channel_close(channel);
        for next in model {
            assert_eq!(receive(channel, FOREVER), (DONE, next), "it's drained in order");
        }
        assert_eq!(receive(channel, FOREVER), (CLOSED, 0));
        channel_free(channel);
    }
    assert_eq!(most_ahead, 8, "all but the one received, of a channel of 9");
    finish();
}

/// A sender asleep until there's room is woken by the next message received, though that one was
/// taken off the queue ahead of time, before the sender came.
#[test]
fn a_sender_asleep_is_woken_when_a_message_taken_ahead_is_received() {
    begin();
    let channel = channel_new(3);
    for message in 1..=3 {
        assert_eq!(channel_send(channel, message, 0, 0), DONE);
    }
    assert_eq!(receive(channel, 0), (DONE, 1));
    assert_eq!(ahead(channel), 2);
    assert_eq!(channel_send(channel, 4, 0, 0), DONE, "there's room for the one received");
    let sender = thread(move || channel_send(channel, 5, 0, PATIENCE));
    until_asleep(channel, 1, 0);
    assert_eq!(receive(channel, 0), (DONE, 2));
    assert_eq!(sender.join().unwrap(), DONE, "it was woken well within its patience");
    assert_eq!(ahead(channel), 1, "the queue wasn't emptied for it");
    for message in 3..=5 {
        assert_eq!(receive(channel, 0), (DONE, message));
    }
    channel_free(channel);
    finish();
}

/// Four threads send and three receive through a channel of three, so senders find it full while a
/// receiver works through what it took ahead: every message arrives once, and nobody's left asleep.
#[test]
fn many_senders_and_receivers_of_a_small_channel_are_each_woken() {
    const SENDERS: i64 = 4;
    const EACH: i64 = if cfg!(miri) { 60 } else { 1_500 };
    begin();
    let channel = channel_new(3);
    let senders: Vec<_> = (0..SENDERS)
        .map(|sender| {
            thread(move || (0..EACH).all(|at| channel_send(channel, sender * EACH + at, 0, PATIENCE) == DONE))
        })
        .collect();
    let receivers: Vec<_> = (0..3)
        .map(|_| {
            thread(move || {
                let mut got = Vec::new();
                loop {
                    match receive(channel, PATIENCE) {
                        (DONE, message) => got.push(message),
                        (ended, _) => return (ended, got),
                    }
                }
            })
        })
        .collect();
    assert!(senders.into_iter().all(|sender| sender.join().unwrap()), "every send went");
    channel_close(channel);
    let mut got = Vec::new();
    for receiver in receivers {
        let (ended, messages) = receiver.join().unwrap();
        assert_eq!(ended, CLOSED);
        for sender in 0..SENDERS {
            let from: Vec<_> = messages.iter().filter(|message| **message / EACH == sender).collect();
            assert!(from.is_sorted(), "a receiver gets what one sender sent in order");
        }
        got.extend(messages);
    }
    got.sort_unstable();
    assert_eq!(got, (0..SENDERS * EACH).collect::<Vec<_>>());
    channel_free(channel);
    finish();
}

/// Messages taken ahead stay the channel's: another receiver takes the next, and freeing the
/// channel lets go of those nobody took, the blocks they hold too.
#[test]
fn messages_taken_ahead_are_any_receiver_s_and_go_with_the_channel() {
    begin();
    let before = blocks();
    let channel = channel_new(4);
    for text in ["one", "two", "three", "four"] {
        let sent = list(&[text]);
        assert_eq!(channel_send(channel, sent, 1, 0), DONE);
        heap::free(sent);
    }
    let next = move || {
        let (got, received) = receive(channel, PATIENCE);
        assert_eq!(got, DONE);
        let lines = lines(received);
        with(|state| heap::release(state, u64::try_from(received).unwrap()));
        lines
    };
    assert_eq!(next(), ["one"]);
    assert_eq!(thread(next).join().unwrap(), ["two"]);
    assert_eq!(channel_send(channel, 0, 0, 0), DONE);
    let kept = find(channel).unwrap();
    channel_free(channel);
    assert!(held(&kept.ahead.0.messages).is_empty() && kept.queue().messages.is_empty());
    assert_eq!(kept.ahead.0.count.load(Ordering::SeqCst), 0);
    assert_eq!(blocks(), before);
    finish();
}

#[test]
fn a_closed_channel_is_drained_before_it_says_so_and_takes_no_more() {
    begin();
    let channel = channel_new(4);
    channel_send(channel, 7, 0, FOREVER);
    channel_send(channel, 8, 0, FOREVER);
    channel_close(channel);
    assert_eq!(channel_send(channel, 9, 0, FOREVER), CLOSED, "it doesn't wait");
    assert_eq!(receive(channel, FOREVER), (DONE, 7));
    assert_eq!(receive(channel, FOREVER), (DONE, 8));
    assert_eq!(receive(channel, FOREVER), (CLOSED, 0));
    channel_free(channel);
    assert_eq!(receive(channel, FOREVER), (CLOSED, 0), "a freed channel acts as a closed one");
    assert_eq!(channel_send(channel, 1, 0, FOREVER), CLOSED);
    finish();
}

#[test]
fn a_message_holding_blocks_arrives_as_the_receiver_s_own_copy() {
    begin();
    let before = blocks();
    let channel = channel_new(1);
    let sent = list(&["a message", "of two lines"]);
    assert_eq!(channel_send(channel, sent, 1, FOREVER), DONE);
    // The sender keeps its own, and lets go of it.
    heap::free(sent);
    let (got, received) = receive(channel, FOREVER);
    assert_eq!(got, DONE);
    assert_ne!(received, sent);
    assert_eq!(lines(received), ["a message", "of two lines"]);
    with(|state| heap::release(state, u64::try_from(received).unwrap()));
    channel_free(channel);
    assert_eq!(blocks(), before);
    finish();
}

/// A message of more blocks than a copy keeps in a row, a list of forty strings each with a block
/// of its own, arrives whole and in order, and nothing of it is left once both sides let go.
#[test]
fn a_message_of_many_blocks_arrives_whole() {
    begin();
    let before = blocks();
    let channel = channel_new(1);
    let texts: Vec<String> =
        (0..40).map(|at| format!("line {at} of forty, long enough for a block of its own")).collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let sent = list(&texts);
    assert!(blocks() - before > 8, "it's more blocks than are kept in a row: {}", blocks() - before);
    assert_eq!(channel_send(channel, sent, 1, FOREVER), DONE);
    heap::free(sent);
    let (got, received) = receive(channel, FOREVER);
    assert_eq!(got, DONE);
    assert_eq!(lines(received), texts);
    with(|state| heap::release(state, u64::try_from(received).unwrap()));
    channel_free(channel);
    assert_eq!(blocks(), before);
    finish();
}

/// The copy waits in a table of its own, so freeing the channel takes it into this thread's and
/// lets go of it there, as anything it holds, a `shared` value's handle among them, needs.
#[test]
fn freeing_a_channel_with_a_message_left_in_it_leaves_nothing_behind() {
    begin();
    let before = blocks();
    let channel = channel_new(2);
    let sent = list(&["never received"]);
    channel_send(channel, sent, 1, FOREVER);
    heap::free(sent);
    channel_free(channel);
    assert_eq!(blocks(), before);
    assert_eq!(receive(channel, FOREVER), (CLOSED, 0));
    finish();
}

/// The channel the tests' tasks use, set before each launches.
static INBOX: AtomicI64 = AtomicI64::new(0);
static SUM: AtomicI64 = AtomicI64::new(0);
static COUNT: AtomicI64 = AtomicI64::new(0);

/// Drains its inbox: receives until it's closed, adding up what it gets.
extern "C" fn drains(_env: i64, _thread: i64) -> i64 {
    let inbox = INBOX.load(Ordering::SeqCst);
    let mut value = 0;
    while channel_receive(inbox, PATIENCE, &mut value) == DONE {
        SUM.fetch_add(value, Ordering::SeqCst);
        COUNT.fetch_add(1, Ordering::SeqCst);
    }
    0
}

#[test]
fn a_task_drains_its_inbox_through_a_small_channel_and_ends_once_it_s_closed() {
    begin();
    let inbox = channel_new(4);
    INBOX.store(inbox, Ordering::SeqCst);
    let task = launch(drains);
    // Far more than it holds: this thread waits on a full channel, the task parks on an empty one.
    for n in 0..200 {
        assert_eq!(channel_send(inbox, n, 0, PATIENCE), DONE);
    }
    channel_close(inbox);
    assert_eq!(end(task), 0);
    channel_free(inbox);
    assert_eq!(COUNT.load(Ordering::SeqCst), 200);
    assert_eq!(SUM.load(Ordering::SeqCst), (0..200).sum::<i64>());
    finish();
}

static OUTBOX: AtomicI64 = AtomicI64::new(0);
static SENT: AtomicI64 = AtomicI64::new(0);

/// Sends 100 numbers into a channel that holds one, parking each time it's full.
extern "C" fn sends(_env: i64, _thread: i64) -> i64 {
    let outbox = OUTBOX.load(Ordering::SeqCst);
    for n in 0..100 {
        if channel_send(outbox, n, 0, PATIENCE) == DONE {
            SENT.fetch_add(1, Ordering::SeqCst);
        }
    }
    channel_close(outbox);
    0
}

#[test]
fn a_task_sending_into_a_full_channel_parks_until_there_s_room() {
    begin();
    let outbox = channel_new(1);
    OUTBOX.store(outbox, Ordering::SeqCst);
    let task = launch(sends);
    let mut got = Vec::new();
    while let (DONE, value) = receive(outbox, PATIENCE) {
        got.push(value);
    }
    assert_eq!(end(task), 0);
    channel_free(outbox);
    assert_eq!(got, (0..100).collect::<Vec<_>>());
    assert_eq!(SENT.load(Ordering::SeqCst), 100);
    finish();
}

static QUIET: AtomicI64 = AtomicI64::new(0);
static STOPPED: AtomicI64 = AtomicI64::new(0);
static TIMED: AtomicI64 = AtomicI64::new(0);

/// Waits for a message that never comes: first for a millisecond, then for as long as it takes.
extern "C" fn waits_for_nothing(_env: i64, _thread: i64) -> i64 {
    let quiet = QUIET.load(Ordering::SeqCst);
    let mut value = 0;
    TIMED.store(channel_receive(quiet, MILLISECOND, &mut value), Ordering::SeqCst);
    channel_receive(quiet, FOREVER, &mut value);
    STOPPED.store(if crate::embed::failed() { 1 } else { 2 }, Ordering::SeqCst);
    0
}

#[test]
fn a_parked_receive_times_out_and_a_stop_cuts_one_short() {
    begin();
    let quiet = channel_new(1);
    QUIET.store(quiet, Ordering::SeqCst);
    let task = launch(waits_for_nothing);
    // On a busy machine the task may start after the 20 ms are up, and be stopped in its first wait.
    until("timed out of its first wait", || TIMED.load(Ordering::SeqCst) == TIMED_OUT);
    let mut failure = 0;
    assert_eq!(launch_end(task, 20 * MILLISECOND, 0, &mut failure), 0, "stopped, quietly");
    assert_eq!(noted(quiet), (0, 0), "the wait that timed out and the one stopped each took its note back");
    channel_free(quiet);
    assert_eq!(TIMED.load(Ordering::SeqCst), TIMED_OUT);
    assert_eq!(STOPPED.load(Ordering::SeqCst), 1, "the stop cut the wait short");
    finish();
}

/// How many parked tasks have a note on `channel` to be woken through, waiting for room and for a
/// message.
fn noted(channel: i64) -> (usize, usize) {
    let found = find(channel).unwrap();
    let queue = found.queue();
    (queue.senders.len(), queue.receivers.len())
}

static FREED_UNDER: AtomicI64 = AtomicI64::new(0);
static FOUND_FREED: AtomicI64 = AtomicI64::new(-1);

/// Waits, parked, for a message on a channel that's freed while it waits.
extern "C" fn waits_while_freed(_env: i64, _thread: i64) -> i64 {
    let mut value = 0;
    FOUND_FREED
        .store(channel_receive(FREED_UNDER.load(Ordering::SeqCst), PATIENCE, &mut value), Ordering::SeqCst);
    0
}

/// Waits until `ready` says so, failing the test rather than hanging it.
fn until(what: &str, ready: impl Fn() -> bool) {
    let started = Instant::now();
    while !ready() {
        assert!(started.elapsed() < Duration::from_secs(10), "never {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A channel freed while a task is parked on it, and while a thread waits on it, wakes both, and
/// each finds it closed at once. They waited on until their own time ran out, or their task was
/// stopped, as freeing told nobody.
#[test]
fn a_channel_freed_while_a_task_and_a_thread_wait_on_it_wakes_both_as_closed() {
    begin();
    let quiet = channel_new(1);
    FREED_UNDER.store(quiet, Ordering::SeqCst);
    let task = launch(waits_while_freed);
    until("parked", || noted(quiet).1 == 1);
    let thread = std::thread::spawn(move || {
        begin();
        let mut value = 0;
        let got = channel_receive(quiet, PATIENCE, &mut value);
        finish();
        got
    });
    until("asleep", || find(quiet).is_some_and(|found| found.queue().asleep.for_a_message.untold == 1));
    let freed_at = Instant::now();
    channel_free(quiet);
    assert_eq!(thread.join().unwrap(), CLOSED, "the thread found it closed");
    assert_eq!(end(task), 0);
    assert_eq!(FOUND_FREED.load(Ordering::SeqCst), CLOSED, "the task found it closed");
    assert!(freed_at.elapsed() < Duration::from_secs(5), "they woke at once");
    finish();
}

/// A receiver on another thread, which keeps the channel to find again, sees its sender's end as
/// it always has: what was sent before the close, then `CLOSED` at once, and `CLOSED` again once
/// the channel's freed. What a thread keeps holds no say in when a channel closes: only `close`
/// and `free` do, and they're what's waited for here.
#[test]
fn a_receiver_that_kept_the_channel_sees_its_sender_close_it_as_before() {
    begin();
    let channel = channel_new(4);
    assert_eq!(channel_send(channel, 1, 0, FOREVER), DONE);
    let (took_one, close_now) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
    let (took_one, said_took) = took_one;
    let (go_on, wait_for_close) = close_now;
    let receiving = std::thread::spawn(move || {
        begin();
        let first = receive(channel, PATIENCE);
        took_one.send(()).unwrap();
        wait_for_close.recv().unwrap();
        let after_close = [receive(channel, PATIENCE), receive(channel, PATIENCE)];
        took_one.send(()).unwrap();
        wait_for_close.recv().unwrap();
        let after_free = receive(channel, PATIENCE);
        finish();
        (first, after_close, after_free)
    });
    said_took.recv().unwrap();
    assert_eq!(channel_send(channel, 2, 0, FOREVER), DONE);
    channel_close(channel);
    go_on.send(()).unwrap();
    said_took.recv().unwrap();
    channel_free(channel);
    go_on.send(()).unwrap();
    let (first, after_close, after_free) = receiving.join().unwrap();
    assert_eq!(first, (DONE, 1));
    assert_eq!(after_close, [(DONE, 2), (CLOSED, 0)]);
    assert_eq!(after_free, (CLOSED, 0));
    finish();
}

/// A channel this thread keeps to find again, freed by another thread, is closed to this one at
/// once: what it keeps is held, so it stays to say it's freed. A thread that's found more channels
/// than it keeps still finds each one that isn't freed.
#[test]
fn a_channel_another_thread_freed_is_closed_though_this_one_kept_it() {
    begin();
    let made: Vec<i64> = (0..100).map(|_| channel_new(1)).collect();
    for channel in &made {
        assert_eq!(channel_send(*channel, 7, 0, FOREVER), DONE);
    }
    let freeing = made.clone();
    std::thread::spawn(move || {
        begin();
        for channel in freeing.iter().step_by(2) {
            channel_free(*channel);
        }
        finish();
    })
    .join()
    .unwrap();
    for (at, channel) in made.iter().enumerate() {
        let got = receive(*channel, MILLISECOND);
        if at % 2 == 0 {
            assert_eq!(got.0, CLOSED, "channel {at} was freed");
        } else {
            assert_eq!(got, (DONE, 7), "channel {at}");
        }
    }
    for channel in made.iter().skip(1).step_by(2) {
        channel_free(*channel);
    }
    finish();
}

/// How many times each of these tests' tasks waits and gives up.
const TRIES: i64 = 50;
/// What each test's task waits on: a quiet channel, a full one, and a listener nothing's sent to.
static GIVEN_UP_ON: [AtomicI64; 3] = [AtomicI64::new(0), AtomicI64::new(0), AtomicI64::new(0)];
static GAVE_UP: [AtomicI64; 3] = [AtomicI64::new(0), AtomicI64::new(0), AtomicI64::new(0)];

/// Waits a millisecond for what never comes, `TRIES` times over: room to send if `sending`, and
/// otherwise a message.
fn gives_up(which: usize, sending: bool) -> i64 {
    let on = GIVEN_UP_ON[which].load(Ordering::SeqCst);
    let mut value = 0;
    for _ in 0..TRIES {
        let got = if sending {
            channel_send(on, 7, 0, MILLISECOND)
        } else {
            channel_receive(on, MILLISECOND, &mut value)
        };
        GAVE_UP[which].fetch_add(i64::from(got == TIMED_OUT), Ordering::SeqCst);
    }
    0
}

extern "C" fn gives_up_receiving(_env: i64, _thread: i64) -> i64 {
    gives_up(0, false)
}

extern "C" fn gives_up_sending(_env: i64, _thread: i64) -> i64 {
    gives_up(1, true)
}

extern "C" fn gives_up_listening(_env: i64, _thread: i64) -> i64 {
    gives_up(2, false)
}

/// A parked wait leaves a note on its channel to be woken through. One that runs out of time is
/// woken another way, and used to leave the note behind: a task waiting with a timeout in a loop
/// on a quiet channel added one each time, without end.
#[test]
fn a_parked_wait_that_runs_out_of_time_takes_its_note_back() {
    begin();
    let quiet = channel_new(1);
    let full = channel_new(1);
    assert_eq!(channel_send(full, 1, 0, FOREVER), DONE);
    let every = channel_new_every(4);
    let listener = channel_listen(every, 0);
    for (which, on) in [quiet, full, listener].into_iter().enumerate() {
        GIVEN_UP_ON[which].store(on, Ordering::SeqCst);
        GAVE_UP[which].store(0, Ordering::SeqCst);
    }
    for task in [launch(gives_up_receiving), launch(gives_up_sending), launch(gives_up_listening)] {
        assert_eq!(end(task), 0);
    }
    for gave_up in &GAVE_UP {
        assert_eq!(gave_up.load(Ordering::SeqCst), TRIES, "every wait ran out of time");
    }
    assert_eq!(noted(quiet), (0, 0), "a receive");
    assert_eq!(noted(full), (0, 0), "a send");
    assert_eq!(noted(every), (0, 0), "a listener's receive");
    for channel in [quiet, full, every] {
        channel_free(channel);
    }
    finish();
}

/// A wait takes back only its own note. A token is one worker's, so two tasks on two workers can
/// wait on one channel under the same token: the one whose time runs out leaves the other's note,
/// which the next send still wakes it through. And once a take has moved the count on, the wait's
/// note has gone with it, so it looks for nothing: a note left since under its name isn't its own.
#[test]
fn a_wait_takes_back_its_own_note_and_no_other_worker_s_under_the_same_token() {
    begin();
    let number = channel_new(1);
    let channel = find(number).unwrap();
    let token = mio::Token(5);
    let left_at = {
        let mut queue = channel.queue();
        queue.receivers.push(Waiter { pool: pool(), at: 0, token });
        queue.receivers.push(Waiter { pool: pool(), at: 1, token });
        channel.taken(Side::Receiving)
    };
    channel.take_back(Side::Receiving, (pool(), 0, token), left_at);
    let left: Vec<usize> = channel.queue().receivers.iter().map(|note| note.at).collect();
    assert_eq!(left, [1], "the note of the task on the other worker");
    let woken = {
        let mut queue = channel.queue();
        channel.take_notes(&mut queue, Side::Receiving)
    };
    assert_eq!(woken.len(), 1);
    channel.queue().receivers.push(Waiter { pool: pool(), at: 1, token });
    channel.take_back(Side::Receiving, (pool(), 1, token), left_at);
    assert_eq!(noted(number), (0, 1), "a note left after the take isn't the earlier wait's");
    channel.queue().receivers.clear();
    channel_free(number);
    finish();
}

static CUT: AtomicI64 = AtomicI64::new(0);
static CUT_SHORT: AtomicI64 = AtomicI64::new(-1);
static STOPPED_AS: AtomicI64 = AtomicI64::new(-1);
static BLOCK_GAVE: AtomicI64 = AtomicI64::new(-1);

extern "C" fn fails_at_once(_env: i64, _thread: i64) -> i64 {
    crate::embed::fail_with(Diagnostic::new("the task failed", Span::default()));
    0
}

/// Launches a task that fails, and waits for a message that never comes. The new task is put on
/// this one's worker, so it runs, and fails, only once this one is parked. Whether the wait failed
/// as stopped is noted, and that failure taken back, as the block's end puts the task's in its
/// place.
extern "C" fn waits_on_a_task_that_fails(_env: i64, _thread: i64) -> i64 {
    let task = launch(fails_at_once);
    let mut value = 0;
    CUT_SHORT.store(channel_receive(CUT.load(Ordering::SeqCst), PATIENCE, &mut value), Ordering::SeqCst);
    let stopped = failure().is_some_and(|message| message == crate::embed::STOPPED_FAILURE);
    STOPPED_AS.store(i64::from(stopped), Ordering::SeqCst);
    crate::embed::set_failed(0);
    let mut failure = 0;
    BLOCK_GAVE.store(launch_end(task, FOREVER, 0, &mut failure), Ordering::SeqCst);
    0
}

/// A parked wait whose code is stopped by a task it launched failing is woken by the failure, not
/// through its note, fails as stopped, and takes the note back too. The block's end then gives the
/// task's crash.
#[test]
fn a_parked_wait_stopped_by_a_task_that_failed_takes_its_note_back() {
    begin();
    let quiet = channel_new(1);
    CUT.store(quiet, Ordering::SeqCst);
    let task = launch(waits_on_a_task_that_fails);
    assert_eq!(end(task), 0);
    assert_eq!(BLOCK_GAVE.load(Ordering::SeqCst), 1, "the crash came out of its block");
    assert_eq!(CUT_SHORT.load(Ordering::SeqCst), DONE, "the wait was cut short");
    assert_eq!(STOPPED_AS.load(Ordering::SeqCst), 1, "failing as stopped");
    assert_eq!(noted(quiet), (0, 0));
    channel_free(quiet);
    finish();
}

/// A wait on a thread of its own, as `main`'s, beside a task still at work, isn't stopped while
/// none of its code's tasks has failed: it times out as it would.
#[test]
fn a_wait_beside_a_task_at_work_is_not_stopped() {
    use super::super::threads::Launcher;
    begin();
    let caller = Launcher::here();
    let at_work = Launcher::under(&caller);
    let channel = channel_new(1);
    let got = receive(channel, 50 * MILLISECOND);
    assert_eq!(got, (TIMED_OUT, 0));
    assert_eq!(failure(), None);
    at_work.ended(false);
    channel_free(channel);
    finish();
}

/// A wait on a thread of its own, as `main`'s, is woken and cut short as soon as a task its code
/// launched fails, failing as stopped, while another of its tasks is still at work: the code stops
/// at once, rather than wait to hear from the others.
#[test]
fn a_wait_is_stopped_at_once_by_a_failure_beside_a_task_at_work() {
    use super::super::threads::Launcher;
    begin();
    let caller = Launcher::here();
    let at_work = Launcher::under(&caller);
    let failing = Launcher::under(&caller);
    let channel = channel_new(1);
    // Fails only once the wait is asleep, however late that is: one that failed sooner, even just
    // after the wait began, could be found by its last look and leave nothing to wake.
    let fails = std::thread::spawn(move || {
        until_asleep(channel, 0, 1);
        failing.ended(true);
    });
    let started = Instant::now();
    let got = receive(channel, PATIENCE);
    fails.join().unwrap();
    assert_eq!(got.0, DONE, "cut short");
    assert!(started.elapsed() < Duration::from_secs(5), "woken by the failure");
    assert_eq!(failure().as_deref(), Some(crate::embed::STOPPED_FAILURE));
    assert!(caller.waits_woken() >= 1);
    caller.failure_said();
    at_work.ended(false);
    channel_free(channel);
    finish();
}

fn failure() -> Option<String> {
    with(|state| state.failure.take().map(|failure| failure.message))
}

#[test]
fn every_listener_gets_every_message_sent_after_it_started_listening() {
    begin();
    let channel = channel_new_every(8);
    channel_send(channel, 1, 0, FOREVER);
    let (first, second) = (channel_listen(channel, 0), channel_listen(channel, 0));
    assert_ne!(first, second);
    for word in [2, 3] {
        assert_eq!(channel_send(channel, word, 0, FOREVER), DONE);
    }
    for listener in [first, second] {
        assert_eq!(receive(listener, FOREVER), (DONE, 2));
        assert_eq!(receive(listener, FOREVER), (DONE, 3));
        assert_eq!(receive(listener, MILLISECOND), (TIMED_OUT, 0));
    }
    channel_free(channel);
    finish();
}

/// A listener let go of is forgotten by its channel and by `LISTENING`, as a listener's loop ends,
/// holding nothing: a server's channel that every connection listened to kept two entries for each
/// connection it had ever served, for as long as the channel lived, which grew a churning server's
/// memory in steps, past 100 MB in 40 minutes, with nothing live (#2920). Ten thousand listeners,
/// each sent messages holding blocks past the channel's size and receiving one, are let go of: the
/// channel then has none, nothing's live but what it keeps, and a listener still listening gets
/// what's sent. Letting go of one twice, of the channel's own number, of a number never given and
/// of a listener of a freed channel changes nothing, and the totals `FENNEC_COUNTS` gives say so.
#[test]
fn a_listener_let_go_of_is_forgotten_and_holds_nothing() {
    begin();
    let before = blocks();
    let (given_before, let_go_before) = every::listens();
    let channel = channel_new_every(4);
    let staying = channel_listen(channel, 1);
    for round in 0..10_000 {
        let listener = channel_listen(channel, 1);
        assert_eq!(every::listeners_of(channel), (2, 2));
        for _ in 0..3 {
            let sent = list(&["a message holding a block of its own, long enough"]);
            assert_eq!(channel_send(channel, sent, 1, FOREVER), DONE);
            heap::free(sent);
        }
        if round % 2 == 0 {
            let (got, received) = receive(listener, FOREVER);
            assert_eq!(got, DONE);
            with(|state| heap::release(state, u64::try_from(received).unwrap()));
        }
        channel_unlisten(listener);
        assert_eq!(every::listeners_of(channel), (1, 1));
        channel_unlisten(listener);
    }
    channel_unlisten(channel);
    channel_unlisten(-7);
    assert_eq!(every::listeners_of(channel), (1, 1));
    // What's kept is the channel's last four messages, whoever has read them.
    let kept = blocks() - before;
    let last = list(&["the last, for the one still listening"]);
    assert_eq!(channel_send(channel, last, 1, FOREVER), DONE);
    heap::free(last);
    assert_eq!(blocks() - before, kept);
    let mut heard = 0;
    while let (DONE, received) = receive(staying, MILLISECOND) {
        heard += 1;
        with(|state| heap::release(state, u64::try_from(received).unwrap()));
    }
    assert_eq!(heard, 4);
    channel_free(channel);
    assert_eq!(every::listeners_of(channel), (0, 0));
    channel_unlisten(staying);
    assert_eq!(blocks(), before);
    // What `FENNEC_COUNTS` says: every listener given, and only those let go of by unlisten, not the
    // one its channel's end forgot, nor any let go of twice or never given. Other tests listen and
    // let go at the same time, so the totals are at least these.
    let (given, let_go) = every::listens();
    assert!(given - given_before >= 10_001, "{given} given, from {given_before}");
    assert!(let_go - let_go_before >= 10_000, "{let_go} let go of, from {let_go_before}");
    finish();
}

/// A million listeners of one long-lived channel, each let go of when done, as a server's
/// connections are: the channel ends with none, and nothing names one (#2920).
#[test]
fn a_million_listeners_let_go_of_leave_their_channel_with_none() {
    begin();
    let channel = channel_new_every(4);
    for _ in 0..1_000_000 {
        let listener = channel_listen(channel, 1);
        channel_unlisten(listener);
    }
    assert_eq!(every::listeners_of(channel), (0, 0));
    channel_free(channel);
    finish();
}

/// A block an `Inbox` kept its listener with, with plain locks, where a `shared` value is an
/// ordinary block, lets the listener go when it's freed, and only then: before, the listener
/// still hears what's sent (#2920).
#[test]
fn a_plain_kept_listener_lets_its_listener_go_when_it_is_freed() {
    begin();
    let before = blocks();
    let channel = channel_new_every(4);
    let listener = channel_listen(channel, 1);
    let kept = list(&["standing in for an inbox's shared value"]);
    listener_flag(kept, listener);
    with(|state| heap::retain(state, u64::try_from(kept).unwrap()));
    with(|state| heap::release(state, u64::try_from(kept).unwrap()));
    assert_eq!(every::listeners_of(channel), (1, 1), "one copy is still held");
    assert_eq!(channel_send(channel, 7, 0, FOREVER), DONE);
    assert_eq!(receive(listener, MILLISECOND), (DONE, 7));
    heap::free(kept);
    assert_eq!(every::listeners_of(channel), (0, 0));
    assert_eq!(receive(listener, MILLISECOND).0, CLOSED);
    channel_free(channel);
    assert_eq!(blocks(), before);
    finish();
}

/// A channel to `.Every` made, listened to and freed over and over, each time its listener the only
/// one, while another thread receives from a plain channel: the plain receives skip the listeners'
/// lock while there are none, and every listener still gets its messages, received on the thread
/// that listened or on one it handed its number to. The plain receiver gets every message once.
#[test]
fn a_first_listener_coming_and_going_beside_plain_receives_misses_nothing() {
    const MESSAGES: i64 = 2_000;
    const ROUNDS: i64 = 50;
    begin();
    let plain = channel_new(16);
    let receiving = std::thread::spawn(move || {
        begin();
        let mut total = 0;
        for _ in 0..MESSAGES {
            let mut value = 0;
            assert_eq!(channel_receive(plain, PATIENCE, &mut value), DONE);
            total += value;
        }
        finish();
        total
    });
    let listening = std::thread::spawn(|| {
        begin();
        for round in 0..ROUNDS {
            let channel = channel_new_every(4);
            let listener = channel_listen(channel, 0);
            for word in [round, round + 1] {
                assert_eq!(channel_send(channel, word, 0, FOREVER), DONE);
            }
            if round % 5 == 0 {
                // Received on a thread given the listener's number after it was listening.
                let elsewhere = std::thread::spawn(move || {
                    begin();
                    let got = [receive(listener, PATIENCE), receive(listener, PATIENCE)];
                    finish();
                    got
                });
                assert_eq!(elsewhere.join().unwrap(), [(DONE, round), (DONE, round + 1)]);
            } else {
                assert_eq!(receive(listener, PATIENCE), (DONE, round));
                assert_eq!(receive(listener, PATIENCE), (DONE, round + 1));
            }
            channel_free(channel);
        }
        finish();
    });
    for word in 1..=MESSAGES {
        assert_eq!(channel_send(plain, word, 0, FOREVER), DONE);
    }
    assert_eq!(receiving.join().unwrap(), MESSAGES * (MESSAGES + 1) / 2);
    listening.join().unwrap();
    channel_free(plain);
    finish();
}

#[test]
fn sending_never_waits_and_a_listener_that_falls_behind_fails_loudly() {
    begin();
    let channel = channel_new_every(2);
    let behind = channel_listen(channel, 0);
    for word in 1..=5 {
        assert_eq!(channel_send(channel, word, 0, FOREVER), DONE, "full, it still doesn't wait");
    }
    assert!(!crate::embed::failed());
    receive(behind, FOREVER);
    assert!(crate::embed::failed());
    let said = failure().unwrap_or_default();
    assert!(said.contains("missing 3 messages") && said.contains("when_behind=.DropOldest"), "{said}");
    crate::embed::clear_failure();
    channel_free(channel);
    finish();
}

/// A plain receive from a channel to every listener fails, saying what to do, and takes nothing:
/// there's no one next message, as each listener has a place of its own in what's kept. It used
/// to take the oldest kept message out from under them, after which a listener that was caught
/// up never saw the next message sent, and nothing said so.
#[test]
fn a_plain_receive_from_a_channel_to_every_listener_fails_and_takes_nothing() {
    begin();
    let channel = channel_new_every(8);
    let listener = channel_listen(channel, 0);
    assert_eq!(channel_send(channel, 1, 0, FOREVER), DONE);
    assert_eq!(receive(listener, FOREVER), (DONE, 1), "the listener's caught up");
    for timeout in [FOREVER, MILLISECOND] {
        assert!(!crate::embed::failed());
        assert_eq!(receive(channel, timeout), (DONE, 0));
        assert!(crate::embed::failed());
        let said = failure().unwrap_or_default();
        assert!(said.contains("to every listener") && said.contains("`inbox()`"), "{said}");
        crate::embed::clear_failure();
    }
    // Nothing was taken, so the listener hears what's sent next, which it used to miss.
    for word in [2, 3] {
        assert_eq!(channel_send(channel, word, 0, FOREVER), DONE);
    }
    assert_eq!(receive(listener, FOREVER), (DONE, 2));
    assert_eq!(receive(listener, FOREVER), (DONE, 3));
    // A work queue is received from as ever.
    let queue = channel_new(2);
    assert_eq!(channel_send(queue, 9, 0, FOREVER), DONE);
    assert_eq!(receive(queue, FOREVER), (DONE, 9));
    assert!(!crate::embed::failed());
    channel_free(queue);
    channel_free(channel);
    finish();
}

#[test]
fn a_listener_that_drops_the_oldest_goes_on_from_what_is_kept() {
    begin();
    let channel = channel_new_every(2);
    let skipping = channel_listen(channel, 1);
    for word in 1..=5 {
        channel_send(channel, word, 0, FOREVER);
    }
    assert_eq!(receive(skipping, FOREVER), (DONE, 4));
    assert_eq!(receive(skipping, FOREVER), (DONE, 5));
    assert!(!crate::embed::failed());
    channel_free(channel);
    finish();
}

#[test]
fn each_listener_gets_a_copy_of_its_own_of_a_message_holding_blocks() {
    begin();
    let before = blocks();
    let channel = channel_new_every(4);
    let (first, second) = (channel_listen(channel, 0), channel_listen(channel, 0));
    let sent = list(&["for", "every listener"]);
    channel_send(channel, sent, 1, FOREVER);
    heap::free(sent);
    let (_, one) = receive(first, FOREVER);
    let (_, other) = receive(second, FOREVER);
    assert_ne!(one, other);
    assert_eq!(lines(one), ["for", "every listener"]);
    assert_eq!(lines(other), ["for", "every listener"]);
    for received in [one, other] {
        with(|state| heap::release(state, u64::try_from(received).unwrap()));
    }
    channel_free(channel);
    assert_eq!(blocks(), before, "nothing's left behind, the copy the channel kept included");
    finish();
}

#[test]
fn a_closed_channel_to_every_lets_each_listener_drain_then_says_so() {
    begin();
    let channel = channel_new_every(4);
    let listener = channel_listen(channel, 0);
    channel_send(channel, 7, 0, FOREVER);
    channel_close(channel);
    assert_eq!(channel_send(channel, 8, 0, FOREVER), CLOSED);
    assert_eq!(receive(listener, FOREVER), (DONE, 7));
    assert_eq!(receive(listener, FOREVER), (CLOSED, 0));
    channel_free(channel);
    assert_eq!(receive(listener, FOREVER), (CLOSED, 0), "a freed channel's listeners act as closed");
    finish();
}

#[test]
fn listening_to_a_work_queue_is_receiving_from_it() {
    begin();
    let channel = channel_new(2);
    assert_eq!(channel_listen(channel, 0), channel);
    channel_free(channel);
    finish();
}

static LISTENERS: [AtomicI64; 2] = [AtomicI64::new(0), AtomicI64::new(0)];
static HEARD: [AtomicI64; 2] = [AtomicI64::new(0), AtomicI64::new(0)];

extern "C" fn first_listens(_env: i64, _thread: i64) -> i64 {
    listens(0)
}

extern "C" fn second_listens(_env: i64, _thread: i64) -> i64 {
    listens(1)
}

/// Adds up all it hears, parked while it waits, until the channel's closed.
fn listens(which: usize) -> i64 {
    let listener = LISTENERS[which].load(Ordering::SeqCst);
    let mut value = 0;
    while channel_receive(listener, PATIENCE, &mut value) == DONE {
        HEARD[which].fetch_add(value, Ordering::SeqCst);
    }
    0
}

#[test]
fn two_tasks_listening_each_hear_everything_sent() {
    begin();
    let channel = channel_new_every(128);
    for (which, slot) in LISTENERS.iter().enumerate() {
        slot.store(channel_listen(channel, 0), Ordering::SeqCst);
        HEARD[which].store(0, Ordering::SeqCst);
    }
    let tasks = [launch(first_listens), launch(second_listens)];
    for word in 1..=100 {
        assert_eq!(channel_send(channel, word, 0, FOREVER), DONE);
    }
    channel_close(channel);
    for task in tasks {
        assert_eq!(end(task), 0);
    }
    channel_free(channel);
    for heard in &HEARD {
        assert_eq!(heard.load(Ordering::SeqCst), (1..=100).sum::<i64>());
    }
    finish();
}

/// A channel this thread found, and keeps to find again without the lock every thread takes, is
/// gone once it's freed, as it is to a thread that never found it: a send says it's closed, and a
/// receive that there's nothing more.
#[test]
fn a_channel_found_and_kept_is_gone_once_it_s_freed() {
    begin();
    let channel = channel_new(2);
    assert_eq!(channel_send(channel, 7, 0, FOREVER), DONE);
    let mut got = 0;
    assert_eq!(channel_receive(channel, FOREVER, &mut got), DONE);
    assert_eq!(got, 7);
    assert!(kept_to_find(channel), "kept to find again");
    channel_free(channel);
    assert_eq!(channel_send(channel, 8, 0, FOREVER), CLOSED);
    assert_eq!(channel_receive(channel, FOREVER, &mut got), CLOSED);
    finish();
}

/// Two channels whose numbers share a place among those a thread keeps to find, used in turn: each
/// send and receive finds its own channel, never the other one, though each takes the place from
/// the other at every look.
#[test]
fn two_channels_that_share_a_kept_place_each_find_their_own() {
    begin();
    let first = channel_new(4);
    // Numbers are given out across every test running at once, so others are made until one
    // shares the first's place, within a few thousand.
    let mut made = Vec::new();
    let second = loop {
        let channel = channel_new(4);
        if kept_at(channel) == kept_at(first) {
            break channel;
        }
        made.push(channel);
        assert!(made.len() < 10_000, "no channel shared the first's place");
    };
    assert_ne!(first, second);
    for round in 0..3 {
        assert_eq!(channel_send(first, 100 + round, 0, FOREVER), DONE);
        assert_eq!(channel_send(second, 200 + round, 0, FOREVER), DONE);
        assert_eq!(receive(first, FOREVER), (DONE, 100 + round), "the first's own");
        assert_eq!(receive(second, FOREVER), (DONE, 200 + round), "the second's own");
    }
    assert!(kept_to_find(second) && !kept_to_find(first), "the place is the last one found's");
    channel_free(second);
    assert_eq!(receive(first, MILLISECOND), (TIMED_OUT, 0), "the first is still open, and empty");
    assert_eq!(receive(second, MILLISECOND).0, CLOSED);
    for channel in made {
        channel_free(channel);
    }
    channel_free(first);
    finish();
}

/// The channels the freed-while-kept test's task uses: the one it finds and keeps, one to say it
/// has, and one to be told it's been freed. Then what a send on the kept one came to.
static KEPT: AtomicI64 = AtomicI64::new(0);
static READY: AtomicI64 = AtomicI64::new(0);
static GO: AtomicI64 = AtomicI64::new(0);
static AFTER_FREE: AtomicI64 = AtomicI64::new(-1);

/// Finds and keeps a channel by receiving from it, says so, waits to be told it's been freed on
/// another thread, then sends on it.
extern "C" fn keeps_then_sends(_env: i64, _thread: i64) -> i64 {
    let (kept, ready, go) =
        (KEPT.load(Ordering::SeqCst), READY.load(Ordering::SeqCst), GO.load(Ordering::SeqCst));
    let mut value = 0;
    if channel_receive(kept, PATIENCE, &mut value) != DONE || channel_send(ready, 1, 0, PATIENCE) != DONE {
        return 0;
    }
    if channel_receive(go, PATIENCE, &mut value) == DONE {
        AFTER_FREE.store(channel_send(kept, 9, 0, PATIENCE), Ordering::SeqCst);
    }
    0
}

/// A channel another thread found and keeps to find again, freed on this one, is closed to that
/// thread's next send: it never reaches the freed channel.
#[test]
fn a_channel_freed_while_another_thread_keeps_it_is_closed_to_that_thread() {
    begin();
    let (kept, ready, go) = (channel_new(2), channel_new(2), channel_new(2));
    KEPT.store(kept, Ordering::SeqCst);
    READY.store(ready, Ordering::SeqCst);
    GO.store(go, Ordering::SeqCst);
    let task = launch(keeps_then_sends);
    assert_eq!(channel_send(kept, 1, 0, PATIENCE), DONE);
    let mut value = 0;
    assert_eq!(channel_receive(ready, PATIENCE, &mut value), DONE, "the task found it");
    channel_free(kept);
    assert_eq!(channel_send(go, 1, 0, PATIENCE), DONE);
    assert_eq!(end(task), 0);
    assert_eq!(AFTER_FREE.load(Ordering::SeqCst), CLOSED);
    channel_free(ready);
    channel_free(go);
    finish();
}

/// A thread that found a channel may keep it a while after it's freed, and what it keeps is small:
/// the messages left in it go, and so does what named its listeners.
#[test]
fn a_freed_channel_a_thread_keeps_holds_no_messages_and_no_listeners() {
    begin();
    let channel = channel_new_every(4);
    for _ in 0..3 {
        assert!(channel_listen(channel, 1) > 0);
    }
    assert_eq!(channel_send(channel, 1, 0, FOREVER), DONE);
    let kept = find(channel).unwrap();
    let held = || {
        let queue = kept.queue();
        (queue.messages.len(), queue.every.as_ref().map(every::Listeners::count))
    };
    assert_eq!(held(), (1, Some(3)));
    channel_free(channel);
    assert_eq!(held(), (0, Some(0)));
    finish();
}

/// How many threads are asleep on `channel`, waiting for room and for a message, and how many
/// times it's told them to look again.
fn asleep(channel: i64) -> (usize, usize, i64) {
    let found = find(channel).unwrap();
    let queue = found.queue();
    (queue.asleep.for_room.untold, queue.asleep.for_a_message.untold, found.told.load(Ordering::Relaxed))
}

/// Waits until `channel` has `room` threads asleep for room and `message` for a message, however
/// long the machine takes to get there. A count that never comes fails the test after a minute.
fn until_asleep(channel: i64, room: usize, message: usize) {
    let started = Instant::now();
    while asleep(channel).0 != room || asleep(channel).1 != message {
        let waited = started.elapsed() < Duration::from_secs(60);
        assert!(waited, "waited a minute for {room} and {message} asleep: {:?}", asleep(channel));
        std::thread::yield_now();
    }
}

/// A thread of its own with a runtime, as a thread that isn't a task has: its waits on a channel
/// block it.
fn thread<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> std::thread::JoinHandle<T> {
    std::thread::spawn(move || {
        begin();
        let done = body();
        finish();
        done
    })
}

/// A channel tells the threads asleep on it to look again only when there are some. It told them
/// at every send and every receive, asleep or not, which on Linux is a system call each time. The
/// count of who's asleep is kept under the queue's lock by the wait itself, so a thread that's
/// about to sleep is counted before the queue can change, and a change never finds the count
/// behind.
#[test]
fn a_channel_tells_the_threads_asleep_on_it_and_nobody_when_there_are_none() {
    begin();
    let channel = channel_new(8);
    for round in 0..1_000 {
        assert_eq!(channel_send(channel, round, 0, PATIENCE), DONE);
        assert_eq!(receive(channel, PATIENCE), (DONE, round));
    }
    assert_eq!(asleep(channel), (0, 0, 0), "nobody was asleep, so nobody was told");
    // A receive with nothing to take sleeps, and the send that comes tells it, once.
    let waiting = thread(move || receive(channel, PATIENCE));
    until_asleep(channel, 0, 1);
    assert_eq!(channel_send(channel, 7, 0, PATIENCE), DONE);
    assert_eq!(waiting.join().unwrap(), (DONE, 7), "it has the message well within its patience");
    // Told once. A thread may wake by itself, and one that had just then was looking again, not
    // asleep, when the send came: then it took the message untold.
    let (for_room, for_a_message, told) = asleep(channel);
    assert_eq!((for_room, for_a_message), (0, 0));
    assert!(told <= 1, "{told}");
    // A wait that runs out of time is no longer counted, and the send after it tells nobody.
    assert_eq!(receive(channel, MILLISECOND), (TIMED_OUT, 0));
    assert_eq!(channel_send(channel, 8, 0, PATIENCE), DONE);
    assert_eq!(asleep(channel), (0, 0, told));
    channel_free(channel);
    finish();
}

/// Eight threads send through a channel with room for one message, so nearly every send sleeps
/// until there's room, and none is left asleep: all 4,000 messages arrive, each once, or 800 under
/// Miri, whose 4,000 took about 7 minutes of its CPU. A sender left
/// asleep at the end shows as a send or a receive that runs out of time, not as a test that hangs.
/// A wake lost along the way, and made up for by the next one, this can't see: that's what the test
/// of the first free slot is for.
#[test]
fn many_threads_sending_through_a_channel_of_one_are_each_woken_for_room() {
    const SENDERS: i64 = 8;
    const EACH: i64 = if cfg!(miri) { 100 } else { 500 };
    begin();
    let channel = channel_new(1);
    let senders: Vec<_> = (0..SENDERS)
        .map(|sender| {
            thread(move || (0..EACH).all(|at| channel_send(channel, sender * EACH + at, 0, PATIENCE) == DONE))
        })
        .collect();
    let mut seen = vec![false; usize::try_from(SENDERS * EACH).unwrap()];
    for _ in 0..SENDERS * EACH {
        let (got, value) = receive(channel, PATIENCE);
        assert_eq!(got, DONE, "a message never came: {:?}", asleep(channel));
        let at = usize::try_from(value).unwrap();
        assert!(!std::mem::replace(&mut seen[at], true), "{value} came twice");
    }
    assert!(senders.into_iter().all(|sender| sender.join().unwrap()), "every send went");
    assert_eq!(receive(channel, MILLISECOND), (TIMED_OUT, 0), "and nothing more");
    let (for_room, for_a_message, told) = asleep(channel);
    assert_eq!((for_room, for_a_message), (0, 0));
    assert!(told > 0, "eight threads through room for one, and none ever slept");
    channel_free(channel);
    finish();
}

/// Threads asleep on a channel are told once to look again, however many messages cross before they
/// get to. Each message told them until they were up, a system call every time.
#[test]
fn a_thread_asleep_is_told_once_until_it_sleeps_again() {
    let mut sleepers = Sleepers::default();
    assert!(!sleepers.tells(), "nobody's asleep");
    let (first, second) = (sleepers.sleeps(), sleepers.sleeps());
    assert!(!sleepers.told_since(first));
    // One's time runs out untold, and the other is still counted.
    sleepers.woke(second);
    assert_eq!(sleepers.untold, 1);
    assert!(sleepers.tells(), "the first message tells it");
    assert!(sleepers.told_since(first));
    assert!(!sleepers.tells(), "the next, before it's up, doesn't");
    // Another falls asleep before the one told is up, which mustn't take back the other's count.
    let third = sleepers.sleeps();
    sleepers.woke(first);
    assert_eq!(sleepers.untold, 1);
    assert!(!sleepers.told_since(third));
    assert!(sleepers.tells(), "the one that fell asleep since is told in its turn");
    sleepers.woke(third);
    assert_eq!(sleepers.untold, 0);
}

/// A thread asleep sending is woken at the first free slot, not once the channel has emptied
/// some way. With room for four and four waiting, one receive is enough for the fifth to go.
/// Waking it later would leave it asleep with room free, for ever if nothing more were received.
#[test]
fn a_thread_asleep_sending_is_woken_at_the_first_free_slot() {
    begin();
    let channel = channel_new(4);
    for word in 1..=4 {
        assert_eq!(channel_send(channel, word, 0, PATIENCE), DONE);
    }
    let fifth = thread(move || channel_send(channel, 5, 0, PATIENCE));
    until_asleep(channel, 1, 0);
    assert_eq!(receive(channel, PATIENCE), (DONE, 1));
    assert_eq!(fifth.join().unwrap(), DONE, "one free slot was enough");
    for word in 2..=5 {
        assert_eq!(receive(channel, PATIENCE), (DONE, word));
    }
    channel_free(channel);
    finish();
}

/// A thread asleep listening to a channel to every listener is woken by a send, as one asleep on
/// a work queue is: a listener that isn't a task sleeps on the same count.
#[test]
fn a_thread_asleep_listening_is_woken_by_a_send() {
    begin();
    let channel = channel_new_every(8);
    let listener = channel_listen(channel, 0);
    let listening = thread(move || receive(listener, PATIENCE));
    until_asleep(channel, 0, 1);
    assert_eq!(channel_send(channel, 9, 0, PATIENCE), DONE);
    assert_eq!(listening.join().unwrap(), (DONE, 9));
    assert_eq!((asleep(channel).0, asleep(channel).1), (0, 0));
    channel_free(channel);
    finish();
}

/// Closing a channel wakes a thread asleep sending to it, and one asleep receiving from it: each
/// is told it's closed, rather than left asleep.
#[test]
fn closing_a_channel_wakes_the_threads_asleep_sending_to_it_and_receiving_from_it() {
    begin();
    let full = channel_new(1);
    assert_eq!(channel_send(full, 1, 0, PATIENCE), DONE);
    let sending = thread(move || channel_send(full, 2, 0, PATIENCE));
    until_asleep(full, 1, 0);
    channel_close(full);
    assert_eq!(sending.join().unwrap(), CLOSED);
    assert_eq!(receive(full, PATIENCE), (DONE, 1), "what was sent before is still taken");
    assert_eq!(receive(full, PATIENCE), (CLOSED, 0));
    let empty = channel_new(1);
    let receiving = thread(move || receive(empty, PATIENCE));
    until_asleep(empty, 0, 1);
    channel_close(empty);
    assert_eq!(receiving.join().unwrap(), (CLOSED, 0));
    channel_free(full);
    channel_free(empty);
    finish();
}

/// Four threads send and four receive through a channel of one, with some of the sends and
/// receives giving up after a millisecond and trying again, so sleeping, being told, running out
/// of time and closing all cross each other. Every message sent arrives once, every thread ends,
/// and nobody's left counted asleep. Nothing waits for ever: a thread left asleep runs out of its
/// patience and fails the test.
#[test]
fn senders_and_receivers_crossing_on_a_channel_of_one_all_finish() {
    const SENDERS: i64 = 4;
    const EACH: i64 = 5_000;
    begin();
    let channel = channel_new(1);
    let senders: Vec<_> = (0..SENDERS)
        .map(|sender| {
            thread(move || {
                (0..EACH).all(|at| {
                    let value = sender * EACH + at;
                    // Every third send tries with a millisecond first, and goes on if it has to.
                    let quick =
                        if at % 3 == 0 { channel_send(channel, value, 0, MILLISECOND) } else { TIMED_OUT };
                    quick == DONE || channel_send(channel, value, 0, PATIENCE) == DONE
                })
            })
        })
        .collect();
    let receivers: Vec<_> = (0..4)
        .map(|receiver| {
            thread(move || {
                let (mut count, mut sum) = (0_i64, 0_i64);
                loop {
                    let patience = if (count + receiver) % 5 == 0 { MILLISECOND } else { PATIENCE };
                    match receive(channel, patience) {
                        (DONE, value) => {
                            count += 1;
                            sum += value;
                        }
                        (TIMED_OUT, _) if patience == MILLISECOND => {}
                        (how, _) => return (count, sum, how),
                    }
                }
            })
        })
        .collect();
    // Closed whether or not every send went, so the receivers end either way.
    let sent: Vec<bool> = senders.into_iter().map(|sender| sender.join().unwrap()).collect();
    channel_close(channel);
    let ended: Vec<(i64, i64, i64)> =
        receivers.into_iter().map(|receiver| receiver.join().unwrap()).collect();
    assert!(sent.iter().all(|went| *went), "every send went");
    let all = SENDERS * EACH;
    assert!(ended.iter().all(|(_, _, how)| *how == CLOSED), "each receiver ended at the close: {ended:?}");
    assert_eq!(ended.iter().map(|(count, _, _)| count).sum::<i64>(), all);
    assert_eq!(ended.iter().map(|(_, sum, _)| sum).sum::<i64>(), all * (all - 1) / 2);
    assert_eq!((asleep(channel).0, asleep(channel).1), (0, 0));
    channel_free(channel);
    finish();
}

/// The channels the runs test's task drains, and how many it has taken from each.
static IN_RUNS: [AtomicI64; 2] = [AtomicI64::new(0), AtomicI64::new(0)];
static TAKEN: [AtomicI64; 2] = [AtomicI64::new(0), AtomicI64::new(0)];

fn drains_counting(which: usize) -> i64 {
    let mut value = 0;
    while channel_receive(IN_RUNS[which].load(Ordering::SeqCst), PATIENCE, &mut value) == DONE {
        TAKEN[which].fetch_add(1, Ordering::SeqCst);
    }
    0
}

extern "C" fn drains_the_first(_env: i64, _thread: i64) -> i64 {
    drains_counting(0)
}

extern "C" fn drains_the_second(_env: i64, _thread: i64) -> i64 {
    drains_counting(1)
}

/// Waits until a task that's taken `taken` messages in all is parked on channel `which`, and gives
/// back whether messages come to it in runs.
fn parked_in_runs(which: usize, taken: i64) -> bool {
    let channel = find(IN_RUNS[which].load(Ordering::SeqCst)).unwrap();
    until("parked", || TAKEN[which].load(Ordering::SeqCst) == taken && channel.queue().receivers.len() == 1);
    channel.queue().in_runs
}

/// A receiver's wake can wait a moment only when it took a run of messages before it parked. One
/// that finds a single message each time is woken at once by the next, and a message that waited
/// arrives though nobody who sent it waits or sends another.
#[test]
fn a_receiver_waits_for_more_messages_only_after_a_run_of_them() {
    begin();
    let channel = channel_new(64);
    IN_RUNS[0].store(channel, Ordering::SeqCst);
    let run = i64::try_from(RUN).unwrap();
    for word in 0..run {
        assert_eq!(channel_send(channel, word, 0, PATIENCE), DONE);
    }
    let task = launch(drains_the_first);
    assert!(parked_in_runs(0, run), "it took a run before it parked");
    // This thread only looks from here on, so the message arrives by the worker's own doing.
    assert_eq!(channel_send(channel, 1, 0, PATIENCE), DONE);
    assert!(!parked_in_runs(0, run + 1), "it took one since");
    assert_eq!(channel_send(channel, 1, 0, PATIENCE), DONE);
    assert!(!parked_in_runs(0, run + 2));
    channel_close(channel);
    assert_eq!(end(task), 0);
    channel_free(channel);
    finish();
}

/// A wake that waits for more messages goes once enough have come, though whoever sends them never
/// waits: `soon` is taken by the message that makes it enough, and by a receive.
#[test]
fn enough_messages_hurry_a_receiver_that_waits_for_more() {
    begin();
    let channel = channel_new(8);
    IN_RUNS[1].store(channel, Ordering::SeqCst);
    let task = launch(drains_the_second);
    let mut sent = 0;
    for round in 0..200 {
        // Runs of one to eight, so a wake is hurried, or goes by itself, or the sender waits.
        for word in 0..=round % 8 {
            assert_eq!(channel_send(channel, word, 0, PATIENCE), DONE);
            sent += 1;
        }
        parked_in_runs(1, sent);
        assert!(find(channel).unwrap().queue().soon.is_none(), "a receive took it");
    }
    channel_close(channel);
    assert_eq!(end(task), 0);
    channel_free(channel);
    finish();
}

/// A worker takes what it's sent to do soon when the job it's in ends, asked to hurry or not.
#[test]
fn a_worker_takes_what_can_wait_after_the_job_it_is_in() {
    static BUSY: AtomicI64 = AtomicI64::new(0);
    static DID: AtomicI64 = AtomicI64::new(0);
    for hurried in [false, true] {
        BUSY.store(0, Ordering::SeqCst);
        DID.store(0, Ordering::SeqCst);
        pool().run_on(
            0,
            Box::new(|_| {
                BUSY.store(1, Ordering::SeqCst);
                while BUSY.load(Ordering::SeqCst) == 1 {
                    std::thread::yield_now();
                }
            }),
        );
        until("busy", || BUSY.load(Ordering::SeqCst) == 1);
        pool().run_on_soon(0, Box::new(|_| DID.store(1, Ordering::SeqCst)));
        assert!(pool().has_mail(), "it counts as mail for the deadlock check");
        if hurried {
            crate::embed::parallel::hurry_owed();
        }
        assert_eq!(DID.load(Ordering::SeqCst), 0);
        BUSY.store(2, Ordering::SeqCst);
        until("done", || DID.load(Ordering::SeqCst) == 1);
    }
}

/// Keeps the only worker of `pool` in a job until `held` is 2, so its mail stays as it's sent.
fn hold(pool: &'static Pool, held: &'static AtomicI64) {
    held.store(0, Ordering::SeqCst);
    pool.run_on(
        0,
        Box::new(|_| {
            held.store(1, Ordering::SeqCst);
            while held.load(Ordering::SeqCst) == 1 {
                std::thread::yield_now();
            }
        }),
    );
    until("held", || held.load(Ordering::SeqCst) == 1);
}

/// What a sender owes a worker that's to take its mail soon is that it takes it now, once the
/// sender waits.
#[test]
fn a_sender_about_to_wait_hurries_the_workers_it_sent_mail_that_can_wait() {
    static HELD: AtomicI64 = AtomicI64::new(0);
    static DID: AtomicI64 = AtomicI64::new(0);
    let pool = pool_of(1);
    hold(pool, &HELD);
    pool.run_on_soon(0, Box::new(|_| DID.store(1, Ordering::SeqCst)));
    assert!(!pool.is_hurried(0), "it can wait");
    crate::embed::parallel::hurry_owed();
    assert!(pool.is_hurried(0), "it can't any more");
    HELD.store(2, Ordering::SeqCst);
    until("done", || DID.load(Ordering::SeqCst) == 1);
}

static ENOUGH_ON: AtomicI64 = AtomicI64::new(0);

extern "C" fn drains_for_enough(_env: i64, _thread: i64) -> i64 {
    let mut value = 0;
    while channel_receive(ENOUGH_ON.load(Ordering::SeqCst), PATIENCE, &mut value) == DONE {}
    0
}

/// A parked receiver's wake waits only when its messages come in runs, and only until enough of
/// them wait: 32, or half of what the channel holds if that's fewer. Any other goes at once.
#[test]
fn a_wake_waits_only_for_a_run_and_only_until_enough_wait() {
    static HELD: AtomicI64 = AtomicI64::new(0);
    begin();
    let pool = pool_of(1);
    // What each channel holds, whether its messages come in runs, and how many it takes for the
    // receiver to be woken at once.
    for (size, in_runs, enough) in
        [(64, true, 32), (100, true, 32), (9, true, 5), (2, true, 1), (64, false, 1)]
    {
        let channel = channel_new(size);
        ENOUGH_ON.store(channel, Ordering::SeqCst);
        let task = launch_on(pool, drains_for_enough, 0);
        let found = find(channel).unwrap();
        until("parked", || found.queue().receivers.len() == 1);
        hold(pool, &HELD);
        found.queue().in_runs = in_runs;
        for sent in 1..=enough {
            assert_eq!(channel_send(channel, sent, 0, PATIENCE), DONE);
            let waits = sent < enough;
            let case = format!("{sent} sent of {size}, in runs: {in_runs}");
            assert_eq!(found.queue().soon.is_some(), waits, "{case}");
            assert_eq!(pool.is_hurried(0), !waits, "{case}");
        }
        HELD.store(2, Ordering::SeqCst);
        channel_close(channel);
        assert_eq!(end(task), 0);
        channel_free(channel);
    }
    finish();
}

/// The channel the stopped-with-a-message test's tasks receive from, the worker each is on, and
/// how many have ended.
static STOPPED_ON: AtomicI64 = AtomicI64::new(0);
static STOPPED_AT: AtomicI64 = AtomicI64::new(0);
static STOPPED_TOOK: AtomicI64 = AtomicI64::new(0);

extern "C" fn drains_until_stopped(_env: i64, _thread: i64) -> i64 {
    let at = crate::embed::parallel::here().map_or(-1, |(_, at)| i64::try_from(at).unwrap_or(-1));
    STOPPED_AT.store(at, Ordering::SeqCst);
    let mut value = 0;
    while channel_receive(STOPPED_ON.load(Ordering::SeqCst), PATIENCE, &mut value) == DONE
        && !crate::embed::failed()
    {
        STOPPED_TOOK.fetch_add(1, Ordering::SeqCst);
    }
    0
}

/// A stop and a message's wake that both wait for a worker reach a parked task together, whichever
/// was sent first: it ends, stopped, leaving no note behind, and the wake left over disturbs
/// nothing on that worker. Each round's task is launched after the last one's two wakes, and must
/// still take what it's sent.
#[test]
fn a_stop_and_a_waiting_wake_reach_a_task_together() {
    static HELD: AtomicI64 = AtomicI64::new(0);
    begin();
    let run = i64::try_from(RUN).unwrap();
    for round in 0..20 {
        let channel = channel_new(64);
        STOPPED_ON.store(channel, Ordering::SeqCst);
        STOPPED_TOOK.store(0, Ordering::SeqCst);
        for word in 0..run {
            assert_eq!(channel_send(channel, word, 0, PATIENCE), DONE);
        }
        let task = launch(drains_until_stopped);
        let found = find(channel).unwrap();
        until("parked", || STOPPED_TOOK.load(Ordering::SeqCst) == run && found.queue().receivers.len() == 1);
        assert!(found.queue().in_runs, "its next wake can wait");
        // Its worker is held in a job, so what's sent to it stays in its mail until it's let go.
        HELD.store(0, Ordering::SeqCst);
        let at = usize::try_from(STOPPED_AT.load(Ordering::SeqCst)).unwrap();
        pool().run_on(
            at,
            Box::new(|_| {
                HELD.store(1, Ordering::SeqCst);
                while HELD.load(Ordering::SeqCst) == 1 {
                    std::thread::yield_now();
                }
            }),
        );
        until("held", || HELD.load(Ordering::SeqCst) == 1);
        let message_first = round % 2 == 0;
        if message_first {
            assert_eq!(channel_send(channel, 7, 0, PATIENCE), DONE);
            assert!(found.queue().soon.is_some(), "the wake is one that can wait");
        }
        let lets_go = thread(move || {
            // Long enough for the stop below to be sent.
            std::thread::sleep(Duration::from_millis(5));
            let sent = message_first || channel_send(channel, 7, 0, PATIENCE) == DONE;
            HELD.store(2, Ordering::SeqCst);
            sent
        });
        let mut failure = 0;
        assert_eq!(launch_end(task, FOREVER, 1, &mut failure), 0, "stopped, quietly, in round {round}");
        assert!(lets_go.join().unwrap());
        assert_eq!(noted(channel), (0, 0), "in round {round}");
        channel_free(channel);
    }
    finish();
}
