//! R6c: a Form XObject read for the redaction walk. hayro runs a form with the caller's graphics state and its own
//! `/Resources` (the caller's when it has none). A form with `/OC` may be hidden by the viewer:
//! the walk cannot know, so the caller refuses it (counts of runs would differ).

use hayro_syntax::object::{Dict, Name, Stream};

/// Largest decoded form stream read (a hostile file must not fill memory).
const MAX_DATA: usize = 32 << 20;

/// What the walk needs of one form.
pub struct Form<'a> {
    pub data: Vec<u8>,
    /// The form's `/Matrix` (identity when missing): form space to the space of its `Do`.
    pub matrix: [f32; 6],
    /// The form's own `/Resources`; `None` = it draws with the caller's.
    pub resources: Option<Dict<'a>>,
    /// The form dict has `/OC`.
    pub has_oc: bool,
}

/// Why a name is not a usable form: `None` when `name` is no Form XObject (an image, say).
pub fn form_of<'a>(xobjects: &Dict<'a>, name: &[u8]) -> Option<Result<Form<'a>, &'static str>> {
    let s = xobjects.get::<Stream<'a>>(name)?;
    let d = s.dict();
    if d.get::<Name<'_>>(b"Subtype").is_none_or(|n| &*n != b"Form") {
        return None;
    }
    let Ok(data) = s.decoded_data() else { return Some(Err("A form under a black box cannot be read.")) };
    if data.len() > MAX_DATA {
        return Some(Err("A form under a black box is too large to read."));
    }
    let matrix = d.get::<[f32; 6]>(b"Matrix").filter(|m| m.iter().all(|v| v.is_finite())).unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    Some(Ok(Form { data: data.into_owned(), matrix, resources: d.get::<Dict<'a>>(b"Resources"), has_oc: d.contains_key(b"OC") }))
}
