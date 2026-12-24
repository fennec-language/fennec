//! A channel's messages in order, in slots that are filled and emptied where they are.
//!
//! A `VecDeque` takes a message whole and gives it back whole: 128 bytes put together by the sender,
//! moved in, moved out and taken apart by the receiver, each time read back in bigger pieces than it
//! was just written in, which a processor waits for. Here a send writes a message's few words into
//! its slot, and a receive reads them there.

use super::Message;

/// Messages in the order they were sent.
#[derive(Default)]
pub(super) struct Ring {
    /// A power of two of them, or none. Those past the last message hold nothing to let go of.
    slots: Vec<Message>,
    /// Where the oldest message is.
    first: usize,
    len: usize,
}

/// How many slots a channel's first message makes.
const FIRST_SLOTS: usize = 4;

impl Ring {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The slot of the message `at` places after the oldest.
    fn slot(&self, at: usize) -> usize {
        self.first.wrapping_add(at) & self.slots.len().wrapping_sub(1)
    }

    /// The message `at` places after the oldest.
    pub(super) fn get(&self, at: usize) -> Option<&Message> {
        (at < self.len).then(|| self.slots.get(self.slot(at))).flatten()
    }

    /// The oldest message, where it is.
    #[inline]
    pub(super) fn oldest(&mut self) -> Option<&mut Message> {
        if self.len == 0 {
            return None;
        }
        let at = self.slot(0);
        self.slots.get_mut(at)
    }

    /// The oldest message's slot is empty now: its words were read where they were, and what it
    /// held was taken.
    #[inline]
    pub(super) fn emptied(&mut self) {
        self.first = self.slot(1);
        self.len -= 1;
    }

    /// Takes the oldest message out.
    pub(super) fn pop(&mut self) -> Option<Message> {
        let message = std::mem::replace(self.oldest()?, Message::Word(0));
        self.emptied();
        Some(message)
    }

    /// Adds a message after the last.
    pub(super) fn push(&mut self, message: Message) {
        self.fill(|slot| *slot = message);
    }

    /// Adds a message after the last: `write` puts it in the slot it's given, which holds what the
    /// message before it there left, with nothing in it to let go of.
    #[inline]
    pub(super) fn fill(&mut self, write: impl FnOnce(&mut Message)) {
        if self.len == self.slots.len() {
            self.grow();
        }
        let at = self.slot(self.len);
        if let Some(slot) = self.slots.get_mut(at) {
            write(slot);
            self.len += 1;
        }
    }

    /// Doubles the slots, the oldest message in the first.
    #[cold]
    #[inline(never)]
    fn grow(&mut self) {
        self.slots.rotate_left(self.first);
        self.first = 0;
        let slots = (2 * self.slots.len()).max(FIRST_SLOTS);
        self.slots.resize_with(slots, || Message::Word(0));
    }

    /// Every message, oldest first.
    pub(super) fn into_messages(mut self) -> impl Iterator<Item = Message> {
        self.slots.rotate_left(self.first);
        self.slots.into_iter().take(self.len)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    fn word(message: Option<&Message>) -> Option<u64> {
        message.map(|message| match message {
            Message::Word(word) => *word,
            _ => panic!("not a word"),
        })
    }

    /// Whatever's added and taken, in whichever way, it holds what a queue would, through its slots
    /// wrapping round and growing while they do.
    #[test]
    fn it_holds_what_a_queue_would_as_it_wraps_and_grows() {
        let mut ring = Ring::default();
        let mut queue = VecDeque::new();
        let mut random = 7_u64;
        let mut most = 0;
        for next in 0..4000_u64 {
            random = random.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            // More is added than taken for a while, then the other way round, and so on.
            let adds = if next / 100 % 2 == 0 { 5 } else { 2 };
            match (random >> 40) % 7 {
                at if at < adds && next % 2 == 0 => {
                    ring.push(Message::Word(next));
                    queue.push_back(next);
                }
                at if at < adds => {
                    ring.fill(|slot| *slot = Message::Word(next));
                    queue.push_back(next);
                }
                _ if next % 2 == 0 => assert_eq!(word(ring.pop().as_ref()), queue.pop_front()),
                _ => {
                    let oldest = word(ring.oldest().map(|message| &*message));
                    assert_eq!(oldest, queue.pop_front());
                    if oldest.is_some() {
                        ring.emptied();
                    }
                }
            }
            most = most.max(queue.len());
            assert_eq!((ring.len(), ring.is_empty()), (queue.len(), queue.is_empty()));
            for at in 0..=queue.len() {
                assert_eq!(word(ring.get(at)), queue.get(at).copied(), "{at} after the oldest");
            }
        }
        assert!(most > 4 * FIRST_SLOTS, "it never grew twice: {most}");
        ring.push(Message::Word(4000));
        queue.push_back(4000);
        let left: Vec<_> = ring.into_messages().map(|message| word(Some(&message))).collect();
        assert_eq!(left, queue.into_iter().map(Some).collect::<Vec<_>>());
    }
}
