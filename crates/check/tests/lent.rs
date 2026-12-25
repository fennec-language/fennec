//! What a `with` lends stays in its block, whose end finishes it: it can't be given back, yielded,
//! kept in a place made outside the block, sent on a channel, put in a `shared` value, or read by
//! an arrow function kept outside it. A second name for it in the block is fine, and so are reading
//! it, handing it to a function and building values from what's read from it.

use crate::problems;

/// A source the program writes, lending a `Tx` to its caller's block, and a struct holding one.
const STORE: &str = "
from std.concurrent import Closed, Sender

struct Tx:
    log: str

struct Store:
    name: str

    def transaction(self) -> with Tx:
        lend Tx(log='tx') except:
            pass

struct Kept:
    tx: Tx

def keep(ref into: list[Tx], tx: Tx):
    into.append(tx)

def count(ref total: int, tx: Tx):
    total += len(tx.log)

def show(tx: Tx) -> int:
    return len(tx.log)
";

/// The problems in `body`, written after `STORE`.
fn with_store(body: &str) -> Vec<String> {
    problems(&format!("{STORE}\n{body}"))
}

/// Where its block is.
const OUTSIDE: &str = "is made outside the block of the `with` that lends it";

/// A `with` takes a source, which lends something for a block. Given a plain value, as
/// `with total as ref running: running += 10`, its name would only be a copy, so a change through
/// it would change nothing: that's a compile error that shows a plain change and `ref` (#2817). A
/// source that can fail, `launch(...)` with no `?`, still lends through its result, but not in a
/// function whose failure has nowhere to go.
#[test]
fn a_with_takes_only_a_source() {
    let program = "
        struct Tally:
            count = 0

        def main(stdout: Stdout):
            mut total = 5
            with total as ref running:
                running += 10
            tally = Tally()
            with tally as held:
                stdout.print(held.count)
            with [1, 2] as items:
                stdout.print(items)
            stdout.print(total)
    ";
    let refused = |what: &str, at: &str| {
        format!("a `with` takes a source, which lends something for a block, but this is {what} @ {at}")
    };
    assert_eq!(
        problems(program),
        [refused("an int", "total"), refused("a Tally", "tally"), refused("a list[int]", "[1, 2]")]
    );
    assert_eq!(
        crate::helps(
            "def main(stdout: Stdout):\n    mut total = 5\n    with total as ref running:\n        running += 10\n    stdout.print(total)\n"
        ),
        [
            "to change `total`, change it where it is, as `total += 1`, or give it another name for several changes with `ref running = total`"
        ]
    );
}

/// A task's crash is a failure, and one passes up only with `?`, so a `with launch(...)` without it
/// is refused wherever it's written: in `main`, in a function that says it fails or doesn't, and in
/// a test (#3118).
#[test]
fn a_launch_needs_its_question_mark_everywhere() {
    let program = |inside: &str, written: &str| {
        format!(
            "from std.concurrent import Crashed\n\ndef work() -> int:\n    return 1\n\n\
             {inside}:\n    with {written}:\n        pass\n"
        )
    };
    let refused = "a task can crash, and its failure passes up only with `?` @ launch(() => work())";
    let write = "write `with launch(...)?:`: `fennec fix` makes this change";
    let say = "add `?`, as `with launch(...)?:`, and say `fails Crashed` on `watched`";
    for (inside, help) in [
        ("def main()", write),
        ("def main() fails Crashed", write),
        ("def watched() fails Crashed", write),
        ("def watched()", say),
        ("test \"watched\"", write),
    ] {
        let unmarked = program(inside, "launch(() => work())");
        assert_eq!(problems(&unmarked), [refused], "{inside}");
        assert_eq!(crate::helps(&unmarked), [help], "{inside}");
        if help == write {
            assert_eq!(problems(&program(inside, "launch(() => work())?")), Vec::<String>::new(), "{inside}");
        }
    }
    // Inside another `with`, in a `main` with no `fails`, it stopped the compiler.
    let within = "from std.concurrent import channel\n\ndef main(stdout: Stdout):\n    with channel[int](size=1) as made:\n        \
                  with launch(() => 1):\n            pass\n";
    assert_eq!(
        problems(within),
        ["a task can crash, and its failure passes up only with `?` @ launch(() => 1)"]
    );
}

/// So does any other source that can fail. With no name, or one nothing read, it was let through:
/// `main` then passed the failure up with nothing said, and another function stopped the compiler.
#[test]
fn a_source_that_can_fail_needs_its_question_mark_everywhere() {
    let program = |inside: &str, written: &str| {
        format!(
            "error Bad:\n    Other\n\ndef opened(limit: int) -> with int fails Bad:\n    if limit > 5:\n        \
             fail .Other\n    lend limit\n\ndef sure() -> with int:\n    lend 1\n\n{inside}:\n    {written}\n"
        )
    };
    let refused = "this can fail, but nothing handles it @ opened(9)";
    let help = "pass the failure up with `?`, as `with opened(9)?`, from a function that says `fails Bad`";
    for inside in
        ["def main()", "def main() fails Bad", "def tried()", "def tried() fails Bad", "test \"tried\""]
    {
        for written in [
            "with opened(9):\n        pass",
            "with opened(9) as _:\n        pass",
            "with opened(9) as held:\n        _ = held + 1",
            "with sure(), opened(9):\n        pass",
            "with sure() as one, opened(9) as two:\n        _ = one + two",
        ] {
            let unmarked = program(inside, written);
            assert_eq!(problems(&unmarked), [refused], "{inside} {written}");
            assert_eq!(crate::helps(&unmarked), [help], "{inside} {written}");
            if inside != "def tried()" {
                let marked = program(inside, &written.replace("(9)", "(9)?"));
                assert_eq!(problems(&marked), Vec::<String>::new(), "{inside} {written}");
            }
        }
    }
}

/// A task gives back no result, and a launch's `as` names the sending end of its inbox, so where
/// the task takes no inbox there's nothing to name, and it's refused at the name (#3118). It was
/// allowed, and a problem was said only where the name was read, by which `answer` was taken for
/// the task's `6 * 7`. Nothing more is said where it's read.
#[test]
fn a_launch_with_no_inbox_has_nothing_to_name() {
    let said = |line: &str, body: &str| {
        let program = format!(
            "from std.concurrent import Closed, Crashed, Inbox\n\ndef takes(inbox: Inbox[int]):\n    for n in inbox:\n        assert n > 0\n\n\
             def main(stdout: Stdout) fails Crashed:\n    with {line}:\n        {body}\n"
        );
        (problems(&program), crate::helps(&program))
    };
    let refused =
        |name: &str| format!("this task takes no inbox, so `as {name}` has nothing to name @ {name}");
    let off = |name: &str| format!("take `as {name}` off: `fennec fix` makes this change");
    let value = "a task gives back no result, and `as` names the sending end of its inbox. To get a value back, send it on a channel, as `with channel[int](size=1) as results:`";
    let alone = "launch it in a `with` of its own, with no `as`";
    for (line, body, wrong, helps) in [
        (
            "launch(() => 6 * 7)? as answer",
            "stdout.print(answer + 1)",
            vec!["answer"],
            vec![value.to_owned()],
        ),
        // The channel shown takes what the task gives, or an int where it gives nothing.
        (
            "launch(() => \"owl\")? as answer",
            "stdout.print(answer)",
            vec!["answer"],
            vec![value.replace("[int]", "[str]")],
        ),
        (
            "launch(() => stdout.print(1))? as answer",
            "stdout.print(answer)",
            vec!["answer"],
            vec![value.to_owned()],
        ),
        ("launch(() => 6 * 7)? as task", "pass", vec!["task"], vec![off("task")]),
        ("launch(() => 6 * 7)? as _", "pass", vec!["_"], vec![off("_")]),
        ("(launch(() => 6 * 7)?) as task", "pass", vec!["task"], vec!["take `as task` off".to_owned()]),
        // Every value of a `with` is named or none is, so names come off only together.
        (
            "launch(() => 1)? as one, launch(() => 2)? as two",
            "pass",
            vec!["one", "two"],
            vec![off("one"), off("two")],
        ),
        (
            "launch(() => 1)? as one, launch(() => 2)? as two",
            "stdout.print(two)",
            vec!["one", "two"],
            vec![alone.to_owned(), value.to_owned()],
        ),
        (
            "launch((inbox) => takes(inbox))? as taker, launch(() => 2)? as two",
            "taker.send(1) except Closed(): pass",
            vec!["two"],
            vec![alone.to_owned()],
        ),
        (
            "launch((inbox) => takes(inbox))? as taker, launch(() => 2)? as two",
            "pass",
            vec!["two"],
            vec![alone.to_owned()],
        ),
        ("launch(() => 1)?, launch(() => 2)?", "pass", vec![], vec![]),
        ("launch((inbox) => takes(inbox))? as taker", "taker.send(1) except Closed(): pass", vec![], vec![]),
    ] {
        let wrong: Vec<String> = wrong.into_iter().map(refused).collect();
        assert_eq!(said(line, body), (wrong, helps), "{line}");
    }
}

/// What's said names a type with the article it's said with: `Unit` starts with "you", so it's
/// "a Unit", where its first letter alone gave "an Unit". An interface a type parameter is held
/// to is named the same way, so `Usable` is "a `Usable`".
#[test]
fn a_type_is_named_with_the_article_it_is_said_with() {
    let program = "
        struct Unit:
            health = 10

        struct Owl:
            age = 1

        def main(stdout: Stdout):
            mut units = [Unit()]
            with units[0] as ref target:
                target.health -= 1
            with Owl() as owl:
                stdout.print(owl.age)
    ";
    let refused = |what: &str, at: &str| {
        format!("a `with` takes a source, which lends something for a block, but this is {what} @ {at}")
    };
    assert_eq!(problems(program), [refused("a Unit", "units[0]"), refused("an Owl", "Owl()")]);
    let bound = "
        interface Usable:
            def used(self) -> int

        def run[T: Usable](item: T) -> int:
            return item.used()

        def main(stdout: Stdout):
            stdout.print(run(1))
    ";
    assert_eq!(problems(bound), ["an int isn't a `Usable`: it has no `used(self) -> int` @ run(1)"]);
}

#[test]
fn what_a_with_lends_cant_be_given_back_or_yielded() {
    let gives = "this gives back `tx`, which its `with` lends only for its block";
    let returned = "def kept(store: Store) -> Tx:\n    with store.transaction() as tx:\n        return tx\n    return Tx(log='none')\n";
    assert_eq!(with_store(returned), [format!("{gives} @ tx")]);
    let in_a_list = "def kept(store: Store) -> list[Tx]:\n    with store.transaction() as tx:\n        return [Tx(log='new'), tx]\n    return []\n";
    assert_eq!(with_store(in_a_list), [format!("{gives} @ [Tx(log=\"new\"), tx]")]);
    let in_a_struct = "def kept(store: Store) -> Kept:\n    with store.transaction() as tx:\n        return Kept(tx=tx)\n    return Kept(tx=Tx(log='none'))\n";
    assert_eq!(with_store(in_a_struct), [format!("{gives} @ Kept(tx=tx)")]);
    let yielded =
        "def each(store: Store) -> Iterator[Tx]:\n    with store.transaction() as tx:\n        yield tx\n";
    assert_eq!(with_store(yielded), ["this yields `tx`, which its `with` lends only for its block @ tx"]);
    // A failure leaves every block it's made in, so it can't hold it either (fennec#2832).
    let failed = "error Leak:\n    Held(tx: Tx)\n\ndef kept(store: Store) fails Leak:\n    with store.transaction() as tx:\n        fail .Held(tx)\n";
    assert_eq!(
        with_store(failed),
        ["this fails with `tx`, which its `with` lends only for its block @ .Held(tx)"]
    );
}

#[test]
fn what_a_with_lends_cant_be_kept_outside_its_block() {
    let named = "def kept(store: Store) -> int:\n    mut outer = Tx(log='none')\n    with store.transaction() as tx:\n        outer = tx\n    return len(outer.log)\n";
    assert_eq!(with_store(named), [format!("this keeps `tx` in `outer`, which {OUTSIDE} @ tx")]);
    let appended = "def kept(store: Store) -> int:\n    mut outer = list[Tx]()\n    with store.transaction() as tx:\n        outer.append(tx)\n    return len(outer)\n";
    assert_eq!(with_store(appended), [format!("this puts `tx` in `outer`, which {OUTSIDE} @ tx")]);
    let in_a_dict = "def kept(store: Store) -> int:\n    mut outer = dict[str, Tx]()\n    with store.transaction() as tx:\n        outer['a'] = tx\n    return len(outer)\n";
    assert_eq!(with_store(in_a_dict), [format!("this keeps `tx` in `outer`, which {OUTSIDE} @ tx")]);
    let in_a_field = "def kept(store: Store) -> int:\n    mut holder = Kept(tx=Tx(log='none'))\n    with store.transaction() as tx:\n        holder.tx = tx\n    return len(holder.tx.log)\n";
    assert_eq!(with_store(in_a_field), [format!("this keeps `tx` in `holder`, which {OUTSIDE} @ tx")]);
    let beside_another = "def kept(store: Store) -> int:\n    mut holder = Kept(tx=Tx(log='none'))\n    mut total = 0\n    with store.transaction() as tx:\n        total, holder.tx = 1, tx\n    return total + len(holder.tx.log)\n";
    assert_eq!(with_store(beside_another), [format!("this keeps `tx` in `holder`, which {OUTSIDE} @ tx")]);
    // Through a second name, and a list made inside the block.
    let again = "def kept(store: Store) -> int:\n    mut outer = list[Tx]()\n    with store.transaction() as tx:\n        again = tx\n        mut inside = [again]\n        outer.extend(inside)\n    return len(outer)\n";
    assert_eq!(with_store(again), [format!("this puts `inside` in `outer`, which {OUTSIDE} @ inside")]);
    let looped = "def kept(store: Store) -> int:\n    mut outer = list[Tx]()\n    with store.transaction() as tx:\n        held = [tx, Tx(log='new')]\n        for each in held:\n            outer.append(each)\n    return len(outer)\n";
    assert_eq!(with_store(looped), [format!("this puts `each` in `outer`, which {OUTSIDE} @ each")]);
    let by_ref = "def kept(store: Store) -> int:\n    mut outer = list[Tx]()\n    with store.transaction() as tx:\n        keep(ref outer, tx)\n    return len(outer)\n";
    assert_eq!(with_store(by_ref), [format!("this puts `tx` in `outer`, which {OUTSIDE} @ tx")]);
    let arrow = "def kept(store: Store) -> int:\n    mut later: () -> int = () => 0\n    with store.transaction() as tx:\n        later = () => len(tx.log)\n    return later()\n";
    assert_eq!(
        with_store(arrow),
        [format!("this keeps `tx` in `later`, which {OUTSIDE} @ () => len(tx.log)")]
    );
    let sent = "def sent(store: Store, out: Sender[Tx]) fails Closed:\n    with store.transaction() as tx:\n        out.send(tx)?\n";
    assert_eq!(with_store(sent), [format!("this puts `tx` in `out`, which {OUTSIDE} @ tx")]);
}

/// A `shared` value is reached by every task and outlives any block, so it can't hold what a `with`
/// lent: not through a lock's name, even one taken inside the block, and not made from it.
#[test]
fn what_a_with_lends_cant_be_put_in_a_shared_value() {
    let shared_in = "a `shared` value's, which its `with` lends only for its block";
    let in_a_field = "def kept(store: Store) -> int:\n    shared holder = Kept(tx=Tx(log='none'))\n    with store.transaction() as tx:\n        lock holder as ref held:\n            held.tx = tx\n    lock holder as held:\n        return len(held.tx.log)\n";
    assert_eq!(with_store(in_a_field), [format!("this keeps `tx` in `held`, {shared_in} @ tx")]);
    let appended = "def kept(store: Store) -> int:\n    shared all = list[Tx]()\n    with store.transaction() as tx:\n        lock all as ref held:\n            held.append(tx)\n    lock all as held:\n        return len(held)\n";
    assert_eq!(with_store(appended), [format!("this puts `tx` in `held`, {shared_in} @ tx")]);
    let by_ref = "def kept(store: Store) -> int:\n    shared all = list[Tx]()\n    with store.transaction() as tx:\n        lock all as ref held:\n            keep(ref held, tx)\n    lock all as held:\n        return len(held)\n";
    assert_eq!(with_store(by_ref), [format!("this puts `tx` in `held`, {shared_in} @ tx")]);
    // Made inside the block, it can still be handed to a task that outlives it.
    let made_inside = "def kept(store: Store) -> int:\n    with store.transaction() as tx:\n        shared holder = Kept(tx=Tx(log='none'))\n        lock holder as ref held:\n            held.tx = tx\n    return 0\n";
    assert_eq!(with_store(made_inside), [format!("this keeps `tx` in `held`, {shared_in} @ tx")]);
    let made_from_it = "def kept(store: Store) -> int:\n    with store.transaction() as tx:\n        shared holder = Kept(tx=tx)\n        lock holder as held:\n            return len(held.tx.log)\n    return 0\n";
    assert_eq!(
        with_store(made_from_it),
        ["this puts `tx` in a `shared` value, which its `with` lends only for its block @ Kept(tx=tx)"]
    );
    // What's read from it can go in.
    let read = "def kept(store: Store) -> int:\n    shared holder = Kept(tx=Tx(log='none'))\n    with store.transaction() as tx:\n        lock holder as ref held:\n            held.tx = Tx(log=tx.log)\n        shared copy = Kept(tx=Tx(log=tx.log))\n        lock copy as held:\n            return len(held.tx.log)\n    return 0\n";
    assert_eq!(with_store(read), Vec::<String>::new());
}

#[test]
fn what_a_with_lends_is_used_freely_inside_its_block() {
    let fine = "def used(store: Store) -> int:\n    with store.transaction() as tx:\n        again = tx\n        mut inside = [tx, again]\n        inside.append(tx)\n        mut total = 0\n        count(ref total, tx)\n        made = Tx(log=tx.log)\n        return show(again) + len(inside) + total + len(made.log) + len(tx.log)\n    return 0\n";
    assert_eq!(with_store(fine), Vec::<String>::new());
    // What's read from it, and a value built from that, can leave.
    let read = "def read(store: Store) -> Tx:\n    with store.transaction() as tx:\n        return Tx(log=tx.log + '!')\n    return Tx(log='none')\n";
    assert_eq!(with_store(read), Vec::<String>::new());
    // A list made in the block can hold what it lends, but not what a `with` inside it lends.
    let nested = "def nested(store: Store) -> int:\n    with store.transaction() as tx:\n        mut seen = list[Tx]()\n        with store.transaction() as inner:\n            seen.append(tx)\n            seen.append(inner)\n        return len(seen)\n    return 0\n";
    assert_eq!(with_store(nested), [format!("this puts `inner` in `seen`, which {OUTSIDE} @ inner")]);
}

/// #2160's program: a file `fs.create` lends, given back and kept in a list made outside its block.
/// Both were let through, and a write through the file kept failed at run time.
#[test]
fn a_file_cant_be_kept_past_its_block() {
    let program = "
        from std.fs import File

        def kept(fs: Fs) -> File fails IoError:
            with fs.create('first.txt')? as file:
                file.write_line('in the block')?
                return file
            fail .Other(reason='not reached')

        def main(stdout: Stdout, fs: Fs) fails IoError:
            mut files = list[File]()
            with fs.create('second.txt')? as file:
                files.append(file)
            stdout.print(len(files))
            return
    ";
    assert_eq!(
        problems(program),
        [
            "this gives back `file`, which its `with` lends only for its block @ file",
            format!("this puts `file` in `files`, which {OUTSIDE} @ file").as_str(),
        ]
    );
}

/// What's made from a number read out of what a `with` lends holds none of it, whatever its type.
#[test]
fn whats_made_from_what_was_read_leaves_the_block() {
    let from = |ty: &str, value: &str| {
        with_store(&format!(
            "def made(n: int) -> Tx:\n    return Tx(log=str(n))\n\n\
             def apply(f: () -> int) -> int:\n    return f()\n\n\
             def counts(tx: Tx, n: int) -> Iterator[int]:\n    for k in range(n):\n        yield len(tx.log) + k\n\n\
             def out(store: Store, items: list[int], held: list[Tx]) -> {ty}:\n    \
             with store.transaction() as tx:\n        return {value}\n"
        ))
    };
    for (ty, value) in [
        ("Tx", "made(len(tx.log))"),
        ("Tx", "held[len(tx.log) - 2]"),
        ("Tx", "made(1) if len(tx.log) > 2 else made(2)"),
        ("Tx", "held.get(len(tx.log)) else made(len(tx.log))"),
        ("list[Tx]", "[made(n + len(tx.log)) for n in items]"),
        ("list[int]", "sorted(items, key=(n) => n * len(tx.log))"),
        ("int", "apply(() => len(tx.log))"),
        ("list[int]", "list(counts(tx, 2))"),
    ] {
        assert_eq!(from(ty, value), Vec::<String>::new(), "{value}");
    }
    let gives = "this gives back `tx`, which its `with` lends only for its block";
    for (ty, value) in [
        ("Tx", "tx if len(tx.log) > 2 else made(2)"),
        ("Tx", "[tx][0]"),
        ("Tx", "held.get(0) else tx"),
        ("list[Tx]", "[tx for _ in items]"),
    ] {
        assert_eq!(from(ty, value), [format!("{gives} @ {value}")]);
    }
}

/// A function or a generator that reads what a `with` lends is held to its block as that is, by
/// whatever name or in whatever value it leaves: it reads it when it runs, after the block's end.
#[test]
fn a_function_that_reads_what_a_with_lends_stays_in_its_block() {
    let from = |ty: &str, body: &str| {
        with_store(&format!(
            "struct Later:\n    run: () -> int\n\n\
             def same(f: () -> int) -> () -> int:\n    return f\n\n\
             def counts(tx: Tx, n: int) -> Iterator[int]:\n    for k in range(n):\n        yield len(tx.log) + k\n\n\
             def out(store: Store, items: list[int]) -> {ty}:\n    \
             with store.transaction() as tx:\n        tell = () => len(tx.log)\n        {body}\n"
        ))
    };
    let gives = |name: &str, value: &str| {
        format!("this gives back `{name}`, which its `with` lends only for its block @ {value}")
    };
    for (ty, name, value) in [
        ("() -> int", "tell", "tell"),
        ("() -> int", "tell", "same(tell)"),
        ("list[() -> int]", "tell", "[tell]"),
        ("Later", "tell", "Later(run=tell)"),
        ("Iterator[int]", "tx", "counts(tx, 2)"),
        ("Iterator[int]", "tx", "(n + len(tx.log) for n in items)"),
    ] {
        assert_eq!(from(ty, &format!("return {value}")), [gives(name, value)]);
    }
    let nested = "def told() -> int:\n            return len(tx.log)\n        return told";
    assert_eq!(from("() -> int", nested), [gives("told", "told")]);
    let named = "each = counts(tx, 2)\n        return each";
    assert_eq!(from("Iterator[int]", named), [gives("each", "each")]);
    let in_a_field = "held = Later(run=tell)\n        return held.run";
    assert_eq!(from("() -> int", in_a_field), [gives("held", "held.run")]);
    // Called inside the block, each gives a number, which leaves.
    let called = "each = counts(tx, 2)\n        held = Later(run=tell)\n        run = held.run\n        return tell() + sum(each) + run()";
    assert_eq!(from("int", called), Vec::<String>::new());
}

/// What a `with` lends is held to its block by whatever other name it goes under: a `case`'s, a
/// loop's, a failure's under `except`, or a `ref` to a place made outside the block, which is that
/// place. A nested function given one of those with `ref` can put what it reads there.
#[test]
fn another_name_for_what_a_with_lends_stays_in_its_block() {
    let given = |body: &str| {
        let body = body.lines().map(|line| format!("        {line}\n")).collect::<Vec<_>>().concat();
        with_store(&format!(
            "enum Seat:\n    Free\n    Taken(tx: Tx)\n\nerror Refused:\n    tx: Tx\n\n\
             def refuse(tx: Tx) -> int fails Refused:\n    if tx.log == '': fail Refused(tx)\n    return 1\n\n\
             def out(store: Store) fails Refused:\n    mut last = Tx(log='')\n    mut items = [last]\n    \
             mut by = {{'a': last}}\n    mut seat = Seat.Taken(last)\n    mut held = Kept(tx=last)\n    \
             with store.transaction() as tx:\n{body}    show(last) + len(items) + len(by)\n    \
             if seat == Seat.Free: _ = show(held.tx)\n"
        ))
    };
    let first = |body: &str| given(body).into_iter().next().unwrap_or_default();
    let kept =
        |name: &str, root: &str, at: &str| format!("this keeps `{name}` in `{root}`, which {OUTSIDE} @ {at}");
    let puts =
        |name: &str, root: &str, at: &str| format!("this puts `{name}` in `{root}`, which {OUTSIDE} @ {at}");
    for (body, said) in [
        (
            "match Seat.Taken(tx):\n    case .Taken(taken): last = taken\n    case .Free: pass",
            kept("taken", "last", "taken"),
        ),
        ("match (1, tx):\n    case (_, second): last = second", kept("second", "last", "second")),
        ("ref inner = held.tx\ninner = tx", kept("tx", "held", "tx")),
        ("for ref item in items: item = tx", kept("tx", "items", "tx")),
        ("for at, ref item in enumerate(items):\n    if at == 0: item = tx", kept("tx", "items", "tx")),
        ("for _, ref item in by.items(): item = tx", kept("tx", "by", "tx")),
        (
            "match seat:\n    case .Taken(ref taken): taken = tx\n    case .Free: pass",
            kept("tx", "seat", "tx"),
        ),
        ("_ = refuse(tx) except why:\n    last = why.tx\n    0", kept("why", "last", "why.tx")),
        (
            "_ = refuse(tx)?",
            "this can fail with `tx`, which its `with` lends only for its block @ refuse(tx)".to_owned(),
        ),
        ("def add(ref to: list[Tx]): to.append(tx)\nadd(ref items)", puts("add", "items", "add")),
    ] {
        assert_eq!(first(body), said, "{body}");
    }
    for fine in [
        "match Seat.Taken(tx):\n    case .Taken(taken): _ = show(taken)\n    case .Free: pass",
        "for ref item in items: item = Tx(log=tx.log)",
        "ref inner = held.tx\ninner.log = tx.log",
        "_ = refuse(tx) except why: show(why.tx)",
        "mut own = [tx]\nref mine = own[0]\nmine = tx\n_ = show(mine)",
        "def add(ref to: list[Tx]): to.append(Tx(log='own'))\nadd(ref items)",
        "mut sizes = [0]\ndef add(ref to: list[int]): to.append(show(tx))\nadd(ref sizes)\nlast = Tx(log=str(sizes))",
    ] {
        assert_eq!(
            given(fine).iter().filter(|said| said.contains("lends")).count(),
            0,
            "{fine}: {:?}",
            given(fine)
        );
    }
}

/// A number, text or bytes a source lends is a copy, with nothing for the block's end to finish,
/// so it leaves as any value does.
#[test]
fn a_plain_value_a_with_lends_is_a_copy() {
    let program = "
        def counted(items: list[int]) -> with int:
            lend len(items)

        def named() -> with str:
            lend 'ana'

        def count(items: list[int]) -> list[int]:
            mut kept = list[int]()
            with counted(items) as total:
                kept.append(total)
            with named() as name:
                kept.append(len(name))
            with counted(items) as total:
                return [total] + kept
            return kept
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

/// A channel's end, as the mailbox `with launch(...)` lends a task, is made to be handed to other
/// tasks: a hub may keep it past the block, and a send to it after that fails with `Closed`, which
/// the hub deals with. So it can leave its block, as `bench/server/chat.fen` hands each
/// connection's mailbox to its hub.
#[test]
fn a_channels_end_can_be_handed_on() {
    let program = "
        from std.concurrent import Closed, Crashed, Inbox, Sender

        enum Note:
            Joined(name: str, mailbox: Sender[str])

        def deliver(inbox: Inbox[str]) -> int:
            mut count = 0
            for _ in inbox:
                count += 1
            return count

        def attend(name: str, to_hub: Sender[Note]) fails Closed | Crashed:
            with launch((inbox) => deliver(inbox), inbox_size=4)? as mailbox:
                to_hub.send(.Joined(name=name, mailbox=mailbox))?
            return
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

/// An interface's `with` source runs from a generic function, which is copied for each type it's
/// called with. A method, of a generic type or with type parameters of its own, has no such copy,
/// so calling one there is refused where it's written, saying what to write instead.
#[test]
fn an_interfaces_source_runs_from_a_generic_function_not_a_method() {
    let types = "error Nope:\n    why: str\n\nstruct Tx:\n    log: str\n\n\
                 interface Database:\n    def transaction(self) -> with Tx fails Nope\n\n";
    let source = |rest: &str| problems(&format!("{types}{rest}"));
    let in_method = "struct Repo[D: Database]:\n    db: D\n\n    def saved(self) -> str fails Nope:\n        \
                     with self.db.transaction()? as tx:\n            return tx.log\n        return \"\"\n";
    assert_eq!(
        source(in_method),
        [
            "`transaction` is a `with` source of `D`'s interface, which runs from a generic function, not from a method like `Repo.saved` @ self.db.transaction()"
        ]
    );
    let own_parameter = "struct Repo:\n    name: str\n\n    def saved[D: Database](self, db: D) -> str fails Nope:\n        \
                         with db.transaction()? as tx:\n            return tx.log\n        return \"\"\n";
    assert_eq!(source(own_parameter).len(), 1, "{:?}", source(own_parameter));
    let in_function = "struct Repo[D: Database]:\n    db: D\n\n\
                       def saved[D: Database](repo: Repo[D]) -> str fails Nope:\n    \
                       with repo.db.transaction()? as tx:\n        return tx.log\n    return \"\"\n";
    let empty: [&str; 0] = [];
    assert_eq!(source(in_function), empty);
}

/// What's wrong in a block is what's wrong in a function's body, whichever block it is: a `with`
/// source's `except:`, an `except why:` and a `match`'s case are walked by each pass that walks
/// statements, as an `if`'s is.
#[test]
fn every_block_is_held_to_what_a_body_is() {
    let wrong = [
        "mut items = [1, 2]\nfor x in items:\n    items.append(x)\nstdout.print(items)\n",
        "mut items = [1, 2]\nfor ref x in items:\n    for ref y in items:\n        y += x\nstdout.print(items)\n",
        "mut items = [1, 2]\nfor i in range(2):\n    mut own = items\n    own.append(i)\nstdout.print(items)\n",
        "mut total = 0\nfor i in parallel(range(3)):\n    total += i\nstdout.print(total)\n",
        "mut count = 0\nstdout.print(sum(bump(ref count) for x in [1, 2]), count)\n",
        "if True:\n    y = 2\nstdout.print(y)\n",
        "x = 1\nx = 2\nstdout.print(x)\n",
        "x: Missing = 1\nstdout.print(x)\n",
        "x = missing(1)\nstdout.print(x)\n",
        "mut kept = list[int]()\nkept.append(\"a\")\nstdout.print(kept)\n",
        "break\n",
    ];
    let above = "error Fell:\n    n: int\n\ndef fall(n: int) fails Fell:\n    if n > 0: fail Fell(n)\n\ndef bump(ref n: int) -> int:\n    n += 1\n    return n\n\n";
    let main = "def main(stdout: Stdout):\n";
    let source = "def opening(stdout: Stdout) -> with int:\n    lend 1 except:\n";
    let opened = format!("\n{main}    with opening(stdout) as n: stdout.print(n)\n");
    let blocks = [
        (source.to_owned(), 8, opened),
        (format!("{main}    fall(1) except why:\n        stdout.print(why)\n"), 8, String::new()),
        (format!("{main}    match len(str(1)):\n        case 1:\n"), 12, "        case _: pass\n".to_owned()),
        (format!("{main}    if len(str(1)) == 1:\n"), 8, String::new()),
    ];
    for body in wrong {
        let written = |by: usize| -> String {
            let by = " ".repeat(by);
            body.lines().flat_map(|line| [by.as_str(), line, "\n"]).collect()
        };
        let plain = problems(&format!("{above}{main}{}", written(4)));
        assert!(!plain.is_empty(), "{body}");
        for (before, by, after) in &blocks {
            let found = problems(&format!("{above}{before}{}{after}", written(*by)));
            assert_eq!(found, plain, "{before}{body}");
        }
    }
}

/// One was checked, then stopped the build: a source is written in where its `with` is.
#[test]
fn a_function_inside_another_is_no_source() {
    let program = "
        def main(stdout: Stdout):
            def held(n: int) -> with int:
                lend n * 2
            with held(3) as twice:
                stdout.print(twice)
    ";
    assert_eq!(
        problems(program),
        ["a function inside another can't be a `with` source, as `held` is @ def held(n: int) -> with int"]
    );
}

/// A source written in where it's called checks again there, whatever the call is known to give it:
/// its parameters, what's lent and what the block left there hold anything their types say.
#[test]
fn a_source_written_in_knows_only_what_its_types_say() {
    let top = "struct Round:\n    size = 1\n\nstruct Square:\n    more = 9\n\nstruct Pen:\n    \
               shape: Round | Square = Round()\n\n";
    let written_in = |program: &str| -> Vec<String> {
        let mut module = fennec_syntax::parse(&format!("{top}{program}")).unwrap();
        let problems = fennec_check::check_and_resolve(&mut module).err().unwrap_or_default();
        problems.into_iter().map(|problem| problem.message).collect()
    };
    let none: [&str; 0] = [];
    let sizes = |body: &str, block: &str| {
        format!(
            "def sizes(ref size: int?, other: int?, stdout: Stdout) -> with int?:\n    {body}\n\n\
             def main(stdout: Stdout):\n    mut size: int? = 4\n    \
             with sizes(ref size, 5, stdout) as ref held:\n        {block}\n    stdout.print(size)\n"
        )
    };
    let shown = "stdout.print(held)";
    for (body, block) in [
        ("mut kept = other\n    kept = None\n    stdout.print(kept)\n    lend size", shown),
        ("mut kept = size\n    kept = None\n    stdout.print(kept)\n    lend size", shown),
        ("lend size", "mut own = held\n        own = None\n        stdout.print(own)"),
        (
            "lend size\n    mut kept = size\n    kept = 3\n    stdout.print(kept)",
            "held = None\n        stdout.print(held)",
        ),
        ("mut own: int? = other\n    own = 3\n    lend own", "held = None\n        stdout.print(held)"),
    ] {
        assert_eq!(written_in(&sizes(body, block)), none, "{body} / {block}");
    }
    // A field that's been checked, a generic source, which takes what's known for its own type, and
    // a check of a type in the block.
    let checked = "def shapes(ref shape: Round | Square) -> with Round | Square:\n    mut kept = shape\n    \
        kept = Square()\n    lend shape\n    shape = kept\n\n\
        def any_of[T](ref item: T) -> with T:\n    lend item\n\n\
        def main(stdout: Stdout):\n    mut pen = Pen()\n    if pen.shape is Round:\n        \
        with shapes(ref pen.shape) as ref held:\n            assert held is Round\n            held = Square()\n    \
        mut size: int? = 4\n    with any_of(ref size) as ref held: held += 1\n    stdout.print(pen, size)\n";
    assert_eq!(written_in(checked), none);
    // Names given in a block end with it.
    let again = "def lent[T](item: T) -> with T:\n    lend item\n\n\
        def main(stdout: Stdout):\n    with lent(1) as held:\n        text = held\n        \
        def twice(x: int) -> int: return x * 2\n        stdout.print(twice(text))\n    \
        with lent(\"a\") as held:\n        mut text = held\n        text += \"b\"\n        \
        def twice(x: str) -> str: return x + x\n        stdout.print(twice(text))\n    \
        text = 5.5\n    stdout.print(text)\n";
    assert_eq!(written_in(again), none);
    // What a source checked of its own ends where the block could have changed it.
    let ended = "def opened(ref pen: Pen) -> with Pen:\n    assert pen.shape is Round\n    lend pen\n    \
        _ = pen.shape.size\n\ndef main():\n    mut pen = Pen()\n    with opened(ref pen) as ref held: held.shape = Square()\n    _ = pen\n";
    assert_eq!(written_in(ended), ["a Round | Square has no field `size`"]);
}
