use std::rc::Rc;

use super::{Pairs, hash_of};
use crate::value::Value;

fn set(items: &[i64]) -> Value {
    Value::Set(Rc::new(items.iter().map(|item| Value::Int(*item)).collect()))
}

fn dict(pairs: &[(i64, i64)]) -> Value {
    Value::Dict(Rc::new(Pairs::from(
        pairs.iter().map(|(key, value)| (Value::Int(*key), Value::Int(*value))).collect::<Vec<_>>(),
    )))
}

/// A set or a dict hashes by what it holds, in whatever order it lists it. Before, it hashed by its
/// length alone, so every key holding a set of one int had one hash, and a dict of them took as long
/// to look one up in as it was long.
#[test]
fn sets_and_dicts_hash_by_what_they_hold_in_any_order() {
    assert_eq!(hash_of(&set(&[1, 2, 3])), hash_of(&set(&[3, 1, 2])));
    assert_eq!(hash_of(&dict(&[(1, 10), (2, 20)])), hash_of(&dict(&[(2, 20), (1, 10)])));
    assert_ne!(hash_of(&set(&[1])), hash_of(&set(&[2])));
    assert_ne!(hash_of(&dict(&[(1, 10)])), hash_of(&dict(&[(1, 11)])));
    assert_ne!(hash_of(&dict(&[(1, 10)])), hash_of(&dict(&[(10, 1)])));
    // Sets of one int spread over the table as the ints do.
    let hashes: std::collections::HashSet<u64> =
        (0..10_000).map(|at| hash_of(&set(&[at])) & 0xFFFF).collect();
    assert!(hashes.len() > 8_000, "{} of 10,000 low halves differ", hashes.len());
}
