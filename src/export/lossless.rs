//! Lossless turn of a JPEG for the `Originals` export (I7): the DCT coefficients are moved, no pixel is decoded or
//! re-encoded, so quality stays exactly as the file. Only possible when the picture sides fit the JPEG block grid
//! (`perfect`); otherwise `turn_jpeg` gives `None` and the caller renders the page as before.

/// The 8 turns / mirrors of a picture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Id,
    H,
    V,
    T,
    Tv,
    R90,
    R180,
    R270,
}

type M = [[i8; 2]; 2];

/// Matrix of an op on pixel coordinates (x right, y down).
fn mat(op: Op) -> M {
    match op {
        Op::Id => [[1, 0], [0, 1]],
        Op::H => [[-1, 0], [0, 1]],
        Op::V => [[1, 0], [0, -1]],
        Op::T => [[0, 1], [1, 0]],
        Op::Tv => [[0, -1], [-1, 0]],
        Op::R90 => [[0, -1], [1, 0]],
        Op::R180 => [[-1, 0], [0, -1]],
        Op::R270 => [[0, 1], [-1, 0]],
    }
}

fn mul(a: M, b: M) -> M {
    let mut r = [[0i8; 2]; 2];
    for i in 0..2 {
        for j in 0..2 {
            r[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j];
        }
    }
    r
}

const ALL: [Op; 8] = [Op::Id, Op::H, Op::V, Op::T, Op::Tv, Op::R90, Op::R180, Op::R270];

/// The op the EXIF orientation 1 to 8 asks for (same table as `io::orient::apply`).
fn exif_op(orient: u8) -> Op {
    match orient {
        2 => Op::H,
        3 => Op::R180,
        4 => Op::V,
        5 => Op::T,
        6 => Op::R90,
        7 => Op::Tv,
        8 => Op::R270,
        _ => Op::Id,
    }
}

/// EXIF turn first, then the own clockwise turn `own` degrees (0, 90, 180, 270). `None` for any other angle.
pub fn compose(orient: u8, own: u16) -> Option<Op> {
    let rot = match own % 360 {
        0 => Op::Id,
        90 => Op::R90,
        180 => Op::R180,
        270 => Op::R270,
        _ => return None,
    };
    let m = mul(mat(rot), mat(exif_op(orient)));
    ALL.into_iter().find(|&op| mat(op) == m)
}

// ---- glue (not in the sandbox test) ----
use libjpeg_turbo_rs::{transform_jpeg_with_options, MarkerCopyMode, TransformOp, TransformOptions};

fn crate_op(op: Op) -> TransformOp {
    match op {
        Op::Id => TransformOp::None,
        Op::H => TransformOp::HFlip,
        Op::V => TransformOp::VFlip,
        Op::T => TransformOp::Transpose,
        Op::Tv => TransformOp::Transverse,
        Op::R90 => TransformOp::Rot90,
        Op::R180 => TransformOp::Rot180,
        Op::R270 => TransformOp::Rot270,
    }
}

/// The JPEG `data` shown with EXIF orientation `orient`, turned `own` degrees more, as a new JPEG without pixel loss.
/// ICC profiles stay, EXIF does not (its orientation would turn the picture twice). `None` when the sides do not fit
/// the block grid, the angle is odd or the transform fails.
pub fn turn_jpeg(data: &[u8], orient: u8, own: u16) -> Option<Vec<u8>> {
    let op = compose(orient, own)?;
    let opts = TransformOptions {
        op: crate_op(op),
        perfect: true,
        optimize: true,
        copy_markers: MarkerCopyMode::IccOnly,
        ..Default::default()
    };
    let out = transform_jpeg_with_options(data, &opts).ok()?;
    // a JPEG starts with FFD8 and ends with FFD9
    (out.starts_with(&[0xFF, 0xD8]) && out.ends_with(&[0xFF, 0xD9])).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_only() {
        assert_eq!(compose(1, 0), Some(Op::Id));
        assert_eq!(compose(1, 90), Some(Op::R90));
        assert_eq!(compose(1, 180), Some(Op::R180));
        assert_eq!(compose(1, 270), Some(Op::R270));
        assert_eq!(compose(1, 45), None);
    }

    #[test]
    fn exif_only() {
        for (o, op) in [(2, Op::H), (3, Op::R180), (4, Op::V), (5, Op::T), (6, Op::R90), (7, Op::Tv), (8, Op::R270)] {
            assert_eq!(compose(o, 0), Some(op));
        }
        assert_eq!(compose(9, 0), Some(Op::Id));
    }

    #[test]
    fn composed() {
        assert_eq!(compose(6, 270), Some(Op::Id));
        assert_eq!(compose(6, 90), Some(Op::R180));
        assert_eq!(compose(3, 90), Some(Op::R270));
        assert_eq!(compose(2, 180), Some(Op::V));
        // T then 90 clockwise = flip
        assert_eq!(compose(5, 90), Some(Op::H));
    }

    #[test]
    fn matches_pixels() {
        // 3 rows x 2 columns, ops by pixel moves, compared with `io::orient::apply` (6 = rot90, 5 = fliph then rot270, 7 = fliph then rot90)
        fn rot90(g: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
            let (h, w) = (g.len(), g[0].len());
            (0..w).map(|x| (0..h).map(|y| g[h - 1 - y][x]).collect()).collect()
        }
        fn fliph(g: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
            g.into_iter().map(|r| r.into_iter().rev().collect()).collect()
        }
        fn flipv(g: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
            g.into_iter().rev().collect()
        }
        fn by_op(g: &[Vec<u8>], op: Op) -> Vec<Vec<u8>> {
            let g = g.to_vec();
            match op {
                Op::Id => g,
                Op::H => fliph(g),
                Op::V => flipv(g),
                Op::R90 => rot90(g),
                Op::R180 => rot90(rot90(g)),
                Op::R270 => rot90(rot90(rot90(g))),
                Op::T => rot90(rot90(rot90(fliph(g)))),
                Op::Tv => rot90(fliph(g)),
            }
        }
        let g = vec![vec![1u8, 2], vec![3, 4], vec![5, 6]];
        // transpose: rows become columns
        assert_eq!(by_op(&g, Op::T), vec![vec![1, 3, 5], vec![2, 4, 6]]);
        // every composed op equals the two steps done on pixels (own turn after the EXIF op)
        for o in 1..=8u8 {
            for own in [0u16, 90, 180, 270] {
                let mut want = by_op(&g, exif_op(o));
                for _ in 0..own / 90 {
                    want = rot90(want);
                }
                assert_eq!(by_op(&g, compose(o, own).unwrap()), want, "orient {o} own {own}");
            }
        }
    }
}
