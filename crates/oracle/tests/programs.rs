//! Small programs, each with what the oracle prints for it and how it ends.

use fennec_oracle::{Ended, Workdir, run_source_in, run_source_within};

/// Runs a program, with single quotes standing in for double ones and its indentation taken off,
/// in the folder the test runs in.
fn ran(text: &str) -> (String, Ended) {
    ran_in(text, Workdir::current())
}

/// Runs a program as `ran` does, in an empty folder at `/work`, which the disk is never looked at
/// for.
fn ran_in_work(text: &str) -> (String, Ended) {
    ran_in(text, Workdir::empty(std::path::Path::new("/work")))
}

fn prints_in_work(text: &str, expected: &str) {
    let (printed, ended) = ran_in_work(text);
    assert_eq!(ended, Ended::Exited(0), "it printed:\n{printed}");
    assert_eq!(printed, expected);
}

fn ran_in(text: &str, workdir: Workdir) -> (String, Ended) {
    let text = text.replace('\'', "\"");
    let indent = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let lines: Vec<&str> = text.lines().map(|line| line.get(indent..).unwrap_or("")).collect();
    let source = format!("{}\n", lines.join("\n").trim_matches('\n'));
    let outcome = run_source_in(&source, "test.fen", workdir);
    (String::from_utf8_lossy(&outcome.stdout).into_owned(), outcome.ended)
}

fn prints(text: &str, expected: &str) {
    let (printed, ended) = ran(text);
    assert_eq!(ended, Ended::Exited(0), "it printed:\n{printed}");
    assert_eq!(printed, expected);
}

#[test]
fn a_name_holds_its_own_value_and_ref_changes_yours() {
    prints(
        "
        struct Unit:
            name: str
            health = 100

        def heal_all(ref units: list[Unit]):
            for ref unit in units:
                unit.health += 10

        def main(stdout: Stdout):
            mut units = [Unit(name='Ana', health=50), Unit(name='Bo', health=70)]
            units[0].health -= 10
            heal_all(ref units)
            target = units[1]
            mut copied = units
            copied[0].health = 1
            stdout.print(units, target.health + 1, copied[0].health)
        ",
        "[Unit(name=\"Ana\", health=50), Unit(name=\"Bo\", health=80)] 81 1\n",
    );
}

/// A `ref` holds the place it was given, not a name to look up again, so a loop naming something
/// the same after leaves it reaching what it did (Fable's oracle audit, finding 5). Before, the
/// oracle found the loop's name instead: the first changed nothing, and the second stopped.
#[test]
fn a_ref_reaches_its_place_though_a_loop_names_something_the_same() {
    prints(
        "
        def main(stdout: Stdout):
            mut groups = [[1], [2]]
            ref first = groups[0]
            for groups in [[[9]]]:
                first.append(len(groups))
            stdout.print(groups)
            mut rows = [[1], [2]]
            for ref row in rows:
                for rows in [[[5, 5]]]:
                    row.append(len(rows))
            stdout.print(rows)
        ",
        "[[1, 1], [2]]\n[[1, 1], [2, 1]]\n",
    );
}

/// A nested `def` copies the names it reads when it's written, as an arrow function does, so it
/// runs after its call is over, kept past its loop's turn, held in a list and called from there,
/// calling itself, and in a method with `self` and a type parameter (Fable's oracle audit,
/// finding 7). A change to a name it reads after it's written is refused in check, since #2877.
#[test]
fn a_nested_def_reads_the_names_around_it_as_they_were_when_written() {
    prints(
        "
        struct Box[T]:
            item: T

            def doubled(self) -> list[T]:
                def twice() -> list[T]:
                    return [self.item, self.item]
                return twice()

        def adder(amount: int) -> (int) -> int:
            def add(n: int) -> int:
                return n + amount
            return add

        def countdown(n: int) -> list[int]:
            def down(at: int) -> list[int]:
                if at == 0:
                    return [0]
                return [at] + down(at - 1)
            return down(n)

        def main(stdout: Stdout):
            stdout.print(adder(2)(5))
            mut last = adder(0)
            for turn in range(3):
                def shown(n: int) -> int:
                    return n + turn * 10
                last = shown
            stdout.print(last(1))
            mut made = list[(int) -> int]()
            for turn in [1, 2]:
                def scaled(n: int) -> int:
                    return n * turn
                made.append(scaled)
            stdout.print(made[0](10), made[1](10))
            stdout.print(countdown(3), Box[str](item='x').doubled())
        ",
        "7\n21\n10 20\n[3, 2, 1, 0] [\"x\", \"x\"]\n",
    );
}

/// What a method is called on is read before its arguments, left to right, as
/// `docs/decisions.md` says, and a closure before its own: an argument that changes it, like
/// `tally.show(tally.grow())`, leaves the call made on it as it was. What it prints is what the
/// compiled program prints.
#[test]
fn a_call_reads_what_it_is_made_on_before_its_arguments() {
    prints(
        "
        struct Box:
            items: list[int]
            count: int

            def show(self, given: int) -> str:
                return f'{self.items} {self.count} {given}'

            def grow(ref self) -> int:
                self.items.append(9)
                self.count += 1
                return self.count

            def again(ref self) -> str:
                return self.show(self.grow())

        struct Pair:
            left: Box
            right: int

            def shown(self, given: int) -> str:
                return f'{self.left.count} {self.right} {given}'

        def swap(ref called: (int) -> int) -> int:
            first = called(0)
            called = (x) => x * 10
            return first

        def main(stdout: Stdout):
            mut tally = Box(items=[1], count=0)
            stdout.print(tally.show(tally.grow()))
            stdout.print(tally.show(given=tally.grow()))
            stdout.print(tally.again(), tally.count)
            stdout.print(tally.show(0) + ' ' + tally.show(tally.grow()))
            stdout.print(tally.show(tally.grow()).upper(), tally.count)
            mut pair = Pair(left=Box(items=[], count=0), right=7)
            stdout.print(pair.shown(pair.left.grow()))
            stdout.print(pair.left.show(pair.left.grow()))
            mut boxes = [Box(items=[], count=0)]
            stdout.print(boxes[0].show(boxes[0].grow()))
            mut called: (int) -> int = (x) => x + 1
            stdout.print(called(swap(ref called)), called(1))
            return
        ",
        "[1] 0 1\n\
         [1, 9] 1 2\n\
         [1, 9, 9] 2 3 3\n\
         [1, 9, 9, 9] 3 0 [1, 9, 9, 9] 3 4\n\
         [1, 9, 9, 9, 9] 4 5 5\n\
         0 7 1\n\
         [9] 1 2\n\
         [] 0 1\n\
         2 10\n",
    );
}

/// `case .Button(ref clicks):` changes a field of what the `match` is over, a place reached
/// through a `ref` parameter and an index here: the name holds a copy, put back where the case
/// ends, however it ends, a failure included. A `ref` name matched again with `ref` puts its own
/// change back first. What it prints is what the compiled program printed.
#[test]
fn a_case_with_ref_changes_the_field_it_names() {
    prints(
        "
        enum Kind:
            Button(clicks: int)
            Label(text: str)
            Slider(at: int, most: int)

        struct Widget:
            name: str
            kind: Kind

        enum Named:
            Leaf(name: str)
            Pair(left: Named, right: Named, tags: list[str])

        error Refused:
            code: int

        def click(ref widgets: list[Widget], at: int):
            match widgets[at].kind:
                case .Button(ref clicks):
                    clicks += 1
                case .Slider(ref pos, most):
                    if pos < most:
                        pos += 10
                case .Label(ref text):
                    text += '?'

        def slide(ref kind: Kind) fails Refused:
            match kind:
                case .Slider(ref pos, ref most):
                    most += 1
                    pos += 5
                    if pos > 6:
                        fail Refused(code=pos)
                case _:
                    pass

        def main(stdout: Stdout):
            mut widgets = [
                Widget(name='go', kind=.Button(0)),
                Widget(name='vol', kind=.Slider(at=1, most=50)),
                Widget(name='hi', kind=.Label('hello')),
            ]
            for at in range(3):
                click(ref widgets, at)
            click(ref widgets, 0)
            stdout.print(widgets)
            mut tree = Named.Pair(left=.Leaf('a'), right=.Leaf('c'), tags=['t'])
            match tree:
                case .Pair(left=ref left, right=_, tags=ref tags):
                    tags.append('u')
                    match left:
                        case .Leaf(ref name):
                            name += '!'
                        case _:
                            pass
                case _:
                    pass
            stdout.print(tree)
            mut kind = Kind.Slider(at=1, most=9)
            slide(ref kind) except why:
                stdout.print(f'{why}')
            stdout.print(kind)
            slide(ref kind) except why:
                stdout.print(f'{why}')
            stdout.print(kind)
        ",
        "[Widget(name=\"go\", kind=Kind.Button(clicks=2)), Widget(name=\"vol\", kind=Kind.Slider(at=11, most=50)), \
         Widget(name=\"hi\", kind=Kind.Label(text=\"hello?\"))]\n\
         Named.Pair(left=Named.Leaf(name=\"a!\"), right=Named.Leaf(name=\"c\"), tags=[\"t\", \"u\"])\n\
         Kind.Slider(at=6, most=10)\nRefused(code=11)\nKind.Slider(at=11, most=11)\n",
    );
}

/// A `ref` case is put back into the place it matched however it's written: three `match`es deep,
/// a part given a whole new value, parts named out of their fields' order or left out, a `ref`
/// name a parameter the place reads has too, a guard reading a `ref` name, and a body that changes
/// an index of the place. The compiled program put several of these back wrong, or stopped
/// building, until the checker's fix; these are its programs, and what it prints now
/// (`llvm::refs::a_ref_case_is_put_back_where_it_matched_however_it_s_written`).
#[test]
fn a_ref_case_is_put_back_where_it_matched_however_it_s_written() {
    prints(
        "
        enum Named:
            Leaf(name: str)
            Pair(left: Named, tags: list[str])

        def main(stdout: Stdout):
            mut tree = Named.Pair(left=.Pair(left=.Leaf(name='a'), tags=[]), tags=[])
            match tree:
                case .Pair(left=ref left, tags=_):
                    match left:
                        case .Pair(left=ref inner, tags=_):
                            match inner:
                                case .Leaf(ref name):
                                    name += '!'
                                case _:
                                    pass
                        case _:
                            pass
                case _:
                    pass
            stdout.print(tree)
            mut other = Named.Pair(left=.Leaf(name='b'), tags=['t'])
            match other:
                case .Pair(tags=ref tags, left=ref left):
                    tags.append('u')
                    left = .Leaf(name='replaced')
                case _:
                    pass
            stdout.print(other)
        ",
        "Named.Pair(left=Named.Pair(left=Named.Leaf(name=\"a!\"), tags=[]), tags=[])\n\
         Named.Pair(left=Named.Leaf(name=\"replaced\"), tags=[\"t\", \"u\"])\n",
    );
    prints(
        "
        enum Kind:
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
    );
    prints(
        "
        enum Slot:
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
    );
}

/// A `ref` case is put back with its own names, past names inside its body that a `ref` name has
/// too, a loop's, a nested function's parameter or a `with`'s, and from an `except` block. This is
/// the program the checker's fix came with, and what the compiled program prints with its fix.
#[test]
fn a_ref_case_is_put_back_past_names_inside_it() {
    prints(
        "
        enum Kind:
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
    );
}

/// A failure leaving a `ref` case from a `?` in a `while` condition or after `and` puts it back
/// with its own names, not a loop's or an inner case's. This is the program the checker's fix came with, and
/// what the compiled program prints with its fix.
#[test]
fn a_ref_case_left_by_a_failure_is_put_back_with_its_own_names() {
    prints(
        "
        error Oops:
            code: int

        enum Kind:
            Slider(value: int)
            Empty

        enum Named:
            Leaf(name: str)
            Pair(left: Named, name: str)

        def small(count: int) -> bool fails Oops:
            if count > 1:
                fail Oops(code=count)
            return count < 1

        def bump(ref kind: Kind) fails Oops:
            match kind:
                case .Slider(ref value):
                    value = 100
                    for value in [5]:
                        while small(value)?:
                            pass
                case _:
                    pass

        def renamed(ref named: Named, deep: bool) fails Oops:
            match named:
                case .Pair(ref left, ref name):
                    name = 'outer'
                    match left:
                        case .Leaf(ref name):
                            name = 'inner'
                            if deep and small(7)?:
                                pass
                        case _:
                            pass
                case _:
                    pass

        def main(stdout: Stdout):
            mut kind = Kind.Slider(value=0)
            bump(ref kind) except why:
                stdout.print(why.code)
            mut named = Named.Pair(left=.Leaf(name='a'), name='b')
            renamed(ref named, deep=True) except why:
                stdout.print(why.code)
            stdout.print(kind, named)
        ",
        "5\n7\nKind.Slider(value=100) Named.Pair(left=Named.Leaf(name=\"inner\"), name=\"outer\")\n",
    );
}

/// A copy changed after it was made from another, or after it was sent to a task, changes alone,
/// at every level: a list, a list of lists, tuples in a list, a set, a dict of lists, a struct and
/// a struct of structs, lists and dicts. So do an argument, a `for ref` loop's list and what an
/// arrow captured, while a `ref` argument changes its caller's. The oracle shares a value's parts
/// between its copies until one is changed, and this holds it to the compiled program, which
/// printed the same at 1, 4 and 8 threads (`workers/copies_changed_after_sharing.fen`).
#[test]
fn a_copy_changed_after_sharing_changes_alone() {
    let (printed, ended) =
        ran(include_str!("../../fennec/tests/fixtures/workers/copies_changed_after_sharing.fen"));
    assert_eq!(ended, Ended::Exited(0), "{printed}");
    assert_eq!(printed, include_str!("../../fennec/tests/fixtures/workers/copies_changed_after_sharing.out"));
}

/// A value nested 200,000 deep, as `fennec-fuzz` writes them, is made, copied, compared, printed
/// and let go of: making one level a time copies nothing below it, and letting go of it takes
/// a little stack. One nested deeper than a walk through it may go on its thread's stack is
/// refused where it's printed. What it prints is what the compiled program printed.
#[test]
fn a_value_nested_200000_deep_is_made_and_let_go_of() {
    prints(
        "
        enum Node:
            Leaf(name: str)
            Branch(label: str, children: list[Node])

        def deep(depth: int, label: str) -> Node:
            mut node = Node.Leaf(name=label)
            for _ in range(depth):
                node = .Branch(label=label, children=[node])
            return node

        def depth_of(node: Node) -> int:
            mut count = 0
            mut at = node
            while True:
                match at:
                    case .Branch(children=children):
                        count += 1
                        at = children[0]
                    case .Leaf():
                        return count

        def main(stdout: Stdout):
            tall = deep(200000, 'hé🦊')
            mut kept = tall
            stdout.print(depth_of(kept), kept == tall)
            kept = deep(3, 'x')
            stdout.print(depth_of(tall), depth_of(kept), kept == tall)
            small = deep(20000, 'a')
            stdout.print(len(f'{small}'))
        ",
        "200000 True\n200000 3 False\n700019\n",
    );
    let (_, ended) = ran("
        enum Node:
            Leaf(name: str)
            Branch(label: str, children: list[Node])

        def main(stdout: Stdout):
            mut node = Node.Leaf(name='a')
            for _ in range(300000):
                node = .Branch(label='a', children=[node])
            stdout.print(node)
        ");
    assert_eq!(ended, Ended::PastBudget("ran too long: a value nested too deeply".to_owned()));
}

#[test]
fn except_handles_the_failure_of_its_call() {
    prints(
        "
        error Missing:
            name: str

        def find(names: list[str], name: str) -> int fails Missing:
            for at, each in enumerate(names):
                if each == name:
                    return at
            fail Missing(name)

        def main(stdout: Stdout):
            names = ['ash', 'kit']
            found = find(names, 'kit') except why:
                stdout.print('no', why)
                -1
            stdout.print(found)
            lost = find(names, 'vex') except why:
                case Missing(name):
                    stdout.print('missing', name)
                    -1
            stdout.print(lost)
        ",
        "1\nmissing vex\n-1\n",
    );
}

/// A key a dict doesn't have stops the program with what compiled code says, wherever it's read,
/// popped or changed in place, naming the key as it shows inside a collection.
/// `else` is for what's missing: a failure that a `?` passes up on the way to it isn't, and leaves.
#[test]
fn a_failure_inside_what_an_else_ends_leaves() {
    prints(
        "
        error Bad:
            why: str

        def check(at: int) -> int fails Bad:
            if at == 2:
                fail Bad('two')
            return at

        def found(at: int) -> int fails Bad:
            nums = [7, 8, 9]
            return nums.get(check(at)?) else 4

        def main(stdout: Stdout):
            for at in [1, 5, 2]:
                got = found(at) except why:
                    stdout.print(why)
                    continue
                stdout.print(got)
        ",
        "8\n4\nBad(why=\"two\")\n",
    );
}

#[test]
fn a_missing_key_says_the_dict_has_no_key() {
    for (body, said_first) in [
        (
            "ages = {'ann': 3}\n    stdout.print(ages['bo'])",
            "error: the dict has no key \"bo\"\n --> test.fen:3:18",
        ),
        (
            "mut ages = {'ann': 3}\n    ages['bo'] += 1\n    stdout.print(ages)",
            "error: the dict has no key \"bo\"\n --> test.fen:3:5",
        ),
        (
            "ages = {(1, 'a'): 3}\n    stdout.print(ages[(2, 'b')])",
            "error: the dict has no key (2, \"b\")\n --> test.fen:3:18",
        ),
        (
            "mut ages = {'ann': 3}\n    birthday(ref ages['bo'])\n    stdout.print(ages)",
            "error: the dict has no key \"bo\"\n --> test.fen:3:18",
        ),
    ] {
        let (printed, ended) = ran(&format!(
            "def main(stdout: Stdout):\n    {body}\n\ndef birthday(ref age: int):\n    age += 1\n"
        ));
        assert_eq!(printed, "", "{body}");
        let Ended::Stopped(said) = ended else { panic!("{body}: {ended:?}") };
        assert!(said.starts_with(said_first), "{body}: {said}");
    }
}

/// `assert load(text) fails Oops(line=3)` holds when the call fails with what the pattern
/// matches. One that gives a value or fails with something else stops the program at what's
/// asserted, as a plain `assert` does, and as the built program does (`fixtures/assert_fails.fen`).
#[test]
fn an_assert_that_something_fails_holds_only_for_the_failure_its_pattern_matches() {
    let program = "
        error Oops:
            line: int

        def load(text: str) -> int fails Oops:
            if text == 'bad': fail Oops(line=3)
            return len(text)

        def main(stdout: Stdout):
        ";
    let (printed, ended) = ran(&format!(
        "{program}    assert load('bad') fails Oops(line=3)\n            assert load('bad') fails Oops()\n            stdout.print('held')\n"
    ));
    assert_eq!((printed.as_str(), ended), ("held\n", Ended::Exited(0)));
    for asserted in ["load('good') fails Oops()", "load('bad') fails Oops(line=4)", "len('ab') == 3"] {
        let (printed, ended) = ran(&format!("{program}    assert {asserted}\n"));
        assert_eq!(printed, "", "{asserted}");
        let Ended::Stopped(said) = ended else { panic!("{asserted}: {ended:?}") };
        assert!(said.starts_with("error: this assertion failed\n --> test.fen:9:12"), "{asserted}: {said}");
    }
}

#[test]
fn a_failure_out_of_main_stops_the_program_with_exit_code_1() {
    let (printed, ended) = ran("
        error Broken:
            reason: str

        def main(stdout: Stdout):
            stdout.print('before')
            fail Broken('on purpose')
        ");
    assert_eq!(printed, "before\n");
    let Ended::Stopped(said) = ended else { panic!("{ended:?}") };
    assert!(
        said.starts_with("error: `main` failed: Broken(reason=\"on purpose\")\n --> test.fen:6:5"),
        "{said}"
    );
}

/// A failure a launched task passes up out of `main` names where it was made, in the task, and a
/// task's crash passed up names no place, as compiled code's stops do. Before, both named the
/// `with launch` they came out of.
#[test]
fn a_failure_out_of_a_task_names_where_it_was_made() {
    let (printed, ended) = ran("
        from std.concurrent import Crashed

        error Late:
            by: int

        def slow() fails Late:
            fail Late(by=1)

        def main(stdout: Stdout) fails Late | Crashed:
            with launch(() => slow())?:
                stdout.print('launched')
        ");
    assert_eq!(printed, "launched\n");
    let Ended::Stopped(said) = ended else { panic!("{ended:?}") };
    assert!(said.starts_with("error: `main` failed: Late(by=1)\n --> test.fen:7:5"), "{said}");
    let (printed, ended) = ran("
        from std.concurrent import Crashed

        def crashes(stdout: Stdout):
            limits = [1, 2, 3]
            stdout.print(limits[len(limits) + 40])

        def main(stdout: Stdout) fails Crashed:
            with launch(() => crashes(stdout))?:
                stdout.print('launched')
        ");
    assert_eq!(printed, "launched\n");
    let Ended::Stopped(said) = ended else { panic!("{ended:?}") };
    assert!(
        said.contains("error: `main` failed: the task crashed\n  Crashed(reason=\"the task crashed\")\n"),
        "{said}"
    );
    assert!(!said.contains("-->"), "{said}");
}

/// A failure that stops the program shows its notes after it, a line each, as compiled code does,
/// out of `main` and through `.expect`, whose stop says it was expected to succeed. `max` and
/// `min` of an empty list say so in compiled code's words.
#[test]
fn a_stop_shows_a_failures_notes_and_says_what_compiled_code_says() {
    let program = "
        error Missing:
            path: str

        def load(path: str) -> int fails Missing:
            mut missing = Missing(path=path)
            missing.add_note('looked everywhere')
            fail missing

        def main(stdout: Stdout) fails Missing:
            WHAT
        ";
    let stops = [
        (
            "stdout.print(load('x')?)",
            "error: `main` failed: Missing(path=\"x\")\nnote: looked everywhere\n --> test.fen:7:5",
        ),
        (
            "stdout.print(load('x').expect('x is there'))",
            "error: this was expected to succeed (x is there), but it failed: Missing(path=\"x\")\nnote: looked everywhere\n  --> test.fen:10:18",
        ),
        ("stdout.print(max([1][1:]))", "error: `max` of an empty list\n  --> test.fen:10:18"),
        ("stdout.print(min([1][1:]))", "error: `min` of an empty list\n  --> test.fen:10:18"),
    ];
    for (what, stop) in stops {
        let (_, ended) = ran(&program.replace("WHAT", what));
        let Ended::Stopped(said) = ended else { panic!("{what}: {ended:?}") };
        assert!(said.starts_with(stop), "{what}: {said}");
    }
}

#[test]
fn an_int_that_overflows_stops_the_program() {
    let (printed, ended) = ran("
        def factorial(n: int) -> int:
            if n <= 1: return 1
            return n * factorial(n - 1)

        def main(stdout: Stdout):
            stdout.print(factorial(20))
            stdout.print(factorial(21))
        ");
    assert_eq!(printed, "2432902008176640000\n");
    assert!(matches!(&ended, Ended::Stopped(said) if said.contains("overflows an int")), "{ended:?}");
}

/// `f32(x)` of a finite float past an `f32`'s largest stops the program, in compiled code's words,
/// where one that rounds to the largest, NaN and infinity convert without a word.
#[test]
fn an_f32_of_a_float_past_its_largest_stops_the_program() {
    prints(
        "
        from std.math import INFINITY, NAN

        def main(stdout: Stdout):
            stdout.print(f32(3.4028235e38), f32(NAN), f32(-INFINITY), f32(3.0e38) * f32(3.0e38))
        ",
        "3.4028235e+38 nan -inf inf\n",
    );
    let (printed, ended) = ran("
        def main(stdout: Stdout):
            x = -1e300
            stdout.print('before')
            stdout.print(f32(x))
        ");
    assert_eq!(printed, "before\n");
    assert!(
        matches!(&ended, Ended::Stopped(said) if said.starts_with(
            "error: it doesn't fit in f32, which holds -3.4028235e+38 to 3.4028235e+38: -1e+300\n"
        )),
        "{ended:?}"
    );
}

/// A `-` in front of a written number is part of the number, so the least each size holds can be
/// written out, alone, in a list, as an argument and as a field's default (Fable's oracle audit,
/// finding 1). Before, `128` was held to an `i8` before the `-` was applied, and stopped.
#[test]
fn the_least_of_each_size_written_out_is_that_number() {
    prints(
        "
        struct Low:
            least: i16 = -32768

        def shown(n: i8) -> str:
            return f'{n}'

        def main(stdout: Stdout):
            least: i8 = -128
            stdout.print(least)
            lows: list[i8] = [-128, 127]
            stdout.print(lows)
            stdout.print(shown(-128))
            stdout.print(Low().least)
            word: i32 = -2147483648
            stdout.print(word)
            stdout.print(-7)
        ",
        "-128\n[-128, 127]\n-128\n-32768\n-2147483648\n-7\n",
    );
}

/// The oracle checks a program with the checker compiled code is checked with, so a `list[int]`
/// passed with `ref` where a `list[int?]` is changed is refused before it runs, in the checker's
/// words (#2596).
#[test]
fn a_ref_argument_that_holds_less_is_refused_before_it_runs() {
    let (printed, ended) = ran("
        def add_missing(ref items: list[int?]):
            items.append(None)
            return

        def main(stdout: Stdout):
            mut numbers = [1, 2]
            add_missing(ref numbers)
            total = numbers[2] + 1
            stdout.print(numbers, total)
            return
        ");
    assert_eq!(printed, "");
    assert!(
        matches!(&ended, Ended::Invalid(said) if said.contains("so it could put in what this, a list[int], can't hold")),
        "{ended:?}"
    );
}

/// The oracle checks a program with the checker compiled code is checked with, so a channel's
/// `Sender[int]` given where a `Sender[int?]` goes is refused before it runs, in the checker's
/// words, and the `None` it would send is never read as an int.
#[test]
fn a_channels_end_given_a_wider_type_is_refused_before_it_runs() {
    let (printed, ended) = ran("
        from std.concurrent import Sender, channel

        def send_missing(out: Sender[int?]) -> str:
            out.send(None) except why:
                return f\"{why}\"
            return \"sent\"

        def main(stdout: Stdout):
            with channel[int](4) as numbers:
                said = send_missing(numbers.sender())
                got = numbers.receive() else 0
                stdout.print(said, got + 1)
            return
        ");
    assert_eq!(printed, "");
    assert!(
        matches!(&ended, Ended::Invalid(said) if said.contains("`out` should be a Sender[int?], but this is a Sender[int]")),
        "{ended:?}"
    );
}

/// A function that can't fail, given where one that `fails E` goes, runs as itself, as compiled
/// code runs it (`llvm::failures::a_function_that_cant_fail_runs_where_one_that_fails_goes`).
#[test]
fn a_function_that_cant_fail_runs_where_one_that_fails_goes() {
    let outcome = run_source_in(
        include_str!("../../fennec/tests/fixtures/no_fail_fits_fails.fen"),
        "test.fen",
        Workdir::current(),
    );
    assert_eq!(outcome.ended, Ended::Exited(0), "{}", String::from_utf8_lossy(&outcome.stdout));
    assert_eq!(
        String::from_utf8_lossy(&outcome.stdout),
        include_str!("../../fennec/tests/fixtures/no_fail_fits_fails.out")
    );
}

/// A generator held in a name fails through its loop as what it fails with, in a function that fails
/// with a union of errors, as compiled code does since #2086.
#[test]
fn a_named_generator_s_failure_passes_up_as_its_own_into_a_union() {
    prints(NAMED_GENERATOR_LOOP_UNION, "1\nShut(name=\"other\")\n");
    prints(NAMED_GENERATOR_COMPREHENSION_UNION, "Shut(name=\"other\")\n");
    prints(NAMED_GENERATOR_GIVEN_TWICE_UNION, "1\nShut(name=\"second\")\n");
    prints(NAMED_GENERATOR_ZIPPED_UNION, "Shut(name=\"other\")\n");
    prints(NAMED_GENERATOR_LISTED_UNION, "Shut(name=\"listed\")\n");
    prints(GENERATOR_OVER_A_FAILING_ONE_UNION, "10\nShut(name=\"inner\")\n");
    prints(GENERATOR_THROUGH_A_GENERIC_UNION, "1\nShut(name=\"generic\")\n");
    prints(GENERATORS_KEPT_IN_A_LIST_UNION, "1\nShut(name=\"held\")\n");
    prints(GENERATORS_JOINED_UNION, "n0, n1, n2\nShut(name=\"joined\")\n");
}

const NAMED_GENERATOR_LOOP_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut | Wrapped:
    kept = other("other")?
    for each in kept:
        stdout.print(each)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const NAMED_GENERATOR_COMPREHENSION_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut | Wrapped:
    kept = other("other")?
    items = [each for each in kept]
    stdout.print(items)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const NAMED_GENERATOR_GIVEN_TWICE_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut | Wrapped:
    mut kept = other("first")?
    kept = other("second")?
    for each in kept:
        stdout.print(each)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const NAMED_GENERATOR_ZIPPED_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def made(name: str) -> Iterator[int] fails Shut:
    yield 10
    yield 20

def run(stdout: Stdout) fails Shut | Wrapped:
    kept = other("other")?
    for step, item in zip(made("made")? from Wrapped(why="zip"), [each for each in kept]):
        stdout.print(step, item)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const NAMED_GENERATOR_LISTED_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut | Wrapped:
    kept = other("listed")?
    stdout.print(list(kept))

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const GENERATOR_OVER_A_FAILING_ONE_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def outer() -> Iterator[int] fails Shut | Wrapped:
    for each in other("inner")?:
        yield each * 10

def run(stdout: Stdout) fails Shut | Wrapped:
    for each in outer()?:
        stdout.print(each)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const GENERATOR_THROUGH_A_GENERIC_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def same[T](value: T) -> T:
    return value

def run(stdout: Stdout) fails Shut | Wrapped:
    kept = same(other("generic")?)
    for each in kept:
        stdout.print(each)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const GENERATORS_JOINED_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def shown(n: int) -> str fails Wrapped:
    if n > 2:
        fail Wrapped(why=f"n{n}")
    return f"n{n}"

def run(stdout: Stdout) fails Shut | Wrapped:
    stdout.print(", ".join(shown(n)? for n in [0, 1, 2]))
    joined = ", ".join(f"{each}" for each in other("joined")?)
    stdout.print(joined)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const GENERATORS_KEPT_IN_A_LIST_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut | Wrapped:
    held = [other("held")?]
    for kept in held:
        for each in kept:
            stdout.print(each)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

#[test]
fn a_generator_and_its_reader_take_turns() {
    prints(
        "
        def countdown(out: Stdout, start: int) -> Iterator[int]:
            out.print('counting')
            mut n = start
            while n > 0:
                yield n
                n -= 1
            return out.print('liftoff')

        def naturals() -> Iterator[int]:
            mut n = 0
            while True:
                yield n
                n += 1

        def main(stdout: Stdout):
            for n in countdown(stdout, 2):
                stdout.print('got', n)
            stdout.print(any(n > 1 for n in naturals()), list(enumerate(n * 2 for n in range(2))))
        ",
        "counting\ngot 2\ngot 1\nliftoff\nTrue [(0, 0), (1, 2)]\n",
    );
}

/// A generator is used once: a second use the checker can't see, in a later round of a loop,
/// stops the program where it's written, as compiled code's does (`docs/language.md`, "A
/// generator is used once"; Fable's oracle audit, finding 3). Before, it went on as an empty one.
#[test]
fn a_generator_used_a_second_time_stops_the_program_where_it_is_written() {
    let twice = |reads: &str| {
        let program = format!(
            "
            def evens(limit: int) -> Iterator[int]:
                for n in range(limit):
                    if n % 2 == 0:
                        yield n

            def main(stdout: Stdout):
                made = evens(6)
                found = (n for n in [1, 2, 3, 4] if n % 2 == 0)
                for round_number in range(2):
                    {reads}
            "
        );
        let (printed, ended) = ran(&program);
        let Ended::Stopped(said) = ended else { panic!("{reads}: {ended:?}") };
        (printed, said)
    };
    let (printed, said) = twice("stdout.print(sum(found) + round_number)");
    assert_eq!(printed, "6\n");
    assert!(said.starts_with("error: this generator has already been used\n  --> test.fen:10:26"), "{said}");
    let (printed, said) = twice("stdout.print(list(made))");
    assert_eq!(printed, "[0, 2, 4]\n");
    assert!(said.starts_with("error: this generator has already been used\n  --> test.fen:10:27"), "{said}");
    let (printed, said) = twice("for at, n in enumerate(made): stdout.print(at, n)");
    assert_eq!(printed, "0 0\n1 2\n2 4\n");
    assert!(said.starts_with("error: this generator has already been used\n  --> test.fen:10:32"), "{said}");
    let (printed, said) = twice("for n in made: stdout.print(n)");
    assert_eq!(printed, "0\n2\n4\n");
    assert!(said.starts_with("error: this generator has already been used\n  --> test.fen:10:18"), "{said}");
}

/// A loop's generator wraps what it fails with in the loop's `? from Wrap(...)` as it passes up,
/// and one made right inside `enumerate` or `zip` is the loop's too, let go as the loop is: the
/// oracle prints what the compiled program prints since #2041.
#[test]
fn a_loop_wraps_its_generator_s_failure_and_owns_one_inside_enumerate_or_zip() {
    prints(GENERATOR_WRAPPED, "closing wrapped\nOops(code=91) [\"Shut(name=\\\"wrapped\\\")\"]\n");
    prints(GENERATOR_ENUMERATED, "closing enumerated\nOops(code=91) [\"Shut(name=\\\"enumerated\\\")\"]\n");
    prints(
        GENERATOR_WRAPPED_IN_WITH,
        "closing wrapped\nfailed outer\nOops(code=91) [\"Shut(name=\\\"wrapped\\\")\"]\n",
    );
    prints(
        GENERATOR_ENUMERATED_IN_WITH,
        "closing enumerated\nfailed outer\nOops(code=91) [\"Shut(name=\\\"enumerated\\\")\"]\n",
    );
    prints(GENERATOR_WRAPPED_BREAK, "closing broken\nbroken Wrapped(why=\"the break\")\n");
    prints(GENERATOR_ZIPPED, "closing zipped\nzipped Shut(name=\"zipped\") []\n");
    prints(
        GENERATORS_ZIPPED_BOTH,
        "closing second\nclosing first\nShut(name=\"second\") [\"Shut(name=\\\"first\\\")\"]\n",
    );
    prints(GENERATOR_ZIPPED_IN_ORDER, "first\nsecond\nfirst second\n");
    prints(GENERATOR_ZIPPED_IN_ORDER_IN_WITH, "first\nchecked second\nsecond\nfirst second\nclosed outer\n");
    prints(GENERATOR_ZIPPED_SECOND_FAILS, "a 1\nfailed Shut(name=\"mid\")\n");
    prints(GENERATOR_ZIPPED_FIRST_FAILS, "a 1\nfailed Shut(name=\"mid\")\n");
    prints(GENERATOR_ENUMERATED_FAILS, "0 1\nfailed Shut(name=\"mid\")\n");
    prints(
        GENERATOR_ZIPPED_FIRST_FAILS_SECOND_PARKED,
        "1 1\nclosing second\nShut(name=\"first\") [\"Shut(name=\\\"second\\\")\"]\n",
    );
    prints(
        GENERATOR_ENUMERATED_WRAPPED_IN_WITH,
        "closing enumerated\nfailed outer\nOops(code=91) [\"Shut(name=\\\"enumerated\\\")\"]\n",
    );
}

/// Two failing generators zipped, each with a `? from` of its own or one with none: the loop's
/// failure is the one of the side that failed, wrapped as that side says, the first side asked
/// first. The oracle refused these before, not knowing which side failed. What each prints is what
/// the compiled program printed.
#[test]
fn zip_wraps_a_failure_as_the_side_that_failed_says() {
    prints(
        GENERATORS_ZIPPED_WRAPPED_APART,
        "failing at 2\nboth LostLeft(step=2)\nfailing at 2\nboth LostRight(step=2)\nfailing at 3\nboth \
         LostLeft(step=3)\nboth ran 110\nfailing at 0\nboth LostLeft(step=0)\nfailing at 0\nboth \
         LostRight(step=0)\nfailing at 2\nleft LostLeft(step=2)\nfailing at 2\nleft Shut(code=2)\nfailing at \
         3\nleft LostLeft(step=3)\nleft ran 110\nfailing at 2\nright Shut(code=2)\nfailing at 2\nright \
         LostRight(step=2)\nfailing at 3\nright Shut(code=3)\nright ran 110\n",
    );
}

const GENERATORS_ZIPPED_WRAPPED_APART: &str = r#"error Shut:
    code: int

error LostLeft:
    step: int

error LostRight:
    step: int

def failing(limit: int, at: int, stdout: Stdout) -> Iterator[int] fails Shut:
    for each in range(limit):
        if each == at:
            stdout.print("failing at", each)
            fail Shut(code=each)
        yield each

def both_wrapped(left_at: int, right_at: int, stdout: Stdout) -> int fails LostLeft | LostRight:
    mut total = 0
    for one, other in zip(failing(5, at=left_at, stdout=stdout)? from LostLeft(step=left_at), failing(5, at=right_at, stdout=stdout)? from LostRight(step=right_at)):
        total += one * 10 + other
    return total

def left_wrapped(left_at: int, right_at: int, stdout: Stdout) -> int fails LostLeft | Shut:
    mut total = 0
    for one, other in zip(failing(5, at=left_at, stdout=stdout)? from LostLeft(step=left_at), failing(5, at=right_at, stdout=stdout)?):
        total += one * 10 + other
    return total

def right_wrapped(left_at: int, right_at: int, stdout: Stdout) -> int fails Shut | LostRight:
    mut total = 0
    for one, other in zip(failing(5, at=left_at, stdout=stdout)?, failing(5, at=right_at, stdout=stdout)? from LostRight(step=right_at)):
        total += one * 10 + other
    return total

def main(stdout: Stdout):
    for left_at, right_at in [(2, 4), (4, 2), (3, 3), (9, 9), (0, 9), (9, 0)]:
        got = both_wrapped(left_at, right_at=right_at, stdout=stdout) except why:
            stdout.print("both", why)
            continue
        stdout.print("both ran", got)
    for left_at, right_at in [(2, 4), (4, 2), (3, 3), (9, 9)]:
        got = left_wrapped(left_at, right_at=right_at, stdout=stdout) except why:
            stdout.print("left", why)
            continue
        stdout.print("left ran", got)
    for left_at, right_at in [(2, 4), (4, 2), (3, 3), (9, 9)]:
        got = right_wrapped(left_at, right_at=right_at, stdout=stdout) except why:
            stdout.print("right", why)
            continue
        stdout.print("right ran", got)
"#;

/// A field lent alone by `ref`, to a call or a `for ref` loop's turn, is a plain value to whoever
/// has it, and its struct's `where` rule runs when it comes back: at the end of the call, however
/// it ends but by a crash, and of each turn, however that ends. A value put right before then is
/// fine. A whole struct lent by `ref` is checked at each write. What each prints is what the
/// compiled program printed (#2270).
#[test]
fn a_field_lent_by_ref_is_checked_when_it_comes_back() {
    let broken = |field: &str| format!("this breaks the `where` rule on `Stats.{field}`");
    for (program, printed, field) in [
        (WHERE_LENT_TO_A_CALL, "Stats(level=3)\nlowered to -2\n", "level"),
        (WHERE_LENT_TO_TURNS, "dipped 1\ndipped 2\nStats(counts=[1, 2])\nraised 5\nraised 6\n", "counts"),
        (WHERE_LENT_TO_A_FIRST_TURN, "turn 1 21\n", "counts"),
        (WHERE_LENT_TO_A_BROKEN_TURN, "breaking 21\n", "counts"),
        (WHERE_LENT_TO_A_FAILING_CALL, "", "level"),
        (WHERE_LENT_TO_A_RETURNING_TURN, "", "counts"),
    ] {
        let (got, ended) = ran(program);
        assert_eq!(got, printed, "{program}");
        assert!(matches!(&ended, Ended::Stopped(said) if said.contains(&broken(field))), "{ended:?}");
    }
    // A turn a `return` leaves brings its item back at the `return`'s value, where compiled code
    // says the rule is broken, and not at the loop.
    let (_, ended) = ran(WHERE_LENT_TO_A_RETURNING_TURN);
    assert!(matches!(&ended, Ended::Stopped(said) if said.contains(" --> test.fen:7:16\n")), "{ended:?}");
}

const WHERE_LENT_TO_A_CALL: &str = r#"struct Stats:
    level: int where level >= 1

def lowered(ref level: int, by: int, stdout: Stdout):
    level -= by
    stdout.print("lowered to", level)

def dipped(ref level: int, by: int):
    level -= by
    level += by

def main(stdout: Stdout):
    mut stats = Stats(level=3)
    dipped(ref stats.level, by=5)
    stdout.print(stats)
    lowered(ref stats.level, by=5, stdout=stdout)
    stdout.print(stats)
"#;

const WHERE_LENT_TO_TURNS: &str = r#"struct Stats:
    counts = [1, 2] where sum(counts) < 10

def main(stdout: Stdout):
    mut stats = Stats()
    for ref each in stats.counts:
        each += 20
        each -= 20
        stdout.print("dipped", each)
    stdout.print(stats)
    for ref each in stats.counts:
        each += 4
        stdout.print("raised", each)
    stdout.print(stats)
"#;

const WHERE_LENT_TO_A_FIRST_TURN: &str = r#"struct Stats:
    counts = [1, 2] where sum(counts) < 10

def main(stdout: Stdout):
    mut stats = Stats()
    mut turn = 0
    for ref each in stats.counts:
        if turn == 0:
            each += 20
        else:
            each -= 20
        turn += 1
        stdout.print("turn", turn, each)
    stdout.print(stats)
"#;

const WHERE_LENT_TO_A_BROKEN_TURN: &str = r#"struct Stats:
    counts = [1, 2] where sum(counts) < 10

def main(stdout: Stdout):
    mut stats = Stats()
    for ref each in stats.counts:
        each += 20
        stdout.print("breaking", each)
        break
    stdout.print("after", stats)
"#;

const WHERE_LENT_TO_A_FAILING_CALL: &str = r#"error Nope:
    code: int

struct Stats:
    level: int where level >= 1

def lowered(ref level: int, by: int) fails Nope:
    level -= by
    if level < 0:
        fail Nope(code=level)

def tried(ref stats: Stats, stdout: Stdout) fails Nope:
    lowered(ref stats.level, by=5)?

def main(stdout: Stdout):
    mut stats = Stats(level=3)
    tried(ref stats, stdout=stdout) except why:
        stdout.print("failed", why)
    stdout.print("after", stats)
"#;

const WHERE_LENT_TO_A_RETURNING_TURN: &str = r#"struct Stats:
    counts = [1, 2] where sum(counts) < 10

def first_big(ref stats: Stats, stdout: Stdout) -> int:
    for ref each in stats.counts:
        each += 20
        return each
    return 0

def main(stdout: Stdout):
    mut stats = Stats()
    stdout.print("got", first_big(ref stats, stdout=stdout))
    stdout.print("after", stats)
"#;

/// `Holder[(int, str)]` is written with one type, a tuple, where `Pair[int, str]` is written with
/// two. The first was read as `Holder[int, str]`, so its item loaded as an int, and failed.
#[test]
fn a_tuple_written_as_a_type_argument_is_one_type() {
    prints(
        "
        from std import pack

        struct Holder[T]:
            item: T

        struct Pair[A, B]:
            first: A
            second: B

        def main(stdout: Stdout) fails ParseError:
            held = Holder(item=(1, 'a'))
            stdout.print(pack.loads[Holder[(int, str)]](pack.dumps(held))?)
            pair = Pair(first=2, second='b')
            stdout.print(pack.loads[Pair[int, str]](pack.dumps(pair))?)
            both = Pair(first=(3, 'c'), second=held)
            stdout.print(pack.loads[Pair[(int, str), Holder[(int, str)]]](pack.dumps(both))?)
        ",
        "Holder(item=(1, \"a\"))\nPair(first=2, second=\"b\")\nPair(first=(3, \"c\"), second=Holder(item=(1, \"a\")))\n",
    );
}

/// What a program saves of its own values loads back as compiled code loads it, through JSON,
/// `std.pack` and TOML: a union, as a field and in a list, tagged with its member's name, and each
/// way JSON can fail to hold one; a `Table` with an item taken out and the `Id`s into it, through
/// `std.pack` and TOML; and a `where` rule a value read through `std.pack` breaks, failing the load
/// with the error's line and column. The oracle refused each before. What each prints is what the
/// compiled program printed.
#[test]
fn saving_holds_unions_tables_ids_and_rules_through_every_format() {
    for (program, printed) in [
        (
            SAVED_UNION_JSON_LOADS,
            r#"Holder(shape=Square(side=2.0))
refused `shape` is "Triangle", which is none of `Circle | Square`
refused `shape` has "Square" after its member, but a union is written as an object with its member as the only key
refused `shape` should be a Circle | Square, but it's an object
refused `shape.Circle` should be a Circle, but it's an int
refused `shape` should be a Circle | Square, but it's a str
refused `Circle` has no field "side", but `shape.Circle` has one
refused `shape` should be a Circle | Square, but it's null
refused `shape` should be a Circle | Square, but it's a list
"#,
        ),
        (
            SAVED_UNION_ROUND_TRIPS,
            r#"{"shape": {"Square": {"side": 2.0}}, "shapes": [{"Circle": {"radius": 1.5}}, {"Square": {"side": 3.0}}]}
Holder(shape=Square(side=2.0), shapes=[Circle(radius=1.5), Square(side=3.0)])
Holder(shape=Square(side=2.0), shapes=[Circle(radius=1.5), Square(side=3.0)])
"#,
        ),
        (
            SAVED_UNION_TOML,
            r"Holder(shape=Circle(radius=1.5))
",
        ),
        (
            SAVED_TABLES_THROUGH_PACK_AND_TOML,
            r#"pack {"units": [{"name": "ash", "target": null}, {"name": "kit", "target": 2}, {"name": "vex", "target": 0}], "gauges": [{"level": 1, "name": "g"}, {"level": 2, "name": "b"}], "picked": 1}
best = [0]

[[items]]
name = "one"

[[items]]
name = "two"

{"items": [{"name": "one"}, {"name": "two"}], "best": [0]}
34
Holder(order=Order.Move(steps=2), orders=[Order.Wait, Order.Move(steps=5)])
"#,
        ),
        (
            SAVED_RULE_THROUGH_PACK,
            r"refused Gauge.level is -4, which breaks its `where` rule `level >= 0`, at byte 25
",
        ),
    ] {
        let (got, ended) = ran(program);
        assert_eq!(ended, Ended::Exited(0), "{program}");
        assert_eq!(got, printed, "{program}");
    }
}

const SAVED_UNION_JSON_LOADS: &str = r#"from std import json

struct Circle:
    radius: float

struct Square:
    side: float

type Shape = Circle | Square

struct Holder:
    shape: Shape

def loaded(text: str, stdout: Stdout):
    got = json.loads[Holder](text) except why:
        stdout.print("refused", why)
        return
    stdout.print(got)

def main(stdout: Stdout):
    loaded("{\"shape\": {\"Square\": {\"side\": 2}}}", stdout)
    loaded("{\"shape\": {\"Triangle\": {\"side\": 2}}}", stdout)
    loaded("{\"shape\": {\"Circle\": {\"radius\": 1.5}, \"Square\": {\"side\": 2}}}", stdout)
    loaded("{\"shape\": {}}", stdout)
    loaded("{\"shape\": {\"Circle\": 3}}", stdout)
    loaded("{\"shape\": \"Circle\"}", stdout)
    loaded("{\"shape\": {\"Circle\": {\"side\": 1}}}", stdout)
    loaded("{\"shape\": null}", stdout)
    loaded("{\"shape\": [1]}", stdout)
"#;

const SAVED_UNION_ROUND_TRIPS: &str = r#"from std import json, pack

struct Circle:
    radius: float

struct Square:
    side: float

type Shape = Circle | Square

struct Holder:
    shape: Shape
    shapes: list[Shape]

def main(stdout: Stdout):
    held = Holder(shape=Square(side=2.0), shapes=[Circle(radius=1.5), Square(side=3.0)])
    text = json.dumps(held)
    stdout.print(text)
    back = json.loads[Holder](text) except why:
        stdout.print("refused", why)
        return
    stdout.print(back)
    again = pack.loads[Holder](pack.dumps(held)) except why:
        stdout.print("refused", why)
        return
    stdout.print(again)
"#;

const SAVED_UNION_TOML: &str = r#"from std import toml

struct Circle:
    radius: float

struct Square:
    side: float

type Shape = Circle | Square

struct Holder:
    shape: Shape

def main(stdout: Stdout):
    held = Holder(shape=Circle(radius=1.5))
    saved = toml.dumps(held)
    back = toml.loads[Holder](saved) except why:
        stdout.print("refused", why)
        return
    stdout.print(back)
"#;

const SAVED_TABLES_THROUGH_PACK_AND_TOML: &str = r#"from std import json, pack, toml
from std.collections import Id, Table

struct Gauge:
    level: int where level >= 0
    name = "g"

struct Unit:
    name: str
    target: Id[Unit]? = None

struct World:
    units = Table[Unit]()
    gauges = list[Gauge]()
    picked: Id[Unit]? = None

struct Item:
    name: str

struct Flat:
    items = Table[Item]()
    best = list[Id[Item]]()

enum Order:
    Wait
    Move(steps: int)

struct Holder:
    order: Order
    orders = list[Order]()

def main(stdout: Stdout):
    mut world = World()
    ash = world.units.add(Unit(name="ash"))
    gone = world.units.add(Unit(name="gone"))
    vex = world.units.add(Unit(name="vex", target=ash))
    _ = world.units.remove(gone)
    kit = world.units.add(Unit(name="kit", target=vex))
    world.picked = kit
    world.gauges = [Gauge(level=1), Gauge(level=2, name="b")]
    for name, packed in [("pack", pack.dumps(world))]:
        back = pack.loads[World](packed) except why:
            stdout.print("refused", why)
            return
        stdout.print(name, json.dumps(back))
    mut flat = Flat()
    one = flat.items.add(Item(name="one"))
    _ = flat.items.add(Item(name="two"))
    flat.best = [one]
    text = toml.dumps(flat)
    stdout.print(text)
    from_toml = toml.loads[Flat](text) except why:
        stdout.print("refused", why)
        return
    stdout.print(json.dumps(from_toml))
    bad = Gauge(level=1)
    raw = pack.dumps(bad)
    stdout.print(len(raw))
    held = Holder(order=.Move(steps=2), orders=[.Wait, .Move(steps=5)])
    again = pack.loads[Holder](pack.dumps(held)) except why:
        stdout.print("refused", why)
        return
    stdout.print(again)
"#;

const SAVED_RULE_THROUGH_PACK: &str = r#"from std import pack

struct Gauge:
    level: int where level >= 0

struct Loose:
    level: int

def main(stdout: Stdout):
    raw = pack.dumps(Loose(level=-4))
    got = pack.loads[Gauge](raw) except why:
        stdout.print("refused", why)
        return
    stdout.print(got)
"#;

/// A generator that can fail, given a name and let go of partway, leaves at its `yield` where
/// compiled code frees it: as its function ends, or as its name is given another. Each `with` it's
/// in runs its cleanup there, and a cleanup that fails stops the program, with compiled code's
/// words, even where the function was failing. One made in an inner block, or two let go of at
/// once, are still refused: compiled code frees the first later than the block's end, and the two
/// in an order it doesn't promise. What each prints is what the compiled program printed (#2127).
#[test]
fn a_generator_let_go_of_partway_runs_its_cleanup_where_compiled_code_frees_it() {
    let stopped = "a generator's cleanup failed as it was let go by its last owner: Full(left=0)";
    for (body, expected, stops) in [
        (LET_GO_AT_THE_END, "got 1\nafter the loop\nstill in run\nclosing a\n", true),
        (
            LET_GO_FOR_ANOTHER,
            "got 1\nbefore reassigning\nclosing first\nafter reassigning\ngot again 1\nend of run\nclosing second\nafter run\n",
            false,
        ),
        (LET_GO_AFTER_MORE, "got 1\nafter the loop\nlater 0\nlater 1\nclosing d\nafter run\n", false),
        (LET_GO_AS_IT_FAILS, "got 1\nfailing now\nclosing f\n", true),
        (LET_GO_IN_A_LIST, "got 1\nend of run\nclosing held\n", true),
    ] {
        let (printed, ended) = ran(&format!("{LETTING_GO}{body}"));
        assert_eq!(printed, expected, "{body}");
        // The stop names where the generator function is written, as compiled code's free does.
        if stops {
            let named = |said: &str| said.contains(stopped) && said.contains(" --> test.fen:14:1\n");
            assert!(matches!(&ended, Ended::Stopped(said) if named(said)), "{ended:?}");
        } else {
            assert_eq!(ended, Ended::Exited(0));
        }
    }
    for body in [LET_GO_IN_AN_IF, LET_GO_TWO_AT_ONCE] {
        let (_, ended) = ran(&format!("{LETTING_GO}{body}"));
        assert!(matches!(ended, Ended::Unsupported(_)), "{ended:?}");
    }
}

const LETTING_GO: &str = r#"error Full:
    left: int

struct Door:
    name: str

def source(name: str, failing: bool, stdout: Stdout) -> with Door fails Full:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    if failing:
        fail Full(left=0)

def numbers(name: str, failing: bool, stdout: Stdout) -> Iterator[int] fails Full:
    with source(name, failing, stdout)? as door:
        yield 1
        yield 2
        yield 3

"#;

const LET_GO_AT_THE_END: &str = r#"def run(stdout: Stdout) fails Full:
    made = numbers("a", failing=True, stdout=stdout)?
    for n in made:
        stdout.print("got", n)
        break
    stdout.print("after the loop")
    stdout.print("still in run")

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
    stdout.print("after run")
"#;

const LET_GO_FOR_ANOTHER: &str = r#"def run(stdout: Stdout) fails Full:
    mut made = numbers("first", failing=False, stdout=stdout)?
    for n in made:
        stdout.print("got", n)
        break
    stdout.print("before reassigning")
    made = numbers("second", failing=False, stdout=stdout)?
    stdout.print("after reassigning")
    for n in made:
        stdout.print("got again", n)
        break
    stdout.print("end of run")

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
    stdout.print("after run")
"#;

const LET_GO_AFTER_MORE: &str = r#"def run(stdout: Stdout) fails Full:
    made = numbers("d", failing=False, stdout=stdout)?
    for n in made:
        stdout.print("got", n)
        break
    stdout.print("after the loop")
    for i in range(2):
        stdout.print("later", i)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
    stdout.print("after run")
"#;

const LET_GO_AS_IT_FAILS: &str = r#"error Other:
    code: int

def run(stdout: Stdout) fails Full | Other:
    made = numbers("f", failing=True, stdout=stdout)?
    for n in made:
        stdout.print("got", n)
        break
    stdout.print("failing now")
    fail Other(code=7)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
    stdout.print("after run")
"#;

const LET_GO_IN_A_LIST: &str = r#"def run(stdout: Stdout) fails Full:
    held = [numbers("held", failing=True, stdout=stdout)?]
    for made in held:
        for n in made:
            stdout.print("got", n)
            break
    stdout.print("end of run")

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
    stdout.print("after run")
"#;

const LET_GO_IN_AN_IF: &str = r#"def run(stdout: Stdout, go: bool) fails Full:
    if go:
        made = numbers("c", failing=False, stdout=stdout)?
        for n in made:
            stdout.print("got", n)
            break
        stdout.print("end of if")
    stdout.print("after if")

def main(stdout: Stdout):
    run(stdout, go=True) except why:
        stdout.print("failed", why)
    stdout.print("after run")
"#;

const LET_GO_TWO_AT_ONCE: &str = r#"def run(stdout: Stdout) fails Full:
    first = numbers("one", failing=False, stdout=stdout)?
    second = numbers("two", failing=False, stdout=stdout)?
    for n in first:
        stdout.print("first", n)
        break
    for n in second:
        stdout.print("second", n)
        break
    stdout.print("end of run")

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
    stdout.print("after run")
"#;

const GENERATORS_ZIPPED_BOTH: &str = r#"error Shut:
    name: str

struct Door:
    name: str

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def zipped(stdout: Stdout) -> int fails Shut:
    for left, right in zip(held_stuck("first", stdout)?, held_stuck("second", stdout)?):
        break
    return 0

def main(stdout: Stdout):
    got = zipped(stdout) except why:
        stdout.print(why, why.notes())
        return
    stdout.print(got)
"#;

const GENERATOR_ZIPPED_IN_ORDER: &str = r#"def noisy(word: str, stdout: Stdout) -> list[str]:
    stdout.print(word)
    return [word]

def counted(words: list[str]) -> Iterator[str]:
    for word in words:
        yield word

def main(stdout: Stdout):
    for first, second in zip(noisy("first", stdout), counted(noisy("second", stdout))):
        stdout.print(first, second)
"#;

const GENERATOR_ZIPPED_IN_ORDER_IN_WITH: &str = r#"error Oops:
    code: int

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    lend Door(name=name) except:
        stdout.print("failed", name)
    stdout.print("closed", name)

def noisy(word: str, stdout: Stdout) -> list[str]:
    stdout.print(word)
    return [word]

def checked(word: str, stdout: Stdout) -> str fails Oops:
    stdout.print("checked", word)
    if word == "":
        fail Oops(code=1)
    return word

def run(stdout: Stdout) fails Oops:
    with opened("outer", stdout) as door:
        for first, second in zip(noisy("first", stdout), noisy(checked("second", stdout)?, stdout)):
            stdout.print(first, second)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const GENERATOR_ZIPPED_SECOND_FAILS: &str = r#"error Shut:
    name: str

def breaking(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut:
    for word, step in zip(["a", "b", "c"], breaking("mid")?):
        stdout.print(word, step)
    stdout.print("after")

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
"#;

const GENERATOR_ZIPPED_FIRST_FAILS: &str = r#"error Shut:
    name: str

def breaking(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut:
    for step, word in zip(breaking("mid")?, ["a", "b", "c"]):
        stdout.print(word, step)
    stdout.print("after")

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
"#;

const GENERATOR_ENUMERATED_FAILS: &str = r#"error Shut:
    name: str

def breaking(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut:
    for word, step in enumerate(breaking("mid")?):
        stdout.print(word, step)
    stdout.print("after")

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
"#;

const GENERATOR_ZIPPED_FIRST_FAILS_SECOND_PARKED: &str = r#"error Shut:
    name: str

struct Door:
    name: str

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def breaking(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut:
    for step, other in zip(breaking("first")?, held_stuck("second", stdout)?):
        stdout.print(step, other)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_ENUMERATED_WRAPPED_IN_WITH: &str = r#"error Oops:
    code: int

error Wrapped:
    why: str

error Shut:
    name: str

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door except:
        stdout.print("failed", name)
    stdout.print("closed", name)

def kept(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    if name == "":
        fail Shut(name=name)
    with opened(name, stdout) as door:
        yield 1
        yield 2

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def risky(code: int) -> int fails Oops:
    if code > 5:
        fail Oops(code=code)
    return code

def enumerated(stdout: Stdout) fails Oops | Wrapped:
    with opened("outer", stdout) as door:
        for at, step in enumerate(held_stuck("enumerated", stdout)? from Wrapped(why="the loop")):
            fail Oops(code=90 + step + at)

def main(stdout: Stdout):
    enumerated(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_WRAPPED: &str = r#"error Oops:
    code: int

error Wrapped:
    why: str

error Shut:
    name: str

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door except:
        stdout.print("failed", name)
    stdout.print("closed", name)

def kept(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    if name == "":
        fail Shut(name=name)
    with opened(name, stdout) as door:
        yield 1
        yield 2

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def risky(code: int) -> int fails Oops:
    if code > 5:
        fail Oops(code=code)
    return code

def wrapped(stdout: Stdout) fails Oops | Wrapped:
    for step in held_stuck("wrapped", stdout)? from Wrapped(why="the loop"):
        fail Oops(code=90 + step)

def main(stdout: Stdout):
    wrapped(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_ENUMERATED: &str = r#"error Oops:
    code: int

error Wrapped:
    why: str

error Shut:
    name: str

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door except:
        stdout.print("failed", name)
    stdout.print("closed", name)

def kept(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    if name == "":
        fail Shut(name=name)
    with opened(name, stdout) as door:
        yield 1
        yield 2

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def risky(code: int) -> int fails Oops:
    if code > 5:
        fail Oops(code=code)
    return code

def enumerated(stdout: Stdout) fails Oops | Shut:
    for at, step in enumerate(held_stuck("enumerated", stdout)?):
        fail Oops(code=90 + step + at)

def main(stdout: Stdout):
    enumerated(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_WRAPPED_IN_WITH: &str = r#"error Oops:
    code: int

error Wrapped:
    why: str

error Shut:
    name: str

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door except:
        stdout.print("failed", name)
    stdout.print("closed", name)

def kept(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    if name == "":
        fail Shut(name=name)
    with opened(name, stdout) as door:
        yield 1
        yield 2

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def risky(code: int) -> int fails Oops:
    if code > 5:
        fail Oops(code=code)
    return code

def wrapped(stdout: Stdout) fails Oops | Wrapped:
    with opened("outer", stdout) as door:
        for step in held_stuck("wrapped", stdout)? from Wrapped(why="the loop"):
            fail Oops(code=90 + step)

def main(stdout: Stdout):
    wrapped(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_ENUMERATED_IN_WITH: &str = r#"error Oops:
    code: int

error Wrapped:
    why: str

error Shut:
    name: str

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door except:
        stdout.print("failed", name)
    stdout.print("closed", name)

def kept(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    if name == "":
        fail Shut(name=name)
    with opened(name, stdout) as door:
        yield 1
        yield 2

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def risky(code: int) -> int fails Oops:
    if code > 5:
        fail Oops(code=code)
    return code

def enumerated(stdout: Stdout) fails Oops | Shut:
    with opened("outer", stdout) as door:
        for at, step in enumerate(held_stuck("enumerated", stdout)?):
            fail Oops(code=90 + step + at)

def main(stdout: Stdout):
    enumerated(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_WRAPPED_BREAK: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

struct Door:
    name: str

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def broken(stdout: Stdout) -> int fails Wrapped:
    for step in held_stuck("broken", stdout)? from Wrapped(why="the break"):
        if step == 1:
            break
    return 1

def main(stdout: Stdout):
    got = broken(stdout) except why:
        stdout.print("broken", why)
        return
    stdout.print("broken gave", got)
"#;

const GENERATOR_ZIPPED: &str = r#"error Shut:
    name: str

struct Door:
    name: str

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def zipped(stdout: Stdout) -> int fails Shut:
    mut total = 0
    for step, word in zip(held_stuck("zipped", stdout)?, ["a", "b", "c"]):
        total += step + len(word)
        if step == 1:
            break
    return total

def main(stdout: Stdout):
    got = zipped(stdout) except why:
        stdout.print("zipped", why, why.notes())
        return
    stdout.print("zipped gave", got)
"#;

/// A source's cleanup runs once, after what's inside its block is left: a `for ref` item written
/// back, a generator the block loops over let go, and one failing partway through still running it.
/// A test holds its failure the same way since #2040; the oracle runs these as functions, and
/// prints what the compiled program prints.
#[test]
fn a_source_s_cleanup_runs_once_what_s_inside_its_block_is_left() {
    prints(
        CLEANUP_AFTER_INSIDE,
        "cleanup sees [11, 2]\nOops(code=11)\ncleanup of outer sees 1\nOops(code=1)\nstep 1\ncleanup of outer sees 0\nShut(name=\"mid\")\n",
    );
}

const CLEANUP_AFTER_INSIDE: &str = r#"error Oops:
    code: int

error Shut:
    name: str

struct Door:
    name: str

def tallied(ref xs: list[int], stdout: Stdout) -> with int:
    lend 1 except:
        stdout.print("cleanup sees", xs)

def ref_item(stdout: Stdout) fails Oops:
    mut xs = [1, 2]
    with tallied(ref xs, stdout) as got:
        for ref x in xs:
            x += 10
            fail Oops(code=x + got * 0)

def opened(name: str, seen: shared list[str], stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door except:
        lock seen as now:
            stdout.print("cleanup of", name, "sees", len(now))
    lock seen as ref now:
        now.append(name)

def held(name: str, seen: shared list[str], stdout: Stdout) -> Iterator[int] fails Shut:
    with opened(name, seen, stdout) as door:
        yield 1
        yield 2

def breaking(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def inner_closes(stdout: Stdout) fails Oops | Shut:
    shared seen = list[str]()
    with opened("outer", seen, stdout) as door:
        for step in held("inner", seen, stdout)?:
            fail Oops(code=step)

def failing_mid(stdout: Stdout) fails Shut:
    shared seen = list[str]()
    with opened("outer", seen, stdout) as door:
        for step in breaking("mid")?:
            stdout.print("step", step)

def main(stdout: Stdout):
    ref_item(stdout) except why:
        stdout.print(why)
    inner_closes(stdout) except why:
        stdout.print(why)
    failing_mid(stdout) except why:
        stdout.print(why)
"#;

/// A loop over a generator made for it lets it go when it's left early, as compiled code does: the
/// generator leaves as if by `return`, so the `with` it's stopped in runs its cleanup there and
/// then. A cleanup's failure takes the place of a `break` or `return`, and is noted on a failure
/// leaving the loop. One let go outside any `with` runs nothing, and one a type's `iter` makes is
/// the loop's too. The output is what the compiled program printed.
#[test]
fn a_loop_lets_go_of_its_generator_as_it_is_left() {
    prints(
        LOOP_LETS_GO,
        "opening 2\nclosing 2\nbroken even failed Shut(code=2)\nopening 3\nclosing 3\nafter the loop 3\nbroken odd 3\nopening 4\nclosing 4\nreturned even failed Shut(code=4)\nopening 5\nclosing 5\nreturned odd 50\nopening 2\nclosing 2\nfinished even failed Shut(code=2)\nopening 2\nclosing 2\nfailed even Oops(code=2) [\"Shut(code=2)\"]\nopening 3\nclosing 3\nfailed odd Oops(code=3) []\nplain 1\ncounter 1\n",
    );
}

/// A consumer of a generator that fails partway, inside a statement, passes the failure up before
/// the rest of the statement runs, as compiled code now does (#2098). The output is what the
/// compiled program printed.
#[test]
fn a_consumer_of_a_failing_generator_fails_before_its_statement_goes_on() {
    prints(
        CONSUMER_FAILS_FIRST,
        "failed Bad(code=41)\nfailed Bad(code=42)\nfailed Bad(code=43)\nfailed Bad(code=44)\nfailed Bad(code=45)\nfailed Bad(code=46)\nfailed Bad(code=47)\nfailed Bad(code=48)\nopening\ncleaning up\nfailed Bad(code=49)\nfailed Bad(code=51)\nfailed Bad(code=52)\ncounted 0\nfailed Bad(code=53)\nlocked 0\nfailed Bad(code=54)\nopening\ncleaning up\nfailed Bad(code=50)\n",
    );
}

const CONSUMER_FAILS_FIRST: &str = "
        # A consumer of a generator that fails partway, inside a statement, passes the failure up before
        # the rest of the statement runs: nothing is printed with a partial value, nothing written after
        # it in the statement is called, nothing is yielded or written to a field, and `max` never sees an
        # empty list. Each generator yields once, or never, then fails.

        error Bad:
            code: int

        struct Tally:
            count: int

        def second(code: int) -> Iterator[int] fails Bad:
            yield 2
            fail Bad(code=code)

        def nothing_then(code: int) -> Iterator[int] fails Bad:
            for each in range(0):
                yield each
            fail Bad(code=code)

        def totals(code: int) -> Iterator[int] fails Bad:
            yield sum(second(code)?)
            yield 7

        def noisy(stdout: Stdout, said: str) -> int:
            stdout.print('noisy', said)
            return 1

        def pair(left: int, right: int) -> int:
            return left + right

        def opened(stdout: Stdout) -> with Tally:
            stdout.print('opening')
            lend Tally(count=1) except:
                stdout.print('cleaning up')
            stdout.print('closing')

        def summed(stdout: Stdout) fails Bad:
            stdout.print('the sum is', sum(second(41)?))

        def listed(stdout: Stdout) fails Bad:
            stdout.print('the list is', list(second(42)?))

        def doubled(stdout: Stdout) fails Bad:
            stdout.print('the doubles are', [each * 2 for each in second(43)?])

        def written_in(stdout: Stdout) fails Bad:
            stdout.print('the sum is', sum(each for each in second(44)?))

        def in_a_list(stdout: Stdout) fails Bad:
            shown = [sum(second(45)?), noisy(stdout, 'in a list')]
            stdout.print('listed', shown)

        def an_argument(stdout: Stdout) fails Bad:
            stdout.print('called', pair(left=max(second(46)?), right=noisy(stdout, 'an argument')))

        def formatted(stdout: Stdout) fails Bad:
            stdout.print(f'formatted {any(each > 5 for each in second(47)?)}')

        def in_order(stdout: Stdout) fails Bad:
            stdout.print('sorted', sorted(second(48)?), noisy(stdout, 'after sorted'))

        def in_a_with(stdout: Stdout) fails Bad:
            with opened(stdout) as tally:
                stdout.print('in the block', sum(second(49)?) + tally.count)

        def returned(stdout: Stdout) -> int fails Bad:
            with opened(stdout) as tally:
                return sum(second(50)?) + tally.count

        def yielded(stdout: Stdout) fails Bad:
            made = totals(51)?
            for total in made:
                stdout.print('total', total)

        def counted(ref tally: Tally) fails Bad:
            tally.count = sum(second(52)?)

        def locked(tally: shared Tally) fails Bad:
            lock tally as ref held:
                held.count = sum(second(53)?)

        def biggest(stdout: Stdout) fails Bad:
            stdout.print('the max is', max(nothing_then(54)?))

        def show(stdout: Stdout, run: (Stdout) -> nothing fails Bad):
            run(stdout) except why:
                stdout.print('failed', why)

        def main(stdout: Stdout):
            show(stdout, summed)
            show(stdout, listed)
            show(stdout, doubled)
            show(stdout, written_in)
            show(stdout, in_a_list)
            show(stdout, an_argument)
            show(stdout, formatted)
            show(stdout, in_order)
            show(stdout, in_a_with)
            show(stdout, yielded)
            mut tally = Tally(count=0)
            counted(ref tally) except why:
                stdout.print('failed', why)
            stdout.print('counted', tally.count)
            shared kept = Tally(count=0)
            locked(kept) except why:
                stdout.print('failed', why)
            lock kept as held:
                stdout.print('locked', held.count)
            show(stdout, biggest)
            got = returned(stdout) except why:
                stdout.print('failed', why)
                return
            stdout.print('got', got)
        ";

const LOOP_LETS_GO: &str = "
        error Shut:
            code: int

        error Oops:
            code: int

        struct Tally:
            count: int

        def shutting(code: int, stdout: Stdout) -> with Tally fails Shut:
            stdout.print('opening', code)
            lend Tally(count=code) except:
                stdout.print('undoing', code)
            stdout.print('closing', code)
            if code % 2 == 0:
                fail Shut(code=code)

        def counted(limit: int, stdout: Stdout) -> Iterator[int] fails Shut:
            with shutting(limit, stdout)? as tally:
                for at in range(limit):
                    yield at + tally.count

        def plain(limit: int) -> Iterator[int]:
            for at in range(limit):
                yield at

        def broken(limit: int, stop: int, stdout: Stdout) -> int fails Shut:
            mut total = 0
            for value in counted(limit, stdout)?:
                if value == stop:
                    break
                total += value
            stdout.print('after the loop', total)
            return total

        def returned(limit: int, stdout: Stdout) -> int fails Shut:
            for value in counted(limit, stdout)?:
                return value * 10
            return 0

        def failed(limit: int, stdout: Stdout) fails Shut | Oops:
            for value in counted(limit, stdout)?:
                fail Oops(code=value)

        def finished(limit: int, stdout: Stdout) -> int fails Shut:
            mut total = 0
            for value in counted(limit, stdout)?:
                total += value
            return total

        def plain_broken(stdout: Stdout) -> int:
            mut total = 0
            for value in plain(5):
                if value == 2:
                    break
                total += value
            return total

        struct Counter:
            limit: int

            def iter(self) -> Iterator[int]:
                for at in range(self.limit):
                    yield at

        def counter_broken(stdout: Stdout) -> int:
            mut seen = 0
            for value in Counter(limit=4):
                seen = value
                if value == 1:
                    break
            return seen

        def shown(what: str, stdout: Stdout, run: () -> int fails Shut):
            got = run() except why:
                stdout.print(what, 'failed', why)
                return
            stdout.print(what, got)

        def main(stdout: Stdout):
            shown('broken even', stdout, () => broken(2, stop=3, stdout=stdout)?)
            shown('broken odd', stdout, () => broken(3, stop=4, stdout=stdout)?)
            shown('returned even', stdout, () => returned(4, stdout)?)
            shown('returned odd', stdout, () => returned(5, stdout)?)
            shown('finished even', stdout, () => finished(2, stdout)?)
            failed(2, stdout) except why:
                stdout.print('failed even', why, why.notes())
            failed(3, stdout) except why:
                stdout.print('failed odd', why, why.notes())
            stdout.print('plain', plain_broken(stdout))
            stdout.print('counter', counter_broken(stdout))
        ";

/// A `with`'s names are the block's own: one the function has already is hidden until the block
/// ends, not written over. And a name the source lends is lent by name, so the block's changes are
/// what the source sees after (Fable's oracle audit, finding 2). Before, the oracle wrote the
/// function's `first` over, and lent a copy.
#[test]
fn a_with_s_names_are_its_blocks_and_a_name_lent_is_lent_by_name() {
    prints(
        "
        struct Sink:
            parts = list[str]()

            def write(ref self, text: str):
                self.parts.append(text)

        def one() -> with int:
            lend 7

        def pair() -> with (int, int):
            lend (8, 9)

        def sink(stdout: Stdout) -> with Sink:
            mut held = Sink()
            lend held
            stdout.print('after the block:', held.parts)

        def main(stdout: Stdout):
            mut first = 1
            mut second = 2
            with one() as first:
                stdout.print(first)
            first += 0
            stdout.print(first)
            with pair() as first, second:
                stdout.print(first, second)
            stdout.print(first, second)
            with sink(stdout) as out:
                out.write('a')
            with sink(stdout) as ref out:
                out.write('b')
                out.write('c')
        ",
        "7\n1\n8 9\n1 2\nafter the block: [\"a\"]\nafter the block: [\"b\", \"c\"]\n",
    );
}

/// A type a `with` source names as a type, and the `parallel` it calls, are its own, though its
/// caller names something the same: the oracle prints what the compiled program prints since #2039.
#[test]
fn a_with_source_s_type_names_are_its_own_though_the_caller_names_them() {
    prints(
        "
        enum Kind:
            Slider(total: int)
            Empty

        struct Door:
            name: str

            def made() -> Door:
                return Door(name='made')

        struct Gate:
            width: int

        struct Box[T]:
            item: T

        def door() -> Door:
            return Door(name='front')

        def made() -> with str:
            lend Door.made().name

        def narrowed(thing: Door | Gate) -> with str:
            mut said = 'gate'
            if thing is Door:
                said = thing.name
            lend said

        def boxed() -> with int:
            held = Box[int](item=3)
            lend held.item

        def cased() -> with int:
            kind = Kind.Slider(total=4)
            mut seen = 0
            match kind:
                case .Slider(total):
                    seen = total
                case _:
                    seen = 0
            lend seen

        def doubled(items: list[int]) -> with int:
            mut kept = items
            for ref item in parallel(kept):
                item *= 2
            lend sum(kept)

        def counted(Door: int, Box: int, Kind: int, parallel: int, stdout: Stdout):
            with made() as got:
                stdout.print(got, Door)
            with narrowed(door()) as got:
                stdout.print(got)
            with boxed() as got:
                stdout.print(got + Box)
            with cased() as got:
                stdout.print(got + Kind)
            with doubled([1, 2, 3]) as got:
                stdout.print(got + parallel)

        def main(stdout: Stdout):
            counted(Door=1, Box=2, Kind=3, parallel=4, stdout=stdout)
        ",
        "made 1\nfront\n5\n7\n16\n",
    );
}

#[test]
fn a_source_lends_to_the_block_and_finishes_after_it() {
    prints(
        "
        struct Ledger:
            lines = list[str]()

        def entry(ref ledger: Ledger, name: str) -> with str:
            ledger.lines.append(f'open {name}')
            lend name.upper() except:
                ledger.lines.append(f'undo {name}')
            ledger.lines.append(f'close {name}')

        def first(ref ledger: Ledger) -> int:
            with entry(ref ledger, 'bo') as label:
                return len(label)
            return 0

        def main(stdout: Stdout):
            mut ledger = Ledger()
            with entry(ref ledger, 'ana') as label:
                ledger.lines.append(label)
            stdout.print(first(ref ledger), ledger.lines)
        ",
        "2 [\"open ana\", \"ANA\", \"close ana\", \"open bo\", \"close bo\"]\n",
    );
}

/// A `with` source written in twice in one function, its union parameter given a different member
/// each time, both ways round, and a source written into another written in twice: the oracle
/// prints what the compiled program prints since #2056.
#[test]
fn a_source_used_twice_reads_each_union_member_it_is_given() {
    prints(
        "
        struct Door:
            name: str

        struct Gate:
            width: int

        def narrowed(thing: Door | Gate) -> with str:
            mut said = 'gate'
            if thing is Door:
                said = thing.name
            lend said

        def door_first() -> str:
            mut seen = ''
            with narrowed(Door(name='front')) as got:
                seen = got
            with narrowed(Gate(width=2)) as got:
                seen = seen + ' ' + got
            return seen

        def gate_first() -> str:
            mut seen = ''
            with narrowed(Gate(width=2)) as got:
                seen = got
            with narrowed(Door(name='front')) as got:
                seen = seen + ' ' + got
            return seen

        def twice(first: Door | Gate, second: Door | Gate) -> with str:
            mut seen = ''
            with narrowed(first) as got:
                seen = got
            with narrowed(second) as got:
                seen = seen + ' ' + got
            lend seen

        def nested() -> str:
            mut seen = ''
            with twice(Gate(width=1), Door(name='front')) as got:
                seen = got
            with twice(Door(name='back'), Gate(width=2)) as got:
                seen = seen + ' | ' + got
            return seen

        def main(stdout: Stdout):
            stdout.print(door_first())
            stdout.print(gate_first())
            stdout.print(nested())
        ",
        "front gate\ngate front\ngate front | back gate\n",
    );
}

/// A nested `def` holds its own copy of each name around it that it reads, as the name is where
/// it's written, as an arrow function does, and as the compiled program does (fennec#2827). One
/// written on each turn of a loop and kept reads what the names held on its turn.
#[test]
fn a_nested_function_holds_what_it_reads_as_it_was_where_its_written() {
    prints(
        "
        def main(stdout: Stdout):
            mut getters: list[() -> int] = []
            mut total = 0
            for turn in range(3):
                total += turn + 1
                def get() -> int:
                    return total
                getters.append(get)
            stdout.print([getter() for getter in getters])
        ",
        "[1, 3, 6]\n",
    );
}

/// An error carries notes: `add_note` adds one and `notes()` reads them, and printing it shows
/// none. A cleanup that fails for a failed block has its failure noted on the block's, as it
/// prints, when it's a `fail` or a line whose whole value is a `?`, and the rest of the cleanup is
/// skipped; a `?` deeper in a line takes the block's place instead, as `docs/language.md` says.
/// The oracle kept the block's failure every time, and gave `deep 3` where the compiled program
/// gives `deep 503`. What it prints is what the compiled program printed.
#[test]
fn an_error_carries_notes_and_a_failing_cleanup_notes_or_replaces_it() {
    prints(
        "
        error Refused:
            code: int

        struct Tally:
            count: int

        def guarded(code: int, stdout: Stdout) -> with Tally fails Refused:
            stdout.print('guard', code)
            lend Tally(count=code) except:
                stdout.print('unguard', code)
                if code % 3 == 0:
                    fail Refused(code=code + 1000)
                stdout.print('unguarded', code)
            stdout.print('released', code)

        def run(code: int, refuse: bool, stdout: Stdout) -> int fails Refused:
            with guarded(code, stdout)? as tally:
                if refuse:
                    fail Refused(code=tally.count)
                return tally.count

        def shown(code: int, refuse: bool, stdout: Stdout) -> str:
            value = run(code, refuse=refuse, stdout=stdout) except why:
                return f'refused {why.code} {why.notes()}'
            return str(value)

        def main(stdout: Stdout):
            stdout.print(shown(3, refuse=True, stdout=stdout))
            stdout.print(shown(4, refuse=True, stdout=stdout))
            stdout.print(shown(3, refuse=False, stdout=stdout))
            mut failure = Refused(code=9)
            failure.add_note('first')
            failure.add_note('second')
            stdout.print(failure.notes(), failure)
        ",
        "guard 3\nunguard 3\nrefused 3 [\"Refused(code=1003)\"]\nguard 4\nunguard 4\nunguarded 4\nrefused 4 []\n\
         guard 3\nreleased 3\n3\n[\"first\", \"second\"] Refused(code=9)\n",
    );
    prints(
        "
        error Refused:
            code: int

        struct Tally:
            count: int

        def capped(code: int) -> int fails Refused:
            if code > 2:
                fail Refused(code=code + 500)
            return code

        def plain(code: int, stdout: Stdout) -> with Tally fails Refused:
            lend Tally(count=code) except:
                kept = capped(code)?
                stdout.print('kept', kept)

        def deep(code: int, stdout: Stdout) -> with Tally fails Refused:
            lend Tally(count=code) except:
                stdout.print('deep', capped(code)?)

        def run_plain(code: int, stdout: Stdout) -> int fails Refused:
            with plain(code, stdout)? as tally:
                if tally.count > 0:
                    fail Refused(code=tally.count)
                return 0

        def run_deep(code: int, stdout: Stdout) -> int fails Refused:
            with deep(code, stdout)? as tally:
                if tally.count > 0:
                    fail Refused(code=tally.count)
                return 0

        def main(stdout: Stdout):
            first = run_plain(3, stdout) except why:
                stdout.print('plain', why.code)
                0
            second = run_deep(3, stdout) except why:
                stdout.print('deep', why.code)
                0
            stdout.print(first, second)
        ",
        "plain 3\ndeep 503\n0 0\n",
    );
}

/// Notes added to an error kept in a `shared` value, under its lock, are the error's own, as the
/// compiled program printed them (`workers/notes_kept_under_a_lock.fen`).
#[test]
fn notes_kept_under_a_lock_are_the_errors_own() {
    let (printed, ended) =
        ran(include_str!("../../fennec/tests/fixtures/workers/notes_kept_under_a_lock.fen"));
    assert_eq!(ended, Ended::Exited(0), "{printed}");
    assert_eq!(printed, include_str!("../../fennec/tests/fixtures/workers/notes_kept_under_a_lock.out"));
}

#[test]
fn a_loop_and_a_block_keep_their_names_to_themselves() {
    prints(
        "
        def main(stdout: Stdout):
            at = 9
            for at in range(3):
                stdout.print(at)
            stdout.print(at)
        ",
        "0\n1\n2\n9\n",
    );
}

/// A call that can fail gets its own line with `except`, and a chain from what it gave ends in
/// `else` at the first step that's missing.
#[test]
fn an_else_ends_a_chain_at_a_missing_step() {
    prints(
        "
        error Lost:
            why: str

        struct Part:
            name: str

        def find(n: int) -> Part fails Lost:
            if n > 1: fail Lost(why='no such part')
            return Part(name='gear')

        def main(stdout: Stdout):
            first = find(1) except Lost(): None
            second = find(2) except Lost(): None
            stdout.print(first.name else '?', second.name else '?')
            counts = {'a': 1}
            stdout.print(counts.get('b') else 0, counts.get('a') else 0)
        ",
        "gear ?\n0 1\n",
    );
}

#[test]
fn what_it_doesnt_model_is_refused_by_name() {
    let (printed, ended) = ran("
        from std import compress

        def main(stdout: Stdout):
            stdout.print('before')
            stdout.print(compress.gzip(bytes([1, 2])))
        ");
    assert_eq!(printed, "");
    assert_eq!(ended, Ended::Unsupported("std.compress.gzip".to_owned()));
    let (_, ended) = ran("
        def main(stdout: Stdout, process: Process):
            stdout.print('hi')
        ");
    assert_eq!(ended, Ended::Unsupported("the capability Process".to_owned()));
}

#[test]
fn a_run_that_goes_on_too_long_is_stopped() {
    let source = "def main(stdout: Stdout):\n    mut n = 0\n    while True:\n        n = (n + 1) % 7\n";
    let outcome = run_source_within(source, "test.fen", 100_000, Workdir::current());
    assert_eq!(outcome.ended, Ended::PastBudget("ran too long".to_owned()));
}

/// The runs of every order of a program's tasks' messages share one budget of steps, so a
/// program whose every order is a long run is refused within it, saying it ran out across orders,
/// and never read as one that's stuck. The budget here is half again what one order takes.
#[test]
fn the_orders_of_tasks_messages_share_one_budget_of_steps() {
    let program = |senders: &str| {
        format!(
            "from std.concurrent import Closed, Crashed, Sender, channel\n\n\
             def told(back: Sender[int], what: int) fails Closed:\n    back.send(what)?\n\n\
             def main(stdout: Stdout) fails Closed | Crashed:\n    mut total = 0\n    \
             with channel[int](size=4) as answers:\n{senders}\n    mut n = 0\n    \
             for _ in range(2000):\n        n = (n + 1) % 7\n    stdout.print(total, n)\n    return\n"
        )
    };
    let one = program(
        "        with launch(() => told(answers.sender(), what=1))?:\n            \
         total += answers.receive() else 0",
    );
    let two = program(
        "        with launch(() => told(answers.sender(), what=1))?:\n            \
         with launch(() => told(answers.sender(), what=2))?:\n                \
         total += answers.receive() else 0\n                total += answers.receive() else 0",
    );
    let ran_within =
        |source: &str, steps: u64| run_source_within(source, "test.fen", steps, Workdir::current());
    // The least budget the one order of `one` runs in.
    let (mut short, mut enough) = (0_u64, 1_000_000_u64);
    assert_eq!(ran_within(&one, enough).ended, Ended::Exited(0));
    while enough - short > 1 {
        let middle = short + (enough - short) / 2;
        if ran_within(&one, middle).ended == Ended::Exited(0) {
            enough = middle;
        } else {
            short = middle;
        }
    }
    assert_eq!(ran_within(&two, 1_000_000).ended, Ended::Exited(0));
    let ended = ran_within(&two, enough * 3 / 2).ended;
    let Ended::PastBudget(why) = ended else { panic!("it ended {ended:?}") };
    assert!(
        why.starts_with("ran out of steps across ") && why.ends_with(" orders of its tasks' messages"),
        "{why}"
    );
}

/// `list.insert` counts a negative place from the end, as `[]` does: `-1` goes before the last
/// item. One before the front stops the program (#2825). The compiled program does
/// the same, in `llvm/lists.rs`'s `a_negative_insert_counts_from_the_end`.
#[test]
fn a_negative_insert_counts_from_the_end() {
    let (printed, ended) = ran("
        def main(stdout: Stdout):
            mut ns = [2, 4]
            ns.insert(-1, 3)
            ns.insert(-3, 1)
            ns.insert(len(ns), 5)
            mut words = ['b', 'd']
            words.insert(-1, 'c')
            words.insert(-3, 'a')
            stdout.print(ns, words)
            ns.insert(-7, 0)
            stdout.print(ns)
        ");
    assert_eq!(printed, "[1, 2, 3, 4, 5] [\"a\", \"b\", \"c\", \"d\"]\n", "{ended:?}");
    let Ended::Stopped(said) = ended else { panic!("{ended:?}") };
    assert!(said.starts_with("error: can't insert at -7 in a list of length 5"), "{said}");
}

/// A struct with no fields is equal to every other of its type: a list with any of them holds one,
/// at its front, a dict or a set keeps one key for them all, and two lists of them are equal when
/// they're as long as each other. The compiled program is to print the same (#2854).
#[test]
fn a_struct_with_no_fields_equals_every_other_of_its_type() {
    prints(
        "
        struct Marker:
            pass

        def main(stdout: Stdout):
            markers = [Marker(), Marker()]
            empty: list[Marker] = []
            stdout.print(Marker() in markers, Marker() in empty, markers.index(Marker()) else -1)
            mut taken = [Marker(), Marker()]
            stdout.print(taken.remove(Marker()) is not None, len(taken), markers.count(Marker()))
            stdout.print(markers == [Marker(), Marker()], markers == [Marker()], [Marker()] == empty)
            mut kinds: dict[Marker, int] = {}
            kinds[Marker()] = 1
            kinds[Marker()] = 2
            stdout.print(len(kinds), kinds[Marker()], Marker() in kinds)
            mut seen: set[Marker] = set()
            seen.add(Marker())
            seen.add(Marker())
            stdout.print(len(seen), Marker() in seen)
        ",
        "True False 0\nTrue 1 2\nTrue False False\n1 2 True\n1 True\n",
    );
}

/// A list's room is known only as far as `docs/language.md` promises it: at least what it
/// holds, and right after `reserve(n)`, at least `n` more. Those comparisons answer, and what
/// they'd answer the same way whatever the runtime's growth rule. The number itself, or a
/// comparison past what's promised, is refused, and so is the reserved room once anything's
/// written. What it prints is what the compiled program printed.
#[test]
fn a_lists_room_is_known_only_as_far_as_its_promised() {
    prints(
        "
        def main(stdout: Stdout):
            mut items: list[int] = []
            items.append(1)
            stdout.print(items.capacity() >= len(items), len(items) <= items.capacity())
            items.reserve(10)
            stdout.print(items.capacity() >= len(items) + 10, items.capacity() > 0)
        ",
        "True True\nTrue True\n",
    );
    let refused = Ended::Unsupported(
        "a list's exact room, which `docs/language.md` promises only to be at least what it holds, \
         and n more right after `reserve(n)`"
            .to_owned(),
    );
    for after in [
        "stdout.print(items.capacity())",
        "stdout.print(items.capacity() >= 3)",
        "stdout.print(items.capacity() == 1)",
        "items.append(2)\n            stdout.print(items.capacity() >= 12)",
    ] {
        let (_, ended) = ran(&format!(
            "
        def main(stdout: Stdout):
            mut items: list[int] = []
            items.append(1)
            items.reserve(10)
            items.clear()
            {after}
        "
        ));
        assert_eq!(ended, refused, "{after}");
    }
}

/// `std.pack` runs from its own source, and what it writes beside a value, the shape hash and the
/// layout, is worked out as `docs/pack.md` pins it: each of the doc's test vectors, from the same
/// program the LLVM test builds, is what the oracle writes too.
#[test]
fn pack_writes_the_headers_docs_pack_md_pins() {
    let doc = include_str!("../../../docs/pack.md");
    let vectors = doc.split("## Test vectors").nth(1).unwrap_or_default();
    let wanted: String = vectors
        .lines()
        .filter(|line| line.starts_with("| `"))
        .map(|line| {
            let cells: Vec<String> = line
                .trim_matches('|')
                .split(" | ")
                .map(|cell| cell.trim().trim_matches('`').to_owned())
                .collect();
            match cells.as_slice() {
                [_, _, hash, layout] => format!("FPK2 {hash} {}\n", layout.replace("\\|", "|")),
                _ => unreachable!("a row of four: {line}"),
            }
        })
        .collect();
    assert!(wanted.lines().count() >= 15, "{wanted}");
    let (printed, ended) = ran(include_str!("../../fennec/tests/fixtures/pack_vectors.fen"));
    assert_eq!(ended, Ended::Exited(0), "{printed}");
    assert_eq!(printed, wanted);
}

/// An `f32` saves as itself in JSON, `std.pack` and TOML, as the compiled program prints it in
/// `llvm::saving::an_f32_saves_as_itself_in_json_pack_and_toml`.
#[test]
fn an_f32_saves_as_itself() {
    let (printed, ended) = ran(include_str!("../../fennec/tests/fixtures/f32_saved.fen"));
    assert_eq!(ended, Ended::Exited(0), "{printed}");
    assert_eq!(printed, include_str!("../../fennec/tests/fixtures/f32_saved.out"));
}

/// A value saved with `pack.dumps` loads back with `pack.loads`, and data for another type is
/// refused by its shape hash. What it prints is what the compiled program printed.
#[test]
fn a_value_packed_loads_back() {
    prints(
        "
        from std import pack

        enum Mood:
            Calm
            Busy(level: int)

        struct Cell:
            name: str
            tags: list[str]
            mood: Mood

        struct Other:
            count: int

        def main(stdout: Stdout):
            data = pack.dumps(Cell(name='a', tags=['x', 'y'], mood=.Busy(level=3)))
            back = pack.loads[Cell](data) except ParseError():
                stdout.print('failed')
                return
            stdout.print(back.name, back.tags, back.mood)
            other = pack.loads[Other](data) except ParseError():
                stdout.print('refused')
                return
            stdout.print(other.count)
        ",
        "a [\"x\", \"y\"] Mood.Busy(level=3)\nrefused\n",
    );
}

/// `std.pack`'s `Packer` and `Unpacker`, named through the module as `pack.Unpacker.of(data)`:
/// values packed one after another read back in turn, a `Table` packed exactly keeps only what's
/// in it, and a stream fed a byte at a time gives each value once all of it has come, `None`
/// before. From Fable's std examples, as the compiled program printed them.
#[test]
fn a_packer_and_an_unpacker_named_through_the_module() {
    prints(
        "
        from std import pack
        from std.collections import Table

        def main(stdout: Stdout) fails ParseError:
            mut out = pack.Packer()
            for word in ['a', 'b']:
                out.add(word)
            mut src = pack.Unpacker.of(out.bytes())
            while True:
                word = src.next[str]()? else break
                stdout.print(word)
            mut names = Table[str]()
            gone = names.add('gone')
            _ = names.add('kept')
            _ = names.remove(gone)
            mut exact = pack.Packer.exact()
            exact.add(names)
            mut kept = pack.Unpacker.of(exact.bytes())
            back = kept.next[Table[str]]()? else Table[str]()
            stdout.print(back.values(), len(back))
            mut numbers = pack.Packer()
            numbers.add(1)
            numbers.add(2)
            mut stream = pack.Unpacker.stream()
            stdout.print(stream.next[int]()?)
            for byte in numbers.bytes():
                stream.feed(bytes([byte]))
                while True:
                    number = stream.next[int]()? else break
                    stdout.print(number)
        ",
        "a\nb\n[\"kept\"] 1\nNone\n1\n2\n",
    );
}

#[test]
fn a_value_of_a_generic_type_prints_with_no_type_arguments() {
    prints(
        "
        struct Holder[T]:
            item: T

        struct Pair[A, B]:
            first: A
            second: B

        def main(stdout: Stdout):
            stdout.print(Holder(item=3), Holder(item='x'), Holder(item=2.5), [Holder(item=1)])
            stdout.print(f'{Holder(item=[1, 2])} {str(Pair(first=4, second=Holder(item=True)))}')
        ",
        "Holder(item=3) Holder(item=\"x\") Holder(item=2.5) [Holder(item=1)]\nHolder(item=[1, 2]) Pair(first=4, second=Holder(item=True))\n",
    );
}

#[test]
fn a_table_gives_each_item_an_id_that_finds_it_or_nothing() {
    let (printed, ended) = ran("
        from std.collections import Table

        struct Unit:
            health = 1

        def main(stdout: Stdout):
            mut names = Table[str]()
            first = names.add('a')
            _ = names.add('b')
            third = names.add('c')
            _ = names.remove(first)
            _ = names.remove(third)
            fourth = names.add('d')
            fifth = names.add('e')
            stdout.print(names, len(names), fourth, fifth, fourth == first, first in names, names.get(first))
            mut copied = names
            _ = copied.add('f')
            stdout.print(copied == names, names.items())
            mut units = Table[Unit]()
            unit_id = units.add(Unit())
            units[unit_id].health += 5
            for ref unit in units:
                unit.health *= 2
            for found, ref unit in units.items():
                if found == unit_id:
                    unit.health += 1
            stdout.print(units, units.update(unit_id, Unit(health=9)), units[unit_id].health)
            _ = units.remove(unit_id)
            stdout.print(units[unit_id])
        ");
    assert_eq!(
        printed,
        "Table([\"d\", \"b\", \"e\"]) 3 Id(0) Id(2) False False None\n\
         False [(Id(0), \"d\"), (Id(1), \"b\"), (Id(2), \"e\")]\n\
         Table([Unit(health=13)]) True 9\n"
    );
    let Ended::Stopped(said) = ended else { panic!("it ended {ended:?}") };
    assert!(
        said.starts_with(
            "error: this Id finds nothing in this Table: its item was taken out, or it's from another Table\n"
        ),
        "{said}"
    );
}

/// Writes a kit's files into a folder of its own, and runs it.
fn kit_ran(name: &str, files: &[(&str, &str)]) -> std::io::Result<(String, Ended)> {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("oracle-kits").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap_or(&dir))?;
        std::fs::write(&path, text.replace('\'', "\""))?;
    }
    let outcome = fennec_oracle::run_path(&dir, name);
    Ok((String::from_utf8_lossy(&outcome.stdout).into_owned(), outcome.ended))
}

const KIT_TOML: &str = "name = 'shapes'\nversion = '0.1.0'\nfennec = '0.0.1'\n\n[dependencies]\n";

#[test]
fn a_kit_is_its_modules_merged_as_the_compiler_merges_them() {
    let main = "\
from shapes import Shape, area as size_of
from world import physics
import world.weather as sky

def main(stdout: Stdout):
    shapes = [Shape.Circle(2), physics.square(3)]
    for shape in shapes:
        stdout.print(size_of(shape), physics.fall(shape))
    stdout.print(sky.today(), sky.Kind.Rain, physics.GRAVITY)
";
    let shapes = "\
enum Shape:
    Circle(radius: int)
    Square(side: int)

def area(shape: Shape) -> int:
    match shape:
        case .Circle(radius):
            return 3 * radius * radius
        case .Square(side):
            return side * side
";
    let physics = "\
from shapes import Shape, area

GRAVITY = 10

def square(side: int) -> Shape:
    return .Square(side)

def fall(shape: Shape) -> int:
    return area(shape) * GRAVITY
";
    // `Shape` has a `Square` too, but this file can't see it, so `.Square` is a `Kind`.
    let weather = "\
enum Kind:
    Sun
    Rain
    Square

def today() -> Kind:
    kind = .Square
    return kind
";
    let files = [
        ("kit.toml", KIT_TOML),
        ("src/main.fen", main),
        ("src/shapes.fen", shapes),
        ("src/world/physics.fen", physics),
        ("src/world/weather.fen", weather),
    ];
    let (printed, ended) = kit_ran("merged", &files).unwrap();
    assert_eq!(ended, Ended::Exited(0), "it printed:\n{printed}");
    assert_eq!(printed, "12 120\n9 90\nKind.Square Kind.Rain 10\n");
    let depends =
        KIT_TOML.replace("[dependencies]\n", "[dependencies]\nphysics = { folder = '../physics' }\n");
    let (_, ended) = kit_ran("depends", &[("kit.toml", &depends), ("src/main.fen", main)]).unwrap();
    assert_eq!(ended, Ended::Unsupported("a kit with dependencies".to_owned()));
}

/// The files of a kit share one set of top-level names, as the compiler's loader holds them to:
/// two files defining `area`, each imported by a file of its own, is refused, where the oracle used
/// to run whichever `area` came last.
#[test]
fn a_name_two_files_of_a_kit_define_is_refused() {
    let main = "from squares import area\nimport report\n\ndef main(stdout: Stdout):\n    stdout.print(area(3), report.circle(3))\n";
    let files = [
        ("kit.toml", KIT_TOML),
        ("src/main.fen", main),
        ("src/squares.fen", "def area(side: int) -> int:\n    return side * side\n"),
        ("src/circles.fen", "def area(radius: int) -> int:\n    return 3 * radius * radius\n"),
        (
            "src/report.fen",
            "from circles import area\n\ndef circle(radius: int) -> int:\n    return area(radius)\n",
        ),
    ];
    let (_, ended) = kit_ran("two_areas", &files).unwrap();
    let Ended::Invalid(why) = ended else { panic!("it ended {ended:?}") };
    assert!(why.contains("`area` is defined in `squares` and in `circles`"), "{why}");
}

/// What each file imports from the standard library is its own, as the checker has it: `pick` is
/// `floor` in the file that imports it so and `ceil` in the file that imports that, `dumps` is
/// JSON's in one and TOML's in the other, and the program's `id_at` is its own beside the
/// `id_at` `std.collections` imports for its `Deque`. The oracle refused each, where one table of
/// imports for every file couldn't hold both. What it prints is what the compiled program printed.
#[test]
fn what_each_file_imports_is_its_own() {
    let main = "\
from std.collections import Deque
from std.json import dumps
from std.math import floor as pick, sqrt as id_at
from shapes import Point
import other

def main(stdout: Stdout):
    stdout.print(pick(2.7), other.lifted(2.7), id_at(16.0))
    stdout.print(dumps(Point(x=1, y=2)))
    stdout.print(other.saved(Point(x=3, y=4)))
    mut queue = Deque.of([1, 2])
    queue.appendleft(0)
    stdout.print(len(queue), queue[0])
";
    let other = "\
from std.math import ceil as pick
from std.toml import dumps
from shapes import Point

def lifted(number: float) -> int:
    return pick(number)

def saved(point: Point) -> str:
    return dumps(point)
";
    let files = [
        ("kit.toml", KIT_TOML),
        ("src/main.fen", main),
        ("src/other.fen", other),
        ("src/shapes.fen", "struct Point:\n    x: int\n    y: int\n"),
    ];
    let (printed, ended) = kit_ran("own_imports", &files).unwrap();
    assert_eq!(ended, Ended::Exited(0), "it printed:\n{printed}");
    assert_eq!(printed, "2 3 4.0\n{'x': 1, 'y': 2}\nx = 3\ny = 4\n\n3 0\n".replace('\'', "\""));
}

/// A program's own function with a builtin's name is its own, and std's code still calls the
/// builtin, by the checker's rule: std's `Tree.descendants` reverses with `reversed` and
/// `url.parse` fills in a `Url` with `copy`. The oracle ran the program's `reversed` from std's
/// code, and printed `right, left, leaf`. What it prints is what the compiled program printed.
#[test]
fn a_program_defining_builtin_names_changes_nothing_std_does() {
    prints(
        "
        from std import collections, url

        def copy(number: int) -> int:
            return number + 7

        def reversed(items: list[str]) -> list[str]:
            return items

        def main(stdout: Stdout):
            mut tree = collections.Tree[str]()
            root = tree.add('root')
            left = tree.add('left', parent=root)
            _ = tree.add('leaf', parent=left)
            _ = tree.add('right', parent=root)
            stdout.print(', '.join([tree[node] for node in tree.descendants(root)]))
            found = url.parse('http://example.com/a?b=1#top') except why:
                stdout.print(f'{why}')
                return
            stdout.print(found.scheme, found.fragment, found.path, copy(1), reversed(['a', 'b']))
        ",
        "left, leaf, right\nhttp top /a 8 [\"a\", \"b\"]\n",
    );
}

#[test]
fn json_writes_a_value_as_its_type_saves_it_and_reads_it_back() {
    prints(
        "
        from std import json

        enum Tile:
            Floor
            Door(locked: bool)

        struct Room:
            name: str
            tiles: list[Tile]
            doors: dict[str, int]
            corners: dict[(int, int), str]
            pet: str? = None
            @serialize(name='Size')
            size = (3, 4)
            @skip
            seen = 0

        def main(stdout: Stdout):
            room = Room(
                name='hall',
                tiles=[Tile.Floor, Tile.Door(locked=True)],
                doors={'north': 1},
                corners={(0, 0): 'start'},
            )
            text = json.dumps(room)
            stdout.print(text)
            stdout.print(json.dumps(room.doors, indent=2))
            back = json.loads[Room](text)?
            stdout.print(back == room, back.pet is None, back.seen)
            stdout.print(json.loads[list[int?]]('[1, null, 3]')?)
        ",
        "{\"name\": \"hall\", \"tiles\": [\"Floor\", {\"Door\": {\"locked\": true}}], \"doors\": {\"north\": 1}, \
         \"corners\": [[[0, 0], \"start\"]], \"pet\": null, \"Size\": [3, 4]}\n\
         {\n  \"north\": 1\n}\n\
         True True 0\n\
         [1, None, 3]\n",
    );
}

/// A JSON null is a value, never a field left out: JSON's `none_next` is always false (json.fen),
/// so a field that isn't optional fails on a null rather than taking its default.
#[test]
fn a_json_null_is_a_value_and_never_a_field_left_out() {
    prints(
        r#"
        from std import json

        struct Settings:
            port = 8080

        struct Hint:
            words: str
            missing: bool

            def serialize(self, ref out: Serializer):
                out.text(self.words)

            def deserialize(ref src: Deserializer) -> Hint fails ParseError:
                missing = src.none_next()
                if src.none()?: return Hint(words="no hint", missing=missing)
                return Hint(words=src.text()?, missing=missing)

        def main(stdout: Stdout):
            for text in ["{\"port\": null}", "{}"]:
                found = json.loads[Settings](text) except why:
                    stdout.print(text, "->", why)
                    continue
                stdout.print(text, "->", found)
            for text in ["null", "\"look\""]:
                stdout.print(text, "->", json.loads[Hint](text)?)
        "#,
        "{\"port\": null} -> `port` should be an int, but it's null\n\
         {} -> Settings(port=8080)\n\
         null -> Hint(words=\"no hint\", missing=False)\n\
         \"look\" -> Hint(words=\"look\", missing=False)\n",
    );
}

/// A type's own `deserialize` reading `src.map` gets every pair as the text gives it, a key given
/// twice too, and tuple keys through the format's `Deserializer`: `SortedMap.of` keeps the last.
#[test]
fn a_sorted_map_loads_every_pair_as_given_with_tuple_keys_too() {
    prints(
        r#"
        from std import json
        from std.collections import SortedMap

        def main(stdout: Stdout) fails ParseError:
            stdout.print(json.loads[SortedMap[str, int]]("{\"a\": 1, \"a\": 2}")?)
            stdout.print(json.loads[SortedMap[(int, int), str]]("[[[2, 1], \"b\"], [[0, 5], \"a\"]]")?)
            stdout.print(json.loads[SortedMap[float, int]]("[[1.5, 2], [1.5, 3]]")?)
        "#,
        "SortedMap({\"a\": 2})\n\
         SortedMap({(0, 5): \"a\", (2, 1): \"b\"})\n\
         SortedMap({1.5: 3})\n",
    );
}

#[test]
fn json_writes_floats_to_read_back_the_same_and_escapes_only_what_it_must() {
    prints(
        "
        from std import json

        def main(stdout: Stdout):
            floats = [1e20, 1e-7, -0.0, 0.1, 100.0]
            stdout.print(json.dumps(floats))
            stdout.print(json.loads[list[float]](json.dumps(floats))? == floats)
            stdout.print(json.dumps('tab\\there \\'quoted\\' \\\\ \\u0001 \\u0085 é'))
            stdout.print(json.loads[str]('\\'\\\\u00e9t\\\\u00e9 \\\\ud83d\\\\ude00\\'')?)
        ",
        "[1e20, 1e-7, -0.0, 0.1, 100.0]\nTrue\n\"tab\\there \\\"quoted\\\" \\\\ \\u0001 \\u0085 é\"\nété 😀\n",
    );
}

/// `round` gives the float the runtime gives at every place. Its powers of ten are the exact ones
/// written out and, past those, the float nearest each: multiplying tens together gives another
/// float from ten to the 33 on, and rounding to those places then came out one bit off.
#[test]
fn rounding_scales_by_the_power_of_ten_nearest_it() {
    prints(
        "
        def main(stdout: Stdout):
            stdout.print([round(0.12345678901234568, places) for places in [1, 5, 9, 15, 16, 17, 22]])
            stdout.print([round(1.2345678901234567e40, places) for places in [-22, -23, -33, -34, -37, -39, -40]])
        ",
        "[0.1, 0.12346, 0.123456789, 0.123456789012346, 0.1234567890123457, 0.12345678901234568, \
         0.12345678901234568]\n[1.2345678901234566e+40, 1.2345678901234566e+40, 1.2345679e+40, 1.234568e+40, \
         1.235e+40, 1.2e+40, 1e+40]\n",
    );
}

/// `std.math` runs from its own Fennec source: its vectors, `dot`, and `lerp` taken under
/// another name with named arguments. `sin` and a float's `**` are `libm`'s, as the docs say,
/// an int given to `sqrt` is a float, and `reversed` of a tuple is a list. What it prints is what
/// the compiled program printed.
#[test]
fn std_math_runs_from_its_own_source() {
    prints(
        "
        from std import math
        from std.math import Vec3, lerp as blend, sin, sqrt

        def main(stdout: Stdout):
            a = Vec3(x=1.0, y=-2.0, z=3.0)
            b = Vec3.zero() + Vec3(x=0.5, y=0.5, z=0.5)
            stdout.print(a + b, abs(a - b), a.dot(b), a.cross(b))
            stdout.print(a.normalize().length(), math.dot([1.0, 2.0, 3.0], [4.0, 5.0, 6.0]))
            stdout.print(blend(start=0.0, end=10.0, amount=0.25), sqrt(16), sin(1.0), 2.0 ** 0.3)
            stdout.print(reversed((1, 2, 3)), len([a, b]), abs(-1.5))
            return
        ",
        "Vec3(x=1.5, y=-1.5, z=3.5) Vec3(x=0.5, y=2.5, z=2.5) 1.0 Vec3(x=-2.5, y=1.0, z=1.5)\n\
         0.99999994 32.0\n\
         2.5 4.0 0.8414709848078965 1.2311444133449163\n\
         [3, 2, 1] 2 1.5\n",
    );
    // A program's own type with the name of one of the module's is its own, renamed as the checker
    // renames it, never mixed up with the module's.
    prints(
        "
        from std.math import sqrt

        struct Vec3:
            x: float

        def main(stdout: Stdout):
            stdout.print(Vec3(x=sqrt(4.0)))
        ",
        "Vec3(x=2.0)\n",
    );
}

/// `std.collections` runs from its own Fennec source too: a `Deque`, a `Heap` and a
/// `SortedMap`, with the `len(x)` its code has written as `x.len()` on a list and a dict. What
/// it prints is what the compiled program printed.
#[test]
fn std_collections_runs_from_its_own_source() {
    prints(
        "
        from std.collections import Deque, Heap, SortedMap

        def main(stdout: Stdout):
            mut queue = Deque.of([1, 2, 3])
            queue.append(4)
            first = queue.popleft() else 0
            stdout.print(queue, first, queue == Deque.of([2, 3, 4]))
            mut heap = Heap.of([5, 1, 4])
            heap.push(2)
            stdout.print(heap.pop() else 0, heap.pop() else 0, len(heap))
            mut counts = SortedMap[str, int]()
            for word in ['fox', 'den', 'kit', 'den']:
                counts[word] = (counts.get(word) else 0) + 1
            stdout.print(counts, counts.keys())
            return
        ",
        "Deque([2, 3, 4]) 1 True\n1 2 2\nSortedMap({\"den\": 2, \"fox\": 1, \"kit\": 1}) [\"den\", \"fox\", \"kit\"]\n",
    );
}

/// A position read through a type's own plain `def []` is worked out once, whatever is read of the
/// item: its field, a list in it, or that list's length. Before, the oracle worked it out again to
/// read the item, so `shelf[step(ref n)].name` moved on by two. What it prints is what the compiled
/// program printed.
#[test]
fn a_position_through_a_plain_index_is_worked_out_once() {
    prints(
        "
        struct Job:
            name: str
            tags: list[int]

        struct Shelf:
            jobs: list[Job]

            def [](self, at: int) -> Job:
                return self.jobs[at]

        def step(ref n: int) -> int:
            n += 1
            return n

        def main(stdout: Stdout):
            shelf = Shelf([Job('a', [1]), Job('b', [2, 3]), Job('c', [4]), Job('d', [])])
            mut n = -1
            stdout.print(shelf[step(ref n)].name, n)
            stdout.print(len(shelf[step(ref n)].tags), n)
            stdout.print(4 in shelf[step(ref n)].tags, n)
            shelves = [shelf]
            stdout.print(shelves[step(ref n) - 3][3].name, n)
            stdout.print(shelves[step(ref n) - 4][step(ref n) - 4].name, n)
        ",
        "a 0\n2 1\nTrue 2\nd 3\nb 5\n",
    );
}

/// What's indexed is read before its index, left to right, as `docs/decisions.md` says: an index
/// that grows a list, or changes a dict's value, reads the list or dict from before. An index too
/// big for the list as it was stops the program, though the list has grown to hold it. What it
/// prints is what the compiled program printed, the same on three runs.
#[test]
fn what_is_indexed_is_read_before_its_index() {
    let (printed, ended) = ran(INDEXED_BEFORE_ITS_INDEX);
    assert_eq!(printed, "2 [1, 2, 3, 5]\n1 {\"a\": 101}\n3\n");
    let Ended::Stopped(said) = ended else { panic!("{ended:?}") };
    assert!(said.contains("index 1 is out of range for length 1"), "{said}");
}

/// A built-in method that only reads what it's called on reads it before its arguments, left to
/// right, as a method the program writes does (`a_call_reads_what_it_is_made_on_before_its_arguments`):
/// a dict's `get`, a list's `count` and a string's `split`, each given an argument that changes
/// what it's called on, see it as it was. What it prints is what the compiled program printed.
/// `title` and `capitalize` as `std`'s `str.fen` writes them: a letter after another is lower,
/// and one starting a word is in title case, which for `ß` is `Ss` and for `ǆ` is `ǅ`. Before,
/// each ended the run as one the oracle doesn't model (#2826). What it prints is what the
/// compiled program printed.
#[test]
fn title_and_capitalize_start_each_word_or_the_text_in_title_case() {
    prints(
        "
        def main(stdout: Stdout):
            stdout.print('red fox-s den'.title(), 'fOX'.capitalize(), 'ßa ǆx 3d'.title())
            stdout.print('['+ ''.capitalize() + ']', 'ǉubav'.capitalize())
        ",
        "Red Fox-S Den Fox Ssa ǅx 3D\n[] ǈubav\n",
    );
}

/// `main` is given the arguments and standard input the run is, as a compiled run is: `args`
/// without the program's name, and each line of input without its `\n` and a `\r` before it.
/// Before, both were always empty, so no program that reads them was compared (#2826).
#[test]
fn main_is_given_the_arguments_and_input_the_run_is() {
    let given = Workdir::current().given(
        vec!["north".to_owned(), "two words".to_owned()],
        b"first\r\nsecond\nlast, with no end".to_vec(),
    );
    let (printed, ended) = ran_in(
        "
        def main(stdout: Stdout, stdin: Stdin, args: Args):
            stdout.print(len(args), args[0], args[-1])
            for arg in args:
                stdout.print(f'arg {arg}')
            stdout.print(stdin.read_line()? else 'none')
            stdout.print(stdin.read_chunk(3)?)
            for line in stdin.lines():
                stdout.print(f'line {line}')
            stdout.print(stdin.read_line()? else 'none', len(stdin.read_chunk(5)?))
        ",
        given,
    );
    assert_eq!(ended, Ended::Exited(0), "it printed:\n{printed}");
    assert_eq!(
        printed,
        "2 north two words\narg north\narg two words\nfirst\nbytes([115, 101, 99])\nline ond\nline last, with no end\nnone 0\n"
    );
}

#[test]
fn a_built_in_method_that_only_reads_reads_what_it_is_called_on_first() {
    prints(
        "
        struct Tally:
            items: list[int]
            names: dict[str, int]
            text: str

            def key(ref self) -> str:
                self.names['a'] = self.names['a'] + 100
                return 'a'

            def grow(ref self) -> int:
                self.items.append(1)
                return 1

            def renamed(ref self) -> str:
                self.text = 'b,b'
                return ','

        def main(stdout: Stdout):
            mut tally = Tally(items=[1, 1], names={'a': 1}, text='a,a,a')
            stdout.print(tally.names.get(tally.key()), tally.names)
            stdout.print(tally.items.count(tally.grow()), tally.items)
            stdout.print(tally.text.split(tally.renamed()), tally.text)
            return
        ",
        "1 {\"a\": 101}\n2 [1, 1, 1]\n[\"a\", \"a\", \"a\"] b,b\n",
    );
}

const INDEXED_BEFORE_ITS_INDEX: &str = "
        struct Tally:
            items: list[int]
            count: int
            names: dict[str, int]

            def grow(ref self) -> int:
                self.items.append(self.count + 5)
                self.count += 1
                return self.count

            def key(ref self) -> str:
                self.names['a'] = self.names['a'] + 100
                return 'a'

        def main(stdout: Stdout):
            mut tally = Tally(items=[1, 2, 3], count=0, names={'a': 1})
            stdout.print(tally.items[tally.grow()], tally.items)
            stdout.print(tally.names[tally.key()], tally.names)
            stdout.print(tally.items[tally.count + 1])
            mut short = Tally(items=[1], count=0, names={'a': 1})
            stdout.print(short.items[short.grow()])
            return
        ";

/// Places through a type's own `def []`, as `docs/decisions.md` sets them out. Through the plain
/// form beside a `def []=`, a change reads the part, changes the copy and writes it back once,
/// nested too, and once for a method that changes it twice. Through the `ref` form a position is
/// a place, which `for ref`, `parallel`, a `ref` argument and `=` reach, its empty positions
/// skipped. What it prints is what the compiled program printed.
#[test]
fn a_types_own_index_reads_writes_back_and_gives_positions() {
    prints(
        "
        struct Part:
            name: str
            x = 0

            def moved(ref self, by: int):
                self.x += by
                self.x += by

        struct Shelf:
            parts: list[Part]
            writes = 0

            def [](self, at: int) -> Part:
                return self.parts[at]

            def []=(ref self, at: int, part: Part):
                self.parts[at] = part
                self.writes += 1

        struct Room:
            shelf: Shelf

            def [](self, name: str) -> Shelf:
                return self.shelf

            def []=(ref self, name: str, shelf: Shelf):
                self.shelf = shelf

        struct Slots:
            items = list[int]()
            alive = list[bool]()

            def len(self) -> int:
                return len(self.items)

            def is_live(self, at: int) -> bool:
                return self.alive[at]

            def [](ref self, at: int) -> int:
                return self.items[at]

        def bumped(ref value: int):
            value += 100

        def main(stdout: Stdout):
            mut shelf = Shelf(parts=[Part(name='bolt'), Part(name='nut')])
            shelf[0].x += 3
            shelf[1].moved(2)
            stdout.print(shelf[0].name, shelf.parts, shelf.writes)
            mut room = Room(shelf=shelf)
            room['back'][1].x = 9
            stdout.print(room.shelf.parts, room.shelf.writes, shelf.writes)
            mut slots = Slots(items=[1, 2, 3], alive=[True, False, True])
            for ref slot in slots:
                slot *= 10
            for ref slot in parallel(slots):
                slot += 1
            bumped(ref slots[1])
            slots[0] = 7
            stdout.print(slots.items, len(slots))
            return
        ",
        "bolt [Part(name=\"bolt\", x=3), Part(name=\"nut\", x=4)] 2\n\
         [Part(name=\"bolt\", x=3), Part(name=\"nut\", x=9)] 3 2\n\
         [7, 102, 31] 3\n",
    );
}

/// A field of a part read through a type's plain `def []` and lent by `ref` to a call comes back
/// at the call's end, is checked against its struct's `where` rule, and is written back through
/// `def []=`, nested too, in a program with `where` rules anywhere. The oracle used to look for
/// the part after writing it back, and refused such a program, "a place whose name is gone": the
/// night of 2026-12-04's random program 155 for seed 47264438176 (#3087). A part kept within its
/// rule is written back; one that breaks it stops the program at the call. What each prints is
/// what the compiled program printed.
#[test]
fn a_part_lent_through_a_types_own_index_is_checked_and_written_back() {
    prints(
        PART_LENT_THROUGH_AN_INDEX,
        "[Part(name=\"bolt\", x=11), Part(name=\"nut\", x=3)] 1\n\
         [Gauge(name=\"a\", level=5), Gauge(name=\"b\", level=10)] 2\n\
         [Gauge(name=\"a\", level=7), Gauge(name=\"b\", level=10)] 3\n",
    );
    let (printed, ended) = ran(PART_BROKEN_THROUGH_AN_INDEX);
    assert_eq!(printed, "[Gauge(name=\"a\", level=15)] 1\n");
    let broken = "this breaks the `where` rule on `Gauge.level`\n  --> test.fen:23:5\n";
    assert!(matches!(&ended, Ended::Stopped(said) if said.contains(broken)), "{ended:?}");
}

const PART_LENT_THROUGH_AN_INDEX: &str = r#"struct Part:
    name: str
    x = 0

struct Shelf:
    parts: list[Part]
    writes = 0

    def [](self, at: int) -> Part:
        return self.parts[at]

    def []=(ref self, at: int, part: Part):
        self.parts[at] = part
        self.writes += 1

struct Gauge:
    name: str
    level = 0 where level <= 20

struct Rack:
    gauges: list[Gauge]
    writes = 0

    def [](self, at: int) -> Gauge:
        return self.gauges[at]

    def []=(ref self, at: int, gauge: Gauge):
        self.gauges[at] = gauge
        self.writes += 1

struct Room:
    rack: Rack

    def [](self, name: str) -> Rack:
        return self.rack

    def []=(ref self, name: str, rack: Rack):
        self.rack = rack

def bumped(ref value: int, by: int):
    value += by

def dipped(ref value: int, by: int):
    value += by
    value -= by

def main(stdout: Stdout):
    mut shelf = Shelf(parts=[Part(name="bolt", x=2), Part(name="nut", x=3)])
    bumped(ref shelf[0].x, by=9)
    stdout.print(shelf.parts, shelf.writes)
    mut rack = Rack(gauges=[Gauge(name="a", level=5), Gauge(name="b")])
    dipped(ref rack[0].level, by=30)
    bumped(ref rack[1].level, by=10)
    stdout.print(rack.gauges, rack.writes)
    mut room = Room(rack=rack)
    bumped(ref room["back"][0].level, by=2)
    stdout.print(room.rack.gauges, room.rack.writes)
"#;

const PART_BROKEN_THROUGH_AN_INDEX: &str = r#"struct Gauge:
    name: str
    level = 0 where level <= 20

struct Rack:
    gauges: list[Gauge]
    writes = 0

    def [](self, at: int) -> Gauge:
        return self.gauges[at]

    def []=(ref self, at: int, gauge: Gauge):
        self.gauges[at] = gauge
        self.writes += 1

def bumped(ref value: int, by: int):
    value += by

def main(stdout: Stdout):
    mut rack = Rack(gauges=[Gauge(name="a", level=5)])
    bumped(ref rack[0].level, by=10)
    stdout.print(rack.gauges, rack.writes)
    bumped(ref rack[0].level, by=30)
    stdout.print(rack.gauges, rack.writes)
"#;

/// Through a type's own `def []`, every built-in method that changes its value is written back
/// through `def []=`, as compiled code does: a list's `sort`, with a key too, and `remove_where`,
/// and a table's `add`, `modify` and `remove_where`. One that only reads, a list's `count`,
/// `index` and `get` or a table's `values` and `get`, writes nothing back. What it prints is what
/// the compiled program printed, built for dev and with `--release`.
#[test]
fn every_change_through_a_types_own_index_is_written_back() {
    prints(
        "
        from std.collections import Table

        struct Point:
            x: int

        def bump(ref point: Point):
            point.x += 5

        struct Shelf:
            rows: list[list[int]]
            writes = 0

            def [](self, at: int) -> list[int]:
                return self.rows[at]

            def []=(ref self, at: int, row: list[int]):
                self.rows[at] = row
                self.writes += 1

        struct Desk:
            tables: list[Table[Point]]
            writes = 0

            def [](self, at: int) -> Table[Point]:
                return self.tables[at]

            def []=(ref self, at: int, table: Table[Point]):
                self.tables[at] = table
                self.writes += 1

        def main(stdout: Stdout):
            mut shelf = Shelf(rows=[[3, 1, 3], [5, 4, 6]])
            stdout.print(shelf[0].count(3), shelf[0].index(1), shelf[0].get(9), shelf.writes)
            shelf[0].sort()
            stdout.print(shelf.rows, shelf.writes)
            shelf[1].sort(key=item => 0 - item)
            stdout.print(shelf.rows, shelf.writes)
            shelf[1].remove_where(item => item > 5)
            stdout.print(shelf.rows, shelf.writes)
            mut desk = Desk(tables=[Table[Point]()])
            made = desk[0].add(Point(x=1))
            other = desk[0].add(Point(x=2))
            stdout.print(len(desk[0].values()), desk.writes)
            _ = desk[0].modify(made, bump)
            stdout.print(desk[0].get(made), desk.writes)
            desk[0].remove_where(point => point.x > 3)
            stdout.print(desk[0].get(made), desk[0].get(other), desk.writes)
            return
        ",
        "2 1 None 0\n\
         [[1, 3, 3], [5, 4, 6]] 1\n\
         [[1, 3, 3], [6, 5, 4]] 2\n\
         [[1, 3, 3], [5, 4]] 3\n\
         2 2\n\
         Point(x=6) 3\n\
         None Point(x=2) 4\n",
    );
}

/// A built-in method the oracle doesn't know changes its value or only reads it, called through
/// a type's own `def []`, is refused: writing it back or not could each be wrong.
#[test]
fn a_method_through_a_types_own_index_not_known_to_change_or_read_is_refused() {
    let (_, ended) = ran("
        struct Blobs:
            items: list[bytes]

            def [](self, at: int) -> bytes:
                return self.items[at]

            def []=(ref self, at: int, item: bytes):
                self.items[at] = item

        def main(stdout: Stdout):
            mut blobs = Blobs(items=['hi'.encode()])
            stdout.print(blobs[0].hex())
            return
        ");
    assert_eq!(
        ended,
        Ended::Unsupported(
            "the method `hex` through a type's own `def []`, not known to change its value or only read it"
                .to_owned()
        )
    );
}

/// A change through a type's own `def []=` that fails partway keeps what it changed before the
/// failure: the part is written back, since only `lock ... as ref` rolls back. What it prints is
/// what the compiled program printed, built for dev and with `--release`.
#[test]
fn a_change_through_its_own_index_that_fails_partway_is_written_back() {
    prints(
        "
        error Nope:
            code: int

        struct Part:
            name: str
            x: int
            marks: list[int]

            def shift(ref self, by: int) fails Nope:
                self.x += by
                self.marks.append(by)
                if by > 5:
                    fail Nope(code=by)
                self.x += 100

        struct Shelf:
            parts: dict[str, Part]

            def [](self, key: str) -> Part:
                return self.parts[key]

            def []=(ref self, key: str, part: Part):
                self.parts[key] = part

        struct Rack:
            counts: list[int]

            def [](self, at: int) -> int:
                return self.counts[at]

            def []=(ref self, at: int, count: int):
                self.counts[at] = count

        def failing(ref value: int, by: int) fails Nope:
            value += by
            fail Nope(code=by)

        def main(stdout: Stdout):
            mut shelf = Shelf(parts={'bolt': Part(name='bolt', x=1, marks=[])})
            shelf['bolt'].shift(2) except why:
                stdout.print('failed', why.code)
            stdout.print(shelf['bolt'])
            shelf['bolt'].shift(9) except why:
                stdout.print('failed', why.code)
            stdout.print(shelf['bolt'])
            mut rack = Rack(counts=[1, 2])
            failing(ref rack[1], by=40) except Nope():
                stdout.print('failed', rack.counts)
            return
        ",
        "Part(name=\"bolt\", x=103, marks=[2])\n\
         failed 9\n\
         Part(name=\"bolt\", x=112, marks=[2, 9])\n\
         failed [1, 42]\n",
    );
}

/// `bytes`: made by `encode` and `bytes(items)`, read by place and by slice, gone through, joined,
/// compared, written as hex and read back from it, and decoded, with the words the runtime fails
/// with. `std.base64` runs from its own source over them, with the intrinsics it calls modeled
/// here. What it prints is what the compiled program printed.
#[test]
fn bytes_are_made_read_joined_and_decoded() {
    prints(
        "
        from std import base64

        def problem(text: str) -> str:
            _ = bytes.fromhex(text) except why:
                return why.message()
            return 'read'

        def main(stdout: Stdout):
            data = 'fox é'.encode()
            stdout.print(data, len(data), data[-1], data[1:3], 111 in data, [byte for byte in data[:2]])
            joined = bytes([1, 2]) + bytes([255])
            stdout.print(joined, joined == bytes([1, 2, 255]), bytes() < joined, joined.hex(), joined.hex(':'))
            stdout.print(bytes.fromhex('0a 0B')?, problem('zz'), problem('8'))
            text = bytes([255]).decode() except why:
                why.message()
            stdout.print(text, data.decode()?)
            stdout.print(base64.encode(data), base64.decode('Zm94IMOp')? == data)
            return
        ",
        "bytes([102, 111, 120, 32, 195, 169]) 6 169 bytes([111, 120]) True [102, 111]\n\
         bytes([1, 2, 255]) True True 0102ff 01:02:ff\n\
         bytes([10, 11]) `fromhex` needs two hex digits for each byte, but found \"z\" at 0 `fromhex` needs \
         two hex digits for each byte, but the text ends halfway through one\n\
         these bytes aren't UTF-8 text: invalid utf-8 sequence of 1 bytes from index 0 fox é\n\
         Zm94IMOp True\n",
    );
}

/// A template string builds the core's own `Template`, run from its source: its texts, values and
/// expressions, and each `Interpolation` with its format spec. `is bytes` tells bytes from the
/// other members of a union. What it prints is what the compiled program printed.
#[test]
fn a_template_string_builds_the_cores_template() {
    prints(
        "
        type Field = int | bytes

        def kind(value: Field) -> str:
            if value is bytes:
                return 'bytes ' + value.hex()
            return 'int'

        def main(stdout: Stdout):
            row = 7
            blob = bytes([1, 255])
            query: Template[Field] = t'row = {row} and blob = {blob:x}'
            stdout.print(query.strings, len(query.values), query.expressions)
            for part in query.interpolations():
                stdout.print(part.expression, part.format_spec, kind(part.value))
            return
        ",
        "[\"row = \", \" and blob = \", \"\"] 2 [\"row\", \"blob\"]\n\
         row  int\n\
         blob x bytes 01ff\n",
    );
}

/// The program of `a_format_of_its_own_is_told_what_each_value_saves`: a format that writes what
/// it's told, and the values given it.
const OWN_FORMAT: &str = "
        from std.collections import Id

        struct Shown:
            parts = list[str]()

            def int(ref self, value: int):
                self.parts.append(str(value))

            def float(ref self, value: float):
                self.parts.append(str(value))

            def f32(ref self, value: f32):
                self.parts.append(str(value))

            def u64(ref self, value: u64):
                self.parts.append(str(value))

            def bool(ref self, value: bool):
                self.parts.append('yes' if value else 'no')

            def text(ref self, value: str):
                self.parts.append(f'<{value}>')

            def bytes(ref self, value: bytes):
                self.parts.append('bytes')

            def none(ref self):
                self.parts.append('nothing')

            def value[T: Serializable](ref self, x: T):
                x.serialize(ref self)

            def sequence[T: Serializable](ref self, items: list[T]):
                self.parts.append('(')
                for item in items:
                    item.serialize(ref self)
                self.parts.append(')')

            def map[K: Serializable, V: Serializable](ref self, pairs: list[(K, V)]):
                for key, value in pairs:
                    key.serialize(ref self)
                    self.parts.append('=')
                    value.serialize(ref self)

            def record(ref self, name: str, count: int):
                self.parts.append(f'{name}/{count}')

            def field[T: Serializable](ref self, name: str, x: T):
                self.parts.append(f'{name}:')
                x.serialize(ref self)

            def renamed[T: Serializable](ref self, name: str, x: T):
                self.parts.append(f'as {name}:')
                x.serialize(ref self)

            def end(ref self):
                self.parts.append('.')

            def items(ref self, name: str, count: int):
                self.parts.append('[')

            def item[T: Serializable](ref self, x: T):
                x.serialize(ref self)

            def end_items(ref self):
                self.parts.append(']')

            def enum_case(ref self, name: str, case_name: str, at: int):
                self.parts.append(f'{name}.{case_name}')

            def case_record(ref self, name: str, case_name: str, at: int, count: int):
                self.parts.append(f'{name}.{case_name}/{count}')

            def member(ref self, name: str, at: int):
                pass

            def end_member(ref self):
                pass

            def table[T: Serializable](ref self, kind: str, ids: list[Id[T]], items: list[T]):
                self.sequence(items)

            def exact(self) -> bool:
                return False

            def slots[T: Serializable](ref self, kind: str, tags: list[int], slots: list[int], items: list[T]):
                # Never asked for: `exact` says no.
                pass

            def id(ref self, kind: str, key: int, tag: int):
                self.parts.append(f'Id[{kind}]')

            def some[T: Serializable](ref self, x: T):
                x.serialize(ref self)

            def shown(self) -> str:
                return ' '.join(self.parts)







        enum Shape:
            Dot
            Box(width: int, height: int)

        struct Pair[T]:
            first: T
            @serialize(name='other')
            second: T
            @skip
            seen = 0

        def shown[T: Serializable](x: T) -> str:
            mut out = Shown()
            out.value(x)
            return out.shown()

        def main(stdout: Stdout):
            stdout.print(shown(Pair(first=Shape.Dot, second=.Box(width=2, height=3))))
            maybes: list[int?] = [1, None]
            stdout.print(shown(maybes), shown({'a': {2}}))
            return
        ";

/// A format a program writes itself is told what each value saves, by the value's type: an
/// optional's value through `some`, a list's items through `sequence`, a struct's fields between
/// `record` and `end`, renamed or left out as their annotations say, and an enum's case through
/// `enum_case` or `case_record`. A generic function's `T` is the type it's called with. What it
/// prints is what the compiled program printed.
#[test]
fn a_format_of_its_own_is_told_what_each_value_saves() {
    prints(
        OWN_FORMAT,
        "Pair/2 first: Shape.Dot as other: Shape.Box/2 width: 2 height: 3 . . .\n\
         ( 1 nothing ) <a> = ( 2 )\n",
    );
}

/// JSON saves and loads a standard library type through the `def serialize` and
/// `def deserialize` it writes itself, run from its source: a `SortedMap` as an object, a
/// `Grid` as its rows, and a failure the type's own code makes says where it is. What it prints is
/// what the compiled program printed.
#[test]
fn json_runs_a_types_own_serialize_and_deserialize() {
    prints(
        "
        from std import json
        from std.collections import Grid, SortedMap

        def failure[T](run: () -> T fails ParseError) -> str:
            _ = run() except why:
                return why.message()
            return 'loaded'

        def main(stdout: Stdout):
            mut ranks = SortedMap[int, str]()
            ranks[10] = 'ten'
            ranks[2] = 'two'
            text = json.dumps(ranks)
            stdout.print(text, json.loads[SortedMap[int, str]](text)?.items())
            stdout.print(json.dumps(Grid.of([[1, 2], [3, 4]])))
            stdout.print(failure(() => json.loads[Grid[int]]('[[1, 2], [3]]')?))
            return
        ",
        "{\"2\": \"two\", \"10\": \"ten\"} [(2, \"two\"), (10, \"ten\")]\n\
         [[1, 2], [3, 4]]\n\
         `[1]` has 1 cell, but the first row has 2\n",
    );
}

/// `toml.dumps` is the runtime's, written in Rust, and the oracle runs `std.toml`'s own writer,
/// written in Fennec, in its place, through each value's `serialize`: so the two are held to each
/// other. Floats are written by `std.json`'s helper, run from its source. What it prints is what
/// the compiled program printed.
#[test]
fn toml_dumps_runs_std_tomls_own_writer() {
    prints(
        "
        from std import toml

        struct Limit:
            name: str
            most: float

        struct Server:
            name: str
            port: int
            tags: list[str]
            limits: dict[str, float]
            rules: list[Limit]
            owner: Limit

        def main(stdout: Stdout):
            rules = [Limit(name='cpu', most=0.5), Limit(name='mem \\'hot\\'', most=2.0)]
            server = Server(name='den', port=8080, tags=['a', 'b c'], limits={'cpu': 0.5, 'mem': 2.0}, rules=rules, owner=Limit(name='kit', most=1.0))
            stdout.write(toml.dumps(server))
            stdout.print('---')
            stdout.write(toml.dumps({'title': 'fox \\'kit\\'', 'count': '3'}))
            return
        ",
        "name = \"den\"\n\
         port = 8080\n\
         tags = [\"a\", \"b c\"]\n\
         \n\
         [limits]\n\
         cpu = 0.5\n\
         mem = 2.0\n\
         \n\
         [[rules]]\n\
         name = \"cpu\"\n\
         most = 0.5\n\
         \n\
         [[rules]]\n\
         name = \"mem \\\"hot\\\"\"\n\
         most = 2.0\n\
         \n\
         [owner]\n\
         name = \"kit\"\n\
         most = 1.0\n\
         ---\n\
         title = \"fox \\\"kit\\\"\"\n\
         count = \"3\"\n",
    );
}

/// An `f32` is rounded to 32 bits after each operation and prints as the shortest text that reads
/// back as the same `f32`, as `docs/language.md` says: written out, converted from ints, floats
/// and sized ints, added, multiplied, divided, compared, and back to a `float` and an `int`. What
/// it prints is what the compiled program printed.
#[test]
fn an_f32_is_rounded_after_each_step_and_prints_shortest() {
    prints(
        "
        struct Body:
            mass: f32
            speed: f32

        def main(stdout: Stdout):
            tenth: f32 = 0.1
            three = f32(3)
            summed = tenth + tenth + tenth
            stdout.print(tenth, three, summed, tenth * three, three / f32(7), -tenth, summed == f32(0.3), summed < three)
            stdout.print(float(tenth), int(three / f32(2)), f32(16777217), f32(3.4028235e38), f32(2.5e-7), f32(123456789.0))
            body = Body(mass=1.5, speed=f32(1) / f32(3))
            stdout.print(body, [tenth, three], {tenth: 'tenth'}, f'{summed}')
            mut total: f32 = 0.0
            for step in range(10):
                total += f32(step) * tenth
            stdout.print(total, f32(u8(200)), f32(-0.0), f32(1e20))
            return
        ",
        "0.1 3.0 0.3 0.3 0.42857143 -0.1 True True\n\
         0.10000000149011612 1 16777216.0 3.4028235e+38 2.5e-07 123456790.0\n\
         Body(mass=1.5, speed=0.33333334) [0.1, 3.0] {0.1: \"tenth\"} 0.3\n\
         4.5 200.0 -0.0 1e+20\n",
    );
}

/// Numbers written out and joined by arithmetic, where an `f32` goes, are worked out in `f32`, as
/// compiled code works them out (`llvm::sums_of_literals_are_worked_out_in_the_size_they_go_into`).
#[test]
fn sums_of_literals_are_worked_out_in_the_size_they_go_into() {
    prints(
        "
        struct Velocity:
            x: f32 = 0.0

            def *(self, scale: f32) -> Velocity:
                return Velocity(x=self.x * scale)

        def picked(found: f32?) -> f32:
            return found else 16.0 / 9.0

        def main(stdout: Stdout):
            aspect: f32 = 16.0 / 9.0
            mut level: u8 = 200 + 55
            level -= 2 * 3
            sized: list[f32] = [16.0 / 9.0, 0.5 - 0.25]
            speed: f32 = 0.1
            fast = Velocity(x=1.5) * (1.0 / 3.0)
            stdout.print(aspect, level, sized, 16.0 / 9.0, aspect * (1.0 / 3.0))
            stdout.print(fast.x, max(speed, 1.0 / 3.0), min(-(0.5 + 0.25), speed), picked(None))
        ",
        "1.7777778 249 [1.7777778, 0.25] 1.7777777777777777 0.5925926\n0.5 0.33333334 -0.75 1.7777778\n",
    );
}

/// An `f32`'s `//`, `%` and `**` are worked as a float's, on the floats the `f32`s are, and
/// rounded to an `f32`, as `docs/language.md` says of every operation; and a format spec gives
/// the float's digits with places and the `f32`'s shortest text without. Before, each ended the
/// run as one the oracle doesn't model (#2826). What it prints is what the compiled program
/// printed.
#[test]
fn an_f32_floor_divides_takes_a_remainder_and_a_power_and_formats_by_a_spec() {
    prints(
        "
        def main(stdout: Stdout):
            speed: f32 = 7.5
            step: f32 = 2.0
            tenth: f32 = 0.1
            big: f32 = 1234567.5
            stdout.print(speed // step, speed % step, speed ** step, -speed // step, -speed % step)
            stdout.print(tenth % f32(0.03), tenth ** f32(0.5))
            stdout.print(f'{speed:.2f} {speed:,} {speed:,.2f} {speed:.0f} {tenth:.10f} {tenth:f} {big:,} {big:,.1f}')
        ",
        "3.0 1.5 56.25 -4.0 0.5\n\
         0.0100000035 0.31622776\n\
         7.50 7.5 7.50 8 0.1000000015 0.1 1,234,567.5 1,234,567.5\n",
    );
}

/// `//` and `%` on floats and the smallest int's `% -1`, as the compiled program runs them in
/// `llvm::a_float_floor_division_agrees_with_its_remainder` (#2823): the same fixture, as it's
/// written, printing the same lines. Before, the oracle's `1.0 // 0.1` was 10.0 and the smallest
/// int's `% -1` stopped (#2826).
#[test]
fn floor_division_prints_what_the_compiled_fixture_does() {
    let outcome = run_source_in(
        include_str!("../../fennec/tests/fixtures/floor_division.fen"),
        "floor_division.fen",
        Workdir::current(),
    );
    let printed = String::from_utf8_lossy(&outcome.stdout).into_owned();
    assert_eq!(outcome.ended, Ended::Exited(0), "it printed:\n{printed}");
    assert_eq!(printed, include_str!("../../fennec/tests/fixtures/floor_division.out"));
}

/// A float's `//` is the floor of the true quotient, worked from the exact remainder as Python
/// works it, so `(a // b) * b + a % b` is `a`; and `%` is exact, with the sign of `b`. Before,
/// both were made from the floor of `a / b`, which rounds: `1.0 // 0.1` was 10.0, `1.0 % 0.1`
/// 0.0 and `1.0 % inf` nan (#2826). Each answer here is Python's.
#[test]
fn a_float_floor_division_is_the_floor_of_the_true_quotient_and_agrees_with_its_remainder() {
    prints(
        "
        from std.math import INFINITY

        def main(stdout: Stdout):
            stdout.print(1.0 // 0.1, 1.0 % 0.1, 0.5 // 0.1, 3.0 // 0.2, 1e23 // 1e22, 5e-324 // -2.5)
            stdout.print(-7.5 // 2.0, -7.5 % 2.0, 7.5 % -2.0, 1.0 % 5e-324, 1.0 % INFINITY, -1.0 % INFINITY)
        ",
        "9.0 0.09999999999999995 4.0 14.0 9.0 -1.0\n-4.0 0.5 -0.5 0.0 1.0 inf\n",
    );
}

/// A number written out after `else` takes the size of the optional it stands in for where the
/// optional is a name known to be `None` (#2588), as compiled code works it out
/// (`llvm::failures::an_else_default_takes_the_size_of_a_name_known_to_be_none`).
#[test]
fn an_else_default_takes_the_size_of_a_name_known_to_be_none() {
    prints(
        "
        def main(stdout: Stdout):
            found: f32? = None
            tiny: u8? = None
            level: f32 = found else 0.1
            stdout.print(level * 3.0, (tiny else 200) + 55)
        ",
        "0.3 255\n",
    );
}

/// `std.math`'s `sqrt`, `sin`, `cos` and `acos` take an `f32` and give one, computed in `f32` by
/// `libm`'s own, the same bits everywhere, and `abs` of an `f32` is one. Given a `float`, each is
/// what it was.
#[test]
fn std_math_takes_an_f32_and_gives_one() {
    prints(
        "
        from std import math

        def main(stdout: Stdout):
            half: f32 = 0.5
            root: f32 = math.sqrt(f32(2))
            stdout.print(root, math.sin(half), math.cos(half), math.acos(half), abs(f32(-1.5)))
            stdout.print(root * root, math.sqrt(2.0))
        ",
        "1.4142135 0.47942555 0.87758255 1.0471976 1.5\n1.9999999 1.4142135623730951\n",
    );
}

/// `std.math`'s functions of `float`s, of `f32`s and of ints, and `floor`, `ceil` and `round` of an
/// int, which is itself however big.
#[test]
fn std_maths_functions_take_every_size_of_number() {
    prints(
        "
        from std import math

        def each(y: float, x: float) -> list[float]:
            return [
                math.atan2(y, x), math.hypot(y, x), math.atan(y), math.asin(y), math.tan(y),
                math.exp(y), math.log(x), math.log2(x), math.log10(x),
            ]

        def halves(y: f32, x: f32) -> list[f32]:
            return [
                math.atan2(y, x), math.hypot(y, x), math.atan(y), math.asin(y), math.tan(y),
                math.exp(y), math.log(x), math.log2(x), math.log10(x), math.atan2(y, 1.0), math.hypot(2, x),
            ]

        def main(stdout: Stdout):
            big = 1152921504606846977
            stdout.print(each(-0.5, 0.7))
            stdout.print(halves(-0.5, 0.7))
            stdout.print(math.atan2(big, big), math.hypot(3, 4), math.log2(8), math.atan2(-1, -1.0))
            stdout.print(math.floor(big), math.ceil(big), round(big), round(1250, -2), round(3, 2))
            half = f32(-2.5)
            stdout.print(math.floor(half), math.ceil(half), round(half), math.asin(2.0), math.log2(-1.0))
        ",
        "[-0.6202494859828215, 0.8602325267042626, -0.4636476090008061, -0.5235987755982989, -0.5463024898437905, 0.6065306597126334, -0.35667494393873245, -0.5145731728297583, -0.1549019599857432]\n\
         [-0.6202495, 0.86023253, -0.4636476, -0.5235988, -0.5463025, 0.60653067, -0.35667497, -0.5145732, -0.15490197, -0.4636476, 2.118962]\n\
         0.7853981633974483 5.0 3.0 -2.356194490192345\n\
         1152921504606846977 1152921504606846977 1152921504606846977 1200.0 3.0\n\
         -3 -2 -2 nan nan\n",
    );
}

/// `f32.parse` reads text straight to the nearest `f32`, rounded once. Read as a `float` first and
/// converted, a number just past halfway between two `f32`s lands on halfway and rounds to the
/// even one: this one reads as the `f32` after 1, and through a `float` as 1. What isn't a number
/// fails, saying so.
#[test]
fn f32_parse_rounds_once() {
    prints(
        "
        def main(stdout: Stdout):
            once = f32.parse('1.00000005960464477539062501') except InvalidValue(): f32(0)
            wide = float.parse('1.00000005960464477539062501') except InvalidValue(): 0.0
            twice = f32(wide)
            bad = f32.parse('1,5') except why:
                stdout.print(why)
                f32(0)
            spaced = f32.parse(' -2e3 ') except InvalidValue(): f32(0)
            stdout.print(once, twice, once == twice, bad, spaced)
        ",
        "\"1,5\" isn't a float\n1.0000001 1.0 False 0.0 -2000.0\n",
    );
}

/// A `_` field is private to its type's file, so printing a value, which code anywhere can do,
/// shows its public fields alone, saving leaves the `_` ones out, and loading gives them their
/// defaults and fails on text that sets one (fennec#2829). What it prints is what the compiled
/// program printed.
#[test]
fn printing_saving_and_loading_pass_over_underscore_fields() {
    prints(
        "
        from std import json

        struct Vault:
            label: str
            _code = 1234

            def opens(self, code: int) -> bool:
                return code == self._code

        enum Kind:
            Plain(_hidden: int = 3)
            Shown(size: int, _hidden: int = 4)

        def main(stdout: Stdout):
            vault = Vault(label='v', _code=7)
            stdout.print(vault, f'{vault}', json.dumps(vault))
            back = json.loads[Vault](json.dumps(vault))?
            stdout.print(back.opens(1234), [Kind.Plain(), Kind.Shown(size=2)])
            forged = json.loads[Vault]('{\\\"label\\\": \\\"v\\\", \\\"_code\\\": 1}') except why:
                stdout.print(why)
                return
            stdout.print(forged.opens(1))
        ",
        "Vault(label=\"v\") Vault(label=\"v\") {\"label\": \"v\"}\nTrue [Kind.Plain, Kind.Shown(size=2)]\n\
         `Vault` doesn't save `_code`, which is private, but the text has it\n",
    );
}

/// `toml.loads` runs `std.toml`'s own reader, written in Fennec, in place of the runtime's,
/// through the `def deserialize` the checker writes for each type, as the oracle models it: a
/// field left out takes its default, an optional one is `None`, a `@skip` field keeps its
/// default, and a missing field, a value of the wrong type, a key given twice and a key no field
/// has each fail as the reader says. What it prints is what the compiled program printed.
/// A tuple saves through a format's own `Serializer` as `items`, each `item` and `end_items`, and
/// loads back through its `Deserializer` the same way, as the `deserialize` the checker writes
/// for one does: through `std.pack` and TOML, as JSON already did. Before, loading one ended the
/// run as what the oracle doesn't model (#2826). What it prints is what the compiled program
/// printed.
#[test]
fn a_tuple_loads_back_through_pack_and_toml() {
    prints(
        "
        from std import pack, toml

        struct Holder:
            pair: (int, str)

        def main(stdout: Stdout):
            stdout.print(pack.loads[(int, str)](pack.dumps((1, 'a')))?)
            stdout.print(pack.loads[(str, None)](pack.dumps(('c', None)))?)
            stdout.print(toml.loads[Holder](toml.dumps(Holder(pair=(2, 'b'))))?.pair)
        ",
        "(1, \"a\")\n(\"c\", None)\n(2, \"b\")\n",
    );
}

#[test]
fn toml_loads_runs_std_tomls_own_reader_through_each_types_deserialize() {
    prints(
        "
        from std import toml

        struct Limit:
            name: str
            most = 1.0

        struct Server:
            name: str
            tags: list[str]
            note: str?
            limits: dict[str, float]
            rules: list[Limit]
            port = 80
            @skip
            seen = 3

        def failure(text: str) -> str:
            _ = toml.loads[Server](text) except why:
                return why.message()
            return 'loaded'

        def main(stdout: Stdout):
            text = 'name = \\'den\\'\\ntags = [\\'a\\']\\n\\n[limits]\\ncpu = 0.5\\n\\n[[rules]]\\nname = \\'cpu\\'\\n\\n[[rules]]\\nname = \\'mem\\'\\nmost = 2.5\\n'
            server = toml.loads[Server](text)?
            stdout.print(server)
            again = toml.dumps(Limit(name='kit'))
            stdout.print(again.strip(), toml.loads[Limit](again)? == Limit(name='kit'))
            stdout.print(failure('tags = []\\n[limits]\\n'))
            stdout.print(failure('name = 3\\ntags = []\\n[limits]\\n'))
            stdout.print(failure('name = \\'x\\'\\ntags = []\\nport = 1\\nport = 2\\n[limits]\\n'))
            stdout.print(failure('name = \\'x\\'\\ntags = []\\nextra = 1\\n[limits]\\n'))
            stdout.print(failure('name = \\'x\\'\\nnote = \\'hi\\'\\ntags = [1]\\n[limits]\\n'))
            counts = toml.loads[dict[str, list[int]]]('a = [1, 2]\\nb = []\\n')?
            stdout.print(counts)
            return
        ",
        "Server(name=\"den\", tags=[\"a\"], note=None, limits={\"cpu\": 0.5}, rules=[Limit(name=\"cpu\", most=1.0), Limit(name=\"mem\", most=2.5)], port=80, seen=3)\n\
         name = \"kit\"\n\
         most = 1.0 True\n\
         `name` is missing\n\
         `name` should be a str, but it's an int\n\
         `port` is defined twice, at line 4, column 1\n\
         `Server` has no field \"extra\", but the text has one\n\
         `tags[0]` should be a str, but it's an int\n\
         {\"a\": [1, 2], \"b\": []}\n",
    );
}

/// The sized ints' `parse` and `from` are the core's, written in Fennec, run from their source:
/// a `u64` past the largest int, a sign and the space around it, and each failure as they say
/// it. What it prints is what the compiled program printed.
#[test]
fn sized_parse_and_from_run_the_cores_own_code() {
    prints(
        "
        def parsed(text: str) -> str:
            value = u64.parse(text) except why:
                return why.message()
            return f'{value}'

        def small(text: str) -> str:
            value = i8.parse(text) except why:
                return why.message()
            return f'{value}'

        def fitted(number: int) -> str:
            value = u16.from(number) except why:
                return why.message()
            return f'{value}'

        def main(stdout: Stdout):
            for text in ['0', '18446744073709551615', '18446744073709551616', '-1', ' 42 ', '1_000', 'x']:
                stdout.print(parsed(text))
            for text in ['127', '-128', '128', '-129', '+5', '']:
                stdout.print(small(text))
            for number in [0, 65535, 65536, -1]:
                stdout.print(fitted(number))
            return
        ",
        "0\n\
         18446744073709551615\n\
         18446744073709551616 doesn't fit in u64, which holds 0 to 18446744073709551615\n\
         -1 doesn't fit in u64, which holds 0 to 18446744073709551615\n\
         42\n\
         \"1_000\" isn't an int\n\
         \"x\" isn't an int\n\
         127\n\
         -128\n\
         128 doesn't fit in i8, which holds -128 to 127\n\
         -129 doesn't fit in i8, which holds -128 to 127\n\
         5\n\
         \"\" isn't an int\n\
         0\n\
         65535\n\
         65536 doesn't fit in u16, which holds 0 to 65535\n\
         -1 doesn't fit in u16, which holds 0 to 65535\n",
    );
}

/// Tasks launched with no `as` run beside their block, talking through `std.concurrent`'s
/// channels: a task answering each job its block sends, and two listeners of a channel to every
/// listener, each hearing every message sent from when its inbox was made. What it prints is
/// what the compiled program printed.
#[test]
fn tasks_talk_through_channels_and_listeners() {
    prints(
        "
        from std.concurrent import Closed, Crashed, Inbox, Sender, channel

        def doubled(jobs: Inbox[int], back: Sender[int], count: int) fails Closed:
            for _ in range(count):
                job = jobs.receive() else 0
                back.send(job * 2)?

        def summed(news: Inbox[int], back: Sender[int], count: int) fails Closed:
            mut total = 0
            mut heard = 0
            for item in news:
                total += item
                heard += 1
                if heard == count: break
            back.send(total)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=2) as jobs, channel[int](size=4) as answers:
                with launch(() => doubled(jobs.inbox(), back=answers.sender(), count=5))?:
                    for job in range(1, 6):
                        jobs.send(job)?
                        stdout.print(answers.receive() else -1)
            with channel[int](size=8, to=.Every) as news, channel[int](size=2) as totals:
                first = news.inbox()
                second = news.inbox()
                with launch(() => summed(first, back=totals.sender(), count=3))?:
                    with launch(() => summed(second, back=totals.sender(), count=3))?:
                        for item in [3, 4, 5]:
                            news.send(item)?
                stdout.print(totals.receive() else -1, totals.receive() else -1)
            return
        ",
        "2\n\
         4\n\
         6\n\
         8\n\
         10\n\
         12 12\n",
    );
}

/// A channel to every listener keeps the last `size` messages. A listener whose receive happens
/// after the sends that let what it hadn't read go falls behind on every run: its next receive
/// fails as a crash does, or with `when_behind=.DropOldest` goes on from the oldest kept, as the
/// runtime's does. An inbox made after some were sent hears from there. What it prints is what the
/// compiled program printed, the same each run. Where whether a listener read a message or found it
/// gone hangs on time, the run is refused: its receive not after the send that let it go, or its
/// read not before it, whether the sender came to the send through another task's message or its
/// own timeout.
#[test]
fn a_listener_left_behind_fails_or_skips_and_one_that_could_be_reading_is_refused() {
    prints(BEHIND, "early fell behind\ntook [4, 5]\nskipped to [4, 5]\n");
    let (printed, ended) = ran(RACING);
    let refused = "a listener of a channel to every listener found a message gone that it could have read first, by time";
    assert_eq!(ended, Ended::Unsupported(refused.to_owned()), "{printed}");
    let refused = "a channel to every listener let go of a message a listener read, the read not before the send, so it read it or fell behind by time";
    for read_first in [READ_THEN_SENT_ON_A_GATE, READ_THEN_SENT_AFTER_A_TIMEOUT] {
        let (printed, ended) = ran(read_first);
        assert_eq!(ended, Ended::Unsupported(refused.to_owned()), "{printed}");
    }
}

const READ_THEN_SENT_ON_A_GATE: &str = "
        from std.concurrent import Channel, Closed, Crashed, Inbox, channel

        def took(hits: Inbox[int], stdout: Stdout):
            got = hits.receive() else -1
            stdout.print('took', got)

        def later(hits: Channel[int], gate: Channel[int]) fails Closed:
            _ = gate.receive() else fail Closed()
            hits.send(2)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=1, to=.Every) as hits:
                with channel[int](size=1) as gate:
                    inbox = hits.inbox()
                    hits.send(1)?
                    with launch(() => took(inbox, stdout=stdout))?:
                        with launch(() => later(hits, gate=gate))?:
                            gate.send(0)?
        ";

const READ_THEN_SENT_AFTER_A_TIMEOUT: &str = "
        from std.concurrent import Channel, Closed, Crashed, Inbox, TimedOut, channel

        def took(hits: Inbox[int], stdout: Stdout):
            got = hits.receive() else -1
            stdout.print('took', got)

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=1, to=.Every) as hits:
                with channel[int](size=1) as quiet:
                    inbox = hits.inbox()
                    hits.send(1)?
                    with launch(() => took(inbox, stdout=stdout))?:
                        _ = quiet.receive_within(2ms) except TimedOut(): -1
                        hits.send(2)?
        ";

/// A loop polling with waits of no time, while a task beside it waits with a timeout, runs: each
/// poll asks who could still send on the channel, and the answer is worked out without going
/// over every message for every task each time (#2131). What it prints is what the compiled
/// program printed.
#[test]
fn a_loop_polling_with_waits_of_no_time_beside_a_waiting_task_runs() {
    prints(POLLING_WITH_NO_TIME, "found 20\n");
}

const POLLING_WITH_NO_TIME: &str = "
        from std.concurrent import Closed, Crashed, Inbox, Sender, TimedOut, channel

        def waiting(quiet: Inbox[int], done: Sender[int]) fails Closed:
            _ = quiet.receive_within(10s) except TimedOut(): -1
            done.send(0)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=1) as quiet, channel[int](size=1) as done:
                with launch(() => waiting(quiet.inbox(), done=done.sender()))?:
                    with channel[int](size=4) as box:
                        mut found = 0
                        for at in range(2000):
                            if at % 100 == 0:
                                box.send(at)?
                            got = box.receive_within(0ms) except TimedOut(): -1
                            if got is not None and got >= 0:
                                found += 1
                        stdout.print('found', found)
                    quiet.send(1)?
                    _ = done.receive() else -1
        ";

/// A listener started in a task beside the block's sends hears them or not by time: each place it
/// could start among them is tried, and here they print differently, so the run is refused. One
/// started before the sends, which its task says before they go, hears them all. A timed wait that
/// times out comes after every other task got as far as it could, so a listener that exists then
/// started before what's sent after, and a handshake repeating its send until it's heard has an
/// end, as the fuzzer's does. An untimed wait says nothing about that: a listener whose task
/// waits beside the sends, untimed, is still tried at each place, and here one way hangs (#2115).
#[test]
fn a_listener_started_beside_a_send_is_tried_at_each_place_it_could_start() {
    prints(LISTENER_STARTED_FIRST, "heard 1 2\n");
    let (printed, ended) = ran(LISTENER_STARTED_BESIDE_SENDS);
    let refused = "what it prints, or how it ends, hangs on the order its tasks' messages come in: line 1 is \"heard []\" in one order and \"heard [2]\" in another";
    assert_eq!(ended, Ended::Unsupported(refused.to_owned()), "{printed}");
    let (printed, ended) = ran(LISTENER_STARTED_BESIDE_SENDS_AFTER_AN_UNTIMED_WAIT);
    let hangs = "every task waits on another, so the program hangs";
    assert_eq!(ended, Ended::Unsupported(hangs.to_owned()), "{printed}");
}

const LISTENER_STARTED_BESIDE_SENDS_AFTER_AN_UNTIMED_WAIT: &str = "
        from std.concurrent import Channel, Closed, Crashed, Sender, channel

        def listening(hits: Channel[int], stdout: Stdout):
            inbox = hits.inbox()
            first = inbox.receive() else -1
            stdout.print('heard', first)

        def signalling(ready: Sender[int]) fails Closed:
            ready.send(0)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=4, to=.Every) as hits, channel[int](size=1) as ready:
                with launch(() => listening(hits, stdout=stdout))?:
                    with launch(() => signalling(ready.sender()))?:
                        _ = ready.receive() else -1
                        hits.send(1)?
                        hits.send(2)?
        ";

const LISTENER_STARTED_FIRST: &str = "
        from std.concurrent import Channel, Closed, Crashed, Sender, channel

        def listening(hits: Channel[int], ready: Sender[int], stdout: Stdout) fails Closed:
            inbox = hits.inbox()
            ready.send(0)?
            first = inbox.receive() else -1
            second = inbox.receive() else -1
            stdout.print('heard', first, second)

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=4, to=.Every) as hits, channel[int](size=1) as ready:
                with launch(() => listening(hits, ready=ready.sender(), stdout=stdout))?:
                    _ = ready.receive() else -1
                    hits.send(1)?
                    hits.send(2)?
        ";

const LISTENER_STARTED_BESIDE_SENDS: &str = "
        from std.concurrent import Channel, Closed, Crashed, Sender, TimedOut, channel

        def listening(hits: Channel[int], replies: Sender[int], stdout: Stdout) fails Closed:
            mut got: list[int] = []
            for hit in hits.listen():
                if hit < 0:
                    replies.send(0)?
                    break
                got.append(hit)
            stdout.print('heard', got)

        def main(stdout: Stdout) fails Closed | Crashed | TimedOut:
            with channel[int](size=8, to=.Every) as hits, channel[int](size=1) as replies:
                with launch(() => listening(hits, replies=replies.sender(), stdout=stdout))?:
                    hits.send(1)?
                    hits.send(2)?
                    while True:
                        hits.send(-1)?
                        heard = replies.receive_within(2ms) except TimedOut(): continue
                        if heard is not None:
                            break
        ";

/// A wait of no time looks once, as the runtime's does: what it finds is the same on every run
/// only when nothing else could still send, take or close, and what it finds was there before it.
/// A receive of no time beside a task that sends, which the compiled program finds empty, was read
/// as the task's message; it's refused now, as is a send of no time beside a task that takes. One
/// with nothing beside it prints what the compiled program printed. One listener read by two tasks
/// at once is refused as one channel's receivers are, which gets which hanging on time (#2116).
/// Refused too, from the review: a send of no time to a channel a task beside it filled, one in
/// a `parallel` round beside another round that takes, and a receive of no time while a task waits
/// for room behind a send beside its own, which on another run got in first and went on, the send
/// a task's or a `parallel` round's. A round's wait of no time beside other rounds is refused on a
/// channel it made itself too, since its ends are plain values another round can be sent.
/// A task that doesn't know a channel was made holds no end of it, so std's `pool` runs; but one
/// whose `parallel` round took an end, on its thread or one it handed rounds to, or that could take
/// one handed on through two channels, does, and a task that knows nothing of it but could wake
/// one blocked that holds an end counts too.
#[test]
fn a_wait_of_no_time_or_a_listener_read_by_two_tasks_is_refused_where_it_hangs_on_time() {
    prints(WAITS_OF_NO_TIME, "got 5\nagain -1\nfull\n");
    for (program, refused) in [
        (RECEIVE_OF_NO_TIME_BESIDE_A_SENDER, "a receive of no time, which finds a message or not by time"),
        (SEND_OF_NO_TIME_BESIDE_A_TAKER, "a send of no time, which finds room or not by time"),
        (SEND_OF_NO_TIME_TO_ONE_FILLED_BESIDE, "a send of no time, which finds room or not by time"),
        (SEND_OF_NO_TIME_IN_A_ROUND, "a send of no time, which finds room or not by time"),
        (
            RECEIVE_OF_NO_TIME_BEHIND_A_RACING_SEND,
            "a receive of no time, which finds a message or not by time",
        ),
        (
            RECEIVE_OF_NO_TIME_BEHIND_A_RACING_SEND_IN_A_ROUND,
            "a receive of no time, which finds a message or not by time",
        ),
        (
            WAITS_OF_NO_TIME_ON_A_ROUND_S_OWN_CHANNEL,
            "a receive of no time, which finds a message or not by time",
        ),
        (
            RECEIVE_OF_NO_TIME_ON_AN_END_A_ROUND_TOOK,
            "a receive of no time, which finds a message or not by time",
        ),
        (
            RECEIVE_OF_NO_TIME_ON_AN_END_HANDED_TWICE,
            "a receive of no time, which finds a message or not by time",
        ),
        (
            RECEIVE_OF_NO_TIME_WHILE_A_HOLDER_COULD_BE_WOKEN,
            "a receive of no time, which finds a message or not by time",
        ),
        (
            RECEIVE_OF_NO_TIME_ON_AN_END_A_HANDED_ROUND_TOOK,
            "a receive of no time, which finds a message or not by time",
        ),
        (
            ONE_LISTENER_TWO_READERS,
            "two tasks taking messages from one listener of a channel to every listener, which gets which hanging on time",
        ),
    ] {
        let (printed, ended) = ran(program);
        assert_eq!(ended, Ended::Unsupported(refused.to_owned()), "{printed}");
    }
}

const WAITS_OF_NO_TIME: &str = "
        from std.concurrent import Closed, TimedOut, channel

        def main(stdout: Stdout) fails Closed:
            with channel[int](size=1) as box:
                box.send(5)?
                got = box.receive_within(0ms) except TimedOut(): -1
                stdout.print('got', got)
                again = box.receive_within(0ms) except TimedOut(): -1
                stdout.print('again', again)
                box.send(6)?
                box.send_within(7, 0ms) except why:
                    case TimedOut():
                        stdout.print('full')
                        return
                    case _:
                        stdout.print('closed', why)
                        return
                stdout.print('sent')
        ";

const RECEIVE_OF_NO_TIME_BESIDE_A_SENDER: &str = "
        from std.concurrent import Closed, Crashed, Sender, TimedOut, channel

        def sending(box: Sender[int]) fails Closed:
            box.send(5)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=1) as box:
                with launch(() => sending(box.sender()))?:
                    got = box.receive_within(0ms) except TimedOut(): -1
                    stdout.print('got', got)
        ";

const SEND_OF_NO_TIME_BESIDE_A_TAKER: &str = "
        from std.concurrent import Closed, Crashed, Inbox, TimedOut, channel

        def taking(box: Inbox[int]):
            _ = box.receive() else -1

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=1) as box:
                box.send(5)?
                with launch(() => taking(box.inbox()))?:
                    box.send_within(6, 0ms) except why:
                        case TimedOut():
                            stdout.print('full')
                            return
                        case _:
                            stdout.print('closed', why)
                            return
                    stdout.print('sent')
        ";

const ONE_LISTENER_TWO_READERS: &str = "
        from std.concurrent import Closed, Crashed, Inbox, Sender, channel

        def reading(hits: Inbox[int], back: Sender[int]) fails Closed:
            got = hits.receive() else -1
            back.send(got)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=4, to=.Every) as hits, channel[int](size=1) as first, channel[int](size=1) as second:
                inbox = hits.inbox()
                with launch(() => reading(inbox, back=first.sender()))?:
                    with launch(() => reading(inbox, back=second.sender()))?:
                        hits.send(1)?
                        hits.send(2)?
                stdout.print('a', first.receive() else -1, 'b', second.receive() else -1)
        ";

const RECEIVE_OF_NO_TIME_WHILE_A_HOLDER_COULD_BE_WOKEN: &str = "
        from std.concurrent import Closed, Crashed, Inbox, Sender, TimedOut, channel

        def holder(pipe: Inbox[Sender[int]], ack: Sender[int], wake: Inbox[int], done: Sender[int]) fails Closed:
            out = pipe.receive() else return
            ack.send(0)?
            _ = wake.receive() else -1
            out.send(7)?
            done.send(0)?

        def waker(quiet: Inbox[int], wake: Sender[int]) fails Closed:
            _ = quiet.receive_within(1ns) except TimedOut(): -1
            wake.send(0)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[Sender[int]](size=1) as pipe, channel[int](size=1) as ack, channel[int](size=1) as wake:
                with channel[int](size=1) as quiet, channel[int](size=1) as done:
                    with launch(() => waker(quiet.inbox(), wake=wake.sender()))?:
                        with launch(() => holder(pipe.inbox(), ack=ack.sender(), wake=wake.inbox(), done=done.sender()))?:
                            with channel[int](size=1) as box:
                                pipe.send(box.sender())?
                                _ = ack.receive() else -1
                                got = box.receive_within(0ms) except TimedOut(): -1
                                stdout.print('got', got)
                                _ = done.receive() else -1
        ";

const RECEIVE_OF_NO_TIME_ON_AN_END_A_HANDED_ROUND_TOOK: &str = "
        from std.concurrent import Closed, Crashed, Inbox, Sender, TimedOut, channel

        def take(pipe: Inbox[Sender[int]], ack: Sender[int], go: Inbox[int], at: int) -> list[Sender[int]] fails Closed:
            if at == 0:
                _ = go.receive() else -1
                return []
            out = pipe.receive() else return []
            ack.send(0)?
            return [out]

        def worker(pipe: Inbox[Sender[int]], ack: Sender[int], go: Inbox[int], done: Sender[int]) fails Closed:
            taken = [take(pipe, ack=ack, go=go, at=at)? for at in parallel(range(2))]
            for outs in taken:
                for out in outs:
                    out.send(7)?
            done.send(0)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[Sender[int]](size=1) as pipe, channel[int](size=1) as ack, channel[int](size=1) as go:
                with channel[int](size=1) as done:
                    go.send(0)?
                    with launch(() => worker(pipe.inbox(), ack=ack.sender(), go=go.inbox(), done=done.sender()))?:
                        with channel[int](size=1) as box:
                            pipe.send(box.sender())?
                            _ = ack.receive() else -1
                            got = box.receive_within(0ms) except TimedOut(): -1
                            stdout.print('got', got)
                            _ = done.receive() else -1
        ";

const RECEIVE_OF_NO_TIME_ON_AN_END_A_ROUND_TOOK: &str = "
        from std.concurrent import Closed, Crashed, Inbox, Sender, TimedOut, channel

        def relay(pipe: Inbox[Sender[int]], ack: Sender[int], gate: Inbox[int], done: Sender[int], at: int) -> int fails Closed:
            out = pipe.receive() else return -1
            ack.send(0)?
            _ = gate.receive() else -1
            out.send(7)?
            done.send(0)?
            return at

        def worker(pipe: Inbox[Sender[int]], ack: Sender[int], gate: Inbox[int], done: Sender[int]) fails Closed:
            _ = [relay(pipe, ack=ack, gate=gate, done=done, at=at)? for at in parallel(range(1))]

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[Sender[int]](size=1) as pipe, channel[int](size=1) as ack:
                with channel[int](size=1) as gate, channel[int](size=1) as done:
                    gate.send(0)?
                    with launch(() => worker(pipe.inbox(), ack=ack.sender(), gate=gate.inbox(), done=done.sender()))?:
                        with channel[int](size=1) as box:
                            pipe.send(box.sender())?
                            _ = ack.receive() else -1
                            got = box.receive_within(0ms) except TimedOut(): -1
                            stdout.print('got', got)
                            _ = done.receive() else -1
        ";

const RECEIVE_OF_NO_TIME_ON_AN_END_HANDED_TWICE: &str = "
        from std.concurrent import Closed, Crashed, Inbox, Sender, TimedOut, channel

        def relay(first: Inbox[Inbox[Sender[int]]], done: Sender[int]) fails Closed:
            second = first.receive() else return
            out = second.receive() else return
            out.send(7)?
            done.send(0)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[Inbox[Sender[int]]](size=1) as first, channel[int](size=1) as done:
                with launch(() => relay(first.inbox(), done=done.sender()))?:
                    with channel[Sender[int]](size=1) as second:
                        first.send(second.inbox())?
                        with channel[int](size=1) as box:
                            second.send(box.sender())?
                            got = box.receive_within(0ms) except TimedOut(): -1
                            stdout.print('got', got)
                            _ = done.receive() else -1
        ";

const SEND_OF_NO_TIME_TO_ONE_FILLED_BESIDE: &str = "
        from std.concurrent import Closed, Crashed, Sender, TimedOut, channel

        def filling(box: Sender[int]) fails Closed:
            box.send(5)?

        def signalling(ready: Sender[int]) fails Closed:
            ready.send(1)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=1) as box, channel[int](size=1) as ready:
                with launch(() => filling(box.sender()))?:
                    with launch(() => signalling(ready.sender()))?:
                        _ = ready.receive() else -1
                        box.send_within(6, 0ms) except why:
                            case TimedOut():
                                stdout.print('full')
                                return
                            case _:
                                stdout.print('closed', why)
                                return
                        stdout.print('sent')
        ";

const SEND_OF_NO_TIME_IN_A_ROUND: &str = "
        from std.concurrent import Channel, Closed, TimedOut, channel

        def turn(box: Channel[int], at: int) -> int fails Closed:
            if at == 0:
                box.send_within(6, 0ms) except why:
                    case TimedOut():
                        return -1
                    case _:
                        fail why
                return 6
            return box.receive() else -1

        def rounds(box: Channel[int]) -> list[int] fails Closed:
            return [turn(box, at)? for at in parallel(range(2))]

        def main(stdout: Stdout) fails Closed:
            with channel[int](size=1) as box:
                box.send(5)?
                stdout.print(rounds(box)?)
        ";

const RECEIVE_OF_NO_TIME_BEHIND_A_RACING_SEND: &str = "
        from std.concurrent import Closed, Crashed, Sender, TimedOut, channel

        def first_in(ready: Sender[int], spot: Sender[int]) fails Closed:
            ready.send(0)?
            spot.send(1)?

        def second_in(spot: Sender[int], box: Sender[int]) fails Closed:
            spot.send(1)?
            box.send(9)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=1) as ready, channel[int](size=1) as spot, channel[int](size=1) as box:
                with launch(() => first_in(ready.sender(), spot=spot.sender()))?:
                    with launch(() => second_in(spot.sender(), box=box.sender()))?:
                        _ = ready.receive() else -1
                        got = box.receive_within(0ms) except TimedOut(): -1
                        stdout.print('got', got)
                        _ = spot.receive() else -1
                        _ = spot.receive() else -1
                        _ = box.receive() else -1
        ";

const RECEIVE_OF_NO_TIME_BEHIND_A_RACING_SEND_IN_A_ROUND: &str = "
        from std.concurrent import Closed, Crashed, Sender, TimedOut, channel

        def first_in(ready: Sender[int], spot: Sender[int]) fails Closed:
            ready.send(0)?
            spot.send(1)?

        def pass_on(spot: Sender[int], box: Sender[int], at: int) -> int fails Closed:
            spot.send(1)?
            box.send(9)?
            return at

        def second_in(spot: Sender[int], box: Sender[int]) fails Closed:
            _ = [pass_on(spot, box=box, at=at)? for at in parallel(range(1))]

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=1) as ready, channel[int](size=1) as spot, channel[int](size=1) as box:
                with launch(() => first_in(ready.sender(), spot=spot.sender()))?:
                    with launch(() => second_in(spot.sender(), box=box.sender()))?:
                        _ = ready.receive() else -1
                        got = box.receive_within(0ms) except TimedOut(): -1
                        stdout.print('got', got)
                        _ = spot.receive() else -1
                        _ = spot.receive() else -1
                        _ = box.receive() else -1
        ";

const WAITS_OF_NO_TIME_ON_A_ROUND_S_OWN_CHANNEL: &str = "
        from std.concurrent import Closed, TimedOut, channel

        def own(at: int) -> int fails Closed:
            with channel[int](size=1) as box:
                box.send(at)?
                got = box.receive_within(0ms) except TimedOut(): -1
                again = box.receive_within(0ms) except TimedOut(): -1
                return (got else -2) * 10 + (again else -2)

        def rounds() -> list[int] fails Closed:
            return [own(at)? for at in parallel(range(3))]

        def main(stdout: Stdout) fails Closed:
            stdout.print(rounds()?)
        ";

const BEHIND: &str = "
        from std.concurrent import Channel, Closed, Crashed, Inbox, Sender, TimedOut, channel

        def took(hits: Inbox[int], count: int, stdout: Stdout):
            mut got: list[int] = []
            for _ in range(count):
                got.append(hits.receive() else -1)
            stdout.print('took', got)

        def reading(hits: Inbox[int], count: int, stdout: Stdout) fails Crashed:
            with launch(() => took(hits, count=count, stdout=stdout))?:
                pass

        def skipping(hits: Channel[int], replies: Sender[int], gate: Channel[int], stdout: Stdout) fails Closed:
            mut waited = False
            mut got: list[int] = []
            for hit in hits.listen(when_behind=.DropOldest):
                if hit < 0:
                    if not waited:
                        replies.send(-1)?
                        waited = True
                        _ = gate.receive() else fail Closed()
                    continue
                got.append(hit)
                if hit == 5:
                    break
            stdout.print('skipped to', got)
            replies.send(0)?

        def until_heard(hits: Channel[int], replies: Channel[int]) fails Closed | TimedOut:
            while True:
                hits.send(-1)?
                heard = replies.receive_within(2ms) except TimedOut(): continue
                if heard is not None:
                    return

        def inboxes(stdout: Stdout) fails Closed:
            with channel[int](size=2, to=.Every) as hits:
                early = hits.inbox()
                for hit in range(1, 4):
                    hits.send(hit)?
                late = hits.inbox()
                hits.send(4)?
                reading(early, count=2, stdout=stdout) except Crashed():
                    stdout.print('early fell behind')
                hits.send(5)?
                reading(late, count=2, stdout=stdout) except Crashed():
                    stdout.print('late fell behind')

        def dropping(stdout: Stdout) fails Closed | Crashed | TimedOut:
            with channel[int](size=2, to=.Every) as hits:
                with channel[int](size=4) as replies:
                    with channel[int](size=1) as gate:
                        with launch(() => skipping(hits, replies=replies.sender(), gate=gate, stdout=stdout))?:
                            until_heard(hits, replies=replies)?
                            for hit in range(1, 6):
                                hits.send(hit)?
                            gate.send(1)?
                            _ = replies.receive() else fail Closed()

        def main(stdout: Stdout) fails Closed | Crashed | TimedOut:
            inboxes(stdout)?
            dropping(stdout)?
        ";

const RACING: &str = "
        from std.concurrent import Closed, Crashed, Inbox, channel

        def took(hits: Inbox[int], count: int, stdout: Stdout):
            mut got: list[int] = []
            for _ in range(count):
                got.append(hits.receive() else -1)
            stdout.print('took', got)

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=1, to=.Every) as hits:
                inbox = hits.inbox()
                with launch(() => took(inbox, count=2, stdout=stdout))?:
                    hits.send(1)?
                    hits.send(2)?
        ";

/// A task that crashes stops its block's code: the wait it's in is cut short, failing as stopped,
/// and the crash comes out of the `with launch` line. A wait the block starts after the crash is cut
/// short too. With the code waiting in a `parallel` call's pieces, each piece is cut short, which
/// the oracle refuses: a round that crashes after the rounds after it ran beside it
/// (`workers/crash_while_pieces_wait.fen`).
#[test]
fn a_crashing_task_stops_its_block_s_code() {
    let (_, ended) = ran(include_str!("../../fennec/tests/fixtures/workers/crash_while_pieces_wait.fen"));
    assert_eq!(
        ended,
        Ended::Unsupported(
            "a `parallel` round that stops the call after the rounds after it ran beside it".to_owned()
        )
    );
    prints(
        "
        from std.concurrent import Channel, Crashed, channel

        def child(clock: Clock):
            clock.sleep(20ms)
            nothing: list[int] = []
            _ = nothing[3]

        def both(between: Channel[int], clock: Clock, stdout: Stdout) fails Crashed:
            with launch(() => child(clock))?:
                stdout.print('block gave', between.receive() else -1)

        def main(clock: Clock, stdout: Stdout):
            with channel[int](size=1) as between:
                both(between, clock=clock, stdout=stdout) except why:
                    stdout.print(f'{why}')
            stdout.print('done')
        ",
        "the task crashed\ndone\n",
    );
    // A send waiting for room is cut short as any wait is: the code ends at the block.
    prints(
        "
        from std.concurrent import Channel, Closed, Crashed, channel

        def child(clock: Clock):
            clock.sleep(20ms)
            nothing: list[int] = []
            _ = nothing[3]

        def both(between: Channel[int], clock: Clock, stdout: Stdout) fails Crashed:
            with launch(() => child(clock))?:
                between.send(1) except Closed():
                    stdout.print('first send closed')
                between.send(2) except Closed():
                    stdout.print('second send closed')
                stdout.print('block ends')

        def main(clock: Clock, stdout: Stdout):
            with channel[int](size=1) as between:
                both(between, clock=clock, stdout=stdout) except why:
                    stdout.print(f'{why}')
            stdout.print('done')
        ",
        "the task crashed\ndone\n",
    );
}

/// A task that fails stops its block's code, as a crash does, as the runtime has it: its launcher,
/// waiting for a reply it will never get though it holds a sender of the replies itself, is cut
/// short there, and so is a send waiting for room, and the failure comes out of the `with launch`
/// line. What it prints is what the program prints by `docs/language.md`
/// (`workers/failed_while_its_launcher_waits.fen`).
#[test]
fn a_failing_task_stops_its_block_s_code() {
    let (printed, ended) =
        ran(include_str!("../../fennec/tests/fixtures/workers/failed_while_its_launcher_waits.fen"));
    assert_eq!(ended, Ended::Exited(0), "{printed}");
    assert_eq!(
        printed,
        include_str!("../../fennec/tests/fixtures/workers/failed_while_its_launcher_waits.out")
    );
}

/// What the programs of `a_failure_stops_the_blocks_other_tasks` share.
const STOPPING: &str = r#"
from std.concurrent import Channel, Closed, Crashed, Inbox, Sender, TimedOut, channel

error Refused:
    code: int

def crasher():
    short = [1, 2]
    _ = short[5]

def refuses() fails Refused:
    fail Refused(code=3)

def held(name: str, stdout: Stdout) -> with int:
    lend 1 except:
        stdout.print("cleaned", name)

def reads(silent: Channel[int], stdout: Stdout):
    got = silent.receive()
    stdout.print("never", got)

def main(clock: Clock, stdout: Stdout):
    with channel[int](size=1) as silent, channel[int](size=1) as other:
        top(silent, other=other, stdout=stdout, clock=clock) except why:
            stdout.print(f"failed: {why}")
    stdout.print("done")
"#;

/// How a program made of `STOPPING` and `rest`, its `top`, runs.
fn stopping(rest: &str) -> (String, Ended) {
    ran(&format!("{STOPPING}{rest}"))
}

/// A task's failure stops its block's other tasks, and so does a block that fails: one that's only
/// waiting is cut short where it waits, its own block's task with it, each cleanup running, and it
/// ends quietly. Each prints what the compiled program does at 1, 4 and 16 threads (#3273).
#[test]
fn a_failure_stops_the_blocks_other_tasks() {
    let cases = [
        // Launched inside the crashed task's block, waiting on a channel nothing sends to.
        (
            r#"
def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Crashed:
    with launch(() => crasher())?:
        with launch(() => reads(silent, stdout))?:
            stdout.print("never", other.receive())
"#,
            "failed: the task crashed\ndone\n",
        ),
        // The code is at the inner block's end, waiting for its task.
        (
            r#"
def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Crashed | Refused:
    with launch(() => refuses())?:
        with launch(() => reads(silent, stdout))?:
            pass
        stdout.print("never past", other.receive())
"#,
            "failed: Refused(code=3)\ndone\n",
        ),
        // Launched before the failed one, and waiting in a block of its own for a task of its own.
        (
            r#"
def cleaning(silent: Channel[int], stdout: Stdout):
    with held("task", stdout) as one:
        stdout.print("never", silent.receive(), one)

def middle(silent: Channel[int], stdout: Stdout) fails Crashed:
    with launch(() => cleaning(silent, stdout))?:
        pass
    stdout.print("never past")

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Crashed | Refused:
    with launch(() => middle(silent, stdout))?:
        with launch(() => refuses())?:
            stdout.print("never", other.receive())
"#,
            "cleaned task\nfailed: Refused(code=3)\ndone\n",
        ),
        // The inbox closes before its task is stopped, so what was sent is read and the loop ends.
        (
            r#"
def listening(inbox: Inbox[int], stdout: Stdout):
    for number in inbox:
        stdout.print("heard", number)
    stdout.print("inbox ended")

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch((inbox) => listening(inbox, stdout))? as sends:
        sends.send(1)?
        sends.send(2)?
        fail Refused(code=9)
"#,
            "heard 1\nheard 2\ninbox ended\nfailed: Refused(code=9)\ndone\n",
        ),
        // Waiting for room.
        (
            r#"
def fills(out: Channel[int], stdout: Stdout) fails Closed:
    out.send(1)?
    out.send(2)?
    stdout.print("never sent")

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => fills(other, stdout))?:
        with launch(() => refuses())?:
            stdout.print("never", silent.receive())
"#,
            "failed: Refused(code=3)\ndone\n",
        ),
    ];
    for (rest, expected) in cases {
        assert_eq!(stopping(rest), (expected.to_owned(), Ended::Exited(0)), "{rest}");
    }
}

/// Where a wait of what a failure stops could have ended before the stop or after it, the program
/// is refused, as what it prints hangs on time: a message another task sends beside the failure, a
/// block's end beside it, a sleep, and a wait that could still time out.
#[test]
fn a_stop_that_could_come_before_a_wait_or_after_it_is_refused() {
    let by_time = "a stop that could come before a wait ends or after it, which hangs on time";
    let cases = [
        r#"
def sends(out: Sender[int]) fails Closed:
    out.send(1)?

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => sends(other.sender()))?:
        with launch(() => refuses())?:
            stdout.print("got", other.receive())
            _ = silent.receive()
"#,
        r#"
def quick():
    pass

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Refused | Crashed:
    with launch(() => refuses())?:
        with launch(() => quick())?:
            pass
        stdout.print("past it")
"#,
        r#"
def sleeps(clock: Clock, stdout: Stdout):
    clock.sleep(1ms)
    stdout.print("slept")

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Refused | Crashed:
    with launch(() => sleeps(clock, stdout))?:
        fail Refused(code=1)
"#,
        r#"
def times_out(silent: Channel[int], out: Sender[int]) fails Closed:
    _ = silent.receive_within(1s) except TimedOut(): 0
    out.send(1)?

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => times_out(silent, other.sender()))?:
        with launch(() => refuses())?:
            stdout.print("got", other.receive())
"#,
    ];
    for rest in cases {
        let (_, ended) = stopping(rest);
        assert_eq!(ended, Ended::Unsupported(by_time.to_owned()), "{rest}");
    }
    let (_, ended) = stopping(
        r"
def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Refused | Crashed:
    with launch(() => crasher())?:
        with launch(() => refuses())?:
            _ = silent.receive()
",
    );
    assert_eq!(ended, Ended::Unsupported("two failures stopping the same tasks".to_owned()));
}

/// Programs a failure stops whose results hang on more than the stop, each with why it's refused.
const STOPPING_REFUSED: [(&str, &str); 10] = [
    // The wait is over first here, and the task fails some turns later.
    (
        r#"
def hop(from_: Channel[int], to: Sender[int]) fails Closed:
    _ = from_.receive()
    to.send(1)?

def later(turns: Channel[int], back: Channel[int]) fails Refused | Closed | Crashed:
    with launch(() => hop(turns, to=back.sender()))?:
        turns.send(1)?
        _ = back.receive()
    fail Refused(code=3)

def sends(out: Sender[int]) fails Closed:
    out.send(1)?

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with channel[int](size=1) as turns, channel[int](size=1) as back:
        with launch(() => sends(other.sender()))?:
            with launch(() => later(turns, back=back))?:
                stdout.print("got", other.receive())
                _ = silent.receive()
"#,
        "a stop that could come before a wait ends or after it, which hangs on time",
    ),
    // The second send had to wait for room, or not, by time.
    (
        r"
def takes(jobs: Channel[int]):
    _ = jobs.receive()

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => takes(other))?:
        with launch(() => refuses())?:
            other.send(1)?
            other.send(2)?
            _ = silent.receive()
",
        "a stop that could come before a wait ends or after it, which hangs on time",
    ),
    // The code crashes by itself once its task has failed.
    (
        r#"
def sends_then_refuses(out: Sender[int]) fails Closed | Refused:
    out.send(1)?
    fail Refused(code=3)

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => sends_then_refuses(other.sender()))?:
        stdout.print("got", other.receive())
        crasher()
"#,
        "two failures stopping the same tasks",
    ),
    // The stopped task crashes by itself.
    (
        r"
def listening(inbox: Inbox[int]):
    for number in inbox:
        pass
    crasher()

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch((inbox) => listening(inbox))? as sends:
        sends.send(1)?
        fail Refused(code=9)
",
        "two failures stopping the same tasks",
    ),
    // The stopped task fails by itself.
    (
        r"
def listening(inbox: Inbox[int]) fails Refused:
    for number in inbox:
        pass
    fail Refused(code=4)

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch((inbox) => listening(inbox))? as sends:
        sends.send(1)?
        fail Refused(code=9)
",
        "two failures stopping the same tasks",
    ),
    // The cleanup's wait times out in the compiled program, well within the second it has.
    (
        r#"
def waited(silent: Channel[int]) -> int:
    got = silent.receive_within(1ms) except TimedOut():
        return 0
    return got else 1

def cleans(silent: Channel[int], stdout: Stdout, clock: Clock) -> with int:
    lend 1 except:
        stdout.print(waited(silent))
        stdout.print("cleaned")

def cleaning(silent: Channel[int], stdout: Stdout, clock: Clock):
    with cleans(silent, stdout, clock) as one:
        stdout.print("never", silent.receive(), one)

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => refuses())?:
        with launch(() => cleaning(silent, stdout, clock))?:
            pass
"#,
        "a wait with a time limit in a cleanup after a stop",
    ),
    // The stopped task waits in its `parallel` rounds.
    (
        r#"
def piece(number: int, silent: Channel[int]) -> int:
    return number + (silent.receive() else 0)

def pieces(silent: Channel[int], stdout: Stdout):
    stdout.print([piece(number, silent=silent) for number in parallel(range(3))])

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => pieces(silent, stdout))?:
        with launch(() => refuses())?:
            stdout.print("never", other.receive())
"#,
        "a `parallel` round that stops the call after the rounds after it ran beside it",
    ),
    // A cleanup of the stopped code, outside the block of another task it launched.
    (
        r#"
def waited(silent: Channel[int]) -> int:
    got = silent.receive_within(1ms) except TimedOut():
        return 0
    return got else 1

def cleans(silent: Channel[int], stdout: Stdout) -> with int:
    lend 1 except:
        stdout.print("waited", waited(silent))

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => refuses())?:
        with cleans(silent, stdout) as one:
            with launch(() => reads(silent, stdout))?:
                stdout.print("never", silent.receive(), one)
"#,
        "a wait with a time limit in a cleanup after a stop",
    ),
    // The same in a task stopped by its block's failure.
    (
        r#"
def waited(silent: Channel[int]) -> int:
    got = silent.receive_within(1ms) except TimedOut():
        return 0
    return got else 1

def cleans(silent: Channel[int], stdout: Stdout) -> with int:
    lend 1 except:
        stdout.print("waited", waited(silent))

def inside(silent: Channel[int], stdout: Stdout) fails Crashed:
    with cleans(silent, stdout) as one:
        with launch(() => reads(silent, stdout))?:
            stdout.print("never", silent.receive(), one)

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => inside(silent, stdout))?:
        fail Refused(code=9)
"#,
        "a wait with a time limit in a cleanup after a stop",
    ),
    // The cleanup's wait is for room.
    (
        r#"
def sends(out: Sender[int]) fails Closed | TimedOut:
    out.send(1)?
    out.send_within(2, 1ms)?

def cleans(other: Channel[int], stdout: Stdout) -> with int:
    lend 1 except:
        sends(other.sender()) except why:
            stdout.print("sent one, then", why)

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => refuses())?:
        with cleans(other, stdout) as one:
            stdout.print("never", silent.receive(), one)
"#,
        "a wait with a time limit in a cleanup after a stop",
    ),
];

#[test]
fn a_stop_beside_more_than_it_is_refused() {
    for (rest, why) in STOPPING_REFUSED {
        assert_eq!(stopping(rest).1, Ended::Unsupported(why.to_owned()), "{rest}");
    }
}

/// A run given up over something the oracle doesn't model says what it was, whichever of its
/// threads ends first. Each waits for another here, and one woken before the reason was noted ended
/// the run with none, up to once in 40 runs.
#[test]
fn a_run_given_up_says_why_every_time() {
    let why = "a `parallel` round that stops the call after the rounds after it ran beside it";
    let (rest, _) = STOPPING_REFUSED.into_iter().find(|(_, said)| *said == why).unwrap();
    for _ in 0..20 {
        assert_eq!(stopping(rest).1, Ended::Unsupported(why.to_owned()));
    }
}

/// How a block ends that its task's failure doesn't end: by its own crash, or by a send to another
/// channel that's closed, each of which stops its waiting task, or with nothing wrong, where its
/// task's own block failed and the task went on. The last has two stops one after the other, the
/// second cutting short a wait with a time limit. Each prints what the compiled program does.
#[test]
fn a_block_ends_as_its_own_code_does() {
    let ends = |rest: &str, expected: &str| {
        assert_eq!(stopping(rest), (expected.to_owned(), Ended::Exited(0)), "{rest}");
    };
    ends(
        r"
def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with channel[int](size=1) as jobs:
        ended = jobs.sender()
        jobs.close()
        with launch(() => reads(silent, stdout))?:
            ended.send(1)?
",
        "failed: the channel is closed\ndone\n",
    );
    ends(
        r#"
def middle(silent: Channel[int], stdout: Stdout):
    waits(silent) except why:
        stdout.print(f"middle: {why}")

def waits(silent: Channel[int]) fails Refused | Crashed:
    with launch(() => refuses())?:
        _ = silent.receive()

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => middle(silent, stdout))?:
        pass
    stdout.print("past it")
"#,
        "middle: Refused(code=3)\npast it\ndone\n",
    );
    ends(
        r#"
def waits(silent: Channel[int]) fails Refused | Crashed | TimedOut:
    with launch(() => refuses())?:
        _ = silent.receive_within(1s)?

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Refused | Crashed | TimedOut:
    waits(silent) except why:
        stdout.print(f"first: {why}")
    waits(silent)?
"#,
        "first: Refused(code=3)\nfailed: Refused(code=3)\ndone\n",
    );
    let (printed, ended) = stopping(
        r"
def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => reads(silent, stdout))?:
        crasher()
",
    );
    assert_eq!(printed, "");
    let Ended::Stopped(said) = ended else { panic!("{ended:?}") };
    assert!(said.contains("index 5 is out of range"), "{said}");
}

/// A cleanup after a stop that waits with no time limit, for a message or for room: cut short once
/// its second is up, and the program goes on as if the wait had failed at once.
#[test]
fn a_cleanup_after_a_stop_doesnt_wait_forever() {
    let ends = |rest: &str| {
        let expected = "failed: Refused(code=3)\ndone\n".to_owned();
        assert_eq!(stopping(rest), (expected, Ended::Exited(0)), "{rest}");
    };
    ends(
        r#"
def cleans(other: Channel[int], stdout: Stdout) -> with int:
    lend 1 except:
        stdout.print("cleaned", other.receive())

def cleaning(silent: Channel[int], other: Channel[int], stdout: Stdout):
    with cleans(other, stdout) as one:
        stdout.print("never", silent.receive(), one)

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => refuses())?:
        with launch(() => cleaning(silent, other, stdout))?:
            pass
"#,
    );
    ends(
        r#"
def sends(out: Sender[int]) fails Closed:
    out.send(1)?
    out.send(2)?

def cleans(other: Channel[int], stdout: Stdout) -> with int:
    lend 1 except:
        sends(other.sender()) except why:
            stdout.print("sent one, then", why)

def top(silent: Channel[int], other: Channel[int], stdout: Stdout, clock: Clock) fails Closed | Refused | Crashed:
    with launch(() => refuses())?:
        with cleans(other, stdout) as one:
            stdout.print("never", silent.receive(), one)
"#,
    );
}

/// A task that ends with messages left in its inbox: whether its launcher's sends of them came
/// before it ended, and were left, or after, and failed with `Closed`, hangs on time, so each is
/// tried, on a run of its own, and the runs have to end the same. A task failing on the first of
/// them ends its block with its failure either way, as the compiled program has it
/// (`workers/task_failed_with_messages_left.fen`). A task returning while sends are still to come,
/// and a block printing after a send that could have failed, end otherwise by time, and are
/// refused.
#[test]
fn a_task_ending_with_messages_left_runs_where_every_order_ends_the_same() {
    let (printed, ended) =
        ran(include_str!("../../fennec/tests/fixtures/workers/task_failed_with_messages_left.fen"));
    assert_eq!(ended, Ended::Exited(0), "{printed}");
    assert_eq!(
        printed,
        include_str!("../../fennec/tests/fixtures/workers/task_failed_with_messages_left.out")
    );
    let (_, ended) = ran("
        from std.concurrent import Closed, Crashed, Inbox

        def first_only(inbox: Inbox[int], stdout: Stdout):
            for number in inbox:
                stdout.print('task', number)
                return

        def sent_all(items: list[int], stdout: Stdout) fails Closed | Crashed:
            with launch((inbox) => first_only(inbox, stdout))? as sends:
                for item in items:
                    sends.send(item)?

        def main(stdout: Stdout):
            sent_all([1, 2, 3], stdout) except why:
                stdout.print(f'{why}')
        ");
    assert_eq!(
        ended,
        Ended::Unsupported(
            "what it prints, or how it ends, hangs on the order its tasks' messages come in: \
             line 2 is nothing in one order and \"the channel is closed\" in another"
                .to_owned()
        )
    );
    let (_, ended) = ran("
        from std.concurrent import Closed, Crashed, Inbox

        error Refused:
            code: int

        def guarding(inbox: Inbox[int]) fails Refused:
            for number in inbox:
                if number == 7:
                    fail Refused(code=number)

        def guard_all(items: list[int], stdout: Stdout) fails Closed | Crashed | Refused:
            with launch((inbox) => guarding(inbox))? as sends:
                for item in items:
                    sends.send(item)?
                    stdout.print('sent', item)

        def main(stdout: Stdout):
            guard_all([7, 6], stdout) except why:
                stdout.print(f'{why}')
        ");
    let Ended::Unsupported(why) = ended else { panic!("it ended {ended:?}") };
    assert!(why.contains("line 2 is \"sent 6\" in one order and \"Refused(code=7)\" in another"), "{why}");
}

/// Where which of several tasks' messages comes first changes what's printed, every order is
/// tried, and the program is refused: what it prints hangs on time, from the line it parts at.
#[test]
fn messages_whose_order_changes_what_prints_are_refused() {
    let (_, ended) = ran("
        from std.concurrent import Closed, Crashed, Sender, channel

        def told(back: Sender[int], what: int) fails Closed:
            back.send(what)?

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=4) as answers:
                with launch(() => told(answers.sender(), what=1))?:
                    with launch(() => told(answers.sender(), what=2))?:
                        stdout.print(answers.receive() else -1)
                        stdout.print(answers.receive() else -1)
            return
        ");
    assert_eq!(
        ended,
        Ended::Unsupported(
            "what it prints, or how it ends, hangs on the order its tasks' messages come in: \
             line 1 is \"1\" in one order and \"2\" in another"
                .to_owned()
        )
    );
}

/// The rounds of a `parallel` call run beside each other in the compiled program, so which
/// round's message comes first hangs on time, as two tasks' does: every order is tried, and where
/// what's printed changes, the program is refused. Where it doesn't, it runs, nested calls too.
#[test]
fn each_parallel_round_is_a_sender_of_its_own() {
    let (_, ended) = ran("
        from std.concurrent import Channel, channel

        def piece(number: int, out: Channel[int]) -> int:
            out.send(number) except why:
                return -len(f'{why}')
            return number

        def main(stdout: Stdout):
            with channel[int](size=4) as between:
                made = [piece(number, out=between) for number in parallel(range(2))]
                first = between.receive() else -1
                second = between.receive() else -1
                stdout.print(made, first, second)
        ");
    assert_eq!(
        ended,
        Ended::Unsupported(
            "what it prints, or how it ends, hangs on the order its tasks' messages come in: \
             line 1 is \"[0, 1] 0 1\" in one order and \"[0, 1] 1 0\" in another"
                .to_owned()
        )
    );
    prints(
        "
        from std.concurrent import Channel, channel

        def inner(number: int, out: Channel[int]) -> int:
            out.send(number) except why:
                return -len(f'{why}')
            return number

        def outer(number: int, out: Channel[int]) -> int:
            made = [inner(number * 10 + at, out=out) for at in parallel(range(2))]
            return sum(made)

        def main(stdout: Stdout):
            with channel[int](size=8) as between:
                made = [outer(number, out=between) for number in parallel(range(2))]
                mut total = 0
                for _ in range(4):
                    total += between.receive() else -1
                stdout.print(made, total)
        ",
        "[1, 21] 22\n",
    );
}

/// A round that receives, from a channel made outside it, hands the rounds after it to a thread
/// of their own, as they run beside it in the compiled program: so their messages are there
/// before it takes the next, and it can wait on one of them, in a comprehension, a chain of them,
/// a `for` loop or a nested call. Each output is what the compiled program printed.
#[test]
fn a_round_that_waits_lets_the_rounds_after_it_run() {
    // `workers/task_comprehensions.fen`'s first pieces: one waits for what the other sends.
    prints(
        "
        from std.concurrent import Channel, channel

        def piece(number: int, between: Channel[int]) -> int:
            if number == 0: return between.receive() else -1
            between.send(7) except why:
                return -len(f'{why}')
            return 0

        def main(stdout: Stdout):
            with channel[int](size=1) as between:
                stdout.print([piece(number, between=between) for number in parallel(range(2))])
        ",
        "[7, 0]\n",
    );
    prints(
        "
        from std.concurrent import Channel, channel

        def link(number: int, first: Channel[int], second: Channel[int]) -> int:
            if number == 0: return first.receive() else -1
            if number == 1:
                got = second.receive() else -1
                first.send(got * 2) except why:
                    return -len(f'{why}')
                return got
            second.send(21) except why:
                return -len(f'{why}')
            return 0

        def main(stdout: Stdout):
            with channel[int](size=1) as first:
                with channel[int](size=1) as second:
                    stdout.print([link(number, first=first, second=second) for number in parallel(range(3))])
        ",
        "[42, 21, 0]\n",
    );
    prints(
        "
        from std.concurrent import Channel, channel

        def main(stdout: Stdout):
            with channel[int](size=1) as between:
                with channel[int](size=4) as out:
                    for number in parallel(range(2)):
                        if number == 0:
                            got = between.receive() else -1
                            out.send(got) except why:
                                stdout.print(f'{why}')
                        else:
                            between.send(5) except why:
                                stdout.print(f'{why}')
                    stdout.print(out.receive() else -1)
        ",
        "5\n",
    );
    prints(
        "
        from std.concurrent import Channel, channel

        def inner(at: int, number: int, between: Channel[int]) -> int:
            if number == 0 and at == 0: return between.receive() else -1
            if number == 1 and at == 1:
                between.send(9) except why:
                    return -len(f'{why}')
            return 0

        def outer(number: int, between: Channel[int]) -> list[int]:
            return [inner(at, number=number, between=between) for at in parallel(range(2))]

        def main(stdout: Stdout):
            with channel[int](size=1) as between:
                stdout.print([outer(number, between=between) for number in parallel(range(2))])
        ",
        "[[9, 0], [0, 0]]\n",
    );
}

/// Of rounds that run beside each other, refused: two taking from one channel, which gets which
/// hanging on time; one that waits for what no round sends, a deadlock, which stops the program
/// as compiled code does; and the round that
/// handed the rest on stopping the call, as the rounds after it ran where they may not have.
#[test]
fn rounds_beside_each_other_are_refused_where_time_decides() {
    let (_, ended) = ran("
        from std.concurrent import Channel, Closed, channel

        def piece(number: int, jobs: Channel[int]) -> int:
            return (jobs.receive() else -1) * 10 + number

        def main(stdout: Stdout) fails Closed:
            with channel[int](size=4) as jobs:
                for job in range(1, 4):
                    jobs.send(job)?
                made = [piece(number, jobs=jobs) for number in parallel(range(2))]
                stdout.print(made)
            return
        ");
    assert_eq!(
        ended,
        Ended::Unsupported(
            "two tasks taking messages from one channel, which gets which hanging on time".to_owned()
        )
    );
    let (_, ended) = ran("
        from std.concurrent import Channel, channel

        def piece(number: int, between: Channel[int]) -> int:
            return between.receive() else -1

        def main(stdout: Stdout):
            with channel[int](size=1) as between:
                stdout.print([piece(number, between=between) for number in parallel(range(1))])
        ");
    assert_eq!(ended, Ended::Stopped(DEADLOCK.to_owned()));
    let (_, ended) = ran("
        from std.concurrent import Channel, channel

        error Odd:
            at: int

        def piece(number: int, between: Channel[int]) -> int fails Odd:
            if number == 0:
                got = between.receive() else -1
                fail Odd(at=got)
            between.send(3) except why:
                return -len(f'{why}')
            return number

        def run(between: Channel[int]) -> int fails Odd:
            made = [piece(number, between=between)? for number in parallel(range(3))]
            return len(made)

        def main(stdout: Stdout):
            with channel[int](size=1) as between:
                got = run(between) except why:
                    stdout.print(f'{why}')
                    return
                stdout.print(got)
        ");
    assert_eq!(
        ended,
        Ended::Unsupported(
            "a `parallel` round that stops the call after the rounds after it ran beside it".to_owned()
        )
    );
}

/// A `shared` value a round makes is its own, which no other round reaches, until it's sent on a
/// channel: then another round may have it, and two locking it to change it, in an order time
/// decides, are refused. Here round 0 changes it after sending it and round 1 after taking it,
/// so the compiled program can print `[12, 0]` or `[21, 0]`.
#[test]
fn a_shared_value_sent_from_its_round_is_no_longer_its_own() {
    let (_, ended) = ran("
        from std.concurrent import Channel, channel

        struct Count:
            total = 0

        struct Holder:
            count: shared Count

        def piece(number: int, between: Channel[Holder], back: Channel[int]) -> int:
            if number == 0:
                shared mine = Count()
                between.send(Holder(count=mine)) except why:
                    return -len(f'{why}')
                lock mine as ref counting:
                    counting.total = counting.total * 10 + 1
                _ = back.receive() else -1
                lock mine as seen:
                    return seen.total
            shared spare = Count()
            got = between.receive() else Holder(count=spare)
            lock got.count as ref counting:
                counting.total = counting.total * 10 + 2
            back.send(0) except why:
                return -len(f'{why}')
            return 0

        def main(stdout: Stdout):
            with channel[Holder](size=1) as between:
                with channel[int](size=1) as back:
                    stdout.print([piece(number, between=between, back=back) for number in parallel(range(2))])
        ");
    assert_eq!(
        ended,
        Ended::Unsupported(
            "a `shared` value one `parallel` round changes and another reaches, in an order that isn't promised"
                .to_owned()
        )
    );
}

/// Taking from a channel in turn, where each knows the last take happened, is in order, and so is
/// taking from a round's own channel, which no other round reaches: both run.
#[test]
fn taking_from_a_channel_in_turn_or_from_a_rounds_own_runs() {
    prints(
        "
        from std.concurrent import Channel, channel

        def inner(number: int, out: Channel[int]) -> int:
            out.send(number) except why:
                return -len(f'{why}')
            return number

        def piece(number: int) -> int:
            with channel[int](size=4) as mine:
                made = [inner(number * 10 + at, out=mine) for at in parallel(range(2))]
                mut total = 0
                for _ in made:
                    total += mine.receive() else -1
                return total

        def main(stdout: Stdout):
            stdout.print([piece(number) for number in parallel(range(3))])
        ",
        "[1, 21, 41]\n",
    );
    prints(
        "
        from std.concurrent import Channel, Closed, channel

        def piece(number: int, jobs: Channel[int]) -> int:
            return (jobs.receive() else -1) * 10 + number

        def main(stdout: Stdout) fails Closed:
            with channel[int](size=4) as jobs:
                for job in range(1, 4):
                    jobs.send(job)?
                first = jobs.receive() else -1
                made = [piece(number, jobs=jobs) for number in parallel(range(1))]
                last = jobs.receive() else -1
                stdout.print(first, made, last)
            return
        ",
        "1 [20] 3\n",
    );
}

/// A round after one that failed may not run at all, so a message it sends may never be sent:
/// it's refused, as its changing a `shared` value is.
#[test]
fn a_parallel_round_that_may_not_run_using_a_channel_is_refused() {
    let (_, ended) = ran("
        from std.concurrent import Channel, channel

        error Odd:
            at: int

        def piece(number: int, out: Channel[int]) -> int fails Odd:
            if number == 0: fail Odd(at=number)
            out.send(number) except why:
                return -len(f'{why}')
            return number

        def made(out: Channel[int]) -> int fails Odd:
            pieces = [piece(number, out=out)? for number in parallel(range(2))]
            return len(pieces)

        def tried(out: Channel[int]) -> str:
            count = made(out) except why:
                return f'{why}'
            return f'{count}'

        def main(stdout: Stdout):
            with channel[int](size=4) as between:
                stdout.print(tried(between))
                got = between.receive_within(0ms) except why:
                    stdout.print(f'{why}')
                    return
                stdout.print(got else -1)
        ");
    assert_eq!(ended, Ended::Unsupported("a `parallel` round that may not run using a channel".to_owned()));
}

/// A task waiting for its inbox to close, which closes only once the task's own `with launch`
/// has ended, waits forever, as its block does for it: a deadlock, which the runtime finds and
/// stops the program on, with exit code 1, as compiled code does.
#[test]
fn tasks_that_all_wait_stop_the_program_as_a_deadlock() {
    let (_, ended) = ran("
        from std.concurrent import Closed, Crashed, Inbox, channel

        def drained(jobs: Inbox[int]) -> int:
            mut total = 0
            for job in jobs:
                total += job
            return total

        def main(stdout: Stdout) fails Closed | Crashed:
            with channel[int](size=2) as jobs:
                with launch(() => stdout.print(drained(jobs.inbox())))?:
                    jobs.send(1)?
            return
        ");
    assert_eq!(ended, Ended::Stopped(DEADLOCK.to_owned()));
}

/// What the oracle says as a deadlock stops the program, after what it printed.
const DEADLOCK: &str = "error: a deadlock: every task is waiting for another, and nothing can wake them\n";

/// Naming one `shared` value twice in one `lock`, as two lookups of one key do, is a bug: the
/// program stops with exit code 1, saying so, after what it printed, as compiled code does. Two
/// keys are two values, locked together.
#[test]
fn a_lock_taking_one_shared_value_twice_stops_the_program() {
    let (printed, ended) = ran("
        error Short:
            left: int

        struct Account:
            total: int

        def moved(accounts: dict[str, shared Account], from_name: str, to_name: str, amount: int) fails Short:
            lock accounts[from_name], accounts[to_name] as ref source, ref target:
                source.total -= amount
                target.total += amount
                if source.total < 0:
                    fail Short(left=source.total)

        def main(stdout: Stdout):
            shared a = Account(total=10)
            shared b = Account(total=0)
            accounts = {'a': a, 'b': b}
            moved(accounts, from_name='a', to_name='b', amount=4) except why:
                stdout.print('failed', why)
            stdout.print('moved')
            moved(accounts, from_name='a', to_name='a', amount=1) except why:
                stdout.print('failed', why)
            stdout.print('after')
            return
        ");
    assert_eq!(printed, "moved\n");
    assert!(
        matches!(&ended, Ended::Stopped(said) if said.contains("this `lock` takes the same `shared` value twice")),
        "{ended:?}"
    );
}

/// A deadlock the runtime finds stops the program with exit code 1 after what it printed, as
/// `docs/language.md` says: `main` receiving from a channel nothing sends to, sending to one
/// that's full, waiting at a `with launch` block's end for a task that receives from one, and a
/// `parallel` call's four rounds each receiving from one. What each prints is what the compiled
/// program printed, the same on three runs, and the rounds' on 1 and 4 threads. A listener's wait
/// on a channel to every listener, which the runtime doesn't find yet, is still refused, above.
#[test]
fn a_deadlock_the_runtime_finds_stops_the_program_after_what_it_printed() {
    let stuck = |body: &str| {
        let text = format!(
            "
        from std.concurrent import Channel, Closed, Crashed, TimedOut, channel

        def drained(jobs: Channel[int], stdout: Stdout):
            stdout.print('task waits')
            number = jobs.receive() else return
            stdout.print('never', number)

        def stuck(stdout: Stdout) fails Crashed | Closed | TimedOut:
            with channel[int](size=1) as jobs:
{body}

        def main(stdout: Stdout):
            stuck(stdout) except why:
                stdout.print('failed', why)
            return
        "
        );
        ran(&text)
    };
    let received = stuck(
        "                stdout.print('before')
                number = jobs.receive() else return
                stdout.print('never', number)",
    );
    assert_eq!(received, ("before\n".to_owned(), Ended::Stopped(DEADLOCK.to_owned())));
    let sent = stuck(
        "                jobs.send(1)?
                stdout.print('sent one')
                jobs.send(2)?
                stdout.print('never')",
    );
    assert_eq!(sent, ("sent one\n".to_owned(), Ended::Stopped(DEADLOCK.to_owned())));
    let ended = stuck(
        "                with launch(() => drained(jobs, stdout))?:
                    pass",
    );
    assert_eq!(ended, ("task waits\n".to_owned(), Ended::Stopped(DEADLOCK.to_owned())));
    let rounds = ran("
        from std.concurrent import Channel, channel

        def piece(number: int, between: Channel[int]) -> int:
            return between.receive() else -1

        def main(stdout: Stdout):
            with channel[int](size=1) as between:
                stdout.print([piece(number, between=between) for number in parallel(range(4))])
        ");
    assert_eq!(rounds, (String::new(), Ended::Stopped(DEADLOCK.to_owned())));
}

/// A wait given a timeout times out when nothing else can answer it. What it prints is what the
/// compiled program printed.
#[test]
fn a_wait_times_out_when_nothing_can_answer_it() {
    prints(
        "
        from std.concurrent import Closed, TimedOut, channel

        def main(stdout: Stdout) fails Closed:
            with channel[int](size=1) as quiet:
                got = quiet.receive_within(10ms) except TimedOut():
                    stdout.print('timed out')
                    return
                stdout.print(got)
            return
        ",
        "timed out\n",
    );
}

/// `main` may take `Env`, `Stderr`, `Signals` and a `Clock`. `Env` is `std.env`'s, run from its
/// own source, with `get` reading the variables the oracle was started with and `secret`
/// failing with `Missing`. Standard error is written and not compared, no signal ever comes, and
/// a `Clock`'s `sleep` moves it on without waiting. A duration written out is `std.time`'s
/// `Duration`. What it prints is what the compiled program printed.
#[test]
fn main_takes_env_stderr_signals_and_a_clock() {
    prints(
        "
        from std.time import Clock, Duration

        def told(env: Env) -> str:
            _ = env.secret('ORACLE_TEST_VARIABLE_NEVER_SET') except missing:
                return f'{missing.name} is not set'
            return 'it is set'

        def main(stdout: Stdout, stderr: Stderr, env: Env, signals: Signals, clock: Clock) fails IoError:
            stdout.print(env.get('ORACLE_TEST_VARIABLE_NEVER_SET') is None, signals.stopping(), told(env))
            stderr.write_line('to standard error')?
            started = clock.now()
            clock.sleep(1500ms)
            stdout.print(not clock.now() - started < 1500ms, 90s, Duration.millis(16), clock.time().year() >= 2026)
            return
        ",
        "True False ORACLE_TEST_VARIABLE_NEVER_SET is not set\nTrue 1min30s 16ms True\n",
    );
}

/// What runs side by side sleeps at once, so a `Clock` moves on by the longest of them: a
/// `parallel` call's four rounds of 200ms each take 200ms, where one after another they take
/// 800ms, and a task and its block by the longer of their naps. A message brings the time its
/// sender slept with it. It once moved on by every sleep added up, so the rounds took 800ms. What
/// it prints is what the compiled program printed.
#[test]
fn what_runs_side_by_side_sleeps_at_once() {
    prints(
        "
        from std.concurrent import Closed, Crashed, Sender, channel
        from std.time import Clock

        def napped(clock: Clock, worker: int) -> int:
            clock.sleep(200ms)
            return worker

        def late(clock: Clock, done: Sender[int]) fails Closed:
            clock.sleep(300ms)
            done.send(1)?

        def main(stdout: Stdout, clock: Clock) fails Closed | Crashed:
            started = clock.now()
            workers = [napped(clock, worker) for worker in parallel(range(4))]
            at_once = clock.now() - started
            stdout.print(workers, not at_once < 200ms, at_once < 400ms)
            second = clock.now()
            for worker in range(4):
                _ = napped(clock, worker)
            stdout.print(not clock.now() - second < 800ms)
            third = clock.now()
            with launch(() => clock.sleep(300ms))?:
                clock.sleep(200ms)
            both = clock.now() - third
            stdout.print(not both < 300ms, both < 500ms)
            with channel[int](size=1) as done:
                fourth = clock.now()
                with launch(() => late(clock, done.sender()))?:
                    stdout.print(done.receive() else -1, not clock.now() - fourth < 300ms)
        ",
        "[0, 1, 2, 3] True True\nTrue\nTrue True\n1 True\n",
    );
}

/// `std.random`'s `Random` runs from its own source, its draws as `docs/language.md` pins them, so
/// a seed gives the compiled program's numbers exactly. An `Entropy`'s bytes and seeds differ
/// every run, so only what holds for any of them is printed. What it prints is what the compiled
/// program printed.
#[test]
fn a_seeded_random_draws_the_compiled_numbers_and_entropy_seeds_one() {
    prints(
        "
        from std.random import Random

        def main(stdout: Stdout, entropy: Entropy):
            mut dice = Random(seed=7)
            rolls = [dice.randint(1, high=6) for _ in range(6)]
            stdout.print(rolls, dice.choice(['fox', 'den', 'kit']), dice.random(), dice.uniform(2.0, high=4.0))
            stdout.print(len(entropy.bytes(16)), entropy.bytes(0) == bytes())
            mut drawn = Random(seed=entropy.seed())
            roll = drawn.randint(1, high=6)
            stdout.print(1 <= roll <= 6)
            return
        ",
        "[3, 1, 6, 4, 3, 2] den 0.3280767391525029 2.2685165976168973\n16 True\nTrue\n",
    );
}

#[test]
fn a_json_load_that_fails_says_what_and_where_as_std_json_does() {
    prints(
        "
        from std import json

        struct Point:
            x: int
            y: int

        def why[T](run: () -> T fails ParseError) -> str:
            _ = run() except problem:
                return f'{problem.message()} ({problem.line}:{problem.column})'
            return 'read'

        def main(stdout: Stdout):
            stdout.print(why(() => json.loads[list[Point]]('[\\n  {\\'x\\': 1,}\\n]')?))
            stdout.print(why(() => json.loads[list[Point]]('[{\\'x\\': 1, \\'y\\': \\'2\\'}]')?))
            stdout.print(why(() => json.loads[Point]('{\\'x\\': 1}')?))
            stdout.print(why(() => json.loads[Point]('{\\'x\\': 1, \\'y\\': 2, \\'z\\': 3}')?))
            stdout.print(why(() => json.loads[Point]('{\\'x\\': 1, \\'x\\': 2, \\'y\\': 3}')?))
            stdout.print(why(() => json.loads[dict[int, int]]('{\\'01\\': 1}')?))
        ",
        "expected a key in double quotes, but found `}`, at line 2, column 11 (2:11)\n\
         `[0].y` should be an int, but it's a str (0:0)\n\
         `y` is missing (0:0)\n\
         `Point` has no field \"z\", but the text has one (0:0)\n\
         the text has `x` twice (0:0)\n\
         the text has the key \"01\", which isn't how that int is written (0:0)\n",
    );
}

/// A dict whose keys are text or ints is always a JSON object, as std's `JsonKey` has it, so an
/// array of pairs for one is refused, as `[]` for a `dict[str, int]` is; one with other keys may
/// be pairs. And bytes are text in base64, written and read as `std.base64` does. Before, `[]`
/// loaded as an empty dict and bytes ended the run as what the oracle doesn't model (#2826).
/// What it prints is what the compiled program printed.
#[test]
fn json_holds_a_dict_with_text_keys_to_an_object_and_bytes_to_base64() {
    prints(
        "
        from std import json

        struct Blob:
            data: bytes

        def why[T](run: () -> T fails ParseError) -> str:
            _ = run() except problem:
                return problem.message()
            return 'read'

        def main(stdout: Stdout):
            stdout.print(why(() => json.loads[dict[str, int]]('[]')?))
            stdout.print(why(() => json.loads[dict[int, int]]('[[1, 2]]')?))
            stdout.print(json.loads[dict[(int, int), int]]('[[[1, 2], 3]]')?)
            saved = json.dumps(Blob(data=bytes([104, 105, 63, 255])))
            stdout.print(saved, json.loads[Blob](saved)?.data == bytes([104, 105, 63, 255]))
            for text in ['[1, 2]', '\\'aGl=\\'', '\\'aGk/\\'', '\\'aGk\\'']:
                stdout.print(text, why(() => json.loads[bytes](text)?))
        ",
        "the text should be a dict[str, int], but it's a list\n\
         the text should be a dict[int, int], but it's a list\n\
         {(1, 2): 3}\n\
         {\"data\": \"aGk//w==\"} True\n\
         [1, 2] the text should be a bytes, but it's a list\n\
         \"aGl=\" the text should be bytes, written in base64\n\
         \"aGk/\" read\n\
         \"aGk\" the text should be bytes, written in base64\n",
    );
}

#[test]
fn a_json_enum_with_a_key_after_its_case_fails_once_its_fields_have_read() {
    prints(
        "
        from std import json

        enum Shape:
            Box(width: int, height: int)
            Dot

        struct Holder:
            shape: Shape

        def why[T](run: () -> T fails ParseError) -> str:
            _ = run() except problem:
                return problem.message()
            return 'read'

        def main(stdout: Stdout):
            stdout.print(why(() => json.loads[Shape]('{\\'Box\\': {\\'width\\': 1, \\'height\\': 2}, \\'extra\\': 1}')?))
            stdout.print(why(() => json.loads[Shape]('{\\'Box\\': {\\'width\\': \\'no\\', \\'height\\': 2}, \\'extra\\': 1}')?))
            stdout.print(why(() => json.loads[Shape]('{\\'Dot\\': {}, \\'Box\\': 1}')?))
            stdout.print(why(() => json.loads[Holder]('{\\'shape\\': {\\'Dot\\': {}, \\'a\\\\nb\\': [1]}}')?))
        ",
        "the text has \"extra\" after its case, but an enum is written as an object with its case as the only key\n\
         `width` should be an int, but it's a str\n\
         the text has \"Box\" after its case, but an enum is written as an object with its case as the only key\n\
         `shape` has \"a\\nb\" after its case, but an enum is written as an object with its case as the only key\n",
    );
}

#[test]
fn json_refuses_a_failing_load_it_cant_be_sure_of_and_stops_on_nan() {
    let (printed, ended) = ran("
        from std import json

        struct Note:
            text: str
            @skip
            seen = 0

        def main(stdout: Stdout):
            stdout.print('before')
            _ = json.loads[Note]('{\\'text\\': \\'a\\', \\'\\': 1}') except ParseError():
                Note(text='')
        ");
    assert_eq!(printed, "");
    assert_eq!(
        ended,
        Ended::Unsupported("json.loads failing (a key that names a field `@skip` leaves out)".to_owned())
    );
    let (printed, ended) = ran("
        from std import json, math

        struct Stats:
            values: list[float]

        def main(stdout: Stdout):
            stdout.print('before')
            stdout.print(json.dumps([Stats(values=[1.0]), Stats(values=[2.0, math.NAN])]))
        ");
    assert_eq!(printed, "before\n");
    assert!(
        matches!(&ended, Ended::Stopped(said) if said.contains("`[1].values[1]` is nan, which JSON can't write")),
        "{ended:?}"
    );
}

/// `pack.dumps` of anything holding a type whose own `serialize` writes two values stops, however
/// it's held, and one whose `serialize` writes one doesn't (#2930): what holds one is found here
/// apart from how the compiler finds it.
#[test]
fn a_serialize_that_writes_two_values_stops_pack_however_its_type_is_held() {
    for (held, value) in [
        ("Point", "Point(x=1)"),
        ("list[Point]", "[Point(x=1)]"),
        ("Point?", "Point(x=1)"),
        ("dict[str, Point]", "{'a': Point(x=1)}"),
        ("dict[Point, str]", "{Point(x=1): 'a'}"),
        ("(int, Point)", "(1, Point(x=1))"),
        ("int | Point", "Point(x=1)"),
        ("Tree[Point]", "Tree(held=Point(x=1), under=[])"),
        ("Shape[Point]", "Shape.Around(name='a', centre=Point(x=1))"),
    ] {
        for (second, stops) in [("out.int(2)", true), ("pass", false)] {
            let (printed, ended) = ran(&format!(
                "
                from std import pack

                struct Point:
                    x: int

                    def serialize(self, ref out: Serializer):
                        out.int(self.x)
                        {second}

                    def deserialize(ref src: Deserializer) -> Point fails ParseError:
                        return Point(x=src.int()?)

                struct Tree[T]:
                    held: T
                    under: list[Tree[T]]

                enum Shape[T]:
                    Dot
                    Around(name: str, centre: T)

                def main(stdout: Stdout):
                    held: {held} = {value}
                    stdout.print(len(pack.dumps(held)) > 0)
                "
            ));
            if stops {
                assert!(
                    matches!(&ended, Ended::Stopped(said) if said.contains("`Point`'s `serialize` writes a second value where one goes")),
                    "{held}: {ended:?}"
                );
            } else {
                assert_eq!((printed.as_str(), ended), ("True\n", Ended::Exited(0)), "{held}");
            }
        }
    }
}

#[test]
fn a_file_written_is_read_back_and_writing_again_replaces_it() {
    prints_in_work(
        "
        def main(stdout: Stdout, fs: Fs) fails IoError:
            stdout.print(fs.exists('notes.txt')?)
            fs.write_text('notes.txt', 'a longer first note')?
            fs.write_text('notes.txt', 'short')?
            stdout.print(fs.read_text('notes.txt')?, fs.metadata('notes.txt')?.size, fs.exists('notes.txt')?)
            stdout.print(fs.read_text_if_present('none.txt')? else 'nothing yet')
            fs.remove('notes.txt')?
            stdout.print(fs.exists('notes.txt')?)
        ",
        "False\nshort 5 True\nnothing yet\nFalse\n",
    );
}

#[test]
fn a_file_made_in_a_with_block_is_written_in_pieces_and_takes_its_place_when_the_block_ends() {
    prints_in_work(
        "
        error Stop:
            why: str

        def save(fs: Fs, lines: list[str]) -> bool fails IoError | Stop:
            with fs.create('save.txt')? as file:
                for line in lines:
                    if line == '': fail Stop('an empty line')
                    file.write(line)?
                    file.write_line('!')?
                return fs.exists('save.txt')?
            return False

        def main(stdout: Stdout, fs: Fs) fails IoError | Stop:
            stdout.print(save(fs, ['one', 'two'])?)
            stdout.print(fs.read_text('save.txt')?)
            _ = save(fs, ['three', '']) except why:
                stdout.print(why)
                False
            mut found = list[str]()
            with fs.open('save.txt')? as file:
                found.append(file.read_line()? else 'none')
                for line in file.lines()?:
                    found.append(line)
                found.append(str(file.read_line()? is None))
            stdout.print(found)
        ",
        "False\none!\ntwo!\n\nStop(why=\"an empty line\")\n[\"one!\", \"two!\", \"True\"]\n",
    );
}

#[test]
fn a_folder_is_listed_in_order_and_walked_a_folder_before_what_is_in_it() {
    prints_in_work(
        "
        from std.path import Path

        def main(stdout: Stdout, fs: Fs) fails IoError:
            fs.make_dir('game/world')?
            fs.write_text('game/world/map.fen', '')?
            fs.write_text('game/main.fen', '')?
            fs.write_text('game/Notes.txt', '')?
            stdout.print([path.text for path in fs.list_dir('game')?])
            stdout.print([path.text for path in fs.walk(Path('game'))?])
            first = fs.list_dir('./game/')?
            stdout.print(first[0], fs.metadata('game/world')?.is_dir)
        ",
        "[\"game/Notes.txt\", \"game/main.fen\", \"game/world\"]\n\
         [\"game/Notes.txt\", \"game/main.fen\", \"game/world\", \"game/world/map.fen\"]\n\
         Path(text=\"./game/Notes.txt\") True\n",
    );
}

/// What makes each of these fail, as `why` shows it, indented as the programs that use it are.
const WHY: &str = "
        def why[T](run: () -> T fails IoError) -> str:
            _ = run() except failed:
                return repr(failed)
            return 'fine'
";

#[test]
fn the_file_system_fails_with_the_case_and_the_words_the_runtime_gives() {
    prints_in_work(
        &format!(
            "{WHY}
        def read(fs: Fs, path: str) -> str fails IoError:
            with fs.open(path)? as file:
                return file.read_text()?
            return ''

        def removed(fs: Fs, path: str) -> str fails IoError:
            fs.remove(path)?
            return 'removed'

        def made(fs: Fs, path: str) -> str fails IoError:
            fs.make_dir(path)?
            return 'made'

        def written(fs: Fs) -> str fails IoError:
            with fs.open('note.txt')? as file:
                file.write_line('more')?
            return 'written'

        def main(stdout: Stdout, fs: Fs) fails IoError:
            fs.make_dir('folder/inner')?
            fs.write_text('note.txt', 'x')?
            stdout.print(why(() => fs.read_text('missing.txt')?))
            stdout.print(why(() => fs.read_text('folder')?))
            stdout.print(why(() => read(fs, 'folder')?))
            stdout.print(why(() => fs.list_dir('missing')?))
            stdout.print(why(() => removed(fs, 'folder')?))
            stdout.print(why(() => made(fs, 'note.txt')?))
            stdout.print(why(() => written(fs)?))
            stdout.print(why(() => fs.read_text('a\\x00b')?))
        "
        ),
        "IoError.NotFound(path=\"missing.txt\")\n\
         IoError.Other(reason=\"\\\"folder\\\": it's a folder, not a file\")\n\
         IoError.Other(reason=\"\\\"folder\\\": it's a folder, not a file\")\n\
         IoError.NotFound(path=\"missing\")\n\
         IoError.Other(reason=\"\\\"folder\\\": the folder isn't empty\")\n\
         IoError.AlreadyExists(path=\"note.txt\")\n\
         IoError.Other(reason=\"this file was opened to read, not to write\")\n\
         IoError.Other(reason=\"\\\"a\\\\0b\\\" can't be a path: it holds a NUL\")\n",
    );
}

/// Windows says a path through a file isn't there, so the oracle refuses one there.
#[cfg(unix)]
#[test]
fn a_path_through_a_file_fails_as_not_a_folder() {
    prints_in_work(
        &format!(
            "{WHY}
        def main(stdout: Stdout, fs: Fs) fails IoError:
            fs.write_text('note.txt', 'x')?
            stdout.print(why(() => fs.read_text('note.txt/x')?))
            stdout.print(why(() => fs.exists('note.txt/x')?))
            stdout.print(why(() => fs.list_dir('note.txt')?))
        "
        ),
        "IoError.Other(reason=\"\\\"note.txt/x\\\": part of the path is a file, not a folder\")\n\
         IoError.Other(reason=\"\\\"note.txt/x\\\": part of the path is a file, not a folder\")\n\
         IoError.Other(reason=\"\\\"note.txt\\\": part of the path is a file, not a folder\")\n",
    );
}

#[test]
fn a_narrowed_fs_reaches_only_its_folder_and_a_read_only_one_changes_nothing() {
    prints_in_work(
        "
        def why[T](run: () -> T fails IoError) -> str:
            _ = run() except failed:
                return failed.message()
            return 'fine'

        def wrote(fs: Fs, path: str) -> str fails IoError:
            fs.write_text(path, 'x')?
            return 'written'

        def main(stdout: Stdout, fs: Fs) fails IoError:
            fs.make_dir('saves/slot1')?
            fs.write_text('secret.txt', 'hunter2')?
            saves = fs.only('saves')
            saves.write_text('saves/slot1/game.json', '{}')?
            stdout.print(saves.read_text('saves/./slot1/../slot1/game.json')?, saves.exists('saves')?)
            stdout.print(why(() => saves.read_text('secret.txt')?))
            stdout.print(why(() => saves.read_text('saves/../secret.txt')?))
            stdout.print(why(() => saves.only('other').exists('other')?))
            stdout.print(why(() => fs.only('missing').exists('missing/x')?))
            reader = saves.read_only()
            stdout.print(reader.read_text('saves/slot1/game.json')?, why(() => wrote(reader, 'saves/new.txt')?))
            stdout.print(why(() => saves.read_text('saves/a\\x00b')?))
        ",
        "{} True\n\
         \"secret.txt\": it's outside what this Fs can reach\n\
         \"saves/../secret.txt\": it's outside what this Fs can reach\n\
         \"other\": it's outside what this Fs can reach\n\
         nothing is at \"missing/x\"\n\
         {} \"saves/new.txt\": this Fs only reads, so it can't change it\n\
         \"saves/a\\0b\" can't be a path: it holds a NUL\n",
    );
}

#[test]
fn a_database_takes_each_kind_of_value_as_a_parameter_and_gives_rows_back_by_kind() {
    prints_in_work(
        "
        from std import sqlite
        from std.sql import SqlError

        struct Item:
            name: str
            weight: float
            data: bytes
            note: str?

        def main(stdout: Stdout, fs: Fs) fails SqlError:
            with sqlite.open(fs, 'kinds.db')? as db:
                stdout.print(db.execute(t'create table items (name text, weight real, data blob, note text)')?)
                first = 'a \\\"quoted\\\"; drop table items; --'
                second = 'b'
                weight = 0.5
                whole = 2
                data = bytes([0, 255])
                stdout.print(db.execute(t'insert into items values ({first}, {weight}, {data}, null), ({second}, {whole}, {data}, {second})')?)
                stdout.print(db.query[Item](t'select name, weight, data, note from items order by name')?)
                stdout.print(db.execute(t'create table flags (value int)')?)
                stdout.print(db.execute(t'insert into flags values ({True}), ({False}), ({whole})')?)
                stdout.print(db.query[int](t'select value from flags order by value')?, db.query[float](t'select value from flags where value < {whole}')?)
                stdout.print(db.query[bool](t'select value from flags where value < {whole} order by value')?)
                stdout.print(db.query[int?](t'select null union all select {whole}')?, db.query[bytes](t'select data from items limit 1')?)
                stdout.print(db.execute(t'select value from flags')?, db.execute(t'update flags set value = value + {whole} where value > {0}')?)
        ",
        "0\n\
         2\n\
         [Item(name=\"a \\\"quoted\\\"; drop table items; --\", weight=0.5, data=bytes([0, 255]), note=None), Item(name=\"b\", weight=2.0, data=bytes([0, 255]), note=\"b\")]\n\
         2\n\
         3\n\
         [0, 1, 2] [1.0, 0.0]\n\
         [False, True]\n\
         [None, 2] [bytes([0, 255])]\n\
         0 2\n",
    );
}

#[test]
fn a_database_fails_with_the_case_of_sql_error_each_mistake_is() {
    prints_in_work(
        "
        from std import math, sqlite
        from std.sql import SqlError

        struct Pair:
            a: int
            b: str

        def outcome[T](run: () -> T fails SqlError) -> str:
            _ = run() except why:
                case .Constraint(reason=reason):
                    return f'Constraint: {reason}'
                case .Busy(reason=reason):
                    return f'Busy: {reason}'
                case .Column(name=name, reason=reason):
                    return f'Column {name}: {reason}'
                case .Failed(reason=reason):
                    return f'Failed: {reason}'
            return 'fine'

        def main(stdout: Stdout, fs: Fs) fails SqlError:
            with sqlite.open(fs, 'rules.db')? as db:
                _ = db.execute(t'create table rules (id int primary key, name text not null, size int check (size > 0))')?
                one = 1
                name = 'a'
                _ = db.execute(t'insert into rules values ({one}, {name}, {one})')?
                stdout.print(outcome(() => db.execute(t'insert into rules values (2, null, 1)')?))
                stdout.print(outcome(() => db.execute(t'insert into rules values (3, {name}, 0)')?))
                stdout.print(outcome(() => db.execute(t'insert into rules values ({one}, {name}, 1)')?))
                stdout.print(outcome(() => db.execute(t'create tabel nope (x int)')?))
                stdout.print(outcome(() => db.query[int](t'select x from missing')?))
                stdout.print(outcome(() => db.execute(t'delete from rules; delete from rules')?))
                stdout.print(outcome(() => db.query[int](t'select id from rules where id = ?1 or id = {one}')?))
                stdout.print(outcome(() => db.execute(t'insert into rules values (7, {name}, {math.NAN})')?))
                stdout.print(outcome(() => db.query[int](t'select name from rules')?))
                stdout.print(outcome(() => db.query[int](t'select id, name from rules')?))
                stdout.print(outcome(() => db.query[Pair](t'select id as a from rules')?))
                stdout.print(outcome(() => db.query[Pair](t'select id as a, name as b, size from rules')?))
                stdout.print(outcome(() => db.query[bool](t'select size + 1 from rules')?))
                stdout.print(db.query[Pair](t'select id as a, name as b from rules')?)
        ",
        "Constraint: NOT NULL constraint failed: rules.name\n\
         Constraint: CHECK constraint failed: size > 0\n\
         Constraint: UNIQUE constraint failed: rules.id\n\
         Failed: near \"tabel\": syntax error in create tabel nope (x int) at offset 7\n\
         Failed: no such table: missing\n\
         Failed: a query is one statement: give each its own `execute`\n\
         Failed: the query has 1 values but 2 places for them: a `?` or `:name` in its text is one\n\
         Failed: NaN can't be stored: SQLite would turn it into NULL\n\
         Column name: it holds text, not an int\n\
         Column id: a row of 2 columns can't be read as one value: read it into a struct\n\
         Column b: the query gives no column for this field\n\
         Column size: `Pair` has no field called `size`\n\
         Column size + 1: it holds 2, and a bool is 0 or 1\n\
         [Pair(a=1, b=\"a\")]\n",
    );
}

#[test]
fn a_transaction_is_kept_when_its_block_ends_and_undone_when_it_fails() {
    prints_in_work(
        "
        from std import sqlite
        from std.sql import SqlError

        error Broke:
            why: str

        def undone(db: sqlite.Database, stdout: Stdout) fails SqlError | Broke:
            with db.transaction()? as tx:
                stdout.print(tx.execute(t'insert into kept values (10), (20)')?, tx.query[int](t'select count(*) from kept')?)
                fail Broke(why='on purpose')

        def main(stdout: Stdout, fs: Fs) fails SqlError | IoError:
            with sqlite.open(fs, 'kept.db')? as db:
                _ = db.execute(t'create table kept (value int)')?
                with db.transaction()? as tx:
                    stdout.print(tx.execute(t'insert into kept values (1), (2)')?, tx.query[int](t'select count(*) from kept')?)
                    stdout.print(db.query[int](t'select count(*) from kept')?)
                    waited = db.execute(t'insert into kept values (3)') except why:
                        stdout.print(why.message())
                        -1
                    stdout.print(waited)
                stdout.print(db.query[int](t'select count(*) from kept')?)
                undone(db, stdout) except why:
                    stdout.print(why)
                stdout.print(db.query[int](t'select value from kept order by value')?)
            with sqlite.open(fs, 'kept.db')? as again:
                stdout.print(again.query[int](t'select sum(value) from kept')?, fs.exists('kept.db')?)
        ",
        "2 [2]\n\
         [0]\n\
         another writer held the database for over 5 seconds; inside a transaction, query through it rather than the database\n\
         -1\n\
         [2]\n\
         2 [4]\n\
         Broke(why=\"on purpose\")\n\
         [1, 2]\n\
         [3] True\n",
    );
}

#[test]
fn what_a_database_does_past_ordinary_queries_on_its_own_tables_is_refused() {
    let uses = [
        "_ = db.query[str](t'pragma journal_mode')?",
        "_ = db.query[int](t'select random()')?",
        "_ = db.query[float](t'select julianday()')?",
        "_ = db.execute(t'create temp table scratch (x int)')?",
        "_ = db.execute(t'create view seen as select 1')?",
        "_ = fs.read_text('kept.db')?",
        "_ = fs.list_dir('.')?",
        "fs.remove('kept.db')?",
        "fs.write_text('kept.db', 'over')?",
    ];
    for used in uses {
        let (_, ended) = ran_in_work(&format!(
            "
            from std import sqlite
            from std.sql import SqlError

            def main(fs: Fs) fails SqlError | IoError:
                with sqlite.open(fs, 'kept.db')? as db:
                    {used}
            "
        ));
        assert!(matches!(ended, Ended::Unsupported(_)), "{used}: {ended:?}");
    }
    let opened = [
        "fs.write_text('kept.db', 'text')?\n    with sqlite.open(fs, 'kept.db')? as db:",
        "with sqlite.open(fs, 'missing/kept.db')? as db:",
        "fs.make_dir('saves')?\n    with sqlite.open(fs.only('saves'), 'saves/kept.db')? as db:",
        "with sqlite.open(fs.read_only(), 'kept.db')? as db:",
    ];
    for opening in opened {
        let source = format!(
            "from std import sqlite\nfrom std.sql import SqlError\n\ndef main(fs: Fs) fails SqlError | IoError:\n    {opening}\n        _ = db.execute(t'create table t (x int)')?\n"
        );
        let (_, ended) = ran_in_work(&source);
        assert!(matches!(ended, Ended::Unsupported(_)), "{opening}: {ended:?}");
    }
}

#[test]
fn a_path_is_its_text_and_its_methods_only_look_at_it() {
    prints_in_work(
        "
        from std.path import Path

        def main(stdout: Stdout, fs: Fs) fails IoError:
            slot = Path('saves') / 'slot1.json'
            stdout.print(slot, slot.name(), slot.stem(), slot.extension(), slot.parent().text, slot.is_absolute())
            stdout.print(Path('a/./b/../c').normalize().text, Path('/a/../../b').normalize().text, Path('x').join('/etc').text)
            inside = Path('www').inside('/css/site.css') except why:
                Path(why.message())
            outside = Path('www').inside('../secret') except why:
                Path(why.message())
            stdout.print(inside.text, outside.text)
            fs.write_text(slot.name(), 'kept')?
            stdout.print(fs.read_text(Path('slot1.json'))?)
        ",
        "Path(text=\"saves/slot1.json\") slot1.json slot1 json saves False\n\
         a/c /b /etc\n\
         www/css/site.css `../secret` would leave `www`\n\
         kept\n",
    );
}

#[test]
fn a_program_makes_an_io_error_of_its_own() {
    prints_in_work(
        "
        def checked(fs: Fs, path: str) -> str fails IoError:
            text = fs.read_text(path) except why:
                case .NotFound():
                    fail .Other(reason=f'{path} is missing: {why.message()}')
                case _:
                    fail why
            return text

        def main(stdout: Stdout, fs: Fs):
            _ = checked(fs, 'missing.txt') except why:
                stdout.print(repr(why), why.message())
                ''
        ",
        "IoError.Other(reason=\"missing.txt is missing: nothing is at \\\"missing.txt\\\"\") missing.txt is missing: nothing is at \"missing.txt\"\n",
    );
}

#[test]
fn what_differs_from_one_system_to_another_is_refused() {
    let refused = |body: &str, why: &str| {
        let source = format!("def main(stdout: Stdout, fs: Fs) fails IoError:\n{body}");
        let (printed, ended) = ran_in_work(&source);
        assert_eq!((printed.as_str(), ended), ("", Ended::Unsupported(why.to_owned())), "{body}");
    };
    refused(
        "    with fs.create('made.txt')? as file:\n        stdout.print(fs.list_dir('.')?)\n",
        "what's in a folder while a file is made in it, under a name holding the process's number",
    );
    refused(
        "    fs.write_text('Notes.txt', 'a')?\n    stdout.print(fs.exists('notes.txt')?)\n",
        "the name `notes.txt` beside `Notes.txt`, which some systems take as the same name",
    );
    refused(
        "    fs.write_text('/made-by-the-oracle.txt', 'x')?\n",
        "changing something outside the folder the program runs in",
    );
    refused(
        "    stdout.print(fs.metadata('.')?.is_dir)\n    stdout.print(fs.metadata('.')?)\n",
        "a folder's size, which differs from one system to another",
    );
    refused("    _ = fs.read_bytes('a.bin')?\n", "bytes");
}

/// Outside the folder the program runs in, the disk is only looked at: whether a file or a folder
/// is there. The root is, a path through nothing fails as not found, and reading a file that's
/// there is refused, as it is inside for what was there before.
#[test]
fn outside_its_folder_the_disk_is_only_looked_at() {
    let (printed, ended) = ran_in_work(
        "
        def failure(run: () -> str fails IoError) -> str:
            _ = run() except why:
                return why.message()
            return 'read'

        def main(stdout: Stdout, fs: Fs) fails IoError:
            stdout.print(fs.exists('/')?, fs.exists('/no-such-fennec-folder')?)
            stdout.print(failure(() => fs.read_text('/no-such-fennec-folder/settings.toml')?))
        ",
    );
    assert_eq!(ended, Ended::Exited(0), "it printed:\n{printed}");
    assert!(printed.starts_with("True False\n"), "{printed}");
    let (_, ended) = ran_in_work(
        "
        def main(stdout: Stdout, fs: Fs) fails IoError:
            stdout.print(fs.read_text('/')?)
        ",
    );
    assert!(matches!(ended, Ended::Unsupported(_) | Ended::Stopped(_)), "{ended:?}");
}

/// In the folder the test runs in, the crate's own, the oracle sees what's there, reads none of
/// it, and writes nothing to the disk.
#[test]
fn the_disk_is_looked_at_and_never_written() {
    let (printed, ended) = ran("
        def main(stdout: Stdout, fs: Fs) fails IoError:
            fs.write_text('written-by-the-oracle.txt', 'x')?
            fs.make_dir('made-by-the-oracle/inside')?
            stdout.print(fs.exists('Cargo.toml')?, fs.exists('src')?, fs.exists('no-such-file.txt')?)
            stdout.print(fs.read_text('written-by-the-oracle.txt')?, fs.walk('made-by-the-oracle')?)
        ");
    assert_eq!(ended, Ended::Exited(0), "it printed:\n{printed}");
    assert_eq!(printed, "True True False\nx [Path(text=\"made-by-the-oracle/inside\")]\n");
    assert!(!std::path::Path::new("written-by-the-oracle.txt").exists());
    assert!(!std::path::Path::new("made-by-the-oracle").exists());
    let (_, ended) = ran("
        def main(stdout: Stdout, fs: Fs) fails IoError:
            stdout.print(fs.read_text('Cargo.toml')?)
        ");
    assert_eq!(
        ended,
        Ended::Unsupported("reading a file that was there before the program started".to_owned())
    );
}

/// A `shared` value is one cell that every copy of it reaches, changed only inside a `lock`, and a
/// failure leaving `lock ... as ref` undoes the block's changes, while `break` keeps them.
#[test]
fn a_lock_changes_the_one_cell_every_copy_reaches_and_a_failure_undoes_it() {
    prints(
        "
        error Refused:
            code: int

        struct Account:
            items: list[int]
            total = 0

        def add(account: shared Account, by: int) fails Refused:
            lock account as ref held:
                held.total += by
                held.items.append(by)
                if by > 5:
                    fail Refused(code=by)

        def peek(account: shared Account) -> int:
            lock account as held:
                if held.total > 100:
                    return -1
                return held.total

        def main(stdout: Stdout):
            shared account = Account(items=[], total=1)
            other = account
            add(account, 2) except why:
                stdout.print('refused', why.code)
            add(other, 7) except why:
                stdout.print('refused', why.code)
            seen = lock account as held:
                held.total * 10
            stdout.print(seen, peek(other))
            for step in range(3):
                lock other as ref held:
                    held.total += step
                    if step == 1:
                        break
            lock account as held:
                stdout.print(held)
        ",
        "refused 7\n30 3\nAccount(items=[2], total=4)\n",
    );
}

/// A collection or a channel of `shared` values is made with `shared` in its brackets, as
/// `list[shared Room]()`, the type a name is written with (fennec#2887). What it prints is what
/// the compiled program printed.
#[test]
fn a_collection_of_shared_values_is_made_with_shared_in_its_brackets() {
    prints(
        "
        from std.concurrent import Closed, channel

        struct Room:
            count = 0

        def main(stdout: Stdout) fails Closed:
            shared hall = Room()
            mut rooms = list[shared Room]()
            rooms.append(hall)
            mut by_name = dict[str, shared Room]()
            by_name['hall'] = hall
            lock hall as ref room:
                room.count += 1
            lock by_name['hall'] as room:
                stdout.print(len(rooms), room.count)
            mut maybe = list[shared Room?]()
            maybe.append(None)
            stdout.print(len(maybe))
            with channel[shared Room](size=4) as sent:
                sent.send(hall)?
        ",
        "1 1\n1\n",
    );
}

/// A function type in a constructor's brackets makes a collection of functions, as a field's default
/// too, written in the form `fennec fmt` asks for (fennec#2971).
#[test]
fn a_collection_of_functions_is_made_with_a_function_type_in_its_brackets() {
    prints(
        "
        error Unreadable:
            NotANumber(text: str)

        def twice(number: int) -> int:
            return number * 2

        def read(text: str) -> int fails Unreadable:
            return int.parse(text) except InvalidValue(): fail .NotANumber(text)

        struct Runner:
            runs = list[() -> int]()

        def main(stdout: Stdout):
            mut runner = Runner()
            runner.runs.append(() => 3)
            runner.runs.append(() => twice(4))
            for run in runner.runs:
                stdout.print(run())
            mut by_name = dict[str, (int) -> int]()
            by_name['twice'] = twice
            doubled = by_name['twice']
            stdout.print(doubled(5))
            mut readers = list[(str) -> int fails Unreadable]()
            readers.append(read)
            reader = readers[0]
            for text in ['12', 'twelve']:
                got = reader(text) except .NotANumber(): -1
                stdout.print(got)
        ",
        "3\n8\n10\n12\n-1\n",
    );
}

/// An optional of an optional keeps a `None` inside apart from `None`, nothing found (#2413): a
/// `None` popped, got or removed from a `list[int?]` or a `SortedMap[int, str?]`, and a generic
/// `T?` returned that holds an `int?` that's `None`. `else` takes off one level, as
/// narrowing with `is not None` does, and it prints as what it holds. Held to native code, debug
/// and release.
#[test]
fn an_optional_of_an_optional_keeps_a_none_inside_apart() {
    prints(
        r#"
        from std.collections import SortedMap

        def first_of[T](items: list[T]) -> T?:
            if len(items) == 0:
                return None
            return items[0]

        def held_as_found[T](given: T) -> T?:
            return given

        def blank() -> int?:
            return None

        def described[T](found: T?) -> str:
            match found:
                case None:
                    return "nothing"
                case inner:
                    return f"found {inner}"

        def main(stdout: Stdout):
            none_int = blank()
            mut numbers: list[int?] = [none_int, 5]
            stdout.print(numbers.get(0) is None, numbers.get(9) is None, numbers.get(0) else 8, numbers.get(9) else 8)
            stdout.print(numbers.remove(none_int) is None, numbers.remove(none_int) is None, len(numbers))
            mut map = SortedMap[int, str?]()
            none_str: str? = None
            map[1] = none_str
            stdout.print(map.get(1) is None, map.get(2) is None, map.get(1) else "missing", map.get(2) else "missing")
            stdout.print(map.remove(1) is None, map.remove(1) is None)
            held: list[int?] = [none_int]
            found = first_of(held)
            if found is not None:
                stdout.print("narrowed", found is None, found)
            stdout.print(f"shown {found}", described(found), described(held_as_found(none_int)), described(held_as_found(3)))
            nothing: list[int?] = []
            stdout.print(described(first_of(nothing)), held_as_found(none_int) is None)
            return
        "#,
        "False True None 8\nFalse True 1\nFalse True None missing\nFalse True\nnarrowed True None\nshown None found None found None found 3\nnothing False\n",
    );
}

/// A `T?` that's `None`, put in a generic's `T?` field with `T` an optional, is held there apart
/// from nothing, as native code holds it and as a `return` does: an optional of an optional never
/// collapses into a `T?` (#2465). A `None` written out is nothing at every level.
#[test]
fn a_none_put_in_an_optional_of_an_optional_is_held_apart() {
    prints(
        r"
        struct Holder[T]:
            value: T?

        def shown(held: Holder[int?]) -> bool:
            return held.value is None

        def given_back(inner: int?) -> Holder[int?]:
            return Holder[int?](value=inner)

        def probe(inner: int?, stdout: Stdout):
            stdout.print(shown(Holder[int?](value=inner)), shown(Holder[int?](value=None)), shown(given_back(inner)))
            held = Holder[int?](value=inner)
            stdout.print(held.value is None, (held.value else 1) is None)
            mut box = Holder[int?](value=None)
            stdout.print(box.value is None)
            box.value = inner
            stdout.print(box.value is None)
            mut times = 0
            box.value, times = None, 1
            stdout.print(box.value is None, times)
            times, box.value = 2, inner
            stdout.print(box.value is None, times)

        def main(stdout: Stdout):
            probe(None, stdout)
            probe(3, stdout)
        ",
        "False True False\nFalse True\nTrue\nFalse\nTrue 1\nFalse 2\nFalse True False\nFalse False\nTrue\nFalse\nTrue 1\nFalse 2\n",
    );
}

/// A `T?` a check has shown holds `None` is still the `T?` it was declared: put in a generic's
/// `T?` with `T` an optional, or given to a type parameter, it's held apart from nothing, as one
/// the check can't see is, and as native code holds it (#2830).
#[test]
fn a_none_the_check_can_see_is_held_apart_as_one_it_cant_see_is() {
    prints(
        r"
        struct Kept[T]:
            item: T?

        struct Shelf:
            item: int?

        def wrap[T](value: T) -> T?:
            return value

        def narrowed(inner: int?) -> str:
            if inner is None:
                return f'{Kept[int?](item=inner).item is None} {wrap(inner) is None}'
            return 'held'

        def main(stdout: Stdout):
            known: int? = None
            ages = {'a': 1}
            unknown = ages.get('zz')
            stdout.print(Kept[int?](item=known).item is None, Kept[int?](item=unknown).item is None)
            stdout.print(wrap(known) is None, wrap(unknown) is None, wrap(None) is None)
            stdout.print(narrowed(None), narrowed(4))
            shelf = Shelf(item=None)
            if shelf.item is None:
                stdout.print(Kept[int?](item=shelf.item).item is None)
            mut item = Kept[int?](item=5).item
            item = known
            stdout.print(item is None, (item else 7) is None)
            item = None
            stdout.print(item is None)
            stdout.print(Kept[int?](item=known) == Kept[int?](item=unknown), Kept[int?](item=known) == Kept[int?](item=None))
        ",
        "False False\nFalse False True\nFalse False held\nFalse\nFalse True\nTrue\nTrue False\n",
    );
}

/// A generic function given only a `None` for its type parameter runs with it standing for
/// nothing, as native code builds it (#2842).
#[test]
fn a_generic_given_only_none_for_its_type_runs() {
    prints(
        r#"
        def same[T](item: T) -> T:
            return item

        def kept[T](item: T) -> T?:
            return item

        def count[T](items: list[T]) -> int:
            return len(items)

        def or_else[T](item: T?, otherwise: T) -> T:
            return item else otherwise

        def main(stdout: Stdout):
            held: int? = same(None)
            stdout.print(same(None), held, kept(None) is None, count([None, None]))
            stdout.print(or_else(None, otherwise=5) + 1, or_else(None, otherwise="five"))
        "#,
        "None None True 2\n6 five\n",
    );
}

/// `==` on a `shared` value is a compile error since 2026-11-29, so the oracle never compares
/// one: what it holds would be read under its lock, and the answer would be old by the time it's
/// used. Until then two were equal when what they held was (2026-11-14), an optional one was never
/// equal to a missing one, and a type's own `def ==` decided even for a cell with itself (#597).
#[test]
fn a_shared_value_is_never_compared() {
    let source = "struct Account:\n    total = 0\n\n\
                  def main(stdout: Stdout):\n    shared first = Account(total=1)\n    \
                  shared second = Account(total=1)\n    stdout.print(first == second)\n";
    let outcome = run_source_in(source, "test.fen", Workdir::current());
    let Ended::Invalid(why) = &outcome.ended else { panic!("it ran: {:?}", outcome.ended) };
    assert!(why.contains("`==` can't compare a `shared` value"), "{why}");
}

/// `==` on a capability, or on anything holding one, is a compile error (#3103), so the oracle
/// never meets one compared: a struct or tuple holding one, compared or made a set's item, is
/// refused before it runs, as `stdout == stdout` is, the way a `shared` value is.
#[test]
fn a_capability_is_never_compared_even_inside_what_holds_it() {
    for compared in [
        "stdout == stdout",
        "App(out=stdout, name=\"a\") == App(out=stdout, name=\"a\")",
        "(1, stdout) == (1, stdout)",
        "len({App(out=stdout, name=\"a\")})",
    ] {
        let source = format!(
            "struct App:\n    out: Stdout\n    name: str\n\ndef main(stdout: Stdout):\n    stdout.print({compared})\n"
        );
        let outcome = run_source_in(&source, "test.fen", Workdir::current());
        let Ended::Invalid(why) = &outcome.ended else { panic!("{compared} ran: {:?}", outcome.ended) };
        assert!(why.contains("capability"), "{compared}: {why}");
    }
}

/// `parallel` gives its results in the list's order, a sum of ints adds up exactly, each `for ref`
/// round changes its own item, the failure passed up is the first round's that fails, by
/// position, and a stream's item fails only once it's read.
#[test]
fn parallel_rounds_give_what_every_order_gives() {
    prints(
        "
        error Odd:
            number: int

        def halved(number: int) -> int fails Odd:
            if number % 2 == 1:
                fail Odd(number)
            return number // 2

        def evens(numbers: list[int]) -> list[int] fails Odd:
            return [halved(number)? for number in parallel(numbers)]

        struct Spot:
            x: int

        def main(stdout: Stdout):
            stdout.print([number * number for number in parallel(range(6)) if number != 2])
            stdout.print(sum(number * 3 for number in parallel([4, -2, 9])))
            mut spots = [Spot(x=n) for n in range(4)]
            for ref spot in parallel(spots):
                spot.x = spot.x * 10 + 1
            stdout.print(spots)
            shared seen = Spot(x=0)
            for number in parallel(range(5)):
                if number == 3:
                    lock seen as ref held:
                        held.x = number
            lock seen as held:
                stdout.print(held.x)
            found = evens([2, 4, 7, 8, 9]) except why:
                stdout.print('odd', why.number)
                list[int]()
            stdout.print(found)
            stream = (100 // (number - 5) for number in parallel(range(12)))
            mut read = 0
            for value in stream:
                stdout.print('streamed', value)
                read += 1
                if read == 3:
                    break
        ",
        "[0, 1, 9, 16, 25]\n33\n[Spot(x=1), Spot(x=11), Spot(x=21), Spot(x=31)]\n3\nodd 7\n[]\n\
         streamed -20\nstreamed -25\nstreamed -34\n",
    );
}

/// What `parallel` doesn't promise an order for is refused: printing in a round, a `shared` value
/// one round changes and another reaches, and a round that may not run changing something.
#[test]
fn what_parallel_rounds_could_do_in_another_order_is_refused() {
    let refused = |body: &str, why: &str| {
        let (_, ended) = ran(&format!(
            "error Odd:\n    number: int\n\nstruct Total:\n    count: int\n\n\
             def odd(number: int) -> int fails Odd:\n    if number % 2 == 1:\n        fail Odd(number)\n    \
             return number\n\ndef main(stdout: Stdout) fails Odd:\n    shared total = Total(count=0)\n{body}"
        ));
        assert_eq!(ended, Ended::Unsupported(why.to_owned()), "{body}");
    };
    refused(
        "    for number in parallel(range(3)):\n        stdout.print(number)\n",
        "printing inside a `parallel` round, whose order isn't promised",
    );
    refused(
        "    for number in parallel(range(3)):\n        lock total as ref held:\n            held.count += number\n",
        "a `shared` value one `parallel` round changes and another reaches, in an order that isn't promised",
    );
    refused(
        "    for number in parallel([1, 2, 4]):\n        _ = odd(number)?\n        if number == 4:\n            \
         lock total as ref held:\n                held.count += number\n",
        "a `parallel` round that may not run changing a `shared` value",
    );
}

/// A `sum` over `parallel(xs)` that compiled code lifts into ranges, of one name with no `if` and
/// no `?`, adds in the runtime's fixed tree: ranges of at most 1,024 positions, each from its
/// first part on, halved at the middle, the earlier half first, and the start added last. So a
/// float sum gives the tree's bits, not the eight running totals a plain `sum` keeps, and an int
/// sum overflows where the tree does, not where adding in order would. Any other form adds in
/// order, as a plain `sum` does. What's printed is what the compiled program printed.
#[test]
fn a_sum_over_parallel_adds_in_the_runtimes_tree_where_its_lifted_and_in_order_where_not() {
    prints(
        "
        def main(stdout: Stdout):
            floats = [float(at % 7) * 0.1 + (1.0e16 if at % 1000 == 3 else 0.0) - (1.0e16 if at % 1000 == 501 else 0.0) for at in range(3000)]
            stdout.print(sum(x for x in parallel(floats)), sum(x for x in floats))
            stdout.print(sum((x for x in parallel(floats)), start=0.5))
            stdout.print(sum(x for x in parallel(floats) if True))
            stdout.print(sum(x for x in parallel([-0.0])), sum(x for x in parallel(list[float]())))
            ints = list(range(5000))
            stdout.print(sum(x * x for x in parallel(ints)), sum(x for x in parallel(ints) if x % 3 == 0))
            stdout.print(sum((x for x in parallel(ints)), start=100))
            pairs = [(at, at * 2) for at in range(2000)]
            stdout.print(sum(left * right for left, right in parallel(pairs)))
            stdout.print(sum((x for x in parallel(list[int]())), start=4))
            big = 9223372036854775807 // 1024
            stdout.print(sum(x for x in parallel([big if at <= 1024 else -big for at in range(2048)])))
        ",
        "300.0 688.0\n300.5\n688.0\n0.0 0.0\n41654167500 4165833\n12497600\n5329334000\n4\n18014398509481982\n",
    );
    let stopped = |body: &str, said: &str| {
        let (printed, ended) = ran(&format!(
            "def picked(at: int, x: int) -> int:\n    if at == 1500 or at == 3000:\n        return [7][at]\n    \
             return x\n\ndef main(stdout: Stdout):\n    big = 9223372036854775807 // 1024\n{body}"
        ));
        assert_eq!(printed, "", "{body}");
        assert!(matches!(&ended, Ended::Stopped(stopped) if stopped.contains(said)), "{body}: {ended:?}");
    };
    // Adding in order overflows at the 1,025th part, where the tree adds the two leaves' totals.
    stopped(
        "    stdout.print(sum(x for x in parallel([big if at <= 1024 else -big for at in range(2048)]) if True))\n",
        "this calculation overflows an int",
    );
    // The crash at 1500 is in the range from 1024, below the range from 2048 whose halves' total
    // overflows, so it's the one passed up.
    stopped(
        "    stdout.print(sum(picked(at, x=big) for at in parallel([at for at in range(4096) if at != 3000])))\n",
        "index 1500 is out of range for length 1",
    );
    // The range from 0 overflows adding its halves, below the crash at 3000.
    stopped(
        "    stdout.print(sum(picked(at, x=big) for at in parallel([at for at in range(4096) if at != 1500])))\n",
        "this calculation overflows an int",
    );
}

/// A `with launch` block runs first, then its task, reading what the block sent in order. The
/// `with` ends with the task's failure, or `Crashed` for a crash, where a crash in a `lock` undoes
/// its changes. Printing in both the block and the task is refused.
#[test]
fn a_launched_task_reads_what_its_block_sent_and_its_failure_is_the_withs() {
    prints(
        "
        from std.concurrent import Closed, Crashed, Inbox, TimedOut

        error Refused:
            code: int

        struct Point:
            x: int
            y: int

        def tallying(inbox: Inbox[int], totals: shared Point):
            for number in inbox:
                lock totals as ref held:
                    held.y += 1
                    held.x += 100 // number

        def tally(totals: shared Point, items: list[int]) fails Crashed | Closed | TimedOut:
            with launch((inbox) => tallying(inbox, totals))? as sends:
                for item in items:
                    sends.send(item)?

        def guarding(inbox: Inbox[int], stdout: Stdout) fails Refused:
            for number in inbox:
                stdout.print('task', number)
                if number == 7:
                    fail Refused(code=number)

        def guard_all(items: list[int], stdout: Stdout) fails Crashed | Closed | TimedOut | Refused:
            with launch((inbox) => guarding(inbox, stdout))? as sends:
                for item in items:
                    sends.send(item)?

        def main(stdout: Stdout):
            shared totals = Point(x=0, y=0)
            tally(totals, [1, 2, 5]) except why:
                case Crashed(reason=reason):
                    stdout.print('crashed', reason)
                case Closed() | TimedOut():
                    stdout.print('other')
            tally(totals, [4, 2, 0]) except why:
                case Crashed(reason=reason):
                    stdout.print('crashed', reason)
                case Closed() | TimedOut():
                    stdout.print('other')
            lock totals as held:
                stdout.print(held)
            guard_all([1, 3, 7], stdout) except why:
                case Refused(code):
                    stdout.print('refused', code)
                case Crashed() | Closed() | TimedOut():
                    stdout.print('other')
        ",
        "crashed the task crashed\nPoint(x=245, y=5)\ntask 1\ntask 3\ntask 7\nrefused 7\n",
    );
    // The block prints before it sends, and the task prints after it receives, so the order is
    // promised.
    prints(
        "
        from std.concurrent import Closed, Crashed, Inbox, TimedOut

        def echoing(inbox: Inbox[int], stdout: Stdout):
            for number in inbox:
                stdout.print('task', number)

        def main(stdout: Stdout) fails Crashed | Closed | TimedOut:
            with launch((inbox) => echoing(inbox, stdout))? as sends:
                stdout.print('block')
                sends.send(1)?
        ",
        "block\ntask 1\n",
    );
    // Here nothing orders the task's first print and the block's.
    let (_, ended) = ran("
        from std.concurrent import Closed, Crashed, Inbox, TimedOut

        def echoing(inbox: Inbox[int], stdout: Stdout):
            stdout.print('task')
            for number in inbox:
                stdout.print('task', number)

        def main(stdout: Stdout) fails Crashed | Closed | TimedOut:
            with launch((inbox) => echoing(inbox, stdout))? as sends:
                stdout.print('block')
                sends.send(1)?
        ");
    assert_eq!(
        ended,
        Ended::Unsupported("printing in two tasks at once, whose order hangs on time".to_owned())
    );
}

/// A part is read through a type's own `[]` once by each assignment, as the compiled program reads
/// it, but where working out the value could have changed what it's part of. A call lent another
/// name to change, or an operator, was enough to read it twice.
#[test]
fn a_part_is_read_again_only_where_its_value_could_change_it() {
    let types = "
        struct Line:
            cells: list[int]
            seen: int
            out: Stdout

            def [](self, at: int) -> int:
                self.out.write('get ')
                return self.cells[at]
            def []=(ref self, at: int, value: int):
                self.out.write('set ')
                self.cells[at] = value
            def counted(ref self) -> int:
                self.seen += 1
                return self.seen
            def size(self) -> int: return len(self.cells)

        def bump(ref count: int) -> int:
            count += 1
            return count

        struct Grid:
            lines: list[Line]
            out: Stdout

            def [](self, at: int) -> Line:
                self.out.write('get line ')
                return self.lines[at]
            def []=(ref self, at: int, value: Line):
                self.out.write('set line ')
                self.lines[at] = value

        def main(stdout: Stdout):
            mut grid = Grid([Line([1, 2], 0, stdout)], stdout)
            mut count = 0
            grid[0].cells[1] += VALUE
            stdout.print(grid.lines[0].cells, count)
        ";
    for (value, wanted) in [
        ("3", "get line set line [1, 5] 0\n"),
        ("bump(ref count)", "get line set line [1, 3] 1\n"),
        ("grid.lines[0].size() * 2", "get line set line [1, 6] 0\n"),
        ("grid.lines[0].counted()", "get line get line set line [1, 3] 0\n"),
    ] {
        prints(&types.replace("VALUE", value), wanted);
    }
}

/// What's assigned through a type's own `[]` goes in the part as it is once the value is worked out,
/// so what working it out changed in the same part stays, and stays too when it fails partway.
#[test]
fn a_part_read_through_a_types_own_index_keeps_what_its_value_changes() {
    let types = "
        error Bad:
            at: int

        struct Line:
            cells: list[int]
            note = ''

            def [](self, at: int) -> int: return self.cells[at]
            def []=(ref self, at: int, value: int): self.cells[at] = value

        struct Grid:
            lines: list[Line]

            def [](self, at: int) -> Line: return self.lines[at]
            def []=(ref self, at: int, value: Line): self.lines[at] = value

        struct Book:
            grid: Grid

            def moved(ref self) -> int fails Bad:
                self.grid[0][0] += 10
                if self.grid[0][0] == 20: fail Bad(1)
                return 1

            def go(ref self) fails Bad:
                LINE

        def main(stdout: Stdout):
            mut book = Book(Grid([Line([0, 0])]))
            for _ in range(3): book.go() except Bad(_): pass
            stdout.print(book.grid[0].cells, book.grid[0].note)
        ";
    for (line, wanted) in [
        ("self.grid[0][1] += self.moved()?", "[30, 2] \n"),
        ("self.grid[0][1] = self.moved()?", "[30, 1] \n"),
        ("self.grid[0].cells[1] += self.moved()?", "[30, 2] \n"),
        ("self.grid[0].cells[1] = self.moved()?", "[30, 1] \n"),
        ("self.grid[0].note += str(self.moved()?)", "[30, 0] 11\n"),
        ("self.grid[0].note = str(self.moved()?)", "[30, 0] 1\n"),
    ] {
        prints(&types.replace("LINE", line), wanted);
    }
}

/// A rule broken in a `case` with `ref` stops the program at the change, though the value goes back
/// where it was after that, which breaks the rule again.
#[test]
fn a_rule_broken_in_a_ref_case_is_said_where_it_broke() {
    let (printed, ended) = ran("
        struct Unit:
            nums: list[int] where len(nums) != 0

        enum Mode:
            Off
            On(unit: Unit)

        def main(stdout: Stdout):
            mut mode: Mode = .On(Unit([1]))
            match mode:
                case .Off: pass
                case .On(ref unit):
                    stdout.print('before')
                    unit.nums.clear()
            stdout.print(mode)
        ");
    assert_eq!(printed, "before\n");
    let said = "this breaks the `where` rule on `Unit.nums`\n  --> test.fen:14:13\n";
    assert!(matches!(&ended, Ended::Stopped(stopped) if stopped.contains(said)), "{ended:?}");
}

/// `f(g()?) except 0` handles what `f` fails with. What `g` fails with is passed up past it.
#[test]
fn an_except_leaves_what_a_question_mark_in_its_call_passes_up() {
    prints(
        "
        error Bad:
            k: int

        def risk(n: int) -> int fails Bad:
            if n > 2:
                fail Bad(n)
            return n

        def twice(n: int, by: int) -> int fails Bad:
            got = risk(risk(n)? * by) except Bad(k): k + 100
            return got

        def main(stdout: Stdout):
            inner = twice(5, 1) except Bad(k): -k
            outer = twice(2, 3) except Bad(k): -k
            neither = twice(1, 1) except Bad(k): -k
            stdout.print(inner, outer, neither)
        ",
        "-5 106 1\n",
    );
}

/// What a generator goes over is worked out as the generator is made, over `parallel` too, and
/// before the arguments after it.
#[test]
fn what_a_generator_goes_over_is_worked_out_as_its_made() {
    prints(
        "
        def said(stdout: Stdout, name: str, n: int) -> int:
            stdout.print(name)
            return n

        def next_up(ref n: int) -> int:
            n += 1
            return n

        def main(stdout: Stdout):
            kept = (i * 2 for i in parallel(range(said(stdout, 'source', 3))))
            stdout.print('made')
            stdout.print(sum(kept, start=said(stdout, 'start', 1)))
            mut n = 3
            stdout.print(sum((i for i in range(next_up(ref n))), start=n))
        ",
        "source\nmade\nstart\n7\n10\n",
    );
}
