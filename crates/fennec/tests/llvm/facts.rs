//! What the compiler proves and checks once: ranges, buckets, proofs, and the facts it strips or keeps.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::executables::{FENNEC_DEADLINE, Within};

use super::common::{fennec, folder, ready, same_as_expected_in_both_builds, same_as_pinned};

/// `FENNEC_PROOF_CANARY=bounds` plants a false proof, that every index is inside its list, so a
/// build checking proofs stops at an index past a list's end saying the proof broke: the false
/// proof the nightly's proof checking must go red at. Checking proofs without it, the index fails
/// as it should.
#[test]
fn a_planted_false_proof_stops_a_build_checking_proofs() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("planted_false_proof")?;
    let (program, output) = (dir.join("past_the_end.fen"), dir.join("past_the_end"));
    std::fs::write(
        &program,
        "def item(numbers: list[int], at: int) -> int:
    return numbers[at]

def main(stdout: Stdout):
    numbers = [10, 20, 30]
    stdout.print(item(numbers, 0))
    stdout.print(item(numbers, len(numbers)))
",
    )?;
    for (canary, said) in [
        (false, "error: index 3 is out of range for length 3"),
        (true, "error: proof broken: index inside its list"),
    ] {
        let mut command = crate::executables::fennec_command();
        command.args(["build"]).arg(&program).arg("-o").arg(&output);
        command.env("FENNEC_HOME", &dir).env("FENNEC_CHECK_PROOFS", "1");
        if canary {
            command.env("FENNEC_PROOF_CANARY", "bounds");
        }
        let built = command.output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&output).output_within()?;
        let err = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "10\n", "canary {canary}: {err}");
        assert_eq!(ran.status.code(), Some(1), "canary {canary}: {err}");
        assert_eq!(err.lines().next(), Some(said), "canary {canary}: {err}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// An index checked against one list held in something says nothing of another held there: a
/// row's of a grid, a struct's field in a list's item, a dict's value or a case's field, or the one
/// put there since. Each was taken for the list checked before, so a shorter one was read, and
/// written, past its end with nothing said.
#[test]
fn an_index_is_checked_against_each_list_it_goes_into() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("nested_list_checks")?;
        let (program, executable) = (dir.join("nested.fen"), dir.join("nested"));
        std::fs::write(&program, include_str!("../fixtures/nested_list_checks.fen"))?;
        let built = crate::executables::fennec_command()
            .arg("build")
            .args(how)
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for which in
            ["fields", "rows", "cases", "moved", "replaced", "shortened", "keyed", "call", "written", "outer"]
        {
            let ran = Command::new(&executable).arg(which).output_within()?;
            let err = String::from_utf8_lossy(&ran.stderr);
            assert_eq!(String::from_utf8_lossy(&ran.stdout), "", "{how:?} {which}");
            assert_eq!(ran.status.code(), Some(1), "{how:?} {which}: {err}");
            let said = err.lines().next();
            assert_eq!(said, Some("error: index 2 is out of range for length 2"), "{how:?} {which}: {err}");
        }
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

/// Natively, a place's index can be known from the line before, so a call that changes the index
/// has to forget it. A call that changes the index of a place it's also given doesn't compile.
/// An index proven not negative is checked once, unsigned. One kept as -1 for none still counts
/// from the end where nothing says it isn't -1, and one counted down past 0 does too. Built
/// checking proofs, so a wrong proof would stop the program.
#[test]
fn an_index_proven_not_negative_and_one_that_counts_from_the_end() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"import std.json as json

NONE = -1

struct Node:
    next: int

struct Cursor:
    at: int

def pick(xs: list[int], cursor: Cursor) -> int:
    return xs[cursor.at]

def stepped_down(xs: list[int]) -> int:
    mut at = 0
    mut total = 0
    for _ in range(3):
        total += xs[at]
        at -= 1
    return total

def walk(nodes: list[Node], start: int) -> int:
    mut at = start
    mut seen = 0
    while at != NONE:
        seen += 1
        at = nodes[at].next
    return seen

def last_of(nodes: list[Node], at: int) -> int:
    return nodes[at].next

def down(xs: list[int]) -> int:
    mut i = len(xs) - 1
    mut total = 0
    while i >= 0:
        total += xs[i]
        i -= 1
    return total

def down_too_far(xs: list[int]) -> int:
    mut i = len(xs) - 1
    mut total = 0
    while i > -3:
        total += xs[i]
        i -= 1
    return total

def main(stdout: Stdout):
    nodes = [Node(next=2), Node(next=NONE), Node(next=1)]
    stdout.print(walk(nodes, start=0), last_of(nodes, at=NONE))
    stdout.print(down([1, 2, 3]), down_too_far([1, 2, 3]))
    xs = [10, 20, 30]
    read = json.loads[Cursor]("{\"at\": -1}") except ParseError(): Cursor(at=0)
    stdout.print(pick(xs, Cursor(at=1)), pick(xs, read))
    stdout.print(stepped_down(xs))
"#;
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("index_signs")?;
        let (program, executable) = (dir.join("signs.fen"), dir.join("signs"));
        std::fs::write(&program, source)?;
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
        // `walk` goes 0, 2, 1; `last_of` reads the last node; `down_too_far` adds 3, 2, 1, then
        // xs[-1] and xs[-2], 3 and 2. A cursor JSON gave -1 reads the last item: a field a reader
        // can fill isn't proven, however the program itself sets it. `stepped_down` reads xs[0],
        // xs[-1] and xs[-2]: an index a later turn makes negative isn't proven from the first.
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "3 1\n6 11\n20 30\n60\n",
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// A read between two items of a list nothing changes, as a counting sort's buckets are read, has
/// those items checked once before its loop, and the loop is written twice: with no check on the
/// read where every item was from 0 to the read list's length, and as before otherwise. A bucket
/// list with an item below 0, or one too long to check for the turns the loop takes, has every read
/// checked; one with an item past the end fails at the first read outside, with the message and
/// place it always had, after what the buckets before it printed. Built plain and checking proofs.
#[test]
fn a_read_between_two_bucket_items_checked_once_fails_where_it_always_did() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for how in [&[][..], &["--release"][..]] {
        for proofs in ["0", "1"] {
            let dir = folder("bucket_reads")?;
            let (program, executable) = (dir.join("bucket_reads.fen"), dir.join("bucket_reads"));
            std::fs::write(&program, include_str!("../fixtures/bucket_reads.fen"))?;
            let built = crate::executables::fennec_command()
                .arg("build")
                .args(how)
                .arg(&program)
                .arg("-o")
                .arg(&executable)
                .env("FENNEC_HOME", &dir)
                .env("FENNEC_CHECK_PROOFS", proofs)
                .output_before(FENNEC_DEADLINE)?;
            assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
            let ran = Command::new(&executable).output_within()?;
            std::fs::remove_dir_all(&dir)?;
            let err = String::from_utf8_lossy(&ran.stderr);
            assert_eq!(
                String::from_utf8_lossy(&ran.stdout),
                include_str!("../fixtures/bucket_reads.out"),
                "{how:?} {proofs}: {err}"
            );
            assert!(!ran.status.success(), "{how:?} {proofs}");
            assert!(err.contains("error: index 6 is out of range for length 6\n"), "{how:?} {proofs}: {err}");
            assert!(err.contains("bucket_reads.fen:9:22"), "{how:?} {proofs}: {err}");
        }
    }
    Ok(())
}

/// The programs of #9's two reviews (`fixtures/ranged`), each printing and exiting as main's build
/// did, and failing at the same place, as pinned beside it: lists changed every way a function can,
/// reads that fail at each place, and other features inside a loop written twice. Each is built checking proofs, so
/// a read left unchecked wrongly stops it. Those that once read out of range, or didn't build, are
/// built all four ways: with and without `--release`, each plain and checking proofs.
#[test]
fn the_bucket_review_programs_print_what_they_always_did() -> std::io::Result<()> {
    const EVERY_WAY: [&str; 13] = [
        "a1_two_scans",
        "a1b_outer_index",
        "s01_first_bad",
        "s02_both_bad",
        "s03_two_loops",
        "b1_dict_entry",
        "c04_take_item",
        "c07_lock",
        "c09_dicts",
        "c10_closures",
        "c11_failures",
        "c15_place_waits",
        "e1_entry_and_leave",
    ];
    if !ready() {
        return Ok(());
    }
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ranged");
    let mut programs: Vec<PathBuf> = std::fs::read_dir(&fixtures)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<_>>()?;
    programs.retain(|path| path.extension().is_some_and(|extension| extension == "fen"));
    programs.sort();
    assert_eq!(programs.len(), 80);
    let dir = folder("bucket_review")?;
    let executable = dir.join("program");
    for program in &programs {
        let name = program.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
        let wanted = std::fs::read_to_string(program.with_extension("out"))?;
        let ways: &[(&[&str], &str)] = if EVERY_WAY.contains(&name) {
            &[(&[], "0"), (&[], "1"), (&["--release"], "0"), (&["--release"], "1")]
        } else {
            &[(&[], "1")]
        };
        for (how, proofs) in ways {
            let built = crate::executables::fennec_command()
                .arg("build")
                .args(*how)
                .arg(program)
                .arg("-o")
                .arg(&executable)
                .env("FENNEC_HOME", &dir)
                .env("FENNEC_CHECK_PROOFS", proofs)
                .output_before(FENNEC_DEADLINE)?;
            // The first error said, and the first place pointed at after it, by the file's name:
            // the place can carry part of the program's path, which Windows writes with `\`.
            let first_error = |said: &[u8]| {
                let said = String::from_utf8_lossy(said);
                let mut lines = said.lines().skip_while(|line| !line.starts_with("error"));
                let Some(error) = lines.next() else { return String::new() };
                let place = lines
                    .find_map(|line| line.trim_start().strip_prefix("--> "))
                    .map(|place| format!("--> {}\n", place.rsplit(['/', '\\']).next().unwrap_or(place)))
                    .unwrap_or_default();
                format!("{error}\n{place}")
            };
            let got = if built.status.success() {
                let ran = Command::new(&executable).current_dir(&fixtures).output_within()?;
                format!(
                    "{}exit {}\n{}",
                    String::from_utf8_lossy(&ran.stdout),
                    ran.status.code().unwrap_or(-1),
                    first_error(&ran.stderr)
                )
            } else {
                format!("build fails\n{}", first_error(&built.stderr))
            };
            assert_eq!(got, wanted, "{name} {how:?} proofs {proofs}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What every call gives a helper is known in it: `go`'s sums are proven from positions and a
/// count stepped once a turn, and a build checking proofs checks what it's given on the way in.
/// `shifted` is given both ends of int across its calls, so its sum keeps its check, and fails.
#[test]
fn what_every_call_gives_a_helper_is_known_in_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def go(i: int, j: int) -> float:
    return 1.0 / float((i + j) * (i + j + 1) // 2 + i + 1)

def row(v: list[float], i: int) -> float:
    mut total = 0.0
    mut j = 0
    for x in v:
        total += go(i, j=j) * x
        j += 1
    return total

def shifted(a: int, b: int) -> int:
    return a + b

def counted(v: list[int]) -> int:
    mut seen = 0
    for x in v:
        seen += 2
    return seen - 1

def main(stdout: Stdout):
    v = [1.0, 2.0, 3.0]
    rows = [row(v, i) for i in range(len(v))]
    stdout.print(f"{rows[0] + rows[1] + rows[2]:.6f}")
    stdout.print(shifted(3, b=4), shifted(-9, b=2), counted([5, 6, 7]))
    big = 9223372036854775800
    stdout.print(shifted(big, b=7))
    stdout.print(shifted(big, b=8))
    return
"#;
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("given_ranges")?;
        let (program, executable) = (dir.join("given.fen"), dir.join("given"));
        std::fs::write(&program, source)?;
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
        let err = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "4.477991\n7 -7 5\n9223372036854775807\n",
            "{how:?}: {err}"
        );
        assert!(err.starts_with("error: this calculation overflows an int"), "{how:?}: {err}");
        assert_eq!(ran.status.code(), Some(1), "{how:?}: {err}");
    }
    Ok(())
}

/// A program whose code is handed every kind of fact runs the same built with them, with them
/// stripped (`FENNEC_STRIP_FACTS=1`), and checking proofs, which checks the facts it can.
#[test]
fn facts_stripped_or_checked_run_the_same() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "struct Unit:\n    hp: int\n\ndef bump(ref unit: Unit, by: int, seen: list[int]) -> int:\n    unit.hp += by % 7 + len(seen)\n    return unit.hp\n\ndef fill(xs: list[int]) -> list[int]:\n    mut ys = xs\n    ys.append(len(xs))\n    return ys\n\ndef pick(xs: list[int], at: int) -> int:\n    return xs[at]\n\ndef main(stdout: Stdout):\n    mut unit = Unit(hp=1)\n    stdout.print(bump(ref unit, by=10, seen=[1]), fill([1, 2]), pick([4, 5], at=1))\n    return\n";
    for how in [&[][..], &["--release"][..]] {
        for (setting, on) in
            [("FENNEC_STRIP_FACTS", "0"), ("FENNEC_STRIP_FACTS", "1"), ("FENNEC_CHECK_PROOFS", "1")]
        {
            let dir = folder("facts_stripped")?;
            let (program, executable) = (dir.join("facts.fen"), dir.join("facts"));
            std::fs::write(&program, source)?;
            let built = crate::executables::fennec_command()
                .arg("build")
                .args(how)
                .arg(&program)
                .arg("-o")
                .arg(&executable)
                .env("FENNEC_HOME", &dir)
                .env(setting, on)
                .output_before(FENNEC_DEADLINE)?;
            assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
            let ran = Command::new(&executable).output_within()?;
            std::fs::remove_dir_all(&dir)?;
            assert_eq!(
                String::from_utf8_lossy(&ran.stdout),
                "5 [1, 2, 2] 5\n",
                "{how:?} {setting}={on}: {}",
                String::from_utf8_lossy(&ran.stderr)
            );
        }
    }
    Ok(())
}

/// Steps proved not to overflow, from a comparison on the way to them or from every value a local
/// is given, run right up to the highest and lowest ints; and a step past what's proved, which
/// still fails.
#[test]
fn steps_proved_safe_match_what_was_pinned_at_the_ends_of_the_ints() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let program = |last: &str| {
        format!(
            "def closing(low: int, high: int) -> (int, int):\n    mut a = low\n    mut b = high\n    while a < b:\n        a += 1\n        b -= 1\n    return (a, b)\n\ndef counted(limit: int, start: int) -> int:\n    mut count = start\n    while count < limit and count % 1000 != 999:\n        count += 1\n    return count\n\ndef stirred(n: int) -> int:\n    mut seed = 42\n    mut total = 0\n    for _ in range(n):\n        seed = (seed * 3877 + 29573) % 139968\n        total += seed % 10\n    return total\n\ndef main(stdout: Stdout):\n    highest = 9223372036854775807\n    lowest = -9223372036854775807 - 1\n    stdout.print(closing(highest - 9, high=highest), closing(lowest, high=lowest + 7), closing(5, high=1))\n    stdout.print(counted(highest, start=highest - 5), counted(10, start=3), stirred(1000))\n    mut x = highest - 1\n    if x < highest:\n        x += 1\n    stdout.print(x)\n    {last}\n"
        )
    };
    same_as_expected_in_both_builds("proved_steps", &program("stdout.print(\"done\")"))?;
    same_as_expected_in_both_builds("proved_steps_then_past", &program("x += 1\n    stdout.print(x)"))
}

/// What a function does to a local through `ref` counts as a write. The proofs that take a bounds
/// or an overflow check away can't rest on the local's value from before the call.
const REF_WRITES: &str = "def neg(ref at: int):
    at = -3

def bump(ref x: int):
    x = 9223372036854775807

def drop(ref x: int):
    x = -9223372036854775807 - 1

def past_the_end(xs: list[int]) -> int:
    mut at = 0
    neg(ref at)
    mut total = 0
    while at + 2 <= len(xs):
        total += xs[at] + xs[at + 1]
        at += 2
    return total

def after_a_guard(x0: int, b: int) -> int:
    mut x = x0
    if x < b:
        bump(ref x)
        return x + 1
    return 0

def down_after_a_guard(x0: int, b: int) -> int:
    mut x = x0
    if x > b:
        drop(ref x)
        return x - 1
    return 0

";

#[test]
fn a_write_through_ref_undoes_what_was_proved() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (name, call, wanted) in [
        ("ref_negative_index", "past_the_end([1, 2, 3, 4])", Ok("15\n")),
        ("ref_after_a_guard", "after_a_guard(1, b=5)", Err("error: this calculation overflows an int")),
        (
            "ref_down_after_a_guard",
            "down_after_a_guard(5, b=1)",
            Err("error: this calculation overflows an int"),
        ),
    ] {
        let source = format!("{REF_WRITES}def main(stdout: Stdout):\n    stdout.print({call})\n");
        for how in [&[][..], &["--release"][..]] {
            let dir = folder(name)?;
            let program = dir.join(format!("{name}.fen"));
            std::fs::write(&program, &source)?;
            let output = dir.join(name);
            let (from, to) = (program.to_string_lossy().into_owned(), output.to_string_lossy().into_owned());
            let args: Vec<&str> =
                ["build"].into_iter().chain(how.iter().copied()).chain([from.as_str(), "-o", &to]).collect();
            let built = fennec(&args, &dir)?;
            assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
            let ran = Command::new(&output).output_within()?;
            std::fs::remove_dir_all(&dir)?;
            match wanted {
                Ok(printed) => assert_eq!(String::from_utf8_lossy(&ran.stdout), printed, "{name} {how:?}"),
                Err(said) => {
                    assert!(!ran.status.success(), "{name} {how:?}");
                    assert_eq!(
                        String::from_utf8_lossy(&ran.stderr).lines().next(),
                        Some(said),
                        "{name} {how:?}"
                    );
                }
            }
        }
    }
    Ok(())
}

/// Skirmish built with LLVM prints its `.out` file: a whole kit, saved to JSON and loaded back, cached and as a release.
#[test]
fn the_proof_program_built_with_llvm_prints_its_out_file() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let proof = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/proof");
    let expected = std::fs::read_to_string(proof.join("skirmish.out"))?;
    let dir = folder("skirmish")?;
    for how in [&[][..], &["--release"]] {
        let executable = dir.join("skirmish");
        let output = executable.to_string_lossy().into_owned();
        let args: Vec<&str> =
            ["build"].into_iter().chain(how.iter().copied()).chain(["-o", &output]).collect();
        // A whole kit, as a release too: on CI's x86-64 Mac, run under Rosetta, building it once
        // took past the usual deadline, which is there to catch a hang, not to time a build.
        let built = crate::executables::fennec_command()
            .args(&args)
            .env("FENNEC_HOME", &dir)
            .current_dir(&proof)
            .output_before(FENNEC_DEADLINE * 3)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).output_within()?;
        assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
        assert_eq!(String::from_utf8_lossy(&ran.stdout), expected, "built with {how:?}");
    }
    std::fs::remove_dir_all(&dir)
}

#[test]
fn std_pieces_the_proof_program_uses_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    // Lists of lists and `dict.pop`.
    same_as_pinned(
        "nested",
        r#"def main(stdout: Stdout):
    mut grid: list[list[int]] = [[], [1, 2]]
    grid[0].append(5)
    grid.append([7, 8, 9])
    copy_of = grid
    grid[1][0] = 42
    total = 0
    mut sum_of = 0
    for row in grid:
        for n in row:
            sum_of += n
    stdout.print(grid, copy_of, sum_of, len(grid[2]))
    mut counts: dict[str, int] = {"a": 1, "b": 2}
    gone = counts.pop("a")
    stdout.print(gone, len(counts), "a" in counts)
"#,
    )?;
    // std's `PriorityQueue`, which compares tuples and pops from a dict.
    same_as_pinned(
        "queue",
        r#"from std.collections import PriorityQueue

def main(stdout: Stdout):
    mut queue: PriorityQueue[str, int] = PriorityQueue()
    for n in [5, 1, 4, 2, 3]:
        queue.push(f"job{n}", n)
    stdout.print(queue.peek() else "none", len(queue))
    while len(queue) > 0:
        stdout.print(queue.pop() else "none")
"#,
    )?;
    // f-strings of bools, tuples, plain structs and enums, and `list.pop(at)`.
    same_as_pinned(
        "formats",
        r#"enum Team:
    Red
    Blue

struct Spot:
    x: int
    y: float
    on: bool
    team: Team

def main(stdout: Stdout):
    at = (3, 4)
    one = Spot(x=1, y=2.5, on=True, team=.Blue)
    flag = 3 > 2
    stdout.print(f"at {at} {one} {flag} {not flag} {Team.Red}")
    mut items = [5, 6, 7, 8]
    gone = items.pop(1)
    last = items.pop(-1)
    stdout.print(gone, last, items)
    mut spots = [Spot(x=9, y=0.5, on=False, team=.Red), one]
    first = spots.pop(0)
    stdout.print(f"{first}", len(spots))
"#,
    )?;
    // std's `Random`, drawn as pinned, ending in its failure.
    same_as_pinned(
        "random",
        r#"from std.random import Random

def main(stdout: Stdout):
    mut dice = Random(seed=42)
    mut total = 0
    for _ in range(1000):
        total += dice.randint(1, high=6)
    stdout.print(total, dice.randint(-5, high=5), dice.drawn)
    stdout.print(f"{dice.random():.6f}", f"{dice.uniform(2.0, high=3.0):.6f}")
    mut wide = Random(seed=-7)
    stdout.print(wide.randint(-9223372036854775807, high=9223372036854775807))
    stdout.print(dice.randint(3, high=1))
"#,
    )
}
