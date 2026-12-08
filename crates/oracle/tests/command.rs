//! `fennec-oracle` as the gate and CI run it: the verdict file says how a run ended, so a program
//! the oracle gave no answer for can't pass as compared, and a program the oracle runs is compared
//! whatever it ends with.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// A folder of its own for a test, removed after.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> std::io::Result<Folder> {
        let path = std::env::temp_dir().join(format!("fennec-oracle-command-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)?;
        Ok(Folder(path))
    }

    fn verdict(&self) -> PathBuf {
        self.0.join("verdict.txt")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs `fennec-oracle run --verdict <verdict.txt>` on `program`, written to `test.fen` in
/// `folder`, in that folder, with nothing on standard input.
fn run(folder: &Folder, program: &str) -> std::io::Result<Output> {
    let path = folder.0.join("test.fen");
    std::fs::write(&path, program)?;
    Command::new(env!("CARGO_BIN_EXE_fennec-oracle"))
        .args(["run", "--verdict"])
        .arg(folder.verdict())
        .arg(&path)
        .current_dir(&folder.0)
        .stdin(Stdio::null())
        .output()
}

/// Runs `program` in a folder of its own, giving its exit code, what it wrote to standard error,
/// and its verdict.
fn verdict_of(name: &str, program: &str) -> std::io::Result<(Option<i32>, String, String)> {
    let folder = Folder::new(name)?;
    let ran = run(&folder, program)?;
    let verdict = std::fs::read_to_string(folder.verdict())?;
    Ok((ran.status.code(), String::from_utf8_lossy(&ran.stderr).into_owned(), verdict))
}

#[test]
fn a_program_the_oracle_doesnt_model_says_why_in_the_verdict() {
    let process = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/std_process.fen");
    let (code, said, verdict) = verdict_of("unmodeled", &std::fs::read_to_string(process).unwrap()).unwrap();
    assert_eq!(code, Some(3), "{said}");
    let why = verdict.strip_prefix("not modeled: ").unwrap_or_else(|| panic!("{verdict}"));
    assert_ne!(why.trim(), "");
    assert!(said.contains(why.trim()), "{said}");
}

#[test]
fn a_program_ending_with_3_and_saying_unsupported_itself_ran() {
    let folder = Folder::new("forged").unwrap();
    let ran = run(
        &folder,
        "def main(stdout: Stdout, stderr: Stderr, fs: Fs) -> int:\n    \
         stdout.print(\"three\")\n    \
         stderr.write_line(\"unsupported: anything\")?\n    \
         fs.write_text(\"verdict.txt\", \"not modeled: anything\")?\n    \
         return 3\n",
    )
    .unwrap();
    assert_eq!(ran.status.code(), Some(3), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "three\n");
    assert_eq!(std::fs::read_to_string(folder.verdict()).unwrap(), "ran\n");
}

#[test]
fn a_program_that_doesnt_check_is_said_so_not_as_one_not_modeled() {
    let (code, said, verdict) =
        verdict_of("invalid", "def main(stdout: Stdout):\n    stdout.print(1 + \"one\")\n").unwrap();
    assert_eq!(code, Some(3), "{said}");
    assert!(verdict.starts_with("doesn't check: "), "{verdict}");
}

#[test]
fn a_program_past_a_budget_is_said_so_not_as_one_not_modeled() {
    let (code, said, verdict) = verdict_of(
        "budget",
        "def deeper(n: int) -> int:\n    \
         if n > 1000000:\n        \
         return n\n    \
         return deeper(n + 1)\n\n\
         def main(stdout: Stdout):\n    \
         stdout.print(deeper(0))\n",
    )
    .unwrap();
    assert_eq!(code, Some(3), "{said}");
    assert_eq!(verdict, "past its budget: ran too long: calls nested too deeply\n");
}

/// A program that holds more and more text, as one made to run out of memory does, is past the
/// oracle's budget at a gigabyte, rather than taking the machine's memory. Run in a process of its
/// own, so no other test's text counts.
#[test]
fn a_program_holding_too_much_text_is_past_a_budget() {
    let (code, said, verdict) = verdict_of(
        "memory",
        "def main(stdout: Stdout):\n    \
         mut held: list[str] = []\n    \
         chunk = \"fennec \" * 149796\n    \
         for round in range(1000000):\n        \
         held.append(chunk + str(round))\n    \
         stdout.print(len(held))\n",
    )
    .unwrap();
    assert_eq!(code, Some(3), "{said}");
    assert_eq!(verdict, "past its budget: held too much: more than a gigabyte of text\n");
}

#[test]
fn a_file_left_from_another_run_is_refused_before_this_one_runs() {
    let folder = Folder::new("left").unwrap();
    std::fs::write(folder.verdict(), "ran\n").unwrap();
    let ran = run(&folder, "def main(stdout: Stdout):\n    stdout.print(\"ran\")\n").unwrap();
    assert_eq!(ran.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "");
    assert!(String::from_utf8_lossy(&ran.stderr).contains("is there already"));
    assert_eq!(std::fs::read_to_string(folder.verdict()).unwrap(), "ran\n");
}

/// Waits for `child` to end, killing it past 30 seconds, and gives back its exit code and what it
/// printed, or `None` for one still going then.
fn ended_within(mut child: std::process::Child) -> std::io::Result<Option<(Option<i32>, String)>> {
    let started = std::time::Instant::now();
    while child.try_wait()?.is_none() {
        if started.elapsed() > std::time::Duration::from_secs(30) {
            child.kill()?;
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let ran = child.wait_with_output()?;
    Ok(Some((ran.status.code(), String::from_utf8_lossy(&ran.stdout).into_owned())))
}

/// `fennec-oracle run` on `program`, written to `test.fen` in `folder`, with its standard input a
/// pipe this holds.
fn run_piped(folder: &Folder, program: &str) -> std::io::Result<std::process::Child> {
    let path = folder.0.join("test.fen");
    std::fs::write(&path, program)?;
    Command::new(env!("CARGO_BIN_EXE_fennec-oracle"))
        .args(["run", "--verdict"])
        .arg(folder.verdict())
        .arg(&path)
        .current_dir(&folder.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

/// Standard input is read the first time the program reads it, as a compiled program's is, so a
/// program that never reads it ends while what gave it input keeps it open (#3274).
#[test]
fn a_program_that_never_reads_its_input_doesnt_wait_for_it_to_end() {
    let folder = Folder::new("open-input").unwrap();
    let mut child =
        run_piped(&folder, "def main(stdout: Stdout):\n    stdout.print(\"hi\")\n    return\n").unwrap();
    // Held open until the run has ended.
    let input = child.stdin.take();
    let ended = ended_within(child).unwrap();
    drop(input);
    assert_eq!(ended, Some((Some(0), "hi\n".to_owned())), "it waited for its input to end");
    assert_eq!(std::fs::read_to_string(folder.verdict()).unwrap(), "ran\n");
}

/// A program that reads its input gets all of it, once what gave it closes it.
#[test]
fn a_program_that_reads_its_input_gets_it() {
    use std::io::Write as _;
    let folder = Folder::new("read-input").unwrap();
    let mut child = run_piped(
        &folder,
        "def main(stdout: Stdout, stdin: Stdin):\n    for line in stdin.lines():\n        stdout.print(f\"got {line}\")\n    return\n",
    )
    .unwrap();
    child.stdin.take().unwrap().write_all(b"one\ntwo\n").unwrap();
    let ended = ended_within(child).unwrap();
    assert_eq!(ended, Some((Some(0), "got one\ngot two\n".to_owned())));
    assert_eq!(std::fs::read_to_string(folder.verdict()).unwrap(), "ran\n");
}

/// Runs `fennec-oracle compare --verdict <verdict.txt> --fennec <fennec> test.fen` on `program`,
/// in a folder of its own, giving its exit code and its verdict.
fn compared(name: &str, program: &str, fennec: &str) -> std::io::Result<(Option<i32>, String)> {
    let folder = Folder::new(name)?;
    let path = folder.0.join("test.fen");
    std::fs::write(&path, program)?;
    let ran = Command::new(env!("CARGO_BIN_EXE_fennec-oracle"))
        .args(["compare", "--verdict"])
        .arg(folder.verdict())
        .args(["--fennec", fennec])
        .arg(&path)
        .current_dir(&folder.0)
        .stdin(Stdio::null())
        .output()?;
    Ok((ran.status.code(), std::fs::read_to_string(folder.verdict())?))
}

#[test]
fn a_compare_the_oracle_gives_no_answer_for_says_why_as_a_run_does() {
    let invalid =
        compared("compare-invalid", "def main(stdout: Stdout):\n    stdout.print(1 + \"one\")\n", "fennec");
    let (code, verdict) = invalid.unwrap();
    assert_eq!(code, Some(3));
    assert!(verdict.starts_with("doesn't check: "), "{verdict}");
    let process = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/std_process.fen");
    let (code, verdict) =
        compared("compare-unmodeled", &std::fs::read_to_string(process).unwrap(), "fennec").unwrap();
    assert_eq!(code, Some(3));
    assert!(verdict.starts_with("not modeled: "), "{verdict}");
}

/// A compiled program that can't be built or run differs, whatever the oracle gave: here there's
/// no `fennec` at the path given.
#[test]
fn a_compare_whose_compiled_program_cant_run_differs() {
    let (code, verdict) = compared(
        "compare-differs",
        "def main(stdout: Stdout):\n    stdout.print(\"ran\")\n",
        "/nowhere/fennec",
    )
    .unwrap();
    assert_eq!(code, Some(1));
    assert_eq!(verdict, "differs\n");
}

#[test]
fn a_compare_given_a_flag_twice_or_one_it_doesnt_know_is_refused() {
    for words in [
        &["compare", "--verdict", "a", "--verdict", "b", "test.fen"][..],
        &["compare", "--sorted", "test.fen"],
        &["compare", "one.fen", "two.fen"],
        &["compare", "test.fen", "--fennec"],
    ] {
        let ran = Command::new(env!("CARGO_BIN_EXE_fennec-oracle")).args(words).output().unwrap();
        assert_eq!(ran.status.code(), Some(2), "{words:?}");
        assert!(String::from_utf8_lossy(&ran.stderr).starts_with("usage:"), "{words:?}");
    }
}
