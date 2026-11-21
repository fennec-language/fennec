use std::rc::Rc;

use super::{free_child, free_plan_is, free_recycle, free_shadow, free_take, plan_is, recycle, shadow};
use crate::embed::heap::{HEADER_WORDS, Trace, shape_word};
use crate::embed::plans::{self, Plan};
use crate::embed::{Tables, finish, start, with};
use crate::packed::Element;

/// The shapes the tests' blocks have: an order with a name, its line and a note, a line with a
/// tag, an enum that's a leaf or a node of two others, and a string, whose shape comes after
/// every struct's and enum's, as a program's does.
const ORDER: u64 = 0;
const LINE: u64 = 1;
const TREE: u64 = 2;
const STR: u64 = 3;

fn tables() -> Tables {
    let order = Element::Struct {
        name: Rc::from("Order"),
        fields: vec![
            (Rc::from("name"), Element::Str),
            (Rc::from("line"), Element::Boxed(1)),
            (Rc::from("note"), Element::Text),
        ],
    };
    let line = Element::Struct { name: Rc::from("Line"), fields: vec![(Rc::from("tag"), Element::Str)] };
    let tree = Element::Enum {
        name: Rc::from("Tree"),
        cases: vec![
            (Rc::from("Leaf"), Vec::new()),
            (
                Rc::from("Node"),
                vec![(Rc::from("left"), Element::Boxed(2)), (Rc::from("right"), Element::Boxed(2))],
            ),
        ],
        words: 3,
    };
    let shapes = [order, line, tree, Element::Str].map(Rc::new).to_vec();
    Tables { shapes, str_shape: 3, ..Tables::default() }
}

/// A block of `shape` with one owner and these fields, in this thread's table.
fn made(shape: u64, fields: &[u64]) -> u64 {
    with(|state| {
        let mut block = state.heap.fresh(HEADER_WORDS + fields.len().max(1));
        let header = [1, shape];
        for (word, value) in block.iter_mut().zip(header.iter().chain(fields)) {
            *word = *value;
        }
        u64::try_from(state.heap.insert(block)).unwrap_or(0)
    })
}

/// A string's block, holding nothing.
fn text() -> u64 {
    made(STR, &[0, 0])
}

/// A string's header holding the block at `address`.
fn header(address: u64) -> [u64; 3] {
    [address, 30, 0]
}

/// An order as the tests free it: its blocks, in the order they're made, and the order's own.
fn order(line_owners: u64) -> (Vec<u64>, u64) {
    let (name, tag, note) = (text(), text(), text());
    let line = made(LINE, &[tag]);
    with(|state| {
        if let Some(count) = state.heap.block_mut(line).and_then(|block| block.first_mut()) {
            *count = line_owners;
        }
    });
    let [first, second, third] = header(note);
    let order = made(ORDER, &[name, line, first, second, third]);
    (vec![name, tag, note, line, order], order)
}

/// A tree of `depth` levels of nodes over leaves, each its own block: its blocks, in the order
/// they're made, and its root.
fn tree(depth: usize) -> (Vec<u64>, u64) {
    if depth == 0 {
        let leaf = made(TREE, &[0, 0, 0]);
        return (vec![leaf], leaf);
    }
    let (mut blocks, left) = tree(depth - 1);
    let (right_blocks, right) = tree(depth - 1);
    blocks.extend(right_blocks);
    let node = made(TREE, &[1, left, right]);
    blocks.push(node);
    (blocks, node)
}

/// Starts tracing what's given back to be kept.
fn trace() {
    with(|state| state.heap.trace = Some(Trace::Kept(Vec::new())));
}

/// Which of `blocks` were given back since tracing started, by their place in `blocks`, in the
/// order they were, with their shapes.
fn given_back(blocks: &[u64]) -> Vec<(u64, usize)> {
    let said = with(|state| match state.heap.trace.take() {
        Some(Trace::Kept(said)) => said,
        _ => Vec::new(),
    });
    said.iter()
        .map(|(shape, address)| {
            (*shape, blocks.iter().position(|block| block == address).unwrap_or(usize::MAX))
        })
        .collect()
}

/// What a routine made for a block's shape does, here driven by the words the runtime has for its
/// shape, as the compiler's are by the type's layout: takes the block, lets go of each child in
/// order, gives the block back, then frees the children it took to no owners, the last first.
fn routine(address: u64) {
    if free_take(address.cast_signed()) != 0 {
        routine_body(address);
    }
}

/// [`routine`] on a block taken already.
fn routine_body(address: u64) {
    let (fields, words) = with(|state| {
        let block = state
            .heap
            .routines
            .freeing
            .iter()
            .rev()
            .find(|block| u64::try_from(block.as_ptr().addr()).is_ok_and(|at| at == address))
            .expect("the block was taken");
        let plan = usize::try_from(shape_word(block).unwrap_or(0))
            .ok()
            .and_then(|shape| state.heap.plans.get(shape));
        (
            block.get(HEADER_WORDS..).unwrap_or_default().to_vec(),
            plan.and_then(plans::routine_words).unwrap_or_default(),
        )
    });
    let mut gone = Vec::new();
    for child in children_by_words(&words, &fields) {
        free_shadow(address.cast_signed(), child.cast_signed());
        let (left, shape) = with(|state| {
            let block = state.heap.block_mut(child).expect("a child is in the table");
            let count = block.first_mut().expect("a block has a count");
            *count -= 1;
            (*count, shape_word(block).unwrap_or(u64::MAX))
        });
        if left == 0 {
            let routine = shape != STR;
            if routine {
                assert_eq!(
                    free_take(child.cast_signed()),
                    child.cast_signed(),
                    "a child with a routine is taken"
                );
            }
            gone.push((child, routine));
        }
    }
    free_recycle(address.cast_signed());
    for (child, routine) in gone.into_iter().rev() {
        if routine {
            routine_body(child);
        } else {
            free_child(child.cast_signed());
        }
    }
}

/// The blocks a value's fields hold, in the order its routine's `words` say, as the compiler's
/// routine reads them: its case's group, then the words holding blocks, then strings' headers.
fn children_by_words(words: &[i64], fields: &[u64]) -> Vec<u64> {
    let mut words = words.iter().map(|word| usize::try_from(*word).unwrap_or(usize::MAX));
    let groups = words.next().unwrap_or(0);
    let mut places = || {
        let count = words.next().unwrap_or(0);
        (0..count).filter_map(|_| words.next()).collect::<Vec<_>>()
    };
    let case =
        if groups > 1 { usize::try_from(fields.first().copied().unwrap_or(0)).unwrap_or(0) } else { 0 };
    let mut found = Vec::new();
    for group in 0..groups {
        let (blocks, texts) = (places(), places());
        if group != case {
            continue;
        }
        found.extend(blocks.iter().filter_map(|at| fields.get(*at).copied()));
        found.extend(texts.iter().filter_map(|at| fields.get(*at)).copied());
    }
    found.into_iter().filter(|child| *child != 0).collect()
}

/// A routine gives back the same blocks as `free_plain`, in the same order, for a struct holding a
/// string, a string's header and a struct holding a string; and leaves alone what has another
/// owner.
#[test]
fn a_routine_gives_back_what_free_plain_does_in_the_same_order() {
    start(tables(), crate::Inputs::default());
    let before = with(|state| state.heap.live());
    for line_owners in [1, 2] {
        let (blocks, address) = order(line_owners);
        trace();
        crate::embed::heap::free_plain(address.cast_signed());
        let by_plan = given_back(&blocks);
        let (blocks, address) = order(line_owners);
        trace();
        routine(address);
        assert_eq!(given_back(&blocks), by_plan, "with {line_owners} owners of the line");
        assert_eq!(by_plan.len(), if line_owners == 1 { 5 } else { 3 });
    }
    assert!(
        with(|state| state.heap.routines.freeing.is_empty() && state.heap.routines.shadows.is_empty()),
        "nothing's left aside"
    );
    // The two lines another owner still holds, and their tags.
    assert_eq!(with(|state| state.heap.live()), before + 4);
    finish();
}

/// So does one for an enum, by each value's case, all the way down a tree.
#[test]
fn a_routine_for_an_enum_gives_back_what_free_plain_does_by_each_case() {
    start(tables(), crate::Inputs::default());
    let before = with(|state| state.heap.live());
    let (blocks, root) = tree(4);
    trace();
    crate::embed::heap::free_plain(root.cast_signed());
    let by_plan = given_back(&blocks);
    assert_eq!(by_plan.len(), 31);
    let (blocks, root) = tree(4);
    trace();
    routine(root);
    assert_eq!(given_back(&blocks), by_plan);
    assert_eq!(with(|state| state.heap.live()), before);
    finish();
}

/// Under `FENNEC_FREE_BY_PLAN`, a take frees the block by its plan and gives back 0, so the routine
/// does nothing more; and so it does for a block that isn't a struct's or an enum's.
#[test]
fn a_take_leaves_the_block_to_the_runtime_when_the_routine_mustnt_free_it() {
    start(tables(), crate::Inputs::default());
    let before = with(|state| state.heap.live());
    with(|state| state.heap.routines.by_plan = true);
    let (_, address) = order(1);
    assert_eq!(free_take(address.cast_signed()), 0);
    assert_eq!(with(|state| state.heap.live()), before);
    with(|state| state.heap.routines.by_plan = false);
    assert_eq!(free_take(text().cast_signed()), 0);
    assert_eq!(with(|state| state.heap.live()), before);
    finish();
}

/// A routine that lets go of a block its plan doesn't say comes next stops.
#[test]
#[should_panic(expected = "where its plan says")]
fn a_routine_that_lets_go_of_the_wrong_child_stops() {
    start(tables(), crate::Inputs::default());
    let (blocks, address) = order(1);
    assert_ne!(free_take(address.cast_signed()), 0);
    let line = blocks.get(3).copied().unwrap_or(0);
    shadow(address, line);
}

/// A routine that gives its block back before letting go of all the plan says it holds stops.
#[test]
#[should_panic(expected = "let go of 1 of the 3 blocks")]
fn a_routine_that_misses_a_child_stops() {
    start(tables(), crate::Inputs::default());
    let (blocks, address) = order(1);
    assert_ne!(free_take(address.cast_signed()), 0);
    let name = blocks.first().copied().unwrap_or(0);
    shadow(address, name);
    recycle(address);
}

/// The words a routine is made from are its shape's plan's: for a struct, its blocks' words then
/// its strings' headers; for an enum, each case's. A walked plan has none.
#[test]
fn a_routine_s_words_are_its_shape_s_plan() {
    let Tables { shapes, .. } = tables();
    let words = |shape: u64| {
        let shape = shapes.get(usize::try_from(shape).unwrap_or(0)).expect("a shape");
        plans::routine_words(&plans::plan(shape))
    };
    assert_eq!(words(ORDER), Some(vec![1, 2, 0, 1, 1, 2]));
    assert_eq!(words(LINE), Some(vec![1, 1, 0, 0]));
    assert_eq!(words(TREE), Some(vec![2, 0, 0, 2, 1, 2, 0]));
    assert!(!plans::has_routine(&Plan::Walk));
    assert_eq!(plans::routine_words(&Plan::Walk), None);
}

/// A program says its routines' words as it starts, and that there are no more: words that are the
/// runtime's pass.
#[test]
fn a_routine_made_from_the_runtime_s_layout_passes_its_check() {
    start(tables(), crate::Inputs::default());
    for (at, word) in [1, 2, 0, 1, 1, 2].into_iter().enumerate() {
        free_plan_is(ORDER.cast_signed(), i64::try_from(at).unwrap_or(0), word);
    }
    free_plan_is(ORDER.cast_signed(), 6, -1);
    finish();
}

/// A routine made from another layout, here one that thinks the note's header starts a word
/// later, stops the program as it starts, naming the shape.
#[test]
#[should_panic(expected = "the free routine for shape 0 was made from another layout")]
fn a_routine_made_from_another_layout_stops() {
    start(tables(), crate::Inputs::default());
    for (at, word) in [1, 2, 0, 1, 1, 3].into_iter().enumerate() {
        plan_is(ORDER.cast_signed(), i64::try_from(at).unwrap_or(0), word);
    }
}

/// So does one made with words past the runtime's.
#[test]
#[should_panic(expected = "the free routine for shape 1 was made from another layout")]
fn a_routine_with_more_words_than_its_plan_stops() {
    start(tables(), crate::Inputs::default());
    plan_is(LINE.cast_signed(), 4, 0);
}

/// A trace to a file says each block given back on its own line, its shape and then its address,
/// in the order they're given back.
#[test]
fn a_trace_file_says_each_block_given_back_in_order() {
    let path = std::env::temp_dir().join(format!("fennec-free-trace-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    start(tables(), crate::Inputs::default());
    let (blocks, address) = order(1);
    trace();
    crate::embed::heap::free_plain(address.cast_signed());
    let expected: Vec<String> = given_back(&blocks)
        .iter()
        .map(|(shape, at)| format!("{shape} {:x}", blocks.get(*at).copied().unwrap_or(0)))
        .collect();
    let (blocks, address) = order(1);
    let file = std::fs::OpenOptions::new().create(true).append(true).open(&path).expect("a file to trace to");
    with(|state| state.heap.trace = Some(Trace::File(file)));
    crate::embed::heap::free_plain(address.cast_signed());
    with(|state| state.heap.trace = None);
    finish();
    let said = std::fs::read_to_string(&path).unwrap_or_default();
    let _ = std::fs::remove_file(&path);
    let shapes = |lines: &[String]| {
        lines.iter().map(|line| line.split(' ').next().unwrap_or("").to_owned()).collect::<Vec<_>>()
    };
    let said: Vec<String> = said.lines().map(str::to_owned).collect();
    assert_eq!(shapes(&said), shapes(&expected));
    assert!(
        said.iter().all(|line| blocks.iter().any(|block| line.ends_with(&format!(" {block:x}")))),
        "{said:?}"
    );
}
