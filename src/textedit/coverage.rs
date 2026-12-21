//! Pure: how much of each pixel closed polygons cover (nonzero winding), for letters drawn as the export's outlines.

/// Sample rows per pixel row; along a row the share is exact.
const SUB: usize = 4;

/// Alpha per pixel of a `w` x `h` image; points are in pixels, y down.
pub fn coverage(contours: &[Vec<(f32, f32)>], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    let mut row = vec![0.0f32; w];
    let mut cross: Vec<(f32, i32)> = Vec::new();
    for y in 0..h {
        row.fill(0.0);
        for s in 0..SUB {
            let at = y as f32 + (s as f32 + 0.5) / SUB as f32;
            cross.clear();
            for c in contours {
                for (i, &a) in c.iter().enumerate() {
                    let b = c[(i + 1) % c.len()];
                    if (a.1 <= at) != (b.1 <= at) {
                        cross.push((a.0 + (at - a.1) / (b.1 - a.1) * (b.0 - a.0), if b.1 > a.1 { 1 } else { -1 }));
                    }
                }
            }
            cross.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut wind = 0;
            for p in cross.windows(2) {
                wind += p[0].1;
                if wind == 0 {
                    continue;
                }
                let (x0, x1) = (p[0].0.clamp(0.0, w as f32), p[1].0.clamp(0.0, w as f32));
                for x in x0 as usize..(x1.ceil() as usize).min(w) {
                    row[x] += (x1.min(x as f32 + 1.0) - x0.max(x as f32)).max(0.0) / SUB as f32;
                }
            }
        }
        for (o, v) in out[y * w..(y + 1) * w].iter_mut().zip(&row) {
            *o = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::coverage;

    #[test]
    fn edges_are_partial() {
        let square = vec![vec![(0.5, 0.0), (2.0, 0.0), (2.0, 1.0), (0.5, 1.0)]];
        assert_eq!(coverage(&square, 3, 1), vec![128, 255, 0]);
    }

    #[test]
    fn hole_stays_open() {
        let q = |a: f32, b: f32| vec![(a, a), (b, a), (b, b), (a, b)];
        let mut hole = q(1.0, 2.0);
        hole.reverse();
        assert_eq!(coverage(&[q(0.0, 3.0), hole], 3, 3)[4], 0);
    }
}
