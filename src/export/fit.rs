//! Target size (I21): the settings tried one after the other until the PDF is small enough. The first try is the
//! person's own settings; each next one has less detail. Every try starts from the originals.

use super::pdf::{Mode, Options};
use super::shrink::Shrink;

/// Largest target size in kB (2 GB); 1 MB = 1000 kB = 1 000 000 bytes.
pub const MAX_KB: u32 = 2_000_000;

/// A typed size in MB (`1.5`, `1,5`) as kB; 0 = no limit, also for anything that is not a size.
pub fn parse_mb(text: &str) -> u32 {
    match text.trim().replace(',', ".").parse::<f64>() {
        Ok(mb) if mb.is_finite() && mb > 0.0 => (mb * 1000.0).round().min(f64::from(MAX_KB)) as u32,
        _ => 0,
    }
}

/// `kb` as the MB figure of the box and the chip; empty when there is no limit.
pub fn show_mb(kb: u32) -> String {
    if kb == 0 {
        String::new()
    } else {
        (f64::from(kb) / 1000.0).to_string()
    }
}

/// (pixels per inch, JPEG quality) of the steps, strongest last.
const STEPS: [(u32, u8); 5] = [(200, 80), (150, 70), (120, 55), (96, 40), (72, 30)];

/// The settings to try, in order: `base` itself, then the steps that are stronger than it.
pub fn ladder(base: &Options) -> Vec<Options> {
    let mut list = vec![base.clone()];
    // what `base` already caps at: no step may give more detail than that
    let cap = base.shrink.filter(|s| s.dpi > 0);
    for (dpi, quality) in STEPS {
        let dpi = cap.map_or(dpi, |s| dpi.min(s.dpi));
        let mut quality = cap.map_or(quality, |s| quality.min(s.quality));
        if base.mode == Mode::Jpeg {
            quality = quality.min(base.quality);
        }
        let shrink = Some(Shrink { dpi, quality, text: base.shrink.is_some_and(|s| s.text) });
        // the same settings as the try before would only build the same file again
        if list.last().is_some_and(|l| l.shrink == shrink && l.mode == Mode::Jpeg && l.quality == quality) {
            continue;
        }
        list.push(Options { shrink, mode: Mode::Jpeg, quality, ..base.clone() });
    }
    list
}

/// Tries `steps` settings in order with `size_of` and returns the first whose file is at most `target` bytes, with
/// `true`; when none is, the one that gave the smallest file, with `false`.
pub fn choose<E>(steps: usize, target: u64, mut size_of: impl FnMut(usize) -> Result<u64, E>) -> Result<(usize, bool), E> {
    let mut best = (0, u64::MAX);
    for i in 0..steps {
        let size = size_of(i)?;
        if size <= target {
            return Ok((i, true));
        }
        if size < best.1 {
            best = (i, size);
        }
    }
    Ok((best.0, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_never_add_detail() {
        let all = ladder(&Options::default());
        assert_eq!(all.len(), 6);
        assert_eq!(all[0].shrink, None);
        let base = Options { shrink: Some(Shrink { dpi: 150, quality: 60, text: true }), ..Options::default() };
        for o in &ladder(&base)[1..] {
            let s = o.shrink.expect("shrink");
            assert!(s.dpi <= 150 && s.quality <= 60 && s.text && o.quality == s.quality);
        }
    }

    #[test]
    fn typed_sizes() {
        assert_eq!(parse_mb("1.5"), 1500);
        assert_eq!(parse_mb(" 1,5 "), 1500);
        assert_eq!(parse_mb("1."), 1000);
        assert_eq!(parse_mb("9999999"), MAX_KB);
        for bad in ["", "0", "-1", "abc", "inf", "NaN"] {
            assert_eq!(parse_mb(bad), 0, "{bad}");
        }
        assert_eq!(show_mb(0), "");
        assert_eq!(show_mb(2000), "2");
        assert_eq!(show_mb(1500), "1.5");
        assert_eq!(parse_mb(&show_mb(1234)), 1234);
    }

    #[test]
    fn first_fit_else_smallest() {
        let sizes = [900_u64, 500, 300, 350];
        let run = |t| choose(sizes.len(), t, |i| Ok::<_, ()>(sizes[i]));
        assert_eq!(run(1000), Ok((0, true)));
        assert_eq!(run(400), Ok((2, true)));
        assert_eq!(run(100), Ok((2, false)));
        assert_eq!(choose(3, 1, |_| Err::<u64, _>("stop")), Err("stop"));
    }
}
