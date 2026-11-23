//! Values crossing to native blocks and back: id maps, generic structs, tuples and strings.

use std::rc::Rc;

use super::super::{Tables, finish, heap, start, strings, with};
use super::{TASK_MARKS, number_to_mark, task_mark};
use crate::packed::Element;
use crate::value::Value;

fn text_of(address: i64) -> String {
    with(|state| {
        let block = u64::try_from(address).ok().and_then(|at| state.heap.block(at));
        block.map_or_else(String::new, heap::block_text)
    })
}

fn temp(at: i64) -> Value {
    with(|state| Some(state.temp(at))).unwrap()
}

#[test]
fn an_id_map_of_optional_ids_crosses_and_comes_back_the_same() {
    use crate::value::{Id, Instance, Slot, Table};
    let named = |name: &str, fields: Vec<(&str, Element)>| {
        let fields = fields.into_iter().map(|(field, element)| (Rc::from(field), element)).collect();
        Element::Struct { name: Rc::from(name), fields }
    };
    let id = named("Id", vec![("key", Element::Int), ("tag", Element::Int)]);
    let none: Vec<(Rc<str>, Element)> = Vec::new();
    let some = vec![(Rc::from("value"), id.clone())];
    let option = Element::Enum {
        name: Rc::from("Option[Id]"),
        cases: vec![(Rc::from("None"), none), (Rc::from("Some"), some)],
        words: 3,
    };
    let unit = named("Unit", vec![("name", Element::Str), ("target", option)]);
    let items = Element::List(Rc::new(unit));
    let generations = Element::List(Rc::new(Element::Int));
    let map = named(
        "Table[Unit]",
        vec![
            ("items", items),
            ("generations", generations),
            ("live", Element::Int),
            ("free_from", Element::Int),
            ("tag", Element::Int),
        ],
    );
    let tables =
        Tables { shapes: vec![Rc::new(map), Rc::new(Element::Str)], str_shape: 1, ..Tables::default() };
    start(tables, crate::Inputs::default());
    let unit = |name: &str, target: Value| {
        let fields = vec![(Rc::from("name"), Value::str(name)), (Rc::from("target"), target)];
        Value::Instance(Rc::new(Instance {
            type_name: Rc::from("Unit"),
            case: None,
            fields,
            is_error: false,
            cause: None,
            notes: None,
        }))
    };
    let tag = crate::value::new_tag();
    let slots = vec![
        Slot { generation: 0, value: Some(unit("a", Value::None)) },
        Slot { generation: 3, value: None },
        Slot { generation: 1, value: Some(unit("b", Value::Id(Id { slot: 0, generation: 0, tag }))) },
    ];
    let original = Value::Table(Rc::new(Table::tagged(slots, tag)));
    let value = with(|state| Some(state.push(original.clone()))).unwrap();
    let block = heap::from_value(value, 0, 0, 0);
    assert_ne!(block, 0);
    assert_eq!(temp(heap::to_value(block)), original);
    finish();
}

#[test]
fn a_generic_struct_s_block_holds_an_instance_named_after_its_type() {
    use crate::value::Instance;
    let fields = vec![(Rc::from("value"), Element::Int)];
    let layout = Element::Struct { name: Rc::from("Holder[int]"), fields };
    let tables =
        Tables { shapes: vec![Rc::new(layout), Rc::new(Element::Str)], str_shape: 1, ..Tables::default() };
    start(tables, crate::Inputs::default());
    let fields = vec![(Rc::from("value"), Value::Int(4))];
    let held = Instance {
        type_name: Rc::from("Holder"),
        case: None,
        fields,
        is_error: false,
        cause: None,
        notes: None,
    };
    let original = Value::Instance(Rc::new(held));
    let value = with(|state| Some(state.push(original.clone()))).unwrap();
    let block = heap::from_value(value, 0, 0, 0);
    assert_ne!(block, 0);
    assert_eq!(temp(heap::to_value(block)), original);
    finish();
}

#[test]
fn a_list_of_tuples_reads_back_as_tuples() {
    let pair = Element::Struct {
        name: Rc::from("(int, int)"),
        fields: vec![(Rc::from("_0"), Element::Int), (Rc::from("_1"), Element::Int)],
    };
    let tables =
        Tables { shapes: vec![Rc::new(Element::Str)], elements: vec![Rc::new(pair)], ..Tables::default() };
    start(tables, crate::Inputs::default());
    let list = super::super::lists::new(0, 2);
    let path = Value::list(vec![
        Value::tuple(vec![Value::Int(13), Value::Int(5)]),
        Value::tuple(vec![Value::Int(1), Value::Int(2)]),
    ]);
    for (at, word) in [13, 5, 1, 2].into_iter().enumerate() {
        with(|state| {
            let block = state.heap.block_mut(u64::try_from(list).ok()?)?;
            *block.get_mut(super::super::lists::LIST_HEADER_WORDS + at)? = word;
            Some(())
        });
    }
    assert_eq!(temp(heap::to_value(list)), path);
    finish();
}

/// A copy of a block that holds many others lets go of the room it listed them in once it's
/// done, where a short one's is kept for the next: kept, one copy of a list of 20,000 strings
/// held 160 KB of it on its thread for the rest of the run.
#[test]
fn copying_a_big_list_lets_its_scratch_room_go() {
    let str = Rc::new(Element::Str);
    let tables = Tables { shapes: vec![Rc::clone(&str)], elements: vec![str], ..Tables::default() };
    start(tables, crate::Inputs::default());
    let room_after_copying = |count: usize| {
        let texts: Vec<String> =
            (0..count).map(|number| format!("item {number} of a list, long enough for a block")).collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let list = with(|state| super::super::lists::list_of_strings(state, 0, &texts));
        // Owned twice, so the copy is made.
        with(|state| super::retain(state, list.cast_unsigned()));
        assert_ne!(heap::unshare(list), 0);
        with(|state| state.heap.scratch.capacity())
    };
    assert!(room_after_copying(100) >= 100, "a short list's room is kept");
    let room = room_after_copying(20_000);
    assert!(room <= super::SCRATCH_KEPT_WORDS, "{room} words kept after copying 20,000");
    finish();
}

/// Freeing a block that holds many others lets go of the room it listed them in, where a short
/// one's is kept for the next: kept, one list of 20,000 strings freed held 160 KB of it on its
/// thread for the rest of the run.
#[test]
fn freeing_a_big_list_lets_its_room_for_children_go() {
    let str = Rc::new(Element::Str);
    let tables = Tables { shapes: vec![Rc::clone(&str)], elements: vec![str], ..Tables::default() };
    start(tables, crate::Inputs::default());
    let room_after_freeing = |count: usize| {
        let texts: Vec<String> =
            (0..count).map(|number| format!("item {number} of a list, long enough for a block")).collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let list = with(|state| super::super::lists::list_of_strings(state, 0, &texts));
        heap::free(list);
        with(|state| state.heap.found.capacity())
    };
    assert!(room_after_freeing(100) >= 100, "a short list's room is kept");
    let room = room_after_freeing(20_000);
    assert!(room <= super::SCRATCH_KEPT_WORDS, "{room} words kept after freeing 20,000");
    let (_, failure, _) = finish();
    assert!(failure.is_none(), "{failure:?}");
}

#[test]
fn strings_have_their_methods() {
    let str = Rc::new(Element::Str);
    let tables = Tables { shapes: vec![Rc::clone(&str)], elements: vec![str], ..Tables::default() };
    start(tables, crate::Inputs::default());
    let string = |text: &str| with(|state| heap::text_address(state, text));
    let fox = string("The quick Fox");
    assert_eq!(text_of(strings::upper(fox)), "THE QUICK FOX");
    assert_eq!(text_of(strings::lower(fox)), "the quick fox");
    assert_eq!(text_of(strings::replace(fox, string("quick"), string("slow"))), "The slow Fox");
    assert_eq!(strings::find(fox, string("Fox")), 10);
    assert_eq!(strings::find(fox, string("cat")), -1);
    let words = strings::split(fox, 0, 0, 0);
    let list = Element::List(Rc::new(Element::Str));
    let words = u64::try_from(words).unwrap();
    let parts = with(|state| Some(heap::read_word(state, &list, words))).unwrap();
    assert_eq!(parts, Value::list(["The", "quick", "Fox"].into_iter().map(Value::str).collect()));
    assert_eq!(strings::split(fox, string(""), 0, 0), 0);
    let (_, failure, _) = finish();
    assert!(failure.is_some());
}

/// A task's mark is its own number's until the marks have come round, which is 16 million tasks on
/// one thread. After that a task whose number's mark is held by one still alive takes the next
/// that's free, so two tasks alive on a thread never share a mark: a long task's end finds its
/// blocks by its mark, and would take the other's with them.
#[test]
fn a_task_never_takes_the_mark_of_one_still_alive_on_its_thread() {
    // Before the marks come round nothing's asked, as no number's mark has been given twice.
    assert_eq!(number_to_mark(7, |_| panic!("asked before the marks came round")), 7);
    let round = TASK_MARKS;
    // A task alive since number 7 has the mark that number 7 a round later would get.
    assert_eq!(task_mark(7), task_mark(round + 7));
    let alive = |number: u64| task_mark(number) == task_mark(7);
    assert_eq!(number_to_mark(round + 7, alive), round + 8);
    assert_ne!(task_mark(number_to_mark(round + 7, alive)), task_mark(7));
    // With the next two held as well, it takes the one after.
    let three = |number: u64| [7, 8, 9].iter().any(|held| task_mark(number) == task_mark(*held));
    assert_eq!(number_to_mark(round + 7, three), round + 10);
    // One whose own mark is free keeps it.
    assert_eq!(number_to_mark(round + 20, alive), round + 20);
}

/// A `Table` of numbers, laid out with each slot's tag when `slot_tags`, as LLVM lays one out
/// since #2424, or as before it.
fn table_layout(slot_tags: bool) -> Element {
    let mut fields = vec![
        (Rc::from("items"), Element::List(Rc::new(Element::Int))),
        (Rc::from("generations"), Element::List(Rc::new(Element::Int))),
        (Rc::from("live"), Element::Int),
        (Rc::from("free_from"), Element::Int),
        (Rc::from("tag"), Element::Int),
    ];
    if slot_tags {
        fields.push((Rc::from("slot_tags"), Element::List(Rc::new(Element::Int))));
    }
    Element::Struct { name: Rc::from("Table[int]"), fields }
}

/// A `Table`'s block of three numbers, the middle one removed, and its tag.
fn table_block(slot_tags: bool) -> (i64, u64) {
    use crate::value::{Slot, Table};
    let tables = Tables {
        shapes: vec![Rc::new(table_layout(slot_tags)), Rc::new(Element::Str)],
        elements: vec![Rc::new(Element::Int)],
        str_shape: 1,
        ..Tables::default()
    };
    start(tables, crate::Inputs::default());
    let tag = crate::value::new_tag();
    let slots = vec![
        Slot { generation: 0, value: Some(Value::Int(10)) },
        Slot { generation: 2, value: None },
        Slot { generation: 1, value: Some(Value::Int(30)) },
    ];
    let value = with(|state| Some(state.push(Value::Table(Rc::new(Table::tagged(slots, tag)))))).unwrap();
    let block = heap::from_value(value, 0, 0, 0);
    assert_ne!(block, 0);
    (block, tag)
}

fn table_of(block: i64) -> crate::value::Table {
    match temp(heap::to_value(block)) {
        Value::Table(table) => (*table).clone(),
        other => panic!("not a Table: {other:?}"),
    }
}

#[test]
fn a_table_copied_to_change_takes_a_tag_of_its_own_and_its_slots_keep_theirs() {
    use crate::value::Id;
    let (block, tag) = table_block(true);
    // A second owner, so the write copies.
    with(|state| {
        heap::retain(state, u64::try_from(block).ok()?);
        Some(())
    });
    let copy = heap::unshare(block);
    assert_ne!(copy, block);
    let (original, copied) = (table_of(block), table_of(copy));
    assert_eq!((original.tag, original.slot_tags.len()), (tag, 0), "the original is as it was");
    assert_ne!(copied.tag, tag, "the copy has a tag of its own");
    assert_eq!(copied.slot_tags, vec![tag; 3], "each slot keeps the tag its item was added under");
    // An `Id` from before the copy finds its item in both; one with the copy's tag only in the copy.
    let old = Id::new(2, 1, tag);
    assert_eq!((original.get(old), copied.get(old)), (Some(&Value::Int(30)), Some(&Value::Int(30))));
    let new = Id::new(2, 1, copied.tag);
    assert_eq!((original.get(new), copied.get(new)), (None, Some(&Value::Int(30))));
    // Its entries' `Id`s carry each slot's tag.
    assert!(copied.entries().all(|(id, _)| id.tag == tag));
    finish();
}

#[test]
fn a_table_copied_for_a_task_takes_a_tag_of_its_own() {
    let (block, tag) = table_block(true);
    let copy = with(|state| {
        let (copy, made) = super::super::guarded::copied_for_task(state, u64::try_from(block).ok()?).ok()?;
        state.heap.adopt_made(made.into_blocks());
        Some(copy)
    })
    .unwrap();
    let copied = table_of(i64::try_from(copy).unwrap());
    assert_ne!(copied.tag, tag);
    assert_eq!(copied.slot_tags, vec![tag; 3]);
    assert_eq!(table_of(block).tag, tag);
    finish();
}

#[test]
fn a_table_laid_out_before_slot_tags_keeps_its_tag_when_copied() {
    let (block, tag) = table_block(false);
    with(|state| {
        heap::retain(state, u64::try_from(block).ok()?);
        Some(())
    });
    let copied = table_of(heap::unshare(block));
    assert_eq!((copied.tag, copied.slot_tags.len()), (tag, 0));
    finish();
}
