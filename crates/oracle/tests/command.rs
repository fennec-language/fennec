//! `fennec-oracle` as the gate and CI run it: what says a program wasn't modeled, so that one
//! can't pass as compared, and so that a program the oracle runs is compared whatever it ends with.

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
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs `fennec-oracle run --not-modeled <said>` on `program`, written to `test.fen` in `folder`,
/// in that folder, with nothing on standard input.
fn run(folder: &Folder, program: &str, said: &Path) -> std::io::Result<Output> {
    let path = folder.0.join("test.fen");
    std::fs::write(&path, program)?;
    Command::new(env!("CARGO_BIN_EXE_fennec-oracle"))
        .args(["run", "--not-modeled"])
        .arg(said)
        .arg(&path)
        .current_dir(&folder.0)
        .stdin(Stdio::null())
        .output()
}

#[test]
fn a_program_the_oracle_doesnt_model_writes_why_to_the_file_named() {
    let folder = Folder::new("unmodeled").unwrap();
    let said = folder.0.join("not-modeled.txt");
    let process = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/std_process.fen");
    let ran = run(&folder, &std::fs::read_to_string(process).unwrap(), &said).unwrap();
    assert_eq!(ran.status.code(), Some(3), "{}", String::from_utf8_lossy(&ran.stderr));
    let why = std::fs::read_to_string(&said).unwrap();
    assert_ne!(why.trim(), "");
    assert!(String::from_utf8_lossy(&ran.stderr).contains(why.trim()));
}

#[test]
fn a_program_ending_with_3_and_saying_unsupported_itself_writes_no_file() {
    let folder = Folder::new("forged").unwrap();
    let said = folder.0.join("not-modeled.txt");
    let ran = run(
        &folder,
        "def main(stdout: Stdout, stderr: Stderr, fs: Fs) -> int:\n    \
         stdout.print(\"three\")\n    \
         stderr.write_line(\"unsupported: anything\")?\n    \
         fs.write_text(\"not-modeled.txt\", \"anything\")?\n    \
         return 3\n",
        &said,
    )
    .unwrap();
    assert_eq!(ran.status.code(), Some(3), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "three\n");
    assert!(!said.exists(), "a program wrote the file that says it wasn't modeled");
}

#[test]
fn a_file_left_from_another_run_is_refused_before_this_one_runs() {
    let folder = Folder::new("left").unwrap();
    let said = folder.0.join("not-modeled.txt");
    std::fs::write(&said, "from before\n").unwrap();
    let ran = run(&folder, "def main(stdout: Stdout):\n    stdout.print(\"ran\")\n", &said).unwrap();
    assert_eq!(ran.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "");
    assert!(String::from_utf8_lossy(&ran.stderr).contains("is there already"));
}
