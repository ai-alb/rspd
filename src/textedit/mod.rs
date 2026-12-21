//! Text editing of PDF pages (design.md, "text edit plan"). E1: find the text boxes of a page, read only. E2b: apply
//! the edits of a page to its content stream for the export.

#[allow(dead_code)]
mod apply;
pub mod catalog;
pub mod coverage;
pub mod embedded;
#[allow(dead_code)]
mod fontembed;
mod find;
pub mod fontmatch;
mod fontname;
mod formwalk;
mod group;
#[allow(dead_code)]
mod lex;
mod pics;
#[allow(dead_code)]
mod walk;
mod ocrbox;
mod paper;
#[allow(dead_code)]
mod redapply;
mod redart;
mod redcrop;
mod redfont;
mod redform;
mod redimg;
mod redlink;
mod redpix;
#[allow(dead_code)]
mod redtext;
mod tint;
#[allow(dead_code)]
mod typeset;
mod xform;

pub use apply::{BoxEdit, Mat, NewBox, Raw, Redact, TextEdits};
pub use pics::PicEdit;
pub use redapply::{cut_words, prove, CallGlyphs};
pub use redfont::FontCut;
pub use redimg::{do_names, new_name, stencil_bits, Pic};
pub use redlink::meets as link_meets;
pub use redpix::redo;
pub use apply::edit_key;
pub use apply::inv as inverse;
pub use fontembed::{extent, system_font, text_width, EditFont, FontFile};
pub use ocrbox::{paper_colour, size_for, to_points, PxBox};
pub use typeset::{lines, Align};
pub use tint::spread;
pub use find::{find, Found};
pub use formwalk::FormCut;
pub use group::TextBox;
pub use xform::{is_identity, map, matrix, pose, unmap, Pose, IDENTITY};

/// A page's content with the edits applied, and the fonts its new texts need (one per style used).
pub struct Edited {
    pub content: Vec<u8>,
    pub fonts: Vec<EditFont>,
    /// Pictures painted under black boxes (R3): drawn as `/RdPx<k> Do` by `content`.
    pub pics: Vec<Pic>,
    /// Names of the page's own pictures that `content` no longer draws: the copier must leave them out.
    pub replaced: Vec<Vec<u8>>,
    /// Words cut by black boxes on this page (R6a, `redapply::cut_words`): bookmarks that quote them are left out.
    pub cut_words: Vec<String>,
    /// Codes each font lost on this page (R6b, `redfont::font_cuts`): `/Widths` and `/ToUnicode` are scrubbed from them.
    pub font_cuts: Vec<FontCut>,
    /// Forms the page draws that were written again with glyphs cut (R6c-3c): `content` draws them as `/RdFm<k> Do`, the
    /// copier writes each as a new stream and leaves the original out.
    pub forms: Vec<FormCut>,
}

/// The content stream of `page` with `edits` applied (E2b, E3b). `Err` = why this page cannot be edited safely: the export
/// stops and says so, an edit is never dropped silently.
pub fn edited_content(page: &hayro_syntax::page::Page<'_>, edits: &TextEdits) -> Result<Edited, String> {
    let found = find(page).ok_or("The page has no usable size.")?;
    // a blank page has no `/Contents`: nothing to cut, but boxes and new text still go on it
    // the page's drawing runs closed in `q` ... `Q`: a `cm` it never undoes would move and mirror what is added after it
    let content = walk::closed(page.page_stream().unwrap_or(&[]));
    let boxes = fontname::keep_look(&content, &page.resources().fonts, &edits.boxes);
    let mut done = apply::apply(&content, &found.frames, &found.init, &boxes)?;
    fontname::keep_colours(&content, &found.calls, &boxes, &mut done.jobs);
    // pictures and drawing objects (P2): the text edits add no `Do`, so the places of the objects are those of the page
    if !edits.pics.is_empty() {
        done.content = pics::apply(&done.content, &found.init, &edits.pics)?;
    }
    for n in &edits.added {
        if n.text.trim().is_empty() || !n.size.is_finite() || n.size <= 0.0 {
            continue;
        }
        done.jobs.push(apply::new_job(n, &found.init)?);
    }
    let boxes = black_boxes(&edits.redact, &found.init)?;
    if done.jobs.is_empty() {
        done.content.push(b'\n');
        done.content.extend_from_slice(&boxes);
        return Ok(Edited { content: done.content, fonts: Vec::new(), pics: Vec::new(), replaced: Vec::new(), cut_words: Vec::new(), font_cuts: Vec::new(), forms: Vec::new() });
    }
    let (blocks, fonts) = fontembed::embed_all(&done.jobs)?;
    done.content.push(b'\n');
    done.content.extend_from_slice(&blocks);
    done.content.extend_from_slice(&boxes);
    Ok(Edited { content: done.content, fonts, pics: Vec::new(), replaced: Vec::new(), cut_words: Vec::new(), font_cuts: Vec::new(), forms: Vec::new() })
}

/// What `remove_under` makes of a page.
pub struct Removed {
    /// The content with the glyphs under the boxes cut out and the boxes drawn last.
    pub content: Vec<u8>,
    /// The glyphs the page drew before the cut (for `prove`): visible runs, then invisible ones.
    pub before: Vec<CallGlyphs>,
    pub font_cuts: Vec<FontCut>,
    /// Forms written again (R6c-3c), as `Edited::forms`.
    pub forms: Vec<FormCut>,
}

/// The page content and every form it draws (R6c-3c), with what each node needs besides its bytes.
struct Tree<'a> {
    nodes: Vec<formwalk::Node>,
    /// Per node: the font group its text names resolve in.
    fonts: Vec<hayro_syntax::object::Dict<'a>>,
    /// Per node: its `/Matrix` (identity for the page).
    mats: Vec<Mat>,
    /// Per node: the ExtGState group its `gs` names resolve in (R6e-2).
    gstates: Vec<hayro_syntax::object::Dict<'a>>,
}

/// The page content `stream` and every form it draws, as a tree of walks. A form with `/OC` is refused: the viewer may hide
/// it, so the runs the finder saw would not pair with the operators.
fn form_nodes<'a>(page: &hayro_syntax::page::Page<'a>, stream: &[u8]) -> Result<Tree<'a>, String> {
    // the XObject and font groups each node draws with, by node number: the page's, then for each form its own `/Resources` or,
    // when it has none, its caller's (hayro `form.rs`). `tree` numbers a node when `load` returns its data, so a push per form matches.
    let mut groups = vec![page.resources().x_objects.clone()];
    let mut fonts = vec![page.resources().fonts.clone()];
    let mut gstates = vec![page.resources().ext_g_states.clone()];
    let mut mats: Vec<Mat> = vec![IDENTITY];
    let nodes = {
        let mut load = |parent: usize, name: &[u8]| -> Option<Result<Vec<u8>, String>> {
            let group = groups.get(parent)?.clone();
            let font_group = fonts.get(parent)?.clone();
            let gs_group = gstates.get(parent)?.clone();
            let form = match redform::form_of(&group, name)? {
                Ok(f) => f,
                Err(why) => return Some(Err(why.to_owned())),
            };
            if form.has_oc {
                return Some(Err("A form under a black box can be hidden by the viewer, so it cannot be read.".to_owned()));
            }
            match &form.resources {
                Some(r) => {
                    groups.push(r.get::<hayro_syntax::object::Dict<'_>>(b"XObject").unwrap_or_default());
                    fonts.push(r.get::<hayro_syntax::object::Dict<'_>>(b"Font").unwrap_or_default());
                    gstates.push(r.get::<hayro_syntax::object::Dict<'_>>(b"ExtGState").unwrap_or_default());
                }
                None => {
                    groups.push(group);
                    fonts.push(font_group);
                    gstates.push(gs_group);
                }
            }
            mats.push(form.matrix.map(f64::from));
            Some(Ok(form.data))
        };
        formwalk::tree(stream, &mut load)?
    };
    Ok(Tree { nodes, fonts, mats, gstates })
}

/// The page alone as a tree (no form is followed).
fn page_only<'a>(page: &hayro_syntax::page::Page<'a>, stream: &[u8]) -> Tree<'a> {
    let w = walk::walk(stream);
    let kids = vec![None; w.dos.len()];
    Tree { nodes: vec![formwalk::Node { data: stream.to_vec(), walk: w, kids }], fonts: vec![page.resources().fonts.clone()], mats: vec![IDENTITY], gstates: vec![page.resources().ext_g_states.clone()] }
}

/// Per node, the matrix from its space to device (R6c-3d): the page's `init`; a form: its `/Matrix`, then the CTM of the `Do`
/// that draws it in the stream that draws it, then that stream's own. A parent always comes before its forms in `nodes`.
fn node_inits(t: &Tree<'_>, init: &Mat) -> Vec<Mat> {
    let mut v = vec![*init; t.nodes.len()];
    for (n, node) in t.nodes.iter().enumerate() {
        let at = redart::ctm_at_dos(&node.data);
        for (k, kid) in node.kids.iter().enumerate() {
            if let (Some(c), Some(m)) = (*kid, at.get(k)) {
                v[c] = apply::mul(&v[n], &apply::mul(m, &t.mats[c]));
            }
        }
    }
    v
}

/// The key a font is tallied under (R6c-3c(4)): on the page its resource name; in a form the name the page gives the same
/// font object. `None` = a font of a form that the page does not use (or a direct dict): the copier cannot swap it, nothing
/// of it is scrubbed.
fn font_key(fonts: &[hayro_syntax::object::Dict<'_>], node: usize, name: &[u8]) -> Option<Vec<u8>> {
    if node == 0 {
        return Some(name.to_vec());
    }
    let page = fonts.first()?;
    let r = fonts.get(node)?.get_ref(name)?;
    page.keys().filter(|k| page.get_ref(&**k) == Some(r)).map(|k| k.to_vec()).min()
}

/// What an ExtGState name does to the soft mask (R6e-2): `Some(true)` sets one, `Some(false)` clears it, `None` leaves it.
fn smask_in(g: &hayro_syntax::object::Dict<'_>, name: &[u8]) -> Option<bool> {
    let e = g.get::<hayro_syntax::object::Dict<'_>>(name)?;
    if e.get::<hayro_syntax::object::Dict<'_>>(b"SMask").is_some() {
        Some(true)
    } else if e.contains_key(b"SMask") {
        Some(false)
    } else {
        None
    }
}

/// `page` with the glyphs under `rects` cut out of its content stream and the black boxes drawn last (R2b), and the glyphs
/// the page drew before the cut (for `prove`). `page` is the page as the file will hold it (edits already in its content).
/// `Err` = why this page cannot be cleaned: never a half cut.
pub fn remove_under(page: &hayro_syntax::page::Page<'_>, rects: &[Redact], keep: Option<[f64; 4]>) -> Result<Removed, String> {
    let found = find(page).ok_or("The page has no usable size.")?;
    let stream = walk::closed(page.page_stream().unwrap_or(&[]));
    let stream: &[u8] = &stream;
    // the page and its forms: every node cut, a form that changed (or draws one that did) written again
    // a form that cannot be read or may be hidden (`/OC`) leaves the page alone as before: forms with text are then caught by
    // the count of the runs, forms without text never were a problem
    let tree = form_nodes(page, stream).unwrap_or_else(|_| page_only(page, stream));
    let (nodes, fonts) = (&tree.nodes, &tree.fonts);
    let mut cut = formwalk::remove_text_tree(nodes, &found.calls, &found.hidden_calls, found.truncated, rects)?;
    // line art under the boxes inside the forms (R4, R6c-3d); the page's own is cut below
    let inits = node_inits(&tree, &found.init);
    for n in 1..nodes.len() {
        cut[n] = redart::cut_gs(&cut[n], &inits[n], rects, keep, &|k| smask_in(&tree.gstates[n], k))?;
    }
    let done = formwalk::assemble(nodes, &cut)?;
    // the codes each font lost on the page and its forms (R6b)
    let font_cuts = formwalk::font_cuts_tree(nodes, &found.calls, &found.hidden_calls, rects, &|n, name| font_key(fonts, n, name));
    let (out, forms) = (done.page, done.forms);
    // line art under the boxes (R4): cut before the boxes are drawn, else the boxes would cut themselves
    let mut out = redart::cut_gs(&out, &found.init, rects, keep, &|k| smask_in(&tree.gstates[0], k))?;
    out.push(b'\n');
    out.extend_from_slice(&black_boxes(rects, &found.init)?);
    // the proof reads the visible runs, then the invisible ones (`glyphs` gives the same order)
    let mut before = found.calls;
    before.extend(found.hidden_calls);
    Ok(Removed { content: out, before, font_cuts, forms })
}

/// The matrix from the user space of `page` to device points (from the top left, page as turned): the space the black
/// boxes are in (R5b, to test link boxes against them).
pub fn device_matrix(page: &hayro_syntax::page::Page<'_>) -> Mat {
    use hayro::hayro_interpret::TransformExt;
    page.initial_transform(true).to_kurbo().as_coeffs()
}

/// The glyphs `page` draws: the visible runs in drawing order, then the invisible ones (a scan's text layer, R5a).
/// `Err` when the page has more text than is read.
pub fn glyphs(page: &hayro_syntax::page::Page<'_>) -> Result<Vec<CallGlyphs>, String> {
    let found = find(page).ok_or("The page has no usable size.")?;
    if found.truncated {
        return Err("This page has more text than the program reads.".to_owned());
    }
    let mut all = found.calls;
    all.extend(found.hidden_calls);
    Ok(all)
}

/// The black boxes as content, drawn last so they lie over the page and over new text (R1). A box with a bad size is an
/// error: nothing is dropped silently.
fn black_boxes(list: &[Redact], init: &Mat) -> Result<Vec<u8>, &'static str> {
    let init_inv = apply::inv(init).ok_or("The page has no usable size.")?;
    let mut out = Vec::new();
    for r in list {
        if ![r.at.0, r.at.1, r.w, r.h].iter().all(|v| v.is_finite()) || r.w <= 0.0 || r.h <= 0.0 {
            return Err("A black box has no usable size.");
        }
        out.extend_from_slice(&typeset::fill(&init_inv, [r.level(); 3], r.at, r.w, r.h));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_boxes_drawn_and_bad_sizes_refused() {
        let id = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let ok = black_boxes(&[Redact { at: (1.0, 2.0), w: 3.0, h: 4.0, white: false }], &id).unwrap();
        assert_eq!(String::from_utf8(ok).unwrap(), "q 1 0 0 1 0 0 cm 0 0 0 rg 1 2 3 4 re f Q\n");
        assert!(black_boxes(&[Redact { at: (1.0, 2.0), w: 0.0, h: 4.0, white: false }], &id).is_err());
        assert!(black_boxes(&[Redact { at: (f64::NAN, 2.0), w: 3.0, h: 4.0, white: false }], &id).is_err());
        assert!(black_boxes(&[], &id).unwrap().is_empty());
    }
}
