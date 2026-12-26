//! What Python and other languages call things their libraries have, and what to write for each
//! here: `path.join`, `time.sleep` and `random.randint` are the first a newcomer tries. Asked only
//! once a std module has nothing called that.

/// A std module, the names looked for in it, and what to write instead.
const ELSEWHERE: &[(&str, &[&str], &str)] = &[
    (
        "path",
        &["join"],
        "a path is a `Path`, and `/` joins two: `Path(folder) / name`, whose `text` is a str",
    ),
    ("path", &["basename"], "write `Path(file).name()`"),
    ("path", &["dirname"], "write `Path(file).parent()`"),
    ("path", &["splitext"], "write `Path(file).stem()` and `Path(file).extension()`"),
    ("path", &["normpath"], "write `Path(file).normalize()`"),
    ("path", &["isabs"], "write `Path(file).is_absolute()`"),
    (
        "path",
        &["exists", "isfile", "isdir"],
        "ask the disk, through `fs: Fs` in `main`'s parameters: `fs.exists(path)?`",
    ),
    (
        "path",
        &["getsize", "getmtime"],
        "ask the disk, through `fs: Fs` in `main`'s parameters: `fs.metadata(path)?`",
    ),
    (
        "fs",
        &["open"],
        "files are reached through `fs: Fs` in `main`'s parameters: `with fs.open(path)? as file:`, or `fs.read_text(path)?` for all of it",
    ),
    ("fs", &["read", "read_file", "read_text", "read_to_string"], FS_READ),
    (
        "fs",
        &["write", "write_file", "write_text"],
        "files are reached through `fs: Fs` in `main`'s parameters: `fs.write_text(path, text)?`",
    ),
    ("fs", &["exists"], "files are reached through `fs: Fs` in `main`'s parameters: `fs.exists(path)?`"),
    (
        "fs",
        &["listdir", "list_dir", "readdir", "read_dir"],
        "files are reached through `fs: Fs` in `main`'s parameters: `fs.list_dir(path)?`",
    ),
    (
        "fs",
        &["mkdir", "makedirs", "make_dir", "create_dir"],
        "files are reached through `fs: Fs` in `main`'s parameters: `fs.make_dir(path)?`",
    ),
    (
        "fs",
        &["remove", "unlink", "rmtree"],
        "files are reached through `fs: Fs` in `main`'s parameters: `fs.remove(path)?`",
    ),
    ("io", &["open"], FS_READ),
    ("io", &["StringIO", "BytesIO"], "use a `MemoryStream`, from here, or a `mut` str with `+=`"),
    ("json", &["parse", "decode"], "write `json.loads[Player](text)?`, with the type to read"),
    ("json", &["stringify", "encode"], "write `json.dumps(value)`"),
    (
        "csv",
        &["reader", "DictReader", "parse", "decode"],
        "write `csv.loads(text)?` for rows, or `csv.records(text)?` for a dict each",
    ),
    ("csv", &["writer", "DictWriter", "encode"], "write `csv.dumps(rows)?`"),
    (
        "toml",
        &["load", "parse", "decode"],
        "read the file as text first, and write `toml.loads[Config](text)?`, with the type to read",
    ),
    ("toml", &["dump", "stringify", "encode"], "write `toml.dumps(value)`"),
    ("pack", &["pack", "encode", "serialize"], "write `pack.dumps(value)`"),
    (
        "pack",
        &["unpack", "decode", "deserialize"],
        "write `pack.loads[Player](data)?`, with the type to read",
    ),
    ("base64", &["b64encode"], "write `base64.encode(data)`"),
    ("base64", &["b64decode"], "write `base64.decode(text)?`"),
    ("base64", &["urlsafe_b64encode"], "write `base64.url_encode(data)`"),
    ("base64", &["urlsafe_b64decode"], "write `base64.url_decode(text)?`"),
    (
        "time",
        &["time", "utcnow", "today"],
        "the time comes through `clock: Clock` in `main`'s parameters: `clock.time()`, or `clock.now()` to measure how long something takes",
    ),
    (
        "time",
        &["now", "monotonic", "perf_counter"],
        "the time comes through `clock: Clock` in `main`'s parameters: `clock.now()` to measure how long something takes, or `clock.time()` for the date",
    ),
    ("time", &["sleep"], "waiting comes through `clock: Clock` in `main`'s parameters: `clock.sleep(500ms)`"),
    (
        "time",
        &["strftime"],
        "write `clock.time().format(\"%Y-%m-%d\")`, with `clock: Clock` in `main`'s parameters",
    ),
    ("time", &["Date", "DateTime", "datetime", "date"], "a date is a `Time`, as `Time.utc(2026, 11, 6)?`"),
    ("time", &["timedelta"], "write a `Duration`, as `90s`, `2h` or `Duration.minutes(5)`"),
    (
        "random",
        &["randint", "random", "choice", "shuffle", "uniform", "seed", "randrange"],
        "numbers come from a `Random` with a seed: `mut rng = Random(7)`, then `rng.randint(1, 6)`. For new ones each run, seed it with `entropy.seed()`, from `entropy: Entropy` in `main`'s parameters",
    ),
    ("math", &["pow"], "write `base ** power`"),
    ("math", &["abs", "fabs"], "`abs(x)` is there without an import"),
    ("math", &["max", "fmax"], "`max(a, b)` is there without an import"),
    ("math", &["min", "fmin"], "`min(a, b)` is there without an import"),
    ("math", &["round"], "`round(x)` is there without an import"),
    ("math", &["clamp"], "write `min(max(x, low), high)`"),
    ("math", &["prod"], "multiply in a loop: `total *= item`"),
    ("math", &["trunc"], "write `int(x)`, which drops what's after the point"),
    ("math", &["inf"], "it's `math.INFINITY`"),
    ("math", &["nan"], "it's `math.NAN`"),
    ("math", &["pi"], "it's `math.PI`"),
    ("math", &["tau"], "write `2.0 * math.PI`"),
    ("math", &["isnan"], "write `x.is_nan()`"),
    ("math", &["isclose"], "write `abs(a - b) < 0.000001`, with how close is close enough"),
    (
        "re",
        &["compile"],
        "write `Regex(r\"\\d+\")`, or `Regex.parse(pattern)?` for a pattern that isn't written here",
    ),
    ("re", &["match", "fullmatch", "search"], "make a `Regex` and ask it: `Regex(r\"\\d+\").search(text)`"),
    (
        "re",
        &["findall", "finditer", "find_all"],
        "make a `Regex` and ask it: `Regex(r\"\\d+\").find_all(text)`",
    ),
    ("re", &["sub", "replace"], "make a `Regex` and ask it: `Regex(r\"\\d+\").replace(text, \"#\")`"),
    ("re", &["split"], "make a `Regex` and ask it: `Regex(r\",\\s*\").split(text)`"),
    (
        "crypto",
        &["random_bytes", "token_bytes", "token_hex", "randbytes"],
        "secret bytes come through `entropy: Entropy` in `main`'s parameters: `entropy.bytes(16)`",
    ),
    (
        "crypto",
        &["md5", "sha1", "hash"],
        "write `crypto.blake3(data)` or `crypto.sha256(data)`: MD5 and SHA-1 can be forged",
    ),
    ("crypto", &["compare_digest"], "write `crypto.equal(left, right)`"),
    ("url", &["urlparse", "urlsplit"], "write `url.parse(text)?`"),
    ("url", &["urlencode"], "write `url.encode_query(params)`"),
    ("url", &["parse_qs", "parse_qsl"], "write `url.decode_query(text)`"),
    ("url", &["encode", "quote_plus"], "write `url.quote(text)`"),
    ("url", &["decode", "unquote_plus"], "write `url.unquote(text)`"),
    (
        "uuid",
        &["uuid4", "new", "random"],
        "write `uuid.v4(entropy)`, with `entropy: Entropy` in `main`'s parameters",
    ),
    ("uuid", &["uuid1", "uuid7"], "write `uuid.v7(entropy, clock)`, whose ids go up with time"),
    (
        "env",
        &["get", "getenv", "environ", "var"],
        "variables come through `env: Env` in `main`'s parameters: `env.get(\"HOME\")`",
    ),
    (
        "log",
        &["debug", "info", "warn", "warning", "error", "getLogger"],
        "make a `Log` that says where to write: `lines = Log(out=stdout)`, then `lines.info(\"ready\")`",
    ),
    (
        "process",
        &["run", "Popen", "call", "check_output"],
        "programs run through `process: Process` in `main`'s parameters: `process.run(\"git\", [\"status\"])?`",
    ),
    (
        "process",
        &["exit"],
        "`main` gives the exit code: write `def main(...) -> int:` and `return 1`, or `fail` out of `main`",
    ),
    (
        "net",
        &["get", "post", "request", "connect", "listen"],
        "the network comes through `net: Net` in `main`'s parameters: `net.get(\"https://example.com\")?`",
    ),
    ("collections", &["deque"], "it's `Deque`"),
    (
        "collections",
        &["defaultdict"],
        "write `counts[key] = (counts.get(key) else 0) + 1`, or use a `Counter`, which starts each at 0",
    ),
    ("collections", &["OrderedDict"], "a `dict` keeps the order its keys were put in"),
    ("collections", &["namedtuple"], "write a `struct`, with a field on each line"),
    (
        "concurrent",
        &["Thread", "spawn", "create_task", "gather"],
        "write `for item in parallel(items):`, or `with launch(() => work())?:` for one task beside a block",
    ),
    (
        "concurrent",
        &["Receiver"],
        "a task that reads from a channel takes the `Channel`, and loops over it, as `for job in jobs:`",
    ),
    ("concurrent", &["Queue"], "use a `channel`: `with channel[Job](size=8) as jobs:`"),
    (
        "concurrent",
        &["Lock", "RLock", "Mutex"],
        "make the value `shared`, and write `lock ref counts:` around what changes it",
    ),
    (
        "concurrent",
        &["sleep"],
        "waiting comes through `clock: Clock` in `main`'s parameters: `clock.sleep(500ms)`",
    ),
    ("string", &["digits"], "it's `string.DIGITS`"),
    ("string", &["ascii_letters"], "it's `string.ASCII_LETTERS`"),
    ("string", &["ascii_lowercase"], "it's `string.ASCII_LOWERCASE`"),
    ("string", &["ascii_uppercase"], "it's `string.ASCII_UPPERCASE`"),
    ("string", &["punctuation"], "it's `string.PUNCTUATION`"),
    (
        "compress",
        &["compress"],
        "write `compress.gzip(data)`, `compress.zlib(data)` or `compress.deflate(data)`",
    ),
    (
        "compress",
        &["decompress"],
        "write `compress.gunzip(data)?`, `compress.unzlib(data)?` or `compress.inflate(data)?`",
    ),
    ("unicode", &["normalize"], "write `unicode.nfc(text)`, or `nfd`, `nfkc` or `nfkd`"),
    ("sqlite", &["connect"], "write `with sqlite.open(fs, path)? as db:`"),
    (
        "cli",
        &["ArgumentParser", "parse"],
        "make a `Cli`: `Cli(name=\"greet\").flag(\"loud\").parse([arg for arg in args])?`",
    ),
];

const FS_READ: &str = "files are reached through `fs: Fs` in `main`'s parameters: `fs.read_text(path)?`";

/// What to write for `name`, which a std module called `module` hasn't got and another language's
/// has.
pub(crate) fn written_here(module: &str, name: &str) -> Option<&'static str> {
    ELSEWHERE
        .iter()
        .find(|(within, names, _)| *within == module && names.contains(&name))
        .map(|(_, _, help)| *help)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each line is for a module there is, and for a name it hasn't got: one it has is never asked
    /// about, so its line would say nothing.
    #[test]
    fn each_name_is_one_its_module_hasnt_got() {
        for (module, names, help) in ELSEWHERE {
            let has = crate::modules::names(module);
            assert!(!has.is_empty(), "there's no `std.{module}`");
            for name in *names {
                assert!(!has.contains(name), "`std.{module}` has `{name}`, so `{help}` is never said");
            }
        }
    }
}
