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
    // A task can crash. In a function whose failure has nowhere to go, one that says no `fails`
    // and isn't `main`, a `with launch(...)` with no `?` is refused where it's written: it stopped
    // the compiler, saying the function's own signature was wrong (first-hour pass 3).
    let launched = "from std.concurrent import Crashed\n\ndef work() -> int:\n    return 1\n\n\
                    def main() fails Crashed:\n    with launch(() => work()) as task:\n        pass\n";
    assert_eq!(problems(launched), Vec::<String>::new());
    let helper = |fails: &str, written: &str| {
        format!(
            "from std.concurrent import Crashed\n\ndef work() -> int:\n    return 1\n\n\
             def watched(){fails}:\n    with {written}:\n        pass\n\ndef main() fails Crashed:\n    watched(){}\n",
            if fails.is_empty() { "" } else { "?" }
        )
    };
    assert_eq!(
        problems(&helper("", "launch(() => work())")),
        ["a task can crash, and its failure passes up only with `?` @ launch(() => work())"]
    );
    assert_eq!(
        crate::helps(&helper("", "launch(() => work())")),
        ["add `?`, as `with launch(...)?:`, and say `fails Crashed` on `watched`"]
    );
    assert_eq!(problems(&helper(" fails Crashed", "launch(() => work())?")), Vec::<String>::new());
}

/// A task gives back no result, and a launch's `as` names the sending end of its inbox, so where
/// the task takes no inbox the name holds nothing. A problem where it's read says why, where it
/// said only "this is nothing" to someone who took `answer` for the task's `6 * 7`.
#[test]
fn a_launch_with_no_inbox_names_nothing_and_says_why_where_that_is_read() {
    let program = "
        from std.concurrent import Crashed

        def guess() -> int fails Crashed:
            with launch(() => 6 * 7)? as answer:
                return answer
            return 0

        def main(stdout: Stdout) fails Crashed:
            with launch(() => 6 * 7)? as answer:
                stdout.print(answer)
            stdout.print(guess()?)
    ";
    assert_eq!(
        problems(program),
        ["`guess` returns an int, but this is nothing @ answer", "printing this would show nothing @ answer"]
    );
    let why = "`answer` holds nothing: a task gives back no result, and `as` names the sending end of its inbox, which this task doesn't take. To get a value back, send it on a channel, as `with channel[int](size=1) as results:`";
    assert_eq!(crate::helps(program), [why, why]);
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
