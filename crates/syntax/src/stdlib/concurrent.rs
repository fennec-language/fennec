//! `std.concurrent`: channels between tasks, written in Fennec over `std.intrinsics`' channel
//! operations, which the runtime supplies.

use super::Module;

pub(crate) const MODULE: Module = Module {
    name: "concurrent",
    names: &["channel", "Channel", "Inbox", "Sender", "Closed", "TimedOut", "Crashed", "Delivery", "Behind", "pool", "Pool", "Pooled", "PoolError", "Borrowed", "Worded"],
    source: include_str!("concurrent.fen"),
    gives: &[],
};
