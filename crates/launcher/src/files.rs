//! What a toolchain was installed with, kept in its folder as `files`, so what's there can be held
//! to it later. The signed manifest names the archive, which isn't kept, so this is what the files
//! unpacked from it are checked against: a line each, its hash, its size and its path in the folder,
//! with `/` between the path's parts.
//!
//! A command checks each file is there at its size, which costs a look at each and reads none:
//! a file gone, cut short or swapped for one of another size isn't run. `fennec toolchain install`
//! reads each and holds it to its hash too, and installs again over what isn't whole.

use std::fmt::Write as _;
use std::path::Path;

use crate::unpack::Entry;

/// The file in a toolchain's folder that lists what it was installed with.
pub(crate) const LISTED: &str = "files";

/// The list of the files `entries` writes.
pub(crate) fn listed(entries: &[Entry]) -> String {
    let mut text = String::new();
    for entry in entries {
        if let Some(bytes) = &entry.bytes {
            let path: Vec<String> =
                entry.path.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
            let _ =
                writeln!(text, "{} {} {}", fennec_blake3::hash(bytes).to_hex(), bytes.len(), path.join("/"));
        }
    }
    text
}

/// What a check of a toolchain's folder against its list found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// Every file listed is there as it was installed.
    Whole,
    /// There's no list: it was installed before one was kept, so it can't be checked.
    Unlisted,
    /// This file, by its path in the folder, isn't as it was installed.
    Changed(String),
}

/// Checks the toolchain at `folder` against what it was installed with: each file there at its
/// size, and with `hashed` its bytes too.
pub(crate) fn check(folder: &Path, hashed: bool) -> Found {
    let Ok(text) = std::fs::read_to_string(folder.join(LISTED)) else {
        return Found::Unlisted;
    };
    for line in text.lines() {
        let mut parts = line.splitn(3, ' ');
        let (Some(hash), Some(size), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            return Found::Changed(LISTED.to_owned());
        };
        let at = folder.join(path);
        let as_installed = match std::fs::metadata(&at) {
            Ok(metadata) if metadata.is_file() && size.parse() == Ok(metadata.len()) => {
                !hashed || std::fs::read(&at).is_ok_and(|bytes| fennec_blake3::hash(&bytes).to_hex() == hash)
            }
            _ => false,
        };
        if !as_installed {
            return Found::Changed(path.to_owned());
        }
    }
    Found::Whole
}
