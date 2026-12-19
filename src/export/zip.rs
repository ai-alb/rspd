//! Minimal ZIP writer (html `makeZip`, 1397-1427): stored, no compression, UTF-8 names.
//! `None` when a plain ZIP cannot hold the files (more than 65535 files, or 4 GB and more).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};

/// Eight CRC tables: `t[0]` is the plain byte table, `t[k]` moves a byte through `k` more zero bytes.
type Table = [[u32; 256]; 8];

fn crc_table() -> Table {
    let mut t = [[0u32; 256]; 8];
    for n in 0..256 {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        t[0][n] = c;
    }
    for n in 0..256 {
        for k in 1..8 {
            let prev = t[k - 1][n];
            t[k][n] = t[0][(prev & 0xFF) as usize] ^ (prev >> 8);
        }
    }
    t
}

/// CRC-32, eight bytes a step (slicing-by-8): about 3 times the speed of one byte a step (sandbox, 200 MB).
fn crc32(t: &Table, data: &[u8]) -> u32 {
    let mut r = 0xFFFF_FFFFu32;
    let mut chunks = data.chunks_exact(8);
    for c in &mut chunks {
        let lo = u32::from_le_bytes([c[0], c[1], c[2], c[3]]) ^ r;
        let hi = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
        r = t[7][(lo & 0xFF) as usize]
            ^ t[6][((lo >> 8) & 0xFF) as usize]
            ^ t[5][((lo >> 16) & 0xFF) as usize]
            ^ t[4][(lo >> 24) as usize]
            ^ t[3][(hi & 0xFF) as usize]
            ^ t[2][((hi >> 8) & 0xFF) as usize]
            ^ t[1][((hi >> 16) & 0xFF) as usize]
            ^ t[0][(hi >> 24) as usize];
    }
    for &b in chunks.remainder() {
        r = t[0][((r ^ u32::from(b)) & 0xFF) as usize] ^ (r >> 8);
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

/// Local file header (stored, UTF-8 name) of an entry.
fn local(nm: &[u8], crc: u32, size: u32, time: u16, date: u16) -> Vec<u8> {
    let mut h = Vec::with_capacity(30 + nm.len());
    h.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    h.extend_from_slice(&20u16.to_le_bytes());
    h.extend_from_slice(&0x0800u16.to_le_bytes());
    h.extend_from_slice(&0u16.to_le_bytes());
    h.extend_from_slice(&time.to_le_bytes());
    h.extend_from_slice(&date.to_le_bytes());
    h.extend_from_slice(&crc.to_le_bytes());
    h.extend_from_slice(&size.to_le_bytes());
    h.extend_from_slice(&size.to_le_bytes());
    h.extend_from_slice(&(nm.len() as u16).to_le_bytes());
    h.extend_from_slice(&0u16.to_le_bytes());
    h.extend_from_slice(nm);
    h
}

/// Central directory record of an entry whose local header starts at `off`.
fn central(nm: &[u8], crc: u32, size: u32, off: u32, time: u16, date: u16) -> Vec<u8> {
    let mut c = Vec::with_capacity(46 + nm.len());
    c.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    c.extend_from_slice(&20u16.to_le_bytes());
    c.extend_from_slice(&20u16.to_le_bytes());
    c.extend_from_slice(&0x0800u16.to_le_bytes());
    c.extend_from_slice(&0u16.to_le_bytes());
    c.extend_from_slice(&time.to_le_bytes());
    c.extend_from_slice(&date.to_le_bytes());
    c.extend_from_slice(&crc.to_le_bytes());
    c.extend_from_slice(&size.to_le_bytes());
    c.extend_from_slice(&size.to_le_bytes());
    c.extend_from_slice(&(nm.len() as u16).to_le_bytes());
    c.extend_from_slice(&[0u8; 12]); // extra, comment, disk, internal attributes (2 + 2 + 2 + 2 + 4 external)
    c.extend_from_slice(&off.to_le_bytes());
    c.extend_from_slice(nm);
    c
}

/// End of central directory record.
fn end_record(count: usize, cd_len: u32, cd_at: u32) -> Vec<u8> {
    let mut e = Vec::with_capacity(22);
    e.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    e.extend_from_slice(&[0u8; 4]);
    e.extend_from_slice(&(count as u16).to_le_bytes());
    e.extend_from_slice(&(count as u16).to_le_bytes());
    e.extend_from_slice(&cd_len.to_le_bytes());
    e.extend_from_slice(&cd_at.to_le_bytes());
    e.extend_from_slice(&[0u8; 2]);
    e
}

/// A plain ZIP cannot hold more entries, or more bytes, than this.
const MAX_FILES: usize = 65_535;
const MAX_BYTES: u64 = 0xFFFF_FFFF;

pub fn write(files: &[(String, Vec<u8>)], secs: u64) -> Option<Vec<u8>> {
    if files.len() > MAX_FILES {
        return None;
    }
    let (date, time) = dos_time(secs);
    let table = crc_table();
    let mut body: Vec<u8> = Vec::new();
    let mut central_dir: Vec<u8> = Vec::new();
    for (name, data) in files {
        let size = u32::try_from(data.len()).ok()?;
        let nm = name.as_bytes();
        u16::try_from(nm.len()).ok()?;
        let crc = crc32(&table, data);
        let off = u32::try_from(body.len()).ok()?;
        body.extend_from_slice(&local(nm, crc, size, time, date));
        body.extend_from_slice(data);
        central_dir.extend_from_slice(&central(nm, crc, size, off, time, date));
    }
    let cd_at = u32::try_from(body.len()).ok()?;
    let cd_len = u32::try_from(central_dir.len()).ok()?;
    if u64::from(cd_at) + u64::from(cd_len) + 22 >= MAX_BYTES {
        return None;
    }
    body.extend_from_slice(&central_dir);
    body.extend_from_slice(&end_record(files.len(), cd_len, cd_at));
    Some(body)
}

/// One entry already written by a `Writer`: where its data starts in the file.
#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub at: u64,
    pub size: u32,
}

/// A ZIP written entry by entry into a file, so the pictures need not be held in memory (review R2).
pub struct Writer {
    file: File,
    table: Table,
    central_dir: Vec<u8>,
    entries: Vec<Entry>,
    pos: u64,
    date: u16,
    time: u16,
}

impl Writer {
    /// `file` must be new and open for reading too (`read_back`).
    pub fn new(file: File, secs: u64) -> Self {
        let (date, time) = dos_time(secs);
        Self { file, table: crc_table(), central_dir: Vec::new(), entries: Vec::new(), pos: 0, date, time }
    }

    /// Adds an entry. `false` = a plain ZIP has no room for it (nothing was written).
    pub fn add(&mut self, name: &str, data: &[u8]) -> std::io::Result<bool> {
        let nm = name.as_bytes();
        let (Ok(size), Ok(nlen)) = (u32::try_from(data.len()), u16::try_from(nm.len())) else { return Ok(false) };
        let local_len = 30 + u64::from(nlen);
        let after = self.pos + local_len + u64::from(size);
        let directory = self.central_dir.len() as u64 + 46 + u64::from(nlen);
        if self.entries.len() >= MAX_FILES || after + directory + 22 >= MAX_BYTES {
            return Ok(false);
        }
        let crc = crc32(&self.table, data);
        // `read_back` moves the cursor: always write at the end of the entries
        self.file.seek(SeekFrom::Start(self.pos))?;
        self.file.write_all(&local(nm, crc, size, self.time, self.date))?;
        self.file.write_all(data)?;
        self.central_dir.extend_from_slice(&central(nm, crc, size, self.pos as u32, self.time, self.date));
        self.entries.push(Entry { name: name.to_owned(), at: self.pos + local_len, size });
        self.pos = after;
        Ok(true)
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The data of an entry written earlier.
    pub fn read_back(&mut self, e: &Entry) -> std::io::Result<Vec<u8>> {
        let mut data = vec![0u8; e.size as usize];
        self.file.seek(SeekFrom::Start(e.at))?;
        self.file.read_exact(&mut data)?;
        Ok(data)
    }

    /// Writes the directory and closes the file.
    pub fn finish(mut self) -> std::io::Result<()> {
        // `add` kept room for the directory, so the sizes fit
        let cd_len = self.central_dir.len() as u32;
        self.file.seek(SeekFrom::Start(self.pos))?;
        self.file.write_all(&self.central_dir)?;
        self.file.write_all(&end_record(self.entries.len(), cd_len, self.pos as u32))?;
        self.file.sync_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_known() {
        assert_eq!(crc32(&crc_table(), b"123456789"), 0xCBF4_3926);
        // a long input goes through the eight byte steps and the tail: same as one byte a step
        let data: Vec<u8> = (0..1003u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let t = crc_table();
        for len in [0, 1, 7, 8, 9, 15, 16, 17, 1003] {
            let mut r = 0xFFFF_FFFFu32;
            for &b in &data[..len] {
                r = t[0][((r ^ u32::from(b)) & 0xFF) as usize] ^ (r >> 8);
            }
            assert_eq!(crc32(&t, &data[..len]), r ^ 0xFFFF_FFFF, "len {len}");
        }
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
