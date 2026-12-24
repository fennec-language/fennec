use std::ffi::OsStr;
use std::fs::File;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::io::{AsHandle, AsRawHandle as _};

use windows_sys::Wdk::Storage::FileSystem::{
    FILE_RENAME_POSIX_SEMANTICS, FILE_RENAME_REPLACE_IF_EXISTS, FileRenameInformationEx, NtSetInformationFile,
};
use windows_sys::Win32::Foundation::{GENERIC_WRITE, HANDLE, STATUS_SUCCESS};
use windows_sys::Win32::Storage::FileSystem::DELETE;
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

/// How a file is opened to be written and then renamed by its handle: Windows counts a rename as
/// taking the old name away, which needs `DELETE`.
pub const ACCESS: u32 = GENERIC_WRITE | DELETE;

/// The most a name can hold, in the 16-bit units Windows counts, on every file system it has.
const LONGEST: usize = 255;

/// Windows' `FILE_RENAME_INFORMATION`, with room for the longest name.
#[repr(C)]
struct Renamed {
    flags: u32,
    folder: HANDLE,
    /// In bytes.
    name_length: u32,
    name: [u16; LONGEST],
}

/// Renames `file`, opened with [`ACCESS`], to `name` in the folder `folder` is held on, over any
/// file there, and says whether it did. When it didn't, nothing has changed, and a rename by path
/// may still do it, or say why not: a file system without this call, as a USB stick's FAT is, a
/// Windows from before it, or a name that isn't one plain name.
#[must_use]
pub fn rename_into(file: &File, folder: &impl AsHandle, name: &OsStr) -> bool {
    let mut renamed = Renamed {
        flags: FILE_RENAME_REPLACE_IF_EXISTS | FILE_RENAME_POSIX_SEMANTICS,
        folder: folder.as_handle().as_raw_handle(),
        name_length: 0,
        name: [0; LONGEST],
    };
    let Some(name_length) = plain_name(name, &mut renamed.name) else { return false };
    renamed.name_length = name_length;
    let Ok(size) = u32::try_from(size_of::<Renamed>()) else { return false };
    let mut status = IO_STATUS_BLOCK::default();
    #[expect(
        unsafe_code,
        reason = "both handles are borrowed, so open, for the whole call; `renamed` is laid out as Windows' \
                  own, and `size` is its size, which `name_length` is within; and this call always waits for \
                  its work, so Windows is done with it and with `status` when it returns"
    )]
    let done = unsafe {
        NtSetInformationFile(
            file.as_raw_handle(),
            &raw mut status,
            (&raw const renamed).cast(),
            size,
            FileRenameInformationEx,
        )
    };
    done == STATUS_SUCCESS
}

/// Writes `name` into `room` and gives its length in bytes, if it's one plain name. This call takes
/// a name as it's written, where a path's names are read first: `/` parts them, `:` starts a
/// stream's name, and a `.` or a space at the end is dropped.
fn plain_name(name: &OsStr, room: &mut [u16; LONGEST]) -> Option<u32> {
    let mut length = 0;
    let mut last = None;
    for unit in name.encode_wide() {
        if [0, u16::from(b'/'), u16::from(b'\\'), u16::from(b':')].contains(&unit) {
            return None;
        }
        *room.get_mut(length)? = unit;
        length += 1;
        last = Some(unit);
    }
    let last = last?;
    if last == u16::from(b'.') || last == u16::from(b' ') {
        return None;
    }
    u32::try_from(length * size_of::<u16>()).ok()
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs::{File, OpenOptions};
    use std::io::Write as _;
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::path::Path;

    use fennec_temp::Temp;

    use super::{ACCESS, LONGEST, rename_into};

    /// `FILE_FLAG_BACKUP_SEMANTICS`, without which Windows opens no folder.
    const FOLDERS_TOO: u32 = 0x0200_0000;

    fn held(folder: &Path) -> std::io::Result<File> {
        OpenOptions::new().read(true).custom_flags(FOLDERS_TOO).open(folder)
    }

    fn written(path: &Path, text: &str) -> std::io::Result<File> {
        let mut file = OpenOptions::new().write(true).create_new(true).access_mode(ACCESS).open(path)?;
        file.write_all(text.as_bytes())?;
        Ok(file)
    }

    #[test]
    fn a_file_is_renamed_into_its_folder_over_what_was_there() -> std::io::Result<()> {
        let at = Temp::folder("winfile-over")?;
        std::fs::create_dir(at.join("inner"))?;
        std::fs::write(at.join("inner/save.txt"), "old")?;
        let file = written(&at.join("inner/part"), "new")?;
        assert!(rename_into(&file, &held(&at.join("inner"))?, OsStr::new("save.txt")));
        drop(file);
        assert_eq!(std::fs::read_to_string(at.join("inner/save.txt"))?, "new");
        assert!(!at.join("inner/part").exists());
        // The folder's handle says where, not the file's own folder.
        let file = written(&at.join("inner/part"), "newer")?;
        assert!(rename_into(&file, &held(&at)?, OsStr::new("ünï.txt")));
        drop(file);
        assert_eq!(std::fs::read_to_string(at.join("ünï.txt"))?, "newer");
        Ok(())
    }

    #[test]
    fn a_rename_that_cant_be_done_changes_nothing() -> std::io::Result<()> {
        let at = Temp::folder("winfile-refused")?;
        std::fs::create_dir(at.join("taken"))?;
        std::fs::write(at.join("taken/inside.txt"), "kept")?;
        let file = written(&at.join("part"), "new")?;
        let folder = held(&at)?;
        let long = "x".repeat(LONGEST + 1);
        for name in ["", ".", "..", "taken", "a/b", "a\\b", "..\\up.txt", "a:b", "a.", "a ", "a\0b", &long] {
            assert!(!rename_into(&file, &folder, OsStr::new(name)), "{name:?}");
        }
        // Opened only to write, it can't be renamed.
        let mut plain = File::create(at.join("plain"))?;
        plain.write_all(b"plain")?;
        assert!(!rename_into(&plain, &folder, OsStr::new("other")));
        drop((file, plain));
        assert_eq!(std::fs::read_to_string(at.join("part"))?, "new");
        assert_eq!(std::fs::read_to_string(at.join("taken/inside.txt"))?, "kept");
        assert_eq!(std::fs::read_dir(&at)?.count(), 3);
        Ok(())
    }

    #[test]
    fn the_longest_name_there_is_can_be_given() -> std::io::Result<()> {
        let at = Temp::folder("winfile-long")?;
        let file = written(&at.join("part"), "new")?;
        let name = "n".repeat(LONGEST);
        assert!(rename_into(&file, &held(&at)?, OsStr::new(&name)));
        drop(file);
        let mut names = std::fs::read_dir(&at)?;
        assert_eq!(names.next().transpose()?.map(|entry| entry.file_name()), Some(name.into()));
        assert!(names.next().is_none());
        Ok(())
    }
}
