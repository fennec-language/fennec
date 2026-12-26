//! The files of a program with several, so a span can be traced back to its file and line.

use std::fmt::Write as _;

use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// Every file of a program, each at its own range of byte offsets. A file parsed with
/// `parse_at(source, base)` has spans in `base..base + len`, so spans from different files
/// never overlap and one `Span` says which file it's in.
///
/// Each file starts at a slot of its own, 256 KiB apart, so a change to one file's length
/// moves no other file's spans, and what's worked out from a file's text keeps its spans from one
/// build to the next. A file longer than a slot fills as many as it needs. Past `SLOTS_END`, the
/// files left are packed one after another, as all of them were before: theirs move when an
/// earlier one's length changes.
#[derive(Clone, Debug, Default)]
pub struct Sources {
    files: Vec<File>,
    /// Each import that loads files of the program or its kits, with a file it loads, by its path.
    imports: Vec<(Span, String)>,
}

/// How far apart files start, while there's room for slots: 256 KiB, past nearly any file a
/// person writes, so few fill more than one, while 6,144 fit below `SLOTS_END`.
pub(crate) const SLOT: u32 = 1 << 18;

/// Where the slots end. The files after it are packed, up to `Span::WRITTEN`: a quarter of a
/// gibibyte for those of a program with more than 6,144 slots' worth.
pub(crate) const SLOTS_END: u32 = Span::WRITTEN - (1 << 28);

#[derive(Clone, Debug)]
struct File {
    path: String,
    text: String,
    base: u32,
    /// Where each of its lines starts, worked out the first time a diagnostic is rendered against
    /// it, so rendering many is the same work for each, wherever in the file it points.
    lines: std::sync::OnceLock<Vec<usize>>,
    /// The hash of its text, worked out the first time it's asked for and shared by whatever
    /// asks after: a run keys its parse and its check on it.
    hash: std::sync::OnceLock<fennec_blake3::Hash>,
}

/// What a line declares, past the `export` it may be marked with.
fn past_export(line: &str) -> &str {
    line.strip_prefix("export ").map_or(line, str::trim_start)
}

/// What starts and ends a text of several lines.
const TEXT_OF_LINES: &str = "\"\"\"";

/// The text of several lines that's open after `line`, where `open` is the one open before it, by
/// whether it's raw, as `r"""` starts one. A `"""` in a comment or in a text of one line, as in
/// `"\"\"\""`, starts none.
fn text_left_open(line: &str, open: Option<bool>) -> Option<bool> {
    let mut rest = line;
    if let Some(raw) = open {
        let Some(after) = past(rest, TEXT_OF_LINES, raw) else { return open };
        rest = after;
    }
    while let Some(at) = rest.find(['"', '#']) {
        let (before, from) = rest.split_at(at);
        let raw = before.ends_with('r');
        rest = if let Some(text) = from.strip_prefix(TEXT_OF_LINES) {
            let Some(after) = past(text, TEXT_OF_LINES, raw) else { return Some(raw) };
            after
        } else {
            // After a `#`, the rest of the line is a comment.
            past(from.strip_prefix('"')?, "\"", raw)?
        };
    }
    None
}

/// What's after the first `end` in `text`, one with a backslash before it passed over unless it's
/// `raw`. None when there's none.
fn past<'t>(text: &'t str, end: &str, raw: bool) -> Option<&'t str> {
    let mut rest = text;
    loop {
        let at = rest.find(['"', '\\'])?;
        let from = rest.get(at..)?;
        if let Some(after) = from.strip_prefix(end) {
            return Some(after);
        }
        let mut passed = from.chars();
        if passed.next() == Some('\\') && !raw {
            passed.next();
        }
        rest = passed.as_str();
    }
}

impl Sources {
    pub fn new() -> Self {
        Sources::default()
    }

    /// The span each file's text covers, in the order they were added.
    #[must_use]
    pub fn spans(&self) -> Vec<Span> {
        self.files.iter().map(|file| Span { start: file.base, end: file.end() }).collect()
    }

    /// Whether the files reach where what the compiler writes in starts: a program that long, past
    /// 1.75 GiB with its slots, would have its own text read as the compiler's.
    #[must_use]
    pub fn too_long(&self) -> bool {
        self.files.last().is_some_and(|file| file.end() >= Span::WRITTEN)
    }

    /// Adds a file, shown as `path` in messages. Returns the base offset to parse it at: the next
    /// slot, or past the slots, right after the last file.
    pub fn add(&mut self, path: impl Into<String>, text: impl Into<String>) -> u32 {
        let text = text.into();
        // One byte of room after each file, so a span at its very end stays in it.
        let after = self.files.last().map_or(0, |file| file.end().saturating_add(1));
        let length = u32::try_from(text.len()).unwrap_or(u32::MAX);
        let slot = after.checked_next_multiple_of(SLOT).unwrap_or(u32::MAX);
        // Once one file is packed, the rest are, so bases only grow.
        let packed = self.files.last().is_some_and(|file| file.base >= SLOTS_END);
        let base =
            if !packed && slot.saturating_add(length) < SLOTS_END { slot } else { after.max(SLOTS_END) };
        self.files.push(File {
            path: path.into(),
            text,
            base,
            lines: std::sync::OnceLock::new(),
            hash: std::sync::OnceLock::new(),
        });
        base
    }

    /// How many files start at a slot of their own, when some past them are packed: those whose
    /// spans move when an earlier one's length changes.
    #[must_use]
    pub fn packed_past(&self) -> Option<usize> {
        self.files.iter().position(|file| file.base >= SLOTS_END)
    }

    /// Renders a diagnostic against the file it points into. Spans from no file, like the
    /// standard library's, render against the first file, as they do with one file.
    pub fn render(&self, diagnostic: &Diagnostic) -> String {
        let Some(file) = self.file(diagnostic.span).or_else(|| self.files.first()) else {
            return format!("error: {}\n", diagnostic.message);
        };
        let local = |span: Span, file: &File| Span {
            start: span.start.saturating_sub(file.base),
            end: span.end.saturating_sub(file.base),
        };
        let also = diagnostic.also().and_then(|span| {
            let other = self.file(span)?;
            Some(crate::diagnostic::place(&other.path, &other.text, local(span, other), &|at| {
                other.line_of(at)
            }))
        });
        Diagnostic { span: local(diagnostic.span, file), ..diagnostic.clone() }.render_with(
            &file.path,
            &file.text,
            also.as_deref(),
            &|at| file.line_of(at),
        )
    }

    /// Every file, as its path and text, in the order they were added.
    pub fn files(&self) -> impl Iterator<Item = (&str, &str)> {
        self.files.iter().map(|file| (file.path.as_str(), file.text.as_str()))
    }

    /// Renders several diagnostics, a blank line between each.
    pub fn render_all(&self, diagnostics: &[Diagnostic]) -> String {
        let rendered: Vec<String> = diagnostics.iter().map(|diagnostic| self.render(diagnostic)).collect();
        rendered.join("\n")
    }

    /// Where a span starts: its file's path, its line and column (from 1), and that line's
    /// text, without its ending, `\n` or `\r\n`.
    pub fn locate(&self, span: Span) -> Option<(&str, usize, usize, &str)> {
        let file = self.file(span)?;
        let start = usize::try_from(span.start.saturating_sub(file.base)).ok()?.min(file.text.len());
        let before = file.text.get(..start)?;
        let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
        let line_end = file.text.get(start..)?.find('\n').map_or(file.text.len(), |at| start + at);
        let column = file.text.get(line_start..start)?.chars().count() + 1;
        let line = before.matches('\n').count() + 1;
        let text = file.text.get(line_start..line_end)?.trim_end_matches('\r');
        Some((file.path.as_str(), line, column, text))
    }

    /// A failure's call chain, to go under it: the function it failed in, then each call it left
    /// on its way out, innermost first, with the file, line and column of each. Nothing when it
    /// left no call, but for one in a generator, whose rounds are run where it's looped over: that
    /// names the generator. Calls in the standard library's code are said to be there.
    ///
    /// Its lines go under the failure's own, as its `= help:` does: as wide as its gutter, so
    /// under line 10 and up each `=` is under the `|` above it, and after the gutter's blank line
    /// when the failure has no help or note of its own to follow (fennec#3001).
    pub fn render_trace(&self, failure: &Diagnostic, trace: &Trace) -> String {
        if trace.is_empty() && self.function_at(failure.span).is_none_or(|name| name == "main") {
            return String::new();
        }
        let (pad, mut rendered) = self.chain_start(failure);
        self.write_chain(&mut rendered, &pad, failure.span, trace);
        rendered
    }

    /// A test's failure's call chain, as `render_trace` gives it, with the test last, unless the
    /// chain names it already, so a report read apart from the test's name, on standard error
    /// alone, still says which test it's of. Apart from `render_trace`, as every program carries
    /// that one, and only `fennec test` needs this.
    pub fn render_test_trace(&self, failure: &Diagnostic, trace: &Trace, test: &str) -> String {
        let (pad, mut rendered) = self.chain_start(failure);
        // One that failed in the test's own code names it below, as it's called here.
        let in_a_function =
            || self.function_at(failure.span).is_some_and(|name| !name.starts_with("test \""));
        if !trace.is_empty() || in_a_function() {
            self.write_chain(&mut rendered, &pad, failure.span, trace);
        }
        let test = format!("`test \"{test}\"`");
        if !rendered.contains(&test) {
            let _ = writeln!(rendered, "{pad} = in {test}");
        }
        crate::as_shown(&rendered)
    }

    /// How a call chain under `failure` starts, as `render_trace` says: the padding that puts
    /// each `=` under the gutter's `|`, and the gutter's blank line when the failure has no help
    /// or note of its own to follow.
    fn chain_start(&self, failure: &Diagnostic) -> (String, String) {
        let gutter = self.gutter(failure.span);
        let pad = " ".repeat(gutter.unwrap_or(1));
        let mut rendered = String::new();
        if gutter.is_some() && failure.help.is_none() && failure.hint.is_none() && failure.also().is_none() {
            let _ = writeln!(rendered, "{pad} |");
        }
        (pad, rendered)
    }

    /// How wide the gutter `render` gives a failure at `span` is: its line number's width. `None`
    /// when it's rendered without a line of source, in the standard library or in no file.
    fn gutter(&self, span: Span) -> Option<usize> {
        let file = self.file(span).or_else(|| self.files.first())?;
        let local = span.start.saturating_sub(file.base);
        if Span::new(usize::try_from(local).ok()?, usize::try_from(local).ok()?).in_prelude() {
            return None;
        }
        let at = usize::try_from(local).ok()?.min(file.text.len());
        Some(file.line_of(at).0.to_string().len())
    }

    /// Writes a failure's call chain into `rendered`, a line each after `pad`: where it failed,
    /// then each call it left on its way out. Straight into the text, with no list of lines
    /// first, as every program carries it.
    fn write_chain(&self, rendered: &mut String, pad: &str, failed_at: Span, trace: &Trace) {
        let named = |span: Span| match self.function_at(span) {
            Some(name) => format!("`{name}`"),
            None if self.file(span).is_some() => "the program's top level".to_owned(),
            None => "the standard library".to_owned(),
        };
        let _ = writeln!(rendered, "{pad} = in {}", named(failed_at));
        // Calls the standard library's code makes among its own functions all say the same, once.
        let mut lines: Vec<(String, u64)> = Vec::new();
        let mut add = |line: String, times: u64| match lines.last_mut() {
            Some((last, already)) if *last == line => *already += times,
            _ => lines.push((line, times)),
        };
        for (call, times) in &trace.inner {
            add(self.called_from(*call, &named), *times);
        }
        if trace.skipped > 0 {
            add("... more calls".to_owned(), 1);
        }
        for (call, times) in &trace.outer {
            add(self.called_from(*call, &named), *times);
        }
        // How often isn't said: how deep a runaway recursion goes before it's stopped depends on
        // the machine, and a failure says the same wherever it runs.
        for (line, times) in lines {
            let _ = match times {
                1 => writeln!(rendered, "{pad} = {line}"),
                _ => writeln!(rendered, "{pad} = {line}, more than once"),
            };
        }
    }

    /// A call in a call chain, as `called from ... at path:line:column`.
    fn called_from(&self, call: Span, named: &impl Fn(Span) -> String) -> String {
        match self.locate(call) {
            Some((path, line, column, _)) => format!("called from {} at {path}:{line}:{column}", named(call)),
            None => "called from the standard library".to_owned(),
        }
    }

    /// The name of the function written around a span, as `name`, or `Type.name` for a method:
    /// the nearest `def` above it that it's indented under. `None` outside any file.
    pub fn function_at(&self, span: Span) -> Option<String> {
        let file = self.file(span)?;
        let at = usize::try_from(span.start.saturating_sub(file.base)).ok()?.min(file.text.len());
        let before = file.text.get(..at)?;
        let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
        let here = file.text.get(line_start..)?;
        // The lines above that don't start inside a text of several lines, whose own say nothing here.
        let mut open = None;
        let mut above = Vec::new();
        for line in before.get(..line_start)?.lines() {
            if open.is_none() {
                above.push(line);
            }
            open = text_left_open(line, open);
        }
        let mut indent = if open.is_some() { usize::MAX } else { here.len() - here.trim_start().len() };
        let words = |text: &str| -> Option<String> {
            let name: String = text.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            (!name.is_empty()).then_some(name)
        };
        // What a `def` is called: a word, or an operator, as in `def *(self, other: Turn)`.
        let called = |line: &str| -> Option<String> {
            let rest = line.strip_prefix("def ")?.trim_start();
            words(rest).or_else(|| rest.split_once('(').map(|(operator, _)| operator.trim().to_owned()))
        };
        // A test's body is named as the test, as `test "its name"`, whatever it's given and wherever
        // its body starts.
        let tested = |line: &str| -> Option<String> {
            let name = line.strip_prefix("test \"")?;
            let mut escaped = false;
            let end = name.find(|c| {
                let ends = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                ends
            })?;
            Some(format!("test \"{}\"", name.get(..end)?))
        };
        if let Some(test) = tested(here) {
            return Some(test);
        }
        // A failure at a `def`'s own line, like a function's whole span, is in that function.
        let mut function = called(past_export(here.trim_start()));
        if function.is_some() {
            indent = here.len() - here.trim_start().len();
        }
        for line in above.into_iter().rev() {
            let written = line.trim_start();
            // A closing bracket ends what a line above it opened, as `) -> int:` does a `def` that
            // takes several lines, so it's that line that counts.
            if written.is_empty() || written.starts_with(['#', ')', ']', '}']) {
                continue;
            }
            let this = line.len() - written.len();
            if this >= indent {
                continue;
            }
            indent = this;
            let written = past_export(written);
            if function.is_none()
                && let Some(test) = tested(written)
            {
                return Some(test);
            }
            match &function {
                None => function = called(written),
                Some(name) => {
                    let owner = ["struct ", "extend ", "enum ", "error ", "shared struct ", "shared "]
                        .iter()
                        .find_map(|word| written.strip_prefix(word))
                        .and_then(|rest| words(rest.trim_start()));
                    if let Some(owner) = owner {
                        return Some(format!("{owner}.{name}"));
                    }
                }
            }
            if indent == 0 {
                break;
            }
        }
        function
    }

    /// Each file the fixes of `diagnostics` change, with its new text.
    pub fn fixed(&self, diagnostics: &[Diagnostic]) -> Vec<(String, String)> {
        self.files
            .iter()
            .filter_map(|file| {
                let text = crate::diagnostic::apply_fixes(&file.text, file.base, diagnostics)?;
                Some((file.path.clone(), text))
            })
            .collect()
    }

    /// The file a span is in: its path, its text, and the offset its spans start at.
    pub fn file_at(&self, span: Span) -> Option<(&str, &str, u32)> {
        self.file(span).map(|file| (file.path.as_str(), file.text.as_str(), file.base))
    }

    /// Notes that the import at `import` loads the file at `path`.
    pub fn add_import(&mut self, import: Span, path: String) {
        self.imports.push((import, path));
    }

    /// Each import that loads files of the program or its kits, with a file it loads, by its path.
    pub fn imports(&self) -> impl Iterator<Item = (Span, &str)> {
        self.imports.iter().map(|(import, path)| (*import, path.as_str()))
    }

    /// Just the files `keep` says, by path, each at the offsets it has here, so spans into them
    /// still point where they did.
    #[must_use]
    pub fn only(&self, keep: &dyn Fn(&str) -> bool) -> Sources {
        Sources {
            files: self.files.iter().filter(|file| keep(&file.path)).cloned().collect(),
            imports: self.imports.clone(),
        }
    }

    /// A file's text and the offset its spans start at, by its path.
    pub fn by_path(&self, path: &str) -> Option<(&str, u32)> {
        self.files.iter().find(|file| file.path == path).map(|file| (file.text.as_str(), file.base))
    }

    /// The text of the file added at `base`, with its hash, which is worked out only the first
    /// time it's asked for. Many threads may ask at once.
    pub fn hashed_text_at(&self, base: u32) -> Option<(&str, fennec_blake3::Hash)> {
        let at = self.files.binary_search_by_key(&base, |file| file.base).ok()?;
        let file = self.files.get(at)?;
        Some((file.text.as_str(), file.text_hash()))
    }

    /// Each file's path and the hash of its text, in the order they were added.
    pub fn hashed_files(&self) -> impl Iterator<Item = (&str, fennec_blake3::Hash)> {
        self.files.iter().map(|file| (file.path.as_str(), file.text_hash()))
    }

    /// The file a span starts in. Files are added each one past the end of the last, at a slot or
    /// packed, so their bases only grow and their ranges never overlap: the one it can be in is the last that
    /// starts at or before it, found by halving, since lints ask this of every item of a program.
    fn file(&self, span: Span) -> Option<&File> {
        let after = self.files.partition_point(|file| file.base <= span.start);
        self.files.get(after.checked_sub(1)?).filter(|file| span.start <= file.end())
    }
}

impl File {
    fn text_hash(&self) -> fennec_blake3::Hash {
        *self.hash.get_or_init(|| fennec_blake3::hash(self.text.as_bytes()))
    }

    fn end(&self) -> u32 {
        self.base.saturating_add(u32::try_from(self.text.len()).unwrap_or(u32::MAX))
    }

    /// The line a byte offset into the file is on, from 1, and where that line starts, as
    /// `diagnostic::line_of` finds by reading up to it.
    fn line_of(&self, at: usize) -> (usize, usize) {
        if !self.text.is_char_boundary(at) {
            return (1, 0);
        }
        let starts = self.lines.get_or_init(|| {
            std::iter::once(0).chain(self.text.match_indices('\n').map(|(newline, _)| newline + 1)).collect()
        });
        let line = starts.partition_point(|&start| start <= at);
        (line, starts.get(line.wrapping_sub(1)).copied().unwrap_or(0))
    }
}

/// A failure's call chain: each call it left on its way out, innermost first. It stays small however
/// deep the failure went. A call left over and over in a row, as a recursion is, is one entry with
/// how often, and past the first [`Trace::KEPT`] entries only the last [`Trace::KEPT`] are kept,
/// with how many calls went between.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trace {
    inner: Vec<(Span, u64)>,
    outer: std::collections::VecDeque<(Span, u64)>,
    skipped: u64,
}

impl Trace {
    /// How many entries it keeps at each end.
    pub const KEPT: usize = 16;

    /// The failure left the call at `span`, `times` times in a row. Once calls have been left out,
    /// each place after them is on the far end: it's never joined to the last one before the gap,
    /// nor put before it.
    pub fn push(&mut self, span: Span, times: u64) {
        let near = self.outer.is_empty() && self.skipped == 0;
        let last = if near { self.inner.last_mut() } else { self.outer.back_mut() };
        if let Some((at, already)) = last
            && *at == span
        {
            *already = already.saturating_add(times);
            return;
        }
        if near && self.inner.len() < Self::KEPT {
            self.inner.push((span, times));
            return;
        }
        self.outer.push_back((span, times));
        if self.outer.len() > Self::KEPT
            && let Some((_, gone)) = self.outer.pop_front()
        {
            self.skipped = self.skipped.saturating_add(gone);
        }
    }

    /// `calls` calls the failure left, past what's kept. Every place pushed after this is on the
    /// far side of them.
    pub fn skip(&mut self, calls: u64) {
        self.skipped = self.skipped.saturating_add(calls);
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty() && self.skipped == 0
    }

    /// The chain up to the first call that `stop` says is past what matters, which is left out with
    /// everything after it.
    #[must_use]
    pub fn until(&self, stop: impl Fn(Span) -> bool) -> Trace {
        let mut kept = Trace::default();
        for (span, times) in &self.inner {
            if stop(*span) {
                return kept;
            }
            kept.push(*span, *times);
        }
        kept.skip(self.skipped);
        for (span, times) in &self.outer {
            if stop(*span) {
                return kept;
            }
            kept.push(*span, *times);
        }
        kept
    }

    /// The first call the failure left that `own` says is the program's, with the chain past it:
    /// where to show a failure raised in code that isn't the program's, as the standard library's,
    /// whose own place the program can't see or change. `None` if no call is the program's.
    #[must_use]
    pub fn from_first(&self, own: impl Fn(Span) -> bool) -> Option<(Span, Trace)> {
        if let Some(at) = self.inner.iter().position(|(span, _)| own(*span)) {
            let rest = Trace {
                inner: self.inner.get(at + 1..).unwrap_or_default().to_vec(),
                outer: self.outer.clone(),
                skipped: self.skipped,
            };
            return Some((self.inner.get(at)?.0, rest));
        }
        let at = self.outer.iter().position(|(span, _)| own(*span))?;
        let rest = Trace { inner: self.outer.iter().skip(at + 1).copied().collect(), ..Trace::default() };
        Some((self.outer.get(at)?.0, rest))
    }

    /// The chain as text with no spaces, for a test program to tell `fennec test`: each end's
    /// entries as `start-end*times`, split by `,`, with how many went between them, all split by
    /// `;`. Nothing for an empty chain.
    #[must_use]
    pub fn encode(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let entries = |entries: &mut dyn Iterator<Item = &(Span, u64)>| {
            entries
                .map(|(span, times)| format!("{}-{}*{times}", span.start, span.end))
                .collect::<Vec<_>>()
                .join(",")
        };
        format!("{};{};{}", entries(&mut self.inner.iter()), self.skipped, entries(&mut self.outer.iter()))
    }

    /// A chain [`Trace::encode`] wrote, or `None` if it isn't one.
    #[must_use]
    pub fn decode(text: &str) -> Option<Trace> {
        if text.is_empty() {
            return Some(Trace::default());
        }
        let entries = |text: &str| -> Option<Vec<(Span, u64)>> {
            text.split(',')
                .filter(|entry| !entry.is_empty())
                .map(|entry| {
                    let (span, times) = entry.split_once('*')?;
                    let (start, end) = span.split_once('-')?;
                    Some((Span { start: start.parse().ok()?, end: end.parse().ok()? }, times.parse().ok()?))
                })
                .collect()
        };
        let mut parts = text.split(';');
        let inner = entries(parts.next()?)?;
        let skipped = parts.next()?.parse().ok()?;
        let outer = entries(parts.next()?)?.into_iter().collect();
        Some(Trace { inner, outer, skipped })
    }
}

#[cfg(test)]
mod tests {
    use super::{Sources, Trace};
    use crate::diagnostic::{Also, Diagnostic};
    use crate::span::Span;

    /// Once calls are left out, each place after them is on the far end: one that's the same as
    /// the last before the gap isn't joined to it, and none goes before the gap, however few the
    /// near end holds. The far end keeps its last [`Trace::KEPT`], the rest counted as left out.
    #[test]
    fn a_place_after_the_calls_left_out_is_on_the_far_end() {
        let at = |turn: u32| Span { start: turn % 2, end: turn % 2 + 1 };
        let mut trace = Trace::default();
        for turn in 0..15 {
            trace.push(at(turn), 1);
        }
        trace.skip(40);
        for turn in 14..31 {
            trace.push(at(turn), 1);
        }
        assert_eq!(trace.inner.len(), 15);
        assert_eq!(trace.inner.last(), Some(&(at(14), 1)));
        assert_eq!(trace.outer.len(), Trace::KEPT);
        assert_eq!(trace.skipped, 41);
        assert!(trace.inner.iter().chain(&trace.outer).all(|(_, times)| *times == 1));
        // Read back, and cut short, it's the same.
        assert_eq!(Trace::decode(&trace.encode()).map(|read| read.encode()), Some(trace.encode()));
        assert_eq!(trace.until(|_| false).encode(), trace.encode());
    }

    /// A line that ends in `\r\n` is shown without the `\r`, which a terminal would act on, and a
    /// test's expected output wouldn't have.
    #[test]
    fn a_line_with_a_windows_ending_is_shown_as_any_other() {
        let shown = |text: &str| {
            let mut sources = Sources::new();
            sources.add("a.fen", text);
            // All of the first line, and on to the next.
            let both = Span { start: 0, end: u32::try_from(text.len()).unwrap() };
            (sources.render(&Diagnostic::new("no", both)), sources.locate(both).map(|at| at.3.to_owned()))
        };
        assert_eq!(shown("one\r\ntwo\r\n"), shown("one\ntwo\n"));
    }

    /// Finding a span's file by halving finds the one reading every file from the last finds: at
    /// each file's first and last offset, one past the last file, and in an empty file.
    #[test]
    fn a_span_is_in_the_file_reading_them_all_would_find() {
        let mut sources = Sources::new();
        for (at, text) in ["one\n", "", "two words\n", "x", "", "and the last\n"].iter().enumerate() {
            sources.add(format!("f{at}.fen"), *text);
        }
        let end = sources.files.last().map_or(0, super::File::end);
        // Around each file's first and last offset, and in the gap after it, up to its next slot.
        let around = |at: u32| at.saturating_sub(2)..=at + 2;
        let offsets: std::collections::BTreeSet<u32> = sources
            .files
            .iter()
            .flat_map(|file| {
                around(file.base).chain(around(file.end())).chain(around(file.base + super::SLOT / 2))
            })
            .chain(around(end + 2))
            .collect();
        for start in offsets {
            let span = Span { start, end: start };
            let read = sources.files.iter().rev().find(|file| file.base <= start && start <= file.end());
            let halved = sources.file(span);
            assert_eq!(halved.map(|file| &file.path), read.map(|file| &file.path), "at {start}");
            if let Some(file) = read {
                let (_, hash) = sources.hashed_text_at(file.base).unwrap();
                assert_eq!(hash, fennec_blake3::hash(file.text.as_bytes()), "at {start}");
            }
        }
        assert!(sources.hashed_text_at(end + 2).is_none());
    }

    /// Each file starts at a slot of its own, so a change to one file's length moves no other
    /// file's spans; a file longer than a slot fills as many as it needs.
    #[test]
    fn each_file_starts_at_a_slot_and_another_file_s_length_moves_none() {
        let bases = |texts: &[&str]| {
            let mut sources = Sources::new();
            texts
                .iter()
                .enumerate()
                .map(|(at, text)| sources.add(format!("f{at}.fen"), *text))
                .collect::<Vec<u32>>()
        };
        let slot = super::SLOT;
        assert_eq!(bases(&["one\n", "two\n", "three\n"]), [0, slot, 2 * slot]);
        // The first file grows: the others stay where they were.
        assert_eq!(bases(&["one, and more\n", "two\n", "three\n"]), [0, slot, 2 * slot]);
        // A file over a slot fills two, and the next starts after them.
        let big = "x".repeat(usize::try_from(slot).unwrap() + 10);
        assert_eq!(bases(&["one\n", &big, "three\n"]), [0, slot, 3 * slot]);
    }

    /// As many files as there are slots, 6,144, each start at their own. The next is packed right
    /// past the slots, and the rest one after another, as `packed_past` says, and the program
    /// still fits.
    #[test]
    fn files_past_the_slots_are_packed_after_them() {
        let slots = super::SLOTS_END / super::SLOT;
        assert_eq!(slots, 6144);
        let mut sources = Sources::new();
        for at in 0..slots {
            assert_eq!(sources.add(format!("f{at}.fen"), "x\n"), at * super::SLOT);
        }
        assert_eq!(sources.packed_past(), None);
        let packed = sources.add("over.fen", "x\n");
        assert_eq!(packed, super::SLOTS_END);
        assert_eq!(sources.add("after.fen", "y\n"), super::SLOTS_END + 3);
        assert_eq!(sources.packed_past(), Some(usize::try_from(slots).unwrap()));
        assert!(!sources.too_long());
        // A span in a packed file is found in it.
        let found = sources.file_at(Span { start: packed + 1, end: packed + 1 }).map(|(path, _, _)| path);
        assert_eq!(found, Some("over.fen"));
    }

    /// A call chain names the function a failure is in by the lines above it, so for each line of
    /// every example's functions that has to be the one the parser puts it in: an operator, one
    /// whose parameters take several lines, and one with a text of several lines above the failure.
    #[test]
    fn a_line_is_in_the_function_the_parser_puts_it_in() {
        use crate::Item;
        let given = "struct Turn:\n    right: int\n\n    def *(\n        self,\n        other: Turn,\n    ) -> Turn:\n        \
                     text = \"\"\"\nnone\ndef no():\n\"\"\"\n        return other\n\n    def [](self, at: int) -> int:\n        \
                     return at\n\ndef main(\n    stdout: Stdout,\n):\n    stdout.print(1)\n";
        // A `"""` in a comment and in a text of one line starts no text of several.
        let quotes = "# As `\"\"\"` starts.\ndef quote() -> str:\n    return \"\\\"\\\"\\\"\"\n\ndef raw() -> str:\n    \
                      return r\"\\\" + f\"{names[\"a\"]}\" + \"\"\"\n    # \\\"\"\"\n    \"\"\"\n\ndef last() -> int:\n    return 1\n";
        let spaced = "export  def two() -> int:\n    return 2\n\nexport struct  Pair:\n    first = 1\n\n    def  sum(self) -> int:\n        return self.first\n";
        let mut programs = vec![given.to_owned(), quotes.to_owned(), spaced.to_owned()];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for folder in ["examples", "selfhost/src", "selfhost/src/parser", "crates/syntax/src/stdlib"] {
            for entry in std::fs::read_dir(root.join(folder)).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|extension| extension == "fen") {
                    programs.push(std::fs::read_to_string(path).unwrap());
                }
            }
        }
        let mut lines = 0;
        for program in programs {
            let mut sources = Sources::new();
            let base = sources.add("a.fen", &*program);
            let Ok(module) = crate::parse_at(&program, base) else { continue };
            for item in &module.items {
                let (owner, defs) = match item {
                    Item::Function(def) => (None, std::slice::from_ref(def)),
                    Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                        (Some(&def.name), &def.methods[..])
                    }
                    Item::Extend(extension) => (Some(&extension.name), &extension.methods[..]),
                    _ => continue,
                };
                for def in defs {
                    // `def [](ref self, ...)`, which gives a place, is written as `[]` too.
                    let def_name =
                        def.name.strip_suffix("mut").filter(|name| *name == "[]").unwrap_or(&def.name);
                    let name =
                        owner.map_or_else(|| def_name.to_owned(), |owner| format!("{owner}.{def_name}"));
                    for stmt in &def.body {
                        lines += 1;
                        let found = sources.function_at(stmt.span);
                        let nested = matches!(&stmt.kind, crate::StmtKind::Def(_));
                        assert!(
                            nested || found.as_deref() == Some(&*name),
                            "{found:?}, not {name}, in\n{program}"
                        );
                    }
                }
            }
        }
        assert!(lines > 6000, "only {lines} lines");
    }

    /// Rendering against a program's files finds each line from an index of where lines start,
    /// and must say what reading the file up to the diagnostic says: at the start and end of a
    /// line, on an empty line, at the end of the file, after a character of several bytes, and in
    /// a second file, with `also` pointing into the first.
    #[test]
    fn a_diagnostic_renders_the_same_by_the_line_index_as_by_reading_up_to_it() {
        let first = "def main():\n    x = 1\n\n    \u{e9}t\u{e9} = 2\nlast";
        let second = "one\ntwo\n";
        let mut sources = Sources::new();
        let base = sources.add("a.fen", first);
        let other = sources.add("b.fen", second);
        let text_of = |at: u32| if at >= other { second } else { first };
        let mut offsets: Vec<u32> =
            first.char_indices().map(|(at, _)| base + u32::try_from(at).unwrap()).collect();
        offsets.push(base + u32::try_from(first.len()).unwrap());
        offsets.extend(second.char_indices().map(|(at, _)| other + u32::try_from(at).unwrap()));
        for at in offsets {
            let span = Span { start: at, end: at + 1 };
            let diagnostic = Diagnostic::new("here", span)
                .also_at_the(Also::Other, Span { start: base + 4, end: base + 8 });
            let (path, local) = if at >= other { ("b.fen", at - other) } else { ("a.fen", at - base) };
            let read =
                Diagnostic::new("here", Span { start: local, end: local + 1 }).render(path, text_of(at));
            let indexed = sources.render(&diagnostic);
            let without_note =
                indexed.lines().filter(|line| !line.contains("= note:")).collect::<Vec<_>>().join("\n");
            assert_eq!(without_note, read.trim_end(), "at {at}");
            assert!(indexed.contains("= note: the other one is at a.fen:1:5"), "at {at}: {indexed}");
        }
    }
}
