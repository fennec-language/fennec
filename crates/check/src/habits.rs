//! Methods other languages have, as `items.isEmpty()` and `name.contains("a")`, with what Fennec
//! writes for each.

use crate::types::Type;

/// What to write for `method`, which a value of type `ty` doesn't have, or `None` when it's no
/// other language's name for something Fennec does another way.
pub(crate) fn method_help(ty: &Type, method: &str) -> Option<String> {
    let text = matches!(ty, Type::Str | Type::LiteralStr);
    let holds = text || ty.is_collection();
    let help = match method {
        "is_empty" | "isEmpty" | "empty" if holds => "write `len(x) == 0`",
        "contains" | "includes" | "has" | "has_key" | "contains_key" | "containsKey" if holds => {
            "write `item in x`"
        }
        "len" | "sum" | "max" | "min" | "any" | "all" | "sorted" | "reversed" | "enumerate" | "zip"
        | "repr"
            if holds && (method != "zip" || text) =>
        {
            return Some(format!("write `{method}(x)`"));
        }
        "to_string" | "toString" | "to_str" | "to_owned" | "as_str" | "into" if text => {
            "it's text already: take it out"
        }
        "to_string" | "toString" | "to_str" => "write `str(x)`",
        "toFixed" => "write `f\"{x:.2f}\"`",
        "iter" | "into_iter" | "iter_mut" | "collect" | "to_list" | "toList" | "to_vec" | "toArray"
            if holds =>
        {
            "take it out, or write `list(x)` for a list: a value is looped over as it is, and `for ref item in items:` changes each"
        }
        "to_json" | "toJSON" | "json" | "to_dict" | "asdict" | "__dict__" if !holds => {
            "write `json.dumps(x)`, after `from std import json`, for its fields as JSON"
        }
        "next" if matches!(ty, Type::Iterator(..)) => ONE_AT_A_TIME,
        _ if text => return text_help(method).map(str::to_owned),
        _ => return collection_help(ty, method).map(str::to_owned),
    };
    Some(help.to_owned())
}

/// What other languages ask an iterator for with `next`.
const ONE_AT_A_TIME: &str = "a `for` takes the items one at a time: for the first alone, write a `for` with a `return` or a `break` in it, or `items[0]` for a list's and `list(ages)[0]` for a dict's";

/// A type std declares, the names of methods looked for on it, and what to write instead.
const ON_STD_TYPES: &[(&str, &[&str], &str)] = &[
    ("File", &["iter"], "go over its lines, as `for line in file.lines()?:`"),
    ("Regex", &["findall", "finditer", "matches", "find_iter"], "use `find_all(text)`"),
    ("Regex", &["sub", "replace_all", "replaceAll"], "use `replace(text, with)`, which changes every one"),
    ("Regex", &["find", "exec", "captures"], "use `search(text)`, which gives `None` where nothing matches"),
    ("Regex", &["test", "is_match"], "write `pattern.search(text) is not None`"),
    ("Match", &["group", "get"], "write `found[1]` for the first group, and `found.text` for all it matched"),
    ("Match", &["span"], "write `(found.start, found.end)`"),
    (
        "Process",
        &["exec", "spawn", "popen", "call", "check_output", "system"],
        "use `run`, as `process.run(\"git\", [\"status\"])?`, which gives its `status`, `stdout` and `stderr`",
    ),
    (
        "Process",
        &["exit"],
        "`main` gives the exit code: write `def main(...) -> int:` and `return 1`, or `fail` out of `main`",
    ),
    ("Process", &["args", "argv"], "arguments come through `args: Args` in `main`'s parameters"),
    ("Fs", &["read", "load", "read_file", "readFile"], "use `read_text(path)`, or `read_bytes(path)`"),
    (
        "Fs",
        &["write", "save", "write_file", "writeFile"],
        "use `write_text(path, text)`, or `write_bytes(path, data)`",
    ),
    (
        "Fs",
        &["listdir", "ls", "readdir", "glob"],
        "use `list_dir(path)`, or `walk(path)` for what's under it too",
    ),
    ("Fs", &["mkdir", "makedirs"], "use `make_dir(path)`"),
    ("Fs", &["delete", "unlink", "rmdir", "rmtree"], "use `remove(path)`"),
    ("Heap", &["empty", "is_empty", "isEmpty"], "write `len(x) == 0`"),
    ("Heap", &["top", "min", "first"], "use `peek()`"),
    ("Heap", &["heappop", "pop_min"], "use `pop()`"),
    ("Heap", &["heappush", "add", "insert", "put"], "use `push`"),
    ("PriorityQueue", &["empty", "is_empty", "isEmpty"], "write `len(x) == 0`"),
    ("PriorityQueue", &["top", "min", "first"], "use `peek()`"),
    ("PriorityQueue", &["get", "get_nowait", "dequeue", "heappop", "pop_min"], "use `pop()`"),
    (
        "PriorityQueue",
        &["put", "add", "insert", "enqueue", "append", "heappush"],
        "use `push`, as `queue.push(place, cost)`",
    ),
    ("Counter", &["empty", "is_empty", "isEmpty"], "write `len(x) == 0`"),
    ("Table", &["empty", "is_empty", "isEmpty"], "write `len(x) == 0`"),
    ("Counter", &["count", "get"], "write `counts[item]`, which is 0 for one it hasn't seen"),
    ("Log", &["log", "print", "trace"], "use `debug`, `info`, `warn` or `error`"),
    ("Log", &["exception", "critical", "fatal"], "use `error`"),
    ("Duration", &["total_seconds", "seconds", "secs"], "use `as_seconds()`"),
    ("Duration", &["millis", "milliseconds", "ms"], "use `as_millis()`"),
    ("Env", &["[]"], "read a variable with `env.get(\"HOME\")`, which gives `None` where it isn't set"),
    ("Stdin", &["iter"], "loop over `stdin.lines()`"),
    ("Entropy", &["randint", "random", "choice", "shuffle", "uniform", "range"], ENTROPY_SEEDS),
    ("Time", &["strftime"], "use `format`, as `moment.format(\"%Y-%m-%d\")`"),
    ("Time", &["isoformat"], "use `iso()`"),
    ("File", &["readlines", "readline"], "loop over `file.lines()`"),
    ("Deque", &["empty", "is_empty", "isEmpty"], "write `len(x) == 0`"),
    ("Deque", &["push_front", "extendleft", "unshift"], "use `appendleft`"),
    ("Deque", &["pop_front", "popfront", "dequeue", "shift"], "use `popleft()`"),
    ("Deque", &["front", "peek", "head"], "use `first()`"),
    ("Deque", &["back", "tail"], "use `last()`"),
    ("Deque", &["push_back", "enqueue"], "use `append`"),
    ("Deque", &["pop_back"], "use `pop()`"),
    ("Path", &["suffix"], "use `extension()`, which leaves the `.` out"),
    (
        "Path",
        &[
            "exists",
            "is_file",
            "is_dir",
            "read_text",
            "write_text",
            "open",
            "mkdir",
            "iterdir",
            "glob",
            "unlink",
            "resolve",
        ],
        "a `Path` only looks at its text: ask the disk with an `Fs`, as `fs.exists(file.text)?`",
    ),
    ("Clock", &["today", "utcnow", "timestamp"], "use `time()`"),
    ("Clock", &["monotonic", "elapsed"], "use `now()`, and take one from another for the time between"),
];

/// `Entropy` gives bytes, and `Random` everything a game asks for.
const ENTROPY_SEEDS: &str =
    "make a generator from it, as `mut rng = Random(entropy.seed())`, after `from std.random import Random`";

/// How `Args` is read, for a field or method it hasn't got: it has only `program`.
const READING_ARGS: &str =
    "`args[0]` is the first the program was given, `len(args)` is how many, and `list(args)` holds them all";

/// `method_help`, for a type std declares.
pub(crate) fn std_type_help(ty: &Type, method: &str) -> Option<&'static str> {
    let named = ty.type_name()?;
    if named == "Args" {
        return Some(READING_ARGS);
    }
    ON_STD_TYPES
        .iter()
        .find(|(owner, names, _)| *owner == named && names.contains(&method))
        .map(|(_, _, help)| *help)
}

/// Where a value of one of std's types comes from, asked of the type itself, as `Instant.now()`.
pub(crate) fn made_by_std(type_name: &str, method: &str) -> Option<&'static str> {
    Some(match (type_name, method) {
        ("Instant", _) => {
            "a clock gives one: write `clock.now()`, and take `clock: Clock` in `main`'s parameters"
        }
        ("Time", "now" | "today" | "utcnow") => {
            "a clock says what time it is: write `clock.time()`, and take `clock: Clock` in `main`'s parameters"
        }
        ("Path", "cwd" | "home") => {
            "a program starts in its folder, so `Path(\"data\")` is beside it, and `env.get(\"HOME\")` says where home is"
        }
        _ => return None,
    })
}

/// `method_help`, for text.
fn text_help(method: &str) -> Option<&'static str> {
    Some(match method {
        "chars" | "characters" => {
            "text is looped over a character at a time, as `for letter in name:`, and `list(name)` holds them"
        }
        "charAt" | "char_at" | "first" => "write `name[0]`",
        "slice" | "substring" | "substr" => "write `name[0:3]`, from the first up to, not with, the last",
        "index" | "indexOf" | "index_of" => "use `find`, which gives `None` when it isn't there",
        "replaceAll" | "replace_all" => "use `replace`, which changes every one",
        "split_whitespace" => "use `split()`",
        "partition" | "split_once" | "splitn" => SPLIT_ONCE,
        "rsplit" | "rpartition" | "rsplit_once" => {
            "for the last one only, write `at = line.rfind(\":\") else len(line)`, then `line[:at]` and `line[at + 1:]`"
        }
        "casefold" | "to_lower" | "to_lowercase" | "downcase" => "use `lower()`",
        "to_upper" | "to_uppercase" | "upcase" => "use `upper()`",
        "expandtabs" => "write `line.replace(\"\\t\", \"    \")`",
        "push_str" | "push" | "append" | "concat" => "write `name += \"more\"`, where `name` is `mut`",
        "reverse" => "write `reversed(name)`",
        "rindex" | "lastIndexOf" | "last_index_of" => "use `rfind`, which gives `None` when it isn't there",
        "bytes" | "as_bytes" | "getBytes" => "use `encode()`",
        "parse" => "say what to read, as `int.parse(text)?`",
        "repeat" => "write `name * 3`",
        "padStart" | "pad_start" | "padLeft" => "use `rjust(8)`, or `f\"{name:>8}\"`",
        "padEnd" | "pad_end" | "padRight" => "use `ljust(8)`, or `f\"{name:<8}\"`",
        "ord" | "charCodeAt" | "codePointAt" => "use `code()`, which gives one character's number",
        "translate" => "write `name.replace(old, new)` for each",
        "last" => "write `name[-1]`",
        _ => return None,
    })
}

/// How to split text at the first place only.
const SPLIT_ONCE: &str = "for the first one only, write `at = line.find(\":\") else len(line)`, then `line[:at]` and `line[at + 1:]`";

/// What to write for a method given one more argument than it takes, as another language's has:
/// `line.split(":", 1)` or `ages.pop("ann", 0)`.
pub(crate) fn extra_argument_help(ty: &Type, method: &str) -> Option<&'static str> {
    Some(match (ty, method) {
        (Type::Str, "split") => SPLIT_ONCE,
        (Type::Str, "replace") => "take the number off: `replace` changes every one",
        (Type::Str, "find") => "look in what's left, as `line[at:].find(\":\")`, which counts from `at`",
        (Type::Str, "encode") => "take it off: text is always written as UTF-8",
        (Type::Dict(..), "pop") => {
            "write what to use when it isn't there after `else`, as `ages.pop(name) else 0`"
        }
        (Type::List(_), "sort") => {
            "write what to order by as `key=`, as `units.sort(key=(unit) => unit.hp)`, with `reverse=True` for the largest first"
        }
        _ => return None,
    })
}

/// Functions and modules other languages have, which Fennec doesn't, and what to write for each.
const FUNCTIONS: &[(&[&str], &str)] = &[
    (&["map"], "write a comprehension, as `[changed(item) for item in items]`"),
    (&["filter"], "write a comprehension, as `[item for item in items if kept(item)]`"),
    (&["reduce"], "write a loop, as `for item in items: total += item`, or `sum(items)`"),
    (&["divmod"], "write `(a // b, a % b)`"),
    (&["pow"], "write `a ** b`"),
    (&["iter"], "take it off: a `for` loops over a value as it is"),
    (&["next"], ONE_AT_A_TIME),
    (&["hash"], "a `dict` and a `set` find what they hold by themselves: use the value as the key"),
    (&["id"], "a value has no address: compare two with `==`, or give each a field that numbers it"),
    (&["format", "sprintf"], "Fennec formats text with f-strings, as `f\"{price:.2f}\"`"),
    (
        &["hex", "bin", "oct"],
        "Fennec writes numbers in tens only so far: for other digits, take `n % 16` and `n // 16` in a loop",
    ),
    (
        &["getattr", "setattr", "hasattr", "vars", "dir"],
        "a type's fields are written in it: read one as `p.name`, or go over them all with `for field in fields(T):`",
    ),
    (
        &["eval", "exec", "compile", "globals", "locals"],
        "a program's code is settled when it's built: read data with `json.loads`, or pass a function as a value",
    ),
    (
        &["super"],
        "types don't inherit: hold the other value in a field, and call it there, as `self.base.move()`",
    ),
    (
        &["Exception", "ValueError", "KeyError", "TypeError", "IndexError", "RuntimeError", "Error"],
        "declare your own with `error`, like `error Failed:` with a `why: str` field, and write `fail Failed(why=\"...\")`",
    ),
    (
        &["panic", "stop", "abort", "crash", "unreachable", "todo", "unimplemented"],
        "fail with an error the caller handles, as `fail Failed(why=\"...\")`",
    ),
    (&["bool", "Boolean"], "write the test itself, as `count != 0` or `len(items) > 0`"),
    (
        &["quit"],
        "`main` gives the exit code: write `def main(...) -> int:` and `return 1`, or `fail` out of `main`",
    ),
    (&["deepcopy", "clone"], "a plain `=` makes a copy already: `kept = value`"),
    (&["String", "toString"], "write `str(value)`"),
    (&["Number", "parseInt", "parseFloat", "atoi"], "write `int.parse(text)?`, or `float.parse(text)?`"),
    (&["assert_eq", "assertEqual", "expect"], "write `assert left == right`, in a `test`"),
    (&["namedtuple", "dataclass"], "write a `struct`, with a field on each line"),
    (&["Enum"], "write `enum Color:`, with a case on each line"),
    (
        &["property", "staticmethod", "classmethod"],
        "write a method: one that has no `self` is called on its type, as `Point.origin()`",
    ),
    (
        &["bytearray", "memoryview"],
        "make `bytes` from numbers, as `bytes([1, 2])`, or from text, as `text.encode()`",
    ),
    (
        &["List", "Dict", "Tuple", "Optional", "Union", "Any"],
        "a type goes after the name it's for, as `ages: dict[str, int] = {}`",
    ),
    (
        &["cls"],
        "a function with no `self` is called on its type, and makes one by its name, as `Point(0, 0)`",
    ),
    (
        &["sys", "argv"],
        "a program's arguments come through `args: Args` in `main`'s parameters, and what `main` gives back is its exit code",
    ),
    (
        &["os", "shutil", "subprocess"],
        "the system comes through `main`'s parameters: files through `fs: Fs`, variables through `env: Env` and other programs through `process: Process`",
    ),
    (&["itertools", "functools"], "write a loop or a comprehension: `[each for each in items if each > 1]`"),
    (&["datetime"], "write `Time`, after `from std.time import Time`"),
    (
        &["asyncio", "threading"],
        "write `for item in parallel(items):`, or `with launch(() => work())?:` for one task beside a block",
    ),
    (
        &["tasks", "TaskGroup", "nursery", "Pool"],
        "write `for item in parallel(items):`, or `with launch(() => work())?:` for one task beside a block",
    ),
    (&["launch"], "write `with launch(() => work())?:`: the task has ended when the block does"),
    (&["sleep"], "write `clock.sleep(1s)`, and take `clock: Clock` as a parameter of `main`"),
    (&["logging", "logger"], "make one with `log = Log(out=stdout)`, after `from std.log import Log`"),
    (
        &["heapq"],
        "`Heap` is in `std.collections`: `heap = Heap.of([3, 1, 2])`, then `heap.push(5)` and `heap.pop()`",
    ),
    (
        &["Queue", "SimpleQueue"],
        "`Deque` is in `std.collections`, and tasks hand values on through a `channel`, from `std.concurrent`",
    ),
    (
        &["np", "numpy"],
        "numbers are held in a `list[float]`, or an `array[float, 3]` where there are always as many: write `[x * 2.0 for x in xs]`",
    ),
    (
        &["requests", "urllib", "socket"],
        "the network comes through `net: Net` in `main`'s parameters, as `net.get(\"https://example.com\")?`",
    ),
];

/// What to write for a function other languages have, which Fennec doesn't.
pub(crate) fn function_help(name: &str) -> Option<&'static str> {
    FUNCTIONS.iter().find(|(names, _)| names.contains(&name)).map(|(_, help)| *help)
}

/// `method_help`, for a list, a dict or a set.
fn collection_help(ty: &Type, method: &str) -> Option<&'static str> {
    Some(match (ty, method) {
        (Type::List(_) | Type::Set(_), "map") => "write `[x + 1 for x in items]`",
        (Type::List(_) | Type::Set(_), "filter") => "write `[x for x in items if x > 1]`",
        (Type::List(_) | Type::Set(_), "forEach" | "for_each" | "each" | "reduce" | "fold") => {
            "write a loop, `for x in items:`"
        }
        (Type::List(_), "slice") => "write `items[0:3]`, from the first up to, not with, the last",
        (Type::List(_), "indexOf" | "index_of" | "find" | "position") => {
            "use `index`, which gives `None` when it isn't there"
        }
        (Type::List(_), "first" | "front") => "write `items[0]`",
        (Type::List(_), "last" | "back" | "peek") => "write `items[-1]`",
        (Type::List(_), "join") => "it's called on what goes between: `\", \".join(names)`",
        (Type::List(_), "push_back" | "add_last") => "use `append`",
        (Type::List(_), "unshift" | "push_front" | "prepend") => "write `items.insert(0, item)`",
        (Type::List(_), "shift" | "pop_front" | "popleft") => {
            "write `items.pop(0)`, or use a `Deque` from `std.collections`, which takes from its front quickly"
        }
        (Type::List(_), "set") => "write `items[0] = value`",
        (Type::List(_), "zip") => "write `zip(left, right)`",
        (Type::List(_), "delete" | "erase" | "remove_at" | "removeAt") => {
            "use `items.pop(at)` for a place, or `items.remove(item)` for what's in it"
        }
        (Type::List(_), "concat") => "write `left + right`, or `left.extend(right)` to change `left`",
        (Type::Dict(..), "insert" | "put" | "set") => "a key goes in with its value, as `ages[key] = value`",
        (Type::Dict(..), "entry") => {
            "`ages.setdefault(key, 0)` puts one in where there's none, and `ages[key] += 1` changes it"
        }
        (Type::Dict(..), "iteritems" | "entries") => "use `items()`",
        (Type::Dict(..), "move_to_end") => {
            "a key put in again goes last: write `value = ages.pop(key)`, then `ages[key] = value` where it was there"
        }
        (Type::Dict(..), "popitem") => {
            "take a key out by its name: the first one put in is `list(ages)[0]`, and `ages.pop(name)` gives its value"
        }
        (Type::Dict(..), "delete" | "erase") => {
            "a dict takes a key out with `pop(key)`, which gives `None` when it isn't there"
        }
        (Type::Set(_), "insert") => "use `add`",
        (Type::Set(_), "delete" | "erase") => "use `remove`, or `discard` where it may not be there",
        _ => return None,
    })
}
