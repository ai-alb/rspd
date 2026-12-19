//! The turn an AVIF file asks for (R38): `irot` and `imir` properties of the primary item, read from the ISO box
//! structure (`meta` > `pitm`, `iprp` > `ipco` + `ipma`). `avif-parse` 2.1.0 does not give them. Pure, no dependency.

/// Boxes at the start of `d`: (type, body). Stops at the first box that does not fit.
fn boxes(d: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0_usize;
    while out.len() < 10_000 && d.len().saturating_sub(at) >= 8 {
        let p = &d[at..];
        let size = u32::from_be_bytes([p[0], p[1], p[2], p[3]]) as u64;
        let typ = [p[4], p[5], p[6], p[7]];
        let (hdr, size) = match size {
            1 if p.len() >= 16 => (16_usize, u64::from_be_bytes([p[8], p[9], p[10], p[11], p[12], p[13], p[14], p[15]])),
            0 => (8, p.len() as u64),
            s => (8, s),
        };
        if size < hdr as u64 || size > p.len() as u64 {
            break;
        }
        out.push((typ, &p[hdr..size as usize]));
        at += size as usize;
    }
    out
}

fn find<'a>(list: &[([u8; 4], &'a [u8])], typ: &[u8; 4]) -> Option<&'a [u8]> {
    list.iter().find(|(t, _)| t == typ).map(|(_, b)| *b)
}

/// One step of the turn.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    /// Anticlockwise quarter turns (1 to 3).
    Ccw(u8),
    /// Mirror left to right (`imir` axis 0, the vertical axis).
    Left,
    /// Mirror top to bottom (`imir` axis 1).
    Top,
}

/// The `irot` / `imir` steps of the primary item in the order they are associated.
fn steps(d: &[u8]) -> Vec<Step> {
    let top = boxes(d);
    let Some(meta) = find(&top, b"meta") else { return Vec::new() };
    // `meta` is a full box: 4 bytes version + flags
    let Some(meta) = meta.get(4..) else { return Vec::new() };
    let kids = boxes(meta);
    let primary = match find(&kids, b"pitm") {
        Some(b) if b.len() >= 6 && b[0] == 0 => u32::from(u16::from_be_bytes([b[4], b[5]])),
        Some(b) if b.len() >= 8 => u32::from_be_bytes([b[4], b[5], b[6], b[7]]),
        _ => return Vec::new(),
    };
    let Some(iprp) = find(&kids, b"iprp") else { return Vec::new() };
    let parts = boxes(iprp);
    let (Some(ipco), Some(ipma)) = (find(&parts, b"ipco"), find(&parts, b"ipma")) else { return Vec::new() };
    let props = boxes(ipco);
    // ipma: version, flags (bit 0 = 15 bit property index), entry count, then per item its associations
    if ipma.len() < 8 {
        return Vec::new();
    }
    let (version, wide) = (ipma[0], ipma[3] & 1 == 1);
    let count = u32::from_be_bytes([ipma[4], ipma[5], ipma[6], ipma[7]]);
    let mut at = 8_usize;
    let mut found: Vec<usize> = Vec::new();
    for _ in 0..count.min(100_000) {
        let id = if version < 1 {
            let Some(b) = ipma.get(at..at + 2) else { break };
            at += 2;
            u32::from(u16::from_be_bytes([b[0], b[1]]))
        } else {
            let Some(b) = ipma.get(at..at + 4) else { break };
            at += 4;
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        };
        let Some(&n) = ipma.get(at) else { break };
        at += 1;
        for _ in 0..n {
            let index = if wide {
                let Some(b) = ipma.get(at..at + 2) else { return Vec::new() };
                at += 2;
                usize::from(u16::from_be_bytes([b[0], b[1]]) & 0x7fff)
            } else {
                let Some(&b) = ipma.get(at) else { return Vec::new() };
                at += 1;
                usize::from(b & 0x7f)
            };
            if id == primary {
                found.push(index);
            }
        }
    }
    let mut out = Vec::new();
    for index in found {
        // property indexes count from 1, 0 = none
        let Some((typ, body)) = index.checked_sub(1).and_then(|i| props.get(i)) else { continue };
        match (typ, body.first()) {
            (b"irot", Some(&b)) => {
                let q = b & 3;
                if q != 0 {
                    out.push(Step::Ccw(q));
                }
            }
            (b"imir", Some(&b)) => out.push(if b & 1 == 0 { Step::Left } else { Step::Top }),
            _ => {}
        }
    }
    out
}

/// A small test picture (w, h, pixels) to find the EXIF orientation by pixel moves.
type Grid = (usize, usize, Vec<u8>);

fn cw(g: &Grid) -> Grid {
    let (w, h, p) = g;
    let mut out = vec![0; p.len()];
    for y in 0..*w {
        for x in 0..*h {
            out[y * h + x] = p[(h - 1 - x) * w + y];
        }
    }
    (*h, *w, out)
}

fn flip_h(g: &Grid) -> Grid {
    let (w, h, p) = g;
    let mut out = vec![0; p.len()];
    for y in 0..*h {
        for x in 0..*w {
            out[y * w + x] = p[y * w + (w - 1 - x)];
        }
    }
    (*w, *h, out)
}

fn flip_v(g: &Grid) -> Grid {
    let (w, h, p) = g;
    let mut out = vec![0; p.len()];
    for y in 0..*h {
        for x in 0..*w {
            out[y * w + x] = p[(h - 1 - y) * w + x];
        }
    }
    (*w, *h, out)
}

/// The EXIF orientation 1 to 8 that gives the same picture as `steps` (same table as `io::orient::apply`:
/// 2 fliph, 3 rot180, 4 flipv, 5 fliph then rot270, 6 rot90, 7 fliph then rot90, 8 rot270; turns clockwise).
fn exif_of(steps: &[Step]) -> u8 {
    let start: Grid = (2, 3, vec![1, 2, 3, 4, 5, 6]);
    let mut g = start.clone();
    for s in steps {
        g = match s {
            Step::Ccw(q) => (0..(4 - q) % 4).fold(g, |g, _| cw(&g)),
            Step::Left => flip_h(&g),
            Step::Top => flip_v(&g),
        };
    }
    let turn = |g: Grid, n: u8| (0..n).fold(g, |g, _| cw(&g));
    let table: [Grid; 8] = [
        start.clone(),
        flip_h(&start),
        turn(start.clone(), 2),
        flip_v(&start),
        turn(flip_h(&start), 3),
        turn(start.clone(), 1),
        turn(flip_h(&start), 1),
        turn(start.clone(), 3),
    ];
    table.iter().position(|t| *t == g).map_or(1, |i| i as u8 + 1)
}

/// The EXIF orientation (1 = none) the primary item asks for.
pub fn orientation(d: &[u8]) -> u8 {
    let s = steps(d);
    if s.is_empty() {
        1
    } else {
        exif_of(&s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(typ: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(typ);
        v.extend_from_slice(body);
        v
    }

    /// An AVIF-like file: primary item 1 with the given property bytes (`irot` angle, `imir` axis).
    fn file(props: &[(&[u8; 4], u8)], wide: bool, other_item: bool) -> Vec<u8> {
        let mut ipco = Vec::new();
        ipco.extend(bx(b"ispe", &[0; 12]));
        for (t, b) in props {
            ipco.extend(bx(t, &[*b]));
        }
        let mut ipma = vec![0, 0, 0, wide as u8, 0, 0, 0, 1 + other_item as u8];
        let put = |v: &mut Vec<u8>, i: u16| if wide { v.extend(i.to_be_bytes()) } else { v.push(i as u8) };
        ipma.extend([0, 1, props.len() as u8 + 1]);
        put(&mut ipma, 0x01);
        for i in 0..props.len() {
            put(&mut ipma, 2 + i as u16);
        }
        if other_item {
            // item 2 is turned too, but is not the primary one
            ipma.extend([0, 2, 1]);
            put(&mut ipma, 2);
        }
        let mut iprp = bx(b"ipco", &ipco);
        iprp.extend(bx(b"ipma", &ipma));
        let mut meta = vec![0, 0, 0, 0];
        meta.extend(bx(b"pitm", &[0, 0, 0, 0, 0, 1]));
        meta.extend(bx(b"iprp", &iprp));
        let mut f = bx(b"ftyp", b"avif\0\0\0\0avif");
        f.extend(bx(b"meta", &meta));
        f
    }

    #[test]
    fn nothing() {
        assert_eq!(orientation(&file(&[], false, false)), 1);
        assert_eq!(orientation(b"junk"), 1);
        assert_eq!(orientation(&[]), 1);
    }

    #[test]
    fn turns_and_mirrors() {
        // irot angle 1 = 90 degrees anticlockwise = EXIF 8, 2 = 180 = 3, 3 = 270 anticlockwise = 90 clockwise = 6
        assert_eq!(orientation(&file(&[(b"irot", 1)], false, false)), 8);
        assert_eq!(orientation(&file(&[(b"irot", 2)], true, false)), 3);
        assert_eq!(orientation(&file(&[(b"irot", 3)], false, true)), 6);
        assert_eq!(orientation(&file(&[(b"imir", 0)], false, false)), 2);
        assert_eq!(orientation(&file(&[(b"imir", 1)], false, false)), 4);
        // order matters: irot then imir
        let a = orientation(&file(&[(b"irot", 1), (b"imir", 0)], false, false));
        let b = orientation(&file(&[(b"imir", 0), (b"irot", 1)], false, false));
        assert_ne!(a, b);
        assert!([5, 7].contains(&a) && [5, 7].contains(&b));
        // reserved bits are ignored
        assert_eq!(orientation(&file(&[(b"irot", 0xfd)], false, false)), 8);
    }

    #[test]
    fn broken_input_does_not_panic() {
        let f = file(&[(b"irot", 1)], false, false);
        for n in 0..f.len() {
            let _ = orientation(&f[..n]);
        }
        let mut g = f.clone();
        for i in 0..g.len() {
            g[i] = 0xff;
            let _ = orientation(&g);
            g[i] = f[i];
        }
    }
}
