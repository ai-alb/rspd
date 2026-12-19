//! Minimal ZIP writer (html `makeZip`, 1397-1427): stored, no compression, UTF-8 names.
//! `None` when a plain ZIP cannot hold the files (more than 65535 files, or 4 GB and more).

fn crc_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    for (n, slot) in t.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    t
}

fn crc32(table: &[u32; 256], data: &[u8]) -> u32 {
    let mut r = 0xFFFF_FFFFu32;
    for &b in data {
        r = table[((r ^ u32::from(b)) & 0xFF) as usize] ^ (r >> 8);
    }
    r ^ 0xFFFF_FFFF
}

/// DOS date and time (UTC) of `secs` since 1970.
pub fn dos_time(secs: u64) -> (u16, u16) {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    // civil date from days since 1970 (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u16;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u16;
    let year = yoe + era * 400 + i64::from(month <= 2);
    let date = ((year - 1980).clamp(0, 127) as u16) << 9 | month << 5 | day;
    let time = ((rest / 3600) as u16) << 11 | (((rest % 3600) / 60) as u16) << 5 | ((rest % 60) / 2) as u16;
    (date, time)
}

pub fn write(files: &[(String, Vec<u8>)], secs: u64) -> Option<Vec<u8>> {
    if files.len() > 65_535 {
        return None;
    }
    let (date, time) = dos_time(secs);
    let table = crc_table();
    let mut body: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in files {
        let size = u32::try_from(data.len()).ok()?;
        let nm = name.as_bytes();
        let crc = crc32(&table, data);
        let off = u32::try_from(body.len()).ok()?;
        body.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        body.extend_from_slice(&20u16.to_le_bytes());
        body.extend_from_slice(&0x0800u16.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(&time.to_le_bytes());
        body.extend_from_slice(&date.to_le_bytes());
        body.extend_from_slice(&crc.to_le_bytes());
        body.extend_from_slice(&size.to_le_bytes());
        body.extend_from_slice(&size.to_le_bytes());
        body.extend_from_slice(&u16::try_from(nm.len()).ok()?.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(nm);
        body.extend_from_slice(data);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&time.to_le_bytes());
        central.extend_from_slice(&date.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&u16::try_from(nm.len()).ok()?.to_le_bytes());
        central.extend_from_slice(&[0u8; 12]); // extra, comment, disk, internal attributes (2 + 2 + 2 + 2 + 4 external)
        central.extend_from_slice(&off.to_le_bytes());
        central.extend_from_slice(nm);
    }
    let cd_at = u32::try_from(body.len()).ok()?;
    let cd_len = u32::try_from(central.len()).ok()?;
    if u64::from(cd_at) + u64::from(cd_len) + 22 >= 0xFFFF_FFFF {
        return None;
    }
    body.extend_from_slice(&central);
    body.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    body.extend_from_slice(&[0u8; 4]);
    body.extend_from_slice(&(files.len() as u16).to_le_bytes());
    body.extend_from_slice(&(files.len() as u16).to_le_bytes());
    body.extend_from_slice(&cd_len.to_le_bytes());
    body.extend_from_slice(&cd_at.to_le_bytes());
    body.extend_from_slice(&[0u8; 2]);
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_known() {
        assert_eq!(crc32(&crc_table(), b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn dos_dates() {
        // 2026-12-19 07:40:10 UTC
        let (d, t) = dos_time(1_797_666_010);
        assert_eq!((d >> 9) + 1980, 2026);
        assert_eq!((d >> 5) & 15, 12);
        assert_eq!(d & 31, 19);
        assert_eq!(t >> 11, 7);
    }
}
