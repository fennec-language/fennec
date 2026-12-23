//! The `http-server` target: `std.net`'s HTTP server, built natively, sent any bytes on one
//! connection. A server answering with what it was asked, as JSON, runs for each input; the input
//! is sent and the connection's sending side closed, and everything the server says is read.
//!
//! A reader here takes the same bytes apart as HTTP/1.1 says (RFC 9112), with the limits
//! `std.net` gives, and says what each request should get: what it asked for, echoed, or the
//! status that refuses it, after which the server closes. What it can't be sure of, like where a
//! limit's edge falls, or text that isn't UTF-8, it passes over. The server must never crash, get
//! stuck or hold far more memory than it was sent.
//!
//! The `http-client` target is the other way round: `std.net`'s client asks a server here, which
//! answers with the input. What it reads is held to what a reader here makes of the same bytes as
//! a response, where that's certain: its status and body, or failing.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use crate::json_rules::{Json, parse};

/// An echo server's program, which waits `$timeout` for each request.
macro_rules! echo_server {
    ($timeout:literal) => {
        concat!(
            "\
from std import json
from std.net import Request, Response

struct Echo:
    method: str
    path: str
    query: dict[str, str]
    headers: dict[str, str]
    body: list[int]

def respond(request: Request) -> Response:
    echo = Echo(
        method=request.method,
        path=request.path,
        query=request.query,
        headers=request.headers,
        body=[b for b in request.body],
    )
    return Response(status=200, body=json.dumps(echo).encode())

def main(net: Net, stdout: Stdout):
    with net.listen(0)? as server:
        stdout.print(server.port)
        server.serve(respond, timeout=",
            $timeout,
            ")
"
        )
    };
}

/// The server, which answers each request with what it was asked.
pub(crate) const SERVER: &str = echo_server!("5s");

/// The server the `http-sessions` target runs: the same, waiting less for a request, so a client
/// that goes quiet is let go sooner.
pub(crate) const SESSIONS_SERVER: &str = echo_server!("2s");

/// The client, which asks the server on the port it's given and says what it got.
pub(crate) const CLIENT: &str = "\
from std import json

def main(net: Net, args: Args, stdout: Stdout):
    response = net.get(f\"http://127.0.0.1:{args[0]}/\", timeout=5s) except why:
        stdout.print(\"err\", why)
        return
    stdout.print(\"ok\", response.status, json.dumps([b for b in response.body]))
";

/// The most a request's headers may hold, in lines and in bytes, and the most its body may be,
/// as `std.net` has them.
const MOST_HEADERS: usize = 100;
const MOST_HEADER_BYTES: usize = 16384;
const MOST_BODY: usize = 10_485_760;
/// The most blank lines `std.net` passes over before a request line.
const MOST_BLANK_LINES: usize = 8;

/// Whether the line from `at` is past its room, `room` bytes and two for its ending, as the server
/// reads each line of a head with what's left of the head's room (#2836), and each line framing a
/// chunked body with its own most: `Some` when it's refused, however it ends, before the input's end
/// too. `None` for a line within its room.
///
/// The server's line reader refuses a line once it holds more than the room with no `\n` in it, and
/// one whose `\n` came with the read that took it past the room, so a line's end, or the input's,
/// doesn't decide: a line holding more than the room, its ending included, is refused.
fn past_room(input: &[u8], at: usize, room: usize) -> Option<()> {
    let rest = input.get(at..)?;
    // What the reader holds of the line by its end: up to its `\n`, or all that's left.
    let held = rest.iter().position(|byte| *byte == b'\n').map_or(rest.len(), |end| end + 1);
    (held > room.saturating_add(2)).then_some(())
}

/// What a request line, or a blank line before it, from `at` gets when it's past a whole head's
/// room: a 414.
fn long_first(input: &[u8], at: usize) -> Option<Result<(Wanted, bool), Stop>> {
    past_room(input, at, MOST_HEADER_BYTES).map(|()| Ok((Wanted::Refused(414), false)))
}

/// How long the server may take to answer and close.
const ANSWERED_WITHIN: Duration = Duration::from_secs(10);

/// What a request should get.
#[derive(Debug)]
enum Wanted {
    /// Its parts, echoed: the method, the path and query as read, the headers and the body.
    Echoed {
        method: String,
        path: String,
        query: Vec<(String, String)>,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    /// No body, since it's a `HEAD`.
    Head,
    /// Refused with this status, and the connection closed.
    Refused(u16),
}

/// Why the reader here stops.
enum Stop {
    /// The input's done, or asked the server to close: nothing more is answered.
    End,
    /// What comes next isn't promised anything.
    Unpromised,
}

std::thread_local! {
    /// Whether the model is saying what the server answers before the input's end, as it waits for
    /// more: what's left at the end then ends no line and cuts no body short (`answers_before_end`).
    static WAITS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the model is saying what comes before the input's end.
fn waits() -> bool {
    WAITS.get()
}

/// A line of `input` from `at`, without its ending, and where the next starts, as the server's
/// connection reads lines: up to a `\n`, or what's left at the end, with a `\r` at its end taken off.
/// Before the end, what's left isn't a line yet.
fn line(input: &[u8], at: usize) -> Option<(&[u8], usize)> {
    let rest = input.get(at..)?;
    if rest.is_empty() {
        return None;
    }
    match rest.iter().position(|byte| *byte == b'\n') {
        Some(end) => {
            let line = rest.get(..end)?;
            Some((line.strip_suffix(b"\r").unwrap_or(line), at + end + 1))
        }
        None if waits() => None,
        None => Some((rest.strip_suffix(b"\r").unwrap_or(rest), input.len())),
    }
}

/// A line of a request, as `line` gives it, or `Err` for one ended by a bare `\n`, which the
/// server refuses with a 400: only `\r\n` ends a line of a request, or the end of what was sent.
fn request_line(input: &[u8], at: usize) -> Option<Result<(&[u8], usize), ()>> {
    let (found, next) = line(input, at)?;
    let before = |back: usize| next.checked_sub(back).and_then(|at| input.get(at)).copied();
    // The `\r` has to be in the line, not the last byte of a body before it.
    let bare = before(1) == Some(b'\n') && (next < at + 2 || before(2) != Some(b'\r'));
    Some(if bare { Err(()) } else { Ok((found, next)) })
}

/// Whether text is what HTTP calls a token.
fn is_token(text: &[u8]) -> bool {
    !text.is_empty()
        && text.iter().all(|byte| byte.is_ascii_alphanumeric() || b"-_.!#$%&'*+^`|~".contains(byte))
}

fn has_control(text: &[u8], tab: bool) -> bool {
    text.iter().any(|byte| (*byte < 32 && !(tab && *byte == b'\t')) || *byte == 127)
}

/// `text` with `%` and two hex digits read as the byte they write, and `+` as a space when `plus`
/// says so, as `std.url` reads them: when the bytes read aren't UTF-8, the text as it was.
fn decoded(text: &str, plus: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        let hex = |at: usize| bytes.get(at).and_then(|byte| char::from(*byte).to_digit(16));
        if *byte == b'+' && plus {
            out.push(b' ');
            at += 1;
        } else if let (b'%', Some(high), Some(low)) = (*byte, hex(at + 1), hex(at + 2)) {
            out.push(u8::try_from(high * 16 + low).unwrap_or_default());
            at += 3;
        } else {
            out.push(*byte);
            at += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// A query's pairs as `std.url`'s `decode_query` reads them, a name given twice keeping its first.
fn query(text: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for pair in text.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let (name, value) = (decoded(name, true), decoded(value, true));
        if !found.iter().any(|(seen, _)| *seen == name) {
            found.push((name, value));
        }
    }
    found
}

/// What each request in `input` should get, in order, and whether more could follow.
fn wanted(input: &[u8]) -> (Vec<Wanted>, Stop) {
    let mut answers = Vec::new();
    let mut at = 0;
    loop {
        match request(input, &mut at) {
            Ok((answer, keep)) => {
                let refused = matches!(answer, Wanted::Refused(_));
                answers.push(answer);
                if refused || !keep {
                    return (answers, Stop::End);
                }
            }
            Err(stop) => return (answers, stop),
        }
    }
}

/// The headers a request may send once, as `std.net`'s `SINGLE_HEADERS` has them: a second is a 400.
const SINGLE_HEADERS: [&str; 18] = [
    "authorization",
    "content-length",
    "content-location",
    "content-range",
    "content-type",
    "date",
    "from",
    "host",
    "if-modified-since",
    "if-range",
    "if-unmodified-since",
    "max-forwards",
    "origin",
    "proxy-authorization",
    "range",
    "referer",
    "transfer-encoding",
    "user-agent",
];

/// The next request from `at`, and whether the connection's kept open after it.
fn request(input: &[u8], at: &mut usize) -> Result<(Wanted, bool), Stop> {
    let refused = |status| Ok((Wanted::Refused(status), false));
    if let Some(long) = long_first(input, *at) {
        return long;
    }
    let Ok((first, next)) = request_line(input, *at).ok_or(Stop::End)? else { return refused(400) };
    *at = next;
    // A few blank lines before a request line are passed over, as HTTP/1.1 says.
    let mut first = first;
    let mut blank = 0;
    while first.is_empty() && blank < MOST_BLANK_LINES {
        blank += 1;
        if let Some(long) = long_first(input, *at) {
            return long;
        }
        let Ok((line, next)) = request_line(input, *at).ok_or(Stop::End)? else { return refused(400) };
        (first, *at) = (line, next);
    }
    if first.is_empty() {
        return Err(Stop::End);
    }
    if let Some(early) = head_refusal(input, *at, first) {
        return early;
    }
    let first = std::str::from_utf8(first).map_err(|_| Stop::Unpromised)?;
    let parts: Vec<&str> = first.split(' ').collect();
    let [method, target, version] = parts.as_slice() else { return refused(400) };
    if !["HTTP/1.1", "HTTP/1.0"].contains(version)
        || !is_token(method.as_bytes())
        || target.is_empty()
        || has_control(target.as_bytes(), false)
        || !target.is_ascii()
    {
        return refused(400);
    }
    // A target is a path, `*` for an `OPTIONS` of the server as a whole, or a whole `http` or
    // `https` URL, whose host stands for the `host` header.
    let (target, host) = if target.starts_with('/') || (*target == "*" && *method == "OPTIONS") {
        ((*target).to_owned(), None)
    } else {
        let Some((host, rest)) = whole_target(target) else { return refused(400) };
        (rest, Some(host))
    };
    let mut headers = match headers(input, at, first.len()) {
        Ok(headers) => headers,
        Err(Early::Refused(status)) => return refused(status),
        Err(Early::Stop(stop)) => return Err(stop),
    };
    // Every HTTP/1.1 request names its host, a whole URL's too.
    if *version == "HTTP/1.1" && !headers.iter().any(|(name, _)| name == "host") {
        return refused(400);
    }
    if let Some(host) = host {
        headers.retain(|(name, _)| name != "host");
        headers.push(("host".to_owned(), host));
    }
    let header =
        |wanted: &str| headers.iter().find(|(name, _)| name == wanted).map(|(_, value)| value.as_str());
    let body = match framed_body(input, at, version, header("transfer-encoding"), header("content-length")) {
        Ok(body) => body,
        Err(Early::Refused(status)) => return refused(status),
        Err(Early::Stop(stop)) => return Err(stop),
    };
    // `connection` is a list: `close` anywhere in it closes, and HTTP/1.0 keeps only with
    // `keep-alive`.
    let asked = header("connection").unwrap_or_default().to_lowercase();
    let options: Vec<&str> = asked.split(',').map(str::trim).collect();
    let keep = if asked.is_empty() {
        *version == "HTTP/1.1"
    } else {
        !options.contains(&"close") && (*version == "HTTP/1.1" || options.contains(&"keep-alive"))
    };
    if *method == "HEAD" {
        return Ok((Wanted::Head, keep));
    }
    let (path, query_text) = target.split_once('?').unwrap_or((&target, ""));
    let (path, query) =
        (decoded(path, false), if target.contains('?') { query(query_text) } else { Vec::new() });
    // A NUL decoded into the path or the query is refused.
    if path.contains('\0') || query.iter().any(|(name, value)| name.contains('\0') || value.contains('\0')) {
        return refused(400);
    }
    let answer = Wanted::Echoed { method: (*method).to_owned(), path, query, headers, body };
    Ok((answer, keep))
}

/// A request's body from `at`, framed by its `transfer-encoding`, `coding`, or its
/// `content-length`, `written`, as a request of HTTP `version` may frame it. Both framings, a
/// `transfer-encoding` on HTTP/1.0, or one that doesn't end in `chunked`, is a 400, a coding before
/// `chunked` the server doesn't undo a 501, and `chunked` alone is read.
fn framed_body(
    input: &[u8],
    at: &mut usize,
    version: &str,
    coding: Option<&str>,
    written: Option<&str>,
) -> Result<Vec<u8>, Early> {
    let refused = |status| Err(Early::Refused(status));
    if let Some(coding) = coding {
        if written.is_some() || version != "HTTP/1.1" {
            return refused(400);
        }
        // `strip` takes off any whitespace, and only spaces and tabs are certain here.
        if coding.split(',').any(|part| part.trim() != part.trim_matches([' ', '\t'])) {
            return Err(Early::Stop(Stop::Unpromised));
        }
        let codings: Vec<String> = coding.split(',').map(|part| part.trim().to_lowercase()).collect();
        if let Some((last, before)) = codings.split_last()
            && codings.len() > 1
        {
            let undone = last == "chunked" && !before.iter().any(|part| part == "chunked");
            return refused(if undone { 501 } else { 400 });
        }
        if codings != ["chunked"] {
            return refused(400);
        }
        return chunked_body(input, at);
    }
    let Some(written) = written else { return Ok(Vec::new()) };
    if written.is_empty() || !written.bytes().all(|byte| byte.is_ascii_digit()) {
        return refused(400);
    }
    let Ok(length) = written.parse::<usize>() else { return refused(400) };
    if length > MOST_BODY {
        return refused(413);
    }
    let Some(taken) = input.get(*at..*at + length) else { return Err(cut_body()) };
    *at += length;
    Ok(taken.to_vec())
}

/// The most bytes a chunk's size line may be, and the most its size lines and trailers may be in all,
/// as `std.net` reads a chunked body: `MOST_CHUNK_LINE` and `MOST_CHUNK_FRAMING`.
const MOST_CHUNK_LINE: usize = 1024;
const MOST_CHUNK_FRAMING: usize = 1 << 20;

/// A body cut short by the input: a 400, and before the end, the server waiting for more.
fn cut_body() -> Early {
    if waits() { Early::Stop(Stop::End) } else { Early::Refused(400) }
}

/// A line of a chunked body from `at`, as the server reads one, with `room` bytes and its ending
/// as the most it may hold: `status` past that, however it ends (`past_room`), a 400 for one ended
/// by a bare `\n`, a body cut short at the end, and nothing promised for text that isn't UTF-8.
fn chunk_line<'a>(input: &'a [u8], at: &mut usize, room: usize, status: u16) -> Result<&'a [u8], Early> {
    if past_room(input, *at, room).is_some() {
        return Err(Early::Refused(status));
    }
    match request_line(input, *at) {
        None => Err(cut_body()),
        Some(Err(())) => Err(Early::Refused(400)),
        Some(Ok((line, next))) => {
            if std::str::from_utf8(line).is_err() {
                return Err(Early::Stop(Stop::Unpromised));
            }
            *at = next;
            Ok(line)
        }
    }
}

/// The size a chunk's line says, as `std.net`'s `chunk_size` reads it: hexadecimal digits before
/// any `;`, with only spaces or tabs between them and it, a size past `MOST_BODY` given as one past.
fn chunk_size(line: &[u8]) -> Option<usize> {
    let (mut size, mut digits) = (0, 0);
    for (place, byte) in line.iter().enumerate() {
        if matches!(byte, b';' | b' ' | b'\t') {
            let rest = line.get(place..).unwrap_or_default();
            let extended = rest.iter().find(|byte| !matches!(byte, b' ' | b'\t')) == Some(&b';');
            return (digits > 0 && extended).then_some(size);
        }
        let digit = usize::try_from(char::from(*byte).to_digit(16)?).ok()?;
        digits += 1;
        size = (size * 16 + digit).min(MOST_BODY + 1);
    }
    (digits > 0).then_some(size)
}

/// A chunked body from `at`, past its trailers, as `std.net`'s `read_chunked` reads it, or what the
/// request gets when it's refused or cut short.
fn chunked_body(input: &[u8], at: &mut usize) -> Result<Vec<u8>, Early> {
    let refused = |status| Err(Early::Refused(status));
    let mut body = Vec::new();
    let mut framing = 0;
    loop {
        let line = chunk_line(input, at, MOST_CHUNK_LINE, 400)?;
        framing += line.len() + 2;
        if line.len() > MOST_CHUNK_LINE || framing > MOST_CHUNK_FRAMING || has_control(line, true) {
            return refused(400);
        }
        let Some(size) = chunk_size(line) else { return refused(400) };
        if size == 0 {
            break;
        }
        if body.len() + size > MOST_BODY {
            return refused(413);
        }
        let Some(data) = input.get(*at..*at + size) else { return Err(cut_body()) };
        body.extend_from_slice(data);
        *at += size;
        // Nothing but its ending may follow a chunk's data.
        if !chunk_line(input, at, 0, 400)?.is_empty() {
            return refused(400);
        }
    }
    loop {
        let line = chunk_line(input, at, MOST_CHUNK_FRAMING.saturating_sub(framing), 431)?;
        if line.is_empty() {
            return Ok(body);
        }
        framing += line.len() + 2;
        if framing > MOST_CHUNK_FRAMING {
            return refused(431);
        }
        // A trailer is taken apart as a header is, and passed over.
        let text = std::str::from_utf8(line).unwrap_or_default();
        let Some((name, value)) = text.split_once(':') else { return refused(400) };
        if !is_token(name.as_bytes()) || has_control(value.as_bytes(), true) {
            return refused(400);
        }
    }
}

/// The host of a whole `http` or `https` URL, in any case, and the rest from the `/` or `?` after
/// it, `/` when there's none: a URL with a user before its host isn't taken.
fn whole_target(target: &str) -> Option<(String, String)> {
    let lower = target.to_ascii_lowercase();
    let start = if lower.starts_with("http://") {
        7
    } else if lower.starts_with("https://") {
        8
    } else {
        return None;
    };
    let after = target.get(start..)?;
    let end = after.find(['/', '?']).unwrap_or(after.len());
    let (host, rest) = after.split_at(end);
    if host.is_empty() || host.contains('@') {
        return None;
    }
    let rest = if rest.starts_with('/') { rest.to_owned() } else { format!("/{rest}") };
    Some((host.to_owned(), rest))
}

/// How reading headers ended early.
enum Early {
    Refused(u16),
    Stop(Stop),
}

/// What a head refused before any of it is taken apart gets: a first line longer than a whole head
/// may be is a 414, and then, as the server reads the whole head in one go, a head that doesn't end
/// or is over its limits. `None` for a head the server takes apart.
fn head_refusal(input: &[u8], at: usize, first: &[u8]) -> Option<Result<(Wanted, bool), Stop>> {
    if first.len() > MOST_HEADER_BYTES {
        return Some(Ok((Wanted::Refused(414), false)));
    }
    match head_fits(input, at, first.len()) {
        Ok(()) => None,
        Err(Early::Refused(status)) => Some(Ok((Wanted::Refused(status), false))),
        Err(Early::Stop(stop)) => Some(Err(stop)),
    }
}

/// What a head with no line from `at` gets: a 400 for one ended by a bare `\n`, or cut short by the
/// end, and before the end, the server waiting for the rest of it.
fn cut_head(input: &[u8], at: usize) -> Early {
    if waits() && request_line(input, at).is_none() { Early::Stop(Stop::End) } else { Early::Refused(400) }
}

/// Whether the header lines from `at` end, with an empty line, within the head's limits, `size`
/// bytes counted from its first line, as the server reads a head in one go before taking any of it
/// apart: a line ended by a bare `\n`, or none ending them, is a 400, and over a limit, or past
/// what's left of the head's room however it ends (`past_room`), a 431.
fn head_fits(input: &[u8], mut at: usize, size: usize) -> Result<(), Early> {
    let (mut size, mut lines) = (size, 0);
    loop {
        // A header line past what's left of the head's room is a 431, however it ends.
        if past_room(input, at, MOST_HEADER_BYTES.saturating_sub(size)).is_some() {
            return Err(Early::Refused(431));
        }
        let Some(Ok((line, next))) = request_line(input, at) else { return Err(cut_head(input, at)) };
        at = next;
        if line.is_empty() {
            return Ok(());
        }
        if std::str::from_utf8(line).is_err() {
            return Err(Early::Stop(Stop::Unpromised));
        }
        size += line.len();
        lines += 1;
        // Near a limit, how it's counted decides, which isn't promised.
        if lines > MOST_HEADERS || size > MOST_HEADER_BYTES {
            return if lines > MOST_HEADERS + 1 || size > MOST_HEADER_BYTES + 4096 {
                Err(Early::Refused(431))
            } else {
                Err(Early::Stop(Stop::Unpromised))
            };
        }
    }
}

/// The headers of a request from `at`, past the empty line that ends them, with `size` bytes
/// counted from its first line.
fn headers(input: &[u8], at: &mut usize, size: usize) -> Result<Vec<(String, String)>, Early> {
    let mut headers: Vec<(String, String)> = Vec::new();
    let (mut size, mut lines) = (size, 0);
    loop {
        let Some(Ok((line, next))) = request_line(input, *at) else { return Err(cut_head(input, *at)) };
        *at = next;
        if line.is_empty() {
            break;
        }
        let line = std::str::from_utf8(line).map_err(|_| Early::Stop(Stop::Unpromised))?;
        size += line.len();
        lines += 1;
        // Near a limit, how it's counted decides, which isn't promised.
        if lines > MOST_HEADERS || size > MOST_HEADER_BYTES {
            return if lines > MOST_HEADERS + 1 || size > MOST_HEADER_BYTES + 4096 {
                Err(Early::Refused(431))
            } else {
                Err(Early::Stop(Stop::Unpromised))
            };
        }
        let bytes = line.as_bytes();
        if matches!(bytes.first(), Some(b' ' | b'\t')) || has_control(bytes, true) {
            return Err(Early::Refused(400));
        }
        let Some((name, value)) = line.split_once(':') else { return Err(Early::Refused(400)) };
        if !is_token(name.as_bytes()) {
            return Err(Early::Refused(400));
        }
        let name = name.to_ascii_lowercase();
        // `strip` takes off any whitespace, and only spaces and tabs are certain here.
        let trimmed = value.trim_matches([' ', '\t']);
        if trimmed.trim() != trimmed {
            return Err(Early::Stop(Stop::Unpromised));
        }
        // A header sent twice is refused when HTTP has it as a single value, and otherwise has its
        // values joined, `cookie`'s with `; `.
        if let Some((_, seen)) = headers.iter_mut().find(|(seen, _)| *seen == name) {
            if SINGLE_HEADERS.contains(&name.as_str()) {
                return Err(Early::Refused(400));
            }
            seen.push_str(if name == "cookie" { "; " } else { ", " });
            seen.push_str(trimmed);
        } else {
            headers.push((name, trimmed.to_owned()));
        }
    }
    Ok(headers)
}

/// One response the server wrote: its status and its body.
struct Heard {
    status: u16,
    body: Vec<u8>,
}

/// The responses in what the server said, in order, up to `most`, or what's wrong with them.
fn heard(said: &[u8], heads: &[bool], most: usize) -> Result<Vec<Heard>, String> {
    let mut responses = Vec::new();
    let mut at = 0;
    while at < said.len() && responses.len() < most {
        let (status_line, mut next) = line(said, at).ok_or("a response ended early")?;
        let status_line = String::from_utf8_lossy(status_line);
        let status = status_line
            .strip_prefix("HTTP/1.1 ")
            .and_then(|rest| rest.get(..3))
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| format!("a response starts {status_line:?}"))?;
        let mut length = 0;
        loop {
            let (header, after) = line(said, next).ok_or("a response's headers didn't end")?;
            next = after;
            if header.is_empty() {
                break;
            }
            let header = String::from_utf8_lossy(header).to_lowercase();
            if let Some(written) = header.strip_prefix("content-length: ") {
                length = written.parse().map_err(|_| format!("a response's length is {written:?}"))?;
            }
        }
        // A `HEAD`'s answer says how long the body would be and doesn't send it.
        if heads.get(responses.len()).copied().unwrap_or(false) {
            length = 0;
        }
        let Some(body) = said.get(next..next + length) else {
            return Err("a response's body was cut short".to_owned());
        };
        let body = body.to_vec();
        at = next + length;
        responses.push(Heard { status, body });
    }
    Ok(responses)
}

/// Which of the answers the server gives `input` before its end are to a `HEAD`, one for each, for
/// a client to tell when it's heard them all without closing its side first.
pub(crate) fn answers_before_end(input: &[u8]) -> Vec<bool> {
    WAITS.set(true);
    let (wanted, _) = wanted(input);
    WAITS.set(false);
    wanted.iter().map(|wanted| matches!(wanted, Wanted::Head)).collect()
}

/// `judged`, for a client that heard only what comes before the input's end, as one that resets
/// its connection does: the answers the server gives while it waits for more.
pub(crate) fn judged_before_end(input: &[u8], said: &[u8]) -> Result<(), String> {
    WAITS.set(true);
    let judged = judged(input, said, false);
    WAITS.set(false);
    judged
}

/// Whether `said` holds every answer `heads` says is coming, each whole.
pub(crate) fn heard_whole(said: &[u8], heads: &[bool]) -> bool {
    heard(said, heads, heads.len()).is_ok_and(|heard| heard.len() == heads.len())
}

/// Whether an echo the server gave is what was wanted.
fn echoes(echo: &Json, wanted: &Wanted) -> bool {
    let Wanted::Echoed { method, path, query, headers, body } = wanted else { return false };
    let Json::Object(fields) = echo else { return false };
    let field = |name: &str| fields.iter().find(|(key, _)| key == name).map(|(_, value)| value);
    let text = |value: &str| Json::Text(value.to_owned());
    let pairs = |pairs: &[(String, String)]| {
        let mut sorted: Vec<(String, Json)> =
            pairs.iter().map(|(name, value)| (name.clone(), text(value))).collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        sorted
    };
    let sorted = |value: Option<&Json>| match value {
        Some(Json::Object(pairs)) => {
            let mut pairs = pairs.clone();
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            Some(pairs)
        }
        _ => None,
    };
    let bytes: Vec<Json> = body.iter().map(|byte| Json::Number(byte.to_string())).collect();
    field("method") == Some(&text(method))
        && field("path") == Some(&text(path))
        && sorted(field("query")) == Some(pairs(query))
        && sorted(field("headers")) == Some(pairs(headers))
        && field("body") == Some(&Json::Array(bytes))
}

/// A server started for one input, stopped when it's dropped.
pub(crate) struct Server(pub(crate) Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A server started from `executable`, with `threads` workers where it's given, and the port it
/// listens on.
pub(crate) fn started(executable: &std::path::Path, threads: Option<usize>) -> Result<(Server, u16), String> {
    let mut command = Command::new(executable);
    if let Some(threads) = threads {
        command.env("FENNEC_THREADS", threads.to_string());
    }
    let mut server = Server(
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("couldn't start the server: {err}"))?,
    );
    let mut first = String::new();
    if let Some(out) = server.0.stdout.take() {
        BufReader::new(out).read_line(&mut first).map_err(|err| err.to_string())?;
    }
    let port: u16 = first.trim().parse().map_err(|_| format!("the server said {first:?}, not its port"))?;
    Ok((server, port))
}

/// The target: what the server says to the input, against what HTTP/1.1 says it should.
pub(crate) fn http_server(input: &[u8]) -> Result<(), String> {
    let Some(executable) = crate::llvm::built_reader("http-server")? else { return Ok(()) };
    let (mut server, port) = started(&executable, None)?;
    let mut stream =
        TcpStream::connect(("127.0.0.1", port)).map_err(|err| format!("couldn't connect: {err}"))?;
    stream.set_read_timeout(Some(ANSWERED_WITHIN)).map_err(|err| err.to_string())?;
    // The server may close before it's read everything, which isn't wrong.
    let _ = stream.write_all(input);
    let _ = stream.shutdown(Shutdown::Write);
    let mut said = Vec::new();
    if let Err(err) = stream.read_to_end(&mut said)
        && matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
    {
        return Err(format!("the server neither answered nor closed within {ANSWERED_WITHIN:?}"));
    }
    if let Ok(Some(status)) = server.0.try_wait() {
        return Err(format!("the server stopped ({status}) on {input:?}"));
    }
    if crate::supervise::kilobytes(server.0.id()).is_some_and(|held| held > 512 * 1024) {
        return Err(format!("the server holds more than 512 MB after {} bytes", input.len()));
    }
    judged(input, &said, false)
}

/// Whether what the server said on a connection, `said`, is what HTTP/1.1 says `input` should
/// get. With `cut`, the client stopped without closing, so the server let it go when its wait for
/// a request ran out: the last request, which the end of `input` may have cut short, may get no
/// answer at all, where a close would have had it refused.
pub(crate) fn judged(input: &[u8], said: &[u8], cut: bool) -> Result<(), String> {
    let (wanted, stop) = wanted(input);
    let heads: Vec<bool> = wanted.iter().map(|wanted| matches!(wanted, Wanted::Head)).collect();
    // Past what's unpromised, which may be a `HEAD`, a response's length can't be known.
    let most = if matches!(stop, Stop::Unpromised) { wanted.len() } else { usize::MAX };
    let responses = heard(said, &heads, most)
        .map_err(|wrong| format!("{wrong} in {:?}", String::from_utf8_lossy(said)))?;
    let shown =
        || format!("asked {:?}, it said {:?}", String::from_utf8_lossy(input), String::from_utf8_lossy(said));
    for (wanted, response) in wanted.iter().zip(&responses) {
        let right = match wanted {
            Wanted::Refused(status) => response.status == *status,
            Wanted::Head => response.status == 200,
            Wanted::Echoed { .. } => {
                response.status == 200
                    && parse(&String::from_utf8_lossy(&response.body)).is_ok_and(|echo| echoes(&echo, wanted))
            }
        };
        if !right {
            return Err(format!("wanted {wanted:?}: {}", shown()));
        }
    }
    let complete = match stop {
        Stop::End if cut => responses.len() + 1 >= wanted.len() && responses.len() <= wanted.len(),
        Stop::End => responses.len() == wanted.len(),
        Stop::Unpromised => responses.len() >= wanted.len() || cut && responses.len() + 1 == wanted.len(),
    };
    if !complete {
        return Err(format!("wanted {} answers, got {}: {}", wanted.len(), responses.len(), shown()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        Answer, MOST_CHUNK_FRAMING, MOST_HEADER_BYTES, Stop, Wanted, answer, answers_before_end, wanted,
    };

    /// The client target's server takes a connection the client made, even once the client has
    /// ended, and gives up once a client that never connected has ended, rather than waiting for
    /// good.
    #[test]
    fn the_client_targets_server_waits_only_while_the_client_runs() {
        let ran = std::sync::atomic::AtomicBool::new(true);
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        assert!(super::accepted_before(&listener, &ran).unwrap().is_none());
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let _client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        assert!(super::accepted_before(&listener, &ran).unwrap().is_some());
    }

    /// Before the input's end, the server answers only what's whole: a request cut short anywhere
    /// is waited on, not refused, and a bare `\n` is refused at once, as it is with the end.
    #[test]
    fn what_comes_before_the_end_is_what_is_whole() {
        let ok = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
        assert_eq!(answers_before_end(ok), [false]);
        assert_eq!(answers_before_end(b"GET"), Vec::<bool>::new());
        assert_eq!(wanted(b"GET").0.len(), 1);
        assert_eq!(answers_before_end(b"GET / HTTP/1.1\r\nHost: h"), Vec::<bool>::new());
        assert_eq!(
            answers_before_end(b"POST / HTTP/1.1\r\nhost: h\r\nContent-Length: 5\r\n\r\nab"),
            Vec::<bool>::new()
        );
        assert_eq!(
            answers_before_end(&[ok.as_slice(), b"HEAD / HTTP/1.1\r\nhost: h\r\n\r\nGET / HT"].concat()),
            [false, true]
        );
        assert_eq!(answers_before_end(b"GET / HTTP/1.1\nHost: h\r\n\r\n"), [false]);
        // What's before the end is the start of what the end brings.
        for input in [
            ok.as_slice(),
            b"GET",
            b"GET / HTTP/1.1\r\nHost: h",
            b"GET / HTTP/1.1\r\nhost: h\r\n\r\nPOST / HTTP/1.1\r\nhost: h\r\n",
        ] {
            let all: Vec<bool> =
                wanted(input).0.iter().map(|wanted| matches!(wanted, Wanted::Head)).collect();
            assert!(all.starts_with(&answers_before_end(input)), "{input:?}");
        }
    }

    /// A line of a head past what's left of the head's room is refused however it ends, as the
    /// server's line reader gives up on it before its end since #2836, and refuses one past it whose
    /// end it did see: a 414 for a request line and a 431 for a header, before the input's end too.
    /// The nightly fuzzing run found the first and the last from 2026-12-01 on, kept in
    /// `found/http-server`.
    #[test]
    fn a_line_past_the_heads_room_is_refused_however_it_ends() {
        let refused = |input: &[u8]| match wanted(input).0.as_slice() {
            [Wanted::Refused(status)] => Some(*status),
            _ => None,
        };
        for past in [3, 100, 20_000] {
            let bare_first = format!("{}\n\n", "G".repeat(MOST_HEADER_BYTES + past));
            assert_eq!(refused(bare_first.as_bytes()), Some(414), "{past}");
            let bare_header =
                format!("GET / HTTP/1.1\r\nhost: h\r\nx-a: {}\n\r\n", "b".repeat(MOST_HEADER_BYTES + past));
            assert_eq!(refused(bare_header.as_bytes()), Some(431), "{past}");
        }
        // Before the input's end, a line that hasn't ended is refused once it's past the room.
        let unended_first = "a".repeat(MOST_HEADER_BYTES + 10);
        assert_eq!(answers_before_end(unended_first.as_bytes()), [false]);
        let unended_header = format!(
            "GET / HTTP/1.1\r\nHost: x\r\n\r\nPOST /echo HTTP/1.1\r\nhost: h\r\nContent{}",
            "9".repeat(MOST_HEADER_BYTES)
        );
        assert_eq!(answers_before_end(unended_header.as_bytes()), [false, false]);
    }

    /// Each line framing a chunked body is refused once it's past what it may hold, however it ends
    /// and before the input's end too, as `std.net` reads it with that as `max_line=` (reviewer
    /// round 3, item 7): a size line past 1,024 bytes a 400, more than its ending after a chunk's
    /// data a 400, and a trailer past what's left of the framing's 1 MiB a 431.
    #[test]
    fn a_chunked_bodys_framing_line_is_refused_once_its_past_its_most() {
        let head = "POST / HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: chunked\r\n\r\n";
        let refused = |input: &[u8]| match wanted(input).0.as_slice() {
            [Wanted::Refused(status)] => Some(*status),
            _ => None,
        };
        let long_size = format!("{head}{}", "f".repeat(1030));
        let long_ending = format!("{head}1\r\nxyz\r\n0\r\n\r\n");
        let long_trailer = format!("{head}0\r\nx-a: {}", "b".repeat(MOST_CHUNK_FRAMING));
        for (sent, status) in [(&long_size, 400), (&long_ending, 400), (&long_trailer, 431)] {
            let shown = sent.get(..head.len() + 8).unwrap_or(sent);
            assert_eq!(refused(sent.as_bytes()), Some(status), "{shown}");
            assert_eq!(answers_before_end(sent.as_bytes()), [false], "{shown}");
        }
        // Within its most, a size line that hasn't ended is waited on.
        let short_size = format!("{head}{}", "f".repeat(1020));
        assert_eq!(answers_before_end(short_size.as_bytes()), Vec::<bool>::new());
    }

    #[test]
    fn a_status_is_read_only_from_a_status_line() {
        let read = |line: &str| answer(format!("{line}\r\n\r\n").as_bytes()).unwrap_or_else(|stop| stop);
        assert_eq!(read("HTTP/1.1 404 Not Found"), Answer::Read(404, Vec::new()));
        assert_eq!(read("HTTP/1.0 200"), Answer::Read(200, Vec::new()));
        // Whitespace other than one space between its parts is read either way.
        assert_eq!(read("HTTP/1.1\t200 OK"), Answer::Unpromised);
        assert_eq!(read("HTTP/1.1  200 OK"), Answer::Unpromised);
        for line in [
            "HTTP/1.\t1 200",
            "HTTP/1.1 0200 OK",
            "HTTP/1.1 999 Odd",
            "HTTP/1.1 20 OK",
            "HTTP/2 200",
            "HTTP/1.1x 200",
            "ICY 200 OK",
        ] {
            assert_eq!(read(line), Answer::Fails, "{line:?}");
        }
    }

    #[test]
    fn the_reader_here_takes_requests_apart_as_http_says() {
        let (answers, stop) = wanted(b"GET /a%20b?x=1+2&x=3 HTTP/1.1\r\nHost: h\r\nX-Y:  z \r\n\r\nPOST / HTTP/1.0\r\nContent-Length: 2\r\n\r\nhiGET");
        assert!(matches!(stop, Stop::End));
        let [Wanted::Echoed { path, query, headers, .. }, Wanted::Echoed { body, .. }] = answers.as_slice()
        else {
            assert_eq!(answers.len(), 2, "{answers:?}");
            return;
        };
        assert_eq!(path, "/a b");
        assert_eq!(query, &[("x".to_owned(), "1 2".to_owned())]);
        assert_eq!(headers, &[("host".to_owned(), "h".to_owned()), ("x-y".to_owned(), "z".to_owned())]);
        assert_eq!(body, b"hi");
        // A whole URL's host stands for the `host` header, and its path is the path.
        let (answers, _) = wanted(
            b"GET HTTP://h:8/a?b=c HTTP/1.1\r\nHost: other\r\n\r\nGET http://h HTTP/1.1\r\nhost: h\r\n\r\n",
        );
        let [Wanted::Echoed { path, query, headers, .. }, Wanted::Echoed { path: bare, .. }] =
            answers.as_slice()
        else {
            assert_eq!(answers.len(), 2, "{answers:?}");
            return;
        };
        assert_eq!((path.as_str(), bare.as_str()), ("/a", "/"));
        assert_eq!(query, &[("b".to_owned(), "c".to_owned())]);
        assert_eq!(headers, &[("host".to_owned(), "h:8".to_owned())]);
        // A header sent twice has its values joined, `cookie`'s with `; `, and `connection` is a
        // list, so `keep-alive, close` closes and nothing after it is answered.
        let (answers, _) = wanted(
            b"GET / HTTP/1.1\r\nhost: h\r\nX-A: 1\r\nCookie: a=1\r\nX-A: 2\r\nCookie: b=2\r\n\
              Connection: keep-alive, close\r\n\r\nGET /next HTTP/1.1\r\nhost: h\r\n\r\n",
        );
        let [Wanted::Echoed { headers, .. }] = answers.as_slice() else {
            assert_eq!(answers.len(), 1, "{answers:?}");
            return;
        };
        let joined =
            |name: &str| headers.iter().find(|(seen, _)| seen == name).map(|(_, value)| value.as_str());
        assert_eq!((joined("x-a"), joined("cookie")), (Some("1, 2"), Some("a=1; b=2")));
        // An HTTP/1.0 request is kept only with `keep-alive`.
        let (answers, _) =
            wanted(b"GET /a HTTP/1.0\r\nConnection: Keep-Alive\r\n\r\nGET /b HTTP/1.0\r\n\r\nGET /c HTTP/1.0\r\n\r\n");
        assert_eq!(answers.len(), 2, "{answers:?}");
        // A first line longer than a whole head may be, and one of a mebibyte, more than the
        // runtime reads into any line, whatever ends it.
        let long_target = format!("GET /{} HTTP/1.1\r\nhost: h\r\n\r\n", "a".repeat(MOST_HEADER_BYTES));
        let long_line = format!("{}\n", "G".repeat((1 << 20) + 3));
        for (asked, status) in [
            (&b"GET / HTTP/1.1\r\nhost: h\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\nx"[..], 400),
            (b"GET / HTTP/1.1\r\nhost: h\r\nAuthorization: a\r\nauthorization: b\r\n\r\n", 400),
            (b"GET / HTTP/1.1\r\nHost: a\r\nHost: a\r\n\r\n", 400),
            (b"GET / HTTP/1.1\r\nX-A: 1\r\n\r\n", 400),
            (b"GET http://h/ HTTP/1.1\r\n\r\n", 400),
            (b"GET / HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: chunked\r\n\r\n", 400),
            (b"GET / HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: gzip, chunked\r\n\r\n0\r\n\r\n", 501),
            (b"GET / HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: chunked, gzip\r\n\r\n0\r\n\r\n", 400),
            (b"GET / HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n", 400),
            (b"GET / HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffffff\r\nab", 413),
            (b"GET / HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabcd\r\n0\r\n\r\n", 400),
            (b"GET / HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: chunked\r\n\r\n3 x\r\nabc\r\n0\r\n\r\n", 400),
            (b"GET / HTTP/1.1\r\nhost: h\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nno colon\r\n\r\n", 400),
            (b"GET / HTTP/1.1\r\nhost: h\r\n folded\r\n\r\n", 400),
            (b"GET  / HTTP/1.1\r\nhost: h\r\n\r\n", 400),
            (b"GET / HTTP/1.1\r\nHost : h\r\n\r\n", 400),
            (b"GET / HTTP/1.1\r\nhost: h\r\nContent-Length: +1\r\n\r\nx", 400),
            (b"GET / HTTP/1.1\nHost: a\r\n\r\n", 400),
            (b"\nGET / HTTP/1.1\r\nhost: h\r\n\r\n", 400),
            (long_target.as_bytes(), 414),
            (b"GET abc HTTP/1.1\r\nhost: h\r\n\r\n", 400),
            (b"GET * HTTP/1.1\r\nhost: h\r\n\r\n", 400),
            (b"GET http://u@h/ HTTP/1.1\r\nhost: h\r\n\r\n", 400),
            (b"GET http:///a HTTP/1.1\r\nhost: h\r\n\r\n", 400),
            (b"GET ftp://h/a HTTP/1.1\r\nhost: h\r\n\r\n", 400),
            (long_line.as_bytes(), 414),
        ] {
            let (answers, _) = wanted(asked);
            assert!(
                matches!(answers.as_slice(), [Wanted::Refused(found)] if *found == status),
                "{answers:?}"
            );
        }
    }
}

/// The most a response's status line and headers may take together, the most headers it may have,
/// and the most its body may be, as `std.net`'s client reads one.
const CLIENT_MOST_IN_HEADERS: usize = 1 << 20;
const CLIENT_MOST_HEADERS: usize = 1000;
const CLIENT_MOST_BODY: usize = 64 << 20;

/// The status a response's first line gives. HTTP/1.1 writes it `HTTP/1.` and a digit, a space,
/// three digits from 100 to 599, a space and a reason, and lets a client take any run of
/// whitespace for each space, so a status is certain only where both readings give it: a line
/// neither reads as one fails, and one the two read differently is unpromised.
fn status_line(line: &[u8]) -> Result<u16, Answer> {
    let status = |version: Option<&[u8]>, code: Option<&[u8]>| -> Option<u16> {
        let minor = version?.strip_prefix(b"HTTP/1.")?;
        let code = code?;
        let written = matches!(minor, [digit] if digit.is_ascii_digit())
            && code.len() == 3
            && code.iter().all(u8::is_ascii_digit);
        let status: u16 = std::str::from_utf8(code).ok()?.parse().ok()?;
        (written && (100..=599).contains(&status)).then_some(status)
    };
    let mut spaced = line.splitn(3, |byte| *byte == b' ');
    let spaced = status(spaced.next(), spaced.next());
    let mut loose = line.split(|byte| b" \t\x0b\x0c".contains(byte)).filter(|part| !part.is_empty());
    let loose = status(loose.next(), loose.next());
    match (spaced, loose) {
        (None, None) => Err(Answer::Fails),
        (Some(spaced), Some(loose)) if spaced == loose => Ok(spaced),
        _ => Err(Answer::Unpromised),
    }
}

/// What a response should give the client: its status and body, or failing, or nothing certain.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Read(i64, Vec<u8>),
    Fails,
    Unpromised,
}

/// A response line from `at`, which has to end in `\r\n`: a bare `\n` isn't certain. Nor is a
/// line near or past the most the client reads in one, 100 KiB: how much it holds when it gives up
/// depends on how the bytes came.
fn crlf_line(input: &[u8], at: &mut usize) -> Result<Vec<u8>, Answer> {
    let rest = input.get(*at..).unwrap_or_default();
    let Some(end) = rest.iter().position(|byte| *byte == b'\n') else { return Err(Answer::Fails) };
    if end > 64 * 1024 {
        return Err(Answer::Unpromised);
    }
    let line = rest.get(..end).unwrap_or_default();
    let line = line.strip_suffix(b"\r").ok_or(Answer::Unpromised)?;
    if line.contains(&b'\r') {
        return Err(Answer::Unpromised);
    }
    *at += end + 1;
    Ok(line.to_vec())
}

/// What the client should make of `input` as the answer to a `GET`, read as HTTP/1.1 says.
fn answer(input: &[u8]) -> Result<Answer, Answer> {
    let mut at = 0;
    let (status, headers) = loop {
        let line = crlf_line(input, &mut at)?;
        let line = String::from_utf8(line).map_err(|_| Answer::Unpromised)?;
        let status = status_line(line.as_bytes())?;
        let mut headers: Vec<(String, String)> = Vec::new();
        loop {
            let line = crlf_line(input, &mut at)?;
            // Every line of the head so far, interim responses' too, counts against its limit.
            if at > CLIENT_MOST_IN_HEADERS {
                return Err(Answer::Fails);
            }
            if line.is_empty() {
                break;
            }
            if headers.len() == CLIENT_MOST_HEADERS {
                return Err(Answer::Fails);
            }
            let line = String::from_utf8(line).map_err(|_| Answer::Unpromised)?;
            let (name, value) = line.split_once(':').ok_or(Answer::Unpromised)?;
            if !is_token(name.as_bytes()) {
                return Err(Answer::Unpromised);
            }
            headers.push((name.to_ascii_lowercase(), value.trim_matches([' ', '\t']).to_owned()));
        }
        if !(100..200).contains(&status) || status == 101 {
            break (status, headers);
        }
    };
    let all = |wanted: &str| -> Vec<String> {
        headers.iter().filter(|(name, _)| name == wanted).map(|(_, value)| value.clone()).collect()
    };
    let (codings, lengths) = (all("transfer-encoding"), all("content-length"));
    // Two lengths that differ fail whatever else the head says, a `transfer-encoding` that would
    // override them too: RFC 9112 has a message whose framing two readers may take apart
    // differently handled as an error, as it's how a response is split.
    if let Some(first) = lengths.first()
        && lengths.iter().any(|length| length != first)
    {
        return Err(Answer::Fails);
    }
    if matches!(status, 204 | 304) || (100..200).contains(&status) {
        return Ok(Answer::Read(i64::from(status), Vec::new()));
    }
    if !codings.is_empty() {
        if codings != ["chunked"] {
            return Err(Answer::Unpromised);
        }
        return chunked(input, at).map(|body| Answer::Read(i64::from(status), body));
    }
    match lengths.as_slice() {
        [] => Ok(Answer::Read(i64::from(status), input.get(at..).unwrap_or_default().to_vec())),
        [length] if !length.is_empty() && length.bytes().all(|byte| byte.is_ascii_digit()) => {
            // A length past the most a body may be is refused before any of it's read.
            let length: usize = length.parse().map_err(|_| Answer::Fails)?;
            if length > CLIENT_MOST_BODY {
                return Err(Answer::Fails);
            }
            input
                .get(at..at + length)
                .map(|body| Answer::Read(i64::from(status), body.to_vec()))
                .ok_or(Answer::Fails)
        }
        _ => Err(Answer::Unpromised),
    }
}

/// A chunked body from `at`.
fn chunked(input: &[u8], mut at: usize) -> Result<Vec<u8>, Answer> {
    let mut body = Vec::new();
    loop {
        let line = crlf_line(input, &mut at)?;
        let line = String::from_utf8(line).map_err(|_| Answer::Unpromised)?;
        let digits = line.split_once(';').map_or(line.as_str(), |(digits, _)| digits);
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(Answer::Unpromised);
        }
        let size = usize::from_str_radix(digits, 16).map_err(|_| Answer::Unpromised)?;
        if size == 0 {
            while !crlf_line(input, &mut at)?.is_empty() {}
            return Ok(body);
        }
        body.extend_from_slice(input.get(at..at + size).ok_or(Answer::Fails)?);
        at += size;
        if !crlf_line(input, &mut at)?.is_empty() {
            return Err(Answer::Unpromised);
        }
    }
}

/// The connection a client makes to `listener`, or none once `ran` says the client has ended without
/// making one. A plain `accept` waited for good after a client that never connected, and the input
/// with it, using no CPU time. The server failing to take the connection is the harness's own
/// failure, said as such: it used to give up quietly, leaving the client to wait out its time and
/// fail with no word of why (#3258).
fn accepted_before(
    listener: &std::net::TcpListener,
    ran: &std::sync::atomic::AtomicBool,
) -> Result<Option<TcpStream>, String> {
    let said = |what: &str, err: std::io::Error| format!("the test's server couldn't {what}: {err}");
    listener.set_nonblocking(true).map_err(|err| said("stop its accept from waiting", err))?;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream
                    .set_nonblocking(false)
                    .map_err(|err| said("make the connection wait for reads", err))?;
                return Ok(Some(stream));
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                if ran.load(std::sync::atomic::Ordering::Acquire) {
                    return Ok(None);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(err) => return Err(said("accept the client's connection", err)),
        }
    }
}

/// The target: what the client reads from a server answering with the input.
pub(crate) fn http_client(input: &[u8]) -> Result<(), String> {
    if crate::llvm::built_reader("http-client")?.is_none() {
        return Ok(());
    }
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|err| err.to_string())?;
    let port = listener.local_addr().map_err(|err| err.to_string())?.port();
    let answer_with = input.to_vec();
    let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let client_ran = std::sync::Arc::clone(&ran);
    let serving = std::thread::spawn(move || -> Result<(), String> {
        let Some(mut stream) = accepted_before(&listener, &client_ran)? else { return Ok(()) };
        let _ = stream.set_read_timeout(Some(ANSWERED_WITHIN));
        // The request, up to the empty line that ends it.
        let mut asked = Vec::new();
        let mut byte = [0];
        while !asked.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|read| read == 1) {
            asked.extend_from_slice(&byte);
        }
        let _ = stream.write_all(&answer_with);
        Ok(())
    });
    let printed = crate::llvm::run_reader("http-client", &[std::ffi::OsStr::new(&port.to_string())]);
    // A client that ended without connecting leaves the server nothing to wait for.
    ran.store(true, std::sync::atomic::Ordering::Release);
    // The server's own failure comes first: it left the client nothing to read.
    serving.join().map_err(|_| "the test's server panicked".to_owned())??;
    let printed = printed?;
    let Some(printed) = printed else { return Ok(()) };
    let printed = String::from_utf8_lossy(&printed).into_owned();
    let said = printed.trim_end();
    // A failure says what it was after `err`, so a wrong one shows why the client gave up.
    let failed = said == "err" || said.starts_with("err ");
    let got = if failed {
        Answer::Fails
    } else {
        let parts: Vec<&str> = said.splitn(3, ' ').collect();
        let [_, status, body] = parts.as_slice() else {
            return Err(format!("the client printed {printed:?}"));
        };
        let status = status.parse().map_err(|_| format!("the client printed {printed:?}"))?;
        let Ok(Json::Array(bytes)) = parse(body) else {
            return Err(format!("the client printed {printed:?}"));
        };
        let body =
            bytes.iter().filter_map(|byte| if let Json::Number(n) = byte { n.parse().ok() } else { None });
        Answer::Read(status, body.collect())
    };
    let wanted = answer(input).unwrap_or_else(|stop| stop);
    if wanted != Answer::Unpromised && got != wanted {
        return Err(format!(
            "answered {:?}, the client read {got:?}, not {wanted:?}{}",
            String::from_utf8_lossy(input),
            if failed { format!(", saying {said:?}") } else { String::new() }
        ));
    }
    Ok(())
}
