//! A list's room: how many items it has room for, by the runtime's rule for a list's block, so
//! `capacity()` gives the same number wherever the list is held.

/// The fewest items a new list has room for.
pub(crate) const MIN_ROOM: usize = 4;

/// The room a list grows to when `more` items don't fit after the `count` it has:
/// twice what it held, as Rust's `Vec` grows, or what it needs if that's more. From the least
/// room, a list one item at a time doubles through powers of two.
pub(crate) fn grown_room(count: usize, more: usize) -> usize {
    (2 * count).max(count + more)
}
