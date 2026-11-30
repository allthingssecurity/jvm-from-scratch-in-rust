//! Reading the JDK's `lib/modules`, a jimage file (JEP 220).
//!
//! The format is described in the JDK's own sources, imageFile.hpp and
//! jdk.internal.jimage: a 28-byte header, an index (a perfect hash table
//! from resource names to locations, the locations' attributes, and a
//! string table), then the resources one after another. Numbers are in
//! the byte order of the machine that built the image.
//!
//! Like the classfile crate, this one never panics and never reads out of
//! bounds, whatever the file holds: every problem is an `Error` with the
//! offset where it was found. There is no `unsafe` here: the index is
//! read once into memory, and each resource is read with `pread` when it
//! is asked for.
#![forbid(unsafe_code)]

mod error;
#[cfg(test)]
mod tests;

pub use error::{Error, Reason, Result};

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

/// The first four bytes of an image (imageFile.hpp: IMAGE_MAGIC).
pub const MAGIC: u32 = 0xCAFE_DADA;
/// The multiplier of the hash, and its default seed (imageFile.hpp).
pub const HASH_MULTIPLIER: u32 = 0x0100_0193;
/// Seven u4 fields.
pub const HEADER_SIZE: u64 = 28;
/// The magic of a compressed resource's own header
/// (imageDecompressor.hpp: ResourceHeader).
const COMPRESSED_MAGIC: u32 = 0xCAFE_FAFA;

/// The header (ImageHeader.java).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// The byte order the image was written in.
    pub big_endian: bool,
    pub major: u16,
    pub minor: u16,
    pub flags: u32,
    pub resource_count: u32,
    /// Entries in the redirect table and in the offsets table.
    pub table_length: u32,
    /// Bytes of location attributes, and of strings.
    pub locations_size: u32,
    pub strings_size: u32,
}

impl Header {
    fn redirects_at(&self) -> u64 {
        HEADER_SIZE
    }
    fn offsets_at(&self) -> u64 {
        self.redirects_at() + 4 * u64::from(self.table_length)
    }
    fn locations_at(&self) -> u64 {
        self.offsets_at() + 4 * u64::from(self.table_length)
    }
    fn strings_at(&self) -> u64 {
        self.locations_at() + u64::from(self.locations_size)
    }
    /// Header and index: where the resources start.
    pub fn index_size(&self) -> u64 {
        self.strings_at() + u64::from(self.strings_size)
    }
}

/// Where a resource is (ImageLocation's attributes): string table offsets
/// of the four parts of its name, `/module/parent/base.extension`, and
/// its place and sizes in the resources section.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Location {
    pub module: u64,
    pub parent: u64,
    pub base: u64,
    pub extension: u64,
    /// From the end of the index.
    pub offset: u64,
    /// 0 for a resource stored as it is.
    pub compressed: u64,
    pub uncompressed: u64,
}

enum Source {
    File(File),
    Bytes(Vec<u8>),
}

/// An open image: its header and index in memory, its file kept open.
pub struct Image {
    source: Source,
    len: u64,
    pub header: Header,
    /// The first `index_size` bytes of the file, header included, so that
    /// a position in it is also a file offset.
    index: Vec<u8>,
}

/// ImageStringsReader.hashCode: an FNV-1 style hash over the modified
/// UTF-8 bytes of `name` (U+0000 as C0 80), masked to 31 bits. Java does
/// it with int arithmetic, which wraps.
pub fn hash(name: &str, seed: u32) -> u32 {
    let mut h = seed;
    let mut step = |b: u32| h = h.wrapping_mul(HASH_MULTIPLIER) ^ b;
    for u in name.encode_utf16().map(u32::from) {
        match u {
            0 => {
                step(0xc0);
                step(0x80);
            }
            0x01..=0x7f => step(u),
            0x80..=0x7ff => {
                step(0xc0 | (u >> 6));
                step(0x80 | (u & 0x3f));
            }
            _ => {
                step(0xe0 | (u >> 12));
                step(0x80 | ((u >> 6) & 0x3f));
                step(0x80 | (u & 0x3f));
            }
        }
    }
    h & 0x7fff_ffff
}

impl Image {
    /// Opens an image file and reads its header and index.
    pub fn open(path: &Path) -> Result<Image> {
        let io = |e: std::io::Error| Error::new(0, Reason::Io(e.to_string()));
        let file = File::open(path).map_err(io)?;
        let len = file.metadata().map_err(io)?.len();
        Image::new(Source::File(file), len)
    }

    /// An image held in memory (for tests and fuzzing).
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Image> {
        let len = bytes.len() as u64;
        Image::new(Source::Bytes(bytes), len)
    }

    fn new(source: Source, len: u64) -> Result<Image> {
        let mut image = Image {
            source,
            len,
            header: Header {
                big_endian: false,
                major: 0,
                minor: 0,
                flags: 0,
                resource_count: 0,
                table_length: 0,
                locations_size: 0,
                strings_size: 0,
            },
            index: Vec::new(),
        };
        let head = image.read(0, HEADER_SIZE)?;
        let word = |i: usize, big: bool| {
            let b = [head[i], head[i + 1], head[i + 2], head[i + 3]];
            if big {
                u32::from_be_bytes(b)
            } else {
                u32::from_le_bytes(b)
            }
        };
        // imageFile.hpp: the image is in the byte order of the machine that
        // wrote it; the magic says which.
        let big = match word(0, false) {
            MAGIC => false,
            m if m.swap_bytes() == MAGIC => true,
            m => return Err(Error::new(0, Reason::BadMagic(m))),
        };
        let version = word(4, big);
        let h = Header {
            big_endian: big,
            major: (version >> 16) as u16,
            minor: version as u16,
            flags: word(8, big),
            resource_count: word(12, big),
            table_length: word(16, big),
            locations_size: word(20, big),
            strings_size: word(24, big),
        };
        if (h.major, h.minor) != (1, 0) {
            let r = Reason::UnsupportedVersion {
                major: h.major,
                minor: h.minor,
            };
            return Err(Error::new(4, r));
        }
        if h.table_length == 0 {
            let r = Reason::BadHeader("table length 0");
            return Err(Error::new(16, r));
        }
        image.header = h;
        image.index = image.read(0, h.index_size())?;
        Ok(image)
    }

    /// `n` bytes of the file from `at`, all of them or an error.
    fn read(&self, at: u64, n: u64) -> Result<Vec<u8>> {
        let left = self.len.saturating_sub(at);
        // An empty resource past the end of the file is an error too.
        if n > left || at > self.len {
            let r = Reason::Truncated { wanted: n, left };
            return Err(Error::new(at, r));
        }
        // n <= len - at, so the buffer is no larger than the file.
        let mut buf = vec![0; n as usize];
        match &self.source {
            Source::File(f) => f
                .read_exact_at(&mut buf, at)
                .map_err(|e| Error::new(at, Reason::Io(e.to_string())))?,
            Source::Bytes(b) => {
                let s = (at as usize)..(at + n) as usize;
                buf.copy_from_slice(&b[s]);
            }
        }
        Ok(buf)
    }

    /// The u4 at file offset `at` inside the index; 0 outside it (callers
    /// ask only for entries of the two tables, which `new` read in full).
    fn u4(&self, at: u64) -> u32 {
        let i = at as usize;
        let Some(&[a, b, c, d]) = self.index.get(i..i.saturating_add(4)) else {
            return 0;
        };
        let b = [a, b, c, d];
        if self.header.big_endian {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        }
    }

    fn redirect(&self, i: u32) -> i32 {
        self.u4(self.header.redirects_at() + 4 * u64::from(i)) as i32
    }

    /// The offset of entry `i`'s attributes in the location data; 0 means
    /// the entry is empty (imageFile.hpp), and so does an `i` past the end
    /// of the table.
    pub fn attribute_offset(&self, i: u32) -> u32 {
        if i >= self.header.table_length {
            return 0;
        }
        self.u4(self.header.offsets_at() + 4 * u64::from(i))
    }

    /// Decodes the attribute stream at `offset` in the location data: a
    /// header byte (kind in the upper 5 bits, length - 1 in the lower 3),
    /// then the value, most significant byte first; kind 0 ends it.
    pub fn location(&self, offset: u32) -> Result<Location> {
        let h = &self.header;
        let end = h.strings_at();
        let mut at = h.locations_at() + u64::from(offset);
        let mut l = Location::default();
        loop {
            let Some(&b) = self.index.get(at as usize).filter(|_| at < end)
            else {
                return Err(Error::new(at, Reason::BadAttribute(0)));
            };
            let (kind, n) = (b >> 3, u64::from(b & 7) + 1);
            if kind == 0 {
                return Ok(l);
            }
            if kind > 7 || at + 1 + n > end {
                return Err(Error::new(at, Reason::BadAttribute(b)));
            }
            let bytes = &self.index[(at + 1) as usize..(at + 1 + n) as usize];
            let v = bytes.iter().fold(0u64, |v, &x| v << 8 | u64::from(x));
            match kind {
                1 => l.module = v,
                2 => l.parent = v,
                3 => l.base = v,
                4 => l.extension = v,
                5 => l.offset = v,
                6 => l.compressed = v,
                _ => l.uncompressed = v,
            }
            at += 1 + n;
        }
    }

    /// The zero-terminated string at `offset` in the string table.
    pub fn string(&self, offset: u64) -> Result<&str> {
        let h = &self.header;
        let at = h.strings_at().saturating_add(offset);
        let bad = Error::new(at, Reason::BadString);
        if offset >= u64::from(h.strings_size) {
            return Err(bad);
        }
        let s = &self.index[at as usize..h.index_size() as usize];
        let n = s.iter().position(|&b| b == 0).ok_or(bad.clone())?;
        std::str::from_utf8(&s[..n]).map_err(|_| bad)
    }

    /// `/module/parent/base.extension`, each part only if it is there
    /// (ImageLocation.getFullName).
    pub fn name(&self, l: &Location) -> Result<String> {
        let mut s = String::new();
        if l.module != 0 {
            s += &format!("/{}/", self.string(l.module)?);
        }
        if l.parent != 0 {
            s += &format!("{}/", self.string(l.parent)?);
        }
        s += self.string(l.base)?;
        if l.extension != 0 {
            s += &format!(".{}", self.string(l.extension)?);
        }
        Ok(s)
    }

    /// Looks a resource up by its full name, `/java.base/java/lang/
    /// Object.class`: the redirect entry at hash(name) says either where
    /// the location is (negative: -1 - entry) or which seed to hash the
    /// name with again (positive); then the location's own name must match.
    pub fn find(&self, name: &str) -> Result<Option<Location>> {
        let n = self.header.table_length;
        let r = self.redirect(hash(name, HASH_MULTIPLIER) % n);
        let i = match r {
            0 => return Ok(None),
            r if r < 0 => (-1 - i64::from(r)) as u64,
            r => u64::from(hash(name, r as u32) % n),
        };
        if i >= u64::from(n) {
            let at = self.header.redirects_at();
            return Err(Error::new(at, Reason::BadRedirect(r)));
        }
        let offset = self.attribute_offset(i as u32);
        if offset == 0 {
            return Ok(None);
        }
        let l = self.location(offset)?;
        Ok((self.name(&l)? == name).then_some(l))
    }

    /// Every resource, in the order of the offsets table.
    pub fn entries(&self) -> Result<Vec<(String, Location)>> {
        let mut v = Vec::new();
        for i in 0..self.header.table_length {
            let offset = self.attribute_offset(i);
            if offset != 0 {
                let l = self.location(offset)?;
                v.push((self.name(&l)?, l));
            }
        }
        Ok(v)
    }

    /// The bytes of a resource.
    pub fn resource(&self, l: &Location) -> Result<Vec<u8>> {
        let at = self.header.index_size().saturating_add(l.offset);
        if l.compressed == 0 {
            return self.read(at, l.uncompressed);
        }
        // A compressed resource starts with a 29-byte header: magic, two
        // u8 sizes, then the string offset of the decompressor's name.
        let head = self.read(at, 29)?;
        let word = |i: usize| {
            let b = [head[i], head[i + 1], head[i + 2], head[i + 3]];
            if self.header.big_endian {
                u32::from_be_bytes(b)
            } else {
                u32::from_le_bytes(b)
            }
        };
        if word(0) != COMPRESSED_MAGIC {
            return Err(Error::new(at, Reason::BadMagic(word(0))));
        }
        let d = self.string(u64::from(word(20)))?.to_string();
        Err(Error::new(at, Reason::Compressed(d)))
    }
}
