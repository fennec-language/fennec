//! What a command prints, where that can't always be written: `fennec check | head` closes its
//! output early, and a disk can fill. Rust's `println!` panics then, so each command ended with a
//! crash report naming a file of Rust's. These macros, of the same names, go on instead, so what the
//! command was doing is done, and `couldnt_print` says at its end what became of what it said.
//! `clippy::print_stdout` and `clippy::print_stderr` refuse Rust's own in what uses these.

use std::fmt::Arguments;
use std::io::{Error, ErrorKind, Write as _};
use std::process::ExitCode;
use std::sync::{Mutex, PoisonError};

/// The first print that couldn't be written, until something says so.
static LOST: Mutex<Option<Error>> = Mutex::new(None);

/// Rust's `print!`, going on where that would panic (see `printed`).
#[macro_export]
macro_rules! print {
    ($($said:tt)*) => { $crate::printed::out(::core::format_args!($($said)*)) };
}

/// Rust's `println!`, going on where that would panic (see `printed`).
#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($said:tt)*) => { $crate::printed::out(::core::format_args!("{}\n", ::core::format_args!($($said)*))) };
}

/// Rust's `eprint!`, going on where that would panic (see `printed`).
#[macro_export]
macro_rules! eprint {
    ($($said:tt)*) => { $crate::printed::err(::core::format_args!($($said)*)) };
}

/// Rust's `eprintln!`, going on where that would panic (see `printed`).
#[macro_export]
macro_rules! eprintln {
    ($($said:tt)*) => { $crate::printed::err(::core::format_args!("{}\n", ::core::format_args!($($said)*))) };
}

/// Writes to standard output, for `print!`.
pub fn out(said: Arguments<'_>) {
    keep(std::io::stdout().write_fmt(said));
}

/// Writes to standard error, for `eprint!`.
pub fn err(said: Arguments<'_>) {
    keep(std::io::stderr().write_fmt(said));
}

fn keep(wrote: std::io::Result<()>) {
    if let Err(lost) = wrote {
        LOST.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(lost);
    }
}

/// How a command that would end with `code` ends, now that it has printed all it will: with 1,
/// saying why, if some of that couldn't be written. A reader that has gone, as `head` goes once it
/// has its lines, asked for no more, so nothing's lost.
#[must_use]
pub fn ended(code: ExitCode) -> ExitCode {
    if couldnt_print() { ExitCode::FAILURE } else { code }
}

/// Whether something printed since this was last asked is lost, said on standard error if so.
pub fn couldnt_print() -> bool {
    keep(std::io::stdout().flush());
    let lost = LOST.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some(lost) = lost.filter(|lost| lost.kind() != ErrorKind::BrokenPipe) else { return false };
    let _ = writeln!(std::io::stderr(), "error: couldn't write output: {lost}");
    true
}
