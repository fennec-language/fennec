//! Servers, HTTP, the network and Postgres, natively.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::executables::{FENNEC_DEADLINE, Running, Within};

#[cfg(not(windows))]
use super::common::serving;
use super::common::{
    HUB_WRITES_TO_EVERY_MEMBER, every_member_hears_every_line, fennec, folder, measured_asan_options,
    next_connection, outcome, printed_by, prints_in_both_builds, ready, same_as_expected_in_both_builds,
    whole_request,
};

/// A server built on the runtime with threads, serving HTTP until the program's asked to stop, with
/// `grace` to finish. It answers with the request's path. For `/slow` it first makes the file
/// `working` in its folder and waits for one named `finish`. Gives its folder, it running, the port
/// it listens on, and what it prints after.
#[cfg(unix)]
fn stopping_server(
    name: &str,
    grace: &str,
) -> std::io::Result<(fennec_temp::Temp, Running, u16, std::io::BufReader<std::process::ChildStdout>)> {
    assert!(crate::executables::threads_runtime_built(), "couldn't build the runtime with threads");
    let dir = folder(name)?;
    let program = dir.join("serve.fen");
    std::fs::write(
        &program,
        format!(
            "from std.net import Request, Response

def respond(request: Request, clock: Clock, fs: Fs) -> Response fails IoError:
    if request.path == \"/slow\":
        fs.write_text(\"working\", \"\")?
        while not fs.exists(\"finish\")?:
            clock.sleep(10ms)
    return Response(status=200, body=request.path.encode())

def main(net: Net, signals: Signals, clock: Clock, fs: Fs, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve((request) => respond(request, clock, fs)?, timeout=60s, until=signals, grace={grace})
    stdout.print(\"stopped\")
"
        ),
    )?;
    let executable = dir.join("serve");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_THREADS_RUNTIME", "1")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new(&executable)
            .current_dir(&dir)
            .env("FENNEC_LIVE_REPORT", dir.join("live"))
            .stdout(std::process::Stdio::piped())
            .spawn()?,
    );
    let mut printed = std::io::BufReader::new(server.0.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?);
    let mut port = String::new();
    std::io::BufRead::read_line(&mut printed, &mut port)?;
    let port: u16 = port.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    Ok((dir, server, port, printed))
}

/// Sends SIGTERM to `running`.
#[cfg(unix)]
fn terminate(running: &Running) -> std::io::Result<()> {
    let sent = Command::new("kill").args(["-TERM", &running.0.id().to_string()]).status()?;
    assert!(sent.success(), "couldn't send SIGTERM");
    Ok(())
}

/// Waits until `happened`, and fails saying it waited for `what` if it never does.
#[cfg(unix)]
fn until(what: &str, happened: impl Fn() -> bool) {
    let started = std::time::Instant::now();
    while !happened() {
        assert!(started.elapsed() < crate::executables::WALL_DEADLINE, "waited too long for {what}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// What a server serving until it's asked to stop prints after, and that it then exits 0.
#[cfg(unix)]
fn stopped_cleanly(
    mut server: Running,
    mut printed: std::io::BufReader<std::process::ChildStdout>,
) -> std::io::Result<()> {
    use std::io::Read;
    let mut last = String::new();
    printed.read_to_string(&mut last)?;
    assert_eq!(last, "stopped\n");
    assert_eq!(server.0.wait()?.code(), Some(0));
    Ok(())
}

/// A connection to the server on `port`, whose reads give up after 30 seconds.
#[cfg(unix)]
fn connected(port: u16) -> std::io::Result<std::net::TcpStream> {
    let stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
    Ok(stream)
}

/// A server serving `until=signals` drains when the program's asked to stop, on the runtime with
/// threads: a connection waiting for its next request ends at once rather than at its timeout,
/// one partway through a request is answered and closed, one that never finishes is cut short
/// when `grace` is up, and the program goes on past the server and exits 0.
#[cfg(unix)]
#[test]
fn a_server_serving_until_signals_drains_when_asked() -> std::io::Result<()> {
    use std::io::{Read, Write};
    if !ready() {
        return Ok(());
    }
    let (dir, server, port, printed) = stopping_server("server_until_threads", "2s")?;
    let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n/a";
    // Kept alive, answered, and then waiting for a next request.
    let mut idle = connected(port)?;
    idle.write_all(b"GET /a HTTP/1.1\r\nhost: h\r\n\r\n")?;
    let mut first = vec![0; answer.len()];
    idle.read_exact(&mut first)?;
    assert_eq!(first, answer);
    // Partway through a request, finished after the stop.
    let mut partway = connected(port)?;
    partway.write_all(b"GET /b HTTP/1.1\r\nhost: h\r\n")?;
    // Partway through one it never finishes.
    let mut stuck = connected(port)?;
    stuck.write_all(b"GET /c HTTP/1.1\r\nhost: h\r\n")?;
    // The server has taken each before it's asked to stop, as its live count says.
    serving(&dir.join("live"), 3);
    terminate(&server)?;
    let asked = std::time::Instant::now();
    let mut rest = Vec::new();
    idle.read_to_end(&mut rest)?;
    assert!(rest.is_empty(), "{}", String::from_utf8_lossy(&rest));
    assert!(
        asked.elapsed() < std::time::Duration::from_secs(20),
        "the idle connection waited out its timeout"
    );
    partway.write_all(b"\r\n")?;
    let mut answered = Vec::new();
    partway.read_to_end(&mut answered)?;
    assert_eq!(
        String::from_utf8_lossy(&answered),
        "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n/b"
    );
    let mut cut = Vec::new();
    let _ = stuck.read_to_end(&mut cut);
    assert!(cut.is_empty(), "{}", String::from_utf8_lossy(&cut));
    stopped_cleanly(server, printed)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server's round whose task crashed is stopped as `main` would be: its wait is cut short at once,
/// and the crash comes out of its `with launch` line, while another round computes beside it. The
/// stop is the round's alone, since each round has a launcher of its own.
#[cfg(unix)]
#[test]
fn a_round_s_crashed_task_cuts_its_waits_short_while_other_rounds_work() -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("round_crash_cuts")?;
    let program = dir.join("rounds.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Channel, Closed, Crashed, Sender, channel
from std.net import Request, Response

# Crashes before it answers.
def answers(out: Sender[int]) fails Closed:
    short = [1, 2]
    out.send(short[5])?

def computes(size: int) -> int:
    return sum(k * k % 7 for k in range(size))

def waited(answer: Channel[int], ref said: str) fails Closed | Crashed:
    with launch(() => answers(answer.sender()))?:
        got = answer.receive()
        said = f"heard {got is not None}"

def heard() -> str:
    mut said = "nothing"
    with channel[int](size=1) as answer:
        waited(answer, ref said) except why:
            return f"{said}, then {why}"
    return said

def respond(request: Request) -> Response:
    if request.path == "/busy":
        return Response(status=200, body=f"{computes(400_000_000)}".encode())
    return Response(status=200, body=heard().encode())

def main(net: Net, signals: Signals, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve((request) => respond(request), timeout=60s, until=signals, grace=1s)
"#,
    )?;
    let executable = dir.join("rounds");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let mut busy = connected(port)?;
    busy.write_all(b"GET /busy HTTP/1.1\r\nhost: h\r\nconnection: close\r\n\r\n")?;
    let mut crashed = connected(port)?;
    crashed.write_all(b"GET /crash HTTP/1.1\r\nhost: h\r\nconnection: close\r\n\r\n")?;
    let mut answered = String::new();
    crashed.read_to_string(&mut answered)?;
    assert!(answered.ends_with("\r\n\r\nnothing, then the task crashed"), "{answered}");
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server's round whose task crashed, beside one of its own reading a socket, is answered while
/// another round computes: the reader, launched after the task that crashed, is stopped at once, so
/// it doesn't hold the round's wait, and the crash comes out of the `with launch` line.
#[cfg(unix)]
#[test]
fn a_round_s_crashed_block_stops_its_reading_task_while_other_rounds_work() -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("round_crash_bounded")?;
    let program = dir.join("rounds.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Channel, Closed, Crashed, channel
from std.net import NetError, Request, Response

def crasher():
    short = [1, 2]
    _ = short[5]

# Waits on a socket nothing writes to: waiting on the world outside, it's still at work.
def reads(net: Net, port: int) fails NetError:
    with net.connect("127.0.0.1", port)? as conn:
        _ = conn.read(1)?

def computes(size: int) -> int:
    return sum(k * k % 7 for k in range(size))

def waited(net: Net, port: int, answer: Channel[int], ref said: str) fails Closed | Crashed | NetError:
    with launch(() => crasher())?, launch(
        () => reads(net, port),
        stop_after=200ms,
    )?:
        got = answer.receive()
        said = f"heard {got is not None}"

def heard(net: Net, port: int) -> str:
    mut said = "nothing"
    with channel[int](size=1) as answer:
        waited(net, port, answer, ref said) except why:
            return f"{said}, then {why}"
    return said

def respond(request: Request, net: Net, port: int) -> Response:
    if request.path == "/busy":
        return Response(status=200, body=f"{computes(400_000_000)}".encode())
    return Response(status=200, body=heard(net, port).encode())

def main(net: Net, signals: Signals, stdout: Stdout):
    with net.listen(0)? as server, net.listen(0)? as unanswered:
        stdout.print(server.port)
        port = unanswered.port
        server.serve((request) => respond(request, net, port), timeout=60s, until=signals, grace=1s)
"#,
    )?;
    let executable = dir.join("rounds");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let mut busy = connected(port)?;
    busy.write_all(b"GET /busy HTTP/1.1\r\nhost: h\r\nconnection: close\r\n\r\n")?;
    let mut crashed = connected(port)?;
    crashed.write_all(b"GET /crash HTTP/1.1\r\nhost: h\r\nconnection: close\r\n\r\n")?;
    let mut answered = String::new();
    crashed.read_to_string(&mut answered)?;
    assert!(answered.ends_with("\r\n\r\nnothing, then the task crashed"), "{answered}");
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// The answer to a request whose handler is at work when the server's asked to stop says the
/// connection closes, as it then does (HTTP audit, 2026-11-29). Before, whether to keep it was
/// settled before the handler ran: the answer said nothing of closing, and the connection closed
/// under a client told it could ask again.
#[cfg(unix)]
#[test]
fn a_server_asked_to_stop_mid_answer_says_it_closes() -> std::io::Result<()> {
    use std::io::{Read, Write};
    if !ready() {
        return Ok(());
    }
    let (dir, server, port, printed) = stopping_server("server_until_mid_answer", "60s")?;
    let mut working = connected(port)?;
    working.write_all(b"GET /slow HTTP/1.1\r\nhost: h\r\n\r\n")?;
    // The handler's at work before the stop, and answers only once the server has taken it. Timed
    // instead, a slow machine could send the stop after the answer (2026-12-23).
    until("the handler to start", || dir.join("working").exists());
    terminate(&server)?;
    until("the server to take the stop", || {
        std::fs::read_to_string(dir.join("live"))
            .is_ok_and(|said| said.lines().any(|line| line == "stopping 1"))
    });
    std::fs::write(dir.join("finish"), "")?;
    let mut answered = Vec::new();
    working.read_to_end(&mut answered)?;
    assert_eq!(
        String::from_utf8_lossy(&answered),
        "HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\n/slow"
    );
    stopped_cleanly(server, printed)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server that prints a line of 1,000 bytes for each client that says "print", and answers every
/// line with how many ticks its ticker has made. The ticker prints nothing.
#[cfg(unix)]
const PRINTS_AND_TICKS: &str = r#"from std.concurrent import Crashed
from std.net import Connection, NetError

struct Ticks:
    made = 0

def ticks(clock: Clock, made: shared Ticks):
    while True:
        clock.sleep(5ms)
        lock made as ref current:
            current.made += 1

def round(conn: Connection, made: shared Ticks, stdout: Stdout, line: str) fails NetError:
    for asked in conn.lines()?:
        if asked == "print":
            stdout.print(line)
        now = lock made as ref current:
            current.made
        conn.write(f"{now}\n")?

def main(net: Net, clock: Clock, signals: Signals, stdout: Stdout, stderr: Stderr) fails NetError | Crashed | IoError:
    mut line = ""
    for _ in range(100):
        line += "0123456789"
    shared made = Ticks()
    with net.listen(0)? as server:
        server.stop_on(signals, grace=1s)
        stderr.write_line(f"{server.port}")?
        with launch(() => ticks(clock, made=made), stop_after=1s)?:
            for conn in parallel(server):
                round(conn, made=made, stdout=stdout, line=line) except why:
                    stdout.print(f"dropped: {why}")
                    continue
"#;

/// A connection to `port` that says `asked`, and the count of ticks it's answered with, or `None`
/// if it isn't answered within `within`.
#[cfg(unix)]
fn ticks_said(port: u16, asked: &str, within: std::time::Duration) -> std::io::Result<Option<u64>> {
    use std::io::{BufRead, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(within))?;
    stream.write_all(format!("{asked}\n").as_bytes())?;
    let mut said = String::new();
    match std::io::BufReader::new(stream).read_line(&mut said) {
        Ok(_) => Ok(said.trim().parse().ok()),
        Err(err) if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

/// The server on `port` is still ticking, as one that doesn't print sees it: two counts it answers
/// with, the second higher.
#[cfg(unix)]
fn still_ticking(port: u16, when: &str) -> std::io::Result<()> {
    let within = crate::executables::WALL_DEADLINE;
    let first = ticks_said(port, "tick", within)?;
    assert!(first.is_some(), "a client that doesn't print wasn't answered {when}");
    let started = std::time::Instant::now();
    loop {
        if ticks_said(port, "tick", within)? > first {
            return Ok(());
        }
        assert!(started.elapsed() < within, "the ticks stopped {when}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A server printing as it serves, with its standard output a pipe nobody reads, keeps serving and
/// ticking (#2919), on one worker and on four. When each thread wrote what it printed itself, the
/// first write to find the pipe full held standard output, and every thread that had printed
/// stopped at its next wait: with one worker, the 65th client was never answered. Now the lines
/// wait in standard output's queue, and only once a megabyte is waiting does a task that prints
/// wait for room. It parks, so its worker goes on: the ticker and a client that doesn't print are
/// still served, on the one worker too.
#[cfg(unix)]
#[test]
fn a_server_whose_output_nobody_reads_keeps_serving_and_ticking() -> std::io::Result<()> {
    use std::io::{BufRead, Read, Write};
    if !ready() {
        return Ok(());
    }
    assert!(crate::executables::threads_runtime_built(), "couldn't build the runtime with threads");
    let dir = folder("output_nobody_reads")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, PRINTS_AND_TICKS)?;
    let executable = dir.join("serve");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_THREADS_RUNTIME", "1")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for threads in ["1", "4"] {
        let mut server = Running(
            Command::new(&executable)
                .env("FENNEC_THREADS", threads)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()?,
        );
        // Standard output is never read, only kept open.
        let _unread = server.0.stdout.take();
        let mut said = std::io::BufReader::new(server.0.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?);
        let mut port = String::new();
        said.read_line(&mut port)?;
        let port: u16 = port.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
        // 1,050 lines of 1,000 bytes: well past what the pipe holds, all answered. A pipe holds
        // 64 KB, so about a megabyte is now waiting in the queue.
        for client in 0..1050 {
            let answered = ticks_said(port, "print", crate::executables::WALL_DEADLINE)?;
            assert!(answered.is_some(), "client {client} on {threads} threads wasn't answered");
        }
        still_ticking(port, &format!("with nothing read, on {threads} threads"))?;
        // Past a megabyte, what prints waits for room, and nothing else does. About 64 lines fill
        // what room is left, so of 100 that print, the rest wait. No more than 100 connect at
        // once: macOS keeps 128 a server hasn't taken yet and resets the rest (`LISTEN_QUEUE`),
        // and a loaded machine's server can fall that far behind a burst. At 150, one of them was
        // reset in a gate.
        let mut printing = Vec::new();
        for _ in 0..100 {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
            stream.write_all(b"print\n")?;
            printing.push(stream);
        }
        still_ticking(port, &format!("past a megabyte waiting, on {threads} threads"))?;
        let mut answered = 0;
        for stream in &mut printing {
            stream.set_read_timeout(Some(std::time::Duration::from_millis(10)))?;
            let mut heard = [0_u8; 32];
            if stream.read(&mut heard).is_ok_and(|read| read > 0) {
                answered += 1;
            }
        }
        assert!(answered < printing.len(), "nothing that printed waited for room, on {threads} threads");
        // It can't end with its output unread, as the rest waits to be written: `Running` kills it.
        drop(server);
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Prints 3,000 lines of 100 bytes from `main` and from a task, then ends as its argument says:
/// `end` returns, `fail` fails, and `serve` serves until it's asked to stop.
#[cfg(unix)]
const PRINTS_THEN_ENDS: &str = r#"from std.concurrent import Crashed
from std.net import NetError

error Boom:
    why: str

def prints(stdout: Stdout, who: str):
    mut pad = ""
    for _ in range(8):
        pad += "0123456789"
    for at in range(1500):
        stdout.print(f"{who} {at + 10000} {pad}")

def main(net: Net, signals: Signals, args: Args, stdout: Stdout, stderr: Stderr) fails Boom | NetError | Crashed | IoError:
    with launch(() => prints(stdout, who="task"))?:
        prints(stdout, who="main")
    if args[0] == "fail":
        fail Boom(why="the end")
    if args[0] == "serve":
        with net.listen(0)? as server:
            server.stop_on(signals, grace=1s)
            stderr.write_line(f"{server.port}")?
            for conn in parallel(server):
                conn.write("hi\n") except why:
                    stderr.write_line(f"{why}")?
                    continue
    stdout.print("last")
"#;

/// Everything a program printed comes out, in order, however it ends: returning, failing, and
/// asked to stop with SIGTERM (#2919). Its reader waits a second before it reads, so most of the
/// 300 KB is still in standard output's queue as the program ends, and the end writes it all
/// before its last line or its error.
#[cfg(unix)]
#[test]
fn everything_printed_comes_out_in_order_however_a_program_ends() -> std::io::Result<()> {
    use std::io::{BufRead, Read};
    if !ready() {
        return Ok(());
    }
    assert!(crate::executables::threads_runtime_built(), "couldn't build the runtime with threads");
    let dir = folder("printed_then_ends")?;
    let program = dir.join("ends.fen");
    std::fs::write(&program, PRINTS_THEN_ENDS)?;
    let executable = dir.join("ends");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_THREADS_RUNTIME", "1")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let pad = "0123456789".repeat(8);
    let printed = |who: &str| (10_000..11_500).map(|at| format!("{who} {at} {pad}")).collect::<Vec<_>>();
    for (how, last, code) in [("end", "last", 0), ("fail", "", 1), ("serve", "last", 0)] {
        let mut ending = Running(
            Command::new(&executable)
                .arg(how)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()?,
        );
        let mut out = ending.0.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
        let mut err = std::io::BufReader::new(ending.0.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?);
        if how == "serve" {
            let mut port = String::new();
            err.read_line(&mut port)?;
            let port: u16 = port.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
            let mut hi = [0_u8; 3];
            connected(port)?.read_exact(&mut hi)?;
            terminate(&ending)?;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
        let mut written = String::new();
        out.read_to_string(&mut written)?;
        let mut said = String::new();
        err.read_to_string(&mut said)?;
        assert_eq!(ending.0.wait()?.code(), Some(code), "{how}: {said}");
        let lines: Vec<&str> = written.lines().collect();
        for who in ["main", "task"] {
            let theirs: Vec<&str> = lines.iter().copied().filter(|line| line.starts_with(who)).collect();
            assert_eq!(theirs, printed(who), "{how}: {who}'s lines");
        }
        if last.is_empty() {
            assert_eq!(lines.len(), 3000, "{how}");
            assert!(said.contains("Boom"), "{how}: {said}");
        } else {
            assert_eq!(lines.last().copied(), Some(last), "{how}");
            assert_eq!(lines.len(), 3001, "{how}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What the next test builds: everything `std.postgres` does, against the server
/// `FENNEC_TEST_POSTGRES` names, or, with none, against a port nothing listens on.
const POSTGRES_SERVER: &str = r#"from std import postgres
from std.concurrent import TimedOut
from std.crypto import Secret
from std.sql import SqlError

struct Entry:
    path: str
    size: int
    weight: float
    blob: bytes
    seen: bool

struct Count:
    total: int

struct PathOnly:
    missing: str

## What a query's failure was, by its case and whether it says what's wrong.
def said(failure: SqlError) -> str:
    match failure:
        case .Constraint(reason=reason):
            return f"constraint {len(reason) > 0}"
        case .Column(name=name, reason=reason):
            return f"column {name}: {reason}"
        case .Busy():
            return "busy"
        case .Failed(reason=reason):
            return f"failed {len(reason) > 0}"

## What `run` failed with, by `said`, or `worked` when it didn't fail.
def told[T](run: () -> T fails SqlError, worked: str) -> str:
    _ = run() except why:
        return said(why)
    return worked

## What a failure says, whichever kind it is.
def said_of(error: SqlError | TimedOut) -> str:
    match error:
        case TimedOut(after=_):
            return "no connection came free"
        case Constraint(reason=reason) | Busy(reason=reason) | Failed(reason=reason):
            return reason
        case Column(name=name, reason=reason):
            return f"column {name}: {reason}"

def rows_in(db: postgres.PgDatabase) -> int fails SqlError:
    return db.query[Count](t"select count(*) as total from fennec_entries")?[0].total

## Adds a row in a transaction, then fails, so it's rolled back.
def adds_then_fails(db: postgres.PgDatabase) fails SqlError:
    with db.transaction()? as tx:
        path = "rolled back"
        none = bytes([])
        _ = tx.execute(t"insert into fennec_entries values ({path}, {1}, {1.0}, {none}, {True})")?
        fail .Failed(reason="stop")

## Where a server is, as `postgres://user:password@host:port/database` says.
struct Server:
    host: str
    port: int
    user: str
    database: str
    secret: Secret[str]

## The server's URL, without its password, which goes in `password=`.
def url_of(server: Server) -> str:
    return f"postgres://{server.user}@{server.host}:{server.port}/{server.database}"

def run(server: Server, stdout: Stdout, net: Net, entropy: Entropy) fails SqlError | TimedOut:
    with postgres.connect(net, entropy, url_of(server), password=server.secret, pool_size=1, tls=False)? as pool:
        with pool.borrow()? as db:
            # A temporary table is this connection's own, so runs at once can't meet.
            _ = db.execute(t"create temp table fennec_entries (path text primary key, size bigint, weight double precision, blob bytea, seen boolean)")?
            for at in range(3):
                path = f"p{at}"
                size = at * 10
                weight = float(at) * 0.5
                blob = bytes([at, 255])
                seen = at % 2 == 0
                stdout.print(db.execute(t"insert into fennec_entries values ({path}, {size}, {weight}, {blob}, {seen})")?)
            least = 10
            for entry in db.query[Entry](t"select path, size, weight, blob, seen from fennec_entries where size >= {least} order by path")?:
                stdout.print(entry.path, entry.size, entry.weight, len(entry.blob), entry.blob[1], entry.seen)
            # A value can't change what the query means, whatever it says.
            evil = "x'); drop table fennec_entries; --"
            none = bytes([])
            _ = db.execute(t"insert into fennec_entries values ({evil}, {0}, {0.0}, {none}, {False})")?
            stdout.print(rows_in(db)?)
            # Failures say what they are, and the connection goes on.
            path = "p0"
            stdout.print(told(() => db.execute(t"insert into fennec_entries values ({path}, {0}, {0.0}, {none}, {False})")?, worked="inserted twice"))
            stdout.print(told(() => db.execute(t"select from no_such_table")?, worked="no error"))
            stdout.print(told(() => db.query[PathOnly](t"select path from fennec_entries")?, worked="read a column that isn't there"))
            # A transaction that fails changes nothing; one that ends is kept.
            adds_then_fails(db) except rolled_back:
                stdout.print(said(rolled_back), rows_in(db)?)
            kept = "kept"
            with db.transaction()? as tx:
                stdout.print(tx.execute(t"update fennec_entries set path = {kept} where path = {path}")?)
            stdout.print(rows_in(db)?, db.query[Count](t"select count(*) as total from fennec_entries where path = {kept}")?[0].total)

## Signs in with `secret`, and says how it went.
def signing_in(server: Server, secret: Secret[str]?, net: Net, entropy: Entropy) -> str:
    _ = signed_in(server, secret=secret, net=net, entropy=entropy) except error:
        return said_of(error)
    return "signed in"

def signed_in(server: Server, secret: Secret[str]?, net: Net, entropy: Entropy) fails SqlError | TimedOut:
    with postgres.connect(net, entropy, url_of(server), password=secret, tls=False)? as pool:
        with pool.borrow()? as db:
            _ = db.execute(t"select 1")?

def main(stdout: Stdout, net: Net, entropy: Entropy, env: Env):
    # With no server to use, it's a port nothing listens on, and only connecting is tried.
    address = (env.get("FENNEC_TEST_POSTGRES") else "postgres://nobody:nothing@127.0.0.1:1/none").split("//")[1]
    who = address.split("@")[0]
    place = address.split("@")[1]
    rest = place.split(":")[1]
    port = int.parse(rest.split("/")[0]) except InvalidValue(): 5432
    server = Server(
        host=place.split(":")[0],
        port=port,
        user=who.split(":")[0],
        database=rest.split("/")[1],
        secret=Secret.of(who.split(":")[1]),
    )
    _ = run(server, stdout=stdout, net=net, entropy=entropy) except error:
        stdout.print(said_of(error).startswith(f"couldn't connect to {server.host}:{server.port}"))
        return
    stdout.print("28P01" in signing_in(server, secret=Secret.of("not the password"), net=net, entropy=entropy))
    stdout.print(signing_in(server, secret=None, net=net, entropy=entropy))
"#;

/// `std.postgres` signs in to a real server with SCRAM, runs queries with their values as
/// parameters, reads rows into structs, says what failed, and keeps or rolls back a transaction.
/// It needs `FENNEC_TEST_POSTGRES`, like `postgres://user:password@127.0.0.1:5432/database`. With
/// none set it says so, and only checks the driver builds and a refused connection is reported.
#[test]
fn postgres_works_against_a_real_server() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("postgres_server", POSTGRES_SERVER)?;
    if std::env::var_os("FENNEC_TEST_POSTGRES").is_none() {
        eprintln!(
            "skipped the real server: set FENNEC_TEST_POSTGRES to postgres://user:password@host:port/database"
        );
        assert_eq!(printed, "True\n");
        return Ok(());
    }
    assert_eq!(
        printed,
        "1\n1\n1\np1 10 0.5 2 255 False\np2 20 1.0 2 255 True\n4\nconstraint True\nfailed True\n\
         column path: `PathOnly` has no field called `path`\nfailed True 4\n1\n4 1\nTrue\n\
         the server asks for a password, and `connect` wasn't given one\n"
    );
    Ok(())
}

/// The language page's whole program, the chat server, does what the page says of it: rooms are
/// shared by every connection, each message is kept in the database, and a client whose round fails
/// ends only that round, here by a line past the most a line may hold. Without its `except why:`, the same
/// client ends the server. It's run as it's written on the page, but for its port.
#[cfg(unix)]
#[test]
fn the_pages_chat_server_shares_rooms_keeps_messages_and_outlives_a_failed_client() -> std::io::Result<()> {
    use std::io::{BufRead as _, BufReader, Write as _};
    if !ready() {
        return Ok(());
    }
    let (source, unhandled) = the_pages_chat_server()?;
    let (dir, executable) = hostile_built_from("page_chat", &source)?;
    let mut server =
        Running(Command::new(&executable).current_dir(&*dir).stdout(std::process::Stdio::piped()).spawn()?);
    let mut printed = BufReader::new(server.0.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?);
    let mut port = String::new();
    printed.read_line(&mut port)?;
    let port: u16 = port.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let joined = |user: &str| -> std::io::Result<(std::net::TcpStream, BufReader<std::net::TcpStream>)> {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(format!("{user}\nden\n").as_bytes())?;
        let heard = BufReader::new(stream.try_clone()?);
        Ok((stream, heard))
    };
    // What a client hears once it says `line`: the room's last messages, its own the last of them.
    let says = |(stream, heard): &mut (std::net::TcpStream, BufReader<std::net::TcpStream>),
                line: &str,
                own: &str|
     -> std::io::Result<Vec<String>> {
        stream.write_all(format!("{line}\n").as_bytes())?;
        let mut messages = Vec::new();
        while messages.last().is_none_or(|last| last != own) {
            let mut message = String::new();
            if heard.read_line(&mut message)? == 0 {
                break;
            }
            messages.push(message.trim_end().to_owned());
        }
        Ok(messages)
    };
    let too_long = [b"x".repeat(65_537), b"\n".to_vec()].concat();
    let mut ana = joined("ana")?;
    assert_eq!(says(&mut ana, "hello", "ana: hello")?, ["ana joined", "ana: hello"]);
    let mut bo = joined("bo")?;
    assert_eq!(says(&mut bo, "hi", "bo: hi")?, ["ana joined", "ana: hello", "bo joined", "bo: hi"]);
    bo.0.write_all(&too_long)?;
    let mut dropped = String::new();
    printed.read_line(&mut dropped)?;
    assert!(dropped.contains("dropped a client: "), "{dropped}");
    let heard = says(&mut ana, "still here", "ana: still here")?;
    assert_eq!(heard.last().map(String::as_str), Some("ana: still here"));
    drop(server);
    let kept = rows_of(&dir.join("chat.db"), "select author || ': ' || text from messages order by rowid")?;
    assert_eq!(kept, ["ana: hello", "bo: hi", "ana: still here"]);

    let (dir, executable) = hostile_built_from("page_chat_unhandled", &unhandled)?;
    let mut server = Running(
        Command::new(&executable)
            .current_dir(&*dir)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let mut client = std::net::TcpStream::connect(("127.0.0.1", port))?;
    client.write_all(b"bo\nden\n")?;
    client.write_all(&too_long)?;
    let deadline = std::time::Instant::now() + crate::executables::WALL_DEADLINE;
    let ended = loop {
        if let Some(status) = server.0.try_wait()? {
            break status;
        }
        assert!(std::time::Instant::now() < deadline, "the server went on past a failure nothing handled");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(ended.code(), Some(1));
    Ok(())
}

/// The chat server on the language page, on any port, which it prints: as it's written, and with a
/// client's failure passed up by `?` rather than handled.
#[cfg(unix)]
fn the_pages_chat_server() -> std::io::Result<(String, String)> {
    let page = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/language.md"))?;
    let (_, after) = page.split_once("## A whole program").ok_or(std::io::ErrorKind::NotFound)?;
    let (_, after) = after.split_once("```fennec\n").ok_or(std::io::ErrorKind::NotFound)?;
    let (written, _) = after.split_once("```\n").ok_or(std::io::ErrorKind::NotFound)?;
    let source = written.replace(
        "net.listen(9000)? as server:\n",
        "net.listen(0)? as server:\n                stdout.print(server.port)\n",
    );
    assert_ne!(source, written, "the page's chat server listens on another port");
    let handled = " except why:\n                        log.warn(f\"dropped a client: {why}\")\n";
    let unhandled = source.replace(handled, "?\n");
    assert_ne!(source, unhandled, "the page's chat server handles a client's failure another way");
    let unhandled = unhandled.replace("stdout: Stdout):\n    log = Log(out=stdout)\n", "stdout: Stdout):\n");
    let unhandled = unhandled.replace("from std.log import Log\n", "");
    Ok((source, unhandled))
}

/// The one column `query` gives from the SQLite database at `path`, read by a program of its own.
#[cfg(unix)]
fn rows_of(path: &Path, query: &str) -> std::io::Result<Vec<String>> {
    let source = format!(
        "from std import sqlite\nfrom std.sql import SqlError\n\ndef main(fs: Fs, stdout: Stdout) fails SqlError:\n    \
         with sqlite.open(fs, {:?})? as db:\n        for row in db.query[str](t\"{query}\")?:\n            stdout.print(row)\n",
        path.to_string_lossy()
    );
    Ok(printed_by("rows_of", &source)?.lines().map(str::to_owned).collect())
}

/// A Postgres pool lends a connection of its own to each block that borrows one or runs a
/// transaction, up to `pool_size`, and a block past that waits up to `timeout`, then fails with
/// `TimedOut`. It needs `FENNEC_TEST_POSTGRES`, as `postgres_works_against_a_real_server` does.
#[test]
fn a_postgres_pool_lends_each_block_its_own_connection_and_times_out_past_its_size() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    if std::env::var_os("FENNEC_TEST_POSTGRES").is_none() {
        eprintln!(
            "skipped the real server: set FENNEC_TEST_POSTGRES to postgres://user:password@host:port/database"
        );
        return Ok(());
    }
    let source = r#"from std import postgres
from std.concurrent import TimedOut
from std.postgres import PgPool
from std.sql import SqlError

## Which connection a block was lent, by the number the server has for it.
def lent(pool: PgPool) -> int fails SqlError | TimedOut:
    with pool.borrow()? as conn:
        return conn.query[int](t"select pg_backend_pid()")?[0]

def told(pool: PgPool) -> str:
    _ = lent(pool) except why:
        case TimedOut(after=after): return f"none came free in {after}"
        case _: return f"{why}"
    return "lent"

def main(stdout: Stdout, net: Net, entropy: Entropy, env: Env) fails SqlError | TimedOut:
    url = env.secret("FENNEC_TEST_POSTGRES") except .Missing(): return
    with postgres.connect(net, entropy, url, pool_size=2, timeout=100ms, tls=False)? as pool:
        with pool.borrow()? as conn:
            first = conn.query[int](t"select pg_backend_pid()")?[0]
            stdout.print(conn.execute(t"create temp table held as select 1 as n")?)
            with pool.transaction()? as tx:
                second = tx.query[int](t"select pg_backend_pid()")?[0]
                stdout.print(first != second)
                stdout.print(told(pool))
            # The transaction's connection is free again.
            stdout.print(told(pool))
"#;
    assert_eq!(printed_by("postgres_pool", source)?, "1\nTrue\nnone came free in 100ms\nlent\n");
    Ok(())
}

/// Tasks using one SQLite connection wait their turn at it parked: a server's handlers insert on
/// one connection, one of them running a slow query on it, for 70 clients at once. Each call went
/// to a blocking thread that then waited for the connection's lock, so 63 calls behind a slow one
/// held 63 of the blocking pool's threads doing nothing. Now a task takes the connection's turn
/// before its call goes to a blocking thread, and under `FENNEC_COUNTS` no blocking thread waits
/// for the connection: the counts line has no `blocked_waits`, where it had 63 (#1814).
///
/// It's built for a heap audit and run under it on 1, 4 and 16 threads, each run cut off at two
/// minutes: it ends with what it should have printed, nothing live and nothing said.
#[test]
fn tasks_wait_their_turn_at_a_connection_parked() -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let dir = folder("queries-wait-their-turn")?;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let shape = "queries_wait_their_turn";
    let program = dir.join(format!("{shape}.fen"));
    std::fs::copy(fixtures.join(format!("{shape}.fen")), &program)?;
    let executable = dir.join(shape);
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_AUDIT", "1")
        .env("FENNEC_NO_DAEMON", "1")
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{shape}: {}", String::from_utf8_lossy(&built.stderr));
    for threads in ["1", "4", "16"] {
        let ended = Command::new(&executable)
            .env("TMPDIR", &dir)
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_COUNTS", "1")
            .env("FENNEC_THREADS", threads)
            .env_remove("FENNEC_AUDIT_SELFTEST")
            .output_limited(crate::executables::PROGRAM_DEADLINE, std::time::Duration::from_secs(120))?;
        let (printed, said) =
            (String::from_utf8_lossy(&ended.stdout), String::from_utf8_lossy(&ended.stderr));
        assert_eq!(ended.status.code(), Some(0), "on {threads} threads: {printed}{said}");
        assert_eq!(printed, "counted 300000\n70 inserted, 70 rows kept\n", "on {threads} threads: {said}");
        assert!(said.contains(" live 0"), "on {threads} threads: {said}");
        assert!(
            !said.contains("blocked_waits"),
            "a call waited for the connection on a thread, on {threads} threads: {said}"
        );
        assert!(!said.contains("heap audit"), "on {threads} threads: {said}");
    }
    std::fs::remove_dir_all(&dir)
}

/// The real network, natively: a server and a client on this machine, each
/// way a call can come out, and looping over each.
const REAL_NETWORK: &str = "from std.net import NetError, Connection, Server
from std.time import Duration

def reason[T](run: () -> T fails NetError) -> str:
    _ = run() except why:
        return why.message()
    return \"it worked\"

def lines_of(connection: Connection) -> int fails NetError:
    mut count = 0
    for line in connection.lines()?:
        count += len(line)
    return count

def talk(net: Net, stdout: Stdout) -> int fails NetError:
    with net.listen(0)? as server:
        stdout.print(server.port > 0)
        with net.connect(\"localhost\", server.port)? as client:
            stdout.print(client.peer.endswith(f\":{server.port}\"))
            client.write(\"hello\\nfrom a client\\r\\nand more\")?
            with server.accept()? as conn:
                stdout.print(conn.read_line()?)
                stdout.print(conn.read_line()?)
                stdout.print(reason(() => conn.read_line(timeout=20ms)?))
                stdout.print(reason(() => accepting(server, timeout=20ms)?))
                client.write(\"\\n\")?
                stdout.print(conn.read_line()?)
                client.write(\"one\\ntwo\\n\")?
                client.close()
                stdout.print(lines_of(conn)?)
                stdout.print(conn.read_line()?)
                conn.close()
                stdout.print(reason(() => conn.read_line()?))
                stdout.print(reason(() => conn.write(\"gone\")?))
    return 7

def printed_lines(conn: Connection, stdout: Stdout) fails NetError:
    for line in conn.lines()?:
        stdout.print(line)

## Takes the next connection, waiting up to `timeout`, and hangs up, to see how taking one goes.
def accepting(server: Server, timeout: Duration) fails NetError:
    with server.accept(timeout=timeout)? as _:
        pass

## Connects and hangs up, to see how connecting goes.
def connecting(net: Net, host: str, port: int) fails NetError:
    with net.connect(host, port)? as _:
        pass

def looped(net: Net, stdout: Stdout) -> int fails NetError:
    with net.listen(0)? as server:
        with net.connect(\"127.0.0.1\", server.port)? as client:
            client.write(\"looped\\n\")?
        for conn in server:
            printed_lines(conn, stdout)?
            break
        port = server.port
        server.close()
        stdout.print(reason(() => accepting(server, timeout=1s)?))
        return port
    return 0

def main(net: Net, stdout: Stdout):
    stdout.print(reason(() => talk(net, stdout)?))
    port = looped(net, stdout) except .NotFound() | .Refused() | .TimedOut() | .Closed | .Denied() | .Tls() | .Status() | .Other(): 0
    stdout.print(reason(() => connecting(net, host=\"127.0.0.1\", port=port)?) == f\"`127.0.0.1` refused a connection on port {port}\")
";

#[test]
fn the_real_network_works_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("real_network", REAL_NETWORK)
}

/// `net.listen`'s `host=` reaches the runtime from native code, and `server.host` says what it
/// bound: a server on `0.0.0.0` is reached at `127.0.0.1` too, a name, even `localhost`, fails
/// saying what to write, and so does an address that isn't this machine's. That the default isn't
/// reached from the network is the runtime's test,
/// `a_server_listens_on_this_machine_only_unless_its_given_a_host`.
#[test]
fn a_server_listens_where_its_host_says_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "from std.net import NetError

def heard(net: Net, host: str) -> str fails NetError:
    with net.listen(0, host=host)? as server:
        with net.connect(\"127.0.0.1\", server.port)? as client:
            client.write(\"hi\\n\")?
            with server.accept()? as conn:
                line = conn.read_line()?
                said = line else \"nothing\"
                return f\"{server.host} heard {said}\"

def main(net: Net, stdout: Stdout):
    for host in [\"127.0.0.1\", \"0.0.0.0\", \"localhost\", \"192.0.2.1\"]:
        said = heard(net, host) except why:
            stdout.print(f\"{host}: {why.message()}\")
            continue
        stdout.print(f\"{host}: {said}\")
";
    prints_in_both_builds(
        "listen_host",
        source,
        "127.0.0.1: 127.0.0.1 heard hi\n0.0.0.0: 0.0.0.0 heard hi\nlocalhost: `host=\"localhost\"` isn't an address, \
         and a server listens on an address, not a name: leave `host=` out for this machine only, \
         or write `host=\"0.0.0.0\"` for every address\n192.0.2.1: `192.0.2.1` isn't an address of this machine\n",
    )
}

/// The address this machine would send from to reach the network: one of its own that isn't
/// loopback. A UDP socket's `connect` only picks the route, and sends nothing.
fn this_machines_other_address() -> std::io::Result<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind(("0.0.0.0", 0))?;
    // 192.0.2.1 is kept for documentation (RFC 5737), so nothing's there to hear it.
    socket.connect(("192.0.2.1", 9))?;
    let address = socket.local_addr()?.ip();
    assert!(!address.is_loopback() && !address.is_unspecified(), "no address but loopback: {address}");
    Ok(address)
}

/// A UDP socket on port 0 is a client, bound to every address: it sends to this machine's
/// non-loopback address and hears the answer. One on a port named is a server, bound to
/// `127.0.0.1`, so a packet to it at that address isn't heard, until `host="0.0.0.0"` opens it,
/// and what it sends elsewhere fails, saying so. Each says what it's bound to as its `host`. The
/// packet that isn't heard goes from a socket of its own, as Windows tells the socket that sent it
/// that nothing was there.
#[test]
fn a_udp_client_reaches_the_network_and_a_udp_server_only_this_machine_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let other = this_machines_other_address()?.to_string();
    let port = std::net::UdpSocket::bind(("0.0.0.0", 0))?.local_addr()?.port().to_string();
    let source = "from std.net import NetError, UdpSocket

def heard(socket: UdpSocket) -> str:
    packet = socket.receive(timeout=1s) except why:
        return \"nothing\" if why.message().startswith(\"gave up\") else why.message()
    return f\"{len(packet.data)} bytes\"

def main(net: Net, stdout: Stdout) fails NetError:
    with net.udp(port=PORT)? as server:
        with net.udp()? as prober:
            stdout.print(f\"port 0 on {prober.host}, named on {server.host}\")
            prober.send_to(\"one\", \"OTHER:PORT\")?
        stdout.print(f\"named, from off loopback: {heard(server)}\")
        server.send_to(\"out\", \"OTHER:9\") except why:
            stdout.print(why.message())
    with net.udp()? as client:
        with net.udp(port=PORT, host=\"0.0.0.0\")? as server:
            client.send_to(\"two!\", \"OTHER:PORT\")?
            packet = server.receive(timeout=5s)?
            stdout.print(f\"named on 0.0.0.0 heard {len(packet.data)} bytes\")
            server.send_to(\"back\", packet.sender)?
            stdout.print(f\"port 0 heard back: {heard(client)}\")
"
    .replace("OTHER", &other)
    .replace("PORT", &port);
    prints_in_both_builds(
        "udp_hosts",
        &source,
        "port 0 on 0.0.0.0, named on 127.0.0.1\nnamed, from off loopback: nothing\n\
         this socket is on 127.0.0.1, so it reaches only this machine: open it with `host=\"0.0.0.0\"`\n\
         named on 0.0.0.0 heard 4 bytes\nport 0 heard back: 4 bytes\n",
    )
}

/// The server's answers reach a client that's still sending when it's refused. A refused request's answer, here a 413 while the body is still coming, isn't lost to a
/// reset: closing with what the client sent unread resets the connection, which throws away what
/// the client hadn't read yet, the answers before too. Found by fuzzing the
/// server (`fennec-fuzz run http-server`).
#[test]
fn an_http_server_s_refusal_reaches_a_client_still_sending() -> std::io::Result<()> {
    use std::io::{Read, Write};
    if !ready() {
        return Ok(());
    }
    let source = r"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=request.path.encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=10s)
";
    let dir = folder("http_server_refusals")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let connect = || -> std::io::Result<std::net::TcpStream> {
        let stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        Ok(stream)
    };
    // Everything the server says, read as it comes until it closes, or what went wrong.
    let heard = |stream: &mut std::net::TcpStream| -> String {
        let mut heard = Vec::new();
        match stream.read_to_end(&mut heard) {
            Ok(_) => String::from_utf8_lossy(&heard).into_owned(),
            Err(err) => format!("{}[{err}]", String::from_utf8_lossy(&heard)),
        }
    };
    // A body far bigger than the server takes, still being sent when it answers.
    let mut big = connect()?;
    big.write_all(b"POST /up HTTP/1.1\r\nhost: h\r\nContent-Length: 99999999\r\n\r\n")?;
    let _ = big.write_all(&vec![b'x'; 4 << 20]);
    let too_big = heard(&mut big);
    // Answers first, then a refusal, with the rest of what was sent unread.
    let mut pipelined = connect()?;
    pipelined
        .write_all(b"GET /a HTTP/1.1\r\nhost: h\r\n\r\nGET /b HTTP/1.1\r\nhost: h\r\n\r\nNOT HTTP\r\n\r\n")?;
    let _ = pipelined.write_all(&vec![b'y'; 1 << 20]);
    let refused_after = heard(&mut pipelined);
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    // Each closes cleanly once it's answered, with no reset.
    let wanted = [
        "HTTP/1.1 413 Content Too Large\r\ncontent-length: 19\r\nconnection: close\r\n\r\nthe body is too big",
        "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n/aHTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n/b\
         HTTP/1.1 400 Bad Request\r\ncontent-length: 35\r\nconnection: close\r\n\r\nthat isn't an HTTP/1.1 request line",
    ];
    assert_eq!([too_big.as_str(), &refused_after], wanted);
    Ok(())
}

/// The most a body may be, `MOST_BODY` in `std.net`.
const MOST_BODY: usize = 10_485_760;

/// What a server says to a body there's no room for.
const BODY_BUSY: &str = "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 67\r\nconnection: close\r\n\r\n\
                         the server is reading as many bodies as it holds at once: try again";

/// What the server says to a 3-byte body.
const GOT_3: &str = "HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\ngot 3";

/// A server answering each request with its body's length, built natively into a folder of its
/// own, and the folder.
fn body_room_server(name: &str) -> std::io::Result<(Running, u16, fennec_temp::Temp)> {
    let source = r#"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=f"got {len(request.body)}".encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=20s)
"#;
    let dir = folder(&format!("body_room_{name}"))?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let executable = dir.join("serve");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    // What it holds is measured, in `many_stalled_bodies_hold_what_they_sent_not_what_they_named`.
    let mut server = Running(
        Command::new(&executable)
            .envs(measured_asan_options())
            .stdout(std::process::Stdio::piped())
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    Ok((server, port, dir))
}

/// A connection to the server on `port`, read from for no longer than a test may take.
fn body_client(port: u16) -> std::io::Result<std::net::TcpStream> {
    let stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
    Ok(stream)
}

/// A request with a 3-byte body, and what the server says to it.
fn small_body(port: u16) -> std::io::Result<String> {
    use std::io::{Read as _, Write as _};
    let mut stream = body_client(port)?;
    stream.write_all(b"POST /up HTTP/1.1\r\nhost: h\r\nContent-Length: 3\r\nconnection: close\r\n\r\nabc")?;
    let mut heard = Vec::new();
    let _ = stream.read_to_end(&mut heard);
    Ok(String::from_utf8_lossy(&heard).into_owned())
}

/// Everything each of `streams` has said within `wait`, read without waiting on any one.
fn said_within(
    streams: &mut [std::net::TcpStream],
    wait: std::time::Duration,
) -> std::io::Result<Vec<String>> {
    use std::io::Read as _;
    let mut said = vec![String::new(); streams.len()];
    for stream in streams.iter() {
        stream.set_read_timeout(Some(std::time::Duration::from_millis(50)))?;
    }
    let until = std::time::Instant::now() + wait;
    while std::time::Instant::now() < until {
        for (stream, said) in streams.iter_mut().zip(said.iter_mut()) {
            let mut heard = [0_u8; 512];
            match stream.read(&mut heard) {
                Ok(read) => said.push_str(&String::from_utf8_lossy(heard.get(..read).unwrap_or_default())),
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(err) => {
                    said.push('[');
                    said.push_str(&err.to_string());
                    said.push(']');
                }
            }
        }
    }
    Ok(said)
}

/// Every server's request bodies together have 256 MiB of room, so many clients each sending a big
/// body at once can't take the program's memory (runtime exhaustion audit, 2026-11-20), and the
/// room counts what clients have sent, 64 KiB at a time, not what their heads say is coming (HTTP
/// audit, 2026-11-29). Twenty-six clients each send only a head, 25 naming the biggest body there may be and one
/// 6 MiB, 256 MiB in all, and a request with a body is still answered: before, those heads had
/// every body answered 503. Then thirty clients each send all but the last byte of a body that big,
/// half by its length and half as one chunk that big: some are answered 503, and the rest wait, so
/// the room still holds now that it counts bytes sent, however the body's framed.
/// Once they've closed, the room's all back, and a request is answered.
#[test]
fn heads_naming_big_bodies_take_no_room_and_bodies_sent_do() -> std::io::Result<()> {
    use std::io::Write as _;
    if !ready() {
        return Ok(());
    }
    let (server, port, dir) = body_room_server("heads")?;
    let mut heads = Vec::new();
    for head in 0..26 {
        let mut stream = body_client(port)?;
        let length = if head < 25 { MOST_BODY } else { 6_291_456 };
        stream.write_all(
            format!("POST /up HTTP/1.1\r\nhost: h\r\nContent-Length: {length}\r\n\r\n").as_bytes(),
        )?;
        heads.push(stream);
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    let beside_heads = small_body(port)?;
    drop(heads);
    // Each sends all of the biggest body there may be but its last byte, one after another: by its
    // length, or as one chunk that big.
    let rest = vec![b'x'; MOST_BODY - 1];
    let mut started = Vec::new();
    for client in 0..30 {
        let mut stream = body_client(port)?;
        stream.set_write_timeout(Some(std::time::Duration::from_secs(10)))?;
        let head = if client % 2 == 0 {
            format!("POST /up HTTP/1.1\r\nhost: h\r\nContent-Length: {MOST_BODY}\r\n\r\n")
        } else {
            format!("POST /up HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: chunked\r\n\r\n{MOST_BODY:x}\r\n")
        };
        // One that's refused may be closed before it's sent it all.
        let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&rest));
        started.push(stream);
    }
    // Those refused have been answered by now; the rest wait for their last bytes.
    let said = said_within(&mut started, std::time::Duration::from_secs(3))?;
    let refused: Vec<&String> = said.iter().filter(|said| !said.is_empty()).collect();
    drop(started);
    // The room's back once they've gone.
    std::thread::sleep(std::time::Duration::from_millis(500));
    let after = small_body(port)?;
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(beside_heads, GOT_3);
    // At most 25 of the biggest fit, and those sent one after another fill it nearly in turn.
    assert!((5..=10).contains(&refused.len()), "{refused:?}");
    assert!(refused.iter().all(|said| said.as_str() == BODY_BUSY), "{refused:?}");
    assert_eq!(after, GOT_3);
    Ok(())
}

/// The server's resident memory, in KiB, as `ps` reads it.
#[cfg(unix)]
fn resident_kib(pid: u32) -> std::io::Result<u64> {
    let ps = Command::new("ps").args(["-o", "rss=", "-p", &pid.to_string()]).output()?;
    String::from_utf8_lossy(&ps.stdout).trim().parse().map_err(|_| std::io::ErrorKind::InvalidData.into())
}

/// Sixty-four clients at once each name the biggest body there may be, 640 MiB in all, send
/// 256 KiB of it and stall. None is refused, since together they've sent 16 MiB, and a request
/// beside them is answered. The server grows by under 128 MiB, a fifth of what they named, so it
/// never makes room for what a head names. Before, 39 of them were answered 503. Then a client
/// that names a big body, sends a little and stops sending is told its body ended early.
#[cfg(unix)]
#[test]
fn many_stalled_bodies_hold_what_they_sent_not_what_they_named() -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};
    if !ready() {
        return Ok(());
    }
    let (server, port, dir) = body_room_server("stalled")?;
    let pid = server.0.id();
    // Settled after its first request.
    let first = small_body(port)?;
    let before = resident_kib(pid)?;
    let sent = vec![b'x'; 256 * 1024];
    let mut stalled = Vec::new();
    for _ in 0..64 {
        let mut stream = body_client(port)?;
        stream.set_write_timeout(Some(std::time::Duration::from_secs(10)))?;
        stream.write_all(
            format!("POST /up HTTP/1.1\r\nhost: h\r\nContent-Length: {MOST_BODY}\r\n\r\n").as_bytes(),
        )?;
        stream.write_all(&sent)?;
        stalled.push(stream);
    }
    let said = said_within(&mut stalled, std::time::Duration::from_secs(2))?;
    let beside = small_body(port)?;
    let during = resident_kib(pid)?;
    drop(stalled);
    // A body that stops short.
    let mut short = body_client(port)?;
    short.write_all(
        format!("POST /up HTTP/1.1\r\nhost: h\r\nContent-Length: {MOST_BODY}\r\n\r\nabc").as_bytes(),
    )?;
    short.shutdown(std::net::Shutdown::Write)?;
    let mut ended = Vec::new();
    let _ = short.read_to_end(&mut ended);
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(first, GOT_3);
    let refused: Vec<&String> = said.iter().filter(|said| !said.is_empty()).collect();
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(beside, GOT_3);
    // 16 MiB sent, gathered with each connection's own stack and buffers: 36 MiB on a Mac.
    let grew = during.saturating_sub(before);
    assert!(grew < 128 * 1024, "the server grew by {grew} KiB, from {before} KiB");
    assert_eq!(
        String::from_utf8_lossy(&ended),
        "HTTP/1.1 400 Bad Request\r\ncontent-length: 20\r\nconnection: close\r\n\r\nthe body ended early"
    );
    Ok(())
}

/// A server that runs out of files ends the connection that's waited longest for its next request,
/// to take a new one (runtime exhaustion audit, 2026-11-20). Under `ulimit -n 40`, 60 clients come
/// one after another, each sending a request and keeping its connection: every one is answered at
/// once, and the first ones find their connections closed. Before, a client past the limit waited
/// in the listener's queue until an idle connection's own time ran out. On one
/// worker, which ends its own, and on four, which ask each other in turn. Linux only: there a
/// connection that finds no file waits in the queue, where macOS drops it at once, so on macOS the
/// one that found the limit is lost and the room goes to the next.
#[cfg(target_os = "linux")]
#[test]
fn a_server_out_of_files_ends_its_longest_idle_connection_to_take_a_new_one() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = r#"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body="ok".encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=30s)
"#;
    let dir = folder("http_server_out_of_files")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let answer = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";
    for threads in ["1", "4"] {
        let mut server = Running(
            Command::new("sh")
                .args(["-c", "ulimit -n 40 && exec \"$0\"", &executable.to_string_lossy()])
                .env("FENNEC_THREADS", threads)
                .stdout(std::process::Stdio::piped())
                .spawn()?,
        );
        let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
        let mut kept = Vec::new();
        for client in 0..60 {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
            stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
            stream.write_all(format!("GET /{client} HTTP/1.1\r\nhost: here\r\n\r\n").as_bytes())?;
            let mut heard = Vec::new();
            let mut chunk = [0_u8; 256];
            while !heard.ends_with(b"ok") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => heard.extend_from_slice(chunk.get(..read).unwrap_or_default()),
                }
            }
            assert_eq!(String::from_utf8_lossy(&heard), answer, "client {client} on {threads} threads");
            kept.push(stream);
        }
        // The first client's connection was ended to make room: it reads the end.
        let first = kept.first_mut().ok_or(ErrorKind::NotFound)?;
        first.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
        let mut rest = [0_u8; 16];
        assert_eq!(first.read(&mut rest).ok(), Some(0), "the first connection on {threads} threads");
        drop(kept);
        drop(server);
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// On a TLS port, a connection waiting in its handshake is waiting on its client, so it's ended to
/// make room as one waiting for its next request is. Under `ulimit -n 32` a server keeps 16 files
/// for its handlers, so it holds 16 connections before a new one makes room. 16 clients connect and
/// say nothing, then another comes every fifth of a second, and one of the first 16 is ended within
/// 5 seconds. Only the first 16 are watched: one that came later may be dropped for want of a file,
/// which ends it whatever the server does with handshakes. Before, a handshake's wait was never
/// ended, so they held their files for the handshake's whole
/// 10 seconds, and a new client waited 9 seconds on TLS where it waited none on a plain port
/// (Fable 5.2's HTTP audit, finding 3).
#[cfg(unix)]
#[test]
fn a_tls_handshake_waiting_on_its_client_is_ended_to_make_room() -> std::io::Result<()> {
    use std::io::ErrorKind;
    use std::time::Duration;
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = r#"from std.crypto import Secret
from std.net import Certificate, Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body="ok".encode())

def main(net: Net, fs: Fs, stdout: Stdout):
    chain = fs.read_text("chain.pem")?
    key = Secret.of(fs.read_text("key.pem")?)
    with net.listen(0, tls=Certificate(chain=chain, key=key))? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=30s)
"#;
    let dir = folder("http_server_tls_handshake_room")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let testdata = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rt/src/stdlib/testdata");
    std::fs::copy(testdata.join("tls-test-chain.pem"), dir.join("chain.pem"))?;
    std::fs::copy(testdata.join("tls-test-key.pem"), dir.join("key.pem"))?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new("sh")
            .args(["-c", "ulimit -n 32 && exec \"$0\"", &executable.to_string_lossy()])
            .current_dir(&dir)
            .env("FENNEC_THREADS", "1")
            .stdout(std::process::Stdio::piped())
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
    let mut silent: Vec<std::net::TcpStream> =
        (0..16).filter_map(|_| std::net::TcpStream::connect(("127.0.0.1", port)).ok()).collect();
    let started = std::time::Instant::now();
    let mut later = Vec::new();
    let mut ended = false;
    while !ended && started.elapsed() < Duration::from_secs(5) {
        later.extend(std::net::TcpStream::connect(("127.0.0.1", port)).ok());
        ended = one_ended(&mut silent, Duration::from_millis(200));
    }
    assert!(
        ended,
        "none of {} silent connections was ended to make room for {} more within {:?}",
        silent.len(),
        later.len(),
        started.elapsed()
    );
    drop((silent, later));
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server out of files on macOS still takes new clients, by ending its longest-idle connection,
/// as on Linux. There a connection that finds no file is dropped at once, rather than waiting in
/// the listener's queue, so the client that found the limit is lost and the room goes to the next:
/// under `ulimit -n 40`, 60 clients come one after another, each sending a request and keeping its
/// connection, and of any two in a row at least one is answered, half of them in all, and the
/// first finds its connection closed. On one worker and on four.
#[cfg(target_os = "macos")]
#[test]
fn a_server_out_of_files_on_macos_ends_its_longest_idle_connection_for_the_next() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    if !ready() {
        return Ok(());
    }
    let (_dir, executable) = hostile_built("hostile_out_of_files", "30s")?;
    for threads in ["1", "4"] {
        let mut server = Running(
            Command::new("sh")
                .args(["-c", "ulimit -n 40 && exec \"$0\"", &executable.to_string_lossy()])
                .env("FENNEC_THREADS", threads)
                .stdout(std::process::Stdio::piped())
                .spawn()?,
        );
        let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
        let mut kept = Vec::new();
        let mut answered = Vec::new();
        for client in 0..60 {
            let path = format!("/{client}");
            let asked = || -> std::io::Result<(bool, std::net::TcpStream)> {
                let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
                stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
                stream.write_all(format!("GET {path} HTTP/1.1\r\nhost: here\r\n\r\n").as_bytes())?;
                let wanted = hostile_answer(&path);
                let mut heard = vec![0; wanted.len()];
                let read = stream.read_exact(&mut heard);
                Ok((read.is_ok() && heard == wanted.as_bytes(), stream))
            };
            // A connection dropped as it was taken, or reset on the way, is a client lost.
            let (heard, stream) = match asked() {
                Ok((heard, stream)) => (heard, Some(stream)),
                Err(_) => (false, None),
            };
            answered.push(heard);
            kept.extend(stream);
        }
        let shown: String = answered.iter().map(|heard| if *heard { 'a' } else { '-' }).collect();
        assert!(!shown.contains("--"), "on {threads} threads, `a` answered and `-` lost: {shown}");
        assert!(shown.matches('a').count() >= 30, "on {threads} threads, `a` answered and `-` lost: {shown}");
        // The first client's connection was ended to make room: it reads the end.
        let first = kept.first_mut().ok_or(ErrorKind::NotFound)?;
        first.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
        let mut rest = [0_u8; 16];
        assert_eq!(first.read(&mut rest).ok(), Some(0), "the first connection on {threads} threads");
        drop(kept);
        drop(server);
    }
    Ok(())
}

/// A server out of files ends a closing connection's linger to make room, as it ends an idle one.
/// A linger waits on its client, for what it still sends, for a second of quiet or two of a
/// trickle, and wasn't marked as waiting on its client: a server whose files all went to
/// lingering connections took no new one until a linger ran out (found 2026-12-04).
/// Under `ulimit -n 40`, 60 clients come one after another, each asking to close, reading its
/// answer and staying, silent. On macOS a connection that finds no file is dropped at once, so of
/// any two in a row at least one is answered, half of them in all, as for idle connections. Before,
/// every client after the limit was lost until the first lingers ran out. On one worker and on four.
#[cfg(target_os = "macos")]
#[test]
fn a_server_out_of_files_on_macos_ends_a_closing_connections_linger_for_the_next() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    if !ready() {
        return Ok(());
    }
    let (_dir, executable) = hostile_built("hostile_out_of_files_lingering", "30s")?;
    for threads in ["1", "4"] {
        let mut server = Running(
            Command::new("sh")
                .args(["-c", "ulimit -n 40 && exec \"$0\"", &executable.to_string_lossy()])
                .env("FENNEC_THREADS", threads)
                .stdout(std::process::Stdio::piped())
                .spawn()?,
        );
        let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
        let mut kept = Vec::new();
        let mut answered = Vec::new();
        for client in 0..60 {
            let path = format!("/{client}");
            let asked = || -> std::io::Result<(bool, std::net::TcpStream)> {
                let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
                stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
                stream.write_all(
                    format!("GET {path} HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n").as_bytes(),
                )?;
                let wanted = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{path}",
                    path.len()
                );
                let mut heard = vec![0; wanted.len()];
                let read = stream.read_exact(&mut heard);
                Ok((read.is_ok() && heard == wanted.as_bytes(), stream))
            };
            // A connection dropped as it was taken, or reset on the way, is a client lost.
            let (heard, stream) = match asked() {
                Ok((heard, stream)) => (heard, Some(stream)),
                Err(_) => (false, None),
            };
            answered.push(heard);
            kept.extend(stream);
        }
        let shown: String = answered.iter().map(|heard| if *heard { 'a' } else { '-' }).collect();
        assert!(!shown.contains("--"), "on {threads} threads, `a` answered and `-` lost: {shown}");
        assert!(shown.matches('a').count() >= 30, "on {threads} threads, `a` answered and `-` lost: {shown}");
        drop(kept);
        drop(server);
    }
    Ok(())
}

/// A server keeps files for its handlers: near the most the process may open, a new connection
/// first ends the one that's waited longest for its next request. Under `ulimit -n 64`, 80 clients
/// each send a request, read its answer and stay. Then a request whose handler holds one file open
/// while it reads another is answered 200, four times. Before, only a connection that found no file
/// made room, for itself, so the handler's opens found too few and its request was answered 500,
/// "too many open files" (Fable 5.2's HTTP audit, finding 2).
///
/// The handler needs two files because the kernels leave different room. On the Mac an `accept`
/// that finds no file drops the client, and the server holds every file. Linux fails it and leaves
/// the client waiting, so the server ends one idle connection more than it needs and settles one
/// file under its limit (#2786). One open fits in that file on Linux; two don't, on either.
#[cfg(unix)]
#[test]
fn a_server_keeps_files_for_its_handlers_however_many_clients_wait() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    use std::time::Duration;
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = r#"from std.net import Request, Response

def both_files(fs: Fs) -> str fails IoError:
    # The first stays open while the second is read, so this needs two files at once.
    with fs.open("kept.txt")? as held:
        second = fs.read_text("also.txt")?
        return held.read_text()? + second

def respond(request: Request, fs: Fs) -> Response:
    if request.path == "/file":
        text = both_files(fs) except why:
            return Response(status=500, body=f"{why}".encode())
        return Response(status=200, body=text.encode())
    return Response(status=200, body="ok".encode())

def main(net: Net, fs: Fs, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve((request) => respond(request, fs), timeout=30s)
"#;
    let dir = folder("http_server_keeps_files")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    std::fs::write(dir.join("kept.txt"), "the file's text")?;
    std::fs::write(dir.join("also.txt"), ", and another's")?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new("sh")
            .args(["-c", "ulimit -n 64 && exec \"$0\"", &executable.to_string_lossy()])
            .current_dir(&dir)
            .env("FENNEC_THREADS", "1")
            .stdout(std::process::Stdio::piped())
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
    // Clients that each ask once and stay, as keep-alive clients do.
    let mut idle = Vec::new();
    for _ in 0..80 {
        let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) else { continue };
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut answer = [0_u8; 256];
        if stream.write_all(b"GET / HTTP/1.1\r\nhost: here\r\n\r\n").is_ok()
            && stream.read(&mut answer).is_ok()
        {
            idle.push(stream);
        }
    }
    for asked in 0..4 {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.write_all(b"GET /file HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n")?;
        let mut heard = Vec::new();
        let _ = stream.read_to_end(&mut heard);
        let heard = String::from_utf8_lossy(&heard);
        assert!(
            heard.starts_with("HTTP/1.1 200 OK") && heard.ends_with("the file's text, and another's"),
            "request {asked} for the file, with {} clients waiting, heard {heard:?}",
            idle.len()
        );
    }
    drop(idle);
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A crowd of clients each sending a head a byte at a time can't hold every place a server has, as
/// a slowloris attack does (#2999). None of them is ever idle, so before, none could be ended to
/// make room: each held its place for the server's whole `timeout`, and the next client waited
/// behind them, or was dropped. Now, with nothing idle, a server out of room ends the request
/// that's been arriving longest, once it has for two seconds, and one address holding more than an
/// eighth of the room has its own ended first. Under `ulimit -n 64`, 80 clients start a request
/// and send the rest of its head a byte every 200 ms, against a 30 s timeout; three seconds later
/// a client asking is answered, on one worker and on four.
#[cfg(unix)]
#[test]
fn a_crowd_sending_heads_a_byte_at_a_time_is_ended_to_make_room_for_the_next_client() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    if !ready() {
        return Ok(());
    }
    let (dir, executable) = hostile_built("hostile_dripping_heads", "30s")?;
    for threads in ["1", "4"] {
        let mut server = Running(
            Command::new("sh")
                .args(["-c", "ulimit -n 64 && exec \"$0\"", &executable.to_string_lossy()])
                .env("FENNEC_THREADS", threads)
                .stdout(std::process::Stdio::piped())
                .spawn()?,
        );
        let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
        let mut crowd = Vec::new();
        for _ in 0..80 {
            let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) else { continue };
            if stream.write_all(b"GET /slow HTTP/1.1\r\nhost: h\r\nx-slow: ").is_ok() {
                crowd.push(stream);
            }
        }
        let stopped = Arc::new(AtomicBool::new(false));
        let dripping = std::thread::spawn({
            let stopped = Arc::clone(&stopped);
            move || {
                while !stopped.load(Ordering::Relaxed) {
                    // One that's been ended fails its write, and is left out from then on.
                    crowd.retain_mut(|stream| stream.write_all(b"a").is_ok());
                    std::thread::sleep(Duration::from_millis(200));
                }
                crowd.len()
            }
        });
        std::thread::sleep(Duration::from_secs(3));
        // The Mac drops a connection that finds no file as it's accepted, and the crowd took every
        // file: there, the first two tries were lost while places were made, and the third was
        // answered at once. So a client tries again a moment later, as one would, up to ten times.
        let mut heard = String::new();
        let mut tries = 0;
        while tries < 10 && !heard.starts_with("HTTP/1.1 200 OK") {
            if tries > 0 {
                std::thread::sleep(Duration::from_millis(50));
            }
            tries += 1;
            let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) else { continue };
            stream.set_read_timeout(Some(Duration::from_secs(10)))?;
            if stream.write_all(b"GET /next HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n").is_err() {
                continue;
            }
            let mut answer = Vec::new();
            let _ = stream.read_to_end(&mut answer);
            heard = String::from_utf8_lossy(&answer).into_owned();
        }
        stopped.store(true, Ordering::Relaxed);
        let still_dripping =
            dripping.join().map_err(|_| std::io::Error::other("the crowd's thread panicked"))?;
        assert!(
            heard.starts_with("HTTP/1.1 200 OK") && heard.ends_with("/next"),
            "on {threads} threads, with {still_dripping} of the crowd still sending, a client asking {tries} times heard {heard:?}"
        );
        drop(server);
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server whose workers start with hardly a file to spare either says it can't start them or has
/// every one able to wait. Each worker's poll takes files of its own, and one was made as the worker
/// started, when a server's first clients could have taken the last: that worker then blocked its
/// thread on each connection it was given, a crowd sending slowly froze all four, and no client was
/// answered (found 2026-12-23). Under each limit around what four workers take, clients that say
/// nothing are followed by one that asks, which is answered wherever there's a file for it.
#[cfg(unix)]
#[test]
fn workers_started_as_files_run_out_never_block_their_threads() -> std::io::Result<()> {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    if !ready() {
        return Ok(());
    }
    let (dir, executable) = hostile_built("hostile_few_files", "30s")?;
    let mut said_last = String::new();
    for limit in 10..=24 {
        let mut server = Running(
            Command::new("sh")
                .args(["-c", &format!("ulimit -n {limit} && exec \"$0\""), &executable.to_string_lossy()])
                .env("FENNEC_THREADS", "4")
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()?,
        );
        let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
        let quiet: Vec<_> = (0..6).filter_map(|_| TcpStream::connect(("127.0.0.1", port)).ok()).collect();
        let mut heard = String::new();
        if let Ok(mut asking) = TcpStream::connect(("127.0.0.1", port)) {
            // Under one limit there's a file for each worker and none for a client, which waits.
            asking.set_read_timeout(Some(std::time::Duration::from_secs(2)))?;
            let _ = asking.write_all(b"GET /asked HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n");
            let _ = asking.read_to_string(&mut heard);
        }
        let _ = server.0.kill();
        let mut said = String::new();
        if let Some(mut errors) = server.0.stderr.take() {
            errors.read_to_string(&mut said)?;
        }
        drop(quiet);
        assert!(!said.contains("blocked its thread"), "with {limit} files: {said}");
        said_last = said;
    }
    // The Mac gives a process 25 files under any of these limits, and Linux what each says.
    assert!(!said_last.contains("couldn't start"), "24 files weren't enough for four workers: {said_last}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server that runs out of files ends the connection whose answer has waited longest for room,
/// as it ends one waiting for its next request (#2732). Under `ulimit -n 24`, clients ask for an
/// answer of 8 MB, more than a socket's buffers hold, and read its first byte and no more, so
/// each one's write waits for room for good, holding its file, until one finds no file. Past the
/// limit, a client that reads its answer was locked out: no connection waited for a next request,
/// so none was ended. Now the oldest such write fails as closed, its connection closes, and the
/// new one is taken. On Linux the new connection waits in the listener's queue for that. macOS
/// drops a connection that finds no file at once, so there one past the limit can be lost, and
/// once a waiting client has read its connection's end, the next is taken.
#[cfg(unix)]
#[test]
fn a_server_out_of_files_ends_the_write_that_waited_longest_for_room() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    use std::time::Duration;
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = r#"from std.net import Request, Response

def respond(request: Request) -> Response:
    if request.path == "/big":
        return Response(status=200, body=("x" * 8_000_000).encode())
    return Response(status=200, body="ok".encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=30s)
"#;
    let dir = folder("http_server_out_of_files_writing")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new("sh")
            .args(["-c", "ulimit -n 24 && exec \"$0\"", &executable.to_string_lossy()])
            .env("FENNEC_THREADS", "1")
            .stdout(std::process::Stdio::piped())
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    // Clients whose answers wait for room, until one finds no file: on Linux, with every write
    // ended in turn to take the next, none does, and all 40 are past the limit.
    let mut waiting = Vec::new();
    while waiting.len() < 40 {
        let Some(stream) = asking_for_a_big_answer(address)? else { break };
        waiting.push(stream);
    }
    // A client that reads its answer, past the limit, is answered once the oldest write is ended.
    let mut heard = Vec::new();
    for _ in 0..if cfg!(target_os = "macos") { 2 } else { 1 } {
        let mut stream = std::net::TcpStream::connect(address)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let _ = stream.write_all(b"GET /small HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n");
        heard.clear();
        let _ = stream.read_to_end(&mut heard);
        if !heard.is_empty() {
            break;
        }
        assert!(
            one_ended(&mut waiting, Duration::from_secs(10)),
            "a reading client found no file, and no write was ended for it"
        );
    }
    assert_eq!(
        String::from_utf8_lossy(&heard),
        "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"
    );
    drop(waiting);
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A client of `a_server_out_of_files_ends_the_write_that_waited_longest_for_room` that asks for
/// the big answer and has read its first byte, or `None` when its connection found no file. Its
/// small receive buffer keeps the server's write waiting.
#[cfg(unix)]
fn asking_for_a_big_answer(address: std::net::SocketAddr) -> std::io::Result<Option<std::net::TcpStream>> {
    use std::io::{Read, Write};
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None)?;
    socket.set_recv_buffer_size(4096)?;
    socket.connect(&address.into())?;
    let mut stream = std::net::TcpStream::from(socket);
    stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
    let mut first = [0_u8; 1];
    let answered =
        stream.write_all(b"GET /big HTTP/1.1\r\nhost: here\r\n\r\n").and_then(|()| stream.read(&mut first));
    Ok(matches!(answered, Ok(1)).then_some(stream))
}

/// Whether one of `waiting`'s connections reads to its end within `within`, as the one the server
/// ended does: what each has been sent is read as it comes, so the ended one's end is reached, and
/// the others' writes only go on, to wait again.
#[cfg(unix)]
fn one_ended(waiting: &mut [std::net::TcpStream], within: std::time::Duration) -> bool {
    use std::io::Read;
    let started = std::time::Instant::now();
    let mut sent = vec![0_u8; 1 << 16];
    while started.elapsed() < within {
        for stream in &mut *waiting {
            if stream.set_nonblocking(true).is_err() {
                return false;
            }
            loop {
                match stream.read(&mut sent) {
                    Ok(0) => return true,
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(error) => return error.kind() == std::io::ErrorKind::ConnectionReset,
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// A server out of files to clients that never read a byte of their answers still answers the
/// next client, on one worker and on four (#2732). Under `ulimit -n 40`, 60 clients each send
/// pipelined requests with 1000-byte paths until what they sent backs up, and read nothing, so
/// each one's answer waits for room for good, as in the issue. `serve`'s `timeout` is 60 s, longer
/// than the test, so only ending the write that waited longest makes room. Then 10 clients that
/// read their answers come one after another, and each is answered. On four workers, the one
/// taking connections may have no write of its own to end, and asks the others. macOS drops a
/// connection that finds no file, so there a reading client may be lost, and once a waiting
/// client's connection is seen ended, the next try is taken.
#[cfg(unix)]
#[test]
fn a_server_out_of_files_to_clients_that_never_read_still_answers_the_next() -> std::io::Result<()> {
    use std::io::ErrorKind;
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = r"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=request.path.encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=60s)
";
    let dir = folder("http_server_out_of_files_never_read")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for threads in ["1", "4"] {
        let mut server = Running(
            Command::new("sh")
                .args(["-c", "ulimit -n 40 && exec \"$0\"", &executable.to_string_lossy()])
                .env("FENNEC_THREADS", threads)
                .stdout(std::process::Stdio::piped())
                .spawn()?,
        );
        let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        // On Linux every one is taken, each past the limit by ending the oldest write; on macOS
        // one that finds no file is dropped, and its writes fail.
        let mut waiting = Vec::new();
        for _ in 0..60 {
            if let Some(stream) = never_reading(address)? {
                waiting.push(stream);
            }
        }
        for client in 0..10 {
            let heard = read_past_never_readers(address, client, &mut waiting)?;
            let path = format!("/ok{client}");
            let answer = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{path}",
                path.len()
            );
            assert_eq!(heard, answer, "client {client} on {threads} threads, past 60 that never read");
        }
        drop(waiting);
        drop(server);
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A client of `a_server_out_of_files_to_clients_that_never_read_still_answers_the_next` that
/// sends pipelined requests until what it sent backs up, for 100 ms on end, and never reads, or
/// `None` when its connection was dropped. Its small receive buffer has the server's write wait
/// soon. A request is sent on from where a short write left it, so every one is whole.
#[cfg(unix)]
fn never_reading(address: std::net::SocketAddr) -> std::io::Result<Option<std::net::TcpStream>> {
    use std::io::{ErrorKind, Write};
    use std::time::{Duration, Instant};
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None)?;
    socket.set_recv_buffer_size(4096)?;
    socket.connect(&address.into())?;
    let mut stream = std::net::TcpStream::from(socket);
    stream.set_nonblocking(true)?;
    let request = format!("GET /{} HTTP/1.1\r\nhost: here\r\n\r\n", "x".repeat(1000)).into_bytes();
    let (started, mut at, mut backed_up) = (Instant::now(), 0, 0);
    while backed_up < 5 {
        if started.elapsed() > Duration::from_secs(10) {
            return Err(std::io::Error::new(
                ErrorKind::TimedOut,
                "a client that never reads never backed up",
            ));
        }
        match stream.write(request.get(at..).unwrap_or_default()) {
            Ok(wrote) => (at, backed_up) = ((at + wrote) % request.len(), 0),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                backed_up += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return Ok(None),
        }
    }
    Ok(Some(stream))
}

/// What a client asking for `/ok<client>` and reading its answer is told, past the clients in
/// `waiting`, which never read. On Linux it's one try; on macOS, where a connection that found no
/// file is dropped, up to three, each after one of `waiting`'s connections is seen ended, as the
/// one whose write the server ended for it is. One seen ended is taken out of `waiting`.
#[cfg(unix)]
fn read_past_never_readers(
    address: std::net::SocketAddr,
    client: usize,
    waiting: &mut Vec<std::net::TcpStream>,
) -> std::io::Result<String> {
    use std::io::{Read, Write};
    let mut heard = Vec::new();
    for _ in 0..if cfg!(target_os = "macos") { 3 } else { 1 } {
        // Ends seen before this try aren't for it.
        let _ = seen_ended(waiting, std::time::Duration::ZERO);
        let mut stream = std::net::TcpStream::connect(address)?;
        stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
        let _ = stream.write_all(
            format!("GET /ok{client} HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n").as_bytes(),
        );
        heard.clear();
        let _ = stream.read_to_end(&mut heard);
        if !heard.is_empty() || !seen_ended(waiting, std::time::Duration::from_secs(10)) {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&heard).into_owned())
}

/// Whether one of `waiting`'s connections is seen ended within `within`, by the error its reset
/// leaves on it, which is taken without reading what it was sent. Those seen are taken out.
#[cfg(unix)]
fn seen_ended(waiting: &mut Vec<std::net::TcpStream>, within: std::time::Duration) -> bool {
    let started = std::time::Instant::now();
    loop {
        let before = waiting.len();
        waiting.retain(|stream| matches!(stream.take_error(), Ok(None)));
        if waiting.len() < before {
            return true;
        }
        if started.elapsed() >= within {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A native server gives a whole request, its head and body, one `timeout`, so a client sending a
/// body a byte at a time is cut off once it passes rather than held for as long as it keeps sending:
/// by its length, or in chunks of a byte each.
#[test]
fn a_native_server_cuts_off_a_request_sent_a_byte_at_a_time() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    if !ready() {
        return Ok(());
    }
    let source = r"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=request.path.encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=1s)
";
    let dir = folder("http_server_trickle")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
    let framings: [(&[u8], &[u8]); 2] = [
        (b"POST /slow HTTP/1.1\r\nhost: h\r\nContent-Length: 1000\r\n\r\n", b"x"),
        (b"POST /slow HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: chunked\r\n\r\n", b"1\r\nx\r\n"),
    ];
    for (head, piece) in framings {
        let mut trickle = std::net::TcpStream::connect(("127.0.0.1", port))?;
        trickle.set_read_timeout(Some(std::time::Duration::from_millis(100)))?;
        trickle.write_all(head)?;
        // A byte of the body each tenth of a second, each well within the timeout, for up to 20
        // seconds: with only each read timed, each read gets its byte and this never ends.
        let started = std::time::Instant::now();
        let mut heard = Vec::new();
        let mut closed = false;
        while started.elapsed() < std::time::Duration::from_secs(20) {
            if trickle.write_all(piece).is_err() {
                closed = true;
                break;
            }
            let mut buffer = [0; 512];
            match trickle.read(&mut buffer) {
                Ok(0) => {
                    closed = true;
                    break;
                }
                Ok(read) => heard.extend_from_slice(&buffer[..read]),
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => {
                    closed = true;
                    break;
                }
            }
        }
        let framed = String::from_utf8_lossy(head);
        assert!(closed, "the server still held a request sent a byte at a time after 20 seconds: {framed}");
        // Cut off at its timeout, with nothing said, rather than refused at once.
        let said = String::from_utf8_lossy(&heard);
        assert!(heard.is_empty(), "{framed}: {said}");
        assert!(started.elapsed() >= std::time::Duration::from_millis(900), "{framed}: cut off at once");
    }
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Each line framing a chunked body is refused once it's past what it may hold, as it's read, not
/// once its end comes (found 2026-12-04): a size line past its 1,024 bytes, more than its
/// ending after a chunk's data, and a trailer past what's left of the framing's 1 MiB. Each is sent
/// with no end and answered at once, well within the request's 30 s. Before, a size line was read
/// up to a mebibyte before its 1,024 were checked, so the first wasn't answered at all while its
/// end didn't come, and the server held all of it.
#[test]
fn a_chunked_bodys_framing_line_is_refused_once_its_past_its_most() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    if !ready() {
        return Ok(());
    }
    let source = r"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=request.path.encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=30s)
";
    let dir = folder("http_server_chunk_lines")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
    let head = "POST /up HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: chunked\r\n\r\n";
    let lines: [(String, &str, &str); 3] = [
        (format!("{head}{}", "f".repeat(2000)), "400", "a chunk's size line is too long"),
        (format!("{head}1\r\nx{}", "y".repeat(100)), "400", "a chunk's data doesn't end where its size says"),
        (format!("{head}0\r\nx-a: {}", "b".repeat(1_100_000)), "431", "the trailers are too big"),
    ];
    for (sent, status, reason) in lines {
        let mut client = std::net::TcpStream::connect(("127.0.0.1", port))?;
        client.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
        let started = std::time::Instant::now();
        // The server may close before it's all been sent.
        let _ = client.write_all(sent.as_bytes());
        let mut answer = Vec::new();
        let _ = client.read_to_end(&mut answer);
        let said = String::from_utf8_lossy(&answer);
        let shown: String = sent.chars().take(head.len() + 12).collect();
        assert!(
            said.starts_with(&format!("HTTP/1.1 {status}")) && said.contains(reason),
            "{shown:?}: {said}"
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "{shown:?}: answered late");
    }
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A request's `timeout` starts with its first byte, so a client that keeps its connection open
/// between requests doesn't have the wait taken from its next one (#2999).
///
/// The server gives up on a client that keeps it waiting past its 3 seconds for a next request, or
/// whose request takes longer than that, as it should. On a busy machine the client's sleeps can
/// wake late, as on main's macOS CI (run 47088161906), so it measures both at most, and the server
/// is held to answering only when the client kept within them. Each byte is sent at its own time
/// from the first, so one late wake doesn't push every byte after it later.
#[test]
fn a_native_server_times_a_next_request_from_its_first_byte_not_from_the_last_answer() -> std::io::Result<()>
{
    use std::io::{ErrorKind, Read, Write};
    use std::time::{Duration, Instant};
    // The server's `timeout`: for the wait for a next request, and for a request from its first byte.
    const TIMEOUT: Duration = Duration::from_secs(3);
    if !ready() {
        return Ok(());
    }
    let source = r"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=request.path.encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=3s)
";
    let dir = folder("http_server_keep_alive_gap")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
    let mut client = std::net::TcpStream::connect(("127.0.0.1", port))?;
    client.set_read_timeout(Some(Duration::from_millis(100)))?;
    let mut writer = client.try_clone()?;
    // What the client hears until `wanted` comes, the connection closes, or `within` passes.
    let mut hear = |wanted: &str, within: Duration| -> String {
        let started = Instant::now();
        let mut heard = Vec::new();
        while started.elapsed() < within && !String::from_utf8_lossy(&heard).contains(wanted) {
            let mut buffer = [0; 512];
            match client.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => heard.extend_from_slice(&buffer[..read]),
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
        }
        String::from_utf8_lossy(&heard).into_owned()
    };
    let asked_first = Instant::now();
    writer.write_all(b"GET /first HTTP/1.1\r\nHost: here\r\n\r\n")?;
    let first = hear("/first", Duration::from_secs(5));
    // Two of the three seconds kept open, then the next request a byte at a time over two more:
    // timed from the first answer, it runs out a second before its last byte.
    std::thread::sleep(Duration::from_secs(2));
    let mut sent_all = true;
    // How long the server waited for the next request, at most: from before the first was sent to
    // after the next one's first byte.
    let mut kept_waiting = Duration::ZERO;
    let began = Instant::now();
    for (at, byte) in b"GET /second HTTP/1.1\r\nHost: here\r\n\r\n".iter().enumerate() {
        let due = began + Duration::from_millis(55) * u32::try_from(at).unwrap_or(u32::MAX);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let sent = writer.write_all(&[*byte]);
        if at == 0 {
            kept_waiting = asked_first.elapsed();
        }
        if sent.is_err() {
            sent_all = false;
            break;
        }
    }
    // How long the request took, at most: from before its first byte to after its last.
    let took = began.elapsed();
    let second = hear("/second", Duration::from_secs(3));
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    assert!(first.starts_with("HTTP/1.1 200 OK") && first.ends_with("/first"), "{first}");
    if kept_waiting < TIMEOUT && took < TIMEOUT {
        assert!(
            sent_all && second.starts_with("HTTP/1.1 200 OK") && second.ends_with("/second"),
            "{second:?}, with the server kept waiting {kept_waiting:?} and the request taking {took:?}"
        );
    } else {
        eprintln!(
            "the server was kept waiting {kept_waiting:?} and the request took {took:?}, so it may give up"
        );
    }
    Ok(())
}

/// How many writes a run asked of its connections, from what it said under `FENNEC_COUNTS`.
fn connection_writes(said: &str) -> Option<u64> {
    let line = said.lines().find(|line| line.starts_with("copies "))?;
    let mut words = line.split(' ');
    words.by_ref().find(|word| *word == "connection_writes")?;
    words.next()?.parse().ok()
}

/// How many bytes a run allocated in all, from what it said under `FENNEC_COUNTS`.
#[cfg(unix)]
fn allocated_bytes(said: &str) -> Option<u64> {
    let line = said.lines().find(|line| line.starts_with("copies "))?;
    let mut words = line.split(' ');
    words.by_ref().find(|word| *word == "allocated_bytes")?;
    words.next()?.parse().ok()
}

/// A server reads a body that comes in many pieces into one buffer with room to grow, so a 10 MB
/// upload allocates a few times its size, where joining each piece onto what came before with
/// `+` copied all of it again for each piece: about 840 MB. The work is counted, not timed. It stops
/// the server with SIGTERM, so it runs where there are signals.
#[test]
#[cfg(unix)]
fn a_served_body_read_in_many_pieces_is_copied_about_once() -> std::io::Result<()> {
    use std::io::{BufRead, Read, Write};
    if !ready() {
        return Ok(());
    }
    let dir = folder("served_body_once")?;
    let server = built_in(
        &dir,
        "serve",
        r#"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=f"{len(request.body)}".encode())

def main(net: Net, signals: Signals, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=60s, until=signals, grace=2s)
"#,
    )?;
    let mut serving = Running(
        Command::new(&server)
            .env("FENNEC_COUNTS", "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?,
    );
    let mut printed = std::io::BufReader::new(serving.0.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?);
    let mut port = String::new();
    printed.read_line(&mut port)?;
    let port: u16 = port.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let size = 10_000_000_usize;
    let mut client = std::net::TcpStream::connect(("127.0.0.1", port))?;
    client.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
    client.write_all(
        format!("POST /up HTTP/1.1\r\nhost: h\r\ncontent-length: {size}\r\nconnection: close\r\n\r\n")
            .as_bytes(),
    )?;
    // In pieces of 16 KiB, so the server reads it in hundreds.
    for piece in vec![b'x'; size].chunks(16 * 1024) {
        client.write_all(piece)?;
    }
    let mut answer = String::new();
    client.read_to_string(&mut answer)?;
    assert!(answer.ends_with("10000000"), "{answer}");
    terminate(&serving)?;
    let mut said = String::new();
    serving.0.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?.read_to_string(&mut said)?;
    std::fs::remove_dir_all(&dir)?;
    let allocated = allocated_bytes(&said).unwrap_or(u64::MAX);
    assert!(allocated < 8 * 10_000_000, "a 10 MB body allocated {allocated} bytes: {said}");
    Ok(())
}

/// `source` built natively in `dir` as `name`.
fn built_in(dir: &Path, name: &str, source: &str) -> std::io::Result<PathBuf> {
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, source)?;
    let executable = dir.join(name);
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    Ok(executable)
}

/// A response's head and body go out in one write, so it goes in one packet: written apart, the
/// body waits for the client to acknowledge the head, which it may hold back for 40 ms. Counted
/// under `FENNEC_COUNTS`: three responses, two with a body, are three writes.
#[cfg(unix)]
#[test]
fn a_response_goes_out_in_one_write() -> std::io::Result<()> {
    use std::io::{BufRead, Read, Write};
    if !ready() {
        return Ok(());
    }
    let dir = folder("one_write_response")?;
    let server = built_in(
        &dir,
        "serve",
        r#"from std.net import Request, Response

def respond(request: Request) -> Response:
    match request.path:
        case "/missing":
            return Response(status=404)
        case _:
            return Response(status=200, body=f"at {request.path}".encode())

def main(net: Net, signals: Signals, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=60s, until=signals, grace=2s)
"#,
    )?;
    let mut serving = Running(
        Command::new(&server)
            .env("FENNEC_COUNTS", "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?,
    );
    let mut printed = std::io::BufReader::new(serving.0.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?);
    let mut port = String::new();
    printed.read_line(&mut port)?;
    let port: u16 = port.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let mut client = std::net::TcpStream::connect(("127.0.0.1", port))?;
    client.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
    client.write_all(
        b"GET /a HTTP/1.1\r\nhost: h\r\n\r\nGET /missing HTTP/1.1\r\nhost: h\r\n\r\nGET /b HTTP/1.1\r\nhost: h\r\nconnection: close\r\n\r\n",
    )?;
    let mut answers = String::new();
    client.read_to_string(&mut answers)?;
    assert_eq!(answers.matches("HTTP/1.1 ").count(), 3, "{answers}");
    terminate(&serving)?;
    let mut said = String::new();
    serving.0.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?.read_to_string(&mut said)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(connection_writes(&said), Some(3), "{said}");
    Ok(())
}

/// A request's head and body go out in one write too: two posts with a body are two writes.
#[test]
fn a_request_goes_out_in_one_write() -> std::io::Result<()> {
    use std::io::{Read, Write};
    if !ready() {
        return Ok(());
    }
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    // A server here, which answers each post once it's all come, and closes.
    let answering = std::thread::spawn(move || -> std::io::Result<()> {
        for _ in 0..2 {
            let (mut conn, _) = listener.accept()?;
            conn.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
            let mut heard = Vec::new();
            let mut buffer = [0; 4096];
            while !String::from_utf8_lossy(&heard).ends_with("\r\n\r\ndata") {
                let got = conn.read(&mut buffer)?;
                if got == 0 {
                    break;
                }
                heard.extend_from_slice(buffer.get(..got).unwrap_or_default());
            }
            conn.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok")?;
        }
        Ok(())
    });
    let dir = folder("one_write_request")?;
    let poster = built_in(
        &dir,
        "post",
        r#"from std.net import NetError

def main(net: Net, args: Args, stdout: Stdout) fails NetError:
    port = int.parse(args[0]) except InvalidValue(): 0
    for path in ["/a", "/b"]:
        answer = net.post(f"http://127.0.0.1:{port}{path}", body="data", timeout=10s)?
        stdout.print(answer.status, answer.text())
"#,
    )?;
    let ran = Command::new(&poster).arg(port.to_string()).env("FENNEC_COUNTS", "1").output_within()?;
    answering.join().map_err(|_| std::io::Error::other("the answering thread panicked"))??;
    std::fs::remove_dir_all(&dir)?;
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "200 ok\n200 ok\n", "{said}");
    assert_eq!(connection_writes(&said), Some(2), "{said}");
    Ok(())
}

/// An HTTP server natively: a handler answers each request, a connection stays open for more
/// until it asks to close, and what's too big or isn't HTTP is answered without the handler.
#[test]
fn an_http_server_answers_natively() -> std::io::Result<()> {
    use std::io::{Read, Write};
    if !ready() {
        return Ok(());
    }
    let source = r#"from std.net import Request, Response

def respond(request: Request) -> Response:
    match request.path:
        case "/hello":
            name = request.query.get("name") else "you"
            return Response(status=200, body=f"hello, {name}".encode())
        case "/echo":
            return Response(status=201, headers={"x-method": request.method}, body=request.body)
        case _:
            return Response(status=404)

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=10s)
"#;
    let dir = folder("http_server")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    // Everything the server says on one connection, once it closes it.
    let exchange = |asked: &[u8]| -> std::io::Result<String> {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(asked)?;
        let mut heard = String::new();
        stream.read_to_string(&mut heard)?;
        Ok(heard)
    };
    let kept = exchange(
        b"GET /hello?name=red%20fox HTTP/1.1\r\nHost: x\r\n\r\n\
          POST /echo HTTP/1.1\r\nhost: h\r\nContent-Length: 3\r\n\r\nden\
          GET /missing HTTP/1.1\r\nhost: h\r\nConnection: close\r\n\r\n",
    );
    let chunked = exchange(
        b"POST /echo HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\nden\r\n0\r\n\r\n",
    );
    let not_http = exchange(b"HELLO THERE\r\n\r\n");
    let too_big = exchange(b"POST /echo HTTP/1.1\r\nhost: h\r\nContent-Length: 99999999\r\n\r\n");
    let many = format!("GET / HTTP/1.1\r\nhost: h\r\n{}\r\n", "X-A: b\r\n".repeat(101));
    let many_headers = exchange(many.as_bytes());
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        kept?,
        "HTTP/1.1 200 OK\r\ncontent-length: 14\r\n\r\nhello, red fox\
         HTTP/1.1 201 Created\r\nx-method: POST\r\ncontent-length: 3\r\n\r\nden\
         HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
    );
    assert_eq!(
        chunked?,
        "HTTP/1.1 201 Created\r\nx-method: POST\r\ncontent-length: 3\r\nconnection: close\r\n\r\nden"
    );
    assert!(not_http?.starts_with("HTTP/1.1 400 Bad Request\r\n"));
    assert!(too_big?.starts_with("HTTP/1.1 413 Content Too Large\r\n"));
    assert!(many_headers?.starts_with("HTTP/1.1 431 Request Header Fields Too Large\r\n"));
    Ok(())
}

/// A handler that fails, given to `serve` with no `Log`, has its request answered 500 and its
/// failure written to standard error as one line, as the runtime writes a crash's report. The same
/// connection then serves its next request, and the server takes the next connection. The path,
/// decoded, holds a line break and a terminal's escape, written escaped, and a path as long as a
/// client likes makes a line of at most about a thousand characters, ending in `…`. The path is in
/// quotes, so one that says ` failed: ` can't pass for the line's own words, and a paragraph
/// separator and a right-to-left override in it are written escaped (HTTP audit, 2026-11-29).
/// Nothing of the failure is in the answer.
#[test]
fn a_failed_handler_is_answered_500_and_reported_on_standard_error() -> std::io::Result<()> {
    use std::io::{Read, Write};
    if !ready() {
        return Ok(());
    }
    let source = r#"from std.net import Request, Response

error Refused:
    Said(words: str)

def respond(request: Request) -> Response fails Refused:
    if request.path.startswith("/fail"):
        fail .Said(words="the secret")
    return Response(status=200, body=f"hello {request.path}".encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=10s)
"#;
    let dir = folder("http_server_failed")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let reported = dir.join("stderr");
    let mut server = Running(
        Command::new(&executable)
            .stdout(std::process::Stdio::piped())
            .stderr(std::fs::File::create(&reported)?)
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let exchange = |asked: &[u8]| -> std::io::Result<String> {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(asked)?;
        let mut heard = String::new();
        stream.read_to_string(&mut heard)?;
        Ok(heard)
    };
    let kept = exchange(
        b"GET /fail%0d%0aINFO%20forged%1b[31m HTTP/1.1\r\nHost: x\r\n\r\n\
          GET /den HTTP/1.1\r\nhost: h\r\nConnection: close\r\n\r\n",
    );
    let long = exchange(
        format!("GET /fail{} HTTP/1.1\r\nhost: h\r\nConnection: close\r\n\r\n", "a".repeat(3000)).as_bytes(),
    );
    let forged =
        exchange(b"GET /fail%e2%80%a9%e2%80%ae%22%20failed:%20nothing%20user=admin HTTP/1.1\r\nhost: h\r\nConnection: close\r\n\r\n");
    let after = exchange(b"GET /burrow HTTP/1.1\r\nhost: h\r\nConnection: close\r\n\r\n");
    drop(server);
    let said = std::fs::read_to_string(&reported)?;
    std::fs::remove_dir_all(&dir)?;
    let failed = "HTTP/1.1 500 Internal Server Error\r\ncontent-length: 39\r\n";
    assert_eq!(
        kept?,
        format!(
            "{failed}\r\nthe server couldn't answer this request\
             HTTP/1.1 200 OK\r\ncontent-length: 10\r\nconnection: close\r\n\r\nhello /den"
        )
    );
    assert_eq!(long?, format!("{failed}connection: close\r\n\r\nthe server couldn't answer this request"));
    assert_eq!(forged?, format!("{failed}connection: close\r\n\r\nthe server couldn't answer this request"));
    assert_eq!(after?, "HTTP/1.1 200 OK\r\ncontent-length: 13\r\nconnection: close\r\n\r\nhello /burrow");
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 3, "{said}");
    assert_eq!(lines[0], r#"GET "/fail\r\nINFO forged\u{1b}[31m" failed: Refused.Said(words="the secret")"#);
    assert!(lines[1].starts_with("GET \"/failaaaa") && lines[1].ends_with('…'), "{said}");
    assert!(lines[1].chars().count() <= 1_001, "{said}");
    assert_eq!(
        lines[2],
        r#"GET "/fail\u{2029}\u{202e}%22 failed: nothing user=admin" failed: Refused.Said(words="the secret")"#
    );
    Ok(())
}

/// A header sent twice reaches the handler once, as HTTP says: a list's values joined, `cookie`'s
/// with `; `, and one HTTP has as a single value, as `authorization`, refused with a 400. A
/// `connection` header is a list, so `keep-alive, close` closes, and an HTTP/1.0 request kept with
/// `keep-alive` has its answer say so (#2788). Before, the last of any header
/// was kept alone, so a second `cookie` lost the first, `keep-alive, close` kept the connection,
/// and a kept HTTP/1.0 answer said nothing, so its client took the connection to close.
#[test]
fn an_http_server_reads_repeated_headers_and_connection_lists_as_http_says() -> std::io::Result<()> {
    use std::io::{Read, Write};
    if !ready() {
        return Ok(());
    }
    let source = r#"from std.net import Request, Response

def respond(request: Request) -> Response:
    tag = request.headers.get("x-tag") else "none"
    cookie = request.headers.get("cookie") else "none"
    return Response(status=200, body=f"{tag} | {cookie}".encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=10s)
"#;
    let dir = folder("http_server_repeated_headers")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    // Everything the server says on one connection, once it closes it.
    let exchange = |asked: &[u8]| -> std::io::Result<String> {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(asked)?;
        let mut heard = String::new();
        stream.read_to_string(&mut heard)?;
        Ok(heard)
    };
    let joined = exchange(
        b"GET / HTTP/1.1\r\nHost: x\r\nX-Tag: one\r\nCookie: a=1\r\nx-tag: two\r\nCookie: b=2\r\n\
          Connection: keep-alive, close\r\n\r\nGET /never HTTP/1.1\r\nHost: x\r\n\r\n",
    );
    let single = exchange(b"GET / HTTP/1.1\r\nHost: x\r\nAuthorization: a\r\nauthorization: b\r\n\r\n");
    let old =
        exchange(b"GET / HTTP/1.0\r\nConnection: Keep-Alive\r\n\r\nGET / HTTP/1.0\r\nX-Tag: last\r\n\r\n");
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        joined?,
        "HTTP/1.1 200 OK\r\ncontent-length: 19\r\nconnection: close\r\n\r\none, two | a=1; b=2"
    );
    assert_eq!(
        single?,
        "HTTP/1.1 400 Bad Request\r\ncontent-length: 44\r\nconnection: close\r\n\r\n\
         there's more than one `authorization` header"
    );
    assert_eq!(
        old?,
        "HTTP/1.1 200 OK\r\ncontent-length: 11\r\nconnection: keep-alive\r\n\r\nnone | none\
         HTTP/1.1 200 OK\r\ncontent-length: 11\r\nconnection: close\r\n\r\nlast | none"
    );
    Ok(())
}

/// The server's answers reach a client that's still sending when it's refused, and a blank line
/// between requests is passed over, as HTTP/1.1 says a server should (RFC 9112, 2.2), rather than
/// closing. A refused request's answer, here a 413 while the body is still coming, isn't lost to a
/// reset: closing with what the client sent unread resets the connection, which throws away what
/// the client hadn't read yet, the answers before too. Found by fuzzing the
/// server (`fennec-fuzz run http-server`).
#[test]
fn an_http_server_answers_what_it_refuses_and_passes_over_blank_lines() -> std::io::Result<()> {
    use std::io::{Read, Write};
    if !ready() {
        return Ok(());
    }
    let source = r"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=request.path.encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=10s)
";
    let dir = folder("http_server_blank_lines")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let connect = || -> std::io::Result<std::net::TcpStream> {
        let stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        Ok(stream)
    };
    // Everything the server says, read as it comes until it closes, or what went wrong.
    let heard = |stream: &mut std::net::TcpStream| -> String {
        let mut heard = Vec::new();
        match stream.read_to_end(&mut heard) {
            Ok(_) => String::from_utf8_lossy(&heard).into_owned(),
            Err(err) => format!("{}[{err}]", String::from_utf8_lossy(&heard)),
        }
    };
    // A body far bigger than the server takes, still being sent when it answers.
    let mut big = connect()?;
    big.write_all(b"POST /up HTTP/1.1\r\nhost: h\r\nContent-Length: 99999999\r\n\r\n")?;
    let _ = big.write_all(&vec![b'x'; 4 << 20]);
    let too_big = heard(&mut big);
    // Answers first, then a refusal, with the rest of what was sent unread.
    let mut pipelined = connect()?;
    pipelined
        .write_all(b"GET /a HTTP/1.1\r\nhost: h\r\n\r\nGET /b HTTP/1.1\r\nhost: h\r\n\r\nNOT HTTP\r\n\r\n")?;
    let _ = pipelined.write_all(&vec![b'y'; 1 << 20]);
    let refused_after = heard(&mut pipelined);
    let mut blank = connect()?;
    blank.write_all(
        b"GET /a HTTP/1.1\r\nhost: h\r\n\r\n\r\nGET /b HTTP/1.1\r\nhost: h\r\nConnection: close\r\n\r\n",
    )?;
    let after_blank = heard(&mut blank);
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    // Each closes cleanly once it's answered, with no reset.
    let wanted = [
        "HTTP/1.1 413 Content Too Large\r\ncontent-length: 19\r\nconnection: close\r\n\r\nthe body is too big",
        "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n/aHTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n/b\
         HTTP/1.1 400 Bad Request\r\ncontent-length: 35\r\nconnection: close\r\n\r\nthat isn't an HTTP/1.1 request line",
        "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n/a\
         HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n/b",
    ];
    assert_eq!([too_big.as_str(), &refused_after, &after_blank], wanted);
    Ok(())
}

/// A request line is three parts with a space between each, a method, a target and HTTP/1.1 or
/// HTTP/1.0, and anything else is refused with a 400 before it's taken apart: a space in the
/// target, a target missing, a space after the version, a version in lower case, a control byte in
/// the method. A well-made line with a query, or with HTTP/1.0, is answered.
#[test]
fn a_request_line_of_other_than_three_parts_is_refused() -> std::io::Result<()> {
    use std::io::{Read, Write};
    if !ready() {
        return Ok(());
    }
    let source = r"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=request.path.encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=10s)
";
    let dir = folder("http_request_lines")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    // What the server says to `line` sent alone with `connection: close`, until it closes.
    let answer = |line: &str| -> std::io::Result<String> {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(format!("{line}\r\nhost: h\r\nconnection: close\r\n\r\n").as_bytes())?;
        let mut heard = Vec::new();
        stream.read_to_end(&mut heard)?;
        Ok(String::from_utf8_lossy(&heard).into_owned())
    };
    let lines = [
        "GET / x HTTP/1.1",
        "GET  HTTP/1.1",
        "GET / HTTP/1.1 ",
        "GET /HTTP/1.1",
        "GET / http/1.1",
        "GET",
        "G\u{1}T / HTTP/1.1",
        "GET /a?q=1 HTTP/1.1",
        "GET /b HTTP/1.0",
    ];
    let heard = lines.iter().map(|line| answer(line)).collect::<std::io::Result<Vec<_>>>()?;
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    let refused = "HTTP/1.1 400 Bad Request\r\ncontent-length: 35\r\nconnection: close\r\n\r\nthat isn't an HTTP/1.1 request line";
    let answered =
        |path: &str| format!("HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{path}");
    let mut wanted = vec![refused.to_owned(); 7];
    wanted.extend([answered("/a"), answered("/b")]);
    assert_eq!(heard, wanted);
    Ok(())
}

/// What a server says to `asked` on one connection, sent whole with the sending side then
/// closed, built with the runtime with threads. A reset after what was said shows as `[reset]`.
fn served_on(name: &str, asked: &[u8]) -> std::io::Result<String> {
    use std::io::{Read, Write};
    let source = r"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=request.path.encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=10s)
";
    assert!(crate::executables::threads_runtime_built(), "couldn't build the runtime with threads");
    let dir = folder(name)?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let executable = dir.join("serve");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_THREADS_RUNTIME", "1")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
    let _ = stream.write_all(asked);
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut heard = Vec::new();
    let reset = stream.read_to_end(&mut heard).is_err();
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    Ok(format!("{}{}", String::from_utf8_lossy(&heard), if reset { "[reset]" } else { "" }))
}

/// What a server echoing each request says on a connection of its own to each of `scripts`, sent
/// whole with the sending side then closed, as `served_on` sends one. It's built on the runtime
/// with threads. A reset after what was said shows as `[reset]`.
fn echoed_on(scripts: &[&[u8]]) -> std::io::Result<Vec<String>> {
    use std::io::{Read, Write};
    let source = r#"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, headers={"x-asked": f"{request.method} {request.path}"}, body=request.body)

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=10s)
"#;
    let dir = folder("conn_calls")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let executable = dir.join("serve");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_THREADS_RUNTIME", "1")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let mut said = Vec::new();
    for asked in scripts {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        let _ = stream.write_all(asked);
        let _ = stream.shutdown(std::net::Shutdown::Write);
        let mut heard = Vec::new();
        let reset = stream.read_to_end(&mut heard).is_err();
        said.push(format!("{}{}", String::from_utf8_lossy(&heard), if reset { "[reset]" } else { "" }));
    }
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    Ok(said)
}

/// One answer the echo server's test wants: its status, then for the program's own answer its
/// `x-asked` and body, the body `None` for an answer to a `HEAD`.
type Answer = (u16, Option<(&'static str, Option<&'static str>)>);

/// A server answers each script with what its program and the language page say it should:
/// requests with and without bodies, one after another on a connection, and each way a head or
/// body goes wrong. The program answers every request 200, naming its method and path, without
/// the query, in `x-asked` and sending its body back. What's wrong is answered with the status
/// the page names, without calling the program: a line ended by a bare line feed, and a request
/// cut short when the client closes, are each a 400, as decisions.md and `serve`'s doc say. A
/// blank line before a request line is passed over, and nothing's reset after an answer, as the
/// server reads what the client is still sending before it closes.
#[test]
fn a_server_answers_each_request_and_each_way_one_goes_wrong() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let long_line = format!("GET /{} HTTP/1.1\r\nhost: h\r\n\r\n", "a".repeat(70_000));
    let many_headers = format!("GET /many HTTP/1.1\r\nhost: h\r\n{}\r\n", "X-A: b\r\n".repeat(101));
    let scripts: [&[u8]; 10] = [
        b"GET /a?b=c HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        b"GET /a HTTP/1.1\r\nhost: h\r\n\r\nPOST /echo HTTP/1.1\r\nhost: h\r\nContent-Length: 3\r\n\r\nden\
          \r\nHEAD /h HTTP/1.1\r\nhost: h\r\n\r\nPOST /empty HTTP/1.1\r\nhost: h\r\nContent-Length: 0\r\n\r\n",
        b"POST /short HTTP/1.1\r\nhost: h\r\nContent-Length: 10\r\n\r\nabc",
        b"POST /big HTTP/1.1\r\nhost: h\r\nContent-Length: 99999999\r\n\r\n",
        b"POST /n HTTP/1.1\r\nhost: h\r\nContent-Length: 1x\r\n\r\nab",
        b"GET /lf HTTP/1.1\nHost: x\n\n",
        b"GET /u HTTP/1.1\r\nHost: x\r\n",
        b"\r\n\r\n\r\n",
        long_line.as_bytes(),
        many_headers.as_bytes(),
    ];
    assert!(crate::executables::threads_runtime_built(), "couldn't build the runtime with threads");
    // Each answer: its status, then for the program's own its `x-asked` and body, `None` for an
    // answer to a `HEAD`, which has no body.
    let ok = |asked: &'static str, body: Option<&'static str>| (200, Some((asked, body)));
    let refused = |status: u16| (status, None);
    let wanted: [Vec<Answer>; 10] = [
        vec![ok("GET /a", Some(""))],
        vec![
            ok("GET /a", Some("")),
            ok("POST /echo", Some("den")),
            ok("HEAD /h", None),
            ok("POST /empty", Some("")),
        ],
        vec![refused(400)],
        vec![refused(413)],
        vec![refused(400)],
        vec![refused(400)],
        vec![refused(400)],
        vec![],
        vec![refused(414)],
        vec![refused(431)],
    ];
    let said = echoed_on(&scripts)?;
    for (at, (said, wanted)) in said.iter().zip(&wanted).enumerate() {
        let mut rest = said.as_str();
        for (status, program) in wanted {
            let (head, after) = rest
                .split_once("\r\n\r\n")
                .unwrap_or_else(|| panic!("script {at}: no whole answer in {said:?}"));
            let mut lines = head.split("\r\n");
            let status_line = lines.next().unwrap_or("");
            assert!(status_line.starts_with(&format!("HTTP/1.1 {status} ")), "script {at}: {said:?}");
            let headers: Vec<(String, &str)> = lines
                .filter_map(|line| line.split_once(": "))
                .map(|(name, value)| (name.to_ascii_lowercase(), value))
                .collect();
            let header = |name: &str| headers.iter().find(|(had, _)| had == name).map(|(_, value)| *value);
            let length: usize = header("content-length").and_then(|length| length.parse().ok()).unwrap_or(0);
            let body_length = if matches!(program, Some((_, None))) { 0 } else { length };
            assert!(after.len() >= body_length, "script {at}: a body cut short in {said:?}");
            let (body, next) = after.split_at(body_length);
            if let Some((asked, sent)) = program {
                assert_eq!(header("x-asked"), Some(*asked), "script {at}: {said:?}");
                assert_eq!(body, sent.unwrap_or(""), "script {at}");
            }
            rest = next;
        }
        assert_eq!(rest, "", "script {at}: more than was wanted, or a reset, in {said:?}");
    }
    Ok(())
}

/// A program that serves is refused a build on the runtime without threads, as one that launches a
/// task is: a server has one serving loop, on the runtime with threads. A second, on the plain
/// runtime, took the connections one at a time, and a crashed round there got no 500.
#[test]
fn a_server_is_refused_the_runtime_without_threads() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("serve_without_threads")?;
    let program = dir.join("serve.fen");
    std::fs::write(
        &program,
        "from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=request.path.encode())

def main(net: Net):
    with net.listen(0)? as server:
        server.serve(respond, timeout=10s)
",
    )?;
    let executable = dir.join("serve");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_THREADS_RUNTIME", "0")
        .output_before(FENNEC_DEADLINE)?;
    let said = String::from_utf8_lossy(&built.stderr);
    assert!(!built.status.success(), "{said}");
    assert!(
        said.contains(
            "a server takes each connection on the runtime's threads, and FENNEC_THREADS_RUNTIME=0 asks for the runtime without them"
        ),
        "{said}"
    );
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server closes gently: a refusal with what the client sent still unread reaches it whole, with
/// no reset. A second serving loop, on the plain runtime since removed, shut the socket at once.
/// Found by fuzzing the server (`fennec-fuzz run http-server`).
#[test]
fn a_server_closes_gently() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let asked = [&b"NOT HTTP\r\n\r\n"[..], &b"x".repeat(100_000)].concat();
    let said = served_on("gentle_close", &asked)?;
    assert_eq!(
        said,
        "HTTP/1.1 400 Bad Request\r\ncontent-length: 35\r\nconnection: close\r\n\r\nthat isn't an HTTP/1.1 request line"
    );
    Ok(())
}

/// A `\r` is taken off a line once, with the `\n` it ends with: `\r\r\n` is a line holding a bare
/// `\r`, which a request can't have, not a blank line. The runtime with threads took one off
/// when it read the line and `line_value` another. Found by fuzzing the server
/// (`fennec-fuzz run http-server`).
#[test]
fn a_bare_carriage_return_isnt_taken_off_a_line() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let said = served_on("bare_carriage_return", b"\r\r\nGET /a HTTP/1.1\r\nhost: h\r\n\r\n")?;
    assert!(said.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{said}");
    Ok(())
}

/// A request line longer than a whole head may be is a 414, as HTTP/1.1 has a server answer a
/// target longer than it takes: one of 20 KB, and one longer than the runtime
/// reads into a line, sent with no end. One with no headers after it was taken up to a mebibyte,
/// and past that was a 431, the status for headers too big. Found by fuzzing the server with large
/// requests.
#[test]
fn a_request_line_too_long_is_a_414() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let long_target = format!("GET /{} HTTP/1.1\r\nhost: h\r\n\r\n", "a".repeat(20_000));
    let unending = "G".repeat(1_100_000);
    for (name, asked) in [("target", long_target.as_bytes()), ("unending", unending.as_bytes())] {
        let said = served_on(&format!("long_request_line_{name}"), asked)?;
        assert!(said.starts_with("HTTP/1.1 414 URI Too Long\r\n"), "{name}: {said}");
    }
    Ok(())
}

/// The server the hostile-client tests run, built in a folder of its own: it answers each request
/// with its path, as std.net's `serve` does with a function, giving each request `timeout`.
fn hostile_built(name: &str, timeout: &str) -> std::io::Result<(fennec_temp::Temp, PathBuf)> {
    hostile_built_from(
        name,
        &format!(
            "from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=request.path.encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout={timeout})
"
        ),
    )
}

/// `source`, a server that prints its port first, built in a folder of its own.
fn hostile_built_from(name: &str, source: &str) -> std::io::Result<(fennec_temp::Temp, PathBuf)> {
    assert!(crate::executables::threads_runtime_built(), "couldn't build the runtime with threads");
    let dir = folder(name)?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let executable = dir.join("serve");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    Ok((dir, executable))
}

/// `executable`, a server `hostile_built` built, started on `threads` of the runtime's threads,
/// and the port it listens on.
fn hostile_started(executable: &Path, threads: &str) -> std::io::Result<(Running, u16)> {
    let mut server = Running(
        Command::new(executable)
            .env("FENNEC_THREADS", threads)
            .stdout(std::process::Stdio::piped())
            .spawn()?,
    );
    let port = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    Ok((server, port))
}

/// What the server on `port` says to `asked`, sent whole with the sending side then closed, until
/// it closes. A reset after what was said shows as `[reset]`.
fn hostile_said(port: u16, asked: &[u8]) -> std::io::Result<String> {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
    let _ = stream.write_all(asked);
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut heard = Vec::new();
    let reset = stream.read_to_end(&mut heard).is_err();
    Ok(format!("{}{}", String::from_utf8_lossy(&heard), if reset { "[reset]" } else { "" }))
}

/// That the server on `port` answers an ordinary client, whose path ends with `after`, within
/// `within`. Each hostile client is followed by one, so one that took the server down or held it
/// up fails where it did.
fn still_served(port: u16, after: &str, within: std::time::Duration) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let started = std::time::Instant::now();
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(within))?;
    let path = format!("/after-{after}");
    stream.write_all(format!("GET {path} HTTP/1.1\r\nhost: h\r\nconnection: close\r\n\r\n").as_bytes())?;
    let mut heard = Vec::new();
    let read = stream.read_to_end(&mut heard);
    let heard = String::from_utf8_lossy(&heard);
    assert!(read.is_ok(), "after {after}, an ordinary client heard {heard:?}, then {read:?}");
    assert_eq!(
        heard,
        format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{path}", path.len()),
        "after {after}"
    );
    assert!(started.elapsed() < within, "after {after}, an ordinary client waited {:?}", started.elapsed());
    Ok(())
}

/// What the server answers a request it refuses with: `status`, its line's words too, saying why.
fn hostile_refusal(status: &str, why: &str) -> String {
    format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{why}", why.len())
}

/// What the server answers a request for `path` it's then left to close.
fn hostile_answer(path: &str) -> String {
    format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{path}", path.len())
}

/// Sends each of `cases`, a name, what a client sends and what the server has to say to it, to a
/// server built as `name` with a 10 second timeout, on one of the runtime's threads and on four,
/// and after each has an ordinary client answered within 10 seconds.
fn hostile_cases(name: &str, cases: &[(&str, Vec<u8>, String)]) -> std::io::Result<()> {
    let (_dir, executable) = hostile_built(name, "10s")?;
    for threads in ["1", "4"] {
        let (server, port) = hostile_started(&executable, threads)?;
        for (case, asked, wanted) in cases {
            let said = hostile_said(port, asked)?;
            assert_eq!(&said, wanted, "{case}, on {threads} threads");
            still_served(port, case, std::time::Duration::from_secs(10))?;
        }
        drop(server);
    }
    Ok(())
}

/// A request past each of std.net's limits on a server is refused with the status saying which,
/// and one at each limit is answered, and the server serves the next client either way. The limits
/// are `MOST_HEADERS` header lines, `MOST_HEADER_BYTES` bytes of lines in a head, their line
/// endings not counted, `MOST_BODY` bytes of body, and `MOST_BLANK_LINES` blank lines before a
/// request line, past which the connection is closed with nothing said. A request line longer than
/// a whole head may be is a 414.
#[test]
fn a_client_past_a_servers_limits_is_refused_and_the_next_is_served() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let headers = |count: usize| {
        format!("GET /headers HTTP/1.1\r\nhost: h\r\n{}\r\n", "x-a: b\r\n".repeat(count - 1)).into_bytes()
    };
    // A head of `size` bytes of lines, their ends not counted: its request line, its host, and one
    // header whose value fills the rest.
    let head_of = |size: usize| {
        let (line, host) = ("GET /head-bytes HTTP/1.1", "host: h");
        let value = "v".repeat(size - line.len() - host.len() - "x-a: ".len());
        format!("{line}\r\n{host}\r\nx-a: {value}\r\n\r\n").into_bytes()
    };
    let body_of = |size: usize| {
        let mut asked =
            format!("POST /body HTTP/1.1\r\nhost: h\r\ncontent-length: {size}\r\n\r\n").into_bytes();
        asked.resize(asked.len() + size, b'x');
        asked
    };
    let too_big_head = hostile_refusal("431 Request Header Fields Too Large", "the headers are too big");
    let cases = [
        ("most-headers", headers(100), hostile_answer("/headers")),
        ("too-many-headers", headers(101), too_big_head.clone()),
        ("most-head-bytes", head_of(16384), hostile_answer("/head-bytes")),
        ("too-many-head-bytes", head_of(16385), too_big_head),
        ("most-body", body_of(10_485_760), hostile_answer("/body")),
        (
            "too-big-body",
            b"POST /body HTTP/1.1\r\nhost: h\r\ncontent-length: 10485761\r\n\r\n".to_vec(),
            hostile_refusal("413 Content Too Large", "the body is too big"),
        ),
        (
            "too-long-request-line",
            format!("GET /{} HTTP/1.1\r\nhost: h\r\n\r\n", "a".repeat(20_000)).into_bytes(),
            hostile_refusal("414 URI Too Long", "the request line is too long"),
        ),
        (
            "most-blank-lines",
            format!("{}GET /blank HTTP/1.1\r\nhost: h\r\n\r\n", "\r\n".repeat(8)).into_bytes(),
            hostile_answer("/blank"),
        ),
        (
            "too-many-blank-lines",
            format!("{}GET /blank HTTP/1.1\r\nhost: h\r\n\r\n", "\r\n".repeat(9)).into_bytes(),
            String::new(),
        ),
    ];
    hostile_cases("hostile_limits", &cases)
}

/// A request's target is a path, `*` for `OPTIONS`, or a whole `http` or `https` URL, whose host
/// then stands for the `host` header and whose path is `/` when it has none. Anything else is a 400,
/// a URL that names a user among them, since that could read as another host's.
#[test]
fn a_requests_target_is_a_path_a_star_for_options_or_a_whole_url() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"from std.net import Request, Response

def respond(request: Request) -> Response:
    host = request.headers.get("host") else "no host"
    return Response(status=200, body=f"{request.path} on {host}".encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=10s)
"#;
    let (_dir, executable) = hostile_built_from("http_request_targets", source)?;
    let (_server, port) = hostile_started(&executable, "1")?;
    let refused = hostile_refusal("400 Bad Request", "the target isn't a path or a URL");
    for (line, wanted) in [
        ("GET /path?q=1", hostile_answer("/path on sent.example")),
        ("OPTIONS *", hostile_answer("* on sent.example")),
        ("GET http://whole.example/there?q=1", hostile_answer("/there on whole.example")),
        ("GET HTTPS://whole.example:8443?q=1", hostile_answer("/ on whole.example:8443")),
        ("GET http://whole.example", hostile_answer("/ on whole.example")),
        ("GET *", refused.clone()),
        ("GET path", refused.clone()),
        ("GET ftp://whole.example/there", refused.clone()),
        ("GET http://ana@whole.example/there", refused.clone()),
        ("GET http:///there", refused),
    ] {
        let said = hostile_said(port, format!("{line} HTTP/1.1\r\nhost: sent.example\r\n\r\n").as_bytes())?;
        assert_eq!(said, wanted, "{line}");
    }
    Ok(())
}

/// A client that stops sending partway, closing its side, is answered for what it sent: a whole
/// request, then the close; a head with no end, or a body shorter than its length, is a 400; and
/// nothing at all is closed with nothing said. A client that sends two thousand requests and hangs
/// up without reading any answer, so the server's writes find the connection reset, doesn't take
/// the server down. The server serves the next client after each.
#[test]
fn a_client_that_stops_partway_is_answered_and_the_next_is_served() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let unended = hostile_refusal("400 Bad Request", "the headers didn't end");
    let cases = [
        ("whole-request", b"GET /whole HTTP/1.1\r\nhost: h\r\n\r\n".to_vec(), hostile_answer("/whole")),
        ("part-of-a-head", b"GET /part HTTP/1.1\r\nhost: here\r\n".to_vec(), unended.clone()),
        ("only-a-request-line", b"GET /line HTTP/1.1\r\nhost: h\r\n".to_vec(), unended.clone()),
        ("part-of-a-request-line", b"GET /li".to_vec(), unended),
        (
            "short-body",
            b"POST /short HTTP/1.1\r\nhost: h\r\ncontent-length: 10\r\n\r\nabc".to_vec(),
            hostile_refusal("400 Bad Request", "the body ended early"),
        ),
        ("nothing", Vec::new(), String::new()),
    ];
    hostile_cases("hostile_partway", &cases)?;
    let (_dir, executable) = hostile_built("hostile_hung_up", "10s")?;
    for threads in ["1", "4"] {
        let (server, port) = hostile_started(&executable, threads)?;
        for round in 0..5 {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
            std::io::Write::write_all(
                &mut stream,
                "GET /unread HTTP/1.1\r\nhost: h\r\n\r\n".repeat(2000).as_bytes(),
            )?;
            drop(stream);
            still_served(port, &format!("hung-up-{round}"), std::time::Duration::from_secs(10))?;
        }
        drop(server);
    }
    Ok(())
}

/// What isn't an HTTP/1.1 request is refused with a 400 saying why, and the server serves the next
/// client after each: a TLS hello sent to a plain server, bytes of every value, a path holding an
/// escaped NUL, lines ended by bare line feeds, HTTP/2's version and its preface, a header with no
/// colon or a space before it, a header folded onto a second line, and a target that isn't ASCII.
#[test]
fn a_client_that_isnt_http_is_refused_and_the_next_is_served() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let every_byte: Vec<u8> = (0..=255_u8).cycle().take(4096).collect();
    let mut tls_hello = vec![0x16, 0x03, 0x01, 0x00, 0xc4, 0x01, 0x00, 0x00, 0xc0, 0x03, 0x03];
    tls_hello.extend(every_byte.iter().take(512));
    let bare = hostile_refusal("400 Bad Request", "a line ended without a carriage return");
    let not_a_line = hostile_refusal("400 Bad Request", "that isn't an HTTP/1.1 request line");
    let cases = [
        ("tls-hello", tls_hello, bare.clone()),
        ("every-byte", every_byte.clone(), bare.clone()),
        ("bare-line-feeds", b"GET / HTTP/1.1\nhost: h\n\n".to_vec(), bare),
        (
            "escaped-nul",
            b"GET /a%00b HTTP/1.1\r\nhost: h\r\n\r\n".to_vec(),
            hostile_refusal("400 Bad Request", "the path holds a NUL byte"),
        ),
        ("http-2-version", b"GET / HTTP/2.0\r\n\r\n".to_vec(), not_a_line.clone()),
        ("http-2-preface", b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_vec(), not_a_line.clone()),
        ("not-ascii-target", "GET /caf\u{e9} HTTP/1.1\r\nhost: h\r\n\r\n".as_bytes().to_vec(), not_a_line),
        (
            "header-without-colon",
            b"GET / HTTP/1.1\r\nhost: h\r\nno colon here\r\n\r\n".to_vec(),
            hostile_refusal("400 Bad Request", "a header has no `:`"),
        ),
        (
            "space-before-colon",
            b"GET / HTTP/1.1\r\nhost: h\r\nx-a : b\r\n\r\n".to_vec(),
            hostile_refusal("400 Bad Request", "a header's name isn't one"),
        ),
        (
            "folded-header",
            b"GET / HTTP/1.1\r\nhost: h\r\nx-a: b\r\n c\r\n\r\n".to_vec(),
            hostile_refusal("400 Bad Request", "a header has a character it can't have"),
        ),
    ];
    hostile_cases("hostile_not_http", &cases)
}

/// A body is read by one plain `content-length` or by `chunked` alone, in any case, and a request
/// hidden in its chunks is never answered. A chunk size that isn't hexadecimal, both framings,
/// either header twice, or a length that isn't plain digits that fit is a 400, and a coding before
/// `chunked` the server doesn't undo is a 501; the server reads nothing after the head of any of
/// those. The server serves the next client after each.
#[test]
fn a_body_framed_any_other_way_is_refused_and_the_next_is_served() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let framed = hostile_answer("/framed");
    let not_a_number = hostile_refusal("400 Bad Request", "the content length isn't a number");
    let post =
        |head: &str, body: &str| format!("POST /framed HTTP/1.1\r\nhost: h\r\n{head}\r\n{body}").into_bytes();
    let cases = [
        ("chunked", post("transfer-encoding: chunked\r\n", "3\r\nden\r\n0\r\n\r\n"), framed.clone()),
        (
            "bad-chunk-size",
            post("transfer-encoding: chunked\r\n", "zz\r\nden\r\n0\r\n\r\n"),
            hostile_refusal("400 Bad Request", "a chunk's size isn't hexadecimal"),
        ),
        (
            "request-in-chunks",
            post("transfer-encoding: chunked\r\n", "1a\r\nGET /smuggled HTTP/1.1\r\n\r\n\r\n0\r\n\r\n"),
            framed.clone(),
        ),
        ("capital-chunked", post("transfer-encoding: Chunked\r\n", "0\r\n\r\n"), framed),
        (
            "another-coding",
            post("transfer-encoding: gzip, chunked\r\n", "0\r\n\r\n"),
            hostile_refusal("501 Not Implemented", "the only transfer-encoding taken is `chunked`"),
        ),
        (
            "both-framings",
            post("transfer-encoding: chunked\r\ncontent-length: 3\r\n", "den"),
            hostile_refusal("400 Bad Request", "there's both a transfer-encoding and a content-length"),
        ),
        (
            "chunked-not-last",
            post("transfer-encoding: chunked, gzip\r\n", "0\r\n\r\n"),
            hostile_refusal("400 Bad Request", "a request's transfer-encoding ends with `chunked`"),
        ),
        (
            "coding-on-http-1.0",
            b"POST /framed HTTP/1.0\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\n".to_vec(),
            hostile_refusal("400 Bad Request", "an HTTP/1.0 request has no transfer-encoding"),
        ),
        (
            "coding-twice",
            post("transfer-encoding: chunked\r\ntransfer-encoding: chunked\r\n", "0\r\n\r\n"),
            hostile_refusal("400 Bad Request", "there's more than one `transfer-encoding` header"),
        ),
        (
            "length-twice",
            post("content-length: 3\r\ncontent-length: 3\r\n", "den"),
            hostile_refusal("400 Bad Request", "there's more than one `content-length` header"),
        ),
        ("length-with-plus", post("content-length: +3\r\n", "den"), not_a_number.clone()),
        ("length-list", post("content-length: 3, 3\r\n", "den"), not_a_number.clone()),
        (
            "length-too-big-for-an-int",
            post("content-length: 99999999999999999999999\r\n", "den"),
            not_a_number,
        ),
    ];
    hostile_cases("hostile_framing", &cases)
}

/// Twenty thousand requests sent on one connection without waiting for an answer are each answered,
/// in the order sent, while the client is still sending, and the server serves the next client.
#[test]
fn a_flood_of_pipelined_requests_is_answered_in_order_and_the_next_is_served() -> std::io::Result<()> {
    use std::io::{Read, Write};
    if !ready() {
        return Ok(());
    }
    let count = 20_000;
    let mut asked = (0..count).fold(String::new(), |mut asked, at| {
        let _ = write!(asked, "GET /{at} HTTP/1.1\r\nhost: h\r\n\r\n");
        asked
    });
    asked.push_str("GET /last HTTP/1.1\r\nhost: h\r\nconnection: close\r\n\r\n");
    let mut wanted: String = (0..count).map(|at| hostile_answer(&format!("/{at}"))).collect();
    wanted.push_str("HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\n/last");
    let (_dir, executable) = hostile_built("hostile_flood", "10s")?;
    for threads in ["1", "4"] {
        let (server, port) = hostile_started(&executable, threads)?;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        let mut sending = stream.try_clone()?;
        let sent = asked.clone();
        // Sent from a thread of its own while this one reads, as the answers would fill what the
        // connection holds before the requests are all sent.
        let sender = std::thread::spawn(move || sending.write_all(sent.as_bytes()));
        let mut heard = Vec::new();
        let read = stream.read_to_end(&mut heard);
        let sent = sender.join().map_err(|_| std::io::ErrorKind::Other)?;
        assert!(read.is_ok() && sent.is_ok(), "on {threads} threads: {read:?}, {sent:?}");
        assert!(
            String::from_utf8_lossy(&heard) == wanted,
            "on {threads} threads, {} bytes heard",
            heard.len()
        );
        still_served(port, "flood", std::time::Duration::from_secs(10))?;
        drop(server);
    }
    Ok(())
}

/// Clients that hold connections without finishing a request don't hold up anyone else, and each
/// is cut off once its time is up: 24 sending a head a byte at a time, 24 sending a body a byte at
/// a time, and 24 kept alive between requests. While they're held, an ordinary client is answered
/// within 3 seconds, half the server's 6 second timeout, and a kept-alive one's second request is
/// answered. Each is then closed, with nothing more said, within 30 seconds.
///
/// A kept-alive client's second request is held to an answer only when it came within the server's
/// 6 seconds of waiting for it, measured at most from before its first: on a busy machine this
/// client can take longer than that to get to it, and then the server may have closed it, as it
/// should.
#[test]
fn slow_and_idle_clients_are_cut_off_and_dont_hold_up_the_next() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    // The server's `timeout`, here for the wait for a kept-alive client's next request.
    const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);
    if !ready() {
        return Ok(());
    }
    let (_dir, executable) = hostile_built("hostile_held", "6s")?;
    let connect = |port: u16, asked: &[u8]| -> std::io::Result<std::net::TcpStream> {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
        stream.write_all(asked)?;
        Ok(stream)
    };
    // The answer to a kept-alive client's request, read whole.
    let answered = |stream: &mut std::net::TcpStream, path: &str| -> std::io::Result<()> {
        let wanted = hostile_answer(path);
        let mut heard = vec![0; wanted.len()];
        stream.read_exact(&mut heard)?;
        assert_eq!(String::from_utf8_lossy(&heard), wanted);
        Ok(())
    };
    for threads in ["1", "4"] {
        let (server, port) = hostile_started(&executable, threads)?;
        let started = std::time::Instant::now();
        let mut idle = Vec::new();
        let mut slow = Vec::new();
        for _ in 0..24 {
            let asked = std::time::Instant::now();
            let mut kept = connect(port, b"GET /idle HTTP/1.1\r\nhost: h\r\n\r\n")?;
            answered(&mut kept, "/idle")?;
            idle.push((asked, kept));
            slow.push(connect(port, b"GET /slow-head HTTP/1.1\r\nhost: h\r\nx-a: ")?);
            slow.push(connect(port, b"POST /slow-body HTTP/1.1\r\nhost: h\r\ncontent-length: 1000\r\n\r\n")?);
        }
        still_served(port, &format!("held-on-{threads}"), std::time::Duration::from_secs(3))?;
        for (asked, kept) in &mut idle {
            let wrote = kept.write_all(b"GET /again HTTP/1.1\r\nhost: h\r\n\r\n");
            let waited = asked.elapsed();
            let again = wrote.and_then(|()| answered(kept, "/again"));
            if waited < TIMEOUT {
                again?;
            } else if let Err(error) = again {
                eprintln!("on {threads} threads, a kept-alive client asked again after {waited:?}: {error}");
            }
        }
        let mut held: Vec<(bool, std::net::TcpStream)> = idle
            .into_iter()
            .map(|(_, kept)| (false, kept))
            .chain(slow.into_iter().map(|kept| (true, kept)))
            .collect();
        for (_, stream) in &held {
            stream.set_nonblocking(true)?;
        }
        // A byte from each slow client each tenth of a second, and a look at what each was told,
        // until every one is closed.
        let mut said = Vec::new();
        let mut open = held.len();
        while open > 0 && started.elapsed() < std::time::Duration::from_secs(30) {
            open = 0;
            for (sending, stream) in &mut held {
                let mut closed = *sending
                    && stream.write_all(b"x").is_err_and(|error| error.kind() != ErrorKind::WouldBlock);
                let mut buffer = [0; 256];
                match stream.read(&mut buffer) {
                    Ok(0) => closed = true,
                    Ok(read) => said.extend_from_slice(buffer.get(..read).unwrap_or_default()),
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                    Err(_) => closed = true,
                }
                if closed {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    *sending = false;
                } else {
                    open += 1;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(open, 0, "on {threads} threads, {open} still open after {:?}", started.elapsed());
        assert_eq!(String::from_utf8_lossy(&said), "", "on {threads} threads");
        still_served(port, &format!("cut-off-on-{threads}"), std::time::Duration::from_secs(3))?;
        drop(server);
    }
    Ok(())
}

/// A client that sends requests and never reads the answers is cut off once an answer has waited
/// the server's timeout to be taken, as a slow head is, rather than held for as long as it stays.
/// 24 such clients, each sending until what it sent backs up, are closed within 30 seconds of a
/// 6 second timeout, and an ordinary client is answered while they're held and after. An answer
/// waits only once the server's send buffer is full, which on Windows is fixed at 4 MB
/// (`bound_send_buffer`), so each client sends as fast as the server takes it, with answers of
/// 8 KB: sending 16 KB each tenth of a second, a client there took 26 seconds to fill it.
#[test]
fn a_client_that_never_reads_is_cut_off_and_doesnt_hold_up_the_next() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    if !ready() {
        return Ok(());
    }
    let (_dir, executable) = hostile_built("hostile_never_reads", "6s")?;
    // Requests with long paths, so their answers fill what the connection holds quickly.
    let asked = format!("GET /{} HTTP/1.1\r\nhost: h\r\n\r\n", "r".repeat(8000)).repeat(2);
    for threads in ["1", "4"] {
        let (server, port) = hostile_started(&executable, threads)?;
        let started = std::time::Instant::now();
        let mut held = Vec::new();
        for _ in 0..24 {
            let stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
            stream.set_nonblocking(true)?;
            held.push((true, stream));
        }
        let mut open = held.len();
        let mut checked = false;
        while open > 0 && started.elapsed() < std::time::Duration::from_secs(30) {
            open = 0;
            for (sending, stream) in &mut held {
                if !*sending {
                    continue;
                }
                // Sending until it backs up, never reading, up to a megabyte a turn so each client
                // gets its turns: a closed connection shows as a failed write once the server's
                // reset comes back, or as its end, read past the answers.
                let mut sent = 0;
                let mut wrote = stream.write(asked.as_bytes());
                while let Ok(count) = wrote
                    && sent < 1 << 20
                {
                    sent += count;
                    wrote = stream.write(asked.as_bytes());
                }
                let closed = match wrote {
                    Ok(_) => false,
                    Err(error) => error.kind() != ErrorKind::WouldBlock,
                };
                if closed {
                    *sending = false;
                } else {
                    open += 1;
                }
            }
            if !checked && started.elapsed() > std::time::Duration::from_secs(1) {
                still_served(
                    port,
                    &format!("never-read-held-on-{threads}"),
                    std::time::Duration::from_secs(3),
                )?;
                checked = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // A connection the server closed with answers still unread can also show only as its end.
        for (sending, stream) in &mut held {
            if *sending {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(std::time::Duration::from_secs(1)))?;
                let mut rest = Vec::new();
                if stream.read_to_end(&mut rest).is_ok() {
                    *sending = false;
                    open -= 1;
                }
            }
        }
        assert_eq!(
            open,
            0,
            "on {threads} threads, {open} never-reading clients still open after {:?}",
            started.elapsed()
        );
        still_served(port, &format!("never-read-cut-off-on-{threads}"), std::time::Duration::from_secs(3))?;
        drop(server);
    }
    Ok(())
}

/// What a TLS client of the hostile-client tests' TLS server trusts: the runtime's test CA, which
/// signed the certificate it's shown by.
fn hostile_tls_client() -> std::io::Result<std::sync::Arc<rustls::ClientConfig>> {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject as _;
    let unusable = |_| std::io::Error::from(std::io::ErrorKind::InvalidData);
    let mut roots = rustls::RootCertStore::empty();
    for certificate in
        CertificateDer::pem_slice_iter(include_bytes!("../../../rt/src/stdlib/testdata/tls-test-ca.pem"))
    {
        roots.add(certificate.map_err(|_| std::io::ErrorKind::InvalidData)?).map_err(unusable)?;
    }
    #[expect(deprecated, reason = "`Cargo.toml` says why it's `ring`")]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(unusable)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(std::sync::Arc::new(config))
}

/// What a TLS client asking for `path`, then saying it's done, is told within 3 seconds.
fn hostile_tls_said(
    config: &std::sync::Arc<rustls::ClientConfig>,
    port: u16,
    path: &str,
) -> std::io::Result<Vec<u8>> {
    use std::io::{ErrorKind, Read, Write};
    let tcp = std::net::TcpStream::connect(("127.0.0.1", port))?;
    tcp.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
    let name = rustls::pki_types::ServerName::try_from("localhost").map_err(|_| ErrorKind::InvalidInput)?;
    let connection =
        rustls::ClientConnection::new(config.clone(), name).map_err(|_| ErrorKind::InvalidData)?;
    let mut secured = rustls::StreamOwned::new(connection, tcp);
    secured.write_all(format!("GET {path} HTTP/1.1\r\nhost: h\r\nconnection: close\r\n\r\n").as_bytes())?;
    secured.flush()?;
    let mut heard = Vec::new();
    let mut chunk = [0_u8; 256];
    loop {
        match secured.read(&mut chunk) {
            Ok(0) | Err(_) => return Ok(heard),
            Ok(read) => heard.extend_from_slice(chunk.get(..read).unwrap_or_default()),
        }
    }
}

/// A connection to a server with TLS that never finishes its handshake, sending nothing or part of
/// a hello, is closed with nothing said once the server's 10 seconds for a handshake are up, and an
/// ordinary TLS client is answered within 3 seconds meanwhile. Eight such, on one of the runtime's
/// threads and on four.
#[test]
fn a_stalled_tls_handshake_is_closed_at_ten_seconds_and_doesnt_hold_up_the_next() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    if !ready() {
        return Ok(());
    }
    // The certificate the runtime's own TLS tests use, written into the program as text.
    let pem = |text: &str| text.replace('\n', "\\n");
    let chain = pem(include_str!("../../../rt/src/stdlib/testdata/tls-test-chain.pem"));
    let key = pem(include_str!("../../../rt/src/stdlib/testdata/tls-test-key.pem"));
    let source = format!(
        "from std.crypto import Secret
from std.net import Certificate, Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=request.path.encode())

def main(net: Net, stdout: Stdout):
    certificate = Certificate(chain=\"{chain}\", key=Secret.of(\"{key}\"))
    with net.listen(0, tls=certificate)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=30s)
"
    );
    let (_dir, executable) = hostile_built_from("hostile_handshake", &source)?;
    let config = hostile_tls_client()?;
    // The start of a TLS hello, its record and handshake headers saying more is coming.
    let part_of_a_hello = [0x16, 0x03, 0x01, 0x02, 0x00, 0x01, 0x00, 0x01, 0xfc, 0x03, 0x03];
    for threads in ["1", "4"] {
        let (server, port) = hostile_started(&executable, threads)?;
        let started = std::time::Instant::now();
        let mut stalled = Vec::new();
        for at in 0..8 {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
            if at % 2 == 1 {
                stream.write_all(&part_of_a_hello)?;
            }
            stream.set_nonblocking(true)?;
            stalled.push(stream);
        }
        let asked = std::time::Instant::now();
        let heard = hostile_tls_said(&config, port, "/meanwhile")?;
        let wanted = "HTTP/1.1 200 OK\r\ncontent-length: 10\r\nconnection: close\r\n\r\n/meanwhile";
        assert_eq!(String::from_utf8_lossy(&heard), wanted, "on {threads} threads");
        let took = asked.elapsed();
        assert!(took < std::time::Duration::from_secs(3), "on {threads} threads, a TLS client took {took:?}");
        let mut chunk = [0_u8; 256];
        // When each stalled one was closed, and anything it was told.
        let mut closed_at = vec![None; stalled.len()];
        let mut said = Vec::new();
        while closed_at.contains(&None) && started.elapsed() < std::time::Duration::from_secs(30) {
            for (stream, closed) in stalled.iter_mut().zip(&mut closed_at) {
                if closed.is_some() {
                    continue;
                }
                match stream.read(&mut chunk) {
                    Ok(0) => *closed = Some(started.elapsed()),
                    Ok(read) => said.extend_from_slice(chunk.get(..read).unwrap_or_default()),
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                    Err(_) => *closed = Some(started.elapsed()),
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let at_ten = std::time::Duration::from_secs(9)..std::time::Duration::from_secs(25);
        assert!(
            closed_at.iter().all(|closed| closed.is_some_and(|closed| at_ten.contains(&closed))),
            "on {threads} threads, the stalled handshakes were closed at {closed_at:?}"
        );
        assert!(said.is_empty(), "on {threads} threads, a stalled handshake was told {said:?}");
        drop(server);
    }
    Ok(())
}

/// A client still sending after the server has answered and closed, here a body far bigger than
/// the server takes, is let go once the server's 2 seconds of reading what's still sent are up: the
/// server reads and drops it for that long, so its answer isn't lost to a reset, and no longer.
/// The client's writes then fail, between 1 and 6 seconds after the answer came. The server serves
/// the next client.
///
/// The server also lets go of a client that's sent nothing for a second (`LINGER_QUIET`), as one
/// that's done. This client sends every 50 ms, but on a busy machine a sleep can wake late, past
/// 200 ms when that was the quiet, on main's macOS CI (run 47067939716), and a server that lets go
/// then is right to. So the client measures its longest pause between sends, and the server is
/// held to its 2 seconds only when the client kept sending; after a pause, only to letting it go,
/// and soon.
#[test]
fn a_client_still_sending_after_the_server_closes_is_let_go_within_its_linger() -> std::io::Result<()> {
    use std::io::{ErrorKind, Read, Write};
    use std::time::Duration;
    // The server's `LINGER_QUIET`: a client that's sent nothing for this long is taken as done.
    const QUIET: Duration = Duration::from_secs(1);
    if !ready() {
        return Ok(());
    }
    let (_dir, executable) = hostile_built("hostile_linger", "10s")?;
    let wanted = hostile_refusal("413 Content Too Large", "the body is too big");
    for threads in ["1", "4"] {
        let (server, port) = hostile_started(&executable, threads)?;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.write_all(b"POST /up HTTP/1.1\r\nhost: h\r\ncontent-length: 99999999\r\n\r\n")?;
        stream.set_nonblocking(true)?;
        let started = std::time::Instant::now();
        let mut heard = Vec::new();
        let mut answered = None;
        let mut let_go = None;
        // The longest a send came after the one before, at most: from when that one began to when
        // this one ended.
        let mut longest_pause = Duration::ZERO;
        let mut last_began = started.elapsed();
        // A kibibyte each twentieth of a second, steadily, so the server never finds it quiet.
        let sent = [b'x'; 1024];
        let mut chunk = [0_u8; 256];
        while let_go.is_none() && started.elapsed() < Duration::from_secs(20) {
            let began = started.elapsed();
            match stream.write(&sent) {
                Ok(_) => {
                    longest_pause = longest_pause.max(started.elapsed().saturating_sub(last_began));
                    last_began = began;
                }
                Err(error) if error.kind() != ErrorKind::WouldBlock => let_go = Some(started.elapsed()),
                Err(_) => {}
            }
            match stream.read(&mut chunk) {
                Ok(read) => heard.extend_from_slice(chunk.get(..read).unwrap_or_default()),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(_) => let_go = let_go.or(Some(started.elapsed())),
            }
            if answered.is_none() && heard.len() >= wanted.len() {
                answered = Some(started.elapsed());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // The client finds it's let go only as it next sends or reads, a pause after its last send.
        if let Some(let_go) = let_go {
            longest_pause = longest_pause.max(let_go.saturating_sub(last_began));
        }
        assert_eq!(String::from_utf8_lossy(&heard), wanted, "on {threads} threads");
        let lingered = let_go.zip(answered).map(|(let_go, answered)| let_go.saturating_sub(answered));
        let kept_sending = longest_pause < QUIET;
        if !kept_sending {
            eprintln!(
                "on {threads} threads, the client paused {longest_pause:?} and was let go after {lingered:?}"
            );
        }
        let held = if kept_sending { Duration::from_secs(1) } else { Duration::ZERO };
        let within = held..Duration::from_secs(6) + longest_pause;
        assert!(
            lingered.is_some_and(|lingered| within.contains(&lingered)),
            "on {threads} threads, answered at {answered:?} and let go at {let_go:?}, \
             with the client's longest pause {longest_pause:?}"
        );
        still_served(port, &format!("lingered-on-{threads}"), Duration::from_secs(10))?;
        drop(server);
    }
    Ok(())
}

/// A client that sends as fast as it can after the server has answered and closed, so the server's
/// reads of what's still coming never find it quiet, is let go once the server's 2 seconds of
/// reading are up, as one sending slowly is. The linger looked at its time only when a read would
/// block, so it read for as long as the client kept sending, and its task never made way: on one
/// thread, no other client was served meanwhile (found 2026-12-04). Another client is
/// served while it lingers, before it's let go.
#[test]
fn a_client_sending_flat_out_after_the_server_closes_is_let_go_within_its_linger() -> std::io::Result<()> {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};
    if !ready() {
        return Ok(());
    }
    let (_dir, executable) = hostile_built("hostile_flat_out", "10s")?;
    let wanted = hostile_refusal("413 Content Too Large", "the body is too big");
    for threads in ["1", "4"] {
        let (server, port) = hostile_started(&executable, threads)?;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.write_all(b"POST /up HTTP/1.1\r\nhost: h\r\ncontent-length: 99999999\r\n\r\n")?;
        // The answer comes at once, as the body's too big, and is read whole before the flood.
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut heard = vec![0; wanted.len()];
        stream.read_exact(&mut heard)?;
        assert_eq!(String::from_utf8_lossy(&heard), wanted, "on {threads} threads");
        let answered = Instant::now();
        // Sent flat out, on a thread of its own, until the server lets it go or 20 seconds pass.
        let mut flood = stream.try_clone()?;
        let sending = std::thread::spawn(move || {
            let sent = vec![b'x'; 64 * 1024];
            while answered.elapsed() < Duration::from_secs(20) {
                if flood.write(&sent).is_err() {
                    return Some(answered.elapsed());
                }
            }
            None
        });
        std::thread::sleep(Duration::from_millis(200));
        still_served(port, &format!("flat-out-on-{threads}"), Duration::from_secs(10))?;
        let other_answered = answered.elapsed();
        let let_go = sending.join().map_err(|_| std::io::Error::other("the sending thread panicked"))?;
        assert!(
            let_go.is_some_and(|let_go| let_go < Duration::from_secs(6)),
            "on {threads} threads, a client sending flat out was let go at {let_go:?}"
        );
        assert!(
            let_go.is_some_and(|let_go| other_answered < let_go),
            "on {threads} threads, another client was served at {other_answered:?}, after the lingering one was let go at {let_go:?}"
        );
        drop(server);
    }
    Ok(())
}

/// A client that pauses before its last bytes, as one does whose bytes were lost on the way and
/// are sent again, still gets the server's whole answer and a clean end. The server takes a client
/// for done after a second of quiet (`LINGER_QUIET`), the least RFC 6298 lets a sender wait before
/// it sends again. At 200 ms, as it was, the server had closed when the last bytes came, and they
/// reset the connection: the client's side could no longer be shut, on Linux and macOS, and on
/// macOS a read after the answer failed. A reset throws away what a client hasn't read yet, here
/// the answer, where its system does that.
///
/// The client leaves the answer unread, pauses 300 ms, then 800 on a second connection, and sends
/// its last bytes. On a busy machine a sleep can wake late, so it measures the longest the server
/// could have heard nothing, at most, and holds the server to the clean end only under a second.
#[test]
fn a_client_that_pauses_before_its_last_bytes_still_gets_its_whole_answer() -> std::io::Result<()> {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};
    // The server's `LINGER_QUIET`: a client that's sent nothing for this long is taken as done.
    const QUIET: Duration = Duration::from_secs(1);
    if !ready() {
        return Ok(());
    }
    let (_dir, executable) = hostile_built("hostile_paused", "10s")?;
    let wanted = hostile_refusal("413 Content Too Large", "the body is too big");
    for threads in ["1", "4"] {
        let (server, port) = hostile_started(&executable, threads)?;
        for pause in [300, 800] {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
            stream.set_read_timeout(Some(Duration::from_secs(10)))?;
            let began = Instant::now();
            stream.write_all(
                b"POST /up HTTP/1.1\r\nhost: h\r\ncontent-length: 99999999\r\n\r\nthe first bytes",
            )?;
            // The answer has come, and is left unread.
            stream.peek(&mut [0_u8; 1])?;
            std::thread::sleep(Duration::from_millis(pause));
            let last = stream.write_all(b"the last bytes");
            // From before the first bytes went to after the last did: the longest the server heard
            // nothing, at most.
            let quiet = began.elapsed();
            // A reset comes back at once on a connection to this machine; this leaves it the time.
            // Shut straight after the last bytes, the client could shut before it came, and then
            // took it for a clean end.
            std::thread::sleep(Duration::from_millis(100));
            let shut = stream.shutdown(std::net::Shutdown::Write);
            let mut heard = Vec::new();
            let read = stream.read_to_end(&mut heard);
            let heard = String::from_utf8_lossy(&heard);
            let ended = last.and(shut).and(read);
            if quiet < QUIET {
                assert!(
                    ended.is_ok() && heard == wanted,
                    "on {threads} threads, after a pause of {pause} ms, {quiet:?} at most: {ended:?}, \
                     having heard {heard:?}"
                );
            } else {
                eprintln!("on {threads} threads, the server may have heard nothing for {quiet:?}: {ended:?}");
            }
        }
        still_served(port, &format!("paused-on-{threads}"), Duration::from_secs(10))?;
        drop(server);
    }
    Ok(())
}

fn answer_three_requests(listener: &std::net::TcpListener) -> std::io::Result<()> {
    let deadline = std::time::Instant::now() + crate::executables::WALL_DEADLINE;
    for _ in 0..3 {
        let mut conn = next_connection(listener, deadline)?;
        let asked = whole_request(&mut conn)?;
        let first = asked.lines().next().unwrap_or_default();
        let status = if first.contains("/a") { "200 OK" } else { "500 Oops" };
        let why = if asked.contains("X-Mine: yes") { "mine" } else { "plain" };
        let answer =
            format!("HTTP/1.1 {status}\r\nX-Why: {why}\r\nContent-Length: {}\r\n\r\n{first}", first.len());
        std::io::Write::write_all(&mut conn, answer.as_bytes())?;
    }
    Ok(())
}

/// HTTP natively against a server of the test's own: params, headers and a body go out, a status
/// that isn't a 200 is an answer, and what can't be reached fails as a `NetError`.
#[test]
fn http_requests_go_through_native_code() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    let source = format!(
        r#"from std.net import NetError, Response

def ask(net: Net, stdout: Stdout) fails NetError:
    mut answer = net.get("http://127.0.0.1:{port}/a", params={{"q": "x y"}}, headers={{"X-Mine": "yes"}}, timeout=5s)?
    stdout.print(answer.status, answer.ok(), answer.text(), answer.headers["x-why"], len(answer.body))
    answer = net.post("http://127.0.0.1:{port}/b", body="data")?
    stdout.print(answer.status, answer.ok(), answer.text(), answer.headers["x-why"])
    answer = net.request("put", "http://127.0.0.1:{port}/c", body="bytes".encode())?
    stdout.print(answer.status, answer.text())

def main(net: Net, stdout: Stdout):
    ask(net, stdout) except error:
        stdout.print(error.message())
    _ = net.get("http://127.0.0.1:1/") except refused:
        stdout.print(refused.message())
        Response(status=0)
    _ = net.get("not a url") except not_a_url:
        stdout.print(not_a_url.message())
        Response(status=0)
"#
    );
    let dir = folder("http_native")?;
    let program = dir.join("http.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("http"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let server = std::thread::spawn(move || answer_three_requests(&listener));
    let ours = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    server.join().map_err(|_| std::io::Error::other("the test's server panicked"))??;
    assert_eq!(
        ours.0,
        "200 True GET /a?q=x%20y HTTP/1.1 mine 23\n\
         500 False POST /b HTTP/1.1 plain\n\
         500 PUT /c HTTP/1.1\n\
         `127.0.0.1` refused a connection on port 1\n\
         `not a url` isn't a URL like `https://example.com/path`\n"
    );
    Ok(())
}

/// An answer with no length is read to its end, whatever its status line's reason says: a reason
/// that reads like a header, as `O-Length: 5`, is still a reason, and the body is what follows the
/// blank line until the server closes. The fuzzer found it read on the Mac and refused on Linux
/// (#3258), where the client said only that it failed: here it says why.
#[test]
fn an_answer_with_no_length_is_read_to_its_end_whatever_its_reason_says() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    let source = format!(
        r#"def main(net: Net, stdout: Stdout):
    answer = net.get("http://127.0.0.1:{port}/", timeout=5s) except why:
        stdout.print("err", why)
        return
    stdout.print(answer.status, answer.text(), len(answer.body))
"#
    );
    let dir = folder("http_no_length")?;
    let program = dir.join("read.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("read"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        let mut conn =
            next_connection(&listener, std::time::Instant::now() + crate::executables::WALL_DEADLINE)?;
        whole_request(&mut conn)?;
        std::io::Write::write_all(&mut conn, b"HTTP/1.1 200 O-Length: 5\r\n\r\nh\xc3\xa9\xf0\x9f\xa6\x8aello")
    });
    let ours = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    server.join().map_err(|_| std::io::Error::other("the test's server panicked"))??;
    assert_eq!(ours.0, "200 h\u{e9}\u{1f98a}ello 11\n", "{}", ours.1);
    Ok(())
}

/// TLS costs a program that uses it: its size, and loading what checks certificates on every
/// run. One that makes no requests has none of it.
#[test]
fn a_program_that_makes_no_requests_links_no_tls() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("no_tls")?;
    let program = dir.join("plain.fen");
    std::fs::write(&program, "def main(stdout: Stdout):\n    stdout.print(\"hi\")\n")?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("plain"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let linked = std::fs::read(&executable)?;
    std::fs::remove_dir_all(&dir)?;
    let has = |word: &[u8]| linked.windows(word.len()).any(|at| at == word);
    // Not `rustls` itself, which a debug build's shared generics can name with no TLS linked.
    assert!(!has(b"ClientConnection"));
    assert!(!has(b"Security.framework"));
    Ok(())
}

/// A raw socket asked for TLS links it, whatever named arguments come before `tls`: with a
/// `timeout` written too, the program was built without TLS, and the connection failed at once
/// saying so, unless a request elsewhere in the program had linked it (#2902). Here the server
/// never answers the handshake, so the connection tries TLS and gives up when its time runs out.
#[test]
fn a_raw_connection_asked_for_tls_after_a_timeout_links_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("raw_tls")?;
    let program = dir.join("raw_tls.fen");
    std::fs::write(
        &program,
        "from std.net import NetError

def opened(net: Net, port: int) fails NetError:
    with net.connect(\"127.0.0.1\", port, tls=True, timeout=1s)? as _:
        pass

def main(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        opened(net, port=server.port) except why:
            stdout.print(why)
",
    )?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("raw_tls"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    let printed = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(printed, "gave up after 1.0s\n");
    Ok(())
}

/// A raw TLS connection with a timeout runs its handshake to the end against a TLS server: here a
/// second program, serving with the runtime's test certificate. The client trusts only what the
/// system trusts, with nothing that turns that off, so the certificate is refused, saying why,
/// before the time runs out; and the server says it took that connection and its first write, which
/// shakes hands, failed, so the refusal came from its handshake and from nowhere else.
#[test]
fn a_raw_tls_connection_with_a_timeout_meets_the_servers_certificate() -> std::io::Result<()> {
    use std::io::BufRead as _;
    if !ready() {
        return Ok(());
    }
    let pem = |text: &str| text.replace('\n', "\\n");
    let chain = pem(include_str!("../../../rt/src/stdlib/testdata/tls-test-chain.pem"));
    let key = pem(include_str!("../../../rt/src/stdlib/testdata/tls-test-key.pem"));
    let dir = folder("raw_tls_served")?;
    let built = |name: &str, source: &str| -> std::io::Result<PathBuf> {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let executable = dir.join(name);
        let made = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        Ok(executable)
    };
    let server = built(
        "tls_server",
        &format!(
            "from std.crypto import Secret
from std.net import Certificate, NetError, Server

def taken(server: Server) fails NetError:
    with server.accept(timeout=20s)? as conn:
        conn.write(\"hello\")?

def main(net: Net, stdout: Stdout) fails NetError:
    certificate = Certificate(chain=\"{chain}\", key=Secret.of(\"{key}\"))
    with net.listen(0, tls=certificate)? as server:
        stdout.print(server.port)
        taken(server) except why:
            stdout.print(f\"the server took a connection: {{why}}\")
"
        ),
    )?;
    let client = built(
        "tls_client",
        "from std.net import NetError

def opened(net: Net, port: int) fails NetError:
    with net.connect(\"localhost\", port, tls=True, timeout=5s)? as _:
        pass

def main(net: Net, stdout: Stdout, args: Args) fails NetError:
    port = int.parse(args[0]) except InvalidValue(): 0
    opened(net, port=port) except why:
        stdout.print(why)
",
    )?;
    let mut serving = Running(
        Command::new(&server)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?,
    );
    let (says, said) = std::sync::mpsc::channel();
    let stdout = serving.0.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
    std::thread::spawn(move || {
        std::io::BufReader::new(stdout).lines().map_while(Result::ok).for_each(|line| drop(says.send(line)));
    });
    let next =
        || said.recv_timeout(crate::executables::WALL_DEADLINE).map_err(|_| std::io::ErrorKind::TimedOut);
    let port = next()?;
    let ran = Command::new(&client).arg(&port).output_within()?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    let refused = String::from_utf8_lossy(&ran.stdout).into_owned();
    let took = next()?;
    drop(serving);
    std::fs::remove_dir_all(&dir)?;
    assert!(took.starts_with("the server took a connection: "), "{took}");
    // Why depends on the system: none trusts its authority, and macOS also finds a certificate
    // good for a hundred years not standards compliant.
    assert!(refused.starts_with("the server's certificate "), "{refused}");
    Ok(())
}

/// A server's round that ends by `continue` closes its connection with no answer, and one that
/// ends by `break` stops the server: it takes no more connections, the running rounds finish, and
/// the loop ends normally, so what follows it runs.
#[test]
fn a_servers_rounds_continue_and_break_natively() -> std::io::Result<()> {
    use std::io::{BufRead as _, Write as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("rounds-continue-break")?;
    let program = dir.join("rounds.fen");
    std::fs::write(
        &program,
        "from std.net import NetError

def main(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        stdout.print(server.port)
        for conn in parallel(server):
            line = conn.read_line()? else \"\"
            if line == \"skip\":
                continue
            if line == \"stop\":
                break
            conn.write(f\"{line}\\n\")?
    stdout.print(\"served\")
",
    )?;
    let executable = dir.join("rounds");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new(&executable)
            .env("FENNEC_THREADS", "2")
            // What it holds is measured.
            .envs(measured_asan_options())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    // What the server answers a line with, or nothing when it closes first.
    let ask = |line: &str| -> std::io::Result<String> {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(format!("{line}\n").as_bytes())?;
        let mut back = String::new();
        let _ = std::io::BufReader::new(stream).read_line(&mut back);
        Ok(back)
    };
    let answers: Vec<String> =
        ["a", "skip", "b", "stop"].into_iter().map(ask).collect::<std::io::Result<_>>()?;
    assert_eq!(answers, ["a\n", "", "b\n", ""]);
    // After `break`, the loop ends, and the program goes on to its end and stops by itself.
    let deadline = std::time::Instant::now() + crate::executables::WALL_DEADLINE;
    let ended = loop {
        if let Some(status) = server.0.try_wait()? {
            break status;
        }
        assert!(std::time::Instant::now() < deadline, "the server went on after `break`");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert!(ended.success(), "{ended}");
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A connection a server took holds a line to 64 KiB, its ending included, unless `max_line=` lets
/// it hold more, and a read given `timeout=` gives up then: a client can't hold a round, or its
/// memory, for good. Given no `timeout=`, a read there waits 5 minutes, which
/// `net::tests::a_servers_connection_waits_a_while_and_holds_a_shorter_line` holds to. From the
/// HTTP server limits audit (#2999).
#[test]
fn a_servers_connection_holds_a_line_to_64_kib_unless_told_otherwise() -> std::io::Result<()> {
    use std::io::{BufRead as _, Write as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = "from std.net import NetError

## How long the line read was, or why it failed.
def answer(read: () -> str? fails NetError) -> str:
    line = read() except why:
        return why.message()
    text = line else \"\"
    return str(len(text))

def main(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        stdout.print(server.port)
        for conn in parallel(server):
            asked = conn.read_line()? else \"\"
            mut said = \"\"
            if asked == \"raised\":
                said = answer(() => conn.read_line(max_line=65537)?)
            elif asked == \"quick\":
                said = answer(() => conn.read_line(timeout=50ms)?)
            else:
                said = answer(() => conn.read_line()?)
            conn.write(f\"{said}\\n\")?
";
    let long = format!("{}\n", "x".repeat(65_536));
    let dir = folder("served_line_cap")?;
    let program = dir.join("lines.fen");
    std::fs::write(&program, source)?;
    let executable = dir.join("lines");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_THREADS_RUNTIME", "1")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new(&executable)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    // What the server answers `asked` and then `sent` with, the connection left open.
    let ask = |asked: &str, sent: &[u8]| -> std::io::Result<String> {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(format!("{asked}\n").as_bytes())?;
        stream.write_all(sent)?;
        let mut back = String::new();
        let _ = std::io::BufReader::new(stream).read_line(&mut back);
        Ok(back)
    };
    assert_eq!(ask("plain", long.as_bytes())?, "a line was longer than 65536 bytes\n");
    assert_eq!(ask("raised", long.as_bytes())?, "65536\n");
    assert_eq!(ask("plain", b"short\n")?, "5\n");
    assert_eq!(ask("quick", b"")?, "gave up after 0.05s\n");
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server can be stopped from inside its program, each way there is. Served from a launched
/// task, nothing could end it: closing it did nothing, as its listener is with its workers while
/// it's served and not among the open sockets, and a task told to stop while it served went on
/// waiting for its server. So a program that served in a task could never end.
///
/// - `server.close()` ends a loop over the server, and `serve`, as their docs say: it takes no more
///   connections, the rounds running finish, and the task goes on past the loop. A task can
///   close a server `main` serves the same way.
/// - Failing out of the block that launched the task stops the task, and its server with it.
/// - So does the block's `stop_after`, when the block ends with the task still serving.
///
/// Each program is its own client, and each is built for a heap audit and run under it: it ends
/// with what it should have printed, nothing live and nothing said. A task prints beside `main`,
/// so the lines are compared in any order.
#[test]
fn a_server_served_from_a_task_can_be_stopped_from_inside_the_program() -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let dir = folder("server-stopped-inside")?;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let shapes: [(&str, &[&str]); 5] = [
        ("server_closed_while_served", &["closed", "hello", "stopped", "the loop ended"]),
        ("server_served_by_main_closed_by_a_task", &["hello", "stopped", "the loop ended"]),
        (
            "http_server_closed_while_served",
            &["200 hello /burrow", "200 hello /den", "serve returned", "stopped"],
        ),
        ("server_stopped_by_a_failed_block", &["200 hello /den", "finished after 1", "stopped"]),
        ("server_stopped_by_stop_after", &["200 hello /den", "stopped"]),
    ];
    for (shape, wanted) in shapes {
        let program = dir.join(format!("{shape}.fen"));
        std::fs::copy(fixtures.join(format!("{shape}.fen")), &program)?;
        let executable = dir.join(shape);
        let built = crate::executables::fennec_command()
            .args(["build"])
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_NO_DAEMON", "1")
            .env_remove("FENNEC_THREADS_RUNTIME")
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{shape}: {}", String::from_utf8_lossy(&built.stderr));
        for threads in ["1", "4", "16"] {
            let how = format!("{shape} on {threads} threads");
            // A server that isn't stopped waits for ever, spending nothing: two minutes by the
            // clock says so, where these take under a second.
            let ended = Command::new(&executable)
                .env("FENNEC_AUDIT", "1")
                .env("FENNEC_COUNTS", "1")
                .env("FENNEC_THREADS", threads)
                .env_remove("FENNEC_AUDIT_SELFTEST")
                .output_limited(crate::executables::PROGRAM_DEADLINE, std::time::Duration::from_secs(120))?;
            let (printed, said) =
                (String::from_utf8_lossy(&ended.stdout), String::from_utf8_lossy(&ended.stderr));
            assert_eq!(ended.status.code(), Some(0), "{how}: {printed}{said}");
            let mut lines: Vec<&str> = printed.lines().collect();
            lines.sort_unstable();
            assert_eq!(lines, wanted, "{how}: {said}");
            assert!(said.contains(" live 0"), "{how}: {said}");
            assert!(!said.contains("heap audit"), "{how}: {said}");
        }
    }
    std::fs::remove_dir_all(&dir)
}

/// A round launches a task with `stop_after=100ms`. The task computes for three seconds, past its
/// stop and the hard stop a second after it, and then reads the round's connection, whose client
/// stays silent.
#[cfg(unix)]
const STOPPED_BEFORE_ITS_READ: &str = "from std.concurrent import Crashed
from std.net import Connection, NetError

# Computes for three seconds, then reads.
def late(conn: Connection, clock: Clock) fails NetError:
    started = clock.now()
    mut spins = 0
    while (clock.now() - started).nanos < 3_000_000_000:
        spins += 1
    got = conn.read(1)?
    if len(got) > spins: return

def serve_one(conn: Connection, clock: Clock, stdout: Stdout) fails Crashed | NetError:
    started = clock.now()
    with launch(() => late(conn, clock), stop_after=100ms)?:
        stdout.print(\"the block's code is done\")
    took = clock.now() - started
    stdout.print(\"the block ended within six seconds:\", took.nanos < 6_000_000_000)

def main(net: Net, clock: Clock, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        for conn in parallel(server):
            serve_one(conn, clock, stdout) except why:
                stdout.print(f\"the round ended early: {why}\")
            break
";

/// A task told to stop before it comes to its round's connection's wait is cut short there, as at
/// every other wait. That wait was the one park that didn't look for a stop first, so the task
/// parked, and its block waited with it until the client closed (found 2026-12-04).
/// A task that came to it before its hard stop, as one computing for only a second does, was
/// woken by that, so this one comes after. The client stays connected and silent for 20 seconds;
/// the block ends about three seconds in.
#[cfg(unix)]
#[test]
fn a_task_stopped_before_its_connections_wait_is_cut_short_there() -> std::io::Result<()> {
    use std::io::{BufRead, Read};
    if !ready() {
        return Ok(());
    }
    let dir = folder("stopped-before-its-connection-wait")?;
    let program = dir.join("late.fen");
    std::fs::write(&program, STOPPED_BEFORE_ITS_READ)?;
    let executable = dir.join("late");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for threads in ["1", "4"] {
        let mut server = Running(
            Command::new(&executable)
                .env("FENNEC_THREADS", threads)
                .stdout(std::process::Stdio::piped())
                .spawn()?,
        );
        let mut printed =
            std::io::BufReader::new(server.0.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?);
        let mut port = String::new();
        printed.read_line(&mut port)?;
        let port: u16 = port.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
        let silent = connected(port)?;
        // Closed after 20 seconds, so a program waiting for its client ends rather than hanging
        // the test: it then says the block took longer than six.
        let closer = silent.try_clone()?;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(20));
            let _ = closer.shutdown(std::net::Shutdown::Both);
        });
        let mut rest = String::new();
        printed.read_to_string(&mut rest)?;
        assert_eq!(
            rest, "the block's code is done\nthe block ended within six seconds: True\n",
            "on {threads} threads"
        );
        assert_eq!(server.0.wait()?.code(), Some(0), "on {threads} threads");
        drop(silent);
    }
    std::fs::remove_dir_all(&dir)
}

/// `serve` answers a request its handler failed on with a 500 that says only that the server
/// couldn't answer it, and carries on: the next request is answered as before, and `serve` returns
/// once the server is closed. The failure is an error in the server's log, on one line: the
/// request's path, decoded, has a line break in it, which the log writes escaped, so a client
/// can't forge an entry. Another's has a line separator, a right-to-left override and ` failed: `
/// in it: the separator and the override are written escaped too, and the path is in quotes, any
/// `"` of its own as `%22`, so its words aren't the line's (HTTP audit, 2026-11-29). Built for a heap audit and run under it on 1, 4 and 16 threads, it ends
/// with what it should have printed, nothing live and nothing said.
#[test]
fn a_server_answers_a_failed_handler_with_a_500_and_logs_it() -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let dir = folder("server-failed-handler")?;
    let shape = "http_server_answers_a_failure_500";
    let program = dir.join(format!("{shape}.fen"));
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(format!("{shape}.fen")),
        &program,
    )?;
    let executable = dir.join(shape);
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_AUDIT", "1")
        .env("FENNEC_NO_DAEMON", "1")
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let wanted = [
        "200 hello /den",
        "500 the server couldn't answer this request",
        "500 the server couldn't answer this request",
        r#"ERROR GET "/fail\r\nINFO forged" failed: Refused.Said(words="den")"#,
        r#"ERROR GET "/fail\u{2028}\u{202e}%22 failed: forged" failed: Refused.Said(words="den")"#,
        "serve returned",
        "stopped",
    ];
    for threads in ["1", "4", "16"] {
        let how = format!("on {threads} threads");
        let ended = Command::new(&executable)
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_COUNTS", "1")
            .env("FENNEC_THREADS", threads)
            .env_remove("FENNEC_AUDIT_SELFTEST")
            .output_limited(crate::executables::PROGRAM_DEADLINE, std::time::Duration::from_secs(120))?;
        let (printed, said) =
            (String::from_utf8_lossy(&ended.stdout), String::from_utf8_lossy(&ended.stderr));
        assert_eq!(ended.status.code(), Some(0), "{how}: {printed}{said}");
        let mut lines: Vec<&str> = printed.lines().collect();
        lines.sort_unstable();
        assert_eq!(lines, wanted, "{how}: {said}");
        assert!(said.contains(" live 0"), "{how}: {said}");
        assert!(!said.contains("heap audit"), "{how}: {said}");
    }
    std::fs::remove_dir_all(&dir)
}

/// `serve` answers a request its handler crashed on with a 500, as `docs/language.md` says, the
/// same one it answers a failed handler with, and carries on: the next request is answered as
/// before. Before, the round's crash closed the connection with no answer at all, which a client
/// or a proxy takes for a broken connection (found 2026-12-04). Built for a heap
/// audit and run under it on 1, 4 and 16 threads, it ends with what it should have printed and
/// nothing live, and says the crash.
#[test]
fn a_server_answers_a_crashed_handler_with_a_500() -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let dir = folder("server-crashed-handler")?;
    let shape = "http_server_answers_a_crash_500";
    let program = dir.join(format!("{shape}.fen"));
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(format!("{shape}.fen")),
        &program,
    )?;
    let executable = dir.join(shape);
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_AUDIT", "1")
        .env("FENNEC_NO_DAEMON", "1")
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let wanted =
        ["200 hello /den", "500 the server couldn't answer this request", "serve returned", "stopped"];
    for threads in ["1", "4", "16"] {
        let how = format!("on {threads} threads");
        let ended = Command::new(&executable)
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_COUNTS", "1")
            .env("FENNEC_THREADS", threads)
            .env_remove("FENNEC_AUDIT_SELFTEST")
            .output_limited(crate::executables::PROGRAM_DEADLINE, std::time::Duration::from_secs(120))?;
        let (printed, said) =
            (String::from_utf8_lossy(&ended.stdout), String::from_utf8_lossy(&ended.stderr));
        assert_eq!(ended.status.code(), Some(0), "{how}: {printed}{said}");
        let mut lines: Vec<&str> = printed.lines().collect();
        lines.sort_unstable();
        assert_eq!(lines, wanted, "{how}: {said}");
        assert!(said.contains("index"), "{how}: the crash wasn't said: {said}");
        assert!(said.contains(" live 0"), "{how}: {said}");
        assert!(!said.contains("heap audit"), "{how}: {said}");
    }
    std::fs::remove_dir_all(&dir)
}

/// A server's blocking work isn't starved by clients waiting on that same server. Clients in
/// `parallel` rounds `net.post` to a server served from a task, whose handler writes to SQLite on
/// a blocking thread. When each client's exchange held a blocking thread while it waited for its
/// answer, eight clients took all of a fixed eight, the handlers queued behind them, and the
/// clients failed at their 30-second timeout. Exchanges park on their sockets now (#1823), and the
/// pool grows while every thread is busy, so the handlers get theirs at 100 clients too.
///
/// A hundred is more than the pool's 64 blocking threads, so exchanges holding them would starve
/// the handlers, and under the 128 connections the Mac keeps waiting for a server to take. With
/// three hundred, a loaded machine left the server's accepts behind, the queue overflowed and the
/// Mac reset the rest: 184 of 300 saved (#1903).
///
/// Each run is built for a heap audit and run under it, on 1, 4 and 16 threads: it ends with
/// what it should have printed, nothing live and nothing said.
#[test]
fn a_servers_blocking_work_isnt_starved_by_its_own_clients() -> std::io::Result<()> {
    served_while_its_clients_post("blocking-pool-not-starved", &[8, 32, 100])
}

/// Builds `served_handler_blocks_while_clients_post.fen` for a heap audit, and runs it with each
/// number of `clients` on 1, 4 and 16 threads. Every client's answer has to be saved.
fn served_while_its_clients_post(name: &str, clients: &[usize]) -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let dir = folder(name)?;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let shape = "served_handler_blocks_while_clients_post";
    let program = dir.join(format!("{shape}.fen"));
    std::fs::copy(fixtures.join(format!("{shape}.fen")), &program)?;
    let executable = dir.join(shape);
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_AUDIT", "1")
        .env("FENNEC_NO_DAEMON", "1")
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{shape}: {}", String::from_utf8_lossy(&built.stderr));
    for &count in clients {
        for threads in ["1", "4", "16"] {
            let how = format!("{count} clients on {threads} threads");
            // A starved server fails its clients at their 30-second timeout, in waves: two minutes
            // by the clock says so, where these take under a second.
            let ended = Command::new(&executable)
                .env("CLIENTS", count.to_string())
                .env("TMPDIR", &dir)
                .env("FENNEC_AUDIT", "1")
                .env("FENNEC_COUNTS", "1")
                .env("FENNEC_THREADS", threads)
                .env_remove("FENNEC_AUDIT_SELFTEST")
                .output_limited(crate::executables::PROGRAM_DEADLINE, std::time::Duration::from_secs(120))?;
            let (printed, said) =
                (String::from_utf8_lossy(&ended.stdout), String::from_utf8_lossy(&ended.stderr));
            assert_eq!(ended.status.code(), Some(0), "{how}: {printed}{said}");
            assert_eq!(printed, format!("{count} of {count} saved\n{count} rows kept\n"), "{how}: {said}");
            assert!(said.contains(" live 0"), "{how}: {said}");
            assert!(!said.contains("heap audit"), "{how}: {said}");
        }
    }
    std::fs::remove_dir_all(&dir)
}

/// A server's round that ends early from an `except` arm, with `continue`, gives back how it ended
/// as one ending in its body does, and each connection still closes (#2284). A server answering two
/// lines and then told to stop by `break`, after which `main` goes on.
#[test]
fn a_round_that_ends_in_an_except_arm_serves_until_break() -> std::io::Result<()> {
    use std::io::{BufRead as _, Write as _};
    if !ready() {
        return Ok(());
    }
    let dir = folder("round-ends")?;
    let head = "from std.net import NetError, Server

def answering(server: Server, stdout: Stdout):
    for conn in parallel(server):
        line = conn.read_line() except why:
            stdout.print(\"a read failed\", f\"{why}\")
            continue
        said = line else \"nothing\"
        if said == \"stop\":
";
    let tail = "        conn.write(f\"{said} back\\n\") except why:
            stdout.print(\"a write failed\", f\"{why}\")

def main(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        stdout.print(server.port)
        answering(server, stdout=stdout)
    stdout.print(\"served\")
";
    let name = "by_break";
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, format!("{head}            break\n{tail}"))?;
    let executable = dir.join(name);
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{name}: {}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new(&executable)
            .env("FENNEC_THREADS", "2")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    for line in ["a", "b", "stop"] {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(format!("{line}\n").as_bytes())?;
        let mut back = String::new();
        let _ = std::io::BufReader::new(stream).read_line(&mut back);
        let wanted = if line == "stop" { String::new() } else { format!("{line} back\n") };
        assert_eq!(back, wanted, "{name}");
    }
    // Serving ends, `answering` returns and `main` ends: the program exits by itself.
    let deadline = std::time::Instant::now() + crate::executables::WALL_DEADLINE;
    let ended = loop {
        if let Some(status) = server.0.try_wait()? {
            break status;
        }
        assert!(std::time::Instant::now() < deadline, "{name}: the server went on after `stop`");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert_eq!(ended.code(), Some(0), "{name}");
    std::fs::remove_dir_all(&dir)
}

/// Runs the echo server at `executable` under a heap audit on two workers, has it serve five
/// lines and a stop, six rounds, and gives how it ended and what it said. `selftest` is what
/// `FENNEC_AUDIT_SELFTEST` is set to, if anything.
fn served_six_rounds(executable: &Path, selftest: Option<&str>) -> std::io::Result<(Option<i32>, String)> {
    use std::io::{BufRead as _, Read as _, Write as _};
    let mut command = Command::new(executable);
    command.env("FENNEC_AUDIT", "1").env("FENNEC_COUNTS", "1").env("FENNEC_THREADS", "2");
    match selftest {
        Some(how) => command.env("FENNEC_AUDIT_SELFTEST", how),
        None => command.env_remove("FENNEC_AUDIT_SELFTEST"),
    };
    let mut server =
        Running(command.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    for line in ["a", "b", "c", "d", "e", "stop"] {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(format!("{line}\n").as_bytes())?;
        let mut back = String::new();
        let _ = std::io::BufReader::new(stream).read_line(&mut back);
        let wanted = if line == "stop" {
            String::new()
        } else {
            format!("{line}, as a text long enough for a block of its own\n")
        };
        assert_eq!(back, wanted);
    }
    let deadline = std::time::Instant::now() + crate::executables::WALL_DEADLINE;
    let ended = loop {
        if let Some(status) = server.0.try_wait()? {
            break status;
        }
        assert!(std::time::Instant::now() < deadline, "the server went on after `break`");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let mut said = String::new();
    if let Some(mut errors) = server.0.stderr.take() {
        errors.read_to_string(&mut said)?;
    }
    Ok((ended.code(), said))
}

/// A block a served round leaves behind is counted and audited, on the worker that holds it. A
/// round's blocks end with it and are handed to no one, so one that's left is in its worker's own
/// table, which neither the count of what's live at the end of a run nor the heap audit read: a
/// server that left a block for every request ended with `live 0` and a clean audit, however long
/// it served. Now a worker that stops serving looks at what it still holds.
///
/// A program can't leave a block itself, so the leak is the runtime's, made on purpose under
/// `FENNEC_AUDIT_SELFTEST=rounds`: one block for each round. The same server run without it
/// leaves nothing and says nothing.
#[test]
fn a_block_a_served_round_leaves_is_counted_and_audited_on_its_worker() -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let dir = folder("rounds-leave-blocks")?;
    let program = dir.join("rounds.fen");
    std::fs::write(
        &program,
        "from std.net import NetError

def main(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        stdout.print(server.port)
        for conn in parallel(server):
            line = conn.read_line()? else \"\"
            if line == \"stop\":
                break
            conn.write(f\"{line}, as a text long enough for a block of its own\\n\")?
    stdout.print(\"served\")
",
    )?;
    let executable = dir.join("rounds");
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_AUDIT", "1")
        .env("FENNEC_NO_DAEMON", "1")
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (code, said) = served_six_rounds(&executable, None)?;
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains(" live 0"), "{said}");
    assert!(!said.contains("heap audit"), "{said}");
    let (code, said) = served_six_rounds(&executable, Some("rounds"))?;
    assert_eq!(code, Some(87), "{said}");
    assert!(said.contains("heap audit: a worker that stopped serving was left holding blocks"), "{said}");
    assert_eq!(
        said.lines().filter(|line| line.starts_with("heap audit: leaked: str at ")).count(),
        6,
        "{said}"
    );
    assert!(said.contains(" live 6"), "{said}");
    std::fs::remove_dir_all(&dir)
}

/// What a served round leaves is found wherever the server runs, and on any number of threads.
/// A worker that left a server used to look at what it held only when nothing else was parked
/// on it. A server run from inside a launched task, as one beside a tick task is, has that task
/// on one of its workers, so that worker's rounds were never looked at: with the server in a
/// task, 0 of 6 blocks were found on 1 thread, 3 on 2, 4 on 4 and 5 on 16, and `live` said the
/// same. Now a worker looks whenever it leaves its last server, at the blocks no task still
/// running on it made.
///
/// Each program serves and asks itself: five lines and a stop for each server. With the runtime
/// leaving a block for every round (`FENNEC_AUDIT_SELFTEST=rounds`), every one is named and
/// counted, once: two servers one after the other used to count the first one's twice. Without
/// it, each program ends with nothing live and nothing said.
#[test]
fn a_block_a_round_leaves_is_found_wherever_the_server_runs() -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let dir = folder("rounds-left-anywhere")?;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    // Each shape with how many rounds it serves.
    let shapes = [("in_a_task", 6), ("in_main", 6), ("beside_a_tick", 6), ("twice", 12)];
    for (shape, rounds) in shapes {
        let program = dir.join(format!("{shape}.fen"));
        std::fs::copy(fixtures.join(format!("rounds_left_{shape}.fen")), &program)?;
        let executable = dir.join(shape);
        let built = crate::executables::fennec_command()
            .args(["build"])
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_NO_DAEMON", "1")
            .env_remove("FENNEC_THREADS_RUNTIME")
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{shape}: {}", String::from_utf8_lossy(&built.stderr));
        for threads in ["1", "2", "4", "16"] {
            let ran = |selftest: Option<&str>| -> std::io::Result<(Option<i32>, String)> {
                let mut command = Command::new(&executable);
                command.env("FENNEC_AUDIT", "1").env("FENNEC_COUNTS", "1").env("FENNEC_THREADS", threads);
                match selftest {
                    Some(how) => command.env("FENNEC_AUDIT_SELFTEST", how),
                    None => command.env_remove("FENNEC_AUDIT_SELFTEST"),
                };
                // Each takes under a second, and one that waits for something that never comes
                // spends nothing: a minute by the clock says so, and which program it was. On
                // Windows the second one's clients, in a task, blocked the one worker that had to
                // answer them, and the test took its ten minutes to say only that something hung.
                let ended = command
                    .output_limited(crate::executables::PROGRAM_DEADLINE, std::time::Duration::from_secs(60))
                    .map_err(|error| {
                        let leaving = if selftest.is_some() { ", leaving a block a round" } else { "" };
                        let said = format!("{shape} on {threads} threads{leaving}: {error}");
                        std::io::Error::new(error.kind(), said)
                    })?;
                Ok((ended.status.code(), String::from_utf8_lossy(&ended.stderr).into_owned()))
            };
            let how = format!("{shape} on {threads} threads");
            let (code, said) = ran(None)?;
            assert_eq!(code, Some(0), "{how}: {said}");
            assert!(said.contains(" live 0"), "{how}: {said}");
            assert!(!said.contains("heap audit"), "{how}: {said}");
            let (code, said) = ran(Some("rounds"))?;
            assert_eq!(code, Some(87), "{how}: {said}");
            assert!(
                said.contains("heap audit: a worker that stopped serving was left holding blocks"),
                "{how}: {said}"
            );
            assert_eq!(
                said.lines().filter(|line| line.starts_with("heap audit: leaked: str at ")).count(),
                rounds,
                "{how}: {said}"
            );
            assert!(said.contains(&format!(" live {rounds}\n")), "{how}: {said}");
        }
    }
    std::fs::remove_dir_all(&dir)
}

/// A built server whose rounds crash on purpose, for every tenth request: each crash ends only its
/// own round, closing its connection, and the server answers the other nine.
#[test]
fn a_server_whose_rounds_crash_answers_the_rest_natively() -> std::io::Result<()> {
    use std::io::{BufRead as _, Write as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("crashing-rounds")?;
    let program = dir.join("crashing.fen");
    std::fs::write(
        &program,
        "from std.net import NetError

def main(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        stdout.print(server.port)
        for conn in parallel(server):
            line = conn.read_line()? else \"\"
            if line == \"crash\":
                nothing: list[int] = []
                stdout.print(nothing[3])
            conn.write(f\"{line}\\n\")?
",
    )?;
    let executable = dir.join("crashing");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Command::new(&executable)
        .env("FENNEC_THREADS", "2")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let mut printed = std::io::BufReader::new(server.stdout.take().expect("its output"));
    let mut port = String::new();
    printed.read_line(&mut port)?;
    let port: u16 = port.trim().parse().unwrap_or(0);
    let (mut answered, mut closed) = (0, 0);
    for request in 1_u32..=30 {
        let line = if request.is_multiple_of(10) { "crash".to_owned() } else { format!("request {request}") };
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(format!("{line}\n").as_bytes())?;
        let mut back = String::new();
        let read = std::io::BufReader::new(stream).read_line(&mut back).unwrap_or(0);
        if read == 0 {
            closed += 1;
        } else {
            assert_eq!(back, format!("{line}\n"));
            answered += 1;
        }
    }
    // A round's connection closes as it ends, which can be before it's written why, so the server
    // is given time to say so for the last one.
    let said = server.stderr.take().expect("its errors");
    let (sender, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(said).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    let mut errors = String::new();
    while errors.matches("error:").count() < 3 {
        let Ok(line) = lines.recv_timeout(crate::executables::WALL_DEADLINE) else { break };
        errors.push_str(&line);
        errors.push('\n');
    }
    server.kill()?;
    server.wait()?;
    assert_eq!((answered, closed), (27, 3), "{errors}");
    assert_eq!(errors.matches("error:").count(), 3, "each crash says why: {errors}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// On one thread, a round only computing, for far longer than the test waits, still lets another
/// connection's round answer: its loop's turns tick, and a tick lets the other tasks run. It once
/// held the thread until it finished, so the second round waited for all of it.
#[test]
fn a_round_only_computing_lets_the_others_answer() -> std::io::Result<()> {
    use std::io::{BufRead as _, Write as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("ticking-rounds")?;
    let program = dir.join("ticking.fen");
    std::fs::write(
        &program,
        "from std.net import NetError

def churn(turns: int) -> int:
    mut x = 1
    mut n = 0
    while n < turns:
        x = (x * 31 + 7) % 1000003
        n += 1
    return x

def main(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        stdout.print(server.port)
        for conn in parallel(server):
            line = conn.read_line()? else \"\"
            if line == \"spin\":
                conn.write(f\"spun {churn(1_000_000_000_000)}\\n\")?
            else:
                conn.write(\"pong\\n\")?
",
    )?;
    let executable = dir.join("ticking");
    let mut command = crate::executables::fennec_command();
    command.args(["build", "--release", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new(&executable)
            .env("FENNEC_THREADS", "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?,
    );
    let mut printed = std::io::BufReader::new(server.0.stdout.take().expect("its output"));
    let mut port = String::new();
    printed.read_line(&mut port)?;
    let port: u16 = port.trim().parse().unwrap_or(0);
    // The spinning round has started before the ping comes: its line is read, so it's computing.
    let mut spinning = std::net::TcpStream::connect(("127.0.0.1", port))?;
    spinning.write_all(b"spin\n")?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut ping = std::net::TcpStream::connect(("127.0.0.1", port))?;
    ping.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
    ping.write_all(b"ping\n")?;
    let mut back = String::new();
    let read = std::io::BufReader::new(ping).read_line(&mut back);
    drop(spinning);
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(back, "pong\n", "the ping wasn't answered while the other round computed: {read:?}");
    Ok(())
}

/// On one thread, rounds spinning every way a loop can go back to its start still let another
/// connection's round answer: a `while True` whose only way back is `continue`, a `for` whose body
/// tests a value and goes on to its step, a loop whose inner loop is left by `break` on its first
/// turn, and a loop walking a generator that yields on every turn of its own, where the walking
/// loop ticks for each. And one with no loop at all, calling itself (#2594), whose calls are
/// counted on the thread. A task ticks once a turn, on its jump back to the loop's start, or at
/// each call of a function that can call itself again, and each spinning round here was started,
/// and is still spinning, when its ping comes.
#[test]
fn a_round_spinning_through_any_way_back_lets_the_others_answer() -> std::io::Result<()> {
    use std::io::{BufRead as _, Write as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("ticking-ways-back")?;
    let program = dir.join("ways_back.fen");
    std::fs::write(&program, WAYS_BACK)?;
    let executable = dir.join("ways_back");
    let mut command = crate::executables::fennec_command();
    command.args(["build", "--release", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new(&executable)
            .env("FENNEC_THREADS", "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?,
    );
    let mut printed = std::io::BufReader::new(server.0.stdout.take().expect("its output"));
    let mut port = String::new();
    printed.read_line(&mut port)?;
    let port: u16 = port.trim().parse().unwrap_or(0);
    let mut spinning = Vec::new();
    let mut answers = Vec::new();
    for way in ["skipping", "testing", "leaving", "walking", "recursing"] {
        // The round has read its line before the ping comes, so it's spinning.
        let mut spinner = std::net::TcpStream::connect(("127.0.0.1", port))?;
        spinner.write_all(format!("{way}\n").as_bytes())?;
        spinning.push(spinner);
        std::thread::sleep(std::time::Duration::from_millis(300));
        let mut ping = std::net::TcpStream::connect(("127.0.0.1", port))?;
        ping.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        ping.write_all(b"ping\n")?;
        let mut back = String::new();
        let read = std::io::BufReader::new(ping).read_line(&mut back);
        answers.push((way, back, read.is_ok()));
    }
    drop(spinning);
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    for (way, back, read) in answers {
        assert_eq!(back, "pong\n", "the ping wasn't answered while a round spun {way} (read {read})");
    }
    Ok(())
}

/// Rounds of a server that spin every way a loop can go back to its start, by the line they're
/// sent, and answer `pong` to anything else.
const WAYS_BACK: &str = "from std.net import NetError

def skipping(turns: int) -> int:
    mut x = 1
    mut n = 0
    while True:
        n += 1
        x = (x * 31 + 7) % 1000003
        if n < turns:
            continue
        break
    return x

def testing(turns: int) -> int:
    mut x = 1
    for n in range(turns):
        if x == -1:
            return n
        x = (x * 31 + 7) % 1000003
    return x

def leaving(turns: int) -> int:
    mut x = 1
    mut n = 0
    while n < turns:
        n += 1
        for k in range(1000):
            if k == 0:
                break
        x = (x * 31 + 7) % 1000003
    return x

def forever() -> Iterator[int]:
    mut x = 1
    while True:
        x = (x * 31 + 7) % 1000003
        yield x

def walking() -> int:
    for x in forever():
        if x == -1:
            return x
    return 0

def fib(n: int) -> int:
    if n < 2:
        return n
    return (fib(n - 1) + fib(n - 2)) % 1000003

def main(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        stdout.print(server.port)
        for conn in parallel(server):
            line = conn.read_line()? else \"\"
            many = 1_000_000_000_000
            if line == \"skipping\":
                conn.write(f\"{skipping(many)}\\n\")?
            elif line == \"testing\":
                conn.write(f\"{testing(many)}\\n\")?
            elif line == \"leaving\":
                conn.write(f\"{leaving(many)}\\n\")?
            elif line == \"walking\":
                conn.write(f\"{walking()}\\n\")?
            elif line == \"recursing\":
                conn.write(f\"{fib(90)}\\n\")?
            else:
                conn.write(\"pong\\n\")?
";

/// A hub writes to every member's connection, at 2, 4 and 16 threads, so mostly to connections
/// served on other workers than its own: every member hears every line, and every write goes out.
/// A `Connection` is `shared`, and before, a write from another worker than its round's was
/// refused, so only the members on the hub's worker heard (#2065).
#[test]
fn a_hub_on_another_worker_writes_to_every_members_connection() -> std::io::Result<()> {
    const MEMBERS: usize = 6;
    use std::io::{BufRead as _, Read as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("hub-writes")?;
    let program = dir.join("hub.fen");
    std::fs::write(&program, HUB_WRITES_TO_EVERY_MEMBER)?;
    let executable = dir.join("hub");
    let mut command = crate::executables::fennec_command();
    command.args(["build", "--release", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for threads in ["2", "4", "16"] {
        for _ in 0..2 {
            let mut server = Running(
                Command::new(&executable)
                    .env("FENNEC_THREADS", threads)
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()?,
            );
            let mut printed = std::io::BufReader::new(server.0.stdout.take().expect("its output"));
            let mut port = String::new();
            printed.read_line(&mut port)?;
            every_member_hears_every_line(port.trim().parse().unwrap_or(0), MEMBERS, threads)?;
            let mut rest = String::new();
            printed.read_to_string(&mut rest)?;
            let mut said = String::new();
            server.0.stderr.take().expect("its errors").read_to_string(&mut said)?;
            let status = server.0.wait()?;
            assert_eq!(rest, format!("{} delivered\n", MEMBERS * MEMBERS), "on {threads} threads: {said}");
            assert!(status.success(), "on {threads} threads: {said}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server whose rounds each write through a task of their own, as a chat's do: each line a
/// client sends comes back to it through its writer task, while its round reads the next.
const WRITER_TASK_PER_CONNECTION: &str = r#"from std.concurrent import Closed, Crashed, Inbox
from std.net import Connection, NetError

## Writes each line it's sent to its connection.
def deliver(inbox: Inbox[str], conn: Connection) fails NetError:
    for line in inbox:
        conn.write(line)?
    return

## A round: each line its client sends goes back through the round's writer task.
def attend(conn: Connection) fails NetError | Closed | Crashed:
    with launch((inbox) => deliver(inbox, conn), inbox_size=64)? as mailbox:
        for line in conn.lines()?:
            mailbox.send(f"{line}\n")?
    return

def main(net: Net, stdout: Stdout, stderr: Stderr) fails NetError | IoError:
    with net.listen(0)? as server:
        stdout.print(server.port)
        for conn in parallel(server):
            attend(conn) except why:
                stderr.write_line(f"{why}")?
    return
"#;

/// As many clients as the server has workers each send 4 MB and never read what comes back, so
/// each one's writer task waits on it, and another client is still answered at once, on 1 worker
/// and on 2. Such a write parked only when no other wait on its connection had, and its round was
/// waiting to read, so it blocked its worker's thread, and every task there, until its client read:
/// the server answered no one else.
#[test]
fn writer_tasks_waiting_on_clients_that_never_read_leave_their_workers_to_the_rest() -> std::io::Result<()> {
    use std::io::{BufRead as _, Write as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("writer-tasks")?;
    let executable = built_in(&dir, "writers", WRITER_TASK_PER_CONNECTION)?;
    let line = [vec![b'y'; 500_000], b"\n".to_vec()].concat();
    for threads in ["1", "2"] {
        let mut server = Running(
            Command::new(&executable)
                .env("FENNEC_THREADS", threads)
                .stdout(std::process::Stdio::piped())
                .spawn()?,
        );
        let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
        let mut never_reading = Vec::new();
        for _ in 0..threads.parse().unwrap_or(1) {
            let mut client = std::net::TcpStream::connect(("127.0.0.1", port))?;
            client.set_write_timeout(Some(std::time::Duration::from_secs(20)))?;
            for _ in 0..8 {
                client.write_all(&line)?;
            }
            never_reading.push(client);
        }
        // Their answers fill what the sockets hold well within this, and their writer tasks wait.
        std::thread::sleep(std::time::Duration::from_secs(1));
        let mut other = std::net::TcpStream::connect(("127.0.0.1", port))?;
        other.set_read_timeout(Some(std::time::Duration::from_secs(20)))?;
        other.write_all(b"hello\n")?;
        let mut said = String::new();
        std::io::BufReader::new(&other).read_line(&mut said)?;
        assert_eq!(said, "hello\n", "on {threads} threads");
        drop(never_reading);
    }
    std::fs::remove_dir_all(&dir)
}

/// On one thread, a handler only computing, given to `serve` by name or kept in a `Router`, still
/// lets another request be answered: it reaches its round as a value, not by a call, and once never
/// counted its loops' turns, so it held the thread until it finished.
#[test]
fn a_handler_only_computing_lets_the_others_answer() -> std::io::Result<()> {
    use std::io::Write as _;
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let churn = "def churn(turns: int) -> int:
    mut x = 1
    mut n = 0
    while n < turns:
        x = (x * 31 + 7) % 1000003
        n += 1
    return x
";
    let by_name = format!(
        r#"from std.net import NetError, Request, Response

{churn}
def answered(request: Request) -> Response:
    if request.path == "/spin":
        return Response(status=200, body=f"spun {{churn(1_000_000_000_000)}}".encode())
    return Response(status=200, body="pong".encode())

def main(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(answered)
"#
    );
    let routed = format!(
        r#"from std.net import NetError, Response, Router

{churn}
def main(net: Net, stdout: Stdout) fails NetError:
    mut router = Router()
    router.handle("GET /spin", (request, found) => Response(status=200, body=f"spun {{churn(1_000_000_000_000)}}".encode()))
    router.handle("GET /ping", (request, found) => Response(status=200, body="pong".encode()))
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve((request) => router.respond(request))
"#
    );
    for (name, source) in [("by-name", by_name), ("routed", routed)] {
        let dir = folder(&format!("ticking-handlers-{name}"))?;
        let (server, port) = served_on_one_thread(&dir, &source)?;
        let mut spinning = std::net::TcpStream::connect(("127.0.0.1", port))?;
        spinning.write_all(b"GET /spin HTTP/1.1\r\nhost: here\r\n\r\n")?;
        let (reply, read) = asked_meanwhile(port, "/ping");
        drop(spinning);
        drop(server);
        std::fs::remove_dir_all(&dir)?;
        assert!(
            reply.starts_with("HTTP/1.1 200") && reply.ends_with("pong"),
            "{name}: the ping wasn't answered while the other handler computed: {read:?} {reply:?}"
        );
    }
    Ok(())
}

/// On one thread, a handler that makes way in the middle of a `parallel` range it runs itself, while
/// another request comes and is answered, still finishes the range with the right values: the ping
/// is answered first, and the range's answer comes after, whole.
#[test]
fn a_handler_making_way_mid_range_finishes_it_right() -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("ticking-mid-range")?;
    // `xored(n)` is every number below `n` xored together: for 2,000,000,001 that's 2,000,000,000.
    // The handler calls it itself too, so it ticks inside the range's turns.
    let source = r#"from std.net import NetError, Request, Response

def xored(turns: int) -> int:
    mut x = 0
    mut n = 0
    while n < turns:
        x = x ^ n
        n += 1
    return x

def answered(request: Request) -> Response:
    if request.path == "/spin":
        values = [xored(turns) for turns in parallel([2_000_000_001, 2_000_000_001])]
        return Response(status=200, body=f"spun {values} {xored(1)}".encode())
    return Response(status=200, body="pong".encode())

def main(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(answered)
"#;
    let (server, port) = served_on_one_thread(&dir, source)?;
    let mut spinning = std::net::TcpStream::connect(("127.0.0.1", port))?;
    spinning.write_all(b"GET /spin HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n")?;
    let (reply, read) = asked_meanwhile(port, "/ping");
    // Nothing of the range's answer yet: the ping didn't wait for it.
    spinning.set_nonblocking(true)?;
    let mut first = [0_u8; 1];
    let early = spinning.peek(&mut first);
    spinning.set_nonblocking(false)?;
    spinning.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
    let mut spun = String::new();
    let finished = spinning.read_to_string(&mut spun);
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    assert!(reply.ends_with("pong"), "the ping wasn't answered: {read:?} {reply:?}");
    assert!(
        early.as_ref().is_err_and(|err| err.kind() == std::io::ErrorKind::WouldBlock),
        "the range had answered before the ping: {early:?}"
    );
    assert!(spun.ends_with("spun [2000000000, 2000000000] 0"), "{finished:?} {spun:?}");
    Ok(())
}

/// `source` written to `dir`, built release with the threads runtime, and started on one thread:
/// the running server, and the port it printed first.
fn served_on_one_thread(dir: &Path, source: &str) -> std::io::Result<(Running, u16)> {
    use std::io::BufRead as _;
    let program = dir.join("served.fen");
    std::fs::write(&program, source)?;
    let executable = dir.join("served");
    let mut command = crate::executables::fennec_command();
    command.args(["build", "--release", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new(&executable)
            .env("FENNEC_THREADS", "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?,
    );
    let output = server.0.stdout.take().ok_or_else(|| std::io::Error::other("the server has no output"))?;
    let mut printed = std::io::BufReader::new(output);
    let mut port = String::new();
    printed.read_line(&mut port)?;
    Ok((server, port.trim().parse().unwrap_or(0)))
}

/// A request to `path` on `port`, sent once the request already sent has had time to be read
/// and its handler to start: its answer, read within a minute, or why it wasn't.
fn asked_meanwhile(port: u16, path: &str) -> (String, std::io::Result<usize>) {
    use std::io::{Read as _, Write as _};
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut reply = String::new();
    let read = std::net::TcpStream::connect(("127.0.0.1", port)).and_then(|mut asked| {
        // A minute tells a handler that makes way from one that never ends.
        asked.set_read_timeout(Some(std::time::Duration::from_secs(60)))?;
        asked.write_all(
            format!("GET {path} HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n").as_bytes(),
        )?;
        asked.read_to_string(&mut reply)
    });
    (reply, read)
}

/// A round that fails, by `fail` or `?`, stops the server, and its failure passes up out of the
/// loop to the function serving, which handles it. The rounds before it were answered. Natively a
/// round's failure once only ended that round, as a crash does.
#[test]
fn a_server_round_that_fails_passes_its_failure_up_natively() -> std::io::Result<()> {
    use std::io::{BufRead as _, Write as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("failing-rounds")?;
    let program = dir.join("failing.fen");
    std::fs::write(
        &program,
        "from std.net import NetError

error Refused:
    line: str

def checked(line: str) -> str fails Refused:
    if line == \"refuse\":
        fail Refused(line=line)
    return line

def serve(net: Net, stdout: Stdout) -> int fails NetError | Refused:
    with net.listen(0)? as server:
        stdout.print(server.port)
        for conn in parallel(server):
            line = conn.read_line()? else \"\"
            conn.write(f\"{checked(line)?}\\n\")?
    return 0

def main(net: Net, stdout: Stdout):
    _ = serve(net, stdout) except error:
        stdout.print(\"failed:\", error)
        return
    stdout.print(\"served\")
",
    )?;
    let executable = dir.join("failing");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new(&executable)
            .env("FENNEC_THREADS", "2")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?,
    );
    let mut printed = std::io::BufReader::new(server.0.stdout.take().expect("its output"));
    let mut port = String::new();
    printed.read_line(&mut port)?;
    let port: u16 = port.trim().parse().unwrap_or(0);
    let ask = |line: &str| -> std::io::Result<String> {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        stream.write_all(format!("{line}\n").as_bytes())?;
        let mut back = String::new();
        std::io::BufReader::new(stream).read_line(&mut back).unwrap_or(0);
        Ok(back)
    };
    for request in 1..=3 {
        assert_eq!(ask(&format!("request {request}"))?, format!("request {request}\n"));
    }
    assert_eq!(ask("refuse")?, "");
    // It ends by itself: nothing here kills it.
    let deadline = std::time::Instant::now() + crate::executables::WALL_DEADLINE;
    let status = loop {
        if let Some(status) = server.0.try_wait()? {
            break status;
        }
        assert!(std::time::Instant::now() <= deadline, "the server kept going after a round failed");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut printed, &mut rest)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(status.code(), Some(0), "{rest}");
    assert_eq!(rest, "failed: Refused(line=\"refuse\")\n");
    Ok(())
}

/// Routes added with `router.get` and the other methods, written in as calls to `handle`, answer
/// natively: a handler taking its parameters in another order than the path's, a sized int that
/// doesn't hold what's in the path answering 404, as text that isn't a number does, an arrow
/// taking its parameter as text, and routes added through a field and a `ref` parameter.
#[test]
fn routes_added_with_their_methods_answer_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "checked_routes",
        r#"from std.net import Router, Request, Response

struct App:
    router: Router
    greeting: str

    def add(ref self):
        self.router.get("/hello/{who}", (request, who) => Response(status=200, body=f"{self.greeting} {who}".encode()))

def home(request: Request) -> Response:
    return Response(status=200, body="home".encode())

def show(request: Request, id: int) -> Response:
    return Response(status=200, body=f"note {id + 1}".encode())

def pair(request: Request, name: str, id: u8) -> Response:
    return Response(status=200, body=f"{name} {id}".encode())

def more(ref router: Router, prefix: str):
    router.delete("/tags/{tag}", (request, tag) => Response(status=204, body=f"{prefix}{tag}".encode()))

def main(stdout: Stdout):
    mut app = App(router=Router(), greeting="hi")
    app.router.get("/", home)
    app.router.get("/notes/{id}", show)
    app.router.post("/pairs/{id}/{name}", pair)
    app.add()
    more(ref app.router, "tag ")
    asked = [("GET", "/"), ("GET", "/notes/41"), ("GET", "/notes/abc"), ("POST", "/pairs/7/ann"), ("POST", "/pairs/300/ann"), ("GET", "/hello/bo"), ("DELETE", "/tags/x"), ("GET", "/tags/x")]
    for method, path in asked:
        response = app.router.respond(Request(method=method, path=path))
        text = response.body.decode() except InvalidValue(): "?"
        stdout.print(f"{method} {path} {response.status} {text}")
    return
"#,
        "GET / 200 home\nGET /notes/41 200 note 42\nGET /notes/abc 404 there's nothing here\n\
         POST /pairs/7/ann 200 ann 7\nPOST /pairs/300/ann 404 there's nothing here\nGET /hello/bo 200 hi bo\n\
         DELETE /tags/x 204 tag x\nGET /tags/x 405 this takes DELETE\n",
    )
}

/// A server can't make the client hold as much as it likes before a response's body: endless
/// header lines fail, as one endless line does, and so do endless `100 Continue`s. A chunk's data
/// has to end where its size says, with nothing after it but its line ending.
#[test]
fn a_response_cant_make_the_client_hold_without_end() -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};
    if !ready() {
        return Ok(());
    }
    let answers = [
        [
            b"HTTP/1.1 200 OK\r\n".to_vec(),
            b"X-A: b\r\n".repeat(400_000),
            b"Content-Length: 2\r\n\r\nok".to_vec(),
        ]
        .concat(),
        [
            b"HTTP/1.1 100 Continue\r\n\r\n".repeat(200_000),
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec(),
        ]
        .concat(),
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nokEXTRA\r\n0\r\n\r\n".to_vec(),
    ];
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        for answer in answers {
            let (mut stream, _) = listener.accept()?;
            let mut asked = [0_u8; 4096];
            let _ = stream.read(&mut asked)?;
            // The client may stop reading part of the way through.
            let _ = stream.write_all(&answer);
        }
        Ok(())
    });
    let source = format!(
        "from std.net import NetError\n\ndef said(net: Net) -> str:\n    answer = net.get(\"http://127.0.0.1:{port}/\", timeout=10s) except .NotFound() | .Refused() | .TimedOut() | .Closed | .Denied() | .Tls() | .Status() | .Other():\n        return \"refused\"\n    return answer.text()\n\ndef main(net: Net, stdout: Stdout):\n    stdout.print(said(net), said(net), said(net))\n"
    );
    let printed = printed_by("client_holds", &source)?;
    server.join().map_err(|_| std::io::Error::other("the server stopped"))??;
    assert_eq!(printed, "refused refused refused\n");
    Ok(())
}

/// A response's headers are a real dict, however many times a header came. Those that can be
/// joined are, as HTTP says, and `Set-Cookie`, which can't, has all its values in `set_cookies`.
#[test]
fn a_header_sent_twice_is_one_entry_and_keeps_every_value() -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};
    if !ready() {
        return Ok(());
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        let (mut stream, _) = listener.accept()?;
        let mut asked = [0_u8; 4096];
        let _ = stream.read(&mut asked)?;
        stream.write_all(
            b"HTTP/1.1 200 OK\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2\r\nX-Tag: one\r\nX-Tag: two\r\nContent-Length: 0\r\n\r\n",
        )
    });
    let source = format!(
        "def main(net: Net, stdout: Stdout) fails NetError:\n    answer = net.get(\"http://127.0.0.1:{port}/\")?\n    stdout.print(len(answer.headers))\n    stdout.print(answer.headers[\"x-tag\"])\n    stdout.print(answer.set_cookies)\n"
    )
    .replace("def main", "from std.net import NetError\n\ndef main");
    let printed = printed_by("headers_twice", &source)?;
    server.join().map_err(|_| std::io::Error::other("the server stopped"))??;
    assert_eq!(printed, "3\none, two\n[\"a=1\", \"b=2\"]\n");
    Ok(())
}

/// A handler's `set_cookies` are each sent as a `set-cookie` header of their own, after its other
/// headers (HTTP audit, 2026-11-29): before, none was sent, and with `headers` a dict a handler
/// had no way to set two cookies. One with a line break makes the answer a 500, as a header does.
#[test]
fn a_handlers_cookies_are_each_sent_as_a_header() -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};
    if !ready() {
        return Ok(());
    }
    let source = r#"from std.net import Request, Response

def respond(request: Request) -> Response:
    if request.path == "/broken":
        return Response(status=200, set_cookies=["a=1\r\nx-evil: 1"], body="no".encode())
    cookies = ["a=1; Path=/", "b=2; HttpOnly"]
    return Response(status=200, headers={"x-tag": "one"}, set_cookies=cookies, body="ok".encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=10s)
"#;
    let dir = folder("http_server_cookies")?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("serve"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
    stream.write_all(
        b"GET / HTTP/1.1\r\nhost: h\r\n\r\nGET /broken HTTP/1.1\r\nhost: h\r\nConnection: close\r\n\r\n",
    )?;
    let mut heard = String::new();
    stream.read_to_string(&mut heard)?;
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        heard,
        "HTTP/1.1 200 OK\r\nx-tag: one\r\nset-cookie: a=1; Path=/\r\nset-cookie: b=2; HttpOnly\r\ncontent-length: 2\r\n\r\nok\
         HTTP/1.1 500 Internal Server Error\r\ncontent-length: 34\r\nconnection: close\r\n\r\na response header can't be written"
    );
    Ok(())
}

/// A Postgres message from a server: its type, its length, its body.
fn postgres_message(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut message = vec![kind];
    message.extend_from_slice(&u32::try_from(body.len() + 4).unwrap_or(0).to_be_bytes());
    message.extend_from_slice(body);
    message
}

/// A server's `Authentication` message of the type `code`, then `rest`.
fn postgres_auth(code: u32, rest: &[u8]) -> Vec<u8> {
    let mut body = code.to_be_bytes().to_vec();
    body.extend_from_slice(rest);
    postgres_message(b'R', &body)
}

/// What a server says when it's ready for a query.
fn postgres_ready() -> Vec<u8> {
    postgres_message(b'Z', b"I")
}

/// A query's whole answer, ending in the tag `tag`.
fn postgres_answer(tag: &str) -> Vec<u8> {
    let mut tagged = tag.as_bytes().to_vec();
    tagged.push(0);
    [
        postgres_message(b'1', b""),
        postgres_message(b'2', b""),
        postgres_message(b'n', b""),
        postgres_message(b'C', &tagged),
        postgres_ready(),
    ]
    .concat()
}

/// Reads what a client sends up to where it waits for an answer, and gives its messages' types,
/// or nothing once it's gone. The first thing it sends has no type.
fn postgres_flight(stream: &mut std::net::TcpStream, first: bool) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let mut kinds = Vec::new();
    loop {
        let mut kind = [0_u8; 1];
        if !first {
            stream.read_exact(&mut kind).ok()?;
        }
        let mut size = [0_u8; 4];
        stream.read_exact(&mut size).ok()?;
        let mut body = vec![0_u8; usize::try_from(u32::from_be_bytes(size)).ok()?.checked_sub(4)?];
        stream.read_exact(&mut body).ok()?;
        kinds.push(kind[0]);
        if first || kind[0] == b'p' || kind[0] == b'S' {
            return Some(kinds);
        }
        if kind[0] == b'X' {
            return None;
        }
    }
}

/// A server on a port of its own that gives each of `answers` in turn, one for each time the
/// client waits, then hangs up. It gives back the port, and how many passwords it was sent.
fn postgres_scripted(answers: Vec<Vec<u8>>) -> std::io::Result<(u16, std::sync::mpsc::Receiver<usize>)> {
    use std::io::Write as _;
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let (done, passwords) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else { return };
        let mut sent = 0;
        for (at, answer) in answers.iter().enumerate() {
            let Some(kinds) = postgres_flight(&mut stream, at == 0) else { break };
            sent += usize::from(kinds.contains(&b'p'));
            if stream.write_all(answer).is_err() {
                break;
            }
        }
        // What comes after the script, like a password it asked for, or the goodbye.
        while let Some(kinds) = postgres_flight(&mut stream, false) {
            sent += usize::from(kinds.contains(&b'p'));
        }
        let _ = done.send(sent);
    });
    Ok((port, passwords))
}

/// What the next test builds: `connect`, a transaction and a query, against each port it's given.
const POSTGRES_SCRIPTED: &str = r#"from std import postgres
from std.concurrent import TimedOut
from std.crypto import Secret
from std.sql import SqlError

## What a failure says, whichever kind it is.
def said_of(error: SqlError | TimedOut) -> str:
    match error:
        case TimedOut(after=_):
            return "no connection came free"
        case Constraint(reason=reason) | Busy(reason=reason) | Failed(reason=reason):
            return reason
        case Column(name=name, reason=reason):
            return f"column {name}: {reason}"

def run(port: int, weak: bool, net: Net, entropy: Entropy) fails SqlError | TimedOut:
    with postgres.connect(net, entropy, f"postgres://u@127.0.0.1:{port}/d", password=Secret.of("pw"), allow_weak_sign_in=weak, pool_size=1, tls=False)? as db:
        with db.transaction()? as tx:
            _ = tx.execute(t"select 1")?

def main(stdout: Stdout, net: Net, entropy: Entropy):
    for at, port in enumerate(PORTS):
        _ = run(port, weak=at >= STRICT, net=net, entropy=entropy) except error:
            stdout.print(said_of(error))
            continue
        stdout.print("went through")
"#;

/// A server can't trick the driver. A commit the server answers with `ROLLBACK` fails. A server
/// that was given a password has to prove it knows it: one that claims to have checked SCRAM
/// without doing the exchange is refused, and so is one that lets the client in with no proof or
/// asks for the password as it is, which is then never sent.
#[test]
fn postgres_does_not_believe_a_server_that_has_not_proved_itself() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let signed_in = [postgres_auth(0, b""), postgres_ready()].concat();
    let sasl = postgres_auth(10, b"SCRAM-SHA-256\0\0");
    // The signature of nothing under an empty key, which is what a check before the exchange
    // compared with.
    let forged = postgres_auth(12, b"v=thNnmggU2ex3L5XXeMNfxf8Wl8STcVZTxscSFEKSxa0=");
    let works = |tag: &str| vec![postgres_answer("BEGIN"), postgres_answer("SELECT 1"), postgres_answer(tag)];
    let after = |first: Vec<Vec<u8>>, tag: &str| [first, works(tag)].concat();
    let cleartext = postgres_auth(3, b"");
    let scripts = vec![
        // With a password, and SCRAM not done: these are refused.
        after(vec![signed_in.clone()], "COMMIT"),
        after(vec![sasl, [forged, signed_in.clone()].concat()], "COMMIT"),
        after(vec![cleartext.clone(), signed_in.clone()], "COMMIT"),
        // Asked for the weak ways: these go through, up to what the commit says.
        after(vec![signed_in.clone()], "ROLLBACK"),
        after(vec![signed_in.clone()], "COMMIT"),
        after(vec![cleartext, signed_in], "COMMIT"),
    ];
    let mut ports = Vec::new();
    let mut passwords = Vec::new();
    for script in scripts {
        let (port, sent) = postgres_scripted(script)?;
        ports.push(port.to_string());
        passwords.push(sent);
    }
    let source =
        POSTGRES_SCRIPTED.replace("PORTS", &format!("[{}]", ports.join(", "))).replace("STRICT", "3");
    let printed = printed_by("postgres_scripted", &source)?;
    assert_eq!(
        printed,
        "the server let us in without proving it knows the password: `allow_weak_sign_in=True` accepts that\n\
         the server sent its SCRAM proof before the exchange\n\
         the server asks for the password as it is, so it wasn't sent: `allow_weak_sign_in=True` sends it\n\
         the transaction wasn't kept: the server answered the commit with `ROLLBACK`, as it does when something in it failed\n\
         went through\n\
         went through\n"
    );
    let sent: Vec<usize> = passwords.iter().map(|sent| sent.recv().unwrap_or(99)).collect();
    assert_eq!(sent[2], 0, "the password went to a server that asked for it as it is");
    assert_eq!(sent[5], 1, "the password wasn't sent when asked to send it as it is");
    Ok(())
}

/// A server can't skip the step of signing in that proves it knows the password: one that says
/// it's ready without letting the client in is refused, and so is one that sends SCRAM's first
/// message without asking for SCRAM, which would have had the client prove the empty password and
/// taken the server's proof of that, which anyone can make. One asking for an MD5 hash of the
/// password, which a server in the middle could pass on to sign in, is never sent one.
#[test]
fn postgres_takes_each_step_of_signing_in_in_its_turn() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let works = || vec![postgres_answer("BEGIN"), postgres_answer("SELECT 1"), postgres_answer("COMMIT")];
    let unasked = postgres_auth(11, b"r=xyz,s=c2FsdA==,i=4096");
    // The proof of the empty password for that server-first: its salt, `salt`, and 4096 rounds.
    let forged = postgres_auth(12, b"v=G8Nql2SO/dY3qwTf8tjkgD2YGenjgZK2saBuv/HcwgU=");
    let signed_in = [forged, postgres_auth(0, b""), postgres_ready()].concat();
    let md5 = postgres_auth(5, b"salt");
    let scripts = vec![
        [vec![postgres_ready()], works()].concat(),
        [vec![unasked, signed_in], works()].concat(),
        [vec![md5, [postgres_auth(0, b""), postgres_ready()].concat()], works()].concat(),
    ];
    let mut ports = Vec::new();
    for script in scripts {
        ports.push(postgres_scripted(script)?.0.to_string());
    }
    let source =
        POSTGRES_SCRIPTED.replace("PORTS", &format!("[{}]", ports.join(", "))).replace("STRICT", "3");
    let printed = printed_by("postgres_in_turn", &source)?;
    assert_eq!(
        printed,
        "the server said it was ready out of its turn in signing in, so it isn't trusted\n\
         the server sent SCRAM's first message out of its turn in signing in, so it isn't trusted\n\
         the server asks for an MD5 hash of the password, which a server in the middle could pass on to sign in as us, so it wasn't sent: set the user's password with SCRAM-SHA-256\n"
    );
    Ok(())
}

/// A server on a port of its own that reads the 8 bytes of a TLS request, answers `answer`, and
/// hangs up.
fn postgres_tls_answering(answer: &'static [u8]) -> std::io::Result<u16> {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else { return };
        let mut asked = [0_u8; 8];
        if stream.read_exact(&mut asked).is_ok() && asked == [0, 0, 0, 8, 4, 210, 22, 47] {
            let _ = stream.write_all(answer);
        }
    });
    Ok(port)
}

/// `postgres.connect` asks for TLS unless told not to, and never falls back to the clear: a server
/// that says no is refused, and so is one that says yes and then sends plain bytes, as someone
/// in the middle would to have them read as if they came over TLS.
#[test]
fn postgres_asks_for_tls_and_never_falls_back_to_the_clear() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let refused = postgres_tls_answering(b"N")?;
    let injected = postgres_tls_answering(b"SR\0\0\0\x08\0\0\0\0")?;
    let source = format!(
        "from std import postgres\nfrom std.crypto import Secret\nfrom std.sql import SqlError\n\ndef run(port: int, net: Net, entropy: Entropy) fails SqlError:\n    with postgres.connect(net, entropy, f\"postgres://u@localhost:{{port}}/d\", password=Secret.of(\"pw\"))? as _:\n        pass\n\ndef main(stdout: Stdout, net: Net, entropy: Entropy):\n    for port in [{refused}, {injected}]:\n        _ = run(port, net=net, entropy=entropy) except error:\n            stdout.print(error.message())\n            continue\n        stdout.print(\"went through\")\n"
    );
    let printed = printed_by("postgres_tls", &source)?;
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(lines.first().copied(), Some("the server doesn't take TLS: `tls=False` connects without it"));
    assert!(lines.get(1).is_some_and(|line| line.starts_with("TLS with the server failed: ")), "{printed}");
    Ok(())
}

/// A generic function's type parameter can be used only in its body, when a call writes it in
/// brackets: each copy is made from that, not only from the function's signature.
#[test]
fn a_type_parameter_used_only_in_a_body_is_given_by_the_call() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "interface Made:\n    def make() -> Self\n\n    def measure(self) -> int\n\n\
                  struct Part:\n    size = 3\n\n    def make() -> Self:\n        return Self(size=4)\n\n    \
                  def measure(self) -> int:\n        return self.size\n\n\
                  struct Other:\n    size = 8\n\n    def make() -> Self:\n        return Self(size=9)\n\n    \
                  def measure(self) -> int:\n        return self.size\n\n\
                  def build[T: Made]() -> T:\n    return T.make()\n\n\
                  def named[T: Made](text: str) -> str:\n    made = build[T]()\n    return f\"{text} {made.measure()}\"\n\n\
                  def main(stdout: Stdout):\n    stdout.print(named[Part](\"part\"), named[Other](\"other\"))\n";
    let dir = folder("body_only_type_param")?;
    let program = dir.join("told.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("told"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ours = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(ours.0, "part 4 other 9\n");
    Ok(())
}

/// Waits on the network in each way `main` can without a task: a request's answer, bytes, a line,
/// each with a timeout and without, and a packet. Each prints what came.
#[cfg(target_os = "linux")]
const WAITS_FROM_MAIN: &str = r#"from std.net import NetError

def waits(net: Net, port: int, stdout: Stdout) fails NetError | InvalidValue:
    stdout.print(net.get(f"http://127.0.0.1:{port}/")?.body.decode()?)
    with net.connect("127.0.0.1", port)? as conn:
        conn.write("bytes\n")?
        stdout.print(conn.read(2, timeout=60s)?.decode()?)
    with net.connect("127.0.0.1", port)? as conn:
        conn.write("line\n")?
        stdout.print(conn.read_line(timeout=60s)? else "ended")
    with net.udp()? as udp:
        with net.connect("127.0.0.1", port)? as conn:
            conn.write(f"packet {udp.port}\n")?
            stdout.print(udp.receive(timeout=60s)?.data.decode()?)

def main(net: Net, args: Args, stdout: Stdout):
    port = int.parse(args[0]) except InvalidValue(): 0
    waits(net, port, stdout) except why: stdout.print(why.message())
"#;

/// A program stopped while it waits on the network, as with Ctrl-Z, and then set going, as with
/// `fg`, goes on waiting. Linux breaks off a socket's read that has a timeout then, and each of
/// these failed with `Interrupted system call`.
#[cfg(target_os = "linux")]
#[test]
fn a_program_stopped_and_set_going_goes_on_waiting() -> std::io::Result<()> {
    use std::io::{BufRead as _, Read as _, Write as _};
    let dir = folder("stopped-and-set-going")?;
    let program = dir.join("waits.fen");
    std::fs::write(&program, WAITS_FROM_MAIN)?;
    let executable = dir.join("waits");
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port().to_string();
    let mut running =
        Running(Command::new(&executable).arg(&port).stdout(std::process::Stdio::piped()).spawn()?);
    let send = |signal: &str| -> std::io::Result<()> {
        let sent = Command::new("kill").args([signal, &running.0.id().to_string()]).status()?;
        assert!(sent.success(), "couldn't send {signal}");
        std::thread::sleep(std::time::Duration::from_millis(100));
        Ok(())
    };
    for answer in ["HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nfox", "ow", "den\n", ""] {
        let (stream, _) = listener.accept()?;
        let mut reader = std::io::BufReader::new(stream);
        let mut asked = String::new();
        reader.read_line(&mut asked)?;
        // Time for it to be waiting. Too little would only make the test see less.
        std::thread::sleep(std::time::Duration::from_millis(100));
        send("-STOP")?;
        send("-CONT")?;
        if let Some(to) = asked.trim().strip_prefix("packet ") {
            let to: u16 = to.parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
            let _ = std::net::UdpSocket::bind(("127.0.0.1", 0))?.send_to(b"owl", ("127.0.0.1", to))?;
        }
        reader.get_mut().write_all(answer.as_bytes())?;
    }
    let mut printed = String::new();
    running.0.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?.read_to_string(&mut printed)?;
    assert_eq!(printed, "fox\now\nden\nowl\n");
    assert_eq!(running.0.wait()?.code(), Some(0));
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
