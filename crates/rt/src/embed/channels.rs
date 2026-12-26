//! Channels: bounded queues of messages between tasks, `with Channel[T](size=n) as c:` and the
//! inbox `with launch` makes. Senders and receivers are plain values holding a channel's number,
//! so there can be many of each.
//!
//! - **Bounded:** `send` waits while a channel's full, and `receive` while it's empty. Each takes a
//!   timeout. A wait parks in a task, so its thread runs others meanwhile, and blocks a thread that
//!   isn't one. A stop cuts a parked wait short, as it does any other.
//! - **Closing:** after `close`, a send fails at once, and receivers take what's left before they're
//!   told it's closed. That's how a task drains its inbox.
//! - **Messages:** a message crosses threads as what's given to a launched task does. It's copied
//!   at `send` into a table of its own, which whoever receives it takes as its own. A message of only
//!   numbers is a word and isn't copied.
//! - **Lifetime:** a channel can't leave its `with`, so everything holding it has ended by the time
//!   the block ends and frees it. A number that's been freed acts as a closed channel's.
//! - **To every listener:** a channel made `to=.Every` gives each listener every message, instead of
//!   one receiver each (see `every`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use fennec_syntax::{Diagnostic, Span};

use super::deadlock::{self, Kind, Note};
use super::table::Table;
use super::{State, attempt, guarded, heap, with};

/// What `send` and `receive` give back.
const DONE: i64 = 0;
const CLOSED: i64 = 1;
const TIMED_OUT: i64 = 2;
/// What a send or receive a stop cut short came to, in a recording, which native code never sees:
/// its task fails as stopped, and gets 0.
const STOPPED: i64 = 3;

/// One message waiting in a channel.
enum Message {
    /// A value of only numbers.
    Word(u64),
    /// A block's copy, at this address in this table.
    Block(u64, Box<Table>),
    /// A block's copy, at this address in this table, kept for every listener of a channel to
    /// `.Every`: each takes a copy of its own.
    Shared(u64, Arc<Table>),
    /// A flat message's words, with copies of the blocks they name (see `words`).
    Words(words::Flat),
    /// The same, kept for every listener of a channel to `.Every`: each takes copies of its own.
    SharedWords(Arc<words::Flat>),
}

struct Channel {
    /// Its number in `CHANNELS`, which a deadlock check's note of a wait on it finds it by.
    number: i64,
    size: usize,
    /// Its name, in a recording or a replay, where what's done to it is logged and replayed in turn.
    replay: Option<Arc<str>>,
    queue: Apart<Mutex<Queue>>,
    ahead: Apart<Ahead>,
    /// For waits that block their thread: `Queue::asleep` says how many are in one.
    changed: Condvar,
    /// Whether it's been freed, and is gone from `CHANNELS`: a thread that found it before, and kept
    /// it to find again, takes it for gone as `CHANNELS` would.
    freed: AtomicBool,
    /// For tests: how many times it's told the threads asleep on it to look again.
    #[cfg(test)]
    told: AtomicI64,
    /// Whether it gives every listener every message, as one made `to=.Every` does, rather than
    /// each message to one receiver. Set as it's made, so it's read without the queue.
    to_every: bool,
    /// How many times the notes parked tasks left have been taken, to wake them: those waiting
    /// for room, then those waiting for a message. Changed with the queue held. A wait that's
    /// just woken reads it without the queue, and knows from it whether its note has gone.
    #[cfg(any(test, feature = "threads"))]
    taken: [std::sync::atomic::AtomicU64; 2],
}

/// Something in cache lines of its own, so a thread that changes it doesn't take what's beside it
/// from another's cache: 128 bytes, as an ARM Mac's lines are, and as Intel's come in pairs.
#[derive(Default)]
#[repr(align(128))]
struct Apart<T>(T);

/// The messages receivers have taken off the queue ahead of time, all there were when this ran out,
/// and take one by one from here.
///
/// A sender and a receiver on two processor cores took turns with the queue's lock for every
/// message, and the wait for its cache line to cross each time was a third of `chat_server`'s time.
/// They're still the channel's: any receiver takes the oldest, they count toward what it holds, and
/// a receiver that ends leaves them here. A recording or a replay takes each from the queue instead,
/// as its log has the sends and receives in the order they held it, and so does a channel to
/// `.Every`, whose messages stay in its queue.
#[derive(Default)]
struct Ahead {
    /// Locked before the queue by whoever locks both.
    messages: Mutex<Ring>,
    /// How many there are, for a sender to read without the lock. It only goes up with the queue
    /// held.
    count: AtomicUsize,
    /// Whether a sender found the channel full, and may wait for room: whoever takes a message
    /// then looks at the queue for it. A sender sets it, with the queue held, before it last reads
    /// `count`, and a receiver changes `count` before it reads this, so one of them sees the other.
    wanted: AtomicBool,
}

#[derive(Default)]
struct Queue {
    messages: Ring,
    /// `Ahead::count` as last seen: there are no more than that. Room is counted by it until that
    /// says there's none, so a send reads the count, which each receive changes, now and then.
    ahead: usize,
    closed: bool,
    /// Parked tasks waiting for room, and for a message, to wake when there may be one.
    senders: Vec<Waiter>,
    receivers: Vec<Waiter>,
    /// The worker sent the wake of a parked receiver that can wait a moment (see `added`), until a
    /// message is taken.
    #[cfg(any(test, feature = "threads"))]
    soon: Option<(&'static super::parallel::Pool, usize)>,
    /// How many messages have been taken since a receiver last parked.
    #[cfg(any(test, feature = "threads"))]
    taken_since: usize,
    /// Whether messages come in runs: the receiver that parked last had taken several since it, or
    /// another, parked before. Then its wake can wait a moment for more of them.
    #[cfg(any(test, feature = "threads"))]
    in_runs: bool,
    /// How many threads are asleep on `changed`, waiting for room and for a message: a thread that
    /// isn't a task can't park. Counted under this lock, by the wait itself as it starts and ends,
    /// so whoever changes the queue knows whether there's anyone to tell, and tells nobody when
    /// there isn't: on Linux telling is a system call, made or not.
    asleep: Asleep,
    /// For a channel to `.Every`: where each listener's up to.
    every: Option<every::Listeners>,
}

/// The threads asleep on a channel, by what each waits for.
#[derive(Default)]
struct Asleep {
    for_room: Sleepers,
    for_a_message: Sleepers,
}

impl Asleep {
    fn on(&mut self, side: Side) -> &mut Sleepers {
        match side {
            Side::Sending => &mut self.for_room,
            Side::Receiving => &mut self.for_a_message,
        }
    }
}

/// The threads asleep on one side of a channel that nobody has told to look again yet.
///
/// Each is told once. One that's been told is awake only once the system has got to it, and it was
/// counted as asleep until then: every message that crossed meanwhile told it again, a system call
/// each, 12,000 times for 2,000 sleeps in `chat_server`.
#[derive(Default)]
struct Sleepers {
    untold: usize,
    /// How many times they've been told, for one that wakes to know whether it was.
    times: u64,
}

impl Sleepers {
    /// Counts a thread about to sleep, giving what `told_since` and `woke` ask for.
    fn sleeps(&mut self) -> u64 {
        self.untold += 1;
        self.times
    }

    /// Whether there's anyone to tell. If there is, they're counted as told, and whoever asks
    /// tells them all.
    fn tells(&mut self) -> bool {
        let anyone = self.untold > 0;
        self.untold = 0;
        self.times += u64::from(anyone);
        anyone
    }

    /// Whether a thread that went to sleep at `slept` has been told since. It isn't counted then,
    /// so it can't sleep on.
    fn told_since(&self, slept: u64) -> bool {
        self.times != slept
    }

    /// The thread that went to sleep at `slept` is awake, or didn't sleep after all: told, or woken
    /// another way, by its time running out or a change under the tasks it launched.
    fn woke(&mut self, slept: u64) {
        if !self.told_since(slept) {
            debug_assert!(self.untold > 0, "a thread woke on a channel that didn't count it asleep");
            self.untold -= 1;
        }
    }
}

impl Channel {
    /// Tells the threads asleep on it to look again, when `anyone` are: what a change to its queue
    /// does once the queue's let go of, with what `asleep` said while it was held.
    fn tell(&self, anyone: bool) {
        if !anyone {
            return;
        }
        #[cfg(test)]
        self.told.fetch_add(1, Ordering::Relaxed);
        self.changed.notify_all();
    }
}

/// A parked task to wake: the pool's worker it's on, and the token it's parked on.
#[cfg(any(test, feature = "threads"))]
struct Waiter {
    pool: &'static super::parallel::Pool,
    at: usize,
    token: mio::Token,
}

/// Without threads, nothing parks.
#[cfg(not(any(test, feature = "threads")))]
struct Waiter;

/// Channels by number. A channel's number is never given out again, so a number names one channel
/// for the whole run.
type ByNumber<T> = HashMap<i64, T, std::hash::BuildHasherDefault<heap::AddressHasher>>;

/// How many times a thread tries a channel's queue that's held before it waits for it. On a
/// program whose tasks pass most of what they do through channels, `chat_server`, this took 6.5% off
/// its instructions at the default threads, nearly all the system's: a held queue's wait was a
/// call into the system to sleep, and its let-go another to wake the sleeper. More tries took no
/// more off.
const QUEUE_TRIES: u32 = 16;

static CHANNELS: Mutex<Option<ByNumber<Arc<Channel>>>> = Mutex::new(None);
static NEXT: AtomicI64 = AtomicI64::new(1);

/// How many channels a thread keeps to find again: one place each, by its number's last bits.
const FOUND_KEPT: usize = 64;

/// A channel this thread found. The thread's own count of it, in the `Rc`, is what goes up and down
/// at every look, where the count every thread shares did: in the way of the threads at the
/// channel's other end each time, for a quarter of what a message cost.
type Found = std::rc::Rc<Arc<Channel>>;

/// A channel kept to find again, by its whole number, which is checked at every look: two numbers
/// with the same last bits share a place, and each finds only its own.
type Kept = Option<(i64, Found)>;

/// How many messages are enough to wake a receiver at once, or half of what the channel holds if
/// that's fewer.
#[cfg(any(test, feature = "threads"))]
const ENOUGH: usize = 32;

/// How many messages a receiver takes between two parks for them to count as coming in runs.
#[cfg(any(test, feature = "threads"))]
const RUN: usize = 3;

thread_local! {
    /// The channels this thread found lately, kept to find again without taking `CHANNELS`' lock,
    /// which every thread's sends and receives took each time, and waited on each other for.
    ///
    /// One place for each, picked by the number's last bits, where a map kept them and was hashed
    /// at every look: two looks a message, about 80 instructions each, in `chat_server`. One freed
    /// elsewhere is found gone, and what's kept of it until its place is taken is its few words:
    /// freeing it lets its queue's room go.
    static FOUND: std::cell::RefCell<[Kept; FOUND_KEPT]> = const { std::cell::RefCell::new([const { None }; FOUND_KEPT]) };
}

/// The place in `FOUND` for the channel numbered `channel`.
fn kept_at(channel: i64) -> usize {
    usize::try_from(channel.cast_unsigned() % FOUND_KEPT as u64).unwrap_or(0)
}

fn channels<T>(use_them: impl FnOnce(&mut ByNumber<Arc<Channel>>) -> T) -> T {
    use_them(CHANNELS.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(ByNumber::default))
}

/// The channel numbered `channel`, unless it's freed or was never made. Every send and receive
/// looks its channel up here: one this thread found before is in its place in `FOUND`, and the
/// rest is out of line.
#[inline]
fn find(channel: i64) -> Option<Found> {
    let kept = FOUND.with_borrow(|found| match found.get(kept_at(channel)) {
        Some(Some((number, kept))) if *number == channel => Some(Found::clone(kept)),
        _ => None,
    });
    match kept {
        Some(kept) => (!kept.freed.load(Ordering::Acquire)).then_some(kept),
        None => found_again(channel),
    }
}

/// [`find`], for a channel this thread hasn't kept, or whose place another took: looked up in
/// `CHANNELS` and kept in its place.
#[inline(never)]
fn found_again(channel: i64) -> Option<Found> {
    let found = Found::new(channels(|channels| channels.get(&channel).cloned())?);
    FOUND.with_borrow_mut(|kept| {
        if let Some(place) = kept.get_mut(kept_at(channel)) {
            *place = Some((channel, Found::clone(&found)));
        }
    });
    Some(found)
}

/// Whether this thread keeps the channel numbered `channel` to find again, for tests.
#[cfg(test)]
fn kept_to_find(channel: i64) -> bool {
    FOUND.with_borrow(
        |found| matches!(found.get(kept_at(channel)), Some(Some((number, _))) if *number == channel),
    )
}

/// What's in one of a channel's locks, held. It's let go of almost at once, after a push or a pop:
/// a thread that finds it held tries again a few times before it waits, as a wait goes through the
/// system both to sleep and to be woken.
fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    for _ in 0..QUEUE_TRIES {
        match lock.try_lock() {
            Ok(held) => return held,
            Err(TryLockError::Poisoned(held)) => return held.into_inner(),
            Err(TryLockError::WouldBlock) => std::hint::spin_loop(),
        }
    }
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Channel {
    /// Its queue, held.
    fn queue(&self) -> MutexGuard<'_, Queue> {
        held(&self.queue.0)
    }

    /// Its queue, held, when a message can go in now: it's open, has room, and isn't one to
    /// `.Every`, whose sends don't wait for room.
    fn room(&self) -> Option<MutexGuard<'_, Queue>> {
        let mut queue = self.queue();
        (!queue.closed && queue.every.is_none() && self.has_room(&mut queue)).then_some(queue)
    }

    /// Whether `queue`, its own, has room for a message more.
    #[inline]
    fn has_room(&self, queue: &mut Queue) -> bool {
        if queue.messages.len() + queue.ahead < self.size {
            return true;
        }
        queue.ahead = self.ahead.0.count.load(Ordering::SeqCst);
        !self.is_full(queue)
    }

    /// Whether it holds as many messages as it can, with `queue`, its own, held. If it does, the
    /// next message taken looks for whoever waits for room.
    fn is_full(&self, queue: &Queue) -> bool {
        let full = || queue.messages.len() + self.ahead.0.count.load(Ordering::SeqCst) >= self.size;
        full() && {
            self.ahead.0.wanted.store(true, Ordering::SeqCst);
            full()
        }
    }

    /// Takes the oldest message with `take`, which gives back `None` when there's none. Then the
    /// queue's given back, held, for the receiver to wait on.
    #[inline]
    fn take<T>(&self, take: impl Fn(&mut Ring) -> Option<T>) -> Result<T, MutexGuard<'_, Queue>> {
        if self.replay.is_some() {
            let mut queue = self.queue();
            let Some(message) = take(&mut queue.messages) else { return Err(queue) };
            self.taken_from(queue, 1);
            return Ok(message);
        }
        let Ahead { messages, count, wanted } = &self.ahead.0;
        let mut ahead = held(messages);
        if let Some(message) = take(&mut ahead) {
            count.store(ahead.len(), Ordering::SeqCst);
            drop(ahead);
            if wanted.load(Ordering::SeqCst) {
                self.taken_from(self.queue(), 0);
            }
            return Ok(message);
        }
        let mut queue = self.queue();
        let all = queue.messages.len();
        std::mem::swap(&mut *ahead, &mut queue.messages);
        let Some(message) = take(&mut ahead) else { return Err(queue) };
        queue.ahead = ahead.len();
        count.store(queue.ahead, Ordering::SeqCst);
        drop(ahead);
        self.taken_from(queue, all);
        Ok(message)
    }

    /// A message was just added to `queue`, its own: a send went through, and whoever waits for one
    /// is woken, with the queue let go of.
    #[inline]
    fn added(&self, mut queue: MutexGuard<'_, Queue>) {
        met(self, "send", DONE);
        let waiting = self.take_notes(&mut queue, Side::Receiving);
        let asleep = queue.asleep.for_a_message.tells();
        #[cfg(any(test, feature = "threads"))]
        {
            let enough = queue.messages.len() >= ENOUGH.min(self.size.div_ceil(2));
            match waiting {
                Notes::One(Waiter { pool, at, token }) if queue.in_runs && !enough => {
                    queue.soon = Some((pool, at));
                    drop(queue);
                    pool.run_on_soon(at, Box::new(move |io: &mut super::serve::Io| io.wake_token(token)));
                    self.tell(asleep);
                    return;
                }
                Notes::None if enough => {
                    if let Some((pool, at)) = queue.soon.take() {
                        drop(queue);
                        pool.hurry(at);
                        self.tell(asleep);
                        return;
                    }
                }
                _ => {}
            }
        }
        drop(queue);
        wake(waiting);
        self.tell(asleep);
    }

    /// A message was just taken, and `taken` of them from `queue`, its own: whoever waits for room
    /// is woken, with the queue let go of.
    #[inline]
    fn taken_from(&self, mut queue: MutexGuard<'_, Queue>, taken: usize) {
        #[cfg(any(test, feature = "threads"))]
        {
            queue.taken_since += taken;
            queue.soon = None;
        }
        #[cfg(not(any(test, feature = "threads")))]
        let _ = taken;
        // Everyone waiting for room is told below, and says so again if there's still none.
        if self.ahead.0.wanted.load(Ordering::Relaxed) {
            self.ahead.0.wanted.store(false, Ordering::Relaxed);
        }
        met(self, "receive", DONE);
        let waiting = self.take_notes(&mut queue, Side::Sending);
        let asleep = queue.asleep.for_room.tells();
        drop(queue);
        wake(waiting);
        self.tell(asleep);
    }

    /// Whether a wait on `side` would still find nothing to do, with `queue`, its own, held: it's
    /// open, and empty for a receiver or full for a sender. A listener's, on a channel to `.Every`,
    /// is caught up: what it has yet to see is its own, not the queue's.
    fn still_waits(&self, queue: &Queue, side: Side, listener: Option<i64>) -> bool {
        let open = !queue.closed && !self.freed.load(Ordering::Acquire);
        open && match (side, listener) {
            (Side::Receiving, Some(listener)) => every::caught_up(queue, listener),
            (Side::Receiving, None) => {
                queue.messages.is_empty() && self.ahead.0.count.load(Ordering::SeqCst) == 0
            }
            (Side::Sending, _) => self.is_full(queue),
        }
    }

    /// The note a wait on `side` with no time limit leaves for the deadlock check: on the channel,
    /// or for a listener's on a channel to `.Every`, on the listener, whose number the check finds
    /// it by, as what it has yet to see is its own and not the queue's.
    fn stuck_note(&self, side: Side, listener: Option<i64>) -> Option<Note> {
        let (on, kind) = self.stuck_on(side, listener)?;
        Some(Note::on_channel(on, kind, self.replay.as_deref()))
    }

    /// What a stuck wait's note is on, and of what kind: the channel's number, or a listener's.
    fn stuck_on(&self, side: Side, listener: Option<i64>) -> Option<(i64, Kind)> {
        let kind = match side {
            Side::Receiving => Kind::Receive,
            Side::Sending => Kind::Send,
        };
        let on = match (self.to_every, listener) {
            (false, _) => self.number,
            (true, Some(listener)) => listener,
            // A send to `.Every` never waits.
            (true, None) => return None,
        };
        Some((on, kind))
    }
}

/// For the deadlock check, whether a wait of `kind` on the channel numbered `channel` would still
/// find nothing to do: it's open, and empty for a receive or full for a send. For a listener's
/// number, it's the listener's receive: its channel to `.Every` is open and it's caught up. A
/// channel that's gone is as closed.
pub(in crate::embed) fn still_waits_on(channel: i64, kind: Kind) -> bool {
    let side = match kind {
        Kind::Receive => Side::Receiving,
        Kind::Send => Side::Sending,
        Kind::BlockEnd | Kind::Join | Kind::Turn => return false,
    };
    if let Some((channel, listener)) = every::listening(channel) {
        return matches!(side, Side::Receiving)
            && channel.still_waits(&channel.queue(), side, Some(listener));
    }
    find(channel).is_some_and(|channel| channel.still_waits(&channel.queue(), side, None))
}

/// Whether the number a stuck wait's note names is a listener's, on a channel to `.Every`, for the
/// deadlock report to say so.
pub(in crate::embed) fn is_listener(number: i64) -> bool {
    every::listening(number).is_some()
}

/// A channel's size, or the failure of one that couldn't hold a message.
fn size_of(size: i64) -> Option<usize> {
    let held = usize::try_from(size).ok().filter(|size| *size > 0);
    if held.is_none() {
        let message = format!("a channel has to hold at least 1 message, but its size is {size}");
        super::fail_with(Diagnostic::new(message, Span::default()));
    }
    held
}

/// `fennec_channel_new(size)`: an open channel holding at most `size` messages. A size below 1
/// fails.
pub extern "C" fn channel_new(size: i64) -> i64 {
    let Some(size) = size_of(size) else { return 0 };
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let channel = Channel {
        number,
        size,
        replay: crate::replay::place("c"),
        queue: Apart::default(),
        ahead: Apart::default(),
        changed: Condvar::new(),
        freed: AtomicBool::new(false),
        #[cfg(test)]
        told: AtomicI64::new(0),
        to_every: false,
        #[cfg(any(test, feature = "threads"))]
        taken: Default::default(),
    };
    channels(|channels| channels.insert(number, Arc::new(channel)));
    number
}

/// When a wait of `timeout_ns` gives up: never, for -1.
fn deadline(timeout_ns: i64) -> Option<Instant> {
    u64::try_from(timeout_ns).ok().map(|nanos| Instant::now() + Duration::from_nanos(nanos))
}

/// `fennec_channel_send(channel, value, is_block, timeout_ns)`: sends `value`, a block's address if
/// `is_block` is 1, which is copied, the sender keeping its own. Waits up to `timeout_ns` for room,
/// or as long as it takes for -1. Gives back 0 when it's sent, 1 when the channel's closed, and 2
/// when it timed out. A stop cuts the wait short, failing it.
pub extern "C" fn channel_send(channel: i64, value: i64, is_block: i64, timeout_ns: i64) -> i64 {
    // What this task printed comes before anything whoever takes this goes on to print.
    super::write_kept_output();
    let Some(channel) = find(channel) else { return CLOSED };
    // In a replay, it waits its turn, and a send that didn't go through doesn't wait again.
    let timeout_ns = match replayed(&channel, "send", timeout_ns < 0) {
        Turn::Live => timeout_ns,
        Turn::Goes => -1,
        Turn::Gives(code) => return code,
    };
    // A word's bits go across as they are: a negative number or float is as good as any.
    let address = u64::from_ne_bytes(value.to_ne_bytes());
    let message = if is_block != 0 && address != 0 {
        let copied = attempt(|state: &mut State| guarded::copied_for_task(state, address).map(Some));
        let Some((copy, table)) = copied else { return DONE };
        Message::Block(copy, table)
    } else {
        Message::Word(address)
    };
    send_on(&channel, message, timeout_ns)
}

/// Puts `message`, made for `channel` once the send's turn came, in its queue: waiting up to
/// `timeout_ns` for room, or as long as it takes for -1. What's given back is what
/// `fennec_channel_send` gives back, and a message that didn't go is let go of.
fn send_on(channel: &Arc<Channel>, message: Message, timeout_ns: i64) -> i64 {
    let deadline = deadline(timeout_ns);
    let mut message = Some(message);
    loop {
        let mut queue = channel.queue();
        if queue.closed {
            met(channel, "send", CLOSED);
            drop(queue);
            let_go(message);
            return CLOSED;
        }
        if queue.every.is_some() {
            // It never waits: the oldest message goes, if there's no room.
            met(channel, "send", DONE);
            let dropped = every::push(&mut queue, message.take(), channel.size);
            let waiting = channel.take_notes(&mut queue, Side::Receiving);
            let asleep = queue.asleep.for_a_message.tells();
            drop(queue);
            let_go(dropped);
            wake(waiting);
            channel.tell(asleep);
            return DONE;
        }
        if channel.has_room(&mut queue) {
            if let Some(message) = message.take() {
                queue.messages.push(message);
            }
            channel.added(queue);
            return DONE;
        }
        match wait(channel, queue, deadline, Side::Sending, None) {
            Waited::Again => {}
            Waited::TimedOut => {
                met(channel, "send", TIMED_OUT);
                let_go(message);
                return TIMED_OUT;
            }
            Waited::Stopped => {
                let_go(message);
                return stopped(channel, "send");
            }
        }
    }
}

/// `fennec_channel_receive(channel, timeout_ns, value)`: takes the next message into `value`, now
/// the receiver's own, holding one count, and gives back 0. Waits up to `timeout_ns` for one, or as
/// long as it takes for -1. Gives back 1 once the channel's closed and empty, and 2 when it timed
/// out. A stop cuts the wait short, failing it.
pub extern "C" fn channel_receive(channel: i64, timeout_ns: i64, value: &mut i64) -> i64 {
    *value = 0;
    match next(channel, timeout_ns) {
        Ok(message) => {
            *value = i64::from_ne_bytes(taken(message).to_ne_bytes());
            DONE
        }
        Err(code) => code,
    }
}

/// The next message for `channel`, a channel's number or a listener's, taken off its queue once the
/// receive's turn came: waiting up to `timeout_ns` for one, or as long as it takes for -1. With
/// none, what a receive gives back instead: `DONE` when the running task is failing, as for a stop.
fn next(channel: i64, timeout_ns: i64) -> Result<Message, i64> {
    if let Some((channel, listener)) = every::listening(channel) {
        return every::next(&channel, listener, timeout_ns);
    }
    next_by(channel, timeout_ns, Ring::pop)
}

/// [`next`], for a channel's own number, with how to take the oldest message out of a ring of them:
/// `take` runs with the ring held, and gives back `None` when it's empty.
#[inline]
fn next_by<T>(channel: i64, timeout_ns: i64, take: impl Fn(&mut Ring) -> Option<T>) -> Result<T, i64> {
    let Some(channel) = find(channel) else { return Err(CLOSED) };
    // A channel to every listener has no one message to hand out: each listener has a place of its
    // own in what's kept. Taking one here used to pull the oldest out from under them, and a
    // listener that was caught up then never saw the message sent next, with nothing said.
    // `std.concurrent` stops a program that asks, saying where; this is for whatever gets past it.
    if channel.to_every {
        super::fail_with(Diagnostic::new(
            "this channel is to every listener, so it has no one next message to take: loop over it \
             with `for message in channel`, or take an `inbox()` and receive from that",
            Span::default(),
        ));
        return Err(DONE);
    }
    let timeout_ns = match replayed(&channel, "receive", timeout_ns < 0) {
        Turn::Live => timeout_ns,
        Turn::Goes => -1,
        Turn::Gives(code) => return Err(code),
    };
    let deadline = deadline(timeout_ns);
    loop {
        let queue = match channel.take(&take) {
            Ok(message) => return Ok(message),
            Err(queue) => queue,
        };
        if queue.closed {
            met(&channel, "receive", CLOSED);
            return Err(CLOSED);
        }
        match wait(&channel, queue, deadline, Side::Receiving, None) {
            Waited::Again => {}
            Waited::TimedOut => {
                met(&channel, "receive", TIMED_OUT);
                return Err(TIMED_OUT);
            }
            Waited::Stopped => return Err(stopped(&channel, "receive")),
        }
    }
}

/// What a replay says to do at a channel.
enum Turn {
    /// This isn't a replay: it runs as it would.
    Live,
    /// It's this task's turn, and what it does goes through, without waiting.
    Goes,
    /// It's this task's turn, and it came to this without going through: closed, or timed out.
    Gives(i64),
}

/// Waits, in a replay, for the running task's turn to do `what` at `channel`, a wait with no time
/// limit when `for_good`. A replay that's diverged fails, as having found the channel closed.
///
/// A channel's named only in a recording or a replay: anywhere else nothing's waited for, which
/// is asked in line, as every send and receive asks it.
#[inline]
fn replayed(channel: &Channel, what: &str, for_good: bool) -> Turn {
    match channel.replay.as_deref() {
        None => Turn::Live,
        Some(place) => replayed_at(channel, place, what, for_good),
    }
}

/// [`replayed`], for a channel named in a recording or a replay, at `place`.
#[inline(never)]
fn replayed_at(channel: &Channel, place: &str, what: &str, for_good: bool) -> Turn {
    // A send or a receive with no time limit is a stuck wait where nothing can end it, which a
    // replay of a run that deadlocked goes on into past its recording's end, as the run was when
    // the check fired: a listener's on a channel to `.Every` too, the one receive there is. One with
    // a limit is no stuck wait, so it never goes past: it fails at once, where it waited its limit
    // out first. A send to `.Every` never waits.
    let stuck_kind = what == "receive" || (what == "send" && !channel.to_every);
    let turn = if for_good && stuck_kind {
        crate::replay::turn_to_wait(Some(place), what)
    } else {
        crate::replay::turn(Some(place), what)
    };
    match turn {
        Ok(None | Some(crate::replay::PAST_THE_END)) => Turn::Live,
        Ok(Some(DONE)) => Turn::Goes,
        Ok(Some(STOPPED)) => {
            met(channel, what, STOPPED);
            crate::replay::stopped_as_recorded();
            Turn::Gives(DONE)
        }
        Ok(Some(code)) => {
            // It changes nothing, so this is where its turn ends.
            met(channel, what, code);
            Turn::Gives(code)
        }
        Err(why) => {
            super::fail_with(Diagnostic::new(why, Span::default()));
            Turn::Gives(CLOSED)
        }
    }
}

/// A stop cut short the running task's wait to do `what` at `channel`, and it's failing: recorded,
/// so a replay, which doesn't wait, stops it at the same wait, with why when a failure of a task its
/// code launched stopped it.
fn stopped(channel: &Channel, what: &str) -> i64 {
    met(channel, what, STOPPED);
    if channel.replay.is_some() {
        crate::replay::if_cut_by_a_failure();
    }
    DONE
}

/// Says the running task did `what` at `channel`, coming to `outcome`: logged in a recording, and
/// in a replay, the end of its turn.
fn met(channel: &Channel, what: &str, outcome: i64) {
    if let Some(place) = channel.replay.as_deref() {
        crate::replay::met(Some(place), what, outcome);
    }
}

/// `fennec_channel_close(channel)`: no more can be sent. Receivers take what's left, then are told
/// it's closed. Everything waiting on it wakes.
pub extern "C" fn channel_close(channel: i64) {
    let Some(channel) = find(channel) else { return };
    if let Turn::Gives(_) = replayed(&channel, "close", false) {
        return;
    }
    let mut queue = channel.queue();
    met(&channel, "close", DONE);
    queue.closed = true;
    let senders = channel.take_notes(&mut queue, Side::Sending);
    let receivers = channel.take_notes(&mut queue, Side::Receiving);
    drop(queue);
    wake(senders);
    wake(receivers);
    channel.changed.notify_all();
}

/// `fennec_channel_free(channel)`: its `with` ends, so nothing holds it any more. What's still in it
/// is let go of, and anything still waiting on it wakes and finds it closed, as at `close`.
///
/// Nothing the checker lets through waits on a channel past its `with`, but a task a cancelled
/// round left behind can be parked on one its round then frees. It used to wait on until its stop
/// woke it; and a waiter nobody wakes would be a stuck wait for good to the deadlock check.
pub extern "C" fn channel_free(channel: i64) {
    every::forget(channel);
    let Some(channel) = channels(|channels| channels.remove(&channel)) else { return };
    channel.freed.store(true, Ordering::Release);
    let mut ahead = held(&channel.ahead.0.messages);
    let mut queue = channel.queue();
    queue.closed = true;
    // Its room goes with what's in it, as a thread that found it may keep the channel a while.
    let left = [std::mem::take(&mut *ahead), std::mem::take(&mut queue.messages)];
    channel.ahead.0.count.store(0, Ordering::SeqCst);
    drop(ahead);
    if let Some(every) = &mut queue.every {
        every.forget_all();
    }
    let senders = channel.take_notes(&mut queue, Side::Sending);
    let receivers = channel.take_notes(&mut queue, Side::Receiving);
    drop(queue);
    wake(senders);
    wake(receivers);
    channel.changed.notify_all();
    for message in left.into_iter().flat_map(Ring::into_messages) {
        let_go(Some(message));
    }
}

/// A message, taken as this thread's own: its block's address, or its word.
fn taken(message: Message) -> u64 {
    match message {
        Message::Word(word) => word,
        Message::Block(address, table) => {
            with(|state| state.heap.adopt_made(table.into_blocks()));
            address
        }
        Message::Shared(address, table) => every::copied_out(address, &table),
        // Native code asks for words for a kind it sends as words, and for a word otherwise.
        Message::Words(_) | Message::SharedWords(_) => {
            heap::runtime_bug("a message sent as words was received as one word")
        }
    }
}

/// Lets go of a message that was never received.
fn let_go(message: Option<Message>) {
    // A message of words owns its copies outside any heap, so dropping it frees them.
    if let Some(Message::Words(_) | Message::SharedWords(_)) = &message {
        return;
    }
    let message = match message {
        // Kept for others too, it's only let go of by the last to hold it.
        Some(Message::Shared(address, table)) => match Arc::try_unwrap(table) {
            Ok(table) => Some(Message::Block(address, Box::new(table))),
            Err(_) => None,
        },
        message => message,
    };
    if let Some(Message::Block(..)) = &message {
        let address = message.map_or(0, taken);
        attempt(|state: &mut State| {
            heap::release(state, address);
            Ok(())
        });
    }
}

#[derive(Clone, Copy)]
enum Side {
    Sending,
    Receiving,
}

impl Channel {
    /// Takes every note on a `side` out of `queue`, which is this channel's, for the tasks that
    /// left them to be woken, and counts that it did when there were any.
    ///
    /// One note, the usual case, is taken out of its list and the list kept, room and all, for the
    /// next wait to leave its note in: taking the whole list, as for several, let it go and had the
    /// next wait make it again, which cost a send or a receive about as much as the channel's lock.
    fn take_notes(&self, queue: &mut Queue, side: Side) -> Notes {
        let notes = match side {
            Side::Sending => &mut queue.senders,
            Side::Receiving => &mut queue.receivers,
        };
        let taken = match notes.len() {
            0 => return Notes::None,
            1 => notes.pop().map_or(Notes::None, Notes::One),
            _ => Notes::Several(std::mem::take(notes)),
        };
        #[cfg(any(test, feature = "threads"))]
        {
            // Only whoever holds the queue changes it, so it's read and written, not added to.
            let count = self.taken_on(side);
            count.store(count.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
        }
        #[cfg(not(any(test, feature = "threads")))]
        let _: (&Channel, Side) = (self, side);
        taken
    }
}

#[cfg(any(test, feature = "threads"))]
impl Channel {
    fn taken_on(&self, side: Side) -> &std::sync::atomic::AtomicU64 {
        let [for_room, for_a_message] = &self.taken;
        match side {
            Side::Sending => for_room,
            Side::Receiving => for_a_message,
        }
    }

    /// How many times the notes on a `side` have been taken.
    fn taken(&self, side: Side) -> u64 {
        self.taken_on(side).load(Ordering::Relaxed)
    }

    /// Takes back the note a parked wait left on its `side` when the notes there had been taken
    /// `left_at` times, if it's still there. The wait is known by its pool, its worker and its
    /// token there: a token is one worker's.
    ///
    /// Whoever wakes a wait through its note takes every note on that side and counts it. So a
    /// count that's moved on says the note has gone, with no look for it and the queue not held,
    /// which is how a wait nearly always ends. A wait woken another way, by its time running
    /// out, a stop, or a crash of a task it launched, finds the count where it left it, and
    /// takes its note out from among the others'. Left there, it was woken through for nothing
    /// by the next change, and they piled up from a wait that times out in a loop.
    fn take_back(
        &self,
        side: Side,
        (pool, at, token): (&'static super::parallel::Pool, usize, mio::Token),
        left_at: u64,
    ) {
        if self.taken(side) != left_at {
            return;
        }
        let mut queue = self.queue();
        // Looked at again with the queue held: a take may have come since the look without it.
        if self.taken(side) != left_at {
            return;
        }
        let notes = match side {
            Side::Sending => &mut queue.senders,
            Side::Receiving => &mut queue.receivers,
        };
        notes.retain(|note| !(std::ptr::eq(note.pool, pool) && note.at == at && note.token == token));
    }
}

enum Waited {
    /// Look again: something may have changed.
    Again,
    TimedOut,
    /// A stop cut it short: a launched task told to stop, or code a task it launched stopped by
    /// failing or crashing. It's failing.
    #[cfg_attr(not(any(test, feature = "threads")), expect(dead_code, reason = "only tasks are stopped"))]
    Stopped,
}

/// Waits for the channel to change, with `queue` held to see that it hasn't: parked, in a task that
/// can, and otherwise blocking.
#[cfg(not(any(test, feature = "threads")))]
fn wait<'a>(
    channel: &'a Arc<Channel>,
    queue: MutexGuard<'a, Queue>,
    deadline: Option<Instant>,
    side: Side,
    listener: Option<i64>,
) -> Waited {
    wait_once(channel, queue, deadline, (side, listener)).0
}

/// Waits for the channel to change, with `queue` held to see that it hasn't: parked, in a task that
/// can, and otherwise blocking. Woken by a failure of a task its code launched, with its channel as
/// it was, it looks again where it is: its code's stopped, unless it's a cleanup in its grace,
/// which waits on.
#[cfg(any(test, feature = "threads"))]
fn wait<'a>(
    channel: &'a Arc<Channel>,
    queue: MutexGuard<'a, Queue>,
    deadline: Option<Instant>,
    side: Side,
    listener: Option<i64>,
) -> Waited {
    let mut queue = queue;
    loop {
        let (waited, woken) = wait_once(channel, queue, deadline, (side, listener));
        if !matches!(waited, Waited::Again) || !woken {
            return waited;
        }
        queue = channel.queue();
        if !channel.still_waits(&queue, side, listener) {
            return Waited::Again;
        }
    }
}

/// One wait. Gives back how it ended, and whether a failure of a task its code launched woke it.
fn wait_once<'a>(
    channel: &'a Arc<Channel>,
    queue: MutexGuard<'a, Queue>,
    deadline: Option<Instant>,
    (side, listener): (Side, Option<i64>),
) -> (Waited, bool) {
    if deadline.is_some_and(|deadline| deadline <= Instant::now()) {
        return (Waited::TimedOut, false);
    }
    // Whoever this thread sent messages is hurried before it waits: what it waits for may be their
    // answer.
    #[cfg(any(test, feature = "threads"))]
    super::parallel::hurry_owed();
    let mut queue = queue;
    #[cfg(any(test, feature = "threads"))]
    let parks = super::serve::can_park()
        .then(super::parallel::here)
        .flatten()
        .map(|here| (here, super::serve::next_token()));
    #[cfg(any(test, feature = "threads"))]
    let said = match said_and_looked(channel, queue, parks) {
        Ok((held, said)) => {
            queue = held;
            said
        }
        Err(waited) => return waited,
    };
    #[cfg(any(test, feature = "threads"))]
    if let Some((here, token)) = parks {
        return wait_parked(channel, queue, deadline, (side, listener), (here, token), said);
    }
    // What this thread printed comes out first, as before anything else that waits. The queue stays
    // held, so no change is missed before the wait.
    super::write_kept_output();
    // Counted as asleep from here to when it wakes, with the queue held at both ends. The wait
    // lets go of the queue only as it goes to sleep, so whoever changes the queue next takes it
    // after that, sees there's someone to tell, and tells them. Whoever changed it before had let
    // go of it before this thread's last look, which saw the change.
    let slept = queue.asleep.on(side).sleeps();
    #[cfg(any(test, feature = "threads"))]
    let woken = || said.woken();
    #[cfg(not(any(test, feature = "threads")))]
    let woken = || false;
    let (mut queue, timed_out, stuck) = if let Some(deadline) = deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        let (queue, waited) =
            channel.changed.wait_timeout(queue, left).unwrap_or_else(PoisonError::into_inner);
        (queue, waited.timed_out(), false)
    } else {
        let Some((queue, stuck)) = wait_stuck(channel, queue, (side, slept), listener, &woken) else {
            return (Waited::Again, woken());
        };
        (queue, false, stuck)
    };
    // Awake again, however it was woken, with the queue held once more. It was counted above, so
    // unless it was told the count still has it: one that didn't would mean a thread left asleep
    // and uncounted, which a count held at nothing would hide.
    queue.asleep.on(side).woke(slept);
    drop(queue);
    if stuck {
        deadlock::thread_woke();
    }
    if timed_out { (Waited::TimedOut, woken()) } else { (Waited::Again, woken()) }
}

/// What `said_and_looked` gives back: the queue, held, and what the wait said; or how the wait
/// ended, and whether a failure of a task its code launched woke it.
#[cfg(any(test, feature = "threads"))]
type Looked<'a> = Result<(MutexGuard<'a, Queue>, super::threads::Waiting), (Waited, bool)>;

/// Says how to wake a wait on `channel`, whose queue is held, should a task its code launched fail
/// or crash: said before its last look at whether it's stopped, so nothing can come between that
/// look and the wait. Parked, it's woken by mail to its worker; blocking, by its channel's
/// condition, told with the queue held. Stopped, by its own stop or by such a failure, it's cut
/// short, failing as stopped: the queue's been held since its look found nothing to take.
#[cfg(any(test, feature = "threads"))]
fn said_and_looked<'a>(
    channel: &'a Arc<Channel>,
    queue: MutexGuard<'a, Queue>,
    parks: Option<((&'static super::parallel::Pool, usize), mio::Token)>,
) -> Looked<'a> {
    let said = if let Some(((pool, at), token)) = parks {
        super::threads::Launcher::waiting_here(move || {
            pool.run_on(at, Box::new(move |io: &mut super::serve::Io| io.wake_token(token)));
        })
    } else {
        let changed = Arc::downgrade(channel);
        super::threads::Launcher::waiting_here(move || {
            if let Some(channel) = changed.upgrade() {
                let _queue = channel.queue();
                channel.changed.notify_all();
            }
        })
    };
    if !super::threads::stopped() {
        return Ok((queue, said));
    }
    drop(queue);
    drop(said);
    if !super::failed() {
        super::serve::fail_as_stopped();
    }
    Err((Waited::Stopped, false))
}

/// A wait with no time limit that blocks its thread, with `queue`, this channel's, held and counted
/// asleep: waits until it's woken. A wait that could be a stuck one waits a moment first (see
/// `deadlock::PATIENCE`), and only if nothing's changed by then is it noted and counted, looking for
/// a deadlock if the counts say there may be one. Gives back the queue, held, once it's woken, with
/// whether its note was counted, or `None` when the wait was over while it looked.
fn wait_stuck<'a>(
    channel: &'a Arc<Channel>,
    queue: MutexGuard<'a, Queue>,
    (side, slept): (Side, u64),
    listener: Option<i64>,
    woken: &dyn Fn() -> bool,
) -> Option<(MutexGuard<'a, Queue>, bool)> {
    let Some(note) = channel.stuck_note(side, listener) else {
        return Some((channel.changed.wait(queue).unwrap_or_else(PoisonError::into_inner), false));
    };
    let (mut queue, waited) =
        channel.changed.wait_timeout(queue, deadlock::PATIENCE).unwrap_or_else(PoisonError::into_inner);
    // Told just as its time ran out, it isn't counted any more, so it looks again itself, even if
    // another thread has taken what it was told of.
    let told = queue.asleep.on(side).told_since(slept);
    if !waited.timed_out() || told || woken() || !channel.still_waits(&queue, side, listener) {
        return Some((queue, false));
    }
    // Noted and counted with the queue held, as it's counted asleep.
    let look = deadlock::thread_waits(note.blocking(), true);
    let queue = if look { looked(channel, queue, (side, slept), listener, woken)? } else { queue };
    Some((channel.changed.wait(queue).unwrap_or_else(PoisonError::into_inner), true))
}

/// For a wait that blocks its thread, noted and counted, when the counts say every
/// context is stuck: lets go of `queue`, this channel's, while it looks for a deadlock, as the check
/// looks at this channel, then looks at it again. A change that came meanwhile told nobody, as this
/// thread wasn't asleep yet, so the wait's over if anything changed: it's taken back, and `None`
/// says so. Otherwise gives the queue back, held, to wait.
fn looked<'a>(
    channel: &'a Arc<Channel>,
    queue: MutexGuard<'a, Queue>,
    (side, slept): (Side, u64),
    listener: Option<i64>,
    woken: &dyn Fn() -> bool,
) -> Option<MutexGuard<'a, Queue>> {
    drop(queue);
    deadlock::look();
    let mut queue = channel.queue();
    // Woken meanwhile, by a change under the code that launched tasks, or told of one to the
    // channel, it looks again.
    let told = queue.asleep.on(side).told_since(slept);
    if !told && !woken() && channel.still_waits(&queue, side, listener) {
        return Some(queue);
    }
    queue.asleep.on(side).woke(slept);
    drop(queue);
    deadlock::thread_woke();
    None
}

/// `wait`, for a task that can park, on worker `at` of `pool`: it leaves a note on the channel to
/// be woken through, and parks until it is, or its time runs out, or it's stopped. However it was
/// woken, the note's taken back if it's still there. Gives back how it ended, and whether a change
/// under the code that launched tasks woke it.
#[cfg(any(test, feature = "threads"))]
fn wait_parked(
    channel: &Arc<Channel>,
    queue: MutexGuard<'_, Queue>,
    deadline: Option<Instant>,
    (side, listener): (Side, Option<i64>),
    ((pool, at), token): ((&'static super::parallel::Pool, usize), mio::Token),
    said: super::threads::Waiting,
) -> (Waited, bool) {
    let mut queue = queue;
    let waiter = Waiter { pool, at, token };
    match side {
        Side::Sending => queue.senders.push(waiter),
        Side::Receiving => {
            queue.in_runs = std::mem::take(&mut queue.taken_since) >= RUN;
            queue.receivers.push(waiter);
        }
    }
    let left_at = channel.taken(side);
    drop(queue);
    // With no time limit it's a stuck wait, whose note goes with it, for the deadlock check.
    let parked = match deadline.is_none().then(|| channel.stuck_note(side, listener)).flatten() {
        Some(note) => super::serve::park_stuck(token, note),
        None => super::serve::park_on(token, deadline),
    };
    channel.take_back(side, (pool, at, token), left_at);
    let by_launcher = said.woken();
    drop(said);
    let ended = match parked {
        // Stopped, it's failing. Cancelled, as by a server that's stopping, it can't wait any more
        // and ends here: it'd never be parked again, and nothing would ever change what it saw.
        super::serve::Parked::Cancelled => {
            if !super::failed() {
                super::serve::fail_as_stopped();
            }
            Waited::Stopped
        }
        super::serve::Parked::TimedOut => Waited::TimedOut,
        super::serve::Parked::Ready => Waited::Again,
    };
    (ended, by_launcher)
}

/// The notes taken off one side of a channel, of parked tasks to wake.
enum Notes {
    None,
    One(Waiter),
    Several(Vec<Waiter>),
}

#[cfg(test)]
impl Notes {
    fn len(&self) -> usize {
        match self {
            Notes::None => 0,
            Notes::One(_) => 1,
            Notes::Several(several) => several.len(),
        }
    }
}

/// Wakes parked tasks that were waiting on a channel: each looks again.
fn wake(waiting: Notes) {
    #[cfg(any(test, feature = "threads"))]
    let wake_one = |Waiter { pool, at, token }: Waiter| {
        pool.run_on(at, Box::new(move |io: &mut super::serve::Io| io.wake_token(token)));
    };
    #[cfg(not(any(test, feature = "threads")))]
    let wake_one = drop::<Waiter>;
    match waiting {
        Notes::None => {}
        Notes::One(one) => wake_one(one),
        Notes::Several(several) => several.into_iter().for_each(wake_one),
    }
}

mod every;
pub(crate) use every::listens;
pub use every::{channel_listen, channel_new_every, channel_unlisten, listener_flag};
mod ring;
use ring::Ring;
mod words;
pub(super) use words::Plan as MessagePlan;
pub use words::{channel_receive_words, channel_send_words};

#[cfg(test)]
mod tests;
