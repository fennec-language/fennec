//! A refusal for each safety rule `docs/language.md` and `SECURITY.md` state that had no test of
//! its own: a program the checker must refuse, and the reason it gives. Each was found accepted
//! by nothing and refused by the checker as the page says; these keep it so.

use crate::problems;

/// Asserts the program is refused, with a problem starting `wanted`.
fn refused(program: &str, wanted: &str) {
    let found = problems(program);
    assert!(found.iter().any(|problem| problem.starts_with(wanted)), "wanted `{wanted}`, found {found:?}");
}

/// A capability is handed down from `main`, never made: none can be built by hand, as each is
/// built only through its own file's code.
#[test]
fn a_capability_cant_be_made_by_hand() {
    refused(
        "def main(stdout: Stdout):\n    made = Fs()\n    stdout.print(made)\n",
        "`Fs` is built through its named constructors",
    );
    refused(
        "def main():\n    out = Stdout()\n    out.print(\"hi\")\n",
        "`Stdout` is built through its named constructors",
    );
}

/// A capability isn't a value: it's how a program reaches outside itself. So it isn't compared
/// with `==`, `!=` or `in`, given where `T: Eq` goes, or made a set item or dict key. Asking
/// whether one that might be None is, is fine. What holds one is refused too, in the next test.
#[test]
fn a_capability_isnt_compared_or_a_key() {
    let program = "
        def same[T: Eq](first: T, second: T) -> bool:
            return first == second

        def main(stdout: Stdout, args: Args):
            stdout.print(stdout == stdout, stdout != stdout)
            stdout.print(stdout in [stdout], same(stdout, stdout))
            seen = {stdout}
            counts = {stdout: 1}
            maybe: Stdout? = stdout if len(args) > 5 else None
            stdout.print(maybe == None, len(seen), len(counts))
    ";
    let compared = "can't compare a capability: it's how a program reaches outside itself, not a value";
    let key = "`Stdout` can't be a dict key or set item, because a capability is how a program reaches outside itself, not a value";
    assert_eq!(
        problems(program),
        [
            format!("`==` {compared} @ stdout"),
            format!("`!=` {compared} @ stdout"),
            format!("`in` {compared} @ stdout in [stdout]"),
            "`Stdout` isn't an `Eq`: `Stdout` can't be compared with `==` @ same(stdout, stdout)".to_owned(),
            // Said once for the key type, where it's first held.
            format!("{key} @ seen"),
        ]
    );
}

/// So is one a module of the standard library makes, which `main` is given the same way.
#[test]
fn a_standard_library_modules_capability_isnt_compared_or_a_key() {
    let program = "
        from std.time import Clock

        def main(stdout: Stdout, clock: Clock):
            stdout.print(clock == clock)
            seen = {clock: 1}
            stdout.print(len(seen))
    ";
    assert_eq!(
        problems(program),
        [
            "`==` can't compare a capability: it's how a program reaches outside itself, not a value @ clock",
            "`Clock` can't be a dict key or set item, because a capability is how a program reaches outside itself, not a value @ seen",
        ]
    );
}

/// What holds a capability isn't a value either, the way what holds a `shared` one isn't (#2858).
/// So a struct or tuple holding one isn't compared with `==`, `!=` or `in`, given where `T: Eq`
/// or `T: Hashable` goes, or made a set item or dict key. Each compared by what else it held, and
/// built (#3103). A type with its own `def ==` decides with its own code.
#[test]
fn a_value_holding_a_capability_isnt_compared_or_a_key() {
    let program = "
        struct App:
            out: Stdout
            name: str

        def same[T: Eq](first: T, second: T) -> bool:
            return first == second

        def kept[T: Hashable](item: T) -> int:
            return len({item})

        def main(stdout: Stdout):
            app = App(out=stdout, name='a')
            stdout.print(app == App(out=stdout, name='a'), (1, stdout) != (1, stdout))
            stdout.print(app in [app], same(app, app), kept(app))
            seen = {app}
            stdout.print(len(seen))
    ";
    let compared = "can't compare a capability: it's how a program reaches outside itself, not a value";
    assert_eq!(
        problems(program),
        [
            format!("`==` {compared} @ app"),
            format!("`!=` {compared} @ (1, stdout)"),
            format!("`in` {compared} @ app in [app]"),
            "`App` isn't an `Eq`: `App` holds a capability, so it can't be compared with `==` @ same(app, app)"
                .to_owned(),
            "`App` isn't a `Hashable`: `App` holds a capability, so it can't be hashed @ kept(app)".to_owned(),
            "`App` can't be a dict key or set item, because it holds a capability, which is how a program reaches outside itself, not a value @ seen"
                .to_owned(),
        ]
    );
    // A type's own `def ==` is its own code, which compares no capability, so it decides.
    let own = "
        struct App:
            out: Stdout
            name: str

        struct Label:
            name: str

            def ==(self, other: App) -> bool:
                return self.name == other.name

        def main(stdout: Stdout):
            stdout.print(Label(name='a') == App(out=stdout, name='a'))
    ";
    assert_eq!(problems(own), Vec::<String>::new());
}

/// A handle is used through its methods, and nothing else (`docs/language.md`, "Plain values and
/// handles"): a function, a generator, a capability, a channel's end, and a `shared` value, and
/// what holds one, isn't compared, a key, or printed. Each compared, keyed or printed on main
/// before the 2026-12-07 health check. A `shared` value printed outside its lock is the one
/// exception, a type's own `def str` decides what it shows, and an `Id` and a `Secret` are plain
/// values with rules of their own.
#[test]
fn a_handle_is_used_through_its_methods_and_nothing_else() {
    let program = "
        from std.concurrent import Channel, channel

        struct Box:
            n: int

        struct Holder:
            out: Stdout
            size: int

        def count() -> Iterator[int]:
            yield 1

        def main(stdout: Stdout):
            add: (int) -> int = (n) => n + 1
            gen = count()
            stdout.print(add == add, gen == gen)
            steps = {add}
            stdout.print(len(steps), gen, stdout, Holder(out=stdout, size=2))
            shared total = Box(n=1)
            stdout.print(len({total}))
            with channel[int](size=1) as jobs:
                stdout.print(jobs == jobs, jobs)
    ";
    let compared = |what: &str, at: &str| {
        format!("`==` can't compare {what}: a handle is used through its methods, not compared @ {at}")
    };
    let keyed = |key: &str, what: &str, at: &str| {
        format!(
            "`{key}` can't be a dict key or set item, because {what} is a handle, used through its methods, not a value to find again @ {at}"
        )
    };
    let shown = |what: &str, at: &str| format!("printing this would show {what}, which has no text @ {at}");
    assert_eq!(
        problems(program),
        [
            compared("a function", "add"),
            compared("a generator", "gen"),
            keyed("(int) -> int", "a function", "steps"),
            shown("a generator", "gen"),
            shown("a capability", "stdout"),
            shown("`Holder`, which holds a capability", "Holder(out=stdout, size=2)"),
            keyed("shared Box", "a `shared` value", "{total}"),
            compared("a channel's end", "jobs"),
            shown("a channel's end", "jobs"),
        ]
    );
    let fine = "
        from std.collections import Id, Table
        from std.crypto import Secret

        struct Box:
            n: int

        struct Item:
            name = 'rope'

        struct Named:
            out: Stdout
            name: str

            def str(self, ref out: StrWriter):
                out.write(self.name)

        def main(stdout: Stdout):
            shared total = Box(n=1)
            stdout.print(total)
            stdout.print(Named(out=stdout, name='kit'))
            mut items = Table[Item]()
            first = items.add(Item())
            stdout.print(first == first, len({first}))
            stdout.print(Secret.of('a') == Secret.of('a'))
    ";
    assert_eq!(problems(&fine.replace('\'', "\"")), Vec::<String>::new());
}

/// `ref` over a generator is a compile error: its items are made one at a time and aren't
/// anywhere to change (`docs/language.md`, Loops).
#[test]
fn ref_over_a_generator_is_refused() {
    let wanted = "`for ref` changes each item, so loop over something held in a mut name";
    refused(
        "def main(stdout: Stdout):\n    numbers = [1, 2, 3]\n    for ref doubled in (number * 2 for number in numbers):\n        doubled += 1\n    stdout.print(numbers)\n",
        wanted,
    );
    refused(
        "def counted(limit: int) -> Iterator[int]:\n    for at in range(limit):\n        yield at\n\n\
         def main(stdout: Stdout):\n    for ref value in counted(3):\n        value += 1\n    stdout.print(1)\n",
        wanted,
    );
}

/// Nothing waits inside a lock: a network call, or the end of a `with launch`, is refused there
/// as a channel receive or a sleep is (`docs/language.md`, `shared` and `lock`).
#[test]
fn a_network_call_or_a_launch_doesnt_wait_inside_a_lock() {
    refused(
        "from std.net import NetError\n\nstruct Cache:\n    body = \"\"\n\n\
         def main(stdout: Stdout, net: Net) fails NetError:\n    shared cache = Cache()\n    \
         lock cache as ref held:\n        held.body = net.get(\"http://127.0.0.1:1/\")?.text()\n    stdout.print(1)\n",
        "`Net.get` waits while `held` is locked",
    );
    refused(
        "from std.concurrent import Crashed\n\nstruct Count:\n    seen = 0\n\ndef work():\n    pass\n\n\
         def main(stdout: Stdout) fails Crashed:\n    shared count = Count()\n    lock count as ref held:\n        \
         with launch(() => work())?:\n            held.seen += 1\n    stdout.print(1)\n",
        "a `with launch` waits for its task where it ends, so not while `held` is locked",
    );
}

/// A plain value never becomes `shared` where it's given: a function taking a `shared` value is
/// given one made `shared` (`docs/language.md`, `shared` and `lock`).
#[test]
fn a_plain_value_isnt_given_where_a_shared_one_goes() {
    refused(
        "struct Count:\n    seen = 0\n\ndef bump(count: shared Count):\n    lock count as ref held:\n        held.seen += 1\n\n\
         def main(stdout: Stdout):\n    plain = Count()\n    bump(plain)\n    stdout.print(plain.seen)\n",
        "`count` should be a shared Count, but this is a Count",
    );
}

/// A `Secret`'s text never shows: not through `str()`, an f-string, or a log line
/// (`docs/language.md`, `SECURITY.md`).
#[test]
fn a_secret_isnt_shown_by_str_or_logged() {
    let program = "from std.crypto import Secret\nfrom std.log import Log\n\n\
                   def main(stdout: Stdout):\n    key = Secret.of(\"hunter\")\n    log = Log(out=stdout)\n    \
                   log.info(f\"{key}\")\n    log.info(\"key\", fields={\"key\": str(key)})\n";
    refused(program, "this f-string would show a secret");
    refused(program, "`str` of this would show a secret");
}

/// A function has no text, as the `Format` bound says, so printing one, putting it in an
/// f-string, or `str()` or `repr()` of it is refused, and so is a union that might hold one.
/// What it gives, called, shows, and so does the union once `is` says it isn't the function.
#[test]
fn a_function_isnt_shown_as_text() {
    let program = "
        def double(number: int) -> int:
            return number * 2

        def pick(flag: bool, add: (int) -> int) -> int | (int) -> int:
            if flag:
                return 3
            return add

        def main(stdout: Stdout):
            add: (int) -> int = (number) => number + 1
            stdout.print(add)
            stdout.print(f'{double}')
            stdout.print(str(add), repr(double))
            got = pick(False, add)
            stdout.print(got)
            stdout.print(add(1), f'{double(2)}')
            if got is int:
                stdout.print(got)
    ";
    assert_eq!(
        problems(program),
        [
            "printing this would show a function, which has no text @ add",
            "this f-string would show a function, which has no text @ double",
            "`str` of this would show a function, which has no text @ add",
            "`repr` of this would show a function, which has no text @ double",
            "printing this would show a function when `int | (int) -> int` holds one, and a function has no text @ got",
        ]
    );
}

/// `case` and the builtins' names are reserved: a local, a parameter or a constant can't take
/// one (`docs/language.md`, names).
#[test]
fn case_and_builtin_names_are_reserved_for_locals_parameters_and_constants() {
    refused(
        "def main(stdout: Stdout):\n    case = 3\n    stdout.print(case)\n",
        "`case` is a word `except` uses, so a local can't take its name",
    );
    refused(
        "def biggest(max: int, other: int) -> int:\n    return max if max > other else other\n\n\
         def main(stdout: Stdout):\n    stdout.print(biggest(3, other=2))\n",
        "`max` is a built-in function, so a local can't take its name",
    );
    refused(
        "len = 3\n\ndef main(stdout: Stdout):\n    stdout.print(len)\n",
        "`len` is a builtin's name, which a constant can't take",
    );
}

/// `std.html` and SQLite take templates, so text joined while the program runs is refused where
/// a page or a query goes (`SECURITY.md`).
#[test]
fn a_page_or_a_query_isnt_built_from_joined_text() {
    refused(
        "from std import html\n\ndef main(stdout: Stdout, args: Args):\n    name = \"x\" if len(args) > 0 else \"y\"\n    \
         stdout.print(html.render(\"<p>\" + name + \"</p>\"))\n",
        "`page` should be a Template",
    );
    refused(
        "from std import sqlite\nfrom std.sql import SqlError\n\n\
         def main(stdout: Stdout, fs: Fs, args: Args) fails SqlError:\n    name = \"x\" if len(args) > 0 else \"y\"\n    \
         with sqlite.open(fs, \":memory:\")? as db:\n        _ = db.execute(\"select \" + name)?\n    stdout.print(1)\n",
        "`query` should be a Template",
    );
}
