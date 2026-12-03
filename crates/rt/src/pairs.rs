//! A dict's keys and values, in the order they were added. A dict of more than a few keys
//! finds them through a hash table of their places, made the first time it's needed, so
//! looking one up doesn't take as long as the dict is long.

use std::cell::RefCell;

use crate::value::Value;

/// The most keys found by looking through them all.
const FEW: usize = 16;

const MIX: u64 = 0x9E37_79B9_7F4A_7C15;

/// Where each key is: slots holding a place plus one, or zero, and each place's hash.
#[derive(Clone, Debug)]
struct Index {
    slots: Vec<u32>,
    hashes: Vec<u64>,
}

impl Index {
    fn with_room(keys: usize) -> Index {
        Index { slots: vec![0; (keys * 2).max(FEW).next_power_of_two()], hashes: Vec::with_capacity(keys) }
    }

    /// Adds the next place, with its hash.
    fn add(&mut self, hash: u64) {
        if (self.hashes.len() + 1) * 4 > self.slots.len() * 3 {
            let hashes = std::mem::take(&mut self.hashes);
            *self = Index::with_room(hashes.len() * 2);
            for hash in hashes {
                self.add(hash);
            }
        }
        let mask = self.slots.len() - 1;
        let mut slot = usize::try_from(hash).unwrap_or(0) & mask;
        while self.slots.get(slot).is_some_and(|taken| *taken != 0) {
            slot = (slot + 1) & mask;
        }
        self.hashes.push(hash);
        if let Some(taken) = self.slots.get_mut(slot) {
            *taken = u32::try_from(self.hashes.len()).unwrap_or(0);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Pairs {
    items: Vec<(Value, Value)>,
    index: RefCell<Option<Index>>,
}

impl From<Vec<(Value, Value)>> for Pairs {
    /// Pairs whose keys are already different from each other.
    fn from(items: Vec<(Value, Value)>) -> Pairs {
        Pairs { items, index: RefCell::new(None) }
    }
}

impl std::ops::Deref for Pairs {
    type Target = [(Value, Value)];

    fn deref(&self) -> &Self::Target {
        &self.items
    }
}

impl Pairs {
    /// A key's place.
    pub(crate) fn find(&self, key: &Value) -> Option<usize> {
        self.find_walking(key, &mut 0)
    }

    /// A key's place, adding to `walked` each place looked at to find it: keys that hash alike sit
    /// in one run of the table, and a lookup walks all of it.
    pub(crate) fn find_walking(&self, key: &Value, walked: &mut usize) -> Option<usize> {
        if self.items.len() <= FEW {
            *walked += self.items.len();
            return self.items.iter().position(|(existing, _)| existing == key);
        }
        let mut index = self.index.borrow_mut();
        let index = index.get_or_insert_with(|| {
            let mut made = Index::with_room(self.items.len());
            for (existing, _) in &self.items {
                made.add(hash_of(existing));
            }
            made
        });
        let hash = hash_of(key);
        let mask = index.slots.len() - 1;
        let mut slot = usize::try_from(hash).unwrap_or(0) & mask;
        loop {
            *walked += 1;
            let place =
                index.slots.get(slot).and_then(|taken| usize::try_from(*taken).ok())?.checked_sub(1)?;
            if index.hashes.get(place) == Some(&hash)
                && self.items.get(place).is_some_and(|(existing, _)| existing == key)
            {
                return Some(place);
            }
            slot = (slot + 1) & mask;
        }
    }

    /// A key's value.
    pub(crate) fn get(&self, key: &Value) -> Option<&Value> {
        self.items.get(self.find(key)?).map(|(_, value)| value)
    }

    /// A key's value, to change it.
    pub(crate) fn get_mut(&mut self, key: &Value) -> Option<&mut Value> {
        let place = self.find(key)?;
        self.items.get_mut(place).map(|(_, value)| value)
    }

    /// Gives a key a value, adding the key on the end if it's new.
    pub(crate) fn set(&mut self, key: Value, value: Value) {
        if let Some(slot) = self.get_mut(&key) {
            *slot = value;
            return;
        }
        if let Some(index) = self.index.get_mut() {
            index.add(hash_of(&key));
        }
        self.items.push((key, value));
    }
}

/// A hash that's the same for any two values `==` says are equal.
pub(crate) fn hash_of(value: &Value) -> u64 {
    hash_with(0, mixed, value)
}

/// A value's hash from `start`, each word taken in by `mix`.
pub(crate) fn hash_with(start: u64, mix: fn(u64, u64) -> u64, value: &Value) -> u64 {
    let hash = hash_in(start, mix, value);
    hash ^ (hash >> 29)
}

pub(crate) fn mixed(hash: u64, word: u64) -> u64 {
    (hash.rotate_left(23) ^ word).wrapping_mul(MIX)
}

fn hash_text(hash: u64, mix: fn(u64, u64) -> u64, bytes: &[u8]) -> u64 {
    bytes.chunks(8).fold(mix(hash, u64::try_from(bytes.len()).unwrap_or(0)), |hash, chunk| {
        let mut word = [0; 8];
        for (to, from) in word.iter_mut().zip(chunk) {
            *to = *from;
        }
        mix(hash, u64::from_le_bytes(word))
    })
}

fn hash_in(hash: u64, mix: fn(u64, u64) -> u64, value: &Value) -> u64 {
    match value {
        Value::Bool(b) => mix(hash, u64::from(*b) + 1),
        Value::Int(n) => mix(hash, n.cast_unsigned()),
        Value::Float(x) => mix(hash, crate::value::float_key(*x)),
        Value::Str(text) => hash_text(hash, mix, text.as_bytes()),
        Value::Bytes(data) => hash_text(hash, mix, data),
        Value::List(items) | Value::Tuple(items) => {
            items.iter().fold(mix(hash, 7), |hash, item| hash_in(hash, mix, item))
        }
        Value::Instance(instance) => {
            let hash = hash_text(hash, mix, instance.type_name.as_bytes());
            let hash = instance.case.as_ref().map_or(hash, |case| hash_text(hash, mix, case.as_bytes()));
            instance.fields.iter().fold(hash, |hash, (_, field)| hash_in(hash, mix, field))
        }
        Value::Ok(inner) | Value::Err(inner) => hash_in(mix(hash, 11), mix, inner),
        // Equal sets or dicts can list their items in different orders, so each item is hashed on
        // its own and the hashes are added up, which no order changes. Hashed by their length
        // alone, every set of one size had one hash, and a dict of keys holding them took as long
        // to look one up in as it was long.
        Value::Set(items) => {
            let start = mix(hash, 17);
            let sum =
                items.iter().fold(0_u64, |sum, item| sum.wrapping_add(spread(hash_in(start, mix, item))));
            mix(mix(hash, u64::try_from(items.len()).unwrap_or(0)), sum)
        }
        Value::Dict(pairs) => {
            let start = mix(hash, 19);
            let sum = pairs.iter().fold(0_u64, |sum, (key, value)| {
                sum.wrapping_add(spread(hash_in(hash_in(start, mix, key), mix, value)))
            });
            mix(mix(hash, u64::try_from(pairs.len()).unwrap_or(0)), sum)
        }
        // Whatever's left is rare as a key, and looking through those is enough.
        _ => mix(hash, 13),
    }
}

/// An item's hash spread over all its bits before it's added to the others', by xorshifts and
/// multiplies (`SplitMix64`'s finish): the fast hash's last step is a multiply, which a sum would only
/// carry along, so related items would give related sums.
const fn spread(hash: u64) -> u64 {
    let hash = (hash ^ (hash >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let hash = (hash ^ (hash >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    hash ^ (hash >> 31)
}

#[cfg(test)]
mod tests;
