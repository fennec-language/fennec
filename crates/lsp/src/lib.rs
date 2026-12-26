//! Fennec's language server, which editors and AI agents talk to over the Language Server
//! Protocol. It checks a document's program as it's edited, unsaved text and all, and
//! answers with:
//!
//! - diagnostics, the checker's errors, published for every file of the program as soon as
//!   they're found, then again with what the linter finds and what may copy, which take longer;
//! - each diagnostic's fix as a code action, the edit `fennec fix` would make;
//! - go to definition, for names, members, types, enum cases, named arguments, the cases a
//!   pattern names and the modules of a kit;
//! - hover, showing a declaration's signature as written and its `##` doc comment, or what
//!   a local name holds;
//! - find references and rename, which know scopes and types, so a local of the same name
//!   elsewhere isn't touched;
//! - a document's outline;
//! - completion of names in scope, members after a dot and enum cases;
//! - signature help inside a call's parentheses;
//! - inlay hints: inferred types of local names, parameter names at calls, and copies in loops;
//! - formatting, with `fennec fmt`'s one style.
//!
//! `fennec lsp` runs it, in the build daemon when there is one, so every editor shares the
//! daemon's engine and cache.

mod aliases;
mod analysis;
mod completion;
mod declaration;
mod definition;
mod findings;
mod inlay;
mod json;
mod library;
mod references;
mod session;
mod signature;
mod symbols;
mod text;
mod typed;
mod wire;

use std::collections::VecDeque;
use std::io::{self, BufRead, Write};
use std::sync::mpsc;

pub use json::Json;
pub use session::Session;
pub use text::{path_of, uri_of};
pub use wire::{read, write};

/// Serves one editor over `input` and `output` until it says it's done or goes away.
/// Returns whether it shut down as the protocol asks, for the exit code.
///
/// A program's mistakes are published as soon as the checker has found them. Before working out
/// what the linter finds and what may copy, which take longer, it answers whatever the editor has
/// sent meanwhile, as the hovers and outlines an editor asks for on opening a file, from what the
/// checker found. So `input` is read on a thread of its own, which is left reading once the
/// session ends: whatever runs this closes `input`, or ends, to stop it.
///
/// Someone typing changes a file faster than a check of it takes, so only the newest text of those
/// waiting is checked, and a request the editor has called off meanwhile is worked out for no one:
/// otherwise the mistakes shown fall further behind the text with each key.
pub fn serve(input: impl BufRead + Send + 'static, output: &mut dyn Write) -> io::Result<bool> {
    let (sender, received) = mpsc::channel();
    let mut input = input;
    std::thread::Builder::new().spawn(move || {
        loop {
            let message = read(&mut input);
            let more = matches!(message, Ok(Some(_)));
            if sender.send(message).is_err() || !more {
                return;
            }
        }
    })?;
    let mut session = Session::staged();
    let mut waiting = VecDeque::new();
    loop {
        waiting.extend(received.try_iter());
        for answer in called_off(&mut waiting) {
            write(output, &answer)?;
        }
        let message = match waiting.pop_front() {
            Some(message) => message,
            None if session.pending() => {
                for answer in session.finish() {
                    write(output, &answer)?;
                }
                continue;
            }
            None => received.recv().unwrap_or(Ok(None)),
        };
        let Some(message) = message? else { return Ok(false) };
        if let Some(Ok(Some(next))) = waiting.front()
            && replaces(next, &message)
        {
            continue;
        }
        for answer in session.handle(&message) {
            write(output, &answer)?;
        }
        if session.exited() {
            return Ok(session.shut_down());
        }
    }
}

/// A message as the thread that reads them hands it over.
type Received = io::Result<Option<Json>>;

/// The document a `didChange` gives a new text, and None for any other message. Documents are
/// synced whole, so that's all of its text.
fn retyped(message: &Json) -> Option<&str> {
    let changes = message.at(&["params", "contentChanges"]).and_then(Json::as_array)?;
    changes.last()?.get("text")?.as_str()?;
    let is_retyped = message.get("method").and_then(Json::as_str) == Some("textDocument/didChange");
    is_retyped.then(|| message.at(&["params", "textDocument", "uri"])?.as_str()).flatten()
}

/// Whether `next` gives the document `message` changes a newer text, so nothing would see the older.
fn replaces(next: &Json, message: &Json) -> bool {
    retyped(message).is_some_and(|uri| retyped(next) == Some(uri))
}

/// Takes out each request that's waiting along with the editor's word to call it off, and gives
/// back the protocol's answer to it. One that's been answered by then has nothing to call off.
fn called_off(waiting: &mut VecDeque<Received>) -> Vec<Json> {
    let field = |message: &Received, name: &str| message.as_ref().ok()?.as_ref()?.get(name).cloned();
    let call_off = Json::string("$/cancelRequest");
    let mut answers = Vec::new();
    while let Some(at) = waiting.iter().position(|sent| field(sent, "method").as_ref() == Some(&call_off)) {
        let Some(Ok(Some(called))) = waiting.remove(at) else { continue };
        let Some(id) = called.at(&["params", "id"]).cloned() else { continue };
        let request = waiting.iter().take(at).position(|sent| field(sent, "id").as_ref() == Some(&id));
        if request.is_some_and(|request| waiting.remove(request).is_some()) {
            answers.push(session::called_off(id));
        }
    }
    answers
}
