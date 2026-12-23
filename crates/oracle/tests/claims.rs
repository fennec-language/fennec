//! Each program in `docs/claims/` that runs, the evidence `docs/claims.txt` names for a sentence of
//! `docs/language.md`, prints exactly its `.out` in the oracle, as the compiled program does in
//! `crates/fennec/tests/cli.rs`. Both are held to what was written from the sentence, never to what
//! a run printed, so a bug the compiler and the oracle share shows too (#2885). One with an `.err`
//! stops, saying each of its lines. One with `# error:` lines is the checker's, and is left out.

use std::path::Path;

use fennec_oracle::{Ended, run_path};

#[test]
fn every_claim_program_prints_its_written_output_in_the_oracle() {
    let claims = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/claims");
    let mut programs: Vec<_> = std::fs::read_dir(&claims)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "fen"))
        .collect();
    programs.sort();
    let mut wrong = Vec::new();
    let mut ran = 0;
    for path in programs {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let source = std::fs::read_to_string(&path).unwrap();
        if source.lines().any(|line| line.trim().starts_with("# error:")) {
            continue;
        }
        ran += 1;
        let expected = std::fs::read_to_string(path.with_extension("out")).unwrap();
        let stops = std::fs::read_to_string(path.with_extension("err")).ok();
        let outcome = run_path(&path, &format!("docs/claims/{name}"));
        let printed = String::from_utf8_lossy(&outcome.stdout);
        if printed != expected {
            wrong.push(format!("docs/claims/{name} printed:\n{printed}\nand its .out says:\n{expected}"));
        }
        match (&outcome.ended, stops) {
            (Ended::Exited(0), None) => {}
            // A `main` that gives back 1 says nothing as it ends.
            (Ended::Exited(1), Some(stops)) if stops.trim().is_empty() => {}
            (Ended::Stopped(said), Some(stops)) => {
                for line in stops.lines().filter(|line| !line.trim().is_empty()) {
                    if !said.contains(line) {
                        wrong.push(format!(
                            "docs/claims/{name} should say `{line}` as it stops, and said:\n{said}"
                        ));
                    }
                }
            }
            (ended, _) => wrong.push(format!("docs/claims/{name} ended as {ended:?}")),
        }
    }
    assert!(ran > 0, "docs/claims holds no programs that run");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
