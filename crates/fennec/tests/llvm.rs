//! `fennec build --llvm` against `fennec run`, on programs that backend takes so far. Skipped
//! where LLVM's tools aren't installed, as `fennec build --llvm` itself would say, unless
//! `FENNEC_EXPECT_LLVM` says they have to be.

//!
//! The tests are in modules by what they hold, each named for it below. A new test goes in the
//! module of the test it's most like, beside that test. A helper or a program as text that only
//! one module's tests use goes in that module; what several use goes in `common`.

mod builds;
mod cleanup;
mod common;
mod dicts;
mod facts;
mod failures;
mod lists;
mod locks;
mod loops;
mod memory;
mod numbers;
mod order;
mod refs;
mod saving;
mod servers;
mod stdlib;
mod tasks;
mod text;
mod types;

#[cfg(not(windows))]
pub(crate) use common::serving;
pub(crate) use common::{
    HUB_WRITES_TO_EVERY_MEMBER, Outcome, apart_from, coverage_lets_build, every_member_hears_every_line,
    llvm_expected, outcome, pinned_outcome_of, ready, ready_with_threads,
};
