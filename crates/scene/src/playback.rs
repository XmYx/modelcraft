//! Cached playback: evaluated meshes kept by frame so that playing a range again does not
//! evaluate it again.
//!
//! The [`crate::Evaluator`] already keeps each object's last result under a key that changes
//! whenever anything the result depends on changes (its history, its deformers and their
//! settings, the joints of its skins, the simulation frame). Playback walks through many keys of
//! the same objects and comes back to them every loop, so this cache keeps the results of
//! *every* key seen, by `(object, key)`, until a memory budget is used up; the oldest go first.
//! An edit gives new keys, so stale results are never returned, only left to age out.
//!
//! An object whose own parameters are keyed gets a new key on every frame change (setting an
//! attribute counts as a change), so it would never be found again by key. While playback runs,
//! results are therefore also kept by `(object, frame)`, together with a stamp of the document's
//! edits (frame changes left out): playing the same frames again with nothing edited since finds
//! them, and any edit clears them ([`PlaybackCache::frame_get`]).

use std::collections::{HashMap, VecDeque};

use crate::ObjectId;
use crate::eval::Evaluated;

/// The budget when none is given: 1 GiB.
pub const DEFAULT_BUDGET: usize = 1 << 30;
/// Largest budget accepted: 64 GiB.
pub const MAX_BUDGET: usize = 64 << 30;
/// Most results kept, whatever their size.
pub const MAX_ENTRIES: usize = 1 << 20;

/// Results by object and key, within a byte budget.
#[derive(Debug)]
pub struct PlaybackCache {
    budget: usize,
    used: usize,
    map: HashMap<(ObjectId, u64), (Evaluated, usize)>,
    order: VecDeque<(ObjectId, u64)>,
    pub hits: u64,
    pub misses: u64,
    /// Results by object and frame, valid for edit stamp `stamp`.
    frames: HashMap<(ObjectId, u64), Evaluated>,
    frame_order: VecDeque<(ObjectId, u64)>,
    frame_used: usize,
    stamp: u64,
}

/// Roughly how much memory a result holds.
fn bytes(e: &Evaluated) -> usize {
    let instances = e.instances.as_ref().map_or(0, |i| i.source.heap_bytes().saturating_add(i.clones.len().saturating_mul(80)));
    e.mesh.heap_bytes().saturating_add(instances).saturating_add(64)
}

impl PlaybackCache {
    pub fn new(budget: usize) -> PlaybackCache {
        PlaybackCache {
            budget: budget.min(MAX_BUDGET),
            used: 0,
            map: HashMap::new(),
            order: VecDeque::new(),
            hits: 0,
            misses: 0,
            frames: HashMap::new(),
            frame_order: VecDeque::new(),
            frame_used: 0,
            stamp: 0,
        }
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    /// Bytes held now.
    pub fn used(&self) -> usize {
        self.used + self.frame_used
    }

    pub fn len(&self) -> usize {
        self.map.len() + self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty() && self.frames.is_empty()
    }

    /// Forget the results kept by frame when the document was edited since (`stamp` changed).
    pub fn set_stamp(&mut self, stamp: u64) {
        if stamp != self.stamp {
            self.frames.clear();
            self.frame_order.clear();
            self.frame_used = 0;
            self.stamp = stamp;
        }
    }

    /// The result kept for `id` at `frame` (during playback, see the module docs).
    pub fn frame_get(&mut self, id: ObjectId, frame: f64) -> Option<Evaluated> {
        let e = self.frames.get(&(id, frame.to_bits())).cloned();
        if e.is_some() {
            self.hits += 1;
        }
        e
    }

    /// Keep a result by frame, within the same budget (the oldest go first).
    pub fn frame_insert(&mut self, id: ObjectId, frame: f64, e: &Evaluated) {
        let size = bytes(e);
        let k = (id, frame.to_bits());
        if size > self.budget || self.frames.contains_key(&k) {
            return;
        }
        while (self.used.saturating_add(self.frame_used).saturating_add(size) > self.budget || self.frames.len() >= MAX_ENTRIES)
            && let Some(old) = self.frame_order.pop_front()
        {
            if let Some(o) = self.frames.remove(&old) {
                self.frame_used = self.frame_used.saturating_sub(bytes(&o));
            }
        }
        self.frames.insert(k, e.clone());
        self.frame_order.push_back(k);
        self.frame_used = self.frame_used.saturating_add(size);
    }

    pub fn get(&mut self, id: ObjectId, key: u64) -> Option<Evaluated> {
        match self.map.get(&(id, key)) {
            Some((e, _)) => {
                self.hits += 1;
                Some(e.clone())
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }

    /// Keep a result; the oldest results go when the budget or the entry cap is reached. A
    /// result larger than the whole budget is not kept.
    pub fn insert(&mut self, id: ObjectId, key: u64, e: &Evaluated) {
        let size = bytes(e);
        if size > self.budget || self.map.contains_key(&(id, key)) {
            return;
        }
        while (self.used.saturating_add(size) > self.budget || self.map.len() >= MAX_ENTRIES)
            && let Some(old) = self.order.pop_front()
        {
            if let Some((_, s)) = self.map.remove(&old) {
                self.used = self.used.saturating_sub(s);
            }
        }
        self.map.insert((id, key), (e.clone(), size));
        self.order.push_back((id, key));
        self.used = self.used.saturating_add(size);
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
        self.used = 0;
        self.frames.clear();
        self.frame_order.clear();
        self.frame_used = 0;
        self.hits = 0;
        self.misses = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_are_kept_by_key_within_the_budget_oldest_first_out() {
        let one = bytes(&Evaluated::default());
        let mut c = PlaybackCache::new(one * 3);
        for k in 0..3 {
            c.insert(ObjectId(1), k, &Evaluated::default());
        }
        assert_eq!(c.len(), 3);
        assert!(c.get(ObjectId(1), 0).is_some());
        assert!(c.get(ObjectId(2), 0).is_none(), "another object's key is another entry");
        // A fourth pushes the oldest out.
        c.insert(ObjectId(1), 3, &Evaluated::default());
        assert_eq!(c.len(), 3);
        assert!(c.get(ObjectId(1), 0).is_none());
        assert!(c.get(ObjectId(1), 3).is_some());
        assert!(c.used() <= c.budget());
        assert_eq!((c.hits, c.misses), (2, 2));
        // Nothing larger than the whole budget is kept, and clearing empties it.
        let mut small = PlaybackCache::new(1);
        small.insert(ObjectId(1), 0, &Evaluated::default());
        assert!(small.is_empty());
        c.clear();
        assert!(c.is_empty() && c.used() == 0);
        assert_eq!(PlaybackCache::new(usize::MAX).budget(), MAX_BUDGET);
    }
}
