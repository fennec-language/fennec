//! What shows the claims of `docs/language.md` whose programs the oracle can't run beside the
//! compiled ones in `docs/claims/`: what they do hangs on time, on which task comes first, or on
//! something outside the program. Each is a program in `fixtures/claims/`, held to its `.out` and
//! `.err`, written from the sentence, as a program in `docs/claims/` is.

use crate::cli::{claim_program_holds, repo, scratch};

/// Holds the program `fixtures/claims/<name>.fen` to what its sentence says.
fn holds(name: &str) {
    if !crate::llvm::ready_with_threads() {
        return;
    }
    let file = format!("{name}.fen");
    let path = repo().join("crates/fennec/tests/fixtures/claims").join(&file);
    let dir = scratch(&format!("claim-{name}")).unwrap();
    if let Err(why) = claim_program_holds(&dir, &path, &file) {
        panic!("{file}: {why}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_inbox_holds_sixteen_unless_inbox_size_says() {
    holds("inbox-holds-sixteen");
}

#[test]
fn a_full_channel_waits_and_a_closed_or_late_one_says_so() {
    holds("channel-ways-to-wait");
}

#[test]
fn workers_end_when_their_queue_is_closed_and_drained() {
    holds("workers-end-when-the-queue-closes");
}

#[test]
fn a_parallel_loops_rounds_lock_in_any_order() {
    holds("parallel-rounds-lock-in-any-order");
}
