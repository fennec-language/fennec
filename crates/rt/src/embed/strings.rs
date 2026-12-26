//! Strings for native code. A string is a block in the heap (see `heap`): its owner count,
//! its shape, its length in bytes and in characters, how many bytes it has room for, then
//! its UTF-8 bytes. Copies share a block. The one change in place is `+=` on a block with
//! one owner, which may have room left after its bytes. Native code reads lengths and ASCII characters itself; everything
//! that makes a new string, or needs to walk UTF-8, happens here.

use fennec_syntax::{Diagnostic, Span};

use super::heap::{
    TEXT_HEADER_WORDS, block_text, mark_owner, release, retain, text_address, text_from_bytes, text_header,
    text_room,
};
use super::{State, attempt, span, with};
use crate::packed::Element;
use crate::value::Value;

/// A string's text, when the address is a string's block.
fn text(state: &State, address: i64) -> Option<String> {
    let block = state.heap.block(u64::try_from(address).ok()?)?;
    super::heap::is_text(state, block).then(|| block_text(block))
}

fn lost(start: i64, end: i64) -> Diagnostic {
    Diagnostic::new("the compiled code lost a string", span(start, end))
        .with_help("this is a bug in Fennec; please report it")
}

/// A string block owned once with a temporary's text. Fails when it isn't a string.
pub extern "C" fn from_value(value: i64, start: i64, end: i64) -> i64 {
    attempt(|state: &mut State| match state.temp(value) {
        Value::Str(text) => Ok(text_address(state, &text)),
        other => Err(Diagnostic::new(
            format!("expected a str here, but this is a {}", other.type_name()),
            span(start, end),
        )),
    })
}

/// A string's block, or no words when the address isn't a string's.
fn text_block(state: &State, address: i64) -> &[u64] {
    u64::try_from(address)
        .ok()
        .and_then(|address| state.heap.block(address))
        .filter(|block| super::heap::is_text(state, block))
        .unwrap_or_default()
}

/// `a + b`. Both are UTF-8 with their characters already counted, so their words go one after the
/// other into a new block and its lengths are theirs added up: nothing is checked or counted again a
/// character at a time.
pub extern "C" fn concat(a: i64, b: i64) -> i64 {
    super::made_with("fennec_str_concat", |state| {
        let (first, first_chars) = lengths(text_block(state, a));
        let (second, second_chars) = lengths(text_block(state, b));
        let bytes = first + second;
        if bytes == 1 {
            // A string of one ASCII character is the one block every such string shares.
            let one = if first == 1 { a } else { b };
            let byte = text_block(state, one).get(TEXT_HEADER_WORDS).map(|word| word & 0xff);
            if let Some(address) =
                byte.and_then(|byte| usize::try_from(byte).ok()).and_then(|byte| state.tables.ascii.get(byte))
            {
                return i64::try_from(*address).unwrap_or(0);
            }
        }
        let words = TEXT_HEADER_WORDS + bytes.div_ceil(8).max(1);
        // Each word with bytes in it is written below, and only an empty string's one word is left
        // to be zero.
        let mut joined = state.heap.fresh_written(words, TEXT_HEADER_WORDS + bytes.div_ceil(8));
        let header = text_header((1, state.tables.str_shape), (0, 0), words - TEXT_HEADER_WORDS);
        if let Some(start) = joined.get_mut(..TEXT_HEADER_WORDS) {
            start.copy_from_slice(&header);
        }
        set_lengths(&mut joined, bytes, first_chars + second_chars);
        add_text(&mut joined, 0, text_block(state, a));
        add_text(&mut joined, first, text_block(state, b));
        state.heap.insert(joined)
    })
}

/// An empty string owned once, with room for at least `bytes` bytes, for code generators
/// that know a string's length before making it, like an f-string's. They copy its bytes in
/// themselves and then set its lengths in bytes and characters.
pub extern "C" fn with_room(bytes: i64) -> i64 {
    super::made_with("fennec_str_with_room", |state| {
        let words = usize::try_from(bytes).unwrap_or(0).div_ceil(8).max(1);
        let mut block = state.heap.fresh(TEXT_HEADER_WORDS + words);
        if let Some([count, shape, _, _, room, _cursor]) = block.get_mut(..TEXT_HEADER_WORDS) {
            *count = 1;
            *shape = state.tables.str_shape;
            *room = text_room(words);
        }
        state.heap.insert(block)
    })
}

/// `text += more`: takes over the owner `text` had and gives back the joined string's.
/// When `text` has no other owner and its block has room, the bytes go on the end in
/// place. Otherwise they're joined in a new block with room to double, so building a
/// string a piece at a time takes time in proportion to its length.
pub extern "C" fn append(text: i64, more: i64) -> i64 {
    super::made_with("fennec_str_append", |state| grow(state, text, more).unwrap_or(text))
}

fn grow(state: &mut State, text: i64, more: i64) -> Option<i64> {
    // Copied first: `text += text` reads the block it writes.
    let mut copied = std::mem::take(&mut state.heap.scratch);
    let lengths = copy_text(state, more, &mut copied);
    let grown = lengths.and_then(|(extra, extra_chars)| grow_by(state, text, &copied, extra, extra_chars));
    state.heap.keep_scratch(copied);
    grown
}

/// Copies a string's words into `words`, giving back its lengths in bytes and characters.
fn copy_text(state: &State, address: i64, words: &mut Vec<u64>) -> Option<(usize, u64)> {
    let block = state.heap.block(u64::try_from(address).ok()?)?;
    if !super::heap::is_text(state, block) {
        return None;
    }
    let (length, chars) = lengths(block);
    words.clear();
    words.extend_from_slice(block.get(TEXT_HEADER_WORDS..TEXT_HEADER_WORDS + length.div_ceil(8))?);
    Some((length, chars))
}

/// `grow` with the bytes added already copied out of their block.
pub(super) fn grow_by(
    state: &mut State,
    text: i64,
    added: &[u64],
    extra: usize,
    extra_chars: u64,
) -> Option<i64> {
    let at = u64::try_from(text).ok()?;
    let block = state.heap.block(at)?;
    let (length, chars) = (usize::try_from(*block.get(2)?).ok()?, *block.get(3)?);
    let total = length + extra;
    let needed = TEXT_HEADER_WORDS + total.div_ceil(8).max(1);
    let fits = state.heap.is_alone(at, block) && block.len() >= needed;
    if fits {
        let block = state.heap.block_mut(at)?;
        put_words(block, length, added, extra);
        set_lengths(block, total, chars + extra_chars);
        return Some(text);
    }
    let room = 2 * total.div_ceil(8).max(1);
    let used = TEXT_HEADER_WORDS + length.div_ceil(8);
    let mut grown = state.heap.fresh_written(TEXT_HEADER_WORDS + room, used);
    grown.get_mut(..used)?.copy_from_slice(state.heap.block(at)?.get(..used)?);
    // What it was copied from may be another thread's, as under a read lock.
    mark_owner(&mut grown, state.heap.owner_bits());
    put_words(&mut grown, length, added, extra);
    set_lengths(&mut grown, total, chars + extra_chars);
    if let Some([count, _, _, _, has_room, cursor]) = grown.get_mut(..TEXT_HEADER_WORDS) {
        *count = 1;
        // The place native code kept in the old block starts in the room's word, so it goes whole.
        (*has_room, *cursor) = (text_room(room), 0);
    }
    let joined = state.heap.insert(grown);
    release(state, at);
    Some(joined)
}

/// Writes `length` bytes, packed in `words`, into a string's block, starting `from` bytes
/// into its text, a word at a time. What follows them in the block's last word they touch is
/// zero, as native code compares strings' words whole.
fn put_words(block: &mut [u64], from: usize, words: &[u64], length: usize) {
    let Some(to) = block.get_mut(TEXT_HEADER_WORDS..) else { return };
    let tail = u32::try_from(length % 8 * 8).unwrap_or(0);
    let count = length.div_ceil(8);
    if from.is_multiple_of(8)
        && let (Some(to), Some(words)) = (to.get_mut(from / 8..from / 8 + count), words.get(..count))
    {
        // Starting on a word, the words are copied whole and only the last one is cut.
        to.copy_from_slice(words);
        if tail > 0
            && let Some(last) = to.last_mut()
        {
            *last &= u64::MAX >> (64 - tail);
        }
        return;
    }
    let shift = u32::try_from(from % 8 * 8).unwrap_or(0);
    let kept = if shift == 0 { 0 } else { u64::MAX >> (64 - shift) };
    let last = length / 8;
    for (n, word) in words.iter().take(count).enumerate() {
        let word = if n == last && tail > 0 { word & (u64::MAX >> (64 - tail)) } else { *word };
        let at = from / 8 + n;
        if let Some(slot) = to.get_mut(at) {
            *slot = (*slot & kept) | word << shift;
        }
        if shift > 0
            && let Some(slot) = to.get_mut(at + 1)
        {
            *slot = word >> (64 - shift);
        }
    }
}

fn set_lengths(block: &mut [u64], length: usize, chars: u64) {
    if let Some([bytes, count]) = block.get_mut(2..4) {
        *bytes = u64::try_from(length).unwrap_or(0);
        *count = chars;
    }
}

/// The character starting `at` bytes into a string. Each character has one block, which
/// lives for the whole run, as a literal's does.
pub extern "C" fn char_at(text: i64, at: i64) -> i64 {
    super::made_with("fennec_str_char_at", |state| {
        // A character is at most four bytes, so only the words holding those are read.
        let at = usize::try_from(at).unwrap_or(0);
        let block = u64::try_from(text).ok().and_then(|text| state.heap.block(text)).unwrap_or_default();
        let length = block.get(2).and_then(|n| usize::try_from(*n).ok()).unwrap_or(0);
        let words = block.get(TEXT_HEADER_WORDS + at / 8..).unwrap_or_default();
        let near: Vec<u8> = words.iter().take(2).flat_map(|word| word.to_le_bytes()).collect();
        let wanted = length.saturating_sub(at).min(4);
        let start = near.get(at % 8..at % 8 + wanted).unwrap_or_default();
        if let Some(address) = start.first().filter(|byte| byte.is_ascii()).and_then(|byte| {
            state.tables.ascii.get(usize::from(*byte)).and_then(|at| i64::try_from(*at).ok())
        }) {
            return address;
        }
        let valid = match std::str::from_utf8(start) {
            Ok(text) => text,
            Err(err) => {
                start.get(..err.valid_up_to()).and_then(|good| std::str::from_utf8(good).ok()).unwrap_or("")
            }
        };
        let one = valid.chars().next().map(String::from).unwrap_or_default();
        let address = super::heap::literal(&mut state.tables, &one);
        let mut made = std::mem::take(&mut state.tables.statics);
        state.heap.adopt(&mut made);
        address
    })
}

/// `text[at]`, a string of one character, counting characters.
pub extern "C" fn index(address: i64, at: i64, start: i64, end: i64) -> i64 {
    let byte = attempt(|state: &mut State| byte_of_char(state, address, at, (start, end)).map(Some));
    byte.map_or(0, |byte| char_at(address, byte))
}

/// `text[at]` as a header, for [`index_char`]: no block is made for the
/// character, as one of four bytes or fewer is always inline, and the block's found only once.
fn index_text(address: i64, at: i64, start: i64, end: i64) -> super::text::Text {
    attempt(|state: &mut State| {
        let found = u64::try_from(address).ok().and_then(|address| state.heap.block(address));
        let block =
            found.filter(|block| super::heap::is_text(state, block)).ok_or_else(|| lost(start, end))?;
        let (length, chars) = lengths(block);
        let count = i64::try_from(chars).map_err(|_| lost(start, end))?;
        let wanted = if at < 0 { at + count } else { at };
        let Ok(wanted) = usize::try_from(wanted).map(|wanted| wanted.min(usize::MAX - 1)) else {
            return out_of_range(state, address, at, (start, end)).map(|()| super::text::Text::default());
        };
        if wanted >= usize::try_from(chars).unwrap_or(0) {
            return out_of_range(state, address, at, (start, end)).map(|()| super::text::Text::default());
        }
        let words = block.get(TEXT_HEADER_WORDS..).unwrap_or_default();
        let known = state.heap.cursor();
        let kept =
            (known.address == usize::try_from(address).unwrap_or(0)).then_some((known.chars, known.bytes));
        let place = if length == usize::try_from(chars).unwrap_or(0) {
            wanted
        } else {
            walk_to_char(words, (length, usize::try_from(chars).unwrap_or(0)), kept, wanted)
        };
        let byte = |at: usize| words.get(at / 8).and_then(|word| word.to_le_bytes().get(at % 8).copied());
        let lead = byte(place).ok_or_else(|| lost(start, end))?;
        let width: u8 = match lead {
            0xF0.. => 4,
            0xE0.. => 3,
            0xC0.. => 2,
            _ => 1,
        };
        let mut first = 0_u64;
        for offset in 0..usize::from(width) {
            first |= u64::from(byte(place + offset).unwrap_or(0)) << (offset * 8);
        }
        if length != usize::try_from(chars).unwrap_or(0) {
            let address = usize::try_from(address).unwrap_or(0);
            state.heap.set_cursor(super::heap::Cursor { address, chars: wanted, bytes: place });
        }
        Ok(super::text::Text { words: super::text::inline_word(first, width) })
    })
}

/// `text[at]` for a text given as its header, for what native code doesn't read itself: a character
/// of a short text that isn't ASCII, found with no block made, or one outside the text, which
/// fails. Gives the character's bytes as a number, the first lowest, or -1 for a failure.
pub extern "C" fn index_char(t0: u64, t1: u64, t2: u64, at: i64, start: i64, end: i64) -> i64 {
    use super::text::{block, inline_bytes};
    let Some(bytes) = inline_bytes(&[t0, t1, t2]) else {
        // No character is empty, so the empty text is a failure.
        let read = index_text(t0.cast_signed(), at, start, end);
        return if read == super::text::Text::default() { -1 } else { read.words[0].cast_signed() };
    };
    let text = std::str::from_utf8(&bytes).unwrap_or_default();
    let count = i64::try_from(text.chars().count()).unwrap_or(0);
    let wanted = usize::try_from(if at < 0 { at + count } else { at });
    if let Some(found) = wanted.ok().and_then(|wanted| text.chars().nth(wanted)) {
        let mut bytes = [0; 4];
        found.encode_utf8(&mut bytes);
        return i64::from(u32::from_le_bytes(bytes));
    }
    // Said from a block, as a longer text's is.
    let made = block(t0, t1, t2);
    index_text(made, at, start, end);
    super::heap::free_plain(made);
    -1
}

/// The failure for an index past either end of a string, with the language's message.
fn out_of_range(state: &State, address: i64, at: i64, (start, end): (i64, i64)) -> Result<(), Diagnostic> {
    let whole = text(state, address).ok_or_else(|| lost(start, end))?;
    crate::ops::index(&Value::str(&whole), &Value::Int(at), span(start, end))?;
    Err(lost(start, end))
}

/// Where the `at`th character starts, in bytes, reading none of the text for ASCII. An index
/// past either end fails.
fn byte_of_char(
    state: &mut State,
    address: i64,
    at: i64,
    (start, end): (i64, i64),
) -> Result<i64, Diagnostic> {
    let block = u64::try_from(address).ok().and_then(|address| state.heap.block(address));
    let block = block.filter(|block| super::heap::is_text(state, block)).ok_or_else(|| lost(start, end))?;
    let header = |at: usize| block.get(at).and_then(|n| i64::try_from(*n).ok()).unwrap_or(0);
    let (length, chars) = (header(2), header(3));
    let wanted = if at < 0 { at + chars } else { at };
    if !(0..chars).contains(&wanted) {
        let whole = text(state, address).ok_or_else(|| lost(start, end))?;
        crate::ops::index(&Value::str(&whole), &Value::Int(at), span(start, end))?;
        return Err(lost(start, end));
    }
    if length == chars {
        return Ok(wanted);
    }
    let wanted = usize::try_from(wanted).map_err(|_| lost(start, end))?;
    let place = place_of_char(state, address, wanted).ok_or_else(|| lost(start, end))?;
    i64::try_from(place).map_err(|_| lost(start, end))
}

/// Where the `wanted`th character of a string that isn't ASCII starts, in bytes, walking from
/// whichever is nearest of its start, its end and the last place read, and keeping the place
/// found. So reading a string in order takes a step for each character.
fn place_of_char(state: &mut State, address: i64, wanted: usize) -> Option<usize> {
    let at = usize::try_from(address).ok()?;
    let known = state.heap.cursor();
    let block = state.heap.block(u64::try_from(address).ok()?)?;
    let (length, chars) = lengths(block);
    let chars = usize::try_from(chars).ok()?;
    let words = block.get(TEXT_HEADER_WORDS..)?;
    let kept = (known.address == at).then_some((known.chars, known.bytes));
    let place = walk_to_char(words, (length, chars), kept, wanted);
    state.heap.set_cursor(super::heap::Cursor { address: at, chars: wanted, bytes: place });
    Some(place)
}

/// Where a character starts in a string's words, from the nearest of its start, its end and a
/// place already known.
fn walk_to_char(
    words: &[u64],
    (length, chars): (usize, usize),
    kept: Option<(usize, usize)>,
    wanted: usize,
) -> usize {
    let byte =
        |place: usize| words.get(place / 8).and_then(|word| word.to_le_bytes().get(place % 8).copied());
    // Every byte but a continuation byte starts a character.
    let continues = |place: usize| byte(place).is_some_and(|byte| byte & 0xC0 == 0x80);
    let mut here = (0_usize, 0_usize);
    for known in [Some((chars, length)), kept].into_iter().flatten() {
        if known.0.abs_diff(wanted) < here.0.abs_diff(wanted) {
            here = known;
        }
    }
    let (mut char_at, mut place) = here;
    while char_at < wanted {
        place += 1;
        while place < length && continues(place) {
            place += 1;
        }
        char_at += 1;
    }
    while char_at > wanted {
        place = place.saturating_sub(1);
        while place > 0 && continues(place) {
            place -= 1;
        }
        char_at -= 1;
    }
    place
}

/// A new string with the characters `from..to` of one that isn't ASCII, Python's clamping and
/// all, copying only those bytes: what they came from is valid and needs no checking.
fn part_by_chars(state: &mut State, address: i64, from: i64, to: i64) -> Option<i64> {
    let source = u64::try_from(address).ok()?;
    let block = state.heap.block(source)?;
    if !super::heap::is_text(state, block) {
        return None;
    }
    let (length, chars) = lengths(block);
    let count = i64::try_from(chars).ok()?;
    let bound = |at: i64, missing: i64| {
        let at = if at == i64::MIN { missing } else { at };
        let at = if at < 0 { at + count } else { at };
        usize::try_from(at.clamp(0, count)).unwrap_or(0)
    };
    let (from, to) = (bound(from, 0), bound(to, count));
    if from >= to {
        return Some(text_from_bytes(state, &[], 0));
    }
    let first = place_of_char(state, address, from)?;
    let last = if to == usize::try_from(count).ok()? { length } else { place_of_char(state, address, to)? };
    ascii_part_of(state, source, (first, last), u64::try_from(to - from).ok()?)
}

/// A string block's bytes, and its length in characters.
fn bytes(state: &State, address: i64) -> Option<(Vec<u8>, usize)> {
    let block = state.heap.block(u64::try_from(address).ok()?)?;
    if !super::heap::is_text(state, block) {
        return None;
    }
    let length = usize::try_from(*block.get(2)?).ok()?;
    let chars = usize::try_from(*block.get(3)?).ok()?;
    let words = block.get(TEXT_HEADER_WORDS..)?;
    Some((words.iter().flat_map(|word| word.to_le_bytes()).take(length).collect(), chars))
}

/// A new string with the bytes `from..to` of an ASCII string's block, copying only those.
fn ascii_part(state: &mut State, address: i64, from: i64, to: i64) -> Option<i64> {
    let source = u64::try_from(address).ok()?;
    let block = state.heap.block(source)?;
    let (length, chars) = (*block.get(2)?, *block.get(3)?);
    if !super::heap::is_text(state, block) || length != chars {
        return None;
    }
    let length = i64::try_from(length).ok()?;
    // Python's clamping: negative positions count from the end, and both ends stay inside.
    let bound = |at: i64, missing: i64| {
        let at = if at == i64::MIN { missing } else { at };
        let at = if at < 0 { at + length } else { at };
        usize::try_from(at.clamp(0, length)).unwrap_or(0)
    };
    let from = bound(from, 0);
    // A range that ends before it starts is empty.
    let to = bound(to, length).max(from);
    let size = to - from;
    if size == 1 {
        let word = block.get(TEXT_HEADER_WORDS + from / 8)?;
        let byte = word.to_le_bytes().get(from % 8).copied()?;
        return state.tables.ascii.get(usize::from(byte)).and_then(|at| i64::try_from(*at).ok());
    }
    // An ASCII string's characters are its bytes.
    ascii_part_of(state, source, (from, to), u64::try_from(size).ok()?)
}

/// `text[from:to]`, where a missing end is `i64::MIN`.
pub extern "C" fn slice(address: i64, from: i64, to: i64, start: i64, end: i64) -> i64 {
    attempt(|state: &mut State| {
        if let Some(part) = ascii_part(state, address, from, to) {
            return Ok(part);
        }
        part_by_chars(state, address, from, to).ok_or_else(|| lost(start, end))
    })
}

/// The part of a string between two places in its bytes, each where a character starts or at
/// its end, for `std.intrinsics`' `text_part`.
pub extern "C" fn part(address: i64, from: i64, to: i64, start: i64, end: i64) -> i64 {
    attempt(|state: &mut State| part_by_bytes(state, address, from, to).ok_or_else(|| lost(start, end)))
}

fn part_by_bytes(state: &mut State, address: i64, from: i64, to: i64) -> Option<i64> {
    let source = u64::try_from(address).ok()?;
    let (from, to) = (usize::try_from(from).ok()?, usize::try_from(to).ok()?);
    let block = state.heap.block(source)?;
    let (length, chars) = lengths(block);
    let all_ascii = usize::try_from(chars).ok() == Some(length);
    if !super::heap::is_text(state, block) || from > to || to > length {
        return None;
    }
    let chars = if all_ascii {
        to - from
    } else {
        let words = block.get(TEXT_HEADER_WORDS..)?;
        (from..to)
            .filter(|at| {
                let byte = words.get(at / 8).and_then(|word| word.to_le_bytes().get(at % 8).copied());
                byte.is_some_and(|byte| byte & 0xC0 != 0x80)
            })
            .count()
    };
    ascii_part_of(state, source, (from, to), u64::try_from(chars).ok()?)
}

/// How two strings order: -1, 0 or 1, comparing bytes.
pub extern "C" fn compare(a: i64, b: i64) -> i64 {
    with(|state| match bytes(state, a).unwrap_or_default().0.cmp(&bytes(state, b).unwrap_or_default().0) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    })
}

/// A string's bytes where they are: the words holding them, packed eight to a word, and how many
/// there are. Nothing, for an address that isn't a string's block.
pub(super) fn bytes_in_block(state: &State, address: i64) -> (&[u64], usize) {
    u64::try_from(address)
        .ok()
        .and_then(|address| state.heap.block(address))
        .filter(|block| super::heap::is_text(state, block))
        .map_or((&[], 0), |block| {
            let length = block.get(2).and_then(|n| usize::try_from(*n).ok()).unwrap_or(0);
            (block.get(TEXT_HEADER_WORDS..).unwrap_or_default(), length)
        })
}

/// [`bytes_in_block`], and whether the string is ASCII, its bytes its characters, as its block's
/// count of characters says: it's ASCII when there are as many as bytes.
pub(super) fn ascii_bytes_in_block(state: &State, address: i64) -> ((&[u64], usize), bool) {
    u64::try_from(address)
        .ok()
        .and_then(|address| state.heap.block(address))
        .filter(|block| super::heap::is_text(state, block))
        .map_or(((&[], 0), true), |block| {
            let length = block.get(2).and_then(|n| usize::try_from(*n).ok()).unwrap_or(0);
            let chars = block.get(3).and_then(|n| usize::try_from(*n).ok()).unwrap_or(0);
            ((block.get(TEXT_HEADER_WORDS..).unwrap_or_default(), length), chars == length)
        })
}

/// The longest `part` looked for in place: it fits one word.
pub(super) const WORD_BYTES: usize = 8;

/// A one in each byte, and each byte's top bit, for finding a byte a word at a time.
const LOW_BITS: u64 = u64::from_ne_bytes([1; 8]);
const HIGH_BITS: u64 = LOW_BITS << 7;

/// The top bit of each byte of `word` that's `byte`, and of no other: unlike the look
/// [`word_in_place_from`] takes, which can also set one above a byte that is, it needs no second
/// look. Each byte's low seven bits plus `0x7f` carry into its top bit when any is set, never into
/// the next byte, so only a byte that's all zeros once `byte` is taken away keeps its top bit clear.
#[inline]
fn bytes_that_are(word: u64, byte: u64) -> u64 {
    const LOW_SEVEN: u64 = !HIGH_BITS;
    let others = word ^ (byte * LOW_BITS);
    !(((others & LOW_SEVEN) + LOW_SEVEN) | others) & HIGH_BITS
}

/// Where `byte` next is in `whole`'s bytes from byte `from` on, or `None`: a separator of one
/// byte, as most `split`s are, found with one look per word and none per place.
#[inline]
fn byte_place_from((whole, length): (&[u64], usize), byte: u64, from: usize) -> Option<usize> {
    let skipped = from / WORD_BYTES;
    let used = whole.get(..length.div_ceil(8)).unwrap_or(whole).get(skipped..).unwrap_or_default();
    // The bytes before `from` in its word are passed over.
    let mut before = u64::MAX << ((from % WORD_BYTES) * 8);
    for (at, word) in used.iter().enumerate() {
        let places = bytes_that_are(u64::from_le(*word), byte) & before;
        if places != 0 {
            let place = (skipped + at) * 8 + usize::try_from(places.trailing_zeros() / 8).unwrap_or(0);
            return (place < length).then_some(place);
        }
        before = u64::MAX;
    }
    None
}

/// Where `part`, of one to eight bytes, first is in `whole`, in bytes, with nothing copied: a word
/// at a time to where `part`'s first byte is, then whether the rest follows. It takes one look per
/// place, so it's linear whatever the strings hold.
fn word_in_place(whole: (&[u64], usize), part: u64, size: usize) -> Option<usize> {
    word_in_place_from(whole, part, size, 0)
}

/// [`word_in_place`] from byte `from` on: the bytes before it in its word are passed over. A
/// byte that's `first` always has its top bit set below, so turning off the ones before `from`
/// can't hide one after it.
fn word_in_place_from(
    (whole, length): (&[u64], usize),
    part: u64,
    size: usize,
    from: usize,
) -> Option<usize> {
    let mask = if size >= WORD_BYTES { u64::MAX } else { (1 << (size * 8)) - 1 };
    let (part, first) = (part & mask, part & 0xff);
    let skipped = from / WORD_BYTES;
    for (at, word) in whole.iter().enumerate().skip(skipped) {
        let word = u64::from_le(*word);
        let others = word ^ (first * LOW_BITS);
        // Each byte that's `first` has its top bit set here, along with perhaps some byte above
        // one that is, which the look below turns down.
        let mut places = others.wrapping_sub(LOW_BITS) & !others & HIGH_BITS;
        if at == skipped {
            places &= u64::MAX << ((from % WORD_BYTES) * 8);
        }
        while places != 0 {
            let byte = usize::try_from(places.trailing_zeros() / 8).unwrap_or(0);
            if at * 8 + byte + size > length {
                return None;
            }
            let next = whole.get(at + 1).map_or(0, |next| u64::from_le(*next));
            let shift = byte * 8;
            let found = if shift == 0 { word } else { (word >> shift) | (next << (64 - shift)) };
            if found & mask == part {
                return Some(at * 8 + byte);
            }
            places &= places - 1;
        }
    }
    None
}

/// Calls `found` with each place `part`, of one to eight bytes, is in `whole`, in bytes, from the
/// first at or after byte `start` on, none overlapping the one before: where a `split` on it cuts.
/// One pass over the words `whole`'s bytes are in, a word at a time to each place `part`'s first
/// byte is, then whether the rest follows, as [`word_in_place`] looks for the first.
#[expect(
    clippy::inline_always,
    reason = "a whole text's `split` passes a start of 0, which inlined folds away, so it costs what it did before a slice's split shared it"
)]
#[inline(always)]
fn each_place_of_from(
    (whole, length): (&[u64], usize),
    part: u64,
    size: usize,
    start: usize,
    mut found: impl FnMut(usize),
) {
    let used = whole.get(..length.div_ceil(8)).unwrap_or(whole);
    let mask = if size >= WORD_BYTES { u64::MAX } else { (1 << (size * 8)) - 1 };
    let (part, first) = (part & mask, part & 0xff);
    // Where the next one may start: after the last found.
    let mut from = start;
    for (at, word) in used.iter().enumerate() {
        let word = u64::from_le(*word);
        // Each byte that's `first` has its top bit set here, and no other, so a separator of one
        // byte, as most are, needs no second look.
        let mut places = bytes_that_are(word, first);
        while places != 0 {
            let byte = usize::try_from(places.trailing_zeros() / 8).unwrap_or(0);
            places &= places - 1;
            let place = at * 8 + byte;
            if place < from {
                continue;
            }
            if place + size > length {
                return;
            }
            // One place to call `found` from, so the work it does for each part stays inlined here.
            if size == 1 || {
                let next = used.get(at + 1).map_or(0, |next| u64::from_le(*next));
                let shift = byte * 8;
                let here = if shift == 0 { word } else { (word >> shift) | (next << (64 - shift)) };
                here & mask == part
            } {
                found(place);
                from = place + size;
            }
        }
    }
}

/// How many characters the first `bytes` bytes of a string's words hold: the bytes that don't carry
/// on a character begun before them, whose top two bits are `10`, counted eight at a time.
pub(super) fn chars_before(words: &[u64], bytes: usize) -> usize {
    let carried = |word: &u64| carried_on(u64::from_le(*word));
    let (whole, last) = words.split_at_checked(bytes / 8).unwrap_or((words, &[]));
    let mut carry_on: u64 = whole.iter().map(|word| u64::from(carried(word).count_ones())).sum();
    if let (Some(last), 1..) = (last.first(), bytes % 8) {
        carry_on += u64::from((carried(last) & !(u64::MAX << (bytes % 8 * 8))).count_ones());
    }
    bytes - usize::try_from(carry_on).unwrap_or(0)
}

/// The top bit of each of a word's bytes that carries on a character of UTF-8: a byte's top bit set
/// and the one below it clear. Shifted up a place, each byte's second bit lands on its own top bit.
pub(super) fn carried_on(word: u64) -> u64 {
    word & !(word << 1) & HIGH_BITS
}

/// Whether `part`'s bytes are in `whole`'s, each given where it is. Bytes are the same question as
/// characters, in UTF-8, where no character's bytes start partway through another's.
pub(super) fn bytes_contain(whole: (&[u64], usize), (part, size): (&[u64], usize)) -> bool {
    if size == 0 {
        return true;
    }
    if size > whole.1 {
        return false;
    }
    if size <= WORD_BYTES {
        let first = part.first().map_or(0, |word| u64::from_le(*word));
        return word_in_place(whole, first, size).is_some();
    }
    // Longer ones are rare, and `str`'s search stays linear however the two repeat themselves.
    let text_of = |(words, length): (&[u64], usize)| {
        let bytes = words.iter().flat_map(|word| word.to_le_bytes()).take(length).collect();
        String::from_utf8(bytes).unwrap_or_default()
    };
    text_of(whole).contains(text_of((part, size)).as_str())
}

/// `part in text`.
pub extern "C" fn contains(whole: i64, part: i64) -> i8 {
    with(|state| i8::from(bytes_contain(bytes_in_block(state, whole), bytes_in_block(state, part))))
}

/// Prints a string as `stdout.print` shows it.
pub extern "C" fn print(address: i64) {
    super::printing(|state: &mut State| {
        let printed = text(state, address).unwrap_or_default();
        super::io::write(state, &printed)
    });
}

/// A new string with an int's text.
pub extern "C" fn int_text(n: i64) -> i64 {
    // Written on the stack, so the only thing made is the string's block. Its digits and sign are
    // ASCII, so they're its text as they are, a character each, with nothing to check or count.
    let mut digits = [0_u8; 20];
    let written = super::text::decimal(n, &mut digits);
    super::made_with("fennec_int_text", |state| text_from_bytes(state, written, written.len()))
}

/// `reversed(text)`: a new string of its characters, last first.
pub extern "C" fn reversed(address: i64) -> i64 {
    super::made_with("fennec_str_reversed", |state| {
        let whole = text(state, address).unwrap_or_default();
        let turned: String = whole.chars().rev().collect();
        text_address(state, &turned)
    })
}

/// `text.codes()`: a new list of the code of each character.
pub extern "C" fn codes(address: i64, element: i64) -> i64 {
    super::made_with("fennec_str_codes", |state| {
        let whole = text(state, address).unwrap_or_default();
        let words: Vec<u64> = whole.chars().map(|c| u64::from(u32::from(c))).collect();
        super::lists::list_of_words(state, element, &words)
    })
}

/// `str.from_code(code)`: a new string of the character with a code, or 0 if none has it.
pub extern "C" fn from_code(code: i64) -> i64 {
    match u32::try_from(code).ok().and_then(char::from_u32) {
        Some(c) => with(|state| text_address(state, c.encode_utf8(&mut [0; 4]))),
        None => 0,
    }
}

/// What's wrong with a number that isn't a character's code.
pub extern "C" fn from_code_problem(code: i64) -> i64 {
    super::made_with("fennec_str_from_code_problem", |state| {
        text_address(state, &format!("{code} isn't the code of a character"))
    })
}

/// A new string with a string's text as it shows inside a collection, in quotes.
pub extern "C" fn str_repr(text: i64) -> i64 {
    super::made_with("fennec_str_repr", |state| {
        let held =
            u64::try_from(text).ok().and_then(|at| state.heap.block(at)).map_or_else(String::new, block_text);
        text_address(state, &crate::format::repr(&Value::Str(held.into())))
    })
}

/// A new string with a float's text, as it prints.
pub extern "C" fn float_text(x: f64) -> i64 {
    super::made_with("fennec_float_text", |state| {
        text_address(state, &crate::format::display(&Value::Float(x)))
    })
}

/// A new string with the text of the value in a block, read from the block.
pub extern "C" fn shown_text(address: i64) -> i64 {
    let shown = super::heap::shown::shown(u64::try_from(address).unwrap_or(0));
    super::made_with("fennec_block_text", |state| text_address(state, &shown))
}

/// As `shown_text`, of a value that writes its own text or holds one that does, whose `def str`
/// can fail: then there's no text.
pub extern "C" fn own_shown_text(address: i64) -> i64 {
    let shown = super::heap::shown::shown(u64::try_from(address).unwrap_or(0));
    if super::failed() {
        return 0;
    }
    super::made_with("fennec_block_own_text", |state| text_address(state, &shown))
}

/// `str(x)` for a `u64`: a new string of its digits, unsigned.
pub extern "C" fn u64_text(n: i64) -> i64 {
    with(|state| text_address(state, &n.cast_unsigned().to_string()))
}

/// `str(x)` for an `f32`: a new string of the shortest text that reads back as it.
pub extern "C" fn f32_text(x: f64) -> i64 {
    with(|state| text_address(state, &crate::format::float32(x)))
}

/// A new string with a `u64`'s text in a format, like `{n:,}`.
pub extern "C" fn u64_spec_text(n: i64, spec: i64, start: i64, end: i64) -> i64 {
    spec_text_with(spec, (start, end), |spec| crate::format::with_spec_u64(n.cast_unsigned(), spec))
}

/// A new string with an `f32`'s text in a format, like `{x:.2f}`.
pub extern "C" fn f32_spec_text(x: f64, spec: i64, start: i64, end: i64) -> i64 {
    spec_text_with(spec, (start, end), |spec| crate::format::with_spec_f32(x, spec))
}

/// A new string with what `format` makes of the spec in the string block `spec`, failing as the
/// format does.
fn spec_text_with(
    spec: i64,
    (start, end): (i64, i64),
    format: impl FnOnce(&str) -> Result<String, String>,
) -> i64 {
    attempt(|state: &mut State| {
        let spec = text(state, spec).unwrap_or_default();
        let piece = format(&spec).map_err(|message| Diagnostic::new(message, span(start, end)))?;
        Ok(text_address(state, &piece))
    })
}

/// A new string with the text in the block `address` filled out to a format's width, as
/// `{name:<12}` writes it.
pub extern "C" fn str_spec_text(address: i64, spec: i64) -> i64 {
    with(|state| {
        let shown = text(state, address).unwrap_or_default();
        let spec = text(state, spec).unwrap_or_default();
        let filled = fennec_syntax::format::width(&spec).map(|(width, _)| width.filled(&shown, false));
        text_address(state, filled.as_deref().unwrap_or(&shown))
    })
}

/// `text.code()`. Fails for anything but one character.
pub extern "C" fn code(address: i64, start: i64, end: i64) -> i64 {
    attempt(|state: &mut State| {
        let whole = text(state, address).unwrap_or_default();
        let mut chars = whole.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            return Ok(i64::from(u32::from(c)));
        }
        let count = whole.chars().count();
        Err(Diagnostic::new(format!("`code` needs one character, but this has {count}"), span(start, end))
            .with_help("use `codes()` for the code of every character"))
    })
}

/// `strip` (0), `lstrip` (1) or `rstrip` (2). A string with nothing to take off is shared,
/// so most lines cost nothing.
pub extern "C" fn strip(address: i64, which: i64) -> i64 {
    super::made_with("fennec_str_strip", |state| {
        let Some(at) = u64::try_from(address).ok() else { return 0 };
        let ends = state.heap.block(at).and_then(|block| Some((ascii_ends(block, which)?, lengths(block))));
        if let Some(((from, to), (length, chars))) = ends {
            if from == 0 && to == length {
                retain(state, at);
                return address;
            }
            // Only ASCII came off, a character a byte.
            let left = chars.saturating_sub(u64::try_from(length - (to - from)).unwrap_or(0));
            return ascii_part_of(state, at, (from, to), left).unwrap_or(0);
        }
        // Short strings are read without allocating.
        let mut short = [0_u8; 120];
        let long;
        let length = state.heap.block(at).and_then(|block| block.get(2)).copied().unwrap_or(0);
        let whole: &[u8] = if let Some(room) = usize::try_from(length).ok().and_then(|n| short.get_mut(..n)) {
            let words =
                state.heap.block(at).and_then(|block| block.get(TEXT_HEADER_WORDS..)).unwrap_or_default();
            for (chunk, word) in room.chunks_mut(8).zip(words) {
                let bytes = word.to_le_bytes();
                chunk.copy_from_slice(bytes.get(..chunk.len()).unwrap_or_default());
            }
            room
        } else {
            long = bytes(state, address).unwrap_or_default().0;
            &long
        };
        let whole = std::str::from_utf8(whole).unwrap_or_default();
        let part = match which {
            1 => whole.trim_start_matches(is_space),
            2 => whole.trim_end_matches(is_space),
            _ => whole.trim_matches(is_space),
        };
        // Nothing but ASCII whitespace comes off most strings.
        let kept = if whole.is_ascii() { part.len() } else { part.chars().count() };
        text_from_bytes(state, part.as_bytes(), kept)
    })
}

/// `strip(chars)` (0), `lstrip(chars)` (1) or `rstrip(chars)` (2): the text with any of the
/// characters in `chars` taken off its ends, as Python's. A string with nothing to take off is
/// shared.
pub extern "C" fn strip_chars(address: i64, chars: i64, which: i64) -> i64 {
    super::made_with("fennec_str_strip_chars", |state| {
        read_two(state, (address, chars), |state, whole, chars| {
            let taken = |c: char| chars.contains(c);
            let part = match which {
                1 => whole.trim_start_matches(taken),
                2 => whole.trim_end_matches(taken),
                _ => whole.trim_matches(taken),
            };
            if part.len() == whole.len()
                && let Ok(at) = u64::try_from(address)
            {
                retain(state, at);
                return address;
            }
            text_address(state, part)
        })
        .unwrap_or(0)
    })
}

/// Whether a character is whitespace, as `isspace` says and Python does: Rust leaves out the
/// four separators from 28 to 31.
fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// The parts of `text` between runs of whitespace, with none that's empty.
fn by_space(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_space).filter(|part| !part.is_empty())
}

/// Whether a byte is a whitespace character, as [`is_space`] says of ASCII.
fn is_ascii_space(byte: u8) -> bool {
    byte == b' ' || (0x09..=0x0d).contains(&byte) || (0x1c..=0x1f).contains(&byte)
}

/// Where `strip` (0), `lstrip` (1) or `rstrip` (2) leaves a string's text, in bytes, when what
/// comes off is ASCII whitespace. `None` when a character that isn't ASCII is at an end it
/// looks at, which may be whitespace of another kind.
fn ascii_ends(block: &[u64], which: i64) -> Option<(usize, usize)> {
    let length = usize::try_from(*block.get(2)?).ok()?;
    let words = block.get(TEXT_HEADER_WORDS..)?;
    let byte = |at: usize| words.get(at / 8).and_then(|word| word.to_le_bytes().get(at % 8).copied());
    let (mut start, mut end) = (0, length);
    while which != 2 && start < end {
        let first = byte(start).filter(u8::is_ascii)?;
        if !is_ascii_space(first) {
            break;
        }
        start += 1;
    }
    while which != 1 && end > start {
        let last = byte(end - 1).filter(u8::is_ascii)?;
        if !is_ascii_space(last) {
            break;
        }
        end -= 1;
    }
    Some((start, end))
}

/// A string owned once of the bytes `from..to` of a string, `chars` characters of them,
/// copied a word at a time.
pub(super) fn ascii_part_of(
    state: &mut State,
    address: u64,
    (from, to): (usize, usize),
    chars: u64,
) -> Option<i64> {
    // A part that ends before it starts is no part. Only a string whose header miscounts its
    // characters gives one, and that's a bug, but not one to read past the string for.
    let kept = to.checked_sub(from)?;
    if kept == 0 {
        return Some(text_from_bytes(state, &[], 0));
    }
    if kept == 1 {
        let byte = state.heap.block(address)?.get(TEXT_HEADER_WORDS + from / 8)?.to_le_bytes();
        let part = byte.get(from % 8..from % 8 + kept)?.to_vec();
        return Some(text_from_bytes(state, &part, kept));
    }
    let words = kept.div_ceil(8);
    // Every word is written below, the header's and the text's, so a reused block isn't zeroed first.
    let mut part = state.heap.fresh_written(TEXT_HEADER_WORDS + words, TEXT_HEADER_WORDS + words);
    let header = text_header((1, state.tables.str_shape), (0, 0), words);
    part.get_mut(..TEXT_HEADER_WORDS)?.copy_from_slice(&header);
    set_lengths(&mut part, kept, chars);
    let source = state.heap.block(address)?.get(TEXT_HEADER_WORDS + from / 8..)?;
    let shift = u32::try_from(from % 8 * 8).ok()?;
    let text = part.get_mut(TEXT_HEADER_WORDS..)?;
    let mut read = source.iter().copied();
    if shift == 0 {
        for word in text {
            *word = read.next().unwrap_or(0);
        }
    } else {
        // Each word of the part is the end of one word and the start of the next, the next carried
        // on as the following one's start.
        let mut low = read.next().unwrap_or(0);
        for word in text {
            let high = read.next().unwrap_or(0);
            *word = low >> shift | high << (64 - shift);
            low = high;
        }
    }
    let tail = u32::try_from(kept % 8 * 8).ok()?;
    if tail > 0
        && let Some(last) = part.last_mut()
    {
        *last &= u64::MAX >> (64 - tail);
    }
    Some(state.heap.insert(part))
}

/// A string's length in bytes and characters, from its block.
fn lengths(block: &[u64]) -> (usize, u64) {
    let length = block.get(2).and_then(|n| usize::try_from(*n).ok()).unwrap_or(0);
    (length, block.get(3).copied().unwrap_or(0))
}

/// Puts a string's text into `joined` from `at` bytes in, giving back its lengths.
fn add_text(joined: &mut [u64], at: usize, part: &[u64]) -> (usize, u64) {
    let (length, chars) = lengths(part);
    let words = part.get(TEXT_HEADER_WORDS..TEXT_HEADER_WORDS + length.div_ceil(8)).unwrap_or_default();
    put_words(joined, at, words, length);
    (length, chars)
}

/// `separator.join(list)` for a list whose items are strings' headers, each one's bytes copied
/// straight from where they are, inline or in a block, into the joined block, whose lengths are
/// theirs and the separators' added up.
fn join_headers(state: &mut State, separator: i64, list: i64) -> Option<i64> {
    let block = state.heap.block(u64::try_from(list).ok()?)?;
    if super::lists::element_in(state, block) != Some(&Element::Text) {
        return None;
    }
    let headers = super::lists::items(block, 3).as_chunks::<3>().0;
    let between = u64::try_from(separator).ok().and_then(|at| state.heap.block(at));
    let between = between.filter(|block| super::heap::is_text(state, block)).unwrap_or_default();
    let (between_bytes, _) = lengths(between);
    let between_words = between.get(TEXT_HEADER_WORDS..).unwrap_or_default();
    let gaps = headers.len().saturating_sub(1);
    let lengths = headers.iter().map(|header| super::text::bytes_of(state, header).1);
    let bytes = between_bytes * gaps + lengths.sum::<usize>();
    // Made here rather than taken from the heap, which the parts are borrowed from.
    let words = bytes.div_ceil(8).max(1);
    let mut joined = vec![0; TEXT_HEADER_WORDS + words].into_boxed_slice();
    if let Some(start) = joined.get_mut(..TEXT_HEADER_WORDS) {
        start.copy_from_slice(&text_header((1, state.tables.str_shape), (0, 0), words));
    }
    let short_between = between_words.first().filter(|_| between_bytes <= 8);
    let mut at = 0;
    for (n, header) in headers.iter().enumerate() {
        if n > 0 && between_bytes > 0 {
            if !short_between.is_some_and(|word| put_short(&mut joined, at, [*word])) {
                put_words(&mut joined, at, between_words, between_bytes);
            }
            at += between_bytes;
        }
        let (words, length) = super::text::bytes_of(state, header);
        let short = super::text::inline_words(header);
        if !short.is_some_and(|short| put_short(&mut joined, at, short)) {
            put_words(&mut joined, at, words, length);
        }
        at += length;
    }
    let chars = chars_before(joined.get(TEXT_HEADER_WORDS..).unwrap_or_default(), bytes);
    // A string of one ASCII character is the one block every such string shares.
    if bytes == 1
        && let Some(address) = joined
            .get(TEXT_HEADER_WORDS)
            .and_then(|word| usize::try_from(word & 0xff).ok())
            .and_then(|byte| state.tables.ascii.get(byte))
    {
        return i64::try_from(*address).ok();
    }
    set_lengths(&mut joined, bytes, u64::try_from(chars).unwrap_or(0));
    Some(state.heap.insert(joined))
}

/// [`put_words`] for a text of up to `N` words with zeros after its bytes: they all go in at once,
/// however few hold any, as a test of how many do is one the processor guesses wrong as often as
/// not. False, with nothing put in, too near the block's end for that.
fn put_short<const N: usize>(block: &mut [u64], from: usize, words: [u64; N]) -> bool {
    let at = TEXT_HEADER_WORDS + from / 8;
    let Some([to @ .., last]) = block.get_mut(at..=at + N) else { return false };
    let shift = u32::try_from(from % 8 * 8).unwrap_or(0);
    let mut before = to.first().map_or(0, |word| word & !(u64::MAX << shift));
    for (to, word) in to.iter_mut().zip(words) {
        *to = before | word << shift;
        // What of a word goes on into the next one: none of it when nothing is shifted.
        before = word >> 1 >> (63 - shift);
    }
    *last = before;
    true
}

/// `separator.join(list)`, for a list of strings, written straight into the joined block.
/// Each string's block is looked up once.
pub extern "C" fn join(separator: i64, list: i64) -> i64 {
    if let Some(joined) = with(|state| join_headers(state, separator, list)) {
        return joined;
    }
    super::made_with("fennec_str_join", |state| {
        let block = |address: u64| state.heap.block(address).unwrap_or_default();
        // Only a string's block is read as text, as `join_headers` reads its separator. Another
        // block's words 2 and 3 aren't a length and a count of characters, and the joined string
        // would count characters its bytes don't hold, which slicing it went past (fennec#2707).
        let text = |address: u64| {
            let found = block(address);
            if super::heap::is_text(state, found) { found } else { &[][..] }
        };
        let between = u64::try_from(separator).map_or(&[][..], text);
        let items = super::lists::items(u64::try_from(list).map_or(&[][..], block), 1);
        let parts: Vec<&[u64]> = items.iter().map(|item| text(*item)).collect();
        let bytes = parts.iter().map(|part| lengths(part).0).sum::<usize>()
            + lengths(between).0 * parts.len().saturating_sub(1);
        // Made here rather than taken from the heap, which the parts are borrowed from.
        let mut joined = vec![0; TEXT_HEADER_WORDS + bytes.div_ceil(8).max(1)].into_boxed_slice();
        let (mut at, mut chars) = (0, 0);
        for (n, part) in parts.iter().enumerate() {
            if n > 0 {
                let (length, count) = add_text(&mut joined, at, between);
                (at, chars) = (at + length, chars + count);
            }
            let (length, count) = add_text(&mut joined, at, part);
            (at, chars) = (at + length, chars + count);
        }
        let words = joined.len() - TEXT_HEADER_WORDS;
        let header = text_header((1, state.tables.str_shape), (0, 0), words);
        if let Some(start) = joined.get_mut(..TEXT_HEADER_WORDS) {
            start.copy_from_slice(&header);
        }
        set_lengths(&mut joined, at, chars);
        state.heap.insert(joined)
    })
}

thread_local! {
    /// The bytes a string block's text is copied into to be read as a `str`, and a second string's,
    /// like the part a `find` looks for, kept to save making them anew for each call.
    static READ: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static READ_PART: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The items a `split` makes, kept to save growing a new list of them for each call: it grows
    /// to the most a split has made, and no more.
    static SPLIT_ITEMS: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Copies a string block's text into `bytes` a word at a time. False when `address` isn't a
/// string's block.
fn copy_out(state: &State, address: i64, bytes: &mut Vec<u8>) -> bool {
    let block = u64::try_from(address).ok().and_then(|at| state.heap.block(at));
    let Some(block) = block.filter(|block| super::heap::is_text(state, block)) else { return false };
    let (length, _) = lengths(block);
    copy_words((block.get(TEXT_HEADER_WORDS..).unwrap_or_default(), length), bytes);
    true
}

/// Runs `with` on a string block's text, copied out into bytes kept for it, with nothing else
/// made: no `String`, no value. None when `address` isn't a string's block.
fn read_text<R>(state: &mut State, address: i64, with: impl FnOnce(&mut State, &str) -> R) -> Option<R> {
    let mut bytes = READ.take();
    let done = copy_out(state, address, &mut bytes)
        .then(|| std::str::from_utf8(&bytes).ok().map(|text| with(state, text)))
        .flatten();
    READ.set(bytes);
    done
}

/// `read_text` for two strings at once, the second, `part`, often what's looked for in the first.
fn read_two<R>(
    state: &mut State,
    (address, part): (i64, i64),
    with: impl FnOnce(&mut State, &str, &str) -> R,
) -> Option<R> {
    let mut bytes = READ_PART.take();
    let done = copy_out(state, part, &mut bytes)
        .then(|| {
            let part = std::str::from_utf8(&bytes).ok()?;
            read_text(state, address, |state, text| with(state, text, part))
        })
        .flatten();
    READ_PART.set(bytes);
    done
}

/// A new string of what `change` makes of a string's bytes, given eight at a time as a word, the
/// first lowest: as many characters of as many bytes, each byte made from its own alone. None when
/// the string is shorter than two bytes, as what's made may be a block there is already.
fn mapped(state: &mut State, address: i64, change: impl Fn(u64) -> u64) -> Option<i64> {
    let (length, chars) = lengths(text_block(state, address));
    if length < 2 {
        return None;
    }
    let words = length.div_ceil(WORD_BYTES);
    let mut block = state.heap.fresh_written(TEXT_HEADER_WORDS + words, TEXT_HEADER_WORDS + words);
    let header =
        text_header((1, state.tables.str_shape), (length, usize::try_from(chars).unwrap_or(length)), words);
    let (start, made) = block.split_at_mut_checked(TEXT_HEADER_WORDS)?;
    start.copy_from_slice(&header);
    let bytes = text_block(state, address).get(TEXT_HEADER_WORDS..).unwrap_or_default();
    for (to, from) in made.iter_mut().zip(bytes) {
        *to = change(*from);
    }
    // What's past the end stays zero, whatever `change` makes of a zero.
    let past = (words * WORD_BYTES - length) * 8;
    if let Some(last) = made.last_mut() {
        *last = *last << past >> past;
    }
    Some(state.heap.insert(block))
}

/// An ASCII string with each of the 26 letters from `first`, `a` or `A`, in its other case, and None
/// for any other, whose letters may change how many bytes they take.
fn in_other_case(state: &mut State, address: i64, first: u8) -> Option<i64> {
    let (_, ascii) = ascii_bytes_in_block(state, address);
    // A byte's top bit is set by the first add from `first` on, and by the second past the last.
    let (from, past) = (u64::from(0x80 - first), u64::from(0x80 - first - 26));
    let changed = |word: u64| {
        let letters = (word + from * LOW_BITS) & !(word + past * LOW_BITS) & HIGH_BITS;
        // The two cases differ in one bit, 0x20.
        word ^ (letters >> 2)
    };
    if ascii { mapped(state, address, changed) } else { None }
}

/// A string with one ASCII character put for another, `old` and `new`, and None when either is
/// anything else.
fn with_one_for_another(state: &mut State, address: i64, old: i64, new: i64) -> Option<i64> {
    let one = |text: i64| {
        let ((bytes, length), ascii) = ascii_bytes_in_block(state, text);
        bytes.first().copied().filter(|_| ascii && length == 1)
    };
    let (old, new) = (one(old)?, one(new)?);
    mapped(state, address, |word| {
        let same = bytes_that_are(word, old);
        // Each top bit found, spread over its whole byte.
        let whole = same | (same - (same >> 7));
        word ^ (whole & ((old ^ new) * LOW_BITS))
    })
}

/// `text.upper()`.
pub extern "C" fn upper(address: i64) -> i64 {
    super::made_with("upper", |state| {
        if let Some(made) = in_other_case(state, address, b'a') {
            return made;
        }
        read_text(state, address, |state, text| text_address(state, &text.to_uppercase())).unwrap_or(0)
    })
}

/// `text.lower()`.
pub extern "C" fn lower(address: i64) -> i64 {
    super::made_with("lower", |state| {
        if let Some(made) = in_other_case(state, address, b'A') {
            return made;
        }
        read_text(state, address, |state, text| text_address(state, &text.to_lowercase())).unwrap_or(0)
    })
}

/// `text.replace(old, new)`.
pub extern "C" fn replace(address: i64, old: i64, new: i64) -> i64 {
    super::made_with("replace", |state| {
        if let Some(made) = with_one_for_another(state, address, old, new) {
            return made;
        }
        let Some(new) = text(state, new) else { return 0 };
        read_two(state, (address, old), |state, text, old| text_address(state, &text.replace(old, &new)))
            .unwrap_or(0)
    })
}

/// `text.find(part)`: which character `part` first starts at, or -1 when it isn't there.
pub extern "C" fn find(address: i64, part: i64) -> i64 {
    with(|state| {
        let looked_for = u64::try_from(part).ok().and_then(|at| state.heap.block(at));
        if !looked_for.is_some_and(|block| super::heap::is_text(state, block)) {
            return -1;
        }
        let (whole, ascii) = ascii_bytes_in_block(state, address);
        find_in(whole, bytes_in_block(state, part), ascii)
    })
}

/// Which character `part` first starts at in `whole`, each given as the words its bytes are in and
/// how many bytes, or -1 when it isn't there. A part of a word or less, as most are, is looked for
/// where both are. The characters before it are counted eight bytes at a time, unless `whole` is
/// `ascii`, when its bytes are its characters and the byte it's found at is the answer. A longer
/// part is looked for by [`find_long`].
///
/// Inlined, so a short part's search doesn't save and restore the many registers a long one's
/// takes.
#[inline]
pub(super) fn find_in(whole: (&[u64], usize), (part, size): (&[u64], usize), ascii: bool) -> i64 {
    if size == 0 {
        return 0;
    }
    if size > WORD_BYTES {
        return find_long(whole, (part, size));
    }
    let first = part.first().map_or(0, |word| u64::from_le(*word));
    let Some(at) = word_in_place(whole, first, size) else { return -1 };
    let before = if ascii { at } else { chars_before(whole.0, at) };
    i64::try_from(before).unwrap_or(-1)
}

/// [`find_in`] for a part longer than a word, which is rare: both are copied out into bytes kept
/// for them, for `str`'s search, which stays linear however the two repeat themselves.
#[inline(never)]
fn find_long(whole: (&[u64], usize), (part, size): (&[u64], usize)) -> i64 {
    let (mut text, mut looked) = (READ.take(), READ_PART.take());
    copy_words(whole, &mut text);
    copy_words((part, size), &mut looked);
    let found = match (std::str::from_utf8(&text), std::str::from_utf8(&looked)) {
        (Ok(text), Ok(part)) => text.find(part).and_then(|at| text.get(..at)),
        _ => None,
    };
    let at = found.map_or(-1, |before| i64::try_from(before.chars().count()).unwrap_or(-1));
    READ.set(text);
    READ_PART.set(looked);
    at
}

/// Where `part` next is in `whole` from byte `from` on, in bytes, or `None`, with nothing
/// copied: its first eight bytes are looked for as [`word_in_place_from`] does, then the rest
/// compared eight at a time, and a part of one byte as [`byte_place_from`] looks. For a loop over
/// a `split`, which looks again from past each one.
#[expect(
    clippy::inline_always,
    reason = "a loop over a `split` calls it for each part, through `split_at_header`, and once `find_range` called it too it stopped being inlined there, which cost log_crunch 0.8%"
)]
#[inline(always)]
pub(super) fn place_from(
    whole: (&[u64], usize),
    (part, size): (&[u64], usize),
    from: usize,
) -> Option<usize> {
    if size == 0 || from > whole.1 {
        return None;
    }
    let head = part.first().map_or(0, |word| u64::from_le(*word));
    if size == 1 {
        return byte_place_from(whole, head & 0xff, from);
    }
    let mut start = from;
    while let Some(at) = word_in_place_from(whole, head, size.min(WORD_BYTES), start) {
        if at + size > whole.1 {
            return None;
        }
        let rest_same = (WORD_BYTES..size).step_by(WORD_BYTES).all(|offset| {
            let count = (size - offset).min(WORD_BYTES);
            let mask = if count >= WORD_BYTES { u64::MAX } else { (1 << (count * 8)) - 1 };
            (super::text::eight_bytes_at(whole.0, at + offset) ^ super::text::eight_bytes_at(part, offset))
                & mask
                == 0
        });
        if rest_same {
            return Some(at);
        }
        start = at + 1;
    }
    None
}

/// Makes `bytes` the `length` bytes packed in `words`. What `bytes` held is written over where it
/// is, so only the room it grows by is zeroed first.
pub(super) fn copy_words((words, length): (&[u64], usize), bytes: &mut Vec<u8>) {
    let words = words.get(..length.div_ceil(8)).unwrap_or(words);
    bytes.resize(words.len() * 8, 0);
    for (to, word) in bytes.as_chunks_mut::<8>().0.iter_mut().zip(words) {
        *to = word.to_le_bytes();
    }
    bytes.truncate(length);
}

/// `text.split(separator)`, or `text.split()` when `separator` is 0: a list of str owned
/// once. An empty separator fails.
pub extern "C" fn split(address: i64, separator: i64, start: i64, end: i64) -> i64 {
    attempt(|state: &mut State| {
        // Both copied out into bytes kept for them, with no `String` made of either.
        let (mut text, mut between) = (READ.take(), READ_PART.take());
        let separated = separator != 0;
        let found =
            copy_out(state, address, &mut text) && (!separated || copy_out(state, separator, &mut between));
        let split = if found {
            split_bytes(state, &text, separated.then_some(between.as_slice()), span(start, end))
        } else {
            Err(lost(start, end))
        };
        READ.set(text);
        READ_PART.set(between);
        split
    })
}

/// `fennec_str_split_header(text, separator, start, end)`: `text.split(separator)` for a text and
/// a separator given as their headers, inline or holding a block, so neither is made a block first.
/// A separator of three zeros is none: `text.split()`.
pub extern "C" fn split_header(
    t0: u64,
    t1: u64,
    t2: u64,
    s0: u64,
    s1: u64,
    s2: u64,
    start: i64,
    end: i64,
) -> i64 {
    attempt(|state: &mut State| {
        if let Some(split) = split_in_words(state, &[t0, t1, t2], &[s0, s1, s2]) {
            return Ok(split);
        }
        // Both copied out into bytes kept for them, with no `String` made of either.
        let (mut text, mut between) = (READ.take(), READ_PART.take());
        let separated = (s0, s1, s2) != (0, 0, 0);
        copy_words(super::text::bytes_of(state, &[t0, t1, t2]), &mut text);
        if separated {
            copy_words(super::text::bytes_of(state, &[s0, s1, s2]), &mut between);
        } else {
            between.clear();
        }
        let split = split_bytes(state, &text, separated.then_some(between.as_slice()), span(start, end));
        READ.set(text);
        READ_PART.set(between);
        split
    })
}

/// The list `whole.split(between)` gives, or `whole.split()` without `between`, owned once, from
/// the bytes of both. They're strings', so UTF-8 already, and aren't read as `str` again where
/// that's not needed:
/// - A separator of one byte is an ASCII character, which in UTF-8 is never part of another
///   character, so the parts between where its byte is found are whole characters.
/// - Splitting ASCII text by whitespace looks for the bytes of ASCII's whitespace.
///
/// Any other separator, and any other text split by whitespace, is split as a `str`.
///
/// A part of 23 bytes or fewer is held inline in its header, with no block. The items go into a
/// list kept from one call to the next, then into the list made, so the list is made once at its
/// size.
pub(super) fn split_bytes(
    state: &mut State,
    whole: &[u8],
    between: Option<&[u8]>,
    at: Span,
) -> Result<i64, Diagnostic> {
    let mut items = SPLIT_ITEMS.take();
    items.clear();
    match between {
        Some([byte]) => {
            let mut rest = whole;
            while let Some((part, after)) =
                find_byte(rest, *byte).and_then(|found| rest.split_at_checked(found))
            {
                put_part(state, &mut items, part);
                rest = after.get(1..).unwrap_or_default();
            }
            put_part(state, &mut items, rest);
        }
        None if whole.is_ascii() => {
            for part in whole.split(|byte| is_ascii_space(*byte)).filter(|part| !part.is_empty()) {
                put_part(state, &mut items, part);
            }
        }
        _ => {
            SPLIT_ITEMS.set(items);
            let lost = |_| Diagnostic::new("the native code lost a string", at);
            let between = between.map(std::str::from_utf8).transpose().map_err(lost)?;
            return split_into(state, std::str::from_utf8(whole).map_err(lost)?, between, at);
        }
    }
    let list = super::lists::list_of_texts(state, &items);
    SPLIT_ITEMS.set(items);
    Ok(list)
}

/// `text.split(separator)` for a separator of one to eight bytes: the list, or `None`, having done
/// nothing, for any other split, which [`split_bytes`] makes.
///
/// The separator is looked for where the text's bytes are, a word at a time, as `find` looks. Its
/// bytes are a string's, so they start with a character's first byte and end with one's last, and
/// wherever they're found in the text is between two of its characters: each part is whole
/// characters. A part of 23 bytes or fewer is made inline from the text's words, shifted into
/// place, and a longer one is a string of its own made from them, so no byte is copied on its own
/// and nothing is read as a `str`.
fn split_in_words(state: &mut State, text: &[u64; 3], separator: &[u64; 3]) -> Option<i64> {
    let (between, size) = super::text::bytes_of(state, separator);
    if size == 0 || size > WORD_BYTES {
        return None;
    }
    let between = between.first().map_or(0, |word| u64::from_le(*word));
    // The text's words are copied out once, whole words at a time, so making a long part's block
    // can't move them.
    let mut words = std::mem::take(&mut state.heap.scratch);
    let ((held, length), ascii) = match super::text::block_of(text) {
        Some(address) => ascii_bytes_in_block(state, address.cast_signed()),
        None => ((&text[..], super::text::inline_length(text)), super::text::inline_ascii(text)),
    };
    words.clear();
    words.extend_from_slice(held.get(..length.div_ceil(8)).unwrap_or_default());
    let mut items = SPLIT_ITEMS.take();
    items.clear();
    let mut from = 0;
    each_place_of_from((&words, length), between, size, 0, |found| {
        put_part_of_words(state, &mut items, (&words, ascii), from, found - from);
        from = found + size;
    });
    put_part_of_words(state, &mut items, (&words, ascii), from, length.saturating_sub(from));
    let list = super::lists::list_of_texts(state, &items);
    SPLIT_ITEMS.set(items);
    state.heap.keep_scratch(words);
    Some(list)
}

/// The list `split` gives of bytes `start..length` of `words`, a text's bytes copied out, cut at
/// each place of `between`, a separator of `size` bytes, one to eight: each part made inline from
/// the words or a string of its own, as [`split_in_words`] makes them. A slice's split, which
/// starts partway; a whole text's is [`split_in_words`]' own loop, which this mustn't slow. The
/// words are `ascii` when the text they're from is.
pub(super) fn split_words(
    state: &mut State,
    (words, ascii): (&[u64], bool),
    (start, length): (usize, usize),
    (between, size): (u64, usize),
) -> i64 {
    let mut items = SPLIT_ITEMS.take();
    items.clear();
    let mut from = start;
    each_place_of_from((words, length), between, size, start, |found| {
        put_part_of_words(state, &mut items, (words, ascii), from, found - from);
        from = found + size;
    });
    put_part_of_words(state, &mut items, (words, ascii), from, length.saturating_sub(from));
    let list = super::lists::list_of_texts(state, &items);
    SPLIT_ITEMS.set(items);
    list
}

/// Adds the part of `length` bytes at byte `start` of `words`, a text's bytes, to a `split`'s
/// items, as a header: inline when it fits, and otherwise a string of its own, whose characters
/// are its bytes when the text is `ascii`.
///
/// Inlined into the loop that finds the parts, as most parts are short: a long part's block is
/// made by a function of its own, so its work doesn't make every short part save and restore the
/// registers it needs.
#[expect(
    clippy::inline_always,
    reason = "a `split` writes every part through this, and as a call of its own at each of its two places it cost about 20 instructions a part"
)]
#[inline(always)]
fn put_part_of_words(
    state: &mut State,
    items: &mut Vec<u64>,
    (words, ascii): (&[u64], bool),
    start: usize,
    length: usize,
) {
    if length <= super::text::INLINE_BYTES {
        items.extend(super::text::inline_from_words(words, start, length));
    } else {
        items.extend(long_part_of_words(state, (words, ascii), start, length));
    }
}

/// The header of the part of `length` bytes, more than fit inline, at byte `start` of `words`,
/// a text's bytes: a string of its own, owned once. Its characters are counted from its bytes,
/// unless the text is `ascii`, when there are as many as bytes.
#[inline(never)]
fn long_part_of_words(
    state: &mut State,
    (words, ascii): (&[u64], bool),
    start: usize,
    length: usize,
) -> [u64; 3] {
    let count = length.div_ceil(8);
    let mut block = state.heap.fresh_written(TEXT_HEADER_WORDS + count, TEXT_HEADER_WORDS + count);
    if let Some(body) = block.get_mut(TEXT_HEADER_WORDS..) {
        // A part starting on a word's first byte, as a line's first part does, is the text's
        // words as they are; any other is put together from the two words each of its is across.
        if start.is_multiple_of(8) {
            for (word, from) in body.iter_mut().zip(words.get(start / 8..).unwrap_or_default()) {
                *word = *from;
            }
        } else {
            for (number, word) in body.iter_mut().enumerate() {
                *word = super::text::eight_bytes_at(words, start + number * 8);
            }
        }
        // The text's bytes after the part's last are cleared, as native code compares words whole.
        let tail = length % 8;
        if tail > 0
            && let Some(last) = body.last_mut()
        {
            *last &= (1_u64 << (tail * 8)) - 1;
        }
    }
    let number = |n: usize| u64::try_from(n).unwrap_or(0);
    let chars =
        if ascii { length } else { chars_before(block.get(TEXT_HEADER_WORDS..).unwrap_or_default(), length) };
    let header = text_header((1, state.tables.str_shape), (length, chars), count);
    if let Some(start) = block.get_mut(..TEXT_HEADER_WORDS) {
        start.copy_from_slice(&header);
    }
    let address = state.heap.insert(block).cast_unsigned();
    [address, number(length), 0]
}

/// Adds a part `split` found to its items: inline in its header when it fits, and otherwise a
/// string of its own, counting its characters from its bytes, which are UTF-8 already.
fn put_part(state: &mut State, items: &mut Vec<u64>, part: &[u8]) {
    if part.len() <= super::text::INLINE_BYTES {
        items.extend(super::text::inline(part));
        return;
    }
    // A character's bytes after its first all start with the bits 10.
    let chars = part.iter().filter(|byte| **byte & 0xC0 != 0x80).count();
    let address = text_from_bytes(state, part, chars).cast_unsigned();
    items.extend([address, u64::try_from(part.len()).unwrap_or(0), 0]);
}

/// Where `wanted` is first in `bytes`, looking eight bytes at a time.
fn find_byte(bytes: &[u8], wanted: u8) -> Option<usize> {
    const ONES: u64 = u64::from_ne_bytes([0x01; 8]);
    const HIGHS: u64 = u64::from_ne_bytes([0x80; 8]);
    let spread = u64::from(wanted) * ONES;
    let (chunks, rest) = bytes.as_chunks::<8>();
    for (number, chunk) in chunks.iter().enumerate() {
        // Each byte equal to `wanted` is zero here, and the lowest zero byte has its high bit set
        // below. A byte above it can be set wrongly too, but never one below it.
        let differs = u64::from_le_bytes(*chunk) ^ spread;
        let zeros = differs.wrapping_sub(ONES) & !differs & HIGHS;
        if zeros != 0 {
            let within = usize::try_from(zeros.trailing_zeros() / 8).unwrap_or(0);
            return Some(number * 8 + within);
        }
    }
    let position = rest.iter().position(|byte| *byte == wanted)?;
    Some(chunks.len() * 8 + position)
}

/// The list `whole.split(between)` gives, or `whole.split()` without `between`, owned once. Each
/// part goes straight into the list's items, with no list of values made on the way and dropped
/// after. An empty separator fails, as the method says.
fn split_into(state: &mut State, whole: &str, between: Option<&str>, at: Span) -> Result<i64, Diagnostic> {
    if between == Some("") {
        return Err(Diagnostic::new("can't split by an empty string", at));
    }
    let mut items = SPLIT_ITEMS.take();
    items.clear();
    let mut put = |state: &mut State, part: &str| put_part(state, &mut items, part.as_bytes());
    let mut one = between.map(str::chars);
    match (one.as_mut().and_then(Iterator::next), one.as_mut().and_then(Iterator::next), between) {
        (_, _, None) => by_space(whole).for_each(|part| put(state, part)),
        // One character, like "é", is looked for as a character, which is quicker.
        (Some(character), None, _) => whole.split(character).for_each(|part| put(state, part)),
        (_, _, Some(between)) => whole.split(between).for_each(|part| put(state, part)),
    }
    let list = super::lists::list_of_texts(state, &items);
    SPLIT_ITEMS.set(items);
    Ok(list)
}

#[cfg(test)]
mod place_tests {
    use std::rc::Rc;

    use super::super::text::inline_bytes;
    use super::super::{Tables, finish, heap, start, with};
    use super::{index_text, slice};
    use crate::packed::Element;

    fn begin() {
        let tables = Tables { shapes: vec![Rc::new(Element::Str)], ..Tables::default() };
        start(tables, crate::Inputs::default());
    }

    fn character(text: i64, at: i64) -> String {
        let bytes = inline_bytes(&index_text(text, at, 0, 0).words).unwrap_or_default();
        String::from_utf8(bytes).unwrap_or_default()
    }

    fn text_in(address: i64) -> String {
        with(|state| super::text(state, address)).unwrap_or_default()
    }

    /// Texts of every length to 40 bytes, held inline or in blocks, joined by separators of every
    /// length to 26: each byte where adding them one by one puts it, counted right, and what's past
    /// the last one zero, as strings' words are compared whole.
    #[test]
    fn a_join_puts_each_text_where_adding_them_does() {
        begin();
        let letters =
            |count: usize| "aé日🦊bcdef".chars().cycle().skip(count % 5).take(count).collect::<String>();
        let header = |text: &str| {
            if text.len() <= 23 {
                return super::super::text::inline(text.as_bytes());
            }
            let address = with(|state| heap::text_address(state, text)).unsigned_abs();
            [address, u64::try_from(text.len()).unwrap(), 0]
        };
        for between in 0..=10 {
            let between = letters(between);
            for first in 0..=14 {
                let parts: Vec<String> = (0..5).map(|n| letters((first + n * 4) % 15)).collect();
                let words: Vec<u64> = parts.iter().flat_map(|part| header(part)).collect();
                let list = with(|state| super::super::lists::list_of_texts(state, &words));
                let separator = with(|state| heap::text_address(state, &between));
                let joined = super::join(separator, list);
                let wanted = parts.join(&between);
                assert_eq!(text_in(joined), wanted, "{parts:?} joined by {between:?}");
                let (length, chars, past) = with(|state| {
                    let block = state.heap.block(joined.unsigned_abs()).unwrap();
                    let (length, chars) = super::lengths(block);
                    let ending = block.get(super::TEXT_HEADER_WORDS + length / 8).copied().unwrap_or(0);
                    (length, chars, ending & u64::MAX << (length % 8 * 8))
                });
                assert_eq!(length, wanted.len());
                assert_eq!(chars, u64::try_from(wanted.chars().count()).unwrap());
                assert_eq!(past, 0, "{wanted:?}");
            }
        }
        finish();
    }

    /// A text of any length made from bytes reads back as it was, and an empty one's word is zero,
    /// where a freed text's bytes were.
    #[test]
    fn a_text_made_where_another_was_holds_only_its_own_bytes() {
        begin();
        for length in 0..=40 {
            let full = with(|state| heap::text_address(state, &"x".repeat(length.max(2))));
            heap::free(full);
            let text: String = "héy, wörld ".chars().cycle().take(length).collect();
            let made = with(|state| heap::text_address(state, &text));
            assert_eq!(text_in(made), text);
            let used = text.len().div_ceil(8).max(1);
            let last = with(|state| {
                state
                    .heap
                    .block(made.unsigned_abs())
                    .unwrap()
                    .get(super::TEXT_HEADER_WORDS + used - 1)
                    .copied()
            });
            let bytes = text.as_bytes().chunks(8).last().unwrap_or_default();
            let mut packed = [0; 8];
            packed.get_mut(..bytes.len()).unwrap().copy_from_slice(bytes);
            assert_eq!(last, Some(u64::from_le_bytes(packed)), "{text:?}");
            heap::free(made);
        }
        finish();
    }

    fn kept() -> (usize, usize, usize) {
        with(|state| {
            let cursor = state.heap.cursor();
            (cursor.address, cursor.chars, cursor.bytes)
        })
    }

    #[test]
    fn reading_keeps_the_place_it_got_to_and_finds_each_character_from_it() {
        begin();
        let wide = "a\u{e9}b\u{65e5}c\u{1f98a}d long enough to have a block of its own";
        let text = with(|state| heap::text_address(state, wide));
        let at = usize::try_from(text).unwrap();
        let all: Vec<char> = wide.chars().collect();
        for (number, expected) in all.iter().enumerate().rev() {
            assert_eq!(character(text, i64::try_from(number).unwrap()), expected.to_string());
        }
        for (number, expected) in wide.chars().enumerate() {
            assert_eq!(character(text, i64::try_from(number).unwrap()), expected.to_string());
            let place = wide.char_indices().nth(number).map(|(place, _)| place).unwrap();
            assert_eq!(kept(), (at, number, place));
        }
        assert_eq!(character(text, -1), wide.chars().last().unwrap().to_string());
        finish();
    }

    #[test]
    fn a_place_is_forgotten_only_when_its_own_string_goes() {
        begin();
        let wide = "\u{e9} a string long enough to have a block of its own";
        let text = with(|state| heap::text_address(state, wide));
        let other =
            with(|state| heap::text_address(state, "\u{e9} another one, also with a block of its own"));
        character(text, 5);
        let at = usize::try_from(text).unwrap();
        // Letting go of another string leaves it.
        heap::free(other);
        assert_eq!(kept().0, at);
        heap::free(text);
        assert_eq!(kept(), (0, 0, 0));
        finish();
    }

    #[test]
    fn a_slice_of_a_string_that_isnt_ascii_is_counted_in_characters() {
        begin();
        let wide = "a\u{e9}b\u{65e5}c\u{1f98a}d long enough to have a block of its own";
        let text = with(|state| heap::text_address(state, wide));
        let part = slice(text, 1, 6, 0, 0);
        with(|state| {
            assert_eq!(super::text(state, part).as_deref(), Some("\u{e9}b\u{65e5}c\u{1f98a}"));
        });
        let tail = slice(text, -3, i64::MIN, 0, 0);
        with(|state| assert_eq!(super::text(state, tail).as_deref(), Some("own")));
        let empty = slice(text, 5, 2, 0, 0);
        with(|state| assert_eq!(super::text(state, empty).as_deref(), Some("")));
        finish();
    }

    /// A slice made in a block freed before, of its size, every word of it set, holds its own
    /// bytes and nothing else, zeros past its end: every word of the part is written, as the block
    /// isn't zeroed first. From every place in a word it can start, at sizes either side of a word.
    #[test]
    fn a_slice_in_a_reused_block_holds_only_its_own_bytes() {
        begin();
        let ascii = "0123456789abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJ";
        let text = with(|state| heap::text_address(state, ascii));
        for from in 0..9 {
            // Sizes either side of a word, and the rest of the text, which reads past its last word.
            for size in [2_usize, 7, 8, 9, 16, 23, 24, 31, ascii.len() - from] {
                let words = super::TEXT_HEADER_WORDS + size.div_ceil(8);
                with(|state| {
                    let mut block = state.heap.fresh(words);
                    block.fill(u64::MAX);
                    state.heap.recycle(block);
                    Some(())
                });
                let part =
                    slice(text, i64::try_from(from).unwrap(), i64::try_from(from + size).unwrap(), 0, 0);
                let wanted = &ascii.as_bytes()[from..from + size];
                with(|state| {
                    let block = state.heap.block(part.cast_unsigned())?;
                    let mut packed = wanted.to_vec();
                    packed.resize(size.div_ceil(8) * 8, 0);
                    let words: Vec<u64> = packed
                        .chunks(8)
                        .map(|eight| u64::from_le_bytes(eight.try_into().unwrap_or([0; 8])))
                        .collect();
                    assert_eq!(
                        block.get(super::TEXT_HEADER_WORDS..),
                        Some(words.as_slice()),
                        "{from}..{}",
                        from + size
                    );
                    Some(())
                });
                heap::free(part);
            }
        }
        heap::free(text);
        finish();
    }

    /// Every byte's top bit is set in what `bytes_that_are` gives exactly when that byte is the
    /// one looked for, for every byte, beside the bytes the faster look trips on: one more or less,
    /// and with its lowest bit turned, above and below a byte that is.
    #[test]
    fn bytes_that_are_a_byte_are_exactly_those() {
        for looked in 0..=255_u8 {
            let near =
                [looked, looked ^ 1, looked.wrapping_add(1), looked.wrapping_sub(1), 0, 0x80, 0xff, b'/'];
            for first in near {
                for second in near {
                    let bytes = [first, second, looked, second, first, looked ^ 1, second, looked];
                    let marked = super::bytes_that_are(u64::from_le_bytes(bytes), u64::from(looked));
                    let wanted = bytes.iter().enumerate().fold(0_u64, |marks, (at, byte)| {
                        if *byte == looked { marks | (0x80 << (at * 8)) } else { marks }
                    });
                    assert_eq!(marked, wanted, "{looked:#x} in {bytes:x?}");
                }
            }
        }
    }

    /// `byte_place_from` finds where Rust's own search finds a byte, from every place in texts
    /// where the byte one below the looked-for one follows it, which the faster look calls a match.
    #[test]
    fn a_byte_is_found_from_each_place_where_rusts_own_search_finds_it() {
        let texts = ["a/./b//.c", "././././././././x", "", "/", "no slash at all here", "\u{e9}/\u{e9}."];
        for text in texts {
            let mut packed = text.as_bytes().to_vec();
            packed.resize(text.len().div_ceil(8) * 8, 0);
            let words: Vec<u64> = packed
                .chunks(8)
                .map(|eight| u64::from_le_bytes(eight.try_into().unwrap_or([0; 8])))
                .collect();
            for looked in [b'/', b'.', b'x', 0] {
                for from in 0..=text.len() + 1 {
                    let wanted = text
                        .as_bytes()
                        .get(from..)
                        .and_then(|rest| rest.iter().position(|byte| *byte == looked).map(|at| at + from));
                    let found = super::byte_place_from((&words, text.len()), u64::from(looked), from);
                    assert_eq!(found, wanted, "{looked:#x} in {text:?} from {from}");
                }
            }
        }
    }

    /// A slice of a long ASCII text that ends where or before it starts, by its positions or
    /// once they're counted from the end, is the empty string.
    #[test]
    fn a_reversed_slice_of_a_long_ascii_text_is_empty() {
        begin();
        let text = with(|state| heap::text_address(state, "a text long enough for a block, ASCII only"));
        for (from, to) in [(3, 1), (5, 5), (40, 2), (-1, -3), (-2, 10), (30, -20), (i64::MIN, -100), (100, 0)]
        {
            let part = slice(text, from, to, 0, 0);
            with(|state| assert_eq!(super::text(state, part).as_deref(), Some(""), "[{from}:{to}]"));
            heap::free(part);
        }
        heap::free(text);
        finish();
    }
}

#[cfg(test)]
mod split_tests {
    use std::rc::Rc;

    use super::super::{Tables, finish, heap, lists, start, text, with};
    use super::split;
    use crate::packed::Element;

    /// The parts `split` gave, read back from the headers that are the list's items. Each part in a
    /// block of its own keeps how many characters it has, as `len` reads them.
    fn parts(list: i64) -> Vec<String> {
        with(|state| {
            let block = state.heap.block(list.cast_unsigned()).unwrap_or_default();
            let items = lists::items(block, 3);
            let texts = text::texts(state, items);
            for (part, words) in texts.iter().zip(items.chunks(3)) {
                let Ok(words) = <[u64; 3]>::try_from(words) else { continue };
                if let Some(address) = text::block_of(&words) {
                    let block = state.heap.block(address).unwrap_or_default();
                    let chars = block.get(3).copied();
                    assert_eq!(chars, Some(u64::try_from(part.chars().count()).unwrap()), "{part:?}");
                    // Past its last byte, its words are zero, as native code compares them whole.
                    let past = block
                        .get(super::TEXT_HEADER_WORDS..)
                        .unwrap_or_default()
                        .iter()
                        .flat_map(|word| word.to_le_bytes())
                        .skip(part.len());
                    assert!(past.into_iter().all(|byte| byte == 0), "{part:?}");
                }
            }
            texts
        })
    }

    /// `find`, `replace`, `upper` and `lower`, reading the text where it is, give what Rust's own
    /// give: characters counted for `find`, wide characters too, and parts that aren't there.
    #[test]
    fn find_replace_upper_and_lower_give_what_rusts_own_give() {
        start(Tables { shapes: vec![Rc::new(Element::Str)], ..Tables::default() }, crate::Inputs::default());
        let string = |text: &str| with(|state| heap::text_address(state, text));
        let read = |address: i64| with(|state| super::text(state, address)).unwrap_or_default();
        let wholes = ["", "caf\u{e9} au lait, \u{e9}t\u{e9}", "GET /api/orders HTTP/1.1\r\nHost: x\r\n\r\n"];
        let parts = ["", "a", "\u{e9}t\u{e9}", "\r\n\r\n", "absent", "orders", "orders HTTP/1.1", "t\u{e9}"];
        for whole in wholes {
            let address = string(whole);
            for part in parts {
                let expected = whole
                    .find(part)
                    .map_or(-1, |at| i64::try_from(whole.get(..at).unwrap().chars().count()).unwrap());
                assert_eq!(super::find(address, string(part)), expected, "{whole:?} {part:?}");
                for new in ["", "\u{1f98a}"] {
                    let replaced = super::replace(address, string(part), string(new));
                    assert_eq!(read(replaced), whole.replace(part, new), "{whole:?} {part:?} {new:?}");
                }
            }
            assert_eq!(read(super::upper(address)), whole.to_uppercase());
            assert_eq!(read(super::lower(address)), whole.to_lowercase());
        }
        finish();
    }

    /// Every ASCII character next to every kind of neighbour, in words full and part full, changed eight
    /// at a time to what Rust's own give, and what's past the text's end left zero, which `==` reads.
    #[test]
    fn ascii_changed_a_word_at_a_time_is_what_rusts_own_give() {
        start(Tables { shapes: vec![Rc::new(Element::Str)], ..Tables::default() }, crate::Inputs::default());
        let string = |text: &str| with(|state| heap::text_address(state, text));
        let words_of = |address: i64| {
            with(|state| {
                let block = state.heap.block(address.cast_unsigned()).unwrap_or_default();
                let words = block.get(2).map_or(0, |bytes| bytes.div_ceil(8));
                let end = super::TEXT_HEADER_WORDS + usize::try_from(words).unwrap();
                block
                    .get(2..4)
                    .into_iter()
                    .chain(block.get(super::TEXT_HEADER_WORDS..end))
                    .flatten()
                    .copied()
                    .collect::<Vec<u64>>()
            })
        };
        let all: String = (0..128_u8).map(char::from).collect();
        let (rest, part): (String, String) =
            (all.chars().skip(1).collect(), all.chars().skip(60).take(35).collect());
        let turned: String = (0..128_u8).rev().map(|byte| char::from(byte ^ 0x20)).collect();
        let accented = format!("caf\u{e9} {all} \u{65e5}\u{1f98a} au lait");
        for whole in
            [all.as_str(), rest.as_str(), part.as_str(), "aZ", "abcdefgh", "{zq\0`@[", &turned, &accented]
        {
            let address = string(whole);
            let same = |made: i64, wanted: &str| {
                assert_eq!(words_of(made), words_of(string(wanted)), "{whole:?}");
            };
            same(super::upper(address), &whole.to_uppercase());
            same(super::lower(address), &whole.to_lowercase());
            for (old, new) in
                [(" ", "_"), ("a", "a"), ("\0", "x"), ("\u{7f}", "\0"), ("`", "a"), ("q", "\u{e9}")]
            {
                same(super::replace(address, string(old), string(new)), &whole.replace(old, new));
            }
        }
        finish();
    }

    /// An inline header packs its bytes as a block's words do, with its tag in its last byte, and
    /// a block made from it holds its text and counts its characters.
    #[test]
    fn an_inline_header_made_a_block_keeps_its_text_and_characters() {
        start(Tables { shapes: vec![Rc::new(Element::Str)], ..Tables::default() }, crate::Inputs::default());
        for short in ["", "a", "\u{e9}t\u{e9}", "eight by", "twenty-three bytes long", "\u{65e5}\u{1f98a}"] {
            let header = text::inline(short.as_bytes());
            let mut packed = [0_u8; 24];
            packed[..short.len()].copy_from_slice(short.as_bytes());
            packed[23] = 0x80 | u8::try_from(short.len()).unwrap();
            let words: Vec<u64> =
                packed.chunks(8).map(|eight| u64::from_le_bytes(eight.try_into().unwrap())).collect();
            assert_eq!(header.to_vec(), words, "{short:?}");
            let [a, b, c] = header;
            let address = text::block(a, b, c);
            with(|state| {
                let block = state.heap.block(address.cast_unsigned()).unwrap_or_default();
                assert_eq!(super::text(state, address).as_deref(), Some(short));
                assert_eq!(block.get(3).copied(), Some(u64::try_from(short.chars().count()).unwrap()));
            });
        }
        finish();
    }

    /// `split` gives what Rust's own split gives, by a separator or by runs of whitespace, short
    /// parts and long, wide characters too.
    #[test]
    fn a_split_gives_the_parts_rusts_own_gives() {
        let long = "a part long enough to need a block of its own";
        let texts = [
            String::new(),
            "/".to_owned(),
            "/api/orders/42".to_owned(),
            "a//b/".to_owned(),
            format!("\u{e9}t\u{e9}/{long}/\u{65e5}\u{672c}\u{1f98a}/{long} \u{e9}t\u{e9}"),
            // ASCII, whose long parts' characters are their bytes, with none counted.
            format!("/{long}/x/{long}"),
            "  spaced \t out\nwords  ".to_owned(),
            "\u{1f}by\u{1c}\u{1d}Python's \u{a0}too\u{1e}".to_owned(),
            // A `.` after each `/`, which looking for `/` a word at a time could take for one.
            format!("a/./b/./{long}/./c//."),
        ];
        let tables = Tables { shapes: vec![Rc::new(Element::Str)], ..Tables::default() };
        start(tables, crate::Inputs::default());
        let slash = with(|state| heap::text_address(state, "/"));
        for whole in &texts {
            let address = with(|state| heap::text_address(state, whole));
            let by_slash: Vec<&str> = whole.split('/').collect();
            assert_eq!(parts(split(address, slash, 0, 0)), by_slash, "{whole:?}");
            let by_space: Vec<&str> = whole
                .split(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
                .filter(|part| !part.is_empty())
                .collect();
            assert_eq!(parts(split(address, 0, 0, 0)), by_space, "{whole:?}");
            // The same given as headers, inline or holding a block, with none made a block.
            let [t0, t1, t2] = with(|state| Some(text::header(state, whole))).unwrap();
            let [s0, s1, s2] = with(|state| Some(text::header(state, "/"))).unwrap();
            assert_eq!(parts(super::split_header(t0, t1, t2, s0, s1, s2, 0, 0)), by_slash);
            assert_eq!(parts(super::split_header(t0, t1, t2, 0, 0, 0, 0, 0)), by_space);
        }
        let empty = with(|state| heap::text_address(state, ""));
        assert_eq!(split(slash, empty, 0, 0), 0);
        let (_, failure, _) = finish();
        assert!(failure.is_some_and(|failure| failure.message == "can't split by an empty string"));
    }
}

#[cfg(test)]
mod concat_tests {
    use std::rc::Rc;

    use super::super::{Tables, aot, finish, heap, lists, start, with};
    use super::{append, concat, join};
    use crate::packed::Element;

    fn begin() {
        let tables = Tables {
            shapes: vec![Rc::new(Element::Str)],
            elements: vec![Rc::new(Element::Str)],
            ..Tables::default()
        };
        start(tables, crate::Inputs::default());
        // Made as native code makes it, once the run has started.
        aot::ascii();
    }

    fn string(text: &str) -> i64 {
        with(|state| heap::text_address(state, text))
    }

    /// A string's text and its lengths in bytes and characters, as its block holds them.
    fn read(address: i64) -> (String, u64, u64) {
        with(|state| {
            let block = state.heap.block(address.cast_unsigned()).unwrap_or_default();
            let text = super::text(state, address).unwrap_or_default();
            (text, block.get(2).copied().unwrap_or(0), block.get(3).copied().unwrap_or(0))
        })
    }

    /// Lets go of one owner, as native code does, which leaves a block shared for the whole run.
    fn let_go(address: i64) {
        with(|state| heap::release(state, address.cast_unsigned()));
    }

    fn allocated() -> u64 {
        with(|state| state.heap.counts.allocated_bytes)
    }

    /// `a + b` puts their bytes one after the other whatever word each ends partway through, and its
    /// lengths are theirs added up, wide characters too.
    #[test]
    fn a_joined_string_holds_both_parts_and_their_lengths_added_up() {
        begin();
        let parts = [
            "",
            "a",
            "abc",
            "abcdefgh",
            "abcdefghi",
            "\u{e9}t\u{e9}",
            "\u{65e5}\u{672c}\u{1f98a} and then some more bytes",
            "seventeen bytes!!",
        ];
        for first in parts {
            for second in parts {
                let (a, b) = (string(first), string(second));
                let joined = concat(a, b);
                let whole = format!("{first}{second}");
                let (text, bytes, chars) = read(joined);
                assert_eq!(text, whole);
                assert_eq!(bytes, u64::try_from(whole.len()).unwrap());
                assert_eq!(chars, u64::try_from(whole.chars().count()).unwrap(), "{whole:?}");
                for address in [a, b, joined] {
                    let_go(address);
                }
            }
        }
        finish();
    }

    /// A string of one ASCII character made by `+` is the block every such string shares, as one
    /// made any other way is.
    #[test]
    fn one_ascii_character_joined_is_the_shared_one() {
        begin();
        let (empty, x) = (string(""), string("x"));
        assert_eq!(concat(empty, x), x);
        assert_eq!(concat(x, empty), x);
        assert_eq!(concat(0, x), x, "what isn't a string adds nothing");
        let_go(empty);
        finish();
    }

    /// Building a string a piece at a time with `+=`, or all at once with `join`, allocates in
    /// proportion to its length, where making each piece's string anew would take its square.
    #[test]
    fn a_string_built_by_appends_or_a_join_costs_in_proportion_to_its_length() {
        begin();
        let piece = string("twelve bytes");
        let appended = |pieces: usize| {
            let before = allocated();
            let mut text = string("");
            for _ in 0..pieces {
                text = append(text, piece);
            }
            assert_eq!(read(text).1, 12 * u64::try_from(pieces).unwrap());
            heap::free(text);
            allocated() - before
        };
        let joined = |pieces: usize| {
            let list = lists::new(0, i64::try_from(pieces).unwrap());
            with(|state| {
                let block = state.heap.block_mut(list.cast_unsigned()).unwrap();
                let items = block.get_mut(lists::LIST_HEADER_WORDS..).unwrap();
                items.iter_mut().take(pieces).for_each(|item| *item = piece.cast_unsigned());
            });
            let before = allocated();
            let comma = string(", ");
            let text = join(comma, list);
            assert_eq!(read(text).1, 14 * u64::try_from(pieces).unwrap() - 2);
            heap::free(text);
            heap::free(comma);
            allocated() - before
        };
        for pieces in [1_000, 3_000, 10_000] {
            // Room doubles as a string grows, so it has at most twice its length, and all it had
            // before at most twice that again.
            let length = 12 * u64::try_from(pieces).unwrap();
            let took = appended(pieces);
            assert!(took <= 8 * length + 1_024, "{pieces} appends took {took} bytes for {length}");
            // A join makes one block, just big enough.
            let length = 14 * u64::try_from(pieces).unwrap();
            let took = joined(pieces);
            assert!(took <= length + 128, "joining {pieces} took {took} bytes for {length}");
        }
        finish();
    }
}

#[cfg(test)]
mod sized_tests {
    use std::rc::Rc;

    use super::super::text::{f32_header, inline_bytes, u64_header};
    use super::super::{Tables, finish, heap, lists, numbers, start, with};
    use super::{f32_spec_text, f32_text, u64_spec_text, u64_text};
    use crate::packed::Element;

    fn begin() {
        let tables = Tables {
            shapes: vec![Rc::new(Element::Str)],
            elements: vec![Rc::new(Element::U64), Rc::new(Element::F32)],
            ..Tables::default()
        };
        start(tables, crate::Inputs::default());
    }

    fn text(address: i64) -> String {
        with(|state| super::text(state, address)).unwrap_or_default()
    }

    fn string(text: &str) -> i64 {
        with(|state| heap::text_address(state, text))
    }

    /// The `f64` that's exactly the `f32` nearest `x`, as native code holds an `f32`.
    #[expect(clippy::cast_possible_truncation, reason = "rounding to an f32 is the point")]
    fn f32_of(x: f64) -> f64 {
        f64::from(x as f32)
    }

    /// A `u64` shows unsigned however big, and an `f32` as the shortest text that reads back as it,
    /// in `str`, a header, and an f-string's spec.
    #[test]
    fn a_u64_shows_unsigned_and_an_f32_shortest() {
        begin();
        let most = u64::MAX.cast_signed();
        assert_eq!(text(u64_text(most)), "18446744073709551615");
        assert_eq!(text(u64_text(7)), "7");
        assert_eq!(text(f32_text(f32_of(0.1))), "0.1");
        assert_eq!(text(f32_text(f32_of(1.0))), "1.0");
        assert_eq!(text(f32_text(f32_of(1e20))), "1e+20");
        assert_eq!(text(f32_text(f32_of(-2.5e-7))), "-2.5e-07");
        assert_eq!(inline_bytes(&u64_header(most).words), Some(b"18446744073709551615".to_vec()));
        assert_eq!(inline_bytes(&f32_header(f32_of(0.1)).words), Some(b"0.1".to_vec()));
        assert_eq!(text(u64_spec_text(most, string(","), 0, 0)), "18,446,744,073,709,551,615");
        assert_eq!(text(u64_spec_text(1234, string(",d"), 0, 0)), "1,234");
        assert_eq!(text(f32_spec_text(f32_of(0.1), string(""), 0, 0)), "0.1");
        assert_eq!(text(f32_spec_text(f32_of(0.1), string(".3f"), 0, 0)), "0.100");
        assert_eq!(u64_spec_text(most, string(".2f"), 0, 0), 0);
        let (_, failure, _) = finish();
        assert!(failure.is_some_and(|failure| failure.message.contains("isn't built yet for a `u64`")));
    }

    /// `int` and `float` read text as Rust's own `trim` then `parse` do, whether it's short
    /// ASCII read where it is or anything else: every kind of whitespace around it, signs, too big,
    /// not a number, and the edge of what's read in place.
    #[test]
    fn numbers_parse_as_rusts_own_trim_and_parse_do() {
        begin();
        let long_spaces = " ".repeat(38);
        let texts = [
            "42".to_owned(),
            " -7 ".to_owned(),
            "\t\n\u{b}\u{c}\r 12 \r\n".to_owned(),
            "\u{a0}5\u{a0}".to_owned(),
            "+3".to_owned(),
            "9223372036854775807".to_owned(),
            "9223372036854775808".to_owned(),
            "-9223372036854775808".to_owned(),
            "18446744073709551615".to_owned(),
            "1.5".to_owned(),
            " 2.5e3 ".to_owned(),
            "nan".to_owned(),
            String::new(),
            "   ".to_owned(),
            "4 2".to_owned(),
            format!("{long_spaces}17"),
            format!("{long_spaces}171"),
            "\u{65e5}".to_owned(),
        ];
        for text in &texts {
            let address = string(text);
            let mut bits = 0;
            let int = numbers::parse_int(address, &mut bits);
            assert_eq!(
                (int, if int == 1 { Some(bits) } else { None }),
                match text.trim().parse::<i64>() {
                    Ok(n) => (1, Some(n)),
                    Err(_) => (0, None),
                },
                "int {text:?}"
            );
            let float = numbers::parse_float(address, &mut bits);
            match text.trim().parse::<f64>() {
                Ok(n) => assert_eq!(
                    (float, f64::from_bits(bits.cast_unsigned()).to_bits()),
                    (1, n.to_bits()),
                    "float {text:?}"
                ),
                Err(_) => assert_eq!(float, 0, "float {text:?}"),
            }
        }
        finish();
    }

    /// Inside a list, the runtime shows each kind as it shows one alone.
    #[test]
    fn lists_of_u64_and_f32_show_as_their_items_do() {
        begin();
        let unsigned = lists::new(0, 2);
        let floats = lists::new(1, 2);
        with(|state| {
            let words = state.heap.block_mut(u64::try_from(unsigned).unwrap()).unwrap();
            words[lists::LIST_HEADER_WORDS] = u64::MAX;
            words[lists::LIST_HEADER_WORDS + 1] = 3;
            let words = state.heap.block_mut(u64::try_from(floats).unwrap()).unwrap();
            words[lists::LIST_HEADER_WORDS] = f32_of(0.1).to_bits();
            words[lists::LIST_HEADER_WORDS + 1] = f32_of(2.0).to_bits();
        });
        assert_eq!(heap::shown::shown(u64::try_from(unsigned).unwrap()), "[18446744073709551615, 3]");
        assert_eq!(heap::shown::shown(u64::try_from(floats).unwrap()), "[0.1, 2.0]");
        heap::free(unsigned);
        heap::free(floats);
        finish();
    }
}
