//! Changes to the list that the card buttons and the mouse make. Each one is a plain function on the list,
//! so the app records the undo step before it calls them.

use std::sync::Arc;

use super::page::{Item, Page};

/// Click on card `i` (html `li.onclick`). `anchor` is the card last clicked.
/// Shift = range from the anchor (with Ctrl the selection stays); Ctrl, or Shift without anchor = toggle one;
/// plain = only this one (a second plain click on the only selected card unselects it).
pub fn click(items: &mut [Item], i: usize, ctrl: bool, shift: bool, anchor: &mut Option<usize>) {
    if i >= items.len() {
        return;
    }
    let current = *anchor;
    match current {
        Some(a) if shift && a < items.len() => {
            if !ctrl {
                items.iter_mut().for_each(|item| item.sel = false);
            }
            for item in &mut items[a.min(i)..=a.max(i)] {
                item.sel = true;
            }
        }
        _ if ctrl || shift => {
            items[i].sel = !items[i].sel;
            *anchor = Some(i);
        }
        _ => {
            let only = items[i].sel && items.iter().filter(|item| item.sel).count() == 1;
            items.iter_mut().for_each(|item| item.sel = false);
            items[i].sel = !only;
            *anchor = Some(i);
        }
    }
}

pub fn select_all(items: &mut [Item]) {
    items.iter_mut().for_each(|item| item.sel = true);
}

pub fn select_none(items: &mut [Item]) {
    items.iter_mut().for_each(|item| item.sel = false);
}

/// Own turn by `quarters` quarter turns clockwise (3 = counter-clockwise).
pub fn rotate(item: &mut Item, quarters: u16) {
    item.rot = (item.rot + 90 * quarters) % 360;
}

/// Page `from` moves to position `to` (html `move`). False when nothing changed.
pub fn move_to(items: &mut Vec<Item>, from: usize, to: usize) -> bool {
    if from >= items.len() || to >= items.len() || from == to {
        return false;
    }
    let item = items.remove(from);
    items.insert(to, item);
    true
}

/// A copy of page `i` right after it: same source, same turn, new page id, not selected.
pub fn duplicate(items: &mut Vec<Item>, i: usize, next_id: &mut u64) -> bool {
    let Some(item) = items.get(i) else {
        return false;
    };
    let old = &item.page;
    let page = Arc::new(Page { id: *next_id, src: old.src.clone(), w: old.w, h: old.h });
    *next_id += 1;
    let copy = Item { page, rot: item.rot, sel: false };
    items.insert(i + 1, copy);
    true
}

pub fn remove(items: &mut Vec<Item>, i: usize) -> bool {
    if i >= items.len() {
        return false;
    }
    items.remove(i);
    true
}
