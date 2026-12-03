//! The Ogawa container: a 16-byte header (`Ogawa`, a frozen byte, version 1, the root group's
//! offset), then groups (a child count and that many child references) and data blocks (a size
//! and that many bytes). A child reference is a little-endian `u64` offset from the start of the
//! file whose top bit marks data; a data reference with offset 0 is empty data, a group
//! reference with offset 0 an empty group.

use crate::{Error, Result};

pub(crate) const MAGIC: &[u8] = b"Ogawa";
pub(crate) const DATA_BIT: u64 = 1 << 63;
const HEADER_LEN: usize = 16;

/// Builds a file bottom-up: children are written before the group that lists them.
pub(crate) struct Writer {
    out: Vec<u8>,
}

impl Writer {
    pub(crate) fn new() -> Writer {
        let mut out = Vec::with_capacity(1 << 16);
        out.extend_from_slice(MAGIC);
        // Not frozen until `finish`.
        out.push(0);
        out.extend_from_slice(&[0, 1]);
        out.extend_from_slice(&0u64.to_le_bytes());
        Writer { out }
    }

    /// A data block; empty data needs no bytes.
    pub(crate) fn data(&mut self, bytes: &[u8]) -> u64 {
        if bytes.is_empty() {
            return DATA_BIT;
        }
        let at = self.out.len() as u64;
        self.out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        self.out.extend_from_slice(bytes);
        at | DATA_BIT
    }

    /// A group of `children` references. An empty group is written as a zero child count, which
    /// readers that treat offset 0 as empty and readers that follow it both read as empty.
    pub(crate) fn group(&mut self, children: &[u64]) -> u64 {
        let at = self.out.len() as u64;
        self.out.extend_from_slice(&(children.len() as u64).to_le_bytes());
        for c in children {
            self.out.extend_from_slice(&c.to_le_bytes());
        }
        at
    }

    /// The file, `root` named in the header and the frozen byte set.
    pub(crate) fn finish(mut self, root: u64) -> Vec<u8> {
        if let Some(slot) = self.out.get_mut(8..16) {
            slot.copy_from_slice(&root.to_le_bytes());
        }
        if let Some(frozen) = self.out.get_mut(5) {
            *frozen = 0xff;
        }
        self.out
    }
}

/// Reads groups and data of a file, charging what it hands out against a byte budget.
pub(crate) struct Reader<'a> {
    b: &'a [u8],
    budget: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(b: &'a [u8], budget: usize) -> Result<(Reader<'a>, u64)> {
        if b.len() < HEADER_LEN || !b.starts_with(MAGIC) {
            return Err(Error::Malformed("not an Alembic Ogawa file".into()));
        }
        let r = Reader { b, budget };
        let root = r.u64_at(8)?;
        Ok((r, root))
    }

    pub(crate) fn charge(&mut self, bytes: usize) -> Result<()> {
        self.budget = self.budget.checked_sub(bytes).ok_or_else(|| Error::TooLarge("the archive decodes to more than the byte limit".into()))?;
        Ok(())
    }

    fn u64_at(&self, pos: u64) -> Result<u64> {
        let p = usize::try_from(pos).map_err(|_| Error::Malformed("offset out of range".into()))?;
        let s = p.checked_add(8).and_then(|e| self.b.get(p..e)).ok_or_else(|| Error::Malformed(format!("offset {pos} is past the end")))?;
        let mut a = [0u8; 8];
        a.copy_from_slice(s);
        Ok(u64::from_le_bytes(a))
    }

    pub(crate) fn group(&mut self, r: u64) -> Result<Vec<u64>> {
        if r & DATA_BIT != 0 {
            return Err(Error::Malformed("expected a group, found data".into()));
        }
        if r == 0 {
            return Ok(Vec::new());
        }
        let n = self.u64_at(r)?;
        let room = (self.b.len() as u64).saturating_sub(r.saturating_add(8)) / 8;
        if n > room {
            return Err(Error::Malformed(format!("group at {r} claims {n} children")));
        }
        self.charge((n as usize).saturating_mul(8))?;
        (0..n).map(|i| self.u64_at(r + 8 + 8 * i)).collect()
    }

    pub(crate) fn data(&mut self, r: u64) -> Result<&'a [u8]> {
        if r & DATA_BIT == 0 {
            return Err(Error::Malformed("expected data, found a group".into()));
        }
        let off = r & !DATA_BIT;
        if off == 0 {
            return Ok(&[]);
        }
        let size = self.u64_at(off)?;
        let start = usize::try_from(off + 8).map_err(|_| Error::Malformed("offset out of range".into()))?;
        let block = usize::try_from(size)
            .ok()
            .and_then(|s| start.checked_add(s))
            .and_then(|end| self.b.get(start..end))
            .ok_or_else(|| Error::Malformed(format!("data at {off} ({size} bytes) overruns the file")))?;
        self.charge(block.len())?;
        Ok(block)
    }
}
