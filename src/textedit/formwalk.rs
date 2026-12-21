//! R6c-3a: the content of a page and of every Form XObject it draws, as a tree of walks. hayro runs a form where its `Do`
//! stands, so the runs of the interpreter come in drawing order: the shows of a stream before a `Do`, then the shows of
//! the form, then the rest. `drawing_order` lists the shows in that order, so they pair with the finder's runs one to one.
//! Pure: the caller reads the forms (`redform::form_of`) through a closure. Unit tests.

use super::apply::Redact;
use super::redapply::{self, CallGlyphs};
use super::redfont;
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
    for (i, name) in names.into_iter().enumerate() {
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
        // the form starts with the text state its `Do` had
        let walk = walk::walk_from(&data, nodes[n].walk.dos.get(i));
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

/// `redfont::font_cuts_parts` over the nodes: `calls` / `hidden` = the finder's runs of the whole page (as `remove_text_tree`).
/// Call after `remove_text_tree` succeeded (the runs then pair with the shows).
pub fn font_cuts_tree(nodes: &[Node], calls: &[CallGlyphs], hidden: &[CallGlyphs], rects: &[Redact], id: &dyn Fn(usize, &[u8]) -> Option<Vec<u8>>) -> Vec<redfont::FontCut> {
    let (Some(c), Some(h)) = (split(nodes, calls, false), split(nodes, hidden, true)) else { return Vec::new() };
    let parts: Vec<redfont::Part<'_>> = nodes.iter().enumerate().map(|(n, node)| (node.data.as_slice(), &node.walk, c[n].as_slice(), h[n].as_slice())).collect();
    redfont::font_cuts_parts(&parts, rects, id)
}

/// A form of the page written again for a black-box pass (R6c-3c): the copier writes it as a new object under `name`.
#[derive(Clone, Debug, PartialEq)]
pub struct FormCut {
    /// The name the form had where it was drawn: in the `Resources` of the page, or of the outer form.
    pub from: Vec<u8>,
    /// The new name (`RdFm<k>`, unique on the page) the `Do` that draws the copy uses.
    pub name: Vec<u8>,
    /// The new content stream.
    pub data: Vec<u8>,
    /// Forms drawn inside it that were written again too: their `from` is a name in this form's own `Resources`.
    pub kids: Vec<FormCut>,
}

/// The page content and the forms that must be written again.
#[derive(Debug, PartialEq)]
pub struct Cut {
    pub page: Vec<u8>,
    pub forms: Vec<FormCut>,
}

/// Name of the `k`-th copy of a form.
pub fn copy_name(k: usize) -> Vec<u8> {
    format!("RdFm{k}").into_bytes()
}

/// Puts the cut contents `cut` (one per node, as `remove_text_tree` gives them) together: a form whose content changed, or
/// that draws a form which changed, becomes a `FormCut`, and the `Do` that draws it names the copy. A form left as it was
/// stays where it is (the page keeps drawing the original).
pub fn assemble(nodes: &[Node], cut: &[Vec<u8>]) -> Result<Cut, String> {
    if nodes.is_empty() || cut.len() != nodes.len() {
        return Err("The forms under a black box do not match.".to_owned());
    }
    let mut next = 0usize;
    let (page, forms, _) = build(nodes, cut, 0, &mut next)?;
    Ok(Cut { page, forms })
}

/// The new content of node `n`, the forms it draws that changed, and whether anything in it changed.
fn build(nodes: &[Node], cut: &[Vec<u8>], n: usize, next: &mut usize) -> Result<(Vec<u8>, Vec<FormCut>, bool), String> {
    let mut data = cut[n].clone();
    let mut changed = data != nodes[n].data;
    // the cut keeps every `Do`, in order: its own walk gives their places in the new bytes
    let dos = walk::walk(&data).dos;
    if dos.len() != nodes[n].walk.dos.len() {
        return Err("A form under a black box could not be rewritten.".to_owned());
    }
    let mut forms = Vec::new();
    let mut edits: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    for (k, kid) in nodes[n].kids.iter().enumerate() {
        let Some(c) = *kid else { continue };
        let (sub, subs, sub_changed) = build(nodes, cut, c, next)?;
        if !sub_changed {
            continue;
        }
        let name = copy_name(*next);
        *next += 1;
        let mut call = b"/".to_vec();
        call.extend_from_slice(&name);
        call.extend_from_slice(b" Do");
        edits.push((dos[k].start, dos[k].end, call));
        forms.push(FormCut { from: nodes[n].walk.dos[k].name.clone(), name, data: sub, kids: subs });
        changed = true;
    }
    for (start, end, call) in edits.into_iter().rev() {
        data.splice(start..end, call);
    }
    Ok((data, forms, changed))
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
        let boxes = [Redact { at: (295.0, 80.0), w: 30.0, h: 30.0, white: false }];
        let out = remove_text_tree(&nodes, &calls, &[], false, &boxes).unwrap();
        assert_eq!(out[0], nodes[0].data);
        assert!(String::from_utf8(out[1].clone()).unwrap().contains("TJ"));
        assert!(!String::from_utf8(out[1].clone()).unwrap().contains("(cd) Tj"));
    }

    #[test]
    fn run_count_mismatch_is_refused() {
        let mut load = forms(&[("F2", "BT /F1 10 Tf (cd) Tj ET")]);
        let nodes = tree(b"BT /F1 10 Tf (ab) Tj ET /F2 Do", &mut load).unwrap();
        let boxes = [Redact { at: (0.0, 0.0), w: 1.0, h: 1.0, white: false }];
        assert!(remove_text_tree(&nodes, &[run(100.0)], &[], false, &boxes).is_err());
        assert!(remove_text_tree(&nodes, &[run(100.0), run(300.0), run(500.0)], &[], false, &boxes).is_err());
    }

    #[test]
    fn untouched_forms_stay() {
        let mut load = forms(&[("F2", "BT (cd) Tj ET")]);
        let nodes = tree(b"BT (ab) Tj ET /F2 Do", &mut load).unwrap();
        let cut: Vec<Vec<u8>> = nodes.iter().map(|n| n.data.clone()).collect();
        let c = assemble(&nodes, &cut).unwrap();
        assert!(c.forms.is_empty());
        assert_eq!(c.page, nodes[0].data);
    }

    #[test]
    fn changed_form_is_renamed_in_the_page() {
        let mut load = forms(&[("F2", "BT (cd) Tj ET"), ("F3", "BT (ef) Tj ET")]);
        let nodes = tree(b"/F2 Do q /F3 Do Q", &mut load).unwrap();
        let mut cut: Vec<Vec<u8>> = nodes.iter().map(|n| n.data.clone()).collect();
        cut[1] = b"BT [<63>] TJ ET".to_vec();
        let c = assemble(&nodes, &cut).unwrap();
        assert_eq!(String::from_utf8(c.page).unwrap(), "/RdFm0 Do q /F3 Do Q");
        assert_eq!(c.forms.len(), 1);
        assert_eq!((c.forms[0].from.as_slice(), c.forms[0].name.as_slice()), (&b"F2"[..], &b"RdFm0"[..]));
        assert_eq!(c.forms[0].data, b"BT [<63>] TJ ET");
    }

    #[test]
    fn nested_change_copies_the_outer_form_too() {
        let mut load = forms(&[("A", "(p) Tj /B Do"), ("B", "(q) Tj")]);
        let nodes = tree(b"/A Do", &mut load).unwrap();
        let mut cut: Vec<Vec<u8>> = nodes.iter().map(|n| n.data.clone()).collect();
        // only the inner form changed
        cut[2] = b"[] TJ".to_vec();
        let c = assemble(&nodes, &cut).unwrap();
        assert_eq!(c.forms.len(), 1);
        let outer = &c.forms[0];
        assert_eq!(outer.from, b"A");
        // the outer copy draws the inner copy
        assert_eq!(String::from_utf8(outer.data.clone()).unwrap(), "(p) Tj /RdFm0 Do");
        assert_eq!(outer.kids.len(), 1);
        assert_eq!((outer.kids[0].from.as_slice(), outer.kids[0].data.as_slice()), (&b"B"[..], &b"[] TJ"[..]));
        assert_eq!(String::from_utf8(c.page).unwrap(), "/RdFm1 Do");
    }

    #[test]
    fn same_form_twice_makes_two_copies() {
        let mut load = forms(&[("A", "(p) Tj")]);
        let nodes = tree(b"/A Do /A Do", &mut load).unwrap();
        let mut cut: Vec<Vec<u8>> = nodes.iter().map(|n| n.data.clone()).collect();
        cut[1] = b"[] TJ".to_vec();
        cut[2] = b"[] TJ".to_vec();
        let c = assemble(&nodes, &cut).unwrap();
        assert_eq!(String::from_utf8(c.page).unwrap(), "/RdFm0 Do /RdFm1 Do");
        assert_eq!(c.forms.len(), 2);
    }
}
