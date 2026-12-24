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

fn text(seed: usize) -> Vec<u8> {
    let (mut x, mut out) = (seed as u64 * 7919 + 17, String::new());
    while out.len() < 2500 { x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); out += &format!("    let item{} = store.load({}, limit)?;\n", x >> 60, x >> 44); }
    out.into_bytes()
}
/// One pass over the tree in a process of its own, as a program does it.
fn main() {
    let what: u32 = std::env::args().nth(1).unwrap().parse().unwrap();
    let root = std::env::current_dir().unwrap().join("target/micro-tree");
    let rel = Path::new("target/micro-tree");
    let mut names = vec![];
    for a in ["engine", "server", "tools", "editor"] { for b in 0..4 {
        fs::create_dir_all(root.join(format!("{a}/part{b}"))).unwrap();
        for c in 0..6 { names.push((format!("{a}/part{b}"), format!("file{c}.src"))); }
    }}
    let texts: Vec<_> = (0..names.len()).map(text).collect();
    let ambient = cap_std::ambient_authority;
    let ro = FILE_SHARE_READ | FILE_SHARE_WRITE;
    let open_root = || Dir::open_ambient_dir(&root, ambient()).unwrap();
    let raw = |d: &Dir| d.as_handle().as_raw_handle() as HANDLE;
    let read = |mut x: fs::File| { let mut b = [0u8; 4096]; while x.read(&mut b).unwrap() > 0 {} };
    let s = Instant::now();
    if what == 40 { fn go(p: &Path) { for e in fs::read_dir(p).unwrap() { let e = e.unwrap(); if e.file_type().unwrap().is_dir() { go(&e.path()) } } } go(&root); }
    if what == 41 { fn go(p: &Path) { for e in fs::read_dir(p).unwrap() { let e = e.unwrap(); if fs::symlink_metadata(e.path()).unwrap().is_dir() { go(&e.path()) } } } go(&root); }
    if what == 42 { fn go(r: &Dir, p: &Path) { for e in r.read_dir(p).unwrap() { let e = e.unwrap(); let q = p.join(e.file_name()); if e.file_type().unwrap().is_dir() { go(r, &q) } } } go(&open_root(), Path::new(".")); }
    if what == 43 { fn go(r: &Dir, p: &Path) { for e in r.read_dir(p).unwrap() { let e = e.unwrap(); let q = p.join(e.file_name()); if r.symlink_metadata(&q).unwrap().is_dir() { go(r, &q) } } } go(&open_root(), Path::new(".")); }
    if what < 40 || what >= 50 { for ((d, f), data) in names.iter().zip(&texts) {
        let (p, b) = (rel.join(d).join(f), rel.join(d).join(format!("{f}.partial")));
        let create = |share: u32, access: u32| fs::OpenOptions::new().access_mode(access).write(true).create_new(true).share_mode(share).open(&b).unwrap();
        match what {
            10 => { fs::write(&b, data).unwrap(); fs::rename(&b, &p).unwrap(); }
            11 => { let mut x = create(4, GENERIC_WRITE); x.write_all(data).unwrap(); drop(x); fs::rename(&b, &p).unwrap(); }
            12 => { let mut x = create(4, GENERIC_WRITE); x.write_all(data).unwrap(); fs::rename(&b, &p).unwrap(); }
            13 => { let m = fs::metadata(&p).unwrap(); let mut x = create(4, GENERIC_WRITE); x.set_permissions(m.permissions()).unwrap(); x.write_all(data).unwrap(); fs::rename(&b, &p).unwrap(); }
            14 => { fs::symlink_metadata(&p).unwrap(); fs::metadata(&p).unwrap(); let m = fs::metadata(&p).unwrap(); let mut x = create(4, GENERIC_WRITE); x.set_permissions(m.permissions()).unwrap(); x.write_all(data).unwrap(); fs::rename(&b, &p).unwrap(); }
            15 => { fs::symlink_metadata(&p).unwrap(); let mut x = create(4, GENERIC_WRITE); x.write_all(data).unwrap(); fs::rename(&b, &p).unwrap(); }
            16 => { fs::symlink_metadata(&p).unwrap(); let mut x = create(4, GENERIC_WRITE); x.write_all(data).unwrap(); drop(x); fs::rename(&b, &p).unwrap(); }
            17 => { let r = Dir::open_ambient_dir(rel.join(d), ambient()).unwrap(); let mut x = create(4, GENERIC_WRITE | DELETE); x.write_all(data).unwrap(); rename_by_handle(&x, raw(&r), f).unwrap(); }
            20 | 21 | 22 => {
                let r = open_root(); let here = r.open_dir(d).unwrap();
                let m = here.symlink_metadata(f).unwrap();
                let mut o = cap_std::fs::OpenOptions::new(); o.write(true).create_new(true); { use cap_std::fs::OpenOptionsExt as _; o.share_mode(4); }
                let part = format!("{f}.partial");
                let mut x = here.open_with(&part, &o).unwrap().into_std();
                if what == 20 { let mut q = x.metadata().unwrap().permissions(); q.set_readonly(m.permissions().readonly()); x.set_permissions(q).unwrap(); }
                x.write_all(data).unwrap();
                if what == 22 { drop(x); }
                here.rename(&part, &here, f).unwrap();
            }
            23 | 24 => {
                let r = open_root(); let here = nt(raw(&r), d, GENERIC_READ, ro, FILE_OPEN, FILE_DIRECTORY_FILE).unwrap();
                let h = here.as_raw_handle() as HANDLE;
                let _ = nt(h, f, 0, 7, FILE_OPEN, 0).unwrap().metadata().unwrap();
                let mut x = nt(h, &format!("{f}.partial"), GENERIC_WRITE | DELETE, 4, FILE_CREATE, FILE_NON_DIRECTORY_FILE).unwrap();
                x.write_all(data).unwrap();
                rename_by_handle(&x, h, f).unwrap();
            }
            50..=59 => {
                let r = open_root();
                let one = matches!(what, 54 | 57);
                let here = if one { Dir::from_std_file(nt(raw(&r), d, GENERIC_READ, ro, FILE_OPEN, FILE_DIRECTORY_FILE).unwrap()) } else { r.open_dir(d).unwrap() };
                if what == 50 { continue; }
                let _ = here.symlink_metadata(f).unwrap();
                if what == 51 { continue; }
                let part = format!("{f}.partial");
                let mut x = if what == 55 { nt(raw(&here), &part, GENERIC_WRITE | DELETE, 4, FILE_CREATE, FILE_NON_DIRECTORY_FILE).unwrap() } else {
                    let mut o = cap_std::fs::OpenOptions::new(); o.write(true).create_new(true); { use cap_std::fs::OpenOptionsExt as _; o.share_mode(4); }
                    here.open_with(&part, &o).unwrap().into_std() };
                x.write_all(data).unwrap();
                match what {
                    52 => { drop(x); fs::remove_file(&b).unwrap(); }
                    53 => { drop(here); drop(r); fs::rename(&b, &p).unwrap(); }
                    54 => here.rename(&part, &here, f).unwrap(),
                    55 => rename_by_handle(&x, raw(&here), f).unwrap(),
                    56 | 57 => { let file = here.into_std_file(); let at = winx::file::get_file_path(&file).unwrap(); fs::rename(at.join(&part), at.join(f)).unwrap(); }
                    58 => fs::rename(&b, &p).unwrap(),
                    _ => { drop(r); let at = fs::canonicalize(rel.join(d)).unwrap(); drop(here); fs::rename(at.join(&part), at.join(f)).unwrap(); }
                }
            }
            30 => read(fs::File::open(&p).unwrap()),
            31 => read(open_root().open(format!("{d}/{f}")).unwrap().into_std()),
            32 => { let r = open_root(); read(nt(raw(&r), &format!("{d}/{f}"), GENERIC_READ, 7, FILE_OPEN, FILE_NON_DIRECTORY_FILE).unwrap()) }
            33 => { let x = open_root().open(format!("{d}/{f}")).unwrap().into_std(); assert!(!x.metadata().unwrap().is_dir()); read(x) }
            _ => {}
        }
    }}
    println!("{}", s.elapsed().as_secs_f64() * 1e3);
    let _: Option<(BTreeMap<u8, u8>, PathBuf)> = None;
}
