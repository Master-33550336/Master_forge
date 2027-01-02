//! The manifest identifies the entire file, including the footer. The writer's
//! schema, grouping, batch boundaries and page limits are part of that identity.
use crate::records::Number;
use mf_types::{
    ObjectType, Reason,
    records::{
        Occurrence, ParquetProfile, RecordSpan, Representation, SchemaKind, Shard, ShardPlan,
    },
};
use parquet::{
    basic::{Compression, Encoding},
    data_type::{ByteArray, ByteArrayType},
    file::{
        metadata::{ColumnChunkMetaData, ParquetMetaData, RowGroupMetaData},
        properties::{EnabledStatistics, WriterProperties, WriterVersion},
        writer::SerializedFileWriter,
    },
    schema::{
        parser::parse_message_type,
        types::{ColumnDescriptor, SchemaDescriptor, Type},
    },
};
use std::{
    fmt,
    io::{self, Write},
};

pub(crate) const GROUP: usize = 65_536;
pub(crate) const SCHEMA: &str = "message schema { REQUIRED BYTE_ARRAY fragment; }";
const PAGE: usize = 1_048_576;
const BATCH: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShardError {
    Contract(Reason),
    Limit,
    Write,
    Span,
}
impl fmt::Display for ShardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Contract(reason) => return reason.fmt(f),
            Self::Limit => {
                "Shard exceeds the byte budget or page format. Check the quota and fragment sizes."
            }
            Self::Span => {
                "Shard differs from the accepted records. Check the spans, order and file contents."
            }
            Self::Write => {
                "Cannot encode the Parquet shard. Check the fragment layout and output budget."
            }
        })
    }
}
impl std::error::Error for ShardError {}
impl From<parquet::errors::ParquetError> for ShardError {
    fn from(_: parquet::errors::ParquetError) -> Self {
        Self::Write
    }
}

struct Output {
    bytes: Vec<u8>,
    limit: usize,
}
impl Write for Output {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > self.limit - self.bytes.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.bytes
            .try_reserve_exact(data.len())
            .map_err(|_| io::ErrorKind::OutOfMemory)?;
        self.bytes.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// The pinned writer uses a default 8 KiB BufWriter and the plain
// encoder starts with a 256-byte bit writer, even for binary columns.
pub(crate) const WRITER_BUFFERS: usize = 8192 + 256 + size_of::<WriterProperties>();

// The profile has one root and one binary column. Allow both the
// in-progress and completed metadata while the footer is converted.
pub(crate) fn metadata_bytes(n: usize) -> Option<usize> {
    let schema = size_of::<ParquetMetaData>()
        + size_of::<SchemaDescriptor>()
        + size_of::<ColumnDescriptor>()
        + 2 * size_of::<Type>()
        + SCHEMA.len();
    n.div_ceil(GROUP)
        .checked_mul(size_of::<RowGroupMetaData>() + size_of::<ColumnChunkMetaData>())?
        .checked_add(schema)?
        .checked_mul(2)
}

// Bytes shares one buffer, capacity and reference count across the slices.
pub(crate) const SHARED_OWNER: usize = 3 * size_of::<usize>();

// Only one group is written at a time. The slices point into a single
// payload. A plain page can span the whole group, with spare Vec
// capacity, and the V1 writer copies it before dropping the encoder bytes.
fn budgeted_file(rows: &[&[u8]], limit: usize) -> Result<Vec<u8>, ShardError> {
    let mut peak = 0;
    for group in rows.chunks(GROUP) {
        let mut work = group.len() * size_of::<ByteArray>() + SHARED_OWNER;
        for row in group {
            let plain = row.len().checked_add(4).ok_or(ShardError::Limit)?;
            work = plain
                .checked_mul(3)
                .and_then(|n| n.checked_add(row.len()))
                .and_then(|n| n.checked_add(work))
                .ok_or(ShardError::Limit)?;
        }
        peak = peak.max(work);
    }
    let file = limit
        .checked_sub(peak)
        .and_then(|n| n.checked_sub(metadata_bytes(rows.len())?))
        .ok_or(ShardError::Limit)?;
    write_parquet(rows, file)
}

/// Write one normalized fragment per span. The limit includes page headers,
/// metadata and the footer. Failed writes never return a partial file.
pub fn write_parquet(rows: &[&[u8]], limit: usize) -> Result<Vec<u8>, ShardError> {
    // A PLAIN binary value carries a four-byte length. Page sizes are signed
    // 32-bit values and the writer checks its page limit between batches.
    let mut remaining = limit;
    for group in rows.chunks(GROUP) {
        let mut page = 0usize;
        for batch in group.chunks(BATCH) {
            for row in batch {
                let size = row.len().checked_add(4).ok_or(ShardError::Limit)?;
                remaining = remaining.checked_sub(size).ok_or(ShardError::Limit)?;
                page = page.checked_add(size).ok_or(ShardError::Limit)?;
            }
            if page > i32::MAX as usize {
                return Err(ShardError::Limit);
            }
            if page >= PAGE {
                page = 0;
            }
        }
    }
    write_groups(rows.chunks(GROUP), limit)
}

fn group_values(group: &[&[u8]]) -> Result<Vec<ByteArray>, ShardError> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(group.len())
        .map_err(|_| ShardError::Limit)?;
    // Copying each short row into a fresh Vec leaves spare capacity
    // and allocates a separate owner for every value.
    let len = group
        .iter()
        .try_fold(0usize, |n, row| n.checked_add(row.len()))
        .ok_or(ShardError::Limit)?;
    let mut data = Vec::new();
    data.try_reserve_exact(len).map_err(|_| ShardError::Limit)?;
    for row in group {
        data.extend_from_slice(row);
    }
    let mut data = bytes::Bytes::from(data);
    for row in group {
        values.push(ByteArray::from(data.split_to(row.len())));
    }
    Ok(values)
}

#[cfg(test)]
pub(crate) fn single_row_groups(rows: &[&[u8]]) -> Vec<u8> {
    write_groups(rows.chunks(1), 1 << 20).unwrap()
}

fn write_groups<'a>(
    groups: impl Iterator<Item = &'a [&'a [u8]]>,
    limit: usize,
) -> Result<Vec<u8>, ShardError> {
    let schema = parse_message_type(SCHEMA)?;
    let properties = WriterProperties::builder()
        .set_writer_version(WriterVersion::PARQUET_1_0)
        .set_created_by("ParquetProfile@1".into())
        .set_max_row_group_size(GROUP)
        .set_data_page_row_count_limit(GROUP)
        .set_data_page_size_limit(PAGE)
        .set_write_batch_size(BATCH)
        .set_encoding(Encoding::PLAIN)
        .set_dictionary_enabled(false)
        .set_compression(Compression::UNCOMPRESSED)
        .set_statistics_enabled(EnabledStatistics::None)
        .set_write_page_header_statistics(false)
        .set_offset_index_disabled(true)
        .set_bloom_filter_enabled(false)
        .set_key_value_metadata(None)
        .build();
    let output = Output {
        bytes: Vec::new(),
        limit,
    };
    let mut writer = SerializedFileWriter::new(output, schema.into(), properties.into())?;
    for group in groups {
        let values = group_values(group)?;
        let mut rg = writer.next_row_group()?;
        let mut col = rg.next_column()?.ok_or(ShardError::Write)?;
        if col
            .typed::<ByteArrayType>()
            .write_batch(&values, None, None)?
            != group.len()
        {
            return Err(ShardError::Write);
        }
        col.close()?;
        rg.close()?;
    }
    Ok(writer.into_inner()?.bytes)
}

#[cfg(test)]
mod span_tests;

/// One accepted source row in supplied order. Raw ranges include delimiters.
pub struct Accepted<'a> {
    pub occurrence: Occurrence,
    pub raw: std::ops::Range<u64>,
    /// Normalized record bytes for Parquet or raw little-endian token words.
    pub payload: &'a [u8],
}

/// Cut only in supplied order. The sink stages complete files and must discard
/// the attempt on any error. The file and span storage share one byte limit per shard.
pub fn write_shards(
    plan: &ShardPlan,
    schema: &SchemaKind,
    accepted: &[Accepted<'_>],
    limit: usize,
    mut emit: impl FnMut(Shard, Vec<u8>) -> Result<(), ShardError>,
) -> Result<(), ShardError> {
    write_with_budget(plan, schema, accepted, limit, |shard, file| {
        emit(shard, file)?;
        Ok(limit)
    })
}

/// A collecting sink returns its remaining budget before the next file.
pub(crate) fn write_with_budget(
    plan: &ShardPlan,
    schema: &SchemaKind,
    accepted: &[Accepted<'_>],
    mut limit: usize,
    mut emit: impl FnMut(Shard, Vec<u8>) -> Result<usize, ShardError>,
) -> Result<(), ShardError> {
    plan.check_schema(schema).map_err(ShardError::Contract)?;
    let (width, expected) = match (&plan.representation, schema) {
        (Representation::Parquet, _) => (1, None),
        (representation, SchemaKind::Numeric(layout)) => {
            let (width, number) = if *representation == Representation::U16 {
                (2, Number::U16)
            } else {
                (4, Number::U32)
            };
            let (_, bytes) = number
                .layout(&layout.shape)
                .map_err(|_| ShardError::Contract(Reason::TokenCountMismatch))?;
            (width, Some(bytes))
        }
        _ => return Err(ShardError::Contract(Reason::RecordNeedsParquet)),
    };
    let mut index = 0;
    let mut offset = 0;
    while index < accepted.len() {
        // Count this shard's spans without allocating. A record that crosses
        // the cut is visited once for each fragment, never once per token.
        let mut remaining = limit;
        let mut elements = 0;
        let mut count = 0;
        for row in &accepted[index..] {
            if row.raw.end < row.raw.start {
                return Err(ShardError::Contract(Reason::WrongRawRange));
            }
            if expected.is_some_and(|bytes| bytes != row.payload.len() as u64) {
                return Err(ShardError::Contract(Reason::TokenCountMismatch));
            }
            let start = if count == 0 { offset } else { 0 };
            let length = (row.payload.len() / width) as u64 - start;
            elements += length.min(plan.max_elements - elements);
            remaining = remaining
                .checked_sub(size_of::<RecordSpan>() + size_of::<&[u8]>())
                .and_then(|n| n.checked_sub(row.occurrence.split.len()))
                .ok_or(ShardError::Limit)?;
            count += 1;
            if elements == plan.max_elements {
                break;
            }
        }
        if elements > (remaining / width) as u64 {
            return Err(ShardError::Limit);
        }
        let mut spans = Vec::new();
        let mut fragments = Vec::new();
        spans
            .try_reserve_exact(count)
            .map_err(|_| ShardError::Limit)?;
        fragments
            .try_reserve_exact(count)
            .map_err(|_| ShardError::Limit)?;
        let mut used = 0;
        for row in &accepted[index..index + count] {
            let row_len = (row.payload.len() / width) as u64;
            let length = (elements - used).min(row_len - offset);
            spans.push(RecordSpan {
                occurrence: row.occurrence.clone(),
                raw_start: row.raw.start,
                raw_end: row.raw.end,
                record_offset: offset,
                shard_offset: used,
                length,
            });
            fragments
                .push(&row.payload[offset as usize * width..(offset + length) as usize * width]);
            used += length;
            offset += length;
            if offset == row_len {
                index += 1;
                offset = 0;
            }
        }
        let file = if plan.representation == Representation::Parquet {
            let file = budgeted_file(&fragments, remaining)?;
            drop(fragments);
            file
        } else {
            let mut file = Vec::new();
            file.try_reserve_exact(elements as usize * width)
                .map_err(|_| ShardError::Limit)?;
            for fragment in fragments {
                file.extend_from_slice(fragment);
            }
            file
        };
        limit = emit(
            Shard {
                representation: plan.representation.clone(),
                elements,
                content: *ObjectType::BLOB.id_of(&file).as_bytes(),
                spans,
            },
            file,
        )?;
    }
    Ok(())
}

/// Check coverage independently of shard cut policy. Recreate the expected
/// file from verified rows so that a changed value, group or footer cannot
/// pass by presenting plausible spans. The profile has only literal fields.
pub fn check_parquet_spans(
    _profile: &ParquetProfile,
    accepted: &[Accepted<'_>],
    shards: &[Shard],
    limit: usize,
) -> Result<(), ShardError> {
    let mut records = accepted.iter();
    let mut row = records.next();
    let mut offset = 0usize;
    for shard in shards {
        if shard.representation != Representation::Parquet || shard.spans.is_empty() {
            return Err(ShardError::Span);
        }
        let mut position = 0u64;
        let mut fragments = Vec::new();
        let remaining = limit
            .checked_sub(WRITER_BUFFERS)
            .and_then(|n| n.checked_sub(shard.spans.len().checked_mul(size_of::<&[u8]>())?))
            .ok_or(ShardError::Limit)?;
        fragments
            .try_reserve_exact(shard.spans.len())
            .map_err(|_| ShardError::Limit)?;
        for span in &shard.spans {
            let record = row.ok_or(ShardError::Span)?;
            if span.occurrence != record.occurrence
                || span.raw_start != record.raw.start
                || span.raw_end != record.raw.end
                || span.raw_start > span.raw_end
                || span.record_offset != offset as u64
                || span.shard_offset != position
                || (span.length == 0 && !record.payload.is_empty())
            {
                return Err(ShardError::Span);
            }
            let len = usize::try_from(span.length).map_err(|_| ShardError::Limit)?;
            let end = offset.checked_add(len).ok_or(ShardError::Limit)?;
            fragments.push(record.payload.get(offset..end).ok_or(ShardError::Span)?);
            position = position.checked_add(span.length).ok_or(ShardError::Limit)?;
            offset = end;
            if end == record.payload.len() {
                offset = 0;
                row = records.next();
            }
        }
        if position != shard.elements {
            return Err(ShardError::Span);
        }
        let file = budgeted_file(&fragments, remaining)?;
        if ObjectType::BLOB.id_of(&file).as_bytes() != &shard.content {
            return Err(ShardError::Span);
        }
    }
    if row.is_some() {
        return Err(ShardError::Span);
    }
    Ok(())
}
