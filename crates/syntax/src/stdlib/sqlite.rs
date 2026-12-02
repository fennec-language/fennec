//! `std.sqlite`: a SQLite database, through the `Fs` it's in.

use super::Module;

pub(crate) const MODULE: Module = Module {
    name: "sqlite",
    names: &["open", "Database", "Transaction", "SqliteStatement"],
    source: include_str!("sqlite.fen"),
    gives: &[],
};
