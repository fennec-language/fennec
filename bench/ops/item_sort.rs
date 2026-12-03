//! The twin of `item_sort.fen`, done the idiomatic way: `items.sort_by_key` on a list of 16 structs, turned round first.

use std::hint::black_box;

#[derive(Clone)]
#[allow(dead_code)]
enum Outcome {
    Good(i64),
    Bad(String),
}

#[derive(Clone)]
#[allow(dead_code)]
struct Inner {
    label: String,
    weights: Vec<i64>,
}

#[derive(Clone)]
#[allow(dead_code)]
struct Item {
    id: i64,
    name: String,
    tags: Vec<String>,
    scores: Vec<i64>,
    inner: Inner,
    state: Outcome,
}

fn make(n: i64) -> Item {
    Item {
        id: n,
        name: format!("a name long enough for a block {n}"),
        tags: vec!["one".to_owned(), "two".to_owned()],
        scores: vec![n, n + 1],
        inner: Inner { label: format!("a label long enough for a block {n}"), weights: vec![n] },
        state: Outcome::Bad(format!("a reason long enough for a block {n}")),
    }
}

// The allocator Fennec's programs use, so the two sides differ only in their own code (#2934).
// `fennec-bench` builds it with `--cfg system_allocator` too, on the system's, for reference.
#[cfg(not(system_allocator))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let ops = black_box(20_000_i64);
    let shift = black_box(0_i64);
    let mut items: Vec<Item> = (0..16).map(|n| make(n + shift)).collect();
    let one = make(7 + shift);
    let mut total: i64 = 0;
    for at in 0..ops {
        items.reverse();
        items.sort_by_key(|item| item.id);
        total += items[(at % 16) as usize].id;
    }
    println!("{total} {} {} {}", items.len(), items[shift as usize].id, one.name);
}
