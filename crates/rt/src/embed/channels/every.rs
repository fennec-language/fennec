//! Channels to `.Every`: `with Channel[Hit](size=1024, to=.Every) as hits:`. Every listener gets
//! every message sent after it started listening, and receiving reads as it does from any channel,
//! `for hit in hits`.
//!
//! - **Sending never waits.** The channel keeps the last `size` messages. When it's full, a send lets
//!   the oldest go.
//! - **A listener that falls behind fails loudly,** at its next receive, as a crash does. That's a
//!   listener whose next message has gone. If it asked for `when_behind=.DropOldest`, it goes on
//!   from the oldest message still kept instead.
//! - **Each listener gets its own copy:** a message holding blocks is copied once at `send`, and each
//!   listener that receives it takes a copy of that copy.
//!
//! A listener is a number of its own, given by `fennec_channel_listen`, which `receive` takes in
//! place of the channel's. A listener of a work-queue channel is the channel itself.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use fennec_syntax::{Diagnostic, Span};

use super::super::table::Table;
use super::super::{State, attempt, guarded, heap, with};
use super::{
    CLOSED, Channel, DONE, Found, Message, NEXT, Queue, Side, TIMED_OUT, Waited, channels, deadline, find,
    wait,
};

/// Where each listener of a channel to `.Every` is up to.
#[derive(Default)]
pub(super) struct Listeners {
    /// The number of the oldest message kept: messages are numbered from 0 as they're sent.
    first: u64,
    by_number: HashMap<i64, Listener>,
}

impl Listeners {
    /// Its channel is freed: none is listening any more, and what named them goes.
    pub(super) fn forget_all(&mut self) {
        self.by_number = HashMap::new();
    }

    /// How many are listening.
    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        self.by_number.len()
    }
}

struct Listener {
    /// The number of the next message it reads.
    next: u64,
    drop_oldest: bool,
}

/// Each listener's channel, by the listener's number.
static LISTENING: Mutex<Option<HashMap<i64, i64>>> = Mutex::new(None);

/// Whether `LISTENING` has any listener, set with it held whenever it changes, so a receive in a
/// program with none, which is most, never takes it. Every receive asks whether its number is a
/// listener's, and with every worker asking for each message it was the most waited-for lock in
/// `chat_server`: 1,400 waits in the system a run on macOS, where a wait for a lock sleeps.
static ANY_LISTENING: AtomicBool = AtomicBool::new(false);

/// How many listeners have been given out, and how many of those let go of by
/// [`channel_unlisten`], not by their channel being freed: what `FENNEC_COUNTS` says at the end, for
/// a test that a program's short-lived listeners of a long-lived channel are let go of, every way
/// they end, where the channel's own end would forget them all anyway (#2920).
static LISTENED: AtomicU64 = AtomicU64::new(0);
static UNLISTENED: AtomicU64 = AtomicU64::new(0);

/// How many listeners have been given out, and how many [`channel_unlisten`] let go of.
pub(crate) fn listens() -> (u64, u64) {
    (LISTENED.load(Ordering::Relaxed), UNLISTENED.load(Ordering::Relaxed))
}

fn listening_to<T>(use_it: impl FnOnce(&mut HashMap<i64, i64>) -> T) -> T {
    let mut listening = LISTENING.lock().unwrap_or_else(PoisonError::into_inner);
    let listening = listening.get_or_insert_with(HashMap::new);
    let used = use_it(listening);
    ANY_LISTENING.store(!listening.is_empty(), Ordering::Release);
    used
}

/// `fennec_channel_new_every(size)`: an open channel to `.Every`, keeping the last `size` messages.
/// A size below 1 fails.
pub extern "C" fn channel_new_every(size: i64) -> i64 {
    let Some(size) = super::size_of(size) else { return 0 };
    let queue = Queue { every: Some(Listeners::default()), ..Queue::default() };
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let channel = Channel {
        number,
        size,
        replay: crate::replay::place("c"),
        queue: super::Apart(Mutex::new(queue)),
        ahead: super::Apart::default(),
        changed: Condvar::new(),
        freed: AtomicBool::new(false),
        #[cfg(test)]
        told: std::sync::atomic::AtomicI64::new(0),
        to_every: true,
        #[cfg(any(test, feature = "threads"))]
        taken: Default::default(),
    };
    channels(|channels| channels.insert(number, Arc::new(channel)));
    number
}

/// `fennec_channel_listen(channel, drop_oldest)`: starts listening to a channel to `.Every`, from the
/// next message sent, giving back the number `receive` takes. With `drop_oldest` 1, falling behind
/// skips what's gone instead of failing. Of a work-queue channel, it gives back the channel's own.
pub extern "C" fn channel_listen(channel: i64, drop_oldest: i64) -> i64 {
    let Some(found) = find(channel) else { return channel };
    if let super::Turn::Gives(_) = super::replayed(&found, "listen", false) {
        return channel;
    }
    let mut queue = found.queue();
    super::met(&found, "listen", DONE);
    let kept = u64::try_from(queue.messages.len()).unwrap_or(0);
    let Some(every) = &mut queue.every else { return channel };
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let listener = Listener { next: every.first + kept, drop_oldest: drop_oldest != 0 };
    every.by_number.insert(number, listener);
    drop(queue);
    listening_to(|listening| listening.insert(number, channel));
    LISTENED.fetch_add(1, Ordering::Relaxed);
    number
}

/// `fennec_channel_unlisten(listener)`: the listener's done, as its loop or what holds it ends, so
/// its channel forgets it. A listener is only where it's up to in the channel's one queue, so it
/// holds no message: this takes out its two entries, in its channel's listeners and in
/// `LISTENING`. Each listen made both, and only freeing the channel took them out, so a server's
/// channel that every connection listened to held two more for each connection it had ever
/// served (#2920). A number that isn't a listener's now, as a work-queue channel's, one already
/// let go of, or one whose channel is freed, changes nothing.
pub extern "C" fn channel_unlisten(listener: i64) {
    let Some(channel) = listening_to(|listening| listening.remove(&listener)) else { return };
    UNLISTENED.fetch_add(1, Ordering::Relaxed);
    let Some(found) = find(channel) else { return };
    let mut queue = found.queue();
    if let Some(every) = &mut queue.every {
        every.by_number.remove(&listener);
    }
}

/// `fennec_listener_flag(kept, listener)`: the `shared` value `kept`, an `Inbox`'s, lets go of
/// `listener` when it goes: its last handle, on whatever thread, with threads, and its block's free
/// with plain locks, where a `shared` value is an ordinary block. An inbox is copied by value, into
/// other tasks too, so only its last copy going says it's done; each copy holds the one `shared`
/// value (#2920). A listener let go of already, or a work-queue channel's own number, is let go of
/// as `channel_unlisten` lets go of any: by doing nothing.
pub extern "C" fn listener_flag(kept: i64, listener: i64) {
    let Ok(address) = u64::try_from(kept) else { return };
    heap::keep_listeners(|listener| channel_unlisten(listener));
    if guarded::unlisten_when_gone(address, listener) {
        return;
    }
    with(|state| {
        if state.heap.block(address).is_some() {
            state.heap.listening.insert(address, listener);
        }
    });
}

/// The listeners a channel has, and those `LISTENING` names for it, for a test.
#[cfg(test)]
pub(super) fn listeners_of(channel: i64) -> (usize, usize) {
    let kept = find(channel)
        .map_or(0, |found| found.queue().every.as_ref().map_or(0, |every| every.by_number.len()));
    let named = listening_to(|listening| listening.values().filter(|of| **of == channel).count());
    (kept, named)
}

/// The channel a listener listens to, and the listener's number, if `number` is a listener's.
///
/// A listener's number is given out once it's in `LISTENING`, and reaches a receive through the
/// program, which got it after: so a receive given one finds `ANY_LISTENING` set. Asked in line,
/// so a receive with no listener anywhere, most of them, makes no call to find that out.
#[inline]
pub(super) fn listening(number: i64) -> Option<(Found, i64)> {
    if !ANY_LISTENING.load(Ordering::Acquire) {
        return None;
    }
    listener(number)
}

/// [`listening`], once some channel to `.Every` has a listener.
#[inline(never)]
fn listener(number: i64) -> Option<(Found, i64)> {
    let channel = listening_to(|listening| listening.get(&number).copied())?;
    Some((find(channel)?, number))
}

/// Its channel is freed: so are its listeners.
pub(super) fn forget(channel: i64) {
    listening_to(|listening| listening.retain(|_, of| *of != channel));
}

/// Adds a message for every listener, letting the oldest go if there's no room: that one's given
/// back, to be let go of without the queue held.
pub(super) fn push(
    queue: &mut MutexGuard<'_, Queue>,
    message: Option<Message>,
    size: usize,
) -> Option<Message> {
    let message = message.map(|message| match message {
        Message::Block(address, table) => Message::Shared(address, Arc::new(*table)),
        Message::Words(words) => Message::SharedWords(Arc::new(words)),
        message => message,
    });
    if let Some(message) = message {
        queue.messages.push(message);
    }
    if queue.messages.len() <= size {
        return None;
    }
    let oldest = queue.messages.pop();
    if let Some(every) = &mut queue.every {
        every.first += 1;
    }
    oldest
}

/// The next message for `listener`, its own to take, or what a receive gives back instead, as
/// `channels::next` says.
///
/// **Every way it ends is met,** which a recording logs and a replay ends the turn at. A listener
/// that fell behind wasn't, so a recording had no receive where its task crashed, and every replay
/// stopped there, asking for one (the nightly's random programs, since 2026-11-21). It's met as
/// what native code gets back, done: a replay's turn then goes through, and comes to the same fall
/// behind, as the listens and sends before it are in the recording's order.
pub(super) fn next(channel: &Arc<Channel>, listener: i64, timeout_ns: i64) -> Result<Message, i64> {
    let timeout_ns = match super::replayed(channel, "receive", timeout_ns < 0) {
        super::Turn::Live => timeout_ns,
        super::Turn::Goes => -1,
        super::Turn::Gives(code) => return Err(code),
    };
    let deadline = deadline(timeout_ns);
    loop {
        let mut queue = channel.queue();
        let kept = u64::try_from(queue.messages.len()).unwrap_or(0);
        let Some(every) = &mut queue.every else {
            super::met(channel, "receive", CLOSED);
            return Err(CLOSED);
        };
        let first = every.first;
        let Some(this) = every.by_number.get_mut(&listener) else {
            super::met(channel, "receive", CLOSED);
            return Err(CLOSED);
        };
        if this.next < first {
            let missed = first - this.next;
            if !this.drop_oldest {
                super::met(channel, "receive", DONE);
                drop(queue);
                super::super::fail_with(Diagnostic::new(
                    format!(
                        "this listener fell behind a channel to `.Every`, missing {missed} message{}: listen \
                         with `when_behind=.DropOldest` to skip what it misses",
                        if missed == 1 { "" } else { "s" }
                    ),
                    Span::default(),
                ));
                return Err(DONE);
            }
            this.next = first;
        }
        if this.next < first + kept {
            let at = usize::try_from(this.next - first).unwrap_or(usize::MAX);
            this.next += 1;
            let message = match queue.messages.get(at) {
                Some(Message::Word(word)) => Message::Word(*word),
                Some(Message::Shared(address, table)) => Message::Shared(*address, Arc::clone(table)),
                Some(Message::SharedWords(words)) => Message::SharedWords(Arc::clone(words)),
                Some(Message::Block(..) | Message::Words(_)) | None => {
                    super::met(channel, "receive", CLOSED);
                    return Err(CLOSED);
                }
            };
            super::met(channel, "receive", DONE);
            drop(queue);
            return Ok(message);
        }
        if queue.closed {
            super::met(channel, "receive", CLOSED);
            return Err(CLOSED);
        }
        match wait(channel, queue, deadline, Side::Receiving, Some(listener)) {
            Waited::Again => {}
            Waited::TimedOut => {
                super::met(channel, "receive", TIMED_OUT);
                return Err(TIMED_OUT);
            }
            Waited::Stopped => return Err(super::stopped(channel, "receive")),
        }
    }
}

/// Whether `listener` has seen every message `queue`, its channel's, keeps, so its receive would
/// wait: a listener that's behind would go on, failing or skipping what it missed, and one that's
/// gone would end.
pub(super) fn caught_up(queue: &Queue, listener: i64) -> bool {
    let kept = u64::try_from(queue.messages.len()).unwrap_or(u64::MAX);
    queue
        .every
        .as_ref()
        .and_then(|every| Some((every.first, every.by_number.get(&listener)?.next)))
        .is_some_and(|(first, next)| next >= first && next >= first.saturating_add(kept))
}

/// A listener's own copy of a message kept for every listener, as this thread's.
pub(super) fn copied_out(address: u64, table: &Arc<Table>) -> u64 {
    let copied = attempt(|state: &mut State| {
        state.heap.reading.push(Arc::clone(table));
        let copy = guarded::copied_for_task(state, address);
        state.heap.reading.pop();
        copy.map(Some)
    });
    let Some((copy, made)) = copied else { return 0 };
    with(|state| state.heap.adopt_made(made.into_blocks()));
    copy
}
