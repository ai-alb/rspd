//! Undo and redo. A step is the list of pages in order with the own turn of each (html `snapshot`).
//! The selection is not part of a step: after undo or redo nothing is selected (html `applySnap`).

use std::collections::HashSet;
use std::sync::Arc;

use super::page::{Item, Page};

/// Steps kept (html: 50).
const CAP: usize = 50;
/// Bytes of files that are no longer in the list but still held by undo steps; the oldest steps go beyond this (html 256 MB).
const KEEP_BYTES: u64 = 256 * 1024 * 1024;

type Snap = Vec<(Arc<Page>, u16)>;

fn snapshot(items: &[Item]) -> Snap {
    items.iter().map(|item| (item.page.clone(), item.rot)).collect()
}

fn restore(snap: Snap) -> Vec<Item> {
    snap.into_iter().map(|(page, rot)| Item { page, rot, sel: false }).collect()
}

#[derive(Default)]
pub struct History {
    undo: Vec<Snap>,
    redo: Vec<Snap>,
}

impl History {
    /// Call before a change: keeps the list as it is now as one undo step and forgets the redo steps.
    pub fn record(&mut self, items: &[Item]) {
        self.undo.push(snapshot(items));
        if self.undo.len() > CAP {
            self.undo.remove(0);
        }
        self.redo.clear();
        // sources dropped from the list since stay in memory only while a step needs them
        while self.undo.len() > 1 && self.removed_bytes(items) > KEEP_BYTES {
            self.undo.remove(0);
        }
    }

    /// Bytes of the files that undo steps hold but `items` no longer uses.
    fn removed_bytes(&self, items: &[Item]) -> u64 {
        let live: HashSet<u64> = items.iter().filter_map(|item| item.page.source().map(|s| s.id)).collect();
        let mut seen = HashSet::new();
        let mut total = 0_u64;
        for snap in &self.undo {
            for (page, _) in snap {
                if let Some(source) = page.source() {
                    if !live.contains(&source.id) && seen.insert(source.id) {
                        total = total.saturating_add(source.bytes);
                    }
                }
            }
        }
        total
    }

    /// The list one step back, `items` becomes a redo step.
    pub fn undo(&mut self, items: &[Item]) -> Option<Vec<Item>> {
        let step = self.undo.pop()?;
        self.redo.push(snapshot(items));
        Some(restore(step))
    }

    /// The list one step forward, `items` becomes an undo step.
    pub fn redo(&mut self, items: &[Item]) -> Option<Vec<Item>> {
        let step = self.redo.pop()?;
        self.undo.push(snapshot(items));
        Some(restore(step))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}
