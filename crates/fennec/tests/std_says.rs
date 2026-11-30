//! What std says, and what it gives, where the std correctness audit (Fable 5.2, 2026-11-29)
//! found it wrong: a stop that says what went wrong, `title` and `capitalize` as Python writes
//! them, `Time.parse` at the ends of its years, a tuple of the wrong length, and TOML's inline
//! tables on one line. One program, built once through LLVM, run once for each stop.

use std::process::Command;

use crate::executables::{FENNEC_DEADLINE, Within as _};

const SAYS: &str = r#"from std import json, toml
from std.collections import SortedMap
from std.time import Duration, Time

def main(args: Args, stdout: Stdout):
    asked = args[0] if len(args) > 0 else ""
    match asked:
        case "split":
            stdout.print("abc".split(""))
        case "sorted":
            places = SortedMap.of([(1, "one")])
            stdout.print(places[9])
        case "duration":
            stdout.print(Duration.seconds(9223372036.855))
        case _:
            pair = json.loads[(int, str)]("[]") except why:
                stdout.print(why.message)
                (0, "")
            stdout.print(pair[0])
            stdout.print("ΟΔΥΣΣΕΥΣ".title(), "ΑΣ".capitalize(), "ŉ".capitalize(), "red fox's den".title())
            for text in ["1677-12-31T23:59:59-00:01", "2262-01-01T00:00:00+00:01", "1677-12-31T23:59:59Z"]:
                moment = Time.parse(text) except why:
                    stdout.print(why.message)
                    Time()
                stdout.print(moment.iso())
            tables = toml.loads[dict[str, dict[str, int]]]("server = { port = 80,\n  size = 1 }") except why:
                stdout.print(why.message)
                {}
            stdout.print(len(tables))
"#;

/// Each stop names what went wrong, where before a split by `""` said its call had the wrong
/// arguments, a `SortedMap`'s missing key said std's own assertion failed, and a `Duration` too
/// long said a float couldn't be an int. A tuple of the wrong length says that's what's wrong.
/// `title` and `capitalize` end a word's capital sigma as `ς`, as `lower` does and Python writes
/// it, and `ŉ` starts a word as `ʼN`. `Time.parse` takes the last day of 1677 and the first of
/// 2262 when the offset brings the moment inside the years a `Time` holds. An inline table that
/// runs over a line break is refused, as TOML 1.0 has it.
#[test]
fn std_says_what_went_wrong_and_writes_as_python_does() -> std::io::Result<()> {
    if !crate::llvm::ready() {
        return Ok(());
    }
    let dir =
        fennec_temp::Temp::at(std::env::temp_dir().join(format!("fennec-std-says-{}", std::process::id())));
    std::fs::create_dir_all(&dir)?;
    let program = dir.join("says.fen");
    std::fs::write(&program, SAYS)?;
    let executable = dir.join("says");
    let built = crate::executables::fennec_command()
        .args(["build", "--llvm", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = |asked: &str| -> std::io::Result<(bool, String, String)> {
        let ran = Command::new(&executable).arg(asked).output_within()?;
        let said = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        Ok((ran.status.success(), said(&ran.stdout), said(&ran.stderr)))
    };
    let printed = ran("")?;
    let stops = [ran("split")?, ran("sorted")?, ran("duration")?];
    std::fs::remove_dir_all(&dir)?;
    let wanted = "the text should be a (int, str), a list of 2 items, but it's a list of another length\n0\n\
                  Οδυσσευς Ας ʼN Red Fox'S Den\n1678-01-01T00:00:59Z\n2261-12-31T23:59:00Z\n\
                  `1677-12-31T23:59:59Z` is outside the years from 1678 to 2261 in UTC, which a `Time` holds\n\
                  1970-01-01T00:00:00Z\n\
                  an inline table is written on one line, with no line break or comment in it, at line 1, column 22\n0\n";
    assert_eq!(printed, (true, wanted.to_owned(), String::new()));
    for ((ok, out, err), wanted) in stops.iter().zip([
        "can't split by an empty string",
        "the SortedMap has no key 9",
        "a `Duration` holds about 292 years either way, not 9223372036.855 seconds",
    ]) {
        assert!(!ok && out.is_empty() && err.contains(wanted), "{wanted}: {err}");
    }
    Ok(())
}
