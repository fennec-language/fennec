//! Starting a compiled executable. Its C `main` hands over the program it carries, a word
//! at a time, then calls `run`, which runs the program's native entry point on a big stack
//! and reports what happened the way `fennec run` does.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::io::{BufRead, Read, Write};

use fennec_syntax::Sources;

use super::codec::Image;
use super::{State, heap, with};
use crate::fakes::{TestCapabilities, TestWorld};

/// The stack an executable's program runs on, which `on_big_stack` finds it. It's only reserved, not
/// used, until calls nest deeply.
/// It's the most macOS's linker gives on arm64, and no more elsewhere: GitHub's Linux machines run
/// a monitor that slows a program down for its first 30 ms when it reserves 1 GB.
pub const STACK_BYTES: usize = 1 << 29;

/// How much of the stack native calls may use, which leaves as much for the runtime they call.
const NATIVE_STACK_BYTES: usize = STACK_BYTES / 2;

/// What ends the process at once, which the runtime library provides.
static STOP: std::sync::OnceLock<fn(i32)> = std::sync::OnceLock::new();

thread_local! {
    /// The program's bytes, as they're handed over.
    static IMAGE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// What renders a failure in the program running here.
    static SOURCES: RefCell<Option<Sources>> = const { RefCell::new(None) };
    /// The text of each string literal native code asks for by number.
    static LITERALS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The numbers of the tests a test executable has left to run, the next one last.
    static TESTS: RefCell<Vec<i64>> = const { RefCell::new(Vec::new()) };
    /// The numbers of the flags set by the test just run.
    static RAN: RefCell<Vec<i64>> = const { RefCell::new(Vec::new()) };
}

/// The first room the program's bytes get: most programs fit, so they come over with no copying
/// as they grow, which early in a process costs a fresh allocator page each time.
const IMAGE_ROOM: usize = 64 << 10;

/// The next eight bytes of the program the executable carries.
pub extern "C" fn image(word: i64) {
    IMAGE.with_borrow_mut(|bytes| {
        if bytes.capacity() == 0 {
            bytes.reserve(IMAGE_ROOM);
        }
        bytes.extend_from_slice(&word.to_le_bytes());
    });
}

/// Runs the program handed over, `length` bytes of it, by calling `entry` with the lowest
/// address its stack may grow to. Prints what it printed, and the failure if it failed.
/// Gives back the process's exit code.
pub fn run(entry: extern "C" fn(i64), length: i64, stop: fn(i32)) -> i32 {
    #[cfg(unix)]
    if let Err(why) = hold_standard_files() {
        return report(
            b"",
            &format!("error: couldn't open /dev/null in place of a closed standard file: {why}\n"),
        );
    }
    // A test build's `FENNEC_FAULTS` that can't be read stops the run before any of it, so a test
    // never runs believing it put a failure in. A runtime that ships has none to read.
    if let Err(why) = crate::stdlib::faults::checked() {
        let _ = std::io::stderr().write_all(format!("{why}\n").as_bytes());
        return 2;
    }
    // Standard output's buffer is made on its first use, and on macOS each output's lock on its
    // first taking: made now, running out of memory later writes what was printed and says so
    // without allocating (`out_of_memory`).
    drop(std::io::stdout().lock());
    drop(std::io::stderr().lock());
    let bytes = program_handed_over(length, stop);
    match on_big_stack(|| execute(entry, &bytes)) {
        Ok((output, failure)) => report(&output, &failure),
        Err(why) => report(b"", &format!("error: {why}\n")),
    }
}

/// Runs `work` on a stack of `STACK_BYTES`, giving back what it gave, or why it couldn't.
///
/// `fennec build` links every executable for macOS with a main thread that has one, so it runs here.
#[cfg(target_os = "macos")]
fn on_big_stack<R>(work: impl FnOnce() -> R) -> Result<R, String> {
    unless_it_panics(work)
}

/// Runs `work` on a stack of `STACK_BYTES`, giving back what it gave, or why it couldn't.
///
/// The main thread's own stack is the system's, 8 MB as a rule, so this thread moves to one made
/// here for as long as `work` runs. Starting a thread that has one takes 0.1 ms longer, a sixth of a
/// hello-world's time.
#[cfg(all(target_os = "linux", not(feature = "sanitize")))]
fn on_big_stack<R>(work: impl FnOnce() -> R) -> Result<R, String> {
    let stack = corosensei::stack::DefaultStack::new(STACK_BYTES)
        .map_err(|err| format!("couldn't make the program's stack: {err}"))?;
    // No panic may leave the stack, as corosensei is built, so what catches one is on it too.
    corosensei::on_stack(stack, || unless_it_panics(work))
}

/// Runs `work` on a stack of `STACK_BYTES`, giving back what it gave, or why it couldn't.
///
/// On Windows the main thread's stack is the system's, so a thread is started that has one. On
/// Linux it's how a sanitizer knows which stack is running.
#[cfg(not(any(target_os = "macos", all(target_os = "linux", not(feature = "sanitize")))))]
fn on_big_stack<R: Send>(work: impl FnOnce() -> R + Send) -> Result<R, String> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(STACK_BYTES)
            .spawn_scoped(scope, || unless_it_panics(work))
            .map_err(|err| format!("couldn't start the program's thread: {err}"))?
            .join()
            .unwrap_or_else(|_| Err(STOPPED.to_owned()))
    })
}

/// What's said of a program whose runtime panicked.
const STOPPED: &str = "the program stopped unexpectedly";

/// What `work` gives back, or that it stopped if it panics.
fn unless_it_panics<R>(work: impl FnOnce() -> R) -> Result<R, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).map_err(|_| STOPPED.to_owned())
}

/// Opens `/dev/null` in place of standard input, output and error where the program was started with
/// one closed, as by `program >&-`. The system gives the next file opened the lowest number that's
/// free, so the first file the program wrote would be standard output too, and what it prints would
/// go in among the file's own text. Rust does this before its own `main`, which a compiled
/// executable doesn't have.
#[cfg(unix)]
fn hold_standard_files() -> std::io::Result<()> {
    use std::os::fd::{AsFd, IntoRawFd};
    let closed = |file: &dyn AsFd| rustix::io::fcntl_getfd(file.as_fd()).is_err();
    let (input, output, error) = (std::io::stdin(), std::io::stdout(), std::io::stderr());
    for file in [&input as &dyn AsFd, &output, &error] {
        if closed(file) {
            // The lowest number that's free is this one's: those before it are open by now. It
            // stays open, and a program this one runs gets it too.
            let null = rustix::fs::open("/dev/null", rustix::fs::OFlags::RDWR, rustix::fs::Mode::empty())?;
            let _ = null.into_raw_fd();
        }
    }
    Ok(())
}

/// The program handed over, `length` bytes of it, ready for workers to start from. They share it
/// with this thread, so it's never copied.
fn program_handed_over(length: i64, stop: fn(i32)) -> std::sync::Arc<Vec<u8>> {
    let _ = STOP.set(stop);
    super::write_kept_output_on_panic();
    #[cfg(unix)]
    crate::signals::ignore_broken_pipes();
    let mut bytes = IMAGE.take();
    bytes.truncate(usize::try_from(length).unwrap_or(0));
    let bytes = std::sync::Arc::new(bytes);
    // Each worker `parallel` runs on starts a runtime of its own, holding the program.
    let program = std::sync::Arc::clone(&bytes);
    super::parallel::set_worker_setup(Box::new(move || {
        if let Some(Image { sources, tables, .. }) = Image::from_bytes(&program) {
            // What it prints goes straight out: `parallel`'s output follows real call order.
            super::start(tables, live_inputs());
            heap::share_abandons();
            // A worker can end the program itself, and has to say where.
            SOURCES.set(Some(sources));
        }
    }));
    bytes
}

/// The process's arguments, its own name first. Rust's library reads them where the C library
/// hands them over, which musl does only for Rust's own `main`, and a Fennec program's `main` is
/// its own: so a program linked on its own with musl, as every Linux build from a release is,
/// reads them where Linux keeps them instead. A `str` is UTF-8 text and a file's name needn't be,
/// so what isn't shows `�` in one, as it does in an environment variable, where Rust's `args`
/// panics.
fn arguments() -> Vec<String> {
    let given: Vec<String> = std::env::args_os().map(|given| given.to_string_lossy().into_owned()).collect();
    #[cfg(target_os = "linux")]
    if given.is_empty()
        && let Ok(line) = std::fs::read("/proc/self/cmdline")
    {
        let line = line.strip_suffix(&[0]).unwrap_or(&line);
        return line
            .split(|byte| *byte == 0)
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect();
    }
    given
}

/// What the process was handed from outside, for a thread of it to run with: every thread sees
/// the same arguments and reads the same standard input.
fn live_inputs() -> crate::Inputs {
    let mut arguments = arguments().into_iter();
    crate::Inputs {
        live: true,
        program: program_name(arguments.next().unwrap_or_default()),
        arguments: arguments.collect(),
        stdin: Box::new(StdinLines::default()),
    }
}

/// What `args.program` says. `fennec run` starts a program it built for the run, and where it can't
/// set the name a process sees, it says it this way, for that one executable: what the program
/// starts in turn gets the variable too, and goes by its own name.
fn program_name(own: String) -> String {
    let told = std::env::var("FENNEC_RUN_AS").ok();
    match told.as_deref().and_then(|told| told.split_once('|')) {
        Some((executable, program)) if executable == own => program.to_owned(),
        _ => own,
    }
}

/// The process's standard input for one thread. It takes a line at a time, so a thread never holds
/// more than the line it's reading, and no line is lost to the threads reading after it.
#[derive(Default)]
pub(super) struct StdinLines {
    line: Vec<u8>,
    read: usize,
}

impl Read for StdinLines {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        let count = self.fill_buf()?.read(bytes)?;
        self.consume(count);
        Ok(count)
    }
}

impl BufRead for StdinLines {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.read >= self.line.len() {
            self.line.clear();
            self.read = 0;
            crate::inputs::line_waiting_here(&mut self.line)?;
        }
        Ok(self.line.get(self.read..).unwrap_or_default())
    }

    fn consume(&mut self, count: usize) {
        self.read += count;
    }
}

/// Starts running a test executable's tests: those whose numbers are its arguments, in turn. A
/// failure stays for `test_done` to say, rather than ending the program.
pub fn tests_start() {
    SOURCES.take();
    let mut numbers: Vec<i64> =
        arguments().into_iter().skip(1).filter_map(|number| number.parse().ok()).collect();
    numbers.reverse();
    TESTS.set(numbers);
    end_with_fennec();
}

/// Ends a test executable when the `fennec` that started it has gone, since a test may never end by
/// itself. `fennec` holds the other end of its standard input and writes nothing to it, so a read
/// of it is over when `fennec` is, however it went. A `fennec test` stopped by `timeout` or an
/// editor left a test that loops for good running, on a processor of its own.
///
/// Where the system won't start the thread, the tests run as they are.
fn end_with_fennec() {
    if std::env::var_os("FENNEC_TESTS_HELD").is_none() {
        return;
    }
    let _ = std::thread::Builder::new().spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        end_at_once(1);
    });
}

/// The number of the next test to run, or -1 when they've all run.
pub fn next_test_number() -> i64 {
    TESTS.with_borrow_mut(Vec::pop).unwrap_or(-1)
}

/// Notes that the test just run set the flag with this number: its function ran.
pub fn test_ran(flag: i64) {
    RAN.with_borrow_mut(|ran| ran.push(flag));
}

thread_local! {
    /// Whether an attempt of a property test's shrinking failed since it was last asked.
    static ATTEMPT_FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// What a failed property test's simplest failing input was, as text.
    static FAILED_FOR: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// `fennec_aot_attempt_failed()`: an attempt of a property test's shrinking failed, so its failure
/// is cleared, as one test's is before the next, and noted for `attempt_passed`.
pub fn attempt_failed() {
    let _ = super::next_test();
    ATTEMPT_FAILED.set(true);
}

/// `fennec_aot_attempt_passed()`: whether the attempt just made passed, starting the next afresh.
pub fn attempt_passed() -> i8 {
    i8::from(!ATTEMPT_FAILED.replace(false))
}

/// `fennec_aot_failed_for(text)`: what the property test failing next was given, for its report.
pub fn failed_for(text: i64) {
    let given = with(|state: &mut State| {
        u64::try_from(text)
            .ok()
            .and_then(|address| state.heap.block(address))
            .filter(|block| heap::is_text(state, block))
            .map(heap::block_text)
    });
    FAILED_FOR.set(given);
}

/// Starts a test: one that takes capabilities gets fakes in a world of its own, with nothing left
/// by the one before. With `fennec test --real` its world has the real ones, and keeps only what
/// it prints, for its `captured()`.
pub fn test_world(fakes: i64) {
    crate::stdlib::net::labels_start_over();
    let capabilities = if real_tests() { TestCapabilities::Real } else { TestCapabilities::Fakes };
    let test = (fakes != 0).then(|| {
        let world = TestWorld::new(capabilities);
        let capture = world.capture();
        capture.hold(world);
        capture
    });
    let before = with(|state: &mut State| std::mem::replace(&mut state.test, test));
    // A test before that didn't end has its fakes go now, which hold its capture.
    drop(before.and_then(|before| before.take_world()));
}

/// Whether `fennec test --real` runs these tests, with the real capabilities rather than fakes:
/// what they print goes out as it is, as well as into what they've captured, and each test's line
/// goes to standard error.
fn real_tests() -> bool {
    static REAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *REAL.get_or_init(|| std::env::var_os("FENNEC_TESTS_REAL").is_some())
}

/// Says what the test just run did, on standard output as soon as it's done, in a line `fennec
/// test` reads, so a crash loses only the tests not yet run. A test's `Stdout` is a fake, so
/// nothing else writes there.
pub fn test_done(number: i64) {
    let ran: Vec<String> = RAN.take().iter().map(ToString::to_string).collect();
    let failure = super::next_test().map(|failure| match FAILED_FOR.take() {
        // What a property test that failed was given, once shrinking found the simplest.
        Some(given) => {
            let help = match &failure.help {
                Some(help) => format!("it failed for {given}; {help}"),
                None => format!("it failed for {given}"),
            };
            fennec_syntax::Diagnostic { help: Some(help), ..failure }
        }
        None => failure,
    });
    FAILED_FOR.take();
    // The test's fakes go now rather than with the next test's, so the last test's go too, and
    // what they hold outside the program, like a test's databases, is cleaned up.
    let test = with(|state: &mut State| state.test.take());
    let world = test.as_ref().and_then(|test| test.take_world());
    // A test that failed when a task it started crashed says why the task did.
    let crash = test.and_then(|test| test.crash());
    let failure = failure.map(|failure| match crash {
        Some(crash) => {
            let help = match &failure.help {
                Some(help) => format!("{help}; a task it started crashed: {crash}"),
                None => format!("a task it started crashed: {crash}"),
            };
            fennec_syntax::Diagnostic { help: Some(help), ..failure }
        }
        None => failure,
    });
    drop(world);
    let trace = super::take_trace();
    let line = test_line(number, failure.as_ref().map(|failure| (failure, &trace)), &ran);
    // What the test printed and wrote comes first, all of it written before the line that ends it,
    // as what reads the two goes by that line.
    super::write_kept_output();
    let _ = super::writer::written(super::writer::Stream::Out);
    let _ = super::writer::written(super::writer::Stream::Err);
    if real_tests() {
        let mut said = std::io::stderr();
        let _ = writeln!(said, "{line}").and_then(|()| said.flush());
        return;
    }
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

/// What a test did, as a line: its number, and what it ran if it passed, as the numbers of the
/// flags that were set, or for a failure where it is, its message and its help, in hexadecimal so
/// that anything can be in them, and its call chain.
fn test_line(
    number: i64,
    failure: Option<(&fennec_syntax::Diagnostic, &fennec_syntax::Trace)>,
    ran: &[String],
) -> String {
    let hex = |text: &str| {
        let mut hex = String::with_capacity(text.len() * 2);
        for byte in text.bytes() {
            let _ = write!(hex, "{byte:02x}");
        }
        hex
    };
    match failure {
        None => format!("{number} ok {}", ran.join(",")),
        Some((failure, trace)) => format!(
            "{number} failed {} {} {} {} {}",
            failure.span.start,
            failure.span.end,
            hex(&failure.message),
            hex(failure.help.as_deref().unwrap_or("")),
            trace.encode()
        ),
    }
}

/// What a replay that couldn't follow its recording says, before where it couldn't.
pub(crate) const COULDNT_FOLLOW: &str = "the replay couldn't follow its recording: ";

/// Runs the program, on the current thread: what it printed, and its failure, rendered,
/// or nothing.
fn execute(entry: extern "C" fn(i64), bytes: &[u8]) -> (Vec<u8>, String) {
    let Some(Image { sources, tables, literals }) = Image::from_bytes(bytes) else {
        return (Vec::new(), "error: this executable's program is damaged\n".to_owned());
    };
    super::start(tables, live_inputs());
    // `main` is a context for the deadlock check for as long as the process runs.
    super::deadlock::context_began();
    heap::share_abandons();
    LITERALS.set(literals);
    SOURCES.set(Some(sources.clone()));
    let limit = super::stack_here().saturating_sub(NATIVE_STACK_BYTES);
    // The runtime has as much again below native code's part: a read into a tree may use most.
    heap::reads_may_reach(limit.saturating_sub(NATIVE_STACK_BYTES / 4 * 3));
    entry(i64::try_from(limit).unwrap_or(0));
    let (output, failure, leftovers) = super::finish_for_exit();
    // In a replay, what's kept goes through the bursts still due first, so none is left over.
    let output = crate::replay::kept_at_end(output, |bytes| {
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(bytes)?;
        stdout.flush()
    })
    .unwrap_or_default();
    crate::replay::ended();
    // A replay that couldn't follow its recording says where it first couldn't, whatever crashed
    // after it, as a cleanup that didn't follow either: it said the last of those. One that ended
    // with its recording not all read isn't the run that was recorded either, and says so, whether
    // it ended well or crashed: a crash said only itself (#1917).
    let failure = match (failure, crate::replay::divergence(), crate::replay::unfinished()) {
        (Some(mut crash), Some(why), _) if crash.message == why => {
            crash.message = format!("{COULDNT_FOLLOW}{why}");
            Some(crash)
        }
        (crash, Some(why), _) => {
            if crash.is_some() {
                // The crash's call chain isn't this one's.
                let _ = super::take_trace();
            }
            Some(fennec_syntax::Diagnostic::new(
                format!("{COULDNT_FOLLOW}{why}"),
                fennec_syntax::Span::default(),
            ))
        }
        (failure, None, None) => failure,
        (None, None, Some(why)) => Some(fennec_syntax::Diagnostic::new(why, fennec_syntax::Span::default())),
        (Some(crash), None, Some(why)) => {
            // The crash's call chain isn't this one's.
            let _ = super::take_trace();
            Some(
                fennec_syntax::Diagnostic::new(why, fennec_syntax::Span::default())
                    .with_help(format!("the replay crashed first: {}", crash.message)),
            )
        }
    };
    report_counts(&leftovers.counts, leftovers.boxes);
    (output, failure.map(|failure| rendered(&sources, &failure)).unwrap_or_default())
}

/// `failure` as the end of a run says it, where it is in the program's source and the calls that
/// led there, on a thread that has the program, as `main`'s and every worker do: a launched task's
/// crash said on its worker. `None` on any other, as in a test.
#[cfg(any(test, feature = "threads"))]
pub(crate) fn rendered_here(failure: &fennec_syntax::Diagnostic) -> Option<String> {
    SOURCES.with_borrow(|sources| sources.as_ref().map(|sources| rendered(sources, failure)))
}

/// A failure as it's shown when it ends the program: with its call chain under it. One that isn't
/// anywhere in the program, as output that can't be written, or a replay that couldn't follow its
/// recording, names no place: it was said at the program's first line, which had nothing to do with
/// it.
fn rendered(sources: &Sources, failure: &fennec_syntax::Diagnostic) -> String {
    let trace = super::take_trace();
    if failure.span == fennec_syntax::Span::default() {
        let help = failure.help.as_ref().map_or_else(String::new, |help| format!("  = help: {help}\n"));
        return format!("error: {}\n{help}", failure.message);
    }
    sources.render(failure) + &sources.render_trace(failure, &trace)
}

/// The line under a crashed task's report that says which task it was: where `launch` started
/// it, or that a server started it for a connection.
#[cfg(any(test, feature = "threads"))]
pub(in crate::embed) fn crashed_in(crashed: super::Crashed) -> String {
    match crashed {
        super::Crashed::Serving => "  = in a task serving a connection\n".to_owned(),
        super::Crashed::Launched(site) => launched_at(site),
    }
}

/// `crashed_in` for a task `launch` started at `site`.
#[cfg(any(test, feature = "threads"))]
fn launched_at(site: fennec_syntax::Span) -> String {
    let place = SOURCES.with_borrow(|sources| {
        let sources = sources.as_ref()?;
        Some(sources.locate(site).map(|(path, line, column, _)| format!("at {path}:{line}:{column}")))
    });
    match place {
        Some(Some(place)) => format!("  = in a task launched {place}\n"),
        Some(None) => "  = in a task launched in the standard library\n".to_owned(),
        // A thread without the program's source, as in a test.
        None => "  = in a launched task\n".to_owned(),
    }
}

/// Native code built to trace what it costs is about to do what's at this place in the source.
pub fn trace_at(site: i64) {
    with(|state: &mut State| state.heap.trace_at(u32::try_from(site).unwrap_or(0)));
}

/// Whether this run counts what it allocates: under `FENNEC_COUNTS`, after `count_allocations`,
/// and in tests. Native code that makes blocks of its own reads it once, and says what it made
/// through `trace_allocated` only when it's 1, so a plain run pays nothing to count.
pub fn counting() -> i64 {
    with(|state: &mut State| i64::from(state.heap.counting()))
}

/// Native code made a block of its own, of this many bytes: one built to trace what it costs, or
/// one making blocks outside the runtime's table while `counting` says 1.
pub fn trace_allocated(bytes: i64) {
    with(|state: &mut State| state.heap.allocated(u64::try_from(bytes).unwrap_or(0)));
}

/// The native blocks made and not yet freed, in a run that counts: on any thread, as a block made
/// in a task is freed there. Native blocks aren't in the runtime's table, so without this one left
/// held, or a whole tree of them, would still end a run with `live 0`.
static NATIVE_LIVE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// How many native blocks a run that counts has made and not freed.
fn native_left() -> usize {
    usize::try_from(NATIVE_LIVE.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(0)
}

/// Native code made (`1`) or freed (`-1`) a block of its own while `counting` says 1.
pub fn native_live(change: i64) {
    NATIVE_LIVE.fetch_add(change, std::sync::atomic::Ordering::Relaxed);
}

/// With `FENNEC_TRACE_FILE` set, writes what each place in the source cost there, for
/// `fennec dev trace` to read: a line of numbers for each place and kind of thread it ran on, the
/// kind's number last.
pub(super) fn report_sites(sites: &heap::Sites) {
    let Some(file) = std::env::var_os("FENNEC_TRACE_FILE") else { return };
    let mut lines = String::new();
    for ((site, ran_on), counts) in sites {
        let _ = writeln!(
            lines,
            "{site} {} {} {} {} {} {}",
            counts.allocations,
            counts.allocated_bytes,
            counts.copies,
            counts.copied_bytes,
            counts.largest_copy,
            ran_on.number()
        );
    }
    let _ = std::fs::write(file, lines);
}

/// With `FENNEC_COUNTS` set, says on stderr what the run allocated and copied, so a test can
/// check that a program doesn't copy, and how many blocks were still held when it ended, so a
/// test can check that it lets go of what it made.
fn report_counts(counts: &heap::Counts, live: usize) {
    if std::env::var_os("FENNEC_COUNTS").is_none() {
        return;
    }
    #[cfg(any(test, feature = "threads"))]
    let blocked = super::serve::blocked_waits();
    #[cfg(not(any(test, feature = "threads")))]
    let blocked = 0;
    // The main thread's, with every worker's, whose tasks the main thread's counts never see.
    let mut all = *counts;
    all.add(&heap::worker_counts());
    let said = counts_line(&all, super::parallel::calls(), blocked);
    let said = match super::dicts::found_puts() {
        0 => said,
        puts => format!("{said} found_puts {puts}"),
    };
    let said = match crate::stdlib::net::connection_writes() {
        0 => said,
        writes => format!("{said} connection_writes {writes}"),
    };
    // Listeners of channels to `.Every` given out, and let go of when done (#2920).
    let said = match super::channels::listens() {
        (0, _) => said,
        (listened, unlistened) => format!("{said} listened {listened} unlistened {unlistened}"),
    };
    let said = match heap::strays() {
        0 => said,
        strays => format!("{said} stray_frees {strays}"),
    };
    // What `shared` values' tables were left holding, said apart from `live`: every test fails on
    // it all the same, as no program is known to leave any now (#2815, #2816).
    let said = match left_in_tables() {
        0 => said,
        left => format!("{said} left_in_tables {left}"),
    };
    // The runtime's own blocks, and native code's, which its table doesn't hold.
    let live = live + native_left() + left_on_workers();
    let _ = writeln!(std::io::stderr(), "{said} live {live}");
}

/// The blocks `shared` values' tables were left holding, unreached, when they went, in a run that
/// counts or audits. A table goes whole, so without this a block left in one went unseen, however
/// many there were (#2768). Said as `left_in_tables` on the counts line.
static LEFT_IN_TABLES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many blocks `shared` values' tables were left holding when they went.
fn left_in_tables() -> usize {
    LEFT_IN_TABLES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The `shared` value at `cell` went, its table holding `left`, blocks nothing in it reached: each
/// is counted as `left_in_tables`, and under a heap audit said, and the run ends with the audit's exit code.
pub(super) fn left_in_a_table(cell: u64, left: &[u64]) {
    if left.is_empty() {
        return;
    }
    LEFT_IN_TABLES.fetch_add(left.len(), std::sync::atomic::Ordering::Relaxed);
    #[cfg(feature = "audit")]
    if auditing() {
        let mut said = format!(
            "heap audit: the `shared` value at {cell:#x} went with {} blocks in its table that nothing in it held\n",
            left.len()
        );
        for address in left.iter().take(20) {
            let _ = writeln!(said, "  a block at {address:#x}");
        }
        let _ = std::io::stderr().write_all(said.as_bytes());
        AUDIT_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    #[cfg(not(feature = "audit"))]
    let _ = cell;
}

/// Whether this run is under `FENNEC_AUDIT`, read from the environment once: every `shared`
/// value's free asks, and reading it each time cost a third more instructions to free them.
#[cfg(feature = "audit")]
pub(super) fn auditing() -> bool {
    static AUDITING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AUDITING.get_or_init(|| std::env::var_os("FENNEC_AUDIT").is_some())
}

/// A runtime built without the heap audit audits nothing, whatever `FENNEC_AUDIT` says.
#[cfg(not(feature = "audit"))]
pub(super) const fn auditing() -> bool {
    false
}

/// The line `report_counts` writes, given how many `parallel` calls native code made and how many
/// network waits blocked a thread rather than parking a task. Those are kept for the whole process,
/// so they're passed in, for a test to say what they are.
pub(super) fn counts_line(counts: &heap::Counts, parallel_calls: u64, blocked_waits: u64) -> String {
    let line = format!(
        "copies {} copied_bytes {} largest_copy {} allocations {} allocated_bytes {}",
        counts.copies, counts.copied_bytes, counts.largest_copy, counts.allocations, counts.allocated_bytes
    );
    let line = match parallel_calls {
        0 => line,
        calls => format!("{line} parallel_calls {calls}"),
    };
    match blocked_waits {
        0 => line,
        blocked => format!("{line} blocked_waits {blocked}"),
    }
}

/// Ends the program at once with `code`.
pub(crate) fn stop_now(code: i32) -> ! {
    // What's queued comes out before the program ends: most stops have said why on standard error
    // by now, and written what was printed before that (`write_all_output`).
    super::writer::finish();
    crate::replay::ended();
    end_at_once(code)
}

/// Ends the process at once with `code`, the way the runtime library ends an executable's (its
/// `stop`, which on Windows ends it with `TerminateProcess`), without saying a recording ended:
/// for a second Ctrl-C, which cuts the run short. Outside an executable, where nothing gave a way
/// to end, it aborts.
pub(crate) fn end_at_once(code: i32) -> ! {
    if let Some(stop) = STOP.get() {
        stop(code);
    }
    std::process::abort()
}

/// Ends the program for a failure where nothing can pass it on, printing what it printed and
/// the failure, as the end of a run would. In anything but an executable, the failure just
/// stays for whoever finishes the run.
pub(super) fn stop_for_failure() {
    let Some(sources) = SOURCES.take() else { return };
    let (output, failure, leftovers) = super::finish_for_exit();
    report_counts(&leftovers.counts, leftovers.boxes);
    let failure = failure.map(|failure| rendered(&sources, &failure)).unwrap_or_default();
    let code = report(&output, &failure);
    if let Some(stop) = STOP.get() {
        stop(code);
    }
}

/// Prints a run's output and, if there is one, its failure; gives back the exit code.
fn report(output: &[u8], failure: &str) -> i32 {
    let code = reported(output, failure);
    // A heap found wrong ends the run with a code of its own, whatever else it ended with.
    #[cfg(feature = "audit")]
    if AUDIT_FAILED.load(std::sync::atomic::Ordering::Relaxed) {
        return AUDIT_EXIT_CODE;
    }
    // Asked to audit, in a runtime that has no audit: saying nothing would read as a heap found
    // right, so it says it checked nothing, and ends as a failed audit does.
    #[cfg(not(feature = "audit"))]
    if std::env::var_os("FENNEC_AUDIT").is_some() {
        let _ = std::io::stderr().write_all(NO_AUDIT.as_bytes());
        return AUDIT_EXIT_CODE;
    }
    code
}

/// The program has run out of memory: mimalloc couldn't make an allocation, and its error handler
/// says so here, rather than Rust in its words with a core dump (runtime exhaustion audit,
/// 2026-11-20). What this thread printed and kept goes out first, as for a crash, then the stop is
/// said, and the program ends with 1. Outside a recording or a replay, nothing here allocates: the
/// kept output is written through standard output's buffer, both outputs' locks are taken once as
/// the run starts, as the first use of one allocates on macOS, and the words are fixed. A recording
/// logs what's written, which allocates; an allocation refused there comes back, as below. mimalloc
/// doesn't say how much was asked.
///
/// The first thread here stops the program. Another that runs out meanwhile waits for it to end
/// the program, up to 5 seconds, so the words come once and after all that's written, however slow
/// the reader; if the first is stuck that long, as behind a reader that isn't reading, this one
/// says them and ends it. An allocation refused on this thread's own way to the stop comes back
/// here: while the output is written, only the words are said, and once they have been, it ends at
/// once, so it never goes round without end and the words come once.
pub fn out_of_memory() -> ! {
    use std::sync::atomic::{AtomicBool, Ordering};
    /// Whether a thread is stopping the program for running out of memory.
    static STOPPING: AtomicBool = AtomicBool::new(false);
    thread_local! {
        /// How many times this thread has come here: more than once, it came back on its way.
        static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    let depth = DEPTH
        .try_with(|depth| {
            let was = depth.get();
            depth.set(was.saturating_add(1));
            was
        })
        .unwrap_or(u32::MAX);
    match depth {
        0 if STOPPING.swap(true, Ordering::SeqCst) => {
            let waiting = std::time::Instant::now();
            while waiting.elapsed() < OTHER_STOP {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        0 => {
            // What's queued first, then this thread's, which goes out at once without a queue to
            // grow: nothing here may allocate.
            super::writer::finish();
            super::write_kept_output_if_free();
            let _ = std::io::stdout().flush();
        }
        1 => {}
        _ => end_at_once(1),
    }
    // From here on, an allocation refused as the program ends comes back past 1, and ends it.
    let _ = DEPTH.try_with(|depth| depth.set(2));
    let _ = std::io::stderr().write_all(b"error: out of memory\n");
    end_at_once(1)
}

/// How long a thread that runs out of memory while another stops the program waits for it.
const OTHER_STOP: std::time::Duration = std::time::Duration::from_secs(5);

/// The exit code of a run whose heap audit found something wrong, or that was asked to audit and
/// couldn't.
const AUDIT_EXIT_CODE: i32 = 87;

/// What a run under `FENNEC_AUDIT` says when its runtime was built without the audit.
#[cfg(not(feature = "audit"))]
const NO_AUDIT: &str = "heap audit: FENNEC_AUDIT is set, but this program's runtime was built without the heap \
                        audit, so nothing was checked\n";

fn reported(output: &[u8], failure: &str) -> i32 {
    let mut stdout = std::io::stdout();
    let printed =
        super::writer::unsaid().and_then(|()| stdout.write_all(output)).and_then(|()| stdout.flush());
    let _ = match printed {
        // What `main` gave back, when it gave an int.
        Ok(()) if failure.is_empty() => return i32::from(super::take_exit_code()),
        Err(lost) if failure.is_empty() => {
            writeln!(std::io::stderr(), "error: couldn't write output: {lost}")
        }
        _ => std::io::stderr().write_all(failure.as_bytes()),
    };
    1
}

/// Whether this run's audit found the heap wrong.
#[cfg(feature = "audit")]
static AUDIT_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Under `FENNEC_AUDIT`, checks every block left at the end of a run: each one's count against the
/// holders found for it, and that a root leads to it. What's wrong is said on stderr, and the run
/// ends with the audit's exit code. Only a runtime built to audit has this, for test builds: one
/// that ships can't be asked to.
#[cfg(feature = "audit")]
pub(super) fn audit_at_the_end(state: &mut State) {
    if std::env::var_os("FENNEC_AUDIT").is_none() {
        return;
    }
    // A check of the check: under `FENNEC_AUDIT_SELFTEST`, a block is made here that nothing
    // holds, which the audit has to find. What runs every program audited runs this first, so an
    // audit that finds nothing because it does nothing can't pass for a clean one.
    if selftest() == Some(Selftest::AtTheEnd) {
        leave_a_block(state);
    }
    let said = heap::audit::audit(state, &[]).said();
    if !said.is_empty() {
        let _ = std::io::stderr().write_all(said.as_bytes());
        AUDIT_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Which block the audit's check of itself leaves for it to find, under `FENNEC_AUDIT_SELFTEST`.
#[cfg(feature = "audit")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Selftest {
    /// One, on the program's own thread, as the run ends.
    AtTheEnd,
    /// One for every round a server serves, on the worker that served it: `=rounds`. A program
    /// can't leave a block itself, so this is the only server there is that leaks one a request.
    EachRound,
}

/// What `FENNEC_AUDIT_SELFTEST` asks for, in a run under `FENNEC_AUDIT`.
#[cfg(feature = "audit")]
fn selftest() -> Option<Selftest> {
    static ASKED: std::sync::OnceLock<Option<Selftest>> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| {
        std::env::var_os("FENNEC_AUDIT")?;
        let asked = std::env::var_os("FENNEC_AUDIT_SELFTEST")?;
        Some(if asked == "rounds" { Selftest::EachRound } else { Selftest::AtTheEnd })
    })
}

/// Makes a block, a string's, that nothing holds.
#[cfg(feature = "audit")]
fn leave_a_block(state: &mut State) {
    let left = Box::new(heap::text_header((1, state.tables.str_shape), (0, 0), 0));
    let _ = state.heap.insert(left);
}

/// A served round has ended on this worker: under `FENNEC_AUDIT_SELFTEST=rounds` it leaves a
/// block behind, as a round that lost an owner would.
#[cfg(all(feature = "audit", any(test, feature = "threads")))]
pub(super) fn round_ended() {
    if selftest() == Some(Selftest::EachRound) {
        with(leave_a_block);
    }
}

/// The blocks workers were left holding when they stopped serving, in a run that counts. A
/// served round's blocks end with it and are handed to no one, so one that's left stays in its
/// worker's table, which the count at the end of a run never reads: without this, a server that
/// left a block for every request would end with `live 0`.
#[cfg(any(test, feature = "threads"))]
static LEFT_ON_WORKERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many blocks workers were left holding when they stopped serving.
fn left_on_workers() -> usize {
    #[cfg(any(test, feature = "threads"))]
    return LEFT_ON_WORKERS.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(any(test, feature = "threads")))]
    0
}

/// A worker has left its last server, so no round is left on it, and it should hold nothing a run
/// could free but what the tasks still parked on it made: what it does hold was left by a round,
/// or by the runtime serving one. It's counted for `live`, in a run that counts. Under a heap
/// audit each block is said, as at the end of a run, and the run ends with the audit's exit code.
///
/// A launched task or a range that can wait may still be parked here, as when the server was run
/// from inside one. Its blocks are told apart by the task that made them and left out: native
/// code's frames hold owners of those. No round has a frame left, so every owner of a block a
/// round made is one this worker's table can show.
#[cfg(any(test, feature = "threads"))]
pub(super) fn worker_stopped_serving() {
    with(|state| {
        // What the rounds' dropped temporaries held goes first.
        state.let_go();
        // A block that's left is never freed, so a worker that serves again still has it: only
        // what's been left since it last looked is counted, and said.
        let new = state.heap.newly_left_outside_tasks();
        if new == 0 {
            return;
        }
        if state.heap.counting() {
            LEFT_ON_WORKERS.fetch_add(new, std::sync::atomic::Ordering::Relaxed);
        }
        #[cfg(feature = "audit")]
        if std::env::var_os("FENNEC_AUDIT").is_some() {
            let mut found = heap::audit::audit_outside_tasks(state, &[]);
            found.wrong.retain(|finding| state.heap.said_left.insert(finding.address));
            let said = found.said();
            if !said.is_empty() {
                let said =
                    format!("heap audit: a worker that stopped serving was left holding blocks\n{said}");
                let _ = std::io::stderr().write_all(said.as_bytes());
                AUDIT_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    });
}

/// Where the failure flag native code checks is.
pub extern "C" fn failed_flag() -> i64 {
    i64::try_from(super::failed_flag()).unwrap_or(0)
}

/// The lowest address native code on this thread may grow its stack to, for a worker of
/// `parallel`'s pool: 0 on any other thread.
pub extern "C" fn stack_limit() -> i64 {
    i64::try_from(super::parallel::stack_limit()).unwrap_or(0)
}

/// Where the table of one-character ASCII strings is.
pub extern "C" fn ascii() -> i64 {
    with(|state: &mut State| {
        let address = heap::ascii_table(&mut state.tables);
        state.heap.adopt(&mut state.tables.statics);
        address
    })
}

/// Where a string literal's block is, by its number.
pub extern "C" fn literal(at: i64) -> i64 {
    let text =
        LITERALS.with_borrow(|literals| usize::try_from(at).ok().and_then(|at| literals.get(at).cloned()));
    with(|state: &mut State| {
        let address = heap::literal(&mut state.tables, &text.unwrap_or_default());
        state.heap.adopt(&mut state.tables.statics);
        address
    })
}

#[cfg(test)]
mod tests {
    /// The program runs on this thread, on a stack of its own, and this one is back after, whether it
    /// ended or panicked.
    #[test]
    #[cfg(all(target_os = "linux", not(feature = "sanitize")))]
    fn the_program_runs_on_this_thread_on_a_stack_of_its_own() {
        let here = || (std::thread::current().id(), super::super::stack_here());
        let (thread, stack) = here();
        let (ran_on, its_stack) = super::on_big_stack(here).unwrap_or((thread, stack));
        assert_eq!(ran_on, thread);
        assert!(its_stack.abs_diff(stack) > 1 << 20, "both are on one stack: {its_stack:#x} {stack:#x}");
        assert_eq!(
            super::on_big_stack(|| -> u8 { panic!("on its own stack") }),
            Err(super::STOPPED.to_owned())
        );
        assert!(here().1.abs_diff(stack) < 1 << 16);
    }

    /// A literal of one ASCII character is the block the table of those has, whichever was asked
    /// for first, and only the table's blocks are made.
    #[test]
    fn a_literal_of_one_character_is_the_table_s() {
        let mut tables = super::super::Tables::default();
        let letter = super::heap::literal(&mut tables, "a");
        let digit = super::heap::literal(&mut tables, "7");
        super::heap::ascii_table(&mut tables);
        let at =
            |character: u8| tables.ascii.get(usize::from(character)).and_then(|at| i64::try_from(*at).ok());
        assert_eq!((at(b'a'), at(b'7')), (Some(letter), Some(digit)));
        assert_eq!(tables.statics.len(), 128);
    }

    /// A native block made and not freed is one left held, wherever it was made, and none is once
    /// it's freed: what `live` adds to the runtime's own blocks.
    #[test]
    fn native_blocks_made_and_not_freed_are_left() {
        let before = super::native_left();
        super::native_live(1);
        std::thread::spawn(|| super::native_live(1)).join().unwrap_or(());
        assert_eq!(super::native_left(), before + 2);
        super::native_live(-1);
        super::native_live(-1);
        assert_eq!(super::native_left(), before);
    }
}
