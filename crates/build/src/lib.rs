//! Fennec's build engine. This is its first layer: content hashes.
//!
//! Each file is hashed by its bytes with BLAKE3, and each definition by its syntax tree with
//! positions and comments left out. A run's hashes are kept as a snapshot, so the next run
//! knows what changed, and doesn't parse a file whose bytes are the same. Reformatting a
//! file, editing its comments or moving code around changes no definition's hash.

// A hash map's order changes with every process, so iterating one would make what the compiler
// emits, or the order it checks in, differ from run to run. Iterate a sorted copy or a BTreeMap.
#![deny(clippy::iter_over_hash_type)]

mod alongside;
mod cache;
mod cancel;
mod changes;
mod locals;
mod reach;
mod reached;
mod snapshot;
mod store;
mod traced;
mod tree;
mod unsaved;
mod verdict;

pub use alongside::{Alongside, alongside};
pub use cache::{
    CLEANUP_EVERY, Cache, Cleanup, DEFAULT_CAP, FOLDER, HOLDS, KEPT_RECENT, RUN_PREFIX, UNUSED_BUILD,
    VERSION, set_time,
};
pub use cancel::{cancel, cancelled, clear_cancel};
pub use changes::{Change, Kind, changes};
pub use fennec_dist::{Refused, private_folder};
pub use reach::test_keys;
pub use reached::{
    Defined, keep_what_functions_reach, keep_what_main_reaches, names_used, reached_by_main, reaches_into,
    what_main_reaches,
};
pub use snapshot::{FileRecord, Run, Snapshot};
pub use store::{WORK_KEPT, fennec_home, load, save, sweep_work, work_folder};
pub use traced::{TestGraph, TestRecord};
pub use tree::{definitions, tree_hash};
pub use unsaved::{kept, touched};
pub use verdict::{KitFile, KitState, Row, changed_bodies, item_span, rows};
