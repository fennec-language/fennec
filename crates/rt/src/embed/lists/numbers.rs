//! Numbers in order, a digit at a time: `sorted` and `sort` of ints, and of anything by a key that's
//! a number. A few are compared with each other, as any sort does. Many go in one pass for each 11
//! bits they differ in, so a list of 300,000 with keys up to 1,000 takes a single pass.

/// How many bits a pass sorts by.
const DIGIT_BITS: u32 = 11;
const DIGITS: usize = 1 << DIGIT_BITS;
const LAST_DIGIT: u64 = (1 << DIGIT_BITS) - 1;

/// The fewest numbers worth a pass, which counts every digit there could be.
const MANY: usize = 1 << DIGIT_BITS;

/// These numbers from the lowest up.
pub(super) fn in_order(numbers: Vec<u64>) -> Vec<u64> {
    in_order_from(numbers, 0)
}

/// The places of `keys` from the lowest key up, those with the same key staying as they were.
pub(super) fn places_in_order(keys: impl Iterator<Item = u64> + Clone) -> Vec<usize> {
    let (count, lowest, highest) = keys
        .clone()
        .fold((0_u64, u64::MAX, 0), |(count, low, high), key| (count + 1, low.min(key), high.max(key)));
    // Each key goes above its place in one number, which orders the same way as the pair. Counted
    // from the lowest key, most keys leave a place room beside them.
    let place_bits = count.bit_width();
    if highest.saturating_sub(lowest).leading_zeros() >= place_bits {
        let numbers = keys.zip(0_u64..).map(|(key, place)| (key - lowest) << place_bits | place).collect();
        let place = |number: u64| usize::try_from(number & ((1 << place_bits) - 1)).unwrap_or(0);
        return in_order_from(numbers, place_bits).into_iter().map(place).collect();
    }
    let mut order: Vec<(u64, usize)> = keys.zip(0..).collect();
    order.sort_unstable();
    order.into_iter().map(|(_, place)| place).collect()
}

/// These numbers from the lowest up, where any alike from bit `from` up are in order already.
fn in_order_from(mut numbers: Vec<u64>, from: u32) -> Vec<u64> {
    if numbers.is_sorted() {
        return numbers;
    }
    if numbers.len() < MANY {
        numbers.sort_unstable();
        return numbers;
    }
    let (every, any) = numbers.iter().fold((u64::MAX, 0), |(every, any), n| (every & n, any | n));
    let differ = every ^ any;
    let mut sorted = vec![0; numbers.len()];
    let mut digit_at = from.max(differ.trailing_zeros());
    while digit_at < differ.bit_width() {
        by_digit(&numbers, &mut sorted, digit_at);
        std::mem::swap(&mut numbers, &mut sorted);
        digit_at += DIGIT_BITS;
    }
    numbers
}

/// Puts `numbers` in `sorted` by the digit at a bit, those with the same digit staying as they were.
fn by_digit(numbers: &[u64], sorted: &mut [u64], digit_at: u32) {
    let digit = |number: u64| usize::try_from(number >> digit_at & LAST_DIGIT).unwrap_or(0);
    // Where the next number with each digit goes: after all those with lower ones.
    let mut next = [0_usize; DIGITS];
    for number in numbers {
        if let Some(count) = next.get_mut(digit(*number)) {
            *count += 1;
        }
    }
    let mut before = 0;
    for next in &mut next {
        before += std::mem::replace(next, before);
    }
    for number in numbers {
        if let Some(next) = next.get_mut(digit(*number))
            && let Some(place) = sorted.get_mut(*next)
        {
            *place = *number;
            *next += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MANY, in_order, places_in_order};

    /// Numbers that look random, the same each run, keeping the bits in `mask`.
    fn numbers(count: usize, mask: u64) -> Vec<u64> {
        let mut seed = 42_u64;
        let next = || {
            seed = seed.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1);
            (seed ^ (seed >> 29)) & mask
        };
        std::iter::repeat_with(next).take(count).collect()
    }

    /// Few and many, of every width, all alike, and in order already or backwards: numbers and
    /// places come out as std's stable sort puts them.
    #[test]
    fn numbers_and_places_come_out_as_a_stable_sort_puts_them() {
        for count in [0, 1, 2, 100, MANY - 1, MANY, 3 * MANY + 7] {
            for mask in [0, 1, 0x3FF, 0xFFF0_0000, u64::MAX >> 14, u64::MAX, 1 << 63] {
                let given = numbers(count, mask);
                let mut backwards = given.clone();
                backwards.sort_unstable();
                backwards.reverse();
                for numbers in [given, backwards] {
                    let mut wanted = numbers.clone();
                    wanted.sort_unstable();
                    assert_eq!(in_order(numbers.clone()), wanted, "{count} of {mask:#x}");
                    assert_eq!(in_order(wanted.clone()), wanted, "{count} of {mask:#x} in order");
                    let mut places: Vec<usize> = (0..count).collect();
                    places.sort_by_key(|place| numbers[*place]);
                    assert_eq!(places_in_order(numbers.iter().copied()), places, "{count} of {mask:#x}");
                }
            }
        }
    }
}
