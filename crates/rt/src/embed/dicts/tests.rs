//! Dicts whose values are held in place, built straight in the heap: nothing native code makes
//! holds one yet, so these are the only ones there are.

use std::rc::Rc;

use super::super::{Tables, finish, heap, start, with};
use super::{Word, shape};
use crate::packed::Element;
use crate::value::{Instance, Value};

const LONG: &str = "a name long enough for a block of its own";

fn named(name: &str, fields: Vec<(&str, Element)>) -> Element {
    let fields = fields.into_iter().map(|(field, element)| (Rc::from(field), element)).collect();
    Element::Struct { name: Rc::from(name), fields, tuple: false }
}

/// A tuple of a number and a string's header, laid out as a struct, as a backend lays one out.
fn int_and_text() -> Element {
    let fields = vec![(Rc::from("0"), Element::Int), (Rc::from("1"), Element::Text)];
    Element::Struct { name: Rc::from("(int, str)"), fields, tuple: true }
}

/// A struct of five words: a number, a string's header and a list.
fn point() -> Element {
    named(
        "Point",
        vec![("x", Element::Int), ("name", Element::Text), ("near", Element::List(Rc::new(Element::Int)))],
    )
}

/// A result of a `Point` or a string, its `Err` case written first: number 3.
fn point_or_text() -> Element {
    Element::Enum {
        name: Rc::from("Result[Point, str]"),
        cases: vec![
            (Rc::from("Err"), vec![(Rc::from("error"), Element::Text)]),
            (Rc::from("Ok"), vec![(Rc::from("value"), point())]),
        ],
        words: 6,
    }
}

/// The kinds of item a run here has: a `Point`, a tuple of a number and a string, an optional
/// `Point`, a result of a `Point` or a string, a `Visit` of two numbers, and a string held as its
/// header: numbers 0 to 5.
fn elements() -> Vec<Rc<Element>> {
    let pair = int_and_text();
    let none: Vec<(Rc<str>, Element)> = Vec::new();
    let maybe = Element::Enum {
        name: Rc::from("Option[Point]"),
        cases: vec![(Rc::from("None"), none), (Rc::from("Some"), vec![(Rc::from("value"), point())])],
        words: 6,
    };
    let visit = named("Visit", vec![("cost", Element::Int), ("from", Element::Int)]);
    vec![
        Rc::new(point()),
        Rc::new(pair),
        Rc::new(maybe),
        Rc::new(point_or_text()),
        Rc::new(visit),
        Rc::new(Element::Text),
    ]
}

/// The kinds of dict a run here has whose keys are held in place, each a `Visit`: with a number, a
/// `Point` in place, a string's block and nothing for values.
fn keyed_in_place() -> Vec<(Word, Word)> {
    let visit = Word::InPlace(4);
    vec![(visit, Word::Int), (visit, Word::InPlace(0)), (visit, Word::Str), (visit, Word::Nothing)]
}

/// Starts a run with those kinds of item.
fn started() {
    let tables = Tables {
        shapes: vec![Rc::new(Element::Str)],
        elements: elements(),
        dicts: keyed_in_place(),
        str_shape: 0,
        ..Tables::default()
    };
    start(tables, crate::Inputs::default());
}

fn a_point(x: i64, name: &str, near: &[i64]) -> Value {
    let fields = vec![
        (Rc::from("x"), Value::Int(x)),
        (Rc::from("name"), Value::str(name)),
        (Rc::from("near"), Value::list(near.iter().map(|n| Value::Int(*n)).collect())),
    ];
    Value::Instance(Rc::new(Instance {
        type_name: Rc::from("Point"),
        case: None,
        fields,
        is_error: false,
        cause: None,
        notes: None,
    }))
}

fn dict_of(pairs: Vec<(Value, Value)>) -> Value {
    Value::Dict(Rc::new(pairs.into()))
}

/// A dict's block made from a `Value`, for keys of `key` and values in place of kind `element`.
fn made(key: Word, element: u32, value: &Value) -> u64 {
    let shape = shape(0, key, Word::InPlace(element)).unwrap();
    with(|state| super::write(state, shape, value).and_then(|at| u64::try_from(at).ok())).unwrap()
}

fn read(at: u64) -> Value {
    with(|state| Some(super::read(state, state.heap.block(at)?))).unwrap()
}

fn shown(at: u64) -> String {
    heap::shown::shown(at)
}

fn live() -> usize {
    with(|state| state.heap.live())
}

fn let_go(at: u64) {
    with(|state| heap::release(state, at));
}

fn points() -> Value {
    dict_of(vec![
        (Value::Int(7), a_point(1, "short", &[1, 2])),
        (Value::Int(-3), a_point(2, LONG, &[])),
        (Value::Int(40), a_point(3, LONG, &[9])),
    ])
}

/// How many slots past their own the keys with these hashes land in 2,048 slots, all together.
fn walked(hashes: impl Iterator<Item = u64>) -> usize {
    let mut taken = vec![false; 2048];
    let mut walked = 0;
    for hash in hashes {
        let mut slot = usize::try_from(hash).unwrap() & 2047;
        while std::mem::replace(&mut taken[slot], true) {
            slot = (slot + 1) & 2047;
            walked += 1;
        }
    }
    walked
}

/// Ints in a row, as ids and counters are, hardly land on each other's slots, and ints any other
/// distance apart do little more than keys at random, whatever a run's seed. The dicts here are as
/// full as they get before they grow, where keys at random walk about 90 slots past their own, all
/// together. With the multiplier that words are mixed by, ints in a row walked 83.
#[test]
fn ints_hardly_land_on_each_other_s_slots() {
    const SEEDS: u64 = 64;
    let walked_on_average = |apart: u64| {
        let of_a_seed = |seed: u64| walked((0..514).map(|at| super::hash_int((at * apart) ^ seed)));
        let all: usize = (1..=SEEDS).map(|seed| of_a_seed(super::folded(seed))).sum();
        all / usize::try_from(SEEDS).unwrap()
    };
    let in_a_row = walked_on_average(1);
    assert!(in_a_row < 20, "ints in a row walked {in_a_row}");
    let powers = (1..=48).map(|shift| 1 << shift);
    for apart in powers.chain([3, 5, 7, 10, 24, 60, 100, 250, 1000, 1597, 3600, 10_946, 86_400, 1_000_000]) {
        let walked = walked_on_average(apart);
        assert!(walked < 1_000, "ints {apart} apart walked {walked}");
    }
}

/// Keys of the shapes programs use spread over a dict's slots: names told apart by their last bytes,
/// whole numbers as floats, ints apart by a big power of two, and points. Each sits a few slots from
/// its first, as keys hashed at random would. Before, 1,500 names like `key 12` sat 127 on average,
/// and as many floats 750.
#[test]
fn keys_that_differ_in_a_few_bits_spread_over_a_dict_s_slots() {
    let text = |text: &str| {
        let mut bytes = text.as_bytes().to_vec();
        bytes.resize(bytes.len().next_multiple_of(8), 0);
        let words: Vec<u64> = bytes.as_chunks().0.iter().map(|word| u64::from_le_bytes(*word)).collect();
        super::hash_text(u64::try_from(text.len()).unwrap(), &words)
    };
    for name in ["", "key ", "cust-", "item-0", "customer-1", "https://example.com/page/"] {
        assert!(walked((0..1500).map(|at| text(&format!("{name}{at}")))) < 6_000, "{name:?}");
    }
    for shift in [0, 8, 32, 40, 50] {
        assert!(walked((0..1500).map(|at| super::hash_int(at << shift))) < 6_000, "ints << {shift}");
    }
    let float = |at: u32| f64::from(at).to_bits();
    assert!(walked((0..1500).map(|at| super::hash_int(float(at)))) < 6_000, "floats");
    let points = (0..1500).map(|at| super::hash_words(&[float(at / 40), float(at % 40)]));
    assert!(walked(points) < 6_000, "points of floats");
}

/// A table is never full, so a lookup for a key it doesn't hold always ends, and past the smallest
/// ones it's never much more than a quarter full, which keeps lookups short.
#[test]
fn a_table_grows_when_a_quarter_full() {
    assert_eq!(super::capacity(super::MIN_SLOTS), 6);
    for power in 4..40 {
        let slots = 1 << power;
        assert!(super::capacity(slots) < slots, "{slots} slots");
        assert_eq!(super::capacity(slots), slots / 4 + 2);
    }
}

/// A table gets the fewest slots that have room for what's asked, and past what a slot can count to,
/// as many as there can be. Only a dict with too many keys for those is too big.
#[test]
fn a_table_has_room_for_what_s_asked_up_to_what_a_slot_counts_to() {
    assert_eq!(super::slots_for(0, 0), Some(16));
    assert_eq!(super::slots_for(5, 6), Some(16));
    assert_eq!(super::slots_for(6, 0), Some(16));
    assert_eq!(super::slots_for(5, 7), Some(32));
    assert_eq!(super::slots_for(7, 0), Some(32));
    let most = 1 << 33;
    assert_eq!(super::slots_for(1 << 30, super::capacity(most)), Some(most));
    assert_eq!(super::slots_for(1 << 30, super::capacity(most) + 1), Some(most));
    assert_eq!(super::slots_for(super::capacity(most) - 1, 1 << 40), Some(most));
    assert_eq!(super::slots_for(super::capacity(most), 0), Some(most));
    assert_eq!(super::slots_for(super::capacity(most), 1 << 40), None);
}

/// A dict's block has room for its header, its slots and its entries, and not a word more.
#[test]
fn a_table_takes_no_more_memory_than_it_needs() {
    started();
    for (room, slots) in [(0, 16), (7, 32), (100, 512)] {
        let (block, given) = with(|state| super::with_room(state, 3, 0, room));
        assert_eq!(given, slots);
        assert_eq!(block.len(), super::DICT_HEADER_WORDS + slots / 2 + super::capacity(slots) * 3);
    }
    finish();
}

/// A slot has half a word, and its other half is another slot's: taking one leaves its neighbour as
/// it was, and an entry's number is read back whole, the biggest there is included.
#[test]
fn two_slots_share_a_word() {
    let mut block = [0; super::DICT_HEADER_WORDS + 2];
    let biggest = usize::try_from(u32::MAX - 1).unwrap();
    for (slot, entry) in [(1, 0), (2, biggest), (3, 7)] {
        assert_eq!(super::slot_entry(&block, slot), None, "slot {slot}");
        super::take_slot(&mut block, slot, entry).unwrap();
        assert_eq!(super::slot_entry(&block, slot), Some(entry), "slot {slot}");
    }
    assert_eq!([0, 1, 2].map(|slot| super::slot_entry(&block, slot)), [None, Some(0), Some(biggest)]);
    assert_eq!(block[super::DICT_HEADER_WORDS..], [1 << 32, 8 << 32 | u64::from(u32::MAX)]);
    assert_eq!(super::take_slot(&mut block, 4, 0), None, "past the block");
}

/// A fixed seed, as a test or a replay has, fixes only the fast hash's: the strong hash's key is
/// random in every run. With it fixed too, keys chosen to collide under a seed whoever chose them
/// knows could be chosen to collide under the strong hash as well.
#[test]
fn a_fixed_seed_leaves_the_strong_hash_s_key_random() {
    use std::hash::Hasher as _;
    assert_eq!(super::hash_seed(), 0, "a test's seed is fixed");
    let mut fixed = std::collections::hash_map::DefaultHasher::new();
    fixed.write_u64(0);
    fixed.write_u64(1);
    assert_ne!(super::strong_step(0, 1), fixed.finish(), "the strong hash has a fixed key");
    assert_eq!(super::strong_step(0, 1), super::strong_step(0, 1), "one key for the whole run");
}

#[test]
fn a_dict_of_structs_in_place_reads_back_as_it_was_written() {
    started();
    let before = live();
    let dict = made(Word::Int, 0, &points());
    assert_eq!(read(dict), points());
    assert_eq!(
        shown(dict),
        format!(
            "{{7: Point(x=1, name=\"short\", near=[1, 2]), -3: Point(x=2, name=\"{LONG}\", near=[]), 40: \
             Point(x=3, name=\"{LONG}\", near=[9])}}"
        )
    );
    // The dict, two long names and three lists.
    assert_eq!(live(), before + 6);
    let_go(dict);
    assert_eq!(live(), before);
    finish();
}

/// Every block the heap holds is counted as many times as it's held, by the audit's own count.
fn audited(held: &[u64]) {
    let found = with(|state| heap::audit::audit(state, held));
    assert_eq!(found.wrong, Vec::new());
}

#[test]
fn a_shape_says_its_values_are_in_place_and_which_kind() {
    for key in [Word::Int, Word::Str, Word::Text, Word::Plain(0), Word::Float] {
        for number in [0, 1, 77, (1 << 19) - 1] {
            let made = shape(5, key, Word::InPlace(number)).unwrap();
            assert_eq!(super::shape_kinds(5, made), Some((key, Word::InPlace(number))));
            // No dict of blocks, and none of one-word values, has that shape.
            assert_ne!(shape(5, key, Word::Block(number)), Some(made));
            assert!(made > super::BELOW_COUNTED_DOWN);
        }
    }
    assert_eq!(shape(5, Word::Int, Word::InPlace(1 << 19)), None);
    // The lowest shape of blocks is still one of blocks.
    let lowest = shape(5, Word::F32, Word::Block((1 << 20) - 1)).unwrap();
    assert_eq!(super::shape_kinds(5, lowest), Some((Word::F32, Word::Block((1 << 20) - 1))));
    // Nothing above the highest dict of blocks is a dict, and the shape below the lowest one
    // counted down is an ordinary one's, or none.
    assert_eq!(super::shape_kinds(5, super::TOP_BLOCK_DICT + 1), None);
    assert_eq!(super::shape_kinds(5, super::BELOW_COUNTED_DOWN), None);
    // Nor has a dict whose keys are in place a word for its key.
    assert_eq!(super::shape_kinds(5, super::TOP_NUMBERED_DICT), None);
    assert_eq!(super::shape_kinds(5, super::BELOW_COUNTED_DOWN + 1), None);
    assert_eq!(super::shape_kinds(5, 5 + 1), Some((Word::Int, Word::Int)));
}

#[test]
fn an_entry_is_as_wide_as_its_key_and_its_values_kind() {
    started();
    let width = |key, element| {
        let shape = shape(0, key, Word::InPlace(element)).unwrap();
        with(|state| super::shape_layout(state, shape).map(|layout| (layout.width(), layout.value_at())))
    };
    // A hash, the key, then a `Point`'s five words, a tuple's four, an optional `Point`'s six or a
    // string's header's three.
    assert_eq!(width(Word::Int, 0), Some((7, 2)));
    assert_eq!(width(Word::Text, 0), Some((9, 4)));
    assert_eq!(width(Word::Int, 1), Some((6, 2)));
    assert_eq!(width(Word::Str, 2), Some((8, 2)));
    assert_eq!(width(Word::Int, 3), Some((8, 2)));
    assert_eq!(width(Word::Int, 4), Some((4, 2)));
    // A string's header as the value: three words, after a number's key or a header's.
    assert_eq!(width(Word::Int, 5), Some((5, 2)));
    assert_eq!(width(Word::Text, 5), Some((7, 4)));
    // A kind the run doesn't have is no dict's.
    assert_eq!(width(Word::Int, 6), None);
    finish();
}

#[test]
fn dicts_of_values_in_place_are_equal_by_what_the_values_hold() {
    started();
    let before = live();
    let dict = made(Word::Int, 0, &points());
    // The same pairs added in another order, each value's blocks its own.
    let Value::Dict(pairs) = points() else { panic!() };
    let mut turned: Vec<(Value, Value)> = pairs.iter().cloned().collect();
    turned.reverse();
    let other = made(Word::Int, 0, &dict_of(turned.clone()));
    assert!(with(|state| heap::same(state, dict, other)));
    // One name differs, in a block: and one list.
    for changed in [a_point(2, "another name long enough for a block", &[]), a_point(2, LONG, &[5])] {
        let mut differing = turned.clone();
        differing[1].1 = changed;
        let third = made(Word::Int, 0, &dict_of(differing));
        assert!(!with(|state| heap::same(state, dict, third)));
        let_go(third);
    }
    audited(&[dict, other]);
    let_go(dict);
    let_go(other);
    assert_eq!(live(), before);
    finish();
}

#[test]
fn a_shared_dict_copied_to_change_counts_what_each_value_holds_again() {
    started();
    let before = live();
    let dict = made(
        Word::Text,
        0,
        &dict_of(vec![(Value::str(LONG), a_point(1, LONG, &[4])), (Value::str("k"), a_point(2, "n", &[]))]),
    );
    with(|state| heap::retain(state, dict));
    let copy = with(|state| super::unshared(state, dict)).unwrap();
    assert_ne!(copy, dict);
    assert_eq!(read(copy), read(dict));
    // Each holds the key's block, the name's and the two lists: counted twice now, and right.
    audited(&[dict, copy]);
    let_go(dict);
    audited(&[copy]);
    assert_eq!(
        shown(copy),
        format!(
            "{{\"{LONG}\": Point(x=1, name=\"{LONG}\", near=[4]), \"k\": Point(x=2, name=\"n\", near=[])}}"
        )
    );
    let_go(copy);
    assert_eq!(live(), before);
    finish();
}

/// A dict of numbers, each to ten times itself, with room left past its entries.
fn tens(keys: std::ops::Range<i64>) -> u64 {
    let dict = super::new(i64::try_from(shape(0, Word::Int, Word::Int).unwrap()).unwrap(), 0);
    let filled = keys.fold(dict, |dict, key| super::set(dict, key, key * 10));
    u64::try_from(filled).unwrap()
}

/// `dict` with `key` set or taken out, where another owner still holds it as it was.
fn changed(dict: u64, key: i64, adds: bool) -> u64 {
    with(|state| heap::retain(state, dict));
    let given = i64::try_from(dict).unwrap();
    let new = if adds { super::set(given, key, key * 10) } else { super::pop(given, key, 0, 0) };
    assert!(!crate::embed::failed(), "{key}");
    u64::try_from(new).unwrap()
}

/// How many slots a dict has.
fn slots(dict: u64) -> u64 {
    with(|state| state.heap.block(dict)?.get(4).copied()).unwrap() + 1
}

/// Numbers and their tens, as `read` gives them.
fn tens_of(keys: impl Iterator<Item = i64>) -> Value {
    dict_of(keys.map(|key| (Value::Int(key), Value::Int(key * 10))).collect())
}

/// A shared dict changed by one owner is as it was to the other, whatever it holds, whatever was
/// taken out of it, and whatever the copy's room held before: every key is found in the copy, in
/// order, and as many can be added as to any dict.
#[test]
fn a_shared_dict_is_copied_whole_however_full_and_whatever_was_taken_out() {
    started();
    let before = live();
    for keys in [1, 2, 5, 6, 7, 17, 18, 19, 66, 200] {
        for taken in [0, keys / 4, keys / 2, keys - 1] {
            // A block of the same size let go of first, full of other keys, which the copy takes.
            let_go(tens(1_000..1_000 + keys));
            let mut dict = tens(0..keys);
            for key in 0..taken {
                dict = u64::try_from(super::pop(i64::try_from(dict).unwrap(), key, 0, 0)).unwrap();
                assert_eq!(super::popped(), key * 10);
            }
            for adds in [true, false] {
                // The last key is taken out, or a new one added, and then as many again.
                let key = if adds { keys } else { keys - 1 };
                let mut copy = changed(dict, key, adds);
                assert_ne!(copy, dict);
                assert_eq!(read(dict), tens_of(taken..keys), "{keys} {taken} {adds}");
                let end = if adds { keys + 1 } else { keys - 1 };
                assert_eq!(read(copy), tens_of(taken..end), "{keys} {taken} {adds}");
                for more in 500..500 + keys {
                    copy = u64::try_from(super::set(i64::try_from(copy).unwrap(), more, more * 10)).unwrap();
                }
                assert_eq!(read(copy), tens_of((taken..end).chain(500..500 + keys)), "{keys} {taken} {adds}");
                for key in (taken..end).chain(500..500 + keys) {
                    let found = with(|state| {
                        let block = state.heap.block(copy)?;
                        let layout = super::layout(state, block)?;
                        let hash = super::hash_int(key.cast_unsigned());
                        Some(super::find(state, block, layout, &[key.cast_unsigned()], hash))
                    });
                    assert!(matches!(found, Some(super::Probe::Found(_))), "{key} of {keys} {taken} {adds}");
                }
                audited(&[dict, copy]);
                let_go(copy);
            }
            let_go(dict);
        }
    }
    assert_eq!(live(), before);
    finish();
}

/// A copy has the slots the dict had, while it has room: a full one's has more only when a key is
/// added, and one that's had most of its keys taken out gives the room up.
#[test]
fn a_copied_dict_keeps_its_slots_while_they_fit_what_it_holds() {
    started();
    // Six keys fill 16 slots, and the seventh takes it to 64, with room for 18.
    for (keys, taken, adds, had, has) in [
        (5, 0, true, 16, 16),
        (6, 0, false, 16, 16),
        (6, 0, true, 16, 64),
        (17, 0, true, 64, 64),
        (18, 0, false, 64, 64),
        (18, 0, true, 64, 256),
        // Four keys of the 18 there's room for are enough to keep it, and three aren't.
        (17, 13, true, 64, 64),
        (17, 14, true, 64, 32),
        (17, 14, false, 64, 16),
    ] {
        let mut dict = tens(0..keys);
        for key in 0..taken {
            dict = u64::try_from(super::pop(i64::try_from(dict).unwrap(), key, 0, 0)).unwrap();
        }
        assert_eq!(slots(dict), had, "{keys} {taken}");
        let copy = changed(dict, if adds { keys } else { keys - 1 }, adds);
        assert_eq!(slots(copy), has, "{keys} {taken} {adds}");
        let_go(copy);
        let_go(dict);
    }
    finish();
}

/// A copy is counted as the words of the keys and values it holds, and one of an empty dict isn't
/// counted, as there's nothing to copy.
#[test]
fn a_dict_s_copy_is_counted_as_what_it_holds() {
    started();
    let counted = || with(|state| (state.heap.counts.copies, state.heap.counts.copied_bytes));
    let (empty, five) = (tens(0..0), tens(0..5));
    assert_eq!(counted(), (0, 0));
    let from_empty = changed(empty, 1, true);
    assert_eq!(counted(), (0, 0));
    let from_five = changed(five, 9, true);
    // A hash, a key and a value each.
    assert_eq!(counted(), (1, 5 * 3 * 8));
    for dict in [empty, five, from_empty, from_five] {
        let_go(dict);
    }
    finish();
}

/// A dict that hashes the strong way is copied with its slots as they are, so its copy does too.
#[test]
fn a_copied_dict_goes_on_hashing_the_way_it_did() {
    started();
    let dict = tens(0..10);
    with(|state| {
        let layout = super::layout(state, state.heap.block(dict)?)?;
        super::strengthen(state, dict, layout)
    })
    .unwrap();
    let copy = changed(dict, 10, true);
    let how = with(|state| Some(super::Hashing::of(state.heap.block(copy)?)));
    assert_eq!(how, Some(super::Hashing::Strong));
    assert_eq!(read(copy), tens_of(0..11));
    let without = changed(copy, 3, false);
    assert_eq!(read(without), tens_of((0..3).chain(4..11)));
    for dict in [dict, copy, without] {
        let_go(dict);
    }
    finish();
}

/// What a copy's keys and values hold is held once more, whichever of the two hold blocks: a long
/// name for a key, and one for a value.
#[test]
fn a_copied_dict_holds_its_keys_and_its_values_blocks() {
    started();
    let before = live();
    let long = |at: i64| Value::str(&format!("{LONG} {at}"));
    let pairs = |key: &dyn Fn(i64) -> Value, value: &dyn Fn(i64) -> Value| {
        dict_of((0..4).map(|at| (key(at), value(at))).collect())
    };
    let int = |at: i64| Value::Int(at);
    for (key, value, all) in [
        (Word::Text, Word::Int, pairs(&long, &int)),
        (Word::Str, Word::Int, pairs(&long, &int)),
        (Word::Int, Word::Str, pairs(&int, &long)),
        (Word::Text, Word::Str, pairs(&long, &long)),
        (Word::Int, Word::InPlace(5), pairs(&int, &long)),
    ] {
        let shape = shape(0, key, value).unwrap();
        let dict = with(|state| super::write(state, shape, &all).and_then(|at| u64::try_from(at).ok()));
        let dict = dict.unwrap();
        with(|state| heap::retain(state, dict));
        let copy = with(|state| super::unshared(state, dict)).unwrap();
        assert_ne!(copy, dict);
        audited(&[dict, copy]);
        let_go(dict);
        audited(&[copy]);
        assert_eq!(read(copy), all, "{key:?} {value:?}");
        let_go(copy);
        assert_eq!(live(), before, "{key:?} {value:?}");
    }
    finish();
}

#[test]
fn a_dict_of_values_in_place_grows_with_every_entry_whole() {
    started();
    let before = live();
    let pairs: Vec<(Value, Value)> = (0..40)
        .map(|at| (Value::Int(at * 3), a_point(at, if at % 2 == 0 { LONG } else { "odd" }, &[at])))
        .collect();
    let dict = made(Word::Int, 0, &dict_of(pairs.clone()));
    let (shape, width) = with(|state| {
        let block = state.heap.block(dict)?;
        Some((heap::shape_word(block)?, super::layout(state, block)?.width()))
    })
    .unwrap();
    let grown = with(|state| super::grown(state, dict, shape, width)).unwrap();
    assert_eq!(read(grown), dict_of(pairs));
    audited(&[grown]);
    let_go(grown);
    assert_eq!(live(), before);
    finish();
}

#[test]
fn a_value_in_place_taken_out_leaves_as_its_words_with_what_they_hold() {
    started();
    let before = live();
    let dict = made(Word::Int, 0, &points());
    let key = (-3_i64).cast_unsigned();
    assert!(matches!(
        with(|state| Some(super::take_key::<true>(state, dict, &[key]))),
        Some(super::Taken::Removed(0))
    ));
    let words = with(|state| super::buffered(state, 0, 5)).unwrap();
    assert_eq!(words.len(), 5);
    let taken = with(|state| Some(heap::read_in_place(state, &point(), &words))).unwrap();
    assert_eq!(taken, a_point(2, LONG, &[]));
    assert_eq!(
        read(dict),
        dict_of(vec![
            (Value::Int(7), a_point(1, "short", &[1, 2])),
            (Value::Int(40), a_point(3, LONG, &[9]))
        ])
    );
    // The dict no longer holds the name and the list taken out: whoever took them does.
    let mut held = Vec::new();
    heap::held_addresses(&point(), &words, &mut held);
    assert_eq!(held.len(), 2);
    let mut all = vec![dict];
    all.extend(&held);
    audited(&all);
    // A key that isn't there takes nothing.
    assert!(matches!(
        with(|state| Some(super::take_key::<true>(state, dict, &[99]))),
        Some(super::Taken::Missing)
    ));
    for address in held {
        let_go(address);
    }
    let_go(dict);
    assert_eq!(live(), before);
    finish();
}

/// A `Visit` of two numbers, as a path search keeps for each place.
fn a_visit(cost: i64, from: i64) -> Value {
    let fields = vec![(Rc::from("cost"), Value::Int(cost)), (Rc::from("from"), Value::Int(from))];
    Value::Instance(Rc::new(Instance {
        type_name: Rc::from("Visit"),
        case: None,
        fields,
        is_error: false,
        cause: None,
        notes: None,
    }))
}

/// A dict of numbers to structs of numbers holds no blocks, so freeing it finds none, and it's
/// freed whole.
#[test]
fn a_dict_of_numbers_to_numbers_in_place_holds_no_blocks_to_free() {
    started();
    let before = live();
    let visits = dict_of((0..100).map(|at| (Value::Int(at), a_visit(at * 3, at - 1))).collect());
    let dict = made(Word::Int, 4, &visits);
    let children = with(|state| {
        let mut found = Vec::new();
        super::children(state, state.heap.block(dict)?, &mut found);
        Some(found)
    })
    .unwrap();
    assert_eq!(children, Vec::<u64>::new());
    assert_eq!(read(dict), visits);
    audited(&[dict]);
    let_go(dict);
    assert_eq!(live(), before);
    finish();
}

/// The entry a one-word key is found at starts with the key's hash, then has the key.
#[test]
fn a_key_found_by_what_it_holds_is_at_its_own_entry() {
    started();
    let dict =
        made(Word::Int, 4, &dict_of((0..100).map(|at| (Value::Int(at * 7), a_visit(at, at - 1))).collect()));
    for key in [0, 7, 350, 693] {
        let entry = usize::try_from((super::find_by_value(signed(dict), key) - signed(dict)) / 8).unwrap();
        let hash =
            with(|state| Some(super::hash_key(state, Word::Int, &[unsigned(key)], super::Hashing::Fast)));
        let found = (word(signed(dict), entry), word(signed(dict), entry + 1));
        assert_eq!(found, (signed(hash.unwrap()), key));
    }
    assert_eq!(super::find_by_value(signed(dict), 1), 0);
    let_go(dict);
    finish();
}

#[test]
fn the_places_a_dict_holds_blocks_at_are_the_blocks_it_frees() {
    started();
    let dict = made(
        Word::Text,
        2,
        &dict_of(vec![
            (Value::str(LONG), a_point(1, LONG, &[4])),
            (Value::str("none"), Value::None),
            (Value::str("short"), a_point(2, "n", &[])),
        ]),
    );
    let (mut at_places, mut freed) = with(|state| {
        let block = state.heap.block(dict)?;
        let mut places = Vec::new();
        super::child_places(state, block, &mut places);
        let at_places: Vec<u64> = places.iter().filter_map(|place| block.get(*place).copied()).collect();
        let mut freed = Vec::new();
        super::children(state, block, &mut freed);
        Some((at_places, freed))
    })
    .unwrap();
    at_places.sort_unstable();
    freed.retain(|address| *address != 0);
    freed.sort_unstable();
    // The long key, a long name and two lists.
    assert_eq!(freed.len(), 4);
    assert_eq!(at_places, freed);
    assert_eq!(
        shown(dict),
        format!(
            "{{\"{LONG}\": Point(x=1, name=\"{LONG}\", near=[4]), \"none\": None, \"short\": Point(x=2, name=\"n\", near=[])}}"
        )
    );
    audited(&[dict]);
    let_go(dict);
    finish();
}

/// A freed dict of one-word values lets go of each key and value it holds in a block, as its
/// entries are read, and of nothing an entry taken out held: for keys as one word and as a
/// string's header, and with an entry popped before the free, which leaves its place marked
/// removed. Nothing's left behind.
#[test]
fn a_freed_dict_lets_go_of_every_block_its_entries_hold_and_no_other() {
    started();
    let before = live();
    let text = |what: &str, at: usize| Value::str(&format!("{what} {at}: {LONG}"));
    for key in [Word::Str, Word::Text] {
        let shape = shape(0, key, Word::Str).unwrap();
        let pairs = (0..6).map(|at| (text("key", at), text("value", at))).collect();
        let dict =
            with(|state| super::write(state, shape, &dict_of(pairs)).and_then(|at| u64::try_from(at).ok()))
                .unwrap();
        // The dict, and a block each for six keys and six values.
        assert_eq!(live(), before + 13, "{key:?}");
        audited(&[dict]);
        let_go(dict);
        assert_eq!(live(), before, "{key:?}");
    }
    // One entry popped first: its key goes with the pop, and its value to whoever popped it.
    let shape = shape(0, Word::Str, Word::Str).unwrap();
    let mut dict = super::new(i64::try_from(shape).unwrap(), 4);
    let string = |what: &str, at: usize| {
        with(|state| Some(heap::text_address(state, &format!("{what} {at}: {LONG}")))).unwrap()
    };
    for at in 0..6 {
        dict = super::set(dict, string("key", at), string("value", at));
    }
    dict = super::pop(dict, string("key", 2), 0, 0);
    let value = u64::try_from(super::popped()).unwrap();
    assert_ne!(value, 0);
    let_go(value);
    assert_eq!(live(), before + 11);
    assert!(shown(u64::try_from(dict).unwrap()).contains("\"key 3: "));
    audited(&[u64::try_from(dict).unwrap()]);
    let_go(u64::try_from(dict).unwrap());
    assert_eq!(live(), before);
    finish();
}

/// A freed dict whose values are held in place lets go of what each entry holds as it reads it, by
/// the plan of its values' kind: a key held in a block, a value's strings and lists, and those of
/// an optional value's `Some`. Nothing's left behind, and a block that's still held elsewhere
/// loses only the dict's owner.
#[test]
fn a_freed_dict_of_values_in_place_lets_go_of_what_each_entry_holds() {
    started();
    let before = live();
    let key = |at: i64| Value::str(&format!("{LONG}, key {at}"));
    let pair = |at: i64, text: &str| Value::Tuple(Rc::new(vec![Value::Int(at), Value::str(text)]));
    let kinds = [
        (Word::Int, 0, vec![(Value::Int(1), a_point(1, LONG, &[2])), (Value::Int(2), a_point(2, "n", &[]))]),
        (Word::Text, 0, vec![(key(1), a_point(1, LONG, &[2, 3])), (Value::str("k"), a_point(2, "n", &[4]))]),
        (Word::Text, 1, vec![(key(1), pair(1, LONG)), (Value::str("k"), pair(2, "n"))]),
        (Word::Text, 2, vec![(key(1), a_point(1, LONG, &[5])), (Value::str("none"), Value::None)]),
        (Word::Text, TEXT, vec![(key(1), Value::str(LONG)), (key(2), Value::str("short"))]),
    ];
    for (key_word, kind, pairs) in kinds {
        let dict = made(key_word, kind, &dict_of(pairs));
        audited(&[dict]);
        let_go(dict);
        assert_eq!(live(), before, "keys {key_word:?}, values of kind {kind}");
    }
    // One block an entry holds is held elsewhere too: the free takes only the dict's owner.
    let dict = made(Word::Int, 0, &dict_of(vec![(Value::Int(1), a_point(1, LONG, &[7, 8]))]));
    let held = with(|state| {
        let mut found = Vec::new();
        super::children(state, state.heap.block(dict)?, &mut found);
        found.into_iter().find(|address| *address != 0)
    })
    .unwrap();
    with(|state| heap::retain(state, held));
    let_go(dict);
    assert_eq!(live(), before + 1);
    assert_eq!(with(|state| state.heap.block(held)?.first().copied()), Some(1));
    let_go(held);
    assert_eq!(live(), before);
    finish();
}

#[test]
fn a_tuple_in_place_is_a_tuple() {
    started();
    let before = live();
    let pairs = dict_of(vec![
        (Value::Int(1), Value::Tuple(Rc::new(vec![Value::Int(10), Value::str(LONG)]))),
        (Value::Int(2), Value::Tuple(Rc::new(vec![Value::Int(20), Value::str("b")]))),
    ]);
    let dict = made(Word::Int, 1, &pairs);
    assert_eq!(read(dict), pairs);
    assert_eq!(shown(dict), format!("{{1: (10, \"{LONG}\"), 2: (20, \"b\")}}"));
    audited(&[dict]);
    let_go(dict);
    assert_eq!(live(), before);
    finish();
}

/// What stopping the program said, for a call that's a bug in Fennec: in a test the runtime
/// panics with it, where a program would say it and stop. The call is of what an export does,
/// not of the export itself, which native code calls and so can't be left by a panic.
fn stops<T>(call: impl FnOnce() -> T) -> String {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)) {
        Ok(_) => "it went on".to_owned(),
        Err(why) => why.downcast_ref::<String>().cloned().unwrap_or_default(),
    }
}

/// A dict made of a shape the runtime has no layout for stops the program, as a bug in Fennec:
/// one for values held in place of a kind the run doesn't have, and one of a kind of no words,
/// which the runtime refuses on purpose. Each was made of one-word entries, and lost every put
/// of a wider value with nothing said: #1785's review found the second, made for a struct with
/// no fields (#1878).
#[test]
fn a_dict_made_of_a_shape_that_is_no_dict_s_stops_the_program() {
    let empty = named("Empty", vec![]);
    let mut kinds = elements();
    kinds.push(Rc::new(empty));
    let of_no_words = u32::try_from(kinds.len() - 1).unwrap();
    let tables =
        Tables { shapes: vec![Rc::new(Element::Str)], elements: kinds, str_shape: 0, ..Tables::default() };
    start(tables, crate::Inputs::default());
    let before = live();
    let said = "a dict was made of a shape that's no dict's: no kind of key and value has it";
    for value in [Word::InPlace(of_no_words + 7), Word::InPlace(of_no_words)] {
        let unknown = shape(0, Word::Int, value).unwrap();
        assert_eq!(stops(|| with(|state| super::new_in(state, signed(unknown), 4))), said, "{value:?}");
    }
    // A shape that is a dict's is made as ever.
    let points = shape(0, Word::Int, Word::InPlace(0)).unwrap();
    let dict = unsigned(with(|state| super::new_in(state, signed(points), 4)));
    assert_eq!(read(dict), dict_of(Vec::new()));
    let_go(dict);
    assert_eq!(live(), before);
    finish();
}

#[test]
fn a_call_for_one_word_values_on_a_dict_of_values_in_place_stops_the_program() {
    started();
    let before = live();
    let dict = made(Word::Int, 0, &points());
    let by_text = made(Word::Text, 0, &dict_of(vec![(Value::str("k"), a_point(1, "n", &[]))]));
    let was = (read(dict), read(by_text));
    let header = super::super::text::inline(b"k");
    let text = with(|state| heap::text_from_bytes(state, LONG.as_bytes(), LONG.len()));
    // Every way to set one word: by a key, as `fennec_dict_set` does and `fennec_dict_set_found`
    // falls back to, and by a string's header. Each used to change nothing and say nothing.
    let set = "a dict that holds its values in place was set a value of one word";
    assert_eq!(stops(|| with(|state| super::set_in(state, signed(dict), 7, 5))), set);
    assert_eq!(with(|state| super::set_at_entry(state, signed(dict), 1, &[7], 5)), None);
    assert_eq!(stops(|| with(|state| super::set_by_header(state, signed(by_text), header, 5))), set);
    // And to take one out as a word, which used to leave it in the buffer, where a caller of
    // these doesn't look.
    let taken = "a value was taken as one word out of a dict that holds its values in place";
    assert_eq!(
        stops(|| super::pop_words::<false>(signed(dict), &[7], super::Key::HandedOver, (0, 0))),
        taken
    );
    assert_eq!(stops(|| super::pop_by_header::<false>(signed(by_text), header, (0, 0))), taken);
    // Each stopped before it changed anything.
    assert_eq!((read(dict), read(by_text)), was);
    audited(&[dict, by_text, unsigned(text)]);
    for held in [dict, by_text, unsigned(text)] {
        let_go(held);
    }
    assert_eq!(live(), before);
    finish();
}

/// The short way in for a short string takes every key there's room for, and leaves a key with no
/// room, one held in a block and a dict something else holds too to the long way, changing nothing.
#[test]
fn a_short_string_is_set_the_short_way_while_the_dict_has_room() {
    started();
    let before = live();
    let text = shape(0, Word::Text, Word::Int).unwrap();
    let written = |pairs| unsigned(with(|state| super::write(state, text, &dict_of(pairs))).unwrap());
    let set = |dict, name: &str, value| {
        let key = super::super::text::inline(name.as_bytes());
        with(|state| super::set_inline(state, signed(dict), key, value))
    };
    let different = ["a", "b", "ab", "", "twenty-two bytes long.", "f"].map(str::to_owned).to_vec();
    // Six that all belong in the last slot walk past each other, and on round from the first.
    let in_the_last_slot = |name: &String| {
        let key = super::super::text::inline(name.as_bytes());
        with(|state| Some(super::hash_header(state, &key, super::Hashing::Fast) % 16 == 15)).unwrap()
    };
    let crowded: Vec<String> = (0..).map(|n: u32| n.to_string()).filter(in_the_last_slot).take(6).collect();
    for names in [different, crowded] {
        assert_eq!(names.len(), super::capacity(super::MIN_SLOTS));
        let dict = written(Vec::new());
        // Each but the last is set twice.
        for (name, value) in names[..5].iter().zip(1..).chain(names.iter().zip(11..)) {
            assert_eq!(set(dict, name, value), Some(signed(dict)), "{name:?}");
        }
        let full = names.iter().zip(11..).map(|(name, value)| (Value::str(name), Value::Int(value)));
        let full = dict_of(full.collect());
        assert_eq!(read(dict), full);
        assert_eq!(set(dict, "one more", 9), None);
        assert_eq!(read(dict), full);
        assert_eq!(with(|state| state.heap.block(dict)?.get(2).copied()).unwrap(), 6);
        for (name, value) in names.iter().zip(11..) {
            let [a, b, c] = super::super::text::inline(name.as_bytes());
            assert_eq!(unsigned(super::pop_header(signed(dict), a, b, c, 0, 0)), dict);
            assert_eq!(super::popped(), value, "{name:?}");
        }
        let_go(dict);
    }

    let dict = written(vec![(Value::str("k"), Value::Int(2))]);
    let long = key_header(LONG);
    assert_eq!(with(|state| super::set_inline(state, signed(dict), long, 3)), None);
    let_go(super::super::text::block_of(&long).unwrap());
    with(|state| heap::retain(state, dict));
    assert_eq!(set(dict, "k", 3), None);
    assert_eq!(read(dict), dict_of(vec![(Value::str("k"), Value::Int(2))]));
    let_go(dict);
    let_go(dict);
    assert_eq!(live(), before);
    finish();
}

#[test]
fn a_call_for_values_in_place_on_a_dict_of_one_word_values_stops_the_program() {
    started();
    let before = live();
    let pairs = dict_of(vec![(Value::Int(1), Value::Int(2))]);
    let plain = shape(0, Word::Int, Word::Int).unwrap();
    let dict = unsigned(with(|state| super::write(state, plain, &pairs)).unwrap());
    let by_text = unsigned(
        with(|state| {
            let shape = shape(0, Word::Text, Word::Int).unwrap();
            super::write(state, shape, &dict_of(vec![(Value::str("k"), Value::Int(2))]))
        })
        .unwrap(),
    );
    let header = super::super::text::inline(b"k");
    let set = "a dict of one-word values was set a value held in place";
    assert_eq!(stops(|| with(|state| super::set_buffered(state, signed(dict), &[1], 0))), set);
    assert_eq!(stops(|| with(|state| super::set_buffered(state, signed(by_text), &header, 0))), set);
    // Taken out this way, the value would be left where `popped` gives it, and the caller would
    // read whatever went through the buffer last as the value it took.
    let taken = "a value was taken as one held in place out of a dict of one-word values";
    assert_eq!(stops(|| super::pop_words::<true>(signed(dict), &[1], super::Key::HandedOver, (0, 0))), taken);
    assert_eq!(stops(|| super::pop_by_header::<true>(signed(by_text), header, (0, 0))), taken);
    assert_eq!(read(dict), pairs);
    assert_eq!(read(by_text), dict_of(vec![(Value::str("k"), Value::Int(2))]));
    // The calls for a word still do what they did.
    assert_eq!(unsigned(super::pop(signed(dict), 1, 0, 0)), dict);
    assert_eq!(super::popped(), 2);
    let_go(dict);
    let_go(by_text);
    assert_eq!(live(), before);
    finish();
}

#[test]
fn the_buffer_is_made_for_each_run_as_long_as_that_runs_widest_kind() {
    // A first run whose widest kind of item is a tuple of four words.
    let pair = int_and_text();
    let tables = Tables {
        shapes: vec![Rc::new(Element::Str)],
        elements: vec![Rc::new(pair)],
        str_shape: 0,
        ..Tables::default()
    };
    start(tables, crate::Inputs::default());
    // Room for two of them: a key held in place, and its value.
    assert_eq!(with(|state| super::buffered(state, 4, 4).map(|words| words.len())), Some(4));
    assert_eq!(with(|state| super::buffered(state, 4, 5)), None);
    // It stays where it is for the whole run.
    let first = super::value_buffer();
    assert_ne!(first, 0);
    assert_eq!(super::value_buffer(), first);
    finish();
    // A second run on the same thread, whose widest is six words: it has a buffer of its own,
    // where the first run's, for four words, used to be handed out again for native code to
    // write six words into.
    started();
    assert_eq!(with(|state| super::buffered(state, 6, 6).map(|words| words.len())), Some(6));
    assert_eq!(with(|state| super::buffered(state, 6, 7)), None);
    finish();
}

#[test]
fn a_value_of_the_wrong_kind_makes_no_dict_and_leaves_nothing() {
    started();
    let before = live();
    let shape = shape(0, Word::Int, Word::InPlace(0)).unwrap();
    let wrong = dict_of(vec![(Value::Int(1), a_point(1, LONG, &[1])), (Value::Int(2), Value::Int(5))]);
    assert_eq!(with(|state| super::write(state, shape, &wrong)), None);
    assert_eq!(live(), before);
    // One that goes wrong partway, after a block was made for its name.
    let Value::Instance(whole) = a_point(3, LONG, &[]) else { panic!() };
    let mut fields = whole.fields.clone();
    fields[2].1 = Value::Int(5);
    let partly = Value::Instance(Rc::new(Instance { fields, ..(*whole).clone() }));
    let wrong = dict_of(vec![(Value::Int(1), a_point(1, LONG, &[1])), (Value::Int(2), partly)]);
    assert_eq!(with(|state| super::write(state, shape, &wrong)), None);
    assert_eq!(live(), before);
    finish();
}

/// Puts a `Point` in this thread's buffer as native code would: its words, with the owners they
/// hold.
fn buffer(value: &Value) {
    with(|state| {
        let mut words = Vec::new();
        heap::write(state, &point(), value, &mut words)?;
        super::value_buffer_of(state, |buffer| {
            for (kept, word) in buffer.iter().zip(&words) {
                kept.set(*word);
            }
        });
        Some(())
    })
    .unwrap();
}

fn signed(at: u64) -> i64 {
    i64::try_from(at).unwrap()
}

fn unsigned(at: i64) -> u64 {
    u64::try_from(at).unwrap()
}

#[test]
fn a_value_set_from_the_buffer_is_placed_replaced_and_grown_for() {
    started();
    let before = live();
    // The buffer has room for two of the widest kind of item, an optional `Point`, and stays put.
    let at = super::value_buffer();
    assert_ne!(at, 0);
    assert_eq!(super::value_buffer(), at);
    assert_eq!(with(|state| super::buffered(state, 6, 6).map(|words| words.len())), Some(6));
    assert_eq!(with(|state| super::buffered(state, 6, 7)), None);
    let mut dict = made(Word::Int, 0, &dict_of(Vec::new()));
    let mut wanted = Vec::new();
    for key in 0..30_i64 {
        let value = a_point(key, if key % 3 == 0 { LONG } else { "short" }, &[key, key]);
        buffer(&value);
        dict = unsigned(super::set_in_place(signed(dict), key));
        wanted.push((Value::Int(key), value));
    }
    assert_eq!(read(dict), dict_of(wanted.clone()));
    audited(&[dict]);
    // One that's there is replaced, and what it held let go of.
    let replaced = a_point(-1, "another name long enough for a block", &[]);
    buffer(&replaced);
    assert_eq!(unsigned(super::set_in_place(signed(dict), 3)), dict);
    wanted[3].1 = replaced;
    assert_eq!(read(dict), dict_of(wanted.clone()));
    audited(&[dict]);
    // A dict something else holds too is copied, and the other is as it was.
    with(|state| heap::retain(state, dict));
    let added = a_point(100, LONG, &[1]);
    buffer(&added);
    let copy = unsigned(super::set_in_place(signed(dict), 100));
    assert_ne!(copy, dict);
    assert_eq!(read(dict), dict_of(wanted.clone()));
    wanted.push((Value::Int(100), added));
    assert_eq!(read(copy), dict_of(wanted));
    audited(&[dict, copy]);
    let_go(dict);
    let_go(copy);
    assert_eq!(live(), before);
    finish();
}

#[test]
fn a_value_set_by_a_strings_header_takes_the_key_as_the_dict_holds_it() {
    started();
    let before = live();
    let dict = made(Word::Text, 0, &dict_of(Vec::new()));
    let short = super::super::text::inline(b"short key");
    let long = with(|state| Some(super::super::text::header(state, LONG))).unwrap();
    buffer(&a_point(1, LONG, &[1]));
    let dict = unsigned(super::set_in_place_header(signed(dict), short[0], short[1], short[2]));
    buffer(&a_point(2, "n", &[]));
    let dict = unsigned(super::set_in_place_header(signed(dict), long[0], long[1], long[2]));
    assert_eq!(
        read(dict),
        dict_of(vec![
            (Value::str("short key"), a_point(1, LONG, &[1])),
            (Value::str(LONG), a_point(2, "n", &[]))
        ])
    );
    audited(&[dict]);
    let_go(dict);
    // Of a dict that holds its keys as blocks, the header's own block is the key, or a new one.
    let mut dict = signed(made(Word::Str, 0, &dict_of(Vec::new())));
    let long = with(|state| Some(super::super::text::header(state, LONG))).unwrap();
    for header in [long, short] {
        buffer(&a_point(3, "n", &[]));
        dict = super::set_in_place_header(dict, header[0], header[1], header[2]);
    }
    let dict = unsigned(dict);
    let point = a_point(3, "n", &[]);
    assert_eq!(
        read(dict),
        dict_of(vec![(Value::str(LONG), point.clone()), (Value::str("short key"), point)])
    );
    audited(&[dict]);
    let_go(dict);
    assert_eq!(live(), before);
    finish();
}

#[test]
fn a_value_popped_is_in_the_buffer_and_a_missing_key_fails_and_changes_nothing() {
    started();
    let before = live();
    let dict = made(Word::Int, 0, &points());
    assert_eq!(unsigned(super::pop_in_place(signed(dict), 40, 0, 0)), dict);
    let words = with(|state| super::buffered(state, 0, 5)).unwrap();
    assert_eq!(
        with(|state| Some(heap::read_in_place(state, &point(), &words))),
        Some(a_point(3, LONG, &[9]))
    );
    // One that isn't there fails, gives the dict back and leaves the buffer as it was.
    assert_eq!(unsigned(super::pop_in_place(signed(dict), 41, 0, 0)), dict);
    assert!(super::super::failed());
    assert_eq!(with(|state| super::buffered(state, 0, 5)), Some(words.clone()));
    let mut held = Vec::new();
    heap::held_addresses(&point(), &words, &mut held);
    for address in held {
        let_go(address);
    }
    let_go(dict);
    assert_eq!(live(), before);
    let (_, failure, _) = finish();
    assert!(failure.is_some_and(|failure| failure.message.contains("the dict has no key 41")));
}

#[test]
fn a_result_in_place_is_read_by_its_cases_names_whatever_their_order() {
    started();
    let before = live();
    let pairs = dict_of(vec![
        (Value::Int(1), Value::Ok(Rc::new(a_point(1, LONG, &[3])))),
        (Value::Int(2), Value::Err(Rc::new(Value::str(LONG)))),
        (Value::Int(3), Value::Err(Rc::new(Value::str("short")))),
    ]);
    let dict = made(Word::Int, 3, &pairs);
    assert_eq!(read(dict), pairs);
    // `Err` is case 0 here, as this element writes it first: the first word of each value says so.
    let cases: Vec<u64> = with(|state| {
        let block = state.heap.block(dict)?;
        let layout = super::layout(state, block)?;
        let held = super::entries(block, layout.width());
        Some(
            held.chunks_exact(layout.width())
                .filter_map(|entry| entry.get(layout.value_at()).copied())
                .collect(),
        )
    })
    .unwrap();
    assert_eq!(cases, [1, 0, 0]);
    // The dict, a `Point`'s name and list, and an error's text: the short one is in its header.
    assert_eq!(live(), before + 4);
    audited(&[dict]);
    // Equal to another made the same way, and not to one whose error differs.
    let same = made(Word::Int, 3, &pairs);
    assert!(with(|state| heap::same(state, dict, same)));
    let Value::Dict(held) = &pairs else { panic!() };
    let mut differing: Vec<(Value, Value)> = held.iter().cloned().collect();
    differing[2].1 = Value::Ok(Rc::new(a_point(1, LONG, &[3])));
    let other = made(Word::Int, 3, &dict_of(differing));
    assert!(!with(|state| heap::same(state, dict, other)));
    for dict in [dict, same, other] {
        let_go(dict);
    }
    assert_eq!(live(), before);
    finish();
}

/// The shape number of a struct whose one field is a dict, to hold one under a lock.
const HOLDER: i64 = 0;
/// Where a `Holder`'s dict is among its words.
const DICT_AT: usize = heap::HEADER_WORDS;

/// Starts a run as `started` does, with a `Holder` to put under a lock: struct shapes come before
/// the string's.
fn started_with_a_holder() {
    started_with_a_holder_of(shape(1, Word::Int, Word::InPlace(0)).unwrap());
}

/// Starts a run with a `Holder` of a dict of this shape.
fn started_with_a_holder_of(dicts: u64) {
    let holder = named("Holder", vec![("by_key", Element::Boxed(usize::try_from(dicts).unwrap()))]);
    let tables = Tables {
        shapes: vec![Rc::new(holder), Rc::new(Element::Str)],
        elements: elements(),
        dicts: keyed_in_place(),
        str_shape: 1,
        ..Tables::default()
    };
    start(tables, crate::Inputs::default());
}

fn word(block: i64, at: usize) -> i64 {
    let found = with(|state| state.heap.block(unsigned(block)).and_then(|words| words.get(at).copied()));
    i64::try_from(found.unwrap_or(0)).unwrap()
}

fn set_word(block: i64, at: usize, value: i64) {
    with(|state| {
        if let Some(place) = state.heap.block_mut(unsigned(block)).and_then(|words| words.get_mut(at)) {
            *place = unsigned(value);
        }
    });
}

/// How many blocks the current table has: the lock's, while it's held.
fn blocks() -> usize {
    with(|state| state.heap.blocks.len())
}

/// A `shared` value holding `points()` in a `Holder`, locked to write with its log begun, and the
/// dict marked as native code marks a value it's about to change where it is. Gives back the cell
/// and the dict.
fn locked() -> (i64, i64) {
    locked_with(signed(made(Word::Int, 0, &points())))
}

/// `locked` with this dict in the `Holder`.
fn locked_with(made: i64) -> (i64, i64) {
    use super::super::guarded::{rollback, shared_enter, shared_new};
    let cell = heap::alloc(HOLDER);
    set_word(cell, DICT_AT, made);
    shared_new(cell);
    shared_enter(cell, 1);
    rollback::begin(cell);
    // What a `shared` value holds is its own copy, in its lock's table.
    let dict = word(cell, DICT_AT);
    rollback::save_ref(cell, i64::try_from(DICT_AT).unwrap(), dict);
    let marked = i64::try_from(super::super::lists::MARKED).unwrap();
    assert_eq!(word(dict, 0), marked + 1, "the log marks the dict rather than hold it");
    (cell, dict)
}

/// Ends the lock's body as native code does: by a crash, which puts every saved word back, the
/// log's and then the cell's, or by keeping what changed. Then the lock is left.
fn ended(cell: i64, crashed: bool) {
    use super::super::guarded::{rollback, shared_leave};
    if crashed {
        rollback::undo();
        let at = i64::try_from(DICT_AT).unwrap();
        let back = rollback::undo_word(at, word(cell, DICT_AT), 1);
        set_word(cell, DICT_AT, back);
    } else {
        rollback::kept();
    }
    shared_leave(cell, 1);
}

/// What the dict a `Holder` holds reads as, and its count, with every block behind the lock
/// checked by the audit: the lock is taken to write, which makes its table the one that's read.
fn held_by(cell: i64) -> (Value, i64) {
    use super::super::guarded::{shared_enter, shared_leave};
    shared_enter(cell, 1);
    let dict = word(cell, DICT_AT);
    let read = (read(unsigned(dict)), word(dict, 0));
    // The cell's own count is its lock's to keep, another way. All it holds is counted as ever.
    let found = with(|state| heap::audit::audit(state, &[unsigned(cell)]));
    let wrong: Vec<_> = found.wrong.into_iter().filter(|finding| finding.address != unsigned(cell)).collect();
    assert_eq!(wrong, Vec::new());
    shared_leave(cell, 1);
    read
}

#[test]
fn values_set_in_place_under_a_locks_log_go_back_on_a_crash_and_stay_at_an_end() {
    started_with_a_holder();
    for crashed in [false, true] {
        let (cell, dict) = locked();
        let before = blocks();
        // One whose short name becomes a block, one whose block becomes a short name, and a new
        // key: each word noted in the log, where the dict lies.
        let puts =
            [(7, a_point(10, LONG, &[5])), (-3, a_point(20, "short", &[])), (99, a_point(30, LONG, &[1, 2]))];
        for (key, value) in &puts {
            buffer(value);
            assert_eq!(super::set_in_place(dict, *key), dict, "set where it lies, crashed: {crashed}");
        }
        let changed = dict_of(vec![
            (Value::Int(7), a_point(10, LONG, &[5])),
            (Value::Int(-3), a_point(20, "short", &[])),
            (Value::Int(40), a_point(3, LONG, &[9])),
            (Value::Int(99), a_point(30, LONG, &[1, 2])),
        ]);
        assert_eq!(read(unsigned(dict)), changed);
        // A name more for key 7, one fewer for -3, and a name and a list for 99: but the log holds
        // what was taken out until the body ends.
        assert!(blocks() > before);
        ended(cell, crashed);
        let (now, count) = held_by(cell);
        assert_eq!(now, if crashed { points() } else { changed }, "crashed: {crashed}");
        assert_eq!(count, 1, "crashed: {crashed}");
    }
    finish();
}

#[test]
fn a_value_taken_out_under_a_locks_log_goes_back_on_a_crash_and_stays_out_at_an_end() {
    started_with_a_holder();
    for crashed in [false, true] {
        let (cell, dict) = locked();
        assert_eq!(super::pop_in_place(dict, 40, 0, 0), dict, "taken out where it lies, crashed: {crashed}");
        let words = with(|state| super::buffered(state, 0, 5)).unwrap();
        assert_eq!(
            with(|state| Some(heap::read_in_place(state, &point(), &words))),
            Some(a_point(3, LONG, &[9]))
        );
        assert_eq!(
            read(unsigned(dict)),
            dict_of(vec![
                (Value::Int(7), a_point(1, "short", &[1, 2])),
                (Value::Int(-3), a_point(2, LONG, &[]))
            ])
        );
        // Whoever took the value out lets go of what it holds, as native code does when its local
        // goes: the log has owners of its own, to put the value back with.
        let mut held = Vec::new();
        heap::held_addresses(&point(), &words, &mut held);
        assert_eq!(held.len(), 2);
        for address in held {
            let_go(address);
        }
        if crashed {
            // A key that isn't there fails, which is what leaves a lock's body by a crash: it gives
            // the dict back, and takes nothing out of it or of the buffer.
            assert_eq!(super::pop_in_place(dict, 41, 0, 0), dict);
            assert!(super::super::failed());
            assert_eq!(with(|state| super::buffered(state, 0, 5)), Some(words.clone()));
        }
        ended(cell, crashed);
        let (now, count) = held_by(cell);
        let without = dict_of(vec![
            (Value::Int(7), a_point(1, "short", &[1, 2])),
            (Value::Int(-3), a_point(2, LONG, &[])),
        ]);
        assert_eq!(now, if crashed { points() } else { without }, "crashed: {crashed}");
        assert_eq!(count, 1, "crashed: {crashed}");
    }
    finish();
}

/// A string as its header, the kind a `dict[str, str]`'s values would be held in place as.
const TEXT: u32 = 5;

/// Puts a string's header in this thread's buffer as native code would, holding its block's owner
/// when it has one.
fn buffer_text(text: &str) {
    with(|state| {
        let header = super::super::text::header(state, text);
        super::value_buffer_of(state, |buffer| {
            for (kept, word) in buffer.iter().zip(&header) {
                kept.set(*word);
            }
        });
        Some(())
    })
    .unwrap();
}

/// A string's header as native code would hand one over as a key, its block's owner its own.
fn key_header(text: &str) -> [u64; 3] {
    with(|state| Some(super::super::text::header(state, text))).unwrap()
}

/// What a `dict[str, str]` would hold if its values were headers in place, as its keys are: set
/// from the buffer, short and long, read back, one replaced, compared, shown, popped into the
/// buffer, and freed, the audit finding every owner right at each step. Nothing native code
/// makes holds one yet: this is the runtime's half, ready for the compiler's.
#[test]
fn a_dict_of_strings_holds_its_values_as_headers_in_place() {
    started();
    let before = live();
    let mut dict = made(Word::Text, TEXT, &dict_of(Vec::new()));
    let mut wanted = Vec::new();
    for at in 0..20 {
        let key = if at % 4 == 0 { format!("{LONG}, key {at}") } else { format!("key {at}") };
        let value = if at % 3 == 0 { format!("{LONG}, value {at}") } else { format!("v{at}") };
        buffer_text(&value);
        let [a, b, c] = key_header(&key);
        dict = unsigned(super::set_in_place_header(signed(dict), a, b, c));
        wanted.push((Value::str(&key), Value::str(&value)));
    }
    assert_eq!(read(dict), dict_of(wanted.clone()));
    audited(&[dict]);
    // One that's there is replaced, and the block its old value held let go of.
    buffer_text("a replacement value long enough for a block of its own");
    let [a, b, c] = key_header("key 1");
    assert_eq!(unsigned(super::set_in_place_header(signed(dict), a, b, c)), dict);
    wanted[1].1 = Value::str("a replacement value long enough for a block of its own");
    assert_eq!(read(dict), dict_of(wanted.clone()));
    audited(&[dict]);
    // Equal to one made from the same pairs, and not to one with a value changed.
    let same = made(Word::Text, TEXT, &dict_of(wanted.clone()));
    let mut changed_pairs = wanted.clone();
    changed_pairs[2].1 = Value::str("v2, but changed");
    let changed = made(Word::Text, TEXT, &dict_of(changed_pairs));
    assert_eq!(heap::equal(signed(dict), signed(same)), 1);
    assert_eq!(heap::equal(signed(dict), signed(changed)), 0);
    // Shown as any dict of strings is.
    assert_eq!(shown(dict), shown(same));
    assert!(shown(dict).starts_with("{\"a name long enough"), "{}", shown(dict));
    assert!(shown(dict).contains("\"key 2\": \"v2\""), "{}", shown(dict));
    // Popped, the value's header is in the buffer, its block's owner the caller's.
    let [a, b, c] = key_header("key 3");
    assert_eq!(unsigned(super::pop_in_place_header(signed(dict), a, b, c, 0, 0)), dict);
    let words = with(|state| super::buffered(state, 0, 3)).unwrap();
    let header: [u64; 3] = words.as_slice().try_into().unwrap();
    assert_eq!(
        with(|state| Some(super::super::text::text_of(state, &header))).unwrap(),
        format!("{LONG}, value 3")
    );
    let_go_of_buffered(&Element::Text, 3);
    audited(&[dict, same, changed]);
    for at in [dict, same, changed] {
        let_go(at);
    }
    // The keys handed over as headers for the replace and the pop stay the caller's.
    assert_eq!(live(), before);
    finish();
}

/// Lets go of what a value popped into the buffer holds, as native code would once it's done.
fn let_go_of_buffered(element: &Element, count: usize) {
    let words = with(|state| super::buffered(state, 0, count)).unwrap();
    let mut held = Vec::new();
    heap::held_addresses(element, &words, &mut held);
    for address in held {
        let_go(address);
    }
}

#[test]
fn a_shared_dict_popped_from_is_copied_with_what_each_value_holds_counted() {
    started();
    let before = live();
    let dict = made(Word::Int, 0, &points());
    with(|state| heap::retain(state, dict));
    let copy = unsigned(super::pop_in_place(signed(dict), 40, 0, 0));
    assert_ne!(copy, dict);
    assert_eq!(read(dict), points(), "the other holder's is as it was");
    let_go_of_buffered(&point(), 5);
    audited(&[dict, copy]);
    let_go(dict);
    let_go(copy);
    assert_eq!(live(), before);
    finish();
}

#[test]
fn a_dict_of_values_in_place_is_copied_for_a_task_with_all_it_holds() {
    started();
    let before = live();
    let dict = made(Word::Int, 0, &points());
    let copy = with(|state| {
        let (copy, table) = super::super::guarded::copied_for_task(state, dict).ok()?;
        state.heap.adopt_made(table.into_blocks());
        Some(copy)
    })
    .unwrap();
    assert_ne!(copy, dict);
    assert_eq!(read(copy), points());
    // The dict, two long names and three lists, again.
    assert_eq!(live(), before + 12);
    audited(&[dict, copy]);
    let_go(dict);
    assert_eq!(read(copy), points(), "the copy holds its own");
    let_go(copy);
    assert_eq!(live(), before);
    finish();
}

mod under_a_lock;

/// The value a found key's value word holds, from the address `find_slice` or `find_header` gives,
/// or `None` for 0, not found.
fn found_value(dict: i64, found: i64) -> Option<u64> {
    (found != 0).then(|| {
        with(|state| {
            let block = state.heap.block(u64::try_from(dict).ok()?)?;
            let at = (usize::try_from(found).ok()? - block.as_ptr().addr()) / 8;
            block.get(at).copied()
        })
        .unwrap()
    })
}

/// Every slice of a text in ASCII, of one with characters of two to four bytes, and of one too
/// long for a key packed on the stack, is found by `find_slice`, and by `find_header` given the
/// slice's own text, at the key with that text and no other: with positions past either end, below
/// zero, or left out.
#[test]
fn every_slice_and_header_finds_the_key_with_its_text() {
    started();
    let shape = shape(0, Word::Str, Word::Int).unwrap();
    let mut dict = super::new(i64::try_from(shape).unwrap(), 4);
    let string = |text: &str| with(|state| Some(heap::text_address(state, text))).unwrap();
    let long = "a text too long for the stack, ".repeat(6);
    let texts = ["ggtacgtacgt", "aé€😀bé€😀c", long.as_str()];
    let slice =
        |text: &str, from: usize, to: usize| -> String { text.chars().skip(from).take(to - from).collect() };
    // The keys: each text's slices of a few sizes, each numbered.
    let mut keys: Vec<String> = Vec::new();
    for text in texts {
        let count = text.chars().count();
        for from in 0..=count {
            for size in [0, 1, 2, 3, 7, 20, count] {
                let key = slice(text, from, (from + size).min(count));
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
    }
    for (number, key) in keys.iter().enumerate() {
        dict = super::set(dict, string(key), i64::try_from(number).unwrap());
    }
    let wanted = |key: &str| keys.iter().position(|other| other == key).and_then(|at| u64::try_from(at).ok());
    for text in texts {
        let address = string(text);
        let count = i64::try_from(text.chars().count()).unwrap();
        // Positions as slicing takes them: below zero from the end, clamped, `i64::MIN` left out.
        let bound = |at: i64, missing: i64| {
            let at = if at == i64::MIN { missing } else { at };
            let at = if at < 0 { at + count } else { at };
            usize::try_from(at.clamp(0, count)).unwrap()
        };
        let places: Vec<i64> = (-count - 2..=count + 2).chain([i64::MIN]).collect();
        for &from in &places {
            for &to in places.iter().step_by(3) {
                let (start, end) = (bound(from, 0), bound(to, count));
                let key = slice(text, start, end.max(start));
                let found = found_value(dict, super::find_slice(dict, address, from, to));
                assert_eq!(found, wanted(&key), "{text:?}[{from}:{to}] is {key:?}");
            }
        }
    }
    finish();
}

/// Puts a `Visit` in this thread's buffer as native code puts a key held in place there.
fn buffer_key(cost: i64, from: i64) {
    with(|state| {
        super::value_buffer_of(state, |buffer| {
            for (kept, word) in buffer.iter().zip([cost, from]) {
                kept.set(word.cast_unsigned());
            }
        });
    });
}

/// Puts a `Visit` in this thread's buffer, with a `Point` after it.
fn buffer_key_and_value((cost, from): (i64, i64), value: &Value) {
    buffer(value);
    with(|state| {
        let words = super::buffered(state, 0, 5)?;
        super::value_buffer_of(state, |buffer| {
            for (kept, word) in buffer.iter().skip(2).zip(words) {
                kept.set(word);
            }
        });
        Some(())
    })
    .unwrap();
    buffer_key(cost, from);
}

/// A dict's block made from a `Value`, of the kind `keyed_in_place` has at `number`.
fn keyed(number: usize, value: &Value) -> u64 {
    let shape = super::numbered_shape(number).unwrap();
    unsigned(with(|state| super::write(state, shape, value)).unwrap())
}

#[test]
fn a_dict_keyed_in_place_has_a_shape_of_its_own_and_entries_as_wide_as_its_key_and_value() {
    started();
    let widths = with(|state| {
        (0..4)
            .map(|number| {
                let layout = super::shape_layout(state, super::numbered_shape(number).unwrap()).unwrap();
                (layout.key, layout.value, layout.value_at(), layout.width())
            })
            .collect::<Vec<_>>()
    });
    let kinds = keyed_in_place();
    let expected: Vec<_> =
        kinds.iter().zip([4, 8, 4, 4]).map(|((key, value), width)| (*key, *value, 3, width)).collect();
    assert_eq!(widths, expected);
    // A pair this run doesn't have is no dict, and nor is one past every number there could be.
    let past = super::numbered_shape(4).unwrap();
    assert_eq!(with(|state| super::shape_layout(state, past)), None);
    let last = usize::try_from(super::NUMBERED_KINDS - 1).unwrap();
    assert_eq!(super::numbered_shape(last), Some(super::BELOW_COUNTED_DOWN + 1));
    assert_eq!(super::numbered_shape(last + 1), None);
    // Its shapes are nothing else's: the ones either side are of values in place, and lists.
    let above = shape(0, Word::Bool, Word::InPlace(u32::try_from(super::IN_PLACE_KINDS - 1).unwrap()));
    assert_eq!(above, Some(super::numbered_shape(0).unwrap() + 1));
    // Only a number names it: its key and value alone don't, and nor does it say them.
    assert_eq!(shape(0, Word::InPlace(4), Word::Int), None);
    assert_eq!(super::shape_kinds(0, super::numbered_shape(0).unwrap()), None);
    assert_eq!(super::shape_kinds(0, super::TOP_BLOCK_DICT), Some((Word::Int, Word::Block(0))));
    finish();
    // Nor is a pair whose value has no words, which no dict could find again. A key may have none.
    let marker = Word::InPlace(0);
    let tables = Tables {
        shapes: vec![Rc::new(Element::Str)],
        elements: vec![Rc::new(named("Marker", Vec::new()))],
        dicts: vec![(marker, marker), (marker, Word::Int)],
        str_shape: 0,
        ..Tables::default()
    };
    start(tables, crate::Inputs::default());
    let widths = [0, 1].map(|number| {
        let shape = super::numbered_shape(number).unwrap();
        with(|state| super::shape_layout(state, shape).map(super::Layout::width))
    });
    assert_eq!(widths, [None, Some(2)]);
    finish();
}

/// A key in place is hashed by all its words, as native code hashes it to look it up: the fast way
/// and the strong way.
#[test]
fn a_key_in_place_is_hashed_by_its_words() {
    started();
    let hash = |key: &[u64], how| with(|state| super::hash_key(state, Word::InPlace(4), key, how));
    for words in [[0, 0], [1, 2], [2, 1]] {
        assert_eq!(hash(&words, super::Hashing::Fast), super::hash_words(&words));
        assert_eq!(hash(&words, super::Hashing::Strong), super::strong_hash(2, &words));
    }
    assert_ne!(super::hash_words(&[1, 2]), super::hash_words(&[2, 1]));
    assert_ne!(super::strong_hash(2, &[1, 2]), super::strong_hash(2, &[2, 1]));
    finish();
}

/// A key in a block of its own is hashed by what it holds, not by its words: two zeros are the same
/// key, whichever sign each has.
#[test]
fn a_key_holding_a_float_is_hashed_by_what_it_holds() {
    let tables = Tables {
        shapes: vec![Rc::new(named("At", vec![("x", Element::Float)])), Rc::new(Element::Str)],
        str_shape: 1,
        ..Tables::default()
    };
    start(tables, crate::Inputs::default());
    let hashes = [0.0, -0.0, 1.5].map(|x| {
        let block = heap::alloc(0);
        set_float(block, x);
        let hashes = with(|state| super::block_key_hashes(state, unsigned(block)));
        let_go(unsigned(block));
        hashes
    });
    assert_eq!(hashes[0], hashes[1]);
    assert!(hashes[0].0 != hashes[2].0 && hashes[0].1 != hashes[2].1);
    finish();
}

fn set_float(block: i64, value: f64) {
    with(|state| {
        let words = state.heap.block_mut(unsigned(block)).unwrap();
        words[heap::HEADER_WORDS] = value.to_bits();
    });
}

/// The buffer has just the room for a key and a value that are both of the run's widest kind.
#[test]
fn a_key_and_a_value_of_the_widest_kind_both_fit_the_buffer() {
    let cell = named("Cell", vec![("x", Element::Int), ("y", Element::Int), ("z", Element::Int)]);
    let tables = Tables {
        shapes: vec![Rc::new(Element::Str)],
        elements: vec![Rc::new(cell)],
        dicts: vec![(Word::InPlace(0), Word::InPlace(0))],
        str_shape: 0,
        ..Tables::default()
    };
    start(tables, crate::Inputs::default());
    let mut dict = signed(keyed(0, &dict_of(Vec::new())));
    for step in 0..9 {
        with(|state| {
            super::value_buffer_of(state, |buffer| {
                assert_eq!(buffer.len(), 6);
                for (at, place) in (0..).zip(buffer) {
                    place.set(step * 10 + at);
                }
            });
        });
        dict = super::set_in_place_by_key(dict);
    }
    let text = shown(unsigned(dict));
    assert!(text.starts_with("{Cell(x=0, y=1, z=2): Cell(x=3, y=4, z=5), "), "{text}");
    assert!(text.ends_with("Cell(x=80, y=81, z=82): Cell(x=83, y=84, z=85)}"), "{text}");
    let_go(unsigned(dict));
    finish();
}

#[test]
fn a_dict_keyed_in_place_reads_back_shows_and_equals_by_its_keys_words() {
    started();
    let before = live();
    let pairs = vec![(a_visit(1, 2), Value::Int(10)), (a_visit(-3, 4), Value::Int(20))];
    let turned: Vec<_> = pairs.iter().rev().cloned().collect();
    let (dict, other) = (keyed(0, &dict_of(pairs.clone())), keyed(0, &dict_of(turned)));
    let different =
        keyed(0, &dict_of(vec![(a_visit(1, 2), Value::Int(10)), (a_visit(4, -3), Value::Int(20))]));
    assert_eq!(read(dict), dict_of(pairs));
    assert_eq!(shown(dict), "{Visit(cost=1, from=2): 10, Visit(cost=-3, from=4): 20}");
    assert!(with(|state| heap::same(state, dict, other)));
    assert!(!with(|state| heap::same(state, dict, different)));
    let named = keyed(2, &dict_of(vec![(a_visit(1, 2), Value::str(LONG))]));
    assert_eq!(shown(named), format!("{{Visit(cost=1, from=2): {LONG:?}}}"));
    let set = keyed(3, &Value::Set(Rc::new([a_visit(5, 6), a_visit(7, 8)].into_iter().collect())));
    assert_eq!(shown(set), "{Visit(cost=5, from=6), Visit(cost=7, from=8)}");
    audited(&[dict, other, different, named, set]);
    // A key of the wrong kind makes no dict, and leaves nothing.
    let wrong = dict_of(vec![(a_visit(1, 2), Value::str(LONG)), (Value::Int(1), Value::str(LONG))]);
    let shape = super::numbered_shape(2).unwrap();
    let held = live();
    assert_eq!(with(|state| super::write(state, shape, &wrong)), None);
    assert_eq!(live(), held);
    for at in [dict, other, different, named, set] {
        let_go(at);
    }
    assert_eq!(live(), before);
    finish();
}

/// Puts, puts again and takes out in a scattered order, as long as it takes to grow and to leave
/// removed entries behind, in a dict of numbers and one of `Point`s, each hashed the fast way and
/// then the strong way, against a list of what each should hold.
#[test]
fn keys_in_place_are_put_found_and_taken_out_by_their_words() {
    for strong in [false, true] {
        started();
        let before = live();
        let (mut numbers, mut points) = (keyed(0, &dict_of(Vec::new())), keyed(1, &dict_of(Vec::new())));
        if strong {
            with(|state| {
                for (at, number) in [(numbers, 0), (points, 1)] {
                    let shape = super::numbered_shape(number).unwrap();
                    let layout = super::shape_layout(state, shape).unwrap();
                    super::strengthen(state, at, layout).unwrap();
                    let block = state.heap.block(at).unwrap();
                    assert_eq!(super::Hashing::of(block), super::Hashing::Strong);
                }
            });
        }
        let mut wanted: Vec<((i64, i64), i64)> = Vec::new();
        for step in 0..400_i64 {
            let key = (step * 7 % 13, step * step % 11);
            let place = wanted.iter().position(|(held, _)| *held == key);
            if step % 5 == 4
                && let Some(place) = place
            {
                let (_, value) = wanted.remove(place);
                buffer_key(key.0, key.1);
                numbers = unsigned(super::pop_by_key(signed(numbers), 0, 0));
                assert_eq!(super::popped(), value);
                buffer_key(key.0, key.1);
                points = unsigned(super::pop_in_place_by_key(signed(points), 0, 0));
                assert_eq!(with(|state| super::buffered(state, 0, 1)), Some(vec![value.cast_unsigned()]));
                let_go_of_buffered(&point(), 5);
            } else {
                buffer_key(key.0, key.1);
                numbers = unsigned(super::set_by_key(signed(numbers), 0, step));
                buffer_key_and_value(key, &a_point(step, LONG, &[step]));
                points = unsigned(super::set_in_place_by_key(signed(points)));
                match place {
                    Some(place) => wanted[place].1 = step,
                    None => wanted.push((key, step)),
                }
            }
        }
        let expected = |value: &dyn Fn(i64) -> Value| {
            dict_of(wanted.iter().map(|((cost, from), held)| (a_visit(*cost, *from), value(*held))).collect())
        };
        assert!(wanted.len() > 50, "{}", wanted.len());
        assert_eq!(read(numbers), expected(&Value::Int));
        assert_eq!(read(points), expected(&|step| a_point(step, LONG, &[step])));
        audited(&[numbers, points]);
        assert!(!super::super::failed());
        let_go(numbers);
        let_go(points);
        assert_eq!(live(), before);
        finish();
    }
}

#[test]
fn a_shared_dict_keyed_in_place_is_copied_to_change_and_a_missing_key_says_which() {
    started();
    let before = live();
    let one = dict_of(vec![(a_visit(1, 2), Value::Int(10))]);
    let dict = keyed(0, &one);
    with(|state| heap::retain(state, dict));
    buffer_key(3, 4);
    let other = unsigned(super::set_by_key(signed(dict), 0, 5));
    assert_ne!(other, dict);
    assert_eq!(read(dict), one);
    assert_eq!(shown(other), "{Visit(cost=1, from=2): 10, Visit(cost=3, from=4): 5}");
    // A set lets go of a key it has, and is left as it is by one it hasn't.
    let set = keyed(3, &Value::Set(Rc::new([a_visit(5, 6), a_visit(7, 8)].into_iter().collect())));
    buffer_key(6, 5);
    assert_eq!(unsigned(super::set_remove_by_key(signed(set))), set);
    buffer_key(5, 6);
    assert_eq!(unsigned(super::set_remove_by_key(signed(set))), set);
    assert_eq!(shown(set), "{Visit(cost=7, from=8)}");
    // A pop of a key that isn't there names it, and the dict is as it was, shared or not.
    buffer_key(2, 1);
    assert_eq!(unsigned(super::pop_by_key(signed(dict), 0, 0)), dict);
    assert_eq!(read(dict), one);
    for at in [dict, other, set] {
        let_go(at);
    }
    assert_eq!(live(), before);
    let said = |failure: Option<fennec_syntax::Diagnostic>| failure.unwrap().message;
    assert_eq!(said(finish().1), "the dict has no key Visit(cost=2, from=1)");
    // So does a read of one.
    started();
    let dict = keyed(1, &dict_of(Vec::new()));
    buffer_key(-2, 1);
    super::missing_by_key(signed(dict), 0, 0);
    let_go(dict);
    assert_eq!(said(finish().1), "the dict has no key Visit(cost=-2, from=1)");
}

#[test]
fn a_keys_words_given_for_a_dict_that_holds_its_keys_otherwise_stop_the_program() {
    started();
    let pairs = dict_of(vec![(Value::Int(1), Value::Int(2))]);
    let plain = shape(0, Word::Int, Word::Int).unwrap();
    let dict = signed(unsigned(with(|state| super::write(state, plain, &pairs)).unwrap()));
    buffer_key(1, 2);
    let said = "a dict that doesn't hold its keys in place was given a key's words";
    assert_eq!(stops(|| with(|state| super::key_in_buffer(state, dict))), said);
    assert_eq!(read(unsigned(dict)), pairs);
    let_go(unsigned(dict));
    finish();
}

/// Under a lock whose log marked the dict, a value put where a lookup found its key, one put with no
/// lookup to go by, a new key and one taken out go back on a crash, and stay at a normal end.
#[test]
fn keys_in_place_put_under_a_locks_log_go_back_on_a_crash_and_stay_at_an_end() {
    let pairs = |held: &[(i64, i64, i64)]| {
        dict_of(held.iter().map(|(cost, from, n)| (a_visit(*cost, *from), Value::Int(*n))).collect())
    };
    let was = pairs(&[(1, 2, 10), (3, 4, 20), (5, 6, 30)]);
    for crashed in [true, false] {
        started_with_a_holder_of(super::numbered_shape(0).unwrap());
        let (cell, dict) = locked_with(signed(keyed(0, &was)));
        // Where the second entry is: after the header, the slots and an entry of four words.
        let slots = word(dict, 4) + 1;
        let second = dict + 8 * (i64::try_from(super::DICT_HEADER_WORDS).unwrap() + slots / 2 + 4);
        buffer_key(3, 4);
        assert_eq!(with(|state| super::set_at_entry(state, dict, second, &[3, 4], 21)), Some(dict));
        assert_eq!(super::set_by_key(dict, second, 22), dict);
        // An entry that isn't the key's is no matter: the key is looked for.
        assert_eq!(with(|state| super::set_at_entry(state, dict, second, &[1, 2], 11)), None);
        buffer_key(1, 2);
        assert_eq!(super::set_by_key(dict, second, 11), dict);
        buffer_key(7, 8);
        assert_eq!(super::set_by_key(dict, 0, 41), dict);
        buffer_key(5, 6);
        assert_eq!(super::pop_by_key(dict, 0, 0), dict);
        assert_eq!(super::popped(), 30);
        let changed = pairs(&[(1, 2, 11), (3, 4, 22), (7, 8, 41)]);
        assert_eq!(read(unsigned(dict)), changed);
        ended(cell, crashed);
        let (now, count) = held_by(cell);
        assert_eq!(now, if crashed { was.clone() } else { changed }, "crashed: {crashed}");
        assert_eq!(count, 1, "crashed: {crashed}");
        finish();
    }
}

/// An int's value put by where a lookup found it, under a lock whose log marked the dict, is written
/// there with no second search, and goes back on a crash. A dict of values in place, even of one
/// word, isn't put to so: that's the wrong call.
#[test]
fn a_value_put_where_an_int_key_was_found_is_written_there() {
    let was = dict_of(vec![(Value::Int(7), Value::Int(10)), (Value::Int(8), Value::Int(20))]);
    let changed = |last| dict_of(vec![(Value::Int(7), Value::Int(10)), (Value::Int(8), Value::Int(last))]);
    let second =
        |dict| dict + 8 * (i64::try_from(super::DICT_HEADER_WORDS).unwrap() + (word(dict, 4) + 1) / 2 + 3);
    let plain = shape(1, Word::Int, Word::Int).unwrap();
    for crashed in [true, false] {
        started_with_a_holder_of(plain);
        let (cell, dict) = locked_with(with(|state| super::write(state, plain, &was)).unwrap());
        let entry = second(dict);
        assert_eq!(with(|state| super::set_at_entry(state, dict, entry, &[8], 21)), Some(dict));
        assert_eq!(super::set_found(dict, entry, 8, 22), dict);
        assert_eq!(read(unsigned(dict)), changed(22));
        ended(cell, crashed);
        assert_eq!(held_by(cell), (changed(if crashed { 20 } else { 22 }), 1), "crashed: {crashed}");
        finish();
    }
    let wide = shape(1, Word::Int, Word::InPlace(0)).unwrap();
    let step = |at| {
        let fields = vec![(Rc::from("at"), Value::Int(at))];
        let (type_name, case) = (Rc::from("Step"), None);
        let step = Instance { type_name, case, fields, is_error: false, cause: None, notes: None };
        Value::Instance(Rc::new(step))
    };
    let holder = named("Holder", vec![("by_key", Element::Boxed(usize::try_from(wide).unwrap()))]);
    let tables = Tables {
        shapes: vec![Rc::new(holder), Rc::new(Element::Str)],
        elements: vec![Rc::new(named("Step", vec![("at", Element::Int)]))],
        str_shape: 1,
        ..Tables::default()
    };
    start(tables, crate::Inputs::default());
    let was = dict_of(vec![(Value::Int(7), step(1)), (Value::Int(8), step(2))]);
    let (cell, dict) = locked_with(with(|state| super::write(state, wide, &was)).unwrap());
    let entry = second(dict);
    assert_eq!(with(|state| super::set_at_entry(state, dict, entry, &[8], 21)), None);
    assert_eq!(read(unsigned(dict)), was);
    ended(cell, false);
    finish();
}

/// A dict that can't be made, as one pair's key or value is of the wrong kind, leaves nothing of
/// that pair either: the block of the one that was right was left behind.
#[test]
fn a_pair_of_which_one_part_is_wrong_leaves_nothing_of_the_other() {
    started();
    let before = live();
    let (number, text) = (Value::Int(1), Value::str(LONG));
    let point = a_point(1, LONG, &[1]);
    let kinds = [
        (Word::Text, Word::Str, (number.clone(), text.clone())),
        (Word::Text, Word::Str, (text.clone(), number.clone())),
        (Word::Str, Word::Int, (text.clone(), text.clone())),
        (Word::Text, Word::InPlace(0), (number.clone(), point)),
        (Word::Text, Word::InPlace(0), (text, number)),
    ];
    for (key, value, pair) in kinds {
        let shape = shape(0, key, value).unwrap();
        assert_eq!(with(|state| super::write(state, shape, &dict_of(vec![pair]))), None);
        assert_eq!(live(), before, "{key:?} {value:?}");
    }
    // A number is only a number, whatever block it might be the address of.
    let text = with(|state| heap::text_from_bytes(state, LONG.as_bytes(), LONG.len()));
    let shape = shape(0, Word::Int, Word::Int).unwrap();
    let pair = (Value::str(LONG), Value::Int(signed(unsigned(text))));
    assert_eq!(with(|state| super::write(state, shape, &dict_of(vec![pair]))), None);
    audited(&[unsigned(text)]);
    let_go(unsigned(text));
    assert_eq!(live(), before);
    finish();
}

/// A dict's first entry says, once it's removed, how many from the start are: a loop goes on from
/// there, past all a cache let go of. A key taken out further on, or put in, changes nothing of
/// that until the ones before it are gone too.
#[test]
fn the_first_removed_entry_says_how_many_are_from_the_start() {
    started();
    let shape = shape(0, Word::Int, Word::Int).unwrap();
    let mut dict = super::new(signed(shape), 8);
    for key in 10..16 {
        dict = super::set(dict, key, 70 + key);
    }
    let said = |dict: i64| {
        with(|state| {
            let block = state.heap.block(unsigned(dict))?;
            let first = super::entries_at(block);
            Some((block.get(first) == Some(&super::REMOVED), *block.get(first + 1)?))
        })
    };
    assert_eq!(said(dict), Some((false, 10)));
    for (key, wanted) in [
        // Not the first: it says nothing, but it's counted once those before it go.
        (12, (false, 10)),
        (10, (true, 1)),
        (14, (true, 1)),
        (11, (true, 3)),
        (13, (true, 5)),
        (15, (true, 6)),
    ] {
        dict = super::pop(dict, key, 0, 0);
        assert_eq!(said(dict), Some(wanted), "without {key}");
    }
    dict = super::set(dict, 16, 1);
    assert_eq!(said(dict), Some((true, 6)));
    dict = super::pop(dict, 16, 0, 0);
    assert_eq!(said(dict), Some((true, 7)));
    let_go(unsigned(dict));
    finish();
}
