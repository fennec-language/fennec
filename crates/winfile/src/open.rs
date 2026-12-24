use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::io::{AsHandle, AsRawHandle as _, BorrowedHandle, FromRawHandle as _};
use std::path::{Component, Path};

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_FOR_BACKUP_INTENT,
    FILE_SYNCHRONOUS_IO_NONALERT, FileFsDeviceInformation, NtCreateFile, NtQueryVolumeInformationFile,
};
use windows_sys::Wdk::System::SystemServices::{FILE_FS_DEVICE_INFORMATION, FILE_REMOTE_DEVICE};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, GENERIC_READ, HANDLE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE,
    STATUS_OBJECT_NAME_NOT_FOUND, STATUS_SUCCESS, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_NORMAL, FILE_DEVICE_DISK, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, SYNCHRONIZE,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

use crate::push_plain_name;

/// What a path is opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    /// Reading a file.
    Reading,
    /// Working in a folder, which nothing can rename or remove while it's held, as cap-std holds
    /// the folders it opens.
    Working,
    /// Looking at a file or a folder, without reading it.
    Looking,
}

/// `path` opened beneath the folder `folder` is held on, in one call that follows no link, whatever
/// is swapped in on the way: Windows itself refuses a lookup that meets one, and one started from a
/// folder's handle has no way up. A lookup that finds nothing by the last name fails with `NotFound`.
///
/// `None` is any other answer, for a way that goes a folder at a time to say: a link on the path, a
/// path that isn't plain names, a file where a folder was wanted or the other way round, or a
/// Windows from before this could be asked, which refuses the call. A folder on another machine is
/// one too: that machine would follow a link of its own on the path before Windows here saw it.
pub fn open_beneath(folder: &impl AsHandle, path: &Path, opened_for: For) -> Option<io::Result<File>> {
    let folder = folder.as_handle();
    let mut names = plain_path(path)?;
    if !on_a_disk_here(folder) {
        return None;
    }
    let length = u16::try_from(names.len() * size_of::<u16>()).ok()?;
    let names = UNICODE_STRING { Length: length, MaximumLength: length, Buffer: names.as_mut_ptr() };
    let looked_up = OBJECT_ATTRIBUTES {
        Length: u32::try_from(size_of::<OBJECT_ATTRIBUTES>()).ok()?,
        RootDirectory: folder.as_raw_handle(),
        ObjectName: &raw const names,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        SecurityDescriptor: std::ptr::null(),
        SecurityQualityOfService: std::ptr::null(),
    };
    let shared = FILE_SHARE_READ | FILE_SHARE_WRITE;
    let (access, shared, kind) = match opened_for {
        For::Reading => (GENERIC_READ, shared | FILE_SHARE_DELETE, FILE_NON_DIRECTORY_FILE),
        For::Working => (GENERIC_READ, shared, FILE_DIRECTORY_FILE | FILE_OPEN_FOR_BACKUP_INTENT),
        For::Looking => (0, shared | FILE_SHARE_DELETE, FILE_OPEN_FOR_BACKUP_INTENT),
    };
    let mut opened: HANDLE = std::ptr::null_mut();
    let mut status = IO_STATUS_BLOCK::default();
    #[expect(
        unsafe_code,
        reason = "`folder` is borrowed, so open, for the whole call; `looked_up` points at `names`, and it at \
                  the names, which all outlive the call and aren't written to; opening is always waited for, \
                  so Windows is done with them all when it returns; and a handle it gives is this file's alone"
    )]
    let (answer, opened) = unsafe {
        let answer = NtCreateFile(
            &raw mut opened,
            access | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            &raw const looked_up,
            &raw mut status,
            std::ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            shared,
            FILE_OPEN,
            kind | FILE_SYNCHRONOUS_IO_NONALERT,
            std::ptr::null(),
            0,
        );
        (answer, (answer == STATUS_SUCCESS).then(|| File::from_raw_handle(opened)))
    };
    match opened {
        Some(file) => Some(Ok(file)),
        None if answer == STATUS_OBJECT_NAME_NOT_FOUND => {
            Some(Err(io::Error::from_raw_os_error(ERROR_FILE_NOT_FOUND.cast_signed())))
        }
        None => None,
    }
}

/// A path's names with `\` between them, as this call takes them, if each is one plain name.
fn plain_path(path: &Path) -> Option<Vec<u16>> {
    let mut names = Vec::with_capacity(path.as_os_str().encode_wide().count());
    for part in path.components() {
        let Component::Normal(name) = part else { return None };
        if !names.is_empty() {
            names.push(u16::from(b'\\'));
        }
        push_plain_name(name, &mut names)?;
    }
    (!names.is_empty()).then_some(names)
}

/// Whether `folder` is on a disk of this machine's own.
fn on_a_disk_here(folder: BorrowedHandle<'_>) -> bool {
    let mut device = FILE_FS_DEVICE_INFORMATION::default();
    let mut status = IO_STATUS_BLOCK::default();
    let Ok(size) = u32::try_from(size_of::<FILE_FS_DEVICE_INFORMATION>()) else { return false };
    #[expect(
        unsafe_code,
        reason = "`folder` is borrowed, so open, for the whole call; `device` is Windows' own layout and `size` \
                  its size; and this call always waits for its answer, so Windows is done with both when it \
                  returns"
    )]
    let answer = unsafe {
        NtQueryVolumeInformationFile(
            folder.as_raw_handle(),
            &raw mut status,
            (&raw mut device).cast(),
            size,
            FileFsDeviceInformation,
        )
    };
    answer == STATUS_SUCCESS
        && device.DeviceType == FILE_DEVICE_DISK
        && device.Characteristics & FILE_REMOTE_DEVICE == 0
}

#[cfg(test)]
mod tests {
    use std::io::{ErrorKind, Read as _};
    use std::os::windows::fs::symlink_dir;
    use std::path::Path;

    use fennec_temp::Temp;

    use super::{For, open_beneath};
    use crate::tests::held;

    /// `a/b/f.txt` and a link to `b`, `a/link`, in a new folder.
    fn tree(name: &str) -> std::io::Result<Temp> {
        let at = Temp::folder(name)?;
        std::fs::create_dir_all(at.join("a/b"))?;
        std::fs::write(at.join("a/b/f.txt"), "in")?;
        symlink_dir("b", at.join("a/link"))?;
        Ok(at)
    }

    #[test]
    fn a_path_of_plain_names_is_opened_from_a_folders_handle() -> std::io::Result<()> {
        let at = tree("winfile-open")?;
        let folder = held(&at)?;
        for path in ["a/b/f.txt", "a\\b\\f.txt", "A/B/F.TXT", "a/./b//f.txt"] {
            let mut read = String::new();
            let opened = open_beneath(&folder, Path::new(path), For::Reading).transpose()?;
            assert!(opened.is_some_and(|mut file| file.read_to_string(&mut read).is_ok()), "{path}");
            assert_eq!(read, "in", "{path}");
        }
        for (path, is_folder) in [("a/b", true), ("a/b/f.txt", false)] {
            let looked = open_beneath(&folder, Path::new(path), For::Looking).transpose()?;
            let found = looked.map(|file| file.metadata()).transpose()?;
            assert_eq!(found.map(|found| found.is_dir()), Some(is_folder), "{path}");
        }
        for wanted in [For::Reading, For::Working, For::Looking] {
            let missing = open_beneath(&folder, Path::new("a/b/none.txt"), wanted);
            let kind = missing.and_then(Result::err).map(|err| err.kind());
            assert_eq!(kind, Some(ErrorKind::NotFound), "{wanted:?}");
        }
        Ok(())
    }

    #[test]
    fn a_link_a_way_up_or_an_odd_name_isnt_opened() -> std::io::Result<()> {
        let at = tree("winfile-not-opened")?;
        let folder = held(&at.join("a"))?;
        std::fs::write(at.join("outside.txt"), "outside")?;
        let whole = at.join("a/b/f.txt");
        let paths = [
            Path::new("link/f.txt"),
            Path::new("link"),
            Path::new("../outside.txt"),
            Path::new("b/../../outside.txt"),
            Path::new("b/f.txt/inside"),
            Path::new("b/f.txt:stream"),
            Path::new("b/f.txt."),
            Path::new("b/f.txt "),
            Path::new("gone/f.txt"),
            Path::new("."),
            Path::new(""),
            &whole,
        ];
        for path in paths {
            for wanted in [For::Reading, For::Working, For::Looking] {
                assert!(open_beneath(&folder, path, wanted).is_none(), "{} {wanted:?}", path.display());
            }
        }
        assert!(open_beneath(&folder, Path::new("b"), For::Reading).is_none());
        assert!(open_beneath(&folder, Path::new("b/f.txt"), For::Working).is_none());
        Ok(())
    }

    /// A folder held to work in stays where it is, so a path beneath it leads where it did.
    #[test]
    fn a_folder_worked_in_cant_be_moved() -> std::io::Result<()> {
        let at = tree("winfile-held")?;
        let folder = held(&at)?;
        let working = open_beneath(&folder, Path::new("a/b"), For::Working).transpose()?;
        assert!(working.is_some());
        assert!(std::fs::rename(at.join("a/b"), at.join("a/moved")).is_err());
        drop(working);
        std::fs::rename(at.join("a/b"), at.join("a/moved"))
    }
}
