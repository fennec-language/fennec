//! What a lock changed in place in the lists its log marked, for a crash to undo, and the places a
//! log's saves are for.
//!
//! Each list's changes are kept by themselves, with which of its items were set, so noting one more
//! costs the same however many there are. They were once one row, looked back through at every
//! change, so a loop setting each item of a list, or adding to each of many, took time that grew
//! with the square of how many there were: 0.1 s for 8,000 items.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasherDefault;

use super::super::super::heap::AddressHasher;

/// A map by a block's address.
pub(super) type ByAddress<T> = HashMap<u64, T, BuildHasherDefault<AddressHasher>>;

/// A change made in place to a list a log marked, for a crash to undo.
pub(super) enum Change {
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
    pub(super) fn held_words(&self) -> Option<(&[u64], &[usize])> {
        match self {
            Change::Grew { .. } | Change::Inserted { .. } => None,
            Change::Popped { words, .. } => Some((words, &[])),
            Change::Set { words, marked, .. } => Some((words, marked)),
        }
    }
}

/// How many places or lists a log looks through one by one before it hashes them.
pub(super) const FEW: usize = 16;

/// Where a log's saves are for. Most locks save a few words, so a short list is looked through one
/// by one, which costs less than hashing; past that, they're hashed.
#[derive(Default)]
pub(super) struct Places {
    few: Vec<u64>,
    many: HashSet<u64, BuildHasherDefault<AddressHasher>>,
}

impl Places {
    /// Adds a place, saying whether it's new.
    pub(super) fn insert(&mut self, place: u64) -> bool {
        if self.many.is_empty() {
            if self.few.contains(&place) {
                return false;
            }
            if self.few.len() < FEW {
                self.few.push(place);
                return true;
            }
            self.many.extend(self.few.drain(..));
        }
        self.many.insert(place)
    }

    pub(super) fn contains(&self, place: u64) -> bool {
        self.few.contains(&place) || self.many.contains(&place)
    }

    /// Takes a place out, as when what was saved there has moved.
    pub(super) fn remove(&mut self, place: u64) {
        self.few.retain(|kept| *kept != place);
        self.many.remove(&place);
    }

    pub(super) fn clear(&mut self) {
        self.few.clear();
        if !self.many.is_empty() {
            self.many.clear();
        }
    }

    pub(super) fn capacity(&self) -> usize {
        self.many.capacity()
    }
}

/// One list's changes.
struct OfOne {
    /// Where the list is now.
    list: u64,
    /// Oldest first.
    changes: Vec<Change>,
    /// The items set since an insert or a pop last moved items about: the changes hold each as it
    /// was before the first of its sets. Made once there are more than `FEW` changes, as most locks
    /// make one or two, whose sets are looked through one by one.
    set: Option<Box<Places>>,
    /// How many times it's been asked whether an item is set, each time one is about to be.
    asked: usize,
}

impl OfOne {
    /// The items set since the last change that moved items about: after an insert or a pop the
    /// items past it have another index, or the last one's may be another item's.
    fn set_lately(&self) -> impl Iterator<Item = u64> {
        let still = |change: &&Change| !matches!(change, Change::Popped { .. } | Change::Inserted { .. });
        self.changes.iter().rev().take_while(still).filter_map(|change| match change {
            Change::Set { at, .. } => u64::try_from(*at).ok(),
            _ => None,
        })
    }

    fn is_set(&self, item: u64) -> bool {
        match &self.set {
            Some(set) => set.contains(item),
            None => self.set_lately().any(|at| at == item),
        }
    }

    fn add(&mut self, change: Change) {
        match (&mut self.set, &change) {
            (Some(set), Change::Set { at, .. }) => {
                set.insert(u64::try_from(*at).unwrap_or(u64::MAX));
            }
            (Some(set), Change::Popped { .. } | Change::Inserted { .. }) => set.clear(),
            _ => {}
        }
        self.changes.push(change);
        if self.set.is_none() && self.changes.len() > FEW {
            let mut set = Box::<Places>::default();
            for item in self.set_lately() {
                set.insert(item);
            }
            self.set = Some(set);
        }
    }
}

/// Every list's changes, for one log.
#[derive(Default)]
pub(super) struct Changes {
    lists: Vec<OfOne>,
    /// Where each list's are among `lists`, once there are more than `FEW`.
    at: ByAddress<usize>,
    /// Each block marked for an item's set, with where that set is: its list's place among `lists`,
    /// and the set's among that list's changes.
    items: ByAddress<(usize, usize)>,
    /// Emptied rows of changes, for the next lists to fill without asking for memory.
    spare: Vec<Vec<Change>>,
}

impl Changes {
    pub(super) fn is_empty(&self) -> bool {
        self.lists.is_empty()
    }

    pub(super) fn clear(&mut self) {
        while let Some(one) = self.lists.pop() {
            self.give_back(one.changes);
        }
        if !self.at.is_empty() {
            self.at.clear();
        }
        if !self.items.is_empty() {
            self.items.clear();
        }
    }

    /// The most room any of its parts has kept, for a log grown big to be let go of.
    pub(super) fn capacity(&self) -> usize {
        self.lists.capacity().max(self.at.capacity()).max(self.items.capacity())
    }

    fn find(&self, list: u64) -> Option<usize> {
        // Most often it's the list the last change was to.
        if self.lists.last().is_some_and(|last| last.list == list) {
            return Some(self.lists.len() - 1);
        }
        if self.at.is_empty() {
            return self.lists.iter().position(|one| one.list == list);
        }
        self.at.get(&list).copied()
    }

    /// Where the list's changes are among `lists`, with none yet if it's new.
    fn find_or_add(&mut self, list: u64) -> usize {
        if let Some(place) = self.find(list) {
            return place;
        }
        let place = self.lists.len();
        let changes = self.spare.pop().unwrap_or_default();
        self.lists.push(OfOne { list, changes, set: None, asked: 0 });
        if !self.at.is_empty() {
            self.at.insert(list, place);
        } else if place == FEW {
            self.at.extend(self.lists.iter().enumerate().map(|(at, one)| (one.list, at)));
        }
        place
    }

    /// Notes a change to `list`. Appends one after another undo as one, back to the length before
    /// the first.
    pub(super) fn note(&mut self, list: u64, change: Change) {
        let place = self.find_or_add(list);
        let Some(one) = self.lists.get_mut(place) else { return };
        match &change {
            Change::Grew { .. } if matches!(one.changes.last(), Some(Change::Grew { .. })) => return,
            Change::Set { words, marked, .. } => {
                let blocks = marked.iter().filter_map(|word| words.get(*word));
                self.items.extend(blocks.map(|block| (*block, (place, one.changes.len()))));
            }
            _ => {}
        }
        one.add(change);
    }

    /// Whether the item at `at` of `list` has been set, with nothing since that moved its items
    /// about, and how many times that's been asked of a list with changes noted.
    pub(super) fn item_set(&mut self, list: u64, at: usize) -> (bool, usize) {
        let Some(one) = self.find(list).and_then(|place| self.lists.get_mut(place)) else {
            return (false, 0);
        };
        one.asked += 1;
        (one.is_set(u64::try_from(at).unwrap_or(u64::MAX)), one.asked)
    }

    /// The block at `from`, a list these may name, or one an item's set marked, is at `to` now.
    pub(super) fn moved(&mut self, from: u64, to: u64) {
        if let Some(place) = self.find(from) {
            if let Some(one) = self.lists.get_mut(place) {
                one.list = to;
            }
            if self.at.remove(&from).is_some() {
                self.at.insert(to, place);
            }
        }
        let Some((place, at)) = self.items.remove(&from) else { return };
        self.items.insert(to, (place, at));
        if let Some(Change::Set { words, marked, .. }) =
            self.lists.get_mut(place).and_then(|one| one.changes.get_mut(at))
        {
            for word in marked.iter() {
                if let Some(word) = words.get_mut(*word)
                    && *word == from
                {
                    *word = to;
                }
            }
        }
    }

    /// Keeps the room of a row of changes that's done with, unless it's a big one or there are
    /// enough.
    pub(super) fn give_back(&mut self, mut changes: Vec<Change>) {
        changes.clear();
        if (1..=FEW).contains(&changes.capacity()) && self.spare.len() < FEW {
            self.spare.push(changes);
        }
    }

    /// The changes noted for `list`, oldest first, taken out.
    pub(super) fn take(&mut self, list: u64) -> Vec<Change> {
        let Some(one) = self.find(list).and_then(|place| self.lists.get_mut(place)) else {
            return Vec::new();
        };
        one.set = None;
        std::mem::take(&mut one.changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `Changes` stood in for: every list's changes in one row, looked back through.
    #[derive(Default)]
    struct OneRow(Vec<(u64, Change)>);

    impl OneRow {
        fn note(&mut self, list: u64, change: Change) {
            let before = self.0.iter().rev().find(|(of, _)| *of == list);
            let again = matches!(change, Change::Grew { .. })
                && before.is_some_and(|(_, before)| matches!(before, Change::Grew { .. }));
            if !again {
                self.0.push((list, change));
            }
        }

        fn item_set(&self, list: u64, item: usize) -> bool {
            for (_, change) in self.0.iter().rev().filter(|(of, _)| *of == list) {
                match change {
                    Change::Set { at, .. } if *at == item => return true,
                    Change::Set { .. } | Change::Grew { .. } => {}
                    Change::Popped { .. } | Change::Inserted { .. } => return false,
                }
            }
            false
        }

        fn moved(&mut self, from: u64, to: u64) {
            for (list, change) in &mut self.0 {
                if *list == from {
                    *list = to;
                }
                if let Change::Set { words, marked, .. } = change {
                    for at in marked.iter() {
                        if words[*at] == from {
                            words[*at] = to;
                        }
                    }
                }
            }
        }

        fn take(&mut self, list: u64) -> Vec<Change> {
            let (taken, kept) = std::mem::take(&mut self.0).into_iter().partition(|(at, _)| *at == list);
            self.0 = kept;
            let taken: Vec<(u64, Change)> = taken;
            taken.into_iter().map(|(_, change)| change).collect()
        }
    }

    fn shown(changes: &[Change]) -> Vec<String> {
        changes
            .iter()
            .map(|change| match change {
                Change::Grew { before } => format!("grew {before}"),
                Change::Popped { at, words } => format!("popped {at} {words:?}"),
                Change::Set { at, words, marked } => format!("set {at} {words:?} {marked:?}"),
                Change::Inserted { at } => format!("inserted {at}"),
            })
            .collect()
    }

    /// Changes drawn at random to a few lists and to many, with lists and the blocks their items
    /// hold moving between, are found, said to be set and taken as they were from the one row.
    #[test]
    fn each_lists_changes_are_what_one_row_of_them_all_gives() {
        for (seed, lists) in [(1_u64, 1_u64), (2, 3), (3, 16), (4, 17), (5, 60)] {
            let mut drawn = seed;
            let mut draw = |below: u64| {
                drawn = drawn.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (drawn >> 33) % below
            };
            let (mut changes, mut row) = (Changes::default(), OneRow::default());
            // A list's address, or a block's, is one nothing else has had.
            let mut next = 1000;
            let mut fresh = || {
                next += 64;
                next
            };
            let mut at: Vec<u64> = (0..lists).map(|_| fresh()).collect();
            let mut held: Vec<u64> = Vec::new();
            for _ in 0..3000 {
                let which = usize::try_from(draw(lists)).unwrap();
                let list = at[which];
                let item = usize::try_from(draw(40)).unwrap();
                assert_eq!(changes.item_set(list, item).0, row.item_set(list, item));
                let mut made = |words: &[u64]| match draw(12) {
                    0 => Change::Popped { at: item, words: words.to_vec() },
                    1 => Change::Inserted { at: item },
                    2..5 => Change::Grew { before: item },
                    5..8 => Change::Set { at: item, words: words.to_vec(), marked: Vec::new() },
                    _ => Change::Set { at: item, words: words.to_vec(), marked: vec![1] },
                };
                let words = [7, fresh()];
                let (one, same) = {
                    let one = made(&words);
                    let same = match &one {
                        Change::Grew { before } => Change::Grew { before: *before },
                        Change::Popped { at, words } => Change::Popped { at: *at, words: words.clone() },
                        Change::Set { at, words, marked } => {
                            Change::Set { at: *at, words: words.clone(), marked: marked.clone() }
                        }
                        Change::Inserted { at } => Change::Inserted { at: *at },
                    };
                    (one, same)
                };
                if matches!(&one, Change::Set { marked, .. } if !marked.is_empty()) {
                    held.push(words[1]);
                }
                changes.note(list, one);
                row.note(list, same);
                if draw(5) == 0 {
                    let to = fresh();
                    changes.moved(list, to);
                    row.moved(list, to);
                    at[which] = to;
                }
                if draw(3) == 0 && !held.is_empty() {
                    let which = usize::try_from(draw(u64::try_from(held.len()).unwrap())).unwrap();
                    let to = fresh();
                    changes.moved(held[which], to);
                    row.moved(held[which], to);
                    held[which] = to;
                }
            }
            for list in at {
                assert_eq!(shown(&changes.take(list)), shown(&row.take(list)));
            }
            changes.clear();
            assert!(changes.is_empty() && row.0.is_empty());
        }
    }
}
