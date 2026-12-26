//! A map's entries, in the order their keys were first set.
//!
//! The order is part of what a program sees, so the entries are a list. Once
//! there are more than a few, an index finds a key's entry by the key's hash;
//! without it a program that fills a map would do the square of the work.

use super::env::{QuickHasher, QuickMap};
use super::Value;
use std::hash::Hasher;
use std::ops::Deref;

/// Below this many entries, comparing each key is quicker than hashing one.
const INDEXED_FROM: usize = 12;

#[derive(Clone, Debug, Default)]
pub struct Entries {
    items: Vec<(Value, Value)>,
    /// Where the keys of each hash are; empty while there are few entries.
    index: QuickMap<u64, Vec<u32>>,
}

impl Entries {
    fn position(&self, key: &Value) -> Option<usize> {
        if self.items.len() < INDEXED_FROM {
            return self.items.iter().position(|(known, _)| known == key);
        }
        let places = self.index.get(&hash_of(key))?;
        let mut places = places.iter().map(|at| *at as usize);
        places.find(|at| self.items[*at].0 == *key)
    }

    pub fn value(&self, key: &Value) -> Option<&Value> {
        self.position(key).map(|at| &self.items[at].1)
    }

    pub fn has(&self, key: &Value) -> bool {
        self.position(key).is_some()
    }

    /// Set a key's value. A key that is there keeps its place.
    pub fn set(&mut self, key: Value, value: Value) {
        if let Some(at) = self.position(&key) {
            self.items[at].1 = value;
            return;
        }
        if self.items.len() >= INDEXED_FROM {
            let places = self.index.entry(hash_of(&key)).or_default();
            places.push(self.items.len() as u32);
            self.items.push((key, value));
        } else {
            self.items.push((key, value));
            self.reindex();
        }
    }

    pub fn remove(&mut self, key: &Value) -> Option<Value> {
        let at = self.position(key)?;
        let (_, value) = self.items.remove(at);
        self.reindex();
        Some(value)
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.index.clear();
    }

    fn reindex(&mut self) {
        self.index.clear();
        if self.items.len() < INDEXED_FROM {
            return;
        }
        for (at, (key, _)) in self.items.iter().enumerate() {
            let places = self.index.entry(hash_of(key)).or_default();
            places.push(at as u32);
        }
    }
}

impl Deref for Entries {
    type Target = [(Value, Value)];

    fn deref(&self) -> &Self::Target {
        &self.items
    }
}

impl PartialEq for Entries {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
    }
}

impl From<Vec<(Value, Value)>> for Entries {
    fn from(items: Vec<(Value, Value)>) -> Self {
        let mut entries = Self {
            items,
            index: Default::default(),
        };
        entries.reindex();
        entries
    }
}

impl IntoIterator for Entries {
    type Item = (Value, Value);
    type IntoIter = std::vec::IntoIter<(Value, Value)>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.into_iter()
    }
}

/// Equal keys have equal hashes. Kinds of value that are seldom keys share
/// one, and are then told apart by comparing.
fn hash_of(key: &Value) -> u64 {
    let mut hasher = QuickHasher::default();
    write_hash(key, &mut hasher);
    hasher.finish()
}

fn write_hash(value: &Value, hasher: &mut QuickHasher) {
    match value {
        Value::Int(value) => hasher.write_u64(*value as u64),
        Value::UInt(value) => hasher.write_u64(*value),
        // `0.0` equals `-0.0`.
        Value::Float(value) => hasher.write_u64((value + 0.0).to_bits()),
        Value::Bool(value) => hasher.write_u8(u8::from(*value)),
        Value::String(text) => {
            hasher.write(text.as_bytes());
            hasher.write_usize(text.len());
        }
        Value::Array(items) => items.iter().for_each(|item| write_hash(item, hasher)),
        Value::Struct(name, fields) => {
            hasher.write(name.as_bytes());
            // The fields come in no order, so what is written must not
            // depend on one.
            let sum = fields.values().map(hash_of);
            hasher.write_u64(sum.fold(0, u64::wrapping_add));
        }
        Value::Variant { variant, value, .. } => {
            hasher.write(variant.as_bytes());
            if let Some(value) = value {
                write_hash(value, hasher);
            }
        }
        _ => {}
    }
}
