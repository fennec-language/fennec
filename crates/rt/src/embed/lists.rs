//! Lists for native code. A native list is a block in the heap (see `heap`): its owner
//! count, its shape, how many items it has, how many it has room for, then its items packed
//! one after another, a word per number. A string or boxed item is the address of its own
//! block, which the list owns. Native code reads, changes and appends items itself while the
//! list has one owner and room; copying a shared list and growing a full one happen here.
//!
//! A list's shape is counted from the string shape, after the dicts' shapes: one for each
//! kind of item, by the kind's number in the table of elements.

use std::rc::Rc;

use fennec_syntax::Diagnostic;

use crate::buffer::{MIN_ROOM, grown_room};

use super::heap::shown::Written;
use super::heap::{TEXT_HEADER_WORDS, read_block, release, shape_word, text_address, write};
use super::{State, attempt, span, with};
use crate::packed::{Element, Packed};
use crate::value::Value;

/// Words a list's block starts with: owner count, shape, items, room.
pub const LIST_HEADER_WORDS: usize = 4;

/// How `sorted` orders words: as ints or bools, as floats, as strings, or as `u64`s.
pub const SORT_INTS: i64 = 0;
pub const SORT_FLOATS: i64 = 1;
pub const SORT_STRINGS: i64 = 2;
pub const SORT_U64S: i64 = 3;

/// The bit of a list's or a dict's owner count a lock's rollback log sets when it marks it, in place
/// of holding a count of it (see `guarded::rollback`). The count then never reads as 1, so native
/// code asks the runtime before every change, and the block lives while the log has it. Well below
/// `heap::IMMORTAL`, which nothing marked comes near.
pub const MARKED: u64 = 1 << 40;

/// Whether the block at `address` is a list or a dict a log can mark: not one already, nor one that
/// lives for the whole run.
pub(super) fn markable_block(state: &State, block: &[u64]) -> bool {
    block.first().is_some_and(|count| count & MARKED == 0 && *count < super::heap::IMMORTAL)
        && (element_number(state, block).is_some_and(|at| state.tables.is_element(at))
            || super::dicts::is_dict(state, block))
}

/// Marks a list or a dict for a lock's log.
pub(super) fn mark(state: &mut State, address: u64) {
    if let Some(count) = state.heap.block_mut(address).and_then(|block| block.first_mut()) {
        *count |= MARKED;
    }
}

/// Takes a log's mark off a list or a dict. With `owner`, the mark becomes an owner, for the word the
/// log puts it back in; otherwise it goes if nothing else holds it.
pub(super) fn unmark(state: &mut State, address: u64, owner: bool) {
    let Some(count) = state.heap.block_mut(address).and_then(|block| block.first_mut()) else { return };
    // An owner either way, which letting go of again, without `owner`, frees one nothing else holds.
    // Mostly something else does, so that's let go of here, with no second look for the block.
    let left = *count & !MARKED;
    if owner || left == 0 {
        *count = left + 1;
        if !owner {
            release(state, address);
        }
    } else {
        *count = left;
    }
}

/// Whether a list or a dict has the log's mark and, apart from it, one owner: changed in place, a
/// log has it.
pub(super) fn marked_alone(block: &[u64]) -> bool {
    block.first().is_some_and(|count| count & MARKED != 0 && count & !MARKED == 1)
}

/// `more` items' room on the end of a marked list with one owner and room enough, zeroed, the
/// append noted for a crash to undo. `None` for any other list, which is grown as one shared is.
fn marked_append(state: &mut State, list: i64, more: usize) -> Option<i64> {
    marked_grow(state, list, more, super::guarded::rollback::grew)
}

/// Room for one item more on the end of a marked list with one owner, zeroed, for an insert at
/// `place` to move the items from there up into, the insert noted for a crash to undo. `None` for
/// any other list, which is grown as one shared is.
fn marked_insert(state: &mut State, list: i64, place: usize) -> Option<i64> {
    marked_grow(state, list, 1, |address, _| super::guarded::rollback::inserted(address, place))
}

/// `more` items' room on the end of a marked list with one owner, zeroed, once `noted` says the
/// log has the change, given where the list is and how many items it had.
fn marked_grow(
    state: &mut State,
    list: i64,
    more: usize,
    noted: impl FnOnce(u64, usize) -> bool,
) -> Option<i64> {
    let address = u64::try_from(list).ok()?;
    let block = state.heap.block(address)?;
    if !marked_alone(block) {
        return None;
    }
    let stride = element_of(state, block)?.words();
    let count = usize::try_from(*block.get(2)?).ok()?;
    let room = usize::try_from(*block.get(3)?).ok()?;
    let marked = *block.first()?;
    let address = if count + more > room {
        // Moved to a block with room, as a list with one owner is, mark and all, and the log told
        // where it is now.
        let at = element_number(state, block)?;
        let old = state.heap.take_out(address)?;
        let mut grown = build(state, at, stride, (items(&old, stride), count), grown_room(count, more));
        state.heap.recycle(old);
        *grown.first_mut()? = marked;
        let moved = u64::try_from(state.heap.insert(grown)).ok()?;
        super::guarded::rollback::moved(address, moved);
        moved
    } else {
        address
    };
    if !noted(address, count) {
        return None;
    }
    let block = state.heap.block_mut(address)?;
    let start = LIST_HEADER_WORDS + count * stride;
    block.get_mut(start..start + more * stride)?.fill(0);
    *block.get_mut(2)? = u64::try_from(count + more).ok()?;
    i64::try_from(address).ok()
}

/// `fennec_list_pop_unshare(list)`: the list a `pop` takes its last item off, the same when it has
/// one owner. A marked one stays as it is, and its log holds the item, for a crash to put back; any
/// other shared list is copied.
pub extern "C" fn pop_unshare(list: i64) -> i64 {
    super::made_with("fennec_list_pop_unshare", |state| {
        marked_pop(state, list).or_else(|| grow_in(state, list, 0)).unwrap_or(list)
    })
}

fn marked_pop(state: &mut State, list: i64) -> Option<i64> {
    let address = u64::try_from(list).ok()?;
    let block = state.heap.block(address)?;
    if !marked_alone(block) {
        return None;
    }
    let element = element_of(state, block)?;
    let stride = element.words();
    let count = usize::try_from(*block.get(2)?).ok()?;
    // An empty one has nothing to take, and the pop fails.
    let Some(at) = count.checked_sub(1) else { return Some(list) };
    let start = LIST_HEADER_WORDS + at * stride;
    let words = block.get(start..start + stride)?.to_vec();
    retain_items(state, &element, &words);
    if !super::guarded::rollback::popped(address, at, words.clone()) {
        release_items(state, &element, &words);
        return None;
    }
    Some(list)
}

/// `fennec_list_item_unshare(list, at)`: the list an item set at `at` changes, the same when it has
/// one owner. A marked one stays as it is, and its log holds the item as it was, for a crash to put
/// back; any other shared list is copied. `at` counts from the end when it's below 0, as an index
/// does.
pub extern "C" fn item_unshare(list: i64, at: i64) -> i64 {
    with(|state| marked_set(state, list, at).or_else(|| grow_in(state, list, 0)).unwrap_or(list))
}

/// The item at `at` of a marked list with one owner, about to be set or changed where it is: the
/// log keeps it as it is, the first time this lock sets it, for a crash to put back. A list, a dict
/// or a struct's block the item holds is marked, so what changes it changes it where it is; the log
/// holds an owner of anything else. `None` for any other list, which is copied as one shared is.
fn marked_set(state: &mut State, list: i64, at: i64) -> Option<i64> {
    let address = u64::try_from(list).ok()?;
    let block = state.heap.block(address)?;
    if !marked_alone(block) {
        return None;
    }
    let count = i64::try_from(*block.get(2)?).ok()?;
    // An index outside the list changes nothing: the set fails, as it would anyway.
    let Ok(at) = usize::try_from(if at < 0 { at + count } else { at }) else { return Some(list) };
    if at >= usize::try_from(count).ok()? {
        return Some(list);
    }
    // Asked before anything the item's words hold is looked at: set again, as a take's put-back
    // does, they may name a list taken out and moved since, which only the log's first save of
    // the item is right about.
    let (already, asked) = super::guarded::rollback::item_set_already(address, at)?;
    if copied_instead(asked, block.len()) && !super::heap::holds_blocks(element_in(state, block)?) {
        return None;
    }
    if already {
        // Set already, with nothing since that moved items about: the log has it as it was
        // before the lock.
        return Some(list);
    }
    let element = element_of(state, block)?;
    let start = LIST_HEADER_WORDS + at * element.words();
    let words = block.get(start..start + element.words())?.to_vec();
    let mut marked = Vec::new();
    let mut held = Vec::new();
    for place in holding_places(&element, &words) {
        let Some(&block) = words.get(place).filter(|block| **block != 0) else { continue };
        if super::guarded::rollback::marked_for_an_item(state, address, block) {
            marked.push(place);
        } else {
            super::heap::retain(state, block);
            held.push(block);
        }
    }
    if !super::guarded::rollback::set(address, at, words, marked) {
        for block in held {
            release(state, block);
        }
        return None;
    }
    Some(list)
}

/// Whether a marked list of `words` words, whose items' sets have asked the log `asked` times, is
/// copied at the next one in place of asking again. Asking costs about what copying forty words
/// does, and a set in the copy, which only this lock has, costs next to nothing.
///
/// Not a list whose items hold blocks, however many are set: the copy would give each block a
/// second owner, and so have each copied at its own next change.
fn copied_instead(asked: usize, words: usize) -> bool {
    asked >= 2 && asked * 32 >= words
}

/// Which of an item's `words`, laid out as items of `element` are, hold a block.
fn holding_places(element: &Element, words: &[u64]) -> Vec<usize> {
    if owns_items(element) {
        return (0..words.len()).collect();
    }
    let mut found = Vec::new();
    if super::heap::holds_blocks(element) {
        super::heap::boxed_words(element, words, &mut 0, &mut found);
    }
    found
}

/// After a crash, a marked list's item at `at` as it was before it was set, with the owners the log
/// held: what's there now is let go of.
pub(super) fn set_back(state: &mut State, address: u64, at: usize, words: &[u64]) {
    let Some(block) = state.heap.block(address) else { return };
    let Some(element) = element_of(state, block) else { return };
    let start = LIST_HEADER_WORDS + at * words.len();
    let Some(now) = block.get(start..start + words.len()).map(<[u64]>::to_vec) else { return };
    if let Some(slots) =
        state.heap.block_mut(address).and_then(|block| block.get_mut(start..start + words.len()))
    {
        slots.copy_from_slice(words);
    }
    release_items(state, &element, &now);
}

/// After a crash, a marked list as long as it was before an append: what went on since is let go of.
pub(super) fn shorten_to(state: &mut State, address: u64, length: usize) {
    let Some(block) = state.heap.block(address) else { return };
    let Some(element) = element_of(state, block) else { return };
    let stride = element.words();
    // As long already, by its count: items of no words drop no words, and a list of them shortened
    // by its words alone never was, so appends a failed lock made stayed (#2911).
    if count_of(block) == length {
        return;
    }
    let dropped = items(block, stride).get(length * stride..).unwrap_or_default().to_vec();
    if let Some(block) = state.heap.block_mut(address) {
        let start = LIST_HEADER_WORDS + length * stride;
        block.get_mut(start..start + dropped.len()).unwrap_or_default().fill(0);
        if let Some(count) = block.get_mut(2) {
            *count = u64::try_from(length).unwrap_or(0);
        }
    }
    release_items(state, &element, &dropped);
}

/// After a crash, the item put in at `at` in a marked list taken out again, those after it moving
/// back down one: what it holds is let go of.
pub(super) fn take_out(state: &mut State, address: u64, at: usize) {
    let Some(stride) =
        state.heap.block(address).and_then(|block| element_of(state, block)).map(|e| e.words())
    else {
        return;
    };
    close_up(state, address, LIST_HEADER_WORDS + at * stride);
}

/// After a crash, a marked list's popped item back at `at`, its last, with the owners the log held:
/// what went on after it since is let go of.
pub(super) fn put_back(state: &mut State, address: u64, at: usize, words: &[u64]) {
    shorten_to(state, address, at);
    let Some(block) = state.heap.block_mut(address) else { return };
    let start = LIST_HEADER_WORDS + at * words.len();
    if let Some(slots) = block.get_mut(start..start + words.len()) {
        slots.copy_from_slice(words);
        if let Some(count) = block.get_mut(2) {
            *count = u64::try_from(at + 1).unwrap_or(0);
        }
    }
}

/// Lets go of the owners a log held of what an item's `words` hold, as items of `list`'s kind: all
/// but the blocks at `marked`, which it marked instead, and lets go of as marks.
pub(super) fn let_go_of_words(state: &mut State, list: u64, words: &[u64], marked: &[usize]) {
    let Some(element) = state.heap.block(list).and_then(|block| element_of(state, block)) else { return };
    if marked.is_empty() {
        release_items(state, &element, words);
        return;
    }
    let mut owned = words.to_vec();
    for at in marked {
        if let Some(word) = owned.get_mut(*at) {
            *word = 0;
        }
    }
    release_items(state, &element, &owned);
}

/// The shape of lists of the element numbered `element`.
fn shape(state: &State, element: usize) -> u64 {
    state.tables.str_shape + 1 + super::dicts::SHAPES + u64::try_from(element).unwrap_or(0)
}

/// The kind of item a block holds, when it's a list's.
pub(super) fn element_of(state: &State, block: &[u64]) -> Option<Rc<Element>> {
    kind_of_list(state, block).cloned()
}

/// `element_of`, borrowed.
pub(super) fn element_in<'a>(state: &'a State, block: &[u64]) -> Option<&'a Element> {
    kind_of_list(state, block).map(AsRef::as_ref)
}

/// The kind of item a block holds, when it's a list's. A block with a list's shape whose kind this
/// thread knows nothing of stops the program as a bug: taken as no list, it would read as nothing,
/// print as `None`, copy and free nothing it holds, and compare unequal, as an error's notes were
/// lost without a word (#1843).
fn kind_of_list<'a>(state: &'a State, block: &[u64]) -> Option<&'a Rc<Element>> {
    let number = element_number(state, block)?;
    let kind = state.tables.element(number);
    if kind.is_none() && number < state.tables.elements.len() + MOST_ADDED_KINDS {
        unknown_kind(number);
    }
    kind
}

/// Stops the program: a list's kind of item, numbered `number`, is one this thread knows nothing
/// of. The fuzzer makes up blocks on purpose, and goes on.
#[cold]
#[inline(never)]
fn unknown_kind(number: usize) {
    if !super::made_up_inputs() {
        super::heap::runtime_bug(&format!(
            "a list holds items of kind {number}, which this thread knows nothing of, so it can't be read"
        ));
    }
}

/// Two lists of one kind and length swap their items, each item's words and its owner with them:
/// a launched task's `for ref` over `parallel` takes back what its ranges wrote into a copy of its
/// list, and the copy, let go of next, takes the list's old items with it. Two that differ stop the
/// program as a bug, as the ranges' writes would be lost.
pub(super) fn swap_items(state: &mut State, list: u64, other: u64) {
    let items = |state: &State, address: u64| {
        let block = state.heap.block(address)?;
        let words = element_in(state, block)?.words();
        let length = usize::try_from(*block.get(2)?).ok()?;
        let span = length.checked_mul(words)?;
        block.get(LIST_HEADER_WORDS..LIST_HEADER_WORDS.checked_add(span)?)?;
        Some((element_number(state, block)?, length, span))
    };
    let (Some(ours), Some(theirs)) = (items(state, list), items(state, other)) else {
        super::heap::runtime_bug("a `for ref` over `parallel` lost the list it writes into");
    };
    if (ours.0, ours.1) != (theirs.0, theirs.1) {
        super::heap::runtime_bug(&format!(
            "a `for ref` over `parallel` wrote {} items of kind {} for a list of {} of kind {}",
            theirs.1, theirs.0, ours.1, ours.0
        ));
    }
    // A piece at a time, through the stack: each list's words were copied out whole first, which
    // for a task's loop over 4M numbers took 64 MB more than the two lists themselves (Fable 5.2's
    // review of #2756). Both runs of items are known to be there, so no piece is left half swapped.
    let mut mine = [0_u64; SWAP_PIECE];
    let mut yours = [0_u64; SWAP_PIECE];
    let end = LIST_HEADER_WORDS + ours.2;
    let mut at = LIST_HEADER_WORDS;
    while at < end {
        let to = end.min(at + SWAP_PIECE);
        let (mine, yours) = (mine.get_mut(..to - at), yours.get_mut(..to - at));
        let (Some(mine), Some(yours)) = (mine, yours) else { break };
        if swap_piece(state, (list, other), at..to, (mine, yours)).is_none() {
            // Half a swap would leave each item in two lists with one owner.
            super::heap::runtime_bug("a `for ref` over `parallel` couldn't write back into its list");
        }
        at = to;
    }
}

/// How many words `swap_items` swaps at a time: two pieces of them, 4 KB, on the stack.
const SWAP_PIECE: usize = 256;

/// The words at `at` in two lists' blocks, swapped through `mine` and `yours`, as long as `at`.
fn swap_piece(
    state: &mut State,
    (list, other): (u64, u64),
    at: std::ops::Range<usize>,
    (mine, yours): (&mut [u64], &mut [u64]),
) -> Option<()> {
    mine.copy_from_slice(state.heap.block(list)?.get(at.clone())?);
    yours.copy_from_slice(state.heap.block(other)?.get(at.clone())?);
    state.heap.block_mut(list)?.get_mut(at.clone())?.copy_from_slice(yours);
    state.heap.block_mut(other)?.get_mut(at)?.copy_from_slice(mine);
    Some(())
}

/// The number of the kind of item a list's block holds.
pub(super) fn element_number(state: &State, block: &[u64]) -> Option<usize> {
    let at = shape_word(block)?.checked_sub(first_list_shape(state))?;
    usize::try_from(at).ok()
}

/// The shape of a list of the first kind of item: lists' shapes follow strings' and dicts'.
pub(super) fn first_list_shape(state: &State) -> u64 {
    state.tables.str_shape + 1 + super::dicts::SHAPES
}

/// The number of a kind of item and how many words one takes, worked out once by the heap where
/// it can.
fn item_words(state: &State, element: i64) -> Option<(usize, usize)> {
    let at = usize::try_from(element).ok()?;
    let words = match state.heap.item_words(at) {
        Some(words) => words,
        None => known_kind(state, at)?.words(),
    };
    Some((at, words))
}

fn element(state: &State, element: i64) -> Option<(usize, Rc<Element>)> {
    let at = usize::try_from(element).ok()?;
    Some((at, Rc::clone(known_kind(state, at)?)))
}

/// The kind of item native code numbered `number`, which it has described: one this thread knows
/// nothing of stops the program as a bug, rather than making nothing.
fn known_kind(state: &State, number: usize) -> Option<&Rc<Element>> {
    let kind = state.tables.element(number);
    if kind.is_none() {
        unknown_kind(number);
    }
    kind
}

/// Whether a list of this kind of item owns a block for each.
pub(super) fn owns_items(element: &Element) -> bool {
    matches!(
        element,
        Element::Str | Element::Boxed(_) | Element::Maybe(_) | Element::List(_) | Element::ListOf(_)
    ) && !element.is_optional_text()
}

/// Does `each` to every block items of a kind hold, laid out as `words`: an item of a word
/// that's a block's address, or the blocks an item laid out in place holds, like a struct's
/// string field. Those an item in place holds are listed in the heap's scratch words first, so
/// none is made for them.
fn each_held_block(state: &mut State, element: &Element, words: &[u64], each: fn(&mut State, u64)) {
    if owns_items(element) {
        for address in words.iter().copied().filter(|address| *address != 0) {
            each(state, address);
        }
        return;
    }
    if !super::heap::holds_blocks(element) {
        return;
    }
    // Taken while it's used: what `each` does may want scratch words of its own.
    let mut found = std::mem::take(&mut state.heap.scratch);
    found.clear();
    for item in words.chunks(element.words().max(1)) {
        super::heap::held_addresses(element, item, &mut found);
    }
    for address in found.iter().copied() {
        each(state, address);
    }
    state.heap.keep_scratch(found);
}

/// One more owner for each block a list of this kind of item holds, for a new list that
/// holds them too.
fn retain_items(state: &mut State, element: &Element, words: &[u64]) {
    each_held_block(state, element, words, super::heap::retain);
}

/// Gives up the owner a list held of each block its items, laid out as `words`, hold.
fn release_items(state: &mut State, element: &Element, words: &[u64]) {
    each_held_block(state, element, words, release);
}

/// A block owned once holding `count` items laid out as the words `items`, with room for at least
/// `room`. The count is given, not worked out from the words: an item of no words, as a struct
/// with no fields, takes none, so any number of them are no words at all (#2911). The room past the
/// items holds anything at all, as it does once a list is cleared.
fn build(
    state: &mut State,
    at: usize,
    stride: usize,
    (items, count): (&[u64], usize),
    room: usize,
) -> Box<[u64]> {
    let room = room.max(count).max(MIN_ROOM);
    let words = super::heap::words_for(LIST_HEADER_WORDS, room, stride);
    let header = header(state, at, count, room);
    state.heap.fresh_with_room(words, &header, items)
}

/// A block owned once holding the items of `list` at the places `kept`, each held once more, with
/// room for at least `room`. `kind` is the kind of item and its number. The items go straight from
/// the one block to the other: gathered on the way, a long list's took as long again, and as much
/// memory.
fn copy_of(
    state: &mut State,
    list: u64,
    (element, at): (&Element, usize),
    kept: std::ops::Range<usize>,
    room: usize,
) -> Option<Box<[u64]>> {
    let stride = element.words();
    let mut copy = build(state, at, stride, (&[], 0), room.max(kept.len()));
    let from = items(state.heap.block(list)?, stride).get(kept.start * stride..kept.end * stride)?;
    let into = copy.get_mut(LIST_HEADER_WORDS..LIST_HEADER_WORDS + from.len())?;
    into.copy_from_slice(from);
    retain_items(state, element, into);
    // Counted by the places: items of no words are still items (#2911).
    *copy.get_mut(2)? = u64::try_from(kept.len()).ok()?;
    Some(copy)
}

/// A block owned once holding `count` items that are all zero, for the caller to fill.
fn build_zeroed(state: &mut State, at: usize, stride: usize, count: usize) -> Box<[u64]> {
    let room = count.max(MIN_ROOM);
    let header = header(state, at, count, room);
    let words = super::heap::words_for(LIST_HEADER_WORDS, room, stride);
    let mut block = state.heap.fresh_written(words, LIST_HEADER_WORDS);
    if let Some(start) = block.first_chunk_mut() {
        *start = header;
    }
    block
}

/// The header of a list's block with one owner.
fn header(state: &State, at: usize, count: usize, room: usize) -> [u64; LIST_HEADER_WORDS] {
    let number = |n: usize| u64::try_from(n).unwrap_or(0);
    [1, shape(state, at), number(count), number(room)]
}

/// The words of a list block's items in use.
pub(super) fn items(block: &[u64], stride: usize) -> &[u64] {
    block.get(LIST_HEADER_WORDS..LIST_HEADER_WORDS + count_of(block) * stride).unwrap_or_default()
}

/// How many items a list block holds, from its own count: never its items' words over their
/// stride, which for items of no words is nothing over nothing (#2911).
pub(super) fn count_of(block: &[u64]) -> usize {
    block.get(2).and_then(|n| usize::try_from(*n).ok()).unwrap_or(0)
}

/// A new list owned once of `count` items of a kind, all zero, for native code to fill.
pub extern "C" fn new(element: i64, count: i64) -> i64 {
    super::made_with("fennec_list_new", |state| {
        let Some((at, stride)) = item_words(state, element) else { return 0 };
        let count = usize::try_from(count).unwrap_or(0);
        let block = build_zeroed(state, at, stride, count);
        state.heap.insert(block)
    })
}

/// `fennec_list_constant(element, count)`: a list of `count` items of a kind, all zero, for native
/// code to fill once with a constant's items, as `embed_folder`'s paths and files (#2429). It lives
/// for the whole run on the thread that asks: native code keeps one per thread and never lets it
/// go, so no task's end may take it away, and its count keeps anything from changing it in place.
pub extern "C" fn constant(element: i64, count: i64) -> i64 {
    super::made_with("fennec_list_constant", |state| {
        let Some((at, stride)) = item_words(state, element) else { return 0 };
        let count = usize::try_from(count).unwrap_or(0);
        let mut block = build_zeroed(state, at, stride, count);
        if let Some(owners) = block.first_mut() {
            *owners = super::heap::NEVER_FREED_COUNT;
        }
        let address = i64::try_from(block.as_ptr().addr()).unwrap_or(0);
        state.heap.adopt(&mut vec![block]);
        address
    })
}

/// A new empty list owned once, with room for `room` items, for a loop that knows about how
/// many it will add. A long list's memory isn't touched until it's used.
pub extern "C" fn with_room(element: i64, room: i64) -> i64 {
    super::made_with("fennec_list_with_room", |state| {
        let Some((at, stride)) = item_words(state, element) else { return 0 };
        let room = usize::try_from(room).unwrap_or(0);
        let block = build(state, at, stride, (&[], 0), room);
        state.heap.insert(block)
    })
}

/// The items of the lists in `kept`, a `list[list[T]?]`, in order in a new list owned once, whose
/// kind of item is numbered `element`: what the ranges of a `[x for x in parallel(xs) if x > 0]`
/// each kept. The items of a list only `kept` holds move, which leaves it empty.
pub extern "C" fn joined(kept: i64, element: i64) -> i64 {
    super::made_with("fennec_list_joined", |state| {
        let Some((at, stride)) = item_words(state, element) else { return 0 };
        // A position with nothing holds a 0, and one with a list a 1 and then the list.
        let kept = u64::try_from(kept).ok().and_then(|kept| state.heap.block(kept)).unwrap_or_default();
        let kept: Vec<u64> = items(kept, 2)
            .as_chunks()
            .0
            .iter()
            .filter(|[some, _]| *some != 0)
            .map(|[_, list]| *list)
            .collect();
        let total = kept.iter().map(|list| state.heap.block(*list).map_or(0, count_of)).sum();
        let mut joined = build(state, at, stride, (&[], 0), total);
        let mut to = LIST_HEADER_WORDS;
        for list in kept {
            let Some(block) = state.heap.block(list) else { continue };
            let (from, alone) = (items(block, stride), state.heap.is_alone(list, block));
            let Some(into) = joined.get_mut(to..to + from.len()) else { continue };
            into.copy_from_slice(from);
            to += into.len();
            if !alone {
                let Some(element) = element_of(state, block) else { continue };
                retain_items(state, &element, into);
            } else if let Some(length) = state.heap.block_mut(list).and_then(|block| block.get_mut(2)) {
                *length = 0;
            }
        }
        if let Some(length) = joined.get_mut(2) {
            *length = u64::try_from(total).unwrap_or(0);
        }
        state.heap.insert(joined)
    })
}

/// Takes over a list's owner and gives back one with a zeroed item more on the end, for
/// native code to fill: the same block when it had one owner and room, or else a copy
/// with room to double.
pub extern "C" fn grow(list: i64) -> i64 {
    super::made_with("fennec_list_grow", |state| with_one_more(state, list).unwrap_or(list))
}

/// What `fennec_list_grow` does, for a list the runtime adds to itself: takes over the list's
/// owner and gives back one with a zeroed item more on the end. That's the same block when it had
/// one owner and room, a list a lock's log marked changed where it is with the append noted for a
/// crash to undo, and otherwise a copy with room to double.
pub(super) fn with_one_more(state: &mut State, list: i64) -> Option<i64> {
    marked_append(state, list, 1).or_else(|| grow_in(state, list, 1))
}

/// Takes over a list's owner and gives back a block only that owner holds, copying the
/// list if anything else shares it.
pub extern "C" fn unshare(list: i64) -> i64 {
    super::made_with("fennec_list_unshare", |state| grow_in(state, list, 0).unwrap_or(list))
}

fn grow_in(state: &mut State, list: i64, more: usize) -> Option<i64> {
    grow_to(state, list, more, 0)
}

/// `grow_in`, with room for at least `least` items afterwards. Where that's more than it has, it
/// has at least twice the room it had, as Rust's `Vec::reserve` gives: made exactly as big as asked
/// for each time, a list told of a few more before each few it takes would be moved whole each time.
fn grow_to(state: &mut State, list: i64, more: usize, least: usize) -> Option<i64> {
    let address = u64::try_from(list).ok()?;
    let Some(block) = state.heap.block(address) else {
        // A list native code changes that this thread can't find is a bug: going on as if it were
        // changed would drop what was added, as a task once did with a constant it couldn't see.
        // The fuzzer hands made-up addresses on purpose, and goes on.
        if address != 0 && !super::made_up_inputs() {
            super::heap::runtime_bug("a list native code changed isn't one this thread can find");
        }
        return None;
    };
    let at =
        usize::try_from(shape_word(block)?.checked_sub(state.tables.str_shape + 1 + super::dicts::SHAPES)?)
            .ok()?;
    let (_, stride) = item_words(state, i64::try_from(at).ok()?)?;
    let count = usize::try_from(*block.get(2)?).ok()?;
    let room = usize::try_from(*block.get(3)?).ok()?;
    let shared = !state.heap.is_alone(address, block);
    let least = if least > room && !shared { least.max(room.saturating_mul(2)) } else { least };
    let wanted = if count + more > room { grown_room(count, more) } else { room }.max(least);
    let address = if shared {
        let element = element_of(state, block)?;
        // An empty list shared, as the empty constant a list can start as is, is made anew with
        // the room wanted: there's nothing to copy, so no copy is counted.
        if count * stride > 0 {
            state.heap.copied(count * stride);
        }
        let grown = copy_of(state, address, (element.as_ref(), at), 0..count, wanted)?;
        release(state, address);
        u64::try_from(state.heap.insert(grown)).ok()?
    } else if wanted > room {
        // Its own block: taken out first, its items move straight across with no copy on the way.
        let old = state.heap.take_out(address)?;
        let grown = build(state, at, stride, (items(&old, stride), count), wanted);
        state.heap.recycle(old);
        u64::try_from(state.heap.insert(grown)).ok()?
    } else {
        address
    };
    if more > 0 {
        let block = state.heap.block_mut(address)?;
        let start = LIST_HEADER_WORDS + count * stride;
        block.get_mut(start..start + more * stride)?.fill(0);
        *block.get_mut(2)? = u64::try_from(count + more).ok()?;
    }
    i64::try_from(address).ok()
}

/// A number word as a `u64` that orders the same way: floats in the order floats have, with those
/// that are equal as one, ints and bools with their top bit turned over, and a `u64` as it is.
fn sort_word(word: u64, kind: i64) -> u64 {
    if kind == SORT_U64S {
        return word;
    }
    if kind != SORT_FLOATS {
        return word ^ (1 << 63);
    }
    let key = crate::value::float_key(f64::from_bits(word));
    key ^ ((key.cast_signed() >> 63).cast_unsigned() >> 1) ^ (1 << 63)
}

/// The places of `keys` in sorted order. Each key's place breaks ties, which keeps the sort
/// stable.
fn sorted_places(state: &State, keys: &[u64], kind: i64) -> Vec<usize> {
    if kind == SORT_STRINGS {
        // Words read big end first order the same as the bytes in them, and the shorter of
        // two that match so far has zeros left, so its length settles it.
        let text = |key: &u64| {
            let block = state.heap.block(*key).unwrap_or_default();
            let length = block.get(2).copied().unwrap_or(0);
            let words = usize::try_from(length).unwrap_or(0).div_ceil(8);
            (block.get(TEXT_HEADER_WORDS..TEXT_HEADER_WORDS + words).unwrap_or_default(), length)
        };
        return text_places(keys.iter().enumerate().map(|(place, key)| {
            let (words, length) = text(key);
            (words, length, place)
        }));
    }
    numbers::places_in_order(keys.iter().map(|key| sort_word(*key, kind)))
}

/// A new list owned once of a list's items in the order of `keys`, one for each.
fn in_order(state: &mut State, list: u64, keys: &[u64], kind: i64) -> Option<i64> {
    let places = sorted_places(state, keys, kind);
    in_places(state, list, &places)
}

/// A new list owned once of a list's items, taken from these places in turn.
fn in_places(state: &mut State, list: u64, places: &[usize]) -> Option<i64> {
    let block = state.heap.block(list)?;
    let element = element_of(state, block)?;
    let at =
        usize::try_from(shape_word(block)?.checked_sub(state.tables.str_shape + 1 + super::dicts::SHAPES)?)
            .ok()?;
    let stride = element.words();
    let old = items(block, stride);
    let mut words = Vec::with_capacity(old.len());
    if stride == 1 {
        words.extend(places.iter().filter_map(|place| old.get(*place)));
    } else {
        for place in places {
            words.extend_from_slice(old.get(place * stride..(place + 1) * stride)?);
        }
    }
    retain_items(state, &element, &words);
    let block = build(state, at, stride, (&words, places.len()), 0);
    Some(state.heap.insert(block))
}

/// A new list owned once of a list of ints, bools or `u64`s in order, sorted as words. Ints that sort
/// the same are the same int, so this needn't be stable, and nothing is gathered. Floats
/// aren't sorted this way: floats that are equal can differ, like `0.0` and `-0.0`, so only
/// a stable sort keeps their order from depending on how they're sorted.
fn sorted_ints(state: &mut State, list: u64, kind: i64) -> Option<i64> {
    let block = state.heap.block(list)?;
    let element = element_in(state, block)?;
    if element.words() != 1 || owns_items(element) {
        return None;
    }
    let at =
        usize::try_from(shape_word(block)?.checked_sub(state.tables.str_shape + 1 + super::dicts::SHAPES)?)
            .ok()?;
    // Turning the top bit over puts an int in order and, turned again, back as it was.
    let numbers = numbers::in_order(items(block, 1).iter().map(|word| sort_word(*word, kind)).collect());
    let numbers: Vec<u64> = numbers.into_iter().map(|word| sort_word(word, kind)).collect();
    let block = build(state, at, 1, (&numbers, numbers.len()), 0);
    Some(state.heap.insert(block))
}

/// The places of texts, each its words, which are zero after its end, its length and its
/// place, in sorted order. Words read big end first order the same as the bytes in them, and
/// the shorter of two that match so far has zeros left, so its length settles it; the place
/// breaks ties, which keeps the sort stable. Each first word is kept beside the rest, already
/// turned round, as it settles most comparisons.
fn text_places<'a>(texts: impl Iterator<Item = (&'a [u64], u64, usize)>) -> Vec<usize> {
    let mut order: Vec<(u64, &[u64], u64, usize)> = texts
        .map(|(words, length, place)| {
            let (first, rest) = words.split_first().map_or((0, words), |(first, rest)| (*first, rest));
            (first.swap_bytes(), rest, length, place)
        })
        .collect();
    order.sort_unstable_by(|a, b| {
        a.0.cmp(&b.0).then_with(|| {
            let [mine, theirs] = [a, b].map(|text| text.1.iter().map(|word| word.swap_bytes()));
            mine.cmp(theirs).then(a.2.cmp(&b.2)).then(a.3.cmp(&b.3))
        })
    });
    order.into_iter().map(|(.., place)| place).collect()
}

/// A new list owned once of a list of numbers' or strings' items in order.
pub extern "C" fn sorted(list: i64, kind: i64) -> i64 {
    super::made_with("fennec_list_sorted", |state| {
        let list = u64::try_from(list).unwrap_or(0);
        if (kind == SORT_INTS || kind == SORT_U64S)
            && let Some(sorted) = sorted_ints(state, list, kind)
        {
            return sorted;
        }
        if let Some(sorted) = sorted_texts(state, list) {
            return sorted;
        }
        let keys = state.heap.block(list).map(|block| items(block, 1).to_vec()).unwrap_or_default();
        in_order(state, list, &keys, kind).unwrap_or(0)
    })
}

/// A new list owned once of a list of strings' headers in order, kept stable, when it is one.
fn sorted_texts(state: &mut State, list: u64) -> Option<i64> {
    let block = state.heap.block(list)?;
    if element_in(state, block) != Some(&Element::Text) {
        return None;
    }
    let element = element_of(state, block)?;
    let at =
        usize::try_from(shape_word(block)?.checked_sub(state.tables.str_shape + 1 + super::dicts::SHAPES)?)
            .ok()?;
    let headers = items(block, 3).to_vec();
    let order = text_order(state, &headers);
    let words: Vec<u64> = order
        .iter()
        .flat_map(|place| headers.get(place * 3..place * 3 + 3).unwrap_or_default())
        .copied()
        .collect();
    retain_items(state, &element, &words);
    let block = build(state, at, 3, (&words, words.len() / 3), 0);
    Some(state.heap.insert(block))
}

/// The places of strings held as headers, three words each, in the order of their text, kept
/// stable.
fn text_order(state: &State, headers: &[u64]) -> Vec<usize> {
    // An inline string's words with byte 23 cleared are zero after its end, as a block's are.
    let cleared: Vec<[u64; 3]> =
        headers.as_chunks::<3>().0.iter().map(|&[a, b, c]| [a, b, c & (u64::MAX >> 8)]).collect();
    let texts =
        headers.as_chunks::<3>().0.iter().zip(&cleared).enumerate().map(|(place, (header, inline))| {
            let [.., tag_word] = *header;
            let (words, length): (&[u64], u64) = if let Some(address) = super::text::block_of(header) {
                let block = state.heap.block(address).unwrap_or_default();
                (block.get(TEXT_HEADER_WORDS..).unwrap_or_default(), block.get(2).copied().unwrap_or(0))
            } else {
                (inline, (tag_word >> 56) & 0x7f)
            };
            let used = usize::try_from(length).unwrap_or(0).div_ceil(8);
            (words.get(..used).unwrap_or_default(), length, place)
        });
    text_places(texts)
}

/// A new list owned once holding these words, one an item, of a kind of item by its number.
pub(super) fn list_of_words(state: &mut State, element: i64, words: &[u64]) -> i64 {
    let Some((at, _)) = self::element(state, element) else { return 0 };
    let block = build(state, at, 1, (words, words.len()), 0);
    state.heap.insert(block)
}

/// A new list owned once of new strings, with the number of the kind of item it has.
pub(super) fn list_of_strings(state: &mut State, element: i64, strings: &[&str]) -> i64 {
    if self::element(state, element).is_some_and(|(_, element)| *element == Element::Text) {
        let words: Vec<u64> = strings.iter().flat_map(|text| super::text::header(state, text)).collect();
        let Some((at, _)) = self::element(state, element) else { return 0 };
        let block = build(state, at, 3, (&words, words.len() / 3), 0);
        return state.heap.insert(block);
    }
    let words: Vec<u64> =
        strings.iter().filter_map(|text| u64::try_from(text_address(state, text)).ok()).collect();
    list_of_words(state, element, &words)
}

/// The places `0..count` in the order `compare` puts them, keeping equal ones in order. A program's
/// comparison can disagree with itself, or stop answering when it fails, so this mustn't rely on it
/// being a total order.
fn sorted_order(count: usize, compare: impl FnMut(usize, usize) -> std::cmp::Ordering) -> Vec<usize> {
    let mut compare = compare;
    let mut order: Vec<usize> = (0..count).collect();
    let mut merged = Vec::with_capacity(count);
    // Bottom-up merges of runs twice as long each time: each step only asks which of two goes
    // first, so whatever the answers, every place comes out once.
    let mut width = 1;
    while width < count {
        merged.clear();
        for start in (0..count).step_by(2 * width) {
            let middle = (start + width).min(count);
            let end = (start + 2 * width).min(count);
            let (mut left, mut right) = (start, middle);
            while left < middle && right < end {
                let (Some(&a), Some(&b)) = (order.get(left), order.get(right)) else { break };
                if compare(b, a) == std::cmp::Ordering::Less {
                    merged.push(b);
                    right += 1;
                } else {
                    merged.push(a);
                    left += 1;
                }
            }
            merged.extend(order.get(left..middle).unwrap_or_default());
            merged.extend(order.get(right..end).unwrap_or_default());
        }
        std::mem::swap(&mut order, &mut merged);
        width *= 2;
    }
    order
}

/// A new list owned once of a list's items in the order `compare` puts them, which stays stable.
/// `compare` takes the addresses of two items and gives a negative, zero or positive number. It
/// runs with nothing here borrowed, so it can call back in. Once it has failed it's not asked
/// again, and the list comes back in whatever order it had reached.
pub extern "C" fn sorted_with(list: i64, compare: extern "C" fn(i64, i64) -> i64) -> i64 {
    let Some((copy, base, stride, count)) = with(|state| copied_for_sorting(state, list)) else {
        return 0;
    };
    let address = |place: usize| i64::try_from(base + place * stride * 8).unwrap_or(0);
    let order = sorted_order(count, |a, b| {
        if super::failed() {
            return std::cmp::Ordering::Equal;
        }
        compare(address(a), address(b)).cmp(&0)
    });
    with(|state| {
        let Some(block) = state.heap.block_mut(copy) else { return };
        let Some(words) = block.get_mut(LIST_HEADER_WORDS..) else { return };
        let old: Vec<u64> = words.to_vec();
        for (to, from) in order.iter().enumerate() {
            let source = old.get(from * stride..(from + 1) * stride).unwrap_or_default();
            if let Some(target) = words.get_mut(to * stride..(to + 1) * stride) {
                target.copy_from_slice(source);
            }
        }
    });
    i64::try_from(copy).unwrap_or(0)
}

/// A new list owned once holding a list's items, with where its items start, how many words
/// each takes, and how many there are.
fn copied_for_sorting(state: &mut State, list: i64) -> Option<(u64, usize, usize, usize)> {
    let list = u64::try_from(list).ok()?;
    let block = state.heap.block(list)?;
    let element = element_of(state, block)?;
    let first = state.tables.str_shape + 1 + super::dicts::SHAPES;
    let at = usize::try_from(shape_word(block)?.checked_sub(first)?).ok()?;
    // Counted by the block: items of no words, as structs with no fields, are still items (#2911).
    let (stride, count) = (element.words(), count_of(block));
    let block = copy_of(state, list, (element.as_ref(), at), 0..count, 0)?;
    let copy = state.heap.insert(block);
    let copy = u64::try_from(copy).ok()?;
    let start = state.heap.block(copy)?.get(LIST_HEADER_WORDS..)?.as_ptr().addr();
    Some((copy, start, stride, count))
}

/// A new list owned once of a list's items in the order of their keys, a list as long as it, by
/// a function comparing two keys by their addresses, as when keys are tuples.
pub extern "C" fn sorted_by_keys_with(list: i64, keys: i64, compare: extern "C" fn(i64, i64) -> i64) -> i64 {
    let Some((copy, base, stride, count)) = with(|state| copied_for_sorting(state, keys)) else {
        return 0;
    };
    let address = |place: usize| i64::try_from(base + place * stride * 8).unwrap_or(0);
    let mut places: Vec<usize> = (0..count).collect();
    places.sort_by(|a, b| {
        if super::failed() {
            return std::cmp::Ordering::Equal;
        }
        compare(address(*a), address(*b)).cmp(&0)
    });
    with(|state| {
        release(state, copy);
        in_places(state, u64::try_from(list).unwrap_or(0), &places).unwrap_or(0)
    })
}

/// A new list owned once of a list's items in the order of their keys, a list as long as it.
/// Items with the same key stay in the order they were in.
pub extern "C" fn sorted_by(list: i64, keys: i64, kind: i64) -> i64 {
    super::made_with("fennec_list_sorted_by", |state| {
        let list = u64::try_from(list).unwrap_or(0);
        let keys = u64::try_from(keys).ok().and_then(|keys| state.heap.block(keys)).unwrap_or_default();
        // Strings' keys held as headers, three words each, ordered by their text.
        if element_in(state, keys) == Some(&Element::Text) {
            let places = text_order(state, items(keys, 3));
            return in_places(state, list, &places).unwrap_or(0);
        }
        let keys = items(keys, 1).to_vec();
        in_order(state, list, &keys, kind).unwrap_or(0)
    })
}

/// `list.sort()`: puts a list only its caller holds in the order `sorted` would give, where its
/// items lie. Each item's owners go with it, so nothing is counted, where a sorted copy counts every
/// item it holds twice: once for the copy, and once as the list it replaces is let go of.
pub extern "C" fn sort(list: i64, kind: i64) {
    with(|state| {
        let list = u64::try_from(list).unwrap_or(0);
        let Some(block) = state.heap.block(list) else { return };
        let places = if element_in(state, block) == Some(&Element::Text) {
            text_order(state, items(block, 3))
        } else {
            sorted_places(state, items(block, 1), kind)
        };
        moved_to(state, list, &places);
    });
}

/// `list.sort(key=f)`: as `sort`, in the order of `keys`, a list as long as it.
pub extern "C" fn sort_by(list: i64, keys: i64, kind: i64) {
    with(|state| {
        let list = u64::try_from(list).unwrap_or(0);
        let keys = u64::try_from(keys).ok().and_then(|keys| state.heap.block(keys)).unwrap_or_default();
        let places = if element_in(state, keys) == Some(&Element::Text) {
            text_order(state, items(keys, 3))
        } else {
            sorted_places(state, items(keys, 1), kind)
        };
        moved_to(state, list, &places);
    });
}

/// `list.sort()` of tuples: as `sort`, by a function comparing two items by their addresses, as
/// `sorted_with` does. The items don't move until every comparison is made, and none is asked
/// for once one has failed.
pub extern "C" fn sort_with(list: i64, compare: extern "C" fn(i64, i64) -> i64) {
    let Some((base, stride, count)) = with(|state| item_places(state, list)) else { return };
    let address = |place: usize| i64::try_from(base + place * stride * 8).unwrap_or(0);
    let order = sorted_order(count, |a, b| {
        if super::failed() {
            return std::cmp::Ordering::Equal;
        }
        compare(address(a), address(b)).cmp(&0)
    });
    with(|state| moved_to(state, u64::try_from(list).unwrap_or(0), &order));
}

/// `list.sort(key=f)` where the keys are tuples: as `sort_with`, comparing the keys, a list as
/// long as it, and putting its items in their keys' order.
pub extern "C" fn sort_by_keys_with(list: i64, keys: i64, compare: extern "C" fn(i64, i64) -> i64) {
    let Some((base, stride, count)) = with(|state| item_places(state, keys)) else { return };
    let address = |place: usize| i64::try_from(base + place * stride * 8).unwrap_or(0);
    let mut places: Vec<usize> = (0..count).collect();
    places.sort_by(|a, b| {
        if super::failed() {
            return std::cmp::Ordering::Equal;
        }
        compare(address(*a), address(*b)).cmp(&0)
    });
    with(|state| moved_to(state, u64::try_from(list).unwrap_or(0), &places));
}

/// `list.reverse()`: a list only its caller holds, its items turned end for end where they lie.
pub extern "C" fn reverse(list: i64) {
    with(|state| {
        let list = u64::try_from(list).unwrap_or(0);
        let Some(block) = state.heap.block(list) else { return };
        if !state.heap.is_alone(list, block) {
            super::heap::runtime_bug("a list reversed where it lies has another owner");
        }
        let Some(stride) = element_in(state, block).map(Element::words).filter(|stride| *stride > 0) else {
            return;
        };
        let count = usize::try_from(block.get(2).copied().unwrap_or(0)).unwrap_or(0);
        let Some(words) = state.heap.block_mut(list).and_then(|block| block.get_mut(LIST_HEADER_WORDS..))
        else {
            return;
        };
        let Some(items) = words.get_mut(..count * stride) else { return };
        // Items of one word, as most are, many at a time.
        if stride == 1 {
            items.reverse();
            return;
        }
        // The first half's items swap with the second half's, from the outside in.
        let (front, back) = items.split_at_mut(count / 2 * stride);
        let back = back.get_mut(count % 2 * stride..).unwrap_or_default();
        for (first, last) in front.chunks_exact_mut(stride).zip(back.chunks_exact_mut(stride).rev()) {
            first.swap_with_slice(last);
        }
    });
}

/// Where a list's items start, how many words apart they are, and how many there are.
fn item_places(state: &State, list: i64) -> Option<(usize, usize, usize)> {
    let block = state.heap.block(u64::try_from(list).ok()?)?;
    let stride = element_in(state, block)?.words();
    Some((items(block, stride).as_ptr().addr(), stride, count_of(block)))
}

/// Puts the items of a list only its caller holds in the order of `places`, where they lie. What
/// each holds moves with it, so no owner is gained or lost.
fn moved_to(state: &mut State, list: u64, places: &[usize]) {
    let Some(block) = state.heap.block(list) else { return };
    if !state.heap.is_alone(list, block) {
        super::heap::runtime_bug("a list sorted where it lies has another owner");
    }
    let Some(stride) = element_in(state, block).map(Element::words).filter(|stride| *stride > 0) else {
        return;
    };
    let Some(words) = state.heap.block_mut(list).and_then(|block| block.get_mut(LIST_HEADER_WORDS..)) else {
        return;
    };
    let old: Vec<u64> = words.get(..places.len() * stride).unwrap_or_default().to_vec();
    for (to, from) in places.iter().enumerate() {
        let (Some(source), Some(target)) =
            (old.get(from * stride..(from + 1) * stride), words.get_mut(to * stride..(to + 1) * stride))
        else {
            return;
        };
        target.copy_from_slice(source);
    }
}

/// A list's block as a `Value`: a packed list.
pub(super) fn read(state: &State, block: &[u64]) -> Value {
    let Some(element) = element_of(state, block) else { return Value::None };
    let words = items(block, element.words()).to_vec();
    if owns_items(&element) {
        return Value::list(words.iter().map(|word| read_block(state, *word)).collect());
    }
    // An item with no fields takes no words, so it's the list's length that counts them.
    if !super::heap::packable(&element) || element.words() == 0 {
        let count = block.get(2).and_then(|n| usize::try_from(*n).ok()).unwrap_or(0);
        return super::heap::read_items(state, &element, &words, count);
    }
    Value::Packed(Rc::new(Packed::new(element, words)))
}

/// Writes a list as it shows.
pub(super) fn shown(state: &State, block: &[u64], out: &mut Written) {
    out.push('[');
    if let Some(element) = element_of(state, block) {
        let words = items(block, element.words());
        // An item with no fields takes no words, so it's the list's length that counts them.
        let count = block.get(2).and_then(|n| usize::try_from(*n).ok()).unwrap_or(0);
        super::heap::shown::items(state, &element, &mut words.iter(), count, out);
    }
    out.push(']');
}

/// Writes the items of a `Table` whose slots are still in use: those whose tag in the list
/// `slots` isn't 0 (#2424).
pub(super) fn shown_where_used(state: &State, held: u64, slots: u64, out: &mut Written) {
    let (Some(block), Some(numbers)) = (state.heap.block(held), state.heap.block(slots)) else {
        return;
    };
    let Some(element) = element_of(state, block) else { return };
    let mut words = items(block, element.words()).iter();
    let mut first = true;
    for tag in items(numbers, 1) {
        let in_use = *tag != 0;
        if in_use && !first {
            out.push_str(", ");
        }
        if in_use {
            super::heap::shown::item(state, &element, &mut words, out);
            first = false;
        } else {
            (&mut words).take(element.words()).for_each(drop);
        }
    }
}

/// A new list owned once with a temporary's items. Fails when the temporary isn't a list of the
/// kind of item expected.
pub extern "C" fn from_value(value: i64, element: i64, start: i64, end: i64) -> i64 {
    attempt(|state: &mut State| {
        let wrong = |value: &Value| {
            Diagnostic::new(
                format!("expected a list here, but this is a {}", value.type_name()),
                span(start, end),
            )
        };
        let wanted = self::element(state, element).map(|(_, element)| element);
        let fits = |state: &State, block: &[u64]| element_of(state, block) == wanted;
        if let Some(address) = super::heap::lent_block(state, value, fits) {
            return Ok(address);
        }
        let value = state.expanded(state.raw(value));
        let (at, element) = self::element(state, element).ok_or_else(|| wrong(&value))?;
        // Items that are or hold blocks are written by the runtime, which makes those blocks, and
        // so are items of no words, which aren't packed.
        if owns_items(&element) || !super::heap::packable(&element) || element.words() == 0 {
            let Value::List(items) = value.clone().unpacked() else { return Err(wrong(&value)) };
            let mut words = Vec::with_capacity(items.len() * element.words());
            for item in items.iter() {
                write(state, &element, item, &mut words).ok_or_else(|| wrong(&value))?;
            }
            let block = build(state, at, element.words(), (&words, items.len()), 0);
            return Ok(state.heap.insert(block));
        }
        let packed = match &value {
            Value::Packed(packed) if packed.element == element => Rc::clone(packed),
            Value::List(items) => Rc::new(Packed::pack(&element, items).ok_or_else(|| wrong(&value))?),
            _ => return Err(wrong(&value)),
        };
        let count = packed.words.len() / packed.stride;
        let block = build(state, at, packed.stride, (&packed.words, count), 0);
        Ok(state.heap.insert(block))
    })
}

/// Empties a list only one owner holds, letting go of what it held.
///
/// A list whose items hold no blocks, like a `list[int]`, only has its length set to 0, on one
/// look at its block: what it held stays in its room, which nothing reads past the length, and
/// growing into that room zeroes each item it adds. Looking it up twice and zeroing the room was
/// most of what `cell.clear()` cost `game_tick`, where Rust's `Vec::clear` sets the length.
/// A list whose items hold blocks lets go of them and has its room zeroed, as before.
pub extern "C" fn clear(list: i64) {
    with(|state| {
        let address = u64::try_from(list).unwrap_or(0);
        let first = first_list_shape(state);
        let State { heap, tables, .. } = &mut *state;
        let Some(block) = heap.block_mut(address) else { return };
        let plain = shape_word(block)
            .and_then(|shape| usize::try_from(shape.checked_sub(first)?).ok())
            .and_then(|number| tables.element(number))
            .is_some_and(|element| !super::heap::holds_blocks(element));
        if plain {
            if let Some(length) = block.get_mut(2) {
                *length = 0;
            }
            return;
        }
        let Some(block) = state.heap.block(address) else { return };
        let Some(element) = element_of(state, block) else { return };
        let stride = element.words();
        let used = items(block, stride).len();
        // Items that hold nothing, like ints, have nothing to let go of, so they aren't copied out
        // to be: the words are only zeroed, as a list's room is kept.
        if super::heap::holds_blocks(&element) {
            let old = items(block, stride).to_vec();
            release_items(state, &element, &old);
        }
        if let Some(block) = state.heap.block_mut(address) {
            block.get_mut(LIST_HEADER_WORDS..LIST_HEADER_WORDS + used).unwrap_or_default().fill(0);
            if let Some(length) = block.get_mut(2) {
                *length = 0;
            }
        }
    });
}

/// Moves the items after `at`, a place in words past the header, one place down, and gives up
/// the list's owner of the item that was there, if it has one. The list has one owner.
///
/// Nothing changes unless `at` is where one of the list's items starts. A place in the header, as
/// an item's address before the list's gives, would move the header's own words and zero its
/// length; one partway into an item would let go of a word of one item and a word of the next as
/// if they were one.
fn close_up(state: &mut State, address: u64, at: usize) -> Option<()> {
    let block = state.heap.block(address)?;
    let element = element_of(state, block)?;
    let stride = element.words();
    if stride == 0 {
        // Items of no words, as structs with no fields, all start at the header's end, and hold
        // nothing to let go of: one is taken by the count alone. Asking where in an item a place
        // of no words falls failed, so none was taken, and a failed lock's insert stayed (#2911).
        let length = state.heap.block_mut(address)?.get_mut(2)?;
        if at != LIST_HEADER_WORDS {
            return None;
        }
        *length = length.checked_sub(1)?;
        return Some(());
    }
    let end = LIST_HEADER_WORDS + items(block, stride).len();
    if at.checked_sub(LIST_HEADER_WORDS)?.checked_rem(stride)? != 0 || at.checked_add(stride)? > end {
        return None;
    }
    let removed = block.get(at..at + stride)?.to_vec();
    let block = state.heap.block_mut(address)?;
    block.get_mut(at..end)?.copy_within(stride.., 0);
    block.get_mut(end - stride..end)?.fill(0);
    let length = block.get_mut(2)?;
    *length = length.checked_sub(1)?;
    release_items(state, &element, &removed);
    Some(())
}

/// Takes over a list's owner and gives back a list only that owner holds with a zeroed item at
/// `at`, for native code to fill. A negative place counts from the end, as `[]`, `get`, `pop(at)`
/// and `swap` do: `-1` goes before the last item. Fails for a place that isn't in the list or just
/// past its end.
pub extern "C" fn insert(list: i64, at: i64, start: i64, end: i64) -> i64 {
    insert_into(list, at, (start, end))
}

/// Where `insert` puts an item asked for at `at` in a list `length` long: from the front, or from
/// the end when it's negative, as `[]` counts. `None` for one before the front or past the end.
fn inserting_at(at: i64, length: u64) -> Option<u64> {
    let place = if at < 0 { i64::try_from(length).ok()?.checked_add(at)? } else { at };
    u64::try_from(place).ok().filter(|place| *place <= length)
}

/// `insert`, failing when `at` is outside the list.
fn insert_into(list: i64, at: i64, (start, end): (i64, i64)) -> i64 {
    attempt(|state: &mut State| {
        let block = u64::try_from(list).ok().and_then(|list| state.heap.block(list));
        let length = block.and_then(|block| block.get(2)).copied().unwrap_or(0);
        let place = inserting_at(at, length);
        let Some(place) = place.and_then(|place| usize::try_from(place).ok()) else {
            let message = format!("can't insert at {at} in a list of length {length}");
            return Err(Diagnostic::new(message, span(start, end)));
        };
        // A marked list is changed where it is, a crash taking the item out again, rather than copied.
        let grown = marked_insert(state, list, place).or_else(|| grow_in(state, list, 1)).unwrap_or(list);
        let address = u64::try_from(grown).unwrap_or(0);
        let stride =
            state.heap.block(address).and_then(|block| element_of(state, block)).map_or(1, |e| e.words());
        if let Some(block) = state.heap.block_mut(address) {
            let from = LIST_HEADER_WORDS + place * stride;
            let to = LIST_HEADER_WORDS + (usize::try_from(length).unwrap_or(0) + 1) * stride;
            // What native code passes always has this much room; anything else is left alone.
            let moved = block.get_mut(from..to).filter(|moved| moved.len() >= stride).unwrap_or_default();
            if !moved.is_empty() {
                moved.copy_within(..moved.len() - stride, stride);
                moved.get_mut(..stride).unwrap_or_default().fill(0);
            }
        }
        Ok(grown)
    })
}

/// Whether an item of a word equals a word.
fn same_item(state: &State, element: &Element, item: u64, word: u64) -> bool {
    match element {
        Element::Float | Element::F32 => {
            crate::value::floats_same(f64::from_bits(item), f64::from_bits(word))
        }
        Element::Str | Element::Boxed(_) | Element::Maybe(_) | Element::List(_) | Element::ListOf(_) => {
            super::heap::same(state, item, word)
        }
        // One word may be a float in a struct of its own, which its bits don't tell apart.
        Element::Struct { .. } | Element::Enum { .. } => {
            super::heap::same_words(state, element, &[item], &[word])
        }
        _ => item == word,
    }
}

/// Whether `in` and `remove` are handed an item of this kind as the address of a block of its
/// shape holding it, rather than as the item's one word: a struct or enum laid out in place
/// that takes more than a word or holds blocks.
fn passed_as_block(element: &Element) -> bool {
    matches!(element, Element::Struct { .. } | Element::Enum { .. })
        && (element.words() > 1 || super::heap::holds_blocks(element))
}

/// The place of the first item of a list that equals a word, or the item in the block at
/// `word` for items passed as blocks, in words past the header.
fn place_of(state: &State, list: u64, word: u64) -> Option<usize> {
    let block = state.heap.block(list)?;
    let element = element_of(state, block)?;
    if element.words() == 0 {
        // An item of no words, as a struct with no fields, is equal to every other of its type, so
        // a list with any item has it first. Its items take no room to compare (#2854).
        return (block.get(2).copied().unwrap_or(0) > 0).then_some(LIST_HEADER_WORDS);
    }
    if *element == Element::Text {
        // A string to find comes as its block, and items are compared with it where they are.
        let at = items(block, 3)
            .as_chunks::<3>()
            .0
            .iter()
            .position(|header| super::text::header_is(state, header, word))?;
        return Some(LIST_HEADER_WORDS + at * 3);
    }
    if element.is_optional_text() {
        // As for strings, with 0 for `None`, which only an all-zero header equals.
        let wanted = (word != 0).then(|| super::text::text_of(state, &[word, 0, 0]));
        let at = items(block, 3).as_chunks::<3>().0.iter().position(|header| match (&wanted, header) {
            (None, [0, 0, 0]) => true,
            (Some(wanted), header) if *header != [0, 0, 0] => super::text::text_of(state, header) == *wanted,
            _ => false,
        })?;
        return Some(LIST_HEADER_WORDS + at * 3);
    }
    if passed_as_block(&element) {
        let stride = element.words().max(1);
        let wanted = state.heap.block(word)?.get(super::heap::HEADER_WORDS..)?;
        let at = items(block, stride)
            .chunks(stride)
            .position(|item| super::heap::same_words(state, &element, item, wanted))?;
        return Some(LIST_HEADER_WORDS + at * stride);
    }
    let at = items(block, 1).iter().position(|item| same_item(state, &element, *item, word))?;
    Some(LIST_HEADER_WORDS + at)
}

/// `word in list`, on a list of items of a word each, or of items passed as blocks.
pub extern "C" fn contains(list: i64, word: i64) -> i8 {
    with(|state| i8::from(place_of(state, u64::try_from(list).unwrap_or(0), word.cast_unsigned()).is_some()))
}

/// `buffer.reserve(more)`: takes over a list's owner and gives back one only that owner holds,
/// with room for at least `more` items beyond those it holds, as Rust's `Vec::reserve` gives: the
/// same block when it had one owner and the room. So whoever is about to add `more` items never
/// pays for growing. It once made room for `more` in all, which for a buffer already holding that
/// many made none.
///
/// The two are added with a check: a sum past what a number can hold is the most room there is to
/// ask for, which stops the program as any room too big does, where a wrapped sum would have asked
/// for a little.
pub extern "C" fn reserve(list: i64, more: i64) -> i64 {
    super::made_with("fennec_list_reserve", |state| {
        let held = u64::try_from(list)
            .ok()
            .and_then(|address| state.heap.block(address))
            .and_then(|block| usize::try_from(*block.get(2)?).ok())
            .unwrap_or(0);
        let room = held.saturating_add(usize::try_from(more).unwrap_or(0));
        grow_to(state, list, 0, room).unwrap_or(list)
    })
}

/// `buffer.truncate(length)`: takes over a list's owner and gives back one only that owner
/// holds with no more than `length` items, letting go of the rest. Its room stays.
pub extern "C" fn truncate(list: i64, length: i64) -> i64 {
    super::made_with("fennec_list_truncate", |state| {
        let address = grow_in(state, list, 0).unwrap_or(list);
        let at = u64::try_from(address).unwrap_or(0);
        let kept = usize::try_from(length).unwrap_or(0);
        let Some(block) = state.heap.block(at) else { return address };
        let Some(element) = element_of(state, block) else { return address };
        let stride = element.words();
        if kept >= count_of(block) {
            return address;
        }
        let dropped = items(block, stride).get(kept * stride..).unwrap_or_default().to_vec();
        if let Some(block) = state.heap.block_mut(at) {
            let start = LIST_HEADER_WORDS + kept * stride;
            block.get_mut(start..start + dropped.len()).unwrap_or_default().fill(0);
            if let Some(length) = block.get_mut(2) {
                *length = u64::try_from(kept).unwrap_or(0);
            }
        }
        release_items(state, &element, &dropped);
        address
    })
}

/// `buffer.extend(other)`: takes over a list's owner and gives back one only that owner holds
/// with `other`'s items after its own, the same kind of item, each held once more.
pub extern "C" fn extend(list: i64, other: i64) -> i64 {
    super::made_with("fennec_list_extend", |state| {
        let Some(more) = u64::try_from(other).ok().and_then(|other| state.heap.block(other)) else {
            return list;
        };
        let Some(element) = element_of(state, more) else { return list };
        // Counted by the blocks: items of no words are still items (#2911).
        let stride = element.words();
        let added = items(more, stride).to_vec();
        let more = count_of(more);
        let used =
            state.heap.block(u64::try_from(list).unwrap_or(0)).map_or(0, |block| count_of(block) * stride);
        let grown = marked_append(state, list, more).or_else(|| grow_in(state, list, more)).unwrap_or(list);
        if let Some(block) = u64::try_from(grown).ok().and_then(|at| state.heap.block_mut(at))
            && let Some(slots) =
                block.get_mut(LIST_HEADER_WORDS + used..LIST_HEADER_WORDS + used + added.len())
        {
            slots.copy_from_slice(&added);
        }
        retain_items(state, &element, &added);
        grown
    })
}

/// Fails with the language's message for `pop` on an empty list.
pub extern "C" fn pop_empty(start: i64, end: i64) {
    attempt(|_: &mut State| -> Result<(), Diagnostic> {
        Err(Diagnostic::new("can't pop from an empty list", span(start, end)))
    });
}

/// A new list owned once of a list's items from one place to another, where a missing end is
/// `i64::MIN`. Places from the end count back, and places past either end stop there.
pub extern "C" fn slice(list: i64, from: i64, to: i64) -> i64 {
    super::made_with("fennec_list_slice", |state| {
        let address = u64::try_from(list).unwrap_or(0);
        let Some(block) = state.heap.block(address) else { return 0 };
        let Some(element) = element_of(state, block) else { return 0 };
        let Some(number) = shape_word(block)
            .and_then(|shape| shape.checked_sub(state.tables.str_shape + 1 + super::dicts::SHAPES))
        else {
            return 0;
        };
        // Counted by the block: items of no words are still items (#2911).
        let length = i64::try_from(count_of(block)).unwrap_or(0);
        let place = |at: i64, missing: i64| {
            if at == i64::MIN {
                return missing;
            }
            (if at < 0 { at + length } else { at }).clamp(0, length)
        };
        let (begin, stop) = (place(from, 0), place(to, length));
        let item = |at: i64| usize::try_from(at).unwrap_or(0);
        let kept = item(begin)..item(stop.max(begin));
        let Ok(number) = usize::try_from(number) else { return 0 };
        let Some(block) = copy_of(state, address, (element.as_ref(), number), kept, 0) else { return 0 };
        state.heap.insert(block)
    })
}

/// `a + b`: a new list owned once of a list's items and then another's of the same kind, made with
/// room for both. A copy of the first, extended, was moved into a bigger block straight away.
pub extern "C" fn joined_to(list: i64, other: i64) -> i64 {
    super::made_with("fennec_list_joined_to", |state| {
        let both = u64::try_from(list).ok().zip(u64::try_from(other).ok());
        both.and_then(|both| join(state, both)).map_or(0, |block| state.heap.insert(block))
    })
}

/// The block of `joined_to`, not in the heap yet.
fn join(state: &mut State, (list, other): (u64, u64)) -> Option<Box<[u64]>> {
    let block = state.heap.block(list)?;
    let element = element_of(state, block)?;
    let number = shape_word(block)?.checked_sub(state.tables.str_shape + 1 + super::dicts::SHAPES)?;
    let count = count_of(block);
    let all = count + count_of(state.heap.block(other)?);
    let number = usize::try_from(number).ok()?;
    let mut made = copy_of(state, list, (element.as_ref(), number), 0..count, all)?;
    let stride = element.words();
    let added = items(state.heap.block(other)?, stride);
    let into = made.get_mut(LIST_HEADER_WORDS + count * stride..)?.get_mut(..added.len())?;
    into.copy_from_slice(added);
    retain_items(state, &element, into);
    *made.get_mut(2)? = u64::try_from(all).ok()?;
    Some(made)
}

/// The number a kind of item goes by, given it now if it has none. The last few asked for are kept
/// with their numbers, so a list of strings, which `split` makes on every call, isn't searched for
/// among every kind the program describes.
fn number_of_element(state: &mut State, element: &Rc<Element>) -> usize {
    const KEPT: usize = 4;
    let tables = &mut state.tables;
    if let Some((_, at)) = tables.found_elements.iter().find(|(known, _)| known == element) {
        return *at;
    }
    let at = tables
        .elements
        .iter()
        .position(|known| known == element)
        .unwrap_or_else(|| tables.elements.len() + added_number(tables, element));
    if tables.found_elements.len() == KEPT {
        tables.found_elements.remove(0);
    }
    tables.found_elements.push((Rc::clone(element), at));
    at
}

/// The kinds of item the runtime numbered itself for a program, past those it described, as their
/// bytes, in the order they were numbered: one numbering for every thread of a run. Each thread
/// numbered its own before, so a list made on one, like an error's notes made on `main`, read as a
/// kind another didn't know, or as another kind, on a task's thread (#1843).
type Kinds = std::sync::Mutex<Vec<Vec<u8>>>;

/// Each program's [`Kinds`], by the bytes of the kinds it described, held only while a thread
/// running it holds them: so a process that runs many programs, as tests do, has a count of kinds
/// for each, and lets a program's go once nothing runs it. Every thread of a run has the same
/// described kinds, read from one image, so they find one list.
static PROGRAMS_KINDS: std::sync::Mutex<Vec<(Vec<u8>, std::sync::Weak<Kinds>)>> =
    std::sync::Mutex::new(Vec::new());

/// How many kinds the runtime numbers itself for a program at most: far past the few one needs.
const MOST_ADDED_KINDS: usize = 4096;

/// A thread's hold on its program's `Kinds`, and its copies of them, by number past those the
/// program described, each read the first time this thread meets it. Each is written once and
/// never moved, so it can be read with the runtime's state only borrowed.
#[derive(Default)]
pub struct AddedKinds {
    kinds: std::cell::OnceCell<std::sync::Arc<Kinds>>,
    copies: std::cell::OnceCell<Box<[std::cell::OnceCell<Rc<Element>>]>>,
}

impl super::Tables {
    /// The kind of item numbered `number`: one the program described, or one the runtime numbered
    /// itself, on any thread.
    #[inline]
    pub(super) fn element(&self, number: usize) -> Option<&Rc<Element>> {
        match self.elements.get(number) {
            Some(element) => Some(element),
            None => self.added_element(number.checked_sub(self.elements.len())?),
        }
    }

    /// Whether `number` is a kind of item's.
    pub(super) fn is_element(&self, number: usize) -> bool {
        self.element(number).is_some()
    }

    #[cold]
    #[inline(never)]
    fn added_element(&self, at: usize) -> Option<&Rc<Element>> {
        let slots = self
            .added_elements
            .copies
            .get_or_init(|| (0..MOST_ADDED_KINDS).map(|_| std::cell::OnceCell::new()).collect());
        let slot = slots.get(at)?;
        if let Some(element) = slot.get() {
            return Some(element);
        }
        let bytes = self.kinds().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(at)?.clone();
        let element = <Element as super::codec::Decode>::decode(&mut super::codec::Reader::new(&bytes))?;
        Some(slot.get_or_init(|| Rc::new(element)))
    }
}

impl super::Tables {
    /// This program's [`Kinds`], found the first time this thread asks.
    fn kinds(&self) -> &std::sync::Arc<Kinds> {
        self.added_elements.kinds.get_or_init(|| {
            let mut writer = super::codec::Writer::default();
            for element in &self.elements {
                super::codec::Encode::encode(&**element, &mut writer);
            }
            let described = writer.into_bytes();
            let mut programs = PROGRAMS_KINDS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            programs.retain(|(_, kinds)| kinds.strong_count() > 0);
            if let Some(kinds) =
                programs.iter().filter(|(of, _)| *of == described).find_map(|(_, kinds)| kinds.upgrade())
            {
                return kinds;
            }
            let kinds = std::sync::Arc::new(Kinds::default());
            programs.push((described, std::sync::Arc::downgrade(&kinds)));
            kinds
        })
    }
}

/// The number past the kinds the program described of a kind it didn't, numbered now if no thread
/// of its has numbered it yet.
#[cold]
#[inline(never)]
fn added_number(tables: &super::Tables, element: &Element) -> usize {
    let mut writer = super::codec::Writer::default();
    super::codec::Encode::encode(element, &mut writer);
    let bytes = writer.into_bytes();
    let mut added = tables.kinds().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(at) = added.iter().position(|known| *known == bytes) {
        return at;
    }
    if added.len() >= MOST_ADDED_KINDS {
        drop(added);
        super::heap::runtime_bug("the runtime made lists of more kinds of item than it can number");
    }
    added.push(bytes);
    added.len() - 1
}

/// A new block owned once with a value's items, if it's a list of the kind of item given.
pub(super) fn write_list(state: &mut State, element: &Rc<Element>, value: &Value) -> Option<i64> {
    let at = number_of_element(state, element);
    let mut words = Vec::new();
    let count = match value {
        Value::Packed(packed) if packed.element == *element => {
            words.extend_from_slice(&packed.words);
            packed.words.len() / packed.stride
        }
        Value::List(items) => {
            for item in items.iter() {
                write(state, element, item, &mut words)?;
            }
            items.len()
        }
        _ => return None,
    };
    let block = build(state, at, element.words(), (&words, count), 0);
    Some(state.heap.insert(block))
}

/// A new list block owned once of `count` items already laid out as words, of a kind of item.
pub(super) fn list_of_items(
    state: &mut State,
    element: &Rc<Element>,
    (words, count): (&[u64], usize),
) -> i64 {
    let at = number_of_element(state, element);
    let block = build(state, at, element.words(), (words, count), 0);
    state.heap.insert(block)
}

/// A new list owned once of the strings `items` holds, three words of each one's header (see
/// `text::string_element`). The kind of item is found by its variant, with nothing made to compare.
pub(super) fn list_of_texts(state: &mut State, items: &[u64]) -> i64 {
    let at = if let Some(at) = state.tables.texts_element {
        at
    } else {
        let found = state.tables.elements.iter().position(|known| matches!(**known, Element::Text));
        let at = if let Some(at) = found {
            at
        } else {
            let element = super::text::string_element();
            number_of_element(state, &element)
        };
        // A kind's number never changes once given, and a list of strings is made often, as
        // `split` makes one each call.
        state.tables.texts_element = Some(at);
        at
    };
    // A header's three words, what `Element::Text` takes, written out, as asking cost a call each
    // time.
    let block = build(state, at, 3, (items, items.len() / 3), 0);
    state.heap.insert(block)
}

/// `a ** b` on ints. Fails for a negative power or an overflow.
pub extern "C" fn int_power(a: i64, b: i64, start: i64, end: i64) -> i64 {
    attempt(|_: &mut State| {
        match crate::ops::binary(fennec_syntax::BinOp::Pow, Value::Int(a), Value::Int(b), span(start, end))? {
            Value::Int(power) => Ok(power),
            _ => Ok(0),
        }
    })
}

/// `a ** b` on floats, by `libm` as every float function is, so it's the same on every platform.
/// The powers a program takes most, squares, square roots and reciprocals, are worked out
/// directly: each is exact in IEEE 754, which `pow` only comes within a bit of, and several times
/// quicker. They're chosen here, as the program runs, so `x ** 2.0` and `x ** two` give the same
/// bits. Each keeps what `pow` gives at -0, at infinity and for NaN. The exponent is matched by its
/// bits, exactly.
pub extern "C" fn float_power(a: f64, b: f64) -> f64 {
    if b.to_bits() == (2.0_f64).to_bits() {
        a * a
    } else if b.to_bits() == (0.5_f64).to_bits() {
        // `sqrt(-0)` is -0 and `sqrt(-inf)` is NaN, where `pow` gives +0 and +inf.
        if a == 0.0 {
            0.0
        } else if a == f64::NEG_INFINITY {
            f64::INFINITY
        } else {
            a.sqrt()
        }
    } else if b.to_bits() == (1.0_f64).to_bits() {
        a
    } else if b == 0.0 {
        // Even of NaN, as `pow` has it.
        1.0
    } else if b.to_bits() == (-1.0_f64).to_bits() {
        1.0 / a
    } else {
        libm::pow(a, b)
    }
}

/// Fails with the language's message for an index past either end of a list.
pub extern "C" fn out_of_range(at: i64, len: i64, start: i64, end: i64) {
    attempt(|_: &mut State| -> Result<(), Diagnostic> {
        Err(Diagnostic::new(format!("index {at} is out of range for length {len}"), span(start, end)))
    });
}

mod numbers;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod sorting {
    use std::cmp::Ordering;

    /// A comparison that contradicts itself still gives back every place once.
    #[test]
    fn a_comparison_that_contradicts_itself_still_gives_every_place() {
        for count in [0, 1, 2, 7, 20, 33, 100, 1000] {
            let mut turn = 0_u64;
            let order = super::sorted_order(count, |a, b| {
                turn = turn.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                match (turn >> 33) % 3 {
                    0 => Ordering::Less,
                    1 => Ordering::Greater,
                    _ => a.cmp(&b).reverse(),
                }
            });
            let mut seen = order.clone();
            seen.sort_unstable();
            assert_eq!(seen, (0..count).collect::<Vec<_>>());
        }
    }

    #[test]
    fn equal_places_stay_in_order() {
        let keys = [3, 1, 2, 1, 3, 2, 1];
        let order = super::sorted_order(keys.len(), |a, b| keys[a].cmp(&keys[b]));
        assert_eq!(order, vec![1, 3, 6, 2, 5, 0, 4]);
    }
}
