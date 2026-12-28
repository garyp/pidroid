//! Tables of fixed rows, in memory up to a limit and in a file above it.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs::File;
use std::os::unix::fs::FileExt;

use crate::files::Job;
use crate::{Oid, Result, CHUNK};

/// The memory all the buffers of a merge share.
const MERGE_BYTES: usize = 16 << 20;

/// Rows of `N` bytes. The last ones are in memory; the ones before them, if any, are in a file.
pub(crate) struct Rows<const N: usize> {
    limit: usize,
    file: Option<File>,
    in_file: u64,
    tail: Vec<[u8; N]>,
}

impl<const N: usize> Rows<N> {
    /// How many rows a buffer holds.
    const BUFFER: usize = CHUNK / N;

    /// A table that stays in memory up to `limit` rows.
    pub fn new(limit: usize) -> Self {
        Rows {
            limit,
            file: None,
            in_file: 0,
            tail: Vec::new(),
        }
    }

    pub fn len(&self) -> u64 {
        self.in_file + self.tail.len() as u64
    }

    pub fn push(&mut self, row: [u8; N], job: &Job) -> Result<()> {
        let full = if self.file.is_some() {
            Self::BUFFER
        } else {
            self.limit
        };
        if self.tail.len() >= full {
            self.flush(job)?;
        }
        self.tail.push(row);
        Ok(())
    }

    fn flush(&mut self, job: &Job) -> Result<()> {
        if self.file.is_none() {
            self.file = Some(job.scratch()?);
        }
        let file = self.file.as_ref().expect("just set");
        for rows in self.tail.chunks(Self::BUFFER) {
            let bytes = rows.as_flattened();
            job.writing(bytes.len())?;
            file.write_all_at(bytes, self.in_file * N as u64)?;
            self.in_file += rows.len() as u64;
        }
        self.tail.clear();
        self.tail.shrink_to(Self::BUFFER);
        Ok(())
    }

    pub fn pop(&mut self) -> Result<Option<[u8; N]>> {
        if self.tail.is_empty() && self.in_file > 0 {
            // Half a buffer, so that pushes and pops around this point do not each reach the file.
            let n = self.in_file.min(Self::BUFFER as u64 / 2);
            let mut rows = vec![[0; N]; n as usize];
            self.read(self.in_file - n, &mut rows)?;
            self.in_file -= n;
            self.tail = rows;
        }
        Ok(self.tail.pop())
    }

    pub fn get(&self, i: u64) -> Result<[u8; N]> {
        if i >= self.in_file {
            return Ok(self.tail[(i - self.in_file) as usize]);
        }
        let mut row = [[0; N]];
        self.read(i, &mut row)?;
        Ok(row[0])
    }

    pub fn set(&mut self, i: u64, row: [u8; N]) -> Result<()> {
        if i >= self.in_file {
            self.tail[(i - self.in_file) as usize] = row;
        } else if let Some(f) = &self.file {
            f.write_all_at(&row, i * N as u64)?;
        }
        Ok(())
    }

    /// Fills `out` with the rows from `i`, which must exist.
    fn read(&self, i: u64, out: &mut [[u8; N]]) -> Result<()> {
        let from_file = self.in_file.saturating_sub(i).min(out.len() as u64) as usize;
        let (a, b) = out.split_at_mut(from_file);
        if let (Some(f), false) = (&self.file, a.is_empty()) {
            f.read_exact_at(a.as_flattened_mut(), i * N as u64)?;
        }
        if !b.is_empty() {
            let start = (i + from_file as u64 - self.in_file) as usize;
            b.copy_from_slice(&self.tail[start..start + b.len()]);
        }
        Ok(())
    }

    /// Hands every row to `f`, in order.
    pub fn each(&self, job: &Job, mut f: impl FnMut([u8; N]) -> Result<()>) -> Result<()> {
        let mut cursor = Cursor::new(0, self.len(), Self::BUFFER);
        let mut n = 0u32;
        while let Some(row) = cursor.next(self)? {
            if n.is_multiple_of(4096) {
                job.check()?;
            }
            n = n.wrapping_add(1);
            f(row)?;
        }
        Ok(())
    }

    /// The first row in `from..to` for which `before` is false, in a table where those come last.
    pub fn partition(
        &self,
        mut from: u64,
        mut to: u64,
        before: impl Fn(&[u8; N]) -> bool,
    ) -> Result<u64> {
        if to - from <= Self::BUFFER as u64 && to <= self.in_file && from < to {
            let mut rows = vec![[0; N]; (to - from) as usize];
            self.read(from, &mut rows)?;
            return Ok(from + rows.partition_point(before) as u64);
        }
        while from < to {
            let mid = from + (to - from) / 2;
            if before(&self.get(mid)?) {
                from = mid + 1;
            } else {
                to = mid;
            }
        }
        Ok(from)
    }

    /// Sorts the rows by their bytes. A table in a file is sorted in runs of the limit, then merged: rows can all be
    /// equal, so no way of dividing them by value would bound the memory.
    pub fn sort(&mut self, job: &Job) -> Result<()> {
        if self.file.is_none() {
            self.tail.sort_unstable();
            return Ok(());
        }
        self.flush(job)?;
        let run = self.limit.max(1) as u64;
        let mut cursors = Vec::new();
        let runs = self.in_file.div_ceil(run);
        let buffer = (MERGE_BYTES / N / runs as usize).clamp(1, Self::BUFFER);
        let mut from = 0;
        let mut rows = Vec::new();
        while from < self.in_file {
            job.check()?;
            let to = self.in_file.min(from + run);
            rows.resize((to - from) as usize, [0; N]);
            self.read(from, &mut rows)?;
            rows.sort_unstable();
            if let Some(f) = &self.file {
                f.write_all_at(rows.as_flattened(), from * N as u64)?;
            }
            cursors.push(Cursor::new(from, to, buffer));
            from = to;
        }
        drop(rows);
        let mut heap = BinaryHeap::with_capacity(cursors.len());
        for (i, c) in cursors.iter_mut().enumerate() {
            heap.extend(c.next(self)?.map(|row| Reverse((row, i))));
        }
        let mut sorted = Rows::new(0);
        while let Some(Reverse((row, i))) = heap.pop() {
            if sorted.len().is_multiple_of(4096) {
                job.check()?;
            }
            sorted.push(row, job)?;
            heap.extend(cursors[i].next(self)?.map(|row| Reverse((row, i))));
        }
        sorted.limit = self.limit;
        *self = sorted;
        Ok(())
    }
}

/// Reads a range of rows in order.
struct Cursor<const N: usize> {
    next: u64,
    end: u64,
    size: usize,
    rows: Vec<[u8; N]>,
    at: usize,
}

impl<const N: usize> Cursor<N> {
    fn new(next: u64, end: u64, size: usize) -> Self {
        Cursor {
            next,
            end,
            size,
            rows: Vec::new(),
            at: 0,
        }
    }

    fn next(&mut self, from: &Rows<N>) -> Result<Option<[u8; N]>> {
        if self.at == self.rows.len() {
            let n = (self.end - self.next).min(self.size as u64);
            if n == 0 {
                return Ok(None);
            }
            self.rows.resize(n as usize, [0; N]);
            from.read(self.next, &mut self.rows)?;
            self.next += n;
            self.at = 0;
        }
        self.at += 1;
        Ok(Some(self.rows[self.at - 1]))
    }
}

/// No object: ends a list of children.
pub(crate) const NONE: u32 = u32::MAX;

/// An object of the pack. In the table it takes 40 bytes, which sort by name and then offset.
#[derive(Clone, Copy)]
pub(crate) struct Object {
    /// Zero while the object is a delta that has not been resolved.
    pub oid: [u8; 20],
    pub off: u64,
    pub unresolved: bool,
    pub crc: u32,
    /// The first delta known to be against this object. The others follow through their `sibling`.
    pub child: u32,
    pub sibling: u32,
}

pub(crate) const OBJECT: usize = 40;
const UNRESOLVED: u64 = 1 << 63;

impl Object {
    pub fn to_row(self) -> [u8; OBJECT] {
        let mut r = [0; OBJECT];
        r[..20].copy_from_slice(&self.oid);
        let off = if self.unresolved {
            self.off | UNRESOLVED
        } else {
            self.off
        };
        r[20..28].copy_from_slice(&off.to_be_bytes());
        r[28..32].copy_from_slice(&self.crc.to_be_bytes());
        r[32..36].copy_from_slice(&self.child.to_be_bytes());
        r[36..].copy_from_slice(&self.sibling.to_be_bytes());
        r
    }

    pub fn from_row(r: &[u8; OBJECT]) -> Self {
        let off = u64::from_be_bytes(field(&r[20..28]));
        Object {
            oid: field(&r[..20]),
            off: off & !UNRESOLVED,
            unresolved: off & UNRESOLVED != 0,
            crc: u32::from_be_bytes(field(&r[28..32])),
            child: u32::from_be_bytes(field(&r[32..36])),
            sibling: u32::from_be_bytes(field(&r[36..])),
        }
    }
}

/// The bytes as an array of their length.
pub(crate) fn field<const N: usize>(b: &[u8]) -> [u8; N] {
    let mut a = [0; N];
    a.copy_from_slice(b);
    a
}

/// The objects of a pack in the order they arrived, which is the order of their offsets.
pub(crate) struct Objects {
    pub rows: Rows<OBJECT>,
    /// The offset of every [`EVERY`]th object, so that finding one reads the file once.
    offsets: Vec<u64>,
}

const EVERY: u64 = 512;

impl Objects {
    pub fn new(limit: usize) -> Self {
        Objects {
            rows: Rows::new(limit),
            offsets: Vec::new(),
        }
    }

    pub fn push(&mut self, o: Object, job: &Job) -> Result<()> {
        if self.rows.len().is_multiple_of(EVERY) {
            self.offsets.push(o.off);
        }
        self.rows.push(o.to_row(), job)
    }

    pub fn get(&self, i: u32) -> Result<Object> {
        Ok(Object::from_row(&self.rows.get(i.into())?))
    }

    pub fn set(&mut self, i: u32, o: Object) -> Result<()> {
        self.rows.set(i.into(), o.to_row())
    }

    /// The object that starts at `off`.
    pub fn at_offset(&self, off: u64) -> Result<Option<u32>> {
        let block = self.offsets.partition_point(|&o| o <= off) as u64;
        let Some(from) = block.checked_sub(1).map(|b| b * EVERY) else {
            return Ok(None);
        };
        let to = self.rows.len().min(from + EVERY);
        let i = self
            .rows
            .partition(from, to, |r| Object::from_row(r).off < off)?;
        Ok((i < to && Object::from_row(&self.rows.get(i)?).off == off).then_some(i as u32))
    }

    /// Makes `child` a delta against `base`.
    pub fn link(&mut self, base: u32, child: u32) -> Result<()> {
        let mut b = self.get(base)?;
        let mut c = self.get(child)?;
        c.sibling = b.child;
        b.child = child;
        self.set(child, c)?;
        self.set(base, b)
    }
}

/// Deltas that name their base by its id, sorted by that id once all have arrived.
pub(crate) struct ByName {
    rows: Rows<24>,
}

impl ByName {
    pub fn new(limit: usize) -> Self {
        ByName {
            rows: Rows::new(limit),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.len() == 0
    }

    pub fn push(&mut self, base: &[u8; 20], child: u32, job: &Job) -> Result<()> {
        self.rows.push(row(base, child), job)
    }

    pub fn sort(&mut self, job: &Job) -> Result<()> {
        self.rows.sort(job)
    }

    /// Links every delta against `oid` to `base`, the object that has that id. The first object with an id gets
    /// them; a pack can repeat one.
    pub fn link(&mut self, oid: &Oid, base: u32, objects: &mut Objects, job: &Job) -> Result<()> {
        let oid = oid.as_slice();
        let first = self
            .rows
            .partition(0, self.rows.len(), |r| &r[..20] < oid)?;
        let mut i = first;
        while i < self.rows.len() {
            let r = self.rows.get(i)?;
            let child = u32::from_be_bytes(field(&r[20..]));
            if &r[..20] != oid || child == NONE {
                break;
            }
            if i.is_multiple_of(4096) {
                job.check()?;
            }
            objects.link(base, child)?;
            i += 1;
        }
        if i > first {
            // Marks the group as taken. Only names are compared, so the order holds.
            self.rows.set(first, row(&field(oid), NONE))?;
        }
        Ok(())
    }
}

fn row(base: &[u8; 20], child: u32) -> [u8; 24] {
    let mut r = [0; 24];
    r[..20].copy_from_slice(base);
    r[20..].copy_from_slice(&child.to_be_bytes());
    r
}
