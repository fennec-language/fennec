//! What a program is handed from outside: its command-line arguments, which `main` receives
//! as `args: Args`, and its standard input, as `stdin: Stdin`.

use std::io::{BufRead, BufReader};
use std::sync::{Mutex, PoisonError};

use fennec_syntax::{Diagnostic, Span};

use crate::value::Value;

/// A program's command-line arguments and standard input, for a host to hand over before
/// running it. By default there are no arguments and no input.
pub struct Inputs {
    /// The program's name, as `args.program`.
    pub program: String,
    /// The arguments after the program's name, as `for arg in args`.
    pub arguments: Vec<String>,
    pub stdin: Box<dyn BufRead + Send>,
    /// Whether native code's output goes straight to this process's standard output as the
    /// program runs, rather than being kept for the host.
    pub live: bool,
}

impl Default for Inputs {
    fn default() -> Self {
        Inputs {
            program: String::new(),
            arguments: Vec::new(),
            stdin: Box::new(std::io::empty()),
            live: false,
        }
    }
}

/// The process's standard input, which every read of it reads through, rather than through
/// `std::io::stdin()`'s own buffer: what's in hand here can be looked at without a read that could
/// wait, so a task waits for more parked, where a stop cuts its wait short. Its reads ask for
/// more than `stdin()`'s own buffer holds, so they go past that buffer, which stays empty.
static INPUT: Mutex<Option<BufReader<std::io::Stdin>>> = Mutex::new(None);

/// How much a read of standard input asks for: more than `std::io::stdin()`'s own buffer, 8 KiB.
const INPUT_ROOM: usize = 64 * 1024;

/// Does `work` with the process's standard input, as `INPUT` holds it.
fn with_input<R>(work: impl FnOnce(&mut BufReader<std::io::Stdin>) -> R) -> R {
    let mut input = INPUT.lock().unwrap_or_else(PoisonError::into_inner);
    work(input.get_or_insert_with(|| BufReader::with_capacity(INPUT_ROOM, std::io::stdin())))
}

/// Reads standard input up to and with the next line's end, or to the end, into `line`, waiting
/// for as long as that takes, where this is: for `stdin.lines()`.
pub(crate) fn line_waiting_here(line: &mut Vec<u8>) -> std::io::Result<usize> {
    with_input(|input| input.read_until(b'\n', line))
}

/// Takes what standard input has in hand, as much of it as `take` says it wants, appending it to
/// `into`; then waits for more, and reads in what's come. Gives back once `take` says it's done,
/// or at the end of the input.
fn read_in(into: &mut Vec<u8>, take: impl Fn(&[u8]) -> (usize, bool)) -> std::io::Result<()> {
    loop {
        let done = with_input(|input| {
            let held = input.buffer();
            let (count, done) = take(held);
            into.extend_from_slice(held.get(..count).unwrap_or_default());
            input.consume(count);
            done
        });
        if done {
            return Ok(());
        }
        wait_for_input()?;
        let came = crate::stdlib::fs::blocking(|| with_input(read_more))?;
        if came == 0 {
            return Ok(());
        }
    }
}

/// Reads in what's next where nothing's in hand, and gives how much is. A read that a signal broke
/// off is made again, as `read_until` does.
fn read_more(input: &mut impl BufRead) -> std::io::Result<usize> {
    loop {
        match input.fill_buf() {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            read => return read.map(<[u8]>::len),
        }
    }
}

/// Waits until standard input has something to read, or has ended. In a task that can park, it
/// parks on a copy of it in its worker's poll, so a stop cuts the wait short, as
/// `docs/language.md` says a stop cuts a stdin read: it waited on a blocking thread, which a stop
/// can't cut, so a stopped task's block waited until there was input (found
/// 2026-12-04). Anywhere else, the read that follows waits.
#[cfg_attr(
    not(all(unix, any(test, feature = "threads"))),
    expect(
        clippy::unnecessary_wraps,
        reason = "only a task waits here, on the runtime with threads, on Unix"
    )
)]
fn wait_for_input() -> std::io::Result<()> {
    #[cfg(all(unix, any(test, feature = "threads")))]
    if crate::embed::serve::can_park() {
        use std::os::fd::{AsFd, AsRawFd};
        // A copy, so that two tasks' waits for input are two in the poll.
        let copy = std::io::stdin().as_fd().try_clone_to_owned()?;
        let token = crate::embed::serve::next_token();
        let parked = crate::embed::serve::park_on_fd(token, copy.as_raw_fd(), mio::Interest::READABLE, None);
        if parked == crate::embed::serve::Parked::Cancelled {
            return Err(std::io::Error::other("it was stopped"));
        }
    }
    Ok(())
}

/// `stdin.read_line()`: the next line of standard input without its ending, `None` at the end,
/// or an `IoError`. It reads through the process's one buffer, as `lines()` does, so nothing read
/// ahead is lost between them. In a task, it waits for input parked, and reads on a blocking
/// thread.
pub(crate) fn read_line() -> Value {
    let mut line = Vec::new();
    let read = read_in(&mut line, |held| match held.iter().position(|byte| *byte == b'\n') {
        Some(at) => (at + 1, true),
        None => (held.len(), false),
    })
    .map(|()| line);
    match read {
        Ok(line) if line.is_empty() => Value::Ok(std::rc::Rc::new(Value::None)),
        Ok(mut line) => {
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            Value::Ok(std::rc::Rc::new(Value::str(&String::from_utf8_lossy(&line))))
        }
        Err(error) => crate::stdlib::fs::io_error(&format!("couldn't read input: {error}")),
    }
}

/// `stdin.read_chunk(size)`: up to `size` bytes of standard input, empty at the end, or an
/// `IoError`, through the same buffer as `read_line`: what's in hand, or else what comes next.
pub(crate) fn read_chunk(size: usize) -> Value {
    let mut chunk = Vec::new();
    let read = read_in(&mut chunk, |held| {
        let count = held.len().min(size);
        (count, count > 0 || size == 0)
    })
    .map(|()| chunk);
    match read {
        Ok(chunk) => Value::Ok(std::rc::Rc::new(Value::Bytes(std::rc::Rc::from(chunk)))),
        Err(error) => crate::stdlib::fs::io_error(&format!("couldn't read input: {error}")),
    }
}

/// Every line of input, without its line ending.
pub(crate) fn lines_of(input: &mut dyn BufRead, span: Span) -> Result<Value, Diagnostic> {
    let mut lines = Vec::new();
    for line in input.lines() {
        let line = line.map_err(|err| Diagnostic::new(format!("couldn't read input: {err}"), span))?;
        lines.push(Value::str(line.strip_suffix('\r').unwrap_or(&line)));
    }
    Ok(Value::list(lines))
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, Error, ErrorKind, Read, Result};

    /// Gives an interrupted read, then one byte.
    struct BrokenOffOnce(bool);

    impl Read for BrokenOffOnce {
        fn read(&mut self, into: &mut [u8]) -> Result<usize> {
            if !std::mem::replace(&mut self.0, true) {
                return Err(Error::from(ErrorKind::Interrupted));
            }
            b"a".as_slice().read(into)
        }
    }

    #[test]
    fn a_read_a_signal_broke_off_is_made_again() {
        let mut input = BufReader::new(BrokenOffOnce(false));
        assert_eq!(super::read_more(&mut input).unwrap(), 1);
        assert_eq!(input.buffer(), b"a");
    }
}
