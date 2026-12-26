//! The HTTP client of `std.net`: HTTP/1.1 over a connection of its own for each request, with TLS
//! for `https`, which always checks certificates. Redirects are followed, up to 10. A 404 is an
//! answer, not a failure, since what it means is the caller's to say.

use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use super::net::{Failure, TlsServer, Waits, Wanted, connected_until, parked_out_on};
use super::net::{SecureStream, Timed};

/// How many redirects a request follows.
const MOST_REDIRECTS: usize = 10;

/// The most a response's status line and headers can take, so a server can't send them forever.
const MOST_IN_HEADERS: usize = 1 << 20;

/// The most headers a response can have, as many as any real server sends and more, so a head of
/// a million tiny ones can't be read.
const MOST_HEADERS: usize = 1000;

/// The most one line of a response's head can take, as curl has it.
const MOST_HEAD_LINE: usize = 100 * 1024;

/// The most a response's body can be unless `most_body=` says otherwise, so a server can't send
/// one forever.
pub(crate) const MOST_BODY: usize = 64 << 20;

/// The most one read of a response takes in.
const READ_BYTES: usize = 16 * 1024;

/// What's asked for.
pub(crate) struct Request {
    pub(crate) method: String,
    pub(crate) url: String,
    pub(crate) params: Vec<(String, String)>,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
    pub(crate) timeout: Duration,
    /// The most the answer's body can be.
    pub(crate) most_body: usize,
    /// The hosts a narrowed `Net` reaches, which the URL and every redirect have to be among.
    pub(crate) hosts: Option<Vec<String>>,
}

/// What came back.
pub(crate) struct Answer {
    pub(crate) status: i64,
    /// By their names in lower case, in the order they came.
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

/// A URL's parts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Url {
    secure: bool,
    host: String,
    port: u16,
    /// The path and query, as a request line writes them.
    target: String,
}

/// A URL as a message can say it: with any name and password in it taken out.
fn without_password(url: &str) -> String {
    let after_scheme = url.find("://").map_or(0, |at| at + 3);
    let rest = url.get(after_scheme..).unwrap_or("");
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    match rest.get(..end).and_then(|authority| authority.rfind('@')) {
        Some(at) => format!("{}{}", url.get(..after_scheme).unwrap_or(""), rest.get(at + 1..).unwrap_or("")),
        None => url.to_owned(),
    }
}

/// Whether `url` is outside `hosts`, the hosts a narrowed `Net` reaches, and if so why, as a
/// test's fake `Net` checks a request it answers itself.
pub(crate) fn outside(url: &str, hosts: &[String]) -> Option<Failure> {
    let at = parse_url(url).ok()?;
    if crate::limits::host_allowed(hosts.iter().map(String::as_str), &at.host, at.port) {
        return None;
    }
    let listed: Vec<String> = hosts.iter().map(|host| format!("`{host}`")).collect();
    let listed = if listed.is_empty() { "nothing".to_owned() } else { listed.join(" or ") };
    Some(Failure::Denied(format!("`{}` is outside what this Net can reach: {listed}", without_password(url))))
}

fn parse_url(url: &str) -> Result<Url, Failure> {
    let shown = without_password(url);
    let bad = || Failure::Other(format!("`{shown}` isn't a URL like `https://example.com/path`"));
    let (scheme, rest) = url.split_once("://").ok_or_else(bad)?;
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "http" => false,
        "https" => true,
        _ => return Err(Failure::Other(format!("`{shown}` isn't `http` or `https`"))),
    };
    let without_fragment = rest.split_once('#').map_or(rest, |(before, _)| before);
    let path_at = without_fragment.find(['/', '?']).unwrap_or(without_fragment.len());
    let (authority, target) = without_fragment.split_at(path_at);
    if authority.contains('@') {
        return Err(Failure::Other(format!("`{shown}` has a name and password in it; use `headers=`")));
    }
    let (host, port) = match authority.strip_prefix('[') {
        Some(after) => {
            let (host, rest) = after.split_once(']').ok_or_else(bad)?;
            (host, rest.strip_prefix(':'))
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    if host.is_empty() {
        return Err(bad());
    }
    let port = match port {
        Some(port) => port.parse().map_err(|_| bad())?,
        None if secure => 443,
        None => 80,
    };
    let target = if target.starts_with('/') { target.to_owned() } else { format!("/{target}") };
    Ok(Url { secure, host: host.to_owned(), port, target })
}

/// `text` with what a URL can't hold written as `%XX`.
fn percent_encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// A URL with its `params` on the end.
fn with_params(url: &str, params: &[(String, String)]) -> String {
    if params.is_empty() {
        return url.to_owned();
    }
    let query: Vec<String> = params
        .iter()
        .map(|(name, value)| format!("{}={}", percent_encoded(name), percent_encoded(value)))
        .collect();
    let joiner = if url.contains('?') { '&' } else { '?' };
    format!("{url}{joiner}{}", query.join("&"))
}

/// A request's URL with its params on the end, as a test's fake sees it.
pub(crate) fn written(request: &Request) -> String {
    with_params(&request.url, &request.params)
}

/// Where a redirect goes: a whole URL, another host on this scheme as `//host/path` says, a path
/// on this host, or a path from where this one is. Its fragment is the client's alone and isn't
/// sent, and each byte past 127 is escaped, as a request line has none (HTTP audit, 2026-11-29).
fn redirected(from: &Url, location: &str) -> String {
    let location = location.split_once('#').map_or(location, |(before, _)| before);
    let location = escaped_past_ascii(location);
    if has_scheme(&location) {
        return location;
    }
    let scheme = if from.secure { "https" } else { "http" };
    if location.starts_with("//") {
        return format!("{scheme}:{location}");
    }
    let host = if from.host.contains(':') { format!("[{}]", from.host) } else { from.host.clone() };
    let base = format!("{scheme}://{host}:{}", from.port);
    if location.starts_with('/') {
        return format!("{base}{location}");
    }
    let path = from.target.split_once('?').map_or(from.target.as_str(), |(path, _)| path);
    let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
    format!("{base}{folder}/{location}")
}

/// Whether `location` starts with a scheme and `://`: a letter, then letters, digits, `+`, `-` or
/// `.`. A `://` later on, as in a query's `?next=http://...`, doesn't make a path a whole URL.
fn has_scheme(location: &str) -> bool {
    location.split_once("://").is_some_and(|(scheme, _)| {
        scheme.starts_with(|first: char| first.is_ascii_alphabetic())
            && scheme.chars().all(|part| part.is_ascii_alphanumeric() || matches!(part, '+' | '-' | '.'))
    })
}

/// `text` with each byte past 127 written as `%` and two hexadecimal digits, as a URL has it.
fn escaped_past_ascii(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte > 127 {
            let _ = write!(out, "%{byte:02X}");
        } else {
            out.push(char::from(byte));
        }
    }
    out
}

/// Sends a request, following redirects, giving back the last answer.
pub(crate) fn send(request: &Request) -> Result<Answer, Failure> {
    let deadline = Instant::now() + request.timeout;
    let mut method = request.method.clone();
    let mut url = with_params(&request.url, &request.params);
    let mut body: &[u8] = &request.body;
    let first = parse_url(&url)?;
    for _ in 0..=MOST_REDIRECTS {
        let at = parse_url(&url)?;
        if let Some(refused) = request.hosts.as_ref().and_then(|hosts| outside(&url, hosts)) {
            return Err(refused);
        }
        // What says who's asking goes only to the site it was written for: the same scheme, host
        // and port. A name the program made up could be a key, so only what's known to be
        // harmless goes anywhere else.
        let same_site =
            at.secure == first.secure && at.port == first.port && at.host.eq_ignore_ascii_case(&first.host);
        let headers = request
            .headers
            .iter()
            .filter(|(name, _)| same_site || is_harmless(name))
            .map(|(name, value)| (name.as_str(), value.as_str()));
        let answer = once(&at, &method, headers, body, (deadline, request.timeout), request.most_body)?;
        if !matches!(answer.status, 301 | 302 | 303 | 307 | 308) {
            return Ok(answer);
        }
        let Some((_, location)) = answer.headers.iter().find(|(name, _)| name == "location") else {
            return Ok(answer);
        };
        let from = std::mem::replace(&mut url, redirected(&at, location));
        // A request asked over TLS stays over it: a redirect to plain http would send the rest,
        // a 307's body too, in clear (TLS audit, 2026-11-30). A program that wants that asks the
        // second address itself.
        if at.secure && !parse_url(&url)?.secure {
            return Err(Failure::Tls(format!(
                "`{}` redirects to `{}`, which isn't https, so it isn't followed",
                without_password(&from),
                without_password(&url),
            )));
        }
        if !matches!(answer.status, 307 | 308) && method != "HEAD" {
            "GET".clone_into(&mut method);
            body = &[];
        }
    }
    Err(Failure::Other(format!("`{}` redirects more than {MOST_REDIRECTS} times", request.url)))
}

/// A request with nothing but its method, URL and body, for tests of requests made in tasks: the
/// answer's status and body.
#[cfg(test)]
pub(crate) fn asked(
    method: &str,
    url: &str,
    body: Vec<u8>,
    timeout: Duration,
) -> Result<(i64, Vec<u8>), Failure> {
    let request = Request {
        method: method.to_owned(),
        url: url.to_owned(),
        params: Vec::new(),
        headers: Vec::new(),
        body,
        timeout,
        most_body: MOST_BODY,
        hosts: None,
    };
    send(&request).map(|answer| (answer.status, answer.body))
}

/// Whether a header says nothing about who's asking, so it can follow a redirect to another site.
fn is_harmless(name: &str) -> bool {
    ["accept", "accept-encoding", "accept-language", "content-type", "user-agent"]
        .iter()
        .any(|harmless| name.eq_ignore_ascii_case(harmless))
}

/// One request and its answer, on a connection of its own.
fn once<'h>(
    url: &Url,
    method: &str,
    headers: impl Iterator<Item = (&'h str, &'h str)>,
    body: &[u8],
    (deadline, timeout): (Instant, Duration),
    most_body: usize,
) -> Result<Answer, Failure> {
    if !is_token(method) {
        return Err(Failure::Other(format!("`{}` can't be a request's method", method.escape_debug())));
    }
    if !fits_on_a_line(&url.target) || !fits_on_a_line(&url.host) {
        return Err(Failure::Other("the URL has a space, line break or control character in it".to_owned()));
    }
    // Every header's checked before anything's sent, or any connection tried: one whose name
    // isn't one, or whose value would start a line of its own, could make one request two.
    let headers: Vec<(&str, &str)> = headers.collect();
    for (name, value) in &headers {
        if !is_token(name) || value.bytes().any(|byte| (byte < 32 && byte != b'\t') || byte == 127) {
            let shown = name.escape_debug();
            return Err(Failure::Other(format!("the header `{shown}` has a line break or `:` in it")));
        }
    }
    // In a task that can park, only opening the connection holds a thread that may block: looking
    // the host up, connecting, and the TLS handshake, which each end in their own time. The
    // exchange itself can wait as long as the server likes, so the task parks on the socket for
    // it. Run whole on a blocking thread, as it was, a few slow requests held every one of them,
    // and whatever else needed one waited behind.
    let parks = super::net::task_parks();
    let mut stream = if parks {
        opened_parked(url, deadline, timeout)?
    } else {
        let tcp = connect(url, deadline, timeout)?;
        if url.secure {
            secured(tcp, &url.host, deadline, timeout, None)?
        } else {
            Stream::Plain(Timed::new(tcp))
        }
    };
    // A caller's `host` stands in for the URL's, as its `user-agent` and `accept` do for the
    // client's own, so a request has one either way. How the body's framed and whether the
    // connection stays are the client's alone: a caller's `content-length`, `transfer-encoding` or
    // `connection` beside its own would have a server read the body, or where the next request
    // starts, by one and a proxy by the other (HTTP audit, 2026-11-29).
    let given = headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("host")).map(|(_, value)| *value);
    let host = match given {
        Some(host) => host.to_owned(),
        None if matches!((url.secure, url.port), (false, 80) | (true, 443)) => url.host.clone(),
        None => format!("{}:{}", url.host, url.port),
    };
    let mut head = format!("{method} {} HTTP/1.1\r\nHost: {host}\r\n", url.target);
    let (mut agent, mut accept) = (false, false);
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("host") || is_framing(name) {
            continue;
        }
        agent |= name.eq_ignore_ascii_case("user-agent");
        accept |= name.eq_ignore_ascii_case("accept");
        let _ = write!(head, "{name}: {value}\r\n");
    }
    if !agent {
        head.push_str("User-Agent: fennec\r\n");
    }
    if !accept {
        head.push_str("Accept: */*\r\n");
    }
    if !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH") {
        let _ = write!(head, "Content-Length: {}\r\n", body.len());
    }
    head.push_str("Connection: close\r\n\r\n");
    // The head and the body in one write, so a small request goes in one packet: written apart,
    // the body waits for the server to acknowledge the head, which it may hold back for 40 ms.
    let mut request = head.into_bytes();
    request.extend_from_slice(body);
    stream.write_all_by(&request, (deadline, timeout), parks)?;
    let answer = read_answer(&mut stream, method, (deadline, timeout), most_body, parks)?;
    if let Stream::Secure(secured) = &mut stream {
        secured.say_closing();
    }
    Ok(answer)
}

/// Whether `name` is a header the client writes itself, in any case: `content-length`,
/// `transfer-encoding` or `connection`.
fn is_framing(name: &str) -> bool {
    ["content-length", "transfer-encoding", "connection"]
        .iter()
        .any(|framing| name.eq_ignore_ascii_case(framing))
}

/// Whether this is what HTTP calls a token, as a method or a header's name has to be.
fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

/// Whether this can be written on a request's first line: it has no space or control character,
/// either of which would end the line or the part of it, and start something a server would read.
fn fits_on_a_line(text: &str) -> bool {
    text.bytes().all(|byte| byte > 32 && byte != 127)
}

/// A request's connection opened by a task that can park, on a socket that doesn't block: the task
/// parks while it connects and through the TLS handshake, as it does for the exchange after. Only
/// looking a host's name up holds a blocking thread. The whole of it once did, for as long as the
/// network and the server took.
fn opened_parked(url: &Url, deadline: Instant, timeout: Duration) -> Result<Stream, Failure> {
    let (tcp, _) = super::net::connected_parked(&url.host, url.port, timeout, Some(deadline))?;
    // A request is its head and then its body, two writes, and each goes out at once: see `connect`.
    let _ = tcp.set_nodelay(true);
    if !url.secure {
        return Ok(Stream::Plain(Timed::new(tcp)));
    }
    let mut waits = |socket: &TcpStream, wanted: Wanted| parked_out_on(socket, wanted, deadline);
    secured(tcp, &url.host, deadline, timeout, Some(&mut waits))
}

fn connect(url: &Url, deadline: Instant, timeout: Duration) -> Result<TcpStream, Failure> {
    let addresses = super::net::looked_up_by(&url.host, url.port, deadline, timeout)?;
    let target = (url.host.as_str(), url.port);
    let stream = super::net::first_connected(target, &addresses, (timeout, Some(deadline)), connected_until)?;
    // A request is its head and then its body, two writes. Each goes out at once, rather than the
    // body waiting for the head to be acknowledged, which a server may delay by up to 40 ms. If it
    // can't be set, the request is only slower.
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

/// A connection with TLS over it.
trait Secure: Read + Write + Send {
    fn tcp(&self) -> &TcpStream;

    /// Has what it reads and writes from here on be over by `by`: see `Timed`.
    fn be_done_by(&mut self, by: Instant);

    /// Whether it has something of its own to send before it can read any more.
    fn wants_write(&self) -> bool {
        false
    }

    /// Tells the server the connection's closing (TLS's `close_notify`), with what room the socket
    /// has for it now: it's closed anyway, so it never waits.
    fn say_closing(&mut self) {}
}

/// Puts TLS over a connection, once something has said it's wanted. A program that makes no
/// requests links nothing of TLS, or of what the system checks certificates with: a pointer here
/// is all that reaches them, and only `use_tls` sets it.
/// With something to wait by, the socket doesn't block and the handshake waits that way.
type WithTls = fn(TcpStream, &str, Instant, Duration, Option<Waits<'_>>) -> Result<Box<dyn Secure>, Failure>;

static WITH_TLS: OnceLock<WithTls> = OnceLock::new();

/// Says TLS is wanted: compiled code that makes a request calls this first. The `fennec` command
/// never does, so it links nothing of TLS, or of the system frameworks that check certificates.
pub fn use_tls() {
    WITH_TLS.get_or_init(|| tls::wrap);
    RAW_TLS.get_or_init(|| tls::raw);
    SERVER_TLS.get_or_init(|| tls::server);
}

/// A raw connection with TLS over it, as `net.connect(host, port, tls=True)` makes: the TCP
/// connection, its host's name, and how long the handshake may take. With something to wait by,
/// the socket doesn't block and the handshake waits that way.
pub(crate) type RawTls =
    fn(TcpStream, &str, Duration, Option<Waits<'_>>) -> Result<Box<dyn SecureStream>, Failure>;

static RAW_TLS: OnceLock<RawTls> = OnceLock::new();

/// Puts TLS over a raw connection, with its handshake done, checking the certificate against what
/// the system trusts: or says why it can't be.
pub(crate) fn raw_secured(
    tcp: TcpStream,
    host: &str,
    timeout: Duration,
    waits: Option<Waits<'_>>,
) -> Result<Box<dyn SecureStream>, Failure> {
    let Some(raw) = RAW_TLS.get() else {
        return Err(Failure::Tls("this program was built without TLS: build it with LLVM".to_owned()));
    };
    raw(tcp, host, timeout, waits)
}

/// What a server's certificate chain and private key, as PEM text, make: `net.listen`'s TLS.
pub(crate) type ServerTlsFrom = fn(&str, &str) -> Result<Arc<dyn TlsServer>, Failure>;

static SERVER_TLS: OnceLock<ServerTlsFrom> = OnceLock::new();

/// A server's TLS from its certificate chain and private key, or why there can't be one.
pub(crate) fn server_tls(chain: &str, key: &str) -> Result<Arc<dyn TlsServer>, Failure> {
    let Some(server) = SERVER_TLS.get() else {
        return Err(Failure::Tls("this program was built without TLS: build it with LLVM".to_owned()));
    };
    server(chain, key)
}

/// Puts TLS over a connection, or says why it can't be.
fn secured(
    tcp: TcpStream,
    host: &str,
    deadline: Instant,
    timeout: Duration,
    waits: Option<Waits<'_>>,
) -> Result<Stream, Failure> {
    let Some(wrap) = WITH_TLS.get() else {
        return Err(Failure::Tls("this program was built without TLS: build it with LLVM".to_owned()));
    };
    Ok(Stream::Secure(wrap(tcp, host, deadline, timeout, waits)?))
}

/// A connection a request goes over.
enum Stream {
    Plain(Timed),
    Secure(Box<dyn Secure>),
}

impl Stream {
    fn tcp(&self) -> &TcpStream {
        match self {
            Stream::Plain(tcp) => tcp.socket(),
            Stream::Secure(stream) => stream.tcp(),
        }
    }

    /// Has what it reads and writes from here on be over by `by`: see `Timed`.
    fn be_done_by(&mut self, by: Instant) {
        match self {
            Stream::Plain(tcp) => tcp.be_done_by(Some(by)),
            Stream::Secure(stream) => stream.be_done_by(by),
        }
    }

    /// Reads some, by the time left. Nothing read means the other side is done, and `cut_off` says
    /// whether it went without saying so.
    ///
    /// A stream that `parks` has a socket that doesn't block, in a task: when there's nothing to
    /// read yet, the task parks until there may be, or the time's up.
    fn read_by(
        &mut self,
        into: &mut [u8],
        (deadline, timeout): (Instant, Duration),
        cut_off: &mut bool,
        parks: bool,
    ) -> Result<usize, Failure> {
        if deadline <= Instant::now() {
            return Err(Failure::TimedOut(timeout));
        }
        if !parks {
            self.be_done_by(deadline);
        }
        let read = loop {
            let read = match self {
                Stream::Plain(tcp) => tcp.read(into),
                Stream::Secure(stream) => stream.read(into),
            };
            match read {
                Err(error) if parks && error.kind() == ErrorKind::WouldBlock => {
                    let wanted = if self.wants_write() { Wanted::Either } else { Wanted::ToRead };
                    if parked_out_on(self.tcp(), wanted, deadline) {
                        return Err(Failure::TimedOut(timeout));
                    }
                }
                Err(error) if parks && error.kind() == ErrorKind::Interrupted => {}
                read => break read,
            }
        };
        match read {
            Ok(count) => Ok(count),
            // A server that hangs up without saying goodbye first has still said what it had. Only
            // an answer with no other way to say it's whole needs the goodbye.
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => {
                *cut_off = true;
                Ok(0)
            }
            Err(error) => Err(failure_of(&error, timeout)),
        }
    }

    /// Writes all of `data`, by the time left. A stream that `parks` waits for room as it waits
    /// to read: parked.
    fn write_all_by(
        &mut self,
        data: &[u8],
        (deadline, timeout): (Instant, Duration),
        parks: bool,
    ) -> Result<(), Failure> {
        crate::stdlib::net::wrote_to_a_connection();
        if deadline <= Instant::now() {
            return Err(Failure::TimedOut(timeout));
        }
        if parks {
            return self.write_all_parking(data, (deadline, timeout));
        }
        self.be_done_by(deadline);
        let wrote = match self {
            Stream::Plain(tcp) => tcp.write_all(data).and_then(|()| tcp.flush()),
            Stream::Secure(stream) => stream.write_all(data).and_then(|()| stream.flush()),
        };
        wrote.map_err(|error| failure_of(&error, timeout))
    }

    /// `write_all_by` on a socket that doesn't block: it gives what it can, and parks whenever
    /// there's no room, until all of `data` is given and sent. TLS takes some of `data` to hold
    /// and sends it as there's room, so it's all sent only once the flush says so.
    fn write_all_parking(
        &mut self,
        mut data: &[u8],
        (deadline, timeout): (Instant, Duration),
    ) -> Result<(), Failure> {
        loop {
            let wrote =
                if data.is_empty() { self.flush().map(|()| None) } else { self.write(data).map(Some) };
            match wrote {
                Ok(None) => return Ok(()),
                Ok(Some(0)) => return Err(Failure::Closed),
                Ok(Some(written)) => data = data.get(written..).unwrap_or_default(),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    if parked_out_on(self.tcp(), Wanted::ToWrite, deadline) {
                        return Err(Failure::TimedOut(timeout));
                    }
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(failure_of(&error, timeout)),
            }
        }
    }

    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(tcp) => tcp.write(data),
            Stream::Secure(stream) => stream.write(data),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Plain(tcp) => tcp.flush(),
            Stream::Secure(stream) => stream.flush(),
        }
    }

    fn wants_write(&self) -> bool {
        match self {
            Stream::Plain(_) => false,
            Stream::Secure(stream) => stream.wants_write(),
        }
    }
}

/// What's read of an answer so far, and more when it's asked for.
struct Reader<'s> {
    stream: &'s mut Stream,
    /// What's been read, up to `filled`, and room past it that reads go straight into. The room
    /// is zeroed once, as it's first made, and written over by each read after.
    held: Vec<u8>,
    /// How much of `held` has been read into.
    filled: usize,
    /// How many bytes of room for reads have been zeroed, each once, however slowly an answer comes.
    zeroed: usize,
    at: usize,
    deadline: Instant,
    timeout: Duration,
    /// Whether TLS ended with no word from the other side that it was finished.
    cut_off: bool,
    /// How much of what's been read was heads and trailers, which together have a most.
    head_bytes: usize,
    /// How many bytes the last line took, its ending included.
    last_line: usize,
    /// How many bytes finding lines has looked at, each once, however slowly they come.
    looked_at: usize,
    /// The most the body can be.
    most_body: usize,
    /// Whether the stream's socket doesn't block, and its task parks while it waits to read.
    parks: bool,
}

impl Reader<'_> {
    /// Reads more in, straight into the room past what's held. False once the other side is done.
    ///
    /// Each read once went into a 16 KB chunk zeroed for it, then was copied in: a server sending
    /// a byte at a time had 16 KB zeroed for each byte.
    fn more(&mut self) -> Result<bool, Failure> {
        // What's been taken goes, once there's a good deal of it, so a long answer isn't all held.
        if self.at > 1 << 16 && self.at * 2 > self.filled {
            self.held.copy_within(self.at..self.filled, 0);
            self.filled -= self.at;
            self.at = 0;
        }
        let wanted = self.filled + READ_BYTES;
        if self.held.len() < wanted {
            self.zeroed += wanted - self.held.len();
            self.held.resize(wanted, 0);
        }
        let by = (self.deadline, self.timeout);
        let room = self.held.get_mut(self.filled..wanted).unwrap_or_default();
        let read = self.stream.read_by(room, by, &mut self.cut_off, self.parks)?;
        self.filled += read;
        Ok(read > 0)
    }

    fn rest(&self) -> &[u8] {
        self.held.get(self.at..self.filled).unwrap_or_default()
    }

    /// The next line, without its ending. What's held is looked through from where the last look
    /// ended, so a line that comes a byte at a time is still looked at once.
    fn line(&mut self) -> Result<String, Failure> {
        let mut looked = 0;
        loop {
            let found = self.rest().get(looked..).unwrap_or_default().iter().position(|byte| *byte == b'\n');
            let now = self.rest().len();
            self.looked_at += found.map_or(now - looked.min(now), |at| at + 1);
            if let Some(at) = found {
                let end = looked + at;
                let line = self.rest().get(..end).unwrap_or_default();
                let line = String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)).into_owned();
                self.at += end + 1;
                self.last_line = end + 1;
                return Ok(line);
            }
            looked = now;
            if now > MOST_HEAD_LINE {
                let most = crate::embed::numbers::with_commas(MOST_HEAD_LINE);
                return Err(Failure::Other(format!("a line the server sent is longer than {most} bytes")));
            }
            if !self.more()? {
                return Err(Failure::Closed);
            }
        }
    }

    /// The next line of a head or trailer, counted against the most they may come to together.
    fn head_line(&mut self) -> Result<String, Failure> {
        let line = self.line()?;
        self.head_bytes += self.last_line;
        if self.head_bytes > MOST_IN_HEADERS {
            return Err(Failure::Other("the server sent too much before the response's body".to_owned()));
        }
        Ok(line)
    }

    /// The next `count` bytes.
    fn take(&mut self, count: usize) -> Result<Vec<u8>, Failure> {
        while self.rest().len() < count {
            if !self.more()? {
                return Err(Failure::Closed);
            }
        }
        let taken = self.rest().get(..count).unwrap_or_default().to_vec();
        self.at += count;
        Ok(taken)
    }

    /// Everything until the other side is done.
    fn all(&mut self) -> Result<Vec<u8>, Failure> {
        // Checked before each read and after the last: what came in the read that ended the head
        // is body too, and the end may come with nothing more read after it (the
        // http-client-scripts fuzz target, 2026-11-23).
        while self.rest().len() <= self.most_body {
            if !self.more()? {
                break;
            }
        }
        if self.rest().len() > self.most_body {
            return Err(self.too_big());
        }
        if self.cut_off {
            return Err(Failure::Tls("the connection was cut off before the answer ended".to_owned()));
        }
        let taken = self.rest().to_vec();
        self.at = self.filled;
        Ok(taken)
    }

    /// A body longer than `most_body=` allows.
    fn too_big(&self) -> Failure {
        let most = crate::embed::numbers::with_commas(self.most_body);
        Failure::Other(format!(
            "the response's body is longer than {most} bytes: give `most_body=` a bigger number if it needs one"
        ))
    }

    fn chunked(&mut self) -> Result<Vec<u8>, Failure> {
        let mut body = Vec::new();
        loop {
            let line = self.line()?;
            let digits = line.split_once(';').map_or(line.as_str(), |(digits, _)| digits).trim();
            // Hex digits and nothing else: Rust's parse would take a `+` too, which a proxy
            // in front may not, and two readers would end the chunk in different places.
            let size = Some(digits)
                .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .and_then(|digits| usize::from_str_radix(digits, 16).ok())
                .ok_or_else(|| Failure::Other(format!("`{digits}` isn't the size of a chunk")))?;
            if size == 0 {
                while !self.head_line()?.is_empty() {}
                return Ok(body);
            }
            if size > self.most_body.saturating_sub(body.len()) {
                return Err(self.too_big());
            }
            body.extend(self.take(size)?);
            if !self.line()?.is_empty() {
                return Err(Failure::Other("a chunk ran past the size it gave".to_owned()));
            }
        }
    }
}

fn read_answer(
    stream: &mut Stream,
    method: &str,
    (deadline, timeout): (Instant, Duration),
    most_body: usize,
    parks: bool,
) -> Result<Answer, Failure> {
    let mut reader = Reader {
        stream,
        held: Vec::new(),
        filled: 0,
        zeroed: 0,
        at: 0,
        deadline,
        timeout,
        cut_off: false,
        head_bytes: 0,
        last_line: 0,
        looked_at: 0,
        most_body,
        parks,
    };
    let (status, headers) = loop {
        let (status, headers) = read_head(&mut reader)?;
        // `100 Continue` and the like say something's coming.
        if !(100..200).contains(&status) || status == 101 {
            break (status, headers);
        }
    };
    let header =
        |wanted: &str| headers.iter().find(|(name, _)| name == wanted).map(|(_, value)| value.as_str());
    // Two lengths that differ leave where the body ends to a guess, as two readers may guess it.
    let mut lengths =
        headers.iter().filter(|(name, _)| name == "content-length").map(|(_, value)| value.trim());
    if let Some(first) = lengths.next()
        && lengths.any(|other| other != first)
    {
        return Err(Failure::Other("the server sent two content-lengths that differ".to_owned()));
    }
    let body = if method == "HEAD" || matches!(status, 204 | 304) || (100..200).contains(&status) {
        Vec::new()
    } else if let Some(coding) = header("transfer-encoding") {
        // Chunked when that's the last coding, as HTTP/1.1 has it; any other runs to the end.
        if coding.rsplit(',').next().is_some_and(|last| last.trim().eq_ignore_ascii_case("chunked")) {
            reader.chunked()?
        } else {
            reader.all()?
        }
    } else if let Some(length) = header("content-length") {
        let length = length.trim();
        // Digits and nothing else, as with a chunk's size.
        let size = Some(length)
            .filter(|length| !length.is_empty() && length.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|length| length.parse().ok())
            .ok_or_else(|| Failure::Other(format!("`{length}` isn't the length of a response")))?;
        // Refused before any of it's read, so a length that's too big makes no room for itself.
        if size > reader.most_body {
            return Err(reader.too_big());
        }
        reader.take(size)?
    } else {
        reader.all()?
    };
    Ok(Answer { status, headers, body })
}

fn read_head(reader: &mut Reader<'_>) -> Result<(i64, Vec<(String, String)>), Failure> {
    let status_line = reader.head_line()?;
    let status = status_of(&status_line)
        .ok_or_else(|| Failure::Other(format!("the server answered `{status_line}`, which isn't HTTP")))?;
    let mut headers = Vec::new();
    loop {
        let line = reader.head_line()?;
        if line.is_empty() {
            return Ok((status, headers));
        }
        if headers.len() == MOST_HEADERS {
            let most = crate::embed::numbers::with_commas(MOST_HEADERS);
            return Err(Failure::Other(format!("the server sent more than {most} headers")));
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
}

/// The status a response's first line gives: `HTTP/1.` and a digit, then three digits from 100
/// to 599, with whitespace before each, as HTTP/1.1 lets a client read it. Anything else isn't a
/// status line, and a status taken from it would be one the server never gave.
fn status_of(line: &str) -> Option<i64> {
    let mut words = line.split([' ', '\t', '\x0b', '\x0c']).filter(|word| !word.is_empty());
    let minor = words.next()?.strip_prefix("HTTP/1.")?;
    let code = words.next()?;
    let written = matches!(minor.as_bytes(), [digit] if digit.is_ascii_digit())
        && code.len() == 3
        && code.bytes().all(|byte| byte.is_ascii_digit());
    let status: i64 = code.parse().ok()?;
    (written && (100..=599).contains(&status)).then_some(status)
}

/// The failure an I/O error means, for a connection that may have TLS over it.
fn failure_of(error: &std::io::Error, timeout: Duration) -> Failure {
    match error.kind() {
        ErrorKind::InvalidData | ErrorKind::InvalidInput => Failure::Tls(error.to_string()),
        ErrorKind::UnexpectedEof => Failure::Tls("the other side hung up during the handshake".to_owned()),
        _ => Failure::of(error, Some(timeout)),
    }
}

/// TLS, which always checks certificates, with what the operating system trusts. The playground
/// has no network, so it has no TLS either.
pub(crate) mod tls {
    use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
    use std::net::TcpStream;
    use std::sync::{Arc, OnceLock};
    use std::time::{Duration, Instant};

    use rustls::pki_types::pem::PemObject as _;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
    use rustls::{ClientConfig, ClientConnection, ServerConfig, ServerConnection, StreamOwned};

    use super::super::net::{
        Failure, SecureStream, ServerSession, Timed, TlsServer, Transport, Waits, Wanted,
    };
    use super::{Secure, failure_of};

    impl Secure for StreamOwned<ClientConnection, Timed> {
        fn tcp(&self) -> &TcpStream {
            self.sock.socket()
        }

        fn be_done_by(&mut self, by: Instant) {
            self.sock.be_done_by(Some(by));
        }

        fn wants_write(&self) -> bool {
            self.conn.wants_write()
        }

        fn say_closing(&mut self) {
            // One that blocks is made not to, as it's closed right after.
            if self.sock.socket().set_nonblocking(true).is_ok() {
                say_closing(&mut self.conn, self.sock.socket_mut());
            }
        }
    }

    /// Tells the other side of `connection` it's closing (`close_notify`), and sends what that
    /// leaves to send through `socket`, as far as the socket takes it: a client that reads to the
    /// end then sees the end as meant, not as cut short. It stops where the socket has no more
    /// room, or fails.
    pub(crate) fn say_closing<C>(connection: &mut C, socket: &mut TcpStream)
    where
        C: std::ops::DerefMut<Target = rustls::ConnectionCommon<<C as Handshaking>::Data>> + Handshaking,
    {
        connection.send_close_notify();
        while connection.wants_write() {
            if !matches!(connection.write_tls(socket), Ok(sent) if sent > 0) {
                return;
            }
        }
    }

    /// For tests: what connections to a test's own server are made with in place of what the
    /// system trusts, as its certificate is one only the tests' authority signed. Each is for one
    /// port, the test's server's: tests run side by side, and a connection of another test's, to
    /// another port, goes by what the system trusts, as that test may be there to see.
    #[cfg(test)]
    static TRUSTED_BY_TESTS: std::sync::Mutex<Vec<(u16, Arc<ClientConfig>)>> =
        std::sync::Mutex::new(Vec::new());

    /// For tests: while one of these lives, connections to its server's port are made with the
    /// `ClientConfig` it was given. It keeps the server's listener open for as long, so the port
    /// can't be given to another test's server while it's trusted.
    #[cfg(test)]
    pub(crate) struct TrustedByTests {
        port: u16,
        #[expect(dead_code, reason = "held, not read: the port stays the server's while it's trusted")]
        listener: std::net::TcpListener,
    }

    #[cfg(test)]
    impl TrustedByTests {
        /// Trusts `config` for connections to the port `listener` is on, which is a copy of the
        /// test's server's own.
        pub(crate) fn begin(listener: std::net::TcpListener, config: Arc<ClientConfig>) -> TrustedByTests {
            // A listener that can't say where it is trusts nothing: no connection is to port 0.
            let port = listener.local_addr().map_or(0, |at| at.port());
            TRUSTED_BY_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((port, config));
            TrustedByTests { port, listener }
        }
    }

    #[cfg(test)]
    impl Drop for TrustedByTests {
        fn drop(&mut self) {
            TRUSTED_BY_TESTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .retain(|(port, _)| *port != self.port);
        }
    }

    /// How a connection over `tcp` is made: `config`, but for a test's connection to a port it
    /// has said what to trust for.
    fn config_over(tcp: &TcpStream) -> Result<Arc<ClientConfig>, Failure> {
        #[cfg(test)]
        if let Ok(peer) = tcp.peer_addr() {
            let trusted = TRUSTED_BY_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((_, config)) = trusted.iter().find(|(port, _)| *port == peer.port()) {
                return Ok(Arc::clone(config));
            }
        }
        #[cfg(not(test))]
        let _: &TcpStream = tcp;
        config()
    }

    /// The cryptography under TLS, `ring`'s. `Cargo.toml` says why it's this one.
    #[expect(deprecated, reason = "the provider with post-quantum key exchange adds about 2 MB to a program")]
    pub(crate) fn provider() -> rustls::crypto::CryptoProvider {
        rustls::crypto::ring::default_provider()
    }

    /// How connections are made, worked out once: loading what's trusted takes a while. Every
    /// certificate is checked, against what the system trusts and the host's name, with nothing
    /// that turns it off; rustls speaks TLS 1.2 and 1.3 only; and the host's name is sent (SNI).
    pub(super) fn config() -> Result<Arc<ClientConfig>, Failure> {
        static CONFIG: OnceLock<Result<Arc<ClientConfig>, String>> = OnceLock::new();
        CONFIG
            .get_or_init(|| {
                let provider = Arc::new(provider());
                let verifier = rustls_platform_verifier::Verifier::new(Arc::clone(&provider))
                    .map_err(|error| error.to_string())?;
                let config = ClientConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()
                    .map_err(|error| error.to_string())?
                    .dangerous()
                    .with_custom_certificate_verifier(Arc::new(verifier))
                    .with_no_client_auth();
                Ok(Arc::new(config))
            })
            .clone()
            .map_err(Failure::Tls)
    }

    /// A TLS connection read through a buffer. It's only ever seen as a `SecureStream`, so a
    /// program that never asks for TLS links none of this.
    struct Buffered<C>(BufReader<StreamOwned<C, Timed>>)
    where
        StreamOwned<C, Timed>: Read + Write;

    impl<C> Read for Buffered<C>
    where
        StreamOwned<C, Timed>: Read + Write,
    {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(into)
        }
    }

    impl<C> BufRead for Buffered<C>
    where
        StreamOwned<C, Timed>: Read + Write,
    {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            self.0.fill_buf()
        }

        fn consume(&mut self, count: usize) {
            self.0.consume(count);
        }
    }

    impl<C: Send> SecureStream for Buffered<C>
    where
        StreamOwned<C, Timed>: Read + Write,
        C: std::ops::DerefMut<Target = rustls::ConnectionCommon<<C as Handshaking>::Data>> + Handshaking,
    {
        fn socket(&self) -> &TcpStream {
            self.0.get_ref().sock.socket()
        }

        fn be_done_by(&mut self, by: Option<Instant>) {
            self.0.get_mut().sock.be_done_by(by);
        }

        fn say_closing(&mut self) {
            let StreamOwned { conn, sock } = self.0.get_mut();
            say_closing(conn, sock.socket_mut());
        }
    }

    impl<C> Write for Buffered<C>
    where
        StreamOwned<C, Timed>: Read + Write,
    {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.get_mut().write(data)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.0.get_mut().flush()
        }
    }

    /// A raw connection with TLS over it, its handshake done against what the system trusts, in at
    /// most `timeout`. The socket's left blocking, with no timeouts of its own.
    pub(super) fn raw(
        tcp: TcpStream,
        host: &str,
        timeout: Duration,
        waits: Option<Waits<'_>>,
    ) -> Result<Box<dyn SecureStream>, Failure> {
        let config = config_over(&tcp)?;
        handshake(tcp, host, timeout, config, waits)
    }

    /// The server's TLS: what it'll prove itself with, for each connection it takes.
    struct Server(Arc<ServerConfig>);

    /// One connection's TLS on a server, driven over a socket that doesn't block.
    #[cfg_attr(
        not(any(test, feature = "threads")),
        expect(dead_code, reason = "only a served connection uses it, which needs threads")
    )]
    struct Session(ServerConnection);

    /// A server's TLS from its certificate chain and private key, as PEM text.
    pub(crate) fn server(chain: &str, key: &str) -> Result<Arc<dyn TlsServer>, Failure> {
        let unreadable = |what: &str| Failure::Tls(format!("the {what} isn't PEM that can be read"));
        let certificates = CertificateDer::pem_slice_iter(chain.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| unreadable("certificate chain"))?;
        if certificates.is_empty() {
            return Err(unreadable("certificate chain"));
        }
        let private = PrivateKeyDer::from_pem_slice(key.as_bytes()).map_err(|_| unreadable("private key"))?;
        let config = ServerConfig::builder_with_provider(Arc::new(provider()))
            .with_safe_default_protocol_versions()
            .map_err(|error| Failure::Tls(error.to_string()))?
            .with_no_client_auth()
            .with_single_cert(certificates, private)
            .map_err(|error| Failure::Tls(error.to_string()))?;
        Ok(Arc::new(Server(Arc::new(config))))
    }

    impl TlsServer for Server {
        fn session(&self) -> Result<Box<dyn ServerSession>, Failure> {
            let connection = ServerConnection::new(Arc::clone(&self.0))
                .map_err(|error| Failure::Tls(error.to_string()))?;
            Ok(Box::new(Session(connection)))
        }

        fn accepted(
            &self,
            tcp: TcpStream,
            timeout: Duration,
            waits: Option<Waits<'_>>,
        ) -> Result<Box<dyn SecureStream>, Failure> {
            let mut connection = ServerConnection::new(Arc::clone(&self.0))
                .map_err(|error| Failure::Tls(error.to_string()))?;
            let mut tcp = tcp;
            match waits {
                Some(waits) => connection = shake_hands_waiting(connection, &mut tcp, timeout, waits)?,
                None => shake_hands(&mut connection, &mut tcp, (Instant::now() + timeout, timeout))?,
            }
            Ok(Box::new(Buffered(BufReader::new(StreamOwned::new(connection, Timed::new(tcp))))))
        }
    }

    impl ServerSession for Session {
        fn handshake(&mut self, socket: &mut dyn Transport) -> std::io::Result<bool> {
            while self.0.is_handshaking() {
                while self.0.wants_write() {
                    self.0.write_tls(socket)?;
                }
                if !self.0.is_handshaking() {
                    break;
                }
                if self.0.read_tls(socket)? == 0 {
                    return Err(ErrorKind::UnexpectedEof.into());
                }
                self.0.process_new_packets().map_err(std::io::Error::other)?;
            }
            while self.0.wants_write() {
                self.0.write_tls(socket)?;
            }
            Ok(true)
        }

        fn read_onto(
            &mut self,
            socket: &mut dyn Transport,
            into: &mut Vec<u8>,
            count: usize,
        ) -> std::io::Result<usize> {
            let mut chunk = vec![0; count];
            loop {
                match self.0.reader().read(&mut chunk) {
                    Ok(read) => {
                        into.extend_from_slice(chunk.get(..read).unwrap_or_default());
                        return Ok(read);
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                    Err(error) => return Err(error),
                }
                // Alerts and handshake messages go out before it waits for more.
                while self.0.wants_write() {
                    match self.0.write_tls(socket) {
                        Ok(_) => {}
                        Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                        Err(error) => return Err(error),
                    }
                }
                if self.0.read_tls(socket)? == 0 {
                    return Ok(0);
                }
                self.0.process_new_packets().map_err(std::io::Error::other)?;
            }
        }

        fn write_some(&mut self, socket: &mut dyn Transport, data: &[u8]) -> std::io::Result<usize> {
            let taken = self.0.writer().write(data)?;
            while self.0.wants_write() {
                match self.0.write_tls(socket) {
                    Ok(_) => {}
                    // What was taken stays taken: it goes when the socket has room.
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(error) => return Err(error),
                }
            }
            Ok(taken)
        }

        fn wants_write(&self) -> bool {
            self.0.wants_write()
        }

        fn say_closing(&mut self) {
            self.0.send_close_notify();
        }
    }

    /// Drives a handshake on a blocking socket until `deadline`, leaving it with no timeouts.
    ///
    /// It goes one read or write at a time, each waiting only for the time left, as
    /// `shake_hands_waiting` does. rustls's `complete_io` reads until a message is whole, so a
    /// side that drips its part a byte at a time could hold a handshake as long as it liked, each
    /// byte starting the socket's wait again (TLS audit, 2026-11-30: `net.get(timeout=3s)` from
    /// `main` took 32 s).
    fn shake_hands<C>(
        connection: &mut C,
        tcp: &mut TcpStream,
        (deadline, timeout): (Instant, Duration),
    ) -> Result<(), Failure>
    where
        C: std::ops::DerefMut<Target = rustls::ConnectionCommon<<C as Handshaking>::Data>> + Handshaking,
    {
        // The handshake, and then whatever of it is still to send: the last of it is the server's.
        while connection.is_handshaking() || connection.wants_write() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Failure::TimedOut(timeout));
            }
            let stepped = if connection.wants_write() {
                tcp.set_write_timeout(Some(left)).map_err(|error| Failure::of(&error, Some(timeout)))?;
                connection.write_tls(tcp).map(drop)
            } else {
                tcp.set_read_timeout(Some(left)).map_err(|error| Failure::of(&error, Some(timeout)))?;
                match connection.read_tls(tcp) {
                    Ok(0) => Err(ErrorKind::UnexpectedEof.into()),
                    Ok(_) => {
                        let worked = connection
                            .process_new_packets()
                            .map(drop)
                            .map_err(|error| std::io::Error::new(ErrorKind::InvalidData, error));
                        if worked.is_err() {
                            // The alert that says why goes too, if the socket takes it now.
                            drop(connection.write_tls(tcp));
                        }
                        worked
                    }
                    Err(error) => Err(error),
                }
            };
            match stepped {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(handshake_failure(&error, timeout)),
            }
        }
        tcp.set_read_timeout(None).map_err(|error| Failure::of(&error, None))?;
        tcp.set_write_timeout(None).map_err(|error| Failure::of(&error, None))?;
        Ok(())
    }

    /// Drives a handshake on a socket that doesn't block. Wherever it can't go on, `waits` waits
    /// until the socket can take what the handshake has to send, or has more of the other side's
    /// to read, and says true when there's no more waiting to do. No wait here blocks, so a
    /// handshake holds no thread however long the other side takes over it.
    ///
    /// What the other side sent is worked through on a blocking thread, while the task parks.
    /// That's the handshake's arithmetic: a signature made, or a certificate checked against what
    /// the system trusts, which can take the system a while. Done here it would hold the task's
    /// worker, and every task on it. It takes as long as the processor does, whatever the other
    /// side does, so it's no wait a stranger can stretch.
    fn shake_hands_waiting<C>(
        connection: C,
        tcp: &mut TcpStream,
        timeout: Duration,
        waits: Waits<'_>,
    ) -> Result<C, Failure>
    where
        C: std::ops::DerefMut<Target = rustls::ConnectionCommon<<C as Handshaking>::Data>>
            + Handshaking
            + Send
            + 'static,
    {
        let mut connection = connection;
        // The handshake, and then whatever of it is still to send: the last of it is the server's.
        while connection.is_handshaking() || connection.wants_write() {
            let stepped = if connection.wants_write() {
                connection.write_tls(tcp).map(drop)
            } else {
                match connection.read_tls(tcp) {
                    Ok(0) => Err(ErrorKind::UnexpectedEof.into()),
                    Ok(_) => {
                        let (back, worked) = worked_through(connection);
                        connection = back;
                        if worked.is_err() {
                            // The alert that says why goes too, if the socket takes it now.
                            drop(connection.write_tls(tcp));
                        }
                        worked
                    }
                    Err(error) => Err(error),
                }
            };
            match stepped {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    let wanted = if connection.wants_write() { Wanted::ToWrite } else { Wanted::ToRead };
                    if waits(tcp, wanted) {
                        return Err(Failure::TimedOut(timeout));
                    }
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(handshake_failure(&error, timeout)),
            }
        }
        Ok(connection)
    }

    /// `connection` with what it's just read worked through, on a blocking thread while this task
    /// parks.
    fn worked_through<C>(connection: C) -> (C, std::io::Result<()>)
    where
        C: std::ops::DerefMut<Target = rustls::ConnectionCommon<<C as Handshaking>::Data>>
            + Handshaking
            + Send
            + 'static,
    {
        super::super::net::off_thread(move || {
            let mut connection = connection;
            let worked = connection
                .process_new_packets()
                .map(drop)
                .map_err(|error| std::io::Error::new(ErrorKind::InvalidData, error));
            (connection, worked)
        })
    }

    /// A handshake's failure, with a certificate the other side's refused for said in words a
    /// person can act on, rather than rustls's names for them.
    fn handshake_failure(error: &std::io::Error, timeout: Duration) -> Failure {
        use rustls::CertificateError as Wrong;
        let Some(rustls::Error::InvalidCertificate(wrong)) =
            error.get_ref().and_then(|inner| inner.downcast_ref::<rustls::Error>())
        else {
            return failure_of(error, timeout);
        };
        let words = match wrong {
            Wrong::Expired | Wrong::ExpiredContext { .. } => {
                "the server's certificate has expired".to_owned()
            }
            Wrong::NotValidYet | Wrong::NotValidYetContext { .. } => {
                "the server's certificate isn't valid yet".to_owned()
            }
            Wrong::NotValidForName => "the server's certificate isn't for this host".to_owned(),
            Wrong::NotValidForNameContext { expected, .. } => {
                let expected = format!("{expected:?}");
                // rustls shows the name as `DnsName("example.com")`.
                let name = expected.split('"').nth(1).unwrap_or(&expected);
                format!("the server's certificate isn't for `{name}`")
            }
            Wrong::UnknownIssuer => {
                "the server's certificate isn't from an authority this system trusts".to_owned()
            }
            Wrong::Revoked => "the server's certificate has been revoked".to_owned(),
            // One made with `openssl req -x509`, as most made by hand are, which rustls hands on
            // from what checks it as only its name for it.
            Wrong::Other(inner) if inner.0.to_string() == "CaUsedAsEndEntity" => {
                "the server's certificate is an authority's own, as one that signs itself is, where a \
                 server needs one an authority signed for it"
                    .to_owned()
            }
            other => format!("the server's certificate doesn't check out: {other}"),
        };
        Failure::Tls(words)
    }

    /// What a connection's handshake, and its close, need to know of it.
    pub(crate) trait Handshaking {
        type Data;
    }

    impl Handshaking for ClientConnection {
        type Data = rustls::client::ClientConnectionData;
    }

    impl Handshaking for ServerConnection {
        type Data = rustls::server::ServerConnectionData;
    }

    /// `raw`, trusting what `config` does: tests trust a certificate authority of their own.
    pub(crate) fn handshake(
        tcp: TcpStream,
        host: &str,
        timeout: Duration,
        config: Arc<ClientConfig>,
        waits: Option<Waits<'_>>,
    ) -> Result<Box<dyn SecureStream>, Failure> {
        let name = ServerName::try_from(host.to_owned())
            .map_err(|_| Failure::Tls(format!("`{host}` can't be checked against a certificate")))?;
        let mut connection =
            ClientConnection::new(config, name).map_err(|error| Failure::Tls(error.to_string()))?;
        let mut tcp = tcp;
        match waits {
            Some(waits) => connection = shake_hands_waiting(connection, &mut tcp, timeout, waits)?,
            None => shake_hands(&mut connection, &mut tcp, (Instant::now() + timeout, timeout))?,
        }
        Ok(Box::new(Buffered(BufReader::new(StreamOwned::new(connection, Timed::new(tcp))))))
    }

    /// A TCP connection with TLS over it, with its handshake done.
    pub(super) fn wrap(
        tcp: TcpStream,
        host: &str,
        deadline: Instant,
        timeout: Duration,
        waits: Option<Waits<'_>>,
    ) -> Result<Box<dyn Secure>, Failure> {
        let name = ServerName::try_from(host.to_owned())
            .map_err(|_| Failure::Tls(format!("`{host}` can't be checked against a certificate")))?;
        let mut connection = ClientConnection::new(config_over(&tcp)?, name)
            .map_err(|error| Failure::Tls(error.to_string()))?;
        let mut tcp = tcp;
        if let Some(waits) = waits {
            let connection = shake_hands_waiting(connection, &mut tcp, timeout, waits)?;
            return Ok(Box::new(StreamOwned::new(connection, Timed::new(tcp))));
        }
        shake_hands(&mut connection, &mut tcp, (deadline, timeout))?;
        Ok(Box::new(StreamOwned::new(connection, Timed::new(tcp))))
    }
}

#[cfg(test)]
mod tests {
    /// TLS that ends with what it had, then the other side gone without saying it's finished.
    struct CutOff {
        tcp: std::net::TcpStream,
        left: &'static [u8],
    }

    impl Read for CutOff {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            if self.left.is_empty() {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            let count = self.left.len().min(into.len());
            let (now, later) = self.left.split_at(count);
            into[..count].copy_from_slice(now);
            self.left = later;
            Ok(count)
        }
    }

    impl Write for CutOff {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            Ok(data.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl super::Secure for CutOff {
        fn tcp(&self) -> &std::net::TcpStream {
            &self.tcp
        }

        fn be_done_by(&mut self, _by: std::time::Instant) {}
    }

    /// An answer that lasts until the connection closes has only the closing to say it's whole, and
    /// over TLS a closing nobody said was coming may be someone cutting it short.
    #[test]
    fn an_answer_read_to_the_end_fails_if_tls_was_cut_off() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let tcp = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let mut stream = super::Stream::Secure(Box::new(CutOff { tcp, left: b"half of an answ" }));
        let timeout = Duration::from_secs(5);
        let mut reader = super::Reader {
            stream: &mut stream,
            held: Vec::new(),
            filled: 0,
            zeroed: 0,
            at: 0,
            deadline: std::time::Instant::now() + timeout,
            timeout,
            cut_off: false,
            head_bytes: 0,
            last_line: 0,
            looked_at: 0,
            most_body: super::MOST_BODY,
            parks: false,
        };
        assert!(matches!(reader.all(), Err(Failure::Tls(_))));
    }

    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    /// A server's answer that comes one byte to each read, as a slow or hostile one sends it.
    struct Trickle {
        tcp: std::net::TcpStream,
        left: Vec<u8>,
        at: usize,
    }

    impl Read for Trickle {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            let (Some(byte), Some(first)) = (self.left.get(self.at), into.first_mut()) else { return Ok(0) };
            *first = *byte;
            self.at += 1;
            Ok(1)
        }
    }

    impl Write for Trickle {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            Ok(data.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl super::Secure for Trickle {
        fn tcp(&self) -> &std::net::TcpStream {
            &self.tcp
        }

        fn be_done_by(&mut self, _by: std::time::Instant) {}
    }

    /// A response's status and headers, or why they couldn't be read.
    type Head = Result<(i64, Vec<(String, String)>), Failure>;

    /// The head of `answer`, read a byte at a time, how many bytes finding its lines looked at, and
    /// how many bytes of room for its reads were zeroed.
    fn head_read_slowly(answer: Vec<u8>) -> (Head, usize, usize) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let tcp = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let mut stream = super::Stream::Secure(Box::new(Trickle { tcp, left: answer, at: 0 }));
        // What's read is counted, not timed, so the deadline is only a guard. Under Miri, which
        // runs these hundreds of times slower, a head a byte at a time took past 30 s.
        let timeout = Duration::from_secs(if cfg!(miri) { 3_600 } else { 30 });
        let mut reader = super::Reader {
            stream: &mut stream,
            held: Vec::new(),
            filled: 0,
            zeroed: 0,
            at: 0,
            deadline: std::time::Instant::now() + timeout,
            timeout,
            cut_off: false,
            head_bytes: 0,
            last_line: 0,
            looked_at: 0,
            most_body: super::MOST_BODY,
            parks: false,
        };
        let head = super::read_head(&mut reader);
        (head, reader.looked_at, reader.zeroed)
    }

    /// A head of `count` headers, each about 55 bytes.
    fn head_of(count: usize) -> Vec<u8> {
        let mut answer = b"HTTP/1.1 200 OK\r\n".to_vec();
        for n in 0..count {
            answer.extend_from_slice(format!("x-header-{n}: {}\r\n", "v".repeat(40)).as_bytes());
        }
        answer.extend_from_slice(b"\r\n");
        answer
    }

    /// A head that comes a byte at a time is looked through once, not once for each byte that
    /// came: the work is counted, so a slow machine can't make this pass or fail. Under Miri, 20
    /// headers: when each read cleared a 16 KB chunk to read into, 999 a byte at a time were a
    /// billion writes, past what Miri runs in its time.
    #[test]
    fn a_head_sent_a_byte_at_a_time_is_looked_at_once() {
        let count = if cfg!(miri) { 20 } else { 999 };
        let answer = head_of(count);
        let size = answer.len();
        let (head, looked_at, _) = head_read_slowly(answer);
        let (status, headers) = head.ok().unwrap();
        assert_eq!((status, headers.len()), (200, count));
        // Each byte once. Looking from the start of the line on each byte, as before, looked at
        // about 30 times as many.
        assert_eq!(looked_at, size);
    }

    /// A head that comes a byte at a time has room for its reads zeroed once, as it first needs
    /// it: no more than the head and one read's room, however many reads it took. Each read once
    /// went into a 16 KB chunk zeroed for it, so this head of about 55 KB, read in as many reads,
    /// had about 900 MB zeroed.
    #[test]
    fn a_head_sent_a_byte_at_a_time_has_room_zeroed_for_it_once() {
        let count = if cfg!(miri) { 20 } else { 999 };
        let answer = head_of(count);
        let size = answer.len();
        let (head, _, zeroed) = head_read_slowly(answer);
        assert_eq!(head.ok().map(|(status, headers)| (status, headers.len())), Some((200, count)));
        assert!(zeroed <= size + super::READ_BYTES, "{zeroed} bytes zeroed for a head of {size}");
    }

    /// A head with more headers, or a longer line, than any real server sends is refused.
    #[test]
    #[cfg_attr(
        miri,
        ignore = "its inputs are the limits, 1,000 headers and a 100 KB line, which Miri didn't get through in 30 minutes, even in 4 KB pieces"
    )]
    fn a_head_past_its_limits_is_refused() {
        let head_of = |count: usize, line: usize| {
            let mut answer = b"HTTP/1.1 200 OK\r\n".to_vec();
            for n in 0..count {
                answer.extend_from_slice(format!("x-{n}: v\r\n").as_bytes());
            }
            answer.extend_from_slice(format!("x-long: {}\r\n\r\n", "v".repeat(line)).as_bytes());
            head_read_slowly(answer).0
        };
        assert_eq!(head_of(999, 10).ok().map(|(_, headers)| headers.len()), Some(1000));
        let Err(Failure::Other(many)) = head_of(1000, 10) else {
            panic!("a thousand and one headers were read")
        };
        assert_eq!(many, "the server sent more than 1,000 headers");
        assert!(head_of(0, 100 * 1024 - 20).is_ok());
        let Err(Failure::Other(long)) = head_of(0, 100 * 1024) else {
            panic!("a line past the most was read")
        };
        assert_eq!(long, "a line the server sent is longer than 102,400 bytes");
        // Lines within the most a line may be, coming to `size` bytes with the head's other lines.
        let lines_to = |size: usize| {
            let mut answer = b"HTTP/1.1 200 OK\r\n".to_vec();
            while size - answer.len() > 60_000 {
                answer.extend_from_slice(format!("x-a: {}\r\n", "v".repeat(50_000)).as_bytes());
            }
            let left = size - answer.len() - "x-a: \r\n\r\n".len();
            answer.extend_from_slice(format!("x-a: {}\r\n\r\n", "v".repeat(left)).as_bytes());
            assert_eq!(answer.len(), size);
            head_read_slowly(answer).0
        };
        assert!(lines_to(1_048_576).is_ok());
        let Err(Failure::Other(much)) = lines_to(1_048_577) else { panic!("a head past the most was read") };
        assert_eq!(much, "the server sent too much before the response's body");
    }

    use super::super::net::Failure;
    use super::{Answer, Request, Url, parse_url, percent_encoded, redirected, send, with_params};

    /// A server on a port of its own that gives each connection the next of `answers`, and gives
    /// back the port and what it was asked, once it's answered them all.
    fn serving(answers: Vec<String>) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let done = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for answer in answers {
                let (mut conn, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut chunk = [0; 4096];
                while !has_whole_request(&request) {
                    let read = conn.read(&mut chunk).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(chunk.get(..read).unwrap());
                }
                asked.push(String::from_utf8_lossy(&request).into_owned());
                conn.write_all(answer.as_bytes()).unwrap();
            }
            asked
        });
        (port, done)
    }

    /// Whether a request's head has come, and as much of its body as its head says.
    fn has_whole_request(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else { return false };
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "))
            .map_or(0, |length| length.parse::<usize>().unwrap());
        body.len() >= length
    }

    fn get(url: String) -> Result<Answer, Failure> {
        // These tests are of what comes back, not of a timeout, so it is only a guard. Under Miri,
        // which runs them hundreds of times slower, eleven connections for ten redirects took past
        // 5 s.
        let timeout = Duration::from_secs(if cfg!(miri) { 3_600 } else { 5 });
        send(&Request {
            method: "GET".to_owned(),
            url,
            params: Vec::new(),
            headers: Vec::new(),
            body: Vec::new(),
            timeout,
            most_body: super::MOST_BODY,
            hosts: None,
        })
    }

    /// A server that answers one request with `head`, then sends `piece` again and again until
    /// the client hangs up.
    fn streaming_forever(head: &'static str, piece: &'static [u8]) -> (u16, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let done = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = conn.read(&mut request);
            if conn.write_all(head.as_bytes()).is_err() {
                return;
            }
            while conn.write_all(piece).is_ok() {}
        });
        (port, done)
    }

    #[test]
    fn a_response_body_past_most_body_fails_however_it_comes() {
        let x = &[b'x'; 16 * 1024][..];
        let chunk: &'static [u8] =
            Box::leak(format!("4000\r\n{}\r\n", "x".repeat(0x4000)).into_bytes().into_boxed_slice());
        for (head, piece) in [
            // Read until the server hangs up, which it never does.
            ("HTTP/1.1 200 OK\r\n\r\n", x),
            // Chunks that never end.
            ("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n", chunk),
            // A length far past the most, refused before any of it's read.
            ("HTTP/1.1 200 OK\r\nContent-Length: 1099511627776\r\n\r\n", x),
        ] {
            let (port, done) = streaming_forever(head, piece);
            // What fails is the body's length, not its time, so the timeout is only a guard. Under
            // Miri, which runs this hundreds of times slower, a mebibyte read took past 30 s.
            let timeout = Duration::from_secs(if cfg!(miri) { 3_600 } else { 30 });
            let failed = send(&Request {
                method: "GET".to_owned(),
                url: format!("http://127.0.0.1:{port}/"),
                params: Vec::new(),
                headers: Vec::new(),
                body: Vec::new(),
                timeout,
                most_body: 1 << 20,
                hosts: None,
            });
            let Err(Failure::Other(reason)) = failed else {
                panic!("{head}: {:?}", failed.map(|answer| answer.body.len()));
            };
            assert_eq!(
                reason,
                "the response's body is longer than 1,048,576 bytes: give `most_body=` a bigger number if it needs one",
                "{head}"
            );
            done.join().unwrap();
        }
    }

    /// A body read until the server hangs up is held to `most_body=` however it came, all in the
    /// read that found the head among it: within it, it's read whole, and a byte past it fails.
    #[test]
    fn a_body_read_to_the_end_with_its_head_is_held_to_most_body() {
        for (length, fits) in [(64, true), (65, false), (74, false)] {
            let (port, done) = serving(vec![format!("HTTP/1.1 200 OK\r\n\r\n{}", "x".repeat(length))]);
            let got = send(&Request {
                method: "GET".to_owned(),
                url: format!("http://127.0.0.1:{port}/"),
                params: Vec::new(),
                headers: Vec::new(),
                body: Vec::new(),
                timeout: Duration::from_secs(10),
                most_body: 64,
                hosts: None,
            });
            done.join().unwrap();
            if fits {
                assert_eq!(got.map(|answer| answer.body.len()).ok(), Some(length), "{length} bytes");
                continue;
            }
            let Err(Failure::Other(reason)) = got else {
                panic!("{length} bytes: {:?}", got.map(|answer| answer.body.len()));
            };
            assert_eq!(
                reason,
                "the response's body is longer than 64 bytes: give `most_body=` a bigger number if it needs one",
                "{length} bytes"
            );
        }
    }

    /// The client always checks certificates and names the host it wants in its first message
    /// (SNI), so a server holding several sites gives the right one's certificate.
    #[test]
    fn the_client_names_the_host_it_wants() {
        let config = super::tls::config().ok().unwrap();
        assert!(config.enable_sni);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let heard = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut hello = vec![0; 4096];
            let read = conn.read(&mut hello).unwrap();
            hello.truncate(read);
            hello
        });
        let tcp = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let timeout = Duration::from_secs(10);
        let got =
            super::tls::wrap(tcp, "fennec.localhost", std::time::Instant::now() + timeout, timeout, None);
        assert!(got.is_err(), "a server that hung up let the handshake through");
        let hello = heard.join().unwrap();
        assert!(hello.windows(16).any(|part| part == b"fennec.localhost"), "the hello didn't name the host");
    }

    /// A request from a `Net` given hosts goes only to them, and a redirect to another is refused
    /// rather than followed.
    #[test]
    fn a_request_held_to_hosts_refuses_a_redirect_elsewhere() {
        let (port, done) = serving(vec![format!(
            "HTTP/1.1 302 Found\r\nlocation: http://localhost:{}/stolen\r\ncontent-length: 0\r\n\r\n",
            1
        )]);
        let ask = |url: String| {
            send(&Request {
                method: "GET".to_owned(),
                url,
                params: Vec::new(),
                headers: Vec::new(),
                body: Vec::new(),
                timeout: Duration::from_secs(5),
                most_body: super::MOST_BODY,
                hosts: Some(vec!["127.0.0.1".to_owned()]),
            })
        };
        let Err(Failure::Denied(reason)) = ask(format!("http://127.0.0.1:{port}/a")) else {
            panic!("the redirect elsewhere was followed")
        };
        assert_eq!(reason, "`http://localhost:1/stolen` is outside what this Net can reach: `127.0.0.1`");
        done.join().unwrap();
        // A URL elsewhere is refused before anything's sent.
        let Err(Failure::Denied(first)) = ask("http://example.com/".to_owned()) else {
            panic!("it was sent")
        };
        assert!(first.starts_with("`http://example.com/` is outside"), "{first}");
    }

    #[test]
    fn a_response_ends_by_its_length_by_its_chunks_or_when_the_server_hangs_up() {
        for answer in [
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhe\r\n3;x=y\r\nllo\r\n0\r\nTrailer: z\r\n\r\n",
            "HTTP/1.1 200 OK\r\n\r\nhello",
            "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello",
        ] {
            let (port, done) = serving(vec![answer.to_owned()]);
            let got = get(format!("http://127.0.0.1:{port}/a")).ok().unwrap();
            assert_eq!((got.status, got.body.as_slice()), (200, &b"hello"[..]), "{answer}");
            done.join().unwrap();
        }
    }

    #[test]
    fn a_length_or_chunk_size_is_digits_alone_and_two_lengths_agree() {
        for (answer, why) in [
            ("HTTP/1.1 200 OK\r\nContent-Length: +5\r\n\r\nhello", "`+5` isn't the length of a response"),
            ("HTTP/1.1 200 OK\r\nContent-Length: 5 5\r\n\r\nhello", "`5 5` isn't the length of a response"),
            (
                "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\nhello!",
                "the server sent two content-lengths that differ",
            ),
            (
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n+5\r\nhello\r\n0\r\n\r\n",
                "`+5` isn't the size of a chunk",
            ),
            (
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0x5\r\nhello\r\n0\r\n\r\n",
                "`0x5` isn't the size of a chunk",
            ),
        ] {
            let (port, done) = serving(vec![answer.to_owned()]);
            let Err(Failure::Other(reason)) = get(format!("http://127.0.0.1:{port}/a")) else {
                panic!("{answer} was taken")
            };
            assert_eq!(reason, why, "{answer}");
            done.join().unwrap();
        }
        // The same length twice is one length, and a coding that isn't chunked last runs to the end.
        for answer in [
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 5\r\n\r\nhello",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunkedx\r\n\r\nhello",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, CHUNKED\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
        ] {
            let (port, done) = serving(vec![answer.to_owned()]);
            let got = get(format!("http://127.0.0.1:{port}/a")).ok().unwrap();
            assert_eq!(got.body.as_slice(), &b"hello"[..], "{answer}");
            done.join().unwrap();
        }
    }

    #[test]
    fn a_status_is_taken_only_from_a_status_line() {
        for line in ["HTTP/1.1 200 OK", "HTTP/1.0 599", "HTTP/1.1\t100  Continue", " HTTP/1.1 404"] {
            assert!(super::status_of(line).is_some(), "{line:?}");
        }
        for line in [
            "HTTP/1.\t1 200",
            "HTTP/1 0",
            "HTTP/1.1 999 Odd",
            "HTTP/1.1 099 Odd",
            "HTTP/1.1 0200 OK",
            "HTTP/1.1 20 OK",
            "HTTP/1.1 +20 OK",
            "HTTP/1.1x 200",
            "HTTP/2 200",
            "HTTP/1.12 200",
            "ICY 200 OK",
            "HTTP/1.1",
        ] {
            assert_eq!(super::status_of(line), None, "{line:?}");
        }
    }

    #[test]
    fn an_error_status_is_an_answer_and_a_cut_off_body_is_a_failure() {
        let (port, done) = serving(vec![
            "HTTP/1.1 404 Not Found\r\nX-Why: GONE\r\nContent-Length: 2\r\n\r\nno".to_owned(),
            "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nshort".to_owned(),
            "nonsense\r\n\r\n".to_owned(),
            "HTTP/1.1 204 No Content\r\nContent-Length: 9\r\n\r\n".to_owned(),
        ]);
        let url = format!("http://127.0.0.1:{port}/");
        let missing = get(url.clone()).ok().unwrap();
        assert_eq!(missing.status, 404);
        assert_eq!(
            missing.headers,
            [("x-why".to_owned(), "GONE".to_owned()), ("content-length".to_owned(), "2".to_owned())]
        );
        assert!(matches!(get(url.clone()), Err(Failure::Closed)));
        assert!(matches!(get(url.clone()), Err(Failure::Other(why)) if why.contains("isn't HTTP")));
        assert_eq!(get(url).ok().unwrap().status, 204);
        done.join().unwrap();
    }

    #[test]
    fn a_request_says_what_it_was_given() {
        let (port, done) = serving(vec!["HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_owned()]);
        let answer = send(&Request {
            method: "POST".to_owned(),
            url: format!("http://127.0.0.1:{port}/a?b=1"),
            params: vec![("q".to_owned(), "x y".to_owned())],
            headers: vec![
                ("X-Mine".to_owned(), "yes".to_owned()),
                ("Accept".to_owned(), "text/plain".to_owned()),
            ],
            body: b"data".to_vec(),
            timeout: Duration::from_secs(5),
            most_body: super::MOST_BODY,
            hosts: None,
        });
        assert_eq!(answer.ok().unwrap().status, 200);
        let asked = done.join().unwrap();
        let asked = asked.first().unwrap();
        assert!(asked.starts_with("POST /a?b=1&q=x%20y HTTP/1.1\r\n"), "{asked}");
        assert!(asked.contains(&format!("Host: 127.0.0.1:{port}\r\n")), "{asked}");
        assert!(asked.contains("X-Mine: yes\r\n"), "{asked}");
        assert!(asked.contains("Accept: text/plain\r\n") && !asked.contains("Accept: */*"), "{asked}");
        assert!(asked.contains("User-Agent: fennec\r\n"), "{asked}");
        assert!(asked.contains("Content-Length: 4\r\n"), "{asked}");
        assert!(asked.ends_with("\r\n\r\ndata"), "{asked}");
    }

    /// A caller's `host` stands in for the client's own, and its framing headers are left out, so a
    /// handler handing a request on with its headers sends one host, one length and one
    /// `connection` (HTTP audit, 2026-11-29). Before, both went out, with lengths that differed.
    #[test]
    fn a_request_sends_one_host_and_its_own_framing() {
        let (port, done) = serving(vec!["HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_owned()]);
        let given = [
            ("host", "public.example"),
            ("content-length", "2"),
            ("Transfer-Encoding", "chunked"),
            ("connection", "keep-alive"),
            ("x-real", "1"),
        ];
        let answer = send(&Request {
            method: "POST".to_owned(),
            url: format!("http://127.0.0.1:{port}/"),
            params: Vec::new(),
            headers: given.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect(),
            body: b"hello".to_vec(),
            timeout: Duration::from_secs(5),
            most_body: super::MOST_BODY,
            hosts: None,
        });
        assert_eq!(answer.ok().unwrap().status, 200);
        let asked = done.join().unwrap();
        let asked = asked.first().unwrap();
        assert_eq!(
            asked,
            "POST / HTTP/1.1\r\nHost: public.example\r\nx-real: 1\r\nUser-Agent: fennec\r\nAccept: */*\r\n\
             Content-Length: 5\r\nConnection: close\r\n\r\nhello"
        );
    }

    /// A header whose value would start a line of its own is refused before any connection is
    /// tried: nothing listens on port 1, so a refusal that came only from connecting would say
    /// so instead. A name that isn't one is refused the same way, and so is a control character.
    #[test]
    fn a_header_cant_smuggle_in_another_line() {
        let refused = |name: &str, value: &str| {
            let answer = send(&Request {
                method: "GET".to_owned(),
                url: "http://127.0.0.1:1/".to_owned(),
                params: Vec::new(),
                headers: vec![(name.to_owned(), value.to_owned())],
                body: Vec::new(),
                timeout: Duration::from_millis(200),
                most_body: super::MOST_BODY,
                hosts: None,
            });
            match answer {
                Err(Failure::Other(why)) => why,
                Err(other) => format!("{other:?}"),
                Ok(_) => "an answer".to_owned(),
            }
        };
        let said = "the header `X` has a line break or `:` in it";
        assert_eq!(refused("X", "a\r\nEvil: b"), said);
        assert_eq!(refused("X", "a\nEvil: b"), said);
        assert_eq!(refused("X", "a\u{7f}"), said);
        assert_eq!(refused("Evil: b\r\nX", "a"), "the header `Evil: b\\r\\nX` has a line break or `:` in it");
        // A good header gets as far as connecting, which fails on its own terms.
        assert!(!refused("X", "a").contains("header"));
    }

    #[test]
    fn a_redirect_is_followed_and_turns_a_post_into_a_get_unless_it_says_not_to() {
        let (port, done) = serving(vec![
            "HTTP/1.1 302 Found\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n".to_owned(),
            "HTTP/1.1 307 Temporary\r\nLocation: c\r\nContent-Length: 0\r\n\r\n".to_owned(),
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_owned(),
        ]);
        let answer = send(&Request {
            method: "POST".to_owned(),
            url: format!("http://127.0.0.1:{port}/a"),
            params: Vec::new(),
            headers: vec![("Authorization".to_owned(), "secret".to_owned())],
            body: b"data".to_vec(),
            timeout: Duration::from_secs(5),
            most_body: super::MOST_BODY,
            hosts: None,
        });
        assert_eq!(answer.ok().unwrap().body, b"ok");
        let asked = done.join().unwrap();
        assert!(asked.first().unwrap().starts_with("POST /a "));
        assert!(asked.get(1).unwrap().starts_with("GET /b "));
        assert!(asked.get(2).unwrap().starts_with("GET /c "));
        // The same host keeps what says who's asking.
        assert!(asked.get(2).unwrap().contains("Authorization: secret"));
    }

    /// A redirect's `Location` is read as a URL reference: `//host/path` is another host on the same
    /// scheme, a `://` in a query doesn't make a path a whole URL, a fragment isn't sent, and a byte
    /// past 127 is escaped (HTTP audit, 2026-11-29). Before, `//host/path` was asked for as a path
    /// on this host, and the rest went out as they were.
    #[test]
    fn a_redirect_goes_where_its_location_says() {
        let from = parse_url("http://here:8/a/b?q=1").ok().unwrap();
        let secure = parse_url("https://here/a").ok().unwrap();
        for (location, wanted) in [
            ("//there:9/p?x=1", "http://there:9/p?x=1"),
            ("/c?next=http://evil/", "http://here:8/c?next=http://evil/"),
            ("c#part", "http://here:8/a/c"),
            ("/caf\u{e9}", "http://here:8/caf%C3%A9"),
            ("https://other/x", "https://other/x"),
        ] {
            assert_eq!(redirected(&from, location), wanted, "{location}");
        }
        assert_eq!(redirected(&secure, "//there/p"), "https://there/p");
    }

    #[test]
    fn a_redirect_to_another_host_leaves_behind_what_says_who_is_asking() {
        let (there, there_done) = serving(vec!["HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_owned()]);
        let (port, done) = serving(vec![format!(
            "HTTP/1.1 301 Moved\r\nLocation: http://localhost:{there}/\r\nContent-Length: 0\r\n\r\n"
        )]);
        let answer = send(&Request {
            method: "GET".to_owned(),
            url: format!("http://127.0.0.1:{port}/"),
            params: Vec::new(),
            headers: vec![
                ("Authorization".to_owned(), "secret".to_owned()),
                ("User-Agent".to_owned(), "kept".to_owned()),
            ],
            body: Vec::new(),
            timeout: Duration::from_secs(5),
            most_body: super::MOST_BODY,
            hosts: None,
        });
        assert_eq!(answer.ok().unwrap().status, 200);
        done.join().unwrap();
        let asked = there_done.join().unwrap();
        assert!(!asked.first().unwrap().contains("secret"), "{asked:?}");
        assert!(asked.first().unwrap().contains("User-Agent: kept"), "{asked:?}");
    }

    /// A server listening only on `127.0.0.1`, asked as `localhost` with a short timeout, answers
    /// on every system. Windows looks `localhost` up as `::1` first, and refuses a connect there
    /// only after about 2 seconds, which used to take all of a 1 second timeout before `127.0.0.1`
    /// was tried.
    #[test]
    #[cfg_attr(
        miri,
        ignore = "it checks a connection to `localhost` fits in a 1 s timeout, a time Miri, hundreds of times slower, can't keep to"
    )]
    fn localhost_reaches_a_server_on_127_0_0_1_alone_within_a_short_timeout() {
        let (port, done) = serving(vec!["HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello".to_owned()]);
        let answer = send(&Request {
            method: "GET".to_owned(),
            url: format!("http://localhost:{port}/"),
            params: Vec::new(),
            headers: Vec::new(),
            body: Vec::new(),
            timeout: Duration::from_secs(1),
            most_body: super::MOST_BODY,
            hosts: None,
        });
        let got = answer.ok().unwrap();
        assert_eq!((got.status, got.body.as_slice()), (200, &b"hello"[..]));
        done.join().unwrap();
    }

    /// Ten redirects, each connecting to `localhost` again, reach a server listening only on
    /// `127.0.0.1` within a 1 second timeout. The address that answered is tried first the next
    /// time, so on Windows only the first connection pays `::1`'s short try.
    #[test]
    #[cfg_attr(
        miri,
        ignore = "it checks ten redirects fit in a 1 s timeout, a time Miri, hundreds of times slower, can't keep to"
    )]
    fn a_chain_of_redirects_to_localhost_keeps_within_a_short_timeout() {
        let again = "HTTP/1.1 302 Found\r\nLocation: /again\r\nContent-Length: 0\r\n\r\n".to_owned();
        let mut answers = vec![again; 10];
        answers.push("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello".to_owned());
        let (port, done) = serving(answers);
        let answer = send(&Request {
            method: "GET".to_owned(),
            url: format!("http://localhost:{port}/"),
            params: Vec::new(),
            headers: Vec::new(),
            body: Vec::new(),
            timeout: Duration::from_secs(1),
            most_body: super::MOST_BODY,
            hosts: None,
        });
        let got = answer.ok().unwrap();
        assert_eq!((got.status, got.body.as_slice()), (200, &b"hello"[..]));
        assert_eq!(done.join().unwrap().len(), 11);
    }

    /// Another port on the same host is another site, as far as who's asking goes.
    #[test]
    fn a_redirect_to_another_port_leaves_behind_every_header_but_the_harmless() {
        let (there, there_done) = serving(vec!["HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_owned()]);
        let (port, done) = serving(vec![format!(
            "HTTP/1.1 301 Moved\r\nLocation: http://127.0.0.1:{there}/\r\nContent-Length: 0\r\n\r\n"
        )]);
        let answer = send(&Request {
            method: "GET".to_owned(),
            url: format!("http://127.0.0.1:{port}/"),
            params: Vec::new(),
            headers: vec![
                ("Authorization".to_owned(), "secret".to_owned()),
                ("X-Api-Key".to_owned(), "also-secret".to_owned()),
                ("Accept".to_owned(), "text/plain".to_owned()),
            ],
            body: Vec::new(),
            timeout: Duration::from_secs(5),
            most_body: super::MOST_BODY,
            hosts: None,
        });
        assert_eq!(answer.ok().unwrap().status, 200);
        done.join().unwrap();
        let asked = there_done.join().unwrap();
        let request = asked.first().unwrap();
        assert!(!request.contains("secret"), "{asked:?}");
        assert!(request.contains("Accept: text/plain"), "{asked:?}");
    }

    /// A name and password in a URL are refused, and the message doesn't repeat them.
    #[test]
    fn a_url_with_a_password_in_it_is_not_repeated_in_the_failure() {
        for url in ["http://me:hunter2@example.com/", "ftp://me:hunter2@example.com/"] {
            let failed = parse_url(url).err().map(|failure| match failure {
                Failure::Other(why) => why,
                _ => String::new(),
            });
            let why = failed.unwrap();
            assert!(!why.contains("hunter2"), "{why}");
            assert!(why.contains("example.com"), "{why}");
        }
    }

    #[test]
    fn redirects_stop_after_ten() {
        let moved = "HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 0\r\n\r\n".to_owned();
        let (port, done) = serving(vec![moved; 11]);
        assert!(matches!(
            get(format!("http://127.0.0.1:{port}/")),
            Err(Failure::Other(why)) if why.contains("redirects more than 10 times")
        ));
        assert_eq!(done.join().unwrap().len(), 11);
    }

    /// What would start a line of its own on the wire is refused before anything's connected to:
    /// port 1 has nothing listening, so getting past the check says `Refused`.
    #[test]
    fn a_line_break_never_reaches_the_wire() {
        let asked = |method: &str, url: &str, headers: Vec<(String, String)>| {
            send(&Request {
                method: method.to_owned(),
                url: url.to_owned(),
                params: Vec::new(),
                headers,
                body: Vec::new(),
                timeout: Duration::from_secs(5),
                most_body: super::MOST_BODY,
                hosts: None,
            })
        };
        let plain = "http://127.0.0.1:1/";
        assert!(matches!(asked("GET", plain, Vec::new()), Err(Failure::Refused(..))));
        let injected = "http://127.0.0.1:1/a\r\nX-Injected: 1";
        assert!(matches!(asked("GET", injected, Vec::new()), Err(Failure::Other(_))), "the URL");
        assert!(matches!(asked("GET /x", plain, Vec::new()), Err(Failure::Other(_))), "the method");
        assert!(matches!(asked("GE\rT", plain, Vec::new()), Err(Failure::Other(_))), "the method");
    }

    #[test]
    fn nothing_coming_gives_up_at_the_timeout() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let answer = send(&Request {
            method: "GET".to_owned(),
            url: format!("http://127.0.0.1:{port}/"),
            params: Vec::new(),
            headers: Vec::new(),
            body: Vec::new(),
            timeout: Duration::from_millis(50),
            most_body: super::MOST_BODY,
            hosts: None,
        });
        assert!(matches!(answer, Err(Failure::TimedOut(after)) if after == Duration::from_millis(50)));
        drop(listener);
    }

    #[test]
    fn nothing_listening_is_refused_and_no_such_host_is_not_found() {
        assert!(
            matches!(get("http://127.0.0.1:1/".to_owned()), Err(Failure::Refused(host, 1)) if host == "127.0.0.1")
        );
        assert!(matches!(get("http://no-such-host.invalid/".to_owned()), Err(Failure::NotFound(_))));
    }

    /// TLS can't reach a server that doesn't speak it, and says so rather than sending anything.
    #[test]
    fn tls_with_a_server_that_doesnt_speak_it_fails_as_tls() {
        super::use_tls();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let done = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            conn.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").unwrap();
            // Held open until the client gives up, so it reads the answer rather than a reset,
            // which Windows reports first when a socket closes with the client's hello unread.
            let _ = conn.read_to_end(&mut Vec::new());
        });
        let answer = get(format!("https://localhost:{port}/"));
        done.join().unwrap();
        assert!(matches!(answer, Err(Failure::Tls(_))));
    }

    fn url(text: &str) -> Url {
        parse_url(text).ok().unwrap()
    }

    #[test]
    fn a_url_gives_its_parts() {
        let plain = Url { secure: false, host: "a.com".to_owned(), port: 80, target: "/".to_owned() };
        assert_eq!(url("http://a.com"), plain);
        assert_eq!(url("HTTP://a.com/"), plain);
        assert_eq!(url("http://a.com#top"), plain);
        assert_eq!(url("https://a.com/x/y?z=1#top").target, "/x/y?z=1");
        assert_eq!(url("https://a.com?z=1").target, "/?z=1");
        assert_eq!(url("https://a.com").port, 443);
        assert_eq!(url("http://a.com:8080/").port, 8080);
        assert_eq!(url("http://[::1]:8080/").host, "::1");
        assert_eq!(url("http://[::1]/").port, 80);
        for bad in
            ["a.com", "ftp://a.com", "http://", "http://a.com:port/", "http://u:p@a.com/", "http://[::1/"]
        {
            assert!(parse_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn params_go_on_the_end_written_as_a_url_holds_them() {
        assert_eq!(percent_encoded("a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(percent_encoded("a b/é"), "a%20b%2F%C3%A9");
        let params = [("q".to_owned(), "a b".to_owned()), ("n".to_owned(), "1".to_owned())];
        assert_eq!(with_params("http://a.com/x", &params), "http://a.com/x?q=a%20b&n=1");
        assert_eq!(with_params("http://a.com/x?y=2", &params), "http://a.com/x?y=2&q=a%20b&n=1");
        assert_eq!(with_params("http://a.com/x", &[]), "http://a.com/x");
    }

    #[test]
    fn a_redirect_goes_from_where_the_request_was() {
        let from = url("https://a.com/x/y?z=1");
        assert_eq!(redirected(&from, "http://b.com/w"), "http://b.com/w");
        assert_eq!(redirected(&from, "/w"), "https://a.com:443/w");
        assert_eq!(redirected(&from, "w"), "https://a.com:443/x/w");
        assert_eq!(redirected(&url("http://[::1]:81/"), "/w"), "http://[::1]:81/w");
    }
}
