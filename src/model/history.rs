//! Undo and redo. A step is the list of pages in order with the own turn of each (html `snapshot`).
//! The selection is not part of a step: after undo or redo nothing is selected (html `applySnap`).

use std::sync::Arc;

use super::page::{Item, Page};

/// Steps kept (html: 50).
const CAP: usize = 50;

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
