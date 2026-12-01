//! Inflate: RFC 1951's deflate format, decoded as java.util.zip.Inflater
//! needs it, a piece at a time.
//!
//! Inflater hands the native some input and an output array, and wants
//! to know how much of each was used, whether the stream has ended, and
//! (for ZipInputStream and GZIPInputStream) exactly where it ended, so
//! that the bytes after it can be given back. zlib does this with a state
//! machine that can stop in the middle of any code. cortado stops only
//! between units: a block header (with its Huffman tables), a literal, a
//! length and distance pair, a piece of a stored block, a header or a
//! trailer. A unit that is not all there yet is decoded again, from the
//! start, when more input comes; the bytes it began in are kept in
//! `pending` meanwhile, and count as used, as zlib's do.
//!
//! The messages are zlib's (inflate.c, inftrees.c), because Java prints
//! them: DataFormatException's message is zlib's `strm->msg`.
use crate::Error;
use crate::checksum::Adler32;

/// Back references reach at most 32 KB (RFC 1951 section 2).
const WINDOW: usize = 32 * 1024;

/// Lengths 257..285 and distances 0..29 (RFC 1951 section 3.2.5).
#[rustfmt::skip]
const LBASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51,
    59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
];
#[rustfmt::skip]
const LEXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4,
    4, 5, 5, 5, 5, 0,
];
#[rustfmt::skip]
const DBASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385,
    513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385,
    24577,
];
#[rustfmt::skip]
const DEXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10,
    10, 11, 11, 12, 12, 13, 13,
];
/// The order in which a dynamic block lists its code length code lengths
/// (RFC 1951 section 3.2.7).
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Codes up to this many bits are found with one table lookup; longer
/// ones (rare) bit by bit.
const FAST: u32 = 9;

/// A canonical Huffman code (RFC 1951 section 3.2.2), as puff.c keeps
/// one: how many codes have each length, and the symbols in code order;
/// plus a table for the short codes.
struct Huffman {
    count: [u16; 16],
    symbol: Vec<u16>,
    /// Indexed by the next FAST bits of input: symbol << 4 | length, or
    /// 0 when the code is longer than FAST bits.
    fast: Vec<u16>,
}

enum Built {
    Ok(Huffman),
    /// Over-subscribed, or incomplete where that is not allowed.
    Bad,
}

impl Huffman {
    /// The code for these code lengths. `incomplete_ok` is zlib's rule
    /// for the literal/length and distance codes: an incomplete code is
    /// allowed only when it is a single code of one bit (inftrees.c).
    fn build(lengths: &[u8], incomplete_ok: bool) -> Built {
        let mut count = [0u16; 16];
        for &l in lengths {
            match count.get_mut(usize::from(l)) {
                Some(c) => *c += 1,
                None => return Built::Bad,
            }
        }
        count[0] = 0;
        let max = (1..16).rev().find(|&l| count[l] != 0).unwrap_or(0);
        let mut left: i32 = 1;
        for &c in &count[1..] {
            left = (left << 1) - i32::from(c);
            if left < 0 {
                return Built::Bad;
            }
        }
        if left > 0 && max != 0 && !(incomplete_ok && max == 1) {
            return Built::Bad;
        }
        let mut offs = [0u16; 16];
        for l in 1..15 {
            offs[l + 1] = offs[l] + count[l];
        }
        let mut symbol = vec![0u16; lengths.len()];
        for (s, &l) in lengths.iter().enumerate() {
            if l != 0 {
                let o = &mut offs[usize::from(l)];
                if let Some(slot) = symbol.get_mut(usize::from(*o)) {
                    *slot = s as u16;
                }
                *o += 1;
            }
        }
        let mut fast = vec![0u16; 1 << FAST];
        // Canonical codes, shortest first; the table is indexed by the
        // bits as they arrive, so by each code reversed.
        let mut code: u32 = 0;
        let mut index = 0usize;
        for len in 1..=15u32 {
            let n = count[len as usize];
            for _ in 0..n {
                let s = symbol.get(index).copied().unwrap_or(0);
                if len <= FAST {
                    let rev = code.reverse_bits() >> (32 - len);
                    let mut i = rev as usize;
                    while i < fast.len() {
                        fast[i] = (s << 4) | len as u16;
                        i += 1 << len;
                    }
                }
                code += 1;
                index += 1;
            }
            code <<= 1;
        }
        Built::Ok(Huffman {
            count,
            symbol,
            fast,
        })
    }
}

/// Where the decoder is. Each state is the start of a unit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// zlib's two-byte header (RFC 1950 section 2.2).
    Header,
    /// The header asked for a preset dictionary: waiting for it.
    Dict,
    /// A block header (RFC 1951 section 3.2.3).
    Block,
    /// Inside a stored block: this many bytes still to copy.
    Stored(u32),
    /// Inside a compressed block, between codes.
    Codes,
    /// zlib's Adler-32 trailer.
    Trailer,
    Done,
}

/// The state java.util.zip.Inflater keeps behind its `long` address.
pub struct Inflater {
    wrap: bool,
    mode: Mode,
    last: bool,
    lit: Option<Huffman>,
    dist: Option<Huffman>,
    /// Input taken but not yet decoded, and how many bits of its first
    /// byte were used already.
    pending: Vec<u8>,
    bit: u32,
    /// The last 32 KB of output (or of the preset dictionary); it may
    /// grow to twice that before the old half is dropped.
    window: Vec<u8>,
    /// A back reference not yet fully written: distance, bytes left.
    copy: (usize, usize),
    adler: Adler32,
    dict_id: u32,
    /// The error the stream already failed with: zlib's BAD state.
    failed: Option<Error>,
    /// Bytes of input used before the current call, for error offsets.
    total_in: u64,
}

/// What one call did, in Inflater's terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub read: usize,
    pub written: usize,
    pub finished: bool,
    pub need_dict: bool,
}

/// Why a unit could not be decoded now.
enum Stop {
    Input,
    Output,
    Bad(&'static str),
}

/// Input bits, least significant first, from `pending` and then the new
/// input, without copying either.
struct Bits<'a> {
    a: &'a [u8],
    b: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn len(&self) -> usize {
        (self.a.len() + self.b.len()) * 8
    }

    fn byte(&self, i: usize) -> u8 {
        match self.a.get(i) {
            Some(&x) => x,
            None => i
                .checked_sub(self.a.len())
                .and_then(|j| self.b.get(j))
                .copied()
                .unwrap_or(0),
        }
    }

    /// The next 32 bits (zero past the end), and how many are real.
    fn peek(&self) -> (u32, usize) {
        let i = self.pos / 8;
        let mut v: u64 = 0;
        for k in 0..5 {
            v |= u64::from(self.byte(i + k)) << (8 * k);
        }
        let v = (v >> (self.pos % 8)) as u32;
        (v, self.len().saturating_sub(self.pos).min(32))
    }

    fn take(&mut self, n: u32) -> Result<u32, Stop> {
        if n == 0 {
            return Ok(0);
        }
        let (v, have) = self.peek();
        if have < n as usize {
            return Err(Stop::Input);
        }
        self.pos += n as usize;
        Ok(v & (u32::MAX >> (32 - n)))
    }

    fn align(&mut self) {
        self.pos = self.pos.next_multiple_of(8);
    }

    fn decode(&mut self, h: &Huffman) -> Result<u16, Stop> {
        let (v, have) = self.peek();
        let e = h.fast[(v & ((1 << FAST) - 1)) as usize];
        let len = usize::from(e & 15);
        if len != 0 {
            if len > have {
                return Err(Stop::Input);
            }
            self.pos += len;
            return Ok(e >> 4);
        }
        // puff.c's decode(): one bit at a time, by length.
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16usize {
            if len > have {
                return Err(Stop::Input);
            }
            code |= ((v >> (len - 1)) & 1) as i32;
            let count = i32::from(h.count[len]);
            if code - count < first {
                self.pos += len;
                let at = (index + (code - first)) as usize;
                return h.symbol.get(at).copied().ok_or(Stop::Bad(""));
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(Stop::Bad(""))
    }
}

impl Inflater {
    /// `nowrap` as in `new Inflater(nowrap)`: a raw deflate stream, as in
    /// zip files, instead of zlib's header and trailer.
    pub fn new(nowrap: bool) -> Inflater {
        Inflater {
            wrap: !nowrap,
            mode: if nowrap { Mode::Block } else { Mode::Header },
            last: false,
            lit: None,
            dist: None,
            pending: Vec::new(),
            bit: 0,
            window: Vec::new(),
            copy: (0, 0),
            adler: Adler32::default(),
            dict_id: 0,
            failed: None,
            total_in: 0,
        }
    }

    /// Inflater.reset: a new stream, the same kind.
    pub fn reset(&mut self) {
        *self = Inflater::new(!self.wrap);
    }

    /// zlib's `strm->adler`, which Inflater.getAdler returns: the
    /// Adler-32 of the output so far, or the dictionary's id while one
    /// is needed. A raw stream computes none (zlib's calloc'ed 0).
    pub fn adler(&self) -> u32 {
        match (self.wrap, self.mode) {
            (false, _) => 0,
            (true, Mode::Dict) => self.dict_id,
            (true, _) => self.adler.value(),
        }
    }

    /// inflateSetDictionary: for a zlib stream only when its header asked
    /// for this dictionary; for a raw stream at any time.
    pub fn set_dictionary(&mut self, dict: &[u8]) -> Result<(), &'static str> {
        if self.wrap {
            if self.mode != Mode::Dict {
                return Err("stream error");
            }
            if crate::adler32(dict) != self.dict_id {
                return Err("incorrect dictionary");
            }
            self.mode = Mode::Block;
        }
        let keep = dict.len().saturating_sub(WINDOW);
        self.window.extend_from_slice(&dict[keep..]);
        Ok(())
    }

    /// Decodes from `input` into `out` as far as both allow.
    pub fn inflate(
        &mut self,
        input: &[u8],
        out: &mut [u8],
    ) -> Result<Progress, Error> {
        if let Some(e) = &self.failed {
            return Err(e.clone());
        }
        let pending = std::mem::take(&mut self.pending);
        let old = pending.len();
        let mut bits = Bits {
            a: &pending,
            b: input,
            pos: self.bit as usize,
        };
        let mut written = 0;
        let stop = self.run(&mut bits, out, &mut written);
        let p = bits.pos;
        let total = old + input.len();
        let (keep_to, finished) = match stop {
            Ok(()) => (p.div_ceil(8), true),
            Err(Stop::Input) => (total, false),
            Err(Stop::Output) => (p.div_ceil(8).max(old), false),
            Err(Stop::Bad(what)) => {
                let at = self.total_in + (p / 8) as u64;
                let e = Error::at(at.saturating_sub(old as u64), what);
                self.failed = Some(e.clone());
                return Err(e);
            }
        };
        let keep_to = keep_to.min(total);
        let read = keep_to.saturating_sub(old).min(input.len());
        if !finished {
            let from = (p / 8).min(keep_to);
            let kept: Vec<u8> = (from..keep_to).map(|i| bits.byte(i)).collect();
            self.pending = kept;
            self.bit = (p % 8) as u32;
            if self.pending.is_empty() {
                self.bit = 0;
            }
        } else {
            self.bit = 0;
        }
        self.total_in += read as u64;
        Ok(Progress {
            read,
            written,
            finished,
            need_dict: self.mode == Mode::Dict,
        })
    }

    /// Decodes unit after unit. Ok means the stream ended; `bits.pos`
    /// is then just past it. Otherwise `bits.pos` is where decoding must
    /// go on: each unit that runs out of input puts it back at its own
    /// start, and the units that write output as they go (stored bytes,
    /// codes) leave it after the last piece they wrote.
    fn run(
        &mut self,
        bits: &mut Bits,
        out: &mut [u8],
        written: &mut usize,
    ) -> Result<(), Stop> {
        while !self.unit(bits, out, written)? {}
        Ok(())
    }

    /// A unit that writes nothing: all of it, or none of it.
    fn whole<T>(
        bits: &mut Bits,
        f: impl FnOnce(&mut Bits) -> Result<T, Stop>,
    ) -> Result<T, Stop> {
        let start = bits.pos;
        let r = f(bits);
        if matches!(r, Err(Stop::Input)) {
            bits.pos = start;
        }
        r
    }

    /// One unit; true when the stream has ended.
    fn unit(
        &mut self,
        bits: &mut Bits,
        out: &mut [u8],
        written: &mut usize,
    ) -> Result<bool, Stop> {
        match self.mode {
            Mode::Done => Ok(true),
            Mode::Dict => Err(Stop::Output),
            Mode::Header => {
                let h = Self::whole(bits, |b| {
                    let (cmf, flg) = (b.take(8)?, b.take(8)?);
                    let id = if flg & 0x20 != 0 { b.take(32)? } else { 0 };
                    Ok((cmf, flg, id.swap_bytes()))
                })?;
                let (cmf, flg, id) = h;
                if ((cmf << 8) | flg) % 31 != 0 {
                    return Err(Stop::Bad("incorrect header check"));
                }
                if cmf & 15 != 8 {
                    return Err(Stop::Bad("unknown compression method"));
                }
                if (cmf >> 4) + 8 > 15 {
                    return Err(Stop::Bad("invalid window size"));
                }
                if flg & 0x20 != 0 {
                    self.dict_id = id;
                    self.mode = Mode::Dict;
                    return Err(Stop::Output);
                }
                self.mode = Mode::Block;
                Ok(false)
            }
            Mode::Block => {
                if self.last {
                    self.mode =
                        if self.wrap { Mode::Trailer } else { Mode::Done };
                    if !self.wrap {
                        return Ok(true);
                    }
                    return Ok(false);
                }
                Self::whole(bits, |b| {
                    let (last, kind) = (b.take(1)? == 1, b.take(2)?);
                    self.block_header(b, kind)?;
                    self.last = last;
                    Ok(false)
                })
            }
            Mode::Stored(left) => {
                if left == 0 {
                    self.mode = Mode::Block;
                    return Ok(false);
                }
                let room = out.len() - *written;
                if room == 0 {
                    return Err(Stop::Output);
                }
                let have = (bits.len() - bits.pos) / 8;
                let n = (left as usize).min(room).min(have);
                if n == 0 {
                    return Err(Stop::Input);
                }
                let at = bits.pos / 8;
                for i in 0..n {
                    let b = bits.byte(at + i);
                    self.emit(out, written, b);
                }
                bits.pos += 8 * n;
                self.mode = Mode::Stored(left - n as u32);
                Ok(false)
            }
            Mode::Codes => self.codes(bits, out, written).map(|()| false),
            Mode::Trailer => {
                let want = Self::whole(bits, |b| {
                    b.align();
                    Ok(b.take(32)?.swap_bytes())
                })?;
                if want != self.adler.value() {
                    return Err(Stop::Bad("incorrect data check"));
                }
                self.mode = Mode::Done;
                Ok(true)
            }
        }
    }

    /// The rest of a block header, after BFINAL and BTYPE.
    fn block_header(&mut self, bits: &mut Bits, kind: u32) -> Result<(), Stop> {
        match kind {
            0 => {
                bits.align();
                let len = bits.take(16)?;
                let nlen = bits.take(16)?;
                if len != (!nlen & 0xffff) {
                    return Err(Stop::Bad("invalid stored block lengths"));
                }
                self.mode = Mode::Stored(len);
            }
            1 => {
                let mut l = [0u8; 288];
                l[..144].fill(8);
                l[144..256].fill(9);
                l[256..280].fill(7);
                l[280..].fill(8);
                self.lit = built(Huffman::build(&l, true), "")?;
                // 32 codes, so that 30 and 31 decode and are refused, as zlib
                // does ("invalid distance code").
                self.dist = built(Huffman::build(&[5; 32], true), "")?;
                self.mode = Mode::Codes;
            }
            2 => {
                self.dynamic(bits)?;
                self.mode = Mode::Codes;
            }
            _ => return Err(Stop::Bad("invalid block type")),
        }
        Ok(())
    }

    /// A dynamic block's code lengths (RFC 1951 section 3.2.7).
    fn dynamic(&mut self, bits: &mut Bits) -> Result<(), Stop> {
        let nlen = bits.take(5)? as usize + 257;
        let ndist = bits.take(5)? as usize + 1;
        let ncode = bits.take(4)? as usize + 4;
        if nlen > 286 || ndist > 30 {
            return Err(Stop::Bad("too many length or distance symbols"));
        }
        let mut cl = [0u8; 19];
        for &i in &ORDER[..ncode] {
            cl[i] = bits.take(3)? as u8;
        }
        let Built::Ok(clc) = Huffman::build(&cl, false) else {
            return Err(Stop::Bad("invalid code lengths set"));
        };
        let mut lengths = [0u8; 286 + 30];
        let n = nlen + ndist;
        let mut i = 0;
        while i < n {
            let sym = bits.decode(&clc).map_err(|e| match e {
                Stop::Bad(_) => Stop::Bad("invalid code lengths set"),
                e => e,
            })?;
            let (value, times) = match sym {
                0..=15 => (sym as u8, 1),
                16 => {
                    if i == 0 {
                        return Err(Stop::Bad("invalid bit length repeat"));
                    }
                    (lengths[i - 1], 3 + bits.take(2)? as usize)
                }
                17 => (0, 3 + bits.take(3)? as usize),
                _ => (0, 11 + bits.take(7)? as usize),
            };
            if i + times > n {
                return Err(Stop::Bad("invalid bit length repeat"));
            }
            lengths[i..i + times].fill(value);
            i += times;
        }
        if lengths[256] == 0 {
            return Err(Stop::Bad("invalid code -- missing end-of-block"));
        }
        self.lit = built(
            Huffman::build(&lengths[..nlen], true),
            "invalid literal/lengths set",
        )?;
        self.dist = built(
            Huffman::build(&lengths[nlen..n], true),
            "invalid distances set",
        )?;
        Ok(())
    }

    /// Literals and back references until the block ends or `out` is
    /// full. Each code is a unit: `bits.pos` moves past it only once it
    /// is decoded whole.
    fn codes(
        &mut self,
        bits: &mut Bits,
        out: &mut [u8],
        written: &mut usize,
    ) -> Result<(), Stop> {
        let (Some(lit), Some(dist)) = (self.lit.take(), self.dist.take())
        else {
            return Err(Stop::Bad("invalid literal/length code"));
        };
        let r = self.codes_with(bits, out, written, &lit, &dist);
        self.lit = Some(lit);
        self.dist = Some(dist);
        r
    }

    fn codes_with(
        &mut self,
        bits: &mut Bits,
        out: &mut [u8],
        written: &mut usize,
        lit: &Huffman,
        dist: &Huffman,
    ) -> Result<(), Stop> {
        loop {
            if self.copy.1 > 0 {
                let (d, left) = self.copy;
                let n = left.min(out.len() - *written);
                for _ in 0..n {
                    let at = self.window.len().saturating_sub(d);
                    let b = self.window.get(at).copied().unwrap_or(0);
                    self.emit(out, written, b);
                }
                self.copy.1 -= n;
                if self.copy.1 > 0 {
                    return Err(Stop::Output);
                }
            }
            if *written == out.len() {
                return Err(Stop::Output);
            }
            let start = bits.pos;
            let sym = bits.decode(lit).map_err(|e| match e {
                Stop::Bad(_) => Stop::Bad("invalid literal/length code"),
                e => e,
            })?;
            if sym < 256 {
                self.emit(out, written, sym as u8);
                continue;
            }
            if sym == 256 {
                self.mode = Mode::Block;
                return Ok(());
            }
            let s = usize::from(sym - 257);
            let (Some(&base), Some(&extra)) = (LBASE.get(s), LEXTRA.get(s))
            else {
                return Err(Stop::Bad("invalid literal/length code"));
            };
            let r = (|| {
                let len =
                    usize::from(base) + bits.take(u32::from(extra))? as usize;
                let ds =
                    usize::from(bits.decode(dist).map_err(|e| match e {
                        Stop::Bad(_) => Stop::Bad("invalid distance code"),
                        e => e,
                    })?);
                let (Some(&db), Some(&dx)) = (DBASE.get(ds), DEXTRA.get(ds))
                else {
                    return Err(Stop::Bad("invalid distance code"));
                };
                let d = usize::from(db) + bits.take(u32::from(dx))? as usize;
                Ok((len, d))
            })();
            let (len, d) = match r {
                Ok(x) => x,
                Err(Stop::Input) => {
                    bits.pos = start;
                    return Err(Stop::Input);
                }
                Err(e) => return Err(e),
            };
            if d > self.window.len() {
                return Err(Stop::Bad("invalid distance too far back"));
            }
            self.copy = (d, len);
        }
    }

    fn emit(&mut self, out: &mut [u8], written: &mut usize, b: u8) {
        if let Some(slot) = out.get_mut(*written) {
            *slot = b;
            *written += 1;
        }
        if self.wrap {
            self.adler.update(&[b]);
        }
        self.window.push(b);
        if self.window.len() >= 2 * WINDOW {
            self.window.drain(..WINDOW);
        }
    }
}

fn built(b: Built, what: &'static str) -> Result<Option<Huffman>, Stop> {
    match b {
        Built::Ok(h) => Ok(Some(h)),
        Built::Bad => Err(Stop::Bad(what)),
    }
}

/// Inflates a whole raw deflate stream (a zip entry) of `size` bytes.
/// The output has one byte more than `size`, so that the end of the
/// stream is read even when `size` bytes fill it, and a stream that
/// holds more than it should is caught.
pub fn inflate_raw(data: &[u8], size: usize) -> Result<Vec<u8>, Error> {
    let mut inf = Inflater::new(true);
    let mut out = vec![0u8; size.saturating_add(1)];
    let p = inf.inflate(data, &mut out)?;
    if p.written > size {
        let what = "more data than the entry's size";
        return Err(Error::at(data.len() as u64, what));
    }
    if !p.finished {
        let what = "unexpected end of the compressed data";
        return Err(Error::at(data.len() as u64, what));
    }
    out.truncate(p.written);
    Ok(out)
}
