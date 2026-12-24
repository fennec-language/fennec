//! Putting a file that's just been written in its place on Windows, by the handles its writer
//! already holds: the file's own, and its folder's.
//!
//! By their paths, which is all the standard library and cap-std offer, Windows is asked for the
//! folder's whole path from its handle, twice, and then finds both files again from the drive down.
//! That was half the time an `Fs` narrowed with `only` took to write a small file. By their handles
//! it takes one call, and nothing is looked up that something swapped in on the way could change.
//!
//! Every other system has nothing here: a rename there is by the folder's handle already.

#[cfg(windows)]
mod rename;

#[cfg(windows)]
pub use rename::{ACCESS, rename_into};
