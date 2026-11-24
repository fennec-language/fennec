//! THROWAWAY: instruction counts at stage marks, appended to `$FENNEC_PROBE`. Never committed.
#![allow(unsafe_code)]

unsafe extern "C" {
    fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u8) -> i32;
}

pub(crate) fn instructions() -> u64 {
    let mut buffer = [0u8; 296];
    // SAFETY: rusage_info_v4 is 296 bytes; flavor 4 is RUSAGE_INFO_V4.
    let got = unsafe { proc_pid_rusage(std::process::id() as i32, 4, buffer.as_mut_ptr()) };
    if got != 0 {
        return 0;
    }
    u64::from_ne_bytes(buffer[248..256].try_into().unwrap())
}

pub(crate) fn mark(label: &str) {
    let Some(file) = std::env::var_os("FENNEC_PROBE") else { return };
    let line = format!("{} {} {} hashed={}\n", std::process::id(), instructions(), label, fennec_blake3::HASHED.load(std::sync::atomic::Ordering::Relaxed));
    use std::io::Write as _;
    if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = out.write_all(line.as_bytes());
    }
}
