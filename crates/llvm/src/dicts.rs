//! Dicts and sets, in the runtime's blocks: lookups here, and anything that grows or copies one
//! in the runtime. A key's hash is worked out the way the runtime does it.

use std::fmt::Write as _;

use fennec_ir::{InstKind, LocalId, Operand};
use fennec_layout::Ty;
use fennec_rt::embed::dicts::{DICT_HEADER_WORDS, ENTRY_WORDS, LONGEST_PROBE, Word};
use fennec_rt::embed::layout::{TEXT, TEXT_BYTES, TEXT_CHARS};
use fennec_syntax::{BinOp, Span};

use crate::emit::Emit;
use crate::kinds::Kind;

/// Where a lookup just before a store found the store's key.
pub(crate) struct Found {
    /// The key's entry, or null.
    pub(crate) entry: String,
    /// Whether the dict it searched is surely the one the store writes: the store's own local's,
    /// which nothing has written since the lookup, or it would have been forgotten. A dict read
    /// out of a field isn't: the store compares the block it searched with the one there now.
    pub(crate) sure: bool,
}

/// What a word of a string or a struct is multiplied by, and what an int key is: the runtime's
/// `MIX` and `INT_MIX`.
const MIX: u64 = 0x9E37_79B9_7F4A_7C15;
const INT_MIX: u64 = 0x03EB_3F3E_5F14_4005;
/// Where a dict's count of keys, entries used and slots less one are.
const KEYS: u32 = 16;
const USED: u32 = 24;
const MASK: u32 = 32;
/// Where a dict says how its keys are hashed: 0 the fast way, 1 the strong way.
const HOW_HASHED: u32 = 40;
/// Where an entry's key is.
const ENTRY_KEY: usize = 8;
/// The hash a removed entry has.
const REMOVED: i64 = -1;

/// What a find helper does for a dict hashed the strong way, for a one-word key.
const STRONG_WORD: &str = "  %strong_hash = call i64 @fen_strong_word(i64 %key)\n";

/// The same for a key of 23 bytes or fewer, in a helper that has `%bytes`.
const STRONG_BYTES_OF_BYTES: &str = "  %strong_hash = call i64 @fen_strong_bytes(ptr %bytes, i64 %length)\n";

/// The same for a key given as its bytes and their length.
const STRONG_BYTES: &str = "  %strong_hash = call i64 @fen_strong_bytes(ptr %key, i64 %length)\n";

/// Loads the hash seed, which is set before the program starts and never changes.
const SEEDED_LENGTH: &str =
    "  %seed = load i64, ptr @fennec_hash_seed, !invariant.load !1\n  %seeded = xor i64 %length, %seed\n";

/// How many words an entry takes in a dict of one-word values whose keys are strings, held as their
/// headers: a hash, the header's three and a value.
const HEADER_ENTRY_WORDS: usize = 5;

fn header_bytes() -> i64 {
    i64::try_from(DICT_HEADER_WORDS * 8).unwrap_or(40)
}

/// The start of a function that looks up a key: gives back its entry's address, or zero.
fn find_start(name: &str, key_type: &str, strong: &str) -> String {
    find_start_wide(name, key_type, ENTRY_WORDS, strong)
}

/// A lookup helper's name for entries `width` words wide: its own for a dict of one-word values,
/// which are `usual` wide, and one with the width in it for a dict that holds its values in
/// the entry.
fn named_for(name: &str, width: usize, usual: usize) -> String {
    if width == usual { name.to_owned() } else { format!("{name}_e{width}") }
}

/// [`find_start`] for entries `width` words wide.
fn find_start_wide(name: &str, key_type: &str, width: usize, strong: &str) -> String {
    let header = header_bytes();
    format!(
        "define internal ptr @{name}(ptr %d, {key_type} %key, i64 %given) #0 {{\nentry:\n  %how_at = getelementptr inbounds i8, ptr %d, i64 {HOW_HASHED}\n  %how = load i64, ptr %how_at\n  %is_strong = icmp ne i64 %how, 0\n  br i1 %is_strong, label %rehash, label %probe, !prof !0\nrehash:\n{strong}  br label %probe\nprobe:\n  %hash = phi i64 [ %given, %entry ], [ %strong_hash, %rehash ]\n  %mask_at = getelementptr inbounds i8, ptr %d, i64 {MASK}\n  %mask = load i64, ptr %mask_at\n  %slots = getelementptr inbounds i8, ptr %d, i64 {header}\n  %count = add i64 %mask, 1\n  %first = and i64 %hash, %mask\n  %entries = getelementptr inbounds i32, ptr %slots, i64 %count\n  br label %head\nhead:\n  %at = phi i64 [ %first, %probe ], [ %after, %next ]\n  %slot = getelementptr inbounds i32, ptr %slots, i64 %at\n  %held = load i32, ptr %slot\n  %taken = zext i32 %held to i64\n  %empty = icmp eq i64 %taken, 0\n  br i1 %empty, label %none, label %check\nnone:\n  ret ptr null\ncheck:\n  %number = add i64 %taken, -1\n  %entry_at = getelementptr inbounds [{width} x i64], ptr %entries, i64 %number\n  %theirs = load i64, ptr %entry_at\n  %same_hash = icmp eq i64 %theirs, %hash\n  br i1 %same_hash, label %compare, label %next\nnext:\n  %stepped = add i64 %at, 1\n  %after = and i64 %stepped, %mask\n  br label %head\nfound:\n  ret ptr %entry_at\ncompare:\n  %other_at = getelementptr inbounds i8, ptr %entry_at, i64 {ENTRY_KEY}\n"
    )
}

impl Emit<'_, '_, '_> {
    pub(crate) fn word_kind(&self, word: Word) -> Option<Kind> {
        // A dict holds a string as its block, where strings are otherwise headers.
        if word == Word::Str {
            return Some(Kind::TextBlock);
        }
        // A value held in the entry is the plain type its number names, or a string's header.
        if let Word::InPlace(number) = word {
            let value = self.module.layouts.dict_value(number)?;
            return Kind::from_ty(self.module.layouts, value);
        }
        Kind::from_ty(self.module.layouts, word_ty(word))
    }

    /// How many words a dict's entry holds a key or a value as: one, unless it's held in the entry
    /// itself, as a string key's header is, and a struct whose words are the entry's.
    fn words_in_entry(&self, word: Word) -> usize {
        let words = match word {
            Word::Text => 3,
            Word::InPlace(_) => match self.word_kind(word) {
                Some(Kind::Struct(id) | Kind::Enum(id)) => self.module.layouts.words_held(id),
                Some(kind) => kind.size(self.module.layouts) / 8,
                None => 1,
            },
            _ => 1,
        };
        usize::try_from(words).unwrap_or(1)
    }

    /// How many words an entry takes in a dict with these keys and values: its hash, its key and
    /// its value.
    fn stride(&self, key: Word, value: Word) -> usize {
        1 + self.words_in_entry(key) + self.words_in_entry(value)
    }

    /// Where an entry's value is, in bytes: after its hash and its key.
    fn entry_value(&self, key: Word) -> usize {
        8 + self.words_in_entry(key) * 8
    }

    /// The struct or enum a dict holds its keys as in its entries, when it does.
    fn key_in_entry(&self, key: Word) -> Option<u32> {
        match (key, self.word_kind(key)) {
            (Word::InPlace(_), Some(Kind::Struct(id) | Kind::Enum(id))) => Some(id),
            _ => None,
        }
    }

    /// The number of the shape of a dict with these keys and values, which the runtime sets: in a
    /// symbol naming them by what they are, not by numbers that move (see `ty_named`).
    pub(crate) fn dict_shape(&mut self, key: Word, value: Word) -> String {
        let layouts = self.module.layouts;
        let symbol = format!(
            "d_{}_{}",
            crate::kinds::word_named(layouts, key),
            crate::kinds::word_named(layouts, value)
        );
        self.module.add_dict(&symbol, (key, value));
        self.declare(&format!("@\"{symbol}\" = external dso_local global i64"));
        let shape = self.temp();
        self.line(&format!("{shape} = load i64, ptr @\"{symbol}\", !invariant.load !1"));
        shape
    }

    /// A new empty dict with room for `room` keys.
    fn new_dict(&mut self, key: Word, value: Word, room: &str) -> String {
        let shape = self.dict_shape(key, value);
        self.declare("declare ptr @fennec_dict_new(i64, i64) nounwind");
        let dict = self.temp();
        self.line(&format!("{dict} = call ptr @fennec_dict_new(i64 {shape}, i64 {room})"));
        dict
    }

    /// A key's hash. `key` is a number, or the address of a struct's words. A string's is worked out
    /// from its bytes, where it's looked up.
    fn hash(&mut self, word: Word, key: &str) -> String {
        let mixed = if let Word::InPlace(_) = word {
            let words = self.words_in_entry(word);
            let (seed, mut hash) = (self.hash_seed(), self.temp());
            self.line(&format!("{hash} = xor i64 {words}, {seed}"));
            for at in 0..words {
                let (place, word_held, mixed) = (self.temp(), self.temp(), self.temp());
                self.line(&format!("{place} = getelementptr inbounds i64, ptr {key}, i64 {at}"));
                self.line(&format!("{word_held} = load i64, ptr {place}"));
                self.line(&format!("{mixed} = xor i64 {hash}, {word_held}"));
                hash = self.folded(&mixed);
            }
            hash
        } else {
            let (seed, seeded) = (self.hash_seed(), self.temp());
            self.line(&format!("{seeded} = xor i64 {key}, {seed}"));
            self.fold_helper("fen_fold_int", INT_MIX);
            let folded = self.temp();
            self.line(&format!("{folded} = call i64 @fen_fold_int(i64 {seeded})"));
            folded
        };
        self.finished(&mixed)
    }

    /// This run's hash seed, as a value.
    fn hash_seed(&mut self) -> String {
        self.declare("@fennec_hash_seed = external dso_local global i64");
        let seed = self.temp();
        self.line(&format!("{seed} = load i64, ptr @fennec_hash_seed, !invariant.load !1"));
        seed
    }

    /// Whatever's been hashed so far mixed, by `@fen_fold`.
    fn folded(&mut self, hash: &str) -> String {
        self.fold_helper("fen_fold", MIX);
        let folded = self.temp();
        self.line(&format!("{folded} = call i64 @fen_fold(i64 {hash})"));
        folded
    }

    /// A hash as an entry holds it, its top bit clear, from the last word's mix.
    fn finished(&mut self, mixed: &str) -> String {
        let hash = self.temp();
        self.line(&format!("{hash} = lshr i64 {mixed}, 1"));
        hash
    }

    /// Defines `name`, the hash's one step with `multiplier`: the runtime's `folded`.
    fn fold_helper(&mut self, name: &str, multiplier: u64) {
        self.module.add_helper(
            name,
            format!(
                "define internal i64 @{name}(i64 %hash) alwaysinline #0 {{\n  %wide = zext i64 %hash to i128\n  %product = mul nuw i128 %wide, {multiplier}\n  %low = trunc i128 %product to i64\n  %above = lshr i128 %product, 64\n  %high = trunc nuw i128 %above to i64\n  %folded = xor i64 %low, %high\n  ret i64 %folded\n}}\n\n"
            ),
        );
    }

    /// Defines what a find helper calls to hash a key for a dict hashed the strong way: the same
    /// words as `strong_hash` in the runtime, one `fennec_dict_strong_step` each.
    fn strong_hash_helpers(&mut self) {
        self.declare("declare i64 @fennec_dict_strong_step(i64, i64) nounwind");
        self.declare("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)");
        self.module.add_helper(
            "fen_strong_word",
            "define internal i64 @fen_strong_word(i64 %key) #0 {\nentry:\n  %count = call i64 @fennec_dict_strong_step(i64 0, i64 1)\n  %mixed = call i64 @fennec_dict_strong_step(i64 %count, i64 %key)\n  %hash = lshr i64 %mixed, 1\n  ret i64 %hash\n}\n\n".to_owned(),
        );
        self.module.add_helper(
            "fen_strong_words",
            "define internal i64 @fen_strong_words(ptr %key, i64 %count) #0 {\nentry:\n  %start = call i64 @fennec_dict_strong_step(i64 0, i64 %count)\n  br label %head\nhead:\n  %mixed = phi i64 [ %start, %entry ], [ %after, %body ]\n  %at = phi i64 [ 0, %entry ], [ %next, %body ]\n  %more = icmp ult i64 %at, %count\n  br i1 %more, label %body, label %done\nbody:\n  %place = getelementptr inbounds i64, ptr %key, i64 %at\n  %word = load i64, ptr %place\n  %after = call i64 @fennec_dict_strong_step(i64 %mixed, i64 %word)\n  %next = add i64 %at, 1\n  br label %head\ndone:\n  %hash = lshr i64 %mixed, 1\n  ret i64 %hash\n}\n\n".to_owned(),
        );
        self.module.add_helper(
            "fen_strong_bytes",
            "define internal i64 @fen_strong_bytes(ptr %bytes, i64 %length) #0 {\nentry:\n  %part = alloca i64\n  %start = call i64 @fennec_dict_strong_step(i64 0, i64 %length)\n  %whole = lshr i64 %length, 3\n  br label %head\nhead:\n  %mixed = phi i64 [ %start, %entry ], [ %after, %body ]\n  %at = phi i64 [ 0, %entry ], [ %next, %body ]\n  %more = icmp ult i64 %at, %whole\n  br i1 %more, label %body, label %tail\nbody:\n  %place = getelementptr inbounds i64, ptr %bytes, i64 %at\n  %word = load i64, ptr %place, align 1\n  %after = call i64 @fennec_dict_strong_step(i64 %mixed, i64 %word)\n  %next = add i64 %at, 1\n  br label %head\ntail:\n  %rest = and i64 %length, 7\n  %some = icmp ne i64 %rest, 0\n  br i1 %some, label %last, label %done\nlast:\n  store i64 0, ptr %part\n  %from = getelementptr inbounds i64, ptr %bytes, i64 %whole\n  call void @llvm.memcpy.p0.p0.i64(ptr %part, ptr %from, i64 %rest, i1 false)\n  %last_word = load i64, ptr %part\n  %last_mixed = call i64 @fennec_dict_strong_step(i64 %mixed, i64 %last_word)\n  %last_hash = lshr i64 %last_mixed, 1\n  ret i64 %last_hash\ndone:\n  %hash = lshr i64 %mixed, 1\n  ret i64 %hash\n}\n\n".to_owned(),
        );
    }

    /// The address of a key's entry, or zero, in a dict of these keys and values. A dict that
    /// holds its values in the entry has wider entries, so its lookups are functions of their own.
    fn find(&mut self, dict: &str, (word, value): (Word, Word), key: &str) -> String {
        self.strong_hash_helpers();
        let (width, usual) = (self.stride(word, value), self.stride(word, Word::Nothing));
        if matches!(word, Word::Float | Word::F32) {
            return self.find_float_key(dict, key, width);
        }
        if let Word::Plain(id) = word {
            return self.find_by_value(dict, id, key);
        }
        // A key held by a block, like a list, is hashed by what it holds, which the runtime does.
        if matches!(word, Word::Block(_)) {
            return self.find_block(dict, key);
        }
        // A key held as a header is found by its bytes here, as a slice's are: its inline bytes
        // are zero after its length, as a block's text is, so they hash the same.
        if word == Word::Text {
            let (bytes, length) = (self.header_bytes(key), self.header_byte_length(key));
            // An inline key's header is copied whole where `header_bytes` puts it.
            return self.find_text_key(dict, (&bytes, KeyBytes::Header), &length, width);
        }
        if word == Word::Str {
            debug_assert_eq!(width, usual, "a dict of block keys holds one-word values");
            self.string_slice_helpers();
            let (bytes, length) = (self.header_bytes(key), self.header_byte_length(key));
            let (mixed, entry) = (self.temp(), self.temp());
            self.line(&format!("{mixed} = call i64 @fen_slice_hash(ptr {bytes}, i64 {length})"));
            let hash = self.finished(&mixed);
            self.line(&format!(
                "{entry} = call ptr @fen_find_slice(ptr {dict}, ptr {bytes}, i64 {length}, i64 {hash})"
            ));
            return entry;
        }
        let hash = self.hash(word, key);
        let (name, key_type) = if let Word::InPlace(_) = word {
            let words = self.words_in_entry(word);
            let name = named_for(&format!("fen_find_words{words}"), width, usual);
            let strong = format!("  %strong_hash = call i64 @fen_strong_words(ptr %key, i64 {words})\n");
            let mut text = find_start_wide(&name, "ptr", width, &strong);
            // A key with no words is equal to every other of its type.
            let first = if words == 0 { "found" } else { "w0" };
            let _ = writeln!(text, "  br label %{first}");
            for at in 0..words {
                let after = if at + 1 == words { "found".to_owned() } else { format!("w{}", at + 1) };
                let _ = write!(
                    text,
                    "w{at}:\n  %a{at}_at = getelementptr inbounds i64, ptr %other_at, i64 {at}\n  %b{at}_at = getelementptr inbounds i64, ptr %key, i64 {at}\n  %a{at} = load i64, ptr %a{at}_at\n  %b{at} = load i64, ptr %b{at}_at\n  %s{at} = icmp eq i64 %a{at}, %b{at}\n  br i1 %s{at}, label %{after}, label %next\n"
                );
            }
            text += "}\n\n";
            self.module.add_helper(&name, text);
            (name, "ptr")
        } else {
            let name = named_for("fen_find_int", width, usual);
            let mut text = find_start_wide(&name, "i64", width, STRONG_WORD);
            text += "  %other = load i64, ptr %other_at\n  %same = icmp eq i64 %other, %key\n  br i1 %same, label %found, label %next\n}\n\n";
            self.module.add_helper(&name, text);
            (name, "i64")
        };
        let entry = self.temp();
        self.line(&format!("{entry} = call ptr @{name}(ptr {dict}, {key_type} {key}, i64 {hash})"));
        entry
    }

    /// A plain key as a block of its own, owned once, with owners of what it holds.
    fn key_block(&mut self, id: u32, key: &str) -> Result<String, String> {
        let kind = Kind::from_ty(self.module.layouts, Ty::Struct(id)).unwrap_or(Kind::Struct(id));
        let block = self.new_block_of(id, key)?;
        let fields = self.offset(&block, crate::lists::FIELDS_OFFSET);
        self.retain_inline(&kind, &fields);
        Ok(block)
    }

    /// The entry of a plain key that's hashed by what it holds.
    fn find_by_value(&mut self, dict: &str, id: u32, key: &str) -> String {
        let block = self.key_block(id, key).unwrap_or_default();
        let entry = self.find_block(dict, &block);
        self.release_quietly(&block);
        entry
    }

    /// The entry of a key in a block, which stays the caller's, hashed by what it holds.
    fn find_block(&mut self, dict: &str, block: &str) -> String {
        self.declare("declare ptr @fennec_dict_find_by_value(ptr, ptr) nounwind");
        let entry = self.temp();
        self.line(&format!("{entry} = call ptr @fennec_dict_find_by_value(ptr {dict}, ptr {block})"));
        entry
    }

    /// The entry of a float key, given as its bits. Floats have one equality, with `-0.0` the same
    /// as `0.0` and every NaN the same, so they're hashed and compared as one form of each, while
    /// the entry keeps the key as it was written.
    fn find_float_key(&mut self, dict: &str, key: &str, width: usize) -> String {
        let nan = f64::NAN.to_bits().cast_signed();
        self.module.add_helper(
            "fen_float_key",
            format!(
                "define internal i64 @fen_float_key(i64 %bits) #0 {{\nentry:\n  %value = bitcast i64 %bits to double\n  %zero = fcmp oeq double %value, 0x0000000000000000\n  %nan = fcmp uno double %value, %value\n  %plain = select i1 %zero, i64 0, i64 %bits\n  %key = select i1 %nan, i64 {nan}, i64 %plain\n  ret i64 %key\n}}\n\n"
            ),
        );
        let name = named_for("fen_find_float", width, ENTRY_WORDS);
        let mut text = find_start_wide(&name, "i64", width, STRONG_WORD);
        text += "  %other = load i64, ptr %other_at\n  %other_key = call i64 @fen_float_key(i64 %other)\n  %same = icmp eq i64 %other_key, %key\n  br i1 %same, label %found, label %next\n}\n\n";
        self.module.add_helper(&name, text);
        let wanted = self.temp();
        self.line(&format!("{wanted} = call i64 @fen_float_key(i64 {key})"));
        let hash = self.hash(Word::Int, &wanted);
        let entry = self.temp();
        self.line(&format!("{entry} = call ptr @{name}(ptr {dict}, i64 {wanted}, i64 {hash})"));
        entry
    }

    /// The entry of the string key with these bytes in a dict whose keys are held as headers,
    /// or null: hashed as a block's text is, and compared by bytes, inline keys where they lie.
    fn find_text_key(
        &mut self,
        dict: &str,
        (bytes, from): (&str, KeyBytes),
        length: &str,
        width: usize,
    ) -> String {
        let short_find = self.find_short_key_helper(from, width);
        let (short, quick, slow, joined) =
            (self.temp(), self.label("short_key"), self.label("long_key"), self.label("key_found"));
        self.line(&format!("{short} = icmp ule i64 {length}, 23"));
        self.line(&format!("br i1 {short}, label %{quick}, label %{slow}"));
        self.start_block(&quick);
        let found_short = self.temp();
        self.line(&format!("{found_short} = call ptr @{short_find}(ptr {dict}, ptr {bytes}, i64 {length})"));
        self.line(&format!("br label %{joined}"));
        self.start_block(&slow);
        let found_long = self.find_long_text_key(dict, bytes, length, width);
        let long_end = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let entry = self.temp();
        self.line(&format!("{entry} = phi ptr [ {found_short}, %{quick} ], [ {found_long}, %{long_end} ]"));
        entry
    }

    /// [`Self::find_text_key`] for a key of any length, compared by its bytes.
    fn find_long_text_key(&mut self, dict: &str, bytes: &str, length: &str, width: usize) -> String {
        self.string_slice_helpers();
        let name = named_for("fen_find_header_key", width, HEADER_ENTRY_WORDS);
        let mut find = find_start_wide(&name, "ptr", width, STRONG_BYTES)
            .replace("(ptr %d, ptr %key, i64 %given)", "(ptr %d, ptr %key, i64 %length, i64 %given)");
        find += &format!(
            "  %last_at = getelementptr inbounds i8, ptr %entry_at, i64 24\n  %last = load i64, ptr %last_at\n  %inline = icmp slt i64 %last, 0\n  br i1 %inline, label %short, label %long\nshort:\n  %tag = lshr i64 %last, 56\n  %short_length = and i64 %tag, 127\n  %same_short = icmp eq i64 %short_length, %length\n  br i1 %same_short, label %short_bytes, label %next\nshort_bytes:\n  %short_order = call i32 @memcmp(ptr %other_at, ptr %key, i64 %length)\n  %short_equal = icmp eq i32 %short_order, 0\n  br i1 %short_equal, label %found, label %next\nlong:\n  %other = load ptr, ptr %other_at\n  %long_length_at = getelementptr inbounds i8, ptr %other, i64 {TEXT_BYTES}\n  %long_length = load i64, ptr %long_length_at\n  %same_long = icmp eq i64 %long_length, %length\n  br i1 %same_long, label %long_bytes, label %next\nlong_bytes:\n  %their_text = getelementptr inbounds i8, ptr %other, i64 {TEXT}\n  %long_order = call i32 @memcmp(ptr %their_text, ptr %key, i64 %length)\n  %long_equal = icmp eq i32 %long_order, 0\n  br i1 %long_equal, label %found, label %next\n}}\n\n"
        );
        self.module.add_helper(&name, find);
        let (mixed, entry) = (self.temp(), self.temp());
        self.line(&format!("{mixed} = call i64 @fen_slice_hash(ptr {bytes}, i64 {length})"));
        let hash = self.finished(&mixed);
        self.line(&format!("{entry} = call ptr @{name}(ptr {dict}, ptr {bytes}, i64 {length}, i64 {hash})"));
        entry
    }

    /// A key as `find` takes it: a word for a number, or an address.
    fn key_value(&mut self, operand: &Operand, word: Word) -> Result<String, String> {
        // A generic function's `T` may be an optional, which a dict holds as an enum, where a local
        // has one of a string or a block as one word.
        if let Word::Plain(_) = word
            && let Some(kind) = self.word_kind(word)
            && self.is_optional(&kind)
        {
            return self.value_for_entry(operand, &kind);
        }
        let (value, kind) = self.operand(operand)?;
        if kind == Kind::Bool {
            let wide = self.temp();
            self.line(&format!("{wide} = zext i1 {value} to i64"));
            return Ok(wide);
        }
        if matches!(word, Word::Float | Word::F32) {
            let bits = self.temp();
            self.line(&format!("{bits} = bitcast double {value} to i64"));
            return Ok(bits);
        }
        Ok(value)
    }

    /// A value as the word a dict keeps, handing over an owner if it's a block. Every kind is
    /// named, so a new one is a compile error here rather than a word of the wrong type.
    fn dict_word(&mut self, kind: &Kind, value: &str, retain: bool) -> Result<String, String> {
        let word = self.temp();
        match kind {
            // Already a word.
            Kind::Int | Kind::U64 => return Ok(value.to_owned()),
            Kind::Unit => return Ok("0".to_owned()),
            Kind::Float | Kind::F32 => self.line(&format!("{word} = bitcast double {value} to i64")),
            Kind::Bool => self.line(&format!("{word} = zext i1 {value} to i64")),
            // A header becomes a block of its own, the dict's.
            Kind::Str | Kind::TextBlock => {
                let block = self.owned_text_block(value);
                if !retain {
                    self.release_text(value);
                }
                self.line(&format!("{word} = ptrtoint ptr {block} to i64"));
            }
            Kind::Boxed(_) | Kind::List(_) | Kind::Dict(..) | Kind::Bytes => {
                if retain {
                    self.retain(value);
                }
                self.line(&format!("{word} = ptrtoint ptr {value} to i64"));
            }
            // A generator's, closure's or capability's block is owned as any block is, a
            // closure's through what it captures.
            Kind::Maybe(_) | Kind::Gen | Kind::Closure(..) | Kind::Cap => {
                if retain {
                    self.retain_value(value, kind);
                }
                self.line(&format!("{word} = ptrtoint ptr {value} to i64"));
            }
            // A plain struct or enum as a value: a block of its own, with owners of what it holds.
            Kind::Struct(id) | Kind::Enum(id) => {
                let block = self.new_block_of(*id, value)?;
                let fields = self.offset(&block, crate::lists::FIELDS_OFFSET);
                self.retain_inline(kind, &fields);
                self.line(&format!("{word} = ptrtoint ptr {block} to i64"));
            }
            // An optional text is a header no word holds: a dict holds no optional values.
            Kind::MaybeText => {
                return Err(format!("a dict's value is a {kind:?}, which isn't held as a word"));
            }
        }
        Ok(word)
    }

    /// A block of its own holding a plain struct's words, with no owners taken of what they hold.
    fn new_block_of(&mut self, id: u32, key: &str) -> Result<String, String> {
        let words = self.module.layouts.words_held(id);
        let block = self.new_block(id)?;
        for at in 0..words {
            let (from, to, held) = (self.temp(), self.temp(), self.temp());
            self.line(&format!("{from} = getelementptr inbounds i64, ptr {key}, i64 {at}"));
            self.line(&format!("{to} = getelementptr inbounds i8, ptr {block}, i64 {}", 16 + at * 8));
            self.line(&format!("{held} = load i64, ptr {from}"));
            self.line(&format!("store i64 {held}, ptr {to}"));
        }
        Ok(block)
    }

    /// Puts the words of a key a dict holds in its entries into this thread's buffer, for the
    /// runtime's calls that take one there, and gives where the next word goes. Nothing may use the
    /// buffer between this and the call. It's done out of line, with the words passed as they are,
    /// as the calls are off the path a program is usually on: the key's place is never handed out,
    /// so it can live in registers.
    fn key_to_buffer(&mut self, words: usize, key: &str) -> String {
        self.declare("declare ptr @fennec_dict_value_words() nounwind");
        let name = format!("fen_key_to_buffer{words}");
        let (mut params, mut stores, mut args) = (Vec::new(), String::new(), Vec::new());
        for at in 0..words {
            params.push(format!("i64 %w{at}"));
            let _ = write!(
                stores,
                "  %at{at} = getelementptr inbounds i64, ptr %buffer, i64 {at}\n  store i64 %w{at}, ptr %at{at}\n"
            );
            let (from, word) = (self.temp(), self.temp());
            self.line(&format!("{from} = getelementptr inbounds i64, ptr {key}, i64 {at}"));
            self.line(&format!("{word} = load i64, ptr {from}"));
            args.push(format!("i64 {word}"));
        }
        self.module.add_helper(
            &name,
            format!(
                "define internal ptr @{name}({}) noinline #0 {{\n  %buffer = call ptr @fennec_dict_value_words()\n{stores}  %after = getelementptr inbounds i64, ptr %buffer, i64 {words}\n  ret ptr %after\n}}\n\n",
                params.join(", ")
            ),
        );
        let after = self.temp();
        self.line(&format!("{after} = call ptr @{name}({})", args.join(", ")));
        after
    }

    /// A key as the word the runtime takes, an owner handed over if it's a block.
    fn key_word(&mut self, word: Word, key: &str) -> Result<String, String> {
        Ok(match word {
            Word::Plain(id) => {
                let block = self.key_block(id, key)?;
                let held = self.temp();
                self.line(&format!("{held} = ptrtoint ptr {block} to i64"));
                held
            }
            Word::Str => self.dict_word(&Kind::Str, key, true)?,
            Word::Block(_) => {
                let kind = self.word_kind(word).ok_or("a dict key the compiler can't build yet")?;
                self.dict_word(&kind, key, true)?
            }
            _ => key.to_owned(),
        })
    }

    pub(crate) fn make_dict(&mut self, dest: LocalId, pairs: &[(Operand, Operand)]) -> Result<(), String> {
        let Kind::Dict(key, value) = self.kind_of(dest)?.clone() else {
            return Err("it makes a dict the compiler can't build yet".to_owned());
        };
        let dict = self.new_dict(key, value, &pairs.len().to_string());
        let held = self.temp_slot(&dict);
        for (written_key, written_value) in pairs {
            self.dict_store(&held, (key, value), written_key, Some(written_value))?;
        }
        let dict = self.temp();
        self.line(&format!("{dict} = load ptr, ptr {held}"));
        self.assign(dest, &dict)
    }

    pub(crate) fn make_set(&mut self, dest: LocalId, items: &[Operand]) -> Result<(), String> {
        let Kind::Dict(key, value) = self.kind_of(dest)?.clone() else {
            return Err("it makes a set the compiler can't build yet".to_owned());
        };
        let dict = self.new_dict(key, value, &items.len().to_string());
        let held = self.temp_slot(&dict);
        for item in items {
            self.dict_store(&held, (key, value), item, None)?;
        }
        let dict = self.temp();
        self.line(&format!("{dict} = load ptr, ptr {held}"));
        self.assign(dest, &dict)
    }

    /// `set()`: a new set with nothing in it.
    pub(crate) fn empty_set(&mut self, dest: LocalId) -> Result<(), String> {
        let Kind::Dict(key, value) = self.kind_of(dest)?.clone() else {
            return Err("it makes a set the compiler can't build yet".to_owned());
        };
        let dict = self.new_dict(key, value, "0");
        self.assign(dest, &dict)
    }

    /// `set(list)`: a new set of a list's items, the first of equal ones staying.
    pub(crate) fn set_of_list(&mut self, dest: LocalId, list: &str, held: &Kind) -> Result<(), String> {
        let Kind::Dict(key, value) = self.kind_of(dest)?.clone() else {
            return Err("it makes a set the compiler can't build yet".to_owned());
        };
        let length = self.list_length(list);
        let dict = self.new_dict(key, value, &length);
        let slot = self.temp_slot(&dict);
        let (at, end) = self.loop_begin(&length);
        let item = self.item_value(list, held, &at);
        let word = match held {
            Kind::Bool => Some("zext i1"),
            Kind::Float | Kind::F32 => Some("bitcast double"),
            _ => None,
        };
        let item = match word {
            Some(as_word) => {
                let word = self.temp();
                self.line(&format!("{word} = {as_word} {item} to i64"));
                word
            }
            None => item,
        };
        self.dict_store_word(&slot, (key, value), &item, "", (None, None))?;
        self.loop_end(&end);
        let dict = self.temp();
        self.line(&format!("{dict} = load ptr, ptr {slot}"));
        self.assign(dest, &dict)
    }

    /// `dict[key] = value` on the dict at `place`. Changing a key's value in a dict nothing else
    /// holds happens here, and everything else in the runtime.
    pub(crate) fn dict_store(
        &mut self,
        place: &str,
        (key_word, value_word): (Word, Word),
        key: &Operand,
        value: Option<&Operand>,
    ) -> Result<(), String> {
        self.dict_store_at(place, (key_word, value_word), key, value, None)
    }

    /// As [`Self::dict_store`], with where the key's entry is when a lookup just found it.
    pub(crate) fn dict_store_at(
        &mut self,
        place: &str,
        (key_word, value_word): (Word, Word),
        key: &Operand,
        value: Option<&Operand>,
        found: Option<String>,
    ) -> Result<(), String> {
        let key = self.key_value(key, key_word)?;
        let held = match value {
            Some(value) => self.dict_value(value, value_word)?,
            None => String::new(),
        };
        let for_store = found.clone().map(|entry| Found { entry, sure: false });
        self.dict_store_word(place, (key_word, value_word), &key, &held, (for_store, found))
    }

    fn dict_value(&mut self, value: &Operand, value_word: Word) -> Result<String, String> {
        match self.word_kind(value_word) {
            Some(kind) => self.value_for_entry(value, &kind),
            None => Ok(self.operand(value)?.0),
        }
    }

    /// [`Self::dict_store_at`] with a value, given apart where a lookup found the key for the store
    /// itself to use, and where one found it for the runtime, which checks it first.
    pub(crate) fn dict_store_checked(
        &mut self,
        place: &str,
        (key_word, value_word): (Word, Word),
        key: &Operand,
        value: &Operand,
        found: (Option<Found>, Option<String>),
    ) -> Result<(), String> {
        let key = self.key_value(key, key_word)?;
        let held = self.dict_value(value, value_word)?;
        self.dict_store_word(place, (key_word, value_word), &key, &held, found)
    }

    /// A put under a lock that saves what it changes, written where the dict holds the key, with no
    /// call: when `alone`, an `i1`, holds (the dict, and every block on the way to it from the
    /// lock's cell, has one owner), the key's there, and the value holds no block. Its old value
    /// is saved first, as a field's is, so a crash or a failure puts back exactly that word.
    /// Nothing else can reach a block whose only owner is the cell while the lock's held, so
    /// nothing else sees the write before the lock ends. Anything else takes the path a put under
    /// such a lock always took, which marks the dict. Gives back the label to join at, with the
    /// block for that other path started; `None`, writing nothing, when the dict's kinds don't
    /// fit.
    pub(crate) fn put_found_in_place(
        &mut self,
        (place, alone): (&str, &str),
        (key_word, value_word): (Word, Word),
        (key, value, found): (&Operand, &Operand, Option<String>),
        span: Span,
    ) -> Result<Option<String>, String> {
        let Some(value_kind) = self.word_kind(value_word) else { return Ok(None) };
        if !plain_value(value_word)
            || value_word == Word::Nothing
            || value_kind.counted()
            || value_kind.in_memory()
        {
            return Ok(None);
        }
        let (fast, write, old_way, done) =
            (self.label("in_place"), self.label("write"), self.label("old_way"), self.label("put"));
        self.line(&format!("br i1 {alone}, label %{fast}, label %{old_way}"));
        self.start_block(&fast);
        let dict = self.temp();
        self.line(&format!("{dict} = load ptr, ptr {place}"));
        // A lookup's entry is used only when it searched this very block: then nothing between
        // it and here changed the dict. Any other dict, as one a field held before it was set
        // again, is searched here.
        let reused = found.and_then(|entry| Some((self.searched.get(&entry)?.clone(), entry)));
        let entry = if let Some(reused) = reused {
            self.entry_if_searched(&dict, reused, (key, key_word, value_word))?
        } else {
            let key = self.key_value(key, key_word)?;
            self.find(&dict, (key_word, value_word), &key)
        };
        let missing = self.temp();
        self.line(&format!("{missing} = icmp eq ptr {entry}, null"));
        self.line(&format!("br i1 {missing}, label %{old_way}, label %{write}"));
        self.start_block(&write);
        if self.checks_proofs() {
            // The runtime says for itself that the dict has one owner and no mark, and that the
            // entry is one of its live ones.
            self.declare("declare i64 @fennec_proof_put_in_place(ptr, ptr) nounwind");
            let (holds, broken) = (self.temp(), self.temp());
            self.line(&format!("{holds} = call i64 @fennec_proof_put_in_place(ptr {dict}, ptr {entry})"));
            self.line(&format!("{broken} = icmp eq i64 {holds}, 0"));
            self.proof_held(
                &broken,
                "a put in place under a lock has its dict alone and its key there",
                span,
            );
        }
        let value_at = self.temp();
        self.line(&format!(
            "{value_at} = getelementptr inbounds i8, ptr {entry}, i64 {}",
            self.entry_value(key_word)
        ));
        let old = self.temp();
        self.line(&format!("{old} = load i64, ptr {value_at}"));
        let (block, word) = self.word_in(&dict, &value_at);
        self.save_plain(&block, &word, &old);
        let held = self.value_for_entry(value, &value_kind)?;
        self.store_field(&value_kind, &held, &value_at, "");
        self.line(&format!("br label %{done}"));
        self.start_block(&old_way);
        Ok(Some(done))
    }

    /// Where `key` is in `dict`: the entry a lookup found, when the block it searched is `dict`,
    /// and otherwise where a search of `dict` finds it.
    fn entry_if_searched(
        &mut self,
        dict: &str,
        (searched, entry): (String, String),
        (key, key_word, value_word): (&Operand, Word, Word),
    ) -> Result<String, String> {
        let key = self.key_value(key, key_word)?;
        Ok(self
            .found_or_searched(dict, (searched, entry), |emit| emit.find(dict, (key_word, value_word), &key)))
    }

    /// What a lookup found, `entry`, when the block it searched, `searched`, is `dict`, and what
    /// `search` finds in `dict` now otherwise.
    fn found_or_searched(
        &mut self,
        dict: &str,
        (searched, entry): (String, String),
        search: impl FnOnce(&mut Self) -> String,
    ) -> String {
        let (same, look, have) = (self.temp(), self.label("look"), self.label("have"));
        self.line(&format!("{same} = icmp eq ptr {dict}, {searched}"));
        let came = self.current.clone();
        self.line(&format!("br i1 {same}, label %{have}, label %{look}"));
        self.start_block(&look);
        let looked = search(self);
        let looked_from = self.current.clone();
        self.line(&format!("br label %{have}"));
        self.start_block(&have);
        let entry_now = self.temp();
        self.line(&format!("{entry_now} = phi ptr [ {entry}, %{came} ], [ {looked}, %{looked_from} ]"));
        entry_now
    }

    /// Where a store's key is in the dict it's writing, `dict`: what a lookup just before found,
    /// when the block that lookup searched is this one, and what `search` finds otherwise. A
    /// lookup's entry is in the dict it read, and a field can hold another by the time of the
    /// store with nothing written that names the lookup's own local, as after
    /// `known = mine.visits.get(key)` and then `mine = other`: the store then wrote into the dict
    /// `mine` had held, which the caller may still hold, or which is freed.
    fn found_in(
        &mut self,
        dict: &str,
        found: Option<Found>,
        search: impl FnOnce(&mut Self) -> String,
    ) -> String {
        match found {
            Some(Found { entry, sure: true }) => entry,
            Some(Found { entry, sure: false }) => match self.searched.get(&entry).cloned() {
                Some(searched) => self.found_or_searched(dict, (searched, entry), search),
                None => search(self),
            },
            None => search(self),
        }
    }

    /// As [`Self::dict_store_at`], with the key and value already worked out.
    fn dict_store_word(
        &mut self,
        place: &str,
        (key_word, value_word): (Word, Word),
        key: &str,
        held: &str,
        (found, checked): (Option<Found>, Option<String>),
    ) -> Result<(), String> {
        let (key, held) = (key.to_owned(), held.to_owned());
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        if matches!(value_word, Word::InPlace(_)) {
            return self.dict_store_in_entry(place, (key_word, value_word), (&key, &held), found);
        }
        self.declare("declare ptr @fennec_dict_set(ptr, i64, i64) nounwind");
        let dict = self.temp();
        let (quick, change, slow, done) =
            (self.label("quick"), self.label("change"), self.label("slow"), self.label("done"));
        self.line(&format!("{dict} = load ptr, ptr {place}"));
        // A dict nothing else can hold is alone: a build that checks proofs checks that it is.
        let alone = if self.alone_dicts.contains(place) {
            if self.checks_proofs() {
                let (counted, shared) = (self.alone(&dict), self.temp());
                self.line(&format!("{shared} = xor i1 {counted}, true"));
                let span = self.here_span();
                self.proof_held(&shared, "a dict nothing else holds is alone", span);
            }
            "true".to_owned()
        } else {
            self.alone(&dict)
        };
        self.line(&format!("br i1 {alone}, label %{quick}, label %{slow}"));
        self.start_block(&quick);
        // The lookup's entry, when this is the block it searched: alone, so unchanged since.
        let entry = self.found_in(&dict, found, |emit| emit.find(&dict, (key_word, value_word), &key));
        let missing = self.temp();
        self.line(&format!("{missing} = icmp eq ptr {entry}, null"));
        // A short new key held inline, a struct held in the entry, or an int, for values holding no
        // block, goes straight in.
        let words_key = added_here(key_word);
        let absent = if (key_word == Word::Text || words_key) && plain_value(value_word) {
            self.label("absent")
        } else {
            slow.clone()
        };
        self.line(&format!("br i1 {missing}, label %{absent}, label %{change}"));
        if absent != slow && words_key {
            self.start_block(&absent);
            let (add, key_type) = self.add_key_helper((key_word, value_word), true);
            let hash = self.hash(key_word, &key);
            let word = self.dict_word(&value_kind, &held, false)?;
            let added = self.temp();
            self.line(&format!(
                "{added} = call i1 @{add}(ptr {dict}, i64 {hash}, {key_type} {key}, i64 {word})"
            ));
            self.line(&format!("br i1 {added}, label %{done}, label %{slow}"));
        } else if absent != slow {
            self.start_block(&absent);
            let add = self.add_short_key_helper(KeyBytes::Header, None);
            let (bytes, length) = (self.header_bytes(&key), self.header_byte_length(&key));
            let word = self.dict_word(&value_kind, &held, false)?;
            let added = self.temp();
            self.line(&format!(
                "{added} = call i1 @{add}(ptr {dict}, ptr {bytes}, i64 {length}, i64 {word})"
            ));
            self.line(&format!("br i1 {added}, label %{done}, label %{slow}"));
        }
        self.start_block(&change);
        let value_at = self.temp();
        self.line(&format!(
            "{value_at} = getelementptr inbounds i8, ptr {entry}, i64 {}",
            self.entry_value(key_word)
        ));
        if value_kind.in_memory() {
            // The value's block, when the dict is its only owner, takes the new value where it is:
            // what the new value holds gains an owner, what the old one held loses one, and no
            // block is made. Otherwise the value goes in a block of its own.
            let old = self.temp();
            self.line(&format!("{old} = load ptr, ptr {value_at}"));
            let alone = self.alone(&old);
            let (reuse, fresh) = (self.label("value_in_place"), self.label("value_block"));
            self.line(&format!("br i1 {alone}, label %{reuse}, label %{fresh}"));
            self.start_block(&reuse);
            let fields = self.offset(&old, crate::lists::FIELDS_OFFSET);
            self.retain_inline(&value_kind, &held);
            self.release_inline(&value_kind, &fields);
            self.store_field(&value_kind, &held, &fields, "");
            self.line(&format!("br label %{done}"));
            self.start_block(&fresh);
            let word = self.dict_word(&value_kind, &held, true)?;
            let block = self.temp();
            self.line(&format!("{block} = inttoptr i64 {word} to ptr"));
            self.line(&format!("store ptr {block}, ptr {value_at}"));
            self.release_block(&old, &value_kind);
        } else if value_kind.counted() {
            let held = if value_kind == Kind::TextBlock {
                self.owned_text_block(&held)
            } else {
                self.retain_value(&held, &value_kind);
                held.clone()
            };
            let old = self.temp();
            self.line(&format!("{old} = load ptr, ptr {value_at}"));
            self.line(&format!("store ptr {held}, ptr {value_at}"));
            self.release_block(&old, &value_kind);
        } else if value_kind != Kind::Unit {
            self.store_field(&value_kind, &held, &value_at, "");
        }
        self.line(&format!("br label %{done}"));
        self.start_block(&slow);
        let value_held = self.dict_word(&value_kind, &held, true)?;
        let changed = self.temp();
        if key_word == Word::Text {
            // The key's header goes in as its words, with an owner of its block if it has one.
            self.retain_text(&key);
            let [a, b, c] = [0, 1, 2].map(|at| self.header_word(&key, at));
            self.declare("declare ptr @fennec_dict_set_header(ptr, i64, i64, i64, i64) nounwind");
            self.line(&format!(
                "{changed} = call ptr @fennec_dict_set_header(ptr {dict}, i64 {a}, i64 {b}, i64 {c}, i64 {value_held})"
            ));
        } else if self.key_in_entry(key_word).is_some() {
            // With where a lookup found the key, which the runtime checks, for a dict a lock
            // changes in place.
            self.key_to_buffer(self.words_in_entry(key_word), &key);
            let entry = checked.unwrap_or_else(|| "null".to_owned());
            self.declare("declare ptr @fennec_dict_set_key(ptr, ptr, i64) nounwind");
            self.line(&format!(
                "{changed} = call ptr @fennec_dict_set_key(ptr {dict}, ptr {entry}, i64 {value_held})"
            ));
        } else if let Some(entry) = checked {
            // Where the lookup found the key, for a dict a lock changes in place to write the
            // value there without a second search: the runtime checks it's still that key's entry.
            // Any other dict goes to `set` as before.
            let key_held = self.key_word(key_word, &key)?;
            let marked = self.marked_alone(&dict);
            let (in_place, other, joined) = (self.label("in_place"), self.label("other"), self.label("set"));
            self.line(&format!("br i1 {marked}, label %{in_place}, label %{other}"));
            self.start_block(&in_place);
            let (written, set) = (self.temp(), self.temp());
            self.declare("declare ptr @fennec_dict_set_found(ptr, ptr, i64, i64) nounwind");
            self.line(&format!(
                "{written} = call ptr @fennec_dict_set_found(ptr {dict}, ptr {entry}, i64 {key_held}, i64 {value_held})"
            ));
            self.line(&format!("br label %{joined}"));
            self.start_block(&other);
            self.line(&format!(
                "{set} = call ptr @fennec_dict_set(ptr {dict}, i64 {key_held}, i64 {value_held})"
            ));
            self.line(&format!("br label %{joined}"));
            self.start_block(&joined);
            self.line(&format!("{changed} = phi ptr [ {written}, %{in_place} ], [ {set}, %{other} ]"));
        } else {
            let key_held = self.key_word(key_word, &key)?;
            self.line(&format!(
                "{changed} = call ptr @fennec_dict_set(ptr {dict}, i64 {key_held}, i64 {value_held})"
            ));
        }
        self.line(&format!("store ptr {changed}, ptr {place}"));
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        Ok(())
    }

    /// `dict[key] = value` for a dict that holds its values in the entry, with the key and where
    /// the value's words are already worked out. In a dict nothing else holds, a key that's there
    /// has the new value written over the old one where it is: what the new one holds gains an
    /// owner, what the old one held loses one, and nothing's made. An int or struct key that isn't
    /// there is added where it goes, when there's room. Anything else is the runtime's: the value's
    /// words go in its buffer, with an owner of each block they hold.
    fn dict_store_in_entry(
        &mut self,
        place: &str,
        (key_word, value_word): (Word, Word),
        (key, held): (&str, &str),
        found: Option<Found>,
    ) -> Result<(), String> {
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        let dict = self.temp();
        let (quick, change, slow, done) =
            (self.label("quick"), self.label("change"), self.label("slow"), self.label("done"));
        self.line(&format!("{dict} = load ptr, ptr {place}"));
        let alone = if self.alone_dicts.contains(place) {
            if self.checks_proofs() {
                let (counted, shared) = (self.alone(&dict), self.temp());
                self.line(&format!("{shared} = xor i1 {counted}, true"));
                let span = self.here_span();
                self.proof_held(&shared, "a dict nothing else holds is alone", span);
            }
            "true".to_owned()
        } else {
            self.alone(&dict)
        };
        self.line(&format!("br i1 {alone}, label %{quick}, label %{slow}"));
        self.start_block(&quick);
        let entry = self.found_in(&dict, found, |emit| emit.find(&dict, (key_word, value_word), key));
        let missing = self.temp();
        self.line(&format!("{missing} = icmp eq ptr {entry}, null"));
        let absent = if added_here(key_word) { self.label("absent") } else { slow.clone() };
        self.line(&format!("br i1 {missing}, label %{absent}, label %{change}"));
        if absent != slow {
            // An int or a struct key that isn't there goes straight in when the dict has room: the
            // slot and the entry's hash and key are written as the runtime writes them, then the
            // value's words, with an owner of each block they hold. Growing, and a key too far from
            // its slot, are the runtime's, given the same key.
            self.start_block(&absent);
            let (add, key_type) = self.add_key_helper((key_word, value_word), false);
            let hash = self.hash(key_word, key);
            let (value_to, placed, write) = (self.temp(), self.temp(), self.label("write_new"));
            self.line(&format!("{value_to} = call ptr @{add}(ptr {dict}, i64 {hash}, {key_type} {key})"));
            self.line(&format!("{placed} = icmp ne ptr {value_to}, null"));
            self.line(&format!("br i1 {placed}, label %{write}, label %{slow}"));
            self.start_block(&write);
            self.retain_in_entry(&value_kind, held);
            self.store_field(&value_kind, held, &value_to, "");
            self.line(&format!("br label %{done}"));
        }
        self.start_block(&change);
        let value_at = self.temp();
        self.line(&format!(
            "{value_at} = getelementptr inbounds i8, ptr {entry}, i64 {}",
            self.entry_value(key_word)
        ));
        self.retain_in_entry(&value_kind, held);
        self.release_in_entry(&value_kind, &value_at);
        self.store_field(&value_kind, held, &value_at, "");
        self.line(&format!("br label %{done}"));
        self.start_block(&slow);
        // Nothing runs between the value's words going into the buffer and the call that takes
        // them out: the key is worked out first, which may make a block for it, and the value's
        // blocks are given their owners where the value is, before it's copied.
        let changed = self.temp();
        if key_word == Word::Text {
            // The key's header goes in as its words, with an owner of its block if it has one.
            self.retain_text(key);
            let [a, b, c] = [0, 1, 2].map(|at| self.header_word(key, at));
            self.declare("declare ptr @fennec_dict_set_words_header(ptr, i64, i64, i64) nounwind");
            self.retain_in_entry(&value_kind, held);
            let buffer = self.value_buffer();
            self.store_field(&value_kind, held, &buffer, "");
            self.line(&format!(
                "{changed} = call ptr @fennec_dict_set_words_header(ptr {dict}, i64 {a}, i64 {b}, i64 {c})"
            ));
        } else if self.key_in_entry(key_word).is_some() {
            self.declare("declare ptr @fennec_dict_set_words_key(ptr) nounwind");
            self.retain_in_entry(&value_kind, held);
            let after = self.key_to_buffer(self.words_in_entry(key_word), key);
            self.store_field(&value_kind, held, &after, "");
            self.line(&format!("{changed} = call ptr @fennec_dict_set_words_key(ptr {dict})"));
        } else {
            let key_held = self.key_word(key_word, key)?;
            self.declare("declare ptr @fennec_dict_set_words(ptr, i64) nounwind");
            self.retain_in_entry(&value_kind, held);
            let buffer = self.value_buffer();
            self.store_field(&value_kind, held, &buffer, "");
            self.line(&format!("{changed} = call ptr @fennec_dict_set_words(ptr {dict}, i64 {key_held})"));
        }
        self.line(&format!("store ptr {changed}, ptr {place}"));
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        Ok(())
    }

    /// Takes an owner of each block a value going into a dict's entry holds: a struct's, where it
    /// is, or a string header's.
    fn retain_in_entry(&mut self, kind: &Kind, held: &str) {
        if kind.in_memory() {
            self.retain_inline(kind, held);
        } else {
            self.retain_value(held, kind);
        }
    }

    /// Lets go of each block the value in a dict's entry at `at` holds, as `retain_in_entry` took.
    fn release_in_entry(&mut self, kind: &Kind, at: &str) {
        if kind.in_memory() {
            self.release_inline(kind, at);
        } else {
            let old = self.load_field(kind, at, "");
            self.release_kind(&old, kind);
        }
    }

    /// Where this thread's buffer is for a value held in a dict's entry, on its way into the dict
    /// or out of it: the runtime reads only its own memory, so the value's words go through here.
    fn value_buffer(&mut self) -> String {
        self.declare("declare ptr @fennec_dict_value_words() nounwind");
        let buffer = self.temp();
        self.line(&format!("{buffer} = call ptr @fennec_dict_value_words()"));
        buffer
    }

    /// `dict[key]`, failing if it's not there.
    pub(crate) fn dict_read(
        &mut self,
        dest: LocalId,
        dict: &str,
        (key_word, value_word): (Word, Word),
        key: &Operand,
        span: Span,
    ) -> Result<(), String> {
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        // A value taken out to change and put back comes from a dict that's alone, so the change
        // can't show through another copy of it.
        let taken = self.known.is_taken(dest).then(|| self.known.item_home(dest).cloned()).flatten();
        let taken_from = taken.as_ref().map(|(root, _)| *root);
        let taking = taken_from.is_some();
        let alone;
        // Where a lock's log is asked first, a dict the log marked stays where it is.
        let in_entry = matches!(value_word, Word::InPlace(_));
        let asks = taking && self.asks_the_log();
        let dict = match taken {
            Some((root, path)) => {
                self.save_for_take(root, &path)?;
                let place = self.place_of(root, &path)?;
                alone =
                    if asks { self.changeable_at(&place) } else { self.alone_at(&place, "fennec_unshare") };
                alone.as_str()
            }
            None => dict,
        };
        let key = self.key_value(key, key_word)?;
        let entry = self.find(dict, (key_word, value_word), &key);
        let missing = self.temp();
        let (absent, found) = (self.label("absent"), self.label("found"));
        self.line(&format!("{missing} = icmp eq ptr {entry}, null"));
        self.line(&format!("br i1 {missing}, label %{absent}, label %{found}, !prof !0"));
        self.start_block(&absent);
        let (from, to) = self.place_in_source(span);
        if key_word == Word::Text {
            self.declare("declare void @fennec_dict_missing_header(ptr, i64, i64, i64, i8, i64, i64) #1");
            let [a, b, c] = [0, 1, 2].map(|at| self.header_word(&key, at));
            self.line(&format!(
                "call void @fennec_dict_missing_header(ptr {dict}, i64 {a}, i64 {b}, i64 {c}, i8 0, i64 {from}, i64 {to})"
            ));
        } else if self.key_in_entry(key_word).is_some() {
            self.key_to_buffer(self.words_in_entry(key_word), &key);
            self.declare("declare void @fennec_dict_missing_key(ptr, i64, i64) #1");
            self.line(&format!("call void @fennec_dict_missing_key(ptr {dict}, i64 {from}, i64 {to})"));
        } else {
            self.declare("declare void @fennec_dict_missing(ptr, i64, i8, i64, i64) #1");
            let shown = self.key_word(key_word, &key)?;
            self.line(&format!(
                "call void @fennec_dict_missing(ptr {dict}, i64 {shown}, i8 0, i64 {from}, i64 {to})"
            ));
        }
        let failed = self.failed_exit();
        self.line(&failed);
        self.start_block(&found);
        let value_at = self.temp();
        self.line(&format!(
            "{value_at} = getelementptr inbounds i8, ptr {entry}, i64 {}",
            self.entry_value(key_word)
        ));
        // A struct held in a block of its own, taken out: the block is made alone too, since a
        // copy of the dict shares it, and what it holds is changed through it. One held in the
        // entry is taken where it is, in a dict that's alone, or that the log marked and is told
        // of this entry as it was. So is a number or a bool, a word that holds no block.
        let plain = !value_kind.counted() && !value_kind.in_memory();
        if asks && (in_entry || plain) {
            self.save_entry_if_marked(dict, &entry);
        }
        let value_at = if taking && value_kind.in_memory() && !in_entry {
            let block = if asks {
                self.value_to_change(dict, &value_at)
            } else {
                self.alone_at(&value_at, "fennec_unshare")
            };
            self.offset(&block, crate::lists::FIELDS_OFFSET)
        } else {
            // A list, a dict or a string taken out of a dict the log marked is saved as it was:
            // what changes it then asks the log, or copies it, and the word it goes back to is
            // put back by a crash or a failure.
            if asks && value_kind.counted() {
                self.save_value_if_marked(dict, &value_at);
            }
            self.value_place(value_word, &value_kind, &value_at)
        };
        // What goes back is the local the value's changed in, which `mut bag = bags[key]` copies
        // it to straight away.
        let holder = self.holder_of(dest);
        if let Some(from) = taken_from
            && self.left_out_at(self.at, holder)
        {
            self.note_taken_out(holder, from, (&value_at, &value_kind, ""));
        }
        self.read_into(dest, &value_kind, &value_at, "")
    }

    /// The local a value taken into `taken` is changed in and put back from: the `mut` local it
    /// was copied out for, when there is one, and `taken` itself otherwise.
    pub(crate) fn holder_of(&self, taken: LocalId) -> LocalId {
        (0..self.function.locals.len())
            .map(LocalId)
            .find(|held| self.known.put_back_read(*held) == Some(taken))
            .unwrap_or(taken)
    }

    /// Notes that `value` is out of the dict, list or field in `from` it was taken from, where it
    /// goes back to and as what, for a crash that leaves the function before it's put back to put
    /// it back: what it came out of still holds what was there when it was taken, which may have
    /// been changed, moved or let go of since. Nothing can touch a dict or a list while a value's
    /// out of it, so the address holds.
    pub(crate) fn note_taken_out(
        &mut self,
        value: LocalId,
        from: LocalId,
        (home, kind, access): (&str, &Kind, &'static str),
    ) {
        if !self.lets_go_after_crash() || !self.holds_a_block(kind) {
            return;
        }
        self.place_homes.insert(value.0, (home.to_owned(), kind.clone(), access));
        self.taken_from.insert(value.0, from);
        self.note_place_out(value, home);
    }

    /// Whether a value of this kind holds a block anywhere. One that doesn't, a struct of numbers,
    /// has nothing a crash could leak or leave dangling by finding it out: what it came out of
    /// still holds words that are good, only older, and nothing reads them but a lock's rollback,
    /// which puts back the ones from before the lock.
    pub(crate) fn holds_a_block(&self, kind: &Kind) -> bool {
        kind.counted()
            || matches!(kind, Kind::Struct(id) | Kind::Enum(id) if self.module.layouts.holds_counted(*id))
    }

    /// A value that was out is back where it came from, or inside what goes back in its turn, so
    /// a crash from here on has nothing of it to put back.
    pub(crate) fn taken_is_back(&mut self, value: &Operand) {
        if let Operand::Local(local) = value
            && let Some(slot) = self.places_out.get(&local.0).cloned()
        {
            self.line(&format!("store ptr null, ptr {slot}"));
        }
    }

    /// Whether anything between a take at `at` and the store that puts `taken` back could fail,
    /// so the function could be left with it out. A take whose value is changed and put straight
    /// back, as `counts[key].seen += 1` is, can't be, and keeps no note of where it goes.
    pub(crate) fn left_out_at(&self, at: (usize, usize), taken: LocalId) -> bool {
        let Some(block) = self.function.blocks.get(at.0) else { return true };
        for inst in block.insts.iter().skip(at.1 + 1) {
            match &inst.kind {
                InstKind::SetIndex { value: Operand::Local(back), .. } if *back == taken => return false,
                InstKind::SetField { value: value @ Operand::Local(back), .. }
                    if *back == taken && self.known.goes_back_to_a_field(value) =>
                {
                    return false;
                }
                InstKind::SetField { .. } | InstKind::GetField { .. } | InstKind::Copy { .. } => {}
                InstKind::Builtin { name, args, .. }
                    if !crate::analysis::builtin_fails(self.function, name, args) => {}
                _ => return true,
            }
        }
        true
    }

    /// The locals a crash could find a value out of, and those values: each whole value or field
    /// of one that holds a block, taken out of a dict, a list, an array, a `Table` or a struct with
    /// something between that and its going back that could fail.
    pub(crate) fn values_left_out(&self) -> Vec<usize> {
        let mut found = Vec::new();
        for (at, block) in self.function.blocks.iter().enumerate() {
            for (index, inst) in block.insts.iter().enumerate() {
                let (dest, root, path) = match &inst.kind {
                    InstKind::GetIndex { dest, .. } if self.known.is_taken(*dest) => {
                        let Some((root, path)) = self.known.item_home(*dest) else { continue };
                        (self.holder_of(*dest), *root, path)
                    }
                    // `for ref item in table` takes each item out of its slot.
                    InstKind::Builtin { dest: Some(dest), .. } if self.known.slot_home(*dest).is_some() => {
                        let Some((root, path)) = self.known.slot_home(*dest) else { continue };
                        (self.holder_of(*dest), *root, path)
                    }
                    InstKind::GetField { dest, object, .. } => {
                        if let Some((root, path, _)) = self.known.path_home(*dest) {
                            (*dest, *root, path)
                        } else {
                            // A field of a local, taken out where no place is noted for it, as one
                            // that may hold nothing is for a call.
                            let Operand::Local(root) = object else { continue };
                            if self.known.is_taken(*dest)
                                && self.known.place_taken(self.function, *dest).is_none()
                                && !self.known.is_place_part(*dest)
                                && self.kind_of(*dest).is_ok_and(|kind| self.holds_a_block(kind))
                                && self.left_out_at((at, index), *dest)
                            {
                                found.extend([root.0, dest.0]);
                            }
                            continue;
                        }
                    }
                    _ => continue,
                };
                let held_in = self.place_kind(root, path);
                let holds = self.kind_of(dest).is_ok_and(|kind| self.holds_a_block(kind));
                let in_items = held_in.is_ok_and(|kind| {
                    matches!(kind, Kind::Dict(..) | Kind::List(_))
                        || self.array_shape(&kind).is_some()
                        || self.is_id_map(&kind)
                });
                if in_items && holds && self.left_out_at((at, index), dest) {
                    found.extend([root.0, dest.0]);
                }
            }
        }
        found
    }

    /// A value taken out of a dict to change, going back under the key it came from: the dict
    /// is alone and still has the key, as nothing has touched it since, so the value goes back
    /// into its entry with nothing let go of. The entry's searched for again, and a key that
    /// isn't there stops the program rather than being added.
    pub(crate) fn dict_put_back(
        &mut self,
        place: &str,
        (key_word, value_word): (Word, Word),
        key: &Operand,
        value: &Operand,
        span: Span,
    ) -> Result<(), String> {
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        let key = self.key_value(key, key_word)?;
        let held = self.value_for_entry(value, &value_kind)?;
        let dict = self.temp();
        self.line(&format!("{dict} = load ptr, ptr {place}"));
        let entry = self.find(&dict, (key_word, value_word), &key);
        let missing = self.temp();
        let (gone, found) = (self.label("gone"), self.label("home"));
        self.line(&format!("{missing} = icmp eq ptr {entry}, null"));
        self.line(&format!("br i1 {missing}, label %{gone}, label %{found}, !prof !0"));
        self.start_block(&gone);
        self.stop("a value taken out of a dict to change went back to a key that isn't there", span);
        self.start_block(&found);
        let value_at = self.temp();
        self.line(&format!(
            "{value_at} = getelementptr inbounds i8, ptr {entry}, i64 {}",
            self.entry_value(key_word)
        ));
        if value_kind.in_memory() {
            let at = self.value_place(value_word, &value_kind, &value_at);
            self.proof_goes_back(value, &at);
            self.store_field(&value_kind, &held, &at, "");
        } else if matches!(value_word, Word::InPlace(_)) {
            // A string's header held in the entry goes back as its words.
            self.proof_goes_back(value, &value_at);
            self.store_field(&value_kind, &held, &value_at, "");
        } else if value_kind.counted() {
            self.proof_goes_back(value, &value_at);
            self.line(&format!("store ptr {held}, ptr {value_at}"));
        } else if value_kind != Kind::Unit {
            self.store_field(&value_kind, &held, &value_at, "");
        }
        self.taken_is_back(value);
        Ok(())
    }

    /// `root.dict[key].field` or `dict[key].field`, taken out to change and put back: the dict
    /// and the value's block are each made alone first, so the field's one owner is the value it
    /// goes back to. The key was read just before, so it's there; a build checks it anyway.
    pub(crate) fn take_from_dict_value(
        &mut self,
        dest: LocalId,
        (root, path, key): (LocalId, &[String], &Operand),
        field: &str,
        span: Span,
    ) -> Result<(), String> {
        self.save_for_take(root, path)?;
        let place = self.place_of(root, path)?;
        let Kind::Dict(key_word, value_word) = self.place_kind(root, path)? else {
            return Err("a field of something else's value".to_owned());
        };
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        if !matches!(value_kind, Kind::Boxed(_) | Kind::Struct(_)) {
            return Err(format!(
                "it takes a field of a {value_kind} value, which the compiler can't build yet"
            ));
        }
        // Where a lock's log is asked first, a dict the log marked stays where it is.
        let in_entry = matches!(value_word, Word::InPlace(_));
        let asks = self.asks_the_log();
        let dict = if asks { self.changeable_at(&place) } else { self.alone_at(&place, "fennec_unshare") };
        let key = self.key_value(key, key_word)?;
        let entry = self.find(&dict, (key_word, value_word), &key);
        let missing = self.temp();
        let (gone, found) = (self.label("gone"), self.label("field"));
        self.line(&format!("{missing} = icmp eq ptr {entry}, null"));
        self.line(&format!("br i1 {missing}, label %{gone}, label %{found}, !prof !0"));
        self.start_block(&gone);
        self.stop(
            "a field taken out of a dict's value to change was looked for under a key that isn't there",
            span,
        );
        self.start_block(&found);
        let value_at = self.temp();
        self.line(&format!(
            "{value_at} = getelementptr inbounds i8, ptr {entry}, i64 {}",
            self.entry_value(key_word)
        ));
        // A value held in the entry has its fields right there, in a dict that's alone, or that
        // the log marked and is told of this entry as it was. Any other is a block of its own: a
        // struct's held in place in one.
        let fields = if in_entry {
            if asks {
                self.save_entry_if_marked(&dict, &entry);
            }
            value_at
        } else {
            let block = if asks {
                self.value_to_change(&dict, &value_at)
            } else {
                self.alone_at(&value_at, "fennec_unshare")
            };
            self.offset(&block, crate::lists::FIELDS_OFFSET)
        };
        let (offset, inner) = self.field(&value_kind, field)?;
        let at = self.offset(&fields, offset);
        if self.left_out_at(self.at, dest) {
            self.note_taken_out(dest, root, (&at, &inner, ""));
        }
        let value = self.load_field(&inner, &at, "");
        self.assign(dest, &value)
    }

    /// A dict value's block, at `value_at` in `dict`, ready for a field of it to change, in a
    /// function that asks a lock's log first. In a dict the log marked, the value is saved before
    /// anything changes it: the log marks it too, its fields saved, or takes an owner of it, so the
    /// change copies it. Either way a crash or a failure puts back what was there, and the dict
    /// itself is never copied for the one value.
    fn value_to_change(&mut self, dict: &str, value_at: &str) -> String {
        self.save_value_if_marked(dict, value_at);
        self.changeable_at(value_at)
    }

    /// Saves the value a dict holds in the entry at `entry`, as it is, if a lock's log marked the
    /// dict, before it's changed where it is: the log keeps its words, with an owner of each block
    /// in them, and puts them back after a crash or a failure. The dict itself is never copied for
    /// the one value. Telling the log of an entry twice in one lock saves it once.
    fn save_entry_if_marked(&mut self, dict: &str, entry: &str) {
        self.declare("declare void @fennec_lock_save_entry(ptr, ptr) nounwind");
        let marked = self.marked_alone(dict);
        let (save, ready) = (self.label("marked"), self.label("entry"));
        self.line(&format!("br i1 {marked}, label %{save}, label %{ready}, !prof !0"));
        self.start_block(&save);
        self.line(&format!("call void @fennec_lock_save_entry(ptr {dict}, ptr {entry})"));
        self.line(&format!("br label %{ready}"));
        self.start_block(&ready);
    }

    /// Saves the block a dict holds at `value_at`, as it is, if a lock's log marked the dict: the
    /// log's told nothing of a marked dict's values until one's about to change.
    fn save_value_if_marked(&mut self, dict: &str, value_at: &str) {
        self.declare("declare void @fennec_lock_save_ref(i64, i64, i64) nounwind");
        let marked = self.marked_alone(dict);
        let (save, ready) = (self.label("marked"), self.label("value"));
        self.line(&format!("br i1 {marked}, label %{save}, label %{ready}, !prof !0"));
        self.start_block(&save);
        let (from, index) = self.word_in(dict, value_at);
        let old = self.temp();
        self.line(&format!("{old} = load i64, ptr {value_at}"));
        self.line(&format!("call void @fennec_lock_save_ref(i64 {from}, i64 {index}, i64 {old})"));
        self.line(&format!("br label %{ready}"));
        self.start_block(&ready);
    }

    /// Where a value is, from where a dict keeps it: right there, for one word or a value held in
    /// the entry, and otherwise in the block a plain struct or enum has to itself.
    fn value_place(&mut self, word: Word, kind: &Kind, at: &str) -> String {
        if matches!(word, Word::InPlace(_)) || !kind.in_memory() {
            return at.to_owned();
        }
        let block = self.temp();
        self.line(&format!("{block} = load ptr, ptr {at}"));
        self.offset(&block, crate::lists::FIELDS_OFFSET)
    }

    /// Notes where a lookup found a key's entry, or null, for a store to the same key right
    /// after, and the dict it searched, `searched`.
    fn remember_entry(&mut self, (dict, key): &(Operand, Operand), searched: &str, entry: &str) {
        if let Operand::Local(dict) = dict {
            self.found_entries.push((*dict, key.clone(), entry.to_owned()));
            self.searched.insert(entry.to_owned(), searched.to_owned());
        }
    }

    /// `dict.get(key)`: the value as an optional, `None` when the key isn't there.
    fn dict_get_optional(&mut self, dest: LocalId, dict: &Operand, key: &Operand) -> Result<(), String> {
        let looked_up = (dict.clone(), key.clone());
        let (dict, kind) = self.operand(dict)?;
        let Kind::Dict(key_word, value_word) = kind else {
            return Err("`dict.get` on something else".to_owned());
        };
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        let optional = self.kind_of(dest)?.clone();
        if matches!(optional, Kind::Maybe(_) | Kind::MaybeText) {
            let key = self.key_value(key, key_word)?;
            let entry = self.find(&dict, (key_word, value_word), &key);
            self.remember_entry(&looked_up, &dict, &entry);
            let missing = self.temp();
            let (absent, found, done) = (self.label("absent"), self.label("found"), self.label("done"));
            self.line(&format!("{missing} = icmp eq ptr {entry}, null"));
            self.line(&format!("br i1 {missing}, label %{absent}, label %{found}"));
            self.start_block(&absent);
            self.copy(dest, &Operand::None)?;
            self.line(&format!("br label %{done}"));
            self.start_block(&found);
            let value_at = self.temp();
            self.line(&format!(
                "{value_at} = getelementptr inbounds i8, ptr {entry}, i64 {}",
                self.entry_value(key_word)
            ));
            let value_at = self.value_place(value_word, &value_kind, &value_at);
            self.read_into(dest, &value_kind, &value_at, "")?;
            self.line(&format!("br label %{done}"));
            self.start_block(&done);
            return Ok(());
        }
        if !matches!(optional, Kind::Enum(_)) {
            return Err(format!("`dict.get` gives a {optional}, which the compiler can't build yet"));
        }
        let key = self.key_value(key, key_word)?;
        let entry = self.find(&dict, (key_word, value_word), &key);
        self.remember_entry(&looked_up, &dict, &entry);
        let missing = self.temp();
        let (absent, found, done) = (self.label("absent"), self.label("found"), self.label("done"));
        self.line(&format!("{missing} = icmp eq ptr {entry}, null"));
        self.line(&format!("br i1 {missing}, label %{absent}, label %{found}"));
        self.start_block(&absent);
        self.copy(dest, &Operand::None)?;
        self.line(&format!("br label %{done}"));
        self.start_block(&found);
        let value_at = self.temp();
        self.line(&format!(
            "{value_at} = getelementptr inbounds i8, ptr {entry}, i64 {}",
            self.entry_value(key_word)
        ));
        self.some_from_entry(dest, (value_word, &value_kind), &value_at)?;
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        Ok(())
    }

    /// `Some` of the value at `value_at` in a dict's entry, where a local holds an optional as an enum.
    fn some_from_entry(
        &mut self,
        dest: LocalId,
        (value_word, value_kind): (Word, &Kind),
        value_at: &str,
    ) -> Result<(), String> {
        let optional = self.kind_of(dest)?.clone();
        let (number, fields) = self.case_of(&optional, "Some")?;
        let (_, offset, _) = fields.first().cloned().ok_or("an optional with nothing in it")?;
        self.release_held(dest)?;
        let (slot, memory) = (self.slot(dest), optional.memory(self.module.layouts));
        self.line(&format!("store {memory} zeroinitializer, ptr {slot}"));
        self.line(&format!("store i64 {number}, ptr {slot}"));
        let at = self.offset(&slot, offset);
        let place = self.value_place(value_word, value_kind, value_at);
        if let Some((word, value)) = self.word_for_optional(value_kind, &optional, &place, "")? {
            self.retain_value(&value, &word);
            self.store_field(&word, &value, &at, "");
            return Ok(());
        }
        // A struct of its own block is read where the block holds it, not from the entry, which
        // holds the block's address.
        let value = self.dict_part(value_word, value_kind, value_at);
        let (value_kind, value, owned) = self.as_header(value_kind, &value);
        if value_kind.counted() && !owned {
            self.retain_value(&value, &value_kind);
        }
        self.store_field(&value_kind, &value, &at, "");
        if value_kind.in_memory() {
            self.retain_inline(&value_kind, &at);
        }
        Ok(())
    }

    /// Where a key that's a slice of a string is: the string's address, and the slice's start and
    /// end in characters.
    pub(crate) fn slice_place(
        &mut self,
        (text, start, end): &crate::analysis::SliceKey,
    ) -> Result<[String; 3], String> {
        let (text, _) = self.operand(text)?;
        let mut at = |part: &Option<Operand>| -> Result<String, String> {
            Ok(match part {
                Some(part) => self.operand(part)?.0,
                None => i64::MIN.to_string(),
            })
        };
        Ok([text, at(start)?, at(end)?])
    }

    /// Defines `@fen_add_short_<from>(dict, bytes, length, value)`, which adds a key of 23 bytes
    /// or fewer to a dict that nothing else holds and that hasn't got it, when the dict has room:
    /// as an inline header, with its value word, which holds no block or is a block the dict now
    /// owns. It writes the slot and the entry's five words as the runtime's `set_words` does in an
    /// empty slot. Gives back whether it did, the runtime doing anything else: a dict to grow, one
    /// hashed the strong way, or a key too far from its slot. Its words and hash come from
    /// [`short_key`], as a lookup's do. `from` says where the bytes are.
    ///
    /// With `in_entry`, the width of a dict's entries that hold their values in them, it's
    /// `@fen_add_short_<from>_e<width>(dict, bytes, length)` instead: it writes the slot and the
    /// entry's hash and key, and gives back where the value goes, for the caller to write, or null
    /// when it adds nothing.
    fn add_short_key_helper(&mut self, from: KeyBytes, in_entry: Option<usize>) -> String {
        self.string_slice_helpers();
        let header = header_bytes();
        let key = short_key(from);
        let (name, signature, width, written, added, refused) = match in_entry {
            None => {
                let name = format!("fen_add_short_{}", from.name());
                let signature =
                    format!("define internal i1 @{name}(ptr %d, ptr %bytes, i64 %length, i64 %value) #0 {{");
                let written = "  %value_to = getelementptr inbounds i64, ptr %added, i64 4\n  store i64 %value, ptr %value_to\n";
                (name, signature, HEADER_ENTRY_WORDS, written, "  ret i1 true", "  ret i1 false")
            }
            Some(width) => {
                let name = format!("fen_add_short_{}_e{width}", from.name());
                let signature = format!("define internal ptr @{name}(ptr %d, ptr %bytes, i64 %length) #0 {{");
                (
                    name,
                    signature,
                    width,
                    "",
                    "  %value_to = getelementptr inbounds i64, ptr %added, i64 4\n  ret ptr %value_to",
                    "  ret ptr null",
                )
            }
        };
        self.module.add_helper(
            &name,
            format!(
                "{signature}
entry:
  %short = icmp ule i64 %length, 23
  br i1 %short, label %hashed, label %no
hashed:
  %how_at = getelementptr inbounds i8, ptr %d, i64 {HOW_HASHED}
  %how = load i64, ptr %how_at
  %is_fast = icmp eq i64 %how, 0
  br i1 %is_fast, label %room, label %no
room:
  %used_at = getelementptr inbounds i8, ptr %d, i64 {USED}
  %used = load i64, ptr %used_at
  %mask_at = getelementptr inbounds i8, ptr %d, i64 {MASK}
  %mask = load i64, ptr %mask_at
  %count = add i64 %mask, 1
  %quarter = lshr i64 %count, 2
  %holds = add nuw i64 %quarter, 2
  %fits = icmp ult i64 %used, %holds
  br i1 %fits, label %add, label %no
add:
{key}  %slots = getelementptr inbounds i8, ptr %d, i64 {header}
  %first = and i64 %hash, %mask
  br label %probe
probe:
  %at = phi i64 [ %first, %add ], [ %after, %taken ]
  %slot = getelementptr inbounds i32, ptr %slots, i64 %at
  %held = load i32, ptr %slot
  %empty = icmp eq i32 %held, 0
  br i1 %empty, label %place, label %taken
taken:
  %stepped = add i64 %at, 1
  %after = and i64 %stepped, %mask
  %gone = sub i64 %after, %first
  %distance = and i64 %gone, %mask
  %too_far = icmp ugt i64 %distance, {LONGEST_PROBE}
  br i1 %too_far, label %no, label %probe
place:
  %number = add i64 %used, 1
  %number_held = trunc i64 %number to i32
  store i32 %number_held, ptr %slot
  %entries = getelementptr inbounds i32, ptr %slots, i64 %count
  %added = getelementptr inbounds [{width} x i64], ptr %entries, i64 %used
  store i64 %hash, ptr %added
  %a_to = getelementptr inbounds i64, ptr %added, i64 1
  store i64 %a, ptr %a_to
  %b_to = getelementptr inbounds i64, ptr %added, i64 2
  store i64 %b, ptr %b_to
  %c_to = getelementptr inbounds i64, ptr %added, i64 3
  store i64 %c, ptr %c_to
{written}  %keys_at = getelementptr inbounds i8, ptr %d, i64 {KEYS}
  %keys = load i64, ptr %keys_at
  %more_keys = add i64 %keys, 1
  store i64 %more_keys, ptr %keys_at
  store i64 %number, ptr %used_at
{added}
no:
{refused}
}}

"
            ),
        );
        name
    }

    /// Defines the helper that adds a key that isn't there to a dict that's alone, and gives its
    /// name and the type it takes the key as: an int as its word, and a struct held in the entry by
    /// where its words are. It adds only to a dict hashed the fast way and with room. Anything
    /// else, it leaves alone for the runtime: a dict to grow, or a key too far from its slot, which
    /// the runtime answers by hashing the dict the strong way.
    ///
    /// With `value`, it's `(dict, hash, key, value)`, for one-word values that hold no block, and
    /// says whether it added. Without, it's `(dict, hash, key)`: the slot, and the entry's hash and
    /// key, are written, and it gives back where the entry's value goes, for the caller to write,
    /// or null when it added nothing.
    fn add_key_helper(&mut self, (key, held): (Word, Word), value: bool) -> (String, &'static str) {
        let width = self.stride(key, held);
        let words = self.key_in_entry(key).map(|_| self.words_in_entry(key));
        let of = words.map_or("int".to_owned(), |words| format!("words{words}"));
        let name = if value { format!("fen_add_{of}") } else { format!("fen_add_{of}_e{width}") };
        self.module.add_helper(&name, add_key_text(&name, width, words, value));
        (name, if words.is_some() { "ptr" } else { "i64" })
    }

    /// Defines `@fen_find_short_<from>(dict, bytes, length)`: the entry of a key of 23 bytes or
    /// fewer in a dict whose keys are held as headers, or null. The key's header words are made
    /// once, with no copy, and each entry the probe meets is compared with them a word at a time,
    /// as two inline headers are equal exactly when their words are.
    fn find_short_key_helper(&mut self, from: KeyBytes, width: usize) -> String {
        self.string_slice_helpers();
        let header = header_bytes();
        let name = named_for(&format!("fen_find_short_{}", from.name()), width, HEADER_ENTRY_WORDS);
        let key = short_key(from);
        self.module.add_helper(
            &name,
            format!(
                "define internal ptr @{name}(ptr %d, ptr %bytes, i64 %length) #0 {{
entry:
{key}  %how_at = getelementptr inbounds i8, ptr %d, i64 {HOW_HASHED}
  %how = load i64, ptr %how_at
  %is_strong = icmp ne i64 %how, 0
  br i1 %is_strong, label %rehash, label %start, !prof !0
rehash:
{STRONG_BYTES_OF_BYTES}  br label %start
start:
  %probe_hash = phi i64 [ %hash, %entry ], [ %strong_hash, %rehash ]
  %mask_at = getelementptr inbounds i8, ptr %d, i64 {MASK}
  %mask = load i64, ptr %mask_at
  %slots = getelementptr inbounds i8, ptr %d, i64 {header}
  %count = add i64 %mask, 1
  %first = and i64 %probe_hash, %mask
  %entries = getelementptr inbounds i32, ptr %slots, i64 %count
  br label %head
head:
  %at = phi i64 [ %first, %start ], [ %after, %next ]
  %slot = getelementptr inbounds i32, ptr %slots, i64 %at
  %held = load i32, ptr %slot
  %taken = zext i32 %held to i64
  %empty = icmp eq i64 %taken, 0
  br i1 %empty, label %none, label %check
none:
  ret ptr null
check:
  %number = add i64 %taken, -1
  %entry_at = getelementptr inbounds [{width} x i64], ptr %entries, i64 %number
  %theirs = load i64, ptr %entry_at
  %same_hash = icmp eq i64 %theirs, %probe_hash
  br i1 %same_hash, label %compare, label %next
compare:
  %k0_at = getelementptr inbounds i64, ptr %entry_at, i64 1
  %k0 = load i64, ptr %k0_at
  %k1_at = getelementptr inbounds i64, ptr %entry_at, i64 2
  %k1 = load i64, ptr %k1_at
  %k2_at = getelementptr inbounds i64, ptr %entry_at, i64 3
  %k2 = load i64, ptr %k2_at
  %e0 = icmp eq i64 %k0, %a
  %e1 = icmp eq i64 %k1, %b
  %e2 = icmp eq i64 %k2, %c
  %e01 = and i1 %e0, %e1
  %same = and i1 %e01, %e2
  br i1 %same, label %found, label %next
next:
  %stepped = add i64 %at, 1
  %after = and i64 %stepped, %mask
  br label %head
found:
  ret ptr %entry_at
}}

"
            ),
        );
        name
    }

    /// Where an ASCII string's slice is and how many bytes it has, as slicing clamps it, and
    /// whether it is one: `false` for text that isn't ASCII. The text may be in a block or held
    /// inline in its header, whose bytes are put on the stack for it (see `inline_slice_bytes`).
    fn ascii_slice_bytes(&mut self, [text, from, to]: &[String; 3]) -> (String, String, String) {
        self.string_slice_helpers();
        let (block_path, joined) = (self.label("slice_bytes"), self.label("slice_bytes_done"));
        let mut inline = self.inline_slice_bytes([text, from, to], &joined);
        let in_block = self.header_in_block(text);
        self.line(&format!("br i1 {in_block}, label %{block_path}, label %{}", inline.label));
        self.emit_inline_slice(&mut inline);
        self.start_block(&block_path);
        let (first_word, text) = (self.header_word(text, 0), self.temp());
        self.line(&format!("{text} = inttoptr i64 {first_word} to ptr"));
        let (bytes_at, chars_at) =
            (self.offset(&text, TEXT_BYTES.unsigned_abs()), self.offset(&text, TEXT_CHARS.unsigned_abs()));
        let (length, chars, ascii) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{length} = load i64, ptr {bytes_at}"));
        self.line(&format!("{chars} = load i64, ptr {chars_at}"));
        self.line(&format!("{ascii} = icmp eq i64 {length}, {chars}"));
        let start = self.clamp_place(from, &length, "0");
        let end = self.clamp_place(to, &length, &length);
        let (later, size, first) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{later} = call i64 @llvm.smax.i64(i64 {end}, i64 {start})"));
        self.line(&format!("{size} = sub i64 {later}, {start}"));
        let text_start = self.offset(&text, TEXT.unsigned_abs());
        self.line(&format!("{first} = getelementptr inbounds i8, ptr {text_start}, i64 {start}"));
        let block_end = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let (ok, bytes, count) = (self.temp(), self.temp(), self.temp());
        let from_inline = &inline.end;
        self.line(&format!("{ok} = phi i1 [ {}, %{from_inline} ], [ {ascii}, %{block_end} ]", inline.ascii));
        self.line(&format!(
            "{bytes} = phi ptr [ {}, %{from_inline} ], [ {first}, %{block_end} ]",
            inline.first
        ));
        self.line(&format!(
            "{count} = phi i64 [ {}, %{from_inline} ], [ {size}, %{block_end} ]",
            inline.size
        ));
        (ok, bytes, count)
    }

    /// Plans the lines that find a slice's bytes in a header held inline, 23 bytes or fewer, for
    /// `emit_inline_slice` to write in a block of their own, which ends by going to `joined`.
    /// The header's three words are stored after a zero word in a slot on the stack, so its bytes
    /// are in memory and the 8 bytes ending where a slice ends are always inside the slot, as
    /// they are inside a block for one there (see `KeyBytes::InBlock`).
    fn inline_slice_bytes(&mut self, [text, from, to]: [&String; 3], joined: &str) -> InlineSlice {
        InlineSlice {
            label: self.label("slice_inline"),
            text: text.clone(),
            from: from.clone(),
            to: to.clone(),
            joined: joined.to_owned(),
            ascii: String::new(),
            first: String::new(),
            size: String::new(),
            end: String::new(),
        }
    }

    /// Writes the block `inline_slice_bytes` planned: the header stored in its slot, its length
    /// from its tag, and whether it's ASCII, which an inline header is when no byte of its text
    /// has its high bit set (the bytes after its text are zero). Slicing then clamps as it does
    /// for a block, the text's characters being its bytes.
    fn emit_inline_slice(&mut self, inline: &mut InlineSlice) {
        self.start_block(&inline.label);
        let (text, from, to) = (inline.text.clone(), inline.from.clone(), inline.to.clone());
        (inline.ascii, inline.first, inline.size) = self.inline_bytes_here(&text, &from, &to);
        inline.end = self.current.clone();
        self.line(&format!("br label %{}", inline.joined));
    }

    /// In the block being written: an inline header's three words stored after a zero word in a
    /// slot on the stack, its length from its tag, whether it's ASCII (no byte of its text has its
    /// high bit set; the bytes after its text are zero), and where the slice `text[from:to]`
    /// starts and how many bytes it has, clamped as slicing clamps it, its characters being its
    /// bytes when it's ASCII.
    fn inline_bytes_here(&mut self, text: &str, from: &str, to: &str) -> (String, String, String) {
        let slot = self.place_for_slice_key();
        let [a, b, c] = [0, 1, 2].map(|at| self.header_word(text, at));
        let [zero_at, a_at, b_at, c_at] = [0, 1, 2, 3].map(|at| {
            let place = self.temp();
            self.line(&format!("{place} = getelementptr inbounds i64, ptr {slot}, i64 {at}"));
            place
        });
        self.line(&format!("store i64 0, ptr {zero_at}"));
        for (place, value) in [(&a_at, &a), (&b_at, &b), (&c_at, &c)] {
            self.line(&format!("store i64 {value}, ptr {place}"));
        }
        let length = self.inline_length(text);
        let ascii = self.inline_ascii(text);
        let start = self.clamp_place(from, &length, "0");
        let end = self.clamp_place(to, &length, &length);
        let (later, size, first) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{later} = call i64 @llvm.smax.i64(i64 {end}, i64 {start})"));
        self.line(&format!("{size} = sub i64 {later}, {start}"));
        self.line(&format!("{first} = getelementptr inbounds i8, ptr {a_at}, i64 {start}"));
        (ascii, first, size)
    }

    /// A slot on this function's stack for an inline header's bytes: a zero word, then its
    /// three words.
    fn place_for_slice_key(&mut self) -> String {
        let at = self.label("%slice_key");
        let _ = writeln!(self.allocas, "  {at} = alloca [4 x i64], align 8");
        at
    }

    /// The address of the value `dict` holds for the key `text[from:to]`, or null. An ASCII slice,
    /// of a string in a block or held inline, is hashed and looked up where its bytes are; any
    /// other goes to the runtime.
    fn slice_value_at(&mut self, dict: &str, words: (Word, Word), sliced: &[String; 3]) -> String {
        let [text, from, to] = sliced;
        // One lookup for a text in a block and one held inline, whose bytes are put on the stack:
        // with a second, LLVM keeps the lookup's helpers out of line, and every lookup pays a call.
        let (ascii_ok, first, size) = self.ascii_slice_bytes(sliced);
        let (here, there, joined) = (self.label("ascii"), self.label("other"), self.label("looked"));
        self.line(&format!("br i1 {ascii_ok}, label %{here}, label %{there}, !prof !8"));
        self.start_block(&here);
        let found = self.slice_entry_value(dict, words, &first, &size);
        let here_end = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&there);
        self.declare("declare ptr @fennec_dict_find_slice(ptr, ptr, i64, i64) nounwind");
        let asked = self.on_blocks([text.as_str()], |emit, [text]| {
            let asked = emit.temp();
            emit.line(&format!(
                "{asked} = call ptr @fennec_dict_find_slice(ptr {dict}, ptr {text}, i64 {from}, i64 {to})"
            ));
            asked
        });
        let there_end = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let value_at = self.temp();
        self.line(&format!("{value_at} = phi ptr [ {found}, %{here_end} ], [ {asked}, %{there_end} ]"));
        value_at
    }

    /// The address of the value `dict` holds for the key that's the `size` ASCII bytes at
    /// `first`, hashed where they are as a stored key's are, or null.
    fn slice_entry_value(
        &mut self,
        dict: &str,
        (key_word, value_word): (Word, Word),
        first: &str,
        size: &str,
    ) -> String {
        let entry = if key_word == Word::Text {
            let width = self.stride(key_word, value_word);
            self.find_text_key(dict, (first, KeyBytes::InBlock), size, width)
        } else {
            let (mixed, entry) = (self.temp(), self.temp());
            self.line(&format!("{mixed} = call i64 @fen_slice_hash(ptr {first}, i64 {size})"));
            let hash = self.finished(&mixed);
            self.line(&format!(
                "{entry} = call ptr @fen_find_slice(ptr {dict}, ptr {first}, i64 {size}, i64 {hash})"
            ));
            entry
        };
        let (none, value_place, found) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{none} = icmp eq ptr {entry}, null"));
        self.line(&format!(
            "{value_place} = getelementptr inbounds i8, ptr {entry}, i64 {}",
            self.entry_value(key_word)
        ));
        self.line(&format!("{found} = select i1 {none}, ptr null, ptr {value_place}"));
        found
    }

    /// A slice's end as slicing clamps it into `0..=length`, `missing` standing for `i64::MIN`.
    fn clamp_place(&mut self, at: &str, length: &str, missing: &str) -> String {
        let (absent, negative, from_end, low, high, clamped, chosen) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{absent} = icmp eq i64 {at}, {}", i64::MIN));
        self.line(&format!("{negative} = icmp slt i64 {at}, 0"));
        self.line(&format!("{from_end} = add i64 {at}, {length}"));
        self.line(&format!("{low} = call i64 @llvm.smax.i64(i64 {from_end}, i64 0)"));
        self.line(&format!("{high} = call i64 @llvm.smin.i64(i64 {at}, i64 {length})"));
        self.line(&format!("{clamped} = select i1 {negative}, i64 {low}, i64 {high}"));
        self.line(&format!("{chosen} = select i1 {absent}, i64 {missing}, i64 {clamped}"));
        chosen
    }

    /// Hashing bytes where they are, as a stored key's block is hashed, and finding them.
    fn string_slice_helpers(&mut self) {
        self.strong_hash_helpers();
        self.declare("@fennec_hash_seed = external dso_local global i64");
        self.fold_helper("fen_fold", MIX);
        self.declare("declare i64 @llvm.smax.i64(i64, i64)");
        self.declare("declare i64 @llvm.smin.i64(i64, i64)");
        self.declare("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)");
        self.declare("declare i32 @memcmp(ptr, ptr, i64)");
        // Whole words straight from the bytes, the last part word through a zeroed one, so
        // nothing past the slice is read.
        self.module.add_helper(
            "fen_slice_hash",
            format!(
                "define internal i64 @fen_slice_hash(ptr %bytes, i64 %length) #0 {{\nentry:\n  %part = alloca i64\n{SEEDED_LENGTH}  %whole = lshr i64 %length, 3\n  br label %head\nhead:\n  %hash = phi i64 [ %seeded, %entry ], [ %mixed, %body ]\n  %at = phi i64 [ 0, %entry ], [ %next, %body ]\n  %more = icmp ult i64 %at, %whole\n  br i1 %more, label %body, label %tail\nbody:\n  %place = getelementptr inbounds i64, ptr %bytes, i64 %at\n  %word = load i64, ptr %place, align 1\n  %xored = xor i64 %hash, %word\n  %mixed = call i64 @fen_fold(i64 %xored)\n  %next = add i64 %at, 1\n  br label %head\ntail:\n  %rest = and i64 %length, 7\n  %some = icmp ne i64 %rest, 0\n  br i1 %some, label %last, label %done\nlast:\n  store i64 0, ptr %part\n  %from = getelementptr inbounds i64, ptr %bytes, i64 %whole\n  call void @llvm.memcpy.p0.p0.i64(ptr %part, ptr %from, i64 %rest, i1 false)\n  %last_word = load i64, ptr %part\n  %last_xored = xor i64 %hash, %last_word\n  %last_mixed = call i64 @fen_fold(i64 %last_xored)\n  ret i64 %last_mixed\ndone:\n  ret i64 %hash\n}}\n\n"
            ),
        );
        let mut find = find_start("fen_find_slice", "ptr", STRONG_BYTES)
            .replace("(ptr %d, ptr %key, i64 %given)", "(ptr %d, ptr %key, i64 %length, i64 %given)");
        find += &format!(
            "  %other = load ptr, ptr %other_at\n  %their_length_at = getelementptr inbounds i8, ptr %other, i64 {TEXT_BYTES}\n  %their_length = load i64, ptr %their_length_at\n  %same_length = icmp eq i64 %their_length, %length\n  br i1 %same_length, label %bytes, label %next\nbytes:\n  %their_text = getelementptr inbounds i8, ptr %other, i64 {TEXT}\n  %order = call i32 @memcmp(ptr %their_text, ptr %key, i64 %length)\n  %equal = icmp eq i32 %order, 0\n  br i1 %equal, label %found, label %next\n}}\n\n"
        );
        self.module.add_helper("fen_find_slice", find);
    }

    /// `dict.get(text[a:b])`, finding those bytes where they are.
    fn slice_get(
        &mut self,
        dest: LocalId,
        (dict, key_local): (&Operand, &Operand),
        key: &crate::analysis::SliceKey,
    ) -> Result<(), String> {
        let looked_up = (dict.clone(), key_local.clone());
        let (dict, kind) = self.operand(dict)?;
        let Kind::Dict(key_word, value_word) = kind else {
            return Err("`dict.get` on something else".to_owned());
        };
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        let place = self.slice_place(key)?;
        let value_at = self.slice_value_at(&dict, (key_word, value_word), &place);
        // A store with the same slice next finds the value here, as nothing's changed between.
        self.remember_entry(&looked_up, &dict, &value_at);
        let missing = self.temp();
        self.line(&format!("{missing} = icmp eq ptr {value_at}, null"));
        let (absent, found, done) = (self.label("absent"), self.label("found"), self.label("done"));
        self.line(&format!("br i1 {missing}, label %{absent}, label %{found}"));
        self.start_block(&absent);
        self.copy(dest, &Operand::None)?;
        self.line(&format!("br label %{done}"));
        self.start_block(&found);
        let optional = self.kind_of(dest)?.clone();
        if matches!(optional, Kind::Maybe(_) | Kind::MaybeText) {
            let value_at = self.value_place(value_word, &value_kind, &value_at);
            self.read_into(dest, &value_kind, &value_at, "")?;
        } else {
            self.some_from_entry(dest, (value_word, &value_kind), &value_at)?;
        }
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        Ok(())
    }

    /// `dict[text[a:b]] = value`, a key block made only when the key is new.
    pub(crate) fn slice_set(
        &mut self,
        place: &str,
        (key_word, value_word): (Word, Word),
        (key, found): (&crate::analysis::SliceKey, Option<Found>),
        value: &Operand,
    ) -> Result<(), String> {
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        let (held, fresh) = self.value_for(value, &value_kind)?;
        if matches!(value_word, Word::InPlace(_)) {
            return self.slice_set_in_entry(place, (key_word, value_word), (key, found), (&held, fresh));
        }
        let sliced = self.slice_place(key)?;
        let [text, from, to] = sliced.clone();
        let dict = self.temp();
        self.line(&format!("{dict} = load ptr, ptr {place}"));
        // A key that's there, in a dict nothing else holds, just gets its new value. The lookup is
        // left out where a `get` just before found the entry.
        let value_at =
            self.found_in(&dict, found, |emit| emit.slice_value_at(&dict, (key_word, value_word), &sliced));
        let alone = self.alone(&dict);
        let (there, quick) = (self.temp(), self.temp());
        self.line(&format!("{there} = icmp ne ptr {value_at}, null"));
        self.line(&format!("{quick} = and i1 {alone}, {there}"));
        let (change, add, done) = (self.label("change"), self.label("add"), self.label("stored"));
        self.line(&format!("br i1 {quick}, label %{change}, label %{add}"));
        self.start_block(&change);
        if value_kind.in_memory() {
            let word = self.dict_word(&value_kind, &held, true)?;
            let (old, block) = (self.temp(), self.temp());
            self.line(&format!("{old} = load ptr, ptr {value_at}"));
            self.line(&format!("{block} = inttoptr i64 {word} to ptr"));
            self.line(&format!("store ptr {block}, ptr {value_at}"));
            self.release_block(&old, &value_kind);
        } else if value_kind.counted() {
            // A string's header becomes a block of the dict's own, as any store's does.
            let held = if value_kind == Kind::TextBlock {
                let block = self.owned_text_block(&held);
                if fresh {
                    self.release_text(&held);
                }
                block
            } else {
                if !fresh {
                    self.retain_value(&held, &value_kind);
                }
                held.clone()
            };
            let old = self.temp();
            self.line(&format!("{old} = load ptr, ptr {value_at}"));
            self.line(&format!("store ptr {held}, ptr {value_at}"));
            self.release_kind(&old, &value_kind);
        } else if value_kind != Kind::Unit {
            self.store_field(&value_kind, &held, &value_at, "");
        }
        self.line(&format!("br label %{done}"));
        self.start_block(&add);
        // The value as the dict keeps it, with an owner for the dict: a string's is a block of
        // the dict's own, made from its header even when it's inline, never the header's words.
        // It's made once, for whichever path below adds it.
        let word = self.dict_word(&value_kind, &held, !fresh)?;
        // A short new key of an ASCII string, held in a block or inline, goes straight in, for
        // a value holding no block or a string's block, which the entry owns as the runtime's
        // would. Anything else is the runtime's: a dict held elsewhere too or marked by a lock's
        // log (`alone` is false for both), one to grow, or a key too far from its slot.
        if key_word == Word::Text && (plain_value(value_word) || value_word == Word::Str) {
            let (ok, bytes, size) = self.ascii_slice_bytes(&sliced);
            let (missing, try_it) = (self.temp(), self.temp());
            self.line(&format!("{missing} = xor i1 {there}, true"));
            let both = self.temp();
            self.line(&format!("{both} = and i1 {alone}, {missing}"));
            self.line(&format!("{try_it} = and i1 {both}, {ok}"));
            let (native, runtime) = (self.label("add_here"), self.label("add_runtime"));
            self.line(&format!("br i1 {try_it}, label %{native}, label %{runtime}"));
            self.start_block(&native);
            let add = self.add_short_key_helper(KeyBytes::InBlock, None);
            let added = self.temp();
            self.line(&format!("{added} = call i1 @{add}(ptr {dict}, ptr {bytes}, i64 {size}, i64 {word})"));
            self.line(&format!("br i1 {added}, label %{done}, label %{runtime}"));
            self.start_block(&runtime);
        }
        // Mostly a new key, so the runtime doesn't look for it again before adding it; it still
        // finds one that's there, in a dict something else holds.
        self.declare("declare ptr @fennec_dict_add_new_slice(ptr, ptr, i64, i64, i64) nounwind");
        let changed = self.on_blocks([text.as_str()], |emit, [text]| {
            let changed = emit.temp();
            emit.line(&format!(
                "{changed} = call ptr @fennec_dict_add_new_slice(ptr {dict}, ptr {text}, i64 {from}, i64 {to}, i64 {word})"
            ));
            changed
        });
        self.line(&format!("store ptr {changed}, ptr {place}"));
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        Ok(())
    }

    /// [`Self::slice_set`] for a dict that holds each value in its entry as a string's header: the
    /// value's words go into the entry, with an owner of its block. A key that's there, in a dict
    /// nothing else holds, just gets its new value. A short new key of an ASCII string goes straight
    /// in when the dict has room. Anything else makes the key's string from the slice, and is the
    /// runtime's, as any store of a value held in an entry is: a dict held elsewhere too or marked
    /// by a lock's log, one to grow, or a key too far from its slot.
    fn slice_set_in_entry(
        &mut self,
        place: &str,
        (key_word, value_word): (Word, Word),
        (key, found): (&crate::analysis::SliceKey, Option<Found>),
        (held, fresh): (&str, bool),
    ) -> Result<(), String> {
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        if value_kind.in_memory() || key_word != Word::Text {
            return Err("a slice as the key of a dict holding structs in its entries".to_owned());
        }
        let sliced = self.slice_place(key)?;
        let dict = self.temp();
        self.line(&format!("{dict} = load ptr, ptr {place}"));
        let value_at =
            self.found_in(&dict, found, |emit| emit.slice_value_at(&dict, (key_word, value_word), &sliced));
        let alone = self.alone(&dict);
        let (there, quick) = (self.temp(), self.temp());
        self.line(&format!("{there} = icmp ne ptr {value_at}, null"));
        self.line(&format!("{quick} = and i1 {alone}, {there}"));
        let (change, add, done) = (self.label("change"), self.label("add"), self.label("stored"));
        self.line(&format!("br i1 {quick}, label %{change}, label %{add}"));
        self.start_block(&change);
        // The new value's owner is taken before the old one's let go of, as they may be the same.
        if !fresh {
            self.retain_in_entry(&value_kind, held);
        }
        self.release_in_entry(&value_kind, &value_at);
        self.store_field(&value_kind, held, &value_at, "");
        self.line(&format!("br label %{done}"));
        self.start_block(&add);
        let (ok, bytes, size) = self.ascii_slice_bytes(&sliced);
        let (missing, both, try_it) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{missing} = xor i1 {there}, true"));
        self.line(&format!("{both} = and i1 {alone}, {missing}"));
        self.line(&format!("{try_it} = and i1 {both}, {ok}"));
        let (native, write, runtime) =
            (self.label("add_here"), self.label("write_new"), self.label("add_runtime"));
        self.line(&format!("br i1 {try_it}, label %{native}, label %{runtime}"));
        self.start_block(&native);
        let add_here = self.add_short_key_helper(KeyBytes::InBlock, Some(self.stride(key_word, value_word)));
        let (value_to, placed) = (self.temp(), self.temp());
        self.line(&format!("{value_to} = call ptr @{add_here}(ptr {dict}, ptr {bytes}, i64 {size})"));
        self.line(&format!("{placed} = icmp ne ptr {value_to}, null"));
        self.line(&format!("br i1 {placed}, label %{write}, label %{runtime}"));
        self.start_block(&write);
        if !fresh {
            self.retain_in_entry(&value_kind, held);
        }
        self.store_field(&value_kind, held, &value_to, "");
        self.line(&format!("br label %{done}"));
        self.start_block(&runtime);
        // The key's string, made here, hands its owner to the dict. Nothing runs between the
        // value's words going into the buffer and the call that takes them out.
        let [text, from, to] = &sliced;
        let span = self.here_span();
        let key_header = self.header_slice(text, (from, to), span);
        let [a, b, c] = [0, 1, 2].map(|at| self.header_word(&key_header, at));
        self.declare("declare ptr @fennec_dict_set_words_header(ptr, i64, i64, i64) nounwind");
        if !fresh {
            self.retain_in_entry(&value_kind, held);
        }
        let buffer = self.value_buffer();
        self.store_field(&value_kind, held, &buffer, "");
        let changed = self.temp();
        self.line(&format!(
            "{changed} = call ptr @fennec_dict_set_words_header(ptr {dict}, i64 {a}, i64 {b}, i64 {c})"
        ));
        self.line(&format!("store ptr {changed}, ptr {place}"));
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        Ok(())
    }

    /// `dict.pop(key)`: the runtime takes the key out, failing if it isn't there, and hands back
    /// its value with its owner.
    /// `dict.clear()` or `set.clear()`: the runtime takes over the owner and gives back an empty
    /// one's.
    pub(crate) fn dict_clear(&mut self, dict: LocalId) {
        self.declare("declare ptr @fennec_set_clear(ptr) nounwind");
        let place = self.slot(dict);
        let (held, empty) = (self.temp(), self.temp());
        self.line(&format!("{held} = load ptr, ptr {place}"));
        self.line(&format!("{empty} = call ptr @fennec_set_clear(ptr {held})"));
        self.line(&format!("store ptr {empty}, ptr {place}"));
    }

    /// `set.discard(key)`, which takes the key out if the set has it, and can't fail.
    pub(crate) fn set_discard(&mut self, set: LocalId, key: &Operand) -> Result<(), String> {
        let Kind::Dict(key_word, _) = self.kind_of(set)?.clone() else {
            return Err("a set's method on something else".to_owned());
        };
        let key = self.key_value(key, key_word)?;
        let place = self.slot(set);
        let (held, changed) = (self.temp(), self.temp());
        self.line(&format!("{held} = load ptr, ptr {place}"));
        if key_word == Word::Text {
            // The key's owner stays here.
            self.declare("declare ptr @fennec_set_remove_header(ptr, i64, i64, i64) nounwind");
            let [a, b, c] = [0, 1, 2].map(|at| self.header_word(&key, at));
            self.line(&format!(
                "{changed} = call ptr @fennec_set_remove_header(ptr {held}, i64 {a}, i64 {b}, i64 {c})"
            ));
        } else if self.key_in_entry(key_word).is_some() {
            self.key_to_buffer(self.words_in_entry(key_word), &key);
            self.declare("declare ptr @fennec_set_remove_key(ptr) nounwind");
            self.line(&format!("{changed} = call ptr @fennec_set_remove_key(ptr {held})"));
        } else {
            let key_held = self.key_word(key_word, &key)?;
            self.declare("declare ptr @fennec_set_remove(ptr, i64) nounwind");
            self.line(&format!("{changed} = call ptr @fennec_set_remove(ptr {held}, i64 {key_held})"));
        }
        self.line(&format!("store ptr {changed}, ptr {place}"));
        Ok(())
    }

    /// `dict.pop(key)` for a dict that holds its values in the entry: the runtime leaves the
    /// value's words in its buffer, with the owners they hold, which go to `dest` or are let go of.
    /// A key that isn't there fails, with the dict's slot left as it was.
    fn dict_pop_from_entry(
        &mut self,
        dest: Option<LocalId>,
        dict: LocalId,
        (key_word, value_kind): (Word, &Kind),
        key: &str,
        span: Span,
    ) -> Result<(), String> {
        // An optional is held in the entry as an enum, and in a local as one word.
        let as_word = match dest {
            Some(dest) => self.kind_of(dest)? != value_kind,
            None => false,
        };
        if as_word && !self.is_optional(value_kind) {
            return Err("it pops a dict's value held in its entry into something else, \
                        which the compiler can't build yet"
                .to_owned());
        }
        let place = self.slot(dict);
        let (held, changed) = (self.temp(), self.temp());
        let (from, to) = self.place_in_source(span);
        // Where the value's words come out, asked for before the pop, so nothing runs between
        // the pop and reading them.
        let buffer = self.value_buffer();
        self.line(&format!("{held} = load ptr, ptr {place}"));
        if key_word == Word::Text {
            // The key's owner stays here.
            self.declare("declare ptr @fennec_dict_pop_words_header(ptr, i64, i64, i64, i64, i64) nounwind");
            let [a, b, c] = [0, 1, 2].map(|at| self.header_word(key, at));
            self.line(&format!(
                "{changed} = call ptr @fennec_dict_pop_words_header(ptr {held}, i64 {a}, i64 {b}, i64 {c}, i64 {from}, i64 {to})"
            ));
        } else if self.key_in_entry(key_word).is_some() {
            self.key_to_buffer(self.words_in_entry(key_word), key);
            self.declare("declare ptr @fennec_dict_pop_words_key(ptr, i64, i64) nounwind");
            self.line(&format!(
                "{changed} = call ptr @fennec_dict_pop_words_key(ptr {held}, i64 {from}, i64 {to})"
            ));
        } else {
            let key_held = self.key_word(key_word, key)?;
            self.declare("declare ptr @fennec_dict_pop_words(ptr, i64, i64, i64) nounwind");
            self.line(&format!(
                "{changed} = call ptr @fennec_dict_pop_words(ptr {held}, i64 {key_held}, i64 {from}, i64 {to})"
            ));
        }
        // The words go to a place of this function's own straight away: letting go of what the
        // local held, or of the value itself, can run the program's code, which may use the buffer.
        let (out, text, words) = (self.place_for(value_kind), self.text_of(value_kind), self.temp());
        self.line(&format!("{words} = load {text}, ptr {buffer}"));
        self.line(&format!("store {text} {words}, ptr {out}"));
        self.leave_if_failed();
        self.line(&format!("store ptr {changed}, ptr {place}"));
        match dest {
            Some(dest) if as_word => {
                let wanted = self.kind_of(dest)?.clone();
                if let Some((word, value)) = self.word_for_optional(value_kind, &wanted, &out, "")? {
                    self.retain_value(&value, &word);
                    self.some_of(dest, &wanted, &word, &value)?;
                } else {
                    self.read_into(dest, value_kind, &out, "")?;
                }
            }
            Some(dest) => return self.assign_memory_owned(dest, &out),
            None => {}
        }
        self.release_in_entry(value_kind, &out);
        Ok(())
    }

    pub(crate) fn dict_pop(
        &mut self,
        dest: Option<LocalId>,
        args: &[Operand],
        span: Span,
    ) -> Result<(), String> {
        let [Operand::Local(dict), key] = args else { return Err("`dict.pop` on a literal".to_owned()) };
        let kind = self.kind_of(*dict)?.clone();
        let Kind::Dict(key_word, value_word) = kind else {
            return Err("`dict.pop` on something else".to_owned());
        };
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        let key = self.key_value(key, key_word)?;
        if matches!(value_word, Word::InPlace(_)) {
            return self.dict_pop_from_entry(dest, *dict, (key_word, &value_kind), &key, span);
        }
        self.declare("declare i64 @fennec_dict_popped() nounwind");
        let place = self.slot(*dict);
        let (held, changed, word) = (self.temp(), self.temp(), self.temp());
        let (from, to) = self.place_in_source(span);
        self.line(&format!("{held} = load ptr, ptr {place}"));
        if key_word == Word::Text {
            // The key's owner stays here.
            self.declare("declare ptr @fennec_dict_pop_header(ptr, i64, i64, i64, i64, i64) nounwind");
            let [a, b, c] = [0, 1, 2].map(|at| self.header_word(&key, at));
            self.line(&format!(
                "{changed} = call ptr @fennec_dict_pop_header(ptr {held}, i64 {a}, i64 {b}, i64 {c}, i64 {from}, i64 {to})"
            ));
        } else if self.key_in_entry(key_word).is_some() {
            self.key_to_buffer(self.words_in_entry(key_word), &key);
            self.declare("declare ptr @fennec_dict_pop_key(ptr, i64, i64) nounwind");
            self.line(&format!(
                "{changed} = call ptr @fennec_dict_pop_key(ptr {held}, i64 {from}, i64 {to})"
            ));
        } else {
            let key_held = self.key_word(key_word, &key)?;
            self.declare("declare ptr @fennec_dict_pop(ptr, i64, i64, i64) nounwind");
            self.line(&format!(
                "{changed} = call ptr @fennec_dict_pop(ptr {held}, i64 {key_held}, i64 {from}, i64 {to})"
            ));
        }
        // A pop of a key that isn't there fails and gives back nothing, so the dict's slot is
        // written only once the call is known to have worked: it still holds the dict on the
        // way out.
        self.leave_if_failed();
        self.line(&format!("store ptr {changed}, ptr {place}"));
        self.line(&format!("{word} = call i64 @fennec_dict_popped()"));
        if value_kind.in_memory() {
            let block = self.temp();
            self.line(&format!("{block} = inttoptr i64 {word} to ptr"));
            if let Some(dest) = dest {
                let fields = self.offset(&block, crate::lists::FIELDS_OFFSET);
                self.read_into(dest, &value_kind, &fields, "")?;
            }
            self.release_block(&block, &value_kind);
            return Ok(());
        }
        // The value's word, read back as what it holds, already with its owner.
        let at = self.place_for(&Kind::Int);
        self.line(&format!("store i64 {word}, ptr {at}"));
        let value = self.load_field(&value_kind, &at, "");
        // A string comes out as its block, with the owner the dict had: a header takes it over,
        // unless an optional's wanted, which holds the block.
        let wants_block = match dest {
            Some(dest) => matches!(self.kind_of(dest)?, Kind::Maybe(_)),
            None => false,
        };
        let (value_kind, value) = if value_kind == Kind::TextBlock && !wants_block {
            (Kind::Str, self.text_from_block(&value))
        } else {
            (value_kind, value)
        };
        match dest {
            Some(dest) if self.kind_of(dest)? == &value_kind => self.assign(dest, &value),
            // An optional string is the same header.
            Some(dest) if value_kind == Kind::Str && *self.kind_of(dest)? == Kind::MaybeText => {
                self.assign(dest, &value)
            }
            // A dict holds a function as a block, which doesn't say what the function takes.
            Some(dest) if matches!(self.kind_of(dest)?, Kind::Closure(..)) => self.assign(dest, &value),
            Some(dest) => {
                // Given where an optional's wanted. One word holds an optional block as it holds the
                // block, and a function, whose word doesn't say what it takes, is one either way.
                let optional = self.kind_of(dest)?.clone();
                if matches!(optional, Kind::Maybe(_) | Kind::Closure(..)) {
                    return self.assign(dest, &value);
                }
                let (number, fields) = self.case_of(&optional, "Some")?;
                let (_, offset, _) = fields.first().cloned().ok_or("an optional with nothing in it")?;
                self.release_held(dest)?;
                let (slot, memory) = (self.slot(dest), optional.memory(self.module.layouts));
                self.line(&format!("store {memory} zeroinitializer, ptr {slot}"));
                self.line(&format!("store i64 {number}, ptr {slot}"));
                let into = self.offset(&slot, offset);
                self.store_field(&value_kind, &value, &into, "");
                Ok(())
            }
            None => {
                if value_kind.counted() {
                    self.release_kind(&value, &value_kind);
                }
                Ok(())
            }
        }
    }

    /// `dict.get(key, default)`, or `dict.get(key)` as an optional.
    pub(crate) fn dict_get(&mut self, dest: LocalId, args: &[Operand]) -> Result<(), String> {
        if let [dict, Operand::Local(key)] = args
            && let Some(sliced) = self.known.slice_keys.get(&key.0).cloned()
        {
            return self.slice_get(dest, (dict, &Operand::Local(*key)), &sliced);
        }
        if let [dict, key] = args {
            return self.dict_get_optional(dest, dict, key);
        }
        let [dict, key, default] = args else { return Err("`dict.get` with no default".to_owned()) };
        let looked_up = (dict.clone(), key.clone());
        let (dict, kind) = self.operand(dict)?;
        let Kind::Dict(key_word, value_word) = kind else {
            return Err("`dict.get` on something else".to_owned());
        };
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        let key = self.key_value(key, key_word)?;
        let entry = self.find(&dict, (key_word, value_word), &key);
        self.remember_entry(&looked_up, &dict, &entry);
        let missing = self.temp();
        let (absent, found, done) = (self.label("absent"), self.label("found"), self.label("done"));
        self.line(&format!("{missing} = icmp eq ptr {entry}, null"));
        self.line(&format!("br i1 {missing}, label %{absent}, label %{found}"));
        self.start_block(&absent);
        self.copy(dest, default)?;
        self.line(&format!("br label %{done}"));
        self.start_block(&found);
        let value_at = self.temp();
        self.line(&format!(
            "{value_at} = getelementptr inbounds i8, ptr {entry}, i64 {}",
            self.entry_value(key_word)
        ));
        let value_at = self.value_place(value_word, &value_kind, &value_at);
        self.read_into(dest, &value_kind, &value_at, "")?;
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        Ok(())
    }

    pub(crate) fn dict_length(&mut self, dict: &str) -> String {
        let (at, length) = (self.temp(), self.temp());
        self.line(&format!("{at} = getelementptr inbounds i8, ptr {dict}, i64 {KEYS}"));
        self.line(&format!("{length} = load i64, ptr {at}"));
        length
    }

    /// `key in dict`.
    pub(crate) fn dict_contains(
        &mut self,
        op: BinOp,
        key: &Operand,
        dict: &Operand,
    ) -> Result<String, String> {
        let (dict, kind) = self.operand(dict)?;
        let Kind::Dict(key_word, value_word) = kind else {
            return Err("`in` on something else".to_owned());
        };
        let key = self.key_value(key, key_word)?;
        let entry = self.find(&dict, (key_word, value_word), &key);
        let result = self.temp();
        let cc = if op == BinOp::In { "ne" } else { "eq" };
        self.line(&format!("{result} = icmp {cc} ptr {entry}, null"));
        Ok(result)
    }

    /// `dict.items()`, `.keys()` or `.values()`: a new list, in the order keys were added.
    pub(crate) fn dict_list(&mut self, dest: LocalId, dict: &Operand, what: &str) -> Result<(), String> {
        let (dict, kind) = self.operand(dict)?;
        let Kind::Dict(key_word, value_word) = kind else {
            return Err("a dict's items of something else".to_owned());
        };
        let Kind::List(item) = self.kind_of(dest)?.clone() else {
            return Err("a dict's items, not as a list".to_owned());
        };
        let item_kind = Kind::from_ty(self.module.layouts, item.ty())
            .ok_or("a list item the compiler can't build yet")?;
        let key_kind = self.word_kind(key_word).ok_or("a dict key the compiler can't build yet")?;
        let value_kind = self.word_kind(value_word).ok_or("a dict value the compiler can't build yet")?;
        let length = self.dict_length(&dict);
        let list = self.new_list(item, &length);
        let memory = item_kind.memory(self.module.layouts);
        let (mask_at, mask, count, used_at, used, entries) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{mask_at} = getelementptr inbounds i8, ptr {dict}, i64 {MASK}"));
        self.line(&format!("{mask} = load i64, ptr {mask_at}"));
        self.line(&format!("{count} = add i64 {mask}, 1"));
        self.line(&format!("{used_at} = getelementptr inbounds i8, ptr {dict}, i64 {USED}"));
        self.line(&format!("{used} = load i64, ptr {used_at}"));
        let slots = self.temp();
        self.line(&format!("{slots} = getelementptr inbounds i8, ptr {dict}, i64 {}", header_bytes()));
        self.line(&format!("{entries} = getelementptr inbounds i32, ptr {slots}, i64 {count}"));
        let written = self.counter();
        let (at, end) = self.loop_begin(&used);
        let (entry, hash, removed) = (self.temp(), self.temp(), self.temp());
        let (live, skip) = (self.label("live"), self.label("skip"));
        self.line(&format!("{entry} = getelementptr inbounds i8, ptr {entries}, i64 0"));
        let entry_at = self.temp();
        self.line(&format!(
            "{entry_at} = getelementptr inbounds [{} x i64], ptr {entry}, i64 {at}",
            self.stride(key_word, value_word)
        ));
        self.line(&format!("{hash} = load i64, ptr {entry_at}"));
        self.line(&format!("{removed} = icmp eq i64 {hash}, {REMOVED}"));
        self.line(&format!("br i1 {removed}, label %{skip}, label %{live}"));
        self.start_block(&live);
        let place_number = self.temp();
        self.line(&format!("{place_number} = load i64, ptr {written}"));
        let first_item = self.items_of(&list);
        let place = self.temp();
        self.line(&format!(
            "{place} = getelementptr inbounds {memory}, ptr {first_item}, i64 {place_number}"
        ));
        let key_at = self.temp();
        self.line(&format!("{key_at} = getelementptr inbounds i8, ptr {entry_at}, i64 {ENTRY_KEY}"));
        let value_at = self.temp();
        self.line(&format!(
            "{value_at} = getelementptr inbounds i8, ptr {entry_at}, i64 {}",
            self.entry_value(key_word)
        ));
        // A set's entries hold no value, so only what's wanted is read.
        match what {
            "keys" => {
                let key_value = self.dict_part(key_word, &key_kind, &key_at);
                self.put_item(&item_kind, &key_kind, &key_value, &place);
            }
            "values" => {
                let value_value = self.dict_part(value_word, &value_kind, &value_at);
                self.put_item(&item_kind, &value_kind, &value_value, &place);
            }
            _ => {
                let key_value = self.dict_part(key_word, &key_kind, &key_at);
                let value_value = self.dict_part(value_word, &value_kind, &value_at);
                self.put_pair(&item_kind, &place, [(&key_kind, &key_value), (&value_kind, &value_value)])?;
            }
        }
        let next_place = self.temp();
        self.line(&format!("{next_place} = add i64 {place_number}, 1"));
        self.line(&format!("store i64 {next_place}, ptr {written}"));
        self.line(&format!("br label %{skip}"));
        self.start_block(&skip);
        self.loop_end(&end);
        self.assign(dest, &list)
    }

    /// Where a dict's entries start, and how many have been used, removed ones included.
    fn entries_of(&mut self, dict: &str) -> (String, String) {
        let (mask_at, mask, count, used_at, used, slots, entries) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{mask_at} = getelementptr inbounds i8, ptr {dict}, i64 {MASK}"));
        self.line(&format!("{mask} = load i64, ptr {mask_at}"));
        self.line(&format!("{count} = add i64 {mask}, 1"));
        self.line(&format!("{used_at} = getelementptr inbounds i8, ptr {dict}, i64 {USED}"));
        self.line(&format!("{used} = load i64, ptr {used_at}"));
        self.line(&format!("{slots} = getelementptr inbounds i8, ptr {dict}, i64 {}", header_bytes()));
        self.line(&format!("{entries} = getelementptr inbounds i32, ptr {slots}, i64 {count}"));
        (entries, used)
    }

    /// An entry of a dict, by where it is among the entries.
    fn entry_at(&mut self, entries: &str, (key_word, value_word): (Word, Word), at: &str) -> String {
        let entry_at = self.temp();
        self.line(&format!(
            "{entry_at} = getelementptr inbounds [{} x i64], ptr {entries}, i64 {at}",
            self.stride(key_word, value_word)
        ));
        entry_at
    }

    /// Reads a key or a value of an entry into a local.
    fn read_entry_part(
        &mut self,
        dest: LocalId,
        entry_at: &str,
        (key_word, value_word): (Word, Word),
        key: bool,
    ) -> Result<(), String> {
        let (word, offset) =
            if key { (key_word, ENTRY_KEY) } else { (value_word, self.entry_value(key_word)) };
        let kind = self.word_kind(word).ok_or("a dict part the compiler can't build yet")?;
        let at = self.temp();
        self.line(&format!("{at} = getelementptr inbounds i8, ptr {entry_at}, i64 {offset}"));
        let at = self.value_place(word, &kind, &at);
        self.read_into(dest, &kind, &at, "")
    }

    /// Goes on to a dict's next entry that hasn't been removed, for a loop over its keys, values or
    /// items that never makes the list. The loop counts the dict's entries and nothing here
    /// changes it, so there's always one, and running off the end stops rather than trusting
    /// that. A count of 0 starts again, in case it's gone through more than once.
    pub(crate) fn dict_walk_to_next(
        &mut self,
        dest: LocalId,
        dict: LocalId,
        index: &Operand,
        span: Span,
    ) -> Result<(), String> {
        let (block, kind) = self.operand(&Operand::Local(dict))?;
        let Kind::Dict(key_word, value_word) = kind else {
            return Err("a walk over something else".to_owned());
        };
        let (entries, used) = self.entries_of(&block);
        let next_place = self.place_for(&Kind::Int);
        // Where the walk is, for its pair's parts: one slot for the item's local, wherever it's
        // walked to, as the blocks aren't written in the order they run.
        let entry_place = if let Some((place, _)) = self.walks.get(&dest.0) {
            place.clone()
        } else {
            let place = self.place_for(&Kind::Int);
            self.walks.insert(dest.0, (place.clone(), String::new()));
            place
        };
        let (count, _) = self.operand(index)?;
        let (saved, first, start) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{saved} = load i64, ptr {next_place}"));
        self.line(&format!("{first} = icmp eq i64 {count}, 0"));
        self.line(&format!("{start} = select i1 {first}, i64 0, i64 {saved}"));
        let before = self.current.clone();
        let (head, inside, again, found, past) = (
            self.label("walk"),
            self.label("walk_in"),
            self.label("walk_on"),
            self.label("walked"),
            self.label("walk_past"),
        );
        let (going, within, step, on) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("br label %{head}"));
        self.start_block(&head);
        self.line(&format!("{going} = phi i64 [ {start}, %{before} ], [ {on}, %{again} ]"));
        self.line(&format!("{within} = icmp slt i64 {going}, {used}"));
        self.line(&format!("br i1 {within}, label %{inside}, label %{past}, !prof !8"));
        self.start_block(&past);
        self.stop("a loop over a dict went past its entries", span);
        self.start_block(&inside);
        let entry_at = self.entry_at(&entries, (key_word, value_word), &going);
        let (hash, removed) = (self.temp(), self.temp());
        self.line(&format!("{hash} = load i64, ptr {entry_at}"));
        self.line(&format!("{removed} = icmp eq i64 {hash}, {REMOVED}"));
        self.line(&format!("{step} = add i64 {going}, 1"));
        self.line(&format!("br i1 {removed}, label %{again}, label %{found}"));
        // The first entry, once removed, says where its key was how many from the start are, and
        // any other removed one has 0 there (`first_kept` in the runtime).
        self.start_block(&again);
        let (said_at, said) = (self.temp(), self.temp());
        self.line(&format!("{said_at} = getelementptr inbounds i8, ptr {entry_at}, i64 {ENTRY_KEY}"));
        self.line(&format!("{said} = load i64, ptr {said_at}"));
        self.declare("declare i64 @llvm.umax.i64(i64, i64)");
        self.line(&format!("{on} = call i64 @llvm.umax.i64(i64 {step}, i64 {said})"));
        self.line(&format!("br label %{head}"));
        self.start_block(&found);
        self.line(&format!("store i64 {step}, ptr {next_place}"));
        self.line(&format!("store i64 {going}, ptr {entry_place}"));
        if self.known.walk_items.get(&dest.0).is_some_and(|(_, pair)| *pair) {
            // A pair never made holds nothing, so letting go of it lets go of nothing.
            let (held, text) = (self.slot(dest), self.text_of(&self.kind_of(dest)?.clone()));
            let dest_kind = self.kind_of(dest)?.clone();
            if dest_kind.in_memory() || dest_kind.counted() {
                self.line(&format!("store {text} zeroinitializer, ptr {held}"));
            }
            return Ok(());
        }
        let key = self.known.walk_keys.contains(&dest.0);
        self.read_entry_part(dest, &entry_at, (key_word, value_word), key)
    }

    /// A part of the pair a walk over a dict's items is on: its key, or its value.
    pub(crate) fn dict_walked_part(
        &mut self,
        dest: LocalId,
        pair: LocalId,
        dict: LocalId,
        part: usize,
    ) -> Result<(), String> {
        let (entry_place, _) = self.walks.get(&pair.0).cloned().ok_or("a pair read before it's made")?;
        let (block, kind) = self.operand(&Operand::Local(dict))?;
        let Kind::Dict(key_word, value_word) = kind else {
            return Err("a walk over something else".to_owned());
        };
        let (entries, _) = self.entries_of(&block);
        let at = self.temp();
        self.line(&format!("{at} = load i64, ptr {entry_place}"));
        let entry_at = self.entry_at(&entries, (key_word, value_word), &at);
        self.read_entry_part(dest, &entry_at, (key_word, value_word), part == 0)
    }

    /// A key or value from where a dict keeps it: a plain struct key is in a block of its own, and
    /// one held in the entry is right there. A string held in the entry as its header is read
    /// as any header is.
    fn dict_part(&mut self, word: Word, kind: &Kind, at: &str) -> String {
        if matches!(word, Word::InPlace(_)) && kind.in_memory() {
            return at.to_owned();
        }
        if kind.in_memory() {
            let (block, fields) = (self.temp(), self.temp());
            self.line(&format!("{block} = load ptr, ptr {at}"));
            self.line(&format!("{fields} = getelementptr inbounds i8, ptr {block}, i64 16"));
            return fields;
        }
        self.load_field(kind, at, "")
    }
}

fn word_ty(word: Word) -> Ty {
    match word {
        Word::Int => Ty::Int,
        Word::Float => Ty::Float,
        Word::U64 => Ty::U64,
        Word::F32 => Ty::F32,
        Word::Bool => Ty::Bool,
        Word::Str | Word::Text => Ty::Str,
        // `Emit::word_kind` asks the layouts what one held in place is.
        Word::Nothing | Word::InPlace(_) => Ty::Unit,
        Word::Plain(id) => Ty::Struct(id),
        Word::Block(number) => Ty::Block(number),
    }
}

/// Whether a dict's values are words that hold no block, so adding one owns nothing.
fn plain_value(word: Word) -> bool {
    matches!(word, Word::Int | Word::Float | Word::Bool | Word::Nothing | Word::U64 | Word::F32)
}

/// Whether native code adds a key of this kind itself when there's room (see `Emit::add_key_helper`):
/// an int, or a struct held in the entry as its words. No block is made for either.
fn added_here(word: Word) -> bool {
    matches!(word, Word::Int | Word::InPlace(_))
}

/// The text of a native add of a key that isn't there, to a dict whose entries are `width` words
/// wide (see `Emit::add_key_helper`). The slot takes the entry's number, the entry its hash and key,
/// and the dict counts one key and one entry more, as the runtime's `set_words` does in an empty
/// slot. The key is `words` words from where it's given, or, with none said, the word it's given
/// as. With `value`, it takes the entry's one-word value too and says whether it added; without, it
/// gives back where the value goes, or null.
fn add_key_text(name: &str, width: usize, words: Option<usize>, value: bool) -> String {
    let header = header_bytes();
    let key_type = if words.is_some() { "ptr" } else { "i64" };
    let mut key = String::new();
    match words {
        Some(words) => {
            for at in 0..words {
                let _ = write!(
                    key,
                    "  %from{at} = getelementptr inbounds i64, ptr %key, i64 {at}
  %word{at} = load i64, ptr %from{at}
  %to{at} = getelementptr inbounds i64, ptr %added, i64 {}
  store i64 %word{at}, ptr %to{at}
",
                    at + 1
                );
            }
        }
        None => {
            key +=
                "  %key_to = getelementptr inbounds i64, ptr %added, i64 1\n  store i64 %key, ptr %key_to\n";
        }
    }
    let value_to =
        format!("  %value_to = getelementptr inbounds i64, ptr %added, i64 {}\n", 1 + words.unwrap_or(1));
    let (signature, written, added, refused) = if value {
        (
            format!("define internal i1 @{name}(ptr %d, i64 %hash, {key_type} %key, i64 %value) #0 {{"),
            format!("{value_to}  store i64 %value, ptr %value_to\n"),
            "  ret i1 true".to_owned(),
            "  ret i1 false",
        )
    } else {
        (
            format!("define internal ptr @{name}(ptr %d, i64 %hash, {key_type} %key) #0 {{"),
            String::new(),
            format!("{value_to}  ret ptr %value_to"),
            "  ret ptr null",
        )
    };
    format!(
        "{signature}
entry:
  %how_at = getelementptr inbounds i8, ptr %d, i64 {HOW_HASHED}
  %how = load i64, ptr %how_at
  %is_fast = icmp eq i64 %how, 0
  br i1 %is_fast, label %room, label %no
room:
  %used_at = getelementptr inbounds i8, ptr %d, i64 {USED}
  %used = load i64, ptr %used_at
  %mask_at = getelementptr inbounds i8, ptr %d, i64 {MASK}
  %mask = load i64, ptr %mask_at
  %count = add i64 %mask, 1
  %quarter = lshr i64 %count, 2
  %holds = add nuw i64 %quarter, 2
  %fits = icmp ult i64 %used, %holds
  br i1 %fits, label %add, label %no
add:
  %slots = getelementptr inbounds i8, ptr %d, i64 {header}
  %first = and i64 %hash, %mask
  br label %probe
probe:
  %at = phi i64 [ %first, %add ], [ %after, %taken ]
  %slot = getelementptr inbounds i32, ptr %slots, i64 %at
  %held = load i32, ptr %slot
  %empty = icmp eq i32 %held, 0
  br i1 %empty, label %place, label %taken
taken:
  %stepped = add i64 %at, 1
  %after = and i64 %stepped, %mask
  %gone = sub i64 %after, %first
  %distance = and i64 %gone, %mask
  %too_far = icmp ugt i64 %distance, {LONGEST_PROBE}
  br i1 %too_far, label %no, label %probe
place:
  %number = add i64 %used, 1
  %number_held = trunc i64 %number to i32
  store i32 %number_held, ptr %slot
  %entries = getelementptr inbounds i32, ptr %slots, i64 %count
  %added = getelementptr inbounds [{width} x i64], ptr %entries, i64 %used
  store i64 %hash, ptr %added
{key}{written}  %keys_at = getelementptr inbounds i8, ptr %d, i64 {KEYS}
  %keys = load i64, ptr %keys_at
  %more_keys = add i64 %keys, 1
  store i64 %more_keys, ptr %keys_at
  store i64 %number, ptr %used_at
{added}
no:
{refused}
}}

"
    )
}

/// A slice of a header held inline, found in a block of its own (see
/// `Emit::inline_slice_bytes`): the block's label, the slice's text and ends, where the block
/// goes after, and the names it gives whether the text is ASCII, where the slice's bytes start
/// and how many there are, and the label it ends in.
struct InlineSlice {
    label: String,
    text: String,
    from: String,
    to: String,
    joined: String,
    ascii: String,
    first: String,
    size: String,
    end: String,
}

/// Where a key's bytes are, which says how its words can be read.
#[derive(Clone, Copy)]
enum KeyBytes {
    /// A header copied whole into memory of its own: 24 bytes, zero after the text, with its tag
    /// in the last.
    Header,
    /// Inside a string's block, anywhere in its text, or in the stack slot an inline header's
    /// bytes are put in after a zero word (`Emit::place_for_slice_key`): past the slice may be
    /// past the block or the slot, but the 8 bytes ending where the slice ends never are, as the
    /// block's header, or the slot's zero word, comes first.
    InBlock,
}

impl KeyBytes {
    fn name(self) -> &'static str {
        match self {
            KeyBytes::Header => "header",
            KeyBytes::InBlock => "in_block",
        }
    }
}

/// Lines working out a key of 23 bytes or fewer from `%bytes` and `%length`: `%a`, `%b` and `%c`,
/// the words of its inline header, tag and all; and `%hash`, as the runtime hashes its text, a
/// word at a time with the last zero after the text. Nothing is copied and nothing outside the
/// key's memory is read: a slice's last part word is the 8 bytes ending where it ends, moved down.
fn short_key(from: KeyBytes) -> String {
    let mut lines = String::new();
    match from {
        KeyBytes::Header => {
            lines += "  %a = load i64, ptr %bytes, align 1\n  %b_from = getelementptr inbounds i8, ptr %bytes, i64 8\n  %b = load i64, ptr %b_from, align 1\n  %c_from = getelementptr inbounds i8, ptr %bytes, i64 16\n  %c = load i64, ptr %c_from, align 1\n  %c_text = and i64 %c, 72057594037927935\n";
        }
        KeyBytes::InBlock => {
            lines += "  %tail_back = add i64 %length, -8\n  %tail_at = getelementptr i8, ptr %bytes, i64 %tail_back\n";
            for (at, word) in ["a", "b", "c_text"].iter().enumerate() {
                let start = at * 8;
                let end = start + 8;
                let _ = write!(
                    lines,
                    "  %{word}_whole = icmp uge i64 %length, {end}\n  %{word}_some = icmp ugt i64 %length, {start}\n  %{word}_at = getelementptr inbounds i8, ptr %bytes, i64 {start}\n  %{word}_from = select i1 %{word}_whole, ptr %{word}_at, ptr %tail_at\n  %{word}_raw = load i64, ptr %{word}_from, align 1\n  %{word}_kept = sub i64 %length, {start}\n  %{word}_dropped = sub i64 8, %{word}_kept\n  %{word}_bits = shl i64 %{word}_dropped, 3\n  %{word}_part_bits = select i1 %{word}_whole, i64 0, i64 %{word}_bits\n  %{word}_shift = select i1 %{word}_some, i64 %{word}_part_bits, i64 0\n  %{word}_moved = lshr i64 %{word}_raw, %{word}_shift\n  %{word} = select i1 %{word}_some, i64 %{word}_moved, i64 0\n"
                );
            }
            lines += "  %tag = or i64 %length, 128\n  %tag_high = shl i64 %tag, 56\n  %c = or i64 %c_text, %tag_high\n";
        }
    }
    let _ = write!(
        lines,
        "{SEEDED_LENGTH}  %x0 = xor i64 %seeded, %a\n  %h1 = call i64 @fen_fold(i64 %x0)\n  %x1 = xor i64 %h1, %b\n  %h2 = call i64 @fen_fold(i64 %x1)\n  %x2 = xor i64 %h2, %c_text\n  %h3 = call i64 @fen_fold(i64 %x2)\n  %rounded = add i64 %length, 7\n  %words = lshr i64 %rounded, 3\n  %one = icmp eq i64 %words, 1\n  %two = icmp eq i64 %words, 2\n  %three = icmp eq i64 %words, 3\n  %pick3 = select i1 %three, i64 %h3, i64 %seeded\n  %pick2 = select i1 %two, i64 %h2, i64 %pick3\n  %mixed = select i1 %one, i64 %h1, i64 %pick2\n  %hash = lshr i64 %mixed, 1\n"
    );
    lines
}
