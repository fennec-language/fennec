//! `Stderr`, standard error, which a program writes what isn't its output to: warnings, errors and
//! logs. Its methods are `Writer`'s: `write(data)` for bytes, `write_text(text)`, `write_line(text)`
//! and `flush()`. Each is handed to standard error's writer at once, with nothing held back, so a
//! slow reader holds up only what writes to it (see `embed::writer`). A write that fails, as when
//! standard error is closed, is said with an `IoError` by the next write or `flush()`, which waits
//! for everything written before it to go out. A test's `Stderr` is a fake that keeps what's
//! written, for the test's `captured()`.

use std::rc::Rc;

use fennec_syntax::{Diagnostic, Span};

use crate::value::{Capability, Value};

/// What a method of `Stderr` writes, or `None` for `flush`, which writes nothing.
fn what_to_write(method: &str, args: &[Value], at: Span) -> Result<Option<Vec<u8>>, Diagnostic> {
    match (method, args) {
        ("write", [Value::Bytes(data)]) => Ok(Some(data.to_vec())),
        ("write_text", [Value::Str(text)]) => Ok(Some(text.as_bytes().to_vec())),
        ("write_line", [Value::Str(text)]) => Ok(Some(format!("{text}\n").into_bytes())),
        ("flush", []) => Ok(None),
        ("write" | "write_text" | "write_line" | "flush", _) => {
            Err(Diagnostic::new(format!("wrong arguments to `{method}`"), at))
        }
        _ => Err(crate::methods::no_method(&Value::Capability(Capability::Stderr), method, at)),
    }
}

/// A method of the real `Stderr`.
pub(crate) fn written(method: &str, args: &[Value], at: Span) -> Result<Value, Diagnostic> {
    use crate::embed::writer::{Stream, write_owned, written};
    let done = match what_to_write(method, args, at)? {
        Some(data) => write_owned(Stream::Err, data),
        None => written(Stream::Err),
    };
    Ok(match done {
        Ok(()) => Value::Ok(Rc::new(Value::Unit)),
        Err(error) => crate::stdlib::fs::io_error(&error.to_string()),
    })
}

/// A method of a test's fake `Stderr`, which keeps what's written in the test's capture.
pub(crate) fn faked(
    capture: &crate::fakes::Capture,
    method: &str,
    args: &[Value],
    at: Span,
) -> Result<Value, Diagnostic> {
    if let Some(data) = what_to_write(method, args, at)? {
        capture.error(&String::from_utf8_lossy(&data));
    }
    Ok(Value::Ok(Rc::new(Value::Unit)))
}
