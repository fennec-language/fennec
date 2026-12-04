//! Locks and shared values: what a lock's block changes in place, and what a failure or a crash puts back.

use std::path::Path;
use std::process::{Command, Output};

use crate::executables::{FENNEC_DEADLINE, Running, Within};

use super::common::{
    apart_from, count, counts_of, fennec, folder, outcome, pinned_outcome, pinned_outcome_of,
    printed_and_counts, printed_by, prints_built_checking_proofs_too, prints_in_both_builds,
    prints_with_nothing_left, ready, same_as_expected_in_both_builds, same_as_pinned,
};

/// A `shared` value is shown as what it holds, read under its lock: printed, in an f-string, by
/// `str`, and inside another value or a list, never as the declaration lowering holds it in.
#[test]
fn a_shared_value_is_shown_as_what_it_holds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "shared_shown",
        "struct Account:
    total = 0

struct Bank:
    accounts: list[shared Account]

def main(stdout: Stdout):
    shared account = Account(total=1)
    bank = Bank(accounts=[account])
    stdout.print(bank)
    stdout.print(f\"{account} in {bank}\")
    stdout.print(str(bank))
    lock account as ref held:
        held.total += 1
    stdout.print(account, [account])
",
        "Bank(accounts=[Account(total=1)])\nAccount(total=1) in Bank(accounts=[Account(total=1)])\nBank(accounts=[Account(total=1)])\nAccount(total=2) [Account(total=2)]\n",
    )
}

/// `total = lock scores as current:` gives the block's last line, read or after a change, as
/// A `shared` value's made declaration holds the checked type itself, never its text: a program's
/// own `Delivery`, which the checker holds under a name a program can't write, with a field named
/// by a keyword, and a dict of lists of tuples of it come through unchanged.
#[test]
fn a_shared_value_holds_any_type_the_checker_holds_unchanged() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by(
            "shared_any_type",
            r#"# The library has a `Delivery` too: this one is the program's own.
struct Delivery:
    parcel: str
    if: int

def main(stdout: Stdout):
    latest: shared = Delivery(parcel="box", if=3)
    lock latest as ref held:
        held.if += 1
    lock latest as held:
        stdout.print(held.parcel, held.if)
    batches: shared = {"a": [(1, Delivery(parcel="x", if=1))]}
    lock batches as ref batch:
        batch["b"] = [(2, Delivery(parcel="y", if=2))]
    lock batches as batch:
        stdout.print(len(batch), batch["b"][0][1].if)
"#
        )?,
        "box 4\n2 2\n"
    );
    Ok(())
}

/// `mut` or not, with lines before it that do something.
#[test]
fn a_lock_block_gives_its_last_line() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("lock_block_value", LOCK_BLOCK_VALUE, "7 4\nlong\n1\n")
}

const LOCK_BLOCK_VALUE: &str = r#"def main(stdout: Stdout):
    shared scores = [1, 2]
    total = lock scores as ref current:
        current.append(4)
        sum(current)
    mut count = lock scores as current:
        len(current)
    count += 1
    stdout.print(total, count)
    kept = lock scores as ref current:
        current.append(9)
        if len(current) > 3:
            stdout.print("long")
        current[0]
    stdout.print(kept)
"#;

/// A lock giving the `sum` of a locked dict's values, as the block's value and inside a changing
/// lock beside a `sum` of a generator over its keys, of ints and of floats. It checked and didn't
/// build: "it reads int as `Shared__dict_str__int_`", as the sum's item was read where the lock's
/// handle is (#2988). It prints what the reference evaluator prints.
#[test]
fn a_lock_gives_the_sum_of_its_dict_s_values() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too("lock_sums_values", LOCK_SUMS_VALUES, "7\n16 3.75\n")
}

const LOCK_SUMS_VALUES: &str = r#"def main(stdout: Stdout):
    shared scores = {"a": 3, "b": 4}
    total = lock scores as entries:
        sum(entries.values())
    stdout.print(total)
    lock scores as ref entries:
        entries["c"] = sum(entries.values()) + sum(len(name) for name in entries.keys())
    named = lock scores as entries:
        sum(entries.values())
    shared prices = {"tea": 1.5, "cake": 2.25}
    spent = lock prices as listed:
        sum(listed.values())
    stdout.print(named, spent)
"#;

/// What a `lock ... as ref` names changes as a whole with `=` and `+=`, as a `ref` parameter does:
/// a `shared int` counted by a thousand `parallel` rounds, a `shared str` and a struct given a new
/// value. A failure in the block puts the old value back. It was refused: "`count` names what this
/// `lock` holds, so it can't name anything else", so a `shared int` couldn't change at all.
#[test]
fn a_lock_s_ref_name_takes_a_whole_new_value() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "lock_whole_value",
        LOCK_WHOLE_VALUE,
        "1000\nabc\nAccount(total=7)\nstopped 1000\n",
    )
}

const LOCK_WHOLE_VALUE: &str = r#"struct Account:
    total = 0

error Stopped:
    pass

def bump(counter: shared int, by: int):
    lock counter as ref count:
        count += by

def zero(counter: shared int) fails Stopped:
    lock counter as ref count:
        count = 0
        fail Stopped()

def main(stdout: Stdout):
    shared finished = 0
    for _ in parallel(range(1000)):
        bump(finished, 1)
    lock finished as seen:
        stdout.print(seen)
    shared name = "a"
    lock name as ref text:
        text = text + "b"
        text += "c"
    stdout.print(name)
    shared account = Account(total=1)
    lock account as ref held:
        held = Account(total=held.total + 6)
    stdout.print(account)
    zero(finished) except Stopped():
        stdout.print("stopped", finished)
"#;

/// A name a `lock` gives, named again inside its block by a loop, a case or an arrow function's
/// parameter, is that one there, of the same type: not what's locked. Before, a loop's and a
/// case's read what's locked, and an arrow function's was refused as taking the lock again, or
/// stopped the program when it ran. So is a nested function's parameter, the function called inside
/// the lock: before #2011, any nested function called inside a lock was refused as taking it.
#[test]
fn a_lock_s_name_named_again_inside_its_block_is_that_name() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let case = "enum Box:\n    Held(lines: list[int])\n    Empty\n\n";
    let applied = "def applied(work: (list[int]) -> int) -> int:\n    return work([1, 2, 3])\n\n";
    let shapes = [
        ("lock_named_by_a_loop", "", "for lines in [[1, 2, 3]]:\n    stdout.print(len(lines))"),
        (
            "lock_named_by_a_case",
            case,
            "boxed = Box.Held(lines=[1, 2, 3])\nmatch boxed:\n    case .Held(lines):\n        stdout.print(len(lines))\n    case _:\n        pass",
        ),
        ("lock_named_by_an_arrow", applied, "stdout.print(applied((lines) => len(lines)))"),
        (
            "lock_named_by_a_kept_arrow",
            "",
            "counted: (list[int]) -> int = (lines) => len(lines)\nstdout.print(counted([1, 2, 3]))",
        ),
        (
            "lock_named_by_a_nested_function",
            "",
            "def counted(lines: list[int]) -> int:\n    return len(lines)\nstdout.print(counted([1, 2, 3]))",
        ),
    ];
    for (name, top, inside) in shapes {
        let inside = inside.replace('\n', "\n        ");
        let source = LOCK_NAMED_AGAIN.replace("TOP\n", top).replace("INSIDE", &inside);
        prints_in_both_builds(name, &source, "3\n1\n")?;
    }
    // The coverage lane's shape, which checked and then stopped when the arrow ran: a bare
    // parameter, typed by what it's kept in, reading a field of a value of the locked one's type.
    prints_in_both_builds("lock_named_by_a_bare_arrow", LOCK_NAMED_BY_A_BARE_ARROW, "3\n[1, 2, 5]\n")?;
    // A count from `enumerate` named like the lock's name is the loop's: before, each pass wrote
    // it into what's locked.
    prints_in_both_builds("lock_named_by_an_enumerate", LOCK_NAMED_BY_AN_ENUMERATE, "100\n[10, 21, 32]\n")
}

const LOCK_NAMED_BY_AN_ENUMERATE: &str = r"def main(stdout: Stdout):
    shared count = 100
    mut items = [10, 20, 30]
    lock count as ref seen:
        for seen, ref item in enumerate(items):
            item += seen
    lock count as now:
        stdout.print(now)
    stdout.print(items)
";

const LOCK_NAMED_BY_A_BARE_ARROW: &str = r"struct Bag:
    items: list[int]
    counts: dict[str, int]

def main(stdout: Stdout):
    shared bag = Bag(items=[1, 2], counts=dict[str, int]())
    lock bag as ref held:
        measure: (Bag) -> int = held => len(held.items)
        stdout.print(measure(Bag(items=[3, 3, 3], counts=dict[str, int]())))
        held.items.append(5)
    lock bag as held:
        stdout.print(held.items)
";

/// What each shape of `a_lock_s_name_named_again_inside_its_block_is_that_name` goes in, after
/// what it declares at the top: it prints 3, from the name inside, and then 1, from what's locked.
const LOCK_NAMED_AGAIN: &str = r"TOP
def main(stdout: Stdout):
    shared log = list[int]()
    lock log as ref lines:
        lines.append(5)
        INSIDE
        stdout.print(len(lines))
";

/// A list in a `shared` value, changed in place under its lock: a queue would otherwise copy the whole
/// list on every call that changes it, and take time in proportion to its length squared.
#[test]
fn changing_a_list_in_a_shared_value_copies_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let types = "struct Row:\n    tags: list[int]\n\nstruct Queue:\n    items = list[int]()\n    \
                 rows = [Row(tags=[1])]\n\n    def push(ref self, item: int):\n        self.items.append(item)\n\n    \
                 def pop(ref self) -> int:\n        return self.items.pop() else 0\n\n    \
                 def first(ref self, item: int):\n        self.items.insert(0, item)\n\n    \
                 def more(ref self, others: list[int]):\n        self.items.extend(others)\n\n    \
                 def nested(ref self, item: int):\n        self.rows[0].tags.append(item)\n        self.rows[0].tags.pop()\n\n    \
                 def called(ref self, item: int):\n        grow(ref self.items, item)\n\n\
                 def grow(ref numbers: list[int], item: int):\n    numbers.append(item)\n\n\
                 def main(stdout: Stdout):\n    shared queue = Queue()\n    mut seen = 0\n";
    for (name, body) in [
        (
            "push_pop",
            "    for n in range(2000):\n        lock queue as ref held:\n            held.push(n)\n    \
             for n in range(2000):\n        lock queue as ref held:\n            seen += held.pop()\n",
        ),
        (
            "extend",
            "    for n in range(2000):\n        lock queue as ref held:\n            held.more([n])\n",
        ),
        (
            "called",
            "    for n in range(2000):\n        lock queue as ref held:\n            held.called(n)\n",
        ),
        (
            "lock",
            "    lock queue as ref held:\n        for n in range(2000):\n            held.items.append(n)\n        for n in range(2000):\n            seen += held.items.pop() else 0\n",
        ),
    ] {
        let counts =
            counts_of(&format!("shared_place_{name}"), &format!("{types}{body}    stdout.print(seen)\n"))?;
        assert!(counts.starts_with("copies 0 "), "{name}: {counts}");
    }
    Ok(())
}

/// A dict's put and pop, and a list's item set, in a `shared` value under its lock, made in place
/// with each change noted for a crash to undo: the lock costs what it changes, not a copy of the
/// whole dict or list each time it's taken. A dict still copies when it grows past its room, as one
/// with keys taken out does now and then, but no more often than that.
#[test]
fn changing_a_dict_or_an_item_in_a_shared_value_copies_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let types = "struct Table:\n    counts = dict[str, int]()\n    names = dict[int, str]()\n    \
                 items = [0, 0, 0, 0]\n\n    def put(ref self, n: int):\n        self.counts[f\"k{n % 50}\"] = n\n\n\
                 def main(stdout: Stdout):\n    shared table = Table()\n    mut seen = 0\n";
    for (name, body) in [
        (
            "put",
            "    for n in range(2000):\n        lock table as ref held:\n            held.counts[f\"k{n % 50}\"] = n\n            \
             held.names[n % 50] = f\"a name long enough for a block of its own {n}\"\n    \
             lock table as held:\n        seen = len(held.counts) + len(held.names)\n",
        ),
        (
            "pop",
            "    for n in range(2000):\n        lock table as ref held:\n            held.counts[f\"k{n}\"] = n\n        \
             lock table as ref held:\n            seen += held.counts.pop(f\"k{n}\")\n",
        ),
        ("method", "    for n in range(2000):\n        lock table as ref held:\n            held.put(n)\n"),
        (
            "item",
            "    for n in range(2000):\n        lock table as ref held:\n            held.items[n % 4] = n\n            \
             held.items[-1] += 1\n    lock table as held:\n        seen = held.items[3]\n",
        ),
    ] {
        let counts =
            counts_of(&format!("shared_dict_{name}"), &format!("{types}{body}    stdout.print(seen)\n"))?;
        let number = |what: &str| {
            let mut words = counts.split_whitespace();
            words.position(|word| word == what).and_then(|_| words.next()).and_then(|n| n.parse::<u64>().ok())
        };
        // One copy in each lock would be 2,000, of hundreds of bytes each.
        let (copies, bytes) = (number("copies"), number("copied_bytes"));
        assert!(copies.is_some_and(|copies| copies < 400), "{name}: {counts}");
        assert!(bytes.is_some_and(|bytes| bytes < 50_000), "{name}: {counts}");
    }
    Ok(())
}

/// Changes to a list in a `shared` value under its lock that copy nothing: an `insert`, made in place
/// and noted in the lock's rollback log for a crash to take out again, and a change inside one of
/// its items, like a list in a struct in it. That one still copies: reaching the item, the log
/// holds it as it was, so a list in it has a second owner, and changing it copies it.
#[test]
#[ignore = "a change inside an item of a list under a `lock ... as ref` copies what it changes: the log holds the item, so a list in it is shared (#1469); an insert is made in place"]
fn changes_inside_a_list_in_a_shared_value_copy_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let types = "struct Row:\n    tags: list[int]\n\nstruct Queue:\n    items = list[int]()\n    rows = [Row(tags=[1])]\n\n    \
                 def first(ref self, item: int):\n        self.items.insert(0, item)\n\n    \
                 def nested(ref self, item: int):\n        self.rows[0].tags.append(item)\n        self.rows[0].tags.pop()\n\n\
                 def main(stdout: Stdout):\n    shared queue = Queue()\n";
    for (name, body) in [
        ("insert", "    for n in range(500):\n        lock queue as ref held:\n            held.first(n)\n"),
        (
            "nested",
            "    for n in range(2000):\n        lock queue as ref held:\n            held.nested(n)\n",
        ),
    ] {
        let counts = counts_of(
            &format!("shared_place_copies_{name}"),
            &format!("{types}{body}    stdout.print(0)\n"),
        )?;
        assert!(counts.starts_with("copies 0 "), "{name}: {counts}");
    }
    Ok(())
}

/// An append under `lock ... as ref` to a list in a struct with other fields beside it is made in
/// place, as it is for a struct with that list alone: the struct, a block of its own, is marked by
/// the lock's log and its fields saved, not held, so it isn't copied and the list isn't either. A
/// failure still puts the list and the string back. Held, each lock copied the struct and then all
/// of its list.
#[test]
fn an_append_under_a_lock_beside_other_fields_is_in_place() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let counts = counts_of("lock_append_beside", LOCK_APPEND_BESIDE)?;
    assert!(count(&counts, "copies") < Some(5), "{counts}");
    prints_in_both_builds("lock_append_beside", LOCK_APPEND_BESIDE, "10100 0 10100 3\n")
}

const LOCK_APPEND_BESIDE: &str = "error Refused:
    code: int

struct Big:
    items: list[int]
    table: dict[int, int]
    name: str

def refused(big: shared Big) -> int fails Refused:
    lock big as ref held:
        held.items.append(0)
        held.name += \"!\"
        fail Refused(code=1)
    return 1

def main(stdout: Stdout):
    shared big = Big(items=[n for n in range(10_000)], table={1: 2}, name=\"big\")
    for i in range(100):
        lock big as ref held:
            held.items.append(i)
    gone = refused(big) except Refused(): 0
    lock big as held:
        stdout.print(len(held.items), gone, held.items[-1] + len(held.items) - 99, len(held.name))
";

/// Random changes to lists in a `shared` value under `lock ... as ref`, failing at a random step:
/// appends and pops made in place are undone from the lock's log, and the rest copy, and either way
/// a failure leaves the lists as they were, and an end leaves what plain lists get. Three thousand
/// cases, in dev and release.
#[test]
fn random_changes_under_a_lock_are_undone_by_a_failure() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "lock_undo_by_failure",
        include_str!("../fixtures/lock_undo_by_failure.fen"),
        "wrong 0 crashed True kept True\n",
    )
}

/// The same random changes in a task, crashing at a random step: a crash leaves the lists as they
/// were. Three thousand cases, in dev and release.
#[test]
fn random_changes_under_a_lock_are_undone_by_a_crash() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "lock_undo_by_crash",
        include_str!("../fixtures/workers/lock_undo_by_crash.fen"),
        "wrong 0 crashed True kept True\n",
    )
}

/// What a struct or a closure holds is let go of when it's freed under a write lock, wherever what
/// it holds is: in the thread's own table, behind the lock's, or in another value's locked with it
/// (#2768). Each loop gives a name anew under a write lock, 200 times. A chain of boxed nodes, read
/// out of a `shared` value into a local. A closure holding what it read. And two values locked
/// together, each given a new chain. Before, the freed struct's planned walk looked only in the
/// current table, and each turn left its blocks for good: 600 in the first, 200 in the second, and
/// 1,200 in the third, in the second value's table, where the run's count didn't look either.
#[test]
fn what_a_struct_freed_under_a_write_lock_holds_is_let_go_of_wherever_it_is() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("freed_under_a_write_lock")?;
    let program = dir.join("freed_under_a_write_lock.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Crashed

struct Node:
    name: str
    next: Node?

struct Holder:
    chain: Node
    count: int

struct Room:
    name: str
    seen: list[str]

def told(stdout: Stdout):
    stdout.print("a task ran")

def chain(label: str, turn: int) -> Node:
    first = f"{label} {turn}, a first node long enough to need a block"
    second = f"{label} {turn}, a second node long enough to need a block"
    return Node(name=first, next=Node(name=second, next=None))

def main(stdout: Stdout) fails Crashed:
    with launch(() => told(stdout))?:
        pass
    shared holder = Holder(chain=chain("in", turn=0), count=0)
    mut mine = chain("mine", turn=0)
    mut read = 0
    for turn in range(200):
        lock holder as ref current:
            mine = current.chain
            current.count += 1
        read += len(mine.name)
    shared room = Room(name="a room, long enough to need a block", seen=["one string long enough to need a block"])
    own = ["a string of main's own, long enough to need a block"]
    mut names = () => own
    for turn in range(200):
        lock room as ref here:
            kept = here.seen
            names = () => kept
            here.name = f"turn {turn}, long enough to need a block of its own"
        read += len(names())
    shared first = Holder(chain=chain("first", turn=0), count=0)
    shared second = Holder(chain=chain("second", turn=0), count=0)
    for turn in range(200):
        lock first, second as ref one, ref two:
            one.chain = chain("first", turn=turn)
            two.chain = chain("second", turn=turn)
            one.count += 1
    lock first, second as one, two:
        stdout.print(read, one.count, len(one.chain.name), len(two.chain.name))
"#,
    )?;
    let wanted = "a task ran\n9400 200 51 52\n";
    // Under a heap audit too, which reads what a `shared` value's table holds as it goes.
    if crate::executables::audited_runtimes_built() {
        let executable = dir.join("audited");
        let built = crate::executables::fennec_command()
            .args(["build", "--llvm"])
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_NO_DAEMON", "1")
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let audited = Command::new(&executable).env("FENNEC_AUDIT", "1").output_within()?;
        let said = String::from_utf8_lossy(&audited.stderr);
        assert_eq!(audited.status.code(), Some(0), "under a heap audit: {said}");
        assert_eq!(String::from_utf8_lossy(&audited.stdout), wanted, "under a heap audit");
    }
    prints_with_nothing_left(&dir, &program, wanted, &["1", "4"])
}

/// A crash under a write lock lets go of what the lock's block made, and keeps everything the value
/// still holds once its changes are put back (#2768). The block makes a list and puts it inside a
/// list the value held before the lock, beside the lists that were there, and crashes. Then two
/// values locked together, the block handing a new list from one to the other, and crashing. After
/// each crash, every list each value held before reads back whole. Before, each crash under a lock
/// left what its block had made in the value's table for as long as the value lived.
#[test]
fn a_crash_under_a_lock_lets_go_of_what_its_block_made_and_keeps_what_the_value_holds() -> std::io::Result<()>
{
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("crash_under_a_lock_lets_go")?;
    let program = dir.join("crash_under_a_lock_lets_go.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Crashed

struct Shelf:
    rows: list[list[str]]
    name: str

def row(label: str, n: int) -> list[str]:
    return [f"{label} {n}, long enough to need a block of its own", f"{label} {n}, its second"]

## A new row put among the rows the shelf held before the lock, then a crash.
def crash_after_adding(shelf: shared Shelf, n: int):
    lock shelf as ref held:
        made = row("made under the lock", n)
        held.rows.append(made)
        held.name = f"renamed under the lock {n}, long enough to need a block"
        at = [0]
        held.rows[0] = row("never kept", at[n])

## A new row made in one shelf's block handed to the other, then a crash.
def crash_after_handing(one: shared Shelf, two: shared Shelf, n: int):
    lock one, two as ref first, ref second:
        made = row("handed across", n)
        second.rows.append(made)
        first.rows.append(second.rows[0])
        at = [0]
        first.name = second.name + f"{at[n]}"

def crashed(one: shared Shelf, two: shared Shelf, n: int, both: bool) fails Crashed:
    if both:
        with launch(() => crash_after_handing(one, two=two, n=n)) as task:
            pass
    else:
        with launch(() => crash_after_adding(one, n=n)) as task:
            pass

def shown(shelf: shared Shelf) -> str:
    lock shelf as held:
        return f"{len(held.rows)} {held.rows[0][0]} {held.rows[len(held.rows) - 1][1]} {held.name}"

def main(stdout: Stdout):
    shared one = Shelf(rows=[row("first", 0), row("first", 1)], name="the first shelf, long enough to need a block")
    shared two = Shelf(rows=[row("second", 0)], name="the second shelf, long enough to need a block")
    before = (shown(one), shown(two))
    mut crashes = 0
    for n in range(1, 41):
        crashed(one, two=two, n=n, both=n % 2 == 0) except Crashed():
            crashes += 1
    stdout.print(crashes, (shown(one), shown(two)) == before)
    stdout.print(shown(one))
    stdout.print(shown(two))
"#,
    )?;
    let wanted = "40 True\n2 first 0, long enough to need a block of its own first 1, its second the first shelf, \
                  long enough to need a block\n1 second 0, long enough to need a block of its own second 0, its \
                  second the second shelf, long enough to need a block\n";
    prints_with_nothing_left(&dir, &program, wanted, &["1", "4"])
}

/// A crash in a call handed a locked value's fields by `ref` leaves each block the value holds
/// counted once, as before the lock (#2816). A field can be handed as a copy of its word, counted
/// again for the call, and a crash leaves its frames where they were, so that count was never given
/// back. The value went on holding the list counted twice, and once it let go
/// of it, the list was left in its table for good: six times in the random crashes of
/// `lock_undo_by_crash`'s 3,000 runs. After 40 crashes the value reads as it was, and lets go of
/// what it holds.
#[test]
fn a_crash_in_a_call_handed_a_locked_values_fields_leaves_each_counted_as_it_was() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("crash_in_a_call_handed_fields")?;
    let program = dir.join("crash_in_a_call_handed_fields.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Crashed

struct Purse:
    notes: list[str]
    numbers: list[int]
    names: dict[int, str]

## Handed a locked value's fields by `ref`, it changes two of them and crashes.
def change(ref notes: list[str], ref numbers: list[int], ref names: dict[int, str], n: int):
    notes.append(f"note {n}, long enough to need a block of its own")
    names[n] = f"name {n}, long enough to need a block of its own"
    at = [0]
    numbers.append(at[n])

def crash_in_a_call(purse: shared Purse, n: int):
    lock purse as ref held:
        change(ref held.notes, ref held.numbers, ref held.names, n=n)

def crashed(purse: shared Purse, n: int) fails Crashed:
    with launch(() => crash_in_a_call(purse, n=n)) as task:
        pass

def main(stdout: Stdout):
    shared purse = Purse(
        notes=["a note held before, long enough to need a block"],
        numbers=[1, 2, 3],
        names={0: "a name held before, long enough to need a block"},
    )
    mut crashes = 0
    for n in range(1, 41):
        crashed(purse, n=n) except Crashed():
            crashes += 1
    lock purse as ref held:
        stdout.print(crashes, len(held.notes), held.numbers, len(held.names), held.notes[0])
        held.notes = []
        held.numbers = []
        held.names = {}
"#,
    )?;
    let wanted = "40 1 [1, 2, 3] 1 a note held before, long enough to need a block\n";
    prints_with_nothing_left(&dir, &program, wanted, &["1", "4"])
}

/// A crash in a `lock` of two values puts both back whatever order they're named in. They're taken
/// in order of address, and named against it a crash gave each back with the other's table: their
/// ints went back, but their lists and dicts read as `None` after, or kept what the block did to
/// them (#2223). In a task, both orders, a failure, two from a dict by key, values whose lists the
/// block left alone, and one held only to read, each with lists, a list of lists and a dict of
/// lists changed; each value is then read under a lock of its own. CI's workers jobs run it at 1,
/// 4 and 8 threads.
#[test]
fn a_crash_in_a_lock_of_two_values_puts_both_back_whatever_their_order() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "crash_in_a_lock_named_against_its_order",
        include_str!("../fixtures/workers/crash_in_a_lock_named_against_its_order.fen"),
        include_str!("../fixtures/workers/crash_in_a_lock_named_against_its_order.out"),
    )
}

/// A list of structs with no fields, changed under `lock ... as ref` by an append, an extend, an
/// insert, pops, a clear, a new list, 40 appends and several at once, then the block fails, or its
/// task crashes: the list is as long as it was, 3, and then pops to 2. Its items take no words, and
/// putting it back measured it by its words, so an append, an extend and an insert stayed: 4, 6 and
/// 7 items where it had 3, and more each turn (#2911). It prints
/// what the reference evaluator prints. CI's workers jobs run it at 1, 4 and 8 threads.
#[test]
fn a_list_of_structs_with_no_fields_is_put_back_by_a_failure_and_a_crash() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "wordless_lock_undo",
        include_str!("../fixtures/workers/wordless_lock_undo.fen"),
        include_str!("../fixtures/workers/wordless_lock_undo.out"),
    )
}

/// Appends written straight in a lock's body, to a list in a dict's value and in a list's item, 300
/// under one lock and one under each of 300: the dict's lists are changed where they are, taken
/// out through the lock's handle and saved by its log first. Each of those 600 appends copied its
/// whole list, and the program made 1,200 copies. With a list's item saved once a lock (#1895),
/// it makes none.
#[test]
fn appends_in_a_locks_own_body_change_a_dicts_lists_where_they_are() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "appended_in_a_locks_body",
        APPENDED_IN_A_LOCKS_BODY,
        "301 300 301\n301 301 locked 299, a text long enough for a block of its own\n",
    )?;
    // Each half is pinned on its own, so a change in one can't hide in the other: the program with
    // only its appends through a dict's value, and with only those through a list's item.
    let without = |lines: &[&str]| {
        lines.iter().fold(APPENDED_IN_A_LOCKS_BODY.to_owned(), |program, line| {
            assert_eq!(program.matches(line).count(), 1, "{line}");
            program.replace(line, "")
        })
    };
    let by_name = without(&[
        "            held.rows[0].items.append(f\"row {turn}, a text long enough for a block of its own\")\n",
        "            held.rows[1].items.append(f\"locked {turn}, a text long enough for a block of its own\")\n",
    ]);
    let by_item = without(&[
        "            held.named[\"one\"].items.append(\n                f\"named {turn}, a text long enough for a block of its own\",\n            )\n",
        "            held.named[\"two\"].items.append(\n                f\"locked {turn}, a text long enough for a block of its own\",\n            )\n",
    ]);
    assert_eq!(
        counts_of("appended_in_a_locks_body_by_name", &by_name)?,
        "copies 0 copied_bytes 0 largest_copy 0 allocations 621 allocated_bytes 112664 live 0"
    );
    // A list's item is saved once a lock and what it holds marked (#1895), so its list grows
    // where it is too.
    assert_eq!(
        counts_of("appended_in_a_locks_body_by_item", &by_item)?,
        "copies 0 copied_bytes 0 largest_copy 0 allocations 621 allocated_bytes 112584 live 0"
    );
    Ok(())
}

const APPENDED_IN_A_LOCKS_BODY: &str = r#"# Appends written straight in a lock's body, to a list inside a dict's value and inside a list's
# item, many times under one lock and once each under many locks: what each prints, and the copies
# the run makes, which a copy of the whole list on every append would make grow with its square.
struct Bag:
    items: list[str]
    seen: int

struct Shelf:
    named: dict[str, Bag]
    rows: list[Bag]

def first_bag() -> Bag:
    return Bag(items=["first, a text long enough for a block of its own"], seen=0)

def under_one_lock(shelf: shared Shelf, count: int):
    lock shelf as ref held:
        for turn in range(count):
            held.named["one"].items.append(
                f"named {turn}, a text long enough for a block of its own",
            )
            held.rows[0].items.append(f"row {turn}, a text long enough for a block of its own")
            held.named["one"].seen += 1
    return

def one_each(shelf: shared Shelf, count: int):
    for turn in range(count):
        lock shelf as ref held:
            held.named["two"].items.append(
                f"locked {turn}, a text long enough for a block of its own",
            )
            held.rows[1].items.append(f"locked {turn}, a text long enough for a block of its own")
    return

def main(stdout: Stdout):
    shared shelf = Shelf(
        named={"one": first_bag(), "two": first_bag()},
        rows=[first_bag(), first_bag()],
    )
    under_one_lock(shelf, count=300)
    one_each(shelf, count=300)
    lock shelf as held:
        stdout.print(len(held.named["one"].items), held.named["one"].seen, len(held.rows[0].items))
        stdout.print(len(held.named["two"].items), len(held.rows[1].items), held.rows[1].items[-1])
    return
"#;

/// Lists taken out in a lock's own body go back before the lock's rollback runs, so the lock's
/// value is as it was before the lock and nothing the task made outlives it:
/// - a task crashing after appending to a list in a dict's value and in a list's item, written
///   straight in the body, after 1, 40 and 300 appends, so the list has grown and moved since the
///   lock saved it;
/// - a task crashing while the list is out, between the take and the append, reading the
///   appended text out of range or multiplying past an int's range;
/// - a failure leaving the lock, after appends written straight in it and through a `ref` method
///   failing partway;
/// - a `for ref` loop over the lock's list, failing or crashing partway;
/// - a task crashing after the lock's block, in the function that held it: the lock's end leaves
///   nothing out of its place for the crash to write over the shared value (#2516). It
///   segfaulted at the next lock, as the lock's end, written before the loop's body, took the
///   list item out again.
///
/// Each prints what the reference evaluator prints, dev and release and dev checking every proof,
/// on one thread and on four, with nothing left.
#[test]
fn a_list_taken_in_a_locks_own_body_goes_back_on_a_crash_or_a_failure() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    for (name, source, wanted) in [
        (
            "taken_in_a_locks_own_body",
            include_str!("../fixtures/workers/taken_in_a_locks_own_body.fen"),
            include_str!("../fixtures/workers/taken_in_a_locks_own_body.out"),
        ),
        (
            "crashed_while_taken_in_a_locks_own_body",
            include_str!("../fixtures/workers/crashed_while_taken_in_a_locks_own_body.fen"),
            include_str!("../fixtures/workers/crashed_while_taken_in_a_locks_own_body.out"),
        ),
        (
            "failed_after_takes_in_a_locks_own_body",
            include_str!("../fixtures/workers/failed_after_takes_in_a_locks_own_body.fen"),
            include_str!("../fixtures/workers/failed_after_takes_in_a_locks_own_body.out"),
        ),
        (
            "failed_in_a_for_ref_in_a_locks_own_body",
            include_str!("../fixtures/workers/failed_in_a_for_ref_in_a_locks_own_body.fen"),
            include_str!("../fixtures/workers/failed_in_a_for_ref_in_a_locks_own_body.out"),
        ),
        (
            "crashed_after_a_locks_own_body",
            include_str!("../fixtures/workers/crashed_after_a_locks_own_body.fen"),
            include_str!("../fixtures/workers/crashed_after_a_locks_own_body.out"),
        ),
    ] {
        let dir = folder(name)?;
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let (program, executable) = (program.to_string_lossy().into_owned(), dir.join(name));
        let output = executable.to_string_lossy().into_owned();
        let ways = [(&["--llvm"][..], false), (&["--llvm", "--release"][..], false), (&["--llvm"][..], true)];
        for (how, checking) in ways {
            let mut command = crate::executables::fennec_command();
            command.arg("build").args(how).args([program.as_str(), "-o", &output]).env("FENNEC_HOME", &dir);
            if checking {
                command.env("FENNEC_CHECK_PROOFS", "1");
            }
            let built = command.output_before(FENNEC_DEADLINE)?;
            assert!(built.status.success(), "{name} {how:?}: {}", String::from_utf8_lossy(&built.stderr));
            for threads in ["1", "4"] {
                let ran = Command::new(&executable)
                    .env("FENNEC_COUNTS", "1")
                    .env("FENNEC_THREADS", threads)
                    .output_within()?;
                let printed = String::from_utf8_lossy(&ran.stdout).into_owned();
                let errors = String::from_utf8_lossy(&ran.stderr).into_owned();
                assert_eq!(
                    printed, wanted,
                    "{name} {how:?}, checking proofs {checking}, {threads} threads: {errors}"
                );
                assert!(
                    ran.status.success(),
                    "{name} {how:?}, checking proofs {checking}, {threads} threads: {errors}"
                );
                let counts = errors.lines().find(|line| line.starts_with("copies ")).unwrap_or_default();
                assert!(
                    counts.ends_with(" live 0"),
                    "{name} {how:?}, checking proofs {checking}, {threads} threads: {counts}"
                );
            }
        }
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

/// One write to one entry of a `Table`, a dict or a list that a `shared` value holds, under
/// `lock ... as ref`: an item's field, a list inside it, the item whole, and a `Table`'s remove and
/// add. Each is written in the lock's own block and through a `ref self` method, and ends
/// normally, by failing, and by crashing in a task. What's left is what the writes that ended make
/// of a plain value, at 40 entries and at 400.
///
/// And a write costs the same however much the lock holds: two rounds more of every write copy
/// exactly as much at 400 entries as at 40. The lock's log can change a `Table`, a list or a dict
/// it marked where it is, the one item saved, but only when the write asks it for that item. A
/// `Table`'s writes never did, and nothing called from a lock's block did, so each copied the
/// whole `Table` or dict: 4.2 MB for these two rounds at 400 entries, where 15 KB is copied now.
#[test]
fn a_write_under_a_lock_costs_the_same_however_much_the_lock_holds() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("lock_writes_one_item")?;
    let program = dir.join("lock_writes_one_item.fen");
    std::fs::write(&program, include_str!("../fixtures/workers/lock_writes_one_item.fen"))?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("lock_writes_one_item"));
    let output = executable.to_string_lossy().into_owned();
    // The number after a label in what a run says it copied.
    let said = |counts: &str, label: &str| -> u64 {
        counts
            .split_once(label)
            .and_then(|(_, after)| after.split(' ').next())
            .and_then(|number| number.parse().ok())
            .unwrap_or(u64::MAX)
    };
    for how in [&["--llvm"][..], &["--llvm", "--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let mut two_rounds_more = Vec::new();
        for (entries, left) in [("40", "left 8382 228270906"), ("400", "left 84162 617508521")] {
            let mut copied = Vec::new();
            for rounds in ["1", "3"] {
                let ran = Command::new(&executable)
                    .args([entries, rounds])
                    .env("FENNEC_COUNTS", "1")
                    .output_within()?;
                let printed = String::from_utf8_lossy(&ran.stdout).into_owned();
                if rounds == "3" {
                    let wanted = format!("wrong 0 kept 60 failed 60 crashed 60\n{left}\n");
                    assert_eq!(printed, wanted, "{how:?}, {entries} entries");
                } else {
                    let ended = printed.starts_with("wrong 0 kept 20 failed 20 crashed 20\n");
                    assert!(ended, "{how:?}, {entries} entries: {printed}");
                }
                let errors = String::from_utf8_lossy(&ran.stderr).into_owned();
                let counts = errors.lines().find(|line| line.starts_with("copies ")).unwrap_or_default();
                assert!(counts.ends_with(" live 0"), "{how:?}, {entries} entries: {counts}");
                copied.push((said(counts, "copies "), said(counts, "copied_bytes ")));
            }
            let [(first, first_bytes), (third, third_bytes)] = copied[..] else { unreachable!() };
            two_rounds_more.push((third - first, third_bytes - first_bytes));
        }
        assert_eq!(
            two_rounds_more.first(),
            two_rounds_more.last(),
            "{how:?}: what two rounds more copy, and its bytes, at 40 entries and at 400"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Under a lock, a `ref self` method appends to a list held in a value, 300 times and 3,000: in a
/// dict's value, in a list's item, and in a bag the two share at first. Through a list's item
/// nothing is copied, through a dict's value or a shared bag one copy is made, whichever the
/// count, and through a list's item with a second lock taken with the first nothing is copied either.
/// It's built for a heap audit and run under it on 1 and 4 threads: what it prints, nothing live and
/// nothing said.
///
/// Through a list's item every append once copied the whole list, and the lock's log kept each
/// copy to the lock's end: 3,000 copies and 108 MB copied for 3,000 appends, 273 MB resident
/// (#1895). The log noted the item's set again at every append, with an owner of the list it held.
#[test]
fn appends_through_a_lists_item_under_a_lock_copy_nothing_however_many() -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let dir = folder("lock_appends_through_an_item")?;
    let program = dir.join("lock_appends_through_an_item.fen");
    std::fs::write(&program, include_str!("../fixtures/lock_appends_through_an_item.fen"))?;
    let executable = dir.join("lock_appends_through_an_item");
    let built = crate::executables::fennec_command()
        .args(["build", "--llvm"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_AUDIT", "1")
        .env("FENNEC_NO_DAEMON", "1")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    // The number after a label in what a run says it copied.
    let said = |counts: &str, label: &str| -> Option<u64> {
        counts.split_once(label).and_then(|(_, after)| after.split(' ').next()).and_then(|n| n.parse().ok())
    };
    for (way, copies) in
        [("row", 0), ("named", 1), ("shared-row", 1), ("shared-named", 1), ("together-row", 0)]
    {
        let mut bytes = Vec::new();
        for turns in ["300", "3000"] {
            for threads in ["1", "4"] {
                let ran = Command::new(&executable)
                    .args([turns, way])
                    .env("FENNEC_AUDIT", "1")
                    .env("FENNEC_COUNTS", "1")
                    .env("FENNEC_THREADS", threads)
                    .env_remove("FENNEC_AUDIT_SELFTEST")
                    .output_within()?;
                let (printed, errors) =
                    (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
                let how = format!("{way}, {turns} appends, {threads} threads");
                assert_eq!(ran.status.code(), Some(0), "{how}: {printed}{errors}");
                let appended = format!("{}", turns.parse::<u32>().unwrap_or(0) + 1);
                let wanted = if way.ends_with("named") {
                    format!("{appended} 1\n")
                } else {
                    format!("1 {appended}\n")
                };
                assert_eq!(printed, wanted, "{how}");
                let counts = errors.lines().find(|line| line.starts_with("copies ")).unwrap_or_default();
                assert_eq!(said(counts, "copies "), Some(copies), "{how}: {counts}");
                assert!(counts.ends_with(" live 0"), "{how}: {counts}");
                assert!(!errors.contains("heap audit"), "{how}: {errors}");
                bytes.push(said(counts, "copied_bytes "));
            }
        }
        assert!(
            bytes.windows(2).all(|pair| pair[0] == pair[1]),
            "{way}: what it copied, by count: {bytes:?}"
        );
    }
    std::fs::remove_dir_all(&dir)
}

/// Puts, pops and item sets made in place on a `shared` value's dicts and list, straight in the
/// lock's block, then a failure: the dicts and the list are as they were, keys in the same order. So
/// they are after a dict grown past its room, which copies it once the changes in place are made.
#[test]
fn changes_in_place_under_a_lock_are_undone_exactly() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "lock_undo_in_place",
        include_str!("../fixtures/lock_undo_in_place.fen"),
        include_str!("../fixtures/lock_undo_in_place.out"),
    )
}

/// Plain words a lock saves, past the room its buffer starts with, written once or in a loop, go
/// back on a failure and stay at an end: saved by native code itself while there's room, and by the
/// runtime once it's full.
#[test]
fn plain_words_a_lock_saves_go_back_on_a_failure_however_many() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "lock_plain_saves",
        include_str!("../fixtures/lock_plain_saves.fen"),
        "10 24500 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 False\n",
    )
}

/// Values taken out of a dict or a list stay out across a lock and go back after it, with a lock
/// that fails among them: built checking proofs, a lock's end and a failure's rollback check only
/// what's taken out of the lock's own value, and both programs print what they do built plainly
/// (#2516). A check of every value out stopped both, though nothing was wrong.
#[test]
fn values_out_of_a_dict_or_a_list_across_a_lock_are_not_the_lock_s_to_check() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    for how in [&["--llvm"][..], &["--llvm", "--release"][..]] {
        let dir = folder("lock_values_out")?;
        let (program, executable) = (dir.join("values_out.fen"), dir.join("values_out"));
        std::fs::write(&program, include_str!("../fixtures/workers/lock_with_values_out_around_it.fen"))?;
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
            include_str!("../fixtures/workers/lock_with_values_out_around_it.out"),
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// Locks taken alone begin and end in native code, with no log; two taken together, a save the
/// runtime sees, a failure and a crash in a launched task each make the log first. Whatever the
/// mix, what came before a lock that failed or crashed goes back exactly, and the rest is kept.
/// Built checking proofs, which stop at a lock's end that no begin came before.
#[test]
fn locks_begun_without_the_runtime_put_back_exactly_whatever_comes_inside() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    for how in [&["--llvm"][..], &["--llvm", "--release"][..]] {
        let dir = folder("lock_begun_inline")?;
        let (program, executable) = (dir.join("inline.fen"), dir.join("inline"));
        std::fs::write(&program, include_str!("../fixtures/workers/lock_begun_inline.fen"))?;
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
            include_str!("../fixtures/workers/lock_begun_inline.out"),
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// A put after a lookup of the same key under a lock writes where the lookup found it, unless what
/// came between grew the dict, popped the key or put another: each kept, and each put back by a
/// failure.
#[test]
fn a_put_after_a_lookup_under_a_lock_is_right_whatever_came_between() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("lock_found_entry", include_str!("../fixtures/lock_found_entry.fen"))
}

/// A dict put under a lock where the lookup found the key, with the dict and the struct holding it
/// alone, is written in place, its old value saved: a failure, and a crash in a task of its own,
/// put the value back exactly, as does a failure after the same lock grows the dict by the old path.
/// A dict held a second time, or a key not there yet, takes the old path. Built checking proofs, so
/// a wrong "alone" would stop at the put.
#[test]
fn a_found_put_under_a_lock_is_written_in_place_and_put_back() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    for how in [&["--llvm"][..], &["--llvm", "--release"][..]] {
        let dir = folder("lock_put_in_place")?;
        let (program, executable) = (dir.join("put.fen"), dir.join("put"));
        std::fs::write(&program, include_str!("../fixtures/lock_put_in_place.fen"))?;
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
            "put back 1 {1: 11, 2: 20}\nput back 3 {1: 11, 2: 20, 3: 1}\nput back 1 True\nput back 1 True\n\
             held twice 3 {1: 11, 2: 21, 3: 1}\n\
             crashed {1: 11, 2: 21, 3: 1}\n{1: 11, 2: 21, 3: 1}\n",
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// What's changed in place stays right when it's read while changing, and when something still holds
/// the list as it was.
#[test]
fn a_list_changed_in_a_shared_value_is_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("shared_places", include_str!("../fixtures/shared_places.fen"))
}

#[test]
fn appending_to_a_field_of_a_local_lists_item_copies_only_what_is_shared() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "local_item_field_appends",
        r"struct Unit:
    tags: list[int]
    hp: int

struct Box:
    items: list[int]
    next: list[Box]

def grow(ref units: list[Unit], by: int):
    for at in range(len(units)):
        units[at].tags.append(by)

def main(stdout: Stdout):
    mut units = [Unit([1, 2, 3], 0), Unit([4], 1)]
    # A copy of the list, of an item, and of the field, each kept apart from what comes after.
    snapshot = units
    shared = units
    item = units[0]
    tags = units[0].tags
    units[0].tags.append(10)
    stdout.print(units, snapshot, shared, item, tags)
    units[-1].tags.append(11)
    stdout.print(units, snapshot, shared, item, tags)
    # An argument read from the same place, and from another item.
    units[0].tags.append(len(units[0].tags))
    units[0].tags.append(units[1].tags[0])
    stdout.print(units)
    # An index that changes between the read and the write isn't this at all.
    mut at = 0
    units[at].tags.append(at)
    at = 1
    units[at].tags.append(at)
    stdout.print(units)
    grow(ref units, 5)
    stdout.print(units, snapshot)
    # A caller's copy stays as it was.
    mut mine = units
    kept = mine
    grow(ref mine, 6)
    stdout.print(mine[0].tags, kept[0].tags)
    # Items that are blocks of their own.
    mut boxes = [Box([1], []), Box([2], [])]
    other = boxes[0]
    boxes[0].items.append(3)
    stdout.print(boxes, other)
    # Outside the list's length, it fails as it should.
    units[9].tags.append(1)
    stdout.print(units)
",
    )?;
    let counts = counts_of(
        "local_item_field_counts",
        "struct Unit:\n    tags: list[int]\n    hp: int\n\ndef main(stdout: Stdout):\n    mut units = [Unit([1, 2, 3], 0), Unit([1, 2, 3], 1)]\n    for round in range(1000):\n        for at in range(len(units)):\n            units[at].tags.append(round)\n    stdout.print(len(units[0].tags))\n",
    )?;
    assert!(counts.starts_with("copies 0 "), "{counts}");
    Ok(())
}

/// A local `ref` inside `lock ... as ref held:` reads and writes the locked value, `slot = slot * 2`
/// and `x = slot + 1` as well as `+=`, and a failure leaving the lock undoes what was changed
/// through it, as it undoes a write made directly.
#[test]
fn a_local_ref_in_a_lock_reads_and_is_rolled_back() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "local_ref_in_lock",
        LOCAL_REF_IN_LOCK,
        "Bag(items=[2, 2], counts={})\n5\nfailed: stop\nBag(items=[4, 2], counts={})\n",
    )
}

const LOCAL_REF_IN_LOCK: &str = r#"error Nope:
    why: str

struct Bag:
    items: list[int]
    counts: dict[str, int]

def changed(box: shared Bag):
    lock box as ref held:
        ref slot = held.items[0]
        slot = slot * 2

def read_after(box: shared Bag) -> int:
    lock box as ref held:
        ref items = held.items
        items[0] = items[1] * 2
        ref slot = held.items[0]
        x = slot + 1
        return x

def undone(box: shared Bag) fails Nope:
    lock box as ref held:
        ref slot = held.items[1]
        slot = slot * 10
        ref items = held.items
        items.append(9)
        fail Nope("stop")

def main(stdout: Stdout):
    shared b = Bag(items=[1, 2], counts=dict[str, int]())
    changed(b)
    lock b as held:
        stdout.print(held)
    stdout.print(read_after(b))
    undone(b) except why:
        stdout.print("failed:", why.why)
    lock b as held:
        stdout.print(held)
"#;

/// A failure inside a `lock` in a `with` block or a `ref` case rolls back what the lock's body
/// changed, as a failure leaving a lock does anywhere: by `fail`, by a `?` on its own line, and in a
/// `ref` case, whose change to its part is still put back, a source's own among them. Before, the
/// block held the failure and left the lock by `break`, which kept the changes. A `lock` in a block
/// whose `with` is written in only in a later round builds too: before, the `lock` lowered in the
/// first round seemed a `with` still to write in, forever. The oracle prints the same, debug and
/// release.
#[test]
fn a_failure_inside_a_lock_in_a_with_rolls_the_lock_back() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "lock_in_a_with_rolls_back",
        LOCK_IN_A_WITH_ROLLS_BACK,
        "failed fail\nOops(code=1)\nfailed try\nOops(code=2)\nOops(code=3)\n10 Bag.Full(count=6)\n",
    )?;
    // A `ref` case in a source's body, lowered a round after its lock was, the lock already written
    // as the lowering writes one.
    prints_built_checking_proofs_too(
        "lock_in_a_source_s_case_rolls_back",
        LOCK_IN_A_SOURCE_S_CASE,
        "Oops(code=4)\n10\n",
    )?;
    prints_in_both_builds("lock_in_a_later_with", LOCK_IN_A_LATER_WITH, "1 2\n1\n")
}

const LOCK_IN_A_LATER_WITH: &str = r"struct Counter:
    total: int

def other() -> with int:
    lend 1

def inner() -> with int:
    with other() as one:
        lend one

def outer() -> with int:
    lend 2

def main(stdout: Stdout):
    shared counter = Counter(total=0)
    with outer() as two:
        with inner() as one:
            stdout.print(one, two)
        lock counter as ref held:
            held.total += 1
    lock counter as now:
        stdout.print(now.total)
";

const LOCK_IN_A_SOURCE_S_CASE: &str = r#"error Oops:
    code: int

struct Counter:
    total: int

enum Kind:
    Slider(value: int)
    Empty

def opened(ref kind: Kind, counter: shared Counter) -> with int fails Oops:
    match kind:
        case .Slider(ref value):
            lock counter as ref held:
                held.total += 1
                fail Oops(code=value)
        case _:
            pass
    lend 1

def run(ref kind: Kind, counter: shared Counter, stdout: Stdout) fails Oops:
    with opened(ref kind, counter)? as got:
        stdout.print("in the block", got)

def main(stdout: Stdout):
    shared counter = Counter(total=10)
    mut kind = Kind.Slider(value=4)
    run(ref kind, counter, stdout) except why:
        stdout.print(why)
    lock counter as now:
        stdout.print(now.total)
"#;

const LOCK_IN_A_WITH_ROLLS_BACK: &str = r#"error Oops:
    code: int

struct Counter:
    total: int

struct Door:
    name: str

enum Bag:
    Full(count: int)
    Empty

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door except:
        stdout.print("failed", name)
    stdout.print("closed", name)

def risky(code: int) -> int fails Oops:
    if code > 0:
        fail Oops(code=code)
    return code

def failing(counter: shared Counter, stdout: Stdout) fails Oops:
    with opened("fail", stdout) as door:
        lock counter as ref held:
            held.total += 1
            fail Oops(code=1)

def trying(counter: shared Counter, stdout: Stdout) fails Oops:
    with opened("try", stdout) as door:
        lock counter as ref held:
            held.total += 100
            _ = risky(2)?

def in_a_case(ref bag: Bag, counter: shared Counter) fails Oops:
    match bag:
        case .Full(ref count):
            count += 1
            lock counter as ref held:
                held.total += 1000
                fail Oops(code=3)
        case _:
            pass

def main(stdout: Stdout):
    shared counter = Counter(total=10)
    failing(counter, stdout) except why:
        stdout.print(why)
    trying(counter, stdout) except why:
        stdout.print(why)
    mut bag = Bag.Full(count=5)
    in_a_case(ref bag, counter) except why:
        stdout.print(why)
    lock counter as now:
        stdout.print(now.total, bag)
"#;

/// An optional string crosses a `shared` value's lock as what it is. `None`'s header is all zero,
/// which reads as a block at no address, and that was made a text on the way across: a `None` put
/// in a `shared list[str?]` read back as the empty string, by a task or by the same thread. Here
/// `None`, the empty string, a short string and one in a block each go in and come out the same,
/// in a list of them and inside a tuple.
#[test]
fn an_optional_string_that_is_none_crosses_a_lock_as_none() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds("none_text_crosses", NONE_TEXT_CROSSES, NONE_TEXT_CROSSES_PRINTS)?;
    assert!(counts_of("none_text_crosses_counts", NONE_TEXT_CROSSES)?.ends_with(" live 0"));
    Ok(())
}

const NONE_TEXT_CROSSES: &str = r#"# An optional string crosses a `shared` value's lock as what it is: `None` stays `None`, and the
# empty string stays the empty string, in a list of them and inside a tuple, written by a task
# and by the thread that reads them.

def put(out: shared list[(int, str?)], pair: (int, str?)):
    lock out as ref held:
        held.append(pair)
    return

def put_one(out: shared list[str?], one: str?):
    lock out as ref held:
        held.append(one)
    return

def main(stdout: Stdout, args: Args):
    # No arguments are given, so `nothing` is `None`, but the compiler can't know it.
    nothing: str? = None if len(args) < 5 else "given"
    texts: list[str?] = [nothing, "", "short", "a text long enough for a block of its own"]
    shared out = list[(int, str?)]()
    shared ones = list[str?]()
    for at in range(len(texts)):
        one = texts[at]
        pair = (at, one)
        with launch(() => put(out, pair)):
            pass
        with launch(() => put_one(ones, one)):
            pass
        put(out, pair)
        put_one(ones, one)
    lock ones as held:
        stdout.print(held)
        stdout.print(held[0] == None, held[1] == None, held[2] == "", held[3] == "", held[2] == None)
        stdout.print([held[at * 2] == texts[at] and held[at * 2 + 1] == texts[at] for at in range(len(texts))])
    lock out as held:
        stdout.print(held)
        stdout.print(held[0][1] == None, held[2][1] == "", held[2][1] == None, held[1] == (0, nothing))
    return
"#;

const NONE_TEXT_CROSSES_PRINTS: &str = r#"[None, None, "", "", "short", "short", "a text long enough for a block of its own", "a text long enough for a block of its own"]
True True True True False
[True, True, True, True]
[(0, None), (0, None), (1, ""), (1, ""), (2, "short"), (2, "short"), (3, "a text long enough for a block of its own"), (3, "a text long enough for a block of its own")]
True True False True
"#;

/// A struct held in place compares, orders as a tuple and crosses a lock whatever its fields hold, as
/// it would boxed: here a `u64` and an `f32` beside a text, which `==` refused in place while the
/// same struct boxed, with a `dict` beside them, compared fine. A `u64` orders unsigned.
#[test]
fn a_struct_in_place_compares_and_crosses_a_lock_whatever_its_fields_hold() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "in_place_any_field",
        IN_PLACE_ANY_FIELD,
        "True False True\nTrue False True\nPart(big=6, small=6.0, name=\"a name long enough for a block 6\") True 3\n",
    )?;
    assert!(counts_of("in_place_any_field_counts", IN_PLACE_ANY_FIELD)?.ends_with(" live 0"));
    Ok(())
}

const IN_PLACE_ANY_FIELD: &str = r#"struct Part:
    big: u64
    small: f32
    name: str


def make(n: int) -> Part:
    return Part(big=u64(n), small=f32(n), name=f"a name long enough for a block {n}")

def main(stdout: Stdout):
    noise = [make(n + 100) for n in range(3)]
    stdout.print(make(1) == make(1), make(1) == make(2), make(1) != make(2))
    stdout.print((u64(1), "a") < (u64(2), "a"), (u64(2) * u64(1 << 62), "b") < (u64(1), "b"), (u64(3), "c") <= (u64(3), "c"))
    shared store = [make(5)]
    lock store as ref held:
        held.append(make(6))
    mut taken = make(0)
    lock store as held:
        taken = held[1]
    stdout.print(taken, taken == make(6), len(noise))
    return
"#;

/// `sort`, `reverse` and `swap` move a list's in-place items where they lie, each keeping what it
/// holds, and a dict's set writes a value held in place into its entry's own block: what each
/// prints, a list shared before it's turned round keeping its order, and the blocks made,
/// one copy for that shared list and none for a sort, are as pinned, with nothing left held.
/// The comprehension whose item is `… if … else None` is made with room for every turn, since
/// every turn appends past the two ways joining.
#[test]
fn moving_in_place_items_about_counts_nothing_and_copies_only_what_is_shared() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("moved_in_place", MOVED_IN_PLACE, MOVED_IN_PLACE_PRINTS)?;
    assert_eq!(
        counts_of("moved_in_place_counts", MOVED_IN_PLACE)?,
        "copies 1 copied_bytes 672 largest_copy 672 allocations 110 allocated_bytes 11720 live 0"
    );
    Ok(())
}

const MOVED_IN_PLACE: &str = r#"enum Outcome:
    Good(value: int)
    Bad(reason: str)

struct Inner:
    label: str
    weights: list[int]

struct Item:
    id: int
    name: str
    inner: Inner
    state: Outcome

def make(n: int) -> Item:
    state = Outcome.Good(value=n) if n % 3 == 0 else Outcome.Bad(reason=f"a reason long enough for a block {n}")
    return Item(id=n, name=f"a name long enough for a block {n}", inner=Inner(label=f"a label long enough for a block {n}", weights=[n, n * 2]), state=state)

def main(stdout: Stdout):
    mut items = [make(n) for n in range(7)]
    noise = [make(n + 100) for n in range(3)]
    items.reverse()
    items.swap(0, -1)
    kept = items
    items.reverse()
    stdout.print([item.id for item in items], [item.id for item in kept])
    items.sort(key=item => item.name)
    stdout.print([item.id for item in items])
    items.sort(key=item => (item.id % 2, -item.id))
    stdout.print([item.id for item in items], items[0] == make(5), items[6])
    mut pairs = [(n % 3, f"a text long enough for a block {n}") for n in range(5)]
    pairs.sort()
    pairs.reverse()
    stdout.print(pairs[0], pairs[4])
    mut by_key = dict[int, Item]()
    for round in range(3):
        for n in range(3):
            mut item = make(n + round * 10)
            item.inner.weights.append(round)
            by_key[n] = item
    held = by_key[1]
    by_key[1] = make(77)
    stdout.print(held.inner, by_key[1].id, by_key[2].inner.weights)
    mut maybes: list[Inner?] = [Inner(label=f"a label long enough for a block {n}", weights=[n]) if n % 2 == 0 else None for n in range(5)]
    maybes.reverse()
    maybes.swap(0, 1)
    stdout.print(maybes[1], maybes[0], len(noise))
    return
"#;

const MOVED_IN_PLACE_PRINTS: &str = r#"[6, 1, 2, 3, 4, 5, 0] [0, 5, 4, 3, 2, 1, 6]
[0, 1, 2, 3, 4, 5, 6]
[6, 4, 2, 0, 5, 3, 1] False Item(id=1, name="a name long enough for a block 1", inner=Inner(label="a label long enough for a block 1", weights=[1, 2]), state=Outcome.Bad(reason="a reason long enough for a block 1"))
(2, "a text long enough for a block 2") (0, "a text long enough for a block 0")
Inner(label="a label long enough for a block 21", weights=[21, 42, 2]) 77 [22, 44, 2]
Inner(label="a label long enough for a block 4", weights=[4]) None 3
"#;

/// Every name for a `shared` value sees it change, however it was reached, and what's plain
/// around it stays a copy.
const SHARED_NAMES: &str = "\
struct Log:
    lines = list[str]()
    count = 0
    note = \"\"

    def add(ref self, line: str):
        self.lines.append(line)
        self.count += 1
        self.note = line + \" was last\"

    def seen(self) -> int:
        return len(self.lines)

struct Holder:
    log: shared Log
    tag = 0

def add_through(log: shared Log, line: str):
    lock log as ref held:
        held.add(line)

def seen(log: shared Log) -> int:
    lock log as held:
        return held.seen()

def changed(holder: Holder) -> Holder:
    mut mine = holder
    mine.tag += 1
    add_through(mine.log, \"from a copy\")
    return mine

def main(stdout: Stdout):
    shared first = Log()
    second = first
    add_through(first, \"one\")
    add_through(second, \"two\")
    add_through(second, \"three\")
    mut count = 0
    mut note = \"\"
    lock first as log:
        count = log.count
        note = log.note
    stdout.print(seen(first), seen(second), count, note)
    holder = Holder(log=first)
    after = changed(holder)
    stdout.print(holder.tag, after.tag, seen(holder.log), seen(after.log), seen(first))
    shared other = Log()
    logs = [first, other, first]
    add_through(logs[0], \"through a list\")
    copied = logs
    add_through(copied[2], \"through a copied list\")
    stdout.print(seen(first), seen(logs[1]), seen(copied[0]))
    for log in logs:
        add_through(log, \"in a loop\")
    stdout.print(seen(first), seen(logs[1]))
    mut inside = 0
    lock first, logs[1] as ref a, b:
        a.count = 100
        a.lines.append(\"inside with\")
        inside = b.count
    lock first as log:
        stdout.print(inside, log.count, log.lines)
        stdout.print([log.count], f\"{holder.tag}\")
    lock logs[1] as log:
        stdout.print(log)
";

/// Two `shared` values in one `lock`, each changed through its own name.
const TWO_CELLS: &str = r"struct Account:
    total = 0

    def add(ref self, amount: int):
        self.total += amount

def transfer(source: shared Account, target: shared Account, amount: int) -> bool:
    lock source, target as ref x, ref y:
        if x.total < amount: return False
        x.total -= amount
        y.add(amount)
    return True

def main(stdout: Stdout):
    shared two = Account(total=10)
    shared three = Account(total=20)
    moved = transfer(two, target=three, amount=4)
    lock two, three as x, y:
        stdout.print(moved, x.total, y.total)
    moved_back = transfer(three, target=two, amount=40)
    lock two, three as x, y:
        stdout.print(moved_back, x.total, y.total)
";

/// Each way a `lock` can come to take one value twice, all after printing something.
const TAKEN_TWICE: [(&str, &str); 3] = [
    ("named", "    other = one\n    lock one, other as ref x, y:\n        x.total = y.total + 1\n"),
    ("passed", "    both(one, b=one)\n"),
    ("held", "    lock Holder(box=one).box, one as ref x, y:\n        x.total = y.total + 1\n"),
];

const TAKING: &str = r#"struct Account:
    total = 0

struct Holder:
    box: shared Account

def both(a: shared Account, b: shared Account):
    lock a, b as ref x, ref y:
        x.total = y.total + 1

def main(stdout: Stdout):
    shared one = Account(total=10)
    shared two = Account(total=20)
    lock one, two as ref x, y:
        x.total = y.total + 1
    lock one as x:
        stdout.print("before", x.total)
"#;

/// The last way a function could take a lock its caller holds past what the checker saw: a
/// closure that takes it, passed to a call. The checker follows it now, so the program is refused
/// where it's built; the runtime's check, which ends a program that takes a held lock, stays as
/// the backstop.
const TAKEN_AGAIN: [(&str, &str); 1] = [(
    "closure_passed",
    "    reader = () => through_holder(holder)\n    lock one as ref x:\n        x.total = called(reader)\n",
)];

const LOCK_HELD: &str = r#"struct Box:
    total = 1
    items = [1, 2, 3]

struct Holder:
    box: shared Box

def through_holder(holder: Holder) -> int:
    lock holder.box as held:
        return held.total

def called(read: () -> int) -> int:
    return read()

def main(stdout: Stdout):
    shared one = Box()
    holder = Holder(box=one)
    stdout.print("before", through_holder(holder))
"#;

/// A lock this thread holds, taken again through a closure passed to a call, is refused where the
/// program's built: the closure is followed to the lock it takes. It once built, and ended the
/// program where it ran, as it would wait forever otherwise.
#[test]
fn taking_a_lock_already_held_through_a_closure_is_refused_where_its_built() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("taken-again")?;
    let path = |file: &Path| file.display().to_string();
    for (name, shape) in TAKEN_AGAIN {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, format!("{LOCK_HELD}{shape}    stdout.print(\"not here\")\n"))?;
        let executable = dir.join(name);
        let built = fennec(&["build", "--llvm", &path(&program), "-o", &path(&executable)], &dir)?;
        let said = String::from_utf8_lossy(&built.stderr);
        assert!(!built.status.success(), "{name} built");
        assert!(
            said.contains("`called` calls `read` while `x` is locked, and this takes `holder.box`'s lock"),
            "{name}: {said}"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A comprehension replacing a list in a cell changes it where it is, as nothing else can read
/// the list while the lock's held.
#[test]
fn a_comprehension_replacing_a_list_in_a_cell_makes_no_second_list() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "cell_list_replaced",
        "struct Box:\n    items = [1, 2, 3]\n\n    def doubled(ref self):\n        self.items = [n * 2 for n in self.items]\n\n\
         def main(stdout: Stdout):\n    shared one = Box()\n    lock one as ref x:\n        x.doubled()\n    \
         lock one as ref x:\n        x.items = [n + 1 for n in x.items]\n    lock one as x:\n        stdout.print(x.items)\n",
    )
}

#[test]
fn two_values_in_a_lock_each_change_through_their_own_name() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("two_cells", TWO_CELLS)
}

/// One value named twice in one `lock`, by the same name, which the checker sees, is refused before
/// it's built (#2230).
const SPELLED_TWICE: [(&str, &str); 2] = [
    ("spelled", "    lock one, one as ref x, ref y:\n        x.total = y.total + 1\n"),
    (
        "reading",
        "    mut seen = 0\n    lock one, one as x, y:\n        seen = x.total + y.total\n    stdout.print(seen)\n",
    ),
];

/// One value taken twice ends the program, after what it printed, however it came about where the
/// checker can't see it's one value; where it can, by the same name, it's refused before it's built.
#[test]
fn a_lock_taking_one_value_twice_ends_the_program() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("taken-twice")?;
    let path = |file: &Path| file.display().to_string();
    for (name, shape) in SPELLED_TWICE {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, format!("{TAKING}{shape}    stdout.print(\"not here\")\n"))?;
        let built = fennec(&["build", "--llvm", &path(&program), "-o", &path(&dir.join(name))], &dir)?;
        let said = String::from_utf8_lossy(&built.stderr);
        assert!(!built.status.success(), "{name}: built");
        assert!(
            said.contains("this `lock` takes `one` twice, but it's one `shared` value"),
            "{name}: {said}"
        );
    }
    for (name, shape) in TAKEN_TWICE {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, format!("{TAKING}{shape}    stdout.print(\"not here\")\n"))?;
        let executable = dir.join(name);
        let built = fennec(&["build", "--llvm", &path(&program), "-o", &path(&executable)], &dir)?;
        assert!(built.status.success(), "{name}: {}", String::from_utf8_lossy(&built.stderr));
        let ran = outcome(&Command::new(&executable).output_within()?);
        let pinned_outcome = pinned_outcome_of(&program, &format!("taken_twice_{name}"))?;
        assert_eq!(apart_from(&dir, ran.clone()), pinned_outcome, "{name}");
        assert_eq!(ran.2, Some(1), "{name}");
        assert_eq!(ran.0, "before 21\n", "{name}");
        assert!(ran.1.contains("takes the same `shared` value twice"), "{name}: {}", ran.1);
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn walking_a_map_in_a_cell_while_another_name_changes_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("shared_map_walked", include_str!("../fixtures/shared_map_walked.fen"))
}

/// `==` on `shared` values, alone and inside other values: a struct, a list, `in`, `index`, an
/// enum's case and an optional. They're equal when what they hold is, as decided on 2026-11-14.
/// Until then they were the same only if they were one value, which is what this pinned.
const SHARED_SAME: &str = "struct Account:
    total = 0

struct Holder:
    account: shared Account
    n: int

enum Either:
    One(account: shared Account)
    Nothing

def main(stdout: Stdout):
    shared a = Account(total=1)
    b = a
    shared c = Account(total=1)
    stdout.print(a == a, a == b, a == c, a != a, a != c)
    stdout.print(Holder(a, 1) == Holder(b, 1), Holder(a, 1) == Holder(c, 1))
    stdout.print([a] == [b], [a] == [c], a in [c], a in [b], [a, c].index(c))
    stdout.print(Either.One(a) == .One(b), Either.One(a) == .One(c))
    maybe: (shared Account)? = a
    stdout.print(maybe == b, maybe == c)
    lock b as ref held:
        held.total = 2
    stdout.print(a == b, a == c)
";

#[test]
fn shared_values_inside_other_values_are_equal_when_what_they_hold_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    // What the reference evaluator prints for it too.
    let (printed, ..) = pinned_outcome("shared_same_said", SHARED_SAME)?;
    let wanted =
        "True True True False False\nTrue True\nTrue True True True 0\nTrue True\nTrue True\nTrue False\n";
    assert_eq!(printed, wanted);
    same_as_expected_in_both_builds("shared_same", SHARED_SAME)?;
    // A type's own `def ==` still decides, wherever it's written.
    let own = "\
struct Account:
    total = 0

    def ==(self, other: Account) -> bool:
        return self.total > 100

def main(stdout: Stdout):
    shared a = Account(total=1)
    shared c = Account(total=200)
    stdout.print(a == a, a == c, c == a, c == c, a != c, c != a)
";
    same_as_expected_in_both_builds("shared_own_same", own)
}

#[test]
fn every_name_for_a_shared_value_sees_it_change() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("shared-names")?;
    let program = dir.join("program.fen");
    std::fs::write(&program, SHARED_NAMES)?;
    let executable = dir.join("program");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", "--llvm", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    let pinned_outcome = pinned_outcome_of(&program, "shared_names")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(apart_from(&dir, outcome(&ran)), pinned_outcome);
    Ok(())
}

/// `shared T` on a plain struct and a list, kept in a dict and a struct's fields, and reached only
/// in a `lock`: two locked together for a transfer, one locked to read. It builds natively.
#[test]
fn shared_values_reached_in_locks_build_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("shared_locks", SHARED_LOCKS)
}

/// A `lock ... as ref` block's changes are saved for a crash to put back, and kept when it ends
/// normally: an int, a string and a list changed, two values locked together, a `return` from
/// inside, and appends in a loop. What's printed after is as pinned.
#[test]
fn changes_in_a_lock_to_write_are_kept_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "lock_saves",
        r#"struct Account:
    owner: str
    log: list[int]
    balance = 0

def pay(account: shared Account, amount: int, name: str):
    lock account as ref payer:
        payer.balance -= amount
        payer.owner = name
        payer.log.append(amount)

def swap(a: shared Account, b: shared Account) -> bool:
    lock a, b as ref first, ref second:
        if first.balance == second.balance:
            return False
        held = first.owner
        first.owner = second.owner
        second.owner = held
    return True

def fill(account: shared Account, count: int):
    lock account as ref held:
        for n in range(count):
            held.log.append(n)
            held.balance += n

def main(stdout: Stdout):
    shared ana = Account(owner="ana", log=[], balance=10)
    shared bo = Account(owner="a name long enough to live in a block", log=[1])
    pay(ana, amount=4, name="bo")
    stdout.print(swap(ana, b=bo))
    fill(bo, count=100)
    lock ana, bo as first, second:
        stdout.print(first.balance, first.owner, first.log)
        stdout.print(second.balance, second.owner, len(second.log))
"#,
    )
}

const SHARED_LOCKS: &str = "struct Account:
    owner: str
    balance = 0

struct Bank:
    accounts: dict[str, shared Account]
    audit: shared list[str]

def transfer(bank: Bank, from_id: str, to_id: str, amount: int) -> bool:
    source = bank.accounts[from_id]
    target = bank.accounts[to_id]
    lock source, target as ref payer, ref payee:
        if payer.balance < amount:
            return False
        payer.balance -= amount
        payee.balance += amount
    lock bank.audit as ref log:
        log.append(f\"{from_id} -> {to_id}: {amount}\")
    return True

def balance(account: shared Account) -> int:
    lock account as current:
        return current.balance

def main(stdout: Stdout):
    shared ana = Account(owner=\"ana\", balance=10)
    shared bo = Account(owner=\"bo\")
    shared log = list[str]()
    bank = Bank(accounts={\"ana\": ana, \"bo\": bo}, audit=log)
    stdout.print(transfer(bank, from_id=\"ana\", to_id=\"bo\", amount=4), transfer(bank, from_id=\"bo\", to_id=\"ana\", amount=9))
    stdout.print(balance(ana), balance(bo))
    lock log as lines:
        stdout.print(lines)
";

/// A function that takes a `shared` value and isn't called stays in the build when a local in
/// `main` has its name, and so does the declaration its `shared Point` means, which nothing
/// names: the program builds, rather than failing to check once trimmed.
#[test]
fn a_local_named_like_a_locking_function_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "local_named_like_locking",
        r"struct Point:
    x: int

def change(box: shared Point, by: int):
    lock box as ref held:
        held.x += by

def main(stdout: Stdout):
    for change in [1, 2]:
        stdout.print(change)
",
        "1\n2\n",
    )
}

/// A `shared` value of a program's own type named like a standard library type, as `Log` is, is
/// locked in a function of its own. A `ref self` method called under a write lock in a loop
/// changes the cell where it is, which copies nothing for the handle.
#[test]
fn a_lock_on_a_type_named_like_stds_and_in_a_loop_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "lock_named_like_std",
        "struct Log:
    count = 0

    def bump(ref self):
        self.count += 1

def bumped(log: shared Log, times: int):
    for _ in range(times):
        lock log as ref held:
            held.bump()

def length(log: shared Log) -> int:
    lock log as held:
        return held.count

def main(stdout: Stdout):
    shared log = Log()
    bumped(log, times=3)
    stdout.print(length(log))
",
    )?;
    assert_eq!(printed, "3\n");
    Ok(())
}

/// A `with` source that declares a `shared` value and takes its `lock` is written in with both,
/// once or twice in one function, and so is one with a `for ref` loop or a loop over `items()`: what's lowered later in the round a copy is written in finds the
/// copy's `shared` value at its own spans. Before the copies' spans were kept apart, the copy's
/// `lock` was lowered and its `shared` value wasn't.
#[test]
fn a_source_holding_a_shared_value_is_written_in_with_its_lock() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("source_shared_lock", SOURCE_SHARED_LOCK, "1\n1 1\n")?;
    // A `for ref` and a `for key, ref value in x.items()` in a source written in twice, which are
    // lowered in the round each copy is written in, at its own spans.
    prints_in_both_builds(
        "source_ref_items",
        SOURCE_REF_ITEMS,
        "2 [2, 4]\n1 [10]\n2 {\"a\": 2, \"bb\": 4}\n1 {\"ccc\": 3}\n",
    )
}

const SOURCE_REF_ITEMS: &str = r#"def doubled(ref items: list[int]) -> with int:
    for ref item in items:
        item *= 2
    lend len(items)

def bumped(ref counts: dict[str, int]) -> with int:
    for key, ref value in counts.items():
        value += len(key)
    lend len(counts)

def run(stdout: Stdout):
    mut items = [1, 2]
    mut more = [5]
    with doubled(ref items) as got:
        stdout.print(got, items)
    with doubled(ref more) as got:
        stdout.print(got, more)
    mut counts = {"a": 1, "bb": 2}
    mut others = {"ccc": 0}
    with bumped(ref counts) as got:
        stdout.print(got, counts)
    with bumped(ref others) as got:
        stdout.print(got, others)

def main(stdout: Stdout):
    run(stdout)
"#;

const SOURCE_SHARED_LOCK: &str = r"struct Tally:
    count: int

def tallied() -> with int:
    shared tally = Tally(count=0)
    lock tally as ref held:
        held.count += 1
    mut seen = 0
    lock tally as now:
        seen = now.count
    lend seen

def twice(stdout: Stdout):
    mut first = 0
    with tallied() as got:
        first = got
    with tallied() as got:
        stdout.print(first, got)

def main(stdout: Stdout):
    with tallied() as got:
        stdout.print(got)
    twice(stdout)
";

/// A list or dict that starts as a shared empty constant, as json's reader and writer start
/// theirs, is made anew the first time it's written, with nothing copied and no copy counted, and
/// the constant stays empty. Each write counted a copy of nothing, 2,537 in `api_handler`.
#[test]
fn a_shared_empty_list_or_dict_written_once_copies_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "NO_ITEMS = list[int]()\nNO_TAGS = dict[str, int]()\n\nstruct Holder:\n    items = NO_ITEMS\n    tags = NO_TAGS\n\ndef main(stdout: Stdout):\n    mut total = 0\n    for i in range(50):\n        mut holder = Holder()\n        holder.items.append(i)\n        holder.tags[\"a\"] = i\n        total += len(holder.items) + len(holder.tags) + holder.items[0]\n    stdout.print(total, len(NO_ITEMS), len(NO_TAGS))\n    return\n";
    let dir = folder("shared_empty_written")?;
    std::fs::write(dir.join("shared_empty_written.fen"), source)?;
    for how in [&["--llvm"][..], &["--llvm", "--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "shared_empty_written", how)?;
        assert_eq!(printed, "1325 0 0\n", "{how:?}");
        assert_eq!(count(&counts, "copies"), Some(0), "{how:?}: {counts}");
        assert!(counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A failure leaving `lock ... as ref`, by `fail` or `?`, puts back everything the block changed,
/// as a crash does: one value, or all those locked together, and on `parallel`'s threads too. What
/// the failure says keeps what the block saw. A local changed in the block keeps its change, and
/// `return` and `break` are ordinary ways out, which keep the block's changes.
#[test]
fn a_failure_out_of_a_lock_puts_back_what_it_changed() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("lock_failure_rollback")?;
    let program = dir.join("rollback.fen");
    std::fs::write(&program, include_str!("../fixtures/lock_failure_rollback.fen"))?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("rollback"));
    let output = output.to_string_lossy().into_owned();
    let after_spending = "Account(balance=7, name=\"ann spent\", log=[\"start\", \"spent\"])";
    let after_leaving = "Account(balance=109, name=\"ann spent\", log=[\"start\", \"spent\"])";
    let wanted = format!(
        "1\n{after_spending}\nNope(why=\"ann spent spent is short\")\n{after_spending}\n\
         Nope(why=\"both undone\")\n{after_spending}\nAccount(balance=20, name=\"bob\", log=[])\n\
         107 1\n{after_leaving}\n114\n{after_leaving}\n-16\n{after_leaving}\n"
    );
    for how in [&["--llvm"][..], &["--llvm", "--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&output).output_within()?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            wanted,
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Every way of changing what a lock holds is put back when the block fails: numbers of each size,
/// strings, items, what's inside a field in place or in a list, dicts, a whole field, and what's
/// changed through `ref`.
#[test]
fn a_failure_out_of_a_lock_puts_back_every_kind_of_write() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "lock_failure_every_write",
        include_str!("../fixtures/lock_failure_every_write.fen"),
        "kinds that kept a change: 0\n",
    )
}

/// A whole field holding an enum with blocks in it, or a struct, optional or tuple holding one, is
/// put back when the block fails, whichever case it held and whichever it was given.
#[test]
fn a_failure_out_of_a_lock_puts_back_an_enum_field() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "lock_failure_enum_fields",
        include_str!("../fixtures/lock_failure_enum_fields.fen"),
        "kinds that kept a change: 0\n",
    )
}

/// A whole field holding an enum of plain words, more than one of them, is put back word by word
/// when the block fails, whichever case it held and was given, and the fields beside it with it.
/// Each word of such an enum is its own word in the lock's log, so one put back at another's
/// place, or not at all, leaves a mix of the two cases.
#[test]
fn a_failure_out_of_a_lock_puts_back_each_word_of_an_enum_holding_only_numbers() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "lock_failure_plain_enum",
        r#"error Nope:
    why: str

enum Spot:
    Place(x: int, y: int)
    Scaled(by: float, flipped: bool)
    Off

struct Board:
    name: str
    n: int
    spot: Spot
    last: int

def fails_after(board: shared Board, to: Spot) fails Nope:
    lock board as ref held:
        held.spot = to
        held.n += 1
        held.last += 1
        fail Nope(why="undone")

def main(stdout: Stdout):
    for start in [Spot.Place(x=3, y=4), Spot.Scaled(by=1.5, flipped=True), Spot.Off]:
        shared board = Board(name="b", n=1, spot=start, last=7)
        for to in [Spot.Place(x=30, y=40), Spot.Scaled(by=2.5, flipped=False), Spot.Off]:
            fails_after(board, to=to) except Nope():
                pass
        lock board as held:
            stdout.print(held.n, held.spot, held.last)
"#,
        "1 Spot.Place(x=3, y=4) 7\n1 Spot.Scaled(by=1.5, flipped=True) 7\n1 Spot.Off 7\n",
    )
}

/// Every kind of field a `shared` struct holds is put back when a `lock ... as ref` block that
/// wrote it fails, whichever of two values it held and was given: numbers, a string, an optional
/// string, lists, dicts, a set, bytes, a tuple, enums with and without blocks, a struct, and an
/// optional of each. An optional string was saved as one word of its three-word header, so the
/// other two stayed as the failed write left them: what came back was a mix of the two, text cut
/// short or a block's address read as text, and the old block was never let go of.
#[test]
fn a_failure_out_of_a_lock_puts_back_every_kind_of_field() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "lock_failure_every_kind",
        include_str!("../fixtures/lock_failure_every_kind.fen"),
        "kept a change: 0\n",
    )
}

/// A `str` parameter written under a lock counts as a string where it's kept, on a worker too.
#[test]
fn a_str_parameter_written_under_a_lock() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "str_under_a_lock",
        "struct Person:\n    name: str\n\ndef rename(person: shared Person, first: str, second: str):\n    lock person as ref current:\n        current.name = f\"{first}{second}\"\n\ndef main(stdout: Stdout):\n    shared person = Person(name=\"a\")\n    done = [at for at in parallel(range(2))]\n    rename(person, first=\"a name that is long enough \", second=\"to need a block of its own\")\n    lock person as held:\n        stdout.print(len(done), held.name)\n",
        "2 a name that is long enough to need a block of its own\n",
    )
}

/// A crash inside `lock ... as ref` puts back everything the block changed, then gives back the
/// lock: here a handler counts, keeps its path and appends it, then crashes on `/crash`. The server
/// keeps serving, and the next request sees the value as it was before the crash: no `/crash` in
/// it, and a negative count put back as it was.
#[test]
fn a_crash_in_a_lock_puts_back_what_it_changed() -> std::io::Result<()> {
    use std::io::{Read, Write};
    if !ready() {
        return Ok(());
    }
    let source = r#"from std.net import Request, Response

struct Tally:
    names: list[str]
    count = -10
    last = ""

def respond(request: Request, tally: shared Tally) -> Response:
    lock tally as ref held:
        held.count += 1
        held.last = request.path
        held.names.append(request.path)
        if request.path == "/crash":
            empty: list[int] = []
            held.count += empty[3]
    lock tally as current:
        return Response(status=200, body=f"{current.count} {current.last} {current.names}".encode())

def main(net: Net, stdout: Stdout):
    shared tally = Tally(names=[])
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve((request) => respond(request, tally), timeout=10s)
"#;
    let dir = folder("lock_rollback")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", "--llvm", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new(&executable)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    // What the server answers one request with, after the head, or nothing when it closes first.
    let ask = |path: &str| -> std::io::Result<String> {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(format!("GET {path} HTTP/1.1\r\nConnection: close\r\n\r\n").as_bytes())?;
        let mut heard = String::new();
        let _ = stream.read_to_string(&mut heard);
        Ok(heard.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned())
    };
    let answers: Vec<String> =
        ["/a", "/crash", "/b", "/crash", "/c"].into_iter().map(ask).collect::<std::io::Result<_>>()?;
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        answers,
        ["-9 /a [\"/a\"]", "", "-8 /b [\"/a\", \"/b\"]", "", "-7 /c [\"/a\", \"/b\", \"/c\"]"]
    );
    Ok(())
}

/// What the next test builds: `shared` values compared every way.
const SHARED_EQUAL: &str = r#"from std.concurrent import Crashed

struct Account:
    total = 0

struct Bank:
    accounts: list[shared Account]

struct Money:
    cents: int
    note: str

    def ==(self, other: Money) -> bool:
        return self.cents == other.cents

# A type that holds itself, compared through a type's own `==` however deep.
struct Tree:
    cost: Money
    kids: list[Tree]

struct Branch:
    name: str
    account: shared Account

def compare_many(first: shared Account, second: shared Account) -> int:
    mut equal = 0
    for _ in range(2000):
        if first == second:
            equal += 1
    return equal

def found(accounts: list[shared Account], at: int) -> shared Account?:
    if at < len(accounts): return accounts[at]
    return None

def main(stdout: Stdout) fails Crashed:
    shared ana = Account(total=1)
    shared ben = Account(total=1)
    shared cora = Account(total=2)
    stdout.print(ana == ana, ana == ben, ana == cora, Bank(accounts=[ana]) == Bank(accounts=[ben]))
    stdout.print(ana != ben, ana != cora, [ana, ben] == [ben, ana], [ana, ben] == [ana, cora], [ana] == [ana, ben])
    stdout.print((1, ana) == (1, ben), (1, ana) == (1, cora), (2, ana) == (1, ana))
    everyone = [ana, ben, cora]
    stdout.print(
        found(everyone, 0) == found(everyone, 1),
        found(everyone, 0) == found(everyone, 2),
        found(everyone, 0) == found(everyone, 9),
        found(everyone, 9) == found(everyone, 8),
    )
    lock cora as ref changed:
        changed.total = 1
    stdout.print(ana == cora, Bank(accounts=[ana, ben]) == Bank(accounts=[cora, cora]))
    one = [Money(cents=1, note="first")]
    stdout.print(
        one == [Money(cents=1, note="second")],
        one == [Money(cents=2, note="first")],
        one != [Money(cents=1, note="other")],
    )
    leaf = Tree(cost=Money(cents=1, note="leaf"), kids=[])
    grown = Tree(cost=Money(cents=2, note="grown"), kids=[leaf, leaf])
    stdout.print(grown == Tree(cost=Money(cents=2, note="other"), kids=[leaf, leaf]), grown == leaf, grown.kids == [leaf])
    # One value on both sides takes its lock once, alone, in a list and inside another `shared` value.
    shared north = Branch(name="north", account=ana)
    shared south = Branch(name="north", account=ana)
    stdout.print(ana in [ana], [ana] == [ana], [ana, ana] == [ana, ben], north == north, north == south, north in [south])
    # `ana == ben` on one task and `ben == ana` on another, many times over: never ana deadlock.
    mut here = 0
    with launch(() => compare_many(ana, second=ben)) as task:
        here = compare_many(ben, second=ana)
    stdout.print(here, "done")
    return
"#;

/// `==` on two `shared` values compares what they hold, as printing one shows what it holds, and
/// not which cell each is: equal when what they hold is, one equal to itself, and a change made
/// under a lock seen by the next comparison. So are a struct, a list, a tuple and an optional
/// holding one compared, part by part, and a list of a type with its own `==`, which wasn't
/// lowered, and a type that holds itself, which is compared through a function of its own. Both
/// locks are held to read while two are compared, taken in the order of their cells: one task
/// comparing `ana == ben` 2,000 times while `main` compares `ben == ana` ends, on one thread and
/// on eight. One value on both sides takes its lock once: alone, in a list, and inside another
/// `shared` value. Native code compared the cells.
#[test]
fn shared_values_are_equal_when_what_they_hold_is() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("shared_equal")?;
    let program = dir.join("shared_equal.fen");
    std::fs::write(&program, SHARED_EQUAL)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("shared_equal"));
    let output = executable.to_string_lossy().into_owned();
    let wanted = "True True False True\nFalse True True False False\nTrue False False\nTrue False False True\nTrue True\nTrue False False\nTrue False False\nTrue True True True True True\n2000 done\n";
    for how in [&["--llvm"][..], &["--llvm", "--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for threads in ["1", "8"] {
            let ran = Command::new(&executable)
                .env("FENNEC_THREADS", threads)
                .env("FENNEC_COUNTS", "1")
                .output_within()?;
            let said = String::from_utf8_lossy(&ran.stderr).into_owned();
            assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "{how:?}, {threads} threads: {said}");
            assert!(said.lines().any(|line| line.ends_with(" live 0")), "{how:?}, {threads} threads: {said}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What the next test builds: failed asserts, each with a `shared` value on a side.
const SHARED_SHOWN: &str = r#"struct Account:
    total = 0

struct Bank:
    name: str
    first: shared Account

test "the shared value itself"():
    shared account = Account(total=1)
    shared other = Account(total=2)
    assert account == other

test "in a list"():
    shared account = Account(total=1)
    assert [account] == []

test "in a tuple"():
    shared account = Account(total=1)
    assert (1, account) == (2, account)

test "in a struct"():
    shared account = Account(total=1)
    assert Bank(name="a", first=account) == Bank(name="b", first=account)
"#;

/// A failed `assert` shows a `shared` value on either side as what it holds, as printing it does:
/// by itself, in a list, in a tuple and in a struct. It showed the cell lowering keeps it in,
/// `Shared__Account(value=Account(total=1))`.
#[test]
fn a_failed_assert_shows_what_a_shared_value_holds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("shared_shown_in_asserts")?;
    let program = dir.join("shared_shown_in_asserts.fen");
    std::fs::write(&program, SHARED_SHOWN)?;
    let tested = fennec(&["test", &program.to_string_lossy()], &dir)?;
    std::fs::remove_dir_all(&dir)?;
    let said =
        format!("{}{}", String::from_utf8_lossy(&tested.stdout), String::from_utf8_lossy(&tested.stderr));
    assert!(said.contains("0 passed, 4 failed"), "{said}");
    assert!(!said.contains("Shared__"), "{said}");
    for sides in [
        "the left side is Account(total=1) and the right side is Account(total=2)",
        "the left side is [Account(total=1)] and the right side is []",
        "the left side is (1, Account(total=1)) and the right side is (2, Account(total=1))",
        "the left side is Bank(name=\"a\", first=Account(total=1)) and the right side is Bank(name=\"b\", first=Account(total=1))",
    ] {
        assert!(said.contains(sides), "{sides}: {said}");
    }
    Ok(())
}

/// A generic struct's `shared list[T]` field is refused as not built yet, in the checker's words,
/// where it once checked and stopped once rewritten for running with an internal error asking to
/// be reported (#2650). A generic struct whose `shared` field's type is written out builds and runs.
#[test]
fn a_shared_value_of_a_type_parameter_is_refused_and_one_written_out_runs() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("shared_type_parameter")?;
    let build = |name: &str, source: &str| -> std::io::Result<Output> {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        fennec(
            &["build", "--llvm", &program.to_string_lossy(), "-o", &dir.join(name).to_string_lossy()],
            &dir,
        )
    };
    let refused = build(
        "of_t",
        "struct Pool[T]:\n    items: shared list[T]\n\ndef add_one(pool: Pool[int]):\n    lock pool.items as ref held:\n        \
         held.append(1)\n    return\n\ndef main(stdout: Stdout):\n    shared numbers = [1, 2]\n    \
         add_one(Pool(items=numbers))\n    lock numbers as held:\n        stdout.print(held[2] + 1)\n    return\n",
    )?;
    let said = String::from_utf8_lossy(&refused.stderr).into_owned();
    assert!(!refused.status.success(), "it built");
    assert!(
        said.contains("a `shared` value of a type parameter, as `shared list[T]`, isn't built yet"),
        "{said}"
    );
    assert!(!said.contains("internal error"), "{said}");
    let written_out = build(
        "written_out",
        "struct Pool[T]:\n    first: T\n    counts: shared list[int]\n\ndef add_one[T](pool: Pool[T]):\n    \
         lock pool.counts as ref held:\n        held.append(1)\n    return\n\ndef main(stdout: Stdout):\n    \
         shared counts = [1, 2]\n    add_one(Pool(first=\"a\", counts=counts))\n    lock counts as held:\n        \
         stdout.print(held[2] + 1)\n    return\n",
    )?;
    assert!(written_out.status.success(), "{}", String::from_utf8_lossy(&written_out.stderr));
    let ran = Command::new(dir.join("written_out")).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "2\n");
    Ok(())
}

#[test]
fn a_method_checks_self_once_and_still_copies_a_shared_one() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "self_once",
        r"struct Counter:
    n: int
    log: list[int]

    def bump(ref self):
        self.n += 1
        self.log.append(self.n)
        self.n += 1

    def keep(ref self, ref into: list[Counter]):
        self.n += 10
        into.append(self)
        self.n += 10

def main(stdout: Stdout):
    mut a = Counter(n=0, log=[])
    b = a
    a.bump()
    a.bump()
    stdout.print(a.n, b.n, a.log, b.log)
    mut kept: list[Counter] = []
    a.keep(ref kept)
    stdout.print(a.n, kept[0].n)
",
    )
}
