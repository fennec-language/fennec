//! Strings and text: characters, slices, text that isn't ASCII, and what a program prints.

use std::path::Path;
use std::process::Command;

use crate::executables::{FENNEC_DEADLINE, Within};

use super::common::{
    apart_from, both_built, both_built_unpinned, count, counts_of, fennec, fennec_literal, folder,
    not_native_yet, outcome, pinned_outcome, printed_and_counts, printed_by,
    prints_built_checking_proofs_too, prints_holding_nothing, prints_in_both_builds,
    prints_with_nothing_left, ready, same_as_expected_in_both_builds, same_as_pinned,
};

/// `stdout.write` shows what `print` shows, with no newline, in compiled code.
#[test]
fn writing_to_stdout_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "stdout_write",
        r#"struct Point:
    x: int
    label: str

def maybe(present: bool) -> str?:
    if present:
        return "here"
    return None

def main(stdout: Stdout):
    stdout.write("no newline, ")
    stdout.write("then one\n")
    stdout.write(1, 2.5, True, "words", [1, 2], Point(x=1, label="p"), maybe(True), maybe(False))
    stdout.write()
    stdout.write("")
    stdout.print(" and print after")
    stdout.write(f"{1 + 1}\n")
"#,
    )
}

/// `bytes`, wherever it's held and whatever's done with it.
#[test]
fn bytes_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "bytes_all",
        r#"struct Packet:
    id: int
    data: bytes

enum Held:
    Empty
    Full(data: bytes)

def first(data: bytes) -> int:
    return data[0]

def maybe(present: bool) -> bytes?:
    if present:
        return bytes([9, 8])
    return None

def main(stdout: Stdout):
    empty = bytes()
    data = bytes([0, 1, 127, 128, 255])
    stdout.print(empty, len(empty), data, len(data))
    stdout.print(data[0], data[-1], data[3], first(data))
    stdout.print(data[1:3], data[:2], data[3:], data[-2:], data[:-2], data[10:], data[3:1])
    stdout.print(data + bytes([7]), empty + empty, data == bytes([0, 1, 127, 128, 255]), data != data)
    stdout.print(data < bytes([1]), data <= data, data > bytes([0]), data >= bytes([255]))
    stdout.print(1 in data, 2 in data, 2 not in data, 300 in data, -1 in data)
    stdout.print(data.hex(), data.hex(" "), data.hex("--"), empty.hex())
    mut total = 0
    for byte in data:
        total = total + byte
    stdout.print(total, list(data), sum(list(data)))
    text = "héllo wörld"
    encoded = text.encode()
    stdout.print(encoded, len(encoded), len(text))
    back = encoded.decode() except error:
        stdout.print(error.message())
        return
    stdout.print(back, back == text)
    bad = bytes([255, 254]).decode() except error:
        error.message()
    stdout.print(bad)
    for hex in ["00ff", "00 FF", "", "abc", "zz", "a é"]:
        made = bytes.fromhex(hex) except error:
            stdout.print(error.message())
            continue
        stdout.print(made)
    packet = Packet(id=1, data=data[:2])
    copied = packet
    stdout.print(packet, copied.data, packet.data == copied.data, packet == copied)
    packets = [packet, Packet(id=2, data=bytes())]
    stdout.print(packets[0].data, packets[1].data, packets)
    mut many = [data, empty, encoded]
    many.append(bytes([3]))
    stdout.print(many[0], many[-1], len(many), many)
    for held in [Held.Empty, Held.Full(data=bytes([1]))]:
        match held:
            case .Empty:
                stdout.print("empty")
            case .Full(inner):
                stdout.print(inner, inner[0], held)
    stdout.print(maybe(True), maybe(False), maybe(True) is None, maybe(False) is None)
    got = maybe(True) else bytes()
    stdout.print(got, len(got))
    pair = (data[:1], 3)
    stdout.print(pair)
    stdout.print(f"{data[:1]} and {empty}", str(data[:2]))
    mut grown = bytes()
    for at in range(300):
        grown = grown + bytes([at % 256])
    stdout.print(len(grown), grown[299], grown[255], grown[:3])
    named = {"a": 1}
    stdout.print(named["a"], grown[:9].hex())
"#,
    )
}

/// `str` of what's text already. The linter takes these out of the examples, since they change
/// nothing, so it's here they're run.
#[test]
fn str_of_text_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "str_of_text",
        "def main(stdout: Stdout):\n    name = \"fox\"\n    stdout.print(str(name), str(\"\"))\n",
    )
}

/// An optional text and an optional list written in an f-string and by `str()`, each holding
/// something and each `None`, and `min` and `max` of `u64`s past the largest int, two, three and a
/// list given. Each checked and stopped the build: "it formats a `MaybeText`", "it calls `max` on a
/// `U64`" (#2824). It prints what the reference evaluator prints, in a dev build, a release one and
/// one checking proofs, with nothing left.
#[test]
fn an_optional_is_written_as_none_or_what_it_holds_and_u64s_order_unsigned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = (
        "optionals_shown_and_u64s_ordered",
        include_str!("../fixtures/optionals_shown_and_u64s_ordered.fen"),
    );
    prints_built_checking_proofs_too(
        name,
        source,
        include_str!("../fixtures/optionals_shown_and_u64s_ordered.out"),
    )?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

/// `repr` of a value of one of several types gives text in quotes, as it does where the type is
/// known: it gave a `str | int`'s text bare, and a failed `assert` showed it so.
#[test]
fn repr_of_one_of_several_types_is_as_its_written() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) =
        ("one_of_several_as_written", include_str!("../fixtures/one_of_several_as_written.fen"));
    prints_in_both_builds(name, source, include_str!("../fixtures/one_of_several_as_written.out"))?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

/// An optional union, as a `(Circle | str)?`, is written in an f-string and by `str()` as `print`
/// writes it: what it holds, a string with no quotes, or `None`. It was written with its string in
/// quotes, `"text"`, as inside a list, where `print` and the reference evaluator gave `text`
/// (#2833). An optional enum and an optional struct are written the same, held or not. It prints
/// what the reference evaluator prints, in a dev build, a release one and one checking proofs, with
/// nothing left.
#[test]
fn an_optional_union_is_written_as_what_it_holds_with_its_string_in_no_quotes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = ("optional_union_shown", OPTIONAL_UNION_SHOWN);
    prints_built_checking_proofs_too(name, source, OPTIONAL_UNION_SHOWN_PRINTS)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

const OPTIONAL_UNION_SHOWN: &str = r#"struct Circle:
    radius: float

enum Light:
    Red
    Green

def picked(names: list[Circle | str], at: int) -> (Circle | str)?:
    return names.get(at)

def main(stdout: Stdout):
    names: list[Circle | str] = [Circle(radius=1.0), "text"]
    for at in [1, 0, 5]:
        found = picked(names, at)
        stdout.print(found, f"{found}", str(found))
    lights = [Light.Green]
    circles = [Circle(radius=3.0)]
    stdout.print(f"{lights.get(0)} {lights.get(3)} {circles.get(0)} {circles.get(2)}")
"#;

const OPTIONAL_UNION_SHOWN_PRINTS: &str = "text text text\nCircle(radius=1.0) Circle(radius=1.0) \
                                            Circle(radius=1.0)\nNone None None\nLight.Green None \
                                            Circle(radius=3.0) None\n";

/// A text growing in a field: short then long, from each kind of text, and with a copy held
/// elsewhere that has to keep what it had.
#[test]
fn a_text_growing_in_a_field_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "text_in_a_field",
        r#"struct Log:
    text = ""
    hp = 0

    def add(ref self, more: str):
        self.text += more

struct World:
    log = Log()

def main(stdout: Stdout):
    mut log = Log()
    log.add("short")
    stdout.print(log.text, len(log.text))
    held = log.text
    log.add(" and a good deal longer than a header can hold")
    stdout.print(held, log.text)
    kept = log.text
    log.text += " été"
    log.text += log.text
    stdout.print(kept, log.text, len(log.text))
    mut world = World()
    for at in range(100):
        world.log.text += str(at)
    world.log.hp += 1
    stdout.print(world.log.text, world.log.hp)
    copy = world
    world.log.text += "!"
    stdout.print(len(copy.log.text), len(world.log.text))
    stdout.print(str(-12), str(0), str(9007199254740993), str(1.5), str(2.0), str(-0.0), str(1e300), str(-1.7976931348623157e308))
"#,
    )
}

/// A program's own types named like std's, holding only fields kept in place, print under their
/// own names: alone, inside another struct, in a list, a dict and an f-string. Inside, each is
/// marked apart from std's type of the same name, and printing one in place once showed the mark,
/// `Match'(found=True)`. Types holding a block, as in the test above, print another way, which
/// left this one unseen.
#[test]
fn own_types_named_like_std_s_print_under_their_own_names() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing("own_std_names", OWN_STD_NAMES, OWN_STD_NAMES_PRINT)
}

const OWN_STD_NAMES: &str = r#"# Types named like std's, each holding only numbers and bools.

struct Match:
    found: bool

struct Counter:
    count: int

struct Option:
    value: int

struct Id:
    number: int

struct Duration:
    seconds: float

struct Both:
    hit: Match
    tally: Counter

def main(stdout: Stdout):
    stdout.print(
        Match(found=True),
        Counter(count=1),
        Option(value=2),
        Id(number=3),
        Duration(seconds=1.5),
    )
    both =Both(hit=Match(found=False), tally=Counter(count=4))
    stdout.print(both)
    stdout.print([Match(found=True), Match(found=False)], {"one": Counter(count=5)})
    stdout.print(f"{Id(number=6)} and {Option(value=7)}")
"#;

const OWN_STD_NAMES_PRINT: &str = r#"Match(found=True) Counter(count=1) Option(value=2) Id(number=3) Duration(seconds=1.5)
Both(hit=Match(found=False), tally=Counter(count=4))
[Match(found=True), Match(found=False)] {"one": Counter(count=5)}
Id(number=6) and Option(value=7)
"#;

/// Reading a string that isn't ASCII goes on from where the last read got to, so reading it in
/// order takes a step for each character. A place kept for a string that's since moved, grown or
/// been let go of, with its address used again, would give a wrong character and no failure.
const CHARACTER_PLACES: &str = r#"def long_text() -> str:
    mut parts = ["héllo wörld "]
    for i in range(40):
        parts.append(f"ça {i} 日本語 🦊 ")
    return "".join(parts)

def show_all(text: str) -> str:
    mut out = []
    for at in range(len(text)):
        out.append(text[at])
    return "".join(out)

def main(stdout: Stdout):
    text = long_text()
    stdout.print(len(text), show_all(text) == text)
    # Backward, forward, jumps, ends, negative.
    mut seen = []
    mut back = len(text) - 1
    while back >= 0:
        seen.append(text[back])
        back -= 1
    stdout.print(seen[0], seen[1], seen[len(seen) - 1], len(seen))
    stdout.print(text[0], text[1], text[-1], text[-2], text[5], text[100], text[3], text[len(text) - 1])
    mut jumps = []
    for at in [0, 200, 1, 199, 50, 51, 49, -1, -200, 7]:
        jumps.append(text[at])
    stdout.print(jumps)
    # Slices: every way of bounding one, inside, past the ends, empty, backward.
    stdout.print(text[:5], text[5:], text[1:6], text[-5:], text[:-200], text[-3:-1], text[3:3], text[9:2])
    stdout.print(text[0:100000], text[-100000:3], text[200:205], text[205:200], len(text[:]))
    mut pieces = []
    mut piece_at = 0
    while piece_at < len(text):
        pieces.append(text[piece_at:piece_at + 3])
        piece_at += 37
    stdout.print(pieces)
    # A one-character slice of each width.
    stdout.print(text[1:2], "日本語"[1:2], "🦊x"[0:1], "a🦊"[1:], "é"[0:1], "é"[1:])
    # Two strings in turn, each with its own place.
    other = "ñandú " * 30
    mut turns = []
    mut turn = 0
    while turn < 60:
        turns.append(text[turn])
        turns.append(other[turn])
        turn += 7
    stdout.print(turns)
    # A string growing in place while it's read.
    mut grown = "é"
    for i in range(200):
        grown += "ü" if i % 3 == 0 else "a"
        if grown[-1] != grown[len(grown) - 1]:
            stdout.print("wrong")
    stdout.print(len(grown), grown[100], grown[-1], grown[150:153])
    # Strings let go of, their addresses free for new ones with other text.
    for round in range(200):
        made = f"é{round} ümläut ümläut ümläut ümläut ümläut"
        last = made[len(made) - 1]
        middle = made[10]
        if last != "t":
            stdout.print("wrong", round, last)
        if round % 50 == 0:
            stdout.print(middle, made[2:6])
    # A block moved by `+=`, read at the same place before and after, past and before the cursor.
    mut moved = "é" * 3
    mut before = moved[2]
    for i in range(300):
        moved += "日"
        before = moved[len(moved) - 2]
    stdout.print(len(moved), before, moved[1], moved[2], moved[3], moved[299], moved[-1], moved[1:4])
    # The address of a string let go of, used by another with different text, at the same place.
    mut wrong = 0
    for round in range(400):
        first = "ab" * 20 + f"é{round}" + "日本" * 20
        at_first = first[42]
        second = "é" * 30 + f"x{round}" + "ü" * 30
        at_second = second[42]
        if at_first != "0" and at_first != "1" and at_first != "2" and at_first != "3" and at_first != "é" and at_first != "4" and at_first != "5" and at_first != "6" and at_first != "7" and at_first != "8" and at_first != "9" and at_first != "日" and at_first != "本":
            wrong += 1
        if at_second != "ü":
            wrong += 1
    stdout.print(wrong)
    # Inline strings, read directly, and the same text as a block.
    short = "日本é"
    stdout.print(short[0], short[1], short[2], short[-1], short[1:], short[:1], len(short))
    # Other things on non-ASCII text.
    stdout.print(text[:20].upper(), text[3:9].find("w"), text[:8] + "é", f"{text[:4]}!", text[:4] == "héll", text[1] == "é")
    stdout.print(text[100000])
"#;

/// A string's lengths needn't be read again when a struct's field changes, as a field is never
/// a block's header. They do when the string itself changes: here it grows in place, moves to a
/// new block and gets replaced, while a field changes beside it in the same loop.
#[test]
fn a_strings_length_is_read_again_when_it_changes_beside_a_field() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Reader:
    text: str
    at = 0
    seen = 0

    def grow(ref self, more: str):
        self.text += more
        self.at += 1

    def read(ref self) -> int:
        mut total = 0
        while self.at < len(self.text):
            if self.text[self.at] == "x":
                total += 1
            self.at += 1
            self.seen = len(self.text)
        return total

    def read_growing(ref self) -> int:
        mut total = 0
        while self.at < len(self.text) and len(self.text) < 400:
            if self.text[self.at] == "a":
                self.text += "ax"
            self.at += 1
            total += len(self.text)
        return total

    def read_replacing(ref self) -> int:
        mut total = 0
        while self.at < len(self.text):
            if self.at == 2:
                self.text = "a replacement long enough to have its own block of text"
            total += len(self.text)
            self.at += 1
        return total

def main(stdout: Stdout):
    mut one = Reader(text="xaxax long enough to have a block of its own")
    stdout.print(one.read(), one.at, one.seen)
    mut two = Reader(text="a string long enough to have a block of its own ")
    stdout.print(two.read_growing(), two.at, len(two.text))
    mut three = Reader(text="short")
    stdout.print(three.read_replacing(), three.at, three.text)
    mut four = Reader(text="short")
    for round in range(40):
        four.grow("é" if round % 7 == 0 else "ab")
        stdout.print(len(four.text), four.text[four.at - 1], four.at)
    mut readers = [Reader(text="xx long enough to have a block of its own"), Reader(text="x")]
    for ref reader in readers:
        reader.grow("x")
        stdout.print(reader.read(), reader.at, reader.seen)
"#;
    // Whether a read moves past a write is the optimizer's choice, so with it, too.
    for (name, how) in
        [("lengths_beside_fields", &[][..]), ("lengths_beside_fields_release", &["--release"][..])]
    {
        let (ours, wanted) = both_built(name, source, how)?;
        assert_eq!(ours, wanted);
    }
    Ok(())
}

#[test]
fn reading_a_string_that_isnt_ascii_finds_the_right_character() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned("character_places", CHARACTER_PLACES)
}

/// Reading and slicing a long string in order, one accented letter in it. How long this takes
/// is held by the `json_unicode` kernel; a test this size says only that it's right.
#[test]
fn reading_a_string_that_isnt_ascii_in_order_takes_a_step_for_each_character() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "character_steps",
        "def main(stdout: Stdout):\n    text = \"é\" + \"a\" * 3000\n    mut found = 0\n    for at in range(len(text)):\n        if text[at] == \"a\":\n            found += 1\n    mut pieces = 0\n    for at in range(len(text) - 3):\n        pieces += len(text[at:at + 3])\n    stdout.print(found, pieces)\n",
    )
}

/// Reading a string that isn't ASCII by position, as a parser does: the cursor's character again,
/// the next, characters of each width, back and from the end, positions outside it, an empty
/// string, and slices, after which reading carries on from where it was.
#[test]
fn reading_characters_by_position_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "characters_by_position",
        r#"def words(text: str) -> list[str]:
    mut found = []
    mut at = 0
    while at < len(text):
        while at < len(text) and text[at] == " ":
            at += 1
        start = at
        while at < len(text) and text[at] != " ":
            at += 1
        if at > start:
            found.append(text[start:at])
    return found

def main(stdout: Stdout):
    text = "fóx ünïcode 日本語 🦊🦊 and plain ascii past an inline header é"
    stdout.print(words(text))
    stdout.print(words(""), words("é"), words(" é 🦊 "))
    mut seen = []
    for at in [0, 0, 1, 1, 2, 5, 4, 30, 29, 31, -1, -2, -60, 2, 3, 13, 12, 14, 15, 16, 17]:
        if -len(text) <= at and at < len(text):
            seen.append(f"{at}={text[at]}")
    stdout.print("".join(seen))
    stdout.print(text[4:11], text[12:15], text[16:18], text[-1:], text[:3], text[5])
    mut total = 0
    for at in range(len(text)):
        total += text[at].code()
        if at % 7 == 0:
            total += text[at // 2].code()
    stdout.print(total)
"#,
    )
}

/// Each character read twice, as a parser checks one and then takes it, and the few before it
/// sliced off, in text with characters of each width: a slice of ASCII is found as many bytes
/// back as it has characters, and one taking in part of a wider character is walked to instead.
/// Then jumps ahead, from the end, and the last character twice.
#[test]
fn reading_again_and_slicing_back_in_text_that_isnt_ascii() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "reading_again_slicing_back",
        r#"def main(stdout: Stdout):
    text = "ab日c🦊de é f" + "x" * 8 + "ñ"
    mut out = []
    for at in range(len(text)):
        first = text[at]
        again = text[at]
        out.append(f"{first}{again}")
        for back in range(1, 4):
            if at >= back:
                out.append(text[at - back:at])
    stdout.print("|".join(out))
    stdout.print(text[0], text[4], text[9], text[3], text[-1], text[-1], text[len(text) - 1], text[2], text[2])
"#,
        "aa|bb|a|日日|b|ab|cc|日|b日|ab日|🦊🦊|c|日c|b日c|dd|🦊|c🦊|日c🦊|ee|d|🦊d|c🦊d|  |e|de|🦊de|éé| |e |de |  |é| é|e é|ff| |é | é |xx|f| f|é f|xx|x|fx| fx|xx|x|xx|fxx|xx|x|xx|xxx|xx|x|xx|xxx|xx|x|xx|xxx|xx|x|xx|xxx|xx|x|xx|xxx|ññ|x|xx|xxx\na 🦊   c ñ ñ ñ 日 日\n",
    )
}

/// Text that isn't ASCII, read in order, backwards, each twice, by strides, all over and from the
/// end, gives the characters a loop over it gives, and slices of three end where they should. Its
/// runs of ASCII are shorter than a string's cursor can count, just as long, and longer, and some
/// of its characters are two, three and four bytes. The checking build checks each run is inside
/// the text.
#[test]
fn reading_text_that_isnt_ascii_in_any_order_finds_the_characters_a_loop_does() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "characters_in_any_order",
        r#"def check(text: str, places: list[int]) -> int:
    chars = [c for c in text]
    mut wrong = 0
    for at in places:
        if text[at] != chars[at]:
            wrong += 1
        if at >= 3 and text[at - 3:at] != "".join(chars[at - 3:at]):
            wrong += 1
    return wrong

def main(stdout: Stdout):
    for text in [
        "é" + "a" * 200 + "日" + "b" * 63 + "🦊" + "c" * 64 + "ñ",
        "x" * 62 + "é" + "y" * 63 + "é" + "z" * 65 + "日本語のテキスト" * 5,
        "a日" * 40 + "end",
        "🦊" * 30 + "é" * 8 + "1234567",
    ]:
        n = len(text)
        onward = [at for at in range(n)]
        back = [n - 1 - at for at in range(n)]
        twice = [at // 2 for at in range(n * 2)]
        strides = [at * 7 % n for at in range(n)]
        jumps = [at * at * 31 % n for at in range(n)]
        from_end = [-1 - at for at in range(n)]
        wrong = [check(text, places) for places in [onward, back, twice, strides, jumps, from_end]]
        stdout.print(n, wrong)
"#,
        "331 [0, 0, 0, 0, 0, 0]\n232 [0, 0, 0, 0, 0, 0]\n83 [0, 0, 0, 0, 0, 0]\n45 [0, 0, 0, 0, 0, 0]\n",
    )
}

/// Runs of ASCII around 255 characters, the most a run has in a program with one thread, and text
/// that's all ASCII, read in every order. Then the same text read by several threads at once, where
/// each moves the run the others are reading by, so all of it is in one word there.
#[test]
fn long_runs_of_ascii_are_read_right_on_one_thread_and_shared_by_several() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = |places: &str| {
        format!(
            r#"def wrong_at(text: str, chars: list[str], step: int) -> int:
    n = len(text)
    mut wrong = 0
    for at in range(n):
        place = at * step % n
        if text[place] != chars[place] or text[place - n] != chars[place]:
            wrong += 1
        if place >= 3 and text[place - 3:place] != "".join(chars[place - 3:place]):
            wrong += 1
    return wrong

def main(stdout: Stdout):
    letters = "abcdefghijklmnopqrstuvwxyz0123456789" * 10
    for text in [
        "é" + letters[:254] + "日" + letters[:255] + "🦊" + letters[:256] + "ñ" + letters[:300],
        letters[:63] + "é" + letters[:64] + "é" + letters[:65],
        letters,
    ]:
        chars = [c for c in text]
        stdout.print(len(text), sum(wrong_at(text, chars, step) for step in {places}))
"#
        )
    };
    let said = "1069 0\n194 0\n360 0\n";
    let steps = "[1, 1, 7, 31, 1068, 2]";
    prints_built_checking_proofs_too("long_runs", &source(steps), said)?;
    prints_built_checking_proofs_too("long_runs_shared", &source(&format!("parallel({steps} * 20)")), said)
}

/// A slice taken from far behind where a text is being read leaves the reading where it was: finding
/// the slice's start may move the text's run of ASCII there, and all of it is put back.
#[test]
fn slicing_far_from_where_a_text_is_read_leaves_the_reading_where_it_was() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "slicing_far_behind",
        r#"def main(stdout: Stdout):
    text = "日é" * 45 + "abcdefghijklmnopqrstuvwxyz" * 2 + "🦊" * 9
    chars = [c for c in text]
    mut wrong = 0
    for at in range(0, len(text) - 3, 5):
        for start in range(0, len(text) - 21, 3):
            for size in [2, 15, 21]:
                if text[at] != chars[at]:
                    wrong += 1
                if text[start:start + size] != "".join(chars[start:start + size]):
                    wrong += 1
                if text[at + 3] != chars[at + 3]:
                    wrong += 1
    stdout.print(len(text), wrong)
"#,
        "151 0\n",
    )
}

/// A text read while it grows, where it is and into a bigger block: what was known of its ASCII
/// stays right once a wider character is on its end, and a block it moves to starts with nothing
/// known.
#[test]
fn a_text_read_as_it_grows_gives_the_characters_added() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "read_as_it_grows",
        r#"def wrong_in(text: str, chars: list[str]) -> int:
    n = len(chars)
    mut wrong = 0 if len(text) == n else 1
    for at in [0, n // 2, n - 2, n - 1, n // 3]:
        if at >= 0 and text[at] != chars[at]:
            wrong += 1
    return wrong

def main(stdout: Stdout):
    for wide in [1000, 40, 7, 2]:
        mut text = ""
        mut words = ""
        mut joined = ""
        mut wrong = 0
        mut chars: list[str] = []
        for at in range(400):
            c = "é" if at % wide == wide - 1 else "🦊" if at % 97 == 96 else "abcdefg"[at % 7]
            chars.append(c)
            text += c
            joined = joined + c
            words += f"{c}"
            wrong += wrong_in(text, chars) + wrong_in(words, chars) + wrong_in(joined, chars)
        kept = text
        text += "ü end"
        if kept[-1] != chars[-1] or text[-5] != "ü" or text[-1] != "d" or text[399] != chars[399]:
            wrong += 1
        stdout.print(wide, len(text), wrong)
"#,
        "1000 405 0\n40 405 0\n7 405 0\n2 405 0\n",
    )
}

/// A loop over a string's characters: a text all ASCII takes a byte at a time with nothing to
/// test, and any other its characters' bytes, whether it's inline or a block's, and the body
/// breaking, going on, or looping over text of its own.
#[test]
fn looping_over_characters_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "character_loops",
        r##"def kinds(text: str) -> str:
    mut out = []
    for c in text:
        if c == " ":
            out.append("_")
        elif c.isdigit():
            out.append("#")
        elif c == "é" or c == "🦊":
            out.append("*")
        else:
            out.append(c)
    return "".join(out)

def until(text: str, stop: str) -> int:
    mut seen = 0
    for c in text:
        if c == stop:
            break
        if c == "a":
            continue
        seen += 1
    return seen

def main(stdout: Stdout):
    for text in ["", "a", "short ascii", "héllo wörld 🦊 and 日本", "a much longer ASCII text than any inline header can hold",
                 "a much longer text than a header holds, ending in é", "🦊🦊🦊🦊🦊🦊🦊🦊🦊", "x1 y2 z3 " * 20]:
        stdout.print(kinds(text), until(text, stop="z"), until(text, stop="🦊"), len(text))
    mut joined = []
    for c in "nested é":
        for d in "ab":
            joined.append(c + d)
    stdout.print("".join(joined))
    mut changed = 0
    for c in "rename ü inside":
        more = c + "!"
        changed += len(more)
    stdout.print(changed)
    words = ["plain", "wörd", "日本語", "long enough ascii word to need a block of its own"]
    stdout.print([sum(1 for c in w if c != "o") for w in words])
"##,
    )
}

/// Reading characters and short parts of text that isn't ASCII, in order, makes nothing.
#[test]
fn reading_text_that_isnt_ascii_makes_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let made =
        "def main(stdout: Stdout):\n    text = \"é\" + \"abc日\" * 1000\n    stdout.print(len(text))\n";
    let read = "def main(stdout: Stdout):\n    text = \"é\" + \"abc日\" * 1000\n    mut found = 0\n    mut size = 0\n    for at in range(len(text) - 2):\n        if text[at] == \"日\":\n            found += 1\n        size += len(text[at:at + 2])\n    stdout.print(found, size)\n";
    let (made, read) = (counts_of("text_made", made)?, counts_of("text_read", read)?);
    assert_eq!(count(&read, "allocations"), count(&made, "allocations"), "{made} / {read}");
    Ok(())
}

/// `int.parse` reads a short int written plainly where its text is, and leaves everything else
/// to the runtime: so each of these reads as Rust's `trim().parse::<i64>()` reads it, on either
/// side of 18 digits, with a sign, with space around it, past the top, and in a block.
#[test]
fn an_int_read_from_text_is_read_the_same_however_its_written() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "int_read_plainly",
        "def main(stdout: Stdout):
    texts = [
        \"0\", \"-0\", \"7\", \"-7\", \"007\", \"123456789012345678\", \"-123456789012345678\",
        \"1234567890123456789\", \"-9223372036854775808\", \"9223372036854775807\",
        \"9223372036854775808\", \" 42 \", \"+5\", \"4_2\", \"\", \"-\", \"--1\", \"12a\", \"a12\",
        \"\u{661}\u{662}\", \"000000000000000000000000000042\", \"-00000000000000000000000000042\",
    ]
    for text in texts:
        n = int.parse(text) except problem:
            stdout.print(\"failed:\", problem.message())
            continue
        stdout.print(n)
",
        "0\n0\n7\n-7\n7\n123456789012345678\n-123456789012345678\n\
         1234567890123456789\n-9223372036854775808\n9223372036854775807\n\
         failed: \"9223372036854775808\" isn't an int\n42\n5\n\
         failed: \"4_2\" isn't an int\nfailed: \"\" isn't an int\nfailed: \"-\" isn't an int\n\
         failed: \"--1\" isn't an int\nfailed: \"12a\" isn't an int\nfailed: \"a12\" isn't an int\n\
         failed: \"\u{661}\u{662}\" isn't an int\n42\n-42\n",
    )
}

#[test]
fn numbers_calls_and_printing_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "numbers",
        "from std.math import sqrt\n\ndef fib(n: int) -> int:\n    if n < 2: return n\n    return fib(n - 1) + fib(n - 2)\n\ndef main(stdout: Stdout):\n    stdout.print(\"fib\", fib(20), sqrt(2.0), 1.5 > 1.0)\n    stdout.print(7 // -2, 7 % -2, -7 // 2, -7 % 2, -(3))\n    mut total = 0\n    for i in range(5):\n        total += i * i\n    stdout.print(total)\n",
    )
}

/// An int's text is written natively, digit pairs from the last: every length of digits, both
/// ends of `int`, signs, and appended to a growing string, in `str` and in an f-string.
#[test]
fn an_ints_text_of_every_length_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "int_text",
        r#"def main(stdout: Stdout):
    mut power = 1
    mut out = ""
    for _ in range(19):
        stdout.print(str(power - 1), str(power), str(power + 1), str(-power), f"[{power * 3}]")
        out += str(power) + ","
        power *= 10
    biggest = 9223372036854775807
    stdout.print(str(biggest), str(-biggest - 1), f"{-biggest - 1}", str(0), str(-0))
    stdout.print(out, len(out))
"#,
    )
}

/// A builtin's value nothing keeps is still made and let go of natively, each on a line of its own,
/// with what's printed after the same.
#[test]
fn a_value_nothing_keeps_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "discarded",
        r#"def doubled(xs: list[int]) -> list[int]:
    return [x * 2 for x in xs]

def main(stdout: Stdout):
    scores = [3, 1, 2]
    _ = sorted(scores)
    _ = str(42)
    _ = "a,b".split(",")
    _ = doubled(scores)
    stdout.print(scores, sorted(scores))
"#,
    )
}

/// A struct holding a text, sent to a task and read there through its inbox's loop, then sent back
/// as it is and inside an f-string, comes back whole at every length around the most a header
/// holds in itself, on one thread and on many. The inbox's generator once kept each `Event` in its
/// item slot without an owner of its text, so a text in a block of its own was freed under it.
#[test]
fn a_received_struct_s_text_sent_on_comes_back_whole_at_every_length() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("received_text_sent_on")?;
    let program = dir.join("sent_on.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Closed, Crashed, Inbox, Sender, channel

struct Event:
    user: int
    text: str

def reader(inbox: Inbox[Event], out: Sender[str]) fails Closed:
    for event in inbox:
        out.send(event.text)?
        out.send(f"got {event.text}")?
    return

def text_of(length: int, n: int) -> str:
    return "".join(["x" for _ in range(length - 1)]) + str(n)

def main(stdout: Stdout) fails Closed | Crashed:
    for length in [20, 23, 24, 28, 31, 32, 40, 64]:
        mut whole = 0
        with channel[str](size=16) as results:
            back = results.sender()
            with launch((inbox) => reader(inbox, back), inbox_size=4)? as to_reader:
                for n in range(5):
                    to_reader.send(Event(user=n, text=text_of(length, n=n)))?
            for n in range(5):
                sent = text_of(length, n=n)
                if (results.receive() else "") == sent:
                    whole += 1
                if (results.receive() else "") == f"got {sent}":
                    whole += 1
        stdout.print(length, whole)
    return
"#,
    )?;
    let wanted = "20 10\n23 10\n24 10\n28 10\n31 10\n32 10\n40 10\n64 10\n";
    prints_with_nothing_left(&dir, &program, wanted, &["1", "4", "16"])
}

/// A string across lines in `"""`s, plain and as an f-string, prints its lines less the spaces
/// before its closing `"""`, ending with the newline before that line (#294).
#[test]
fn strings_in_triple_quotes_print_their_lines() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "triple_quoted",
        "def main(stdout: Stdout):\n    name = \"Ada\"\n    usage = \"\"\"\n        Usage: tool <path>\n\n          \
         --dry-run\n        \"\"\"\n    stdout.print(usage)\n    stdout.print(f\"\"\"\n        Hello, {name}!\n        \
         \"\"\")\n",
        "Usage: tool <path>\n\n  --dry-run\n\nHello, Ada!\n\n",
    )
}

/// An f-string made in one go from its pieces where they are: strings inline and in blocks,
/// ASCII or not, ints at their ends, floats short and long, formats, values written out, and
/// results that fit in a header and that don't, on both sides of 23 bytes.
#[test]
fn f_strings_made_in_one_go_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned("f_strings_in_one_go", F_STRINGS_IN_ONE_GO)
}

/// `text += f"..."`, and `text = text + f"..."`, write the f-string's pieces on the end of the
/// text where they are, with no text made for the f-string: counted, not timed, a block for each
/// piece once. Then what each gives: onto an inline text and a block, a copy kept first keeping
/// what it had, the text read in its own f-string, through a `ref` parameter, and growing past
/// its room with characters of more than a byte.
#[test]
fn an_f_string_added_to_a_text_goes_on_its_end() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let counted = |rounds: usize| -> std::io::Result<(u64, u64)> {
        let source = format!(
            "def main(stdout: Stdout):\n    mut out = \"\"\n    mut through = \"start\"\n    for at in range({rounds}):\n        out += f\"an item numbered {{at}} in the list; \"\n        through = through + f\", and {{at}} more besides that\"\n    stdout.print(len(out), len(through))\n    return\n"
        );
        let said = counts_of(&format!("f_string_added_{rounds}"), &source)?;
        let number = |name: &str| count(&said, name).unwrap_or(u64::MAX);
        Ok((number("allocations"), number("allocated_bytes")))
    };
    let (small, small_bytes) = counted(10_000)?;
    let (big, big_bytes) = counted(40_000)?;
    // A handful, whatever the count: each text's few regrowths, where each piece made one.
    assert!(small < 200 && big < 200, "{small} and {big} allocations");
    assert!(big_bytes < small_bytes * 6, "{small_bytes} bytes, then {big_bytes}");
    prints_in_both_builds(
        "f_string_added",
        "def put(ref out: str, n: int):\n    out += f\" and number {n} put through a ref parameter\"\n\ndef main(stdout: Stdout):\n    mut out = \"\"\n    out += f\"{1.5} short\"\n    out += f\", then a piece long enough to need a block: {42}\"\n    kept = out\n    out += f\" / {out}\"\n    out = out + f\" (wrote {len(kept)} bytes before)\"\n    put(ref out, 7)\n    stdout.print(out)\n    stdout.print(kept)\n    mut grown = \"\u{fc}\"\n    for at in range(12):\n        grown += f\"{at}\u{e9}\"\n    stdout.print(len(grown), grown)\n    return\n",
        "1.5 short, then a piece long enough to need a block: 42 / 1.5 short, then a piece long enough to need a block: 42 (wrote 55 bytes before) and number 7 put through a ref parameter\n1.5 short, then a piece long enough to need a block: 42\n27 \u{fc}0\u{e9}1\u{e9}2\u{e9}3\u{e9}4\u{e9}5\u{e9}6\u{e9}7\u{e9}8\u{e9}9\u{e9}10\u{e9}11\u{e9}\n",
    )
}

/// An f-string's literal pieces go on a text with their bytes and characters known where it is
/// built, and an int's with its characters taken as its bytes: short ones as headers, ASCII or not
/// and up to exactly 23 bytes, and longer ones from their blocks. Each length and slice counts
/// characters as `+` does, onto an inline text and onto a block.
#[test]
fn an_f_strings_known_pieces_go_on_counted() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "f_string_known_pieces",
        r#"def main(stdout: Stdout):
    mut out = ""
    n = -9223372036854775807 - 1
    for at in range(3):
        out += f"<{at}>é日{n}|exactly twenty-three!|{at * -7}twenty-four bytes long.|日本語の文字で!!{at}|a literal of more than twenty-three bytes, ünï🦊|"
    stdout.print(len(out), out[0:3], out[len(out) - 3:len(out)], out[60:70])
    stdout.print(out)
    mut short = "ab"
    short += f"{5}é"
    stdout.print(len(short), short, short[2:4])
    mut plain = ""
    plain += f"x{12}y"
    stdout.print(len(plain), plain)
"#,
        "399 <0> ï🦊|  bytes lon\n<0>é日-9223372036854775808|exactly twenty-three!|0twenty-four bytes long.|日本語の文字で!!0|a literal of more than twenty-three bytes, ünï🦊|<1>é日-9223372036854775808|exactly twenty-three!|-7twenty-four bytes long.|日本語の文字で!!1|a literal of more than twenty-three bytes, ünï🦊|<2>é日-9223372036854775808|exactly twenty-three!|-14twenty-four bytes long.|日本語の文字で!!2|a literal of more than twenty-three bytes, ünï🦊|\n4 ab5é 5é\n4 x12y\n",
    )
}

const F_STRINGS_IN_ONE_GO: &str = r#"struct Point:
    x: int
    y: int

enum Shape:
    Dot
    Box(side: float)

def main(stdout: Stdout):
    short = "fóx"
    long = "a string long enough that it can't be held inline, ünïcode too"
    empty = ""
    n = -9223372036854775807 - 1
    big = 123456789012345678
    tiny = 2.2250738585072014e-308
    stdout.print(f"{short}")
    stdout.print(f"{long}")
    stdout.print(f"[{empty}]")
    stdout.print(f"{n}|{big}|{0}")
    stdout.print(f"{tiny}|{1.5}|{-0.0}|{1e300}")
    stdout.print(f"{True} {False}")
    stdout.print(f"{Point(x=1, y=2)} {Shape.Dot} {Shape.Box(side=2.5)}")
    stdout.print(f"{[1, 2, 3]}")
    stdout.print(f"{n:,}|{1.25:.3f}|{big:,}")
    stdout.print(f"{short}{short}{short}{short}{short}{short}{short}{short}")
    stdout.print(f"ünï{short}çø{long}{n}")
    stdout.print(f"exactly twenty-three!{short}"[0:5])
    stdout.print(f"{short} is {len(short)} chars")
    mut total = 0
    for i in range(1000):
        line = f"{i}: {short}-{long}" if i % 2 == 0 else f"{i}{i}"
        total += len(line)
    stdout.print(total)
"#;

/// Values whose types write their own text, printed inside others, in every place they can be.
const OWN_TEXT_INSIDE: &str = "\
struct Tag:
    name: str

    def str(self, ref out: StrWriter):
        out.write(\"<\" + self.name + \">\")

struct Pair:
    x = 0
    y = 0

    def str(self, ref out: StrWriter):
        out.write(f\"{self.x}/{self.y}\")

enum Light:
    Red
    Green(level: int)

    def str(self, ref out: StrWriter):
        out.write(\"light\")

struct Holder:
    tag: Tag
    pair: Pair
    count = 1

def main(stdout: Stdout):
    stdout.print([Tag(name=\"a\"), Tag(name=\"b\" * 40)])
    stdout.print([Pair(x=1), Pair(y=2)])
    stdout.print([Light.Red, Light.Green(level=2)])
    stdout.print([(Tag(name=\"t\"), 1)])
    maybe: list[Pair?] = [Pair(), None]
    stdout.print(maybe)
    stdout.print([Holder(tag=Tag(name=\"h\"), pair=Pair(x=9))])
    stdout.print(f\"before {[Pair(x=5)]} after\")
    stdout.print(Tag(name=\"top\"), Pair(y=3))
    stdout.print([[Pair(x=7)], []])
";

#[test]
fn own_text_inside_other_values_is_written_by_native_code() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("own-text-inside")?;
    let program = dir.join("program.fen");
    std::fs::write(&program, OWN_TEXT_INSIDE)?;
    let executable = dir.join("program");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    let pinned_outcome = pinned_outcome("own_text_inside")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(apart_from(&dir, outcome(&ran)), pinned_outcome);
    Ok(())
}

/// A value whose field writes its own text prints the same alone as inside a union or a list:
/// the channel's `TimedOut`, whose `Duration` has its own `def str`, didn't build printed alone.
#[test]
fn a_value_whose_field_writes_its_own_text_prints_the_same_alone() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Tag:
    name: str

    def str(self, ref out: StrWriter):
        out.write("<" + self.name + ">")

error Late:
    tag: Tag
    after: int

error Gone:
    why: str

struct Holder:
    tag: Tag

def main(stdout: Stdout):
    late = Late(tag=Tag(name="t"), after=3)
    stdout.print(late)
    either: Late | Gone = late
    stdout.print(either)
    stdout.print([late])
    held = Holder(tag=Tag(name="h"))
    stdout.print(held)
    stdout.print([held])
    stdout.print(f"{held} and {late}")
"#;
    let dir = folder("own-text-alone")?;
    let program = dir.join("program.fen");
    std::fs::write(&program, source)?;
    let executable = dir.join("program");
    let path = |file: &Path| file.display().to_string();
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"].into_iter().chain(how.iter().copied()).collect();
        let built = fennec(&[&args[..], &[&path(&program), "-o", &path(&executable)]].concat(), &dir)?;
        assert!(built.status.success(), "{how:?}: {}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).output_within()?;
        let printed = String::from_utf8_lossy(&ran.stdout).into_owned();
        let lines: Vec<&str> = printed.lines().collect();
        let [alone, in_union, in_list, holder, holders, formatted] = lines[..] else {
            panic!("{how:?}: {printed}{}", String::from_utf8_lossy(&ran.stderr));
        };
        assert!(alone.contains("<t>"), "{how:?}: {printed}");
        assert_eq!(alone, in_union, "{how:?}");
        assert_eq!(format!("[{alone}]"), in_list, "{how:?}");
        assert!(holder.contains("<h>"), "{how:?}: {printed}");
        assert_eq!(format!("[{holder}]"), holders, "{how:?}");
        assert_eq!(formatted, format!("{holder} and {alone}"), "{how:?}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A value written in place, with no string or list in it, that writes its own text or has a
/// field that does, shows that text printed alone, in a tuple, in an f-string, through `repr` and
/// as an optional's value, as it does inside a list. Native code wrote it field by field, so a
/// `Duration` in a struct showed as `Duration(nanos=300000000)` and not `300ms`.
#[test]
fn a_value_in_place_whose_field_writes_its_own_text_shows_that_text() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "own_text_in_place",
        r#"from std.time import Duration

struct Wait:
    after: Duration
    tries = 1

struct Pair:
    x = 0
    y = 0

    def str(self, ref out: StrWriter):
        out.write(f"{self.x}/{self.y}")

struct Segment:
    start: Pair
    end: Pair

def main(stdout: Stdout):
    waited = Wait(after=300ms)
    stdout.print(waited)
    stdout.print((300ms, 1), (Pair(x=1), 2))
    stdout.print(f"{waited} {Segment(start=Pair(x=1), end=Pair(y=2))}")
    stdout.print(repr(waited), [waited])
    maybe: Wait? = waited
    stdout.print(maybe)
"#,
        "Wait(after=300ms, tries=1)\n(300ms, 1) (1/0, 2)\nWait(after=300ms, tries=1) Segment(start=1/0, end=0/2)\n\
         Wait(after=300ms, tries=1) [Wait(after=300ms, tries=1)]\nWait(after=300ms, tries=1)\n",
    )
}

/// Every shape of value printing reads from its block, nested, with text that needs quoting.
const SHOWN_VALUES: &str = "\
from std.collections import Table

struct Point:
    x = 0
    y = 0.5

struct Named:
    name: str
    tags: list[str]
    near: Point
    next: str?

struct Empty:
    pass

enum Shape:
    Dot
    Circle(radius: float, label: str)
    Box(corner: Point)

def main(stdout: Stdout):
    stdout.print([1, -2, 3])
    stdout.print([1.5, 2.0, 1e30, 0.1])
    stdout.print([True, False])
    stdout.print([\"plain\", \"with \\\"quotes\\\"\", \"line\\nbreak\", \"été\", \"\"])
    stdout.print([[1], [], [2, 3]])
    stdout.print([(1, \"a\"), (2, \"b\")])
    stdout.print([(1,)])
    stdout.print([Point(x=1), Point()])
    named = Named(name=\"n\", tags=[\"a\", \"b\"], near=Point(x=3), next=None)
    stdout.print([named, Named(name=\"m\" * 40, tags=[], near=Point(), next=\"s\" * 40)])
    stdout.print(f\"{[named]}\")
    stdout.print([Empty()])
    stdout.print([Shape.Dot, Shape.Circle(radius=1.5, label=\"c\"), Shape.Box(corner=Point())])
    stdout.print({\"a\": 1, \"long key that isn't inline, at all, in any way\": 2})
    empty: dict[str, int] = {}
    stdout.print(empty)
    stdout.print({1, 2})
    stdout.print({\"a\", \"b\"})
    none: set[int] = set()
    stdout.print(none)
    maybe: list[int?] = [1, None]
    stdout.print(maybe)
    words: list[str?] = [\"a\", None]
    stdout.print(words)
    points: list[Point?] = [Point(), None]
    stdout.print(points)
    mut map = Table[str]()
    first = map.add(\"a\")
    second = map.add(\"b\")
    _ = map.add(\"c\")
    _ = map.remove(second)
    stdout.print(map)
    stdout.print([first])
";

#[test]
fn values_read_from_their_blocks_show_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("shown-values")?;
    let program = dir.join("program.fen");
    std::fs::write(&program, SHOWN_VALUES)?;
    let executable = dir.join("program");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    let pinned_outcome = pinned_outcome("shown_values")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(apart_from(&dir, outcome(&ran)), pinned_outcome);
    Ok(())
}

/// Every example builds through LLVM, prints exactly what it should and finishes without failing.
///
/// Each is run with `fennec run`, in the Fennec folder every test that runs the examples shares,
/// so one built already, by another test or an earlier run, is the program the store keeps,
/// launched again. Built in a folder of its own and copied out, each would be a new file, which
/// macOS holds at its first launch while it's assessed.
#[test]
fn the_examples_it_takes_print_what_they_should() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(examples)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "fen") && path.with_extension("out").exists() {
            paths.push(path);
        }
    }
    paths.sort();
    // What became of each: printed this, or failed, to build or to run, saying this.
    let outcomes = crate::executables::at_once(&paths, |_, path| {
        let ran = crate::executables::fennec_command()
            .args(["run", "--no-test", &path.to_string_lossy()])
            .output_before(FENNEC_DEADLINE)
            .map_err(|error| std::io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
        if !ran.status.success() {
            return Ok(Err(String::from_utf8_lossy(&ran.stderr).trim().to_owned()));
        }
        Ok(Ok(String::from_utf8_lossy(&ran.stdout).into_owned()))
    })?;
    let (mut failed, mut wrong, mut now_native) = (Vec::new(), Vec::new(), Vec::new());
    for (path, outcome) in paths.iter().zip(outcomes) {
        match outcome {
            Ok(_) if not_native_yet(path) => now_native.push(path),
            Err(_) if not_native_yet(path) => {}
            Err(why) => failed.push(format!("{}: {why}", path.display())),
            Ok(printed) => {
                // What it printed is shown, since a platform only CI runs on can't be asked.
                let should = std::fs::read_to_string(path.with_extension("out"))?;
                if printed != should {
                    wrong.push(format!("{}: printed {printed:?}, not {should:?}", path.display()));
                }
            }
        }
    }
    assert!(now_native.is_empty(), "these build natively now: take them off NOT_NATIVE_YET: {now_native:?}");
    assert!(wrong.is_empty(), "printed the wrong thing:\n{}", wrong.join("\n"));
    assert!(failed.is_empty(), "these didn't build through LLVM, or failed:\n{}", failed.join("\n"));
    Ok(())
}

/// `==` with a literal of up to eight bytes reads the length and one word: empty, eight
/// bytes, nine, a zero byte and two-byte characters all compare as pinned.
#[test]
fn strings_compare_with_short_literals_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "short_literals",
        r#"def main(stdout: Stdout):
    words = ["", "a", " ", "fox", "fennec ", "eightchr", "eightchrs", "é", "ab\x00", "ab"]
    for w in words:
        stdout.print(w == "", w == " ", w != "fox", "eightchr" == w, w == "é", w == "ab", w == "eightchrs")
    mut spaces = 0
    for c in "a b  c":
        if c == " ":
            spaces += 1
    stdout.print(spaces)
"#,
    )
}

/// An optional string is kept, copied and compared as itself every other way one goes: a
/// generator's slot and its items, a closure's capture, a task's capture, a list's item alone and
/// in a tuple, and `==` against `None` and against strings, for `None`, the empty string, a short
/// one and one in a block. Written under a lock that fails, as a list's item, appended, in a
/// tuple and as a field, each goes back. Only the field came back wrong before, and the rest are
/// pinned here so none is taken for one word again.
#[test]
fn an_optional_string_is_itself_every_way_its_kept_copied_and_compared() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds(
        "optional_string_every_way",
        include_str!("../fixtures/optional_string_every_way.fen"),
        OPTIONAL_STRING_EVERY_WAY,
    )
}

const OPTIONAL_STRING_EVERY_WAY: &str = r#"[None, None, None, None] True True True
["", "", "", ""] True True False
["short", "short", "short", "short"] True True False
["a text long enough for a block of its own", "a text long enough for a block of its own", "a text long enough for a block of its own", "a text long enough for a block of its own"] True True False
<(none)> True False
<> False True
<short> False False
<a text long enough for a block of its own> False False
["<(none)>", "<>", "<short>", "<a text long enough for a block of its own>"]
[None, "", "short", "a text long enough for a block of its own"] [(0, None), (1, ""), (2, "short"), (3, "a text long enough for a block of its own")] True True True True
kept a change: 0
"#;

/// A built program prints what it should and has none of the interpreter in it.
#[test]
fn a_built_program_prints_what_it_should() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("no-interpreter")?;
    let path = |file: &Path| file.display().to_string();
    let compile = |source: &Path, output: &Path| {
        crate::executables::fennec_command()
            .args(["build", &path(source), "-o", &path(output)])
            .env("FENNEC_HOME", &dir)
            .output_before(FENNEC_DEADLINE)
    };
    let plain = dir.join("plain.fen");
    std::fs::write(
        &plain,
        "\
struct Tag:
    name: str

    def str(self, ref out: StrWriter):
        out.write(\"<\" + self.name + \">\")

def main(stdout: Stdout, args: Args, process: Process):
    stdout.print([Tag(name=\"a\")], {\"key\": 1}, len(args))
    stdout.print(process.run(\"echo\", [\"hello\"]).expect(\"it runs\").stdout)
",
    )?;
    let executable = dir.join("plain");
    let built = compile(&plain, &executable)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "[<a>] {\"key\": 1} 0\nhello\n\n");
    // A Windows executable has no symbols to look through.
    if !cfg!(windows) {
        let symbols = Command::new("nm").arg(&executable).output_within()?;
        assert!(symbols.status.success(), "{}", String::from_utf8_lossy(&symbols.stderr));
        let symbols = String::from_utf8_lossy(&symbols.stdout);
        assert!(symbols.contains("fennec_clock_now") || symbols.contains("fennec_print_block"), "{symbols}");
        // The interpreter's constructor. Rust writes each name as its length and the name. A looser
        // match finds `Interp` in the name of a small closure the linker folded together with the
        // native code's own copy, in a release build.
        assert!(!symbols.contains("6Interp11with_output"), "the interpreter is linked");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A URL prints as it was written, and a host can't hold what would make it another host.
#[test]
fn a_url_prints_as_written_and_a_host_stays_a_host() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "url_strict",
        r#"from std import url

def main(stdout: Stdout):
    for text in ["mailto:a@b", "/a%2Fb", "/%ff", "http://x/a%20b", "file:///x", "https://me@example.com:8/a?b=1#c"]:
        found = url.parse(text) except error:
            stdout.print("refused", text, error.message())
            continue
        stdout.print(str(found) == text, str(found))
    for text in ["http://a@b@c/", "http://good.com%2f.evil.com/", "http://a%40b/"]:
        found = url.parse(text) except InvalidValue():
            stdout.print("refused")
            continue
        stdout.print("host", found.host)
"#,
    )?;
    assert_eq!(
        printed,
        "True mailto:a@b\nTrue /a%2Fb\nTrue /%ff\nTrue http://x/a%20b\nTrue file:///x\nTrue https://me@example.com:8/a?b=1#c\nrefused\nrefused\nrefused\n"
    );
    Ok(())
}

/// `text = text + piece` and `text = f"{text}..."` grow the text where it is, as `text += piece`
/// does, rather than copying it into a new one each time, which made building a text that way
/// quadratic. A copy kept first keeps what it had, and adding a text to itself doubles it.
#[test]
fn text_added_to_itself_grows_where_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("text_grown")?;
    std::fs::write(dir.join("text_grown.fen"), TEXT_GROWN)?;
    std::fs::write(dir.join("text_chained.fen"), TEXT_CHAINED)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "text_grown", how)?;
        assert_eq!(printed, TEXT_GROWN_PRINTS, "{how:?}");
        assert!(
            count(&counts, "allocations") < Some(200) && counts.ends_with(" live 0"),
            "{how:?}: {counts}"
        );
        // `route = route + "/" + part` grows by each piece in turn, unless a later piece reads the
        // text itself, which would then see it grown already.
        let (printed, _) = printed_and_counts(&dir, "text_chained", how)?;
        assert_eq!(printed, "GET /a!/1!/b!xGET /a!/1!/b! GET /a!/1!/b! ab-ab qq!\n", "{how:?}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const TEXT_GROWN_PRINTS: &str = r"4001 4000 ab! 4001 x0,1,2,3,4,5 ababab 64 a 0 1,000 2,000
";

/// A field's text grown by what a call makes, `self.text += str(value)`, grows where it is: the
/// call can't change the field, so the field is read after it, its only owner as it's added to.
/// It once read the field first, so the text was copied every time, quadratically. A call given
/// the field's holder by `ref`, or a method on it, still sees the field as it was before.
#[test]
fn a_field_grown_by_a_calls_text_grows_where_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("field_grown_by_call")?;
    std::fs::write(dir.join("field_grown_by_call.fen"), FIELD_GROWN_BY_CALL)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "field_grown_by_call", how)?;
        assert_eq!(printed, "7000\na? <5:1><6:2>\n", "{how:?}");
        assert!(
            count(&counts, "allocations") < Some(200) && counts.ends_with(" live 0"),
            "{how:?}: {counts}"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const FIELD_GROWN_BY_CALL: &str = r#"struct Writer:
    text = ""
    n = 0

    def int(ref self, value: int):
        self.text += str(value)

    def pair(ref self, a: int, b: int):
        self.text += "," + str(a) + str(b)

    def counted(ref self, value: int):
        self.n += 1
        self.text += self.label(value)

    def label(self, value: int) -> str:
        return f"<{value}:{self.n}>"

def bump(ref writer: Writer) -> str:
    writer.text += "!"
    return "?"

def main(stdout: Stdout):
    mut out = Writer()
    for i in range(4000):
        out.int(i % 10)
    for i in range(1000):
        out.pair(i % 3, i % 7)
    stdout.print(len(out.text))
    mut other = Writer()
    other.text = "a"
    other.text += bump(ref other)
    mut third = Writer()
    third.counted(5)
    third.counted(6)
    stdout.print(other.text, third.text)
    return
"#;

const TEXT_CHAINED: &str = r#"def main(stdout: Stdout):
    mut route = "GET "
    for part in ["a", "1", "b"]:
        route = route + "/" + part + "!"
    kept = route
    route = route + "x" + route
    mut n = 0
    mut text = "ab"
    text = f"{text}-{text}"
    mut other = "q"
    other = other + f"{other}!"
    stdout.print(route, kept, text, other)
    return
"#;

const TEXT_GROWN: &str = r#"def main(stdout: Stdout):
    mut text = ""
    for n in range(2000):
        text = text + "ab"
    mut formatted = "x"
    for n in range(2000):
        formatted = f"{formatted}{n % 10},"
    kept = text
    text = text + "!"
    mut doubled = "ab"
    for _ in range(5):
        doubled = doubled + doubled
    mut spaced = "a"
    for n in range(3):
        spaced = f"{spaced} {n * 1000:,}"
    stdout.print(
        len(text),
        len(kept),
        text[-3:],
        len(formatted),
        formatted[0:12],
        doubled[0:6],
        len(doubled),
        spaced,
    )
    return
"#;

/// `a + b` gives a text equal to the same text made any other way, at every length either side of
/// what a header holds: 22, 23, 24 and 25 bytes, empty either side, and characters of two and
/// three bytes where 23 bytes end. Each joined text is compared with the same text from a list,
/// is a dict's key found by that text, and says its length in characters. The texts come out of
/// lists, so each join is made where it runs, and every block is freed after, with none left.
#[test]
fn a_join_at_every_length_past_a_header_equals_the_same_text_made_another_way() -> std::io::Result<()> {
    use std::fmt::Write as _;
    if !ready() {
        return Ok(());
    }
    let (e11, d7) = ("é".repeat(11), "日".repeat(7));
    let rows: Vec<(String, String)> = vec![
        (String::new(), String::new()),
        (String::new(), "x".to_owned()),
        ("a".repeat(11), "b".repeat(11)),
        ("a".repeat(11), "b".repeat(12)),
        ("a".repeat(12), "b".repeat(12)),
        ("a".repeat(12), "b".repeat(13)),
        (String::new(), "c".repeat(24)),
        ("d".repeat(24), String::new()),
        (e11.clone(), "a".to_owned()),
        ("é".repeat(6), "é".repeat(6)),
        (d7.clone(), "é".to_owned()),
        (d7.clone(), "日".to_owned()),
        (format!("{d7}é"), "日".to_owned()),
        ("a\"b{c}".to_owned(), "\\".repeat(20)),
        ("x".repeat(40), "y".repeat(40)),
    ];
    let lefts: Vec<String> = rows.iter().map(|(left, _)| fennec_literal(left)).collect();
    let rights: Vec<String> = rows.iter().map(|(_, right)| fennec_literal(right)).collect();
    let wanted: Vec<String> =
        rows.iter().map(|(left, right)| fennec_literal(&format!("{left}{right}"))).collect();
    let source = format!(
        r#"def main(stdout: Stdout):
    lefts = [{}]
    rights = [{}]
    wanted = [{}]
    mut seen = dict[str, int]()
    for at in range(len(lefts)):
        joined = lefts[at] + rights[at]
        seen[joined] = at
        same = "same" if joined == wanted[at] else "differs"
        stdout.print(f"{{len(joined)}} {{same}} {{joined}}")
    for text in wanted:
        stdout.print(seen.get(text) else -1)
    return
"#,
        lefts.join(", "),
        rights.join(", "),
        wanted.join(", ")
    );
    let mut expected = String::new();
    let mut last = std::collections::HashMap::new();
    for (at, (left, right)) in rows.iter().enumerate() {
        let joined = format!("{left}{right}");
        let _ = writeln!(expected, "{} same {joined}", joined.chars().count());
        last.insert(joined, at);
    }
    for (left, right) in &rows {
        let found = last.get(&format!("{left}{right}")).copied().unwrap_or(usize::MAX);
        let _ = writeln!(expected, "{found}");
    }
    let dir = folder("joins_past_a_header")?;
    let program = dir.join("joins_past_a_header.fen");
    std::fs::write(&program, &source)?;
    prints_with_nothing_left(&dir, &program, &expected, &["1"])
}

/// Short text is put together in registers: a number's text, a slice, two joined, and an f-string's
/// pieces put on the end of a longer text in one step. Each is right at every length up to a
/// header's 23 bytes and past it, for text that's ASCII and text that isn't, and for numbers
/// either side of each power of ten and at both ends of an int.
#[test]
fn short_text_is_right_at_every_length_every_way_its_made() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too("short_text", SHORT_TEXT, SHORT_TEXT_PRINTS)
}

const SHORT_TEXT_PRINTS: &str = r#"[0, 9223372036854775807, -9223372036854775808, 0, 0, 1] -9223372036854775808
0
0 0 0
0 0
718 "":-5,é0→…"a":1234562,aaé1→a…"naïve":2469129,naïvenaïveé2→naïve…"exactly eight":3703696,exactly eightexactly eighté3→exactly eight…"日本語テキスト":4938263,日本語テキスト日本語テキストé4→日本語テキスト…"abcdefghijklmnopqrstuv":6172830,abcdefghijklmnopqrstuvabcdefghijklmnopqrstuvé5→abcdefghijklmnopqrstuv…"abcdefghijklmnopqrstuvw":7407397,abcdefghijklmnopqrstuvwabcdefghijklmnopqrstuvwé6→abcdefghijklmnopqrstuvw…"abcdefghijklmnopqrstuvwx":8641964,abcdefghijklmnopqrstuvwxabcdefghijklmnopqrstuvwxé7→abcdefghijklmnopqrstuvwx…"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ":9876531,abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZé8→abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ…
"#;

const SHORT_TEXT: &str = r#"## Every way short text is put together in registers: numbers, slices, joins, and pieces added on.

def spelled(text: str, start: int, end: int) -> str:
    return "".join([text[at] for at in range(start, end)])

def numbers() -> list[int]:
    mut found = [0, 9223372036854775807, -9223372036854775807 - 1]
    mut power = 1
    for _ in range(18):
        for near in [power - 1, power, power + 1, power * 7 + 3]:
            found.append(near)
            found.append(-near)
        power *= 10
    return found

def numbers_wrong() -> int:
    mut wrong = 0
    for number in numbers():
        mut digits = ""
        mut left = number
        while left != 0:
            digit = left % 10 if left > 0 else (10 - left % 10) % 10
            digits = "0123456789"[digit] + digits
            left = (left - digit) // 10 if left > 0 else (left + digit) // 10
        if number == 0:
            digits = "0"
        if number < 0:
            digits = "-" + digits
        if (
            str(number) != digits
            or f"<{number}>" != "<" + digits + ">"
            or len(str(number)) != len(digits)
        ):
            wrong += 1
    return wrong

def slices_wrong(text: str) -> int:
    mut wrong = 0
    for start in range(len(text) + 1):
        for end in range(start, len(text) + 1):
            part = text[start:end]
            if part != spelled(text, start, end) or len(part) != end - start:
                wrong += 1
    return wrong

def joins_wrong(text: str) -> int:
    mut wrong = 0
    for start in range(26):
        for end in range(start, start + 26):
            joined = text[:start] + text[start:end]
            if joined != spelled(text, start=0, end=end) or len(joined) != end:
                wrong += 1
    return wrong

def added(names: list[str], ref out: list[str]):
    for at, name in enumerate(names):
        out.append(f"\"{name}\":{at * 1234567 - 5},")
        out.append(f"{name}{name}")
        out.append(f"é{at}→{name}…")

def main(stdout: Stdout):
    stdout.print(numbers()[:6], str(-9223372036854775807 - 1))
    stdout.print(numbers_wrong())
    ascii = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
    stdout.print(
        slices_wrong(ascii),
        slices_wrong(ascii[:20]),
        slices_wrong("aé→😀bcdefghijklmnopqréstuvwxyz"),
    )
    stdout.print(joins_wrong(ascii), joins_wrong("ñ" + ascii))
    mut out = []
    names = ["", "a", "naïve", "exactly eight", "日本語テキスト"]
    added(names + [ascii[:22], ascii[:23], ascii[:24], ascii], ref out)
    whole = "".join(out)
    stdout.print(len(whole), whole)
"#;

/// `text += piece` with a piece held in its header and no room left in the text's block makes
/// the joined text natively, in a block with room to double, letting the old text go, as the
/// runtime grows one: the piece used to be boxed into a block of its own to hand to the runtime,
/// and let go of again. A copy kept first keeps what it had, and adding a text to itself doubles.
#[test]
fn text_grown_past_its_room_takes_no_box() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("text_grown_past_room")?;
    std::fs::write(dir.join("text_grown_past_room.fen"), TEXT_GROWN_PAST_ROOM)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "text_grown_past_room", how)?;
        assert_eq!(printed, TEXT_GROWN_PAST_ROOM_PRINT, "{how:?}");
        assert!(count(&counts, "allocations") < Some(30) && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const TEXT_GROWN_PAST_ROOM_PRINT: &str = r"132 130 é日本 né HTTP/1.1
445 7é8é9é -1
64 !!si
";

const TEXT_GROWN_PAST_ROOM: &str = r#"def main(stdout: Stdout):
    long_one = "a string long enough to be held in a block of its own"
    mut out = f"HTTP/1.1 {200} OK and some more words\r\n"
    out += "Content-Type: x\r\n"
    out += f"Content-Length: {len(long_one)}\r\n\r\n"
    out += long_one
    out += "é"
    kept = out
    out += "日本"
    stdout.print(len(out), len(kept), out[-3:], kept[-2:], out[0:8])
    mut built = "start of a text that does not fit in a header"
    for n in range(200):
        built += f"{n % 10}é"
    stdout.print(len(built), built[-6:], built.find("9é9") else -1)
    mut same = "sixteen chars!!!sixteen chars!!!"
    same += same
    stdout.print(len(same), same[30:34])
    return
"#;

/// `upper`, `lower`, `replace`, `find` and `split`, which run the runtime's own code.
#[test]
fn string_methods_the_runtime_runs_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "string_methods",
        r#"def main(stdout: Stdout):
    words = ["Hello", "wörld", "", "MiXeD 123"]
    for w in words:
        stdout.print(w.upper(), w.lower(), w.replace("l", "L"), w.find("l"), w.find(""))
    stdout.print("a b  c".split(), "a,b,,c".split(","), "".split(), "xyx".split("y"))
"#,
    )
}

/// `startswith` and `endswith` compare a text's bytes with its part's where both are, inline or
/// in a block: with an empty part, a part as long as the text or longer, and characters of two
/// bytes either side of where they'd meet.
#[test]
fn a_texts_start_and_end_are_compared_where_they_are() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "text_affixes",
        r#"def main(stdout: Stdout):
    texts = ["", "a", "abc", "café", "été long enough to need a block of its own", "a text that's long enough to be held in a block"]
    parts = ["", "a", "c", "abc", "abcd", "é", "été", "own", "block", "café", "a text that's long enough to be held in a block", "x"]
    for text in texts:
        mut said = list[str]()
        for part in parts:
            starts = "1" if text.startswith(part) else "0"
            ends = "1" if text.endswith(part) else "0"
            said.append(starts + ends)
        stdout.print(" ".join(said))
    return
"#,
        "11 00 00 00 00 00 00 00 00 00 00 00\n11 11 00 00 00 00 00 00 00 00 00 00\n11 10 01 11 00 00 00 00 00 00 00 00\n11 00 10 00 00 01 00 00 00 11 00 00\n11 00 00 00 00 10 10 01 00 00 00 00\n11 10 00 00 00 00 00 00 01 00 11 00\n",
    )
}

/// `find` hands the runtime its text and part as their headers, inline or in a block, and gives
/// back where the part starts in characters: an empty part, two-byte characters before it, the
/// whole text, and a part that isn't there.
#[test]
fn a_find_reads_its_text_and_part_however_they_are_held() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "find_headers",
        r#"def main(stdout: Stdout):
    texts = ["", "a: b", "café: au lait", "a header line long enough for a block: its value", "été, then a long tail past twenty-three bytes: été"]
    parts = ["", ": ", "a", "é", "été", "its value", "a header line long enough for a block: its value", "absent"]
    for text in texts:
        mut said = list[str]()
        for part in parts:
            at = text.find(part) else -1
            said.append(str(at))
        stdout.print(" ".join(said))
    return
"#,
        "0 -1 -1 -1 -1 -1 -1 -1\n0 1 0 -1 -1 -1 -1 -1\n0 4 1 3 -1 -1 -1 -1\n0 37 0 -1 -1 39 0 -1\n0 45 10 0 0 -1 -1 -1\n",
    )
}

/// A recursive enum holding strings, inline and in blocks of their own, is made and freed by
/// generated code, which lets go of each string as its block goes: built and dropped over and
/// over, read along the way, in a dev build and with `--release`.
#[test]
fn native_blocks_hold_strings() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for how in [&[][..], &["--release"][..]] {
        let (out, err, code) = both_built_unpinned("native_strings", NAMED_TREES, how)?;
        assert_eq!((out.as_str(), code), ("118916 273\n", Some(0)), "{how:?}: {err}");
    }
    Ok(())
}

const NAMED_TREES: &str = r#"enum Named:
    Leaf(name: str)
    Pair(left: Named, right: Named, label: str)
    Empty

def build(depth: int, tag: int) -> Named:
    if depth == 0:
        if tag % 3 == 0: return .Empty
        return .Leaf(name=f"leaf number {tag} with a name long enough for a block")
    return .Pair(left=build(depth - 1, tag=tag * 2), right=build(depth - 1, tag=tag * 2 + 1), label=f"p{tag}")

def size(tree: Named) -> int:
    match tree:
        case .Leaf(name):
            return len(name)
        case .Pair(left, right, label):
            return size(left) + size(right) + len(label)
        case .Empty:
            return 1

def main(stdout: Stdout):
    total = sum(size(build(10, tag=n)) for n in range(3))
    kept = build(3, tag=7)
    stdout.print(total, size(kept))
"#;

/// A template string builds natively and runs as pinned: its text, its values of a
/// union, each value's expression and format spec, a `LiteralStr` picked by a conditional and
/// joined with `+`, and a template with no values.
#[test]
fn template_strings_build_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("templates", TEMPLATES)
}

const TEMPLATES: &str = r#"type SqlValue = int | str

def placeholders(query: Template[SqlValue]) -> str:
    mut sent = ""
    for at, text in enumerate(query.strings):
        sent += text
        if at < len(query.values):
            value = query.values[at]
            if value is int:
                sent += f"<int {value}>"
            else:
                sent += f"<str {value}>"
    return sent

def order(up: bool) -> LiteralStr:
    return "asc" if up else "desc"

def main(stdout: Stdout):
    name = "ash"
    least = 10
    stdout.print(placeholders(t"select {name} where score > {least} order by score"))
    stdout.print(placeholders(t"no values"), placeholders(t"{least}{name}"))
    column: LiteralStr = "score " + order(False)
    stdout.print(column)
    shown: Template[SqlValue] = t"{name:>5} and {least}"
    for part in shown.interpolations():
        stdout.print(part.expression, part.format_spec)
"#;

/// A name narrowed to `None`, like `x` after `x = None`, prints and formats as `None`. LLVM
/// refused it once (#572).
#[test]
fn a_name_narrowed_to_none_prints_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "narrowed_none",
        r#"def main(stdout: Stdout):
    mut x: int? = 5
    stdout.print(x)
    x = None
    stdout.print(x)
    stdout.print(f"[{x}]", str(x), x is None)
    mut s: str? = "kit"
    s = None
    stdout.print(s, f"{s}")
"#,
    )
}

/// `==` and `!=` on an optional string, against a string, another optional string or `None`:
/// short and long strings, and `None`, whose header is all zero, on either side.
#[test]
fn optional_strings_compare_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "optional_strings_compare",
        r#"def first(words: list[str]) -> str?:
    if len(words) > 0:
        return words[0]
    return None

def main(stdout: Stdout):
    long = "a string long enough that it has a block of its own"
    short = first(["kit"])
    missing = first([])
    held = first([long])
    stdout.print(short == "kit", short != "kit", short == "vex", short == "")
    stdout.print(missing == "kit", missing != "kit", missing == "", missing == None, short == None)
    stdout.print(held == long, held == "a string long enough", held == short, missing == missing)
    stdout.print(short == first(["kit"]), short != missing, "kit" == short, "" == missing)
"#,
    )
}

/// Texts for `float.parse`, each with the number it reads as, written as a program writes it:
/// `inf`, `-inf` and `nan` for those, and nothing for text that isn't a float.
fn float_rows() -> Vec<(String, Option<String>)> {
    let padded = format!("{}2.5", " ".repeat(30));
    let padded_long = format!("{}2.5{}", " ".repeat(50), " ".repeat(5));
    let (inline_23, block_24) = (format!("1.{}", "0".repeat(21)), format!("1.{}", "0".repeat(22)));
    let digits_long = format!("0.{}5", "0".repeat(45));
    let floats = [
        ("1.5", "1.5"),
        (".5", "0.5"),
        ("5.", "5.0"),
        ("-2e3", "-2000.0"),
        (" 1.5 ", "1.5"),
        ("\t42\n", "42.0"),
        ("+7", "7.0"),
        ("0", "0.0"),
        ("-0", "-0.0"),
        ("1234.56", "1234.56"),
        ("000001.250", "1.25"),
        ("1E3", "1000.0"),
        (padded.as_str(), "2.5"),
        (padded_long.as_str(), "2.5"),
        (inline_23.as_str(), "1.0"),
        (block_24.as_str(), "1.0"),
        (digits_long.as_str(), digits_long.as_str()),
        ("1.5\u{a0}", "1.5"),
        ("\u{3000}8.25", "8.25"),
        ("inf", "inf"),
        ("-inf", "-inf"),
        ("Infinity", "inf"),
        ("1e400", "inf"),
        ("-1e400", "-inf"),
        ("nan", "nan"),
        ("NaN", "nan"),
    ];
    let others = [
        "",
        " ",
        "abc",
        "1.5x",
        "x1.5",
        "1,5",
        "1 5",
        "--1",
        "1e",
        ".",
        "\u{663}.\u{665}",
        "0x10",
        "a text that isn't a float and is long enough to be past forty bytes",
    ];
    let floats = floats.iter().map(|(text, wanted)| ((*text).to_owned(), Some((*wanted).to_owned())));
    floats.chain(others.iter().map(|text| ((*text).to_owned(), None))).collect()
}

/// What the program over `float_rows` prints: `same` for each float, and for other text the
/// message it fails with. Each row is checked against what Rust reads, so the table can't drift
/// from it.
fn floats_printed(rows: &[(String, Option<String>)]) -> String {
    use std::fmt::Write as _;
    let mut printed = String::new();
    for (text, wanted) in rows {
        let read = text.trim().parse::<f64>().ok();
        let same = match (wanted.as_deref(), read) {
            (None, None) => true,
            (Some("nan"), Some(read)) => read.is_nan(),
            (Some(wanted), Some(read)) => {
                wanted.parse::<f64>().is_ok_and(|wanted| wanted.total_cmp(&read).is_eq())
            }
            _ => false,
        };
        assert!(same, "{text:?} reads as {read:?} in Rust, and the table says {wanted:?}");
        let count = text.chars().count();
        if wanted.is_some() {
            printed.push_str("same\n");
        } else if count <= 40 {
            let _ = writeln!(printed, "{text:?} isn't a float");
        } else {
            let start: String = text.chars().take(20).collect();
            let _ = writeln!(printed, "\"{}…\" ({count} characters) isn't a float", start.escape_debug());
        }
    }
    printed
}

/// A program that reads each of `float_rows` with `float.parse` and compares it with the same
/// number written in the program, which the compiler reads.
fn floats_program(rows: &[(String, Option<String>)]) -> String {
    let texts: Vec<String> = rows.iter().map(|(text, _)| fennec_literal(text)).collect();
    let kinds: Vec<String> = rows
        .iter()
        .map(|(_, wanted)| match wanted.as_deref() {
            Some(special @ ("inf" | "-inf" | "nan")) => format!("\"{special}\""),
            Some(_) => "\"number\"".to_owned(),
            None => "\"none\"".to_owned(),
        })
        .collect();
    let numbers: Vec<&str> = rows
        .iter()
        .map(|(_, wanted)| match wanted.as_deref() {
            Some("inf" | "-inf" | "nan") | None => "0.0",
            Some(number) => number,
        })
        .collect();
    format!(
        r#"def same(read: float, kind: str, wanted: float) -> bool:
    if kind == "nan":
        return read.is_nan()
    if kind == "inf":
        return read > 1.0e308
    if kind == "-inf":
        return read < -1.0e308
    return kind == "number" and read == wanted

def main(stdout: Stdout):
    texts = [{}]
    kinds = [{}]
    wanted = [{}]
    for at in range(len(texts)):
        read = float.parse(texts[at]) except error:
            stdout.print(error.message())
            continue
        stdout.print("same" if same(read, kind=kinds[at], wanted=wanted[at]) else f"differs: {{read}}")
    return
"#,
        texts.join(", "),
        kinds.join(", "),
        numbers.join(", ")
    )
}

/// `float.parse` reads what Rust's `str::parse::<f64>` reads from the trimmed text, and fails on
/// what it fails on, saying what it was given: with and without a sign, a point and an exponent,
/// space around it of ASCII and beyond, `inf` and `nan` however they're cased, a number too big to
/// hold, text held inline at 23 bytes and in a block at 24, text past the 40 bytes read in place,
/// and what isn't a float at all, digits that aren't ASCII among it. Each float read is compared
/// with the same number written in the program, which the compiler reads. The text is read where
/// it is, by its header, and only text that isn't a float is made a block, for its message, so
/// no block is left after.
#[test]
fn a_float_read_from_text_is_what_rust_reads_at_every_edge() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let rows = float_rows();
    let dir = folder("floats_read")?;
    let program = dir.join("floats_read.fen");
    std::fs::write(&program, floats_program(&rows))?;
    prints_with_nothing_left(&dir, &program, &floats_printed(&rows), &["1"])
}

/// A type with a `def str` of its own writes its own text in an array and in a union too. In an
/// array, where nothing else printed one, a `Duration` was written as its fields.
#[test]
fn an_arrays_items_write_their_own_text() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "an_arrays_items_write_their_own_text",
        r#"from std.time import Duration

struct Laps:
    times: array[Duration, 2]

struct Stop:
    after: int | Duration

def main(stdout: Stdout):
    times: array[Duration, 2] = [300ms, 1200ms]
    maybe: array[Duration?, 2] = [3s, None]
    stdout.print(times, [times], maybe, f"{times}", Laps(times=times), Stop(after=2s))
"#,
        r"[300ms, 1.2s] [[300ms, 1.2s]] [3s, None] [300ms, 1.2s] Laps(times=[300ms, 1.2s]) Stop(after=2s)
",
    )
}

/// A dict's and a set's values write their own text however many there are. The runtime read them
/// from a copy of the entries it had let go of by the time their `def str` ran: from nine numbers
/// on, printing a dict showed whatever was there by then, and one of strings could stop the program.
#[test]
fn a_dict_of_any_size_writes_its_values_own_text() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "a_dict_of_any_size_writes_its_values_own_text",
        OWN_TEXTS_IN_DICTS,
        "wrong 0
Holds(one=None, two=None, named={1: name b}) [None] [None] {1: [None]} {2: [None]}
Holds(one=None, two=R, named={1: name b}) [None] [R] {1: [None]} {2: [R]}
Holds(one=name a, two=None, named={1: name b}) [name a] [None] {1: [name a]} {2: [None]}
Holds(one=name a, two=R, named={1: name b}) [name a] [R] {1: [name a]} {2: [R]}
",
    )
}

const OWN_TEXTS_IN_DICTS: &str = r#"struct Own:
    n: int

    def str(self, ref out: StrWriter):
        out.write(f"own {self.n}")

struct Name:
    text: str

    def str(self, ref out: StrWriter):
        out.write(f"name {self.text}")

enum Side:
    Left
    Right

    def str(self, ref out: StrWriter):
        out.write("L" if self == .Left else "R")

struct Holds:
    one: Name?
    two: Side?
    named: dict[int, Name]

def joined(parts: list[str]) -> str:
    return "{" + ", ".join(parts) + "}"

def main(stdout: Stdout):
    mut bad = 0
    for size in range(1, 150):
        mut owns: dict[str, Own] = {}
        mut names: dict[int, Name] = {}
        mut sides: dict[int, Side] = {}
        mut keys: dict[Name, int] = {}
        mut held: set[Own] = set()
        mut wants: list[list[str]] = [[], [], [], [], []]
        for n in range(size + 1):
            owns[f"k{n}"] = Own(n)
            names[n] = Name(f"n{n}")
            sides[n] = Side.Left if n % 2 == 0 else Side.Right
            keys[Name(f"n{n}")] = n
            held.add(Own(n))
            if n != 1:
                wants[0].append(f"\"k{n}\": own {n}")
                wants[1].append(f"{n}: name n{n}")
                side = "L" if n % 2 == 0 else "R"
                wants[2].append(f"{n}: {side}")
                wants[3].append(f"name n{n}: {n}")
                wants[4].append(f"own {n}")
        _ = owns.pop("k1")
        _ = names.pop(1)
        _ = sides.pop(1)
        _ = keys.pop(Name("n1"))
        held.discard(Own(1))
        got = [f"{owns}", f"{names}", f"{sides}", f"{keys}", f"{held}"]
        for at in range(5):
            if got[at] != joined(wants[at]):
                bad += 1
    stdout.print("wrong", bad)
    for name in [None, Name("a")]:
        for side in [None, Side.Right]:
            stdout.print(Holds(name, side, {1: Name("b")}), [name], [side], {1: [name]}, {2: [side]})
"#;

/// A type's own `def str` that crashes, run for a value inside another, stops what it's in as any
/// crash does: in an f-string, one added to a text, `str`, `repr` and `expect`'s words, for a list,
/// a tuple, a dict and a type that links to itself. Nothing looked, so a text with a piece missing
/// went on being used, or in a development build the runtime stopped the program as a bug of its
/// own. In a task, what was made before the crash is let go of.
#[test]
fn a_crash_in_a_def_str_run_for_what_holds_it_is_a_crash() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let wanted = "list: the task crashed\n\
        tuple: the task crashed\n\
        dict: the task crashed\n\
        chain: the task crashed\n\
        str: the task crashed\n\
        repr: the task crashed\n\
        added: the task crashed\n\
        expected: the task crashed\n\
        [1/3 of a cake cut in 4 parts] 3 [1/4 of a cake cut in 3 parts]\n\
        (1/3 of a cake cut in 4 parts, 1) (1/4 of a cake cut in 3 parts, 1)\n\
        {\"a\": 1/3 of a cake cut in 4 parts} [{1/4 of a cake cut in 3 parts: 1}]\n\
        Node(held=1/3 of a cake cut in 4 parts, next=None) Node(held=1/3 of a cake cut in 4 parts, next=Node(held=1/4 of a cake cut in 3 parts, next=None))\n\
        [1/3 of a cake cut in 4 parts, 1/4 of a cake cut in 3 parts, 1/4 of a cake cut in 3 parts]\n\
        [1/4 of a cake cut in 3 parts]\n\
        so far, in a text long enough for a block of its own, [1/3 of a cake cut in 4 parts] and [1/4 of a cake cut in 3 parts]\n\
        3\n";
    prints_holding_nothing("crash_in_a_str", CRASH_IN_A_STR, wanted)
}

const CRASH_IN_A_STR: &str = r#"from std.concurrent import Crashed

struct Share:
    parts: int

    def str(self, ref out: StrWriter):
        out.write(f"1/{12 // self.parts} of a cake cut in {self.parts} parts")

struct Node:
    held: Share
    next: Node?

error Uneven:
    shares: list[Share]

def refuse(share: Share) -> int fails Uneven:
    if share.parts < 3:
        fail Uneven([share])
    return share.parts

def shown(out: shared list[str], way: str, parts: int):
    share = Share(parts)
    good = Share(4)
    mut text = "so far, in a text long enough for a block of its own, "
    by_name = {"a": good}
    if way == "list":
        text = f"{[good]} {parts} {[share]}"
    elif way == "tuple":
        text = f"{(good, 1)} {(share, 1)}"
    elif way == "dict":
        text = f"{by_name} {[{share: 1}]}"
    elif way == "chain":
        text = f"{Node(good, None)} {Node(good, Node(share, None))}"
    elif way == "str":
        text = str([good, share, share])
    elif way == "repr":
        text = repr([share])
    elif way == "added":
        text += f"{[good]} and {[share]}"
    elif way == "expected":
        text = str(refuse(share).expect(f"{[good]} has parts"))
    lock out as ref held:
        held.append(text)

def tried(out: shared list[str], way: str, parts: int) fails Crashed:
    with launch(() => shown(out, way, parts))?:
        pass

def main(stdout: Stdout):
    shared out = list[str]()
    for way in ["list", "tuple", "dict", "chain", "str", "repr", "added", "expected"]:
        tried(out, way, 3) except Crashed():
            stdout.print("never")
        tried(out, way, 0) except why:
            stdout.print(f"{way}: {why.message()}")
    lock out as held:
        for text in held:
            stdout.print(text)
"#;

/// Printing a list whose item's `def str` crashes prints nothing of it, where it wrote `[]`.
#[test]
fn a_print_whose_def_str_crashes_prints_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "struct Share:\n    parts: int\n\n    def str(self, ref out: StrWriter):\n        out.write(str(12 // self.parts))\n\ndef main(stdout: Stdout):\n    stdout.print([Share(3)], (Share(2), 1))\n    stdout.print([Share(0)])\n";
    let dir = folder("print_crashes")?;
    let program = dir.join("print_crashes.fen");
    std::fs::write(&program, source)?;
    let ran = fennec(&["run", &program.to_string_lossy()], &dir)?;
    let err = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "[4] (6, 1)\n", "{err}");
    assert!(err.contains("error: division by zero") && err.contains("print_crashes.fen:5:23"), "{err}");
    std::fs::remove_dir_all(&dir)
}

/// Texts built up a piece at a time: from short pieces and from long ones, by a text added to
/// itself, and by f-strings, with letters that aren't ASCII among them.
const BUILT_UP: &str = r#"def pieces(piece: str, times: int) -> str:
    mut text = ""
    for _ in range(times):
        text += piece
    return text

def written(times: int) -> str:
    mut text = "no "
    for at in range(times):
        text += f"{at} of {times}, é, "
    return text

def main(stdout: Stdout):
    stdout.print(pieces("0123456789", 7))
    long = pieces("a piece of thirty-five bytes, with é", 3)
    mut twice = long
    twice += twice
    stdout.print(len(long), long, twice == long + long, len(twice))
    stdout.print(written(3), len(written(12)))
"#;

/// A text built up a piece at a time is right however long its pieces are, and moves only as it
/// doubles: once it's past the 23 bytes held in place its block has room for as much again, so ten
/// pieces of ten bytes take two blocks, made at 30 bytes and at 70.
#[test]
fn a_text_built_up_moves_only_as_it_doubles() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let digits = "0123456789".repeat(7);
    let long = "a piece of thirty-five bytes, with é".repeat(3);
    assert_eq!(
        printed_by("built_up", BUILT_UP)?,
        format!("{digits}\n108 {long} True 216\nno 0 of 3, é, 1 of 3, é, 2 of 3, é,  149\n")
    );
    assert!(counts_of("built_up_counts", BUILT_UP)?.ends_with(" live 0"));
    let blocks = |adding: &str, times: usize| -> std::io::Result<u64> {
        let source = format!(
            "def built(times: int) -> int:\n    mut text = \"\"\n    for at in range(times):\n        text += {adding}\n    return len(text)\n\ndef main(stdout: Stdout):\n    stdout.print(built({times}))\n"
        );
        let counts = counts_of(&format!("built_up_{times}"), &source)?;
        Ok(count(&counts, "allocations").unwrap_or_else(|| panic!("{counts}")))
    };
    for adding in ["\"0123456789\"", "f\"{at} 3456789\""] {
        let held = blocks(adding, 2)?;
        assert_eq!(blocks(adding, 3)?, held + 1, "{adding}: past what's held in place");
        assert_eq!(blocks(adding, 6)?, held + 1, "{adding}: with room for as much again");
        assert_eq!(blocks(adding, 10)?, held + 2, "{adding}: twice over");
    }
    Ok(())
}

/// `count`, `rfind` and `string.wrap` take time in proportion to the text. Each copied what was
/// left of it after every part found, or line cut, so a text of a few megabytes took hours.
#[test]
fn counting_and_wrapping_a_long_text_takes_time_in_proportion_to_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "long_text_counted",
        r#"from std import string

def main(stdout: Stdout):
    long = "a" * 3_000_000
    stdout.print(long.count("a"), long.count("aa"), long.rfind("a"), long.rfind("b"))
    lines = string.wrap("é" * 1_000_000, 10)
    stdout.print(len(lines), lines[0], len(lines[-1]))
    stdout.print("aaa".count("aa"), "aaa".rfind("aa"), "été".count("é"), "été".rfind("é"), "日本".rfind(""))
    stdout.print(string.wrap("ab cdefghi j", 3), string.wrap("abcdef", 3))
"#,
    )?;
    assert_eq!(
        printed,
        "3000000 1500000 2999999 None\n100000 éééééééééé 10\n1 1 2 2 2\n\
         [\"ab\", \"cde\", \"fgh\", \"i j\"] [\"abc\", \"def\"]\n"
    );
    Ok(())
}

/// `join` puts short texts in several at a time, and `list(text)` makes each character from its
/// bytes: any lengths, separators and characters give what `+` and `text[at]` do, counted right.
#[test]
fn joining_and_listing_characters_agree_with_adding_and_indexing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def added(parts: list[str], between: str) -> str:
    mut text = ""
    for at, part in enumerate(parts):
        if at > 0: text += between
        text += part
    return text

def main(stdout: Stdout):
    pieces = ["", "a", "é", "seven..", "eight...", "nine chars", "日本", "🦊", "sixteen letters.", "x" * 22, "x" * 23, "x" * 24, "long é " * 9]
    betweens = ["", ",", ", ", "é", "8 bytes.", "nine bytes", "y" * 23, "z" * 41]
    mut wrong = 0
    for between in betweens:
        for first in range(len(pieces)):
            for count in range(6):
                parts = [pieces[(first + n * 5) % len(pieces)] for n in range(count)]
                (joined, by_hand) = (between.join(parts), added(parts, between))
                if joined != by_hand or len(joined) != len(by_hand): wrong += 1
                if joined.upper().lower() != by_hand or joined.replace("e", "e") != by_hand: wrong += 1
                chars = list(joined)
                if len(chars) != len(joined) or "".join(chars) != joined: wrong += 1
                if any(c != joined[at] for at, c in enumerate(chars)): wrong += 1
                if "".join(list(reversed(chars))) != "".join([c for c in reversed(joined)]): wrong += 1
                if set(joined) != set(chars) or sorted(joined) != sorted(chars): wrong += 1
    stdout.print(wrong)
    stdout.print(list("héy"), sorted("cab"), list(enumerate("é1")), len(set("aéaé")))
    stdout.print("aéa".replace("é", "--"), "straße".upper(), "x".join(["y"]), "".join(["", "q", ""]))
"#;
    let printed = printed_by("joined_and_listed", source)?;
    assert_eq!(
        printed,
        "0\n[\"h\", \"é\", \"y\"] [\"a\", \"b\", \"c\"] [(0, \"é\"), (1, \"1\")] 2\na--a STRASSE y q\n"
    );
    Ok(())
}

/// A format makes what its parts do one at a time: the number's text, then `ljust`, `rjust` or
/// `center` of it, for every kind of number and text, short enough for a header or not, in an
/// f-string of its own and on the end of a text; and each lets go of what it made.
#[test]
fn a_format_is_its_number_filled_out() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def differs(made: list[str], shown: str) -> int:
    fills = [shown.ljust(12), shown.rjust(12), shown.center(12, fill="*"), shown.rjust(30), shown.ljust(26, fill="é")]
    if made == fills: return 0
    return 1

def main(stdout: Stdout):
    mut wrong = 0
    for n in [0, 7, -42, 1234, -987_654, 9_223_372_036_854_775_807]:
        wrong += differs([f"{n:<12}", f"{n:12}", f"{n:*^12}", f"{n:>30}", f"{n:é<26}"], str(n))
        wrong += differs([f"{n:<12,}", f"{n:12,d}", f"{n:*^12,}", f"{n:>30,}", f"{n:é<26,}"], f"{n:,}")
        x = float(n) / 8.0
        wrong += differs([f"{x:<12}", f"{x:12}", f"{x:*^12}", f"{x:>30}", f"{x:é<26}"], str(x))
        wrong += differs([f"{x:<12.2f}", f"{x:12.2f}", f"{x:*^12.2f}", f"{x:>30.2f}", f"{x:é<26.2}"], f"{x:.2f}")
        half = f32(x)
        wrong += differs([f"{half:<12}", f"{half:12}", f"{half:*^12}", f"{half:>30}", f"{half:é<26}"], str(half))
    for name in ["", "fox", "日本", "exactly twenty-three b.", "a name longer than any header holds"]:
        wrong += differs([f"{name:<12}", f"{name:>12}", f"{name:*^12}", f"{name:>30}", f"{name:é<26}"], name)
        mut line = "a line of its own, long enough for a block: "
        line += f"[{name:>12}|{7:03}|{1.5:.3f}]"
        if line != "a line of its own, long enough for a block: [" + name.rjust(12) + "|007|1.500]": wrong += 1
    stdout.print(wrong)
    big = 1e308
    nan = big * 10.0 - big * 10.0
    top = u64(9_223_372_036_854_775_807) + 1
    stdout.print(f"{-7:05} {-0.001:.2f} {2.5:.0f} {0.125:.2f} {1234567.891:,.2f} {-1234:,} {7:.2f} {nan:6.1f} {-big * 10.0:.1f}")
    stdout.print(f"{top:,} {top:>25} {f32(0.1):.3f} {f32(1234.5):,} {True:>6} {-1234567.5:,} {0.1:.20f}")
"#;
    assert_eq!(
        printed_by("formats_filled_out", source)?,
        "0\n-0007 -0.00 2 0.12 1,234,567.89 -1,234 7.00    nan -inf\n\
         9,223,372,036,854,775,808       9223372036854775808 0.100 1,234.5   True -1,234,567.5 0.10000000000000000555\n"
    );
    Ok(())
}

/// A text gone through a letter at a time prints what the interpreter does: letters of one byte to
/// four, and a zero one, compared each way with each other and with one written out, read as numbers,
/// put on the end of another text and left out of one. So does a text split by one letter, wherever
/// in it and however often that is, and people sorted by names that start alike.
#[test]
fn a_text_is_gone_through_a_letter_at_a_time() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "one_letter_at_a_time",
        include_str!("../fixtures/one_letter_at_a_time.fen"),
        include_str!("../fixtures/one_letter_at_a_time.out"),
    )
}

/// `in`, `find`, `count`, `split`, `replace`, `lines` and `strip` give what a loop over every place
/// does, in texts whose letters repeat, of every length round the number of places looked at together.
#[test]
fn a_text_is_found_in_another_wherever_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "looking_for_text_in_text",
        include_str!("../fixtures/looking_for_text_in_text.fen"),
        include_str!("../fixtures/looking_for_text_in_text.out"),
    )
}

/// `join` gives what putting the same texts together a piece at a time does, whatever each is held
/// in and wherever it lands, and `reversed` its letters backwards.
#[test]
fn a_join_puts_each_text_where_adding_them_one_by_one_does() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "texts_joined",
        include_str!("../fixtures/texts_joined.fen"),
        include_str!("../fixtures/texts_joined.out"),
    )
}
