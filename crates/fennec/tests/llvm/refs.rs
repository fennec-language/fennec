//! `ref` and `mut`: places, ref cases and arguments that change a value where it is.

use std::process::Command;

use crate::executables::{FENNEC_DEADLINE, Within};

use super::common::{
    both_built_unpinned, count, counts_of, fennec, folder, outcome, printed_and_counts, printed_by,
    prints_built_checking_proofs_too, prints_holding_nothing, prints_in_both_builds, read_until_its_last_use,
    ready, same_as_expected_in_both_builds, same_as_pinned,
};

/// A `match` case's `if` in a `for ref` loop reads the list as the loop has changed it so far, as any
/// other line there does. What decides whether an item can be changed where it is didn't look in one,
/// so the case read the item's old value.
#[test]
fn a_cases_if_reads_what_a_ref_loop_changed() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "case_if_in_a_ref_loop",
        CASE_IF_IN_A_REF_LOOP,
        "first 2\nfirst 2\n[[1, 1], [2, 1]]\n",
    )
}

const CASE_IF_IN_A_REF_LOOP: &str = r#"struct Room:
    items: list[int]

def main(stdout: Stdout):
    mut rooms = [Room(items=[1]), Room(items=[2])]
    for ref room in rooms:
        room.items.append(1)
        match len(room.items):
            case k if len(rooms[0].items) > 1: stdout.print("first", k)
            case _: stdout.print("none")
    stdout.print([room.items for room in rooms])
"#;

/// A struct holding a `u64`, an `f32`, `bytes`, a set, a text, a `str?` and a dict is held in place,
/// as are a program's own types named `Option`, `Match`, `Table` and `Id`: each compared with `==`,
/// printed, copied and changed, its copy unchanged, and used as a dict's value, after other values
/// of the same shape are made. It prints what it should and ends with nothing held.
#[test]
fn a_struct_holding_any_kind_of_field_is_held_in_place() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing("any_field_in_place", ANY_FIELD_IN_PLACE, ANY_FIELD_IN_PLACE_PRINTS)
}

const ANY_FIELD_IN_PLACE: &str = r#"# Each kind of field Fable's matrix was missing, in a struct that's now held in place: made after
# other values of the same shape, then compared with `==`, printed, copied and let go of.

struct Mixed:
    big: u64
    small: f32
    data: bytes
    seen: set[int]
    name: str
    maybe: str?
    counts: dict[str, int]

struct Option:
    value: int
    label: str

struct Match:
    text: str
    at: int

struct Table:
    rows: list[str]

struct Id:
    key: str

def mixed(n: int) -> Mixed:
    return Mixed(
        big=u64(n) * u64(1 << 40),
        small=f32(n) / f32(4),
        data=f"bytes long enough for a block {n}".encode(),
        seen={n, n + 1, n * 7},
        name=f"a name long enough for a block {n}",
        maybe=f"a maybe long enough for a block {n}" if n % 2 == 0 else None,
        counts={f"key {n}": n, "other": n * 2},
    )

def main(stdout: Stdout):
    noise = [mixed(n + 50) for n in range(4)]
    items = [mixed(n) for n in range(5)]
    copy = items[2]
    stdout.print(copy == mixed(2), copy == mixed(3), copy.big, copy.small, copy.data, len(copy.seen), copy.maybe)
    stdout.print(items[3])
    mut changed = items
    changed[1].counts["new"] = 9
    changed[1].seen.add(1000)
    stdout.print(items[1] == mixed(1), changed[1] == mixed(1), len(changed[1].counts), len(items[1].counts))
    by_name = {item.name: item for item in items}
    stdout.print(by_name[f"a name long enough for a block 4"] == mixed(4), len(by_name))
    mine = [Option(value=n, label=f"a label long enough for a block {n}") for n in range(3)]
    found = Match(text="a matched text long enough for a block", at=3)
    table = Table(rows=["one", "two long enough for a block of its own"])
    key = Id(key="an id long enough for a block of its own")
    stdout.print(mine[1], found, table, key, mine[2] == Option(value=2, label="a label long enough for a block 2"))
    stdout.print(len(noise))
    return
"#;

const ANY_FIELD_IN_PLACE_PRINTS: &str = r#"True False 2199023255552 0.5 bytes([98, 121, 116, 101, 115, 32, 108, 111, 110, 103, 32, 101, 110, 111, 117, 103, 104, 32, 102, 111, 114, 32, 97, 32, 98, 108, 111, 99, 107, 32, 50]) 3 a maybe long enough for a block 2
Mixed(big=3298534883328, small=0.75, data=bytes([98, 121, 116, 101, 115, 32, 108, 111, 110, 103, 32, 101, 110, 111, 117, 103, 104, 32, 102, 111, 114, 32, 97, 32, 98, 108, 111, 99, 107, 32, 51]), seen={3, 4, 21}, name="a name long enough for a block 3", maybe=None, counts={"key 3": 3, "other": 6})
True False 3 2
True 5
Option(value=1, label="a label long enough for a block 1") Match(text="a matched text long enough for a block", at=3) Table(rows=["one", "two long enough for a block of its own"]) Id(key="an id long enough for a block of its own") True
4
"#;

/// Fable's ten shapes of types that hold themselves, each made, copied, compared and printed: the
/// blocks only those that contain themselves by value. It prints what it should and ends with
/// nothing held.
#[test]
fn types_holding_themselves_every_way_print_what_they_should() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing("shapes_in_place", SHAPES_IN_PLACE, SHAPES_IN_PLACE_PRINTS)
}

const SHAPES_IN_PLACE: &str = r#"# The recursive shapes the block decision has to get right.

struct Node:
    value: int
    next: Node?

struct Forest:
    root: Node?
    name: str

struct Pair:
    left: Tree?
    right: Tree?

struct Tree:
    kids: Pair
    value: int

struct Bush:
    kids: list[Bush]
    name: str

struct Dir:
    entries: dict[str, Dir]
    size: int

struct Linked[T]:
    value: T
    next: Linked[T]?

struct Grid:
    cells: array[Grid?, 2]
    value: int

struct Leaf:
    name: str

struct Wrap:
    inner: Shape
    depth: int

type Shape = Wrap | Leaf

struct Pairs:
    items: list[(int, Pairs)]
    name: str

enum Expr:
    Num(value: int)
    Neg(inner: Expr)
    Add(left: Expr, right: Expr)

def chain(n: int) -> Node:
    mut node = Node(value=0, next=None)
    for at in range(1, n):
        node = Node(value=at, next=node)
    return node

def length(node: Node) -> int:
    rest = node.next else return 1
    return 1 + length(rest)

def bush(depth: int) -> Bush:
    if depth == 0:
        return Bush(kids=[], name="leaf with a long enough name")
    return Bush(kids=[bush(depth - 1), bush(depth - 1)], name=f"bush at depth {depth} with a long name")

def count(bush: Bush) -> int:
    return 1 + sum(count(kid) for kid in bush.kids)

def value(expr: Expr) -> int:
    match expr:
        case .Num(n):
            return n
        case .Neg(inner):
            return -value(inner)
        case .Add(left, right):
            return value(left) + value(right)

def main(stdout: Stdout):
    node = chain(5)
    forest = Forest(root=node, name="a forest with a long enough name")
    other = forest
    stdout.print(length(node), forest == other, forest)
    tree = Tree(kids=Pair(left=Tree(kids=Pair(left=None, right=None), value=1), right=None), value=2)
    stdout.print(tree)
    made = bush(3)
    stdout.print(count(made), made.kids[1].kids[0].name)
    mut dir = Dir(entries={}, size=1)
    dir.entries["sub"] = Dir(entries={"deep": Dir(entries={}, size=3)}, size=2)
    copy = dir
    dir.entries["sub"].size += 10
    stdout.print(copy.entries["sub"].size, dir.entries["sub"].size, dir.entries["sub"].entries["deep"].size, copy == dir)
    linked = Linked[str](value="first with a long enough text", next=Linked[str](value="second", next=None))
    rest = linked.next else linked
    stdout.print(linked.value, rest.value, rest.next is None)
    grid = Grid(cells=[Grid(cells=[None, None], value=1), None], value=2)
    first = grid.cells[0] else grid
    stdout.print(grid.value, first.value, grid.cells[1] is None)
    shape: Shape = Wrap(inner=Wrap(inner=Leaf(name="a leaf with a long enough name"), depth=1), depth=2)
    stdout.print(shape)
    pairs = Pairs(items=[(1, Pairs(items=[], name="inner pairs with a long name"))], name="outer")
    stdout.print(pairs.items[0][1].name, len(pairs.items))
    expr = Expr.Add(left=.Num(value=3), right=.Neg(inner=.Num(value=1)))
    stdout.print(value(expr), expr)
    many = [forest, other]
    held = {1: tree}
    stdout.print(len(many), many[1].name, held[1].value)
    return
"#;

const SHAPES_IN_PLACE_PRINTS: &str = r#"5 True Forest(root=Node(value=4, next=Node(value=3, next=Node(value=2, next=Node(value=1, next=Node(value=0, next=None))))), name="a forest with a long enough name")
Tree(kids=Pair(left=Tree(kids=Pair(left=None, right=None), value=1), right=None), value=2)
15 bush at depth 1 with a long name
2 12 3 False
first with a long enough text second True
2 1 True
Wrap(inner=Wrap(inner=Leaf(name="a leaf with a long enough name"), depth=1), depth=2)
inner pairs with a long name 1
2 Expr.Add(left=Expr.Num(value=3), right=Expr.Neg(inner=Expr.Num(value=1)))
2 a forest with a long enough name 2
"#;

/// A struct held in place in every place Fable's matrix was missing: sorted by a key, found with
/// `in`, sliced, reversed, changed through a `ref` naming a list's item, in a tuple ordered with `<`,
/// as a dict's key, an array's item and a module constant, and holding a `shared` handle written
/// through a copy, a capability, a function and a sender, handed to a task, and a task recursing
/// 2,000 deep with one. Its dict keyed by such a struct only builds in place.
#[test]
fn a_struct_held_in_place_goes_everywhere_a_value_goes() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds("places_in_place", PLACES_IN_PLACE, PLACES_IN_PLACE_PRINTS)?;
    assert!(counts_of("places_in_place_counts", PLACES_IN_PLACE)?.ends_with(" live 0"));
    Ok(())
}

const PLACES_IN_PLACE: &str = r#"# The places Fable's matrix was missing, for a struct now held in place, and a shared handle, a
# capability, a sender and a closure held in one.

from std.concurrent import Closed, Crashed, Sender, channel

struct Item:
    id: int
    name: str
    maybe: str?
    counts: dict[str, int]

struct Account:
    balance: int

struct Holder:
    audit: shared list[str]
    label: str
    tags: dict[str, int]

struct Talker:
    out: Stdout
    word: str
    tags: dict[str, int]

struct Scaler:
    by: (int) -> int
    name: str
    tags: dict[str, int]

struct Teller:
    back: Sender[str]
    name: str
    tags: dict[str, int]

FIRST = Item(id=0, name="a constant long enough for a block", maybe=None, counts={"c": 1})

def item(n: int) -> Item:
    return Item(id=n, name=f"a name long enough for a block {n}", maybe=f"maybe {n}" if n % 2 == 0 else None, counts={f"k{n}": n})

def bump(ref target: Item):
    target.id += 100
    target.counts["bumped"] = 1
    return

def deep(n: int, carried: Item) -> int:
    if n == 0:
        return carried.id
    next = Item(id=carried.id + 1, name=carried.name, maybe=carried.maybe, counts=carried.counts)
    return deep(n - 1, next)

def triple(x: int) -> int:
    return x * 3

def tell(teller: Teller):
    teller.back.send(f"{teller.name} told") except Closed():
        pass

def told(teller: Teller) fails Crashed:
    with launch(() => tell(teller))?:
        pass

def deep_quiet(n: int):
    _ = deep(n, item(1))

def deep_in_a_task(n: int) fails Crashed:
    with launch(() => deep_quiet(n))?:
        pass

def main(stdout: Stdout):
    noise = [item(n + 50) for n in range(4)]
    mut items = [item(n) for n in range(6)]
    stdout.print(sorted(items, key=it => -it.id)[0].id, item(3) in items, item(9) in items)
    stdout.print([it.id for it in items[1:4]], items[1:3] == [item(1), item(2)])
    items.reverse()
    bump(ref items[2])
    stdout.print(items[2], items[2] == item(3))
    pairs = [(it.id, it.name) for it in items]
    stdout.print(sorted(pairs)[0], (1, "a") < (1, "b"))
    keyed = {item(1): "one", item(2): "two"}
    stdout.print(keyed[item(2)], item(1) in keyed, item(5) in keyed)
    grid: array[Item, 2] = [item(7), item(8)]
    stdout.print(grid[1], FIRST, FIRST == item(0))
    shared log = list[str]()
    holder = Holder(audit=log, label="a label long enough for a block", tags={})
    copied = holder
    lock copied.audit as ref lines:
        lines.append("written through a copy")
    # A struct holding a `shared` value isn't compared whole: what it holds there is read under
    # its lock. Its own fields are.
    same = holder.label == copied.label
    lock holder.audit as lines:
        stdout.print(len(lines), lines[0], same)
    talker = Talker(out=stdout, word="a word long enough for a block of its own", tags={})
    again = talker
    again.out.print(again.word)
    scaler = Scaler(by=triple, name="triple", tags={})
    kept = [scaler, scaler]
    by = kept[1].by
    stdout.print(by(14), kept[0].name)
    with channel[str](size=4) as said:
        teller = Teller(back=said.sender(), name="a teller long enough for a block", tags={})
        _ = told(teller) except Crashed():
            stdout.print("crashed")
        stdout.print(said.receive() else "nothing")
    _ = deep_in_a_task(2_000) except Crashed():
        stdout.print("the deep task crashed")
    stdout.print(deep(2_000, item(1)), len(noise))
    return
"#;

const PLACES_IN_PLACE_PRINTS: &str = r#"5 True False
[1, 2, 3] True
Item(id=103, name="a name long enough for a block 3", maybe=None, counts={"k3": 3, "bumped": 1}) False
(0, "a name long enough for a block 0") True
two True False
Item(id=8, name="a name long enough for a block 8", maybe="maybe 8", counts={"k8": 8}) Item(id=0, name="a constant long enough for a block", maybe=None, counts={"c": 1}) False
1 written through a copy True
a word long enough for a block of its own
42 triple
a teller long enough for a block told
2001 4
"#;

/// A result kept in place, its value or its error in the caller's slot, for every kind of value:
/// nothing, an int, a long text, a list, a dict, an optional, a struct in place and one in a block,
/// on success and on failure, `fails A | B`, and a failure passed up through three `?`. Called
/// directly, through a function value and an arrow, by `parallel` workers, out of `lock ... as ref`
/// and in a launched task. Built in dev and release, each printing the same and holding nothing at
/// the end.
#[test]
fn a_result_of_every_kind_is_kept_in_place_wherever_it_is_given_back() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("results_in_place")?;
        let (program, executable) = (dir.join("results.fen"), dir.join("results"));
        std::fs::write(&program, RESULTS_IN_PLACE)?;
        let mut command = crate::executables::fennec_command();
        command.arg("build").args(how).arg(&program).arg("-o").arg(&executable).env("FENNEC_HOME", &dir);
        let built = command.output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).env("FENNEC_COUNTS", "1").output_within()?;
        std::fs::remove_dir_all(&dir)?;
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "5157 1164 5157 566 570 140\n", "{how:?}: {said}");
        assert!(said.lines().any(|line| line.ends_with(" live 0")), "{how:?}: {said}");
    }
    Ok(())
}

const RESULTS_IN_PLACE: &str = r#"from std.concurrent import Closed, Crashed

error Oops:
    why: str

error Other:
    code: int

struct Point:
    x: int
    y: int

struct Named:
    name: str
    tags: list[str]

struct Counter:
    seen: int

def reason(n: int) -> str:
    return "this failed for a reason long enough to need a block " + str(n)

def nothing(n: int) fails Oops:
    if n % 3 == 2: fail Oops(why=reason(n))
    return

def number(n: int) -> int fails Oops:
    if n % 3 == 2: fail Oops(why=reason(n))
    return n

def text(n: int) -> str fails Oops:
    if n % 3 == 2: fail Oops(why=reason(n))
    return "a text that's longer than any header holds " + str(n)

def items(n: int) -> list[int] fails Oops:
    if n % 3 == 2: fail Oops(why=reason(n))
    return [n, n + 1]

def table(n: int) -> dict[str, int] fails Oops:
    if n % 3 == 2: fail Oops(why=reason(n))
    return {"n": n, "twice": n * 2}

def maybe(n: int) -> int? fails Oops:
    if n % 3 == 2: fail Oops(why=reason(n))
    if n % 2 == 0: return n
    return None

def point(n: int) -> Point fails Oops:
    if n % 3 == 2: fail Oops(why=reason(n))
    return Point(x=n, y=-n)

def named(n: int) -> Named fails Oops:
    if n % 3 == 2: fail Oops(why=reason(n))
    return Named(name="a name longer than any header holds " + str(n), tags=["tag " + str(n)])

def either(n: int) -> int fails Oops | Other:
    if n % 3 == 2: fail Oops(why=reason(n))
    if n % 3 == 1: fail Other(code=n)
    return n

def deep_one(n: int) -> str fails Oops:
    return text(n)? + "!"

def deep_two(n: int) -> str fails Oops:
    return deep_one(n)? + "!"

def deep_three(n: int) -> str fails Oops:
    return deep_two(n)? + "!"

# Every kind, called directly, each failure caught: a number that says what came back.
def every(n: int) -> int:
    mut total = 0
    nothing(n) except Oops(why):
        total += len(why)
    got_number = number(n) except Oops(why): len(why)
    got_text = text(n) except Oops(why): why
    got_items = items(n) except Oops(why): [len(why)]
    got_table = table(n) except Oops(why): {why: 1}
    got_maybe = maybe(n) except Oops(why): len(why)
    got_point = point(n) except Oops(why): Point(x=len(why), y=0)
    got_named = named(n) except Oops(why): Named(name=why, tags=list[str]())
    got_either = either(n) except why:
        case Oops(text):
            len(text)
        case Other(code):
            code * 100
    got_deep = deep_three(n) except Oops(why): why
    total += got_number + len(got_text) + len(got_items) + len(got_table) + (got_maybe else 7)
    total += got_point.x + len(got_named.name) + len(got_named.tags) + got_either + len(got_deep)
    return total

def through(run: (int) -> str fails Oops, n: int) -> int:
    got = run(n) except Oops(why):
        return len(why)
    return len(got)

def counted(n: int) -> int:
    return through(text, n=n) + through((k) => deep_three(k)?, n=n)

def lengths(rounds: int) -> Iterator[int]:
    for n in range(rounds):
        got = text(n) except Oops(why): why
        kept = named(n) except Oops(why): Named(name=why, tags=list[str]())
        yield len(got) + len(kept.tags) - 1

def generated(rounds: int) -> int:
    mut total = 0
    for length in lengths(rounds):
        total += length
    return total

def tasked(n: int, out: shared Counter) fails Oops:
    said = text(n)?
    lock out as ref held:
        held.seen += len(said)
    return

def locked(out: shared Counter, n: int) -> int:
    lock out as ref held:
        got = text(n) except Oops(why):
            return len(why)
        held.seen += 1
        return len(got)

def main(stdout: Stdout) fails Crashed | Oops:
    rounds = 12
    mut direct = 0
    mut valued = 0
    for n in range(rounds):
        direct += every(n)
        valued += counted(n)
    workers = sum(every(n) for n in parallel(range(rounds)))
    shared out = Counter(seen=0)
    mut in_lock = 0
    for n in range(rounds):
        in_lock += locked(out, n=n)
    for n in [0, 3, 6]:
        with launch(() => tasked(n, out))?:
            pass
    lock out as held:
        stdout.print(direct, valued, workers, generated(rounds), in_lock, held.seen)
    return
"#;

/// Each kind of local passed by `mut` and used again, with what could be remembered about it
/// before the call: where an index points, a length, a read held across the change, a dict's
/// entry, how far a string's been read, what a loop or a closure holds, a number known to fit.
const GIVEN_MUT: &str = r#"struct Box:
    items: list[int]
    at: int
    name: str

    def next(ref self):
        self.at += 1

    def more(ref self, value: int):
        self.items.append(value)

    def fewer(ref self):
        _ = self.items.pop()

    def renamed(ref self, name: str):
        self.name = name

    def swapped(ref self):
        self.items = [100, 200]

struct Pair:
    left: Box
    right: Box

enum Shape:
    Dot
    Line(size: int, tags: list[int])

def bump(ref at: int):
    at += 1

def grown(ref xs: list[int]):
    xs.append(99)

def shrunk(ref xs: list[int]):
    _ = xs.pop()

def replaced(ref xs: list[int]):
    xs = [7]

def emptied(ref xs: list[int]):
    while len(xs) > 0:
        _ = xs.pop()

def retext(ref text: str, by: str):
    text = by

def longer(ref text: str):
    text += "é"

def added(ref d: dict[str, int], key: str):
    d[key] = 1

def removed(ref d: dict[str, int], key: str):
    _ = d.pop(key)

def rekeyed(ref key: str):
    key = key + "x"

def cleared(ref value: int?):
    value = None

def some(value: int) -> int?:
    return value

def cleared_text(ref value: str?):
    value = None

def reshaped(ref shape: Shape):
    shape = .Dot

def newbox(ref box: Box):
    box = Box([5], 0, "new")

def param_index(ref at: int, ref xs: list[int]) -> int:
    xs[at] = 10
    bump(ref at)
    xs[at] = 20
    bump(ref at)
    return xs[at]

def main(stdout: Stdout):
    # An index, as a position and as a length.
    mut i = 0
    mut xs = [1, 2, 3, 4]
    stdout.print(xs[i])
    bump(ref i)
    stdout.print(xs[i])
    mut n = len(xs)
    bump(ref n)
    stdout.print(n, xs[n - 2])

    mut p = 0
    mut qs = [1, 2, 3]
    stdout.print(param_index(ref p, ref qs), p, qs)

    # A list's length, kept across a change.
    mut ys = [1, 2, 3]
    size = len(ys)
    grown(ref ys)
    stdout.print(size, len(ys), ys[size])
    shrunk(ref ys)
    shrunk(ref ys)
    stdout.print(len(ys), ys[-1])
    replaced(ref ys)
    stdout.print(len(ys), ys)

    # A loop's list changing in its body, by index up to a length read once.
    mut zs = [1, 2, 3, 4]
    for at in range(len(zs)):
        if at < len(zs):
            zs[at] += 1
        shrunk(ref zs)
    stdout.print(zs)

    # A read held across a change.
    mut lists = [[1], [2]]
    first = lists[0]
    grown(ref lists[0])
    stdout.print(first, lists[0])
    inner = lists[1]
    emptied(ref lists[1])
    stdout.print(inner, len(inner), len(lists[1]))

    # A struct's list and index, through `mut self` and a `mut` argument.
    mut box = Box([1, 2, 3], 0, "old")
    held = box.items
    box.more(4)
    stdout.print(len(held), len(box.items), box.items[box.at])
    box.next()
    stdout.print(box.items[box.at], box.at)
    box.fewer()
    box.fewer()
    stdout.print(len(box.items), box.items[-1])
    box.swapped()
    stdout.print(box.items, held)
    name = box.name
    box.renamed("newer")
    stdout.print(name, box.name, len(box.name))
    newbox(ref box)
    stdout.print(box.items, box.at, box.name)

    # In places: through a list's item, and a field of a field.
    mut boxes = [Box([1], 0, "a"), Box([2], 0, "b")]
    other = boxes[0]
    boxes[0].more(5)
    boxes[0].next()
    stdout.print(boxes[0].items[boxes[0].at], other.items, other.at)
    newbox(ref boxes[1])
    stdout.print(boxes[1].items, boxes[1].name, len(boxes))
    mut pair = Pair(Box([1], 0, "l"), right=Box([2], 0, "r"))
    pair.left.more(6)
    pair.left.next()
    newbox(ref pair.right)
    stdout.print(pair.left.items[pair.left.at], pair.right.items, pair.right.name)

    # A string: its length, its characters, and where reading it had got to.
    mut text = "héllo wörld, with some more words"
    before = len(text)
    c = text[6]
    stdout.print(before, c, text[7])
    retext(ref text, "日本語のテキストです")
    stdout.print(len(text), text[1], text[7])
    longer(ref text)
    stdout.print(len(text), text[-1], text[3])
    retext(ref text, "ascii now")
    stdout.print(len(text), text[2], text)
    mut chars = 0
    for at in range(len(text)):
        chars += 1 if text[at] == "a" else 0
        if at == 2:
            retext(ref text, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    stdout.print(chars)

    # A dict and its key, between a lookup and a write.
    mut d = {"a": 1, "b": 2}
    mut key = "a"
    if key in d:
        rekeyed(ref key)
        d[key] = 50
    stdout.print(key, d)
    if "b" in d:
        for extra in range(50):
            added(ref d, f"k{extra}")
        d["b"] = 60
    stdout.print(d["b"], len(d))
    if "b" in d:
        removed(ref d, "b")
        d["b"] = 70
    stdout.print(d["b"], len(d))

    # An optional and a case, known and then changed.
    # An optional known to hold something, given to what can make it `None`.
    mut maybe: int? = 3
    if maybe is not None:
        before_clear = maybe + 1
        cleared(ref maybe)
        stdout.print(before_clear, maybe is None)
    mut text_maybe: str? = "held"
    if text_maybe is not None:
        size_before = len(text_maybe)
        cleared_text(ref text_maybe)
        stdout.print(size_before, text_maybe is None)
    mut places: list[int?] = []
    places.append(some(1))
    places.append(some(2))
    if places[0] is not None:
        cleared(ref places[0])
        stdout.print(places)
    mut shape = Shape.Line(2, [1, 2])
    match shape:
        case .Line(size, tags):
            reshaped(ref shape)
            stdout.print(size, tags, len(tags))
        case .Dot:
            stdout.print("dot")
    match shape:
        case .Line(size, tags):
            stdout.print(size)
        case .Dot:
            stdout.print("dot")

    # An arithmetic result, known to fit, from something changed.
    mut small = 1
    bump(ref small)
    doubled = small * 2
    bump(ref small)
    stdout.print(doubled, small, 100 // small)
    mut count = 0
    while count < 3:
        bump(ref count)
    stdout.print(count)
    mut zero = 0
    bump(ref zero)
    stdout.print(10 // zero)
    more_facts(stdout)

struct Store:
    lists: list[list[int]]
    texts: list[str]

    def keep(ref self, xs: list[int]):
        self.lists.append(xs)

def stash(ref xs: list[int], ref store: Store):
    store.lists.append(xs)
    xs.append(-1)

def via(ref xs: list[int]):
    grown(ref xs)
    grown(ref xs)

def zeroed(ref value: float):
    value = 0.0

def huge(ref value: int):
    value = 9223372036854775806

def appended_twice(ref text: str):
    longer(ref text)
    longer(ref text)

def more_facts(stdout: Stdout):
    # A local's value kept by what it's given to, then changed here.
    mut store = Store([], [])
    mut mine = [1, 2]
    stash(ref mine, ref store)
    mine[0] = 9
    mine.append(3)
    stdout.print(mine, store.lists)
    store.keep(mine)
    mine[1] = 8
    stdout.print(mine, store.lists)
    mut grid = [[1], [2]]
    stash(ref grid[0], ref store)
    grid[0][0] = 7
    stdout.print(grid, store.lists)

    # Through a `mut` parameter passed on.
    mut chain = [1]
    chain[0] = 2
    via(ref chain)
    chain[2] = 5
    stdout.print(chain, len(chain), chain[-1])

    # A list being filled, given away part of the way.
    mut filled = []
    for at in range(4):
        filled.append(0)
        if at == 1:
            grown(ref filled)
    stdout.print(filled)
    mut none_yet = [0 for _ in range(3)]
    grown(ref none_yet)
    stdout.print(none_yet)

    # A loop's item and count given to a call.
    mut items = [1, 2, 3]
    for ref item in items:
        bump(ref item)
        item *= 2
    stdout.print(items)
    mut lists = [[1], [2]]
    for ref one in lists:
        grown(ref one)
        one[0] = len(one)
    stdout.print(lists)
    mut limit = 3
    mut ran = 0
    for at in range(limit):
        bump(ref limit)
        ran += at
    stdout.print(limit, ran)
    for at, item in enumerate(items):
        mut here = at
        bump(ref here)
        stdout.print(at, here, item)

    # What a closure copied, and a copy made first.
    mut caught = 1
    read = () => caught
    bump(ref caught)
    stdout.print(read(), caught)
    mut base = [1, 2]
    copied = base
    gen = sum(x for x in copied)
    grown(ref base)
    stdout.print(gen, copied, base)

    # A string growing where it is: its length, its characters, where reading got to.
    mut long = "é" * 40
    stdout.print(len(long), long[35], long[20])
    longer(ref long)
    stdout.print(len(long), long[40], long[39])
    appended_twice(ref long)
    stdout.print(len(long), long[42], long[41], long[0])
    mut plain = "a" * 40
    stdout.print(len(plain), plain[39])
    longer(ref plain)
    stdout.print(len(plain), plain[40], plain[39], plain[20])
    mut short = "ab"
    stdout.print(len(short), short[1])
    longer(ref short)
    stdout.print(len(short), short[2], short)
    for round in range(30):
        longer(ref short)
    stdout.print(len(short), short[31], short[1])

    # In places, read before and after.
    mut names = ["é" * 30, "b"]
    stdout.print(len(names[0]), names[0][29])
    longer(ref names[0])
    stdout.print(len(names[0]), names[0][30], names[1])
    mut held = Box([1], 0, "é" * 30)
    stdout.print(len(held.name), held.name[25])
    longer(ref held.name)
    held.renamed(held.name + "z")
    stdout.print(len(held.name), held.name[31], held.name[25])

    # Numbers known to fit or not to be zero, until they're changed.
    mut one_half = 2.0
    half = 1.0 / one_half
    zeroed(ref one_half)
    stdout.print(half, one_half, 1.0 / one_half)
"#;

#[test]
fn what_a_mut_argument_changes_is_read_again() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("given_mut", GIVEN_MUT)
}

/// What a value is still read as after a change it doesn't see: a list given to `list(...)` or
/// through a function value, which may give it back or keep it, and a text, a slice's end or an
/// item's key given by `ref` to a call. "Nothing writes this local again" was read as "it's
/// unchanged and has no other owner", which printed the other owner changed too, a slice of what
/// the text became, and an item put back under the old key with a block left live (#2776). A
/// `ref` parameter written once in the function had been taken as holding one value, though it
/// arrives holding the caller's: a slice of it then read what it became (#2886). Each prints what
/// the reference evaluator prints, in a dev build, a release one and one checking proofs, with
/// nothing left.
#[test]
fn what_another_owner_or_a_ref_call_changes_is_seen_after() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (name, source, wanted) in [
        (
            "another_owner",
            include_str!("../fixtures/changed_after/another_owner.fen"),
            include_str!("../fixtures/changed_after/another_owner.out"),
        ),
        (
            "slice_s_text_given_by_ref",
            include_str!("../fixtures/changed_after/slice_s_text_given_by_ref.fen"),
            include_str!("../fixtures/changed_after/slice_s_text_given_by_ref.out"),
        ),
        (
            "put_back_key_given_by_ref",
            include_str!("../fixtures/changed_after/put_back_key_given_by_ref.fen"),
            include_str!("../fixtures/changed_after/put_back_key_given_by_ref.out"),
        ),
        (
            "slice_of_a_ref_parameter_written",
            include_str!("../fixtures/changed_after/slice_of_a_ref_parameter_written.fen"),
            include_str!("../fixtures/changed_after/slice_of_a_ref_parameter_written.out"),
        ),
    ] {
        prints_built_checking_proofs_too(name, source, wanted)?;
        assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    }
    Ok(())
}

/// Each shape of place a call changes: one owner, shared at each level, given what came from
/// the place, kept by the call, in a loop, under a rule and through a failure.
const CHANGED_PLACES: &str = r#"error Bad:
    why: str

struct Inner:
    tags: list[int]

    def grow(ref self, value: int):
        self.tags.append(value)

struct Unit:
    hp: int
    tags: list[int]
    inner: Inner
    name: str

    def grow(ref self, value: int):
        self.tags.append(value)
        self.hp += 1

    def grown_by(ref self, values: list[int]):
        self.tags.append(len(values))
        for value in values:
            self.tags.append(value)

    def absorb(ref self, other: Unit):
        self.hp += other.hp
        for tag in other.tags:
            self.tags.append(tag)

    def renamed(ref self, name: str):
        self.name = self.name + name
        self.inner.grow(len(name))

    def replaced(ref self):
        self = unit(self.hp * 2)

    def kept_in(ref self, ref into: list[list[int]]):
        into.append(self.tags)
        self.tags.append(-1)

    def checked(ref self, value: int) -> int fails Bad:
        if value < 0:
            fail Bad("negative")
        self.tags.append(value)
        return value

    def tried(ref self, value: int) -> int fails Bad:
        self.hp += 100
        return self.checked(value)?

struct Band:
    units: list[Unit]
    leader: Unit
    rows: list[list[Unit]]

    def grow_at(ref self, at: int, value: int):
        self.units[at].grow(value)
        self.units[at].inner.grow(value)
        self.leader.grow(value)
        self.rows[at][at].grow(value)

struct Ruled:
    size: int where size >= 0
    tags: list[int]

    def shrink(ref self):
        self.size -= 1
        self.tags.append(self.size)

struct Holder:
    ruled: list[Ruled]

def unit(hp: int) -> Unit:
    return Unit(hp, [hp], Inner([hp]), f"u{hp}")

def band() -> Band:
    return Band([unit(1), unit(2)], unit(3), [[unit(4), unit(5)], [unit(6), unit(7)]])

def show(stdout: Stdout, units: list[Unit]):
    for one in units:
        stdout.print(one.hp, one.tags, one.inner.tags, one.name)

def ruled_at(size: int) -> Ruled:
    return Ruled(size, [])

def swap_ends(ref a: list[int], ref b: list[int]):
    a.append(len(b))
    b.append(len(a))

def try_all(ref units: list[Unit]) -> int fails Bad:
    _ = units[0].tried(1)?
    _ = units[1].tried(-1)?
    return units[0].tried(2)?

def main(stdout: Stdout):
    # One owner, and each shape of place.
    mut units = [unit(1), unit(2)]
    units[0].grow(10)
    units[-1].grow(20)
    units[1].inner.grow(30)
    units[0].renamed("abc")
    units[1].replaced()
    show(stdout, units)
    mut grid = [[unit(8), unit(9)], [unit(10), unit(11)]]
    grid[1][0].grow(40)
    grid[1][0].inner.grow(50)
    grid[-1][-1].inner.grow(60)
    show(stdout, grid[1])
    show(stdout, grid[0])
    mut held = band()
    held.grow_at(1, value=70)
    held.rows[0][1].inner.grow(80)
    show(stdout, held.units)
    show(stdout, held.rows[1])
    show(stdout, held.rows[0])
    show(stdout, [held.leader])

    # Everything that shared what's changed keeps what it had, at every level.
    mut shared = [unit(1), unit(2)]
    other = shared
    item = shared[0]
    tags = shared[0].tags
    inner = shared[0].inner
    inner_tags = shared[0].inner.tags
    shared[0].grow(1)
    shared[0].inner.grow(2)
    show(stdout, shared)
    show(stdout, other)
    show(stdout, [item])
    stdout.print(tags, inner.tags, inner_tags)

    mut nested = band()
    copied = nested
    row = nested.rows[1]
    nested.grow_at(1, value=5)
    nested.rows[1][1].inner.grow(6)
    show(stdout, nested.rows[1])
    show(stdout, copied.rows[1])
    show(stdout, row)
    show(stdout, copied.units)

    # What's given to the call comes from what's changed.
    mut own = [unit(1), unit(2), unit(3)]
    own[0].grow(own[1].hp)
    first_tags = own[0].tags
    own[0].grown_by(first_tags)
    own[1].grown_by(own[0].tags)
    third = own[2]
    own[2].absorb(third)
    own[2].absorb(own[0])
    first = own[1]
    own[1].grown_by(first.tags)
    show(stdout, own)
    show(stdout, [first])

    # Built-ins changing a place, given what comes from what's changed.
    mut lists = [unit(1), unit(2), unit(3)]
    lists[0].tags.append(lists[1].hp)
    lists[0].tags.append(len(lists[0].tags))
    lists[1].tags.extend(lists[0].tags)
    lists[1].tags.extend(lists[1].tags)
    lists[2].inner.tags.append(lists[1].tags.pop() else 0)
    lists[2].tags.insert(0, lists[0].tags[0])
    _ = lists[0].tags.pop()
    show(stdout, lists)
    mut pick = 0
    mut chosen = [[1], [2]]
    chosen[pick].append(pick)
    chosen[pick + 1].append(chosen[pick][0])
    copied_chosen = chosen
    chosen[0].append(chosen[1].pop() else 0)
    stdout.print(chosen, copied_chosen)
    mut tables = [{"a": 1}, {"b": 2}]
    tables[0]["c"] = tables[1]["b"]
    _ = tables[1].pop("b")
    stdout.print(tables)

    # What a call keeps stays what it was, and the place goes on from there.
    mut keeps = [unit(1)]
    mut kept: list[list[int]] = []
    keeps[0].kept_in(ref kept)
    keeps[0].grow(2)
    keeps[0].kept_in(ref kept)
    show(stdout, keeps)
    stdout.print(kept)

    # Two places at once, each in its own collection.
    mut left = [[1], [2]]
    mut right = [[3], [4]]
    swap_ends(ref left[0], ref right[1])
    swap_ends(ref right[0], ref left[1])
    stdout.print(left, right)

    # In a loop, through a loop's item, and with the rule checked after.
    mut looped = [unit(1), unit(2)]
    for round in range(3):
        for at_now in range(len(looped)):
            looped[at_now].grow(round)
    for ref one in looped:
        one.inner.grow(9)
        one.grow(8)
    show(stdout, looped)
    mut ruled = Holder([ruled_at(2)])
    ruled.ruled[0].shrink()
    ruled.ruled[0].shrink()
    stdout.print(ruled.ruled[0].size, ruled.ruled[0].tags)

    # A failure leaves what was done before it.
    mut failing = [unit(1), unit(2)]
    got = try_all(ref failing) except bad:
        stdout.print(bad.why)
        show(stdout, failing)
        return
    stdout.print(got)
    show(stdout, failing)
"#;

#[test]
fn changing_through_a_place_changes_only_the_place() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned("changed_places", CHANGED_PLACES)
}

/// A lock on a struct with a list, a dict and a string, changed in place: kept, failed, crashed in
/// a launched task, and failing on every other parallel worker. Only what a normal end made stays.
#[test]
fn a_struct_of_three_fields_changed_in_place_keeps_only_what_ended_normally() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "lock_rollback_three_fields",
        include_str!("../fixtures/workers/lock_rollback_three_fields.fen"),
        include_str!("../fixtures/workers/lock_rollback_three_fields.out"),
    )
}

/// Puts in place copy nothing and leave nothing more held, however many rounds, failing or not;
/// with the dict held twice, each takes the old path and copies it, as it must.
#[test]
fn a_put_in_place_copies_nothing_unless_the_dict_is_held_twice() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("lock_put_in_place_counts")?;
    let program = dir.join("counts.fen");
    std::fs::write(&program, include_str!("../fixtures/lock_put_in_place_counts.fen"))?;
    let executable = dir.join("counts");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let run = |rounds: &str, twice: &str| -> std::io::Result<(String, String)> {
        let ran =
            Command::new(&executable).args([rounds, twice]).env("FENNEC_COUNTS", "1").output_within()?;
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        let counts = said.lines().find(|line| line.starts_with("copies ")).unwrap_or_default().to_owned();
        Ok((String::from_utf8_lossy(&ran.stdout).into_owned(), counts))
    };
    let (fewer, more, twice) = (run("60", "0")?, run("120", "0")?, run("60", "10")?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        (fewer.0.as_str(), more.0.as_str(), twice.0.as_str()),
        ("20 20 20\n", "40 40 40\n", "20 25 25\n")
    );
    let field = |counts: &str, name: &str| {
        counts.split_whitespace().skip_while(|word| *word != name).nth(1).unwrap_or_default().to_owned()
    };
    assert_eq!(field(&fewer.1, "copies"), "0", "{}", fewer.1);
    assert_eq!(field(&more.1, "copies"), "0", "{}", more.1);
    assert_eq!(field(&fewer.1, "live"), field(&more.1, "live"), "{} / {}", fewer.1, more.1);
    assert_eq!(field(&twice.1, "copies"), "10", "{}", twice.1);
    Ok(())
}

/// Reading a string with characters of more than one byte, in order, backwards and by place, runs
/// the same checking proofs, which checks the string's cursor is inside it each time it's used.
#[test]
fn strings_read_by_place_run_the_same_checking_their_cursor() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def count(s: str) -> int:
    mut n = 0
    for i in range(len(s)):
        if s[i] == "é" or s[i - 1] == "a":
            n += 1
    return n

def backwards(s: str) -> str:
    mut out = ""
    mut i = len(s) - 1
    while i >= 0:
        out += s[i]
        i -= 1
    return out

def main(stdout: Stdout):
    s = "café naïve über alles, déjà vu"
    stdout.print(count(s), backwards(s), s[7], s[-2], s[3], s[0])
    return
"#;
    for how in [&[][..], &["--release"][..]] {
        for proofs in ["0", "1"] {
            let dir = folder("string_cursor")?;
            let (program, executable) = (dir.join("cursor.fen"), dir.join("cursor"));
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
                "5 uv \u{e0}j\u{e9}d ,sella rebü evïan \u{e9}fac \u{ef} v \u{e9} c\n",
                "{how:?} proofs {proofs}: {}",
                String::from_utf8_lossy(&ran.stderr)
            );
        }
    }
    Ok(())
}

#[test]
fn a_place_is_found_again_after_a_call_changes_its_index() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("place_index_given_mut")?;
    let program = dir.join("place.fen");
    let parts = "struct Unit:\n    hp: int\n\n    def stepped(ref self, ref at: int):\n        at += 1\n        self.hp += at\n\n\
                 def step(ref at: int):\n    at += 1\n\n";
    std::fs::write(
        &program,
        format!(
            "{parts}def main(stdout: Stdout):\n    mut at = 0\n    mut units = [Unit(1), Unit(2), Unit(3)]\n    \
             units[at].hp += 10\n    step(ref at)\n    units[at].hp += 10\n    held = at\n    units[held].stepped(ref at)\n    \
             stdout.print(at, units[0].hp, units[1].hp, units[2].hp)\n"
        ),
    )?;
    let refused = dir.join("refused.fen");
    std::fs::write(
        &refused,
        format!(
            "{parts}def main(stdout: Stdout):\n    mut at = 0\n    mut units = [Unit(1)]\n    units[at].stepped(ref at)\n    \
             stdout.print(at, units[0].hp)\n"
        ),
    )?;
    let executable = dir.join("place");
    let (program, executable_name) = (program.to_string_lossy().into_owned(), executable.to_string_lossy());
    let built = fennec(&["build", &program, "-o", &executable_name], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    let stopped =
        fennec(&["build", &refused.to_string_lossy(), "-o", &dir.join("refused").to_string_lossy()], &dir)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "2 11 14 3\n");
    assert!(!stopped.status.success());
    let said = String::from_utf8_lossy(&stopped.stderr);
    assert!(said.contains("`ref at` changes what picks `units[at]`"), "{said}");
    Ok(())
}

/// Two `mut` arguments that go to different fields are two places, and a built program changes
/// both. The same place given twice doesn't build.
#[test]
fn mut_arguments_to_different_fields_both_change_and_overlapping_ones_dont_build() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let parts = "struct Spot:\n    x = 0\n\nstruct Unit:\n    position = Spot()\n    home = Spot()\n\n\
                 def bump(ref first: Spot, ref second: Spot):\n    first.x += 1\n    second.x += 10\n\n";
    let dir = folder("overlapping_mut")?;
    let (apart, together) = (dir.join("apart.fen"), dir.join("together.fen"));
    std::fs::write(
        &apart,
        format!(
            "{parts}def main(stdout: Stdout):\n    mut unit = Unit()\n    bump(ref unit.position, ref unit.home)\n    \
             stdout.print(unit.position.x, unit.home.x)\n"
        ),
    )?;
    std::fs::write(
        &together,
        format!(
            "{parts}def main(stdout: Stdout):\n    mut unit = Unit()\n    bump(ref unit.position, ref unit.position)\n    \
             stdout.print(unit.position.x)\n"
        ),
    )?;
    let executable = dir.join("apart");
    let built = fennec(&["build", &apart.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ours = outcome(&Command::new(&executable).output_within()?);
    let refused =
        fennec(&["build", &together.to_string_lossy(), "-o", &dir.join("together").to_string_lossy()], &dir)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(ours.0, "1 10\n");
    assert!(!refused.status.success());
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains("`ref unit.position` and `ref unit.position` overlap"), "{said}");
    Ok(())
}

/// A program changing `for mut` items in every way a body can, and leaving in every way.
const FOR_MUT_ITEMS: &str = r#"error Bad:
    why: str

struct Unit:
    tags: list[int]
    name: str
    hp: int

struct World:
    units: list[Unit]
    log: list[int]
    turn: int

enum Token:
    Blank
    Word(text: str)
    Many(items: list[int])

def total(units: list[Unit]) -> int:
    return sum(unit.hp for unit in units)

def by_fail(ref units: list[Unit]) -> int fails Bad:
    for ref unit in units:
        unit.tags.append(9)
        unit.hp += 1
        if unit.hp == 2:
            fail Bad("stop")
    return 0

def by_return(ref units: list[Unit]) -> int:
    for ref unit in units:
        unit.tags.append(8)
        if unit.hp == 1:
            return len(unit.tags)
    return -1

def grow(ref units: list[Unit], by: int):
    for ref unit in units:
        unit.tags.append(by)
        unit.name += "!"

def step(ref world: World):
    for ref unit in world.units:
        world.log.append(unit.hp)
        unit.tags.append(world.turn)
    world.turn += 1

def make() -> list[Unit]:
    return [Unit([1], "first name long enough not to be inline", 0), Unit([2], "b", 1), Unit([3], "c", 5)]

def main(stdout: Stdout):
    # Copies taken before the loop keep what they had.
    mut units = make()
    shared = units
    kept = units
    item = units[0]
    tags = units[0].tags
    for ref unit in units:
        unit.tags.append(unit.hp)
    stdout.print(units, shared, kept, item, tags)
    # Ways out.
    mut a = make()
    by_fail_value = by_fail(ref a) except Bad(): -1
    stdout.print(by_fail_value, a)
    mut b = make()
    stdout.print(by_return(ref b), b)
    mut c = make()
    for ref unit in c:
        if unit.hp == 0:
            continue
        unit.tags.append(4)
        if unit.hp == 1:
            break
        unit.hp = 100
    stdout.print(c)
    # The list read in the body sees what was written back so far.
    mut d = make()
    for ref unit in d:
        unit.tags.append(len(d[0].tags))
        unit.hp += len(d) + total(d)
    stdout.print(d)
    # A copy of the item, or of what it holds, made inside.
    mut e = make()
    mut seen: list[Unit] = []
    mut held: list[list[int]] = []
    for ref unit in e:
        seen.append(unit)
        held.append(unit.tags)
        unit.hp += 1
    stdout.print(e, seen, held)
    # Replaced whole, and given away.
    mut f = make()
    for ref unit in f:
        unit = Unit([7], "whole new value long enough not to be inline", unit.hp)
    stdout.print(f)
    # Through a function, and a field.
    mut g = make()
    grow(ref g, 6)
    grow(ref g, 7)
    stdout.print(g)
    mut w = World(make(), log=[], turn=3)
    step(ref w)
    other = w
    step(ref w)
    stdout.print(w, other)
    # Nested.
    mut grid = [[1, 2], [3], []]
    for ref row in grid:
        row.append(len(row))
        for ref cell in row:
            cell *= 2
    stdout.print(grid)
    # Strings and enums as items.
    mut words = ["a", "a string long enough not to be held inline"]
    for ref word in words:
        word += "!"
    stdout.print(words)
    mut lists = [[1], [2, 3]]
    before = lists[1]
    for ref one in lists:
        one.append(9)
    stdout.print(lists, before)
    # Emptied in the body, then grown.
    mut h = make()
    for ref unit in h:
        unit.tags = []
        unit.tags.append(1)
    stdout.print(h)
"#;

/// A `for mut` item is taken out for the whole of the body, so what it holds changes in place.
/// What's shared, and a body that reads the list, see what they should.
#[test]
fn for_mut_changes_what_an_item_holds_in_place() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned("for_mut_items", FOR_MUT_ITEMS)?;
    let counts = counts_of(
        "for_mut_counts",
        "struct Unit:\n    tags: list[int]\n    hp: int\n\ndef main(stdout: Stdout):\n    mut units = [Unit([1, 2, 3], 0), Unit([1, 2, 3], 1)]\n    for round in range(1000):\n        for ref unit in units:\n            unit.tags.append(round)\n            if round % 2 == 0:\n                unit.hp += 1\n    stdout.print(len(units[0].tags))\n",
    )?;
    assert!(counts.starts_with("copies 0 "), "{counts}");
    Ok(())
}

/// A `for ref` body that reads what it loops over sees its item as it is now, changes made
/// through the loop's name included: by position, through a field, with `enumerate`, and by `Id`.
#[test]
fn a_for_ref_body_reads_its_item_as_it_is_now() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "for_ref_reads_now",
        FOR_REF_READS_NOW,
        "7\n7\n27 24\n12 30\n0 106\n1 206\n2 306\n6\n6\n",
    )
}

const FOR_REF_READS_NOW: &str = r"from std.collections import Table

struct Unit:
    health: int
    seen: int

struct World:
    units: list[Unit]
    turn: int

def total(units: list[Unit]) -> int:
    return sum(unit.health for unit in units)

def total_in(world: World) -> int:
    return total(world.units)

def main(stdout: Stdout):
    mut units = [Unit(health=10, seen=0), Unit(health=20, seen=0)]
    for ref unit in units:
        unit.health -= 3
        unit.seen = total(units)
        stdout.print(units[0].health)
    stdout.print(units[0].seen, units[1].seen)
    mut world = World(units=[Unit(health=1, seen=0), Unit(health=2, seen=0)], turn=0)
    for ref unit in world.units:
        unit.health *= 10
        unit.seen = total_in(world)
    stdout.print(world.units[0].seen, world.units[1].seen)
    mut scores = [1, 2, 3]
    for at, ref score in enumerate(scores):
        score += 100
        stdout.print(at, sum(scores))
    mut table = Table[Unit]()
    first = table.add(Unit(health=5, seen=0))
    _ = table.add(Unit(health=6, seen=0))
    for ref unit in table:
        unit.health += 1
        unit.seen = table[first].health
    for unit in table:
        stdout.print(unit.seen)
";

/// A `list[int]` passed with `ref` where a `list[int?]` is changed is refused by the checker,
/// saying what the function could put in, where it once checked and stopped the build at the IR
/// validator, with "the IR isn't sound" (#2596).
#[test]
fn a_ref_argument_that_holds_less_is_refused_before_the_ir() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("ref-holds-less")?;
    let program = dir.join("ref_holds_less.fen");
    std::fs::write(
        &program,
        "def add_missing(ref items: list[int?]):\n    items.append(None)\n    return\n\n\
         def main(stdout: Stdout):\n    mut numbers = [1, 2]\n    add_missing(ref numbers)\n    \
         total = numbers[2] + 1\n    stdout.print(numbers, total)\n    return\n",
    )?;
    let built = fennec(
        &["build", &program.to_string_lossy(), "-o", &dir.join("ref_holds_less").to_string_lossy()],
        &dir,
    )?;
    std::fs::remove_dir_all(&dir)?;
    let said = String::from_utf8_lossy(&built.stderr).into_owned();
    assert!(!built.status.success(), "it built");
    assert!(said.contains("so it could put in what this, a list[int], can't hold"), "{said}");
    assert!(!said.contains("the IR isn't sound"), "{said}");
    Ok(())
}

/// `ref unit = world.units[actor]` is the item where it is: a change through it is a change there,
/// read back through the list and through the name, its index worked out once at the `ref`, and
/// passed on as `ref`. It's declared again each time round a loop.
#[test]
fn a_local_ref_changes_its_place_where_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("local_ref", LOCAL_REF, "25 15 0\n15 hit 110 1\n[[1, 2], [30, 4]]\n125\n17\n")
}

const LOCAL_REF: &str = r#"struct Unit:
    health: int
    status: str

struct World:
    units: list[Unit]
    score: int

def total(units: list[Unit]) -> int:
    return sum(unit.health for unit in units)

def hit(ref unit: Unit, by: int):
    unit.health -= by

def main(stdout: Stdout):
    mut world = World(units=[Unit(health=10, status="ok"), Unit(health=20, status="ok")], score=0)
    mut actor = 1
    ref unit = world.units[actor]
    actor = 0
    unit.health -= 3
    unit.status = "hit"
    hit(ref unit, by=2)
    world.score += 1
    stdout.print(total(world.units), unit.health, actor)
    world.units[0].health += 100
    stdout.print(world.units[1].health, world.units[1].status, world.units[0].health, world.score)
    mut grid = [[1, 2], [3, 4]]
    ref cell = grid[1][0]
    cell *= 10
    stdout.print(grid)
    ref first = world.units[0]
    bonus = sum(other.health for other in world.units if other.health < first.health)
    first.health += bonus
    stdout.print(first.health)
    for turn in range(3):
        ref last = world.units[len(world.units) - 1]
        if turn == 1:
            continue
        last.health += turn
    stdout.print(world.units[1].health)
"#;

/// A `ref` case whose body returns puts the case back before the function returns, and the
/// function returns what the body did, on every way through: a `def` that ends in such a
/// `match` gives its value with `return` in each case, as every `def` does since 2026-11-11.
#[test]
fn a_ref_case_that_returns_puts_the_case_back_first() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "ref_case_returns",
        r"enum Slot:
    Empty
    Held(count: int)

def bump(ref slot: Slot) -> int:
    match slot:
        case .Held(ref count):
            count += 1
            return count
        case .Empty:
            return 0

def bump_or_keep(ref slot: Slot, keep: bool) -> int:
    match slot:
        case .Held(ref count):
            count += 1
            if keep:
                return count
        case .Empty:
            pass
    return -1

def main(stdout: Stdout):
    mut slot = Slot.Held(count=1)
    stdout.print(bump(ref slot), bump(ref slot), slot)
    mut empty = Slot.Empty
    stdout.print(bump(ref empty), empty)
    stdout.print(bump_or_keep(ref slot, True), bump_or_keep(ref slot, False), slot)
",
        "2 3 Slot.Held(count=3)\n0 Slot.Empty\n4 -1 Slot.Held(count=5)\n",
    )
}

/// `case .Button(ref clicks):` changes the field inside the enum the `match` is over, natively,
/// as the language says: a case that finishes, one that leaves by `return`, and one that fails,
/// each putting the case back, and a `_` field kept as it was.
#[test]
fn ref_cases_change_fields_where_they_are_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("ref_cases", REF_CASES)
}

const REF_CASES: &str = r#"error TooMany:
    clicks: int

enum Kind:
    Button(clicks: int, label: str)
    Slider(value: float)
    Empty

struct Widget:
    kind: Kind

def click(ref widgets: list[Widget], widget_id: int, times: int) -> int:
    match widgets[widget_id].kind:
        case .Button(ref clicks, label):
            clicks += times
            if clicks > 5:
                return clicks
            clicks += 1
        case .Slider(ref value):
            value *= 2.0
        case _:
            pass
    return 0

def capped(ref kind: Kind) fails TooMany:
    match kind:
        case .Button(ref clicks, _):
            clicks += 10
            if clicks > 12: fail TooMany(clicks)
        case _:
            pass

def main(stdout: Stdout):
    mut widgets = [Widget(kind=.Button(clicks=0, label="ok")), Widget(kind=.Slider(value=1.5)), Widget(kind=.Empty)]
    stdout.print(click(ref widgets, 0, 2), click(ref widgets, 0, 3), click(ref widgets, 1, 0), click(ref widgets, 2, 0))
    stdout.print(widgets[0].kind, widgets[1].kind, widgets[2].kind)
    mut kind = Kind.Button(clicks=1, label="go")
    mut first = "fine"
    capped(ref kind) except failure:
        first = f"{failure}"
    mut second = "fine"
    capped(ref kind) except failure:
        second = f"{failure}"
    stdout.print(first, second)
    stdout.print(kind)
"#;

/// A `ref` case is put back into the place it matched, however its parts are written and named,
/// as the language says. A case three `match`es deep changes the value two levels up; a part
/// given a whole new value is put back; parts named out of their fields' order, or left out, go
/// to their own fields; a `ref` name may be one a parameter the place reads already has, and a
/// guard may read it; and a body that changes an index of the place still puts the case back
/// where it was matched, as a `ref` name keeps its place. Each of these was put back wrong, or
/// stopped the build, before.
#[test]
fn a_ref_case_is_put_back_where_it_matched_however_it_s_written() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "ref_case_nested",
        r#"enum Named:
    Leaf(name: str)
    Pair(left: Named, tags: list[str])

def main(stdout: Stdout):
    mut tree = Named.Pair(left=.Pair(left=.Leaf(name="a"), tags=[]), tags=[])
    match tree:
        case .Pair(left=ref left, tags=_):
            match left:
                case .Pair(left=ref inner, tags=_):
                    match inner:
                        case .Leaf(ref name):
                            name += "!"
                        case _:
                            pass
                case _:
                    pass
        case _:
            pass
    stdout.print(tree)
    mut other = Named.Pair(left=.Leaf(name="b"), tags=["t"])
    match other:
        case .Pair(tags=ref tags, left=ref left):
            tags.append("u")
            left = .Leaf(name="replaced")
        case _:
            pass
    stdout.print(other)
"#,
        "Named.Pair(left=Named.Pair(left=Named.Leaf(name=\"a!\"), tags=[]), tags=[])\n\
         Named.Pair(left=Named.Leaf(name=\"replaced\"), tags=[\"t\", \"u\"])\n",
    )?;
    prints_in_both_builds(
        "ref_case_names",
        r"enum Kind:
    Button(clicks: int)
    Slider(at: int, most: int)

def click(ref kinds: list[Kind], at: int):
    match kinds[at]:
        case .Slider(ref at, most) if at < most:
            at += 10
        case .Button(ref clicks):
            clicks += 1
        case _:
            pass

def main(stdout: Stdout):
    mut kinds = [Kind.Button(clicks=0), Kind.Slider(at=1, most=50), Kind.Slider(at=60, most=50)]
    for at in range(3):
        click(ref kinds, at)
    stdout.print(kinds)
",
        "[Kind.Button(clicks=1), Kind.Slider(at=11, most=50), Kind.Slider(at=60, most=50)]\n",
    )?;
    prints_in_both_builds(
        "ref_case_index_changed",
        r"enum Slot:
    Empty
    Held(count: int)

def main(stdout: Stdout):
    mut slots = [Slot.Held(count=1), Slot.Held(count=10)]
    mut at = 0
    match slots[at]:
        case .Held(ref count):
            at += 1
            count += 5
        case _:
            pass
    stdout.print(slots, at)
",
        "[Slot.Held(count=6), Slot.Held(count=10)] 1\n",
    )
}

/// A name inside a `ref` case's body that's the same as a `ref` part's stays its own: a loop's, a
/// nested function's parameter, and a `with` source's own. A `ref` case in an `except` block is
/// put back too.
#[test]
fn a_ref_case_s_body_keeps_its_own_names() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "ref_case_inner_names",
        r"enum Kind:
    Slider(value: int)
    Empty

error Oops:
    code: int

def opened() -> with int:
    value = 5
    lend value

def risky(flag: bool) -> int fails Oops:
    if flag: fail Oops(code=1)
    return 0

def main(stdout: Stdout):
    mut looped = Kind.Slider(value=1)
    mut seen = 0
    mode = 0
    match looped:
        case .Slider(ref value):
            match mode:
                case 0:
                    for value in [10, 20]:
                        seen += value
                case _:
                    pass
            value += 1
        case _:
            pass
    mut nested = Kind.Slider(value=1)
    match nested:
        case .Slider(ref value):
            def bumped(value: int) -> int:
                return value + 100
            value = bumped(5)
        case _:
            pass
    mut lent = Kind.Slider(value=1)
    match lent:
        case .Slider(ref value):
            with opened() as added:
                value += added
        case _:
            pass
    mut handled = Kind.Slider(value=1)
    caught = risky(True) except why:
        match handled:
            case .Slider(ref value):
                value += 7
            case _:
                pass
        why.code
    stdout.print(looped, seen, nested, lent, handled, caught)
",
        "Kind.Slider(value=2) 30 Kind.Slider(value=105) Kind.Slider(value=6) Kind.Slider(value=8) 1\n",
    )
}

/// `for key, ref value in x.items()` changes each value of a dict, or item of a `Table`, where it
/// is, natively, with its key or its `Id`, and a `continue` leaves the rest of that one as it was.
#[test]
fn a_ref_over_items_changes_each_value_where_it_is_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by(
            "ref_over_items",
            r#"from std.collections import Table

struct Unit:
    health: int
    target = 0

def main(stdout: Stdout):
    mut units = Table[Unit]()
    first = units.add(Unit(health=1))
    _ = units.add(Unit(health=5))
    for id, ref unit in units.items():
        unit.health += 1
        if id == first:
            unit.target = 7
    stdout.print(units)
    mut by_name = {"a": Unit(health=1), "b": Unit(health=2)}
    for name, ref unit in by_name.items():
        if name == "b":
            continue
        unit.health += 10
    stdout.print(by_name)
    mut scores = {"x": 1}
    for key, ref score in scores.items():
        score *= 3
    stdout.print(scores)
"#
        )?,
        "Table([Unit(health=2, target=7), Unit(health=6, target=0)])\n\
         {\"a\": Unit(health=11, target=0), \"b\": Unit(health=2, target=0)}\n{\"x\": 3}\n"
    );
    Ok(())
}

/// `for _, ref value in x.items()` throws the key away and changes each value where it is,
/// natively. Before, it stopped with an internal error, as the loop read `_` for its key.
#[test]
fn a_ref_over_items_can_throw_its_key_away_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by(
            "ref_over_items_key_thrown_away",
            r"def main(stdout: Stdout):
    mut healths = {1: 3, 2: 9}
    for _, ref health in healths.items():
        health -= 1
    stdout.print(healths)
"
        )?,
        "{1: 2, 2: 8}\n"
    );
    Ok(())
}

/// A `ref` local, and a `for ref`'s name, named again inside what follows, by a loop, is the
/// loop's there; and a loop named like what the `ref` reaches through leaves the `ref` reaching
/// through what it did. Before, each stopped the build, as what the `ref` was written in as read
/// the loop's name.
#[test]
fn a_ref_s_names_named_again_after_it_are_those_names() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("ref_named_again", REF_NAMED_AGAIN, "3\n[[1, 1], [2]]\n")?;
    prints_in_both_builds("for_ref_named_again", FOR_REF_NAMED_AGAIN, "[[1, 1], [2, 1]]\n")
}

const REF_NAMED_AGAIN: &str = r"def main(stdout: Stdout):
    mut groups = [[1], [2]]
    ref first = groups[0]
    for first in [[7, 7, 7]]:
        stdout.print(len(first))
    for groups in [[[9]]]:
        first.append(len(groups))
    stdout.print(groups)
";

const FOR_REF_NAMED_AGAIN: &str = r"def main(stdout: Stdout):
    mut rows = [[1], [2]]
    for ref row in rows:
        for rows in [[[5, 5]]]:
            row.append(len(rows))
    stdout.print(rows)
";

/// `for at, ref item in enumerate(items)` changes each item where it is, natively, as the
/// language says: numbers, structs and lists, a `continue` that still counts what it skips, and a
/// nested one over the items' own lists.
#[test]
fn enumerate_with_ref_changes_items_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("enumerate_ref", ENUMERATE_REF)
}

const ENUMERATE_REF: &str = r"struct Unit:
    health: int
    tags: list[int]

def main(stdout: Stdout):
    mut scores = [1, 2, 3]
    for at, ref score in enumerate(scores):
        score += at * 10
    mut units = [Unit(health=1, tags=[]), Unit(health=2, tags=[7])]
    for at, ref unit in enumerate(units):
        if at == 0:
            continue
        unit.health *= at + 10
        for place, ref tag in enumerate(unit.tags):
            tag += place + at
    stdout.print(scores, units[0].health, units[1].health, units[1].tags)
";

/// What a `with` source lends is the block's to use, `ref self` methods included, with or without
/// `as ref`: lent by name, the block's changes are what the source's cleanup sees. A `shared`
/// value lent the same way is changed inside a `lock`.
#[test]
fn lent_values_take_ref_self_calls_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("lent_structs", LENT_STRUCTS)?;
    same_as_expected_in_both_builds("lent_handles", LENT_HANDLES)
}

const LENT_STRUCTS: &str = "struct Sink:
    parts = list[str]()

    def write(ref self, text: str):
        self.parts.append(text)

def sink(stdout: Stdout) -> with Sink:
    mut held = Sink()
    lend held
    stdout.print(\"after the block:\", held.parts)

def made(stdout: Stdout) -> with Sink:
    lend Sink(parts=[\"start\"])
    stdout.print(\"made\")

def main(stdout: Stdout):
    with sink(stdout) as out:
        out.write(\"a\")
    with sink(stdout) as ref out:
        out.write(\"b\")
    with made(stdout) as other:
        other.write(\"c\")
        stdout.print(other.parts)
";

const LENT_HANDLES: &str = "error WriteError:
    why: str

struct File:
    lines: list[str]

    def write_line(ref self, line: str) fails WriteError:
        if line == \"\": fail WriteError(why=\"empty\")
        self.lines.append(line)

    def written(self) -> int:
        return len(self.lines)

def create(name: str, stdout: Stdout) -> with shared File fails WriteError:
    shared file = File(lines=[])
    lend file
    lock file as seen:
        stdout.print(\"closing\", name, seen.written())

def save(stdout: Stdout) -> int fails WriteError:
    with create(\"notes\", stdout)? as file:
        lock file as ref held:
            held.write_line(\"fox\")?
            held.write_line(\"den\")?
    return 1

def main(stdout: Stdout):
    save_value = save(stdout) except WriteError(): -1
    stdout.print(save_value)
";

/// A match binding whose field is read first is still moved into a `mut` at its last use: a
/// field read that copies out a bool leans on nothing. It was copied there instead, and each of
/// these 2,000 appends copied the list again, 48 MB in all (#1953). It prints what the reference
/// evaluator prints, makes no copies and leaves nothing.
#[test]
fn a_binding_read_first_is_still_moved_at_its_last_use() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("moved_after_reads", MOVED_AFTER_READS, "2000\n")?;
    let counts = counts_of("moved_after_reads_counts", MOVED_AFTER_READS)?;
    assert!(counts.starts_with("copies 0 copied_bytes 0 ") && counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

const MOVED_AFTER_READS: &str = r#"struct Inner:
    keys = list[str]()
    flag = False

enum Value:
    Off(on: bool)
    Table(table: Inner)

struct Outer:
    values = list[Value]()

TAKEN = Value.Off(on=False)

def taken(ref outer: Outer, place: int) -> Value:
    held = outer.values[place]
    outer.values[place] = TAKEN
    return held

def read_first(ref outer: Outer, key: str):
    match taken(ref outer, 0):
        case .Table(inner):
            if inner.flag:
                return
            mut child = inner
            child.keys.append(key)
            outer.values[0] = .Table(table=child)
        case _:
            return
    return

def keys_held(outer: Outer) -> int:
    match outer.values[0]:
        case .Table(inner):
            return len(inner.keys)
        case _:
            return -1

def main(stdout: Stdout):
    mut outer = Outer()
    outer.values.append(.Table(table=Inner()))
    for count in range(2000):
        read_first(ref outer, f"key {count}, long enough for a block of its own")
    stdout.print(keys_held(outer))
    return
"#;

/// A value a `with` source reads before its `lend`, in its `else:` and after it, is kept across
/// the caller's block, and the caller's own, read inside the block and after it, is kept too.
#[test]
fn a_value_read_around_a_lend_is_kept_across_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    read_until_its_last_use(
        "read_around_a_lend",
        READ_AROUND_A_LEND,
        "ANN0 ann0\n4\nANN1 ann1\n4\nANN2 ann2\n4\n6 open ann0\n",
    )
}

const READ_AROUND_A_LEND: &str = r#"struct Ledger:
    lines = list[str]()

def entry(ref ledger: Ledger, name: str) -> with str:
    ledger.lines.append(f"open {name}")
    lend name.upper() except:
        ledger.lines.append(f"undo {name}")
    ledger.lines.append(f"close {name}")

def main(stdout: Stdout):
    rounds = 3
    mut ledger = Ledger()
    for round in range(rounds):
        name = f"ann{round}"
        with entry(ref ledger, name) as label:
            stdout.print(label, name)
        stdout.print(len(name))
    stdout.print(len(ledger.lines), ledger.lines[0])
"#;

/// What the next test builds: loops over lists from a place, `for x in items[k:]`.
const LOOP_FROM: &str = r#"struct Lines:
    items: list[str]

    ## The items after the first, joined, read through a field.
    def rest(self) -> str:
        mut joined = ""
        for item in self.items[1:]:
            joined += item
        return joined

## A list made for the loop, which nothing else holds.
def made(count: int) -> list[str]:
    padding = "x" * 30
    return [f"made-{at}-{padding}" for at in range(count)]

def main(stdout: Stdout):
    mut lines = ["a", "bb", "ccc", "dddd"]
    mut seen = list[str]()
    for line in lines[1:]:
        seen.append(line)
    for line in lines[0:]:
        seen.append(line)
    for line in lines[:]:
        seen.append(line)
    stdout.print(seen)
    # Past the end, and from the end, which the slice works out.
    mut after = 0
    for _ in lines[4:]:
        after += 1
    for _ in lines[9:]:
        after += 1
    mut ends = list[str]()
    for line in lines[-2:]:
        ends.append(line)
    stdout.print(after, ends)
    # The loop goes through the list as it was, whatever its body does to it.
    mut rounds = 0
    for line in lines[1:]:
        lines.append(line + "!")
        rounds += 1
    stdout.print(rounds, lines)
    # Leaving early and going round again.
    mut kept = list[str]()
    for line in lines[1:]:
        if line == "ccc": continue
        if line == "bb!": break
        kept.append(line)
    stdout.print(kept)
    # Unpacked items, a list a call made, a field, and loops inside loops.
    pairs = [(1, "one"), (2, "two"), (3, "three")]
    mut total = 0
    for number, name in pairs[1:]:
        total += number * len(name)
    mut sizes = 0
    for item in made(5)[2:]:
        sizes += len(item)
    held = Lines(items=["skip", "kept ", "and kept"])
    grid = [[1, 2, 3], [4, 5, 6], [7, 8, 9]]
    mut corner = 0
    for row in grid[1:]:
        for value in row[1:]:
            corner += value
    stdout.print(total, sizes, held.rest(), corner)
    # Long items, each a block of its own.
    stem = "y" * 40
    long = [f"{stem}-{at}" for at in range(6)]
    mut longest = 0
    for item in long[3:]:
        longest = max(longest, len(item))
    empty = list[str]()
    for item in empty[1:]:
        longest += len(item)
    stdout.print(longest)
    return
"#;

/// A loop over a list from a place, `for x in items[k:]`, goes through the list's own items from
/// there, with no list made for the slice: past the end there's nothing, and from the end,
/// `[-2:]`, it starts that far from the end, with no slice made either. The loop sees the list as
/// it was, whatever its body does to it, leaving early or going round again; over a list a call
/// made, a field, tuples it unpacks, a list in a list, and items that are blocks, with nothing
/// left.
#[test]
fn a_loop_over_a_list_from_a_place_makes_no_slice() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by("loop_from", LOOP_FROM)?,
        "[\"bb\", \"ccc\", \"dddd\", \"a\", \"bb\", \"ccc\", \"dddd\", \"a\", \"bb\", \"ccc\", \"dddd\"]\n0 [\"ccc\", \"dddd\"]\n3 [\"a\", \"bb\", \"ccc\", \"dddd\", \"bb!\", \"ccc!\", \"dddd!\"]\n[\"bb\", \"dddd\"]\n21 111 kept and kept 28\n42\n"
    );
    let counts = counts_of("loop_from_counts", LOOP_FROM)?;
    assert!(counts.contains(" allocations 30 ") && counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

/// A `ref self` method called on a union known to hold one member, after `is`, is given that
/// member and puts it back changed. So is one called on each union in a list, or on a union field,
/// and a union given by `ref` to a function that takes the union can be changed to another member.
/// One given by `ref` where its member is taken is given the member, and gets it back changed.
#[test]
fn a_ref_self_method_on_a_narrowed_union_changes_the_member_it_holds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "union_ref_self",
        r"struct Box:
    items: list[int]

    def grow(ref self) -> int:
        self.items.append(9)
        return len(self.items)

struct Bag:
    held: int

    def grow(ref self) -> int:
        self.held += 1
        return self.held

struct Holder:
    shape: Box | Bag

def reset(ref shape: Box | Bag) -> int:
    grown = shape.grow()
    shape = Bag(held=100)
    return grown

def grow_box(ref box: Box) -> int:
    return box.grow()

def main(stdout: Stdout):
    mut shape: Box | Bag = Box(items=[1])
    stdout.print(shape.grow())
    if shape is Box:
        stdout.print(shape.grow(), shape.items)
    mut shapes: list[Box | Bag] = [Bag(held=0), Box(items=[])]
    for ref each in shapes:
        stdout.print(each.grow())
    stdout.print(shapes)
    mut holder = Holder(shape=Bag(held=5))
    stdout.print(holder.shape.grow(), holder.shape)
    mut other: Box | Bag = Box(items=[])
    if other is Box:
        stdout.print(reset(ref other))
    stdout.print(other)
    mut third: Box | Bag = Box(items=[])
    if third is Box:
        stdout.print(grow_box(ref third), third)
    return
",
        "2\n3 [1, 9, 9]\n1\n1\n[Bag(held=1), Box(items=[9])]\n6 Bag(held=6)\n1\nBag(held=100)\n1 Box(items=[9])\n",
    )
}

/// A field read into a variable and then lent to a call that changes the place it was read from,
/// `own = xs[i].tags` then `xs[i].grown_by(own)`, takes an owner of its own: the call appends to
/// the same list, alone, and grows it, and a borrow without one read on from where it was.
/// Checking proofs, a borrow lent to a call is held for the call too, and what it came from has
/// to still hold it after: that stopped this program before it was fixed.
#[test]
fn a_borrow_lent_to_a_call_that_changes_where_it_came_from_has_an_owner() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let expected = "8000 [1, 2, 3] [4, 5, 6]\n";
    for how in [&[][..], &["--release"][..]] {
        let (out, err, code) = both_built_unpinned("borrow_lent_to_change", BORROW_LENT_TO_CHANGE, how)?;
        assert_eq!((out.as_str(), code), (expected, Some(0)), "{how:?}: {err}");
        let dir = folder("borrow_lent_to_change_checked")?;
        let (program, executable) = (dir.join("checked.fen"), dir.join("checked"));
        std::fs::write(&program, BORROW_LENT_TO_CHANGE)?;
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
            expected,
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

const BORROW_LENT_TO_CHANGE: &str = r"struct Unit:
    hp: int
    tags: list[int]

    def grown_by(ref self, values: list[int]):
        for value in values:
            self.tags.append(value)

def given(captured: list[Unit], at: int) -> int:
    mut copy_of = captured
    copy_of[at % 2].tags.append(at)
    own_tags = copy_of[at % 2].tags
    copy_of[at % 2].grown_by(own_tags)
    return len(copy_of[at % 2].tags)

def main(stdout: Stdout):
    captured = [Unit(1, [1, 2, 3]), Unit(2, [4, 5, 6])]
    mut total = 0
    for x in range(1000):
        total += given(captured, x)
    stdout.print(total, captured[0].tags, captured[1].tags)
";

/// A name given its own value, `x = x`, keeps what it holds: an enum or struct held in place,
/// one inside another, a field, a list's item, a boxed enum and a parameter's copy given back.
/// Written as a copy, it let go of the lists it held before taking them again, so the next lists
/// made took their memory, and its value printed theirs. The random programs found it.
#[test]
fn a_name_given_its_own_value_keeps_what_it_holds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let expected = "B(a) Unit(hp=1, tags=[1, 2]) Pack(unit=Unit(hp=2, tags=[3]), names=[\"n\"]) [Unit(hp=3, tags=[4, 5])] Unit(hp=4, tags=[7]) 2 3\n[6]\n";
    for how in [&[][..], &["--release"][..]] {
        let (out, err, code) = both_built_unpinned("own_value", OWN_VALUE, how)?;
        assert_eq!((out.as_str(), code), (expected, Some(0)), "{how:?}: {err}");
    }
    Ok(())
}

const OWN_VALUE: &str = r#"enum Node:
    Leaf(name: str)
    Branch(label: str, children: list[Node])

enum Tree:
    Leaf
    Pair(left: Tree, right: Tree, tags: list[int])

struct Unit:
    hp: int
    tags: list[int]

struct Pack:
    unit: Unit
    names: list[str]

def show(node: Node) -> str:
    match node:
        case .Leaf(name):
            return "L(" + name + ")"
        case .Branch(label, children):
            mut text = "B(" + label
            for child in children:
                text += " " + show(child)
            return text + ")"

def last_use(given: Unit) -> Unit:
    mut u = given
    u = u
    return u

def main(stdout: Stdout):
    mut t = Node.Branch(label="a", children=list[Node]())
    t = t
    mut u = Unit(hp=1, tags=[1, 2])
    u = u
    mut p = Pack(unit=Unit(hp=2, tags=[3]), names=["n"])
    p = p
    p.unit = p.unit
    mut xs = [Unit(hp=3, tags=[4, 5])]
    xs[0] = xs[0]
    mut tree = Tree.Pair(left=.Leaf, right=.Leaf, tags=[6])
    tree = tree
    ys = last_use(Unit(hp=4, tags=[7]))
    other = [Node.Leaf(name="x"), Node.Leaf(name="y")]
    junk = [[9, 9, 9], [8, 8], [7]]
    stdout.print(show(t), u, p, xs, ys, len(other), len(junk))
    match tree:
        case .Pair(_, _, tags):
            stdout.print(tags)
        case .Leaf:
            pass
"#;

/// Reads of a field or item kept without an owner while nothing can change what they came
/// from: across calls, in loops, through a `match`'s fields. One returned, stored, kept past a
/// change, or copied out still takes an owner. `FENNEC_COUNTS` shows no copies.
#[test]
fn borrowed_reads_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"enum Tree:
    Leaf
    Node(left: Tree, right: Tree)

struct Item:
    name: str
    tags: list[str]
    weight: int

struct Shelf:
    items: list[Item]
    log: list[str]

    def weight_of(self, at: int) -> int:
        return self.items[at].weight

    def names(ref self, ref into: list[str]):
        for at in range(len(self.items)):
            item = self.items[at]
            if self.weight_of(at) > 1:
                for tag in item.tags:
                    into.append(tag)
            into.append(item.name)

    def first_tags(self) -> list[str]:
        return self.items[0].tags

    def relabel(ref self):
        tags = self.items[0].tags
        self.items[0] = Item(name="new", tags=["x"], weight=9)
        self.log.append(tags[0])

def size(tree: Tree) -> int:
    match tree:
        case .Leaf:
            return 1
        case .Node(left, right):
            return 1 + size(left) + size(right)

def main(stdout: Stdout):
    mut shelf = Shelf(items=[Item(name="fox", tags=["a", "b"], weight=2), Item(name="kit", tags=["c"], weight=1)], log=[])
    mut seen: list[str] = []
    shelf.names(ref seen)
    kept = shelf.first_tags()
    shelf.relabel()
    stdout.print(seen, kept, shelf.items[0].name, shelf.log)
    tree = Tree.Node(left=.Node(left=.Leaf, right=.Leaf), right=.Leaf)
    stdout.print(size(tree))
"#;
    same_as_pinned("borrowed", source)?;
    let counts = counts_of("borrowed", source)?;
    assert!(counts.starts_with("copies 0 "), "{counts}");
    Ok(())
}

/// A value given to a function that changes its own copy is changed where it is when nothing reads
/// it again, as in `world = step(world)`: the first one's constant list is copied, and no other.
/// Where something does read it again, it's copied as before, and holds what it held.
#[test]
fn a_value_no_longer_read_is_changed_by_the_function_given_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("given_and_not_read")?;
    std::fs::write(dir.join("given_and_not_read.fen"), GIVEN_AND_NOT_READ)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "given_and_not_read", how)?;
        assert_eq!(
            printed, "200 [201, 1, 1] 400\n[3, 1, 2] [1, 2, 3]\nit's 9 [100, 200]\n[1] [1, 1]\n",
            "{how:?}"
        );
        assert!(count(&counts, "copies") < Some(12) && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const GIVEN_AND_NOT_READ: &str = r#"struct Body:
    marks: list[int]

struct World:
    bodies: list[Body]
    names: list[str]
    ticks = 0

    def named(self, name: str) -> World:
        mut out = self
        out.names.append(name)
        return out

error Full:
    size: int

def step(world: World) -> World:
    mut next = world
    next.ticks += 1
    next.bodies[0].marks[0] += 1
    return next

def stepped(world: World, times: int) -> World:
    if times == 0:
        return world
    return stepped(step(world), times - 1)

def in_order(items: list[int]) -> list[int]:
    mut out = items
    out.sort()
    return out

def filled(items: list[int], item: int) -> list[int] fails Full:
    mut out = items
    out.append(item)
    if len(out) > 8:
        fail Full(len(out))
    return out

def main(stdout: Stdout):
    mut world = World([Body([1]), Body([1]), Body([1])], [])
    for n in range(100):
        world = step(world).named(f"{n}")
    world = stepped(world, 100)
    for n in range(300):
        world = world.named("more")
    stdout.print(world.ticks, [body.marks[0] for body in world.bodies], len(world.names))
    mixed = [3, 1, 2]
    stdout.print(mixed, in_order(mixed))
    mut items = [100]
    for n in range(2, 100):
        before = items
        items = filled(items, n * 100) except why:
            stdout.print(f"it's {why.size} {before[:2]}")
            break
    marks = [1]
    longer = filled(marks, 1) except why:
        marks + [why.size]
    stdout.print(marks, longer)
"#;

/// What's read out of a place, changed and put back there copies nothing, however it's written: a
/// `ref` case's field, in a field, a list's item, an array's, an optional's or a loop's; a value
/// read out by hand, changed and put back, only `if` something holds too; a union's member; and a
/// struct made again from its own parts. Until it was put back, the place held the list too, so
/// each change copied it whole: 15,041 copies and 60 MB here, in place of none.
#[test]
fn a_value_changed_out_of_its_place_and_put_back_copies_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("changed_out_of_its_place")?;
    std::fs::write(
        dir.join("changed_out_of_its_place.fen"),
        include_str!("../fixtures/changed_out_of_its_place.fen"),
    )?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "changed_out_of_its_place", how)?;
        assert_eq!(printed, include_str!("../fixtures/changed_out_of_its_place.out"), "{how:?}");
        assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// An item, a field's item or a whole list read out, changed while a loop goes over what it was
/// read from, and put back: the loop reads what was there. Let go of on the way to the loop, the
/// item it came to was gone, and the program crashed.
#[test]
fn a_loop_reads_an_item_thats_out_being_changed() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) =
        ("changed_while_a_loop_reads_it", include_str!("../fixtures/changed_while_a_loop_reads_it.fen"));
    prints_in_both_builds(name, source, include_str!("../fixtures/changed_while_a_loop_reads_it.out"))?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

/// A generator changes what it keeps across a `yield` where it is: a list, a dict and one in a
/// struct's field, each read back out of its block, which held it too. The first change after each
/// `yield` copied it all, and any change in a field did: 3,198 copies and 20 MB here. The eight
/// left are lists it gave and then changed.
#[test]
fn what_a_generator_keeps_and_changes_isnt_copied() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("changed_after_a_yield")?;
    std::fs::write(
        dir.join("changed_after_a_yield.fen"),
        include_str!("../fixtures/changed_after_a_yield.fen"),
    )?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "changed_after_a_yield", how)?;
        assert_eq!(printed, include_str!("../fixtures/changed_after_a_yield.out"), "{how:?}");
        assert!(counts.starts_with("copies 8 ") && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A `ref` name held across a `yield` is changed where it is: a loop's item, over a name, a field, a
/// `Table`, inside another loop and by `enumerate`, and a case's. The item was in its list and
/// beside it while the generator waited, so the first change after each `yield` copied it: 480
/// copies here. What it changed is in the list when the loop is left, and when the generator fails.
/// The one copy is a list's a `where` rule reads.
#[test]
fn a_ref_name_held_across_a_yield_isnt_copied() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("refs_across_a_yield")?;
    std::fs::write(dir.join("refs_across_a_yield.fen"), include_str!("../fixtures/refs_across_a_yield.fen"))?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "refs_across_a_yield", how)?;
        assert_eq!(printed, include_str!("../fixtures/refs_across_a_yield.out"), "{how:?}");
        assert!(counts.starts_with("copies 1 ") && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A `where` rule on what a `for ref` loop goes through runs as each turn ends, however it does: by
/// `continue`, `break`, `return`, `fail` or not at all. The body reads the list too here, or the loop
/// is over `.items()`, so the item is changed in its place, where the rule once ran at each change
/// and stopped a program on a value it was about to put right.
#[test]
fn a_rule_on_what_a_ref_loop_goes_through_runs_as_a_turn_ends() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("rules_as_a_turn_ends")?;
    std::fs::write(
        dir.join("rules_as_a_turn_ends.fen"),
        include_str!("../fixtures/rules_as_a_turn_ends.fen"),
    )?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "rules_as_a_turn_ends", how)?;
        assert_eq!(printed, include_str!("../fixtures/rules_as_a_turn_ends.out"), "{how:?}");
        assert!(counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// `ref` in a loop never copies, items that hold blocks of their own included: a dict, a list
/// and a string. A `Table` gone through as a local, a parameter or a field, or by `enumerate`,
/// a list in a field, an item changed through `units[id]`, and one copied out with `mut`,
/// changed and put back where it was: each item is taken out, changed where it is and put back,
/// in either build. Each used to copy the whole item, its dict shared, every time round.
#[test]
fn a_ref_loop_over_items_holding_blocks_copies_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("ref_loops_holding_blocks")?;
    std::fs::write(dir.join("ref_loops_holding_blocks.fen"), REF_LOOPS_HOLDING_BLOCKS)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "ref_loops_holding_blocks", how)?;
        assert_eq!(printed, "24110 1000 3225 2000\n", "{how:?}");
        assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const REF_LOOPS_HOLDING_BLOCKS: &str = r#"from std.collections import Id, Table

struct Unit:
    name: str
    hp: int
    bag: dict[str, int]
    tags: list[str]

struct World:
    units = Table[Unit]()
    queue = list[Unit]()

def heal(ref units: Table[Unit]):
    for ref unit in units:
        unit.hp += 1
        unit.bag["herb"] = (unit.bag.get("herb") else 0) + 1
    return

def march(ref world: World):
    for at, ref unit in enumerate(world.units):
        unit.hp += at
        unit.tags.append("m")
        _ = unit.tags.pop()
    for ref unit in world.queue:
        unit.hp -= 1
        unit.bag["wait"] = (unit.bag.get("wait") else 0) + 1
    return

def hurt(ref units: Table[Unit], id: Id[Unit], by: int):
    mut unit = units[id]
    unit.hp -= by
    if unit.hp <= 0:
        unit.hp = 100
        unit.bag["bone"] = (unit.bag.get("bone") else 0) + 1
    units[id] = unit
    return

def wait(ref queue: list[Unit], at: int):
    mut unit = queue[at]
    unit.hp += 1
    unit.bag["wait"] = (unit.bag.get("wait") else 0) + 1
    queue[at] = unit
    return

def main(stdout: Stdout):
    mut world = World()
    mut ids = list[Id[Unit]]()
    for n in range(50):
        ids.append(world.units.add(Unit(name=f"fox{n}", hp=n, bag={"gold": n}, tags=["a"])))
        world.queue.append(Unit(name=f"kit{n}", hp=n, bag={"gold": n}, tags=["b"]))
    for _ in range(20):
        heal(ref world.units)
        march(ref world)
        for ref unit in world.units:
            unit.bag["gold"] = (unit.bag.get("gold") else 0) + 2
        for id in ids:
            world.units[id].hp -= 1
        for at, id in enumerate(ids):
            hurt(ref world.units, id, by=at % 7)
            wait(ref world.queue, at)
    mut hp = 0
    mut herbs = 0
    mut gold = 0
    for unit in world.units:
        hp += unit.hp
        herbs += unit.bag.get("herb") else 0
        gold += unit.bag.get("gold") else 0
    mut waited = 0
    for unit in world.queue:
        hp += unit.hp
        waited += unit.bag.get("wait") else 0
    stdout.print(hp, herbs, gold, waited)
    return
"#;

/// An array's `for ref` takes each item out and changes it where it is, as a list's does, for
/// items holding a dict and a list: going round twenty times copies no more than going round
/// once, where each time round used to copy every item. A copy of the array kept first, as a
/// local or in a copied struct, keeps what it had, and a failure halfway keeps the changes up to
/// the item that failed.
#[test]
fn an_arrays_ref_loop_changes_its_items_in_place() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("array_ref_loop")?;
    std::fs::write(dir.join("array_ref_loop.fen"), ARRAY_REF_LOOP)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "array_ref_loop", how)?;
        assert_eq!(
            printed,
            "kept 0 0 1\nkept 1 1 1\nkept 2 2 1\nkept 3 3 1\nbumped 10 100 2\nbumped 11 101 2\nbumped 12 102 2\nbumped 13 103 2\ngrid kept 0 0 1\ngrid kept 1 1 1\ngrid kept 2 2 1\ngrid kept 3 3 1\ngrid 10 100 1\ngrid 11 101 1\ngrid 12 102 1\ngrid 13 103 1\nrefused at 1012\nafter 1010 100 2\nafter 1011 101 2\nafter 1012 102 2\nafter 13 103 2\n",
            "{how:?}"
        );
        assert!(counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    let rounds = |times: u32| -> std::io::Result<Option<u64>> {
        let name = format!("array_rounds_{times}");
        let source = ARRAY_REF_LOOP.replace(
            "    bump(ref cells)\n",
            &format!("    for _ in range({times}):\n        bump(ref cells)\n"),
        );
        std::fs::write(dir.join(format!("{name}.fen")), source)?;
        let (_, counts) = printed_and_counts(&dir, &name, &[])?;
        Ok(count(&counts, "copies"))
    };
    let (once, often) = (rounds(1)?, rounds(20)?);
    assert!(once.is_some() && once == often, "{once:?} against {often:?}");
    // `cells[at].x += 1`, and an item copied out with `mut` and put back, take it out too: eighty
    // of each copy only what the items first shared, and what the copy kept first shares.
    std::fs::write(dir.join("array_item_forms.fen"), ARRAY_ITEM_FORMS)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "array_item_forms", how)?;
        assert_eq!(printed, "8080 86 8\n0 6 4\n", "{how:?}");
        assert!(count(&counts, "copies") < Some(30) && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const ARRAY_ITEM_FORMS: &str = r#"struct Cell:
    x = 0
    bag = dict[str, int]()

def poke(ref cells: array[Cell, 4], at: int):
    cells[at].x += 1
    cells[at].bag["n"] = (cells[at].bag.get("n") else 0) + 1
    return

def swap_out(ref cells: array[Cell, 4], at: int):
    mut cell = cells[at]
    cell.x += 100
    cell.bag["m"] = 1
    cells[at] = cell
    return

def main(stdout: Stdout):
    mut cells = array[Cell, 4]()
    for at in range(4):
        cells[at].bag["n"] = at
    kept = cells
    for _ in range(20):
        for at in range(4):
            poke(ref cells, at)
            swap_out(ref cells, at)
    stdout.print(
        sum(cell.x for cell in cells),
        sum(cell.bag["n"] for cell in cells),
        sum(len(cell.bag) for cell in cells),
    )
    stdout.print(
        sum(cell.x for cell in kept),
        sum(cell.bag["n"] for cell in kept),
        sum(len(cell.bag) for cell in kept),
    )
    return
"#;

const ARRAY_REF_LOOP: &str = r#"error Refused:
    at: int

struct Cell:
    x = 0
    bag = dict[str, int]()
    tags = list[str]()

struct Grid:
    cells = array[Cell, 4]()

def fill(ref cells: array[Cell, 4]):
    for at, ref cell in enumerate(cells):
        cell.x = at
        cell.bag["n"] = at
        cell.tags.append(f"t{at}")
    return

def bump(ref cells: array[Cell, 4]):
    for ref cell in cells:
        cell.x += 10
        cell.bag["n"] = (cell.bag.get("n") else 0) + 100
        cell.tags.append("b")
    return

def bump_grid(ref grid: Grid):
    for ref cell in grid.cells:
        cell.x += 10
        cell.bag["n"] = (cell.bag.get("n") else 0) + 100
    return

def bump_until(ref cells: array[Cell, 4], limit: int) fails Refused:
    for ref cell in cells:
        cell.x += 1000
        if cell.x > limit: fail Refused(at=cell.x)
    return

def show(stdout: Stdout, name: str, cells: array[Cell, 4]):
    for cell in cells:
        stdout.print(name, cell.x, cell.bag.get("n") else -1, len(cell.tags))
    return

def main(stdout: Stdout):
    mut cells = array[Cell, 4]()
    fill(ref cells)
    kept = cells
    bump(ref cells)
    show(stdout, "kept", kept)
    show(stdout, "bumped", cells)
    mut grid = Grid()
    fill(ref grid.cells)
    grid_kept = grid
    bump_grid(ref grid)
    show(stdout, "grid kept", grid_kept.cells)
    show(stdout, "grid", grid.cells)
    bump_until(ref cells, limit=1011) except why:
        case Refused(at):
            stdout.print("refused at", at)
    show(stdout, "after", cells)
    return
"#;

/// `out += piece` on a `ref out: str` parameter grows the caller's text where it is, as on a
/// local, so a function called once a piece builds a text with about as much work as the pieces:
/// counted, not timed. The parameter's slot is the caller's, and `+=` there once made a new text
/// and copied all of the old into it each time, so four times the pieces did sixteen times the
/// work (#2322). A field handed by `ref`, which was copied the same way, grows where it is too,
/// and a copy the caller kept first keeps what it had.
#[test]
fn a_ref_str_parameter_grows_where_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let counted = |pieces: usize| -> std::io::Result<(u64, u64)> {
        let source = format!(
            "struct Text:\n    text = \"\"\n\ndef put(ref out: str, piece: str):\n    out += piece\n\ndef main(stdout: Stdout):\n    mut held = \"\"\n    for at in range({pieces}):\n        put(ref held, str(at % 10))\n    mut whole = Text()\n    for at in range({pieces}):\n        put(ref whole.text, str(at % 7))\n    stdout.print(len(held), len(whole.text))\n    return\n"
        );
        let said = counts_of(&format!("ref_str_grown_{pieces}"), &source)?;
        let number = |name: &str| count(&said, name).unwrap_or(u64::MAX);
        Ok((number("allocations"), number("allocated_bytes")))
    };
    let (small, small_bytes) = counted(10_000)?;
    let (big, big_bytes) = counted(40_000)?;
    // A handful, whatever the count: each text's few regrowths, and the pieces' own texts.
    assert!(small < 200 && big < 200, "{small} and {big} allocations");
    // Four times the pieces, at most about four times the bytes, where copying the text for each
    // piece made it sixteen times.
    assert!(big_bytes < small_bytes * 6, "{small_bytes} bytes, then {big_bytes}");
    prints_in_both_builds(
        "ref_str_grown_kept",
        "def put(ref out: str, piece: str):\n    out += piece\n\ndef main(stdout: Stdout):\n    mut held = \"ab\"\n    kept = held\n    for at in range(3):\n        put(ref held, str(at))\n    stdout.print(held, kept)\n    return\n",
        "ab012 ab\n",
    )
}

/// A text or a list in an item, in a dict's value or in either of a field's grows where it is, as one
/// in a name does: counted, not timed. Each `+=` once took a second owner of what was there, so it
/// copied all of it, and 60,000 of them took most of a second. `_ =` before an append did the same,
/// holding what it was given until its block's end.
#[test]
fn a_text_or_list_in_an_item_grows_where_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (name, made, grown) in [
        ("item", "[\"\", \"\"]", "held[at % 2] += str(at % 10)"),
        ("pieces", "[\"\", \"\"]", "held[at % 2] += str(at % 10) + \";\""),
        ("list", "[[0], [0]]", "held[at % 2] += [at, 2]"),
        ("value", "{\"a\": \"\"}", "held[\"a\"] += str(at % 10)"),
        ("list_value", "{\"a\": [0]}", "held[\"a\"] += [at]"),
        ("field_item", "Out(parts=[\"\"], table={\"a\": \"\"})", "held.parts[0] += str(at % 10)"),
        (
            "field_value",
            "Out(parts=[\"\"], table={\"a\": \"\"})",
            "held.table[\"a\"] += str(at % 10) + \";\"",
        ),
        ("for_ref", "[\"\", \"\"]", "for ref one in held: one += str(at % 10)"),
        ("let_go", "{\"a\": [0]}", "_ = held.setdefault(\"a\", [])\n        held[\"a\"].append(at)"),
    ] {
        let counted = |rounds: usize| -> std::io::Result<u64> {
            let source = format!(
                "struct Out:\n    parts: list[str]\n    table: dict[str, str]\n\ndef main(stdout: Stdout):\n    mut held = {made}\n    for at in range({rounds}):\n        {grown}\n    stdout.print(len(f\"{{held}}\"), len(str(Out(parts=[], table={{}}))))\n"
            );
            let said = counts_of(&format!("grown_{name}_{rounds}"), &source)?;
            Ok(count(&said, "allocated_bytes").unwrap_or(u64::MAX))
        };
        let (small, big) = (counted(4_000)?, counted(16_000)?);
        // Four times the rounds, about four times the bytes, where copying made it sixteen times.
        assert!(big < small * 7, "{name}: {small} bytes, then {big}");
    }
    Ok(())
}

/// Growing a text or a list where it is never reaches a copy of it, and what's added can be the
/// place itself, a copy of it, or something read from beside it.
#[test]
fn growing_where_it_is_leaves_every_copy_alone() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "growing_where_it_is",
        include_str!("../fixtures/growing_where_it_is.fen"),
        include_str!("../fixtures/growing_where_it_is.out"),
    )?;
    prints_holding_nothing(
        "for_ref_growing",
        include_str!("../fixtures/for_ref_growing.fen"),
        include_str!("../fixtures/for_ref_growing.out"),
    )
}

/// A block can give a name in sight to something else, and what the block does to that is done to
/// that alone: every check and every rewriting takes the two for two names.
#[test]
fn a_name_used_again_in_a_block_is_another_name() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "names_used_again",
        include_str!("../fixtures/names_used_again.fen"),
        include_str!("../fixtures/names_used_again.out"),
    )
}

/// An index that what's put in changes, as in `rows[at].append(bump(ref at))`, still names the row
/// it named first. Each of these read one row and wrote it over another, or changed the wrong one.
#[test]
fn an_index_changed_by_its_own_line_names_what_it_named_first() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "an_index_changed_by_its_own_line",
        include_str!("../fixtures/an_index_changed_by_its_own_line.fen"),
        include_str!("../fixtures/an_index_changed_by_its_own_line.out"),
    )
}

/// `line += a + b` puts each piece on in turn, which `line = a + b` mustn't.
#[test]
fn a_sum_replaces_what_the_name_held() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "a_sum_replaces_what_the_name_held",
        include_str!("../fixtures/a_sum_replaces_what_the_name_held.fen"),
        include_str!("../fixtures/a_sum_replaces_what_the_name_held.out"),
    )
}

/// A list in a dict's value, in an optional, in a union's member, or two of those deep is changed
/// where it is, as one in a name or a field is: the bytes copied are counted. Each change once took
/// a second owner of the list, and copied all 2,000 of its items.
#[test]
fn a_value_in_a_dict_an_optional_or_a_union_changes_where_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let changes = [
        "table[\"a\"].append(at)",
        "table[\"a\"][at] += 1",
        "table[\"a\"][0], table[\"a\"][1] = table[\"a\"][1], table[\"a\"][0]",
        "table[key] += [at]",
        "deep[\"a\"][key].append(at)",
        "deep[\"a\"][\"b\"].insert(0, at)",
        "_ = deep[\"a\"][\"b\"].pop()",
        "boxes[\"a\"].items.append(at)",
        "boxes[\"a\"].items[at] = 1",
        "boxes[\"a\"].add(at)",
        "_ = boxes[key].items.pop()",
        "_ = boxes\n        boxes[\"a\"].items.append(at)",
        "if maybe is not None: maybe.append(at)",
        "if maybe is not None: maybe[at] += 1",
        "if room.maybe is not None: room.maybe.append(at)",
        "if room.box is not None: room.box.items[at] += 1",
        "if room.box is not None: room.box.add(at)",
        "if room.thing is Box: room.thing.items.append(at)",
        "if thing is Box: thing.items.append(at)",
        "if room.shelf is not None: room.shelf[key].append(at)",
        "if room.shelf is not None: room.shelf[\"b\"][at] += 1",
        "if room.boxes is not None: room.boxes[key].items.append(at)",
        // What's worked out for the change reads the same place, or ends the block.
        "table[\"a\"].append(len(table[\"a\"]))",
        "table[key].append(table[key][0] + table[\"a\"][at])",
        "table[key].insert(0, at if at > 3 else table[key][at])",
        "_ = table[key].remove(table[key][3])",
        "boxes[key].items.append(boxes[key].items.get(at) else 0)",
        "boxes[key].items.insert(0, len(boxes[key].items))",
        "boxes[key].add(at if at > 3 else 7)",
        "deep[\"a\"][key].append(deep[\"a\"][key][at] if at > 3 else at)",
        "if room.maybe is not None: room.maybe.append(room.maybe[0] if at > 3 else len(room.maybe))",
        "for ref one in rooms:\n            if one.thing is Box: one.thing.items.append(at)",
    ];
    for (at, change) in changes.iter().enumerate() {
        let source = CHANGED_WHERE_IT_IS.replace("CHANGE", change);
        let said = counts_of(&format!("changed_where_it_is_{at}"), &source)?;
        // One list is 16,000 bytes, and copying it each round would be 800,000.
        assert!(count(&said, "copied_bytes").is_some_and(|bytes| bytes < 40_000), "{change}: {said}");
    }
    Ok(())
}

const CHANGED_WHERE_IT_IS: &str = r#"struct Box:
    items: list[int]

    def add(ref self, item: int):
        self.items.append(item)

struct Room:
    maybe: list[int]?
    box: Box?
    thing: Box | int
    shelf: dict[str, list[int]]? = None
    boxes: dict[str, Box]? = None

def many() -> list[int]:
    return [n for n in range(2000)]

def main(stdout: Stdout):
    key = "b"
    mut table = {"a": many(), "b": many()}
    mut deep = {"a": {"b": many()}}
    mut boxes = {"a": Box(many()), "b": Box(many())}
    mut maybe: list[int]? = many()
    mut thing: Box | int = Box(many())
    mut room = Room(many(), Box(many()), Box(many()), {"b": many()}, {"b": Box(many())})
    mut rooms = [Room(None, None, Box(many()))]
    for at in range(50):
        CHANGE
    stdout.print(key, len(table), len(deep), len(boxes), maybe is None, thing is Box, room.box is None, len(rooms))
"#;

/// Changing a value where it is, in a dict, an optional or a union, never reaches a copy of it. When
/// what's put there is refused or crashes on the way, the place is as it was before that change, and
/// nothing is leaked.
#[test]
fn changing_a_value_where_it_is_leaves_every_copy_alone() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "values_changed_where_they_are",
        include_str!("../fixtures/values_changed_where_they_are.fen"),
        include_str!("../fixtures/values_changed_where_they_are.out"),
    )
}

/// A change through a type's own `[]` calls it once, and its `[]=` once after. `grid[at][0] += 1` and
/// `grid[at].pop()` called `[]` twice, which showed when it printed.
#[test]
fn a_change_through_a_types_own_index_reads_it_once() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "an_index_of_its_own_read_once",
        include_str!("../fixtures/an_index_of_its_own_read_once.fen"),
        include_str!("../fixtures/an_index_of_its_own_read_once.out"),
    )
}

/// String keys held in a dict's entries as headers: every length from empty to past a header's
/// 23 bytes, made from literals, slices, `+` and the runtime, so inline and block keys of the
/// same text always meet as the same key.
#[test]
fn string_keys_in_place_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "string_keys",
        r#"def main(stdout: Stdout):
    letters = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJ"
    mut counts: dict[str, int] = {}
    for size in range(31):
        counts[letters[:size]] = size
    held = letters[:30]
    for size in range(31):
        made = "".join([letters[at] for at in range(size)])
        counts[made] = (counts.get(made) else 0) + 100
    for word in "the quick brown fox jumps over the lazy dog and a much longer word than a header holds".split():
        counts[word] = (counts.get(word) else 0) + 1
    stdout.print(len(counts), counts[""], counts["abc"], counts[held], counts[letters[:23]], counts[letters[:24]])
    stdout.print(counts.pop("the"), counts.pop(letters[:24]), len(counts))
    counts["the"] = 7
    counts[letters[:24]] = 8
    stdout.print(counts["the"], counts[letters[:24]], len(counts), list(counts.keys())[-2:])
    mut order: list[str] = []
    for key in counts.keys():
        if len(key) < 3:
            order.append(key)
    stdout.print(order, counts.get("missing") else -1)
    mut seen: set[str] = {"dog"}
    for word in ["fox", "fox", "a much longer word than a header holds", "dog"]:
        seen.add(word)
    stdout.print(len(seen), "fox" in seen, "cat" in seen)
"#,
    )
}

/// A list of a union holds each item in place, never in a block of its own: a thousand shapes
/// take only the list's own blocks as it grows.
#[test]
fn a_list_of_a_union_holds_its_items_in_place() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let counts = counts_of(
        "unions_in_place",
        "struct Circle:\n    radius: float\n\nstruct Square:\n    side: float\n\ndef area(shape: Circle | Square) -> float:\n    if shape is Circle: return 3.0 * shape.radius * shape.radius\n    return shape.side * shape.side\n\ndef main(stdout: Stdout):\n    mut shapes: list[Circle | Square] = []\n    for i in range(1000):\n        if i % 2 == 0:\n            shapes.append(Circle(radius=float(i % 7)))\n        else:\n            shapes.append(Square(side=float(i % 5)))\n    mut total = 0.0\n    for shape in shapes:\n        total += area(shape)\n    stdout.print(total)\n",
    )?;
    assert!(count(&counts, "allocations") < Some(30), "{counts}");
    assert_eq!(count(&counts, "copies"), Some(0), "{counts}");
    Ok(())
}

/// What's written whole through a `mut` parameter belongs to the caller's local, and what `pop`
/// and `remove_where` take out of a list keeps or loses the owners the list had. A string made
/// for the call has no other owner, so an owner too few frees it while it's still in use.
#[test]
fn in_place_values_keep_their_owners_through_mut_params_and_pops() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "in_place_owners",
        r#"struct Person:
    name: str
    age: int

enum Token:
    Blank
    Word(text: str)

def rename(ref person: Person, name: str):
    person = Person(name, 2)

def set_person(ref person: Person, other: Person):
    person = other

def set_token(ref token: Token, other: Token):
    token = other

def retext(ref token: Token, text: str):
    token = .Word(text)

def main(stdout: Stdout):
    long = "a string long enough that it can't be held inline"
    mut total = 0
    for at in range(2000):
        mut person = Person(long, 1)
        rename(ref person, long + "!")
        keep = Person(long + "?", 3)
        total += len(person.name)
        set_person(ref person, keep)
        total += len(person.name) + len(keep.name)
        mut token = Token.Word(long)
        retext(ref token, long + "!")
        other = Token.Word(long + "?")
        same = token == other
        set_token(ref token, other)
        mut people = [Person(long + "a", 1), Person(long + "b", 2), Person(long + "c", 3)]
        gone = people.pop() else return
        first = people.pop(0) else return
        _ = people.pop()
        mut tokens = [Token.Word(long + "a"), Token.Blank, Token.Word(long + "b"), Token.Word(long + "c")]
        last = tokens.pop() else return
        early = tokens.pop(0) else return
        _ = tokens.pop(0)
        tokens.remove_where((item) => item == .Blank)
        total += len(gone.name) + len(first.name) + len(people) + len(tokens)
        if same or last == early:
            total += 1
    stdout.print(total)
"#,
    )
}

/// A constant struct held in place, holding a list and a text, read by `parallel`'s workers: the
/// blocks it holds live for the whole run, as a constant held in a block does, so no worker's
/// count of them races another's and none is left held at the end, at 1, 4 and 18 threads, in dev
/// and release. They were never marked, and the list was left held.
#[test]
fn a_constant_struct_in_place_keeps_its_blocks_for_the_whole_run() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("constant_blocks_kept")?;
    let (program, executable) = (dir.join("kept.fen"), dir.join("kept"));
    std::fs::write(&program, CONSTANT_BLOCKS_KEPT)?;
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.to_str().unwrap_or_default(), "-o", executable.to_str().unwrap_or_default()])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for threads in ["1", "4", "18"] {
            let ran = Command::new(&executable)
                .env("FENNEC_COUNTS", "1")
                .env("FENNEC_THREADS", threads)
                .output_within()?;
            let said = String::from_utf8_lossy(&ran.stderr).into_owned();
            assert_eq!(
                String::from_utf8_lossy(&ran.stdout),
                "97399 Settings(id=0, title=\"a title long enough for a block of its own\", limits=[1, 2, 3])\n",
                "{how:?} at {threads}: {said}"
            );
            assert!(said.lines().any(|line| line.ends_with(" live 0")), "{how:?} at {threads}: {said}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const CONSTANT_BLOCKS_KEPT: &str = r#"struct Settings:
    id: int
    title: str
    limits: list[int]

SETTINGS = Settings(id=0, title="a title long enough for a block of its own", limits=[1, 2, 3])

def score(n: int) -> int:
    settings = SETTINGS
    return settings.limits[n % 3] + len(settings.title) + n

def main(stdout: Stdout):
    mut values = [n for n in range(400)]
    for ref value in parallel(values):
        value = score(value)
    stdout.print(sum(values), SETTINGS)
    return
"#;

/// An item of a `list[T?]` or an array passed by `ref`, or changed in a `for ref`, goes back with the
/// owner it has: one more was counted, and what it held never let go of. An optional string had one
/// more as it was taken out too. A crash while the item is out leaves nothing held either.
#[test]
fn an_optional_item_changed_by_ref_is_let_go_of() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "an_optional_item_changed_by_ref_is_let_go_of",
        r#"from std.concurrent import Crashed

struct Row:
    words: list[str]

def pick(n: int) -> list[str]?:
    return [f"item {n} is long enough for a block"] if n != 1 else None

def change(ref held: list[str]?, n: int):
    held = pick(n)

def rename(ref name: str?, to: str):
    name = f"{to} is long enough for a block of its own"

def widen(ref row: Row?):
    if row is not None:
        row.words.append("added")
    else:
        row = Row(words=["made"])

def spoil(ref held: list[str]?, n: int):
    held = pick(n)
    assert n < 3
    held = pick(n + 1)

def work(stdout: Stdout):
    mut items = [pick(0), pick(1)]
    kept = items
    spoil(ref items[1], 5)
    stdout.print(len(kept), len(items))

def main(stdout: Stdout) fails Crashed:
    mut items = [pick(0), pick(1), pick(2)]
    before = items
    change(ref items[0], 1)
    change(ref items[1], 3)
    change(ref items[-1], 4)
    stdout.print(items, before)
    for ref held in items:
        change(ref held, 5)
    stdout.print(items)
    mut names: list[str?] = ["Ana", None]
    for ref name in names:
        rename(ref name, "Bo")
    rename(ref names[0], "Cy")
    stdout.print(names)
    mut rows: list[Row?] = [Row(words=["first"]), None]
    widen(ref rows[0])
    widen(ref rows[1])
    stdout.print(rows)
    mut pair: array[list[str]?, 2] = [pick(0), pick(1)]
    change(ref pair[0], 1)
    change(ref pair[1], 2)
    stdout.print(pair)
    tried(stdout) except Crashed():
        stdout.print("crashed")

def tried(stdout: Stdout) fails Crashed:
    with launch(() => work(stdout))?:
        stdout.print("running")
"#,
        r#"[None, ["item 3 is long enough for a block"], ["item 4 is long enough for a block"]] [["item 0 is long enough for a block"], None, ["item 2 is long enough for a block"]]
[["item 5 is long enough for a block"], ["item 5 is long enough for a block"], ["item 5 is long enough for a block"]]
["Cy is long enough for a block of its own", "Bo is long enough for a block of its own"]
[Row(words=["first", "added"]), Row(words=["made"])]
[None, ["item 2 is long enough for a block"]]
running
crashed
"#,
    )
}

/// A crash while a place is out of another that's out lets go of everything: the inner one goes
/// back in the outer one before the outer one goes back. The outer one went back first, holding
/// what the inner one was, and what the inner one had become was leaked, at each crash.
#[test]
fn a_crash_puts_back_a_place_out_of_another() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "a_crash_puts_back_a_place_out_of_another",
        r#"from std.concurrent import Crashed

struct Cell:
    grid: array[list[int], 2]

struct Board:
    cells: array[Cell, 2]

def grow(ref items: list[int], n: int):
    for at in range(40): items.append(at)
    items[n] = 1

def in_a_loop(given: list[Cell], n: int):
    mut cells = given
    for ref cell in cells:
        for ref row in cell.grid: grow(ref row, n)

def in_an_array(given: list[Cell], n: int):
    mut boards = [Board(cells=[given[0], given[1]])]
    for ref board in boards:
        for ref cell in board.cells: grow(ref cell.grid[1], n)

def set_past_the_end(given: list[Cell], n: int):
    mut cells = given
    cells[0].grid[1][n] = 4
    assert len(cells) > n

def work(cells: list[Cell], which: int):
    match which:
        case 0: in_a_loop(cells, 90)
        case 1: in_an_array(cells, 90)
        case _: set_past_the_end(cells, 90)

def tried(stdout: Stdout, cells: list[Cell], which: int) fails Crashed:
    with launch(() => work(cells, which))?:
        stdout.print("running")

def main(stdout: Stdout):
    cells = [Cell(grid=[[1], [2]]), Cell(grid=[[3], [4]])]
    for which in range(3):
        tried(stdout, cells, which) except Crashed():
            stdout.print("crashed")
    in_a_loop(cells, 5)
    in_an_array(cells, 5)
    stdout.print(cells)
"#,
        "running\ncrashed\nrunning\ncrashed\nrunning\ncrashed\n\
         [Cell(grid=[[1], [2]]), Cell(grid=[[3], [4]])]\n",
    )
}

/// Fields that may hold nothing, a tuple's text and a text in an array that may be missing, each
/// changed by a call that then crashes, or doesn't.
const LEFT_CHANGED: &str = r#"from std.concurrent import Crashed

struct Page:
    title: str?
    rows: list[str]?

struct Book:
    first: Page
    all: list[Page]

def text(n: int) -> str:
    return f"{n} is long enough for a block of its own"

def page(n: int) -> Page:
    return Page(text(n), [text(n), text(n + 1)])

def rename(ref held: str?, n: int):
    held = text(n)
    assert n < 100
    held = None

def rewrite(ref held: list[str]?, n: int):
    held = [text(n)]
    assert n < 100
    held.append("!")

def respell(ref held: str, n: int):
    held = text(n)
    assert n < 100
    held += "!"

def in_a_field(n: int) -> str:
    mut book = Book(page(1), [page(2)])
    rename(ref book.first.title, min(n, 50))
    rewrite(ref book.first.rows, n)
    return str(book.first)

def in_an_item(n: int) -> str:
    mut book = Book(page(1), [page(2)])
    rewrite(ref book.all[0].rows, min(n, 50))
    rename(ref book.all[0].title, n)
    return str(book.all)

def in_a_tuple(n: int) -> str:
    mut pair = (text(1), page(2))
    respell(ref pair[0], n)
    return pair[0]

def in_an_optional(n: int) -> str:
    mut maybe: Page? = page(1)
    if maybe is None:
        return ""
    rename(ref maybe.title, n)
    return str(maybe)

def in_an_array_that_may_be_missing(n: int) -> str:
    mut names: array[str, 2]? = [text(1), text(2)]
    if names is None:
        return ""
    respell(ref names[1], n)
    return names[1]

def tried(work: (int) -> str, n: int, stdout: Stdout) fails Crashed:
    with launch(() => stdout.print(work(n)))?:
        pass

def in_a_lock(shelf: shared Page, n: int):
    lock ref shelf:
        rewrite(ref shelf.rows, min(n, 50))
        rename(ref shelf.title, n)

def tried_locked(shelf: shared Page, n: int) fails Crashed:
    with launch(() => in_a_lock(shelf, n))?:
        pass

def main(stdout: Stdout):
    for work in [in_a_field, in_an_item, in_a_tuple, in_an_optional, in_an_array_that_may_be_missing]:
        for n in [5, 104]:
            tried(work, n, stdout) except Crashed():
                stdout.print("crashed")
    shared shelf = page(7)
    for n in [6, 104]:
        tried_locked(shelf, n) except Crashed():
            stdout.print("crashed")
        lock shelf:
            stdout.print(shelf)
"#;

/// A crash in a call given a field that may hold nothing, or a tuple's item, with `ref` leaves what
/// holds it with what the call made it, as for any other field: it goes back first. The struct kept
/// the value the call had let go of, and let go of it again, and what the call put there was leaked.
/// A text out of an array that's out of an optional goes back into the array before that does.
#[test]
fn a_crash_puts_back_a_field_that_may_hold_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "a_crash_puts_back_a_field_that_may_hold_nothing",
        LEFT_CHANGED,
        r#"Page(title=None, rows=["5 is long enough for a block of its own", "!"])
crashed
[Page(title=None, rows=["5 is long enough for a block of its own", "!"])]
crashed
5 is long enough for a block of its own!
crashed
Page(title=None, rows=["1 is long enough for a block of its own", "2 is long enough for a block of its own"])
crashed
5 is long enough for a block of its own!
crashed
Page(title=None, rows=["6 is long enough for a block of its own", "!"])
crashed
Page(title=None, rows=["6 is long enough for a block of its own", "!"])
"#,
    )
}

/// A crash while an item of an array or a `Table` is out with a `ref` parameter or a `for ref`
/// body, which has changed it, leaves the value whole: the item goes back first, so what it was is
/// let go of once and what it became isn't leaked. The array and the `Table` kept the address of
/// the text the item was, already let go of, and nothing let go of the new one.
#[test]
fn a_crash_puts_back_the_item_a_ref_has() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"from std.collections import Table
from std.concurrent import Crashed

struct Node:
    name: str
    next: Node?

struct Shelf:
    all: array[Node, 2]
    tagged: Table[str]

def text(n: int) -> str:
    return f"{n} is long enough for a block of its own"

def node(n: int) -> Node:
    return Node(text(n), Node(text(n + 1), None))

def spoil(ref held: str, n: int):
    held = text(n)
    assert n < 100
    held += "!"

def spoil_node(ref held: Node, n: int):
    held = node(n)
    assert n < 100
    held.name += "!"

def in_array(at: int, n: int) -> str:
    mut names: array[str, 2] = [text(1), text(2)]
    spoil(ref names[at], n)
    for ref name in names:
        spoil(ref name, n)
    return names[at]

def in_table(at: int, n: int) -> str:
    mut names = Table[str]()
    first = names.add(text(at))
    _ = names.add(text(2))
    spoil(ref names[first], n)
    for _, ref name in names.items():
        spoil(ref name, n)
    return names[first]

def in_loops(at: int, n: int) -> str:
    mut names: array[str, 2] = [text(1), text(2)]
    mut tagged = Table[str]()
    first = tagged.add(text(at))
    for ref name in names:
        spoil(ref name, min(n, 50))
    for _, ref name in tagged.items():
        spoil(ref name, n)
    return names[at] + tagged[first]

def in_fields(at: int, n: int) -> str:
    mut shelf = Shelf([node(1), node(2)], Table[str]())
    first = shelf.tagged.add(text(at))
    before = shelf
    spoil(ref shelf.tagged[first], min(n, 50))
    spoil_node(ref shelf.all[at], n)
    assert shelf != before
    return shelf.all[at].name + shelf.tagged[first]

def tried(work: (int, int) -> str, n: int, stdout: Stdout) fails Crashed:
    with launch(() => stdout.print(work(1, n)))?:
        pass

def main(stdout: Stdout):
    for work in [in_array, in_table, in_loops, in_fields]:
        for n in [5, 104, 6]:
            tried(work, n, stdout) except Crashed(): stdout.print("crashed")
"#;
    let shown = |n: usize| format!("{n} is long enough for a block of its own!");
    let once = format!("{}\ncrashed\n{}\n", shown(5), shown(6));
    let twice = format!("{0}{0}\ncrashed\n{1}{1}\n", shown(5), shown(6));
    prints_holding_nothing("crash_puts_item_back", source, &(once.repeat(2) + &twice.repeat(2)))
}

/// Items of a list in a Deque or a dict change places on one line, two that only look alike don't,
/// and a `ref` name for a field that may be None holds what a line gives it, alone or with others.
#[test]
fn places_given_on_one_line_hold_what_they_were_given() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = include_str!("../fixtures/places_swapped.fen");
    prints_holding_nothing("places_swapped", source, include_str!("../fixtures/places_swapped.out"))
}

/// `groups.setdefault(key, []).append(item)` changes the dict's own value, whatever the key and
/// the value are, wherever the line is, and works out each part of the line once, in order.
#[test]
fn a_line_that_starts_with_setdefault_changes_the_dict() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = include_str!("../fixtures/setdefault_changes.fen");
    prints_holding_nothing("setdefault_changes", source, include_str!("../fixtures/setdefault_changes.out"))?;
    let source = include_str!("../fixtures/setdefault_changes_in_order.fen");
    let shown = include_str!("../fixtures/setdefault_changes_in_order.out");
    prints_holding_nothing("setdefault_changes_in_order", source, shown)?;
    let source = include_str!("../fixtures/setdefault_changes_anywhere.fen");
    let shown = include_str!("../fixtures/setdefault_changes_anywhere.out");
    prints_holding_nothing("setdefault_changes_anywhere", source, shown)
}

/// `if room.thing is Walker:` narrows the field, so what's inside reads and changes it where it is.
#[test]
fn a_field_checked_for_its_type_is_read_and_changed_where_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = include_str!("../fixtures/fields_narrowed.fen");
    prints_holding_nothing("fields_narrowed", source, include_str!("../fixtures/fields_narrowed.out"))?;
    let source = include_str!("../fixtures/fields_narrowed_in_loops.fen");
    let shown = include_str!("../fixtures/fields_narrowed_in_loops.out");
    prints_holding_nothing("fields_narrowed_in_loops", source, shown)?;
    let source = include_str!("../fixtures/fields_that_lend.fen");
    prints_holding_nothing("fields_that_lend", source, include_str!("../fixtures/fields_that_lend.out"))
}

/// A `case` takes a list by its items: how many there are, what each is, and the rest of them.
#[test]
fn a_list_is_matched_by_its_items() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = include_str!("../fixtures/lists_matched_by_items.fen");
    prints_holding_nothing(
        "lists_matched_by_items",
        source,
        include_str!("../fixtures/lists_matched_by_items.out"),
    )
}

/// A place a `ref` stands for that's given None is still the optional it was declared where it's read
/// next, as a name is: `own = part` after `part = None` passed the check, and then didn't build.
#[test]
fn a_ref_given_none_is_still_the_optional_it_was() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "ref_given_none",
        r#"struct Pen:
    text: str? = None

struct Desk:
    pens: list[str?]
    pen = Pen()

def same[T](x: T) -> T: return x

def field(ref desk: Desk, stdout: Stdout):
    ref part = desk.pen.text
    if part is None: stdout.print(same(part), [part])
    part = "a name long enough to be on the heap, surely"
    part = None
    own = part
    stdout.print(own, same(part), [part])

def item(ref desk: Desk, stdout: Stdout):
    ref first = desk.pens[0]
    first = None
    own = first
    stdout.print(own, same(first), [first])
    for ref each in desk.pens:
        each = None
        own_each = each
        stdout.print(own_each, same(each), [each])

def locked(stdout: Stdout):
    shared pen = Pen("another name long enough to be on the heap")
    lock ref pen:
        pen.text = None
        own = pen.text
        stdout.print(own, same(pen.text), [pen.text])

def main(stdout: Stdout):
    mut desk = Desk(["a name long enough to be on the heap, surely", "b"])
    field(ref desk, stdout)
    item(ref desk, stdout)
    locked(stdout)
    stdout.print(desk)
"#,
        "None [None]\nNone None [None]\nNone None [None]\nNone None [None]\nNone None [None]\n\
         None None [None]\nDesk(pens=[None, None], pen=Pen(text=None))\n",
    )
}

/// A call given two or three places of one struct changes each where it is, whether they're fields,
/// an item's field, a list in a dict or fields of one item or of two. Putting the first back copied
/// the next whole at each call. What's copied is each list the lock changes, once, to put it back.
#[test]
fn two_places_of_one_struct_change_where_they_are_in_one_call() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = include_str!("../fixtures/two_places_changed_at_once.fen");
    prints_holding_nothing(
        "two_places_changed_at_once",
        source,
        include_str!("../fixtures/two_places_changed_at_once.out"),
    )?;
    let counts = counts_of("two_places_copies", source)?;
    assert_eq!(count(&counts, "copies"), Some(10), "{counts}");
    let (unlocked, _) = source.split_once("    shared held").unwrap_or_default();
    let counts = counts_of("two_places_copies_nothing", unlocked)?;
    assert_eq!(count(&counts, "copies"), Some(0), "{counts}");
    Ok(())
}

/// So do calls made in the `lock` itself, a dict's item among the places: every way starts at the
/// handle's `value`, which looked like one field, so one list was copied whole at each call, 199 in
/// all. What's copied is each list a lock changes, once: six in the first, five in the second, which
/// fails and puts them back.
#[test]
fn two_places_of_a_locked_struct_change_where_they_are_in_one_call() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = include_str!("../fixtures/two_places_changed_in_a_lock.fen");
    prints_holding_nothing(
        "two_places_changed_in_a_lock",
        source,
        include_str!("../fixtures/two_places_changed_in_a_lock.out"),
    )?;
    let counts = counts_of("two_places_in_a_lock_copies", source)?;
    assert_eq!(count(&counts, "copies"), Some(11), "{counts}");
    Ok(())
}
