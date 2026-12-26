//! Every mistake that stops a file parsing, where the parser gives only the first, so a writer
//! hears of all of them at once. Each mistake's statement is written over with one that says
//! nothing, as long as it was, so everything else keeps its place, and the file is parsed again.

use std::ops::Range;

use crate::lexer::lex;
use crate::token::Tok;
use crate::{Diagnostic, parse_at};

/// How many different mistakes are told of in one file.
const MOST: usize = 10;

/// How many times a file is parsed again to find them.
const ROUNDS: usize = 40;

/// What's said of a line that's further in than the one above it, or less far, or in a type's body,
/// which writing over the one above may have made so.
const MADE: [&str; 4] = [
    "this line's indentation",
    "expected an indented block",
    "expected a value, found an indented line",
    "in a type's body",
];

/// The mistakes in `source`, parsed at `base`, from `first`, which parsing it gave. One that may
/// only come of another isn't told, and one that several lines make is told once, with the lines.
pub fn all_mistakes(source: &str, base: u32, first: Diagnostic) -> Vec<Diagnostic> {
    let mut text = source.as_bytes().to_vec();
    let mut told = vec![Told { mistake: first.clone(), lines: Vec::new() }];
    let mut last = first;
    for _ in 0..ROUNDS {
        let Some(next) = set_aside(&mut text, base, &last) else { break };
        last = next;
        // A bracket left over from what was set aside is part of that mistake, and so is a name
        // that can't be one, wherever it's used.
        let made = may_be_made(&last) || only_closes(&text, base, &last);
        if made || told.iter().any(|told| told.refuses_a_word_in(&last)) {
            continue;
        }
        let same =
            |told: &&mut Told| (&told.mistake.message, &told.mistake.help) == (&last.message, &last.help);
        if let Some(same) = told.iter_mut().find(same) {
            same.lines.extend(line_of(source, base, &last));
        } else if told.len() < MOST {
            told.push(Told { mistake: last.clone(), lines: Vec::new() });
        }
    }
    told.into_iter().map(|told| told.with_lines(source, base)).collect()
}

/// A mistake that's told of.
struct Told {
    mistake: Diagnostic,
    /// The other lines that make the same one.
    lines: Vec<usize>,
}

impl Told {
    /// Whether this mistake is a word given as a name that can't be one, and `other` is of that word.
    fn refuses_a_word_in(&self, other: &Diagnostic) -> bool {
        let said = [Some(&self.mistake.message), self.mistake.help.as_ref()];
        let word = said.into_iter().flatten().find_map(|said| {
            let (word, after) = said.strip_prefix('`')?.split_once('`')?;
            (after.starts_with(" is a keyword") || after.starts_with(" is reserved")).then_some(word)
        });
        word.is_some_and(|word| other.message.contains(&format!("`{word}`")))
    }

    /// The mistake, with the other lines that make it in its help.
    fn with_lines(mut self, source: &str, base: u32) -> Diagnostic {
        let first = line_of(source, base, &self.mistake);
        self.lines.retain(|line| Some(*line) != first);
        self.lines.sort_unstable();
        self.lines.dedup();
        let Some((last, others)) = self.lines.split_last() else { return self.mistake };
        let same = if others.is_empty() {
            format!("ine {last} has the same mistake")
        } else {
            let others: Vec<String> = others.iter().map(ToString::to_string).collect();
            format!("ines {} and {last} have the same mistake", others.join(", "))
        };
        self.mistake.help = Some(match self.mistake.help {
            Some(help) => format!("{help}. L{same}"),
            None => format!("l{same}"),
        });
        self.mistake
    }
}

/// The line of `source` that `mistake` is on, counted from 1.
fn line_of(source: &str, base: u32, mistake: &Diagnostic) -> Option<usize> {
    let at = usize::try_from(mistake.span.start.checked_sub(base)?).ok()?;
    Some(source.get(..at)?.matches('\n').count() + 1)
}

/// Writes over the statement in `text` that `mistake` is in, and gives the mistake that parsing
/// what's left finds. When that's one the writing over may have made, more is written over.
fn set_aside(text: &mut Vec<u8>, base: u32, mistake: &Diagnostic) -> Option<Diagnostic> {
    // Text that never ends, or a change to make all over the file, leaves nothing to go on from.
    if mistake.message.contains("\"\"\"") || mistake.fixes.len() > 1 {
        return None;
    }
    let at = usize::try_from(mistake.span.start.checked_sub(base)?).ok()?;
    let lines = Lines::of(text);
    let line = lines.at(at)?;
    let on = lines.statement(text, opened(text, at).and_then(|at| lines.at(at)).unwrap_or(line))?;
    let until_there = on.end.max(line);
    for ways in [Over::Statement, Over::Block, Over::Item] {
        let mut tried = text.clone();
        let until = ways.write(&lines, on.clone(), &mut tried)?;
        let parsed = parse_at(std::str::from_utf8(&tried).ok()?, base);
        let Err(next) = parsed else { return None };
        let next_line = lines.at(usize::try_from(next.span.start.checked_sub(base)?).ok()?)?;
        if next.message.contains("\"\"\"") {
            return None;
        }
        let elsewhere = next_line < on.start || next_line >= until.max(until_there);
        let made = may_be_made(&next) && !matches!(ways, Over::Item);
        if elsewhere && !made && next.span.start != mistake.span.start {
            *text = tried;
            return Some(next);
        }
    }
    None
}

/// Whether writing over what's above may have made this mistake.
fn may_be_made(mistake: &Diagnostic) -> bool {
    MADE.iter().any(|made| mistake.message.contains(made))
}

/// Where the statement starts that the byte at `at` is in, as brackets tell it: one that nobody
/// closed makes the lines after it a part of its statement.
fn opened(text: &[u8], at: usize) -> Option<usize> {
    let tokens = lex(std::str::from_utf8(text).ok()?, 0).ok()?;
    let mut starts = None;
    for token in tokens {
        let from = usize::try_from(token.span.start).ok()?;
        if from > at {
            break;
        }
        match token.tok {
            Tok::Newline | Tok::Indent | Tok::Dedent => starts = None,
            _ => starts = starts.or(Some(from)),
        }
    }
    starts
}

/// Whether the line `mistake` is on has only closing brackets.
fn only_closes(text: &[u8], base: u32, mistake: &Diagnostic) -> bool {
    let lines = Lines::of(text);
    let at = mistake.span.start.checked_sub(base).and_then(|at| usize::try_from(at).ok());
    let Some(line) = at.and_then(|at| lines.at(at)).and_then(|line| lines.0.get(line)) else { return false };
    let written = text.get(line.start + line.indent..line.end).unwrap_or_default();
    !written.is_empty() && written.iter().all(|byte| b")]}; ".contains(byte))
}

/// How much is written over.
#[derive(Clone, Copy)]
enum Over {
    /// The statement, whose block stays.
    Statement,
    /// The statement and its block.
    Block,
    /// The whole function, type or test it's in.
    Item,
}

impl Over {
    /// Writes over this much round the statement on the lines `on`, and gives the line after it.
    fn write(self, lines: &Lines, on: Range<usize>, text: &mut [u8]) -> Option<usize> {
        let line = on.start;
        let at = lines.0.get(line)?;
        match self {
            Over::Statement => {
                let written = text.get(at.start + at.indent..at.end)?;
                let block = lines.block(&on).map(|line| lines.text(text, line));
                // Cases go under a `match`, and nothing else does.
                if block.is_some_and(|first| first.starts_with(b"case ")) {
                    return Some(usize::MAX);
                }
                let opens = block.is_some();
                let types = [&b"error "[..], b"enum ", b"interface ", b"extend "];
                if at.indent == 0 && types.iter().any(|word| written.starts_with(word)) {
                    return Some(usize::MAX);
                }
                let has = |word: &[u8]| written.windows(word.len()).any(|at| at == word);
                let instead: &[u8] = match () {
                    () if written.starts_with(b"case ") && opens => b"case _:",
                    () if written.starts_with(b"case ") => b"case _: pass",
                    () if (has(b"def ") || written.starts_with(b"test ")) && opens => b"def f():",
                    () if FUNCTIONS.iter().any(|word| has(word)) && opens => b"def f():",
                    () if has(b"def ") => b"def f(): pass",
                    () if opens && (has(b"struct ") || has(b"class ")) => b"struct S:",
                    () if at.indent == 0 && opens => return Some(usize::MAX),
                    () if at.indent == 0 => b"",
                    () if opens => b"if x:",
                    () => b"pass",
                };
                if instead.len() > written.len() {
                    return Some(usize::MAX);
                }
                blank(text, at.start + at.indent, lines.0.get(on.end - 1)?.end);
                text.get_mut(at.start + at.indent..at.start + at.indent + instead.len())?
                    .copy_from_slice(instead);
                Some(on.end)
            }
            Over::Block => {
                let end = lines.block_end(line).max(on.end);
                blank(text, at.start + at.indent, lines.0.get(end - 1)?.end);
                if at.indent > 0 && at.end - at.start - at.indent >= 4 {
                    text.get_mut(at.start + at.indent..at.start + at.indent + 4)?.copy_from_slice(b"pass");
                }
                Some(end)
            }
            Over::Item => {
                let first = (0..=line)
                    .rev()
                    .find(|line| lines.0.get(*line).is_some_and(|line| line.indent == 0 && !line.empty))?;
                let end = lines.block_end(first).max(on.end);
                blank(text, lines.0.get(first)?.start, lines.0.get(end - 1)?.end);
                Some(end)
            }
        }
    }
}

/// Writes spaces over `text` from `start` to `end`, and leaves its line ends.
fn blank(text: &mut [u8], start: usize, end: usize) {
    for byte in text.get_mut(start..end).unwrap_or_default() {
        if *byte != b'\n' {
            *byte = b' ';
        }
    }
}

/// A line of a file.
struct Line {
    start: usize,
    /// How many spaces it starts with.
    indent: usize,
    /// Where its text ends.
    end: usize,
    /// Whether it has only spaces or a comment.
    empty: bool,
}

struct Lines(Vec<Line>);

impl Lines {
    fn of(text: &[u8]) -> Self {
        let mut start = 0;
        let lines = text.split(|byte| *byte == b'\n').map(|line| {
            let end = start + line.trim_ascii_end().len();
            let indent = line.iter().take_while(|byte| **byte == b' ').count().min(end - start);
            let empty =
                line.get(indent..).is_none_or(|text| text.trim_ascii().is_empty() || text.starts_with(b"#"));
            let at = Line { start, indent, end, empty };
            start += line.len() + 1;
            at
        });
        Self(lines.collect())
    }

    /// The line that holds the byte at `at`.
    fn at(&self, at: usize) -> Option<usize> {
        self.0.partition_point(|line| line.start <= at).checked_sub(1)
    }

    /// The line after `line`'s block: the first below it with text that's no further in.
    fn block_end(&self, line: usize) -> usize {
        let indent = self.0.get(line).map_or(0, |line| line.indent);
        let below = self.0.iter().skip(line + 1);
        let inside = below.take_while(|line| line.empty || line.indent > indent);
        line + 1 + inside.count()
    }

    /// The first line of the block under the statement on the lines `on`, if it has one.
    fn block(&self, on: &Range<usize>) -> Option<usize> {
        let indent = self.0.get(on.start).map_or(0, |line| line.indent);
        let below = (on.end..self.0.len()).find(|line| self.0.get(*line).is_some_and(|line| !line.empty))?;
        self.0.get(below).filter(|line| line.indent > indent).map(|_| below)
    }

    /// The lines of the statement in `text` that `line` is in. How far each line is in
    /// tells it, and not the brackets, since one of them may be the mistake.
    fn statement(&self, text: &[u8], line: usize) -> Option<Range<usize>> {
        let mut first = line;
        while let Some(above) = self.goes_on_from(text, first) {
            first = above;
        }
        let mut end = first + 1;
        while !(end > line && self.is_header(text, first..end)) && self.goes_on(text, first, end) {
            end += 1;
        }
        // A text over several lines ends where its quotes do.
        let quotes = |line: usize| self.text(text, line).windows(3).filter(|at| at == b"\"\"\"").count();
        if (first..end).map(quotes).sum::<usize>() % 2 == 1 {
            end = (end..self.0.len()).find(|line| quotes(*line) > 0)? + 1;
        }
        Some(first..end.max(line + 1))
    }

    /// The line above that `line` is a part of, as one inside brackets is.
    fn goes_on_from(&self, text: &[u8], line: usize) -> Option<usize> {
        let indent = self.0.get(line)?.indent;
        let closes = closes(self.text(text, line));
        let above = (0..line).rev().find(|above| {
            self.0.get(*above).is_some_and(|above| {
                !above.empty && (above.indent < indent || closes && above.indent == indent)
            })
        })?;
        (!self.is_header(text, above..above + 1)).then_some(above)
    }

    /// Whether `line` is a part of the statement that starts on the line `first`.
    fn goes_on(&self, text: &[u8], first: usize, line: usize) -> bool {
        let (Some(first), Some(at)) = (self.0.get(first), self.0.get(line)) else { return false };
        at.empty || at.indent > first.indent || at.indent == first.indent && closes(self.text(text, line))
    }

    /// Whether a block goes under the lines `on`, or was meant to.
    fn is_header(&self, text: &[u8], on: Range<usize>) -> bool {
        let count = |brackets: &[u8]| {
            let written = on.clone().flat_map(|line| self.text(text, line));
            written.filter(|byte| brackets.contains(byte)).count()
        };
        let (opened, closed) = (count(b"([{"), count(b")]}"));
        let first = self.text(text, on.start);
        let last = self.text(text, on.end - 1);
        // `if ready {`, as other languages write a block, and not `sizes = {`.
        let braces = last.strip_suffix(b"{").is_some_and(|before| {
            let before = before.trim_ascii_end();
            before.last().is_some_and(|byte| byte.is_ascii_alphanumeric() || b")]>".contains(byte))
                && !before.windows(3).any(|at| at == b" = ")
                && !before.starts_with(b"return")
        });
        last.ends_with(b":")
            || braces && opened <= closed + 1
            || OPENERS.iter().any(|word| first.starts_with(word)) && opened <= closed
    }

    /// What `line` says, without its spaces and the comment after it.
    fn text<'t>(&self, text: &'t [u8], line: usize) -> &'t [u8] {
        let written = self.0.get(line).and_then(|line| text.get(line.start + line.indent..line.end));
        let written = written.unwrap_or_default();
        let comment = written.windows(2).rposition(|at| at == b" #").filter(|_| !written.ends_with(b"\""));
        written.get(..comment.unwrap_or(written.len())).unwrap_or_default().trim_ascii_end()
    }
}

/// What starts a line that has a block under it.
const OPENERS: [&[u8]; 14] = [
    b"def ", b"export ", b"if ", b"elif ", b"else", b"for ", b"while ", b"with ", b"match ", b"case ",
    b"struct ", b"class ", b"test ", b"lock ",
];

/// What other languages start a function with.
const FUNCTIONS: [&[u8]; 4] = [b"function ", b"func ", b"fn ", b"fun "];

/// Whether a line starts with a closing bracket.
fn closes(line: &[u8]) -> bool {
    line.first().is_some_and(|byte| b")]}".contains(byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each mistake that's told of in `source`, in order: its line, counted from 1, and what it says.
    fn told(source: &str) -> Vec<(usize, String)> {
        let first = parse_at(source, 40).expect_err("it parses");
        let line = |mistake: &Diagnostic| line_of(source, 40, mistake).unwrap_or_default();
        all_mistakes(source, 40, first)
            .iter()
            .map(|mistake| (line(mistake), mistake.message.clone()))
            .collect()
    }

    /// The lines of `source` that are told of, in order.
    fn lines(source: &str) -> Vec<usize> {
        let mut lines: Vec<usize> = told(source).into_iter().map(|(line, _)| line).collect();
        lines.sort_unstable();
        lines
    }

    #[test]
    fn each_mistake_in_a_file_is_told() {
        let source = "class Bag:\n    items: list[int]\n\n    def grow(self)\n        self.items.append(1)\n\n\
                      def both(a: int, b: int) -> bool:\n    if a > 1 && b > 2:\n        let c = 3\n        \
                      return c > a\n    elif a > 3:\n        return !done\n    a++\n    return a === b\n\n\
                      def main(stdout: Stdout):\n    while true do\n        stdout.print('x')\n";
        assert_eq!(lines(source), [1, 4, 8, 9, 12, 13, 14, 17, 18]);
    }

    /// A header keeps its block, so what's in it is told of and nothing else is, whatever the
    /// header is of.
    #[test]
    fn a_mistake_in_a_header_makes_none_of_its_block() {
        let headers = [
            "def total(items: list[int]\n    return 3\n",
            "def total(items) -> int\n    return 3\n",
            "def total(\n    items: list[int],\n) => int:\n    return 3\n",
            "struct Bag(Base):\n    size: int\n\n    def full(self) -> bool: return True\n",
            "enum Color {\n    Red\n    Green\n}\n",
            "error Lost\n    Gone(name: str)\n",
            "interface Shape {\n    def area(self) -> float\n}\n",
            "test 'it adds':\n    assert 1 + 1 == 2\n",
            "def total(n: int) -> int:\n    match n {\n        case 1: return 2\n        case _:\n            return 3\n    }\n",
            "def total(n: int) -> int:\n    got = found(n) except why\n        case Lost(): return 1\n        case _: return 2\n    return got\n",
            "function total(n) {\n    return 3\n}\n",
            "def total(n: int) -> int:\n    for (i = 0; i < n; i++) {\n        n += i\n    }\n    return n\n",
        ];
        for header in headers {
            assert_eq!(told(&format!("{header}\ndef main():\n    pass\n")).len(), 1, "{header}");
            assert_eq!(told(&format!("{header}\ndef main():\n    let x = 3\n")).len(), 2, "{header}");
        }
    }

    /// A statement over several lines is set aside whole, whichever of them the mistake is on.
    #[test]
    fn a_statement_over_several_lines_is_one() {
        let statements = [
            "names = [\n        \"ada\",\n        'bo',\n        \"cy\",\n    ]",
            "names = [\n        else(1),\n        found(2),\n        found(3),\n    ]",
            "put(\n        1,\n        2,\n    );",
            "text = \"\"\"\nfirst\n\"\"\" let",
            "names = [1, 2",
            "names = put(1,\n        put(2, 3),\n        4",
        ];
        for statement in statements {
            let source = format!("def main():\n    {statement}\n    x = 3\n\ndef more():\n    y++\n");
            let last = source.matches('\n').count();
            let lines = lines(&source);
            assert_eq!((lines.len(), lines.last()), (2, Some(&last)), "{statement}");
        }
    }

    /// Text that never ends holds the rest of the file, so nothing after it is told of.
    #[test]
    fn nothing_is_told_of_in_text_that_never_ends() {
        assert_eq!(lines("def main():\n    x = \"\"\"first\n    let y = 3\n"), [2]);
        assert_eq!(lines("def main():\n    x = \"first\n    let y = 3\n"), [2, 3]);
    }

    #[test]
    fn ten_different_mistakes_are_told_of_and_no_more() {
        let made: Vec<String> = ('a'..='z').map(|name| format!("    let {name} = 3\n")).collect();
        let source = format!("def main():\n{}", made.concat());
        assert_eq!(lines(&source), (2..12).collect::<Vec<_>>());
    }

    /// What several lines do wrong is told once, with the lines.
    #[test]
    fn one_mistake_on_several_lines_is_told_once() {
        let help = |source: &str| {
            let told = all_mistakes(source, 0, parse_at(source, 0).expect_err("it parses"));
            (told.len(), told.into_iter().next().and_then(|mistake| mistake.help).unwrap_or_default())
        };
        let source = "def main():\n    x = 3;\n    y = 4;\n";
        assert_eq!(
            help(source),
            (1, "put each statement on its own line. Line 3 has the same mistake".to_owned())
        );
        let source = "def main():\n    x = 3;\n    y = 4;\n\n    z = 5\n    w = 6;\n";
        assert_eq!(
            help(source),
            (1, "put each statement on its own line. Lines 3 and 6 have the same mistake".to_owned())
        );
        let source = "def main():\n    x = 3 )\n    y = 4 )\n";
        assert_eq!(help(source), (1, "line 3 has the same mistake".to_owned()));
    }

    /// A name that can't be one is told where it's given, and not wherever it's used.
    #[test]
    fn a_keyword_given_as_a_name_is_told_once() {
        assert_eq!(
            lines("def main():\n    from = 3\n    put(from)\n    x = from + 1\n    let y = 3\n"),
            [2, 5]
        );
        assert_eq!(lines("def main(extern: int):\n    put(extern)\n"), [1]);
    }

    /// Letters longer than a byte keep every mistake after them in its place.
    #[test]
    fn a_mistake_after_other_letters_is_where_it_is() {
        assert_eq!(lines("def main():\n    let é = \"ü🦊\"\n    let b = 3\n"), [2, 3]);
    }
}
