#![allow(clippy::all)]
use std::{collections::BTreeMap, fs, io::{Read, Write}, path::{Path, PathBuf}, time::Instant};
use std::os::windows::{fs::{MetadataExt, OpenOptionsExt}, io::{AsRawHandle, FromRawHandle, AsHandle}};
use cap_std::fs::Dir;
use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*, System::IO::IO_STATUS_BLOCK};
use windows_sys::Wdk::{Foundation::OBJECT_ATTRIBUTES, Storage::FileSystem::*};

const DONT_REPARSE: u32 = 0x1000;
fn nt(root: HANDLE, name: &str, access: u32, share: u32, how: u32, opts: u32) -> Result<fs::File, i32> {
    let mut w: Vec<u16> = name.encode_utf16().map(|c| if c == 47 { 92 } else { c }).collect();
    let u = UNICODE_STRING { Length: (w.len() * 2) as u16, MaximumLength: (w.len() * 2) as u16, Buffer: w.as_mut_ptr() };
    let a = OBJECT_ATTRIBUTES { Length: size_of::<OBJECT_ATTRIBUTES>() as u32, RootDirectory: root, ObjectName: &u, Attributes: OBJ_CASE_INSENSITIVE as u32 | DONT_REPARSE, SecurityDescriptor: std::ptr::null(), SecurityQualityOfService: std::ptr::null() };
    let mut h: HANDLE = std::ptr::null_mut();
    let mut io: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
    let s = unsafe { NtCreateFile(&mut h, access | SYNCHRONIZE | FILE_READ_ATTRIBUTES, &a, &mut io, std::ptr::null(), FILE_ATTRIBUTE_NORMAL, share, how, opts | FILE_SYNCHRONOUS_IO_NONALERT, std::ptr::null(), 0) };
    if s == 0 { Ok(unsafe { fs::File::from_raw_handle(h as _) }) } else { Err(s) }
}
fn rename_by_handle(f: &fs::File, root: HANDLE, name: &str) -> Result<(), i32> {
    let w: Vec<u16> = name.encode_utf16().collect();
    let mut buf = vec![0u64; (24 + w.len() * 2 + 15) / 8];
    let p = buf.as_mut_ptr() as *mut u8;
    let mut io: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
    unsafe {
        *(p as *mut u32) = 0x1 | 0x2; // REPLACE_IF_EXISTS | POSIX_SEMANTICS
        *(p.add(8) as *mut HANDLE) = root;
        *(p.add(16) as *mut u32) = (w.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(w.as_ptr(), p.add(20) as *mut u16, w.len());
        let s = NtSetInformationFile(f.as_raw_handle() as _, &mut io, p as _, (20 + w.len() * 2).max(24) as u32, 65); // FileRenameInformationEx
        if s == 0 { Ok(()) } else { Err(s) }
    }
}
fn main() {
    let root = std::env::current_dir().unwrap().join("target/micro-tree");
    let _ = fs::remove_dir_all(&root);
    let data = vec![b'x'; 2500];
    let mut names = vec![];
    for a in ["engine", "server", "tools", "editor"] { for b in 0..4 {
        fs::create_dir_all(root.join(format!("{a}/part{b}"))).unwrap();
        for c in 0..6 { names.push((format!("{a}/part{b}"), format!("file{c}.src"))); }
    }}
    let mut t: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    let ro = FILE_SHARE_READ | FILE_SHARE_WRITE;
    for turn in 0..25 {
        macro_rules! time { ($n:expr, |$d:ident, $f:ident, $dir:ident, $h:ident| $body:expr) => {{
            // Handles needed are opened outside the time.
            let hold: Vec<(Dir, fs::File)> = names.iter().map(|(d, _)| (Dir::open_ambient_dir(root.join(d), cap_std::ambient_authority()).unwrap(), fs::File::create(root.join("spare")).unwrap())).collect();
            let s = Instant::now();
            for (($d, $f), ($dir, _)) in names.iter().zip(&hold) { let $h = $dir.as_handle().as_raw_handle() as HANDLE; let _ = ($d, $f, $dir, $h); $body; }
            t.entry($n).or_default().push(s.elapsed().as_secs_f64() * 1e6 / 96.0);
        }}}
        let dirs = || Dir::open_ambient_dir(&root, cap_std::ambient_authority()).unwrap();
        for new in [true, false] {
            let fresh = || if new { for (d, f) in &names { let _ = fs::remove_file(root.join(d).join(f)); } };
            fresh();
            let n = if new { "A1 new: std write+rename (Rust's)" } else { "B1 old: std write+rename (Rust's)" };
            time!(n, |d, f, dir, h| { let p = root.join(d).join(f); let b = root.join(d).join(format!("{f}.partial")); fs::write(&b, &data).unwrap(); fs::rename(&b, &p).unwrap(); });
            fresh();
            let n = if new { "A2 new: std create+write+close, no rename" } else { "B2 old: std look at target" };
            if new { time!(n, |d, f, dir, h| { fs::write(root.join(d).join(f), &data).unwrap(); }); } else { time!(n, |d, f, dir, h| { fs::symlink_metadata(root.join(d).join(f)).unwrap(); }); }
            fresh();
            if new { time!("A3 new: std look at nothing", |d, f, dir, h| { let _ = fs::symlink_metadata(root.join(d).join(f)); }); }
            let n = if new { "A4 new: cap beside folder handle: create+write" } else { "B4 old: cap beside folder handle: create+write" };
            let mut o = cap_std::fs::OpenOptions::new(); o.write(true).create_new(true); { use cap_std::fs::OpenOptionsExt as _; o.share_mode(4); }
            time!(n, |d, f, dir, h| { let mut x = dir.open_with(format!("{f}.partial"), &o).unwrap(); x.write_all(&data).unwrap(); });
            let n = if new { "A5 new: cap rename" } else { "B5 old: cap rename" };
            time!(n, |d, f, dir, h| { dir.rename(format!("{f}.partial"), dir, f).unwrap(); });
            fresh();
            for (d, f) in &names { fs::write(root.join(d).join(format!("{f}.partial")), &data).unwrap(); }
            let n = if new { "A6 new: std rename" } else { "B6 old: std rename" };
            time!(n, |d, f, dir, h| { fs::rename(root.join(d).join(format!("{f}.partial")), root.join(d).join(f)).unwrap(); });
            fresh();
            let n = if new { "A7 new: one-call create+write+rename by handle, close" } else { "B7 old: one-call create+write+rename by handle, close" };
            time!(n, |d, f, dir, h| { let mut x = nt(h, &format!("{f}.partial"), GENERIC_WRITE | DELETE, 4, FILE_CREATE, FILE_NON_DIRECTORY_FILE).unwrap(); x.write_all(&data).unwrap(); rename_by_handle(&x, h, f).unwrap(); });
            fresh();
            let n = if new { "A8 new: std create with DELETE+write+rename by handle, close" } else { "B8 old: std create with DELETE+write+rename by handle, close" };
            time!(n, |d, f, dir, h| { let mut x = fs::OpenOptions::new().access_mode(GENERIC_WRITE | DELETE).write(true).create_new(true).share_mode(4).open(root.join(d).join(format!("{f}.partial"))).unwrap(); x.write_all(&data).unwrap(); rename_by_handle(&x, h, f).unwrap(); });
        }
        time!("C1 open the root folder (cap)", |d, f, dir, h| { dirs(); });
        let r = dirs(); let rh = r.as_handle().as_raw_handle() as HANDLE;
        time!("C2 open folder/part from the root (cap)", |d, f, dir, h| { r.open_dir(d).unwrap(); });
        time!("C3 the same in one call", |d, f, dir, h| { nt(rh, d, GENERIC_READ, ro, FILE_OPEN, FILE_DIRECTORY_FILE).unwrap(); });
        time!("C4 path of a folder's handle", |d, f, dir, h| { winx::file::get_file_path(&dir.try_clone().unwrap().into_std_file()).unwrap(); });
        time!("C5 clone of a folder's handle", |d, f, dir, h| { dir.try_clone().unwrap(); });
        time!("C6 look at a file from its folder (cap)", |d, f, dir, h| { dir.symlink_metadata(f).unwrap(); });
        time!("C7 look at nothing from its folder (cap)", |d, f, dir, h| { let _ = dir.symlink_metadata("nothing.src"); });
        let read = |mut x: fs::File| { let mut b = [0u8; 4096]; while x.read(&mut b).unwrap() > 0 {} };
        time!("D1 std open+read+close", |d, f, dir, h| { read(fs::File::open(root.join(d).join(f)).unwrap()); });
        time!("D2 std open+metadata+read+close", |d, f, dir, h| { let x = fs::File::open(root.join(d).join(f)).unwrap(); let _ = x.metadata().unwrap().file_attributes(); read(x); });
        time!("D3 cap open from the root+read", |d, f, dir, h| { read(r.open(format!("{d}/{f}")).unwrap().into_std()); });
        time!("D4 one-call open from the root+read", |d, f, dir, h| { read(nt(rh, &format!("{d}/{f}"), GENERIC_READ, 7, FILE_OPEN, FILE_NON_DIRECTORY_FILE).unwrap()); });
        time!("D5 one-call open from its folder+read", |d, f, dir, h| { read(nt(h, f, GENERIC_READ, 7, FILE_OPEN, FILE_NON_DIRECTORY_FILE).unwrap()); });
        time!("E1 std list a folder of 6", |d, f, dir, h| { for e in fs::read_dir(root.join(d)).unwrap() { e.unwrap().file_type().unwrap(); } });
        time!("E2 cap list a folder of 6 from its handle", |d, f, dir, h| { for e in dir.entries().unwrap() { e.unwrap().file_type().unwrap(); } });
        time!("E3 cap list a folder of 6 from the root", |d, f, dir, h| { for e in r.read_dir(d).unwrap() { e.unwrap().file_type().unwrap(); } });
        let _ = turn;
    }
    // What a link on the way answers in one call.
    let _ = std::os::windows::fs::symlink_dir(root.join("engine"), root.join("link"));
    let r = Dir::open_ambient_dir(&root, cap_std::ambient_authority()).unwrap(); let rh = r.as_handle().as_raw_handle() as HANDLE;
    println!("link on the way {:x?}", nt(rh, "link/part0/file0.src", GENERIC_READ, 7, FILE_OPEN, 0).map(|_| ()).map_err(|e| e as u32));
    println!("link at the end {:x?}", nt(rh, "link", GENERIC_READ, 7, FILE_OPEN, 0).map(|_| ()).map_err(|e| e as u32));
    println!("up {:x?}", nt(rh, "engine/../server", GENERIC_READ, 7, FILE_OPEN, 0).map(|_| ()).map_err(|e| e as u32));
    println!("a folder as a file {:x?}", nt(rh, "engine", GENERIC_READ, 7, FILE_OPEN, FILE_NON_DIRECTORY_FILE).map(|_| ()).map_err(|e| e as u32));
    for (k, mut v) in t { v.sort_by(f64::total_cmp); println!("{k:62} best {:7.1} us  middle {:7.1} us", v[0], v[v.len() / 2]); }
    let _: (&Path, PathBuf) = (Path::new(""), PathBuf::new());
}
