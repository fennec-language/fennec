//! The runtime on its own, called as native code calls it.

use fennec_rt::embed;
use fennec_rt::packed::Element;

use crate::mutate::Rng;

/// Values worth passing to the runtime when it isn't one it gave out.
const STRANGE: [i64; 9] = [0, 1, 2, 3, -1, 8, 4096, i64::MAX, i64::MIN];

/// The most items any one call is asked for, how many calls that make a block as big as what
/// they're given may run, and how many calls an input makes in all. Past these, an input is only
/// asking for memory, which native code may do: twelve doublings make a list of 16 million items,
/// and thousands of copies of one, or thousands of new lists of 4,096, asked for gigabytes.
const MOST_COUNT: i64 = 1 << 12;
const MOST_GROWING: usize = 12;
const MOST_CALLS: usize = 2048;

/// The calls in `CALLS` that make a block as big as what they're given, or twice it: one that
/// can double it, a copy, a sort or a slice.
const GROWING: [usize; 12] = [0, 1, 4, 5, 7, 8, 9, 10, 14, 15, 18, 22];

/// One call the runtime takes from native code, given two or three values.
type Call = fn(i64, i64, i64) -> i64;

const CALLS: [Call; 24] = [
    |a, _, _| embed::lists::grow(a),
    |a, _, _| embed::lists::unshare(a),
    |a, _, _| {
        embed::lists::clear(a);
        0
    },
    |a, b, _| embed::lists::new(a, b.clamp(0, MOST_COUNT)),
    |a, b, _| embed::lists::sorted(a, b),
    |a, b, c| embed::lists::sorted_by(a, b, c),
    |a, b, _| i64::from(embed::lists::contains(a, b)),
    |a, b, c| embed::lists::slice(a, b, c),
    |a, b, _| embed::lists::insert(a, b, 0, 0),
    |a, b, _| embed::strings::concat(a, b),
    |a, b, _| embed::strings::append(a, b),
    |a, b, _| embed::strings::char_at(a, b),
    |a, b, _| embed::strings::compare(a, b),
    |a, b, _| i64::from(embed::strings::contains(a, b)),
    |a, b, _| embed::lists::grow_by(a, b.clamp(0, MOST_COUNT)),
    |a, b, c| embed::strings::slice(a, b, c, 0, 0),
    |a, _, _| embed::strings::int_text(a),
    |a, b, _| embed::dicts::new(a, b.clamp(0, MOST_COUNT)),
    |a, b, c| embed::dicts::set(a, b, c),
    |a, _, _| embed::dicts::set_clear(a),
    |a, _, _| embed::heap::alloc(a),
    |a, _, _| {
        embed::heap::free(a);
        0
    },
    |a, _, _| embed::heap::unshare(a),
    |a, b, _| i64::from(embed::heap::equal(a, b)),
];

/// The runtime never follows an address it didn't hand out: native code calling it with anything
/// at all can make a run fail, but can't make it crash.
#[expect(clippy::unnecessary_wraps, reason = "every target has the same signature")]
pub(crate) fn runtime(input: &[u8]) -> Result<(), String> {
    run(input);
    Ok(())
}

/// Runs the calls `input` names, and says what they allocated and copied, which is counted once
/// `embed::count_allocations` has been called.
fn run(input: &[u8]) -> embed::Counts {
    let mut tables = embed::Tables::default();
    let elements = [Element::Int, Element::Float, Element::Bool, Element::Str, Element::Boxed(0)];
    tables.elements = elements.into_iter().map(std::rc::Rc::new).collect();
    tables.shapes = vec![std::rc::Rc::new(Element::Int), std::rc::Rc::new(Element::Str)];
    tables.str_shape = 2;
    embed::start(tables, fennec_rt::Inputs::default());
    // A block a call can't make for a made-up value comes back as 0, which is dropped below, rather
    // than stopping the process as it would a program, whose native code never passes one.
    embed::takes_made_up_inputs(true);
    let mut values: Vec<i64> = Vec::new();
    let mut rng = Rng::new(0, 0);
    let mut bytes = input.iter().copied();
    let mut growing = 0;
    let mut calls = 0;
    while let Some(which) = bytes.next() {
        if calls == MOST_CALLS {
            break;
        }
        calls += 1;
        let mut value = |values: &[i64]| {
            let choice = usize::from(bytes.next().unwrap_or(0));
            if choice % 4 == 0 {
                STRANGE.get(choice / 4 % STRANGE.len()).copied().unwrap_or(0)
            } else if choice % 4 == 1 {
                i64::from_le_bytes(rng.next().to_le_bytes())
            } else {
                values.get(choice % values.len().max(1)).copied().unwrap_or(0)
            }
        };
        let (a, b, c) = (value(&values), value(&values), value(&values));
        let at = usize::from(which) % CALLS.len();
        if GROWING.contains(&at) {
            if growing == MOST_GROWING {
                continue;
            }
            growing += 1;
        }
        if let Some(call) = CALLS.get(at) {
            let made = call(a, b, c);
            if made != 0 {
                values.push(made);
            }
        }
        let _ = embed::next_test();
    }
    embed::takes_made_up_inputs(false);
    let (_, _, leftovers) = embed::finish();
    leftovers.counts
}

#[cfg(test)]
mod tests {
    use super::{run, runtime};
    use fennec_rt::embed;

    #[test]
    fn the_runtime_takes_any_calls() {
        assert_eq!(runtime(b""), Ok(()));
        let every_call: Vec<u8> = (0_u8..=255).collect();
        assert_eq!(runtime(&every_call), Ok(()));
    }

    /// Two inputs the fuzzer stopped for holding past its 4 GiB: about 20,000 copies of a grown
    /// list, made by `heap::unshare`, which wasn't counted with the calls that grow what they're
    /// given. Each now asks for far less.
    #[test]
    fn copies_of_a_grown_list_ask_for_little() {
        embed::count_allocations();
        for input in [
            include_bytes!("../found/runtime/77d939d7e4a41b75").as_slice(),
            include_bytes!("../found/runtime/5d1b61028b07ed94").as_slice(),
        ] {
            let counts = run(input);
            let asked = counts.allocated_bytes + counts.copied_bytes;
            assert!(asked < 1 << 30, "{asked} bytes: {counts:?}");
        }
    }
}
