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
    let held = scratch(&format!("claim-{name}"))
        .map_err(|why| why.to_string())
        .and_then(|dir| claim_program_holds(&dir, &path, &file));
    assert!(held.is_ok(), "{file}: {}", held.err().unwrap_or_default());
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

#[test]
fn every_form_of_parallel_runs_its_rounds_at_once() {
    holds("parallel-every-form-runs-at-once");
}

#[test]
fn a_crash_in_a_round_is_a_crash_of_the_code_that_made_the_call() {
    holds("crash-in-a-round");
}

#[test]
fn a_generic_function_saves_and_loads_its_type_parameter() {
    holds("generic-saving");
}

#[test]
fn packs_default_limits_are_the_ones_the_page_gives() {
    holds("pack-default-limits");
}

#[cfg(unix)]
#[test]
fn a_program_run_past_its_time_or_its_output_is_stopped_saying_which() {
    holds("process-limits");
}

#[cfg(unix)]
#[test]
fn narrowing_holds_to_names_and_not_to_what_they_lead_to() {
    holds("what-narrowing-doesnt-stop");
}

#[test]
fn a_connections_reader_and_writer_are_its_two_sides_each_for_a_task() {
    holds("connection-read-and-write-sides");
}

/// Only a Unix system has a pipe with a path.
#[cfg(unix)]
#[test]
fn a_pipe_is_written_where_it_is() {
    holds("pipe-written-where-it-is");
}
