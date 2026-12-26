//! Lists, arrays and slices: value semantics, appends, comprehensions, sorting and indexing.

use std::process::Command;

use crate::executables::{FENNEC_DEADLINE, Within};

use super::common::{
    both_built, both_built_unpinned, count, counts_of, fennec, folder, printed_and_counts, printed_by,
    prints_built_checking_proofs_too, prints_holding_nothing, prints_in_both_builds, ready,
    same_as_expected_in_both_builds, same_as_pinned,
};

/// A slice read by one `split` or `find` is read where it is, as a range of its string, with no
/// string made for it, when the string is in a block, and sliced natively when it's inline. Each,
/// and `startswith`, `==` and `!=` on a slice, gives what it gives on the slice made first, for
/// short and long texts, ASCII, accented and Japanese, and ranges at either end, negative, missing,
/// reversed and past the end, beside parts that are there and not. In dev and release.
#[test]
fn a_slice_read_by_one_call_is_read_where_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "slice_ranges",
        include_str!("../fixtures/slice_ranges.fen"),
        include_str!("../fixtures/slice_ranges.out"),
    )
}

/// What's read where it lies only when it's used, a slice, an `enumerate` and a dict's walk,
/// keeps what it reads when that's then copied for the last time or put in a struct: the copy
/// moved it out and left an empty slot, which the slice, the loop or the walk read later, and the
/// program stopped reading address 0x10 (#2777). It prints what the reference evaluator prints, in
/// a dev build, a release one and one checking proofs, with nothing left.
#[test]
fn what_s_read_where_it_lies_isn_t_moved_out_before_it_s_read() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = (
        "moved_before_an_unmade_read",
        include_str!("../fixtures/changed_after/moved_before_an_unmade_read.fen"),
    );
    prints_built_checking_proofs_too(
        name,
        source,
        include_str!("../fixtures/changed_after/moved_before_an_unmade_read.out"),
    )?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

#[test]
fn an_index_a_call_changes_is_read_again() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "index_given_mut",
        r"struct Unit:
    tags: list[int]

def bump(ref at: int):
    at += 1

def bump_twice(ref at: int):
    bump(ref at)
    bump(ref at)

def main(stdout: Stdout):
    mut at = 0
    mut lists = [[1], [2], [3]]
    lists[at].append(10)
    bump(ref at)
    lists[at].append(20)
    bump_twice(ref at)
    lists[at - 1].append(30)
    stdout.print(at, lists)

    mut i = 0
    mut numbers = [5, 6, 7]
    numbers[i] = 50
    bump(ref i)
    numbers[i] = 60
    stdout.print(i, numbers, numbers[i])

    mut j = 0
    mut units = [Unit([1]), Unit([2])]
    units[j].tags.append(10)
    bump(ref j)
    units[j].tags.append(20)
    stdout.print(j, units[0].tags, units[1].tags)

    mut items = [1, 2, 3, 4]
    for round in range(3):
        mut k = round
        items[k] = items[k] + 10
        bump(ref k)
        items[k] = items[k] + 100
    stdout.print(items)

    mut w = 0
    while w < len(items):
        items[w] = 0
        bump(ref w)
        if w < len(items):
            items[w] = 7
        bump(ref w)
    stdout.print(items)
",
    )
}

/// A list a counted loop fills once a turn, with room made for every turn and nothing else in
/// the loop touching it, is filled with no room check. Every way that rule can fail keeps the
/// check: the list shared or read in the loop, a count starting below 0 or from a variable,
/// two appends a turn, and a loop inside another that makes the list each time round.
#[test]
fn lists_filled_within_their_room_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned("filled_within_room", FILLED_WITHIN_ROOM)
}

const FILLED_WITHIN_ROOM: &str = r#"def main(stdout: Stdout):
    mut total = 0
    for round in range(3):
        numbers = [i * 2 + round for i in range(1000)]
        names = [f"n{i}" for i in range(50)]
        total += numbers[999] + len(numbers) + len(names[49])
    stdout.print(total)
    zeros = [0 for _ in range(4)]
    grid = [[r * 10 + c for c in range(3)] for r in range(3)]
    stdout.print(zeros, grid, [len(row) for row in grid])
    mut shared = []
    mut seen = []
    for i in range(6):
        shared.append(i)
        seen = shared
    stdout.print(shared, seen)
    below = [i for i in range(-3, 3)]
    stdout.print(below)
    start = 2
    from_variable = [i for i in range(start, 8)]
    stdout.print(from_variable)
    mut twice = []
    for i in range(4):
        twice.append(i)
        twice.append(i * 10)
    stdout.print(twice)
    mut read = []
    for i in range(5):
        read.append(len(read) + i)
    stdout.print(read)
"#;

/// Indexing and slicing text that isn't ASCII, in and out of order, from either end, clamped
/// and empty, as native code finds characters from a block's cursor.
#[test]
fn indexing_and_slicing_a_string_that_isnt_ascii_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "wide_slices",
        r#"def main(stdout: Stdout):
    text = "héllo wörld, ünïcode ✓ and 🦊 fox; then plain ascii after all that"
    n = len(text)
    mut parts = []
    for a in [0, 1, 5, 21, 26, 27, 28, 40, 64, 65, -1, -5, -30, -70, 70]:
        for b in [0, 2, 6, 22, 27, 28, 29, 45, 64, 65, -1, -3, -40, 100]:
            parts.append(text[a:b])
    stdout.print(parts)
    stdout.print(text[:5], text[60:], text[:], text[-6:], text[:-60], text[3:3], text[27:28])
    mut walked = []
    for i in range(n - 2):
        walked.append(text[i:i + 2] + text[i] + text[-1 - i])
    stdout.print("|".join(walked))
    mut jumps = []
    for i in [3, 50, 7, 60, 0, 61, 28, 27, 26, -1, -64]:
        jumps.append(text[i])
    stdout.print(jumps, text[0:40], text[5:n])
    stdout.print(text[n])
"#,
    )
}

/// A `for` over a slice of a list walks the list's own items between the slice's bounds, with no
/// list made for it: every pair of bounds from -7 to 7 against a slice walked, from the end, past
/// either end and an end before the start; what it's of and its bounds worked out once, in order;
/// a body that changes the list; a field's list, a list of lists, `break`, and the same slice walked
/// twice. It prints what the reference evaluator prints, with nothing left, and a loop over
/// `lines[1:]` run 1,000 times makes no list for any of them.
#[test]
fn a_for_over_a_slice_walks_the_list_with_no_list_made() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = include_str!("../fixtures/for_over_slices.fen");
    prints_in_both_builds("for_over_slices", source, include_str!("../fixtures/for_over_slices.out"))?;
    assert!(counts_of("for_over_slices_counts", source)?.ends_with(" live 0"));
    let counts = counts_of(
        "for_over_a_slice_allocations",
        "def main(stdout: Stdout):\n    lines = [\"head\", \"a\", \"b\", \"c\"]\n    mut total = 0\n    for round in range(1000):\n        for line in lines[1:]:\n            total += len(line) + round % 2\n    stdout.print(total)\n",
    )?;
    let allocations = counts
        .split_whitespace()
        .skip_while(|word| *word != "allocations")
        .nth(1)
        .and_then(|count| count.parse::<u64>().ok());
    assert!(allocations.is_some_and(|count| count < 100), "{counts}");
    Ok(())
}

/// A list a loop right after fills is made with room for every turn first: written
/// `mut xs = list[int]()`, several filled in one loop, and filled past a test, as a walk through
/// a `Table`'s live slots with some removed, or a comprehension with a filter. A list a loop inside
/// the loop fills keeps growing as it goes. It prints what the reference evaluator prints, with
/// nothing left, built either way and built checking proofs, which checks each append a room
/// check was left out of stays inside the room.
#[test]
fn a_list_a_loop_fills_is_made_with_room_for_every_turn() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = include_str!("../fixtures/lists_sized_by_their_loop.fen");
    let wanted = include_str!("../fixtures/lists_sized_by_their_loop.out");
    prints_in_both_builds("lists_sized_by_their_loop", source, wanted)?;
    assert!(counts_of("lists_sized_by_their_loop_counts", source)?.ends_with(" live 0"));
    let dir = folder("lists_sized_by_their_loop_proofs")?;
    let (program, executable) = (dir.join("sized.fen"), dir.join("sized"));
    std::fs::write(&program, source)?;
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_CHECK_PROOFS", "1")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "{}", String::from_utf8_lossy(&ran.stderr));
    Ok(())
}

/// A batch a loop fills, then empties, takes from, makes anew or gives to a call that does, never
/// comes to hold an item for every turn, so it gets no room for them all: that took 8 MB here for
/// each list of five.
#[test]
fn a_list_a_loop_also_empties_gets_no_room_for_every_turn() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("batches_a_loop_empties")?;
    std::fs::write(dir.join("batches_a_loop_empties.fen"), BATCHES)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "batches_a_loop_empties", how)?;
        assert_eq!(printed, "499999500000 499999500000 499999500000 5\n", "{how:?}");
        let held = counts.split(" allocated_bytes ").nth(1).and_then(|rest| rest.split(' ').next());
        let held: u64 = held.and_then(|held| held.parse().ok()).unwrap_or(u64::MAX);
        assert!(held < 10_000 && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)
}

const BATCHES: &str = "\
def emptied(ref batch: list[int]) -> int:
    total = sum(batch)
    batch.clear()
    return total

def cleared(turns: int) -> int:
    mut batch = list[int]()
    mut total = 0
    for turn in range(turns):
        batch.append(turn)
        if len(batch) == 5:
            total += sum(batch)
            batch.clear()
    return total + sum(batch)

def given(turns: int) -> int:
    mut batch = list[int]()
    mut total = 0
    for turn in range(turns):
        batch.append(turn)
        if len(batch) == 5: total += emptied(ref batch)
    return total + sum(batch)

def taken_from(turns: int) -> int:
    mut batch = list[int]()
    mut total = 0
    for turn in range(turns):
        batch.append(turn)
        if len(batch) > 5: total += batch.pop(0) else 0
    return total + sum(batch)

def last_five(turns: int) -> int:
    mut last = list[int]()
    for turn in range(turns):
        last.append(turn)
        if len(last) > 5: _ = last.pop()
    return len(last)

def main(stdout: Stdout):
    stdout.print(cleared(1_000_000), given(1_000_000), taken_from(1_000_000), last_five(1_000_000))
";

/// `u64`s sort as unsigned numbers natively, those past `int`'s top after the rest: by themselves,
/// in place, by a key, and as a tuple's first item. `f32`s sort as the floats they are, and both
/// can be what a key gives.
#[test]
fn u64s_and_f32s_sort_by_their_values() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def main(stdout: Stdout):
    top: u64 = 9223372036854775807
    big = top * 2 + 1
    half = top + 1
    xs = [u64(5), big, u64(0), half, u64(7)]
    stdout.print(sorted(xs))
    mut ys = xs
    ys.sort()
    stdout.print(ys, xs)
    stdout.print(sorted(xs, key=(x) => x))
    stdout.print(sorted([(half + 1, "b"), (u64(1), "a"), (big, "c")]))
    stdout.print(sorted([f32(2.5), f32(-1.0), f32(0.1), f32(3.0)]))
    named = ["ccc", "a", "bb"]
    stdout.print(sorted(named, key=(s) => u64(len(s))), sorted(named, key=(s) => f32(len(s))))
"#;
    let printed = printed_by("u64_sort", source)?;
    let (low, top) = ("0, 5, 7, 9223372036854775808, 18446744073709551615", "9223372036854775809");
    assert_eq!(
        printed,
        format!(
            "[{low}]\n[{low}] [5, 18446744073709551615, 0, 9223372036854775808, 7]\n[{low}]\n\
             [(1, \"a\"), ({top}, \"b\"), (18446744073709551615, \"c\")]\n[-1.0, 0.1, 2.5, 3.0]\n\
             [\"a\", \"bb\", \"ccc\"] [\"a\", \"bb\", \"ccc\"]\n"
        )
    );
    Ok(())
}

/// A list whose items hold no blocks is cleared by its length alone, and filled again from its
/// room: one shared before it's cleared keeps what it held, one cleared and grown past its old
/// room, and lists of plain structs, of structs holding a text, and of lists, each cleared and
/// used again. It prints what the reference evaluator prints, with nothing left.
#[test]
fn a_cleared_list_is_empty_and_fills_again() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("cleared_lists", CLEARED_LISTS, "[] [1, 2, 3] 0\n40 39\n[7]\n1 5\n1 b\n[]\n")?;
    let counts = counts_of("cleared_lists_counts", CLEARED_LISTS)?;
    assert!(counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

const CLEARED_LISTS: &str = r#"struct Spot:
    x: int
    y: float

struct Named:
    name: str
    hp: int

def main(stdout: Stdout):
    mut ints = [1, 2, 3]
    shared = ints
    ints.clear()
    stdout.print(ints, shared, len(ints))
    for turn in range(40):
        ints.append(turn)
    stdout.print(len(ints), ints[39])
    ints.clear()
    ints.append(7)
    stdout.print(ints)
    mut spots = [Spot(x=1, y=2.0), Spot(x=3, y=4.0)]
    spots.clear()
    spots.append(Spot(x=5, y=6.0))
    stdout.print(len(spots), spots[0].x)
    mut named = [Named(name="a long name that is held in a block", hp=3)]
    named.clear()
    named.append(Named(name="b", hp=4))
    stdout.print(len(named), named[0].name)
    mut grid = [[1, 2], [3]]
    grid.clear()
    stdout.print(grid)
    return
"#;

/// `reverse=` sorts high to low as Python's does, keeping items that tie in the order they were
/// in: by themselves and by a key, a copy and in place, given as written or known only as it
/// runs, of a set, a dict's keys and a str's characters, and in place in a struct's field.
#[test]
fn sorting_in_reverse_keeps_ties_in_order_as_python_does() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "sort_reverse",
        r#"struct Board:
    scores: list[int]

def main(stdout: Stdout):
    scores = [3, 1, 2, 3, 0]
    stdout.print(sorted(scores, reverse=True), sorted(scores, reverse=False))
    names = ["bo", "al", "cy", "al"]
    stdout.print(sorted(names, reverse=True))
    words = ["aa", "b", "cc", "d", "eee"]
    stdout.print(sorted(words, key=(word) => len(word), reverse=True))
    mut kept = words
    kept.sort(key=(word) => len(word), reverse=True)
    stdout.print(kept)
    mut numbers = [2.5, -1.0, 2.5, 9.0]
    numbers.sort(reverse=True)
    stdout.print(numbers)
    for high_first in [True, False]:
        stdout.print(sorted(words, key=(word) => len(word), reverse=high_first))
        mut again = [5, 3, 8]
        again.sort(reverse=high_first)
        stdout.print(again)
    stdout.print(sorted({3, 1, 2}, reverse=True), sorted({"b": 1, "a": 2}, reverse=True), sorted("fox", reverse=True))
    mut board = Board(scores=[1, 3, 2])
    board.scores.sort(reverse=True)
    stdout.print(board.scores)
    stdout.print(sorted(list[int](), reverse=True), sorted([7], reverse=True))
"#,
        "[3, 3, 2, 1, 0] [0, 1, 2, 3, 3]\n\
         [\"cy\", \"bo\", \"al\", \"al\"]\n\
         [\"eee\", \"aa\", \"cc\", \"b\", \"d\"]\n\
         [\"eee\", \"aa\", \"cc\", \"b\", \"d\"]\n\
         [9.0, 2.5, 2.5, -1.0]\n\
         [\"eee\", \"aa\", \"cc\", \"b\", \"d\"]\n\
         [8, 5, 3]\n\
         [\"b\", \"d\", \"aa\", \"cc\", \"eee\"]\n\
         [3, 5, 8]\n\
         [3, 2, 1] [\"b\", \"a\"] [\"x\", \"o\", \"f\"]\n\
         [3, 2, 1]\n\
         [] [7]\n",
    )
}

/// Flat tuples sort by the same comparison `<` gives them, as lists and nested tuples do: a NaN
/// last whatever its sign, `-0.0` tying with `0.0` so the next item decides, a `u64` past `int`'s
/// top above it, an `f32`, and strings long enough for blocks of their own, in `sorted`, `max`
/// and `min`. They had a comparison of their own, written apart from `<`'s. Nothing left over.
#[test]
fn flat_tuples_sort_as_less_than_orders_them() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = ("flat_tuples_sorted", FLAT_TUPLES_SORTED);
    let wanted = "[(-1.5, 3), (-0.0, 1), (0.0, 2), (nan, 0), (nan, 1)]\nTrue True\n[(1, 2.5), (9223372036854775817, -1.0), (9223372036854775817, 1.5)]\n[\"y\", \"x\"] x y\n";
    prints_in_both_builds(name, source, wanted)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

const FLAT_TUPLES_SORTED: &str = r#"from std.math import NAN

def main(stdout: Stdout):
    floats = [(NAN, 1), (0.0, 2), (-0.0, 1), (-1.5, 3), (NAN, 0)]
    stdout.print(sorted(floats))
    stdout.print(
        sorted(floats) == sorted(floats, key=(pair) => (pair[0], pair[1])),
        floats[1] < floats[0],
    )
    top = u64(9_223_372_036_854_775_807) + u64(10)
    stdout.print(sorted([(top, f32(1.5)), (u64(1), f32(2.5)), (top, f32(-1.0))]))
    words = [
        ("a title long enough to need a block of its own, b", "x"),
        ("a title long enough to need a block of its own, a", "y"),
    ]
    stdout.print([second for _, second in sorted(words)], max(words)[1], min(words)[1])
"#;

/// Lists, lists of lists, tuples holding tuples, and tuples holding lists sort natively as `<`
/// orders them, by the first items that differ, then by length: a copy and in place, either way,
/// with floats, bools, `u64`s and strings held in blocks inside, a sorted copy leaving the list
/// it's from as it was, and nothing left.
#[test]
fn lists_and_tuples_holding_lists_or_tuples_sort_by_their_items() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "sorted_lists_and_tuples",
        SORTED_LISTS_AND_TUPLES,
        "[[], [1, 2], [1, 2, 3], [3], [3, 1]]\n\
         [[3, 1], [3], [1, 2, 3], [1, 2], []]\n\
         [[], [[\"a\"]], [[\"b\"]], [[\"b\"], [\"a\", \"c\"]]]\n\
         [(1, (3, \"a\")), (2, (0, \"z\")), (2, (1, \"b\"))]\n\
         [(1, []), (1, [\"c\"]), (2, [\"a\", \"z\"]), (2, [\"b\", \"a\"])] \
         [(2, [\"b\", \"a\"]), (1, [\"c\"]), (2, [\"a\", \"z\"]), (1, [])]\n\
         [(0.0, (2.0, 5)), (-0.0, (3.0, 0)), (1.5, (0.5, 1)), (1.5, (nan, 2))]\n\
         [((False, \"z\"), [True, True]), ((True, \"a\"), []), ((True, \"a\"), [True]), ((True, \"b\"), [False])]\n\
         [(3, (0, \"y\")), (3, (1, \"x\")), (9223372036854775817, (0, \"a\"))]\n\
         [(0, (\"a string long enough for a block of its own!\", 3)), \
         (1, (\"a string long enough for a block of its own\", 1)), \
         (1, (\"a string long enough for a block of its own\", 2))]\n\
         []\n",
    )?;
    let counts = counts_of("sorted_lists_and_tuples_counts", SORTED_LISTS_AND_TUPLES)?;
    assert!(counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

const SORTED_LISTS_AND_TUPLES: &str = r#"from std.math import NAN

def main(stdout: Stdout):
    mut lists = [[3, 1], [1, 2, 3], [], [1, 2], [3]]
    stdout.print(sorted(lists))
    lists.sort(reverse=True)
    stdout.print(lists)
    stdout.print(sorted([[["b"], ["a", "c"]], [["a"]], [], [["b"]]]))
    stdout.print(sorted([(2, (1, "b")), (1, (3, "a")), (2, (0, "z"))]))
    pairs = [(2, ["b", "a"]), (1, ["c"]), (2, ["a", "z"]), (1, [])]
    mut copied = pairs
    copied.sort()
    stdout.print(copied, pairs)
    stdout.print(sorted([(1.5, (NAN, 2)), (1.5, (0.5, 1)), (-0.0, (3.0, 0)), (0.0, (2.0, 5))]))
    stdout.print(
        sorted([
            ((True, "b"), [False]),
            ((False, "z"), [True, True]),
            ((True, "a"), [True]),
            ((True, "a"), []),
        ]),
    )
    top: u64 = 9223372036854775807
    stdout.print(
        sorted([(u64(3), (u64(1), "x")), (top + 10, (u64(0), "a")), (u64(3), (u64(0), "y"))]),
    )
    held = "a string long enough for a block of its own"
    stdout.print(sorted([(1, (held, 2)), (1, (held, 1)), (0, (held + "!", 3))]))
    stdout.print(sorted(list[list[int]]()))
"#;

/// A key giving a list orders by it natively, as `<` orders lists: `sorted` either way, `sort`
/// in place, `max` and `min`, and a key giving a tuple that holds one, with nothing left.
#[test]
fn a_key_giving_a_list_orders_by_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "keys_giving_lists",
        KEYS_GIVING_LISTS,
        "[\"ab\", \"abc\", \"b\", \"bca\"] [\"bca\", \"b\", \"abc\", \"ab\"]\n\
         bca ab\n\
         [\"a\", \"z\", \"zz\"]\n\
         [\"b\", \"ab\", \"abc\", \"bca\"]\n",
    )?;
    let counts = counts_of("keys_giving_lists_counts", KEYS_GIVING_LISTS)?;
    assert!(counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

const KEYS_GIVING_LISTS: &str = r#"def spelled(word: str) -> list[str]:
    return list(word)

def main(stdout: Stdout):
    words = ["bca", "ab", "b", "abc"]
    stdout.print(sorted(words, key=spelled), sorted(words, key=spelled, reverse=True))
    stdout.print(max(words, key=spelled), min(words, key=spelled))
    mut kept = ["zz", "z", "a"]
    kept.sort(key=spelled)
    stdout.print(kept)
    stdout.print(sorted(words, key=(word) => (len(word), (word[0], spelled(word)))))
"#;

/// `sorted` of a type with its own `<` sorts by it: stable, so items `<` says are
/// neither before nor after keep their order, and the standard library's `Uuid` too.
#[test]
fn sorting_by_a_types_own_order_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "sorting_by_own_order",
        r#"from std.uuid import Uuid

struct Score:
    points: int
    name: str

    def <(self, other: Score) -> bool:
        return self.points > other.points

def main(stdout: Stdout):
    scores = [Score(points=3, name="ash"), Score(points=7, name="vex"), Score(points=3, name="kit"), Score(points=9, name="bo")]
    stdout.print([score.name for score in sorted(scores)])
    empty: list[Score] = []
    stdout.print(len(sorted(empty)), [score.name for score in sorted([Score(points=1, name="one")])])
    later = Uuid.parse("018f2a6e-0000-7000-8000-000000000002") except InvalidValue(): Uuid()
    first = Uuid.parse("018f2a6e-0000-7000-8000-000000000001") except InvalidValue(): Uuid()
    stdout.print(sorted([later, first]) == [first, later])
"#,
    )
}

/// Tuples holding a type with its own `<` order item by item through it: `<`, `>`, `<=` and `>=`,
/// with the type first, in the middle, and beside a text in a block; sorted, as a list of them is
/// by the merge sort written in Fennec; `min` and `max` of a list of them and of several given,
/// one tuple inside another; a `PriorityQueue` with such a type for its priority; and `max` and
/// `min` of tuples holding such a type and a list, which the backend refused.
/// Each checked, and stopped the build: "it uses `<` in a way that isn't lowered yet" (#2922).
/// It prints what the reference evaluator prints, with nothing left.
#[test]
fn tuples_holding_a_types_own_order_are_ordered_by_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = ("tuples_by_own_order", TUPLES_BY_OWN_ORDER);
    let wanted = "True False False True False False False True\nTrue False False\n[\"a\", \"b\", \"c\"] 3\na c 5 1 7\ny x\nold mid new None\n[1] [2]\n";
    prints_in_both_builds(name, source, wanted)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

const TUPLES_BY_OWN_ORDER: &str = r#"from std.collections import PriorityQueue

struct Version:
    major: int
    minor: int

    def <(self, other: Version) -> bool:
        return (self.major, self.minor) < (other.major, other.minor)

def main(stdout: Stdout):
    old = (Version(major=1, minor=0), 5)
    new = (Version(major=2, minor=0), 1)
    same = (Version(major=1, minor=0), 7)
    stdout.print(
        old < new,
        new < old,
        old > new,
        old <= same,
        same <= old,
        old >= same,
        old < old,
        old <= old,
    )
    named = ("b", Version(major=1, minor=2), "a title long enough to need a block of its own")
    other = (
        "b",
        Version(major=1, minor=2),
        "a title long enough to need a block of its own, and more",
    )
    stdout.print(named < other, other < named, named >= other)
    versions = [
        (Version(major=3, minor=1), "c"),
        (Version(major=1, minor=9), "a"),
        (Version(major=1, minor=9), "b"),
    ]
    stdout.print([name for _, name in sorted(versions)], sorted(versions)[2][0].major)
    stdout.print(
        min(versions)[1],
        max(versions)[1],
        min(old, new)[1],
        max(old, new, same)[1],
        max(same, old)[1],
    )
    nested = [((Version(major=1, minor=0), 2), "x"), ((Version(major=1, minor=0), 1), "y")]
    stdout.print(min(nested)[1], max(nested)[1])
    mut queue = PriorityQueue[str, Version]()
    queue.push("new", priority=Version(major=2, minor=0))
    queue.push("old", priority=Version(major=1, minor=0))
    queue.push("mid", priority=Version(major=1, minor=5))
    stdout.print(queue.pop(), queue.pop(), queue.pop(), queue.pop())
    held = [
        (Version(major=1, minor=0), [2, 1]),
        (Version(major=2, minor=0), [1]),
        (Version(major=1, minor=0), [2]),
    ]
    stdout.print(max(held)[1], min(held)[1])
"#;

/// Lists holding a type with its own `<` order item by item through it, as tuples do: the first
/// items where one is less than the other settle it, through that `<`, and otherwise the shorter
/// comes first. `<`, `>`, `<=` and `>=`, empty lists, a tuple holding such a list, lists of lists
/// and lists of tuples, and `max` and `min` of two. Each checked, and stopped the build: "it uses
/// `<` in a way that isn't lowered yet". It prints what was pinned, with nothing left.
#[test]
fn lists_holding_a_types_own_order_are_ordered_by_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = ("lists_by_own_order", LISTS_BY_OWN_ORDER);
    let wanted = "False True False True True True\nTrue False True False\nFalse False True\n1 3\n";
    prints_in_both_builds(name, source, wanted)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

const LISTS_BY_OWN_ORDER: &str = r#"struct Money:
    cents: int

    # Larger amounts first, so a list ordered by this differs from one ordered by `cents`.
    def <(self, other: Money) -> bool:
        return self.cents > other.cents

def main(stdout: Stdout):
    low = [Money(cents=1), Money(cents=5)]
    high = [Money(cents=3)]
    stdout.print(low < high, high < low, low <= high, low > high, low >= low, low <= low)
    shorter = [Money(cents=1)]
    longer = [Money(cents=1), Money(cents=0)]
    stdout.print(
        shorter < longer,
        longer < shorter,
        list[Money]() < shorter,
        list[Money]() < list[Money](),
    )
    pairs = [(1, [Money(cents=2)]), (1, [Money(cents=4)])]
    stdout.print(
        pairs[0] < pairs[1],
        [[Money(cents=1)]] < [[Money(cents=2)]],
        [(Money(cents=2), "a")] < [(Money(cents=2), "b")],
    )
    stdout.print(max(low, high)[0].cents, min(low, high)[0].cents)
"#;

/// `max` and `min` of lists, several given and a list of them, order them as `<` does: by their
/// first items that differ, then their lengths, and a list of lists the same way. Each checked,
/// and stopped the build: "it calls `max` on a List(Int), which the compiler can't build yet".
#[test]
fn max_and_min_order_lists_as_less_than_does() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = (
        "max_min_of_lists",
        r#"def main(stdout: Stdout):
    stdout.print(max([1, 2], [1, 3]), min([1, 2], [1, 2, 0]))
    rows = [[3, 1], [3], [2, 9, 9], [3, 1, 0]]
    stdout.print(max(rows), min(rows))
    nested = [[[1], [2]], [[1], [1, 5]]]
    stdout.print(max(nested), min(nested))
    words = [["b"], ["a", "a title long enough to need a block of its own"]]
    stdout.print(max(words), min(words)[0])
"#,
    );
    let wanted = "[1, 3] [1, 2]\n[3, 1, 0] [2, 9, 9]\n[[1], [2]] [[1], [1, 5]]\n[\"b\"] a\n";
    prints_in_both_builds(name, source, wanted)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

/// `max(low, high)` of a type with an `iter` of its own compares the two. The first was gone through
/// as a list, and the build stopped: "it calls `min` on a list and a struct".
#[test]
fn max_and_min_compare_values_that_have_an_iter() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"struct Deck:
    cards: list[int]

    def <(self, other: Deck) -> bool:
        return sum(self.cards) < sum(other.cards)

    def iter(self) -> Iterator[int]:
        for card in self.cards: yield card

def main(stdout: Stdout):
    low = Deck([9, 1])
    high = Deck([4, 4, 4])
    stdout.print(min(low, high).cards, max(low, high).cards, min(high, low, Deck([2])).cards)
    stdout.print(min(low), max(high), max([low, high]).cards, [deck.cards for deck in sorted([high, low])])
";
    let wanted = "[9, 1] [4, 4, 4] [2]\n1 4 [4, 4, 4] [[9, 1], [4, 4, 4]]\n";
    prints_holding_nothing("max_of_decks", source, wanted)
}

/// `max` and `min` of bytes, several given and a list of them, order them as `<` does, byte by
/// byte and then by length. Each checked, and stopped the build: "it calls `max` on a Bytes,
/// which the compiler can't build yet".
#[test]
fn max_and_min_order_bytes_as_less_than_does() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = (
        "max_min_of_bytes",
        r#"def main(stdout: Stdout):
    stdout.print(max("ab".encode(), "cd".encode()), min("ab".encode(), "a".encode()))
    parts = ["z".encode(), "ab".encode(), "b".encode()]
    stdout.print(max(parts), min(parts))
"#,
    );
    let wanted = "bytes([99, 100]) bytes([97])\nbytes([122]) bytes([97, 98])\n";
    prints_in_both_builds(name, source, wanted)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

/// Tuples holding lists order item by item, each list as `<` orders lists: `<`, `>`, `<=` and
/// `>=`, `max` and `min` of several given and of a list of them, and a tuple inside one. Each
/// checked, and stopped the build: "it orders a struct holding a List(Int), which the compiler
/// can't build yet".
#[test]
fn tuples_holding_lists_order_by_them() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = (
        "tuples_holding_lists_ordered",
        r#"def main(stdout: Stdout):
    first = ([1, 2], 5)
    second = ([1, 3], 0)
    stdout.print(first < second, first > second, first <= first, second >= first)
    stdout.print(max(first, second), min([first, second]))
    pairs = [("x", [2.5]), ("x", [1.0, 3.0])]
    stdout.print(max(pairs), min(pairs))
    deep = ((1, ["b"]), (1, ["a", "c"]))
    stdout.print(deep[0] > deep[1])
"#,
    );
    let wanted = "True False True True\n([1, 3], 0) ([1, 2], 5)\n(\"x\", [2.5]) (\"x\", [1.0, 3.0])\nTrue\n";
    prints_in_both_builds(name, source, wanted)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

/// Shifts, `~`, sorting a list where it is, a `match` on a bool and `random_choice`.
#[test]
fn bits_sorts_and_choices_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "bits_sorts_and_choices",
        r#"from std.random import Random

def name(flag: bool) -> str:
    match flag:
        case True:
            return "yes"
        case False:
            return "no"

struct Bag:
    numbers: list[int]

def main(stdout: Stdout):
    for count in [0, 1, 63]:
        stdout.print(1 << count, -8 >> count, 255 >> count, ~count)
    mut items = [3, 1, 2]
    shared = items
    items.sort()
    stdout.print(items, shared)
    items.sort(key=n => -n)
    stdout.print(items, shared)
    mut words = ["pear", "fig", "a word long enough to be held in a block"]
    words.sort(key=word => len(word))
    stdout.print(words)
    words.sort()
    stdout.print(words)
    mut bag = Bag(numbers=[2, 1])
    bag.numbers.sort()
    stdout.print(bag)
    stdout.print(name(True), name(False))
    mut random = Random(7)
    stdout.print(random.choice([1, 2, 3, 4]), random.choice(["a", "b", "a string long enough to be a block"]), random.choice([1.5, 2.5]))
    stdout.print(random.choice([(1, "one"), (2, "two")]))
"#,
    )
}

#[test]
fn lists_keep_value_semantics_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "sharing",
        r"def changed(items: list[int]) -> list[int]:
    mut copy = items
    copy[0] = 99
    return copy

def grown(ref items: list[int]):
    items.append(7)
    items[0] = 5

def same(items: list[int]) -> list[int]:
    return items

def show(items: list[int], stdout: Stdout):
    mut at = 0
    while at < len(items):
        stdout.print(items[at])
        at += 1

def main(stdout: Stdout):
    a = [1, 2, 3]
    b = changed(a)
    show(a, stdout)
    show(b, stdout)
    mut c = [10, 20]
    d = c
    c[1] = 21
    c.append(30)
    show(c, stdout)
    show(d, stdout)
    mut e = [1]
    f = e
    grown(ref e)
    show(e, stdout)
    show(f, stdout)
    mut g = same(c)
    g[0] = -1
    show(c, stdout)
    show(g, stdout)
    stdout.print(c[-1], c[-3], [i * i for i in range(4)][2])
    mut h = [1, 2]
    for _ in range(3):
        k = h
        h.append(len(k))
        stdout.print(len(k), len(h))
",
    )
}

/// Fixed-size arrays: a copy is a copy of every item, changing an item or what it holds changes
/// only that copy, and items are read and written by position, from the end too. Strings, lists,
/// structs and optionals as items; an array in a struct, in a list and in an array; one passed by
/// `ref`, looped over by `ref`, compared, searched and made a list.
const ARRAYS: &str = r#"struct Named:
    label = ""
    tags: array[str, 3] = ["a", "b", "c"]
    lists: array[list[int], 2] = [[], [1]]

struct Holder:
    slots: array[dict[str, int], 2] = [{}, {}]

def make(first: str) -> array[str, 3]:
    return [first, first + "!", first + "?"]

def bump(ref values: array[float, 4]):
    for ref value in values:
        value += 0.5

def grow(ref items: list[int]):
    items.append(9)

def main(stdout: Stdout):
    mut words = make("hi")
    copied = words
    words[0] = "changed"
    words[-1] = "last"
    stdout.print(words, copied, words == copied, "hi!" in words, "nope" not in words, len(words))
    stdout.print(f"{words} and {copied[1]}", str(copied))

    mut floats = array[float, 4]()
    bump(ref floats)
    floats[2] = 3.25
    stdout.print(floats, sum(floats), max(floats), sorted(floats), list(floats) + [1.0])

    mut named = Named(label="x")
    other = named
    named.tags[1] += "x"
    named.lists[0].append(5)
    grow(ref named.lists[1])
    stdout.print(named, other)

    mut items = [Named(label="one"), Named(label="two")]
    more = items
    items[1].tags[0] = "zero"
    stdout.print(items[1].tags, more[1].tags)

    mut grid = array[array[int, 3], 2]()
    mut row = grid[1]
    row[2] = 7
    grid[1] = row
    grid[0][1] = 4
    stdout.print(grid, [sum(each) for each in grid])

    mut holder = Holder()
    kept = holder
    holder.slots[1]["k"] = 3
    stdout.print(holder.slots, kept.slots)

    mut maybe: array[str?, 3] = [None, "a", None]
    before = maybe
    maybe[1] = "there"
    stdout.print(maybe, before, maybe[0] is None)

    mut texts: array[str, 2] = ["p", "q"]
    keep = texts
    for ref text in texts:
        text += "!"
    stdout.print(texts, keep)
"#;

#[test]
fn arrays_keep_value_semantics_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("arrays", ARRAYS)
}

/// An array too big to keep in place is held as a list, which nothing in the program can tell:
/// here one of ints, one of strings and one in a struct. One just small enough is in place.
#[test]
fn a_big_array_behaves_as_a_small_one() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "big_arrays",
        "struct Big:
    values = array[int, 10000]()

def fill(ref values: array[int, 10000]):
    for index in range(10000):
        values[index] = index * 3

def main(stdout: Stdout):
    mut big = array[int, 10000]()
    fill(ref big)
    copy = big
    big[0] = -1
    big[-1] = 99
    stdout.print(sum(big), sum(copy), len(big), big[9998], copy[0], big == copy)
    mut holder = Big()
    holder.values[5] = 5
    stdout.print(sum(holder.values), holder.values[5], holder.values[6])
    names = array[str, 5000]()
    mut more = names
    more[4999] = \"end\"
    stdout.print(names[4999] == \"\", more[-1])
    mut in_place = array[int, 8192]()
    in_place[8191] = 1
    mut other = in_place
    other[0] = 2
    stdout.print(sum(in_place), sum(other), in_place == other)
",
    )
}

/// Changing an item in place is only safe once the list is alone: another copy of the list
/// mustn't see it, however the item's own count reads.
#[test]
fn changing_an_item_doesnt_show_through_a_copy() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "items",
        r"struct Packet:
    id: int
    data: list[int]

struct Holder:
    packets: list[Packet]

def bump(ref holder: Holder, at: int):
    holder.packets[at].id = holder.packets[at].id + 1
    holder.packets[at].data[0] = 50

def main(stdout: Stdout):
    a = Packet(id=1, data=[1, 2])
    mut one = [a, Packet(id=2, data=[3])]
    two = one
    one[0].id = 10
    stdout.print(one[0].id, two[0].id, a.id)
    mut holder = Holder(packets=one)
    keep = holder
    bump(ref holder, 1)
    stdout.print(holder.packets[1].id, keep.packets[1].id, one[1].id, two[1].id)
    stdout.print(holder.packets[1].data[0], keep.packets[1].data[0], two[1].data[0])
    mut list_only = two
    shown = list_only[0]
    list_only[0].id = 77
    stdout.print(shown.id, list_only[0].id, two[0].id)
    holder.packets.append(a)
    holder.packets[2].id = 5
    stdout.print(len(holder.packets), len(keep.packets), holder.packets[2].id, a.id)
    mut kept = holder
    copied = kept
    kept.packets.append(a)
    stdout.print(len(kept.packets), len(copied.packets))
    mut nested = kept
    other = nested
    nested.packets[0].data[1] = 123
    stdout.print(nested.packets[0].data[1], other.packets[0].data[1], kept.packets[0].data[1])
    mut walked = [1, 2, 3]
    before = walked
    for ref item in walked:
        item = item * 2
    stdout.print(walked[0], walked[2], before[0], before[2])
    mut grows = [1, 2]
    grows_before = grows
    for item in grows_before:
        grows[0] = item + 10
        grows[1] = 40
    stdout.print(grows[0], grows[1])
    mut points = [Packet(id=1, data=[1]), Packet(id=2, data=[2])]
    seen = points
    for ref point in points:
        point.id = point.id + 1
    stdout.print(points[0].id, points[1].id, seen[0].id, seen[1].id)
",
    )
}

/// The same through a copy of something holding the dict or list: a struct's dict field, a dict of
/// dicts, a list of dicts and a dict of lists. A list's item holding a list is made alone, as a list
/// item is, before it's taken out; it wasn't, which let go of the other list's.
#[test]
fn nested_items_changed_through_a_copy_leave_the_original_be() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let expected = "60 30\n20 50\nUnit(hp=1, tags=[1, 2, 3]) Unit(hp=2, tags=[4, 5]) Unit(hp=3, tags=[6]) Unit(hp=4, tags=[7, 8, 9, 10])\n";
    for how in [&[][..], &["--release"][..]] {
        let (out, err, code) = both_built_unpinned("nested_through_copy", NESTED_THROUGH_COPY, how)?;
        assert_eq!((out.as_str(), code), (expected, Some(0)), "{how:?}: {err}");
    }
    Ok(())
}

const NESTED_THROUGH_COPY: &str = r#"struct Unit:
    hp: int
    tags: list[int]

struct Box:
    units: dict[str, Unit]
    n: int

def in_field(given: Box, at: int) -> int:
    mut b = given
    b.units["a"].tags.append(at)
    b.units["a"].hp += 1
    return len(b.units["a"].tags) + b.units["a"].hp

def in_dicts(given: dict[str, dict[str, Unit]], at: int) -> int:
    mut dd = given
    dd["x"]["a"].tags.append(at)
    return len(dd["x"]["a"].tags)

def in_list_of_dicts(given: list[dict[str, Unit]], at: int) -> int:
    mut xs = given
    xs[0]["a"].tags.append(at)
    return len(xs[0]["a"].tags)

def in_dict_of_lists(given: dict[str, list[Unit]], at: int) -> int:
    mut d = given
    d["a"][0].tags.append(at)
    return len(d["a"][0].tags)

def main(stdout: Stdout):
    boxed = Box(units={"a": Unit(1, [1, 2, 3])}, n=0)
    dicts = {"x": {"a": Unit(2, [4, 5])}}
    lists_of = [{"a": Unit(3, [6])}]
    of_lists = {"a": [Unit(4, [7, 8, 9, 10])]}
    stdout.print(sum(in_field(boxed, x) for x in range(10)), sum(in_dicts(dicts, x) for x in range(10)))
    stdout.print(sum(in_list_of_dicts(lists_of, x) for x in range(10)), sum(in_dict_of_lists(of_lists, x) for x in range(10)))
    stdout.print(boxed.units["a"], dicts["x"]["a"], lists_of[0]["a"], of_lists["a"][0])
"#;

/// Closures kept where the runtime reads them, as a list's items and in a generator's block, come
/// out as pinned: appended, read in a loop and by index, shared by a copy of the list, popped,
/// replaced, and captured by a generator that calls one. A list of closures and a generator keeping
/// one once didn't build natively, as the runtime couldn't hold them.
#[test]
fn closures_kept_in_lists_and_generators_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "closures_kept",
        r#"def add(x: int) -> int:
    return x + 1

def mul(x: int) -> int:
    return x * 2

def made(k: int) -> (int) -> int:
    def plus(x: int) -> int:
        return x + k
    return plus

def counted(word: str) -> Iterator[int]:
    def size(x: int) -> int:
        return x + len(word)
    for n in range(3):
        yield size(n)

def apply_each(change: (int) -> int, limit: int) -> Iterator[int]:
    for n in range(limit):
        yield change(n)

def main(stdout: Stdout):
    mut fs: list[(int) -> int] = []
    fs.append(add)
    fs.append(mul)
    name = "a string long enough to live in a block"
    def named(x: int) -> int:
        return x + len(name)
    fs.append(named)
    for k in range(3):
        fs.append(made(k))
    for f in fs:
        stdout.print(f(3))
    stdout.print(fs[2](0), len(fs))
    copied = fs
    fs.append(add)
    stdout.print(len(copied), len(fs))
    last = fs.pop()
    if last is not None:
        stdout.print(last(10))
    fs[0] = mul
    stdout.print(fs[0](5), copied[0](5))
    stdout.print(list(counted("xy")))
    held = apply_each(named, limit=3)
    stdout.print("made")
    stdout.print(list(held))
"#,
    )
}

/// A function named alone in a list or a dict keeps that function's own type, where two or more
/// join into a function type. It's called through what it's taken from, as `alone[0](7)` and
/// `named["double"](4)`, held as a closure of its arrow's type. Native code refused the call,
/// and then the dict.
#[test]
fn a_named_function_taken_from_a_list_or_a_dict_is_called() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "named_functions_held",
        r#"def doubled(x: int) -> int:
    return x * 2

def main(stdout: Stdout):
    alone = [doubled]
    stdout.print(alone[0](7))
    named = {"double": doubled}
    stdout.print(named["double"](4))
    mut total = 0
    for at in range(3):
        total += alone[0](at)
    stdout.print(total)
"#,
        "14\n8\n6\n",
    )
}

/// Functions of one type written side by side in a list or a dict, under that type or not, with an
/// arrow among them, build and are called by index and key. They were refused, as mixing.
#[test]
fn functions_of_one_type_written_in_a_list_or_dict_build_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "functions_side_by_side",
        r#"def doubled(number: int) -> int:
    return number * 2

def tripled(number: int) -> int:
    return number * 3

def main(stdout: Stdout):
    steps: list[(int) -> int] = [doubled, tripled]
    plain = [doubled, tripled]
    named: dict[str, (int) -> int] = {"double": doubled, "triple": tripled}
    loose = {"double": doubled, "triple": tripled}
    mixed: list[(int) -> int] = [doubled, (number) => number + 1]
    for step in steps:
        stdout.print(step(5))
    stdout.print(plain[1](2), named["double"](3), loose["triple"](4), mixed[1](1))
"#,
        "10\n15\n6 6 12 2\n",
    )
}

/// `list`, `sorted`, `set`, `min` and `max` of a type with an `iter` of its own take what it
/// gives, as a `for` loop does: the program's own type, and the standard library's, which write
/// themselves with `list(self)`.
#[test]
fn what_takes_every_item_takes_a_types_own_iter_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "own_iter_items",
        r"from std.collections import Deque, SortedSet

struct Countdown:
    start: int

    def iter(self) -> Iterator[int]:
        mut at = self.start
        while at > 0:
            yield at
            at -= 1

def main(stdout: Stdout):
    down = Countdown(start=4)
    stdout.print(list(down), sorted(down), set(down) == {1, 2, 3, 4}, min(down), max(down))
    stdout.print(list(Countdown(start=0)), str(Deque.of([1, 2, 3])), str(SortedSet.of([3, 1, 2])))
",
    )
}

/// A loop over a list read out of a variable's field, a field two deep, a list's item or a dict's
/// value, with the variable given anew in the loop, walks the list it was given to the end. The
/// list was borrowed from the variable, and the copy the loop walks stood for it without an owner,
/// so giving the variable anew let go of the list while the loop still read it: a read of freed
/// memory, which a plain runtime's table hid, and in two of these a segmentation fault (#2763). It
/// prints what the reference evaluator prints, in a dev build, a release one and one checking
/// proofs, with nothing left; CI's sanitizer job runs it against the instrumented runtime too.
#[test]
fn a_loop_walks_the_list_it_was_given_when_its_variable_is_given_anew() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) =
        ("loop_over_a_place_given_anew", include_str!("../fixtures/loop_over_a_place_given_anew.fen"));
    prints_built_checking_proofs_too(
        name,
        source,
        include_str!("../fixtures/loop_over_a_place_given_anew.out"),
    )?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

#[test]
fn what_a_field_or_an_items_field_holds_changes_without_being_copied() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let counts = counts_of(
        "field",
        "struct Counter:\n    counts: dict[int, int]\n\n    def bump(ref self, key: int):\n        self.counts[key] = (self.counts.get(key) else 0) + 1\n\ndef main(stdout: Stdout):\n    mut counter = Counter(counts={})\n    for i in range(1000):\n        counter.bump(i % 64)\n    stdout.print(counter.counts[0])\n",
    )?;
    assert!(counts.starts_with("copies 0 "), "{counts}");
    let counts = counts_of(
        "items",
        "struct Var:\n    value: int\n    links: list[int]\n\nstruct Holder:\n    vars: list[Var]\n\n    def add(ref self, value: int):\n        self.vars.append(Var(value=value, links=[]))\n\n    def link(ref self, at: int, other: int):\n        self.vars[at].links.append(other)\n\ndef main(stdout: Stdout):\n    mut holder = Holder(vars=[])\n    for i in range(100):\n        holder.add(i)\n    for i in range(1000):\n        holder.link(i % 100, other=i)\n    stdout.print(len(holder.vars[5].links))\n",
    )?;
    assert!(counts.starts_with("copies 0 "), "{counts}");
    // A method written in Fennec changing a field: `self.inner.add(x)` and std's `extend`.
    let counts = counts_of(
        "methods",
        "struct Inner:\n    items: list[int]\n\n    def add(ref self, item: int):\n        self.items.append(item)\n\nstruct Outer:\n    inner: Inner\n    items: list[int]\n\n    def push(ref self, item: int):\n        self.inner.add(item)\n\n    def grow(ref self, more: list[int]):\n        self.items.extend(more)\n\ndef main(stdout: Stdout):\n    mut outer = Outer(inner=Inner(items=[]), items=[])\n    for i in range(100):\n        outer.push(i)\n    for i in range(100):\n        outer.grow([i])\n    stdout.print(len(outer.inner.items), len(outer.items))\n",
    )?;
    assert!(counts.starts_with("copies 0 "), "{counts}");
    Ok(())
}

/// `for ref` over a list further in than a field of a name: a dict's, a list's, an item's field, one
/// inside an optional and one two fields deep, left early or not, and one in another.
const LOOPED_WHERE_IT_IS: &str = r#"struct Shelf:
    marks: list[int]
    names: list[str]

struct Room:
    rows: dict[str, list[int]]
    nest: list[list[int]]
    shelves: list[Shelf]
    spare: list[Shelf]?
    by: int

    def step(ref self, at: int) -> int:
        for ref cell in self.rows["a"]:
            cell += self.by
            if cell % 7 == 0:
                break
        for i, ref cell in enumerate(self.nest[at % 2]):
            cell += i
        for ref shelf in self.shelves:
            for ref mark in shelf.marks:
                mark += at
            shelf.names.append("n")
        if self.spare is not None:
            for ref name in self.spare[-1].names:
                name += "!"
        for ref mark in self.shelves[0].marks:
            mark -= 1
            if mark > 100:
                return mark
        return 0

def main(stdout: Stdout):
    mut room = Room({"a": [1, 2]}, [[1, 2], [3]], [Shelf([1, 2], ["x"])], [Shelf([], ["spare"])], 2)
    mut total = 0
    for at in range(30):
        total += room.step(at)
KEPT    stdout.print(room.rows, room.nest, room.shelves[0].marks, room.spare, total)
"#;

#[test]
fn a_for_ref_over_a_list_further_in_changes_it_where_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let alone = LOOPED_WHERE_IT_IS.replace("KEPT", "");
    let counts = counts_of("looped_where_it_is", &alone)?;
    assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{counts}");
    // What another name holds stays as it was.
    let kept = LOOPED_WHERE_IT_IS
        .replace(
            "    mut total = 0\n",
            "    mut total = 0\n    first = room\n    mut row = room.rows[\"a\"]\n",
        )
        .replace(
            "KEPT",
            "        if at == 9:\n            row = room.rows[\"a\"]\n    stdout.print(first, row)\n",
        );
    prints_built_checking_proofs_too(
        "looped_where_it_is_kept",
        &kept,
        r#"Room(rows={"a": [1, 2]}, nest=[[1, 2], [3]], shelves=[Shelf(marks=[1, 2], names=["x"])], spare=[Shelf(marks=[], names=["spare"])], by=2) [21, 18]
{"a": [61, 54]} [[1, 17], [3]] [406, 422] [Shelf(marks=[], names=["spare!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!"])] 3605
"#,
    )
}

/// A copy that's the last thing done with its source takes the source's owner over, so a
/// list made by a comprehension and then changed isn't copied. A source read again still
/// keeps its own value.
#[test]
fn the_last_copy_of_a_list_takes_it_over() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let counts = counts_of(
        "last_copy",
        "def main(stdout: Stdout):\n    mut marks = [0 for _ in range(1000)]\n    for i in range(1000):\n        marks[i] = i\n    stdout.print(marks[999])\n",
    )?;
    assert!(counts.starts_with("copies 0 "), "{counts}");
    same_as_pinned(
        "copies_kept",
        "def main(stdout: Stdout):\n    mut a = [1, 2, 3]\n    mut b = a\n    b[0] = 9\n    stdout.print(a, b)\n    mut c = [0 for _ in range(3)]\n    d = c\n    c[1] = 5\n    stdout.print(c, d)\n    mut keep: list[list[int]] = []\n    for i in range(3):\n        row = [i, i]\n        mut held = row\n        held[0] = 7\n        keep.append(held)\n        keep.append(row)\n    stdout.print(keep)\n",
    )
}

/// A list parameter whose length nothing in its function changes has its length read at the
/// start, and every check against it uses that, so LLVM can check an index that doesn't change in
/// a loop once: read after a `continue`, stored into through `ref`, counted from the end, and
/// measured with `len` (`kept_lengths`). Lists given by `ref` and changed in the loop that reads
/// them, every way a function can change a list's length, keep nothing (`kept_lengths_changed`).
/// Dev and release, plain and checking proofs, which check each kept length against the list's
/// own, each prints what the reference evaluator prints.
#[test]
fn a_kept_length_is_the_lists_own_however_the_list_is_used() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let programs = [
        (
            "kept_lengths",
            include_str!("../fixtures/kept_lengths.fen"),
            include_str!("../fixtures/kept_lengths.out"),
        ),
        (
            "kept_lengths_changed",
            include_str!("../fixtures/kept_lengths_changed.fen"),
            include_str!("../fixtures/kept_lengths_changed.out"),
        ),
    ];
    for ((name, source, wanted), proofs) in
        programs.iter().flat_map(|program| [(program, "0"), (program, "1")])
    {
        for how in [&[][..], &["--release"][..]] {
            let dir = folder(name)?;
            let (program, executable) = (dir.join(format!("{name}.fen")), dir.join(name));
            std::fs::write(&program, source)?;
            let built = crate::executables::fennec_command()
                .arg("build")
                .args(how)
                .arg(&program)
                .arg("-o")
                .arg(&executable)
                .env("FENNEC_HOME", &dir)
                .env("FENNEC_CHECK_PROOFS", proofs)
                .output_before(FENNEC_DEADLINE)?;
            assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
            let ran = Command::new(&executable).output_within()?;
            std::fs::remove_dir_all(&dir)?;
            assert_eq!(
                String::from_utf8_lossy(&ran.stdout),
                *wanted,
                "{name} {how:?}, proofs {proofs}: {}",
                String::from_utf8_lossy(&ran.stderr)
            );
        }
    }
    Ok(())
}

/// An index checked once stays inside its list until something shortens or replaces the
/// list, or writes the index: a pop, a method popping or replacing a field, a new list, and
/// negative indexes are each checked again, and the last read fails.
#[test]
fn an_index_is_checked_again_once_its_list_changes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"struct Bag:
    items: list[int]

    def drop_last(ref self):
        _ = self.items.pop()

    def swap_in(ref self):
        self.items = [7]

def main(stdout: Stdout):
    mut xs = [1, 2, 3]
    mut at = -1
    stdout.print(xs[at], xs[at])
    _ = xs.pop()
    stdout.print(xs[at])
    mut bag = Bag(items=[1, 2, 3])
    at = 2
    stdout.print(bag.items[at])
    bag.items[at] = 9
    bag.swap_in()
    at = 0
    stdout.print(bag.items[at])
    bag.items = [4, 5, 6]
    at = 2
    stdout.print(bag.items[at])
    bag.drop_last()
    stdout.print(bag.items[at])
";
    for (name, how) in [("range", &[][..]), ("range_release", &["--release"][..])] {
        let (ours, wanted) = both_built(name, source, how)?;
        assert_eq!(ours, wanted);
    }
    Ok(())
}

/// A `list[str]` given by `ref` to a function that only adds to it stays a list when the function
/// giving it keeps none of its own lists as strings: one made by `split`, one it was given and
/// hands on, and a field. Each such function counts for what it gives, even with nothing of its
/// own left kept after the first round (#422).
#[test]
fn a_list_given_from_a_function_keeping_none_stays_a_list() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Sheet:
    cells: list[str]

def put(ref out: list[str], piece: str):
    out.append(piece)

def put_on(ref out: list[str], piece: str):
    out.append(piece)

def put_in(ref out: list[str], piece: str):
    out.append(piece)

# Its list is made by `split`, so nothing here is kept as a string.
def split_and_put(line: str) -> list[str]:
    mut cells = line.split(",")
    put(ref cells, "c")
    return cells

# It only hands on the list it was given.
def handed_on(ref out: list[str]):
    put_on(ref out, "c")
    put_on(ref out, "d")

# It gives a field.
def put_in_sheet(ref sheet: Sheet):
    put_in(ref sheet.cells, "c")

def main(stdout: Stdout):
    stdout.print(split_and_put("a,b"))
    mut given = ["a", "b"]
    handed_on(ref given)
    stdout.print(given)
    mut sheet = Sheet(cells=["a"])
    put_in_sheet(ref sheet)
    stdout.print(sheet.cells)
"#;
    for (name, how) in [("pieces_given", &[][..]), ("pieces_given_release", &["--release"][..])] {
        let (ours, wanted) = both_built(name, source, how)?;
        assert_eq!(ours, wanted);
    }
    Ok(())
}

/// A list of a union's values, whose members are generic or tuples, prints each value as itself,
/// from a literal or from fields, in `print` and in an f-string.
#[test]
fn lists_of_unions_with_generic_members_print_their_values() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "union_lists",
        r#"struct Box[T]:
    value: T

def main(stdout: Stdout):
    words: Box[list[int] | str] = Box(value="kit")
    lists: Box[list[int] | str] = Box(value=[1, 2])
    stdout.print([words.value, lists.value])
    stdout.print(f"{[words.value, lists.value]}")
    both: list[list[int] | str] = ["a", [3]]
    stdout.print(both)
    pairs: list[(int, str) | bool] = [(1, "one"), True]
    stdout.print(pairs)
"#,
    )
}

/// `list.insert` at the front, the middle and the end, of numbers and of strings, then past the
/// end, which fails.
#[test]
fn a_list_insert_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "list_insert",
        "def main(stdout: Stdout):\n    mut ns = [2, 4]\n    ns.insert(0, 1)\n    ns.insert(2, 3)\n    ns.insert(4, 5)\n    mut words = [\"b\"]\n    words.insert(0, \"a\")\n    words.insert(2, \"c\")\n    stdout.print(ns, words)\n",
    )?;
    same_as_pinned(
        "list_insert_past",
        "def main(stdout: Stdout):\n    mut ns = [1]\n    ns.insert(3, 2)\n    stdout.print(ns)\n",
    )
}

/// `list.insert` counts a negative place from the end, as `[]`, `get`, `pop(at)` and `swap` do: `-1` goes before the last item. One before the front still fails, saying the
/// place it was asked for (#2825). The oracle runs it the same, in
/// `programs.rs`'s `a_negative_insert_counts_from_the_end`.
#[test]
fn a_negative_insert_counts_from_the_end() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for how in [&[][..], &["--release"][..]] {
        let (out, err, code) = both_built_unpinned("insert_from_end", INSERT_FROM_END, how)?;
        assert_eq!(
            (out.as_str(), code),
            ("[1, 2, 3, 4, 5] [\"a\", \"b\", \"c\", \"d\"]\n", Some(1)),
            "{how:?}: {err}"
        );
        assert!(err.contains("can't insert at -7 in a list of length 5"), "{how:?}: {err}");
    }
    Ok(())
}

const INSERT_FROM_END: &str = r#"def main(stdout: Stdout):
    mut ns = [2, 4]
    ns.insert(-1, 3)
    ns.insert(-3, 1)
    ns.insert(len(ns), 5)
    mut words = ["b", "d"]
    words.insert(-1, "c")
    words.insert(-3, "a")
    stdout.print(ns, words)
    ns.insert(-7, 0)
    stdout.print(ns)
"#;

/// `in`, `index` and `remove` on a list of strings find an item by its text, held in its header or
/// in a block, with nothing made to compare: empty, 8, 23 and 24 bytes, long, and past ASCII.
#[test]
fn a_list_of_strings_finds_its_items_by_text_however_held() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "string_list_in",
        include_str!("../fixtures/string_list_in.fen"),
        "True True 0 False\nTrue True 1 False\nTrue True 2 False\nTrue True 3 False\nTrue True 4 False\n\
         True True 5 False\nTrue True 6 False\nFalse False False False\n5 False False True\n",
    )
}

/// A tuple of plainer items written or kept where one with optional items goes, as
/// `(1, Parcel(name="x"))` where `(int, Parcel?)` goes: alone, in a list, in a list in a dict's
/// value, in a list of lists, and a tuple kept in a name first. Each item becomes the optional it
/// goes to, in both builds, with nothing left held.
#[test]
fn a_tuple_widens_to_its_optional_items_wherever_it_goes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "tuples_widened",
        r#"struct Parcel:
    name: str

def main(stdout: Stdout):
    batch: dict[str, list[(int, Parcel?)]] = {"a": [(1, Parcel(name="x")), (2, None)]}
    pairs: list[(int, Parcel?)] = [(3, Parcel(name="y"))]
    one: (int, Parcel?) = (4, Parcel(name="z"))
    nested: list[list[(str, int?)]] = [[("a", 1)], [("b", None)]]
    numbers: dict[str, list[int?]] = {"n": [1]}
    kept = (5, Parcel(name="w"))
    widened: (int, Parcel?) = kept
    stdout.print(batch, pairs, one)
    stdout.print(nested, numbers, widened, kept)
    return
"#,
        "{\"a\": [(1, Parcel(name=\"x\")), (2, None)]} [(3, Parcel(name=\"y\"))] (4, Parcel(name=\"z\"))\n\
         [[(\"a\", 1)], [(\"b\", None)]] {\"n\": [1]} (5, Parcel(name=\"w\")) (5, Parcel(name=\"w\"))\n",
    )
}

/// A tuple read as the narrower tuple the checker knows it holds, as a name declared
/// `(int, Shape)` and given `(5, Circle(...))`, read as `(int, Circle)`: each item that's a union
/// read as the member it holds, in a tuple inside one too. It checked and didn't build: "it reads
/// Circle | Square as Circle".
#[test]
fn a_tuple_is_read_as_the_narrower_tuple_it_holds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "tuples_narrowed",
        r#"struct Circle:
    radius: float

struct Square:
    side: float

type Shape = Circle | Square

def main(stdout: Stdout):
    pair: (int, Shape) = (5, Circle(radius=1.0))
    stdout.print(pair, pair[1].radius)
    nested: (int, (str, Shape)) = (1, ("a", Square(side=2.0)))
    stdout.print(nested, nested[1][1].side)
"#,
        "(5, Circle(radius=1.0)) 1.0\n(1, (\"a\", Square(side=2.0))) 2.0\n",
    )
}

/// `items()` and `values()` gone through in order, with slots empty, at the start and the end,
/// and everything an item can be, which the loop walks with no list made.
const WALKING_A_MAP: &str = r#"from std.collections import Table

struct Unit:
    name: str
    tags: list[int]

struct Point:
    x: int
    y: float

def total(numbers: Table[int]) -> int:
    mut sum_of = 0
    for id, number in numbers.items():
        sum_of += number + numbers[id]
    for number in numbers.values():
        sum_of += number
    return sum_of

def named(units: Table[Unit]) -> str:
    mut parts = []
    for id, unit in units.items():
        parts.append(f"{unit.name}:{len(unit.tags)}:{units[id].name}")
    for unit in units.values():
        parts.append(unit.name)
    return ",".join(parts)

def main(stdout: Stdout):
    mut numbers = Table[int]()
    ids = [numbers.add(n) for n in range(8)]
    stdout.print(total(numbers))
    _ = numbers.remove(ids[0])
    _ = numbers.remove(ids[3])
    _ = numbers.remove(ids[4])
    _ = numbers.remove(ids[7])
    stdout.print(total(numbers), len(numbers))
    _ = numbers.add(100)
    stdout.print(total(numbers), len(numbers))

    mut units = Table[Unit]()
    first = units.add(Unit("first", [1]))
    _ = units.add(Unit("second is a much longer name than fits", [2, 3]))
    last = units.add(Unit("é", []))
    stdout.print(named(units))
    _ = units.remove(first)
    _ = units.remove(last)
    stdout.print(named(units))

    mut points = Table[Point]()
    gone = points.add(Point(0, 0.5))
    _ = points.add(Point(1, 1.5))
    _ = points.add(Point(2, 2.5))
    _ = points.remove(gone)
    for id, point in points.items():
        stdout.print(point.x, point.y, points[id].x)

    mut words = Table[str]()
    _ = words.add("a")
    _ = words.add("a word too long to fit in a header")
    for word in words.values():
        stdout.print(word)

    # Nothing in it, then nothing left in it.
    mut empty = Table[int]()
    for id, number in empty.items():
        stdout.print(number)
    only = empty.add(1)
    _ = empty.remove(only)
    for number in empty.values():
        stdout.print(number)
    stdout.print(total(empty))

    # Inside another, and gone through more than once.
    held = [1, 2]
    for round in held:
        for number in numbers.values():
            for other in numbers.values():
                if number == other and round == 2:
                    stdout.print(number)
    pairs = numbers.items()
    for again in range(2):
        for id, number in pairs:
            stdout.print(again, number, numbers[id])
    stdout.print(len(pairs))

    # Changed after it's asked for and before it's gone through, which sees it as it was.
    mut changing = Table[int]()
    kept = [changing.add(n) for n in range(3)]
    before = changing.items()
    _ = changing.remove(kept[1])
    for id, number in before:
        stdout.print(number)
    # Changed between rounds of an outer loop.
    for round in range(3):
        for number in changing.values():
            stdout.print(round, number)
        _ = changing.add(round * 100)
"#;

#[test]
fn walking_a_map_says_what_a_list_of_its_items_would() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned("walking_a_map", WALKING_A_MAP)
}

#[test]
fn walking_a_map_makes_no_list() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "from std.collections import Table\n\ndef main(stdout: Stdout):\n    mut numbers = Table[int]()\n    for n in range(1000):\n        _ = numbers.add(n)\n    mut found = 0\n    for round in range(100):\n        for id, number in numbers.items():\n            found += number\n        for number in numbers.values():\n            found += number\n    stdout.print(found)\n";
    let counts = counts_of("walking_no_list", source)?;
    assert!(count(&counts, "allocations") < Some(40), "{counts}");
    Ok(())
}

/// `items += more` and `data += more` grow a list or bytes where they are, as `+=` on text does,
/// for a local and through a `ref` parameter, and so do `items = items + a + b` and
/// `data = data + more` written out: counted, not timed. Each copied the whole list or bytes into a
/// new block every time, so four times the rounds did sixteen times the work. Only one nothing
/// else holds grows where it is: a copy kept first, or another name for it, keeps what it had, and
/// a list or bytes added to itself doubles, a list of lists too, its items each held twice.
#[test]
fn lists_and_bytes_added_to_grow_where_they_are() -> std::io::Result<()> {
    const PUT: &str = "def put_items(ref out: list[int], more: list[int]):\n    out += more\n\ndef put_bytes(ref out: bytes, more: bytes):\n    out += more\n\n";
    if !ready() {
        return Ok(());
    }
    let counted = |rounds: usize| -> std::io::Result<(u64, u64)> {
        let source = format!(
            "{PUT}def main(stdout: Stdout):\n    items = [7, 8]\n    data = bytes([1, 2, 3])\n    mut listed: list[int] = []\n    mut written = bytes([])\n    mut by_ref: list[int] = []\n    mut bytes_by_ref = bytes([])\n    mut joined: list[int] = []\n    mut joined_bytes = bytes([])\n    for _ in range({rounds}):\n        listed += items\n        written += data\n        put_items(ref by_ref, items)\n        put_bytes(ref bytes_by_ref, data)\n        joined = joined + items + items\n        joined_bytes = joined_bytes + data\n    stdout.print(len(listed), len(written), len(by_ref), len(bytes_by_ref), len(joined), len(joined_bytes))\n    return\n"
        );
        let said = counts_of(&format!("lists_and_bytes_grown_{rounds}"), &source)?;
        let number = |name: &str| count(&said, name).unwrap_or(u64::MAX);
        Ok((number("allocations"), number("allocated_bytes")))
    };
    let (small, small_bytes) = counted(10_000)?;
    let (big, big_bytes) = counted(40_000)?;
    // A handful, whatever the count: each one's few regrowths.
    assert!(small < 200 && big < 200, "{small} and {big} allocations");
    // Four times the rounds, at most about four times the bytes, where copying each time made it
    // sixteen times.
    assert!(big_bytes < small_bytes * 6, "{small_bytes} bytes, then {big_bytes}");
    prints_in_both_builds(
        "lists_and_bytes_grown_kept",
        &format!(
            "{PUT}def main(stdout: Stdout):\n    mut items = [1, 2]\n    kept = items\n    items += [3]\n    put_items(ref items, [4])\n    items += items\n    mut data = bytes([1, 2])\n    kept_data = data\n    data += bytes([3])\n    put_bytes(ref data, bytes([4]))\n    data += data\n    mut empty: list[int] = []\n    empty += []\n    held = items\n    items = items + [5] + [6]\n    held_data = data\n    data = data + bytes([5])\n    stdout.print(items, kept, held, data, kept_data, held_data, empty)\n    mut doubled = [1, 2]\n    doubled = doubled + doubled\n    mut doubled_data = bytes([7])\n    doubled_data = doubled_data + doubled_data\n    mut rows = [[1], [2, 3]]\n    rows_before = rows\n    rows = rows + rows\n    rows[0].append(9)\n    mut alone_rows = [[4], [5]]\n    for _ in range(3):\n        alone_rows = alone_rows + alone_rows\n    stdout.print(doubled, doubled_data, rows, rows_before, len(alone_rows), alone_rows[7])\n    return\n"
        ),
        "[1, 2, 3, 4, 1, 2, 3, 4, 5, 6] [1, 2] [1, 2, 3, 4, 1, 2, 3, 4] bytes([1, 2, 3, 4, 1, 2, 3, 4, 5]) bytes([1, 2]) bytes([1, 2, 3, 4, 1, 2, 3, 4]) []\n[1, 2, 1, 2] bytes([7, 7]) [[1, 9], [2, 3], [1], [2, 3]] [[1], [2, 3]] 16 [5]\n",
    )
}

/// A struct made with a list nothing reads again takes the list's owner over, so the list has
/// one owner and changing it through the struct copies nothing: a list built just for a struct
/// used to be copied, with its items, the first time anything changed it. A list that's read
/// again, made with in a loop, or given to two fields keeps its own owner, so it's copied where
/// it changes, as a copy has to be.
#[test]
fn a_struct_made_with_a_list_built_for_it_takes_it_over() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("made_with_a_list")?;
    std::fs::write(dir.join("made_with_a_list.fen"), MADE_WITH_A_LIST)?;
    std::fs::write(dir.join("list_built_for_it.fen"), LIST_BUILT_FOR_IT)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "made_with_a_list", how)?;
        assert_eq!(printed, MADE_WITH_A_LIST_PRINTS, "{how:?}");
        assert!(counts.ends_with(" live 0"), "{how:?}: {counts}");
        let (printed, counts) = printed_and_counts(&dir, "list_built_for_it", how)?;
        assert_eq!(printed, "95\n", "{how:?}");
        assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const MADE_WITH_A_LIST_PRINTS: &str = r"[1, 2, 9] [1, 2, 3]
[[5, 0], [5, 10, 1], [5, 10, 11, 2]] [5, 10, 11, 12]
[7, 8] [7] [7]
[0, 1, 2, 3, 100] [4]
";

const MADE_WITH_A_LIST: &str = r"struct W:
    es: list[int]
    more: list[int]

def build(n: int) -> W:
    mut made = list[int]()
    for i in range(n):
        made.append(i)
    return W(es=made, more=[n])

def main(stdout: Stdout):
    mut xs = [1, 2]
    mut w = W(es=xs, more=[0])
    xs.append(3)
    w.es.append(9)
    stdout.print(w.es, xs)
    mut kept = list[W]()
    mut ys = [5]
    for round in range(3):
        mut v = W(es=ys, more=[round])
        v.es.append(round)
        kept.append(v)
        ys.append(10 + round)
    stdout.print([k.es for k in kept], ys)
    same = [7]
    mut twice = W(es=same, more=same)
    twice.es.append(8)
    stdout.print(twice.es, twice.more, same)
    mut b = build(4)
    b.es.append(100)
    stdout.print(b.es, b.more)
    return
";

const LIST_BUILT_FOR_IT: &str = r#"struct E:
    x: int
    d: dict[str, int]

struct W:
    es: list[E]

def bump(ref w: W):
    for ref e in w.es:
        e.x += 1
    return

def main(stdout: Stdout):
    mut w = W(es=[E(x=i, d={"a": 1}) for i in range(10)])
    for _ in range(5):
        bump(ref w)
    stdout.print(sum(e.x for e in w.es))
    return
"#;

/// Slices of tuples, with what they hold kept by both, and `enumerate` of a string.
#[test]
fn tuple_slices_and_enumerated_text_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "tuple_slices",
        r#"def main(stdout: Stdout):
    numbers = (1, 2, 3)
    stdout.print(numbers[1:], numbers[-2:-1], numbers[:2])
    held = (1, "a string long enough to be held in a block", [1, 2], 2.5)
    part = held[1:3]
    stdout.print(part, held)
    for at, letter in enumerate("héllo"):
        stdout.print(at, letter)
    stdout.print(enumerate("ab"))
"#,
    )
}

/// A list taken 8 items a turn into 8 totals, as a fixed-order float sum is, whose reads its
/// `while at + 8 <= n` guard keeps in range without checks: the same totals, at every length
/// round a multiple of 8, and a read past the end still stops the program.
#[test]
fn a_list_taken_eight_items_a_turn_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "eight_a_turn",
        r"def eights(items: list[float]) -> float:
    n = len(items)
    mut a0 = 0.0
    mut a1 = 0.0
    mut a2 = 0.0
    mut a3 = 0.0
    mut a4 = 0.0
    mut a5 = 0.0
    mut a6 = 0.0
    mut a7 = 0.0
    mut at = 0
    while at + 8 <= n:
        a0 += items[at]
        a1 += items[at + 1]
        a2 += items[at + 2]
        a3 += items[at + 3]
        a4 += items[at + 4]
        a5 += items[at + 5]
        a6 += items[at + 6]
        a7 += items[at + 7]
        at += 8
    while at < n:
        a0 += items[at]
        at += 1
    return ((a0 + a1) + (a2 + a3)) + ((a4 + a5) + (a6 + a7))

def past(items: list[float]) -> float:
    mut at = 0
    mut total = 0.0
    while at + 2 <= len(items):
        total += items[at] + items[at + 2]
        at += 2
    return total

def main(stdout: Stdout):
    for length in [0, 1, 7, 8, 9, 15, 16, 17, 1000]:
        xs = [float(i) * 0.1 + 1.0 / float(i + 3) for i in range(length)]
        stdout.print(length, eights(xs))
    stdout.print(past([1.0, 2.0, 3.0, 4.0]))
",
    )
}

/// Everything that holds, copies, compares or shows an enum in place, in every case.
/// Types holding themselves through a list, which live in place: an enum and a struct, on their
/// own and with others between. Moved, copied, changed, compared and printed.
const THROUGH_LISTS: &str = r#"enum Json:
    Null
    Flag(value: bool)
    Number(value: int)
    Text(value: str)
    Items(values: list[Json])
    Fields(names: list[str], values: list[Json])

struct Tree:
    label: str
    children: list[Tree]

    def add(ref self, label: str):
        self.children.append(Tree(label, []))

struct Folder:
    name: str
    files: list[File]

struct File:
    name: str
    inside: Holder

struct Holder:
    size: int
    folders: list[Folder]

enum Expr:
    Number(value: int)
    Add(parts: list[Expr])
    Named(name: str, value: Wrapped)

struct Wrapped:
    parts: list[Expr]

def printed(value: Json) -> str:
    match value:
        case .Null:
            return "null"
        case .Flag(flag):
            return "true" if flag else "false"
        case .Number(number):
            return str(number)
        case .Text(text):
            return f"'{text}'"
        case .Items(values):
            return ",".join([printed(item) for item in values])
        case .Fields(names, values):
            mut parts = []
            for at, name in enumerate(names):
                parts.append(f"{name}={printed(values[at])}")
            return ";".join(parts)

def document(depth: int) -> Json:
    if depth == 0:
        return .Number(7)
    return .Fields(
        ["a much longer name than fits in a header", "b"],
        [Json.Items([document(depth - 1), Json.Null, Json.Flag(True)]), Json.Text("é")],
    )

def count(tree: Tree) -> int:
    mut total = 1
    for child in tree.children:
        total += count(child)
    return total

def deep(depth: int) -> Tree:
    mut tree = Tree("leaf", [])
    for at in range(depth):
        tree = Tree("node", [tree])
    return tree

def depth_of(tree: Tree) -> int:
    mut held = tree
    mut seen = 0
    while len(held.children) > 0:
        held = held.children[0]
        seen += 1
    return seen

def total(expr: Expr) -> int:
    match expr:
        case .Number(value):
            return value
        case .Add(parts):
            return sum(total(part) for part in parts)
        case .Named(name, value):
            return len(name) + sum(total(part) for part in value.parts)

def changed(value: Json) -> Json:
    match value:
        case .Items(values):
            mut more = values
            more.append(Json.Null)
            return .Items(more)
        case _:
            return value

def main(stdout: Stdout):
    made = document(3)
    stdout.print(printed(made))
    held = made
    other = changed(made)
    stdout.print(printed(held) == printed(made), len(printed(other)))
    stdout.print(len(printed(changed(.Items([made, made])))))
    stdout.print(made == held, made == .Null, Json.Number(1) == .Number(1))
    stdout.print(Json.Text("a") == .Text("a"), Json.Items([Json.Null]) == .Items([Json.Null]))

    mut items = [Json.Null, Json.Text("in a list"), Json.Items([Json.Number(1)])]
    copied = items
    items.append(document(1))
    items[0] = .Text("replaced")
    last = items.pop() else return
    stdout.print(len(items), len(copied), printed(items[0]), printed(copied[0]), printed(last))
    stdout.print(items)

    mut tree = Tree("root", [])
    tree.add("left")
    tree.add("right")
    tree.children[0].add("under")
    kept = tree
    tree.children[1].add("more")
    tree.children[1].children[0].add("deeper")
    stdout.print(count(tree), count(kept), tree.children[1].children[0].children[0].label)
    stdout.print(tree == kept, len(kept.children[1].children))
    stdout.print(depth_of(deep(20000)))

    root = Folder("root", [File("f", Holder(1, [Folder("sub", [File("g", Holder(2, []))])]))])
    stdout.print(root.files[0].inside.folders[0].files[0].inside.size, root.files[0].name)

    expr = Expr.Add([Expr.Number(1), Expr.Named("two", Wrapped([Expr.Number(2)])), Expr.Add([])])
    stdout.print(total(expr))
"#;

#[test]
fn types_holding_themselves_through_a_list_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned("through_lists", THROUGH_LISTS)
}

/// A recursive enum holding lists of strings and numbers is made and freed by generated code,
/// which lets go of each list as its block goes: built, read, copied and changed apart from the
/// tree, and dropped over and over, in a dev build and with `--release`.
#[test]
fn native_blocks_hold_lists() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for how in [&[][..], &["--release"][..]] {
        let (out, err, code) = both_built_unpinned("native_lists", WORD_TREES, how)?;
        assert_eq!((out.as_str(), code), ("14519248 2833\n", Some(0)), "{how:?}: {err}");
    }
    Ok(())
}

const WORD_TREES: &str = r#"enum Doc:
    Words(names: list[str], counts: list[int])
    Pair(left: Doc, right: Doc, title: str)
    Empty

def build(depth: int, tag: int) -> Doc:
    if depth == 0:
        if tag % 4 == 0: return .Empty
        mut names = []
        mut counts = []
        for n in range(tag % 5 + 1):
            names.append(f"word {tag} {n} long enough to sit in a block of its own")
            counts.append(n * tag)
        return .Words(names=names, counts=counts)
    return .Pair(left=build(depth - 1, tag=tag * 2), right=build(depth - 1, tag=tag * 2 + 1), title=f"t{tag}")

def size(doc: Doc) -> int:
    match doc:
        case .Words(names, counts):
            mut more = names
            more.append("x")
            return sum(len(name) for name in more) + sum(counts) + len(names)
        case .Pair(left, right, title):
            return size(left) + size(right) + len(title)
        case .Empty:
            return 1

def main(stdout: Stdout):
    rounds = 3
    total = sum(size(build(10, tag=n)) for n in range(rounds))
    kept = build(3, tag=7)
    stdout.print(total, size(kept))
"#;

/// A generic function holding a `list[T]` it reserves room in or an `array[T, N]`, or giving one
/// back, has its copy made with `T` filled in. It kept `T` in them, so the copy wasn't lowered and
/// the program didn't build, though `fennec check` passed and the reference evaluator ran it
/// (#1897).
#[test]
fn a_generic_holding_a_reserved_list_or_an_array_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "generic_reserved_lists_and_arrays",
        r#"def first_two[T](items: list[T]) -> array[T, 2]:
    held: array[T, 2] = [items[0], items[1]]
    return held

def gathered[T](items: list[T]) -> int:
    mut held: list[T] = []
    held.reserve(len(items))
    for item in items:
        held.append(item)
    return len(held)

def main(stdout: Stdout):
    pair = first_two([3, 4])
    stdout.print(pair[0] + pair[1])
    words = first_two(["first, a text long enough for a block", "second"])
    stdout.print(words[1], words[0])
    stdout.print(gathered(["a", "b", "c"]), gathered([1.5]))
"#,
        "7\nsecond first, a text long enough for a block\n3 1\n",
    )
}

/// `list.pop()` gives `None` once the list is empty, and the item as an optional before then:
/// for numbers, text and structs, from a name, a field, an item of a list, and an item picked
/// by a call, which is read once.
#[test]
fn popping_an_empty_list_gives_none() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "pop_or_none",
        r#"struct Unit:
    name: str

struct Squad:
    units: list[Unit]
    rows: list[list[int]]

def picked(at: int) -> int:
    return at % 2

def drained(ref items: list[str]) -> int:
    mut count = 0
    while True:
        item = items.pop() else break
        count += len(item)
    return count

def main(stdout: Stdout):
    mut numbers = [1, 2]
    stdout.print(numbers.pop(), numbers.pop(), numbers.pop(), numbers)
    mut words = ["a long word that isn't held inline", "fox"]
    stdout.print(drained(ref words), words, words.pop() else "none")
    mut squad = Squad(units=[Unit(name="ash")], rows=[[1], [2, 3]])
    first = squad.units.pop()
    stdout.print(first.name if first is not None else "none", squad.units.pop() is None)
    stdout.print(squad.rows[1].pop(), squad.rows[picked(1)].pop(), squad.rows[picked(1)].pop())
    _ = squad.rows[0].pop()
    _ = squad.rows[0].pop()
    stdout.print(squad.rows)
"#,
    )
}

/// A list made empty and then filled is not empty bytes: `bytes(...)` of it gives every item,
/// whichever way it was filled. Each form makes the list with `[]` or `list[int]()` and then
/// fills it, as a comprehension's lowering does, which once had a list "written once as `[]`"
/// taken for `bytes([])`, and HMAC keys came out empty.
#[test]
fn bytes_of_a_list_filled_after_it_was_made_empty_holds_its_items() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "bytes_filled",
        r"def filled(ref items: list[int]):
    items.append(9)
    items.append(8)

def main(stdout: Stdout):
    comprehension = bytes([11 for _ in range(3)])
    mut looped = list[int]()
    for n in range(4):
        looped.append(n)
    mut extended: list[int] = []
    extended.extend([5, 6])
    mut by_ref: list[int] = []
    filled(ref by_ref)
    mut added: list[int] = []
    added = added + [7]
    stdout.print(list(comprehension), list(bytes(looped)), list(bytes(extended)), list(bytes(by_ref)), list(bytes(added)), list(bytes([])))
",
    )?;
    assert_eq!(printed, "[11, 11, 11] [0, 1, 2, 3] [5, 6] [9, 8] [7] []\n");
    Ok(())
}

/// Items given where a list of something wider goes, each made to fit.
#[test]
fn numbers_and_strings_go_in_lists_of_optionals() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "optional_items",
        r#"struct Holder:
    values: list[int?]

def counted(values: list[int?]) -> int:
    mut found = 0
    for value in values:
        if value is not None:
            found += value
    return found

def made() -> list[str?]:
    return ["given back", None]

def main(stdout: Stdout):
    mut numbers: list[int?] = [1, 2]
    numbers.append(3)
    numbers.append(None)
    numbers.insert(0, 4)
    numbers[1] = 5
    stdout.print(numbers, counted(numbers), counted([6, None, 7]), counted([8, 9]))
    mut gaps: list[int?] = []
    gaps.append(1)
    gaps.append(None)
    gaps.insert(0, 2)
    gaps[1] = None
    stdout.print(gaps, counted(gaps))
    mut words: list[str?] = ["a", "é"]
    words.append("b")
    words.insert(1, "a word too long to fit in a header")
    stdout.print(words, made())
    mut floats: list[float?] = [1.5]
    floats.append(2.5)
    stdout.print(floats)
    holder = Holder([8, None])
    stdout.print(holder.values)
"#,
    )
}

/// A value of a union like `int | str`, read from a field or a list's item, prints and formats as
/// itself, a string member unquoted: by `print`, `str` and an f-string.
/// Inside a list it's shown quoted, as any string in a list is.
#[test]
fn a_unions_value_from_a_field_or_an_item_prints_as_itself() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "union_text",
        r#"struct Box[T]:
    value: T

def main(stdout: Stdout):
    held: int | str = "ash"
    boxed: Box[int | str] = Box(value="ash")
    items: list[int | str] = ["ash", 1]
    stdout.print(held, boxed.value, items[0], items[1], items)
    stdout.print(f"{boxed.value} {items[0]}", str(items[0]), len(str(boxed.value)))
    numbers: Box[int | str] = Box(value=3)
    floats: Box[float | str] = Box(value=1.5)
    flags: list[bool | str] = [True, "no"]
    lists: Box[list[int] | str] = Box(value=[1, 2])
    stdout.print(numbers.value, floats.value, flags[0], flags[1], lists.value, flags)
    stdout.print(f"{numbers.value}|{floats.value}|{flags[1]}|{lists.value}", str(lists.value))
"#,
    )
}

#[test]
fn optional_strings_in_lists_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "optional_strings_in_lists",
        r#"def first(words: list[str]) -> str?:
    if len(words) > 0:
        return words[0]
    return None

def main(stdout: Stdout):
    mut found = []
    found.append(first(["short"]))
    found.append(first([]))
    found.append(first(["a string long enough that it has a block of its own"]))
    stdout.print(found, len(found))
    for item in found:
        stdout.print(item else "missing")
"#,
    )
}

/// A list of fixed-size arrays takes one as an item, by `append` and `insert`, and a function that
/// captures one of texts lets go of each. The first gave the list the array's items as a list, and
/// the second read a place on the stack it never made, so neither built.
#[test]
fn arrays_go_in_lists_and_functions_keep_them() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "arrays_kept",
        r#"def cells(n: int) -> array[int, 3]:
    return [n, 1, 2]

def words(n: int) -> array[str, 2]:
    return [f"a text too long to be held inside its header, {n}", "b"]

def told(kept: array[str, 2]) -> () -> str:
    return () => kept[0] + kept[1]

def main(stdout: Stdout):
    mut grid = [cells(n) for n in range(3)]
    grid.append(cells(9))
    grid.append([4, 5, 6])
    grid.insert(1, cells(7))
    last = grid.pop()
    if last is not None:
        stdout.print(last[0])
    stdout.print([row[0] for row in grid], cells(7) in grid)
    mut named = [words(0)]
    named.append(words(1))
    more = named
    named[0] = words(2)
    stdout.print([row[0] for row in named], [row[0] for row in more])
    mut jobs = [told(words(3)), told(more[1])]
    _ = jobs.pop()
    jobs.append(told(named[0]))
    stdout.print([job() for job in jobs])
    kept = words(5)
    def shown(count: int) -> str:
        return kept[1] * count
    stdout.print(shown(3))
"#,
        "4\n[0, 7, 1, 2, 9] True\n[\"a text too long to be held inside its header, 2\", \"a text too long to be held inside its header, 1\"] [\"a text too long to be held inside its header, 0\", \"a text too long to be held inside its header, 1\"]\n[\"a text too long to be held inside its header, 3b\", \"a text too long to be held inside its header, 2b\"]\nbbb\n",
    )
}

/// What's written out where an item goes takes its type from there, by `append`, `insert` and
/// `add` as by `=`: a list of arrays, of sized numbers and of optionals, and a tuple of both.
/// `nested.append([1, 2])` on a `list[list[u8]]` was refused as a `list[int]`.
#[test]
fn an_item_written_out_takes_its_type_from_the_list_it_goes_in() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "items_written_out",
        r#"def main(stdout: Stdout):
    mut grid = [array[int, 3]()]
    grid.append([4, 5, 6])
    grid.insert(0, [1, 1, 1])
    grid[0] = [2, 2, 2]
    mut small: list[u8] = [1]
    small.append(255)
    small.insert(0, 7)
    mut nested: list[list[u8]] = []
    nested.append([1, 2])
    mut opts: list[list[int?]] = []
    opts.append([1, None])
    mut keyed: dict[str, array[int, 2]] = {}
    keyed["a"] = [1, 2]
    got = keyed.get("b") else [3, 4]
    shown = keyed.get("a") else [3, 4]
    mut speeds: list[f32] = []
    speeds.append(0.5)
    speeds.extend([0.25, 1.5])
    mut parts: list[(u8, f32?)] = []
    parts.append((1, None))
    parts.append((2, 0.5))
    mut tags: set[u8] = {1}
    tags.add(9)
    stdout.print(grid[0][0], len(grid), small, nested, opts, got[0], shown[1], speeds, parts, sorted(tags))
"#,
        "2 3 [7, 1, 255] [[1, 2]] [[1, None]] 3 2 [0.5, 0.25, 1.5] [(1, None), (2, 0.5)] [1, 9]\n",
    )
}

/// `zip` and `enumerate` over lists of optionals: a list holds each as an enum and the tuple as one
/// word, which `zip` wrote the enum over, and crashed. A set of a list of floats takes each as its
/// word, which didn't build.
#[test]
fn pairs_and_sets_are_made_from_any_list() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "pairs_and_sets_are_made_from_any_list",
        r#"def long(n: int) -> str?:
    return f"{n} is long enough for a block of its own" if n != 1 else None

def words(n: int) -> list[str]?:
    return [f"{n} is long enough for a block of its own"] if n != 1 else None

def main(stdout: Stdout):
    names = [long(n) for n in range(3)]
    lists = [words(n) for n in range(3)]
    pairs = zip(names, list(reversed(lists)))
    numbered = enumerate(lists)
    stdout.print(list(pairs), list(numbered)[1:])
    for left, right in zip(lists, names):
        stdout.print(left, right)
    halves = [n / 2 for n in [3, 1, 3, 2]]
    small: list[f32] = [0.5, 0.25, 0.5]
    stdout.print(set(halves), len(set(small)), 1.5 in set(halves), {x: n for n, x in enumerate(halves)})
"#,
        r#"[("0 is long enough for a block of its own", ["2 is long enough for a block of its own"]), (None, None), ("2 is long enough for a block of its own", ["0 is long enough for a block of its own"])] [(1, None), (2, ["2 is long enough for a block of its own"])]
["0 is long enough for a block of its own"] 0 is long enough for a block of its own
None None
["2 is long enough for a block of its own"] 2 is long enough for a block of its own
{1.5, 0.5, 1.0} 2 True {1.5: 2, 0.5: 1, 1.0: 3}
"#,
    )
}

/// What the next test runs: tests and changes of optionals in a list and a `Table`, some crashing.
const TESTS_OF_OPTIONALS: &str = r#"from std.collections import Table
from std.concurrent import Crashed

struct Pin:
    at: int
    next: Pin?

def long(n: int) -> str?:
    return f"{n} is long enough for a block of its own" if n % 3 != 1 else None

def words(n: int) -> list[str]?:
    return [f"{n} is long enough for a block of its own"] if n % 3 != 1 else None

def pin(n: int) -> Pin?:
    return Pin(at=n, next=Pin(at=0, next=None)) if n % 3 != 1 else None

def number(n: int) -> int?:
    return n if n % 3 != 1 else None

def replace[T](ref held: T, to: T):
    held = to

def kept[T: Eq](stdout: Stdout, make: (int) -> T?):
    mut items = [make(n) for n in range(6)]
    one = make(2)
    items.remove_where((x) => x == one or x is None)
    stdout.print(items)
    mut table = Table[T?]()
    ids = [table.add(make(n)) for n in range(6)]
    table.remove_where((x) => x == one)
    stdout.print(len(table), table.get(ids[2]) is None, table.values())
    table.remove_where((x) => x is None)
    stdout.print(table.modify(ids[0], (x) => replace(ref x, make(5))), table.modify(ids[1], (x) => replace(ref x, one)))
    _ = table.modify(ids[3], (x) => replace(ref x, None))
    stdout.print(table.values())

def stops(x: str?) -> bool:
    assert x != long(3)
    return x == long(0)

def spoil(ref x: str?):
    x = long(6)
    assert x is None

def cut():
    mut items = [long(n) for n in range(6)]
    items.remove_where(stops)

def cut_table():
    mut table = Table[str?]()
    for n in range(6):
        _ = table.add(long(n))
    table.remove_where(stops)

def cut_change():
    mut table = Table[str?]()
    id = table.add(long(0))
    _ = table.modify(id, spoil)

def tried(job: () -> nothing) fails Crashed:
    with launch(() => job())?:
        pass

def main(stdout: Stdout):
    kept(stdout, long)
    kept(stdout, words)
    kept(stdout, pin)
    kept(stdout, number)
    for job in [cut, cut_table, cut_change]:
        tried(job) except Crashed():
            stdout.print("crashed")
"#;

/// `remove_where` on a list and on a `Table`, and `Table.modify`, hand their function an optional as
/// it takes one, not as the list holds it: each test said no, and a change was lost.
#[test]
fn a_test_of_optionals_is_given_each_as_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "a_test_of_optionals_is_given_each_as_it_is",
        TESTS_OF_OPTIONALS,
        r#"["0 is long enough for a block of its own", "3 is long enough for a block of its own", "5 is long enough for a block of its own"]
5 True ["0 is long enough for a block of its own", None, "3 is long enough for a block of its own", None, "5 is long enough for a block of its own"]
True False
["5 is long enough for a block of its own", None, "5 is long enough for a block of its own"]
[["0 is long enough for a block of its own"], ["3 is long enough for a block of its own"], ["5 is long enough for a block of its own"]]
5 True [["0 is long enough for a block of its own"], None, ["3 is long enough for a block of its own"], None, ["5 is long enough for a block of its own"]]
True False
[["5 is long enough for a block of its own"], None, ["5 is long enough for a block of its own"]]
[Pin(at=0, next=Pin(at=0, next=None)), Pin(at=3, next=Pin(at=0, next=None)), Pin(at=5, next=Pin(at=0, next=None))]
5 True [Pin(at=0, next=Pin(at=0, next=None)), None, Pin(at=3, next=Pin(at=0, next=None)), None, Pin(at=5, next=Pin(at=0, next=None))]
True False
[Pin(at=5, next=Pin(at=0, next=None)), None, Pin(at=5, next=Pin(at=0, next=None))]
[0, 3, 5]
5 True [0, None, 3, None, 5]
True False
[5, None, 5]
crashed
crashed
crashed
"#,
    )
}

/// A type's own `<` orders all that a list can hold of it: the type, a tuple or a list holding it,
/// and a generic type's; with `sorted`, `sort`, `max` and `min`, by the item or by a key, either
/// way round, and in a list a struct holds. `sorted` of lists of such a type stopped the build:
/// "it orders `list[Money]` values, which the compiler can't build yet".
#[test]
fn whatever_holds_a_types_own_order_sorts_by_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let wanted = "[[], [5], [9], [9, 1]] [[9, 1], [9], [5], []]\n[9, 1] []\n\
        [\"a\", \"c\", \"b\"] [\"b\", \"a\", \"c\"] b a\n[1, 2, 3] 3 1\n[[1], [3]]\n[] []\n";
    prints_holding_nothing("sorts_by_own_order", SORTS_BY_OWN_ORDER, wanted)
}

const SORTS_BY_OWN_ORDER: &str = r#"struct Money:
    cents: int

    def <(self, other: Money) -> bool:
        return self.cents < other.cents

    def str(self, ref out: StrWriter):
        out.write(f"{self.cents}")

struct Held[T: Ordered]:
    value: T
    name: str

    def <(self, other: Held[T]) -> bool:
        return self.value < other.value

struct Shelf:
    rows: list[list[Money]]

    def tidy(ref self):
        self.rows.sort()

def main(stdout: Stdout):
    rows = [[Money(9)], [], [Money(9), Money(1)], [Money(5)]]
    stdout.print(sorted(rows), sorted(rows, reverse=True))
    stdout.print(max(rows), min(rows))
    held = [Held([2], "a"), Held([3], "b"), Held([2], "c")]
    stdout.print(
        [each.name for each in sorted(held)],
        [each.name for each in sorted(held, reverse=True)],
        max(held).name,
        min(held).name,
    )
    mut numbers = [3, 1, 2]
    numbers.sort(key=(number) => (Money(number), "x"))
    stdout.print(
        numbers,
        max(numbers, key=(number) => Money(number)),
        min(numbers, key=(number) => [Money(number)]),
    )
    mut shelf = Shelf([[Money(3)], [Money(1)]])
    shelf.tidy()
    stdout.print(shelf.rows)
    stdout.print(sorted(rows[:0]), sorted(held[:0]))
"#;

/// A sort by a type's own `<` keeps the order of items that tie, and takes one comparison an item
/// for a list in order already, and no more than a merge sort does for any other.
#[test]
fn a_sort_by_a_types_own_order_is_stable_and_compares_little() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Row:
    points: int
    at: int

    def <(self, other: Row) -> bool:
        return self.points < other.points

def main(stdout: Stdout):
    for size in [0, 1, 2, 3, 7, 64, 100, 1000]:
        rows = [Row((n * 7919) % 13, n) for n in range(size)]
        wanted = sorted(rows, key=(row) => (row.points, row.at))
        backward = sorted(rows, key=(row) => (-row.points, row.at))
        assert sorted(rows) == wanted
        assert sorted(sorted(rows)) == wanted
        assert sorted(rows, reverse=True) == backward
    stdout.print("in order")
"#;
    prints_holding_nothing("own_order_is_stable", source, "in order\n")
}

/// `max` and `min` by a type's own `<` in a `parallel` loop: the threads' code wasn't known to
/// call that `<`, so it read the main thread's place for how deep calls go, and stopped the program
/// with "calls are nested too deeply". A crash inside that `<` there ended the program with no word
/// of why.
#[test]
fn a_types_own_order_is_read_in_parallel() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"struct Money:
    cents: int

    def <(self, other: Money) -> bool:
        assert other.cents != 70
        return self.cents < other.cents

def spread(seed: int, most: int) -> int:
    items = [Money((seed + at) % most) for at in range(10)]
    return max(items).cents - min(items).cents + sorted(items)[1].cents + len(sorted([items, items]))

def main(stdout: Stdout):
    stdout.print(sum(spread(seed, most=10) for seed in range(64)))
    stdout.print(sum([spread(seed, most=10) for seed in parallel(list(range(64)))]))
    stdout.print(sum([spread(seed, most=100) for seed in parallel(list(range(64)))]))
";
    let dir = folder("own_order_in_parallel")?;
    let program = dir.join("own_order_in_parallel.fen");
    std::fs::write(&program, source)?;
    let ran = fennec(&["run", &program.to_string_lossy()], &dir)?;
    let err = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "768\n768\n", "{err}");
    assert!(err.contains("own_order_in_parallel.fen:5:9"), "{err}");
    std::fs::remove_dir_all(&dir)
}

/// Bytes sort as `<` orders them, byte by byte and then by length, on their own, in tuples and
/// lists, and as keys. Each checked, and stopped the build: "it sorts by a Bytes".
#[test]
fn bytes_sort_as_less_than_orders_them() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def main(stdout: Stdout):
    words = ["zz", "a", "", "a word longer than twenty-three bytes", "ab"]
    parts = [word.encode() for word in words]
    stdout.print(sorted(parts) == [word.encode() for word in sorted(words)])
    stdout.print([part.decode().expect("it was text") for part in sorted(parts, reverse=True)])
    stdout.print(sorted(words, key=(word) => word.encode()) == sorted(words))
    pairs = [(part, -at) for at, part in enumerate(parts + parts)]
    stdout.print([-at for _, at in sorted(pairs)], max(pairs)[1], min(pairs)[1])
    mut rows = [[part, parts[0]] for part in parts]
    rows.sort()
    stdout.print([len(row[0]) for row in rows], sorted([bytes([200]), bytes([10, 1]), bytes([10])]))
"#;
    let wanted = "True\n[\"zz\", \"ab\", \"a word longer than twenty-three bytes\", \"a\", \"\"]\nTrue\n\
        [7, 2, 6, 1, 8, 3, 9, 4, 5, 0] 0 -7\n\
        [0, 1, 37, 2, 2] [bytes([10]), bytes([10, 1]), bytes([200])]\n";
    prints_holding_nothing("bytes_sort", source, wanted)
}

/// A method whose only work is to sort a list of tuples, lists or bytes where it lies, or by a key
/// that can crash, stopped the build: "`Holder.tidy` fails where the backend worked out that it
/// can't, which is a bug in it".
#[test]
fn a_method_can_do_nothing_but_sort() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Holder[T: Ordered]:
    items: list[T]

    def tidy(ref self):
        self.items.sort()

struct Shares:
    parts: list[int]

    def tidy(ref self):
        self.parts.sort(key=(part) => 12 // part)

def main(stdout: Stdout):
    mut pairs = Holder([(3, "c"), (1, "z"), (1, "a")])
    pairs.tidy()
    mut lists = Holder([[3, 1], [2], []])
    lists.tidy()
    mut shares = Shares([1, 5, 3])
    shares.tidy()
    stdout.print(pairs.items, lists.items, shares.parts)
"#;
    let wanted = "[(1, \"a\"), (1, \"z\"), (3, \"c\")] [[], [2], [3, 1]] [5, 3, 1]\n";
    prints_holding_nothing("only_sorts", source, wanted)
}

/// A list of optionals is sorted by what `key` gives for each. The list holds one as an enum and a
/// function takes it as a word or a string's header, and the item was handed over as the list holds
/// it, so `key` was asked about something else and the order came out wrong.
#[test]
fn optionals_are_sorted_by_their_key() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Node:
    name: str
    next: Node?

struct Pt:
    x: int
    y: int

def last[T](ref all: list[T?], stdout: Stdout):
    stdout.print(sorted(all, key=(one) => 1 if one is None else 0))
    all.sort(key=(one) => f"{one}", reverse=True)
    stdout.print(all)

def main(stdout: Stdout):
    mut texts = [None, "a", None, "a text long enough for a block of its own"]
    last(ref texts, stdout)
    mut numbers = [None, 3, None, 4]
    last(ref numbers, stdout)
    mut nodes = [None, Node("a", None), Node("b", Node("c", None)), None]
    last(ref nodes, stdout)
    mut points = [None, Pt(1, 2), None, Pt(0, 3)]
    last(ref points, stdout)
    mut lists = [None, [1, 2], None, [3]]
    last(ref lists, stdout)
    mut flags = [None, True, None, False]
    last(ref flags, stdout)
"#;
    let wanted = r#"["a", "a text long enough for a block of its own", None, None]
["a text long enough for a block of its own", "a", None, None]
[3, 4, None, None]
[None, None, 4, 3]
[Node(name="a", next=None), Node(name="b", next=Node(name="c", next=None)), None, None]
[None, None, Node(name="b", next=Node(name="c", next=None)), Node(name="a", next=None)]
[Pt(x=1, y=2), Pt(x=0, y=3), None, None]
[Pt(x=1, y=2), Pt(x=0, y=3), None, None]
[[1, 2], [3], None, None]
[[3], [1, 2], None, None]
[True, False, None, None]
[True, None, None, False]
"#;
    prints_holding_nothing("optionals_sorted_by_key", source, wanted)
}

const WRITTEN_INSIDE_OTHERS: &str = r#"
struct Dot:
    at: int

type Either = int | Dot

struct Box[T]:
    item: T

def start() -> (array[int, 2], Either):
    return ([5, 6], 1)

def main(stdout: Stdout):
    mut place: (array[int, 2], str) = ([1, 2], "a")
    place = ([place[0][1], 4], "b")
    stdout.print(place, start())
    steps: ((int) -> int, int) = (n => n + 1, 2)
    stdout.print(steps[0](steps[1]))
    held: (Box[Either], list[Either]) = (Box(item=2), [2, Dot(at=2)])
    stdout.print(held)
    pairs: list[(Either, int)] = [(1, 2), (Dot(at=2), 2)]
    nested: list[list[Either]] = [[1, Dot(at=1)], [2]]
    named: dict[str, list[Either]] = {"a": [1, Dot(at=1)]}
    stdout.print(pairs, nested, named)
    grids: list[list[array[int, 2]]] = [[[1, 2]], [[3, 4]]]
    boxes: list[list[Box[Either]]] = [[Box(item=1)], [Box(item=Dot(at=3))]]
    calls: list[list[(int) -> int]] = [[n => n * 2]]
    stdout.print(grids, boxes, calls[0][0](4))
"#;

/// What's written out inside a tuple, or a collection in another, takes its type from where it
/// goes, as it does on its own: a list that's an array, a union's member, an arrow's parameters.
/// Each was refused as the type it would have been with nowhere to go.
#[test]
fn whats_written_out_inside_others_takes_its_type_from_where_it_goes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let wanted = "([2, 4], \"b\") ([5, 6], 1)\n3\n(Box(item=2), [2, Dot(at=2)])\n\
                  [(1, 2), (Dot(at=2), 2)] [[1, Dot(at=1)], [2]] {\"a\": [1, Dot(at=1)]}\n\
                  [[[1, 2]], [[3, 4]]] [[Box(item=1)], [Box(item=Dot(at=3))]] 8\n";
    prints_holding_nothing("written_inside_others", WRITTEN_INSIDE_OTHERS, wanted)
}

/// A `range` made into a list is as long as it's asked for: one past ten million items stopped the
/// program. One with more than an int counts is more than there's memory for.
#[test]
fn a_range_of_any_length_makes_a_list() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "long_ranges",
        "def main(stdout: Stdout):\n    up = list(range(10_000_001))\n    down = list(range(20_000_002, 0, -2))\n    \
         stdout.print(len(up), up[-1], len(down), down[-1])\n",
    )?;
    assert_eq!(printed, "10000001 10000000 10000001 2\n");
    let dir = folder("endless_range")?;
    let program = dir.join("endless.fen");
    std::fs::write(
        &program,
        "def main(stdout: Stdout):\n    stdout.print(len(list(range(-9_223_372_036_854_775_807, 9_223_372_036_854_775_807))))\n",
    )?;
    let ran = fennec(&["run", "--no-test", &program.to_string_lossy()], &dir)?;
    std::fs::remove_dir_all(&dir)?;
    let said = String::from_utf8_lossy(&ran.stderr).into_owned();
    assert!(!ran.status.success() && said.contains("this is too big to make"), "{said}");
    Ok(())
}

/// A list or a text in a struct's field has one owner when it changes, though what's added is given
/// by a method that changes the struct: `self.names.append(self.next())` read the list first, for the
/// method to run while it was held, and copied it every time.
#[test]
fn a_field_added_to_with_what_changes_its_struct_is_never_copied() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Tag:
    words = ["t"]

struct Book:
    names = ["a"]
    one = Tag()
    text = "abc"
    count = 0

    def next(ref self) -> str:
        self.count += 1
        return f"{self.count}"

    def fill(ref self):
        self.names.append(self.next())
        self.names.append(self.next() + self.next())
        self.names.insert(1, self.next())
        self.names.extend([self.next(), "b" if self.count > 9 else "c"])
        self.names[-1] += self.next()
        self.one.words.append(self.next())
        grow(ref self.names, self.next())
        grow(ref self.one.words, self.next())
        self.text += self.next()

def grow(ref words: list[str], word: str): words.append(word)

def main(stdout: Stdout):
    mut book = Book()
    for _ in range(100): book.fill()
    stdout.print(book.count, len(book.names), len(book.one.words), len(book.text))
    stdout.print(book.names[:3], book.names[-3:], book.one.words[-2:], book.text[-6:])
"#;
    let shown = "1000 601 201 295\n[\"a\", \"994\", \"984\"] [\"995\", \"b996\", \"998\"] [\"997\", \"999\"] 901000\n";
    assert_eq!(printed_by("field_added_to", source)?, shown);
    let counts = counts_of("field_added_to_counts", source)?;
    assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

/// A loop over what's in a place holds it only while it runs: a change to it after the loop copied
/// it whole when the body changed something beside it, or when the place was in a list or a dict.
#[test]
fn a_loop_lets_go_of_what_it_went_through_as_it_ends() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"from std.collections import Table

struct Unit:
    hp: int

struct World:
    nums: list[int]
    units = Table[Unit]()
    score = 0

def scored(ref world: World, by: int):
    world.score += by

def filled() -> World:
    mut world = World(list(range(300)))
    for n in range(300): _ = world.units.add(Unit(hp=n))
    return world

struct Shop:
    names: dict[str, str]
    sold = 0

def sold(ref shop: Shop, by: int):
    shop.sold += by

def total(xs: list[int], early: bool) -> int:
    mut found = 0
    for x in xs:
        if early and x == 200: return found
        found += x
    return found

def main(stdout: Stdout):
    mut world = filled()
    for turn in range(20):
        for n in world.nums: scored(ref world, n)
        world.nums.append(turn)
    stdout.print(world.score, len(world.nums))
    mut worlds = [filled()]
    for turn in range(20):
        for n in worlds[0].nums: worlds[0].score += n
        worlds[0].nums.append(turn)
        for unit in worlds[0].units: worlds[0].score += unit.hp
        _ = worlds[0].units.add(Unit(hp=turn))
        for unit in worlds[0].units:
            if unit.hp == 250: break
            scored(ref worlds[0], 1)
        for ref unit in worlds[0].units: unit.hp += 1
    stdout.print(worlds[0].score, len(worlds[0].nums), len(worlds[0].units))
    mut named = {"a": filled()}
    for turn in range(20):
        for unit in named["a"].units: named["a"].score += unit.hp
        _ = named["a"].units.add(Unit(hp=turn))
        named["a"].nums[turn] = total(named["a"].nums, turn % 2 == 0)
    stdout.print(named["a"].score, named["a"].nums[:3])
    mut shop = Shop({f"item {n}, by its whole name": f"held under {n}, at length" for n in range(100)})
    for turn in range(20):
        key = f"item {turn}, by its whole name"
        names = shop.names
        for at in range(100):
            if names[key] == "nothing": break
            sold(ref shop, len(names[key]))
        shop.names[key] = f"changed at {turn}, at length too"
    stdout.print(shop.sold, len(shop.names))
"#;
    assert_eq!(
        printed_by("loop_lets_go", source)?,
        "898140 320\n1859420 320 320\n898140 [19900, 64750, 104549]\n47000 100\n"
    );
    let counts = counts_of("loop_lets_go_counts", source)?;
    assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

/// A value looked into once, its length, an item or a `bool` in it, and then kept somewhere, was held
/// by its first name until the function left. So the next change where it was kept copied it whole.
#[test]
fn keeping_a_value_after_looking_into_it_copies_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"struct Inner:
    keys: list[int]
    flag = False
    at = 3

struct Node:
    held: Inner
    at = 0

enum Value:
    Off
    Table(held: Inner)

def fresh(n: int) -> Inner:
    return Inner(keys=list(range(500 + n)))

def in_a_struct(n: int) -> int:
    got = fresh(n)
    seen = len(got.keys)
    mut node = Node(held=got)
    node.held.keys.append(n)
    return seen + len(node.held.keys)

def in_a_list(n: int) -> int:
    got = fresh(n)
    if got.flag: return 0
    mut many = [got]
    many[0].keys.append(n)
    return len(many[0].keys)

def in_a_dict(n: int) -> int:
    got = fresh(n)
    if got.keys[n] == 1: return 0
    mut named: dict[int, Inner] = {}
    named[n] = got
    named[n].keys.append(n)
    return len(named[n].keys)

def written_over(ref many: list[Inner], n: int) -> int:
    got = fresh(n)
    first = got.keys[0] + got.at
    many[0] = got
    many[0].keys.append(n)
    return first + len(many[0].keys)

def in_a_case(n: int) -> int:
    got = fresh(n)
    seen = len(got.keys)
    mut value = Value.Table(held=got)
    match value:
        case .Table(ref held): held.keys.append(n)
        case .Off: return seen
    match value:
        case .Table(held): return seen + len(held.keys)
        case .Off: return 0

def under_a_name(n: int) -> int:
    got = fresh(n)
    seen = len(got.keys)
    mut mine = got
    mine.keys.append(n)
    return seen + len(mine.keys)

def main(stdout: Stdout):
    mut totals = [0] * 6
    mut many = [fresh(0)]
    for n in range(20):
        totals[0] += in_a_struct(n)
        totals[1] += in_a_list(n)
        totals[2] += in_a_dict(n)
        totals[3] += written_over(ref many, n)
        totals[4] += in_a_case(n)
        totals[5] += under_a_name(n)
    stdout.print(totals)
";
    assert_eq!(printed_by("kept_after_looking", source)?, "[20400, 10210, 9708, 10270, 20400, 20400]\n");
    let counts = counts_of("kept_after_looking_counts", source)?;
    assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

/// A change through a tuple's part and a field, either first, or two fields deep in a dict's value,
/// copied the list it changed each time, where one through either alone didn't.
#[test]
fn a_change_through_a_tuples_part_copies_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Bag:
    keys: list[int]

struct Room:
    bag: Bag

struct Node:
    pair: (list[int], int)
    bags: dict[str, (Bag, int)]
    rooms: dict[str, Room]

def filled() -> Bag:
    return Bag(keys=list(range(300)))

def add(ref keys: list[int], n: int):
    keys.append(n)

def main(stdout: Stdout):
    mut both = (filled(), 3)
    mut node = Node(pair=(list(range(300)), 3), bags={"a": (filled(), 2)}, rooms={"a": Room(filled())})
    mut rows = [(filled(), "a")]
    for n in range(20):
        both[0].keys.append(n)
        both[0].keys[n] += 1
        node.pair[0].append(n)
        add(ref node.pair[0], n)
        node.bags["a"][0].keys.append(n)
        node.rooms["a"].bag.keys.append(n)
        rows[0][0].keys.append(n)
        add(ref rows[0][0].keys, n)
    stdout.print(sum(both[0].keys), sum(node.pair[0]), sum(rows[0][0].keys), both[1], rows[0][1])
    stdout.print(sum(node.bags["a"][0].keys), sum(node.rooms["a"].bag.keys))
"#;
    assert_eq!(printed_by("tuples_part", source)?, "45060 45230 45230 3 a\n45040 45040\n");
    let counts = counts_of("tuples_part_counts", source)?;
    assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

/// `in` on a list of whole numbers, bools or plain cases looks through eight items at a time, the
/// last eight again where the length isn't a multiple of eight: each item of a list of any length is
/// found, at either end and past the list's end nothing is, though its room holds what was there.
#[test]
fn an_item_is_found_wherever_it_is_in_a_list_of_any_length() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"enum Phase:
    Wait
    Fight
    Shop
    Done

def wrong(length: int) -> int:
    mut items = list[int]()
    mut big = list[u64]()
    mut small = list[u8]()
    for at in range(length + 3):
        items.append(at * 3 - 4)
        big.append(u64(at) + (u64(1) << 63))
        small.append(u8(at * 3))
    for _ in range(3):
        items.discard(items[-1])
        big.discard(big[-1])
        small.discard(small[-1])
    mut missed = 0
    for at in range(length + 3):
        there = at < length
        if (at * 3 - 4 in items) != there: missed += 1
        if ((u64(at) + (u64(1) << 63)) in big) != there: missed += 1
        if (u8(at * 3) in small) != there: missed += 1
    if length * 3 - 4 in items or -5 in items: missed += 1
    return missed

def phases(length: int) -> int:
    mut kept = [Phase.Wait for _ in range(length)]
    mut on = [False for _ in range(length)]
    mut missed = 0
    if Phase.Shop in kept or True in on: missed += 1
    for at in range(length):
        kept[at] = .Shop
        on[at] = True
        if Phase.Shop not in kept or True not in on: missed += 1
        if Phase.Fight in kept: missed += 1
        kept[at] = .Wait
        on[at] = False
    return missed

def main(stdout: Stdout):
    stdout.print(sum(wrong(length) for length in range(41)))
    stdout.print(sum(phases(length) for length in range(41)))
";
    assert_eq!(printed_by("found_wherever", source)?, "0\n0\n");
    Ok(())
}

/// `in` compares a struct with one float in it as `==` does: `-0.0` is `0.0`, and no number at all
/// is itself. It compared the float's bits, so it missed both.
#[test]
fn a_struct_of_one_float_is_found_as_it_compares() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"struct Wrap:
    x: float

struct Deep:
    wrap: Wrap

struct Small:
    x: f32

def main(stdout: Stdout):
    zero = 0.0
    minus = -zero
    mut wraps = [Wrap(x=5.0)]
    wraps.append(Wrap(x=minus))
    stdout.print(Wrap(x=zero) in wraps, Wrap(x=minus) in wraps, Wrap(x=1.0) in wraps)
    mut deep = [Deep(wrap=Wrap(x=5.0))]
    deep.append(Deep(wrap=Wrap(x=zero)))
    stdout.print(Deep(wrap=Wrap(x=minus)) in deep, Deep(wrap=Wrap(x=2.0)) in deep)
    mut small = [Small(x=5.0)]
    small.append(Small(x=f32(minus)))
    stdout.print(Small(x=f32(zero)) in small, Small(x=2.0) in small)
";
    assert_eq!(printed_by("one_float_found", source)?, "True True False\nTrue False\nTrue False\n");
    Ok(())
}

/// `in` on a list whose items hold blocks of their own, or are one word that isn't a number, finds
/// what a loop comparing each in turn does, in a list that has the item and in one that doesn't.
#[test]
fn in_finds_lists_dicts_and_what_may_be_missing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"enum Phase:
    Wait
    Fight

struct Turn:
    phase: Phase

struct Bag:
    items: list[int]

enum Tree:
    Leaf
    Node(left: Tree, right: Tree)

def by_hand[T: Eq](item: T, items: list[T]) -> bool:
    for each in items:
        if each == item: return True
    return False

## How many of `wanted` a list without one of them, or with all, says wrongly whether it holds.
def differs[T: Eq](wanted: list[T]) -> int:
    mut wrong = 0
    for left_out in range(len(wanted) + 1):
        items = [item for at, item in enumerate(wanted) if at != left_out]
        for at, item in enumerate(wanted):
            if (item in items) != by_hand(item, items) or (item in items) == (at == left_out):
                wrong += 1
    return wrong

def main(stdout: Stdout):
    stdout.print(differs([[1], [2], [1, 2], list[int]()]))
    stdout.print(differs([{"a": 1}, {"a": 2}, {"b": 1}, dict[str, int]()]))
    stdout.print(differs([{1}, {2}, {1, 2}]))
    stdout.print(differs[int?]([1, None, 0, 2]))
    stdout.print(differs[float?]([1.5, None, 0.0, 2.5]))
    stdout.print(differs[str?](["one", None, "", "a name that is longer than a header"]))
    stdout.print(differs([Turn(phase=.Wait), Turn(phase=.Fight)]))
    stdout.print(differs([Bag(items=[1]), Bag(items=[2]), Bag(items=[])]))
    leaf = Tree.Leaf
    stdout.print(differs([leaf, Tree.Node(leaf, leaf), Tree.Node(.Node(leaf, leaf), leaf)]))
    stdout.print(differs([(1, "a"), (1, "b"), (2, "a")]))
"#;
    assert_eq!(printed_by("found_in_blocks", source)?, "0\n".repeat(10));
    Ok(())
}

/// `in` on a list of floats, strings or structs of these compares each item as `==` does, without
/// the runtime: at any length and place it finds what a loop comparing each in turn does.
#[test]
fn in_finds_what_a_loop_of_comparisons_does() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Spot:
    x: int
    y: float

struct Held:
    name: str
    spot: Spot
    on: bool

def by_hand[T: Eq](item: T, items: list[T]) -> bool:
    for each in items:
        if each == item: return True
    return False

def differs[T: Eq](wanted: list[T], length: int) -> int:
    items = [wanted[at % len(wanted)] for at in range(1, length + 1)]
    return sum(1 for item in wanted if (item in items) != by_hand(item, items))

def main(stdout: Stdout):
    big = 1e308
    nan = big * 10.0 - big * 10.0
    floats = [float(at) for at in range(12)] + [-0.0, nan, big * 10.0]
    long = "a name of more than twenty-three bytes"
    texts = ["", "é"] + ["n" * at for at in range(20, 27)] + [long, long + "!"]
    spots = [Spot(x=at // 3, y=float(at)) for at in range(9)] + [Spot(x=0, y=-0.0), Spot(x=0, y=nan)]
    mut held = list[Held]()
    for text in texts:
        for spot in spots:
            held.append(Held(name=text, spot=spot, on=text == long))
    mut wrong = 0
    for length in range(30):
        wrong += differs(floats, length) + differs(texts, length) + differs(spots, length)
        wrong += differs(held, length * 5) + differs([f32(x) for x in floats], length)
    stdout.print(wrong)
    fresh = [text + "" for text in texts]
    stdout.print(long[:] in fresh, nan in floats, nan in [1.0], 0.0 in [-0.0], Spot(x=0, y=0.0) in spots[9:])
"#;
    assert_eq!(printed_by("in_by_comparing", source)?, "0\nTrue True False True True\n");
    Ok(())
}

/// The most or the least of a list of floats is found eight at a time, and one by one where that
/// can't tell: with a NaN, which comes last, and a zero, the first of which is the one given.
#[test]
fn the_most_and_least_of_floats_are_what_comparing_one_by_one_finds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"def one_by_one(items: list[float], most: bool) -> float:
    mut best = items[0]
    for x in items:
        if (x > best if most else x < best): best = x
    return best

def main(stdout: Stdout):
    big = 1e308
    inf = big * 10.0
    nan = inf - inf
    mut wrong = 0
    for length in range(1, 28):
        for odd in [0.0, -0.0, nan, inf, -inf, 99.0, -99.0]:
            for at in range(length):
                for base in [0.0, -7.0, 7.0]:
                    mut items = [base + float(n * 5 % 7) for n in range(length)]
                    items[at] = odd
                    if str(max(items)) != str(one_by_one(items, most=True)): wrong += 1
                    if str(min(items)) != str(one_by_one(items, most=False)): wrong += 1
    stdout.print(wrong)
    stdout.print(max([nan for _ in range(9)]), min([inf for _ in range(9)]), max([-inf for _ in range(9)]))
    stdout.print(max([-0.0 for _ in range(9)] + [0.0]), min([0.0 for _ in range(9)] + [-0.0]))
    stdout.print(max([f32(n) for n in range(20)]))
";
    assert_eq!(printed_by("most_of_floats", source)?, "0\nnan inf -inf\n-0.0 0.0\n19.0\n");
    Ok(())
}

/// `items += more`, `items.extend(more)` and `a + b` for 13 kinds of item: with the list alone,
/// shared, added to itself or empty, in a struct, and under a lock whose block fails.
#[test]
fn lists_are_added_to_lists_of_every_kind_of_item() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "lists_added_to_lists",
        include_str!("../fixtures/lists_added_to_lists.fen"),
        include_str!("../fixtures/lists_added_to_lists.out"),
    )
}

/// `a + b` makes one block with room for both and no more: 1,000 numbers after 1,000, added 100
/// times, take 100 blocks of 2,000. A copy of the first, extended, was moved into a bigger one.
#[test]
fn joining_two_lists_makes_one_block_just_big_enough() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "def main(stdout: Stdout):
    first = [n for n in range(1000)]
    second = [n * 2 for n in range(1000)]
    mut total = 0
    for at in range(ROUNDS):
        both = first + second
        total += both[at] + both[at + 1000]
    stdout.print(total)
";
    let counts = |rounds: &str| {
        let counts = counts_of("two_lists_joined", &source.replace("ROUNDS", rounds))?;
        Ok::<_, std::io::Error>((count(&counts, "allocations"), count(&counts, "allocated_bytes")))
    };
    let ((none, no_bytes), (made, bytes)) = (counts("0")?, counts("100")?);
    let each = (bytes.unwrap_or(0) - no_bytes.unwrap_or(0)) / 100;
    assert_eq!(made.unwrap_or(0) - none.unwrap_or(0), 100);
    assert!((16_000..16_100).contains(&each), "{each} bytes for 2,000 numbers");
    Ok(())
}
