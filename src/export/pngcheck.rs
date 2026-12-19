//! Checks the zlib data of a PNG that goes into a PDF unchanged (R54): it must inflate to exactly the bytes the
//! header promises, with a good zlib checksum. Nothing of the output is kept: a 32 KiB ring is reused.

use miniz_oxide::inflate::core::{decompress, inflate_flags, DecompressorOxide};
use miniz_oxide::inflate::TINFLStatus;

/// Bytes of the raw (filtered) image: one filter byte and `ceil(w * bits / 8)` bytes per row. `None` on overflow.
pub fn raw_len(w: u32, h: u32, bits_per_pixel: u32) -> Option<u64> {
    let stride = (u64::from(w) * u64::from(bits_per_pixel)).checked_add(7)? / 8;
    u64::from(h).checked_mul(stride.checked_add(1)?)
}

/// True when `zlib` is one complete, valid zlib stream that inflates to `expect` bytes.
pub fn inflates_to(zlib: &[u8], expect: u64) -> bool {
    let mut state = DecompressorOxide::new();
    // a ring: the decoder needs a power of two size when it wraps
    let mut ring = vec![0u8; 32 * 1024];
    let mask = ring.len() - 1;
    let (mut input, mut at, mut total) = (zlib, 0usize, 0u64);
    loop {
        let (status, used, wrote) = decompress(&mut state, input, &mut ring, at, inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER);
        input = &input[used..];
        at = (at + wrote) & mask;
        total += wrote as u64;
        if total > expect {
            return false;
        }
        match status {
            TINFLStatus::Done => return total == expect,
            // the ring was full: go on, unless nothing moved (cannot happen, but never loop for ever)
            TINFLStatus::HasMoreOutput if used > 0 || wrote > 0 => {}
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zlib(data: &[u8]) -> Vec<u8> {
        miniz_oxide::deflate::compress_to_vec_zlib(data, 6)
    }

    #[test]
    fn exact_size_passes() {
        let raw: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let z = zlib(&raw);
        assert!(inflates_to(&z, raw.len() as u64));
        assert!(!inflates_to(&z, raw.len() as u64 + 1));
        assert!(!inflates_to(&z, raw.len() as u64 - 1));
    }

    #[test]
    fn damage_is_found() {
        let raw: Vec<u8> = (0..100_000u32).map(|i| (i % 13) as u8).collect();
        let z = zlib(&raw);
        assert!(!inflates_to(&z[..z.len() - 10], raw.len() as u64)); // cut
        let mut bad = z.clone();
        let last = bad.len() - 1;
        bad[last] ^= 0x55; // checksum
        assert!(!inflates_to(&bad, raw.len() as u64));
        assert!(!inflates_to(&[], 0));
        assert!(!inflates_to(b"not zlib at all", 4));
    }

    #[test]
    fn trailing_bytes_are_ignored_and_empty_ok() {
        let mut z = zlib(&[1, 2, 3]);
        z.extend_from_slice(&[9, 9, 9]);
        assert!(inflates_to(&z, 3));
        assert!(inflates_to(&zlib(&[]), 0));
    }

    #[test]
    fn lengths() {
        assert_eq!(raw_len(3, 2, 24), Some(2 * (1 + 9)));
        assert_eq!(raw_len(5, 1, 1), Some(2)); // 5 bits = 1 byte + filter byte
        assert_eq!(raw_len(u32::MAX, u32::MAX, 48), None);
    }
}
