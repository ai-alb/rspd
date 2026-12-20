//! R6c-3a: the content of a page and of every Form XObject it draws, as a tree of walks. hayro runs a form where its `Do`
//! stands, so the runs of the interpreter come in drawing order: the shows of a stream before a `Do`, then the shows of
//! the form, then the rest. `drawing_order` lists the shows in that order, so they pair with the finder's runs one to one.
//! Pure: the caller reads the forms (`redform::form_of`) through a closure. Unit tests.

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

/// Every show (not the hidden ones) as `(node, index in that node's walk.shows)`, in the order the interpreter draws them.
pub fn drawing_order(nodes: &[Node]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if !nodes.is_empty() {
        order(nodes, 0, &mut out);
    }
    out
}

fn order(nodes: &[Node], n: usize, out: &mut Vec<(usize, usize)>) {
    let node = &nodes[n];
    // shows and `Do`s of one stream by position: a show draws before a `Do` that stands after it
    enum Ev {
        Show(usize),
        Form(usize),
    }
    let mut events: Vec<(usize, Ev)> = Vec::new();
    for (k, s) in node.walk.shows.iter().enumerate() {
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
            Ev::Form(child) => order(nodes, child, out),
        }
    }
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
        assert_eq!(drawing_order(&nodes), vec![(0, 0), (1, 0), (1, 1), (0, 1)]);
    }

    #[test]
    fn picture_is_no_form() {
        let mut load = forms(&[]);
        let nodes = tree(b"/Im1 Do BT (a) Tj ET", &mut load).unwrap();
        assert_eq!(nodes[0].kids, vec![None]);
        assert_eq!(drawing_order(&nodes), vec![(0, 0)]);
    }

    #[test]
    fn nested_and_twice() {
        let page = "/A Do /A Do";
        let mut load = forms(&[("A", "(p) Tj /B Do"), ("B", "(q) Tj")]);
        let nodes = tree(page.as_bytes(), &mut load).unwrap();
        // two instances of A, each with its own B
        assert_eq!(nodes.len(), 5);
        assert_eq!(drawing_order(&nodes).len(), 4);
        let o = drawing_order(&nodes);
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
}
