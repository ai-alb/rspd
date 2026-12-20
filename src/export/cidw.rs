//! R6b-3: the `/W` widths array of a CID font with the widths of cut codes reset to 0. Pure (no PDF types) so it is
//! unit-tested on its own. `/W` is `c [w1 w2 ...]` (widths from CID `c`) or `c1 c2 w` (one width for a range).

use std::collections::BTreeSet;

/// One entry of a `/W` array.
#[derive(Clone, Debug, PartialEq)]
pub enum W {
    /// `c [w1 w2 ...]`
    List(u32, Vec<f32>),
    /// `c1 c2 w`, both ends included.
    Range(u32, u32, f32),
}

/// `w` with every CID in `gone` set to width 0. A gone CID that no entry covers gets an entry too (it would get `/DW`).
/// A range that holds a gone CID is split around it.
pub fn scrub(w: &[W], gone: &[u32]) -> Vec<W> {
    let gone: BTreeSet<u32> = gone.iter().copied().collect();
    let mut covered = BTreeSet::new();
    let mut out = Vec::new();
    for e in w {
        match e {
            W::List(c, ws) => {
                let mut v = ws.clone();
                for (i, x) in v.iter_mut().enumerate() {
                    let id = c.saturating_add(i as u32);
                    if gone.contains(&id) {
                        *x = 0.0;
                        covered.insert(id);
                    }
                }
                out.push(W::List(*c, v));
            }
            W::Range(a, b, x) => {
                let hit: Vec<u32> = gone.range(*a..=*b).copied().collect();
                if hit.is_empty() {
                    out.push(e.clone());
                    continue;
                }
                covered.extend(hit.iter().copied());
                let mut next = *a;
                let mut i = 0;
                while i < hit.len() {
                    // the run of consecutive gone CIDs starting at hit[i]
                    let start = hit[i];
                    let mut end = start;
                    while i + 1 < hit.len() && hit[i + 1] == end + 1 {
                        i += 1;
                        end = hit[i];
                    }
                    if start > next {
                        out.push(W::Range(next, start - 1, *x));
                    }
                    out.push(W::List(start, vec![0.0; (end - start + 1) as usize]));
                    next = end.saturating_add(1);
                    i += 1;
                }
                if next <= *b && !(next == 0 && *b == u32::MAX) {
                    out.push(W::Range(next, *b, *x));
                }
            }
        }
    }
    // gone CIDs outside every entry: runs of consecutive ones
    let rest: Vec<u32> = gone.difference(&covered).copied().collect();
    let mut i = 0;
    while i < rest.len() {
        let start = rest[i];
        let mut n = 1usize;
        while i + 1 < rest.len() && rest[i + 1] == rest[i] + 1 {
            i += 1;
            n += 1;
        }
        out.push(W::List(start, vec![0.0; n]));
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_entry_zeroed() {
        let r = scrub(&[W::List(10, vec![5.0, 6.0, 7.0])], &[11]);
        assert_eq!(r, vec![W::List(10, vec![5.0, 0.0, 7.0])]);
    }

    #[test]
    fn range_split_around_gone() {
        let r = scrub(&[W::Range(1, 10, 500.0)], &[4, 5, 10]);
        assert_eq!(r, vec![W::Range(1, 3, 500.0), W::List(4, vec![0.0, 0.0]), W::Range(6, 9, 500.0), W::List(10, vec![0.0])]);
    }

    #[test]
    fn range_without_hit_kept_and_uncovered_added() {
        let r = scrub(&[W::Range(1, 3, 9.0)], &[20, 21, 40]);
        assert_eq!(r, vec![W::Range(1, 3, 9.0), W::List(20, vec![0.0, 0.0]), W::List(40, vec![0.0])]);
    }

    #[test]
    fn range_gone_at_start_and_whole() {
        assert_eq!(scrub(&[W::Range(5, 6, 1.0)], &[5, 6]), vec![W::List(5, vec![0.0, 0.0])]);
        assert_eq!(scrub(&[W::Range(0, u32::MAX, 1.0)], &[0]), vec![W::List(0, vec![0.0]), W::Range(1, u32::MAX, 1.0)]);
    }
}
