//! CRC-32 (the zip and gzip checksum, ISO 3309 with the reflected
//! polynomial 0xEDB88320) and Adler-32 (zlib's, RFC 1950 section 8.2),
//! as java.util.zip.CRC32 and Adler32 compute them.

/// CRC-32, one table of 256 entries per byte position: "slicing by 8"
/// reads eight bytes per step (Intel's slicing-by-8, which zlib's
/// crc32.c uses in its braided form).
#[derive(Debug, Clone, Copy, Default)]
pub struct Crc32(u32);

const POLY: u32 = 0xEDB8_8320;

const fn tables() -> [[u32; 256]; 8] {
    let mut t = [[0u32; 256]; 8];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { POLY ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[0][n] = c;
        n += 1;
    }
    let mut n = 0;
    while n < 256 {
        let mut k = 1;
        while k < 8 {
            let prev = t[k - 1][n];
            t[k][n] = (prev >> 8) ^ t[0][(prev & 0xff) as usize];
            k += 1;
        }
        n += 1;
    }
    t
}

static TABLES: [[u32; 256]; 8] = tables();

impl Crc32 {
    /// Continues from a value Java holds (CRC32.crc), as the natives do.
    pub fn from(value: u32) -> Crc32 {
        Crc32(value)
    }

    pub fn value(self) -> u32 {
        self.0
    }

    pub fn update(&mut self, data: &[u8]) {
        let t = &TABLES;
        let mut c = !self.0;
        let mut chunks = data.chunks_exact(8);
        for b in &mut chunks {
            let lo = c ^ u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            c = t[7][(lo & 0xff) as usize]
                ^ t[6][((lo >> 8) & 0xff) as usize]
                ^ t[5][((lo >> 16) & 0xff) as usize]
                ^ t[4][(lo >> 24) as usize]
                ^ t[3][b[4] as usize]
                ^ t[2][b[5] as usize]
                ^ t[1][b[6] as usize]
                ^ t[0][b[7] as usize];
        }
        for &b in chunks.remainder() {
            c = t[0][((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8);
        }
        self.0 = !c;
    }
}

/// The CRC-32 of `data`.
pub fn crc32(data: &[u8]) -> u32 {
    let mut c = Crc32::default();
    c.update(data);
    c.value()
}

/// Adler-32: two sums modulo 65521, the largest prime below 2^16.
#[derive(Debug, Clone, Copy)]
pub struct Adler32(u32);

const BASE: u32 = 65521;
/// The most bytes the sums can take before they must be reduced without
/// overflowing a u32 (zlib's NMAX).
const NMAX: usize = 5552;

impl Default for Adler32 {
    fn default() -> Adler32 {
        Adler32(1)
    }
}

impl Adler32 {
    pub fn from(value: u32) -> Adler32 {
        Adler32(value)
    }

    pub fn value(self) -> u32 {
        self.0
    }

    pub fn update(&mut self, data: &[u8]) {
        let (mut a, mut b) = (self.0 & 0xffff, self.0 >> 16);
        for chunk in data.chunks(NMAX) {
            for &x in chunk {
                a += u32::from(x);
                b += a;
            }
            a %= BASE;
            b %= BASE;
        }
        self.0 = (b << 16) | a;
    }
}

/// The Adler-32 of `data`.
pub fn adler32(data: &[u8]) -> u32 {
    let mut a = Adler32::default();
    a.update(data);
    a.value()
}
