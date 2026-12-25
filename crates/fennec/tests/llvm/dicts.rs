//! Dicts and sets: keys of every kind, lookups and puts, and a put after a lookup.

use std::fmt::Write as _;
use std::process::Command;

use crate::executables::{FENNEC_DEADLINE, Within};

use super::common::{
    both_built_unpinned, count, counts_of, fennec, folder, outcome, printed_and_counts, printed_by,
    prints_holding_nothing, prints_in_both_builds, ready, same_as_expected, same_as_expected_in_both_builds,
    same_as_pinned,
};

/// A dict of structs used every way a dict is prints what it should with each value held in the
/// dict's entry, and ends with nothing held:
/// values of two plain words, of one word, owning a text, a list and a dict, and holding another
/// struct, an optional and narrow numbers, under int, text and float keys. Each is set new and
/// again, read, got, changed where it is, popped, walked, cleared, copied and compared; changed
/// through `ref self` in a struct; changed under a lock that fails, which undoes it, and one that
/// ends; and held in a dict of dicts. A value that's a block and a generic struct's copy too.
#[test]
fn a_dict_of_structs_is_the_same_with_values_in_its_entries() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "dict_values_in_entries",
        include_str!("../fixtures/dict_values_in_entries.fen"),
        include_str!("../fixtures/dict_values_in_entries.out"),
    )
}

/// A struct with no words, no fields or only such a struct as its field, as a dict's value or
/// key, in a list and in a set. A dict holds each in a block of its own with nothing past the
/// header, and copied a word of it in, one past the block's end: a layout's size is a word at
/// least, but there's nothing in place to copy (#2764). It prints what the reference evaluator
/// prints and ends with nothing held; CI's sanitizer job
/// runs it against the instrumented runtime too.
#[test]
fn a_struct_with_no_words_is_copied_into_a_dict_as_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "wordless_structs",
        include_str!("../fixtures/wordless_structs.fen"),
        include_str!("../fixtures/wordless_structs.out"),
    )
}

/// A struct with no fields takes no room in place: first, in the middle and last in a struct,
/// nested inside a struct in a list, as a list's items and as a dict's values, each changed, copied,
/// compared and printed. A field after one was read a word on from where the value has it, past the
/// value's end, and the program printed what lay there or stopped (#2892, #2854). It prints what the
/// reference evaluator prints and ends with nothing held.
#[test]
fn a_struct_with_no_fields_takes_no_room_in_place() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "wordless_in_place",
        include_str!("../fixtures/wordless_in_place.fen"),
        include_str!("../fixtures/wordless_in_place.out"),
    )
}

/// A dict of strings holds each value as its header in the entry, as its keys are, so a value of
/// 23 bytes or fewer needs no block: it prints what it should and ends with nothing held. Short
/// and long values under text, int and float keys are set new and again, grown past a header with
/// `+=`, read, got, popped, walked, listed, copied and changed, compared, cleared, keyed by slices,
/// changed through `ref self` and in a dict of dicts, and under a lock that fails, which undoes it.
#[test]
fn a_dict_of_strings_holds_its_values_as_headers_in_its_entries() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "dict_str_values_in_entries",
        include_str!("../fixtures/dict_str_values_in_entries.fen"),
        include_str!("../fixtures/dict_str_values_in_entries.out"),
    )
}

/// A dict whose values are generators or closures builds and lets each go (#2099). Their blocks went
/// into the runtime's calls as addresses where a word goes, so `opt` refused the program, written
/// out or one value at a time. Each is put in, replaced, got, popped, looped over or called, left
/// unstarted or part done, and the dict cleared. It prints what the reference evaluator prints,
/// with nothing left.
#[test]
fn a_dict_of_generators_or_closures_builds_and_lets_each_go() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing("dict_of_blocks", DICT_OF_BLOCKS, DICT_OF_BLOCKS_PRINTS)
}

const DICT_OF_BLOCKS: &str = r#"# A dict whose values are generators or closures: each is a block the dict owns. They're put in
# written out and one at a time, replaced, got, popped, looped over or called, left unstarted or part
# done, and the dict cleared, with nothing left at the end.

def counting(limit: int) -> Iterator[int]:
    for at in range(limit):
        yield at

def words(text: str) -> Iterator[str]:
    for word in text.split(" "):
        yield word

def run_generators(stdout: Stdout):
    mut held = {"a": counting(3), "b": counting(4)}
    held["c"] = counting(5)
    held["a"] = (each * 10 for each in counting(2))
    stdout.print("held", len(held))
    for name in ["a", "b", "z"]:
        made = held.get(name) else counting(1)
        stdout.print(name, sum(made))
    popped = held.pop("c") else counting(0)
    mut seen = 0
    for each in popped:
        seen += each
        if each == 2:
            break
    stdout.print("popped", seen, len(held))
    mut by_number: dict[int, Iterator[str]] = {}
    for number in range(3):
        by_number[number] = words(f"one two {number}")
    for number, made in by_number.items():
        stdout.print(number, list(made))
    by_number.clear()
    by_number[7] = words("never started")
    stdout.print("left", len(by_number))

def run_closures(stdout: Stdout):
    base = 10
    kept = [1, 2, 3]
    doubled: (int) -> int = (at) => at * 2
    shifted: (int) -> int = (at) => at + base
    counted: (int) -> int = (at) => at + len(kept)
    mut held = {"double": doubled, "shifted": shifted}
    held["counted"] = counted
    held["double"] = counted
    for name, run in held.items():
        stdout.print(name, run(5))
    held.clear()
    held["again"] = shifted
    again = held["again"]
    stdout.print("again", again(2), len(held))

def main(stdout: Stdout):
    run_generators(stdout)
    run_closures(stdout)
"#;

const DICT_OF_BLOCKS_PRINTS: &str = r#"held 3
a 10
b 6
z 0
popped 3 2
0 ["one", "two", "0"]
1 ["one", "two", "1"]
2 ["one", "two", "2"]
left 1
double 8
shifted 15
counted 8
again 12 1
"#;

/// A slice of a text used as a dict's key is found and added with no string made for it only in a
/// dict of one-word values. Which dicts hold their values in their entries is the layouts' to say:
/// a tuple is held in an entry as a struct is, and a dict of tuples took the one-word way, which
/// read a tuple's first word as a value's block and stopped the program with a segmentation fault.
/// A dict of tuples held locally and handed to a function, a dict of structs, and a dict of ints,
/// which keeps the way with no string made. It prints what the reference evaluator prints,
/// with nothing left.
#[test]
fn a_slice_key_into_a_dict_of_tuples_is_made_a_string_first() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "dict_slice_keys_in_entries",
        include_str!("../fixtures/dict_slice_keys_in_entries.fen"),
        include_str!("../fixtures/dict_slice_keys_in_entries.out"),
    )
}

/// A store into a struct's dict goes into the dict the struct holds now. After a lookup in
/// `mine.visits`, `mine = other` and then `mine.visits[key] = fresh` wrote where the lookup had
/// found the key: in the dict `mine` held before, which the caller still had, so the caller's
/// value changed and the new dict never got the key. For a struct's value and a plain word, and
/// where nothing else held the first dict, so the entry written was in a block already let go of.
/// It prints what the reference evaluator prints, and what's left at the end is nothing.
#[test]
fn a_store_after_its_struct_is_replaced_goes_into_the_dict_there_now() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "store_after_dict_replaced",
        include_str!("../fixtures/store_after_dict_replaced.fen"),
        include_str!("../fixtures/store_after_dict_replaced.out"),
    )
}

/// What's appended to a list inside a dict's value can be made in the call, a string, a call's
/// result, a struct, something read from the list itself, and the list is still changed where it
/// is: it's taken out when the append comes, not when it's read, so nothing is out of the dict
/// while the argument is made. Each of those appended to a copy before, and copied the whole list
/// every time: this program made 1,198 copies and copied 11 MB, and now makes none.
#[test]
fn what_is_appended_through_a_dict_is_made_with_no_copy_of_the_list() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("appended_through_a_dict", APPENDED_THROUGH_A_DICT, "900 300 after 899 others\n")?;
    assert_eq!(
        counts_of("appended_through_a_dict_counts", APPENDED_THROUGH_A_DICT)?,
        "copies 0 copied_bytes 0 largest_copy 0 allocations 619 allocated_bytes 142704 live 0"
    );
    Ok(())
}

/// The same append of something with a branch in it, a `?`, an `else` or an `if` in the value,
/// changes the list where it is too, though the append is in a later block than the read (#1871).
/// It prints what the reference evaluator prints, with nothing left, and each kind copies nothing.
#[test]
fn what_is_appended_through_a_dict_may_branch_with_no_copy_of_the_list() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = include_str!("../fixtures/appended_with_a_branch.fen");
    prints_in_both_builds(
        "appended_with_a_branch",
        source,
        include_str!("../fixtures/appended_with_a_branch.out"),
    )?;
    assert!(counts_of("appended_with_a_branch_counts", source)?.ends_with(" live 0"));
    let start = "error Bad:\n    turn: int\n\nstruct Bag:\n    items: list[str]\n\nstruct Shelf:\n    named: dict[str, Bag]\n\ndef made(turn: int) -> str fails Bad:\n    if turn < 0: fail Bad(turn=turn)\n    return f\"made in turn {turn}, long enough for a block of its own\"\n\ndef main(stdout: Stdout) fails Bad:\n    mut shelf = Shelf(named={\"one\": Bag(items=[])})\n    key = \"one\"\n    for turn in range(300):\n        shelf.named[key].items.append(";
    for (name, appended) in [
        ("if", "made(turn)? if turn % 2 == 0 else \"odd, long enough for a block of its own\""),
        ("try", "made(turn)?"),
        ("else", "shelf.named[key].items.get(0) else \"empty, long enough for a block of its own\""),
    ] {
        let counts = counts_of(
            &format!("appended_with_an_{name}"),
            &format!("{start}{appended})\n    stdout.print(len(shelf.named[key].items))\n"),
        )?;
        assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{name}: {counts}");
    }
    Ok(())
}

const APPENDED_THROUGH_A_DICT: &str = r#"struct Mark:
    turn: int
    name: str

struct Bag:
    items: list[str]
    marks: list[Mark]

struct Shelf:
    named: dict[str, Bag]

def made(turn: int) -> str:
    return f"made by a call in turn {turn}, long enough for a block"

def main(stdout: Stdout):
    mut shelf = Shelf(named={"one": Bag(items=[], marks=[])})
    key = "one"
    for turn in range(300):
        shelf.named[key].items.append(f"an f-string in turn {turn}, long enough for a block")
        shelf.named[key].items.append(made(turn))
        shelf.named[key].marks.append(Mark(turn=turn, name="a name long enough for a block of its own"))
        shelf.named[key].items.append(f"after {len(shelf.named[key].items)} others")
    bag = shelf.named[key]
    stdout.print(len(bag.items), len(bag.marks), bag.items[-1])
"#;

/// A put after a lookup under a lock, of a number and of a string held in a block, takes and lets go
/// of the same owners whether it's kept or a failure puts the old value back: twice the rounds hold
/// no more at the end. Held in the entry as its header, the string goes in through the runtime's
/// store of an entry's words, which a failure undoes.
#[test]
fn a_put_where_a_lookup_found_the_key_holds_nothing_more_kept_or_undone() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "error Boom:\n    step: int\n\nstruct Bins:\n    counts: dict[int, int]\n    names: dict[int, str]\n\ndef put(bins: shared Bins, key: int, name: str, failing: bool) fails Boom:\n    lock bins as ref held:\n        held.counts[key] = (held.counts.get(key) else 0) + 1\n        held.names[key] = held.names.get(key) else name\n        if failing:\n            fail Boom(step=key)\n\ndef main(stdout: Stdout, args: Args):\n    rounds = int.parse(args[0]) except InvalidValue(): 0\n    shared bins = Bins(counts={}, names={})\n    mut failed = 0\n    for step in range(rounds):\n        name = f\"name {step}, long enough to be held in a block of its own\"\n        _ = put(bins, key=step % 2, name=name, failing=step % 3 == 0) except Boom():\n            failed += 1\n    lock bins as held:\n        stdout.print(failed, held.counts[0], held.counts[1], held.names[0], held.names[1])\n";
    let dir = folder("lock_found_counts")?;
    let program = dir.join("found.fen");
    std::fs::write(&program, source)?;
    let executable = dir.join("found");
    let mut command = crate::executables::fennec_command();
    command.arg("build").arg(&program).arg("-o").arg(&executable).env("FENNEC_HOME", &dir);
    let built = command.output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let run = |rounds: &str| -> std::io::Result<(String, String)> {
        let ran = Command::new(&executable).arg(rounds).env("FENNEC_COUNTS", "1").output_within()?;
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        let counts = said.lines().find(|line| line.starts_with("copies ")).unwrap_or_default().to_owned();
        Ok((String::from_utf8_lossy(&ran.stdout).into_owned(), counts))
    };
    let (fewer, more) = (run("60")?, run("120")?);
    std::fs::remove_dir_all(&dir)?;
    let names = "name 2, long enough to be held in a block of its own name 1, long enough to be held in a block of its own";
    assert_eq!((fewer.0, more.0), (format!("20 20 20 {names}\n"), format!("40 40 40 {names}\n")));
    let field = |counts: &str, name: &str| {
        counts.split_whitespace().skip_while(|word| *word != name).nth(1).unwrap_or_default().to_owned()
    };
    assert_eq!(field(&fewer.1, "live"), field(&more.1, "live"), "{} / {}", fewer.1, more.1);
    Ok(())
}

/// Under `lock … as ref`, a put of a key that isn't there yet goes through the runtime, which marks
/// the dict for the lock to put back. A put after that, following a lookup of the same key, goes to
/// `fennec_dict_set_found`, which writes the value where the lookup found it, saving the old one
/// first. Ints, bools and floats, a key added by the lock and one there before it. A lock that
/// fails puts back every one of those writes: what it prints counts only the locks that ended.
/// In dev and `--release`, some puts go that way.
#[test]
fn a_put_after_a_lookup_in_a_dict_its_lock_marked_is_written_where_found_and_put_back() -> std::io::Result<()>
{
    if !ready() {
        return Ok(());
    }
    let dir = folder("found_after_marked")?;
    std::fs::write(dir.join("found_after_marked.fen"), FOUND_AFTER_MARKED)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "found_after_marked", how)?;
        // 8 of 30 locks fail. Key 0 ends 7 locks, key 1 7 and key 2 8, each adding 2 to its count
        // and its step to its total; every lock that ends adds a key to the totals, past the 3 it
        // starts with; the flag flips twice a lock; a size doubles twice a lock from 0.5.
        assert_eq!(printed, "8 14 14 16\n99 97 127 25\nFalse 1 8192.0 32768.0\n", "{how:?}");
        assert!(count(&counts, "found_puts").is_some_and(|puts| puts > 0), "{how:?}: {counts}");
        assert!(counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const FOUND_AFTER_MARKED: &str = r#"error Boom:
    step: int

struct Bins:
    counts: dict[int, int]
    totals: dict[int, int]
    flags: dict[str, bool]
    sizes: dict[int, float]

def put(bins: shared Bins, step: int, failing: bool) fails Boom:
    key = step % 3
    lock bins as ref held:
        held.counts[key] = (held.counts.get(key) else 0) + 1
        held.counts[key] = (held.counts.get(key) else 0) + 1
        held.totals[step + 10] = step
        held.totals[key] = (held.totals.get(key) else 0) + step
        held.flags["seen"] = not (held.flags.get("seen") else False)
        held.flags["seen"] = not (held.flags.get("seen") else False)
        held.sizes[key] = (held.sizes.get(key) else 0.5) * 2.0
        held.sizes[key] = (held.sizes.get(key) else 0.5) * 2.0
        if failing:
            fail Boom(step=step)

def main(stdout: Stdout):
    shared bins = Bins(counts={}, totals={0: 0, 1: 0, 2: 0}, flags={}, sizes={})
    mut failed = 0
    for step in range(30):
        _ = put(bins, step=step, failing=step % 4 == 0) except Boom():
            failed += 1
    lock bins as held:
        stdout.print(failed, held.counts[0], held.counts[1], held.counts[2])
        stdout.print(held.totals[0], held.totals[1], held.totals[2], len(held.totals))
        stdout.print(held.flags["seen"], len(held.flags), held.sizes[0], held.sizes[2])
"#;

/// A store after a lookup of the same key in another dict writes the dict it's to, searching it,
/// and leaves the one looked in as it was: a lookup's entry is reused only for its own dict.
#[test]
fn a_store_after_a_lookup_in_another_dict_writes_its_own_dict_not_the_one_looked_in() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "store_after_other_lookup",
        "def main(stdout: Stdout):
    mut first = {\"x\": 1, \"y\": 2}
    mut second = {\"x\": 10, \"y\": 20}
    key = \"x\"
    seen = first.get(key) else 0
    second[key] = seen + 5
    first[key] = seen + 100
    stdout.print(f\"{first} {second}\")
",
        "{\"x\": 101, \"y\": 2} {\"x\": 6, \"y\": 20}\n",
    )
}

/// A put after a lookup of the same key under a lock writes where the lookup found it, with no
/// second search, only when the dict there now is the one it searched: a different key, a
/// different dict, a key worked out again with a side effect, a field set to another dict, a dict
/// grown through another local, and a key's local changed in between each search. Kept, or put
/// back by a failure, every one is right. Built checking proofs.
#[test]
fn a_put_after_a_lookup_reuses_it_only_for_the_same_key_and_dict() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("lock_one_lookup")?;
        let (program, executable) = (dir.join("one.fen"), dir.join("one"));
        std::fs::write(&program, include_str!("../fixtures/lock_one_lookup.fen"))?;
        let built = crate::executables::fennec_command()
            .arg("build")
            .args(how)
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .env("FENNEC_CHECK_PROOFS", "1")
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).output_within()?;
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "2 {0: 6, 1: 40227, 50: 1, 2: 30227, 51: 1, 3: 30233, 52: 1, 4: 30236, 53: 1, 55: 1, 56: 1, 57: 1, 58: 1, \
             60: 1, 61: 1} {3: 31232}\n",
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// A put after the dict grew since its key was looked up writes into the dict as it is now: a
/// lookup's entry in the old block is never used. Built checking proofs, which stop at a put in
/// place whose entry isn't one of the dict's own.
#[test]
fn a_put_after_the_dict_grew_writes_where_the_dict_is_now() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("lock_put_after_growth")?;
        let (program, executable) = (dir.join("grown.fen"), dir.join("grown"));
        std::fs::write(&program, include_str!("../fixtures/lock_put_after_growth.fen"))?;
        let built = crate::executables::fennec_command()
            .arg("build")
            .args(how)
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .env("FENNEC_CHECK_PROOFS", "1")
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).output_within()?;
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "plain 6 41\nlocked 6 41\nlocked dict 6 41\n",
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// A dict only its own lookups and puts hold is put into without checking it's alone, and the
/// dicts something else may hold still copy when they must: copied to another name, passed to a
/// call, kept in a list, or given by a caller. Built checking proofs, so a dict wrongly taken as
/// alone would stop the program.
#[test]
fn a_dict_held_only_by_itself_and_ones_held_twice_give_what_they_should() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"def keep(d: dict[int, int]) -> int:
    return len(d)

def alone(n: int) -> int:
    mut counts: dict[int, int] = {}
    for i in range(n):
        counts[i % 3] = (counts.get(i % 3) else 0) + 1
    return counts[0] * 100 + counts[1] * 10 + counts[2]

def copied(n: int) -> int:
    mut counts: dict[int, int] = {}
    counts[0] = 1
    before = counts
    for i in range(n):
        counts[0] = counts[0] + 1
    return before[0] * 100 + counts[0]

def passed(n: int) -> int:
    mut counts: dict[int, int] = {}
    mut sizes = 0
    for i in range(n):
        counts[i] = i
        sizes += keep(counts)
    return sizes

def kept(n: int) -> int:
    mut counts: dict[int, int] = {}
    counts[0] = 5
    held = [counts]
    for i in range(n):
        counts[0] = counts[0] + 1
    return held[0][0] * 100 + counts[0]

def given(n: int, ref counts: dict[int, int]) -> int:
    for i in range(n):
        counts[0] = counts[0] + 1
    return counts[0]

def main(stdout: Stdout):
    stdout.print(alone(10), copied(4), passed(5), kept(3))
    mut outside = {0: 7}
    stdout.print(given(2, ref outside), outside[0])
    return
";
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("dict_alone")?;
        let (program, executable) = (dir.join("alone.fen"), dir.join("alone"));
        std::fs::write(&program, source)?;
        let built = crate::executables::fennec_command()
            .arg("build")
            .args(how)
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .env("FENNEC_CHECK_PROOFS", "1")
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{how:?}: {}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).output_within()?;
        std::fs::remove_dir_all(&dir)?;
        // `alone` counts 4, 3, 3; `copied` leaves `before` at 1; `passed` sums 1 to 5; `kept`
        // leaves the list's dict at 5; `given` changes the caller's dict, as `ref` says.
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "433 105 15 508\n9 9\n",
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// `set.remove` of an item that isn't there gives `None` and leaves the set as it was, and of
/// one that is gives it back, whatever the item is: an int, text held inline, or text in a block of
/// its own.
#[test]
fn removing_what_a_set_lacks_gives_none() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (name, set, key, kept, left) in [
        ("remove_int", "{1, 2}", "3", "1", 1),
        ("remove_str", "{\"a\"}", "\"b\"", "\"a\"", 0),
        ("remove_long", "{\"a\"}", "\"a long string that is held in a block\"", "\"a\"", 0),
    ] {
        let program = format!(
            "def main(stdout: Stdout):
    mut held = {set}
    stdout.print(held.remove({key}), held)
    stdout.print(held.remove({kept}), len(held))
"
        );
        // The item it gives back prints as itself, text without its quotes.
        let given = kept.trim_matches('"');
        let wanted = format!("None {set}\n{given} {left}\n");
        assert_eq!(printed_by(name, &program)?, wanted, "{name}");
    }
    Ok(())
}

/// Sorting by a key that's a tuple, in place or into a new list, keeping equal keys in order.
#[test]
fn sorting_by_tuple_keys_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "tuple_keys",
        r#"struct Unit:
    name: str
    hp: int

def main(stdout: Stdout):
    words = ["bramble", "kit", "ash", "a long word that sits in a block", "kit"]
    stdout.print(sorted(words, key=(word) => (len(word), word)))
    stdout.print(sorted([3, 1, 2], key=(n) => (n % 2, -n)))
    stdout.print(sorted([1.5, -2.5], key=(x) => (x, 1)))
    units = [Unit(name="b", hp=2), Unit(name="a", hp=2), Unit(name="c", hp=1), Unit(name="d", hp=2)]
    stdout.print(sorted(units, key=(unit) => (unit.hp, unit.name)))
    stdout.print(sorted(units, key=(unit) => (unit.hp, 0)))
    mut changing = [5, 3, 9, 1]
    kept = changing
    changing.sort(key=(n) => (n % 3, n))
    stdout.print(changing, kept)
    empty: list[int] = []
    stdout.print(sorted(empty, key=(n) => (n, n)))
    stdout.print(words)
"#,
    )
}

/// Dicts whose values are blocks, with what's done to them.
#[test]
fn dicts_of_blocks_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "dict_values",
        r#"struct Book:
    title: str
    pages: dict[str, list[int]]

def main(stdout: Stdout):
    mut lists = {"a": [1, 2], "b": []}
    lists["c"] = [3]
    copied = lists
    lists["a"] = [9]
    stdout.print(lists, copied, lists["a"], copied["a"][1], len(lists))
    lists["c"].append(4)
    stdout.print(lists["c"], copied["c"])
    stdout.print(lists.get("c"), lists.get("nope"), "a" in lists, "z" in lists)
    stdout.print(lists.keys(), lists.values(), lists.items())
    for key, value in lists.items():
        stdout.print(key, value, len(value))
    stdout.print(lists.pop("a"), lists)
    mut by_int = {1: ["one"], 2: ["two", "too"]}
    by_int[3] = ["three"]
    stdout.print(by_int, by_int[2][1], by_int == {1: ["one"]}, by_int == by_int)
    mut nested = {"x": {"y": [1]}}
    nested["z"] = {}
    nested["z"]["w"] = [2]
    stdout.print(nested, nested["x"]["y"], nested["z"]["w"][0])
    mut sets = {"s": {1, 2}}
    sets["t"] = {3}
    stdout.print(sets, 1 in sets["s"])
    mut raw = {"b": bytes([1, 2])}
    raw["c"] = "hi".encode()
    stdout.print(raw, len(raw["c"]))
    book = Book(title="t", pages={"one": [1], "two": [2, 2]})
    stdout.print(book, book.pages["two"], book.pages.keys())
    mut empty: dict[str, list[int]] = {}
    empty.clear()
    stdout.print(empty, empty.get("a"), len(empty))
    mut grown: dict[int, list[int]] = {}
    for at in range(100):
        grown[at] = [at, at + 1]
    stdout.print(grown[99], len(grown), sum(sum(items) for items in grown.values()))
"#,
    )
}

/// `scores.get(team).get(player) else 0`, the tour's chain: a `dict.get` called on what may be
/// missing gives an optional of its own, and the chain's `None` and its own are one. It checked,
/// and stopped the build: "`dict.get` gives a Int" (#2913). Here an int, a text in a block, three
/// deep, after a field, and in a loop, with what the reference evaluator prints and nothing left.
#[test]
fn a_dict_get_at_the_end_of_a_chain_through_something_missing_gives_what_it_holds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = ("dict_get_chained", DICT_GET_CHAINED);
    let wanted =
        "3 0\n0 0\na captain long enough to need a block of its own ?\nnone\n7 -1\nscout -\n-\n415\n";
    prints_in_both_builds(name, source, wanted)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

const DICT_GET_CHAINED: &str = r#"struct Unit:
    name: str
    tags: dict[str, str]

def score_of(scores: dict[str, dict[str, int]], team: str, player: str) -> int:
    return scores.get(team).get(player) else 0

def main(stdout: Stdout):
    scores = {"red": {"ash": 12, "vex": 3}, "blue": {}}
    stdout.print(score_of(scores, team="red", player="vex"), score_of(scores, team="red", player="kai"))
    stdout.print(score_of(scores, team="blue", player="vex"), score_of(scores, team="green", player="vex"))
    titles = {"red": {"ash": "a captain long enough to need a block of its own"}}
    stdout.print(titles.get("red").get("ash") else "?", titles.get("red").get("vex") else "?")
    stdout.print(titles.get("gold").get("ash") else "none")
    deep = {"a": {"b": {"c": 7}}}
    stdout.print(deep.get("a").get("b").get("c") else -1, deep.get("a").get("x").get("c") else -1)
    units = {1: Unit(name="ash", tags={"role": "scout"})}
    stdout.print(units.get(1).tags.get("role") else "-", units.get(1).tags.get("rank") else "-")
    stdout.print(units.get(2).tags.get("role") else "-")
    mut total = 0
    for team in ["red", "blue", "green"]:
        for player in ["ash", "vex"]:
            total += scores.get(team).get(player) else 100
    stdout.print(total)
"#;

/// Keys of two ints, a line each, made so a dict's fast hash, under seed 0, is 0 for all of them:
/// each one's second int is what's been hashed when it's reached, which it then undoes.
fn keys_that_all_collide(count: u64) -> String {
    let mut keys = String::new();
    for first in 1..=count {
        let second = fold(2 ^ first);
        assert_eq!(fast_hash(2, &[first, second]), 0);
        let _ = writeln!(keys, "{first} {}", second.cast_signed());
    }
    keys
}

/// Keys chosen to collide stop being slow once a dict sees it: the first long probe makes it hash
/// them another way. Quadratic, these keys take minutes; the deadline is far from either time.
#[test]
fn keys_made_to_collide_dont_slow_a_dict_down() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("colliding_keys")?;
    let program = dir.join("colliding.fen");
    std::fs::write(
        &program,
        r#"struct Pair:
    first: int
    second: int

def key_in(seen: dict[Pair, int], key: Pair) -> bool:
    return key in seen

def read(line: str) -> Pair:
    parts = line.split(" ")
    return Pair(int.parse(parts[0]).expect("a number"), int.parse(parts[1]).expect("a number"))

def main(stdout: Stdout, stdin: Stdin):
    mut seen: dict[Pair, int] = {}
    mut order = 0
    keys = [read(line) for line in stdin.lines()]
    for key in keys:
        seen[key] = order
        order += 1
    total = sum(seen[key] for key in keys)
    stdout.print(len(seen), total, key_in(seen, keys[0]), key_in(seen, Pair(1, 1)))
"#,
    )?;
    let run = crate::executables::fennec_command()
        .arg("run")
        .arg(&program)
        .env("FENNEC_HASH_SEED", "0")
        .output_given(keys_that_all_collide(300_000).as_bytes(), std::time::Duration::from_secs(50))?;
    assert_eq!(String::from_utf8_lossy(&run.stderr), "");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "300000 44999850000 True False\n");
    Ok(())
}

/// Keys holding sets spread over a dict's table, as a set hashes by what it holds. Before, every set
/// of one length had one hash, in the fast hash and the strong one alike, so 16,000 keys each
/// holding a set of one int took 47 seconds to add, and this many minutes.
#[test]
fn keys_holding_sets_dont_slow_a_dict_down() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("keys_holding_sets")?;
    let program = dir.join("holding_sets.fen");
    std::fs::write(
        &program,
        r"def main(stdout: Stdout):
    mut seen: dict[tuple[set[int], int], int] = {}
    for number in range(60000):
        seen[({number}, 0)] = number
    stdout.print(len(seen), seen[({59999}, 0)], ({60000}, 0) in seen)
",
    )?;
    let run = crate::executables::fennec_command()
        .arg("run")
        .arg(&program)
        .output_given(b"", std::time::Duration::from_secs(50))?;
    assert_eq!(String::from_utf8_lossy(&run.stderr), "");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "60000 59999 False\n");
    Ok(())
}

/// A recorded run hashes with a fixed seed, but its keys made to collide under it go to the strong
/// hash, whose key is random in the recording and in the replay alike. Keys go in the order they
/// were added whatever they hash to, so the replay prints what the recording did.
#[test]
fn keys_made_to_collide_replay_as_they_ran_with_the_strong_hashs_key_random() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("colliding_replayed")?;
    let program = dir.join("colliding.fen");
    std::fs::write(
        &program,
        r#"struct Pair:
    first: int
    second: int

def main(stdout: Stdout, stdin: Stdin):
    mut seen: dict[Pair, int] = {}
    mut order = 0
    for line in stdin.lines():
        parts = line.split(" ")
        seen[Pair(int.parse(parts[0]).expect("a number"), int.parse(parts[1]).expect("a number"))] = order
        order += 1
    stdout.print(len(seen), sum(seen.values()))
    stdout.print([key for key in seen][:5])
    stdout.print([seen[key] for key in seen][-5:])
"#,
    )?;
    let log = dir.join("colliding.log");
    let recorded = crate::executables::fennec_command()
        .args(["run", "--no-test", "--record", &log.to_string_lossy()])
        .arg(&program)
        .output_given(keys_that_all_collide(20_000).as_bytes(), std::time::Duration::from_secs(50))?;
    assert!(recorded.status.success(), "{}", String::from_utf8_lossy(&recorded.stderr));
    let printed = String::from_utf8_lossy(&recorded.stdout).into_owned();
    assert!(printed.starts_with("20000 199990000\n"), "{printed}");
    let replayed =
        crate::executables::fennec_command().args(["replay", &log.to_string_lossy()]).output_within()?;
    assert!(replayed.status.success(), "{}", String::from_utf8_lossy(&replayed.stderr));
    assert_eq!(String::from_utf8_lossy(&replayed.stdout), printed);
    Ok(())
}

/// `count` values of `next` whose hash, by `hash`, is zero in its low 11 bits, so a dict with 2048
/// slots or fewer gives them all one first slot.
fn colliding<T>(count: usize, hash: impl Fn(&T) -> u64, next: impl Fn(u64) -> T) -> Vec<T> {
    (0..).map(next).filter(|value| hash(value).trailing_zeros() >= 11).take(count).collect()
}

/// The fast hash of words, under seed 0, as the runtime and compiled code work it out.
fn fast_hash(count: u64, words: &[u64]) -> u64 {
    words.iter().fold(count, |hash, word| fold(hash ^ word)) >> 1
}

/// One step of the fast hash: the two halves of a product, one over the other.
fn fold(hash: u64) -> u64 {
    let product = u128::from(hash) * 0x9E37_79B9_7F4A_7C15;
    let half = |bits: u128| u64::try_from(bits & u128::from(u64::MAX)).unwrap_or(0);
    half(product) ^ half(product >> 64)
}

fn fast_text_hash(text: &str) -> u64 {
    let words: Vec<u64> = text
        .as_bytes()
        .chunks(8)
        .map(|chunk| {
            let mut word = [0; 8];
            for (to, from) in word.iter_mut().zip(chunk) {
                *to = *from;
            }
            u64::from_le_bytes(word)
        })
        .collect();
    fast_hash(u64::try_from(text.len()).unwrap_or(0), &words)
}

/// New int keys go into a dict as compiled code adds them itself, while it's alone and has room,
/// and through the runtime when it must grow, when another owner holds it, and through `ref`:
/// into dicts that hold their values in their entries, values holding blocks among them, and dicts
/// of ints. Every key is found again, the order they went in is kept, a copy taken partway keeps
/// only what it had, and nothing's left, in a dev build and with `--release`.
#[test]
fn int_keys_added_natively_are_found_in_order() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "dict_word_keys_added",
        include_str!("../fixtures/dict_word_keys_added.fen"),
        include_str!("../fixtures/dict_word_keys_added.out"),
    )
}

/// New struct keys go into a dict as compiled code adds them itself, while it has room, and through
/// the runtime when it must grow, when another owner holds it, and when the value holds a block:
/// every key is found again, the order they went in is kept, and a copy taken partway keeps only
/// what it had, in a dev build and with `--release`.
#[test]
fn struct_keys_added_natively_are_found_in_order() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Cell:
    x: int
    y: int

def main(stdout: Stdout):
    mut seen: dict[Cell, int] = {}
    mut named: dict[Cell, str] = {}
    mut kept: dict[Cell, int] = {}
    for i in range(5000):
        cell = Cell(x=i % 71, y=i // 71)
        seen[cell] = (seen.get(cell) else 0) + i
        if i % 3 == 0:
            named[cell] = f"cell {i}"
        if i == 2500:
            kept = seen
    for i in range(5000):
        cell = Cell(x=i % 71, y=i // 71)
        seen[cell] = (seen.get(cell) else 0) + 1
    mut total = 0
    for cell, count in seen.items():
        total += cell.x * count + cell.y
    first = Cell(x=0, y=0)
    last = Cell(x=4999 % 71, y=4999 // 71)
    order = [cell.x * 100 + cell.y for cell in seen.keys()]
    stdout.print(len(seen), len(kept), len(named), total, seen[first], seen[last], kept.get(last) else -1)
    stdout.print(order[0], order[1], order[4999], named[Cell(x=3 % 71, y=3 // 71)])
"#;
    for how in [&[][..], &["--release"][..]] {
        let (out, err, code) = both_built_unpinned("struct_keys_native", source, how)?;
        assert_eq!(
            (out.as_str(), code),
            ("5000 2501 1667 436784630 1 5000 -1\n0 100 2970 cell 3\n", Some(0)),
            "{how:?}: {err}"
        );
    }
    Ok(())
}

/// A field of a dict's item changed through a copy of the dict another still holds, as
/// `mut units = given` then `units["a"].tags.append(x)`: the item is read out to change and put
/// back, so it owns what it holds, and the dict it goes back into is the copy's own. Taken out as a
/// list's item is, with no owner of its own and the dict still shared, putting it back let go of
/// the list the other dict still held.
#[test]
fn a_dict_items_field_changed_through_a_copy_leaves_the_other_dict_be() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for how in [&[][..], &["--release"][..]] {
        let (out, err, code) = both_built_unpinned("dict_item_through_copy", DICT_ITEM_THROUGH_COPY, how)?;
        assert_eq!(
            (out.as_str(), code),
            (
                "400 1050\nUnit(hp=1, tags=[1, 2, 3]) Unit(hp=2, tags=[4, 5, 6])\nUnit(hp=1, tags=[1, 2, 3, 7]) Unit(hp=20, tags=[4, 5, 6]) Unit(hp=1, tags=[1, 2, 3]) Unit(hp=2, tags=[4, 5, 6])\n",
                Some(0)
            ),
            "{how:?}: {err}"
        );
    }
    Ok(())
}

const DICT_ITEM_THROUGH_COPY: &str = r#"struct Unit:
    hp: int
    tags: list[int]

    def grown_by(ref self, values: list[int]):
        for value in values:
            self.tags.append(value)

def appended(given: dict[str, Unit], at: int) -> int:
    mut units = given
    units["a"].tags.append(at)
    return len(units["a"].tags)

def doubled(given: dict[str, Unit], at: int) -> int:
    mut units = given
    key = "a" if at % 2 == 0 else "b"
    units[key].tags.append(at)
    own = units[key].tags
    units[key].grown_by(own)
    units[key].hp += 1
    return len(units[key].tags) + units[key].hp

def main(stdout: Stdout):
    given = {"a": Unit(1, [1, 2, 3]), "b": Unit(2, [4, 5, 6])}
    stdout.print(sum(appended(given, x) for x in range(100)), sum(doubled(given, x) for x in range(100)))
    stdout.print(given["a"], given["b"])
    mut mine = given
    mine["a"].tags.append(7)
    mine["b"].hp = 20
    stdout.print(mine["a"], mine["b"], given["a"], given["b"])
"#;

/// A dict that has changed to its strong hash still finds every kind of key that compiled code looks
/// up itself, and keeps working when it's copied and when keys come out. If compiled code and the
/// runtime hashed a key differently for it, these lookups would miss.
#[test]
fn a_dict_that_changed_its_hash_finds_every_kind_of_key() -> std::io::Result<()> {
    const COUNT: usize = 1100;
    if !ready() {
        return Ok(());
    }
    let short = colliding(COUNT, |text: &String| fast_text_hash(text), |at| format!("{at:08x}"));
    let long = colliding(
        COUNT,
        |text: &String| fast_text_hash(text),
        |at| format!("a key too long to be held inline {at:08x}"),
    );
    let pairs = colliding(COUNT, |b: &u64| fast_hash(2, &[1, *b]), |at| at);
    let mut input = String::new();
    for key in short.iter().chain(&long) {
        input.push('T');
        input.push_str(key);
        input.push('\n');
    }
    for b in &pairs {
        input.push('P');
        input.push_str(&b.to_string());
        input.push('\n');
    }
    let dir = folder("strong_dict")?;
    let program = dir.join("strong.fen");
    std::fs::write(
        &program,
        r#"struct Pair:
    first: int
    second: int

def main(stdout: Stdout, stdin: Stdin):
    lines = stdin.lines()
    mut texts: dict[str, int] = {}
    mut pairs: dict[Pair, int] = {}
    for line in lines:
        if line.startswith("T"):
            key = line[1:]
            texts[key] = len(key)
        else:
            pairs[Pair(first=1, second=int.parse(line[1:]).expect("a number"))] = 1
    mut whole = 0
    mut sliced = 0
    mut paired = 0
    for line in lines:
        if line.startswith("T"):
            key = line[1:]
            whole += texts[key]
            sliced += texts.get(line[1:]) else 0
        else:
            paired += pairs[Pair(first=1, second=int.parse(line[1:]).expect("a number"))]
    missing = "not one of them" in texts
    mut copied = texts
    copied["added to the copy"] = 1
    copied["and another"] = 2
    _ = copied.pop("added to the copy") else 0
    stdout.print(len(texts), len(copied), whole, sliced, paired, missing, len(pairs))
"#,
    )?;
    let run = crate::executables::fennec_command()
        .arg("run")
        .arg(&program)
        .env("FENNEC_HASH_SEED", "0")
        .output_given(input.as_bytes(), std::time::Duration::from_secs(50))?;
    assert_eq!(String::from_utf8_lossy(&run.stderr), "");
    let total: usize = short.iter().chain(&long).map(String::len).sum();
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        format!("{} {} {total} {total} {COUNT} False {COUNT}\n", 2 * COUNT, 2 * COUNT + 1)
    );
    Ok(())
}

/// The seed changes nothing a program can see: a dict and a set go in the order keys were added.
#[test]
fn a_dicts_order_is_the_same_for_every_seed() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("seeds")?;
    let program = dir.join("seeds.fen");
    std::fs::write(
        &program,
        "def main(stdout: Stdout):
    mut counts: dict[str, int] = {}
    mut seen: set[int] = set()
    for number in range(200):
        counts[str(number * 7919 % 1009)] = number
        seen.add(number * 104729 % 7907)
    stdout.print(counts)
    stdout.print(seen)
",
    )?;
    let with_seed = |seed: Option<&str>| {
        let mut command = crate::executables::fennec_command();
        command.arg("run").arg(&program);
        if let Some(seed) = seed {
            command.env("FENNEC_HASH_SEED", seed);
        }
        command
            .output_within()
            .map(|run| (String::from_utf8_lossy(&run.stdout).into_owned(), run.status.success()))
    };
    let first = with_seed(Some("1"))?;
    assert!(first.1 && first.0.len() > 100, "{first:?}");
    assert_eq!(first, with_seed(Some("987654321"))?);
    assert_eq!(first, with_seed(None)?);
    Ok(())
}

/// Sets and dicts of sized numbers, which are held as ints: a `set[u8]`, a `dict[str, u8]` whose
/// value is added to in place, and a `dict[i16, i32]`.
#[test]
fn sets_and_dicts_of_sized_numbers() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "sized_sets_dicts",
        r#"def main(stdout: Stdout):
    mut small = set[u8]()
    zero: u8 = 0
    for n in [1, 2, 255, 2]:
        from_value = u8.from(n) except InvalidValue(): zero
        small.add(from_value)
    two: u8 = 2
    three: u8 = 3
    stdout.print(sorted(list(small)), two in small, three in small, len(small))
    mut counts = dict[str, u8]()
    a: u8 = 1
    big: u8 = 200
    counts["a"] = a
    counts["b"] = big
    counts["b"] += 50
    stdout.print(counts, counts["b"], "z" in counts)
    mut by = dict[i16, i32]()
    low: i16 = -300
    wide: i32 = 70000
    by[low] = wide
    stdout.print(by[low], by)
"#,
        "[1, 2, 255] True False 3\n{\"a\": 1, \"b\": 250} 250 False\n70000 {-300: 70000}\n",
    )
}

/// Sets and dicts of `u64`s and `f32`s, keys and values, which have words of their own: a `u64` past
/// `int`'s top is shown unsigned, and an `f32` as the shortest text that reads back as it, `0.1`
/// rather than a double's `0.10000000149011612`.
#[test]
fn sets_and_dicts_of_u64s_and_f32s() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "u64_f32_sets_dicts",
        r#"def main(stdout: Stdout):
    one: u64 = 1
    five: u64 = 5
    big: u64 = (one << 63) + five
    mut seen = set[u64]()
    seen.add(big)
    seen.add(one)
    seen.add(big)
    stdout.print(len(seen), big in seen, seen)
    mut names = dict[u64, str]()
    names[big] = "top"
    names[one] = "one"
    stdout.print(names[big], names)
    tenth: f32 = 0.1
    half: f32 = 0.5
    mut weights = dict[str, f32]()
    weights["a"] = tenth
    weights["b"] = half
    stdout.print(weights, weights["a"])
    mut fs = set[f32]()
    fs.add(tenth)
    fs.add(tenth)
    stdout.print(fs, tenth in fs, half in fs)
    mut counts = dict[f32, u64]()
    counts[tenth] = big
    stdout.print(counts)
"#,
        "2 True {9223372036854775813, 1}\ntop {9223372036854775813: \"top\", 1: \"one\"}\n{\"a\": 0.1, \"b\": 0.5} 0.1\n{0.1} True False\n{0.1: 9223372036854775813}\n",
    )
}

/// Dicts and sets keyed by `bool`, which is a key word of its own, shown `True` and `False`: set,
/// read, grown, popped, compared, walked, with values of every kind of word, a `Counter` of them,
/// and a comprehension. Each checked, and stopped the build: "it uses a Dict(Bool, Int)" (#2922).
/// It prints what the reference evaluator prints, with nothing left.
#[test]
fn dicts_and_sets_keyed_by_bools() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = ("bool_keys", BOOL_KEYS);
    let wanted = "{True: 11, False: 2} 11 2 True 2\n[True, False] [11, 2] [(True, 11), (False, 2)]\nTrue 11\nFalse 2\n11 {False: 2}\n{False: \"no, and long enough to need a block of its own\", True: \"yes\"} True\n{True} False 1\nCounter({True: 2, False: 1}) 2 2\n{True: 4, False: 3}\n";
    prints_in_both_builds(name, source, wanted)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

const BOOL_KEYS: &str = r#"from std.collections import Counter

def main(stdout: Stdout):
    mut seen = {True: 1}
    seen[False] = 2
    seen[True] += 10
    stdout.print(seen, seen[True], seen.get(False) else 0, True in seen, len(seen))
    stdout.print(seen.keys(), seen.values(), seen.items())
    for flag, count in seen.items():
        stdout.print(flag, count)
    stdout.print(seen.pop(True), seen)
    mut names: dict[bool, str] = {}
    names[False] = "no, and long enough to need a block of its own"
    names[True] = "yes"
    stdout.print(names, names == {True: "yes", False: "no, and long enough to need a block of its own"})
    mut flags = {True, False, True}
    flags.discard(False)
    stdout.print(flags, False in flags, len(flags))
    counted = Counter.of([True, False, True])
    stdout.print(counted, counted[True], len(counted))
    by_parity = {n % 2 == 0: n for n in range(5)}
    stdout.print(by_parity)
"#;

/// Dicts whose values are plain structs and enums, or `Id`s, with what's done to them.
#[test]
fn dicts_of_plain_values_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "dict_plain_values",
        r#"from std.collections import Table

struct Point:
    x: int
    y: float

struct Named:
    name: str
    tags: list[str]

enum Light:
    Red
    Green
    Amber(seconds: int)

enum Note:
    Empty
    Said(text: str)

struct Home:
    id: int

def main(stdout: Stdout):
    mut points = {"p": Point(x=1, y=2.0)}
    points["q"] = Point(x=3, y=4.0)
    points["p"] = Point(x=5, y=6.0)
    other = points
    points["q"] = Point(x=7, y=8.0)
    stdout.print(points, other, points["p"].x, points == other, points.get("q"), points.get("r"))
    stdout.print(points.values(), points.items(), points.pop("q"), points)
    mut lights = {"go": Light.Green, "wait": Light.Amber(seconds=3)}
    lights["stop"] = .Red
    stdout.print(lights, lights["wait"], lights["go"] == .Green)
    for name, light in lights.items():
        match light:
            case .Red:
                stdout.print(name, "red")
            case .Green:
                stdout.print(name, "green")
            case .Amber(seconds):
                stdout.print(name, seconds)
    mut notes = {1: Note.Said(text="a long note that sits in its own block"), 2: Note.Empty}
    notes[3] = .Said(text="short")
    notes[1] = .Said(text="replaced")
    stdout.print(notes, notes[3])
    stdout.print(notes.pop(1), notes.get(3), notes.values())
    mut people = {"me": Named(name="me", tags=["a"])}
    people["you"] = Named(name="a long name that sits in its own block", tags=[])
    kept = people["you"]
    people["you"] = Named(name="other", tags=["b", "c"])
    stdout.print(people, kept, people["you"].tags[1], people == people)
    mut ids = Table[Home]()
    first = ids.add(Home(id=1))
    second = ids.add(Home(id=2))
    mut links = {first: second}
    links[second] = first
    stdout.print(links[first] == second, links[second] == first, first in links, len(links))
    mut homes = {"first": first}
    homes["second"] = second
    stdout.print(homes["second"] == second, homes.get("nope") is None, len(homes))
"#,
    )
}

#[test]
fn dicts_sets_closures_and_tuples_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "collections",
        r#"struct Key:
    x: int
    y: int

def twice(n: int, change: (int) -> int) -> int:
    return change(change(n))

def main(stdout: Stdout):
    mut counts: dict[int, int] = {}
    for i in range(50):
        counts[i % 7] = (counts.get(i % 7) else 0) + i
    stdout.print(counts[3], len(counts), 3 in counts, 99 in counts, (counts.get(99) else -1))
    shared = counts
    counts[3] = 0
    stdout.print(counts[3], shared[3])
    mut words: dict[str, int] = {"a": 1}
    for word in ["fox", "fennec", "fox", "a"]:
        words[word] = (words.get(word) else 0) + 1
    for name, count in sorted(words.items()):
        stdout.print(name, count)
    mut keys: dict[Key, int] = {}
    keys[Key(x=1, y=2)] = 5
    keys[Key(x=1, y=2)] = 6
    keys[Key(x=2, y=2)] = 7
    stdout.print(keys[Key(x=1, y=2)], len(keys), Key(x=9, y=9) in keys)
    mut seen = {1, 2}
    seen.add(2)
    seen.add(3)
    stdout.print(len(seen), 3 in seen, 4 in seen)
    offset = 3
    stdout.print(twice(1, (n) => n * 2 + offset))
    pairs = [(1, "one"), (2, "two")]
    for number, name in pairs:
        stdout.print(number, name)
    for at, value in enumerate([5.5, 6.5]):
        stdout.print(at, value)
    for a, b in zip([1, 2, 3], ["x", "y"]):
        stdout.print(a, b)
    stdout.print(sum([1, 2, 3]), sum([0.5, 1.5]), all([True, False]), any([False, True]))
    mut stack = [1, 2, 3]
    stdout.print(stack.pop(), len(stack))
    stdout.print(sorted([3, 1, 2])[0], sorted(["b", "a"], key=(s) => s)[0])
    mut text = "abc"
    text += "def"
    stdout.print(text, len(text), text[1:3], "bc" in text, text < "b")
    zeros = [0 for _ in range(5)]
    mut flags = [False for _ in range(3)]
    flags[1] = True
    mut none = [0 for _ in range(0 - 2)]
    none.append(7)
    stdout.print(len(zeros), zeros[4], flags, none)
    first = "abc"
    stdout.print("a" < "b", "ab" < "a", "" < "a", first <= "abc", "é" > "z", "abcdefghij" < "abcdefghik", "b" >= "abc")
    maybe: int? = None
    other: int? = 5
    stdout.print(maybe is None, other is None)
    if other is not None:
        stdout.print(other + 1)
"#,
    )?;
    same_as_pinned(
        "missing",
        "def main(stdout: Stdout):\n    d = {1: 2}\n    stdout.print(d[1])\n    stdout.print(d[3])\n",
    )
}

/// Counting into a key the dict hasn't got, with `+=`, stops the program saying how to count into a
/// key that may not be there yet, or to count with a `Counter`; a string key in a header and an int
/// key both.
#[test]
fn counting_into_a_missing_key_says_how_to_start_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (name, key) in [("count_missing_text", "\"fox\""), ("count_missing_int", "7")] {
        let source = format!(
            "def main(stdout: Stdout):\n    mut counts = {{{key}: 1}}\n    counts[{key}] += 1\n    stdout.print(counts[{key}])\n    other = {key}\n    counts[other] += 1\n    stdout.print(counts)\n"
        );
        let source = source.replace("other = \"fox\"", "other = \"hen\"").replace("other = 7", "other = 8");
        let (out, err, code) = both_built_unpinned(name, &source, &[])?;
        assert_eq!((out.as_str(), code), ("2\n", Some(1)), "{err}");
        assert!(err.contains("the dict has no key"), "{err}");
        assert!(
            err.contains(
                "help: use `d.get(key)`, which gives None instead, or, to count, a `Counter`, which starts from 0"
            ),
            "{err}"
        );
    }
    Ok(())
}

/// Floats as keys have one equality: `-0.0` is `0.0`, and every NaN is the same, with the key
/// kept as it was first written.
#[test]
fn float_keys_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "float_keys",
        r#"from std.math import sqrt

def main(stdout: Stdout):
    mut floats = {1.5, 2.5}
    stdout.print(floats, 1.5 in floats, 3.5 in floats, len(floats), sorted(floats), sorted({"b", "a"}))
    floats.add(1.5)
    floats.add(3.5)
    floats.discard(2.5)
    stdout.print(floats, len(floats), list(floats), sum(x for x in floats))
    zero = 0.0
    mut zeros = {zero}
    negative = -zero
    stdout.print(negative in zeros, zero in zeros)
    zeros.add(negative)
    stdout.print(zeros, len(zeros))
    mut signed = {negative}
    signed.add(zero)
    stdout.print(signed, len(signed), zero in signed)
    nan = 1e300 * 1e300 - 1e300 * 1e300
    mut nans = {nan}
    nans.add(nan)
    nans.add(-nan)
    stdout.print(len(nans), nan in nans, -nan in nans, 1.0 in nans)
    mut named = {1.5: "a", 2.5: "b"}
    named[1.5] = "c"
    named[0.0] = "z"
    stdout.print(named, named[1.5], named[negative], named.get(9.5), named.keys(), named.values())
    stdout.print(named.pop(2.5), named, {1.5, 2.5} == {2.5, 1.5})
    mut counts: dict[float, int] = {}
    for at in range(100):
        key = float(at % 7) / 2.0
        counts[key] = (counts.get(key) else 0) + 1
    stdout.print(len(counts), counts[0.0], counts[3.0])
"#,
    )
}

/// Keys that hold strings or floats go by what they hold, not by their words.
#[test]
fn keys_holding_strings_and_floats_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected(
        "keys_by_value",
        r#"struct Named:
    id: int
    name: str

enum Tag:
    Plain
    Label(text: str)

def joined(a: str, b: str) -> str:
    return a + b

def main(stdout: Stdout):
    mut pairs = {(1, "one"): [1], (2, "a long string in its own block"): [2]}
    long = joined("a long string ", b="in its own block")
    stdout.print(pairs[(1, "one")], pairs[(2, long)], (2, long) in pairs, (3, long) in pairs)
    pairs[(2, long)] = [9]
    pairs[(3, joined("th", b="ree"))] = [3]
    kept = pairs
    pairs[(4, "four")] = []
    stdout.print(pairs, len(pairs), len(kept), pairs.get((3, "three")), pairs.get((9, "no")))
    stdout.print(pairs.pop((1, "one")), pairs.keys(), kept == pairs, kept == kept)
    for key, value in pairs.items():
        stdout.print(key, value)
    mut people = {Named(id=1, name="ann"): 1}
    people[Named(id=2, name=joined("b", b="ob"))] = 2
    stdout.print(people[Named(id=2, name="bob")], Named(id=1, name="ann") in people, len(people))
    mut tags = {Tag.Plain, Tag.Label(text="x"), Tag.Label(text="x")}
    tags.add(Tag.Label(text=joined("y", b="z")))
    tags.discard(Tag.Label(text="x"))
    stdout.print(tags, len(tags), Tag.Label(text="yz") in tags, Tag.Plain in tags)
    zero = 0.0
    mut floats = {(zero, 1): "a"}
    floats[(-zero, 1)] = "b"
    floats[(1.5, 2)] = "c"
    stdout.print(floats, len(floats), floats[(-zero, 1)])
    mut grown: dict[(int, str), int] = {}
    for at in range(200):
        grown[(at % 20, f"key {at % 20}")] = at
    stdout.print(len(grown), grown[(7, "key 7")], grown[(19, "key 19")])
"#,
    )
}

/// Floats as keys hash as they compare: `-0.0` is `0.0`, and NaN is one key.
#[test]
fn float_keys_hash_as_decided() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "def main(stdout: Stdout):
    zero = 0.0
    minus = -zero
    nan = 1e300 * 1e300 - 1e300 * 1e300
    mut zeros = {zero}
    stdout.print(minus in zeros)
    zeros.add(minus)
    stdout.print(len(zeros), {zero, 1.0} == {minus, 1.0})
    mut nans = {nan}
    nans.add(-nan)
    stdout.print(len(nans), -nan in nans)
    named = {zero: 1}
    stdout.print(named.get(minus), named[minus])
    stdout.print([zero, nan] == [minus, -nan])
";
    let dir = folder("float_keys_hashed")?;
    let program = dir.join("keys.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("keys"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(ran.0, "True\n1 True\n1 True\n1 1\nTrue\n", "{}", ran.1);
    Ok(())
}

/// A struct, enum or union holding a float is a key, and hashes as `==` has it: `-0.0` is `0.0`
/// and every NaN is one key, in a `float` field or an `f32` one, at run time and in a constant
/// worked out while compiling. An enum with an `f32` field compared by its bits, so
/// `.At(value=f32(0.0)) == .At(value=f32(-0.0))` was `False`, and a struct with one was two keys.
#[test]
fn keys_holding_floats_hash_as_they_compare_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "float_field_keys",
        r#"struct Point:
    x: float
    y: float

struct Small:
    at: f32

enum Reading32:
    At(value: f32)
    Gone

enum Reading:
    Level(value: float)
    Off

type Mark = Point | str

def nan() -> float:
    big = 1e308 * 10.0
    return big - big

def counted() -> int:
    other = -nan()
    seen = {Point(x=0.0, y=1.0), Point(x=-0.0, y=1.0), Point(x=nan(), y=2.0), Point(x=other, y=2.0)}
    return len(seen)

SEEN = counted()

def main(stdout: Stdout):
    missing = nan()
    other = -missing
    mut names = {Point(x=0.0, y=1.0): "zero"}
    names[Point(x=-0.0, y=1.0)] = "negative zero"
    names[Point(x=missing, y=2.0)] = "nan"
    names[Point(x=other, y=2.0)] = "nan again"
    stdout.print(len(names), names[Point(x=0.0, y=1.0)], names[Point(x=missing, y=2.0)])
    stdout.print(Point(x=-0.0, y=1.0) in names, Point(x=0.5, y=1.0) in names)
    small = {Small(at=f32(0.0)), Small(at=f32(-0.0)), Small(at=f32(missing)), Small(at=f32(other))}
    readings = {Reading.Level(value=-0.0): 1, Reading.Level(value=0.0): 2, Reading.Off: 3}
    marks: set[Mark] = {Point(x=0.0, y=0.0), Point(x=-0.0, y=-0.0), "a"}
    stdout.print(len(small), len(readings), readings[Reading.Level(value=0.0)], len(marks))
    stdout.print(SEEN, counted())
    zero = f32(0.0)
    stdout.print(Reading32.At(value=zero) == .At(value=-zero), Small(at=zero) == Small(at=-zero))
    stdout.print(Reading.Level(value=0.0) == .Level(value=-0.0), Reading32.At(value=f32(missing)) == .At(value=f32(other)))
    sized = {Reading32.At(value=zero): 1, Reading32.At(value=-zero): 2, Reading32.At(value=f32(missing)): 3, Reading32.At(value=f32(other)): 4}
    stdout.print(len(sized), sized[Reading32.At(value=zero)], len({f32(0.0), f32(-0.0), f32(missing), f32(other)}))
"#,
        "2 negative zero nan again\nTrue False\n2 2 2 2\n2 2\nTrue True\nTrue True\n2 2 2\n",
    )
}

/// `mut unit = units[id]`, changed, then `units[id] = unit`, for a `Table` and a list, takes the
/// item out rather than copying it, and still means what a copy means. A copy of the collection
/// kept first keeps what it had. A failure between taking the item and putting it back loses the
/// change, as a copy's would be lost, and leaves the item as it was. A crash halfway under
/// `lock ... as ref` puts back every item.
#[test]
fn an_item_copied_out_and_put_back_means_a_copy() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("copied_out_put_back")?;
    std::fs::write(dir.join("copied_out_put_back.fen"), COPIED_OUT_PUT_BACK)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "copied_out_put_back", how)?;
        assert_eq!(
            printed, "(988, 213) 790\n(950, 190) 190\nrefused too much\n(988, 213)\ncrashed\n(988, 213)\n",
            "{how:?}"
        );
        assert!(counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// An item read out of a `Table` once and put back by its `Id` in a loop that comes round to the
/// put-back again with no read between, as `while True:` with its way out after the put-back
/// makes. Each put-back looks the `Id` up again: one whose item was removed between the turns
/// stops the program there, on its line, and one after the item changed in place, or after the
/// `Table` grew past its room, puts back what was read. It prints what the reference evaluator
/// prints, built either way, with nothing left.
#[test]
fn an_item_put_back_twice_from_one_read_looks_it_up_each_time() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = include_str!("../fixtures/put_back_twice.fen");
    prints_in_both_builds("put_back_twice", source, include_str!("../fixtures/put_back_twice.out"))?;
    assert!(counts_of("put_back_twice_counts", source)?.ends_with(" live 0"));
    // The fuzzer's loop shapes: list items and dict values as well, changed in place, their
    // list popped and appended to, or their dict's key removed between the turns.
    let loops = include_str!("../fixtures/put_back_loops.fen");
    prints_in_both_builds("put_back_loops", loops, include_str!("../fixtures/put_back_loops.out"))?;
    assert!(counts_of("put_back_loops_counts", loops)?.ends_with(" live 0"));
    let removed = "from std.collections import Id, Table\n\nstruct Unit:\n    health: int\n\ndef twice(ref units: Table[Unit], id: Id[Unit]):\n    mut unit = units[id]\n    unit.health -= 1\n    mut turn = 0\n    while True:\n        units[id] = unit\n        turn += 1\n        if turn == 2:\n            break\n        _ = units.remove(id)\n    return\n\ndef main(stdout: Stdout):\n    mut units = Table[Unit]()\n    id = units.add(Unit(health=5))\n    twice(ref units, id)\n    stdout.print(\"not reached\")\n";
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("put_back_twice_removed")?;
        let (at, executable) = (dir.join("twice.fen"), dir.join("twice"));
        std::fs::write(&at, removed)?;
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([at.to_str().unwrap_or_default(), "-o", executable.to_str().unwrap_or_default()])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let (printed, said, code) = outcome(&Command::new(&executable).output_within()?);
        std::fs::remove_dir_all(&dir)?;
        assert_eq!((printed.as_str(), code), ("", Some(1)), "{how:?}: {said}");
        let why = "this Id finds nothing in this Table: its item was taken out, or it's from another Table";
        assert!(said.contains(why) && said.contains("twice.fen:11:"), "{how:?}: {said}");
    }
    Ok(())
}

const COPIED_OUT_PUT_BACK: &str = r#"from std.collections import Id, Table
from std.concurrent import Crashed

error Refused:
    why: str

struct Unit:
    hp: int
    bag: dict[str, int]
    tags: list[str]

struct World:
    units = Table[Unit]()
    queue = list[Unit]()

def hurt(ref units: Table[Unit], id: Id[Unit], by: int):
    mut unit = units[id]
    unit.hp -= by
    if unit.hp <= 0:
        unit.hp = 100
        unit.bag["bone"] = (unit.bag.get("bone") else 0) + 1
    unit.tags.append("hurt")
    _ = unit.tags.pop()
    units[id] = unit
    return

def wait(ref queue: list[Unit], at: int):
    mut unit = queue[at]
    unit.hp += 1
    unit.bag["wait"] = (unit.bag.get("wait") else 0) + 1
    queue[at] = unit
    return

def checked(by: int) -> int fails Refused:
    if by > 50: fail Refused(why="too much")
    return by

# A failure between taking the item and putting it back: the change was made to a copy, so
# it's lost, and the `Table` keeps the item as it was.
def hurt_checked(ref units: Table[Unit], id: Id[Unit], by: int) fails Refused:
    mut unit = units[id]
    unit.hp -= 1
    unit.hp -= checked(by)?
    units[id] = unit
    return

def burn(world: shared World, ids: list[Id[Unit]]):
    lock world as ref held:
        for id in ids:
            mut unit = held.units[id]
            unit.hp += 1000
            unit.bag["burn"] = 1
            held.units[id] = unit
            # A crash halfway: the lock puts back everything it changed.
            assert unit.hp < 1050
    return

def burning(world: shared World, ids: list[Id[Unit]]) fails Crashed:
    with launch(() => burn(world, ids))?:
        pass
    return

def totals(units: Table[Unit]) -> (int, int):
    mut hp = 0
    mut items = 0
    for unit in units:
        hp += unit.hp
        items += sum(unit.bag.values())
    return (hp, items)

def main(stdout: Stdout):
    mut world = World()
    mut ids = list[Id[Unit]]()
    for n in range(20):
        ids.append(world.units.add(Unit(hp=n * 5, bag={"gold": n}, tags=["a"])))
        world.queue.append(Unit(hp=n, bag={"gold": n}, tags=["b"]))
    kept = world
    for round in range(30):
        for at, id in enumerate(ids):
            hurt(ref world.units, id, by=at % 7 + round % 3)
            wait(ref world.queue, at)
    stdout.print(totals(world.units), sum(unit.hp for unit in world.queue))
    stdout.print(totals(kept.units), sum(unit.hp for unit in kept.queue))
    hurt_checked(ref world.units, ids[3], by=60) except why:
        case Refused(why):
            stdout.print("refused", why)
    stdout.print(totals(world.units))
    shared burnt = world
    burning(burnt, ids) except why:
        case Crashed():
            stdout.print("crashed")
    lock burnt as held:
        stdout.print(totals(held.units))
    return
"#;

/// The same for a dict's value: a plain struct, a struct holding a dict, and a list. Each goes
/// back into its own entry, from a dict, and a value's own block, made alone first, so copies of
/// the dict kept before keep what they had, and a failure between loses the change. Growing a
/// list held in a dict this way used to copy the whole list each time, which made it quadratic:
/// now only the copies kept are copied.
#[test]
fn a_dict_value_copied_out_and_put_back_means_a_copy() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("dict_value_put_back")?;
    std::fs::write(dir.join("dict_value_put_back.fen"), DICT_VALUE_PUT_BACK)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "dict_value_put_back", how)?;
        assert_eq!(printed, "301 3 302 305 301 44851\n1 2 5 1\nrefused no\n1\n", "{how:?}");
        assert!(count(&counts, "copies") < Some(20) && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const DICT_VALUE_PUT_BACK: &str = r#"error Refused:
    why: str

struct Plain:
    x: int
    y: int

struct Heavy:
    x: int
    bag: dict[str, int]

def bump_plain(ref d: dict[str, Plain], key: str):
    mut item = d[key]
    item.x += 1
    d[key] = item
    return

def bump_heavy(ref d: dict[str, Heavy], key: str):
    mut item = d[key]
    item.x += 1
    item.bag["n"] = (item.bag.get("n") else 0) + 1
    d[key] = item
    return

def grow(ref d: dict[str, list[int]], key: str, n: int):
    mut items = d[key]
    items.append(n)
    d[key] = items
    return

def checked(n: int) -> int fails Refused:
    if n > 5: fail Refused(why="no")
    return n

def bump_checked(ref d: dict[str, Heavy], key: str, n: int) fails Refused:
    mut item = d[key]
    item.x += 1
    item.x += checked(n)?
    d[key] = item
    return

def main(stdout: Stdout):
    mut plain = {"a": Plain(x=1, y=2), "b": Plain(x=3, y=4)}
    mut heavy = {"a": Heavy(x=1, bag={"n": 0}), "b": Heavy(x=2, bag={"n": 5})}
    mut lists = {"a": [1], "b": [2]}
    kept_plain = plain
    kept_heavy = heavy
    kept_lists = lists
    for n in range(300):
        bump_plain(ref plain, "a")
        bump_heavy(ref heavy, "b")
        grow(ref lists, "a", n)
    stdout.print(
        plain["a"].x,
        plain["b"].x,
        heavy["b"].x,
        heavy["b"].bag["n"],
        len(lists["a"]),
        sum(lists["a"]),
    )
    stdout.print(
        kept_plain["a"].x,
        kept_heavy["b"].x,
        kept_heavy["b"].bag["n"],
        len(kept_lists["a"]),
    )
    bump_checked(ref heavy, "a", n=9) except why:
        case Refused(why):
            stdout.print("refused", why)
    stdout.print(heavy["a"].x)
    return
"#;

/// A loop over a dict's keys or values alone, where each is a tuple, reads the tuple's own parts.
/// The backend took `value[0]` and `value[1]` there for the parts of the pair a walk over
/// `items()` never makes, and read the entry's key and value: `value[0]` of a `(int, int)` value
/// gave the dict's key, with no error, and a tuple holding a `str` didn't build. Here keys and
/// values that are tuples, of ints, of a string and of a list, are walked by `keys()`,
/// `values()`, `items()` and a `Table`'s `values()`, and every part is its own.
#[test]
fn a_tuple_walked_as_a_dicts_key_or_value_has_its_own_parts() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("walked_tuples", WALKED_TUPLES, WALKED_TUPLES_PRINTS)?;
    assert!(counts_of("walked_tuples_counts", WALKED_TUPLES)?.ends_with(" live 0"));
    Ok(())
}

const WALKED_TUPLES: &str = r#"# A loop over a dict's keys or values alone, where each is a tuple: its parts are the tuple's own,
# not the entry's key and value. Beside them, a loop over its items, whose pair's parts are.

from std.collections import Table

def pair(at: int) -> (int, str):
    return (at, f"key number {at}, long enough for a block")

def main(stdout: Stdout):
    mut by_pair: dict[(int, str), int] = {}
    by_pair[pair(7)] = 100
    by_pair[pair(8)] = 200
    mut firsts = 0
    mut sizes = 0
    mut last = ""
    for key in by_pair.keys():
        firsts += key[0]
        sizes += len(key[1])
        last = key[1]
    stdout.print(firsts, sizes, last)
    mut by_int: dict[int, (int, int)] = {}
    by_int[1] = (30, 40)
    by_int[2] = (50, 60)
    mut lefts = 0
    mut rights = 0
    for value in by_int.values():
        lefts += value[0]
        rights += value[1]
    stdout.print(lefts, rights)
    mut by_name: dict[str, (str, list[int])] = {}
    by_name["one"] = ("a first name long enough for a block", [1, 2])
    by_name["two"] = ("a second name long enough for a block", [3])
    mut names = list[str]()
    mut counts = 0
    for value in by_name.values():
        names.append(value[0])
        counts += len(value[1])
    stdout.print(names, counts)
    mut key_sizes = 0
    for key in by_name.keys():
        key_sizes += len(key)
    stdout.print(key_sizes)
    # A walk over items: the pair's parts are the entry's key and value, each a tuple here.
    mut both: dict[(int, str), (int, int)] = {}
    both[pair(3)] = (5, 6)
    both[pair(4)] = (7, 8)
    mut seen = list[str]()
    mut added = 0
    for key, value in both.items():
        seen.append(key[1])
        added += key[0] * 100 + value[0] * 10 + value[1]
    stdout.print(seen, added)
    for item in both.items():
        stdout.print(item[0][0], item[0][1], item[1][0], item[1][1])
    # A `Table`'s values, each a tuple.
    mut table = Table[(int, str)]()
    _ = table.add(pair(1))
    _ = table.add(pair(2))
    mut table_firsts = 0
    mut table_sizes = 0
    for value in table.values():
        table_firsts += value[0]
        table_sizes += len(value[1])
    stdout.print(table_firsts, table_sizes)
    return
"#;

const WALKED_TUPLES_PRINTS: &str = r#"15 74 key number 8, long enough for a block
80 100
["a first name long enough for a block", "a second name long enough for a block"] 3
6
["key number 3, long enough for a block", "key number 4, long enough for a block"] 834
3 key number 3, long enough for a block 5 6
4 key number 4, long enough for a block 7 8
3 74
"#;

/// A dict's `values()`, `keys()` and `items()`, gone through by a `for`, a comprehension or a
/// `sum`, are read where they are, its entries walked in order past those removed, rather than
/// made as a list each time: two hundred rounds of each make nothing more than one. `sum` over
/// one is the loop it stands for. The same goes for a dict reached through an item a loop over
/// a `Table` reads.
#[test]
fn a_dicts_views_are_walked_where_they_are() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("dict_views_walked")?;
    std::fs::write(dir.join("dict_views_walked.fen"), DICT_VIEWS_WALKED)?;
    std::fs::write(dir.join("dict_in_items.fen"), DICT_IN_ITEMS)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "dict_views_walked", how)?;
        assert_eq!(printed, DICT_VIEWS_PRINT, "{how:?}");
        assert!(count(&counts, "allocations") < Some(60) && counts.ends_with(" live 0"), "{how:?}: {counts}");
        let (printed, counts) = printed_and_counts(&dir, "dict_in_items", how)?;
        assert_eq!(printed, "515000\n", "{how:?}");
        assert!(count(&counts, "allocations") < Some(400), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const DICT_VIEWS_PRINT: &str = r#"671400 42
[123, 129, 132, 135, 138, 141, 144]
["k1", "k2", "k3"] [("k1", 3), ("k2", 6)]
kitden 12
0.875 6
0 []
"#;

const DICT_VIEWS_WALKED: &str = r#"struct Unit:
    hp: int
    name: str

def main(stdout: Stdout):
    mut d = dict[str, int]()
    for n in range(50):
        d[f"k{n}"] = n * 3
    for n in range(0, 50, 7):
        _ = d.pop(f"k{n}")
    mut total = 0
    for _ in range(200):
        total += sum(d.values())
        for key in d.keys():
            total += len(key)
        for key, value in d.items():
            total += len(key) * value % 7
        for value in d.values():
            total -= value % 3
    stdout.print(total, len(d))
    stdout.print([value for value in d.values() if value > 120])
    stdout.print([key for key in d.keys()][0:3], [pair for pair in d.items()][0:2])
    mut units = {"a": Unit(hp=3, name="fox"), "b": Unit(hp=5, name="kit")}
    _ = units.pop("a")
    units["c"] = Unit(hp=7, name="den")
    mut names = ""
    for unit in units.values():
        names += unit.name
    stdout.print(names, sum(unit.hp for unit in units.values()))
    floats = {1: 0.5, 2: 0.25, 3: 0.125}
    stdout.print(sum(floats.values()), sum(floats.keys()))
    empty = dict[str, int]()
    stdout.print(sum(empty.values()), [k for k in empty.keys()])
    return
"#;

const DICT_IN_ITEMS: &str = r#"from std.collections import Table

struct E:
    n: int
    inventory: dict[str, int]

def carried(es: Table[E]) -> int:
    mut total = 0
    for e in es:
        total += sum(e.inventory.values())
    return total

def main(stdout: Stdout):
    mut es = Table[E]()
    for n in range(100):
        _ = es.add(E(n=n, inventory={"gold": n, "arrow": 2}))
    mut t = 0
    for _ in range(100):
        t += carried(es)
    stdout.print(t)
    return
"#;

/// An item copied out with `mut` and put back by a key read again goes back only where it came
/// from: when what the key is read from changes between, by `swap`, `reverse`, an item set or a
/// call given it by `ref`, the item is copied, as the source says, rather than taken out. Taking
/// it out then put it in another item's place and left the first with no list. A `Table`, a list
/// and a dict, each of the four ways, print what a copy gives.
#[test]
fn an_item_put_back_by_a_key_that_moved_is_a_copy() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("put_back_moved_key")?;
    std::fs::write(dir.join("put_back_moved_key.fen"), PUT_BACK_MOVED_KEY)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "put_back_moved_key", how)?;
        assert_eq!(printed, PUT_BACK_MOVED_KEY_PRINT, "{how:?}");
        assert!(counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const PUT_BACK_MOVED_KEY_PRINT: &str = r#"table 0 [(0, [0]), (100, [0, 5]), (2, [2])]
list 0 [(0, [0]), (100, [0, 7]), (2, [2])]
dict 0 [("a", 0, [0]), ("b", 100, [0, 9]), ("c", 2, [2])]
table 1 [(0, [0]), (1, [1]), (100, [0, 5])]
list 1 [(0, [0]), (1, [1]), (100, [0, 7])]
dict 1 [("a", 0, [0]), ("b", 1, [1]), ("c", 100, [0, 9])]
table 2 [(0, [0]), (1, [1]), (100, [0, 5])]
list 2 [(0, [0]), (1, [1]), (100, [0, 7])]
dict 2 [("a", 0, [0]), ("b", 1, [1]), ("c", 100, [0, 9])]
table 3 [(0, [0]), (1, [1]), (100, [0, 5])]
list 3 [(0, [0]), (1, [1]), (100, [0, 7])]
dict 3 [("a", 0, [0]), ("b", 1, [1]), ("c", 100, [0, 9])]
"#;

const PUT_BACK_MOVED_KEY: &str = r#"from std.collections import Id, Table

struct Heavy:
    x: int
    names: list[int]

def shuffle(ref keys: list[Id[Heavy]]):
    keys.reverse()
    return

def shuffle_at(ref keys: list[int]):
    keys.reverse()
    return

def shuffle_names(ref keys: list[str]):
    keys.reverse()
    return

def table_case(stdout: Stdout, how: int):
    mut table = Table[Heavy]()
    mut ids = list[Id[Heavy]]()
    for i in range(3):
        ids.append(table.add(Heavy(x=i, names=[i])))
    mut item = table[ids[0]]
    item.x += 100
    item.names.append(5)
    if how == 0:
        ids.swap(0, 1)
    elif how == 1:
        ids.reverse()
    elif how == 2:
        ids[0] = ids[2]
    else:
        shuffle(ref ids)
    table[ids[0]] = item
    stdout.print("table", how, [(h.x, h.names) for h in table.values()])
    return

def list_case(stdout: Stdout, how: int):
    mut items = [Heavy(x=i, names=[i]) for i in range(3)]
    mut places = [0, 1, 2]
    mut item = items[places[0]]
    item.x += 100
    item.names.append(7)
    if how == 0:
        places.swap(0, 1)
    elif how == 1:
        places.reverse()
    elif how == 2:
        places[0] = 2
    else:
        shuffle_at(ref places)
    items[places[0]] = item
    stdout.print("list", how, [(h.x, h.names) for h in items])
    return

def dict_case(stdout: Stdout, how: int):
    mut held = {"a": Heavy(x=0, names=[0]), "b": Heavy(x=1, names=[1]), "c": Heavy(x=2, names=[2])}
    mut keys = ["a", "b", "c"]
    mut item = held[keys[0]]
    item.x += 100
    item.names.append(9)
    if how == 0:
        keys.swap(0, 1)
    elif how == 1:
        keys.reverse()
    elif how == 2:
        keys[0] = "c"
    else:
        shuffle_names(ref keys)
    held[keys[0]] = item
    stdout.print("dict", how, [(k, held[k].x, held[k].names) for k in sorted(held.keys())])
    return

def main(stdout: Stdout):
    for how in range(4):
        table_case(stdout, how=how)
        list_case(stdout, how=how)
        dict_case(stdout, how=how)
    return
"#;

#[test]
fn slices_as_dict_keys_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "slices",
        r#"def main(stdout: Stdout):
    text = "abcabcabd"
    mut counts: dict[str, int] = {}
    for at in range(len(text) - 1):
        piece = text[at:at + 2]
        counts[piece] = (counts.get(piece) else 0) + 1
    for size in [1, 3]:
        for at in range(len(text)):
            part = text[at:at + size]
            counts[part] = (counts.get(part) else 0) + 1
    tail = text[-3:]
    counts[tail] = (counts.get(tail) else 0) + 10
    whole = text[:]
    counts[whole] = (counts.get(whole) else 0) + 1
    wide = "éaé"
    w = wide[0:2]
    counts[w] = (counts.get(w) else 0) + 1
    long_text = "the quick brown fox jumps over the lazy dog"
    for step in range(4):
        at = step * 5
        chunk = long_text[at:at + 12]
        counts[chunk] = (counts.get(chunk) else 0) + 1
    for key, value in sorted(counts.items()):
        stdout.print(key, value)
"#,
    )
}

/// A slice of a short line, held inline in its header, is looked up and added as a key where its
/// bytes are, with no block of its own: a block is made for each string value the dict keeps and
/// nothing else. Each lookup and each add made the line a block for the runtime, and the runtime
/// copied the slice again, so these 3,000 lines made 18,013 blocks where they now make about
/// 3,000. `examples/dict_slice_keys.fen` holds what such keys read back as. Both builds are run:
/// the release build is where LLVM's optimizations rework the reads from the line's bytes.
#[test]
fn a_slice_of_a_short_line_as_a_key_makes_no_block_of_its_own() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("inline_slice_keys")?;
    std::fs::write(dir.join("inline_slice_keys.fen"), INLINE_SLICE_KEYS)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "inline_slice_keys", how)?;
        assert_eq!(printed, "3000 3000 3000 v2999\n", "{how:?}");
        let made = counts.split(' ').skip_while(|word| *word != "allocations").nth(1);
        let made: u64 = made.and_then(|count| count.parse().ok()).unwrap_or(u64::MAX);
        assert!(made < 4_000 && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// 3,000 short lines, each set as a key by its slice, then each read back by a slice.
const INLINE_SLICE_KEYS: &str = r#"def main(stdout: Stdout):
    mut headers = dict[str, str]()
    mut counts = dict[str, int]()
    for count in range(3000):
        line = f"k{count}: v{count}"
        colon = line.find(": ") else:
            continue
        headers[line[:colon]] = line[colon + 2:]
        counts[line[:colon]] = count
    mut found = 0
    for count in range(3000):
        line = f"k{count}: x"
        colon = line.find(": ") else:
            continue
        if line[:colon] in headers and (counts.get(line[:colon]) else -1) == count:
            found += 1
    stdout.print(len(headers), len(counts), found, headers["k2999"])
    return
"#;

/// A slice as a dict's key, set, read with `get`, tested with `in`, popped and added to a set,
/// for values of every kind a dict holds: a string, an int, a float, a bool, a list, a struct, a
/// struct holding a list, and a dict. Each does what the same key does made another way, by an
/// f-string, in either build. A string value used to be stored by a slice key as if it were a
/// block, which LLVM refused, as `names[line[:colon]] = line[colon + 2:]` in a parse of headers.
#[test]
fn a_slice_as_a_key_works_for_every_kind_of_value() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("slice_keys_every_value")?;
    let ran = |name: &str, source: &str, how: &[&str]| -> std::io::Result<(String, String)> {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let executable = dir.join(name);
        let mut args = vec!["build"];
        args.extend_from_slice(how);
        let (program, output) =
            (program.to_string_lossy().into_owned(), executable.to_string_lossy().into_owned());
        args.extend([program.as_str(), "-o", output.as_str()]);
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{name} {how:?}: {}", String::from_utf8_lossy(&built.stderr));
        let run = Command::new(&executable).env("FENNEC_COUNTS", "1").output_within()?;
        assert!(run.status.success(), "{name} {how:?}: {}", String::from_utf8_lossy(&run.stderr));
        Ok((
            String::from_utf8_lossy(&run.stdout).into_owned(),
            String::from_utf8_lossy(&run.stderr).into_owned(),
        ))
    };
    for how in [&[][..], &["--release"][..]] {
        let (sliced, counts) = ran("sliced", SLICED_KEYS, how)?;
        let (made, _) = ran("made", MADE_KEYS, how)?;
        assert_eq!(sliced, made, "{how:?}");
        assert!(
            counts.lines().any(|line| line.starts_with("copies ") && line.ends_with(" live 0")),
            "{how:?}: {counts}"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const SLICED_KEYS: &str = r#"struct Point:
    x: int
    y: int

struct Holder:
    items: list[int]

def main(stdout: Stdout):
    lines = ["ab: one", "cd: two", "ab: three", "ef: four"]
    mut texts = dict[str, str]()
    mut counts = dict[str, int]()
    mut floats = dict[str, float]()
    mut flags = dict[str, bool]()
    mut lists = dict[str, list[str]]()
    mut points = dict[str, Point]()
    mut holders = dict[str, Holder]()
    mut nested = dict[str, dict[str, int]]()
    mut seen = set[str]()
    for line in lines:
        colon = line.find(":") else 0
        texts[line[:colon]] = line[colon + 2:]
        counts[line[:colon]] = (counts.get(line[:colon]) else 0) + 1
        floats[line[:colon]] = 0.5
        flags[line[:colon]] = line[:colon] in counts
        lists[line[:colon]] = [line[colon + 2:]]
        points[line[:colon]] = Point(x=colon, y=len(line))
        holders[line[:colon]] = Holder(items=[colon])
        nested[line[:colon]] = {"n": colon}
        seen.add(line[:colon])
        stdout.print(
            texts.get(line[:colon]) else "-",
            line[:colon] in texts,
            line[:colon] in seen,
            counts[line[:colon]],
        )
    first = lines[0]
    gone = texts.pop(first[0:2])
    stdout.print(gone, texts, counts, floats, flags, lists)
    stdout.print(
        [(k, p.x, p.y) for k, p in points.items()],
        [len(holders[k].items) for k in sorted(holders.keys())],
    )
    stdout.print(nested, sorted(seen), first[0:2] in seen, first[0:2] in texts)
    seen.discard(first[0:2])
    stdout.print(sorted(seen))
    return
"#;

const MADE_KEYS: &str = r#"struct Point:
    x: int
    y: int

struct Holder:
    items: list[int]

def main(stdout: Stdout):
    lines = ["ab: one", "cd: two", "ab: three", "ef: four"]
    mut texts = dict[str, str]()
    mut counts = dict[str, int]()
    mut floats = dict[str, float]()
    mut flags = dict[str, bool]()
    mut lists = dict[str, list[str]]()
    mut points = dict[str, Point]()
    mut holders = dict[str, Holder]()
    mut nested = dict[str, dict[str, int]]()
    mut seen = set[str]()
    for line in lines:
        colon = line.find(":") else 0
        texts[f"{line[:colon]}"] = line[colon + 2:]
        counts[f"{line[:colon]}"] = (counts.get(f"{line[:colon]}") else 0) + 1
        floats[f"{line[:colon]}"] = 0.5
        flags[f"{line[:colon]}"] = f"{line[:colon]}" in counts
        lists[f"{line[:colon]}"] = [line[colon + 2:]]
        points[f"{line[:colon]}"] = Point(x=colon, y=len(line))
        holders[f"{line[:colon]}"] = Holder(items=[colon])
        nested[f"{line[:colon]}"] = {"n": colon}
        seen.add(f"{line[:colon]}")
        stdout.print(
            texts.get(f"{line[:colon]}") else "-",
            f"{line[:colon]}" in texts,
            f"{line[:colon]}" in seen,
            counts[f"{line[:colon]}"],
        )
    first = lines[0]
    gone = texts.pop(first[0:2])
    stdout.print(gone, texts, counts, floats, flags, lists)
    stdout.print(
        [(k, p.x, p.y) for k, p in points.items()],
        [len(holders[k].items) for k in sorted(holders.keys())],
    )
    stdout.print(nested, sorted(seen), first[0:2] in seen, first[0:2] in texts)
    seen.discard(first[0:2])
    stdout.print(sorted(seen))
    return
"#;

/// A struct kept in place that holds a list, read out of a dict by `values()` or `items()`, or out
/// of a list by `enumerate` or `zip`, is copied with an owner of its own for what it holds. The
/// copy used to share the list with no owner of its own, so it read freed memory once the dict
/// let the list go: the first value's list read as `None`, and printing them could crash.
#[test]
fn a_struct_copied_out_of_a_dict_owns_what_it_holds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("struct_values_owned")?;
    let program = dir.join("struct_values_owned.fen");
    std::fs::write(&program, STRUCT_VALUES_OWNED)?;
    let executable = dir.join("struct_values_owned");
    for how in [&[][..], &["--release"][..]] {
        let mut args = vec!["build"];
        args.extend_from_slice(how);
        let (source, output) =
            (program.to_string_lossy().into_owned(), executable.to_string_lossy().into_owned());
        args.extend([source.as_str(), "-o", output.as_str()]);
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{how:?}: {}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).env("FENNEC_COUNTS", "1").output_within()?;
        assert!(ran.status.success(), "{how:?}: {}", String::from_utf8_lossy(&ran.stderr));
        assert_eq!(String::from_utf8_lossy(&ran.stdout), STRUCT_VALUES_PRINT, "{how:?}");
        let said = String::from_utf8_lossy(&ran.stderr);
        assert!(
            said.lines().any(|line| line.starts_with("copies ") && line.ends_with(" live 0")),
            "{how:?}: {said}"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const STRUCT_VALUES_PRINT: &str = r"[7] [7] [[7], [7]]
[7] [[7], [7]]
[7]
[7] [7]
[Holder(items=[1, 2], n=2)]
";

const STRUCT_VALUES_OWNED: &str = r#"struct Holder:
    items: list[int]
    n: int

def main(stdout: Stdout):
    mut h = dict[str, Holder]()
    for line in ["ab", "cd"]:
        h[line] = Holder(items=[7], n=1)
    vals = h.values()
    stdout.print(vals[0].items, vals[1].items, [x.items for x in h.values()])
    pairs = h.items()
    stdout.print(pairs[0][1].items, [p[1].items for p in pairs])
    numbered = enumerate(vals)
    stdout.print(numbered[1][1].items)
    zipped = zip(vals, vals)
    stdout.print(zipped[0][0].items, zipped[1][1].items)
    mut by_int = dict[int, Holder]()
    by_int[0] = Holder(items=[1, 2], n=2)
    stdout.print(by_int.values())
    return
"#;

/// New string keys a dict nothing else holds gets, from slices and whole strings: added in
/// native code while short and the dict has room, and by the runtime when long, the dict is
/// full or shared, or the text isn't ASCII. Every way gives what was pinned.
#[test]
fn new_string_keys_go_in_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "new_string_keys",
        r#"def main(stdout: Stdout):
    dna = "acgtacgtttgacca" * 300
    for size in [1, 3, 12, 23, 24, 30]:
        mut counts: dict[str, int] = {}
        for at in range(len(dna) - size + 1):
            piece = dna[at:at + size]
            counts[piece] = (counts.get(piece) else 0) + 1
        mut best = 0
        for key, value in counts.items():
            best = max(best, value)
        stdout.print(size, len(counts), best, counts.get(dna[:size]) else -1)
    mut words: dict[str, float] = {}
    for at in range(200):
        words[f"w{at % 37}"] = float(at) * 0.5
        words[f"a much longer key than a header holds {at % 5}"] = 1.0
    stdout.print(len(words), words["w3"], sorted(words.keys())[:4])
    mut seen: set[str] = set()
    for at in range(100):
        seen.add(dna[at:at + 4])
    stdout.print(len(seen), "acgt" in seen)
    mut shared: dict[str, int] = {"x": 1}
    copy = shared
    for at in range(50):
        shared[dna[at:at + 2]] = at
    stdout.print(len(shared), len(copy), copy)
    mut flags: dict[str, bool] = {}
    for at in range(40):
        flags[f"{at % 9}"] = at % 2 == 0
    stdout.print(flags)
    uni = "éacgtü" * 20
    mut by: dict[str, int] = {}
    for at in range(len(uni) - 3):
        by[uni[at:at + 3]] = at
    stdout.print(len(by), by["acg"])
"#,
    )
}

/// String keys of every length up to past what a header holds, from slices at every place in a
/// block's text and from whole strings: a short one is compared by its header's words, its last
/// part word read as the bytes ending where it ends, and both ways find the same entries.
#[test]
fn string_keys_of_every_length_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "string_key_lengths",
        r#"def main(stdout: Stdout):
    text = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJ"
    mut by_slice: dict[str, int] = {}
    mut by_word: dict[str, int] = {}
    for size in range(31):
        for at in range(len(text) - size + 1):
            piece = text[at:at + size]
            by_slice[piece] = (by_slice.get(piece) else 0) + 1
            word = "".join([text[i] for i in range(at, at + size)])
            by_word[word] = (by_word.get(word) else 0) + 1
    mut agree = 0
    for key, count in by_slice.items():
        if (by_word.get(key) else -1) == count:
            agree += 1
    stdout.print(len(by_slice), len(by_word), agree, by_slice.get("") else -1, by_slice.get(text[3:20]) else -1)
    mut again = 0
    for size in [0, 1, 7, 8, 9, 15, 16, 17, 22, 23, 24, 29]:
        again += by_slice.get(text[5:5 + size]) else 0
        again += by_word.get(text[5:5 + size]) else 0
        again += by_slice.get(text[0:size] + "") else 0
    stdout.print(again, by_slice.get("nothere") else -1, by_slice.get(text[:23] + "!") else -1)
"#,
    )
}

/// A key holding a string is hashed and compared by what it holds, not by its words, as two equal
/// strings can be two blocks. So native code takes those dicts.
#[test]
fn keys_holding_strings_build_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Person:
    name: str
    age: int

def main(stdout: Stdout):
    mut by_person: dict[Person, int] = {}
    by_person[Person("a string long enough that it can't be held inline", 1)] = 1
    stdout.print(len(by_person))
"#;
    let dir = folder("keys_holding_strings")?;
    let program = dir.join("keys_holding_strings.fen");
    std::fs::write(&program, source)?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("out"));
    let built = fennec(&["build", &program, "-o", &output.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&output).output_within()?;
    assert!(ran.status.success());
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "1\n");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// `_ = value` for a value of every kind, and from each thing that gives one: what's taken out of a
/// dict, a list, a tuple or a failing call is let go of, and nothing of it is left.
#[test]
fn a_value_given_to_nothing_is_let_go_of() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "values_let_go_at_once",
        include_str!("../fixtures/values_let_go_at_once.fen"),
        include_str!("../fixtures/values_let_go_at_once.out"),
    )
}

/// The last line of a function that gives nothing back can take something out and leave it, whether
/// the function can fail or not, and where nothing else in it is of the type it takes out.
#[test]
fn a_last_line_that_takes_something_out_builds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"error Full:
    Now

struct Person:
    name: str
    age: int

def shorter(ref line: list[int]) fails Full:
    if len(line) == 2: fail .Now
    _ = line.pop()

def without(ref people: dict[str, Person], name: str):
    _ = people.pop(name)

def main(stdout: Stdout) fails Full:
    mut line = [1]
    shorter(ref line)?
    mut people = {"ana": Person(name="ana", age=40)}
    without(ref people, "ana")
    stdout.print(line, len(people))
"#;
    let dir = folder("last_line_takes_out")?;
    let program = dir.join("last_line_takes_out.fen");
    std::fs::write(&program, source)?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("out"));
    let built = fennec(&["build", &program, "-o", &output.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&output).output_within()?;
    assert!(ran.status.success());
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "[] 0\n");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Numbers read from text, with what fails being a value the program holds; and lists and sets of
/// a string's characters and a list's items.
#[test]
fn numbers_and_sets_from_text_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "numbers_from_text",
        r#"from std.re import Regex

def add(a: str, b: str) -> int fails InvalidValue:
    return int.parse(a)? + int.parse(b)?

def main(stdout: Stdout):
    for text in ["42", " -7 ", "4x2", "", "99999999999999999999"]:
        n = int.parse(text) except error:
            stdout.print(error.message())
            continue
        stdout.print(n)
    for text in ["2.5", " 1e3 ", "nope", "a \"quoted\" value long enough for a block"]:
        x = float.parse(text) except error:
            stdout.print(error.message())
            continue
        stdout.print(x)
    int_value = int.parse("12") except InvalidValue(): 0
    int_value2 = int.parse("x") except InvalidValue(): -1
    float_value = float.parse("0.5") except InvalidValue(): 0.0
    float_value2 = float.parse("y") except InvalidValue(): -1.5
    stdout.print(int_value, int_value2, float_value, float_value2)
    add_value = add("1", b="2") except InvalidValue(): -1
    add_value2 = add("1", b="two") except InvalidValue(): -1
    stdout.print(add_value, add_value2)
    for pattern in ["[0-9]+", "[0-9+"]:
        regex = Regex.parse(pattern) except error:
            stdout.print(error.message())
            continue
        stdout.print(regex.pattern)
    stdout.print(list("héllo"), list(""), len(set("hello")), "l" in set("hello"), set(""))
    stdout.print(set([3, 1, 3, 2, 1]), set(["b", "a", "b", "a key long enough for a block", "a key long enough for a block"]))
    stdout.print(len(set([(1, 2), (1, 2), (3, 4)])))
"#,
    )
}

/// A `Table` and a `PriorityQueue` of optionals give each back as it was, a `None` in one apart from
/// nothing there: their items are held as enums, and inside the `T??` they come out in as one word,
/// which the enum was written over, and a dict's entry was written from the word as if it were the
/// enum. Each crashed.
#[test]
fn a_table_and_a_queue_hold_optionals() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "a_table_and_a_queue_hold_optionals",
        r#"from std.collections import PriorityQueue, Table

def long(n: int) -> str?:
    return f"{n} is long enough for a block of its own" if n != 1 else None

def words(n: int) -> list[str]?:
    return [f"{n} is long enough for a block of its own", "b"] if n != 1 else None

def number(n: int) -> int?:
    return n if n != 1 else None

def changed[T](ref held: T, to: T):
    held = to

def show[T](stdout: Stdout, make: (int) -> T?):
    mut table = Table[T?]()
    first = table.add(make(0))
    second = table.add(make(1))
    before = table
    stdout.print(table.get(first), table.get(second), table.get(second) is None)
    changed(ref table[second], make(2))
    changed(ref table[second], make(3))
    stdout.print(table.remove(first), table.get(first), table.get(first) is None, table[second])
    for ref held in table:
        changed(ref held, make(1))
    stdout.print(table.remove(second) is None, table.remove(second) is None, len(table), before)
    mut queue = PriorityQueue[T?, int]()
    for n in range(4):
        queue.push(make(n), priority=n * 5 % 7)
    kept = queue
    stdout.print(queue.pop(), queue.pop(), queue.pop() is None, len(queue), len(kept))

def main(stdout: Stdout):
    show(stdout, long)
    show(stdout, words)
    show(stdout, number)
"#,
        r#"0 is long enough for a block of its own None False
0 is long enough for a block of its own None True 3 is long enough for a block of its own
False True 0 Table(["0 is long enough for a block of its own", None])
0 is long enough for a block of its own 3 is long enough for a block of its own False 1 4
["0 is long enough for a block of its own", "b"] None False
["0 is long enough for a block of its own", "b"] None True ["3 is long enough for a block of its own", "b"]
False True 0 Table([["0 is long enough for a block of its own", "b"], None])
["0 is long enough for a block of its own", "b"] ["3 is long enough for a block of its own", "b"] False 1 4
0 None False
0 None True 3
False True 0 Table([0, None])
0 3 False 1 4
"#,
    )
}

/// A generic type's dict of a `V` that's an optional: put, put again, got, popped, changed, copied,
/// walked and printed.
#[test]
fn a_generic_types_dict_holds_optionals() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "a_generic_types_dict_holds_optionals",
        r#"from std.collections import PriorityQueue, SortedMap, Table

struct Kept[V]:
    held: dict[int, V]

    def put(ref self, at: int, item: V):
        self.held[at] = item

    def get(self, at: int) -> V?:
        return self.held.get(at)

    def take(ref self, at: int) -> V?:
        return self.held.pop(at)

    def change(ref self, at: int, make: (V) -> V):
        self.held[at] = make(self.held[at])

def long(n: int) -> str?:
    return f"{n} is long enough for a block of its own" if n != 1 else None

def words(n: int) -> list[str]?:
    return [f"{n} is long enough for a block", "b"] if n != 1 else None

def show[V](stdout: Stdout, pick: (int) -> V):
    mut kept = Kept[V](held={})
    for n in range(4):
        kept.put(n, pick(n))
    kept.put(0, pick(5))
    copied = kept
    kept.put(2, pick(1))
    kept.change(3, (old) => old)
    stdout.print(kept.get(0), kept.get(1), kept.get(9), kept.get(1) is None, kept.get(9) is None)
    stdout.print(kept.take(0), kept.take(1), len(kept.held))
    stdout.print(kept, copied)
    for at, item in copied.held.items():
        stdout.print(at, item)
    stdout.print(copied.held.values())

def main(stdout: Stdout):
    show(stdout, long)
    show(stdout, words)
    show(stdout, (n) => n if n != 1 else None)
"#,
        r#"5 is long enough for a block of its own None None False True
5 is long enough for a block of its own None 2
Kept(held={2: None, 3: "3 is long enough for a block of its own"}) Kept(held={0: "5 is long enough for a block of its own", 1: None, 2: "2 is long enough for a block of its own", 3: "3 is long enough for a block of its own"})
0 5 is long enough for a block of its own
1 None
2 2 is long enough for a block of its own
3 3 is long enough for a block of its own
["5 is long enough for a block of its own", None, "2 is long enough for a block of its own", "3 is long enough for a block of its own"]
["5 is long enough for a block", "b"] None None False True
["5 is long enough for a block", "b"] None 2
Kept(held={2: None, 3: ["3 is long enough for a block", "b"]}) Kept(held={0: ["5 is long enough for a block", "b"], 1: None, 2: ["2 is long enough for a block", "b"], 3: ["3 is long enough for a block", "b"]})
0 ["5 is long enough for a block", "b"]
1 None
2 ["2 is long enough for a block", "b"]
3 ["3 is long enough for a block", "b"]
[["5 is long enough for a block", "b"], None, ["2 is long enough for a block", "b"], ["3 is long enough for a block", "b"]]
5 None None False True
5 None 2
Kept(held={2: None, 3: 3}) Kept(held={0: 5, 1: None, 2: 2, 3: 3})
0 5
1 None
2 2
3 3
[5, None, 2, 3]
"#,
    )
}

/// A dict's keys and a set's items can be anything whose parts can be: bytes, lists, sets, dicts
/// and a type that links to itself, found by what they hold, also in generic code, under a `lock`
/// and in `parallel`. Each checked where it was written out, and stopped the build, and generic
/// code refused it.
#[test]
fn whatever_is_made_of_keys_is_a_key() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let wanted = "{[1, 2]: \"one again\", []: \"none\"} one again None True False\n\
        True False 1 {bytes([]): 2}\n\
        both one\n\
        2\n\
        {[\"b\", \"a name too long to be held in place\"]: 1, [\"a\"]: 2} 2\n\
        {[\"k\"]: 2, [\"new\", \"key\"]: 5}\n\
        3 [500, 1000]\n";
    prints_holding_nothing("blocks_as_keys", BLOCKS_AS_KEYS, wanted)
}

const BLOCKS_AS_KEYS: &str = r#"struct Node:
    name: str
    next: Node?

def counted[T: Hashable](items: list[T]) -> dict[T, int]:
    mut counts: dict[T, int] = {}
    for item in items:
        counts[item] = (counts.get(item) else 0) + 1
    return counts

def turned(most: int) -> dict[bytes, list[int]]:
    return {f"{n}".encode(): [n, 2 * n] for n in range(most)}

def main(stdout: Stdout):
    mut rows = {[1, 2]: "one", []: "none"}
    mut key = [1]
    key.append(2)
    rows[key] = "one again"
    # The dict keeps the key as it was.
    key.append(3)
    stdout.print(rows, rows[[1, 2]], rows.get([2, 1]), [] in rows, key in rows)
    mut raw = {"a".encode(): 1, bytes([]): 2}
    stdout.print("a".encode() in raw, "b".encode() in raw, raw.pop("a".encode()), raw)
    stdout.print({{1, 2}: "both"}[{2, 1}], {{"a": 1, "b": 2}: "one"}[{"b": 2, "a": 1}])
    stdout.print(len({Node("a", None), Node("a", None), Node("a", Node("b", None))}))
    names = [["b", "a name too long to be held in place"], ["a"], ["a"]]
    stdout.print(counted(names), len(set(names)))
    shared totals = {["k"]: 1}
    lock totals as ref held:
        held[["k"]] += 1
        held[["new", "key"]] = 5
    stdout.print(totals)
    found = [turned(most) for most in parallel([3, 1000])]
    stdout.print(len(found[0]), found[1]["500".encode()])
"#;

const MISSING_KEYS: &str = r#"from std.concurrent import Crashed

struct Badge:
    n: int

    def str(self, ref out: StrWriter):
        out.write(f"badge {12 // self.n}")

struct Holder:
    badge: Badge
    note: str

NOTE = "a note that needs a block of its own"

def reads(n: int) -> int:
    ages = {Badge(1): 2}
    return ages[Badge(n)]

def changes(n: int) -> int:
    mut ages = {Holder(Badge(1), NOTE): 2}
    ages[Holder(Badge(n), NOTE)] += 1
    return len(ages)

def reads_listed(n: int) -> int:
    ages = {[Badge(1)]: 2}
    return ages[[Badge(n), Badge(1)]]

def reads_paired(n: int) -> int:
    ages = {(Badge(1), "x"): [1]}
    return len(ages[(Badge(n), NOTE)])

def reads_big(n: int) -> int:
    top = ~u64(0)
    ages = {top: 1}
    return ages[top - u64(n)]

def reads_small(n: int) -> int:
    part: f32 = 0.1
    ages = {part: 1}
    return ages[part * f32(n)]

def tried(work: (int) -> int, n: int, stdout: Stdout) fails Crashed:
    with launch(() => stdout.print(work(n)))?:
        pass

def main(stdout: Stdout):
    for work in [reads, changes, reads_listed, reads_paired, reads_big, reads_small]:
        for n in [3, 0]:
            tried(work, n, stdout) except Crashed(): stdout.print("crashed")
"#;

/// The failure for a key a dict doesn't have shows the key as printing does: by its type's own
/// `def str` wherever that is in it, a `u64` unsigned, and an `f32` as short as it's written. A
/// struct showed its fields, `~u64(0)` was `-1`, and `0.3` was `0.30000001192092896`. A `def str`
/// that crashes is what the program fails with, and nothing's left held either way.
#[test]
fn a_missing_key_is_shown_as_printing_shows_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("missing_keys")?;
    let program = dir.join("missing_keys.fen");
    std::fs::write(&program, MISSING_KEYS)?;
    let mut command = crate::executables::fennec_command();
    command.arg("run").arg(&program).env("FENNEC_HOME", &dir).env("FENNEC_COUNTS", "1");
    let ran = command.output_before(FENNEC_DEADLINE)?;
    let said = String::from_utf8_lossy(&ran.stderr);
    let printed = "crashed\n".repeat(9) + "1\ncrashed\ncrashed\n";
    assert_eq!(String::from_utf8_lossy(&ran.stdout), printed, "{said}");
    let failures: Vec<&str> =
        said.lines().filter_map(|line| line.strip_prefix("error: a task crashed: ")).collect();
    let by_zero = "division by zero";
    let wanted = [
        "the dict has no key badge 4",
        by_zero,
        "the dict has no key Holder(badge=badge 4, note=\"a note that needs a block of its own\")",
        by_zero,
        "the dict has no key [badge 4, badge 12]",
        by_zero,
        "the dict has no key (badge 4, \"a note that needs a block of its own\")",
        by_zero,
        "the dict has no key 18446744073709551612",
        "the dict has no key 0.3",
        "the dict has no key 0.0",
    ];
    assert_eq!(failures, wanted, "{said}");
    assert!(said.lines().any(|line| line.ends_with(" live 0")), "{said}");
    std::fs::remove_dir_all(&dir)
}

const TABLES_COMPARED: &str = r#"
from std.collections import Table

struct Name:
    text: str
    seen: int

    def ==(self, other: Name) -> bool:
        return self.text == other.text

struct Point:
    at: int

type Either = Point | str

def main(stdout: Stdout):
    mut units = Table[Name]()
    first = units.add(Name("ada", 1))
    mut other = units
    other[first].seen = 5
    stdout.print(units == other, units != other)
    second = other.add(Name("bo", 1))
    stdout.print(units == other)
    _ = other.remove(second)
    stdout.print(units == other)
    other = units
    other[first].text = "eve"
    stdout.print(units == other, [units] == [units], {"a": units} == {"a": other})
    mut mixed = Table[Either]()
    _ = mixed.add(Point(at=1))
    _ = mixed.add("a text long enough to be held in a block of its own")
    stdout.print(mixed, str(mixed), [mixed], mixed == mixed)
"#;

/// A `Table` of a type with its own `==` is compared through it, slot by slot, as one of any other
/// type is, and a `Table` of a union prints. Neither built.
#[test]
fn a_table_is_compared_by_its_items_own_equality() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let mixed = r#"Table([Point(at=1), "a text long enough to be held in a block of its own"])"#;
    let wanted = format!("True False\nFalse\nFalse\nFalse True False\n{mixed} {mixed} [{mixed}] True\n");
    prints_holding_nothing("tables_compared", TABLES_COMPARED, &wanted)
}

/// A generic function's keys may be missing, as `T` may be a `str?`: of a string, a list, bytes or a
/// type that holds itself, which a local has as one word and a dict as an enum. The dict took the one
/// for the other, so the program crashed or didn't build.
#[test]
fn a_type_parameter_that_may_be_missing_is_a_dicts_key() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("keys_that_may_be_missing", OPTIONAL_KEYS, OPTIONAL_KEYS_SHOWN)
}

const OPTIONAL_KEYS: &str = r#"struct Chain:
    name: str
    next: Chain? = None

struct Seen[A]:
    counts: dict[A, int]

    def see(ref self, item: A) -> int:
        self.counts[item] = (self.counts.get(item) else 0) + 1
        return self.counts[item]

def go[T](first: T, other: T, stdout: Stdout):
    mut kept = {first: 1}
    kept[other] = 2
    kept[first] += 5
    stdout.print(kept, other in kept, {first, other}, set([first, other, first]) == {other, first})
    for key, count in kept.items(): stdout.print(key, count)
    mut seen = Seen({other: 3})
    stdout.print(seen.see(first), seen.see(other), kept.pop(first), kept.keys())

def chain(name: str) -> Chain?:
    return Chain(name, next=Chain("end")) if name != "" else None

def word(text: str) -> str?:
    return text if text != "" else None

def items(count: int) -> list[int]?:
    return list(range(count)) if count > 0 else None

def data(text: str) -> bytes?:
    return text.encode() if text != "" else None

def main(stdout: Stdout):
    go(chain("a"), chain(""), stdout)
    go(word("a word too long to be held in place"), word(""), stdout)
    go(word(""), word("b"), stdout)
    go(items(2), items(0), stdout)
    go(data("c"), data("c"), stdout)
"#;

const OPTIONAL_KEYS_SHOWN: &str = r#"{Chain(name="a", next=Chain(name="end", next=None)): 6, None: 2} True {Chain(name="a", next=Chain(name="end", next=None)), None} True
Chain(name="a", next=Chain(name="end", next=None)) 6
None 2
1 4 6 [None]
{"a word too long to be held in place": 6, None: 2} True {"a word too long to be held in place", None} True
a word too long to be held in place 6
None 2
1 4 6 [None]
{None: 6, "b": 2} True {None, "b"} True
None 6
b 2
1 4 6 ["b"]
{[0, 1]: 6, None: 2} True {[0, 1], None} True
[0, 1] 6
None 2
1 4 6 [None]
{bytes([99]): 7} True {bytes([99])} True
bytes([99]) 7
4 5 7 []
"#;

/// A dict or a set that lets go of its oldest key is no slower for all it has let go of before: a
/// cache of 200,000 keys took minutes to be gone through four times. Under a lock too, where a
/// failure puts back what it took out.
#[test]
fn a_cache_lets_go_of_its_oldest_key_without_going_past_the_others() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "oldest_key",
        r#"error Undone:
    why = "undone"

def oldest(held: dict[int, int]) -> int:
    for key in held: return key
    return -1

def through(ref held: dict[int, int], first: int, end: int, most: int) -> int:
    mut total = 0
    for key in range(first, end):
        held[key] = key
        if len(held) > most: total += held.pop(oldest(held)) else 0
    return total

def through_and_fail(kept: shared dict[int, int]) fails Undone:
    lock kept as ref held:
        for _ in range(3): held.discard(oldest(held))
        held[-1] = 0
        fail Undone()

def main(stdout: Stdout):
    mut held = dict[int, int]()
    stdout.print(through(ref held, 0, 800_000, 200_000), len(held), oldest(held))
    shared kept = dict[int, int]()
    lock kept as ref inside:
        stdout.print(through(ref inside, 0, 800_000, 200_000), len(inside), oldest(inside))
    through_and_fail(kept) except why:
        lock kept as inside: stdout.print(why.why, len(inside), oldest(inside))
    mut seen = {n for n in range(300_000)}
    while len(seen) > 2:
        mut first = -1
        for n in seen:
            first = n
            break
        seen.discard(first)
    stdout.print(seen)
"#,
    )?;
    assert_eq!(
        printed,
        "179999700000 200000 600000\n179999700000 200000 600000\nundone 200000 600000\n{299998, 299999}\n"
    );
    Ok(())
}

/// A loop over a dict or a set reads its keys where they are, in a loop that changes it between
/// one walk and the next too: it made a list of every key first, even to read just one.
#[test]
fn a_loop_over_a_dict_or_a_set_makes_no_list_of_its_keys() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let program = |rounds: usize| {
        format!(
            r"def main(stdout: Stdout):
    mut held = {{n: n for n in range(1_000)}}
    mut seen = {{n for n in range(1_000)}}
    mut total = 0
    for turn in range({rounds}):
        for key in held:
            if key > turn: break
            total += key
        for key in seen: total += key
        for key in held:
            total += key
            break
        held.discard(turn)
        seen.discard(turn)
    stdout.print(total)
"
        )
    };
    let made = |rounds| {
        let counts = counts_of("no_list_of_keys", &program(rounds))?;
        Ok::<_, std::io::Error>(count(&counts, "allocations"))
    };
    let (few, many) = (made(2)?, made(200)?);
    assert!(few.is_some() && few == many, "{few:?} {many:?}");
    Ok(())
}

/// A loop over a dict in a struct's field, or over `enumerate` of a list in one, lets go of it where
/// the loop ends, however it's left, so a change right after it is made where the dict or the list
/// is: it was still held then, and copied whole. A text read in the loop outlives it.
#[test]
fn what_a_field_holds_is_changed_where_it_is_after_a_loop_over_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Cache:
    held: dict[str, list[int]]
    seen: set[int]
    names: list[str]

    def rename(ref self, name: str) -> str:
        mut spot = -1
        mut was = ""
        for at, each in enumerate(self.names):
            if each == name:
                spot = at
                break
            was = each
        if spot >= 0: self.names[spot] = f"{name} again"
        self.names.append(name)
        return was

    def drop_oldest(ref self):
        mut oldest = ""
        for key in self.held:
            oldest = key
            break
        self.held.discard(oldest)

    def drop_first_short(ref self):
        mut found = ""
        for key, row in self.held.items():
            if len(row) > 1: continue
            found = key
            break
        self.held.discard(found)

    def count(ref self) -> int:
        mut total = 0
        for n in self.seen: total += n
        self.seen.add(total)
        return total

def main(stdout: Stdout):
    mut cache = Cache(held={f"key number {n}": [n] for n in range(100)}, seen={1, 2}, names=["one", "two"])
    mut before = ""
    for turn in range(20):
        cache.drop_oldest()
        cache.drop_first_short()
        _ = cache.count()
        before = cache.rename("two")
    stdout.print(len(cache.held), len(cache.seen), len(cache.names), before)
"#;
    assert_eq!(printed_by("field_after_a_loop", source)?, "60 22 22 two again\n");
    let counts = counts_of("field_after_a_loop_counts", source)?;
    assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

/// A name given another dict in the body of a loop over it: the loop goes on over the one it
/// started with, wherever in the body that happens.
#[test]
fn a_loop_goes_on_over_the_dict_it_started_with() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "given_another",
        r#"def made(n: int) -> dict[str, int]:
    return {f"key number {i} of {n}": i for i in range(n)}

def main(stdout: Stdout):
    mut held = made(4)
    for turn in range(2):
        for key in held:
            stdout.print(turn, key)
            if key.startswith("key number 1"): held = made(2)
            elif len(held) == 2: held = made(6)
        stdout.print(len(held))
        for key, value in held.items():
            if value == 1: held = made(3)
            stdout.print(key, value)
"#,
    )?;
    assert_eq!(
        printed,
        "\
0 key number 0 of 4
0 key number 1 of 4
0 key number 2 of 4
0 key number 3 of 4
6
key number 0 of 6 0
key number 1 of 6 1
key number 2 of 6 2
key number 3 of 6 3
key number 4 of 6 4
key number 5 of 6 5
1 key number 0 of 3
1 key number 1 of 3
1 key number 2 of 3
6
key number 0 of 6 0
key number 1 of 6 1
key number 2 of 6 2
key number 3 of 6 3
key number 4 of 6 4
key number 5 of 6 5
"
    );
    Ok(())
}

/// `for key, ref row in self.rows.items():` changes each value where it is, in a struct's field as
/// in a name, however the loop is left: neither the dict nor what its values hold is copied.
#[test]
fn a_loop_changing_the_values_of_a_fields_dict_copies_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Inner:
    rows: dict[str, list[int]]

struct Whole:
    rows: dict[str, list[int]]
    more: dict[str, Inner]
    marks: dict[str, int]

    def grow(ref self, turn: int) -> int:
        for name, ref row in self.rows.items():
            row.append(turn)
            if turn % 3 == 0 and name == "b": break
        for name, ref row in self.more["a"].rows.items():
            row.append(turn)
            if turn % 5 == 0: return 1
        for _, ref mark in self.marks.items(): mark += turn
        return 0

def rows() -> dict[str, list[int]]:
    return {"a": [1], "b": [2], "c": [3]}

def main(stdout: Stdout):
    mut whole = Whole(rows(), {"a": Inner(rows())}, {"x": 1, "y": 2})
    mut early = 0
    for turn in range(50): early += whole.grow(turn)
    stdout.print(early, whole.marks, [len(row) for row in whole.rows.values()])
    stdout.print([len(row) for row in whole.more["a"].rows.values()])
"#;
    assert_eq!(
        printed_by("field_values", source)?,
        "10 {\"x\": 1001, \"y\": 1002} [51, 51, 34]\n[51, 41, 41]\n"
    );
    let counts = counts_of("field_values_counts", source)?;
    assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

/// `self.rows[key].append(named(turn)?)` in a loop that changes the same struct's items copies
/// nothing: a failure writes the loop's item back on its way out, which changes nothing for the
/// code that goes on.
#[test]
fn a_change_in_a_loop_whose_argument_can_fail_copies_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"error Bad:
    at: int

struct Book:
    rows = {0: ["first"], 1: ["second"]}
    notes = ["n", "m"]

    def fill(ref self, turn: int) fails Bad:
        for at, ref note in enumerate(self.notes):
            note += "!"
            self.rows[at].append(named(turn + at)?)
            note += "."

def named(turn: int) -> str fails Bad:
    if turn % 5 == 4: fail Bad(turn)
    return f"turn {turn}"

def main(stdout: Stdout):
    mut book = Book()
    mut failed = 0
    for turn in range(10):
        book.fill(turn) except Bad(_): failed += 1
    stdout.print(failed, book.notes)
    stdout.print([len(row) for row in book.rows.values()], book.rows[1][-1])
"#;
    assert_eq!(
        printed_by("loop_can_fail", source)?,
        "4 [\"n!.!.!.!.!!.!.!.!.!\", \"m!.!.!.!!.!.!.!\"]\n[9, 7] turn 8\n"
    );
    let counts = counts_of("loop_can_fail_counts", source)?;
    assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{counts}");
    Ok(())
}
