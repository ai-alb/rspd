//! I2: bookmarks. The `/Outlines` tree of every source is read into a flat list, pruned to the items whose page
//! is in the output (or that have such a descendant, or open a web address) and written as one tree: the top
//! level items of the sources follow each other in the order the sources were first used.
//! Reading, pruning and writing are loops over flat lists (a node always has a higher index than its parent),
//! so a deep or hostile tree cannot overflow the stack.

use std::collections::HashSet;

use hayro_syntax::object::{Array, Dict, Name as SrcName, Object, ObjectIdentifier, String as SrcString};
use hayro_syntax::Pdf;
use pdf_writer::{Name, Ref, Str};

use super::copier::Alloc;
use super::links::{dest_of, write_dest, Arg, Dest, Names, Targets};
use super::sink::Sink;

const MAX_NODES: usize = 100_000;
const MAX_DEPTH: u8 = 64;

enum Go {
    None,
    Page(Dest),
    Uri(Vec<u8>),
}

struct Node {
    parent: Option<usize>,
    title: Vec<u8>,
    go: Go,
    color: Option<[f32; 3]>,
    flags: Option<i32>,
    open: bool,
}

enum To {
    None,
    Page(Ref, Vec<Arg>),
    Uri(Vec<u8>),
}

struct Item {
    parent: Option<usize>,
    title: Vec<u8>,
    to: To,
    color: Option<[f32; 3]>,
    flags: Option<i32>,
    open: bool,
    kids: Vec<usize>,
}

/// The output tree, filled by `collect` once per source.
#[derive(Default)]
pub struct Out {
    items: Vec<Item>,
    top: Vec<usize>,
    /// Bookmarks left out because of a black box: their title quotes cut text, or their page has a box (R6a).
    pub lost: usize,
}

fn read_item(d: &Dict<'_>, parent: Option<usize>, names: &mut Names<'_>) -> Node {
    let title = d.get::<SrcString<'_>>(b"Title").map(|s| s.as_bytes().to_vec()).unwrap_or_default();
    let go = if let Some(o) = d.get::<Object<'_>>(b"Dest") {
        dest_of(o, names).map_or(Go::None, Go::Page)
    } else if let Some(a) = d.get::<Dict<'_>>(b"A") {
        match a.get::<SrcName<'_>>(b"S") {
            Some(s) if &*s == b"GoTo" => a.get::<Object<'_>>(b"D").and_then(|o| dest_of(o, names)).map_or(Go::None, Go::Page),
            Some(s) if &*s == b"URI" => a.get::<SrcString<'_>>(b"URI").map_or(Go::None, |u| Go::Uri(u.as_bytes().to_vec())),
            _ => Go::None,
        }
    } else {
        Go::None
    };
    let color = d.get::<Array<'_>>(b"C").and_then(|a| {
        let v: Vec<f32> = a.iter::<f32>().take(3).collect();
        <[f32; 3]>::try_from(v).ok()
    });
    Node {
        parent,
        title,
        go,
        color,
        flags: d.get::<i32>(b"F"),
        open: d.get::<i32>(b"Count").is_some_and(|c| c > 0),
    }
}

fn read_nodes(pdf: &Pdf, names: &mut Names<'_>) -> Vec<Node> {
    let mut nodes = Vec::new();
    let xref = pdf.xref();
    let Some(first) = xref
        .get::<Dict<'_>>(xref.root_id())
        .and_then(|c| c.get::<Dict<'_>>(b"Outlines"))
        .and_then(|o| o.get::<Dict<'_>>(b"First"))
    else {
        return nodes;
    };
    let mut seen: HashSet<ObjectIdentifier> = HashSet::new();
    let mut stack: Vec<(Option<usize>, Dict<'_>, u8)> = vec![(None, first, 0)];
    while let Some((parent, mut cur, depth)) = stack.pop() {
        loop {
            if nodes.len() >= MAX_NODES {
                return nodes;
            }
            if let Some(id) = cur.obj_id() {
                if !seen.insert(id) {
                    break;
                }
            }
            let idx = nodes.len();
            nodes.push(read_item(&cur, parent, names));
            if depth < MAX_DEPTH {
                if let Some(kid) = cur.get::<Dict<'_>>(b"First") {
                    stack.push((Some(idx), kid, depth + 1));
                }
            }
            match cur.get::<Dict<'_>>(b"Next") {
                Some(next) => cur = next,
                None => break,
            }
        }
    }
    nodes
}

/// Reads the bookmarks of one source and adds the ones that survive to `out`.
/// The text of a PDF text string: UTF-16 with a byte order mark, else one byte a character (close enough to PDFDocEncoding
/// for a word match).
fn title_text(t: &[u8]) -> String {
    if let Some(rest) = t.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        t.iter().map(|&b| char::from(b)).collect()
    }
}

/// Does the title share a word (4 or more letters or digits, case-insensitive) with the cut words `cut` (R6a)?
fn quotes(title: &[u8], cut: &[String]) -> bool {
    if cut.is_empty() {
        return false;
    }
    let text = title_text(title).to_lowercase();
    text.split(|c: char| !c.is_alphanumeric()).any(|w| w.chars().count() >= 4 && cut.iter().any(|c| c == w))
}

pub fn collect(pdf: &Pdf, names: &mut Names<'_>, source: u64, targets: &Targets, cut: &[String], out: &mut Out) {
    let nodes = read_nodes(pdf, names);
    let n = nodes.len();
    let mut keep = vec![false; n];
    // an item whose title quotes a cut word goes with everything below it (a parent has the lower index)
    let mut dead = vec![false; n];
    for i in 0..n {
        dead[i] = quotes(&nodes[i].title, cut) || nodes[i].parent.is_some_and(|p| dead[p]);
    }
    for i in 0..n {
        let boxed = matches!(&nodes[i].go, Go::Page(d) if targets.get(source, d.page).is_some() && targets.covered(source, d.page));
        if dead[i] || boxed {
            out.lost += 1;
        }
    }
    for i in (0..n).rev() {
        let own = !dead[i]
            && match &nodes[i].go {
                Go::Page(d) => targets.get(source, d.page).is_some() && !targets.covered(source, d.page),
                Go::Uri(_) => true,
                Go::None => false,
            };
        if own {
            keep[i] = true;
        }
        if keep[i] {
            if let Some(p) = nodes[i].parent {
                keep[p] = true;
            }
        }
    }
    let mut new_at = vec![usize::MAX; n];
    for (i, node) in nodes.iter().enumerate() {
        if !keep[i] || dead[i] {
            continue;
        }
        let to = match &node.go {
            Go::Page(d) => targets.get(source, d.page).map_or(To::None, |r| To::Page(r, d.args.clone())),
            Go::Uri(u) => To::Uri(u.clone()),
            Go::None => To::None,
        };
        let at = out.items.len();
        new_at[i] = at;
        let parent = node.parent.map(|p| new_at[p]);
        out.items.push(Item { parent, title: node.title.clone(), to, color: node.color, flags: node.flags, open: node.open, kids: Vec::new() });
        match parent {
            Some(p) => out.items[p].kids.push(at),
            None => out.top.push(at),
        }
    }
}

/// Writes the tree; returns the `/Outlines` object, `None` when nothing is left.
pub fn write(out: &mut Sink<'_>, alloc: &mut Alloc, o: &Out) -> Result<Option<Ref>, String> {
    if o.top.is_empty() {
        return Ok(None);
    }
    let root = alloc.next();
    let n = o.items.len();
    let refs: Vec<Ref> = (0..n).map(|_| alloc.next()).collect();
    // links between siblings
    let mut prev: Vec<Option<usize>> = vec![None; n];
    let mut next: Vec<Option<usize>> = vec![None; n];
    let mut chain = |list: &[usize]| {
        for w in list.windows(2) {
            next[w[0]] = Some(w[1]);
            prev[w[1]] = Some(w[0]);
        }
    };
    chain(&o.top);
    for item in &o.items {
        chain(&item.kids);
    }
    // items shown below an item when it is open (a kid has a higher index than its parent)
    let mut vis = vec![0_i64; n];
    for i in (0..n).rev() {
        vis[i] = o.items[i].kids.iter().map(|&k| 1 + if o.items[k].open { vis[k] } else { 0 }).sum();
    }
    let top_vis: i64 = o.top.iter().map(|&k| 1 + if o.items[k].open { vis[k] } else { 0 }).sum();
    let clamp = |v: i64| v.clamp(-2_000_000_000, 2_000_000_000) as i32;
    {
        let mut d = out.indirect(root).dict();
        d.pair(Name(b"Type"), Name(b"Outlines"));
        d.pair(Name(b"First"), refs[o.top[0]]);
        d.pair(Name(b"Last"), refs[o.top[o.top.len() - 1]]);
        d.pair(Name(b"Count"), clamp(top_vis));
    }
    for (i, it) in o.items.iter().enumerate() {
        out.ok()?;
        let mut d = out.indirect(refs[i]).dict();
        d.pair(Name(b"Title"), Str(&it.title));
        d.pair(Name(b"Parent"), it.parent.map_or(root, |p| refs[p]));
        if let Some(p) = prev[i] {
            d.pair(Name(b"Prev"), refs[p]);
        }
        if let Some(x) = next[i] {
            d.pair(Name(b"Next"), refs[x]);
        }
        if let (Some(&first), Some(&last)) = (it.kids.first(), it.kids.last()) {
            d.pair(Name(b"First"), refs[first]);
            d.pair(Name(b"Last"), refs[last]);
            d.pair(Name(b"Count"), clamp(if it.open { vis[i] } else { -vis[i] }));
        }
        match &it.to {
            To::Page(page, args) => write_dest(d.insert(Name(b"Dest")), *page, args),
            To::Uri(u) => {
                let mut a = d.insert(Name(b"A")).dict();
                a.pair(Name(b"S"), Name(b"URI"));
                a.pair(Name(b"URI"), Str(u));
            }
            To::None => {}
        }
        if let Some(c) = it.color {
            let mut arr = d.insert(Name(b"C")).array();
            for v in c {
                arr.item(v);
            }
        }
        if let Some(f) = it.flags {
            d.pair(Name(b"F"), f);
        }
    }
    Ok(Some(root))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(parent: Option<usize>, go: Go) -> Node {
        Node { parent, title: b"t".to_vec(), go, color: None, flags: None, open: false }
    }

    /// The pruning rule of `collect` on a flat list: used by the unit test below.
    fn kept(nodes: &[Node], has: impl Fn(u32) -> bool) -> Vec<bool> {
        let n = nodes.len();
        let mut keep = vec![false; n];
        for i in (0..n).rev() {
            if match &nodes[i].go {
                Go::Page(d) => has(d.page),
                Go::Uri(_) => true,
                Go::None => false,
            } {
                keep[i] = true;
            }
            if keep[i] {
                if let Some(p) = nodes[i].parent {
                    keep[p] = true;
                }
            }
        }
        keep
    }

    #[test]
    fn prune() {
        let page = |p| Go::Page(Dest { page: p, args: vec![] });
        // 0 ch1 (page 1), 1 ch2 (no dest) with kids 2 (page 5) and 3 (page 2), 4 ch3 (page 9)
        let nodes = vec![node(None, page(1)), node(None, Go::None), node(Some(1), page(5)), node(Some(1), page(2)), node(None, page(9))];
        assert_eq!(kept(&nodes, |p| p == 2 || p == 1), vec![true, true, false, true, false]);
        assert_eq!(kept(&nodes, |_| false), vec![false; 5]);
    }
}
