//! Working beneath a folder on Windows by the handle held on it, in one call each: opening a path,
//! and putting a file that's just been written in its place. An `Fs` narrowed with `only` does all
//! it does through its folder's handle, so nothing swapped in on the way can lead it outside.
//!
//! The standard library has no such calls. cap-std, which the narrowed `Fs` is built on, opens a
//! path's folders one at a time, and renames by whole paths, asking Windows for the folder's from its
//! handle twice: writing a small file two folders down took three times as long as it does this way,
//! and reading one twice as long. Where a call here gives no answer, cap-std's way still does.
//!
//! Every other system has nothing here.

#[cfg(windows)]
mod open;
#[cfg(windows)]
mod rename;

#[cfg(windows)]
pub use open::{For, open_beneath};
#[cfg(windows)]
pub use rename::{ACCESS, rename_into};

/// The most a name can hold, in the 16-bit units Windows counts, on every file system it has.
#[cfg(windows)]
const LONGEST: usize = 255;

/// Puts `name` at the end of `names`, if it's one plain name. These calls take a name as it's
/// written, where a path's names are read first: `/` parts them, `:` starts a stream's name, and a
/// `.` or a space at the end is dropped.
#[cfg(windows)]
fn push_plain_name(name: &std::ffi::OsStr, names: &mut Vec<u16>) -> Option<()> {
    use std::os::windows::ffi::OsStrExt as _;
    let start = names.len();
    for unit in name.encode_wide() {
        if [0, u16::from(b'/'), u16::from(b'\\'), u16::from(b':')].contains(&unit) {
            return None;
        }
        names.push(unit);
    }
    let given = names.get(start..)?;
    let last = *given.last()?;
    (given.len() <= LONGEST && last != u16::from(b'.') && last != u16::from(b' ')).then_some(())
}

#[cfg(all(test, windows))]
mod tests {
    use std::fs::{File, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::path::Path;

    /// `FILE_FLAG_BACKUP_SEMANTICS`, without which Windows opens no folder.
    const FOLDERS_TOO: u32 = 0x0200_0000;

    /// A folder's own handle.
    pub(crate) fn held(folder: &Path) -> std::io::Result<File> {
        OpenOptions::new().read(true).custom_flags(FOLDERS_TOO).open(folder)
    }
}
