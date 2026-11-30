//! A cursor over the bytes of a class file that checks every read.
use crate::constant::{ConstantPool, Want};
use crate::error::{Error, Reason, Result};

/// Reads big-endian numbers (JVMS 4.1: "multibyte data items are always
/// stored in big-endian order") from a slice, never past its end. A reader
/// made by `sub` covers one attribute and reports offsets in the file.
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    base: usize,
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Reader<'a> {
        Reader {
            buf,
            pos: 0,
            base: 0,
        }
    }

    /// Where the next read starts, counted from the start of the file.
    pub fn offset(&self) -> usize {
        self.base + self.pos
    }

    pub fn left(&self) -> usize {
        self.buf.len() - self.pos
    }

    pub fn error(&self, reason: Reason) -> Error {
        Error::new(self.offset(), reason)
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let truncated = Reason::Truncated {
            wanted: n,
            left: self.left(),
        };
        let end = self.pos.checked_add(n);
        let Some(s) = end.and_then(|e| self.buf.get(self.pos..e)) else {
            return Err(self.error(truncated));
        };
        self.pos += n;
        Ok(s)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let s = self.bytes(N)?;
        // bytes(N) returned exactly N bytes, so this cannot fail.
        s.try_into()
            .map_err(|_| self.error(Reason::Invalid("read")))
    }

    pub fn u1(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u2(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    pub fn u4(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    pub fn u8(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.array()?))
    }

    /// A reader for the next `n` bytes, which this one skips.
    pub fn sub(&mut self, n: usize) -> Result<Reader<'a>> {
        let base = self.offset();
        let buf = self.bytes(n)?;
        Ok(Reader { buf, pos: 0, base })
    }

    /// Fails if any bytes are left: an attribute must use exactly the
    /// length it declares, and the file must end after its attributes
    /// (JVMS 4.8).
    pub fn finish(&self) -> Result<()> {
        match self.left() {
            0 => Ok(()),
            n => Err(self.error(Reason::ExtraBytes(n))),
        }
    }

    /// Reads a u2 constant pool index and checks that it names an entry
    /// of the kind `want` describes.
    pub fn index(&mut self, pool: &ConstantPool, want: Want) -> Result<u16> {
        let at = self.offset();
        let i = self.u2()?;
        pool.check(i, want, at)?;
        Ok(i)
    }

    /// A u2 count followed by that many constant pool indexes.
    pub fn indexes(
        &mut self,
        pool: &ConstantPool,
        want: Want,
    ) -> Result<Vec<u16>> {
        let n = self.u2()?;
        (0..n).map(|_| self.index(pool, want)).collect()
    }
}
