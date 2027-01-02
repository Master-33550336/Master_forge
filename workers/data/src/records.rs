//! Frame prepared data without changing it. Raw spans refer to the concatenated
//! source. The duplicate key covers only the normalized payload.
use crate::counts::{Counts, Row, Totals};
use mf_types::{ObjectId, ObjectType, records::Completeness};
use std::{fmt, io::BufRead, ops::Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Limit,
    Read,
    Incomplete,
    MalformedText,
    LoneCr,
    Width,
    NonFinite,
    Schema,
    FieldCount,
    Layout,
    Decimal,
    Header,
    Dtype,
    Shape,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Limit => "Record exceeds the byte or position limit. Check the size and quota.",
            Self::Read => "Source read failed. Reopen the verified source before retrying.",
            Self::Incomplete => "Source ends inside a record. Supply the complete input.",
            Self::LoneCr => "Unpaired carriage return. Use LF or CRLF line endings.",
            Self::MalformedText => "Invalid UTF-8. Quarantine the raw row.",
            Self::Width => "Invalid record width. Check the shape, type and byte count.",
            Self::NonFinite => "Non-finite value in a finite column. Quarantine the raw row.",
            Self::Schema => "Schema reference changed. Use the frozen ordered schema.",
            Self::Layout => {
                "Invalid structured record. Check tuple lengths and missing field tags."
            }
            Self::Dtype => "Numeric type differs from the schema. Check the declared type.",
            Self::Shape => "Numeric shape differs from the schema. Check the dimensions.",
            Self::Header => "Missing or incorrect header. Supply the declared columns in order.",
            Self::Decimal => "Invalid decimal field. Quarantine the raw row.",
            Self::FieldCount => {
                "Wrong field count. Supply one entry per field, including missing fields."
            }
        })
    }
}
impl std::error::Error for Error {}

/// Within the same normalized schema, compare bytes on every key match.
pub fn duplicate_key(normalized: &[u8]) -> [u8; 32] {
    *blake3::hash(normalized).as_bytes()
}

#[derive(Clone, Copy, Debug)]
pub enum Framing {
    Lines,
    Fixed(usize),
    Fields,
}

#[derive(Debug)]
pub struct Frame<'a> {
    pub ordinal: u64,
    pub span: Range<u64>,
    pub raw: &'a [u8],
    payload: &'a [u8],
    reserved: usize,
}

impl<'a> Frame<'a> {
    /// Malformed text is a framed row. Its original bytes remain available
    /// for quarantine, and the next row keeps its own ordinal.
    pub fn text(&self) -> Result<&'a [u8], Error> {
        if self.payload.contains(&b'\r') {
            return Err(Error::LoneCr);
        }
        std::str::from_utf8(self.payload).map_err(|_| Error::MalformedText)?;
        Ok(self.payload)
    }
}

// Cap geometric growth at the available space. Even a short next row
// retains the preceding frame's allocation until the scan ends.
fn reserve(bytes: &mut Vec<u8>, extra: usize, limit: usize) -> Result<(), Error> {
    let need = bytes.len().checked_add(extra).ok_or(Error::Limit)?;
    if need > limit {
        return Err(Error::Limit);
    }
    if need > bytes.capacity() {
        let target = need.max(bytes.capacity().saturating_mul(2).min(limit));
        bytes
            .try_reserve_exact(target - bytes.len())
            .map_err(|_| Error::Limit)?;
    }
    Ok(())
}

pub struct Frames<R> {
    input: R,
    framing: Framing,
    limit: usize,
    raw: Vec<u8>,
    offset: u64,
    ordinal: u64,
    stopped: Option<Error>,
}

impl<R: BufRead> Frames<R> {
    /// The raw byte budget includes the delimiter.
    pub fn new(input: R, framing: Framing, limit: usize) -> Self {
        Self {
            input,
            framing,
            limit,
            raw: Vec::new(),
            offset: 0,
            ordinal: 0,
            stopped: None,
        }
    }

    /// Read only bytes actually present. A length word cannot force an
    /// allocation for the entire declared field.
    fn append(&mut self, mut need: usize) -> Result<(), Error> {
        if need > self.limit - self.raw.len() {
            return Err(Error::Limit);
        }
        while need > 0 {
            let buf = self.input.fill_buf().map_err(|_| Error::Read)?;
            if buf.is_empty() {
                return Err(Error::Incomplete);
            }
            let n = need.min(buf.len());
            reserve(&mut self.raw, n, self.limit)?;
            self.raw.extend_from_slice(&buf[..n]);
            self.input.consume(n);
            need -= n;
        }
        Ok(())
    }

    fn word(&mut self) -> Result<usize, Error> {
        let start = self.raw.len();
        self.append(8)?;
        count(&mut &self.raw[start..])
    }

    fn fill(&mut self) -> Result<(), Error> {
        if let Framing::Fixed(width) = self.framing {
            if width == 0 {
                return Err(Error::Width);
            }
            if width > self.limit {
                return Err(Error::Limit);
            }
        }
        self.raw.clear();
        if matches!(self.framing, Framing::Fields) {
            if self.input.fill_buf().map_err(|_| Error::Read)?.is_empty() {
                return Ok(());
            }
            let fields = self.word()?;
            if fields > (self.limit - self.raw.len()) / 8 {
                return Err(Error::Limit);
            }
            for _ in 0..fields {
                let length = self.word()?;
                self.append(length)?;
            }
            return Ok(());
        }
        loop {
            let buf = self.input.fill_buf().map_err(|_| Error::Read)?;
            if buf.is_empty() {
                if !self.raw.is_empty() && matches!(self.framing, Framing::Fixed(_)) {
                    return Err(Error::Incomplete);
                }
                return Ok(());
            }
            let (n, complete) = match self.framing {
                Framing::Lines => {
                    let available = self.limit - self.raw.len();
                    let prefix = &buf[..available.min(buf.len())];
                    match prefix.iter().position(|&b| b == b'\n') {
                        Some(i) => (i + 1, true),
                        None if buf.len() > available => return Err(Error::Limit),
                        None => (buf.len(), false),
                    }
                }
                Framing::Fields => unreachable!("tuples handled above"),
                Framing::Fixed(width) => {
                    let need = width - self.raw.len();
                    (need.min(buf.len()), need <= buf.len())
                }
            };
            reserve(&mut self.raw, n, self.limit)?;
            self.raw.extend_from_slice(&buf[..n]);
            self.input.consume(n);
            if complete {
                return Ok(());
            }
        }
    }

    /// A failed read may have consumed a partial record. Do not retry on
    /// the suffix, even when the next byte happens to be a delimiter.
    pub fn next_frame(&mut self) -> Result<Option<Frame<'_>>, Error> {
        if let Some(error) = self.stopped {
            return Err(error);
        }
        if let Err(error) = self.fill() {
            self.stopped = Some(error);
            return Err(error);
        }
        if self.raw.is_empty() {
            return Ok(None);
        }
        let start = self.offset;
        let ordinal = self.ordinal;
        let Some(end) = start.checked_add(self.raw.len() as u64) else {
            self.stopped = Some(Error::Limit);
            return Err(Error::Limit);
        };
        self.offset = end;
        // Every frame consumes at least one byte, so ordinal < end.
        self.ordinal += 1;
        let raw = self.raw.as_slice();
        let payload = match self.framing {
            Framing::Lines => raw
                .strip_suffix(b"\r\n")
                .or_else(|| raw.strip_suffix(b"\n"))
                .unwrap_or(raw),
            Framing::Fixed(_) | Framing::Fields => raw,
        };
        Ok(Some(Frame {
            ordinal,
            span: start..end,
            raw,
            payload,
            reserved: self.raw.capacity(),
        }))
    }
}

/// A counted tuple or list. Field sizes are filled in place, so nested
/// payloads draw on one output budget and never require a second copy.
pub(crate) struct Tuple {
    bytes: Vec<u8>,
    limit: usize,
}

impl Tuple {
    pub(crate) fn finish(self) -> Vec<u8> {
        self.bytes
    }

    pub(crate) fn start(count: usize, limit: usize) -> Result<Self, Error> {
        let mut out = Self {
            bytes: Vec::new(),
            limit,
        };
        out.count(count)?;
        Ok(out)
    }

    pub(crate) fn put(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() > self.limit - self.bytes.len() {
            return Err(Error::Limit);
        }
        reserve(&mut self.bytes, bytes.len(), self.limit)?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    pub(crate) fn count(&mut self, n: usize) -> Result<(), Error> {
        self.put(&(n as u64).to_le_bytes())
    }

    pub(crate) fn field(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.count(bytes.len())?;
        self.put(bytes)
    }

    pub(crate) fn nested(
        &mut self,
        write: impl FnOnce(&mut Self) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let pos = self.bytes.len();
        self.count(0)?;
        write(self)?;
        let len = (self.bytes.len() - pos - 8) as u64;
        self.bytes[pos..pos + 8].copy_from_slice(&len.to_le_bytes());
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Number {
    F32,
    F64,
    U16,
    U32,
}

impl Number {
    pub(crate) fn layout(self, shape: &[u64]) -> Result<(&'static str, u64), Error> {
        let (name, width) = match self {
            Self::F32 => ("f32", 4u64),
            Self::F64 => ("f64", 8),
            Self::U16 => ("u16", 2),
            Self::U32 => ("u32", 4),
        };
        let expected = if shape.contains(&0) {
            0
        } else {
            shape
                .iter()
                .try_fold(width, |n, &dim| n.checked_mul(dim))
                .ok_or(Error::Width)?
        };
        Ok((name, expected))
    }

    /// Input words are already little-endian in row-major order. Never
    /// parse and reformat them, including when testing for finite values.
    pub fn encode(
        self,
        shape: &[u64],
        words: &[u8],
        finite_only: bool,
        limit: usize,
    ) -> Result<Vec<u8>, Error> {
        let (name, expected) = self.layout(shape)?;
        if expected != words.len() as u64 {
            return Err(Error::Width);
        }
        if finite_only {
            let invalid = match self {
                Self::F32 => words
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|&w| !f32::from_le_bytes(w).is_finite()),
                Self::F64 => words
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .any(|&w| !f64::from_le_bytes(w).is_finite()),
                Self::U16 | Self::U32 => false,
            };
            if invalid {
                return Err(Error::NonFinite);
            }
        }
        Self::write_numeric(name, shape, limit, |out| out.put(words))
    }

    fn write_numeric(
        name: &str,
        shape: &[u64],
        limit: usize,
        write: impl FnOnce(&mut Tuple) -> Result<(), Error>,
    ) -> Result<Vec<u8>, Error> {
        let mut out = Tuple::start(4, limit)?;
        out.field(b"numeric/1")?;
        out.field(name.as_bytes())?;
        out.nested(|list| {
            list.count(shape.len())?;
            for dim in shape {
                list.field(&dim.to_le_bytes())?;
            }
            Ok(())
        })?;
        out.nested(write)?;
        Ok(out.finish())
    }
}

/// Frozen once from the supplied schema and its decoded field count,
/// independently of the reference and payloads presented by each row.
pub struct FieldSchema {
    id: ObjectId,
    count: usize,
}

impl FieldSchema {
    pub fn new(schema: &[u8], count: usize) -> Self {
        Self {
            id: ObjectType::BLOB.id_of(schema),
            count,
        }
    }

    pub fn encode(
        &self,
        reference: ObjectId,
        values: &[Option<&[u8]>],
        limit: usize,
    ) -> Result<Vec<u8>, Error> {
        if reference != self.id {
            return Err(Error::Schema);
        }
        if values.len() != self.count {
            return Err(Error::FieldCount);
        }
        let mut out = Tuple::start(3, limit)?;
        out.field(b"fields/1")?;
        out.field(self.id.as_bytes())?;
        out.nested(|list| {
            list.count(values.len())?;
            for &value in values {
                list.nested(|option| {
                    option.put(&u32::from(value.is_some()).to_le_bytes())?;
                    option.count(usize::from(value.is_some()))?;
                    if let Some(bytes) = value {
                        option.field(bytes)?;
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })?;
        Ok(out.finish())
    }
}

pub(crate) fn count(bytes: &mut &[u8]) -> Result<usize, Error> {
    let (head, tail) = bytes.split_first_chunk::<8>().ok_or(Error::Layout)?;
    *bytes = tail;
    usize::try_from(u64::from_le_bytes(*head)).map_err(|_| Error::Limit)
}

pub(crate) fn field<'a>(bytes: &mut &'a [u8]) -> Result<&'a [u8], Error> {
    let len = count(bytes)?;
    bytes.split_off(..len).ok_or(Error::Layout)
}

impl FieldSchema {
    /// The normalized representation is already in the source. Check all
    /// nested bounds and tags before using that exact slice as a record.
    pub fn validate(&self, mut bytes: &[u8]) -> Result<(), Error> {
        if count(&mut bytes)? != 3 || field(&mut bytes)? != b"fields/1" {
            return Err(Error::Layout);
        }
        let reference: &[u8; 32] = field(&mut bytes)?.try_into().map_err(|_| Error::Layout)?;
        let mut fields = field(&mut bytes)?;
        if !bytes.is_empty() {
            return Err(Error::Layout);
        }
        let field_count = count(&mut fields)?;
        if field_count > fields.len() / 8 {
            return Err(Error::Layout);
        }
        for _ in 0..field_count {
            let (tag, mut payload) = field(&mut fields)?
                .split_first_chunk::<4>()
                .ok_or(Error::Layout)?;
            match (u32::from_le_bytes(*tag), count(&mut payload)?) {
                (0, 0) => {}
                (1, 1) => {
                    field(&mut payload)?;
                }
                _ => return Err(Error::Layout),
            }
            if !payload.is_empty() {
                return Err(Error::Layout);
            }
        }
        if !fields.is_empty() {
            return Err(Error::Layout);
        }
        // Only a fully decoded tuple can fail the declared schema. A
        // malformed tuple remains quarantined even if the reference differs.
        if reference != self.id.as_bytes() {
            return Err(Error::Schema);
        }
        if field_count != self.count {
            return Err(Error::FieldCount);
        }
        Ok(())
    }
}

/// Registered semicolon-separated numeric input. The checked header is
/// consumed once, before any data row is converted.
#[derive(Debug)]
pub struct WineCsv {
    columns: usize,
}

impl WineCsv {
    pub fn from_header(header: &[u8], schema: &[&str]) -> Result<Self, Error> {
        let names = header.split(|&b| b == b';');
        if schema.is_empty()
            || header.contains(&b'\r')
            || !names.eq(schema.iter().map(|s| s.as_bytes()))
        {
            return Err(Error::Schema);
        }
        Ok(Self {
            columns: schema.len(),
        })
    }

    pub fn encode(&self, row: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
        // Emit into the final numeric payload. A separate words buffer
        // would keep two complete arrays live beside the source frame.
        let shape = [self.columns as u64];
        let (name, _) = Number::F64.layout(&shape)?;
        Number::write_numeric(name, &shape, limit, |out| {
            let mut values = std::str::from_utf8(row)
                .map_err(|_| Error::MalformedText)?
                .split(';');
            for _ in 0..self.columns {
                let decimal = values.next().ok_or(Error::FieldCount)?;
                let value = decimal.parse::<f64>().map_err(|_| Error::Decimal)?;
                if !value.is_finite() {
                    return Err(Error::NonFinite);
                }
                out.put(&value.to_le_bytes())?;
            }
            if values.next().is_some() {
                return Err(Error::FieldCount);
            }
            Ok(())
        })
    }
}

/// Numeric output required by the resolved ordered schema.
#[derive(Clone, Copy)]
pub struct NumericSchema<'a> {
    pub dtype: Number,
    pub shape: &'a [u64],
}

impl NumericSchema<'_> {
    fn check(self, dtype: Number, shape: &[u64]) -> Result<(), Error> {
        if self.dtype != dtype {
            return Err(Error::Dtype);
        }
        if self.shape != shape {
            return Err(Error::Shape);
        }
        Ok(())
    }
}

/// Resolve the frozen recipe before reading the source.
#[derive(Clone, Copy)]
pub enum Decoder<'a> {
    Utf8,
    Numeric {
        dtype: Number,
        shape: &'a [u64],
        finite_only: bool,
        expected: NumericSchema<'a>,
    },
    Structured(&'a FieldSchema),
    Wine {
        names: &'a [&'a str],
        expected: NumericSchema<'a>,
    },
}

/// Both slices expire together. A rejected or quarantined row has a reason
/// and its original bytes, never a partial normalized encoding.
pub struct Prepared<'a> {
    pub ordinal: u64,
    pub span: Range<u64>,
    pub raw: &'a [u8],
    pub normalized: Result<&'a [u8], Error>,
    pub disposition: Row<'static>,
}

pub struct Scan {
    pub totals: Totals,
    pub completeness: Completeness,
}

/// Scan one verified source in order. A failed sink aborts the job. A
/// truncated tail preserves counts for diagnosis but prevents publication.
pub fn scan(
    input: impl BufRead,
    decoder: Decoder<'_>,
    limit: usize,
    mut emit: impl FnMut(Prepared<'_>) -> Result<(), Error>,
) -> Result<Scan, Error> {
    let mut free = limit;
    scan_with_budget(input, decoder, &mut free, |row, _| emit(row))
}

/// The sink deducts retained allocations from the space left while the
/// frame and any encoded row are live. Return temporary storage after use.
pub(crate) fn scan_with_budget(
    input: impl BufRead,
    decoder: Decoder<'_>,
    remaining: &mut usize,
    mut emit: impl FnMut(Prepared<'_>, &mut usize) -> Result<(), Error>,
) -> Result<Scan, Error> {
    let framing = match decoder {
        Decoder::Utf8 | Decoder::Wine { .. } => Framing::Lines,
        Decoder::Structured(_) => Framing::Fields,
        Decoder::Numeric {
            dtype,
            shape,
            expected,
            ..
        } => {
            expected.check(dtype, shape).map_err(|_| Error::Schema)?;
            let (_, width) = dtype.layout(shape)?;
            Framing::Fixed(usize::try_from(width).map_err(|_| Error::Width)?)
        }
    };
    let mut frames = Frames::new(input, framing, *remaining);
    let csv = if let Decoder::Wine { names, .. } = decoder {
        let header = frames.next_frame()?.ok_or(Error::Header)?;
        let csv = WineCsv::from_header(header.payload, names).map_err(|_| Error::Header)?;
        // Keep the consumed byte offset. Only data rows receive ordinals.
        frames.ordinal = 0;
        Some(csv)
    } else {
        None
    };
    let mut counts = Counts::default();
    let completeness = loop {
        frames.limit = *remaining;
        let frame = match frames.next_frame() {
            Ok(Some(frame)) => frame,
            Ok(None) => break Completeness::Complete,
            Err(Error::Incomplete) => break Completeness::Incomplete,
            Err(e) => return Err(e),
        };
        let limit = remaining.checked_sub(frame.reserved).ok_or(Error::Limit)?;
        let mut allocated = 0;
        let encoded;
        let normalized = match decoder {
            Decoder::Utf8 => frame.text(),
            Decoder::Numeric {
                dtype,
                shape,
                finite_only,
                ..
            } => {
                encoded = dtype.encode(shape, frame.raw, finite_only, limit);
                allocated = encoded.as_ref().map_or(0, Vec::capacity);
                encoded.as_deref().map_err(|e| *e)
            }
            Decoder::Structured(schema) => schema.validate(frame.raw).map(|()| frame.raw),
            Decoder::Wine { names, expected } => {
                // A failed conversion has no numeric record to check.
                encoded = frame.text().and_then(|text| {
                    let bytes = csv.as_ref().ok_or(Error::Header)?.encode(text, limit)?;
                    expected.check(Number::F64, &[names.len() as u64])?;
                    Ok(bytes)
                });
                allocated = encoded.as_ref().map_or(0, Vec::capacity);
                encoded.as_deref().map_err(|e| *e)
            }
        };
        let row = match normalized {
            Ok(_) => Row::Accepted,
            Err(Error::Schema) => Row::Rejected("schema_reference"),
            Err(Error::Dtype) => Row::Rejected("dtype"),
            Err(Error::Shape) => Row::Rejected("shape"),
            Err(Error::FieldCount) if matches!(decoder, Decoder::Structured(_)) => {
                Row::Rejected("field_count")
            }
            Err(Error::LoneCr) => Row::Quarantined("lone_cr"),
            Err(Error::MalformedText) => Row::Quarantined("invalid_utf8"),
            Err(Error::FieldCount) => Row::Quarantined("field_count"),
            Err(Error::Layout) => Row::Quarantined("invalid_layout"),
            Err(Error::Decimal) => Row::Quarantined("invalid_decimal"),
            Err(Error::NonFinite) => Row::Quarantined("non_finite"),
            Err(e) => return Err(e),
        };
        counts.record(row).map_err(|_| Error::Limit)?;
        let free = limit.checked_sub(allocated).ok_or(Error::Limit)?;
        let mut available = free;
        emit(
            Prepared {
                ordinal: frame.ordinal,
                span: frame.span,
                raw: frame.raw,
                normalized,
                disposition: row,
            },
            &mut available,
        )?;
        *remaining -= free - available;
    };
    Ok(Scan {
        totals: counts.finish(),
        completeness,
    })
}

mod duplicates;
pub use duplicates::{DuplicateEvidence, exact_duplicates};
