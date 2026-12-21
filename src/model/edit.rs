//! Changes to the list that the card buttons and the mouse make. Each one is a plain function on the list,
//! so the app records the undo step before it calls them.

use std::cmp::Ordering;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::crop::Crop;
use super::keep::Keep;
use super::natsort;
use super::page::{Item, Page, PageSrc};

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
    let page = Arc::new(old.copy_with_id(*next_id));
    *next_id += 1;
    let copy = Item { page, rot: item.rot, sel: false };
    items.insert(i + 1, copy);
    true
}

/// Card `i` keeps only `crop` of its picture (`None` = the whole picture again): the card gets a new page, turn and
/// selection stay. False when the card is not a picture page or the crop is the one it has.
pub fn set_crop(items: &mut [Item], i: usize, crop: Option<Crop>, next_id: &mut u64) -> bool {
    let Some(item) = items.get_mut(i) else {
        return false;
    };
    if item.page.crop == crop {
        return false;
    }
    let Some(page) = item.page.cropped(*next_id, crop) else {
        return false;
    };
    *next_id += 1;
    item.page = Arc::new(page);
    true
}

/// Card `i` keeps only `keep` of its PDF page (`None` = the whole page again): the card gets a new page, turn and selection
/// stay. False when the card is not a PDF page without text edits or the part is the one it has.
pub fn set_keep(items: &mut [Item], i: usize, keep: Option<Keep>, next_id: &mut u64) -> bool {
    let Some(item) = items.get_mut(i) else {
        return false;
    };
    if item.page.keep == keep {
        return false;
    }
    let Some(page) = item.page.kept(*next_id, keep) else {
        return false;
    };
    *next_id += 1;
    item.page = Arc::new(page);
    true
}

/// Card `i` is turned by `skew` hundredths of a degree to straighten it (0 = not turned): the card gets a new page, turn,
/// crop and selection stay. False when the card is not a picture page or has that angle already.
pub fn set_skew(items: &mut [Item], i: usize, skew: i16, next_id: &mut u64) -> bool {
    let Some(item) = items.get_mut(i) else {
        return false;
    };
    if item.page.skew == skew {
        return false;
    }
    let Some(page) = item.page.straightened(*next_id, skew) else {
        return false;
    };
    *next_id += 1;
    item.page = Arc::new(page);
    true
}

/// Card `i` gets the text edits `edits` (`None` = none): a new page, turn and selection stay. False when the card is not a
/// PDF page or has these edits already.
pub fn set_edits(items: &mut [Item], i: usize, edits: Option<Arc<crate::textedit::TextEdits>>, next_id: &mut u64) -> bool {
    let Some(item) = items.get_mut(i) else {
        return false;
    };
    if item.page.edits == edits {
        return false;
    }
    let Some(page) = item.page.with_edits(*next_id, edits) else {
        return false;
    };
    *next_id += 1;
    item.page = Arc::new(page);
    true
}

/// Card `i` gets the marks `marks` (`None` = none): a new page, turn and selection stay. False when the card is not a PDF page
/// or has these marks already.
pub fn set_marks(items: &mut [Item], i: usize, marks: Option<crate::model::mark::Marks>, next_id: &mut u64) -> bool {
    let Some(item) = items.get_mut(i) else {
        return false;
    };
    if item.page.marks == marks {
        return false;
    }
    let Some(page) = item.page.with_marks(*next_id, marks) else {
        return false;
    };
    *next_id += 1;
    item.page = Arc::new(page);
    true
}

/// Card `i` becomes two cards, `first` then `second` (parts of its picture, I12 split): same turn, same selection.
/// False when the card is not a picture page.
pub fn split_in_two(items: &mut Vec<Item>, i: usize, first: Crop, second: Crop, next_id: &mut u64) -> bool {
    let Some(item) = items.get(i) else {
        return false;
    };
    let (rot, sel) = (item.rot, item.sel);
    let (Some(a), Some(b)) = (item.page.cropped(*next_id, Some(first)), item.page.cropped(*next_id + 1, Some(second))) else {
        return false;
    };
    *next_id += 2;
    items[i] = Item { page: Arc::new(a), rot, sel };
    items.insert(i + 1, Item { page: Arc::new(b), rot, sel });
    true
}

/// Card `i` becomes two cards, `first` then `second` (parts of its PDF page, I12 split for PDF pages): same turn, same
/// selection. False when the card is not a PDF page without text edits.
pub fn split_keep(items: &mut Vec<Item>, i: usize, first: Keep, second: Keep, next_id: &mut u64) -> bool {
    let Some(item) = items.get(i) else {
        return false;
    };
    let (rot, sel) = (item.rot, item.sel);
    let (Some(a), Some(b)) = (item.page.kept(*next_id, Some(first)), item.page.kept(*next_id + 1, Some(second))) else {
        return false;
    };
    *next_id += 2;
    items[i] = Item { page: Arc::new(a), rot, sel };
    items.insert(i + 1, Item { page: Arc::new(b), rot, sel });
    true
}

pub fn remove(items: &mut Vec<Item>, i: usize) -> bool {
    if i >= items.len() {
        return false;
    }
    items.remove(i);
    true
}

pub fn selected(items: &[Item]) -> usize {
    items.iter().filter(|item| item.sel).count()
}

/// Select all, or none when everything is selected already (html `selAll`).
pub fn toggle_all(items: &mut [Item]) {
    let all = selected(items) != items.len();
    items.iter_mut().for_each(|item| item.sel = all);
}

/// Pages 1, 3, 5 ... (`odd`) or 2, 4, 6 ... only (html `selOdd`, `selEven`).
pub fn select_parity(items: &mut [Item], odd: bool) {
    for (i, item) in items.iter_mut().enumerate() {
        item.sel = (i % 2 == 0) == odd;
    }
}

/// Page numbers as typed, `3-7, 10`: 1 based, en and em dash count as `-`. Returns the 0 based positions in
/// the order typed without repeats. `None` when a part is not a number or range, a range runs backwards,
/// a number is 0 or above `max`, or nothing is typed (html `parseRanges`).
pub fn parse_ranges(text: &str, max: usize) -> Option<Vec<usize>> {
    let text = text.replace(['\u{2013}', '\u{2014}'], "-");
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for part in text.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a.trim_end(), Some(b.trim_start())),
            None => (part, None),
        };
        let number = |s: &str| (!s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())).then(|| s.parse::<usize>().ok()).flatten();
        let x = number(a)?;
        let y = match b {
            Some(b) => number(b)?,
            None => x,
        };
        if x < 1 || y < x || y > max {
            return None;
        }
        for k in x..=y {
            if seen.insert(k) {
                out.push(k - 1);
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Only the pages at `at` are selected (html `doRange`). Returns the first one.
pub fn select_at(items: &mut [Item], at: &[usize]) -> Option<usize> {
    items.iter_mut().for_each(|item| item.sel = false);
    for &i in at {
        if let Some(item) = items.get_mut(i) {
            item.sel = true;
        }
    }
    at.first().copied()
}

/// Turn every selected page. False when none is selected.
pub fn rotate_selected(items: &mut [Item], quarters: u16) -> bool {
    let n = selected(items);
    items.iter_mut().filter(|item| item.sel).for_each(|item| rotate(item, quarters));
    n > 0
}

/// Every selected page gets a copy right after it (not selected, same turn). Returns the number of copies.
pub fn duplicate_selected(items: &mut Vec<Item>, next_id: &mut u64) -> usize {
    let mut out = Vec::with_capacity(items.len() + selected(items));
    let mut copies = 0;
    for item in items.drain(..) {
        let copy = item.sel.then(|| {
            let old = &item.page;
            let page = Arc::new(old.copy_with_id(*next_id));
            *next_id += 1;
            copies += 1;
            Item { page, rot: item.rot, sel: false }
        });
        out.push(item);
        out.extend(copy);
    }
    *items = out;
    copies
}

/// Remove every selected page. Returns how many.
pub fn delete_selected(items: &mut Vec<Item>) -> usize {
    let before = items.len();
    items.retain(|item| !item.sel);
    before - items.len()
}

/// A blank page after the last selected page, else at the end. Size of the page before it when that is a
/// PDF page, else A4 (html `addBlank`). Returns its position.
pub fn add_blank(items: &mut Vec<Item>, next_id: &mut u64) -> usize {
    let at = items.iter().rposition(|item| item.sel).map_or(items.len(), |i| i + 1);
    insert_blank(items, at, next_id)
}

/// A blank page at position `at` (the end when past it), sized like `add_blank` says. Returns its position.
pub fn insert_blank(items: &mut Vec<Item>, at: usize, next_id: &mut u64) -> usize {
    let at = at.min(items.len());
    // html: `pages[at-1] || pages[0]` as the size reference
    let reference = items.get(at.wrapping_sub(1)).or_else(|| items.first());
    let (w, h) = match reference {
        Some(Item { page, .. }) if matches!(page.src, PageSrc::Pdf { .. }) => (page.w, page.h),
        _ => (595.28, 841.89),
    };
    let page = Arc::new(Page::new(*next_id, PageSrc::Blank { time: SystemTime::now() }, w, h));
    *next_id += 1;
    items.insert(at, Item { page, rot: 0, sel: false });
    at
}

/// The sort menu of the html (`#sort`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    NameAz,
    NameZa,
    Oldest,
    Newest,
    Reverse,
    Interleave,
    InterleaveRev,
}

impl Sort {
    fn interleaves(self) -> bool {
        matches!(self, Sort::Interleave | Sort::InterleaveRev)
    }
}

/// A1, B1, A2, B2 ... of the two halves, the first half the larger one; `reverse_b` turns the second half
/// first (fronts scanned, then backs in reverse order).
pub fn interleave<T>(mut list: Vec<T>, reverse_b: bool) -> Vec<T> {
    let half = list.len().div_ceil(2);
    let mut b = list.split_off(half);
    if reverse_b {
        b.reverse();
    }
    let mut out = Vec::with_capacity(list.len() + b.len());
    let mut b = b.into_iter();
    for a in list {
        out.push(a);
        out.extend(b.next());
    }
    out
}

fn by_name(a: &Item, b: &Item) -> Ordering {
    natsort::compare(a.page.name(), b.page.name()).then_with(|| a.page.page_no().cmp(&b.page.page_no()))
}

fn time(item: &Item) -> SystemTime {
    item.page.time().unwrap_or(UNIX_EPOCH)
}

/// Sort the selected pages when 2 or more are selected, else all (html `#sort`). Returns true when only the
/// selected pages were sorted. The selected pages keep the places they had.
pub fn sort(items: &mut Vec<Item>, how: Sort) -> bool {
    let at: Vec<usize> = items.iter().enumerate().filter(|(_, item)| item.sel).map(|(i, _)| i).collect();
    let part = at.len() > 1;
    let mut slots: Vec<Option<Item>> = items.drain(..).map(Some).collect();
    let mut group: Vec<Item> = if part {
        at.iter().filter_map(|&i| slots[i].take()).collect()
    } else {
        slots.iter_mut().filter_map(Option::take).collect()
    };
    match how {
        Sort::NameAz => group.sort_by(by_name),
        Sort::NameZa => group.sort_by(|a, b| natsort::compare(b.page.name(), a.page.name()).then_with(|| a.page.page_no().cmp(&b.page.page_no()))),
        Sort::Oldest => group.sort_by(|a, b| time(a).cmp(&time(b)).then_with(|| by_name(a, b))),
        Sort::Newest => group.sort_by(|a, b| time(b).cmp(&time(a)).then_with(|| a.page.page_no().cmp(&b.page.page_no()))),
        Sort::Reverse => group.reverse(),
        Sort::Interleave | Sort::InterleaveRev => group = interleave(group, how == Sort::InterleaveRev),
    }
    if part {
        let mut group = group.into_iter();
        for &i in &at {
            slots[i] = group.next();
        }
        items.extend(slots.into_iter().flatten());
    } else {
        items.extend(group);
    }
    part
}

/// Word for the status line after a sort (html `say`).
pub fn sort_message(how: Sort, part: bool) -> String {
    let word = if how.interleaves() { "Interleaved" } else { "Sorted" };
    format!("{word}{}", if part { " the selected pages." } else { "." })
}

/// The selected pages move as one block, in their order, to the target card `to` (html `moveSel`).
/// Same landing rule as a single move: dragging down (`from < to`) lands after the target, up lands before it.
/// Returns how many pages moved; 0 when the target is itself selected (nothing happens).
pub fn move_block(items: &mut Vec<Item>, from: usize, to: usize) -> usize {
    if from >= items.len() || to >= items.len() || items[to].sel {
        return 0;
    }
    let before = items[..to].iter().filter(|item| item.sel).count();
    let at = to - before + usize::from(from < to);
    let (group, mut rest): (Vec<Item>, Vec<Item>) = std::mem::take(items).into_iter().partition(|item| item.sel);
    let moved = group.len();
    let tail = rest.split_off(at);
    rest.extend(group);
    rest.extend(tail);
    *items = rest;
    moved
}

/// Which side of the card under the pointer the drop bar goes on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Before,
    After,
}

/// True when dragging card `from` moves the whole selection (html: the card is selected and 2+ are selected).
pub fn drags_block(items: &[Item], from: usize) -> bool {
    items.get(from).is_some_and(|item| item.sel) && selected(items) > 1
}

/// Drop bar side for card `from` dragged over card `over` (html `ondragover`). `None` = a drop would do nothing,
/// so no bar: over the dragged card itself, or over a card of the dragged block.
pub fn drop_side(items: &[Item], from: usize, over: usize) -> Option<Side> {
    let target = items.get(over)?;
    items.get(from)?;
    let nothing = if drags_block(items, from) { target.sel } else { from == over };
    if nothing {
        None
    } else if from < over {
        Some(Side::After)
    } else {
        Some(Side::Before)
    }
}

/// The order the cards would have after dropping `from` on `over`, as indices into `items`
/// (position in the result -> index now). Same rules as `move_to` / `move_block`, so the live preview
/// while dragging is exactly what the drop does. No change when the drop would do nothing.
pub fn preview_order(items: &[Item], from: usize, over: usize) -> Vec<usize> {
    let n = items.len();
    let mut order: Vec<usize> = (0..n).collect();
    if from >= n || over >= n || drop_side(items, from, over).is_none() {
        return order;
    }
    if drags_block(items, from) {
        let before = items[..over].iter().filter(|item| item.sel).count();
        let at = over - before + usize::from(from < over);
        let (group, mut rest): (Vec<usize>, Vec<usize>) = order.into_iter().partition(|&i| items[i].sel);
        let tail = rest.split_off(at.min(rest.len()));
        rest.extend(group);
        rest.extend(tail);
        rest
    } else {
        let moved = order.remove(from);
        order.insert(over, moved);
        order
    }
}

/// Marquee result (html `upd`): a card is selected when the box meets it, or it was selected when the marquee
/// began and the keys made it additive (`base`).
pub fn marquee_apply(items: &mut [Item], base: &[bool], hit: &[usize]) {
    for (i, item) in items.iter_mut().enumerate() {
        item.sel = base.get(i).copied().unwrap_or(false);
    }
    for &i in hit {
        if let Some(item) = items.get_mut(i) {
            item.sel = true;
        }
    }
}

/// Indices of the cards that the box `(left, top, right, bottom)` meets (touching counts, as html `getBoundingClientRect`).
/// Coordinates are relative to the top left of the grid. Cards are `card_w` x `card_h`, `gap` apart, `top` below the grid start.
pub fn cards_in(boxed: (f32, f32, f32, f32), cols: usize, card_w: f32, card_h: f32, gap: f32, top: f32, len: usize) -> Vec<usize> {
    let (l, t, r, b) = boxed;
    let (step_x, step_y) = (card_w + gap, card_h + gap);
    if cols == 0 || len == 0 || step_x <= 0.0 || step_y <= 0.0 || b < top || r < 0.0 {
        return Vec::new();
    }
    let row0 = ((t - top - card_h) / step_y).floor().max(0.0) as usize;
    let row1 = ((b - top) / step_y).floor().max(0.0) as usize;
    let col0 = ((l - card_w) / step_x).floor().max(0.0) as usize;
    let col1 = ((r / step_x).floor().max(0.0) as usize).min(cols - 1);
    let mut hit = Vec::new();
    for row in row0..=row1 {
        for col in col0..=col1 {
            let index = row * cols + col;
            if index >= len {
                break;
            }
            let (cl, ct) = (col as f32 * step_x, top + row as f32 * step_y);
            if !(cl + card_w < l || cl > r || ct + card_h < t || ct > b) {
                hit.push(index);
            }
        }
    }
    hit
}
