//! Dicts for native code. A dict is a block in the heap (see `heap`) holding a hash table:
//! its owner count, its shape, how many keys it has, how many entries it has used, one
//! less than its number of slots, and how its keys are hashed. Then the slots, each 0 for empty or
//! an entry's number plus one, two to a word so that twice as many fit in the processor's cache.
//! Then the entries in the order their keys were added: each a key's hash, the key and its value. Native code looks keys up, changes values and adds keys itself while
//! the dict has one owner and room; everything else happens here.
//!
//! Keys and values are ints, floats, bools and the like, each one word; strings; structs, tuples
//! and enums held in the entry as their own words; or the address of a block of anything else.
//! Which ones a dict holds is in its shape: the shapes after the string shape, one for each pair.
//! A set is a dict whose values are nothing.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher as _, Hasher as _};
use std::sync::OnceLock;

use fennec_syntax::Diagnostic;

use super::heap::shown::Written;
use super::heap::{TEXT_HEADER_WORDS, release, same, shape_word, text_address, text_from_bytes};
use super::{State, span, with};
use crate::packed::Element;
use crate::value::Value;

/// Words a dict's block starts with: owner count, shape, keys, entries used, slots less one, and
/// how its keys are hashed.
pub const DICT_HEADER_WORDS: usize = 6;

/// The word of a dict's header saying how its keys are hashed: 0 fast, 1 strong.
const HOW_HASHED: usize = 5;

/// How far a key may land from its first slot before a dict stops trusting its fast hash. Linear
/// probing at this load doesn't get near it by chance, and reaching it costs an attacker's keys
/// about half a million comparisons, once. Native code stops adding keys at the same distance.
pub const LONGEST_PROBE: usize = 1024;

/// Words an entry takes: hash, key, value.
pub const ENTRY_WORDS: usize = 3;

/// The fewest slots a table has.
const MIN_SLOTS: usize = 16;

/// One of the two slots in a word, and the biggest entry's number a slot holds.
const HALF: u64 = 0xFFFF_FFFF;

/// The hash a removed entry is given. Real hashes never have their top bit set.
const REMOVED: u64 = u64::MAX;

/// What a word of a string or a struct is multiplied by as it's hashed.
const MIX: u64 = 0x9E37_79B9_7F4A_7C15;

/// What an int key is multiplied by. A small multiplier leaves the product's high half much the
/// same from one int to the next, so ints in a row get slots of their own from its low half: a
/// third as many walk on past another's slot as with `MIX`. It was picked from tens of thousands,
/// over random seeds and tables of 64 to 131,072 slots, as one that's bad for no spacing between
/// keys: of 187 tried, the worst walks 5.7 slots on average, and `MIX`'s worst 7.1. Words that
/// are mixed one after another gain nothing from it, since the one before has scattered them.
const INT_MIX: u64 = 0x03EB_3F3E_5F14_4005;

/// How a dict's keys are hashed. Every dict starts fast, and one whose probes get long changes
/// to strong, which only that dict pays for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hashing {
    Fast,
    Strong,
}

impl Hashing {
    fn of(block: &[u64]) -> Hashing {
        if block.get(HOW_HASHED) == Some(&1) { Hashing::Strong } else { Hashing::Fast }
    }

    fn word(self) -> u64 {
        u64::from(self == Hashing::Strong)
    }
}

/// What this process hashes keys with.
struct HashKeys {
    seed: u64,
    /// The strong hash's key, random in every run. A dict hashes its keys with it once they've
    /// collided under the seed, and that's for keys chosen to collide: so a seed fixed for a test or
    /// a replay, which whoever chose them may know, never fixes it. Keys go in the order they were
    /// added whatever their hash, so a replay agrees with its recording all the same.
    strong: RandomState,
}

static HASH_KEYS: OnceLock<HashKeys> = OnceLock::new();

fn hash_keys() -> &'static HashKeys {
    HASH_KEYS.get_or_init(|| {
        let strong = RandomState::new();
        HashKeys { seed: fixed_seed().unwrap_or_else(|| strong.hash_one(0_u64)), strong }
    })
}

/// The seed for a run that wants the same one each time: a test, or a replay. Keys are iterated
/// in the order they were added, so no seed changes what a program does.
fn fixed_seed() -> Option<u64> {
    if cfg!(test) {
        return Some(0);
    }
    let given = std::env::var("FENNEC_HASH_SEED").ok().and_then(|seed| seed.parse().ok());
    given.or_else(|| crate::replay::active().then_some(0))
}

/// `fennec_dict_hash_seed()`: the seed native code hashes keys with, which it reads once.
pub extern "C" fn hash_seed() -> u64 {
    hash_keys().seed
}

/// `fennec_dict_strong_step(hash, word)`: one step of the strong hash, `SipHash` under this
/// process's key. Native code hashes a key for a strong dict by calling this for each word.
pub extern "C" fn strong_step(hash: u64, word: u64) -> u64 {
    let mut hasher = hash_keys().strong.build_hasher();
    hasher.write_u64(hash);
    hasher.write_u64(word);
    hasher.finish()
}

/// The strong hash of a key: its length or count, then its words. Native code works it out the
/// same way, so this mustn't change without changing it.
fn strong_hash(count: u64, words: &[u64]) -> u64 {
    words.iter().fold(strong_step(0, count), |hash, word| strong_step(hash, *word)) >> 1
}

/// A hash for text, from its length in bytes and its words.
fn text_hash(how: Hashing, length: u64, words: &[u64]) -> u64 {
    match how {
        Hashing::Fast => hash_text(length, words),
        Hashing::Strong => strong_hash(length, words),
    }
}

/// Whether a key that hashes to `hash` has landed too far from its first slot, `slot`.
fn too_far(hash: u64, slot: usize, mask: usize) -> bool {
    slot.wrapping_sub(usize::try_from(hash).unwrap_or(0)) & mask > LONGEST_PROBE
}

/// What a dict's keys or values are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Word {
    Int,
    Float,
    Bool,
    Str,
    /// What a set's keys have for values.
    Nothing,
    /// As a key, a plain struct or enum in a block of its own, by its layout's number, which
    /// native code knows: one that holds floats or blocks, which is hashed and compared by what it
    /// holds. The runtime goes by the shape of the key's block. A key held by a block, like a
    /// list, is this to the runtime too (see `shape`).
    Plain(u32),
    /// A string key held in the entry as its 24-byte header (see `super::text`): up to 23
    /// bytes in the header itself, or a block's address and length. Strings of 23 bytes or
    /// fewer are always inline, so a key's header is the same however it was made.
    Text,
    /// As a value, the address of a block of anything held by one, like a list, by that kind's
    /// number in `Tables::blocks`. Shapes of its own say which, so the runtime can make one.
    Block(u32),
    /// A `u64`, its bits in the word: hashed and compared as an int is, and shown unsigned.
    U64,
    /// An `f32`, as the `f64` that's exactly its value: hashed and compared as a float is, and
    /// shown as the shortest text that reads back as that `f32`.
    F32,
    /// One held in the entry itself, as the words a list holds an item of its kind as: by the
    /// kind's number in `Tables::elements`, which says how many words it takes and where among
    /// them it holds blocks. All zero holds nothing. A key held so is of whole numbers and bools
    /// only, however deep, so its words say what's equal: it's hashed and compared by them.
    InPlace(u32),
}

impl Word {
    /// Whether a word of this kind is the address of a block the dict owns.
    fn owned(self) -> bool {
        matches!(self, Word::Str | Word::Plain(_) | Word::Block(_))
    }

    /// Whether a value of this kind is one word that holds no block, so writing over one lets go
    /// of nothing: not a block's address, and not a value held in place.
    fn plain_word(self) -> bool {
        !matches!(self, Word::Str | Word::Plain(_) | Word::Block(_) | Word::InPlace(_))
    }

    /// Whether a key or value of this kind can hold a block.
    fn may_own(self) -> bool {
        self == Word::Text || !self.plain_word()
    }
}

const KEYS: [Word; 8] =
    [Word::Int, Word::Str, Word::Plain(0), Word::Text, Word::Float, Word::U64, Word::F32, Word::Bool];

/// Words an entry with a string header for its key takes: hash, the header's three, value.
const HEADER_ENTRY_WORDS: usize = 5;
const VALUES: [Word; 8] =
    [Word::Int, Word::Float, Word::Bool, Word::Str, Word::Nothing, Word::Plain(0), Word::U64, Word::F32];

/// The highest shape of a dict with `Word::Block` values, which count down from here, below the
/// shapes that aren't numbered from the string shape.
const TOP_BLOCK_DICT: u64 = super::heap::SHAPE_BITS - 16;
/// How many kinds of block a dict's values can be.
const BLOCK_KINDS: u64 = 1 << 20;

/// The highest shape of a dict with `Word::InPlace` values, which count down from here as those
/// with `Word::Block` values do: just below theirs.
const TOP_IN_PLACE_DICT: u64 = TOP_BLOCK_DICT - BLOCK_KINDS * KEYS.len() as u64;
/// How many kinds of value a dict can hold in place.
const IN_PLACE_KINDS: u64 = 1 << 19;
/// How many kinds of key there are, which the shapes counted down from the top go round in.
const KEY_KINDS: u64 = KEYS.len() as u64;

/// The highest shape of a dict with `Word::InPlace` keys, which count down from here, below all
/// those. Its kinds of key times the kinds of value would be too many to give each pair a shape,
/// so a program numbers the pairs it has, in `Tables::dicts`.
const TOP_NUMBERED_DICT: u64 = TOP_IN_PLACE_DICT - IN_PLACE_KINDS * KEYS.len() as u64;
/// How many kinds of dict with keys in place a program can have.
const NUMBERED_KINDS: u64 = 1 << 20;
/// The shape just below every dict's that's counted down from the top.
const BELOW_COUNTED_DOWN: u64 = TOP_NUMBERED_DICT - NUMBERED_KINDS;

/// How many shapes dicts take, after the string shape.
pub const SHAPES: u64 = (KEYS.len() * VALUES.len()) as u64;

/// The shape of dicts with the keys and values `Tables::dicts` has at `number`, whose keys are
/// held in place, or `None` for more of those than a program can have.
pub fn numbered_shape(number: usize) -> Option<u64> {
    let number = u64::try_from(number).ok()?;
    (number < NUMBERED_KINDS).then_some(TOP_NUMBERED_DICT - number)
}

/// The shape of dicts with these keys and values, counted from the string shape, or `None`
/// for a pair native dicts don't hold, or one with keys in place, which goes by its number (see
/// [`numbered_shape`]).
pub fn shape(str_shape: u64, key: Word, value: Word) -> Option<u64> {
    let plain = |word| if let Word::Plain(_) = word { Word::Plain(0) } else { word };
    // A key held by a block, like a list, is as a plain struct's is: its block says what it is.
    let key = if let Word::Block(_) = key { Word::Plain(0) } else { plain(key) };
    let key = KEYS.iter().position(|word| *word == key)?;
    let count = u64::try_from(KEYS.len()).ok()?;
    if let Word::Block(number) = value {
        return Some(TOP_BLOCK_DICT - u64::from(number) * count - u64::try_from(key).ok()?);
    }
    if let Word::InPlace(number) = value {
        let number = u64::from(number);
        return (number < IN_PLACE_KINDS)
            .then_some(TOP_IN_PLACE_DICT - number * count - u64::try_from(key).ok()?);
    }
    let value = VALUES.iter().position(|word| *word == plain(value))?;
    u64::try_from(key * VALUES.len() + value).ok().map(|at| str_shape + 1 + at)
}

/// What a dict's block holds, when it is a dict's.
fn kind(state: &State, block: &[u64]) -> Option<(Word, Word)> {
    layout(state, block).map(|layout| (layout.key, layout.value))
}

/// How a dict's entries are laid out: what its keys and values are, and how many words an
/// entry takes, a hash, then the key's words, then the value's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Layout {
    key: Word,
    value: Word,
    /// How many words an entry takes. A layout holds this and `value_at` as half a word each, no
    /// more than it held when every value was a word: with anything more, the calls for a one-word
    /// dict built it on the stack and passed it through memory, 30 instructions a call.
    width: u32,
    /// Where an entry's value is, from the entry's start: after its hash and its key's words.
    value_at: u32,
}

impl Layout {
    /// The layout of entries with a key of `key_words` words and a value of `value_words`.
    fn of(key: Word, value: Word, key_words: usize, value_words: usize) -> Option<Layout> {
        let value_at = u32::try_from(1 + key_words).ok()?;
        Some(Layout { key, value, width: value_at.checked_add(u32::try_from(value_words).ok()?)?, value_at })
    }

    /// How many words an entry takes.
    fn width(self) -> usize {
        usize::try_from(self.width).unwrap_or(usize::MAX)
    }

    /// Where an entry's value is, from the entry's start.
    fn value_at(self) -> usize {
        usize::try_from(self.value_at).unwrap_or(usize::MAX)
    }

    /// How many words the value takes: one, but for a value held in place.
    fn value_words(self) -> usize {
        self.width() - self.value_at()
    }

    /// Whether the value is held in the entry as its own words (`Word::InPlace`).
    fn in_place(self) -> bool {
        matches!(self.value, Word::InPlace(_))
    }
}

/// How a dict's block lays out its entries, when it is a dict's.
#[inline]
fn layout(state: &State, block: &[u64]) -> Option<Layout> {
    shape_layout(state, shape_word(block)?)
}

/// How a dict of this shape lays out its entries, when the shape is a dict's.
///
/// Every call the runtime takes for a dict starts here, so the two kinds every program has, a
/// dict of one-word values and a dict of blocks, are read in a few tests where the call is:
/// neither goes through a function of its own. A dict of values in place asks only how wide its
/// kind is, which comes back in a register: a whole layout handed back from a function comes
/// through memory, and the other kinds' then go through it too.
#[inline]
fn shape_layout(state: &State, shape: u64) -> Option<Layout> {
    let (key, value) = if shape <= BELOW_COUNTED_DOWN {
        // Numbered up from the string's shape.
        let at = usize::try_from(shape.checked_sub(state.tables.str_shape + 1)?).ok()?;
        (*KEYS.get(at / VALUES.len())?, *VALUES.get(at % VALUES.len())?)
    } else if shape > TOP_IN_PLACE_DICT {
        // Of blocks, counted down from the top. Anything above is no dict's.
        let at = TOP_BLOCK_DICT.checked_sub(shape)?;
        let key = *KEYS.get(usize::try_from(at % KEY_KINDS).ok()?)?;
        (key, Word::Block(u32::try_from(at / KEY_KINDS).ok()?))
    } else if shape <= TOP_NUMBERED_DICT {
        return numbered_layout(state, TOP_NUMBERED_DICT - shape).copied();
    } else {
        // Of values in place, counted down from below those: an entry is as wide as its key and
        // the value's kind.
        let at = TOP_IN_PLACE_DICT - shape;
        let key = *KEYS.get(usize::try_from(at % KEY_KINDS).ok()?)?;
        let number = u32::try_from(at / KEY_KINDS).ok()?;
        let value_words = words_in_place(state, number)?;
        return Layout::of(key, Word::InPlace(number), one_kind_of_key_words(key), value_words);
    };
    Layout::of(key, value, one_kind_of_key_words(key), 1)
}

/// How many words a key that's not held in place takes: a string's three, or one.
fn one_kind_of_key_words(key: Word) -> usize {
    if key == Word::Text { HEADER_ENTRY_WORDS - 2 } else { 1 }
}

/// How a dict with keys in place lays out its entries, by the number of its keys and values in
/// `Tables::dicts`, when the run has it. Out of line, and given back by where it is, so reading
/// the other kinds' layouts stays a few tests.
#[inline(never)]
fn numbered_layout(state: &State, number: u64) -> Option<&Layout> {
    let layouts = state.numbered_dicts.get_or_init(|| {
        let laid = |(key, value): &(Word, Word)| {
            let words = |word: Word| match word {
                // A key may have no words, as a struct with no fields has: every one is equal.
                Word::InPlace(number) => {
                    state.tables.elements.get(usize::try_from(number).ok()?).map(|element| element.words())
                }
                word => Some(one_kind_of_key_words(word)),
            };
            let value_words = words(*value).filter(|words| *words > 0)?;
            Layout::of(*key, *value, words(*key)?, value_words)
        };
        state.tables.dicts.iter().map(laid).collect()
    });
    layouts.get(usize::try_from(number).ok()?)?.as_ref()
}

/// How many words a value of this kind takes held in place: as many as its kind of item takes in
/// a list. Nothing for a kind the run doesn't have, or one of no words, which is no value a dict
/// can find again. Out of line, so reading the other kinds' layouts stays a few tests.
#[inline(never)]
fn words_in_place(state: &State, number: u32) -> Option<usize> {
    let number = usize::try_from(number).ok()?;
    // Worked out once a run for every kind it has, and looked up after: a kind's width is a walk
    // over its type, 84 instructions for a struct of two ints, on every call for such a dict.
    let widths = state
        .value_widths
        .get_or_init(|| state.tables.elements.iter().map(|element| element.words()).collect());
    let words = match widths.get(number) {
        Some(words) => *words,
        None => state.tables.elements.get(number)?.words(),
    };
    Some(words).filter(|words| *words > 0)
}

/// What the keys and values of a dict of this shape are, when the shape is a dict's whose keys
/// aren't held in place. Native code inlines this into its loops, so its tests are in the order that
/// leaves `k_nucleotide` fastest: with the first two the other way about, it took 6% longer.
fn shape_kinds(str_shape: u64, shape: u64) -> Option<(Word, Word)> {
    let count = u64::try_from(KEYS.len()).ok()?;
    if shape > TOP_NUMBERED_DICT {
        if shape > TOP_BLOCK_DICT {
            return None;
        }
        let (top, in_place) =
            if shape > TOP_IN_PLACE_DICT { (TOP_BLOCK_DICT, false) } else { (TOP_IN_PLACE_DICT, true) };
        let at = top - shape;
        let key = *KEYS.get(usize::try_from(at % count).ok()?)?;
        let number = u32::try_from(at / count).ok()?;
        return Some((key, if in_place { Word::InPlace(number) } else { Word::Block(number) }));
    }
    // One whose keys are in place is far past the last pair of a key and a value.
    let at = usize::try_from(shape.checked_sub(str_shape + 1)?).ok()?;
    Some((*KEYS.get(at / VALUES.len())?, *VALUES.get(at % VALUES.len())?))
}

/// The kind of item a key or a value held in place is laid out as.
fn element_in_place(state: &State, value: Word) -> Option<std::rc::Rc<Element>> {
    let Word::InPlace(number) = value else { return None };
    state.tables.elements.get(usize::try_from(number).ok()?).cloned()
}

/// An entry's key: its words between the hash and the value.
fn key_of(layout: Layout, entry: &[u64]) -> &[u64] {
    entry.get(1..layout.value_at()).unwrap_or_default()
}

/// An entry's value, when it's one word: the entry's last.
fn value_of(entry: &[u64]) -> u64 {
    entry.last().copied().unwrap_or(0)
}

/// An entry's value as its words: one, or as many as a value held in place takes.
fn value_words(layout: Layout, entry: &[u64]) -> &[u64] {
    entry.get(layout.value_at()..).unwrap_or_default()
}

/// The block a key is held in, when its kind is held in one: a one-word key's address.
fn key_block(key_word: Word, key: &[u64]) -> Option<u64> {
    match key {
        [address] if key_word.owned() => Some(*address),
        [a, b, c] if key_word == Word::Text => super::text::block_of(&[*a, *b, *c]),
        _ => None,
    }
}

pub(super) fn is_dict(state: &State, block: &[u64]) -> bool {
    kind(state, block).is_some()
}

/// Whether a block is a set's: a dict's whose keys have nothing for values.
#[cfg(any(test, feature = "audit"))]
pub(super) fn is_set(state: &State, block: &[u64]) -> bool {
    kind(state, block).is_some_and(|(_, value)| value == Word::Nothing)
}

/// How many keys a table with `slots` slots holds before it grows: a quarter as many as its slots,
/// and two more, so the smallest table holds six. The fuller a table, the more slots a lookup walks
/// past, and the worse the processor guesses how many: at three quarters full, `struct_keys` and
/// `k_nucleotide` took a fifth longer than at half, and at half they took a twentieth longer than
/// now. A slot is only 4 bytes, and a block has room for only as many entries as its table holds, so
/// emptier slots don't make programs hold more. Native code works it out the same way.
pub fn capacity(slots: usize) -> usize {
    slots / 4 + 2
}

/// An int key's hash. Native code works it out the same way.
pub fn hash_int(key: u64) -> u64 {
    finish(folded_by(key ^ hash_keys().seed, INT_MIX))
}

/// A string key's hash, from its length in bytes and its words of text: its bytes packed
/// little-endian eight to a word, from its first byte, the last word padded with zero bytes,
/// as its block holds them. Native code works it out the same way, for a slice of a string too,
/// so this mustn't change without changing them.
pub fn hash_text(length: u64, words: &[u64]) -> u64 {
    finish(words.iter().fold(length ^ hash_keys().seed, |hash, word| folded(hash ^ word)))
}

/// A plain struct key's hash, from its words. Native code works it out the same way.
pub fn hash_words(words: &[u64]) -> u64 {
    hash_text(u64::try_from(words.len()).unwrap_or(0), words)
}

/// One step of the fast hash: a product's low half and its high half, one over the other. A bit
/// of what's hashed changes only bits above it in the low half, and only bits below it in the high
/// half, so every bit counts in the low ones, which pick a key's slot. With the low half alone,
/// keys that differ in a word's last bytes, as `key 1` and `key 2` do, or floats, all landed near
/// each other, and a lookup walked past hundreds.
pub(crate) fn folded(hash: u64) -> u64 {
    folded_by(hash, MIX)
}

/// `folded`, with the number to multiply by.
fn folded_by(hash: u64, multiplier: u64) -> u64 {
    let product = u128::from(hash) * u128::from(multiplier);
    let half = |bits: u128| u64::try_from(bits & u128::from(u64::MAX)).unwrap_or(0);
    half(product) ^ half(product >> 64)
}

/// A hash as an entry holds it: its top bit is clear, which a removed entry's never is.
fn finish(hash: u64) -> u64 {
    hash >> 1
}

/// `dict[key]`'s entry for a plain key that's hashed by what it holds, or 0. The key's block stays
/// the caller's.
pub extern "C" fn find_by_value(dict: i64, key: i64) -> i64 {
    with(|state| {
        let Some(block) = u64::try_from(dict).ok().and_then(|at| state.heap.block(at)) else { return 0 };
        let Some(layout) = layout(state, block) else { return 0 };
        let word = [key.cast_unsigned()];
        let hash = hash_key(state, layout.key, &word, Hashing::of(block));
        match find(state, block, layout, &word, hash) {
            Probe::Found(entry) => {
                let mask = block.get(4).and_then(|mask| usize::try_from(*mask).ok()).unwrap_or(0);
                let at = DICT_HEADER_WORDS + slot_words(mask + 1) + entry * layout.width();
                block.get(at).map_or(0, |place| i64::try_from(std::ptr::from_ref(place).addr()).unwrap_or(0))
            }
            Probe::Empty(_) => 0,
        }
    })
}

/// A float key's bits as they compare and hash: floats have one equality, with `-0.0` the same as
/// `0.0` and every NaN the same.
fn float_key(bits: u64) -> u64 {
    let value = f64::from_bits(bits);
    if value == 0.0 {
        0
    } else if value.is_nan() {
        f64::NAN.to_bits()
    } else {
        bits
    }
}

fn hash_key(state: &State, key_word: Word, key: &[u64], how: Hashing) -> u64 {
    let first = key.first().copied().unwrap_or(0);
    let one_word = |word: u64| match how {
        Hashing::Fast => hash_int(word),
        Hashing::Strong => strong_hash(1, &[word]),
    };
    if matches!(key_word, Word::Float | Word::F32) {
        return one_word(float_key(first));
    }
    if let Word::Plain(_) = key_word {
        let block = state.heap.block(first).unwrap_or_default();
        // A key in a block holds floats or blocks, or is one, as a list is, so it goes by what it
        // holds and not by its words.
        if shape_word(block) != Some(super::heap::BYTES_SHAPE) {
            // Read into a tree, hashed and let go of with a call for each level it holds, which
            // takes as much stack as the key is deep.
            return super::heap::with_room_to_read(|| {
                let value = super::heap::read_block(state, first);
                match how {
                    Hashing::Fast => {
                        finish(crate::pairs::hash_with(hash_keys().seed, crate::pairs::mixed, &value))
                    }
                    Hashing::Strong => {
                        crate::pairs::hash_with(0, |hash, word| strong_step(hash, word), &value) >> 1
                    }
                }
            });
        }
        // Bytes go by their length and the words it takes up, as they're compared, not by any
        // room after them.
        return hash_key_words(&super::bytes::words_of(block), how);
    }
    if let Word::InPlace(_) = key_word {
        return hash_key_words(key, how);
    }
    match key_word {
        Word::Str => hash_block_text(state, first, how),
        Word::Text => hash_header(state, key, how),
        _ => one_word(first),
    }
}

/// The hash of a key that goes by its words, however many it has. Native code works it out the
/// same way.
fn hash_key_words(words: &[u64], how: Hashing) -> u64 {
    match how {
        Hashing::Fast => hash_words(words),
        Hashing::Strong => strong_hash(u64::try_from(words.len()).unwrap_or(0), words),
    }
}

/// A key held in a block, hashed both ways, as a dict would, for tests.
#[cfg(test)]
pub(super) fn block_key_hashes(state: &State, address: u64) -> (u64, u64) {
    let hashed = |how| hash_key(state, Word::Plain(0), &[address], how);
    (hashed(Hashing::Fast), hashed(Hashing::Strong))
}

/// The hash of the string in a block.
fn hash_block_text(state: &State, address: u64, how: Hashing) -> u64 {
    let block = state.heap.block(address).unwrap_or_default();
    let length = block.get(2).copied().unwrap_or(0);
    let words = usize::try_from(length).unwrap_or(0).div_ceil(8);
    text_hash(how, length, block.get(TEXT_HEADER_WORDS..TEXT_HEADER_WORDS + words).unwrap_or_default())
}

/// The hash of a string held as its header: an inline one's words are its bytes packed as a
/// block packs them, once byte 23 is cleared, so both forms hash alike.
fn hash_header(state: &State, key: &[u64], how: Hashing) -> u64 {
    let Ok(&[a, b, c]) = <&[u64; 3]>::try_from(key) else { return 0 };
    if let Some(address) = super::text::block_of(&[a, b, c]) {
        return hash_block_text(state, address, how);
    }
    let length = (c >> 56) & 0x7f;
    let words = [a, b, c & (u64::MAX >> 8)];
    debug_assert!(
        words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .skip(usize::try_from(length).unwrap_or(0))
            .all(|byte| byte == 0),
        "an inline header is zero after its bytes"
    );
    text_hash(how, length, words.get(..usize::try_from(length).unwrap_or(0).div_ceil(8)).unwrap_or_default())
}

fn keys_equal(state: &State, key_word: Word, a: &[u64], b: &[u64]) -> bool {
    match (a, b) {
        ([a], [b]) if matches!(key_word, Word::Float | Word::F32) => float_key(*a) == float_key(*b),
        ([a], [b]) => a == b || (key_word.owned() && same(state, *a, *b)),
        // Equal strings have the same form, so inline headers are equal exactly when their
        // words are, and only two blocks need their bytes compared.
        _ => {
            a == b
                || matches!((key_block(key_word, a), key_block(key_word, b)), (Some(a), Some(b)) if same(state, a, b))
        }
    }
}

/// The live entries of a dict's block, in order, one after another, each `width` words: its
/// hash, its key and its value.
fn entries(block: &[u64], width: usize) -> Vec<u64> {
    let words = entry_words(block, width);
    let mut live = Vec::with_capacity(words.len());
    match width {
        3 => live_entries::<3>(words, &mut live),
        4 => live_entries::<4>(words, &mut live),
        5 => live_entries::<5>(words, &mut live),
        6 => live_entries::<6>(words, &mut live),
        _ => {
            for entry in entries_in_place(block, width) {
                live.extend_from_slice(entry);
            }
        }
    }
    live
}

/// How many words a table's slots take, two to a word.
fn slot_words(slots: usize) -> usize {
    slots / 2
}

/// Where a dict's entries start among its block's words.
fn entries_at(block: &[u64]) -> usize {
    let slots = block.get(4).map_or(0, |mask| usize::try_from(*mask).unwrap_or(0) + 1);
    DICT_HEADER_WORDS + slot_words(slots)
}

/// The entry a slot is taken by, or `None` for an empty one. Of a word's two slots the first is its
/// low half, which comes first in memory on every processor Fennec builds for: native code reads a
/// slot as 32 bits of its own.
fn slot_entry(block: &[u64], slot: usize) -> Option<usize> {
    let word = block.get(DICT_HEADER_WORDS + slot / 2)?;
    usize::try_from(word >> (32 * (slot % 2)) & HALF).ok()?.checked_sub(1)
}

/// The word an empty slot is in, and what that word is once the slot is taken by `entry`.
fn slot_taken(block: &[u64], slot: usize, entry: usize) -> Option<(usize, u64)> {
    let at = DICT_HEADER_WORDS + slot / 2;
    let number = u64::try_from(entry + 1).ok()?;
    Some((at, block.get(at)? + (number << (32 * (slot % 2)))))
}

/// Has an empty slot taken by `entry`.
fn take_slot(block: &mut [u64], slot: usize, entry: usize) -> Option<()> {
    let (at, word) = slot_taken(block, slot, entry)?;
    *block.get_mut(at)? = word;
    Some(())
}

/// The words of every entry a dict's block has used, those removed since among them.
fn entry_words(block: &[u64], width: usize) -> &[u64] {
    let start = entries_at(block);
    block.get(start..start + entries_used(block) * width).unwrap_or_default()
}

/// The live entries of a dict's block, in order, each its words where they are in the block.
fn entries_in_place(block: &[u64], width: usize) -> impl Iterator<Item = &[u64]> {
    entry_words(block, width).chunks_exact(width).filter(|entry| entry.first() != Some(&REMOVED))
}

/// The live entries of `N` words each, added to `live`. A width known here copies an entry in
/// a few moves, where a slice's copy is a call.
fn live_entries<const N: usize>(words: &[u64], live: &mut Vec<u64>) {
    for entry in words.as_chunks::<N>().0 {
        if entry.first() != Some(&REMOVED) {
            live.extend(entry.iter().copied());
        }
    }
}

/// A block holding `entries`, each `width` words, owned once, with room for at least `room`
/// keys.
fn build(
    state: &mut State,
    (shape, how): (u64, Hashing),
    width: usize,
    entries: &[u64],
    room: usize,
) -> Box<[u64]> {
    let live = entries.len() / width;
    let (mut block, slots) = with_room(state, width, live, room);
    fill(state, &mut block, (shape, slots, how), width, entries);
    block
}

/// Fills in a new block, as `place_entries` does. Should a probe get too long, it starts over with
/// the strong hash.
fn fill(
    state: &State,
    block: &mut [u64],
    (shape, slots, how): (u64, usize, Hashing),
    width: usize,
    entries: &[u64],
) {
    if place_entries(block, (shape, slots, how), width, entries) {
        return;
    }
    let Some(layout) = shape_layout(state, shape) else { return };
    let strong = strongly_hashed(state, layout, entries.to_vec());
    block.fill(0);
    let placed = place_entries(block, (shape, slots, Hashing::Strong), width, &strong);
    debug_assert!(placed, "the strong hash places everything");
}

/// Entries with each key's hash changed to its strong one.
fn strongly_hashed(state: &State, layout: Layout, mut entries: Vec<u64>) -> Vec<u64> {
    for entry in entries.chunks_exact_mut(layout.width()) {
        let hash = hash_key(state, layout.key, key_of(layout, entry), Hashing::Strong);
        if let Some(first) = entry.first_mut() {
            *first = hash;
        }
    }
    entries
}

/// Changes a dict nothing else holds to the strong hash, in its own block.
fn strengthen(state: &mut State, at: u64, layout: Layout) -> Option<()> {
    let block = state.heap.block(at)?;
    let shape = shape_word(block)?;
    let slots = usize::try_from(*block.get(4)?).ok()? + 1;
    let live = entries(block, layout.width());
    let strong = strongly_hashed(state, layout, live);
    let block = state.heap.block_mut(at)?;
    block.fill(0);
    place_entries(block, (shape, slots, Hashing::Strong), layout.width(), &strong);
    Some(())
}

/// How many slots a new table has, with room for at least `room` keys and all `live`: as many as
/// there can be, when `room` is more than a slot can count to and `live` isn't. `None` when `live`
/// is too, past two thousand million keys, which take 80 gigabytes.
fn slots_for(live: usize, room: usize) -> Option<usize> {
    let countable = |slots| u64::try_from(capacity(slots)).is_ok_and(|most| most <= HALF);
    let mut slots = MIN_SLOTS;
    while capacity(slots) < room.max(live) && countable(slots * 2) {
        slots *= 2;
    }
    let holds = capacity(slots);
    (holds >= room.max(live) || holds > live).then_some(slots)
}

/// How many keys a dict holding `live` that's to hold more is given room for. A full one's slots go
/// up four times, not twice: twice, with more moves and a fuller table, took 3 to 7% longer in
/// `dicts`, `struct_keys` and `pathfind`, and seldom held less.
fn grown_room(live: usize) -> usize {
    2 * (live + 1)
}

/// A dict's new block, not filled in yet, with room for at least `room` keys and all `live`.
fn with_room(state: &mut State, width: usize, live: usize, room: usize) -> (Box<[u64]>, usize) {
    let Some(slots) = slots_for(live, room) else { super::heap::too_big() };
    let before = DICT_HEADER_WORDS + slot_words(slots);
    (state.heap.fresh(super::heap::words_for(before, capacity(slots), width)), slots)
}

/// Fills in a new block with its header and `entries`, each `width` words and none removed, in
/// one copy, then finds each one's slot by its hash. False if a dict hashed the fast way got a
/// probe too long, stopping there.
fn place_entries(
    block: &mut [u64],
    (shape, slots, how): (u64, usize, Hashing),
    width: usize,
    entries: &[u64],
) -> bool {
    let live = entries.len() / width.max(1);
    let count = |n: usize| u64::try_from(n).unwrap_or(0);
    if let Some(header) = block.get_mut(..DICT_HEADER_WORDS) {
        header.copy_from_slice(&[1, shape, count(live), count(live), count(slots - 1), how.word()]);
    }
    let start = DICT_HEADER_WORDS + slot_words(slots);
    let Some(moved) = block.get_mut(start..start + entries.len()) else { return true };
    moved.copy_from_slice(entries);
    let (taken, moved) = block.split_at_mut(start);
    for (at, entry) in moved.chunks_exact(width.max(1)).take(live).enumerate() {
        let hash = entry.first().copied().unwrap_or(0);
        let mut slot = usize::try_from(hash).unwrap_or(0) & (slots - 1);
        while slot_entry(taken, slot).is_some() {
            slot = (slot + 1) & (slots - 1);
            if how == Hashing::Fast && too_far(hash, slot, slots - 1) {
                return false;
            }
        }
        let took = take_slot(taken, slot, at);
        debug_assert!(took.is_some(), "an empty slot is one of the block's");
    }
    true
}

/// A bigger block for a dict nothing else holds, its entries copied once straight across, and the
/// old block gone, as they've all moved.
fn grown(state: &mut State, at: u64, shape: u64, width: usize) -> Option<u64> {
    let live = usize::try_from(*state.heap.block(at)?.get(2)?).ok()?;
    let (mut new, new_slots) = with_room(state, width, live, grown_room(live));
    let block = state.heap.block(at)?;
    let slots = usize::try_from(*block.get(4)?).ok()? + 1;
    let used = usize::try_from(*block.get(3)?).ok()?;
    let start = DICT_HEADER_WORDS + slot_words(slots);
    let how = Hashing::of(block);
    let words = block.get(start..start + used * width)?;
    // With nothing removed, the entries move across as they are; otherwise those left are
    // gathered first.
    if used == live {
        fill(state, &mut new, (shape, new_slots, how), width, words);
    } else {
        let kept: Vec<u64> = words
            .chunks_exact(width)
            .filter(|entry| entry.first() != Some(&REMOVED))
            .flatten()
            .copied()
            .collect();
        fill(state, &mut new, (shape, new_slots, how), width, &kept);
    }
    state.heap.discard(at);
    u64::try_from(state.heap.insert(new)).ok()
}

/// Where a key is: the number of its entry, or of the empty slot where it would go.
enum Probe {
    Found(usize),
    Empty(usize),
}

fn find(state: &State, block: &[u64], layout: Layout, key: &[u64], hash: u64) -> Probe {
    let mask = block.get(4).and_then(|mask| usize::try_from(*mask).ok()).unwrap_or(0);
    let start = DICT_HEADER_WORDS + slot_words(mask + 1);
    let mut slot = usize::try_from(hash).unwrap_or(0) & mask;
    loop {
        let Some(entry) = slot_entry(block, slot) else { return Probe::Empty(slot) };
        let at = start + entry * layout.width();
        if block.get(at) == Some(&hash)
            && block
                .get(at + 1..at + layout.value_at())
                .is_some_and(|other| keys_equal(state, layout.key, other, key))
        {
            return Probe::Found(entry);
        }
        slot = (slot + 1) & mask;
    }
}

/// Where entry number `entry`'s value is in a dict's block.
fn value_place(block: &[u64], layout: Layout, entry: usize) -> Option<usize> {
    let mask = usize::try_from(*block.get(4)?).ok()?;
    Some(DICT_HEADER_WORDS + slot_words(mask + 1) + entry * layout.width() + layout.value_at())
}

/// How many words of a string key's text are packed on the stack to look it up: 128 bytes.
const KEY_WORDS: usize = 16;

/// A string key's text to look for, packed eight bytes to a word as a string's block packs it,
/// the last word padded with zeros, with its length in bytes and in characters. Short ones are
/// packed on the stack, so looking one up makes nothing.
struct KeyText {
    short: [u64; KEY_WORDS],
    long: Vec<u64>,
    length: usize,
    chars: usize,
}

impl KeyText {
    /// The `length` bytes of `words` from byte `start` on, as a key of `chars` characters.
    fn packed(words: &[u64], start: usize, length: usize, chars: usize) -> KeyText {
        let count = length.div_ceil(8);
        // The bytes of word `number`, with zeros past the text's end.
        let word = |number: usize| {
            let left = length - number * 8;
            let mask = if left >= 8 { u64::MAX } else { (1_u64 << (left * 8)) - 1 };
            super::text::eight_bytes_at(words, start + number * 8) & mask
        };
        let mut key = KeyText { short: [0; KEY_WORDS], long: Vec::new(), length, chars };
        if count <= KEY_WORDS {
            for (number, place) in key.short.iter_mut().enumerate().take(count) {
                *place = word(number);
            }
        } else {
            key.long = (0..count).map(word).collect();
        }
        key
    }

    /// Its words, as a string's block holds them after its header.
    fn words(&self) -> &[u64] {
        let count = self.length.div_ceil(8);
        if count <= KEY_WORDS { self.short.get(..count).unwrap_or_default() } else { &self.long }
    }

    /// Its bytes, for a key made new.
    fn bytes(&self) -> Vec<u8> {
        self.words().iter().flat_map(|word| word.to_le_bytes()).take(self.length).collect()
    }
}

/// How many characters the `length` bytes of `words` from byte `start` on hold: the bytes that
/// start one, as every byte but UTF-8's continuation bytes does.
fn chars_in(words: &[u64], start: usize, length: usize) -> usize {
    (start..start + length).filter(|at| super::text::eight_bytes_at(words, *at) & 0xC0 != 0x80).count()
}

/// `text[from:to]`, with positions in characters clamped the way slicing clamps them, as a
/// string key's block would hold it, read from the text's own words.
fn slice_of(state: &State, text: i64, from: i64, to: i64) -> Option<KeyText> {
    let block = state.heap.block(u64::try_from(text).ok()?)?;
    if !super::heap::is_text(state, block) {
        return None;
    }
    let length = usize::try_from(*block.get(2)?).ok()?;
    let chars = usize::try_from(*block.get(3)?).ok()?;
    let count = i64::try_from(chars).ok()?;
    let bound = |at: i64, missing: i64| {
        let at = if at == i64::MIN { missing } else { at };
        let at = if at < 0 { at + count } else { at };
        usize::try_from(at.clamp(0, count)).unwrap_or(0)
    };
    let (from, to) = (bound(from, 0), bound(to, count));
    let to = to.max(from);
    let words = block.get(TEXT_HEADER_WORDS..TEXT_HEADER_WORDS + length.div_ceil(8))?;
    if length == chars {
        // ASCII: a character is a byte.
        return Some(KeyText::packed(words, from, to - from, to - from));
    }
    // Where character `wanted` starts, in bytes: the start of the `wanted`th byte that starts
    // one, or the text's end.
    let starts = (0..length).filter(|at| super::text::eight_bytes_at(words, *at) & 0xC0 != 0x80);
    let mut starts = starts.chain(std::iter::once(length));
    let first = starts.nth(from)?;
    let last = if to == from { first } else { starts.nth(to - from - 1)? };
    Some(KeyText::packed(words, first, last - first, to - from))
}

/// Where a string key with this text is in a dict of string keys, comparing hashes first
/// and then the key's length and words, with no key of its own made.
fn find_text(state: &State, block: &[u64], key: &KeyText) -> Option<(Probe, u64)> {
    let layout = layout(state, block)?;
    let width = layout.width();
    let words = key.words();
    let short = (key.length <= super::text::INLINE_BYTES)
        .then(|| super::text::inline_from_words(words, 0, key.length));
    let length = u64::try_from(key.length).ok()?;
    let chars = key.chars;
    let hash = text_hash(Hashing::of(block), length, words);
    let mask = usize::try_from(*block.get(4)?).ok()?;
    let start = DICT_HEADER_WORDS + slot_words(mask + 1);
    let header = [length, u64::try_from(chars).ok()?];
    let mut slot = usize::try_from(hash).unwrap_or(0) & mask;
    loop {
        let Some(entry) = slot_entry(block, slot) else {
            return Some((Probe::Empty(slot), hash));
        };
        let at = start + entry * width;
        if block.get(at) == Some(&hash) {
            let same_block = |address: u64| {
                state.heap.block(address).is_some_and(|key| {
                    key.get(2..4) == Some(&header[..])
                        && key.get(TEXT_HEADER_WORDS..TEXT_HEADER_WORDS + words.len()) == Some(words)
                })
            };
            let same_text = match block.get(at + 1..at + layout.value_at()) {
                // A key held as its header: inline ones are equal exactly when their words are.
                Some(&[a, b, c]) if layout.key == Word::Text => match super::text::block_of(&[a, b, c]) {
                    Some(address) => same_block(address),
                    None => short == Some([a, b, c]),
                },
                Some(&[address]) => same_block(address),
                _ => false,
            };
            if same_text {
                return Some((Probe::Found(entry), hash));
            }
        }
        slot = (slot + 1) & mask;
    }
}

/// `dict.get(text[from:to])` for a dict of string keys, with no string made for the key: the
/// address of the key's value word, to read straight away, or 0 if the key isn't there.
pub extern "C" fn find_slice(dict: i64, text: i64, from: i64, to: i64) -> i64 {
    with(|state| {
        let slice = slice_of(state, text, from, to)?;
        let block = state.heap.block(u64::try_from(dict).ok()?)?;
        if !matches!(kind(state, block)?.0, Word::Str | Word::Text) {
            return None;
        }
        let (Probe::Found(entry), _) = find_text(state, block, &slice)? else { return Some(0) };
        let word = value_place(block, layout(state, block)?, entry)?;
        i64::try_from(block.as_ptr().addr() + word * 8).ok()
    })
    .unwrap_or(0)
}

/// A new string key's words for a dict holding this kind of key, made from its bytes: its
/// header, inline when it fits, or else the address of a new block, owned once.
fn new_key(state: &mut State, key_word: Word, (bytes, chars): (&[u8], usize)) -> Vec<u64> {
    if key_word == Word::Text && bytes.len() <= super::text::INLINE_BYTES {
        return super::text::inline(bytes).to_vec();
    }
    let address = text_from_bytes(state, bytes, chars).cast_unsigned();
    if key_word == Word::Text {
        return vec![address, u64::try_from(bytes.len()).unwrap_or(0), 0];
    }
    vec![address]
}

/// Adds the key `text[from:to]` with `value`, for a caller that has just looked for the key and
/// not found it: the key's block is made straight from the text's, with no looking first. A key
/// that's there after all is still found, by `set_in`, and its value changed.
pub extern "C" fn add_new_slice(dict: i64, text: i64, from: i64, to: i64, value: i64) -> i64 {
    super::made(
        "fennec_dict_add_new_slice",
        with(|state| {
            let held_as_headers = state
                .heap
                .block(u64::try_from(dict).ok()?)
                .and_then(|block| kind(state, block))
                .is_some_and(|(key, _)| key == Word::Text);
            if held_as_headers {
                if let Some(key) = ascii_slice_header(state, text, from, to) {
                    let value = value.cast_unsigned();
                    return set_inline(state, dict, key, value)
                        .or_else(|| set_words(state, dict, &key, value));
                }
                let slice = slice_of(state, text, from, to)?;
                let key = new_key(state, Word::Text, (&slice.bytes(), slice.chars));
                return set_words(state, dict, &key, value.cast_unsigned());
            }
            let key = slice_key(state, text, from, to)?;
            set_in(state, dict, key, value)
        })
        .unwrap_or(dict),
    )
}

/// The inline header of `text[from:to]`, for an ASCII string whose slice fits in one, made
/// from the few words of the string that hold it.
fn ascii_slice_header(state: &State, text: i64, from: i64, to: i64) -> Option<[u64; 3]> {
    let block = state.heap.block(u64::try_from(text).ok()?)?;
    let (length, chars) = (*block.get(2)?, *block.get(3)?);
    if !super::heap::is_text(state, block) || length != chars {
        return None;
    }
    let count = i64::try_from(chars).ok()?;
    let bound = |at: i64, missing: i64| {
        let at = if at == i64::MIN { missing } else { at };
        let at = if at < 0 { at + count } else { at };
        usize::try_from(at.clamp(0, count)).unwrap_or(0)
    };
    let (from, to) = (bound(from, 0), bound(to, count));
    let size = to.max(from) - from;
    if size > super::text::INLINE_BYTES {
        return None;
    }
    let mut bytes = [0_u8; 40];
    let words = block.get(TEXT_HEADER_WORDS + from / 8..TEXT_HEADER_WORDS + (from + size).div_ceil(8))?;
    for (at, word) in words.iter().enumerate() {
        bytes.get_mut(at * 8..at * 8 + 8)?.copy_from_slice(&word.to_le_bytes());
    }
    Some(super::text::inline(bytes.get(from % 8..from % 8 + size)?))
}

/// A new string owned once of the characters `from..to` of a string, as `text[from:to]`
/// gives them. An ASCII string's bytes are copied a word at a time.
fn slice_key(state: &mut State, text: i64, from: i64, to: i64) -> Option<i64> {
    let address = u64::try_from(text).ok()?;
    let block = state.heap.block(address)?;
    let (length, chars) = (*block.get(2)?, *block.get(3)?);
    if super::heap::is_text(state, block) && length == chars {
        let count = i64::try_from(chars).ok()?;
        let bound = |at: i64, missing: i64| {
            let at = if at == i64::MIN { missing } else { at };
            let at = if at < 0 { at + count } else { at };
            usize::try_from(at.clamp(0, count)).unwrap_or(0)
        };
        let (from, to) = (bound(from, 0), bound(to, count));
        let to = to.max(from);
        let kept = u64::try_from(to - from).ok()?;
        return super::strings::ascii_part_of(state, address, (from, to), kept);
    }
    let slice = slice_of(state, text, from, to)?;
    Some(text_from_bytes(state, &slice.bytes(), slice.chars))
}

/// A string key given as its header (see `super::text`), read from the header itself or from
/// its block, with no block made.
fn header_text(state: &State, header: &[u64; 3]) -> Option<KeyText> {
    if super::text::block_of(header).is_none() {
        let length = super::text::inline_length(header);
        return Some(KeyText::packed(header, 0, length, chars_in(header, 0, length)));
    }
    let block = state.heap.block(super::text::block_of(header)?)?;
    let length = usize::try_from(*block.get(2)?).ok()?;
    let chars = usize::try_from(*block.get(3)?).ok()?;
    let words = block.get(TEXT_HEADER_WORDS..TEXT_HEADER_WORDS + length.div_ceil(8))?;
    Some(KeyText::packed(words, 0, length, chars))
}

/// `dict[key] = value` for a dict of string keys, the key given as its header's words: takes
/// over the owners `dict`, `value` and a key in a block had, like `set`. A block is made for a
/// key held in its header only when the key is new.
pub extern "C" fn set_header(dict: i64, a: u64, b: u64, c: u64, value: i64) -> i64 {
    super::made(
        "fennec_dict_set_header",
        with(|state| set_by_header(state, dict, [a, b, c], value)).unwrap_or(dict),
    )
}

/// `set_header`, `None` having changed nothing for anything but a dict of string keys.
#[inline]
fn set_by_header(state: &mut State, dict: i64, header: [u64; 3], value: i64) -> Option<i64> {
    let at = u64::try_from(dict).ok()?;
    let block = state.heap.block(at)?;
    let (key_word, value_word) = kind(state, block)?;
    if key_word == Word::Text {
        // Both of these refuse a dict that holds its values in place.
        let value = value.cast_unsigned();
        return set_inline(state, dict, header, value).or_else(|| set_words(state, dict, &header, value));
    }
    let text = header_text(state, &header)?;
    // One word can't be written over a value held in place.
    if key_word != Word::Str || matches!(value_word, Word::InPlace(_)) {
        if matches!(value_word, Word::InPlace(_)) {
            doesnt_fit(SET_AS_A_WORD);
        }
        return None;
    }
    let owned = super::text::block_of(&header);
    if let (Some(&1), (Probe::Found(entry), _)) = (block.first(), find_text(state, block, &text)?) {
        let word = value_place(block, layout(state, block)?, entry)?;
        let old = std::mem::replace(state.heap.block_mut(at)?.get_mut(word)?, value.cast_unsigned());
        if value_word.owned() {
            release(state, old);
        }
        if let Some(key) = owned {
            release(state, key);
        }
        return Some(dict);
    }
    let key = match owned {
        Some(key) => key.cast_signed(),
        None => text_from_bytes(state, &text.bytes(), text.chars),
    };
    set_in(state, dict, key, value)
}

/// `dict.pop(key)` for a dict of string keys, the key given as its header's words, as `pop`
/// does it. The key's owner stays with the caller.
pub extern "C" fn pop_header(dict: i64, a: u64, b: u64, c: u64, start: i64, end: i64) -> i64 {
    pop_by_header::<false>(dict, [a, b, c], (start, end))
}

/// `pop_words` by a string key given as its header's words, for either kind of call.
#[inline]
fn pop_by_header<const IN_PLACE: bool>(dict: i64, [a, b, c]: [u64; 3], span: (i64, i64)) -> i64 {
    let held_as_headers = with(|state| {
        let block = state.heap.block(u64::try_from(dict).unwrap_or(0));
        block.and_then(|block| kind(state, block)).is_some_and(|(key, _)| key == Word::Text)
    });
    if held_as_headers {
        return pop_words::<IN_PLACE>(dict, &[a, b, c], Key::Lent, span);
    }
    let key = super::text::block(a, b, c);
    let popped = pop_words::<IN_PLACE>(dict, &[key.cast_unsigned()], Key::HandedOver, span);
    with(|state| release(state, key.cast_unsigned()));
    popped
}

/// A new empty dict of a shape, owned once, with room for `room` keys.
pub extern "C" fn new(shape: i64, room: i64) -> i64 {
    super::made_with("fennec_dict_new", |state| new_in(state, shape, room))
}

/// What `fennec_dict_new` does. A shape the runtime has no layout for is no dict's, which is a
/// bug in Fennec, in what native code passed, so the program stops. Made of one-word entries, as
/// such a dict once was, a dict of wider values lost every put, with nothing said.
fn new_in(state: &mut State, shape: i64, room: i64) -> i64 {
    let shape = u64::try_from(shape).unwrap_or(0);
    let width = if let Some(layout) = shape_layout(state, shape) {
        layout.width()
    } else {
        doesnt_fit(NO_SHAPE);
        // Only the fuzzer, which hands made-up shapes on purpose, gets here.
        ENTRY_WORDS
    };
    let block = build(state, (shape, Hashing::Fast), width, &[], usize::try_from(room).unwrap_or(0));
    state.heap.insert(block)
}

/// `dict[key] = value`: takes over the owners `dict`, `key` and `value` had, and gives back
/// the dict's. A dict with other owners is copied first, and a full one grows.
pub extern "C" fn set(dict: i64, key: i64, value: i64) -> i64 {
    super::made_with("fennec_dict_set", |state| set_in(state, dict, key, value).unwrap_or(dict))
}

fn set_in(state: &mut State, dict: i64, key: i64, value: i64) -> Option<i64> {
    set_words(state, dict, &[key.cast_unsigned()], value.cast_unsigned())
}

/// `fennec_dict_set_found(dict, entry, key, value)`: `dict[key] = value`, as `set` does, where native
/// code's lookup just found `key` at `entry`, the address of its entry, or 0. In a dict a lock's log
/// marked, with no other owner, as under `lock … as ref`, the value is written in place, what was
/// there saved in the log first, with no second search for the key. Only while `entry` is still one
/// of this dict's live entries, holding these key words: anything between the lookup and this that
/// grew, copied or changed the dict leaves `set` to do it.
pub extern "C" fn set_found(dict: i64, entry: i64, key: i64, value: i64) -> i64 {
    with(|state| {
        set_at_entry(state, dict, entry, &[key.cast_unsigned()], value.cast_unsigned())
            .or_else(|| set_in(state, dict, key, value))
            .unwrap_or(dict)
    })
}

/// `set_found`'s write in place, `None` having changed nothing for anything but a marked dict with
/// one owner whose live entry at `entry` holds `key`.
fn set_at_entry(state: &mut State, dict: i64, entry: i64, key: &[u64], value: u64) -> Option<i64> {
    let at = u64::try_from(dict).ok()?;
    let block = state.heap.block(at)?;
    if entry == 0 || !super::lists::marked_alone(block) {
        return None;
    }
    let layout = layout(state, block)?;
    if key.len() + 2 != layout.width() || layout.in_place() {
        return None;
    }
    let mask = usize::try_from(*block.get(4)?).ok()?;
    let used = usize::try_from(*block.get(3)?).ok()?;
    let start = DICT_HEADER_WORDS + slot_words(mask + 1);
    let bytes = usize::try_from(entry.cast_unsigned().checked_sub(at)?).ok()?;
    let word = (bytes % 8 == 0).then_some(bytes / 8)?;
    let number = word.checked_sub(start)?;
    if number % layout.width() != 0 || number / layout.width() >= used {
        return None;
    }
    if block.get(word) == Some(&REMOVED) || block.get(word + 1..word + layout.value_at()) != Some(key) {
        return None;
    }
    let owned = layout.value.owned();
    let old = noted_write(state, at, word + layout.value_at(), value, owned)?;
    if owned {
        release(state, old);
    }
    if let Some(address) = key_block(layout.key, key) {
        release(state, address);
    }
    if state.heap.counting() {
        FOUND_PUTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    Some(dict)
}

/// `fennec_proof_put_in_place(dict, entry)`, in a build that checks proofs: 1 when native code may
/// write a lock's put at `entry` without the runtime, as it does when it judged the dict and the
/// blocks on the way to it alone, and 0 when that was wrong: the dict must be a block this thread
/// holds, with exactly one owner and no mark, and `entry` one of its live entries.
pub extern "C" fn put_in_place_holds(dict: i64, entry: i64) -> i64 {
    with(|state| i64::from(live_entry_of_alone(state, dict, entry).is_some()))
}

fn live_entry_of_alone(state: &State, dict: i64, entry: i64) -> Option<()> {
    let at = u64::try_from(dict).ok()?;
    let block = state.heap.block(at)?;
    if block.first() != Some(&1) {
        return None;
    }
    let layout = layout(state, block)?;
    entry_word(block, at, layout, entry).map(|_| ())
}

/// The word in the dict's block at `at` where the entry native code holds the address of starts,
/// when that's one of the dict's live entries: the address `fennec_dict_set_found` takes.
fn entry_word(block: &[u64], at: u64, layout: Layout, entry: i64) -> Option<usize> {
    let mask = usize::try_from(*block.get(4)?).ok()?;
    let used = usize::try_from(*block.get(3)?).ok()?;
    let start = DICT_HEADER_WORDS + slot_words(mask + 1);
    let bytes = usize::try_from(entry.cast_unsigned().checked_sub(at)?).ok()?;
    let word = (bytes % 8 == 0).then_some(bytes / 8)?;
    let number = word.checked_sub(start)?;
    let live =
        number % layout.width() == 0 && number / layout.width() < used && block.get(word) != Some(&REMOVED);
    live.then_some(word)
}

/// `fennec_lock_save_entry(dict, entry)`: the value at `entry` in a dict a lock's log marked is
/// about to be changed where it is, by native code that takes it out of its entry to change.
/// Each of the value's words is saved in the log as it is, for a crash to put back. A list, a dict
/// or a struct's block a word holds is marked, as `fennec_lock_save_ref` marks one, so it's
/// changed where it is too, and a crash undoes what was done to it; of any other block a word
/// holds, the log takes an owner of its own, which a normal end lets go. A word saved already in
/// this lock holds what was made under it, so saving an entry again does nothing.
///
/// After a crash, each word of the entry that holds a block has to hold what's current, with the
/// entry's one owner of it, before the log is undone: a marked list that outgrew its room has
/// moved, and the log goes by where it is now. So native code puts a value that's out back into
/// its entry first.
///
/// Native code calls it only for a dict whose count is the mark and one owner, and goes on with
/// the entry it looked up: nothing here moves the dict or gives anything back. For any other
/// dict, or an address that's no live entry of this one, nothing is saved.
pub extern "C" fn save_entry(dict: i64, entry: i64) {
    with(|state| {
        let _ = entry_saved(state, dict, entry);
    });
}

fn entry_saved(state: &mut State, dict: i64, entry: i64) -> Option<()> {
    let at = u64::try_from(dict).ok()?;
    let block = state.heap.block(at)?;
    if entry == 0 || !super::lists::marked_alone(block) {
        return None;
    }
    let layout = layout(state, block)?;
    let place = entry_word(block, at, layout, entry)? + layout.value_at();
    let value = block.get(place..place + layout.value_words())?.to_vec();
    // Which of the value's words hold blocks: as its kind of item says, or the one word of a
    // value that's a block itself.
    let mut holding = Vec::new();
    match element_in_place(state, layout.value) {
        Some(element) => super::heap::boxed_words(&element, &value, &mut 0, &mut holding),
        None if layout.value.owned() => holding.push(0),
        None => {}
    }
    for (offset, word) in value.iter().enumerate() {
        if holding.contains(&offset) {
            super::guarded::rollback::changing_held(state, at, place + offset, *word);
        } else {
            super::guarded::rollback::changing(state, at, place + offset, *word, false);
        }
    }
    Some(())
}

/// How many puts `set_found` made where the lookup found the key, in a run that counts what it does,
/// for `FENNEC_COUNTS` to say.
static FOUND_PUTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many puts `set_found` made in place, while counting.
pub(super) fn found_puts() -> u64 {
    FOUND_PUTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// `dict[key] = value` with the key's words: takes over the owners `dict`, a key held in a
/// block and `value` had, and gives back the dict's.
fn set_words(state: &mut State, dict: i64, key: &[u64], value: u64) -> Option<i64> {
    let mut at = u64::try_from(dict).ok()?;
    let block = state.heap.block(at)?;
    let layout = layout(state, block)?;
    // A key of the wrong width changes nothing: it's refused before the dict grows or a slot
    // is taken.
    // A value of one word for a dict that holds its values in place is the wrong call, which
    // stops the program: these setters don't know the owners in a value's words.
    if key.len() + 2 != layout.width() || layout.in_place() {
        if layout.in_place() {
            doesnt_fit(SET_AS_A_WORD);
        }
        return None;
    }
    if super::lists::marked_alone(block)
        && let Some(changed) = set_marked(state, at, layout, key, value)
    {
        return Some(changed);
    }
    let block = state.heap.block(at)?;
    let how = Hashing::of(block);
    let mut hash = hash_key(state, layout.key, key, how);
    let slots = usize::try_from(*block.get(4)?).ok()? + 1;
    let used = usize::try_from(*block.get(3)?).ok()?;
    let shared = !state.heap.is_alone(at, block);
    if shared {
        at = copy_of(state, at, layout, 1)?;
    } else if used >= capacity(slots) {
        let shape = shape_word(block)?;
        at = grown(state, at, shape, layout.width())?;
    }
    // Growing or copying may have changed how this dict hashes.
    let block = state.heap.block(at)?;
    if Hashing::of(block) != how {
        hash = hash_key(state, layout.key, key, Hashing::of(block));
    }
    let mask = usize::try_from(*block.get(4)?).ok()?;
    let mut probe = find(state, block, layout, key, hash);
    if let Probe::Empty(slot) = probe
        && Hashing::of(block) == Hashing::Fast
        && too_far(hash, slot, mask)
    {
        strengthen(state, at, layout)?;
        let block = state.heap.block(at)?;
        hash = hash_key(state, layout.key, key, Hashing::Strong);
        probe = find(state, block, layout, key, hash);
    }
    let start = DICT_HEADER_WORDS + slot_words(mask + 1);
    let block = state.heap.block_mut(at)?;
    match probe {
        Probe::Found(entry) => {
            let slot = block.get_mut(start + entry * layout.width() + layout.value_at())?;
            let old = std::mem::replace(slot, value);
            if layout.value.owned() {
                release(state, old);
            }
            if let Some(address) = key_block(layout.key, key) {
                release(state, address);
            }
        }
        Probe::Empty(slot) => {
            let used = usize::try_from(*block.get(3)?).ok()?;
            take_slot(block, slot, used)?;
            let entry = start + used * layout.width();
            let words = block.get_mut(entry..entry + layout.width())?;
            let (hash_word, rest) = words.split_first_mut()?;
            let (value_word, key_words) = rest.split_last_mut()?;
            *hash_word = hash;
            *value_word = value;
            key_words.copy_from_slice(key);
            *block.get_mut(2)? += 1;
            *block.get_mut(3)? += 1;
        }
    }
    i64::try_from(at).ok()
}

/// Makes the dict at `at` ready for `key` to be written, for a dict that holds its values in
/// place: one that's shared is copied, one that's full grown, and one whose probe for the key got
/// too long hashed the strong way. Gives the dict's address, which may be new, the key's hash
/// there, where the key is or goes, and one less than the dict's slots.
///
/// `set_words` does the same for a value of one word, written out in it and not shared with
/// this: shared, the one-word setter came out 30 instructions a call longer, with a second caller
/// of everything it used to be the only caller of.
fn ready_for(
    state: &mut State,
    mut at: u64,
    layout: Layout,
    key: &[u64],
) -> Option<(u64, u64, Probe, usize)> {
    let block = state.heap.block(at)?;
    let how = Hashing::of(block);
    let mut hash = hash_key(state, layout.key, key, how);
    let slots = usize::try_from(*block.get(4)?).ok()? + 1;
    let used = usize::try_from(*block.get(3)?).ok()?;
    let shared = !state.heap.is_alone(at, block);
    if shared {
        at = copy_of(state, at, layout, 1)?;
    } else if used >= capacity(slots) {
        let shape = shape_word(block)?;
        at = grown(state, at, shape, layout.width())?;
    }
    // Growing or copying may have changed how this dict hashes.
    let block = state.heap.block(at)?;
    if Hashing::of(block) != how {
        hash = hash_key(state, layout.key, key, Hashing::of(block));
    }
    let mask = usize::try_from(*block.get(4)?).ok()?;
    let mut probe = find(state, block, layout, key, hash);
    if let Probe::Empty(slot) = probe
        && Hashing::of(block) == Hashing::Fast
        && too_far(hash, slot, mask)
    {
        strengthen(state, at, layout)?;
        let block = state.heap.block(at)?;
        hash = hash_key(state, layout.key, key, Hashing::Strong);
        probe = find(state, block, layout, key, hash);
    }
    Some((at, hash, probe, mask))
}

/// `set_words` on a dict a lock's log marked, with no other owner: changed in place, each word that
/// changes saved in the log first, for a crash to put back (see `guarded::rollback`). `None`, having
/// changed nothing, when it would have to grow or change how it hashes, which copies it as for one
/// shared: its old block is then what a crash puts back.
fn set_marked(state: &mut State, at: u64, layout: Layout, key: &[u64], value: u64) -> Option<i64> {
    let block = state.heap.block(at)?;
    let how = Hashing::of(block);
    let hash = hash_key(state, layout.key, key, how);
    let mask = usize::try_from(*block.get(4)?).ok()?;
    let (keys, used) = (*block.get(2)?, usize::try_from(*block.get(3)?).ok()?);
    let start = DICT_HEADER_WORDS + slot_words(mask + 1);
    match find(state, block, layout, key, hash) {
        Probe::Found(entry) => {
            let owned = layout.value.owned();
            let old =
                noted_write(state, at, start + entry * layout.width() + layout.value_at(), value, owned)?;
            if owned {
                release(state, old);
            }
            if let Some(address) = key_block(layout.key, key) {
                release(state, address);
            }
        }
        Probe::Empty(slot) => {
            if used >= capacity(mask + 1) || (how == Hashing::Fast && too_far(hash, slot, mask)) {
                return None;
            }
            let count = |n: usize| u64::try_from(n).unwrap_or(0);
            let entry = start + used * layout.width();
            let words = std::iter::once(hash).chain(key.iter().copied()).chain(std::iter::once(value));
            for (offset, word) in words.enumerate() {
                noted_write(state, at, entry + offset, word, false)?;
            }
            let (word, taken) = slot_taken(state.heap.block(at)?, slot, used)?;
            noted_write(state, at, word, taken, false)?;
            noted_write(state, at, 2, keys + 1, false)?;
            noted_write(state, at, 3, count(used + 1), false)?;
        }
    }
    i64::try_from(at).ok()
}

/// Writes `new` at `word` in the dict at `at`, a lock's log marked, saving what was there in the log
/// first, and gives back what was there. With `holds`, that's a block's address the dict owns, and
/// the log takes an owner of its own.
fn noted_write(state: &mut State, at: u64, word: usize, new: u64, holds: bool) -> Option<u64> {
    // Written first, with one look for the block: what was there is still alive, for the log to
    // take an owner of, since nothing lets go of it until this returns.
    let old = std::mem::replace(state.heap.block_mut(at)?.get_mut(word)?, new);
    super::guarded::rollback::changing(state, at, word, old, holds);
    Some(old)
}

/// `set_words` for a key held inline in its header, in the usual case: a dict of string headers
/// that nothing else holds, with room for another key, and values that hold no block, so
/// nothing is let go. The dict's block is found once and the entry written whole. `None`,
/// having done nothing, for anything else, which `set_words` does.
fn set_inline(state: &mut State, dict: i64, key: [u64; 3], value: u64) -> Option<i64> {
    if super::text::block_of(&key).is_some() {
        return None;
    }
    let hash = hash_header(state, &key, Hashing::Fast);
    let State { heap, tables, .. } = state;
    if !heap.holds_all() {
        return None;
    }
    let block = heap.block_mut(u64::try_from(dict).ok()?)?;
    let (key_word, value_word) = shape_kinds(tables.str_shape, shape_word(block)?)?;
    // One word of a value that owns nothing: a value in place has its own way in.
    if key_word != Word::Text
        || !value_word.plain_word()
        || block.first() != Some(&1)
        || Hashing::of(block) == Hashing::Strong
    {
        return None;
    }
    let mask = usize::try_from(*block.get(4)?).ok()?;
    let used = usize::try_from(*block.get(3)?).ok()?;
    if used >= capacity(mask + 1) {
        return None;
    }
    let start = DICT_HEADER_WORDS + slot_words(mask + 1);
    let mut slot = usize::try_from(hash).unwrap_or(0) & mask;
    // Inline headers are equal exactly when their words are, and never equal a block's.
    while let Some(entry) = slot_entry(block, slot) {
        let at = start + entry * HEADER_ENTRY_WORDS;
        let words =
            <&mut [u64; HEADER_ENTRY_WORDS]>::try_from(block.get_mut(at..at + HEADER_ENTRY_WORDS)?).ok()?;
        if let [found, a, b, c, old] = words
            && *found == hash
            && [*a, *b, *c] == key
        {
            *old = value;
            return Some(dict);
        }
        slot = (slot + 1) & mask;
    }
    if too_far(hash, slot, mask) {
        return None;
    }
    take_slot(block, slot, used)?;
    let at = start + used * HEADER_ENTRY_WORDS;
    let [a, b, c] = key;
    *<&mut [u64; HEADER_ENTRY_WORDS]>::try_from(block.get_mut(at..at + HEADER_ENTRY_WORDS)?).ok()? =
        [hash, a, b, c, value];
    *block.get_mut(2)? += 1;
    *block.get_mut(3)? += 1;
    Some(dict)
}

#[inline]
fn retain_entry(state: &mut State, layout: Layout, entry: &[u64]) {
    if layout.in_place() {
        return retain_in_place(state, layout, entry);
    }
    let held = [key_block(layout.key, key_of(layout, entry)), layout.value.owned().then(|| value_of(entry))];
    for address in held.into_iter().flatten() {
        super::heap::retain(state, address);
    }
}

/// `retain_entry` for an entry whose value is held in place, out of line so an entry of one-word
/// values is counted where the loop over them is.
#[inline(never)]
fn retain_in_place(state: &mut State, layout: Layout, entry: &[u64]) {
    for address in held_in_place(state, layout, entry) {
        super::heap::retain(state, address);
    }
}

/// The blocks an entry holds when its value is held in place: its key's, if it's held in one, and
/// each one the value's words hold, as its kind of item says.
fn held_in_place(state: &State, layout: Layout, entry: &[u64]) -> Vec<u64> {
    let mut held: Vec<u64> = key_block(layout.key, key_of(layout, entry)).into_iter().collect();
    if let Some(element) = element_in_place(state, layout.value) {
        super::heap::held_addresses(&element, value_words(layout, entry), &mut held);
    }
    held
}

/// A block only one owner holds, taking over the owner `at` had. One a lock's log marked, with no
/// other owner, stays as it is, for `take` to change in place.
fn unshared(state: &mut State, at: u64) -> Option<u64> {
    let block = state.heap.block(at)?;
    if state.heap.is_alone(at, block) || super::lists::marked_alone(block) {
        return Some(at);
    }
    let layout = layout(state, block)?;
    copy_of(state, at, layout, 0)
}

/// A copy of a shared dict for one owner to change, taking over the owner `at` had, with room for
/// `more` keys, one or none.
///
/// A dict with that room is copied as its words lie, its slots with its entries: finding each key's
/// slot again took ten times as long. One that's full, or that has had most of its keys taken out,
/// is made anew at the size that fits it.
#[inline(never)]
fn copy_of(state: &mut State, at: u64, layout: Layout, more: usize) -> Option<u64> {
    let (block, width) = (state.heap.block(at)?, layout.width());
    let (shape, how, used) = (shape_word(block)?, Hashing::of(block), entries_used(block));
    let live = usize::try_from(*block.get(2)?).ok()?;
    let room = capacity(usize::try_from(*block.get(4)?).ok()? + 1);
    let copy = if used + more <= room && live >= room / 4 {
        let (size, taken) = (block.len(), entries_at(block) + used * width);
        // Past the entries used it may hold anything, as a list's room does: an entry added there is
        // written whole, and nothing reads one before.
        let mut copy = state.heap.fresh_with_room(size, &[], &[]);
        copy.get_mut(..taken)?.copy_from_slice(state.heap.block(at)?.get(..taken)?);
        copy.get_mut(..2)?.copy_from_slice(&[1, shape]);
        copy
    } else {
        let kept = entries(block, width);
        build(state, (shape, how), width, &kept, if more == 0 { live } else { grown_room(live) })
    };
    // An empty dict shared, as the empty constant a dict can start as is, has nothing to copy, so no
    // copy is counted.
    if live > 0 {
        state.heap.copied(live * width);
    }
    if layout.key.may_own() || layout.value.may_own() {
        for entry in entries_in_place(&copy, width) {
            retain_entry(state, layout, entry);
        }
    }
    release(state, at);
    u64::try_from(state.heap.insert(copy)).ok()
}

/// The dict or set to take a key out of. A shared one is copied only when the key is there: one
/// without it is left as it is, with every owner where it was, as there's nothing to take and the
/// call may be about to fail.
fn to_take_from(state: &mut State, at: u64, key: &[u64]) -> u64 {
    let Some(block) = state.heap.block(at) else { return at };
    if state.heap.is_alone(at, block) || super::lists::marked_alone(block) {
        return at;
    }
    let found = layout(state, block).is_some_and(|layout| {
        let hash = hash_key(state, layout.key, key, Hashing::of(block));
        matches!(find(state, block, layout, key, hash), Probe::Found(_))
    });
    if found { unshared(state, at).unwrap_or(0) } else { at }
}

/// A call native code made that doesn't fit the dict: one for a dict of one kind made on the
/// other, or one making a dict of a shape that's no dict's. Native code has one set of calls for a
/// value that's a word and another for a value held in place, and picks by the dict's type. It's a
/// bug in Fennec, in what native code chose, so the program stops: going on would lose the write
/// and every owner it was handed, or hand back a value where the caller doesn't look, with
/// nothing said.
#[cold]
#[inline(never)]
fn doesnt_fit(what: &str) {
    // The fuzzer hands made-up dicts on purpose, and goes on.
    if !super::made_up_inputs() {
        super::heap::runtime_bug(what);
    }
}

const SET_AS_A_WORD: &str = "a dict that holds its values in place was set a value of one word";
const KEY_IN_PLACE: &str = "a dict that doesn't hold its keys in place was given a key's words";
const NO_SHAPE: &str = "a dict was made of a shape that's no dict's: no kind of key and value has it";
const SET_IN_PLACE: &str = "a dict of one-word values was set a value held in place";
const TAKEN_AS_A_WORD: &str = "a value was taken as one word out of a dict that holds its values in place";
const TAKEN_IN_PLACE: &str = "a value was taken as one held in place out of a dict of one-word values";

/// What taking a key out of a dict or set found.
enum Taken {
    /// It was there, with this value, whose owner goes to the caller.
    Removed(u64),
    Missing,
    /// What it was given isn't a dict or set.
    NotOne,
    /// The call isn't one for a dict that holds its values this way, where that goes on at all.
    DoesntFit,
}

/// Takes a key, given as its words, out of a dict or set already owned once: for a call that
/// takes out a value held in place when `IN_PLACE`, and one that's a word otherwise. Which it is
/// is known where each export is written, so it's a constant of the code and no argument: the
/// calls for a word are then the code they were, with the other kind's as a way out of them
/// that a dict of words never takes.
fn take_key<const IN_PLACE: bool>(state: &mut State, at: u64, key: &[u64]) -> Taken {
    take::<IN_PLACE>(state, at, key).unwrap_or(Taken::NotOne)
}

fn take<const IN_PLACE: bool>(state: &mut State, at: u64, key: &[u64]) -> Option<Taken> {
    let block = state.heap.block(at)?;
    let layout = layout(state, block)?;
    let hash = hash_key(state, layout.key, key, Hashing::of(block));
    let mask = usize::try_from(*block.get(4)?).ok()?;
    let Probe::Found(entry) = find(state, block, layout, key, hash) else { return Some(Taken::Missing) };
    let place = DICT_HEADER_WORDS + slot_words(mask + 1) + entry * layout.width();
    let removed = block.get(place..place + layout.width())?;
    let held = key_block(layout.key, key_of(layout, removed));
    // A value in place leaves as its words, in this thread's buffer for whoever took it out, with
    // the owners they hold: there's no one word to give back.
    let mut holding = Vec::new();
    let value = match element_in_place(state, layout.value) {
        // Before anything changes: the value would come out where this call's caller doesn't look.
        Some(_) if !IN_PLACE => {
            doesnt_fit(TAKEN_AS_A_WORD);
            return Some(Taken::DoesntFit);
        }
        None if IN_PLACE => {
            doesnt_fit(TAKEN_IN_PLACE);
            return Some(Taken::DoesntFit);
        }
        Some(element) => {
            let fits = value_buffer_of(state, |buffer| {
                for (kept, word) in buffer.iter().zip(value_words(layout, removed)) {
                    kept.set(*word);
                }
                buffer.len() >= layout.value_words()
            });
            if !fits {
                too_wide_for_the_buffer();
            }
            super::heap::boxed_words(&element, removed, &mut layout.value_at(), &mut holding);
            0
        }
        None => value_of(removed),
    };
    if super::lists::marked_alone(block) {
        // A lock's log saves each word first, with owners of what the key and the value hold.
        let holds = |offset: usize| {
            (offset == 1 && held.is_some())
                || (offset == layout.value_at() && layout.value.owned())
                || holding.contains(&offset)
        };
        for offset in 0..layout.width() {
            let new = if offset == 0 { REMOVED } else { 0 };
            noted_write(state, at, place + offset, new, holds(offset))?;
        }
        let keys = *state.heap.block(at)?.get(2)?;
        noted_write(state, at, 2, keys - 1, false)?;
        if let Some((word, first)) = first_kept(state.heap.block(at)?, layout.width(), entry) {
            noted_write(state, at, word, first, false)?;
        }
        if let Some(address) = held {
            release(state, address);
        }
        return Some(Taken::Removed(value));
    }
    // The whole entry is cleared, so nothing reads a key it no longer owns.
    state.heap.block_mut(at)?.get_mut(place..place + layout.width())?.fill(0);
    let block = state.heap.block_mut(at)?;
    *block.get_mut(place)? = REMOVED;
    *block.get_mut(2)? -= 1;
    if let Some((word, first)) = first_kept(block, layout.width(), entry) {
        *block.get_mut(word)? = first;
    }
    if let Some(address) = held {
        release(state, address);
    }
    Some(Taken::Removed(value))
}

/// Where a dict says how many of its entries from the start are removed, and how many are, when
/// removing `entry` changed that. Its first entry says it once it's removed, in the word its key
/// was in, and a loop over the dict goes on from there. That word is 0 in any other removed entry.
/// Without it, a cache that lets go of its oldest key when it's full went past every key it had
/// let go of, each time: 10 seconds at 40,000 keys.
fn first_kept(block: &[u64], width: usize, entry: usize) -> Option<(usize, u64)> {
    let (start, used) = (entries_at(block), entries_used(block));
    let removed = |at: usize| block.get(start + at * width) == Some(&REMOVED);
    let said = if entry == 0 { 0 } else { usize::try_from(*block.get(start + 1)?).ok()? };
    // Every entry before the one said is removed already, and that one was the first that wasn't.
    if entry != said || !removed(0) {
        return None;
    }
    let first = (entry..used).find(|at| !removed(*at)).unwrap_or(used);
    Some((start + 1, u64::try_from(first).ok()?))
}

/// `set.discard(key)`: takes the key out if the set has it, and never fails. Takes over the set's
/// owner and gives back the set's.
pub extern "C" fn set_remove(set: i64, key: i64) -> i64 {
    remove_words("fennec_set_remove", set, &[key.cast_unsigned()], Key::HandedOver)
}

/// `set_remove` for a set of string keys held as headers, the key given as its header's words.
/// The key's owner stays with the caller.
pub extern "C" fn set_remove_header(set: i64, a: u64, b: u64, c: u64) -> i64 {
    remove_words("fennec_set_remove_header", set, &[a, b, c], Key::Lent)
}

/// Whose the key given to look something up by is, when it's held in a block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    /// Native code handed its owner over with the call, as it does with every key given as one
    /// word that's a block's address: the runtime lets go of it once it's done.
    HandedOver,
    /// The caller keeps it, as it does a string's header.
    Lent,
}

/// Lets go of the key a call was given, if its owner was handed over and the dict or set at `at`
/// holds its keys in blocks: the key looked up by is never the one the entry held, which goes
/// with the entry.
fn let_go_of_key(state: &mut State, at: u64, key: &[u64], whose: Key) {
    if whose == Key::Lent {
        return;
    }
    let kind = state.heap.block(at).and_then(|block| layout(state, block)).map(|layout| layout.key);
    if let Some(address) = kind.and_then(|kind| key_block(kind, key)) {
        release(state, address);
    }
}

fn remove_words(what: &str, set: i64, key: &[u64], whose: Key) -> i64 {
    super::made_with(what, |state| {
        let at = u64::try_from(set).map_or(0, |at| to_take_from(state, at, key));
        let kept = match take_key::<false>(state, at, key) {
            Taken::NotOne => set,
            Taken::Removed(_) | Taken::Missing | Taken::DoesntFit => i64::try_from(at).unwrap_or(0),
        };
        let_go_of_key(state, at, key, whose);
        kept
    })
}

thread_local! {
    /// The value the last `pop` took out of a dict, for native code to pick up.
    static POPPED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Does `with` this run's buffer on this thread for a value held in place on its way into a dict
/// or out of one: native code puts the value's words here before `fennec_dict_set_words`, and
/// finds them here after `fennec_dict_pop_words`. The runtime reads only its own memory, so a
/// value of several words can't come as a pointer into native code's. Each word is a cell, as
/// native code writes them where Rust can't see. A key held in place comes the same way, to the
/// calls named `…_key`, with the value's words after its own.
///
/// It's the run's own, kept with the runtime's state, and made the first time it's wanted: twice
/// as long as the widest kind of item this run has, so any key and value its dicts hold in place
/// fit. Native code writes a value's words before the runtime can look at how wide it is, so a
/// buffer left by another run, of a narrower kind, would be written past its end.
pub(super) fn value_buffer_of<T>(state: &State, with: impl FnOnce(&[std::cell::Cell<u64>]) -> T) -> T {
    with(value_buffer_in(&state.dict_value, &state.tables))
}

/// [`value_buffer_of`]'s buffer, given the two fields of the state it reads, so a send can borrow
/// the state's others beside them.
pub(super) fn value_buffer_in<'s>(
    dict_value: &'s std::cell::OnceCell<Box<[std::cell::Cell<u64>]>>,
    tables: &super::Tables,
) -> &'s [std::cell::Cell<u64>] {
    dict_value.get_or_init(|| {
        let widest = tables.elements.iter().map(|element| element.words()).max().unwrap_or(0);
        // A key held in place goes in here too, with its value after it.
        (0..2 * widest.max(1)).map(|_| std::cell::Cell::new(0)).collect()
    })
}

/// A dict's key and value in place are wider than this run's buffer, which has room for two of the
/// widest kind of item the run had when the buffer was first wanted. Every dict native code makes
/// names one of those kinds, so this is a bug in Fennec: stopping says so, where going on would lose
/// a write or hand back half a value.
fn too_wide_for_the_buffer() {
    // The fuzzer hands made-up dicts on purpose, and goes on.
    if !super::made_up_inputs() {
        super::heap::runtime_bug("a dict's value held in place is wider than the buffer it's passed in");
    }
}

/// The words of this thread's buffer for a value held in place from `from` on, `count` of them, if
/// it's that long.
fn buffered(state: &State, from: usize, count: usize) -> Option<Vec<u64>> {
    value_buffer_of(state, |buffer| {
        buffer.get(from..from + count).map(|words| words.iter().map(std::cell::Cell::get).collect())
    })
}

/// `fennec_dict_value_words()`: where this thread's buffer for a value held in place is, in this
/// run. It never moves while the run goes on, so native code may ask once on each thread and keep
/// the answer. A thread's next run has a buffer of its own.
pub extern "C" fn value_buffer() -> i64 {
    with(|state| value_buffer_of(state, |buffer| i64::try_from(buffer.as_ptr().addr()).unwrap_or(0)))
}

/// `fennec_dict_set_words(dict, key)`: `dict[key] = value` for a dict that holds its values in
/// place, the value's words being in this thread's buffer. As `set`, it takes over the owners
/// `dict` and a key held in a block had, and those the value's words hold, and gives back the
/// dict's. On a dict of one-word values it's the wrong call, which stops the program.
pub extern "C" fn set_in_place(dict: i64, key: i64) -> i64 {
    super::made_with("fennec_dict_set_words", |state| {
        set_buffered(state, dict, &[key.cast_unsigned()], 0).unwrap_or(dict)
    })
}

/// `fennec_dict_set_words_header(dict, a, b, c)`: `set_in_place` for a string key given as its
/// header's words. A key in a block is taken over, as `set_header` takes it.
pub extern "C" fn set_in_place_header(dict: i64, a: u64, b: u64, c: u64) -> i64 {
    super::made_with("fennec_dict_set_words_header", |state| {
        let key_word = u64::try_from(dict)
            .ok()
            .and_then(|at| state.heap.block(at))
            .and_then(|block| kind(state, block))
            .map(|(key, _)| key);
        let set = match key_word {
            Some(Word::Text) => set_buffered(state, dict, &[a, b, c], 0),
            // Held by its block's address: the block the header names, or one made for it.
            Some(Word::Str) => {
                let key = super::text::taken_as_block(state, [a, b, c]);
                set_buffered(state, dict, &[key], 0)
            }
            _ => None,
        };
        set.unwrap_or(dict)
    })
}

/// The words of the key a call was given in this thread's buffer, for a dict or set at `at` that
/// holds its keys in place. `None` for any other, which is a bug in Fennec, as `doesnt_fit` says.
fn key_in_buffer(state: &State, at: i64) -> Option<Vec<u64>> {
    let layout = layout(state, state.heap.block(u64::try_from(at).ok()?)?)?;
    if !matches!(layout.key, Word::InPlace(_)) {
        doesnt_fit(KEY_IN_PLACE);
        return None;
    }
    let key = buffered(state, 0, layout.value_at() - 1);
    if key.is_none() {
        too_wide_for_the_buffer();
    }
    key
}

/// `fennec_dict_set_key(dict, entry, value)`: `dict[key] = value` for a dict of one-word values that
/// holds its keys in place, the key's words being in this thread's buffer. `entry` is where native
/// code's lookup just found the key, or 0, as `set_found` takes it.
pub extern "C" fn set_by_key(dict: i64, entry: i64, value: i64) -> i64 {
    super::made_with("fennec_dict_set_key", |state| {
        let Some(key) = key_in_buffer(state, dict) else { return dict };
        let value = value.cast_unsigned();
        set_at_entry(state, dict, entry, &key, value)
            .or_else(|| set_words(state, dict, &key, value))
            .unwrap_or(dict)
    })
}

/// `fennec_dict_set_words_key(dict)`: `set_in_place` for a dict that holds its keys in place too, the
/// key's words being in this thread's buffer and the value's after them.
pub extern "C" fn set_in_place_by_key(dict: i64) -> i64 {
    super::made_with("fennec_dict_set_words_key", |state| {
        let Some(key) = key_in_buffer(state, dict) else { return dict };
        set_buffered(state, dict, &key, key.len()).unwrap_or(dict)
    })
}

/// `fennec_dict_pop_key(dict, start, end)`: `pop` for a dict that holds its keys in place, the key's
/// words being in this thread's buffer.
pub extern "C" fn pop_by_key(dict: i64, start: i64, end: i64) -> i64 {
    let key = with(|state| key_in_buffer(state, dict)).unwrap_or_default();
    pop_words::<false>(dict, &key, Key::Lent, (start, end))
}

/// `fennec_dict_pop_words_key(dict, start, end)`: `pop_in_place` for a dict that holds its keys in
/// place too, the key's words being in this thread's buffer, where the value's are left.
pub extern "C" fn pop_in_place_by_key(dict: i64, start: i64, end: i64) -> i64 {
    let key = with(|state| key_in_buffer(state, dict)).unwrap_or_default();
    pop_words::<true>(dict, &key, Key::Lent, (start, end))
}

/// `fennec_set_remove_key(set)`: `set_remove` for a set that holds its keys in place, the key's words
/// being in this thread's buffer.
pub extern "C" fn set_remove_by_key(set: i64) -> i64 {
    let key = with(|state| key_in_buffer(state, set)).unwrap_or_default();
    remove_words("fennec_set_remove_key", set, &key, Key::Lent)
}

/// `fennec_dict_missing_key(dict, start, end)`: `missing` for a dict that holds its keys in place, the
/// key's words being in this thread's buffer.
pub extern "C" fn missing_by_key(dict: i64, start: i64, end: i64) {
    let key = with(|state| key_in_buffer(state, dict)).unwrap_or_default();
    missing_words(dict, &key, Key::Lent, (start, end));
}

/// `dict[key] = value` for a dict that holds its values in place, the value's words being in this
/// run's buffer from `from` on: takes over the owners `dict`, a key held in a block and the value's words had,
/// and gives back the dict's. `None`, having changed nothing, for a key of the wrong width.
///
/// A new key in a dict that's this thread's alone is what native code calls this for, so that's
/// the path kept short: the layout and the mark are read once, nothing is made, and the value
/// goes from the buffer straight into the entry. What a value's kind is laid out as is looked up
/// only where a value is replaced or the dict is marked. There the words are copied out of the
/// buffer first and are in the entry before anything is let go of: letting go of the value
/// replaced may run a program's own code, which may use the buffer again.
fn set_buffered(state: &mut State, dict: i64, key: &[u64], from: usize) -> Option<i64> {
    let at = u64::try_from(dict).ok()?;
    let block = state.heap.block(at)?;
    let layout = layout(state, block)?;
    if !layout.in_place() {
        doesnt_fit(SET_IN_PLACE);
        return None;
    }
    let marked = super::lists::marked_alone(block);
    let count = layout.value_words();
    // The buffer holds a whole value of this kind, or nothing is read from it.
    if value_buffer_of(state, <[std::cell::Cell<u64>]>::len) < from + count {
        too_wide_for_the_buffer();
        return None;
    }
    if 1 + key.len() + count != layout.width() {
        return None;
    }
    if marked {
        let element = element_in_place(state, layout.value)?;
        let value = buffered(state, from, count)?;
        if let Some(changed) = set_marked_wide(state, at, (layout, &element), key, &value) {
            return Some(changed);
        }
    }
    let (at, hash, probe, mask) = ready_for(state, at, layout, key)?;
    let start = DICT_HEADER_WORDS + slot_words(mask + 1);
    match probe {
        Probe::Found(entry) => {
            let element = element_in_place(state, layout.value)?;
            let new = buffered(state, from, count)?;
            let place = start + entry * layout.width() + layout.value_at();
            let held = state.heap.block_mut(at)?.get_mut(place..place + count)?;
            let old = held.to_vec();
            held.copy_from_slice(&new);
            // What the value it replaces held goes, and the key given, as the entry keeps its own.
            let mut let_go = Vec::new();
            super::heap::held_addresses(&element, &old, &mut let_go);
            let_go.extend(key_block(layout.key, key));
            for address in let_go {
                release(state, address);
            }
        }
        Probe::Empty(slot) => {
            // The block to write is the heap's and the buffer to read is the run's, side by side.
            let buffer = state.dict_value.get()?.get(from..)?;
            let block = state.heap.block_mut(at)?;
            let used = usize::try_from(*block.get(3)?).ok()?;
            take_slot(block, slot, used)?;
            let entry = start + used * layout.width();
            let (hash_word, rest) = block.get_mut(entry..entry + layout.width())?.split_first_mut()?;
            *hash_word = hash;
            let (key_words, value_words) = rest.split_at_mut_checked(key.len())?;
            for (to, from) in key_words.iter_mut().zip(key) {
                *to = *from;
            }
            for (to, from) in value_words.iter_mut().zip(buffer.iter()) {
                *to = from.get();
            }
            *block.get_mut(2)? += 1;
            *block.get_mut(3)? += 1;
        }
    }
    i64::try_from(at).ok()
}

/// `set_buffered` on a dict a lock's log marked, with no other owner, as `set_marked` is to
/// `set_words`: each word that changes is saved in the log first. `None`, having changed nothing,
/// when it would have to grow or change how it hashes.
fn set_marked_wide(
    state: &mut State,
    at: u64,
    (layout, element): (Layout, &Element),
    key: &[u64],
    value: &[u64],
) -> Option<i64> {
    let block = state.heap.block(at)?;
    let how = Hashing::of(block);
    let hash = hash_key(state, layout.key, key, how);
    let mask = usize::try_from(*block.get(4)?).ok()?;
    let (keys, used) = (*block.get(2)?, usize::try_from(*block.get(3)?).ok()?);
    let start = DICT_HEADER_WORDS + slot_words(mask + 1);
    match find(state, block, layout, key, hash) {
        Probe::Found(entry) => {
            let place = start + entry * layout.width() + layout.value_at();
            let old = block.get(place..place + value.len())?.to_vec();
            // The log takes an owner of each block the old words hold, at the word that holds it.
            let mut holding = Vec::new();
            super::heap::boxed_words(element, &old, &mut 0, &mut holding);
            for (offset, word) in value.iter().enumerate() {
                noted_write(state, at, place + offset, *word, holding.contains(&offset))?;
            }
            let mut let_go = Vec::new();
            super::heap::held_addresses(element, &old, &mut let_go);
            let_go.extend(key_block(layout.key, key));
            for address in let_go {
                release(state, address);
            }
        }
        Probe::Empty(slot) => {
            if used >= capacity(mask + 1) || (how == Hashing::Fast && too_far(hash, slot, mask)) {
                return None;
            }
            let count = |n: usize| u64::try_from(n).unwrap_or(0);
            let entry = start + used * layout.width();
            let words = std::iter::once(hash).chain(key.iter().copied()).chain(value.iter().copied());
            for (offset, word) in words.enumerate() {
                noted_write(state, at, entry + offset, word, false)?;
            }
            let (word, taken) = slot_taken(state.heap.block(at)?, slot, used)?;
            noted_write(state, at, word, taken, false)?;
            noted_write(state, at, 2, keys + 1, false)?;
            noted_write(state, at, 3, count(used + 1), false)?;
        }
    }
    i64::try_from(at).ok()
}

/// `fennec_dict_pop_words(dict, key, start, end)`: `pop` for a dict that holds its values in
/// place. The key and a failure go as `pop`'s do. A value taken out is left as its words in this
/// thread's buffer, with the owners they hold, which are the caller's now; a key that isn't there
/// leaves the buffer as it was.
pub extern "C" fn pop_in_place(dict: i64, key: i64, start: i64, end: i64) -> i64 {
    pop_words::<true>(dict, &[key.cast_unsigned()], Key::HandedOver, (start, end))
}

/// `fennec_dict_pop_words_header(dict, a, b, c, start, end)`: `pop_in_place` for a string key
/// given as its header's words, which stays the caller's, as `pop_header`'s does.
pub extern "C" fn pop_in_place_header(dict: i64, a: u64, b: u64, c: u64, start: i64, end: i64) -> i64 {
    pop_by_header::<true>(dict, [a, b, c], (start, end))
}

/// `dict.pop(key)`: takes over the dict's owner and gives back the dict's, copying it first if
/// it's shared. The value taken out is picked up straight after with `popped`, whose owner goes
/// with it. A key the dict doesn't have fails.
pub extern "C" fn pop(dict: i64, key: i64, start: i64, end: i64) -> i64 {
    pop_words::<false>(dict, &[key.cast_unsigned()], Key::HandedOver, (start, end))
}

fn pop_words<const IN_PLACE: bool>(dict: i64, key: &[u64], whose: Key, (start, end): (i64, i64)) -> i64 {
    // A key that isn't there fails, and gives back the dict it was given, untouched even when
    // it's shared. Native code writes what this gives back as the dict only once it knows the call
    // worked, and after a failure still holds the dict it gave: a copy made here would have
    // moved the caller's owner to it.
    let (popped, missing) = with(|state| {
        let at = u64::try_from(dict).map_or(0, |at| to_take_from(state, at, key));
        let held = i64::try_from(at).unwrap_or(0);
        let taken = match take_key::<IN_PLACE>(state, at, key) {
            Taken::Removed(value) => {
                POPPED.set(value);
                (held, false)
            }
            // Its dict is the one it has now, which may be a copy made to take the key from.
            Taken::DoesntFit => (held, false),
            // The key's let go of once its message is written.
            Taken::Missing => return (held, true),
            Taken::NotOne => (dict, false),
        };
        let_go_of_key(state, at, key, whose);
        taken
    });
    if missing {
        fail_without(popped, key, whose, |message| Diagnostic::new(message, span(start, end)));
    }
    popped
}

/// Fails saying `dict` has no `key`, shown as printing shows it inside a collection, and lets go
/// of the key. A key that writes its own text does so here, so nothing of the runtime is in use,
/// and where that fails, its failure is the one.
fn fail_without(dict: i64, key: &[u64], whose: Key, failure: impl FnOnce(String) -> Diagnostic) {
    let at = u64::try_from(dict).unwrap_or(0);
    let key_word = with(|state| state.heap.block(at).and_then(|block| kind(state, block)).map(|kind| kind.0));
    let element = with(|state| element_in_place(state, key_word?));
    let key_text = match (key_word, key) {
        (Some(Word::InPlace(_)), key) if let Some(element) = &element => {
            super::heap::shown::shown_in_place(element, key)
        }
        (Some(Word::Plain(_) | Word::Block(_)), &[address, ..]) => super::heap::shown::shown(address),
        (Some(Word::U64), &[bits, ..]) => bits.to_string(),
        (Some(Word::F32), &[bits, ..]) => crate::format::float32(f64::from_bits(bits)),
        _ => super::heap::with_room_to_read(|| {
            with(|state| crate::format::repr(&key_value(state, key_word.unwrap_or(Word::Int), key)))
        }),
    };
    with(|state| let_go_of_key(state, at, key, whose));
    if !super::failed() {
        super::fail_with(failure(format!("the dict has no key {key_text}")));
    }
}

/// The value the last `pop` took out, as a word, with its owner.
pub extern "C" fn popped() -> i64 {
    POPPED.replace(0).cast_signed()
}

/// The most slots a dict keeps through `clear` for each entry it had used. One that once held far
/// more than it does now is made anew, small, so clearing it takes time in proportion to what's
/// in it and not to the most it ever held.
const SLOTS_KEPT: usize = 32;

/// Empties the dict at `at` in its own block, letting go of what its entries hold. `None`, with
/// nothing changed, for one that has another owner, one a lock's log has, whose words it may have
/// to put back, and one with far more room than it uses.
fn emptied(state: &mut State, at: u64) -> Option<()> {
    let block = state.heap.block(at)?;
    if !state.heap.is_alone(at, block) {
        return None;
    }
    let layout = layout(state, block)?;
    let (start, used) = (entries_at(block), entries_used(block));
    let slots = usize::try_from(*block.get(4)?).ok()? + 1;
    if slots > MIN_SLOTS.max(used * SLOTS_KEPT) {
        return None;
    }
    let live = entries(block, layout.width());
    let block = state.heap.block_mut(at)?;
    block.get_mut(DICT_HEADER_WORDS..start + used * layout.width())?.fill(0);
    block.get_mut(2..4)?.fill(0);
    for entry in live.chunks_exact(layout.width()) {
        release_entry(state, layout, entry);
    }
    Some(())
}

/// `set.clear()`: takes over the set's owner and gives back an empty set's.
///
/// One nothing else holds is emptied where it is and keeps its room, as a list does, so one filled
/// and cleared every frame allocates only until it has room for what it holds.
pub extern "C" fn set_clear(set: i64) -> i64 {
    super::made_with("fennec_set_clear", |state| {
        let at = u64::try_from(set).unwrap_or(0);
        if emptied(state, at).is_some() {
            return set;
        }
        let shape = state.heap.block(at).and_then(shape_word).unwrap_or(0);
        release(state, at);
        let width = shape_layout(state, shape).map_or(ENTRY_WORDS, Layout::width);
        let empty = build(state, (shape, Hashing::Fast), width, &[], 0);
        state.heap.insert(empty)
    })
}

/// Fails with the language's message for a key a dict doesn't have, read or changed with `+=` and
/// the like: compiled code reads the value for a change as it reads one to use, so `_augmented`,
/// which says it's for a change, is passed as 0, and the help says both.
pub extern "C" fn missing(dict: i64, key: i64, _augmented: i8, start: i64, end: i64) {
    missing_words(dict, &[key.cast_unsigned()], Key::HandedOver, (start, end));
}

/// `missing` for a dict of string keys held as headers, the key given as its header's words.
pub extern "C" fn missing_header(dict: i64, a: u64, b: u64, c: u64, _augmented: i8, start: i64, end: i64) {
    missing_words(dict, &[a, b, c], Key::Lent, (start, end));
}

fn missing_words(dict: i64, key: &[u64], whose: Key, (start, end): (i64, i64)) {
    fail_without(dict, key, whose, |message| {
        Diagnostic::new(message, span(start, end)).with_help(
            "use `d.get(key)`, which gives None instead, or, to count, a `Counter`, which starts from 0",
        )
    });
}

/// Adds the addresses of the blocks a dict's block owns to `found`, read where its entries are,
/// with no copy of them.
pub(super) fn children(state: &State, block: &[u64], found: &mut Vec<u64>) {
    let Some(layout) = layout(state, block) else { return };
    if layout.in_place() {
        return children_in_place(state, block, layout, found);
    }
    // Numbers as keys and values hold no blocks, so there's nothing to look through.
    if !layout.value.owned() && !layout.key.owned() && layout.key != Word::Text {
        return;
    }
    // Room for a key's block and a value's in each entry at once: grown one at a time, the list
    // would double, copying itself on the way, and end with room for twice what it holds.
    let each =
        usize::from(layout.key.owned() || layout.key == Word::Text) + usize::from(layout.value.owned());
    found.reserve(entries_used(block) * each);
    each_child(layout, block, |child| found.push(child));
}

/// How many entries a dict's block has used, those removed since among them.
fn entries_used(block: &[u64]) -> usize {
    block.get(3).and_then(|used| usize::try_from(*used).ok()).unwrap_or(0)
}

/// What a block is, as freeing it sees a dict.
pub(super) enum Entries {
    /// It isn't a dict's.
    NotADict,
    /// A dict's whose values are held in place, for [`each_in_place`], by the plan of the kind
    /// [`in_place_kind`] names.
    InPlace(Layout),
    /// A dict's whose values are a word each, laid out so, for [`each_child`].
    Words(Layout),
}

/// Whether a block is a dict's, and how its values are held, read once for its free.
#[inline]
pub(super) fn held_entries(state: &State, block: &[u64]) -> Entries {
    match layout(state, block) {
        None => Entries::NotADict,
        Some(layout) if layout.in_place() => Entries::InPlace(layout),
        Some(layout) => Entries::Words(layout),
    }
}

/// Gives `each` the address of every block a dict of one-word values owns, each entry's key and
/// then its value, as they're read: what [`children`] adds to its list, with no list made. A dict
/// whose values are held in place isn't one this reads.
#[inline]
pub(super) fn each_child(layout: Layout, block: &[u64], mut each: impl FnMut(u64)) {
    debug_assert!(!layout.in_place(), "a dict of values in place is walked by their kind");
    // Numbers as keys and values hold no blocks, so there's nothing to look through.
    if !layout.value.owned() && !layout.key.owned() && layout.key != Word::Text {
        return;
    }
    let start = entries_at(block);
    let words = block.get(start..start + entries_used(block) * layout.width()).unwrap_or_default();
    for entry in words.chunks_exact(layout.width()).filter(|entry| entry.first() != Some(&REMOVED)) {
        if let Some(key) = key_block(layout.key, key_of(layout, entry)) {
            each(key);
        }
        if layout.value.owned() {
            each(value_of(entry));
        }
    }
}

/// The kind of a dict's values held in place, by its number in the program's table of kinds.
pub(super) fn in_place_kind(layout: Layout) -> Option<usize> {
    let Word::InPlace(number) = layout.value else { return None };
    usize::try_from(number).ok()
}

/// Whether a dict's keys are held in blocks: a string's, or a one-word key that's a block's.
pub(super) fn keys_held_in_blocks(layout: Layout) -> bool {
    layout.key.owned() || layout.key == Word::Text
}

/// Gives `each` every live entry of a dict whose values are held in place, as it's read: the
/// block its key is held in, if it's held in one, and its value's words. What [`children`] adds to
/// its list, with no list made and no walk of the values' kind.
#[inline]
pub(super) fn each_in_place(layout: Layout, block: &[u64], mut each: impl FnMut(Option<u64>, &[u64])) {
    debug_assert!(layout.in_place(), "a dict of one-word values is walked by `each_child`");
    let start = entries_at(block);
    let words = block.get(start..start + entries_used(block) * layout.width()).unwrap_or_default();
    for entry in words.chunks_exact(layout.width()).filter(|entry| entry.first() != Some(&REMOVED)) {
        each(key_block(layout.key, key_of(layout, entry)), value_words(layout, entry));
    }
}

/// `children` for a dict that holds its values in place: each entry's key, if it's held in a
/// block, and each block its value's words hold. Apart from `children`, as each walk of a value in
/// place is from the walk of a one-word value, so that one is the loop it always was.
#[inline(never)]
fn children_in_place(state: &State, block: &[u64], layout: Layout, found: &mut Vec<u64>) {
    let Some(element) = element_in_place(state, layout.value) else { return };
    // Keys and values of kinds that hold no blocks, as numbers and structs of numbers are, leave
    // nothing to look through.
    if !layout.key.owned() && layout.key != Word::Text && !super::heap::holds_blocks(&element) {
        return;
    }
    let used = block.get(3).and_then(|used| usize::try_from(*used).ok()).unwrap_or(0);
    let start = entries_at(block);
    let words = block.get(start..start + used * layout.width()).unwrap_or_default();
    for entry in words.chunks_exact(layout.width()).filter(|entry| entry.first() != Some(&REMOVED)) {
        found.extend(key_block(layout.key, key_of(layout, entry)));
        super::heap::held_addresses(&element, value_words(layout, entry), found);
    }
}

/// Where among a dict's words its live entries hold the addresses of other blocks.
pub(super) fn child_places(state: &State, block: &[u64], found: &mut Vec<usize>) {
    let Some(layout) = layout(state, block) else { return };
    if layout.in_place() {
        return child_places_in_place(state, block, layout, found);
    }
    let used = block.get(3).and_then(|used| usize::try_from(*used).ok()).unwrap_or(0);
    let start = entries_at(block);
    for at in 0..used {
        let entry = start + at * layout.width();
        let Some(words) = block.get(entry..entry + layout.width()) else { return };
        if words.first() == Some(&REMOVED) {
            continue;
        }
        if key_block(layout.key, key_of(layout, words)).is_some_and(|held| held != 0) {
            found.push(entry + 1);
        }
        if layout.value.owned() && value_of(words) != 0 {
            found.push(entry + layout.value_at());
        }
    }
}

/// `child_places` for a dict that holds its values in place.
#[inline(never)]
fn child_places_in_place(state: &State, block: &[u64], layout: Layout, found: &mut Vec<usize>) {
    let Some(element) = element_in_place(state, layout.value) else { return };
    let used = block.get(3).and_then(|used| usize::try_from(*used).ok()).unwrap_or(0);
    let start = entries_at(block);
    for at in 0..used {
        let entry = start + at * layout.width();
        let Some(words) = block.get(entry..entry + layout.width()) else { return };
        if words.first() == Some(&REMOVED) {
            continue;
        }
        if key_block(layout.key, key_of(layout, words)).is_some_and(|held| held != 0) {
            found.push(entry + 1);
        }
        // Each place among the value's words that holds a block, as in a list's item.
        super::heap::boxed_words(&element, block, &mut (entry + layout.value_at()), found);
    }
}

/// A dict's block as a `Value`.
pub(super) fn read(state: &State, block: &[u64]) -> Value {
    let Some(layout) = layout(state, block) else { return Value::None };
    if layout.value == Word::Nothing {
        return read_set(state, layout, block);
    }
    if layout.in_place() {
        return read_in_place(state, layout, block);
    }
    let pairs: Vec<_> = entries(block, layout.width())
        .chunks_exact(layout.width())
        .map(|entry| {
            (
                key_value(state, layout.key, key_of(layout, entry)),
                word_value(state, layout.value, value_of(entry)),
            )
        })
        .collect();
    Value::Dict(std::rc::Rc::new(pairs.into()))
}

/// `read` for a dict that holds its values in place, each read as a list's item of its kind is.
#[inline(never)]
fn read_in_place(state: &State, layout: Layout, block: &[u64]) -> Value {
    let Some(element) = element_in_place(state, layout.value) else { return Value::None };
    let pairs: Vec<_> = entries(block, layout.width())
        .chunks_exact(layout.width())
        .map(|entry| {
            (
                key_value(state, layout.key, key_of(layout, entry)),
                super::heap::read_in_place(state, &element, value_words(layout, entry)),
            )
        })
        .collect();
    Value::Dict(std::rc::Rc::new(pairs.into()))
}

/// Writes a dict or a set as it shows, in the order its entries were added.
pub(super) fn shown(state: &State, block: &[u64], out: &mut Written) {
    let Some(layout) = layout(state, block) else {
        out.push_str("None");
        return;
    };
    let is_set = layout.value == Word::Nothing;
    // Read where they are, not from a copy: a value of a type with its own `str` is noted by its
    // place, and written once this is done.
    let mut held = entries_in_place(block, layout.width()).peekable();
    if is_set && held.peek().is_none() {
        out.push_str("set()");
        return;
    }
    // What a value in place is laid out as: nothing, for a value that's a word.
    let in_place = if layout.in_place() { element_in_place(state, layout.value) } else { None };
    out.push('{');
    for (at, entry) in held.enumerate() {
        if at > 0 {
            out.push_str(", ");
        }
        word_shown(state, layout.key, key_of(layout, entry), out);
        if !is_set {
            out.push_str(": ");
            match &in_place {
                Some(element) => {
                    super::heap::shown::item(state, element, &mut value_words(layout, entry).iter(), out);
                }
                None => word_shown(state, layout.value, entry.last().map_or(&[], std::slice::from_ref), out),
            }
        }
    }
    out.push('}');
}

fn word_shown(state: &State, word: Word, words: &[u64], out: &mut Written) {
    let element = match word {
        Word::Int => Element::Int,
        Word::Float => Element::Float,
        Word::U64 => Element::U64,
        Word::F32 => Element::F32,
        Word::Bool => Element::Bool,
        Word::Text => Element::Text,
        // By its kind, as a `shared` value's block says nothing without its lock.
        Word::Block(number) => {
            let kind = usize::try_from(number).ok().and_then(|number| state.tables.blocks.get(number));
            kind.map_or(Element::Str, |kind| kind.as_ref().clone())
        }
        Word::Str | Word::Plain(_) | Word::Nothing => Element::Str,
        // A key's: a value in place is shown in `shown`, which looks its kind up once.
        Word::InPlace(_) => element_in_place(state, word).map_or(Element::Str, |kind| kind.as_ref().clone()),
    };
    super::heap::shown::item(state, &element, &mut words.iter(), out);
}

/// A set's block as a `Value`.
fn read_set(state: &State, layout: Layout, block: &[u64]) -> Value {
    let items = entries(block, layout.width())
        .chunks_exact(layout.width())
        .map(|entry| key_value(state, layout.key, key_of(layout, entry)))
        .collect();
    Value::Set(std::rc::Rc::new(items))
}

/// A key's words as a `Value`.
fn key_value(state: &State, word: Word, key: &[u64]) -> Value {
    if let (Word::Text, Ok(&[a, b, c])) = (word, <&[u64; 3]>::try_from(key)) {
        return Value::str(&super::text::text_of(state, &[a, b, c]));
    }
    if let Some(element) = element_in_place(state, word) {
        return super::heap::read_in_place(state, &element, key);
    }
    word_value(state, word, key.first().copied().unwrap_or(0))
}

fn word_value(state: &State, word: Word, bits: u64) -> Value {
    match word {
        Word::Int | Word::U64 => Value::Int(i64::from_ne_bytes(bits.to_ne_bytes())),
        Word::Float | Word::F32 => Value::Float(f64::from_bits(bits)),
        Word::Bool => Value::Bool(bits != 0),
        Word::Str | Word::Plain(_) | Word::Block(_) => super::heap::read_block(state, bits),
        // A value in place is more than a word, and is read by its own kind of item, in `read`.
        Word::Nothing | Word::Text | Word::InPlace(_) => Value::Unit,
    }
}

/// A new block owned once holding a dict from a `Value`, if every key and value is of
/// the kind the shape says.
/// The name of a tuple key's shape, from its items: `(int, str)`, or `(Spot, (int, int))`. A key
/// holds only what can be one, so each item is a number, a string, a bool, a plain struct or enum,
/// or a tuple of those.
fn tuple_name(items: &[Value]) -> Option<String> {
    let names: Vec<String> = items
        .iter()
        .map(|item| match item {
            Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Str(_) => Some(item.type_name()),
            Value::Instance(instance) => Some(instance.type_name.to_string()),
            Value::Tuple(inner) => tuple_name(inner),
            _ => None,
        })
        .collect::<Option<_>>()?;
    Some(format!("({})", names.join(", ")))
}

pub(super) fn write(state: &mut State, shape: u64, value: &Value) -> Option<i64> {
    let layout = shape_layout(state, shape)?;
    let (key_word, value_word) = (layout.key, layout.value);
    let set: Vec<(Value, Value)>;
    let pairs = match value {
        Value::Dict(pairs) if value_word != Word::Nothing => &pairs[..],
        Value::Set(items) if value_word == Word::Nothing => {
            set = items.iter().map(|item| (item.clone(), Value::Unit)).collect();
            &set
        }
        _ => return None,
    };
    let words = |state: &mut State, word: Word, value: &Value| -> Option<u64> {
        Some(match (word, value) {
            (Word::Int | Word::U64, Value::Int(n)) => u64::from_ne_bytes(n.to_ne_bytes()),
            (Word::Float | Word::F32, Value::Float(x)) => x.to_bits(),
            (Word::Bool, Value::Bool(b)) => u64::from(*b),
            (Word::Str, Value::Str(text)) => u64::try_from(text_address(state, text)).ok()?,
            (Word::Nothing, Value::Unit) => 0,
            (Word::Plain(_), Value::Instance(instance)) => {
                let shape = super::heap::shape_named(state, &instance.type_name)?;
                u64::try_from(super::heap::write_block(state, shape, value)?).ok()?
            }
            // A tuple's shape is named by its items' types, as `(int, str)`.
            (Word::Plain(_), Value::Tuple(items)) => {
                let shape = super::heap::shape_named(state, &tuple_name(items)?)?;
                u64::try_from(super::heap::write_block(state, shape, value)?).ok()?
            }
            (Word::Block(number), value) => {
                let element = state.tables.blocks.get(usize::try_from(number).ok()?).cloned()?;
                let mut held = Vec::with_capacity(1);
                super::heap::write(state, &element, value, &mut held)?;
                *held.first()?
            }
            _ => return None,
        })
    };
    let mut entries = Vec::with_capacity(pairs.len() * layout.width());
    for (key, value) in pairs {
        let key = match (key_word, key) {
            (Word::Text, Value::Str(text)) => Some(super::text::header(state, text).to_vec()),
            // Its words hold no blocks, so there's nothing to let go of when one's wrong.
            (Word::InPlace(_), key) => element_in_place(state, key_word).and_then(|element| {
                let mut held = Vec::with_capacity(layout.value_at() - 1);
                super::heap::write(state, &element, key, &mut held)?;
                (held.len() == layout.value_at() - 1).then_some(held)
            }),
            _ => words(state, key_word, key).map(|key| vec![key]),
        };
        // A value in place is written as its kind of item is in a list, to exactly its width.
        let value = match element_in_place(state, value_word) {
            Some(element) => {
                let mut held = Vec::with_capacity(layout.value_words());
                let written = super::heap::write(state, &element, value, &mut held);
                let whole = written.is_some() && held.len() == layout.value_words();
                if !whole {
                    // What was written before it went wrong holds blocks made for it: zeros
                    // stand for the rest, which hold nothing.
                    held.resize(layout.value_words(), 0);
                    let mut made = Vec::new();
                    super::heap::held_addresses(&element, &held, &mut made);
                    for address in made {
                        release(state, address);
                    }
                }
                whole.then_some(held)
            }
            None => words(state, value_word, value).map(|value| vec![value]),
        };
        let (key, value) = match (key, value) {
            (Some(key), Some(value)) => (key, value),
            (key, value) => {
                // What was made so far goes, and every entry before.
                release_parts(state, layout, key.as_deref(), value.as_deref());
                for entry in entries.chunks_exact(layout.width()) {
                    release_entry(state, layout, entry);
                }
                return None;
            }
        };
        entries.push(hash_key(state, key_word, &key, Hashing::Fast));
        entries.extend(key);
        entries.extend(value);
    }
    let block = build(state, (shape, Hashing::Fast), layout.width(), &entries, pairs.len());
    Some(state.heap.insert(block))
}

#[inline]
fn release_entry(state: &mut State, layout: Layout, entry: &[u64]) {
    if layout.in_place() {
        return release_in_place(state, layout, entry);
    }
    let held = [key_block(layout.key, key_of(layout, entry)), layout.value.owned().then(|| value_of(entry))];
    for address in held.into_iter().flatten() {
        release(state, address);
    }
}

/// Lets go of what a key and a value made for a dict's entry hold, either of which may be missing.
fn release_parts(state: &mut State, layout: Layout, key: Option<&[u64]>, value: Option<&[u64]>) {
    let mut held: Vec<u64> = key.and_then(|key| key_block(layout.key, key)).into_iter().collect();
    match (element_in_place(state, layout.value), value) {
        (Some(element), Some(value)) => super::heap::held_addresses(&element, value, &mut held),
        (None, Some(value)) if layout.value.owned() => held.extend(value),
        _ => {}
    }
    for address in held {
        release(state, address);
    }
}

/// `release_entry` for an entry whose value is held in place, out of line as `retain_in_place` is.
#[inline(never)]
fn release_in_place(state: &mut State, layout: Layout, entry: &[u64]) {
    for address in held_in_place(state, layout, entry) {
        release(state, address);
    }
}

/// Whether two dicts' blocks hold the same keys with equal values, in any order.
pub(super) fn equal(state: &State, left: &[u64], right: &[u64], later: &mut Vec<(u64, u64)>) -> bool {
    let (Some(layout), theirs) = (layout(state, left), layout(state, right)) else { return false };
    // Dicts of the same type always share a layout, so differing ones are never equal.
    if theirs != Some(layout) {
        return false;
    }
    if layout.in_place() {
        return equal_in_place(state, layout, (left, right), later);
    }
    let (ours, theirs) = (entries(left, layout.width()), entries(right, layout.width()));
    ours.len() == theirs.len()
        && ours.chunks_exact(layout.width()).all(|entry| {
            let (hash, value) = (entry.first().copied().unwrap_or(0), value_of(entry));
            match find(state, right, layout, key_of(layout, entry), hash) {
                Probe::Found(at) => value_place(right, layout, at)
                    .and_then(|place| right.get(place))
                    .is_some_and(|other| match layout.value {
                        Word::Float | Word::F32 => {
                            crate::value::floats_same(f64::from_bits(value), f64::from_bits(*other))
                        }
                        Word::Str | Word::Plain(_) | Word::Block(_) => {
                            super::heap::compare_later(later, value, *other)
                        }
                        Word::Int
                        | Word::U64
                        | Word::Bool
                        | Word::Nothing
                        | Word::Text
                        | Word::InPlace(_) => value == *other,
                    }),
                Probe::Empty(_) => false,
            }
        })
}

/// `equal` for two dicts that hold their values in place: the same keys, each with values that
/// are the same as two items of their kind in a list are.
#[inline(never)]
fn equal_in_place(
    state: &State,
    layout: Layout,
    (left, right): (&[u64], &[u64]),
    later: &mut Vec<(u64, u64)>,
) -> bool {
    let Some(element) = element_in_place(state, layout.value) else { return false };
    let (ours, theirs) = (entries(left, layout.width()), entries(right, layout.width()));
    ours.len() == theirs.len()
        && ours.chunks_exact(layout.width()).all(|entry| {
            let hash = entry.first().copied().unwrap_or(0);
            match find(state, right, layout, key_of(layout, entry), hash) {
                Probe::Found(at) => value_place(right, layout, at)
                    .and_then(|place| right.get(place..place + layout.value_words()))
                    .is_some_and(|other| {
                        super::heap::same_words_here(&element, value_words(layout, entry), other, later)
                    }),
                Probe::Empty(_) => false,
            }
        })
}

#[cfg(test)]
mod tests;
