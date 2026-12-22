//! Output writer of the PDF export (R8). Objects are built in a small `Chunk` buffer; when it passes `FLUSH_AT` the
//! bytes go to the writer (a temp file) and the buffer starts again, so the whole PDF is never in memory.
//! `pdf-writer` keeps object offsets private, so every object method here notes `base + chunk.len()` before it
//! delegates (the same value `Chunk::indirect` stores), and `finish` writes the xref table and trailer itself.

use std::io::{self, Write};

use pdf_writer::writers::{Catalog, DocumentInfo, IccProfile, ImageXObject, Page, Pages};
use pdf_writer::{Chunk, Obj, Ref, Stream};

/// Buffer size at which the written objects go to the file (1 GiB: 32 GB RAM, small exports touch the disk once).
const FLUSH_AT: usize = 1 << 30;

/// A writer that only counts bytes (size estimate).
pub struct Count(pub u64);

impl Write for Count {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Sink<'w> {
    chunk: Chunk,
    w: &'w mut dyn Write,
    /// Bytes already given to `w`.
    base: u64,
    /// (object number, byte offset) of every object started.
    offs: Vec<(i32, u64)>,
    catalog: Option<Ref>,
    info: Option<Ref>,
    err: Option<io::Error>,
}

impl<'w> Sink<'w> {
    pub fn new(w: &'w mut dyn Write) -> Self {
        let header: &[u8] = b"%PDF-1.7\n%\x80\x80\x80\x80\n\n";
        let err = w.write_all(header).err();
        Self { chunk: Chunk::with_capacity(1 << 20), w, base: header.len() as u64, offs: Vec::new(), catalog: None, info: None, err }
    }

    fn mark(&mut self, id: Ref) {
        self.offs.push((id.get(), self.base + self.chunk.len() as u64));
    }

    /// Call between objects: writes the buffer out when it is big. `Err` when the file could not be written.
    pub fn ok(&mut self) -> Result<(), String> {
        if self.err.is_none() && self.chunk.len() >= FLUSH_AT {
            self.flush();
        }
        match &self.err {
            Some(e) => Err(format!("Could not write the file: {e}")),
            None => Ok(()),
        }
    }

    fn flush(&mut self) {
        if self.err.is_some() {
            return;
        }
        if let Err(e) = self.w.write_all(self.chunk.as_bytes()) {
            self.err = Some(e);
            return;
        }
        self.base += self.chunk.len() as u64;
        self.chunk = Chunk::with_capacity(1 << 20);
    }

    pub fn indirect(&mut self, id: Ref) -> Obj<'_> {
        self.mark(id);
        self.chunk.indirect(id)
    }

    pub fn stream<'a>(&'a mut self, id: Ref, data: &'a [u8]) -> Stream<'a> {
        self.mark(id);
        self.chunk.stream(id, data)
    }

    pub fn image_xobject<'a>(&'a mut self, id: Ref, samples: &'a [u8]) -> ImageXObject<'a> {
        self.mark(id);
        self.chunk.image_xobject(id, samples)
    }

    pub fn icc_profile<'a>(&'a mut self, id: Ref, data: &'a [u8]) -> IccProfile<'a> {
        self.mark(id);
        self.chunk.icc_profile(id, data)
    }

    pub fn page(&mut self, id: Ref) -> Page<'_> {
        self.mark(id);
        self.chunk.page(id)
    }

    pub fn pages(&mut self, id: Ref) -> Pages<'_> {
        self.mark(id);
        self.chunk.pages(id)
    }

    /// Also the `Root` of the trailer.
    pub fn catalog(&mut self, id: Ref) -> Catalog<'_> {
        self.catalog = Some(id);
        self.mark(id);
        self.chunk.indirect(id).start()
    }

    /// Also the `Info` of the trailer.
    pub fn document_info(&mut self, id: Ref) -> DocumentInfo<'_> {
        self.info = Some(id);
        self.mark(id);
        self.chunk.indirect(id).start()
    }

    /// Writes the rest, the xref table and the trailer. Returns the size of the file.
    pub fn finish(mut self) -> Result<u64, String> {
        self.flush();
        if let Some(e) = &self.err {
            return Err(format!("Could not write the file: {e}"));
        }
        let mut offs = std::mem::take(&mut self.offs);
        offs.sort_unstable();
        if offs.windows(2).any(|p| p[0].0 == p[1].0) {
            return Err("A page could not be copied (internal error). Nothing was saved.".to_owned());
        }
        let size = offs.last().map_or(1, |o| o.0 + 1);
        let mut x: Vec<u8> = Vec::with_capacity(offs.len() * 20 + 256);
        let xref_at = self.base;
        x.extend_from_slice(format!("xref\n0 {size}\n").as_bytes());
        // free entries form a chain: 0 -> first free -> ... -> 0
        let mut used = offs.iter().peekable();
        let free: Vec<i32> = (0..size).filter(|n| *n == 0 || used.next_if(|o| o.0 == *n).is_none()).collect();
        let mut at = (0, 0);
        let mut next_free = 0;
        let mut used = offs.iter();
        for n in 0..size {
            if free.get(next_free) == Some(&n) {
                next_free += 1;
                let to = free.get(next_free).copied().unwrap_or(0);
                let gen = if n == 0 { 65535 } else { 0 };
                x.extend_from_slice(format!("{to:010} {gen:05} f \n").as_bytes());
            } else {
                at = *used.next().unwrap_or(&at);
                x.extend_from_slice(format!("{:010} 00000 n \n", at.1).as_bytes());
            }
        }
        x.extend_from_slice(format!("trailer\n<<\n/Size {size}\n").as_bytes());
        if let Some(r) = self.catalog {
            x.extend_from_slice(format!("/Root {} 0 R\n", r.get()).as_bytes());
        }
        if let Some(r) = self.info {
            x.extend_from_slice(format!("/Info {} 0 R\n", r.get()).as_bytes());
        }
        x.extend_from_slice(format!(">>\nstartxref\n{xref_at}\n%%EOF").as_bytes());
        self.w.write_all(&x).map_err(|e| format!("Could not write the file: {e}"))?;
        Ok(xref_at + x.len() as u64)
    }
}
