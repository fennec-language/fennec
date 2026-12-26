//! The self-hosted front end in `selfhost/` lexes and parses every example, every error
//! example, the standard library's Fennec sources and its own source exactly as the Rust front
//! end does, built through LLVM.

use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Small sources that reach the lexer's error paths and edge cases.
const LEX_CASES: &[(&str, &str)] = &[
    ("unterminated", "def main(stdout: Stdout):\n    x = \"abc\n"),
    ("unterminated_at_end", "x = \"abc"),
    ("unterminated_escape", "x = \"abc\\"),
    ("bad_escape", "x = \"a\\qb\"\n"),
    ("escapes", "x = \"\\0\\r\\t\\n\\\\\\\"\\{\\}\"\n"),
    ("code_escapes", "x = \"\\x41\\x4a\\u00e9\\U0001F98A\" + f\"\\x21{a}\"\n"),
    ("code_escape_short", "x = \"\\u12\"\n"),
    ("code_escape_not_hex", "x = \"\\xg1\"\n"),
    ("code_escape_surrogate", "x = \"\\ud800\"\n"),
    ("code_escape_too_big", "x = \"\\U00110000\"\n"),
    ("raw_strings", "x = r\"\\d+ \\n {}\" + r\"\" + rx + r\n"),
    ("raw_unterminated", "x = r\"abc\\\n"),
    (
        "triple_quoted",
        "x = \"\"\"\n    one\n      two\n  \n\n    \\\"\\\"\\\" \\t\n    \"\"\"\ny = \"\"\"once\n  more\"\"\" + \"\"\"\"\"\"\n\
         z = f\"\"\"\n    {a} and {{b}} {c=}\n    \"\"\" + r\"\"\"\\d{x}\"\"\" + t\"\"\"Usage\n  {d}\n  \"\"\"\n",
    ),
    ("triple_unclosed", "x = 1\ny = \"\"\"abc\n\nz = 2\n"),
    ("triple_under_indented", "x = \"\"\"\n    one\n  two\n    \"\"\"\n"),
    ("triple_backslash_ends_line", "x = \"\"\"\n    one\\\n    \"\"\"\n"),
    ("triple_brace_open", "x = f\"\"\"\n    {a\n    }\n    \"\"\"\n"),
    ("triple_quote_in_brace", "x = f\"\"\"\n    {d[\"k\"]}\n    \"\"\"\n"),
    ("fstring_unterminated", "x = f\"{name\"\n"),
    ("fstring_open_brace", "x = f\"{name\n"),
    ("fstring_lone_close", "x = f\"a}b\"\n"),
    ("fstring_parts", "x = f\"{{a}} {b=} {c:>8.2f} {d[1]:,} {f(x)[0]} \\t\\{ {g({1: 2})} {h:}\"\n"),
    ("fstring_quote_inside", "x = f\"{f(\\\"x\\\")}\"\n"),
    (
        "fstring_strings_inside",
        "x = f\"{d[\"a }: b\"]:>5} {f\"{d[\"k\"]}{{\" + r\"\\\" + bar\"x\" + g(\"a\\\"}\")} é{t\"{a}\"=}\"\n",
    ),
    ("fstring_quote_escaped_late", "x = f\"{a} {f(1, \\\"x\\\", {2}) + b[\\\"y\\\"]}\"\n"),
    ("fstring_quote_escaped_open", "x = f\"{f(\\\"x\\\"\n"),
    ("triple_quote_escaped", "x = f\"\"\"\n    {d[\\\"k\\\"]}\n    \"\"\"\n"),
    ("based_numbers", "x = 0xFF8800 + 0b1010 + 0xff_ff + 0x_1 + 0x7fff_ffff_ffff_ffff + 0b\n"),
    ("hex_empty", "x = 0x\n"),
    ("hex_bad_digit", "x = 0xFG\n"),
    ("hex_too_big", "x = 0x8000_0000_0000_0000\n"),
    ("binary_bad_digit", "x = 0b1_2\n"),
    ("fstring_empty", "x = f\"\"\ny = f\"{}\"\n"),
    ("unexpected", "x = 1 ! 2\n"),
    ("unexpected_dollar", "x = $\n"),
    ("unexpected_wide", "x = é\n"),
    ("wide_then_error", "# 🦊 and €\ns = \"héllo\"\nt = f\"é{s}\"\nu = $\n"),
    ("delete_character", "# a \u{7f} in a comment\ns = \"\u{7f}\u{80}\u{7ff}\u{800}\"\nu = $\n"),
    ("int_too_big", "x = 99999999999999999999\n"),
    ("int_largest", "x = 9_223_372_036_854_775_807\ny = 1_000\n"),
    (
        "float_forms",
        "x = 1.5e3 + 2E-2 + 1e9_9 + 3.0 + 1e20 + 1.25 + 0.00001 + 1e-4 + 1e16 + 1e999\ny = 1.x\n",
    ),
    ("float_bad", "x = 1e\n"),
    ("duration_past_an_int", "x = 1e192s\n"),
    ("duration_past_its_most", "x = 9223372036.9s\n"),
    ("duration_past_its_most_in_two", "x = 9223372036s999ms\n"),
    ("duration_of_many_digits", "x = 0.00000000000000000000s + 1.500000000000s + 36e9us + 0.05min\n"),
    ("duration_not_whole", "x = 1.2345678901s\n"),
    ("float_bad_sign", "x = 2e+_\n"),
    ("dedent_mismatch", "if x:\n        a\n    b\n"),
    ("tab_inside", "x =\t1\n"),
    ("tab_in_indent", "if x:\n  \ty\n"),
    ("crlf", "a = 1\r\nif a:\r\n    b = 2\r\n"),
    ("blank_and_comment_lines", "def f():\n    a\n\n      # a comment\n  \n    b\n# end\n"),
    ("no_final_newline", "def f():\n    if x:\n        y"),
    ("brackets", "x = [\n    1,\n        2,\n]\ny = (a\n)\n"),
    ("closing_too_many", "x = )]\ny\n"),
    ("operators", "a -> b => c == d != e <= f >= g // h ** i += j -= k *= l /= m ? n . o % p\n"),
    (
        "keywords",
        "def if elif else while for in return break continue pass mut and or not is\nTrue False None fail yield with as import from export assert extern unsafe match case\n",
    ),
    ("empty", ""),
    ("only_comments", "# nothing\n   # here\n"),
];

/// Small sources that reach the parser's error paths, and one that uses every construct.
const PARSE_CASES: &[(&str, &str)] = &[
    ("where_on_its_own_line", "struct Span:\n    low: int\n    high: int\n    where low < high\n"),
    ("mut_of_one_value", "def main():\n    mut low, high = limits()\n"),
    ("top_level_statement", "x = 1\n"),
    (
        "assigning_forms",
        "x += 1\nx -= 1\nx *= 2\nx /= 2\nx //= 2\nx %= 3\nx **= 2\nx &= 1\nx |= 1\nx ^= 1\nx <<= 1\nx >>= 1\n",
    ),
    ("pub_field", "struct A:\n    pub x: int\n"),
    (
        "optional_function",
        "struct A:\n    f: ((int) -> str)? = None\n    g: (((int) -> str))\n    h: ((int) -> str,)\n",
    ),
    ("export_field", "export struct A:\n    export x: int\n"),
    ("pub_def", "pub def f():\n    pass\n\nstruct A:\n    pub def g(self):\n        pass\n"),
    ("default_field_first", "struct P:\n    a = 1\n    b: int\n"),
    ("default_case_field_first", "enum E:\n    C(x = 1, y: int)\n"),
    ("default_param_first", "def f(x = 1, y: int):\n    pass\n"),
    (
        "lock",
        "def f(a: shared A, b: shared B?):\n    shared c = A()\n    lock a, c as ref x, y:\n        pass\n",
    ),
    ("lend", "def f(a: int) -> with int:\n    lend a + 1 except:\n        pass\n    lend f\"{a}\"\n"),
    (
        "except",
        "def f(t: str) -> int:\n    a = g(t) except why:\n        return 0\n    b = g(t) except why:\n        case .Gone(at):\n            at\n        case _:\n            fail why\n    c = int.parse(t) except InvalidValue(): 8080\n    d = g(t) except .Gone(): return 1\n    h(t) except why:\n        log(why)\n    return a + b + c + d\n",
    ),
    ("lend_else", "def f(a: int) -> with int:\n    lend a else:\n        pass\n"),
    ("else_as", "def f():\n    x = g() else as why:\n        return\n"),
    ("optional_of_an_optional", "def f(a: int??, b: (A | B)???) -> list[str??]:\n    pass\n"),
    ("lend_except", "def f(a: int) -> with int:\n    lend a except:\n        pass\n"),
    (
        "except_case_block",
        "def f(t: str) -> int:\n    c = int.parse(t) except InvalidValue():\n        log(t)\n        return 0\n    return c\n",
    ),
    ("bare_except", "def f():\n    g() except:\n        pass\n"),
    ("except_first", "def f():\n    except why:\n        pass\n"),
    ("try", "def f():\n    try:\n        pass\n"),
    ("except_type_name", "def f():\n    g() except Timeout:\n        pass\n"),
    ("except_in_an_argument", "def f():\n    h(g() except Bad(): 0)\n"),
    ("except_after_else", "def f():\n    x = g() else 1 except why:\n        pass\n"),
    ("except_in_a_sum", "def f():\n    x = 1 + g() except why:\n        pass\n    return x\n"),
    ("lock_needs_names", "def f(a: shared A):\n    lock a.b:\n        pass\n"),
    (
        "lock_names_alone",
        "def f(a: shared A, b: shared A):\n    lock a:\n        pass\n    lock ref a:\n        pass\n    lock (\n        a,\n        ref b,\n    ):\n        pass\n    z = lock ref a, b: 1\n    lock (ref a): pass\n",
    ),
    ("lock_ref_before_as", "def f(a: shared A):\n    lock ref a as b:\n        pass\n"),
    ("lock_mut", "def f(a: shared A):\n    lock mut a:\n        pass\n"),
    ("lock_called", "def f(a: A):\n    lock(a, b)\n    lock(a):\n        pass\n"),
    (
        "with_brackets",
        "def f():\n    with (\n        a() as x,\n        b as ref y,\n    ):\n        pass\n    with (a as x): pass\n    lock (a as x, b as ref y): pass\n    with (a, b as x, y): pass\n    with (a, b) as x: pass\n    z = lock (a as x): x\n",
    ),
    (
        "values_with_commas",
        "def f(xs: list[int]) -> (int, int):\n    a, b = b, a\n    (a, b) = a if c else b, 2\n    a, b = g() else 1, 2\n    a, b = lock xs as held: held\n    a, b = g() else (return 1), 2\n    if a: return 1, 2\n    return xs[0], f(1, 2)\n",
    ),
    ("values_with_commas_after_none", "def f():\n    return 1,\n"),
    ("values_with_commas_after_names", "def f():\n    a, b = 1, 2,\n"),
    ("values_with_commas_one_name", "def f():\n    a = 1, 2\n"),
    ("values_with_commas_typed_name", "def f():\n    a: (int, int) = 1, 2\n"),
    ("values_with_commas_mut_name", "def f():\n    mut a = 1, 2\n"),
    ("values_with_commas_after_return", "def f():\n    a, b = g() else return 1, 2\n"),
    ("values_with_commas_after_fail", "def f():\n    a = g() else fail 1, 2\n"),
    ("lists_repeated", "a = [0] * 3\nb = [[0] * 3] * n\n"),
    ("with_brackets_missing_name", "def f():\n    with (a as x, b):\n        pass\n"),
    ("with_brackets_call", "def f():\n    lock(a)\n    with (a as x) as y:\n        pass\n"),
    ("named_pattern", "def f(p: P):\n    match p:\n        case P(y=b, x=_): b\n        case .Q(): 1\n"),
    ("named_pattern_mixed", "def f(p: P):\n    match p:\n        case P(x=a, b): a\n"),
    ("named_pattern_twice", "def f(p: P):\n    match p:\n        case P(x=a, x=b): a\n"),
    ("missing_block", "def f():\nx\n"),
    ("needs_else", "def f():\n    a if b\n"),
    ("field_needs_type", "struct A:\n    x\n"),
    ("param_needs_type", "def f(x):\n    pass\n"),
    ("mut_needs_name", "def f():\n    mut a.b = 1\n"),
    (
        "ref_in_each_place",
        "def f(ref self, ref x: int):\n    for ref y in x:\n        pass\n    g(ref x)\n    with a as ref b:\n        pass\n",
    ),
    ("no_inline_ref", "def f():\n    ref a = 1\n"),
    ("not_assignable", "def f():\n    f() = 1\n"),
    ("tuple_augmented", "def f():\n    a, b += 1\n"),
    ("optional_attr_assigned", "def f():\n    a?.b = 1\n"),
    ("try_block", "def f():\n    try:\n        pass\n"),
    ("try_as_name", "def f():\n    try = 1\n    raise.x\n"),
    ("reserved_param", "def f(extern: int):\n    pass\n"),
    ("reserved_value", "def f():\n    x = unsafe\n"),
    ("keyword_value", "def f():\n    x = while\n"),
    ("expected_case", "def f():\n    match x:\n        y\n"),
    ("bad_pattern", "def f():\n    match x:\n        case +: 1\n"),
    ("bad_negative_pattern", "def f():\n    match x:\n        case -a: 1\n"),
    ("keyword_pattern", "def f():\n    match x:\n        case if: 1\n"),
    ("empty_fstring_code", "def f():\n    x = f\"{ }\"\n"),
    ("fstring_two_values", "def f():\n    x = f\"{a b}\"\n"),
    ("fstring_lex_error", "def f():\n    x = f\"{a $}\"\n"),
    ("empty_index", "def f():\n    x[]\n"),
    ("loop_needs_in", "def f():\n    for a b:\n        pass\n"),
    ("from_needs_import", "from std.math Vec3\n"),
    ("bad_function_name", "def (x: int):\n    pass\n"),
    ("bad_index_def", "struct A:\n    def [x](self):\n        pass\n"),
    ("unclosed_call", "def f():\n    g(1, 2\n"),
    ("line_goes_on", "def f():\n    x = 1 2\n"),
    ("dedent_at_top", "def f():\n        x\n    y\n"),
    (
        "generics_and_typed_names",
        "def first[T, U: Shape](items: list[T]) -> T:\n    empty: list[int] = []\n    mut n: int = 0\n    x = loads[dict[str, int]]\n    y = grid[1, 2,]\n",
    ),
    ("generic_struct", "struct Box[T: Ordered & Hashable]:\n    item: T\n"),
    ("function_types", "def apply(f: (int, str) -> bool, g: () -> int?):\n    pass\n"),
    ("typed_attr", "def f():\n    a.b: int = 1\n"),
    ("typed_needs_value", "def f():\n    x: int\n"),
    ("fstring_leading_space", "def f():\n    x = f\"{ a} {\u{a0}b} { c:>3}\"\n"),
    ("double_underscore_name", "def f():\n    held__lock = 1\n"),
    ("double_underscore_fstring", "def f():\n    x = f\"{ a} {  held__lock:>3}\"\n"),
    ("double_underscore_text", "def f():\n    x = \"held__lock is text\"\n"),
    ("lambda_trailing_comma", "def f():\n    g = (a, b,) => a\n    h = (a,) => a\n    i = () => 1\n"),
    ("lambda_lone_comma", "def f():\n    i = (,) => 1\n"),
    (
        "everything",
        "import std.math
from std.collections import Id, Table
export type Grid = list[list[int?]]
type Pair = (int, str)

interface Shape:
    def area(self) -> float
    pass

struct Box[T, U: Shape]:
    width = 1.0 where width > 0.0
    items: list[T] = []
    pass

    def +(self, other: Box) -> Box:
        return self
    def [](self, at: int):
        self.items[at]
    def []=(ref self, at: int, value: T):
        self.items[at] = value
    def ==(self, other: Box):
        True
    def //(self, n: int):
        n

enum Shape2:
    Circle(radius: float = 1.0)
    Point
    pass

error Oops:
    reason: str

@hot
def step(ref world: World, dt: float) -> (int, str)?:
    for ref enemy in world.enemies:
        enemy.x += enemy.v * dt
    for a, b in pairs: pass
    while not done and (x < y <= z or x is not None):
        x -= 1
        x *= 2
        x /= 3
        break
    if a: b
    elif c: d
    else: e
    with arena() as ref scratch:
        continue
    with lock():
        pass
    def inner(x: int) -> int:
        return x ** 2 ** -3
    y = [x for x in xs if x > 0]
    s = {x for x in xs}
    d = {k: v for k, v in items}
    e = {}
    f = {1, 2,}
    g = {1: 2, 3: 4,}
    h = (1,)
    i = ()
    j = sum(x * x for x in xs)
    k = (items[1:], items[:2], items[:], items[1:2], items[-1])
    l = a?.b?.c else 0
    m = load(path)? from Context(path)
    n = value? if ok else - - 1
    o = x => x + 1
    p = (a, b) => a * b
    q = () => 0
    r = f(ref x, y=2) if False else g(-1 % 2 // 3)
    t = 3 in xs and 4 not in ys or not True
    u = .Circle(radius=2.0).area()
    match = 1
    v = f(match) + match.x + (match, match)[0]
    w = match shape:
        case .Circle(r): r
        case Rect(w, h): w * h
        case (1, -2, -3.5, -1e999, -0.0, \"s\", True, False, None, _): 0
        case Wrapped(value):
            value
        case name: name
    z = [
        1,
        2,
    ]
    assert z == [1, 2]
    yield 1
    fail Oops(\"no\")
    return

test \"boxes add\":
    assert Box() + Box() == Box()

test \"any list\" for items: list[int], n: int:
    assert len(items) >= 0
",
    ),
    (
        "lock_gives_a_value",
        "def f(scores: shared list[int]) -> int:\n    total = lock scores as current:\n        sum(current)\n    return total\n",
    ),
    (
        "if_over_lines_gives_no_value",
        "def f(n: int) -> int:\n    x = if n > 2:\n        1\n    else:\n        2\n    x\n",
    ),
    (
        "assert_fails",
        "test \"load\":\n    assert load(\"bad\") fails Oops(line=3)\n    assert load(\"x\") fails .Missing | Oops()\n",
    ),
    ("fails_only_in_assert", "def f():\n    if load(\"bad\") fails Oops():\n        pass\n"),
    (
        "one_line_if_in_a_fallback",
        "def port(text: str, given: bool) -> int:\n    int.parse(text) else 80 if given else 8080\n",
    ),
    (
        "fallback_in_a_one_line_if",
        "def port(text: str, given: bool) -> int:\n    8080 if not given else int.parse(text) else 80\n",
    ),
    (
        "one_line_if_and_fallback_apart",
        "def port(text: str, given: bool) -> int:\n    int_value = int.parse(text) except InvalidValue(): 80\n    return (int_value) if given else (8080 else 1)\n",
    ),
    ("local_ref", "def main():\n    mut units = [1, 2]\n    ref first = units[0]\n    first += 1\n"),
    ("local_ref_without_a_name", "def main():\n    ref units[0] = 1\n"),
    ("local_ref_without_a_value", "def main():\n    ref first\n"),
];

/// Small programs that reach the checker's errors about written types, and the places
/// types are written.
const CHECK_CASES: &[(&str, &str)] = &[
    (
        "method_named_as_a_field",
        "struct Tank:\n    size: int\n\n    def size(self) -> int:\n        return 1\n\nstruct Pipe:\n    wide: int\n\nextend Pipe:\n    def wide(self) -> int:\n        return 2\n",
    ),
    // `Result` is gone: what can fail says so with `fails`.
    ("result_type_gone", "error Bad:\n    why: str\n\ndef half(n: int) -> Result[int, Bad]:\n    return n\n"),
    // A program's own `Heap`, which isn't generic, where std's `PriorityQueue` holds its own
    // `Heap[(P, int)]`: the library's declarations keep meaning the library's type.
    (
        "own_type_named_like_std",
        "struct Heap:\n    size = 0\n\ndef main(stdout: Stdout):\n    stdout.print(Heap().size)\n",
    ),
    // `ref first = units[0]` is written in with `ref` as its type, which takes the place's.
    (
        "local_ref",
        "def main(stdout: Stdout):\n    mut units = [1, 2]\n    ref first = units[0]\n    first += 1\n    stdout.print(units)\n",
    ),
    (
        "call_type_arguments",
        "from std import json\n\ndef read(text: str) -> int:\n    found = json.loads[Draft](text) else 0\n    \
         made = list[Tokn]()\n    if len(made) == 0 and parsed[Mising](text):\n        return 1\n    return len([x for x in f[Wrong](1)]) + found\n",
    ),
    (
        "unknown_types",
        "def f(a: lsit[int], b: String, c: double, d: long, e: boolean, g: List[int], h: Optional) -> Strng:\n    pass\n",
    ),
    (
        "bracket_counts",
        "def f(a: dict[int], b: int[str], c: list[int, str], d: list, e: (int, str) -> bool):\n    pass\n",
    ),
    ("alias_loop", "type Loop = Loop\ntype Pair = (int, Loop)\n\ndef f(p: Pair):\n    pass\n"),
    (
        "bounds",
        "interface Shape:\n    def area(self) -> float\n\nstruct Enemy:\n    hp = 1\n\nstruct Bag[T: Enemy]:\n    items: list[T]\n\ndef f[T: Shape & Eq, U: Enemy](a: T, b: U, c: list[Shape]) -> T:\n    return a\n",
    ),
    (
        "generic_scopes",
        "struct Box[T]:\n    item: T\n    other: U\n\n    def get(self) -> T:\n        return self.item\n\ndef outer[T](x: T) -> T:\n    def inner(y: Nope) -> T:\n        return y\n    names: list[T] = []\n    return x\n",
    ),
    (
        "arrows_to_nothing",
        "def a() -> None:\n    pass\n\ndef b(x: int) -> nothing:\n    pass\n\ndef c() -> None?:\n    None\n\nstruct S:\n    def m(self) -> None:\n        def inner() -> nothing:\n            pass\n        inner()\n\ninterface I:\n    def q(self) -> None\n",
    ),
    (
        "written_places",
        "from std import collections, csv\nimport std.json\n\nerror Oops:\n    why: Reason\n\nstruct S:\n    q: collections.Deque[int]\n    r: csv.Nope\n\ndef main(stdout: Stdout):\n    a: Mystery = 1\n    match a:\n        case _:\n            b: Unknown2 = 2\n    if True:\n        c: Gone = 3\n\ntest \"t\" for n: Nada:\n    d: Nothing2 = 4\n",
    ),
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sources_in(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "fen") {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

/// Every `.fen` file under `dir`, in folders too, like the files of the kits in
/// `examples/projects`.
fn sources_under(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = sources_in(dir)?;
    let mut folders: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    for folder in folders {
        paths.extend(sources_under(&folder)?);
    }
    Ok(paths)
}

/// Under mutation testing, one in this many of the repository's files is compared.
const MUTANTS_SAMPLE: usize = 8;

/// Where the front end's release build can't be made here, `fennec run` runs it on one in this
/// many of the corpus's files. The release build runs every file. Each dump has to match the
/// front end it mirrors.
const SAMPLE: usize = 8;

/// The checker's sample, where LLVM can't build it, which checks the standard library's sources
/// first.
const CHECK_SAMPLE: usize = 32;

/// Whether a corpus file is one of the standard library's sources, written as `prelude_*.fen`.
fn in_the_library(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("prelude_"))
}

/// The module a standard library source in the corpus is, from its name: `intrinsics` for
/// `prelude_intrinsics.fen`.
fn module_of(path: &Path) -> String {
    let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    stem.strip_prefix("prelude_").unwrap_or(&stem).to_owned()
}

/// Every file the two front ends are compared on. Sources that don't live in files, like the
/// standard library's, and other languages' spellings, are written into `work`.
fn corpus(work: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = sources_in(&repo().join("examples"))?;
    paths.extend(sources_in(&repo().join("examples/errors"))?);
    paths.extend(sources_under(&repo().join("examples/projects"))?);
    paths.extend(sources_under(&repo().join("selfhost/src"))?);
    // Mutation testing runs every test for every mutant: a sample of the files keeps the
    // whole run inside its time limit. The small cases below are always all compared.
    if std::env::var_os("FENNEC_UNDER_MUTANTS").is_some() {
        paths = paths.into_iter().step_by(MUTANTS_SAMPLE).collect();
    }
    // Each is three lines: the code, in `main` or after a `^` as it is, what's said and its help.
    let habits: Vec<(String, String)> = include_str!("../../syntax/src/parser/habits.txt")
        .lines()
        .step_by(3)
        .enumerate()
        .map(|(at, code)| {
            let source = match code.strip_prefix('^') {
                Some(code) => format!("{}\n", code.replace("\\n", "\n")),
                None => format!("def main():\n    {}\n", code.replace("\\n", "\n    ")),
            };
            (format!("habit_{at}"), source)
        })
        .collect();
    // The lexer's cases again, as an editor on Windows saves them.
    let windows: Vec<(String, String)> = LEX_CASES
        .iter()
        .map(|(name, source)| (format!("lex_windows_{name}"), source.replace('\n', "\r\n")))
        .collect();
    let generated = fennec_syntax::prelude_files()
        .map(|(name, source)| (format!("prelude_{name}"), source))
        .chain(habits.iter().chain(&windows).map(|(name, source)| (name.clone(), source.as_str())))
        .chain(LEX_CASES.iter().map(|(name, source)| (format!("lex_{name}"), *source)))
        .chain(PARSE_CASES.iter().map(|(name, source)| (format!("parse_{name}"), *source)))
        .chain(CHECK_CASES.iter().map(|(name, source)| (format!("check_{name}"), *source)));
    for (name, source) in generated {
        let path = work.join(format!("{name}.fen"));
        fs::write(&path, source)?;
        paths.push(path);
    }
    Ok(paths)
}

/// The self-hosted front end built through LLVM, once a run, as one executable. `fennec build`
/// fails on a function LLVM doesn't take, so this keeps selfhost native. `None` where
/// LLVM's tools or the runtime library aren't here, as under coverage.
fn built() -> Result<Option<PathBuf>, String> {
    static BUILT: OnceLock<Result<Option<PathBuf>, String>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let ready = crate::llvm::coverage_lets_build()
                && fennec_llvm::Tools::find().is_ok()
                && crate::executables::runtime_built()
                && crate::executables::runtime_beside_fennec();
            if !ready {
                return Ok(None);
            }
            let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("selfhost-llvm");
            fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
            let program = folder.join(format!("selfhost{}", std::env::consts::EXE_SUFFIX));
            let output = crate::executables::fennec_command()
                .args(["build", "--release"])
                .arg(repo().join("selfhost"))
                .arg("-o")
                .arg(&program)
                .output()
                .map_err(|err| err.to_string())?;
            if !output.status.success() {
                return Err(format!(
                    "the self-hosted front end doesn't build through LLVM:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            Ok(Some(program))
        })
        .clone()
}

/// The self-hosted front end as LLVM builds it, or `fennec run` where LLVM isn't here.
fn on_llvm() -> Result<Command, String> {
    if let Some(program) = built()? {
        return Ok(Command::new(program));
    }
    let mut command = crate::executables::fennec_command();
    command.arg("run").arg(repo().join("selfhost"));
    Ok(command)
}

/// Runs the self-hosted front end with `mode` on each file in `files`, returning what it printed.
/// The checker is given the standard library's sources in `corpus` first. It reads its work
/// from standard input.
fn selfhost(
    work: &Path,
    mode: &str,
    corpus: &[PathBuf],
    files: &[&PathBuf],
    command: Command,
) -> Result<String, String> {
    let mut inputs = String::new();
    if mode == "check" {
        inputs.push_str(&library_lines(corpus));
    }
    for path in files {
        let _ = writeln!(inputs, "{mode} {}", path.display());
    }
    given(work, &inputs, command)
}

/// The lines naming the standard library's sources in `corpus` to the self-hosted front end, each
/// with its module, which says what it keeps.
fn library_lines(corpus: &[PathBuf]) -> String {
    let mut lines = String::new();
    for path in corpus.iter().filter(|path| in_the_library(path)) {
        let _ = writeln!(lines, "std {} {}", module_of(path), path.display());
    }
    lines
}

/// What the self-hosted front end prints given `inputs`, the lines of its work, in `work`.
fn given(work: &Path, inputs: &str, mut command: Command) -> Result<String, String> {
    let mut child = command
        .current_dir(work)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| err.to_string())?;
    // It reads every line before it writes anything, so writing all of them first can't stall.
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(inputs.as_bytes()).map_err(|err| err.to_string())?;
    }
    let output = child.wait_with_output().map_err(|err| err.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "the self-hosted front end failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout).map_err(|err| err.to_string())
}

/// Splits the self-hosted output into one dump per file, in order.
fn dumps(output: &str) -> Vec<(String, String)> {
    let mut dumps: Vec<(String, String)> = Vec::new();
    for line in output.split_inclusive('\n') {
        if let Some(path) = line.strip_prefix("== ") {
            dumps.push((path.trim_end().to_owned(), String::new()));
        } else if let Some((_, dump)) = dumps.last_mut() {
            dump.push_str(line);
        }
    }
    dumps
}

/// The corpus, written into a folder of `test`'s own, as tests run at once.
fn corpus_for(test: &str) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let work = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("selfhost-{test}"));
    fs::create_dir_all(&work).map_err(|err| err.to_string())?;
    let corpus = corpus(&work).map_err(|err| err.to_string())?;
    Ok((work, corpus))
}

/// Checks LLVM's build of the self-hosted front end on every file in the corpus against
/// `rust_dump`. Returns a report of what differs.
fn compare(mode: &str, rust_dump: fn(&str) -> String) -> Result<(), String> {
    let (work, corpus) = corpus_for(mode)?;
    on_llvm_against_rust(&work, mode, &corpus, rust_dump)
}

/// Checks LLVM's build of the self-hosted front end on every file in `corpus` against
/// `rust_dump`. Returns a report of what differs. Where its release build can't be made,
/// `fennec run` runs it on a sample instead.
fn on_llvm_against_rust(
    work: &Path,
    mode: &str,
    corpus: &[PathBuf],
    rust_dump: fn(&str) -> String,
) -> Result<(), String> {
    if built()?.is_none() {
        return sample_against_rust(work, mode, corpus, rust_dump);
    }
    let every: Vec<&PathBuf> = corpus.iter().collect();
    against_rust(work, mode, corpus, &every, on_llvm()?, rust_dump).map_err(|first| {
        format!("the self-hosted {mode} differ from Rust's for {first}\n\n{}", mirror_hint(mode))
    })
}

/// The check of a sample of `corpus` against `rust_dump`, run by `fennec run`.
fn sample_against_rust(
    work: &Path,
    mode: &str,
    corpus: &[PathBuf],
    rust_dump: fn(&str) -> String,
) -> Result<(), String> {
    let files: Vec<&PathBuf> =
        corpus.iter().step_by(if mode == "check" { CHECK_SAMPLE } else { SAMPLE }).collect();
    against_rust(work, mode, corpus, &files, on_llvm()?, rust_dump).map_err(|first| {
        format!("the self-hosted {mode} differ from Rust's for {first}\n\n{}", mirror_hint(mode))
    })
}

/// Runs `command`, the self-hosted front end, on each of `files`, and checks each file's dump
/// against `rust_dump`. What differs comes back as the first file's difference, then a list
/// of the others.
fn against_rust(
    work: &Path,
    mode: &str,
    corpus: &[PathBuf],
    files: &[&PathBuf],
    command: Command,
    rust_dump: fn(&str) -> String,
) -> Result<(), String> {
    let printed = dumps(&selfhost(work, mode, corpus, files, command)?);
    if printed.len() != files.len() {
        return Err(format!("every file: it dumped only {} of {}", printed.len(), files.len()));
    }
    let expected = rust_dumps(files, rust_dump)?;
    let mut first = None;
    let mut others = Vec::new();
    for ((shown, dump), (source, expected)) in printed.iter().zip(&expected) {
        if dump == expected {
            continue;
        }
        let shown = short(shown, work);
        match first {
            None => first = Some(difference(&shown, source, dump, expected)),
            Some(_) => others.push(shown),
        }
    }
    match first {
        None => Ok(()),
        Some(first) if others.is_empty() => Err(first),
        Some(first) => Err(format!("{first}\n\nThey also differ for:\n  {}", others.join("\n  "))),
    }
}

/// Each file's source and what `rust_dump` makes of it, in order, worked out on every core: on
/// one, the checker's took 16 seconds.
fn rust_dumps(files: &[&PathBuf], rust_dump: fn(&str) -> String) -> Result<Vec<(String, String)>, String> {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let share = files.len().div_ceil(cores).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = files
            .chunks(share)
            .map(|paths| {
                scope.spawn(move || {
                    paths
                        .iter()
                        .map(|path| {
                            let source = fs::read_to_string(path).map_err(|err| err.to_string())?;
                            let dump = rust_dump(&source);
                            Ok((source, dump))
                        })
                        .collect::<Result<Vec<_>, String>>()
                })
            })
            .collect();
        let mut all = Vec::with_capacity(files.len());
        for worker in workers {
            all.extend(worker.join().map_err(|_| "working out Rust's dumps panicked".to_owned())??);
        }
        Ok(all)
    })
}

/// A corpus file's path as a report shows it: from the repository's root, or marked as one
/// of the small cases this test writes.
fn short(shown: &str, work: &Path) -> String {
    let root = format!("{}/", repo().display());
    let generated = format!("{}/", work.display());
    shown
        .strip_prefix(&root)
        .map(str::to_owned)
        .or_else(|| {
            shown.strip_prefix(&generated).map(|name| format!("{name} (a case in tests/selfhost.rs)"))
        })
        .unwrap_or_else(|| shown.to_owned())
}

/// A file's name, the first line where the two dumps differ, and the source line it's about.
fn difference(shown: &str, source: &str, ours: &str, theirs: &str) -> String {
    let (our_line, their_line) = first_difference(ours, theirs);
    let mut report = format!("{shown}\n  self-hosted: {our_line}\n  rust:        {their_line}");
    if let Some((line, text)) =
        span_start(their_line).or_else(|| span_start(our_line)).and_then(|at| line_at(source, at))
    {
        let _ = write!(report, "\n  source line {line}: {}", text.trim());
    }
    report
}

/// The first line where two dumps differ, from each. A dump that ended early shows
/// `(nothing more)`.
fn first_difference<'a>(ours: &'a str, theirs: &'a str) -> (&'a str, &'a str) {
    let mut ours = ours.lines();
    let mut theirs = theirs.lines();
    loop {
        match (ours.next(), theirs.next()) {
            (Some(a), Some(b)) if a == b => {}
            (None, None) => return ("(nothing)", "(nothing)"),
            (a, b) => return (a.unwrap_or("(nothing more)"), b.unwrap_or("(nothing more)")),
        }
    }
}

/// Where the span a dump line mentions starts: the number before `..` in `12..16`,
/// `error 12..16 ...` or `name x @12..16`.
fn span_start(line: &str) -> Option<usize> {
    let (before, _) = line.split_once("..")?;
    let digits = before.rsplit(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok()
}

/// The line number and text of the line holding byte `at`.
fn line_at(source: &str, at: usize) -> Option<(usize, &str)> {
    let before = source.get(..at)?;
    let number = before.matches('\n').count() + 1;
    source.lines().nth(number - 1).map(|text| (number, text))
}

/// Where to make the self-hosted front end match a change to the Rust one.
fn mirror_hint(mode: &str) -> &'static str {
    match mode {
        "tokens" => {
            "The Rust lexer changed. Make the same change in selfhost/src/lexer.fen (and token.fen for a new token). See \"Changing the front end\" in selfhost/README.md."
        }
        "tree" => {
            "The Rust parser or tree dump changed. Make the same change in selfhost/src/parser.fen and ast.fen, and in the tree dump in selfhost/src/dump.fen if crates/syntax/src/dump/tree.rs changed. See \"Changing the front end\" in selfhost/README.md."
        }
        _ => {
            "The Rust checker changed. Make the same change in selfhost/src/check/, which mirrors crates/check/src file for file. Only the kinds of diagnostics in CHECK_KINDS are compared. See \"Changing the front end\" in selfhost/README.md."
        }
    }
}

/// The kinds of checker diagnostics the self-hosted checker reports so far, by a part of
/// their message. It grows until it covers everything the Rust checker says.
const CHECK_KINDS: &[&str] = &[
    "isn't a type",
    "can't be extended",
    "already has a method called",
    "so no method can be",
    "so its extension names its type parameters",
    "so its extension takes no type parameters",
    "type in brackets",
    "types in brackets",
    "refers to itself",
    "isn't an interface",
    "is an interface, not a type",
    "so it has no arrow",
    "`Result` is gone",
];

/// The Rust checker's diagnostics of the kinds in `CHECK_KINDS`, as `fennec dev check`
/// prints them, or the parse error that stopped it.
fn checked(source: &str) -> String {
    match fennec_syntax::parse(source) {
        Ok(module) => match fennec_check::check(&module) {
            Ok(_) => String::new(),
            Err(diagnostics) => diagnostics
                .iter()
                .filter(|diagnostic| CHECK_KINDS.iter().any(|kind| diagnostic.message.contains(kind)))
                .map(fennec_syntax::dump::error)
                .collect(),
        },
        Err(diagnostic) => fennec_syntax::dump::error(&diagnostic),
    }
}

/// The standard library as the Rust checker reads it, as the self-hosted front end's `library`
/// line dumps its own: under each module's name, its functions, and each method of a type or an
/// `extend`.
fn library_read_by_rust() -> Result<String, String> {
    let modules = fennec_syntax::prelude_modules().map_err(|problem| problem.message)?;
    let mut out = String::new();
    for ((name, _), module) in fennec_syntax::prelude_files().zip(modules) {
        let _ = writeln!(out, "-- {name}");
        for item in &module.items {
            match item {
                // Rust's parse names a module's function by its module too, as `base64.encode`,
                // where the self-hosted front end keeps the name as written.
                fennec_syntax::Item::Function(def) => {
                    let _ = writeln!(out, "{}", def.name.rsplit('.').next().unwrap_or(&def.name));
                }
                fennec_syntax::Item::Extend(extension) => {
                    for method in &extension.methods {
                        let _ = writeln!(out, "{}.{}", extension.name, method.name);
                    }
                }
                fennec_syntax::Item::Struct(def)
                | fennec_syntax::Item::Enum(def)
                | fennec_syntax::Item::Error(def) => {
                    for method in &def.methods {
                        let _ = writeln!(out, "{}.{}", def.name, method.name);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

/// Both front ends read the same standard library: `std.intrinsics`' own functions kept, every
/// other module's `@intrinsic` declarations left out, and the rest as written. They once didn't, when
/// the self-hosted one looked for the intrinsics by a file name the corpus never used.
#[test]
fn both_front_ends_read_the_same_standard_library() {
    let read = corpus_for("library")
        .and_then(|(work, corpus)| given(&work, &format!("{}library\n", library_lines(&corpus)), on_llvm()?));
    let theirs = read.map_or_else(|problem| panic!("{problem}"), |output| dumps(&output));
    let ours = library_read_by_rust().unwrap_or_else(|problem| panic!("{problem}"));
    let theirs = theirs.iter().find(|(name, _)| name == "library").map_or("", |(_, dump)| dump.as_str());
    assert!(ours.contains("\n-- intrinsics\n"), "{ours}");
    assert_eq!(theirs, ours);
}

#[test]
fn selfhost_lexer_matches_the_rust_lexer() {
    if let Err(difference) = compare("tokens", fennec_syntax::dump::tokens) {
        panic!("{difference}");
    }
}

#[test]
fn selfhost_parser_matches_the_rust_parser() {
    if let Err(difference) = compare("tree", fennec_syntax::dump::tree) {
        panic!("{difference}");
    }
}

#[test]
fn selfhost_checker_matches_the_rust_checker() {
    let compared =
        corpus_for("check").and_then(|(work, corpus)| on_llvm_against_rust(&work, "check", &corpus, checked));
    if let Err(difference) = compared {
        panic!("{difference}");
    }
}
