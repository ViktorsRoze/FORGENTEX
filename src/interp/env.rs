//! The variables of one running function.
//!
//! A function has a handful of them, so they are kept in a list and found by
//! comparing names, which for a short list is quicker than hashing one. A
//! variable that is set again keeps its place, so a loop allocates nothing.

use std::rc::Rc;

use super::Value;

#[derive(Clone, Debug, Default)]
pub struct Env {
    vars: Vec<(Rc<str>, Value)>,
}

impl Env {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            vars: Vec::with_capacity(capacity),
        }
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        let found = self.vars.iter().find(|(known, _)| **known == *name);
        found.map(|(_, value)| value)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Value> {
        let found = self.vars.iter_mut().find(|(known, _)| **known == *name);
        found.map(|(_, value)| value)
    }

    pub fn contains_key(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// Set a variable, and return what it held before.
    pub fn insert(&mut self, name: impl AsRef<str>, value: Value) -> Option<Value> {
        let name = name.as_ref();
        if let Some(held) = self.get_mut(name) {
            return Some(std::mem::replace(held, value));
        }
        self.vars.push((Rc::from(name), value));
        None
    }

    pub fn remove(&mut self, name: &str) -> Option<Value> {
        let at = self.vars.iter().position(|(known, _)| **known == *name)?;
        Some(self.vars.swap_remove(at).1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.vars.iter().map(|(name, value)| (&**name, value))
    }

    pub fn len(&self) -> usize {
        self.vars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.vars.is_empty()
    }
}

impl PartialEq for Env {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len()
            && self
                .iter()
                .all(|(name, value)| other.get(name) == Some(value))
    }
}

impl<N: AsRef<str>> FromIterator<(N, Value)> for Env {
    fn from_iter<I: IntoIterator<Item = (N, Value)>>(entries: I) -> Self {
        let mut env = Env::new();
        for (name, value) in entries {
            env.insert(name, value);
        }
        env
    }
}

impl<N: AsRef<str>, const COUNT: usize> From<[(N, Value); COUNT]> for Env {
    fn from(entries: [(N, Value); COUNT]) -> Self {
        entries.into_iter().collect()
    }
}

/// A quick hash for keys the program itself supplies: names in it, and the
/// addresses of its nodes. Nothing from outside is a key, so it need not
/// resist one chosen to collide.
#[derive(Default)]
pub struct QuickHasher(u64);

impl std::hash::Hasher for QuickHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.write_u64(u64::from(value));
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

pub type QuickMap<K, V> =
    std::collections::HashMap<K, V, std::hash::BuildHasherDefault<QuickHasher>>;
