//! Memory outside the heap, as Unsafe.allocateMemory hands it out.
//!
//! HotSpot gives Java code real addresses from malloc, and
//! `Unsafe.getLong(null, address)` reads whatever is there. cortado hands
//! out numbers instead: each block is a Rust vector, an "address" is a
//! number cortado chose, and every access is checked against the block
//! that contains it, so Java code with an address in hand can reach only
//! the blocks it was given. Chapter 12, which passes memory to C, is the
//! first to need real addresses.
use std::collections::BTreeMap;

/// The first address handed out: far from 0, so that a null base with a
/// small offset (a field offset passed by mistake) is not an address.
const FIRST: u64 = 0x10_0000_0000;

#[derive(Default)]
pub(crate) struct Memory {
    blocks: BTreeMap<u64, Vec<u8>>,
    next: u64,
}

impl Memory {
    /// A block of `size` zeroed bytes; its address is 16-byte aligned.
    pub fn allocate(&mut self, size: u64) -> u64 {
        if self.next == 0 {
            self.next = FIRST;
        }
        let at = self.next;
        let n = size.max(1).next_multiple_of(16);
        self.next += n + 16; // a gap, so blocks never touch
        self.blocks.insert(at, vec![0; size as usize]);
        at
    }

    pub fn free(&mut self, address: u64) -> bool {
        self.blocks.remove(&address).is_some()
    }

    /// A new block with the old one's bytes (and zeroes after them).
    pub fn reallocate(&mut self, address: u64, size: u64) -> Option<u64> {
        let old = self.blocks.remove(&address)?;
        let at = self.allocate(size);
        let new = self.blocks.get_mut(&at).expect("just allocated");
        let n = old.len().min(new.len());
        new[..n].copy_from_slice(&old[..n]);
        Some(at)
    }

    /// The `n` bytes at `address`, if they lie inside one block.
    pub fn bytes(&mut self, address: u64, n: usize) -> Option<&mut [u8]> {
        let (&start, block) = self.blocks.range_mut(..=address).next_back()?;
        let off = usize::try_from(address - start).ok()?;
        block.get_mut(off..off.checked_add(n)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_reach_only_their_blocks() {
        let mut m = Memory::default();
        let a = m.allocate(8);
        let b = m.allocate(4);
        m.bytes(a, 8).unwrap().copy_from_slice(&7u64.to_le_bytes());
        assert_eq!(m.bytes(a, 8).unwrap()[0], 7);
        assert!(m.bytes(a + 4, 8).is_none()); // runs past the block
        assert!(m.bytes(b - 8, 4).is_none()); // the gap between blocks
        let c = m.reallocate(a, 16).unwrap();
        assert_eq!(m.bytes(c, 1).unwrap()[0], 7);
        assert!(m.bytes(a, 1).is_none()); // the old block is gone
        assert!(m.free(b) && !m.free(b));
    }
}
