//! A zip file (PKWARE's APPNOTE.TXT, section 4.3): entries one after
//! another, each a local header and its data, then a central directory
//! that lists them all, then an "end of central directory" record. A
//! reader starts at the end: it finds that record, reads the directory,
//! and goes to an entry's local header only to read the entry. This is
//! what the JDK's ZipFile.Source does in Java (ZipFile.java,
//! `findEND` and `initCEN`); zip64 records are read when the 32-bit
//! fields say 0xFFFFFFFF. A jar on disk stays on disk: the reader keeps
//! the directory and reads an entry's bytes when it is asked for, with
//! pread, as ZipFile does through RandomAccessFile.
use crate::Error;
use std::collections::HashMap;
use std::os::unix::fs::FileExt;

const END: u32 = 0x0605_4b50;
const END64: u32 = 0x0606_4b50;
const LOCATOR64: u32 = 0x0706_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;
/// The end record is 22 bytes plus a comment of at most 65535.
const END_SIZE: usize = 22;

/// One entry of the central directory (APPNOTE 4.3.12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub flags: u16,
    /// 0 stored, 8 deflated (APPNOTE 4.4.5).
    pub method: u16,
    pub crc: u32,
    pub compressed: u64,
    pub size: u64,
    /// Where the entry's local header is.
    pub offset: u64,
}

/// A zip file's directory, and where its bytes are.
pub struct Archive {
    source: Source,
    entries: Vec<Entry>,
    by_name: HashMap<String, usize>,
}

enum Source {
    /// The whole file in memory (tests, fuzzing).
    Memory(Vec<u8>),
    /// A file on disk, and its length (chapter 20: the first version
    /// read every jar whole, 20 MB for Spring's 30 jars).
    File(std::fs::File, u64),
}

/// Little-endian numbers at a file offset, checked, in a buffer that
/// holds the file's bytes from offset `.1` on.
struct At<'a>(&'a [u8], u64);

impl At<'_> {
    fn bytes(&self, at: u64, n: usize, what: &str) -> Result<&[u8], Error> {
        at.checked_sub(self.1)
            .and_then(|a| usize::try_from(a).ok())
            .and_then(|a| self.0.get(a..a.checked_add(n)?))
            .ok_or_else(|| Error::at(at, format!("truncated {what}")))
    }
    fn u16(&self, at: u64, what: &str) -> Result<u16, Error> {
        let b = self.bytes(at, 2, what)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&self, at: u64, what: &str) -> Result<u32, Error> {
        let b = self.bytes(at, 4, what)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&self, at: u64, what: &str) -> Result<u64, Error> {
        let b = self.bytes(at, 8, what)?;
        let mut w = [0u8; 8];
        w.copy_from_slice(b);
        Ok(u64::from_le_bytes(w))
    }
}

impl Archive {
    /// Reads the directory of the zip file in `data`.
    pub fn new(data: Vec<u8>) -> Result<Archive, Error> {
        let (entries, by_name) = directory(&At(&data, 0))?;
        Ok(Archive {
            source: Source::Memory(data),
            entries,
            by_name,
        })
    }

    /// Reads a zip file's directory from disk: the end record is in the
    /// last 64 KB and 22 bytes, and the directory ends where it starts.
    pub fn open(path: &std::path::Path) -> Result<Archive, Error> {
        let io = |e: std::io::Error| {
            Error::at(0, format!("{}: {e}", path.display()))
        };
        let file = std::fs::File::open(path).map_err(io)?;
        let len = file.metadata().map_err(io)?.len();
        let from = len.saturating_sub((END_SIZE + 0xffff) as u64);
        let tail = read_at(&file, from, len - from)?;
        let (_, _, _, start) = end_record(&At(&tail, from))?;
        let (entries, by_name) = if start >= from {
            directory(&At(&tail, from))?
        } else {
            directory(&At(&read_at(&file, start, len - start)?, start))?
        };
        Ok(Archive {
            source: Source::File(file, len),
            entries,
            by_name,
        })
    }

    /// How many of the file's bytes it keeps in memory.
    pub fn held_bytes(&self) -> usize {
        match &self.source {
            Source::Memory(d) => d.len(),
            Source::File(..) => 0,
        }
    }

    /// `n` bytes at offset `at` of the file.
    fn bytes(&self, at: u64, n: usize, what: &str) -> Result<Vec<u8>, Error> {
        match &self.source {
            Source::Memory(d) => Ok(At(d, 0).bytes(at, n, what)?.to_vec()),
            Source::File(f, len) => {
                let end = at.checked_add(n as u64);
                if end.is_none_or(|e| e > *len) {
                    return Err(Error::at(at, format!("truncated {what}")));
                }
                read_at(f, at, n as u64)
            }
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.by_name.get(name).and_then(|&i| self.entries.get(i))
    }

    /// The bytes of an entry, inflated if it is deflated, and checked
    /// against its size and CRC-32.
    pub fn read(&self, e: &Entry) -> Result<Vec<u8>, Error> {
        let header = self.bytes(e.offset, 30, "local header")?;
        let at = At(&header, e.offset);
        if at.u32(e.offset, "local header")? != LOCAL {
            return Err(Error::at(e.offset, "bad local header signature"));
        }
        if e.flags & 1 != 0 {
            return Err(Error::at(e.offset, "encrypted entry"));
        }
        let n = at.u16(e.offset + 26, "local header")?;
        let x = at.u16(e.offset + 28, "local header")?;
        let start = e.offset + 30 + u64::from(n) + u64::from(x);
        let len = usize::try_from(e.compressed)
            .map_err(|_| Error::at(e.offset, "entry too large"))?;
        let raw = self.bytes(start, len, "entry data")?;
        let size = usize::try_from(e.size)
            .map_err(|_| Error::at(e.offset, "entry too large"))?;
        let out = match e.method {
            0 if e.compressed == e.size => raw,
            0 => {
                let w = "stored entry with two different sizes";
                return Err(Error::at(e.offset, w));
            }
            8 => crate::inflate_raw(&raw, size)
                .map_err(|x| Error::at(start + x.offset, x.what))?,
            m => {
                let w = format!("unsupported compression method {m}");
                return Err(Error::at(e.offset, w));
            }
        };
        if out.len() != size {
            return Err(Error::at(e.offset, "entry shorter than its size"));
        }
        if crate::crc32(&out) != e.crc {
            return Err(Error::at(e.offset, "CRC-32 does not match"));
        }
        Ok(out)
    }
}

type Directory = (Vec<Entry>, HashMap<String, usize>);

/// `len` bytes of a file at offset `at`.
fn read_at(f: &std::fs::File, at: u64, len: u64) -> Result<Vec<u8>, Error> {
    let n = usize::try_from(len).map_err(|_| Error::at(at, "too large"))?;
    let mut buf = vec![0; n];
    f.read_exact_at(&mut buf, at)
        .map_err(|e| Error::at(at, e.to_string()))?;
    Ok(buf)
}

/// The end record's offset, and the directory's entry count, size and
/// offset, from the zip64 end record when the 32-bit fields overflow.
/// `at` holds the file's bytes up to its end.
fn end_record(at: &At) -> Result<(u64, u64, u64, u64), Error> {
    let end = find_end(at)?;
    let mut count = u64::from(at.u16(end + 10, "end record")?);
    let mut size = u64::from(at.u32(end + 12, "end record")?);
    let mut start = u64::from(at.u32(end + 16, "end record")?);
    if count == 0xffff || size == 0xffff_ffff || start == 0xffff_ffff {
        // APPNOTE 4.3.15 and 4.3.14: the zip64 locator just before the
        // end record points to the zip64 end record.
        let loc = end.checked_sub(20).filter(|&l| {
            at.u32(l, "zip64 locator").is_ok_and(|s| s == LOCATOR64)
        });
        if let Some(loc) = loc {
            let e64 = at.u64(loc + 8, "zip64 locator")?;
            if at.u32(e64, "zip64 end record")? != END64 {
                return Err(Error::at(e64, "bad zip64 end record signature"));
            }
            count = at.u64(e64 + 32, "zip64 end record")?;
            size = at.u64(e64 + 40, "zip64 end record")?;
            start = at.u64(e64 + 48, "zip64 end record")?;
        }
    }
    Ok((end, count, size, start))
}

fn directory(at: &At) -> Result<Directory, Error> {
    let (end, count, size, start) = end_record(at)?;
    if start.checked_add(size).is_none_or(|e| e > end) {
        return Err(Error::at(end, "central directory outside the file"));
    }
    // Each entry takes at least 46 bytes: a count larger than that
    // allows is a lie, and must not size an allocation.
    let mut entries = Vec::with_capacity(count.min(size / 46) as usize);
    let mut by_name = HashMap::new();
    let mut p = start;
    for _ in 0..count {
        if at.u32(p, "central directory")? != CENTRAL {
            return Err(Error::at(p, "bad central directory signature"));
        }
        let what = "central directory";
        let flags = at.u16(p + 8, what)?;
        let method = at.u16(p + 10, what)?;
        let crc = at.u32(p + 16, what)?;
        let mut compressed = u64::from(at.u32(p + 20, what)?);
        let mut size = u64::from(at.u32(p + 24, what)?);
        let n = u64::from(at.u16(p + 28, what)?);
        let x = u64::from(at.u16(p + 30, what)?);
        let c = u64::from(at.u16(p + 32, what)?);
        let mut offset = u64::from(at.u32(p + 42, what)?);
        let name_bytes = at.bytes(p + 46, n as usize, "entry name")?;
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        // The zip64 extra field (APPNOTE 4.5.3) holds the sizes and the
        // offset that did not fit, in this order, and only those.
        let extra = at.bytes(p + 46 + n, x as usize, "extra field")?;
        let mut q = 0usize;
        while let Some(h) = extra.get(q..q + 4) {
            let id = u16::from_le_bytes([h[0], h[1]]);
            let len = usize::from(u16::from_le_bytes([h[2], h[3]]));
            let body = extra.get(q + 4..q + 4 + len).unwrap_or(&[]);
            if id == 1 {
                let mut vals = body.chunks_exact(8).map(|b| {
                    let mut w = [0u8; 8];
                    w.copy_from_slice(b);
                    u64::from_le_bytes(w)
                });
                for f in [&mut size, &mut compressed, &mut offset] {
                    if *f == 0xffff_ffff {
                        match vals.next() {
                            Some(v) => *f = v,
                            None => {
                                let w = "zip64 extra field too short";
                                return Err(Error::at(p, w));
                            }
                        }
                    }
                }
            }
            q += 4 + len;
        }
        by_name.entry(name.clone()).or_insert(entries.len());
        entries.push(Entry {
            name,
            flags,
            method,
            crc,
            compressed,
            size,
            offset,
        });
        p += 46 + n + x + c;
    }
    Ok((entries, by_name))
}

/// The end of central directory record: searched for from the end,
/// because a comment of any length up to 65535 bytes may follow it.
fn find_end(at: &At) -> Result<u64, Error> {
    let len = at.1 + at.0.len() as u64;
    if len < END_SIZE as u64 {
        return Err(Error::at(0, "too short for a zip file"));
    }
    let lowest = len.saturating_sub((END_SIZE + 0xffff) as u64).max(at.1);
    for p in (lowest..=len - END_SIZE as u64).rev() {
        if at.u32(p, "end record")? != END {
            continue;
        }
        // The comment must reach exactly to the end of the file.
        let c = u64::from(at.u16(p + 20, "end record")?);
        if p + END_SIZE as u64 + c == len {
            return Ok(p);
        }
    }
    Err(Error::at(len, "no end of central directory record"))
}
