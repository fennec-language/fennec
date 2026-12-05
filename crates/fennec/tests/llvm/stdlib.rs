//! The standard library's calls natively: regexes, crypto, SQLite, processes, files, tables and small calls.

use std::path::Path;
use std::process::{Command, Output};

use crate::executables::{FENNEC_DEADLINE, Within};

use super::common::{
    apart_from, both_built, count, counts_of, fennec, fennec_literal, folder, outcome, pinned_outcome_of,
    printed_and_counts, printed_by, prints_in_both_builds, prints_with_nothing_left, read_until_its_last_use,
    ready, same_as_expected_in_both_builds, same_as_pinned, same_in_place_and_boxed,
};

/// The rest of the rows Fable's matrix was missing, for structs held in place: one holding a
/// `shared` handle in a list, as a dict's value, in a message and in a capture, each copy writing
/// the one list, which is freed once; one holding a capability, whole and narrowed with `only`;
/// one holding an iterator; and a list of them sorted where it is by a key. It prints the same
/// with every type boxed, and ends with nothing held.
#[test]
fn a_struct_in_place_holds_a_handle_a_capability_and_an_iterator_as_it_would_boxed() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    same_in_place_and_boxed("rest_in_place", REST_IN_PLACE, REST_IN_PLACE_PRINTS)
}

const REST_IN_PLACE: &str = r#"# The rest of the rows Fable's matrix was missing, for structs now held in place: one holding a
# shared handle in a list, a dict, a message and a capture, one holding a capability whole and
# narrowed, one holding an iterator, and a list of them sorted where it is by a key.

from std.concurrent import Closed, channel

struct Holder:
    audit: shared list[str]
    label: str
    tags: dict[str, int]

struct Files:
    fs: Fs
    root: str
    tags: dict[str, int]

struct Walk:
    numbers: Iterator[int]
    name: str

struct Item:
    id: int
    name: str
    counts: dict[str, int]

def item(n: int) -> Item:
    return Item(id=n, name=f"a name long enough for a block {n}", counts={f"k{n}": n})

def holding(log: shared list[str], n: int) -> Holder:
    return Holder(audit=log, label=f"a label long enough for a block {n}", tags={f"t{n}": n})

def write(holder: Holder, line: str):
    lock holder.audit as ref lines:
        lines.append(line)
    return

def size(holder: Holder) -> int:
    lock holder.audit as lines:
        return len(lines)

def upto(limit: int) -> Iterator[int]:
    for n in range(limit):
        yield n * n

def total(walk: Walk) -> int:
    mut added = 0
    for n in walk.numbers:
        added += n
    return added

def looked(files: Files, path: str) -> str:
    found = files.fs.exists(path) except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other(
    ): return f"{files.root} can't look at {path}"
    return f"{files.root} sees {path}: {found}"

def main(stdout: Stdout, fs: Fs):
    noise = [item(n + 50) for n in range(4)]
    shared log = list[str]()
    # A shared handle in a struct, in a list and as a dict's value: every copy writes the one list.
    holders = [holding(log, n) for n in range(3)]
    by_label = {holder.label: holder for holder in holders}
    write(holders[1], "through the list")
    write(by_label["a label long enough for a block 2"], "through the dict")
    stdout.print(size(holders[0]), holders[2].label == by_label["a label long enough for a block 2"].label, len(by_label))
    # In a message, and in a capture.
    with channel[Holder](size=2) as box:
        box.sender().send(holders[0]) except Closed():
            stdout.print("closed")
        got = box.receive() else holding(log, 9)
        write(got, "through the message")
        stdout.print(got.label, size(got))
    held = holders[1]
    count = () => size(held)
    write(held, "beside the capture")
    stdout.print(count(), held.tags)
    # A capability, whole and narrowed.
    whole = Files(fs=fs, root="a root long enough for a block: everything", tags={"w": 1})
    narrow = Files(fs=fs.only("saves"), root="a root long enough for a block: saves", tags={"n": 2})
    kept = [whole, narrow]
    stdout.print(looked(kept[0], "no-such-file-here"))
    stdout.print(looked(kept[1], "no-such-file-here"))
    # An iterator.
    walk = Walk(numbers=upto(5), name="a walk long enough for a block of its own")
    stdout.print(walk.name, total(walk))
    # Sorted where it is, by a key.
    mut items = [item(n) for n in [3, 1, 2]]
    items.sort(key=it => it.name)
    stdout.print([it.id for it in items], items[0] == item(1), items[0])
    items.sort(key=it => -it.id)
    stdout.print([it.id for it in items], len(noise))
    return
"#;

const REST_IN_PLACE_PRINTS: &str = r#"2 True 3
a label long enough for a block 0 3
4 {"t1": 1}
a root long enough for a block: everything sees no-such-file-here: False
a root long enough for a block: saves can't look at no-such-file-here
a walk long enough for a block of its own 30
[1, 2, 3] True Item(id=1, name="a name long enough for a block 1", counts={"k1": 1})
[3, 2, 1] 4
"#;

/// A std module's exported constant, read through its module and imported by name, which
/// natively are the same text.
#[test]
fn a_std_constant_reads_both_ways_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "std_constants",
        "from std import string\nfrom std.string import DIGITS, PUNCTUATION\n\ndef main(stdout: Stdout):\n    stdout.print(string.DIGITS, DIGITS, string.DIGITS == DIGITS)\n    stdout.print(len(string.ASCII_LETTERS), len(PUNCTUATION), len(string.WHITESPACE))\n    stdout.print([c for c in \"a1b2\" if string.DIGITS.find(c) is not None])\n",
    )
}

/// `list` of a capability, `round` to places, the codes of text, and clearing and taking keys out
/// of dicts and sets.
#[test]
fn more_small_calls_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "more_small_calls",
        r#"struct Key:
    x: int
    y: int

def main(args: Args, stdout: Stdout):
    stdout.print(len(list(args)))
    for arg in args:
        stdout.print(len(arg) > 0)
    stdout.print(round(3.14159, 2), round(2.5, 0), round(1234.5, -2), round(0.125, 2))
    stdout.print("héllo".codes(), "".codes(), "€".code())
    for code in [65, 233, 8364, -1, 55296, 1114112]:
        text = str.from_code(code) except error:
            stdout.print(error.message)
            continue
        stdout.print(text, len(text))
    mut numbers = {1: 2, 3: 4}
    shared = numbers
    numbers.clear()
    stdout.print(numbers, shared, len(numbers))
    numbers[5] = 6
    stdout.print(numbers)
    mut names = {"a": "b", "a long string that is held in a block": "c"}
    names.clear()
    names["d"] = "e"
    stdout.print(names)
    mut ints = {1, 2, 3}
    kept = ints
    ints.discard(2)
    ints.discard(9)
    _ = ints.remove(3)
    stdout.print(ints, kept)
    ints.clear()
    ints.add(7)
    stdout.print(ints, len(ints))
    mut words = {"a", "b", "a long string that is held in a block"}
    words.discard("a")
    words.discard("nope")
    _ = words.remove("a long string that is held in a block")
    stdout.print(words)
    mut keys = {Key(x=1, y=2), Key(x=3, y=4)}
    keys.discard(Key(x=1, y=2))
    keys.discard(Key(x=9, y=9))
    _ = keys.remove(Key(x=3, y=4))
    stdout.print(keys, len(keys))
"#,
    )
}

/// The coverage lane's repro: a struct whose fields default to a list, a dict and a list of
/// pairs that are module constants, changed on the main thread, in `parallel` and in a task.
const CONSTANT_DEFAULTS: &str = r#"from std.concurrent import Crashed

struct Point:
    x: int
    y: int

    def moved(ref self, by: int):
        self.x += by

NUMBERS3 = [12, 13]
COUNTS3 = {"a": 12}
NOTHING3 = list[(str, int)]()
SPOT3 = Point(x=12, y=1)

struct Bin3:
    at = 0
    items = NOTHING3
    counts = COUNTS3
    numbers = NUMBERS3

    def pushed(ref self, n: int):
        self.items.append(("x", n))
        self.counts["n"] = n
        self.numbers.append(n)

    def top(ref self) -> int:
        last = self.items.pop() else return -1
        return last[1]

def used3(n: int) -> str:
    mut bin = Bin3()
    bin.pushed(n)
    top = bin.top()
    mut mine = NUMBERS3
    mine.append(n)
    mine[0] = n
    mut spot = SPOT3
    spot.moved(n)
    mut counts = COUNTS3
    counts["m"] = n
    return f"{top} {len(bin.items)} {bin.counts} {bin.numbers} {mine} {spot} {counts} {len(NOTHING3)} {NUMBERS3} {COUNTS3} {SPOT3}"

struct Said3:
    texts: list[str]

def tasked3(said: shared Said3):
    text = used3(2)
    lock said as ref held:
        held.texts.append(text)
    return

def constants3(stdout: Stdout) fails Crashed:
    shared said = Said3(texts=list[str]())
    stdout.print(len(NUMBERS3), len(COUNTS3), len(NOTHING3), SPOT3.x)
    stdout.print("main", used3(1))
    for line in [used3(i) for i in parallel(range(3))]:
        stdout.print("parallel", line)
    with launch(() => tasked3(said))?:
        pass
    lock said as held:
        for text in held.texts:
            stdout.print("task", text)
    stdout.print("after", used3(3), NUMBERS3, COUNTS3, len(NOTHING3))
    return

def main(stdout: Stdout) fails Crashed:
    constants3(stdout)?
    return
"#;

/// What [`CONSTANT_DEFAULTS`] prints.
const CONSTANT_DEFAULTS_PRINTED: &str = r#"2 1 0 12
main 1 0 {"a": 12, "n": 1} [12, 13, 1] [1, 13, 1] Point(x=13, y=1) {"a": 12, "m": 1} 0 [12, 13] {"a": 12} Point(x=12, y=1)
parallel 0 0 {"a": 12, "n": 0} [12, 13, 0] [0, 13, 0] Point(x=12, y=1) {"a": 12, "m": 0} 0 [12, 13] {"a": 12} Point(x=12, y=1)
parallel 1 0 {"a": 12, "n": 1} [12, 13, 1] [1, 13, 1] Point(x=13, y=1) {"a": 12, "m": 1} 0 [12, 13] {"a": 12} Point(x=12, y=1)
parallel 2 0 {"a": 12, "n": 2} [12, 13, 2] [2, 13, 2] Point(x=14, y=1) {"a": 12, "m": 2} 0 [12, 13] {"a": 12} Point(x=12, y=1)
task 2 0 {"a": 12, "n": 2} [12, 13, 2] [2, 13, 2] Point(x=14, y=1) {"a": 12, "m": 2} 0 [12, 13] {"a": 12} Point(x=12, y=1)
after 3 0 {"a": 12, "n": 3} [12, 13, 3] [3, 13, 3] Point(x=15, y=1) {"a": 12, "m": 3} 0 [12, 13] {"a": 12} Point(x=12, y=1) [12, 13] {"a": 12} 0
"#;

/// The same for a dict of lists, a text too long for a header, and a nested struct's list.
const DEFAULTS_OF_EVERY_KIND: &str = r#"from std.concurrent import Crashed

NAMES = {"a": [1]}
GREETING = "a text longer than any header holds"
EMPTY = list[int]()

struct Inner:
    seen = EMPTY

struct Shelf:
    names = NAMES
    text = GREETING
    inner = Inner()

    def filled(ref self, n: int):
        self.names["b"] = [n]
        self.names["a"].append(n)
        self.text += "!"
        self.inner.seen.append(n)

def used(n: int) -> str:
    mut shelf = Shelf()
    shelf.filled(n)
    mut again = Shelf()
    again.inner.seen.append(n + 10)
    return f"{shelf.names} {shelf.text} {shelf.inner.seen} {again.inner.seen} {NAMES} {GREETING} {EMPTY}"

struct Said:
    texts: list[str]

def tasked(said: shared Said):
    text = used(2)
    lock said as ref held:
        held.texts.append(text)
    return

def main(stdout: Stdout) fails Crashed:
    shared said = Said(texts=list[str]())
    stdout.print("main", used(1))
    for line in [used(i) for i in parallel(range(3))]:
        stdout.print("parallel", line)
    with launch(() => tasked(said))?:
        pass
    lock said as held:
        for text in held.texts:
            stdout.print("task", text)
    stdout.print("after", used(3), NAMES, GREETING, EMPTY)
    return
"#;

/// What [`DEFAULTS_OF_EVERY_KIND`] prints.
const DEFAULTS_OF_EVERY_KIND_PRINTED: &str = r#"main {"a": [1, 1], "b": [1]} a text longer than any header holds! [1] [11] {"a": [1]} a text longer than any header holds []
parallel {"a": [1, 0], "b": [0]} a text longer than any header holds! [0] [10] {"a": [1]} a text longer than any header holds []
parallel {"a": [1, 1], "b": [1]} a text longer than any header holds! [1] [11] {"a": [1]} a text longer than any header holds []
parallel {"a": [1, 2], "b": [2]} a text longer than any header holds! [2] [12] {"a": [1]} a text longer than any header holds []
task {"a": [1, 2], "b": [2]} a text longer than any header holds! [2] [12] {"a": [1]} a text longer than any header holds []
after {"a": [1, 3], "b": [3]} a text longer than any header holds! [3] [13] {"a": [1]} a text longer than any header holds [] {"a": [1]} a text longer than any header holds []
"#;

/// A struct field that defaults to a module constant holds that constant's block, which is never
/// freed and is shared by every reader, so it's never taken as made alone: changing the field
/// copies it. A list, a dict, a long text and a nested struct's list, on the main thread, in
/// `parallel` and in a launched task, in both builds, checking proofs and not. The constants
/// stay as written. The coverage lane's fuzz found a false proof here, before #1531.
#[test]
fn a_field_defaulting_to_a_constant_is_shared_however_it_is_changed() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let programs = [
        (CONSTANT_DEFAULTS, CONSTANT_DEFAULTS_PRINTED),
        (DEFAULTS_OF_EVERY_KIND, DEFAULTS_OF_EVERY_KIND_PRINTED),
    ];
    for (source, wanted) in programs {
        for how in [&[][..], &["--release"][..]] {
            for proofs in ["0", "1"] {
                let dir = folder("constant_defaults")?;
                let (program, executable) = (dir.join("defaults.fen"), dir.join("defaults"));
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
                    wanted,
                    "{how:?} proofs {proofs}: {}",
                    String::from_utf8_lossy(&ran.stderr)
                );
            }
        }
    }
    Ok(())
}

/// What closures and generators capture, of each kind, comes out as pinned:
/// a closure giving back what it captured as it is, generator expressions yielding a captured
/// string, struct, list, bool, int or float, nested generators and generators with `while`,
/// comprehensions inside generators and the other way round, and a closure inside a generator.
#[test]
fn captures_of_every_kind_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "captures",
        r#"struct Pair:
    name: str
    count: int

def joined(parts: Iterator[str]) -> str:
    mut whole = ""
    for part in parts:
        whole = whole + part
    return whole

def apply(change: (int) -> str, x: int) -> str:
    return change(x)

def twice(word: str) -> Iterator[str]:
    yield word
    yield word

def outer(word: str, times: int) -> Iterator[str]:
    for w in twice(word):
        for _ in range(times):
            yield w

def counting(word: str, limit: int) -> Iterator[str]:
    mut n = 0
    while n < limit:
        yield word
        n += 1

def main(stdout: Stdout):
    small = "ab"
    big = "a string long enough to live in a block"
    n = 7
    pair = Pair(name="kit", count=2)
    items = [1, 2]
    flag = True
    # closures returning a captured value as it is
    stdout.print(apply((x) => small, 1), len(apply((x) => big, 1)), apply((x) => str(n), 1))
    stdout.print(apply((x) => pair.name, 0), apply((x) => f"{items}", 0))
    # generator expressions yielding captures as they are, of each kind
    stdout.print(list(pair for _ in range(2)), list(items for _ in range(2)), list(flag for _ in range(2)))
    stdout.print(list(n for _ in range(2)), list(1.5 for _ in range(2)), joined(pair.name for _ in range(2)))
    # nested generators and generator functions
    stdout.print(joined(outer("xy", times=2)), joined(counting(small, limit=3)))
    stdout.print(joined(w for w in twice(small)), joined(small for w in twice("q")))
    # comprehensions inside generators, and generators inside comprehensions
    stdout.print(list([small, w] for w in twice("z")), [joined(small for _ in range(k)) for k in range(3)])
    stdout.print(joined(s for s in [small, big] if len(s) < 5), sum(n for _ in range(3)))
    # a closure inside a generator, and a generator inside a closure
    stdout.print(joined(apply((x) => small, 0) for _ in range(2)), apply((x) => joined(small for _ in range(x)), 2))
"#,
    )
}

/// A nested function with a `ref` parameter, as the tour's `count(word, ref seen)`, changes what
/// it's given: a dict, an int it gives back too with a default left out or named, a struct item
/// of a list, a list grown in a loop, with what it captures beside them. A closure's type can't say
/// which parameters it changes, so the build stopped: "it has a nested function with a `mut`
/// parameter" (#2935). It prints what the reference evaluator prints, with nothing left.
#[test]
fn a_nested_function_changes_what_it_s_given_by_ref() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = ("nested_ref_parameters", NESTED_REF_PARAMETERS);
    let wanted = "{\"a\": 2, \"b\": 1, \"a text long enough to need a block of its own\": 1}\n10 40 40\nash! [10] vex! [1, 5]\n2 y and more, long enough to need a block of its own\n";
    prints_in_both_builds(name, source, wanted)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

const NESTED_REF_PARAMETERS: &str = r#"struct Tally:
    name: str
    marks: list[int]

def counts(words: list[str]) -> dict[str, int]:
    def count(word: str, ref seen: dict[str, int]):
        seen[word] = (seen.get(word) else 0) + 1

    mut seen = dict[str, int]()
    for word in words:
        count(word, ref seen)
    return seen

def main(stdout: Stdout):
    stdout.print(counts(["a", "b", "a", "a text long enough to need a block of its own"]))
    step = 10
    def bump(ref total: int, by=1) -> int:
        total += by * step
        return total
    mut total = 0
    stdout.print(bump(ref total), bump(ref total, by=3), total)
    def mark(ref tally: Tally, point: int):
        tally.marks.append(point)
        tally.name = tally.name + "!"
    mut tallies = [Tally(name="ash", marks=[]), Tally(name="vex", marks=[1])]
    mark(ref tallies[1], point=5)
    mark(ref tallies[0], point=step)
    stdout.print(tallies[0].name, tallies[0].marks, tallies[1].name, tallies[1].marks)
    def grow(ref items: list[str], word: str):
        items.append(word + " and more, long enough to need a block of its own")
    mut items: list[str] = []
    for word in ["x", "y"]:
        grow(ref items, word=word)
    stdout.print(len(items), items[1])
"#;

/// A nested function called with an argument named, as `scaled(5, by=3)`, or with a default left
/// out, takes each where it names: the arguments run in the order they're written, and land in
/// their parameters. So does one a `with` source calls where it's written in. Before, a closure call
/// that named an argument wasn't lowered. The oracle prints the same, debug and release.
#[test]
fn a_nested_function_s_arguments_land_where_they_name() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("nested_named_arguments", NESTED_NAMED_ARGUMENTS, "15 10 24\n[4, 6]\n15\n")?;
    // A nested function named as a `with` source's function, given a name apart where the source is
    // written in, still takes its named argument.
    prints_in_both_builds("nested_named_apart", NESTED_NAMED_APART, "521\n")
}

const NESTED_NAMED_APART: &str = r"def total() -> int:
    return 5

def opened() -> with int:
    lend total()

def counted() -> int:
    def total(by=1) -> int:
        return 7 * by
    with opened() as got:
        return got * 100 + total(by=3)

def main(stdout: Stdout):
    stdout.print(counted())
";

const NESTED_NAMED_ARGUMENTS: &str = r"def noted(value: int, ref log: list[int]) -> int:
    log.append(value)
    return value

def opened() -> with int:
    def scaled(value: int, by=2) -> int:
        return value * by
    lend scaled(5, by=3)

def main(stdout: Stdout):
    def scaled(value: int, by=2) -> int:
        return value * by
    mut log = list[int]()
    reversed = scaled(by=noted(4, ref log), value=noted(6, ref log))
    stdout.print(scaled(5, by=3), scaled(5), reversed)
    stdout.print(log)
    with opened() as got:
        stdout.print(got)
";

/// A file opened to read through an `Fs` that only reads is read, and closed when its block
/// ends. Closing it used to fail as a write would, so `main` failed after the file was read: the
/// reference evaluator, which closes it, printed the same and ended differently.
#[test]
fn a_file_read_through_a_read_only_fs_is_closed_when_its_block_ends() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("read_only_close")?;
    let program = dir.join("reads.fen");
    std::fs::write(
        &program,
        r#"def main(stdout: Stdout, fs: Fs) fails IoError:
    fs.write_text("note.txt", "kept")?
    reader = fs.read_only()
    with reader.open("note.txt")? as file:
        stdout.print(file.read_text()?)
    # And a second time, as the first was closed.
    with reader.open("note.txt")? as file:
        stdout.print(len(file.read_text()?))
    return
"#,
    )?;
    let executable = dir.join("reads");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).env("FENNEC_COUNTS", "1").output_within()?;
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "kept\n4\n", "{said}");
    assert_eq!(ran.status.code(), Some(0), "{said}");
    assert!(said.contains(" live 0"), "{said}");
    std::fs::remove_dir_all(&dir)
}

#[test]
fn regexes_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "regexes",
        r#"from std.re import Regex, is_regex

def main(stdout: Stdout):
    words = Regex(r"(\w)(\w*)")
    for found in words.find_all("fox and éclair"):
        stdout.print(found.text, found.start, found.end, len(found.groups), found.groups[0], found.groups[1])
    optional = Regex(r"a(x)?b")
    for found in optional.find_all("ab axb"):
        stdout.print(found.text, found.groups[0] is None)
    stdout.print(words.replace("fox den", r"\2\1"), len(Regex(" +").split("a  b c")))
    stdout.print(is_regex("("), is_regex("a+"))
    first = Regex(r"\d+").search("ab 42 7")
    if first is not None:
        stdout.print(first.text, first.start)
    stdout.print(Regex(r"\d+").match("ab 42") is None)
"#,
    )
}

/// `re.pattern_problem` says what's wrong with text that isn't a pattern, as a `Regex` built from
/// it would, for a program to report a pattern from outside rather than stop on it.
#[test]
fn a_patterns_problem_is_what_a_regex_built_from_it_would_say() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "pattern_problems",
        r#"from std.re import is_regex, pattern_problem

def main(stdout: Stdout):
    for pattern in ["[0-9+", "a{2,1}", "(" * 251 + "a" + ")" * 251]:
        stdout.print(is_regex(pattern), pattern_problem(pattern))
"#,
    )
}

/// A value an arrow function captures is kept for every call of it, though making the arrow is
/// the last read written where the value is, and one read again after is kept for that too.
#[test]
fn a_value_an_arrow_captures_is_kept_for_its_calls() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    read_until_its_last_use(
        "captured_by_an_arrow",
        CAPTURED_BY_AN_ARROW,
        "hi 0 1 hi 0!2\n4 i0\nhi 1 1 hi 1!2\n4 i1\nhi 2 1 hi 2!2\n4 i2\n",
    )
}

const CAPTURED_BY_AN_ARROW: &str = r#"def apply(run: (int) -> str, n: int) -> str:
    return run(n)

def count_with(run: () -> int) -> int:
    return run() + run()

def main(stdout: Stdout):
    rounds = 3
    for round in range(rounds):
        greeting = f"hi {round}"
        stdout.print(apply((x) => f"{greeting} {x}", 1), apply((x) => f"{greeting}!{x}", 2))
        items = [f"i{round}", "j"]
        stdout.print(count_with(() => len(items)), items[0])
"#;

/// What the next test builds: loops over a text's parts, `for part in text.split(separator)`.
const LOOP_SPLIT: &str = r#"struct Log:
    text: str

    ## The lines that have a word in them, counted through a field.
    def busy(self) -> int:
        mut count = 0
        for line in self.text.split("\n"):
            if line != "":
                count += 1
        return count

## Each part between brackets, so empty ones show.
def shown(text: str, separator: str) -> str:
    mut out = ""
    for part in text.split(separator):
        out += f"[{part}]"
    return out

## A text made for the loop, which nothing else holds.
def made(count: int) -> str:
    padding = "z" * 30
    return ",".join([f"{at}-{padding}" for at in range(count)])

error Bad:
    why: str

## The separator, after changing the text its loop is over.
def swap(ref line: str) -> str:
    line = "x;y"
    return ";"

## The first part longer than three bytes, given back from inside the loop.
def first_long(text: str) -> str:
    for part in text.split(","):
        if len(part) > 3:
            return part
    return ""

## A part's size, failing for one that starts with "bad".
def checked(part: str) -> int fails Bad:
    if part.startswith("bad"):
        fail Bad(part)
    return len(part)

## The parts' sizes added up, leaving the loop through `?` at the first bad one.
def total_of(text: str) -> int fails Bad:
    mut total = 0
    for part in text.split(","):
        total += checked(part)?
    return total

## Fails from inside the loop at the first bad part.
def first_bad(text: str) -> int fails Bad:
    for part in text.split(","):
        if part.startswith("bad"):
            fail Bad(part)
    return 0

def main(stdout: Stdout):
    # Empty parts at either end and between, a separator not there, and an empty text.
    stdout.print(
        shown("a,b,,c", separator=","),
        shown("a,b,", separator=","),
        shown(",a", separator=","),
    )
    stdout.print(shown("abc", separator=","), shown("", separator=","), shown(",", separator=","))
    # Separators of two bytes, of more than eight, and ones that overlap themselves.
    stdout.print(
        shown("x::y::::z", separator="::"),
        shown("aaaa", separator="aa"),
        shown("aaaaa", separator="aa"),
    )
    long = "<--separator-->"
    stdout.print(
        shown(f"one{long}two{long}{long}three", separator=long),
        shown("<--separator", separator=long),
    )
    # Text that isn't ASCII, split on it and around it.
    stdout.print(
        shown("é,ü,ß", separator=","),
        shown("aébéc", separator="é"),
        shown("日本語の日本", separator="日本"),
    )
    # Parts long enough to be blocks of their own, from a text a call made.
    mut sizes = 0
    mut parts = 0
    for item in made(500).split(","):
        sizes += len(item)
        parts += 1
    stdout.print(parts, sizes)
    # Loops inside loops, leaving early and going round again, from a name and a field.
    text = "GET /a 200\nPOST /b 500\n\nGET /c 404\nPUT /d 200"
    mut words = 0
    mut seen = list[str]()
    for line in text.split("\n"):
        if line == "": continue
        if line.startswith("PUT"): break
        for word in line.split(" "):
            words += 1
            seen.append(word)
    held = Log(text=text)
    stdout.print(words, seen, held.busy())
    # The loop goes through the text as it was, whatever its body does to the name.
    mut grown = "a-b-c"
    mut rounds = 0
    for part in grown.split("-"):
        grown = grown + "-" + part
        rounds += 1
    stdout.print(rounds, grown)
    # A separator from a name.
    separator = ";"
    mut total = 0
    for number in "1;22;333".split(separator):
        total += len(number)
    stdout.print(total)
    # A separator that changes the text's name: the loop splits the text as it was read.
    mut line = "a,b"
    mut taken = list[str]()
    for part in line.split(swap(ref line)):
        taken.append(part)
    stdout.print(taken, line)
    # Leaving by a return, by `?` and by `fail`, from parts that are blocks of their own.
    padding = "z" * 30
    found = first_long(f"a,bb,ccc{padding},dddd{padding}")
    stdout.print(len(found), found[:4])
    good = total_of(f"1{padding},22{padding}") except Bad(): -1
    bad = total_of(f"1{padding},bad{padding},333{padding}") except Bad(): -2
    early = first_bad(f"x{padding},bad{padding}") except Bad(): -3
    stdout.print(good, bad, early)
    return
"#;

/// A loop over a text's parts, `for part in text.split(separator)`, takes them a part at a time
/// with no list of them all: empty parts at either end and between, a separator that isn't
/// there, an empty text, separators of two bytes and of more than eight, ones that overlap
/// themselves, text that isn't ASCII, parts that are blocks of their own from a text a call
/// made, loops inside loops leaving early and going round again, a field, a text its own loop
/// changes, a separator from a name, a separator that changes the text's name, and leaving by a
/// return, by `?` and by `fail`. It prints what `split`'s list gives, with nothing left. An empty
/// separator from a name fails as `split` does, where the call is.
#[test]
fn a_loop_over_a_split_makes_no_list() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by("loop_split", LOOP_SPLIT)?,
        "[a][b][][c] [a][b][] [][a]\n[abc] [] [][]\n[x][y][][z] [][][] [][][a]\n[one][two][][three] [<--separator]\n[é][ü][ß] [a][b][c] [][語の][]\n500 16890\n9 [\"GET\", \"/a\", \"200\", \"POST\", \"/b\", \"500\", \"GET\", \"/c\", \"404\"] 4\n3 a-b-c-a-b-c\n6\n[\"a,b\"] x;y\n33 cccz\n63 -2 -3\n"
    );
    let counts = counts_of("loop_split_counts", LOOP_SPLIT)?;
    assert!(counts.contains(" allocations 1041 ") && counts.ends_with(" live 0"), "{counts}");
    let dir = folder("loop_split_empty_separator")?;
    let (program, executable) = (dir.join("empty.fen"), dir.join("empty"));
    std::fs::write(
        &program,
        "def main(stdout: Stdout):\n    separator = \"\"\n    for part in \"abc\".split(separator):\n        stdout.print(part)\n",
    )?;
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(!ran.status.success());
    let said = String::from_utf8_lossy(&ran.stderr);
    let mut lines = said.lines();
    assert_eq!(lines.next(), Some("error: can't split by an empty string"), "{said}");
    assert!(lines.next().is_some_and(|place| place.ends_with("empty.fen:3:17")), "{said}");
    Ok(())
}

const SPLIT_PART: &str = r#"def swap(ref line: str) -> int:
    line = f"x {line}"
    return 1

def part_of(path: str, at: int) -> str:
    return path.split("/")[at]

def main(stdout: Stdout):
    path = "/users/12"
    stdout.print(path.split("/")[0], path.split("/")[1], path.split("/")[2])
    # A separator from a name and longer than a byte, one that overlaps itself, and text that
    # isn't ASCII.
    between = "->"
    stdout.print("a->b->->c".split(between)[2], "a->b->->c".split(between)[3], "é,ü,ß".split(",")[1])
    stdout.print("aaaaa".split("aa")[2], "日本語の日本".split("日本")[1])
    # A place from a name, counting from the end when it's below zero.
    for at in range(-3, 3):
        stdout.print(at, part_of("/a/bc", at))
    stdout.print("x,y,z".split(",")[-1], "x,y,z".split(",")[-3])
    # Working out the place changes the text's name: the part is of the text as it was read.
    mut line = "a b c"
    stdout.print(line.split(" ")[swap(ref line)], line)
    # Parts that are blocks of their own.
    long = "a long part of more than twenty-three bytes|and another one just as long as that one"
    stdout.print(long.split("|")[1], long.split("|")[0])
    # Texts made as the program runs, a part of each and none of their lists.
    mut total = 0
    for i in range(1000):
        total = total + len(f"/users/{i}".split("/")[2]) + len(f"{i},,{i}".split(",")[1])
    stdout.print(total)
"#;

/// `text.split(separator)[place]` finds the part where it is, with no list of them all made: the
/// parts before it are passed over as a loop over the split goes through them. Places from a name
/// and written as numbers, from the end, a separator from a name and longer than a byte, one that
/// overlaps itself, text that isn't ASCII, parts that are blocks of their own, and a place whose
/// working out changes the text's name each give what `split`'s list gives. Two thousand parts
/// taken from texts made as it runs make no list, and nothing is left. A place past the last part
/// stops the program as `items[place]` does, and an empty separator fails as `split` does, before
/// the place is worked out.
#[test]
fn a_part_of_a_split_is_found_with_no_list_made() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by("split_part", SPLIT_PART)?,
        " users 12\n c ü\na 語の\n-3 \n-2 a\n-1 bc\n0 \n1 a\n2 bc\nz x\nb x a b c\n\
         and another one just as long as that one a long part of more than twenty-three bytes\n2890\n"
    );
    let counts = counts_of("split_part_counts", SPLIT_PART)?;
    assert!(counts.contains(" allocations 18 ") && counts.ends_with(" live 0"), "{counts}");
    let past = "def main(stdout: Stdout):\n    at = 3\n    stdout.print(\"a/b\".split(\"/\")[at - 2])\n    \
                stdout.print(\"a/b\".split(\"/\")[at])\n";
    let (printed, said) = stopped_by("split_part_past", past)?;
    assert_eq!(printed, "b\n");
    let mut lines = said.lines();
    assert_eq!(lines.next(), Some("error: index 3 is out of range for length 2"), "{said}");
    assert!(lines.next().is_some_and(|place| place.ends_with("split_part_past.fen:4:18")), "{said}");
    let empty = "def place(stdout: Stdout) -> int:\n    stdout.print(\"the place\")\n    return 0\n\n\
                 def main(stdout: Stdout):\n    separator = \"\"\n    \
                 stdout.print(\"abc\".split(separator)[place(stdout)])\n";
    let (printed, said) = stopped_by("split_part_empty", empty)?;
    assert_eq!(printed, "");
    let mut lines = said.lines();
    assert_eq!(lines.next(), Some("error: can't split by an empty string"), "{said}");
    assert!(lines.next().is_some_and(|place| place.ends_with("split_part_empty.fen:7:18")), "{said}");
    Ok(())
}

/// Builds and runs a program through LLVM that stops, giving back what it printed and what it
/// said as it stopped.
fn stopped_by(name: &str, source: &str) -> std::io::Result<(String, String)> {
    let dir = folder(name)?;
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, source)?;
    let executable = dir.join(name);
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(!ran.status.success(), "{name} ran to its end");
    Ok((String::from_utf8_lossy(&ran.stdout).into_owned(), String::from_utf8_lossy(&ran.stderr).into_owned()))
}

/// Pieces put on a string that's joined from a list, `out.append(...)` then `"".join(out)`, go
/// on with no block made for them: a number's text, as `str(n)` or in an f-string, is written as a
/// header, and a short string with characters past ASCII is counted where it is. Each made a block
/// that was copied from and let go of: 3,996 blocks here, and now only the joined string's growth.
#[test]
fn pieces_joined_into_a_string_make_no_blocks_of_their_own() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let counts = counts_of("pieces_joined", PIECES_JOINED)?;
    assert!(count(&counts, "allocations") < Some(40), "{counts}");
    prints_in_both_builds("pieces_joined", PIECES_JOINED, "11518\n")?;
    prints_in_both_builds(
        "pieces_joined_edges",
        PIECES_JOINED_EDGES,
        "0<0>-1<-1>7<7>1234567890<1234567890>-9223372036854775808<-9223372036854775808>9223372036854775807<9223372036854775807>1.5[1.5]-0.0[-0.0]1e+300[1e+300]0.1[0.1]-2.25[-2.25]é(é)日本(日本)🦊(🦊)fóx12(fóx12)ab(ab)ça va très bien(ça va très bien)xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxé(xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxé)\n298 ) é ]\n2\n",
    )
}

/// Random strings of characters one to four bytes long, joined from a list in random pieces, against
/// the same pieces added with `+`: lengths and slices agree, where the pieces' characters are counted
/// as they go on, a string's bytes but those that go on a character. Three thousand cases.
#[test]
fn random_pieces_joined_count_their_characters_as_added_ones_do() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("pieces_counted", PIECES_COUNTED, "checked 2978 wrong 0\n")
}

const PIECES_COUNTED: &str = r#"## Random strings of characters one to four bytes long, put on a string joined from a list in
## random pieces, against the same pieces added with `+`: lengths and slices must agree.
struct Random:
    state: int

    def below(ref self, limit: int) -> int:
        self.state = (self.state * 1103515245 + 12345) % 2147483648
        return (self.state // 65536) % limit

def piece(ref random: Random) -> str:
    letters = ["a", "Z", "é", "ñ", "日", "€", "🦊", "𝄞", " ", "0"]
    mut text = ""
    for _ in range(random.below(8)):
        text += letters[random.below(len(letters))]
    return text

def main(stdout: Stdout):
    mut random = Random(state=7)
    mut wrong = 0
    mut checked = 0
    for _ in range(3000):
        mut out = []
        mut added = ""
        mut counted = 0
        for _ in range(random.below(12) + 1):
            part = piece(ref random)
            out.append(part)
            added = added + part
            counted += len(part)
        joined = "".join(out)
        if len(joined) != counted or len(joined) != len(added) or joined != added:
            wrong += 1
        if len(joined) > 0:
            start = random.below(len(joined))
            end = start + random.below(len(joined) - start + 1)
            if joined[start:end] != added[start:end] or joined[start] != added[start]:
                wrong += 1
            checked += 1
    stdout.print("checked", checked, "wrong", wrong)
"#;

const PIECES_JOINED: &str = r#"def main(stdout: Stdout):
    mut out = []
    for i in range(1000):
        out.append(str(i))
        out.append("é")
        out.append(f"<{i * 3}>")
        out.append("日本")
    text = "".join(out)
    stdout.print(len(text))
"#;

const PIECES_JOINED_EDGES: &str = r#"def joined(numbers: list[int], floats: list[float], words: list[str]) -> str:
    mut out = []
    for n in numbers:
        out.append(str(n))
        out.append(f"<{n}>")
    for f in floats:
        out.append(str(f))
        out.append(f"[{f}]")
    for word in words:
        out.append(word)
        out.append(f"({word})")
    return "".join(out)

def main(stdout: Stdout):
    numbers = [0, -1, 7, 1234567890, -9223372036854775807 - 1, 9223372036854775807]
    floats = [1.5, -0.0, 1e300, 0.1, -2.25]
    words = ["é", "日本", "🦊", "fóx12", "ab", "ça va très bien", "x" * 30 + "é"]
    text = joined(numbers, floats=floats, words=words)
    stdout.print(text)
    stdout.print(len(text), text[-1], text[-2], text[len(text) // 2])
    mut index = 0
    mut seen = 0
    while index < len(text):
        if text[index] == "🦊":
            seen += 1
        index += 1
    stdout.print(seen)
"#;

/// Pieces only ever added to a `list[str]` and joined with `""` are kept as that string, f-strings
/// and `str` going straight on its end: added to in a function given it, joined before more is
/// added, and alongside lists looked at some other way, or joined with something between.
#[test]
fn pieces_joined_once_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def add(n: int, ref out: list[str]):
    if n > 0:
        out.append(f"<{n}:")
        add(n - 1, ref out)
        out.append(str(n))
        out.append(">")

def shown(items: list[str]) -> str:
    return "-".join(items)

def put(ref out: list[str], more: list[str]):
    for item in more:
        out.append(item)

# Its list is given back, not joined, so `put` gets a list from here too.
def gathered(rows: list[list[str]]) -> list[str]:
    mut cells: list[str] = []
    for row in rows:
        put(ref cells, row)
    return cells

def main(stdout: Stdout):
    mut out = ["start "]
    add(3, ref out)
    stdout.print("".join(out))
    mut empty: list[str] = []
    stdout.print(len("".join(empty)))
    mut looked = ["a", "b"]
    looked.append("c")
    stdout.print(len(looked), looked[2], shown(looked), "".join(looked))
    mut again = ["x"]
    first = "".join(again)
    again.append("y")
    stdout.print(first, "".join(again))
    mut words: list[str] = []
    for i in range(5):
        words.append(f"w{i}")
    stdout.print(", ".join(words))
    stdout.print(gathered([["x", "."], [".", "o"]]))
"#;
    for (name, how) in [("pieces", &[][..]), ("pieces_release", &["--release"][..])] {
        let (ours, wanted) = both_built(name, source, how)?;
        assert_eq!(ours, wanted);
    }
    Ok(())
}

/// A narrowed capability is a block owned like any other: made in a function, handed back,
/// copied and replaced each time round a loop, it still says what it allows when it's used.
#[test]
fn narrowed_capabilities_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"from std.process import Output

def narrowed(process: Process) -> Process:
    return process.only("echo")

def main(stdout: Stdout, process: Process):
    mut kept = 0
    for i in range(2000):
        echo = narrowed(process)
        again = echo
        if i % 500 == 0:
            found = again.run("echo", [f"{i}"]) except .NotRun() | .LooksLikeAnOption() | .TimedOut() | .TooMuchOutput(): Output()
            stdout.print(found.stdout.strip())
        kept += 1
    stdout.print(kept)
"#;
    for (name, how) in [("narrowed", &[][..]), ("narrowed_release", &["--release"][..])] {
        let (ours, wanted) = both_built(name, source, how)?;
        assert_eq!(ours, wanted);
    }
    Ok(())
}

#[test]
fn arguments_and_the_clock_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("args-and-clock")?;
    let program = dir.join("program.fen");
    std::fs::write(
        &program,
        "\
from std.time import Clock, Duration

def main(stdout: Stdout, args: Args, clock: Clock):
    stdout.print(len(args), args.program != \"\")
    for arg in args:
        stdout.print(arg)
    stdout.print(args[0], args[-1])
    started = clock.now()
    clock.sleep(Duration.millis(2))
    stdout.print((clock.now() - started).nanos >= 2000000)
    stdout.print(args[5])
",
    )?;
    let executable = dir.join("program");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).args(["one", "two"]).output_within()?;
    let pinned_outcome = pinned_outcome_of(&program, "arguments_and_clock")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "2 True\none\ntwo\none two\nTrue\n");
    assert_eq!(apart_from(&dir, outcome(&ran)), pinned_outcome);
    Ok(())
}

/// What compiled code does through capabilities, failing as well as not.
const NATIVE_CAPABILITIES: &str = "\
from std.path import Path

def main(stdout: Stdout, fs: Fs, process: Process, stdin: Stdin, entropy: Entropy):
    folder = \"native-capabilities\"
    stdout.print(fs.exists(folder).expect(\"it works\"))
    fs.make_dir(folder).expect(\"it works\")
    file = folder + \"/a.txt\"
    fs.write_text(file, \"one\\ntwo\\n\").expect(\"it works\")
    stdout.print(fs.read_text(file).expect(\"it works\"), fs.exists(Path(text=file)).expect(\"it works\"))
    stdout.print(fs.metadata(file).expect(\"it works\").size, fs.metadata(file).expect(\"it works\").is_file)
    stdout.print(fs.list_dir(folder).expect(\"it works\"))
    only = fs.only(folder)
    stdout.print(only.read_text(file).expect(\"it works\"))
    # Outside its folder it can't look at all, which fails rather than saying no.
    exists_value = only.exists(\"/\") except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other(): True
    stdout.print(exists_value)
    _ = only.read_text(\"/etc/hosts\") except hosts:
        stdout.print(hosts.message().endswith(\"native-capabilities\"))
        \"\"
    _ = fs.read_text(\"no such file\") except missing:
        stdout.print(missing.message() != \"\")
        \"\"
    fs.remove(file).expect(\"it works\")
    fs.remove(folder).expect(\"it works\")
    done = process.run(\"echo\", [\"hello\"]).expect(\"it works\")
    stdout.print(done.status, done.stdout, done.stderr == \"\")
    _ = process.run(\"no-such-program-at-all\", []) except unknown:
        stdout.print(unknown.program())
        done
    echo = process.only(\"echo\")
    stdout.print(echo.run(\"echo\", [\"again\"]).expect(\"it works\").stdout)
    _ = echo.run(\"ls\", []) except refused:
        stdout.print(refused.message())
        done
    stdout.print(stdin.lines())
    stdout.print(entropy.seed() != entropy.seed())
";

/// A program links only what the capabilities it's given need: a hello world catches no signals, so
/// it has none of the thread and socket pair catching them takes, and its runtime's state holds a
/// test's fakes only behind a box, so none of what cleaning up after them takes either. Each
/// symbol a program takes from the system costs it at every start. A program given `Signals` has
/// what catching them needs.
#[cfg(target_os = "macos")]
#[test]
fn a_program_links_only_what_its_capabilities_need() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("links_what_it_needs")?;
    let imports = |name: &str, source: &str| -> std::io::Result<String> {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let executable = dir.join(name);
        let built =
            fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let listed = Command::new("nm").arg("-u").arg(&executable).output()?;
        Ok(String::from_utf8_lossy(&listed.stdout).into_owned())
    };
    let hello = imports("hello", "def main(stdout: Stdout):\n    stdout.print(\"hello\")\n")?;
    for unneeded in ["_socketpair", "_pthread_create", "_sigprocmask", "_fdopendir", "_unlinkat"] {
        assert!(!hello.lines().any(|line| line.trim() == unneeded), "a hello world takes {unneeded}");
    }
    let stopping = imports(
        "stopping",
        "def main(signals: Signals, stdout: Stdout):\n    stdout.print(signals.stopping())\n",
    )?;
    assert!(stopping.lines().any(|line| line.trim() == "_socketpair"), "{stopping}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn capabilities_called_natively_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("native-capabilities")?;
    let program = dir.join("program.fen");
    std::fs::write(&program, NATIVE_CAPABILITIES)?;
    let executable = dir.join("program");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let with_lines = |command: &mut Command| -> std::io::Result<Output> {
        command.current_dir(&dir).output_given(b"first\r\nsecond\n", FENNEC_DEADLINE)
    };
    let ran = with_lines(&mut Command::new(&executable))?;
    let pinned_outcome = pinned_outcome_of(&program, "stdin_lines")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(apart_from(&dir, outcome(&ran)), pinned_outcome);
    Ok(())
}

/// `Fs` is declared in `fs.fen`, as `Connection` is in `net.fen`, and the compiler still finds it
/// by name everywhere it did: given to `main`, passed to functions and kept in a struct, with its
/// Rust methods taking a `Path` or a `str`, narrowed by `only`, and with `create` and `open`,
/// written in Fennec, refused outside what a narrowed one reaches.
const FS_BY_NAME: &str = "\
from std.path import Path

struct Saves:
    fs: Fs
    folder: str

    def path(self, name: str) -> str:
        return self.folder + \"/\" + name

def write(fs: Fs, path: str, text: str) fails IoError:
    with fs.create(path)? as file:
        file.write_text(text)?

def read(saves: Saves, name: str) -> str fails IoError:
    mut text = \"\"
    with saves.fs.open(saves.path(name))? as file:
        text = file.read_text()?
    return text

def main(stdout: Stdout, fs: Fs):
    folder = \"fs-by-name\"
    fs.make_dir(folder).expect(\"it works\")
    saves = Saves(fs=fs, folder=folder)
    write(fs, path=saves.path(\"a.txt\"), text=\"fox\").expect(\"it works\")
    stdout.print(read(saves, \"a.txt\").expect(\"it works\"), fs.read_text(Path(text=saves.path(\"a.txt\"))).expect(\"it works\"))
    only = fs.only(folder)
    write(only, path=folder + \"/b.txt\", text=\"den\").expect(\"it works\")
    stdout.print(read(Saves(fs=only, folder=folder), \"b.txt\").expect(\"it works\"))
    write(only, path=\"outside.txt\", text=\"no\") except outside:
        stdout.print(\"outside what this Fs can reach\" in outside.message())
    stdout.print(fs.exists(\"outside.txt\").expect(\"it works\"))
    fs.remove(folder + \"/a.txt\").expect(\"it works\")
    fs.remove(folder + \"/b.txt\").expect(\"it works\")
    fs.remove(folder).expect(\"it works\")
";

#[test]
fn fs_declared_in_std_is_found_by_name_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("fs-by-name")?;
    let program = dir.join("program.fen");
    std::fs::write(&program, FS_BY_NAME)?;
    let executable = dir.join("program");
    let path = |file: &Path| file.display().to_string();
    let fallbacks = fennec(&["dev", "fallbacks", &path(&program)], &dir)?;
    let said = String::from_utf8_lossy(&fallbacks.stdout);
    assert_eq!(said.lines().last(), Some("everything compiles to native code"), "{said}");
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).output_within()?;
    let pinned_outcome = pinned_outcome_of(&program, "fs_by_name")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "fox fox\nden\nTrue\nFalse\n",
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(apart_from(&dir, outcome(&ran)), pinned_outcome);
    Ok(())
}

/// Two tasks write a file each into each of 300 folders at once, so in each folder one of them
/// clears what gone runs left while the other may be making the file it writes beside its own:
/// that one is held by the run, whichever thread it's on, and is never taken for one left.
const TWO_TASKS_IN_ONE_FOLDER: &str = "\
from std.concurrent import Crashed

## Writes one file into each of `folders` folders, as `side`, whole, not waiting for the disk.
def fill(fs: Fs, side: str, folders: int) fails IoError:
    for at in range(folders):
        fs.write_text(f\"shared/f{at}/{side}.txt\", f\"{side}{at}\", durable=False)?
    return

def main(fs: Fs, stdout: Stdout) fails IoError | Crashed:
    folders = 300
    with launch(() => fill(fs, \"first\", folders)?)?:
        with launch(() => fill(fs, \"second\", folders)?)?:
            pass
    mut whole = 0
    mut left = 0
    for at in range(folders):
        for name in fs.list_dir(f\"shared/f{at}\")?:
            if str(name).endswith(\".fennec-partial\"):
                left += 1
        from_first = fs.read_text(f\"shared/f{at}/first.txt\")?
        from_second = fs.read_text(f\"shared/f{at}/second.txt\")?
        if from_first == f\"first{at}\" and from_second == f\"second{at}\":
            whole += 1
    stdout.print(whole, left)
";

#[test]
fn two_tasks_writing_into_one_folder_never_clear_each_others_files() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("two-tasks-one-folder")?;
    let program = dir.join("two.fen");
    std::fs::write(&program, TWO_TASKS_IN_ONE_FOLDER)?;
    let executable = dir.join("two");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    // A process that's ended, whose number nothing has yet: what it left in the first folders is
    // cleared as the tasks write there.
    let mut ended =
        Command::new(std::env::current_exe()?).arg("--list").stdout(std::process::Stdio::null()).spawn()?;
    let gone = ended.id();
    ended.wait()?;
    for threads in ["1", "4", "8"] {
        let shared = dir.join("shared");
        if shared.exists() {
            std::fs::remove_dir_all(&shared)?;
        }
        for at in 0..300 {
            std::fs::create_dir_all(shared.join(format!("f{at}")))?;
        }
        for at in 0..10 {
            std::fs::write(shared.join(format!("f{at}/.first.txt.{gone}.1.fennec-partial")), "half")?;
        }
        let ran =
            Command::new(&executable).current_dir(&dir).env("FENNEC_THREADS", threads).output_within()?;
        let said = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert_eq!(
            (said.0.as_ref(), said.1.as_ref(), ran.status.code()),
            ("300 0\n", "", Some(0)),
            "{threads} threads"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What the next test runs: `std.sqlite` in a test, on the fake `Fs`.
const SQLITE_TESTS: &str = r#"from std import sqlite
from std import sql
from std.sql import SqlError, SqlRows

enum Status:
    Clean
    Changed

struct Entry:
    path: str
    size: int
    status: Status
    note: str? = None

def made(fs: Fs, path: str) fails SqlError:
    with sqlite.open(fs, path)? as db:
        _ = db.execute(t"create table entries (path text primary key, size integer not null, status text not null, note text)")?

def add(fs: Fs, path: str, entries: list[Entry]) fails SqlError:
    with sqlite.open(fs, path)? as db:
        with db.transaction()? as tx:
            for entry in entries:
                status = "Clean" if entry.status == .Clean else "Changed"
                _ = tx.execute(t"insert into entries (path, size, status) values ({entry.path}, {entry.size}, {status})")?

def all_entries(fs: Fs, path: str) -> list[Entry] fails SqlError:
    mut found = list[Entry]()
    with sqlite.open(fs, path)? as db:
        found = db.query[Entry](t"select path, size, status, note from entries order by path")?
    return found

test "rows come back as structs, their values bound"(fs: Fs):
    made(fs, "index.db")?
    sneaky = "a'; drop table entries; --"
    add(fs, "index.db", [Entry(path=sneaky, size=3, status=.Clean), Entry(path="b", size=10, status=.Changed)])?
    found = all_entries(fs, "index.db")?
    assert len(found) == 2
    assert found[0].path == sneaky and found[0].size == 3 and found[0].status == .Clean
    assert found[1].path == "b" and found[1].status == .Changed and found[1].note is None

test "each test has its own databases"(fs: Fs):
    made(fs, "index.db")?
    assert len(all_entries(fs, "index.db")?) == 0

test "a transaction that fails keeps nothing"(fs: Fs):
    made(fs, "index.db")?
    add(fs, "index.db", [Entry(path="a", size=1, status=.Clean)])?
    problem = failure_of(() => add(fs, "index.db", [Entry(path="b", size=2, status=.Clean), Entry(path="a", size=9, status=.Clean)])?)
    assert problem is not None
    match problem:
        case .Constraint(reason=reason):
            assert "UNIQUE" in reason
        case _:
            assert False
    found = all_entries(fs, "index.db")?
    assert len(found) == 1 and found[0].size == 1

test "one column reads as one value"(fs: Fs):
    made(fs, "index.db")?
    add(fs, "index.db", [Entry(path="a", size=4, status=.Clean), Entry(path="b", size=5, status=.Clean)])?
    with sqlite.open(fs, "index.db")? as db:
        assert db.query[int](t"select sum(size) from entries")? == [9]
        least = 5
        assert db.query[str](t"select path from entries where size >= {least}")? == ["b"]
        changed = db.execute(t"update entries set size = size + 1")?
        assert changed == 2

test "a column that doesn't fit fails with its name"(fs: Fs):
    made(fs, "index.db")?
    add(fs, "index.db", [Entry(path="a", size=4, status=.Clean)])?
    with sqlite.open(fs, "index.db")? as db:
        text_size = failure_of(() => db.query[Entry](t"select path, path as size, status from entries")?)
        assert text_size is not None
        match text_size:
            case .Column(name=name, reason=reason):
                assert name == "size" and reason == "it holds text, not an int"
            case _:
                assert False
        assert db.query[Entry](t"select path, status from entries") fails .Column(name="size")
        extra = failure_of(() => db.query[Entry](t"select path, size, status, 1 as extra from entries")?)
        assert extra is not None
        match extra:
            case .Column(name=name, reason=reason):
                assert name == "extra" and reason == "`Entry` has no field called `extra`"
            case _:
                assert False
        two = failure_of(() => db.query[int](t"select size, path from entries")?)
        assert two is not None
        match two:
            case .Column(reason=reason):
                assert "2 columns" in reason
            case _:
                assert False

test "a query is one statement"(fs: Fs):
    with sqlite.open(fs, "index.db")? as db:
        problem = failure_of(() => db.execute(t"create table a (x int); create table b (x int)")?)
        assert problem is not None
        match problem:
            case .Failed(reason=reason):
                assert "one statement" in reason
            case _:
                assert False

test "a narrowed Fs opens only what it reaches"(fs: Fs):
    fs.make_dir("data")?
    problem = failure_of(() => made(fs.only("data"), "elsewhere.db")?)
    assert problem is not None
    match problem:
        case .Failed(reason=reason):
            assert "outside what this Fs can reach" in reason
        case _:
            assert False
    made(fs.only("data"), "data/index.db")?

test "a driver's rows read through std.sql as SQLite's do":
    rows = SqlRows(
        columns=["path", "size", "status", "note"],
        kinds=[3, 1, 3, 0, 3, 1, 3, 3],
        at=[0, 0, 1, 0, 2, 1, 3, 4],
        ints=[3, 10],
        floats=[],
        texts=["a", "Clean", "b", "Changed", "hi"],
        blobs=[],
    )
    found = sql.rows_as[Entry](rows)?
    assert len(found) == 2 and found[0].note is None and found[1].note == "hi"
    assert found[1].status == .Changed and found[1].size == 10
"#;

/// `std.sqlite` in compiled tests, with a database in memory for each path: rows read into
/// structs by their columns' names, values bound rather than pasted into the query, a fresh
/// database for each test, a failed transaction keeping nothing, a column that doesn't fit
/// failing with its name, and a narrowed `Fs` opening only what it reaches.
#[test]
fn sqlite_in_tests_reads_rows_into_structs_and_names_a_column_that_does_not_fit() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("sqlite-tests")?;
    let program = dir.join("store.fen");
    std::fs::write(&program, SQLITE_TESTS)?;
    let ran = fennec(&["test", "--all", "--verbose", &program.to_string_lossy()], &dir)?;
    let (shown, said) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    std::fs::remove_dir_all(&dir)?;
    assert!(ran.status.success(), "{shown}{said}");
    assert!(!said.contains("LLVM can't build") && shown.contains("8 passed, 0 failed"), "{shown}{said}");
    Ok(())
}

/// What the next test runs, against the fake `Fs` and then the real disk.
const SQLITE_FAKE_AND_REAL: &str = r#"from std import sqlite
from std.sql import SqlError

test "a database is a file"(fs: Fs):
    with sqlite.open(fs, "real.db")? as db:
        _ = db.execute(t"create table if not exists notes (text text)")?
        _ = db.execute(t"delete from notes")?
        word = "fox"
        _ = db.execute(t"insert into notes values ({word})")?
    assert fs.exists("real.db")?
    with sqlite.open(fs, "real.db")? as db:
        assert db.query[str](t"select text from notes")? == ["fox"]
    fs.remove("real.db")?

test "its file is there to see"(fs: Fs):
    with sqlite.open(fs, "memory.db")? as db:
        _ = db.execute(t"create table if not exists notes (text text)")?
    assert fs.exists("memory.db")?
    fs.remove("memory.db")?

def opened(fs: Fs, path: str) fails SqlError:
    with sqlite.open(fs, path)? as db:
        _ = db.execute(t"select 1")?

test "a folder that isn't there fails it"(fs: Fs):
    problem = failure_of(() => opened(fs, "no/such/folder/a.db")?)
    assert problem is not None
    match problem:
        case .Failed(reason=reason):
            assert reason != ""
        case _:
            assert False

test "outside a transaction, a query reads what was there before it"(fs: Fs):
    with sqlite.open(fs, "snapshot.db")? as db:
        _ = db.execute(t"create table if not exists notes (text text)")?
        _ = db.execute(t"delete from notes")?
        old = "old"
        _ = db.execute(t"insert into notes values ({old})")?
        with db.transaction()? as tx:
            new = "new"
            _ = tx.execute(t"insert into notes values ({new})")?
            assert db.query[str](t"select text from notes")? == ["old"]
            assert tx.query[str](t"select text from notes order by text")? == ["new", "old"]
        assert db.query[str](t"select text from notes order by text")? == ["new", "old"]
    fs.remove("snapshot.db")?
"#;

/// The same tests pass on a test's fake `Fs` and, with `--real`, on files: a database written,
/// closed and opened again, its file there to see, a folder that isn't there failing it, and a
/// query outside a transaction reading what was there before it while it's still going.
#[test]
fn sqlite_tests_pass_alike_on_a_fake_fs_and_on_files() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("sqlite-fake-and-real")?;
    let program = dir.join("real.fen");
    std::fs::write(&program, SQLITE_FAKE_AND_REAL)?;
    for how in [&["test", "--all", "--verbose"][..], &["test", "--real", "--all", "--verbose"][..]] {
        let mut args = how.to_vec();
        let path = program.to_string_lossy().into_owned();
        args.push(&path);
        let ran = crate::executables::fennec_command()
            .args(&args)
            .env("FENNEC_HOME", &dir)
            .current_dir(&dir)
            .output_before(FENNEC_DEADLINE)?;
        let (shown, said) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert!(ran.status.success() && shown.contains("4 passed, 0 failed"), "{how:?}: {shown}{said}");
    }
    // Nothing's left of the database on the disk.
    for left in ["real.db", "memory.db", "snapshot.db", "snapshot.db-wal"] {
        assert!(!dir.join(left).exists(), "{left} is left");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What the next test runs, on a test's fake `Fs` and on files.
const FS_FAILURES_NAME_THE_PATH: &str = r#"## What a failing call said, or "fine".
def said(run: () -> str fails IoError) -> str:
    _ = run() except why:
        return why.message()
    return "fine"

def made(fs: Fs, path: str) -> str fails IoError:
    fs.make_dir(path)?
    return "made"

def written(fs: Fs, path: str) -> str fails IoError:
    fs.write_text(path, "x")?
    return "written"

def removed(fs: Fs, path: str) -> str fails IoError:
    fs.remove(path)?
    return "removed"

test "an Fs call's failure names its path in quotes"(fs: Fs):
    fs.make_dir("folder/inner")?
    fs.write_text("note.txt", "x")?
    fs.write_bytes("raw.bin", bytes([255]))?
    assert said(() => fs.read_text("missing.txt")?) == "nothing is at \"missing.txt\""
    assert said(() => fs.read_text("folder")?) == "\"folder\": it's a folder, not a file"
    assert said(() => fs.read_text("raw.bin")?) == "\"raw.bin\": the file isn't UTF-8 text"
    assert said(() => written(fs, "folder")?) == "\"folder\": it's a folder, not a file"
    assert said(() => removed(fs, "folder")?) == "\"folder\": the folder isn't empty"
    assert said(() => made(fs, "note.txt")?) == "something is at \"note.txt\" already"
"#;

/// Every failure of an `Fs` call names its path, in quotes, in the same words on a test's fake
/// `Fs` and, with `--real`, on files: an `Other`'s words start with it, so code passing one on
/// needn't add it.
#[test]
fn an_fs_calls_failures_name_its_path_alike_on_a_fake_fs_and_on_files() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("fs-failures-name-the-path")?;
    let program = dir.join("failures.fen");
    std::fs::write(&program, FS_FAILURES_NAME_THE_PATH)?;
    for how in [&["test", "--all", "--verbose"][..], &["test", "--real", "--all", "--verbose"][..]] {
        let mut args = how.to_vec();
        let path = program.to_string_lossy().into_owned();
        args.push(&path);
        let ran = crate::executables::fennec_command()
            .args(&args)
            .env("FENNEC_HOME", &dir)
            .current_dir(&dir)
            .output_before(FENNEC_DEADLINE)?;
        let (shown, said) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert!(ran.status.success() && shown.contains("1 passed, 0 failed"), "{how:?}: {shown}{said}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What the next test builds: 32 `parallel` rounds, each writing in a transaction of its own and
/// reading the whole table, on a file.
const SQLITE_ROUNDS: &str = r#"from std import sqlite
from std.sql import SqlError

def round(db: sqlite.Database, at: int) -> int fails SqlError:
    with db.transaction()? as tx:
        for item in range(20):
            _ = tx.execute(t"insert into items (round, item) values ({at}, {item})")?
        mine = tx.query[int](t"select count(*) from items where round = {at}")?
        if mine != [20]: return -1
    seen = db.query[int](t"select count(*) from items")?
    return seen[0]

## A round's count, or -2 when it fails.
def counted(db: sqlite.Database, at: int) -> int:
    count = round(db, at) except .Constraint() | .Busy() | .Column() | .Failed(): -2
    return count

def rounds(fs: Fs, stdout: Stdout) fails SqlError:
    with sqlite.open(fs, "rounds.db")? as db:
        _ = db.execute(t"create table items (round integer, item integer)")?
        counts = [counted(db, at) for at in parallel(range(32))]
        stdout.print(min(counts) >= 20, max(counts) == 640)
        stdout.print(db.query[int](t"select count(*) from items")?, db.query[int](t"select count(distinct round) from items")?)

def main(stdout: Stdout, fs: Fs):
    rounds(fs, stdout) except err:
        stdout.print("it failed:", err.message())
        return
"#;

/// Rounds of `parallel` share one database: each transaction has a connection of its own and
/// the database's one writer, so none of the 640 rows is lost, and each round sees its own 20
/// before it commits. More rounds wait than there are blocking threads, so waiting for the
/// writer holds none of them, on four threads and on one.
#[test]
fn sqlite_from_parallel_rounds_keeps_every_write() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("sqlite-rounds")?;
    let program = dir.join("rounds.fen");
    std::fs::write(&program, SQLITE_ROUNDS)?;
    let executable = dir.join("rounds");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for threads in ["4", "1"] {
        for made in ["rounds.db", "rounds.db-wal", "rounds.db-shm"] {
            let _ = std::fs::remove_file(dir.join(made));
        }
        let ran =
            Command::new(&executable).current_dir(&dir).env("FENNEC_THREADS", threads).output_within()?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "True True\n[640] [32]\n",
            "on {threads} threads: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// `process.run`'s options in compiled code: what the program reads, the folder it runs in and
/// variables it gets, on their own and together, and a narrowed `Process` still running only
/// what it may when given them.
const PROCESS_OPTIONS: &str = "\
def main(stdout: Stdout, process: Process, fs: Fs):
    fs.make_dir(\"inside\").expect(\"it works\")
    stdout.print(process.run(\"cat\", [], input=\"one\\ntwo\\n\").expect(\"it works\").stdout)
    stdout.print(process.run(\"pwd\", [], cwd=\"inside\").expect(\"it works\").stdout.endswith(\"/inside\\n\"))
    stdout.print(process.run(\"printenv\", [\"FENNEC_FOX\"], env={\"FENNEC_FOX\": \"red\"}).expect(\"it works\").stdout)
    all = process.run(
        \"sh\", [\"-c\", \"cat; pwd; printenv FENNEC_FOX\"], input=\"in\\n\", cwd=\"inside\", env={\"FENNEC_FOX\": \"red\"}
    ).expect(\"it works\")
    stdout.print(all.stdout.startswith(\"in\\n\"), all.stdout.endswith(\"/inside\\nred\\n\"))
    _ = process.run(\"pwd\", [], cwd=\"no-such-folder\") except nowhere:
        stdout.print(nowhere.message())
        all
    only = process.only(\"cat\")
    stdout.print(only.run(\"cat\", [], input=\"narrowed\\n\").expect(\"it works\").stdout)
    _ = only.run(\"pwd\", [], cwd=\"inside\") except refused:
        stdout.print(refused.message())
        all
    fs.remove(\"inside\").expect(\"it works\")
";

#[test]
fn process_options_called_natively_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("process-options")?;
    let program = dir.join("program.fen");
    std::fs::write(&program, PROCESS_OPTIONS)?;
    let executable = dir.join("program");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).output_within()?;
    let pinned_outcome = pinned_outcome_of(&program, "process_options")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "one\ntwo\n\nTrue\nred\n\nTrue True\nthere's no folder `no-such-folder` to run it in\nnarrowed\n\nthis Process can run only `cat`, so it can't run `pwd`\n"
    );
    assert_eq!(apart_from(&dir, outcome(&ran)), pinned_outcome);
    Ok(())
}

/// `process.run` in a task parks while its program runs, holding no thread: each of its cases
/// runs in a `parallel` round as `run` promises, and 70 programs wait at once, past the blocking
/// threads there are, for a file another round writes. Held on a blocking thread each, as they
/// were, the waiters took every one, the write waited behind them, and they waited for it until
/// their 20-second timeouts (#1791).
///
/// It's built for a heap audit and run under it on 1, 4 and 16 threads, each run cut off at two
/// minutes: it ends with what it should have printed, nothing live and nothing said.
#[test]
#[cfg(unix)]
fn process_runs_in_tasks_park_while_their_programs_run() -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let dir = folder("process-runs-parked")?;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let shape = "process_runs_parked_in_tasks";
    let program = dir.join(format!("{shape}.fen"));
    std::fs::copy(fixtures.join(format!("{shape}.fen")), &program)?;
    let executable = dir.join(shape);
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_AUDIT", "1")
        .env("FENNEC_NO_DAEMON", "1")
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{shape}: {}", String::from_utf8_lossy(&built.stderr));
    let wanted = "0: status 0, out a b|*|, 0 bytes on stderr\n\
                  1: status 0, out 1048576, 0 bytes on stderr\n\
                  2: timed out\n\
                  3: too much output, past 1000\n\
                  4: status 0, out , 0 bytes on stderr\n\
                  5: timed out\n\
                  6: status 3, out , 5 bytes on stderr\n\
                  7: status 0, out , 0 bytes on stderr\n\
                  70 waiters: status 0, out here, 0 bytes on stderr\n\
                  wrote\n";
    for threads in ["1", "4", "16"] {
        let ended = Command::new(&executable)
            .env("TMPDIR", &dir)
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_COUNTS", "1")
            .env("FENNEC_THREADS", threads)
            .env_remove("FENNEC_AUDIT_SELFTEST")
            .output_limited(crate::executables::PROGRAM_DEADLINE, std::time::Duration::from_secs(120))?;
        let (printed, said) =
            (String::from_utf8_lossy(&ended.stdout), String::from_utf8_lossy(&ended.stderr));
        assert_eq!(ended.status.code(), Some(0), "on {threads} threads: {printed}{said}");
        assert_eq!(printed, wanted, "on {threads} threads: {said}");
        assert!(said.contains(" live 0"), "on {threads} threads: {said}");
        assert!(!said.contains("heap audit"), "on {threads} threads: {said}");
    }
    std::fs::remove_dir_all(&dir)
}

/// A parked `process.run` whose program ends at once never waits out its timeout: 400 runs of
/// `true` in `parallel` rounds, each giving up after 10 seconds, all end, on 1, 4 and 16 threads.
/// On macOS kqueue says a program has exited a moment before it can be reaped, and a run whose
/// outputs had already closed then waited out its timeout, as nothing said the end again: 600 s
/// unless the run set one, which ran `process_runs_in_tasks_park_while_their_programs_run` past
/// its two minutes in two gates on a loaded Mac (#1954). It shows most under load; quiet, a run
/// rarely meets it.
#[test]
#[cfg(unix)]
fn process_runs_that_end_at_once_in_tasks_never_wait_out_their_timeouts() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("process-runs-ended-at-once")?;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let shape = "process_runs_that_end_at_once_in_tasks";
    let program = dir.join(format!("{shape}.fen"));
    std::fs::copy(fixtures.join(format!("{shape}.fen")), &program)?;
    let executable = dir.join(shape);
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_NO_DAEMON", "1")
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{shape}: {}", String::from_utf8_lossy(&built.stderr));
    for threads in ["1", "4", "16"] {
        let ended = Command::new(&executable)
            .env("FENNEC_THREADS", threads)
            .output_limited(crate::executables::PROGRAM_DEADLINE, std::time::Duration::from_secs(120))?;
        let (printed, said) =
            (String::from_utf8_lossy(&ended.stdout), String::from_utf8_lossy(&ended.stderr));
        assert_eq!(ended.status.code(), Some(0), "on {threads} threads: {printed}{said}");
        assert_eq!(printed, "400 ended, 0 timed out\n", "on {threads} threads: {said}");
    }
    std::fs::remove_dir_all(&dir)
}

/// `fs.walk` in compiled code, on a real tree holding a link back to its own top, which is
/// listed and not gone into, and through an `Fs` narrowed to one folder.
#[cfg(unix)]
const WALKED: &str = "\
def main(stdout: Stdout, fs: Fs):
    for path in fs.walk(\"tree\").expect(\"it works\"):
        stdout.print(path.text, fs.metadata(path).expect(\"it works\").is_dir)
    only = fs.only(\"tree/b\")
    stdout.print([path.text for path in only.walk(\"tree/b\").expect(\"it works\")])
    _ = only.walk(\"tree\") except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other():
        stdout.print(\"refused\")
        []
    _ = fs.walk(\"no such folder\") except missing:
        stdout.print(missing.message() != \"\")
        []
";

#[test]
#[cfg(unix)]
fn walking_a_folder_natively_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("walking")?;
    for file in ["tree/b/c/deep.txt", "tree/a.txt", "tree/b/z.txt"] {
        let at = dir.join(file);
        std::fs::create_dir_all(at.parent().ok_or_else(|| std::io::Error::other("no folder"))?)?;
        std::fs::write(at, "")?;
    }
    std::os::unix::fs::symlink("..", dir.join("tree/b/up"))?;
    let program = dir.join("program.fen");
    std::fs::write(&program, WALKED)?;
    let executable = dir.join("program");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).output_within()?;
    let pinned_outcome = pinned_outcome_of(&program, "walked")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "tree/a.txt False\ntree/b True\ntree/b/c True\ntree/b/c/deep.txt False\ntree/b/up True\ntree/b/z.txt False\n\
         [\"tree/b/c\", \"tree/b/c/deep.txt\", \"tree/b/up\", \"tree/b/z.txt\"]\nrefused\nTrue\n"
    );
    assert_eq!(apart_from(&dir, outcome(&ran)), pinned_outcome);
    Ok(())
}

/// `process.run(t"...")` runs what the template says, its words split at the spaces in the text
/// written in the source. A value is part of one argument however much it holds, so it can't add
/// an argument or start a command. Text written beside a value is that argument too. What comes
/// after `--` is shown by a program of the test's own, since each system's `printf` reads `--`
/// its own way: GNU's newer ones take it as the end of their options anywhere.
#[test]
fn process_run_takes_a_template_and_a_value_stays_one_argument() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (_shower_folder, shower) = shows_its_arguments("process_template_shower")?;
    let printed = printed_by(
        "process_template",
        &r#"from std.process import ProcessError

def main(process: Process, stdout: Stdout) fails ProcessError:
    name = "a b; rm -rf /"
    # The line break in the text is a space between words, so the format is `[%s]`.
    shown = process.run(t"printf [%s]\n one {name} --who={name}")?
    stdout.print(shown.stdout)
    empty = ""
    stdout.print(process.run(t"printf [%s]\n {empty} x{empty}")?.stdout)
    stdout.print(process.run(t"cat", input="fed in")?.stdout)
    narrow = process.only("printf")
    stdout.print(narrow.run(t"printf ok")?.stdout)
    # A value that would start an argument with `-` is refused, and nothing runs.
    upload = "--upload-pack=touch pwned"
    _ = process.run(t"printf {upload}") except refused:
        stdout.print(refused.message())
        shown
    path = "-odd"
    stdout.print(process.run(t"SHOWER -- {path}")?.stdout.strip())
    _ = narrow.run(t"cat") except error:
        stdout.print(error.program())
        return
    stdout.print("ran")
"#
        .replace("SHOWER", &shower),
    )?;
    std::fs::remove_dir_all(Path::new(&shower).parent().unwrap_or(Path::new(&shower)))?;
    assert_eq!(
        printed,
        "[one][a b; rm -rf /][--who=a b; rm -rf /]\n[][x]\nfed in\nok\n\
         `{upload}` starts an argument with `-`, so `printf` would read it as an option: put `--` before it, if `printf` takes that, to mean it isn't one\n\
         [--][-odd]\ncat\n"
    );
    Ok(())
}

/// Builds a program that prints each argument it's given in brackets, the same on every system,
/// and gives back its path as a template's text can name it: with `/` between folders, which
/// Windows takes too, and no spaces.
/// A program that prints its arguments, with the folder it's in, which goes when that's dropped.
fn shows_its_arguments(name: &str) -> std::io::Result<(fennec_temp::Temp, String)> {
    let dir = folder(name)?;
    let program = dir.join("shower.fen");
    std::fs::write(
        &program,
        "def main(args: Args, stdout: Stdout):\n    stdout.print(\"\".join([f\"[{arg}]\" for arg in args]))\n",
    )?;
    let executable = dir.join("shower");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let path = executable.to_string_lossy().replace('\\', "/");
    assert!(!path.contains([' ', '{', '}']), "a template can't name {path}");
    Ok((dir, path))
}

/// Small things that gave a wrong answer rather than saying so: a `Path` going up from `..`, text
/// base64 can't have written, a day a month doesn't have, and a delimiter that could never match.
/// `Path.inside` joins a path from outside so it can't leave the folder.
#[test]
fn small_std_answers_are_right_or_refused() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "small_answers",
        r#"from std import base64, csv, toml
from std.path import Path

def said[T](run: () -> T fails InvalidValue) -> str:
    _ = run() except InvalidValue():
        return "refused"
    return "loaded"

def said_toml(text: str) -> str:
    _ = toml.loads[dict[str, str]](text) except ParseError():
        return "refused"
    return "loaded"

def main(stdout: Stdout):
    stdout.print(said(() => base64.decode("aGk=")?), said(() => base64.decode("aGl=")?), said(() => base64.decode("aA==")?), said(() => base64.decode("aB==")?))
    stdout.print(Path("..").parent(), Path("a/..").parent(), Path("a/b").parent())
    root = Path("static")
    for asked in ["/a/b.txt", "a.txt", "/../secret", "a/../../b", "a\x00b", "a\\b"]:
        found = root.inside(asked) except InvalidValue():
            stdout.print("refused")
            continue
        stdout.print(found)
    stdout.print(said_toml("d = 2024-02-29\n"), said_toml("d = 2023-02-29\n"), said_toml("d = 2024-02-30\n"), said_toml("d = 2024-04-31\n"))
    _ = csv.loads("a;;b\n", delimiter=";;") except ParseError():
        stdout.print("refused")
        []
    stdout.print("a".ljust(4, fill="x"), "a".rjust(4, fill="x"), "a".center(3, fill="x"))
    stdout.print("a".ljust(4, fill="xy"), "a".rjust(4, fill="xy"), "a".center(5, fill="xy"))
"#,
    )?;
    assert_eq!(
        printed,
        "loaded refused loaded refused\nPath(text=\"../..\") Path(text=\"a/../..\") Path(text=\"a\")\nPath(text=\"static/a/b.txt\")\nPath(text=\"static/a.txt\")\nrefused\nrefused\nrefused\nrefused\nloaded refused refused refused\nrefused\naxxx xxxa xax\naxyx xyxa xyaxy\n"
    );
    Ok(())
}

/// SQLite turns a NaN into NULL, so a program's value would quietly become no value. It's refused.
#[test]
fn sqlite_refuses_a_nan() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let place = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-sqlite-nan-{}.db", std::process::id())),
    );
    let path = place.to_string_lossy().into_owned();
    // In a Fennec string, a Windows path's `\` starts an escape, so each is written twice.
    let written = path.replace('\\', "\\\\");
    let source = format!(
        "from std import sqlite\nfrom std.sql import SqlError\n\ndef main(fs: Fs, stdout: Stdout) fails SqlError:\n    with sqlite.open(fs, \"{written}\")? as db:\n        _ = db.execute(t\"create table m (x real)\")?\n        nan = float.parse(\"nan\") except InvalidValue(): 0.0\n        _ = db.execute(t\"insert into m values ({{nan}})\") except refused:\n            stdout.print(refused.message())\n            0\n        one = 1.5\n        stdout.print(db.execute(t\"insert into m values ({{one}})\")?)\n"
    );
    let printed = printed_by("sqlite_nan", &source)?;
    for ending in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{path}{ending}"));
    }
    assert_eq!(printed, "NaN can't be stored: SQLite would turn it into NULL\n1\n");
    Ok(())
}

/// A narrowed `Fs` stays inside its folder when a link inside it points out, to read or to write,
/// and what's really inside still works.
#[cfg(unix)]
#[test]
fn a_link_cannot_carry_a_narrowed_fs_out_of_its_folder() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let place =
        fennec_temp::Temp::at(std::env::temp_dir().join(format!("fennec-fs-only-{}", std::process::id())));
    std::fs::create_dir_all(place.join("inside"))?;
    std::fs::create_dir_all(place.join("outside"))?;
    std::fs::write(place.join("outside/secret.txt"), "secret")?;
    std::fs::write(place.join("inside/plain.txt"), "plain")?;
    std::os::unix::fs::symlink(place.join("outside"), place.join("inside/door"))?;
    let folder = place.to_string_lossy().into_owned();
    let source = format!(
        "def read_out(fs: Fs, path: str) -> str:\n    text = fs.read_text(path) except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other():\n        return \"refused\"\n    return text\n\ndef main(fs: Fs, stdout: Stdout):\n    narrow = fs.only(\"{folder}/inside\")\n    stdout.print(read_out(narrow, path=\"{folder}/inside/door/secret.txt\"))\n    stdout.print(read_out(narrow, path=\"{folder}/inside/plain.txt\"))\n    narrow.write_text(\"{folder}/inside/door/new.txt\", \"x\") except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other():\n        stdout.print(\"refused\")\n        return\n    stdout.print(\"wrote\")\n"
    );
    let printed = printed_by("fs_only_link", &source)?;
    let escaped = place.join("outside/new.txt").exists();
    std::fs::remove_dir_all(&place)?;
    assert_eq!(printed, "refused\nplain\nrefused\n");
    assert!(!escaped, "a file was written outside the folder");
    Ok(())
}

/// A database URL holds a password only as a `Secret`: a plain one with a password is refused, a
/// password both in a `Secret` URL and as `password=` is refused, and a failure shows the URL with
/// its password as `****`. The URL comes from the environment here, as a real one would, so the
/// compile-time refusal of a written one doesn't apply.
#[test]
fn a_database_url_holds_a_password_only_as_a_secret_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"from std import postgres
from std.crypto import Secret
from std.sql import SqlError

## What `settings` made of a URL, or why it couldn't.
def described(url: str | Secret[str]) -> str:
    found = postgres.settings(url) except error:
        return error.message()
    return f"{found.user} {found.host} {found.port} {found.database}"

def twice(url: Secret[str], net: Net, entropy: Entropy) fails SqlError:
    with postgres.connect(net, entropy, url, password=Secret.of("other"))? as _:
        pass

def main(stdout: Stdout, env: Env, net: Net, entropy: Entropy):
    written = env.get("FENNEC_DATABASE_URL") else "postgres://ann:hunter2@db.example/shop"
    stdout.print(described(written))
    stdout.print(described(Secret.of(written)))
    twice(Secret.of(written), net=net, entropy=entropy) except error:
        stdout.print(error.message())
        return
    stdout.print("connected")
"#;
    let printed = printed_by("postgres_secret_url", source)?;
    assert_eq!(
        printed,
        "the database URL `postgres://ann:****@db.example/shop` has a password in it, so it has to be a `Secret`, as `env.secret(\"DATABASE_URL\")?` reads one, and never a plain `str`, which could be printed\n\
         ann db.example 5432 shop\n\
         `password` is set in the database URL and as an argument: set it in one\n"
    );
    assert!(!printed.contains("hunter2"), "{printed}");
    Ok(())
}

/// `Net` reaches native code as kind 7, and its methods run through the runtime by that kind,
/// so a wrong number would send `listen` to another capability.
#[test]
fn net_reaches_native_code_as_its_own_kind() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "\
from std.net import NetError

def listening(net: Net) -> bool fails NetError:
    with net.listen(0)? as server:
        return server.port > 0
    return False

def main(stdout: Stdout, net: Net):
    up = listening(net) except .NotFound() | .Refused() | .TimedOut() | .Closed | .Denied() | .Tls() | .Status() | .Other():
        stdout.print(\"failed\")
        return
    stdout.print(\"listening\", up)
";
    same_as_pinned("net_kind", source)
}

/// `in` and `not in` on a list or set written out of constants, strings or ints, which only that
/// test reads, compare with each constant and make nothing, giving what a made one would.
#[test]
fn looking_in_constants_written_out_gives_what_a_made_collection_does() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "in_constants",
        include_str!("../fixtures/in_constants.fen"),
        "def True False\nde False False\ndeff False False\n True False\n\
         a keyword much longer than eight bytes True False\na keyword much longer than eight bytes! False False\n\
         else True False\nreturn True False\n-> True\n= False\n<= True\n>=> False\n[0, 1, 4, 6, 8, 9, 10, 12, 14]\n",
    )
}

/// `==`, `+` and ordering on lists of each kind of item, and `==` on dicts and sets.
#[test]
fn operators_on_collections_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "operators_on_collections",
        r#"struct Spot:
    x: int
    y: str

def maybe(on: bool) -> Spot?:
    if on:
        return Spot(x=1, y="a")
    return None

def main(stdout: Stdout):
    a = [1, 2]
    stdout.print(a == [1, 2], a != [1, 2], a == [1], a + [3], a, [] + a, [1.5] == [1.5], [True] != [False])
    words = ["a", "a string long enough to be held in a block"]
    stdout.print(words == ["a", "a string long enough to be held in a block"], words + ["c"], words != words)
    spots = [Spot(x=1, y="a")]
    stdout.print(spots == [Spot(x=1, y="a")], spots == [Spot(x=2, y="a")], spots + spots)
    stdout.print([[1], [2, 3]] == [[1], [2, 3]], [[1]] + [[2]], [(1, "a")] == [(1, "a")])
    stdout.print([1] < [1, 0], [2] < [1, 0], [1, 2] <= [1, 2], [1, 2] > [1], [1.5] >= [2.5], ["a"] < ["b"], ["b", "a"] > ["b"])
    stdout.print({1, 2} == {2, 1}, {1, 2} != {1, 3}, {"a": 1} == {"a": 1}, {"a": 1} != {"a": 1}, {1: 2} == {1: 3})
    stdout.print(maybe(True) == maybe(True), maybe(True) == maybe(False), maybe(False) == None)
    mut grown = a + [3]
    grown.append(4)
    stdout.print(grown, a)
"#,
    )
}

/// A `Table` uses its first free slot first, whatever order slots came free in, and where it
/// looks from never changes which that is: the `Id`s it gives are as pinned.
#[test]
fn an_id_maps_new_items_go_in_its_first_free_slot() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "id_map_free_slots",
        r#"from std.collections import Id, Table

struct Named:
    name: str

def main(stdout: Stdout):
    mut names = Table[Named]()
    mut ids: list[Id[Named]] = []
    for at in range(8):
        ids.append(names.add(Named(f"name {at} long enough not to be held inline")))
    stdout.print(ids)
    # Free from high to low, low to high, and in between.
    _ = names.remove(ids[6])
    _ = names.remove(ids[2])
    _ = names.remove(ids[4])
    first = names.add(Named("a"))
    second = names.add(Named("b"))
    _ = names.remove(ids[0])
    third = names.add(Named("c"))
    fourth = names.add(Named("d"))
    fifth = names.add(Named("e"))
    stdout.print(first, second, third, fourth, fifth, len(names))
    stdout.print(names.get(ids[2]) is None, names[first], names[fifth])
    # A stale `Id` frees nothing, so it can't move where to look.
    _ = names.remove(ids[2])
    sixth = names.add(Named("f"))
    stdout.print(sixth, names.values())
    # A copy keeps looking from where it was, apart from the original.
    mut copied = names
    _ = copied.remove(ids[1])
    _ = names.remove(ids[3])
    stdout.print(copied.add(Named("g")), names.add(Named("h")), copied.values(), names.values())
"#,
    )
}

/// `reversed` of text and tuples, and `remove_where` and `clear` on a `Table`. An item added
/// after either goes in the first slot it left free.
#[test]
fn reversing_and_removing_from_tables_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "reversed_removed",
        r#"from std.collections import Table
from std.math import sqrt

struct Unit:
    name: str
    hp: int

def main(stdout: Stdout):
    four = 16
    stdout.print(sqrt(16), sqrt(four), sqrt(2.25))
    stdout.print(reversed("fennec"), reversed("héllo"), reversed(""), reversed([1, 2, 3]))
    stdout.print(reversed((1, 2)), reversed((1, 2, 3, 4)), reversed(("a", "a long string in a block")))
    mut names = Table[str]()
    first = names.add("ash")
    _ = names.add("kit")
    third = names.add("a long name that sits in its own block")
    copied = names
    names.remove_where(name => name.startswith("k"))
    stdout.print(names.values(), len(names), copied.values(), len(copied), names[first], names[third])
    fourth = names.add("vex")
    stdout.print(names.values(), len(names), names[fourth])
    names.remove_where(name => False)
    stdout.print(len(names))
    names.remove_where(name => True)
    stdout.print(names.values(), len(names), names.get(first))
    mut units = Table[Unit]()
    weak = units.add(Unit(name="weak", hp=1))
    strong = units.add(Unit(name="strong", hp=9))
    units.remove_where(unit => unit.hp < 5)
    stdout.print(units.values(), units.get(weak), units[strong].name)
    mut numbers = Table[int]()
    _ = numbers.add(1)
    _ = numbers.add(2)
    numbers.remove_where(n => n % 2 == 0)
    stdout.print(numbers.values(), len(numbers))
    numbers.clear()
    stdout.print(numbers.values(), len(numbers))
    gone = numbers.add(5)
    stdout.print(numbers.values(), len(numbers), numbers[gone])
    mut cleared = names
    _ = cleared.add("again")
    cleared.clear()
    stdout.print(len(cleared), len(names), cleared.values())
    _ = numbers.remove(gone)
    stdout.print(len(numbers))
"#,
    )
}

/// `Table.modify` changes an item where it is through a closure with a `ref` parameter, and a
/// `Table`'s items change their fields as a list's do.
#[test]
fn changing_what_a_table_holds_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "table_changes",
        r#"from std.collections import Id, Table

struct Enemy:
    name: str
    health: int
    tags: list[str]

    def take_damage(ref self, amount: int) -> int:
        self.health = self.health - amount
        self.tags.append("hit")
        return self.health

struct Node:
    value: int
    children: list[Id[Node]]

struct World:
    enemies: Table[Enemy]

def main(stdout: Stdout):
    mut world = World(enemies=Table[Enemy]())
    near = world.enemies.add(Enemy(name="near", health=100, tags=[]))
    far = world.enemies.add(Enemy(name="a long name that sits in its own block", health=50, tags=["x"]))
    kept = world
    stdout.print(world.enemies.modify(far, foe => foe.take_damage(25)))
    stdout.print(world.enemies[far], kept.enemies[far])
    _ = world.enemies.remove(near)
    stdout.print(world.enemies.modify(near, foe => foe.take_damage(1)), len(world.enemies))
    mut numbers = Table[int]()
    one = numbers.add(1)
    _ = numbers.modify(one, n => n * 5)
    stdout.print(numbers[one])
    mut nodes = Table[Node]()
    root = nodes.add(Node(value=1, children=[]))
    leaf = nodes.add(Node(value=2, children=[]))
    nodes[root].children.append(leaf)
    nodes[root].value = 9
    copied = nodes
    nodes[root].children.append(root)
    stdout.print(nodes[root].value, len(nodes[root].children), len(copied[root].children))
"#,
    )
}

/// `Table.modify` on a `Table[bool]` hands the closure the item as a flag and puts it back as the
/// word the `Table` holds, each item as it was: native code refused a bool there.
#[test]
fn modify_on_a_table_of_bools_keeps_each_bool() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "table_of_bools",
        r"from std.collections import Table

def main(stdout: Stdout):
    mut flags = Table[bool]()
    off = flags.add(False)
    on = flags.add(True)
    stdout.print(flags.modify(off, flag => not flag), flags.modify(on, flag => not flag), flags[off], flags[on])
    _ = flags.remove(on)
    stdout.print(flags.modify(on, flag => not flag), len(flags), flags[off])
",
        "True True False True\nFalse 1 False\n",
    )
}

/// A `Table` of a struct the program never makes builds: its items are reached by the struct's
/// type, which nothing else defines then, and `opt` refused the type unsized (#2334). A struct in
/// the item's place too, and a `Table` held as a field.
#[test]
fn a_table_of_a_struct_never_made_builds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "table_never_made",
        "from std.collections import Table

struct Spot:
    x: int
    y: int

struct Unit:
    name: str
    at: Spot

struct World:
    units = Table[Unit]()

def main(stdout: Stdout):
    units = Table[Unit]()
    stdout.print(len(units.ids()), len(units.values()), len(units.items()), len(units))
    world = World()
    stdout.print(len(world.units.ids()), len(world.units))
    return
",
        "0 0 0 0\n0 0\n",
    )
}

/// `for ref` and `for` over a `Table`, walking its slots in place: the slots taken out are
/// stepped over, one used again is walked where it is, and `continue` and `break` put the item
/// back as the end of the body does.
const WALKING_SLOTS: &str = r#"from std.collections import Id, Table

struct Enemy:
    name: str
    hp: int
    x: float

struct World:
    enemies = Table[Enemy]()

@hot
def step(ref world: World, dt: float):
    for ref enemy in world.enemies:
        enemy.x += dt
        if enemy.hp < 0: continue
        enemy.hp -= 1

def first_low(ref world: World) -> str:
    mut found = ""
    for ref enemy in world.enemies:
        if enemy.hp < 3:
            enemy.name = enemy.name + "!"
            found = enemy.name
            break
    return found

def main(stdout: Stdout):
    mut world = World()
    a = world.enemies.add(Enemy(name="ash", hp=5, x=0.0))
    b = world.enemies.add(Enemy(name="bo", hp=-1, x=1.0))
    c = world.enemies.add(Enemy(name="cy", hp=2, x=2.0))
    _ = world.enemies.remove(b)
    d = world.enemies.add(Enemy(name="di", hp=9, x=3.0))
    for _ in range(3):
        step(ref world, 0.5)
    for enemy in world.enemies:
        stdout.print(enemy.name, enemy.hp, enemy.x)
    stdout.print(first_low(ref world), world.enemies[c].name, world.enemies[a].hp, d in world.enemies)
    mut total = 0
    for enemy in world.enemies:
        total += enemy.hp
    stdout.print(total, len(world.enemies))
"#;

#[test]
fn walking_a_tables_slots_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned("walking_slots", WALKING_SLOTS)
}

/// A `@hot` loop changing each item of a `Table` in place makes nothing and copies nothing:
/// only the `Table` itself, before the rounds, is allocated.
#[test]
fn walking_a_tables_slots_in_place_allocates_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let counts = counts_of(
        "walking_slots_in_place",
        r"from std.collections import Table

struct Enemy:
    hp: int
    x: float

@hot
def step(ref enemies: Table[Enemy], dt: float):
    for ref enemy in enemies:
        enemy.x += dt
        enemy.hp -= 1

def main(stdout: Stdout):
    mut enemies = Table[Enemy]()
    for n in range(1000):
        _ = enemies.add(Enemy(hp=n, x=0.0))
    mut total = 0
    for round in range(100):
        step(ref enemies, 0.5)
        for enemy in enemies:
            total += enemy.hp
    stdout.print(total)
",
    )?;
    assert!(counts.starts_with("copies 0 "), "{counts}");
    assert!(count(&counts, "allocations") < Some(40), "{counts}");
    Ok(())
}

/// The same with the `Table` in a field, gone through by a plain loop after each round too: the
/// plain loop reads the field where it is, so it holds no owner that would make the next round's
/// `for ref` find the `Table` shared and copy it.
#[test]
fn walking_a_tables_slots_in_a_field_copies_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let counts = counts_of(
        "walking_slots_in_a_field",
        r"from std.collections import Table

struct Enemy:
    hp: int
    x: float

struct World:
    enemies = Table[Enemy]()

@hot
def step(ref world: World, dt: float):
    for ref enemy in world.enemies:
        enemy.x += dt
        enemy.hp -= 1

def main(stdout: Stdout):
    mut world = World()
    for n in range(1000):
        _ = world.enemies.add(Enemy(hp=n, x=0.0))
    mut total = 0
    for round in range(100):
        step(ref world, 0.5)
        for enemy in world.enemies:
            total += enemy.hp
    stdout.print(total)
",
    )?;
    assert!(counts.starts_with("copies 0 "), "{counts}");
    assert!(count(&counts, "allocations") < Some(40), "{counts}");
    Ok(())
}

/// An item taken out of a `Table` by `for ref` goes back however the loop ends. A failure
/// halfway keeps what was changed, up to the item that failed, and leaves the rest as they
/// were. A crash halfway under `lock ... as ref` puts every item back as it was. A copy of
/// the `Table` made before the loop stays as it was, its items' dicts included.
#[test]
fn a_table_left_halfway_through_a_ref_loop_is_whole() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("ref_loop_left_halfway")?;
    std::fs::write(dir.join("ref_loop_left_halfway.fen"), REF_LOOP_LEFT_HALFWAY)?;
    let rows = "fox0 10 1 0\nfox1 20 1 0\nfox2 30 1 0\nfox3 30 0 0\n";
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "ref_loop_left_halfway", how)?;
        assert_eq!(printed, format!("too hot at 30\n{rows}before 60 4\ncrashed\n{rows}"), "{how:?}");
        assert!(counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const REF_LOOP_LEFT_HALFWAY: &str = r#"from std.collections import Id, Table
from std.concurrent import Crashed

error TooHot:
    at: int

struct Unit:
    name: str
    hp: int
    bag: dict[str, int]

struct World:
    units = Table[Unit]()

def heat(ref units: Table[Unit], limit: int) fails TooHot:
    for ref unit in units:
        unit.hp += 10
        unit.bag["heat"] = (unit.bag.get("heat") else 0) + 1
        if unit.hp > limit: fail TooHot(at=unit.hp)
    return

def burn(world: shared World, limit: int):
    lock world as ref held:
        for ref unit in held.units:
            unit.hp += 100
            unit.bag["burn"] = 1
            # A crash halfway: the lock puts back everything it changed.
            assert unit.hp < limit
    return

def burning(world: shared World) fails Crashed:
    with launch(() => burn(world, limit=125))?:
        pass
    return

def show(stdout: Stdout, units: Table[Unit]):
    for unit in units:
        stdout.print(unit.name, unit.hp, unit.bag.get("heat") else 0, unit.bag.get("burn") else 0)
    return

def main(stdout: Stdout):
    mut units = Table[Unit]()
    for n in range(4):
        _ = units.add(Unit(name=f"fox{n}", hp=n * 10, bag={"gold": n}))
    before = units
    heat(ref units, limit=25) except why:
        case TooHot(at):
            stdout.print("too hot at", at)
    show(stdout, units)
    stdout.print("before", sum(unit.hp for unit in before), sum(len(unit.bag) for unit in before))
    shared world = World(units=units)
    burning(world) except why:
        case Crashed():
            stdout.print("crashed")
    lock world as held:
        show(stdout, held.units)
    return
"#;

/// Copies of a `Table` never hand out an `Id` that finds the other copy's item (#2424): each `add`
/// takes a tag no `Id` has had, which its slot keeps. Two copies each adding, an `Id` from before
/// the copy found in both, both copies taking an item out and adding again into its slot, a copy of
/// a copy, and the `Id`s `ids()` and `items()` give, each the one `add` gave. In dev and release.
#[test]
fn copies_of_a_table_never_hand_out_one_id() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "table_copies_keep_ids_apart",
        include_str!("../fixtures/table_copies_keep_ids_apart.fen"),
        include_str!("../fixtures/table_copies_keep_ids_apart.out"),
    )
}

/// An item taken out of a `Table` to change in place never changes a copy of the `Table`: it's
/// made alone before the item is taken. A copy kept as a local, as a field of a copied struct,
/// by a caller passing it as `ref`, and by another task, of items holding a dict and of plain
/// ones, and through `units[id]`: each keeps what it had.
#[test]
fn a_table_copied_before_its_items_change_keeps_them() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("table_copied_before")?;
    std::fs::write(dir.join("table_copied_before.fen"), TABLE_COPIED_BEFORE)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, _) = printed_and_counts(&dir, "table_copied_before", how)?;
        assert_eq!(
            printed,
            "local 0 0\nlocal 1 1\nlocal 2 2\nchanged 100 7\nchanged 101 7\nchanged 102 7\nplain 0 0\nplain 1 1\nplain 2 2\nfield 0 0\nfield 1 1\nfield 2 2\nparam 0 0\nparam 1 1\nparam 2 2\ntask 0 0\ntask 1 1\ntask 2 2\nafter 100 7\nafter 101 7\nafter 102 7\nby id 0 0\nby id 1 1\nby id 2 2\nby id changed 100 7\nby id changed 101 7\nby id changed 102 7\n",
            "{how:?}"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const TABLE_COPIED_BEFORE: &str = r#"from std.collections import Id, Table
from std.concurrent import Closed, Crashed, Inbox

struct Heavy:
    x: int
    bag: dict[str, int]

struct Plain:
    x: int
    y: int

struct World:
    units: Table[Heavy]

def heavy_table() -> Table[Heavy]:
    mut table = Table[Heavy]()
    for i in range(3):
        _ = table.add(Heavy(x=i, bag={"gold": i}))
    return table

def bump(ref units: Table[Heavy]):
    for ref item in units:
        item.x += 100
        item.bag["gold"] = 7
    return

def bump_world(ref world: World):
    for ref item in world.units:
        item.x += 100
        item.bag["gold"] = 7
    return

def show(stdout: Stdout, name: str, units: Table[Heavy]):
    for item in units:
        stdout.print(name, item.x, item.bag["gold"])
    return

def holder(inbox: Inbox[int], kept: Table[Heavy], stdout: Stdout):
    for _ in inbox:
        show(stdout, "task", kept)
    return

def main(stdout: Stdout) fails Closed | Crashed:
    # A local copied before the loop.
    mut table = heavy_table()
    backup = table
    for ref item in table:
        item.x += 100
        item.bag["gold"] = 7
    show(stdout, "local", backup)
    show(stdout, "changed", table)
    # Plain items, the same.
    mut plain = Table[Plain]()
    for i in range(3):
        _ = plain.add(Plain(x=i, y=i))
    plain_backup = plain
    for ref item in plain:
        item.x += 100
    for item in plain_backup:
        stdout.print("plain", item.x, item.y)
    # A field of a struct that was copied.
    mut world = World(units=heavy_table())
    world_backup = world
    bump_world(ref world)
    show(stdout, "field", world_backup.units)
    # Behind a `ref` parameter, the caller keeping a copy.
    mut units = heavy_table()
    kept = units
    bump(ref units)
    show(stdout, "param", kept)
    # A copy another task holds while the loop runs.
    mut shared_out = heavy_table()
    held = shared_out
    with launch((inbox) => holder(inbox, held, stdout))? as go:
        bump(ref shared_out)
        go.send(1)?
    show(stdout, "after", shared_out)
    # Changed through `units[id]`, a copy kept first.
    mut by_id = Table[Heavy]()
    mut ids = list[Id[Heavy]]()
    for i in range(3):
        ids.append(by_id.add(Heavy(x=i, bag={"gold": i})))
    by_id_backup = by_id
    for id in ids:
        by_id[id].x += 100
        by_id[id].bag["gold"] = 7
    show(stdout, "by id", by_id_backup)
    show(stdout, "by id changed", by_id)
    return
"#;

/// No two items ever have the same `Id`, in any copy of a `Table`, however it was made (#2424): a copy
/// changed, one sent on a channel, one a launched task is given, one read out of a lock, and a lock
/// that fails and puts the `Table` back. An `Id` made before a copy finds its item in both, and one
/// made after only where it was made. It prints what the reference evaluator prints, in both
/// builds, with nothing left.
#[test]
fn no_two_items_have_the_same_id_in_any_copy_of_a_table() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = include_str!("../fixtures/tables_copied.fen");
    let wanted = include_str!("../fixtures/tables_copied.out");
    prints_in_both_builds("tables_copied", source, wanted)?;
    assert!(counts_of("tables_copied_counts", source)?.ends_with(" live 0"));
    Ok(())
}

/// An item read out of a `Table` by `Id`, changed and put back by the same `Id`, goes back where it
/// was read, with no second lookup, and a build that checks proofs looks it up again and checks
/// it's the same place. A call, a closure or a task given the `Table` in between, or the key read
/// again after it moved, has the put-back look it up again, and each means what a copy put back
/// means. It prints what the reference evaluator prints in every build, with nothing left. An
/// `Id` that finds nothing still stops the program where the item is read, as it did, saying why.
#[test]
fn an_item_taken_by_id_goes_back_where_it_was_read_unless_something_reaches_the_table() -> std::io::Result<()>
{
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = include_str!("../fixtures/table_put_back_by_id.fen");
    let wanted = include_str!("../fixtures/table_put_back_by_id.out");
    prints_in_both_builds("table_put_back_by_id", source, wanted)?;
    assert!(counts_of("table_put_back_by_id_counts", source)?.ends_with(" live 0"));
    let dir = folder("table_put_back_by_id_proofs")?;
    let (program, executable) = (dir.join("put_back.fen"), dir.join("put_back"));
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
    assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "{}", String::from_utf8_lossy(&ran.stderr));
    std::fs::remove_dir_all(&dir)?;
    // A removed item's `Id`, and another `Table`'s, each stop the program at the read, on line 7,
    // saying the same: a `Table` can't tell them apart.
    for (name, made, why) in [
        (
            "removed",
            "_ = units.remove(id)",
            "this Id finds nothing in this Table: its item was taken out, or it's from another Table",
        ),
        (
            "another",
            "mut other = Table[Unit]()\n    id = other.add(Unit(health=1))",
            "this Id finds nothing in this Table: its item was taken out, or it's from another Table",
        ),
    ] {
        let program = format!(
            "from std.collections import Id, Table\n\nstruct Unit:\n    health: int\n\ndef hurt(ref units: Table[Unit], id: Id[Unit]):\n    mut unit = units[id]\n    unit.health -= 1\n    units[id] = unit\n    return\n\ndef main(stdout: Stdout):\n    mut units = Table[Unit]()\n    mut id = units.add(Unit(health=5))\n    {made}\n    hurt(ref units, id)\n    stdout.print(\"not reached\")\n"
        );
        for how in [&[][..], &["--release"][..]] {
            let dir = folder(&format!("table_put_back_{name}"))?;
            let (at, executable) = (dir.join("stale.fen"), dir.join("stale"));
            std::fs::write(&at, &program)?;
            let built = fennec(
                &["build"]
                    .into_iter()
                    .chain(how.iter().copied())
                    .chain([at.to_str().unwrap_or_default(), "-o", executable.to_str().unwrap_or_default()])
                    .collect::<Vec<_>>(),
                &dir,
            )?;
            assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
            let (printed, said, code) = outcome(&Command::new(&executable).output_within()?);
            std::fs::remove_dir_all(&dir)?;
            assert_eq!((printed.as_str(), code), ("", Some(1)), "{name} {how:?}: {said}");
            assert!(said.contains(why) && said.contains("stale.fen:7:"), "{name} {how:?}: {said}");
        }
    }
    Ok(())
}

/// A dict's value and a `Table`'s item are places, as a list's item is: `held[key].x += 1`,
/// `held[key].bag[k] = v`, `held[key].append(v)`, `held[key].tags.append(v)`, `heal(ref
/// held[key])`, and the same through `units[id]`, each change the value where it is, with the
/// dict or `Table` and the value's block made alone first. Each used to copy the whole value,
/// and growing a list held in a dict copied all of it each time, which was quadratic. Now only
/// the copies kept first are copied, and they keep what they had.
#[test]
fn a_dict_value_and_a_table_item_are_places() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("value_places")?;
    for (name, source, wanted) in [
        ("dict_value_places", DICT_VALUE_PLACES, "301 301 299 301 44850\n1 1 0 1\n"),
        ("dict_value_fields", DICT_VALUE_FIELDS, "200 19900 202 0 2\n"),
        ("table_item_places", TABLE_ITEM_PLACES, "21802 12\n"),
    ] {
        std::fs::write(dir.join(format!("{name}.fen")), source)?;
        for how in [&[][..], &["--release"][..]] {
            let (printed, counts) = printed_and_counts(&dir, name, how)?;
            assert_eq!(printed, wanted, "{name} {how:?}");
            assert!(
                count(&counts, "copies") < Some(20) && counts.ends_with(" live 0"),
                "{name} {how:?}: {counts}"
            );
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const DICT_VALUE_PLACES: &str = r#"struct Plain:
    x: int
    y: int

struct Heavy:
    x: int
    bag: dict[str, int]

def plain(ref held: dict[str, Plain], key: str):
    held[key].x += 1
    return

def heavy(ref held: dict[str, Heavy], key: str, n: int):
    held[key].x += 1
    held[key].bag["gold"] = n
    return

def grow(ref held: dict[str, list[int]], key: str, n: int):
    held[key].append(n)
    return

def main(stdout: Stdout):
    mut p = {"a": Plain(x=1, y=2)}
    mut h = {"a": Heavy(x=1, bag={"gold": 0})}
    mut g = {"a": [0]}
    kept_p = p
    kept_h = h
    kept_g = g
    for n in range(300):
        plain(ref p, "a")
        heavy(ref h, "a", n=n)
        grow(ref g, "a", n=n)
    stdout.print(p["a"].x, h["a"].x, h["a"].bag["gold"], len(g["a"]), sum(g["a"]))
    stdout.print(kept_p["a"].x, kept_h["a"].x, kept_h["a"].bag["gold"], len(kept_g["a"]))
    return
"#;

const DICT_VALUE_FIELDS: &str = r#"struct Unit:
    hp: int
    tags: list[int]

def heal(ref unit: Unit, by: int):
    unit.hp += by
    return

def main(stdout: Stdout):
    mut held = {"a": Unit(hp=1, tags=[]), "b": Unit(hp=2, tags=[])}
    kept = held
    for round in range(200):
        held["a"].tags.append(round)
        heal(ref held["b"], by=1)
    stdout.print(
        len(held["a"].tags),
        sum(held["a"].tags),
        held["b"].hp,
        len(kept["a"].tags),
        kept["b"].hp,
    )
    return
"#;

const TABLE_ITEM_PLACES: &str = r#"from std.collections import Id, Table

struct Unit:
    hp: int
    bag: dict[str, int]
    tags: list[int]

def heal(ref unit: Unit, by: int):
    unit.hp += by
    unit.tags.append(by)
    return

def main(stdout: Stdout):
    mut units = Table[Unit]()
    mut ids = list[Id[Unit]]()
    for n in range(4):
        ids.append(units.add(Unit(hp=n, bag={"gold": n}, tags=[])))
    kept = units
    for round in range(100):
        for id in ids:
            units[id].bag["gold"] = round
            units[id].tags.append(round)
            heal(ref units[id], by=1)
    mut total = 0
    for unit in units:
        total += unit.hp + unit.bag["gold"] + len(unit.tags) + sum(unit.tags)
    mut kept_total = 0
    for unit in kept:
        kept_total += unit.hp + unit.bag["gold"] + len(unit.tags)
    stdout.print(total, kept_total)
    return
"#;

/// `a + b` of texts too long to join in a header, or held in blocks, is made as one block at
/// the size of both, each copied in once, with neither boxed into a block of its own first: a
/// short text held in its header was copied into a block, joined and let go of. It gives what it
/// gave, for texts of every length and of characters past ASCII.
#[test]
fn texts_joined_past_a_header_are_made_once() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("texts_joined")?;
    std::fs::write(dir.join("texts_joined.fen"), TEXTS_JOINED)?;
    std::fs::write(dir.join("texts_added_in_turn.fen"), TEXTS_ADDED_IN_TURN)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "texts_joined", how)?;
        assert_eq!(printed, TEXTS_JOINED_PRINT, "{how:?}");
        // `text += a + b + c` adds each piece in turn, to a name or a field, unless a piece reads
        // what the text is reached from.
        let (printed, _) = printed_and_counts(&dir, "texts_added_in_turn", how)?;
        assert_eq!(printed, "\"a\": <\">\"bb\": <\"> xyzx pqrs [\"\", \"mn\"]\n", "{how:?}");
        assert!(count(&counts, "allocations") < Some(90) && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const TEXTS_ADDED_IN_TURN: &str = r#"struct Writer:
    text = ""
    parts = ["", ""]

    def field(ref self, name: str):
        self.text += "\"" + name + "\": "
        self.text += "<" + self.text[0:1] + ">"
        return

def main(stdout: Stdout):
    mut w = Writer()
    w.field("a")
    w.field("bb")
    mut t = "x"
    t += "y" + "z" + t
    mut u = "p"
    u += "q" + ("r" + "s")
    w.parts[1] += "m" + "n"
    stdout.print(w.text, t, u, w.parts)
    return
"#;

const TEXTS_JOINED_PRINT: &str = r"abab aba string long enough to be held in a block of its own a string long enough to be held in a block of its ownab a string long enough to be held in a block of its owna string long enough to be held in a block of its own
55 56 é日本é日本 18
é日本 own 56 12
165 29aé日
";

const TEXTS_JOINED: &str = r#"def main(stdout: Stdout):
    short = "ab"
    long_one = "a string long enough to be held in a block of its own"
    wide = "é日本"
    stdout.print(short + short, short + long_one, long_one + short, long_one + long_one)
    stdout.print(
        len(short + long_one),
        len(wide + long_one),
        wide + wide,
        len(wide + wide + wide + wide + wide + wide),
    )
    joined = wide + long_one
    stdout.print(joined[0:3], joined[-3:], len(joined), joined.find("long") else -1)
    mut parts = list[str]()
    for n in range(30):
        parts.append(f"{n}" + long_one[0:n % 7] + wide[0:n % 3])
    stdout.print(len("".join(parts)), parts[29])
    return
"#;

/// A loop over a `Table` that only reads its items' fields borrows each from its slot, rather than
/// giving it an owner and letting go again each time round, when nothing in the loop changes the
/// `Table`. One that keeps the item, as `held.append(unit)` does, gives it an owner: the item kept
/// stays as it was when the `Table`'s is changed after. Through a parameter, a local and a field.
#[test]
fn a_tables_items_only_read_in_a_loop_are_borrowed() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("table_items_borrowed")?;
    std::fs::write(dir.join("table_items_borrowed.fen"), TABLE_ITEMS_BORROWED)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "table_items_borrowed", how)?;
        assert_eq!(printed, "259000 2450 u1 changed 50 0\n", "{how:?}");
        assert!(counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const TABLE_ITEMS_BORROWED: &str = r#"from std.collections import Id, Table

struct Unit:
    hp: int
    bag: dict[str, int]
    name: str

struct World:
    units: Table[Unit]

def total(units: Table[Unit]) -> int:
    mut sum_hp = 0
    for unit in units:
        sum_hp += unit.hp + len(unit.name) + (unit.bag.get("g") else 0)
    return sum_hp

def main(stdout: Stdout):
    mut units = Table[Unit]()
    mut ids = list[Id[Unit]]()
    for n in range(50):
        ids.append(units.add(Unit(hp=n, bag={"g": n}, name=f"u{n}")))
    mut t = 0
    for _ in range(100):
        t += total(units)
    kept = list[Unit]()
    mut seen = 0
    for unit in units:
        seen += unit.hp
    mut world = World(units=units)
    for unit in world.units:
        seen += unit.hp
    mut held = list[Unit]()
    for unit in units:
        held.append(unit)
    units[ids[1]].name = "changed"
    stdout.print(t, seen, held[1].name, units[ids[1]].name, len(held), len(kept))
    return
"#;

#[test]
fn id_maps_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "idmap",
        r#"from std.collections import Id, Table

struct Unit:
    name: str
    health: int

def main(stdout: Stdout):
    mut units = Table[Unit]()
    a = units.add(Unit(name="fox", health=10))
    b = units.add(Unit(name="kit", health=5))
    units[a].health -= 3
    stdout.print(units[a].health, len(units), units.get(b) is None)
    gone = units.remove(b)
    stdout.print(units.get(b) is None, len(units), a == a, a == b)
    stdout.print(a in units, b in units, a not in units, b not in units)
    c = units.add(Unit(name="den", health=7))
    stdout.print(b in units, c in units)
    ids: list[Id[Unit]] = units.ids()
    for id, unit in units.items():
        stdout.print(unit.name, unit.health)
    stdout.print(len(ids), len(units.values()), c == b)
    if gone is not None:
        stdout.print(gone.name)
"#,
    )?;
    same_as_pinned(
        "stale",
        "from std.collections import Table\n\ndef main(stdout: Stdout):\n    mut names = Table[str]()\n    fox = names.add(\"fox\")\n    _ = names.remove(fox)\n    stdout.print(names[fox])\n",
    )
}

/// An `Id` finds nothing in a `Table` other than the one that gave it out, though a copy of that
/// one, holding the same items, is the same `Table`.
#[test]
fn ids_from_another_table_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "other_table",
        r#"from std.collections import Id, Table

def main(stdout: Stdout):
    mut ours = Table[str]()
    mut theirs = Table[str]()
    fox = ours.add("fox")
    kit = theirs.add("kit")
    stdout.print(fox == kit, ours.get(kit) is None, kit in ours, fox in theirs)
    stdout.print(theirs.remove(fox) is None, len(theirs), ours[fox])
    mut copied = ours
    copied[fox] = "den"
    stdout.print(copied[fox], ours[fox], fox in copied)
    held: list[Id[str]] = ours.ids()
    for id, name in theirs.items():
        stdout.print(name, id in theirs, id in ours, held[0] in ours)
"#,
    )?;
    same_as_pinned(
        "other_table_stop",
        "from std.collections import Table\n\ndef main(stdout: Stdout):\n    mut ours = Table[str]()\n    mut theirs = Table[str]()\n    _ = ours.add(\"fox\")\n    kit = theirs.add(\"kit\")\n    stdout.print(ours[kit])\n",
    )?;
    same_as_pinned(
        "other_table_store",
        "from std.collections import Table\n\ndef main(stdout: Stdout):\n    mut ours = Table[str]()\n    mut theirs = Table[str]()\n    _ = ours.add(\"fox\")\n    kit = theirs.add(\"kit\")\n    ours[kit] = \"den\"\n    stdout.print(len(ours))\n",
    )?;
    // Saved, an `Id` has to be from the `Table` saved with it.
    same_as_pinned(
        "other_table_saved",
        r#"from std import json
from std.collections import Id, Table

struct World:
    units = Table[str]()
    selected = list[Id[str]]()

def main(stdout: Stdout):
    mut world = World()
    mut elsewhere = Table[str]()
    _ = world.units.add("ash")
    world.selected = [elsewhere.add("vex")]
    stdout.print(json.dumps(world))
"#,
    )
}

/// All of `std.crypto`, of text and of bytes.
#[test]
fn crypto_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "crypto_all",
        r#"from std import crypto

def main(stdout: Stdout):
    stdout.print(crypto.sha256(""), crypto.blake3(""))
    stdout.print(crypto.hmac_sha256("key", "message"))
    key = crypto.derive_key("a context", "a secret")
    stdout.print(key, crypto.keyed_blake3(key, "message"))
    stdout.print(crypto.equal(key, key), crypto.equal("short", "longer"))
"#,
    )
}

/// A BLAKE3 key that isn't one says so, as pinned.
#[test]
fn a_bad_crypto_key_fails_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "crypto_bad_key",
        r#"from std import crypto

def main(stdout: Stdout):
    stdout.print(1)
    stdout.print(crypto.keyed_blake3("not hex", "message"))
"#,
    )
}

/// What std's runtime calls give back: hashes, TOML and JSON with its names respelled.
#[test]
fn std_calls_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "std_calls",
        r#"import std.crypto as crypto
import std.json as json
import std.toml as toml

struct Tool:
    main_weapon: str
    uses: int

error Wrapped:
    why: str

error Inner:
    what: str

def inner(n: int) -> int fails Inner:
    if n > 1: fail Inner(what="too many")
    return n

def outer(n: int) -> int fails Wrapped:
    return inner(n)? from Wrapped(why="inner failed")

## What `run` read, or what its failure says.
def shown(run: () -> Tool fails ParseError) -> str:
    read = run() except error:
        return error.message
    return f"{read}"

def main(stdout: Stdout):
    stdout.print(crypto.sha256("abc"), crypto.blake3("abc"))
    stdout.print(crypto.keyed_blake3("0000000000000000000000000000000000000000000000000000000000000000", "abc") else "no")
    stdout.print(crypto.equal("a", "a"), crypto.equal("a", "b"))
    tool = Tool(main_weapon="bow", uses=3)
    stdout.print(json.dumps(tool, names=.CamelCase), json.dumps(tool, names=.KebabCase))
    stdout.print(toml.dumps(tool) else "no")
    stdout.print(shown(() => toml.loads[Tool]("main_weapon = \"axe\"\nuses = 2\n")?))
    stdout.print(shown(() => toml.loads[Tool]("not toml")?))
    outer_value = outer(1) except Wrapped(): -1
    outer_value2 = outer(2) except Wrapped(): -1
    stdout.print(outer_value, outer_value2)
"#,
    )
}

/// ASCII is stripped here, sharing a string with nothing to take off; other text goes to the
/// runtime.
#[test]
fn strips_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "strips",
        r#"def main(stdout: Stdout):
    for s in ["", "   ", "x", " x", "x ", "\t a b \n", "\x0b\x0cq\r", "héllo  ", "  ünï  ", "abc", "  long text with spaces inside   "]:
        stdout.print(f"[{s.strip()}] [{s.lstrip()}] [{s.rstrip()}] {len(s.strip())}")
    mut total = 0
    for i in range(1000):
        line = f"  {i} " if i % 2 == 0 else f"{i}"
        total += len(line.strip())
    stdout.print(total)
"#,
    )
}

/// `strip`, `lstrip` and `rstrip` given characters take any of them off, as Python's do: none
/// given takes nothing off, and a string with nothing to take off, inline or in a block, and
/// characters given in a block or past ASCII, all say what Python says.
#[test]
fn strips_of_given_characters_say_what_python_says() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "strip_characters",
        r#"def main(stdout: Stdout):
    letters = "abcdefghijklmnopqrstuvwxyz "
    texts = ["..hi!", "xxhixx", "hi", "", "...", "  pad  ", "ñandú¡¡", "abcba", "a long line of text that sits in a block!!!"]
    for text in texts:
        ends = text.strip(".!")
        front = text.lstrip("x.")
        back = text.rstrip("!¡")
        kept = text.strip("")
        either = text.strip("ab")
        words = text.strip(letters)
        stdout.print(f"[{ends}] [{front}] [{back}] [{kept}] [{either}] [{words}]")
    long = "-=" * 40 + "middle" + "=-" * 40
    stdout.print(long.strip("=-"), long.lstrip("-=")[:8], len(long.rstrip("=-")))
"#,
        "[hi] [hi!] [..hi] [..hi!] [..hi!] [..hi!]\n\
         [xxhixx] [hixx] [xxhixx] [xxhixx] [xxhixx] []\n\
         [hi] [hi] [hi] [hi] [hi] []\n\
         [] [] [] [] [] []\n\
         [] [] [...] [...] [...] [...]\n\
         [  pad  ] [  pad  ] [  pad  ] [  pad  ] [  pad  ] []\n\
         [ñandú¡¡] [ñandú¡¡] [ñandú] [ñandú¡¡] [ñandú¡¡] [ñandú¡¡]\n\
         [abcba] [abcba] [abcba] [abcba] [c] []\n\
         [a long line of text that sits in a block] [a long line of text that sits in a block!!!] [a long line of text that sits in a block] [a long line of text that sits in a block!!!] [ long line of text that sits in a block!!!] [!!!]\n\
         middle middle=- 86\n",
    )
}

/// `split` hands the runtime its text and separator as their headers: each inline or in a
/// block, with none, and with an empty one, which fails as the method says.
#[test]
fn a_split_reads_its_text_and_separator_however_they_are_held() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "split_headers",
        r#"def main(stdout: Stdout):
    long_separator = " and then, after all of that, "
    long_text = "first and then, after all of that, second and then, after all of that, third"
    stdout.print("a b".split(" "), long_text.split(long_separator), "a b".split(long_separator))
    stdout.print(long_text.split(), "  spaced   out  ".split(), "".split(), "x".split("x"))
    empty = len(long_text) - len(long_text)
    stdout.print(long_text[:empty].split(","), "short".split(long_text[:empty] + ","))
    stdout.print("a,b".split("a,b,c"[:empty + 1]))
    return
"#,
        "[\"a\", \"b\"] [\"first\", \"second\", \"third\"] [\"a b\"]\n\
         [\"first\", \"and\", \"then,\", \"after\", \"all\", \"of\", \"that,\", \"second\", \"and\", \"then,\", \"after\", \"all\", \"of\", \"that,\", \"third\"] [\"spaced\", \"out\"] [] [\"\", \"\"]\n\
         [\"\"] [\"short\"]\n\
         [\"\", \",b\"]\n",
    )?;
    // An empty separator, made where it runs, fails as the method says.
    let dir = folder("split_empty_separator")?;
    let (program, executable) = (dir.join("empty.fen"), dir.join("empty"));
    std::fs::write(
        &program,
        "def main(stdout: Stdout):\n    text = \"a,b\"\n    stdout.print(text.split(text[:len(text) - 3]))\n",
    )?;
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(!ran.status.success());
    assert_eq!(
        String::from_utf8_lossy(&ran.stderr).lines().next(),
        Some("error: can't split by an empty string")
    );
    Ok(())
}

/// What a list of parts prints as in `a_split_gives_what_rust_gives_at_every_edge`: each part's
/// length in characters and its text, between bars.
fn parts_shown<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    parts.map(|part| format!("{}:{part}", part.chars().count())).collect::<Vec<_>>().join("|")
}

/// `split` gives what Rust's `str::split` and `split_whitespace` give, on rows chosen for where it
/// could go wrong: empty parts, separators at both ends, separators of one to nine bytes, ones
/// that overlap themselves, ones that end at, start at and lie across a word of the text, parts
/// of exactly 23 bytes, which are held inline, and of 24, which take a block, of ASCII and of
/// two-byte characters, and whitespace of ASCII and beyond it. The texts and separators come out
/// of lists, so each split is the runtime's. Every list and part is freed after, with no block
/// left.
#[test]
fn a_split_gives_what_rust_gives_at_every_edge() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (a23, b24) = ("a".repeat(23), "b".repeat(24));
    let (e23, e24) = (format!("{}a", "é".repeat(11)), "é".repeat(12));
    let separated: Vec<(String, &str)> = vec![
        ("a,,b".to_owned(), ","),
        (",,".to_owned(), ","),
        (String::new(), ","),
        (",a,b,".to_owned(), ","),
        (" x ".to_owned(), " "),
        ("x".to_owned(), "x"),
        ("aéb€éc".to_owned(), "é"),
        ("é".to_owned(), "é"),
        ("日本語本".to_owned(), "本"),
        ("→a→→b→".to_owned(), "→"),
        ("a, b,, c".to_owned(), ", "),
        (format!("{a23},{b24},{e23},{e24},"), ","),
        (format!("{a23}é{b24}é{e23}"), "é"),
        (format!(",{e24},,{a23}"), ","),
        (format!("{a23}{b24}"), "ab"),
        (b24.clone(), b24.as_str()),
        ("ab".to_owned(), "abc"),
        ("a\tb\nc".to_owned(), "\n"),
        ("x,y,z,w,v,u,t,s,r,q,p,o,n,m,l,k".to_owned(), ","),
        // Separators of two to eight bytes are found a word at a time, and of nine as a `str`.
        ("GET /a HTTP/1.1\r\nHost: fox\r\nAccept: */*\r\n\r\nbody".to_owned(), "\r\n"),
        ("\r\n\r\n".to_owned(), "\r\n"),
        ("aaa".to_owned(), "aa"),
        ("aaaa".to_owned(), "aa"),
        ("abababab".to_owned(), "abab"),
        // A separator ending at, starting at and lying across the end of the text's first word.
        ("123456--rest".to_owned(), "--"),
        ("12345678--rest".to_owned(), "--"),
        ("1234567--rest".to_owned(), "--"),
        ("one12345678two12345678three".to_owned(), "12345678"),
        ("one123456789two123456789three".to_owned(), "123456789"),
        ("one1234567".to_owned(), "12345678"),
        (format!("{a23}::{b24}::{e23}::{e24}::"), "::"),
        (format!("{e24}→é{a23}→é"), "→é"),
        ("a\r\nb\rc\nd\r".to_owned(), "\r\n"),
    ];
    let spaced: Vec<String> = vec![
        "  a\tb\nc  ".to_owned(),
        "a\u{3000}b  c\u{a0}d".to_owned(),
        format!(" {a23} {b24}\t{e23}\n{e24} "),
        String::new(),
        " \t\n ".to_owned(),
    ];
    let texts: Vec<String> = separated.iter().map(|(text, _)| fennec_literal(text)).collect();
    let separators: Vec<String> = separated.iter().map(|(_, separator)| fennec_literal(separator)).collect();
    let spaced_texts: Vec<String> = spaced.iter().map(|text| fennec_literal(text)).collect();
    let source = format!(
        r#"def shown(parts: list[str]) -> str:
    mut said = list[str]()
    for part in parts:
        said.append(f"{{len(part)}}:{{part}}")
    return "|".join(said)

def main(stdout: Stdout):
    texts = [{}]
    separators = [{}]
    for at in range(len(texts)):
        stdout.print(shown(texts[at].split(separators[at])))
    for text in [{}]:
        stdout.print(shown(text.split()))
    return
"#,
        texts.join(", "),
        separators.join(", "),
        spaced_texts.join(", ")
    );
    let mut expected = String::new();
    for (text, separator) in &separated {
        expected.push_str(&parts_shown(text.split(*separator)));
        expected.push('\n');
    }
    for text in &spaced {
        expected.push_str(&parts_shown(text.split_whitespace()));
        expected.push('\n');
    }
    let dir = folder("split_edges")?;
    let program = dir.join("split_edges.fen");
    std::fs::write(&program, &source)?;
    prints_with_nothing_left(&dir, &program, &expected, &["1"])
}

/// `removesuffix` and `removeprefix` give what Rust's `strip_suffix` and `strip_prefix` do, or the
/// text as it is: with an empty text or affix, an affix as long as the text or longer, one found
/// only elsewhere, one twice over, characters of two and three bytes, and results either side of
/// what a header holds, from texts of 23 to 27 bytes. Each result is compared with the same text
/// made another way, is a dict's key found by it, and says its length in characters. The texts
/// come out of lists, so each is cut where it runs, and no block is left after.
#[test]
fn an_affix_removed_gives_what_rust_gives_at_every_edge() -> std::io::Result<()> {
    use std::fmt::Write as _;
    if !ready() {
        return Ok(());
    }
    let (a23, e12) = ("a".repeat(23), "é".repeat(12));
    let rows: Vec<(String, &str)> = vec![
        (String::new(), ""),
        (String::new(), "ms"),
        ("ms".to_owned(), ""),
        ("ms".to_owned(), "ms"),
        ("s".to_owned(), "ms"),
        ("42ms".to_owned(), "ms"),
        ("42msms".to_owned(), "ms"),
        ("ms42".to_owned(), "ms"),
        ("café".to_owned(), "é"),
        ("caf".to_owned(), "é"),
        ("日本語".to_owned(), "本語"),
        ("日本語".to_owned(), "日本"),
        (format!("{a23}ms"), "ms"),
        (format!("{a23}bms"), "ms"),
        (format!("{a23}bbms"), "bms"),
        (format!("{e12}é"), "é"),
        (format!("ms{a23}b"), "ms"),
    ];
    let texts: Vec<String> = rows.iter().map(|(text, _)| fennec_literal(text)).collect();
    let affixes: Vec<String> = rows.iter().map(|(_, affix)| fennec_literal(affix)).collect();
    let source = format!(
        r#"def main(stdout: Stdout):
    texts = [{}]
    affixes = [{}]
    mut seen = dict[str, int]()
    for at in range(len(texts)):
        without_suffix = texts[at].removesuffix(affixes[at])
        without_prefix = texts[at].removeprefix(affixes[at])
        seen[without_suffix] = at
        stdout.print(f"{{len(without_suffix)}}:{{without_suffix}}|{{len(without_prefix)}}:{{without_prefix}}")
    for text in [{}]:
        stdout.print(seen.get(text) else -1)
    return
"#,
        texts.join(", "),
        affixes.join(", "),
        rows.iter()
            .map(|(text, affix)| fennec_literal(text.strip_suffix(affix).unwrap_or(text)))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut expected = String::new();
    let mut last = std::collections::HashMap::new();
    for (at, (text, affix)) in rows.iter().enumerate() {
        let (suffixless, prefixless) =
            (text.strip_suffix(affix).unwrap_or(text), text.strip_prefix(affix).unwrap_or(text));
        expected.push_str(&parts_shown([suffixless].into_iter()));
        expected.push('|');
        expected.push_str(&parts_shown([prefixless].into_iter()));
        expected.push('\n');
        last.insert(suffixless.to_owned(), at);
    }
    for (text, affix) in &rows {
        let found = last.get(text.strip_suffix(affix).unwrap_or(text)).copied().unwrap_or(usize::MAX);
        let _ = writeln!(expected, "{found}");
    }
    let dir = folder("affixes_removed")?;
    let program = dir.join("affixes_removed.fen");
    std::fs::write(&program, &source)?;
    prints_with_nothing_left(&dir, &program, &expected, &["1"])
}

/// Short strings made by every path that copies bytes into a header, at every length that fits
/// and just past it, in ASCII and not.
#[test]
fn short_copies_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "short_copies",
        r#"def main(stdout: Stdout):
    for letters in ["abcdefghijklmnopqrstuvwxyz0123456789", "héllo wörld ünï çà ñé ßø åæ"]:
        for size in range(27):
            part = letters[:size]
            other = letters[3:3 + size]
            stdout.print(size, part, other, part + "!", "!" + part, part + other, f"[{part}]", f"{size}:{part}")
            padded = f"  {part}  "
            stdout.print(padded.strip(), padded.lstrip(), padded.rstrip(), part.strip() == part)
    mut grown = "a block long enough that it isn't a header at all: "
    for size in range(27):
        grown += "x" * size
    stdout.print(grown, len(grown))
"#,
    )
}

/// A value passed `mut`, with a copy or another name for it passed without: that one keeps what it held.
#[test]
fn a_value_passed_both_ways_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "passed_both_ways",
        r#"struct Bag:
    label: str
    count: int

def both(items: list[int], ref others: list[int]) -> int:
    others.append(9)
    others[0] = 7
    return len(items) * 10 + items[0]

def bags(bag: Bag, ref other: Bag) -> str:
    other.count = 5
    other.label = "a label long enough to be held in a block"
    return f"{bag.label} {bag.count}"

def main(stdout: Stdout):
    mut twice = [1, 2]
    twice_before = twice
    stdout.print(both(twice_before, ref twice), twice)
    mut bag = Bag(label="short", count=1)
    bag_before = bag
    stdout.print(bags(bag_before, ref bag), bag)
    kept = twice
    stdout.print(both(kept, ref twice), twice, kept)
    held = bag
    stdout.print(bags(held, ref bag), bag, held)
"#,
    )
}

/// `embed_folder`'s lists, and `embed_file`'s bytes, are made the first time each thread reaches
/// them and kept: a function giving a folder, called a thousand times beside a file read as often,
/// makes them once, where it made both lists each time. So does a program with a task, which runs
/// on the threads runtime, where the lists were made each time still (#2429). A list taken from it
/// and changed is the caller's own copy, and the kept one stays as it was.
#[test]
fn an_embedded_folders_lists_are_made_once() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("embedded_once")?;
    std::fs::create_dir_all(dir.join("site/css"))?;
    std::fs::write(dir.join("site/css/app.css"), "body{}")?;
    std::fs::write(dir.join("site/index.html"), "<h1>hi</h1>")?;
    let allocations = |calls: u32, task: bool| -> std::io::Result<(String, u64)> {
        // A task, so the program runs with the threads runtime.
        let (imported, signature, launched) = if task {
            (
                "from std.concurrent import Crashed\n\n",
                "def idle():\n    pass\n\ndef main(stdout: Stdout) fails Crashed:\n",
                "    with launch(() => idle())?:\n        pass\n",
            )
        } else {
            ("", "def main(stdout: Stdout):\n", "")
        };
        let source = format!(
            "{imported}def site() -> EmbeddedFolder:\n    return embed_folder(\"site\")\n\n\
             {signature}{launched}    mut total = 0\n    for i in range({calls}):\n        \
             files = site()\n        total += len(files) + len(files.get(\"index.html\") else bytes())\n        \
             total += len(embed_file(\"site/css/app.css\"))\n    \
             mut paths = site().keys()\n    paths.append(\"extra\")\n    \
             stdout.print(total, paths, site().keys())\n"
        );
        let name = format!("calls{calls}{}", if task { "_task" } else { "" });
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let executable = dir.join(&name);
        let built =
            fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).env("FENNEC_COUNTS", "1").output_within()?;
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        let made = said
            .split_whitespace()
            .skip_while(|word| *word != "allocations")
            .nth(1)
            .and_then(|count| count.parse().ok())
            .unwrap_or_else(|| panic!("no counts: {said}"));
        Ok((String::from_utf8_lossy(&ran.stdout).into_owned(), made))
    };
    let shown = "[\"css/app.css\", \"index.html\", \"extra\"] [\"css/app.css\", \"index.html\"]\n";
    let tasks: &[bool] = if crate::executables::threads_runtime_built() { &[false, true] } else { &[false] };
    for task in tasks {
        let (once, made_once) = allocations(1, *task)?;
        let (often, made_often) = allocations(1000, *task)?;
        assert_eq!(once, format!("19 {shown}"), "with a task: {task}");
        assert_eq!(often, format!("19000 {shown}"), "with a task: {task}");
        // Each call may make the folder's own block, but never its two lists, or the file's bytes,
        // again.
        assert!(made_often - made_once <= 999, "with a task: {task}: {made_once} against {made_often}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// In a program with `parallel`, `main` works out each constant before any worker starts, and
/// throws the value away there: one of a struct type, like a `Duration`, still has its type in
/// `main`'s module.
#[test]
fn a_struct_constant_is_worked_out_ahead_for_parallel() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = "WAIT = 2s\n\ndef waited(n: int) -> int:\n    return int(WAIT.as_millis()) + n\n\n\
                  def main(stdout: Stdout):\n    mut totals = [0, 1, 2, 3]\n    for ref t in parallel(totals):\n        \
                  t = waited(t)\n    stdout.print(totals)\n";
    assert_eq!(printed_by("struct_constant_ahead", source)?, "[2000, 2001, 2002, 2003]\n");
    Ok(())
}

/// A constant keeps its value whatever a read does with what it was given.
#[test]
fn each_read_of_a_constant_has_its_own_value() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Point:
    x: int
    tags: list[str]

enum Shape:
    Dot
    Named(words: list[str])

WORDS = ["a", "b"]
LENGTHS = {word: len(word) for word in WORDS}
ORIGIN = Point(x=0, tags=["start"])
NAMED = Shape.Named(words=["n"])
TEXT = f"{WORDS[0]} and a long tail of text"

def changed() -> list[str]:
    mut mine = WORDS
    mine.append("c")
    mine[0] = "z"
    return mine

def main(stdout: Stdout):
    stdout.print(changed(), changed(), WORDS)
    mut counts = LENGTHS
    counts["new"] = 3
    stdout.print(counts, LENGTHS)
    mut point = ORIGIN
    point.x = 5
    point.tags.append("moved")
    stdout.print(point, ORIGIN)
    match NAMED:
        case .Named(words):
            stdout.print(len(words))
        case .Dot:
            pass
    stdout.print(NAMED, TEXT, len(TEXT))
"#;
    same_as_pinned("constant_reads", source)
}

/// Conversions and small builtins: floats to ints, `PI`, `range` and `reversed` as lists, and a
/// dict's or set's keys as a list.
#[test]
fn conversions_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "conversions",
        r#"from std.math import PI, ceil, floor

def main(stdout: Stdout):
    for x in [2.5, -2.5, 3.5, 0.49, -0.51, 7.0]:
        stdout.print(int(x), round(x), floor(x), ceil(x), abs(x))
    stdout.print(PI > 3.14, PI < 3.15)
    stdout.print(range(5), range(2, 6), range(10, 0, -3), range(0, 10, 4), range(3, 3), range(5, 0))
    stdout.print(sorted(range(4), key=(n) => -n), range(-3, 3, 2))
    stdout.print(reversed([1, 2, 3]), reversed(["a", "b long enough to be a block of its own", "c"]))
    counts = {"b": 2, "a": 1, "c": 3}
    stdout.print(list(counts), list({3, 1, 2}))
    mut seen: set[int] = set()
    seen.add(4)
    copied = set(seen)
    seen.add(5)
    stdout.print(seen, copied)
"#,
    )
}

/// `int` and `float` of a bool give 1 or 0, as the checker takes them and a constant's
/// `int(True)` already gave: native code refused both.
#[test]
fn int_and_float_of_a_bool_are_one_or_zero() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "bool_numbers",
        r"def as_int(flag: bool) -> int:
    return int(flag)

def as_float(flag: bool) -> float:
    return float(flag)

def main(stdout: Stdout):
    flags = [True, False]
    stdout.print([as_int(flag) for flag in flags], [as_float(flag) for flag in flags])
    stdout.print(int(len(flags) > 1) + 1, f64(flags[1]), i64(flags[0]))
",
        "[1, 0] [1.0, 0.0]\n2 0.0 1\n",
    )
}

/// `len(x)` and `abs(x)` call the value's own method: a list's, a string's, a dict's, a
/// comprehension's, a number's and a type's own `def len` and `def abs`.
#[test]
fn len_and_abs_call_the_values_own_method() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "len_and_abs",
        r#"struct Bag:
    items: list[int]

    def len(self) -> int:
        return len(self.items)

struct Turn:
    by: int

    def abs(self) -> Turn:
        return Turn(by=abs(self.by))

def main(stdout: Stdout):
    numbers = [1, 2, 3]
    bag = Bag(items=numbers)
    stdout.print(len(numbers), len("héllo"), len({1: 2}), len(bag), len([n for n in numbers if n > 1]))
    stdout.print(abs(-3), abs(-2.5), abs(Turn(by=-4)).by, abs(len(numbers) - 10))
"#,
        "3 5 1 3 2\n3 2.5 4 7\n",
    )
}

/// `_ = check(n) except why:` on a call that gives nothing but can fail keeps nothing and runs
/// the call, as the statement `check(n) except why:` does.
#[test]
fn discarding_what_gives_nothing_runs_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("discard_nothing", DISCARD_NOTHING, "fine 1\nbig\nagain big\n")
}

const DISCARD_NOTHING: &str = r#"error Bad:
    why: str

def check(n: int) fails Bad:
    if n > 1:
        fail Bad("big")

def main(stdout: Stdout):
    for n in [1, 2]:
        _ = check(n) except why:
            stdout.print(why.why)
            continue
        stdout.print("fine", n)
    check(5) except why:
        stdout.print("again", why.why)
"#;

/// `max` and `min` of lists and of values, with keys and a type's own `<`, as the first of equals
/// wins; `in` and `remove` on lists of each kind of item; `sin`, `cos` and `str` of what isn't text.
#[test]
fn small_calls_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "small_calls",
        r#"from std.math import cos, sin

struct Money:
    cents: int

    def <(self, other: Money) -> bool:
        return self.cents > other.cents

struct Spot:
    x: int
    y: int

def main(stdout: Stdout):
    stdout.print(max(1, 3, 2), min(1, 3, 2), max(1.5, -0.5), min(-0.0, 0.0), max("a", "b long enough for a block"))
    stdout.print(max([3, 1, 3]), min([3, 1, 1]), max([0.5, 2.5]), min(["pear", "apple"]), max([False, True]))
    stdout.print(max([(1, "b"), (2, "a"), (2, "b")]), min([(1, 2.5), (1, 1.5)]))
    stdout.print(max(["aa", "bbb", "ccc"], key=word => len(word)), min(["aa", "bbb", "c"], key=word => len(word)))
    stdout.print(max([1, 2, 3], key=n => -n), min([1.5, -2.5], key=n => n * n), max([1, 2], key=n => str(n)))
    wallet = [Money(cents=5), Money(cents=2), Money(cents=9)]
    stdout.print(max(wallet), min(wallet), max(wallet[0], wallet[1]), min(wallet[0], wallet[1]))
    stdout.print(2 in [1, 2], 3 in [1, 2], 2.5 in [2.5], True in [False], "b" in ["a", "b"], "long enough for a block of its own" in ["no"])
    stdout.print((1, 2) in [(1, 2)], Spot(x=1, y=2) in [Spot(x=1, y=2)], Spot(x=2, y=2) in [Spot(x=1, y=2)], (1, "a") in [(1, "a")], [1] in [[1], [2]])
    mut numbers = [1, 2, 3, 2]
    shared = numbers
    _ = numbers.remove(2)
    stdout.print(numbers, shared)
    mut words = ["a", "a string long enough to be a block of its own", "c"]
    _ = words.remove("a string long enough to be a block of its own")
    stdout.print(words)
    mut spots = [Spot(x=1, y=2), Spot(x=3, y=4)]
    _ = spots.remove(Spot(x=1, y=2))
    stdout.print(spots)
    mut pairs = [(1, "a"), (2, "b")]
    _ = pairs.remove((2, "b"))
    stdout.print(pairs)
    stdout.print(sin(0.5), cos(0.5), sin(1), cos(0))
    stdout.print(int(5), float(2.5), str(True), str(False), str([1, 2]), str(Spot(x=1, y=2)), str((1, "a")))
"#,
    )
}

/// `max` of nothing, and popping where nothing is, fail as pinned.
#[test]
fn small_calls_fail_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "max_of_nothing",
        "def main(stdout: Stdout):
    mut none = [1]
    _ = none.pop()
    stdout.print(max(none))
",
    )?;
    same_as_pinned(
        "pop_missing",
        "def main(stdout: Stdout):
    mut some = [1]
    _ = some.pop(2)
    stdout.print(some)
",
    )
}

/// What a compiled program does natively, a compiled test does with its fakes: a sleep passes no
/// time, and nothing runs.
#[test]
fn a_tests_clock_and_process_stay_fakes_through_llvm() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("test_fakes_stay")?;
    let program = dir.join("fakes.fen");
    std::fs::write(
        &program,
        "\
from std.time import Duration

test \"an hour goes by at once\"(clock: Clock):
    clock.sleep(Duration.millis(3600000))
    assert clock.now().nanos == 3600000000000

test \"nothing runs\"(process: Process):
    problem = failure_of(() => process.run(\"echo\", [\"hello\"])?)
    assert problem is not None
    assert problem.program() == \"echo\"
    assert len(process.ran()) == 1
",
    )?;
    let path = program.to_string_lossy().into_owned();
    let ran = fennec(&["test", "--all", "--verbose", &path], &dir)?;
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    assert!(!said.contains("LLVM can't build"), "{said}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
