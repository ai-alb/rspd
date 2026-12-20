//! R6c-3a: the content of a page and of every Form XObject it draws, as a tree of walks. hayro runs a form where its `Do`
//! stands, so the runs of the interpreter come in drawing order: the shows of a stream before a `Do`, then the shows of
//! the form, then the rest. `drawing_order` lists the shows in that order, so they pair with the finder's runs one to one.
//! Pure: the caller reads the forms (`redform::form_of`) through a closure. Unit tests.

use super::apply::Redact;
use super::redapply::{self, CallGlyphs};
use super::walk::{self, Walk};

/// Deepest form nesting followed (the page is depth 0).
pub const MAX_DEPTH: usize = 8;
/// Most streams in one tree, and most bytes in all of them (a hostile file must not fill memory).
const MAX_NODES: usize = 4096;
const MAX_BYTES: usize = 64 << 20;

/// One stream: the page's content (node 0) or a form drawn by a `Do`.
pub struct Node {
    pub data: Vec<u8>,
    pub walk: Walk,
    /// For each `walk.dos[k]`: the node of the form drawn there, `None` when it draws no form (a picture, a missing name).
    pub kids: Vec<Option<usize>>,
}

/// Walks `page` and, depth first, every form it draws. `load(parent, name)` returns what the name is in the resources of
/// stream `parent`: `None` = no form, `Some(Ok(data))` = a form with this decoded content, `Some(Err(why))` = a form that
/// cannot be used (refuse). Errors: the closure's `why`, or a limit was passed.
pub fn tree(page: &[u8], load: &mut dyn FnMut(usize, &[u8]) -> Option<Result<Vec<u8>, String>>) -> Result<Vec<Node>, String> {
    let mut nodes = vec![Node { data: page.to_vec(), walk: walk::walk(page), kids: Vec::new() }];
    let mut bytes = page.len();
    grow(&mut nodes, 0, 0, &mut bytes, load)?;
    Ok(nodes)
}

fn grow(nodes: &mut Vec<Node>, n: usize, depth: usize, bytes: &mut usize, load: &mut dyn FnMut(usize, &[u8]) -> Option<Result<Vec<u8>, String>>) -> Result<(), String> {
    let names: Vec<Vec<u8>> = nodes[n].walk.dos.iter().map(|d| d.name.clone()).collect();
    let mut kids = Vec::with_capacity(names.len());
    for name in names {
        let Some(found) = load(n, &name) else {
            kids.push(None);
            continue;
        };
        let data = found?;
        if depth + 1 > MAX_DEPTH {
            return Err("Forms under a black box are nested too deep.".to_owned());
        }
        *bytes += data.len();
        if nodes.len() >= MAX_NODES || *bytes > MAX_BYTES {
            return Err("The forms under a black box are too large to read.".to_owned());
        }
        let k = nodes.len();
        let walk = walk::walk(&data);
        nodes.push(Node { data, walk, kids: Vec::new() });
        grow(nodes, k, depth + 1, bytes, load)?;
        kids.push(Some(k));
    }
    nodes[n].kids = kids;
    Ok(())
}

/// Every visible show (`hidden` = false) or every invisible one (`hidden` = true) as `(node, index in that node's
/// walk.shows / walk.hidden)`, in the order the interpreter draws them.
pub fn drawing_order(nodes: &[Node], hidden: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if !nodes.is_empty() {
        order(nodes, 0, hidden, &mut out);
    }
    out
}

fn order(nodes: &[Node], n: usize, hidden: bool, out: &mut Vec<(usize, usize)>) {
    let node = &nodes[n];
    let shows = if hidden { &node.walk.hidden } else { &node.walk.shows };
    // shows and `Do`s of one stream by position: a show draws before a `Do` that stands after it
    enum Ev {
        Show(usize),
        Form(usize),
    }
    let mut events: Vec<(usize, Ev)> = Vec::new();
    for (k, s) in shows.iter().enumerate() {
        events.push((s.start, Ev::Show(k)));
    }
    for (k, d) in node.walk.dos.iter().enumerate() {
        if let Some(child) = node.kids.get(k).copied().flatten() {
            events.push((d.start, Ev::Form(child)));
        }
    }
    events.sort_by_key(|e| e.0);
    for (_, ev) in events {
        match ev {
            Ev::Show(k) => out.push((n, k)),
            Ev::Form(child) => order(nodes, child, hidden, out),
        }
    }
}

/// The runs the finder saw (`calls`, in drawing order) split into one list per node. `None` = the number of runs is not
/// the number the operators make (a missing font, text the walk does not see).
fn split(nodes: &[Node], calls: &[CallGlyphs], hidden: bool) -> Option<Vec<Vec<CallGlyphs>>> {
    let mut per: Vec<Vec<CallGlyphs>> = vec![Vec::new(); nodes.len()];
    let mut next = 0usize;
    for (n, k) in drawing_order(nodes, hidden) {
        let node = &nodes[n];
        let runs = if hidden { node.walk.hidden[k].runs } else { node.walk.shows[k].runs };
        let take = calls.get(next..next + runs)?;
        per[n].extend_from_slice(take);
        next += runs;
    }
    (next == calls.len()).then_some(per)
}

/// `remove_text` over the page and its forms: the content of every node with the glyphs under `rects` removed, in the order
/// of `nodes`. `calls` / `hidden` = the finder's runs of the whole page, forms included. Any doubt = `Err`.
pub fn remove_text_tree(nodes: &[Node], calls: &[CallGlyphs], hidden: &[CallGlyphs], truncated: bool, rects: &[Redact]) -> Result<Vec<Vec<u8>>, String> {
    let both = (split(nodes, calls, false), split(nodes, hidden, true));
    let (Some(calls), Some(hidden)) = both else {
        return Err("The text operators of this page and its forms do not match the text the program sees, so the text under a black box cannot be removed.".to_owned());
    };
    let mut out = Vec::with_capacity(nodes.len());
    for (n, node) in nodes.iter().enumerate() {
        out.push(redapply::remove_text(&node.data, &node.walk, &calls[n], &hidden[n], truncated, rects)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forms<'a>(list: &'a [(&'a str, &'a str)]) -> impl FnMut(usize, &[u8]) -> Option<Result<Vec<u8>, String>> + 'a {
        move |_, name| list.iter().find(|(n, _)| n.as_bytes() == name).map(|(_, d)| Ok(d.as_bytes().to_vec()))
    }

    #[test]
    fn order_is_drawing_order() {
        let page = "BT (a) Tj ET /F1 Do BT (b) Tj ET";
        let mut load = forms(&[("F1", "BT (x) Tj (y) Tj ET")]);
        let nodes = tree(page.as_bytes(), &mut load).unwrap();
        assert_eq!(nodes.len(), 2);
        assert_eq!(drawing_order(&nodes, false), vec![(0, 0), (1, 0), (1, 1), (0, 1)]);
    }

    #[test]
    fn picture_is_no_form() {
        let mut load = forms(&[]);
        let nodes = tree(b"/Im1 Do BT (a) Tj ET", &mut load).unwrap();
        assert_eq!(nodes[0].kids, vec![None]);
        assert_eq!(drawing_order(&nodes, false), vec![(0, 0)]);
    }

    #[test]
    fn nested_and_twice() {
        let page = "/A Do /A Do";
        let mut load = forms(&[("A", "(p) Tj /B Do"), ("B", "(q) Tj")]);
        let nodes = tree(page.as_bytes(), &mut load).unwrap();
        // two instances of A, each with its own B
        assert_eq!(nodes.len(), 5);
        assert_eq!(drawing_order(&nodes, false).len(), 4);
        let o = drawing_order(&nodes, false);
        assert_ne!(o[0].0, o[2].0);
    }

    #[test]
    fn endless_nesting_stops() {
        let mut load = |_: usize, _: &[u8]| Some(Ok(b"/A Do".to_vec()));
        assert!(tree(b"/A Do", &mut load).is_err());
    }

    #[test]
    fn refused_form_is_an_error() {
        let mut load = |_: usize, _: &[u8]| Some(Err("no".to_owned()));
        assert_eq!(tree(b"/A Do", &mut load).err().as_deref(), Some("no"));
    }

    use super::super::redapply::GlyphInfo;

    /// One run of two glyphs 10 wide from `x`, at y 90..102.
    fn run(x: f64) -> CallGlyphs {
        let g = |k: f64, next: bool| GlyphInfo { rect: [x + 10.0 * k, 90.0, x + 10.0 * k + 10.0, 102.0], adv_next: next.then_some(1000.0), adv_font: 1000.0, text: String::new() };
        CallGlyphs { glyphs: vec![g(0.0, true), g(1.0, false)], lock: None }
    }

    #[test]
    fn text_in_a_form_is_cut() {
        let page = "BT /F1 10 Tf (ab) Tj ET /F2 Do";
        let mut load = forms(&[("F2", "BT /F1 10 Tf (cd) Tj ET")]);
        let nodes = tree(page.as_bytes(), &mut load).unwrap();
        // runs in drawing order: page text at x 100, form text at x 300; a box over the form text only
        let calls = [run(100.0), run(300.0)];
        let boxes = [Redact { at: (295.0, 80.0), w: 30.0, h: 30.0 }];
        let out = remove_text_tree(&nodes, &calls, &[], false, &boxes).unwrap();
        assert_eq!(out[0], nodes[0].data);
        assert!(String::from_utf8(out[1].clone()).unwrap().contains("TJ"));
        assert!(!String::from_utf8(out[1].clone()).unwrap().contains("(cd) Tj"));
    }

    #[test]
    fn run_count_mismatch_is_refused() {
        let mut load = forms(&[("F2", "BT /F1 10 Tf (cd) Tj ET")]);
        let nodes = tree(b"BT /F1 10 Tf (ab) Tj ET /F2 Do", &mut load).unwrap();
        let boxes = [Redact { at: (0.0, 0.0), w: 1.0, h: 1.0 }];
        assert!(remove_text_tree(&nodes, &[run(100.0)], &[], false, &boxes).is_err());
        assert!(remove_text_tree(&nodes, &[run(100.0), run(300.0), run(500.0)], &[], false, &boxes).is_err());
    }
}
