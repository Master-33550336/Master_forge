//! Allocation-free check of the headers and rows emitted by ParquetProfile@1.
//! The library reserves lists from their declared counts before it returns
//! any metadata. Match the fixed fields and bound the variable ones first.
use super::{Error, GROUP, Result, require};

const SHAPE: Error = Error::Invalid("the pinned Parquet layout");

struct Header<'a>(&'a [u8]);

impl Header<'_> {
    fn fixed(&mut self, expected: &[u8]) -> Result<()> {
        self.0 = self.0.strip_prefix(expected).ok_or(SHAPE)?;
        Ok(())
    }

    // Counts, offsets and lengths in this profile are nonnegative.
    // A compact signed i64 uses at most 63 bits for the magnitude.
    fn unsigned(&mut self) -> Result<u64> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let (&b, rest) = self.0.split_first().ok_or(SHAPE)?;
            self.0 = rest;
            if shift == 63 && b > 1 {
                return Err(SHAPE);
            }
            n |= u64::from(b & 127) << shift;
            if b < 128 {
                return Ok(n);
            }
        }
        Err(SHAPE)
    }

    fn number(&mut self, field: u8) -> Result<usize> {
        self.fixed(&[field])?;
        let n = self.unsigned()?;
        if n & 1 != 0 {
            return Err(SHAPE);
        }
        usize::try_from(n >> 1).map_err(|_| SHAPE)
    }

    fn list(&mut self, expected: usize, why: &'static str) -> Result<()> {
        self.fixed(&[0x19])?;
        let (&tag, rest) = self.0.split_first().ok_or(SHAPE)?;
        self.0 = rest;
        let count = match tag >> 4 {
            15 => self.unsigned()?,
            short => u64::from(short),
        };
        require(tag & 15 == 12 && count == expected as u64, why)
    }
}

pub(super) fn check(data: &[u8], footer: &[u8], rows: usize) -> Result<()> {
    let mut f = Header(footer);
    // Version 1, two schema nodes, one required binary leaf.
    f.fixed(b"\x15\x02\x19\x2c\x48\x06schema\x15\x02\0")?;
    f.fixed(b"\x15\x0c\x25\0\x18\x08fragment\0")?;
    require(f.number(0x16)? == rows, "the Parquet row count")?;
    let groups = rows.div_ceil(GROUP);
    f.list(groups, "the Parquet row group count")?;
    let mut offset = 4;
    require(data.starts_with(b"PAR1"), "the Parquet file header")?;
    for index in 0..groups {
        let count = (rows - index * GROUP).min(GROUP);
        f.list(1, "the Parquet column count")?;
        // Column chunk, PLAIN and RLE encodings, one path, no compression.
        f.fixed(b"\x26\0\x1c\x15\x0c\x19\x25\0\x06\x19\x18\x08fragment\x15\0")?;
        require(f.number(0x16)? == count, "the Parquet value count")?;
        let size = f.number(0x16)?;
        require(
            f.number(0x16)? == size && f.number(0x26)? == offset,
            "the Parquet column range",
        )?;
        // One encoding statistic for the plain data pages.
        f.fixed(b"\x49\x1c\x15\0\x15\0")?;
        let pages = f.number(0x15)?;
        f.fixed(&[0; 3])?;
        require(
            f.number(0x16)? == size
                && f.number(0x16)? == count
                && f.number(0x26)? == offset
                && f.number(0x16)? == size
                && f.number(0x14)? == index,
            "the Parquet row group range",
        )?;
        f.fixed(&[0])?;
        let end = offset.checked_add(size).ok_or(SHAPE)?;
        check_pages(data.get(offset..end).ok_or(SHAPE)?, count, pages)?;
        offset = end;
    }
    // Fixed creator, a single type-defined column order and no extra fields.
    f.fixed(b"\x28\x10ParquetProfile@1\x19\x1c\x1c\0\0\0")?;
    require(
        f.0.is_empty() && offset == data.len(),
        "the end of the Parquet file",
    )
}

fn check_pages(data: &[u8], mut rows: usize, mut pages: usize) -> Result<()> {
    let mut p = Header(data);
    while !p.0.is_empty() {
        // V1 data page, identical plain lengths, no optional statistics.
        p.fixed(&[0x15, 0])?;
        let size = p.number(0x15)?;
        require(
            size <= i32::MAX as usize && p.number(0x15)? == size,
            "the Parquet page length",
        )?;
        p.fixed(&[0x2c])?;
        let count = p.number(0x15)?;
        require(
            count != 0 && count <= rows && pages != 0,
            "the Parquet page counts",
        )?;
        p.fixed(&[0x15, 0, 0x15, 6, 0x15, 6, 0, 0])?;
        // Each plain binary row must fit entirely in this page. The decoder
        // assumes that every advertised row has a four-byte length.
        let (mut body, rest) = p.0.split_at_checked(size).ok_or(SHAPE)?;
        for _ in 0..count {
            let (length, payload) = body
                .split_first_chunk::<4>()
                .ok_or(Error::Invalid("the Parquet row length"))?;
            body = payload
                .get(u32::from_le_bytes(*length) as usize..)
                .ok_or(Error::Invalid("the Parquet row payload"))?;
        }
        require(body.is_empty(), "the end of the Parquet page")?;
        p.0 = rest;
        rows -= count;
        pages -= 1;
    }
    require(rows == 0 && pages == 0, "complete Parquet pages")
}
