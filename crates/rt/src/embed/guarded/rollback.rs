//! Putting back what a crash changed inside `lock x as ref s:`. Before each write inside such a block,
//! generated code saves the word it's about to overwrite. The runtime keeps the saves in a log, one
//! for each lock held, innermost last.
//!
//! - **A normal end,** by `fail` and `return` too, keeps the changes (`kept`). The log goes, with the
//!   counts it held of what was taken out.
//! - **A crash** puts every saved word back as it was before the lock was taken (`undo`). Then the
//!   lock's let go, as at any other end.
//!
//! The runtime only reaches a block through the tables this thread holds. So it puts back the words
//! of blocks in them itself. The lock's own cell is in no table it holds, on any thread but the one
//! that made it. So native code puts the cell's words back, a word at a time, with what `undo_word`
//! gives it.
//!
//! A save of a word that holds no block, the most common, goes in one buffer this thread keeps for
//! every lock it holds, in words native code can add to as it adds to any block (`Buffer`). Saves
//! that hold or mark a block stay in their lock's log.
//!
//! A lock taken with no other held, the most common, begins and ends in native code, with no call:
//! native code notes its cell in the record as pending, and the runtime makes its log the first
//! time it's asked anything of the logs (`Logs::settle`), or the tables behind change. A lock still
//! pending at its normal end saved only plain words, so native code just empties the buffer.
//!
//! A save names a block by its address, and a word by its index among the block's words, from its
//! count. Saving never fails, so generated code has no flag to check after each one.
//!
//! A list or a dict about to be changed where it is, like a shared queue's, isn't held as it was:
//! holding it would make the change copy all of it, every time the lock's taken. The log marks it
//! instead (see `lists::MARKED`), which native code takes as another owner, so every change asks the
//! runtime first. So a lock costs what it changes:
//!
//! - A list's append, pop or item set is made in place and noted here, for a crash to undo in turn.
//! - A dict's put or pop is made in place, and each word of its block that changes is saved, as
//!   generated code saves a field's, for a crash to put back.
//! - Any other change copies, as for one held. So does a dict that has to grow or change how it
//!   hashes: what's in its old block is what a crash puts back.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasherDefault;

use super::super::heap::AddressHasher;
use super::super::{State, attempt, heap, lists, with};

/// One word as it was before a block's code changed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Saved {
    block: u64,
    word: usize,
    old: u64,
    /// Whether the log holds a count of `old`, a block's address: one it took over from the word,
    /// or one of its own.
    held: bool,
    /// Whether `old` is a list the log marked, where it holds the mark in place of a count.
    marked: bool,
    /// Whether `old` is a block an item of a marked list holds, which the log marked for the item's
    /// set. Its `block` is `old` and its `word` 0, as an item has no place that stays put: its list
    /// can move, and its items shift. Nothing's written back for it, as the item's own `Set` puts
    /// the item back.
    by_item: bool,
}

/// A change made in place to a list a log marked, for a crash to undo.
enum Change {
    /// Items went on the end of a list that had `before` of them.
    Grew { before: usize },
    /// The item at `at`, the last, was taken off, and the log holds its words, with an owner of
    /// each block in them.
    Popped { at: usize, words: Vec<u64> },
    /// The item at `at` was set, and the log holds its words as they were. Of the blocks in them, it
    /// marked the ones at `marked`, the item's words that hold a list, a dict or a struct's block,
    /// and holds an owner of each of the rest.
    Set { at: usize, words: Vec<u64>, marked: Vec<usize> },
    /// An item was put in at `at`, those from there moving up one.
    Inserted { at: usize },
}

impl Change {
    /// The item's words the log holds owners in, if it holds any, and which of them it marked
    /// instead.
    fn held_words(&self) -> Option<(&[u64], &[usize])> {
        match self {
            Change::Grew { .. } | Change::Inserted { .. } => None,
            Change::Popped { words, .. } => Some((words, &[])),
            Change::Set { words, marked, .. } => Some((words, marked)),
        }
    }
}

/// What's saved for one lock held.
struct Log {
    /// The lock's own block.
    cell: u64,
    /// How many tables were behind the current one when the lock was taken. One more than the log
    /// around it says means the lock brought a table of its own. A value of only numbers has none.
    depth: usize,
    /// Where its plain saves start in the buffer.
    start: usize,
    /// Its saves that hold or mark, and the plain ones of a lock around the innermost.
    saved: Vec<Saved>,
    /// Where each save is for, so that a place written again and again is saved once.
    places: Places,
    /// What was changed in place in the lists it marked, by list, oldest first.
    changes: Vec<(u64, Change)>,
}

/// Where a log's saves are for. Most locks save a few words, so a short list is looked through one
/// by one, which costs less than hashing; past that, they're hashed.
#[derive(Default)]
struct Places {
    few: Vec<u64>,
    many: HashSet<u64, BuildHasherDefault<AddressHasher>>,
}

/// How many places a log looks through one by one before it hashes them.
const FEW_PLACES: usize = 16;

impl Places {
    /// Adds a place, saying whether it's new.
    fn insert(&mut self, place: u64) -> bool {
        if self.many.is_empty() {
            if self.few.contains(&place) {
                return false;
            }
            if self.few.len() < FEW_PLACES {
                self.few.push(place);
                return true;
            }
            self.many.extend(self.few.drain(..));
        }
        self.many.insert(place)
    }

    fn contains(&self, place: u64) -> bool {
        self.few.contains(&place) || self.many.contains(&place)
    }

    /// Takes a place out, as when what was saved there has moved.
    fn remove(&mut self, place: u64) {
        self.few.retain(|kept| *kept != place);
        self.many.remove(&place);
    }

    fn clear(&mut self) {
        self.few.clear();
        if !self.many.is_empty() {
            self.many.clear();
        }
    }

    fn capacity(&self) -> usize {
        self.many.capacity()
    }
}

/// The address of the word a save is for, which only that word has.
fn place(saved: &Saved) -> u64 {
    saved.block.wrapping_add(u64::try_from(saved.word).unwrap_or(0).wrapping_mul(8))
}

/// What became of a save.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pushed {
    Added,
    /// The place was saved already, and only its first save goes back.
    Repeated,
    /// No lock is held that may crash.
    NoLog,
}

/// This thread's logs, in one place so that taking and letting go of a lock looks it up once.
struct Logs {
    /// The logs of the locks this thread holds that may crash, innermost last.
    held: Vec<Log>,
    /// Logs of locks let go of, emptied, for the next locks taken to fill without asking for memory.
    spare: Vec<Log>,
    /// The plain saves of every lock held.
    buffer: Buffer,
}

/// This thread's plain saves, of every lock it holds, oldest first: each a word that holds no
/// block, as it was. Native code adds to it without a call while there's room, as it writes into
/// any block: through its record, which says how many there are, how many there's room for and
/// where they are, and which `fennec_lock_begin` gives it.
///
/// Each log's plain saves start where the buffer ended when it began (`Log::start`), so the
/// innermost's are the last. A save of an outer lock's own cell is that lock's, wherever it is.
struct Buffer {
    /// What native code reads and writes, at an address that doesn't change once it's made: the
    /// words at [`LEN`], [`ROOM`], [`SAVES`], [`START`], [`LOCKS`] and [`PENDING`]. Empty until a
    /// lock is first taken.
    record: Vec<u64>,
    /// Three words a save: the block, the word's index among its words, and what was there.
    saves: Vec<u64>,
    /// How many of its saves the logs know of. Native code may add saves past this without asking
    /// the runtime, which takes them in (`Logs::take_in`) before it looks at any log.
    known: usize,
}

/// Where a buffer's record says how many saves it holds.
const LEN: usize = 0;
/// Where it says how many it has room for.
const ROOM: usize = 1;
/// Where it says the address of its saves, which moves as it grows.
const SAVES: usize = 2;
/// Where it says where the innermost log's saves start, before which native code mustn't take a
/// save as one of the same place it's saving. Each lock taken sets it. When one ends it's left as
/// it was, at or past where the log around it starts, which only has native code look at the last
/// save less often.
const START: usize = 3;
/// Where it says how many locks that may crash this thread holds, a pending one too. Native code
/// begins a lock itself only when it's 0.
const LOCKS: usize = 4;
/// Where it says the cell of a lock native code began itself, which has no log yet, or 0. Only the
/// one lock held can be pending: any lock taken inside it asks the runtime, which makes its log.
const PENDING: usize = 5;
const RECORD_WORDS: usize = 6;
/// The words of one save in a buffer.
const SAVE_WORDS: usize = 3;
/// The room a buffer starts with, in saves.
const FIRST_ROOM: usize = 16;
/// The most room in saves a buffer keeps with no lock held. A lock that saved more lets it go.
const KEPT_ROOM: usize = 4096;

impl Buffer {
    const EMPTY: Buffer = Buffer { record: Vec::new(), saves: Vec::new(), known: 0 };

    #[inline]
    fn read(&self, at: usize) -> usize {
        self.record.get(at).map_or(0, |word| usize::try_from(*word).unwrap_or(0))
    }

    #[inline]
    fn put(&mut self, at: usize, value: usize) {
        if let Some(word) = self.record.get_mut(at) {
            *word = u64::try_from(value).unwrap_or(0);
        }
    }

    #[inline]
    fn len(&self) -> usize {
        self.read(LEN)
    }

    #[inline]
    fn room(&self) -> usize {
        self.read(ROOM)
    }

    /// Says how many saves it holds, all of them known.
    #[inline]
    fn set_len(&mut self, len: usize) {
        self.put(LEN, len);
        self.known = len;
    }

    /// Says where the innermost log's saves start, for native code.
    #[inline]
    fn set_start(&mut self, start: usize) {
        self.put(START, start);
    }

    /// The record's address, for native code, made the first time it's asked for.
    #[inline]
    fn record(&mut self) -> usize {
        if self.record.is_empty() {
            self.make_record();
        }
        self.record.as_ptr().addr()
    }

    #[cold]
    #[inline(never)]
    fn make_record(&mut self) {
        self.record = vec![0; RECORD_WORDS];
        self.put(SAVES, self.saves.as_ptr().addr());
    }

    /// Native code adding a save as it will, without the runtime knowing, for tests.
    #[cfg(test)]
    fn add_as_native_code(&mut self, saved: Saved) {
        let len = self.len();
        self.write(len, saved);
        self.put(LEN, len + 1);
    }

    /// Where the save at `at` is among the buffer's words.
    fn words(at: usize) -> std::ops::Range<usize> {
        let first = at * SAVE_WORDS;
        first..first + SAVE_WORDS
    }

    #[inline]
    fn get(&self, at: usize) -> Option<Saved> {
        let &[block, word, old] = self.saves.get(Self::words(at))? else { return None };
        Some(Saved {
            block,
            word: usize::try_from(word).ok()?,
            old,
            held: false,
            marked: false,
            by_item: false,
        })
    }

    fn last(&self) -> Option<Saved> {
        self.len().checked_sub(1).and_then(|at| self.get(at))
    }

    #[inline]
    fn write(&mut self, at: usize, saved: Saved) {
        if let Some(words) = self.saves.get_mut(Self::words(at)) {
            words.copy_from_slice(&[saved.block, u64::try_from(saved.word).unwrap_or(0), saved.old]);
        }
    }

    /// Adds a save at the end, making room first if there's none.
    #[inline]
    fn push(&mut self, saved: Saved) {
        let len = self.len();
        if len >= self.room() {
            self.grow(len);
        }
        self.write(len, saved);
        self.set_len(len + 1);
    }

    /// Twice the room, or the first, with the `len` saves there are copied over.
    #[cold]
    #[inline(never)]
    fn grow(&mut self, len: usize) {
        let room = (self.room() * 2).max(FIRST_ROOM);
        let mut saves = vec![0; room * SAVE_WORDS];
        let used = len * SAVE_WORDS;
        if let (Some(to), Some(from)) = (saves.get_mut(..used), self.saves.get(..used)) {
            to.copy_from_slice(from);
        }
        self.saves = saves;
        self.record();
        self.put(ROOM, room);
        self.put(SAVES, self.saves.as_ptr().addr());
        self.set_len(len);
    }

    /// Lets go of its saves' memory, holding none.
    fn shrink(&mut self) {
        self.saves = Vec::new();
        self.put(ROOM, 0);
        self.put(SAVES, self.saves.as_ptr().addr());
        self.set_len(0);
    }

    /// Keeps the saves from `start` on that `keep` says to, in order, and drops the rest.
    fn retain_from(&mut self, start: usize, mut keep: impl FnMut(Saved) -> bool) {
        let mut kept = start;
        for at in start..self.len() {
            let Some(saved) = self.get(at) else { continue };
            if keep(saved) {
                self.write(kept, saved);
                kept += 1;
            }
        }
        if kept < self.len() {
            self.set_len(kept);
        }
    }

    fn truncate(&mut self, len: usize) {
        if len < self.len() {
            self.set_len(len);
        }
    }
}

thread_local! {
    static LOGS: RefCell<Logs> = const {
        RefCell::new(Logs { held: Vec::new(), spare: Vec::new(), buffer: Buffer::EMPTY })
    };
    /// For a crash, what goes back in the lock's own cell, by word, for native code to write.
    static CELL: RefCell<HashMap<usize, Saved>> = RefCell::new(HashMap::new());
    /// How many tables are behind this thread's current one, as the heap says, for a pending log
    /// made where the heap can't be asked.
    static TABLES: Cell<usize> = const { Cell::new(0) };
}

/// The heap's tables behind are about to change: a pending lock's log is made first, with the
/// depth it was taken at.
pub(in crate::embed) fn tables_changing() {
    LOGS.with_borrow_mut(Logs::settle);
}

/// The heap has `behind` tables behind the current one now.
pub(in crate::embed) fn tables_are(behind: usize) {
    TABLES.set(behind);
}

/// The log a save of a word of `block` is for, among `held`: the log whose cell it is, or the
/// innermost.
fn target(held: &[Log], block: u64) -> Option<usize> {
    held.iter().rposition(|log| log.cell == block).or(held.len().checked_sub(1))
}

impl Logs {
    /// Makes the log of a lock native code began itself, if there is one, for the runtime to look
    /// at the logs as they are.
    #[inline]
    fn settle(&mut self) {
        if self.buffer.read(PENDING) != 0 {
            self.make_pending();
        }
    }

    #[cold]
    #[inline(never)]
    fn make_pending(&mut self) {
        let cell = u64::try_from(self.buffer.read(PENDING)).unwrap_or(0);
        self.buffer.put(PENDING, 0);
        // Nothing changed the tables since it began: that would have made its log then.
        let (depth, start) = (TABLES.get(), self.buffer.read(START));
        self.begin_log(cell, depth, start);
    }

    /// A log begins, for a lock on `cell` taken with `depth` tables behind, its plain saves from
    /// `start` in the buffer.
    fn begin_log(&mut self, cell: u64, depth: usize, start: usize) {
        let log = match self.spare.pop() {
            Some(spare) => Log { cell, depth, start, ..spare },
            None => {
                Log { cell, depth, start, saved: Vec::new(), places: Places::default(), changes: Vec::new() }
            }
        };
        self.held.push(log);
        self.buffer.put(LOCKS, self.held.len());
    }

    /// Takes in the saves native code added to the buffer since the runtime last looked: each one of
    /// a place its log saved already is dropped, as a save the runtime adds would be.
    #[cold]
    #[inline(never)]
    fn take_in(&mut self) {
        let Logs { held, buffer, .. } = self;
        if buffer.known < buffer.len() {
            buffer.retain_from(buffer.known, |saved| {
                target(held, saved.block)
                    .and_then(|at| held.get_mut(at))
                    .is_some_and(|log| log.places.insert(place(&saved)))
            });
        }
        buffer.known = buffer.len();
    }

    /// Adds a save to the log of the lock it's for: the log whose cell it is, or the innermost. A
    /// plain one goes in the buffer, unless it's for a log around the innermost, of a block that
    /// isn't its cell: that log's saves in the buffer are behind the innermost's.
    #[inline]
    fn push(&mut self, saved: Saved) -> Pushed {
        let Logs { held, buffer, .. } = self;
        let Some(at) = target(held, saved.block) else { return Pushed::NoLog };
        let innermost = at + 1 == held.len();
        let Some(log) = held.get_mut(at) else { return Pushed::NoLog };
        let same = |last: &Saved| last.block == saved.block && last.word == saved.word;
        if !saved.held && !saved.marked && (innermost || saved.block == log.cell) {
            // A loop writes the same place, so the last save is looked at first.
            let last = buffer.len() > log.start && buffer.last().is_some_and(|last| same(&last));
            if last || !log.places.insert(place(&saved)) {
                return Pushed::Repeated;
            }
            buffer.push(saved);
            return Pushed::Added;
        }
        if log.saved.last().is_some_and(same) || !log.places.insert(place(&saved)) {
            return Pushed::Repeated;
        }
        log.saved.push(saved);
        Pushed::Added
    }

    /// A lock's log is let go of. With none left, a buffer grown big is let go of too.
    #[inline]
    fn ended(&mut self, mut log: Log) {
        if self.held.is_empty() && self.buffer.room() > KEPT_ROOM {
            self.buffer.shrink();
        }
        log.saved.clear();
        log.places.clear();
        log.changes.clear();
        if self.spare.len() < 8 && log.saved.capacity() <= 4096 && log.places.capacity() <= 4096 {
            self.spare.push(log);
        }
    }
}

/// The logs of the locks this thread holds, to change, with any saves native code added taken in.
fn with_logs<T>(f: impl FnOnce(&mut Logs) -> T) -> T {
    LOGS.with_borrow_mut(|logs| {
        logs.settle();
        if logs.buffer.known != logs.buffer.len() {
            logs.take_in();
        }
        f(logs)
    })
}

/// The logs of the locks this thread holds, to change, as they are, for what doesn't look at their
/// plain saves of the words native code saves itself: a struct's fields and a dict's values, so
/// they needn't be taken in first.
fn logs_as_they_are<T>(f: impl FnOnce(&mut Logs) -> T) -> T {
    LOGS.with_borrow_mut(|logs| {
        logs.settle();
        f(logs)
    })
}

/// The logs of the locks this thread holds, to change, as they are, for the innermost to end. Any
/// saves native code added since the runtime last looked are the innermost's, or an outer lock's
/// cell's, which its end sorts out as it goes through them, so they're not taken in first: a lock
/// that ends normally just drops its own. Once it has, they're all known.
fn ending_logs<T>(f: impl FnOnce(&mut Logs) -> Option<T>) -> Option<T> {
    LOGS.with_borrow_mut(|logs| {
        logs.settle();
        let ended = f(logs);
        if ended.is_some() {
            logs.buffer.known = logs.buffer.len();
            logs.buffer.put(LOCKS, logs.held.len());
        }
        ended
    })
}

/// The logs of the locks this thread holds, innermost last.
#[cfg(test)]
fn read_logs<T>(f: impl FnOnce(&[Log]) -> T) -> T {
    LOGS.with_borrow_mut(|logs| {
        logs.settle();
        f(&logs.held)
    })
}

fn address(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// `fennec_lock_begin(cell)`: a lock that may crash is taken, after its table, if it has one.
/// Gives the address of this thread's buffer's record, for native code to save plain words in
/// without a call while it has room: `LEN` saves at the address at `SAVES`, with room for
/// `ROOM`, the innermost log's from `START`. A save is three words, the block's address, the
/// word's index and what was there; native code then adds one to `LEN`. With no room, it calls
/// `fennec_lock_save`, which makes some. The record stays where it is for the thread's life.
///
/// With `LOCKS` 0, native code begins a lock itself, without this: it sets `PENDING` to the cell,
/// `LOCKS` to 1 and `START` to `LEN`, and the runtime makes its log when it's next asked. At its
/// normal end, if it's still pending, native code sets `PENDING` and `LOCKS` to 0 and `LEN` to
/// `START`, and otherwise calls `fennec_lock_kept`.
pub extern "C" fn begin(cell: i64) -> i64 {
    let depth = with(|state| state.heap.tables_behind());
    debug_assert_eq!(depth, TABLES.get(), "the tables behind, as the heap says and as the logs know");
    with_logs(|logs| {
        let start = logs.buffer.len();
        let record = logs.buffer.record();
        logs.begin_log(address(cell), depth, start);
        logs.buffer.set_start(start);
        i64::try_from(record).unwrap_or(0)
    })
}

/// Adds a save to the log of the lock it's for.
fn push(saved: Saved) -> Pushed {
    with_logs(|logs| logs.push(saved))
}

/// Adds saves of one block's words, as `push` adds each, taking the logs once.
fn push_all(saves: impl Iterator<Item = Saved>) {
    with_logs(|logs| {
        for saved in saves {
            logs.push(saved);
        }
    });
}

/// `fennec_lock_save(block, word, old, holds)`: the word at `word` in `block` is about to change from
/// `old`. With `holds` 1, `old` is a block's address, and the log takes over the word's count of it:
/// generated code doesn't let go of it at the write.
pub extern "C" fn save(block: i64, word: i64, old: i64, holds: i64) {
    let Ok(word) = usize::try_from(word) else { return };
    let saved = Saved {
        block: address(block),
        word,
        old: old.cast_unsigned(),
        held: holds != 0 && old != 0,
        marked: false,
        by_item: false,
    };
    if push(saved) != Pushed::Added && saved.held {
        // What a repeated save names was made under the lock, and nothing will put it back. With no
        // lock held that may crash, which would be a bug in generated code, it's the same. Either
        // way the count is let go of, as the write would have.
        attempt(|state: &mut State| {
            heap::release(state, saved.old);
            Ok(())
        });
    }
}

/// `fennec_lock_save_text(block, word, w0, w1, w2)`: a string's three-word header at `word` is about
/// to change. Its first word is a block's address when the top bit of its last is clear, and the log
/// takes over the header's count of that block.
pub extern "C" fn save_text(block: i64, word: i64, w0: i64, w1: i64, w2: i64) {
    let Ok(at) = usize::try_from(word) else { return };
    let in_block = i64::from(w2 >= 0);
    save(block, word, w0, in_block);
    save(block, i64::try_from(at + 1).unwrap_or(-1), w1, 0);
    save(block, i64::try_from(at + 2).unwrap_or(-1), w2, 0);
}

/// `fennec_lock_save_ref(block, word, old)`: the value at `word`, the block `old`, is about to be
/// changed where it is, by a call it's passed to as `ref` or one of the runtime's own. The log takes a
/// count of its own, so the change copies it rather than change what the crash would put back. Once a
/// word's saved, what's there since was made under the lock, so a second save of it does nothing,
/// and changing it again doesn't copy.
///
/// A list, a dict or a struct's block is marked instead, so that it's changed where it is: a struct's
/// fields are saved then and there, each as this saves it, since what changes them saves nothing more.
pub extern "C" fn save_ref(block: i64, word: i64, old: i64) {
    let Ok(word) = usize::try_from(word) else { return };
    attempt(|state: &mut State| {
        save_ref_in(state, address(block), word, address(old));
        Ok(())
    });
}

fn save_ref_in(state: &mut State, block: u64, word: usize, old: u64) {
    let saved = Saved { block, word, old, held: old != 0, marked: false, by_item: false };
    // A word that holds a block, which native code never saves itself, so the logs know of it.
    let known = logs_as_they_are(|logs| logs.held.iter().any(|log| log.places.contains(place(&saved))));
    if known {
        return;
    }
    let (fields, markable) = marked_how(state, old);
    if markable {
        let saved = Saved { held: false, marked: true, ..saved };
        if push(saved) == Pushed::Added {
            lists::mark(state, old);
            if fields {
                save_fields(state, old);
            }
        }
        return;
    }
    if push(saved) == Pushed::Added && saved.held {
        heap::retain(state, old);
    }
}

/// How the block a saved word holds is saved, in one look at it: whether it's a struct's, whose
/// fields are saved as it's marked, and whether it's marked at all, as a list or a dict is too.
/// One that isn't marked has an owner of the log's taken instead.
fn marked_how(state: &State, old: u64) -> (bool, bool) {
    state.heap.block(old).map_or((false, false), |words| {
        let unmarked =
            words.first().is_some_and(|count| count & lists::MARKED == 0 && *count < heap::IMMORTAL);
        let fields = unmarked && heap::is_plain_struct(state, words);
        (fields, fields || lists::markable_block(state, words))
    })
}

/// Saves every field of a struct's block a log just marked, before anything changes it: a word that
/// holds a block as `save_ref` saves it, and any other as it is.
fn save_fields(state: &mut State, at: u64) {
    // A struct's few words, copied once where they're found, so nothing is asked for.
    let mut few = [0_u64; 16];
    let mut many = Vec::new();
    let mut places = FewPlaces::default();
    let words: &[u64] = {
        let Some(block) = state.heap.block(at) else { return };
        heap::struct_places(state, block, &mut places);
        if let Some(copy) = few.get_mut(..block.len()) {
            copy.copy_from_slice(block);
            copy
        } else {
            many.extend_from_slice(block);
            &many
        }
    };
    // The words that hold no block are saved as they are, in one go.
    let plain =
        words.iter().enumerate().skip(heap::HEADER_WORDS).filter(|(word, _)| !places.contains(*word)).map(
            |(word, old)| Saved { block: at, word, old: *old, held: false, marked: false, by_item: false },
        );
    push_all(plain);
    for (word, old) in words.iter().enumerate().skip(heap::HEADER_WORDS) {
        if places.contains(word) {
            save_ref_in(state, at, word, *old);
        }
    }
}

/// Where a struct's block holds others: a few, kept where they're found, or more, asked for.
#[derive(Default)]
struct FewPlaces {
    few: [usize; 8],
    count: usize,
    more: Vec<usize>,
}

impl FewPlaces {
    fn contains(&self, place: usize) -> bool {
        self.few.get(..self.count).is_some_and(|few| few.contains(&place)) || self.more.contains(&place)
    }
}

impl Extend<usize> for FewPlaces {
    fn extend<I: IntoIterator<Item = usize>>(&mut self, places: I) {
        for place in places {
            if let Some(slot) = self.few.get_mut(self.count) {
                *slot = place;
                self.count += 1;
            } else {
                self.more.push(place);
            }
        }
    }
}

/// `fennec_lock_to_change(block)`: a struct's block to change under a lock that saves what it
/// changes, which native code asks for when it has another owner. One the lock's log marked, with no
/// other owner, stays where it is, its fields saved already; any other is copied, as `fennec_unshare`
/// copies it.
pub extern "C" fn to_change(block: i64) -> i64 {
    let marked = with(|state| state.heap.block(address(block)).is_some_and(lists::marked_alone));
    if marked { block } else { heap::unshare(block) }
}

/// Ends the innermost lock if it saved only plain words, with no lock around it to pass them to:
/// it holds nothing to let go of, so its log is emptied and kept, with no look at the heap. Says
/// whether it did.
fn end_holding_nothing() -> bool {
    ending_logs(|logs| {
        let outermost = logs.held.len() == 1;
        let log = logs.held.last()?;
        let plain = log.changes.is_empty()
            && (log.saved.is_empty()
                || (outermost && log.saved.iter().all(|saved| !saved.held && !saved.marked)))
            && (outermost || logs.buffer.len() == log.start);
        if !plain {
            return None;
        }
        let mut log = logs.held.pop()?;
        logs.buffer.truncate(log.start);
        // As `Logs::ended` does, with no changes to clear.
        log.saved.clear();
        log.places.clear();
        if logs.held.is_empty() && logs.buffer.room() > KEPT_ROOM {
            logs.buffer.shrink();
        }
        if logs.spare.len() < 8 && log.saved.capacity() <= 4096 && log.places.capacity() <= 4096 {
            logs.spare.push(log);
        }
        Some(())
    })
    .is_some()
}

/// Takes the innermost log off for its lock's normal end. Its plain saves of what's not its own stay
/// in the buffer, as the log's around it, once each, and the rest go. Gives the log, the depth of
/// the log around it, if any, and whether it brought a table of its own.
fn pop_kept(state: &State) -> Option<(Log, Option<usize>, bool)> {
    ending_logs(|logs| {
        let log = logs.held.pop()?;
        let outer = logs.held.last().map(|outer| outer.depth);
        let own_table = outer.is_none_or(|depth| log.depth > depth);
        let Logs { held, buffer, .. } = logs;
        if outer.is_none() {
            buffer.truncate(log.start);
        } else {
            // Its plain saves of what's not its own stay, as the outer log's, once each.
            buffer.retain_from(log.start, |saved| {
                let in_own_table = own_table
                    && usize::try_from(saved.block).is_ok_and(|at| state.heap.blocks.get(at).is_some());
                if saved.block == log.cell || in_own_table {
                    return false;
                }
                held.iter().any(|outer| outer.cell == saved.block)
                    || held.last_mut().is_some_and(|outer| outer.places.insert(place(&saved)))
            });
        }
        Some((log, outer, own_table))
    })
}

/// `fennec_lock_kept()`: the innermost lock that may crash ends normally, keeping what it changed.
/// What the log held is let go of. Saves of what's not this lock's, written while it was held, go to
/// the log of the lock around it, for its own crash to put back.
pub extern "C" fn kept() {
    if end_holding_nothing() {
        return;
    }
    attempt(|state: &mut State| {
        let Some((mut log, outer, own_table)) = pop_kept(state) else { return Ok(()) };
        let mut passed = Vec::new();
        let mut changes = std::mem::take(&mut log.changes);
        let cell = log.cell;
        for saved in log.saved.drain(..) {
            let in_own_table =
                own_table && usize::try_from(saved.block).is_ok_and(|at| state.heap.blocks.get(at).is_some());
            if outer.is_none() || saved.block == cell || in_own_table {
                if saved.held {
                    heap::release(state, saved.old);
                }
                if saved.marked {
                    // What it changed stays: the popped items it held go, and so does the mark.
                    for (_, change) in take_changes(&mut changes, saved.old) {
                        if let Some((words, marked)) = change.held_words() {
                            lists::let_go_of_words(state, saved.old, words, marked);
                        }
                    }
                    lists::unmark(state, saved.old, false);
                }
            } else {
                passed.push(saved);
            }
        }
        // With nothing to pass on, the lock around it, if any, needn't be looked at.
        let (repeated, marked) = if passed.is_empty() {
            (Vec::new(), Vec::new())
        } else {
            with_logs(|logs| {
                let (mut repeated, mut marked) = (Vec::new(), Vec::new());
                if let Some(outer) = logs.held.last_mut() {
                    for saved in passed {
                        if outer.places.insert(place(&saved)) {
                            // A list this lock marked is the outer one's to undo now, with its changes.
                            if saved.marked {
                                outer.changes.extend(take_changes(&mut changes, saved.old));
                            }
                            outer.saved.push(saved);
                        } else if saved.held {
                            repeated.push(saved.old);
                        } else if saved.marked {
                            marked.push((saved.old, take_changes(&mut changes, saved.old)));
                        }
                    }
                }
                (repeated, marked)
            })
        };
        for old in repeated {
            heap::release(state, old);
        }
        // The outer lock saved the place before this one marked what's there, so what it puts back
        // is its own: what this lock changed stays.
        for (list, changes) in marked {
            for (_, change) in changes {
                if let Some((words, marked)) = change.held_words() {
                    lists::let_go_of_words(state, list, words, marked);
                }
            }
            lists::unmark(state, list, false);
        }
        log.changes = changes;
        logs_as_they_are(|logs| logs.ended(log));
        Ok(())
    });
}

/// A crash leaves its frames where they were, so what a lock's block made in the value's table and
/// they held is held by nothing once its changes are put back: it's let go of as the lock is
/// (`shared_leave`). A failure's frames let go of theirs on the way out, as at any end.
fn swept_if_crashing(cell: u64) {
    if super::super::failed() {
        super::sweep_on_leave(cell);
    }
}

/// `fennec_lock_undo()`: the innermost lock that may crash is left by a crash. Every saved word of a
/// block in the tables this thread holds goes back as it was before the lock was taken, and what's
/// there now, and what the log held between, is let go of. What goes back in the lock's own cell
/// waits for `undo_word`, which native code calls for each of the cell's words, before the lock's
/// table goes.
pub extern "C" fn undo() {
    attempt(|state: &mut State| {
        let Some((mut log, plain)) = ending_logs(|logs| {
            let log = logs.held.pop().inspect(|log| swept_if_crashing(log.cell))?;
            let Logs { held, buffer, .. } = logs;
            let mut plain = Vec::new();
            // A save of an outer lock's cell is that lock's, for its own crash to put back.
            buffer.retain_from(log.start, |saved| {
                let outer = held.iter().any(|outer| outer.cell == saved.block);
                if !outer {
                    plain.push(saved);
                }
                outer
            });
            Some((log, plain))
        }) else {
            return Ok(());
        };
        // Each list it marked is put back as it was, its changes undone newest first, and its mark
        // becomes an owner, for the word that held it to hold again: what's there now, the same list
        // or a copy, is let go of below as any saved word's is.
        let mut changes = std::mem::take(&mut log.changes);
        for saved in log.saved.iter().filter(|saved| saved.marked) {
            for (_, change) in take_changes(&mut changes, saved.old).into_iter().rev() {
                match change {
                    Change::Grew { before } => lists::shorten_to(state, saved.old, before),
                    Change::Popped { at, words } => lists::put_back(state, saved.old, at, &words),
                    Change::Set { at, words, .. } => lists::set_back(state, saved.old, at, &words),
                    Change::Inserted { at } => lists::take_out(state, saved.old, at),
                }
            }
            lists::unmark(state, saved.old, true);
        }
        let mut cell = HashMap::new();
        let mut first = Vec::new();
        let mut seen = HashSet::new();
        let mut released = Vec::new();
        for saved in log.saved.drain(..).chain(plain) {
            // A block marked for a list's item has nothing to write back: the item's `Set` put the
            // item back above, and the mark became the owner it put back.
            if saved.by_item {
                continue;
            }
            if !seen.insert((saved.block, saved.word)) {
                // A value made under the lock: what goes back is the first save's.
                if saved.held {
                    released.push(saved.old);
                }
            } else if saved.block == log.cell {
                cell.insert(saved.word, saved);
            } else {
                first.push(saved);
            }
        }
        // What each word holds now is read before any goes back, while what the value holds is as the
        // crash left it, all of it there to be read.
        let mut places: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut back = Vec::with_capacity(first.len());
        for saved in first {
            let Some(now) =
                state.heap.block_mut(saved.block).and_then(|words| words.get(saved.word).copied())
            else {
                // A block no table here holds: a save there's nothing to put back for.
                heap::not_native(saved.block, "put back, after a crash under a lock");
                if saved.held {
                    released.push(saved.old);
                }
                continue;
            };
            let holds = places.entry(saved.block).or_insert_with(|| places_in(state, saved.block));
            if now != 0 && holds.contains(&saved.word) {
                released.push(now);
            }
            back.push(saved);
        }
        for saved in back {
            if let Some(word) = state.heap.block_mut(saved.block).and_then(|words| words.get_mut(saved.word))
            {
                *word = saved.old;
            }
        }
        for old in released {
            heap::release(state, old);
        }
        let left = CELL.with_borrow_mut(|waiting| std::mem::replace(waiting, cell));
        for saved in left.into_values().filter(|saved| saved.held) {
            heap::release(state, saved.old);
        }
        logs_as_they_are(|logs| logs.ended(log));
        Ok(())
    });
}

/// The changes noted for `list`, oldest first, taken out of `changes`.
fn take_changes(changes: &mut Vec<(u64, Change)>, list: u64) -> Vec<(u64, Change)> {
    // Most often they're all one list's.
    if changes.iter().all(|(at, _)| *at == list) {
        return std::mem::take(changes);
    }
    let (taken, kept): (Vec<_>, Vec<_>) =
        std::mem::take(changes).into_iter().partition(|(at, _)| *at == list);
    *changes = kept;
    taken
}

/// The log that marked `block`. Only a log marks a block, so with one lock held it's that one's,
/// found without a look through its saves, which a loop of puts makes long.
fn marking(logs: &mut [Log], block: u64) -> Option<&mut Log> {
    if let [log] = logs {
        return Some(log);
    }
    logs.iter_mut().rev().find(|log| log.saved.iter().any(|saved| saved.marked && saved.old == block))
}

/// Notes a change in place to a list a log marked, in that log. Appends one after another undo as
/// one, back to the length before the first.
fn note(list: u64, change: Change) -> bool {
    logs_as_they_are(|logs| {
        let Some(log) = marking(&mut logs.held, list) else { return false };
        let again = matches!(change, Change::Grew { .. })
            && log
                .changes
                .iter()
                .rev()
                .find(|(at, _)| *at == list)
                .is_some_and(|(_, last)| matches!(last, Change::Grew { .. }));
        if !again {
            log.changes.push((list, change));
        }
        true
    })
}

/// A marked list moved from `from` to `to`, to have room: the log that marked it goes by where it is.
/// So does an item's set that holds it, which a crash puts back: its old place has been recycled,
/// and may hold another block by then.
pub(in crate::embed) fn moved(from: u64, to: u64) {
    logs_as_they_are(|logs| {
        for log in &mut logs.held {
            for saved in log.saved.iter_mut().filter(|saved| saved.marked && saved.old == from) {
                saved.old = to;
                // A save for an item goes by the block's own place, which has moved: the old one
                // is let go of, as a block made there next is none of this save's.
                if saved.by_item {
                    log.places.remove(place(saved));
                    saved.block = to;
                    log.places.insert(place(saved));
                }
            }
            for (list, change) in &mut log.changes {
                if *list == from {
                    *list = to;
                }
                if let Change::Set { words, marked, .. } = change {
                    for at in marked.iter() {
                        if let Some(word) = words.get_mut(*at)
                            && *word == from
                        {
                            *word = to;
                        }
                    }
                }
            }
        }
    });
}

/// A marked list is about to have items go on its end, from `before`. Says whether a log has it.
pub(in crate::embed) fn grew(list: u64, before: usize) -> bool {
    note(list, Change::Grew { before })
}

/// A marked list's last item, at `at`, is about to be taken off: the log holds `words`, with an
/// owner of each block in them, already taken. Says whether a log has it.
pub(in crate::embed) fn popped(list: u64, at: usize, words: Vec<u64>) -> bool {
    note(list, Change::Popped { at, words })
}

/// A marked list is about to have an item put in at `at`, those from there moving up one. Says
/// whether a log has it.
pub(in crate::embed) fn inserted(list: u64, at: usize) -> bool {
    note(list, Change::Inserted { at })
}

/// A marked list's item at `at` is about to be set: the log holds `words`, the item as it is. Of the
/// blocks in them, those at `marked` are marked for it, and it holds an owner of each of the rest,
/// already taken. Says whether a log has it.
pub(in crate::embed) fn set(list: u64, at: usize, words: Vec<u64>, marked: Vec<usize>) -> bool {
    note(list, Change::Set { at, words, marked })
}

/// Whether this lock has set the item at `at` of `list`, a marked list, already, with nothing since
/// that moved its items about: then its log holds the item as it was before the lock, and a set
/// again notes nothing. `None` when no log has the list.
///
/// Sets of other items and appends leave every item where it was, so a loop setting items in
/// turn, as `buckets[k].append(v)` does, notes each once. An insert or a pop moves items, or takes
/// one away, so after either the index may name another item, and it's noted again. The look goes
/// back through the list's changes as far as the item's set or the last move.
///
/// Setting one item over and over, as a `ref self` method appending to a list in it does, once
/// noted it every time, with an owner of every block it held: the item's list then had two owners,
/// and every append copied it, the log holding each old copy until the lock's end.
pub(in crate::embed) fn item_set_already(list: u64, at: usize) -> Option<bool> {
    logs_as_they_are(|logs| {
        let log = marking(&mut logs.held, list)?;
        for (_, change) in log.changes.iter().rev().filter(|(of, _)| *of == list) {
            match change {
                Change::Set { at: was, .. } if *was == at => return Some(true),
                Change::Set { .. } | Change::Grew { .. } => {}
                Change::Popped { .. } | Change::Inserted { .. } => return Some(false),
            }
        }
        Some(false)
    })
}

/// The block `old`, held by an item of `list`, a marked list, is about to be changed where it is,
/// under the item's set. It's saved as `save_ref` saves one, in the log that marked `list`: marked,
/// if it's a list, a dict or a struct's block, a struct's fields saved then and there. Says whether
/// this call marked it, so the item's set holds no owner of it.
///
/// Every other block the set names gets an owner of the set's own: a string's block, a `shared`
/// value, and a block marked already, by an earlier set of this item or another, a struct's field
/// or a dict's value this log saved, or another lock's log. A crash puts back every set that names
/// a block, each giving up what the item holds by then and putting back what it held, and the mark
/// gives back one owner, for one set. A second set holding none left the block an owner short:
/// freed while an item still held it, or never freed.
pub(in crate::embed) fn marked_for_an_item(state: &mut State, list: u64, old: u64) -> bool {
    let (fields, markable) = marked_how(state, old);
    if !markable {
        return false;
    }
    let saved = Saved { block: old, word: 0, old, held: false, marked: true, by_item: true };
    let pushed = with_logs(|logs| {
        let Some(log) = marking(&mut logs.held, list) else { return Pushed::NoLog };
        if !log.places.insert(place(&saved)) {
            return Pushed::Repeated;
        }
        log.saved.push(saved);
        Pushed::Added
    });
    // Repeated for a block that isn't marked is a place a moved list left, now another block's.
    if pushed != Pushed::Added {
        return false;
    }
    lists::mark(state, old);
    if fields {
        save_fields(state, old);
    }
    true
}

/// The word at `word` in `block`, a dict a log marked, is about to change in place from `old`, by
/// the runtime: saved in that log, for a crash to put back. With `holds`, `old` is a block's
/// address, and the log takes an owner of its own, so the change lets go of the word's as it would
/// anyway. A word saved already holds what was made under the lock, which needs no saving.
pub(in crate::embed) fn changing(state: &mut State, block: u64, word: usize, old: u64, holds: bool) {
    let saved = Saved { block, word, old, held: holds && old != 0, marked: false, by_item: false };
    if push_where_marked(saved) == Pushed::Added && saved.held {
        heap::retain(state, old);
    }
}

/// The word at `word` in `block`, a dict a log marked, holds the block `old`, part of a value in
/// the dict's entry that native code is about to take out and change where it is. It's saved in
/// that log as `save_ref` saves a word, so that what the value holds is changed where it is too: a
/// list, a dict or a struct's block is marked, a struct's fields saved then and there, and a crash
/// undoes what was done to it. Of anything else, a string's block or a `shared` value, the log
/// takes an owner of its own.
///
/// With an owner of the log's on a list, every lock that added an item to it copied the whole
/// list first.
pub(in crate::embed) fn changing_held(state: &mut State, block: u64, word: usize, old: u64) {
    if old == 0 {
        changing(state, block, word, old, false);
        return;
    }
    let (fields, markable) = marked_how(state, old);
    let saved = Saved { block, word, old, held: !markable, marked: markable, by_item: false };
    if push_where_marked(saved) != Pushed::Added {
        return;
    }
    if markable {
        lists::mark(state, old);
        if fields {
            save_fields(state, old);
        }
    } else {
        heap::retain(state, old);
    }
}

/// Adds a save of a word of a dict a log marked to that log. Native code saves a dict's value word
/// itself when it puts in place, so a word saved that way earlier in the lock is taken in first,
/// and stays the one put back.
fn push_where_marked(saved: Saved) -> Pushed {
    with_logs(|logs| {
        let Some(log) = marking(&mut logs.held, saved.block) else { return Pushed::NoLog };
        if !log.places.insert(place(&saved)) {
            return Pushed::Repeated;
        }
        log.saved.push(saved);
        Pushed::Added
    })
}

/// Where a block holds others, or nowhere if it can't say.
fn places_in(state: &State, block: u64) -> Vec<usize> {
    let mut places = Vec::new();
    if let Some(words) = state.heap.block(block) {
        let _ = heap::child_places(state, words, &mut places);
    }
    places
}

/// `fennec_lock_undo_word(word, now, now_holds)`, after `undo`: the word to write back at `word` in
/// the lock's own cell, where `now` is, a block's address if `now_holds` is 1. A word that wasn't
/// saved stays as it is. A word that goes back lets go of what's there now.
pub extern "C" fn undo_word(word: i64, now: i64, now_holds: i64) -> i64 {
    let Ok(at) = usize::try_from(word) else { return now };
    let Some(saved) = CELL.with_borrow_mut(|waiting| waiting.remove(&at)) else { return now };
    if now_holds != 0 && now != 0 {
        attempt(|state: &mut State| {
            heap::release(state, address(now));
            Ok(())
        });
    }
    saved.old.cast_signed()
}

/// How many locks that may crash this thread holds, for tests.
#[cfg(test)]
fn held() -> usize {
    read_logs(<[Log]>::len)
}

/// How many saves the logs hold, with any native code added and the runtime hasn't taken in.
#[cfg(test)]
fn saved_entries() -> usize {
    read_logs(|held| held.iter().map(|log| log.saved.len()).sum::<usize>())
        + LOGS.with_borrow(|logs| logs.buffer.len())
}

#[cfg(test)]
mod tests;
