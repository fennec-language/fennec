//! Saving and loading: JSON, TOML, `std.pack` and CSV, natively and as pinned.

use std::path::Path;
use std::process::Command;

use crate::executables::{FENNEC_DEADLINE, Within};

use super::common::{
    both_built, count, counts_of, fennec, folder, next_connection, outcome, printed_and_counts, printed_by,
    prints_holding_nothing, prints_in_both_builds, ready, same_as_expected_in_both_builds, same_as_pinned,
    whole_request,
};

/// Writes under a lock that nothing after them can undo go unsaved, and the rest are saved: kept,
/// put back by a failure, or by a crash in a launched task, every value is right. Built checking
/// proofs, which stop at a rollback after a write left unsaved.
#[test]
fn a_write_nothing_after_can_undo_goes_unsaved_and_the_rest_go_back() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("lock_unsaved_writes")?;
        let (program, executable) = (dir.join("unsaved.fen"), dir.join("unsaved"));
        std::fs::write(&program, include_str!("../fixtures/workers/lock_unsaved_writes.fen"))?;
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
            include_str!("../fixtures/workers/lock_unsaved_writes.out"),
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// A program's own type named like one the library keeps to itself, `std.collections`' `Reached`,
/// is checked under a name no one can write, but nothing the program does depends on that: it
/// saves as a dict's key, which goes through functions written in Fennec for its tuples, and what
/// `pack` writes for it is what it would be for any type of that name and shape, the first word
/// after `FPK2` the hash of `Reached{x: int, y: int}`.
#[test]
fn a_type_named_like_a_private_std_type_saves_as_written() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let collections = Path::new(env!("CARGO_MANIFEST_DIR")).join("../syntax/src/stdlib/collections.fen");
    assert!(
        std::fs::read_to_string(collections)?.contains("\nstruct Reached:"),
        "std no longer has a private `Reached`: name a type here after one it has"
    );
    // FNV-1a, as `shape_hash` takes it, of the shape as written.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in "Reached{x: int, y: int}".bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let shape: Vec<String> = hash.to_le_bytes().iter().map(u8::to_string).collect();
    let wanted = format!("[[{{\"x\": 1, \"y\": 2}}, \"tree\"]]\nTrue\nTrue\nbytes([{}])\n", shape.join(", "));
    prints_in_both_builds(
        "named_like_private_std",
        r#"from std import json, pack

struct Reached:
    x: int
    y: int

def main(stdout: Stdout):
    spots = {Reached(x=1, y=2): "tree"}
    text = json.dumps(spots)
    stdout.print(text)
    got_value = json.loads[dict[Reached, str]](text) except ParseError(): {}
    stdout.print((got_value) == spots)
    got_value2 = pack.loads[dict[Reached, str]](pack.dumps(spots)) except ParseError(): {}
    stdout.print((got_value2) == spots)
    stdout.print(pack.dumps(Reached(x=1, y=2))[4:12])
"#,
        &wanted,
    )
}

/// A `JsonNames` case written with its enum, as `JsonNames.CamelCase`, in a `json.dumps` or a
/// `json.loads` builds natively as a leading dot does. The calls rewritten to std's code in
/// Fennec, whose `names` has a type the builtin's doesn't, aren't held again to the rule that
/// leaves the enum out where it's known: that's for the program as written.
#[test]
fn a_json_names_case_written_with_its_enum_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "json_names_with_enum",
        r#"from std import json
from std.json import JsonNames

struct Player:
    display_name: str

def main(stdout: Stdout):
    text = json.dumps(Player(display_name="a"), names=JsonNames.CamelCase)
    stdout.print(text)
    got_value = json.loads[Player](text, names=JsonNames.CamelCase) except ParseError(): Player(display_name="b")
    stdout.print(got_value)
"#,
        "{\"displayName\": \"a\"}\nPlayer(display_name=\"a\")\n",
    )
}

/// `json.loads` finds which field a name is by comparing the name's bytes where they are in the
/// text, several at a time. Names that begin one another, names of each size the compare takes a
/// different way (1, 2 and 3 bytes, 8, 23, and past a header's room), a name one byte off, a
/// longer one, one with an escape and one that isn't ASCII each match or miss as they should, in
/// any order. A text that ends inside a name fails as a string that never ends, with nothing
/// read past it. An enum's cases, found the same way, do too.
#[test]
fn json_matches_a_fields_name_by_its_bytes_whatever_its_size_and_wherever_the_text_ends()
-> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("json_names_by_bytes", NAMES_BY_BYTES, NAMES_BY_BYTES_PRINTED)
}

/// `text_byte` reads an inline text's bytes in each of its header's three words, loaded where a
/// parameter is or shifted out of a local that's written: a number after 0 to 21 spaces is read
/// wherever it starts, to the text's 23rd byte, and a quoted text ending in each word is read
/// whole.
#[test]
fn json_reads_an_inline_texts_bytes_in_each_of_its_headers_words() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "json_inline_bytes",
        r#"from std import json

def main(stdout: Stdout):
    mut read = 0
    for spaces in range(22):
        text = " " * spaces + "7"
        number = json.loads[int](text) except ParseError(): 1000
        read += number
    stdout.print(read)
    letters = "abcdefghijklmnopqrstu"
    for size in [1, 7, 8, 15, 16, 21]:
        quoted = "\"" + letters[0:size] + "\""
        unquoted = json.loads[str](quoted) except ParseError(): "no"
        stdout.print(unquoted)
"#,
        "154\na\nabcdefg\nabcdefgh\nabcdefghijklmno\nabcdefghijklmnop\nabcdefghijklmnopqrstu\n",
    )
}

/// The program of [`json_matches_a_fields_name_by_its_bytes_whatever_its_size_and_wherever_the_text_ends`].
const NAMES_BY_BYTES: &str = r#"from std import json

struct Near:
    a: int
    ab: int
    abc: int
    abd: int

struct Wide:
    eight_by: int
    a_name_of_twenty_three_: int
    a_name_longer_than_a_header_holds: int
    a_name_longer_than_a_header_holdt: int
    grosse: int

enum Mode:
    On
    Once
    Onced
    Off

struct Switch:
    mode: Mode
    n: int

def near(stdout: Stdout, text: str):
    got_value = json.loads[Near](text) except why:
        stdout.print(f"no: {why.message()}")
        return
    stdout.print(got_value)
    return

def wide(stdout: Stdout, text: str):
    got_value = json.loads[Wide](text) except why:
        stdout.print(f"no: {why.message()}")
        return
    stdout.print(got_value)
    return

def switch(stdout: Stdout, text: str):
    got_value = json.loads[Switch](text) except why:
        stdout.print(f"no: {why.message()}")
        return
    stdout.print(got_value)
    return

def main(stdout: Stdout):
    # Names that begin one another, in order, out of order, and with space before the colon.
    near(stdout, "{\"a\": 1, \"ab\": 2, \"abc\": 3, \"abd\": 4}")
    near(stdout, "{\"abd\": 4, \"abc\": 3, \"ab\": 2, \"a\": 1}")
    near(stdout, "{\"abc\" : 3, \"a\"\t: 1, \"abd\"\n: 4, \"ab\" :2}")
    # A name that's one byte off, one that's longer, and one written with an escape.
    near(stdout, "{\"a\": 1, \"ab\": 2, \"abc\": 3, \"abe\": 4}")
    near(stdout, "{\"a\": 1, \"ab\": 2, \"abc\": 3, \"abdd\": 4}")
    near(stdout, "{\"a\": 1, \"ab\": 2, \"abc\": 3, \"ab\\u0064\": 4}")
    # The text ends inside a name, at each place.
    near(stdout, "{\"a\": 1, \"ab\": 2, \"abc\": 3, \"abd")
    near(stdout, "{\"a\": 1, \"ab\": 2, \"abc\": 3, \"ab")
    near(stdout, "{\"a\": 1, \"ab\": 2, \"abc\": 3, \"")
    near(stdout, "{\"a")
    # Names of 8 and 23 bytes, two past a header's room that differ in the last byte, and one
    # that isn't ASCII.
    wide(stdout, "{\"eight_by\": 1, \"a_name_of_twenty_three_\": 2, \"a_name_longer_than_a_header_holds\": 3, \"a_name_longer_than_a_header_holdt\": 4, \"grosse\": 5}")
    wide(stdout, "{\"grosse\": 5, \"a_name_longer_than_a_header_holdt\": 4, \"a_name_longer_than_a_header_holds\": 3, \"a_name_of_twenty_three_\": 2, \"eight_by\": 1}")
    wide(stdout, "{\"eight_by\": 1, \"a_name_of_twenty_three_\": 2, \"a_name_longer_than_a_header_holds\": 3, \"a_name_longer_than_a_header_holdu\": 4, \"grosse\": 5}")
    wide(stdout, "{\"eight_by\": 1, \"a_name_of_twenty_three_\": 2, \"a_name_longer_than_a_header_holds\": 3, \"a_name_longer_than_a_header_hold")
    wide(stdout, "{\"eight_by\": 1, \"a_name_of_twenty_three_\": 2, \"a_name_longer_than_a_header_holds\": 3, \"a_name_longer_than_a_header_holdt\": 4, \"größe\": 5}")
    # An enum's cases by name, which begin one another too.
    switch(stdout, "{\"mode\": \"On\", \"n\": 1}")
    switch(stdout, "{\"mode\": \"Once\", \"n\": 2}")
    switch(stdout, "{\"mode\": \"Onced\", \"n\": 3}")
    switch(stdout, "{\"mode\": \"Off\", \"n\": 4}")
    switch(stdout, "{\"mode\": \"Onc\", \"n\": 5}")
    switch(stdout, "{\"mode\": \"Oncede\", \"n\": 6}")
    switch(stdout, "{\"mode\": \"On")
    return
"#;

/// What [`NAMES_BY_BYTES`] prints.
const NAMES_BY_BYTES_PRINTED: &str = r#"Near(a=1, ab=2, abc=3, abd=4)
Near(a=1, ab=2, abc=3, abd=4)
Near(a=1, ab=2, abc=3, abd=4)
no: `Near` has no field "abe", but the text has one
no: `Near` has no field "abdd", but the text has one
Near(a=1, ab=2, abc=3, abd=4)
no: this string never ends, at line 1, column 29
no: this string never ends, at line 1, column 29
no: this string never ends, at line 1, column 29
no: this string never ends, at line 1, column 2
Wide(eight_by=1, a_name_of_twenty_three_=2, a_name_longer_than_a_header_holds=3, a_name_longer_than_a_header_holdt=4, grosse=5)
Wide(eight_by=1, a_name_of_twenty_three_=2, a_name_longer_than_a_header_holds=3, a_name_longer_than_a_header_holdt=4, grosse=5)
no: `Wide` has no field "a_name_longer_than_a_header_holdu", but the text has one
no: this string never ends, at line 1, column 87
no: `Wide` has no field "größe", but the text has one
Switch(mode=Mode.On, n=1)
Switch(mode=Mode.Once, n=2)
Switch(mode=Mode.Onced, n=3)
Switch(mode=Mode.Off, n=4)
no: `mode` is "Onc", which isn't a case of `Mode`
no: `mode` is "Oncede", which isn't a case of `Mode`
no: this string never ends, at line 1, column 10
"#;

#[test]
fn structs_tuples_and_formats_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "values",
        r#"struct Point:
    x: float
    y: float
    on: bool

struct Line:
    start: Point
    end: Point
    weight: int

def moved(p: Point, by: float) -> Point:
    mut q = p
    q.x = q.x + by
    return q

def nudge(ref p: Point):
    p.y = p.y + 1.0
    p.on = not p.on

def pair(n: int) -> (int, float):
    return (n + 1, float(n) / 2.0)

def main(stdout: Stdout):
    a = Point(x=1.0, y=2.0, on=True)
    b = moved(a, 0.5)
    stdout.print(a.x, b.x, a.on)
    mut c = b
    nudge(ref c)
    stdout.print(b.y, c.y, b.on, c.on)
    mut line = Line(start=a, end=c, weight=3)
    line.end.x = 9.5
    stdout.print(line.start.x, line.end.x, c.x, line.weight, line.end.on)
    mut points = [a, b]
    points[1].x = 7.0
    points.append(c)
    stdout.print(points[1].x, b.x, len(points), points[2].on)
    shown = points[0]
    points[0].y = -3.0
    stdout.print(shown.y, points[0].y)
    n, half = pair(5)
    stdout.print(n, half)
    flags = [True, False]
    stdout.print(flags[0], flags[-1])
    stdout.print(f"{half:.3f} and {n} at {a.x}")
"#,
    )
}

/// In a `test`, which holds no failure, a `with` block's cleanup is written in before each failure
/// in it: so a loop whose list fails to load, `for row in load_rows()?:`, still runs the cleanup,
/// whose `assert` says it ran. The loop keeps its `?` only where the block holds its failure.
#[test]
fn a_loop_whose_list_fails_to_load_in_a_test_runs_the_with_s_cleanup() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("loop_fails_to_load_in_a_test")?;
    let program = dir.join("loop_fails_to_load_in_a_test.fen");
    std::fs::write(&program, LOOP_FAILS_TO_LOAD_IN_A_TEST)?;
    let tested = fennec(&["test", &program.to_string_lossy()], &dir)?;
    std::fs::remove_dir_all(&dir)?;
    let said =
        format!("{}{}", String::from_utf8_lossy(&tested.stdout), String::from_utf8_lossy(&tested.stderr));
    assert!(said.contains("the left side is \"outer\" and the right side is \"the cleanup ran\""), "{said}");
    assert!(said.contains("0 passed, 1 failed"), "{said}");
    Ok(())
}

const LOOP_FAILS_TO_LOAD_IN_A_TEST: &str = r#"error Bad:
    pass

struct Door:
    name: str

def opened(name: str) -> with Door:
    door = Door(name=name)
    lend door except:
        assert name == "the cleanup ran"

def load_rows(n: int) -> list[int] fails Bad:
    if n < 0:
        fail Bad()
    return [n]

def main(stdout: Stdout):
    stdout.print("main")

test "a loop whose list fails to load runs the cleanup"():
    with opened("outer") as door:
        for row in load_rows(-1)?:
            assert row == 0
"#;

#[test]
fn looping_one_list_of_a_packed_copies_and_allocates_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "from std.collections import Packed\n\ndef main(stdout: Stdout):\n    mut packed = Packed[int]()\n    for n in range(100):\n        packed.append([n, n + 1, n + 2])\n";
    let building = counts_of("packed_built", &format!("{source}    stdout.print(len(packed))\n"))?;
    let looped = counts_of(
        "packed_looped",
        &format!(
            "{source}    mut total = 0\n    for _ in range(100):\n        for at in range(len(packed)):\n            for item in packed[at]:\n                total += item\n    stdout.print(total)\n"
        ),
    )?;
    // Reading a list goes through its items in place, and the loop over `packed[at]` fuses
    // into a plain loop: 10,000 reads copy and allocate nothing more than building did.
    for what in ["copies", "copied_bytes", "allocations", "allocated_bytes"] {
        assert_eq!(count(&looped, what), count(&building, what), "{what}: {building} / {looped}");
    }
    Ok(())
}

/// A list that's packed in native code, as it crosses to the JSON writer.
#[test]
fn json_of_packed_lists_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "json_packed",
        r#"from std import json

struct Scores:
    name: str
    points: list[int]
    rates: list[float]

def main(stdout: Stdout):
    stdout.print(json.dumps(Scores(name="a", points=[1, 2], rates=[0.5])))
    stdout.print(json.dumps([1, 2, 3]), json.dumps([[1], [2, 3], []]), json.dumps((1, [2])))
    stdout.print(json.dumps({"6": [6], "7": []}), json.dumps({"a": {"b": [1.5]}}))
"#,
    )
}

/// `json.dumps` of plain structs, lists, strings and ints, and `json.loads` reading a struct, a
/// list of plain structs, and failing on bad text, as pinned.
/// `json.dumps` writes into one text that grows in place, so writing twice as many items does
/// about twice the work, counted, not timed: each int's text was added to the writer's straight
/// from `str(value)`, which copied the whole text each time, so it allocated twice per item.
#[test]
fn json_dumps_grows_its_text_in_place() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let allocated = |count: usize| -> std::io::Result<(u64, u64)> {
        let source = format!(
            "from std import json\n\ndef main(stdout: Stdout):\n    items = [at for at in range({count})]\n    stdout.print(len(json.dumps(items)))\n    return\n"
        );
        let said = counts_of(&format!("json_dumps_linear_{count}"), &source)?;
        let number = |name: &str| {
            let mut words = said.split(' ');
            words.by_ref().find(|word| *word == name);
            words.next().and_then(|word| word.parse::<u64>().ok()).unwrap_or(u64::MAX)
        };
        Ok((number("allocations"), number("allocated_bytes")))
    };
    let (small, small_bytes) = allocated(10_000)?;
    let (big, big_bytes) = allocated(40_000)?;
    // A handful, whatever the count: the list, the text and its few regrowths.
    assert!(small < 100 && big < 100, "{small} and {big} allocations");
    // Four times the items take four times the bytes, and up to twice that where the longer text
    // has just doubled its room and the shorter one is about to. Copying the text for each item
    // made it sixteen times.
    assert!(big_bytes < small_bytes * 8, "{small_bytes} bytes, then {big_bytes}");
    Ok(())
}

/// A generic function writes a `T: Serializable` as JSON, and reads a `T: Deserializable`, each
/// copy natively as its own type: a struct, a struct holding a list, a list of ints, a list of
/// structs, and a struct read back.
const GENERIC_JSON: &str = r#"from std import json

struct Account:
    name: str

struct Note:
    title: str
    tags: list[str]

def answer[T: Serializable](status: int, value: T) -> str:
    return f"{status} {json.dumps(value)}"

def many[T: Serializable](values: list[T]) -> str:
    return json.dumps(values)

def back[T: Deserializable](text: str) -> T fails ParseError:
    return json.loads[T](text)?

def main(stdout: Stdout) fails ParseError:
    stdout.print(answer(201, value=Account(name="ash")))
    stdout.print(answer(200, value=Note(title="hi", tags=["a", "b"])))
    stdout.print(answer(200, value=[1, 2, 3]))
    stdout.print(many([Account(name="a"), Account(name="b")]))
    note = back[Note]("{\"title\": \"x\", \"tags\": [\"t\"]}")?
    stdout.print(note.title, len(note.tags))
    return
"#;

#[test]
fn a_type_parameter_bounded_to_be_saved_is_written_and_read_as_json_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "generic_json",
        GENERIC_JSON,
        "201 {\"name\": \"ash\"}\n200 {\"title\": \"hi\", \"tags\": [\"a\", \"b\"]}\n200 [1, 2, 3]\n[{\"name\": \"a\"}, {\"name\": \"b\"}]\nx 1\n",
    )
}

#[test]
fn json_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"from std import json

struct Item:
    name: str
    heals: int

struct Point:
    x: int
    y: int

struct Bag:
    items: list[Item]
    at: Point
    count = 0

def load(text: str) -> Bag fails ParseError:
    return json.loads[Bag](text)?

def main(stdout: Stdout):
    b = Bag(items=[Item(name="a", heals=1)], at=Point(x=1, y=2))
    text = json.dumps(b)
    stdout.print(text, json.dumps(b.at), json.dumps([1, 2]), json.dumps("q"), json.dumps(3))
    back = load(text) except ParseError(): Bag(items=[], at=Point(x=0, y=0))
    stdout.print(back.items[0].name, back.at.y, back.count)
    points = json.loads[list[Point]]("[{\"x\": 3, \"y\": 4}]") except ParseError(): []
    stdout.print(len(points), points[0].x)
    failed = load("{") except ParseError(): Bag(items=[], at=Point(x=9, y=9))
    stdout.print(failed.at.x)
"#;
    for (name, how) in [("json", &[][..]), ("json_release", &["--release"][..])] {
        let (ours, wanted) = both_built(name, source, how)?;
        assert_eq!(ours, wanted);
    }
    Ok(())
}

/// JSON read into dicts, by string, int, plain struct and tuple keys, and a dict a capability
/// gives back, as pinned. The variable is looked for by name in any case: Windows calls
/// it `Path`.
#[test]
fn json_into_dicts_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"from std import json

struct Spot:
    x: int
    y: int

def main(stdout: Stdout, env: Env):
    named = json.loads[dict[str, int]]("{\"ash\": 1, \"vex\": 3}") except ParseError(): {}
    stdout.print(named, named["vex"])
    levels = json.loads[dict[int, str]]("{\"1\": \"intro\", \"42\": \"boss\"}") except ParseError(): {}
    stdout.print(levels, levels[42])
    spots = {Spot(x=1, y=2): "tree", Spot(x=0, y=0): "rock"}
    back = json.loads[dict[Spot, str]](json.dumps(spots)) except ParseError(): {}
    stdout.print(back == spots, back[Spot(x=0, y=0)])
    wrong = json.loads[dict[str, int]]("[1, 2]") except ParseError(): {"none": 0}
    stdout.print(wrong)
    corners = {(0, 0): "start", (3, 4): "end"}
    got_value = json.loads[dict[(int, int), str]](json.dumps(corners)) except ParseError(): {}
    stdout.print(got_value, corners)
    placed = {(Spot(x=1, y=2), "a"): 1}
    got_value2 = json.loads[dict[(Spot, str), int]](json.dumps(placed)) except ParseError(): {}
    stdout.print((got_value2) == placed)
    stdout.print("PATH" in [name.upper() for name in env.all().keys()])
"#;
    for (name, how) in [("json_dicts", &[][..]), ("json_dicts_release", &["--release"][..])] {
        let (ours, wanted) = both_built(name, source, how)?;
        assert_eq!(ours, wanted);
    }
    Ok(())
}

/// `bytes` over TCP and UDP natively, against what was pinned: what isn't text, reads of none and
/// at the end, a packet's sender, timing out, a bad address and port, and looping over a socket.
const NETWORK_BYTES: &str = "\
from std.net import NetError

## A UDP socket on `port`, closed at once, to see how binding one goes.
def bound(net: Net, port: int) fails NetError:
    with net.udp(port=port)? as _:
        pass

def talk(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        with net.connect(\"127.0.0.1\", server.port, timeout=2s)? as client:
            with server.accept(timeout=2s)? as conn:
                client.write(bytes([0, 255, 10, 65]))?
                client.write(\"x\".encode())?
                data = conn.read(4, timeout=2s)?
                stdout.print(data, len(data), data[1])
                decode_value = conn.read(1, timeout=2s)?.decode() except InvalidValue(): \"\"
                stdout.print(decode_value)
                stdout.print(len(conn.read(0)?))
                client.close()
                stdout.print(len(conn.read(4, timeout=2s)?))
    with net.udp(port=0)? as first:
        with net.udp()? as second:
            first.send_to(\"ping\", f\"127.0.0.1:{second.port}\")?
            packet = second.receive(timeout=2s)?
            decode_value2 = packet.data.decode() except InvalidValue(): \"\"
            stdout.print(decode_value2, packet.sender.endswith(str(first.port)))
            second.send_to(bytes([1, 2, 3]), packet.sender)?
            answer = first.receive(timeout=2s)?
            stdout.print(answer.data, answer.data[0])
            _ = first.receive(timeout=20ms) except waited:
                stdout.print(waited.message())
                answer
            first.send_to(\"x\", \"no-such-host.invalid:9\") except unsent:
                stdout.print(unsent.message())
            first.send_to(\"last\", f\"127.0.0.1:{second.port}\")?
            for packet in second:
                decode_value3 = packet.data.decode() except InvalidValue(): \"\"
                stdout.print(decode_value3)
                second.close()

def main(net: Net, stdout: Stdout):
    mut talked_fine = True
    talk(net, stdout) except talked:
        stdout.print(talked.message())
        talked_fine = False
    if talked_fine:
        stdout.print(\"done\")
    bound(net, port=99999) except .NotFound() | .Refused() | .TimedOut() | .Closed | .Denied() | .Tls() | .Status() | .Other():
        pass
";

#[test]
fn bytes_and_packets_cross_the_real_network_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("network_bytes", NETWORK_BYTES)
}

/// `json=` sends a value as its JSON text, with `content-type: application/json` unless the call
/// says otherwise: a struct, a list with a type of its own, and a str, which is quoted.
#[test]
fn a_value_sent_as_json_reads_as_its_json_text() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = |port: u16| {
        format!(
            r#"from std.net import NetError

struct Draft:
    title: str
    tags: list[str]
    stars: int

def send(net: Net, stdout: Stdout) fails NetError:
    url = "http://127.0.0.1:{port}/notes"
    stdout.print(net.post(url, json=Draft(title="den", tags=["fox", "river"], stars=3))?.text())
    stdout.print(net.post(url, json=["a", "b"], headers={{"Content-Type": "application/vnd.mine+json"}})?.text())
    stdout.print(net.request("put", url, json="a \"quoted\" note")?.text())

def main(net: Net, stdout: Stdout):
    send(net, stdout) except error:
        stdout.print(error.message())
"#
        )
    };
    let wanted = "application/json {\"title\": \"den\", \"tags\": [\"fox\", \"river\"], \"stars\": 3}\n\
                  application/vnd.mine+json [\"a\", \"b\"]\n\
                  application/json \"a \\\"quoted\\\" note\"\n";
    let dir = folder("json_body")?;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    let program = dir.join("post.fen");
    std::fs::write(&program, source(port))?;
    let program = program.to_string_lossy().into_owned();
    let server = std::thread::spawn(move || echo_three_bodies(&listener));
    let executable = dir.join(format!("post{}", std::env::consts::EXE_SUFFIX));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = outcome(&Command::new(&executable).output_within()?);
    let answered = server.join().map_err(|_| std::io::Error::other("the test's server panicked"))?;
    assert!(answered.is_ok(), "{answered:?}, and the program said {ran:?}");
    assert_eq!(ran.0, wanted, "{}", ran.1);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Answers three requests, each with its content type, a space and its body.
fn echo_three_bodies(listener: &std::net::TcpListener) -> std::io::Result<()> {
    let deadline = std::time::Instant::now() + crate::executables::WALL_DEADLINE;
    for _ in 0..3 {
        let mut conn = next_connection(listener, deadline)?;
        let asked = whole_request(&mut conn)?;
        let (head, body) = asked.split_once("\r\n\r\n").unwrap_or_default();
        let kind = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map_or("none", |(_, kind)| kind.trim());
        let echoed = format!("{kind} {body}");
        let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{echoed}", echoed.len());
        std::io::Write::write_all(&mut conn, answer.as_bytes())?;
    }
    Ok(())
}

/// JSON and TOML of types that save themselves go through std's readers and writers in Fennec,
/// std's collections among them, so a program reading and writing them builds natively.
#[test]
fn json_and_toml_of_plain_types_go_through_std_in_fennec() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("formats-lean")?;
    let program = dir.join("formats.fen");
    std::fs::write(
        &program,
        "\
from std import json, toml
from std.collections import Deque, Grid, SortedMap, SortedSet

struct Spot:
    x: int
    tags: list[str]

struct Board:
    cells: Grid[int]
    scores: SortedMap[str, int]
    seen: SortedSet[int]
    queue: Deque[str]

def main(stdout: Stdout):
    text = json.dumps([Spot(x=1, tags=[\"a\"])])
    got_value = json.loads[list[Spot]](text) except ParseError(): []
    stdout.print(text, got_value)
    got_value2 = toml.loads[Spot](toml.dumps(Spot(x=2, tags=[]))) except ParseError(): Spot(x=0, tags=[])
    stdout.print(got_value2)
    board = Board(cells=Grid.of([[1, 2]]), scores=SortedMap.of([(\"b\", 2), (\"a\", 1)]), seen=SortedSet.of([3, 1]), queue=Deque.of([\"go\"]))
    saved = json.dumps(board)
    got_value3 = json.loads[Board](saved) except ParseError(): board
    stdout.print(saved, json.dumps(got_value3) == saved)
",
    )?;
    let executable = dir.join("formats");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "[{\"x\": 1, \"tags\": [\"a\"]}] [Spot(x=1, tags=[\"a\"])]\nSpot(x=2, tags=[])\n\
         {\"cells\": [[1, 2]], \"scores\": {\"a\": 1, \"b\": 2}, \"seen\": [1, 3], \"queue\": [\"go\"]} True\n"
    );
    Ok(())
}

/// A tuple holding a program's own type saves and loads: written alone in `loads`' brackets, as
/// `json.loads[(int, Parcel)]`, which is one type, not two; in a list; and in a tuple in a dict,
/// through JSON and `std.pack`.
#[test]
fn tuples_holding_a_programs_types_save_and_load_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by(
            "tuples_of_program_types",
            r#"from std import json, pack

struct Parcel:
    name: str

struct Shipment:
    legs: list[(int, Parcel)]
    by_name: dict[str, (Parcel, list[(int, Parcel)])]

def main(stdout: Stdout):
    one = json.loads[(int, Parcel)]("[1, {\"name\": \"x\"}]") except ParseError(): return
    stdout.print(one[1].name)
    shipment = Shipment(legs=[(1, Parcel(name="a"))], by_name={"k": (Parcel(name="b"), [(2, Parcel(name="c"))])})
    text = json.dumps(shipment)
    stdout.print(text)
    back = json.loads[Shipment](text) except ParseError(): return
    stdout.print(back == shipment)
    packed = pack.loads[Shipment](pack.dumps(shipment)) except ParseError(): return
    stdout.print(packed == shipment)
    pairs = json.loads[list[(Parcel, int)]]("[[{\"name\": \"d\"}, 4]]") except ParseError(): return
    stdout.print(pairs[0][0].name, pairs[0][1])
"#
        )?,
        "x\n{\"legs\": [[1, {\"name\": \"a\"}]], \"by_name\": {\"k\": [{\"name\": \"b\"}, [[2, {\"name\": \"c\"}]]]}}\nTrue\nTrue\nd 4\n"
    );
    Ok(())
}

/// The `serialize` and `deserialize` written for a program's types hold their names, types and
/// fields themselves, never their text: fields named by keywords, in a struct and in an enum's
/// case, a name given with `@serialize` that has quotes in it, a program's own `Delivery`, a
/// union, and tuples inside dicts all save and load back, through JSON and `std.pack`. Read back
/// as text, none of it built.
#[test]
fn saving_carries_any_name_type_and_field_through_unchanged() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by(
            "saving_any_name",
            r#"from std import json, pack

struct Circle:
    radius: int

struct Square:
    side: int

enum Move:
    Stay
    Step(if: int, for: str)

# The library has a `Delivery` too: this one is the program's own.
struct Delivery:
    if: int
    @serialize(name="the \"label\"")
    label: str
    sizes: dict[str, list[(int, str)]]
    shape: Circle | Square
    moves: list[Move]
    for = "all"
    note: str? = None

def main(stdout: Stdout):
    delivery = Delivery(if=3, label="box", sizes={"a": [(1, "one")]}, shape=Square(side=2), moves=[Move.Stay, Move.Step(if=1, for="x")])
    text = json.dumps(delivery)
    stdout.print(text)
    back = json.loads[Delivery](text) except ParseError(): return
    stdout.print(back == delivery, back.if, back.for, back.label, back.sizes["a"][0][1])
    packed = pack.loads[Delivery](pack.dumps(delivery)) except ParseError(): return
    stdout.print(packed == delivery)
    _ = json.loads[Delivery]("{\"if\": 1}") except why:
        stdout.print(why)
        return
"#
        )?,
        "{\"if\": 3, \"the \\\"label\\\"\": \"box\", \"sizes\": {\"a\": [[1, \"one\"]]}, \"shape\": {\"Square\": {\"side\": 2}}, \
         \"moves\": [\"Stay\", {\"Step\": {\"if\": 1, \"for\": \"x\"}}], \"for\": \"all\", \"note\": null}\n\
         True 3 all box one\nTrue\n`the \"label\"` is missing\n"
    );
    Ok(())
}

/// The functions that save and load a tuple hold its types themselves, never their text: tuples
/// inside lists of tuples of dicts, and an optional list inside a tuple, save and load back, and a
/// wrong one is refused naming the tuple as it's written.
#[test]
fn tuples_of_nested_generics_save_and_load_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by(
            "tuples_nested",
            r#"from std import json

struct Route:
    legs: list[(int, list[(str, dict[str, int])])]
    corner: (int, (str, list[int]?))

def main(stdout: Stdout):
    route = Route(legs=[(1, [("a", {"x": 2})])], corner=(3, ("b", None)))
    text = json.dumps(route)
    stdout.print(text)
    back = json.loads[Route](text) except ParseError(): return
    stdout.print(back == route)
    _ = json.loads[Route]("{\"legs\": [[1]], \"corner\": [1, [\"b\", null]]}") except why:
        stdout.print(why)
        return
"#
        )?,
        "{\"legs\": [[1, [[\"a\", {\"x\": 2}]]]], \"corner\": [3, [\"b\", null]]}\nTrue\n\
         `legs[0]` should be a (int, list[(str, dict[str, int])]), but it's a list\n"
    );
    Ok(())
}

/// The standard library's own types save by their fields: in a program's type, a union, a tuple, a
/// table and a generic type or function, beside a program's type by a library type's name. One that
/// holds a secret, as a `Certificate`, only loads, and one with a rule is held to it as it loads.
#[test]
fn the_librarys_own_types_save_by_their_fields() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("library_types_saved_every_way", LIBRARY_TYPES, LIBRARY_TYPES_SAVED)
}

const LIBRARY_TYPES: &str = r#"from std import json, pack
from std.collections import Table, TreeNode
from std.fs import Metadata
from std.log import LogLevel
from std.math import Vec2
from std.net import Certificate, Packet
from std.path import Path
from std.re import Match, Regex

struct Vec3:
    word: str
    at: Vec2

struct Site:
    name: str
    cert: Certificate

struct Mixed:
    either: Vec2 | Path | int
    names: Regex
    found: Match?
    by_place: dict[str, list[(Vec2, Path)]]
    items: Table[Vec3]
    level = LogLevel.Warn

struct Holder[T]:
    held: T
    more: list[T]

def there_and_back[T: Serializable & Deserializable](value: T) -> T fails ParseError:
    from_json = json.loads[T](json.dumps(value))?
    return pack.loads[T](pack.dumps(from_json))?

def main(stdout: Stdout) fails ParseError:
    mut items = Table[Vec3]()
    _ = items.add(Vec3("own", Vec2(1.0, y=2.0)))
    mixed = Mixed(Path("a/b"), names=Regex("a+"), found=Regex("a+").search("caat"), by_place={"x": [(Vec2(), Path("c"))]}, items=items)
    stdout.print(json.dumps(mixed))
    again = there_and_back(mixed)?
    stdout.print(json.dumps(again) == json.dumps(mixed), len(again.names.find_all("aa a")))
    stdout.print(there_and_back(Holder(Vec2(0.5), more=[Vec2(1.5)]))?)
    stdout.print(there_and_back(TreeNode(Path("t")))?.value, there_and_back(Packet(bytes([7]), sender="a"))?)
    stdout.print(there_and_back(Metadata(3, is_file=True, is_dir=False))?)
    either: list[Vec2 | Path] = [Path("p"), Vec2(2.0)]
    stdout.print(json.dumps(either), there_and_back(either)?)
    site = json.loads[Site]("""{"name": "a", "cert": {"chain": "c", "key": "k"}}""")?
    stdout.print(site.name, site.cert.chain, site.cert.key.expose_secret())
    rule = json.loads[Regex]("""{"pattern": "("}""") except why:
        stdout.print(why)
        Regex("b")
    stdout.print(rule.pattern, len(pack.dumps(Vec2(), exact=True)))
"#;

const LIBRARY_TYPES_SAVED: &str = r#"{"either": {"Path": {"text": "a/b"}}, "names": {"pattern": "a+"}, "found": {"text": "aa", "start": 1, "end": 3, "groups": []}, "by_place": {"x": [[{"x": 0.0, "y": 0.0}, {"text": "c"}]]}, "items": [{"word": "own", "at": {"x": 1.0, "y": 2.0}}], "level": "Warn"}
True 2
Holder(held=Vec2(x=0.5, y=0.0), more=[Vec2(x=1.5, y=0.0)])
Path(text="t") Packet(data=bytes([7]), sender="a")
Metadata(size=3, is_file=True, is_dir=False)
[{"Path": {"text": "p"}}, {"Vec2": {"x": 2.0, "y": 0.0}}] [Path(text="p"), Vec2(x=2.0, y=0.0)]
a c k
in the text, Regex.pattern is "(", which breaks its `where` rule `is_regex(pattern)`, at line 1, column 1
b 32
"#;

/// A tuple holding a type parameter, saved in a generic function, saves as what each call gives it,
/// from a generic function that hands its own on, a method of a generic type and a nested function.
#[test]
fn a_tuple_of_a_type_parameter_saves_as_what_each_call_gives() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "tuples_of_a_type_parameter",
        r#"from std import json, pack, toml

struct Ranked[A]:
    pairs: list[(A, int)]

    def packed[B: Serializable & Deserializable](self, other: B) -> int:
        return len(pack.dumps([(other, True)]))

def back[T: Serializable & Deserializable](item: T) -> list[(T, int)] fails ParseError:
    text = json.dumps([(item, 1)])
    def again(more: T) -> list[(T, int)] fails ParseError:
        return json.loads[list[(T, int)]](text)? + [(more, 2)]
    return again(item)?

def wrapped[U: Serializable & Deserializable](item: U) -> str fails ParseError:
    kept = Ranked([([item], 3)])
    return json.dumps(kept) + json.dumps(back([item])?) + toml.dumps({"at": [(item, 1.5)]})

def main(stdout: Stdout) fails ParseError:
    stdout.print(back("a")?, back(2.5)?)
    stdout.print(wrapped("b")?, wrapped((1, no("x")))?)
    stdout.print(Ranked([(1, 2)]).packed("text") > 0)

def no(word: str) -> bool:
    return word == ""
"#,
        r#"[("a", 1), ("a", 2)] [(2.5, 1), (2.5, 2)]
{"pairs": [[["b"], 3]]}[[["b"], 1], [["b"], 2]]at = [["b", 1.5]]
 {"pairs": [[[[1, false]], 3]]}[[[[1, false]], 1], [[[1, false]], 2]]at = [[[1, false], 1.5]]

True
"#,
    )
}

/// A tuple saves as an array of its items, as in Python's `json.dumps`, and loads back, through
/// std's readers and writers in Fennec: in a list, in a field, inside
/// another tuple, in an enum's case, as a dict's and a `SortedMap`'s keys, with an item that's
/// always `None`, and through TOML and `std.pack` too. An array of the wrong length doesn't load.
#[test]
fn tuples_save_and_load_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("tuples-lean")?;
    let program = dir.join("tuples.fen");
    std::fs::write(
        &program,
        "\
from std import json, pack, toml
from std.collections import SortedMap

enum Order:
    Hold
    Move(to: (int, int))

struct Path:
    steps: list[(int, str)]
    at: (int, (int, int))

def main(stdout: Stdout):
    path = Path(steps=[(1, \"a\"), (2, \"b\")], at=(3, (4, 5)))
    text = json.dumps(path)
    stdout.print(text)
    got_value = json.loads[Path](text) except ParseError(): Path(steps=[], at=(0, (0, 0)))
    stdout.print(got_value)
    orders = [Order.Hold, Order.Move(to=(2, 3))]
    orders_back = json.loads[list[Order]](json.dumps(orders)) except ParseError(): []
    stdout.print(json.dumps(orders), orders_back == orders)
    corners = {(0, 0): \"start\", (3, 4): \"end\"}
    corners_back = json.loads[dict[(int, int), str]](json.dumps(corners)) except ParseError(): {}
    stdout.print(json.dumps(corners), corners_back == corners)
    mut by_side = SortedMap[(int, int), str]()
    by_side[(2, 0)] = \"b\"
    by_side[(1, 0)] = \"a\"
    stdout.print(json.dumps(by_side))
    stdout.print(json.dumps((1, None, \"x\")))
    got_value2 = json.loads[list[(int, int)]](\"[[1, 2, 3]]\") except ParseError(): [(0, 0)]
    stdout.print(got_value2)
    got_value3 = toml.loads[Path](toml.dumps(path)) except ParseError(): path
    stdout.print((got_value3) == path)
    got_value4 = pack.loads[Path](pack.dumps(path)) except ParseError(): Path(steps=[], at=(0, (0, 0)))
    stdout.print((got_value4) == path)
",
    )?;
    let executable = dir.join("tuples");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "{\"steps\": [[1, \"a\"], [2, \"b\"]], \"at\": [3, [4, 5]]}\n\
         Path(steps=[(1, \"a\"), (2, \"b\")], at=(3, (4, 5)))\n\
         [\"Hold\", {\"Move\": {\"to\": [2, 3]}}] True\n\
         [[[0, 0], \"start\"], [[3, 4], \"end\"]] True\n\
         [[[1, 0], \"a\"], [[2, 0], \"b\"]]\n\
         [1, null, \"x\"]\n\
         [(0, 0)]\n\
         True\n\
         True\n"
    );
    Ok(())
}

/// A tuple of a kit module's type, written with its module's name, and of an optional item, saves
/// and loads natively: the checker and lowering name its functions from the same type.
#[test]
fn tuples_of_a_kit_s_types_save_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("tuples-kit")?;
    std::fs::create_dir_all(dir.join("src"))?;
    std::fs::write(dir.join("kit.toml"), "name = \"marks\"\nversion = \"0.1.0\"\nfennec = \"0.0.1\"\n")?;
    std::fs::write(
        dir.join("src/shapes.fen"),
        "\
export struct Spot:
    x: int

export struct Held:
    pair: (Spot, (int?, str))
",
    )?;
    std::fs::write(
        dir.join("src/main.fen"),
        "\
import shapes
from shapes import Spot
from std import json, pack

# Each optional comes from here: a list of `(Spot, int)` widened to `(Spot, int?)` isn't lowered
# yet.
def counted(n: int) -> int?:
    if n > 0:
        return n
    return None

def main(stdout: Stdout):
    marks: list[(Spot, int?)] = [(Spot(x=1), counted(2)), (Spot(x=3), counted(0))]
    text = json.dumps(marks)
    stdout.print(text)
    marks_back = json.loads[list[(Spot, int?)]](text) except ParseError(): []
    stdout.print(marks_back == marks)
    held = shapes.Held(pair=(Spot(x=5), (counted(0), \"a\")))
    saved = json.dumps(held)
    held_back = json.loads[shapes.Held](saved) except ParseError(): held
    stdout.print(saved, held_back == held)
    packed_back = pack.loads[shapes.Held](pack.dumps(held)) except ParseError(): shapes.Held(pair=(Spot(x=0), (counted(1), \"\")))
    stdout.print(packed_back == held)
",
    )?;
    let executable = dir.join("marks");
    let built = crate::executables::fennec_command()
        .args(["build", &dir.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", dir.join("home"))
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "[[{\"x\": 1}, 2], [{\"x\": 3}, null]]\n\
         True\n\
         {\"pair\": [{\"x\": 5}, [null, \"a\"]]} True\n\
         True\n"
    );
    Ok(())
}

/// A tuple saved only through `std.pack`, with nothing routed through JSON, saves natively: its
/// saving isn't trimmed away as unreached. And one saved before what holds it is known, `pairs`
/// here until its `append`, is what it holds once the check is done.
#[test]
fn a_tuple_saved_only_through_pack_saves_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("tuples-later")?;
    let program = dir.join("later.fen");
    std::fs::write(
        &program,
        "\
from std import pack

def main(stdout: Stdout):
    mut pairs = []
    saved = pack.dumps(pairs)
    pairs.append((1, \"a\"))
    stdout.print(pairs, len(saved) > 0, len(pack.dumps(pairs)) > len(saved))
",
    )?;
    let executable = dir.join("later");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "[(1, \"a\")] True True\n");
    Ok(())
}

/// The reading half: a list of tuples saved through `std.pack` reads back as itself natively,
/// empty or not, with negative numbers and text that isn't ASCII, and bytes of another type
/// fail to read rather than reading as something. It's a program of its own, since `loads`
/// names its type and would settle what the program above leaves to be settled.
#[test]
fn a_list_of_tuples_reads_back_through_pack_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("tuples-loaded")?;
    let program = dir.join("loaded.fen");
    std::fs::write(
        &program,
        "\
from std import pack

def main(stdout: Stdout):
    pairs: list[(int, str)] = [(1, \"a\"), (-7, \"fén\"), (0, \"\")]
    empty: list[(int, str)] = []
    back = pack.loads[list[(int, str)]](pack.dumps(pairs)) except ParseError(): []
    stdout.print(back, back == pairs)
    got_value = pack.loads[list[(int, str)]](pack.dumps(empty)) except ParseError(): pairs
    stdout.print((got_value) == empty)
    got_value2 = pack.loads[list[(int, str)]](pack.dumps([1, 2])) except ParseError(): empty
    stdout.print((got_value2) == empty)
",
    )?;
    let executable = dir.join("loaded");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "[(1, \"a\"), (-7, \"fén\"), (0, \"\")] True\nTrue\nTrue\n",
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    Ok(())
}

/// Native JSON and TOML write and read what was pinned, and fail with the same messages: a
/// field left out, a value of the wrong type, a key no field has, inside and outside, and text
/// that isn't JSON.
#[test]
fn native_json_and_toml_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "native_formats",
        r#"from std import json, toml

enum Kind:
    Fox
    Owl(wise: bool)

struct Spot:
    x: int
    y = 2.5

struct Unit:
    name: str
    level: int
    kind: Kind
    pet: str?
    at: Spot
    tags: list[str]
    stats: dict[str, int]

def said[T](run: () -> T fails ParseError) -> str:
    _ = run() except why:
        return why.message()
    return "read"

def main(stdout: Stdout):
    ash = Unit(name="Ash \"the\" fox\n", level=3, kind=.Owl(wise=True), pet=None, at=Spot(x=1), tags=["a", "é"], stats={"hp": 10})
    text = json.dumps(ash)
    stdout.print(text)
    stdout.print(json.dumps([ash, ash], indent=2))
    back = json.loads[Unit](text) except ParseError(): ash
    stdout.print(back == ash, json.dumps(back) == text)
    stdout.print(said(() => json.loads[Unit]("{\"name\": \"a\"}")?))
    stdout.print(said(() => json.loads[Unit]("{\"name\": 1, \"level\": 2}")?))
    stdout.print(said(() => json.loads[Unit]("{\"name\": \"a\", \"at\": {\"x\": 1, \"z\": 2}, \"extra\": 1}")?))
    stdout.print(said(() => json.loads[Unit]("[1, 2")?))
    stdout.print(said(() => json.loads[list[int]]("[1, \"two\"]")?))
    got_value = json.loads[Spot]("{\"x\": 1, \"x\": 2}") except ParseError(): Spot(x=0)
    stdout.print(got_value)
    spot_text = toml.dumps(Spot(x=4))
    stdout.print(spot_text)
    got_value2 = toml.loads[Spot](spot_text) except ParseError(): Spot(x=0)
    stdout.print(got_value2)
    stdout.print(said(() => toml.loads[Spot]("x = \"a\"")?))
"#,
    )
}

/// What a failed JSON read says: a key given twice whose first value doesn't fit fails there,
/// rather than reading the last value, and with two fields of the wrong type, the first in the
/// text is named, not the first the type declares. The reference evaluator says the same.
#[test]
fn json_fails_on_a_repeated_key_that_misfits_and_names_the_first_wrong_field_in_the_text()
-> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "native_json_differences",
        r#"from std import json

struct Spot:
    x: int
    y = 2.5

def said(run: () -> Spot fails ParseError) -> str:
    _ = run() except why:
        return why.message()
    return "read"

def main(stdout: Stdout):
    stdout.print(said(() => json.loads[Spot]("{\"x\": \"one\", \"x\": 2}")?))
    stdout.print(said(() => json.loads[Spot]("{\"y\": \"no\", \"x\": \"one\"}")?))
"#,
        "`x` should be an int, but it's a str\n`y` should be a float, but it's a str\n",
    )
}

/// A field holding a union is written tagged with its member, as the language says.
#[test]
fn json_tags_a_field_holding_a_union_with_its_member() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "native_json_union_tags",
        r"from std import json

struct Circle:
    radius: float

struct Scene:
    main: Circle | int

def main(stdout: Stdout):
    stdout.print(json.dumps(Scene(main=Circle(radius=1.5))))
",
        "{\"main\": {\"Circle\": {\"radius\": 1.5}}}\n",
    )
}

/// TOML writes a struct with an optional or an enum field, as `toml.loads` reads one (std audit,
/// 2026-11-29). A field that's `None` has its key left out, which reads back as `None`, and a
/// case is its name, or a table of its fields under its name. Before, both were compile errors.
#[test]
fn toml_writes_optional_and_enum_fields() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("toml_optional_enum")?;
    let program = dir.join("saved.fen");
    std::fs::write(
        &program,
        r#"from std import toml

enum Kind:
    Plain
    Fancy

enum Shape:
    Dot
    Circle(radius: float)

struct Inner:
    name: str
    size: int? = None

struct Settings:
    port: int?
    kind: Kind
    shape: Shape
    inner: Inner?

def main(stdout: Stdout):
    for settings in [
        Settings(port=None, kind=.Plain, shape=.Dot, inner=None),
        Settings(port=80, kind=.Fancy, shape=.Circle(radius=1.5), inner=Inner(name="a", size=None)),
    ]:
        text = toml.dumps(settings)
        stdout.print(text)
        back = toml.loads[Settings](text) except why:
            stdout.print(why.message())
            settings
        stdout.print(back == settings)
"#,
    )?;
    let executable = dir.join("saved");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "kind = \"Plain\"\nshape = \"Dot\"\n\nTrue\n\
         port = 80\nkind = \"Fancy\"\n\n[shape.Circle]\nradius = 1.5\n\n[inner]\nname = \"a\"\n\nTrue\n"
    );
    Ok(())
}

/// `bytes` are written as standard base64 natively, padded with `=`, and read back; text that
/// isn't base64 says so.
#[test]
fn native_json_and_toml_write_bytes_as_base64() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("bytes_base64")?;
    let program = dir.join("blob.fen");
    std::fs::write(
        &program,
        r#"from std import json, toml

struct Blob:
    data: bytes

def main(stdout: Stdout):
    for size in range(5):
        mut items = list[int]()
        for at in range(size):
            items.append(250 + at)
        blob = Blob(data=bytes(items))
        text = json.dumps(blob)
        back = json.loads[Blob](text) except ParseError(): Blob(data=bytes([]))
        stdout.print(text, back.data == blob.data)
    stdout.print(toml.dumps(Blob(data="hello".encode())))
    _ = json.loads[Blob]("{\"data\": \"ab=c\"}") except bad:
        stdout.print(bad.message())
        Blob(data=bytes([]))
"#,
    )?;
    let executable = dir.join("blob");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "{\"data\": \"\"} True\n{\"data\": \"+g==\"} True\n{\"data\": \"+vs=\"} True\n\
         {\"data\": \"+vv8\"} True\n{\"data\": \"+vv8/Q==\"} True\ndata = \"aGVsbG8=\"\n\n\
         `data` should be bytes, written in base64\n"
    );
    Ok(())
}

/// TOML takes time in proportion to its size to read, however its tables are laid out. Each
/// `[[name]]`, each key under a header and each dotted key copied the table it went into, so these
/// 3,000 of each copied 1 GB, and finding a key looked through every key before it, so 500,000
/// keys in one table took minutes. Now a table is changed where it is and finds a key in one
/// lookup: what's copied is a few bytes, and the keys take a fraction of their 20 seconds of CPU
/// time. Found by fuzzing `std.toml` with large documents.
#[test]
fn toml_reads_many_tables_and_keys_in_time_in_proportion_to_its_size() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("toml_many")?;
    std::fs::write(dir.join("toml_many_tables.fen"), TOML_MANY_TABLES)?;
    let (printed, counts) = printed_and_counts(&dir, "toml_many_tables", &[])?;
    assert_eq!(printed, "3000 2999 3000 2999 3000 2999\n");
    let copied = counts.split(' ').skip_while(|word| *word != "copied_bytes").nth(1);
    let copied: u64 = copied.and_then(|bytes| bytes.parse().ok()).unwrap_or(u64::MAX);
    assert!(copied < 1_000_000, "{counts}");
    let program = dir.join("toml_many_keys.fen");
    std::fs::write(&program, TOML_MANY_KEYS)?;
    let executable = dir.join("toml_many_keys");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_before(std::time::Duration::from_secs(20))?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "500000 499999\n");
    Ok(())
}

/// 3,000 dotted keys, `[[entries]]` and keys under `[table]`, read and checked.
const TOML_MANY_TABLES: &str = r#"from std import toml

struct Entry:
    number: int

struct Deeper:
    under: dict[str, int]

struct Many:
    entries: list[Entry]
    table: dict[str, int]
    dotted: Deeper

def main(stdout: Stdout):
    mut text = ""
    for count in range(3000):
        text += f"dotted.under.k{count} = {count}\n"
    for count in range(3000):
        text += f"[[entries]]\nnumber = {count}\n"
    text += "[table]\n"
    for count in range(3000):
        text += f"k{count} = {count}\n"
    many = toml.loads[Many](text) except why:
        stdout.print(f"{why}")
        return
    stdout.print(
        len(many.entries),
        many.entries[2999].number,
        len(many.table),
        many.table["k2999"],
        len(many.dotted.under),
        many.dotted.under["k2999"],
    )
"#;

/// 500,000 keys in one table.
const TOML_MANY_KEYS: &str = r#"from std import toml

def main(stdout: Stdout):
    mut text = ""
    for count in range(500000):
        text += f"k{count} = {count}\n"
    found = toml.loads[dict[str, int]](text) except why:
        stdout.print(f"{why}")
        return
    stdout.print(len(found), found["k499999"])
"#;

/// JSON and TOML refuse what they'd have to guess at, rather than loading something the text
/// didn't say: a number too big for a float, a struct's field given twice, a dict's int key
/// written any way but its plain digits, and a key that isn't in quotes.
#[test]
fn json_and_toml_refuse_what_they_would_have_to_guess_at() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "json_strict",
        r#"from std import json, toml

struct Point:
    x: int
    y = 0

def said[T](run: () -> T fails ParseError) -> str:
    _ = run() except ParseError():
        return "refused"
    return "loaded"

def main(stdout: Stdout):
    stdout.print(said(() => json.loads[float]("1e400")?), said(() => json.loads[float]("-1e400")?), said(() => json.loads[float]("1e300")?))
    stdout.print(said(() => toml.loads[dict[str, float]]("a = 1e400\n")?), said(() => toml.loads[dict[str, float]]("a = 1e300\n")?))
    stdout.print(said(() => json.loads[Point]("{\"x\": 1, \"x\": 2}")?), said(() => json.loads[Point]("{\"x\": 1, \"y\": 2}")?))
    for key in ["1", "-1", "+1", "01", " 1"]:
        stdout.print(said(() => json.loads[dict[int, int]](f"{{\"{key}\": 2}}")?))
    stdout.print(said(() => json.loads[dict[int, int]]("{1: 2}")?))
"#,
    )?;
    assert_eq!(
        printed,
        "refused refused loaded\nrefused loaded\nrefused loaded\nloaded\nloaded\nrefused\nrefused\nrefused\nrefused\n"
    );
    Ok(())
}

/// CSV that `csv.dumps` writes reads back as the rows it was given: a first field starting with
/// a byte order mark keeps it, rather than `loads` taking it for the text's, and a row with no
/// fields, which CSV can't write, is refused rather than lost. Found by fuzzing `std.csv` (`fennec-fuzz run csv`).
#[test]
fn csv_dumps_writes_what_loads_reads_back_as_the_same_rows() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "csv_round_trip",
        r#"from std import csv

def back(rows: list[list[str]]) -> str:
    text = csv.dumps(rows) except InvalidValue(): return "refused"
    read = csv.loads(text) except ParseError():
        return "False"
    return str(read == rows)

def main(stdout: Stdout):
    stdout.print(back([["﻿a", "b"]]), back([["﻿"]]), back([["a"], [], ["b"]]))
"#,
    )?;
    assert_eq!(printed, "True True refused\n");
    Ok(())
}

/// Only the first U+FEFF of CSV text is its byte order mark: a second is the first field's own
/// character, which `csv.loads` keeps. Found by fuzzing `std.csv` (`fennec-fuzz run csv`).
#[test]
fn csv_reads_only_the_first_byte_order_mark() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "csv_two_marks",
        r#"from std import csv

def main(stdout: Stdout):
    rows = csv.loads("﻿﻿a,b\n﻿c") except ParseError():
        stdout.print("refused")
        return
    stdout.print(rows == [["﻿a", "b"], ["﻿c"]])
"#,
    )?;
    assert_eq!(printed, "True\n");
    Ok(())
}

/// `fennec update` locks the layouts a kit saves in `pack.lock`. A locked type's values are then
/// written without their layout, as short as before layouts, and the next version of the type
/// reads them by the locked layout's names. Without the lock, they'd be refused. `fennec check`
/// warns about a version that couldn't load what was locked, and is quiet about one that can.
#[test]
fn pack_lock_leaves_the_layout_out_and_the_next_version_reads_by_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("pack_lock")?;
    let kit = dir.join("saver");
    std::fs::create_dir_all(kit.join("src"))?;
    std::fs::write(
        kit.join("kit.toml"),
        "name = \"saver\"\nversion = \"0.1.0\"\nfennec = \"0.0.1\"\n\n[dependencies]\n",
    )?;
    let main = kit.join("src/main.fen");
    // Run in the kit's folder, as `fennec update` updates the kit it's in.
    let in_kit = |args: &[&str]| {
        crate::executables::fennec_command()
            .args(args)
            .current_dir(&kit)
            .env("FENNEC_HOME", &dir)
            .output_before(FENNEC_DEADLINE)
    };
    let ran = |source: &str| -> std::io::Result<String> {
        std::fs::write(&main, source)?;
        let out = in_kit(&["run", "."])?;
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let first = "from std import pack\n\nstruct Entry:\n    path: str\n    size: int\n\ndef main(fs: Fs, stdout: Stdout) fails IoError:\n    data = pack.dumps(Entry(path=\"a.txt\", size=12))\n    fs.write_bytes(\"entry.pack\", data)?\n    stdout.print(len(data))\n";
    let long = ran(first)?;
    let updated = in_kit(&["update"])?;
    let said = String::from_utf8_lossy(&updated.stdout).into_owned();
    let lock = std::fs::read_to_string(kit.join("pack.lock"))?;
    let short = ran(first)?;
    let next = "from std import pack\n\nstruct Entry:\n    path: str\n    size: float\n    tags = list[str]()\n\ndef main(fs: Fs, stdout: Stdout) fails IoError:\n    found = pack.loads[Entry](fs.read_bytes(\"entry.pack\")?) except error:\n        stdout.print(error.message())\n        return\n    stdout.print(found.path, found.size, found.tags)\n";
    let read = ran(next)?;
    // A version that can't load what was locked says so as it's checked, without failing.
    let breaking = "from std import pack\n\nstruct Entry:\n    path: str\n    size: str\n    rank: int\n    note = \"\"\n\ndef main(stdout: Stdout):\n    stdout.print(len(pack.dumps(Entry(path=\"a\", size=\"1\", rank=2))))\n";
    std::fs::write(&main, breaking)?;
    let checked = in_kit(&["check", "."])?;
    let warned = String::from_utf8_lossy(&checked.stderr).into_owned();
    std::fs::write(&main, next)?;
    let quiet = in_kit(&["check", "."])?;
    std::fs::remove_file(kit.join("pack.lock"))?;
    let unlocked = ran(next)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!((long.as_str(), short.as_str()), ("37\n", "19\n"));
    assert!(said.contains("locked 1 layout in pack.lock"), "{said}");
    assert_eq!(lock.lines().count(), 1, "{lock}");
    assert!(lock.ends_with(" Entry S 2 path s size i\n"), "{lock}");
    assert!(checked.status.success(), "{warned}");
    assert_eq!(
        warned,
        "warning: `Entry.size` was saved as an int, which it can't load as now\n\
         warning: `Entry.rank` has no default, and data saved before it doesn't have one\n"
    );
    assert_eq!(String::from_utf8_lossy(&quiet.stderr), "");
    assert_eq!(read, "a.txt 12.0 []\n");
    assert_eq!(unlocked, "this was packed from a different `Entry`, at byte 4\n");
    Ok(())
}

/// What the next test builds: a round trip, then bytes `std.pack` should refuse.
const PACK_MESSAGES: &str = r#"from std import pack
from std.pack import Limits

enum Kind:
    Soldier
    Archer(range: int)
    Medic

struct Item:
    name: str
    weight = 1.5

struct Place:
    x: int
    y: int

struct Unit:
    name: str
    health: int
    kind: Kind
    at: Place
    items: list[Item]
    target: int? = None
    tags = dict[str, int]()
    alive = True

struct Guarded:
    points: int where points >= 0

struct Link:
    next: Link? = None

def said[T](run: () -> T fails ParseError) -> str:
    _ = run() except error:
        return error.message()
    return "loaded"

def changed(data: bytes, at: int, to: int) -> bytes:
    mut items = list[int]()
    for b in range(len(data)):
        items.append(to if b == at else data[b])
    return bytes(items)

## Where the value starts: after the header, and the layout saved with it.
def body(data: bytes) -> int:
    mut at = 12
    mut n = 0
    mut shift = 0
    while data[at] >= 128:
        n = n | ((data[at] & 127) << shift)
        shift += 7
        at += 1
    return at + 1 + (n | (data[at] << shift))

def main(stdout: Stdout):
    units = [
        Unit(name="ash", health=10, kind=.Soldier, at=Place(x=0, y=-3), items=[Item(name="axe", weight=2.25)]),
        Unit(
            name="vëx",
            health=9223372036854775807,
            kind=.Archer(range=7),
            at=Place(x=-9223372036854775807 - 1, y=1),
            items=[],
            target=3,
            tags={"a": 1, "b": -1},
        ),
        Unit(name="", health=0, kind=.Medic, at=Place(x=1, y=2), items=[Item(name="x"), Item(name="y")], alive=False),
    ]
    data = pack.dumps(units)
    back = pack.loads[list[Unit]](data) except ParseError(): []
    stdout.print(len(data), back == units, back[1].name, back[1].at.x, back[1].tags, back[0].items[0].weight)
    got_value = pack.loads[float](pack.dumps(-0.1)) except ParseError(): 0.0
    got_value2 = pack.loads[str](pack.dumps("")) except ParseError(): "x"
    stdout.print(got_value, got_value2)
    stdout.print(said(() => pack.loads[list[Place]](data)?))
    stdout.print(said(() => pack.loads[list[Unit]](data[0:len(data) - 1])?))
    stdout.print(said(() => pack.loads[int](bytes([1, 2, 3]))?))
    stdout.print(said(() => pack.loads[int](pack.dumps(5) + bytes([0]))?))
    stdout.print(said(() => pack.loads[str](pack.dumps("hello world"), limits=Limits(length=4))?))
    mut deep = Link()
    for _ in range(10):
        deep = Link(next=deep)
    stdout.print(said(() => pack.loads[Link](pack.dumps(deep), limits=Limits(depth=4))?), said(() => pack.loads[Link](pack.dumps(deep))?))
    medic = pack.dumps(Kind.Medic)
    stdout.print(said(() => pack.loads[Kind](changed(medic, at=body(medic), to=9))?))
    truth = pack.dumps(True)
    stdout.print(said(() => pack.loads[bool](changed(truth, at=body(truth), to=2))?))
    one = pack.dumps(Guarded(points=1))
    # The points, 1, are the zigzag byte 2, and 1 is -1.
    stdout.print(said(() => pack.loads[Guarded](changed(one, at=body(one), to=1))?))
"#;

/// `std.pack` reads back what it wrote, ints at both ends, a name that isn't ASCII, a case with
/// data and a dict among them, and says why bytes don't load: a type needing a field they lack, bytes
/// that end too soon or go on past it, ones it didn't write, a length or a depth over the
/// limit, a case or a bool that doesn't exist, and a `where` rule broken.
#[test]
fn pack_reads_back_what_it_wrote_and_says_why_other_bytes_do_not_load() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("pack_messages", PACK_MESSAGES)?;
    assert_eq!(
        printed,
        "245 True vëx -9223372036854775808 {\"a\": 1, \"b\": -1} 2.25\n-0.1 \n`x` isn't in the data, and has no default, at byte 177\nthe data ends too soon, at byte 244\nthese aren't bytes `std.pack` wrote, at byte 0\nthere's more after the value, at byte 15\na length is over the limit of 4, at byte 14\nit nests deeper than the limit of 4, at byte 31 loaded\n`Kind` has no case 9, at byte 51\na bool should be 0 or 1, at byte 14\nGuarded.points is -1, which breaks its `where` rule `points >= 0`, at byte 26\n"
    );
    Ok(())
}

/// What the next test builds: loads of good bytes truncated, changed and replaced.
const PACK_FUZZ: &str = r#"from std import pack
from std.pack import Limits

enum Shape:
    Dot
    Circle(radius: float)
    Box(width: int, height: int)

struct Node:
    name: str
    shape: Shape
    data: bytes
    weights: list[float]
    names: dict[str, int]
    next: Node? = None

## A number from the last, the same every run.
def step(seed: int) -> int:
    return (seed * 1103515245 + 12345) % 2147483648

def tried(data: bytes, limits: Limits) -> int:
    _ = pack.loads[Node](data, limits=limits) except ParseError():
        return 0
    return 1

## Where the value starts: after the header, and the layout saved with it.
def body(data: bytes) -> int:
    mut at = 12
    mut n = 0
    mut shift = 0
    while data[at] >= 128:
        n = n | ((data[at] & 127) << shift)
        shift += 7
        at += 1
    return at + 1 + (n | (data[at] << shift))

def main(stdout: Stdout):
    tail = Node(name="tail", shape=.Dot, data=bytes([0, 255]), weights=[], names={})
    node = Node(
        name="héad", shape=.Box(width=3, height=-4), data=bytes([1, 2, 3]), weights=[0.5, -2.0], names={"a": 1}, next=tail
    )
    good = pack.dumps(node)
    small = Limits(depth=8, length=64)
    stdout.print(len(good), tried(good, Limits()), tried(good, small))
    # Every truncation fails.
    mut loaded = 0
    for size in range(len(good)):
        loaded += tried(good[0:size], Limits())
    stdout.print("truncated", loaded)
    mut items = list[int]()
    for at in range(len(good)):
        items.append(good[at])
    # Every byte changed, one at a time, to bytes from a seed.
    mut seed = 7
    loaded = 0
    mut runs = 0
    for at in range(len(good)):
        for _ in range(40):
            seed = step(seed)
            mut changed = items
            changed[at] = (seed >> 16) & 255
            loaded += tried(bytes(changed), Limits())
            loaded += tried(bytes(changed), small)
            # With the number for its shape changed too, it's read by the names in its layout,
            # which may be the byte changed.
            if at != 4:
                changed[4] = changed[4] ^ 1
                loaded += tried(bytes(changed), Limits())
                runs += 1
            runs += 2
    stdout.print("changed", runs, loaded > 0)
    # Bytes from a seed after a good header.
    loaded = 0
    for round in range(3000):
        seed = step(seed)
        size = (seed >> 8) % 64
        mut random = list[int]()
        for at in range(body(good)):
            random.append(items[at])
        for _ in range(size):
            seed = step(seed)
            random.append((seed >> 16) & 255)
        loaded += tried(bytes(random), Limits())
        # A layout from a seed, read by its names, since the number for its shape is changed.
        mut named = list[int]()
        for at in range(12):
            named.append(items[at] ^ 1 if at == 4 else items[at])
        named.append(size)
        for _ in range(size + 16):
            seed = step(seed)
            named.append(seed >> 16 & 255 if seed % 3 == 0 else [83, 32, 49, 108, 105, 115, 69, 111, 114, 48][(seed >> 12) % 10])
        loaded += tried(bytes(named), Limits())
    stdout.print("random", loaded >= 0)
"#;

/// Bytes that aren't what `std.pack` wrote never crash a load or take more than its limits:
/// every truncation of good bytes fails, and so do most with one byte changed, at the default
/// limits and small ones, and random bytes after a good header.
#[test]
fn pack_loads_of_changed_and_random_bytes_fail_without_crashing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("pack_fuzz", PACK_FUZZ)?;
    assert_eq!(printed, "169 1 1\ntruncated 0\nchanged 20240 True\nrandom True\n");
    Ok(())
}

/// What the next test builds: a type saved, then loaded as the next version of it.
const PACK_VERSIONS: &str = r#"from std import pack

enum Mood:
    Calm
    Angry(level: int)
    Gone

struct Spot:
    x: int
    y: int

## Saves itself, as text.
struct Code:
    text: str

    def serialize(self, ref out: Serializer):
        out.text(self.text)

    def deserialize(ref src: Deserializer) -> Code fails ParseError:
        return Code(text=src.text()?)

struct Node:
    name: str
    next: Node? = None

struct Before:
    name: str
    health: int
    tags: list[str]
    mood: Mood
    dropped: dict[str, int]
    spots: list[Spot]
    pair: (int, str)
    either: int | str
    code: Code
    chain: Node
    later: Mood? = None

enum NewMood:
    Gone
    Calm
    Angry(level: int, reason = "none")

struct NewSpot:
    y: int
    x: int
    z = 0

struct NewNode:
    name: str
    depth = 0
    next: NewNode? = None

struct After:
    name: str
    health: float
    mood: NewMood
    tags: list[str]
    spots: list[NewSpot]
    pair: (int, str)
    either: str | int
    code: Code
    chain: NewNode
    level = 1
    later: NewMood? = None

struct NeedsRank:
    name: str
    code: Code
    rank: int

struct NameAsInt:
    name: int

enum NoAngry:
    Calm
    Gone

struct MoodGone:
    mood: NoAngry

struct NoCode:
    name: str

struct ShortPair:
    pair: (int, str, bool)

## Each name down the chain.
def names(node: NewNode) -> list[str]:
    rest = node.next else NewNode(name="")
    if rest.name == "": return [node.name]
    return [node.name] + names(rest)

def said[T](run: () -> T fails ParseError) -> str:
    _ = run() except error:
        return error.message()
    return "loaded"

## What `data` loads as, as an `After`.
def show_after(data: bytes, stdout: Stdout):
    found = pack.loads[After](data) except error:
        stdout.print("failed:", error.message())
        return
    stdout.print(found.name, found.health, found.level, found.tags, found.pair, found.either, found.code.text)
    stdout.print([(spot.x, spot.y, spot.z) for spot in found.spots])
    stdout.print(names(found.chain), found.chain.depth)
    match found.mood:
        case .Angry(level, reason):
            stdout.print("angry", level, reason)
        case _:
            stdout.print("other")
    stdout.print(found.later == .Gone)

def main(stdout: Stdout):
    chain = Node(name="a", next=Node(name="b", next=Node(name="c")))
    old = Before(
        name="ana",
        health=7,
        tags=["a", "b"],
        mood=.Angry(level=3),
        dropped={"x": 1},
        spots=[Spot(x=1, y=2), Spot(x=3, y=4)],
        pair=(5, "five"),
        either="text",
        code=Code(text="c-1"),
        chain=chain,
        later=.Gone,
    )
    data = pack.dumps(old)
    show_after(data, stdout)
    stdout.print(said(() => pack.loads[NeedsRank](data)?))
    stdout.print(said(() => pack.loads[NameAsInt](data)?))
    stdout.print(said(() => pack.loads[MoodGone](data)?))
    stdout.print(said(() => pack.loads[NoCode](data)?))
    stdout.print(said(() => pack.loads[ShortPair](data)?))
    # Data from before layouts loads into the same shape, and only that.
    first = without_layout(data)
    stdout.print(said(() => pack.loads[Before](first)?), said(() => pack.loads[After](first)?))
    stdout.print(len(data), len(first))

## The same data as `FPK1` wrote it: the header, then the value, with no layout between.
def without_layout(data: bytes) -> bytes:
    mut at = 12
    mut n = 0
    mut shift = 0
    while data[at] >= 128:
        n = n | ((data[at] & 127) << shift)
        shift += 7
        at += 1
    start = at + 1 + (n | (data[at] << shift))
    mut items = [70, 80, 75, 49]
    for place in range(4, 12):
        items.append(data[place])
    for place in range(start, len(data)):
        items.append(data[place])
    return bytes(items)
"#;

/// `std.pack` loads data saved from an earlier version of a type by its names: fields moved,
/// dropped and added with defaults, an `int` that's a `float` now, cases moved and given new
/// fields, union members moved, a type inside itself, and one that saves itself, read as it
/// reads. A field with no default that the data lacks, a value of another kind, a case that's
/// gone, a tuple of another size, and a dropped field only its own type can pass over each fail,
/// naming the field. Data from before layouts loads into the same shape only.
#[test]
fn pack_loads_an_earlier_version_of_a_type_by_its_names() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("pack_versions", PACK_VERSIONS)?;
    assert_eq!(
        printed,
        "ana 7.0 1 [\"a\", \"b\"] (5, \"five\") text c-1\n[(1, 2, 0), (3, 4, 0)]\n[\"a\", \"b\", \"c\"] 0\nangry 3 none\nTrue\n`rank` isn't in the data, and has no default, at byte 282\n`name` was saved as text, not an int, at byte 234\n`mood` was saved as `NoAngry.Angry`, a case `NoAngry` doesn't have now, at byte 244\n`code` isn't in the type now, and holds a `Code`, which saves itself its own way, so where it ends can't be found, at byte 267\n`pair` was saved as a tuple of 2 items, not 3, at byte 255\nloaded this was packed from a different `After`, at byte 4\n282 60\n"
    );
    Ok(())
}

/// What the next test packs with the first version of its generic types: each value's bytes, a
/// line each.
const GENERIC_PACK_FIRST: &str = r#"from std import pack

struct Pair[T]:
    first: T
    second: T

struct Box[T]:
    held: T
    count: int

enum Maybe[T]:
    Some(value: T, note: str)
    Nothing

struct Holder:
    pair: Pair[int]
    label: str

## A value's bytes as numbers apart by commas.
def shown(data: bytes) -> str:
    return ",".join([f"{data[at]}" for at in range(len(data))])

def main(stdout: Stdout):
    boxes: Pair[Box[int]] = Pair(first=Box(held=3, count=4), second=Box(held=5, count=6))
    maybe: Maybe[int] = .Some(value=7, note="seven")
    stdout.print(shown(pack.dumps(Pair(first=1, second=2))))
    stdout.print(shown(pack.dumps(boxes)))
    stdout.print(shown(pack.dumps(maybe)))
    stdout.print(shown(pack.dumps(Holder(pair=Pair(first=8, second=9), label="h"))))
    stdout.print(shown(pack.dumps([Pair(first=10, second=11)])))
    stdout.print(shown(pack.dumps({"k": Pair(first=12, second=13)})))
    stdout.print(shown(pack.dumps((Pair(first=14, second=15), 16))))
"#;

/// The next version of those types, each with its fields moved, loading what the first saved.
const GENERIC_PACK_NEXT: &str = r#"from std import pack

struct Pair[T]:
    second: T
    first: T

struct Box[T]:
    count: int
    held: T

enum Maybe[T]:
    Some(note: str, value: T)
    Nothing

struct Holder:
    pair: Pair[int]
    label: str

## The bytes numbers apart by commas stand for.
def bytes_of(text: str) -> bytes:
    mut items = list[int]()
    for part in text.split(","):
        number = int.parse(part) except InvalidValue(): 0
        items.append(number)
    return bytes(items)

def main(stdout: Stdout) fails ParseError:
    saved = [SAVED]
    pair = pack.loads[Pair[int]](bytes_of(saved[0]))?
    stdout.print(pair.first, pair.second)
    boxes = pack.loads[Pair[Box[int]]](bytes_of(saved[1]))?
    stdout.print(boxes.first.held, boxes.first.count, boxes.second.held, boxes.second.count)
    match pack.loads[Maybe[int]](bytes_of(saved[2]))?:
        case .Some(note, value):
            stdout.print(value, note)
        case .Nothing:
            stdout.print("nothing")
    holder = pack.loads[Holder](bytes_of(saved[3]))?
    stdout.print(holder.pair.first, holder.pair.second, holder.label)
    listed = pack.loads[list[Pair[int]]](bytes_of(saved[4]))?
    stdout.print(listed[0].first, listed[0].second)
    keyed = pack.loads[dict[str, Pair[int]]](bytes_of(saved[5]))?
    stdout.print(keyed["k"].first, keyed["k"].second)
    paired = pack.loads[(Pair[int], int)](bytes_of(saved[6]))?
    stdout.print(paired[0].first, paired[0].second, paired[1])
"#;

/// A generic type's shape holds its fields with its arguments filled in, so data saved by an
/// earlier version of `Pair[T]`, with its fields in another order, is read by their names rather
/// than by place, as a plain struct's is. Before, `Pair[int]`'s shape was its name alone, and the
/// next version read `first` as `second`. The same for a generic inside a generic, a generic
/// enum's case, a generic inside a plain struct, and one inside a list, a dict and a tuple.
#[test]
fn pack_loads_a_generic_types_earlier_fields_by_their_names() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let saved = printed_by("generic_pack_first", GENERIC_PACK_FIRST)?;
    let lines: Vec<String> = saved.lines().map(|line| format!("\"{line}\"")).collect();
    let next = GENERIC_PACK_NEXT.replace("SAVED", &lines.join(", "));
    assert_eq!(
        printed_by("generic_pack_next", &next)?,
        "1 2\n3 4 5 6\n7 seven\n8 9 h\n10 11\n12 13\n14 15 16\n"
    );
    Ok(())
}

/// A type that writes its own `serialize` is saved with the shape of what it saves, as its layout
/// already was. A `Deque[int]` saves as a `list[int]`, so its bytes are a list's, and each loads
/// as the other. A `Duration` saves as its nanoseconds, an int's bytes. A program's `Money`, which
/// saves itself its own way, is shaped by its name alone: the hash after `FPK2` is `Money`'s. Since
/// #1836 a `Deque`'s shape had held std's own fields, so how std keeps a ring changed the hash.
#[test]
fn pack_shapes_a_type_that_saves_itself_by_what_it_saves() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "saves_itself_shape",
        r"from std import pack
from std.collections import Deque
from std.time import Duration

struct Money:
    cents: int

extend Money:
    def serialize(self, ref out: Serializer):
        out.int(self.cents)

    def deserialize(ref src: Deserializer) -> Self fails ParseError:
        return Money(cents=src.int()?)

def main(stdout: Stdout) fails ParseError:
    queue = Deque.of([1, 2, 3])
    stdout.print(pack.dumps(queue) == pack.dumps([1, 2, 3]))
    stdout.print(pack.loads[list[int]](pack.dumps(queue))?)
    stdout.print(pack.loads[Deque[int]](pack.dumps([4, 5]))?.items())
    stdout.print(pack.dumps(Duration.seconds(2.0)) == pack.dumps(2_000_000_000))
    stdout.print(pack.dumps(Money(cents=5))[4:12])
    stdout.print(pack.loads[Money](pack.dumps(Money(cents=7)))?.cents)
",
    )?;
    // FNV-1a, as `shape_hash` takes it, of `Money`'s shape: its name.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in "Money".bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let shape: Vec<String> = hash.to_le_bytes().iter().map(u8::to_string).collect();
    assert_eq!(printed, format!("True\n[1, 2, 3]\n[4, 5]\nTrue\nbytes([{}])\n7\n", shape.join(", ")));
    Ok(())
}

/// A text packed at every size up to 40 bytes loads as it was, with a character of 1 to 4 bytes
/// anywhere in it, and one with a byte that makes it no UTF-8, wherever it is, is refused: a short
/// one is made straight from its bytes' words, which show it isn't ASCII, and a longer one by the
/// runtime.
#[test]
fn pack_loads_texts_of_every_size_and_refuses_any_that_isnt_utf8() -> std::io::Result<()> {
    prints_in_both_builds(
        "pack_texts_of_every_size",
        include_str!("../fixtures/pack_texts_of_every_size.fen"),
        "3044 0\n3280 0\n",
    )
}

/// `docs/pack.md` pins `std.pack`'s format, and its test vectors are held to the compiled program
/// here: each row's hash is the FNV-1a of its shape as the doc says, and `pack.dumps` writes each
/// row's mode, hash and layout ahead of its value. A change to the format fails here until the
/// doc says the same.
#[test]
fn pack_headers_are_the_ones_docs_pack_md_pins() -> std::io::Result<()> {
    let doc = include_str!("../../../../docs/pack.md");
    let vectors = doc.split("## Test vectors").nth(1).unwrap_or_default();
    let rows: Vec<Vec<String>> = vectors
        .lines()
        .filter(|line| line.starts_with("| `"))
        .map(|line| {
            line.trim_matches('|')
                .split(" | ")
                .map(|cell| cell.trim().trim_matches('`').replace("\\|", "|"))
                .collect()
        })
        .collect();
    assert!(rows.len() >= 15, "docs/pack.md's table: {rows:?}");
    let mut wanted = Vec::new();
    for row in &rows {
        let [_, shape, hash, layout] = row.as_slice() else { unreachable!("a row of four: {row:?}") };
        let mut fnv: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in shape.bytes() {
            fnv ^= u64::from(byte);
            fnv = fnv.wrapping_mul(0x0100_0000_01b3);
        }
        // As the 8 bytes hold it, low byte first.
        let written = format!("{:016x}", fnv.swap_bytes());
        assert_eq!(&written, hash, "the hash of `{shape}`");
        wanted.push(format!("FPK2 {hash} {layout}\n"));
    }
    if !ready() {
        return Ok(());
    }
    assert_eq!(printed_by("pack_vectors", include_str!("../fixtures/pack_vectors.fen"))?, wanted.concat());
    Ok(())
}

/// An `f32` saves as itself: JSON's shortest text read back rounded once, `std.pack`'s 4 bytes with
/// every NaN the one quiet NaN, `0x7FC00000`, and TOML through its float, each giving back the same
/// `f32`. A float field loads an `f32` saved before, and an `f32` field refuses a float. The
/// reference evaluator prints the same, in `oracle`'s `an_f32_saves_as_itself`.
#[test]
fn an_f32_saves_as_itself_in_json_pack_and_toml() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("f32_saved", include_str!("../fixtures/f32_saved.fen"))?;
    assert_eq!(printed, include_str!("../fixtures/f32_saved.out"));
    Ok(())
}

/// What the next test builds: many small values in one stream, read in order, by name, fed a
/// byte at a time, cut off, and two `Packer`s' bytes one after the other.
const PACK_STREAMS: &str = r#"from std import pack
from std.pack import Packer, Unpacker

enum Kind:
    Move
    Say(text: str)

struct Event:
    who: int
    kind: Kind

## The next version: a field added with a default, and the cases moved.
enum NewKind:
    Say(text: str)
    Move

struct NewEvent:
    who: int
    kind: NewKind
    round = 0

def main(stdout: Stdout):
    mut out = Packer()
    for at in range(100):
        out.add(Event(who=at, kind=.Move if at % 2 == 0 else .Say(text="hi")))
    data = out.bytes()
    one = pack.dumps(Event(who=1, kind=.Move))
    stdout.print("stream", len(data), "one value alone", len(one), "a hundred alone", len(one) * 100)
    mut src = Unpacker.of(data)
    mut total = 0
    mut said = 0
    while True:
        event = src.next[Event]()? else break
        total += event.who
        if event.kind != .Move:
            said += 1
    stdout.print(total, said)
    # Read as the next version, by name.
    mut later = Unpacker.of(data)
    mut rounds = 0
    mut moves = 0
    while True:
        event = later.next[NewEvent]()? else break
        rounds += event.round
        if event.kind == .Move:
            moves += 1
    stdout.print(rounds, moves)
    # The next version adds to the same file: each value reads by its own layout.
    mut more = Packer()
    more.add(NewEvent(who=500, kind=.Say(text="new"), round=3))
    mixed = data + more.bytes()
    mut both = Unpacker.of(mixed)
    mut count = 0
    mut last = NewEvent(who=0, kind=.Move)
    while True:
        event = both.next[NewEvent]()? else break
        count += 1
        last = event
    stdout.print(count, last.who, last.round)
    # A stream fed a byte at a time gives each value once all of it has come.
    mut fed = Unpacker.stream()
    mut got = 0
    for at in range(len(data)):
        fed.feed(data[at:at + 1])
        while True:
            _ = fed.next[Event]()? else break
            got += 1
    stdout.print("fed", got)
    # Cut off, bytes that are all there are fail.
    mut cut = Unpacker.of(data[0:len(data) - 1])
    mut read = 0
    mut failed = ""
    while True:
        found = cut.next[Event]() except error:
            failed = error.message()
            break
        if found is None: break
        read += 1
    stdout.print(read, failed)
    # `take` gives what's new since the last, to send.
    mut sending = Packer()
    sending.add(Event(who=1, kind=.Move))
    first = sending.take()
    sending.add(Event(who=2, kind=.Move))
    second = sending.take()
    stdout.print(len(first), len(second))
"#;

/// A `pack.Packer` writes each type's layout once, so a hundred small values take an eighth of
/// what a hundred `dumps` do. A `pack.Unpacker` reads them back in order, or by name as the next
/// version of the type, from a file another `Packer` added to, or fed a byte at a time; bytes cut
/// off fail after the last whole value.
#[test]
fn pack_streams_write_each_layout_once() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("pack_streams", PACK_STREAMS)?;
    assert_eq!(
        printed,
        "stream 638 one value alone 53 a hundred alone 5300\n4950 50\n0 50\n101 500 3\nfed 100\n99 the data ends too soon, at byte 637\n56 4\n"
    );
    Ok(())
}

/// What the next test builds: what `dumps` gives, compared, sliced, looked for, loaded and added
/// to beside the same bytes in a block of their own size.
const PACK_ROOM: &str = r#"from std import pack

struct Point:
    x: int
    y: int
    name: str

## The same bytes in a block of their own size.
def exact(data: bytes) -> bytes:
    mut items = list[int]()
    for at in range(len(data)):
        items.append(data[at])
    return bytes(items)

def main(stdout: Stdout):
    mut kept = list[bytes]()
    mut unequal = 0
    for number in range(40):
        point = Point(x=number, y=-number * 1000, name="p" * (number % 7))
        data = pack.dumps(point)
        same = exact(data)
        # Equal to the same bytes in a block of their own size, either way round, and to slices of
        # itself.
        if (
            data != same
            or same != data
            or data[0:len(data)] != data
            or data[1:len(data)] != same[1:len(same)]
        ):
            unequal += 1
        kept.append(data)
    # Each is found among them all by the same bytes in a block of their own size, and only where
    # it is.
    mut found = 0
    mut loaded = 0
    for number, data in enumerate(kept):
        same = exact(data)
        for other, held in enumerate(kept):
            if held == same:
                found += 1 if other == number else 1000
        point = pack.loads[Point](data) except ParseError():
            continue
        if point.x == number and len(point.name) == number % 7:
            loaded += 1
    # Different values stay different.
    mut different = 0
    for number in range(1, len(kept)):
        if kept[number] != kept[number - 1]:
            different += 1
    # Added to, each part is where it was.
    joined = kept[3] + kept[4]
    split = len(kept[3])
    whole = joined[0:split] == kept[3] and joined[split:len(joined)] == kept[4]
    stdout.print(
        len(kept),
        unequal,
        found,
        loaded,
        different,
        len(joined) == split + len(kept[4]),
        whole,
    )
    return
"#;

/// What `dumps` gives keeps its builder's room past its length rather than being copied to its
/// exact size, and nothing reads that room: it's equal to the same bytes in a block of their own
/// size, either way round and in slices, found by them among others, loaded and added to as
/// before, and let go with the rest.
#[test]
fn packed_bytes_with_room_past_their_length_act_as_any_bytes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(printed_by("pack_room", PACK_ROOM)?, "40 0 40 40 39 True True\n");
    assert!(counts_of("pack_room_counts", PACK_ROOM)?.ends_with(" live 0"));
    Ok(())
}

/// What the next test builds: a few bytes that ask for millions of values made from nothing.
const PACK_BOMB: &str = r#"from std import pack

struct Hollow:
    @skip
    note = "nothing saved"

struct Big:
    one = 1
    two = 2
    three = 3
    four = 4
    five = 5
    six = 6

## `n` as `std.pack` writes a length.
def varint(n: int) -> list[int]:
    mut rest = n
    mut out = list[int]()
    while rest >= 128:
        out.append((rest & 127) | 128)
        rest = rest >> 7
    out.append(rest)
    return out

## Bytes that ask for `count` items that each take no bytes, from `start`, the header and a layout.
def asking(start: bytes, count: int) -> bytes:
    return start + bytes(varint(count))

def said[T](run: () -> T fails ParseError) -> str:
    _ = run() except error:
        return error.message()
    return "loaded"

def main(stdout: Stdout):
    empty = pack.dumps([Hollow()])
    start = empty[0:len(empty) - 1]
    # The same shape: a list of what saves nothing.
    stdout.print(said(() => pack.loads[list[Hollow]](asking(start, 2_000_000))?))
    # A layout written by hand, of structs with no fields, loaded by name into a bigger struct.
    layout = "l S 0".encode()
    named = bytes([70, 80, 75, 50, 1, 2, 3, 4, 5, 6, 7, 8, len(layout)]) + layout
    stdout.print(said(() => pack.loads[list[Big]](asking(named, 2_000_000))?))
    # What's honest loads.
    stdout.print(said(() => pack.loads[list[Hollow]](asking(start, 1000))?))
    stdout.print(said(() => pack.loads[list[Big]](asking(named, 1000))?))
    # The limit is the program's to set.
    small = pack.Limits(empty=10)
    stdout.print(said(() => pack.loads[list[Hollow]](asking(start, 100), limits=small)?))
    # Fields filled from defaults count against the items a load may read.
    few = pack.Limits(length=500)
    one_byte = "l S 1 x b".encode()
    filled = bytes([70, 80, 75, 50, 1, 2, 3, 4, 5, 6, 7, 8, len(one_byte)]) + one_byte + bytes(varint(100)) + bytes([1 for _ in range(100)])
    stdout.print(said(() => pack.loads[list[Big]](filled, limits=few)?))
"#;

/// Bytes can't ask for far more memory than they are. Items that take no bytes count against
/// `Limits.empty`, whether the data is read in order or by name, and fields filled from their
/// defaults count against the items a load may read.
#[test]
fn pack_refuses_values_made_from_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("pack_bomb", PACK_BOMB)?;
    assert_eq!(
        printed,
        "it holds more than the limit of 65536 items that take no bytes, at byte 21\nit holds more than the limit of 65536 items that take no bytes, at byte 21\nloaded\nloaded\nit holds more than the limit of 10 items that take no bytes, at byte 19\nit holds more than the limit of 500 items, at byte 90\n"
    );
    Ok(())
}

/// What the next test builds: a type saved as a union's member, written by hand as generated code will be.
const UNION_MEMBERS: &str = r#"from std import json, pack, toml

struct Circle:
    radius: float

struct Square:
    side: float

## Saved as a union of `Circle`, `Square` and `int` is: tagged with its member's type.
struct Shape:
    kind = 2
    circle = Circle(radius=0.0)
    square = Square(side=0.0)
    count = 0

    def serialize(self, ref out: Serializer):
        if self.kind == 0:
            out.member("Circle", 0)
            out.value(self.circle)
        elif self.kind == 1:
            out.member("Square", 1)
            out.value(self.square)
        else:
            out.member("int", 2)
            out.value(self.count)
        out.end_member()

    def deserialize(ref src: Deserializer) -> Shape fails ParseError:
        at = src.member(["Circle", "Square", "int"])?
        mut made = Shape()
        if at == 0:
            made = Shape(kind=0, circle=src.value[Circle]()?)
        elif at == 1:
            made = Shape(kind=1, square=src.value[Square]()?)
        else:
            made = Shape(count=src.value[int]()?)
        src.end_member()?
        return made

struct Scene:
    shapes: list[Shape]

def said[T](run: () -> T fails ParseError) -> str:
    _ = run() except error:
        return error.message()
    return "loaded"

## Where the value starts: after the header, and the layout saved with it.
def body(data: bytes) -> int:
    mut at = 12
    mut n = 0
    mut shift = 0
    while data[at] >= 128:
        n = n | ((data[at] & 127) << shift)
        shift += 7
        at += 1
    return at + 1 + (n | (data[at] << shift))

def main(stdout: Stdout):
    scene = Scene(shapes=[Shape(kind=0, circle=Circle(radius=1.5)), Shape(kind=1, square=Square(side=2.0)), Shape(count=7)])
    text = json.dumps(scene)
    stdout.print(text)
    back = json.loads[Scene](text) except ParseError(): Scene(shapes=[])
    stdout.print(json.dumps(back) == text)
    written = toml.dumps(scene)
    stdout.print(written)
    again = toml.loads[Scene](written) except ParseError(): Scene(shapes=[])
    stdout.print(json.dumps(again) == text)
    data = pack.dumps(scene)
    packed = pack.loads[Scene](data) except ParseError(): Scene(shapes=[])
    stdout.print(json.dumps(packed) == text)
    stdout.print(said(() => json.loads[Scene]("{\"shapes\": [{\"Triangle\": {}}]}")?))
    stdout.print(said(() => json.loads[Scene]("{\"shapes\": [5]}")?))
    stdout.print(said(() => toml.loads[Scene]("[[shapes]]\nTriangle = 1\n")?))
    mut items = list[int]()
    for at in range(len(data)):
        items.append(data[at])
    items[body(data) + 1] = 9
    stdout.print(said(() => pack.loads[Scene](bytes(items))?))
"#;

/// A union's member is saved tagged with its type's name in JSON and TOML, and by its place in
/// `pack`, and read back the same, its own value whatever it is: a struct, or an `int`. A member
/// that isn't one of the union's, or something that isn't a member at all, doesn't load.
#[test]
fn union_members_are_saved_tagged_in_every_format() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("union_members", UNION_MEMBERS)?;
    assert_eq!(
        printed,
        "{\"shapes\": [{\"Circle\": {\"radius\": 1.5}}, {\"Square\": {\"side\": 2.0}}, {\"int\": 7}]}\nTrue\n[[shapes]]\n\n[shapes.Circle]\nradius = 1.5\n\n[[shapes]]\n\n[shapes.Square]\nside = 2.0\n\n[[shapes]]\nint = 7\n\nTrue\nTrue\n`shapes[0]` is \"Triangle\", which is none of `Circle | Square | int`\n`shapes[0]` should be a Circle | Square | int, but it's an int\n`shapes[0]` is \"Triangle\", which is none of `Circle | Square | int`\n`Circle | Square | int` has no member 9, at byte 34\n"
    );
    Ok(())
}

/// What the next test builds: fields that hold unions, saved with their methods made for them.
const UNION_FIELDS: &str = r#"from std import json, pack, toml

struct Circle:
    radius: float

struct Square:
    side: float

enum Event:
    Spawn(what: Circle | Square)
    Quit

struct Scene:
    main: Circle | Square
    shapes: list[Circle | Square | int]
    named: dict[str, Circle | Square]
    count: int | str = 3

struct Log:
    events: list[Event]
    picked: (Circle | int)? = None

def said[T](run: () -> T fails ParseError) -> str:
    _ = run() except error:
        return error.message()
    return "loaded"

def main(stdout: Stdout):
    scene = Scene(main=Square(side=2.0), count="many", shapes=[Circle(radius=1.5), 7], named={"a": Circle(radius=2.0)})
    empty = Scene(main=Circle(radius=0.0), shapes=[], named={})
    text = json.dumps(scene)
    stdout.print(text)
    got_value = json.loads[Scene](text) except ParseError(): empty
    stdout.print((got_value) == scene)
    stdout.print(toml.dumps(scene))
    got_value2 = toml.loads[Scene](toml.dumps(scene)) except ParseError(): empty
    stdout.print((got_value2) == scene)
    got_value3 = pack.loads[Scene](pack.dumps(scene)) except ParseError(): empty
    stdout.print((got_value3) == scene)
    log = Log(events=[Event.Spawn(Circle(radius=0.5)), Event.Quit], picked=4)
    stdout.print(json.dumps(log))
    got_value4 = json.loads[Log](json.dumps(log)) except ParseError(): Log(events=[])
    stdout.print((got_value4) == log)
    got_value5 = pack.loads[Log](pack.dumps(log)) except ParseError(): Log(events=[])
    stdout.print((got_value5) == log)
    got_value6 = pack.loads[Log](pack.dumps(Log(events=[]))) except ParseError(): log
    stdout.print((got_value6).picked is None)
    # A default that's one of a union's members, and what doesn't load.
    got_value7 = json.loads[Scene]("{\"main\": {\"Circle\": {\"radius\": 1.0}}, \"shapes\": [], \"named\": {}}") except ParseError(): scene
    stdout.print((got_value7).count)
    stdout.print(said(() => json.loads[Scene]("{\"main\": {\"Triangle\": {}}, \"shapes\": [], \"named\": {}}")?))
    stdout.print(said(() => json.loads[Scene]("{\"main\": {\"radius\": 1.0}, \"shapes\": [], \"named\": {}}")?))
    stdout.print(said(() => json.loads[Log]("{\"events\": [], \"picked\": {\"str\": \"x\"}}")?))
"#;

/// A field that holds a union, as it is, in a list, a dict's values, an optional or an enum's
/// case, is saved tagged with its member in every format, and loads back the same. A default
/// that's one of the members is the union's, and a tag that's none of them doesn't load.
#[test]
fn fields_holding_unions_are_saved_tagged_in_every_format() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("union_fields", UNION_FIELDS)?;
    assert_eq!(
        printed,
        "{\"main\": {\"Square\": {\"side\": 2.0}}, \"shapes\": [{\"Circle\": {\"radius\": 1.5}}, {\"int\": 7}], \"named\": {\"a\": {\"Circle\": {\"radius\": 2.0}}}, \"count\": {\"str\": \"many\"}}\nTrue\n[main.Square]\nside = 2.0\n\n[[shapes]]\n\n[shapes.Circle]\nradius = 1.5\n\n[[shapes]]\nint = 7\n\n[named.a.Circle]\nradius = 2.0\n\n[count]\nstr = \"many\"\n\nTrue\nTrue\n{\"events\": [{\"Spawn\": {\"what\": {\"Circle\": {\"radius\": 0.5}}}}, \"Quit\"], \"picked\": {\"int\": 4}}\nTrue\nTrue\nTrue\n3\n`main` is \"Triangle\", which is none of `Circle | Square`\n`main` is \"radius\", which is none of `Circle | Square`\n`picked` is \"str\", which is none of `Circle | int`\n"
    );
    Ok(())
}

/// What the next test builds: a world of `Table`s and `Id`s, saved both ways, and bytes changed.
const PACK_TABLES: &str = r#"from std import pack
from std.collections import Id, Table

struct Unit:
    name: str
    target: Id[Unit]? = None

struct World:
    units = Table[Unit]()
    selected = list[Id[Unit]]()
    last: Id[Unit]? = None

def said[T](run: () -> T fails ParseError) -> str:
    _ = run() except error:
        return error.message()
    return "loaded"

def changed(data: bytes, at: int, to: int) -> bytes:
    mut items = list[int]()
    for b in range(len(data)):
        items.append(to if b == at else data[b])
    return bytes(items)

## Where the value starts: after the header, and the layout saved with it.
def body(data: bytes) -> int:
    mut at = 12
    mut n = 0
    mut shift = 0
    while data[at] >= 128:
        n = n | ((data[at] & 127) << shift)
        shift += 7
        at += 1
    return at + 1 + (n | (data[at] << shift))

def main(stdout: Stdout):
    mut world = World()
    ash = world.units.add(Unit(name="ash"))
    gone = world.units.add(Unit(name="gone"))
    vex = world.units.add(Unit(name="vex", target=ash))
    _ = world.units.remove(gone)
    kit = world.units.add(Unit(name="kit", target=vex))
    _ = world.units.remove(ash)
    world.selected = [vex, kit]
    world.last = ash
    # By position: the items in order, and the Id whose item has gone saved as missing.
    data = pack.dumps(world)
    back = pack.loads[World](data) except ParseError(): World()
    stdout.print(len(data), len(back.units), back.last is None, pack.dumps(back) == data)
    for id in back.selected:
        unit = back.units[id]
        target = unit.target
        stdout.print(unit.name, back.units[target].name if target is not None else "-")
    # Slot for slot: the same slots, and the Id whose item has gone saved as missing, since a
    # load gives every slot one tag and it would find what's in its slot.
    exact = pack.dumps(world, exact=True)
    mut same = pack.loads[World](exact) except ParseError(): World()
    stdout.print(len(exact), exact[3], len(same.units), same.units[same.selected[1]].name)
    stdout.print(same.last is not None, (same.last else same.selected[0]) in same.units)
    # The next add takes the same slot, at the same generation, in both.
    _ = world.units.add(Unit(name="fox"))
    _ = same.units.add(Unit(name="fox"))
    stdout.print(pack.dumps(same, exact=True) == pack.dumps(world, exact=True))
    # What doesn't load.
    stdout.print(said(() => pack.loads[World](changed(data, at=body(data) + 6, to=9))?))
    stdout.print(said(() => pack.loads[World](changed(exact, at=body(exact), to=2))?))
    stdout.print(said(() => pack.loads[World](changed(exact, at=body(exact) + 20, to=20))?))
    stdout.print(said(() => pack.loads[World](changed(exact, at=body(exact) + 1, to=200))?))
    # Every truncation fails, and every byte changed loads or fails, in both modes.
    mut seed = 11
    for good in [data, exact]:
        mut cut = 0
        for size in range(len(good)):
            if said(() => pack.loads[World](good[0:size])?) == "loaded":
                cut += 1
        mut changes = 0
        for at in range(len(good)):
            for _ in range(30):
                seed = (seed * 1103515245 + 12345) % 2147483648
                loaded: World? = pack.loads[World](changed(good, at=at, to=(seed >> 16) & 255)) except ParseError():
                    None
                if loaded is not None:
                    # What loads has every Id somewhere in its Table, or gone.
                    for id in loaded.selected:
                        _ = loaded.units.get(id)
                changes += 1
        stdout.print("truncated", cut, "changed", changes)
"#;

/// `std.pack` saves a `Table` as JSON does, by position, with an `Id` whose item has gone saved
/// as missing, and with `exact=True` slot for slot: the gone `Id` saved as missing there too, and
/// the next `add` in the same slot. An `Id` past its `Table`, or slots that don't fit the items, don't load, and
/// no truncation or changed byte crashes a load in either mode.
#[test]
fn pack_saves_tables_by_position_and_slot_for_slot() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("pack_tables", PACK_TABLES)?;
    assert_eq!(
        printed,
        "84 2 True True\nvex -\nkit vex\n91 88 2 kit\nFalse True\nTrue\n`units[0].target` is out of range, at byte 75\n`units` has 1 slot in use but 0 items, at byte 72\n`selected[1]` is item 10 of `units`, which has only 3\na number is written in more bytes than it needs, at byte 71\ntruncated 0 changed 2520\ntruncated 0 changed 2730\n"
    );
    Ok(())
}

/// A `Table` saved slot for slot keeps its slots, and an `Id` saves as its slot only where it finds
/// its item: one whose item has gone saves as missing when it's optional, and stops the save when it
/// isn't, since after the load it would find whatever is in its slot. A load refuses an `Id` whose
/// generation isn't its slot's, as main saved one before (#2424). In dev and release.
#[test]
fn a_table_saved_exactly_keeps_no_id_whose_item_has_gone() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "table_saved_exactly",
        include_str!("../fixtures/table_saved_exactly.fen"),
        include_str!("../fixtures/table_saved_exactly.out"),
    )?;
    let program = "from std import pack\nfrom std.collections import Id, Table\n\nstruct Unit:\n    hp: int\n\nstruct Saved:\n    units: Table[Unit]\n    chosen: Id[Unit]\n\ndef main(stdout: Stdout):\n    mut units = Table[Unit]()\n    stale = units.add(Unit(hp=1))\n    _ = units.remove(stale)\n    data = pack.dumps(Saved(units=units, chosen=stale), exact=True)\n    stdout.print(len(data))\n";
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("table_saved_exactly_stale")?;
        let (at, executable) = (dir.join("stale.fen"), dir.join("stale"));
        std::fs::write(&at, program)?;
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([at.to_str().unwrap_or_default(), "-o", executable.to_str().unwrap_or_default()])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let (printed, said, code) = outcome(&Command::new(&executable).output_within()?);
        std::fs::remove_dir_all(&dir)?;
        assert_eq!((printed.as_str(), code), ("", Some(1)), "{how:?}: {said}");
        let why = "`chosen` is an Id that finds nothing in `units`: its item was taken out, or it's from another `Table[Unit]`";
        assert!(said.contains(why), "{how:?}: {said}");
    }
    Ok(())
}

const WORDS_FORMAT: &str = r#"
struct Words:
    parts: list[str]
    at = 0
    place = 0

    def next(ref self) -> str fails ParseError:
        if self.at >= len(self.parts):
            fail ParseError(reason="out of words", line=0, column=self.at)
        self.at += 1
        return self.parts[self.at - 1]

    def int(ref self) -> int fails ParseError:
        word = self.next()?
        n = int.parse(word) except InvalidValue():
            fail ParseError(reason=f"`{word}` should be an int", line=0, column=self.at)
        return n

    def float(ref self) -> float fails ParseError:
        word = self.next()?
        x = float.parse(word) except InvalidValue():
            fail ParseError(reason=f"`{word}` should be a float", line=0, column=self.at)
        return x

    def f32(ref self) -> f32 fails ParseError:
        word = self.next()?
        x = f32.parse(word) except InvalidValue():
            fail ParseError(reason=f"`{word}` should be an f32", line=0, column=self.at)
        return x

    def u64(ref self) -> u64 fails ParseError:
        word = self.next()?
        n = u64.parse(word) except InvalidValue():
            fail ParseError(reason=f"`{word}` should be a u64", line=0, column=self.at)
        return n

    def bool(ref self) -> bool fails ParseError:
        return self.next()? == "yes"

    def text(ref self) -> str fails ParseError:
        return self.next()?

    def bytes(ref self) -> bytes fails ParseError:
        return self.next()?.encode()

    def at_item(self, at: int, message: str) -> ParseError:
        return ParseError(reason=f"item {at} {message}", line=0, column=0)

    def here(self, message: str) -> ParseError:
        return ParseError(reason=message, line=0, column=0)

    def saw_id(ref self, kind: str, position: int, generation: int):
        pass

    def saw_table(ref self, kind: str, count: int, words: list[int]):
        pass

    def tag(ref self, kind: str) -> int:
        return 0

    def none_next(ref self) -> bool:
        return self.at < len(self.parts) and self.parts[self.at] == "-"

    def exact(self) -> bool:
        return False

    def ordered(ref self, name: str) -> bool fails ParseError:
        return False

    def end_ordered(ref self):
        pass

    def map_count(ref self) -> int fails ParseError:
        return -1

    def end_map(ref self):
        pass

    def items(ref self, name: str, count: int) fails ParseError:
        pass

    def item[T: Deserializable](ref self) -> T fails ParseError:
        return T.deserialize(ref self)?

    def end_items(ref self) fails ParseError:
        pass

    def none(ref self) -> bool fails ParseError:
        if self.at < len(self.parts) and self.parts[self.at] == "-":
            self.at += 1
            return True
        return False

    def value[T: Deserializable](ref self) -> T fails ParseError:
        return T.deserialize(ref self)?

    def sequence[T: Deserializable](ref self) -> list[T] fails ParseError:
        mut found = list[T]()
        for _ in range(self.int()?):
            found.append(T.deserialize(ref self)?)
        return found

    def map[K: Deserializable, V: Deserializable](ref self) -> list[(K, V)] fails ParseError:
        mut found = list[(K, V)]()
        for _ in range(self.int()?):
            key = K.deserialize(ref self)?
            found.append((key, V.deserialize(ref self)?))
        return found

    def record(ref self, name: str) fails ParseError:
        word = self.next()?
        if word != name:
            fail ParseError(reason=f"`{word}` should be a {name}", line=0, column=self.at)

    def next_field(ref self, fields: list[(str, str)]) -> bool fails ParseError:
        word = self.next()?
        if word == "end":
            return False
        mut at = 0
        for name, _ in fields:
            if name == word:
                self.place = at
                return True
            at += 1
        fail ParseError(reason=f"no field `{word}`", line=0, column=self.at)

    def field_at(self) -> int:
        return self.place

    def missing(self, name: str) -> ParseError:
        return ParseError(reason=f"`{name}` is missing", line=0, column=self.at)

    def rule(self, message: str) -> ParseError:
        return ParseError(reason=f"in the text, {message}", line=0, column=self.at)

    def enum_case(ref self, name: str, cases: list[(str, bool)]) -> int fails ParseError:
        word = self.next()?
        mut at = 0
        for case_name, _ in cases:
            if case_name == word:
                return at
            at += 1
        fail ParseError(reason=f"no case `{word}` in {name}", line=0, column=self.at)

    def end_case(ref self) fails ParseError:
        _ = self.next()?

    def member(ref self, names: list[str]) -> int fails ParseError:
        fail ParseError(reason="no unions here", line=0, column=0)

    def end_member(ref self) fails ParseError:
        pass

enum Order:
    Hold
    Move(x: int)

    def str(self, ref out: StrWriter):
        match self:
            case .Hold:
                out.write("Hold")
            case .Move(x):
                out.write(f"Move({x})")

struct Pair[T]:
    left: T
    right: T

struct Unit:
    name: str
    pet: str?
    @serialize(name="hp")
    health = 10 where health >= 0
    pace = 0.0
    ready = False
    tags = list[str]()
    seen = set[int]()
    scores = dict[str, int]()
    orders = list[Order]()
    @skip
    visits = 7

def read(text: str) -> Unit fails ParseError:
    mut src = Words(parts=text.split(" "))
    return src.value[Unit]()?

def shown(text: str) -> str:
    unit = read(text) except error:
        return f"failed: {error.message()} at {error.column}"
    orders = " ".join([str(order) for order in unit.orders])
    pet = unit.pet else "no pet"
    return f"{unit.name} {unit.health} {pet} {unit.pace} {unit.ready} {unit.tags} {len(unit.seen)} {unit.scores} {orders}"

def main(stdout: Stdout):
    stdout.print(shown("Unit name ash hp 3 pet - pace 0.5 ready yes tags 2 a b seen 2 7 7 scores 1 hits 9 orders 2 Hold Move Move x 4 end end end"))
    stdout.print(shown("Unit name ash pet fox end"))
    stdout.print(shown("Unit end"))
    stdout.print(shown("Unit hp x end"))
    stdout.print(shown("Unit size 1 end"))
    stdout.print(shown("Spot end"))
    stdout.print(shown("Unit orders 1 Wander end"))
    stdout.print(shown("Unit tags 2 a"))
    stdout.print(shown("Unit name ash hp -1 end"))
    mut src = Words(parts="Pair left 1 right 2 end".split(" "))
    pair = src.value[Pair[int]]() except ParseError(): Pair(left=0, right=0)
    skipped = read("Unit name ash end") except ParseError(): Unit(name="none", pet=None)
    stdout.print(pair.left, pair.right, skipped.visits)
"#;

/// A format written by hand on `Deserializer`, reading types whose `deserialize` is generated: every
/// kind of value reads through one `T.deserialize`, a field left out takes its default or says
/// it's missing, and each failure stops the read and says why.
#[test]
fn a_format_reads_a_type_through_its_deserialize() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("deserializer_format")?;
    let program = dir.join("words.fen");
    std::fs::write(&program, WORDS_FORMAT)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("words"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ours = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        ours.0,
        "ash 3 no pet 0.5 True [\"a\", \"b\"] 1 {\"hits\": 9} Hold Move(4)\n\
         ash 10 fox 0.0 False [] 0 {} \n\
         failed: `name` is missing at 2\n\
         failed: `x` should be an int at 3\n\
         failed: no field `size` at 2\n\
         failed: `Spot` should be a Unit at 1\n\
         failed: no case `Wander` in Order at 4\n\
         failed: out of words at 4\n\
         failed: in the text, Unit.health is -1, which breaks its `where` rule `health >= 0` at 6\n\
         1 2 7\n"
    );
    Ok(())
}

/// A type of 60 fields loads through code LLVM still optimizes, and a load that fails at any of
/// them, missing or of the wrong type, lets go of all it read before. Each way out let go of every
/// field itself, so 50 fields came to 110,000 lines, and the build said to split a function the
/// program didn't write.
#[test]
fn a_type_of_many_fields_loads_and_fails_at_any_of_them() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let count = 60;
    let each = |shown: &dyn Fn(usize) -> String| (0..count).map(shown).collect::<String>();
    let fields = each(&|at| format!("    f{at}: {}\n", if at % 2 == 0 { "str" } else { "list[str]" }));
    let given = each(&|at| {
        let text = format!("\"what field {at} holds, too long to be held in place\"");
        if at % 2 == 0 { format!("f{at}={text}, ") } else { format!("f{at}=[{text}], ") }
    });
    let source = format!(
        "from std import json\n\nstruct Settings:\n{fields}\n\
         def main(stdout: Stdout) fails ParseError:\n    whole = Settings({})\n    \
         text = json.dumps(whole)\n    stdout.print(json.loads[Settings](text)? == whole)\n    \
         mut failed = 0\n    for at in range({count}):\n        \
         missing = text.replace(f\"\\\"f{{at}}\\\":\", \"\\\"other\\\":\")\n        \
         wrong = text.replace(f\"\\\"f{{at}}\\\":\", f\"\\\"f{{at}}\\\":true,\\\"other\\\":\")\n        \
         for broken in [missing, wrong]:\n            \
         _ = json.loads[Settings](broken) except ParseError():\n                failed += 1\n                continue\n    \
         stdout.print(failed)\n",
        given.trim_end_matches(", ")
    );
    prints_holding_nothing("many_fields", &source, "True\n120\n")
}

/// A dict or a set keyed by a list, a set, `bytes` or a type holding itself is held by a struct, a
/// tuple, an enum's case, an optional and what can fail as any other is. Loading a
/// `dict[list[str], int]` passed the check, and the build said it was a bug in the compiler.
#[test]
fn what_is_keyed_by_a_block_is_held_and_loaded() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"
from std import json, pack

enum Twig:
    End(n: int)
    Fork(left: Twig, right: Twig)

struct Held:
    words: dict[list[str], int]
    seen: set[bytes]
    woods: dict[Twig, list[str]]

enum Kept:
    Nothing
    Some(sets: dict[set[int], bytes])

def found(text: str) -> dict[list[str], str] fails InvalidValue:
    if text == "": fail InvalidValue("nothing")
    return {[text, "a text too long to be held in place"]: text}

def many(count: int) -> set[list[int]]?:
    return {[at, count] for at in range(count)} if count > 0 else None

def main(stdout: Stdout) fails ParseError | InvalidValue:
    stdout.print(found("a")?)
    missing = found("") except InvalidValue(): {}
    stdout.print(missing)
    stdout.print(many(2), many(0))
    woods: dict[Twig, list[str]] = {.Fork(.End(1), .End(2)): ["a text too long to be held in place"]}
    mut held = Held({["a", "b"]: 1}, {"a".encode()}, woods)
    before = held
    held.words[["c"]] = 2
    held.seen.add("b".encode())
    held.woods[.End(3)] = []
    stdout.print(before == held, before.words, held.words, len(held.seen), held.woods)
    every: list[Kept] = [.Nothing, .Some({{1, 2}: "a".encode()})]
    stdout.print(every)
    stdout.print(pack.loads[dict[list[str], int]](pack.dumps(held.words))? == held.words)
    stdout.print(json.loads[dict[list[str], int]](json.dumps(held.words))? == held.words)
    stdout.print(pack.loads[set[bytes]](pack.dumps(held.seen))? == held.seen)
"#;
    prints_holding_nothing(
        "keyed_by_a_block",
        source,
        "{[\"a\", \"a text too long to be held in place\"]: \"a\"}\n\
         {}\n\
         {[0, 2], [1, 2]} None\n\
         False {[\"a\", \"b\"]: 1} {[\"a\", \"b\"]: 1, [\"c\"]: 2} 2 \
         {Twig.Fork(left=Twig.End(n=1), right=Twig.End(n=2)): [\"a text too long to be held in place\"], \
         Twig.End(n=3): []}\n\
         [Kept.Nothing, Kept.Some(sets={{1, 2}: bytes([97])})]\n\
         True\nTrue\nTrue\n",
    )
}
