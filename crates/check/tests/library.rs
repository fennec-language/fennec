//! The standard library modules whose functions exist only once imported: `std.json`,
//! `std.toml` and `std.path`.

use crate::{check, helps, problems};

/// The problems in statements, in a `main` that can fail, after some imports.
fn with_imports(imports: &str, body: &str) -> Vec<String> {
    let body: String = crate::dedent(body).lines().map(|line| ["    ", line, "\n"].concat()).collect();
    problems(&format!("{imports}\ndef main(stdout: Stdout):\n{body}"))
}

#[test]
fn module_functions_need_importing() {
    let program = "
        stdout.print(loads('1')?)
    ";
    assert_eq!(with_imports("", program), ["`loads` doesn't exist @ loads"]);
    let program = "
        stdout.print(loads[int]('1')?)
    ";
    assert_eq!(with_imports("from std.json import loads", program), Vec::<String>::new());
}

/// The standard library's own helpers and constants are its own: a program reaches an exported
/// constant by importing it, as it does a function, and can't name what std keeps to itself, as
/// str.fen's `padding` or std.net's `MOST_ROUTE_PARAMETERS`. A program's own of either name is
/// its own, and std's code still means std's.
#[test]
fn std_keeps_its_own_helpers_and_constants() {
    let reached = "
        stdout.print(padding('x', count=2), MOST_ROUTE_PARAMETERS)
    "
    .replace('\'', "\"");
    assert_eq!(
        with_imports("", &reached),
        [
            "`padding` doesn't exist @ padding",
            "`MOST_ROUTE_PARAMETERS` doesn't exist @ MOST_ROUTE_PARAMETERS"
        ]
    );
    let imported = "
        stdout.print(INFINITY > 1.0, math.NAN.is_nan(), DIGITS)
    ";
    let imports = "from std import math\nfrom std.math import INFINITY\nfrom std.string import DIGITS";
    assert_eq!(with_imports(imports, imported), Vec::<String>::new());
    let own = "
        stdout.print(padding(2), MOST_ROUTE_PARAMETERS, 'ab'.ljust(4))
    "
    .replace('\'', "\"");
    let defined = "def padding(count: int) -> int:\n    return count\n\nMOST_ROUTE_PARAMETERS = 1\n";
    assert_eq!(with_imports(defined, &own), Vec::<String>::new());
}

/// Every top-level function and constant the standard library's own files have is out of a
/// program's reach by its bare name: what std keeps to itself is said to be private, and what a
/// module exports needs importing. Only what the language gives everywhere, like `failure_of`, is
/// there without an import.
/// A collection's own fields are private to `collections.fen`, so a program can't build one that
/// breaks what its methods count on, as `Heap(items=[3, 1, 2])` did, whose `pop` gave 3, or a
/// `Grid(width=3, height=3)` with no cells, nor change one under them. Each is built empty or by
/// its named constructors.
#[test]
fn a_collection_is_built_only_whole() {
    let imports = "from std.collections import Counter, Deque, Grid, Heap, PriorityQueue";
    let broken = "
        heap = Heap(items=[3, 1, 2])
        grid = Grid(width=3, height=3)
        deque = Deque(slots=[1], head=5, count=9)
        counter = Counter(counts={'a': -1})
        queue = PriorityQueue[str, int](pushed=-1)
        forged = Heap(_items=[3, 1, 2])
        stdout.print(len(heap), len(grid), len(deque), len(counter), len(queue), len(forged))
    "
    .replace('\'', "\"");
    assert_eq!(
        with_imports(imports, &broken),
        [
            "`Heap` has no field called `items` @ [3, 1, 2]",
            "`Grid` has no field called `width` @ 3",
            "`Grid` has no field called `height` @ 3",
            "`Deque` has no field called `slots` @ [1]",
            "`Deque` has no field called `head` @ 5",
            "`Deque` has no field called `count` @ 9",
            "`Counter` has no field called `counts` @ {\"a\": -1}",
            "`PriorityQueue` has no field called `pushed` @ -1",
            "`_items` is private to `Heap`'s file @ [3, 1, 2]",
        ]
    );
    let reached = "
        mut heap = Heap.of([3, 1, 2])
        heap.items = [9]
        stdout.print(heap.items, Grid.filled(width=2, height=2, value=0).width)
        stdout.print(heap._items)
    ";
    assert_eq!(
        with_imports(imports, reached),
        [
            "`Heap` has no field `items` @ heap.items",
            "`Heap` has no field `items` @ heap.items",
            "`Grid` has no field `width` @ Grid.filled(width=2, height=2, value=0).width",
            "`_items` is private to `Heap`'s file @ heap._items",
        ]
    );
    let whole = "
        mut heap = Heap.of([3, 1, 2])
        mut empty = Heap[int]()
        empty.push(4)
        grid = Grid.filled(width=3, height=2, value=0)
        stdout.print(heap.pop(), empty.pop(), grid.width(), grid.height())
        stdout.print(len(Deque.of([1])), len(Counter[str]()), len(PriorityQueue[str, int]()))
    ";
    assert_eq!(with_imports(imports, whole), Vec::<String>::new());
}

#[test]
fn no_name_std_keeps_is_reached_from_a_program() {
    let mut names = std::collections::BTreeSet::new();
    for (file, source) in fennec_syntax::prelude_files() {
        let module =
            fennec_syntax::parse_prelude(source).unwrap_or_else(|problem| panic!("{file}: {problem:?}"));
        for item in module.items {
            match item {
                fennec_syntax::Item::Function(def) => names.insert(def.name),
                fennec_syntax::Item::Const { name, .. } => names.insert(name),
                _ => false,
            };
        }
    }
    let everywhere = |name: &String| {
        fennec_check::provided_everywhere(name) || fennec_check::reserved_name(name) || name == "failure_of"
    };
    let names: Vec<String> =
        names.into_iter().filter(|name| !name.starts_with('_') && !everywhere(name)).collect();
    assert!(
        names.iter().any(|name| name == "padding")
            && names.iter().any(|name| name == "MOST_ROUTE_PARAMETERS")
    );
    let body: String = names.iter().flat_map(|name| ["    _ = ", name.as_str(), "\n"]).collect();
    let problems = crate::problems_as_written(&format!("def main():\n{body}"));
    let helps = helps(&format!("def main():\n{body}"));
    assert_eq!(problems.len(), names.len(), "{problems:#?}");
    for ((name, problem), help) in names.iter().zip(&problems).zip(&helps) {
        // `open` says first what Python's `open(path)` is in Fennec, and then how to import std's.
        assert!(problem.starts_with(&format!("`{name}` doesn't exist")), "{name}: {problem} / {help}");
    }
}

/// A std module's function is keyed `module.name`, and a core file's own `core.file.name`, which
/// a program's method or a function written inside another can spell: a type `path` with a method
/// `is_device`, or a function `path` with one inside it. Std's code would then call the program's,
/// so each is refused, naming it.
#[test]
fn no_method_or_inner_function_takes_a_name_std_has() {
    let said = |key: &str, rest: &str| format!("`{key}` is the standard library's own name, so {rest}");
    for (source, problem) in [
        (
            "struct path:\n    name: str\n\n    def is_device(name: str) -> bool:\n        return False\n",
            said("path.is_device", "a type called `path` can't have a method called `is_device`"),
        ),
        (
            "struct json:\n    name: str\n\n    def quoted(text: str) -> str:\n        return text\n",
            said("json.quoted", "a type called `json` can't have a method called `quoted`"),
        ),
        (
            "def path(name: str) -> bool:\n    def is_device(name: str) -> bool:\n        return False\n    return is_device(name)\n\n\
             def main(stdout: Stdout):\n    stdout.print(path(\"a\"))\n",
            said("path.is_device", "a function inside `path` can't be called `is_device`"),
        ),
        (
            "struct core:\n    name: str\n\n    def str(self, ref out: StrWriter):\n        \
             def padding(fill: str, count: int) -> str:\n            return fill\n        out.write(padding(\"x\", count=1))\n\n\
             def main(stdout: Stdout):\n    stdout.print(core(name=\"n\"))\n",
            said("core.str.padding", "a function inside `core.str` can't be called `padding`"),
        ),
    ] {
        let found = crate::problems_as_written(source);
        assert!(found.iter().any(|found| found.starts_with(&problem)), "{source}: {found:?}");
    }
    let apart = "from std.path import Path\n\nstruct path:\n    name: str\n\n    def shown(self) -> str:\n        return self.name\n\n\
        def main(stdout: Stdout):\n    stdout.print(path(name=\"p\").shown(), Path(\"a\"))\n";
    assert_eq!(crate::problems_as_written(apart), Vec::<String>::new());
}

#[test]
fn reading_gives_back_a_result_of_the_type_asked_for() {
    let program = "
        stdout.print(loads[int]('1') + 1)
        stdout.print(loads[dict[str, int]]('a = 1')? + 1)
        stdout.print(loads[int]('1') else 0)
    ";
    let unhandled = "this is the result of something that can fail @ loads[int]('1')".replace('\'', "\"");
    assert_eq!(
        with_imports("from std.json import loads", program),
        [unhandled.as_str(), "can't use `+` on a dict and an int @ loads[dict[str, int]](\"a = 1\")? + 1"]
    );
    assert_eq!(
        with_imports("from std.toml import loads", program),
        [
            unhandled.as_str(),
            "a TOML document is a table, so it's read as a dict or a struct, not an int @ int",
            "can't use `+` on a dict and an int @ loads[dict[str, int]](\"a = 1\")? + 1",
            "a TOML document is a table, so it's read as a dict or a struct, not an int @ int",
        ]
    );
}

#[test]
fn reading_needs_a_type_the_format_can_hold() {
    let program = "
        a = loads('1')
        b = loads[set[int]]('[1]')
        c = loads[dict[int, str]]('{}')
        d = loads[Id[Player]]('1')
        e = loads[Player]('{}')
        f = loads[3]('1')
    ";
    let declarations = "from std.json import loads\nfrom std.collections import Id\n\nstruct Player:\n    name: str\n    friends: list[Player]\n";
    assert_eq!(
        with_imports(declarations, program),
        [
            "`json.loads` needs the type to read @ loads('1')".replace('\'', "\"").as_str(),
            "JSON can't hold a set @ set[int]",
            "write the type to read in brackets, like `json.loads[Settings]` @ 3",
        ]
    );
}

#[test]
fn a_field_the_format_cant_hold_is_named() {
    let program = "
        a = dumps(Hooks(name='a'))
        b = loads[Player]('{}')
        shared account = Account()
        c = dumps(account)
    ";
    let declarations = "from std.json import dumps, loads\n\nstruct Hooks:\n    name: str\n    \
                        tags = set[str]()\n\nstruct Account:\n    total = 0\n\nstruct Player:\n    \
                        name: str\n    account: shared Account\n";
    assert_eq!(
        with_imports(declarations, program),
        [
            "JSON can't hold `Hooks.tags`, which is a set @ dumps(Hooks(name=\"a\"))",
            "JSON can't hold `Player.account`, which is a `shared Account` @ Player",
            "JSON can't hold a `shared Account` @ dumps(account)",
        ]
    );
}

/// A sized integer saves as the number it is, and loads back when it fits (#2926). A `u64` saves
/// past the largest `int` too, which TOML's integers can't hold, so TOML refuses one.
#[test]
fn a_sized_integer_is_saved_and_toml_refuses_a_u64() {
    let program = "
        a = json.dumps(Pixel(red=1, tiny=-2, many=3))
        b = json.loads[Pixel]('{}')
        c = json.dumps(Counter(total=1))
        d = toml.dumps(Pixel(red=1, tiny=-2, many=3))
        e = toml.dumps(Counter(total=1))
    ";
    let declarations = "from std import json, toml\n\nstruct Pixel:\n    red: u8\n    tiny: i8\n    \
                        many: u32\n\nstruct Counter:\n    total: u64\n";
    assert_eq!(
        with_imports(declarations, program),
        ["TOML can't hold `Counter.total`, which is a u64 @ toml.dumps(Counter(total=1))"]
    );
}

/// A tuple saves as an array of its items, but one of one item, or one holding a union, can't be
/// saved yet: JSON and TOML refuse it, as `std.pack` does, alone, in a field or a list, and for a
/// load. A tuple of plain items saves, and so does a union in a struct's field, as the help says.
#[test]
fn a_tuple_of_one_item_or_holding_a_union_isnt_saved_yet() {
    let program = "
        one = (1,)
        a = json.dumps(one)
        b = json.dumps(Box(one=one))
        c = toml.dumps(Pair(both=(1, pick(True))))
        d = json.dumps([(1, pick(False))])
        e = json.loads[(int,)]('[1]')
        f = json.dumps((1, 'two'))
        g = json.dumps(Kept(first=1, second=pick(True)))
    ";
    let declarations = "from std import json, toml\n\nstruct Box:\n    one: (int,)\n\n\
                        struct Pair:\n    both: (int, int | str)\n\nstruct Kept:\n    first: int\n    \
                        second: int | str\n\ndef pick(flag: bool) -> int | str:\n    if flag:\n        \
                        return 1\n    return 'a'\n";
    assert_eq!(
        with_imports(declarations, program),
        [
            "JSON can't hold a tuple of one item @ json.dumps(one)",
            "JSON can't hold `Box.one`, which is a tuple of one item @ json.dumps(Box(one=one))",
            "TOML can't hold `Pair.both`, which is a tuple holding a union @ toml.dumps(Pair(both=(1, pick(True))))",
            "JSON can't hold a tuple holding a union @ json.dumps([(1, pick(False))])",
            "JSON can't hold a tuple of one item @ (int,)",
        ]
    );
}

/// An optional of an optional, which forms through generics, can't be saved: `null` can't tell
/// `None` from an optional holding `None`. That's so as a value and as a field.
#[test]
fn an_optional_of_an_optional_cant_be_saved() {
    let declarations = "from std.json import dumps\n\nstruct Kept[T]:\n    held: T?\n";
    let program = "
        mut numbers: list[int?] = [1, None]
        a = dumps(numbers.pop())
        b = dumps(Kept[int?](held=numbers.pop()))
    ";
    assert_eq!(
        with_imports(declarations, program),
        [
            "JSON can't hold an optional of an optional @ dumps(numbers.pop())",
            "JSON can't hold `Kept.held`, which is an optional of an optional @ dumps(Kept[int?](held=numbers.pop()))",
        ]
    );
}

/// A type parameter bounded by `Serializable` is written as JSON in the generic body, and one
/// bounded by `Deserializable` read, as is a list of one: each call's own type is checked against the
/// format where the call is, a call made with the caller's own type parameter at the caller's calls.
/// One with no bound, or with the other bound, could be anything.
#[test]
fn a_type_parameter_bounded_to_be_saved_is_written_and_read() {
    let declared = "from std import json\n\nstruct Account:\n    name: str\n\n\
        def answer[T: Serializable](status: int, value: T) -> str:\n    return f\"{status} {json.dumps(value)}\"\n\n";
    let fine = "def many[T: Serializable](values: list[T]) -> str:\n    return json.dumps(values)\n\n\
        def back[T: Deserializable](text: str) -> T fails ParseError:\n    return json.loads[T](text)?\n\n\
        def main(stdout: Stdout) fails ParseError:\n    stdout.print(answer(201, value=Account(name=\"ash\")), many([1]))\n    \
        account = back[Account](\"{}\")?\n    stdout.print(account.name)\n    return\n";
    assert_eq!(problems(&format!("{declared}{fine}")), Vec::<String>::new());
    let refused = "def anything[T](value: T) -> str:\n    return json.dumps(value)\n\n\
        def other_way[T: Deserializable](value: T) -> str:\n    return json.dumps(value)\n\n\
        def read_any[T](text: str) -> T fails ParseError:\n    return json.loads[T](text)?\n\n\
        def passes[U: Serializable](value: U) -> str:\n    return answer(1, value=value)\n\n\
        def main(stdout: Stdout):\n    stdout.print(answer(200, value=set[int]()), passes(set[str]()))\n    return\n";
    assert_eq!(
        problems(&format!("{declared}{refused}")),
        [
            "JSON can't hold a T @ json.dumps(value)",
            "JSON can't hold a T @ json.dumps(value)",
            "JSON can't hold a T @ T",
            "JSON can't hold a set @ answer(200, value=set[int]())",
            "JSON can't hold a set @ passes(set[str]())",
        ]
    );
}

/// A page is made only by `html.render`, so neither it nor a field holding one is ever loaded,
/// which would make one from text it never saw.
#[test]
fn a_page_is_never_loaded() {
    let program = "
        a = loads[Html]('{}')
        b = loads[Article]('{}')
    ";
    let declarations =
        "from std.json import loads\nfrom std.html import Html\n\nstruct Article:\n    body: Html\n";
    assert_eq!(
        with_imports(declarations, program),
        ["JSON can't hold an `Html` @ Html", "JSON can't hold `Article.body`, which is an `Html` @ Article",]
    );
}

/// A capability is handed down from `main`, never made: loading one from text would make one nobody
/// handed over. Neither one nor anything holding one is saved or loaded, by JSON, TOML or pack, as a
/// `Secret` isn't.
#[test]
fn a_capability_is_never_saved_or_loaded() {
    let program = "
        a = json.loads[Fs]('{}')
        b = json.loads[Holder]('{}')
        c = toml.loads[Outputs]('')
        d = pack.loads[Reaches](bytes([]))
        e = json.dumps(stdout)
    ";
    let declarations = "from std import json, pack, toml\n\n\
                        struct Holder:\n    files: Fs\n\n\
                        struct Outputs:\n    out: list[Stdout]\n\n\
                        struct Reaches:\n    net: Net?\n";
    assert_eq!(
        with_imports(declarations, program),
        [
            "JSON can't hold an `Fs` @ Fs",
            "JSON can't hold `Holder.files`, which is an `Fs` @ Holder",
            "TOML can't hold `Outputs.out`, which is a `Stdout` @ Outputs",
            "`Reaches` isn't a `Deserializable`: `Reaches.net` is a `Net`, which can't be saved @ pack.loads[Reaches](bytes([]))",
            "JSON can't hold a `Stdout` @ json.dumps(stdout)",
        ]
    );
}

/// A standard library type that keeps what it holds to itself, and has no way to save it, is refused
/// by the check, in a field too, as `pack` refused it. JSON passed it and the build then stopped. A
/// `Packed`, which saves as its lists, is looked inside, as other collections are.
#[test]
fn a_library_type_with_no_saved_form_isnt_saved() {
    let program = "
        a = json.dumps(Heap.of([3, 1]))
        b = json.loads[Heap[int]]('[3, 1]')
        c = toml.dumps(Kept(Tree[str]()))
        d = json.dumps(Packed.of([[1], [2, 3]]))
        e = json.dumps(Packed.of([[{1}]]))
        f = pack.dumps(Game({(1, 2): 'gold'}, Heap.of([7])))
        g = pack.dumps(Odd([], []))
    ";
    let declarations = "from std import json, pack, toml\nfrom std.collections import Heap, Packed, Tree\n\
\n\
                        struct Kept:\n    names: Tree[str]\n\n\
                        struct Game:\n    loot: dict[(int, int), str]\n    dice: Heap[int]\n\n\
                        struct Odd:\n    pairs: list[(int, str)]\n    either: list[(int | str, int)]\n\n\
                        def rows[T](lists: list[list[T]]) -> str:\n    return json.dumps(Packed.of(lists))\n";
    assert_eq!(
        with_imports(declarations, program),
        [
            "JSON can't hold a T @ json.dumps(Packed.of(lists))",
            "JSON can't hold a `Heap`, not saved by the standard library yet @ json.dumps(Heap.of([3, 1]))",
            "JSON can't hold a `Heap`, not saved by the standard library yet @ Heap[int]",
            "TOML can't hold `Kept.names`, which is a `Tree`, not saved by the standard library yet @ toml.dumps(Kept(Tree[str]()))",
            "JSON can't hold a set @ json.dumps(Packed.of([[{1}]]))",
            "`Game` isn't a `Serializable`: `Game.dice` is a standard library `Heap`, which can't be saved @ pack.dumps(Game({(1, 2): \"gold\"}, Heap.of([7])))",
            "`Odd` isn't a `Serializable`: `Odd.either` is a tuple holding a union, which can't be saved @ pack.dumps(Odd([], []))",
        ]
    );
}

/// What the runtime keeps open for this run, a file, a channel's end, a database, is never saved or
/// loaded, nor anything holding one, through a field, a collection or a generic struct: std marks
/// each such field `@handle`, and the checker carries it to whatever holds it. Before, loading a
/// `File` from `{"_handle": 1}` checked, and only native code refused it, as not built yet.
#[test]
fn what_holds_a_handle_is_never_saved_or_loaded() {
    let program = "
        a = json.loads[File]('{}')
        b = json.loads[Feed[int]]('{}')
        c = toml.loads[Kept]('')
        d = pack.loads[Pooled](bytes([]))
    ";
    let declarations = "from std import json, pack, toml\nfrom std.concurrent import Borrowed, Sender\n\
                        from std.fs import File\nfrom std.sqlite import Database\n\n\
                        struct Feed[T]:\n    out: Sender[T]\n\n\
                        struct Kept:\n    open: list[Database]\n\n\
                        struct Pooled:\n    lent: Borrowed[int]?\n\n\
                        def shown(files: list[File]) -> str:\n    return json.dumps(files)\n";
    let held = "kept open by the runtime for this run";
    assert_eq!(
        with_imports(declarations, program),
        [
            format!("JSON can't hold a `File`, {held} @ json.dumps(files)"),
            format!("JSON can't hold a `File`, {held} @ File"),
            format!("JSON can't hold `Feed.out`, which is a `Sender`, {held} @ Feed[int]"),
            format!("TOML can't hold `Kept.open`, which is a `Database`, {held} @ Kept"),
            format!(
                "`Pooled` isn't a `Deserializable`: `Pooled.lent` is a `Borrowed`, {held}, which can't be saved @ \
                 pack.loads[Pooled](bytes([]))"
            ),
        ]
    );
    // Std's own types that hold one, unmarked themselves, hold it in a private field with no
    // default, which a load can't give a value: a pool its channel's end, Postgres's database its
    // connection. So they're refused for that, before what the field holds is looked at.
    let nested = "
        a = json.loads[Pool[int]]('{}')
        b = json.loads[PgDatabase]('{}')
    ";
    let imports =
        "from std import json\nfrom std.concurrent import Pool\nfrom std.postgres import PgDatabase\n";
    assert_eq!(
        with_imports(imports, nested),
        [
            "JSON can't hold `Pool`, whose `_notes` is private, with no default for a load to give it @ Pool[int]",
            "JSON can't hold `PgDatabase`, whose `_conn` is private, with no default for a load to give it @ \
             PgDatabase",
        ]
    );
    // A program's own field can't be marked: it's an annotation that doesn't exist there.
    let marked = "struct Ticket:\n    @handle\n    _number: int\n";
    let said = problems(marked);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("there's no annotation called `@handle`"), "{said:?}");
}

/// A database URL written in the source can't hold its password, which would be in a plain `str`
/// and in the source too. Without one, or as a `Secret`, it's fine.
#[test]
fn a_database_url_written_with_its_password_is_refused() {
    let program = "
        a = postgres.settings('postgres://ann:pw@db/shop')
        b = settings(url='postgres://ann:pw@db/shop')
        c = postgres.settings('postgres://ann@db/shop')
        d = postgres.settings(Secret.of('postgres://ann:pw@db/shop'))
    ";
    let imports =
        "from std import postgres\nfrom std.crypto import Secret\nfrom std.postgres import settings\n";
    let refused = "this database URL has its password written in the source @ \"postgres://ann:pw@db/shop\"";
    assert_eq!(with_imports(imports, program), [refused, refused]);
}

/// A plain struct reads through a Postgres query with only `std.postgres` imported, as it does
/// through `std.sqlite`'s: importing either turns on the saving and loading generated for it.
#[test]
fn a_struct_reads_through_a_postgres_query_with_nothing_else_imported() {
    let source = "
        from std import postgres
        from std.crypto import Secret

        struct Entry:
            path: str
            size: int

        def main(net: Net, entropy: Entropy, stdout: Stdout):
            url = Secret.of(\"postgres://ann:pw@db/shop\")
            with postgres.connect(net, entropy, url)? as db:
                with db.transaction()? as tx:
                    rows = tx.query[Entry](t\"select path, size from entries\")?
                    stdout.print(len(rows))
    ";
    assert_eq!(problems(&crate::dedent(source)), Vec::<String>::new());
}

/// Every case of every enum and error in the standard library is capitalized, as language.md says
/// a case is, so an option reads like any other case: `extra=.Ignore`, `names=.CamelCase`.
#[test]
fn std_cases_are_capitalized() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../syntax/src/stdlib");
    let mut lower = Vec::new();
    let mut read = 0;
    for entry in std::fs::read_dir(&folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "fen") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let module = fennec_syntax::parse_prelude(&source).unwrap();
        read += 1;
        for item in &module.items {
            if let fennec_syntax::Item::Enum(def) | fennec_syntax::Item::Error(def) = item {
                for case in &def.cases {
                    if !case.name.starts_with(|first: char| first.is_ascii_uppercase()) {
                        lower.push(format!("{}.{}", def.name, case.name));
                    }
                }
            }
        }
    }
    assert!(read > 20, "the standard library's files weren't found in {}", folder.display());
    assert_eq!(lower, Vec::<String>::new());
}

#[test]
fn json_and_toml_are_called_the_right_way() {
    let program = "
        a = loads[int](1)
        b = dumps()
        c = dumps([1], indent='2')
        d = dumps([1], width=2)
        e = dumps({1, 2})
        f = dumps([1], indent=2)
    ";
    assert_eq!(
        with_imports("from std.json import loads, dumps", program),
        [
            "the text to read should be a str, but this is an int @ 1",
            "`json.dumps` takes 1 argument, but this gives it 0 @ dumps()",
            "`indent` should be an int, but this is a str @ \"2\"",
            "`json.dumps` has no parameter called `width` @ 2",
            "JSON can't hold a set @ dumps({1, 2})",
        ]
    );
    let program = "
        a = dumps(1)
        b = dumps({'a': 1}, indent=2)
        c = dumps({'a': 1})
        d = dumps({'a': [None, 1]})
    ";
    assert_eq!(
        with_imports("from std.toml import dumps", program),
        [
            "a TOML document is a table, so `toml.dumps` needs a dict or a struct, not an int @ 1",
            "`toml.dumps` has no parameter called `indent` @ 2",
            "TOML has no None, so it can write one only as a field's value @ dumps({\"a\": [None, 1]})",
        ]
    );
}

#[test]
fn paths_have_their_methods() {
    let program = "
        p = Path('saves') / 'slot1.json'
        stdout.print(p.name() + 1, p.parent().text, p.extension(), p.stem(), p.normalize())
        stdout.print(p.join(1), Path(1), p.size())
    ";
    assert_eq!(
        with_imports("from std.path import Path", program),
        [
            "can't use `+` on a str and an int @ p.name() + 1",
            "`part` should be a str, but this is an int @ 1",
            "`text` should be a str, but this is an int @ 1",
            "`Path` has no method `size` @ p.size()",
        ]
    );
}

/// `math.atan2` and `math.hypot` take two numbers of one size: a number written out beside an `f32`
/// is one, and an `f32` with a `float` is refused, as `+` refuses them.
#[test]
fn the_angle_to_a_point_takes_two_numbers_of_one_size() {
    let program = "
        half: f32 = 0.5
        whole = 0.5
        angle: f32 = math.atan2(half, 1.0) + math.hypot(2, half) + math.tan(half)
        other: float = math.atan2(whole, 2) + math.hypot(1, 2) + math.log2(8)
        tile: int = math.floor(half) + math.ceil(half) + round(half)
        stdout.print(angle, other, tile, math.atan2(half, whole))
        stdout.print(math.atan2(tile, half), math.hypot('a', whole), math.atan2(u8(1), whole))
    ";
    assert_eq!(
        with_imports("from std import math", program),
        [
            "`math.atan2` takes two numbers of one size, not an f32 and a float @ math.atan2(half, whole)",
            "`math.atan2` takes two numbers of one size, not an f32 and an int @ math.atan2(tile, half)",
            "`math.hypot` takes a number, but this is a str @ math.hypot(\"a\", whole)",
            "`math.atan2` takes a float or an int, but this is a u8 @ math.atan2(u8(1), whole)",
        ]
    );
}

#[test]
fn modules_are_imported_whole() {
    let program = "
        stdout.print(json.dumps(json.loads[int]('1')?), toml.dumps({'a': 1}), path.Path('a').name())
        stdout.print(math.sqrt(2.0) + math.PI)
    ";
    let imports = "from std import json, toml, path, math";
    assert_eq!(with_imports(imports, program), Vec::<String>::new());
    let program = "
        stdout.print(json.parse('1'), json, json.dumps(1) + 1, path.Path(1))
    ";
    assert_eq!(
        with_imports("from std import json, path", program),
        [
            "`std.json` has nothing called `parse` @ json.parse",
            "`json` is a module, so use one of its names, like `json.loads` @ json",
            "can't use `+` on a str and an int @ json.dumps(1) + 1",
            "`text` should be a str, but this is an int @ 1",
        ]
    );
}

#[test]
fn imports_bind_names_the_way_python_does() {
    // `import std.json` binds `std`; `from std import toml` binds `toml`.
    let program = "stdout.print(std.json.dumps(1), toml.dumps({'a': 1}), loads[int]('2')?)";
    let imports = "import std.json\nfrom std import toml\nfrom std.json import loads";
    assert_eq!(with_imports(imports, program), Vec::<String>::new());
    let program = "stdout.print(json.dumps(1), std.toml.dumps(1), std.json, std)";
    assert_eq!(
        with_imports("import std.json", program),
        [
            "`json` doesn't exist @ json",
            "`std.toml` isn't imported here @ std.toml",
            "`std.json` is a module, so use one of its names, like `std.json.loads` @ std.json",
            "`std.json` is a module, so use one of its names, like `std.json.loads` @ std",
        ]
    );
}

#[test]
fn imports_name_modules_and_names_that_exist() {
    let main = "stdout.print(1)";
    assert_eq!(with_imports("import std", main), ["import a module from std, not std itself @ import std"]);
    assert_eq!(
        with_imports("from std import jsn", main),
        ["there's no module called `std.jsn` @ from std import jsn"]
    );
    assert_eq!(
        with_imports("from std.json import parse", main),
        ["`std.json` has nothing called `parse` @ from std.json import parse"]
    );
}

/// A name looked for in the wrong module is said with where it is.
#[test]
fn an_import_from_the_wrong_module_says_the_right_one() {
    let help = |import: &str| helps(&format!("{import}\ndef main(stdout: Stdout):\n    stdout.print(1)\n"));
    assert_eq!(
        help("from std.fs import IoError"),
        ["`IoError` is there without an import: use it as it is, and leave it out here"]
    );
    assert_eq!(
        help("from std.collections import Channel"),
        ["it's in `std.concurrent`: write `from std.concurrent import Channel`"]
    );
    // Built in, though the standard library's own code reaches one through `std.intrinsics`.
    for built_in in ["launch", "parallel"] {
        assert_eq!(
            help(&format!("from std.concurrent import {built_in}")),
            [format!("`{built_in}` is there without an import: use it as it is, and leave it out here")]
        );
    }
    // A function by that name elsewhere does something else, so what's here is said first.
    assert_eq!(
        help("from std.json import quote"),
        [
            "`std.json` provides loads, dumps, ParseError, JsonNames, JsonExtra, dump, load, and `quote` is in `std.url`"
        ]
    );
}

/// One unknown module among several on an import line is the one problem: the others are
/// imported, and the unknown name isn't reported again where it's used. A name a letter or two
/// off a module's is taken to mean it.
#[test]
fn an_unknown_module_in_an_import_is_reported_once() {
    let main = "stdout.print(json.dumps(1), compres.gzip('x'), json.dumps(2), time.Duration(nanos=1))";
    assert_eq!(
        with_imports("from std import compres, json, time", main),
        ["there's no module called `std.compres` @ from std import compres, json, time"]
    );
    assert_eq!(
        helps(
            "from std import compres, json\n\ndef main(stdout: Stdout):\n    stdout.print(json.dumps(1))\n"
        ),
        ["did you mean `std.compress`?"]
    );
}

/// A module people know from elsewhere is answered with where what it does is, not with every
/// module there is or one that's spelled a little like it: `std.http` was told `std.html`.
#[test]
fn a_module_from_elsewhere_says_where_it_is_here() {
    let help = |import: &str| {
        let said = helps(&format!("{import}\ndef main(stdout: Stdout):\n    stdout.print(1)\n"));
        assert_eq!(said.len(), 1, "{import}: {said:?}");
        said.concat()
    };
    for (import, start) in [
        ("from std import http", "Fennec reaches the network through what `main` is given"),
        ("from std import threading", "tasks are built in"),
        ("from std import logging", "`Log` is in `std.log`"),
        ("from std import argparse", "`Cli` is in `std.cli`"),
        ("from std import hashlib", "`sha256`, `hmac_sha256` and `blake3` are in `std.crypto`"),
        ("from std import regex", "`std.re` matches patterns"),
        ("from std import sys", "Fennec reaches the system through what `main` is given"),
        ("from std import sqlit", "did you mean `std.sqlite`?"),
    ] {
        assert!(help(import).starts_with(start), "{import}: {}", help(import));
    }
}

/// What a module from elsewhere is answered with is there, under the names it's given.
#[test]
fn what_a_module_from_elsewhere_is_answered_with_is_there() {
    let program = r#"
        from std import crypto, pack, re, sqlite, toml
        from std.cli import Cli
        from std.collections import Deque, Heap, PriorityQueue
        from std.compress import gunzip, gzip, unzlib, zlib
        from std.concurrent import channel
        from std.crypto import blake3, hmac_sha256, sha256
        from std.log import Log
        from std.string import dedent, fill, indent, wrap
        from std.time import Time

        struct Player:
            name: str

        interface Named:
            def name(self) -> str

        def read(pages: list[str]):
            for page in parallel(pages):
                _ = len(page)

        def kept(data: bytes, text: str) -> Player fails ParseError:
            _ = toml.loads[Player](text)?
            return pack.loads[Player](data)?

        test "adds up":
            assert 1 + 1 == 2

        def main(stdout: Stdout, net: Net, signals: Signals, fs: Fs, env: Env, args: Args, process: Process):
            log = Log(out=stdout)
            log.info("saved")
            read(["a"])
            page = net.get("https://example.com")?
            stdout.print(page.status, signals.stopping(), pack.dumps(Player("Ash")))
    "#;
    let unused = |said: &String| said.contains("never used") || said.contains("isn't used");
    let said: Vec<String> = problems(program).into_iter().filter(|said| !unused(said)).collect();
    assert_eq!(said, Vec::<String>::new());
}

#[test]
fn as_binds_an_import_under_another_name() {
    let program = "stdout.print(read_json[int]('1')?, read_toml[dict[str, int]]('a = 1')?, j.dumps(1), t.dumps({'a': 1}))";
    let imports = "from std.json import loads as read_json\nfrom std.toml import loads as read_toml\nimport std.json as j\nfrom std import toml as t";
    assert_eq!(with_imports(imports, program), Vec::<String>::new());
    let program = "stdout.print(loads, json.dumps(1), std.json.dumps(1))";
    assert_eq!(
        with_imports("from std.json import loads as read\nimport std.json as j", program),
        ["`loads` doesn't exist @ loads", "`json` doesn't exist @ json", "`std` doesn't exist @ std",]
    );
    assert_eq!(
        with_imports("from std.collections import Deque as Queue", "stdout.print(1)"),
        [
            "`as` can't rename a type from the standard library yet, like `Deque` @ from std.collections import Deque as Queue"
        ]
    );
}

#[test]
fn a_module_the_library_imports_isnt_a_name_in_programs() {
    // `std.math` imports `math` for itself, which a program doesn't see.
    let text = "def main(stdout: Stdout):\n    stdout.print(math.sqrt(4.0))\n";
    assert_eq!(problems(text), ["`math` doesn't exist @ math"]);
}

/// A program about to be lowered is checked as far as it reaches, and also through what
/// lowering calls where the program names nothing: a type's own `str` when it's printed, and
/// `StrWriter`'s methods, which that `str` is given.
#[test]
fn a_program_to_emit_is_checked_through_what_lowering_calls() {
    let source = "from std.collections import Deque\n\n\
        def main(stdout: Stdout):\n    queue = Deque.of([1, 2])\n    stdout.print(f\"{queue}\")\n";
    let mut module = fennec_syntax::parse(source).unwrap();
    fennec_check::check_to_run(&mut module).unwrap();
    let signatures = fennec_check::check_to_emit(&module).unwrap();
    for implicit in ["Deque.str", "StrWriter.text"] {
        assert!(signatures.get(implicit).is_some(), "{implicit} isn't checked");
    }
    // What nothing reaches, and lowering never calls on its own, isn't.
    assert!(signatures.get("Deque.appendleft").is_none());
}

/// A name whose type is known only further down has the function around it checked twice. What a
/// function written inside that one found for it the first time isn't kept: `items` had two types,
/// and a dev run's check said another than a build's.
#[test]
fn a_nested_functions_name_has_the_type_its_last_check_gave() {
    let source = "def main(stdout: Stdout):\n    def inner():\n        mut items = []\n        \
        for turn in range(2):\n            stdout.print(f\"{items}\")\n            items.append(turn)\n    inner()\n";
    let mut module = fennec_syntax::parse(source).unwrap();
    let signatures = fennec_check::check_to_run(&mut module).unwrap();
    let found = signatures.local("main.inner", "items");
    assert_eq!(found, Some(&fennec_check::Type::List(Box::new(fennec_check::Type::Int))));
}

/// A function written in a field's default is checked once. When it called one still being worked
/// out, what its names hold was forgotten and never found again, and a dev build's own check of
/// the build stopped it.
#[test]
fn a_function_in_a_default_keeps_what_its_names_hold() {
    let source = "
        from std.concurrent import Crashed, PoolError, pool

        error Refused:
            why: str

        struct Link:
            number: int

            def reset(self) -> bool: return True

            def close(self): pass

        def refused() -> Link fails Refused:
            return Refusing(1).run()?

        def lent(size: int) fails PoolError | Crashed:
            Lending(1).run(size)?

        struct Lending:
            n: int
            run = match 1:
                case 1:
                    def inside(size: int) fails PoolError | Crashed:
                        with pool[Link, Refused](open=() => refused()?, size=size)? as _: pass
                    inside
                case _: lent

        struct Refusing:
            n: int
            run = match 1:
                case 1:
                    def failing() -> Link fails Refused: fail Refused(why='away')
                    failing
                case _: refused
    ";
    let checked = check(source).unwrap();
    assert_eq!(checked.local(".inside", "size"), Some(&fennec_check::Type::Int));
}

/// A program a source is written into, like `with launch(...)`, is checked again after it's
/// written in over just what it reaches, as the first round checked it, not all of the library.
#[test]
fn a_program_checked_again_after_a_launch_is_written_in_reaches_no_more_of_the_library() {
    let source = "from std.collections import Deque\nfrom std.concurrent import Crashed\n\n\
        def tick(stdout: Stdout):\n    stdout.print(\"tick\")\n\n\
        def main(stdout: Stdout) fails Crashed:\n    mut queue = Deque.of([1, 2])\n    stdout.print(queue.popleft())\n    \
        with launch(() => tick(stdout))?:\n        stdout.print(\"ticking\")\n";
    let mut module = fennec_syntax::parse(source).unwrap();
    let signatures = fennec_check::check_to_run(&mut module).unwrap();
    assert!(signatures.get("intrinsics.launch").is_some(), "launch isn't written in");
    assert!(signatures.get("Deque.popleft").is_some());
    assert!(
        signatures.get("Deque.appendleft").is_none(),
        "the round after launch checked all of the library"
    );
}

/// `std.concurrent`'s channels check, and `with channel[Job](size=4) as jobs:`, a generic source,
/// is written in where it's used with `Job` for its `T`, so what runs is the source's own body. A
/// `Channel` is only made that way: its constructor's private.
/// A leading-dot case whose name more than one enum has is written in with its enum's name, which
/// the program needn't have imported: `.Error` for a `LogLevel`, beside an enum of the program's
/// own with an `Error` case, still checks once resolved, as a build checks it again.
#[test]
fn a_case_two_enums_share_is_named_by_an_enum_the_program_never_imported() {
    let source = "from std import log\n\nenum Mood:\n    Fine\n    Error\n\n\
        def main(stdout: Stdout):\n    lines = log.Log(out=stdout, level=.Debug)\n    \
        stdout.print(lines.enabled(.Error))\n    mood: Mood = .Error\n    stdout.print(mood)\n";
    let mut module = fennec_syntax::parse(source).unwrap();
    fennec_check::check_and_resolve(&mut module).unwrap();
    assert_eq!(fennec_check::check_to_emit(&module).err(), None);
}

/// The same where nothing says the case's type: the enum is the one the program can name, which what
/// it's resolved to has to say, as an enum it never imported is there too.
#[test]
fn a_case_with_no_type_expected_is_named_by_the_enum_the_program_sees() {
    let source = "from std import log\n\nenum Mood:\n    Fine\n    Error\n    Told(why: str)\n\n\
        struct Held[T]:\n    value: T\n\nFEELS = .Error\nKEPT = Held(.Error)\n\n\
        def main(stdout: Stdout):\n    lines = log.Log(out=stdout, level=.Debug)\n    \
        stdout.print(lines.enabled(.Error), FEELS, KEPT)\n    held = Held(.Error)\n    many = [.Error, .Told(\"a\")]\n    \
        stdout.print(held, many)\n";
    let mut module = fennec_syntax::parse(source).unwrap();
    fennec_check::check_and_resolve(&mut module).unwrap();
    assert_eq!(fennec_check::check_to_emit(&module).err(), None);
}

/// A field or a parameter whose default is a case more than one enum has says its type, as the dot
/// doesn't. Resolved, the case has its enum's name written in, and the build then said the type
/// wasn't needed.
#[test]
fn a_default_case_two_enums_share_still_checks_once_resolved() {
    let source = "enum Light:\n    On\n    Off\n\nenum Door:\n    Off\n    Shut\n\n\
        struct Room:\n    light: Light = .Off\n    door: Door = .Off\n\n\
        def main(stdout: Stdout):\n    stdout.print(Room())\n";
    let mut module = fennec_syntax::parse(source).unwrap();
    fennec_check::check_and_resolve(&mut module).unwrap();
    assert_eq!(fennec_check::check_to_emit(&module).err(), None);
}

#[test]
fn a_channel_opens_through_its_generic_source() {
    let source = "from std.concurrent import Closed, Inbox, Sender, TimedOut, channel\n\n\
        enum Job:\n    Build(name: str)\n    Stop\n\n\
        def drain(inbox: Inbox[Job]) -> int:\n    mut count = 0\n    for job in inbox:\n        match job:\n            \
        case .Build(name):\n                count += len(name)\n            case .Stop:\n                return count\n    return count\n\n\
        def main(stdout: Stdout) fails Closed | TimedOut:\n    with channel[Job](size=4) as jobs:\n        \
        sender: Sender[Job] = jobs.sender()\n        sender.send(.Build(name=\"core\"))?\n        jobs.send_within(.Stop, 1s)?\n        \
        stdout.print(drain(jobs.inbox()))\n";
    let mut module = fennec_syntax::parse(source).unwrap();
    fennec_check::check_and_resolve(&mut module).unwrap();
    // What's written in checks as it stands, as a build checks it again once trimmed.
    assert_eq!(fennec_check::check(&module).err(), None);
    let mut made = Vec::new();
    fennec_syntax::visit::exprs_mut(&mut module, &mut |expr| {
        if let fennec_syntax::ExprKind::Name(name) = &expr.kind
            && name.contains("channel_")
        {
            made.push(name.clone());
        }
    });
    for written in ["channel_new", "channel_close", "channel_free"] {
        assert!(made.iter().any(|name| name.ends_with(written)), "{made:?}");
    }
    assert_eq!(
        problems(
            "from std.concurrent import channel\n\ndef main():\n    with channel[int, str](size=1) as jobs:\n        pass\n"
        ),
        ["`channel` takes 1 type in brackets, but this gives 2 @ channel[int, str](size=1)"]
    );
    let made = problems(
        "from std.concurrent import Channel\n\ndef main():\n    jobs = Channel[int](_channel=1)\n    _ = jobs\n",
    );
    assert_eq!(made.len(), 1, "{made:?}");
    assert!(made[0].contains("`_channel`"), "{made:?}");
}

/// A channel of functions is written in as a channel of anything else is: its type in brackets is
/// spelled as brackets read one, `->[int, int]` for `(int) -> int`. It couldn't be, and checking
/// went round writing in nothing until it gave up, saying the program kept changing.
#[test]
fn a_channel_of_functions_is_written_in() {
    let source = "from std.concurrent import Closed, channel\n\n\
        def main(stdout: Stdout) fails Closed:\n    with channel[(int) -> int](size=1) as jobs:\n        \
        add: (int) -> int = (number) => number + 1\n        jobs.send(add)?\n        got = jobs.receive()\n        \
        if got is not None:\n            stdout.print(got(1))\n";
    let mut module = fennec_syntax::parse(source).unwrap();
    fennec_check::check_and_resolve(&mut module).unwrap();
    assert_eq!(fennec_check::check(&module).err(), None);
    let mut made = Vec::new();
    fennec_syntax::visit::exprs_mut(&mut module, &mut |expr| {
        if let fennec_syntax::ExprKind::Name(name) = &expr.kind
            && name.contains("channel_")
        {
            made.push(name.clone());
        }
    });
    assert!(made.iter().any(|name| name.ends_with("channel_new")), "{made:?}");
}

/// A channel to `.Every` has no one next message to take, since each listener has a place of its
/// own in what's kept, so `receive` and `receive_within` on the name it's lent as are refused where
/// `to=.Every` is written out: in the block, in a function written inside it, and in an arrow.
/// Looping over it, listening, its inbox, sending, a work queue's receive, and a `to` that isn't
/// written out are all fine, and so is the channel handed to a function, which the run-time stop
/// catches.
#[test]
fn a_plain_receive_from_a_channel_to_every_listener_is_refused() {
    let imports = "from std import concurrent\nfrom std.concurrent import Channel, Closed, Delivery, TimedOut, channel\n\n";
    let refused = "def main(stdout: Stdout) fails Closed | TimedOut:\n    \
        with channel[int](size=8, to=.Every) as hits:\n        hits.send(1)?\n        \
        stdout.print(hits.receive() else -1, hits.receive_within(1ms)? else -1)\n        \
        def later() -> int:\n            return hits.receive() else -1\n        stdout.print(later())\n    \
        with concurrent.channel[int](size=8, to=.Every) as news, channel[int](size=8) as jobs:\n        \
        heard = () => news.receive() else -1\n        stdout.print(heard(), jobs.receive() else -1)\n";
    let said = |name: &str, at: &str| {
        format!("`{name}` is a channel to every listener, so it has no one next message to take @ {at}")
    };
    assert_eq!(
        problems(&format!("{imports}{refused}")),
        [
            said("hits", "hits.receive()"),
            said("hits", "hits.receive_within(1ms)"),
            said("hits", "hits.receive()"),
            said("news", "news.receive()"),
        ]
    );
    let help =
        "loop over it with `for message in hits`, or take an inbox with `hits.inbox()` and receive from that";
    assert_eq!(helps(&format!("{imports}{refused}")).first().map(String::as_str), Some(help));
    let fine = "def take(queue: Channel[int]) -> int:\n    return queue.receive() else -1\n\n\
        def main(stdout: Stdout) fails Closed | TimedOut:\n    \
        with channel[int](size=8, to=.Every) as hits:\n        box = hits.inbox()\n        hits.send(1)?\n        \
        stdout.print(box.receive() else -1, box.receive_within(1ms)? else -1, take(hits))\n        \
        for hit in hits:\n            stdout.print(hit)\n        for hit in hits.listen():\n            stdout.print(hit)\n    \
        with channel[int](size=8) as jobs:\n        stdout.print(jobs.receive() else -1, jobs.receive_within(1ms)? else -1)\n    \
        kind: Delivery? = None\n    with channel[int](size=8, to=kind) as plain:\n        stdout.print(plain.receive() else -1)\n";
    assert_eq!(problems(&format!("{imports}{fine}")), Vec::<String>::new());
}

/// A static method called through a generic type with its type written: the type's parameters
/// come from the brackets, and a wrong count says so.
#[test]
fn a_static_method_takes_its_types_from_the_type_written() {
    let boxes = "struct Boxed[T]:\n    items: list[T]\n\n    def empty() -> Boxed[T]:\n        return Boxed[T](items=[])\n\n";
    let empty: [&str; 0] = [];
    assert_eq!(
        problems(&format!(
            "{boxes}def main(stdout: Stdout):\n    held = Boxed[int].empty()\n    stdout.print(len(held.items))\n"
        )),
        empty
    );
    assert_eq!(
        problems(&format!(
            "{boxes}def main(stdout: Stdout):\n    held = Boxed[int, str].empty()\n    stdout.print(len(held.items))\n"
        )),
        ["`Boxed` takes 1 type in brackets, but this gives 2 @ int, str"]
    );
}

/// `with launch(...)` checks, and is written in as a source around `std.intrinsics`' `launch` and
/// `launch_end`, with and without an inbox: what's written in checks as it stands, as a build
/// checks it again once trimmed.
#[test]
fn with_launch_is_written_in_around_the_launch_intrinsics() {
    let source = "from std.concurrent import Closed, Crashed, Inbox, TimedOut\n\nenum Sound:\n    Play(name: str, volume: float)\n    StopAll\n\nerror Muted:\n    why: str\n\ndef audio(inbox: Inbox[Sound], stdout: Stdout) fails Muted:\n    for sound in inbox:\n        match sound:\n            case .Play(name, volume):\n                if volume > 1.0: fail Muted(why=\"too loud\")\n                stdout.print(f\"play {name}\")\n            case .StopAll:\n                stdout.print(\"stop\")\n\ndef tick(stdout: Stdout):\n    stdout.print(\"tick\")\n\ndef main(stdout: Stdout) fails Closed | Crashed | Muted | TimedOut:\n    with launch((inbox) => audio(inbox, stdout), stop_after=5s, inbox_size=4)? as sounds:\n        sounds.send(.Play(name=\"jump\", volume=0.8))?\n        sounds.send(.StopAll)?\n    with launch(() => tick(stdout))?:\n        stdout.print(\"ticking\")\n";
    let mut module = fennec_syntax::parse(source).unwrap();
    fennec_check::check_and_resolve(&mut module).unwrap();
    assert_eq!(fennec_check::check(&module).err(), None);
    let mut made = Vec::new();
    fennec_syntax::visit::exprs_mut(&mut module, &mut |expr| {
        if let fennec_syntax::ExprKind::Name(name) = &expr.kind
            && name.starts_with("intrinsics.")
        {
            made.push(name.clone());
        }
    });
    for written in
        ["intrinsics.launch", "intrinsics.launch_end", "intrinsics.channel_new", "intrinsics.channel_free"]
    {
        assert!(made.iter().any(|name| name == written), "{made:?}");
    }
}

/// What `with launch` asks of what it's given.
#[test]
fn with_launch_takes_an_arrow_its_inbox_and_its_own_options() {
    let program = |body: &str| {
        problems(&format!(
            "from std.concurrent import Crashed, Inbox\n\ndef work(inbox: Inbox[int]):\n    pass\n\n\
             def plain():\n    pass\n\ndef main():\n{body}"
        ))
    };
    assert_eq!(
        program("    task = launch(() => plain())\n"),
        ["`launch` is only ever written as `with launch(...)` @ launch(() => plain())"]
    );
    assert_eq!(
        program("    with launch(plain)?:\n        pass\n"),
        ["`launch` takes an arrow: the call you'd write anyway @ plain"]
    );
    assert_eq!(
        program("    with launch(() => plain(), inbox_size=4)?:\n        pass\n"),
        ["this task takes no inbox, so it has no `inbox_size=` @ 4"]
    );
    assert_eq!(
        program("    with launch((inbox) => work(inbox), size=4)?:\n        pass\n"),
        ["`launch` takes the task, then `stop_after=` and `inbox_size=` @ 4"]
    );
    // Each option is held to its type where it's given, as `clock.sleep(0.1)` is: a float there
    // was said as the compiler's own mistake, once the source was written in.
    assert_eq!(
        program("    with launch(() => plain(), stop_after=0.05)?:\n        pass\n"),
        ["`stop_after` should be a Duration, but this is a float @ 0.05"]
    );
    assert_eq!(
        program("    with launch((inbox) => work(inbox), inbox_size=4.5)?:\n        pass\n"),
        ["`inbox_size` should be an int, but this is a float @ 4.5"]
    );
    assert_eq!(
        program("    with launch((inbox) => work(inbox), stop_after=50ms, inbox_size=4)?:\n        pass\n"),
        Vec::<String>::new()
    );
}

/// A `yield` inside a `with launch` block isn't built yet (#3243): a task's failure is caught where
/// its block ends, on the stack of the code that made the block, and a generator's block isn't on
/// its caller's. A `yield` after the block, or in a function written inside it, checks.
#[test]
fn a_yield_inside_a_with_launch_block_isnt_built_yet() {
    let program = |body: &str| {
        format!(
            "from std.concurrent import Crashed\n\ndef plain():\n    pass\n\n\
             def counted() -> Iterator[int] fails Crashed:\n{body}"
        )
    };
    let inside = program("    with launch(() => plain())?:\n        yield 1\n");
    assert_eq!(
        problems(&inside),
        ["a `yield` inside a `with launch` block isn't built yet (#3243) @ yield 1"]
    );
    assert_eq!(
        helps(&inside),
        ["gather the items into a list in the block and yield them after it, or take them over a channel"]
    );
    assert_eq!(
        problems(&program(
            "    with launch(() => plain())?:\n        for at in range(2):\n            yield at\n"
        )),
        ["a `yield` inside a `with launch` block isn't built yet (#3243) @ yield at"]
    );
    assert_eq!(
        problems(&program("    with launch(() => plain())?:\n        pass\n    yield 1\n")),
        Vec::<String>::new()
    );
    assert_eq!(
        problems(&program(
            "    with launch(() => plain())?:\n        def inner() -> Iterator[int]:\n            yield 2\n\n        \
             for got in inner():\n            pass\n    yield 1\n"
        )),
        Vec::<String>::new()
    );
}

/// A task's call takes no `?` of its own: `launch` takes its failure as the task's own, as
/// `except` takes one, and the `?` on the `with` line passes it up. It's the one arrow whose
/// failure isn't marked. A `?` there is refused, with the fix that takes it off.
#[test]
fn a_tasks_call_takes_no_question_mark_of_its_own() {
    let program = |call: &str| {
        format!(
            "from std.concurrent import Crashed\n\nerror Tired:\n    why: str\n\n\
             def work() fails Tired:\n    fail Tired(why='done')\n\n\
             def main() fails Crashed | Tired:\n    with launch(() => {call})?:\n        pass\n"
        )
        .replace('\'', "\"")
    };
    assert_eq!(problems(&program("work()")), Vec::<String>::new());
    let said = "a task's call takes no `?`: `launch` takes its failure as the task's own, and the `?` on the `with` line passes it up";
    assert_eq!(problems(&program("work()?")), [format!("{said} @ ?")]);
    assert_eq!(helps(&program("work()?")), ["take the `?` off: `fennec fix` makes this change"]);
    let module = fennec_syntax::parse(&program("work()?")).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    let fixed = fennec_syntax::apply_fixes(&program("work()?"), 0, &diagnostics).unwrap();
    assert_eq!(fixed, program("work()"));
}

/// A channel's message may be optional: `receive()` gives an optional of the message, so a `None` that was sent is
/// kept apart from the channel closing, and a task's inbox may take one too.
#[test]
fn a_channel_message_may_be_optional() {
    let program = "from std.concurrent import Closed, Crashed, Inbox, channel\n\n\
                   def gather(inbox: Inbox[int?]):\n    for got in inbox:\n        _ = got\n\n\
                   def main() fails Crashed:\n    with channel[int?](size=4) as numbers:\n        \
                   held = numbers.receive()\n        _ = held\n    \
                   with launch((inbox) => gather(inbox))? as to:\n        _ = to\n";
    assert_eq!(problems(program), Vec::<String>::new());
}

/// `tls=` is a yes or no on `connect` and the `Certificate` a server shows on `listen`, and a plain
/// connection can start TLS later.
#[test]
fn tls_is_named_where_a_connection_is_made() {
    let imports = "from std.net import Certificate, Connection, NetError, Server\n\n";
    let good = format!(
        "{imports}def use(net: Net, cert: Certificate, conn: Connection) fails NetError:\n    \
         with net.connect(\"a\", 443, tls=True, timeout=1s)? as _:\n        pass\n    \
         conn.start_tls(\"a\", timeout=1s)?\n    \
         with net.listen(0, tls=None)? as _:\n        pass\n    \
         with net.listen(0, tls=cert)? as _:\n        pass\n"
    );
    let module = fennec_syntax::parse(&good).unwrap();
    assert_eq!(fennec_check::check(&module).err(), None);
    for wrong in ["net.connect(\"a\", 443, tls=cert)?", "net.listen(0, tls=True)?", "net.udp(tls=True)?"] {
        let bad = format!(
            "{imports}def use(net: Net, cert: Certificate) fails NetError:\n    _ = cert\n    with {wrong} as _:\n        pass\n"
        );
        let module = fennec_syntax::parse(&bad).unwrap();
        assert!(fennec_check::check(&module).is_err(), "{wrong}");
    }
}

/// Once lowering rewrites a program, it's checked again, and that check has to pass: the rules
/// about how a program is written were held to it as written. Two `_ =` in one function stay
/// apart, and a `with` source's `else:` changing a `ref` parameter isn't a lost change once it's
/// written into its caller.
#[test]
fn a_program_lowering_rewrote_checks_again() {
    for source in [
        "struct World:\n    squads = list[int]()\n\n    def form(ref self, at: (int, int)) -> int:\n        \
         self.squads.append(at[0])\n        return len(self.squads)\n\n\
         def main(stdout: Stdout):\n    mut world = World()\n    _ = world.form((1, 2))\n    _ = world.form((3, 4))\n    \
         shared count = World()\n    lock count as held:\n        stdout.print(held.squads, world.squads)\n",
        "error DbError:\n    why: str\n\nstruct Log:\n    lines = list[str]()\n\n\
         def transaction(ref log: Log) -> with int fails DbError:\n    lend 1 except:\n        \
         log.lines.append(\"rolled back\")\n        fail DbError(why=\"lost\")\n    pass\n\n\
         def insert(n: int) fails DbError:\n    if n > 1: fail DbError(why=\"duplicate\")\n\n\
         def main(stdout: Stdout) fails DbError:\n    mut log = Log()\n    \
         with transaction(ref log)? as tx:\n        insert(tx + 4)?\n    stdout.print(log.lines)\n",
    ] {
        let mut module = fennec_syntax::parse(source).unwrap();
        let resolved = fennec_check::check_and_resolve(&mut module);
        assert!(resolved.is_ok(), "{:?}", resolved.err());
    }
}

/// `read_line` takes `crlf=`, a yes or no, beside `timeout=`, and `write` waits on the network,
/// so it takes `timeout=` too.
#[test]
fn a_connection_reads_lines_ending_in_crlf_and_writes_with_a_timeout() {
    let good = "from std.net import Connection, NetError\n\n\
        def use(conn: Connection) fails NetError:\n    \
        _ = conn.read_line(crlf=True, timeout=1s)?\n    _ = conn.read_line(timeout=1s, crlf=False)?\n    \
        conn.write(\"hi\", timeout=1s)?\n";
    let module = fennec_syntax::parse(good).unwrap();
    assert_eq!(fennec_check::check(&module).err(), None);
    let bad = "from std.net import Connection, NetError\n\ndef use(conn: Connection) fails NetError:\n    _ = conn.read_line(crlf=1)?\n";
    let module = fennec_syntax::parse(bad).unwrap();
    assert!(fennec_check::check(&module).is_err());
}

/// `read_line` takes `max_line=`, the most bytes a line may hold, as an int, in any order beside
/// its other named arguments, and `lines` takes `timeout=`. Nothing else reads with `max_line=`.
#[test]
fn a_connections_line_takes_the_most_it_may_hold() {
    let good = "from std.net import Connection, NetError\n\n\
        def use(conn: Connection) fails NetError:\n    \
        _ = conn.read_line(max_line=1024)?\n    _ = conn.read_line(crlf=True, max_line=1024, timeout=1s)?\n    \
        _ = conn.read_line(max_line=1024, crlf=True)?\n    for line in conn.lines(timeout=1s)?:\n        pass\n";
    let module = fennec_syntax::parse(good).unwrap();
    assert_eq!(fennec_check::check(&module).err(), None);
    for bad in ["conn.read_line(max_line=\"a\")?", "conn.read(4, max_line=1024)?"] {
        let source = format!(
            "from std.net import Connection, NetError\n\ndef use(conn: Connection) fails NetError:\n    _ = {bad}\n"
        );
        let module = fennec_syntax::parse(&source).unwrap();
        assert!(fennec_check::check(&module).is_err(), "{bad}");
    }
}

/// The handlers the route tests give a router: by the `Request`, then a route's parameters by name.
const HANDLERS: &str = "from std.net import Router, Request, Response\n\nerror Nope:\n    why: str\n\n\
    def show(request: Request, id: int) -> Response:\n    return Response(status=200)\n\n\
    def pair(request: Request, name: str, id: u8) -> Response:\n    return Response(status=200)\n\n\
    def keyed(request: Request, key: int) -> Response:\n    return Response(status=200)\n\n\
    def floaty(request: Request, id: float) -> Response:\n    return Response(status=200)\n\n\
    def bare(id: int) -> Response:\n    return Response(status=200)\n\n\
    def text(request: Request, id: int) -> str:\n    return \"\"\n\n\
    def failing(request: Request, id: int) -> Response fails Nope:\n    \
    fail Nope(why=\"no\")\n\n";

/// The problems in a `main` adding routes to `routes`, after the handlers.
fn routed(body: &str) -> Vec<String> {
    let body: String = body.lines().map(|line| ["    ", line, "\n"].concat()).collect();
    problems(&format!("{HANDLERS}def main(stdout: Stdout):\n    mut routes = Router()\n{body}"))
}

/// `router.get(path, handler)` and the other methods are checked where they're written: the path
/// is written out, starts at `/` and names each parameter once in a whole segment, at most eight,
/// and the handler takes the `Request`, then those parameters, each as text or an integer, and
/// gives back a `Response`. Once it checks, it's written in as a call to `handle`, which checks
/// again.
#[test]
fn a_route_is_checked_against_its_handler_where_its_written() {
    let fine = "routes.get(\"/\", (request) => Response(status=200))\n\
        routes.get(\"/notes/{id}\", show)\n\
        routes.post(\"/pairs/{id}/{name}\", pair)\n\
        routes.put(\"/notes/{id}\", show)\n\
        routes.patch(\"/notes/{id}/{name}\", pair)\n\
        routes.delete(\"/tags/{tag}\", (request, tag) => Response(status=204, body=tag.encode()))\n\
        routes.get(\"/notes/new/{id}\", show)\n";
    assert_eq!(routed(fine), Vec::<String>::new());
    let refused = [
        (
            "routes.get(\"/notes/\" + \"{id}\", show)",
            "a route's path is written out, so it's checked against its handler here @ \"/notes/\" + \"{id}\"",
        ),
        ("routes.get(\"notes/{id}\", show)", "`notes/{id}` doesn't start with `/` @ \"notes/{id}\""),
        (
            "routes.get(\"/notes/x{id}\", show)",
            "`x{id}` in `/notes/x{id}` isn't a parameter @ \"/notes/x{id}\"",
        ),
        ("routes.get(\"/notes/{Id}\", show)", "`{Id}` in `/notes/{Id}` isn't a parameter @ \"/notes/{Id}\""),
        (
            "routes.get(\"/notes/{id}/{id}\", show)",
            "`/notes/{id}/{id}` has `{id}` twice @ \"/notes/{id}/{id}\"",
        ),
        (
            "routes.get(\"/{a}/{b}/{c}/{d}/{e}/{f}/{g}/{h}/{i}\", show)",
            "`/{a}/{b}/{c}/{d}/{e}/{f}/{g}/{h}/{i}` has 9 parameters, but a route has at most 8 @ \"/{a}/{b}/{c}/{d}/{e}/{f}/{g}/{h}/{i}\"",
        ),
        (
            "routes.get(\"/notes/{id}\", floaty)",
            "`floaty` takes `id` as a float, but a route's parameter is read as text or a number @ floaty",
        ),
        (
            "routes.get(\"/notes/{id}\", bare)",
            "`bare` takes `id` first, but a route's handler takes the `Request` first @ bare",
        ),
        (
            "routes.get(\"/notes/{id}\", text)",
            "`text` gives back a str, but a route's handler gives back a `Response` @ text",
        ),
        (
            "routes.get(\"/notes/{id}\", failing)",
            "`failing` can fail, but a route's handler answers every request it's given @ failing",
        ),
        (
            "routes.get(\"/notes/{id}\", (request, id) => 5)",
            "this arrow gives back an int, but a route's handler gives back a `Response` @ (request, id) => 5",
        ),
        ("routes.get(\"/notes/{id}\", 5)", "a route's handler is a function, but this is an int @ 5"),
        (
            "routes.get(\"/notes/{id}\")",
            "`router.get` takes a route's path and its handler @ routes.get(\"/notes/{id}\")",
        ),
    ];
    for (line, said) in refused {
        assert_eq!(routed(line), [said], "{line}");
    }
    let source = format!(
        "{HANDLERS}def main(stdout: Stdout):\n    mut routes = Router()\n{}",
        fine.lines().map(|line| ["    ", line, "\n"].concat()).collect::<String>()
    );
    let mut module = fennec_syntax::parse(&source).unwrap();
    let resolved = fennec_check::check_and_resolve(&mut module);
    assert!(resolved.is_ok(), "{:?}", resolved.err());
}

/// A route's handler takes its parameters by their names in the path, and two routes on one
/// router in one function don't clash: the same route twice, or a parameter in a place they share
/// under two names. The router is held in a `mut` name, as adding a route changes it.
#[test]
fn a_route_names_its_handlers_parameters_and_clashes_with_none_before_it() {
    assert_eq!(
        routed("routes.get(\"/notes/{id}\", keyed)"),
        [
            "`/notes/{id}` has `{id}`, but `keyed` has no parameter called `id` @ keyed",
            "`keyed` takes `key`, but `/notes/{id}` has no `{key}` @ keyed",
        ]
    );
    assert_eq!(
        routed("routes.get(\"/notes/{id}\", (request) => Response(status=200))"),
        [
            "`/notes/{id}` has `{id}`, but this arrow has no parameter called `id` @ (request) => Response(status=200)"
        ]
    );
    let twice = "routes.get(\"/notes/{id}\", show)\nroutes.get(\"/notes/{key}\", keyed)\n";
    assert_eq!(
        routed(twice),
        ["`GET /notes/{key}` is routed twice: `GET /notes/{id}` is the same route @ \"/notes/{key}\""]
    );
    let renamed = "routes.get(\"/notes/{id}\", show)\nroutes.put(\"/notes/{key}/edit\", keyed)\n";
    assert_eq!(
        routed(renamed),
        [
            "`/notes/{key}/edit` calls the parameter in this place `{key}`, but `/notes/{id}` calls it `{id}` @ \"/notes/{key}/edit\""
        ]
    );
    let apart = "def main(stdout: Stdout):\n    routes = Router()\n    routes.get(\"/notes/{id}\", show)\n";
    assert_eq!(problems(&format!("{HANDLERS}{apart}")), ["`routes` isn't mut @ routes"]);
}

/// A plain mistake that happens to be a name std keeps to itself is a mistake like any other:
/// `word` was "private to `std.uuid`", which says nothing to who forgot to make a `word`.
#[test]
fn a_missing_name_std_has_too_is_a_missing_name() {
    let program = "
        def main(stdout: Stdout):
            stdout.print(word)
    ";
    assert_eq!(problems(program), ["`word` doesn't exist @ word"]);
    let near = "
        def main(stdout: Stdout):
            words = ['a']
            stdout.print(word)
    ";
    assert_eq!(helps(near), ["did you mean `words`?"]);
    let said = helps(program).remove(0);
    assert!(said.starts_with("give it a value first, as `word = ...`"), "{said}");
    assert!(said.ends_with("is for its own code only"), "{said}");
}

/// One mistake in a struct's default led to a second error in std's own code that read it, about
/// a line the program doesn't have.
#[test]
fn a_mistake_in_a_program_isnt_told_again_in_stds_code() {
    let program = "
        from std import json

        struct Item:
            count: int = 'a'

        def main(stdout: Stdout):
            stdout.print(json.loads[Item]('{}')?)
    ";
    assert_eq!(problems(program), ["`count` should be an int, but this is a str @ \"a\""]);
}

/// Python counts from 1 with `enumerate(items, 1)`: the help was only how it's written.
#[test]
fn enumerate_given_a_start_says_where_to_add_it() {
    let help = "`enumerate` counts from 0, so write `at + 1` where you'd count from 1";
    let start = |given: &str| {
        helps(&format!("def f(items: list[int]):\n    for at, item in enumerate(items, {given}): pass\n"))
    };
    assert_eq!(start("1"), [help.to_owned()]);
    assert_eq!(start("start=1"), [format!("take `start=` off: {help}")]);
}

/// The type given to a function that isn't there was told off too, for not being a value.
#[test]
fn a_type_given_to_a_function_that_isnt_there_is_let_be() {
    let program = "
        from std import json

        struct Item:
            count: int

        def main(stdout: Stdout):
            stdout.print(json.parse[Item]('{}')?, json.parse[list[Item]]('{}')?)
    ";
    assert_eq!(
        problems(program),
        [
            "`std.json` has nothing called `parse` @ json.parse",
            "`std.json` has nothing called `parse` @ json.parse"
        ]
    );
}

/// A struct with type parameters is a table as one without them is: `toml` refused it, saying it
/// needs a struct. What it's given may be `None` where a field holds it, and nowhere else, which a
/// call of a generic function says too. That was found by the build, or not at all.
#[test]
fn a_generic_struct_is_a_toml_document() {
    let program = "
        from std import toml
        from std.collections import Deque

        struct Doc[T]:
            title: T
            pages = list[T]()

        struct Note[T]:
            text: T

        def saved[T: Serializable](title: T) -> str:
            return toml.dumps(Note(title))

        def listed[T: Serializable](title: T) -> str:
            return toml.dumps(Doc(title))

        def passed[T: Serializable](title: T) -> str:
            return listed(title)

        def main(stdout: Stdout) fails ParseError:
            text: str? = None
            stdout.print(toml.loads[Doc[int]](toml.dumps(Doc(1, pages=[2])))?.pages)
            stdout.print(toml.dumps(Note(text)), saved(text), listed(1), passed('a'))
            stdout.print(toml.dumps(Doc(text)))
            stdout.print(passed(text))
            stdout.print(toml.dumps(Deque.of([1])))
    ";
    assert_eq!(
        problems(&program.replace('\'', "\"")),
        [
            "TOML has no None, so it can write one only as a field's value @ toml.dumps(Doc(text))",
            "TOML has no None, so it can write one only as a field's value @ passed(text)",
            "a TOML document is a table, so `toml.dumps` needs a dict or a struct, not a Deque[int] @ Deque.of([1])",
        ]
    );
}

/// A tuple can't be saved with a union in it yet, and where the union comes through a type
/// parameter, the call that gives it says so, through as many functions as there are between. The
/// check passed, and the build stopped.
#[test]
fn a_union_in_a_saved_tuple_is_refused_at_the_call_that_gives_it() {
    let program = "
        from std import json, pack

        struct Held[T]:
            pair: (T, int)

        def paired[T: Serializable](item: T) -> bytes:
            return pack.dumps([(item, 1)])

        def passed[T: Serializable](item: T) -> bytes:
            return paired([item])

        def kept[T: Serializable](item: T) -> str:
            return json.dumps(Held((item, 1)))

        def listed[T: Serializable](item: T) -> bytes:
            return pack.dumps([item])

        def mixed(size: int) -> int | str:
            if size > 0: return size
            return 'none'

        def main(stdout: Stdout):
            some = mixed(1)
            stdout.print(paired(1), passed('a'), kept(1.5), listed(some))
            stdout.print(paired(some))
            stdout.print(passed(some))
            stdout.print(kept(some))
            stdout.print(pack.dumps(Held((some, 1))))
    ";
    let gives = "saves or loads what it's given in a tuple, and";
    let holds = "holds a union, which a tuple can't save yet";
    let through = program.replace("pack.dumps(Held((some, 1)))", "1");
    assert_eq!(
        problems(&through.replace('\'', "\"")),
        [
            format!("`paired` {gives} `(int | str, int)` {holds} @ paired(some)"),
            format!("`passed` {gives} `(list[int | str], int)` {holds} @ passed(some)"),
            format!("`kept` {gives} `(int | str, int)` {holds} @ kept(some)"),
        ]
    );
    // What says itself how it's saved can hold one.
    let by_hand = "
            pair: (T, int)

            def serialize(self, ref out: Serializer):
                self.pair[1].serialize(ref out)

            def deserialize(ref src: Deserializer) -> Self fails ParseError:
                fail ParseError('no', line=1, column=1)
    ";
    let own = program
        .replace("\n            pair: (T, int)\n", by_hand)
        .replace("paired(some)", "1")
        .replace("passed(some)", "1");
    assert_eq!(problems(&own.replace('\'', "\"")), Vec::<String>::new());
    let direct = program.replace("paired(some)", "1").replace("passed(some)", "1").replace("kept(some)", "1");
    assert_eq!(
        problems(&direct.replace('\'', "\"")),
        [
            "`Held[int | str]` isn't a `Serializable`: it holds `(int | str, int)`, a tuple holding a union, which can't be saved yet @ pack.dumps(Held((some, 1)))"
        ]
    );
}

/// A union saves tagged with its member's name, which a list, a sized number or a generic type
/// hasn't got: every format says so, where `std.pack` let it by for the build to stop at.
#[test]
fn a_union_whose_members_names_dont_tell_isnt_saved_yet() {
    let program = "
from std import json, pack

struct Pair[T]:
    left: T
    right: T

def kept[T: Serializable](value: T) -> bytes:
    held: list[list[T] | int] = [[value]]
    return pack.dumps(held)

def paired[T: Serializable](value: T) -> bytes:
    return pack.dumps(Pair(value, value))

def main(stdout: Stdout) fails ParseError:
    rows: list[list[int] | str] = [[1], 'a']
    sizes: dict[str, u8 | str] = {}
    pairs: Pair[Pair[int] | int] = Pair(1, 2)
    fine: list[bytes | int] = []
    stdout.print(pack.dumps(rows), pack.dumps(sizes), pack.dumps(pairs), json.dumps(rows))
    stdout.print(pack.dumps(fine))
    stdout.print(pack.loads[set[int] | int](pack.dumps(1))?)
    stdout.print(paired(rows[0]))
";
    assert_eq!(
        problems(&program.replace('\'', "\"")),
        [
            "a list[int | list[T]] isn't a `Serializable`: it holds `int | list[T]`, and a list[T] in a union can't be saved yet @ pack.dumps(held)",
            "a list[list[int] | str] isn't a `Serializable`: it holds `list[int] | str`, and a list[int] in a union can't be saved yet @ pack.dumps(rows)",
            "a dict[str, str | u8] isn't a `Serializable`: it holds `str | u8`, and a u8 in a union can't be saved yet @ pack.dumps(sizes)",
            "`Pair[Pair[int] | int]` isn't a `Serializable`: it holds `Pair[int] | int`, and a Pair[int] in a union can't be saved yet @ pack.dumps(pairs)",
            "JSON can't hold a list[int] | str @ json.dumps(rows)",
            "an int | set[int] isn't a `Deserializable`: a set[int] in a union can't be saved yet @ pack.loads[set[int] | int](pack.dumps(1))",
            "a list[int] | str isn't a `Serializable`: a list[int] in a union can't be saved yet @ paired(rows[0])",
        ]
    );
}
