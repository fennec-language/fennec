//! A string held as its 24-byte header, when the layouts say so, as a program's always do: up to
//! 23 bytes in the header itself, or a block's address and its length. Byte 23 says which: its
//! top bit is set for an inline string, whose length is in the rest of it, and clear for a
//! block. A header is a `[3 x i64]` value. The runtime's string calls still take and give
//! blocks, so a header crosses as a block and comes back as a header.

use std::fmt::Write as _;

use fennec_syntax::BinOp;

use crate::emit::{Emit, HEADER_ACCESS, ITEM_ACCESS};
use crate::kinds::Kind;
use crate::text::{Known, Room};

/// `@fen_same_run(a, b, size)`: whether `size` bytes are the same in both, given that the first and the
/// last are. Eight at once, the last eight again where they aren't a multiple of eight; four to seven
/// as two fours; and of three, the one in the middle.
const SAME_RUN: &str =
    "define internal i1 @fen_same_run(ptr readonly captures(none) %a, ptr readonly captures(none) %b, i64 %size) #0 {
entry:
  %last = add i64 %size, -8
  %many = icmp sge i64 %last, 0
  br i1 %many, label %by_eight, label %few
by_eight:
  %at = phi i64 [ 0, %entry ], [ %onward, %next ]
  %a_at = getelementptr inbounds i8, ptr %a, i64 %at
  %b_at = getelementptr inbounds i8, ptr %b, i64 %at
  %a_eight = load i64, ptr %a_at, align 1
  %b_eight = load i64, ptr %b_at, align 1
  %same = icmp eq i64 %a_eight, %b_eight
  br i1 %same, label %next, label %other
next:
  %after = add i64 %at, 8
  %past = icmp sgt i64 %after, %last
  %onward = select i1 %past, i64 %last, i64 %after
  %done = icmp eq i64 %at, %last
  br i1 %done, label %alike, label %by_eight
few:
  %four = icmp uge i64 %size, 4
  br i1 %four, label %fours, label %middle
fours:
  %a_first = load i32, ptr %a, align 1
  %b_first = load i32, ptr %b, align 1
  %first_same = icmp eq i32 %a_first, %b_first
  %back = add i64 %size, -4
  %a_end_at = getelementptr inbounds i8, ptr %a, i64 %back
  %b_end_at = getelementptr inbounds i8, ptr %b, i64 %back
  %a_end = load i32, ptr %a_end_at, align 1
  %b_end = load i32, ptr %b_end_at, align 1
  %end_same = icmp eq i32 %a_end, %b_end
  %fours_same = and i1 %first_same, %end_same
  ret i1 %fours_same
middle:
  %half = lshr i64 %size, 1
  %a_half_at = getelementptr inbounds i8, ptr %a, i64 %half
  %b_half_at = getelementptr inbounds i8, ptr %b, i64 %half
  %a_half = load i8, ptr %a_half_at, align 1
  %b_half = load i8, ptr %b_half_at, align 1
  %half_same = icmp eq i8 %a_half, %b_half
  ret i1 %half_same
alike:
  ret i1 true
other:
  ret i1 false
}
";

/// `@fen_text_place(bytes, length, part, size, from)`: the place, in bytes, where `part` next is in a
/// text from byte `from` on, or -1. `size` is one to [`fennec_rt::embed::layout::QUICK_PART`].
///
/// A place is worth a look where the part's first byte is there and its last byte is as far on as it
/// would be, which few places are in ordinary text. 32 places are asked that at once, the last 32
/// again where they aren't a multiple of 32; fewer are asked eight at a time in the same way, and
/// fewer than eight one by one. No byte past the text's end is read.
fn text_place() -> String {
    let mut code = "define internal i64 @fen_text_place(ptr readonly captures(none) %bytes, i64 %length, ptr readonly captures(none) %part, i64 %size, i64 %from) #0 {
entry:
  %last = sub i64 %length, %size
  %fits = icmp sge i64 %last, %from
  br i1 %fits, label %start, label %missing
start:
  %on = add nsw i64 %size, -1
  %first = load i8, ptr %part, align 1
  %end_at = getelementptr inbounds i8, ptr %part, i64 %on
  %end = load i8, ptr %end_at, align 1
  %further = getelementptr inbounds i8, ptr %bytes, i64 %on
  %last_32 = add i64 %last, -31
  %is_32 = icmp sge i64 %last_32, %from
  br i1 %is_32, label %splat_32, label %fewer
fewer:
  %last_8 = add i64 %last, -7
  %is_8 = icmp sge i64 %last_8, %from
  br i1 %is_8, label %splat_8, label %by_1
"
    .to_owned();
    for (n, mask) in [("32", "i32"), ("8", "i8")] {
        let _ = write!(
            code,
            "splat_{n}:
  %first_{n} = insertelement <{n} x i8> poison, i8 %first, i64 0
  %firsts_{n} = shufflevector <{n} x i8> %first_{n}, <{n} x i8> poison, <{n} x i32> zeroinitializer
  %end_{n} = insertelement <{n} x i8> poison, i8 %end, i64 0
  %ends_{n} = shufflevector <{n} x i8> %end_{n}, <{n} x i8> poison, <{n} x i32> zeroinitializer
  br label %by_{n}
by_{n}:
  %at_{n} = phi i64 [ %from, %splat_{n} ], [ %onward_{n}, %next_{n} ]
  %starts_at_{n} = getelementptr inbounds i8, ptr %bytes, i64 %at_{n}
  %starts_{n} = load <{n} x i8>, ptr %starts_at_{n}, align 1
  %stops_at_{n} = getelementptr inbounds i8, ptr %further, i64 %at_{n}
  %stops_{n} = load <{n} x i8>, ptr %stops_at_{n}, align 1
  %start_same_{n} = icmp eq <{n} x i8> %starts_{n}, %firsts_{n}
  %stop_same_{n} = icmp eq <{n} x i8> %stops_{n}, %ends_{n}
  %worth_{n} = and <{n} x i1> %start_same_{n}, %stop_same_{n}
  %any_{n} = call i1 @llvm.vector.reduce.or.v{n}i1(<{n} x i1> %worth_{n})
  br i1 %any_{n}, label %some_{n}, label %next_{n}
some_{n}:
  %few_bits_{n} = bitcast <{n} x i1> %worth_{n} to {mask}
  %bits_{n} = zext {mask} %few_bits_{n} to i64
  br label %look_{n}
look_{n}:
  %left_{n} = phi i64 [ %bits_{n}, %some_{n} ], [ %rest_{n}, %another_{n} ]
  %which_{n} = call i64 @llvm.cttz.i64(i64 %left_{n}, i1 true)
  %place_{n} = add nuw nsw i64 %at_{n}, %which_{n}
  %here_{n} = getelementptr inbounds i8, ptr %bytes, i64 %place_{n}
  %same_{n} = call i1 @fen_same_run(ptr %here_{n}, ptr %part, i64 %size)
  br i1 %same_{n}, label %found, label %another_{n}
another_{n}:
  %less_{n} = add i64 %left_{n}, -1
  %rest_{n} = and i64 %left_{n}, %less_{n}
  %none_{n} = icmp eq i64 %rest_{n}, 0
  br i1 %none_{n}, label %next_{n}, label %look_{n}
next_{n}:
  %after_{n} = add i64 %at_{n}, {n}
  %past_{n} = icmp sgt i64 %after_{n}, %last_{n}
  %onward_{n} = select i1 %past_{n}, i64 %last_{n}, i64 %after_{n}
  %done_{n} = icmp eq i64 %at_{n}, %last_{n}
  br i1 %done_{n}, label %missing, label %by_{n}
"
        );
    }
    code.push_str(
        "by_1:
  %at_1 = phi i64 [ %from, %fewer ], [ %after_1, %next_1 ]
  %here_1 = getelementptr inbounds i8, ptr %bytes, i64 %at_1
  %start_1 = load i8, ptr %here_1, align 1
  %stop_at_1 = getelementptr inbounds i8, ptr %further, i64 %at_1
  %stop_1 = load i8, ptr %stop_at_1, align 1
  %start_same_1 = icmp eq i8 %start_1, %first
  %stop_same_1 = icmp eq i8 %stop_1, %end
  %worth_1 = and i1 %start_same_1, %stop_same_1
  br i1 %worth_1, label %look_1, label %next_1
look_1:
  %same_1 = call i1 @fen_same_run(ptr %here_1, ptr %part, i64 %size)
  br i1 %same_1, label %found, label %next_1
next_1:
  %after_1 = add i64 %at_1, 1
  %done_1 = icmp eq i64 %at_1, %last
  br i1 %done_1, label %missing, label %by_1
found:
  %place = phi i64 [ %place_32, %look_32 ], [ %place_8, %look_8 ], [ %at_1, %look_1 ]
  ret i64 %place
missing:
  ret i64 -1
}
",
    );
    code
}

/// `fen_same_at(text, length, start, word, size)`: whether the `size` bytes at `word` are the
/// bytes at `text + start`, for a text of `length` bytes. It reads nothing unless
/// `start + size` is inside the text, and then only those bytes of each: eight at a time while
/// eight are left, then the last eight, four, two or one, which may overlap what's been compared.
const SAME_AT: &str =
    "define internal i1 @fen_same_at(ptr %text, i64 %length, i64 %start, ptr %word, i64 %size) #0 {
entry:
  %inside = icmp ule i64 %start, %length
  %left = sub i64 %length, %start
  %fits = icmp ule i64 %size, %left
  %ok = and i1 %inside, %fits
  br i1 %ok, label %compare, label %no
compare:
  %from = getelementptr inbounds i8, ptr %text, i64 %start
  %wide = icmp uge i64 %size, 8
  br i1 %wide, label %words, label %short
words:
  %at = phi i64 [ 0, %compare ], [ %next, %eight ]
  %next = add i64 %at, 8
  %whole = icmp ule i64 %next, %size
  br i1 %whole, label %eight, label %last
eight:
  %a_at = getelementptr inbounds i8, ptr %from, i64 %at
  %b_at = getelementptr inbounds i8, ptr %word, i64 %at
  %a = load i64, ptr %a_at, align 1
  %b = load i64, ptr %b_at, align 1
  %same = icmp eq i64 %a, %b
  br i1 %same, label %words, label %no
last:
  %end = sub i64 %size, 8
  %la_at = getelementptr inbounds i8, ptr %from, i64 %end
  %lb_at = getelementptr inbounds i8, ptr %word, i64 %end
  %la = load i64, ptr %la_at, align 1
  %lb = load i64, ptr %lb_at, align 1
  %last_same = icmp eq i64 %la, %lb
  ret i1 %last_same
short:
  %four = icmp uge i64 %size, 4
  br i1 %four, label %fours, label %tiny
fours:
  %f_end = sub i64 %size, 4
  %fa_at = getelementptr inbounds i8, ptr %from, i64 %f_end
  %fb_at = getelementptr inbounds i8, ptr %word, i64 %f_end
  %fa = load i32, ptr %from, align 1
  %fb = load i32, ptr %word, align 1
  %fa_end = load i32, ptr %fa_at, align 1
  %fb_end = load i32, ptr %fb_at, align 1
  %f_first = xor i32 %fa, %fb
  %f_last = xor i32 %fa_end, %fb_end
  %f_either = or i32 %f_first, %f_last
  %f_same = icmp eq i32 %f_either, 0
  ret i1 %f_same
tiny:
  %two = icmp uge i64 %size, 2
  br i1 %two, label %twos, label %one
twos:
  %t_end = sub i64 %size, 2
  %ta_at = getelementptr inbounds i8, ptr %from, i64 %t_end
  %tb_at = getelementptr inbounds i8, ptr %word, i64 %t_end
  %ta = load i16, ptr %from, align 1
  %tb = load i16, ptr %word, align 1
  %ta_end = load i16, ptr %ta_at, align 1
  %tb_end = load i16, ptr %tb_at, align 1
  %t_first = xor i16 %ta, %tb
  %t_last = xor i16 %ta_end, %tb_end
  %t_either = or i16 %t_first, %t_last
  %t_same = icmp eq i16 %t_either, 0
  ret i1 %t_same
one:
  %none = icmp eq i64 %size, 0
  br i1 %none, label %yes, label %single
single:
  %sa = load i8, ptr %from
  %sb = load i8, ptr %word
  %s_same = icmp eq i8 %sa, %sb
  ret i1 %s_same
yes:
  ret i1 true
no:
  ret i1 false
}
";

/// How LLVM holds a header.
pub(crate) const HEADER: &str = "[3 x i64]";

/// Makes the inline header of the 23 bytes or fewer at `%from`. More than eight are read as their
/// first and last words, which overlap, and the last shifted down to where it goes; fewer the same
/// way as halves, or as a first, middle and last byte. Nothing outside the bytes is read.
const INLINE_FROM: &str = "define internal [3 x i64] @fen_inline_from(ptr %from, i64 %n) #0 {
entry:
  %words = icmp ugt i64 %n, 8
  %bits = shl nuw nsw i64 %n, 3
  br i1 %words, label %wide, label %narrow
wide:
  %first = load i64, ptr %from, align 1
  %back = add nsw i64 %n, -8
  %last_from = getelementptr inbounds i8, ptr %from, i64 %back
  %last = load i64, ptr %last_from, align 1
  %past = sub nsw i64 0, %bits
  %down = and i64 %past, 63
  %end = lshr i64 %last, %down
  %three = icmp ugt i64 %n, 16
  br i1 %three, label %middle, label %done
middle:
  %mid_from = getelementptr inbounds i8, ptr %from, i64 8
  %mid = load i64, ptr %mid_from, align 1
  br label %done
narrow:
  %half_word = icmp uge i64 %n, 4
  br i1 %half_word, label %halves, label %bytes
halves:
  %h_first = load i32, ptr %from, align 1
  %h_back = add nsw i64 %n, -4
  %h_last_from = getelementptr inbounds i8, ptr %from, i64 %h_back
  %h_last = load i32, ptr %h_last_from, align 1
  %h_low = zext i32 %h_first to i64
  %h_high = zext i32 %h_last to i64
  %h_up = add nsw i64 %bits, -32
  %h_end = shl i64 %h_high, %h_up
  %h_word = or i64 %h_low, %h_end
  br label %done
bytes:
  %none = icmp eq i64 %n, 0
  br i1 %none, label %done, label %some
some:
  %b_first = load i8, ptr %from, align 1
  %half = lshr i64 %n, 1
  %b_mid_from = getelementptr inbounds i8, ptr %from, i64 %half
  %b_mid = load i8, ptr %b_mid_from, align 1
  %b_back = add nsw i64 %n, -1
  %b_last_from = getelementptr inbounds i8, ptr %from, i64 %b_back
  %b_last = load i8, ptr %b_last_from, align 1
  %b_low = zext i8 %b_first to i64
  %b_middle = zext i8 %b_mid to i64
  %b_high = zext i8 %b_last to i64
  %b_mid_up = shl nuw nsw i64 %half, 3
  %b_last_up = add nsw i64 %bits, -8
  %b_mid_end = shl i64 %b_middle, %b_mid_up
  %b_last_end = shl i64 %b_high, %b_last_up
  %b_two = or i64 %b_low, %b_mid_end
  %b_word = or i64 %b_two, %b_last_end
  br label %done
done:
  %one = phi i64 [ %first, %wide ], [ %first, %middle ], [ %h_word, %halves ], [ 0, %bytes ], [ %b_word, %some ]
  %two = phi i64 [ %end, %wide ], [ %mid, %middle ], [ 0, %halves ], [ 0, %bytes ], [ 0, %some ]
  %rest = phi i64 [ 0, %wide ], [ %end, %middle ], [ 0, %halves ], [ 0, %bytes ], [ 0, %some ]
  %size = shl i64 %n, 56
  %tag = or i64 %size, -9223372036854775808
  %tagged = or i64 %rest, %tag
  %h0 = insertvalue [3 x i64] poison, i64 %one, 0
  %h1 = insertvalue [3 x i64] %h0, i64 %two, 1
  %h2 = insertvalue [3 x i64] %h1, i64 %tagged, 2
  ret [3 x i64] %h2
}

";

/// Joins two inline headers whose bytes fit in one. `%b`'s words are moved up by `%a`'s bytes past
/// its last whole word, then along by its whole words. The lengths add up in the header's last
/// byte, where the tag's bit is put back.
const INLINE_JOINED: &str = "define internal [3 x i64] @fen_inline_joined([3 x i64] %a, [3 x i64] %b) #0 {
  %a0 = extractvalue [3 x i64] %a, 0
  %a1 = extractvalue [3 x i64] %a, 1
  %a2 = extractvalue [3 x i64] %a, 2
  %b0 = extractvalue [3 x i64] %b, 0
  %b1 = extractvalue [3 x i64] %b, 1
  %b2 = extractvalue [3 x i64] %b, 2
  %text = and i64 %b2, 72057594037927935
  %length_b = and i64 %b2, 9151314442816847872
  %high = lshr i64 %a2, 56
  %n = and i64 %high, 31
  %bits = shl nuw nsw i64 %n, 3
  %up = and i64 %bits, 63
  %down = xor i64 %up, 63
  %m0 = shl i64 %b0, %up
  %l1 = shl i64 %b1, %up
  %l2 = shl i64 %text, %up
  %o0 = lshr i64 %b0, 1
  %o1 = lshr i64 %b1, 1
  %c0 = lshr i64 %o0, %down
  %c1 = lshr i64 %o1, %down
  %m1 = or i64 %l1, %c0
  %m2 = or i64 %l2, %c1
  %in_first = icmp ult i64 %n, 8
  %in_last = icmp ugt i64 %n, 15
  %p0 = select i1 %in_first, i64 %m0, i64 0
  %q1 = select i1 %in_first, i64 %m1, i64 %m0
  %p1 = select i1 %in_last, i64 0, i64 %q1
  %q2 = select i1 %in_first, i64 %m2, i64 %m1
  %p2 = select i1 %in_last, i64 %m0, i64 %q2
  %r0 = or i64 %a0, %p0
  %r1 = or i64 %a1, %p1
  %bytes = or i64 %a2, %p2
  %r2 = add i64 %bytes, %length_b
  %h0 = insertvalue [3 x i64] poison, i64 %r0, 0
  %h1 = insertvalue [3 x i64] %h0, i64 %r1, 1
  %h2 = insertvalue [3 x i64] %h1, i64 %r2, 2
  ret [3 x i64] %h2
}

";

/// The most bytes a header holds itself.
const INLINE_BYTES: usize = 23;

/// What the call for a character not read in place counts for when LLVM weighs up writing the
/// function it's in into a caller, in instructions: less than nothing, by about as many as the rest
/// of `text[at]` is. Only a few of those run for any one text, so the read counts as the small step
/// it is, and a function like a parser's `skip_space`, three lines long, isn't left out as too big.
/// Much further below, a long function full of reads would count for nothing and be copied into
/// every caller.
const COUNTED_FOR_A_CHARACTER: i32 = -60;

/// A literal's header when it fits inline: its bytes, zero after the end, and `0x80 | length`
/// in byte 23.
fn inline_words(text: &str) -> Option<[u64; 3]> {
    let bytes = text.as_bytes();
    if bytes.len() > INLINE_BYTES {
        return None;
    }
    let mut packed = [0_u8; 24];
    packed.get_mut(..bytes.len())?.copy_from_slice(bytes);
    *packed.last_mut()? = 0x80 | u8::try_from(bytes.len()).ok()?;
    let word = |at: usize| -> Option<u64> {
        Some(u64::from_le_bytes(packed.get(at * 8..at * 8 + 8)?.try_into().ok()?))
    };
    Some([word(0)?, word(1)?, word(2)?])
}

impl Emit<'_, '_, '_> {
    /// One word of a header.
    pub(crate) fn header_word(&mut self, header: &str, at: u32) -> String {
        let word = self.temp();
        self.line(&format!("{word} = extractvalue {HEADER} {header}, {at}"));
        word
    }

    /// A header of three words.
    pub(crate) fn header_of(&mut self, words: [&str; 3]) -> String {
        let mut header = "poison".to_owned();
        for (at, word) in words.iter().enumerate() {
            let next = self.temp();
            self.line(&format!("{next} = insertvalue {HEADER} {header}, i64 {word}, {at}"));
            header = next;
        }
        header
    }

    /// Whether a header holds a block: byte 23's top bit is clear.
    pub(crate) fn header_in_block(&mut self, header: &str) -> String {
        let last = self.header_word(header, 2);
        let in_block = self.temp();
        self.line(&format!("{in_block} = icmp sgt i64 {last}, -1"));
        in_block
    }

    /// The block a header holds, or null for an inline one.
    pub(crate) fn header_block(&mut self, header: &str) -> String {
        let in_block = self.header_in_block(header);
        let first = self.header_word(header, 0);
        let (word, block) = (self.temp(), self.temp());
        self.line(&format!("{word} = select i1 {in_block}, i64 {first}, i64 0"));
        self.line(&format!("{block} = inttoptr i64 {word} to ptr"));
        block
    }

    /// One more owner for what a header holds: its block, if it has one.
    pub(crate) fn retain_text(&mut self, header: &str) {
        let block = self.header_block(header);
        let (none, held, done) = (self.temp(), self.label("text_held"), self.label("text_kept"));
        self.line(&format!("{none} = icmp eq ptr {block}, null"));
        self.line(&format!("br i1 {none}, label %{done}, label %{held}"));
        self.start_block(&held);
        self.retain(&block);
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
    }

    /// One owner fewer for what a header holds.
    pub(crate) fn release_text(&mut self, header: &str) {
        let block = self.header_block(header);
        self.release_quietly(&block);
    }

    /// A literal's header: inline when it fits, and otherwise its block, which lives forever.
    pub(crate) fn literal_header(&mut self, text: &str) -> String {
        if let Some([a, b, c]) = inline_words(text) {
            let [a, b, c] = [a, b, c].map(u64::cast_signed);
            return format!("[i64 {a}, i64 {b}, i64 {c}]");
        }
        let block = self.literal(text);
        let word = self.temp();
        self.line(&format!("{word} = ptrtoint ptr {block} to i64"));
        let length = text.len().to_string();
        self.header_of([&word, &length, "0"])
    }

    /// A string's block for a runtime call that takes one, and whether it was made for the call
    /// (an inline string's), so [`Self::let_go_text_block`] lets go of it after.
    pub(crate) fn text_block(&mut self, header: &str) -> (String, String) {
        let in_block = self.header_in_block(header);
        let (made, held, done) =
            (self.label("text_made"), self.label("text_block"), self.label("text_ready"));
        self.line(&format!("br i1 {in_block}, label %{held}, label %{made}"));
        self.start_block(&held);
        let first = self.header_word(header, 0);
        let kept = self.temp();
        self.line(&format!("{kept} = inttoptr i64 {first} to ptr"));
        let from_held = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&made);
        self.declare("declare ptr @fennec_text_block(i64, i64, i64) nounwind");
        let [a, b, c] = [0, 1, 2].map(|at| self.header_word(header, at));
        let new = self.temp();
        self.line(&format!("{new} = call ptr @fennec_text_block(i64 {a}, i64 {b}, i64 {c})"));
        let from_made = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let (block, owned) = (self.temp(), self.temp());
        self.line(&format!("{block} = phi ptr [ {kept}, %{from_held} ], [ {new}, %{from_made} ]"));
        self.line(&format!("{owned} = phi i1 [ false, %{from_held} ], [ true, %{from_made} ]"));
        (block, owned)
    }

    /// Lets go of a block [`Self::text_block`] made for a call.
    pub(crate) fn let_go_text_block(&mut self, block: &str, owned: &str) {
        let (made, done) = (self.label("text_made_gone"), self.label("text_gone"));
        self.line(&format!("br i1 {owned}, label %{made}, label %{done}"));
        self.start_block(&made);
        self.release_quietly(block);
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
    }

    /// A string's block with an owner of its own, for something that holds strings as blocks:
    /// a dict, or an optional.
    pub(crate) fn owned_text_block(&mut self, header: &str) -> String {
        self.declare("declare ptr @fennec_text_block(i64, i64, i64) nounwind");
        let [a, b, c] = [0, 1, 2].map(|at| self.header_word(header, at));
        let block = self.temp();
        self.line(&format!("{block} = call ptr @fennec_text_block(i64 {a}, i64 {b}, i64 {c})"));
        block
    }

    /// The header for a string's block, taking over its owner: a short string comes back inline
    /// and its block is let go of.
    pub(crate) fn text_from_block(&mut self, block: &str) -> String {
        self.declare(&format!("declare void @fennec_text_of(ptr sret({HEADER}) align 8, ptr) nounwind"));
        let place = self.place_for_text();
        self.line(&format!("call void @fennec_text_of(ptr sret({HEADER}) align 8 {place}, ptr {block})"));
        let header = self.temp();
        self.line(&format!("{header} = load {HEADER}, ptr {place}"));
        header
    }

    /// The header of a string's block of `bytes` bytes, more than 23, taking over the owner
    /// given: its address and length, as `fennec_text_of` gives for such a block, with nothing
    /// looked up.
    pub(crate) fn text_of_long_block(&mut self, block: &str, bytes: &str) -> String {
        // A build that checks proofs checks it's past 23 bytes, which a header would hold inline.
        if self.checks_proofs() {
            let short = self.temp();
            self.line(&format!("{short} = icmp ule i64 {bytes}, 23"));
            let span = self.here_span();
            self.proof_held_here(&short, "a text joined in a block is past 23 bytes", span);
        }
        let (address, first, header) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{address} = ptrtoint ptr {block} to i64"));
        self.line(&format!("{first} = insertvalue {HEADER} zeroinitializer, i64 {address}, 0"));
        self.line(&format!("{header} = insertvalue {HEADER} {first}, i64 {bytes}, 1"));
        header
    }

    /// The header for a string's block, which keeps its own owner.
    pub(crate) fn text_from_borrowed_block(&mut self, block: &str) -> String {
        self.retain(block);
        self.text_from_block(block)
    }

    /// The header for a string's block that what holds it goes on owning, with no owner of its
    /// own, for a borrowed local, which nothing lets go of (#1986). A string past 23 bytes is its
    /// block's address and length, with no call. A shorter one comes back inline from
    /// `fennec_text_of`, which lets go of the block: it's given an owner first for that.
    pub(crate) fn text_of_held_block(&mut self, block: &str) -> String {
        let (length_at, length, long) = (self.temp(), self.temp(), self.temp());
        self.line(&format!(
            "{length_at} = getelementptr inbounds i8, ptr {block}, i64 {}",
            fennec_rt::embed::layout::TEXT_BYTES
        ));
        self.line(&format!("{length} = load i64, ptr {length_at}"));
        self.line(&format!("{long} = icmp ugt i64 {length}, 23"));
        let (whole, short, held) =
            (self.label("long_text"), self.label("short_text"), self.label("text_held"));
        self.line(&format!("br i1 {long}, label %{whole}, label %{short}"));
        self.start_block(&whole);
        let address = self.temp();
        self.line(&format!("{address} = ptrtoint ptr {block} to i64"));
        let as_block = self.header_of([&address, &length, "0"]);
        let whole_in = self.current.clone();
        self.line(&format!("br label %{held}"));
        self.start_block(&short);
        let inline = self.text_from_borrowed_block(block);
        let short_in = self.current.clone();
        self.line(&format!("br label %{held}"));
        self.start_block(&held);
        let header = self.temp();
        self.line(&format!("{header} = phi {HEADER} [ {as_block}, %{whole_in} ], [ {inline}, %{short_in} ]"));
        header
    }

    /// A slot on this function's stack for a header.
    pub(crate) fn place_for_text(&mut self) -> String {
        let at = self.label("%text");
        let _ = writeln!(self.allocas, "  {at} = alloca {HEADER}");
        at
    }

    /// `part in text` for two headers, which makes no block for either.
    pub(crate) fn headers_contain(&mut self, part: &str, text: &str) -> String {
        self.declare("declare i8 @fennec_text_contains(i64, i64, i64, i64, i64, i64) nounwind");
        let place = self.place_or((text, part), "0", None, |emit, words| {
            let (found, no_place) = (emit.temp(), emit.temp());
            emit.line(&format!("{found} = call i8 @fennec_text_contains({words})"));
            emit.line(&format!("{no_place} = sext i8 {found} to i64"));
            // One or none, as -1 is no place.
            let place = emit.temp();
            emit.line(&format!("{place} = add i64 {no_place}, -1"));
            place
        });
        let found = self.temp();
        self.line(&format!("{found} = icmp sge i64 {place}, 0"));
        found
    }

    /// `text.find(part)` for two headers: the character `part` first starts at, or -1. In a text that's
    /// all ASCII that's the byte it starts at.
    pub(crate) fn headers_find(&mut self, part: &str, text: &str) -> String {
        self.declare("declare i64 @fennec_str_find_header(i64, i64, i64, i64, i64, i64) nounwind");
        let ascii = self.header_ascii(text);
        self.place_or((text, part), "0", Some(&ascii), |emit, words| {
            let at = emit.temp();
            emit.line(&format!("{at} = call i64 @fennec_str_find_header({words})"));
            at
        })
    }

    /// Where the next `separator` in a header's text starts from byte `at`, or the text's length when
    /// there's none.
    pub(crate) fn header_split_at(&mut self, text: &str, separator: &str, at: &str) -> String {
        self.declare("declare i64 @fennec_str_split_at_header(i64, i64, i64, i64, i64, i64, i64) nounwind");
        let place = self.place_or((text, separator), at, None, |emit, words| {
            let end = emit.temp();
            emit.line(&format!("{end} = call i64 @fennec_str_split_at_header({words}, i64 {at})"));
            end
        });
        let length = self.header_byte_length(text);
        let (none, end) = (self.temp(), self.temp());
        self.line(&format!("{none} = icmp slt i64 {place}, 0"));
        self.line(&format!("{end} = select i1 {none}, i64 {length}, i64 {place}"));
        end
    }

    /// Where `part` next is in a header's text from byte `from` on, in bytes, or -1: looked for here, 32
    /// places at once. A part of no bytes or more than [`fennec_rt::embed::layout::QUICK_PART`], and any where `when` is false,
    /// is what `otherwise` makes of the two headers' words, `text`'s first.
    fn place_or(
        &mut self,
        (text, part): (&str, &str),
        from: &str,
        when: Option<&str>,
        otherwise: impl FnOnce(&mut Self, &str) -> String,
    ) -> String {
        let (bytes, length) = (self.header_bytes(text), self.header_byte_length(text));
        let (looked, size) = (self.header_bytes(part), self.header_byte_length(part));
        let (past_first, mut quick) = (self.temp(), self.temp());
        self.line(&format!("{past_first} = add i64 {size}, -1"));
        self.line(&format!("{quick} = icmp ult i64 {past_first}, {}", fennec_rt::embed::layout::QUICK_PART));
        if let Some(when) = when {
            let both = self.temp();
            self.line(&format!("{both} = and i1 {quick}, {when}"));
            quick = both;
        }
        let (here, far, joined) = (self.label("place"), self.label("far_place"), self.label("placed"));
        self.line(&format!("br i1 {quick}, label %{here}, label %{far}, !prof !8"));
        self.start_block(&here);
        self.text_place_helper();
        let place = self.temp();
        self.line(&format!(
            "{place} = call i64 @fen_text_place(ptr {bytes}, i64 {length}, ptr {looked}, i64 {size}, i64 {from})"
        ));
        self.line(&format!("br label %{joined}"));
        self.start_block(&far);
        let words = [text, part].map(|header| [0, 1, 2].map(|at| self.header_word(header, at)));
        let words = words.as_flattened().iter().map(|word| format!("i64 {word}")).collect::<Vec<_>>();
        let far_place = otherwise(self, &words.join(", "));
        let far_end = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let result = self.temp();
        self.line(&format!("{result} = phi i64 [ {place}, %{here} ], [ {far_place}, %{far_end} ]"));
        result
    }

    /// Defines `@fen_text_place(bytes, length, part, size, from)`.
    fn text_place_helper(&mut self) {
        self.declare("declare i64 @llvm.cttz.i64(i64, i1)");
        self.declare("declare i1 @llvm.vector.reduce.or.v32i1(<32 x i1>)");
        self.declare("declare i1 @llvm.vector.reduce.or.v8i1(<8 x i1>)");
        self.module.add_helper("fen_same_run", SAME_RUN.to_owned());
        self.module.add_helper("fen_text_place", text_place());
    }

    /// Runs `body` with strings as blocks: each header given as its block, or a block made for
    /// it when it's inline, which is let go of after.
    pub(crate) fn on_blocks<const N: usize, R>(
        &mut self,
        values: [&str; N],
        body: impl FnOnce(&mut Self, [String; N]) -> R,
    ) -> R {
        let made = values.map(|value| self.text_block(value));
        self.made_for_body.push(made.to_vec());
        let result = body(self, made.clone().map(|(block, _)| block));
        self.made_for_body.pop();
        for (block, owned) in &made {
            self.let_go_text_block(block, owned);
        }
        result
    }

    /// A string's new block, owned once, as a string value: its header, taking over the owner.
    pub(crate) fn text_value(&mut self, block: &str) -> String {
        self.text_from_block(block)
    }

    /// `==` on two optional strings held as headers, all zero for `None`: the same words are equal,
    /// a `None` equals only a `None`, and two strings compare as strings do.
    pub(crate) fn same_maybe_headers(&mut self, a: &str, b: &str) -> String {
        let (mut same_words, mut words_of_a, mut words_of_b) =
            ("true".to_owned(), "0".to_owned(), "0".to_owned());
        for at in 0..3 {
            let (x, y) = (self.header_word(a, at), self.header_word(b, at));
            let (equal, all, any_a, any_b) = (self.temp(), self.temp(), self.temp(), self.temp());
            self.line(&format!("{equal} = icmp eq i64 {x}, {y}"));
            self.line(&format!("{all} = and i1 {same_words}, {equal}"));
            self.line(&format!("{any_a} = or i64 {words_of_a}, {x}"));
            self.line(&format!("{any_b} = or i64 {words_of_b}, {y}"));
            (same_words, words_of_a, words_of_b) = (all, any_a, any_b);
        }
        let (none_a, none_b, either, decided) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{none_a} = icmp eq i64 {words_of_a}, 0"));
        self.line(&format!("{none_b} = icmp eq i64 {words_of_b}, 0"));
        self.line(&format!("{either} = or i1 {none_a}, {none_b}"));
        self.line(&format!("{decided} = or i1 {same_words}, {either}"));
        let (quick, texts, joined) =
            (self.label("maybe_text_decided"), self.label("maybe_texts"), self.label("maybe_text_compared"));
        self.line(&format!("br i1 {decided}, label %{quick}, label %{texts}"));
        self.start_block(&texts);
        let same = self.same_headers(a, b);
        let texts_end = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&quick);
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let result = self.temp();
        self.line(&format!("{result} = phi i1 [ {same_words}, %{quick} ], [ {same}, %{texts_end} ]"));
        result
    }

    /// Whether two headers hold the same text. Equal strings always have the same form, so two
    /// inline ones are equal exactly when their words are, and only two blocks need comparing.
    pub(crate) fn same_headers(&mut self, a: &str, b: &str) -> String {
        // A literal that fits is inline, so only an inline string with the same words equals it.
        if a.starts_with("[i64") || b.starts_with("[i64") {
            let mut same = "true".to_owned();
            for at in 0..3 {
                let (x, y) = (self.header_word(a, at), self.header_word(b, at));
                let (equal, all) = (self.temp(), self.temp());
                self.line(&format!("{equal} = icmp eq i64 {x}, {y}"));
                self.line(&format!("{all} = and i1 {same}, {equal}"));
                same = all;
            }
            return same;
        }
        let (a_block, b_block) = (self.header_in_block(a), self.header_in_block(b));
        let both = self.temp();
        self.line(&format!("{both} = and i1 {a_block}, {b_block}"));
        let (blocks, words, done) =
            (self.label("text_blocks"), self.label("text_words"), self.label("text_compared"));
        self.line(&format!("br i1 {both}, label %{blocks}, label %{words}"));
        self.start_block(&words);
        let mut same = "true".to_owned();
        for at in 0..3 {
            let (x, y, equal, all) =
                (self.header_word(a, at), self.header_word(b, at), self.temp(), self.temp());
            self.line(&format!("{equal} = icmp eq i64 {x}, {y}"));
            self.line(&format!("{all} = and i1 {same}, {equal}"));
            same = all;
        }
        let words_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&blocks);
        let (x, y) = (self.header_word(a, 0), self.header_word(b, 0));
        let (x_block, y_block) = (self.temp(), self.temp());
        self.line(&format!("{x_block} = inttoptr i64 {x} to ptr"));
        self.line(&format!("{y_block} = inttoptr i64 {y} to ptr"));
        let compared = self.same_text(BinOp::Eq, (&x_block, &y_block));
        let blocks_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let result = self.temp();
        self.line(&format!("{result} = phi i1 [ {same}, %{words_end} ], [ {compared}, %{blocks_end} ]"));
        result
    }

    /// An operator on two strings held as headers.
    pub(crate) fn header_binary(&mut self, op: BinOp, (a, b): (&str, &str)) -> Result<String, String> {
        match op {
            BinOp::Eq | BinOp::NotEq => {
                let same = self.same_headers(a, b);
                if op == BinOp::Eq {
                    return Ok(same);
                }
                let differs = self.temp();
                self.line(&format!("{differs} = xor i1 {same}, true"));
                Ok(differs)
            }
            BinOp::Add => Ok(self.header_concat(a, b, Room::Exact)),
            BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                let cc = match op {
                    BinOp::Lt => "slt",
                    BinOp::LtEq => "sle",
                    BinOp::Gt => "sgt",
                    _ => "sge",
                };
                let (ordering, result) = (self.header_order(a, b), self.temp());
                self.line(&format!("{result} = icmp {cc} i64 {ordering}, 0"));
                Ok(result)
            }
            _ => self.on_blocks([a, b], |emit, [x, y]| emit.string_binary(op, (&x, &y))),
        }
    }

    /// What's known of a string held as this header. A build that checks proofs asks the string
    /// itself whether it's the one character it's known to be.
    pub(crate) fn known_text(
        &mut self,
        operand: &fennec_ir::Operand,
        header: &str,
        span: fennec_syntax::Span,
    ) -> Known {
        if !self.known.is_character(operand) {
            return Known::Nothing;
        }
        if self.checks_proofs() {
            let (characters, other) = (self.header_chars(header), self.temp());
            self.line(&format!("{other} = icmp ne i64 {characters}, 1"));
            self.proof_held(&other, "a string is one character", span);
        }
        Known::Character
    }

    /// An operator on two strings of one character each. A character's bytes are all in its first
    /// word, zero after them, so that says whether two are the same. Read from the first byte on,
    /// it says which comes first too, and beside an ASCII one, so does the word as it is.
    pub(crate) fn character_binary(
        &mut self,
        op: BinOp,
        (a, b): (&str, &str),
        either_ascii: bool,
    ) -> Result<String, String> {
        let (cc, orders) = match op {
            BinOp::Eq => ("eq", false),
            BinOp::NotEq => ("ne", false),
            BinOp::Lt => ("ult", true),
            BinOp::LtEq => ("ule", true),
            BinOp::Gt => ("ugt", true),
            BinOp::GtEq => ("uge", true),
            _ => return self.header_binary(op, (a, b)),
        };
        let [mut x, mut y] = [a, b].map(|header| self.header_word(header, 0));
        if orders && !either_ascii {
            self.declare("declare i64 @llvm.bswap.i64(i64)");
            [x, y] = [x, y].map(|word| {
                let from_first = self.temp();
                self.line(&format!("{from_first} = call i64 @llvm.bswap.i64(i64 {word})"));
                from_first
            });
        }
        let result = self.temp();
        self.line(&format!("{result} = icmp {cc} i64 {x}, {y}"));
        Ok(result)
    }

    /// A value from where something holds a string as a block, as a string value: a header
    /// with an owner of its own (the third half says it has one), or the value as it is.
    pub(crate) fn as_header(&mut self, kind: &Kind, value: &str) -> (Kind, String, bool) {
        if *kind == Kind::TextBlock {
            return (Kind::Str, self.text_from_borrowed_block(value), true);
        }
        (kind.clone(), value.to_owned(), false)
    }

    /// `a == b` or `a != b` where a side may be an optional string's header, which is all zero for
    /// `None`: two `None`s are the same, a `None` is like no string, and two strings compare as
    /// strings. A `None`'s zero words read as a block at address 0, so the texts are compared only
    /// when neither side is one.
    pub(crate) fn maybe_text_binary(
        &mut self,
        op: BinOp,
        (a, a_optional): (&str, bool),
        (b, b_optional): (&str, bool),
    ) -> String {
        let a_none = if a_optional { self.header_is_none(a) } else { "false".to_owned() };
        let b_none = if b_optional { self.header_is_none(b) } else { "false".to_owned() };
        let (both, either) = (self.temp(), self.temp());
        self.line(&format!("{both} = and i1 {a_none}, {b_none}"));
        self.line(&format!("{either} = or i1 {a_none}, {b_none}"));
        let (texts, done) = (self.label("maybe_texts"), self.label("maybe_compared"));
        let start = self.current.clone();
        self.line(&format!("br i1 {either}, label %{done}, label %{texts}"));
        self.start_block(&texts);
        let same = self.same_headers(a, b);
        let texts_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let equal = self.temp();
        self.line(&format!("{equal} = phi i1 [ {both}, %{start} ], [ {same}, %{texts_end} ]"));
        if op == BinOp::Eq {
            return equal;
        }
        let differs = self.temp();
        self.line(&format!("{differs} = xor i1 {equal}, true"));
        differs
    }

    /// Whether an optional string's header is `None`: all zero, which no string is.
    pub(crate) fn header_is_none(&mut self, header: &str) -> String {
        let (first, last) = (self.header_word(header, 0), self.header_word(header, 2));
        let (both, none) = (self.temp(), self.temp());
        self.line(&format!("{both} = or i64 {first}, {last}"));
        self.line(&format!("{none} = icmp eq i64 {both}, 0"));
        none
    }

    /// An inline header's length in bytes: what byte 23 holds below its top bit.
    pub(crate) fn inline_length(&mut self, header: &str) -> String {
        let last = self.header_word(header, 2);
        let (shifted, length) = (self.temp(), self.temp());
        self.line(&format!("{shifted} = lshr i64 {last}, 56"));
        self.line(&format!("{length} = and i64 {shifted}, 127"));
        length
    }

    /// `a + b`: done in place in the words when both are inline and the result fits, and
    /// otherwise as one text made with `room` for both, with nothing boxed first.
    fn header_concat(&mut self, a: &str, b: &str, room: Room) -> String {
        let (a_block, b_block) = (self.header_in_block(a), self.header_in_block(b));
        let (a_length, b_length) = (self.inline_length(a), self.inline_length(b));
        let (either, total, fits, quick) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{either} = or i1 {a_block}, {b_block}"));
        self.line(&format!("{total} = add i64 {a_length}, {b_length}"));
        self.line(&format!("{fits} = icmp ule i64 {total}, 23"));
        let inline = self.temp();
        self.line(&format!("{inline} = xor i1 {either}, true"));
        self.line(&format!("{quick} = and i1 {inline}, {fits}"));
        let (words, runtime, done) =
            (self.label("concat_words"), self.label("concat_runtime"), self.label("concat_done"));
        self.line(&format!("br i1 {quick}, label %{words}, label %{runtime}"));
        self.start_block(&words);
        let joined_words = self.inline_joined(a, b);
        let words_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&runtime);
        let joined = self.joined_texts(&[a, b], room);
        let runtime_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let result = self.temp();
        self.line(&format!(
            "{result} = phi {HEADER} [ {joined_words}, %{words_end} ], [ {joined}, %{runtime_end} ]"
        ));
        result
    }

    /// `text += more` on a local that owns its string: a string in a block grows in place when
    /// nothing else holds it and it has room. One held inline is joined, with room for as much again
    /// if it no longer fits in a header: what's added to once mostly is again.
    pub(crate) fn header_append(
        &mut self,
        dest: fennec_ir::LocalId,
        a: &str,
        b: &str,
        known: Known,
    ) -> Result<(), String> {
        let in_block = self.header_in_block(a);
        let (grow, join, done) =
            (self.label("append_grow"), self.label("append_join"), self.label("append_done"));
        self.line(&format!("br i1 {in_block}, label %{grow}, label %{join}"));
        self.start_block(&grow);
        let first = self.header_word(a, 0);
        let block = self.temp();
        self.line(&format!("{block} = inttoptr i64 {first} to ptr"));
        let grown = self.append_header_known(&block, b, known);
        let (length_at, length, address) = (self.temp(), self.temp(), self.temp());
        self.line(&format!(
            "{length_at} = getelementptr inbounds i8, ptr {grown}, i64 {}",
            fennec_rt::embed::layout::TEXT_BYTES
        ));
        self.line(&format!("{length} = load i64, ptr {length_at}"));
        self.line(&format!("{address} = ptrtoint ptr {grown} to i64"));
        let header = self.header_of([&address, &length, "0"]);
        let slot = self.slot(dest);
        self.line(&format!("store {HEADER} {header}, ptr {slot}"));
        self.line(&format!("br label %{done}"));
        self.start_block(&join);
        let joined = self.header_concat(a, b, Room::ToGrow);
        self.assign(dest, &joined)?;
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        Ok(())
    }

    /// `text_plain_end(text, at)` and `text_escape_at(text, at)`: from byte `at`, the first byte a
    /// JSON reader or writer has to look at, or the text's length. Reading, that's `"`, `\\` or a
    /// control character; writing, it's those, DEL, and any 194, which starts the C1 controls.
    /// Each is one tight loop over the bytes where they are.
    pub(crate) fn text_scan(
        &mut self,
        dest: fennec_ir::LocalId,
        name: &str,
        args: &[fennec_ir::Operand],
    ) -> Result<(), String> {
        let (text, _) = self.operand(args.first().ok_or("no text")?)?;
        let (from, _) = self.operand(args.get(1).ok_or("no place")?)?;
        let length = self.header_byte_length(&text);
        let bytes = self.header_bytes(&text);
        let before = self.current.clone();
        let (head, body, done) = (self.label("scan"), self.label("scan_byte"), self.label("scanned"));
        let (at, more, next) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("br label %{head}"));
        self.start_block(&head);
        self.line(&format!("{at} = phi i64 [ {from}, %{before} ], [ {next}, %{body} ]"));
        self.line(&format!("{more} = icmp ult i64 {at}, {length}"));
        let check = self.label("scan_check");
        self.line(&format!("br i1 {more}, label %{check}, label %{done}"));
        self.start_block(&check);
        let (place, byte, control, quote, slash, special) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{place} = getelementptr inbounds i8, ptr {bytes}, i64 {at}"));
        self.line(&format!("{byte} = load i8, ptr {place}"));
        self.line(&format!("{control} = icmp ult i8 {byte}, 32"));
        self.line(&format!("{quote} = icmp eq i8 {byte}, 34"));
        self.line(&format!("{slash} = icmp eq i8 {byte}, 92"));
        let (some, either) = (self.temp(), self.temp());
        self.line(&format!("{some} = or i1 {control}, {quote}"));
        self.line(&format!("{either} = or i1 {some}, {slash}"));
        if name == "intrinsics.text_escape_at" {
            let (delete, wide, more_special) = (self.temp(), self.temp(), self.temp());
            self.line(&format!("{delete} = icmp eq i8 {byte}, 127"));
            self.line(&format!("{wide} = icmp eq i8 {byte}, -62"));
            self.line(&format!("{more_special} = or i1 {delete}, {wide}"));
            self.line(&format!("{special} = or i1 {either}, {more_special}"));
        } else {
            self.line(&format!("{special} = or i1 {either}, false"));
        }
        self.line(&format!("br i1 {special}, label %{done}, label %{body}"));
        self.start_block(&body);
        self.line(&format!("{next} = add i64 {at}, 1"));
        self.line(&format!("br label %{head}"));
        self.start_block(&done);
        self.assign(dest, &at)
    }

    /// `text_same_at(text, start, word)`: whether `text`'s bytes from byte `start` begin with all
    /// of `word`'s. `False` when `start` is below 0 or `word` would run past the text's end, which
    /// is checked once, before any byte is read. Then the bytes are compared where they are,
    /// eight at a time, with no call: a JSON field's name is a few bytes, and a call to the
    /// runtime's `fennec_str_same_at` costs more than comparing them.
    pub(crate) fn text_same_at(
        &mut self,
        dest: fennec_ir::LocalId,
        args: &[fennec_ir::Operand],
    ) -> Result<(), String> {
        let (text, _) = self.operand(args.first().ok_or("no text")?)?;
        let (start, _) = self.operand(args.get(1).ok_or("no place")?)?;
        let (word, _) = self.operand(args.get(2).ok_or("no word")?)?;
        let (length, bytes) = (self.header_byte_length(&text), self.header_bytes(&text));
        let (size, word_bytes) = (self.header_byte_length(&word), self.header_bytes(&word));
        self.module.add_helper("fen_same_at", SAME_AT.to_owned());
        let same = self.temp();
        self.line(&format!(
            "{same} = call i1 @fen_same_at(ptr {bytes}, i64 {length}, i64 {start}, ptr {word_bytes}, i64 {size})"
        ));
        self.assign(dest, &same)
    }

    /// Where a header's text starts: in its block, or in a copy of the header on the stack.
    pub(crate) fn header_bytes(&mut self, header: &str) -> String {
        let in_block = self.header_in_block(header);
        let place = self.place_for_text();
        self.line(&format!("store {HEADER} {header}, ptr {place}"));
        let first = self.header_word(header, 0);
        let (block, text, bytes) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{block} = inttoptr i64 {first} to ptr"));
        self.line(&format!("{text} = getelementptr i8, ptr {block}, i64 {}", crate::emit::TEXT_START));
        self.line(&format!("{bytes} = select i1 {in_block}, ptr {text}, ptr {place}"));
        bytes
    }

    /// A header's length in bytes, from its block or from byte 23.
    pub(crate) fn header_byte_length(&mut self, header: &str) -> String {
        let in_block = self.header_in_block(header);
        let (inline, held) = (self.inline_length(header), self.header_word(header, 1));
        let length = self.temp();
        self.line(&format!("{length} = select i1 {in_block}, i64 {held}, i64 {inline}"));
        length
    }

    /// `str.byte_len` and `str.char_at_byte` on a header: a character is made inline from its
    /// bytes, with no block and nothing to count.
    pub(crate) fn header_by_bytes(
        &mut self,
        dest: fennec_ir::LocalId,
        name: &str,
        args: &[fennec_ir::Operand],
        text: &str,
    ) -> Result<(), String> {
        if name == "str.byte_len" {
            let length = self.header_byte_length(text);
            return self.assign(dest, &length);
        }
        if name == "str.is_ascii" {
            let ascii = self.header_ascii(text);
            return self.assign(dest, &ascii);
        }
        let (byte, _) = self.operand(args.get(1).ok_or("no argument")?)?;
        // Whether the whole text is ASCII, which a loop over it works out once: each character is
        // then its byte, with nothing to test.
        let whole_ascii = match args.get(2) {
            Some(ascii) => self.operand(ascii)?.0,
            None => self.header_ascii(text),
        };
        let start = self.header_bytes(text);
        let lead_at = self.temp();
        self.line(&format!("{lead_at} = getelementptr inbounds i8, ptr {start}, i64 {byte}"));
        let header = self.char_header_at(&lead_at, Some(&whole_ascii));
        self.assign(dest, &header)
    }

    /// The character whose first byte is at `lead_at`, as an inline header: one byte for ASCII,
    /// up to four otherwise. What follows the last character is never read.
    pub(crate) fn char_header_at(&mut self, lead_at: &str, whole_ascii: Option<&str>) -> String {
        let lead = self.temp();
        self.line(&format!("{lead} = load i8, ptr {lead_at}"));
        // An ASCII character is its byte, with byte 23 saying one byte. It's joined whole with a
        // wider one's header, so a loop that steps by its length steps by one over ASCII text.
        let (plain, wide) = (self.temp(), self.temp());
        self.line(&format!("{plain} = icmp sge i8 {lead}, 0"));
        self.line(&format!("{wide} = zext i8 {lead} to i64"));
        let ascii_header = self.header_of([&wide, "0", "-9151314442816847872"]);
        let (other, done) = (self.label("char_other"), self.label("char_done"));
        let mut ascii_ends = vec![self.current.clone()];
        if let Some(whole) = whole_ascii {
            let each = self.label("char_lead");
            self.line(&format!("br i1 {whole}, label %{done}, label %{each}"));
            self.start_block(&each);
            ascii_ends.push(each);
        }
        self.line(&format!("br i1 {plain}, label %{done}, label %{other}"));
        self.start_block(&other);
        let bytes = self.wide_char(lead_at);
        let wider = self.char_header(&bytes);
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let header = self.temp();
        let from_ascii: Vec<String> =
            ascii_ends.iter().map(|end| format!("[ {ascii_header}, %{end} ]")).collect();
        self.line(&format!("{header} = phi {HEADER} {}, [ {wider}, %{other} ]", from_ascii.join(", ")));
        header
    }

    /// The header of one character, from its bytes as a number, the first lowest: how many there
    /// are comes from the first, as UTF-8 says it. Made from the bytes alone, a test of it against
    /// a character comes down to comparing them, with nothing left to say how long it is.
    fn char_header(&mut self, bytes: &str) -> String {
        let (lead, two, three, four, plain) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{lead} = and i64 {bytes}, 255"));
        self.line(&format!("{two} = icmp ult i64 {lead}, 192"));
        self.line(&format!("{three} = icmp ult i64 {lead}, 224"));
        self.line(&format!("{four} = icmp ult i64 {lead}, 240"));
        let tag = |length: i64| i64::MIN | (length << 56);
        let (size_four, size_three, size_two, last) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{size_four} = select i1 {four}, i64 {}, i64 {}", tag(3), tag(4)));
        self.line(&format!("{size_three} = select i1 {three}, i64 {}, i64 {size_four}", tag(2)));
        self.line(&format!("{size_two} = select i1 {two}, i64 {}, i64 {size_three}", tag(1)));
        self.line(&format!("{plain} = icmp ult i64 {bytes}, 128"));
        self.line(&format!("{last} = select i1 {plain}, i64 {}, i64 {size_two}", tag(1)));
        self.header_of([bytes, "0", &last])
    }

    /// The bytes of the character at `lead_at`, which isn't ASCII, as [`Self::char_header`] takes
    /// them.
    fn wide_char(&mut self, lead_at: &str) -> String {
        self.char_wide_helper();
        let bytes = self.temp();
        self.line(&format!("{bytes} = call preserve_mostcc i64 @fen_char_wide(ptr {lead_at})"));
        bytes
    }

    /// Defines `@fen_char_elsewhere(a, b, c, at, from, to)`: the bytes of character `at` of the text
    /// with this header, as [`Self::char_header`] takes them, for one that isn't simply a byte of
    /// ASCII: walked to in a block, and read by the runtime in a short text. The runtime also
    /// records the failure for an index outside the text, at `from` to `to` in the source, and that
    /// gives -1.
    ///
    /// It's called rather than written in, so what a function has of its own for `text[at]` is the
    /// quick read and little else, and LLVM can write a small function that reads a character into
    /// its callers. It keeps its caller's registers, so reading ASCII in a loop pays nothing for it.
    fn char_elsewhere_helper(&mut self) {
        use fennec_rt::embed::layout::{TEXT, TEXT_BYTES, TEXT_CHARS};
        self.char_index_helper();
        self.declare("declare i64 @fennec_str_index_char(i64, i64, i64, i64, i64, i64) nounwind");
        // Text that's all ASCII is one run from its start, made here before anything's called, as a
        // text read while it grows, or from its end, comes here each time. With threads its counts
        // are asked before this is called, so it never needs a run.
        let all_ascii = if self.module.threads {
            String::new()
        } else {
            let keep = Self::keep_run(["0", "0", "%whole"]);
            format!(
                "  %text = inttoptr i64 %a to ptr
  %bytes_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_BYTES}
  %bytes = load i64, ptr %bytes_at
  %chars_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_CHARS}
  %chars = load i64, ptr %chars_at
  %negative = icmp slt i64 %at, 0
  %from_end = add i64 %at, %chars
  %char = select i1 %negative, i64 %from_end, i64 %at
  %inside = icmp ult i64 %char, %chars
  %all_ascii = icmp eq i64 %bytes, %chars
  %its_byte = and i1 %all_ascii, %inside
  br i1 %its_byte, label %every, label %mixed
every:
  %whole = call i64 @llvm.umin.i64(i64 %chars, i64 {})
{keep}  %body = getelementptr inbounds i8, ptr %text, i64 {TEXT}
  %byte_at = getelementptr inbounds i8, ptr %body, i64 %char
  %byte = load i8, ptr %byte_at
  %wide = zext i8 %byte to i64
  ret i64 %wide
mixed:
",
                u32::MAX
            )
        };
        self.module.add_helper(
            "fen_char_elsewhere",
            format!("define internal preserve_mostcc i64 @fen_char_elsewhere(i64 %a, i64 %b, i64 %c, i64 %at, i64 %from, i64 %to) #0 noinline {{
entry:
  %in_block = icmp sge i64 %c, 0
  br i1 %in_block, label %walk, label %runtime
walk:
{all_ascii}  %walked = call preserve_mostcc i64 @fen_char_index(i64 %a, i64 %b, i64 %c, i64 %at)
  %found = icmp sge i64 %walked, 0
  br i1 %found, label %there, label %runtime
there:
  ret i64 %walked
runtime:
  %said = call i64 @fennec_str_index_char(i64 %a, i64 %b, i64 %c, i64 %at, i64 %from, i64 %to)
  ret i64 %said
}}

"),
        );
    }

    /// Defines `@fen_char_index(a, b, c, at)`: the bytes of character `at` of the text with this
    /// header, as [`Self::char_header`] takes them, or -1 for one outside it, and for any of a text
    /// held inline, which the runtime reads. It's called only for text in a block, for an index from
    /// the end or a character outside the block's run of ASCII, and leaves the run where reading in
    /// order goes next: starting at an ASCII character, or after a wider one. It keeps its caller's
    /// registers, so reading ASCII in a loop pays nothing for it. It takes what the runtime takes,
    /// where the runtime takes it.
    fn char_index_helper(&mut self) {
        use fennec_rt::embed::layout::{TEXT, TEXT_CHARS};
        self.char_place_helper();
        self.char_wide_helper();
        self.char_run_helper();
        self.declare("declare i8 @llvm.ctlz.i8(i8, i1)");
        self.module.add_helper(
            "fen_char_index",
            format!(
                "define internal preserve_mostcc i64 @fen_char_index(i64 %a, i64 %b, i64 %c, i64 %at) #0 noinline {{
entry:
  %in_block = icmp sge i64 %c, 0
  br i1 %in_block, label %block, label %outside
block:
  %text = inttoptr i64 %a to ptr
  %chars_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_CHARS}
  %chars = load i64, ptr %chars_at
  %negative = icmp slt i64 %at, 0
  %from_end = add i64 %at, %chars
  %char = select i1 %negative, i64 %from_end, i64 %at
  %found = icmp ult i64 %char, %chars
  br i1 %found, label %inside, label %outside
inside:
  %place = call i64 @fen_char_place(ptr %text, i64 %char)
  %body = getelementptr inbounds i8, ptr %text, i64 {TEXT}
  %lead_at = getelementptr inbounds i8, ptr %body, i64 %place
  %lead = load i8, ptr %lead_at
  %plain = icmp sge i8 %lead, 0
  br i1 %plain, label %ascii, label %wide
ascii:
  call preserve_mostcc void @fen_char_run(ptr %text, i64 %char, i64 %place)
  %byte = zext i8 %lead to i64
  ret i64 %byte
wide:
  %flipped = xor i8 %lead, -1
  %ones = call i8 @llvm.ctlz.i8(i8 %flipped, i1 false)
  %width = zext i8 %ones to i64
  %after = add i64 %place, %width
  %next = add i64 %char, 1
  call preserve_mostcc void @fen_char_run(ptr %text, i64 %next, i64 %after)
  %bytes = call preserve_mostcc i64 @fen_char_wide(ptr %lead_at)
  ret i64 %bytes
outside:
  ret i64 -1
}}

"
            ),
        );
    }

    /// Defines `@fen_char_wide(lead_at)`: the bytes of the character of two to four at `lead_at`, as
    /// a number, the first lowest. It's called
    /// rather than written in, and keeps its caller's registers, so a loop reading text that's
    /// mostly ASCII pays nothing for it.
    fn char_wide_helper(&mut self) {
        self.module.add_helper(
            "fen_char_wide",
            "define internal preserve_mostcc i64 @fen_char_wide(ptr %at) #0 noinline {
entry:
  %lead = load i8, ptr %at
  %four = icmp uge i8 %lead, -16
  br i1 %four, label %whole, label %fewer
whole:
  %all = load i32, ptr %at, align 1
  %all_wide = zext i32 %all to i64
  ret i64 %all_wide
fewer:
  %first = zext i8 %lead to i64
  %one = icmp ult i8 %lead, -64
  br i1 %one, label %alone, label %pair
alone:
  ret i64 %first
pair:
  %second_at = getelementptr inbounds i8, ptr %at, i64 1
  %second = load i8, ptr %second_at
  %second_wide = zext i8 %second to i64
  %second_high = shl nuw nsw i64 %second_wide, 8
  %both = or disjoint i64 %first, %second_high
  %three = icmp uge i8 %lead, -32
  br i1 %three, label %more, label %two
two:
  ret i64 %both
more:
  %third_at = getelementptr inbounds i8, ptr %at, i64 2
  %third = load i8, ptr %third_at
  %third_wide = zext i8 %third to i64
  %third_high = shl nuw nsw i64 %third_wide, 16
  %three_said = or disjoint i64 %both, %third_high
  ret i64 %three_said
}

"
            .to_owned(),
        );
    }

    /// Whether an inline header's text is all ASCII, so its length counts its characters.
    pub(crate) fn inline_ascii(&mut self, header: &str) -> String {
        let [a, b, c] = [0, 1, 2].map(|at| self.header_word(header, at));
        let (low, both, all, high, plain) = (self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{low} = and i64 {c}, 72057594037927935"));
        self.line(&format!("{both} = or i64 {a}, {b}"));
        self.line(&format!("{all} = or i64 {both}, {low}"));
        self.line(&format!("{high} = and i64 {all}, -9187201950435737472"));
        self.line(&format!("{plain} = icmp eq i64 {high}, 0"));
        plain
    }

    /// How many characters an inline header's text has: its bytes but the ones that go on a
    /// character, `10xxxxxx` in UTF-8, counted a word at a time. Its bytes are zero after its
    /// length, and the last word's top byte, its tag, is left out.
    pub(crate) fn inline_chars(&mut self, header: &str, length: &str) -> String {
        self.declare("declare i64 @llvm.ctpop.i64(i64)");
        let mut chars = length.to_owned();
        for at in 0..3 {
            let mut word = self.header_word(header, at);
            if at == 2 {
                let cleared = self.temp();
                self.line(&format!("{cleared} = and i64 {word}, 72057594037927935"));
                word = cleared;
            }
            let (shifted, not_six, high, on, count, left) =
                (self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
            self.line(&format!("{shifted} = shl i64 {word}, 1"));
            self.line(&format!("{not_six} = xor i64 {shifted}, -1"));
            self.line(&format!("{high} = and i64 {word}, {not_six}"));
            self.line(&format!("{on} = and i64 {high}, -9187201950435737472"));
            self.line(&format!("{count} = call i64 @llvm.ctpop.i64(i64 {on})"));
            self.line(&format!("{left} = sub i64 {chars}, {count}"));
            chars = left;
        }
        chars
    }

    /// `block += more`, taking over the block's owner: an inline `more` is copied straight in
    /// when the block is alone and has room, its characters counted where they are, and anything
    /// else goes as [`Self::append_text`] does.
    pub(crate) fn append_header(&mut self, block: &str, more: &str) -> String {
        self.append_header_known(block, more, Known::Nothing)
    }

    /// [`Self::append_header`], with what's known of `more`: when that's anything, nothing tests
    /// whether it's inline, and its characters aren't counted.
    pub(crate) fn append_header_known(&mut self, block: &str, more: &str, known: Known) -> String {
        use fennec_rt::embed::layout::{TEXT_BYTES, TEXT_CHARS, TEXT_ROOM};
        let in_block = if known == Known::Nothing { self.header_in_block(more) } else { "false".to_owned() };
        let more_length = self.inline_length(more);
        let at = |emit: &mut Self, offset: i32| emit.offset(block, offset.unsigned_abs());
        let alone = self.alone(block);
        let simple = self.temp();
        self.line(&format!("{simple} = xor i1 {in_block}, true"));
        let (length_at, room_at) = (at(self, TEXT_BYTES), at(self, TEXT_ROOM));
        let (length, room, total, fits, ok, quick) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{length} = load i64, ptr {length_at}"));
        self.text_room(&room, &room_at);
        self.line(&format!("{total} = add i64 {length}, {more_length}"));
        self.line(&format!("{fits} = icmp ule i64 {total}, {room}"));
        self.line(&format!("{ok} = and i1 {alone}, {fits}"));
        self.line(&format!("{quick} = and i1 {ok}, {simple}"));
        let (copy, slow, done) =
            (self.label("append_copy"), self.label("append_slow"), self.label("append_done"));
        self.line(&format!("br i1 {quick}, label %{copy}, label %{slow}, !prof !8"));
        self.start_block(&copy);
        self.declare("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)");
        let (start, to) = (self.offset(block, crate::emit::TEXT_START), self.temp());
        self.line(&format!("{to} = getelementptr inbounds i8, ptr {start}, i64 {length}"));
        // With a header's worth of room past the end, its three words go in whole, or the one a
        // character is in. An inline header is zero after its bytes, so with byte 23 cleared the
        // block stays zero after its end, as the runtime's sorting and hashing expect.
        let (past, roomy) = (self.temp(), self.temp());
        let words_in = if known == Known::Character { 1 } else { 3 };
        self.line(&format!("{past} = add i64 {length}, {}", words_in * 8));
        self.line(&format!("{roomy} = icmp ule i64 {past}, {room}"));
        let (words, bytes, copied) =
            (self.label("append_words"), self.label("append_bytes"), self.label("append_copied"));
        self.line(&format!("br i1 {roomy}, label %{words}, label %{bytes}, !prof !8"));
        self.start_block(&words);
        for at in 0..words_in {
            let (mut word, word_at) = (self.header_word(more, at), self.temp());
            if at == 2 {
                let cleared = self.temp();
                self.line(&format!("{cleared} = and i64 {word}, 72057594037927935"));
                word = cleared;
            }
            self.line(&format!("{word_at} = getelementptr inbounds i8, ptr {to}, i64 {}", at * 8));
            self.line(&format!("store i64 {word}, ptr {word_at}, align 1"));
        }
        self.line(&format!("br label %{copied}"));
        self.start_block(&bytes);
        let place = self.place_for_text();
        self.line(&format!("store {HEADER} {more}, ptr {place}"));
        self.small_copy(&to, &place, &more_length);
        self.line(&format!("br label %{copied}"));
        self.start_block(&copied);
        self.line(&format!("store i64 {total}, ptr {length_at}"));
        let chars_at = at(self, TEXT_CHARS);
        let counted = match known {
            Known::Nothing => self.inline_chars(more, &more_length),
            Known::Ascii => more_length.clone(),
            Known::Character => "1".to_owned(),
        };
        let (chars, more_chars) = (self.temp(), self.temp());
        self.line(&format!("{chars} = load i64, ptr {chars_at}"));
        self.line(&format!("{more_chars} = add i64 {chars}, {counted}"));
        self.line(&format!("store i64 {more_chars}, ptr {chars_at}"));
        let copy_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&slow);
        // An inline `more` with no room for it is joined in a new block with room to double,
        // as the runtime would, rather than boxed to be handed to it.
        let (boxed, grow) = (self.label("append_block"), self.label("append_grow"));
        self.line(&format!("br i1 {in_block}, label %{boxed}, label %{grow}"));
        self.start_block(&grow);
        let made = self.grown_text(block, more);
        let grow_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&boxed);
        let grown = self.on_blocks([more], |emit, [more]| emit.append_text(block, &more));
        let slow_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let result = self.temp();
        self.line(&format!(
            "{result} = phi ptr [ {block}, %{copy_end} ], [ {made}, %{grow_end} ], [ {grown}, %{slow_end} ]"
        ));
        result
    }

    /// `block + more` in a new block with room for twice as much, as the runtime grows a text
    /// with no room left: the block's bytes and then `more`'s are copied in, and the block's
    /// owner is let go of, as `+=` takes it over. What follows the bytes stays zero.
    fn grown_text(&mut self, block: &str, more: &str) -> String {
        use fennec_rt::embed::layout::{TEXT_BYTES, TEXT_CHARS};
        self.declare("declare ptr @fennec_str_with_room(i64) nounwind");
        self.declare("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)");
        let at = |emit: &mut Self, base: &str, offset: i32| emit.offset(base, offset.unsigned_abs());
        let (length, chars) = (self.temp(), self.temp());
        let (length_at, chars_at) = (at(self, block, TEXT_BYTES), at(self, block, TEXT_CHARS));
        self.line(&format!("{length} = load i64, ptr {length_at}"));
        self.line(&format!("{chars} = load i64, ptr {chars_at}"));
        let (from, more_length, more_chars) =
            (self.header_bytes(more), self.header_byte_length(more), self.header_chars(more));
        let (total, room, all_chars, made) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{total} = add nuw i64 {length}, {more_length}"));
        self.line(&format!("{room} = shl nuw i64 {total}, 1"));
        self.line(&format!("{all_chars} = add nuw i64 {chars}, {more_chars}"));
        self.line(&format!("{made} = call ptr @fennec_str_with_room(i64 {room})"));
        let (start, old_start) =
            (self.offset(&made, crate::emit::TEXT_START), self.offset(block, crate::emit::TEXT_START));
        self.line(&format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {start}, ptr {old_start}, i64 {length}, i1 false)"
        ));
        let after = self.temp();
        self.line(&format!("{after} = getelementptr inbounds i8, ptr {start}, i64 {length}"));
        self.line(&format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {after}, ptr {from}, i64 {more_length}, i1 false)"
        ));
        let (made_length_at, made_chars_at) = (at(self, &made, TEXT_BYTES), at(self, &made, TEXT_CHARS));
        self.line(&format!("store i64 {total}, ptr {made_length_at}"));
        self.line(&format!("store i64 {all_chars}, ptr {made_chars_at}"));
        self.release_quietly(block);
        made
    }

    /// Whether a header's text is all ASCII, so a character's place is its byte's.
    pub(crate) fn header_ascii(&mut self, header: &str) -> String {
        use fennec_rt::embed::layout::{TEXT_BYTES, TEXT_CHARS};
        let in_block = self.header_in_block(header);
        let inline = self.inline_ascii(header);
        // A block's counts are only read when it is one.
        let (bytes, chars) = (self.block_word(header, TEXT_BYTES), self.block_word(header, TEXT_CHARS));
        let (same, ascii) = (self.temp(), self.temp());
        self.line(&format!("{same} = icmp eq i64 {bytes}, {chars}"));
        self.line(&format!("{ascii} = select i1 {in_block}, i1 {same}, i1 {inline}"));
        ascii
    }

    /// Copies `length` bytes, 24 at most, with a few moves of whole words rather than a call:
    /// the first and last words of the range, overlapping if they must, so nothing outside it
    /// is read or written.
    pub(crate) fn small_copy(&mut self, to: &str, from: &str, length: &str) {
        self.module.add_helper(
            "fen_small_copy",
            "define internal void @fen_small_copy(ptr %to, ptr %from, i64 %n) #0 {\nentry:\n  %words = icmp uge i64 %n, 8\n  br i1 %words, label %wide, label %narrow\nwide:\n  %first = load i64, ptr %from, align 1\n  %back = add i64 %n, -8\n  %last_from = getelementptr inbounds i8, ptr %from, i64 %back\n  %last = load i64, ptr %last_from, align 1\n  %three = icmp ugt i64 %n, 16\n  br i1 %three, label %middle, label %ends\nmiddle:\n  %mid_from = getelementptr inbounds i8, ptr %from, i64 8\n  %mid = load i64, ptr %mid_from, align 1\n  %mid_to = getelementptr inbounds i8, ptr %to, i64 8\n  store i64 %mid, ptr %mid_to, align 1\n  br label %ends\nends:\n  store i64 %first, ptr %to, align 1\n  %last_to = getelementptr inbounds i8, ptr %to, i64 %back\n  store i64 %last, ptr %last_to, align 1\n  ret void\nnarrow:\n  %half_word = icmp uge i64 %n, 4\n  br i1 %half_word, label %halves, label %bytes\nhalves:\n  %h_first = load i32, ptr %from, align 1\n  %h_back = add i64 %n, -4\n  %h_last_from = getelementptr inbounds i8, ptr %from, i64 %h_back\n  %h_last = load i32, ptr %h_last_from, align 1\n  store i32 %h_first, ptr %to, align 1\n  %h_last_to = getelementptr inbounds i8, ptr %to, i64 %h_back\n  store i32 %h_last, ptr %h_last_to, align 1\n  ret void\nbytes:\n  %none = icmp eq i64 %n, 0\n  br i1 %none, label %done, label %some\nsome:\n  %b_first = load i8, ptr %from, align 1\n  %half = lshr i64 %n, 1\n  %b_mid_from = getelementptr inbounds i8, ptr %from, i64 %half\n  %b_mid = load i8, ptr %b_mid_from, align 1\n  %b_back = add i64 %n, -1\n  %b_last_from = getelementptr inbounds i8, ptr %from, i64 %b_back\n  %b_last = load i8, ptr %b_last_from, align 1\n  store i8 %b_first, ptr %to, align 1\n  %b_mid_to = getelementptr inbounds i8, ptr %to, i64 %half\n  store i8 %b_mid, ptr %b_mid_to, align 1\n  %b_last_to = getelementptr inbounds i8, ptr %to, i64 %b_back\n  store i8 %b_last, ptr %b_last_to, align 1\n  br label %done\ndone:\n  ret void\n}\n\n".to_owned(),
        );
        self.line(&format!("call void @fen_small_copy(ptr {to}, ptr {from}, i64 {length})"));
    }

    /// An inline header of the `length` bytes at `from`, 23 at most, put together in registers:
    /// bytes written in pieces and then read back as words would have to wait for each other.
    pub(crate) fn inline_from(&mut self, from: &str, length: &str) -> String {
        self.module.add_helper("fen_inline_from", INLINE_FROM.to_owned());
        let header = self.temp();
        self.line(&format!("{header} = call {HEADER} @fen_inline_from(ptr {from}, i64 {length})"));
        header
    }

    /// Two inline headers as one, when both fit in it: the second's words moved past the first's
    /// bytes, all in registers.
    pub(crate) fn inline_joined(&mut self, a: &str, b: &str) -> String {
        self.module.add_helper("fen_inline_joined", INLINE_JOINED.to_owned());
        let header = self.temp();
        self.line(&format!("{header} = call {HEADER} @fen_inline_joined({HEADER} {a}, {HEADER} {b})"));
        header
    }

    /// The lines that read where a string block's run is, for a helper with the block in `%text`:
    /// `%run` is the character its run starts at, `%length` how many characters the run has, and
    /// `%wider` how many more bytes than characters come before it (see `layout::TEXT_CURSOR`).
    /// In a build that checks proofs, they check the run is inside the text too: the helpers read
    /// at a place it gives, so a wrong one would read past the text rather than stop. Every writer
    /// of a block keeps it right.
    fn cursor_read(&mut self) -> String {
        use fennec_rt::embed::layout::{
            CURSOR_LENGTH_BITS, CURSOR_WIDER_BITS, TEXT_BYTES, TEXT_CHARS, TEXT_CURSOR, TEXT_RUN,
            TEXT_RUN_LENGTH, TEXT_WIDER,
        };
        let taken = if self.module.threads {
            format!(
                "  %cursor_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_CURSOR}
  %cursor = load atomic i64, ptr %cursor_at monotonic, align 8
  %run = lshr i64 %cursor, {}
  %length = and i64 %cursor, {}
  %wider_high = lshr i64 %cursor, {CURSOR_LENGTH_BITS}
  %wider = and i64 %wider_high, {}
",
                CURSOR_LENGTH_BITS + CURSOR_WIDER_BITS,
                (1_i64 << CURSOR_LENGTH_BITS) - 1,
                (1_i64 << CURSOR_WIDER_BITS) - 1,
            )
        } else {
            format!(
                "  %run_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_RUN}
  %run_short = load i32, ptr %run_at{HEADER_ACCESS}
  %run = zext i32 %run_short to i64
  %wider_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_WIDER}
  %wider_short = load i32, ptr %wider_at{HEADER_ACCESS}
  %wider = zext i32 %wider_short to i64
  %length_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_RUN_LENGTH}
  %length_short = load i32, ptr %length_at{HEADER_ACCESS}
  %length = zext i32 %length_short to i64
"
            )
        };
        if !self.checks_proofs() {
            return taken;
        }
        let said = self.proof_symbol("a string's cursor is inside it");
        format!(
            "{taken}  %cursor_said = load ptr, ptr {said}
  %cursor_chars_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_CHARS}
  %cursor_chars = load i64, ptr %cursor_chars_at
  %cursor_bytes_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_BYTES}
  %cursor_bytes = load i64, ptr %cursor_bytes_at
  %run_end = add i64 %run, %length
  %run_end_byte = add i64 %run_end, %wider
  %char_past = icmp ugt i64 %run_end, %cursor_chars
  %byte_past = icmp ugt i64 %run_end_byte, %cursor_bytes
  %cursor_wrong = or i1 %char_past, %byte_past
  call void @fen_proof_held(i1 %cursor_wrong, ptr %cursor_said, i64 0, i64 0)
"
        )
    }

    /// Defines `@fen_char_kept(text, at)`: the byte of character `at` of a string's block, if it's
    /// in the block's run of ASCII, or -1. A parser reading in order finds nearly every character
    /// here, with nothing walked and nothing written.
    fn char_kept_helper(&mut self) {
        use fennec_rt::embed::layout::TEXT;
        let cursor = self.cursor_read();
        self.module.add_helper(
            "fen_char_kept",
            format!(
                "define internal i64 @fen_char_kept(ptr %text, i64 %at) #2 {{
entry:
{cursor}  %into = sub i64 %at, %run
  %kept = icmp ult i64 %into, %length
  br i1 %kept, label %inside, label %outside, !prof !8
inside:
  %body = getelementptr inbounds i8, ptr %text, i64 {TEXT}
  %place = add nuw nsw i64 %at, %wider
  %byte_at = getelementptr inbounds i8, ptr %body, i64 %place
  %byte = load i8, ptr %byte_at
  %wide = zext i8 %byte to i64
  ret i64 %wide
outside:
  ret i64 -1
}}

"
            ),
        );
    }

    /// Defines `@fen_char_place(text, at)`: where character `at` of a string's block starts, in
    /// bytes, counting from the end if `at` is negative, or -1 if there's no such character. One in
    /// the block's run of ASCII, or just after it, is as far past the run's start in bytes as in
    /// characters. Anything else is walked to by `@fen_char_walk`.
    pub(crate) fn char_place_helper(&mut self) {
        self.char_walk_helper();
        let cursor = self.cursor_read();
        self.module.add_helper(
            "fen_char_place",
            format!(
                "define internal i64 @fen_char_place(ptr %text, i64 %at) #2 {{
entry:
{cursor}  %into = sub i64 %at, %run
  %near = icmp ule i64 %into, %length
  br i1 %near, label %inside, label %walk
inside:
  %kept = add nuw nsw i64 %at, %wider
  br label %done
walk:
  %walked = call preserve_mostcc i64 @fen_char_walk(ptr %text, i64 %at)
  br label %done
done:
  %place = phi i64 [ %kept, %inside ], [ %walked, %walk ]
  ret i64 %place
}}

"
            ),
        );
    }

    /// Defines `@fen_char_walk(text, at)`, which `@fen_char_place` gives a character outside the
    /// block's run. It walks from whichever is nearest of the start, the end and the run. It leaves
    /// the run alone unless it walked far, so slicing back over what was just read costs the next
    /// read nothing, and slicing in order through a long text still takes a step for each
    /// character. It keeps its caller's registers, as a loop that reads in order seldom calls it.
    fn char_walk_helper(&mut self) {
        use fennec_rt::embed::layout::{TEXT, TEXT_BYTES, TEXT_CHARS};
        self.char_run_helper();
        let cursor = self.cursor_read();
        self.module.add_helper(
            "fen_char_walk",
            format!(
                "define internal preserve_mostcc i64 @fen_char_walk(ptr %text, i64 %at) #0 cold noinline {{
entry:
  %bytes_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_BYTES}
  %bytes = load i64, ptr %bytes_at
  %chars_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_CHARS}
  %chars = load i64, ptr %chars_at
  %negative = icmp slt i64 %at, 0
  %from_end = add i64 %at, %chars
  %want = select i1 %negative, i64 %from_end, i64 %at
  %inside = icmp ult i64 %want, %chars
  br i1 %inside, label %find, label %outside
outside:
  ret i64 -1
find:
{cursor}  %kept_ahead = icmp ugt i64 %run, %want
  %after_run = add i64 %run, %length
  %kept_char = select i1 %kept_ahead, i64 %run, i64 %after_run
  %kept_byte = add i64 %kept_char, %wider
  %kept_over = icmp ugt i64 %kept_char, %want
  %kept_up = sub i64 %kept_char, %want
  %kept_down = sub i64 %want, %kept_char
  %kept_far = select i1 %kept_over, i64 %kept_up, i64 %kept_down
  %use_kept = icmp ult i64 %kept_far, %want
  %near_char = select i1 %use_kept, i64 %kept_char, i64 0
  %near_byte = select i1 %use_kept, i64 %kept_byte, i64 0
  %near_far = select i1 %use_kept, i64 %kept_far, i64 %want
  %end_far = sub i64 %chars, %want
  %use_end = icmp ult i64 %end_far, %near_far
  %start_char = select i1 %use_end, i64 %chars, i64 %near_char
  %start_byte = select i1 %use_end, i64 %bytes, i64 %near_byte
  %body = getelementptr inbounds i8, ptr %text, i64 {TEXT}
  br label %forward
forward:
  %c = phi i64 [ %start_char, %find ], [ %c_next, %forward_skipped ]
  %p = phi i64 [ %start_byte, %find ], [ %q, %forward_skipped ]
  %short = icmp ult i64 %c, %want
  br i1 %short, label %forward_step, label %backward
forward_step:
  %p_next = add i64 %p, 1
  br label %forward_skip
forward_skip:
  %q = phi i64 [ %p_next, %forward_step ], [ %q_next, %forward_more ]
  %q_at = getelementptr inbounds i8, ptr %body, i64 %q
  %q_byte = load i8, ptr %q_at
  %q_top = and i8 %q_byte, -64
  %q_continues = icmp eq i8 %q_top, -128
  br i1 %q_continues, label %forward_more, label %forward_skipped
forward_more:
  %q_next = add i64 %q, 1
  br label %forward_skip
forward_skipped:
  %c_next = add i64 %c, 1
  br label %forward
backward:
  %b = phi i64 [ %c, %forward ], [ %b_next, %backward_skipped ]
  %r = phi i64 [ %p, %forward ], [ %s, %backward_skipped ]
  %over = icmp ugt i64 %b, %want
  br i1 %over, label %backward_step, label %found
backward_step:
  %r_back = sub i64 %r, 1
  br label %backward_skip
backward_skip:
  %s = phi i64 [ %r_back, %backward_step ], [ %s_back, %backward_more ]
  %s_at = getelementptr inbounds i8, ptr %body, i64 %s
  %s_byte = load i8, ptr %s_at
  %s_top = and i8 %s_byte, -64
  %s_continues = icmp eq i8 %s_top, -128
  br i1 %s_continues, label %backward_more, label %backward_skipped
backward_more:
  %s_back = sub i64 %s, 1
  br label %backward_skip
backward_skipped:
  %b_next = sub i64 %b, 1
  br label %backward
found:
  %far = icmp ugt i64 %kept_far, 64
  br i1 %far, label %keep, label %done
keep:
  call preserve_mostcc void @fen_char_run(ptr %text, i64 %want, i64 %r)
  br label %done
done:
  ret i64 %r
}}

"
            ),
        );
    }

    /// The lines that set the fields of a string block's run, in a program with one thread, for a
    /// helper with the block in `%text`: the character it starts at, how many more bytes than
    /// characters come before it, and how many characters it has.
    fn keep_run([char, wider, length]: [&str; 3]) -> String {
        use fennec_rt::embed::layout::{TEXT_RUN, TEXT_RUN_LENGTH, TEXT_WIDER};
        format!(
            "  %run_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_RUN}
  %run_field = trunc i64 {char} to i32
  store i32 %run_field, ptr %run_at{HEADER_ACCESS}
  %wider_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_WIDER}
  %wider_field = trunc i64 {wider} to i32
  store i32 %wider_field, ptr %wider_at{HEADER_ACCESS}
  %length_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_RUN_LENGTH}
  %length_field = trunc i64 {length} to i32
  store i32 %length_field, ptr %length_at{HEADER_ACCESS}
"
        )
    }

    /// Defines `@fen_char_run(text, char, place)`, which sets a block's cursor to the run of ASCII
    /// that starts at a character, given where its bytes are: as many characters as a run may have,
    /// or none. It reads whole words, which a block's text always has, and what's in
    /// the last one past the text only makes the run shorter. A text too long for the cursor to say
    /// where the run is keeps the one it had.
    fn char_run_helper(&mut self) {
        use fennec_rt::embed::layout::{
            CURSOR_LENGTH_BITS, CURSOR_WIDER_BITS, LONGEST_RUN, TEXT, TEXT_BYTES, TEXT_CURSOR,
        };
        let in_one_word = CURSOR_LENGTH_BITS + CURSOR_WIDER_BITS;
        let (longest, char_bits, wider_bits) = if self.module.threads {
            ((1_i64 << CURSOR_LENGTH_BITS) - 1, 64 - in_one_word, CURSOR_WIDER_BITS)
        } else {
            (LONGEST_RUN, 32, 32)
        };
        let keep = if self.module.threads {
            format!(
                "  %run_high = shl i64 %char, {in_one_word}
  %wider_high = shl i64 %wider, {CURSOR_LENGTH_BITS}
  %where = or i64 %run_high, %wider_high
  %cursor = or i64 %where, %length
  %cursor_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_CURSOR}
  store atomic i64 %cursor, ptr %cursor_at monotonic, align 8
"
            )
        } else {
            Self::keep_run(["%char", "%wider", "%length"])
        };
        self.declare("declare i64 @llvm.cttz.i64(i64, i1)");
        self.declare("declare i64 @llvm.umin.i64(i64, i64)");
        self.module.add_helper(
            "fen_char_run",
            format!(
                "define internal preserve_mostcc void @fen_char_run(ptr %text, i64 %char, i64 %place) #0 noinline {{
entry:
  %wider = sub i64 %place, %char
  %char_fits = icmp ult i64 %char, {}
  %wider_fits = icmp ult i64 %wider, {}
  %fits = and i1 %char_fits, %wider_fits
  br i1 %fits, label %measure, label %done
measure:
  %bytes_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_BYTES}
  %bytes = load i64, ptr %bytes_at
  %left = sub i64 %bytes, %place
  %most = call i64 @llvm.umin.i64(i64 %left, i64 {longest})
  %limit = add i64 %place, %most
  %body = getelementptr inbounds i8, ptr %text, i64 {TEXT}
  %first = and i64 %place, -8
  %before = and i64 %place, 7
  %skipped = shl nuw nsw i64 %before, 3
  %counted = shl i64 -1, %skipped
  br label %next
next:
  %at = phi i64 [ %first, %measure ], [ %after, %plain ]
  %mask = phi i64 [ %counted, %measure ], [ -1, %plain ]
  %more = icmp ult i64 %at, %limit
  br i1 %more, label %look, label %keep
look:
  %word_at = getelementptr inbounds i8, ptr %body, i64 %at
  %word = load i64, ptr %word_at, align 8
  %tops = and i64 %word, -9187201950435737472
  %wide = and i64 %tops, %mask
  %none = icmp eq i64 %wide, 0
  br i1 %none, label %plain, label %found
plain:
  %after = add i64 %at, 8
  br label %next
found:
  %bit = call i64 @llvm.cttz.i64(i64 %wide, i1 true)
  %byte = lshr i64 %bit, 3
  %wide_place = add i64 %at, %byte
  br label %keep
keep:
  %end = phi i64 [ %limit, %next ], [ %wide_place, %found ]
  %clipped = call i64 @llvm.umin.i64(i64 %end, i64 %limit)
  %length = sub i64 %clipped, %place
{keep}  br label %done
done:
  ret void
}}

",
                1_i64 << char_bits,
                1_i64 << wider_bits,
            ),
        );
    }

    /// `text[index]` on a header: a character in the block's run of ASCII (see
    /// `layout::TEXT_CURSOR`), or in an inline text that's all ASCII, is made inline from its byte.
    /// Any other is read out of line, which leaves the run where reading in order goes next: text
    /// that's all ASCII is one run.
    pub(crate) fn header_index(
        &mut self,
        dest: fennec_ir::LocalId,
        text: &str,
        index: &fennec_ir::Operand,
        span: fennec_syntax::Span,
    ) -> Result<(), String> {
        let (at, _) = self.operand(index)?;
        let in_block = self.header_in_block(text);
        let (block_path, inline_path, slow, done) = (
            self.label("index_block"),
            self.label("index_inline"),
            self.label("index_runtime"),
            self.label("index_done"),
        );
        self.line(&format!("br i1 {in_block}, label %{block_path}, label %{inline_path}"));
        self.start_block(&block_path);
        let first = self.header_word(text, 0);
        let block = self.temp();
        self.line(&format!("{block} = inttoptr i64 {first} to ptr"));
        // Each character found in a block, with the label it's found at.
        let mut found = Vec::new();
        if self.module.threads {
            // Taking the run's one word apart costs more than asking whether the text is all ASCII,
            // when a character is its byte.
            found.push(self.ascii_block_char(&block, &at, &done));
        }
        self.char_kept_helper();
        let (from_run, in_run) = (self.temp(), self.temp());
        self.line(&format!("{from_run} = call i64 @fen_char_kept(ptr {block}, i64 {at})"));
        self.line(&format!("{in_run} = icmp sge i64 {from_run}, 0"));
        self.line(&format!("br i1 {in_run}, label %{done}, label %{slow}, !prof !8"));
        found.push((from_run, self.current.clone()));
        // Inline: its bytes are in the words.
        self.start_block(&inline_path);
        let (length, plain) = (self.inline_length(text), self.inline_ascii(text));
        let (inside_inline, quick_inline) = (self.temp(), self.temp());
        self.line(&format!("{inside_inline} = icmp ult i64 {at}, {length}"));
        self.line(&format!("{quick_inline} = and i1 {plain}, {inside_inline}"));
        let inline_byte = self.label("index_inline_byte");
        self.line(&format!("br i1 {quick_inline}, label %{inline_byte}, label %{slow}, !prof !8"));
        self.start_block(&inline_byte);
        let place = self.place_for_text();
        self.line(&format!("store {HEADER} {text}, ptr {place}"));
        let (inline_at, inline_byte_value, inline_wide) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{inline_at} = getelementptr inbounds i8, ptr {place}, i64 {at}"));
        self.line(&format!("{inline_byte_value} = load i8, ptr {inline_at}"));
        self.line(&format!("{inline_wide} = zext i8 {inline_byte_value} to i64"));
        self.line(&format!("br label %{done}"));
        // Any other is read out of line, which also says what's wrong with an index outside the text.
        self.start_block(&slow);
        self.char_elsewhere_helper();
        let [a, b, c] = [0, 1, 2].map(|word| self.header_word(text, word));
        let (from, to) = self.place_in_source(span);
        let (elsewhere, failed) = (self.temp(), self.temp());
        self.line(&format!(
            "{elsewhere} = call preserve_mostcc i64 @fen_char_elsewhere(i64 {a}, i64 {b}, i64 {c}, i64 {at}, i64 {from}, i64 {to}) \"call-inline-cost\"=\"{COUNTED_FOR_A_CHARACTER}\""
        ));
        self.line(&format!("{failed} = icmp slt i64 {elsewhere}, 0"));
        self.note_runtime_check();
        self.leave_if(&failed);
        let slow_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        found.extend([(inline_wide, inline_byte), (elsewhere, slow_end)]);
        let found: Vec<String> = found.iter().map(|(char, from)| format!("[ {char}, %{from} ]")).collect();
        let one = self.temp();
        self.line(&format!("{one} = phi i64 {}", found.join(", ")));
        let header = self.char_header(&one);
        self.assign(dest, &header)
    }

    /// The byte of character `at` of a string's block, when all its text is ASCII, which its counts
    /// say: gone to `done` with, from the label it's given back with. Any other goes on after it.
    fn ascii_block_char(&mut self, block: &str, at: &str, done: &str) -> (String, String) {
        use fennec_rt::embed::layout::{TEXT_BYTES, TEXT_CHARS};
        let (bytes_at, chars_at) =
            (self.offset(block, TEXT_BYTES.unsigned_abs()), self.offset(block, TEXT_CHARS.unsigned_abs()));
        let (bytes, chars, ascii, inside, quick) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.load_length(&bytes, &bytes_at);
        self.load_length(&chars, &chars_at);
        self.line(&format!("{ascii} = icmp eq i64 {bytes}, {chars}"));
        self.line(&format!("{inside} = icmp ult i64 {at}, {bytes}"));
        self.line(&format!("{quick} = and i1 {ascii}, {inside}"));
        let (its_byte, other) = (self.label("index_block_byte"), self.label("index_block_wide"));
        self.line(&format!("br i1 {quick}, label %{its_byte}, label %{other}, !prof !8"));
        self.start_block(&its_byte);
        let start = self.offset(block, crate::emit::TEXT_START);
        let (byte_at, byte, wide) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{byte_at} = getelementptr inbounds i8, ptr {start}, i64 {at}"));
        self.line(&format!("{byte} = load i8, ptr {byte_at}"));
        self.line(&format!("{wide} = zext i8 {byte} to i64"));
        self.line(&format!("br label %{done}"));
        self.start_block(&other);
        (wide, its_byte)
    }

    /// `text_byte`, `text_size` and `text_part`: a text read by where its bytes are, with no
    /// characters to count. A short part is made inline from its bytes, and the rest by the
    /// runtime, which also says what's wrong with places outside the text.
    pub(crate) fn text_by_place(
        &mut self,
        dest: Option<fennec_ir::LocalId>,
        name: &str,
        args: &[fennec_ir::Operand],
        span: fennec_syntax::Span,
    ) -> Result<(), String> {
        let dest = dest.ok_or("no result")?;
        let (text, _) = self.operand(args.first().ok_or("no argument")?)?;
        if name == "intrinsics.text_of_code" {
            self.declare(&format!(
                "declare void @fennec_code_header(ptr sret({HEADER}) align 8, i64) nounwind"
            ));
            let (place, found) = (self.place_for_text(), self.temp());
            self.line(&format!(
                "call void @fennec_code_header(ptr sret({HEADER}) align 8 {place}, i64 {text})"
            ));
            self.line(&format!("{found} = load {HEADER}, ptr {place}"));
            return self.assign(dest, &found);
        }
        let length = self.header_byte_length(&text);
        if name == "intrinsics.text_size" {
            return self.assign(dest, &length);
        }
        let (first, _) = self.operand(args.get(1).ok_or("no argument")?)?;
        let in_place = self.bytes_in_place(&text, args.first().ok_or("no argument")?);
        if name == "intrinsics.text_byte" {
            let found = match &in_place {
                Some(bytes) => self.loaded_byte(bytes, &length, &first),
                None => self.shifted_byte(&text, &length, &first),
            };
            return self.assign(dest, &found);
        }
        let bytes = match in_place {
            Some(bytes) => bytes,
            None => self.header_bytes(&text),
        };
        let (last, _) = self.operand(args.get(2).ok_or("no argument")?)?;
        let (ordered, within, size, short, ok, quick) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{ordered} = icmp ule i64 {first}, {last}"));
        self.line(&format!("{within} = icmp ule i64 {last}, {length}"));
        self.line(&format!("{size} = sub i64 {last}, {first}"));
        self.line(&format!("{short} = icmp ule i64 {size}, 23"));
        self.line(&format!("{ok} = and i1 {ordered}, {within}"));
        self.line(&format!("{quick} = and i1 {ok}, {short}"));
        let (fast, slow, done) =
            (self.label("part_inline"), self.label("part_runtime"), self.label("part_done"));
        self.line(&format!("br i1 {quick}, label %{fast}, label %{slow}"));
        self.start_block(&fast);
        let at = self.temp();
        self.line(&format!("{at} = getelementptr inbounds i8, ptr {bytes}, i64 {first}"));
        let piece = self.inline_from(&at, &size);
        let fast_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&slow);
        self.declare("declare ptr @fennec_str_part(ptr, i64, i64, i64, i64) nounwind");
        let (from, to) = self.place_in_source(span);
        let made = self.on_blocks([&text], |emit, [block]| {
            let made = emit.temp();
            emit.line(&format!(
                "{made} = call ptr @fennec_str_part(ptr {block}, i64 {first}, i64 {last}, i64 {from}, i64 {to})"
            ));
            made
        });
        self.leave_if_failed();
        let other = self.text_from_block(&made);
        let slow_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let result = self.temp();
        self.line(&format!("{result} = phi {HEADER} [ {piece}, %{fast_end} ], [ {other}, %{slow_end} ]"));
        self.assign(dest, &result)
    }

    /// Where the bytes are of `text`, just read from `operand`, if it's a local nothing in the
    /// function writes, as a parameter is: its block's, or for an inline text, its header's own,
    /// read where the local is. Its slot holds what was just read from it, stored once as the
    /// function starts, so a loop over its bytes loads one byte each time round.
    ///
    /// A local that's written is left to [`Self::shifted_byte`] and [`Self::header_bytes`]: reading
    /// its slot by a byte's address keeps all of it in memory, stored at every write, which costs
    /// more than it saves where a loop writes it each time round, as `self._source` read anew does.
    fn bytes_in_place(&mut self, text: &str, operand: &fennec_ir::Operand) -> Option<String> {
        let fennec_ir::Operand::Local(local) = operand else { return None };
        if self.known.written(*local) {
            return None;
        }
        let place = self.slot(*local);
        let in_block = self.header_in_block(text);
        let first = self.header_word(text, 0);
        let (block, held, bytes) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{block} = inttoptr i64 {first} to ptr"));
        self.line(&format!("{held} = getelementptr i8, ptr {block}, i64 {}", crate::emit::TEXT_START));
        self.line(&format!("{bytes} = select i1 {in_block}, ptr {held}, ptr {place}"));
        Some(bytes)
    }

    /// `text_byte(text, at)`: the byte at `at`, or -1 past the end, loaded from `bytes`, where
    /// the text's bytes are (see [`Self::bytes_in_place`]).
    fn loaded_byte(&mut self, bytes: &str, length: &str, at: &str) -> String {
        let inside = self.temp();
        self.line(&format!("{inside} = icmp ult i64 {at}, {length}"));
        let (read, joined) = (self.label("byte_read"), self.label("byte_done"));
        let before = self.current.clone();
        self.line(&format!("br i1 {inside}, label %{read}, label %{joined}, !prof !8"));
        self.start_block(&read);
        let (at_byte, byte, wide) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{at_byte} = getelementptr inbounds i8, ptr {bytes}, i64 {at}"));
        self.line(&format!("{byte} = load i8, ptr {at_byte}"));
        self.line(&format!("{wide} = zext i8 {byte} to i64"));
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let found = self.temp();
        self.line(&format!("{found} = phi i64 [ {wide}, %{read} ], [ -1, %{before} ]"));
        found
    }

    /// `text_byte(text, at)`: the byte at `at`, or -1 past the end, for a text with nowhere it can
    /// be read a byte at a time without storing it. An inline text's byte is shifted out of the
    /// header's words, so nothing is stored to read it; a block's is loaded.
    fn shifted_byte(&mut self, text: &str, length: &str, at: &str) -> String {
        let inside = self.temp();
        self.line(&format!("{inside} = icmp ult i64 {at}, {length}"));
        let (read, in_block, inline, joined) = (
            self.label("byte_read"),
            self.label("byte_in_block"),
            self.label("byte_inline"),
            self.label("byte_done"),
        );
        let before = self.current.clone();
        self.line(&format!("br i1 {inside}, label %{read}, label %{joined}, !prof !8"));
        self.start_block(&read);
        let held = self.header_in_block(text);
        self.line(&format!("br i1 {held}, label %{in_block}, label %{inline}"));
        self.start_block(&in_block);
        let first = self.header_word(text, 0);
        let (block, place, byte, from_block) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{block} = inttoptr i64 {first} to ptr"));
        self.line(&format!(
            "{place} = getelementptr inbounds i8, ptr {block}, i64 {}",
            crate::emit::TEXT_START
        ));
        let at_byte = self.temp();
        self.line(&format!("{at_byte} = getelementptr inbounds i8, ptr {place}, i64 {at}"));
        self.line(&format!("{byte} = load i8, ptr {at_byte}"));
        self.line(&format!("{from_block} = zext i8 {byte} to i64"));
        self.line(&format!("br label %{joined}"));
        self.start_block(&inline);
        let words = [0, 1, 2].map(|at| self.header_word(text, at));
        let (index, is_first, is_second, later, word) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{index} = lshr i64 {at}, 3"));
        self.line(&format!("{is_first} = icmp eq i64 {index}, 0"));
        self.line(&format!("{is_second} = icmp eq i64 {index}, 1"));
        self.line(&format!("{later} = select i1 {is_second}, i64 {}, i64 {}", words[1], words[2]));
        self.line(&format!("{word} = select i1 {is_first}, i64 {}, i64 {later}", words[0]));
        let (low, shift, moved, from_inline) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{low} = and i64 {at}, 7"));
        self.line(&format!("{shift} = shl i64 {low}, 3"));
        self.line(&format!("{moved} = lshr i64 {word}, {shift}"));
        self.line(&format!("{from_inline} = and i64 {moved}, 255"));
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let found = self.temp();
        self.line(&format!(
            "{found} = phi i64 [ {from_block}, %{in_block} ], [ {from_inline}, %{inline} ], [ -1, %{before} ]"
        ));
        found
    }

    /// `bytes_text(data, start, end)`: the text in those bytes of `data`, which a format has
    /// checked are inside it. A short run is put together as an inline header, whose words show
    /// whether it's all ASCII, and one that isn't is kept only if the runtime finds it's UTF-8. A
    /// longer run is the runtime's to make. Bytes that aren't UTF-8 give the empty text.
    pub(crate) fn bytes_text(
        &mut self,
        dest: fennec_ir::LocalId,
        args: &[fennec_ir::Operand],
    ) -> Result<(), String> {
        let (data, _) = self.operand(args.first().ok_or("no bytes")?)?;
        let (start, _) = self.operand(args.get(1).ok_or("no start")?)?;
        let (end, _) = self.operand(args.get(2).ok_or("no end")?)?;
        let (size, short) = (self.temp(), self.temp());
        self.line(&format!("{size} = sub i64 {end}, {start}"));
        self.line(&format!("{short} = icmp ule i64 {size}, 23"));
        let (fast, wide, slow, done) = (
            self.label("run_inline"),
            self.label("run_wide"),
            self.label("run_runtime"),
            self.label("run_done"),
        );
        self.line(&format!("br i1 {short}, label %{fast}, label %{slow}"));
        self.start_block(&fast);
        let base = self.offset(&data, fennec_rt::embed::bytes::DATA_OFFSET);
        let at = self.temp();
        self.line(&format!("{at} = getelementptr inbounds i8, ptr {base}, i64 {start}"));
        let piece = self.inline_from(&at, &size);
        // Each byte's top bit, set in none that's ASCII; the last word's own top byte is the tag.
        let [a, b, c] = self.header_words(&piece);
        let (some, held, all, high, ascii) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{some} = or i64 {a}, {b}"));
        self.line(&format!("{held} = and i64 {c}, {}", u64::MAX >> 8));
        self.line(&format!("{all} = or i64 {some}, {held}"));
        self.line(&format!("{high} = and i64 {all}, {}", i64::from_ne_bytes([0x80; 8])));
        self.line(&format!("{ascii} = icmp eq i64 {high}, 0"));
        let fast_end = self.current.clone();
        self.line(&format!("br i1 {ascii}, label %{done}, label %{wide}"));
        self.start_block(&wide);
        self.declare("declare i8 @fennec_inline_is_text(i64, i64, i64) nounwind");
        let (said, is_text, checked) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{said} = call i8 @fennec_inline_is_text(i64 {a}, i64 {b}, i64 {c})"));
        self.line(&format!("{is_text} = icmp ne i8 {said}, 0"));
        let empty = [0, 0, i64::MIN].map(|word| format!("i64 {word}")).join(", ");
        self.line(&format!("{checked} = select i1 {is_text}, {HEADER} {piece}, {HEADER} [{empty}]"));
        let wide_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&slow);
        self.declare("declare ptr @fennec_bytes_text_part(ptr, i64, i64) nounwind");
        let made = self.temp();
        self.line(&format!("{made} = call ptr @fennec_bytes_text_part(ptr {data}, i64 {start}, i64 {end})"));
        let other = self.text_from_block(&made);
        let slow_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let result = self.temp();
        self.line(&format!(
            "{result} = phi {HEADER} [ {piece}, %{fast_end} ], [ {checked}, %{wide_end} ], [ {other}, %{slow_end} ]"
        ));
        self.assign(dest, &result)
    }

    /// `text[start:end]` on a header (an absent bound as `i64::MIN`): a short piece of ASCII text
    /// with both bounds inside it made inline from its bytes, and anything else by the runtime.
    pub(crate) fn header_slice(
        &mut self,
        text: &str,
        (start, end): (&str, &str),
        span: fennec_syntax::Span,
    ) -> String {
        let ascii = self.header_ascii(text);
        let length = self.header_byte_length(text);
        let lowest = i64::MIN;
        let (no_start, no_end, from, to) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{no_start} = icmp eq i64 {start}, {lowest}"));
        self.line(&format!("{no_end} = icmp eq i64 {end}, {lowest}"));
        self.line(&format!("{from} = select i1 {no_start}, i64 0, i64 {start}"));
        self.line(&format!("{to} = select i1 {no_end}, i64 {length}, i64 {end}"));
        let (low_ok, ordered, high_ok, size, short) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{low_ok} = icmp sge i64 {from}, 0"));
        self.line(&format!("{ordered} = icmp sle i64 {from}, {to}"));
        self.line(&format!("{high_ok} = icmp sle i64 {to}, {length}"));
        self.line(&format!("{size} = sub i64 {to}, {from}"));
        self.line(&format!("{short} = icmp ule i64 {size}, 23"));
        let mut quick = ascii;
        for test in [low_ok, ordered, high_ok, short] {
            let both = self.temp();
            self.line(&format!("{both} = and i1 {quick}, {test}"));
            quick = both;
        }
        let (fast, other, slow, done) = (
            self.label("slice_inline"),
            self.label("slice_other"),
            self.label("slice_runtime"),
            self.label("slice_done"),
        );
        self.line(&format!("br i1 {quick}, label %{fast}, label %{other}, !prof !8"));
        self.start_block(&fast);
        let bytes = self.header_bytes(text);
        let piece_at = self.temp();
        self.line(&format!("{piece_at} = getelementptr inbounds i8, ptr {bytes}, i64 {from}"));
        let piece = self.inline_from(&piece_at, &size);
        let fast_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&other);
        let (wide_piece, wide_end) = self.wide_slice(text, (start, end), (&no_end, &slow, &done));
        self.start_block(&slow);
        self.declare("declare ptr @fennec_str_slice(ptr, i64, i64, i64, i64) nounwind");
        let (span_from, span_to) = self.place_in_source(span);
        let made = self.on_blocks([text], |emit, [block]| {
            let made = emit.temp();
            emit.line(&format!(
                "{made} = call ptr @fennec_str_slice(ptr {block}, i64 {start}, i64 {end}, i64 {span_from}, i64 {span_to})"
            ));
            made
        });
        self.leave_if_failed();
        let other = self.text_from_block(&made);
        let slow_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let result = self.temp();
        self.line(&format!(
            "{result} = phi {HEADER} [ {piece}, %{fast_end} ], [ {other}, %{slow_end} ], [ {wide_piece}, %{wide_end} ]"
        ));
        result
    }

    /// The part of a block's text that isn't ASCII from character `start` to `end`, both inside
    /// it and in order, when it's short enough to be inline: where each starts is found from the
    /// block's cursor, as for an index. Anything else goes to `slow`. Gives back the part and the
    /// block it's made in, which goes on to `done`.
    fn wide_slice(
        &mut self,
        text: &str,
        (start, end): (&str, &str),
        (no_end, slow, done): (&str, &str, &str),
    ) -> (String, String) {
        use fennec_rt::embed::layout::{
            TEXT_BYTES, TEXT_CHARS, TEXT_CURSOR, TEXT_RUN, TEXT_RUN_LENGTH, TEXT_WIDER,
        };
        let in_block = self.header_in_block(text);
        let wide = self.label("slice_wide");
        self.line(&format!("br i1 {in_block}, label %{wide}, label %{slow}"));
        self.start_block(&wide);
        let first = self.header_word(text, 0);
        let block = self.temp();
        self.line(&format!("{block} = inttoptr i64 {first} to ptr"));
        let (bytes, chars) = (self.temp(), self.temp());
        let (bytes_at, chars_at) =
            (self.offset(&block, TEXT_BYTES.unsigned_abs()), self.offset(&block, TEXT_CHARS.unsigned_abs()));
        self.line(&format!("{bytes} = load i64, ptr {bytes_at}"));
        self.line(&format!("{chars} = load i64, ptr {chars_at}"));
        let lowest = i64::MIN;
        let (no_start, from, to) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{no_start} = icmp eq i64 {start}, {lowest}"));
        self.line(&format!("{from} = select i1 {no_start}, i64 0, i64 {start}"));
        self.line(&format!("{to} = select i1 {no_end}, i64 {chars}, i64 {end}"));
        let (low_ok, ordered, high_ok, inside) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{low_ok} = icmp sge i64 {from}, 0"));
        self.line(&format!("{ordered} = icmp sle i64 {from}, {to}"));
        self.line(&format!("{high_ok} = icmp sle i64 {to}, {chars}"));
        let both = self.temp();
        self.line(&format!("{both} = and i1 {low_ok}, {ordered}"));
        self.line(&format!("{inside} = and i1 {both}, {high_ok}"));
        let find = self.label("slice_find");
        self.line(&format!("br i1 {inside}, label %{find}, label %{slow}"));
        self.start_block(&find);
        self.char_place_helper();
        // The end of the text has no character to find: it's where the bytes end, and nothing is
        // called for it.
        let place = |emit: &mut Self, at: &str| {
            let at_end = emit.temp();
            emit.line(&format!("{at_end} = icmp eq i64 {at}, {chars}"));
            let (call, placed) = (emit.label("slice_place"), emit.label("slice_placed"));
            let before = emit.current.clone();
            emit.line(&format!("br i1 {at_end}, label %{placed}, label %{call}"));
            emit.start_block(&call);
            let found = emit.temp();
            emit.line(&format!("{found} = call i64 @fen_char_place(ptr {block}, i64 {at})"));
            emit.line(&format!("br label %{placed}"));
            emit.start_block(&placed);
            let place = emit.temp();
            emit.line(&format!("{place} = phi i64 [ {bytes}, %{before} ], [ {found}, %{call} ]"));
            place
        };
        // A part of more than 23 characters has more than 23 bytes, so it can't be inline: it goes
        // to `slow` without either end being found.
        let (count, short_count) = (self.temp(), self.temp());
        self.line(&format!("{count} = sub i64 {to}, {from}"));
        self.line(&format!("{short_count} = icmp ule i64 {count}, 23"));
        let short = self.label("slice_short");
        self.line(&format!("br i1 {short_count}, label %{short}, label %{slow}"));
        self.start_block(&short);
        // The end first, which a parser has just read up to and the cursor is at.
        let to_place = place(self, &to);
        // A short part that's ASCII is as many bytes back from the end as it has characters: it's
        // made from those bytes, and kept when they're all ASCII, as they then are its characters.
        let body = self.offset(&block, crate::emit::TEXT_START);
        let (guess, in_text) = (self.temp(), self.temp());
        self.line(&format!("{guess} = sub i64 {to_place}, {count}"));
        self.line(&format!("{in_text} = icmp sge i64 {guess}, 0"));
        let (guessing, walking, joined) =
            (self.label("slice_guess"), self.label("slice_walk"), self.label("slice_joined"));
        self.line(&format!("br i1 {in_text}, label %{guessing}, label %{walking}"));
        self.start_block(&guessing);
        let guess_at = self.temp();
        self.line(&format!("{guess_at} = getelementptr inbounds i8, ptr {body}, i64 {guess}"));
        let guessed = self.inline_from(&guess_at, &count);
        let plain = self.inline_ascii(&guessed);
        let guessed_end = self.current.clone();
        self.line(&format!("br i1 {plain}, label %{joined}, label %{walking}, !prof !8"));
        // Otherwise the start is walked back to, with the cursor put back at the end, where
        // reading carries on.
        self.start_block(&walking);
        let run: &[(i32, &str, u32)] = if self.module.threads {
            &[(TEXT_CURSOR, "i64", 8)]
        } else {
            &[(TEXT_RUN, "i32", 4), (TEXT_WIDER, "i32", 4), (TEXT_RUN_LENGTH, "i32", 4)]
        };
        let mut kept = Vec::new();
        for (at, kind, align) in run {
            let (field_at, held) = (self.offset(&block, at.unsigned_abs()), self.temp());
            self.line(&format!("{held} = load atomic {kind}, ptr {field_at} monotonic, align {align}"));
            kept.push(format!("store atomic {kind} {held}, ptr {field_at} monotonic, align {align}"));
        }
        let from_place = place(self, &from);
        for put_back in &kept {
            self.line(put_back);
        }
        let (size, short) = (self.temp(), self.temp());
        self.line(&format!("{size} = sub i64 {to_place}, {from_place}"));
        self.line(&format!("{short} = icmp ule i64 {size}, 23"));
        let inline = self.label("slice_wide_inline");
        self.line(&format!("br i1 {short}, label %{inline}, label %{slow}"));
        self.start_block(&inline);
        let piece_at = self.temp();
        self.line(&format!("{piece_at} = getelementptr inbounds i8, ptr {body}, i64 {from_place}"));
        let walked = self.inline_from(&piece_at, &size);
        let walked_end = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let piece = self.temp();
        self.line(&format!(
            "{piece} = phi {HEADER} [ {guessed}, %{guessed_end} ], [ {walked}, %{walked_end} ]"
        ));
        let end_block = self.current.clone();
        self.line(&format!("br label %{done}"));
        (piece, end_block)
    }

    /// `separator.join(list)`, by `@fen_join`: every text's bytes copied straight from its header or
    /// its block into the joined text, a header's words all at once where there's room past them,
    /// which what comes next writes over.
    pub(crate) fn header_join(&mut self, separator: &str, list: &str) -> Result<String, String> {
        if !self.module.has_helper("fen_join") {
            let mut written = Ok(());
            let body = self.written_apart(|emit| {
                "entry".clone_into(&mut emit.current);
                written = emit.join_body("%separator", "%list");
            });
            written?;
            self.module.add_helper(
                "fen_join",
                format!(
                    "define internal {HEADER} @fen_join({HEADER} %separator, ptr %list) #0 noinline {{\nentry:\n{body}}}\n\n"
                ),
            );
        }
        let joined = self.temp();
        self.line(&format!("{joined} = call {HEADER} @fen_join({HEADER} {separator}, ptr {list})"));
        Ok(joined)
    }

    fn join_body(&mut self, separator: &str, list: &str) -> Result<(), String> {
        use fennec_rt::embed::layout::{TEXT_BYTES, TEXT_CHARS};
        self.declare("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)");
        self.declare("declare ptr @fennec_str_with_room(i64) nounwind");
        let count = self.list_length(list);
        let (few, small, many) = (self.temp(), self.label("join_few"), self.label("join_many"));
        self.line(&format!("{few} = icmp ult i64 {count}, 2"));
        self.line(&format!("br i1 {few}, label %{small}, label %{many}"));
        self.start_block(&small);
        let (none, one, empty) = (self.temp(), self.label("join_one"), self.label("join_none"));
        self.line(&format!("{none} = icmp eq i64 {count}, 0"));
        self.line(&format!("br i1 {none}, label %{empty}, label %{one}"));
        self.start_block(&empty);
        let nothing = self.literal_header("");
        self.line(&format!("ret {HEADER} {nothing}"));
        self.start_block(&one);
        let only = self.joined_item(list, "0");
        self.retain_text(&only);
        self.line(&format!("ret {HEADER} {only}"));
        self.start_block(&many);
        let (bytes_so_far, chars_so_far) = (self.place_for(&Kind::Int), self.place_for(&Kind::Int));
        for (more, so_far) in [
            (self.header_byte_length(separator), &bytes_so_far),
            (self.header_chars(separator), &chars_so_far),
        ] {
            let (gaps, between) = (self.temp(), self.temp());
            self.line(&format!("{gaps} = sub i64 {count}, 1"));
            self.line(&format!("{between} = mul i64 {gaps}, {more}"));
            self.line(&format!("store i64 {between}, ptr {so_far}"));
        }
        self.each_position(&count, |emit, position| {
            let item = emit.joined_item(list, position);
            let (bytes, chars) = (emit.header_byte_length(&item), emit.header_chars(&item));
            emit.add_to(&bytes_so_far, &bytes);
            emit.add_to(&chars_so_far, &chars);
            Ok(())
        })?;
        let (bytes, chars, fits) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{bytes} = load i64, ptr {bytes_so_far}"));
        self.line(&format!("{chars} = load i64, ptr {chars_so_far}"));
        self.line(&format!("{fits} = icmp ule i64 {bytes}, 23"));
        let (block, write, short, long) = (
            self.label("join_block"),
            self.label("join_write"),
            self.label("join_short"),
            self.label("join_long"),
        );
        let out = self.place_for_text();
        self.line(&format!("store {HEADER} zeroinitializer, ptr {out}"));
        let before = self.current.clone();
        self.line(&format!("br i1 {fits}, label %{write}, label %{block}"));
        self.start_block(&block);
        let made = self.temp();
        self.line(&format!("{made} = call ptr @fennec_str_with_room(i64 {bytes})"));
        for (count, word) in [(&bytes, TEXT_BYTES), (&chars, TEXT_CHARS)] {
            let word_at = self.offset(&made, word.unsigned_abs());
            self.line(&format!("store i64 {count}, ptr {word_at}{HEADER_ACCESS}"));
        }
        let made_start = self.offset(&made, crate::emit::TEXT_START);
        let made_header = self.text_of_long_block(&made, &bytes);
        let made_in = self.current.clone();
        self.line(&format!("br label %{write}"));
        self.start_block(&write);
        let (start, held) = (self.temp(), self.temp());
        self.line(&format!(
            "{held} = phi {HEADER} [ zeroinitializer, %{before} ], [ {made_header}, %{made_in} ]"
        ));
        self.line(&format!("{start} = phi ptr [ {out}, %{before} ], [ {made_start}, %{made_in} ]"));
        let at = self.place_for(&Kind::Int);
        self.line(&format!("store i64 0, ptr {at}"));
        self.each_position(&count, |emit, position| {
            let (first, gap, item) = (emit.temp(), emit.label("join_gap"), emit.label("join_item"));
            emit.line(&format!("{first} = icmp eq i64 {position}, 0"));
            emit.line(&format!("br i1 {first}, label %{item}, label %{gap}"));
            emit.start_block(&gap);
            emit.put_text(separator, (&start, &at, &bytes));
            emit.line(&format!("br label %{item}"));
            emit.start_block(&item);
            let text = emit.joined_item(list, position);
            emit.put_text(&text, (&start, &at, &bytes));
            Ok(())
        })?;
        self.line(&format!("br i1 {fits}, label %{short}, label %{long}"));
        self.start_block(&short);
        let (tag, byte, tag_at, header) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{tag} = or i64 {bytes}, 128"));
        self.line(&format!("{byte} = trunc i64 {tag} to i8"));
        self.line(&format!("{tag_at} = getelementptr inbounds i8, ptr {out}, i64 23"));
        self.line(&format!("store i8 {byte}, ptr {tag_at}"));
        self.line(&format!("{header} = load {HEADER}, ptr {out}"));
        self.line(&format!("ret {HEADER} {header}"));
        self.start_block(&long);
        self.line(&format!("ret {HEADER} {held}"));
        Ok(())
    }

    /// The header of the text at a position in a list of them.
    fn joined_item(&mut self, list: &str, position: &str) -> String {
        let (at, header) = (self.item_address(list, HEADER, position), self.temp());
        self.line(&format!("{header} = load {HEADER}, ptr {at}{ITEM_ACCESS}"));
        header
    }

    /// Adds to a count kept at `place`.
    fn add_to(&mut self, place: &str, more: &str) {
        let (count, sum) = (self.temp(), self.temp());
        self.line(&format!("{count} = load i64, ptr {place}"));
        self.line(&format!("{sum} = add i64 {count}, {more}"));
        self.line(&format!("store i64 {sum}, ptr {place}"));
    }

    /// Copies a text's bytes into those at `start`, from the place kept in `at`, which moves past
    /// them, of `whole` there will be.
    fn put_text(&mut self, text: &str, (start, at, whole): (&str, &str, &str)) {
        let length = self.header_byte_length(text);
        let (place, to, left, roomy) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{place} = load i64, ptr {at}"));
        self.line(&format!("{to} = getelementptr inbounds i8, ptr {start}, i64 {place}"));
        self.line(&format!("{left} = sub i64 {whole}, {place}"));
        self.line(&format!("{roomy} = icmp uge i64 {left}, 24"));
        let (inline, words, bytes, block, done) = (
            self.label("put_inline"),
            self.label("put_words"),
            self.label("put_bytes"),
            self.label("put_block"),
            self.label("put_done"),
        );
        let in_block = self.header_in_block(text);
        self.line(&format!("br i1 {in_block}, label %{block}, label %{inline}"));
        self.start_block(&inline);
        self.line(&format!("br i1 {roomy}, label %{words}, label %{bytes}"));
        // The last word's top byte is the length, so it's left out.
        self.start_block(&words);
        let last = self.temp();
        let [first, second, third] = [0, 1, 2].map(|word| self.header_word(text, word));
        self.line(&format!("{last} = and i64 {third}, {}", (1_u64 << 56) - 1));
        for (word, held) in [(0, &first), (8, &second), (16, &last)] {
            let word_at = self.offset(&to, word);
            self.line(&format!("store i64 {held}, ptr {word_at}, align 1"));
        }
        self.line(&format!("br label %{done}"));
        self.start_block(&bytes);
        let place = self.place_for_text();
        self.line(&format!("store {HEADER} {text}, ptr {place}"));
        self.small_copy(&to, &place, &length);
        self.line(&format!("br label %{done}"));
        self.start_block(&block);
        let held = self.header_block(text);
        let from = self.offset(&held, crate::emit::TEXT_START);
        self.line(&format!("call void @llvm.memcpy.p0.p0.i64(ptr {to}, ptr {from}, i64 {length}, i1 false)"));
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        self.add_to(at, &length);
    }

    /// A header's length in characters: a block's count, or an inline string's bytes that
    /// don't continue a character, worked out only for an inline one.
    pub(crate) fn header_chars(&mut self, header: &str) -> String {
        use fennec_rt::embed::layout::TEXT_CHARS;
        let in_block = self.header_in_block(header);
        let (block_path, inline_path, done) =
            (self.label("chars_block"), self.label("chars_inline"), self.label("chars_done"));
        self.line(&format!("br i1 {in_block}, label %{block_path}, label %{inline_path}"));
        self.start_block(&block_path);
        let first = self.header_word(header, 0);
        let (block, chars_at, counted) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{block} = inttoptr i64 {first} to ptr"));
        self.line(&format!(
            "{chars_at} = getelementptr inbounds i8, ptr {block}, i64 {}",
            TEXT_CHARS.unsigned_abs()
        ));
        self.line(&format!("{counted} = load i64, ptr {chars_at}"));
        let block_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&inline_path);
        // All ASCII, it has as many characters as bytes. The bytes of any other are counted out of
        // line, so a loop asking for a length stays small enough to go where it's called.
        let (length, plain) = (self.inline_length(header), self.inline_ascii(header));
        let ascii_end = self.current.clone();
        let wide = self.label("chars_wide");
        self.line(&format!("br i1 {plain}, label %{done}, label %{wide}"));
        self.start_block(&wide);
        self.inline_chars_helper();
        let [a, b, c] = [0, 1, 2].map(|word| self.header_word(header, word));
        let inline = self.temp();
        self.line(&format!(
            "{inline} = call preserve_mostcc i64 @fen_inline_chars(i64 {a}, i64 {b}, i64 {c}, i64 {length})"
        ));
        let inline_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let chars = self.temp();
        self.line(&format!(
            "{chars} = phi i64 [ {counted}, %{block_end} ], [ {length}, %{ascii_end} ], [ {inline}, %{inline_end} ]"
        ));
        chars
    }

    /// Defines `@fen_inline_chars(a, b, c, length)`: how many characters an inline header's text has,
    /// given how many bytes: those that don't go on a character, which `10xxxxxx` does in UTF-8. It
    /// keeps its caller's registers, and its answer comes from the header alone.
    fn inline_chars_helper(&mut self) {
        self.declare("declare i64 @llvm.ctpop.i64(i64)");
        let mut body = String::new();
        for (at, word) in ["%a", "%b", "%low"].into_iter().enumerate() {
            let _ = write!(
                body,
                "  %shifted_{at} = shl i64 {word}, 1
  %not_next_{at} = xor i64 %shifted_{at}, -1
  %high_{at} = and i64 {word}, %not_next_{at}
  %on_{at} = and i64 %high_{at}, -9187201950435737472
  %count_{at} = call i64 @llvm.ctpop.i64(i64 %on_{at})
  %chars_{} = sub i64 {}, %count_{at}
",
                at + 1,
                if at == 0 { "%length".to_owned() } else { format!("%chars_{at}") },
            );
        }
        self.module.add_helper(
            "fen_inline_chars",
            format!(
                "define internal preserve_mostcc i64 @fen_inline_chars(i64 %a, i64 %b, i64 %c, i64 %length) #0 noinline memory(none) {{
entry:
  %low = and i64 %c, 72057594037927935
{body}  ret i64 %chars_3
}}

"
            ),
        );
    }

    /// `text.code()` on a header: one ASCII byte inline is its own code, and anything else
    /// goes to the runtime, which fails if it isn't one character.
    pub(crate) fn header_code(
        &mut self,
        dest: fennec_ir::LocalId,
        text: &str,
        known: Known,
        span: fennec_syntax::Span,
    ) -> Result<(), String> {
        let (first, last) = (self.header_word(text, 0), self.header_word(text, 2));
        let mut quick = self.temp();
        self.line(&format!("{quick} = icmp ult i64 {first}, 128"));
        // Of one character, a first byte below 0x80 is all there is. Any other is asked whether
        // it's inline and one byte long.
        if known != Known::Character {
            let (one_byte, both) = (self.temp(), self.temp());
            self.line(&format!("{one_byte} = icmp eq i64 {last}, -9151314442816847872"));
            self.line(&format!("{both} = and i1 {one_byte}, {quick}"));
            quick = both;
        }
        let (fast, slow, done) =
            (self.label("code_byte"), self.label("code_runtime"), self.label("code_done"));
        self.line(&format!("br i1 {quick}, label %{fast}, label %{slow}, !prof !8"));
        self.start_block(&fast);
        self.line(&format!("br label %{done}"));
        self.start_block(&slow);
        self.declare("declare i64 @fennec_str_code(ptr, i64, i64) nounwind");
        let (from, to) = self.place_in_source(span);
        let counted = self.on_blocks([text], |emit, [block]| {
            let counted = emit.temp();
            emit.line(&format!("{counted} = call i64 @fennec_str_code(ptr {block}, i64 {from}, i64 {to})"));
            counted
        });
        self.leave_if_failed();
        let slow_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let code = self.temp();
        self.line(&format!("{code} = phi i64 [ {first}, %{fast} ], [ {counted}, %{slow_end} ]"));
        self.assign(dest, &code)
    }

    /// `text.isdigit()` on a header, as std's says it: one or more of the digits 0 to 9. Looking
    /// at bytes gives the same answer as looking at characters, as every byte of a character
    /// that isn't ASCII is above `9`. Of one character it comes down to a byte's range.
    pub(crate) fn header_isdigit(
        &mut self,
        dest: fennec_ir::LocalId,
        text: &fennec_ir::Operand,
        span: fennec_syntax::Span,
    ) -> Result<(), String> {
        let (header, _) = self.operand(text)?;
        if self.known_text(text, &header, span) == Known::Character {
            let (only, past_zero, digit) = (self.header_word(&header, 0), self.temp(), self.temp());
            self.line(&format!("{past_zero} = add i64 {only}, -48"));
            self.line(&format!("{digit} = icmp ult i64 {past_zero}, 10"));
            return self.assign(dest, &digit);
        }
        self.digits_in(dest, &header)
    }

    /// Whether a string of any length is digits, and there are any.
    fn digits_in(&mut self, dest: fennec_ir::LocalId, text: &str) -> Result<(), String> {
        self.module.add_helper(
            "fen_digits",
            "define internal i1 @fen_digits(ptr %bytes, i64 %length) #0 {\nentry:\n  %any = icmp ne i64 %length, 0\n  br i1 %any, label %next, label %no\nnext:\n  %at = phi i64 [ 0, %entry ], [ %after, %digit ]\n  %place = getelementptr inbounds i8, ptr %bytes, i64 %at\n  %byte = load i8, ptr %place\n  %off = add i8 %byte, -48\n  %is = icmp ult i8 %off, 10\n  br i1 %is, label %digit, label %no\ndigit:\n  %after = add i64 %at, 1\n  %more = icmp ult i64 %after, %length\n  br i1 %more, label %next, label %yes\nyes:\n  ret i1 true\nno:\n  ret i1 false\n}\n\n".to_owned(),
        );
        // Of one byte, as a character read from a text is, it's a range with nothing in memory.
        let (one, several, answered) =
            (self.label("digits_one"), self.label("digits_several"), self.label("digits_done"));
        let (only, last) = (self.header_word(text, 0), self.header_word(text, 2));
        let (single, past_zero, digit) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{single} = icmp eq i64 {last}, -9151314442816847872"));
        self.line(&format!("br i1 {single}, label %{one}, label %{several}"));
        self.start_block(&one);
        self.line(&format!("{past_zero} = add i64 {only}, -48"));
        self.line(&format!("{digit} = icmp ult i64 {past_zero}, 10"));
        self.line(&format!("br label %{answered}"));
        self.start_block(&several);
        let in_block = self.header_in_block(text);
        let (block_path, inline_path, join) =
            (self.label("digits_block"), self.label("digits_inline"), self.label("digits_join"));
        self.line(&format!("br i1 {in_block}, label %{block_path}, label %{inline_path}"));
        self.start_block(&block_path);
        let (first, block_length) = (self.header_word(text, 0), self.header_word(text, 1));
        let block = self.temp();
        self.line(&format!("{block} = inttoptr i64 {first} to ptr"));
        let start = self.offset(&block, crate::emit::TEXT_START);
        self.line(&format!("br label %{join}"));
        self.start_block(&inline_path);
        let place = self.place_for_text();
        self.line(&format!("store {HEADER} {text}, ptr {place}"));
        let inline_length = self.inline_length(text);
        self.line(&format!("br label %{join}"));
        self.start_block(&join);
        let (bytes, length, digits) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{bytes} = phi ptr [ {start}, %{block_path} ], [ {place}, %{inline_path} ]"));
        self.line(&format!(
            "{length} = phi i64 [ {block_length}, %{block_path} ], [ {inline_length}, %{inline_path} ]"
        ));
        self.line(&format!("{digits} = call i1 @fen_digits(ptr {bytes}, i64 {length})"));
        self.line(&format!("br label %{answered}"));
        self.start_block(&answered);
        let answer = self.temp();
        self.line(&format!("{answer} = phi i1 [ {digit}, %{one} ], [ {digits}, %{join} ]"));
        self.assign(dest, &answer)
    }

    /// `text.startswith(part)`, or `text.endswith(part)` with `at_end`, on two headers: their bytes
    /// compared where they are, with no slice made and no call. Comparing bytes is comparing
    /// characters, as both are UTF-8.
    pub(crate) fn header_affix(
        &mut self,
        dest: fennec_ir::LocalId,
        (text, part): (&fennec_ir::Operand, &fennec_ir::Operand),
        at_end: bool,
    ) -> Result<(), String> {
        let ((text, _), (part, _)) = (self.operand(text)?, self.operand(part)?);
        let (text_bytes, text_length) = (self.header_bytes(&text), self.header_byte_length(&text));
        let (part_bytes, part_length) = (self.header_bytes(&part), self.header_byte_length(&part));
        let fits = self.temp();
        self.line(&format!("{fits} = icmp ule i64 {part_length}, {text_length}"));
        let before = self.current.clone();
        let (compare, done) = (self.label("affix_compare"), self.label("affix_done"));
        self.line(&format!("br i1 {fits}, label %{compare}, label %{done}"));
        self.start_block(&compare);
        let from = if at_end {
            let (start, from) = (self.temp(), self.temp());
            self.line(&format!("{start} = sub i64 {text_length}, {part_length}"));
            self.line(&format!("{from} = getelementptr inbounds i8, ptr {text_bytes}, i64 {start}"));
            from
        } else {
            text_bytes
        };
        self.declare("declare i32 @memcmp(ptr, ptr, i64)");
        let (order, same) = (self.temp(), self.temp());
        self.line(&format!("{order} = call i32 @memcmp(ptr {from}, ptr {part_bytes}, i64 {part_length})"));
        self.line(&format!("{same} = icmp eq i32 {order}, 0"));
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let found = self.temp();
        self.line(&format!("{found} = phi i1 [ false, %{before} ], [ {same}, %{compare} ]"));
        self.assign(dest, &found)
    }

    /// A word of a header's block at `offset`, read only when it's in a block, and 0 otherwise.
    fn block_word(&mut self, header: &str, offset: i32) -> String {
        let in_block = self.header_in_block(header);
        let before = self.current.clone();
        let (read, done) = (self.label("block_word"), self.label("block_word_done"));
        self.line(&format!("br i1 {in_block}, label %{read}, label %{done}"));
        self.start_block(&read);
        let first = self.header_word(header, 0);
        let (block, at, word) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{block} = inttoptr i64 {first} to ptr"));
        self.line(&format!("{at} = getelementptr inbounds i8, ptr {block}, i64 {}", offset.unsigned_abs()));
        self.load_length(&word, &at);
        let read_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let result = self.temp();
        self.line(&format!("{result} = phi i64 [ {word}, %{read_end} ], [ 0, %{before} ]"));
        result
    }

    /// A piece put on the end of the block pieces are joined into, as a header.
    pub(crate) fn append_piece(&mut self, block: &str, piece: &str) -> String {
        self.append_header(block, piece)
    }

    /// What kind of value an operand is, without making it.
    pub(crate) fn operand_kind(&self, operand: &fennec_ir::Operand) -> Result<Kind, String> {
        use fennec_ir::Operand;
        Ok(match operand {
            Operand::Local(local) => self.kind_of(*local)?.clone(),
            Operand::Int(_) => Kind::Int,
            Operand::Float(_) => Kind::Float,
            Operand::Bool(_) => Kind::Bool,
            Operand::Str(_) => Kind::Str,
            Operand::Bytes(_) => Kind::Bytes,
            Operand::None => Kind::Unit,
        })
    }

    /// `strip` (0), `lstrip` (1) or `rstrip` (2) of a header. An ASCII text with nothing to come off, as
    /// most have, is itself, and a short one is cut here, from its bytes. The runtime does the rest.
    pub(crate) fn header_strip(&mut self, text: &str, which: i64) -> String {
        let in_block = self.header_in_block(text);
        let ascii = self.header_ascii(text);
        let (fast, slow, done) =
            (self.label("strip_inline"), self.label("strip_block"), self.label("strip_done"));
        self.line(&format!("br i1 {ascii}, label %{fast}, label %{slow}, !prof !8"));
        self.start_block(&fast);
        let (front, back) = (crate::text::space_test("%fb", "fw"), crate::text::space_test("%bb", "bw"));
        self.module.add_helper(
            "fen_strip_range",
            format!(
                "define internal void @fen_strip_range(ptr %body, i64 %n, i64 %which, ptr %out) #0 {{\nentry:\n  %keep_front = icmp eq i64 %which, 2\n  br i1 %keep_front, label %ends, label %front_loop\nfront_loop:\n  %s = phi i64 [ 0, %entry ], [ %s_next, %front_on ]\n  %s_in = icmp ult i64 %s, %n\n  br i1 %s_in, label %front_test, label %ends\nfront_test:\n  %fp = getelementptr inbounds i8, ptr %body, i64 %s\n  %fb = load i8, ptr %fp\n{front}  br i1 %fw, label %front_on, label %ends\nfront_on:\n  %s_next = add i64 %s, 1\n  br label %front_loop\nends:\n  %start = phi i64 [ 0, %entry ], [ %s, %front_loop ], [ %s, %front_test ]\n  %keep_back = icmp eq i64 %which, 1\n  br i1 %keep_back, label %scanned, label %back_loop\nback_loop:\n  %e = phi i64 [ %n, %ends ], [ %e_less, %back_on ]\n  %e_in = icmp ugt i64 %e, %start\n  br i1 %e_in, label %back_test, label %scanned\nback_test:\n  %e_less = sub i64 %e, 1\n  %bp = getelementptr inbounds i8, ptr %body, i64 %e_less\n  %bb = load i8, ptr %bp\n{back}  br i1 %bw, label %back_on, label %scanned\nback_on:\n  br label %back_loop\nscanned:\n  %end = phi i64 [ %n, %ends ], [ %e, %back_loop ], [ %e, %back_test ]\n  store i64 %start, ptr %out\n  %end_at = getelementptr inbounds i64, ptr %out, i64 1\n  store i64 %end, ptr %end_at\n  ret void\n}}\n\n"
            ),
        );
        let (bytes, length) = (self.header_bytes(text), self.header_byte_length(text));
        let range = self.label("%strip_range");
        let _ = writeln!(self.allocas, "  {range} = alloca [2 x i64]");
        self.line(&format!(
            "call void @fen_strip_range(ptr {bytes}, i64 {length}, i64 {which}, ptr {range})"
        ));
        let (end_at, start, end, size, from) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{start} = load i64, ptr {range}"));
        self.line(&format!("{end_at} = getelementptr inbounds i64, ptr {range}, i64 1"));
        self.line(&format!("{end} = load i64, ptr {end_at}"));
        self.line(&format!("{size} = sub i64 {end}, {start}"));
        self.line(&format!("{from} = getelementptr inbounds i8, ptr {bytes}, i64 {start}"));
        // With nothing to strip, it's the same header, and has another owner.
        let (whole, same, less, part_label) =
            (self.temp(), self.label("strip_same"), self.label("strip_less"), self.label("strip_part"));
        self.line(&format!("{whole} = icmp eq i64 {size}, {length}"));
        self.line(&format!("br i1 {whole}, label %{same}, label %{less}"));
        self.start_block(&same);
        self.retain_text(text);
        let all = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&less);
        self.line(&format!("br i1 {in_block}, label %{slow}, label %{part_label}"));
        self.start_block(&part_label);
        let piece = self.inline_from(&from, &size);
        let fast_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&slow);
        let stripped = self.on_blocks([text], |emit, [block]| emit.strip_text(&block, which));
        let other = self.text_from_block(&stripped);
        let slow_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let result = self.temp();
        self.line(&format!(
            "{result} = phi {HEADER} [ {text}, %{all} ], [ {piece}, %{fast_end} ], [ {other}, %{slow_end} ]"
        ));
        result
    }

    /// Which of two headers comes first, as -1, 0 or 1. Two inline ones compare here: their
    /// bytes, zero after the end, as big-endian words, then their lengths. Others are compared
    /// where their bytes are.
    pub(crate) fn header_order(&mut self, a: &str, b: &str) -> String {
        let (a_block, b_block) = (self.header_in_block(a), self.header_in_block(b));
        let either = self.temp();
        self.line(&format!("{either} = or i1 {a_block}, {b_block}"));
        let (words, by_bytes, done) =
            (self.label("order_words"), self.label("order_bytes"), self.label("order_done"));
        self.line(&format!("br i1 {either}, label %{by_bytes}, label %{words}"));
        self.start_block(&words);
        self.declare("declare i64 @llvm.bswap.i64(i64)");
        let mut ordering = String::new();
        let (a_length, b_length) = (self.inline_length(a), self.inline_length(b));
        let (shorter, longer, low, by_length) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{shorter} = icmp ult i64 {a_length}, {b_length}"));
        self.line(&format!("{longer} = icmp ugt i64 {a_length}, {b_length}"));
        self.line(&format!("{low} = select i1 {shorter}, i64 -1, i64 0"));
        self.line(&format!("{by_length} = select i1 {longer}, i64 1, i64 {low}"));
        // From the last word back, so each earlier word decides when it differs.
        for at in (0..3).rev() {
            let (x, y) = (self.header_word(a, at), self.header_word(b, at));
            let (x, y) = if at == 2 {
                let (xm, ym) = (self.temp(), self.temp());
                self.line(&format!("{xm} = and i64 {x}, 72057594037927935"));
                self.line(&format!("{ym} = and i64 {y}, 72057594037927935"));
                (xm, ym)
            } else {
                (x, y)
            };
            let (xs, ys, less, more, same, step_low, step) =
                (self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
            self.line(&format!("{xs} = call i64 @llvm.bswap.i64(i64 {x})"));
            self.line(&format!("{ys} = call i64 @llvm.bswap.i64(i64 {y})"));
            self.line(&format!("{less} = icmp ult i64 {xs}, {ys}"));
            self.line(&format!("{more} = icmp ugt i64 {xs}, {ys}"));
            self.line(&format!("{same} = icmp eq i64 {xs}, {ys}"));
            let after = if ordering.is_empty() { by_length.clone() } else { ordering.clone() };
            self.line(&format!("{step_low} = select i1 {less}, i64 -1, i64 1"));
            self.line(&format!("{step} = select i1 {same}, i64 {after}, i64 {step_low}"));
            let _ = more;
            ordering = step;
        }
        let words_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&by_bytes);
        let counted = self.texts_order(a, b);
        let bytes_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let result = self.temp();
        self.line(&format!("{result} = phi i64 [ {ordering}, %{words_end} ], [ {counted}, %{bytes_end} ]"));
        result
    }

    /// Which of two headers comes first, wherever each holds its text, read where it is: an inline
    /// one compared with one in a block needs no block of its own.
    fn texts_order(&mut self, a: &str, b: &str) -> String {
        self.declare("declare i32 @memcmp(ptr, ptr, i64)");
        self.declare("declare i64 @llvm.umin.i64(i64, i64)");
        self.module.add_helper(
            "fen_order_bytes",
            "define internal i64 @fen_order_bytes(ptr %a, i64 %an, ptr %b, i64 %bn) #0 {
entry:
  %both = call i64 @llvm.umin.i64(i64 %an, i64 %bn)
  %order = call i32 @memcmp(ptr %a, ptr %b, i64 %both)
  %wide = sext i32 %order to i64
  %alike = icmp eq i32 %order, 0
  %longer = sub i64 %an, %bn
  %which = select i1 %alike, i64 %longer, i64 %wide
  %after = icmp sgt i64 %which, 0
  %before = icmp slt i64 %which, 0
  %low = select i1 %before, i64 -1, i64 0
  %result = select i1 %after, i64 1, i64 %low
  ret i64 %result
}

"
            .to_owned(),
        );
        let (a_bytes, a_length) = (self.header_bytes(a), self.header_byte_length(a));
        let (b_bytes, b_length) = (self.header_bytes(b), self.header_byte_length(b));
        let ordering = self.temp();
        self.line(&format!(
            "{ordering} = call i64 @fen_order_bytes(ptr {a_bytes}, i64 {a_length}, ptr {b_bytes}, i64 {b_length})"
        ));
        ordering
    }
}
