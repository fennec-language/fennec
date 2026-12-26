//! JSON, message framing and file URIs.

use std::io::{BufRead, Cursor, Read, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

use fennec_lsp::{Json, path_of, read, serve, uri_of, write};

#[test]
fn json_reads_and_writes_back_the_same() {
    let text = r#"{"a":[1,2.5,-3e2,true,false,null],"b":"line\nquote\" slash\\ tab\t é 🦊","c":{}}"#;
    let value = Json::parse(text).unwrap();
    assert_eq!(value.at(&["a"]).and_then(Json::as_array).map(<[Json]>::len), Some(6));
    assert_eq!(value.get("b").and_then(Json::as_str), Some("line\nquote\" slash\\ tab\t é 🦊"));
    assert_eq!(Json::parse(&value.to_string()), Some(value));
}

#[test]
fn json_escapes_read_as_their_characters() {
    let value = Json::parse(r#""\u00e9\ud83e\udd8a\/""#).unwrap();
    assert_eq!(value.as_str(), Some("é🦊/"));
    // Half a pair by itself, before text, another escape, a whole pair and the end.
    let halves = Json::parse(r#""\ud83ea\ud83e\n\ud83e\ud83e\udd8a\udd8a\ud83e""#).unwrap();
    assert_eq!(halves.as_str(), Some("\u{fffd}a\u{fffd}\n\u{fffd}🦊\u{fffd}\u{fffd}"));
}

#[test]
fn broken_json_reads_as_nothing() {
    for text in ["", "{", "[1,]", r#"{"a" 1}"#, "tru", r#""\ud83e\u12""#, "1 2", r#""\x""#] {
        assert_eq!(Json::parse(text), None, "{text}");
    }
    let deep = "[".repeat(1000) + &"]".repeat(1000);
    assert_eq!(Json::parse(&deep), None);
}

#[test]
fn messages_are_framed_by_their_length() {
    let mut bytes = Vec::new();
    let message = Json::object([("id", Json::number(1)), ("text", Json::string("é"))]);
    write(&mut bytes, &message).unwrap();
    assert!(bytes.starts_with(b"Content-Length: 20\r\n\r\n"), "{}", String::from_utf8_lossy(&bytes));
    write(&mut bytes, &Json::Null).unwrap();
    let mut input = Cursor::new(bytes);
    assert_eq!(read(&mut input).unwrap(), Some(message));
    assert_eq!(read(&mut input).unwrap(), Some(Json::Null));
    assert_eq!(read(&mut input).unwrap(), None);
}

#[test]
fn a_session_served_over_bytes_shuts_down_cleanly() {
    let mut input = Vec::new();
    for message in [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"shutdown"}"#,
        r#"{"jsonrpc":"2.0","method":"exit"}"#,
    ] {
        write(&mut input, &Json::parse(message).unwrap()).unwrap();
    }
    let mut output = Vec::new();
    assert!(serve(Cursor::new(input), &mut output).unwrap());
    let mut answers = Cursor::new(output);
    let initialized = read(&mut answers).unwrap().unwrap();
    assert_eq!(initialized.at(&["result", "capabilities", "hoverProvider"]), Some(&Json::Bool(true)));
    assert_eq!(read(&mut answers).unwrap().unwrap().get("result"), Some(&Json::Null));
    assert_eq!(read(&mut answers).unwrap(), None);
}

/// Served, a session publishes a program's mistakes first, then again with what the linter finds
/// and what may copy, and `fennec/settled` is answered only once that's published.
#[test]
fn a_served_session_publishes_lints_after_mistakes_and_before_it_says_it_has_settled() {
    let dir =
        fennec_temp::Temp::at(std::env::temp_dir().join(format!("fennec-lsp-served-{}", std::process::id())));
    std::fs::create_dir_all(&dir).unwrap();
    let path = std::fs::canonicalize(&*dir).unwrap().join("main.fen");
    let text = "def main(stdout: Stdout):\n    pass\n    stdout.print(1)\n";
    std::fs::write(&path, text).unwrap();
    let document = Json::object([
        ("uri", Json::string(uri_of(&path))),
        ("languageId", Json::string("fennec")),
        ("version", Json::number(1)),
        ("text", Json::string(text)),
    ]);
    let mut input = Vec::new();
    for message in [
        Json::object([
            ("id", Json::number(1)),
            ("method", Json::string("initialize")),
            ("params", Json::object([])),
        ]),
        Json::object([
            ("method", Json::string("textDocument/didOpen")),
            ("params", Json::object([("textDocument", document)])),
        ]),
        Json::object([("id", Json::number(2)), ("method", Json::string("fennec/settled"))]),
        Json::object([("id", Json::number(3)), ("method", Json::string("shutdown"))]),
        Json::object([("method", Json::string("exit"))]),
    ] {
        write(&mut input, &message).unwrap();
    }
    let mut output = Vec::new();
    assert!(serve(Cursor::new(input), &mut output).unwrap());
    let mut answers = Cursor::new(output);
    let mut said = Vec::new();
    while let Some(answer) = read(&mut answers).unwrap() {
        let codes: Vec<&str> = answer
            .at(&["params", "diagnostics"])
            .and_then(Json::as_array)
            .unwrap_or(&[])
            .iter()
            .filter_map(|diagnostic| diagnostic.get("code")?.as_str())
            .collect();
        said.push(match answer.get("id").and_then(Json::as_usize) {
            Some(id) => format!("answer {id}"),
            None => format!("published {codes:?}"),
        });
    }
    assert_eq!(said, ["answer 1", "published []", "published [\"needless-pass\"]", "answer 2", "answer 3"]);
}

/// What an editor sends, saying once all of it has been read.
struct Sent(Cursor<Vec<u8>>, Sender<()>);

impl Read for Sent {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(into)
    }
}

impl BufRead for Sent {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        let left = self.0.fill_buf()?;
        if left.is_empty() {
            let _ = self.1.send(());
        }
        Ok(left)
    }

    fn consume(&mut self, amount: usize) {
        self.0.consume(amount);
    }
}

/// What a server answers, held up at its first answer until everything sent to it has been read,
/// as an editor that sends faster than it's answered has it.
struct Slow(Vec<u8>, Receiver<()>);

impl Write for Slow {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.is_empty() {
            let _ = self.1.recv();
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Someone typing sends changes faster than each is checked, so only the newest text waiting is,
/// and a request called off while it waits is answered as one, not worked out. Each waiting change
/// was checked in its turn, half a second each in a program that uses std.crypto, so what an editor
/// showed was ten seconds behind after twenty quick changes.
#[test]
fn quick_changes_are_checked_once_and_requests_called_off_arent_worked_out() {
    let dir =
        fennec_temp::Temp::at(std::env::temp_dir().join(format!("fennec-lsp-quick-{}", std::process::id())));
    std::fs::create_dir_all(&dir).unwrap();
    let path = std::fs::canonicalize(&*dir).unwrap().join("main.fen");
    let uri = Json::string(uri_of(&path));
    let text = |count: usize| format!("def main(stdout: Stdout):\n    stdout.print(missing_{count})\n");
    std::fs::write(&path, text(0)).unwrap();
    let notified =
        |method: &str, params: Json| Json::object([("method", Json::string(method)), ("params", params)]);
    let hover = |id: usize| {
        let position = Json::object([("line", Json::number(0)), ("character", Json::number(4))]);
        let params =
            Json::object([("textDocument", Json::object([("uri", uri.clone())])), ("position", position)]);
        Json::object([
            ("id", Json::number(id)),
            ("method", Json::string("textDocument/hover")),
            ("params", params),
        ])
    };
    let mut messages = vec![
        Json::object([("id", Json::number(1)), ("method", Json::string("initialize"))]),
        notified(
            "textDocument/didOpen",
            Json::object([(
                "textDocument",
                Json::object([("uri", uri.clone()), ("text", Json::string(text(0)))]),
            )]),
        ),
    ];
    for count in 1..=40 {
        let change = Json::object([("text", Json::string(text(count)))]);
        messages.push(notified(
            "textDocument/didChange",
            Json::object([
                ("textDocument", Json::object([("uri", uri.clone())])),
                ("contentChanges", Json::Array(vec![change])),
            ]),
        ));
        // Each hover but the one after the 20th change is called off by the next change.
        messages.push(hover(100 + count));
        if count != 20 {
            messages.push(notified("$/cancelRequest", Json::object([("id", Json::number(100 + count))])));
        }
    }
    messages.push(Json::object([("id", Json::number(2)), ("method", Json::string("shutdown"))]));
    messages.push(notified("exit", Json::Null));
    let mut input = Vec::new();
    for message in &messages {
        write(&mut input, message).unwrap();
    }
    let (read_all, all_read) = channel();
    let mut output = Slow(Vec::new(), all_read);
    assert!(serve(Sent(Cursor::new(input), read_all), &mut output).unwrap());
    let mut answers = Cursor::new(output.0);
    let (mut published, mut called_off, mut hovered) = (Vec::new(), 0, Vec::new());
    while let Some(answer) = read(&mut answers).unwrap() {
        if let Some(diagnostics) = answer.at(&["params", "diagnostics"]).and_then(Json::as_array) {
            let said = diagnostics.iter().filter_map(|found| found.get("message")?.as_str());
            published.extend(said.filter_map(|said| said.lines().next()).map(str::to_owned));
        } else if answer.at(&["error", "message"]).is_some() {
            called_off += 1;
        } else if let Some(id) = answer.get("id").and_then(Json::as_usize).filter(|id| *id > 100) {
            hovered.push(id);
        }
    }
    let missing = |count: usize| format!("`missing_{count}` doesn't exist");
    assert_eq!(published, [missing(0), missing(20), missing(40)]);
    assert_eq!((called_off, hovered), (39, vec![120]));
}

#[test]
fn file_uris_round_trip_through_paths() {
    let path = Path::new("/home/kit/my game/src/main.fen");
    let uri = uri_of(path);
    assert_eq!(uri, "file:///home/kit/my%20game/src/main.fen");
    assert_eq!(path_of(&uri).as_deref(), Some(path));
    assert_eq!(path_of("file:///C:/games/main.fen").as_deref(), Some(Path::new("C:/games/main.fen")));
    assert_eq!(path_of("untitled:Untitled-1"), None);
    let resolved = uri_of(Path::new(r"\\?\C:\games\main.fen"));
    assert_eq!(resolved, "file:///C:/games/main.fen", "a resolved Windows path");
}
