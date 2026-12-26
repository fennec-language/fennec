//! Capabilities narrowed with `only`: a `Process` that can run only the programs named, and an
//! `Fs` that reaches only what's inside the folders named. An `Fs` narrowed with `read_only`
//! changes nothing, and a `Net` narrowed with `client`, `server` or `hosts` only connects out,
//! only listens, or reaches only the hosts named. Narrowing again only takes more away. Something outside what's allowed fails the way the capability fails, with a
//! `ProcessError` or an `IoError` value that says what was allowed, rather than stopping the
//! program. Folders are compared by their paths with `.` and `..` worked out, so a path can't
//! climb out of its folder by naming its parent, and again with every link followed, so a link
//! inside a folder can't lead out of it. On the real file system, what an `Fs` narrowed to a
//! folder then does goes through a handle held on that folder, by names beneath it, so nothing
//! swapped in between the check and the work can lead out either.

use std::rc::Rc;

use fennec_syntax::{Diagnostic, Span};

use crate::stdlib::fs::{Databases, NoDatabases, WithDatabases, path_text};
use crate::value::{Capability, Value};

#[derive(Debug, PartialEq)]
pub(crate) struct Limited {
    pub(crate) capability: Capability,
    /// The programs a `Process` may run, the folders an `Fs` may reach, as absolute paths, or
    /// the hosts a `Net` may reach, with the marks below among them. A mark starts with a NUL,
    /// which no path, program or host has, so a list of text is all native code keeps.
    pub(crate) allowed: Vec<Rc<str>>,
}

/// An `Fs` or `Net` narrowed in what it may do, but not to folders or hosts.
pub(crate) const EVERYWHERE: &str = "\0everywhere";
/// An `Fs` that only reads.
pub(crate) const READ_ONLY: &str = "\0read-only";
/// A `Net` that only connects out.
pub(crate) const CLIENT: &str = "\0client";
/// A `Net` that only listens.
pub(crate) const SERVER: &str = "\0server";

impl Limited {
    pub(crate) fn to(capability: Capability, allowed: Vec<Rc<str>>) -> Value {
        Value::Limited(Rc::new(Limited { capability, allowed }))
    }

    /// Whether it carries `mark`.
    pub(crate) fn has(&self, mark: &str) -> bool {
        self.allowed.iter().any(|item| &**item == mark)
    }

    /// The programs, folders or hosts it names, without its marks.
    pub(crate) fn named(&self) -> impl Iterator<Item = &Rc<str>> {
        self.allowed.iter().filter(|item| !item.starts_with('\0'))
    }

    /// Its marks.
    fn marks(&self) -> impl Iterator<Item = Rc<str>> + '_ {
        self.allowed.iter().filter(|item| item.starts_with('\0')).cloned()
    }

    /// What's allowed, for a message: "`git` or `ls`", or "nothing".
    fn listed(&self) -> String {
        if self.has(EVERYWHERE) {
            return "everything".to_owned();
        }
        let names: Vec<String> = self.named().map(|name| format!("`{}`", whole_folder(name))).collect();
        if names.is_empty() {
            return "nothing".to_owned();
        }
        names.join(" or ")
    }
}

/// Between the parts of what a narrowed `Fs` keeps for a folder it was narrowed to again:
/// `written\0outer\0below`. No path holds a NUL, as `only` refuses one, and a mark starts with one,
/// so a folder narrowed to once is kept as its path alone.
const PARTS: char = '\0';

/// The parts of a folder a narrowed `Fs` keeps:
/// - its path as it was written, which a path given the `Fs` is checked against, and a message says;
/// - the folder it was first narrowed to from the whole `Fs`, opened by its path;
/// - for one narrowed again since, the real path beneath that, which each call goes down following
///   no link (`fs::open_narrowed`).
pub(crate) fn folder_parts(kept: &str) -> (&str, &str, Option<&str>) {
    let mut parts = kept.splitn(3, PARTS);
    let written = parts.next().unwrap_or(kept);
    match (parts.next(), parts.next()) {
        (Some(outer), Some(below)) => (written, outer, Some(below)),
        _ => (written, written, None),
    }
}

/// A folder's path as it was written, as a narrowed `Fs` keeps it.
pub(crate) fn whole_folder(kept: &str) -> &str {
    folder_parts(kept).0
}

/// What an `Fs` narrowed to the folder it keeps as `kept` keeps for a folder `full` inside it that
/// it's narrowed to again, on the real file system, or `None` when its folder can't reach it now.
///
/// Its folder is opened as each of its calls opens it, and the new folder is found beneath that
/// handle, a link followed only while it stays beneath (`fs::real_beneath`). So a link swapped in
/// for its folder is refused here as at any call, and nothing is followed out of its folder,
/// sideways within the first folder included. Found from the path, links followed, the swapped link
/// led wherever it pointed in the first folder (Fable 5.2's review of #2075, finding 1).
fn narrowed_again(kept: &str, full: &str) -> Option<String> {
    let (written, outer, below) = folder_parts(kept);
    let rest = beneath(full, written);
    if rest == std::path::Path::new(".") {
        return Some(kept.to_owned());
    }
    let real = crate::stdlib::fs::real_beneath(kept, &rest)?;
    let below: Vec<&str> = below.into_iter().chain([real.as_str()]).filter(|part| !part.is_empty()).collect();
    Some(format!("{full}{PARTS}{outer}{PARTS}{}", below.join("/")))
}

/// Whether a folder `only` is given names one: a path holding a NUL doesn't, and would read as the
/// parts of one narrowed again (see `folder_parts`).
fn names_a_folder(path: &str) -> bool {
    !path.contains(PARTS)
}

/// Whether `host`, on `port`, is one `patterns` names: a name as it's written, in lower case; `*.`
/// in front for any names under a domain, though not the domain itself; an IP address as itself,
/// an IPv6 one in brackets; and `:port` after any of them for that port alone.
pub(crate) fn host_allowed<'p>(patterns: impl IntoIterator<Item = &'p str>, host: &str, port: u16) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    patterns.into_iter().any(|pattern| {
        let (name, wanted_port) = match pattern.rsplit_once(':') {
            Some((name, digits))
                if !digits.is_empty()
                    && digits.bytes().all(|b| b.is_ascii_digit())
                    && (name.ends_with(']') || !name.contains(':')) =>
            {
                (name, digits.parse::<u16>().ok())
            }
            _ => (pattern, None),
        };
        let name = name.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
        if wanted_port.is_some_and(|wanted| wanted != port) {
            return false;
        }
        match name.strip_prefix("*.") {
            Some(domain) => {
                host.strip_suffix(domain).is_some_and(|front| front.len() > 1 && front.ends_with('.'))
            }
            None => host == name,
        }
    })
}

/// A path made absolute, against the folder the program runs in, with `.` and `..` worked out.
/// Its parts are what the system says they are, so on Windows `\\` separates them as `/` does,
/// and a drive stays in front. It's written with `/` between its parts on every system, so paths
/// compare as text.
pub(crate) fn absolute(path: &str) -> String {
    // A path that has a drive stays as it is, and one from the root without a drive, on Windows,
    // is on the drive the program runs on.
    plain(&here().join(path))
}

/// The folder the program runs in, asked of the system once: no Fennec program can move to
/// another. Each call through a narrowed `Fs` needs it, and asking takes longer on a Mac than
/// opening a file does, 7.7 us to 6.6. Should the folder itself be moved while the program runs,
/// a path still means what it did when the `Fs` was narrowed, and isn't found there.
fn here() -> std::borrow::Cow<'static, std::path::Path> {
    static HERE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    if let Some(folder) = HERE.get() {
        return folder.into();
    }
    // A folder that can't be told now may be later, so that isn't kept.
    std::env::current_dir()
        .map_or_else(|_| std::path::PathBuf::new().into(), |folder| HERE.get_or_init(|| folder).into())
}

/// A path's parts, `.` and `..` worked out, written with `/` between them: `/home/a` on Unix, and
/// `C:/Users/a` on Windows, where a path the system has made whole (`\\?\C:\...`) reads the same.
fn plain(path: &std::path::Path) -> String {
    use std::path::{Component, Prefix};
    let mut front = String::new();
    let mut parts: Vec<String> = Vec::new();
    for part in path.components() {
        match part {
            Component::Prefix(prefix) => {
                front = match prefix.kind() {
                    Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => format!("{}:", char::from(drive)),
                    _ => prefix.as_os_str().to_string_lossy().replace('\\', "/"),
                };
            }
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir => drop(parts.pop()),
            Component::Normal(name) => parts.push(name.to_string_lossy().into_owned()),
        }
    }
    format!("{front}/{}", parts.join("/"))
}

/// `path` with every link in it followed, as far as it's there: what isn't yet, like a new file,
/// goes back on the end.
fn with_links_followed(path: &str) -> String {
    let mut there = std::path::Path::new(path);
    let mut missing: Vec<&std::ffi::OsStr> = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(there) {
            let joined = missing.iter().rev().fold(real, |so_far, part| so_far.join(part));
            return plain(&joined);
        }
        let (Some(parent), Some(name)) = (there.parent(), there.file_name()) else {
            return path.to_owned();
        };
        missing.push(name);
        there = parent;
    }
}

/// A method of a narrowed `Net`: refused if it's one this `Net` can't make, saying why, and
/// otherwise run, with the hosts it may reach handed on to a request so its redirects are held
/// to them too.
pub(crate) fn narrowed_net(
    limited: &Rc<Limited>,
    method: &str,
    args: &[Value],
    call: &mut CallWhole<'_>,
) -> Result<Value, Diagnostic> {
    let denied =
        |reason: String| Ok(crate::stdlib::net::failed(&crate::stdlib::net::Failure::Denied(reason)));
    let base = method.split('.').next().unwrap_or(method);
    match base {
        "client" | "server" | "hosts" => {
            let mut allowed: Vec<Rc<str>> = limited.allowed.clone();
            let mark = if base == "server" { SERVER } else { CLIENT };
            if !limited.has(mark) {
                allowed.push(Rc::from(mark));
            }
            if base == "hosts" {
                let Some(Value::List(asked)) = args.first() else {
                    return call(Capability::Net, method, args);
                };
                // Only hosts this `Net` already reaches stay.
                let everywhere = limited.has(EVERYWHERE);
                let held: Vec<&str> = limited.named().map(|name| &**name).collect();
                allowed.retain(|item| item.starts_with('\0') && &**item != EVERYWHERE);
                for host in asked.iter() {
                    if let Value::Str(host) = host {
                        let host = host.to_ascii_lowercase();
                        if everywhere || held.iter().any(|&kept| kept == host) {
                            allowed.push(Rc::from(host));
                        }
                    }
                }
            }
            return Ok(Limited::to(Capability::Net, allowed));
        }
        "_listen" if limited.has(CLIENT) => {
            return denied("this Net only connects out, so it can't listen".to_owned());
        }
        "get" | "post" | "request" | "_connect" | "_udp" if limited.has(SERVER) => {
            return denied("this Net only listens, so it can't connect out".to_owned());
        }
        _ => {}
    }
    if limited.has(EVERYWHERE) || !matches!(base, "get" | "post" | "request" | "_connect" | "_udp") {
        return call(Capability::Net, method, args);
    }
    let hosts: Vec<Value> = limited.named().map(|host| Value::Str(Rc::clone(host))).collect();
    match base {
        "_udp" => denied(format!(
            "this Net reaches only {}, so it can't open a UDP socket, which could send anywhere",
            limited.listed()
        )),
        "_connect" => {
            let (Some(Value::Str(host)), Some(Value::Int(port))) = (args.first(), args.get(1)) else {
                return call(Capability::Net, method, args);
            };
            let port = u16::try_from(*port).unwrap_or(0);
            if host_allowed(limited.named().map(|name| &**name), host, port) {
                return call(Capability::Net, method, args);
            }
            denied(format!("`{}:{port}` is outside what this Net can reach: {}", cut(host), limited.listed()))
        }
        // A request is checked by its client, at its URL and at every redirect.
        _ => {
            let mut given = args.to_vec();
            given.push(Value::list(hosts));
            call(Capability::Net, &format!("{method}._hosts"), &given)
        }
    }
}

/// What makes `path` mean more on Windows than its text says, if anything: a `\\?\` or `\\.\`
/// start, which turns off Windows' own reading of `..` and names; a part ending in `.` or a space,
/// which Windows drops, so `.. ` is `..`; a part that names a device, like `CON` or `NUL.txt`; or a
/// `:` anywhere but a drive's letter in front, as `C:`, which names a stream of a file or folder:
/// `inside.txt::$DATA` is `inside.txt` by a second name, and a rule a program makes by name, like
/// serving no `.toml`, let `config.toml::$DATA` through (#2894). It reads `/` and `\` both as
/// separators, as Windows does, so it can be tested anywhere.
fn windows_trick(path: &str) -> Option<String> {
    const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    let slashed = path.replace('\\', "/");
    if slashed.starts_with("//?/") || slashed.starts_with("//./") {
        return Some(
            "it starts with `\\\\?\\` or `\\\\.\\`, which turns off how Windows reads a path".to_owned(),
        );
    }
    for (at, part) in slashed.split('/').enumerate() {
        if part.is_empty() || part == "." || part == ".." {
            continue;
        }
        // A drive's letter in front, `C:` alone, is the one `:` a path may hold: `C:name`, which
        // Windows reads from that drive's own current folder, is refused with the streams.
        let drive = at == 0 && part.len() == 2 && part.starts_with(|first: char| first.is_ascii_alphabetic());
        if part.contains(':') && !(drive && part.ends_with(':')) {
            let shown = cut(part);
            return Some(format!(
                "its part `{shown}` holds a `:`, which names a stream of a file on Windows"
            ));
        }
        if part.ends_with('.') || part.ends_with(' ') {
            let shown = cut(part);
            return Some(format!("its part `{shown}` ends in `.` or a space, which Windows drops"));
        }
        // A device is its name alone or before any extension, in any case: `nul.txt` is `NUL`.
        let stem = part.split('.').next().unwrap_or(part).trim_end().to_ascii_uppercase();
        let numbered = |kind: &str| {
            stem.strip_prefix(kind).is_some_and(|n| {
                matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
            })
        };
        if DEVICES.contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
            let shown = cut(part);
            return Some(format!("its part `{shown}` names a device on Windows"));
        }
    }
    None
}

/// A part of a path from outside as a message shows it: whole, or past 40 characters, its first 20
/// and `…`, with control characters escaped.
fn cut(part: &str) -> String {
    let shown: String = if part.chars().count() <= 40 {
        part.to_owned()
    } else {
        part.chars().take(20).chain(['…']).collect()
    };
    shown.escape_debug().to_string()
}

/// Whether `path` is `folder` or inside it, both absolute, as [`plain`] writes them.
fn inside(path: &str, folder: &str) -> bool {
    if path == folder {
        return true;
    }
    // A folder that's a root, `/` or `C:/`, already ends with the separator.
    let folder = folder.strip_suffix('/').unwrap_or(folder);
    path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// `path`, inside `folder`, as a path relative to it: `.` for the folder itself.
fn beneath(path: &str, folder: &str) -> std::path::PathBuf {
    let folder = folder.strip_suffix('/').unwrap_or(folder);
    let rest = path.strip_prefix(folder).unwrap_or_default().trim_start_matches('/');
    std::path::PathBuf::from(if rest.is_empty() { "." } else { rest })
}

/// Runs a method of a whole capability.
pub(crate) type CallWhole<'c> = dyn FnMut(Capability, &str, &[Value]) -> Result<Value, Diagnostic> + 'c;

/// A method of a narrowed capability: what it may do goes to `call`, and what it may not fails.
/// `real` says the whole capability is the real one rather than a test's fake, so a narrowed `Fs`
/// works beneath its folder's handle itself.
pub(crate) fn narrowed(
    limited: &Rc<Limited>,
    method: &str,
    args: &[Value],
    (real, at): (bool, Span),
    call: &mut CallWhole<'_>,
) -> Result<Value, Diagnostic> {
    match limited.capability {
        Capability::Process => narrowed_process(limited, method, args, call),
        Capability::Fs => narrowed_fs::<WithDatabases>(limited, method, args, (real, at), call),
        Capability::Net => narrowed_net(limited, method, args, call),
        capability => call(capability, method, args),
    }
}

/// `narrowed` for an `Fs`'s own methods, all but the two that open a database: what the export
/// for the file system calls, which reaches nothing of SQLite's.
pub(crate) fn narrowed_files(
    limited: &Rc<Limited>,
    method: &str,
    args: &[Value],
    (real, at): (bool, Span),
    call: &mut CallWhole<'_>,
) -> Result<Value, Diagnostic> {
    narrowed_fs::<NoDatabases>(limited, method, args, (real, at), call)
}

/// `narrowed` for an `Fs`, every method of it: what the export for the two that open a database
/// calls, which reaches the file system and SQLite and no other module.
pub(crate) fn narrowed_databases(
    limited: &Rc<Limited>,
    method: &str,
    args: &[Value],
    (real, at): (bool, Span),
    call: &mut CallWhole<'_>,
) -> Result<Value, Diagnostic> {
    narrowed_fs::<WithDatabases>(limited, method, args, (real, at), call)
}

/// A method of a narrowed `Process`: it runs only the programs it was narrowed to.
pub(crate) fn narrowed_process(
    limited: &Rc<Limited>,
    method: &str,
    args: &[Value],
    call: &mut CallWhole<'_>,
) -> Result<Value, Diagnostic> {
    match method {
        "only" => {
            let Some(Value::Str(program)) = args.first() else {
                return call(Capability::Process, method, args);
            };
            let allowed = limited.named().filter(|name| ***name == **program).cloned().collect();
            Ok(Limited::to(Capability::Process, allowed))
        }
        // `run.cwd` and the like are `run` with options, and run only what it may.
        run if run == "run" || run.starts_with("run.") => {
            // Given a template, the program is its first word. One that's neither is refused
            // by the call, since a narrowed `Process` is never let past on a guess.
            let program: Rc<str> = match args.first() {
                Some(Value::Str(program)) => Rc::clone(program),
                Some(template) => match crate::stdlib::process::words_of(template) {
                    Some(words) => Rc::from(words.first().map_or("", String::as_str)),
                    None => return call(Capability::Process, method, args),
                },
                None => return call(Capability::Process, method, args),
            };
            if limited.named().any(|name| **name == *program) {
                return call(Capability::Process, method, args);
            }
            let message =
                format!("this Process can run only {}, so it can't run `{program}`", limited.listed());
            Ok(crate::stdlib::process::process_error(&program, &message))
        }
        _ => call(Capability::Process, method, args),
    }
}

/// The methods of an `Fs` that change what's on the disk, which one narrowed with `read_only`
/// refuses. `_sqlite_open` is let through, to open its database for reading only.
const FS_WRITES: [&str; 5] = ["write_text", "write_bytes", "make_dir", "remove", "_create"];

/// Whether `fs._finish(file)` would change what's on the disk: it puts a file that was written
/// in its target's place, and only closes one that was read. So an `Fs` that only reads closes
/// what it opened, as `with fs.read_only().open(path)? as file:` has to when its block ends.
fn finishes_a_written_file(method: &str, args: &[Value]) -> bool {
    method == "_finish" && args.first().is_some_and(crate::stdlib::fs::written)
}

/// A method of a narrowed `Fs`, which opens databases or not as `D` says: compiled once each
/// way, so the one that opens none names nothing of SQLite's.
fn narrowed_fs<D: Databases>(
    limited: &Rc<Limited>,
    method: &str,
    args: &[Value],
    (real, at): (bool, Span),
    call: &mut CallWhole<'_>,
) -> Result<Value, Diagnostic> {
    if method == "read_only" {
        let mut allowed = limited.allowed.clone();
        if !limited.has(READ_ONLY) {
            allowed.push(Rc::from(READ_ONLY));
        }
        return Ok(Limited::to(Capability::Fs, allowed));
    }
    let read_only = limited.has(READ_ONLY);
    let Some(Value::Str(path)) = args.first().map(path_text) else {
        if read_only && FS_WRITES.contains(&method) {
            let reason = format!("this Fs only reads, so it can't `{method}`");
            return Ok(crate::stdlib::fs::io_failed(&crate::stdlib::fs::Fail::permission_denied("", reason)));
        }
        if read_only && finishes_a_written_file(method, args) {
            let reason = "this Fs only reads, so it can't put a file that was written in its place";
            return Ok(crate::stdlib::fs::io_failed(&crate::stdlib::fs::Fail::permission_denied(
                "",
                reason.to_owned(),
            )));
        }
        return call(Capability::Fs, method, args);
    };
    if read_only && FS_WRITES.contains(&method) {
        let reason = "this Fs only reads, so it can't change it".to_owned();
        return Ok(crate::stdlib::fs::io_failed(&crate::stdlib::fs::Fail::permission_denied(&path, reason)));
    }
    // An `Fs` that reaches everywhere is the whole one, but for what it may do.
    let method = if read_only && method == "_sqlite_open" { "_sqlite_read" } else { method };
    if method == "only" && !names_a_folder(&path) {
        return Ok(Limited::to(
            Capability::Fs,
            limited.marks().filter(|mark| &**mark != EVERYWHERE).collect(),
        ));
    }
    if limited.has(EVERYWHERE) {
        if method == "only" {
            let mut allowed: Vec<Rc<str>> = limited.marks().filter(|mark| &**mark != EVERYWHERE).collect();
            allowed.push(Rc::from(absolute(&path)));
            return Ok(Limited::to(Capability::Fs, allowed));
        }
        return call(Capability::Fs, method, args);
    }
    // Windows reads some paths as more than their text says, so a narrowed `Fs` refuses them there.
    if cfg!(windows)
        && let Some(why) = windows_trick(&path)
    {
        let reason = format!("it can't be reached through this Fs on Windows: {why}");
        return Ok(crate::stdlib::fs::io_failed(&crate::stdlib::fs::Fail::permission_denied(&path, reason)));
    }
    let full = absolute(&path);
    let reaching = if real {
        // The real file system's work goes through a handle held on the folder, by names beneath
        // it, which refuses each step out as it's taken, links included, with nothing to race
        // (see `fs::beneath_with`). Following the path's links here first only said the same
        // thing earlier, racily, for two `realpath`s a call, each a look at every folder on the
        // way: 12 `getattrlist`s for a path 12 folders deep.
        // `only` finds the new folder beneath its folder's handle the same way (`narrowed_again`).
        limited.named().find(|folder| inside(&full, whole_folder(folder)))
    } else {
        // A test's fake file system has no handle to refuse a link out, so its paths are checked
        // with their links followed.
        let followed = with_links_followed(&full);
        limited.named().find(|folder| {
            let whole = whole_folder(folder);
            inside(&full, whole) && inside(&followed, &with_links_followed(whole))
        })
    };
    if method == "only" {
        let mut allowed: Vec<Rc<str>> = limited.marks().collect();
        if let Some(folder) = reaching {
            let kept = if real { narrowed_again(folder, &full) } else { Some(full) };
            allowed.extend(kept.map(Rc::from));
        }
        return Ok(Limited::to(Capability::Fs, allowed));
    }
    if let Some(folder) = reaching {
        if real {
            let paths: Vec<Value> = args.iter().map(path_text).collect();
            let place = (full.as_str(), beneath(&full, whole_folder(folder)));
            return crate::stdlib::fs::beneath_with::<D>(folder, (place.0, &place.1), (method, &paths), at);
        }
        return call(Capability::Fs, method, args);
    }
    // The folders it may reach aren't named: they're whole paths, which say where the program runs
    // and whose it is, to whatever this `Fs` was handed to, and to a client a server tells why.
    let reason = "it's outside what this Fs can reach".to_owned();
    Ok(crate::stdlib::fs::io_failed(&crate::stdlib::fs::Fail::permission_denied(&path, reason)))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use fennec_syntax::Span;

    use super::{Limited, absolute, here, inside, narrowed, plain};
    use crate::stdlib::fs::path_text;
    use crate::value::{Capability, Value};

    /// A new, empty folder of this test's own.
    fn scratch(name: &str) -> String {
        let folder = std::env::temp_dir().join(format!("fennec-beneath-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder.to_string_lossy().into_owned()
    }

    /// The real `Fs` narrowed to `folder`.
    fn fs_in(folder: &str) -> Rc<Limited> {
        Rc::new(Limited { capability: Capability::Fs, allowed: vec![Rc::from(absolute(folder))] })
    }

    /// A method of the narrowed real `Fs`, as compiled code calls it.
    fn call(fs: &Rc<Limited>, method: &str, args: &[Value]) -> Value {
        narrowed(fs, method, args, (true, Span::default()), &mut |capability, method, args| {
            assert_eq!(capability, Capability::Fs);
            let paths: Vec<Value> = args.iter().map(path_text).collect();
            crate::stdlib::fs::real_fs(method, &paths, Span::default())
        })
        .unwrap()
    }

    fn ok(given: Value) -> Value {
        match given {
            Value::Ok(value) => (*value).clone(),
            other => panic!("not Ok: {other:?}"),
        }
    }

    /// The texts of a list of `Path`s.
    fn texts(paths: &Value) -> Vec<String> {
        let Value::List(paths) = paths else { panic!("not a list: {paths:?}") };
        paths
            .iter()
            .map(|path| match path {
                Value::Instance(path) => match path.field("text") {
                    Some(Value::Str(text)) => text.to_string(),
                    other => panic!("a Path's text isn't text: {other:?}"),
                },
                other => panic!("not a Path: {other:?}"),
            })
            .collect()
    }

    fn handle(file: &Value) -> i64 {
        match file {
            Value::Instance(file) => match file.field("_handle") {
                Some(Value::Int(handle)) => *handle,
                _ => panic!("no handle"),
            },
            other => panic!("not a File: {other:?}"),
        }
    }

    /// A path outside the folder an `Fs` was narrowed to is refused by the path as it was given,
    /// without naming the folder: its whole path says where the program runs, and whose it is, to
    /// whatever was handed the `Fs` (Fable 5.2's audit of 2026-11-29, finding 3).
    #[test]
    fn a_narrowed_fs_refuses_a_path_outside_without_naming_its_folder() {
        let folder = scratch("unnamed");
        let fs = fs_in(&folder);
        let refused = format!("{:?}", call(&fs, "read_text", &[Value::str("elsewhere.txt")]));
        assert!(refused.contains(r#"("path", Str("elsewhere.txt"))"#), "{refused}");
        assert!(refused.contains(r#"("reason", Str("it's outside what this Fs can reach"))"#), "{refused}");
        assert!(!refused.contains(&absolute(&folder)), "{refused}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Every method of an `Fs` narrowed to a folder works on what's beneath it, through the
    /// folder's handle: a file written takes its place whole, by name beneath the folder, and one
    /// thrown away leaves nothing behind.
    #[test]
    fn a_narrowed_fs_does_all_it_does_beneath_its_folder() {
        let folder = scratch("works");
        let fs = fs_in(&folder);
        let at = |name: &str| Value::str(&format!("{folder}/{name}"));
        ok(call(&fs, "make_dir", &[at("sub/deeper")]));
        ok(call(&fs, "write_text", &[at("sub/note.txt"), Value::str("hello")]));
        assert_eq!(ok(call(&fs, "exists", &[at("sub/note.txt")])), Value::Bool(true));
        assert_eq!(ok(call(&fs, "exists", &[at("sub/none.txt")])), Value::Bool(false));
        assert_eq!(ok(call(&fs, "read_text", &[at("sub/note.txt")])), Value::str("hello"));
        assert_eq!(
            ok(call(&fs, "read_bytes", &[at("sub/note.txt")])),
            Value::Bytes(Rc::from(b"hello".to_vec()))
        );
        let Value::Instance(found) = ok(call(&fs, "metadata", &[at("sub/note.txt")])) else {
            panic!("no metadata")
        };
        assert_eq!(
            (found.field("size"), found.field("is_file")),
            (Some(&Value::Int(5)), Some(&Value::Bool(true)))
        );
        let made = ok(call(&fs, "_create", &[at("sub/made.txt"), Value::Bool(true)]));
        ok(crate::stdlib::fs::real_file(handle(&made), "write", &[Value::str("made")], Span::default())
            .unwrap());
        ok(call(&fs, "_finish", &[made]));
        assert_eq!(ok(call(&fs, "read_text", &[at("sub/made.txt")])), Value::str("made"));
        let dropped = ok(call(&fs, "_create", &[at("sub/never.txt"), Value::Bool(false)]));
        call(&fs, "_discard", &[dropped]);
        let opened = ok(call(&fs, "_open", &[at("sub/note.txt")]));
        let read = crate::stdlib::fs::real_file(handle(&opened), "read", &[], Span::default()).unwrap();
        assert_eq!(ok(read), Value::Bytes(Rc::from(b"hello".to_vec())));
        call(&fs, "_finish", &[opened]);
        let listed = ok(call(&fs, "list_dir", &[at("sub")]));
        let names = ["deeper", "made.txt", "note.txt"].map(|name| format!("{folder}/sub/{name}"));
        assert_eq!(texts(&listed), names);
        let walked = ok(call(&fs, "walk", &[Value::str(&folder)]));
        let mut wanted = vec![format!("{folder}/sub")];
        wanted.extend(names);
        assert_eq!(texts(&walked), wanted);
        ok(call(&fs, "remove", &[at("sub/made.txt")]));
        assert_eq!(ok(call(&fs, "exists", &[at("sub/made.txt")])), Value::Bool(false));
        #[cfg(unix)]
        {
            // A link inside the folder to a file inside it is written through, and stays a link.
            std::os::unix::fs::symlink("note.txt", format!("{folder}/sub/link.txt")).unwrap();
            ok(call(&fs, "write_text", &[at("sub/link.txt"), Value::str("again")]));
            assert_eq!(ok(call(&fs, "read_text", &[at("sub/note.txt")])), Value::str("again"));
            assert!(std::fs::symlink_metadata(format!("{folder}/sub/link.txt")).unwrap().is_symlink());
            assert!(matches!(call(&fs, "_sqlite_open", &[at("sub/data.db")]), Value::Ok(_)));
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A walk, of the whole `Fs` and of a narrowed one, goes into every folder and lists a link to
    /// one without going into it, however many levels down, telling them apart by what each
    /// folder's listing says they are.
    #[cfg(any(unix, windows))]
    #[test]
    fn a_walk_goes_into_folders_and_lists_a_link_to_one() {
        #[cfg(unix)]
        use std::os::unix::fs::symlink as link_folder;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_dir as link_folder;
        let folder = scratch("walk");
        std::fs::create_dir_all(format!("{folder}/a/deep/deeper")).unwrap();
        std::fs::create_dir_all(format!("{folder}/empty")).unwrap();
        std::fs::write(format!("{folder}/a/deep/note.txt"), "note").unwrap();
        std::fs::write(format!("{folder}/a.txt"), "beside").unwrap();
        link_folder("deep", format!("{folder}/a/link")).unwrap();
        link_folder("nowhere", format!("{folder}/a/lost")).unwrap();
        let wanted =
            ["a", "a/deep", "a/deep/deeper", "a/deep/note.txt", "a/link", "a/lost", "a.txt", "empty"]
                .map(|name| format!("{folder}/{name}"));
        let narrowed = ok(call(&fs_in(&folder), "walk", &[Value::str(&folder)]));
        let whole = crate::stdlib::fs::real_fs("walk", &[Value::str(&folder)], Span::default()).unwrap();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(texts(&narrowed), wanted);
        assert_eq!(texts(&ok(whole)), wanted);
    }

    /// Through an `Fs` narrowed to a folder and to reading, a database on the disk opens for
    /// reading only, and one that isn't there isn't made.
    #[test]
    fn a_read_only_fs_opens_a_database_to_read_and_makes_none() {
        use super::READ_ONLY;
        let folder = scratch("read-only-db");
        let made = crate::stdlib::sqlite::open_file(&format!("{folder}/kept.db"), false);
        assert!(matches!(made, Value::Ok(_)), "{made:?}");
        let fs = Rc::new(Limited {
            capability: Capability::Fs,
            allowed: vec![Rc::from(absolute(&folder)), Rc::from(READ_ONLY)],
        });
        let opened = call(&fs, "_sqlite_open", &[Value::str(&format!("{folder}/kept.db"))]);
        assert!(matches!(opened, Value::Ok(_)), "{opened:?}");
        let missing = call(&fs, "_sqlite_open", &[Value::str(&format!("{folder}/missing.db"))]);
        assert!(matches!(missing, Value::Err(_)), "{missing:?}");
        assert!(!std::path::Path::new(&format!("{folder}/missing.db")).exists(), "a database was made");
        // Each database is closed before its folder goes: a `Database` holds only its handle, so
        // dropping it leaves the connection open, and Windows won't remove a file that's open.
        for database in [made, opened] {
            if let Value::Ok(database) = database {
                let closed = crate::stdlib::sqlite::call(handle(&database), "_close", &[], Span::default());
                assert!(matches!(closed, Ok(Value::Unit)), "{closed:?}");
            }
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// An `Fs` that only reads closes a file it opened to read: `fs.read_only().open(path)` ends
    /// its block by finishing the file, which was refused with every other write, so reading a
    /// file through one failed as the block ended. Finishing a file that was written is still
    /// refused, and leaves its target as it was.
    #[test]
    fn a_read_only_fs_closes_what_it_read_and_finishes_nothing_written() {
        use super::READ_ONLY;
        let folder = scratch("read-only-close");
        std::fs::write(format!("{folder}/note.txt"), "kept").unwrap();
        let whole = fs_in(&folder);
        let reading = Rc::new(Limited {
            capability: Capability::Fs,
            allowed: vec![Rc::from(absolute(&folder)), Rc::from(READ_ONLY)],
        });
        let opened = ok(call(&reading, "_open", &[Value::str(&format!("{folder}/note.txt"))]));
        let read = crate::stdlib::fs::real_file(handle(&opened), "read", &[], Span::default()).unwrap();
        assert_eq!(ok(read), Value::Bytes(Rc::from(b"kept".to_vec())));
        assert_eq!(ok(call(&reading, "_finish", std::slice::from_ref(&opened))), Value::Unit);
        // Closed: its handle names no file any more.
        let after = crate::stdlib::fs::real_file(handle(&opened), "read", &[], Span::default()).unwrap();
        assert!(matches!(after, Value::Err(_)), "{after:?}");
        // A file being written, made through the whole `Fs`, isn't put in place by the reading one.
        let made =
            ok(call(&whole, "_create", &[Value::str(&format!("{folder}/note.txt")), Value::Bool(false)]));
        ok(crate::stdlib::fs::real_file(handle(&made), "write", &[Value::str("changed")], Span::default())
            .unwrap());
        let refused = call(&reading, "_finish", std::slice::from_ref(&made));
        assert!(
            crate::format::repr(&refused)
                .contains("this Fs only reads, so it can't put a file that was written"),
            "{refused:?}"
        );
        assert_eq!(std::fs::read_to_string(format!("{folder}/note.txt")).unwrap(), "kept");
        call(&whole, "_discard", &[made]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// A folder beneath a narrowed `Fs`'s folder written as a file is said as one on every system,
    /// as the whole `Fs` says it, though Windows says it isn't allowed.
    #[test]
    fn a_folder_written_as_a_file_beneath_a_narrowed_fs_is_said_as_one() {
        let folder = scratch("folder-written");
        std::fs::create_dir_all(format!("{folder}/inner")).unwrap();
        let fs = fs_in(&folder);
        let inner = format!("{folder}/inner");
        for (method, data) in
            [("write_text", Value::str("x")), ("write_bytes", Value::Bytes(Rc::from(&b"x"[..])))]
        {
            let said = format!("{:?}", call(&fs, method, &[Value::str(&inner), data]));
            let reason = format!("\"{inner}\": it's a folder, not a file");
            assert!(said.contains(&format!("(\"reason\", Str({reason:?}))")), "{method}: {said}");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A path out of a narrowed `Fs`'s folder, by `..` or by a link inside it, is refused.
    #[test]
    fn a_narrowed_fs_refuses_what_lies_outside_its_folder() {
        let folder = scratch("refuses");
        std::fs::create_dir_all(format!("{folder}/inside")).unwrap();
        std::fs::write(format!("{folder}/secret.txt"), "outside").unwrap();
        let fs = fs_in(&format!("{folder}/inside"));
        let climbing = Value::str(&format!("{folder}/inside/../secret.txt"));
        assert!(matches!(call(&fs, "read_text", &[climbing]), Value::Err(_)));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(format!("{folder}/secret.txt"), format!("{folder}/inside/out.txt"))
                .unwrap();
            let linked = Value::str(&format!("{folder}/inside/out.txt"));
            assert!(matches!(call(&fs, "read_text", &[linked]), Value::Err(_)));
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A link inside a narrowed `Fs`'s folder to something outside it, or to nothing yet outside
    /// it, is refused for every method, saying so, and nothing is made or changed outside. A path
    /// holding a NUL is refused for what it is, not as the system's bad input.
    #[cfg(unix)]
    #[test]
    fn a_link_out_is_refused_for_every_method_and_a_nul_is_named() {
        let folder = scratch("links");
        std::fs::create_dir_all(format!("{folder}/inside/sub")).unwrap();
        std::fs::write(format!("{folder}/secret.txt"), "outside").unwrap();
        std::os::unix::fs::symlink("../secret.txt", format!("{folder}/inside/file")).unwrap();
        std::os::unix::fs::symlink("..", format!("{folder}/inside/up")).unwrap();
        std::os::unix::fs::symlink("../made.txt", format!("{folder}/inside/dangling")).unwrap();
        let fs = fs_in(&format!("{folder}/inside"));
        let at = |name: &str| Value::str(&format!("{folder}/inside/{name}"));
        for (method, args) in [
            ("read_text", vec![at("file")]),
            ("write_text", vec![at("file"), Value::str("changed")]),
            ("write_text", vec![at("dangling"), Value::str("made")]),
            ("write_text", vec![at("up/made.txt"), Value::str("made")]),
            ("list_dir", vec![at("up")]),
            ("make_dir", vec![at("up/new")]),
            ("remove", vec![at("up/secret.txt")]),
        ] {
            let got = call(&fs, method, &args);
            assert!(
                matches!(&got, Value::Err(_))
                    && format!("{got:?}").contains("outside what this Fs can reach"),
                "{method} {args:?} gave {got:?}"
            );
        }
        assert_eq!(std::fs::read_to_string(format!("{folder}/secret.txt")).unwrap(), "outside");
        for made in ["made.txt", "new"] {
            assert!(!std::path::Path::new(&format!("{folder}/{made}")).exists(), "{made} was made outside");
        }
        let Value::Err(nul) = call(&fs, "read_text", &[at("a\0b")]) else { panic!("a NUL was read") };
        assert!(format!("{nul:?}").contains("can't be a path: it holds a NUL"), "{nul:?}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Another process swapping a folder inside a narrowed `Fs`'s for a link to one outside, and
    /// back, over and over while the `Fs` reads a file under it, never lets it read the file
    /// outside: each read gives the file inside, or fails.
    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_out_never_lets_a_narrowed_fs_read_outside() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let base = scratch("race");
        let (inside, outside) = (format!("{base}/inside"), format!("{base}/outside"));
        let (staged, link, sub) = (format!("{base}/staged"), format!("{base}/link"), format!("{inside}/sub"));
        for made in [&inside, &outside, &staged] {
            std::fs::create_dir_all(made).unwrap();
        }
        std::fs::write(format!("{outside}/secret.txt"), "OUTSIDE").unwrap();
        std::fs::write(format!("{staged}/secret.txt"), "INSIDE").unwrap();
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        std::fs::rename(&staged, &sub).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let swapping = {
            let stop = Arc::clone(&stop);
            let (staged, link, sub) = (staged.clone(), link.clone(), sub.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let _ = std::fs::rename(&sub, &staged);
                    let _ = std::fs::rename(&link, &sub);
                    let _ = std::fs::rename(&sub, &link);
                    let _ = std::fs::rename(&staged, &sub);
                }
            })
        };
        let fs = fs_in(&inside);
        let secret = Value::str(&format!("{sub}/secret.txt"));
        let (mut read, mut refused) = (0, 0);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < until {
            match call(&fs, "read_text", std::slice::from_ref(&secret)) {
                Value::Ok(text) => {
                    assert_eq!(*text, Value::str("INSIDE"), "a narrowed Fs read outside its folder");
                    read += 1;
                }
                _ => refused += 1,
            }
        }
        stop.store(true, Ordering::Relaxed);
        swapping.join().unwrap();
        assert!(read > 0 && refused > 0, "{read} read, {refused} refused: the swap never raced the reads");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The same swap raced by writes: a write finds the folder it writes in once and does every
    /// step there, and nothing it writes, whole or partway, lands in the folder the link leads to.
    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_out_never_lets_a_narrowed_fs_write_outside() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let base = scratch("write-race");
        let (inside, outside) = (format!("{base}/inside"), format!("{base}/outside"));
        let (staged, link, sub) = (format!("{base}/staged"), format!("{base}/link"), format!("{inside}/sub"));
        for made in [&inside, &outside, &staged] {
            std::fs::create_dir_all(made).unwrap();
        }
        std::fs::write(format!("{outside}/secret.txt"), "OUTSIDE").unwrap();
        std::fs::write(format!("{staged}/secret.txt"), "INSIDE").unwrap();
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        std::fs::rename(&staged, &sub).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let swapping = {
            let stop = Arc::clone(&stop);
            let (staged, link, sub) = (staged.clone(), link.clone(), sub.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let _ = std::fs::rename(&sub, &staged);
                    let _ = std::fs::rename(&link, &sub);
                    let _ = std::fs::rename(&sub, &link);
                    let _ = std::fs::rename(&staged, &sub);
                }
            })
        };
        let fs = fs_in(&inside);
        let (mut wrote, mut refused) = (0, 0);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < until {
            for path in ["sub/secret.txt", "sub/new.txt"] {
                let at = Value::str(&format!("{inside}/{path}"));
                match call(&fs, "write_text", &[at, Value::str("WRITTEN")]) {
                    Value::Ok(_) => wrote += 1,
                    _ => refused += 1,
                }
            }
        }
        stop.store(true, Ordering::Relaxed);
        swapping.join().unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&outside)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let secret = std::fs::read_to_string(format!("{outside}/secret.txt")).unwrap();
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(left, ["secret.txt"], "a narrowed Fs wrote outside its folder");
        assert_eq!(secret, "OUTSIDE", "a narrowed Fs replaced a file outside its folder");
        assert!(
            wrote > 0 && refused > 0,
            "{wrote} written, {refused} refused: the swap never raced the writes"
        );
    }

    /// Replacing files through a narrowed `Fs`, in a folder below its own, keeps what was true of
    /// them, as the whole `Fs` does: who can read them, that a link stays a link to the file it
    /// points at, here in another folder beneath, and that nothing written partway is left behind.
    #[cfg(unix)]
    #[test]
    fn a_narrowed_fs_replacing_files_below_its_folder_keeps_their_modes_and_links() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = scratch("replace");
        let fs = fs_in(&folder);
        let at = |name: &str| Value::str(&format!("{folder}/{name}"));
        let on_disk = |name: &str| format!("{folder}/{name}");
        let mode_of = |name: &str| std::fs::metadata(on_disk(name)).unwrap().permissions().mode() & 0o777;
        std::fs::create_dir_all(on_disk("a/b")).unwrap();
        std::fs::create_dir_all(on_disk("c")).unwrap();
        for (name, mode) in [("a/b/secret.txt", 0o600), ("a/b/shared.txt", 0o664), ("c/real.txt", 0o640)] {
            std::fs::write(on_disk(name), "old").unwrap();
            std::fs::set_permissions(on_disk(name), std::fs::Permissions::from_mode(mode)).unwrap();
        }
        std::os::unix::fs::symlink("../../c/real.txt", on_disk("a/b/link.txt")).unwrap();
        ok(call(&fs, "write_text", &[at("a/b/secret.txt"), Value::str("new")]));
        ok(call(&fs, "write_bytes", &[at("a/b/shared.txt"), Value::Bytes(Rc::from(b"new".to_vec()))]));
        ok(call(&fs, "write_text", &[at("a/b/link.txt"), Value::str("through")]));
        assert_eq!(std::fs::read_to_string(on_disk("c/real.txt")).unwrap(), "through");
        let made = ok(call(&fs, "_create", &[at("a/b/link.txt"), Value::Bool(true)]));
        ok(crate::stdlib::fs::real_file(handle(&made), "write", &[Value::str("created")], Span::default())
            .unwrap());
        ok(call(&fs, "_finish", &[made]));
        ok(call(&fs, "write_text", &[at("a/b/fresh.txt"), Value::str("fresh")]));
        assert_eq!(
            (mode_of("a/b/secret.txt"), mode_of("a/b/shared.txt"), mode_of("c/real.txt")),
            (0o600, 0o664, 0o640)
        );
        assert!(std::fs::symlink_metadata(on_disk("a/b/link.txt")).unwrap().is_symlink());
        for (name, text) in [
            ("a/b/secret.txt", "new"),
            ("a/b/shared.txt", "new"),
            ("c/real.txt", "created"),
            ("a/b/fresh.txt", "fresh"),
        ] {
            assert_eq!(std::fs::read_to_string(on_disk(name)).unwrap(), text, "{name}");
        }
        let names = |under: &str| -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(on_disk(under))
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let (in_b, in_c) = (names("a/b"), names("c"));
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(in_b, ["fresh.txt", "link.txt", "secret.txt", "shared.txt"], "something was left behind");
        assert_eq!(in_c, ["real.txt"], "something was left behind");
    }

    /// The `Fs` a narrowed `Fs` gives when it's narrowed again.
    #[cfg(unix)]
    fn narrowed_again(fs: &Rc<Limited>, folder: &str) -> Rc<Limited> {
        match call(fs, "only", &[Value::str(folder)]) {
            Value::Limited(limited) => limited,
            other => panic!("not narrowed: {other:?}"),
        }
    }

    /// An `Fs` narrowed again keeps its folder beneath the one it was narrowed from, and goes down
    /// to it following no link. Its folder swapped for a link out, in a race with its reads and
    /// writes, never lets it read or change what's outside. Kept as a path, as it was, it followed
    /// the link: Fable 5.2 read the outside file 13,002 times in 42,100 and replaced it.
    #[cfg(unix)]
    #[test]
    fn an_fs_narrowed_again_never_follows_its_folder_swapped_for_a_link_out() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let base = scratch("again-race");
        let (outer, outside) = (format!("{base}/box"), format!("{base}/outside"));
        let (staged, link, sub) = (format!("{base}/staged"), format!("{base}/link"), format!("{outer}/sub"));
        for made in [&outer, &outside, &staged] {
            std::fs::create_dir_all(made).unwrap();
        }
        std::fs::write(format!("{outside}/secret.txt"), "OUTSIDE").unwrap();
        std::fs::write(format!("{staged}/secret.txt"), "INSIDE").unwrap();
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        std::fs::rename(&staged, &sub).unwrap();
        let inner = narrowed_again(&fs_in(&outer), &sub);
        let stop = Arc::new(AtomicBool::new(false));
        let swapping = {
            let stop = Arc::clone(&stop);
            let (staged, link, sub) = (staged.clone(), link.clone(), sub.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let _ = std::fs::rename(&sub, &staged);
                    let _ = std::fs::rename(&link, &sub);
                    let _ = std::fs::rename(&sub, &link);
                    let _ = std::fs::rename(&staged, &sub);
                }
            })
        };
        let secret = Value::str(&format!("{sub}/secret.txt"));
        let made = Value::str(&format!("{sub}/made.txt"));
        let (mut read, mut wrote, mut refused) = (0, 0, 0);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < until {
            match call(&inner, "read_text", std::slice::from_ref(&secret)) {
                Value::Ok(text) => {
                    assert_eq!(*text, Value::str("INSIDE"), "an Fs narrowed again read outside its folder");
                    read += 1;
                }
                _ => refused += 1,
            }
            for path in [&secret, &made] {
                match call(&inner, "write_text", &[path.clone(), Value::str("INSIDE")]) {
                    Value::Ok(_) => wrote += 1,
                    _ => refused += 1,
                }
            }
        }
        stop.store(true, Ordering::Relaxed);
        swapping.join().unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&outside)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let kept = std::fs::read_to_string(format!("{outside}/secret.txt")).unwrap();
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(left, ["secret.txt"], "an Fs narrowed again wrote outside its folder");
        assert_eq!(kept, "OUTSIDE", "an Fs narrowed again replaced a file outside its folder");
        assert!(
            read > 0 && wrote > 0 && refused > 0,
            "{read} read, {wrote} written, {refused} refused: the swap never raced the calls"
        );
    }

    /// An `Fs` narrowed again, through a link inside, to a folder inside, is used by the path it was
    /// narrowed to, and goes down to the folder the link led to then. Narrowed again from there, it's
    /// still beneath the first folder. A link later found on the way, wherever it points, is refused
    /// and said to be a link, and its messages don't name its folder, whose path is a whole one.
    #[cfg(unix)]
    #[test]
    fn an_fs_narrowed_again_keeps_the_folder_its_links_led_to_and_refuses_a_link_found_later() {
        let base = scratch("again-links");
        let outer = format!("{base}/box");
        for made in ["real/deeper/down", "other"] {
            std::fs::create_dir_all(format!("{outer}/{made}")).unwrap();
        }
        std::fs::write(format!("{outer}/real/deeper/note.txt"), "real").unwrap();
        std::fs::write(format!("{outer}/real/deeper/down/note.txt"), "down").unwrap();
        std::fs::write(format!("{outer}/other/note.txt"), "other").unwrap();
        std::os::unix::fs::symlink("real", format!("{outer}/alias")).unwrap();
        let fs = fs_in(&outer);
        let inner = narrowed_again(&fs, &format!("{outer}/alias/deeper"));
        let note = Value::str(&format!("{outer}/alias/deeper/note.txt"));
        assert_eq!(ok(call(&inner, "read_text", std::slice::from_ref(&note))), Value::str("real"));
        // The same folder by its real path is another path, as for an `Fs` narrowed once.
        let by_real = call(&inner, "read_text", &[Value::str(&format!("{outer}/real/deeper/note.txt"))]);
        assert!(format!("{by_real:?}").contains("outside what this Fs can reach"), "{by_real:?}");
        // Narrowed again from there, it's still beneath the first folder.
        let innermost = narrowed_again(&inner, &format!("{outer}/alias/deeper/down"));
        let down = Value::str(&format!("{outer}/alias/deeper/down/note.txt"));
        assert_eq!(ok(call(&innermost, "read_text", std::slice::from_ref(&down))), Value::str("down"));
        // The alias now leads elsewhere inside: the folder it led to is still the one reached.
        std::fs::remove_file(format!("{outer}/alias")).unwrap();
        std::os::unix::fs::symlink("other", format!("{outer}/alias")).unwrap();
        assert_eq!(ok(call(&inner, "read_text", std::slice::from_ref(&note))), Value::str("real"));
        // The real folder swapped for a link to another inside is refused, and the refusal says so.
        std::fs::rename(format!("{outer}/real"), format!("{outer}/moved")).unwrap();
        std::os::unix::fs::symlink("moved", format!("{outer}/real")).unwrap();
        let refused = call(&inner, "read_text", std::slice::from_ref(&note));
        let said = format!("{refused:?}");
        assert!(
            said.contains("PermissionDenied") && said.contains("is a link now, and this Fs follows no link"),
            "{said}"
        );
        // It names the path it was given, but not its folder, which is a whole path.
        assert!(!said.contains(&format!("`{outer}/alias/deeper`")), "{said}");
        // A path outside is refused by the path given, naming no folder this `Fs` reaches.
        let outside = format!("{:?}", call(&inner, "read_text", &[Value::str("elsewhere.txt")]));
        assert!(outside.contains("outside what this Fs can reach") && !outside.contains(&outer), "{outside}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// `only` on an `Fs` narrowed again finds the new folder beneath its own folder's handle, as its
    /// calls do. Its folder swapped for a link beside it, or to the first folder, in a race with
    /// `only` to a folder below it and the new `Fs`'s reads and writes, never gives it anything
    /// outside its own folder. Found by its path, links followed, `only` followed the swapped link
    /// anywhere in the first folder (Fable 5.2's review of #2075, finding 1). `only` to its own
    /// folder gives the same folder, gone down to the same way.
    #[cfg(unix)]
    #[test]
    fn only_on_an_fs_narrowed_again_never_follows_a_link_swapped_in_at_its_folder() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let base = scratch("only-race");
        let outer = format!("{base}/box");
        let (folder, staged) = (format!("{outer}/a"), format!("{base}/staged"));
        for (made, said) in [
            (format!("{outer}/x"), "FIRST"),
            (format!("{outer}/c/x"), "BESIDE"),
            (format!("{staged}/x"), "INSIDE"),
        ] {
            std::fs::create_dir_all(&made).unwrap();
            std::fs::write(format!("{made}/note.txt"), said).unwrap();
        }
        std::fs::write(format!("{staged}/note.txt"), "INSIDE").unwrap();
        std::fs::rename(&staged, &folder).unwrap();
        let inner = narrowed_again(&fs_in(&outer), &folder);
        let stop = Arc::new(AtomicBool::new(false));
        let swapping = {
            let stop = Arc::clone(&stop);
            let (folder, staged) = (folder.clone(), staged.clone());
            std::thread::spawn(move || {
                let mut turn = 0_usize;
                while !stop.load(Ordering::Relaxed) {
                    let link = if turn.is_multiple_of(2) { "c" } else { "." };
                    turn += 1;
                    // Each held a moment, so `only` meets the link as often as the folder.
                    let _ = std::fs::rename(&folder, &staged);
                    let _ = std::os::unix::fs::symlink(link, &folder);
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    let _ = std::fs::remove_file(&folder);
                    let _ = std::fs::rename(&staged, &folder);
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            })
        };
        let (mut read, mut refused) = (0, 0);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < until {
            for (narrowed_to, inside) in
                [(format!("{folder}/x"), format!("{folder}/x")), (folder.clone(), folder.clone())]
            {
                let again = narrowed_again(&inner, &narrowed_to);
                let note = Value::str(&format!("{inside}/note.txt"));
                match call(&again, "read_text", std::slice::from_ref(&note)) {
                    Value::Ok(text) => {
                        assert_eq!(*text, Value::str("INSIDE"), "`only` reached outside the Fs's own folder");
                        read += 1;
                    }
                    _ => refused += 1,
                }
                let made = Value::str(&format!("{inside}/made.txt"));
                if !matches!(call(&again, "write_text", &[made, Value::str("INSIDE")]), Value::Ok(_)) {
                    refused += 1;
                }
            }
        }
        stop.store(true, Ordering::Relaxed);
        swapping.join().unwrap();
        let said = |at: &str| std::fs::read_to_string(format!("{outer}/{at}/note.txt")).unwrap();
        let (first, beside) = (said("x"), said("c/x"));
        let made_outside = ["made.txt", "x/made.txt", "c/made.txt", "c/x/made.txt"]
            .iter()
            .filter(|at| std::path::Path::new(&format!("{outer}/{at}")).exists())
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!((first.as_str(), beside.as_str()), ("FIRST", "BESIDE"));
        assert!(
            made_outside.is_empty(),
            "`only` let writes land outside the Fs's own folder: {made_outside:?}"
        );
        assert!(read > 0 && refused > 0, "{read} read, {refused} refused: the swap never raced `only`");
    }

    /// A path holding a NUL names no folder, so `only` on the whole `Fs` or a narrowed one gives an
    /// `Fs` that reaches nothing, rather than one whose NUL reads as the parts of a folder narrowed
    /// again (Fable 5.2's review of #2075, finding 3).
    #[test]
    fn only_refuses_a_path_holding_a_nul() {
        let base = scratch("only-nul");
        std::fs::create_dir_all(format!("{base}/box/real")).unwrap();
        std::fs::write(format!("{base}/box/real/note.txt"), "real").unwrap();
        let fs = fs_in(&base);
        let held = match call(&fs, "only", &[Value::str(&format!("{base}/box\0real"))]) {
            Value::Limited(limited) => limited,
            other => panic!("not narrowed: {other:?}"),
        };
        assert_eq!(held.named().count(), 0, "{:?}", held.allowed);
        let read = call(&held, "read_text", &[Value::str(&format!("{base}/box/real/note.txt"))]);
        assert!(matches!(read, Value::Err(_)), "{read:?}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// On macOS a narrowed `Fs` looks a plain path up in one call, and gives what cap-std's walk
    /// gives, for every path the walk answers: links in, out, absolute and up, a folder, a missing
    /// file, a resource fork, and a path too long for one call.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_path_looked_up_in_one_call_answers_as_the_walk_does() {
        let base = scratch("one-call");
        let (folder, outside) = (format!("{base}/box"), format!("{base}/outside"));
        // Ten folders of 120 characters: a path past the 1,023 bytes one call takes, made a folder at
        // a time, as no whole path that long can be.
        let names: Vec<String> = (0..10).map(|n| n.to_string().repeat(120)).collect();
        let long = names.iter().fold(String::new(), |long, name| long + "/" + name);
        std::fs::create_dir_all(format!("{folder}/a/b")).unwrap();
        let mut deeper =
            cap_std::fs::Dir::open_ambient_dir(format!("{folder}/a"), cap_std::ambient_authority()).unwrap();
        for name in &names {
            deeper.create_dir(name).unwrap();
            deeper = deeper.open_dir(name).unwrap();
        }
        deeper.write("f.txt", "long").unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(format!("{folder}/a/b/f.txt"), "in").unwrap();
        std::fs::write(format!("{outside}/secret.txt"), "OUTSIDE").unwrap();
        let link =
            |target: &str, at: &str| std::os::unix::fs::symlink(target, format!("{folder}/{at}")).unwrap();
        link("b/f.txt", "a/rel_in");
        link("../../outside/secret.txt", "a/rel_out");
        link(&format!("{folder}/a/b/f.txt"), "a/abs_in");
        link("..", "a/up");
        link("b", "a/folder_link");
        let fs = fs_in(&folder);
        let paths = [
            "a/b/f.txt".to_owned(),
            "a/rel_in".to_owned(),
            "a/rel_out".to_owned(),
            "a/abs_in".to_owned(),
            "a/up/a/b/f.txt".to_owned(),
            "a/folder_link/f.txt".to_owned(),
            "a/b".to_owned(),
            "a/none.txt".to_owned(),
            "a/b/f.txt/inside".to_owned(),
            "a/b/f.txt/..namedfork/rsrc".to_owned(),
            format!("a{long}/f.txt"),
        ];
        for path in &paths {
            let at = Value::str(&format!("{folder}/{path}"));
            for method in ["exists", "read_text", "read_bytes", "metadata"] {
                let one_call = call(&fs, method, std::slice::from_ref(&at));
                crate::stdlib::fs::walk_only(true);
                let walked = call(&fs, method, std::slice::from_ref(&at));
                crate::stdlib::fs::walk_only(false);
                assert_eq!(format!("{one_call:?}"), format!("{walked:?}"), "`{method}` of `{path}`");
            }
        }
        // A file written through one call is read back through the walk, and the other way round.
        for (writer, reader) in [(false, true), (true, false)] {
            let at = Value::str(&format!("{folder}/a/b/written.txt"));
            crate::stdlib::fs::walk_only(writer);
            ok(call(&fs, "write_text", &[at.clone(), Value::str(&format!("{writer}"))]));
            crate::stdlib::fs::walk_only(reader);
            assert_eq!(ok(call(&fs, "read_text", &[at])), Value::str(&format!("{writer}")));
            crate::stdlib::fs::walk_only(false);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The same on Windows: links in, out, absolute and up, a folder, a missing file and folder, a
    /// file taken for a folder, and a file's name in other letters.
    #[cfg(windows)]
    #[test]
    fn a_path_looked_up_in_one_call_on_windows_answers_as_the_walk_does() {
        use std::os::windows::fs::{symlink_dir, symlink_file};
        let base = scratch("one-call");
        let (folder, outside) = (format!("{base}/box"), format!("{base}/outside"));
        std::fs::create_dir_all(format!("{folder}/a/b")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(format!("{folder}/a/b/f.txt"), "in").unwrap();
        std::fs::write(format!("{outside}/secret.txt"), "OUTSIDE").unwrap();
        symlink_file("b\\f.txt", format!("{folder}/a/rel_in")).unwrap();
        symlink_file("..\\..\\outside\\secret.txt", format!("{folder}/a/rel_out")).unwrap();
        symlink_file(format!("{folder}/a/b/f.txt"), format!("{folder}/a/abs_in")).unwrap();
        symlink_dir("..", format!("{folder}/a/up")).unwrap();
        symlink_dir("..\\..\\outside", format!("{folder}/a/folder_out")).unwrap();
        symlink_dir("b", format!("{folder}/a/folder_link")).unwrap();
        let fs = fs_in(&folder);
        for path in [
            "a/b/f.txt",
            "a\\b\\f.txt",
            "A/B/F.TXT",
            "a/rel_in",
            "a/rel_out",
            "a/abs_in",
            "a/up/a/b/f.txt",
            "a/folder_out/secret.txt",
            "a/folder_link/f.txt",
            "a/folder_link",
            "a/b",
            "a/none.txt",
            "a/none/f.txt",
            "a/b/f.txt/inside",
            "a/b/f<g",
        ] {
            let at = Value::str(&format!("{folder}/{path}"));
            for method in ["exists", "read_text", "read_bytes", "metadata"] {
                let one_call = format!("{:?}", call(&fs, method, std::slice::from_ref(&at)));
                crate::stdlib::fs::walk_only(true);
                let walked = format!("{:?}", call(&fs, method, std::slice::from_ref(&at)));
                crate::stdlib::fs::walk_only(false);
                assert_eq!(one_call, walked, "`{method}` of `{path}`");
                assert!(!one_call.contains("OUTSIDE"), "`{method}` of `{path}` reached outside");
            }
        }
        // A file written through one call is read back through the walk, and the other way round.
        for (writer, reader) in [(false, true), (true, false)] {
            let at = Value::str(&format!("{folder}/a/b/written.txt"));
            crate::stdlib::fs::walk_only(writer);
            ok(call(&fs, "write_text", &[at.clone(), Value::str(&format!("{writer}"))]));
            crate::stdlib::fs::walk_only(reader);
            assert_eq!(ok(call(&fs, "read_text", &[at])), Value::str(&format!("{writer}")));
            crate::stdlib::fs::walk_only(false);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The race that the kernel's beneath flag alone loses (Fable 5.2's review of the one-call
    /// design, finding 1): another thread moves a folder holding a link to `..` out of a narrowed
    /// `Fs`'s folder, and back, while the `Fs` reads through that link. A path with a link on it is
    /// never looked up in one call, and the walk goes back up to the folder it came down through, so
    /// no read reaches the folder it was moved into.
    #[cfg(unix)]
    #[test]
    fn a_folder_moved_out_mid_lookup_never_leads_a_read_through_a_link_up_out() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let base = scratch("moved-up");
        let (folder, away) = (format!("{base}/box"), format!("{base}/outside/x"));
        std::fs::create_dir_all(format!("{folder}/a/deep/in")).unwrap();
        std::fs::create_dir_all(&away).unwrap();
        std::fs::write(format!("{folder}/a/secret.txt"), "INSIDE").unwrap();
        std::fs::write(format!("{folder}/a/deep/in/f.txt"), "DEEP").unwrap();
        std::fs::write(format!("{away}/secret.txt"), "OUTSIDE").unwrap();
        std::os::unix::fs::symlink("..", format!("{folder}/a/deep/up")).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let moving = {
            let stop = Arc::clone(&stop);
            let (deep, moved) = (format!("{folder}/a/deep"), format!("{away}/deep"));
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let _ = std::fs::rename(&deep, &moved);
                    let _ = std::fs::rename(&moved, &deep);
                }
            })
        };
        let fs = fs_in(&folder);
        let through = Value::str(&format!("{folder}/a/deep/up/secret.txt"));
        let plain = Value::str(&format!("{folder}/a/deep/in/f.txt"));
        let (mut read, mut refused) = (0, 0);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < until {
            for (at, inside) in [(&through, "INSIDE"), (&plain, "DEEP")] {
                match call(&fs, "read_text", std::slice::from_ref(at)) {
                    Value::Ok(text) => {
                        assert_eq!(*text, Value::str(inside), "a read through a link up reached outside");
                        read += 1;
                    }
                    _ => refused += 1,
                }
            }
        }
        stop.store(true, Ordering::Relaxed);
        moving.join().unwrap();
        let _ = std::fs::remove_dir_all(&base);
        assert!(read > 0 && refused > 0, "{read} read, {refused} refused: the move never raced the reads");
    }

    /// `.` and `..` are worked out, so a path can't climb out of a folder by naming its parent.
    #[test]
    fn a_path_is_made_plain() {
        let here = plain(&std::env::current_dir().unwrap_or_default());
        assert_eq!(absolute("a/./b/../c"), format!("{}/a/c", here.trim_end_matches('/')));
        assert!(inside(&absolute("saves/game.json"), &absolute("saves")));
        assert!(!inside(&absolute("saves/../secret"), &absolute("saves")));
        assert!(!inside(&absolute("savesmore/x"), &absolute("saves")));
        assert!(inside("/anything", "/"));
    }

    /// The folder the program runs in is asked of the system once, and kept.
    #[test]
    fn the_folder_a_program_runs_in_is_asked_for_once() {
        use std::borrow::Cow;
        let (Cow::Borrowed(first), Cow::Borrowed(again)) = (here(), here()) else {
            panic!("the folder was asked for again")
        };
        assert!(std::ptr::eq(first, again));
        assert_eq!(first, std::env::current_dir().unwrap());
    }

    /// A host is matched by name as it's written, `*.` covering what's under a domain but not the
    /// domain itself, an address as itself, and `:port` holding it to that port.
    #[test]
    fn hosts_match_as_written() {
        use super::host_allowed;
        let listed = ["api.example.com", "*.cdn.test", "10.0.0.5:5432", "[::1]:8080", "Mixed.Case"];
        for (host, port) in [
            ("api.example.com", 443),
            ("API.Example.com", 80),
            ("a.cdn.test", 443),
            ("a.b.cdn.test", 443),
            ("10.0.0.5", 5432),
            ("[::1]", 8080),
            ("::1", 8080),
            ("mixed.case", 1),
        ] {
            assert!(host_allowed(listed, host, port), "{host}:{port}");
        }
        for (host, port) in [
            ("example.com", 443),
            ("evil-api.example.com", 443),
            ("api.example.com.evil.test", 443),
            ("cdn.test", 443),
            ("xcdn.test", 443),
            ("10.0.0.5", 5433),
            ("10.0.0.6", 5432),
            ("::1", 8081),
        ] {
            assert!(!host_allowed(listed, host, port), "{host}:{port}");
        }
    }

    /// Narrowing a `Net` or an `Fs` again only takes more away, whichever way round.
    #[test]
    fn narrowing_again_only_takes_more_away() {
        use super::{CLIENT, EVERYWHERE, READ_ONLY, SERVER};
        let limited = |value: Value| match value {
            Value::Limited(limited) => limited,
            other => panic!("not narrowed: {other:?}"),
        };
        let mut never =
            |_: Capability, method: &str, _: &[Value]| -> Result<Value, fennec_syntax::Diagnostic> {
                panic!("`{method}` reached the whole capability")
            };
        let client = Rc::new(Limited {
            capability: Capability::Net,
            allowed: vec![Rc::from(EVERYWHERE), Rc::from(CLIENT)],
        });
        let both = limited(narrowed(&client, "server", &[], (true, Span::default()), &mut never).unwrap());
        assert!(both.has(CLIENT) && both.has(SERVER));
        let hosts = Value::list(vec![Value::str("A.test"), Value::str("b.test")]);
        let some =
            limited(narrowed(&client, "hosts", &[hosts], (true, Span::default()), &mut never).unwrap());
        assert!(!some.has(EVERYWHERE) && some.has(CLIENT));
        assert_eq!(some.named().map(ToString::to_string).collect::<Vec<_>>(), ["a.test", "b.test"]);
        let fewer = Value::list(vec![Value::str("b.test"), Value::str("c.test")]);
        let fewer = limited(narrowed(&some, "hosts", &[fewer], (true, Span::default()), &mut never).unwrap());
        assert_eq!(fewer.named().map(ToString::to_string).collect::<Vec<_>>(), ["b.test"]);
        let fs = Rc::new(Limited { capability: Capability::Fs, allowed: vec![Rc::from(absolute("saves"))] });
        let reading = limited(narrowed(&fs, "read_only", &[], (true, Span::default()), &mut never).unwrap());
        assert!(reading.has(READ_ONLY) && reading.named().count() == 1);
    }

    /// What Windows reads as more than a path's text says is found anywhere, so it's tested here on
    /// every system, though only a narrowed `Fs` on Windows refuses it.
    #[test]
    fn windows_tricks_in_a_path_are_found() {
        use super::windows_trick;
        for fine in [
            "saves/game.json",
            "saves\\game.json",
            "a/./b/../c",
            "C:/data/x",
            "c:\\data\\x",
            "C:",
            "\\\\server\\share\\x",
            "notes.txt",
            ".hidden",
            "console.txt",
            "COM10",
            "nullable",
        ] {
            assert_eq!(windows_trick(fine), None, "{fine}");
        }
        for (asked, said) in [
            ("\\\\?\\C:\\data\\..\\x", "starts with"),
            ("//?/C:/x", "starts with"),
            ("\\\\.\\PhysicalDrive0", "starts with"),
            ("saves/.. /secret", "ends in"),
            ("saves\\x.\\y", "ends in"),
            ("saves/secret.", "ends in"),
            ("saves/CON", "device"),
            ("saves/nul.txt", "device"),
            ("Aux", "device"),
            ("saves\\com1", "device"),
            ("LPT9.log", "device"),
            ("CON .txt", "device"),
            ("box/inside.txt::$DATA", "holds a `:`"),
            ("box\\sub::$INDEX_ALLOCATION\\deep.txt", "holds a `:`"),
            ("box/inside.txt:hidden", "holds a `:`"),
            ("config.toml::$DATA", "holds a `:`"),
            ("C:name.txt", "holds a `:`"),
            ("saves/C:/x", "holds a `:`"),
        ] {
            let found = windows_trick(asked).unwrap_or_default();
            assert!(found.contains(said), "{asked}: {found}");
        }
    }

    /// On Windows, a narrowed `Fs` refuses what Windows reads as more than its text says, before it
    /// looks at the disk: `.. ` climbing out, a device, and a path that turns Windows' reading off.
    #[cfg(windows)]
    #[test]
    fn a_narrowed_fs_on_windows_refuses_its_tricks() {
        let folder = scratch("windows-tricks");
        std::fs::create_dir_all(format!("{folder}/inside")).unwrap();
        std::fs::write(format!("{folder}/secret.txt"), "outside").unwrap();
        std::fs::write(format!("{folder}/inside/fine.txt"), "inside").unwrap();
        let fs = fs_in(&format!("{folder}/inside"));
        for asked in [
            format!("{folder}/inside/.. /secret.txt"),
            format!("{folder}\\inside\\..\\secret.txt"),
            format!("{folder}/inside/secret.txt."),
            format!("{folder}/inside/CON"),
            format!("{folder}/inside/nul.txt"),
            format!("\\\\?\\{}\\inside\\..\\secret.txt", folder.replace('/', "\\")),
        ] {
            let read = call(&fs, "read_text", &[Value::str(&asked)]);
            assert!(matches!(read, Value::Err(_)), "{asked}: {read:?}");
        }
        // Either separator, mixed, reaches what's inside.
        let mixed = Value::str(&format!("{folder}\\inside/fine.txt"));
        assert!(matches!(call(&fs, "read_text", &[mixed]), Value::Ok(_)));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// On Windows, a narrowed `Fs` refuses a `:` in a path, which names a stream of a file or
    /// folder: a second name for what's inside, which got past a rule a program makes by name, as a
    /// server refusing `.toml` served `config.toml::$DATA`. A read of a file's stream gave the file,
    /// a folder's was listed, a remove of one removed the file, and a write to one failed and left
    /// a stray `.name` beside it (#2894). Each is refused before the disk is touched, as is a path
    /// from a drive's own current folder, `C:name`.
    #[cfg(windows)]
    #[test]
    fn a_narrowed_fs_on_windows_refuses_a_files_streams() {
        let folder = scratch("windows-streams");
        std::fs::create_dir_all(format!("{folder}/box/sub")).unwrap();
        std::fs::write(format!("{folder}/box/inside.txt"), "inside").unwrap();
        std::fs::write(format!("{folder}/box/victim.txt"), "victim").unwrap();
        std::fs::write(format!("{folder}/box/sub/deep.txt"), "deep").unwrap();
        let fs = fs_in(&format!("{folder}/box"));
        let at = |rest: &str| Value::str(&format!("{folder}/box/{rest}"));
        let refused =
            |got: &Value| matches!(got, Value::Err(_)) && format!("{got:?}").contains("holds a `:`");
        let read = call(&fs, "read_text", &[at("inside.txt::$DATA")]);
        assert!(refused(&read), "{read:?}");
        let deep = call(&fs, "read_text", &[at("sub::$INDEX_ALLOCATION/deep.txt")]);
        assert!(refused(&deep), "{deep:?}");
        let listed = call(&fs, "list_dir", &[at("sub::$INDEX_ALLOCATION")]);
        assert!(refused(&listed), "{listed:?}");
        let removed = call(&fs, "remove", &[at("victim.txt::$DATA")]);
        assert!(refused(&removed), "{removed:?}");
        assert_eq!(std::fs::read_to_string(format!("{folder}/box/victim.txt")).unwrap(), "victim");
        let written = call(&fs, "write_text", &[at("inside.txt:hidden"), Value::str("x")]);
        assert!(refused(&written), "{written:?}");
        // A drive's letter is let through only alone in front. `C:` and a path after it with no
        // separator is read from that drive's own current folder, not the `Fs`'s: with that
        // folder at the drive's root, as it is when the program runs on another drive, this names
        // `box/inside.txt`, and it's refused for its `:`. `C:\x` is a whole path, outside the box.
        let whole = absolute(&format!("{folder}/box"));
        let (drive, rest) = whole.split_at(2);
        let from_the_drive = Value::str(&format!("{drive}{}/inside.txt", rest.trim_start_matches('/')));
        let drive_relative = call(&fs, "read_text", &[from_the_drive]);
        assert!(refused(&drive_relative), "{drive_relative:?}");
        let rooted = call(&fs, "read_text", &[Value::str(&format!("{drive}\\x"))]);
        let outside = format!("{rooted:?}");
        assert!(
            matches!(rooted, Value::Err(_)) && outside.contains("outside what this Fs can reach"),
            "{outside}"
        );
        let mut names: Vec<String> = std::fs::read_dir(format!("{folder}/box"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["inside.txt", "sub", "victim.txt"], "a stray file was left");
        // The file itself, by its one name, is read as ever.
        assert_eq!(ok(call(&fs, "read_text", &[at("inside.txt")])), Value::str("inside"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// On Windows, `\\` separates a path's parts too, so `..` written with it climbs as with `/`,
    /// and a path the system made whole compares with one written plainly.
    #[cfg(windows)]
    #[test]
    fn windows_paths_cant_climb_out_with_backslashes() {
        assert!(!inside(&absolute("saves/..\\..\\secret"), &absolute("saves")));
        assert!(!inside(&absolute("saves\\..\\secret"), &absolute("saves")));
        assert!(inside(&absolute("saves\\game.json"), &absolute("saves")));
        assert_eq!(plain(std::path::Path::new("\\\\?\\C:\\Users\\a")), "C:/Users/a");
        assert!(inside("C:/x", "C:/"));
    }

    /// On Windows, removing a link to a folder takes the link away and leaves the folder, by a
    /// narrowed `Fs` and the whole one, as on the Mac and Linux, where it was refused as a file. A
    /// path through a link leading up out of a narrowed `Fs`'s folder is refused for leading
    /// outside, as it is on the others (#2895).
    #[cfg(windows)]
    #[test]
    fn a_link_to_a_folder_on_windows_is_removed_and_one_leading_up_is_outside() {
        let folder = scratch("windows-links");
        std::fs::create_dir_all(format!("{folder}/box/real")).unwrap();
        std::fs::write(format!("{folder}/box/real/kept.txt"), "kept").unwrap();
        std::fs::write(format!("{folder}/secret.txt"), "outside").unwrap();
        let link = |target: &str, name: &str| {
            std::os::windows::fs::symlink_dir(target, format!("{folder}/box/{name}")).unwrap();
        };
        link("real", "narrowed");
        link("real", "whole");
        link("..\\..\\..", "up");
        link("C:\\", "root");
        link("real\\..\\..\\..", "sub");
        let fs = fs_in(&format!("{folder}/box"));
        let at = |rest: &str| Value::str(&format!("{folder}/box/{rest}"));
        assert_eq!(ok(call(&fs, "remove", &[at("narrowed")])), Value::Unit);
        let whole = crate::stdlib::fs::real_fs("remove", &[at("whole")], Span::default()).unwrap();
        assert_eq!(ok(whole), Value::Unit);
        for name in ["narrowed", "whole"] {
            assert!(std::fs::symlink_metadata(format!("{folder}/box/{name}")).is_err(), "{name} is left");
        }
        assert_eq!(std::fs::read_to_string(format!("{folder}/box/real/kept.txt")).unwrap(), "kept");
        // cap-std takes `..` alone as leading outside, and these as bad names.
        for through in ["up/secret.txt", "root/x", "sub/up/secret.txt"] {
            let read = call(&fs, "read_text", &[at(through)]);
            let said = format!("{read:?}");
            assert!(
                matches!(read, Value::Err(_)) && said.contains("outside what this Fs can reach"),
                "{through}: {said}"
            );
        }
        // A bad name of the program's own, with no link to blame, is still one.
        let named = format!("{:?}", call(&fs, "read_text", &[at("real/a<b")]));
        assert!(named.contains("can't be a file's name"), "{named}");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
