//! Timing runs and counting instructions. Each program runs several times, taking turns with
//! the others so they share whatever the machine is doing, and its median run counts.
//!
//! Instruction counts are what's compared with the targets: unlike time, they barely move when
//! the machine is busy, and they don't depend on how fast it is. Where the CPU's counters can
//! be read, `perf` counts. Where they can't, as on CI's virtual machines, Valgrind counts by
//! simulating, about 50 times slower. macOS's `time` counts on a Mac.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub(crate) use fennec_count::{Counter, Program};
use fennec_count::{Run, median};

/// One measured program: its median time, and what it printed.
#[derive(Clone, Debug)]
pub(crate) struct Timing {
    pub(crate) median: Duration,
    pub(crate) output: String,
}

/// Runs each program `runs` times, taking turns, and keeps each one's median time and count.
pub(crate) fn time_together(programs: &[Program], runs: usize) -> Result<Vec<Timing>, String> {
    let mut all: Vec<Vec<Run>> = programs.iter().map(|_| Vec::with_capacity(runs)).collect();
    for _ in 0..runs {
        for (program, runs) in programs.iter().zip(all.iter_mut()) {
            runs.push(program.run()?);
        }
    }
    let mut timings = Vec::with_capacity(programs.len());
    for runs in all {
        let mut times: Vec<Duration> = runs.iter().map(|run| run.took).collect();
        let Some(first) = runs.into_iter().next() else { continue };
        timings.push(Timing {
            median: median(&mut times, |a, b| (a + b) / 2).unwrap_or_default(),
            output: first.stdout,
        });
    }
    Ok(timings)
}

/// Builds the regular expression engine behind `std.re`, for a twin that runs on it, and gives
/// back the arguments that link it.
fn engine_for(source: &Path, out_dir: &Path) -> Result<Vec<String>, String> {
    let uses_it = std::fs::read_to_string(source).is_ok_and(|text| text.contains("fennec_re"));
    if !uses_it {
        return Ok(Vec::new());
    }
    let library = out_dir.join("libfennec_re.rlib");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .args(["--edition", "2024", "--crate-type", "rlib", "--crate-name", "fennec_re"])
        .args(OPTIMIZED)
        .args(twin_cpu())
        .arg("-o")
        .arg(&library)
        .arg("crates/re/src/lib.rs")
        .output()
        .map_err(|err| format!("couldn't run rustc: {err}"))?;
    if !output.status.success() {
        return Err(format!("crates/re didn't compile:\n{}", String::from_utf8_lossy(&output.stderr)));
    }
    Ok(vec!["--extern".to_owned(), format!("fennec_re={}", library.display())])
}

/// Whether a twin checks its arithmetic. Targets do, because Fennec does: it's the same work.
/// The unchecked numbers are kept only for reference.
#[derive(Clone, Copy)]
pub(crate) enum Overflow {
    Checked,
    Unchecked,
}

impl Overflow {
    fn flag(self) -> &'static str {
        match self {
            Overflow::Checked => "overflow-checks=on",
            Overflow::Unchecked => "overflow-checks=off",
        }
    }
}

/// How twins are optimized: as far as the compiler goes.
const OPTIMIZED: [&str; 8] =
    ["-C", "opt-level=3", "-C", "codegen-units=1", "-C", "panic=abort", "-C", "debug-assertions=no"];

/// The CPU level twins are built for: fixed, so a target doesn't depend on which machine pinned
/// it. On x86-64 that's v3, with VEX instructions, worth about 20 points on `mandelbrot` against
/// a twin built for the baseline. On 64-bit Arm the baseline already has them.
pub(crate) fn twin_cpu() -> &'static [&'static str] {
    if cfg!(target_arch = "x86_64") { &["-C", "target-cpu=x86-64-v3"] } else { &[] }
}

/// The version of the compiler that builds the twins, which targets depend on.
pub(crate) fn rustc_version() -> Result<String, String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output =
        Command::new(rustc).arg("--version").output().map_err(|err| format!("couldn't run rustc: {err}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Which allocator a twin allocates through. Targets use mimalloc, as Fennec's programs do, so the
/// two sides differ only in their own code (#2934). The system's is kept for reference only: on
/// `binary_trees` it took the twin from 200 M instructions to 607 M on an M5.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Allocator {
    Mimalloc,
    System,
}

/// mimalloc built for the twins, from `bench/twin-alloc` at the runtime's own versions, and the
/// arguments that let a twin name it. Each twin says `#[global_allocator]` under
/// `#[cfg(not(system_allocator))]`, so `--cfg system_allocator` builds it on the system's.
/// Built once for all the twins, with bitcode for their link-time optimization.
fn allocator_args(out_dir: &Path, allocator: Allocator) -> Result<Vec<String>, String> {
    static BUILT: std::sync::OnceLock<Result<PathBuf, String>> = std::sync::OnceLock::new();
    let deps = BUILT
        .get_or_init(|| {
            let target = std::path::absolute(out_dir.join("twin-alloc")).map_err(|err| err.to_string())?;
            let mut flags = vec!["-C", "embed-bitcode=yes", "-C", "codegen-units=1"];
            flags.extend(twin_cpu());
            let output = Command::new("cargo")
                .args([
                    "build",
                    "--release",
                    "--locked",
                    "--quiet",
                    "--manifest-path",
                    "bench/twin-alloc/Cargo.toml",
                ])
                .arg("--target-dir")
                .arg(&target)
                .env("RUSTFLAGS", flags.join(" "))
                .output()
                .map_err(|err| format!("couldn't run cargo: {err}"))?;
            if !output.status.success() {
                return Err(format!(
                    "the twins' mimalloc didn't build: {}",
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            Ok(target.join("release/deps"))
        })
        .clone()?;
    let library = std::fs::read_dir(&deps)
        .map_err(|err| format!("couldn't read {}: {err}", deps.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .find(|path| {
            path.file_name().is_some_and(|name| {
                let name = name.to_string_lossy();
                name.starts_with("libmimalloc-") && name.ends_with(".rlib")
            })
        })
        .ok_or_else(|| format!("no mimalloc library in {}", deps.display()))?;
    let mut args = vec![
        "--extern".to_owned(),
        format!("mimalloc={}", library.display()),
        "-L".to_owned(),
        format!("dependency={}", deps.display()),
        "--check-cfg".to_owned(),
        "cfg(system_allocator)".to_owned(),
    ];
    if allocator == Allocator::System {
        args.extend(["--cfg".to_owned(), "system_allocator".to_owned()]);
    }
    Ok(args)
}

/// Compiles a Rust twin, fully optimized, with link-time optimization across everything it uses.
pub(crate) fn build_twin(
    source: &Path,
    out_dir: &Path,
    checks: Overflow,
    allocator: Allocator,
) -> Result<PathBuf, String> {
    let name = source.file_stem().map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    let binary = match (checks, allocator) {
        (Overflow::Checked, Allocator::Mimalloc) => out_dir.join(name),
        (Overflow::Unchecked, Allocator::Mimalloc) => out_dir.join(format!("{name}.unchecked")),
        (Overflow::Checked, Allocator::System) => out_dir.join(format!("{name}.system")),
        (Overflow::Unchecked, Allocator::System) => out_dir.join(format!("{name}.unchecked.system")),
    };
    let mut engine = engine_for(source, out_dir)?;
    engine.extend(allocator_args(out_dir, allocator)?);
    let crate_name =
        binary.file_name().map_or_else(String::new, |name| name.to_string_lossy().replace('.', "_"));
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .args(["--edition", "2024", "-C", "lto=fat"])
        .args(OPTIMIZED)
        .args(twin_cpu())
        .args(["-C", checks.flag()])
        .args(engine)
        // A name like `dicts.std` isn't a crate's name, whatever its file is called.
        .args(["--crate-name", &crate_name])
        .arg("-o")
        .arg(&binary)
        .arg(source)
        .output()
        .map_err(|err| format!("couldn't run rustc: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "{} didn't compile:\n{}",
            source.display(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(binary)
}

#[cfg(test)]
mod overflow_tests {
    use super::Overflow;

    #[test]
    fn targets_are_built_with_overflow_checks() {
        assert_eq!(Overflow::Checked.flag(), "overflow-checks=on");
        assert_eq!(Overflow::Unchecked.flag(), "overflow-checks=off");
    }

    /// Every twin `build_twin` builds allocates through mimalloc, as Fennec's programs do, unless
    /// it's built on the system's for reference: a twin without it would be compared on another
    /// allocator than Fennec's, as every twin was before #2934.
    #[test]
    fn every_twin_allocates_as_fennec_does() {
        let bench = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench");
        let mut twins = vec![bench.join("startup/empty.rs")];
        for dir in ["kernels", "ops"] {
            for entry in std::fs::read_dir(bench.join(dir)).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|ext| ext == "rs") {
                    twins.push(path);
                }
            }
        }
        assert!(twins.len() > 50, "found only {} twins", twins.len());
        let declared = "#[cfg(not(system_allocator))]\n#[global_allocator]\nstatic ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;\n";
        for twin in &twins {
            let text = std::fs::read_to_string(twin).unwrap();
            assert!(text.contains(declared), "{} doesn't allocate through mimalloc", twin.display());
        }
    }
}
