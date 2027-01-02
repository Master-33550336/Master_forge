//! The manifest identifies the entire file, including the footer. The writer's
//! schema, grouping, batch boundaries and page limits are part of that identity.
use parquet::{
    basic::{Compression, Encoding},
    data_type::{ByteArray, ByteArrayType},
    file::{
        properties::{EnabledStatistics, WriterProperties, WriterVersion},
        writer::SerializedFileWriter,
    },
    schema::parser::parse_message_type,
};
use std::{
    fmt,
    io::{self, Write},
};

// JOIN: check each cut and the profile against the agreed shard plan.
const GROUP: usize = 65_536;
const PAGE: usize = 1_048_576;
const BATCH: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShardError {
    Limit,
    Write,
}
impl fmt::Display for ShardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Limit => {
                "Shard exceeds the byte budget or page format. Check the quota and fragment sizes."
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
    let schema = parse_message_type("message schema { REQUIRED BYTE_ARRAY fragment; }")?;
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
    for group in rows.chunks(GROUP) {
        let mut values = Vec::new();
        values
            .try_reserve_exact(group.len())
            .map_err(|_| ShardError::Limit)?;
        values.extend(group.iter().copied().map(ByteArray::from));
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
