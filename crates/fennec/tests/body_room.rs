//! Every server's request bodies together have 256 MiB of room, so many clients each sending a big
//! body at once can't take the program's memory (runtime exhaustion audit, 2026-11-20). The room
//! counts what clients have sent, 64 KiB at a time, not what their heads say is coming (HTTP audit,
//! 2026-11-29): before, a head naming a 10 MiB body took 10 MiB of it before a byte came, so 26
//! heads, about 1,600 bytes, had every other body answered 503 for as long as the server's
//! `timeout`.

use std::io::{ErrorKind, Read as _, Write as _};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::executables::{FENNEC_DEADLINE, Running, WALL_DEADLINE, Within as _};
use crate::llvm::ready;

/// The most a body may be, `MOST_BODY` in `std.net`.
const MOST_BODY: usize = 10_485_760;

/// What a server says to a body there's no room for.
const BUSY: &str = "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 67\r\nconnection: close\r\n\r\n\
                    the server is reading as many bodies as it holds at once: try again";

/// What the server says to a 3-byte body.
const GOT_3: &str = "HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\ngot 3";

/// A server answering each request with its body's length, built natively into a folder of its
/// own, and the folder.
fn serve(name: &str) -> std::io::Result<(Running, u16, fennec_temp::Temp)> {
    let source = r#"from std.net import Request, Response

def respond(request: Request) -> Response:
    return Response(status=200, body=f"got {len(request.body)}".encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=20s)
"#;
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-body-room-{}-{name}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let program = dir.join("serve.fen");
    std::fs::write(&program, source)?;
    let executable: PathBuf = dir.join("serve");
    let built = crate::executables::fennec_command()
        .args(["build", "--llvm", &program.to_string_lossy(), "-o", &executable.to_string_lossy()])
        .env("FENNEC_HOME", Path::new(&*dir))
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(Command::new(&executable).stdout(Stdio::piped()).spawn()?);
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| ErrorKind::InvalidData)?;
    Ok((server, port, dir))
}

fn connect(port: u16) -> std::io::Result<TcpStream> {
    let stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(WALL_DEADLINE))?;
    Ok(stream)
}

/// A request with a 3-byte body, and what the server says to it.
fn small(port: u16) -> std::io::Result<String> {
    let mut stream = connect(port)?;
    stream.write_all(b"POST /up HTTP/1.1\r\nContent-Length: 3\r\nconnection: close\r\n\r\nabc")?;
    let mut heard = Vec::new();
    let _ = stream.read_to_end(&mut heard);
    Ok(String::from_utf8_lossy(&heard).into_owned())
}

/// Everything each of `streams` has said within `wait`, read without waiting on any one.
fn said_within(streams: &mut [TcpStream], wait: Duration) -> std::io::Result<Vec<String>> {
    let mut said = vec![String::new(); streams.len()];
    for stream in streams.iter() {
        stream.set_read_timeout(Some(Duration::from_millis(50)))?;
    }
    let until = Instant::now() + wait;
    while Instant::now() < until {
        for (stream, said) in streams.iter_mut().zip(said.iter_mut()) {
            let mut heard = [0_u8; 512];
            match stream.read(&mut heard) {
                Ok(read) => said.push_str(&String::from_utf8_lossy(heard.get(..read).unwrap_or_default())),
                Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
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

/// Twenty-six clients each send only a head, 25 naming the biggest body there may be and one
/// 6 MiB, 256 MiB in all, and a request with a body is still answered: before, those heads had
/// every body answered 503. Then thirty clients each send all but the last byte of a body that big:
/// some are answered 503, and the rest wait, so the room still holds now that it counts bytes sent.
/// Once they've closed, the room's all back, and a request is answered.
#[test]
fn heads_naming_big_bodies_take_no_room_and_bodies_sent_do() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (server, port, dir) = serve("heads")?;
    let mut heads = Vec::new();
    for head in 0..26 {
        let mut stream = connect(port)?;
        let length = if head < 25 { MOST_BODY } else { 6_291_456 };
        stream.write_all(format!("POST /up HTTP/1.1\r\nContent-Length: {length}\r\n\r\n").as_bytes())?;
        heads.push(stream);
    }
    std::thread::sleep(Duration::from_millis(300));
    let beside_heads = small(port)?;
    drop(heads);
    // Each sends all of the biggest body there may be but its last byte, one after another.
    let rest = vec![b'x'; MOST_BODY - 1];
    let mut started = Vec::new();
    for _ in 0..30 {
        let mut stream = connect(port)?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        let head = format!("POST /up HTTP/1.1\r\nContent-Length: {MOST_BODY}\r\n\r\n");
        // One that's refused may be closed before it's sent it all.
        let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&rest));
        started.push(stream);
    }
    // Those refused have been answered by now; the rest wait for their last bytes.
    let said = said_within(&mut started, Duration::from_secs(3))?;
    let refused: Vec<&String> = said.iter().filter(|said| !said.is_empty()).collect();
    drop(started);
    // The room's back once they've gone.
    std::thread::sleep(Duration::from_millis(500));
    let after = small(port)?;
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(beside_heads, GOT_3);
    // At most 25 of the biggest fit, and those sent one after another fill it nearly in turn.
    assert!((5..=10).contains(&refused.len()), "{refused:?}");
    assert!(refused.iter().all(|said| said.as_str() == BUSY), "{refused:?}");
    assert_eq!(after, GOT_3);
    Ok(())
}

/// The server's resident memory, in KiB, as `ps` reads it.
#[cfg(unix)]
fn resident_kib(pid: u32) -> std::io::Result<u64> {
    let ps = Command::new("ps").args(["-o", "rss=", "-p", &pid.to_string()]).output()?;
    String::from_utf8_lossy(&ps.stdout).trim().parse().map_err(|_| ErrorKind::InvalidData.into())
}

/// Sixty-four clients at once each name the biggest body there may be, 640 MiB in all, send
/// 256 KiB of it and stall. None is refused, since together they've sent 16 MiB, and a request
/// beside them is answered. The server grows by under 128 MiB, a fifth of what they named, so it
/// never makes room for what a head names. Before, 39 of them were answered 503. Then a client
/// that names a big body, sends a little and stops sending is told its body ended early.
#[cfg(unix)]
#[test]
fn many_stalled_bodies_hold_what_they_sent_not_what_they_named() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (server, port, dir) = serve("stalled")?;
    let pid = server.0.id();
    // Settled after its first request.
    let first = small(port)?;
    let before = resident_kib(pid)?;
    let sent = vec![b'x'; 256 * 1024];
    let mut stalled = Vec::new();
    for _ in 0..64 {
        let mut stream = connect(port)?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        stream.write_all(format!("POST /up HTTP/1.1\r\nContent-Length: {MOST_BODY}\r\n\r\n").as_bytes())?;
        stream.write_all(&sent)?;
        stalled.push(stream);
    }
    let said = said_within(&mut stalled, Duration::from_secs(2))?;
    let beside = small(port)?;
    let during = resident_kib(pid)?;
    drop(stalled);
    // A body that stops short.
    let mut short = connect(port)?;
    short.write_all(format!("POST /up HTTP/1.1\r\nContent-Length: {MOST_BODY}\r\n\r\nabc").as_bytes())?;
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
